//! Meta in Record's right panel: your conversation with it, whichever notebook's open. Its
//! chat runs on this machine's host with Record's tools relayed back here (client_core::meta's Link, answering
//! client_core::record::meta's tools); what it changes of the pages is changed at once and undone a turn at a time,
//! and a page's text it would change goes to the notebook's host as an edit for you to accept or reject.

use std::{rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    history::ChatBlock,
    meta::{self, Link, LinkOut},
    notify,
    prefs::GeneralSettings as _,
    meta_forms::{Form, Values},
    record::kept_window::{KeptMeta, MetaDraft, ReadAt, caret_in},
    record::meta::{self as record_meta, Ask, Making, PagesChange, Ran},
    revert::{self, Reverting},
    state::HostItem,
    wire::types::SessionState,
};
use frontend_gpui::chat_find::{ChatFind, Scroller};
use frontend_gpui::{chat_marks, notices, composer_corner::{self, Corner}, message_box, talk_list, ui};
use frontend_gpui::meta_forms::{MetaForm, MetaFormsHost, MetaFormsOps as _};
use gpui::{Context, Entity, ListOffset, ListState, Window, div, prelude::*, px};
use gpui_kit::{
    ActiveTheme, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    text::TextView,
};

use super::{HERE_HOST, Record, bots_runtime};

/// The right panel's page for Meta (the first: "meta", Baude's icon).
pub(super) fn tab() -> frontend_gpui::side_pages::Tab {
    frontend_gpui::side_pages::Tab {
        key: "meta",
        title: say("meta_settings.title", &[]),
        icon: "baude/baude-meta-symbolic.svg".into(),
    }
}

/// What a turn of Meta's changed, undone with the rest of the turn's: pages (on the host they're on), or a notebook
/// it made.
enum Done {
    Pages { host: String, change: PagesChange },
    Made { host: String, id: String, label: String },
}

impl Done {
    fn label(&self) -> &str {
        match self {
            Done::Pages { change, .. } => &change.label,
            Done::Made { label, .. } => label,
        }
    }
}

/// What was in Meta's box as it was sent: kept till it's delivered, to put back if it isn't.
struct Draft {
    question: String,
    passages: record_meta::Passages,
    marks: gpui_kit::text::PassageMarks,
    /// The notebook open then: the one it's about (a quote of a page goes back only while its notebook is).
    source: Option<String>,
}

/// A message on its way: where to, and what the send took with it, given back if it fails.
struct Sending {
    host: String,
    chat: Option<HostItem>,
    /// How its chat is started, if this is the first said in it.
    start: Option<client_core::wire::types::Start>,
    draft: Draft,
    /// What Meta's told of the notebook open as it was sent, in full and in brief, if it doesn't know.
    context: Option<(String, String)>,
    untold: bool,
    turn: Vec<Done>,
    undone: bool,
}

/// How long after a conversation couldn't be attached to again it's tried once more.
const ATTACH_AGAIN: std::time::Duration = std::time::Duration::from_secs(5);
/// How long a message waits for the names of the project it quotes: then it goes without them.
const NAMES_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// Meta's conversation in Record: its chat (the link's), what's shown of it, the box, this turn's changes.
pub(super) struct MetaPanel {
    link: Rc<Link>,
    pub(super) input: Entity<InputState>,
    pub(super) passages: record_meta::Passages,
    pub(super) reading: Option<gpui::Point<gpui::Pixels>>,
    pub(super) marks: gpui_kit::text::PassageMarks,
    pub(super) adding: bool,
    pub(super) restored: bool,
    /// What wasn't sent and couldn't go back in the box, there being something else in it.
    failed: Vec<Draft>,
    /// What's been read of it, and as it's shown.
    talk: client_core::meta_talk::Conversation,
    blocks: Rc<Vec<Arc<ChatBlock>>>,
    /// What their Markdown views are kept by (talk_list::block_keys), and the cards of the edits among them.
    keys: Rc<Vec<usize>>,
    edits: Rc<record_meta::EditCards>,
    /// Its transcript's asked for as long as it's shown here, and whether what's held of it is this machine's copy
    /// (opening::open_meta).
    shown: Arc<()>,
    copied: Arc<tokio::sync::Mutex<bool>>,
    /// Whether it was answering when last looked: its stop button's drawn, and gone, as that changes.
    answering: bool,
    /// What its turns were last seen doing, for its notifications.
    watch: client_core::notify::Watch,
    /// What was said first, shown till the transcript has it.
    pub(super) first_said: Option<String>,
    /// A later message not taken yet: shown after what the transcript has.
    going: Option<String>,
    /// Its transcript's been asked for since: read once its first turn's over, for that first message's own record (the
    /// host says nothing of it), so it can be gone back to like the rest.
    pub(super) read_back: bool,
    /// Why the last start or send failed.
    note: Option<String>,
    starting: bool,
    /// Actions numbered for Meta ("a3"), through the conversation.
    actions: usize,
    /// What this turn changed, for its Undo; what was undone (said under it).
    turn: Vec<Done>,
    undone: bool,
    /// The pages Meta pointed at (highlight_pages), till the next message.
    pub(super) lit: Vec<String>,
    /// The compactions' summaries opened (chat_marks::compaction_key).
    summaries: std::collections::BTreeSet<String>,
    list: ListState,
    /// The size its rows were measured at, and whether any changed since they were laid out.
    measured: gpui::Pixels,
    unmeasured: bool,
    /// The panel's keys, and its find bar while it's open.
    pub(super) focus: gpui::FocusHandle,
    pub(super) find: Option<Entity<ChatFind>>,
    /// Your messages that can be reverted (the block, its uuid), the one being, and the quote that was in the box
    /// before it.
    own: std::collections::BTreeMap<usize, String>,
    reverting: Option<Reverting>,
    held: record_meta::Passages,
    /// The message taken back last, till its transcript hasn't it either.
    gone: Option<revert::Gone>,
    /// The first message was taken back, and what it told of the notebook with it: told again with the next.
    untold: bool,
    /// What each message sent asked, and the passages quoted with it, by its uuid (the first's: none), to put back.
    sent: std::collections::BTreeMap<Option<String>, (String, record_meta::Passages)>,
    /// The host picked when the conversation began: the notebooks it's about (its tools change no other host's).
    about: Option<String>,
    notebook: record_meta::NotebookContext,
    /// The forms Meta brought up, open and done.
    forms: Vec<MetaForm>,
    /// What the user did that it's told of with the next message: a form submitted, a turn undone.
    told: Vec<String>,
    /// The conversation's from before a restart, not attached to again yet; and where it was read then, till that's
    /// held, or it's scrolled elsewhere.
    attach: bool,
    /// What's been sent and not answered for yet, with what Meta was told beside it: kept by a restart meanwhile.
    sending: Option<(MetaDraft, Vec<String>)>,
    read_at: Option<ReadAt>,
}

impl MetaPanel {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Record>) -> Self {
        let input = cx.new(|cx| {
            message_box::dress(InputState::new(window, cx), 8)
                // (its first line, as Baude's Meta box: the rest is the tooltip's)
                .placeholder(
                    say("meta.send_tip", &[("model", "Meta".into()), ("shortcut", message_box::send_key().into())])
                        .lines()
                        .next()
                        .unwrap_or_default()
                        .to_owned(),
                )
        });
        message_box::follow_bullets(&input, window, cx);
        // (its send button comes and goes with what's in it)
        let (list, record) = (talk_list::new_list(), cx.entity().downgrade());
        // (a wheel's scrolls alone; where it was read before a restart no longer looked for)
        list.set_scroll_handler(move |_, _, cx| {
            let _ = record.update(cx, |this, _| this.meta.read_at = None);
        });
        cx.subscribe_in(&input, window, |_: &mut Record, _, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self {
            link: Rc::new(Link::of_tools(record_meta::tools(), "Record")),
            input,
            passages: Default::default(),
            reading: None,
            marks: Default::default(),
            adding: false,
            restored: false,
            failed: Vec::new(),
            blocks: Rc::default(),
            keys: Rc::default(),
            edits: Rc::default(),
            shown: Arc::default(),
            copied: Arc::default(),
            talk: Default::default(),
            answering: false,
            watch: Default::default(),
            first_said: None,
            going: None,
            read_back: false,
            note: None,
            starting: false,
            actions: 0,
            turn: Vec::new(),
            undone: false,
            lit: Vec::new(),
            summaries: Default::default(),
            list,
            measured: px(0.),
            unmeasured: false,
            focus: cx.focus_handle(),
            find: None,
            own: Default::default(),
            reverting: None,
            held: Default::default(),
            gone: None,
            untold: false,
            sent: Default::default(),
            about: None,
            notebook: Default::default(),
            forms: Vec::new(),
            told: Vec::new(),
            attach: false,
            sending: None,
            read_at: None,
        }
    }

    fn chat(&self) -> Option<HostItem> {
        self.link.chat.borrow().clone()
    }

    /// The rows brought up to blocks; front: an earlier page may have come in front, what's in sight kept there.
    fn put(&mut self, blocks: Vec<Arc<ChatBlock>>, front: bool) {
        talk_list::renew_rows(&self.list, &self.blocks, &blocks, front);
        self.keys = Rc::new(talk_list::block_keys(&blocks));
        self.edits = Rc::new(record_meta::EditCards::for_blocks(&blocks));
        self.blocks = Rc::new(blocks);
        self.unmeasured = true;
    }

    /// One more row at its end.
    fn push(&mut self, block: ChatBlock) {
        let mut blocks = self.blocks.to_vec();
        blocks.push(Arc::new(block));
        self.put(blocks, false);
    }

    /// Where it's being read, unless that's at its end.
    fn reading_at(&self) -> Option<ReadAt> {
        if self.list.is_following_tail() || self.blocks.is_empty() {
            return None;
        }
        let top = self.list.logical_scroll_top();
        let above = self.own.range(..=top.item_ix).next_back();
        // (none of yours held above, though there may be: told by the next, or not at all)
        let after = if above.is_none() && self.talk.has_earlier() { Some(self.own.iter().next()?) } else { above };
        Some(ReadAt {
            after: after.map(|(_, uuid)| uuid.clone()),
            rows: top.item_ix as i64 - after.map_or(0, |(at, _)| *at as i64),
            into: top.offset_in_item.into(),
        })
    }

    /// Scrolled to where it was read before a restart, once that's held.
    fn read_there(&mut self) {
        let Some(at) = &self.read_at else { return };
        let whole = !self.blocks.is_empty() && !self.talk.has_earlier();
        let from = match &at.after {
            Some(uuid) => self.own.iter().find(|(_, own)| *own == uuid).map(|(at, _)| *at),
            None => whole.then_some(0),
        };
        let row = from.map(|from| from as i64 + at.rows);
        // (a row above that message, not held yet)
        let short = row.is_some_and(|row| row < 0) && !whole;
        if let Some(row) = row.filter(|_| !short) {
            self.list.scroll_to(ListOffset { item_ix: row.max(0) as usize, offset_in_item: px(at.into) });
        }
        if row.is_some() && !short || whole {
            self.read_at = None;
        }
    }

    /// The message being reverted, among the rows: it and what's after it hidden.
    fn hidden_from(&self) -> Option<usize> {
        let uuid = &self.reverting.as_ref()?.uuid;
        self.own.iter().find(|(_, own)| *own == uuid).map(|(at, _)| *at)
    }

    /// Whether the page before what's held is wanted, for something in it: where it was read, a message being reverted.
    fn looks_further(&self) -> bool {
        self.read_at.is_some() || (self.reverting.is_some() && self.hidden_from().is_none())
    }

    /// Why the last send failed.
    #[cfg(test)]
    pub(super) fn why(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// The message shown as said and not taken yet.
    #[cfg(test)]
    pub(super) fn shown_going(&self) -> Option<String> {
        self.going.clone().or_else(|| self.first_said.clone())
    }

    /// Whether a message is on its way.
    #[cfg(test)]
    pub(super) fn sending(&self) -> bool {
        self.starting
    }
}

impl Record {
    /// This machine's host's key, as the network has it (where Meta's chat runs).
    pub(super) fn own_host(&self) -> Option<String> {
        self.network.read(|app| app.hosts.remotes.iter().find(|(_, r)| r.mine()).map(|(k, _)| k.clone()))
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn sample_edits(&mut self) {
        self.right_open = true;
        self.right_page = 0;
        for (name, args, reply) in [
            ("propose_edit", serde_json::json!({"page":"Work:Launch","old_text":"Ship on Monday","new_text":"Ship on Friday"}), "Edit e1 to Work:Launch shown on the page, waiting for the user to accept or reject it."),
            ("revise_edit", serde_json::json!({"id":"e1","new_text":"Ship after review"}), "Edit e1 to Work:Launch shown on the page, waiting for the user to accept or reject it."),
            ("edit_page", serde_json::json!({"page":"Notes","old_text":"Draft","new_text":"Ready"}), "Changed Notes"),
        ] {
            self.meta.push(ChatBlock::Tool(client_core::history::ToolCall {
                id: name.into(), name: format!("mcp__app__{name}"), input: args, description: name.into(),
                body: String::new(), output: Some(reply.into()), images: vec![], failed: false, ended: true, interrupted: false, background: None,
            }));
        }
    }

    #[cfg(feature = "snapshot")]
    pub(super) fn sample_changes(&mut self) {
        self.right_open = true;
        self.right_page = 0;
        for label in ["Moved Plans", "Renamed Release"] {
            self.meta.turn.push(Done::Pages { host: self.store.host.clone(), change: PagesChange {
                label: label.to_owned(), before: Default::default(), moved: Default::default(),
            }});
        }
    }

    /// The meta:TEXT scenes, in turn: TEXT said to Meta once this machine's host is reached, the next once it's answered
    /// (a minute at most each); among them meta-behind:TEXT (said, then Git shown in Meta's place), meta-revert:N (⟳ on
    /// your N-th message, from 0), meta-find:WORDS and meta-summary:PX (a compaction's summary opened, scrolled PX past
    /// its mark).
    pub(super) fn meta_scene(&mut self, steps: Vec<String>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |weak, cx| {
            for (n, step) in steps.into_iter().enumerate() {
                for _ in 0..120 {
                    cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                    let ready = weak.update(cx, |this, _| {
                        let said = this.meta.blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::User(_))).count();
                        if n == 0 { this.own_host().is_some_and(|h| this.network.client(&h).is_some()) }
                        else { said > 0 && this.meta.own.len() == said && this.meta_can_revert() }
                    });
                    if ready.unwrap_or(false) {
                        break;
                    }
                }
                let _ = weak.update_in(cx, |this, window, cx| {
                    this.right_open = true;
                    this.right_page = 0;
                    match step.split_once(':') {
                        Some(("meta-revert", at)) => {
                            let at = at.parse().ok().and_then(|n| this.meta.own.keys().nth(n).copied());
                            if let Some(at) = at { this.meta_revert(at, window, cx); }
                        }
                        Some(("meta-find", words)) => this.meta_find(window, cx).update(cx, |find, cx| find.look_for(words, window, cx)),
                        Some(("meta-summary", past)) => {
                            let mark = this.meta.blocks.iter().enumerate().find_map(|(i, b)| match b.as_ref() {
                                ChatBlock::Compaction(c) if c.summary.is_some() => Some((i, chat_marks::compaction_key(c))),
                                _ => None,
                            });
                            if let Some((i, key)) = mark { this.meta_summary_toggled(key, i, cx); }
                            let past: f32 = past.parse().unwrap_or(0.);
                            // (laid out open first)
                            cx.spawn_in(window, async move |this, cx| {
                                cx.background_executor().timer(std::time::Duration::from_millis(700)).await;
                                let _ = this.update(cx, |this, cx| {
                                    let at = this.meta.blocks.iter().position(|b| matches!(b.as_ref(), ChatBlock::Compaction(_)));
                                    let Some(at) = at else { return };
                                    // (row by row on from its mark: what's past it may not have been laid out)
                                    this.meta.list.scroll_to(ListOffset { item_ix: at, offset_in_item: px(0.) });
                                    this.meta.list.scroll_by(px(past));
                                    cx.notify();
                                });
                            }).detach();
                        }
                        Some((kind, text)) => {
                            this.meta.input.update(cx, |i, cx| i.set_value(text.to_owned(), window, cx));
                            this.meta_send(window, cx);
                            if kind == "meta-behind" {
                                this.right_page = client_core::record::right_index("git");
                            }
                        }
                        None => {}
                    }
                });
            }
        })
        .detach();
    }

    /// The meta-back:CHAT@UUID:ROWS scene's place: the row that many from that message of yours at the top.
    #[cfg(feature = "snapshot")]
    pub(super) fn meta_read_at_scene(&mut self, at: Option<&str>) {
        self.meta.read_at = at.and_then(|at| at.split_once(':'))
            .map(|(uuid, rows)| ReadAt { after: Some(uuid.to_owned()), rows: rows.parse().unwrap_or(0), into: 0. });
    }

    /// The meta-open:CHAT scene (frontend_gpui::opening_probe): the conversation taken up again as a restart does, and
    /// measured; else only that.
    #[cfg(feature = "snapshot")]
    pub(super) fn meta_open_scene(&mut self, chat: String, measured: bool, window: &mut Window, cx: &mut Context<Self>) {
        use frontend_gpui::opening_probe::{Shown, measure};
        frontend_gpui::snapshot::stay_awake();
        (self.right_open, self.right_page) = (true, 0);
        let handle = window.window_handle();
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(std::time::Duration::from_secs(if measured { 4 } else { 1 })).await;
            let _ = weak.update(cx, |this, cx| {
                *this.meta.link.chat.borrow_mut() = this.own_host().map(|host| HostItem { host, id: chat });
                this.meta.attach = true;
                this.meta_attach(cx);
            });
            if !measured {
                return;
            }
            let look = |cx: &mut gpui::AsyncApp| weak.update(cx, |this, _| Shown::of(&this.meta.blocks)).unwrap_or_default();
            let up = |cx: &mut gpui::AsyncApp| {
                let _ = weak.update(cx, |this, cx| {
                    this.meta.list.scroll_to(ListOffset::default());
                    cx.notify();
                });
            };
            measure(handle, look, up, cx).await;
            cx.update(|cx| cx.quit());
        })
        .detach();
    }

    /// The relayed tool lines listened to (Meta's calls answered here), and the window drawn again as its chat goes on.
    pub(super) fn meta_connect(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let mut lines = self.network.app_tools();
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                let (host, event) = match lines.recv().await {
                    Ok(got) => got,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let alive = weak.update_in(cx, |this, window, cx| {
                    let link = Rc::clone(&this.meta.link);
                    for out in this.network.read(|app| link.take(app, &host, &event)) {
                        this.meta_run(out, window, cx);
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut changes = self.network.changes();
        cx.spawn(async move |weak, cx| {
            while changes.changed().await.is_ok() {
                let alive = weak.update(cx, |this, cx| {
                    this.meta_tell(cx);
                    this.meta_attach(cx);
                    this.meta_forms_recheck();
                    let answering = this.meta_answering().is_some();
                    let turned = std::mem::replace(&mut this.meta.answering, answering) != answering;
                    if (this.meta.chat().is_some() && this.meta_refresh(cx)) || turned {
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// Meta's turn over, or waiting on you, while its page isn't in front of you: said by the desktop, if Settings →
    /// Notifications is on.
    fn meta_tell(&mut self, cx: &mut Context<Self>) {
        let (Some(chat), Some(window)) = (self.meta.chat(), self.handle) else { return };
        let watch = &mut self.meta.watch;
        let tells = self.network.read(|app| {
            watch.watch(app, &chat);
            watch.changes(app)
        });
        let seen = self.right_open && self.right_page == 0 && !self.covered(cx) && cx.active_window() == Some(window);
        // (a conversation cleared since: nothing of it to go back to)
        let Some(tell) = tells.into_iter().find(|tell| tell.item == chat).filter(|_| !seen && self.res_settings.notify()) else { return };
        let me = cx.entity().downgrade();
        let notice = notices::Notice { title: "Meta".to_owned(), body: notify::one_line(&tell.body), chat, face: None };
        let accent = self.res_settings.accent().map(str::to_owned);
        notices::post(&notices::RECORD, notice, accent.as_deref(), self.still, window, cx, move |cx| Self::meta_open_told(&me, window, cx));
    }

    /// Meta's page as a restart keeps it.
    pub(super) fn meta_kept(&self, cx: &gpui::App) -> KeptMeta {
        let input = self.meta.input.read(cx);
        let kept = |text: &str, passages: &record_meta::Passages, notebook: &Option<String>| MetaDraft {
            text: text.to_owned(),
            passages: passages.clone(),
            notebook: notebook.clone(),
        };
        let mut unsent: Vec<MetaDraft> = self.meta.failed.iter().map(|d| kept(&d.question, &d.passages, &d.source)).collect();
        // (one on its way: nothing's left to send it, or to say whether it got there)
        let (sending, mut told) = self.meta.sending.clone().unzip();
        unsent.extend(sending);
        told.get_or_insert_default().extend(self.meta.told.iter().cloned());
        KeptMeta {
            chat: self.meta.chat(),
            about: self.meta.about.clone(),
            told: told.unwrap_or_default(),
            draft: kept(&input.value(), &self.meta.passages, &self.current),
            revert: self.meta.reverting.as_ref().map(|r| (r.uuid.clone(), kept(&r.draft, &self.meta.held, &self.current))),
            caret: input.cursor(),
            unsent,
            forms: self.meta_forms_kept(),
            // (restarted again before it was found: still there)
            read_at: self.meta.read_at.clone().or_else(|| self.meta.reading_at()),
        }
    }

    /// Meta's page as a restart kept it.
    pub(super) fn meta_come_back(&mut self, kept: &KeptMeta, window: &mut Window, cx: &mut Context<Self>) {
        self.meta.attach = kept.chat.is_some();
        *self.meta.link.chat.borrow_mut() = kept.chat.clone();
        self.meta.about = kept.about.clone();
        self.meta.told = kept.told.clone();
        self.meta.read_at = kept.read_at.clone();
        self.meta.failed = kept.unsent.iter().map(|d| Draft {
            question: d.text.clone(),
            passages: d.passages.clone(),
            marks: Default::default(),
            source: d.notebook.clone(),
        }).collect();
        self.meta.input.update(cx, |input, cx| {
            input.set_value(kept.draft.text.clone(), window, cx);
            input.set_cursor(caret_in(&kept.draft.text, kept.caret), window, cx);
        });
        self.meta.passages = kept.draft.passages.clone();
        self.meta.restored = true;
        if let Some((uuid, before)) = kept.revert.clone() {
            self.meta.reverting = Some(Reverting { uuid, draft: before.text, asked: false });
            self.meta.held = before.passages;
        }
        self.meta_forms_put(kept.forms.clone(), window, cx);
        self.meta_attach(cx);
    }

    /// The conversation from before a restart attached to with its tools, once its host's reached: gone meanwhile, the
    /// next message starts a new one.
    fn meta_attach(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self.meta.chat().filter(|_| self.meta.attach) else { return };
        let Some(client) = self.network.client(&chat.host) else { return };
        self.meta.attach = false;
        let (network, of) = (self.network.clone(), chat.clone());
        let (shown, copied) = (Arc::downgrade(&self.meta.shown), Arc::clone(&self.meta.copied));
        let task = bots_runtime().spawn(async move { client_core::opening::open_meta(&network, &client, &of, &shown, &copied).await });
        cx.spawn(async move |weak, cx| {
            let (attached, mut again) = (task.await, false);
            let _ = weak.update(cx, |this, cx| {
                if this.meta.chat().as_ref() != Some(&chat) {
                    return;
                }
                match attached {
                    Ok(Ok(())) => {}
                    Ok(Err(client_core::connection::Error::Refused { .. })) => drop(this.meta.link.chat.borrow_mut().take()),
                    // (its host went meanwhile, or is slow: again in a while)
                    _ => again = true,
                }
                this.meta_refresh(cx);
                cx.notify();
            });
            if !again {
                return;
            }
            cx.background_executor().timer(ATTACH_AGAIN).await;
            let _ = weak.update(cx, |this, cx| {
                if this.meta.chat().as_ref() == Some(&chat) {
                    this.meta.attach = true;
                    this.meta_attach(cx);
                }
            });
        })
        .detach();
    }

    /// Whether something's over the whole window: Settings, Kubernetes, Docker, Databases, the terminal or a dialog of
    /// ☰'s.
    fn covered(&self, cx: &gpui::App) -> bool {
        self.settings_open || self.app_dialog.is_some() || self.resource_open()
            || self.terminal.as_ref().is_some_and(|t| t.read(cx).over_window())
    }

    fn resource_open(&self) -> bool {
        use frontend_gpui::resources::{ResourcesHost as _, ResCore as _, Which};
        self.res_is_open(Which::Kube) || self.res_is_open(Which::Docker) || self.views().databases.is_some()
    }

    /// A notification of Meta's clicked: the window brought up with Meta shown. Kubernetes, Docker or Databases stays
    /// open over it: closing one stops the shells in it.
    pub(super) fn meta_open_told(me: &gpui::WeakEntity<Self>, window: gpui::AnyWindowHandle, cx: &mut gpui::App) {
        let _ = cx.update_window(window, |_, window, cx| {
            window.activate_window();
            let _ = me.update(cx, |this, cx| {
                (this.right_open, this.right_page) = (true, 0);
                (this.settings_open, this.app_dialog) = (false, None);
                frontend_gpui::large_view::LargeView::lightbox_close(this, window, cx);
                this.dialog_took = None;
                // (its programs go on)
                if let Some(terminal) = this.terminal.clone().filter(|t| t.read(cx).over_window()) {
                    terminal.update(cx, |t, cx| t.hide(cx));
                }
                if !this.resource_open() {
                    this.meta.input.update(cx, |input, cx| input.focus(window, cx));
                }
                cx.notify();
            });
        });
    }

    fn meta_run(&mut self, out: LinkOut, window: &mut Window, cx: &mut Context<Self>) {
        let network = self.network.clone();
        match out {
            LinkOut::Send { host, conn, line } => {
                bots_runtime().spawn(async move {
                    let _ = meta::send_line(&network, &host, conn, &line).await;
                });
            }
            LinkOut::Call { host, conn, id, tool, args } => {
                let result = match self.meta_call(&tool, args, window, cx) {
                    Ok(Ok(said)) => meta::text(said),
                    Err(why) => meta::error(why),
                    // (asked of the notebook's host: answered once it has)
                    Ok(Err(ask)) => return self.meta_ask(ask, id, host, conn, cx),
                };
                let line = meta::result_line(&id, &result);
                bots_runtime().spawn(async move {
                    let _ = meta::send_line(&network, &host, conn, &line).await;
                });
                cx.notify();
            }
        }
    }

    /// A call of Meta's run on the picked host's notebooks: what to answer it with now, or an edit to ask of the
    /// notebook's host (answered once it has).
    fn meta_call(&mut self, tool: &str, args: serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Result<Result<String, Ask>, String> {
        // (a host named that isn't the picked one: its notebooks aren't listed here)
        if let Some(named) = ["host", "from_host", "to_host"].iter().find_map(|k| args.get(*k)?.as_str()).filter(|h| !h.trim().is_empty()) {
            let picked = self.note_hosts().into_iter().find(|(k, _, _)| *k == self.store.host).map(|(_, n, _)| n).unwrap_or_default();
            if !named.trim().eq_ignore_ascii_case(&picked) {
                return Err(format!("{named}'s notebooks aren't listed here: pick it in Record's host list first (it's {picked} now)."));
            }
        }
        // (another host picked since the conversation began: its notebooks aren't the ones Meta was told of)
        if let Some(about) = self.meta.about.clone().filter(|h| *h != self.store.host) {
            let name = self.note_hosts().into_iter().find(|(k, _, _)| *k == about).map_or(about, |(_, n, _)| n);
            return Err(format!(
                "The user has picked another host since this conversation began: its notebooks aren't {name}'s. Ask them to pick {name} again, or to say clear for a new conversation about this one."
            ));
        }
        if matches!(tool, "open_form" | "fill_form") {
            return self.meta_form_call(tool, args, window, cx).map(Ok);
        }
        let action = format!("a{}", self.meta.actions + 1);
        let open = self.current.clone();
        let host = self.store.host.clone();
        let here = self.here();
        let ran = {
            let mut books: Vec<&mut client_core::record::store::Notebook> = self.hosted.books.iter_mut().collect();
            if here {
                books.extend(self.store.notebooks.iter_mut());
            }
            record_meta::run(tool, args, &mut books, self.meta.notebook.target(open.as_deref()), &action)?
        };
        // (a turn's changes undone as one; a new turn begins with the next message)
        match ran {
            Ran::Said(said) => Ok(Ok(said)),
            Ran::Pages(change, said) => {
                self.meta.actions += 1;
                self.meta.undone = false;
                let gone = gone_after(&change, |id, page| self.page_there(id, page));
                if self.current.as_ref().is_some_and(|id| change.before.contains_key(id)) {
                    self.meta_follow(&change.moved, &gone, cx);
                }
                self.meta.turn.push(Done::Pages { host, change });
                self.pages_changed_by_meta(cx);
                Ok(Ok(said))
            }
            Ran::Made(made, said) => {
                self.meta.actions += 1;
                self.meta.undone = false;
                let label = say("record_meta.made", &[("name", made.full_name().into())]);
                let id = made.id.clone();
                if here {
                    self.store.notebooks.insert(0, made);
                } else {
                    self.hosted.books.insert(0, made);
                }
                self.meta.turn.push(Done::Made { host, id, label });
                self.pages_changed_by_meta(cx);
                Ok(Ok(said))
            }
            Ran::Highlight(pages, said) => {
                self.meta.lit = pages;
                Ok(Ok(said))
            }
            Ran::Ask(ask) => {
                self.save_now();
                Ok(Err(ask))
            }
        }
    }

    /// An edit op asked of the open notebook's host; its answer said to Meta (edit_said, edits_said).
    fn meta_ask(&mut self, ask: Ask, id: meta::RpcId, host: String, conn: u64, cx: &mut Context<Self>) {
        use client_core::host_ask::call;
        use client_core::wire::types::{EditReply, EditsReply};
        let client = self.host_link().map(|(c, _)| c);
        let network = self.network.clone();
        let task = bots_runtime().spawn(async move {
            let said = match ask {
                Ask::Propose(q) => call::<_, EditReply>(client, &q).await.map(|r| record_meta::edit_said(&r.edit)),
                Ask::Revise(q) => call::<_, EditReply>(client, &q).await.map(|r| record_meta::edit_said(&r.edit)),
                Ask::Withdraw(q) => call::<_, EditReply>(client, &q).await.map(|r| record_meta::edit_said(&r.edit)),
                Ask::List(q) => call::<_, EditsReply>(client, &q).await.map(|r| record_meta::edits_said(&r.edits)),
            };
            let result = match said {
                Ok(said) => meta::text(said),
                Err(why) => meta::error(why),
            };
            let line = meta::result_line(&id, &result);
            let _ = meta::send_line(&network, &host, conn, &line).await;
        });
        cx.spawn(async move |weak, cx| {
            let _ = task.await;
            // (the edit shown on its page once the host's edits are read again)
            let _ = weak.update(cx, |this, cx| {
                this.read_once = false;
                cx.notify();
            });
        })
        .detach();
    }

    /// The pages Meta changed: saved (sent on to their host), the notes open set again from them.
    fn pages_changed_by_meta(&mut self, cx: &mut Context<Self>) {
        self.save_now();
        self.reread = true;
        cx.notify();
    }

    pub(super) fn page_marks(&self) -> std::collections::BTreeMap<String, record_meta::PageMark<'_>> {
        let Some(book) = self.notebook() else { return Default::default() };
        record_meta::page_marks(book, self.meta.turn.iter().filter_map(|done| match done {
            Done::Pages { host, change } if *host == self.store.host => Some(change),
            _ => None,
        }))
    }

    /// Whether this turn's changes are all on the host picked (Undo only then: another's aren't listed here).
    fn meta_undoable(&self) -> bool {
        self.meta.turn.iter().all(|d| match d {
            Done::Pages { host, .. } | Done::Made { host, .. } => *host == self.store.host,
        })
    }

    /// Whether a notebook (of the host picked) has a page.
    fn page_there(&self, id: &str, page: &str) -> bool {
        let nb = if self.hosted.has(id) { self.hosted.find(id) } else if self.here() { self.store.find(id) } else { None };
        nb.is_some_and(|n| n.pages.contains_key(page))
    }

    /// The notes open following what Meta did to the open notebook's pages: a page moved, its tab with it (renamed);
    /// a page gone, its tab closed; every note set again from its notebook, the one being typed in too.
    fn meta_follow(&mut self, moved: &std::collections::BTreeMap<String, String>, gone: &[String], cx: &mut Context<Self>) {
        let open = self.current.clone();
        for tab in &mut self.tabs {
            if let super::Tab::Note(n) = tab
                && let Some(now) = moved.get(&n.page)
                && open.as_deref().is_some_and(|id| self.store.find(id).or_else(|| self.hosted.find(id)).is_some_and(|b| b.pages.contains_key(now)))
            {
                n.page = now.clone();
            }
        }
        self.move_edits(moved);
        self.mark_edits();
        let open_pages: Vec<String> = self.notebook().map(|n| n.pages.keys().cloned().collect()).unwrap_or_default();
        self.tabs.retain(|t| !matches!(t, super::Tab::Deleted(name, _) if open_pages.contains(name)));
        self.tabs.retain(|t| !matches!(t, super::Tab::Note(n) if gone.contains(&n.page) && !open_pages.contains(&n.page)));
        self.selected = self.selected.min(self.tabs.len().saturating_sub(1));
        self.remember_reading(cx);
        self.reread = true;
        self.keep_open(cx);
    }

    /// This turn's changes undone, newest first (all on the host picked: meta_undoable).
    pub(super) fn meta_undo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.meta_undoable() {
            return;
        }
        let here = self.here();
        let labels: Vec<&str> = self.meta.turn.iter().map(Done::label).collect();
        self.meta.told.push(format!("(The user undid your changes: {}.)", labels.join("; ")));
        for done in std::mem::take(&mut self.meta.turn).into_iter().rev() {
            match done {
                Done::Pages { change, .. } => {
                    for id in change.before.keys() {
                        let nb = if self.hosted.has(id) { self.hosted.find_mut(id) } else if here { self.store.find_mut(id) } else { None };
                        if let Some(nb) = nb {
                            change.undo(nb);
                        }
                    }
                    // (moved back: each tab to its old name; a page added, gone again)
                    let back: std::collections::BTreeMap<String, String> =
                        change.moved.iter().map(|(old, new)| (new.clone(), old.clone())).collect();
                    let gone: Vec<String> = change
                        .before
                        .iter()
                        .flat_map(|(id, pages)| pages.iter().filter(|(_, was)| was.is_none()).map(move |(p, _)| (id.clone(), p.clone())))
                        .filter(|(id, p)| !self.page_there(id, p))
                        .map(|(_, p)| p)
                        .collect();
                    if self.current.as_ref().is_some_and(|id| change.before.contains_key(id)) {
                        self.meta_follow(&back, &gone, cx);
                    }
                }
                Done::Made { id, .. } => {
                    if self.current.as_deref() == Some(id.as_str()) {
                        self.show(None, window, cx);
                    }
                    if self.hosted.has(&id) {
                        self.hosted.delete(&id);
                    } else if here {
                        self.store.delete(&id);
                    }
                }
            }
        }
        self.meta.undone = true;
        self.pages_changed_by_meta(cx);
    }

    /// What's typed sent to Meta: its chat started with it (and what's open) the first time, else said to it.
    pub(super) fn meta_send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = client_core::markdown_box::to_markdown(&self.meta.input.read(cx).value()).trim().to_owned();
        if (text.is_empty() && self.meta.passages.label().is_none()) || self.meta.starting || revert::asked(&self.meta.reverting) {
            return;
        }
        let input = self.meta.input.clone();
        // ("clear": a new conversation, never sent)
        if matches!(text.to_lowercase().as_str(), "clear" | "/clear") {
            if let Some(chat) = self.meta.chat() {
                self.network.read(|app| client_core::meta::remember_limit(app, &chat));
            }
            input.update(cx, |i, cx| i.set_value("", window, cx));
            self.meta.marks.clear();
            self.meta.passages = Default::default();
            // (a revert not made: the box as it was before it)
            self.meta_cancel_revert(window, cx);
            self.meta.reverting = None;
            self.meta.own.clear();
            self.meta.sent.clear();
            self.meta.untold = false;
            self.meta.gone = None;
            self.meta.link.chat.borrow_mut().take();
            self.meta.put(Vec::new(), false);
            self.meta.talk = Default::default();
            (self.meta.shown, self.meta.copied) = Default::default();
            self.meta.read_at = None;
            self.meta.summaries.clear();
            self.meta.turn.clear();
            self.meta.undone = false;
            self.meta.about = None;
            self.meta.notebook = Default::default();
            self.meta.forms.clear();
            self.meta.told.clear();
            self.meta.lit.clear();
            self.meta.note = None;
            return cx.notify();
        }
        self.meta.note = None;
        self.meta.lit.clear();
        // (another model picked since that this conversation can't go on with: a new one)
        let chat = self.meta.chat().filter(|c| {
            self.network.read(|app| client_core::meta_settings::goes_on(&self.res_settings, app.session(c)))
        });
        let Some(host) = chat.as_ref().map(|c| c.host.clone()).or_else(|| self.own_host()) else {
            self.meta.note = Some(say("meta_prompt.host_away", &[("host", say("senders.local", &[]).as_str().into())]));
            return cx.notify();
        };
        if self.network.client(&host).is_none() {
            self.meta.note = Some(say("meta_prompt.host_away", &[("host", host.as_str().into())]));
            return cx.notify();
        }
        // (a revert waiting: made first, then this again)
        if let (Some(chat), Some(rev)) = (&chat, self.meta.reverting.as_mut()) {
            rev.asked = true;
            let uuid = rev.uuid.clone();
            return self.meta_commit_revert(chat.clone(), uuid, window, cx);
        }
        let start = if chat.is_none() {
            // (the pages' files' folder: made if no page has been written there yet, or the host refuses it)
            let pages = client_core::record::data_dir().join("pages");
            let _ = std::fs::create_dir_all(&pages);
            match record_meta::start(&self.res_settings, &pages.to_string_lossy(), String::new()) {
                Ok(start) => Some(start),
                Err(e) => {
                    self.meta.note = Some(e);
                    return cx.notify();
                }
            }
        } else {
            None
        };
        let page = self.meta.passages.page.clone();
        let file = match (page.as_deref(), self.current.clone()) {
            (Some(p), Some(id)) if self.here() && !self.hosted.has(&id) =>
                self.store.page_file(&id, p).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
            _ => String::new(),
        };
        let current = page.as_ref().and_then(|p| self.notebook()?.pages.get(p))
            .is_some_and(|body| self.meta.passages.picks.first().is_some_and(|s| body.contains(s)));
        self.meta.restored = false;
        let draft = Draft {
            question: text,
            passages: std::mem::take(&mut self.meta.passages),
            marks: std::mem::take(&mut self.meta.marks),
            source: self.current.clone(),
        };
        draft.marks.begin_frame();
        let sent = MetaDraft { text: draft.question.clone(), passages: draft.passages.clone(), notebook: draft.source.clone() };
        self.meta.sending = Some((sent, Vec::new()));
        input.update(cx, |i, cx| i.set_value("", window, cx));
        // Preserve the last turn until delivery succeeds. A new action
        // arriving before the acknowledgement belongs to the new turn.
        let (turn, undone) = (std::mem::take(&mut self.meta.turn), std::mem::take(&mut self.meta.undone));
        // (shown as said, and as being answered, from now: the names it goes with may still be on their way)
        self.meta.starting = true;
        let shown = record_meta::said_of(&draft.passages.message(&draft.question, &file, current, &[]));
        if start.is_some() {
            // (a revert waiting was in the last conversation, which is as it was)
            self.meta.reverting = None;
            self.meta.held = Default::default();
            self.meta.gone = None;
            self.meta.untold = false;
            self.meta.sent.clear();
            self.meta.about = Some(self.store.host.clone());
            self.meta.first_said = Some(shown);
            self.meta.read_back = false;
            self.meta.talk.again();
        } else {
            self.meta.push(ChatBlock::User(shown.clone()));
            self.meta.going = Some(shown);
        }
        let names = match &draft.passages {
            record_meta::Passages { chat: Some(chat), page: None, picks, .. } if !picks.is_empty() => self.project.names_of(chat),
            _ => Ok(Vec::new()),
        };
        // (what's said shown at the end, the reply followed as it comes)
        self.meta.list.set_follow_mode(gpui::FollowMode::Tail);
        self.meta.read_at = None;
        // (as it all is now: another notebook, host or chat may be picked before it's on its way)
        let same_host = self.meta.about.as_ref() == Some(&self.store.host);
        // (another host's notebooks open: told once it's back on this one's)
        let untold = same_host && std::mem::take(&mut self.meta.untold);
        let context = (start.is_some() || same_host && (untold || self.meta.notebook.changed(self.current.as_deref())))
            .then(|| self.meta_told());
        let sending = Sending { host, chat, start, draft, context, untold, turn, undone };
        match names {
            Ok(names) => {
                let text = sending.draft.passages.message(&sending.draft.question, &file, current, &names);
                self.meta_deliver(sending, text, window, cx);
            }
            Err(load) => {
                let host = self.own_host().unwrap_or_default();
                let names = cx.background_executor().spawn(async move { load.names(&host) });
                let late = cx.background_executor().timer(NAMES_WAIT);
                cx.spawn_in(window, async move |weak, cx| {
                    let names = match futures_util::future::select(names, late).await {
                        futures_util::future::Either::Left((names, _)) => names,
                        futures_util::future::Either::Right(_) => Vec::new(),
                    };
                    let _ = weak.update_in(cx, |this, window, cx| {
                        let text = sending.draft.passages.message(&sending.draft.question, &file, current, &names);
                        this.meta_deliver(sending, text, window, cx);
                    });
                })
                .detach();
            }
        }
        cx.notify();
    }

    /// A message taken out of the box handed to its host, with what Meta's told beside it: `text` is what it says.
    fn meta_deliver(&mut self, sending: Sending, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Sending { host, chat, mut start, draft, context, untold, turn, undone } = sending;
        let id = client_core::meta::new_id();
        self.meta.sent.insert(start.is_none().then(|| id.clone()), (draft.question.clone(), draft.passages.clone()));
        let previous_notebook = self.meta.notebook.clone();
        let mut outgoing = text;
        if let Some((full, brief)) = context {
            let prompt = self.network.read(|app| record_meta::first_message(&self.res_settings, app, &outgoing, &full, &brief));
            // If even the brief context did not fit, retry on the next message.
            if start.is_some() || prompt != outgoing {
                self.meta.notebook.sent(draft.source.clone());
            }
            match &mut start {
                Some(start) => start.prompt = Some(prompt),
                None => outgoing = prompt,
            }
        }
        let told = std::mem::take(&mut self.meta.told);
        if let Some((_, with)) = &mut self.meta.sending {
            with.clone_from(&told);
        }
        outgoing = meta::with_told(&outgoing, &told);
        let network = self.network.clone();
        let first = start.is_some();
        let task = bots_runtime().spawn(client_core::meta::say_to(network, host.clone(), Some(id), start, chat, outgoing));
        cx.spawn_in(window, async move |weak, cx| {
            let done = task.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.meta.starting = false;
                this.meta.sending = None;
                this.meta.going = None;
                if !matches!(&done, Ok(Ok(_))) {
                    this.meta_unsent(draft, window, cx);
                    // (it isn't said: it's in the box again)
                    if first { this.meta.first_said = None; }
                    this.meta.talk.again();
                    if this.meta.chat().is_none() { this.meta.put(Vec::new(), false); }
                    this.meta.notebook = previous_notebook;
                    this.meta.untold |= untold;
                    this.meta.told.splice(0..0, told);
                    if this.meta.turn.is_empty() {
                        this.meta.turn = turn;
                        this.meta.undone = undone;
                    }
                }
                match done {
                    Ok(Ok(Some(id))) => *this.meta.link.chat.borrow_mut() = Some(HostItem { host, id }),
                    Ok(Ok(None)) => {}
                    Ok(Err(e)) => this.meta.note = Some(meta::start_error(e)),
                    Err(e) => this.meta.note = Some(meta::start_error(e.to_string())),
                }
                this.meta_refresh(cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// A message that couldn't be sent put back in the box, or kept for Restore Question if there's something in it.
    fn meta_unsent(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        let free = self.meta.passages.label().is_none() && self.meta.input.read(cx).value().is_empty();
        if free && (draft.passages.page.is_none() || draft.source == self.current) {
            self.meta_put_back(draft, window, cx);
        } else {
            self.meta.failed.push(draft);
        }
    }

    fn meta_put_back(&mut self, draft: Draft, window: &mut Window, cx: &mut Context<Self>) {
        self.meta.restored = true;
        self.meta.marks = draft.marks;
        self.meta.passages = draft.passages;
        self.meta.input.update(cx, |i, cx| message_box::put_back(i, &draft.question, window, cx));
    }

    /// Whether a message of yours can be reverted now: not while Meta's answering, and not on Codex's models, whose
    /// program has no rewind.
    fn meta_can_revert(&self) -> bool {
        let Some(chat) = self.meta.chat() else { return false };
        !self.meta.starting && !revert::asked(&self.meta.reverting)
            && self.network.read(|app| app.session(&chat).is_some_and(|s| {
                !matches!(s.state, Some(SessionState::Working | SessionState::Waiting))
                    && client_core::models::runs_on(s.model.as_ref().and_then(Option::as_deref).unwrap_or_default()) != "codex"
            }))
    }

    /// ⟳ on a message of yours, as Baude's Meta's: it and what's after it hidden, what it said in the box and the
    /// passages it quoted with it (what was there kept for Esc). What its replies changed of the pages stays changed.
    pub(super) fn meta_revert(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(uuid), Some(ChatBlock::User(said))) = (self.meta.own.get(&index).cloned(), self.meta.blocks.get(index).map(|b| b.as_ref())) else { return };
        if !self.meta_can_revert() { return; }
        let first = self.meta.talk.is_first(&self.meta.own, &uuid);
        let sent = self.meta.sent.get(&Some(uuid.clone())).or_else(|| self.meta.sent.get(&None).filter(|_| first)).cloned();
        // (sent before Record was opened again: its quote as it reads)
        let (text, passages) = sent.unwrap_or_else(|| (said.clone(), Default::default()));
        let before = std::mem::replace(&mut self.meta.passages, passages);
        if self.meta.reverting.is_none() { self.meta.held = before; }
        self.meta.restored = true;
        self.meta.input.update(cx, |input, cx| {
            revert::begin(&mut self.meta.reverting, &uuid, input.value().to_string());
            message_box::put_back(input, &text, window, cx);
            input.focus(window, cx);
        });
        self.meta.list.remeasure();
        cx.notify();
    }

    /// Esc on a revert not sent: what it hid shown again, the box as it was, its quote too. false: none.
    pub(super) fn meta_cancel_revert(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(draft) = revert::cancel(&mut self.meta.reverting) else { return false };
        self.meta.passages = std::mem::take(&mut self.meta.held);
        self.meta.input.update(cx, |input, cx| input.set_value(draft, window, cx));
        self.meta.list.remeasure();
        cx.notify();
        true
    }

    /// Meta's agent asked to take the message and all after it back, the edits it proposed there with them (what
    /// it changed stays); then what's in the box is sent. If it won't, that's said, the revert still waiting.
    fn meta_commit_revert(&mut self, chat: HostItem, uuid: String, window: &mut Window, cx: &mut Context<Self>) {
        let (network, to, target) = (self.network.clone(), chat.clone(), uuid.clone());
        let task = bots_runtime().spawn(async move { revert::rewind(&network, &to, &target).await });
        cx.spawn_in(window, async move |weak, cx| {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update_in(cx, |this, window, cx| {
                if this.meta.chat().as_ref() != Some(&chat) {
                    this.meta.reverting.take_if(|r| r.uuid == uuid);
                    return cx.notify();
                }
                if let Err(why) = done {
                    if let Some(rev) = this.meta.reverting.as_mut() { rev.asked = false; }
                    this.meta.note = Some(say("chat_turns.couldnt_revert", &[("why", why.into())]));
                    return cx.notify();
                }
                this.meta.reverting = None;
                this.meta.held = Default::default();
                if let Some(from) = this.meta.own.iter().find(|(_, u)| **u == uuid).map(|(i, _)| *i) {
                    this.meta.untold |= this.meta.talk.is_first(&this.meta.own, &uuid);
                    this.meta.gone = Some(revert::Gone::of(uuid, &this.meta.blocks, from));
                    let mut kept = this.meta.blocks.to_vec();
                    let gone = kept.split_off(from.min(kept.len()));
                    this.meta.own.retain(|i, _| *i < from);
                    this.meta.put(kept, false);
                    // (one proposed before it and only revised since stays)
                    let ids = record_meta::EditCards::for_blocks(&gone).proposed().map(str::to_owned).collect();
                    this.take_back_edits(ids, window, cx);
                }
                this.meta_send(window, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// ⌘F in Meta: its bar opened.
    pub(super) fn meta_find(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Entity<ChatFind> {
        let selected = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx).map(|(_, text)| text);
        let find = ChatFind::open(self.meta.find.as_ref(), Scroller::List(self.meta.list.clone()), selected, window, cx, |this: &mut Self, _| this.meta.find = None);
        self.meta.find = Some(find.clone());
        find
    }

    /// What Meta's told of where you are: the notebook open (its pages, the chat read's folder), or the notebooks
    /// there are.
    fn meta_told(&mut self) -> (String, String) {
        let host = self
            .note_hosts()
            .into_iter()
            .find(|(k, _, _)| *k == self.store.host)
            .map(|(_, n, _)| n)
            .unwrap_or_else(|| HERE_HOST.to_owned());
        // (another chat just picked, its folder still being looked up: as its transcript has it)
        let folder = self.project.folder.clone().or_else(|| {
            self.chat_read().filter(|c| self.project.loading && !c.cwd.is_empty()).map(|c| c.cwd.clone())
        });
        let folder = folder.as_deref().ok_or("no chat is read beside the notes");
        let here = self.here();
        let id = self.current.clone();
        let files: std::collections::BTreeMap<String, String> = match (&id, here) {
            (Some(id), true) if !self.hosted.has(id) => {
                let pages: Vec<String> = self.store.find(id).map(|n| n.pages.keys().cloned().collect()).unwrap_or_default();
                pages
                    .into_iter()
                    .filter_map(|p| Some((p.clone(), self.store.page_file(id, &p)?.to_string_lossy().into_owned())))
                    .collect()
            }
            _ => Default::default(),
        };
        let file_of = |page: &str| files.get(page).cloned().unwrap_or_default();
        match self.notebook() {
            Some(n) => record_meta::notebook_said(&host, n, file_of, folder),
            None => {
                let books: Vec<&client_core::record::store::Notebook> =
                    self.hosted.books.iter().chain(here.then_some(&self.store.notebooks).into_iter().flatten()).collect();
                record_meta::none_open_said(&host, &books)
            }
        }
    }

    /// What's come of Meta's conversation taken in: whether what's shown of it changed.
    fn meta_refresh(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(chat) = self.meta.chat() else {
            // (a new conversation's first message shown at once, while it's started and till its transcript's there)
            let Some(first) = self.meta.first_said.clone().filter(|_| self.meta.blocks.is_empty()) else { return false };
            self.meta.push(ChatBlock::User(first));
            return true;
        };
        if let Some(reading) = self.meta.talk.read(&self.network, &chat, record_meta::said_of) {
            talk_list::read_apart(reading, cx, |this, read, cx| {
                this.meta.talk.come(read);
                this.meta_refresh(cx);
            });
        }
        let Some(front) = self.meta.talk.changed() else { return false };
        let client_core::meta_talk::Shown { mut blocks, own } =
            self.meta.talk.shown(&mut self.meta.first_said, &mut self.meta.gone, &self.meta.blocks, false);
        let over = self.meta.talk.history().is_some_and(|history| history.ended > 0);
        if over && self.meta.first_said.is_some() && !std::mem::replace(&mut self.meta.read_back, true) {
            let network = self.network.clone();
            drop(bots_runtime().spawn(async move { revert::read_on(&network, &chat, "\"user\"").await }));
        }
        // (it may be there before its host says it has it)
        if let Some(going) = &self.meta.going
            && !blocks.iter().rev().find_map(|b| match b.as_ref() { ChatBlock::User(t) => Some(t), _ => None }).is_some_and(|t| t.trim() == going.trim())
        {
            blocks.push(Arc::new(ChatBlock::User(going.clone())));
        }
        self.meta.own = own;
        self.meta.put(blocks, front);
        self.meta.read_there();
        true
    }

    /// The page before what's held asked for.
    fn meta_older(&mut self, cx: &mut Context<Self>) {
        let (network, find) = (self.network.clone(), self.meta.find.clone());
        let earlier = self.meta.talk.earlier(&network);
        talk_list::ask_earlier(earlier, find.as_ref(), &network, bots_runtime().handle(), cx, |this, item, came| {
            this.meta.talk.earlier_came(item, came);
        });
    }

    /// A call's card, for one that has one: a form that's done, an edit.
    fn meta_call_card(&self, call: &client_core::history::ToolCall, edits: &record_meta::EditCards, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let form = client_core::meta_forms::opened_by(call).and_then(|id| self.meta_form_done_card(id, cx));
        form.or_else(|| self.meta_edit_card(call, edits, cx))
    }

    fn meta_edit_card(&self, call: &client_core::history::ToolCall, edits: &record_meta::EditCards, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let card = edits.read(call, &self.edits)?;
        let theme = cx.theme().clone();
        let mut header = div().flex().items_center().gap(px(4.)).px(px(8.)).py(px(5.))
            .child(div().flex_1().min_w_0().truncate().child(card.page));
        if let Some(edit) = self.edits.iter().find(|e| Some(&e.id) == card.pending.as_ref()) {
            header = header.child(self.decision_buttons(edit, &call.id, px(self.body * self.reading_zoom() * 1.55), cx));
        }
        let mut block = div().flex().flex_col().w_full().min_w_0().rounded(px(7.)).overflow_hidden()
            .border_1().border_color(theme.border).text_sm().child(header);
        for (lines, sign, token, color) in [
            (card.hunk.old, "−", "diff.removed-line", theme.danger),
            (card.hunk.new, "+", "diff.added-line", theme.success),
        ] {
            let bg = frontend_gpui::theme::token_or(token, color.opacity(0.22), cx);
            for line in lines {
                block = block.child(div().w_full().px(px(8.)).py(px(2.)).bg(bg).child(format!("{sign} {line}")));
            }
        }
        if card.hunk.more > 0 {
            block = block.child(quiet(&theme, say("tool_calls.more_lines", &[("n", (card.hunk.more as i64).into())])));
        }
        Some(block.into_any_element())
    }

    /// Meta's box, as Baude's: the passages quoted over what's written, its + and its send button (stop while it's
    /// answering) over the corner.
    fn meta_box(&mut self, size: gpui::Pixels, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let (side, _) = composer_corner::sizes(cx);
        let button = |id: &'static str| div().id(id).size(px(side)).flex_shrink_0()
            .flex().items_center().justify_center().rounded(px(8.)).cursor_pointer();
        let plus = button("meta-files")
            .hover(|s| s.bg(theme.foreground.opacity(0.1)))
            .child(ui::tinted("adwaita/list-add-symbolic.svg", theme.foreground))
            .on_click(cx.listener(|_, _, window, cx| {
                let paths = cx.prompt_for_paths(gpui::PathPromptOptions { files: true, directories: false, multiple: true, prompt: None });
                cx.spawn_in(window, async move |weak, cx| {
                    if let Ok(Ok(Some(paths))) = paths.await {
                        let _ = weak.update_in(cx, |this, window, cx| {
                            this.meta.input.update(cx, |input, cx| message_box::name_files(input, &paths, window, cx));
                        });
                    }
                }).detach();
            }));
        let answering = self.meta_answering();
        let written = !self.meta.input.read(cx).value().trim().is_empty() || self.meta.passages.label().is_some();
        let send = (written && answering.is_none()).then(|| {
            button("meta-send")
                .bg(theme.foreground.opacity(0.1))
                .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                .child(ui::tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(|this, _, window, cx| this.meta_send(window, cx)))
        });
        let stop = answering.map(|chat| {
            button("meta-stop")
                .bg(theme.danger.opacity(0.22))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("composer.stop", &[])).build(window, cx))
                .child(ui::tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger))
                .on_click(cx.listener(move |this, _, _, _| this.meta_stop(&chat)))
        });
        let line = size * 1.4;
        let corner = Corner::default().line(line).button(Some(plus)).button(send).button(stop);
        // (one line as tall as its buttons, so they're centred on it at any text size)
        let inset = ((px(side) - line) / 2.).max(px(0.));
        let input = Input::new(&self.meta.input).text_size(size).line_height(line).appearance(false).px(px(0.)).py(inset);
        let text = message_box::keys(div().w_full().min_w_0(), &self.meta.input, |this: &mut Self, window, cx| this.meta_send(window, cx), cx)
            .child(corner.wrap(input, px(0.), cx));
        let quoted = self.meta.passages.label().map(|label| {
            div().pt(px(4.)).pb(px(4.)).flex().gap(px(6.)).items_start()
                .child(div().flex_1().min_w_0().border_l(px(theme.quote_width)).border_color(theme.foreground.opacity(theme.quote_rule_opacity))
                    .pl(px(theme.quote_padding)).text_size(size).line_height(line).text_color(theme.muted_foreground).line_clamp(3).text_ellipsis().child(label))
                .child(Button::new("remove-meta-passage").ghost().small()
                    .icon(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg"))
                    .tooltip(say("record_meta.drop_quote", &[]))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.meta.marks.clear();
                        this.meta.passages = Default::default();
                        this.meta.input.update(cx, |i, cx| i.focus(window, cx));
                        cx.notify();
                    })))
        });
        div().relative().w_full().flex().flex_col().pl(px(10.)).pr(px(4.)).py(px(4.))
            .rounded(px(frontend_gpui::theme::number_or("radius.composer", 12., cx)))
            .border_1()
            .border_color(frontend_gpui::theme::token_or("baude.rule", theme.input, cx))
            .bg(frontend_gpui::theme::token_or("baude.meta-composer", theme.muted, cx))
            .children(quoted)
            .child(text)
            .child(corner.over(cx))
            .into_any_element()
    }

    /// Meta's conversation, while it's answering.
    fn meta_answering(&self) -> Option<HostItem> {
        self.meta.chat().filter(|chat| self.network.read(|app| app.session(chat).is_some_and(|s| s.state == Some(SessionState::Working))))
    }

    /// Esc in Meta: its answer stopped, if one's coming.
    pub(super) fn meta_escape(&mut self) -> bool {
        self.meta_answering().inspect(|chat| self.meta_stop(chat)).is_some()
    }

    /// Meta's answer stopped where it is.
    fn meta_stop(&self, chat: &HostItem) {
        let Some(client) = self.network.client(&chat.host) else { return };
        let id = chat.id.clone();
        drop(bots_runtime().spawn(async move { client.control(&id, &client_core::chat::ControlRequest::Interrupt).await }));
    }

    /// A row of Meta's conversation, one that shows something. reverts: your messages can be reverted now.
    fn meta_row(&mut self, i: usize, block: &ChatBlock, reverts: bool, reading_size: gpui::Pixels, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let theme = cx.theme().clone();
        let edits = Rc::clone(&self.meta.edits);
        let id = gpui::ElementId::NamedInteger("meta-said".into(), self.meta.keys.get(i).copied().unwrap_or(i) as u64);
        Some(match block {
            ChatBlock::User(text) => {
                let fill = theme.foreground.opacity(0.06);
                let bubble = |button: Option<gpui::AnyElement>, window: &mut Window, cx: &mut gpui::App| {
                    div().flex().justify_end().items_end().gap(px(6.)).children(button).child(
                        div().max_w(px(280.)).px_3().py_2().rounded(px(14.)).bg(fill)
                            .child(TextView::markdown(id, text.clone(), window, cx).selectable(true)),
                    ).into_any_element()
                };
                match self.meta.own.get(&i).filter(|_| reverts) {
                    Some(uuid) => {
                        let weak = cx.entity().downgrade();
                        let revert = move |window: &mut Window, cx: &mut gpui::App| {
                            let _ = weak.update(cx, |this, cx| this.meta_revert(i, window, cx));
                        };
                        frontend_gpui::own_turn::own_turn(format!("meta-turn-{uuid}").into(), f32::from(reading_size), revert, window, cx,
                            |button, window, cx| bubble(Some(button), window, cx))
                    }
                    None => bubble(None, window, cx),
                }
            }
            ChatBlock::Reply(text) => {
                div().py_1().child(TextView::markdown(id, text.clone(), window, cx).selectable(true)).into_any_element()
            }
            ChatBlock::Tool(call) => self.meta_call_card(call, &edits, cx).unwrap_or_else(|| quiet(&theme, tool_line(call))),
            ChatBlock::Tools(run) => {
                let mut group = div().flex().flex_col().gap(px(6.));
                let mut names = Vec::new();
                for call in run.calls() {
                    if let Some(card) = self.meta_call_card(call, &edits, cx) {
                        if !names.is_empty() {
                            group = group.child(quiet(&theme, client_core::history::tools_said(&names)));
                            names.clear();
                        }
                        group = group.child(card);
                    } else {
                        names.push(call.name.clone());
                    }
                }
                if !names.is_empty() {
                    group = group.child(quiet(&theme, client_core::history::tools_said(&names)));
                }
                group.into_any_element()
            }
            ChatBlock::ApiError(text) => div().text_sm().text_color(theme.danger).child(gpui_kit::text::findable(id, text.clone())).into_any_element(),
            ChatBlock::Compaction(compaction) => {
                let key = chat_marks::compaction_key(compaction);
                let open = self.meta.summaries.contains(&key);
                let body = f32::from(reading_size);
                let summary = compaction.summary.as_ref().filter(|s| !s.is_empty()).map(|summary| {
                    let said = open.then(|| TextView::markdown(id, summary.clone(), window, cx).selectable(true).into_any_element());
                    let (me, toggled) = (cx.entity().downgrade(), key.clone());
                    let toggle = move |_: &mut Window, cx: &mut gpui::App| {
                        let _ = me.update(cx, |this, cx| this.meta_summary_toggled(toggled.clone(), i, cx));
                    };
                    chat_marks::folded_summary(format!("meta-summary:{key}"), compaction, said, body, toggle, cx)
                });
                let open = (open && summary.is_some()).then_some(key);
                // (its row, for its pinned heading to go back to)
                chat_marks::compact_mark(i, compaction, summary, open, body, cx).into_any_element()
            }
            _ => return None,
        })
    }

    /// The compaction's summary at row i opened, or folded. (Opened, its row stays where it is: its growth isn't new
    /// text, to be followed.)
    fn meta_summary_toggled(&mut self, key: String, i: usize, cx: &mut Context<Self>) {
        if !self.meta.summaries.remove(&key) {
            self.meta.summaries.insert(key);
            self.meta.list.pause_following_tail();
        }
        self.meta.list.remeasure_items(i..i + 1);
        cx.notify();
    }

    /// Meta's page: the conversation, this turn's changes with Undo, why a send failed, the box.
    pub(super) fn meta_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        self.meta_refresh(cx);
        let theme = cx.theme().clone();
        let reading_size = px(self.body * self.reading_zoom());
        if self.meta.measured != reading_size {
            self.meta.measured = reading_size;
            self.meta.list.remeasure();
        }
        let find = self.meta.find.clone();
        let (blocks, hidden, earlier) = (Rc::clone(&self.meta.blocks), self.meta.hidden_from(), self.meta.talk.has_earlier());
        // (its new rows' heights are known once they've been laid out)
        if std::mem::take(&mut self.meta.unmeasured) {
            cx.on_next_frame(window, |_, _, cx| cx.notify());
        } else if earlier && (self.meta.looks_further() || talk_list::wants_earlier(&self.meta.list, find.as_ref(), cx)) {
            self.meta_older(cx);
        }
        if let Some(find) = &find {
            // (what's drawn of each: your messages and its replies as text, an error; its calls' lines aren't looked in)
            let said = blocks.iter().enumerate().map(|(i, block)| match block.as_ref() {
                _ if hidden.is_some_and(|from| i >= from) => "".into(),
                ChatBlock::User(t) | ChatBlock::Reply(t) | ChatBlock::ApiError(t) => t.as_str().into(),
                // (a compaction's summary, while it's open)
                ChatBlock::Compaction(c) if self.meta.summaries.contains(&chat_marks::compaction_key(c)) => {
                    c.summary.as_deref().unwrap_or_default().into()
                }
                _ => "".into(),
            });
            find.update(cx, |find, cx| find.read(Scroller::List(self.meta.list.clone()), said, earlier, window, cx));
        }
        let working = self.meta.starting || self.meta_answering().is_some();
        let (me, last, reverts) = (cx.entity().downgrade(), blocks.len().saturating_sub(1), self.meta_can_revert());
        let (marks, dots) = (find.clone(), theme.clone());
        let conversation = gpui::list(self.meta.list.clone(), move |i, window, cx| {
            let said = blocks.get(i).filter(|_| hidden.is_none_or(|from| i < from)).and_then(|block| {
                let row = me.update(cx, |this, cx| this.meta_row(i, block, reverts, reading_size, window, cx)).ok()??;
                Some(match &marks {
                    Some(find) => find.read(cx).mark(i, row, cx),
                    None => row,
                })
            });
            let dots = (working && i == last).then(|| quiet(&dots, "•••".to_owned()));
            div().w_full().flex().flex_col()
                .px(px(12.))
                .text_size(reading_size).line_height(reading_size * 1.4)
                .children(said.into_iter().chain(dots).map(|row| div().w_full().flex().flex_col().pb(px(8.)).child(row)))
                .into_any_element()
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .pt(px(8.));
        // (nothing of it held yet, and answering)
        let alone = (working && self.meta.blocks.is_empty())
            .then(|| div().flex_none().px(px(12.)).pt(px(8.)).text_size(reading_size).child(quiet(&theme, "•••".to_owned())));
        // (an open summary's heading kept in view while it's read; folded from there: its mark at the top)
        let weak = cx.entity().downgrade();
        // (on what the panel's painted: side_pages::panel)
        let ground = if self.skin.scened() && self.skin.look.glass.is_some() { theme.list } else { theme.background };
        let conversation = chat_marks::pinned(conversation.into_any_element(), ground, f32::from(reading_size), move |open, _, cx| {
            let _ = weak.update(cx, |this, cx| {
                this.meta.summaries.remove(&open.key);
                if open.index < this.meta.list.item_count() {
                    this.meta.list.pause_following_tail();
                    this.meta.list.remeasure_items(open.index..open.index + 1);
                    this.meta.list.scroll_to(ListOffset { item_ix: open.index, offset_in_item: px(0.) });
                }
                cx.notify();
            });
        })
        .flex_1()
        .min_h_0()
        .w_full();
        // (one Keep and Undo for the whole turn, including changes to several pages)
        let changes = (!self.meta.turn.is_empty() || self.meta.undone).then(|| {
            let said = if self.meta.undone {
                "Undone.".to_owned()
            } else {
                self.meta.turn.iter().map(Done::label).collect::<Vec<_>>().join(" · ")
            };
            div()
                .mx(px(10.))
                .px(px(10.))
                .py(px(6.))
                .rounded(px(8.))
                .bg(theme.foreground.opacity(0.05))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(div().flex_1().min_w_0().text_sm().child(said))
                .when(!self.meta.undone, |el| {
                    el.child(
                        Button::new("meta-keep")
                            .ghost()
                            .small()
                            .label(say("meta.keep", &[]))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.meta.turn.clear();
                                cx.notify();
                            })),
                    )
                })
                .when(!self.meta.undone && self.meta_undoable(), |el| {
                    el.child(
                        Button::new("meta-undo")
                            .ghost()
                            .small()
                            .label(say("common.undo", &[]))
                            .on_click(cx.listener(|this, _, window, cx| this.meta_undo(window, cx))),
                    )
                })
        });
        let forms = self.meta_forms_pinned(cx);
        let note = self.meta.note.clone().map(|n| div().px(px(12.)).text_sm().text_color(theme.danger).child(n));
        div()
            .size_full()
            .track_focus(&self.meta.focus)
            .flex()
            .flex_col()
            .children(find)
            .children(alone)
            .child(conversation)
            .children(changes)
            .children(note)
            // (the forms Meta brought up and still open, over its box; as tall as there's room for)
            .children((!forms.is_empty()).then(|| {
                div().id("meta-forms").flex_none().max_h(gpui::relative(0.6)).overflow_y_scroll().px(px(10.)).pt(px(6.)).text_size(reading_size).children(forms)
            }))
            .when(!self.edits.is_empty(), |el| {
                let count = self.edits.len();
                let label = if count == 1 { say("edit_review.one_pending",&[]) }
                    else { say("edit_review.many_pending",&[("n",(count as i64).into())]) };
                let mut bar = div().flex().flex_none().items_center().px(px(12.)).pt(px(4.))
                    .child(div().flex_1().text_sm().text_color(theme.muted_foreground).child(label));
                for (forward, tip, path) in [
                    (false,"edit_review.previous","adwaita/go-up-symbolic.svg"),
                    (true,"edit_review.next","adwaita/go-down-symbolic.svg"),
                ] {
                    bar = bar.child(Button::new(tip).ghost().small().rounded_full()
                        .tooltip(say(tip,&[])).icon(gpui_kit::Icon::empty().path(path))
                        .on_click(cx.listener(move |this,_,w,c| this.step_edit(forward,w,c))));
                }
                el.child(bar)
            })
            .when_some(self.meta.failed.iter().rposition(|d| d.passages.page.is_none() || d.source == self.current), |el, ix| {
                el.child(Button::new("recover-question").ghost().small()
                    .label(say("record_meta.restore_question", &[]))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if ix >= this.meta.failed.len() { return; }
                        let draft = this.meta.failed.remove(ix);
                        let question = this.meta.input.read(cx).value().to_string();
                        if !question.is_empty() || !this.meta.passages.picks.is_empty() {
                            this.meta.failed.push(Draft {
                                question,
                                passages: std::mem::take(&mut this.meta.passages),
                                marks: std::mem::take(&mut this.meta.marks),
                                source: this.current.clone(),
                            });
                        }
                        this.meta_put_back(draft, window, cx);
                        this.meta.input.update(cx, |i, cx| i.focus(window, cx));
                        cx.notify();
                    })))
            })
            .when(self.meta.passages.limited, |el| el.child(quiet(&theme, say("record_meta.quote_limit", &[]))))
            .child(div().flex_none().p(px(10.)).child(self.meta_box(reading_size, cx)))
            .into_any_element()
    }
}

impl Record {
    /// The picked host's notebooks.
    fn meta_books(&self) -> Vec<&client_core::record::store::Notebook> {
        self.hosted.books.iter().chain(self.here().then_some(&self.store.notebooks).into_iter().flatten()).collect()
    }

    fn meta_form_call(&mut self, tool: &str, args: serde_json::Value, window: &mut Window, cx: &mut Context<Self>) -> Result<String, String> {
        let a: client_core::meta_forms::Call = serde_json::from_value(args).map_err(|e| format!("Its arguments: {e}"))?;
        let given = client_core::meta_forms::given(&a.values);
        if tool == "fill_form" {
            let (name, values) = self.meta_form_fill(a.id.trim(), &given, window, cx)?;
            return Ok(client_core::meta_forms::filled_said(self.form_wrong(&name, &values).as_deref()));
        }
        let (id, name) = (client_core::meta_forms::new_id(), a.form.trim());
        let values = self.meta_form_open(&id, name, &given, window, cx)?;
        let form = self.form_of(name, &values).ok_or_else(|| format!("No form {name}"))?;
        Ok(client_core::meta_forms::opened_said(&id, &form, &values, self.form_wrong(name, &values).as_deref()))
    }

    /// A tool of Meta's run as its call is (a scene's: no agent asks for it), what it answers said on stderr; submit,
    /// the user's press on the form that's up.
    #[cfg(feature = "snapshot")]
    pub(super) fn meta_tool_scene(&mut self, tool: &str, args: &str, window: &mut Window, cx: &mut Context<Self>) {
        (self.right_open, self.right_page) = (true, 0);
        if tool == "submit" {
            if let Some(id) = self.meta.forms.iter().rev().find(|f| f.over.is_none()).map(|f| f.id.clone()) {
                self.meta_form_submit(&id, window, cx);
                eprintln!("submit: {:?}, told {:?}", self.meta.forms.iter().find(|f| f.id == id).map(|f| (&f.over, &f.problem)), self.meta.told);
            }
            return;
        }
        self.meta.notebook.sent(self.current.clone());
        let said = self.meta_call(tool, serde_json::from_str(args).unwrap_or_default(), window, cx);
        eprintln!("{tool}: {}", match said {
            Ok(Ok(said)) => said,
            Ok(Err(_)) => "(asked of the notebook's host)".into(),
            Err(why) => format!("refused: {why}"),
        });
    }
}

impl MetaFormsHost for Record {
    fn forms(&self) -> &Vec<MetaForm> {
        &self.meta.forms
    }

    fn forms_mut(&mut self) -> &mut Vec<MetaForm> {
        &mut self.meta.forms
    }

    fn form_of(&self, name: &str, values: &Values) -> Option<Form> {
        record_meta::form(name, values, &self.meta_books())
    }

    fn form_opened(&self, name: &str, given: &Values) -> Result<Values, String> {
        record_meta::form_opened(name, given, &self.store.host, self.meta.notebook.target(self.current.as_deref()), &self.meta_books())
    }

    fn form_settled(&self, name: &str, values: &Values) -> Values {
        client_core::meta_forms::settled(values, |v| self.form_of(name, v))
    }

    fn form_wrong(&self, name: &str, values: &Values) -> Option<String> {
        record_meta::form_makes(name, values, &self.store.host, &self.meta_books()).err()
    }

    fn form_submit(&mut self, _id: &str, name: &str, values: &Values, window: &mut Window, cx: &mut Context<Self>) -> Result<Option<String>, String> {
        let made = match record_meta::form_makes(name, values, &self.store.host, &self.meta_books())? {
            Making::Page { notebook, page, text } => {
                let here = self.here();
                let book = if self.hosted.has(&notebook) { self.hosted.find_mut(&notebook) } else if here { self.store.find_mut(&notebook) } else { None };
                record_meta::add_page(book.ok_or_else(|| say("record_meta.book_gone", &[]))?, &page, &text)?;
                if self.current.as_deref() == Some(notebook.as_str()) {
                    // (the page there but empty, and open: its box takes the text)
                    self.reread = true;
                    self.open_note(&page, true, window, cx);
                }
                page
            }
            Making::Notebook(name) => {
                let book = record_meta::made_book(&name);
                let id = book.id.clone();
                let books = if self.here() { &mut self.store.notebooks } else { &mut self.hosted.books };
                books.insert(0, book);
                self.show(Some(&id), window, cx);
                name
            }
        };
        self.pages_changed_by_meta(cx);
        Ok(Some(say("record_meta.made", &[("name", made.as_str().into())])))
    }

    fn form_over(&mut self, told: String, _cx: &mut Context<Self>) {
        self.meta.told.push(told);
    }
}

/// A quiet line of the conversation (a tool call, its thinking).
fn quiet(theme: &gpui_kit::Theme, text: String) -> gpui::AnyElement {
    div().text_sm().text_color(theme.muted_foreground).child(text).into_any_element()
}

/// A tool call as one line: what it's for, or its name.
fn tool_line(call: &client_core::history::ToolCall) -> String {
    if call.description.is_empty() { call.name.clone() } else { call.description.clone() }
}

/// The pages a change left gone (in the notebooks it changed): deleted, or moved away, by its own test of what's there.
fn gone_after(change: &PagesChange, there: impl Fn(&str, &str) -> bool) -> Vec<String> {
    change
        .before
        .iter()
        .flat_map(|(id, pages)| pages.keys().map(move |p| (id.as_str(), p.as_str())))
        .filter(|(id, p)| !there(id, p))
        .map(|(_, p)| p.to_owned())
        .collect()
}

#[cfg(feature = "snapshot")]
impl Record {
    pub(super) fn decision_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::wire::types::{Edit, EditStatus};
        assert!(std::path::Path::new(&std::env::var("RECORD_DATA").unwrap()).join(".decisions").is_file());
        let id = self.store.add("Field notebook");
        let book = self.store.find_mut(&id).unwrap();
        book.pages.insert("Archive".into(), "The previous trail crosses the old bridge.".into());
        book.pages.insert("Route".into(), "Meet at the station on Tuesday morning.

Bring a map and a compass.

The ferry leaves at eight.".into());
        let changes = [
            record_meta::add_page(book, "Weather", "Overcast").unwrap(),
            record_meta::edit_page(book, "Route", "eight", "nine").unwrap(),
            record_meta::delete_page(book, "Archive").unwrap(),
        ];
        self.show(Some(&id), window, cx);
        self.open_note("Route", true, window, cx);
        self.meta.turn = changes.into_iter().map(|change| Done::Pages { host: self.store.host.clone(), change }).collect();
        self.edits = [("Tuesday", "Wednesday"), ("a map", "two maps")].into_iter().map(|(old, new)| Edit {
            id: old.into(), notebook: id.clone(), page: "Route".into(), old: old.into(), new: new.into(),
            status: EditStatus::Pending, ..Default::default()
        }).collect();
        let mode = std::env::var("REVIEW_CASE").unwrap_or_else(|_| "page".into());
        if matches!(mode.as_str(), "long" | "unmatched") {
            self.edits[0].new = "The later train crosses the river after the evening service. ".repeat(5);
            self.edits[1].old = "no longer on this page".into();
        }
        let mut fixture = None;
        match mode.as_str() {
            "two" => fixture = Some(format!("Meet on Tuesday. {}Bring a map before the next inspection. {}", "Leave time for the walk to the station. ".repeat(4), "Follow the blue trail by the water. ".repeat(7))),
            "down"|"newline"|"quote" => {
                fixture = Some("First line\n> Tuesday\n| Station | Count |\n| --- | --- |\n| North | 12 |\n\nBring a map.".into());
                self.edits[0].old = "> Tuesday\n".into();
                self.edits[0].new = if mode == "newline" { "> Tuesday\n> Wednesday\n" } else { "> Wednesday\n" }.into();
            }
            "list" => {
                fixture = Some("- Tuesday\n- Bring a map".into());
                self.edits[0].old = "- Tuesday".into();
                self.edits[0].new = "- Wednesday".into();
            }
            "duplicate" => fixture = Some("Tuesday\nBring a map\nTuesday".into()),
            _ => {}
        }
        if let Some(value) = fixture {
            self.notebook_mut().unwrap().pages.insert("Route".into(),value.clone());
            let Some(super::Tab::Note(n))=self.tabs.get(self.selected) else { panic!() };
            if mode=="list" { n.text.update(cx,|i,c|i.set_value(value,window,c)); }
            else { self.reread_notes(window,cx); }
        }
        if mode == "table" {
            let value = "Readings\n\n| Site | Count |\n| --- | --- |\n| **Tuesday** | 4 |\n\nBring a map.";
            self.notebook_mut().unwrap().pages.insert("Route".into(),value.into());
            self.reread_notes(window,cx);
        }
        if matches!(mode.as_str(), "meta" | "card") {
            self.sample_edits();
            self.edits[0].id = "e1".into();
            self.edits[0].by = Some("Morgan".into());
        }
        self.mark_edits();
        if mode == "rename" {
            let Some(super::Tab::Note(n)) = self.tabs.get(self.selected) else { panic!() };
            let title = n.title.clone();
            title.update(cx,|t,c|t.set_value("Walk",window,c));
            self.rename_from_title("Route","Walk",title,window,cx);
            assert!(self.edits.iter().all(|edit| edit.page=="Walk"));
        }
        self.check_decisions(mode,window,cx);
        cx.notify();
    }
}
