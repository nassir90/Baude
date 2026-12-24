//! A notebook of docs on a host, shown and edited as a Bot's Memory page shows a Bot's (botmemory.BotMemory): its
//! Home (the memory op: Home.md) and its other pages (bot_docs), each in the page editor, what an agent wrote there
//! since you last decided shown as tracked changes decided from the review bar, what's written, accepted or rejected
//! saved to its host a moment after (merged with what the agent wrote meanwhile). Which notebook is the caller's
//! (DocsView::show): a Bot's (its session), or the host's Shared notebook (session "shared": shareddocs.SharedPage).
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
    BotDocs, BotDocsAction, BotDocsOp, BotDocsReply, BotDocsReplyChange, BotDocsReplyOp,
    Error as WireError, Memory, MemoryOp, MemoryReply, MemoryReplyOp,
};

use crate::{
    connection::Client,
    copy::say,
    markdown_page::{self as page, HOME, Tracked},
    review::{Bar, Whole},
};

/// What's typed, saved this long after the last key (botmemory.SAVE_MS).
pub const SAVE_MS: u64 = 600;
/// A save the agent's writing came before: sent again on what it wrote, this many times in all.
const TRIES: u32 = 3;
/// The page a link to the memory may name (Memory or Home: Home).
pub const ALIASES: [(&str, &str); 1] = [("Memory", HOME)];
/// The Shared notebook's session (baudelib/shared.py SESSION): no chat's or Bot's.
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
            Err(_) => Err("the server didn't answer".into()),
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

#[derive(Default)]
pub struct DocsView {
    target: Option<DocsTarget>,
    alive: bool,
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

    /// Whether the editor's to draw tracked() afresh (it changed other than by what's typed in it), once.
    pub fn take_reload(&mut self) -> bool {
        std::mem::take(&mut self.reload)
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
            self.sensitive,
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

    fn ask(&self, request: DocsRequest, kind: Kind) -> Ask {
        let target = self.target.as_ref().expect("a notebook shown");
        Ask {
            host: target.host.clone(),
            request,
            token: Token {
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
        let mut asks = self.flush();
        asks.extend(self.flush_doc(None));
        self.round += 1;
        self.doc_round += 1;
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
        asks.push(self.read_memory());
        asks.push(self.list(false));
        asks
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
            }),
            Kind::List {
                review: true,
                refresh_open,
            },
        )
    }

    /// What's written in the editor now (what's accepted of the page, without the changes shown in it): saved a
    /// moment after.
    pub fn typed(&mut self, kept: &str, now: Instant) {
        if self.target.is_none() || !self.sensitive || kept == self.tracked.kept {
            return;
        }
        set_kept(&mut self.tracked, kept);
        self.save_soon(now);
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

    /// Its page's being saved: written in as ever, what's written meanwhile taken (typed) once it has been.
    pub fn saving(&self) -> bool {
        self.doc_sending && self.editable && !self.deciding
    }

    /// When the next save is due (the frontend's timer), if one is.
    pub fn due(&self) -> Option<Instant> {
        match (self.save_due, self.doc_save_due) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// A save that's due, sent.
    pub fn tick(&mut self, now: Instant) -> Vec<Ask> {
        let mut asks = Vec::new();
        if self.save_due.is_some_and(|at| at <= now) {
            asks.extend(self.flush());
        }
        if self.doc_save_due.is_some_and(|at| at <= now) {
            asks.extend(self.flush_doc(None));
        }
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
            self.toasts.push(say("bot_memory.not_saved", &[]));
            return Vec::new();
        }
        self.dirty = false;
        let (ours, seen) = (self.tracked.written(), self.tracked.kept.clone());
        vec![self.send(base, ours, seen, TRIES)]
    }

    fn send(&mut self, base: Base, ours: String, seen: String, tries: u32) -> Ask {
        let mut text = ours.clone();
        if let Some(theirs) = &base.theirs {
            text = page::merge(&base.text, &ours, theirs).unwrap_or_else(|| {
                self.toasts.push(say("bot_memory.conflict", &[]));
                theirs.clone()
            });
        }
        self.sending += 1;
        let request = DocsRequest::Memory(Memory {
            op: MemoryOp::Value,
            req: None,
            trace: None,
            session: self.target_session(),
            text: Some(text),
            seen: Some(seen.clone()),
            base_mtime: Some(base.mtime.clone()),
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
        let mine = token.round == self.round;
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
                        self.toasts
                            .push(say("bot_memory.couldnt_save", &[("why", why.into())]));
                        self.dirty = true;
                        Vec::new()
                    }
                    Err(why) => {
                        let why = if why.is_empty() {
                            say("bot_memory.no_reason", &[])
                        } else {
                            why
                        };
                        self.toasts
                            .push(say("bot_memory.couldnt_save", &[("why", why.into())]));
                        self.dirty = true;
                        Vec::new()
                    }
                    Ok(DocsReply::Memory(r)) => {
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
                match reply {
                    // (being saved: the save's reply has it later than this)
                    Ok(DocsReply::BotDocs(_)) if self.doc_sending => Vec::new(),
                    Ok(DocsReply::BotDocs(r)) => {
                        if self.doc_dirty && self.doc_base.is_some() && self.doc.as_deref() == Some(page.as_str()) {
                            self.doc_merge(r, now);
                        } else {
                            self.doc_read(&page, r, now);
                        }
                        Vec::new()
                    }
                    Ok(DocsReply::Error(err))
                        if review && !self.review_docs && !missing_error(&err) =>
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
                            }),
                            Kind::ReadDoc {
                                page,
                                doc_round,
                                review: false,
                            },
                        )]
                    }
                    Ok(DocsReply::Error(err)) if missing_error(&err) => {
                        // (nothing written in it yet: empty, made as it's written in)
                        self.doc_read(
                            &page,
                            BotDocsReply {
                                op: BotDocsReplyOp::Value,
                                req: None,
                                session: self.target_session(),
                                entries: None,
                                path: None,
                                text: Some(String::new()),
                                changes: None,
                                seen: None,
                                revision: None,
                                change: None,
                                from: None,
                            },
                            now,
                        );
                        Vec::new()
                    }
                    Ok(DocsReply::Error(err)) => {
                        let why =
                            said_error(&err).unwrap_or_else(|| say("bot_memory.no_reason", &[]));
                        self.toasts
                            .push(say("bot_memory.couldnt_load_doc", &[("why", why.into())]));
                        Vec::new()
                    }
                    Ok(DocsReply::Memory(_)) => Vec::new(),
                    Err(why) => {
                        self.toasts
                            .push(say("bot_memory.couldnt_load_doc", &[("why", why.into())]));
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
                            self.doc_dirty = false;
                            self.doc_read(&page, r, now);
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
                        if mine && doc_round == self.doc_round && self.doc_sending {
                            self.doc_sending = false;
                            self.sensitive = true;
                            if why == say("host_errors.doc_changed", &[]) {
                                asks.push(self.load_doc(&page));
                            }
                        }
                        self.toasts
                            .push(say("bot_memory.couldnt_save", &[("why", why.into())]));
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
        let mut asks = self.flush();
        self.doc_dirty = false;
        self.doc = (page != HOME).then(|| page.to_owned());
        self.doc_base = None;
        self.doc_sending = false;
        self.doc_round += 1;
        self.index = 0;
        self.offline = None;
        self.sensitive = false;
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
                });
            }
            asks.push(self.read_memory());
            return asks;
        }
        asks.push(self.load_doc(page));
        asks
    }

    fn load_doc(&mut self, page: &str) -> Ask {
        self.doc_round += 1;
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
        let was = base.text.clone().unwrap_or_default();
        let was_seen = base.seen.clone().unwrap_or_else(|| was.clone());
        let text = r.text.clone().unwrap_or_default();
        let seen = r.seen.clone().unwrap_or_else(|| text.clone());
        let ours = page::merge(&was, &self.tracked.written(), &text).zip(page::merge(&was_seen, &self.tracked.kept, &seen));
        let (text, seen) = ours.unwrap_or_else(|| {
            self.toasts.push(say("bot_memory.conflict", &[]));
            (text, seen)
        });
        self.doc_save_due = None;
        self.doc_dirty = false;
        let page = self.doc.clone().unwrap_or_default();
        let saved = r.text.as_deref() == Some(text.as_str()) && r.seen.as_deref().unwrap_or(&text) == seen;
        self.doc_read(&page, r, now);
        if !saved {
            self.tracked = Tracked::new(&seen, &text);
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
        self.doc_base = Some(r);
        self.sensitive = true;
        self.editable = Whole::of(kind).is_none();
        self.status = None;
        self.mark_page(page, kind);
    }

    /// What's written or decided on a doc page (not the memory) saved, against the revision it was read at.
    fn flush_doc(&mut self, decision: Option<bool>) -> Vec<Ask> {
        self.doc_save_due = None;
        let (Some(page), Some(base)) = (self.doc.clone(), self.doc_base.clone()) else {
            return Vec::new();
        };
        if self.target.is_none() || self.doc_sending {
            return Vec::new();
        }
        let (text, seen) = (self.tracked.written(), self.tracked.kept.clone());
        let base_text = base.text.as_deref().unwrap_or("");
        if decision.is_none()
            && text == base_text
            && seen == base.seen.as_deref().unwrap_or(base_text)
        {
            return Vec::new();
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
                was: None,
                decision: None,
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
        if !self.sensitive || self.bar().n == 0 {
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
        asks.extend(self.flush_doc(None));
        asks
    }
}

/// Whether an error reply to a plain bot_docs read says the file isn't there.
fn missing_error(err: &WireError) -> bool {
    let low = err.error.to_lowercase();
    low.contains("no such file") || low.contains("not found")
}

/// tracked's kept made new (what's written in the editor): one edit, from the first character that differs to the
/// last, so the changes after it move with it.
pub fn set_kept(tracked: &mut Tracked, new: &str) {
    let old = &tracked.kept;
    let start = old
        .char_indices()
        .zip(new.chars())
        .find(|((_, a), b)| a != b)
        .map_or(old.len().min(new.len()), |((i, _), _)| i);
    let start = (0..=start)
        .rev()
        .find(|i| old.is_char_boundary(*i) && new.is_char_boundary(*i))
        .unwrap_or(0);
    let mut end_old = old.len();
    let mut end_new = new.len();
    while end_old > start
        && end_new > start
        && old.as_bytes()[end_old - 1] == new.as_bytes()[end_new - 1]
    {
        end_old -= 1;
        end_new -= 1;
    }
    while !old.is_char_boundary(end_old) || !new.is_char_boundary(end_new) {
        end_old += 1;
        end_new += 1;
    }
    let put = new[start..end_new].to_owned();
    tracked.replace(start..end_old, &put);
}

#[cfg(test)]
mod tests {
    use super::*;
    use baude_wire::types::ErrorOp;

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
            })),
            now,
        );
        assert!(view.take_reload());
        assert_eq!(view.bar().n, 1);
        view.typed("A\nb\n", now);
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
        view.typed("a\nb\n", now);
        let later = now + Duration::from_secs(5);
        let save = view.tick(later).pop().unwrap().token;
        assert!(view.saving() && !view.sensitive, "written in, and held");
        view.took(save, doc("a\nb\n", "2"), later);
        assert!(!view.saving() && view.sensitive);
        assert_eq!(view.tracked().kept, "a\nb\n");

        // (what's read once it's written in, somebody else's line put in meanwhile: both)
        view.typed("a\nb\nc\n", later);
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

    #[test]
    fn kept_set_moves_changes() {
        let mut t = Tracked::new("a\nb\n", "a\nB\n");
        set_kept(&mut t, "xa\nb\n");
        assert_eq!(t.written(), "xa\nB\n");
    }
}

/// Whether a host's Shared notebook has pages, as the host itself judges it (shared.rs has_pages): a page besides
/// Home.md, or a Home.md with something written in it.
pub async fn shared_has_pages(client: &Client) -> bool {
    let ask = |action: BotDocsAction, path: Option<String>| {
        DocsRequest::BotDocs(BotDocs {
            op: BotDocsOp::Value,
            req: None,
            trace: None,
            session: SHARED.to_owned(),
            action,
            path,
            text: None,
            review: None,
            seen: None,
            revision: None,
            was: None,
            decision: None,
        })
    };
    let Ok(DocsReply::BotDocs(listed)) = ask(BotDocsAction::List, None).send(client).await else { return false };
    let entries = listed.entries.unwrap_or_default();
    if entries.iter().any(|e| !e.directory && e.path != "Home.md" && e.path.ends_with(".md")) {
        return true;
    }
    if !entries.iter().any(|e| e.path == "Home.md") {
        return false;
    }
    matches!(ask(BotDocsAction::Read, Some("Home.md".into())).send(client).await,
        Ok(DocsReply::BotDocs(home)) if home.text.as_deref().is_some_and(|t| !t.trim().is_empty()))
}

/// The host whose Shared notebook to show (shareddocs.SharedPage.show): this machine's if its own has pages, else the
/// first host's that has, else this machine's (where what's written starts it). hosts: the hosts there, this
/// machine's first; has: which of them have pages.
pub fn shared_keeper<'a>(hosts: &'a [String], has: &[bool]) -> Option<&'a String> {
    hosts.iter().zip(has).find(|(_, h)| **h).map(|(k, _)| k).or_else(|| hosts.first())
}
