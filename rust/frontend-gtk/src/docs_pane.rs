//! A notebook of docs shown and edited as a Bot's Memory page shows a Bot's (botmemory.BotMemory), for any notebook
//! client_core::docs::DocsView shows: a Bot's (the side panel's Memory page) or the host's Shared notebook (#596's
//! Shared page, as shareddocs.SharedPage wraps BotMemory). Construct a DocsPane, put its root where it goes, and call
//! show(network, Some(DocsTarget { host, session })) with the notebook to show (session: the Bot's id, or
//! client_core::docs::SHARED), refresh() as its agent's turn ends, show_pages(true) to open its list of pages.
//!
//! Its breadcrumb (docs / a page / its sub-page: each a menu of the pages under it) and its list of pages (Record's
//! compact rows, sliding shut and open as the main sidebar does) on the panel's colour; only the page on the dark
//! inside, with the review bar under it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};

use adw::prelude::*;
use client_core::{
    copy::say,
    docs::{Ask, DocsTarget, DocsView},
    markdown_page::{LinkTo, short_page},
    network::Network,
};
use gtk::{glib, graphene, pango};
use gtk4 as gtk;
use libadwaita as adw;

use crate::{
    page_editor::PageEditor, review_bar::ReviewBar, side_panel::slide::PaneSlide,
    widgets::px,
};

pub struct DocsPane {
    /// What's put in the window.
    pub root: adw::ToastOverlay,
    core: RefCell<DocsView>,
    network: RefCell<Option<Network>>,
    bar: gtk::Box,
    crumbs: gtk::Box,
    tree: gtk::ListBox,
    tree_lines: gtk::DrawingArea,
    tree_scroll: gtk::Overlay,
    tree_btn: gtk::ToggleButton,
    slide: RefCell<Option<PaneSlide>>,
    main: gtk::Box,
    offline: gtk::Label,
    empty: adw::StatusPage,
    pub editor: Rc<PageEditor>,
    review: RefCell<Option<Rc<ReviewBar>>>,
    timer: RefCell<Option<glib::SourceId>>,
    /// The tree's rows: their pages and depths, for its lines.
    rows: RefCell<Vec<(gtk::ListBoxRow, gtk::Label, usize, String)>>,
    drawn_tree: RefCell<Option<u64>>,
    pages_open: Cell<bool>,
    /// What the scenes ask of it (--scene: pages, pick:PAGE, crumb-menu:N), each done once its data's in.
    scene: RefCell<Vec<String>>,
}

fn mark_attrs(kind: &str) -> pango::AttrList {
    let ([r, g, b], a) = crate::page_editor::diff_token(kind, Some("diff.mark-alpha"));
    let attrs = pango::AttrList::new();
    let c = |v: u8| v as u16 * 257;
    attrs.insert(pango::AttrColor::new_background(c(r), c(g), c(b)));
    attrs.insert(pango::AttrInt::new_background_alpha((a * 65535.) as u16));
    if kind == "removed" {
        attrs.insert(pango::AttrInt::new_strikethrough(true));
    }
    attrs
}

impl DocsPane {
    pub fn new() -> Rc<Self> {
        let root = adw::ToastOverlay::new();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_child(Some(&column));
        let bar = gtk::Box::builder()
            .spacing(4)
            .margin_start(8)
            .margin_end(6)
            .margin_top(4)
            .margin_bottom(4)
            .visible(false)
            .build();
        let crumbs = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        bar.append(
            &gtk::ScrolledWindow::builder()
                .child(&crumbs)
                .hexpand(true)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .hscrollbar_policy(gtk::PolicyType::External)
                .propagate_natural_height(true)
                .build(),
        );
        let record = gtk::Button::builder()
            .icon_name("document-open-symbolic")
            .css_classes(["flat"])
            .valign(gtk::Align::Center)
            .tooltip_text(say("bot_memory.open_in_record", &[]))
            .build();
        bar.append(&record);
        let tree_btn = gtk::ToggleButton::builder()
            .icon_name("view-list-symbolic")
            .css_classes(["flat"])
            .tooltip_text(say("bot_memory.all_docs", &[]))
            .valign(gtk::Align::Center)
            .build();
        bar.append(&tree_btn);
        column.append(&bar);
        let tree = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        let tree_lines = gtk::DrawingArea::builder().can_target(false).build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&tree)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .build();
        let tree_scroll = gtk::Overlay::builder()
            .child(&scroll)
            .width_request(150)
            .visible(false)
            .css_classes(["session-sidebar"])
            .build();
        tree_scroll.add_overlay(&tree_lines);
        let area = tree_lines.clone();
        scroll
            .vadjustment()
            .connect_value_changed(move |_| area.queue_draw());
        let main = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .build();
        crate::app::inside(&main, false);
        main.set_margin_start(0);
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&tree_scroll)
            .end_child(&main)
            .resize_start_child(false)
            .resize_end_child(true)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .wide_handle(false)
            .vexpand(true)
            .css_classes(["main-split", "inside-after"])
            .build();
        column.append(&split);
        let offline = gtk::Label::builder()
            .wrap(true)
            .xalign(0.)
            .visible(false)
            .css_classes(["memory-offline"])
            .build();
        let grey = gtk::CssProvider::new();
        grey.load_from_string(
            ".memory-offline { background: alpha(currentColor, 0.08); color: alpha(currentColor, 0.75); \
             padding: 8px 12px; }",
        );
        #[allow(deprecated)]
        offline
            .style_context()
            .add_provider(&grey, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        main.append(&offline);
        let empty = adw::StatusPage::builder()
            .icon_name("document-edit-symbolic")
            .vexpand(true)
            .title(say("bot_memory.no_memory", &[]))
            .build();
        main.append(&empty);
        let editor = PageEditor::new();
        editor.root.set_visible(false);
        main.append(&editor.root);
        let pane = Rc::new(Self {
            root,
            core: RefCell::new(DocsView::new()),
            network: RefCell::default(),
            bar,
            crumbs,
            tree: tree.clone(),
            tree_lines: tree_lines.clone(),
            tree_scroll: tree_scroll.clone(),
            tree_btn: tree_btn.clone(),
            slide: RefCell::default(),
            main: main.clone(),
            offline,
            empty,
            editor: editor.clone(),
            review: RefCell::default(),
            timer: RefCell::default(),
            rows: RefCell::default(),
            drawn_tree: RefCell::default(),
            pages_open: Cell::new(false),
            scene: RefCell::default(),
        });
        let weak = Rc::downgrade(&pane);
        let weak2 = weak.clone();
        let review = ReviewBar::new(
            move |delta| {
                if let Some(pane) = weak.upgrade() {
                    pane.core.borrow_mut().step(delta);
                    pane.draw(true);
                }
            },
            move |accept, all| {
                if let Some(pane) = weak2.upgrade() {
                    let asks = pane.core.borrow_mut().decide(accept, all, Instant::now());
                    pane.send(asks);
                    pane.draw(true);
                    // (what's decided saved a moment on: the timer set for it, else it waited for the next keystroke)
                    pane.arm();
                }
            },
        );
        main.append(&review.root);
        *pane.review.borrow_mut() = Some(review);
        let slide = PaneSlide::new(&split, &tree_scroll, &[tree_btn.clone()], false);
        slide.set_open_size(200);
        *pane.slide.borrow_mut() = Some(slide);
        let weak = Rc::downgrade(&pane);
        tree_scroll.connect_visible_notify(move |w| {
            if let Some(pane) = weak.upgrade() {
                let on = w.is_visible();
                pane.pages_open.set(on);
                if let Some(review) = pane.review.borrow().as_ref() {
                    review.compact(on);
                }
                pane.main
                    .set_margin_start(if on { px("gap.inside") } else { 0 });
            }
        });
        let weak = Rc::downgrade(&pane);
        tree.connect_row_activated(move |_, row| {
            let Some(pane) = weak.upgrade() else { return };
            let page = pane
                .rows
                .borrow()
                .iter()
                .find(|(r, ..)| r == row)
                .map(|(.., p)| p.clone());
            if let Some(page) = page {
                pane.pick(&page);
            }
        });
        let weak = Rc::downgrade(&pane);
        tree_lines.set_draw_func(move |area, cr, _, _| {
            let Some(pane) = weak.upgrade() else { return };
            let rows = pane.rows.borrow();
            let color = area.color();
            cr.set_source_rgba(
                color.red() as f64,
                color.green() as f64,
                color.blue() as f64,
                color.alpha() as f64 * 0.3,
            );
            // (one line per parent: down from under it to its last child, then across to it)
            for (i, (_, label, depth, page)) in rows.iter().enumerate() {
                let last = rows[i + 1..]
                    .iter()
                    .take_while(|(_, _, d, _)| d > depth)
                    .filter(|(_, _, d, p)| *d == depth + 1 && p.starts_with(page.as_str()))
                    .last();
                let Some((_, child, ..)) = last else { continue };
                let (Some(pb), Some(cb)) = (label.compute_bounds(area), child.compute_bounds(area))
                else {
                    continue;
                };
                let x = (pb.x() + 5.).round() as f64;
                let top = (pb.y() + pb.height() + 1.).round() as f64;
                let mid = (cb.y() + cb.height() / 2.).round() as f64;
                let end = (cb.x() - 4.).round() as f64;
                if mid > top && end > x {
                    cr.rectangle(x, top, 1., mid - top + 1.);
                    cr.rectangle(x + 1., mid, end - x - 1., 1.);
                }
            }
            let _ = cr.fill();
        });
        let weak = Rc::downgrade(&pane);
        editor.connect_typed(move |kept| {
            if let Some(pane) = weak.upgrade() {
                pane.core.borrow_mut().typed(&kept, Instant::now());
                pane.arm();
            }
        });
        let weak = Rc::downgrade(&pane);
        editor.connect_link(move |to| {
            if let Some(pane) = weak.upgrade() {
                pane.follow(to);
            }
        });
        let weak = Rc::downgrade(&pane);
        editor.set_written(move |name| {
            weak.upgrade().is_none_or(|pane| {
                let core = pane.core.borrow();
                let page = core.page_named(name);
                core.has_file(&page)
            })
        });
        let weak = Rc::downgrade(&pane);
        record.connect_clicked(move |_| {
            if let Some(pane) = weak.upgrade() {
                pane.open_in_record();
            }
        });
        pane.draw(false);
        pane
    }

    /// The notebook shown (None: none), read from its host.
    pub fn show(self: &Rc<Self>, network: &Network, target: Option<DocsTarget>) {
        *self.network.borrow_mut() = Some(network.clone());
        if let Some(t) = &target {
            let alive = network.read(|app| client_core::side_panel::memory::alive(app, &t.host));
            self.core.borrow_mut().set_alive(alive);
        }
        let asks = self.core.borrow_mut().show(target);
        self.send(asks);
        self.draw(true);
    }

    /// Read again, its host's reach looked at again (the page opened once more).
    pub fn recheck(self: &Rc<Self>, network: &Network) {
        let host = self.core.borrow().target().map(|t| t.host.clone());
        if let Some(host) = host {
            let alive = network.read(|app| client_core::side_panel::memory::alive(app, &host));
            self.core.borrow_mut().set_alive(alive);
        }
        self.refresh();
        self.draw(false);
    }

    /// Read again (its agent's turn ended: it may have written in it).
    pub fn refresh(self: &Rc<Self>) {
        let asks = self.core.borrow_mut().refresh();
        self.send(asks);
    }

    /// The list of pages beside the page, or not (☰).
    pub fn show_pages(&self, on: bool) {
        if let Some(slide) = self.slide.borrow().as_ref() {
            slide.set_shown(on);
        }
    }

    /// The text as wide as Full-width text has it.
    pub fn set_full_width(&self, full: bool) {
        self.editor.set_full_width(full);
    }

    /// What's written saved now (the window closing).
    pub fn stop(self: &Rc<Self>) {
        let asks = self.core.borrow_mut().stop();
        self.send(asks);
    }

    /// Its host put out of reach (the scenes' host:gone): deactivated through the network, so its link and client go,
    /// and read again, which fails; the page kept as it was last read, greyed under the line saying so. Activated
    /// again a moment later, so the sandbox's hosts file is left as it was (nothing re-reads it here till asked).
    fn host_gone(self: &Rc<Self>) {
        let Some(network) = self.network.borrow().clone() else {
            return;
        };
        let Some(host) = self.core.borrow().target().map(|t| t.host.clone()) else {
            return;
        };
        network.deactivate(&host, true);
        self.core.borrow_mut().set_alive(false);
        self.refresh();
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            network.deactivate(&host, false);
        });
    }

    /// What the scenes ask of it, done as its data comes in.
    pub fn set_scene(self: &Rc<Self>, asks: &[String]) {
        *self.scene.borrow_mut() = asks
            .iter()
            .filter(|a| {
                *a == "pages"
                    || *a == "host:gone"
                    || *a == "doc-accept"
                    || *a == "follow-chat"
                    || ["pick:", "crumb-menu:", "hold:", "doc-write:"]
                        .iter()
                        .any(|p| a.starts_with(p))
            })
            .cloned()
            .collect();
    }

    /// The scene's next ask done a moment on, as its data's settled.
    fn next_scene(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            if let Some(pane) = weak.upgrade() {
                pane.act_scene();
            }
        });
    }

    fn act_scene(self: &Rc<Self>) {
        let (listed, sensitive) = {
            let core = self.core.borrow();
            (core.listed(), core.sensitive)
        };
        if !listed || !sensitive || self.scene.borrow().is_empty() {
            return;
        }
        let ask = self.scene.borrow_mut().remove(0);
        if let Some(rest) = ask.strip_prefix("hold:") {
            // (hold:accept:0.5: Accept held halfway, once there are changes to decide)
            let (which, at) = rest.split_once(':').unwrap_or((rest, "0.5"));
            if self.core.borrow().bar().n == 0 {
                self.scene.borrow_mut().insert(0, ask.clone());
                return;
            }
            if let Some(review) = self.review.borrow().as_ref() {
                review.freeze(which == "accept", at.parse().unwrap_or(0.5));
            }
            return;
        }
        if ask == "host:gone" {
            self.host_gone();
            return;
        }
        // (doc-accept: every change accepted, as Accept pressed with all of them: once there are some)
        if ask == "doc-accept" {
            if self.core.borrow().bar().n == 0 {
                self.scene.borrow_mut().insert(0, ask);
                return;
            }
            let asks = self.core.borrow_mut().decide(true, true, Instant::now());
            self.send(asks);
            self.draw(true);
            self.arm();
            self.next_scene();
            return;
        }
        // (doc-write:TEXT: TEXT typed at the page's end, as it'd be typed, \n a new line)
        if let Some(text) = ask.strip_prefix("doc-write:") {
            let buffer = self.editor.text_view().buffer();
            let mut end = buffer.end_iter();
            buffer.insert(&mut end, &text.replace("\\n", "\n"));
            self.next_scene();
            return;
        }
        // (follow-chat: the shown page's last chat: link followed, as a click on it is)
        if ask == "follow-chat" {
            let text = self.core.borrow().tracked().kept.clone();
            let link = text.split("](").skip(1).filter_map(|rest| {
                let uri = rest.split(')').next()?;
                crate::bookmarks::chat_link(uri).map(|_| uri.to_owned())
            }).last();
            match link {
                Some(uri) => self.follow(LinkTo::Uri(uri)),
                None => self.scene.borrow_mut().insert(0, ask),
            }
            return;
        }
        if ask == "pages" {
            self.show_pages(true);
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(pane) = weak.upgrade() {
                    pane.act_scene();
                }
            });
        } else if let Some(page) = ask.strip_prefix("pick:") {
            self.pick(page);
        } else if let Some(n) = ask.strip_prefix("crumb-menu:") {
            let n: usize = n.parse().unwrap_or(0);
            let mut child = self.crumbs.first_child();
            let mut i = 0;
            while let Some(c) = child {
                if let Some(button) = c.downcast_ref::<gtk::MenuButton>() {
                    if i == n {
                        let button = button.clone();
                        glib::timeout_add_local_once(Duration::from_millis(300), move || {
                            button.popup()
                        });
                        break;
                    }
                    i += 1;
                }
                child = c.next_sibling();
            }
        }
    }

    pub fn pick(self: &Rc<Self>, page: &str) {
        let asks = self.core.borrow_mut().pick(page);
        self.send(asks);
        self.draw(true);
    }

    /// A link followed: a doc page it names, a bookmark's chat (chat:SESSION) opened, else a web address opened; an
    /// @name or other path said not found.
    fn follow(self: &Rc<Self>, to: LinkTo) {
        let page = {
            let core = self.core.borrow();
            match &to {
                LinkTo::Page(name) => Some(core.page_named(name)),
                LinkTo::Uri(uri) => core.md_link(uri),
                LinkTo::Ref(_) => None,
            }
        };
        if let Some(page) = page {
            return self.pick(&page);
        }
        match to {
            // (a bookmark's source, its chat (BaudeInternal#621): opened in the window, on whichever host has it)
            LinkTo::Uri(uri) if crate::bookmarks::chat_link(&uri).is_some() => {
                let chat = crate::bookmarks::chat_link(&uri).unwrap_or_default();
                let prefer = self.core.borrow().target().map(|t| t.host.clone());
                let opened = crate::app::shell_for(&self.root)
                    .or_else(crate::app::active_shell)
                    .is_some_and(|shell| crate::bookmarks::open_chat(&shell, &chat, prefer.as_deref()));
                if !opened {
                    self.root.add_toast(adw::Toast::new(&say("bookmarks.chat_gone", &[])));
                }
            }
            LinkTo::Uri(uri) if uri.contains("://") => {
                let launcher = gtk::UriLauncher::new(&uri);
                let window = self.root.root().and_downcast::<gtk::Window>();
                launcher.launch(window.as_ref(), gtk::gio::Cancellable::NONE, |_| {});
            }
            LinkTo::Uri(name) | LinkTo::Ref(name) | LinkTo::Page(name) => {
                self.root
                    .add_toast(adw::Toast::new(&format!("@{name}: not found")));
            }
        }
    }

    fn open_in_record(self: &Rc<Self>) {
        let asks = self.core.borrow_mut().flush();
        self.send(asks);
        let Some(target) = self.core.borrow().target().cloned() else {
            return;
        };
        let notebook = format!("bot:{}", target.session);
        crate::dialogs::launch_record(
            self.root.upcast_ref(),
            client_core::record_launch::Open::Notebook {
                host: &target.host,
                notebook: &notebook,
            },
        );
    }

    /// The save timer set for when the next is due.
    fn arm(self: &Rc<Self>) {
        if let Some(id) = self.timer.borrow_mut().take() {
            id.remove();
        }
        let Some(due) = self.core.borrow().due() else {
            return;
        };
        let wait = due.saturating_duration_since(Instant::now()) + Duration::from_millis(5);
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(wait, move || {
            if let Some(pane) = weak.upgrade() {
                pane.timer.borrow_mut().take();
                let asks = pane.core.borrow_mut().tick(Instant::now());
                pane.send(asks);
                pane.draw(false);
                pane.arm();
            }
        });
        *self.timer.borrow_mut() = Some(id);
    }

    fn send(self: &Rc<Self>, asks: Vec<Ask>) {
        let Some(network) = self.network.borrow().clone() else {
            return;
        };
        for ask in asks {
            let weak = Rc::downgrade(self);
            let token = ask.token;
            let request = ask.request;
            let client = network.client(&ask.host);
            glib::spawn_future_local(async move {
                let reply = match client {
                    Some(client) => tokio::spawn(async move { request.send(&client).await })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string())),
                    None => Err("the server isn't there".into()),
                };
                if let Some(pane) = weak.upgrade() {
                    let asks = pane.core.borrow_mut().took(token, reply, Instant::now());
                    pane.send(asks);
                    pane.draw(true);
                    pane.arm();
                }
            });
        }
    }

    /// Everything drawn again from the core: the page (afresh if it changed other than by typing), the bar, the
    /// breadcrumb, the list, the offline line and the status page; toasts said.
    fn draw(self: &Rc<Self>, scroll: bool) {
        // (the core let go of before the editor's drawn: it asks the core which pages have something in them)
        let (toasts, reload, tracked, current, bar) = {
            let mut core = self.core.borrow_mut();
            let reload = core.take_reload();
            (
                core.take_toasts(),
                reload,
                reload.then(|| core.tracked().clone()),
                core.current(),
                core.bar(),
            )
        };
        for toast in toasts {
            self.root.add_toast(adw::Toast::new(&toast));
        }
        if let Some(tracked) = &tracked {
            self.editor.load(tracked, current);
        }
        self.editor.select(current, scroll && reload);
        let core = self.core.borrow();
        if let Some(review) = self.review.borrow().as_ref() {
            review.update(bar);
        }
        self.editor.set_editable(core.editable && core.sensitive);
        self.editor.root.set_sensitive(core.sensitive);
        match &core.offline {
            Some((line, tip)) => {
                self.offline.set_label(line);
                self.offline.set_tooltip_text(tip.as_deref());
                self.offline.set_visible(true);
            }
            None => self.offline.set_visible(false),
        }
        match &core.status {
            Some(status) => {
                self.empty.set_title(&status.title);
                self.empty
                    .set_description((!status.text.is_empty()).then_some(status.text.as_str()));
                self.empty.set_visible(true);
                self.editor.root.set_visible(false);
            }
            None => {
                self.empty.set_visible(false);
                self.editor.root.set_visible(core.target().is_some());
            }
        }
        self.bar
            .set_visible(core.listed() && core.target().is_some());
        drop(core);
        self.draw_crumbs();
        self.draw_tree();
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(pane) = weak.upgrade() {
                pane.act_scene();
            }
        });
    }

    /// docs / a page / … / the page shown: each a menu of the pages under it (the page shown's, if it has any).
    fn draw_crumbs(self: &Rc<Self>) {
        while let Some(child) = self.crumbs.first_child() {
            self.crumbs.remove(&child);
        }
        let core = self.core.borrow();
        let crumbs = core.crumbs();
        let last = crumbs.len() - 1;
        for (i, (here, label, menu)) in crumbs.into_iter().enumerate() {
            if i > 0 {
                self.crumbs.append(
                    &gtk::Label::builder()
                        .label("/")
                        .css_classes(["dim-label"])
                        .build(),
                );
            }
            let text = gtk::Label::new(Some(&label));
            if i == last {
                text.add_css_class("heading");
            }
            if !menu {
                text.set_margin_start(6);
                text.set_margin_end(6);
                self.crumbs.append(&text);
                continue;
            }
            let pop = self.level_menu(&core, &here);
            let button = gtk::MenuButton::builder()
                .child(&text)
                .css_classes(["flat"])
                .popover(&pop)
                .build();
            self.crumbs.append(&button);
        }
    }

    /// The pages under one (the top's, ""), as a menu: one picked, shown.
    fn level_menu(self: &Rc<Self>, core: &DocsView, page: &str) -> gtk::Popover {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let pop = gtk::Popover::builder()
            .child(&column)
            .css_classes(["menu"])
            .build();
        for name in core.under(page) {
            let label = gtk::Label::builder()
                .label(short_page(name))
                .xalign(0.)
                .build();
            if !core.has_file(name) {
                label.add_css_class("dim-label");
            }
            let button = gtk::Button::builder()
                .child(&label)
                .css_classes(["flat"])
                .build();
            let (weak, name, p) = (Rc::downgrade(self), name.clone(), pop.clone());
            button.connect_clicked(move |_| {
                p.popdown();
                if let Some(pane) = weak.upgrade() {
                    pane.pick(&name);
                }
            });
            column.append(&button);
        }
        pop
    }

    /// The pages as Record lists them (recordreader.PagesList): each sub-page on a line off its parent's, indented;
    /// one with nothing written in it yet grey and italic; one with changes tinted; the one shown picked.
    fn draw_tree(self: &Rc<Self>) {
        let core = self.core.borrow();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            core.pages().hash(&mut h);
            core.shown_page().hash(&mut h);
            for p in core.pages() {
                core.mark(p).hash(&mut h);
                core.has_file(p).hash(&mut h);
            }
            h.finish()
        };
        if *self.drawn_tree.borrow() == Some(key) {
            return;
        }
        *self.drawn_tree.borrow_mut() = Some(key);
        crate::side_panel::widgets::clear(&self.tree);
        let mut rows = Vec::new();
        for name in core.pages() {
            let depth = name.matches(':').count();
            let line = gtk::Box::builder()
                .spacing(px("rows.gap"))
                .margin_start(px("rows.start") + depth as i32 * px("rows.indent"))
                .margin_end(px("rows.end"))
                .build();
            let label = gtk::Label::builder()
                .label(short_page(name))
                .xalign(0.)
                .hexpand(true)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            if !core.has_file(name) {
                label.add_css_class("dim-label");
                // (grey, as the Python draws it: its page-placeholder italic isn't in Baude's CSS)
                label.add_css_class("page-placeholder");
            }
            line.append(&label);
            let row = gtk::ListBoxRow::builder().child(&line).build();
            if depth > 0 {
                row.set_tooltip_text(Some(name));
            }
            if let Some(kind) = core.mark(name)
                && matches!(kind, "added" | "edited" | "moved" | "removed")
            {
                label.set_attributes(Some(&mark_attrs(kind)));
                row.set_tooltip_text(Some(&say(
                    match kind {
                        "added" => "bot_memory.doc_added",
                        "edited" => "bot_memory.doc_edited",
                        "moved" => "bot_memory.doc_moved",
                        _ => "bot_memory.doc_removed",
                    },
                    &[],
                )));
            }
            self.tree.append(&row);
            if name == core.shown_page() {
                self.tree.select_row(Some(&row));
            }
            rows.push((row, label, depth, name.clone()));
        }
        *self.rows.borrow_mut() = rows;
        let area = self.tree_lines.clone();
        glib::idle_add_local_once(move || area.queue_draw());
        let _ = (&self.tree_scroll, &self.tree_btn, graphene::Point::zero());
    }
}
