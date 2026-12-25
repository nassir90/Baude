//! Times said as the apps say them: how long ago, how
//! long till, a time of day on the viewer's clock, a day's name.

//! Local time comes from rt::local (the system's zone natively, the browser's in the page), so the page carries no
//! time zone database. The one clock rule every list uses (clock_when) and the sidebar's days (date_group) are here.

use crate::{copy::say, rt};

const WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];

pub use crate::rt::now;

/// How long ago a time was (seconds since 1970), in short: just now, 5m ago, 3h ago, 2d ago, 3w ago, 5mo ago, 2y ago.
pub fn time_ago(at: f64) -> String {
    since(at, now(), ["years_ago", "months_ago", "weeks_ago", "days_ago", "hours_ago", "minutes_ago", "just_now"])
}

/// How long ago, shorter still, for a column of them: now, 5m, … 2y.
pub fn time_short(at: f64) -> String {
    since(at, now(), ["years", "months", "weeks", "days", "hours", "minutes", "now"])
}

fn since(at: f64, now: f64, keys: [&str; 7]) -> String {
    let secs = (now - at).max(0.) as i64;
    let units = [365 * 86400, 30 * 86400, 7 * 86400, 86400, 3600, 60];
    match units.iter().position(|n| secs >= *n) {
        Some(i) => say(&format!("time.{}", keys[i]), &[("n", (secs / units[i]).into())]),
        None => say(&format!("time.{}", keys[6]), &[]),
    }
}

/// A length of time said short, to the nearest second: 45s, 2m 5s, 1h 12m.
pub fn span(seconds: f64) -> String {
    let s = seconds.round().max(0.) as i64;
    if s >= 3600 {
        say("time.hours_minutes", &[("hours", (s / 3600).into()), ("minutes", (s % 3600 / 60).into())])
    } else if s >= 60 {
        say("time.minutes_seconds", &[("minutes", (s / 60).into()), ("seconds", (s % 60).into())])
    } else {
        say("time.seconds", &[("seconds", s.into())])
    }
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
        span(secs as f64)
    } else {
        say("time.minutes", &[("n", (secs / 60).max(1).into())])
    };
    Some(say("subscriptions.resets_in", &[("time", span.into())]))
}

/// Whether the desktop shows the time of day on a 24-hour clock: the Mac's setting, GNOME's own where it has one,
/// else the locale's (en_US: 12-hour).
#[cfg(target_arch = "wasm32")]
pub fn clock_24h() -> bool {
    // (the browser's language: en-US says 12-hour)
    !js_sys::Reflect::get(&js_sys::global(), &"navigator".into())
        .ok()
        .and_then(|n| js_sys::Reflect::get(&n, &"language".into()).ok())
        .and_then(|l| l.as_string())
        .is_some_and(|l| l.starts_with("en-US"))
}

#[cfg(target_os = "macos")]
pub fn clock_24h() -> bool {
    use objc2_foundation::{NSDateFormatter, NSLocale, NSString};
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    // ("j": the hour as this Mac writes one, Language & Region's 24-hour switch counted; an "a" in it is AM/PM)
    *ANSWER.get_or_init(|| {
        NSDateFormatter::dateFormatFromTemplate_options_locale(&NSString::from_str("j"), 0, Some(&NSLocale::currentLocale()))
            .is_none_or(|format| !format.to_string().contains('a'))
    })
}

#[cfg(not(any(target_arch = "wasm32", target_os = "macos")))]
pub fn clock_24h() -> bool {
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ANSWER.get_or_init(|| {
        if let Ok(out) = std::process::Command::new("gsettings")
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

/// A time of day on the viewer's clock: "15:16" or "3:16 PM".
pub fn clock_time(at: f64) -> String {
    rt::local(at)
        .map(|t| {
            if clock_24h() {
                format!("{:02}:{:02}", t.hour, t.minute)
            } else {
                let hour = if t.hour % 12 == 0 { 12 } else { t.hour % 12 };
                format!(
                    "{hour}:{:02} {}",
                    t.minute,
                    if t.hour < 12 { "AM" } else { "PM" }
                )
            }
        })
        .unwrap_or_default()
}

/// Whether a time is today here.
pub fn is_today(at: f64) -> bool {
    matches!((rt::local(at), rt::local(now())), (Some(a), Some(b)) if a.day == b.day)
}

/// A time's day name ("Friday").
pub fn day_name(at: f64) -> String {
    rt::local(at)
        .map(|t| WEEKDAYS[usize::from(t.weekday.min(6))].to_owned())
        .unwrap_or_default()
}

/// A time in full, for a tooltip: "Friday 5 December 2026, 15:16".
pub fn in_full(at: f64) -> String {
    rt::local(at)
        .map(|t| {
            let month = MONTHS[usize::from(t.month.clamp(1, 12) - 1)];
            format!(
                "{} {} {month} {}, {}",
                day_name(at),
                t.date,
                t.year,
                clock_time(at)
            )
        })
        .unwrap_or_default()
}

/// When something was, by the viewer's clock: 09:12 (9:12 AM) today, Mon 09:12 in the week before, else 3 Nov.
pub fn clock_when(at: f64, now: f64) -> String {
    let (Some(then), Some(today)) = (rt::local(at), rt::local(now)) else {
        return String::new();
    };
    let clock = clock_time(at);
    match today.day - then.day {
        ..=0 => clock,
        1..=6 => format!(
            "{} {clock}",
            &WEEKDAYS[usize::from(then.weekday.min(6))][..3]
        ),
        _ => format!(
            "{} {}",
            then.date,
            &MONTHS[usize::from(then.month.clamp(1, 12) - 1)][..3]
        ),
    }
}

/// When something will be, by the viewer's clock: 15:16 (3:16 PM) today, else Fri 15:16.
pub fn clock_ahead(at: f64, now: f64) -> String {
    match (rt::local(at), rt::local(now)) {
        (Some(then), Some(today)) if then.day != today.day => format!("{} {}", &day_name(at)[..3], clock_time(at)),
        _ => clock_time(at),
    }
}

/// The day something came, as the sidebar's days are: Today, Yesterday, each of the five
/// days before ("Oct 20"), else Older. Keys say how many days ago.
pub fn date_group(at: f64, now: f64) -> (String, String) {
    let (Some(then), Some(today)) = (rt::local(at), rt::local(now)) else {
        return ("date:older".into(), say("sidebar.older", &[]));
    };
    let ago = today.day - then.day;
    match ago {
        ..=0 => ("date:0".into(), say("sidebar.today", &[])),
        1 => ("date:1".into(), say("sidebar.yesterday", &[])),
        2..=6 => (
            format!("date:{ago}"),
            format!(
                "{} {}",
                &MONTHS[usize::from(then.month.clamp(1, 12) - 1)][..3],
                then.date
            ),
        ),
        _ => ("date:older".into(), say("sidebar.older", &[])),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages_and_lengths() {
        assert_eq!((time_ago(now() - 7205.), time_short(now() - 7205.)), ("2h ago".into(), "2h".into()));
        assert_eq!((time_ago(now()), time_short(now() - 45. * 86400.)), ("just now".into(), "1mo".into()));
        assert_eq!([45.4, 125., 4320.].map(span), ["45s", "2m 5s", "1h 12m"]);
    }

    #[test]
    fn a_time_ahead_says_its_day_unless_its_today() {
        let noon = 1_588_593_600.;
        assert_eq!(clock_ahead(noon, noon), clock_time(noon));
        let later = noon + 2. * 86400.;
        assert_eq!(clock_ahead(later, noon), format!("{} {}", &day_name(later)[..3], clock_time(later)));
    }
}
