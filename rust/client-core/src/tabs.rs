//! The main area's tabs (MainTabs.region; panels.MainTabs): the chat pinned first, never closed, titled "Chat" with an
//! icon only, and a tab for each code file and the Ongoing Feedback page, each opened under a key so asking again shows
//! the tab there; the bar hidden while the chat is the only tab; a history kept as a browser keeps one (100 entries)
//! for Alt+Left / Alt+Right; and any chat swap brings the chat tab to the front (#223). The tab strip's scrolling
//! (#96): a touchpad's pixel deltas move it as they come, a wheel's clicks glide eased, a new click going on from where
//! it is, never adding up to a runaway glide.

use crate::copy::say;

pub const HISTORY: usize = 100;
pub const CHAT: &str = "chat";

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Tab {
    pub key: String,
    pub title: String,
    pub icon: String,
    pub tooltip: String,
    pub pinned: bool,
}

/// One place shown: a tab, and a file's line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub key: String,
    pub line: Option<u32>,
}

/// What back or forward wants.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Went {
    Nothing,
    /// Shown: its tab's there.
    Shown(String),
    /// Its tab was closed: open it again (a file's code at its line) or say it's gone (go again).
    Reopen(Place),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tabs {
    pub tabs: Vec<Tab>,
    pub selected: String,
    history: Vec<Place>,
    at: usize,
    /// The bar shows with the chat alone too (Record's).
    pub shown_alone: bool,
}

impl Default for Tabs {
    fn default() -> Self {
        Self::new()
    }
}

impl Tabs {
    /// Baude's: the chat pinned.
    pub fn new() -> Self {
        let chat = Tab {
            key: CHAT.into(),
            title: say("chats.chat", &[]),
            icon: "baude-claude-symbolic".into(),
            tooltip: say("chats.chat", &[]),
            pinned: true,
        };
        Self {
            tabs: vec![chat],
            selected: CHAT.into(),
            history: vec![Place {
                key: CHAT.into(),
                line: None,
            }],
            at: 0,
            shown_alone: false,
        }
    }

    /// The bar's shown: something beside the pinned tabs.
    pub fn bar_shown(&self) -> bool {
        self.shown_alone || self.tabs.iter().any(|t| !t.pinned)
    }

    pub fn has(&self, key: &str) -> bool {
        self.tabs.iter().any(|t| t.key == key)
    }

    /// What's under key opened (or its tab shown again, titled anew) and shown.
    pub fn open(&mut self, tab: Tab, line: Option<u32>) {
        match self.tabs.iter_mut().find(|t| t.key == tab.key) {
            Some(there) => {
                there.title = tab.title;
                there.tooltip = tab.tooltip;
                there.icon = tab.icon;
            }
            None => self.tabs.push(tab.clone()),
        }
        self.show(&tab.key, line);
    }

    /// A code file's tab: its name (and note), a script icon, its path as tooltip; keyed by its path and note.
    pub fn code_tab(path: &str, note: Option<&str>) -> Tab {
        let name = path.rsplit('/').next().unwrap_or(path);
        Tab {
            key: format!("code:{path}:{}", note.unwrap_or("")),
            title: match note {
                Some(note) => format!("{name} ({note})"),
                None => name.to_owned(),
            },
            icon: "text-x-script-symbolic".into(),
            tooltip: path.to_owned(),
            pinned: false,
        }
    }

    /// The Ongoing Feedback page's tab.
    pub fn feedback_tab() -> Tab {
        Tab {
            key: "feedback".into(),
            title: say("feedback.title", &[]),
            icon: "mail-send-symbolic".into(),
            tooltip: say("window.feedback_tab_tip", &[]),
            pinned: false,
        }
    }

    /// A tab clicked, or a place gone to: shown and kept in the history (forward forgotten).
    pub fn show(&mut self, key: &str, line: Option<u32>) {
        if !self.has(key) {
            return;
        }
        self.selected = key.to_owned();
        let place = Place {
            key: key.into(),
            line,
        };
        if self.history.get(self.at) == Some(&place) {
            return;
        }
        self.history.truncate(self.at + 1);
        self.history.push(place);
        if self.history.len() > HISTORY {
            self.history.remove(0);
        }
        self.at = self.history.len() - 1;
    }

    /// Any chat swap (sidebar, Meta's list, New session, /clear…): the chat tab to the front (#223).
    pub fn chat_swapped(&mut self) {
        self.show(CHAT, None);
    }

    /// A tab's ×, or Ctrl+W on the tab shown: closed unless pinned; the one before it shown. Its key, if closed.
    pub fn close(&mut self, key: &str) -> Option<String> {
        let at = self.tabs.iter().position(|t| t.key == key && !t.pinned)?;
        self.tabs.remove(at);
        if self.selected == key {
            let next = self
                .tabs
                .get(at.saturating_sub(1).max(0))
                .or(self.tabs.first())
                .map(|t| t.key.clone());
            self.selected = next.unwrap_or_else(|| CHAT.into());
        }
        Some(key.to_owned())
    }

    pub fn close_current(&mut self) -> Option<String> {
        let key = self.selected.clone();
        self.close(&key)
    }

    fn go(&mut self, to: usize) -> Went {
        self.at = to;
        let place = self.history[to].clone();
        if self.has(&place.key) {
            self.selected = place.key.clone();
            Went::Shown(place.key)
        } else {
            Went::Reopen(place)
        }
    }

    /// Where back and forward are now (a code tab's line with its key).
    pub fn place(&self) -> Option<&Place> {
        self.history.get(self.at)
    }

    /// Alt+Left.
    pub fn back(&mut self) -> Went {
        if self.at == 0 {
            return Went::Nothing;
        }
        self.go(self.at - 1)
    }

    /// Alt+Right.
    pub fn forward(&mut self) -> Went {
        if self.at + 1 >= self.history.len() {
            return Went::Nothing;
        }
        self.go(self.at + 1)
    }

    /// A place back or forward went to that's gone: dropped (the step goes on past it).
    pub fn gone(&mut self) {
        if self.at < self.history.len() {
            self.history.remove(self.at);
            self.at = self.at.min(self.history.len().saturating_sub(1));
        }
    }
}

/// A sideways strip's scrolling (widgets.ScrollGlide): pixels move it as they come; a wheel's click glides 80 px,
/// eased out over 160 ms, a click during a glide going on from its target (no adding up beyond it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glide {
    pub value: f64,
    from: f64,
    target: f64,
    /// When the glide started (ms on the frame clock), if one's on.
    started: Option<f64>,
}

pub const GLIDE_STEP: f64 = 80.0;
pub const GLIDE_MS: f64 = 160.0;

impl Glide {
    pub fn new(value: f64) -> Self {
        Self {
            value,
            from: value,
            target: value,
            started: None,
        }
    }

    /// A touchpad's pixel delta: moved now, any glide stopped. max: how far it scrolls.
    pub fn pixels(&mut self, delta: f64, max: f64) {
        self.started = None;
        self.value = (self.value + delta).clamp(0.0, max.max(0.0));
        self.target = self.value;
    }

    /// A wheel's clicks (±1 each): a glide to the next stop from where the last was going.
    pub fn clicks(&mut self, clicks: f64, max: f64, now_ms: f64) {
        let base = if self.started.is_some() {
            self.target
        } else {
            self.value
        };
        self.from = self.value;
        self.target = (base + clicks * GLIDE_STEP).clamp(0.0, max.max(0.0));
        self.started = Some(now_ms);
    }

    /// Each frame while gliding: the value now; false once it's there (no more frames wanted).
    pub fn tick(&mut self, now_ms: f64) -> bool {
        let Some(start) = self.started else {
            return false;
        };
        let t = ((now_ms - start) / GLIDE_MS).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - t).powi(3);
        self.value = self.from + (self.target - self.from) * eased;
        if t >= 1.0 {
            self.started = None;
            self.value = self.target;
        }
        self.started.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bar_hidden_with_the_chat_alone() {
        let mut tabs = Tabs::new();
        assert!(!tabs.bar_shown());
        assert_eq!(tabs.tabs[0].title, "Chat");
        tabs.open(Tabs::code_tab("/x/main.rs", None), Some(3));
        assert!(tabs.bar_shown());
        assert_eq!(tabs.selected, "code:/x/main.rs:");
        tabs.open(Tabs::code_tab("/x/main.rs", None), Some(9));
        assert_eq!(tabs.tabs.len(), 2);
        assert!(tabs.close(CHAT).is_none());
        tabs.chat_swapped();
        assert_eq!(tabs.selected, CHAT);
    }

    #[test]
    fn history_back_forward_and_reopen() {
        let mut tabs = Tabs::new();
        tabs.open(Tabs::feedback_tab(), None);
        tabs.open(Tabs::code_tab("/a.rs", None), Some(1));
        assert_eq!(tabs.back(), Went::Shown("feedback".into()));
        assert_eq!(tabs.forward(), Went::Shown("code:/a.rs:".into()));
        tabs.close_current();
        assert_eq!(tabs.selected, "feedback");
        assert!(matches!(tabs.back(), Went::Shown(_)));
        assert!(matches!(
            tabs.forward(),
            Went::Reopen(Place { line: Some(1), .. })
        ));
        assert_eq!(tabs.forward(), Went::Nothing);
    }

    #[test]
    fn glide_has_no_runaway() {
        let mut glide = Glide::new(0.0);
        glide.clicks(1.0, 1000.0, 0.0);
        glide.clicks(1.0, 1000.0, 10.0);
        assert!(glide.tick(80.0));
        assert!(!glide.tick(400.0));
        assert_eq!(glide.value, 160.0);
        glide.pixels(-500.0, 1000.0);
        assert_eq!(glide.value, 0.0);
    }
}
