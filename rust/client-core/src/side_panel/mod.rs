//! The side panel (sidepanel.SidePanel, schema/ui/SidePanel.region.json): its pages, their order and which show, the
//! page it opens on, its width, and what each page keeps per chat. Each page's own state, actions and copy are in the
//! module named for it; both frontends draw them.

pub mod artifacts;
pub mod browser;
pub mod code;
pub mod files;
pub mod git;
pub mod memory;
pub mod rows;
pub mod side_questions;
pub mod signal;
pub mod tasks;
pub mod work;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::{copy::say, state::HostItem, wire::types::Session};

/// A page of the side panel, in the switcher's order, left to right.
#[derive(
    Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, Default,
)]
pub enum Page {
    Memory,
    Browser,
    Tasks,
    Subagents,
    #[default]
    Processes,
    SideQuestions,
    Artifacts,
    Files,
    Git,
    Signal,
}

impl Page {
    pub const ALL: [Page; 10] = [
        Page::Memory,
        Page::Browser,
        Page::Tasks,
        Page::Subagents,
        Page::Processes,
        Page::SideQuestions,
        Page::Artifacts,
        Page::Files,
        Page::Git,
        Page::Signal,
    ];

    /// Its name in the Python app's stack (what --page and the scenes call it).
    pub fn key(self) -> &'static str {
        match self {
            Page::Memory => "memory",
            Page::Browser => "browser",
            Page::Tasks => "tasks",
            Page::Subagents => "agents",
            Page::Processes => "processes",
            Page::SideQuestions => "btw",
            Page::Artifacts => "artifacts",
            Page::Files => "files",
            Page::Git => "git",
            Page::Signal => "refs",
        }
    }

    pub fn from_key(key: &str) -> Option<Page> {
        Page::ALL.into_iter().find(|page| page.key() == key)
    }

    /// The switcher's title for it (schema/copy).
    pub fn title(self) -> String {
        match self {
            Page::Memory => say("bot_memory.title", &[]),
            Page::Browser => say("bot_browser.title", &[]),
            Page::Tasks => say("tasks.title", &[]),
            Page::Subagents => say("side_panel.subagents", &[]),
            Page::Processes => say("side_panel.processes", &[]),
            Page::SideQuestions => say("side_panel.side_questions", &[]),
            Page::Artifacts => say("side_panel.artifacts", &[]),
            Page::Files => say("lookup.files", &[]),
            Page::Git => say("git.title", &[]),
            Page::Signal => say("side_panel.signal", &[]),
        }
    }

    /// Its icon, by freedesktop name, then the name to fall back to where a theme hasn't the first (themed_icon).
    pub fn icon(self) -> (&'static str, &'static str) {
        match self {
            Page::Memory => ("document-edit-symbolic", "document-edit-symbolic"),
            Page::Browser => ("web-browser-symbolic", "web-browser-symbolic"),
            Page::Tasks => ("alarm-symbolic", "alarm-symbolic"),
            Page::Subagents => ("system-users-symbolic", "system-users-symbolic"),
            Page::Processes => ("utilities-terminal-symbolic", "utilities-terminal-symbolic"),
            Page::SideQuestions => ("dialog-question-symbolic", "dialog-question-symbolic"),
            Page::Artifacts => ("globe-symbolic", "web-browser-symbolic"),
            Page::Files => ("folder-symbolic", "folder-symbolic"),
            Page::Git => ("vcs-branch-symbolic", "media-playlist-shuffle-symbolic"),
            Page::Signal => ("insert-link-symbolic", "emblem-symbolic-link-symbolic"),
        }
    }

    /// Shown for some chats only (Memory, Browser, Tasks: see shown_for).
    pub fn bot_only(self) -> bool {
        matches!(self, Page::Memory | Page::Browser | Page::Tasks)
    }

    /// Whether the switcher shows it for chat (sidepanel.bot_changed): Memory for a Bot and its subchats (its Bot's
    /// memory: P687), Tasks for a Bot, Browser for every chat on a host (P666), the rest always.
    pub fn shown_for(self, chat: Option<&Session>) -> bool {
        match self {
            Page::Memory => is_bot(chat) || is_bot_chat(chat),
            Page::Tasks => is_bot(chat),
            Page::Browser => chat.is_some(),
            _ => true,
        }
    }
}

/// Whether chat is a Bot.
pub fn is_bot(chat: Option<&Session>) -> bool {
    chat.is_some_and(|chat| matches!(chat.bot, Some(Some(_))))
}

/// Whether chat is a Bot or one of a Bot's chats (bot_of: P687).
pub fn is_bot_chat(chat: Option<&Session>) -> bool {
    is_bot(chat) || chat.is_some_and(|chat| matches!(chat.bot_of, Some(Some(_))))
}

/// The pages the switcher shows for chat, in order. (Meta isn't one: it opens in the main area, from its row under the
/// Inbox: BaudeInternal#428.)
pub fn pages(chat: Option<&Session>) -> Vec<Page> {
    Page::ALL
        .into_iter()
        .filter(|page| page.shown_for(chat))
        .collect()
}

/// The page shown after switching to chat: one the chat doesn't have falls back to Subagents (bot_changed).
pub fn page_for(chat: Option<&Session>, shown: Page) -> Page {
    if shown.shown_for(chat) {
        shown
    } else {
        Page::Subagents
    }
}

/// The page the panel opens on when what opens it names none (the status bar's ⚙ button): Subagents while a
/// subagent runs, else Processes.
pub fn default_page(subagents_running: bool) -> Page {
    if subagents_running {
        Page::Subagents
    } else {
        Page::Processes
    }
}

/// The panel's width rules (windowdrafts.place_split, split_dragged).
pub mod width {
    /// The least a shown panel is.
    pub const LEAST: i32 = 320;
    /// Dragged under this, it slides shut.
    pub const SHUT: i32 = 24;
    /// The settings key a dragged width is kept under.
    pub const KEY: &str = "panel_width";

    /// The width it opens at in a split width wide: the remembered one, else 36% of it (320 to 460); never squeezing
    /// the chat under chat_least, never under LEAST.
    pub fn open(split: i32, remembered: Option<i32>, chat_least: i32) -> i32 {
        let want = remembered.unwrap_or_else(|| ((split as f64 * 0.36) as i32).clamp(LEAST, 460));
        want.min(split - chat_least).max(LEAST)
    }

    /// A drag to want: Some(width) shown, None slid shut (under SHUT).
    pub fn dragged(want: i32, split: i32, chat_least: i32) -> Option<i32> {
        (want >= SHUT).then(|| want.clamp(LEAST, (split - chat_least).max(LEAST)))
    }
}

/// What the side panel keeps for one chat while another is shown (sidepanel "state kept per page"): its page, and each
/// page's own state.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ChatPanel {
    pub page: Page,
    pub git: git::ChatGit,
    pub files: files::ChatFiles,
    /// Each page's list scroll, by page key.
    pub scroll: BTreeMap<String, f64>,
}

/// The side panel's state for one window: open or not, and each chat's ChatPanel.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelState {
    pub chats: BTreeMap<String, ChatPanel>,
}

impl PanelState {
    pub fn chat(&mut self, item: &HostItem) -> &mut ChatPanel {
        self.chats
            .entry(format!("{}\u{1}{}", item.host, item.id))
            .or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widths() {
        assert_eq!(width::open(1000, None, 360), 360);
        assert_eq!(width::open(2000, None, 360), 460);
        assert_eq!(width::open(700, None, 360), 320);
        assert_eq!(width::open(1000, Some(500), 600), 400);
        assert_eq!(width::open(500, Some(400), 360), 320);
        assert_eq!(width::dragged(10, 1000, 360), None);
        assert_eq!(width::dragged(100, 1000, 360), Some(320));
    }

    #[test]
    fn keys_round_trip() {
        for page in Page::ALL {
            assert_eq!(Page::from_key(page.key()), Some(page));
        }
    }
}
