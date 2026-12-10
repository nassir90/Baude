//! A conversation kept at its end as what's in it grows (livefeed.FollowEnd): once it's been read all the way down
//! (near isn't enough), left alone once it's scrolled up, and back at its end when you send.

/// How close to its end a view is that's at it, in pixels.
pub const SLACK: f64 = 1.0;
/// How long a big arrival takes to ease into view.
pub const GLIDE_MS: f64 = 200.0;

/// Whether a view (its value, its content's height, its own) is scrolled to its end.
pub fn at_end(value: f64, upper: f64, page: f64) -> bool {
    (upper - page) - value <= SLACK
}

/// What a view following the end does after a layout pass, gap below it, page tall.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// At its end already.
    Stay,
    /// A line or two (streamed text), or a whole chat: put at the end in this same frame.
    Pin,
    /// A big arrival (a tool's result): eased down to the end over GLIDE_MS.
    Glide,
}

pub fn step(gap: f64, page: f64) -> Step {
    if gap <= 0.5 {
        Step::Stay
    } else if gap <= page / 3.0 || gap > page * 4.0 {
        Step::Pin
    } else {
        Step::Glide
    }
}

/// Where a glide from origin to target is after t (0..1) of it: eased out.
pub fn glided(origin: f64, target: f64, t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    origin + (target - origin) * (1.0 - (1.0 - t).powi(3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_growth_pins_a_big_one_glides() {
        assert_eq!(step(0.2, 600.0), Step::Stay);
        assert_eq!(step(40.0, 600.0), Step::Pin);
        assert_eq!(step(900.0, 600.0), Step::Glide);
        assert_eq!(step(5000.0, 600.0), Step::Pin);
        assert!(at_end(399.5, 1000.0, 600.0) && !at_end(360.0, 1000.0, 600.0));
        assert_eq!(glided(0.0, 100.0, 1.0), 100.0);
    }
}
