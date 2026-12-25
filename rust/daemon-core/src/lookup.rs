//! The small sayings Kubernetes', Docker's and the databases' answers share with Baude's views: a
//! time in full, a path with its home as ~. An age and a size are baude_units'.

use crate::{state::home, wording};

/// A time in full, local: 00:00 Mon 4th May 2020.
pub(crate) fn full_time(at: f64) -> String {
    baude_units::full_time(at, |day| wording::say_with("time.day_of_month", &[("day", day.into())]))
}

/// A path as people say it: its home folder as ~, what's in it ~/….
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
