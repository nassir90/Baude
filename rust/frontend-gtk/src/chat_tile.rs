//! A chat in a pane of its own, split beside the window's chat or another (owner, 2026-12-13: "people put multiple
//! chats on one window all the time… multiple claude code instances in tmux"): its conversation, selectable as the
//! chat's is, and a message box that sends to it. The window's own chat still answers what any of them asks; a tile
//! only reads and writes.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    sync::Arc,
};

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    state::HostItem,
};
use adw::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{app::Shell, chat::TranscriptView};

pub(crate) struct ChatTile {
    pub(crate) root: gtk::Box,
    pub(crate) header: adw::HeaderBar,
    title: gtk::Label,
    chat: RefCell<HostItem>,
    transcript: TranscriptView,
    scroller: gtk::ScrolledWindow,
    stick: Cell<bool>,
    input: gtk::TextView,
    stop: gtk::Button,
    note: gtk::Label,
    /// What it was last drawn from (its transcript's size), so it's drawn again only as that changes.
    drawn: Cell<u64>,
    shell: Weak<Shell>,
}

impl ChatTile {
    /// A tile showing chat, attached to it (not answering its asks: the window's chat does).
    pub(crate) fn new(shell: &Rc<Shell>, chat: HostItem) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("chat-tile");
        let transcript = TranscriptView::new();
        let conversation = gtk::Box::new(gtk::Orientation::Vertical, 0);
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
        let below = gtk::Box::new(gtk::Orientation::Vertical, 4);
        below.set_margin_start(12);
        below.set_margin_end(12);
        below.set_margin_bottom(10);
        below.set_margin_top(6);
        let note = gtk::Label::builder().xalign(0.0).wrap(true).css_classes(["error", "caption"]).visible(false).build();
        below.append(&note);
        let write = crate::markdown_input::message_box(&say("chat_tile.send_tip", &[]));
        let stop = gtk::Button::builder()
            .icon_name("media-playback-stop-symbolic")
            .tooltip_text(say("chat_tile.stop", &[]))
            .css_classes(["composer-send"])
            .margin_end(write.send.margin_end())
            .margin_bottom(write.send.margin_bottom())
            .valign(gtk::Align::End)
            .visible(false)
            .build();
        write.actions.prepend(&stop);
        below.append(&write.root);
        root.append(&below);
        let title = gtk::Label::builder().ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["title"]).build();
        let header = adw::HeaderBar::builder().show_start_title_buttons(false).show_end_title_buttons(false).build();
        // (its title picks the chat it shows: the chats last used first, a search over their titles)
        let picker = gtk::MenuButton::builder().child(&title).css_classes(["flat"]).tooltip_text(say("chat_tile.pick_tip", &[])).build();
        let pop = gtk::Popover::new();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 6);
        let search = gtk::SearchEntry::builder().placeholder_text(say("chat_tile.search", &[])).build();
        let list = gtk::ListBox::builder().css_classes(["navigation-sidebar"]).build();
        let scroll = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_width(280)
            .max_content_height(360)
            .propagate_natural_height(true)
            .child(&list)
            .build();
        column.append(&search);
        column.append(&scroll);
        pop.set_child(Some(&column));
        picker.set_popover(Some(&pop));
        header.set_title_widget(Some(&picker));
        let tile = Rc::new(Self {
            root,
            header,
            title,
            chat: RefCell::new(chat),
            transcript,
            scroller,
            stick: Cell::new(true),
            input: write.input.clone(),
            stop: stop.clone(),
            note,
            drawn: Cell::new(u64::MAX),
            shell: Rc::downgrade(shell),
        });
        let weak = Rc::downgrade(&tile);
        write.send.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                t.send()
            }
        });
        let weak = Rc::downgrade(&tile);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(t) = weak.upgrade() else { return glib::Propagation::Proceed };
            match key {
                gdk::Key::Return | gdk::Key::KP_Enter if !state.contains(gdk::ModifierType::SHIFT_MASK) => {
                    t.send();
                    glib::Propagation::Stop
                }
                gdk::Key::Escape if t.stop.is_visible() => {
                    t.interrupt();
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            }
        });
        tile.input.add_controller(keys);
        let weak = Rc::downgrade(&tile);
        stop.connect_clicked(move |_| {
            if let Some(t) = weak.upgrade() {
                t.interrupt()
            }
        });
        let (weak, l, se) = (Rc::downgrade(&tile), list.downgrade(), search.downgrade());
        let fill = Rc::new(move || {
            let (Some(t), Some(l), Some(se)) = (weak.upgrade(), l.upgrade(), se.upgrade()) else { return };
            let Some(shell) = t.shell.upgrade() else { return };
            while let Some(row) = l.first_child() {
                l.remove(&row);
            }
            let chats = shell.network.read(|app| client_core::chat_tiles::pickable(app, &se.text(), 40));
            for (item, title) in chats {
                let label = gtk::Label::builder().label(&title).xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
                let row = gtk::ListBoxRow::builder().child(&label).build();
                unsafe { row.set_data("chat", item) };
                l.append(&row);
            }
        });
        let f = Rc::clone(&fill);
        pop.connect_show(move |_| f());
        let f = Rc::clone(&fill);
        search.connect_search_changed(move |_| f());
        let (weak, p) = (Rc::downgrade(&tile), pop.downgrade());
        list.connect_row_activated(move |_, row| {
            let chat = unsafe { row.data::<HostItem>("chat").map(|c| c.as_ref().clone()) };
            if let (Some(t), Some(chat)) = (weak.upgrade(), chat) {
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                t.show(chat);
            }
        });
        let l = list.downgrade();
        search.connect_activate(move |_| {
            if let Some(row) = l.upgrade().and_then(|l| l.row_at_index(0)) {
                row.emit_activate();
            }
        });
        tile.attach(shell);
        tile.refresh(shell);
        tile
    }

    /// Shown instead: chat, its conversation drawn afresh.
    pub(crate) fn show(self: &Rc<Self>, chat: HostItem) {
        let Some(shell) = self.shell.upgrade() else { return };
        if chat == self.chat() {
            return;
        }
        *self.chat.borrow_mut() = chat;
        self.drawn.set(u64::MAX);
        self.stick.set(true);
        self.noted(String::new());
        self.transcript.sync(&[], true, &self.stick, &self.scroller);
        self.attach(&shell);
        self.refresh(&shell);
    }

    pub(crate) fn chat(&self) -> HostItem {
        self.chat.borrow().clone()
    }

    /// Its transcript fetched and kept coming (its host tells it of each change). This window answers its asks, as it
    /// does for any chat it opens: attaching without would take the window off the chat's answerers (the host's
    /// attach), and the window's own chat, if it's the same, would wait on asks no one sees.
    fn attach(self: &Rc<Self>, shell: &Rc<Shell>) {
        let chat = self.chat();
        let Some(client) = shell.network.client(&chat.host) else {
            return self.noted(say("chat_tile.host_away", &[("host", chat.host.as_str().into())]));
        };
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if let Err(e) = client.attach_chat(&chat.id, true).await
                && let Some(me) = me.upgrade()
                && me.chat() == chat
            {
                me.noted(e.to_string());
            }
        });
    }

    fn noted(&self, text: String) {
        self.note.set_text(&text);
        self.note.set_visible(!text.is_empty());
    }

    /// Drawn again as its transcript has grown; its title and whether it's working as its host says.
    pub(crate) fn refresh(&self, shell: &Rc<Shell>) {
        let chat = self.chat();
        let (title, busy, size) = shell.network.read(|app| {
            let session = app.session(&chat);
            let title = session.map(client_core::desktop::chat_title).unwrap_or_else(|| say("sidebar.new_session", &[]));
            let busy = session.is_some_and(|s| {
                matches!(s.state, Some(client_core::wire::types::SessionState::Working | client_core::wire::types::SessionState::Waiting))
            });
            let size = app
                .hosts
                .remotes
                .get(&chat.host)
                .and_then(|h| h.transcripts.get(&chat.id))
                .map(|t| t.size + t.live.len() as u64);
            (title, busy, size)
        });
        self.title.set_text(&title);
        self.stop.set_visible(busy);
        let Some(size) = size else { return };
        if size == self.drawn.get() {
            return;
        }
        let Some(history) = shell.network.read(|app| {
            Some(ChatHistory::read(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?))
        }) else {
            return;
        };
        // (its first draw (or a new chat's): from its end, as the chat opens a long transcript)
        let first = self.drawn.replace(size) == u64::MAX;
        let blocks: Vec<Arc<ChatBlock>> = history.blocks.into_iter().map(Arc::new).collect();
        self.transcript.sync(&blocks, first, &self.stick, &self.scroller);
    }

    fn send(self: &Rc<Self>) {
        let text = crate::markdown_input::text(&self.input).trim().to_owned();
        let Some(shell) = self.shell.upgrade() else { return };
        if text.is_empty() {
            return;
        }
        let chat = self.chat();
        let Some(client) = shell.network.client(&chat.host) else {
            return self.noted(say("chat_tile.host_away", &[("host", chat.host.as_str().into())]));
        };
        self.noted(String::new());
        self.input.buffer().set_text("");
        self.stick.set(true);
        let (me, network) = (Rc::downgrade(self), shell.network.clone());
        glib::spawn_future_local(async move {
            match client.send_chat(&chat.id, &text).await {
                // (shown at once: the host tells only the chat's other windows)
                Ok(uuid) => network.said(&chat.host, &chat.id, &uuid, &text),
                Err(e) => {
                    if let Some(me) = me.upgrade().filter(|me| me.chat() == chat) {
                        // (given back to the box when nothing's been typed since, never lost)
                        if me.input.buffer().char_count() == 0 {
                            me.input.buffer().set_text(&text);
                        }
                        me.noted(e.to_string());
                    }
                }
            }
        });
    }

    fn interrupt(self: &Rc<Self>) {
        let Some(shell) = self.shell.upgrade() else { return };
        let chat = self.chat();
        let Some(client) = shell.network.client(&chat.host) else { return };
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            if let Err(e) = client.stop_chat(&chat.id).await
                && let Some(me) = me.upgrade()
                && me.chat() == chat
            {
                me.noted(e.to_string());
            }
        });
    }
}

/// The chat a tile's to show: named (its session id, or a title it contains) or else the window's own.
pub(crate) fn chat_named(shell: &Rc<Shell>, named: Option<&str>) -> Result<HostItem, String> {
    let selected = shell.view.borrow().selected_chat.clone();
    shell.network.read(|app| client_core::chat_tiles::named(app, selected.as_ref(), named))
}
