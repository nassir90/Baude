//! The Inbox's page (schema/ui Inbox.page, InboxAsk.page): tabs of its own, its list pinned first (✉), each ask opened
//! in a tab after it (ask::AskPage). Its list (inboxview.InboxPage): at its top a search, the Bots and hosts filters
//! and Asks · Pictures; then every host's asks, newest first (ask::AskCard), those answered and not yet taken (Queued),
//! the Dismissed folded under a heading for each day, then Warnings (subscriptions near a limit), Pending requests
//! (chats waiting on the person) and Running (chats at a turn), as the sidebar draws their rows. Pictures: every
//! picture in the asks shown, by day. What's shown is client_core::inbox's lists of what the hosts say.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    hash::{DefaultHasher, Hash, Hasher},
    rc::Rc,
    time::Duration,
};

use client_core::{
    copy::say,
    desktop::{Dot, pick_filter},
    inbox::{self, AskItem, ChatRow, Filter, GALLERY_ROW, GALLERY_TILE, HEAD_INSET, PEEK_COLS, PEEK_H, PEEK_W, Request,
        RowKind, flat},
    models,
    pictures::PictureKey,
    state::{HostItem, MainPage},
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Value, json};

use crate::{
    app::Shell,
    ask::{self, AskCard, AskPage, clear, now, tz},
    filters,
    pictures,
    sidebar::{bot_row, chat_row, group_header},
    widgets::*,
};

const GALLERY_GAP: i32 = 14;

pub struct InboxPage {
    pub root: gtk::Box,
    tabs: adw::TabView,
    list_page: RefCell<Option<adw::TabPage>>,
    /// An ask's id to open in its tab once its host lists it (a launch's --page ask:<id>).
    open_when: RefCell<Option<String>>,
    asks: RefCell<BTreeMap<HostItem, (adw::TabPage, Rc<AskPage>)>>,
    list: List,
}

/// The Inbox's list's parts.
struct List {
    scroll: gtk::ScrolledWindow,
    search: gtk::SearchEntry,
    bots_menu: gtk::MenuButton,
    hosts_menu: gtk::MenuButton,
    view_pictures: gtk::ToggleButton,
    gallery: gtk::Box,
    asks_view: gtk::Box,
    asks_box: gtk::Box,
    queued_label: gtk::Box,
    queued_box: gtk::Box,
    dismissed_head: gtk::Box,
    dismissed_arrow: gtk::Button,
    dismissed_box: gtk::Box,
    others: gtk::ListBox,
    empty: gtk::Label,
    cards: RefCell<BTreeMap<HostItem, (u64, Rc<AskCard>)>>,
    drawn: RefCell<BTreeMap<&'static str, u64>>,
    alerts_said: RefCell<BTreeSet<String>>,
    /// Running's rows whose tools have pictures to peek at: (host, chat, where they go).
    peeks: RefCell<Vec<(String, String, gtk::Box)>>,
    peeking: Cell<bool>,
    select: RefCell<Option<Rc<crate::chatselect::ChatSelection>>>,
}

fn hash(what: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    what.hash(&mut h);
    h.finish()
}

impl List {
    fn changed(&self, part: &'static str, what: impl Hash) -> bool {
        let h = hash(what);
        self.drawn.borrow_mut().insert(part, h) != Some(h)
    }
}

/// A filter's picks as settings.json keeps them (hostfilter: a list, or "all").
fn picks(shell: &Shell, key: &str) -> BTreeSet<String> {
    match shell.setting(key) {
        Value::Array(items) => items
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => BTreeSet::new(),
    }
}

fn save_picks(shell: &Shell, key: &str, picks: &BTreeSet<String>) {
    shell.save_setting(
        key,
        if picks.is_empty() {
            json!("all")
        } else {
            json!(picks.iter().collect::<Vec<_>>())
        },
    );
}

fn folded(shell: &Shell) -> BTreeSet<String> {
    picks(shell, "inbox_folded")
}

fn quiet_filter(tip: &str) -> gtk::MenuButton {
    gtk::MenuButton::builder()
        .valign(gtk::Align::Center)
        .tooltip_text(tip)
        .always_show_arrow(true)
        .css_classes(["flat", "dim-label", "caption"])
        .build()
}

impl InboxPage {
    pub fn new() -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .css_classes(["inbox-tabs"])
            .build();
        let tabs = adw::TabView::builder().vexpand(true).hexpand(true).build();
        let bar = adw::TabBar::builder().view(&tabs).autohide(false).build();
        root.append(&bar);
        root.append(&tabs);
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(14)
            .margin_top(18)
            .margin_bottom(18)
            .margin_start(28)
            .margin_end(28)
            .css_classes(["image-group"])
            .build();
        let bar = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let search = gtk::SearchEntry::builder()
            .placeholder_text(say("inbox.search", &[]))
            .width_chars(26)
            .build();
        bar.append(&search);
        let same = gtk::SizeGroup::new(gtk::SizeGroupMode::Vertical);
        same.add_widget(&search);
        let bots_menu = quiet_filter(&say("inbox.bots_tip", &[]));
        let hosts_menu = quiet_filter(&say("subscriptions.hosts", &[]));
        for f in [&bots_menu, &hosts_menu] {
            same.add_widget(f);
            bar.append(f);
        }
        bar.append(&gtk::Box::builder().hexpand(true).build());
        let views = gtk::Box::builder()
            .css_classes(["linked"])
            .valign(gtk::Align::Center)
            .build();
        let view_asks = gtk::ToggleButton::builder()
            .label(say("inbox.view_asks", &[]))
            .active(true)
            .build();
        let view_pictures = gtk::ToggleButton::builder()
            .label(say("inbox.view_pictures", &[]))
            .group(&view_asks)
            .build();
        for b in [&view_asks, &view_pictures] {
            same.add_widget(b);
            views.append(b);
        }
        bar.append(&views);
        col.append(&bar);
        let gallery = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .visible(false)
            .css_classes(["image-group"])
            .build();
        col.append(&gallery);
        let asks_view = column(14);
        col.append(&asks_view);
        let asks_box = column(14);
        asks_view.append(&asks_box);
        let queued_label = gtk::Box::builder()
            .css_classes(["session-sidebar"])
            .visible(false)
            .build();
        queued_label.append(
            &gtk::Label::builder()
                .label(say("inbox.comment_pending", &[]))
                .xalign(0.)
                .css_classes(["sidebar-folder"])
                .margin_start(HEAD_INSET as i32)
                .build(),
        );
        asks_view.append(&queued_label);
        let queued_box = column(14);
        asks_view.append(&queued_box);
        let (dismissed_head, dismissed_arrow) = group_header(&say("inbox.dismissed", &[]), "", false, true);
        dismissed_head.set_margin_start(HEAD_INSET as i32);
        dismissed_head.set_margin_top(0);
        dismissed_head.set_visible(false);
        dismissed_head.add_css_class("session-sidebar");
        asks_view.append(&dismissed_head);
        let dismissed_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .css_classes(["session-sidebar"])
            .visible(false)
            .build();
        asks_view.append(&dismissed_box);
        let others = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["navigation-sidebar"])
            .build();
        let others_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["session-sidebar"])
            .build();
        others_box.append(&others);
        asks_view.append(&others_box);
        let empty = gtk::Label::builder()
            .label(say("inbox.nothing", &[]))
            .css_classes(["dim-label"])
            .vexpand(true)
            .valign(gtk::Align::Center)
            .margin_top(80)
            .build();
        asks_view.append(&empty);
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .css_classes(["inbox-page"])
            .build();
        let clamp = adw::Clamp::builder()
            .child(&col)
            .css_classes(["inbox-clamp"])
            .maximum_size(px("gap.chat-max"))
            .tightening_threshold(px("gap.chat-tighten"))
            .build();
        scroll.set_child(Some(&clamp));
        Self {
            root,
            tabs,
            list_page: RefCell::default(),
            open_when: RefCell::default(),
            asks: RefCell::default(),
            list: List {
                select: RefCell::default(),
                scroll,
                search,
                bots_menu,
                hosts_menu,
                view_pictures,
                gallery,
                asks_view,
                asks_box,
                queued_label,
                queued_box,
                dismissed_head,
                dismissed_arrow,
                dismissed_box,
                others,
                empty,
                cards: RefCell::default(),
                drawn: RefCell::default(),
                alerts_said: RefCell::default(),
                peeks: RefCell::default(),
                peeking: Cell::new(false),
            },
        }
    }

    pub fn open_when_listed(&self, id: &str) {
        self.open_when.replace(Some(id.to_owned()));
    }

    /// Its signals, once the window's made.
    pub fn connect(&self, shell: &Rc<Shell>) {
        // (its list, pinned first: ✉, as wide as the chat's column)
        if shell.setting("full_width").as_bool().unwrap_or(false)
            && let Some(clamp) = self.list.scroll.child().and_then(|v| v.first_child()).and_downcast::<adw::Clamp>()
        {
            clamp.set_maximum_size(100_000);
            clamp.set_tightening_threshold(100_000);
        }
        // (a selection across its cards' and rows' text, as the chat's: a drag on, Shift-click, select all, Copy)
        let over = gtk::Overlay::builder().child(&self.list.scroll).vexpand(true).build();
        if let Some(col) = self.list.scroll.child() {
            self.list.select.replace(Some(crate::chatselect::ChatSelection::install(&col, &self.list.scroll, &over)));
        }
        let page = self.tabs.append(&over);
        self.tabs.set_page_pinned(&page, true);
        page.set_title(&say("inbox.title", &[]));
        page.set_tooltip(&say("inbox.tip", &[]));
        page.set_icon(Some(&gtk::gio::ThemedIcon::new("mail-unread-symbolic")));
        self.list_page.replace(Some(page));
        let pictures_on = shell.setting("inbox_view").as_str() == Some("pictures");
        self.list.view_pictures.set_active(pictures_on);
        let weak = Rc::downgrade(shell);
        self.list.view_pictures.connect_toggled(move |b| {
            if let Some(shell) = weak.upgrade() {
                shell.save_setting("inbox_view", json!(if b.is_active() { "pictures" } else { "asks" }));
                shell.inbox.list.drawn.borrow_mut().clear();
                shell.inbox.refresh(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.list.search.connect_search_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.inbox.list.drawn.borrow_mut().clear();
                shell.inbox.refresh(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.list.dismissed_arrow.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                let open = !shell.setting("inbox_dismissed_open").as_bool().unwrap_or(false);
                shell.save_setting("inbox_dismissed_open", json!(open));
                shell.inbox.list.drawn.borrow_mut().clear();
                shell.inbox.refresh(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.tabs.connect_close_page(move |tabs, page| {
            if let Some(shell) = weak.upgrade() {
                let mut asks = shell.inbox.asks.borrow_mut();
                if let Some(key) = asks.iter().find(|(_, (p, _))| p == page).map(|(k, _)| k.clone()) {
                    asks.remove(&key);
                    shell.view.borrow_mut().inbox_tabs.retain(|k| *k != key);
                }
            }
            tabs.close_page_finish(page, !page.is_pinned());
            glib::Propagation::Stop
        });
        let weak = Rc::downgrade(shell);
        self.tabs.connect_selected_page_notify(move |tabs| {
            let Some(shell) = weak.upgrade() else { return };
            let selected = tabs.selected_page();
            let key = shell
                .inbox
                .asks
                .borrow()
                .iter()
                .find(|(_, (p, _))| Some(p) == selected.as_ref())
                .map(|(k, _)| k.clone());
            if key.is_some() {
                shell.view.borrow_mut().selected_ask = key;
            }
        });
        let weak = Rc::downgrade(shell);
        self.list.others.connect_row_activated(move |_, row| {
            let Some(shell) = weak.upgrade() else { return };
            let name = row.widget_name();
            if let Some((host, id)) = name.split_once('\u{1}') {
                shell.open(HostItem {
                    host: host.to_owned(),
                    id: id.to_owned(),
                });
            }
        });
    }

    /// An ask in a tab of its own, shown (opened once: shown again after).
    pub fn open_ask(&self, shell: &Rc<Shell>, key: &HostItem) {
        if let Some((page, _)) = self.asks.borrow().get(key) {
            self.tabs.set_selected_page(page);
            return;
        }
        let Some(item) = shell.network.read(|app| inbox::find(app, key)) else {
            return;
        };
        let ask_page = AskPage::new(shell, item.clone());
        let page = self.tabs.append(&ask_page.root);
        page.set_title(&item.tab_title());
        page.set_icon(Some(&gtk::gio::ThemedIcon::new("alarm-symbolic")));
        self.tabs.set_selected_page(&page);
        self.asks.borrow_mut().insert(key.clone(), (page, ask_page));
    }

    /// An ask's tab closed (answered with one of its buttons), the list shown.
    pub fn close_ask(&self, shell: &Rc<Shell>, key: &HostItem) {
        let page = self.asks.borrow_mut().remove(key).map(|(p, _)| p);
        if let Some(page) = page {
            self.tabs.close_page(&page);
        }
        shell.view.borrow_mut().inbox_tabs.retain(|k| k != key);
        if let Some(list) = self.list_page.borrow().as_ref() {
            self.tabs.set_selected_page(list);
        }
    }

    /// One of a scene's --do actions (python_shot.py's act).
    pub fn act(&self, shell: &Rc<Shell>, what: &str) {
        let (name, value) = what.split_once(':').unwrap_or((what, ""));
        let foot = |scroll: &gtk::ScrolledWindow| {
            let adj = scroll.vadjustment();
            adj.set_value(adj.upper() - adj.page_size());
        };
        let ask = self.tabs.selected_page().and_then(|p| {
            self.asks.borrow().values().find(|(page, _)| *page == p).map(|(_, a)| Rc::clone(a))
        });
        match name {
            "pictures" => self.list.view_pictures.set_active(true),
            "search" => self.list.search.set_text(value),
            "dismissed-open" => {
                if !shell.setting("inbox_dismissed_open").as_bool().unwrap_or(false) {
                    self.list.dismissed_arrow.emit_clicked();
                }
                let scroll = self.list.scroll.clone();
                glib::timeout_add_local_once(Duration::from_millis(300), move || foot(&scroll));
            }
            "inbox-foot" => foot(&self.list.scroll),
            "show-more" => {
                let cards: Vec<_> = self.list.cards.borrow().values().map(|(_, c)| Rc::clone(c)).collect();
                for card in cards {
                    card.view.set_opened(true);
                }
            }
            "bots-filter" => {
                let first = shell.network.read(|app| inbox::lists(app, &Filter::default(), now(), &tz()).bots.first().cloned());
                if let Some(first) = first {
                    save_picks(shell, "inbox_bots", &BTreeSet::from([first]));
                    self.list.drawn.borrow_mut().clear();
                    self.refresh(shell);
                }
                self.list.bots_menu.popup();
            }
            "foot" => {
                if let Some(a) = ask {
                    foot(&a.scroll);
                }
            }
            "history" => {
                if let Some(a) = ask {
                    a.view.more.popup();
                }
            }
            "forward" => {
                if let Some(a) = ask
                    && let Some(route) = a.view.route.borrow().as_ref()
                {
                    route.popup();
                }
            }
            "attach" => {
                if let Some(a) = ask {
                    let chart = crate::attachtray::png_bytes(160, 100, 0x3b82f6ff);
                    a.tray.add(client_core::attachments::Attachment::from_bytes("chart.png", chart));
                    a.composer
                        .input
                        .buffer()
                        .set_text("Here's the chart from staging, for comparison.");
                }
            }
            "viewer" | "viewer-next" => {
                if let Some(a) = ask
                    && let Some(pic) = first_media(a.view.root.upcast_ref())
                {
                    crate::lightbox::open(&pic);
                }
            }
            _ => {}
        }
    }

    pub fn pictures_came(&self, shell: &Rc<Shell>) {
        pictures::came(shell);
    }

    fn filter(&self, shell: &Shell) -> Filter {
        Filter {
            query: self.list.search.text().trim().to_owned(),
            bots: picks(shell, "inbox_bots"),
            hosts: picks(shell, "inbox_running_hosts"),
        }
    }

    /// Drawn again from the hosts' state; called on every change while the window's up.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        let wanted = self.open_when.borrow().clone();
        if let Some(id) = wanted {
            let key = shell.network.read(|app| {
                inbox::asks(app)
                    .into_iter()
                    .find(|a| a.ask.id == id)
                    .map(|a| a.key())
            });
            if let Some(key) = key {
                self.open_when.replace(None);
                shell.view.borrow_mut().open_ask(key.clone());
                self.open_ask(shell, &key);
            }
        }
        if shell.view.borrow().main != MainPage::Inbox && !self.list.drawn.borrow().is_empty() {
            // (not shown: drawn as it's shown again, its tabs' titles kept as they are)
            return;
        }
        let filter = self.filter(shell);
        let lists = shell
            .network
            .read(|app| inbox::lists(app, &filter, now(), &tz()));
        self.refresh_tabs(shell, &lists.all);
        self.fill_filters(shell, &lists);
        let pictures_on = self.list.view_pictures.is_active();
        self.list.asks_view.set_visible(!pictures_on);
        self.list.gallery.set_visible(pictures_on);
        if pictures_on {
            self.fill_gallery(shell, &lists, &filter);
            return;
        }
        self.fill_cards(shell, &lists, &filter);
        self.fill_others(shell, &lists, &filter);
        let shown = !lists.asks.is_empty()
            || !lists.queued.is_empty()
            || !lists.dismissed.is_empty()
            || self.list.others.first_child().is_some();
        self.list.empty.set_label(&lists.empty_text(&filter));
        self.list.empty.set_visible(!shown);
    }

    /// Each ask's tab as its host says it now: retitled (revised), drawn again, or saying it isn't waiting any more.
    fn refresh_tabs(&self, shell: &Rc<Shell>, all: &[AskItem]) {
        let pages: Vec<(HostItem, adw::TabPage, Rc<AskPage>)> = self
            .asks
            .borrow()
            .iter()
            .map(|(k, (p, a))| (k.clone(), p.clone(), Rc::clone(a)))
            .collect();
        for (key, page, ask_page) in pages {
            let item = all.iter().find(|a| a.key() == key).cloned();
            if let Some(item) = item.as_ref() {
                page.set_title(&item.tab_title());
            }
            ask_page.refresh(item);
        }
        let _ = shell;
    }

    fn fill_filters(&self, shell: &Rc<Shell>, lists: &inbox::Lists) {
        let bots = picks(shell, "inbox_bots");
        let hosts = picks(shell, "inbox_running_hosts");
        let host_items: Vec<(String, String, bool)> = shell.network.read(|app| {
            let mut out = vec![];
            for r in app.hosts.remotes.values() {
                if r.mine() {
                    out.insert(0, ("local".to_owned(), say("senders.local", &[]), true));
                } else if r.alive() {
                    out.push((r.key.clone(), inbox::host_label(r), false));
                }
            }
            if !out.iter().any(|(k, _, _)| k == "local") {
                out.insert(0, ("local".to_owned(), say("senders.local", &[]), true));
            }
            out
        });
        let bot_names: Vec<(String, String)> = lists.bots.iter().map(|b| (b.clone(), b.clone())).collect();
        let host_names: Vec<(String, String)> = host_items.iter().map(|(k, n, _)| (k.clone(), n.clone())).collect();
        self.list
            .bots_menu
            .set_label(&filters::label(&bots, &bot_names, &say("inbox.all_bots", &[])));
        self.list.hosts_menu.set_label(&filters::label(
            &hosts,
            &host_names,
            &say("subscriptions.all_hosts", &[]),
        ));
        if !self.list.changed("filters", (&bot_names, &host_names, &bots, &hosts)) {
            return;
        }
        let faces: Vec<Option<PictureKey>> = shell.network.read(|app| {
            lists
                .bots
                .iter()
                .map(|name| {
                    app.hosts.remotes.values().find_map(|r| {
                        let chat = r
                            .chats
                            .iter()
                            .find(|c| !c.archived.unwrap_or(false) && flat(&c.bot).is_some_and(|b| &b.name == name))?;
                        client_core::pictures::bot_key(
                            &HostItem {
                                host: r.key.clone(),
                                id: chat.id.clone(),
                            },
                            chat,
                        )
                    })
                })
                .collect()
        });
        let bot_items = lists
            .bots
            .iter()
            .zip(faces)
            .map(|(name, face)| (name.clone(), name.clone(), ask::avatar(shell, face, name, 18)))
            .collect();
        let weak = Rc::downgrade(shell);
        self.list.bots_menu.set_popover(Some(&filters::popover(
            bot_items,
            &say("inbox.search_bots", &[]),
            &bots,
            move |key, additive| {
                if let Some(shell) = weak.upgrade() {
                    let mut p = picks(&shell, "inbox_bots");
                    pick_filter(&mut p, key, additive);
                    save_picks(&shell, "inbox_bots", &p);
                    shell.inbox.list.drawn.borrow_mut().clear();
                    shell.inbox.refresh(&shell);
                }
            },
        )));
        let host_items = host_items
            .into_iter()
            .map(|(key, name, mine)| {
                let icon = if mine { "computer-symbolic" } else { "network-server-symbolic" };
                (key, name, gtk::Image::from_icon_name(icon).upcast())
            })
            .collect();
        let weak = Rc::downgrade(shell);
        self.list.hosts_menu.set_popover(Some(&filters::popover(
            host_items,
            &say("subscriptions.search_hosts", &[]),
            &hosts,
            move |key, additive| {
                if let Some(shell) = weak.upgrade() {
                    let mut p = picks(&shell, "inbox_running_hosts");
                    pick_filter(&mut p, key, additive);
                    save_picks(&shell, "inbox_running_hosts", &p);
                    shell.inbox.list.drawn.borrow_mut().clear();
                    shell.inbox.refresh(&shell);
                }
            },
        )));
    }

    /// The cards: kept (what's typed or opened in them too), added, dropped, moved to where they go now.
    fn fill_cards(&self, shell: &Rc<Shell>, lists: &inbox::Lists, filter: &Filter) {
        let list = &self.list;
        let shown: Vec<&AskItem> = lists
            .asks
            .iter()
            .chain(&lists.queued)
            .chain(lists.dismissed.iter().flat_map(|(_, _, a)| a))
            .collect();
        let keep: BTreeSet<HostItem> = shown.iter().map(|a| a.key()).collect();
        list.cards.borrow_mut().retain(|k, (_, card)| {
            let kept = keep.contains(k);
            if !kept && let Some(parent) = card.root.parent().and_downcast::<gtk::Box>() {
                parent.remove(&card.root);
            }
            kept
        });
        let card_for = |item: &AskItem| -> Rc<AskCard> {
            let key = item.key();
            let state = hash((serde_json::to_string(&item.ask).unwrap_or_default(), item.alive, &item.chat.as_ref().map(|c| serde_json::to_string(c).unwrap_or_default())));
            let mut cards = list.cards.borrow_mut();
            match cards.get_mut(&key) {
                Some((was, card)) => {
                    if *was != state {
                        *was = state;
                        card.update(item.clone());
                    }
                    Rc::clone(card)
                }
                None => {
                    let card = AskCard::new(shell, item.clone());
                    cards.insert(key, (state, Rc::clone(&card)));
                    card
                }
            }
        };
        let place = |container: &gtk::Box, widgets: &[gtk::Widget]| {
            let mut prev: Option<gtk::Widget> = None;
            for w in widgets {
                if w.parent().as_ref() != Some(container.upcast_ref()) {
                    if let Some(parent) = w.parent().and_downcast::<gtk::Box>() {
                        parent.remove(w);
                    }
                    container.insert_child_after(w, prev.as_ref());
                } else if w.prev_sibling() != prev {
                    container.reorder_child_after(w, prev.as_ref());
                }
                prev = Some(w.clone());
            }
            // (what's left after them: not this section's any more)
            let mut extra = prev.as_ref().map_or_else(|| container.first_child(), |p| p.next_sibling());
            while let Some(w) = extra {
                extra = w.next_sibling();
                container.remove(&w);
            }
        };
        let query = filter.query.clone();
        let asks: Vec<gtk::Widget> = lists.asks.iter().map(|a| card_for(a).root.clone().upcast()).collect();
        place(&list.asks_box, &asks);
        let queued: Vec<gtk::Widget> = lists.queued.iter().map(|a| card_for(a).root.clone().upcast()).collect();
        place(&list.queued_box, &queued);
        list.queued_label.set_visible(!queued.is_empty());
        let open = shell.setting("inbox_dismissed_open").as_bool().unwrap_or(false);
        let mut gone: Vec<gtk::Widget> = vec![];
        for (_, label, items) in &lists.dismissed {
            gone.push(
                gtk::Label::builder()
                    .label(label)
                    .xalign(0.)
                    .css_classes(["sidebar-folder"])
                    .margin_start(HEAD_INSET as i32)
                    .build()
                    .upcast(),
            );
            gone.extend(items.iter().map(|a| card_for(a).root.clone().upcast()));
        }
        place(&list.dismissed_box, &gone);
        list.dismissed_head.set_visible(!lists.dismissed.is_empty());
        list.dismissed_box.set_visible(!lists.dismissed.is_empty() && open);
        list.dismissed_arrow
            .set_icon_name(if open { "pan-down-symbolic" } else { "pan-end-symbolic" });
        if open {
            list.dismissed_arrow.remove_css_class("collapsed");
        } else {
            list.dismissed_arrow.add_css_class("collapsed");
        }
        for (_, card) in list.cards.borrow().values() {
            if card.query() != query {
                card.draw_title(Some(&query));
            }
        }
    }

    fn fill_gallery(&self, shell: &Rc<Shell>, lists: &inbox::Lists, filter: &Filter) {
        let shown: Vec<AskItem> = lists
            .asks
            .iter()
            .chain(&lists.queued)
            .chain(lists.dismissed.iter().flat_map(|(_, _, a)| a))
            .cloned()
            .collect();
        let mut shown = shown;
        shown.sort_by(|a, b| b.ask.at.as_f64().unwrap_or(0.).total_cmp(&a.ask.at.as_f64().unwrap_or(0.)));
        let days = inbox::gallery(&shown, now(), &tz());
        let key: Vec<_> = days
            .iter()
            .flat_map(|(k, _, tiles)| {
                tiles.iter().map(move |t| (k.clone(), t.ask.clone(), t.version, t.name.clone(), t.title.clone(), t.line.clone()))
            })
            .collect();
        if !self.list.changed("gallery", (&key, &filter.query)) {
            return;
        }
        let gallery = &self.list.gallery;
        clear(gallery);
        if days.is_empty() {
            gallery.append(
                &gtk::Label::builder()
                    .label(inbox::gallery_empty(filter))
                    .css_classes(["dim-label"])
                    .vexpand(true)
                    .valign(gtk::Align::Center)
                    .margin_top(80)
                    .build(),
            );
            return;
        }
        for (i, (_, label, tiles)) in days.iter().enumerate() {
            gallery.append(
                &gtk::Label::builder()
                    .label(label)
                    .xalign(0.)
                    .css_classes(["heading"])
                    .margin_top(if i == 0 { 0 } else { 14 })
                    .build(),
            );
            let grid = pictures::grid(GALLERY_TILE as i32, GALLERY_ROW as i32, GALLERY_GAP);
            for t in tiles {
                grid.add(&self.gallery_tile(shell, t, &filter.query));
            }
            gallery.append(&grid);
        }
    }

    /// One of an ask's pictures in the gallery: cropped to a fixed shape, its ask's title under it (bold, one line),
    /// then who asked and when, dim. The picture opens large; the words open the ask.
    fn gallery_tile(&self, shell: &Rc<Shell>, tile: &inbox::Tile, query: &str) -> gtk::Box {
        let b = column(2);
        let mut meta = tile.meta.clone();
        meta.width = Some(Some(16));
        meta.height = Some(Some(10));
        let (holder, pic) = pictures::wide(&meta, &tile.alt);
        pic.remove_css_class("ask-picture");
        pic.set_content_fit(gtk::ContentFit::Cover);
        holder.set_halign(gtk::Align::Fill);
        pictures::want(
            shell,
            PictureKey::Ask {
                ask: tile.ask.clone(),
                version: tile.version,
                name: tile.name.clone(),
            },
            &pic,
            &tile.meta,
            &tile.alt,
        );
        let frame = gtk::Overlay::builder()
            .child(&holder)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["ask-preview"])
            .margin_bottom(4)
            .build();
        b.append(&frame);
        let words = column(2);
        let title = gtk::Label::builder()
            .label(&tile.title)
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .tooltip_text(&tile.title)
            .build();
        shade_found(&title, query);
        words.append(&title);
        words.append(
            &gtk::Label::builder()
                .label(&tile.line)
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .css_classes(["dim-label", "caption"])
                .build(),
        );
        words.set_cursor_from_name(Some("pointer"));
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(shell);
        let key = tile.ask.clone();
        click.connect_released(move |_, _, _, _| {
            if let Some(shell) = weak.upgrade() {
                shell.open_ask(key.clone());
            }
        });
        words.add_controller(click);
        b.append(&words);
        b
    }

    /// Warnings, Pending requests and Running, as the sidebar draws their rows (drawn again only as they change).
    fn fill_others(&self, shell: &Rc<Shell>, lists: &inbox::Lists, filter: &Filter) {
        let list = &self.list;
        // (a new usage alert said once in a toast too)
        for w in &lists.warnings {
            let said = format!("{}|{}|{}|{:?}", w.host, w.alert.key, w.alert.window, w.alert.resets);
            if list.alerts_said.borrow_mut().insert(said) {
                shell.toast(&inbox::usage_alert_line(&w.alert, false, now(), &tz()));
            }
        }
        let folded = folded(shell);
        let key = (
            lists
                .warnings
                .iter()
                .map(|w| format!("{}{:?}", w.host, serde_json::to_string(&w.alert).ok()))
                .collect::<Vec<_>>(),
            lists
                .pending
                .iter()
                .chain(&lists.running)
                .map(|r| format!("{}|{}|{}|{:?}|{}", r.host, r.chat.id, r.alive, r.kind, r.name()))
                .collect::<Vec<_>>(),
            &folded,
            &filter.query,
        );
        if !list.changed("others", key) {
            return;
        }
        while let Some(row) = list.others.first_child() {
            list.others.remove(&row);
        }
        list.peeks.borrow_mut().clear();
        let header = |name: &'static str, title: String| {
            let (head, arrow) = group_header(&title, "", false, folded.contains(name));
            let weak = Rc::downgrade(shell);
            arrow.connect_clicked(move |_| {
                let Some(shell) = weak.upgrade() else { return };
                let mut f = folded_of(&shell);
                if !f.remove(name) {
                    f.insert(name.to_owned());
                }
                save_picks(&shell, "inbox_folded", &f);
                let shell2 = Rc::clone(&shell);
                glib::idle_add_local_once(move || shell2.inbox.refresh(&shell2));
            });
            list.others.append(
                &gtk::ListBoxRow::builder()
                    .child(&head)
                    .activatable(false)
                    .selectable(false)
                    .build(),
            );
        };
        if !lists.warnings.is_empty() {
            header("warnings", say("usage_alerts.warnings", &[]));
            if !folded.contains("warnings") {
                for w in &lists.warnings {
                    list.others.append(&alert_row(shell, w));
                }
            }
        }
        for (name, title, group) in [
            ("pending", say("inbox.pending_requests", &[]), &lists.pending),
            ("running", say("signal.running", &[]), &lists.running),
        ] {
            if group.is_empty() {
                continue;
            }
            header(name, title);
            if folded.contains(name) {
                continue;
            }
            for r in group {
                list.others.append(&self.chat_row(shell, r, &filter.query));
                if let RowKind::Running {
                    working,
                    doing,
                    peeks,
                    runs,
                    ..
                } = &r.kind
                {
                    if *working && (!doing.is_empty() || *peeks) {
                        list.others.append(&self.doing_row(shell, r, doing, *peeks));
                    }
                    for run in runs {
                        list.others.append(&task_run_row(r, run));
                    }
                }
            }
        }
        self.peek_soon(shell);
    }

    /// A Pending or Running chat, as the sidebar's row, with its tag (Allow: …, Cut short, its model and host) and
    /// controls (Allow, Deny; Continue) before its dot.
    fn chat_row(&self, shell: &Rc<Shell>, r: &ChatRow, query: &str) -> gtk::ListBoxRow {
        let dot = match &r.kind {
            RowKind::Permission { .. } | RowKind::Cut { .. } | RowKind::Waiting => Dot::Waiting,
            RowKind::Finished => Dot::Done,
            RowKind::Running { working: true, .. } => Dot::Working,
            RowKind::Running { .. } => Dot::Inactive,
        };
        let name = r.name();
        let row = if r.is_bot() {
            bot_row(&name, dot)
        } else {
            chat_row(&name, r.depth, dot, !r.alive)
        };
        row.set_activatable(true);
        row.set_widget_name(&format!("{}\u{1}{}", r.host, r.chat.id));
        let Some(line) = row.child().and_downcast::<gtk::Box>() else {
            return row;
        };
        if !query.is_empty() {
            let mut child = line.first_child();
            while let Some(c) = child {
                if let Some(label) = c.downcast_ref::<gtk::Label>()
                    && label.hexpands()
                {
                    shade_found(label, query);
                    break;
                }
                child = c.next_sibling();
            }
        }
        let before_dot = |w: &gtk::Widget| {
            let dot = line.last_child();
            match dot.as_ref().and_then(|d| d.prev_sibling()) {
                Some(prev) => line.insert_child_after(w, Some(&prev)),
                None => line.prepend(w),
            }
        };
        let tag = |text: &str, most: i32| -> gtk::Widget {
            gtk::Label::builder()
                .label(text)
                .valign(gtk::Align::Center)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(most)
                .css_classes(["row-tag"])
                .build()
                .upcast()
        };
        match &r.kind {
            RowKind::Permission {
                tag: words,
                request_id,
                answers,
            } => {
                before_dot(&tag(words, 30));
                if *answers {
                    for (allow, label) in [(true, say("common.allow", &[])), (false, say("common.deny", &[]))] {
                        let b = gtk::Button::builder()
                            .label(label)
                            .valign(gtk::Align::Center)
                            .css_classes(["flat"])
                            .build();
                        let request = Request::Permission {
                            session: r.chat.id.clone(),
                            request_id: request_id.clone(),
                            allow,
                        };
                        let (weak, host) = (Rc::downgrade(shell), r.host.clone());
                        b.connect_clicked(move |_| {
                            if let Some(shell) = weak.upgrade() {
                                shell.request(&host, request.to_value(), |shell, reply| {
                                    if inbox::reply_error(&reply).is_some() {
                                        shell.toast(&say("inbox.not_waiting", &[]));
                                    }
                                });
                            }
                        });
                        line.append(&b);
                    }
                }
            }
            RowKind::Cut { answers } => {
                before_dot(&tag(&say("cut_short.line", &[]), 30));
                if *answers {
                    let b = gtk::Button::builder()
                        .label(say("common.continue", &[]))
                        .valign(gtk::Align::Center)
                        .css_classes(["flat"])
                        .build();
                    let request = Request::Continue {
                        session: r.chat.id.clone(),
                    };
                    let (weak, host) = (Rc::downgrade(shell), r.host.clone());
                    b.connect_clicked(move |_| {
                        if let Some(shell) = weak.upgrade() {
                            shell.request(&host, request.to_value(), |shell, reply| {
                                if let Some(why) = inbox::reply_error(&reply) {
                                    shell.toast(&why);
                                }
                            });
                        }
                    });
                    line.append(&b);
                }
            }
            RowKind::Running { model, host, .. } => {
                if let Some((value, name)) = model {
                    let m = gtk::Box::builder()
                        .spacing(4)
                        .valign(gtk::Align::Center)
                        .css_classes(["row-model"])
                        .build();
                    if let Some(icon) = models::icon(value, name) {
                        m.append(&gtk::Image::from_icon_name(&icon));
                    }
                    m.append(
                        &gtk::Label::builder()
                            .label(name)
                            .ellipsize(gtk::pango::EllipsizeMode::End)
                            .max_width_chars(22)
                            .css_classes(["dim-label", "caption"])
                            .build(),
                    );
                    before_dot(m.upcast_ref());
                }
                if !host.is_empty() {
                    before_dot(&tag(host, 20));
                }
            }
            RowKind::Waiting | RowKind::Finished => {}
        }
        row
    }

    /// What a working chat is doing, under its row: its turn's latest tool calls in plain words, the newest last and
    /// the older dimmed; at their right, small, what its tools look at (fetched again every PEEK_S while shown).
    fn doing_row(&self, _shell: &Rc<Shell>, r: &ChatRow, doing: &[String], peeks: bool) -> gtk::ListBoxRow {
        let outer = gtk::Box::builder()
            .spacing(8)
            .margin_start(10 + 18)
            .margin_end(10)
            .margin_bottom(4)
            .build();
        let lines = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Start)
            .css_classes(["running-doing"])
            .build();
        for (i, d) in doing.iter().enumerate() {
            let line = gtk::Label::builder()
                .label(d)
                .xalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .tooltip_text(d)
                .css_classes(["caption"])
                .build();
            if i + 1 < doing.len() {
                line.add_css_class("dim-label");
            }
            lines.append(&line);
        }
        outer.append(&lines);
        let pics = gtk::Box::builder()
            .spacing(6)
            .valign(gtk::Align::Start)
            .build();
        outer.append(&pics);
        if peeks {
            self.list
                .peeks
                .borrow_mut()
                .push((r.host.clone(), r.chat.id.clone(), pics));
        }
        let row = gtk::ListBoxRow::builder().child(&outer).activatable(true).build();
        row.set_widget_name(&format!("{}\u{1}{}", r.host, r.chat.id));
        row
    }

    /// Running's pictures fetched now, and again every PEEK_S while the Inbox is shown.
    fn peek_soon(&self, shell: &Rc<Shell>) {
        self.peek_all(shell);
        if self.list.peeking.get() || self.list.peeks.borrow().is_empty() {
            return;
        }
        self.list.peeking.set(true);
        let weak = Rc::downgrade(shell);
        glib::timeout_add_local(Duration::from_secs(inbox::PEEK_S), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if shell.inbox.list.peeks.borrow().is_empty() {
                shell.inbox.list.peeking.set(false);
                return glib::ControlFlow::Break;
            }
            if shell.inbox.list.scroll.is_mapped() {
                shell.inbox.peek_all(&shell);
            }
            glib::ControlFlow::Continue
        });
    }

    fn peek_all(&self, shell: &Rc<Shell>) {
        for (host, chat, pics) in self.list.peeks.borrow().iter() {
            let pics = pics.downgrade();
            let request = Request::Peek {
                session: chat.clone(),
            };
            shell.request(host, request.to_value(), move |_, reply| {
                if let Some(pics) = pics.upgrade() {
                    peeked(&pics, &reply);
                }
            });
        }
    }
}

fn folded_of(shell: &Shell) -> BTreeSet<String> {
    folded(shell)
}

/// peek's answer drawn at a Running row's right, small: its browser's page, its terminal's last lines; each made once
/// and changed in place as the next comes.
fn peeked(pics: &gtk::Box, reply: &Value) {
    if reply["op"] != "peek" {
        return;
    }
    use base64::Engine as _;
    let jpeg = reply["browser"]["jpeg"]
        .as_str()
        .and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok());
    let tex = jpeg.as_deref().and_then(|bytes| crate::media::still_texture(bytes, pics.scale_factor()));
    let page = pics
        .first_child()
        .and_downcast::<crate::layout::Layout>()
        .and_then(|holder| holder.first_child())
        .and_downcast::<gtk::Picture>();
    let page = match (page, &tex) {
        (Some(p), _) => Some(p),
        (None, Some(tex)) => {
            // (held at PEEK_W wide, its shape's height, PEEK_H at most: a picture alone asks for its texture's size)
            let w = PEEK_W as i32;
            let h = ((w as f32 * tex.height() as f32 / tex.width().max(1) as f32).round() as i32).min(PEEK_H as i32);
            let p = gtk::Picture::builder()
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Cover)
                .css_classes(["running-peek"])
                .tooltip_text(say("inbox.peek_browser", &[]))
                .build();
            let holder = crate::layout::Layout::new(
                move |_, orientation, _| if orientation == gtk::Orientation::Horizontal { (w, w) } else { (h, h) },
                |layout, width, height| {
                    for child in layout.children() {
                        crate::layout::place(&child, 0, 0, width, height);
                    }
                },
            );
            holder.set_valign(gtk::Align::Start);
            holder.add(&p);
            pics.prepend(&holder);
            Some(p)
        }
        (None, None) => None,
    };
    if let Some(p) = page {
        p.set_paintable(tex.as_ref());
        p.set_visible(tex.is_some());
        if let Some(holder) = p.parent() {
            holder.set_visible(tex.is_some());
        }
    }
    let term: Vec<String> = reply["terminal"]
        .as_array()
        .map(|t| t.iter().filter_map(|l| l.as_str().map(str::to_owned)).collect())
        .unwrap_or_default();
    let label = pics.last_child().and_downcast::<gtk::Label>();
    let label = match label {
        Some(l) => Some(l),
        None if !term.is_empty() => {
            let l = gtk::Label::builder()
                .xalign(0.)
                .yalign(0.)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(PEEK_COLS as i32)
                .height_request(PEEK_H as i32)
                .css_classes(["monospace", "running-peek", "running-peek-terminal"])
                .build();
            pics.append(&l);
            Some(l)
        }
        None => None,
    };
    if let Some(l) = label {
        let last: Vec<&str> = term.iter().rev().take(3).rev().map(String::as_str).collect();
        l.set_label(&last.join("\n"));
        l.set_visible(!term.is_empty());
    }
}

/// A usage alert: its sign, its words (whose, how far, when it resets, how many chats are on it), Dismiss.
fn alert_row(shell: &Rc<Shell>, w: &inbox::Warning) -> gtk::ListBoxRow {
    let b = gtk::Box::builder()
        .spacing(8)
        .margin_start(px("rows.header-start"))
        .margin_end(6)
        .margin_top(2)
        .margin_bottom(2)
        .build();
    b.append(&gtk::Image::from_icon_name("dialog-warning-symbolic"));
    let words = inbox::usage_alert_line(&w.alert, true, now(), &tz());
    b.append(
        &gtk::Label::builder()
            .label(&words)
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .tooltip_text(&words)
            .build(),
    );
    let go = gtk::Button::builder()
        .label(say("code_apart.dismiss", &[]))
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .tooltip_text(say("usage_alerts.dismiss_tip", &[]))
        .build();
    let (weak, host, request) = (Rc::downgrade(shell), w.host.clone(), Request::DismissAlert(w.alert.clone()));
    go.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            shell.request(&host, request.to_value(), |shell, reply| {
                if let Some(why) = inbox::reply_error(&reply) {
                    shell.toast(&why);
                }
            });
        }
    });
    b.append(&go);
    gtk::ListBoxRow::builder()
        .child(&b)
        .activatable(false)
        .selectable(false)
        .css_classes(["usage-alert"])
        .build()
}

/// A Bot's task's run in Running, under the Bot's row: Task “name”, its dot (waiting while it asks).
fn task_run_row(r: &ChatRow, run: &inbox::TaskRun) -> gtk::ListBoxRow {
    let b = gtk::Box::builder()
        .spacing(8)
        .margin_start(10 + 18)
        .margin_end(10)
        .margin_top(4)
        .margin_bottom(4)
        .build();
    b.append(
        &gtk::Label::builder()
            .label(run.title())
            .xalign(0.)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .build(),
    );
    b.append(&crate::sidebar::status_dot(if run.asking { Dot::Waiting } else { Dot::Working }));
    let row = gtk::ListBoxRow::builder().child(&b).activatable(true).build();
    row.set_widget_name(&format!("{}\u{1}{}", r.host, r.chat.id));
    row
}

/// The first picture under widget that shows its media (one a click opens large).
fn first_media(widget: &gtk::Widget) -> Option<gtk::Widget> {
    if widget.is::<gtk::Picture>() && crate::media::media_of(widget).is_some() {
        return Some(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        if let Some(found) = first_media(&c) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}
