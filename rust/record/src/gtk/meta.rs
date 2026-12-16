//! Meta in Record's right panel (recordchat.RecordChat; GPUI's meta_panel): your conversation with it, whichever
//! notebook's open. Its chat runs on this machine's host with Record's tools relayed back here (client_core::meta's
//! Link, answering client_core::record::meta's tools); what it changes of the pages is changed at once and undone a
//! turn at a time, and a page's text it would change goes to the notebook's host as an edit, shown on its page to
//! accept or reject (notes.rs's review).

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::Rc,
    sync::Arc,
};

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    meta::{self, Link, LinkOut},
    record::{
        hosted,
        meta::{self as record_meta, Ask, PagesChange, Ran},
        store::Notebook,
    },
    state::HostItem,
    wire::types::{Edit, EditReply, EditStatus},
};
use frontend_gtk::chat::TranscriptView;
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use super::{HERE_HOST, Tab, Win, runtime};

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

    fn host(&self) -> &str {
        match self {
            Done::Pages { host, .. } | Done::Made { host, .. } => host,
        }
    }
}

/// Meta's page: the conversation (drawn as Baude's chats are), this turn's changes with Undo, why a send failed, the
/// box; and its chat's state.
pub struct MetaPanel {
    pub root: gtk::Box,
    transcript: TranscriptView,
    scroller: gtk::ScrolledWindow,
    stick: Cell<bool>,
    working: gtk::Label,
    changes: gtk::Box,
    changes_label: gtk::Label,
    undo: gtk::Button,
    note: gtk::Label,
    input: gtk::TextView,
    send: RefCell<Option<gtk::Button>>,
    link: Link,
    /// The transcript's length when it was last drawn (drawn again only once it's grown).
    drawn: Cell<u64>,
    /// What was said first, shown till the transcript has it.
    first_said: RefCell<Option<String>>,
    starting: Cell<bool>,
    /// Actions numbered for Meta ("a3"), through the conversation.
    actions: Cell<usize>,
    /// What this turn changed, for its Undo; whether it was undone (said in its place).
    turn: RefCell<Vec<Done>>,
    undone: Cell<bool>,
    /// The pages Meta pointed at (highlight_pages), till the next message.
    pub lit: RefCell<Vec<String>>,
    /// The host picked when the conversation began: the notebooks it's about (its tools change no other host's).
    about: RefCell<Option<String>>,
}

impl MetaPanel {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("record-meta");
        let transcript = TranscriptView::new();
        let viewport = gtk::Viewport::builder().child(&transcript.list).scroll_to_focus(false).build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&viewport)
            .build();
        transcript.attach_scroller(&scroller);
        root.append(&scroller);
        let below = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(10)
            .margin_end(10)
            .margin_bottom(10)
            .build();
        let working = gtk::Label::builder().label("•••").xalign(0.).visible(false).css_classes(["dim-label"]).build();
        below.append(&working);
        // (this turn's changes, as Baude's changes bar: what they were, and Undo)
        let changes = gtk::Box::builder().spacing(8).visible(false).css_classes(["card"]).build();
        let changes_label = gtk::Label::builder()
            .xalign(0.)
            .hexpand(true)
            .wrap(true)
            .margin_start(10)
            .margin_top(6)
            .margin_bottom(6)
            .css_classes(["caption"])
            .build();
        let undo = gtk::Button::builder()
            .label(say("common.undo", &[]))
            .valign(gtk::Align::Center)
            .margin_end(4)
            .css_classes(["flat"])
            .build();
        changes.append(&changes_label);
        changes.append(&undo);
        below.append(&changes);
        let note = gtk::Label::builder().xalign(0.).wrap(true).visible(false).css_classes(["error", "caption"]).build();
        below.append(&note);
        let tip = say("meta.send_tip", &[("model", "Meta".into()), ("shortcut", "Enter".into())]);
        let write = frontend_gtk::markdown_input::message_box(&tip);
        below.append(&write.root);
        root.append(&below);
        let me = Rc::new(Self {
            root,
            transcript,
            scroller,
            stick: Cell::new(true),
            working,
            changes,
            changes_label,
            undo,
            note,
            input: write.input.clone(),
            send: RefCell::default(),
            link: Link::of_tools(record_meta::tools(), "Record"),
            drawn: Cell::new(u64::MAX),
            first_said: RefCell::default(),
            starting: Cell::new(false),
            actions: Cell::new(0),
            turn: RefCell::default(),
            undone: Cell::new(false),
            lit: RefCell::default(),
            about: RefCell::default(),
        });
        *me.send.borrow_mut() = Some(write.send.clone());
        me
    }

    fn chat(&self) -> Option<HostItem> {
        self.link.chat.borrow().clone()
    }

    fn noted(&self, text: Option<String>) {
        self.note.set_label(text.as_deref().unwrap_or_default());
        self.note.set_visible(text.is_some());
    }
}

impl Win {
    /// Meta's page wired to the window: its box (Enter sends, Shift+Enter a new line), Undo, the host's relayed tool
    /// lines (Meta's calls answered here), and the conversation drawn again as its chat goes on.
    pub(super) fn meta_connect(&self) {
        let meta = Rc::clone(&self.meta);
        if let Some(send) = meta.send.borrow().as_ref() {
            let weak = self.weak();
            send.connect_clicked(move |_| {
                if let Some(me) = weak.upgrade() {
                    me.meta_send();
                }
            });
        }
        let keys = gtk::EventControllerKey::new();
        let weak = self.weak();
        keys.connect_key_pressed(move |_, key, _, state| {
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && !state.contains(gdk::ModifierType::SHIFT_MASK) {
                if let Some(me) = weak.upgrade() {
                    me.meta_send();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        meta.input.add_controller(keys);
        let weak = self.weak();
        meta.undo.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                me.meta_undo();
            }
        });
        let mut lines = self.network.app_tools();
        let weak = self.weak();
        glib::spawn_future_local(async move {
            loop {
                // (fallen behind: what was missed is gone; its calls fail at Meta's end as they time out)
                let (host, event) = match lines.recv().await {
                    Ok(got) => got,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let Some(me) = weak.upgrade() else { break };
                let outs = me.network.read(|app| me.meta.link.take(app, &host, &event));
                for out in outs {
                    me.meta_run(out);
                }
            }
        });
        let mut changes = self.network.changes();
        let weak = self.weak();
        glib::spawn_future_local(async move {
            while changes.changed().await.is_ok() {
                let Some(me) = weak.upgrade() else { break };
                me.meta_refresh();
            }
        });
    }

    /// This machine's host's key, as the network has it (where Meta's chat runs).
    fn own_host(&self) -> Option<String> {
        self.network.read(|app| app.hosts.remotes.iter().find(|(_, r)| r.mine()).map(|(k, _)| k.clone()))
    }

    /// The meta:TEXT scene: the right panel opened on Meta and TEXT said to it once this machine's host is reached
    /// (in a minute at most).
    pub(super) fn meta_scene(&self, text: String) {
        let weak = self.weak();
        let tries = Cell::new(0);
        glib::timeout_add_local(std::time::Duration::from_millis(500), move || {
            let Some(me) = weak.upgrade() else { return glib::ControlFlow::Break };
            tries.set(tries.get() + 1);
            let ready = me.own_host().is_some_and(|h| me.network.client(&h).is_some());
            if !ready && tries.get() < 120 {
                return glib::ControlFlow::Continue;
            }
            me.panel_toggle.set_active(true);
            me.panel_pages.set_visible_child_name("meta");
            me.meta.input.buffer().set_text(&text);
            me.meta_send();
            glib::ControlFlow::Break
        });
    }

    fn meta_run(&self, out: LinkOut) {
        let network = self.network.clone();
        match out {
            LinkOut::Send { host, conn, line } => {
                runtime().spawn(async move {
                    let _ = meta::send_line(&network, &host, conn, &line).await;
                });
            }
            LinkOut::Call { host, conn, id, tool, args } => {
                let result = match self.meta_call(&tool, args) {
                    Ok(Ok(said)) => meta::text(said),
                    Err(why) => meta::error(why),
                    // (asked of the notebook's host: answered once it has)
                    Ok(Err(ask)) => return self.meta_ask(ask, id, host, conn),
                };
                let line = meta::result_line(&id, &result);
                runtime().spawn(async move {
                    let _ = meta::send_line(&network, &host, conn, &line).await;
                });
                self.meta_draw_changes();
            }
        }
    }

    /// The host picked's name, as the dropdown lists it.
    fn host_name(&self, key: &str) -> String {
        self.note_hosts().into_iter().find(|(k, _, _)| k == key).map_or_else(|| key.to_owned(), |(_, n, _)| n)
    }

    /// Every name the picked host goes by: its key and its label; this machine's also "local", and its own host's key
    /// and label as the network has them.
    fn picked_names(&self) -> Vec<String> {
        let key = self.store.borrow().host.clone();
        let mut names = vec![key.clone(), self.host_name(&key)];
        if key == HERE_HOST {
            names.extend(["local".to_owned(), say("senders.local", &[])]);
            if let Some(own) = self.own_host() {
                let label = self.network.read(|app| app.hosts.remotes.get(&own).and_then(|r| r.label().map(str::to_owned)));
                names.push(own);
                names.extend(label);
            }
        } else if let Some(label) = self.network.read(|app| app.hosts.remotes.get(&key).and_then(|r| r.label().map(str::to_owned))) {
            names.push(label);
        }
        names
    }

    /// A call of Meta's run on the picked host's notebooks: what to answer it with now, or an edit to ask of the
    /// notebook's host (answered once it has).
    fn meta_call(&self, tool: &str, args: serde_json::Value) -> Result<Result<String, Ask>, String> {
        let host = self.store.borrow().host.clone();
        // (a host named that isn't the picked one, by any name it goes by: its notebooks aren't listed here)
        if let Some(named) = record_meta::host_elsewhere(&args, &self.picked_names()) {
            let picked = self.host_name(&host);
            return Err(format!(
                "{named}'s notebooks aren't listed here: pick it in Record's host list first (it's {picked} now)."
            ));
        }
        // (another host picked since the conversation began: its notebooks aren't the ones Meta was told of)
        let about = self.meta.about.borrow().clone();
        if let Some(about) = about.filter(|h| *h != host) {
            let name = self.host_name(&about);
            return Err(format!(
                "The user has picked another host since this conversation began: its notebooks aren't {name}'s. Ask them to pick {name} again, or to say clear for a new conversation about this one."
            ));
        }
        let action = format!("a{}", self.meta.actions.get() + 1);
        let open = self.current.borrow().clone();
        let here = self.here();
        let ran = {
            let mut hosted = self.hosted.borrow_mut();
            let mut store = self.store.borrow_mut();
            let mut books: Vec<&mut Notebook> = hosted.books.iter_mut().collect();
            if here {
                books.extend(store.notebooks.iter_mut());
            }
            record_meta::run(tool, args, &mut books, open.as_deref(), &action)?
        };
        // (a turn's changes undone as one; a new turn begins with the next message)
        match ran {
            Ran::Said(said) => Ok(Ok(said)),
            Ran::Pages(change, said) => {
                self.meta.actions.set(self.meta.actions.get() + 1);
                self.meta.undone.set(false);
                let gone = record_meta::gone_after(&change, |id, page| self.page_there(id, page));
                self.meta_follow(&change, &change.moved, &gone);
                self.meta.turn.borrow_mut().push(Done::Pages { host, change });
                self.pages_changed_by_meta();
                Ok(Ok(said))
            }
            Ran::Made(made, said) => {
                self.meta.actions.set(self.meta.actions.get() + 1);
                self.meta.undone.set(false);
                let label = format!("Made {}", made.full_name());
                let id = made.id.clone();
                if here {
                    self.store.borrow_mut().notebooks.insert(0, made);
                } else {
                    self.hosted.borrow_mut().books.insert(0, made);
                }
                self.meta.turn.borrow_mut().push(Done::Made { host, id, label });
                self.pages_changed_by_meta();
                Ok(Ok(said))
            }
            Ran::Highlight(pages, said) => {
                *self.meta.lit.borrow_mut() = pages;
                self.fill_pages();
                Ok(Ok(said))
            }
            Ran::Ask(ask) => {
                self.save_now();
                Ok(Err(ask))
            }
        }
    }

    /// An edit op asked of the open notebook's host; its answer said to Meta (edit_said, edits_said), and the edits
    /// waiting read again so it's shown on its page.
    fn meta_ask(&self, ask: Ask, id: meta::RpcId, host: String, conn: u64) {
        use client_core::host_ask::call;
        use client_core::wire::types::{EditReply, EditsReply};
        let client = self.host_link().map(|(c, _)| c);
        let network = self.network.clone();
        let task = runtime().spawn(async move {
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
        let weak = self.weak();
        glib::spawn_future_local(async move {
            let _ = task.await;
            if let Some(me) = weak.upgrade() {
                me.read_edits();
            }
        });
    }

    /// The pages Meta changed: saved (sent on to their host), the lists and the notes open set again from them.
    fn pages_changed_by_meta(&self) {
        self.save_now();
        self.fill_sidebar();
        self.notes_from_books();
        self.fill_pages();
        self.show_title();
        self.meta_draw_changes();
    }

    /// Every note open set again from its notebook (the one being typed in too).
    fn notes_from_books(&self) {
        let Some(id) = self.current.borrow().clone() else { return };
        let editors: Vec<Rc<super::notes::Editor>> = self
            .open
            .borrow()
            .iter()
            .filter_map(|(_, t)| if let Tab::Note(e) = t { Some(Rc::clone(e)) } else { None })
            .collect();
        for e in editors {
            let page = e.page.borrow().clone();
            if let Some(text) = self.book(&id, |n| n.pages.get(&page).cloned()).flatten()
                && text != e.text()
            {
                e.reload(&text);
            }
        }
    }

    /// Whether this turn's changes are all on the host picked (Undo only then: another's aren't listed here).
    fn meta_undoable(&self) -> bool {
        let host = self.store.borrow().host.clone();
        self.meta.turn.borrow().iter().all(|d| d.host() == host)
    }

    /// Whether a notebook (of the host picked) has a page.
    fn page_there(&self, id: &str, page: &str) -> bool {
        self.book(id, |n| n.pages.contains_key(page)).unwrap_or(false)
    }

    /// The notes open following what Meta did to the open notebook's pages (only its: a change to another notebook's
    /// leaves its tabs be): a page moved, its tab with it (renamed); a page gone (notebook id, page), its tab closed.
    fn meta_follow(&self, change: &PagesChange, moved: &BTreeMap<String, String>, gone: &[(String, String)]) {
        let Some(id) = self.current.borrow().clone() else { return };
        if !change.before.contains_key(&id) {
            return;
        }
        let touched = &change.before[&id];
        let gone: Vec<&String> = gone.iter().filter(|(nb, _)| *nb == id).map(|(_, p)| p).collect();
        let pages: Vec<String> = self.book(&id, |n| n.pages.keys().cloned().collect()).unwrap_or_default();
        let mut close = Vec::new();
        for (tab, t) in self.open.borrow().iter() {
            let Tab::Note(e) = t else { continue };
            let was = e.page.borrow().clone();
            // (moved within this notebook: both its old and new names among those the change had before)
            if let Some(now) = moved.get(&was).filter(|now| pages.contains(now) && touched.contains_key(*now) && touched.contains_key(&was)) {
                *e.page.borrow_mut() = now.clone();
                tab.set_title(client_core::record::pages::short_page(now));
                tab.set_tooltip(now);
            } else if gone.contains(&&was) && !pages.contains(&was) {
                close.push(tab.clone());
            }
        }
        for tab in close {
            self.tabs.close_page(&tab);
        }
        self.keep_open();
    }

    /// This turn's changes undone, newest first (all on the host picked: meta_undoable).
    fn meta_undo(&self) {
        if !self.meta_undoable() {
            return;
        }
        let here = self.here();
        let turn = std::mem::take(&mut *self.meta.turn.borrow_mut());
        for done in turn.into_iter().rev() {
            match done {
                Done::Pages { change, .. } => {
                    for id in change.before.keys() {
                        self.book_mut(id, |nb| change.undo(nb));
                    }
                    // (moved back: each tab to its old name; a page added, gone again)
                    let back: BTreeMap<String, String> =
                        change.moved.iter().map(|(old, new)| (new.clone(), old.clone())).collect();
                    let gone = record_meta::added_by(&change, |id, page| self.page_there(id, page));
                    self.meta_follow(&change, &back, &gone);
                }
                Done::Made { id, .. } => {
                    if self.current.borrow().as_deref() == Some(id.as_str()) {
                        self.show(None);
                    }
                    if self.hosted.borrow().has(&id) {
                        self.hosted.borrow_mut().delete(&id);
                    } else if here {
                        self.store.borrow_mut().delete(&id);
                    }
                }
            }
        }
        self.meta.undone.set(true);
        self.pages_changed_by_meta();
    }

    /// This turn's changes (what they were, and Undo while they're the host picked's), or that they were undone.
    fn meta_draw_changes(&self) {
        let meta = &self.meta;
        let turn = meta.turn.borrow();
        let undone = meta.undone.get();
        meta.changes.set_visible(!turn.is_empty() || undone);
        let said = if undone {
            say("record_meta.turn_undone", &[])
        } else {
            turn.iter().map(Done::label).collect::<Vec<_>>().join(" · ")
        };
        meta.changes_label.set_label(&said);
        drop(turn);
        meta.undo.set_visible(!undone && self.meta_undoable());
    }

    /// What's typed sent to Meta: its chat started with it (and what's open) the first time, else said to it.
    pub(super) fn meta_send(&self) {
        let meta = Rc::clone(&self.meta);
        let text = frontend_gtk::markdown_input::text(&meta.input).trim().to_owned();
        if text.is_empty() || meta.starting.get() {
            return;
        }
        // ("clear": a new conversation, never sent)
        if matches!(text.to_lowercase().as_str(), "clear" | "/clear") {
            meta.input.buffer().set_text("");
            meta.link.chat.borrow_mut().take();
            meta.drawn.set(u64::MAX);
            meta.first_said.borrow_mut().take();
            meta.turn.borrow_mut().clear();
            meta.undone.set(false);
            meta.about.borrow_mut().take();
            meta.lit.borrow_mut().clear();
            meta.noted(None);
            meta.transcript.sync(&[], true, &meta.stick, &meta.scroller);
            self.meta_draw_changes();
            self.fill_pages();
            return;
        }
        // (the host, its connection and the start made first: one failing leaves what's typed, and the turn, as they are)
        let chat = meta.chat();
        let Some(host) = chat.as_ref().map(|c| c.host.clone()).or_else(|| self.own_host()) else {
            return meta.noted(Some(say("meta_prompt.host_away", &[("host", say("senders.local", &[]).as_str().into())])));
        };
        let Some(client) = self.network.client(&host) else {
            return meta.noted(Some(say("meta_prompt.host_away", &[("host", host.as_str().into())])));
        };
        let start = if chat.is_none() {
            let told = self.meta_told();
            let settings = self.network.read(|app| app.settings.clone());
            // (the pages' files' folder: made if no page has been written there yet, or the host refuses it)
            let pages = client_core::record::data_dir().join("pages");
            let _ = std::fs::create_dir_all(&pages);
            let cwd = pages.to_string_lossy().into_owned();
            match record_meta::start(&settings, &cwd, record_meta::first_message(&text, &told)) {
                Ok(start) => Some(start),
                Err(e) => return meta.noted(Some(e)),
            }
        } else {
            None
        };
        meta.input.buffer().set_text("");
        meta.noted(None);
        let had_lit = !meta.lit.borrow().is_empty();
        meta.lit.borrow_mut().clear();
        if had_lit {
            self.fill_pages();
        }
        meta.turn.borrow_mut().clear();
        meta.undone.set(false);
        self.meta_draw_changes();
        if start.is_some() {
            *meta.about.borrow_mut() = Some(self.store.borrow().host.clone());
            meta.starting.set(true);
            *meta.first_said.borrow_mut() = Some(text.clone());
            meta.drawn.set(u64::MAX);
            meta.transcript.sync(&[Arc::new(ChatBlock::User(text.clone()))], true, &meta.stick, &meta.scroller);
        }
        self.meta_working();
        let network = self.network.clone();
        let started = start.is_some();
        let typed = text.clone();
        let task = runtime().spawn(async move {
            match (start, chat) {
                (Some(start), _) => client
                    .call::<_, client_core::wire::types::Started>(&start)
                    .await
                    .map(|started| started.session.map(|s| s.id))
                    .map_err(|e| e.to_string()),
                // (shown at once, as the host tells its other windows: it doesn't tell the one that sent it)
                (None, Some(chat)) => client
                    .send_chat(&chat.id, &text)
                    .await
                    .map(|uuid| {
                        network.said(&chat.host, &chat.id, &uuid, &text);
                        None
                    })
                    .map_err(|e| e.to_string()),
                (None, None) => Ok(None),
            }
        });
        let weak = self.weak();
        glib::spawn_future_local(async move {
            let done = task.await;
            let Some(me) = weak.upgrade() else { return };
            if started {
                me.meta.starting.set(false);
            }
            let failed = match done {
                Ok(Ok(Some(id))) => {
                    *me.meta.link.chat.borrow_mut() = Some(HostItem { host, id });
                    None
                }
                Ok(Ok(None)) => None,
                Ok(Err(e)) => Some(e),
                Err(e) => Some(e.to_string()),
            };
            if let Some(e) = failed {
                me.meta.noted(Some(meta::start_error(e)));
                // (what was typed given back to send again; a start's first message, never sent, not shown)
                let buffer = me.meta.input.buffer();
                if buffer.char_count() == 0 {
                    buffer.set_text(&typed);
                }
                if started {
                    me.meta.first_said.borrow_mut().take();
                    me.meta.about.borrow_mut().take();
                    me.meta.drawn.set(u64::MAX);
                    me.meta.transcript.sync(&[], true, &me.meta.stick, &me.meta.scroller);
                }
            }
            me.meta_refresh();
        });
    }

    /// What Meta's told of where you are: the notebook open (its pages, the chat read's folder), or the notebooks
    /// there are.
    fn meta_told(&self) -> String {
        let key = self.store.borrow().host.clone();
        let host = self.note_hosts().into_iter().find(|(k, _, _)| *k == key).map_or_else(|| HERE_HOST.to_owned(), |(_, n, _)| n);
        let folder = self.chat_read().map(|c| c.cwd).filter(|c| !c.is_empty());
        let folder = folder.as_deref().ok_or("no chat is read beside the notes");
        let here = self.here();
        let id = self.current.borrow().clone();
        let files: BTreeMap<String, String> = match &id {
            Some(id) if here && !self.hosted.borrow().has(id) => {
                let pages: Vec<String> =
                    self.store.borrow().find(id).map(|n| n.pages.keys().cloned().collect()).unwrap_or_default();
                let mut store = self.store.borrow_mut();
                pages
                    .into_iter()
                    .filter_map(|p| Some((p.clone(), store.page_file(id, &p)?.to_string_lossy().into_owned())))
                    .collect()
            }
            _ => BTreeMap::new(),
        };
        let file_of = |page: &str| files.get(page).cloned().unwrap_or_default();
        if let Some(said) = id.as_deref().and_then(|id| self.book(id, |n| record_meta::notebook_said(&host, n, file_of, folder))) {
            return said;
        }
        let hosted = self.hosted.borrow();
        let store = self.store.borrow();
        let books: Vec<&Notebook> = hosted.books.iter().chain(here.then_some(&store.notebooks).into_iter().flatten()).collect();
        record_meta::none_open_said(&host, &books)
    }

    /// The chat read beside the notes: the tab shown's, else the one read last.
    fn chat_read(&self) -> Option<client_core::record::store::OpenChat> {
        let shown = self.tabs.selected_page().and_then(|page| {
            self.open.borrow().iter().find(|(p, _)| *p == page).and_then(|(_, t)| match t {
                Tab::Chat(r) => Some(r.chat.borrow().clone()),
                Tab::Note(_) | Tab::Feedback(_) => None,
            })
        });
        shown.or_else(|| self.store.borrow().reading.clone())
    }

    /// Meta's working dots: while its chat's starting or at work.
    fn meta_working(&self) {
        let working = self.meta.starting.get()
            || self.meta.chat().is_some_and(|c| {
                self.network
                    .read(|app| app.session(&c).and_then(|s| s.state))
                    .is_some_and(|s| matches!(s, client_core::wire::types::SessionState::Working))
            });
        self.meta.working.set_visible(working);
    }

    /// Meta's conversation drawn again from its transcript, if it's grown.
    fn meta_refresh(&self) {
        self.meta_working();
        let meta = &self.meta;
        let Some(chat) = meta.chat() else { return };
        let size = self.network.read(|app| {
            let t = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
            Some(t.size + t.live.len() as u64)
        });
        let Some(size) = size.filter(|s| *s != meta.drawn.get()) else { return };
        let Some(history) =
            self.network.read(|app| Some(ChatHistory::read(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?)))
        else {
            return;
        };
        let reset = meta.drawn.get() == u64::MAX;
        meta.drawn.set(size);
        // (what Meta's told of the notebook with the first message isn't yours to see: what you said, before it)
        let mut blocks: Vec<Arc<ChatBlock>> = history
            .blocks
            .into_iter()
            .map(|b| match b {
                ChatBlock::User(t) => ChatBlock::User(record_meta::said_of(&t)),
                other => other,
            })
            .map(Arc::new)
            .collect();
        if blocks.iter().any(|b| matches!(b.as_ref(), ChatBlock::User(_))) {
            meta.first_said.borrow_mut().take();
        } else if let Some(first) = meta.first_said.borrow().clone() {
            blocks.insert(0, Arc::new(ChatBlock::User(first)));
        }
        meta.transcript.sync(&blocks, reset, &meta.stick, &meta.scroller);
    }

    // ---- the edits waiting on the open notebook's pages (the host's), shown on their pages to decide

    /// The open notebook's edits read from its host now and every few seconds while the window's open (GPUI's
    /// watch_edits).
    pub(super) fn watch_edits(&self) {
        self.read_edits();
        let weak = self.weak();
        glib::timeout_add_local(EDITS_EVERY, move || match weak.upgrade() {
            Some(me) => {
                me.read_edits();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    /// The edits waiting on the open notebook's pages read from its host, and shown on its notes open.
    pub(super) fn read_edits(&self) {
        let Some(id) = self.current.borrow().clone() else { return };
        let Some((client, _)) = self.host_link() else { return };
        let ask = record_meta::list(&id, None);
        let task = runtime().spawn(async move {
            client_core::host_ask::call::<_, client_core::wire::types::EditsReply>(Some(client), &ask).await
        });
        let weak = self.weak();
        glib::spawn_future_local(async move {
            let Ok(Ok(reply)) = task.await else { return };
            let Some(me) = weak.upgrade() else { return };
            // (another notebook open meanwhile: not its edits)
            if me.current.borrow().as_deref() != Some(id.as_str()) {
                return;
            }
            let waiting: Vec<Edit> =
                reply.edits.into_iter().filter(|e| e.status == EditStatus::Pending && e.notebook == id).collect();
            // (one decided here that the host still lists: its answer's on its way, not shown again)
            me.decided.borrow_mut().retain(|d| waiting.iter().any(|e| e.id == *d));
            let pending: Vec<Edit> = waiting.into_iter().filter(|e| !me.decided.borrow().contains(&e.id)).collect();
            if pending != *me.edits.borrow() {
                *me.edits.borrow_mut() = pending;
                me.show_edits();
            }
        });
    }

    /// The edits read last shown on the notes open (each its own page's).
    pub(super) fn show_edits(&self) {
        let edits = self.edits.borrow().clone();
        let editors: Vec<Rc<super::notes::Editor>> = self
            .open
            .borrow()
            .iter()
            .filter_map(|(_, t)| if let Tab::Note(e) = t { Some(Rc::clone(e)) } else { None })
            .collect();
        for e in editors {
            e.show_edits(&edits);
        }
    }

    /// Edits decided on a page: told its host (edit_decide) once the page's text is there. Accepted, their new text is
    /// in the page already: on this machine it's saved first; on another host its write is sent and waited for in the
    /// same task, and if it isn't taken nothing's decided and the page goes back to before (the edits shown again).
    /// One whose decision isn't taken is shown again with the next read, to decide again.
    pub(super) fn decide_edits(&self, page: &str, ids: Vec<String>, accept: bool, before: &str) {
        let Some(id) = self.current.borrow().clone() else { return };
        self.edits.borrow_mut().retain(|e| !ids.contains(&e.id));
        self.decided.borrow_mut().extend(ids.iter().cloned());
        let asks: Vec<_> = ids.iter().map(|edit| record_meta::decide(&id, edit, accept)).collect();
        let on_host = self.hosted.borrow().has(&id);
        if !(accept && on_host) {
            self.save_now();
            let client = self.host_link().map(|(c, _)| c);
            let task = runtime().spawn(async move { Ok::<_, String>(decide_all(client, asks).await) });
            return self.decided_back(task, page, before, ids, None);
        }
        // (the page's write, alone: the others go as they would)
        let key = self.hosted.borrow().key.clone();
        let Some(client) = self.client_of(&key) else {
            return self.undecided(page, before, &ids, &say("host_status.no_answer", &[]));
        };
        let mut outgoing = self.hosted.borrow_mut().outgoing();
        let mine = outgoing.iter().position(|o| o.id == id).map(|at| outgoing.remove(at));
        self.send_writes(&key, &client, outgoing);
        self.store_save();
        let Some(mine) = mine else {
            // (a write of it already on its way: decided once it's back)
            if self.hosted.borrow().dirty(&id) {
                let (weak, page, before) = (self.weak(), page.to_owned(), before.to_owned());
                glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
                    if let Some(me) = weak.upgrade()
                        && me.current.borrow().as_deref() == Some(id.as_str())
                    {
                        me.decided.borrow_mut().retain(|d| !ids.contains(d));
                        me.decide_edits(&page, ids, accept, &before);
                    }
                });
                return;
            }
            let task = runtime().spawn(async move { Ok::<_, String>(decide_all(Some(client), asks).await) });
            return self.decided_back(task, page, before, ids, None);
        };
        let (change, now) = (mine.change, mine.now.clone());
        let task = runtime().spawn(async move {
            hosted::write(&client, change).await?;
            Ok(decide_all(Some(client), asks).await)
        });
        self.decided_back(task, page, before, ids, Some((key, id, now)));
    }

    /// A decision's task come back: the page's write taken in (if it had one); a write not taken, the page back to
    /// before; a decision not taken, shown again.
    #[allow(clippy::type_complexity)]
    fn decided_back(
        &self,
        task: tokio::task::JoinHandle<Result<Vec<(String, String)>, String>>,
        page: &str,
        before: &str,
        ids: Vec<String>,
        write: Option<(String, String, Option<(String, BTreeMap<String, String>)>)>,
    ) {
        let (weak, page, before) = (self.weak(), page.to_owned(), before.to_owned());
        glib::spawn_future_local(async move {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let Some(me) = weak.upgrade() else { return };
            if let Some((key, id, now)) = write {
                me.wrote(&key, &id, now, done.is_ok());
            }
            match done {
                Ok(failed) => {
                    for (edit, why) in failed {
                        me.decided.borrow_mut().remove(&edit);
                        me.toast(&why, 4);
                    }
                }
                Err(why) => {
                    me.undecided(&page, &before, &ids, &why);
                }
            }
        });
    }

    /// Edits whose decision couldn't be sent: the page back as it was before, the edits shown again.
    fn undecided(&self, page: &str, before: &str, ids: &[String], why: &str) {
        self.decided.borrow_mut().retain(|d| !ids.contains(d));
        if let Some(id) = self.current.borrow().clone() {
            self.book_mut(&id, |n| {
                n.pages.insert(page.to_owned(), before.to_owned());
            });
        }
        self.notes_from_books();
        self.toast(why, 4);
        self.read_edits();
    }

    /// records.json saved (what's typed here), not the hosts' writes.
    fn store_save(&self) {
        if let Err(e) = self.store.borrow_mut().save() {
            self.toast(&format!("Couldn't save the notes: {e}"), 6);
        }
    }
}

/// Each decision sent to the host: those it didn't take, with why.
async fn decide_all(client: Option<client_core::connection::Client>, asks: Vec<client_core::wire::types::EditDecide>) -> Vec<(String, String)> {
    let mut failed = Vec::new();
    for ask in asks {
        if let Err(why) = client_core::host_ask::call::<_, EditReply>(client.clone(), &ask).await {
            failed.push((ask.id, why));
        }
    }
    failed
}

/// How often the open notebook's edits are read again (GPUI's edits::EVERY).
const EDITS_EVERY: std::time::Duration = std::time::Duration::from_secs(3);
