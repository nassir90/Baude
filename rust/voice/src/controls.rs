use super::*;
use std::time::{Duration, Instant};

impl Engine {
    pub fn available(self, codex: bool) -> bool {
        match self {
            Self::Codex => codex,
            Self::Mlx => cfg!(all(target_os = "macos", target_arch = "aarch64")),
            Self::Pocket => true,
        }
    }
    pub fn effective(self, codex: bool) -> Self {
        if self.available(codex) {
            self
        } else {
            Self::Pocket
        }
    }
}

#[derive(Default)]
pub struct Preview {
    target: String,
    shown: String,
    sent: Option<Instant>,
}

impl Preview {
    pub fn partial(&mut self, text: String) {
        if self.sent.take().is_some() {
            self.shown.clear()
        }
        self.target = text;
        if !self.target.starts_with(&self.shown) {
            let common = self
                .shown
                .chars()
                .zip(self.target.chars())
                .take_while(|(a, b)| a == b)
                .map(|(c, _)| c.len_utf8())
                .sum();
            self.shown.truncate(common);
        }
    }
    pub fn sent(&mut self, text: &str) {
        self.target = text.to_owned();
        self.shown = self.target.clone();
        self.sent = Some(Instant::now());
    }
    pub fn clear(&mut self) {
        *self = Self::default()
    }
    pub fn acknowledged(&mut self, text: &str) {
        if self.sent.is_some() && self.target.trim() == text.trim() {
            self.clear()
        }
    }
    pub fn tick(&mut self) {
        if self
            .sent
            .is_some_and(|t| t.elapsed() > Duration::from_secs(3))
        {
            self.clear()
        }
        let rest = &self.target[self.shown.len()..];
        let count = rest.chars().count().div_ceil(6);
        self.shown.extend(rest.chars().take(count));
    }
    pub fn text(&self) -> &str {
        &self.shown
    }
    /// What's been heard and not yet sent, whole (not as far as it's drawn yet), if there's any.
    pub fn unsent(&self) -> Option<&str> {
        (self.sent.is_none() && !self.target.trim().is_empty()).then_some(self.target.as_str())
    }
}

#[derive(Default)]
pub struct Controls {
    pub preview: Preview,
    pub stopping: bool,
    cancelled: bool,
    steady_until: Option<Instant>,
}

impl Controls {
    pub fn cancel(&mut self) {
        self.cancelled = true;
        self.stopping = false;
        self.steady_until = Some(Instant::now() + Duration::from_secs(2));
    }
    pub fn next_turn(&mut self) {
        self.cancelled = false;
    }
    pub fn update(&mut self, working: bool, speaking: bool) {
        self.preview.tick();
        if !working && !speaking {
            self.cancelled = false
        }
        self.stopping = (working || speaking) && !self.cancelled;
    }
    /// How strong the listening microphone is drawn now, breathing; steady with the system set to reduce motion (still).
    pub fn pulse(&self, still: bool) -> f32 {
        if self.stopping || still {
            return 1.;
        }
        let Some(start) = self.steady_until else {
            return 1.;
        };
        let t = Instant::now()
            .saturating_duration_since(start)
            .as_secs_f32();
        0.79 + 0.21 * (t * std::f32::consts::TAU / 1.85).cos()
    }
    pub fn start(&mut self) {
        *self = Self {
            steady_until: Some(Instant::now()),
            ..Default::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cancellation_returns_to_full_mic_even_before_host_ack() {
        let mut c = Controls::default();
        c.start();
        c.update(true, true);
        assert!(c.stopping);
        c.cancel();
        c.update(true, false);
        assert!(!c.stopping);
        assert_eq!(c.pulse(false), 1.);
        c.update(false, false);
        c.update(true, false);
        assert!(c.stopping);
    }
    #[test]
    fn unsent_words_are_the_whole_partial_till_sent() {
        let mut p = Preview::default();
        assert_eq!(p.unsent(), None);
        p.partial("open the terminal".into());
        p.tick();
        assert_eq!(p.unsent(), Some("open the terminal"));
        p.sent("open the terminal");
        assert_eq!(p.unsent(), None);
    }

    #[test]
    fn captions_replace_partial_words_and_disappear_on_ack() {
        let mut p = Preview::default();
        p.partial("café world".into());
        p.tick();
        assert_eq!(p.text(), "ca");
        p.partial("cœur".into());
        p.tick();
        assert_eq!(p.text(), "cœ");
        p.sent("cœur");
        p.acknowledged("other");
        assert_eq!(p.text(), "cœur");
        p.acknowledged("cœur");
        assert_eq!(p.text(), "");
    }
    #[test]
    fn codex_is_scoped_to_codex_models() {
        assert!(!Engine::Codex.available(false));
        assert_eq!(Engine::Codex.effective(false), Engine::Pocket);
        assert_eq!(Engine::Codex.effective(true), Engine::Codex);
    }
}

/// Capturing always reserves a microphone, even if Send or Stop owns the primary slot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MicPlacement {
    Primary,
    Alongside,
    Hidden,
}
impl MicPlacement {
    pub fn composer(capture: bool, action: bool, holding: bool) -> Self {
        match (capture, action, holding) {
            (true, true, _) => Self::Alongside,
            (true, false, _) | (false, false, false) => Self::Primary,
            _ => Self::Hidden,
        }
    }
}

#[test]
fn capture_always_reserves_a_mic() {
    use MicPlacement::*;
    for holding in [true, false] {
        assert_eq!(MicPlacement::composer(true, true, holding), Alongside);
        assert_eq!(MicPlacement::composer(true, false, holding), Primary);
        assert_eq!(MicPlacement::composer(false, true, holding), Hidden);
    }
    assert_eq!(MicPlacement::composer(false, false, true), Hidden);
    assert_eq!(MicPlacement::composer(false, false, false), Primary);
}
