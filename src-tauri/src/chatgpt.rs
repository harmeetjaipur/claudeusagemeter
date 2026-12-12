//! ChatGPT plan usage, read from the Codex CLI's local session logs.
//!
//! Codex runs on a ChatGPT plan and writes each session to
//! `~/.codex/sessions/YYYY/MM/DD/rollout-*.jsonl` (or under `$CODEX_HOME`).
//! After each turn it logs a `token_count` event whose `rate_limits` carry the
//! plan's usage windows, the same figures Codex's `/status` shows. Only the end
//! of the newest few logs is read, only lines carrying `rate_limits` are parsed,
//! and nothing else from them is kept. Codex's sign-in file is never opened and
//! nothing goes over the network.
//!
//! Chats in the ChatGPT app or website leave no record on this computer, so
//! they are only counted where the plan's Codex limits count them.

use crate::usage::{self, Limit};
use serde_json::Value;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

/// How many of the most recent day folders to look in. A session is filed
/// under the day it started, so a long one can still be writing to an older folder.
const DAYS_TO_SCAN: usize = 3;
/// How many of the newest logs to try before giving up.
const FILES_TO_TRY: usize = 6;
/// How much of the end of each log to read.
const TAIL_BYTES: u64 = 1024 * 1024;

#[derive(Clone, PartialEq, Debug, Default)]
pub struct Reading {
    pub captured_at: i64,
    /// The ChatGPT plan, for example "plus" or "pro".
    pub plan: Option<String>,
    /// Windows in order of length, shortest first.
    pub limits: Vec<Limit>,
}

/// `$CODEX_HOME`, or `~/.codex`.
pub fn codex_home() -> Option<PathBuf> {
    std::env::var_os("CODEX_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| usage::home_dir().map(|h| h.join(".codex")))
}

/// A log file worth reading, with what identifies its current contents.
#[derive(Clone, PartialEq, Debug)]
struct Candidate {
    path: PathBuf,
    modified: SystemTime,
    len: u64,
}

/// Sub-folders of `dir`, newest name first (the names are dates).
fn subdirs_desc(dir: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|it| it.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect())
        .unwrap_or_default();
    dirs.sort_by(|a, b| b.file_name().cmp(&a.file_name()));
    dirs
}

/// The newest session logs, most recently written first.
fn candidates(sessions: &Path) -> Vec<Candidate> {
    let mut days = Vec::new();
    'outer: for year in subdirs_desc(sessions) {
        for month in subdirs_desc(&year) {
            for day in subdirs_desc(&month) {
                days.push(day);
                if days.len() >= DAYS_TO_SCAN {
                    break 'outer;
                }
            }
        }
    }
    let mut files: Vec<Candidate> = days
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|it| it.flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some(Candidate { path: e.path(), modified: meta.modified().ok()?, len: meta.len() })
        })
        .collect();
    files.sort_by(|a, b| b.modified.cmp(&a.modified));
    files.truncate(FILES_TO_TRY);
    files
}

/// The last `TAIL_BYTES` of a file, without a partial first line.
fn read_tail(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    let start = len.saturating_sub(TAIL_BYTES);
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if start > 0 {
        text.split_once('\n').map(|(_, rest)| rest.to_string())
    } else {
        Some(text)
    }
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian calendar).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

/// Parse a UTC timestamp such as `2026-12-12T19:47:12.708Z` to Unix seconds.
fn parse_utc(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() < 19 || b[4] != b'-' || b[7] != b'-' || b[10] != b'T' || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let num = |r: std::ops::Range<usize>| text.get(r)?.parse::<i64>().ok();
    let (y, mo, d) = (num(0..4)?, num(5..7)?, num(8..10)?);
    let (h, mi, s) = (num(11..13)?, num(14..16)?, num(17..19)?);
    if !(1..=12).contains(&mo) || !(1..=31).contains(&d) || h > 23 || mi > 59 || s > 60 {
        return None;
    }
    Some(days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + s)
}

/// Key, label and short label for a window of the given length.
fn describe(minutes: Option<i64>) -> (String, String, String) {
    match minutes {
        Some(300) => ("chatgpt_five_hour".into(), "ChatGPT 5-hour".into(), "GPT5h".into()),
        Some(10080) => ("chatgpt_seven_day".into(), "ChatGPT 7-day".into(), "GPT7d".into()),
        Some(m) if m > 0 && m % 1440 == 0 => {
            (format!("chatgpt_{m}m"), format!("ChatGPT {}-day", m / 1440), format!("GPT{}d", m / 1440))
        }
        Some(m) if m > 0 && m % 60 == 0 => {
            (format!("chatgpt_{m}m"), format!("ChatGPT {}-hour", m / 60), format!("GPT{}h", m / 60))
        }
        Some(m) if m > 0 => (format!("chatgpt_{m}m"), format!("ChatGPT {m}-minute"), format!("GPT{m}m")),
        _ => ("chatgpt".into(), "ChatGPT".into(), "GPT".into()),
    }
}

/// One window (`primary` or `secondary`) of a `rate_limits` record. A window
/// whose reset time has passed counts as empty, as on the Claude side.
fn parse_window(window: &Value, captured_at: i64, now: i64) -> Option<Limit> {
    let used = window.get("used_percent")?.as_f64()?;
    let minutes = window.get("window_minutes").and_then(Value::as_i64);
    // Newer Codex versions give the reset time; older ones the seconds left.
    let resets_at = window
        .get("resets_at")
        .and_then(Value::as_i64)
        .or_else(|| window.get("resets_in_seconds").and_then(Value::as_i64).map(|s| captured_at + s));
    let mut limit = Limit {
        provider: "chatgpt",
        captured_at,
        used_pct: used.clamp(0.0, 100.0),
        resets_at,
        ..Default::default()
    };
    expire(&mut limit, now);
    let (key, label, short) = describe(minutes);
    Some(Limit {
        key,
        label,
        short,
        window_secs: minutes.filter(|m| *m > 0).map(|m| m * 60),
        ..limit
    })
}

/// A window whose reset time has passed is empty from that moment on, so its
/// reading is dated at the reset (keeping history honest), not at the capture.
fn expire(limit: &mut Limit, now: i64) {
    if let Some(t) = limit.resets_at.filter(|t| *t <= now) {
        limit.used_pct = 0.0;
        limit.resets_at = None;
        limit.captured_at = limit.captured_at.max(t);
    }
}

/// Read one log line, if it is a usage record.
fn parse_line(line: &str, fallback_time: i64, now: i64) -> Option<Reading> {
    if !line.contains("\"rate_limits\"") {
        return None;
    }
    let doc: Value = serde_json::from_str(line).ok()?;
    let payload = doc.get("payload").unwrap_or(&doc);
    let rl = payload.get("rate_limits").filter(|v| v.is_object())?;
    let captured_at = doc.get("timestamp").and_then(Value::as_str).and_then(parse_utc).unwrap_or(fallback_time);
    let mut limits: Vec<Limit> = ["primary", "secondary"]
        .iter()
        .filter_map(|k| rl.get(*k))
        .filter_map(|w| parse_window(w, captured_at, now))
        .collect();
    if limits.is_empty() {
        return None; // for example Codex used with an API key, which has no plan limits
    }
    limits.sort_by_key(|l| l.window_secs.unwrap_or(i64::MAX));
    limits.dedup_by(|a, b| a.key == b.key);
    let plan = rl.get("plan_type").and_then(Value::as_str).filter(|p| !p.is_empty()).map(str::to_string);
    Some(Reading { captured_at, plan, limits })
}

/// The newest usage record in a log's text.
fn latest_in(text: &str, fallback_time: i64, now: i64) -> Option<Reading> {
    text.lines().rev().find_map(|line| parse_line(line, fallback_time, now))
}

fn unix(t: SystemTime) -> i64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// What was found last time, keyed by the logs it was found in, so the 2-second
/// poll only lists a few folders unless Codex has written something new.
static CACHE: Mutex<Option<(Vec<Candidate>, Option<Reading>)>> = Mutex::new(None);

fn find(files: &[Candidate], now: i64) -> Option<Reading> {
    files.iter().find_map(|f| latest_in(&read_tail(&f.path)?, unix(f.modified), now))
}

/// The most recent ChatGPT usage Codex has logged, if any.
pub fn latest(now: i64) -> Option<Reading> {
    let sessions = codex_home()?.join("sessions");
    let files = candidates(&sessions);
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    let reading = match cache.as_ref() {
        Some((seen, reading)) if *seen == files => reading.clone(),
        _ => {
            let reading = find(&files, now);
            *cache = Some((files, reading.clone()));
            reading
        }
    };
    // A window may have reset since the record was cached.
    reading.map(|mut r| {
        r.limits.iter_mut().for_each(|l| expire(l, now));
        r
    })
}

/// A short description for Settings of what was found.
pub fn status(now: i64) -> String {
    let Some(home) = codex_home().filter(|h| h.is_dir()) else {
        return "Codex not found on this computer. Install it and sign in with your ChatGPT account.".into();
    };
    match latest(now) {
        Some(r) => {
            let plan = r.plan.map(|p| format!("ChatGPT {} plan", capitalise(&p))).unwrap_or_else(|| "ChatGPT plan".into());
            let age = (now - r.captured_at).max(0);
            let when = if age < 60 { "just now".into() } else { format!("{} ago", crate::alerts::format_duration(age)) };
            format!("{plan}, last reported by Codex {when}.")
        }
        None if home.join("sessions").is_dir() => {
            "No plan usage in Codex's recent logs yet. Use Codex signed in with ChatGPT and it will appear.".into()
        }
        None => "Codex has not run yet. Use it once, signed in with ChatGPT.".into(),
    }
}

fn capitalise(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: &str = r#"{"timestamp":"2026-12-12T19:47:12.708Z","type":"event_msg","payload":{"type":"token_count","info":{"total_token_usage":{}},"rate_limits":{"limit_id":"codex","primary":{"used_percent":6.0,"window_minutes":10080,"resets_at":1797659415},"secondary":null,"plan_type":"plus"}}}"#;

    #[test]
    fn parses_timestamps() {
        assert_eq!(parse_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_utc("2026-12-12T19:47:12.708Z"), Some(1_797_104_832));
        assert_eq!(parse_utc("2024-02-29T12:00:00Z"), Some(1_709_208_000));
        assert_eq!(parse_utc("not a time"), None);
    }

    #[test]
    fn reads_current_record() {
        let r = parse_line(LINE, 0, 1_797_104_900).unwrap();
        assert_eq!(r.captured_at, 1_797_104_832);
        assert_eq!(r.plan.as_deref(), Some("plus"));
        assert_eq!(r.limits.len(), 1);
        let l = &r.limits[0];
        assert_eq!((l.key.as_str(), l.label.as_str(), l.short.as_str()), ("chatgpt_seven_day", "ChatGPT 7-day", "GPT7d"));
        assert_eq!((l.used_pct, l.resets_at, l.window_secs), (6.0, Some(1_797_659_415), Some(604_800)));
        assert_eq!((l.provider, l.captured_at), ("chatgpt", 1_797_104_832));
    }

    #[test]
    fn reads_older_format_with_two_windows() {
        let line = r#"{"timestamp":"2025-09-01T10:00:00Z","type":"event_msg","payload":{"type":"token_count","rate_limits":{"primary":{"used_percent":120,"window_minutes":300,"resets_in_seconds":600},"secondary":{"used_percent":40.5,"window_minutes":10080,"resets_in_seconds":86400}}}}"#;
        let t = parse_utc("2025-09-01T10:00:00Z").unwrap();
        let r = parse_line(line, 0, t + 10).unwrap();
        let keys: Vec<&str> = r.limits.iter().map(|l| l.key.as_str()).collect();
        assert_eq!(keys, ["chatgpt_five_hour", "chatgpt_seven_day"]);
        assert_eq!(r.limits[0].used_pct, 100.0, "clamped");
        assert_eq!(r.limits[0].resets_at, Some(t + 600));
        assert_eq!(r.plan, None);
    }

    #[test]
    fn expired_window_reads_as_empty() {
        let r = parse_line(LINE, 0, 1_797_700_000).unwrap();
        assert_eq!((r.limits[0].used_pct, r.limits[0].resets_at), (0.0, None));
        // Dated at the reset, so history does not show 0% back at the capture.
        assert_eq!(r.limits[0].captured_at, 1_797_659_415);
        assert_eq!(r.captured_at, 1_797_104_832, "the reading itself keeps its own age");
    }

    #[test]
    fn ignores_other_lines_and_empty_limits() {
        assert!(parse_line(r#"{"type":"response_item","payload":{"text":"hello"}}"#, 0, 0).is_none());
        assert!(parse_line(r#"{"payload":{"rate_limits":null}}"#, 0, 0).is_none());
        assert!(parse_line(r#"{"payload":{"rate_limits":{"primary":null,"secondary":null}}}"#, 0, 0).is_none());
        assert!(parse_line("\"rate_limits\" but not json", 0, 0).is_none());
    }

    #[test]
    fn newest_record_wins() {
        let older = LINE.replace("6.0", "3.0").replace("19:47:12", "17:43:12");
        let text = format!("{older}\n{{\"type\":\"other\"}}\n{LINE}\n{{\"type\":\"turn_context\"}}\n");
        assert_eq!(latest_in(&text, 0, 0).unwrap().limits[0].used_pct, 6.0);
    }

    #[test]
    fn names_unusual_windows() {
        assert_eq!(describe(Some(1440)).1, "ChatGPT 1-day");
        assert_eq!(describe(Some(120)).2, "GPT2h");
        assert_eq!(describe(Some(45)).0, "chatgpt_45m");
        assert_eq!(describe(None).1, "ChatGPT");
    }
}
