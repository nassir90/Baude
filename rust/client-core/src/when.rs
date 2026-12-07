//! Times said as the apps say them (widgets.time_ago, subscriptionparts.resets_in / clock_24h): how long ago, how
//! long till, a time of day on the viewer's clock, a day's name.

use jiff::{Timestamp, Zoned, tz::TimeZone};

use crate::copy::say;

pub fn now() -> f64 {
    Timestamp::now().as_millisecond() as f64 / 1000.0
}

/// How long ago a time was (seconds since 1970), in short: just now, 5m ago, 3h ago, 2d ago, 3w ago, 5mo ago, 2y ago.
pub fn time_ago(at: f64) -> String {
    let secs = (now() - at).max(0.0) as i64;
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

/// How long till a time, said short ("resets in 40m", "1h 12m", "4h", "3d"); None where it's past or unknown.
pub fn resets_in(resets: Option<f64>) -> Option<String> {
    let resets = resets?;
    let secs = (resets - now()) as i64;
    if secs <= 0 {
        return None;
    }
    let span = if secs >= 86400 {
        say("time.days", &[("n", (secs / 86400).into())])
    } else if secs >= 3 * 3600 {
        say("time.hours", &[("n", (secs / 3600).into())])
    } else if secs >= 3600 {
        say(
            "time.hours_minutes",
            &[
                ("hours", (secs / 3600).into()),
                ("minutes", (secs % 3600 / 60).into()),
            ],
        )
    } else {
        say("time.minutes", &[("n", (secs / 60).max(1).into())])
    };
    Some(say("subscriptions.resets_in", &[("time", span.into())]))
}

/// Whether the desktop shows the time of day on a 24-hour clock: GNOME's own setting where it has one, else the
/// locale's (en_US: 12-hour).
pub fn clock_24h() -> bool {
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ANSWER.get_or_init(|| {
        if !cfg!(target_os = "macos")
            && let Ok(out) = std::process::Command::new("gsettings")
                .args(["get", "org.gnome.desktop.interface", "clock-format"])
                .output()
            && out.status.success()
        {
            let said = String::from_utf8_lossy(&out.stdout);
            if said.contains("24h") {
                return true;
            }
            if said.contains("12h") {
                return false;
            }
        }
        let locale = ["LC_ALL", "LC_TIME", "LANG"]
            .iter()
            .find_map(|k| std::env::var(k).ok().filter(|v| !v.is_empty()))
            .unwrap_or_default();
        !(locale.is_empty()
            || locale.starts_with("en_US")
            || locale == "C"
            || locale.starts_with("C."))
    })
}

pub fn local(at: f64) -> Option<Zoned> {
    Timestamp::from_second(at as i64)
        .ok()
        .map(|t| t.to_zoned(TimeZone::system()))
}

/// A time of day on the viewer's clock: "15:16" or "3:16 PM".
pub fn clock_time(at: f64) -> String {
    local(at)
        .map(|z| {
            z.strftime(if clock_24h() { "%H:%M" } else { "%-I:%M %p" })
                .to_string()
        })
        .unwrap_or_default()
}

/// Whether a time is today here.
pub fn is_today(at: f64) -> bool {
    let today = Zoned::now().date();
    local(at).is_some_and(|z| z.date() == today)
}

/// A time's day name ("Friday").
pub fn day_name(at: f64) -> String {
    local(at)
        .map(|z| z.strftime("%A").to_string())
        .unwrap_or_default()
}

/// A time in full, for a tooltip: "Friday 5 December 2026, 15:16".
pub fn in_full(at: f64) -> String {
    local(at)
        .map(|z| {
            let time = clock_time(at);
            format!("{}, {time}", z.strftime("%A %-d %B %Y"))
        })
        .unwrap_or_default()
}
