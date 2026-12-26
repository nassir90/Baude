//! The side panel (schema/ui/SidePanel.region.json): its pages, their order and which show, the
//! page it opens on, its width, and what each page keeps per chat. Each page's own state, actions and copy are in the
//! module named for it; both frontends draw them.

pub mod artifacts;
#[cfg(not(target_arch = "wasm32"))]
pub mod browser;
pub mod code;
/// A diff as rows with line numbers and colours: the Git page's.
#[cfg(not(target_arch = "wasm32"))]
pub mod diff;
#[cfg(not(target_arch = "wasm32"))]
pub mod files;
#[cfg(not(target_arch = "wasm32"))]
pub mod git;
#[cfg(not(target_arch = "wasm32"))]
pub mod memory;
pub mod rows;
#[cfg(not(target_arch = "wasm32"))]
pub mod side_questions;
#[cfg(not(target_arch = "wasm32"))]
pub mod signal;
pub mod tasks;
pub mod told;
#[cfg(not(target_arch = "wasm32"))]
pub mod work;

#[cfg(not(target_arch = "wasm32"))]
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[cfg(not(target_arch = "wasm32"))]
use crate::state::HostItem;
use crate::{copy::say, wire::types::Session};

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

    /// Its name (what --page and the scenes call it).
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

    /// It shows its host's files.
    pub fn of_files(self) -> bool {
        matches!(self, Page::Files | Page::Git)
    }

    /// Whether the switcher shows it for chat: Memory for a Bot and its subchats (its Bot's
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
/// Inbox: BaudeInternal#428.) reads: the files of its host may be read from here (Host Read): Files and Git otherwise
/// aren't offered.
pub fn pages(chat: Option<&Session>, reads: bool) -> Vec<Page> {
    Page::ALL
        .into_iter()
        .filter(|page| page.shown_for(chat) && (reads || !page.of_files()))
        .collect()
}

/// The page shown after switching to chat: one the chat doesn't have falls back to Subagents (bot_changed).
pub fn page_for(chat: Option<&Session>, shown: Page, reads: bool) -> Page {
    if shown.shown_for(chat) && (reads || !shown.of_files()) {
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

/// The panel's width rules (its least, where it's placed, as it's dragged).
pub mod width {
    /// The least a shown panel is (narrower than its pages' switcher, which scrolls;
    /// PR #748). A page that needs more holds it wider.
    pub const LEAST: i32 = 260;
    /// The least it opens at, and the most a first opening takes (place_split).
    pub const OPEN_LEAST: i32 = 320;
    pub const OPEN_MOST: i32 = 460;
    /// Dragged on until it'd be this wide or less, it slides shut (PaneSlide.CLOSE_WITHIN).
    pub const SHUT: i32 = 24;
    /// A drag's width is saved this long after the rule stops moving (split_dragged).
    pub const SAVE_AFTER_MS: u64 = 400;

    /// The width it opens at in a split width wide (place_split): the remembered one, else 36% of it (320 to 460);
    /// not squeezing the chat under chat_least, unless that'd make it narrower than OPEN_LEAST.
    pub fn open(split: i32, remembered: Option<i32>, chat_least: i32) -> i32 {
        let want = remembered
            .unwrap_or_else(|| ((split as f64 * 0.36) as i32).clamp(OPEN_LEAST, OPEN_MOST));
        want.min(split - chat_least).max(OPEN_LEAST)
    }

    /// The most it can be in a split width wide: what leaves the chat its least (P115: the side bars stop there, they
    /// never go over the chat), never under least.
    pub fn most(split: i32, chat_least: i32, least: i32) -> i32 {
        (split - chat_least).max(least)
    }

    /// The rule dragged to leave the panel want wide (PaneSlide._drag_update): Some(width) shown, stopped at least
    /// (its own, or its page's) and at the chat's least; None: dragged so far it's to slide shut.
    pub fn dragged(want: i32, split: i32, chat_least: i32, least: i32) -> Option<i32> {
        (want > SHUT).then(|| want.clamp(least, most(split, chat_least, least)))
    }
}

/// The panel sliding open and shut (SLIDE_MS, ease-out cubic).
pub mod slide {
    use std::time::Duration;

    use crate::rt::Instant;

    pub const MS: u64 = 180;

    /// Adw.Easing.EASE_OUT_CUBIC.
    pub fn ease_out_cubic(t: f64) -> f64 {
        let t = t.clamp(0., 1.);
        1. - (1. - t).powi(3)
    }

    /// A slide from one width to another (0: shut), for a frontend that draws its own frames.
    #[derive(Clone, Copy, Debug, PartialEq)]
    pub struct Slide {
        pub from: f64,
        pub to: f64,
        pub start: Instant,
    }

    impl Slide {
        pub fn new(from: f64, to: f64) -> Self {
            Self {
                from,
                to,
                start: Instant::now(),
            }
        }

        /// One from there to there, or none where nothing's to move (the system set to reduce motion): there at once.
        pub fn if_moving(from: f64, to: f64, still: bool) -> Option<Self> {
            (!still).then(|| Self::new(from, to))
        }

        /// Where it is at now.
        pub fn at(&self, now: Instant) -> f64 {
            let t = now.saturating_duration_since(self.start).as_secs_f64()
                / Duration::from_millis(MS).as_secs_f64();
            self.from + (self.to - self.from) * ease_out_cubic(t)
        }

        pub fn done(&self, now: Instant) -> bool {
            now.saturating_duration_since(self.start) >= Duration::from_millis(MS)
        }
    }
}

/// Where the switcher's row is scrolled to bring the shown page's button into view (SidePanel.page_in_view): only as
/// far as that takes, not at all if it's in view already (BaudeInternal#535). at: the scroll now; page: the width
/// seen; end: the furthest it scrolls; start, stop: the button's edges in the row. None: no scroll.
pub fn page_in_view(at: f64, page: f64, end: f64, start: f64, stop: f64) -> Option<f64> {
    const MARGIN: f64 = 6.;
    if end <= 0. {
        return None;
    }
    let (start, stop) = (start - MARGIN, stop + MARGIN);
    if start < at {
        Some(start.max(0.))
    } else if stop > at + page {
        Some(end.min(stop - page))
    } else {
        None
    }
}

/// What a scene asks of the panel itself (--scene panel:shut, panel:narrow, panel:widest, panel:<width>).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneWidth {
    Shut,
    Narrowest,
    Widest,
    Width(i32),
}

pub fn scene_width(ask: &str) -> Option<SceneWidth> {
    match ask.strip_prefix("panel:")? {
        "shut" => Some(SceneWidth::Shut),
        "narrow" => Some(SceneWidth::Narrowest),
        "widest" => Some(SceneWidth::Widest),
        n => n.parse().ok().map(SceneWidth::Width),
    }
}

/// Where a page's detail goes back to (schema/ui/SidePanel.region: list to detail): its back button's tooltip, and its
/// place: a list row's detail has it at the header's end, where the row's › was; Signal's name cards at the start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackTo {
    Subagents,
    Processes,
    SideQuestions,
    /// Signal's names.
    Names,
    /// Signal's names, from its reader's page (a row's header: back at the end).
    Reader,
}

impl BackTo {
    pub fn tip(self) -> String {
        say(
            match self {
                BackTo::Subagents => "side_panel.all_subagents",
                BackTo::Processes => "side_panel.all_processes",
                BackTo::SideQuestions => "side_questions.all",
                BackTo::Names | BackTo::Reader => "signal.all_names",
            },
            &[],
        )
    }

    /// The back button at the header's start (a card's) rather than its end (a row's).
    pub fn at_start(self) -> bool {
        self == BackTo::Names
    }
}

/// A background task or subagent the open chat's agent is running, for the status bar's button.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct RunningTask {
    pub description: String,
    pub subagent: bool,
}

/// The status bar's button while anything runs (update_tasks_indicator): its words ("⚙ 2 background processes · 1
/// subagent running") and its tooltip (that, each task's description, and that a click opens the panel). None: hidden.
pub fn running_line(tasks: &[RunningTask]) -> Option<(String, String)> {
    if tasks.is_empty() {
        return None;
    }
    let agents = tasks.iter().filter(|task| task.subagent).count();
    let procs = tasks.len() - agents;
    let mut parts = vec![];
    if procs > 0 {
        parts.push(say("status_bar.processes", &[("n", procs.into())]));
    }
    if agents > 0 {
        parts.push(say("status_bar.subagents", &[("n", agents.into())]));
    }
    let said = say("status_bar.running", &[("tasks", parts.join(" · ").into())]);
    let mut tip = vec![said.clone()];
    tip.extend(tasks.iter().map(|task| {
        if task.description.is_empty() {
            say("task_notes.unnamed", &[])
        } else {
            task.description.clone()
        }
    }));
    tip.push(say("status_bar.open_panel", &[]));
    Some((said, tip.join("\n")))
}

/// The least of running_line's words, where there's no room for all of them: up to its first count ("⚙ 12…").
pub fn running_least(said: &str) -> String {
    let count = said.find(char::is_numeric).unwrap_or(said.len());
    let end = said[count..].find(|c: char| !c.is_numeric()).map_or(said.len(), |n| count + n);
    format!("{}…", &said[..end])
}

/// What chat's agent is running in the background, as its listing has it (Session.commands' background ones, and
/// running_tasks' others: its subagents). The Subagents page knows its subagents' descriptions from their transcripts,
/// and may say them instead (the frontends' SidePanel::running_tasks hook).
pub fn running_tasks(chat: &Session) -> Vec<RunningTask> {
    let commands = chat.commands.clone().unwrap_or_default();
    let mut tasks: Vec<RunningTask> = commands
        .iter()
        .filter(|command| command.background == Some(true))
        .map(|command| RunningTask {
            description: command.what.clone().unwrap_or_default(),
            subagent: false,
        })
        .collect();
    for id in chat.running_tasks.clone().unwrap_or_default() {
        if !commands.iter().any(|command| command.id == id) {
            tasks.push(RunningTask {
                description: String::new(),
                subagent: true,
            });
        }
    }
    tasks
}

/// What the side panel keeps for one chat while another is shown: its page, and each
/// page's own state.
#[cfg(not(target_arch = "wasm32"))]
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
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PanelState {
    pub chats: BTreeMap<String, ChatPanel>,
}

#[cfg(not(target_arch = "wasm32"))]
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
    fn a_running_line_cut_short_keeps_its_count() {
        let task = |subagent| RunningTask { description: String::new(), subagent };
        let line = |procs: usize, agents: usize| running_line(&[vec![task(false); procs], vec![task(true); agents]].concat()).unwrap().0;
        assert_eq!(running_least(&line(12, 4)), "⚙ 12…");
        assert_eq!(running_least(&line(0, 1)), "⚙ 1…");
        assert_eq!(running_least("⚙"), "⚙…");
    }

    #[test]
    fn widths() {
        assert_eq!(width::open(1000, None, 360), 360);
        assert_eq!(width::open(2000, None, 360), 460);
        assert_eq!(width::open(700, None, 360), 320);
        assert_eq!(width::open(1000, Some(500), 600), 400);
        assert_eq!(width::open(500, Some(400), 360), 320);
        assert_eq!(width::open(1000, Some(270), 360), 320);
        assert_eq!(width::dragged(10, 1000, 360, 260), None);
        assert_eq!(width::dragged(24, 1000, 360, 260), None);
        assert_eq!(width::dragged(100, 1000, 360, 260), Some(260));
        assert_eq!(width::dragged(100, 1000, 360, 300), Some(300));
        assert_eq!(width::dragged(900, 1000, 360, 260), Some(640));
    }

    #[test]
    fn slides() {
        assert!(slide::Slide::if_moving(0., 300., true).is_none());
        assert_eq!(slide::Slide::if_moving(0., 300., false).unwrap().to, 300.);
        assert_eq!(slide::ease_out_cubic(0.), 0.);
        assert_eq!(slide::ease_out_cubic(1.), 1.);
        assert!(slide::ease_out_cubic(0.5) > 0.5);
        let s = slide::Slide::new(0., 300.);
        assert_eq!(s.at(s.start), 0.);
        let end = s.start + std::time::Duration::from_millis(slide::MS + 1);
        assert_eq!(s.at(end), 300.);
        assert!(s.done(end));
    }

    #[test]
    fn switcher_scrolls_only_as_far_as_needed() {
        // in view already: still
        assert_eq!(page_in_view(0., 200., 300., 20., 80.), None);
        // off the end: just far enough
        assert_eq!(page_in_view(0., 200., 300., 250., 300.), Some(106.));
        // off the start
        assert_eq!(page_in_view(150., 200., 300., 100., 140.), Some(94.));
        // nothing to scroll
        assert_eq!(page_in_view(0., 200., 0., 250., 300.), None);
        // never past the end
        assert_eq!(page_in_view(0., 200., 100., 250., 300.), Some(100.));
    }

    #[test]
    fn keys_round_trip() {
        for page in Page::ALL {
            assert_eq!(Page::from_key(page.key()), Some(page));
        }
    }
}
