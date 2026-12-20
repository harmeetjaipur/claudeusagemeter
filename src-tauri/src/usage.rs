//! Usage data model, on-disk locations, and loading of the statusline feed.

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// Data older than this is flagged as stale in the UI.
const STALE_AFTER_SECS: i64 = 10 * 60;

pub fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub fn home_dir() -> Option<PathBuf> {
    let var = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    std::env::var_os(var).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// `~/.claude-usage-meter`, the only directory this app writes to.
pub fn data_dir() -> Option<PathBuf> {
    home_dir().map(|h| h.join(".claude-usage-meter"))
}

/// Version 0.1 was called Usage Tray and kept its data in `~/.usage-tray`.
/// Carry that data over once so settings and history survive the rename.
pub fn migrate_legacy_data() {
    let (Some(home), Some(new_dir)) = (home_dir(), data_dir()) else { return };
    let old_dir = home.join(".usage-tray");
    if new_dir.exists() || !old_dir.is_dir() {
        return;
    }
    if std::fs::rename(&old_dir, &new_dir).is_ok() {
        return;
    }
    // The old app may still be running and holding its folder; copy instead.
    if std::fs::create_dir_all(&new_dir).is_ok() {
        for name in ["settings.json", "usage.json", "history.json"] {
            let _ = std::fs::copy(old_dir.join(name), new_dir.join(name));
        }
    }
}

pub fn usage_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("usage.json"))
}

pub fn history_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("history.json"))
}

pub fn sessions_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("sessions.json"))
}

pub fn alerts_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("alerts.json"))
}

pub fn settings_file() -> Option<PathBuf> {
    data_dir().map(|d| d.join("settings.json"))
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Debug)]
pub struct Thresholds {
    pub warn: f64,
    pub crit: f64,
}

impl Default for Thresholds {
    fn default() -> Self {
        Self { warn: 70.0, crit: 90.0 }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct Settings {
    pub thresholds: Thresholds,
    /// Statusline command that was configured before ours; the hook runs it
    /// so the user's existing status line keeps working.
    pub passthrough: Option<String>,
    /// Whether the small always-on-top window is shown.
    pub mini_visible: bool,
    /// Last position of the mini window, in physical pixels.
    pub mini_pos: Option<(i32, i32)>,
    /// Size the user dragged the details window to, in logical pixels. While
    /// unset the window sizes itself to fit its content.
    pub popup_size: Option<(f64, f64)>,
    /// Notify when a limit crosses the warning or critical threshold.
    pub notify_thresholds: bool,
    /// Notify when the current pace would hit a limit soon.
    pub notify_pace: bool,
    /// Notify when a heavily used window resets.
    pub notify_reset: bool,
    /// Notify when a session's context window is nearly full.
    pub notify_context: bool,
    /// Opt-in: also record each session's project folder name, model, context
    /// fullness and cost, for the Sessions view and the usage breakdown.
    pub session_details: bool,
    /// Which limit the tray icon shows: "five_hour" or "highest".
    pub icon_limit: String,
    /// Optional custom status line text, with placeholders such as `{five_hour}`.
    pub status_line: Option<String>,
    /// Also show ChatGPT plan limits, read from the Codex CLI's local logs.
    pub chatgpt: bool,
    /// Opt-in: show this computer's processor, graphics, memory and network use.
    pub show_cpu: bool,
    pub show_gpu: bool,
    pub show_memory: bool,
    pub show_network: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            thresholds: Thresholds::default(),
            passthrough: None,
            mini_visible: true,
            mini_pos: None,
            popup_size: None,
            notify_thresholds: true,
            notify_pace: true,
            notify_reset: true,
            notify_context: true,
            session_details: false,
            icon_limit: "five_hour".into(),
            status_line: None,
            chatgpt: true,
            show_cpu: false,
            show_gpu: false,
            show_memory: false,
            show_network: false,
        }
    }
}

impl Settings {
    pub fn load() -> Self {
        settings_file().map(|p| Self::load_from(&p)).unwrap_or_default()
    }

    fn load_from(path: &std::path::Path) -> Self {
        std::fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    /// Change the saved settings and return them as they now are. The only way
    /// to save: the background loop and the windows both do it, and the lock
    /// stops one from undoing the other's change.
    pub fn update(change: impl FnOnce(&mut Self)) -> std::io::Result<Self> {
        let path = settings_file().ok_or_else(no_home)?;
        Self::update_at(&path, change)
    }

    fn update_at(path: &std::path::Path, change: impl FnOnce(&mut Self)) -> std::io::Result<Self> {
        static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let before = Self::load_from(path);
        let mut settings = before.clone();
        change(&mut settings);
        if settings != before || !path.exists() {
            write_atomic(path, serde_json::to_string_pretty(&settings)?.as_bytes())?;
        }
        Ok(settings)
    }
}

#[derive(Serialize, Clone, PartialEq, Debug, Default)]
pub struct Limit {
    /// Claude Code's name for the window, for example `five_hour`. ChatGPT
    /// windows are prefixed, for example `chatgpt_seven_day`.
    pub key: String,
    /// Whose limit this is: "claude" or "chatgpt".
    pub provider: &'static str,
    /// When this reading was taken (Unix seconds).
    pub captured_at: i64,
    /// The reading is too old to say much about now.
    pub stale: bool,
    /// Display name, for example "5-hour" or "Opus 7-day".
    pub label: String,
    /// Very short name for the mini window, for example "5h".
    pub short: String,
    pub used_pct: f64,
    pub resets_at: Option<i64>,
    /// Length of the window in seconds when the key tells us (5 hours, 7 days);
    /// lets the UI compare usage with how much of the window has passed.
    pub window_secs: Option<i64>,
    /// Where usage is heading, filled in from recorded history.
    pub forecast: Option<crate::forecast::Forecast>,
}

/// Window length implied by a limit's key, if any.
fn window_secs(key: &str) -> Option<i64> {
    if key.starts_with("five_hour") {
        Some(5 * 3600)
    } else if key.starts_with("seven_day") {
        Some(7 * 24 * 3600)
    } else {
        None
    }
}

/// Where the ChatGPT figures came from, for the popup's ChatGPT group.
#[derive(Serialize, Clone, PartialEq, Debug, Default)]
pub struct ChatGptInfo {
    /// The ChatGPT plan Codex reported, for example "plus".
    pub plan: Option<String>,
    pub updated_at: i64,
    pub stale: bool,
}

#[derive(Serialize, Clone, PartialEq, Debug, Default)]
pub struct Snapshot {
    pub source: &'static str,
    /// When Claude Code last reported usage.
    pub updated_at: i64,
    /// Every limit Claude Code reported (5-hour first, then 7-day, then any
    /// others), followed by any ChatGPT limits.
    pub limits: Vec<Limit>,
    /// Present when ChatGPT usage is switched on and Codex has reported it.
    pub chatgpt: Option<ChatGptInfo>,
    /// Past readings `(time, percent)` of the first limit over the last 24 hours.
    pub history: Vec<(i64, f64)>,
    pub stale: bool,
    pub error: Option<String>,
    pub thresholds: Thresholds,
    /// Whether Claude Code's status line is connected to this app.
    pub hook_installed: bool,
}

fn no_home() -> std::io::Error {
    std::io::Error::new(std::io::ErrorKind::NotFound, "home directory not found")
}

/// Write via a temp file and rename so readers never see a partial file.
/// If `path` is a symlink (as with dotfile managers) the file it points to is
/// replaced, not the link, and an existing file keeps its permissions.
pub fn write_atomic(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let target = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let path = target.as_path();
    let tmp = path.with_extension(format!("tmp{}", std::process::id()));
    std::fs::write(&tmp, bytes)?;
    if let Ok(existing) = std::fs::metadata(path) {
        let _ = std::fs::set_permissions(&tmp, existing.permissions());
    }
    std::fs::rename(&tmp, path).or_else(|e| {
        let _ = std::fs::remove_file(&tmp);
        Err(e)
    })
}

fn title_case(words: &str) -> String {
    words
        .split('_')
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut chars = w.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Turn a window key into (label, short label). Known windows get fixed names;
/// anything else is named from its key, so new limits show up without an update.
pub fn describe(key: &str) -> (String, String) {
    let short_of = |name: &str| name.chars().take(5).collect::<String>();
    match key {
        "five_hour" => ("5-hour".into(), "5h".into()),
        "seven_day" => ("7-day".into(), "7d".into()),
        _ => {
            for (prefix, period) in [("seven_day_", "7-day"), ("five_hour_", "5-hour")] {
                if let Some(rest) = key.strip_prefix(prefix).filter(|r| !r.is_empty()) {
                    let name = title_case(rest);
                    return (format!("{name} {period}"), short_of(&name));
                }
            }
            let name = title_case(key);
            let short = short_of(&name);
            (name, short)
        }
    }
}

fn sort_rank(key: &str) -> u8 {
    match key {
        "five_hour" => 0,
        "seven_day" => 1,
        _ => 2,
    }
}

/// Parse every window in Claude Code's `rate_limits`: any entry that carries a
/// numeric `used_percentage`. A window whose reset time has passed counts as
/// empty, matching Claude Code, which drops a window once it resets.
fn parse_limits(rate_limits: &Value, now: i64) -> Vec<Limit> {
    let Some(map) = rate_limits.as_object() else { return Vec::new() };
    let mut limits: Vec<Limit> = map
        .iter()
        .filter_map(|(key, window)| {
            let used_pct = window.get("used_percentage")?.as_f64()?;
            let resets_at = window.get("resets_at").and_then(Value::as_i64);
            let (label, short) = describe(key);
            let (used_pct, resets_at) = match resets_at {
                Some(t) if t <= now => (0.0, None),
                _ => (used_pct.clamp(0.0, 100.0), resets_at),
            };
            Some(Limit {
                key: key.clone(),
                provider: "claude",
                label,
                short,
                used_pct,
                resets_at,
                window_secs: window_secs(key),
                ..Default::default()
            })
        })
        .collect();
    limits.sort_by(|a, b| (sort_rank(&a.key), &a.key).cmp(&(sort_rank(&b.key), &b.key)));
    limits
}

/// Whether a reading taken at `captured_at` is too old to say much about now.
pub fn is_stale(captured_at: i64, now: i64) -> bool {
    now - captured_at > STALE_AFTER_SECS
}

/// Build a snapshot from the file the statusline hook writes, plus the
/// ChatGPT limits from Codex's logs when that is switched on.
pub fn load_snapshot() -> Snapshot {
    let settings = Settings::load();
    let now = now();
    let mut snap = load_claude(settings.thresholds, now);
    if settings.chatgpt {
        if let Some(reading) = crate::chatgpt::latest(now) {
            let stale = is_stale(reading.captured_at, now);
            snap.limits.extend(reading.limits.into_iter().map(|l| Limit { stale, ..l }));
            snap.chatgpt = Some(ChatGptInfo { plan: reading.plan, updated_at: reading.captured_at, stale });
        }
    }
    snap
}

fn load_claude(thresholds: Thresholds, now: i64) -> Snapshot {
    let mut snap = Snapshot { source: "statusline", thresholds, ..Default::default() };

    let Some(path) = usage_file() else {
        snap.error = Some("Home directory not found.".into());
        return snap;
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return snap; // no data yet; the UI explains what to do
    };
    let Ok(doc) = serde_json::from_str::<Value>(&text) else {
        snap.error = Some("Usage file is unreadable; it will be rewritten on the next Claude Code update.".into());
        return snap;
    };

    snap.updated_at = doc.get("captured_at").and_then(Value::as_i64).unwrap_or(0);
    snap.stale = is_stale(snap.updated_at, now);
    if let Some(rl) = doc.get("rate_limits") {
        snap.limits = parse_limits(rl, now);
    }
    for limit in &mut snap.limits {
        limit.captured_at = snap.updated_at;
        limit.stale = snap.stale;
    }
    snap
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn simultaneous_settings_changes_are_all_kept() {
        let dir = std::env::temp_dir().join(format!("claude-usage-meter-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("settings.json");
        std::thread::scope(|scope| {
            // The background loop saving a window position...
            scope.spawn(|| (0..300).for_each(|i| drop(Settings::update_at(&path, |s| s.mini_pos = Some((i, i))).unwrap())));
            // ...while the Settings view flips a switch.
            scope.spawn(|| {
                for i in 0..300 {
                    let on = i % 2 == 0;
                    Settings::update_at(&path, |s| s.show_cpu = on).unwrap();
                    assert_eq!(Settings::load_from(&path).show_cpu, on);
                }
            });
        });
        let end = Settings::load_from(&path);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((end.mini_pos, end.show_cpu), (Some((299, 299)), false));
    }

    #[test]
    fn parses_live_window() {
        let rl = json!({"five_hour": {"used_percentage": 42.5, "resets_at": 2000}});
        let l = &parse_limits(&rl, 1000)[0];
        assert_eq!(l.used_pct, 42.5);
        assert_eq!(l.resets_at, Some(2000));
        assert_eq!((l.label.as_str(), l.short.as_str()), ("5-hour", "5h"));
    }

    #[test]
    fn expired_window_reads_as_empty() {
        let rl = json!({"seven_day": {"used_percentage": 88, "resets_at": 500}});
        let l = &parse_limits(&rl, 1000)[0];
        assert_eq!(l.used_pct, 0.0);
        assert_eq!(l.resets_at, None);
    }

    #[test]
    fn out_of_range_is_clamped() {
        let rl = json!({"five_hour": {"used_percentage": 140}});
        assert_eq!(parse_limits(&rl, 0)[0].used_pct, 100.0);
    }

    #[test]
    fn unknown_windows_are_kept_named_and_ordered() {
        let rl = json!({
            "seven_day_opus": {"used_percentage": 30, "resets_at": 9000},
            "spend_limit": {"limit_usd": 50},
            "seven_day": {"used_percentage": 20},
            "five_hour": {"used_percentage": 10},
            "monthly_extra": {"used_percentage": 5}
        });
        let limits = parse_limits(&rl, 0);
        let keys: Vec<&str> = limits.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(keys, ["five_hour", "seven_day", "monthly_extra", "seven_day_opus"]);
        assert_eq!(limits[3].label, "Opus 7-day");
        assert_eq!(limits[3].short, "Opus");
        assert_eq!(limits[2].label, "Monthly Extra");
    }
}
