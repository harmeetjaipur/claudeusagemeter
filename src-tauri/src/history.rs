//! A small local record of past readings, used for the trend chart, the weekly
//! view and forecasting.
//! Stored in `~/.claude-usage-meter/history.json` as `{ "<limit key>": [[time, pct], ...] }`.

use crate::forecast;
use crate::usage::{self, Snapshot};
use std::collections::BTreeMap;

/// How far back the popup's trend chart looks.
pub const CHART_SECS: i64 = 24 * 3600;
const KEEP_SECS: i64 = 8 * 24 * 3600;
const MAX_POINTS: usize = 4000;
/// Unchanged readings closer together than this are not recorded again.
const MIN_GAP_SECS: i64 = 300;

type Points = Vec<(i64, f64)>;

fn load() -> BTreeMap<String, Points> {
    usage::history_file()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

/// Add the snapshot's readings to the history file. Call once per new capture.
/// Each limit is recorded at the time its own reading was taken.
pub fn record(snap: &Snapshot) {
    if snap.limits.iter().all(|l| l.captured_at <= 0) {
        return;
    }
    let mut all = load();
    let mut changed = false;
    for limit in snap.limits.iter().filter(|l| l.captured_at > 0) {
        let points = all.entry(limit.key.clone()).or_default();
        if should_add(points, limit.captured_at, limit.used_pct) {
            points.push((limit.captured_at, limit.used_pct));
            changed = true;
        }
        let cutoff = limit.captured_at - KEEP_SECS;
        points.retain(|(t, _)| *t >= cutoff);
        if points.len() > MAX_POINTS {
            let extra = points.len() - MAX_POINTS;
            points.drain(..extra);
        }
    }
    if changed {
        if let (Some(path), Ok(text)) = (usage::history_file(), serde_json::to_string(&all)) {
            let _ = usage::write_atomic(&path, text.as_bytes());
        }
    }
}

fn should_add(points: &Points, time: i64, pct: f64) -> bool {
    match points.last() {
        None => true,
        Some((last_time, last_pct)) => {
            time > *last_time && ((pct - last_pct).abs() >= 0.5 || time - last_time >= MIN_GAP_SECS)
        }
    }
}

/// Fill in what depends on history: the first limit's 24-hour trend and every
/// limit's forecast.
pub fn enrich(snap: &mut Snapshot, now: i64) {
    if snap.limits.is_empty() {
        return;
    }
    let all = load();
    for limit in &mut snap.limits {
        let points = all.get(&limit.key).map(Vec::as_slice).unwrap_or(&[]);
        limit.forecast = forecast::forecast(limit.used_pct, limit.resets_at, limit.window_secs, points, now);
    }
    if let Some(points) = all.get(&snap.limits[0].key) {
        snap.history = points.iter().copied().filter(|(t, _)| *t >= now - CHART_SECS && *t <= now).collect();
    }
}

/// Readings for one limit since `from`, oldest first (for the weekly view).
pub fn since(key: &str, from: i64) -> Points {
    let mut points = load().remove(key).unwrap_or_default();
    points.retain(|(t, _)| *t >= from);
    points
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_unchanged_readings_that_are_close_together() {
        let points = vec![(1000, 20.0)];
        assert!(!should_add(&points, 1060, 20.0));
        assert!(should_add(&points, 1060, 21.0));
        assert!(should_add(&points, 1000 + MIN_GAP_SECS, 20.0));
        assert!(!should_add(&points, 1000, 50.0), "same capture must not be added twice");
        assert!(should_add(&Vec::new(), 5, 0.0));
    }
}
