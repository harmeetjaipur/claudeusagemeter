//! Where a limit is heading: time until it is reached and the level expected
//! when the window resets. An estimate from the recent rate of use, not a promise.

use serde::Serialize;

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Forecast {
    /// Percentage points per hour at the current pace.
    pub rate_per_hour: f64,
    /// "recent" when based on the last stretch of readings, "window" when it
    /// falls back to the average since the window began.
    pub basis: &'static str,
    /// Seconds until 100% at this pace; `None` when usage is not rising.
    pub secs_to_limit: Option<i64>,
    /// True when the limit would be reached before the window resets.
    pub hits_before_reset: bool,
    /// Expected level when the window resets, capped at 100.
    pub projected_pct: f64,
    /// True when there has been no measurable use recently.
    pub idle: bool,
}

/// How far back "recent" looks, as a share of the window: 30 minutes of a
/// 5-hour window, about 17 hours of a 7-day one.
const RECENT_SHARE: f64 = 0.1;

/// `points` are past readings `(time, percent)` for this limit, oldest first.
pub fn forecast(
    used_pct: f64,
    resets_at: Option<i64>,
    window_secs: Option<i64>,
    points: &[(i64, f64)],
    now: i64,
) -> Option<Forecast> {
    let (resets_at, window) = (resets_at?, window_secs?);
    let left = resets_at - now;
    if left <= 0 || left > window {
        return None;
    }
    let window_start = resets_at - window;
    let elapsed = (now - window_start) as f64;

    if used_pct >= 100.0 {
        return Some(Forecast {
            rate_per_hour: 0.0,
            basis: "window",
            secs_to_limit: Some(0),
            hits_before_reset: true,
            projected_pct: 100.0,
            idle: false,
        });
    }

    // Prefer the recent rate: the oldest reading inside the recent span of the
    // current window, provided it gives at least a third of that span to judge by.
    let recent_span = (window as f64 * RECENT_SHARE) as i64;
    let recent = points
        .iter()
        .find(|(t, _)| *t >= window_start && *t >= now - recent_span && *t < now)
        .filter(|(t, _)| now - *t >= recent_span / 3)
        .map(|(t, pct)| ((used_pct - pct).max(0.0)) / (now - t) as f64);

    let (rate_per_sec, basis) = match recent {
        Some(rate) => (rate, "recent"),
        // Too early in the window to average meaningfully.
        None if elapsed < window as f64 * 0.04 => return None,
        None => (used_pct / elapsed, "window"),
    };

    if rate_per_sec * 3600.0 < 0.05 {
        return Some(Forecast {
            rate_per_hour: 0.0,
            basis,
            secs_to_limit: None,
            hits_before_reset: false,
            projected_pct: used_pct,
            idle: true,
        });
    }

    let secs_to_limit = ((100.0 - used_pct) / rate_per_sec) as i64;
    Some(Forecast {
        rate_per_hour: rate_per_sec * 3600.0,
        basis,
        secs_to_limit: Some(secs_to_limit),
        hits_before_reset: secs_to_limit < left,
        projected_pct: (used_pct + rate_per_sec * left as f64).min(100.0),
        idle: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIVE_HOURS: i64 = 5 * 3600;

    #[test]
    fn recent_burst_beats_the_window_average() {
        // 3 hours in, 30% used overall, but 20 points of that in the last 20 minutes.
        let now = 100_000;
        let resets = now + 2 * 3600;
        let points = [(now - 3 * 3600, 0.0), (now - 1200, 10.0)];
        let f = forecast(30.0, Some(resets), Some(FIVE_HOURS), &points, now).unwrap();
        assert_eq!(f.basis, "recent");
        assert!((f.rate_per_hour - 60.0).abs() < 0.1);
        assert!(f.hits_before_reset);
        assert_eq!(f.secs_to_limit, Some(70 * 60));
    }

    #[test]
    fn falls_back_to_window_average_without_recent_readings() {
        let now = 100_000;
        let resets = now + 2 * 3600 + 1800; // 2.5 hours in
        let f = forecast(25.0, Some(resets), Some(FIVE_HOURS), &[], now).unwrap();
        assert_eq!(f.basis, "window");
        assert!((f.rate_per_hour - 10.0).abs() < 0.1);
        assert!(!f.hits_before_reset);
        assert!((f.projected_pct - 50.0).abs() < 0.5);
    }

    #[test]
    fn no_recent_use_is_idle() {
        let now = 100_000;
        let points = [(now - 1500, 40.0)];
        let f = forecast(40.0, Some(now + 3600), Some(FIVE_HOURS), &points, now).unwrap();
        assert!(f.idle);
        assert_eq!(f.secs_to_limit, None);
        assert_eq!(f.projected_pct, 40.0);
    }

    #[test]
    fn unknown_window_or_very_early_gives_nothing() {
        assert!(forecast(10.0, None, Some(FIVE_HOURS), &[], 0).is_none());
        assert!(forecast(10.0, Some(1000), None, &[], 0).is_none());
        // 5 minutes into the window, no readings.
        let now = 100_000;
        assert!(forecast(2.0, Some(now + FIVE_HOURS - 300), Some(FIVE_HOURS), &[], now).is_none());
    }

    #[test]
    fn at_the_limit() {
        let f = forecast(100.0, Some(5000), Some(FIVE_HOURS), &[], 1000).unwrap();
        assert!(f.hits_before_reset);
        assert_eq!(f.secs_to_limit, Some(0));
    }
}
