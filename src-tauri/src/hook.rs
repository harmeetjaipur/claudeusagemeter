//! Claude Code statusline hook (`claude-usage-meter --hook`) and its installer.
//!
//! Claude Code runs the hook with a JSON document on stdin. We keep only the
//! rate-limit windows plus a timestamp, write them to `~/.claude-usage-meter/usage.json`,
//! and print a status line. Nothing else from the document is stored, unless
//! the user has turned on session details (see `sessions.rs` for what that adds).

use crate::usage::{self, Settings};
use serde_json::{json, Map, Value};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Command, Stdio};

const HOOK_FLAG: &str = "--hook";

/// Entry point for `--hook`. Returns the process exit code.
pub fn run() -> i32 {
    // Claude Code's document is a few kilobytes; refuse to buffer more than 1 MB.
    let mut input = String::new();
    let _ = std::io::stdin().take(1 << 20).read_to_string(&mut input);
    // Some shells prepend a byte-order mark when piping text.
    let doc: Value = serde_json::from_str(input.trim_start_matches('\u{feff}').trim()).unwrap_or(Value::Null);

    let settings = Settings::load();
    let now = usage::now();
    let windows = extract_windows(&doc);
    // The 5-hour reading before this one, to work out what this update used.
    let previous = usage::usage_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|old| five_hour_reading(old.get("rate_limits")?.as_object()?));
    if !windows.is_empty() {
        if let Some(path) = usage::usage_file() {
            let out = json!({ "captured_at": now, "rate_limits": windows });
            let _ = usage::write_atomic(&path, out.to_string().as_bytes());
        }
    }
    if settings.session_details {
        crate::sessions::record(&doc, previous, five_hour_reading(&windows), now);
    }

    match &settings.passthrough {
        Some(cmd) if !cmd.trim().is_empty() => run_passthrough(cmd, &input),
        _ => {
            let line = match settings.status_line.as_deref().map(str::trim) {
                Some(template) if !template.is_empty() => fill_template(template, &windows, now),
                _ => status_line(&windows),
            };
            println!("{line}");
            0
        }
    }
}

fn five_hour_reading(windows: &Map<String, Value>) -> Option<crate::sessions::Reading> {
    let window = windows.get("five_hour")?;
    Some((window.get("used_percentage")?.as_f64()?, window.get("resets_at").and_then(Value::as_i64)))
}

/// Fill a custom status line. `{five_hour}` becomes that limit's percentage and
/// `{five_hour_reset}` the time until it resets; any limit name works. A
/// placeholder with no data becomes `--`.
fn fill_template(template: &str, windows: &Map<String, Value>, now: i64) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let Some(len) = rest[start..].find('}') else {
            out.push_str(&rest[start..]);
            return out.chars().filter(|c| !c.is_control()).take(200).collect();
        };
        let name = &rest[start + 1..start + len];
        let (key, wants_reset) = match name.strip_suffix("_reset") {
            Some(key) => (key, true),
            None => (name, false),
        };
        let value = windows.get(key).and_then(|w| {
            if wants_reset {
                let left = w.get("resets_at")?.as_i64()? - now;
                (left > 0).then(|| crate::alerts::format_duration(left))
            } else {
                Some((w.get("used_percentage")?.as_f64()?.round() as i64).to_string())
            }
        });
        out.push_str(value.as_deref().unwrap_or("--"));
        rest = &rest[start + len + 1..];
    }
    out.push_str(rest);
    out.chars().filter(|c| !c.is_control()).take(200).collect()
}

/// Most windows we will ever store; a guard against a malformed document.
const MAX_WINDOWS: usize = 12;

fn is_plain_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 40 && key.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Copy every usage window out of the statusline document's `rate_limits`:
/// any entry with a numeric `used_percentage`. Only that percentage and the
/// reset time are kept; the rest of the document is dropped.
fn extract_windows(doc: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    let Some(rl) = doc.get("rate_limits").and_then(Value::as_object) else { return out };
    for (key, w) in rl {
        if out.len() >= MAX_WINDOWS || !is_plain_key(key) {
            continue;
        }
        if w.get("used_percentage").and_then(Value::as_f64).is_some() {
            let mut window = Map::new();
            window.insert("used_percentage".into(), w["used_percentage"].clone());
            if let Some(r) = w.get("resets_at").filter(|r| r.is_i64()) {
                window.insert("resets_at".into(), r.clone());
            }
            out.insert(key.clone(), Value::Object(window));
        }
    }
    out
}

fn status_line(windows: &Map<String, Value>) -> String {
    let mut keys: Vec<&String> = windows.keys().collect();
    keys.sort_by_key(|k| (!matches!(k.as_str(), "five_hour"), !matches!(k.as_str(), "seven_day"), k.as_str()));
    let parts: Vec<String> = keys
        .into_iter()
        .filter_map(|key| {
            let pct = windows[key].get("used_percentage")?.as_f64()?;
            Some(format!("{} {}%", usage::describe(key).1, pct.round() as i64))
        })
        .collect();
    if parts.is_empty() {
        "usage: waiting for data".into()
    } else {
        parts.join(" | ")
    }
}

/// Run the user's previous statusline command, feeding it the same stdin and
/// letting it print straight to our stdout.
fn run_passthrough(cmd: &str, input: &str) -> i32 {
    let mut command = if cfg!(windows) {
        // Claude Code uses Git Bash when present (MSYSTEM is set), else PowerShell.
        if std::env::var_os("MSYSTEM").is_some() {
            let mut c = Command::new("bash");
            c.arg("-c").arg(cmd);
            c
        } else {
            let mut c = Command::new("powershell");
            c.args(["-NoProfile", "-Command", cmd]);
            c
        }
    } else {
        let mut c = Command::new("sh");
        c.arg("-c").arg(cmd);
        c
    };
    // This is a windowless program; without this flag Windows would flash a
    // console window for the child on every status line refresh.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let child = command.stdin(Stdio::piped()).stdout(Stdio::inherit()).stderr(Stdio::inherit()).spawn();
    let Ok(mut child) = child else { return 0 };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(input.as_bytes());
    }
    child.wait().ok().and_then(|s| s.code()).unwrap_or(0)
}

fn claude_settings_path() -> Result<PathBuf, String> {
    usage::home_dir()
        .map(|h| h.join(".claude").join("settings.json"))
        .ok_or_else(|| "Home directory not found.".to_string())
}

fn read_claude_settings(path: &PathBuf) -> Result<Value, String> {
    match std::fs::read_to_string(path) {
        Ok(text) => {
            let text = text.trim_start_matches('\u{feff}');
            if text.trim().is_empty() {
                return Ok(json!({}));
            }
            serde_json::from_str(text).map_err(|e| format!("{} is not valid JSON ({e}); left untouched.", path.display()))
        }
        // Only a missing file counts as empty. A file that exists but cannot be
        // read (locked, or not UTF-8) must never be replaced with a fresh one.
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!("Could not read {} ({e}); left untouched.", path.display())),
    }
}

/// True only for a command of the exact shape `install` writes: this program's
/// executable (any folder), optionally quoted, followed by `--hook`.
fn is_ours(command: &str) -> bool {
    is_ours_with(command, HOOK_FLAG)
}

/// As `is_ours`, for a command ending in the given flag.
fn is_ours_with(command: &str, flag: &str) -> bool {
    let Some(program) = command.trim().strip_suffix(flag) else { return false };
    let program = program.trim().trim_start_matches("& ").trim_matches(['"', '\'']);
    let file = program.rsplit(['/', '\\']).next().unwrap_or("").to_ascii_lowercase();
    // "usage-tray" was this app's name in version 0.1; still recognised so an
    // upgrade re-points the status line instead of wrapping the old program.
    ["claude-usage-meter", "claude-usage-meter.exe", "usage-tray", "usage-tray.exe"].contains(&file.as_str())
}

/// Whether Claude Code will run status line commands through Git Bash (true)
/// or PowerShell (false) on this Windows machine. Mirrors Claude Code's rule:
/// Git Bash when it is installed.
#[cfg(windows)]
fn git_bash_present() -> bool {
    if let Some(p) = std::env::var_os("CLAUDE_CODE_GIT_BASH_PATH") {
        if std::path::Path::new(&p).exists() {
            return true;
        }
    }
    let on_path = std::env::var_os("PATH")
        .map(|paths| std::env::split_paths(&paths).any(|dir| dir.join("git.exe").exists()))
        .unwrap_or(false);
    let standard = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"].iter().any(|var| {
        std::env::var_os(var)
            .map(|base| {
                let base = PathBuf::from(base);
                base.join("Git/bin/bash.exe").exists() || base.join("Programs/Git/bin/bash.exe").exists()
            })
            .unwrap_or(false)
    });
    on_path || standard
}

#[cfg(not(windows))]
fn git_bash_present() -> bool {
    false
}

/// Whether Claude Code's status line currently points at this very executable.
/// A command left by an older or moved copy counts as not connected, so the
/// user is offered the connect button and it gets re-pointed.
pub fn is_installed() -> bool {
    let Ok(expected) = our_command() else { return false };
    claude_settings_path()
        .ok()
        .and_then(|p| read_claude_settings(&p).ok())
        .and_then(|doc| {
            doc.get("statusLine")
                .and_then(|s| s.get("command"))
                .and_then(Value::as_str)
                .map(|command| command == expected)
        })
        .unwrap_or(false)
}

fn our_command() -> Result<String, String> {
    our_command_with(HOOK_FLAG)
}

fn our_command_with(flag: &str) -> Result<String, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let shell = if !cfg!(windows) {
        Shell::Posix
    } else if git_bash_present() {
        Shell::GitBash
    } else {
        Shell::PowerShell
    };
    quote_command_with(&exe.to_string_lossy(), shell, flag)
}

#[derive(Clone, Copy)]
enum Shell {
    Posix,
    GitBash,
    PowerShell,
}

/// Build the shell command that runs this executable as the hook, quoted so
/// that no character in the install path is interpreted by the shell.
#[cfg(test)]
fn quote_command(exe: &str, shell: Shell) -> Result<String, String> {
    quote_command_with(exe, shell, HOOK_FLAG)
}

fn quote_command_with(exe: &str, shell: Shell, flag: &str) -> Result<String, String> {
    if !matches!(shell, Shell::Posix) {
        // Both Windows shells expand `$` and backtick inside double quotes.
        // Such folder names are rare, so refuse rather than risk mis-quoting.
        let path = exe.replace('\\', "/");
        if path.contains(['$', '`', '"']) {
            return Err("Claude Usage Meter is installed in a folder whose name contains $, ` or \". \
                        Move it to a plain folder and try again."
                .into());
        }
        // PowerShell needs the call operator to run a quoted path.
        let call = if matches!(shell, Shell::PowerShell) { "& " } else { "" };
        Ok(format!("{call}\"{path}\" {flag}"))
    } else {
        // POSIX single quotes are fully literal; close, escape and reopen for a quote.
        Ok(format!("'{}' {flag}", exe.replace('\'', r"'\''")))
    }
}

const PROMPT_FLAG: &str = "--prompt-hook";

fn is_our_prompt_hook(entry: &Value) -> bool {
    entry.get("command").and_then(Value::as_str).is_some_and(|c| is_ours_with(c, PROMPT_FLAG))
}

/// Whether Claude Code is set to ask this app for a usage note on each prompt.
pub fn prompt_hook_installed() -> bool {
    claude_settings_path()
        .ok()
        .and_then(|p| read_claude_settings(&p).ok())
        .and_then(|doc| {
            let groups = doc.pointer("/hooks/UserPromptSubmit")?.as_array()?.clone();
            Some(groups.iter().any(|g| {
                g.get("hooks").and_then(Value::as_array).is_some_and(|hooks| hooks.iter().any(is_our_prompt_hook))
            }))
        })
        .unwrap_or(false)
}

/// Add or remove the Claude Code hook that tells Claude when a limit is close.
/// Only our own entry under `hooks.UserPromptSubmit` is touched.
pub fn set_prompt_hook(enable: bool) -> Result<(), String> {
    let path = claude_settings_path()?;
    let mut doc = read_claude_settings(&path)?;
    let root = doc.as_object_mut().ok_or("Claude settings file is not a JSON object; left untouched.")?;
    let command = our_command_with(PROMPT_FLAG)?;

    let hooks = root.entry("hooks").or_insert_with(|| json!({}));
    let hooks = hooks.as_object_mut().ok_or("The hooks entry in Claude settings is not an object; left untouched.")?;
    let groups = hooks.entry("UserPromptSubmit").or_insert_with(|| json!([]));
    let groups = groups.as_array_mut().ok_or("hooks.UserPromptSubmit in Claude settings is not a list; left untouched.")?;

    // Remove our entry wherever it is, dropping any group that leaves empty.
    for group in groups.iter_mut() {
        if let Some(list) = group.get_mut("hooks").and_then(Value::as_array_mut) {
            list.retain(|entry| !is_our_prompt_hook(entry));
        }
    }
    groups.retain(|g| g.get("hooks").and_then(Value::as_array).is_none_or(|list| !list.is_empty()));
    if enable {
        groups.push(json!({ "hooks": [{ "type": "command", "command": command }] }));
    }

    if groups.is_empty() {
        hooks.remove("UserPromptSubmit");
    }
    if hooks.is_empty() {
        root.remove("hooks");
    }
    write_claude_settings(&path, &doc)
}

fn write_claude_settings(path: &PathBuf, doc: &Value) -> Result<(), String> {
    // Keep one pristine copy of the user's file from before our first change.
    let backup = path.with_extension("json.claude-usage-meter-backup");
    if path.exists() && !backup.exists() {
        std::fs::copy(path, &backup).map_err(|e| format!("Could not back up settings: {e}"))?;
    }
    let text = serde_json::to_string_pretty(doc).map_err(|e| e.to_string())? + "\n";
    usage::write_atomic(path, text.as_bytes()).map_err(|e| format!("Could not write settings: {e}"))
}

/// Point Claude Code's `statusLine` at this executable, keeping any existing
/// status line working as a passthrough.
pub fn install() -> Result<String, String> {
    let path = claude_settings_path()?;
    let mut doc = read_claude_settings(&path)?;
    let root = doc.as_object_mut().ok_or("Claude settings file is not a JSON object; left untouched.")?;
    let ours = our_command()?;

    let existing = root
        .get("statusLine")
        .and_then(|s| s.get("command"))
        .and_then(Value::as_str)
        .map(str::to_string);

    let mut kept_existing = false;
    if let Some(cmd) = existing.filter(|c| !is_ours(c)) {
        let mut settings = Settings::load();
        settings.passthrough = Some(cmd);
        settings.save().map_err(|e| format!("Could not save settings: {e}"))?;
        kept_existing = true;
    }

    let mut status_line = root
        .get("statusLine")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    status_line.insert("type".into(), json!("command"));
    status_line.insert("command".into(), json!(ours));
    root.insert("statusLine".into(), Value::Object(status_line));
    write_claude_settings(&path, &doc)?;

    Ok(if kept_existing {
        "Set up. Your existing status line is kept. Usage appears after the next Claude Code reply.".into()
    } else {
        "Set up. Usage appears after the next Claude Code reply.".into()
    })
}

/// Undo `install`: restore the previous status line, or remove ours.
pub fn uninstall() -> Result<String, String> {
    let path = claude_settings_path()?;
    let mut doc = read_claude_settings(&path)?;
    let root = doc.as_object_mut().ok_or("Claude settings file is not a JSON object; left untouched.")?;

    let current = root.get("statusLine").and_then(|s| s.get("command")).and_then(Value::as_str);
    if !current.map(is_ours).unwrap_or(false) {
        return Ok("Claude Code is not using the Claude Usage Meter status line; nothing changed.".into());
    }

    let mut settings = Settings::load();
    match settings.passthrough.take() {
        Some(prev) => {
            if let Some(sl) = root.get_mut("statusLine").and_then(Value::as_object_mut) {
                sl.insert("command".into(), json!(prev));
            }
        }
        None => {
            root.remove("statusLine");
        }
    }
    write_claude_settings(&path, &doc)?;
    settings.save().map_err(|e| format!("Could not save settings: {e}"))?;
    Ok("Removed. Claude Code's status line is back to how it was.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_only_rate_limit_windows() {
        let doc = json!({
            "cwd": "/secret/project",
            "session_id": "abc",
            "rate_limits": {
                "five_hour": {"used_percentage": 41.6, "resets_at": 1900000000, "extra": 1},
                "seven_day": {"used_percentage": 12},
                "seven_day_opus": {"used_percentage": 55, "resets_at": 1900000001},
                "spend_limit": {"anything": true},
                "bad key!": {"used_percentage": 1}
            }
        });
        let w = extract_windows(&doc);
        assert_eq!(
            Value::Object(w.clone()),
            json!({
                "five_hour": {"used_percentage": 41.6, "resets_at": 1900000000},
                "seven_day": {"used_percentage": 12},
                "seven_day_opus": {"used_percentage": 55, "resets_at": 1900000001}
            })
        );
        assert_eq!(status_line(&w), "5h 42% | 7d 12% | Opus 55%");
    }

    #[test]
    fn no_rate_limits_gives_empty_and_waiting_line() {
        let w = extract_windows(&json!({"model": {"id": "x"}}));
        assert!(w.is_empty());
        assert_eq!(status_line(&w), "usage: waiting for data");
    }

    #[test]
    fn hook_command_is_quoted_safely() {
        let bash = quote_command(r"C:\Users\A B\claude-usage-meter.exe", Shell::GitBash).unwrap();
        assert_eq!(bash, "\"C:/Users/A B/claude-usage-meter.exe\" --hook");
        let ps = quote_command(r"C:\Users\A B\claude-usage-meter.exe", Shell::PowerShell).unwrap();
        assert_eq!(ps, "& \"C:/Users/A B/claude-usage-meter.exe\" --hook");
        assert!(quote_command(r"C:\we$ird\claude-usage-meter.exe", Shell::GitBash).is_err());
        let posix = quote_command("/opt/it's $HOME/claude-usage-meter", Shell::Posix).unwrap();
        assert_eq!(posix, r"'/opt/it'\''s $HOME/claude-usage-meter' --hook");
        // Every form we write must be recognised as ours again.
        assert!(is_ours(&bash) && is_ours(&ps));
        assert!(is_ours("'/opt/apps/claude-usage-meter' --hook"));
    }

    #[test]
    fn recognises_only_own_command() {
        assert!(is_ours("\"C:/Apps/claude-usage-meter.exe\" --hook"));
        assert!(!is_ours("powershell -File statusline.ps1"));
        assert!(!is_ours("foo-claude-usage-meter --hook"));
        assert!(!is_ours("\"C:/Apps/claude-usage-meter.exe\" --hook; rm -rf x"));
        assert!(!is_ours("my-claude-usage-meter-wrapper.sh --hook"));
        // The 0.1 name is still ours, so an upgrade replaces it.
        assert!(is_ours("\"C:/Apps/Usage Tray/usage-tray.exe\" --hook"));
    }
}
