//! The Inbox page (inboxview.py, schema/ui/Inbox.page.json), drawn from client-core's `inbox`, as Baude for the
//! Web's: each ask a card (its title, who asked and when, its body, its form and buttons, a box to write under it,
//! Dismiss), those whose answer's written but not yet taken, then Warnings, Pending requests and Running.
//!
//! The Ongoing rows (Pending, Running) are one button each, a run's lines inside it, so the whole row lights and
//! answers a click as one (BaudeInternal#630); each has a leading slot of one width (a Bot's face, or nothing) and
//! a dot slot of one width at its end, whatever else it carries, so faces and dots line up down the list
//! (BaudeInternal#631).

use std::{cell::RefCell, collections::HashMap, future::Future, rc::Rc};

use client_core::{
    connection::{Client, Error},
    copy::say,
    desktop::Dot,
    inbox::{self, AskRef, ChatRef, Filters, Inbox, Warning},
    inboxask,
    side_panel::tasks::{self as forms, Field, FormValue},
    state::HostItem,
    wire::types::{InboxAskStatus, InboxButton, InboxButtonStyle},
};
use adw::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{
    app::Shell,
    widgets::{column, margins, paragraph},
};

/// The leading slot's width (a Bot's face) and the dot slot's, the same on every Ongoing row.
const FACE: i32 = 20;
const DOT: i32 = 12;
/// The Inbox's column without Full-width text.
const INBOX_MAX: i32 = 820;

pub struct InboxPage {
    /// The list, or one ask opened on a page of its own (inboxview.AskPage).
    pub root: gtk::Stack,
    pub scroller: gtk::ScrolledWindow,
    list: gtk::Box,
    /// The opened ask's page: its title bar, then the ask at the width there is and its thread's history.
    page_title: gtk::Label,
    page_column: gtk::Box,
    /// The opened ask's foot: its box to write in.
    page_foot: gtk::Box,
    /// The foot's column (the reply box's): as wide as the ask's, Full-width text or not.
    foot_clamp: adw::Clamp,
    page_clamp: adw::Clamp,
    /// The ask opened, and what it was drawn from (drawn again only as that changes).
    open: RefCell<Option<HostItem>>,
    open_drawn: RefCell<Option<AskRef>>,
    /// The opened ask's box (focused as it's opened).
    reply_box: RefCell<Option<glib::WeakRef<gtk::TextView>>>,
    /// Its column: the chat's width, or the window's with Full-width text (set_full_width).
    clamp: adw::Clamp,
    shown: RefCell<Option<Inbox>>,
    /// What's typed into each ask's form, by ask id, kept as the page is drawn again.
    values: RefCell<HashMap<String, Vec<FormValue>>>,
    /// Over the list: its search and its Bots and Hosts filters (inboxview.InboxPage), wired once a shell's there,
    /// the filters' lists made again only as what they list changes.
    search: gtk::SearchEntry,
    bots_menu: gtk::MenuButton,
    hosts_menu: gtk::MenuButton,
    wired: std::cell::Cell<bool>,
    /// The asks picked to be dismissed together (Shift/⌘-click on one's title: BaudeInternal#665).
    picked: RefCell<Vec<HostItem>>,
    /// The words the list is shaded for.
    shaded: RefCell<String>,
    filters_for: RefCell<Option<(Vec<String>, Vec<(String, String)>, Vec<String>, Vec<String>)>>,
    /// Asks' pictures being fetched, or that failed and when (asked again 30 s on), by host, ask, version, name.
    fetching: RefCell<HashMap<(String, String, usize, String), Option<std::time::Instant>>>,
}

impl InboxPage {
    pub fn new() -> Rc<Self> {
        let list = column(12);
        // (its search and filters over it, as the left bar's: inboxview.InboxPage's)
        let top = gtk::Box::builder().spacing(6).build();
        let search = gtk::SearchEntry::builder().placeholder_text(say("inbox.search", &[])).hexpand(true).build();
        top.append(&search);
        let filter = |tip: String| gtk::MenuButton::builder().valign(gtk::Align::Center).tooltip_text(tip).css_classes(["flat", "dim-label", "caption"]).build();
        let bots_menu = filter(say("inbox.bots_tip", &[]));
        let hosts_menu = filter(say("subscriptions.hosts", &[]));
        top.append(&bots_menu);
        top.append(&hosts_menu);
        let outer = column(12);
        margins(&outer, 24, 16);
        outer.append(&top);
        outer.append(&list);
        let clamp = adw::Clamp::builder().maximum_size(INBOX_MAX).child(&outer).build();
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .hexpand(true)
            .child(&clamp)
            .css_classes(["inbox-page"])
            .build();
        // (an ask opened: back to the list at its top left, its title beside it; the ask under, as wide as there is)
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        let bar = gtk::Box::builder().spacing(8).margin_start(12).margin_end(12).margin_top(8).margin_bottom(4).build();
        let back = gtk::Button::builder().icon_name("go-previous-symbolic").tooltip_text(say("inbox.title", &[])).css_classes(["flat"]).build();
        bar.append(&back);
        let page_title = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["heading"]).build();
        bar.append(&page_title);
        page.append(&bar);
        let page_column = column(14);
        margins(&page_column, 28, 18);
        let page_clamp = adw::Clamp::builder().maximum_size(INBOX_MAX).child(&page_column).build();
        page.append(&gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).hexpand(true).child(&page_clamp).css_classes(["inbox-page"]).build());
        // (the box you write in stays at the page's foot, its ask scrolling over it: inboxview.AskPage)
        let page_foot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(20).margin_end(20).margin_bottom(10).build();
        let foot_clamp = adw::Clamp::builder().maximum_size(INBOX_MAX).child(&page_foot).build();
        page.append(&foot_clamp);
        let root = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        root.add_named(&scroller, Some("list"));
        root.add_named(&page, Some("ask"));
        let me = Rc::new(Self {
            root,
            scroller,
            list,
            page_title,
            page_column,
            page_foot,
            foot_clamp,
            page_clamp,
            open: RefCell::default(),
            open_drawn: RefCell::default(),
            reply_box: RefCell::default(),
            clamp,
            shown: RefCell::default(),
            values: RefCell::default(),
            fetching: RefCell::default(),
            search,
            bots_menu,
            hosts_menu,
            wired: std::cell::Cell::new(false),
            picked: RefCell::default(),
            shaded: RefCell::default(),
            filters_for: RefCell::default(),
        });
        let weak = Rc::downgrade(&me);
        back.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                me.back();
            }
        });
        me
    }

    /// An ask opened on its own page (a click on its title in the list).
    pub fn open_ask(self: &Rc<Self>, shell: &Rc<Shell>, item: HostItem) {
        *self.open.borrow_mut() = Some(item);
        self.open_drawn.borrow_mut().take();
        self.draw_page(shell);
        self.root.set_visible_child_name("ask");
        // (its box ready to write in: no click to start)
        let reply = self.reply_box.borrow().clone();
        glib::idle_add_local_once(move || {
            if let Some(input) = reply.and_then(|r| r.upgrade()) {
                input.grab_focus();
            }
        });
    }

    /// The list's first ask opened (the inbox-ask scene).
    pub fn open_first(self: &Rc<Self>, shell: &Rc<Shell>) {
        self.refresh(shell);
        let first = self.shown.borrow().as_ref().and_then(|i| i.asks.first().map(AskRef::item));
        if let Some(item) = first {
            self.open_ask(shell, item);
        }
    }

    /// Back to the list.
    pub fn back(&self) {
        self.open.borrow_mut().take();
        self.open_drawn.borrow_mut().take();
        self.root.set_visible_child_name("list");
    }

    /// The opened ask's page drawn, if it's changed: as its host has it now; answered or withdrawn meanwhile (here, on
    /// another head, by a Bot), it says it's no longer waiting, its buttons gone.
    fn draw_page(self: &Rc<Self>, shell: &Rc<Shell>) {
        let Some(item) = self.open.borrow().clone() else { return };
        let found = self.shown.borrow().as_ref().and_then(|inbox| {
            inbox.asks.iter().chain(&inbox.replied).find(|a| a.item() == item).cloned()
        });
        let drawn = self.open_drawn.borrow().clone();
        let (ask, gone) = match found {
            Some(ask) => (ask, false),
            None => match drawn {
                Some(mut ask) => {
                    ask.ask.status = InboxAskStatus::Answered;
                    (ask, true)
                }
                None => return self.back(),
            },
        };
        if !gone && self.open_drawn.borrow().as_ref() == Some(&ask) {
            return;
        }
        for holder in [&self.page_column, &self.page_foot] {
            while let Some(child) = holder.first_child() {
                holder.remove(&child);
            }
        }
        self.page_title.set_label(&ask.title());
        if gone {
            // (answered elsewhere, or by a Bot, while it was open: its buttons gone, as Python's banner says)
            self.page_column.append(&adw::Banner::builder().title(say("inbox.gone", &[])).revealed(true).build());
        }
        self.page_column.append(&self.ask_card(shell, &ask, true));
        // (its earlier versions, oldest first, folded at its foot: what it was before it was put anew)
        let earlier = &ask.ask.versions[..ask.ask.versions.len().saturating_sub(1)];
        if !earlier.is_empty() {
            let history = gtk::Expander::builder().label(say("inbox.thread_history", &[])).build();
            let thread = column(10);
            thread.set_margin_top(10);
            for v in earlier {
                let item = column(8);
                item.add_css_class("ask-thread-item");
                let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                head.append(&gtk::Label::builder().label(say("inbox.version_n", &[("n", v.n.as_ref().and_then(|n| n.as_i64()).unwrap_or(0).into())])).css_classes(["heading"]).build());
                let at = v.at.as_f64().unwrap_or(0.0);
                head.append(&gtk::Label::builder().label(inbox::clock_when(at, client_core::rt::now())).css_classes(["dim-label", "caption"]).hexpand(true).xalign(0.0).build());
                item.append(&head);
                item.append(&crate::chat::markdown(&v.body));
                thread.append(&item);
            }
            history.set_child(Some(&thread));
            self.page_column.append(&history);
        }
        *self.open_drawn.borrow_mut() = Some(ask);
    }

    /// The opened ask answered here (a button, or words sent): the next one still waiting opened, as the Inbox is read
    /// now, never one answered meanwhile; none left, the list.
    fn answered(self: &Rc<Self>, shell: &Rc<Shell>, item: &HostItem) {
        if self.open.borrow().as_ref() != Some(item) {
            return;
        }
        let was_at = self.shown.borrow().as_ref().and_then(|i| i.asks.iter().position(|a| a.item() == *item)).unwrap_or(0);
        let fresh = {
            let view = shell.view.borrow();
            let filters = Filters { query: &view.inbox_query, bots: &view.inbox_bots, hosts: &view.inbox_hosts };
            shell.network.read(|app| inbox::inbox(app, &filters, client_core::rt::now()))
        };
        match inbox::next_open(&fresh.asks, item, was_at) {
            Some(next) => {
                self.draw(shell, &fresh);
                *self.shown.borrow_mut() = Some(fresh);
                self.open_ask(shell, next);
            }
            None => self.back(),
        }
    }

    /// Full-width text (Settings): the column the window's width, as the chat's is; else its own width.
    pub fn set_full_width(&self, full: bool) {
        self.clamp.set_maximum_size(if full { 100_000 } else { INBOX_MAX });
        self.page_clamp.set_maximum_size(if full { 100_000 } else { INBOX_MAX });
        self.foot_clamp.set_maximum_size(if full { 100_000 } else { INBOX_MAX });
    }

    /// Drawn again if what it shows changed (the network's state, the view's search and filters).
    pub fn refresh(self: &Rc<Self>, shell: &Rc<Shell>) {
        self.wire_top(shell);
        self.fill_filters(shell);
        let now = client_core::rt::now();
        let inbox = {
            let view = shell.view.borrow();
            let filters = Filters {
                query: &view.inbox_query,
                bots: &view.inbox_bots,
                hosts: &view.inbox_hosts,
            };
            shell.network.read(|app| inbox::inbox(app, &filters, now))
        };
        if self.shown.borrow().as_ref() == Some(&inbox) {
            // (the same asks found for other words: those shaded)
            let query = shell.view.borrow().inbox_query.trim().to_owned();
            if *self.shaded.borrow() != query {
                crate::chat::shade(self.list.upcast_ref(), &query, None);
                *self.shaded.borrow_mut() = query;
            }
            return;
        }
        self.draw(shell, &inbox);
        *self.shown.borrow_mut() = Some(inbox);
        self.draw_page(shell);
    }

    /// The search typed into: the list drawn again for it (its words shaded in what's found, as every find's are).
    fn wire_top(self: &Rc<Self>, shell: &Rc<Shell>) {
        if self.wired.replace(true) {
            return;
        }
        let (page, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        self.search.connect_search_changed(move |entry| {
            let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else { return };
            shell.view.borrow_mut().inbox_query = entry.text().to_string();
            page.refresh(&shell);
        });
    }

    /// The Bots and Hosts filters' labels (all, or those picked) and lists (the one host list, as the left bar's
    /// filters: a click picks one, Shift/⌘-click adds, none picked is all), made again only as what they list changes.
    fn fill_filters(self: &Rc<Self>, shell: &Rc<Shell>) {
        let (bots, hosts) = shell.network.read(|app| {
            let hosts: Vec<(String, String)> = app.hosts.remotes.iter().map(|(k, r)| (k.clone(), r.label().unwrap_or(k).to_owned())).collect();
            (inbox::inbox_bots(app), hosts)
        });
        let (picked_bots, picked_hosts): (Vec<String>, Vec<String>) = {
            let view = shell.view.borrow();
            (view.inbox_bots.iter().cloned().collect(), view.inbox_hosts.iter().cloned().collect())
        };
        let label = |picked: &[String], name: &dyn Fn(&str) -> String, all: String| {
            if picked.is_empty() { all } else { picked.iter().map(|k| name(k)).collect::<Vec<_>>().join(", ") }
        };
        self.bots_menu.set_label(&label(&picked_bots, &|k| k.to_owned(), say("inbox.all_bots", &[])));
        let names: HashMap<String, String> = hosts.iter().cloned().collect();
        self.hosts_menu.set_label(&label(&picked_hosts, &|k| names.get(k).cloned().unwrap_or_else(|| k.to_owned()), say("subscriptions.all_hosts", &[])));
        // (its lists made again only as what they list or light changes, and never one that's open: a Shift-click's
        // pick keeps it open, lit there by the list itself; made again once it closes)
        let open = |m: &gtk::MenuButton| m.popover().is_some_and(|p| p.is_visible());
        if open(&self.bots_menu) || open(&self.hosts_menu) {
            return;
        }
        let key = (bots.clone(), hosts.clone(), picked_bots.clone(), picked_hosts.clone());
        if self.filters_for.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.filters_for.borrow_mut() = Some(key);
        let popover = |items: Vec<crate::host_list::Item>, picked: &[String], search: String, bots: bool| {
            let (page, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
            let on_pick: Rc<dyn Fn(String, bool)> = Rc::new(move |key, additive| {
                let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else { return };
                {
                    let mut view = shell.view.borrow_mut();
                    let picks = if bots { &mut view.inbox_bots } else { &mut view.inbox_hosts };
                    client_core::desktop::pick_filter(picks, &key, additive);
                }
                if !additive {
                    if bots { page.bots_menu.popdown() } else { page.hosts_menu.popdown() }
                }
                page.refresh(&shell);
            });
            let pop = gtk::Popover::new();
            pop.set_child(Some(&crate::host_list::list(items, picked, &search, true, on_pick)));
            let (page, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
            pop.connect_closed(move |_| {
                // (after: not while its own closed is being said)
                let (page, weak) = (page.clone(), weak.clone());
                glib::idle_add_local_once(move || {
                    if let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) {
                        page.fill_filters(&shell);
                    }
                });
            });
            pop
        };
        let bot_items = bots.into_iter().map(|b| crate::host_list::Item { key: b.clone(), name: b, icon: "avatar-default-symbolic".into() }).collect();
        self.bots_menu.set_popover(Some(&popover(bot_items, &picked_bots, say("inbox.search_bots", &[]), true)));
        let host_items = hosts.into_iter().map(|(key, name)| crate::host_list::Item { key, name, icon: "network-server-symbolic".into() }).collect();
        self.hosts_menu.set_popover(Some(&popover(host_items, &picked_hosts, say("subscriptions.search_hosts", &[]), false)));
    }

    fn draw(self: &Rc<Self>, shell: &Rc<Shell>, inbox: &Inbox) {
        while let Some(child) = self.list.first_child() {
            self.list.remove(&child);
        }
        // (the picks of asks no longer listed let go of; a bar over them to dismiss them, all or those picked)
        self.picked.borrow_mut().retain(|p| inbox.asks.iter().any(|a| a.item() == *p && !a.stopped() && a.ask.status == InboxAskStatus::Waiting));
        let dismissable = inbox.asks.iter().filter(|a| !a.stopped()).count();
        if dismissable > 1 || !self.picked.borrow().is_empty() {
            self.list.append(&self.dismiss_bar(shell, inbox));
        }
        for ask in &inbox.asks {
            let card = self.ask_card(shell, ask, false);
            if self.picked.borrow().contains(&ask.item()) {
                card.add_css_class("picked");
            }
            self.list.append(&card);
        }
        if !inbox.replied.is_empty() {
            self.list.append(&heading(&say("inbox.comment_pending", &[])));
            for ask in &inbox.replied {
                self.list.append(&self.ask_card(shell, ask, false));
            }
        }
        // (Dismissed, folded till it's opened (kept open or shut): the asks answered or withdrawn these two days, newest
        // first under a heading for each day, as the left bar's days: inboxview.fill_dismissed)
        if !inbox.dismissed.is_empty() {
            let open = shell.view.borrow().dismissed_inbox_open;
            let head = gtk::Box::builder().spacing(4).build();
            head.append(&gtk::Label::builder().label(say("inbox.dismissed", &[])).xalign(0.0).css_classes(["heading", "dim-label"]).build());
            head.append(&gtk::Image::from_icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" }));
            let toggle = gtk::Button::builder().child(&head).halign(gtk::Align::Start).margin_top(8).css_classes(["flat", "inbox-heading", "inbox-fold"]).build();
            let (page, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
            toggle.connect_clicked(move |_| {
                let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else { return };
                {
                    let mut view = shell.view.borrow_mut();
                    view.dismissed_inbox_open = !view.dismissed_inbox_open;
                }
                // (the same asks, folded or not: drawn again here, refresh sees nothing changed)
                let shown = page.shown.borrow().clone();
                if let Some(inbox) = shown {
                    page.draw(&shell, &inbox);
                }
            });
            self.list.append(&toggle);
            if open {
                for day in &inbox.dismissed {
                    self.list.append(&gtk::Label::builder().label(day.label.as_str()).xalign(0.0).margin_start(4).css_classes(["inbox-day", "dim-label", "caption-heading"]).build());
                    for ask in &day.asks {
                        self.list.append(&self.ask_card(shell, ask, false));
                    }
                }
            }
        }
        if !inbox.warnings.is_empty() {
            self.list.append(&heading(&say("usage_alerts.warnings", &[])));
            for warning in &inbox.warnings {
                self.list.append(&warning_row(shell, warning));
            }
        }
        for (title, rows, pending) in [
            (say("inbox.pending_requests", &[]), &inbox.pending, true),
            (say("signal.running", &[]), &inbox.running, false),
        ] {
            if rows.is_empty() {
                continue;
            }
            self.list.append(&heading(&title));
            let group = gtk::Box::builder()
                .orientation(gtk::Orientation::Vertical)
                .spacing(2)
                .css_classes(["inbox-ongoing"])
                .build();
            // (every row's actions one width, none or Allow and Deny, so the dots before them line up)
            let actions = gtk::SizeGroup::new(gtk::SizeGroupMode::Horizontal);
            // (a chat another started under it, hung by the sidebar's tree lines: sidebar::draw_tree)
            let mut tree = Vec::new();
            for row in rows {
                let (widget, anchor) = chat_row(shell, row, pending, &actions);
                group.append(&widget);
                tree.push(crate::sidebar::TreeRow { depth: Some(row.depth), drawable: true, anchor: Some(anchor) });
            }
            let lines = gtk::DrawingArea::builder().can_target(false).build();
            lines.set_draw_func(move |area, cr, _, _| crate::sidebar::draw_tree(&tree, area, cr));
            let over = gtk::Overlay::builder().child(&group).build();
            over.add_overlay(&lines);
            self.list.append(&over);
        }
        // (the search's words shaded where they're found, as the left bar's and every find's are)
        let query = shell.view.borrow().inbox_query.trim().to_owned();
        if !query.is_empty() {
            crate::chat::shade(self.list.upcast_ref(), &query, None);
        }
        *self.shaded.borrow_mut() = query;
        if let Some(empty) = &inbox.empty {
            let label = paragraph(empty);
            label.add_css_class("dim-label");
            label.set_halign(gtk::Align::Center);
            label.set_margin_top(48);
            self.list.append(&label);
        }
    }

    /// One of an ask's pictures fetched from its host and kept, the page drawn again once it's here; each asked once,
    /// one that failed asked again 30 s on.
    fn fetch_picture(self: &Rc<Self>, shell: &Rc<Shell>, host: &str, ask: &str, number: usize, name: String) {
        let key = (host.to_owned(), ask.to_owned(), number, name.clone());
        if self.fetching.borrow().get(&key).is_some_and(|tried| tried.is_none_or(|at| at.elapsed().as_secs() < 30)) {
            return;
        }
        let Some(client) = shell.network.client(host) else { return };
        self.fetching.borrow_mut().insert(key.clone(), None);
        let (host, ask) = (host.to_owned(), ask.to_owned());
        let task = tokio::spawn(async move { client.keep_inbox_picture(&host, &ask, number, &name).await });
        let (me, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        glib::spawn_future_local(async move {
            let done = matches!(task.await, Ok(Ok(())));
            let (Some(me), Some(shell)) = (me.upgrade(), weak.upgrade()) else { return };
            if done {
                // (asked for again if it's gone from the cache later)
                me.fetching.borrow_mut().remove(&key);
                // (drawn again with it: what was shown let go so the page isn't taken as unchanged; its ask's page too)
                me.shown.borrow_mut().take();
                me.open_drawn.borrow_mut().take();
                me.refresh(&shell);
                // (and the asks shown in the chat, with it)
                crate::chat::asks_in_chat::forget_drawn();
                crate::chat::asks_in_chat::refresh(&shell);
            } else {
                me.fetching.borrow_mut().insert(key, Some(std::time::Instant::now()));
            }
        });
    }

    /// An ask: its title and when, who asked, its body, its form and buttons, a box to write under it, Dismiss.
    /// full: on its own page; in the list, its title opens it there.
    pub(crate) fn ask_card(self: &Rc<Self>, shell: &Rc<Shell>, ask: &AskRef, full: bool) -> gtk::Widget {
        let card = column(8);
        // (on its own page: laid out on the page, not a card; in the list, a card)
        if full {
            card.add_css_class("ask-page");
        } else {
            card.add_css_class("ask-card");
            margins(&card, 16, 12);
        }
        // (ask-card on the frame too: a skin's dressing (.ask-card.card, .ask-card.card.ask-look-*) is the frame's, where
        // dress_ask puts its look; the column inside keeps ask-card for its own rules)
        let frame = gtk::Box::builder().css_classes(["card", "ask-card"]).build();
        // (on its Bot's card under a skin that puts asks on cards: themeskin.dress_ask)
        if !full {
            crate::skin::dress_ask(&frame, &crate::skin::ask_key(&ask.ask));
            frame.append(&card);
        }
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = gtk::Label::builder()
            .label(ask.title())
            .xalign(0.0)
            .hexpand(true)
            .wrap(true)
            .css_classes(["heading"])
            .build();
        if ask.stopped() {
            title.add_css_class("dim-label");
        }
        // (on its page its title is the bar's)
        title.set_visible(!full);
        // (in the list: its title row opens it on a page of its own)
        if !full {
            head.set_cursor_from_name(Some("pointer"));
            let click = gtk::GestureClick::new();
            let (page, weak, item) = (Rc::downgrade(self), Rc::downgrade(shell), ask.item());
            // (only one still waiting can be dismissed, so picked)
            let pickable = !ask.stopped() && ask.ask.status == InboxAskStatus::Waiting;
            click.connect_released(move |g, _, _, _| {
                let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else { return };
                // (Shift/⌘/Ctrl-click: picked, or not, to be dismissed with others; a plain click opens it)
                let picking = g.current_event_state().intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::CONTROL_MASK);
                if picking {
                    if !pickable {
                        return;
                    }
                    {
                        let mut picked = page.picked.borrow_mut();
                        match picked.iter().position(|p| *p == item) {
                            Some(at) => {
                                picked.remove(at);
                            }
                            None => picked.push(item.clone()),
                        }
                    }
                    let shown = page.shown.borrow().clone();
                    if let Some(inbox) = shown {
                        page.draw(&shell, &inbox);
                    }
                    return;
                }
                page.open_ask(&shell, item.clone());
            });
            head.add_controller(click);
        }
        head.append(&title);
        let when = ask.stopped_reason().unwrap_or_else(|| {
            inbox::clock_when(ask.ask.at.as_f64().unwrap_or(0.0), client_core::rt::now())
        });
        let when = gtk::Label::builder()
            .label(when)
            .css_classes(["dim-label", "caption"])
            .valign(gtk::Align::Start)
            .build();
        head.append(&when);
        // (one its run or chat left unanswered: ⋯ → Remove, gone from the Inbox (inboxview.menu's, when gone()); what
        // stops it said under its head)
        let removed_note = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).css_classes(["error", "caption"]).build();
        if ask.stopped() {
            let more = gtk::MenuButton::builder().icon_name("view-more-symbolic").tooltip_text(say("inbox.more", &[])).valign(gtk::Align::Start).css_classes(["flat"]).build();
            let pop = gtk::Popover::new();
            let remove = gtk::Button::builder().label(say("common.remove", &[])).css_classes(["flat"]).build();
            let (weak, host, id, popw) = (Rc::downgrade(shell), ask.host.clone(), ask.ask.id.clone(), pop.downgrade());
            let note = removed_note.clone();
            remove.connect_clicked(move |_| {
                if let Some(p) = popw.upgrade() {
                    p.popdown();
                }
                if let Some(shell) = weak.upgrade() {
                    let id = id.clone();
                    act(&shell, &host, note.clone(), move |c| async move { c.inbox_remove(&id).await });
                }
            });
            pop.set_child(Some(&remove));
            more.set_popover(Some(&pop));
            head.append(&more);
        }
        card.append(&head);
        card.append(&removed_note);
        let from = gtk::Button::builder()
            .label(ask.from_line())
            .halign(gtk::Align::Start)
            .css_classes(["flat", "dim-label", "caption", "ask-from"])
            .build();
        let (weak, chat) = (
            Rc::downgrade(shell),
            HostItem {
                host: ask.host.clone(),
                id: ask.ask.session.clone(),
            },
        );
        from.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.open(chat.clone());
            }
        });
        card.append(&from);
        let Some(version) = ask.latest().cloned() else {
            return if full { card.upcast() } else { frame.upcast() };
        };
        // (its pictures drawn from where they're kept once fetched from its host; their alt text till then)
        let number = ask.ask.versions.len().max(1);
        let (body, missing) = inboxask::with_kept_pictures(&inboxask::body(ask, &version, false), &version, |name| {
            let path = inboxask::kept_picture(&ask.host, &ask.ask.id, number, name);
            path.is_file().then_some(path)
        });
        for name in missing {
            self.fetch_picture(shell, &ask.host, &ask.ask.id, number, name);
        }
        let shown_body = crate::chat::markdown(&body);
        if full {
            card.append(&shown_body);
        } else {
            card.append(&self.cut_body(shell, ask, shown_body.upcast()));
        }
        // (what Send to model now says if it can't)
        let queued_note = gtk::Label::builder().xalign(0.0).wrap(true).visible(false).css_classes(["error", "caption"]).build();
        // (its thread since: what you wrote back, as bubbles on your side; the asker's follow-ups (reply_ask), its name
        // over its words: inboxview.comment_item)
        // (Queued and Send now only for the latest version's own: inboxask::comments_now)
        let now_ids: Vec<String> = inboxask::comments_now(ask).into_iter().map(|c| c.id).collect();
        for comment in ask.ask.comments.iter().flatten() {
            match &comment.by {
                None => {
                    let bubble = crate::chat::markdown(&comment.text);
                    bubble.set_halign(gtk::Align::End);
                    bubble.add_css_class("user-bubble");
                    bubble.add_css_class("ask-comment");
                    card.append(&bubble);
                    // (not taken into its asker's turn yet: Queued, and Send to model now (inboxview._pending_row))
                    if comment.pending && now_ids.contains(&comment.id) {
                        let comment_id = comment.id.clone();
                        let row = gtk::Box::builder().spacing(8).halign(gtk::Align::End).build();
                        row.append(&gtk::Label::builder().label(say("inbox.comment_pending", &[])).css_classes(["dim-label", "caption"]).build());
                        let now = gtk::Button::builder().label(say("inbox.send_comment_now", &[])).css_classes(["flat"]).build();
                        let (weak, host, ask_id, note) = (Rc::downgrade(shell), ask.host.clone(), ask.ask.id.clone(), queued_note.clone());
                        now.connect_clicked(move |_| {
                            if let Some(shell) = weak.upgrade() {
                                let (id, comment) = (ask_id.clone(), comment_id.clone());
                                act(&shell, &host, note.clone(), move |c| async move { c.inbox_send_now(&id, &comment).await });
                            }
                        });
                        row.append(&now);
                        card.append(&row);
                    }
                }
                Some(by) => {
                    let reply = column(2);
                    reply.add_css_class("ask-reply");
                    reply.append(&gtk::Label::builder().label(by.as_str()).xalign(0.0).css_classes(["heading"]).build());
                    reply.append(&crate::chat::markdown(&comment.text));
                    card.append(&reply);
                }
            }
        }
        card.append(&queued_note);
        let note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["error", "caption"])
            .build();
        // (done: how, when nothing was said to it (AskCard.done_summary): Withdrawn, Dismissed, or Dismissed without
        // telling; what was pressed or written shows as it's said)
        let answer = ask.ask.answer.clone().flatten();
        let said = answer.as_ref().is_some_and(|a| a.button.as_i64().is_some_and(|b| b >= 0) || a.text.as_ref().and_then(|t| t.as_deref()).is_some_and(|t| !t.is_empty()));
        let done = match ask.ask.status {
            InboxAskStatus::Withdrawn => Some("inbox.withdrawn"),
            InboxAskStatus::Answered if !said || answer.as_ref().and_then(|a| a.dismissed.flatten()).unwrap_or(false) => {
                Some(if answer.as_ref().and_then(|a| a.quiet.flatten()).unwrap_or(false) { "inbox.dismissed_quietly" } else { "inbox.dismissed" })
            }
            _ => None,
        };
        if let Some(key) = done {
            card.append(&gtk::Label::builder().label(say(key, &[])).xalign(0.0).css_classes(["dim-label"]).build());
        } else if let Some(answer) = answer.as_ref().filter(|_| ask.ask.status == InboxAskStatus::Answered) {
            // (the button pressed, or the words written, as your bubble: unless the thread already holds them)
            let words = answer.text.clone().flatten().filter(|t| !t.is_empty()).unwrap_or_else(|| answer.label.clone());
            // (anything you wrote under it is the thread's already, drawn there (several pieces of writing are answered
            // as one, joined): only a button pressed with nothing written after it shown here, as web's Said)
            let in_thread = ask.ask.comments.iter().flatten().any(|c| c.by.is_none());
            if !words.is_empty() && !in_thread {
                let bubble = crate::chat::markdown(&words);
                bubble.set_halign(gtk::Align::End);
                bubble.add_css_class("user-bubble");
                bubble.add_css_class("ask-comment");
                card.append(&bubble);
            }
        }
        // (answered or withdrawn; or stopped, nothing left to answer it: Remove alone, on its head)
        if matches!(
            ask.ask.status,
            InboxAskStatus::Answered | InboxAskStatus::Withdrawn
        ) || ask.stopped()
        {
            card.append(&note);
            return if full { card.upcast() } else { frame.upcast() };
        }
        let fields: Vec<Field> = version.form.iter().map(Field::from_wire).collect();
        let id = ask.ask.id.clone();
        if !fields.is_empty() {
            let mut values = self.values.borrow_mut();
            let kept = values
                .entry(id.clone())
                .or_insert_with(|| forms::form_start(&fields));
            if kept.len() != fields.len() {
                *kept = forms::form_start(&fields);
            }
            drop(values);
            card.append(&self.form(&id, &fields));
        }
        let buttons = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .column_spacing(6)
            .row_spacing(6)
            .max_children_per_line(6)
            .build();
        let n = version.n.as_ref().and_then(|n| n.as_i64());
        for (i, button) in version.buttons.iter().enumerate() {
            let pressed = ask_button(button);
            let (page, weak, host, id, fields, note) = (
                Rc::downgrade(self),
                Rc::downgrade(shell),
                ask.host.clone(),
                id.clone(),
                fields.clone(),
                note.clone(),
            );
            pressed.connect_clicked(move |_| {
                let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else {
                    return;
                };
                let values = page.values.borrow().get(&id).cloned().unwrap_or_default();
                let inputs: serde_json::Map<String, serde_json::Value> = forms::form_inputs(&fields, &values)
                    .into_iter()
                    .filter_map(|(k, v)| Some((k, serde_json::to_value(v).ok()?)))
                    .collect();
                let (id, item) = (id.clone(), HostItem { host: host.clone(), id: id.clone() });
                let then = {
                    let (page, shell) = (Rc::downgrade(&page), Rc::downgrade(&shell));
                    move || {
                        if let (Some(page), Some(shell)) = (page.upgrade(), shell.upgrade()) {
                            page.answered(&shell, &item);
                        }
                    }
                };
                act_then(&shell, &host, note.clone(), move |c| async move {
                    c.inbox_press(&id, i, inputs, n).await
                }, then);
            });
            buttons.insert(&pressed, -1);
        }
        // (Dismiss, its asker told; its menu's Dismiss Without Telling, not: inboxview's split button)
        let dismiss = adw::SplitButton::builder()
            .label(say("code_apart.dismiss", &[]))
            .tooltip_text(say("inbox.dismiss_tip", &[]))
            .css_classes(["flat"])
            .build();
        let dismissing = {
            let (weak, host, id_d, note_d) = (Rc::downgrade(shell), ask.host.clone(), id.clone(), note.clone());
            Rc::new(move |quiet: bool| {
                if let Some(shell) = weak.upgrade() {
                    let id = id_d.clone();
                    act(&shell, &host, note_d.clone(), move |c| async move { c.inbox_dismiss(&id, quiet).await });
                }
            })
        };
        let loud = Rc::clone(&dismissing);
        dismiss.connect_clicked(move |_| loud(false));
        let quiet_pop = gtk::Popover::new();
        let quietly = gtk::Button::builder().label(say("inbox.dismiss_quietly", &[])).css_classes(["flat"]).build();
        let pop = quiet_pop.downgrade();
        quietly.connect_clicked(move |_| {
            if let Some(p) = pop.upgrade() {
                p.popdown();
            }
            dismissing(true);
        });
        quiet_pop.set_child(Some(&quietly));
        dismiss.set_popover(Some(&quiet_pop));
        buttons.insert(&dismiss, -1);
        card.append(&buttons);
        // (words written under it: its asker's answered in them, not the chat)
        let write = crate::markdown_input::message_box(&say("inbox.reply_tip", &[]));
        write.root.add_css_class("ask-write");
        crate::draft_voice::attach(shell, &write.input, &write.actions, &write.send);
        if full {
            // (the opened ask's box: where the keys go as it's opened)
            *self.reply_box.borrow_mut() = Some(write.input.downgrade());
        }
        let (weak, host, note_w, page_w) = (Rc::downgrade(shell), ask.host.clone(), note.clone(), Rc::downgrade(self));
        let reply: Rc<dyn Fn()> = {
            let input = write.input.clone();
            Rc::new(move || {
                let text = crate::markdown_input::text(&input).trim().to_owned();
                let Some(shell) = weak.upgrade().filter(|_| !text.is_empty()) else {
                    return;
                };
                input.buffer().set_text("");
                let (id, item) = (id.clone(), HostItem { host: host.clone(), id: id.clone() });
                // (words answer it as a button does: on its page, the next one opened)
                let then = {
                    let (page, shell) = (page_w.clone(), Rc::downgrade(&shell));
                    move || {
                        if let (Some(page), Some(shell)) = (page.upgrade(), shell.upgrade()) {
                            page.answered(&shell, &item);
                        }
                    }
                };
                act_then(&shell, &host, note_w.clone(), move |c| async move {
                    c.inbox_say(&id, &text, &[]).await
                }, then);
            })
        };
        let sent = Rc::clone(&reply);
        write.send.connect_clicked(move |_| sent());
        // (Enter sends, as the reply's one-line box did; Shift+Enter a new line; Enter on a list item its next item:
        // markdown_input)
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && !state.contains(gdk::ModifierType::SHIFT_MASK) {
                reply();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        write.input.add_controller(keys);
        let write = write.root;
        card.append(&note);
        if full {
            self.page_foot.append(&write);
            return card.upcast();
        }
        card.append(&write);
        frame.upcast()
    }

    /// Over the asks: Dismiss All (its menu: without telling), and with some picked, how many and Dismiss Selected (its
    /// menu: without telling) and × to let them go. Each asks first (BaudeInternal#665).
    fn dismiss_bar(self: &Rc<Self>, shell: &Rc<Shell>, inbox: &Inbox) -> gtk::Widget {
        let bar = gtk::Box::builder().spacing(8).halign(gtk::Align::End).css_classes(["inbox-dismiss-bar"]).build();
        let picked = self.picked.borrow().clone();
        let all: Vec<HostItem> = inbox.asks.iter().filter(|a| !a.stopped()).map(|a| a.item()).collect();
        let split = |label: String, tip: Option<String>, items: Vec<HostItem>| {
            let button = adw::SplitButton::builder().label(&label).css_classes(["flat"]).build();
            if let Some(tip) = tip {
                button.set_tooltip_text(Some(&tip));
            }
            let go = {
                let (page, weak, items) = (Rc::downgrade(self), Rc::downgrade(shell), items.clone());
                Rc::new(move |quiet: bool| {
                    if let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) {
                        page.ask_dismiss_many(&shell, items.clone(), quiet);
                    }
                })
            };
            let loud = Rc::clone(&go);
            button.connect_clicked(move |_| loud(false));
            let pop = gtk::Popover::new();
            let quietly = gtk::Button::builder().label(say("inbox.dismiss_quietly", &[])).css_classes(["flat"]).build();
            let p = pop.downgrade();
            quietly.connect_clicked(move |_| {
                if let Some(p) = p.upgrade() {
                    p.popdown();
                }
                go(true);
            });
            pop.set_child(Some(&quietly));
            button.set_popover(Some(&pop));
            button
        };
        if !picked.is_empty() {
            bar.append(&gtk::Label::builder().label(say("inbox.picked_count", &[("n", (picked.len() as i64).into())])).css_classes(["dim-label", "caption"]).build());
            let off = gtk::Button::builder().icon_name("window-close-symbolic").css_classes(["flat", "circular"]).build();
            let (page, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
            off.connect_clicked(move |_| {
                let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else { return };
                page.picked.borrow_mut().clear();
                let shown = page.shown.borrow().clone();
                if let Some(inbox) = shown {
                    page.draw(&shell, &inbox);
                }
            });
            bar.append(&off);
            bar.append(&split(say("inbox.dismiss_picked", &[]), None, picked));
        }
        if all.len() > 1 {
            bar.append(&split(say("inbox.dismiss_all", &[]), Some(say("inbox.dismiss_all_tip", &[])), all));
        }
        bar.upcast()
    }

    /// items dismissed together (quiet: their askers not told), asked first: how many, and what it does.
    fn ask_dismiss_many(self: &Rc<Self>, shell: &Rc<Shell>, items: Vec<HostItem>, quiet: bool) {
        if items.is_empty() {
            return;
        }
        let dialog = adw::AlertDialog::builder()
            .heading(say("inbox.dismiss_all_heading", &[("n", (items.len() as i64).into())]))
            .body(say(if quiet { "inbox.dismiss_all_quietly_body" } else { "inbox.dismiss_all_body" }, &[]))
            .build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("dismiss", &say(if quiet { "inbox.dismiss_quietly" } else { "code_apart.dismiss" }, &[]));
        dialog.set_response_appearance("dismiss", adw::ResponseAppearance::Destructive);
        dialog.set_default_response(Some("cancel"));
        let (page, weak) = (Rc::downgrade(self), Rc::downgrade(shell));
        dialog.connect_response(None, move |_, response| {
            if response != "dismiss" {
                return;
            }
            let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) else { return };
            page.picked.borrow_mut().retain(|p| !items.contains(p));
            let network = shell.network.clone();
            let items = items.clone();
            let task = tokio::spawn(async move { Ok::<_, client_core::connection::Error>(client_core::inbox::dismiss_many(&network, &items, quiet).await) });
            shell.finish(task, |shell, done| {
                if let Err((n, why)) = done {
                    shell.noted(say("inbox.dismiss_many_failed", &[("n", (n as i64).into()), ("why", why.into())]));
                }
                shell.refresh();
            });
        });
        dialog.present(Some(&shell.window));
    }

    /// A listed ask's body (BaudeInternal#682, inboxview.Cut): at most CUT tall, fading over its last FADE, with Show
    /// more / Show less under it, only when the cut hides something; a click on it (not a link's, not a selection's)
    /// opens the ask on its own page (#675).
    fn cut_body(self: &Rc<Self>, shell: &Rc<Shell>, ask: &AskRef, body: gtk::Widget) -> gtk::Widget {
        const CUT: i32 = 160;
        const FADE: i32 = 48;
        let column = column(4);
        let scroller = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .max_content_height(CUT)
            .child(&body)
            .build();
        let fade = gtk::Box::builder().height_request(FADE).valign(gtk::Align::End).can_target(false).css_classes(["ask-fade"]).visible(false).build();
        let over = gtk::Overlay::builder().child(&scroller).build();
        over.add_overlay(&fade);
        column.append(&over);
        let more = gtk::Button::builder().label(say("git.show_more", &[])).halign(gtk::Align::Start).css_classes(["flat", "ask-more"]).visible(false).build();
        column.append(&more);
        // (the cut only where it hides something: as its scroller says, again as its width or its content (a picture
        // come in) changes; nothing done each frame)
        let whole = Rc::new(std::cell::Cell::new(false));
        {
            let (fade, more, whole) = (fade.downgrade(), more.downgrade(), Rc::clone(&whole));
            scroller.vadjustment().connect_changed(move |adj| {
                let long = adj.upper() > f64::from(CUT) + 1.;
                if let Some(m) = more.upgrade() {
                    m.set_visible(long);
                }
                if let Some(f) = fade.upgrade() {
                    f.set_visible(long && !whole.get());
                }
            });
        }
        // (the wheel over it scrolls what it's in, never its own hidden rest)
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let sc = scroller.downgrade();
            wheel.connect_scroll(move |c, _, dy| {
                let outer = sc.upgrade().and_then(|sc| sc.parent()).and_then(|p| p.ancestor(gtk::ScrolledWindow::static_type())).and_downcast::<gtk::ScrolledWindow>();
                if let Some(outer) = outer {
                    let adj = outer.vadjustment();
                    let step = if c.unit() == gtk::gdk::ScrollUnit::Surface { dy } else { dy * 60. };
                    adj.set_value((adj.value() + step).clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower())));
                }
                glib::Propagation::Stop
            });
        }
        scroller.add_controller(wheel);
        {
            let (sc, fade, whole) = (scroller.downgrade(), fade.downgrade(), Rc::clone(&whole));
            more.connect_clicked(move |b| {
                let open = !whole.get();
                whole.set(open);
                if let Some(sc) = sc.upgrade() {
                    sc.set_max_content_height(if open { -1 } else { CUT });
                    // (the fade only over what's cut: none once it's whole, or if it fits now)
                    if let Some(f) = fade.upgrade() {
                        f.set_visible(!open && sc.vadjustment().upper() > f64::from(CUT) + 1.);
                    }
                }
                b.set_label(&say(if open { "inbox.show_less" } else { "git.show_more" }, &[]));
            });
        }
        // (a plain click on it: its page; one on a link, or that's left a selection, the text's own)
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let pressed_at = Rc::new(std::cell::Cell::new((0., 0.)));
        {
            let pressed_at = Rc::clone(&pressed_at);
            click.connect_pressed(move |_, _, x, y| pressed_at.set((x, y)));
        }
        let (page, weak, item) = (Rc::downgrade(self), Rc::downgrade(shell), ask.item());
        click.connect_released(move |g, n, x, y| {
            // (a click, not a drag; not on a button (a code block's Copy) or anything else of its own)
            let (px, py) = pressed_at.get();
            if n != 1 || (x - px).hypot(y - py) > 4. {
                return;
            }
            let on_button = g.widget().and_then(|w| w.pick(x, y, gtk::PickFlags::DEFAULT)).is_some_and(|p| p.is::<gtk::Button>() || p.ancestor(gtk::Button::static_type()).is_some());
            if on_button {
                return;
            }
            let Some(w) = g.widget() else { return };
            let picked = w.pick(x, y, gtk::PickFlags::DEFAULT);
            let label = picked.as_ref().and_then(|p| p.downcast_ref::<gtk::Label>().cloned().or_else(|| p.ancestor(gtk::Label::static_type()).and_downcast()));
            if label.as_ref().is_some_and(|l| l.current_uri().is_some() || l.selection_bounds().is_some()) {
                return;
            }
            let (page, weak, item) = (page.clone(), weak.clone(), item.clone());
            // (after the press is done with: the text's own handling first)
            glib::idle_add_local_once(move || {
                if let (Some(page), Some(shell)) = (page.upgrade(), weak.upgrade()) {
                    page.open_ask(&shell, item);
                }
            });
        });
        over.add_controller(click);
        column.upcast()
    }

    /// An ask's form: each field a row of its kind, what's typed kept by the page.
    fn form(self: &Rc<Self>, id: &str, fields: &[Field]) -> gtk::Widget {
        let group = adw::PreferencesGroup::new();
        let values = self.values.borrow().get(id).cloned().unwrap_or_default();
        for (i, (field, value)) in fields.iter().zip(values).enumerate() {
            let keep = {
                let (page, id) = (Rc::downgrade(self), id.to_owned());
                move |value: FormValue| {
                    if let Some(page) = page.upgrade()
                        && let Some(values) = page.values.borrow_mut().get_mut(&id)
                        && let Some(slot) = values.get_mut(i)
                    {
                        *slot = value;
                    }
                }
            };
            match (field.kind.as_str(), value) {
                ("bool", FormValue::Bool(on)) => {
                    let row = adw::SwitchRow::builder().title(field.title()).active(on).build();
                    row.connect_active_notify(move |row| keep(FormValue::Bool(row.is_active())));
                    group.add(&row);
                }
                ("choice", FormValue::Choice(picked)) => {
                    let choices = field.choices.clone().unwrap_or_default();
                    let model = gtk::StringList::new(&choices.iter().map(String::as_str).collect::<Vec<_>>());
                    let row = adw::ComboRow::builder().title(field.title()).model(&model).build();
                    if let Some(at) = choices.iter().position(|c| *c == picked) {
                        row.set_selected(at as u32);
                    }
                    row.connect_selected_notify(move |row| {
                        if let Some(choice) = choices.get(row.selected() as usize) {
                            keep(FormValue::Choice(choice.clone()));
                        }
                    });
                    group.add(&row);
                }
                (_, value) => {
                    let text = match value {
                        FormValue::Text(t) => t,
                        _ => String::new(),
                    };
                    let row = adw::EntryRow::builder().title(field.title()).text(text).build();
                    row.connect_changed(move |row| keep(FormValue::Text(row.text().to_string())));
                    group.add(&row);
                }
            }
        }
        group.upcast()
    }
}

/// An ask's button, in its style (primary: the accent; a colour: that tint).
fn ask_button(button: &InboxButton) -> gtk::Button {
    let b = gtk::Button::builder().label(&button.label).build();
    match button.style {
        Some(InboxButtonStyle::Primary) => b.add_css_class("suggested-action"),
        Some(InboxButtonStyle::Secondary) | None => {}
        Some(style) => {
            b.add_css_class("ask-tint");
            b.add_css_class(&format!("ask-{}", serde_json::to_value(style).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()));
        }
    }
    b
}

/// A section's heading, small and faint, as the sidebar's groups.
fn heading(title: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .margin_top(8)
        .css_classes(["heading", "dim-label", "inbox-heading"])
        .build()
}

/// A subscription near a limit: its line and Dismiss.
fn warning_row(shell: &Rc<Shell>, warning: &Warning) -> gtk::Widget {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    row.add_css_class("usage-alert");
    row.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
    let line = inbox::warning_line(&warning.alert, client_core::rt::now());
    row.append(
        &gtk::Label::builder()
            .label(&line)
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .tooltip_text(&line)
            .build(),
    );
    let note = gtk::Label::new(None);
    let dismiss = gtk::Button::builder()
        .label(say("code_apart.dismiss", &[]))
        .tooltip_text(say("usage_alerts.dismiss_tip", &[]))
        .css_classes(["flat"])
        .build();
    let (weak, host, alert) = (Rc::downgrade(shell), warning.host.clone(), warning.alert.clone());
    dismiss.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            let alert = alert.clone();
            act(&shell, &host, note.clone(), move |c| async move {
                c.usage_alert_dismiss(&alert).await
            });
        }
    });
    row.append(&dismiss);
    row.upcast()
}

/// A chat in Pending or Running: one button, the whole row (its runs' lines too) one place to hover and click
/// (BaudeInternal#630): its face slot, its title, what it waits on, its model and host, its dot slot; a
/// permission's Allow and Deny, a cut-short chat's Continue, beside it.
/// Its widget, and its first line (what its tree line hangs from and reaches).
fn chat_row(shell: &Rc<Shell>, row: &ChatRef, pending: bool, actions: &gtk::SizeGroup) -> (gtk::Widget, gtk::Widget) {
    let item = HostItem {
        host: row.host.clone(),
        id: row.chat.id.clone(),
    };
    let lines = column(2);
    let first = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    // (the leading slot, one width on every row: a Bot's face, or nothing: BaudeInternal#631)
    let face = gtk::Box::builder()
        .width_request(FACE)
        .halign(gtk::Align::Start)
        .valign(gtk::Align::Center)
        .build();
    if let Some(bot) = row.chat.bot.clone().flatten() {
        let avatar = adw::Avatar::builder().size(FACE).text(&bot.name).show_initials(true).build();
        face.append(&avatar);
        if let Some(stamp) = bot.picture.clone().flatten() {
            shell
                .sidebar
                .load_bot_picture(shell, &row.host, &row.chat.id, &stamp.to_string(), &avatar);
        }
    }
    first.append(&face);
    let title = gtk::Label::builder()
        .label(client_core::desktop::chat_title(&row.chat))
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    first.append(&title);
    if !row.tag.is_empty() {
        first.append(&tag(&row.tag));
    }
    if let Some(model) = &row.model {
        let m = gtk::Box::new(gtk::Orientation::Horizontal, 4);
        if let Some(icon) = model.icon() {
            m.append(&gtk::Image::from_icon_name(&icon));
        }
        m.append(&gtk::Label::builder().label(&model.label).css_classes(["dim-label", "caption"]).build());
        first.append(&m);
    }
    if !pending {
        first.append(&tag(&row.host_label));
    }
    if row.dead {
        let cloud = gtk::Image::from_icon_name("baude-no-connection-symbolic");
        cloud.set_tooltip_text(Some(&say("sidebar.no_connection", &[])));
        cloud.add_css_class("dim-label");
        first.append(&cloud);
    }
    first.append(&dot_slot(row.dot));
    lines.append(&first);
    // (a Bot's task runs: lines of the same row, under its title, their dots in the same slot)
    for (name, asking) in &row.runs {
        let run = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        run.append(&gtk::Box::builder().width_request(FACE).build());
        run.append(
            &gtk::Label::builder()
                .label(name)
                .xalign(0.0)
                .hexpand(true)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        run.append(&dot_slot(if *asking { Dot::Waiting } else { Dot::Working }));
        lines.append(&run);
    }
    let button = gtk::Button::builder()
        .child(&lines)
        .hexpand(true)
        .css_classes(["flat", "inbox-row"])
        .build();
    button.set_margin_start(row.depth as i32 * crate::widgets::px("rows.indent"));
    let weak = Rc::downgrade(shell);
    button.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.open(item.clone());
        }
    });
    let out = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    out.append(&button);
    let tail = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    actions.add_widget(&tail);
    let note = gtk::Label::builder().css_classes(["error", "caption"]).visible(false).build();
    if let Some(permission) = &row.permission {
        for (label, allow) in [(say("common.allow", &[]), true), (say("common.deny", &[]), false)] {
            let b = gtk::Button::builder().label(label).valign(gtk::Align::Center).css_classes(["flat"]).build();
            let (weak, host, session, request, note) = (
                Rc::downgrade(shell),
                row.host.clone(),
                row.chat.id.clone(),
                permission.request_id.clone(),
                note.clone(),
            );
            b.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    let (session, request) = (session.clone(), request.clone());
                    act(&shell, &host, note.clone(), move |c| async move {
                        c.answer_permission(&session, &request, allow).await
                    });
                }
            });
            tail.append(&b);
        }
    } else if pending && row.chat.cut.as_ref().is_some_and(Option::is_some) {
        let b = gtk::Button::builder()
            .label(say("common.continue", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let (weak, host, session, note) = (Rc::downgrade(shell), row.host.clone(), row.chat.id.clone(), note.clone());
        b.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let session = session.clone();
                act(&shell, &host, note.clone(), move |c| async move {
                    c.send_chat(&session, &say("cut_short.message", &[])).await.map(drop)
                });
            }
        });
        tail.append(&b);
    }
    out.append(&tail);
    out.append(&note);
    (out.upcast(), first.upcast())
}

/// The dot slot: one width on every row, the dot in it where there is one (BaudeInternal#631).
fn dot_slot(dot: Dot) -> gtk::Widget {
    let slot = gtk::Box::builder()
        .width_request(DOT)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Center)
        .build();
    slot.append(&crate::sidebar::status_dot(dot));
    slot.upcast()
}

fn tag(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .css_classes(["dim-label", "caption", "row-tag"])
        .build()
}

/// What's asked of the host done on the runtime (the connection's there), its refusal said in note.
fn act<F, Fut>(shell: &Rc<Shell>, host: &str, note: gtk::Label, f: F)
where
    F: FnOnce(Client) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), Error>> + Send + 'static,
{
    act_then(shell, host, note, f, || {});
}

/// act, and then (on the window's thread) once it's done.
fn act_then<F, Fut>(shell: &Rc<Shell>, host: &str, note: gtk::Label, f: F, then: impl FnOnce() + 'static)
where
    F: FnOnce(Client) -> Fut + Send + 'static,
    Fut: Future<Output = Result<(), Error>> + Send + 'static,
{
    let client = shell.network.client(host);
    note.set_visible(false);
    glib::spawn_future_local(async move {
        let done = match client {
            None => Err(say("sidebar.no_connection", &[])),
            Some(client) => tokio::spawn(async move { f(client).await.map_err(|e| e.to_string()) })
                .await
                .unwrap_or_else(|e| Err(e.to_string())),
        };
        match done {
            Err(why) => {
                note.set_label(&why);
                note.set_visible(true);
            }
            Ok(()) => then(),
        }
    });
}
