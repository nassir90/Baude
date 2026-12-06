//! Times as the apps say them (widgets.time_ago, widgets.clock_when, lookup.full_time): how long ago in short, the
//! clock's time, and the time in full that a relative time says under the pointer.

use std::time::{SystemTime, UNIX_EPOCH};

use jiff::{Timestamp, tz::TimeZone};

use crate::copy::say;

/// Now, as seconds since the epoch.
pub fn now() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// How long ago a time was, in short: just now, 5m ago, 3h ago, 2d ago, 3w ago, 5mo ago, 2y ago (a clock that's
/// behind: just now).
pub fn ago(at: f64) -> String {
    ago_from(at, now())
}

pub fn ago_from(at: f64, now: f64) -> String {
    let secs = (now - at).max(0.0) as i64;
    for (n, key) in [
        (365 * 86400, "time.years_ago"),
        (30 * 86400, "time.months_ago"),
        (7 * 86400, "time.weeks_ago"),
        (86400, "time.days_ago"),
        (3600, "time.hours_ago"),
        (60, "time.minutes_ago"),
    ] {
        if secs >= n {
            return say(key, &[("n", (secs / n).into())]);
        }
    }
    say("time.just_now", &[])
}

fn local(at: f64) -> Option<jiff::Zoned> {
    Timestamp::from_microsecond((at * 1e6) as i64)
        .ok()
        .map(|t| t.to_zoned(TimeZone::system()))
}

/// A time by strftime's pattern, local.
pub fn format(at: f64, pattern: &str) -> String {
    local(at).map_or_else(String::new, |z| z.strftime(pattern).to_string())
}

/// A time in full, local: 00:00 Mon 4th May 2020 (lookup.full_time).
pub fn full(at: f64) -> String {
    let Some(z) = local(at) else {
        return String::new();
    };
    format!(
        "{}{} {}",
        z.strftime("%H:%M %a "),
        say("time.day_of_month", &[("day", (z.day() as i64).into())]),
        z.strftime("%B %Y")
    )
}

/// The clock's time now, HH:MM.
pub fn clock_now() -> String {
    format(now(), "%H:%M")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_long_ago() {
        assert_eq!(ago_from(100.0, 110.0), "just now");
        assert_eq!(ago_from(0.0, 40.0 * 60.0), "40m ago");
        assert_eq!(ago_from(0.0, 2.0 * 3600.0), "2h ago");
        assert_eq!(ago_from(0.0, 40.0 * 86400.0), "1mo ago");
        assert_eq!(ago_from(200.0, 100.0), "just now");
    }
}
