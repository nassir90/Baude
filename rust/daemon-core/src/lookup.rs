//! The small sayings Kubernetes', Docker's and the databases' answers share with Baude's views (lookup.py,
//! lookupkube.py, paths.py): an age said short, a time in full, a path with its home as ~.

use serde_json::json;

use crate::{state::home, wording};

/// An age, closer the younger it is: 45s, 3m05s (under ten minutes), 42m, 5h07m (under a day), then 3d.
pub(crate) fn fmt_age(seconds: f64) -> String {
    let s = seconds.max(0.0).trunc() as i64;
    match s {
        s if s < 60 => format!("{s}s"),
        s if s < 600 => format!("{}m{:02}s", s / 60, s % 60),
        s if s < 3600 => format!("{}m", s / 60),
        s if s < 86400 => format!("{}h{:02}m", s / 3600, s % 3600 / 60),
        s => format!("{}d", s / 86400),
    }
}

/// A time in full, local: 00:00 Mon 4th May 2020 (lookup.full_time).
pub(crate) fn full_time(at: f64) -> String {
    let Ok(t) = jiff::Timestamp::from_microsecond((at * 1e6).floor() as i64) else {
        return String::new();
    };
    let z = t.to_zoned(jiff::tz::TimeZone::system());
    format!(
        "{}{} {}",
        z.strftime("%H:%M %a "),
        wording::say("time.day_of_month", &[("day", json!(z.day()))]),
        z.strftime("%B %Y")
    )
}

/// A path as people say it: its home folder as ~, what's in it ~/… (paths.tilde).
pub(crate) fn tilde(path: &str) -> String {
    let home = home().to_string_lossy().trim_end_matches('/').to_owned();
    if !home.is_empty()
        && !path.is_empty()
        && (path == home || path.starts_with(&format!("{home}/")))
    {
        return format!("~{}", &path[home.len()..]);
    }
    path.to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ages() {
        assert_eq!(fmt_age(45.9), "45s");
        assert_eq!(fmt_age(185.0), "3m05s");
        assert_eq!(fmt_age(2520.0), "42m");
        assert_eq!(fmt_age(18420.0), "5h07m");
        assert_eq!(fmt_age(3.0 * 86400.0), "3d");
        assert_eq!(fmt_age(-5.0), "0s");
    }
}
