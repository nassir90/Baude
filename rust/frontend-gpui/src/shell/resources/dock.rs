//! The dock under ☰ → Docker's table (kubedock.KubeDock, GTK's resources::dock), as Freelens docks them: a tab per log
//! followed or shell, any number of each, on a strip; the picked tab's controls at the strip's end, its log or
//! terminal under it. Closing a tab stops what it runs; closing the last hides the dock. A middle click on a tab
//! closes it, as a browser's.

use frontend_gpui::term::Terminal;
use gpui::{Entity, FollowMode, ListAlignment, ListState, px};

/// The newest lines a log keeps (KUBE_LOG_LINES).
pub(in crate::shell) const LOG_LINES: usize = 5000;

pub(in crate::shell) enum Kind {
    Logs(Logs),
    /// A shell: its terminal (None: none running), the containers it may run in (a pod's) and the one picked, and
    /// what it says (its cluster removed).
    Shell { term: Option<Entity<Terminal>>, names: Vec<String>, at: usize, state: String },
}

pub(in crate::shell) struct Tab {
    /// What it's found again by (a log's or a shell's of one object).
    pub key: String,
    /// The cluster or context it's of (its cluster removed: it says so).
    pub context: String,
    pub icon: &'static str,
    pub title: String,
    pub tip: String,
    pub kind: Kind,
}

/// A log followed: its lines (the newest LOG_LINES), kept to the newest as they come unless you've scrolled up (the
/// list's tail mode: scrolling back to the end goes on), wrapped or not, found in; its state (following, how it ended).
pub(in crate::shell) struct Logs {
    /// (shared with the list drawing them: copied only as it changes while drawn)
    pub lines: std::rc::Rc<Vec<String>>,
    /// A line not ended yet (what came last didn't end with a newline).
    partial: String,
    pub list: ListState,
    pub state: String,
    pub wrap: bool,
    /// The find box open, and the line its last match jumped to.
    pub finding: bool,
    pub found_at: Option<usize>,
    /// The follow, stopped as the tab closes; its number (lines of another follow aren't its).
    pub stop: Option<tokio::task::AbortHandle>,
    pub follow_id: u64,
    /// A pod's: its containers (an init container so called), the one followed, and its previous run's asked for.
    pub containers: Vec<String>,
    pub container: usize,
    pub previous: bool,
    pub can_previous: bool,
}

impl Logs {
    pub fn new(wrap: bool) -> Self {
        let list = ListState::new(0, ListAlignment::Top, px(400.));
        list.set_follow_mode(FollowMode::Tail);
        Self { lines: Default::default(), partial: String::new(), list, state: String::new(), wrap, finding: false, found_at: None, stop: None, follow_id: 0, containers: Vec::new(), container: 0, previous: false, can_previous: false }
    }

    /// Lines come in: added at the end; the oldest go past LOG_LINES (a tenth at a time).
    pub fn text(&mut self, text: &str) {
        let mut whole = std::mem::take(&mut self.partial);
        whole.push_str(text);
        // (after joining: a \r\n split between two pieces)
        let whole = whole.replace("\r\n", "\n");
        let mut parts: Vec<&str> = whole.split('\n').collect();
        let rest = parts.pop().unwrap_or_default().to_owned();
        let lines = std::rc::Rc::make_mut(&mut self.lines);
        let before = lines.len();
        lines.extend(parts.into_iter().map(str::to_owned));
        self.partial = rest;
        let after = lines.len();
        self.list.splice(before..before, after - before);
        if after > LOG_LINES + LOG_LINES / 10 {
            let cut = after - LOG_LINES;
            lines.drain(..cut);
            self.list.splice(0..cut, 0);
            self.found_at = self.found_at.and_then(|f| f.checked_sub(cut));
        }
        // (kept at the newest while following: the list's tail mode holds it there once it's at the end)
        if self.following() {
            self.list.scroll_to_end();
        }
    }

    /// Emptied, to follow from the start (another container, its previous run).
    pub fn restart(&mut self) {
        if let Some(stop) = self.stop.take() {
            stop.abort();
        }
        let n = self.lines.len();
        self.lines = Default::default();
        self.partial.clear();
        self.list.splice(0..n, 0);
        self.found_at = None;
        self.follow(true);
    }

    /// The log ended: what's left unended kept as its last line.
    pub fn ended(&mut self) {
        if !self.partial.is_empty() {
            let at = self.lines.len();
            std::rc::Rc::make_mut(&mut self.lines).push(std::mem::take(&mut self.partial));
            self.list.splice(at..at, 1);
        }
    }

    pub fn following(&self) -> bool {
        self.list.is_following_tail()
    }

    /// Keep to the newest line as lines come (on), or stay where it is.
    pub fn follow(&self, on: bool) {
        self.list.set_follow_mode(if on { FollowMode::Tail } else { FollowMode::Normal });
        if on {
            self.list.scroll_to_end();
        }
    }

    /// The next line with q in it after the last found (round to the first), scrolled to.
    pub fn find_next(&mut self, q: &str) {
        let q = q.to_lowercase();
        if q.is_empty() || self.lines.is_empty() {
            return;
        }
        let from = self.found_at.map_or(0, |f| f + 1);
        let n = self.lines.len();
        let hit = (0..n).map(|k| (from + k) % n).find(|&i| self.lines[i].to_lowercase().contains(&q));
        if let Some(i) = hit {
            self.found_at = Some(i);
            self.follow(false);
            self.list.scroll_to_reveal_item(i);
        }
    }
}

#[derive(Default)]
pub(in crate::shell) struct Dock {
    pub tabs: Vec<Tab>,
    pub picked: usize,
}

impl Dock {
    pub fn is_open(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn find(&self, key: &str) -> Option<usize> {
        self.tabs.iter().position(|t| t.key == key)
    }

    /// tab on the strip, picked.
    pub fn add(&mut self, tab: Tab) {
        self.tabs.push(tab);
        self.picked = self.tabs.len() - 1;
    }

    pub fn current(&mut self) -> Option<&mut Tab> {
        self.tabs.get_mut(self.picked)
    }

    /// A tab closed: what it ran stopped (a shell's terminal is the caller's to close); the one beside it picked.
    pub fn close(&mut self, at: usize) -> Option<Tab> {
        if at >= self.tabs.len() {
            return None;
        }
        let tab = self.tabs.remove(at);
        if let Kind::Logs(logs) = &tab.kind
            && let Some(stop) = &logs.stop
        {
            stop.abort();
        }
        if self.picked >= at && self.picked > 0 {
            self.picked -= 1;
        }
        self.picked = self.picked.min(self.tabs.len().saturating_sub(1));
        Some(tab)
    }

    /// Every tab closed; the shells' terminals given back to be closed.
    pub fn close_all(&mut self) -> Vec<Entity<Terminal>> {
        let mut terms = Vec::new();
        while let Some(tab) = self.close(0) {
            if let Kind::Shell { term: Some(term), .. } = tab.kind {
                terms.push(term);
            }
        }
        terms
    }

    /// A cluster removed: its tabs' logs and shells stopped, and they say so (the shells' terminals given back).
    pub fn gone(&mut self, context: &str, said: &str) -> Vec<Entity<Terminal>> {
        let mut terms = Vec::new();
        for t in self.tabs.iter_mut().filter(|t| t.context == context) {
            match &mut t.kind {
                Kind::Logs(l) => {
                    if let Some(stop) = l.stop.take() {
                        stop.abort();
                    }
                    // (what its follow still had queued isn't its any more: it says it was removed)
                    l.follow_id = 0;
                    l.state = said.to_owned();
                }
                Kind::Shell { term, state, .. } => {
                    terms.extend(term.take());
                    *state = said.to_owned();
                }
            }
        }
        terms
    }

    /// Wrap is every log's: the others follow the one toggled.
    pub fn wrap_all(&mut self, on: bool) {
        for t in &mut self.tabs {
            if let Kind::Logs(l) = &mut t.kind {
                l.wrap = on;
                l.list.remeasure();
            }
        }
    }
}
