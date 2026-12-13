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
    pub(crate) scroller: gtk::ScrolledWindow,
    stick: Cell<bool>,
    /// The actions Meta's tools made, each with Undo or Redo.
    actions: gtk::Box,
    /// What a tool showed (show): a setting's row, chats to open.
    shown: gtk::Box,
    /// The forms Meta brought up (open_form), pinned over the box till they're done (crate::meta_forms).
    forms: gtk::Box,
    pub(crate) input: gtk::TextView,
    pub(crate) mic: gtk::Button,
    pub(crate) stop: gtk::Button,
    pub(crate) below: gtk::Box,
    pub(crate) echo:gtk::Label,
    pub(crate) statusbar:gtk::Box,
    /// Rotated: a new conversation begun with the next message, the last one kept (not taken up again).
    fresh: Cell<bool>,
    pending: RefCell<meta::PendingPrompt>,
    hint: gtk::Label,
    pub(crate) hold: crate::review_bar::HoldHint,
    pub(crate) send_button: gtk::Button,
    pub(crate) caption:gtk::Label,
    pub(crate) answers:RefCell<Vec<String>>,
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
    /// The dots as last drawn (None: not working), shown after a message waiting in the shell's box.
    dots_markup: RefCell<Option<String>>,
    /// What it's cost, as its transcript last said.
    spent: Cell<Option<f64>>,
    /// The last conversation being attached to again (resume), or a start being answered: no second one meanwhile.
    resuming: Cell<bool>,
    starting: Cell<bool>,
    /// A new conversation's first message, shown till its transcript has it (the host tells only its other windows).
    first_said: RefCell<Option<String>>,
    /// A message sent while resuming: sent once it's done.
    send_after: Cell<bool>,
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
        // (a selection across its paragraphs and messages shaded over it, as the chat's is: chat_select)
        let conversation = column(0);
        conversation.append(&transcript.list);
        let marks = gtk::DrawingArea::builder().can_target(false).build();
        let over = gtk::Overlay::builder().child(&conversation).build();
        over.add_overlay(&marks);
        over.set_measure_overlay(&marks, false);
        let viewport = gtk::Viewport::builder().child(&over).scroll_to_focus(false).build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&viewport)
            .build();
        transcript.attach_scroller(&scroller);
        crate::chat_select::attach(&scroller, conversation.upcast_ref(), &marks);
        root.append(&scroller);
        let below = column(0);
        margins(&below, 12, 0);
        below.set_margin_bottom(6);
        let shown = column(4);
        let forms = column(6);
        let actions = column(2);
        below.append(&forms);
        below.append(&shown);
        below.append(&actions);
        let note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["error", "caption"]).visible(false).build();
        below.append(&note);
        let write = crate::markdown_input::message_box(&say("meta.send_tip", &[("model", "Meta".into()), ("shortcut", "Enter".into())]));
        // (Meta's last reply over the shell's box: up to three lines, room above it, the rest behind Show more)
        let echo=gtk::Label::builder().visible(false).xalign(0.).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar)
            .lines(3).ellipsize(gtk::pango::EllipsizeMode::End).selectable(true).margin_top(8).margin_bottom(6).build();
        below.append(&echo);
        let more = gtk::Button::builder().label(say("git.show_more", &[])).halign(gtk::Align::Start).visible(false)
            .css_classes(["flat", "caption", "meta-echo-more"]).build();
        below.append(&more);
        {
            // (shown while the reply's longer than its three lines; pressed, all of it, and Show less)
            let (e, m) = (echo.clone(), more.clone());
            let sync = Rc::new(move || {
                let long = e.text().lines().count() > 3 || e.text().chars().count() > 280;
                m.set_visible(e.is_visible() && long);
                if !long && e.lines() == -1 {
                    e.set_lines(3);
                    e.set_ellipsize(gtk::pango::EllipsizeMode::End);
                }
            });
            let s1 = Rc::clone(&sync);
            let m1 = more.clone();
            echo.connect_label_notify(move |e| {
                // (a new reply: three lines again)
                m1.set_label(&say("git.show_more", &[]));
                e.set_lines(3);
                e.set_ellipsize(gtk::pango::EllipsizeMode::End);
                s1();
            });
            let s2 = Rc::clone(&sync);
            echo.connect_visible_notify(move |_| s2());
            let e = echo.clone();
            more.connect_clicked(move |b| {
                let open = e.lines() == -1;
                e.set_lines(if open { 3 } else { -1 });
                e.set_ellipsize(if open { gtk::pango::EllipsizeMode::End } else { gtk::pango::EllipsizeMode::None });
                b.set_label(&say(if open { "git.show_more" } else { "inbox.show_less" }, &[]));
            });
        }
        let caption=gtk::Label::builder().visible(false).xalign(0.).can_target(false).margin_start(38).margin_end(82).css_classes(["dim-label"]).ellipsize(gtk::pango::EllipsizeMode::Start).build();
        write.overlay.add_overlay(&caption);
        let hold = crate::review_bar::HoldHint::new();
        let wrench=gtk::Image::builder().icon_name("baude-meta-symbolic").halign(gtk::Align::Start).margin_start(12).tooltip_text("Meta shell").css_classes(["dim-label"]).build();
        write.overlay.add_overlay(&wrench);
        let hint = gtk::Label::builder()
            .xalign(0.).margin_start(38).margin_end(82)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["dim-label"]).can_target(false).visible(false).build();
        write.overlay.add_overlay(&hint);
        let weak = hint.downgrade();
        write.input.buffer().connect_changed(move |buffer| {
            if let Some(label) = weak.upgrade() {
                label.set_visible(buffer.char_count() == 0 && !label.text().is_empty());
            }
        });
        write.input.set_left_margin(38);
        write.input.set_right_margin(82);
        let plus=gtk::Button::builder().icon_name("list-add-symbolic").css_classes(["flat"]).tooltip_text("Add local file paths").build();
        let buffer=write.input.buffer();
        plus.connect_clicked(move|button|{
            let window=button.root().and_downcast::<gtk::Window>();
            let buffer=buffer.clone();
            gtk::FileDialog::builder().modal(true).build().open_multiple(window.as_ref(),gtk::gio::Cancellable::NONE,move|files|{
                if let Ok(files)=files{
                    for file in files.iter::<gtk::gio::File>().flatten(){
                        if let Some(path)=file.path(){buffer.insert_at_cursor(&format!("{path:?} "));}
                    }
                }
            });
        });
        let mic=gtk::Button::builder().icon_name("audio-input-microphone-symbolic").tooltip_text("Talk to Meta").css_classes(["composer-send","voice-idle"]).margin_end(write.send.margin_end()).margin_bottom(write.send.margin_bottom()).valign(gtk::Align::End).build();
        write.actions.prepend(&plus);
        hold.root.set_valign(mic.valign());
        hold.root.set_margin_end(mic.margin_end());
        hold.root.set_margin_bottom(mic.margin_bottom());
        write.actions.append(&hold.root);
        write.actions.append(&mic);
        write.send.set_visible(false);
        let stop = gtk::Button::builder().icon_name("media-playback-stop-symbolic")
            .tooltip_text("Stop reply").css_classes(["composer-send","voice-stop"])
            .margin_end(mic.margin_end()).margin_bottom(mic.margin_bottom())
            .valign(mic.valign()).visible(false).build();
        write.actions.append(&stop);
        write.root.add_css_class("meta-composer");
        below.append(&write.root);
        // (its status bar, as a chat's under its box)
        let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        statusbar.add_css_class("statusbar");
        let dots = gtk::Label::builder().xalign(0.0).visible(false).build();
        let model = gtk::Label::builder().xalign(0.0).hexpand(true).css_classes(["dim-label", "caption"]).build();
        let cost = gtk::Label::builder().xalign(1.0).tooltip_text(say("status_bar.cost_tip", &[])).build();
        let (context_box, context_bar, context_count) = crate::app::context_meter();
        // (Rotate, as a Bot rotates: a new conversation, this one kept; first, at the left: metachat's foot)
        // (a word in the status line, as tall as its other words: never a button that pushes the box up)
        let rotate = gtk::Label::builder()
            .label(say("sidebar.rotate", &[]))
            .tooltip_text(say("meta.rotate_tip", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["meta-rotate"])
            .build();
        rotate.set_cursor_from_name(Some("pointer"));
        let rotate_click = gtk::GestureClick::new();
        rotate.add_controller(rotate_click.clone());
        for w in [rotate.upcast_ref::<gtk::Widget>(), dots.upcast_ref(), model.upcast_ref(), cost.upcast_ref(), context_box.upcast_ref()] {
            statusbar.append(w);
        }
        root.append(&below);
        root.append(&statusbar);
        let page=Rc::new(Self {
            root,below,mic,stop,echo,statusbar,caption,hold,send_button:write.send.clone(),answers:RefCell::default(),
            hint, pending: RefCell::default(),
            transcript,
            scroller,
            stick: Cell::new(true),
            actions,
            shown,
            forms,
            input: write.input.clone(),
            note,
            link: Link::default(),
            journal: Journal::default(),
            drawn: Cell::new(u64::MAX),
            marked: RefCell::default(),
            dots,
            dots_clock: RefCell::default(),
            dots_markup: RefCell::default(),
            spent: Cell::new(None),
            resuming: Cell::new(false),
            starting: Cell::new(false),
            first_said: RefCell::new(None),
            fresh: Cell::new(false),
            send_after: Cell::new(false),
            model,
            cost,
            context_bar,
            context_count,
        })
        .wired(write.send);
        let weak = Rc::downgrade(&page);
        rotate_click.connect_released(move |_, _, _, _| {
            if let Some(page) = weak.upgrade() {
                page.rotate();
            }
        });
        page
    }

    /// Rotate (metachat's _clear(keep)): a new conversation begun with the next message; this one kept (listed in
    /// Meta's past conversations, never taken up again unasked), what's shown for it let go of.
    pub(crate) fn rotate(self: &Rc<Self>) {
        if self.starting.get() {
            return;
        }
        self.fresh.set(true);
        self.send_after.set(false);
        self.link.chat.borrow_mut().take();
        self.first_said.borrow_mut().take();
        self.drawn.set(u64::MAX);
        self.spent.set(None);
        self.shown_clear();
        self.note.set_visible(false);
        while let Some(child) = self.actions.first_child() {
            self.actions.remove(&child);
        }
        self.answers.borrow_mut().clear();
        self.echo.set_text("");
        self.transcript.sync(&Vec::new(), false, &self.stick, &self.scroller);
        if let Some(shell) = shell_of(self) {
            self.draw_meters(&shell, None);
            shell.sidebar.fill(&shell);
        }
        self.input.grab_focus();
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
            if me.below.is_mapped() {
                me.draw_dots(&shell);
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
                // (every window shares the host's connection, so each hears every line: one answers them, the first
                // window still open, so a tool runs once)
                if !answers(&me) {
                    continue;
                }
                for out in shell.network.read(|app| me.link.take(app, &host, &event)) {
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

    pub(crate) fn pending(&self) -> bool {
        self.starting.get() || self.resuming.get()
    }
    pub(crate) fn ready_for_voice(&self)->bool {
        !self.pending() && self.input.buffer().char_count()==0
    }
    /// text asked of Meta, as if typed and sent (the meta:TEXT scene).
    pub fn ask(self: &Rc<Self>, text: &str) {
        self.input.buffer().set_text(text);
        self.send();
    }

    /// What's typed sent to Meta: its chat started with it (and the app's index) the first time, else said to it.
    fn send(self: &Rc<Self>) {
        let text = crate::markdown_input::text(&self.input).trim().to_owned();
        if text.is_empty() { return; }
        // ("clear" or "/clear": a new conversation, as Rotate, never sent: its box's tip says so)
        if matches!(text.to_lowercase().as_str(), "clear" | "/clear") {
            // (a start going on: left typed, for once it's begun)
            if self.starting.get() {
                return;
            }
            self.input.buffer().set_text("");
            return self.rotate();
        }
        self.send_text(text);
    }

    pub(crate) fn send_text(self: &Rc<Self>, text: String) {
        let Some(shell) = shell_of(self) else { return };
        if self.starting.get() {
            return;
        }
        // (its last conversation still being taken up: sent to it once it is, the box keeping it meanwhile)
        if self.resuming.get() {
            self.send_after.set(true);
            return;
        }
        self.note.set_visible(false);
        self.journal.next_turn();
        self.shown_clear();
        let chat = self.link.chat.borrow().clone().filter(|item| {
            shell.network.read(|app| client_core::meta_settings::compatible(
                &shell.settings.current(), app.session(item).and_then(|c| c.model.as_ref()?.as_deref()),
            ))
        });
        if text.is_empty() && chat.is_some() { return; }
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
        let sequence = self.pending.borrow_mut().begin(&text, self.answers.borrow().len());
        if !text.is_empty() { self.input.buffer().set_text(""); }
        self.sync_hint();
        me.starting.set(start.is_some());
        if start.is_some() {
            *me.first_said.borrow_mut() = Some(text.clone());
        }
        glib::spawn_future_local(async move {
            let done = match (start, chat) {
                (Some(start), _) => client.call::<_, client_core::wire::types::Started>(&start).await.map(|started| {
                    if let Some(session) = started.session {
                        if let Some(shell) = shell_of(&me) {
                            let id = session.id.clone();
                            // (the last 20 kept: older ones are listed in the left bar again)
                            let _ = shell.settings.update(|s| {
                                let all = s.meta_chats.get_or_insert_with(Vec::new);
                                all.push(id);
                                let over = all.len().saturating_sub(20);
                                all.drain(..over);
                            });
                        }
                        *me.link.chat.borrow_mut() = Some(HostItem { host: host.clone(), id: session.id });
                        me.fresh.set(false);
                    }
                }),
                // (shown at once, as the host tells its other windows: it doesn't tell the one that sent it)
                (None, Some(chat)) => client.send_chat(&chat.id, &text).await.map(|uuid| network.said(&chat.host, &chat.id, &uuid, &text)),
                (None, None) => Ok(()),
            };
            me.starting.set(false);
            if let Err(e) = done {
                me.pending.borrow_mut().failed(sequence);
                me.sync_hint();
                if me.input.buffer().char_count() == 0 {
                    me.input.buffer().set_text(&text);
                    me.input.buffer().place_cursor(&me.input.buffer().end_iter());
                }
                me.noted(meta::start_error(e.to_string()));
            }
            if let Some(shell) = shell_of(&me) {
                me.refresh(&shell);
                shell.sidebar.fill(&shell);
            }
        });
    }

    pub(crate) fn preview_working(&self) {
        self.pending.borrow_mut().begin("Open a new terminal on the right", self.answers.borrow().len());
        self.sync_hint();
    }

    pub(crate) fn sync_hint(&self) {
        let pending = self.pending.borrow();
        let text = if self.statusbar.is_visible() { "" } else { pending.text() };
        // (what was sent, dim in the shell's box till Meta's answered, its working dots after it: still … before
        // its turn's begun)
        let markup = if text.is_empty() {
            String::new()
        } else {
            let dots = self.dots_markup.borrow().clone().unwrap_or_else(|| "···".into());
            format!("{}  {dots}", glib::markup_escape_text(text))
        };
        if self.hint.label().as_str() != markup {
            self.hint.set_markup(&markup);
        }
        self.hint.set_visible(!self.caption.get_visible() && !text.is_empty() && self.input.buffer().char_count() == 0);
    }

    pub(crate) fn noted(&self, text: String) {
        self.note.set_label(&text);
        self.note.set_visible(true);
    }

    /// The last conversation, if there's one and none's going here: taken up again (its host attached to with its
    /// tools, so they're this window's).
    fn resume(self: &Rc<Self>, shell: &Rc<Shell>) {
        // (only the window that answers Meta's tools, once its page is looked at: not every window at its start)
        // (not while a new conversation's starting: it's the one, not the last)
        if self.fresh.get() || self.link.chat.borrow().is_some() || self.resuming.get() || self.starting.get() || !self.below.is_mapped() || !answers(self) {
            return;
        }
        let (Some(last), Some(host)) = (shell.settings.current().meta_chats.and_then(|c| c.last().cloned()), shell.here()) else {
            return;
        };
        let Some(client) = shell.network.client(&host) else { return };
        self.resuming.set(true);
        let (me, weak) = (Rc::clone(self), Rc::downgrade(shell));
        glib::spawn_future_local(async move {
            let attached = client.attach_app_tools(&last).await;
            me.resuming.set(false);
            match attached {
                // (a send meanwhile started one of its own: that's the one)
                // (rotated meanwhile: the new conversation's, not the last one's)
                Ok(()) if me.link.chat.borrow().is_none() && !me.fresh.get() => *me.link.chat.borrow_mut() = Some(HostItem { host, id: last }),
                Ok(()) => {}
                // (gone, or not this host's: let go of, so the next message starts a new conversation)
                Err(_) => {
                    if let Some(shell) = weak.upgrade() {
                        let _ = shell.settings.update(|s| s.meta_chats.get_or_insert_with(Vec::new).retain(|c| *c != last));
                    }
                }
            }
            if let Some(shell) = weak.upgrade() {
                me.refresh(&shell);
            }
            if me.send_after.replace(false) {
                me.send();
            }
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
        let Some(chat) = self.chat() else {
            return self.draw_meters(shell, None);
        };
        // (read again only as its transcript's grown: each change of the network's comes here)
        let size = shell.network.read(|app| {
            let t = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
            Some(t.size + t.live.len() as u64)
        });
        let Some(size) = size else { return self.draw_meters(shell, None) };
        if size == self.drawn.get() {
            return self.draw_meters(shell, self.spent.get());
        }
        let Some(history) = shell.network.read(|app| Some(ChatHistory::read(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?))) else {
            return;
        };
        self.drawn.set(size);
        self.spent.set(history.cost);
        // (the app's index Meta's first message carries isn't the user's to see: what they said, before it)
        let blocks: Vec<Arc<ChatBlock>> = history
            .blocks
            .into_iter()
            .map(|b| match b {
                ChatBlock::User(t) => ChatBlock::User(meta::said_of(&t)),
                other => other,
            })
            .map(Arc::new)
            .collect();
        // (a new conversation's first message: shown above Meta's answer till its transcript has it)
        let mut blocks = blocks;
        if blocks.iter().any(|b| matches!(b.as_ref(), ChatBlock::User(_))) {
            self.first_said.borrow_mut().take();
        } else if let Some(said) = self.first_said.borrow().clone() {
            blocks.insert(0, Arc::new(ChatBlock::User(said)));
        }
        let replies:Vec<_>=blocks.iter().filter_map(|b|if let ChatBlock::Reply(s)=b.as_ref(){Some(s.clone())}else{None}).collect();
        self.echo.set_visible(!self.statusbar.is_visible() && replies.last().is_some_and(|v|!v.is_empty()));
        self.echo.set_text(replies.last().map(String::as_str).unwrap_or_default());
        self.answers.replace(replies);
        self.draw_meters(shell, history.cost);
        self.transcript.sync(&blocks, false, &self.stick, &self.scroller);
    }

    /// Its working dots (asking, quiet), moved each step while Meta's at it.
    fn draw_dots(&self, shell: &Rc<Shell>) {
        let chat = self.chat();
        let (dots, state) = shell.network.read(|app| {
            let state = chat.as_ref().and_then(|c| app.session(c)).and_then(|s| s.state);
            (self.dots_clock.borrow_mut().read(app, chat.as_ref()), state)
        });
        // (a message waiting on a start that never came given up on as time goes, not only as the host says something)
        self.pending.borrow_mut().update(state, self.answers.borrow().len());
        self.dots.set_visible(dots != client_core::dots::Dots::None);
        self.dots.set_markup(&dots.markup());
        for class in ["dots-asking", "dots-quiet"] {
            self.dots.remove_css_class(class);
        }
        if let Some(class) = dots.class() {
            self.dots.add_css_class(class);
        }
        *self.dots_markup.borrow_mut() = (dots != client_core::dots::Dots::None).then(|| dots.markup());
        self.sync_hint();
    }

    /// The rest of its status bar, as the chat's changes: its model, what it's cost (cost: its transcript's, read as
    /// it changed), how much of its context it's used.
    fn draw_meters(&self, shell: &Rc<Shell>, cost: Option<f64>) {
        let chat = self.chat();
        let settings = shell.settings.current();
        let (session, offered) = shell.network.read(|app| {
            (chat.as_ref().and_then(|c| app.session(c)).cloned(), client_core::meta_settings::models(&settings, app))
        });
        self.pending.borrow_mut().update(session.as_ref().and_then(|s| s.state), self.answers.borrow().len());
        self.sync_hint();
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

    /// Over the box, while changes Meta made in the left bar aren't kept: how many, Keep and Undo (metatools'
    /// changes bar). Each call's own are on its card (call_controls).
    fn draw_actions(self: &Rc<Self>, env: &GtkEnv) {
        while let Some(child) = self.actions.first_child() {
            self.actions.remove(&child);
        }
        let unkept = self.journal.unkept();
        if unkept.is_empty() {
            return;
        }
        let line = gtk::Box::builder().spacing(8).css_classes(["changes-bar"]).build();
        line.append(
            &gtk::Label::builder()
                .label(say("meta.changes", &[("n", client_core::copy::Arg::Number(unkept.len() as f64))]))
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["caption"])
                .build(),
        );
        let ids: Vec<String> = unkept.iter().map(|a| a.id.clone()).collect();
        let keep = gtk::Button::builder().label(say("meta.keep", &[])).css_classes(["flat"]).build();
        let (me, envw, kept) = (Rc::downgrade(self), env.0.clone(), ids.clone());
        keep.connect_clicked(move |_| {
            if let (Some(me), Some(shell)) = (me.upgrade(), envw.upgrade()) {
                me.journal.keep(&kept);
                me.draw_actions(&GtkEnv(Rc::downgrade(&shell)));
            }
        });
        let undo = gtk::Button::builder().label(say("common.undo", &[])).css_classes(["flat"]).build();
        let (me, envw) = (Rc::downgrade(self), env.0.clone());
        undo.connect_clicked(move |_| {
            if let (Some(me), Some(shell)) = (me.upgrade(), envw.upgrade()) {
                me.undo_many(&shell, ids.clone(), true, None);
            }
        });
        line.append(&keep);
        line.append(&undo);
        self.actions.append(&line);
    }

    /// Those actions undone (or done again), newest first, as Meta's undo and redo do; then drawn again (and done: a
    /// card's own controls drawn again).
    fn undo_many(self: &Rc<Self>, shell: &Rc<Shell>, ids: Vec<String>, undo: bool, done: Option<Rc<dyn Fn()>>) {
        let (me, network, env) = (Rc::clone(self), shell.network.clone(), GtkEnv(Rc::downgrade(shell)));
        glib::spawn_future_local(async move {
            let settings = env.settings();
            let tool = if undo { "undo" } else { "redo" };
            // (undone newest first, done again oldest first: as they were done)
            let order: Vec<&String> = if undo { ids.iter().rev().collect() } else { ids.iter().collect() };
            for id in order {
                let result = meta::call(&me.journal, &env, &network, &settings, tool, serde_json::json!({"action": id})).await;
                if result.is_error {
                    me.noted(result.content.iter().filter_map(|c| c.as_text()).collect::<Vec<_>>().join(" "));
                    break;
                }
            }
            me.draw_actions(&env);
            if let Some(done) = done {
                done();
            }
        });
    }
}

/// A Meta call's card's Keep and Undo (Redo, once undone), for what it changed, together (metacards.batch_controls):
/// None for a call that changed nothing, or not Meta's.
pub(crate) fn call_controls(shell: &Rc<Shell>, name: &str, input: &serde_json::Value) -> Option<gtk::Box> {
    let key = meta::call_key(name, input);
    if shell.meta.journal.batch(&key).is_empty() {
        return None;
    }
    let holder = gtk::Box::builder().spacing(2).valign(gtk::Align::Center).build();
    fill_controls(shell, &holder, key);
    Some(holder)
}

fn fill_controls(shell: &Rc<Shell>, holder: &gtk::Box, key: String) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
    let batch = shell.meta.journal.batch(&key);
    let done: Vec<String> = batch.iter().filter(|a| !a.undone).map(|a| a.id.clone()).collect();
    let all: Vec<String> = batch.iter().map(|a| a.id.clone()).collect();
    holder.set_tooltip_text(Some(&batch.iter().map(|a| a.label.clone()).collect::<Vec<_>>().join("\n")));
    let button = |icon: &str, tip: String| {
        gtk::Button::builder().icon_name(icon).tooltip_text(tip).valign(gtk::Align::Center).css_classes(["flat", "meta-batch"]).build()
    };
    let again: Rc<dyn Fn()> = {
        let (weak, holder, key) = (Rc::downgrade(shell), holder.downgrade(), key.clone());
        Rc::new(move || {
            if let (Some(shell), Some(holder)) = (weak.upgrade(), holder.upgrade()) {
                fill_controls(&shell, &holder, key.clone());
            }
        })
    };
    if batch.iter().any(|a| !a.undone && !a.kept) {
        let keep = button("object-select-symbolic", say("meta.keep", &[]));
        let (weak, k, again) = (Rc::downgrade(shell), key.clone(), Rc::clone(&again));
        keep.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                // (as the journal has them now: one undone since isn't kept)
                let ids: Vec<String> = shell.meta.journal.batch(&k).into_iter().filter(|a| !a.undone).map(|a| a.id).collect();
                shell.meta.journal.keep(&ids);
                shell.meta.draw_actions(&GtkEnv(Rc::downgrade(&shell)));
                again();
            }
        });
        holder.append(&keep);
    }
    let (icon, tip, undo) = if done.is_empty() {
        ("edit-redo-symbolic", say("common.redo", &[]), false)
    } else {
        ("edit-undo-symbolic", say("common.undo", &[]), true)
    };
    let _ = all;
    let b = button(icon, tip);
    let (weak, k) = (Rc::downgrade(shell), key.clone());
    b.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            // (as the journal has them now: the bar's Undo may have undone them since this was drawn)
            let ids: Vec<String> = shell.meta.journal.batch(&k).into_iter().filter(|a| a.undone != undo).map(|a| a.id).collect();
            shell.meta.undo_many(&shell, ids, undo, Some(Rc::clone(&again)));
        }
    });
    holder.append(&b);
}


thread_local! {
    /// Each window's Meta page, by its window.
    static SHELL: RefCell<Vec<(Weak<MetaPage>, Weak<Shell>)>> = RefCell::default();
}

/// Whether page is the one that answers Meta's tools: the first window's still open.
fn answers(page: &Rc<MetaPage>) -> bool {
    SHELL.with(|s| {
        s.borrow()
            .iter()
            .find(|(p, sh)| p.upgrade().is_some() && sh.upgrade().is_some())
            .and_then(|(p, _)| p.upgrade())
            .is_some_and(|p| Rc::ptr_eq(&p, page))
    })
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

impl MetaPage {
    /// Its column as Full-width text says, as the chat's is.
    pub(crate) fn set_full_width(&self, full: bool) {
        self.transcript.set_full_width(full);
    }

    /// Where its forms go (a scene's, open_form's).
    pub(crate) fn forms_box(&self) -> gtk::Box {
        self.forms.clone()
    }
}

impl meta::Env for GtkEnv {
    fn frame(&self,args:&serde_json::Value)->Result<String,String>{
        let shell=self.0.upgrade().ok_or("Window closed")?;
        crate::frames::command(&shell,args)
    }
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

    fn open_form(&self, id: &str, name: &str, values: &client_core::meta_forms::Values) -> Result<(), String> {
        let shell = self.0.upgrade().ok_or("the window's gone")?;
        crate::meta_forms::open(&shell, &shell.meta.forms, id, name, values)
    }

    fn fill_form(&self, id: &str, values: &client_core::meta_forms::Values) -> Result<(String, client_core::meta_forms::Values), String> {
        let shell = self.0.upgrade().ok_or("the window's gone")?;
        crate::meta_forms::fill(&shell, id, values)
    }

    fn show(&self, what: &str, items: &[HostItem]) {
        let Some(shell) = self.0.upgrade() else { return };
        let page = &shell.meta;
        page.shown_clear();
        // (Meta's changelog: its link, opening the app's changelog)
        if what == "changelog" {
            let button = gtk::Button::builder().label(format!("{} ›", say("changelog.title", &[]))).halign(gtk::Align::Start).css_classes(["flat"]).build();
            let weak = Rc::downgrade(&shell);
            button.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    crate::dialogs::changelog(&shell, None);
                }
            });
            page.shown.append(&button);
            return;
        }
        // (a button for the user to press, for what Meta doesn't do itself: open a host, move a chat to the trash)
        if let Some(key) = what.strip_prefix("button:host:") {
            let button = gtk::Button::builder()
                .label(say("meta.open_item", &[("name", shell.host_name(key).into())]))
                .halign(gtk::Align::Start)
                .css_classes(["suggested-action"])
                .build();
            let (weak, key) = (Rc::downgrade(&shell), key.to_owned());
            button.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    shell.sidebar.pick_new_host(&key);
                    shell.refresh();
                }
            });
            page.shown.append(&button);
            return;
        }
        if what == "button:trash"
            && let Some(item) = items.first()
        {
            let title = shell.network.read(|app| app.session(item).map(client_core::desktop::chat_title)).unwrap_or_default();
            let named = if title.is_empty() { say("common.untitled", &[]) } else { title.clone() };
            let button = gtk::Button::builder()
                .label(format!("{}…", say("trash.move_title", &[("title", named.as_str().into())])))
                .halign(gtk::Align::Start)
                .css_classes(["destructive-action"])
                .build();
            let (weak, item) = (Rc::downgrade(&shell), item.clone());
            button.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    crate::row_menu::ask_trash(&shell, &item, &named);
                }
            });
            page.shown.append(&button);
            return;
        }
        if let Some(name) = what.strip_prefix("setting:") {
            // (its row: in Settings, where it's set; opened at the page that has it)
            // (its title, opening Settings: where its row is)
            let title = meta::setting_title(name).unwrap_or_else(|| name.to_owned());
            let button = gtk::Button::builder().label(format!("{title} ›")).halign(gtk::Align::Start).css_classes(["flat"]).build();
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
