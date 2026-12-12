//! Meta's page (metachat.py's column, in the main area as the left bar's Meta opens it): its conversation (Meta's chat
//! on this machine's host, drawn as any chat is), the actions its tools made under it with Undo and Redo, what a tool
//! showed (a setting's row, chats to open), and its box. Meta's tools are answered here as the host relays them
//! (client_core::meta's Link and call), acting on this window.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Arc,
};

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    meta::{self, Journal, Link, LinkOut},
    state::{HostItem, Settings},
};
use adw::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{
    app::Shell,
    chat::TranscriptView,
    widgets::{column, margins},
};

pub struct MetaPage {
    pub root: gtk::Box,
    transcript: TranscriptView,
    scroller: gtk::ScrolledWindow,
    stick: Cell<bool>,
    /// The actions Meta's tools made, each with Undo or Redo.
    actions: gtk::Box,
    /// What a tool showed (show): a setting's row, chats to open.
    shown: gtk::Box,
    input: gtk::TextView,
    note: gtk::Label,
    link: Link,
    journal: Journal,
    /// What the conversation was last drawn from (its transcript's size), so it's drawn again only as it changes.
    drawn: Cell<u64>,
    /// The chats a tool pointed out in the left bar (highlight_chats), till the next.
    pub marked: RefCell<Vec<HostItem>>,
    /// Its status bar, as a chat's: the working dots, its model, what it's cost, how much of its context it's used.
    dots: gtk::Label,
    dots_clock: RefCell<client_core::dots::DotsClock>,
    model: gtk::Label,
    cost: gtk::Label,
    context_bar: gtk::LevelBar,
    context_count: gtk::Label,
}

impl MetaPage {
    pub fn new() -> Rc<Self> {
        let root = column(0);
        root.add_css_class("meta-page");
        let transcript = TranscriptView::new();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&transcript.list)
            .build();
        root.append(&scroller);
        let below = column(6);
        margins(&below, 16, 8);
        let shown = column(4);
        let actions = column(2);
        below.append(&shown);
        below.append(&actions);
        let note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["error", "caption"]).visible(false).build();
        below.append(&note);
        let write = crate::markdown_input::message_box(&say("meta.send_tip", &[("model", "Meta".into()), ("shortcut", "Enter".into())]));
        below.append(&write.root);
        // (its status bar, as a chat's under its box)
        let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        statusbar.add_css_class("statusbar");
        let dots = gtk::Label::builder().xalign(0.0).visible(false).build();
        let model = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["dim-label", "caption"]).build();
        let cost = gtk::Label::builder().xalign(1.0).tooltip_text(say("status_bar.cost_tip", &[])).build();
        let (context_box, context_bar, context_count) = crate::app::context_meter();
        for w in [dots.upcast_ref::<gtk::Widget>(), model.upcast_ref(), cost.upcast_ref(), context_box.upcast_ref()] {
            statusbar.append(w);
        }
        below.append(&statusbar);
        root.append(&below);
        Rc::new(Self {
            root,
            transcript,
            scroller,
            stick: Cell::new(true),
            actions,
            shown,
            input: write.input.clone(),
            note,
            link: Link::default(),
            journal: Journal::default(),
            drawn: Cell::new(u64::MAX),
            marked: RefCell::default(),
            dots,
            dots_clock: RefCell::default(),
            model,
            cost,
            context_bar,
            context_count,
        })
        .wired(write.send)
    }

    fn wired(self: Rc<Self>, send: gtk::Button) -> Rc<Self> {
        let me = Rc::downgrade(&self);
        let go = move || {
            if let Some(me) = me.upgrade() {
                me.send();
            }
        };
        let go = Rc::new(go);
        let g = Rc::clone(&go);
        send.connect_clicked(move |_| g());
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && !state.contains(gdk::ModifierType::SHIFT_MASK) {
                go();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.input.add_controller(keys);
        self
    }

    /// The window it's in (set as the window's made: what its tools act on).
    pub fn connect(self: &Rc<Self>, shell: &Rc<Shell>) {
        SHELL.with(|s| s.borrow_mut().push((Rc::downgrade(self), Rc::downgrade(shell))));
        // (its working dots moved each step while Meta's at it, as a chat's are)
        let me = Rc::downgrade(self);
        let weak = Rc::downgrade(shell);
        glib::timeout_add_local(client_core::dots::STEP, move || {
            let (Some(me), Some(shell)) = (me.upgrade(), weak.upgrade()) else { return glib::ControlFlow::Break };
            if me.root.is_mapped() {
                me.draw_status(&shell);
            }
            glib::ControlFlow::Continue
        });
        // (the host's relayed tool lines: answered while the window's there)
        let mut lines = shell.network.app_tools();
        let (me, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        glib::spawn_future_local(async move {
            loop {
                // (fallen behind: what was missed is gone; its calls fail at Meta's end as they time out)
                let (host, event) = match lines.recv().await {
                    Ok(got) => got,
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                };
                let (Some(me), Some(shell)) = (me.upgrade(), weak.upgrade()) else { break };
                for out in me.link.take(&host, &event) {
                    me.run(&shell, out);
                }
            }
        });
    }

    fn run(self: &Rc<Self>, shell: &Rc<Shell>, out: LinkOut) {
        let (me, network) = (Rc::clone(self), shell.network.clone());
        let env = GtkEnv(Rc::downgrade(shell));
        glib::spawn_future_local(async move {
            match out {
                LinkOut::Send { host, conn, line } => {
                    let _ = meta::send_line(&network, &host, conn, &line).await;
                }
                LinkOut::Call { host, conn, id, tool, args } => {
                    let settings = env.settings();
                    let result = meta::call(&me.journal, &env, &network, &settings, &tool, args).await;
                    let _ = meta::send_line(&network, &host, conn, &meta::result_line(&id, &result)).await;
                    me.draw_actions(&env);
                }
            }
        });
    }

    /// text asked of Meta, as if typed and sent (the meta:TEXT scene).
    pub fn ask(self: &Rc<Self>, text: &str) {
        self.input.buffer().set_text(text);
        self.send();
    }

    /// What's typed sent to Meta: its chat started with it (and the app's index) the first time, else said to it.
    fn send(self: &Rc<Self>) {
        let text = crate::markdown_input::text(&self.input).trim().to_owned();
        let Some(shell) = shell_of(self) else { return };
        if text.is_empty() {
            return;
        }
        self.input.buffer().set_text("");
        self.note.set_visible(false);
        self.journal.next_turn();
        self.shown_clear();
        let chat = self.link.chat.borrow().clone();
        let (me, network) = (Rc::clone(self), shell.network.clone());
        let Some(host) = chat.as_ref().map(|c| c.host.clone()).or_else(|| shell.here()) else {
            return self.noted(say("meta_prompt.host_away", &[("host", "this machine".into())]));
        };
        let Some(client) = network.client(&host) else {
            return self.noted(say("meta_prompt.host_away", &[("host", host.as_str().into())]));
        };
        let start = match chat.is_none().then(|| {
            let settings = shell.settings.current();
            let cwd = std::env::var("HOME").unwrap_or_default();
            network.read(|app| meta::start(&settings, app, &cwd, &text))
        }) {
            Some(Err(e)) => return self.noted(e),
            Some(Ok(start)) => Some(start),
            None => None,
        };
        glib::spawn_future_local(async move {
            let done = match (start, chat) {
                (Some(start), _) => client.call::<_, client_core::wire::types::Started>(&start).await.map(|started| {
                    if let Some(session) = started.session {
                        if let Some(shell) = shell_of(&me) {
                            let id = session.id.clone();
                            let _ = shell.settings.update(|s| s.meta_chats.get_or_insert_with(Vec::new).push(id));
                        }
                        *me.link.chat.borrow_mut() = Some(HostItem { host: host.clone(), id: session.id });
                    }
                }),
                // (shown at once, as the host tells its other windows: it doesn't tell the one that sent it)
                (None, Some(chat)) => client.send_chat(&chat.id, &text).await.map(|uuid| network.said(&chat.host, &chat.id, &uuid, &text)),
                (None, None) => Ok(()),
            };
            if let Err(e) = done {
                me.noted(e.to_string());
            }
            if let Some(shell) = shell_of(&me) {
                me.refresh(&shell);
                shell.sidebar.fill(&shell);
            }
        });
    }

    fn noted(&self, text: String) {
        self.note.set_label(&text);
        self.note.set_visible(true);
    }

    /// The last conversation, if there's one and none's going here: taken up again (its host attached to with its
    /// tools, so they're this window's).
    fn resume(self: &Rc<Self>, shell: &Rc<Shell>) {
        if self.link.chat.borrow().is_some() {
            return;
        }
        let (Some(last), Some(host)) = (shell.settings.current().meta_chats.and_then(|c| c.last().cloned()), shell.here()) else {
            return;
        };
        let Some(client) = shell.network.client(&host) else { return };
        *self.link.chat.borrow_mut() = Some(HostItem { host, id: last.clone() });
        glib::spawn_future_local(async move {
            let _ = client.attach_app_tools(&last).await;
        });
    }

    /// Meta's chat, if it's begun: what the left bar leaves out (it's this page's).
    pub fn chat(&self) -> Option<HostItem> {
        self.link.chat.borrow().clone()
    }

    /// The conversation drawn again if Meta's chat's transcript changed.
    pub fn refresh(self: &Rc<Self>, shell: &Rc<Shell>) {
        // (the last conversation taken up once its host is there)
        self.resume(shell);
        self.draw_status(shell);
        let Some(chat) = self.chat() else { return };
        let read = shell.network.read(|app| {
            let t = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
            Some((t.size + t.live.len() as u64, ChatHistory::read(t)))
        });
        let Some((size, history)) = read else { return };
        if size == self.drawn.replace(size) {
            return;
        }
        // (the app's index Meta's first message carries isn't the user's to see: what they said, before it)
        let blocks: Vec<Arc<ChatBlock>> = history
            .blocks
            .into_iter()
            .map(|b| match b {
                ChatBlock::User(t) => ChatBlock::User(meta::said_of(&t).to_owned()),
                other => other,
            })
            .map(Arc::new)
            .collect();
        self.transcript.sync(&blocks, false, &self.stick, &self.scroller);
    }

    /// Its status bar: the working dots (asking, quiet), its model, its cost and its context, as a chat's.
    fn draw_status(&self, shell: &Rc<Shell>) {
        let chat = self.chat();
        let settings = shell.settings.current();
        let (dots, session, cost, offered) = shell.network.read(|app| {
            let dots = self.dots_clock.borrow_mut().read(app, chat.as_ref());
            let session = chat.as_ref().and_then(|c| app.session(c)).cloned();
            let cost = chat.as_ref().and_then(|c| Some(ChatHistory::read(app.hosts.remotes.get(&c.host)?.transcripts.get(&c.id)?).cost)).flatten();
            (dots, session, cost, client_core::meta_settings::models(&settings, app))
        });
        self.dots.set_visible(dots != client_core::dots::Dots::None);
        self.dots.set_markup(&dots.markup());
        for class in ["dots-asking", "dots-quiet"] {
            self.dots.remove_css_class(class);
        }
        if let Some(class) = dots.class() {
            self.dots.add_css_class(class);
        }
        let model = session.as_ref().and_then(|s| s.model.clone().flatten()).unwrap_or_else(|| client_core::meta_settings::model(&settings));
        // (its model by name, as Settings → Meta lists it)
        let named = client_core::meta_settings::entry(&model, &offered).map_or_else(|| model.clone(), |m| m.label.clone());
        self.model.set_text(&named);
        self.cost.set_text(&client_core::chat::cost_text(cost, Some(&model)));
        let usage = session.as_ref().and_then(|s| s.context.clone().flatten());
        let (count, fill, tip) = client_core::chat::context_shown(usage.as_ref(), Some(&model));
        self.context_count.set_text(&count);
        self.context_bar.set_value(fill);
        self.context_count.set_tooltip_text(Some(&tip));
        self.context_bar.set_tooltip_text(Some(&tip));
    }

    fn shown_clear(&self) {
        while let Some(child) = self.shown.first_child() {
            self.shown.remove(&child);
        }
    }

    /// The actions Meta's tools made, newest last, each with Undo (or Redo, undone).
    fn draw_actions(self: &Rc<Self>, env: &GtkEnv) {
        while let Some(child) = self.actions.first_child() {
            self.actions.remove(&child);
        }
        for action in self.journal.actions() {
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let label = gtk::Label::builder()
                .label(say("meta_actions.by_meta", &[("action", action.label.as_str().into())]))
                .xalign(0.0)
                .hexpand(true)
                .wrap(true)
                .css_classes(if action.undone { vec!["dim-label", "caption"] } else { vec!["caption"] })
                .build();
            line.append(&label);
            let (word, tool) = if action.undone { (say("common.redo", &[]), "redo") } else { (say("common.undo", &[]), "undo") };
            let button = gtk::Button::builder().label(word).css_classes(["flat"]).build();
            let (me, id, shell) = (Rc::downgrade(self), action.id.clone(), env.0.clone());
            button.connect_clicked(move |_| {
                let (Some(me), Some(shell)) = (me.upgrade(), shell.upgrade()) else { return };
                let (id, network) = (id.clone(), shell.network.clone());
                let env = GtkEnv(Rc::downgrade(&shell));
                glib::spawn_future_local(async move {
                    let settings = env.settings();
                    let result = meta::call(&me.journal, &env, &network, &settings, tool, serde_json::json!({"action": id})).await;
                    if result.is_error {
                        me.noted(result.content.iter().filter_map(|c| c.as_text()).collect::<Vec<_>>().join(" "));
                    }
                    me.draw_actions(&env);
                });
            });
            line.append(&button);
            self.actions.append(&line);
        }
    }
}

thread_local! {
    /// Each window's Meta page, by its window.
    static SHELL: RefCell<Vec<(Weak<MetaPage>, Weak<Shell>)>> = RefCell::default();
}

fn shell_of(page: &Rc<MetaPage>) -> Option<Rc<Shell>> {
    SHELL.with(|s| s.borrow().iter().find(|(p, _)| p.upgrade().is_some_and(|p| Rc::ptr_eq(&p, page))).and_then(|(_, s)| s.upgrade()))
}

/// What Meta's tools do to this window.
struct GtkEnv(Weak<Shell>);

impl GtkEnv {
    fn settings(&self) -> Settings {
        self.0.upgrade().map(|s| s.settings.current()).unwrap_or_default()
    }
}

impl meta::Env for GtkEnv {
    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        let shell = self.0.upgrade().ok_or("the window's gone")?;
        shell.settings.update(|s| change(s)).map_err(|e| e.to_string())
    }

    fn highlight(&self, chats: &[HostItem]) {
        if let Some(shell) = self.0.upgrade() {
            *shell.meta.marked.borrow_mut() = chats.to_vec();
            shell.sidebar.mark(chats);
        }
    }

    fn show(&self, what: &str, items: &[HostItem]) {
        let Some(shell) = self.0.upgrade() else { return };
        let page = &shell.meta;
        page.shown_clear();
        if let Some(name) = what.strip_prefix("setting:") {
            // (its row: in Settings, where it's set; opened at the page that has it)
            let button = gtk::Button::builder().label(say("meta_actions.by_meta", &[("action", name.into())])).css_classes(["flat"]).build();
            let weak = Rc::downgrade(&shell);
            button.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    crate::settings::open(&shell, None);
                }
            });
            page.shown.append(&button);
            return;
        }
        for item in items {
            let title = shell.network.read(|app| app.session(item).map(client_core::desktop::chat_title)).unwrap_or_default();
            let row = adw::ActionRow::builder().title(glib::markup_escape_text(&title).as_str()).activatable(true).build();
            let (weak, item) = (Rc::downgrade(&shell), item.clone());
            row.connect_activated(move |_| {
                if let Some(shell) = weak.upgrade() {
                    shell.open(item.clone());
                }
            });
            page.shown.append(&row);
        }
    }
}
