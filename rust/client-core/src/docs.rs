//! A notebook of docs on a host, shown and edited as a Bot's Memory page shows a Bot's: its
//! Home (the memory op: Home.md) and its other pages (bot_docs), each in the page editor, what an agent wrote there
//! since you last decided shown as tracked changes decided from the review bar, what's written, accepted or rejected
//! saved to its host a moment after (merged with what the agent wrote meanwhile). Which notebook is the caller's
//! (DocsView::show): a Bot's (its session), or the host's Shared notebook (session "shared").
//!
//! The view is a state machine both frontends drive: what it asks of its host comes out as [`Ask`]s, each sent with
//! [`DocsRequest::send`] and its reply handed back to [`DocsView::took`]; [`DocsView::tick`] sends a save that's due.
//! The frontend draws [`DocsView::tracked`] in its page editor (again when [`DocsView::take_reload`] says so), and
//! hands back what's written in it ([`DocsView::typed`]).

use std::{
    collections::{BTreeMap, BTreeSet},
    time::{Duration, Instant},
};

use baude_wire::types::{
    BotDocs, BotDocsAction, BotDocsOp, BotDocsReply, BotDocsReplyChange,
    Error as WireError, Memory, MemoryOp, MemoryReply, MemoryReplyOp,
};

use crate::{
    connection::Client,
    copy::say,
    markdown_page::{self as page, HOME, Tracked},
    review::{Bar, Whole},
};

/// What's typed, saved this long after the last key.
pub const SAVE_MS: u64 = 600;
/// A save the agent's writing came before: sent again on what it wrote, this many times in all.
const TRIES: u32 = 3;
/// The page a link to the memory may name (Memory or Home: Home).
pub const ALIASES: [(&str, &str); 1] = [("Memory", HOME)];
/// The Shared notebook's session: no chat's or Bot's.
pub const SHARED: &str = "shared";

/// The notebook shown: the host it's on, and its session (a Bot's id, or SHARED).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct DocsTarget {
    pub host: String,
    pub session: String,
}

/// Typed wire request emitted by [`DocsView`].
#[derive(Clone, Debug, PartialEq)]
pub enum DocsRequest {
    Memory(Memory),
    BotDocs(BotDocs),
}

/// Typed wire reply accepted by [`DocsView::took`].
#[derive(Clone, Debug, PartialEq)]
pub enum DocsReply {
    Memory(MemoryReply),
    BotDocs(BotDocsReply),
    Error(Box<WireError>),
}

impl DocsRequest {
    /// Send this request over a host client and decode its typed reply.
    pub async fn send(&self, client: &Client) -> Result<DocsReply, String> {
        let answer = tokio::time::timeout(Duration::from_secs(60), async {
            match self {
                Self::Memory(req) => match client.call_or_error::<Memory, MemoryReply>(req).await {
                    Ok(Ok(reply)) => Ok(DocsReply::Memory(reply)),
                    Ok(Err(err)) => Ok(DocsReply::Error(err)),
                    Err(e) => Err(e.to_string()),
                },
                Self::BotDocs(req) => {
                    match client.call_or_error::<BotDocs, BotDocsReply>(req).await {
                        Ok(Ok(reply)) => Ok(DocsReply::BotDocs(reply)),
                        Ok(Err(err)) => Ok(DocsReply::Error(err)),
                        Err(e) => Err(e.to_string()),
                    }
                }
            }
        })
        .await;
        match answer {
            Ok(res) => res,
            Err(_) => Err(say("hosts.no_answer", &[])),
        }
    }
}

/// A request for its host, and what it's for (handed back with its reply).
#[derive(Clone, Debug)]
pub struct Ask {
    pub host: String,
    pub request: DocsRequest,
    pub token: Token,
}

#[derive(Clone, Debug)]
pub struct Token {
    /// The view that asked (DocsView::left's are others than the one shown).
    view: u64,
    round: u64,
    kind: Kind,
}

#[derive(Clone, Debug)]
enum Kind {
    ReadMemory,
    SaveMemory {
        base: Base,
        ours: String,
        seen: String,
        tries: u32,
    },
    List {
        review: bool,
        refresh_open: bool,
    },
    ReadDoc {
        page: String,
        doc_round: u64,
        review: bool,
    },
    WriteDoc {
        page: String,
        doc_round: u64,
    },
}

/// The memory as its host last said it: what a save's sent on (and what the agent wrote since, if it said so).
#[derive(Clone, Debug, Default)]
struct Base {
    text: String,
    seen: String,
    /// Its mtime as the host said it, kept exact (nanoseconds don't survive a float: the host took every save as
    /// written against another version, and none was ever saved).
    mtime: Option<serde_json::Number>,
    theirs: Option<String>,
}

/// What's in the editor's place when there's no page to show (an Adw.StatusPage: its title and description).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Status {
    pub title: String,
    pub text: String,
}

/// How long till a page's saved again, its last save not taken.
const AGAIN_S: u64 = 20;

/// A number no view or round had before.
pub fn fresh() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

#[derive(Clone, Default)]
pub struct DocsView {
    view: u64,
    /// Pages left with something in them their host hasn't taken yet: each as it was, saved in the background till it
    /// has, and shown as it is if it's come back to first.
    left: Vec<DocsView>,
    /// What was last said of the page, till a save of it's taken.
    said: Option<String>,
    target: Option<DocsTarget>,
    alive: bool,
    barred: Option<String>,
    round: u64,
    /// The page shown, None: Home (the memory).
    doc: Option<String>,
    doc_round: u64,
    base: Option<Base>,
    tracked: Tracked,
    reload: bool,
    /// Read, so it can be written in.
    pub sensitive: bool,
    /// Its text can be written in (not a page added, removed or moved: decided whole).
    pub editable: bool,
    dirty: bool,
    save_due: Option<Instant>,
    sending: u32,
    again: bool,
    failed: bool,
    /// Its host not reached after a read: the line above it, and why (its tooltip).
    pub offline: Option<(String, Option<String>)>,
    /// What's shown is its host's last copy of the Shared docs, to read only: the name of the host that keeps them, out
    /// of reach.
    copy_of: Option<String>,
    /// In the editor's place (nothing read yet, or the first read failed).
    pub status: Option<Status>,
    entries: Vec<(String, bool)>,
    pages: Vec<String>,
    files: BTreeSet<String>,
    marks: BTreeMap<String, String>,
    review_docs: bool,
    listed: bool,
    doc_base: Option<BotDocsReply>,
    doc_sending: bool,
    /// What's written or decided in the page isn't on its host yet: what's read of it is merged with that.
    doc_dirty: bool,
    /// The page's text and what's accepted of it, each time it was sent to be saved since the host last said it had been:
    /// a host that has just one of those has ours, whatever became of its reply.
    doc_sent: Vec<(String, String)>,
    /// The memory's, the same: each text sent, and what was written here that it was made of (merged with the agent's).
    sent: Vec<(String, String)>,
    /// Not read since an earlier run of the app: read before anything of it's saved.
    stale: bool,
    /// What a person wrote in the page (on what, and as it was) before the Bot put it in, took it away or moved it whole:
    /// kept till that's decided, and put in then.
    owed: Option<(String, String)>,
    /// That's a whole page's change decided, not what's written saved.
    deciding: bool,
    doc_save_due: Option<Instant>,
    index: usize,
    toasts: Vec<String>,
}

fn change_str(change: Option<BotDocsReplyChange>) -> Option<&'static str> {
    match change {
        Some(BotDocsReplyChange::Added) => Some("added"),
        Some(BotDocsReplyChange::Removed) => Some("removed"),
        Some(BotDocsReplyChange::Moved) => Some("moved"),
        Some(BotDocsReplyChange::Edited) => Some("edited"),
        None => None,
    }
}

fn said_error(err: &WireError) -> Option<String> {
    (!err.error.is_empty()).then(|| err.error.clone())
}

fn json_number(value: f64) -> Option<serde_json::Number> {
    serde_json::Number::from_f64(value)
}

impl DocsView {
    pub fn new() -> Self {
        Self {
            alive: true,
            status: Some(Status {
                title: say("bot_memory.no_memory", &[]),
                text: String::new(),
            }),
            ..Default::default()
        }
    }

    pub fn target(&self) -> Option<&DocsTarget> {
        self.target.as_ref()
    }

    /// The page and its changes, as the editor draws them.
    pub fn tracked(&self) -> &Tracked {
        &self.tracked
    }

    /// Why nothing in the notebook shown can be written or decided from here (access::docs_refused); None: it can.
    pub fn set_barred(&mut self, why: Option<String>) {
        self.barred = why;
    }

    pub fn barred(&self) -> Option<&str> {
        self.barred.as_deref()
    }

    /// Whether the editor's to draw tracked() afresh (it changed other than by what's typed in it), once.
    pub fn take_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload)
    }

    /// Something to be said of the page: once, however often its save's tried.
    fn toast(&mut self, what: String) {
        if self.said.as_ref() != Some(&what) {
            self.said = Some(what.clone());
            self.toasts.push(what);
        }
    }

    /// What's to be said in a toast, once.
    pub fn take_toasts(&mut self) -> Vec<String> {
        std::mem::take(&mut self.toasts)
    }

    /// The page shown (Home for the memory).
    pub fn shown_page(&self) -> &str {
        self.doc.as_deref().unwrap_or(HOME)
    }

    /// Its pages, as Record lists them (empty: a host without docs, only the memory shown, no breadcrumb or list).
    pub fn pages(&self) -> &[String] {
        &self.pages
    }

    /// Whether a page has a file (one without: a folder with nothing written yet, grey and italic).
    pub fn has_file(&self, page: &str) -> bool {
        self.files.contains(page)
    }

    /// A page's mark in the list (added, edited, moved, removed: tinted), if it has changes waiting.
    pub fn mark(&self, page: &str) -> Option<&str> {
        self.marks.get(page).map(String::as_str)
    }

    /// Whether its docs were listed: the breadcrumb and the list of pages shown.
    pub fn listed(&self) -> bool {
        self.listed
    }

    /// The pages right under one ("" for the top).
    pub fn under(&self, page: &str) -> Vec<&String> {
        page::under(&self.pages, page)
    }

    /// The breadcrumb: docs, then each page down to the one shown, each with whether it has pages under it (a menu).
    pub fn crumbs(&self) -> Vec<(String, String, bool)> {
        let shown = self.shown_page().to_owned();
        let parts: Vec<&str> = shown.split(':').collect();
        (0..=parts.len())
            .map(|i| {
                let here = parts[..i].join(":");
                let label = if i == 0 {
                    say("bot_memory.docs", &[])
                } else {
                    parts[i - 1].to_owned()
                };
                let menu = i < parts.len() || !self.under(&here).is_empty();
                (here, label, menu)
            })
            .collect()
    }

    /// The doc page a link names (Memory or Home: the memory; +Sub from the page shown; any case).
    pub fn page_named(&self, name: &str) -> String {
        page::page_target(self.shown_page(), name, &self.pages, &ALIASES)
    }

    /// The page a [name](Other.md) link goes to, if it's one of the docs.
    pub fn md_link(&self, uri: &str) -> Option<String> {
        page::md_link_page(self.shown_page(), uri, &self.pages, &ALIASES)
    }

    /// The review bar as it's to be drawn.
    pub fn bar(&self) -> Bar {
        let whole = self.whole();
        let from = self
            .doc_base
            .as_ref()
            .and_then(|b| b.from.as_ref().and_then(Option::as_deref))
            .map(str::to_owned);
        Bar::new(
            self.tracked.proposals.len(),
            self.index,
            whole.map(|w| (w, from.as_deref())),
            self.sensitive && self.barred.is_none(),
        )
    }

    /// The change highlighted (its index in tracked().proposals), if any.
    pub fn current(&self) -> Option<usize> {
        (self.whole().is_none() && !self.tracked.proposals.is_empty())
            .then(|| self.index.min(self.tracked.proposals.len() - 1))
    }

    fn whole(&self) -> Option<Whole> {
        self.doc
            .as_ref()
            .and(self.doc_base.as_ref())
            .and_then(|b| Whole::of(change_str(b.change.flatten())))
    }

    fn target_session(&self) -> String {
        self.target
            .as_ref()
            .expect("a notebook shown")
            .session
            .clone()
    }

    fn ask(&self, mut request: DocsRequest, kind: Kind) -> Ask {
        // (the Shared docs' host out of reach: another's last copy of them, to read)
        if self.target_session() == SHARED {
            match &mut request {
                DocsRequest::Memory(m) => m.copy = m.text.is_none().then_some(true),
                DocsRequest::BotDocs(d) => d.copy = matches!(d.action, BotDocsAction::List | BotDocsAction::Read).then_some(true),
            }
        }
        let target = self.target.as_ref().expect("a notebook shown");
        Ask {
            host: target.host.clone(),
            request,
            token: Token {
                view: self.view,
                round: self.round,
                kind,
            },
        }
    }

    /// Whether its host is reached now (a host gone: its last read greyed, saves held).
    pub fn set_alive(&mut self, alive: bool) {
        self.alive = alive;
    }

    /// The notebook to show (None: none, the page empty): read from its host, the page empty and not to be written in
    /// till that's in. What's written in the one shown before is saved first.
    pub fn show(&mut self, target: Option<DocsTarget>) -> Vec<Ask> {
        if target == self.target {
            return if self.failed && !self.dirty {
                self.refresh()
            } else {
                Vec::new()
            };
        }
        let mut asks = self.leave();
        self.round = fresh();
        self.doc_round = fresh();
        self.target = target;
        self.doc = None;
        self.doc_base = None;
        self.doc_sending = false;
        self.doc_save_due = None;
        self.entries.clear();
        self.pages.clear();
        self.files.clear();
        self.marks.clear();
        self.review_docs = false;
        self.listed = false;
        self.index = 0;
        self.offline = None;
        self.copy_of = None;
        self.base = None;
        self.again = false;
        self.sending = 0;
        self.dirty = false;
        self.save_due = None;
        self.failed = false;
        self.tracked = Tracked::default();
        self.reload = true;
        self.sensitive = false;
        self.editable = false;
        self.status = None;
        if self.target.is_none() {
            self.status = Some(Status {
                title: say("bot_memory.no_memory", &[]),
                text: String::new(),
            });
            return asks;
        }
        if self.come_back() {
            self.again = true;
        } else {
            asks.push(self.read_memory());
        }
        asks.push(self.list(false));
        asks
    }

    /// Whether its host has all that's written and decided in the page shown.
    pub fn settled(&self) -> bool {
        !self.dirty
            && self.save_due.is_none()
            && self.sending == 0
            && !self.doc_dirty
            && self.doc_save_due.is_none()
            && !self.doc_sending
            && self.owed.is_none()
    }

    /// Pages left behind that are saved now, let go of.
    fn done_with(&mut self) {
        while let Some(n) = self.left.iter().position(DocsView::settled) {
            let left = self.left.remove(n);
            if left.doc.is_none() && left.target == self.target && self.doc.is_some() {
                self.base = left.base;
            }
        }
    }

    /// The page shown let go of, for another: what's written in it saved now, and if that isn't done with (a save of
    /// it under way already, or its host not there) it's left behind till it is.
    fn leave(&mut self) -> Vec<Ask> {
        let asks = self.flush();
        if self.target.is_some() && !self.settled() {
            let mut left = DocsView { left: Vec::new(), toasts: Vec::new(), alive: true, reload: false, ..self.clone() };
            left.wait(Instant::now());
            self.left.push(left);
            self.view = fresh();
        }
        (self.dirty, self.save_due, self.sending) = (false, None, 0);
        (self.doc_dirty, self.doc_save_due, self.doc_sending, self.deciding) = (false, None, false, false);
        (self.doc_sent, self.sent, self.owed, self.stale, self.said) = (Vec::new(), Vec::new(), None, false, None);
        asks
    }

    /// (not saved, nothing of it under way and nothing due: tried again in a while)
    fn wait(&mut self, now: Instant) {
        if !self.settled() && self.sending == 0 && !self.doc_sending && self.save_due.is_none() && self.doc_save_due.is_none() {
            let due = Some(now + Duration::from_secs(AGAIN_S));
            if self.doc.is_some() {
                self.doc_save_due = due;
            } else {
                self.save_due = due;
            }
        }
    }

    /// The page now to be shown, if it was left behind and isn't saved yet, as it was left.
    fn come_back(&mut self) -> bool {
        let Some(n) = self.left.iter().position(|l| l.target == self.target && l.doc == self.doc) else { return false };
        let l = self.left.remove(n);
        self.view = l.view;
        self.tracked = l.tracked;
        self.index = l.index;
        self.again = l.again;
        (self.dirty, self.save_due, self.sending) = (l.dirty, l.save_due, l.sending);
        (self.doc_dirty, self.doc_save_due, self.doc_sending, self.deciding) =
            (l.doc_dirty, l.doc_save_due, l.doc_sending, l.deciding);
        (self.doc_base, self.doc_round) = (l.doc_base, l.doc_round);
        (self.doc_sent, self.sent, self.owed, self.stale, self.said) = (l.doc_sent, l.sent, l.owed, l.stale, l.said);
        if self.doc.is_none() {
            self.base = l.base;
        }
        // (a page being saved can't be decided on, but is written in)
        self.sensitive = !self.doc_sending;
        self.editable = l.editable;
        self.status = None;
        self.offline = None;
        self.reload = true;
        // (tried at once, not when it would have been)
        let now = Some(Instant::now());
        if self.save_due.is_some() {
            self.save_due = now;
        }
        if self.doc_save_due.is_some() {
            self.doc_save_due = now;
        }
        true
    }

    /// Read again (a turn of its agent ended: it may have written in it), once what's written here is saved.
    pub fn refresh(&mut self) -> Vec<Ask> {
        if self.target.is_none() {
            return Vec::new();
        }
        if !self.alive {
            // (its host out of reach: the read fails, the page kept as it was last read, greyed)
            return vec![self.read_memory()];
        }
        let mut asks = vec![self.list(true)];
        asks.extend(self.left.iter_mut().filter(|l| l.sending == 0).flat_map(DocsView::flush));
        if self.dirty || self.save_due.is_some() || self.sending > 0 {
            self.again = true;
            if self.save_due.is_none() && self.sending == 0 {
                asks.extend(self.flush());
            }
            return asks;
        }
        asks.push(self.read_memory());
        asks
    }

    fn read_memory(&self) -> Ask {
        self.ask(
            DocsRequest::Memory(Memory {
                op: MemoryOp::Value,
                req: None,
                trace: None,
                session: self.target_session(),
                text: None,
                seen: None,
                base_mtime: None,
                copy: None,
            }),
            Kind::ReadMemory,
        )
    }

    fn list(&self, refresh_open: bool) -> Ask {
        self.ask(
            DocsRequest::BotDocs(BotDocs {
                op: BotDocsOp::Value,
                req: None,
                trace: None,
                session: self.target_session(),
                action: BotDocsAction::List,
                path: None,
                text: None,
                review: Some(true),
                seen: None,
                revision: None,
                was: None,
                decision: None,
                copy: None,
            }),
            Kind::List {
                review: true,
                refresh_open,
            },
        )
    }

    /// What's written in the editor now (what's accepted of the page, without the changes shown in it), and what it was
    /// last given: saved a moment after. If the page has been read again since, what was typed goes into that. A line
    /// both changed is as it's written here, with the other's shown as a change to it. Whether it was taken: typed in a
    /// page the Bot's put in, taken away or moved meanwhile, it's held till that's decided; in one whose host has just
    /// gone, it's saved once it's back.
    pub fn typed(&mut self, given: &str, text: &str, now: Instant) -> bool {
        if self.target.is_none() || given == text {
            return given == text;
        }
        if self.whole().is_some() {
            let (on, wrote) = self.owed.take().unwrap_or_else(|| {
                self.toasts.push(say("bot_memory.held", &[]));
                (given.to_owned(), given.to_owned())
            });
            self.owed = Some((on, page::merge_over(given, text, &wrote)));
            return true;
        }
        let gone = self.doc.is_none() && self.base.is_some();
        if !self.editable || !(self.sensitive || self.saving() || gone) {
            return false;
        }
        let kept = self.tracked.kept.clone();
        let seen = page::merge_over(given, text, &kept);
        // (a page whose changes aren't kept there can't have one shown in it)
        let shown = self.doc_base.as_ref().filter(|_| self.doc.is_some()).is_none_or(|b| b.seen.is_some());
        let theirs = page::merge_over(given, &kept, text);
        if seen == kept && theirs == kept {
            return true;
        }
        set_kept(&mut self.tracked, &seen);
        if shown && theirs != seen && !kept.is_empty() {
            let all = page::merge_over(&seen, &self.tracked.written(), &theirs);
            self.tracked = Tracked::new(&seen, &all);
        }
        self.reload |= seen != text;
        self.save_soon(now);
        true
    }

    fn save_soon(&mut self, now: Instant) {
        let due = Some(now + Duration::from_millis(SAVE_MS));
        if self.doc.is_some() {
            self.doc_dirty = true;
            self.doc_save_due = due;
        } else {
            self.dirty = true;
            self.save_due = due;
        }
    }

    /// Its page's being saved: written in as ever, what's written meanwhile saved after.
    pub fn saving(&self) -> bool {
        self.doc_sending && self.editable && !self.deciding
    }

    /// When the next save is due (the frontend's timer), if one is: not while one's under way, whose reply says.
    pub fn due(&self) -> Option<Instant> {
        let doc = self.doc_save_due.filter(|_| !self.doc_sending);
        self.save_due.into_iter().chain(doc).chain(self.left.iter().filter_map(DocsView::due)).min()
    }

    /// A save that's due, sent.
    pub fn tick(&mut self, now: Instant) -> Vec<Ask> {
        let mut asks = Vec::new();
        if self.save_due.is_some_and(|at| at <= now) {
            asks.extend(self.flush());
        }
        if !self.doc_sending && self.doc_save_due.is_some_and(|at| at <= now) {
            asks.extend(self.flush_doc(None));
        }
        for left in &mut self.left {
            asks.extend(left.tick(now));
            self.toasts.append(&mut left.toasts);
        }
        self.wait(now);
        self.done_with();
        asks
    }

    /// What's written, accepted and rejected, saved now (if anything is, and its host is there; one save at a time).
    pub fn flush(&mut self) -> Vec<Ask> {
        if self.doc.is_some() {
            return self.flush_doc(None);
        }
        self.save_due = None;
        if !self.dirty || self.target.is_none() || self.sending > 0 {
            return Vec::new();
        }
        let Some(base) = self.base.clone() else {
            return Vec::new();
        };
        if !self.alive {
            self.toast(say("bot_memory.not_saved", &[]));
            return Vec::new();
        }
        self.dirty = false;
        let (ours, seen) = (self.tracked.written(), self.tracked.kept.clone());
        vec![self.send(base, ours, seen, TRIES)]
    }

    fn send(&mut self, base: Base, ours: String, seen: String, tries: u32) -> Ask {
        let mut text = ours.clone();
        if let Some(theirs) = &base.theirs {
            // (what was sent before: saved, though its reply never came)
            let sent = self.sent.iter().rev().find(|(sent, _)| sent == theirs);
            let on = sent.map_or(&base.text, |(_, ours)| ours);
            let both = page::merge(on, &ours, theirs);
            let clash = both.is_none();
            text = both.unwrap_or_else(|| page::merge_over(on, theirs, &ours));
            if clash {
                self.toast(say("bot_memory.conflict", &[]));
            }
        }
        self.sent.push((text.clone(), ours.clone()));
        self.sending += 1;
        let request = DocsRequest::Memory(Memory {
            op: MemoryOp::Value,
            req: None,
            trace: None,
            session: self.target_session(),
            text: Some(text),
            seen: Some(seen.clone()),
            base_mtime: Some(base.mtime.clone()),
            copy: None,
        });
        self.ask(
            request,
            Kind::SaveMemory {
                base,
                ours,
                seen,
                tries,
            },
        )
    }

    /// The editor greyed and not to be written in (its host gone), or not, and the line saying so.
    fn reached(&mut self, ok: bool, why: Option<String>) {
        if self.doc.is_some() {
            return;
        }
        self.failed = !ok;
        let gone = !self.alive || why.is_none();
        let said = if gone {
            say("bot_memory.cant_connect", &[])
        } else {
            say("bot_memory.couldnt_load", &[])
        };
        if !ok && self.base.is_none() {
            self.offline = None;
            self.status = Some(Status {
                title: said.trim_end_matches('.').to_owned(),
                text: if gone {
                    say("bot_memory.shown_when_back", &[])
                } else {
                    why.unwrap_or_default()
                },
            });
            return;
        }
        self.offline = (!ok).then(|| {
            (
                say("bot_memory.last_saved", &[("said", said.into())]),
                why.filter(|_| !gone),
            )
        });
        self.sensitive = ok;
    }

    /// A reply to an ask (Err: its host not reached, or gone before it answered: the transport's words).
    pub fn took(&mut self, token: Token, reply: Result<DocsReply, String>, now: Instant) -> Vec<Ask> {
        let copy_of = match &reply {
            Ok(DocsReply::Memory(r)) => Some(r.copy_of.clone()),
            Ok(DocsReply::BotDocs(r)) => Some(r.copy_of.clone()),
            _ => None,
        }
        .filter(|_| token.round == self.round);
        let asks = self.answered(token, reply, now);
        if let Some(copy_of) = copy_of {
            if copy_of.is_none() && self.copy_of.is_some() {
                self.offline = None;
            }
            self.copy_of = copy_of;
        }
        self.read_only();
        self.follow_move();
        self.wait(now);
        asks
    }

    /// Whether what's shown is a copy of the Shared docs, the host that keeps them out of reach.
    pub fn is_copy(&self) -> bool {
        self.copy_of.is_some()
    }

    /// A copy: not to be written in, and the line saying so.
    fn read_only(&mut self) {
        let Some(host) = &self.copy_of else { return };
        self.offline = Some((say("bot_memory.shared_copy", &[("host", host.as_str().into())]), None));
        (self.sensitive, self.editable) = (false, false);
    }

    /// The page the Bot moved to be the one shown, if it did.
    fn moved_from(&self) -> Option<String> {
        self.whole().filter(|w| *w == Whole::Moved)?;
        let from = self.doc_base.as_ref()?.from.as_ref()?.as_deref()?;
        Some(from.strip_suffix(".md").unwrap_or(from).replace('/', ":"))
    }

    /// What was written in a page before the Bot moved it to the one shown: that one's, put in once the move's decided.
    fn follow_move(&mut self) {
        let Some(from) = self.moved_from().filter(|_| self.owed.is_none()) else { return };
        let held = |l: &DocsView| l.owed.is_some() && l.target == self.target && l.doc.as_ref() == Some(&from);
        if let Some(n) = self.left.iter().position(held) {
            self.owed = self.left.remove(n).owed;
        }
    }

    fn answered(&mut self, token: Token, reply: Result<DocsReply, String>, now: Instant) -> Vec<Ask> {
        // (a page left behind's own save, or its page read to be merged; a list of pages or the memory read is whoever's)
        if token.view != self.view && !matches!(token.kind, Kind::List { .. } | Kind::ReadMemory) {
            let Some(n) = self.left.iter().position(|l| l.view == token.view) else { return Vec::new() };
            let left = &mut self.left[n];
            let asks = left.took(token, reply, now);
            let more = std::mem::take(&mut left.left);
            for toast in std::mem::take(&mut left.toasts) {
                self.toasts.push(toast);
            }
            self.left.extend(more);
            self.done_with();
            return asks;
        }
        // (a page come back to is saved under the view it was left in, whichever notebook's been shown since)
        let mine = match token.kind {
            Kind::List { .. } | Kind::ReadMemory => token.round == self.round,
            _ => token.view == self.view,
        };
        match token.kind {
            Kind::ReadMemory => {
                if !mine {
                    return Vec::new();
                }
                match reply {
                    Err(_) => {
                        self.reached(false, None);
                        Vec::new()
                    }
                    Ok(DocsReply::Error(err)) => {
                        let why =
                            said_error(&err).unwrap_or_else(|| say("bot_memory.no_reason", &[]));
                        self.reached(false, Some(why));
                        Vec::new()
                    }
                    Ok(DocsReply::Memory(r)) => {
                        if self.dirty || self.save_due.is_some() || self.sending > 0 {
                            self.again = true;
                        } else {
                            self.take_memory(&r);
                        }
                        Vec::new()
                    }
                    Ok(DocsReply::BotDocs(_)) => Vec::new(),
                }
            }
            Kind::SaveMemory {
                base,
                ours,
                seen,
                tries,
            } => {
                if !mine {
                    return Vec::new();
                }
                self.sending = self.sending.saturating_sub(1);
                match reply {
                    Ok(DocsReply::Error(err)) => {
                        if let Some(text) = err.text.clone()
                            && tries > 1
                        {
                            let mtime = err
                                .mtime
                                .as_ref()
                                .and_then(Option::as_ref)
                                .cloned();
                            let again = Base {
                                text: base.text,
                                seen: base.seen,
                                mtime,
                                theirs: Some(text),
                            };
                            return vec![self.send(again, ours, seen, tries - 1)];
                        }
                        let why =
                            said_error(&err).unwrap_or_else(|| say("bot_memory.no_reason", &[]));
                        self.toast(say("bot_memory.couldnt_save", &[("why", why.into())]));
                        self.dirty = true;
                        Vec::new()
                    }
                    Err(why) => {
                        let why = if why.is_empty() {
                            say("bot_memory.no_reason", &[])
                        } else {
                            why
                        };
                        self.toast(say("bot_memory.couldnt_save", &[("why", why.into())]));
                        self.dirty = true;
                        Vec::new()
                    }
                    Ok(DocsReply::Memory(r)) => {
                        self.sent.clear();
                        self.said = None;
                        let text = r.text.clone().unwrap_or_default();
                        let mtime = r
                            .mtime
                            .as_ref()
                            .and_then(Option::as_ref)
                            .cloned();
                        let on = Base {
                            theirs: (text != ours).then(|| text.clone()),
                            text: ours,
                            seen: r
                                .seen
                                .as_ref()
                                .and_then(Option::as_deref)
                                .unwrap_or(&seen)
                                .to_owned(),
                            mtime,
                        };
                        if self.dirty || self.save_due.is_some() {
                            self.base = Some(on);
                            return if self.save_due.is_none() {
                                self.flush()
                            } else {
                                Vec::new()
                            };
                        }
                        self.take_memory(&r);
                        if std::mem::take(&mut self.again) {
                            return vec![self.read_memory()];
                        }
                        Vec::new()
                    }
                    Ok(DocsReply::BotDocs(_)) => Vec::new(),
                }
            }
            Kind::List {
                review,
                refresh_open,
            } => {
                if !mine {
                    return Vec::new();
                }
                let Ok(DocsReply::BotDocs(r)) = reply else {
                    if review {
                        return vec![self.ask(
                            DocsRequest::BotDocs(BotDocs {
                                op: BotDocsOp::Value,
                                req: None,
                                trace: None,
                                session: self.target_session(),
                                action: BotDocsAction::List,
                                path: None,
                                text: None,
                                review: None,
                                seen: None,
                                revision: None,
                                was: None,
                                decision: None,
                                copy: None,
                            }),
                            Kind::List {
                                review: false,
                                refresh_open,
                            },
                        )];
                    }
                    return Vec::new();
                };
                self.listed_reply(&r);
                if refresh_open
                    && self.doc.is_some()
                    && self.doc_save_due.is_none()
                    && !self.doc_sending
                {
                    let page = self.doc.clone().unwrap();
                    return vec![self.load_doc(&page)];
                }
                Vec::new()
            }
            Kind::ReadDoc {
                page,
                doc_round,
                review,
            } => {
                if !mine || doc_round != self.doc_round {
                    return Vec::new();
                }
                // (nothing written in it yet: empty, made as it's written in)
                let reply = match reply {
                    Ok(DocsReply::Error(err)) if missing_error(&err) => {
                        Ok(DocsReply::BotDocs(BotDocsReply { session: self.target_session(), text: Some(String::new()), ..Default::default() }))
                    }
                    reply => reply,
                };
                match reply {
                    // (being saved: the save's reply has it later than this)
                    Ok(DocsReply::BotDocs(_)) if self.doc_sending => Vec::new(),
                    Ok(DocsReply::BotDocs(r)) => {
                        if (self.doc_dirty || self.owed.is_some()) && self.doc_base.is_some() && self.doc.as_deref() == Some(page.as_str()) {
                            self.doc_merge(r, now);
                        } else {
                            self.doc_read(&page, r, now);
                        }
                        Vec::new()
                    }
                    Ok(DocsReply::Error(_))
                        if review && !self.review_docs =>
                    {
                        vec![self.ask(
                            DocsRequest::BotDocs(BotDocs {
                                op: BotDocsOp::Value,
                                req: None,
                                trace: None,
                                session: self.target_session(),
                                action: BotDocsAction::Read,
                                path: Some(page::page_path(&page)),
                                text: None,
                                review: None,
                                seen: None,
                                revision: None,
                                was: None,
                                decision: None,
                                copy: None,
                            }),
                            Kind::ReadDoc {
                                page,
                                doc_round,
                                review: false,
                            },
                        )]
                    }
                    Ok(DocsReply::Error(err)) => {
                        let why =
                            said_error(&err).unwrap_or_else(|| say("bot_memory.no_reason", &[]));
                        self.toast(say("bot_memory.couldnt_load_doc", &[("why", why.into())]));
                        Vec::new()
                    }
                    Ok(DocsReply::Memory(_)) => Vec::new(),
                    Err(why) => {
                        self.toast(say("bot_memory.couldnt_load_doc", &[("why", why.into())]));
                        Vec::new()
                    }
                }
            }
            Kind::WriteDoc { page, doc_round } => {
                let mut asks = Vec::new();
                match reply {
                    Ok(DocsReply::BotDocs(r)) => {
                        if mine && doc_round == self.doc_round && self.doc_sending {
                            self.doc_sending = false;
                            self.sensitive = true;
                            self.said = None;
                            let sent = self.doc_sent.last().filter(|_| !self.deciding).cloned();
                            let as_sent = sent.as_ref().is_some_and(|(text, _)| r.text.as_ref() == Some(text));
                            let from = self.moved_from().filter(|_| r.text.as_deref().unwrap_or("").is_empty() && r.change.flatten().is_none());
                            if let Some(from) = from
                                && let Some((on, wrote)) = self.owed.take()
                            {
                                // (the move rejected: what was written goes in the page as it was, where it was)
                                let target = self.target.clone().expect("a notebook shown");
                                self.left.push(DocsView::unread(
                                    Unsaved {
                                        host: target.host,
                                        session: target.session,
                                        page: Some(from),
                                        text: wrote.clone(),
                                        seen: wrote,
                                        base_text: on.clone(),
                                        base_seen: on,
                                        ..Default::default()
                                    },
                                    now,
                                ));
                                self.doc_dirty = false;
                                self.doc_read(&page, r, now);
                            } else if self.owed.is_some() || self.doc_save_due.is_some() && !as_sent {
                                // (its host put that with somebody else's: what's written since is on what was sent)
                                if let (Some((text, seen)), Some(base)) = (sent, &mut self.doc_base) {
                                    (base.text, base.seen) = (Some(text), Some(seen));
                                    self.doc_sent.clear();
                                }
                                self.doc_merge(r, now);
                            } else if self.doc_save_due.is_some() {
                                // (written in since: saved over this one)
                                self.doc_sent.clear();
                                self.doc_base = Some(r);
                            } else {
                                self.doc_dirty = false;
                                self.doc_read(&page, r, now);
                            }
                        }
                        if mine {
                            asks.push(self.list(false));
                        }
                    }
                    other => {
                        let why = match &other {
                            Ok(DocsReply::Error(err)) => {
                                said_error(err).unwrap_or_else(|| say("bot_memory.no_reason", &[]))
                            }
                            Err(why) => why.clone(),
                            _ => say("bot_memory.no_reason", &[]),
                        };
                        // (somebody else's written it since: read, and put together with what's here)
                        let changed = why == say("host_errors.doc_changed", &[]);
                        if mine && doc_round == self.doc_round && self.doc_sending {
                            self.doc_sending = false;
                            self.sensitive = true;
                            if changed {
                                asks.push(self.load_doc(&page));
                            }
                        }
                        if !changed || self.deciding {
                            self.toast(say("bot_memory.couldnt_save", &[("why", why.into())]));
                        }
                    }
                }
                asks
            }
        }
    }

    /// The memory as its host has it (a read's, or a save's reply), shown unless it is already.
    fn take_memory(&mut self, r: &MemoryReply) {
        self.reached(true, None);
        self.status = None;
        let text = r.text.clone().unwrap_or_default();
        let seen = r
            .seen
            .as_ref()
            .and_then(Option::as_deref)
            .map_or_else(|| text.clone(), str::to_owned);
        self.mark_page(HOME, (seen != text).then_some("edited"));
        self.base = Some(Base {
            text: text.clone(),
            seen: seen.clone(),
            mtime: r
                .mtime
                .as_ref()
                .and_then(Option::as_ref)
                .cloned(),
            theirs: None,
        });
        if self.doc.is_some() {
            return;
        }
        if !(self.sensitive && self.tracked.kept == seen && self.tracked.written() == text)
            || self.reload
        {
            self.tracked = Tracked::new(&seen, &text);
            self.reload = true;
        }
        self.sensitive = true;
        self.editable = true;
    }

    fn mark_page(&mut self, page: &str, kind: Option<&str>) {
        match kind {
            Some(kind) => {
                self.marks.insert(page.to_owned(), kind.to_owned());
            }
            None => {
                self.marks.remove(page);
            }
        }
    }

    fn listed_reply(&mut self, r: &BotDocsReply) {
        self.listed = true;
        self.review_docs = r.changes.is_some();
        let mut marks: BTreeMap<String, String> = r
            .changes
            .iter()
            .flatten()
            .filter_map(|(path, kind)| {
                Some((path.strip_suffix(".md")?.replace('/', ":"), kind.clone()))
            })
            .collect();
        if (self.dirty || self.sending > 0 || !self.review_docs) && self.base.is_some() {
            match self.marks.get(HOME) {
                Some(kind) => {
                    marks.insert(HOME.to_owned(), kind.clone());
                }
                None => {
                    marks.remove(HOME);
                }
            }
        }
        self.entries = r
            .entries
            .iter()
            .flatten()
            .map(|e| (e.path.clone(), e.directory))
            .collect();
        let mut all = self.entries.clone();
        all.extend(
            marks
                .iter()
                .filter(|(_, k)| *k == "removed")
                .map(|(p, _)| (page::page_path(p), false)),
        );
        self.marks = marks;
        (self.pages, self.files) = page::doc_pages(&all);
    }

    /// A page shown: the memory, or another, read whole from its host (one with nothing written yet: empty, made as
    /// it's written in).
    pub fn pick(&mut self, page: &str) -> Vec<Ask> {
        if page == self.shown_page() || self.target.is_none() {
            return Vec::new();
        }
        let mut asks = self.leave();
        self.doc = (page != HOME).then(|| page.to_owned());
        self.doc_base = None;
        self.doc_round = fresh();
        self.index = 0;
        self.offline = None;
        self.sensitive = false;
        if self.come_back() {
            // (and what's been written of it since)
            if self.doc.is_some() && !self.doc_sending {
                asks.push(self.load_doc(page));
            }
            return asks;
        }
        if self.doc.is_none() {
            if let Some(base) = self.base.clone() {
                self.reload = true;
                self.take_memory(&MemoryReply {
                    op: MemoryReplyOp::Value,
                    req: None,
                    session: self.target_session(),
                    text: Some(base.text),
                    seen: Some(Some(base.seen)),
                    mtime: Some(base.mtime.clone()),
                    path: None,
                    copy_of: self.copy_of.clone(),
                });
            }
            self.read_only();
            asks.push(self.read_memory());
            return asks;
        }
        self.read_only();
        asks.push(self.load_doc(page));
        asks
    }

    fn load_doc(&mut self, page: &str) -> Ask {
        self.doc_round = fresh();
        let review = self.review_docs || !self.listed;
        self.ask(
            DocsRequest::BotDocs(BotDocs {
                op: BotDocsOp::Value,
                req: None,
                trace: None,
                session: self.target_session(),
                action: BotDocsAction::Read,
                path: Some(page::page_path(page)),
                text: None,
                review: review.then_some(true),
                seen: None,
                revision: None,
                was: None,
                decision: None,
                copy: None,
            }),
            Kind::ReadDoc {
                page: page.to_owned(),
                doc_round: self.doc_round,
                review,
            },
        )
    }

    /// The page read while what's written in it isn't saved (the save failed, or somebody else wrote it first): the
    /// two put together and saved a moment after; where they can't be, its host's, said so, as the memory's are.
    fn doc_merge(&mut self, r: BotDocsReply, now: Instant) {
        let base = self.doc_base.clone().unwrap_or_else(|| r.clone());
        let mut was = base.text.clone().unwrap_or_default();
        let mut was_seen = base.seen.clone().unwrap_or_else(|| was.clone());
        let text = r.text.clone().unwrap_or_default();
        let seen = r.seen.clone().unwrap_or_else(|| text.clone());
        // (it has what was last sent: saved, though its reply never came)
        if self.doc_sent.iter().any(|(sent, sent_seen)| (sent, sent_seen) == (&text, &seen)) {
            (was, was_seen) = (text.clone(), seen.clone());
        }
        let (mut written, mut kept) = (self.tracked.written(), self.tracked.kept.clone());
        let owed = self.owed.take();
        if let Some((on, wrote)) = &owed {
            (was, was_seen) = (on.clone(), on.clone());
            (written, kept) = (wrote.clone(), wrote.clone());
        }
        let page = self.doc.clone().unwrap_or_default();
        (self.doc_save_due, self.doc_dirty) = (None, false);
        // (put in, taken away or moved whole: only that can be decided now, and what's written is held till it is)
        if Whole::of(change_str(r.change.flatten())).is_some() {
            if kept != was_seen {
                if owed.is_none() {
                    self.toast(say("bot_memory.held", &[]));
                }
                self.owed = Some((was_seen, kept));
            }
            return self.doc_read(&page, r, now);
        }
        // (the same lines written by both: what's written here kept, the host's shown as changes to it)
        let (ours, both) = (page::merge(&was, &written, &text), page::merge(&was_seen, &kept, &seen));
        if (ours.is_none() || both.is_none()) && owed.is_none() {
            self.toast(say("bot_memory.conflict", &[]));
        }
        let now_seen = both.unwrap_or_else(|| page::merge_over(&was_seen, &kept, &seen));
        let now_text = match ours {
            Some(text) => text,
            // (the page isn't there any more: what's written is all there is of it)
            None if text.is_empty() && seen.is_empty() => now_seen.clone(),
            None => page::merge_over(&was, &text, &written),
        };
        let saved = now_text == text && now_seen == seen;
        self.doc_read(&page, r, now);
        if !saved {
            self.tracked = Tracked::new(&now_seen, &now_text);
            self.reload = true;
            self.save_soon(now);
        }
    }

    fn doc_read(&mut self, page: &str, r: BotDocsReply, _now: Instant) {
        if Some(page) != self.doc.as_deref() {
            return;
        }
        let text = r.text.clone().unwrap_or_default();
        let seen = r.seen.clone().unwrap_or_else(|| text.clone());
        let kind = change_str(r.change.flatten());
        let before = self.doc_base.is_none();
        if before || self.tracked.kept != seen || self.tracked.written() != text {
            self.tracked = Tracked::new(&seen, &text);
            self.reload = true;
        }
        self.doc_sent.clear();
        (self.stale, self.said) = (false, None);
        self.doc_base = Some(r);
        self.sensitive = true;
        self.editable = Whole::of(kind).is_none();
        self.status = None;
        self.mark_page(page, kind);
    }

    /// What's written or decided on a doc page (not the memory) saved, against the revision it was read at.
    fn flush_doc(&mut self, decision: Option<bool>) -> Vec<Ask> {
        // (one under way: once its reply's in)
        if self.doc_sending {
            return Vec::new();
        }
        self.doc_save_due = None;
        let (Some(page), Some(base)) = (self.doc.clone(), self.doc_base.clone()) else {
            return Vec::new();
        };
        // (read first: another run's, or one with something held till what the Bot did with the whole page is decided)
        if decision.is_none() && (self.stale || self.whole().is_some() && self.owed.is_some()) {
            return vec![self.load_doc(&page)];
        }
        // (a page put in, taken away or moved whole takes nothing but that decided)
        if self.target.is_none() || decision.is_none() && self.whole().is_some() {
            return Vec::new();
        }
        let (text, seen) = (self.tracked.written(), self.tracked.kept.clone());
        let base_text = base.text.as_deref().unwrap_or("");
        // (as it was, but its host may have what was sent since: then that's undone there)
        if decision.is_none()
            && self.doc_sent.is_empty()
            && text == base_text
            && seen == base.seen.as_deref().unwrap_or(base_text)
        {
            self.doc_dirty = false;
            return Vec::new();
        }
        if decision.is_none() {
            self.doc_sent.push((text.clone(), seen.clone()));
        }
        let request = if let Some(revision) = base.revision {
            DocsRequest::BotDocs(BotDocs {
                op: BotDocsOp::Value,
                req: None,
                trace: None,
                session: self.target_session(),
                action: BotDocsAction::Review,
                path: Some(page::page_path(&page)),
                text: Some(text),
                review: None,
                seen: Some(seen),
                revision: Some(revision),
                was: None,
                decision,
                copy: None,
            })
        } else {
            DocsRequest::BotDocs(BotDocs {
                op: BotDocsOp::Value,
                req: None,
                trace: None,
                session: self.target_session(),
                action: BotDocsAction::Write,
                path: Some(page::page_path(&page)),
                text: Some(text),
                review: None,
                seen: None,
                revision: None,
                // (its host puts it with what's been written there since, or says it can't)
                was: Some(base_text.to_owned()),
                decision: None,
                copy: None,
            })
        };
        self.doc_sending = true;
        self.deciding = decision.is_some();
        self.sensitive = false;
        vec![self.ask(
            request,
            Kind::WriteDoc {
                page,
                doc_round: self.doc_round,
            },
        )]
    }

    /// The next (1) or previous (-1) change highlighted.
    pub fn step(&mut self, delta: i32) {
        let mut bar = self.bar();
        bar.step(delta);
        self.index = bar.index;
    }

    /// The change highlighted accepted or rejected (all: every one on the page), and the next highlighted.
    pub fn decide(&mut self, accept: bool, all: bool, now: Instant) -> Vec<Ask> {
        if !self.sensitive || self.barred.is_some() || self.bar().n == 0 {
            return Vec::new();
        }
        if self.whole().is_some() {
            return self.flush_doc(Some(accept));
        }
        let at = self
            .index
            .min(self.tracked.proposals.len().saturating_sub(1));
        if all {
            self.tracked.decide_all(accept);
        } else {
            self.tracked.decide(at, accept);
        }
        self.index = if at < self.tracked.proposals.len() {
            at
        } else {
            0
        };
        self.reload = true;
        let kind = self
            .doc_base
            .as_ref()
            .filter(|_| self.doc.is_some())
            .and_then(|b| change_str(b.change.flatten()));
        let shown = self.shown_page().to_owned();
        let left = !self.tracked.proposals.is_empty();
        self.mark_page(&shown, left.then(|| kind.unwrap_or("edited")));
        self.save_soon(now);
        Vec::new()
    }

    /// Its window closing, or the notebook let go: what's written saved now.
    pub fn stop(&mut self) -> Vec<Ask> {
        let mut asks = self.flush();
        asks.extend(self.left.iter_mut().flat_map(DocsView::flush));
        self.done_with();
        // (its host not there, and this one runs on: a restart that didn't go)
        self.wait(Instant::now());
        asks
    }

    /// Every page with something in it its host isn't known to have: kept as the app quits, for the next to save.
    pub fn unsaved(&self) -> Vec<Unsaved> {
        let of = |v: &DocsView| {
            let target = v.target.clone().filter(|_| !v.settled())?;
            let (mut text, mut seen) = (v.tracked.written(), v.tracked.kept.clone());
            let (mut base_text, mut base_seen, mtime, revision) = match (&v.doc, &v.doc_base, &v.base) {
                (Some(_), Some(b), _) => {
                    let text = b.text.clone().unwrap_or_default();
                    (text.clone(), b.seen.clone().unwrap_or(text), None, b.revision.clone())
                }
                (None, _, Some(b)) => (b.text.clone(), b.seen.clone(), b.mtime.clone(), None),
                _ => return None,
            };
            if let Some((on, wrote)) = &v.owed {
                (text, seen, base_text, base_seen) = (wrote.clone(), wrote.clone(), on.clone(), on.clone());
            }
            let page = v.doc.clone();
            let sent = if page.is_some() { &v.doc_sent } else { &v.sent };
            ((&text, &seen) != (&base_text, &base_seen) || !sent.is_empty()).then(|| Unsaved {
                host: target.host,
                session: target.session,
                page,
                text,
                seen,
                base_text,
                base_seen,
                mtime,
                theirs: v.base.as_ref().filter(|_| v.doc.is_none()).and_then(|b| b.theirs.clone()),
                revision,
                sent: sent.clone(),
            })
        };
        std::iter::once(self).chain(&self.left).filter_map(of).collect()
    }

    /// Pages an app before had unsaved, saved in the background as if left behind here.
    pub fn resume(&mut self, pages: Vec<Unsaved>, now: Instant) {
        // (a moment for its host to be reached)
        self.left.extend(pages.into_iter().map(|p| DocsView::unread(p, now + Duration::from_secs(3))));
    }

    /// A page left behind with something unsaved in it, to be put with whatever its host has by due.
    fn unread(p: Unsaved, due: Instant) -> Self {
        let mut v = DocsView {
            view: fresh(),
            round: fresh(),
            doc_round: fresh(),
            target: Some(DocsTarget { host: p.host, session: p.session.clone() }),
            alive: true,
            sensitive: true,
            editable: true,
            tracked: Tracked::new(&p.seen, &p.text),
            ..Default::default()
        };
        if p.page.is_some() {
            (v.doc, v.doc_dirty, v.doc_save_due, v.stale) = (p.page, true, Some(due), true);
            v.doc_sent = p.sent;
            v.doc_base = Some(BotDocsReply {
                session: p.session,
                text: Some(p.base_text),
                seen: Some(p.base_seen),
                revision: p.revision,
                ..Default::default()
            });
        } else {
            (v.dirty, v.save_due, v.sent) = (true, Some(due), p.sent);
            v.base = Some(Base { text: p.base_text, seen: p.base_seen, mtime: p.mtime, theirs: p.theirs });
        }
        v
    }
}

/// A page with something written or decided in it that its host didn't have yet, and what it had.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Unsaved {
    host: String,
    session: String,
    /// None: the memory.
    page: Option<String>,
    pub(crate) text: String,
    seen: String,
    base_text: String,
    base_seen: String,
    mtime: Option<serde_json::Number>,
    /// The memory as the agent made it since, if its host said so (Base::theirs).
    #[serde(default)]
    theirs: Option<String>,
    revision: Option<String>,
    /// What was sent of it without a word back (a page's: doc_sent, the memory's: sent): its host may have that.
    #[serde(default)]
    sent: Vec<(String, String)>,
}

/// Whether an error reply to a plain bot_docs read says the file isn't there.
fn missing_error(err: &WireError) -> bool {
    let low = err.error.to_lowercase();
    low.contains("no such file") || low.contains("not found")
}

/// tracked's kept made new (what's written in the editor).
pub fn set_kept(tracked: &mut Tracked, new: &str) {
    tracked.rewrite(new);
}

#[cfg(test)]
mod tests {
    use super::*;
    use baude_wire::types::{BotDocsReplyOp, ErrorOp};

    /// Written in an editor that shows the page as it is.
    fn write(view: &mut DocsView, text: &str, now: Instant) {
        let given = view.tracked().kept.clone();
        view.typed(&given, text, now);
    }

    fn target() -> Option<DocsTarget> {
        Some(DocsTarget {
            host: "h".into(),
            session: "s".into(),
        })
    }

    #[test]
    fn reads_edits_and_saves() {
        let now = Instant::now();
        let mut view = DocsView::new();
        let asks = view.show(target());
        assert_eq!(asks.len(), 2);
        let read = asks[0].token.clone();
        view.took(
            read,
            Ok(DocsReply::Memory(MemoryReply {
                op: MemoryReplyOp::Value,
                req: None,
                session: "s".into(),
                text: Some("a\nb\nc\n".into()),
                seen: Some(Some("a\nb\n".into())),
                mtime: None,
                path: None,
                copy_of: None,
            })),
            now,
        );
        assert!(view.take_reload());
        assert_eq!(view.bar().n, 1);
        write(&mut view, "A\nb\n", now);
        assert!(view.tick(now).is_empty());
        let later = now + Duration::from_millis(SAVE_MS + 1);
        let save = view.tick(later);
        assert_eq!(save.len(), 1);
        let DocsRequest::Memory(ref req) = save[0].request else {
            panic!("expected Memory request");
        };
        assert_eq!(req.text.as_deref(), Some("A\nb\nc\n"));
        assert_eq!(req.seen.as_deref(), Some("A\nb\n"));
        // (refused: the agent wrote since; merged and sent again)
        let again = view.took(
            save[0].token.clone(),
            Ok(DocsReply::Error(Box::new(WireError {
                op: ErrorOp::Value,
                req: None,
                error: "changed".into(),
                code: None,
                detail: None,
                denied: None,
                plain: None,
                gone: None,
                missing: None,
                draft: None,
                session: None,
                text: Some("a\nb\nc\nd\n".into()),
                seen: None,
                mtime: Some(json_number(2.0)),
                path: None,
                ask: None,
            }))),
            later,
        );
        let DocsRequest::Memory(ref req) = again[0].request else {
            panic!("expected Memory request");
        };
        assert_eq!(req.text.as_deref(), Some("A\nb\nc\nd\n"));
    }

    #[test]
    fn a_copy_of_the_shared_docs_is_only_read_till_their_host_answers() {
        let now = Instant::now();
        let mut view = DocsView::new();
        let asks = view.show(Some(DocsTarget { host: "h".into(), session: SHARED.into() }));
        assert!(matches!(&asks[0].request, DocsRequest::Memory(m) if m.copy == Some(true)));
        assert!(matches!(&asks[1].request, DocsRequest::BotDocs(d) if d.copy == Some(true)));
        let home = |copy_of: Option<&str>| Ok(DocsReply::Memory(MemoryReply {
            text: Some("Plans".into()), copy_of: copy_of.map(str::to_owned), ..Default::default()
        }));
        view.took(asks[0].token.clone(), home(Some("Attic")), now);
        assert!(view.is_copy() && view.offline.as_ref().unwrap().0.contains("Attic"));
        assert_eq!(view.tracked().written(), "Plans");
        assert!(!view.typed("Plans", "Plans!", now) && view.due().is_none());
        // (a page the copy hasn't got isn't one to begin)
        let read = view.pick("Gone").pop().unwrap().token;
        assert!(view.offline.is_some());
        let none = WireError { error: "Gone.md: not found".into(), ..Default::default() };
        view.took(read, Ok(DocsReply::Error(Box::new(none))), now);
        assert!(!view.typed("", "mine", now) && view.due().is_none());
        let read = view.pick(HOME).pop().unwrap().token;
        assert!(!view.sensitive && view.offline.is_some());
        view.took(read, home(None), now);
        assert!(!view.is_copy() && view.offline.is_none() && view.typed("Plans", "Plans!", now));
    }

    #[test]
    fn the_host_that_keeps_the_shared_docs_comes_before_one_with_a_copy() {
        use SharedAt::{Copy, Kept, Nothing, Unknown};
        let hosts: Vec<String> = ["mine", "b", "c"].map(str::to_owned).to_vec();
        let keeper = |has: [SharedAt; 3], shown: Option<&str>| {
            shared_keeper(&hosts, &has, shown.map(str::to_owned).as_ref()).unwrap().clone()
        };
        assert_eq!(keeper([Copy, Nothing, Kept], Some("mine")), "c");
        assert_eq!(keeper([Nothing, Copy, Copy], Some("gone")), "b");
        assert_eq!(keeper([Nothing; 3], None), "mine");
        // (the one shown gone, and no copy of it: its last read stays, no empty notebook in its place)
        assert_eq!(keeper([Nothing, Unknown, Nothing], Some("gone")), "gone");
        // (there, but slow to answer)
        assert_eq!(keeper([Copy, Unknown, Nothing], Some("b")), "b");
    }

    #[test]
    fn unreachable_first_read() {
        let mut view = DocsView::new();
        let asks = view.show(target());
        view.took(asks[0].token.clone(), Err("closed".into()), Instant::now());
        assert!(view.status.is_some());
        assert!(!view.sensitive);
    }

    fn doc(text: &str, revision: &str) -> Result<DocsReply, String> {
        Ok(DocsReply::BotDocs(BotDocsReply {
            op: BotDocsReplyOp::Value,
            req: None,
            session: "s".into(),
            entries: None,
            path: None,
            text: Some(text.into()),
            changes: None,
            seen: Some(text.into()),
            revision: Some(revision.into()),
            change: None,
            from: None,
            copy_of: None,
        }))
    }

    /// A page of docs is written in while it's saved, and what's read of it meanwhile doesn't take the place of that.
    #[test]
    fn a_page_is_written_in_while_its_saved() {
        let now = Instant::now();
        let mut view = DocsView::new();
        view.show(target());
        let read = view.pick("Notes").pop().unwrap().token;
        assert!(!view.saving());
        view.took(read, doc("a\n", "1"), now);
        write(&mut view, "a\nb\n", now);
        let later = now + Duration::from_secs(5);
        let save = view.tick(later).pop().unwrap().token;
        assert!(view.saving() && !view.sensitive, "written in, and held");
        view.took(save, doc("a\nb\n", "2"), later);
        assert!(!view.saving() && view.sensitive);
        assert_eq!(view.tracked().kept, "a\nb\n");

        // (what's read once it's written in, somebody else's line put in meanwhile: both)
        write(&mut view, "a\nb\nc\n", later);
        let read = view.load_doc("Notes").token;
        view.took(read, doc("first\na\nb\n", "3"), later);
        assert_eq!(view.tracked().kept, "first\na\nb\nc\n");
        assert!(view.take_reload());

        // (a save that fails leaves it to be merged by the next read, not lost to it)
        let later = later + Duration::from_secs(5);
        let save = view.tick(later).pop().unwrap().token;
        view.took(save, Err("gone".into()), later);
        let read = view.load_doc("Notes").token;
        view.took(read, doc("first\na\nb\n", "3"), later);
        assert_eq!(view.tracked().kept, "first\na\nb\nc\n");
        // (and one refused, the page written since, is saved again on what it was made)
        let later = later + Duration::from_secs(5);
        assert_eq!(view.tick(later).len(), 1);
    }

    fn memory(text: &str, seen: &str, mtime: u32) -> Result<DocsReply, String> {
        Ok(DocsReply::Memory(MemoryReply {
            op: MemoryReplyOp::Value,
            req: None,
            session: "s".into(),
            text: Some(text.into()),
            seen: Some(Some(seen.into())),
            mtime: Some(Some(mtime.into())),
            path: None,
            copy_of: None,
        }))
    }

    /// What a save sends: a page's text and what's accepted of it.
    fn sent(ask: &Ask) -> (String, String) {
        match &ask.request {
            DocsRequest::Memory(m) => (m.text.clone().unwrap(), m.seen.clone().unwrap()),
            DocsRequest::BotDocs(d) => (d.text.clone().unwrap(), d.seen.clone().unwrap()),
        }
    }

    fn a_save(asks: Vec<Ask>) -> Ask {
        let mut saves: Vec<Ask> = asks
            .into_iter()
            .filter(|a| matches!(a.token.kind, Kind::SaveMemory { .. } | Kind::WriteDoc { .. }))
            .collect();
        assert_eq!(saves.len(), 1);
        saves.pop().unwrap()
    }

    /// A view with its page (Home, or another) shown, and written in: "first" being saved, " second" written since.
    fn written_while_saved(page: &str, now: Instant) -> (DocsView, Ask) {
        let mut view = DocsView::new();
        view.set_alive(true);
        let read = view.show(target()).remove(0).token;
        view.took(read, memory("a\n", "a\n", 1), now);
        if page != HOME {
            let read = view.pick(page).pop().unwrap().token;
            view.took(read, doc("a\n", "1"), now);
        }
        write(&mut view, "a first\n", now);
        let save = a_save(view.tick(now + Duration::from_secs(5)));
        assert_eq!(sent(&save).0, "a first\n");
        write(&mut view, "a first second\n", now);
        (view, save)
    }

    fn saved(page: &str, text: &str, seen: &str, n: u32) -> Result<DocsReply, String> {
        if page == HOME {
            return memory(text, seen, n);
        }
        let Ok(DocsReply::BotDocs(mut r)) = doc(text, &n.to_string()) else { unreachable!() };
        r.seen = Some(seen.into());
        Ok(DocsReply::BotDocs(r))
    }

    /// A page left while a save of it's under way, written in since that was sent: that's saved too, whatever's shown
    /// by then, and shown as it was if the page is come back to first.
    #[test]
    fn whats_written_during_a_save_is_saved_after_the_page_is_left() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        let other = || Some(DocsTarget { host: "h2".into(), session: "t".into() });
        for page in [HOME, "Notes"] {
            let elsewhere = if page == HOME { "Notes" } else { HOME };
            for leave in ["page", "notebook"] {
                let (mut view, save) = written_while_saved(page, now);
                let asks = if leave == "page" { view.pick(elsewhere) } else { view.show(other()) };
                assert!(!asks.iter().any(|a| matches!(a.token.kind, Kind::SaveMemory { .. } | Kind::WriteDoc { .. })));
                let mut next = view.took(save.token.clone(), saved(page, "a first\n", "a first\n", 2), later);
                next.extend(view.tick(later));
                let next = a_save(next);
                assert_eq!(next.host, "h", "to the host it's of");
                assert_eq!(sent(&next), ("a first second\n".into(), "a first second\n".into()), "{page} {leave}");
                view.took(next.token, saved(page, "a first second\n", "a first second\n", 3), later);
                assert!(view.left.is_empty() && view.due().is_none(), "done with");

                // (come back to before that: as it was left, and saved from there)
                let (mut view, save) = written_while_saved(page, now);
                if leave == "page" {
                    view.pick(elsewhere);
                    view.pick(page);
                } else {
                    view.show(other());
                    view.show(target());
                    if page != HOME {
                        view.pick(page);
                    }
                }
                assert_eq!(view.tracked().kept, "a first second\n", "{page} {leave}");
                assert!(view.left.is_empty());
                write(&mut view, "a first second third\n", later);
                let mut next = view.took(save.token, saved(page, "a first\n", "a first\n", 2), later);
                next.extend(view.tick(later + Duration::from_secs(5)));
                assert_eq!(sent(&a_save(next)).0, "a first second third\n");
            }
        }
    }

    /// A page left whose save isn't taken: kept, tried again, said once; written since by somebody else: merged.
    #[test]
    fn a_page_left_is_tried_till_its_saved() {
        let now = Instant::now();
        for page in [HOME, "Notes"] {
            let (mut view, save) = written_while_saved(page, now);
            view.pick(if page == HOME { "Notes" } else { HOME });
            let mut at = now;
            let mut token = save.token;
            for _ in 0..3 {
                view.took(token, Err("gone".into()), at);
                at = view.due().expect("tried again");
                token = a_save(view.tick(at)).token;
            }
            assert_eq!(view.take_toasts().len(), 1, "{page}");
            // (its host's back, and has another's line before it)
            if page == HOME {
                let refused = DocsReply::Error(Box::new(WireError {
                    text: Some("theirs\na\n".into()),
                    mtime: Some(Some(9.into())),
                    ..said("changed")
                }));
                let next = a_save(view.took(token, Ok(refused), at));
                assert_eq!(sent(&next).0, "theirs\na first second\n");
            } else {
                let refused = DocsReply::Error(Box::new(said(&say("host_errors.doc_changed", &[]))));
                let read = view.took(token, Ok(refused), at).pop().unwrap().token;
                view.took(read, doc("theirs\na\n", "9"), at);
                let next = a_save(view.tick(at + Duration::from_secs(5)));
                assert_eq!(sent(&next).0, "theirs\na first second\n");
            }
        }
    }

    /// Stopped with its host out of reach, and the app still there (a restart that didn't go): saved once it's back.
    #[test]
    fn a_page_stopped_with_its_host_gone_is_tried_again() {
        let (mut view, save) = written_while_saved(HOME, Instant::now());
        view.took(save.token, Err("gone".into()), Instant::now());
        view.set_alive(false);
        assert!(view.stop().is_empty());
        let due = view.due().expect("tried again");
        view.set_alive(true);
        assert_eq!(sent(&a_save(view.tick(due))).0, "a first second\n");
    }

    fn whole(text: &str, seen: &str, change: BotDocsReplyChange) -> Result<DocsReply, String> {
        let Ok(DocsReply::BotDocs(mut r)) = doc(text, "7") else { unreachable!() };
        (r.seen, r.change) = (Some(seen.into()), Some(Some(change)));
        Ok(DocsReply::BotDocs(r))
    }

    /// A page the Bot takes away (puts in, moves) whole while it's written in: only that's decided, nothing's saved
    /// over it or tried again and again, and what was written goes in once it is, whichever way.
    #[test]
    fn whats_written_in_a_page_taken_away_is_held() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        for accept in [true, false] {
            let (mut view, save) = written_while_saved("Notes", now);
            let refused = DocsReply::Error(Box::new(said(&say("host_errors.doc_changed", &[]))));
            let read = view.took(save.token, Ok(refused), now).pop().unwrap().token;
            view.took(read, whole("", "a\n", BotDocsReplyChange::Removed), now);
            assert_eq!(view.take_toasts(), [say("bot_memory.held", &[])]);
            // (looked at again now and then, never saved over)
            let again = view.tick(later);
            assert!(!view.editable && again.iter().all(|a| matches!(a.token.kind, Kind::ReadDoc { .. })));
            let decision = a_save(view.decide(accept, true, later));
            let after = if accept { "" } else { "a\n" };
            view.took(decision.token, doc(after, "8"), later);
            assert_eq!(view.tracked().kept, "a first second\n", "{accept}");
            assert_eq!(view.tracked().written(), "a first second\n");
            assert_eq!(sent(&a_save(view.tick(later + Duration::from_secs(5)))).0, "a first second\n");
        }
    }

    /// A save the host took whose reply never came: what's written on from it isn't taken for a conflict with it.
    #[test]
    fn a_save_whose_reply_was_lost_is_the_persons_own() {
        let now = Instant::now();
        for page in [HOME, "Notes"] {
            let (mut view, save) = written_while_saved(page, now);
            view.took(save.token, Err("gone".into()), now);
            view.take_toasts();
            // (tried again on what it had before: refused, as it has the first)
            write(&mut view, "a first second third\n", now);
            let again = a_save(view.tick(now + Duration::from_secs(5)));
            let next = if page == HOME {
                let refused = DocsReply::Error(Box::new(WireError {
                    text: Some("a first\n".into()),
                    mtime: Some(Some(2.into())),
                    ..said("changed")
                }));
                a_save(view.took(again.token, Ok(refused), now))
            } else {
                let refused = DocsReply::Error(Box::new(said(&say("host_errors.doc_changed", &[]))));
                let read = view.took(again.token, Ok(refused), now).pop().unwrap().token;
                view.took(read, doc("a first\n", "2"), now);
                a_save(view.tick(now + Duration::from_secs(5)))
            };
            assert_eq!(sent(&next), ("a first second third\n".into(), "a first second third\n".into()), "{page}");
            assert!(view.take_toasts().is_empty() && view.tracked().proposals.is_empty());
        }
    }

    /// Written during a save, then undone before the page is left: nothing's left behind once that save's in.
    #[test]
    fn a_page_left_with_nothing_more_to_save_is_let_go_of() {
        let now = Instant::now();
        let (mut view, save) = written_while_saved("Notes", now);
        write(&mut view, "a first\n", now);
        view.pick(HOME);
        view.took(save.token, saved("Notes", "a first\n", "a first\n", 2), now);
        assert!(view.tick(now + Duration::from_secs(5)).is_empty());
        assert!(view.left.is_empty());
    }

    /// The app quit with pages unsaved: the next has them, and saves them on whatever their host has by then.
    #[test]
    fn pages_unsaved_are_saved_by_the_next_run() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        for page in [HOME, "Notes"] {
            let (mut view, _) = written_while_saved(page, now);
            view.stop();
            let kept = serde_json::to_string(&view.unsaved()).unwrap();
            let mut next = DocsView::new();
            next.resume(serde_json::from_str(&kept).unwrap(), now);
            assert_eq!(next.unsaved(), view.unsaved());
            let mut asks = next.tick(later);
            assert_eq!(asks[0].host, "h");
            // (its host has the save that was under way as the app quit: not a conflict with it)
            let save = if page == HOME {
                let save = a_save(asks);
                assert_eq!(sent(&save).0, "a first second\n");
                let refused = DocsReply::Error(Box::new(WireError {
                    text: Some("a first\n".into()),
                    mtime: Some(Some(2.into())),
                    ..said("changed")
                }));
                a_save(next.took(save.token, Ok(refused), later))
            } else {
                // (read first: what it has now's not known)
                next.took(asks.remove(0).token, doc("a first\n", "2"), later);
                a_save(next.tick(later + Duration::from_secs(5)))
            };
            assert_eq!(sent(&save), ("a first second\n".into(), "a first second\n".into()));
            assert!(next.take_toasts().is_empty());
            next.took(save.token, saved(page, "a first second\n", "a first second\n", 3), later);
            assert!(next.unsaved().is_empty() && next.due().is_none());
            // (or shown, unsaved as it is)
            let mut next = DocsView::new();
            next.resume(serde_json::from_str(&kept).unwrap(), now);
            next.show(target());
            if page != HOME {
                next.pick(page);
            }
            assert_eq!(next.tracked().kept, "a first second\n");
        }
        assert!(DocsView::new().unsaved().is_empty());
    }

    fn changed() -> Result<DocsReply, String> {
        Ok(DocsReply::Error(Box::new(said(&say("host_errors.doc_changed", &[])))))
    }

    fn page_shown(reply: Result<DocsReply, String>, now: Instant) -> DocsView {
        let mut view = DocsView::new();
        let read = view.show(target()).remove(0).token;
        view.took(read, memory("a\n", "a\n", 1), now);
        let read = view.pick("Notes").pop().unwrap().token;
        view.took(read, reply, now);
        view
    }

    /// Written in a line the agent's changing: the text to be saved is the same, what's accepted isn't. The save not
    /// taken, the page as its host still has it isn't that save.
    #[test]
    fn a_save_not_taken_isnt_taken_for_one_that_was() {
        let now = Instant::now();
        let mut view = page_shown(saved("Notes", "plain two\n", "plain\n", 1), now);
        write(&mut view, "plain typed\n", now);
        let save = a_save(view.tick(now + Duration::from_secs(5)));
        assert_eq!(sent(&save), ("plain two\n".into(), "plain typed\n".into()));
        view.took(save.token, Err("gone".into()), now);
        let read = view.load_doc("Notes").token;
        view.took(read, saved("Notes", "plain two\n", "plain\n", 1), now);
        assert_eq!(view.tracked().kept, "plain typed\n");
        assert_eq!(sent(&a_save(view.tick(now + Duration::from_secs(5)))).1, "plain typed\n");
    }

    /// A key typed before the page just read is drawn: it goes into that, whatever of it the Bot's still waiting to have
    /// accepted stays so, and a line both changed is there to decide.
    #[test]
    fn whats_typed_before_the_page_read_is_drawn_loses_nothing() {
        let (now, given) = (Instant::now(), "a\nb\n\nc\n");
        for (seen, text, typed, here, all) in [
            ("a\nb\n\nC\n", "a\nb\n\nC\n", "a\nb!\n\nc\n", "a\nb!\n\nC\n", "a\nb!\n\nC\n"),
            ("a\nB\n\nC\n", "a\nB\n\nC\n", "a\nb!\n\nc\n", "a\nb!\n\nC\n", "a\nB\n\nC\n"),
            ("a\nb\n\nC\n", "a\nb\n\nC\nd\n", "a\nb!\n\nc\n", "a\nb!\n\nC\n", "a\nb!\n\nC\nd\n"),
            // (the Bot's waiting where a line's put in, with and without a clash elsewhere)
            ("a\nb\n\nC\n", "a\nb\nX\n\nC\n", "a\nb\nb!\n\nc\n", "a\nb\nb!\n\nC\n", "a\nb\nX\nb!\n\nC\n"),
            ("A\nb\n\nc\n", "A\nb\nX\n\nc\n", "z\nb\nb!\n\nc\n", "z\nb\nb!\n\nc\n", "A\nb\nX\nb!\n\nc\n"),
        ] {
            let mut view = DocsView::new();
            let read = view.show(target()).remove(0).token;
            view.took(read, memory(given, given, 1), now);
            view.take_reload();
            let read = view.read_memory().token;
            view.took(read, memory(text, seen, 2), now);
            assert!(view.typed(given, typed, now));
            assert_eq!((view.tracked().kept.as_str(), view.tracked().written().as_str()), (here, all));
            assert!(view.take_reload());
            // (and again before it's drawn)
            assert!(view.typed(typed, &typed.replace("b!", "b!!"), now));
            assert_eq!(view.tracked().kept, here.replace("b!", "b!!"));
            assert_eq!(view.tracked().written(), all.replace("b!", "b!!"));
            assert!(view.take_toasts().is_empty());
            let save = a_save(view.tick(now + Duration::from_secs(5)));
            assert_eq!(sent(&save), (all.replace("b!", "b!!"), here.replace("b!", "b!!")));
        }
    }

    /// A key typed just as the page is locked: held till what the Bot did with it whole is decided, or, its host gone,
    /// saved once it's back.
    #[test]
    fn whats_typed_as_the_page_locks_isnt_lost() {
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        let mut view = page_shown(doc("a\n", "1"), now);
        let read = view.load_doc("Notes").token;
        view.took(read, whole("", "a\n", BotDocsReplyChange::Removed), now);
        assert!(view.typed("a\n", "a!\n", now) && view.typed("a!\n", "a!!\n", now));
        assert_eq!(view.take_toasts().len(), 1);
        assert_eq!(view.tracked().kept, "a\n");
        let decision = a_save(view.decide(false, true, now));
        view.took(decision.token, doc("a\n", "8"), now);
        assert_eq!(sent(&a_save(view.tick(later))).0, "a!!\n");

        let mut view = DocsView::new();
        let read = view.show(target()).remove(0).token;
        view.took(read, memory("a\n", "a\n", 1), now);
        let read = view.read_memory().token;
        view.took(read, Err("gone".into()), now);
        assert!(!view.sensitive && view.typed("a\n", "a!\n", now));
        assert_eq!(view.unsaved()[0].text, "a!\n");
        assert_eq!(sent(&a_save(view.tick(later))).0, "a!\n");
    }

    /// The memory saved with the agent's writing put in, its reply lost: saved again, the agent's is still in it.
    #[test]
    fn what_was_merged_into_a_save_outlasts_its_reply_lost() {
        let now = Instant::now();
        let later = now + Duration::from_secs(5);
        let refused = |text: &str, n: u32| {
            Ok(DocsReply::Error(Box::new(WireError {
                text: Some(text.into()),
                mtime: Some(Some(n.into())),
                ..said("changed")
            })))
        };
        for quit in [false, true] {
            let mut view = DocsView::new();
            let read = view.show(target()).remove(0).token;
            view.took(read, memory("a\nb\n", "a\nb\n", 1), now);
            write(&mut view, "mine\nb\n", now);
            let save = a_save(view.tick(later));
            let save = a_save(view.took(save.token, refused("a\nb\ntheirs\n", 2), later));
            assert_eq!(sent(&save).0, "mine\nb\ntheirs\n");
            if quit {
                view.stop();
                let kept = view.unsaved();
                view = DocsView::new();
                view.resume(kept, now);
            } else {
                view.took(save.token, Err("gone".into()), later);
                write(&mut view, "mine\nb more\n", later);
            }
            let save = a_save(view.tick(later + Duration::from_secs(5)));
            let save = a_save(view.took(save.token, refused("mine\nb\ntheirs\n", 3), later));
            assert_eq!(sent(&save).0, if quit { "mine\nb\ntheirs\n" } else { "mine\nb more\ntheirs\n" });
        }
    }

    /// Written in a page the Bot's moving: it goes with it, to where it is once that's decided.
    #[test]
    fn whats_written_in_a_page_moved_goes_with_it() {
        let now = Instant::now();
        let later = now + Duration::from_secs(60);
        for accept in [true, false] {
            let (mut view, save) = written_while_saved("Notes", now);
            let read = view.took(save.token, changed(), now).pop().unwrap().token;
            view.took(read, whole("", "a\n", BotDocsReplyChange::Removed), now);
            let read = view.pick("Folder:New").pop().unwrap().token;
            let Ok(DocsReply::BotDocs(mut moved)) = whole("a\n", "a\n", BotDocsReplyChange::Moved) else { unreachable!() };
            moved.from = Some(Some("Notes.md".into()));
            view.took(read, Ok(DocsReply::BotDocs(moved)), now);
            assert!(view.left.is_empty(), "with the page shown");
            assert_eq!(view.unsaved().len(), 1);
            let decision = a_save(view.decide(accept, true, later));
            view.took(decision.token, doc(if accept { "a\n" } else { "" }, "8"), later);
            let later = later + Duration::from_secs(5);
            if accept {
                let save = a_save(view.tick(later));
                assert_eq!(sent(&save).0, "a first second\n");
                assert!(matches!(save.token.kind, Kind::WriteDoc { page, .. } if page == "Folder:New"));
            } else {
                assert_eq!(view.tracked().kept, "");
                let read = view.tick(later).pop().unwrap().token;
                view.took(read, doc("a\n", "9"), later);
                let save = a_save(view.tick(later + Duration::from_secs(5)));
                assert_eq!(sent(&save).0, "a first second\n");
                assert!(matches!(save.token.kind, Kind::WriteDoc { page, .. } if page == "Notes"));
            }
        }
    }

    /// A page left with something held till a whole page's change is decided: looked at again till it is.
    #[test]
    fn a_page_left_with_something_held_is_read_till_its_decided() {
        let now = Instant::now();
        let (mut view, save) = written_while_saved("Notes", now);
        let read = view.took(save.token, changed(), now).pop().unwrap().token;
        view.took(read, whole("", "a\n", BotDocsReplyChange::Removed), now);
        view.pick(HOME);
        for reply in [whole("", "a\n", BotDocsReplyChange::Removed), doc("a\n", "8")] {
            let at = view.due().expect("looked at again");
            let read = view.tick(at).pop().unwrap().token;
            view.took(read, reply, at);
        }
        let at = view.due().unwrap();
        assert_eq!(sent(&a_save(view.tick(at))).0, "a first second\n");
    }

    /// A page with no file yet, written in, its save not taken: read again, what's written is still there.
    #[test]
    fn a_page_not_there_yet_keeps_whats_written_in_it() {
        let now = Instant::now();
        let missing = || Ok(DocsReply::Error(Box::new(said("No such file or directory"))));
        let mut view = page_shown(missing(), now);
        write(&mut view, "new\n", now);
        let save = a_save(view.tick(now + Duration::from_secs(5)));
        view.took(save.token, Err("gone".into()), now);
        let read = view.load_doc("Notes").token;
        view.took(read, missing(), now);
        assert_eq!(view.tracked().kept, "new\n");
        let save = a_save(view.tick(now + Duration::from_secs(5)));
        let DocsRequest::BotDocs(asked) = &save.request else { unreachable!() };
        // (a host that keeps no changes: told what it's written on, so it puts the two together)
        assert_eq!((asked.action, asked.was.as_deref()), (BotDocsAction::Write, Some("")));
    }

    /// Something written, saved with no word back, then undone: undone on the host too.
    #[test]
    fn an_undo_after_a_reply_lost_is_saved() {
        let now = Instant::now();
        let mut view = page_shown(doc("a\n", "1"), now);
        write(&mut view, "a first\n", now);
        let save = a_save(view.tick(now + Duration::from_secs(5)));
        view.took(save.token, Err("gone".into()), now);
        write(&mut view, "a\n", now);
        assert_eq!(view.unsaved().len(), 1);
        let save = a_save(view.tick(now + Duration::from_secs(5)));
        let read = view.took(save.token, changed(), now).pop().unwrap().token;
        view.took(read, doc("a first\n", "2"), now);
        assert_eq!(sent(&a_save(view.tick(now + Duration::from_secs(5)))).0, "a\n");
    }

    /// A host with a Bot writing in its memory and a page, as the daemon keeps them.
    #[derive(Default)]
    struct Sim {
        /// Its memory, its page: each what's in the file and what's accepted (None: not there), and how often it's changed.
        pages: [(Option<String>, Option<String>, u32); 2],
        words: Vec<String>,
        written: usize,
        seed: u64,
    }

    impl Sim {
        fn roll(&mut self, n: usize) -> usize {
            self.seed = self.seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            ((self.seed >> 33) as usize) % n
        }

        /// text with a new word: at a line's end, or on a line of its own.
        fn write(&mut self, text: &str, who: &str) -> String {
            self.written += 1;
            let word = format!("{who}{}.", self.written);
            self.words.push(word.clone());
            let mut lines: Vec<String> = text.lines().map(str::to_owned).collect();
            let at = self.roll(lines.len() + 1);
            if at < lines.len() && self.roll(2) == 0 {
                lines[at].push_str(&word);
            } else {
                lines.insert(at, word);
            }
            lines.join("\n") + if self.roll(4) == 0 { "" } else { "\n" }
        }

        fn page(&self, n: usize) -> BotDocsReply {
            let (text, seen, changes) = &self.pages[n];
            let change = match (text, seen) {
                (Some(_), None) => Some(BotDocsReplyChange::Added),
                (None, Some(_)) => Some(BotDocsReplyChange::Removed),
                (text, seen) => (text != seen).then_some(BotDocsReplyChange::Edited),
            };
            BotDocsReply {
                text: Some(text.clone().unwrap_or_default()),
                seen: Some(seen.clone().unwrap_or_default()),
                change: Some(change),
                revision: Some(changes.to_string()),
                ..Default::default()
            }
        }

        fn answer(&mut self, request: &DocsRequest) -> DocsReply {
            match request {
                DocsRequest::Memory(asked) => {
                    let (text, seen, changes) = &mut self.pages[0];
                    let mut why = None;
                    if let Some(new) = &asked.text {
                        if asked.base_mtime == Some(Some((*changes).into())) {
                            (*text, *seen, *changes) = (Some(new.clone()), asked.seen.clone(), *changes + 1);
                        } else {
                            why = Some("changed");
                        }
                    }
                    let mtime = Some(Some((*changes).into()));
                    match why {
                        Some(why) => DocsReply::Error(Box::new(WireError { text: text.clone(), mtime, ..said(why) })),
                        None => DocsReply::Memory(MemoryReply { text: text.clone(), seen: Some(seen.clone()), mtime, ..Default::default() }),
                    }
                }
                DocsRequest::BotDocs(asked) if asked.action == BotDocsAction::List => {
                    DocsReply::BotDocs(BotDocsReply { entries: Some(Vec::new()), changes: Some(Default::default()), ..Default::default() })
                }
                DocsRequest::BotDocs(asked) => {
                    let now = self.page(1);
                    if asked.action == BotDocsAction::Review {
                        let whole = Whole::of(change_str(now.change.flatten()));
                        if asked.revision != now.revision || whole.is_some() != asked.decision.is_some() {
                            return changed().unwrap();
                        }
                        let (text, seen, changes) = &mut self.pages[1];
                        match asked.decision {
                            Some(true) => *seen = text.clone(),
                            Some(false) => *text = seen.clone(),
                            None => (*text, *seen) = (asked.text.clone(), asked.seen.clone()),
                        }
                        *changes += 1;
                    }
                    DocsReply::BotDocs(self.page(1))
                }
            }
        }

        fn has(&self, word: &str) -> bool {
            // (a person's own, accepted)
            let own = word.starts_with('p');
            self.pages.iter().any(|(text, seen, _)| [text.as_ref().filter(|_| !own), seen.as_ref()].into_iter().flatten().any(|t| t.contains(word)))
        }
    }

    /// Whatever the order things happen in (written, the Bot writing, adding or taking the page away, replies late or
    /// lost, typed before what's read is drawn, another device writing, pages left and come back to, changes decided, the app quit), every word a person or the Bot wrote is on the
    /// host in the end, but those a decision took away.
    #[test]
    fn nothing_written_is_lost_whatever_the_order() {
        let mut lost = Vec::new();
        for seed in 0..4000u64 {
            let mut sim = Sim { seed: seed.wrapping_mul(0x9E3779B97F4A7C15) ^ 77, ..Default::default() };
            sim.pages = [(Some("a\nb\nc\n".into()), Some("a\nb\nc\n".into()), 1), (Some("d\ne\nf\n".into()), Some("d\ne\nf\n".into()), 1)];
            let mut now = Instant::now();
            let mut view = DocsView::new();
            let mut asks = view.show(target());
            let mut log = Vec::new();
            // (what the editor was last given, of which page, and whether it could be written in then)
            let mut given = (String::new(), String::new(), false);
            for step in 0..60 {
                let ending = step >= 40;
                now += Duration::from_millis(if ending { 21_000 } else { 400 });
                asks.extend(view.tick(now));
                let what = if ending { 0 } else { sim.roll(18) };
                match what {
                    // (answered, or the reply lost, or never there)
                    0..=5 => {
                        while !asks.is_empty() {
                            let ask = asks.remove(0);
                            let fate = if ending { 0 } else { sim.roll(6) };
                            let reply = if fate == 1 { None } else { Some(sim.answer(&ask.request)) };
                            log.push(format!("{:?} fate {fate} {:?}", ask.token.kind, reply));
                            asks.extend(view.took(ask.token, reply.filter(|_| fate != 2).ok_or_else(|| "gone".into()), now));
                            if !ending {
                                break;
                            }
                        }
                    }
                    6..=9 => {
                        // (drawn since the page was last read, or not yet)
                        if given.0 != view.shown_page() || sim.roll(3) > 0 {
                            let open = view.editable && (view.sensitive || view.saving());
                            given = (view.shown_page().to_owned(), view.tracked().kept.clone(), open);
                        }
                        if !given.2 {
                            continue;
                        }
                        let text = sim.write(&given.1, "p");
                        if view.typed(&given.1, &text, now) {
                            given.1 = text;
                        } else {
                            sim.words.pop(); // (not to be written in now)
                        }
                        log.push(format!("typed {:?}", view.tracked()));
                    }
                    10..=11 => {
                        let n = sim.roll(2);
                        let text = sim.pages[n].0.clone();
                        match text {
                            // (taken away whole, when nothing in it's only there)
                            Some(text) if n == 1 && sim.roll(5) == 0 && Some(&text) == sim.pages[1].1.as_ref() => {
                                // (another device's in it are the Bot's to take away)
                                sim.words.retain(|w| !w.starts_with('d') || !text.contains(w.as_str()));
                                sim.pages[1].0 = None;
                            }
                            text => sim.pages[n].0 = Some(sim.write(&text.unwrap_or_default(), "b")),
                        }
                        sim.pages[n].2 += 1;
                        log.push(format!("bot {n} {:?}", sim.pages[n]));
                    }
                    // (another device, in a page with nothing waiting)
                    16..=17 => {
                        let n = sim.roll(2);
                        if let (Some(text), true) = (sim.pages[n].0.clone(), sim.pages[n].0 == sim.pages[n].1) {
                            let text = Some(sim.write(&text, "d"));
                            sim.pages[n] = (text.clone(), text, sim.pages[n].2 + 1);
                            log.push(format!("device {n} {:?}", sim.pages[n]));
                        }
                    }
                    12 => {
                        let to = if view.shown_page() == HOME { "Notes" } else { HOME };
                        log.push(format!("pick {to}"));
                        asks.extend(view.pick(to));
                    }
                    13 => {
                        asks.extend(view.refresh());
                        log.push("refresh".into());
                    }
                    14 => {
                        let before = [view.tracked().kept.clone(), view.tracked().written(), sim.pages[1].0.clone().unwrap_or_default()].concat();
                        let (accept, all) = (sim.roll(2) == 0, sim.roll(2) == 0);
                        let decided = view.decide(accept, all, now);
                        let (kept, written) = (view.tracked().kept.clone(), view.tracked().written());
                        let whole = !decided.is_empty();
                        let after = |w: &str| kept.contains(w) || !w.starts_with('p') && written.contains(w);
                        sim.words.retain(|w| !before.contains(w) || (!whole && after(w)));
                        log.push(format!("decide {accept} {all} {:?}", view.tracked()));
                        asks.extend(decided);
                    }
                    _ => {
                        if sim.roll(3) == 0 {
                            asks.extend(view.stop());
                            let kept = serde_json::to_string(&view.unsaved()).unwrap();
                            for ask in std::mem::take(&mut asks) {
                                if sim.roll(2) == 0 {
                                    sim.answer(&ask.request);
                                }
                            }
                            log.push(format!("quit {kept}"));
                            view = DocsView::new();
                            view.resume(serde_json::from_str(&kept).unwrap(), now);
                            asks = view.show(target());
                        }
                    }
                }
            }
            // (and nothing's left to do, once every reply comes)
            assert!(view.unsaved().is_empty() || view.owed.is_some() || view.left.iter().any(|l| l.owed.is_some()), "seed {seed}: {:?}", view.unsaved());
            let gone: Vec<&String> = sim.words.iter().filter(|w| !sim.has(w)).collect();
            let kept: Vec<Unsaved> = view.unsaved();
            let held = |w: &str| kept.iter().any(|p| p.text.contains(w) || p.seen.contains(w));
            if gone.iter().any(|w| !held(w)) {
                lost.push((seed, format!("{gone:?}\n{}\n{:?}", log.join("\n"), sim.pages)));
            }
        }
        lost.sort_by_key(|(_, log)| log.len());
        assert!(lost.is_empty(), "{} runs lost something; seed {}: {}", lost.len(), lost[0].0, lost[0].1);
    }

    fn said(why: &str) -> WireError {
        WireError { op: ErrorOp::Value, error: why.into(), ..Default::default() }
    }

    /// The same line written by the person and, before it's saved, on the host: theirs is kept, the host's a change to it.
    #[test]
    fn a_line_written_by_both_is_kept_and_a_change() {
        let now = Instant::now();
        let (mut view, save) = written_while_saved("Notes", now);
        view.took(save.token, Err("gone".into()), now);
        let read = view.load_doc("Notes").token;
        view.took(read, doc("a theirs\n", "2"), now);
        assert_eq!(view.tracked().kept, "a first second\n");
        assert_eq!(view.tracked().written(), "a theirs\n");
        assert_eq!(view.tracked().proposals.len(), 1);
    }

    #[test]
    fn kept_set_moves_changes() {
        let mut t = Tracked::new("a\nb\n", "a\nB\n");
        set_kept(&mut t, "xa\nb\n");
        assert_eq!(t.written(), "xa\nB\n");
    }
}

/// What a host has of the Shared docs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SharedAt {
    /// It didn't answer.
    #[default]
    Unknown,
    Nothing,
    /// Its last copy of what another host keeps.
    Copy,
    /// Pages of its own: it keeps them.
    Kept,
}

/// What a host has of the Shared docs, as the host itself judges it (shared.rs has_pages): pages are any besides
/// Home.md, or a Home.md with something written in it.
pub async fn shared_at(client: &Client) -> SharedAt {
    let ask = |action: BotDocsAction, path: Option<String>| {
        DocsRequest::BotDocs(BotDocs { session: SHARED.to_owned(), action, path, copy: Some(true), ..Default::default() })
    };
    let listed = match ask(BotDocsAction::List, None).send(client).await {
        Ok(DocsReply::BotDocs(listed)) => listed,
        Ok(_) => return SharedAt::Nothing,
        Err(_) => return SharedAt::Unknown,
    };
    let has = if listed.copy_of.is_some() { SharedAt::Copy } else { SharedAt::Kept };
    let entries = listed.entries.unwrap_or_default();
    if entries.iter().any(|e| !e.directory && e.path != "Home.md" && e.path.ends_with(".md")) {
        return has;
    }
    if !entries.iter().any(|e| e.path == "Home.md") {
        return SharedAt::Nothing;
    }
    match ask(BotDocsAction::Read, Some("Home.md".into())).send(client).await {
        Ok(DocsReply::BotDocs(home)) if home.text.as_deref().is_some_and(|t| !t.trim().is_empty()) => has,
        Ok(_) => SharedAt::Nothing,
        Err(_) => SharedAt::Unknown,
    }
}

/// The host whose Shared notebook to show: this machine's if its own has pages, else the first host's that has, else
/// (the host that keeps them out of reach) the first with a copy. With none, the one shown already, never another's
/// empty one in its place; none shown: this machine's (where what's written starts it). hosts: the hosts reached, this
/// machine's first; has: what each has; shown: the host whose is shown now. One shown that's there but hasn't answered
/// is waited for.
pub fn shared_keeper<'a>(hosts: &'a [String], has: &[SharedAt], shown: Option<&'a String>) -> Option<&'a String> {
    let first = |what: SharedAt| hosts.iter().zip(has).find(|(_, h)| **h == what).map(|(k, _)| k);
    let waited = shown.filter(|s| hosts.iter().zip(has).any(|(k, h)| k == *s && *h == SharedAt::Unknown));
    first(SharedAt::Kept).or(waited).or_else(|| first(SharedAt::Copy)).or(shown).or_else(|| hosts.first())
}
