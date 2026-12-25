//! A click of a mouse's wheel, eased: from where a thing's scrolled to where the click takes it, over a moment.

use std::time::{Duration, Instant};

/// How long a click takes to scroll what it does.
pub const EASE: Duration = Duration::from_millis(150);

/// A click under way: when it began, from where, to where.
#[derive(Clone, Copy, Debug, Default)]
pub struct Glide(Option<(Instant, f32, f32)>);

impl Glide {
    /// Where it's got to, the last of it once it's there; none under way: none.
    pub fn step(&mut self, now: Instant) -> Option<f32> {
        let (began, from, to) = self.0?;
        let done = (now.saturating_duration_since(began).as_secs_f32() / EASE.as_secs_f32()).min(1.);
        if done >= 1. {
            self.0 = None;
            return Some(to);
        }
        Some(from + (to - from) * (1. - (1. - done).powi(3)))
    }

    pub fn under_way(&self) -> bool {
        self.0.is_some()
    }

    /// Where the click under way ends.
    pub fn end(&self) -> Option<f32> {
        self.0.map(|(_, _, to)| to)
    }

    /// On from here to there; still (the system set to reduce motion): there at the next step.
    pub fn go(&mut self, from: f32, to: f32, now: Instant, still: bool) {
        let began = if still { now.checked_sub(EASE).unwrap_or(now) } else { now };
        self.0 = Some((began, from, to));
    }

    pub fn stop(&mut self) {
        self.0 = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_click_is_eased_and_there_at_once_with_motion_reduced() {
        let (mut glide, start) = (Glide::default(), Instant::now());
        assert_eq!(glide.step(start), None);
        glide.go(10., 34., start, false);
        assert_eq!((glide.step(start), glide.end()), (Some(10.), Some(34.)));
        let half = glide.step(start + EASE / 2).unwrap();
        assert!(half > 22. && half < 34., "{half}");
        assert_eq!(glide.step(start + EASE), Some(34.));
        assert!(!glide.under_way());
        glide.go(34., 58., start, true);
        assert_eq!(glide.step(start), Some(58.));
    }
}
