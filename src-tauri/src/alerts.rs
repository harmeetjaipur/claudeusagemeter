//! Decides when to show a desktop notification. Pure logic plus a small state
//! file (`alerts.json`) so each event is announced once, even across restarts.

use crate::sessions::Session;
use crate::usage::{self, Limit, Settings, Snapshot};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Context fullness at which a session is flagged, and the level it must drop
/// below (after a compact or clear) before it can be flagged again.
const CONTEXT_WARN: f64 = 80.0;
const CONTEXT_REARM: f64 = 60.0;
/// How long after a window ends its reset is still worth announcing.
const RESET_NEWS_SECS: i64 = 15 * 60;

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct LimitState {
    /// Reset time of the window these flags belong to.
    pub window: Option<i64>,
    /// Highest threshold already announced for this window.
    pub announced: f64,
    pub pace_announced: bool,
    pub last_used: f64,
}

#[derive(Serialize, Deserialize, Default, Clone, PartialEq, Debug)]
#[serde(default)]
pub struct State {
    pub limits: BTreeMap<String, LimitState>,
    /// Sessions whose nearly-full context has been announced.
    pub sessions: BTreeMap<String, bool>,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Notice {
    pub title: String,
    pub body: String,
}

pub fn load_state() -> State {
    usage::alerts_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_state(state: &State) {
    if let (Some(path), Ok(text)) = (usage::alerts_file(), serde_json::to_string(state)) {
        let _ = usage::write_atomic(&path, text.as_bytes());
    }
}

pub fn format_duration(seconds: i64) -> String {
    let (d, h, m) = (seconds / 86400, (seconds % 86400) / 3600, (seconds % 3600) / 60);
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m}m")
    } else {
        format!("{}m", m.max(1))
    }
}

fn same_window(a: Option<i64>, b: Option<i64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => (a - b).abs() < 300,
        (None, None) => true,
        _ => false,
    }
}

fn limit_notices(limit: &Limit, state: &mut LimitState, settings: &Settings, now: i64, out: &mut Vec<Notice>) {
    let (warn, crit) = (settings.thresholds.warn, settings.thresholds.crit);

    // A different reset time means the previous window ended.
    if !same_window(state.window, limit.resets_at) {
        // Announce only a reset that has just happened, not one discovered
        // hours later when fresh data finally arrives.
        let recent = state.window.is_some_and(|ended| now - ended <= RESET_NEWS_SECS);
        if settings.notify_reset && recent && state.last_used >= warn {
            out.push(Notice {
                title: format!("{} limit has reset", limit.label),
                body: format!("You were at {}%. The window has started again.", state.last_used.round() as i64),
            });
        }
        *state = LimitState { window: limit.resets_at, ..Default::default() };
    }
    // Follow small drifts in the reported reset time so they cannot add up to
    // what looks like a new window.
    state.window = limit.resets_at;
    state.last_used = limit.used_pct;

    let reset_text = match limit.resets_at {
        Some(t) if t > now => format!("Resets in {}.", format_duration(t - now)),
        _ => String::new(),
    };

    let level = if limit.used_pct >= crit {
        crit
    } else if limit.used_pct >= warn {
        warn
    } else {
        0.0
    };
    if level > state.announced {
        state.announced = level;
        if settings.notify_thresholds {
            out.push(Notice {
                title: format!("{} limit at {}%", limit.label, limit.used_pct.round() as i64),
                body: reset_text.clone(),
            });
        }
    }

    // Pace: on course to hit the limit soon, where "soon" is a tenth of the
    // window (30 minutes of a 5-hour window).
    if let (Some(f), Some(window)) = (&limit.forecast, limit.window_secs) {
        let soon = window / 10;
        let due = f.hits_before_reset && limit.used_pct < 100.0 && f.secs_to_limit.is_some_and(|s| s <= soon);
        if due && !state.pace_announced {
            state.pace_announced = true;
            if settings.notify_pace {
                out.push(Notice {
                    title: format!("{} limit in about {}", limit.label, format_duration(f.secs_to_limit.unwrap_or(0))),
                    body: format!("At the current pace. Now at {}%. {}", limit.used_pct.round() as i64, reset_text),
                });
            }
        }
    }
}

/// Work out which notifications are due, updating `state` so they are not repeated.
pub fn evaluate(
    snap: &Snapshot,
    sessions: &BTreeMap<String, Session>,
    settings: &Settings,
    state: &mut State,
    now: i64,
) -> Vec<Notice> {
    let mut out = Vec::new();
    // Old data says nothing about now; stay quiet rather than alarm late.
    // Claude and ChatGPT readings arrive separately, so each limit is judged
    // by its own age.
    let quiet = |l: &Limit| l.stale || (snap.stale && l.provider != "chatgpt");
    for limit in snap.limits.iter().filter(|l| !quiet(l)) {
        let entry = state.limits.entry(limit.key.clone()).or_default();
        limit_notices(limit, entry, settings, now, &mut out);
    }

    for (id, session) in sessions {
        let Some(context) = session.context_pct else { continue };
        let announced = state.sessions.get(id).copied().unwrap_or(false);
        if context >= CONTEXT_WARN && !announced {
            state.sessions.insert(id.clone(), true);
            if settings.notify_context && now - session.updated_at < 600 {
                out.push(Notice {
                    title: format!("Context {}% full in {}", context.round() as i64, session.project),
                    body: "This session is close to compacting its conversation.".into(),
                });
            }
        } else if context < CONTEXT_REARM && announced {
            state.sessions.insert(id.clone(), false);
        }
    }
    state.sessions.retain(|id, _| sessions.contains_key(id));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::Forecast;

    fn limit(used: f64, resets_at: i64) -> Limit {
        Limit {
            key: "five_hour".into(),
            label: "5-hour".into(),
            short: "5h".into(),
            used_pct: used,
            resets_at: Some(resets_at),
            window_secs: Some(18000),
            ..Default::default()
        }
    }

    fn snap(l: Limit) -> Snapshot {
        Snapshot { limits: vec![l], ..Default::default() }
    }

    fn titles(notices: &[Notice]) -> Vec<&str> {
        notices.iter().map(|n| n.title.as_str()).collect()
    }

    #[test]
    fn each_threshold_is_announced_once_per_window() {
        let (settings, mut state, none) = (Settings::default(), State::default(), BTreeMap::new());
        assert!(evaluate(&snap(limit(50.0, 9000)), &none, &settings, &mut state, 100).is_empty());
        assert_eq!(titles(&evaluate(&snap(limit(72.0, 9000)), &none, &settings, &mut state, 200)), ["5-hour limit at 72%"]);
        assert!(evaluate(&snap(limit(75.0, 9000)), &none, &settings, &mut state, 300).is_empty());
        assert_eq!(titles(&evaluate(&snap(limit(91.0, 9000)), &none, &settings, &mut state, 400)), ["5-hour limit at 91%"]);
        assert!(evaluate(&snap(limit(95.0, 9000)), &none, &settings, &mut state, 500).is_empty());
    }

    #[test]
    fn reset_is_announced_after_heavy_use_and_rearms_thresholds() {
        let (settings, mut state, none) = (Settings::default(), State::default(), BTreeMap::new());
        evaluate(&snap(limit(88.0, 9000)), &none, &settings, &mut state, 100);
        let after = evaluate(&snap(limit(2.0, 27000)), &none, &settings, &mut state, 9100);
        assert_eq!(titles(&after), ["5-hour limit has reset"]);
        assert_eq!(titles(&evaluate(&snap(limit(71.0, 27000)), &none, &settings, &mut state, 9500)), ["5-hour limit at 71%"]);
    }

    #[test]
    fn pace_alert_fires_once_when_the_limit_is_close() {
        let (settings, mut state, none) = (Settings::default(), State::default(), BTreeMap::new());
        let mut l = limit(60.0, 9000);
        l.forecast = Some(Forecast {
            rate_per_hour: 120.0,
            basis: "recent",
            secs_to_limit: Some(1200),
            hits_before_reset: true,
            projected_pct: 100.0,
            idle: false,
        });
        assert_eq!(titles(&evaluate(&snap(l.clone()), &none, &settings, &mut state, 100)), ["5-hour limit in about 20m"]);
        assert!(evaluate(&snap(l), &none, &settings, &mut state, 200).is_empty());
    }

    #[test]
    fn stale_data_and_switched_off_settings_stay_quiet() {
        let none = BTreeMap::new();
        let mut stale = snap(limit(95.0, 9000));
        stale.stale = true;
        assert!(evaluate(&stale, &none, &Settings::default(), &mut State::default(), 100).is_empty());

        let quiet = Settings { notify_thresholds: false, ..Default::default() };
        assert!(evaluate(&snap(limit(95.0, 9000)), &none, &quiet, &mut State::default(), 100).is_empty());
    }

    #[test]
    fn full_context_is_announced_once_until_it_drops() {
        let (settings, mut state) = (Settings::default(), State::default());
        let session = |context| Session {
            project: "site".into(),
            model: "Opus".into(),
            context_pct: Some(context),
            cost_usd: None,
            updated_at: 100,
        };
        let empty = Snapshot::default();
        let mut sessions = BTreeMap::from([("abc".to_string(), session(85.0))]);
        assert_eq!(titles(&evaluate(&empty, &sessions, &settings, &mut state, 150)), ["Context 85% full in site"]);
        assert!(evaluate(&empty, &sessions, &settings, &mut state, 160).is_empty());
        sessions.insert("abc".into(), session(20.0));
        assert!(evaluate(&empty, &sessions, &settings, &mut state, 170).is_empty());
        sessions.insert("abc".into(), session(90.0));
        assert_eq!(evaluate(&empty, &sessions, &settings, &mut state, 180).len(), 1);
    }
}
