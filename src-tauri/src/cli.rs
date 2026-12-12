//! Command-line entry points, so scripts, other widgets and Claude Code itself
//! can use the numbers without the window: `--json`, `--check`, `--prompt-hook`.

use crate::alerts::format_duration;
use crate::history;
use crate::usage::{self, Limit, Snapshot};

/// The current snapshot with forecasts, as the app sees it.
pub fn snapshot() -> Snapshot {
    let mut snap = usage::load_snapshot();
    history::enrich(&mut snap, usage::now());
    snap
}

/// `--json`: print everything the app knows as one JSON document.
pub fn json() -> i32 {
    match serde_json::to_string_pretty(&snapshot()) {
        Ok(text) => {
            println!("{text}");
            0
        }
        Err(_) => 1,
    }
}

#[derive(PartialEq, Debug)]
pub enum Verdict {
    /// Plenty of room.
    Ok,
    /// On course to reach a limit before it resets.
    OnPace,
    /// At or above the threshold.
    Over,
    /// No data, or data too old to judge.
    Unknown,
}

impl Verdict {
    pub fn exit_code(&self) -> i32 {
        match self {
            Verdict::Ok => 0,
            Verdict::OnPace => 1,
            Verdict::Over => 2,
            Verdict::Unknown => 3,
        }
    }
}

fn describe(limit: &Limit, now: i64) -> String {
    let mut text = format!("{} limit at {}%", limit.label, limit.used_pct.round() as i64);
    if let Some(t) = limit.resets_at.filter(|t| *t > now) {
        text.push_str(&format!(", resets in {}", format_duration(t - now)));
    }
    if let Some(f) = &limit.forecast {
        if f.hits_before_reset && limit.used_pct < 100.0 {
            if let Some(secs) = f.secs_to_limit {
                text.push_str(&format!(", on pace to run out in {}", format_duration(secs)));
            }
        }
    }
    text
}

/// Judge the snapshot against a threshold (percent). Returns the verdict and a
/// one-line summary of the limits that matter.
pub fn judge(snap: &Snapshot, threshold: f64, now: i64) -> (Verdict, String) {
    judge_with(snap, threshold, now, false)
}

/// With `soon_only`, a limit counts as "on pace" only when it would run out
/// within a tenth of its window (30 minutes of the 5-hour window), the same
/// rule the pace notification uses.
pub fn judge_with(snap: &Snapshot, threshold: f64, now: i64, soon_only: bool) -> (Verdict, String) {
    if snap.limits.is_empty() {
        return (Verdict::Unknown, "No usage data yet.".into());
    }
    if snap.stale {
        let age = format_duration((now - snap.updated_at).max(0));
        return (Verdict::Unknown, format!("Usage data is {age} old; cannot judge."));
    }
    // ChatGPT readings arrive separately; an old one says nothing about now.
    let limits: Vec<&Limit> = snap.limits.iter().filter(|l| !l.stale).collect();
    if limits.is_empty() {
        return (Verdict::Unknown, "No recent usage data.".into());
    }
    let over: Vec<&Limit> = limits.iter().copied().filter(|l| l.used_pct >= threshold).collect();
    let pacing: Vec<&Limit> = limits
        .iter()
        .copied()
        .filter(|l| {
            l.used_pct < threshold
                && l.forecast.as_ref().is_some_and(|f| {
                    let soon = match (f.secs_to_limit, l.window_secs) {
                        (Some(secs), Some(window)) => secs <= window / 10,
                        _ => false,
                    };
                    f.hits_before_reset && (soon || !soon_only)
                })
        })
        .collect();

    let (verdict, shown) = if !over.is_empty() {
        (Verdict::Over, over.iter().chain(pacing.iter()).copied().collect::<Vec<_>>())
    } else if !pacing.is_empty() {
        (Verdict::OnPace, pacing)
    } else {
        (Verdict::Ok, limits.iter().copied().take(2).collect())
    };
    let summary = shown.iter().map(|l| describe(l, now)).collect::<Vec<_>>().join("; ");
    (verdict, summary)
}

/// `--check [percent]`: print a one-line summary and exit 0 (fine), 1 (on pace
/// to run out), 2 (at or over the threshold) or 3 (no fresh data). ChatGPT
/// limits count too when they are switched on.
pub fn check(arg: Option<String>) -> i32 {
    let snap = snapshot();
    let threshold = arg.and_then(|a| a.trim_end_matches('%').parse::<f64>().ok()).unwrap_or(snap.thresholds.crit);
    let (verdict, summary) = judge(&snap, threshold.clamp(1.0, 100.0), usage::now());
    println!("{summary}");
    verdict.exit_code()
}

/// `--prompt-hook`: run by Claude Code before each prompt. Prints a short note
/// only when a limit is close, so Claude can plan around it; otherwise silent.
pub fn prompt_hook() -> i32 {
    let mut snap = snapshot();
    // Claude only needs to plan around its own limits.
    snap.limits.retain(|l| l.provider != "chatgpt");
    let (verdict, summary) = judge_with(&snap, snap.thresholds.warn, usage::now(), true);
    if matches!(verdict, Verdict::Over | Verdict::OnPace) {
        println!(
            "Usage note from Claude Usage Meter: {summary}. Prefer finishing the current step and avoid starting long, usage-heavy work without checking with the user."
        );
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::forecast::Forecast;

    fn limit(key: &str, label: &str, used: f64, hits: bool) -> Limit {
        Limit {
            key: key.into(),
            label: label.into(),
            short: key.into(),
            used_pct: used,
            resets_at: Some(10_000),
            window_secs: Some(18000),
            forecast: Some(Forecast {
                rate_per_hour: 30.0,
                basis: "recent",
                secs_to_limit: Some(1500),
                hits_before_reset: hits,
                projected_pct: 80.0,
                idle: false,
            }),
            ..Default::default()
        }
    }

    fn snap(limits: Vec<Limit>) -> Snapshot {
        Snapshot { limits, updated_at: 900, ..Default::default() }
    }

    #[test]
    fn verdicts() {
        let now = 1000;
        let (v, s) = judge(&snap(vec![limit("five_hour", "5-hour", 40.0, false)]), 90.0, now);
        assert_eq!(v, Verdict::Ok);
        assert_eq!(s, "5-hour limit at 40%, resets in 2h 30m");

        let (v, s) = judge(&snap(vec![limit("five_hour", "5-hour", 60.0, true)]), 90.0, now);
        assert_eq!(v, Verdict::OnPace);
        assert!(s.ends_with("on pace to run out in 25m"), "{s}");

        let (v, _) = judge(&snap(vec![limit("five_hour", "5-hour", 93.0, true)]), 90.0, now);
        assert_eq!(v, Verdict::Over);
        assert_eq!(v.exit_code(), 2);

        // 25 minutes away is "soon" for a 5-hour window; 2 hours away is not.
        assert_eq!(judge_with(&snap(vec![limit("five_hour", "5-hour", 60.0, true)]), 90.0, now, true).0, Verdict::OnPace);
        let mut far = limit("five_hour", "5-hour", 60.0, true);
        far.forecast.as_mut().unwrap().secs_to_limit = Some(7200);
        assert_eq!(judge_with(&snap(vec![far]), 90.0, now, true).0, Verdict::Ok);

        assert_eq!(judge(&snap(vec![]), 90.0, now).0, Verdict::Unknown);
        let mut old = snap(vec![limit("five_hour", "5-hour", 93.0, true)]);
        old.stale = true;
        assert_eq!(judge(&old, 90.0, now).0, Verdict::Unknown);

        // An old ChatGPT reading is left out; a fresh one counts.
        let mut gpt = limit("chatgpt_seven_day", "ChatGPT 7-day", 95.0, false);
        gpt.provider = "chatgpt";
        gpt.stale = true;
        let mixed = snap(vec![limit("five_hour", "5-hour", 40.0, false), gpt.clone()]);
        assert_eq!(judge(&mixed, 90.0, now).0, Verdict::Ok);
        gpt.stale = false;
        let mixed = snap(vec![limit("five_hour", "5-hour", 40.0, false), gpt]);
        assert_eq!(judge(&mixed, 90.0, now).0, Verdict::Over);
    }
}
