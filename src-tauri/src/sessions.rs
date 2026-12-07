//! Opt-in session details: which projects and models are using the limit, and
//! how full each session's context window is.
//!
//! Recorded only when the user turns on "session details". Stored in
//! `~/.claude-usage-meter/sessions.json`. Of each project path only the folder
//! name is kept, never the full path, and no conversation content is read.

use crate::usage;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

const SESSION_KEEP_SECS: i64 = 24 * 3600;
const DAYS_KEPT: i64 = 14;
const MAX_SESSIONS: usize = 50;
/// Separates project and model in a breakdown key.
const SEP: char = '\u{1f}';

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug)]
pub struct Session {
    /// Folder name of the project the session runs in.
    pub project: String,
    pub model: String,
    /// How full the context window is, 0 to 100.
    pub context_pct: Option<f64>,
    pub cost_usd: Option<f64>,
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Default, Debug)]
#[serde(default)]
pub struct Store {
    /// Keyed by a short prefix of Claude Code's session id.
    pub sessions: BTreeMap<String, Session>,
    /// Day number (days since 1970, UTC) -> "project<sep>model" -> points of
    /// the 5-hour limit that were used.
    pub days: BTreeMap<i64, BTreeMap<String, f64>>,
}

/// A 5-hour reading: percent used and when the window resets.
pub type Reading = (f64, Option<i64>);

pub fn load() -> Store {
    usage::sessions_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn clean(text: &str, max: usize) -> String {
    text.chars().filter(|c| !c.is_control()).take(max).collect::<String>().trim().to_string()
}

fn folder_name(path: &str) -> String {
    let name = path.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("");
    let name = clean(name, 60);
    if name.is_empty() { "unknown".into() } else { name }
}

/// How many points of the limit were used between two readings. A new window
/// (different reset time) starts again from zero; a first-ever reading counts
/// for nothing because we cannot tell who used it.
pub fn used_between(previous: Option<Reading>, current: Option<Reading>) -> f64 {
    match (previous, current) {
        (Some((old, old_reset)), Some((new, new_reset))) => {
            let same_window = match (old_reset, new_reset) {
                (Some(a), Some(b)) => (a - b).abs() < 300,
                _ => true,
            };
            if same_window { (new - old).max(0.0) } else { new.max(0.0) }
        }
        _ => 0.0,
    }
}

/// Update the store from one status line document.
pub fn apply(store: &mut Store, doc: &Value, previous: Option<Reading>, current: Option<Reading>, now: i64) {
    let Some(id) = doc.get("session_id").and_then(Value::as_str) else { return };
    let key: String = id.chars().filter(|c| c.is_ascii_alphanumeric()).take(12).collect();
    if key.is_empty() {
        return;
    }
    let path = doc
        .pointer("/workspace/project_dir")
        .or_else(|| doc.pointer("/workspace/current_dir"))
        .or_else(|| doc.get("cwd"))
        .and_then(Value::as_str)
        .unwrap_or("");
    let project = folder_name(path);
    let model = clean(
        doc.pointer("/model/display_name").or_else(|| doc.pointer("/model/id")).and_then(Value::as_str).unwrap_or("unknown"),
        40,
    );

    store.sessions.insert(
        key,
        Session {
            project: project.clone(),
            model: model.clone(),
            context_pct: doc.pointer("/context_window/used_percentage").and_then(Value::as_f64),
            cost_usd: doc.pointer("/cost/total_cost_usd").and_then(Value::as_f64),
            updated_at: now,
        },
    );

    let used = used_between(previous, current);
    if used > 0.0 {
        let day = store.days.entry(now.div_euclid(86400)).or_default();
        *day.entry(format!("{project}{SEP}{model}")).or_insert(0.0) += used;
    }

    store.sessions.retain(|_, s| now - s.updated_at <= SESSION_KEEP_SECS);
    while store.sessions.len() > MAX_SESSIONS {
        let oldest = store.sessions.iter().min_by_key(|(_, s)| s.updated_at).map(|(k, _)| k.clone());
        match oldest {
            Some(k) => store.sessions.remove(&k),
            None => break,
        };
    }
    let first_day = now.div_euclid(86400) - DAYS_KEPT;
    store.days.retain(|day, _| *day > first_day);
}

/// Called by the status line hook for each document, when the user has opted in.
pub fn record(doc: &Value, previous: Option<Reading>, current: Option<Reading>, now: i64) {
    let mut store = load();
    apply(&mut store, doc, previous, current, now);
    // The user may have switched session details off while this ran; if so,
    // do not bring the just-deleted file back.
    if !usage::Settings::load().session_details {
        return;
    }
    if let (Some(path), Ok(text)) = (usage::sessions_file(), serde_json::to_string(&store)) {
        let _ = usage::write_atomic(&path, text.as_bytes());
    }
}

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Share {
    pub name: String,
    /// Points of the 5-hour limit used.
    pub points: f64,
    /// Share of everything recorded in the period, 0 to 100.
    pub share: f64,
}

#[derive(Serialize, Clone, PartialEq, Debug, Default)]
pub struct Breakdown {
    pub by_project: Vec<Share>,
    pub by_model: Vec<Share>,
}

fn shares(totals: BTreeMap<String, f64>) -> Vec<Share> {
    let sum: f64 = totals.values().sum();
    let mut rows: Vec<Share> = totals
        .into_iter()
        .map(|(name, points)| Share { name, points, share: if sum > 0.0 { points / sum * 100.0 } else { 0.0 } })
        .collect();
    rows.sort_by(|a, b| b.points.total_cmp(&a.points));
    rows.truncate(8);
    rows
}

/// What used the limit over the last `days` days, by project and by model.
pub fn breakdown(store: &Store, now: i64, days: i64) -> Breakdown {
    let first_day = now.div_euclid(86400) - days;
    let (mut projects, mut models) = (BTreeMap::new(), BTreeMap::new());
    for (_, entries) in store.days.iter().filter(|(day, _)| **day > first_day) {
        for (key, points) in entries {
            let (project, model) = key.split_once(SEP).unwrap_or((key, "unknown"));
            *projects.entry(project.to_string()).or_insert(0.0) += points;
            *models.entry(model.to_string()).or_insert(0.0) += points;
        }
    }
    Breakdown { by_project: shares(projects), by_model: shares(models) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(session: &str, dir: &str, model: &str, context: f64) -> Value {
        json!({
            "session_id": session,
            "workspace": {"project_dir": dir},
            "model": {"display_name": model},
            "context_window": {"used_percentage": context},
            "cost": {"total_cost_usd": 1.25}
        })
    }

    #[test]
    fn keeps_only_the_folder_name() {
        assert_eq!(folder_name(r"C:\Users\someone\secret client\app"), "app");
        assert_eq!(folder_name("/home/someone/work/site/"), "site");
        assert_eq!(folder_name(""), "unknown");
    }

    #[test]
    fn usage_between_readings() {
        assert_eq!(used_between(Some((10.0, Some(1000))), Some((14.0, Some(1000)))), 4.0);
        assert_eq!(used_between(Some((90.0, Some(1000))), Some((3.0, Some(19000)))), 3.0, "new window");
        assert_eq!(used_between(Some((10.0, Some(1000))), Some((8.0, Some(1000)))), 0.0);
        assert_eq!(used_between(None, Some((40.0, Some(1000)))), 0.0, "first reading is nobody's");
    }

    #[test]
    fn attributes_usage_and_tracks_sessions() {
        let mut store = Store::default();
        let now = 20_000 * 86400 + 100;
        apply(&mut store, &doc("aaaa-1111", "/w/site", "Opus", 30.0), Some((10.0, Some(5))), Some((16.0, Some(5))), now);
        apply(&mut store, &doc("bbbb-2222", "/w/game", "Sonnet", 82.0), Some((16.0, Some(5))), Some((18.0, Some(5))), now + 60);
        apply(&mut store, &doc("aaaa-1111", "/w/site", "Opus", 35.0), Some((18.0, Some(5))), Some((20.0, Some(5))), now + 120);

        assert_eq!(store.sessions.len(), 2);
        assert_eq!(store.sessions["aaaa1111"].context_pct, Some(35.0));

        let b = breakdown(&store, now + 200, 7);
        assert_eq!(b.by_project[0].name, "site");
        assert_eq!(b.by_project[0].points, 8.0);
        assert_eq!(b.by_project[0].share, 80.0);
        assert_eq!(b.by_model[1].name, "Sonnet");
    }

    #[test]
    fn old_sessions_and_days_are_dropped() {
        let mut store = Store::default();
        let now = 20_000 * 86400;
        apply(&mut store, &doc("old", "/w/a", "Opus", 1.0), Some((0.0, None)), Some((5.0, None)), now - 20 * 86400);
        apply(&mut store, &doc("new", "/w/b", "Opus", 1.0), Some((0.0, None)), Some((5.0, None)), now);
        assert_eq!(store.sessions.len(), 1);
        assert_eq!(store.days.len(), 1);
    }
}
