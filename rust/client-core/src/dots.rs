//! The working dots at the bottom left (widgets.WorkingDots, windowproc.sync_dots, BaudeInternal#353): moving only
//! while a turn's agent is really at it, one amber dot while it waits on you, three grey ones while the turn's open
//! and nothing's coming, none between turns.

use std::time::Duration;

use crate::rt::Instant;

/// Since the agent last said anything, past which a turn with nothing running isn't "working" (ACTIVE_S).
pub const ACTIVE: Duration = Duration::from_secs(15);
/// How long each step of the moving dots shows (STEP_MS).
pub const STEP: Duration = Duration::from_millis(350);

/// What the dots say.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dots {
    /// No turn: nothing there.
    None,
    /// It waits on you: one dot, amber, still.
    Asking,
    /// The agent's at it: this many of three dots (1, 2, 3, again), the rest laid out but see-through.
    Working(u8),
    /// The turn's open, nothing coming for this many seconds: three dots, grey, still.
    Quiet(u64),
}

impl Dots {
    /// The dots as Pango markup: all three always laid out, so what's after them doesn't move.
    pub fn markup(self) -> String {
        match self {
            Dots::None => String::new(),
            Dots::Asking => "●".into(),
            Dots::Working(n) => {
                let n = usize::from(n.min(3));
                format!(
                    "{}<span alpha=\"1\">{}</span>",
                    "•".repeat(n),
                    "•".repeat(3 - n)
                )
            }
            Dots::Quiet(_) => "•••".into(),
        }
    }

    /// The CSS class its look takes (dots-asking, dots-quiet), if any.
    pub fn class(self) -> Option<&'static str> {
        match self {
            Dots::Asking => Some("dots-asking"),
            Dots::Quiet(_) => Some("dots-quiet"),
            _ => None,
        }
    }

    /// Whether it moves (needs drawing again every STEP).
    pub fn moving(self) -> bool {
        matches!(self, Dots::Working(_))
    }
}

/// A chat's dots over time: when the agent last said something (a live frame came), and when they began moving.
#[derive(Clone, Debug, Default)]
pub struct DotsClock {
    host: Option<String>,
    chat: Option<String>,
    frames: usize,
    activity: Option<Instant>,
    began: Option<Instant>,
}

impl DotsClock {
    /// The dots now for a chat (its id): busy (a turn's open), asking (it waits on you), frames (how many live
    /// frames it's had: more since last time is the agent saying something), running (a call or task of its
    /// running).
    pub fn dots(
        &mut self,
        chat: Option<&str>,
        busy: bool,
        asking: bool,
        frames: usize,
        running: bool,
    ) -> Dots {
        self.at(Instant::now(), chat, busy, asking, frames, running)
    }

    /// The dots now for the open chat, as the app's state has it: a turn's open while it works or waits on you, it
    /// waits on you while it's Waiting, and a call or task of its runs while any are listed.
    pub fn read(
        &mut self,
        app: &crate::state::AppState,
        item: Option<&crate::state::HostItem>,
        call_running: bool,
    ) -> Dots {
        // Session IDs can occur on more than one host after a copy.
        let host = item.map(|item| item.host.as_str());
        if self.host.as_deref() != host {
            *self = Self { host: host.map(str::to_owned), ..Self::default() };
        }
        use crate::wire::types::SessionState;
        let chat = item.and_then(|item| app.session(item));
        let frames = item
            .and_then(|item| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id))
            .map_or(0, |t| t.live.len());
        let busy = chat.is_some_and(|c| {
            matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
        });
        let asking = chat.is_some_and(|c| c.state == Some(SessionState::Waiting));
        let running = call_running || chat.is_some_and(|c| {
            c.commands.as_ref().is_some_and(|c| !c.is_empty())
                || c.running_tasks.as_ref().is_some_and(|t| !t.is_empty())
        });
        self.dots(
            item.map(|item| item.id.as_str()),
            busy,
            asking,
            frames,
            running,
        )
    }

    /// The first frame of another turn after a long pause, before
    /// any new transcript frames have arrived.
    #[cfg(feature = "meta-scenes")]
    pub fn next_turn_scene() -> Dots {
        let mut clock = Self::default();
        let start = Instant::now();
        clock.at(start, Some("chat"), true, false, 1, false);
        clock.at(start + STEP, Some("chat"), false, false, 1, false);
        clock.at(start + ACTIVE + STEP, Some("chat"), true, false, 1, false)
    }

    fn at(
        &mut self,
        now: Instant,
        chat: Option<&str>,
        busy: bool,
        asking: bool,
        frames: usize,
        running: bool,
    ) -> Dots {
        if self.chat.as_deref() != chat {
            *self = Self {
                host: self.host.take(),
                chat: chat.map(str::to_owned),
                frames,
                activity: busy.then_some(now),
                began: None,
            };
        }
        // Dropping queued or settled frames is not the agent speaking.
        if frames > self.frames {
            self.activity = Some(now);
        }
        self.frames = frames;
        if !busy {
            self.activity = None;
            self.began = None;
            return Dots::None;
        }
        if asking {
            self.began = None;
            return Dots::Asking;
        }
        let since = now.duration_since(*self.activity.get_or_insert(now));
        if since < ACTIVE || running {
            let began = *self.began.get_or_insert(now);
            let step = (now.duration_since(began).as_millis() / STEP.as_millis()) as u64;
            return Dots::Working(1 + (step % 3) as u8);
        }
        self.began = None;
        Dots::Quiet(since.as_secs())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quiet_turns_ignore_removed_frames_and_restart_the_clock_on_a_new_turn() {
        let mut clock = DotsClock::default();
        let start = Instant::now();
        let later = start + ACTIVE;
        let chat = Some("c");
        assert!(clock.at(start, chat, true, false, 4, false).moving());
        assert_eq!(clock.at(later, chat, true, false, 3, false), Dots::Quiet(15));
        assert!(clock.at(later, chat, true, false, 3, true).moving());
        assert_eq!(clock.at(later, chat, true, true, 3, true), Dots::Asking);
        assert_eq!(clock.at(later, chat, false, false, 3, false), Dots::None);
        assert_eq!(clock.at(later + ACTIVE, chat, true, false, 3, false), Dots::Working(1));
    }

    #[test]
    fn the_dots_follow_the_turn() {
        let mut clock = DotsClock::default();
        let t = Instant::now();
        assert_eq!(clock.at(t, Some("c"), false, false, 0, false), Dots::None);
        assert_eq!(
            clock.at(t, Some("c"), true, false, 1, false),
            Dots::Working(1)
        );
        assert_eq!(
            clock.at(t + STEP, Some("c"), true, false, 1, false),
            Dots::Working(2)
        );
        assert_eq!(
            clock.at(t + STEP * 2, Some("c"), true, false, 1, false),
            Dots::Working(3)
        );
        assert_eq!(
            clock.at(t + STEP * 3, Some("c"), true, false, 1, false),
            Dots::Working(1)
        );
        assert_eq!(
            clock.at(
                t + Duration::from_secs(20),
                Some("c"),
                true,
                false,
                1,
                false
            ),
            Dots::Quiet(20)
        );
        assert!(
            clock
                .at(t + Duration::from_secs(21), Some("c"), true, false, 1, true)
                .moving()
        );
        assert_eq!(
            clock.at(t + Duration::from_secs(22), Some("c"), true, true, 1, false),
            Dots::Asking
        );
        assert_eq!(
            clock.at(
                t + Duration::from_secs(23),
                Some("c"),
                true,
                false,
                2,
                false
            ),
            Dots::Working(1)
        );
        assert_eq!(
            clock.at(
                t + Duration::from_secs(24),
                Some("c"),
                false,
                false,
                2,
                false
            ),
            Dots::None
        );
        assert_eq!(Dots::Working(2).markup(), "••<span alpha=\"1\">•</span>");
    }
}
