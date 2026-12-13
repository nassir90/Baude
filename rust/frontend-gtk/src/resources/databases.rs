//! ☰ → Databases (schemaview.SchemaView): the running databases of the host picked in the window's host dropdown,
//! read-only, a schema's tables drawn as a diagram like Supabase's (a card per table, a curve per foreign key, a
//! minimap), a table's first rows in a pane under it. The bar: the title, the host, the server, database and schema
//! pickers, Find (tables and columns by name: Enter the next, Shift+Enter the one before), Rows, zoom out, in and fit,
//! close. Drag a card to move it, the background to pan; scroll pans, Ctrl+scroll or a pinch zooms (about the
//! pointer); click a card to select it (its links and the tables they join light up), double-click for its rows.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    rc::{Rc, Weak},
    time::Instant,
};

use gtk::{gdk, glib, pango, prelude::*};
use gtk4 as gtk;

use client_core::{
    copy::say,
    db_view::{self, Rect, View},
    wire::types::{DatabasesReply, DbServer, DbTable},
};

use crate::{app::Shell, settings::tokio_call};

/// A card: its table, where it is, its text laid out.
struct Card {
    table: DbTable,
    rect: Rect,
    head: pango::Layout,
    sub: pango::Layout,
    rows: Vec<(pango::Layout, pango::Layout)>,
}

#[derive(Default)]
struct State {
    host: Option<String>,
    servers: Vec<DbServer>,
    dbs: BTreeMap<String, Vec<String>>,
    server: Option<usize>,
    database: Option<String>,
    tables: Vec<DbTable>,
    links_all: Vec<client_core::wire::types::DbLink>,
    namespace: String,
    cards: Vec<Card>,
    links: Vec<(usize, String, usize, String)>,
    selected: Option<usize>,
    view: View,
    query: String,
    matches: Vec<(usize, Option<usize>)>,
    match_at: Option<usize>,
    mark_column: Option<String>,
    summary: String,
    generation: u64,
    rows_generation: u64,
    drag: Option<Drag>,
    wheel: Option<((f64, f64), (f64, f64), Instant)>,
    pinch_from: Option<(f64, (f64, f64))>,
    pointer: (f64, f64),
    // (sizes in pixels, at the text's size)
    head_h: f64,
    row_h: f64,
}

#[derive(Clone, Copy)]
enum Drag {
    Mini,
    Card(usize, f64, f64),
    Pan(f64, f64),
}

pub struct DatabasesView {
    pub root: gtk::Box,
    shell: Weak<Shell>,
    host_label: gtk::Label,
    server_dd: gtk::DropDown,
    db_dd: gtk::DropDown,
    ns_dd: gtk::DropDown,
    find: gtk::SearchEntry,
    rows_btn: gtk::Button,
    canvas: gtk::DrawingArea,
    status: gtk::Label,
    missing: gtk::Box,
    split: gtk::Paned,
    rows_box: gtk::Box,
    rows_title: gtk::Label,
    rows_scroll: gtk::ScrolledWindow,
    state: RefCell<State>,
    syncing: Cell<bool>,
}

thread_local! {
    static VIEW: RefCell<Option<Rc<DatabasesView>>> = const { RefCell::new(None) };
}

/// ☰ → Databases (and its host caret) opens the view on this window.
pub fn register(shell: &Rc<Shell>) {
    let view = DatabasesView::new(shell);
    shell.host.add_overlay(&view.root);
    VIEW.with(|v| *v.borrow_mut() = Some(Rc::clone(&view)));
    let weak = Rc::downgrade(&view);
    crate::main_menu::register_view(
        client_core::main_menu::Action::Databases,
        Rc::new(move |_, host| {
            if let Some(view) = weak.upgrade() {
                view.open(host);
            }
        }),
    );
}

/// The scenes': opened on this machine's host; arg "select" (the first card selected), "rows" (its rows), "find:TEXT".
pub fn scene(arg: Option<&str>) {
    let Some(view) = VIEW.with(|v| v.borrow().clone()) else { return };
    view.open(None);
    let arg = arg.unwrap_or_default().to_owned();
    let tries = Cell::new(0);
    let weak = Rc::downgrade(&view);
    glib::timeout_add_local(std::time::Duration::from_millis(400), move || {
        let Some(view) = weak.upgrade() else { return glib::ControlFlow::Break };
        tries.set(tries.get() + 1);
        if tries.get() > 60 {
            return glib::ControlFlow::Break;
        }
        if view.state.borrow().cards.is_empty() {
            return glib::ControlFlow::Continue;
        }
        match arg.as_str() {
            "select" => view.select(Some(0)),
            "rows" => {
                view.select(Some(0));
                view.load_rows(0);
            }
            q if q.starts_with("find:") => view.find.set_text(&q[5..]),
            _ => {}
        }
        glib::ControlFlow::Break
    });
}

fn dropdown(tip: &str, chars: i32) -> gtk::DropDown {
    let dd = gtk::DropDown::from_strings(&[]);
    dd.set_tooltip_text(Some(tip));
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
        item.set_child(Some(&gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).max_width_chars(chars).build()));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().expect("a list item");
        if let (Some(label), Some(s)) = (item.child().and_downcast::<gtk::Label>(), item.item().and_downcast::<gtk::StringObject>()) {
            label.set_label(&s.string());
        }
    });
    dd.set_factory(Some(&factory));
    dd
}

fn set_strings(dd: &gtk::DropDown, items: &[String], picked: Option<usize>) {
    let list: Vec<&str> = items.iter().map(String::as_str).collect();
    dd.set_model(Some(&gtk::StringList::new(&list)));
    dd.set_selected(picked.map_or(gtk::INVALID_LIST_POSITION, |i| i as u32));
}

impl DatabasesView {
    fn new(shell: &Rc<Shell>) -> Rc<Self> {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).focusable(true).build();
        root.add_css_class("baude-frame");
        root.add_css_class("over-scene");
        let bar = gtk::Box::builder().spacing(6).margin_start(12).margin_end(10).margin_top(6).margin_bottom(6).build();
        if cfg!(target_os = "macos") {
            bar.append(&gtk::Box::builder().width_request(80).build());
        }
        let heading = gtk::Label::new(Some(&say("window.database_schemas", &[])));
        heading.add_css_class("heading");
        bar.append(&heading);
        let host_label = gtk::Label::builder().css_classes(["dim-label"]).build();
        bar.append(&host_label);
        let server_dd = dropdown(&say("databases.server_tip", &[]), 34);
        let db_dd = dropdown(&say("databases.database", &[]), 26);
        let ns_dd = dropdown(&say("databases.schema_tip", &[]), 18);
        for dd in [&server_dd, &db_dd, &ns_dd] {
            bar.append(dd);
        }
        let find = gtk::SearchEntry::builder().placeholder_text(say("common.search", &[])).width_chars(22).build();
        bar.append(&find);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        let rows_btn = gtk::Button::builder().label(say("databases.rows_button", &[])).tooltip_text(say("databases.rows_tip", &[])).sensitive(false).build();
        bar.append(&rows_btn);
        let zooms: Vec<gtk::Button> = [
            ("zoom-out-symbolic", "databases.zoom_out_tip"),
            ("zoom-in-symbolic", "databases.zoom_in_tip"),
            ("zoom-fit-best-symbolic", "databases.fit_tip"),
        ]
        .iter()
        .map(|(icon, tip)| gtk::Button::builder().icon_name(*icon).tooltip_text(say(tip, &[])).css_classes(["flat"]).build())
        .collect();
        for b in &zooms {
            bar.append(b);
        }
        let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("images.close", &[])).css_classes(["circular"]).build();
        bar.append(&close);
        root.append(&gtk::WindowHandle::builder().child(&bar).build());

        let canvas = gtk::DrawingArea::builder().hexpand(true).vexpand(true).focusable(true).css_classes(["schema-canvas"]).build();
        canvas.set_overflow(gtk::Overflow::Hidden);
        let stage = gtk::Overlay::builder().vexpand(true).child(&canvas).build();
        let status = gtk::Label::builder()
            .xalign(0.)
            .halign(gtk::Align::Start)
            .valign(gtk::Align::End)
            .margin_start(12)
            .margin_bottom(10)
            .css_classes(["schema-status"])
            .build();
        stage.add_overlay(&status);
        let missing = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).valign(gtk::Align::Center).css_classes(["view"]).build();
        stage.add_overlay(&missing);
        let rows_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).visible(false).css_classes(["schema-rows"]).build();
        let rows_head = gtk::Box::builder().spacing(6).margin_start(12).margin_end(8).margin_top(6).margin_bottom(6).build();
        let rows_title = gtk::Label::builder().xalign(0.).hexpand(true).css_classes(["heading"]).build();
        rows_head.append(&rows_title);
        let hide = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("databases.hide_rows", &[])).css_classes(["flat"]).build();
        rows_head.append(&hide);
        rows_box.append(&rows_head);
        let rows_scroll = gtk::ScrolledWindow::builder().vexpand(true).build();
        rows_box.append(&rows_scroll);
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Vertical)
            .start_child(&stage)
            .end_child(&rows_box)
            .resize_start_child(true)
            .shrink_end_child(false)
            .vexpand(true)
            .build();
        crate::side_panel::slide::paned_grip(&split);
        let inside = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).build();
        inside.append(&split);
        crate::widgets::inside(&inside);
        root.append(&inside);

        let view = Rc::new(Self {
            root,
            shell: Rc::downgrade(shell),
            host_label,
            server_dd,
            db_dd,
            ns_dd,
            find,
            rows_btn,
            canvas,
            status,
            missing,
            split,
            rows_box,
            rows_title,
            rows_scroll,
            state: RefCell::new(State { namespace: "public".into(), ..State::default() }),
            syncing: Cell::new(false),
        });
        view.wire(&zooms, &close, &hide);
        view
    }

    fn wire(self: &Rc<Self>, zooms: &[gtk::Button], close: &gtk::Button, hide: &gtk::Button) {
        let weak = Rc::downgrade(self);
        self.canvas.set_draw_func(move |area, cr, w, h| {
            if let Some(view) = weak.upgrade() {
                view.draw(area, cr, f64::from(w), f64::from(h));
            }
        });
        for (i, b) in zooms.iter().enumerate() {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(view) = weak.upgrade() {
                    view.zoom([-1, 1, 0][i]);
                }
            });
        }
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                view.close();
            }
        });
        let rows = self.rows_box.clone();
        hide.connect_clicked(move |_| rows.set_visible(false));
        let weak = Rc::downgrade(self);
        self.rows_btn.connect_clicked(move |_| {
            if let Some(view) = weak.upgrade() {
                let picked = view.state.borrow().selected;
                if let Some(i) = picked {
                    view.load_rows(i);
                }
            }
        });
        for dd in [&self.server_dd, &self.db_dd, &self.ns_dd] {
            let weak = Rc::downgrade(self);
            dd.connect_selected_notify(move |dd| {
                let Some(view) = weak.upgrade() else { return };
                if view.syncing.get() {
                    return;
                }
                let dd = dd.clone();
                glib::idle_add_local_once(move || view.picked(&dd));
            });
        }
        let weak = Rc::downgrade(self);
        self.find.connect_search_changed(move |e| {
            if let Some(view) = weak.upgrade() {
                view.find_changed(&e.text());
            }
        });
        let weak = Rc::downgrade(self);
        self.find.connect_activate(move |_| {
            if let Some(view) = weak.upgrade() {
                view.next_match(1);
            }
        });
        let weak = Rc::downgrade(self);
        self.find.connect_stop_search(move |e| {
            if !e.text().is_empty() {
                e.set_text("");
            } else if let Some(view) = weak.upgrade() {
                view.close();
            }
        });
        let back = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        back.connect_key_pressed(move |_, key, _, state| {
            if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && state.contains(gdk::ModifierType::SHIFT_MASK) {
                if let Some(view) = weak.upgrade() {
                    view.next_match(-1);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.find.add_controller(back);
        // the view's keys: Esc closes, Ctrl+F finds, Ctrl +/−/0 zoom
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(view) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
            match key {
                gdk::Key::Escape => view.close(),
                gdk::Key::f if ctrl => {
                    view.find.grab_focus();
                    view.find.select_region(0, -1);
                }
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add if ctrl => view.zoom(1),
                gdk::Key::minus | gdk::Key::KP_Subtract if ctrl => view.zoom(-1),
                gdk::Key::_0 | gdk::Key::KP_0 if ctrl => view.zoom(0),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(keys);
        self.wire_canvas();
    }

    fn wire_canvas(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, y| {
            let Some(view) = weak.upgrade() else { return };
            view.canvas.grab_focus();
            if view.in_mini(x, y) {
                view.state.borrow_mut().drag = Some(Drag::Mini);
                view.mini_centre(x, y);
                return;
            }
            let hit = view.card_at(x, y);
            let mut s = view.state.borrow_mut();
            s.drag = Some(match hit {
                Some(i) => Drag::Card(i, s.cards[i].rect.x, s.cards[i].rect.y),
                None => Drag::Pan(s.view.ox, s.view.oy),
            });
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(view) = weak.upgrade() else { return };
            let d = view.state.borrow().drag;
            match d {
                Some(Drag::Mini) => {
                    if let Some((x, y)) = g.start_point() {
                        view.mini_centre(x + dx, y + dy);
                    }
                }
                Some(Drag::Card(i, x, y)) => {
                    let mut s = view.state.borrow_mut();
                    let k = s.view.scale;
                    if let Some(card) = s.cards.get_mut(i) {
                        card.rect.x = x + dx / k;
                        card.rect.y = y + dy / k;
                    }
                    drop(s);
                    view.canvas.queue_draw();
                }
                Some(Drag::Pan(ox, oy)) => {
                    let (w, h) = view.size();
                    let mut s = view.state.borrow_mut();
                    s.view.ox = ox;
                    s.view.oy = oy;
                    let rects = rects(&s.cards);
                    s.view.pan_by(&rects, w, h, dx, dy);
                    s.wheel = None;
                    drop(s);
                    view.canvas.queue_draw();
                }
                None => {}
            }
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(view) = weak.upgrade() {
                view.state.borrow_mut().drag = None;
            }
        });
        self.canvas.add_controller(drag);
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, n, x, y| {
            let Some(view) = weak.upgrade() else { return };
            if view.in_mini(x, y) {
                return;
            }
            let hit = view.card_at(x, y);
            if n == 2 {
                if let Some(i) = hit {
                    view.load_rows(i);
                }
            } else if n == 1 {
                view.select(hit);
            }
        });
        self.canvas.add_controller(click);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |ctl, mut dx, mut dy| {
            let Some(view) = weak.upgrade() else { return glib::Propagation::Proceed };
            let state = ctl.current_event_state();
            let pixels = ctl.unit() == gdk::ScrollUnit::Surface;
            if state.contains(gdk::ModifierType::CONTROL_MASK) {
                if dy != 0. {
                    view.wheel_zoom(dy, pixels);
                }
                return glib::Propagation::Stop;
            }
            if state.contains(gdk::ModifierType::SHIFT_MASK) && dx == 0. {
                dx = dy;
                dy = 0.;
            }
            let step = if pixels { 1. } else { db_view::WHEEL_PAN };
            let (w, h) = view.size();
            let mut s = view.state.borrow_mut();
            let rects = rects(&s.cards);
            s.view.pan_by(&rects, w, h, -dx * step, -dy * step);
            s.wheel = None;
            drop(s);
            view.canvas.queue_draw();
            glib::Propagation::Stop
        });
        self.canvas.add_controller(scroll);
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(self);
        motion.connect_motion(move |_, x, y| {
            if let Some(view) = weak.upgrade() {
                view.state.borrow_mut().pointer = (x, y);
            }
        });
        self.canvas.add_controller(motion);
        let pinch = gtk::GestureZoom::new();
        let weak = Rc::downgrade(self);
        pinch.connect_begin(move |g, _| {
            let Some(view) = weak.upgrade() else { return };
            if let Some((x, y)) = g.bounding_box_center() {
                let mut s = view.state.borrow_mut();
                s.drag = None;
                let at = s.view.to_canvas(x, y);
                s.pinch_from = Some((s.view.scale, at));
            }
        });
        let weak = Rc::downgrade(self);
        pinch.connect_scale_changed(move |g, ratio| {
            let Some(view) = weak.upgrade() else { return };
            let (w, h) = view.size();
            let Some((x, y)) = g.bounding_box_center() else { return };
            let mut s = view.state.borrow_mut();
            let Some((from, at)) = s.pinch_from else { return };
            let rects = rects(&s.cards);
            s.view.zoom_to(&rects, w, h, from * ratio, x, y, Some(at));
            drop(s);
            view.canvas.queue_draw();
        });
        self.canvas.add_controller(pinch);
        // (a smaller view, the rows opened under it: still over the diagram)
        let weak = Rc::downgrade(self);
        self.canvas.connect_resize(move |_, w, h| {
            if let Some(view) = weak.upgrade() {
                let mut s = view.state.borrow_mut();
                let rects = rects(&s.cards);
                s.view.constrain(&rects, f64::from(w), f64::from(h));
            }
        });
    }

    fn client(&self) -> Option<client_core::connection::Client> {
        let shell = self.shell.upgrade()?;
        let key = self.state.borrow().host.clone()?;
        shell.network.client(&key)
    }

    fn size(&self) -> (f64, f64) {
        let (w, h) = (self.canvas.width(), self.canvas.height());
        (if w > 0 { f64::from(w) } else { 800. }, if h > 0 { f64::from(h) } else { 600. })
    }

    fn say(&self, text: &str) {
        self.status.set_label(text);
    }

    /// Shown, on host (else the one picked in the window's host dropdown), its servers looked for again.
    pub fn open(self: &Rc<Self>, host: Option<String>) {
        let Some(shell) = self.shell.upgrade() else { return };
        let Some(key) = host.or_else(|| shell.sidebar.new_host()).or_else(|| shell.here()) else { return };
        if self.state.borrow().host.as_deref() != Some(key.as_str()) {
            self.host_label.set_label(&super::docker::host_name(&shell, &key));
            // (the reads' numbers carried on: a late answer from the last host's never taken for this one's)
            let (generation, rows_generation) = {
                let s = self.state.borrow();
                (s.generation + 1, s.rows_generation + 1)
            };
            *self.state.borrow_mut() = State { host: Some(key), namespace: "public".into(), generation, rows_generation, ..State::default() };
            self.canvas.set_opacity(1.);
            self.rows_box.set_visible(false);
            self.canvas.queue_draw();
        }
        self.root.set_visible(true);
        self.root.grab_focus();
        self.discover();
    }

    pub fn close(&self) {
        self.root.set_visible(false);
        if let Some(shell) = self.shell.upgrade() {
            shell.chat().input.grab_focus();
        }
    }

    /// The host's database servers and their databases; the first server's first database read.
    fn discover(self: &Rc<Self>) {
        self.missing.set_visible(false);
        self.say(&say("databases.looking_for_servers", &[]));
        let (client, host) = (self.client(), self.state.borrow().host.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DatabasesReply>(client, db_view::servers()).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().host != host {
                return;
            }
            let r = match reply {
                Ok(r) => r,
                Err(e) => return view.say(&e),
            };
            if let Some(dep) = &r.missing {
                while let Some(c) = view.missing.first_child() {
                    view.missing.remove(&c);
                }
                view.missing.append(&crate::settings::telemetry::missing(dep, "window.database_schemas"));
                view.missing.set_visible(true);
                return view.say("");
            }
            if let Some(e) = r.error.filter(|e| !e.is_empty()) {
                return view.say(&e);
            }
            let servers = r.servers.unwrap_or_default();
            if servers.is_empty() {
                return view.say(&say("databases.no_postgres", &[]));
            }
            let labels: Vec<String> = servers.iter().map(db_view::server_label).collect();
            {
                let mut s = view.state.borrow_mut();
                s.servers = servers;
                s.dbs = r.databases.unwrap_or_default();
            }
            view.syncing.set(true);
            set_strings(&view.server_dd, &labels, None);
            view.syncing.set(false);
            // (the server shown, if it's still there; else the first)
            let keep = view.state.borrow().server.filter(|&i| i < labels.len()).unwrap_or(0);
            view.pick_server(keep);
        });
    }

    fn pick_server(self: &Rc<Self>, i: usize) {
        let (names, container) = {
            let s = self.state.borrow();
            let Some(server) = s.servers.get(i) else { return };
            (s.dbs.get(&server.container).cloned().unwrap_or_default(), server.container.clone())
        };
        let _ = container;
        self.syncing.set(true);
        self.server_dd.set_selected(i as u32);
        self.syncing.set(false);
        self.state.borrow_mut().server = Some(i);
        let db = self.state.borrow().database.clone().filter(|d| names.contains(d)).or_else(|| db_view::first_database(&names));
        self.syncing.set(true);
        set_strings(&self.db_dd, &names, db.as_ref().and_then(|d| names.iter().position(|n| n == d)));
        self.syncing.set(false);
        if let Some(db) = db {
            self.load(&db);
        }
    }

    /// A database's schema read; its first schema (or the one shown) drawn.
    fn load(self: &Rc<Self>, database: &str) {
        let (client, container, seq) = {
            let mut s = self.state.borrow_mut();
            let Some(container) = s.server.and_then(|i| s.servers.get(i)).map(|sv| sv.container.clone()) else { return };
            s.database = Some(database.to_owned());
            s.generation += 1;
            s.rows_generation += 1;
            (None::<()>, container, s.generation)
        };
        let _ = client;
        self.canvas.set_opacity(0.4);
        self.rows_box.set_visible(false);
        self.say(&say("databases.reading", &[("database", database.into())]));
        let client = self.client();
        let (weak, database) = (Rc::downgrade(self), database.to_owned());
        let started = Instant::now();
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DatabasesReply>(client, db_view::schema(&container, &database)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().generation != seq {
                return;
            }
            view.canvas.set_opacity(1.);
            let r = match reply {
                Ok(r) => r,
                Err(e) => return view.say(&format!("{database}: {e}")),
            };
            if let Some(e) = r.error.filter(|e| !e.is_empty()) {
                return view.say(&format!("{database}: {e}"));
            }
            let took = r.took.as_ref().and_then(serde_json::Number::as_f64).unwrap_or_else(|| started.elapsed().as_secs_f64());
            let tables = r.tables.unwrap_or_default();
            let spaces = db_view::schemas(&tables);
            let ns = {
                let mut s = view.state.borrow_mut();
                s.tables = tables;
                s.links_all = r.links.unwrap_or_default();
                if spaces.contains(&s.namespace) { s.namespace.clone() } else { spaces[0].clone() }
            };
            view.syncing.set(true);
            set_strings(&view.ns_dd, &spaces, spaces.iter().position(|n| *n == ns));
            view.syncing.set(false);
            view.show_namespace(&ns, took);
        });
    }

    /// One schema's tables laid out (their cards measured), and fitted.
    fn show_namespace(self: &Rc<Self>, ns: &str, took: f64) {
        let scale = crate::widgets::px("schema.head-h") as f64;
        let (head_h, row_h, pad, max_w) = (scale, crate::widgets::px("schema.row-h") as f64, crate::widgets::px("schema.pad") as f64, crate::widgets::px("schema.max-w") as f64);
        let (tables, links) = {
            let s = self.state.borrow();
            db_view::in_schema(&s.tables, &s.links_all, ns)
        };
        let mut cards: Vec<Card> = tables
            .into_iter()
            .map(|t| {
                let head = self.canvas.create_pango_layout(None);
                head.set_markup(&format!("<b>{}</b>", glib::markup_escape_text(&t.name)));
                let sub = self.canvas.create_pango_layout(Some(&db_view::card_sub(&t)));
                let rows: Vec<(pango::Layout, pango::Layout)> = t
                    .columns
                    .iter()
                    .flatten()
                    .map(|c| {
                        let ty = format!("{}{}", c.r#type.clone().unwrap_or_default(), if c.null == Some(false) { "" } else { "?" });
                        (self.canvas.create_pango_layout(Some(&c.name)), self.canvas.create_pango_layout(Some(&ty)))
                    })
                    .collect();
                let px = |l: &pango::Layout| f64::from(l.pixel_size().0);
                let widest = rows.iter().map(|(n, ty)| px(n) + px(ty) + 64.).fold(px(&head) + px(&sub) + 24., f64::max);
                let h = head_h + row_h * rows.len().max(1) as f64 + 6.;
                Card { table: t, rect: Rect { x: 0., y: 0., w: max_w.min(widest + 2. * pad), h }, head, sub, rows }
            })
            .collect();
        let sizes: Vec<(f64, f64)> = cards.iter().map(|c| (c.rect.w, c.rect.h)).collect();
        let pairs: Vec<(usize, usize)> = links.iter().map(|(a, _, b, _)| (*a, *b)).collect();
        for (card, (x, y)) in cards.iter_mut().zip(db_view::layout(&sizes, &pairs, 56.)) {
            card.rect.x = x;
            card.rect.y = y;
        }
        let summary = {
            let s = self.state.borrow();
            db_view::summary(s.database.as_deref().unwrap_or_default(), ns, cards.len(), links.len(), took)
        };
        {
            let mut s = self.state.borrow_mut();
            s.namespace = ns.to_owned();
            s.cards = cards;
            s.links = links;
            s.selected = None;
            s.drag = None;
            s.head_h = head_h;
            s.row_h = row_h;
            s.summary = summary.clone();
        }
        self.rows_btn.set_sensitive(false);
        self.say(&summary);
        let q = self.find.text().to_string();
        self.find_changed(&q);
        // (fitted once it's laid out)
        // (fitted once it's laid out; with something being found, its first match is shown instead)
        if q.trim().is_empty() {
            let weak = Rc::downgrade(self);
            glib::idle_add_local_once(move || {
                if let Some(view) = weak.upgrade() {
                    view.zoom(0);
                }
            });
        }
    }

    fn picked(self: &Rc<Self>, dd: &gtk::DropDown) {
        let i = dd.selected() as usize;
        if dd == &self.server_dd {
            self.pick_server(i);
        } else if dd == &self.db_dd {
            let name = dd.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string());
            if let Some(name) = name {
                self.load(&name);
            }
        } else if dd == &self.ns_dd {
            let name = dd.selected_item().and_downcast::<gtk::StringObject>().map(|s| s.string().to_string());
            if let Some(name) = name {
                self.show_namespace(&name, 0.);
            }
        }
    }

    fn zoom(self: &Rc<Self>, steps: i32) {
        let (w, h) = self.size();
        let mut s = self.state.borrow_mut();
        let rects = rects(&s.cards);
        s.wheel = None;
        if steps == 0 {
            s.view.fit(&rects, w, h);
        } else {
            let k = s.view.scale * db_view::ZOOM_STEP.powi(steps);
            s.view.zoom_to(&rects, w, h, k, w / 2., h / 2., None);
        }
        drop(s);
        self.canvas.queue_draw();
    }

    /// Ctrl+scroll, as d3-zoom's wheel: about the pointer, the canvas point under it at a gesture's start kept there.
    fn wheel_zoom(&self, dy: f64, pixels: bool) {
        let (w, h) = self.size();
        let mut s = self.state.borrow_mut();
        let p = s.pointer;
        let now = Instant::now();
        let at = match s.wheel {
            Some((wp, at, t)) if wp == p && now.duration_since(t).as_secs_f64() < 0.15 => at,
            _ => s.view.to_canvas(p.0, p.1),
        };
        s.wheel = Some((p, at, now));
        let k = s.view.scale * 2f64.powf(-dy * if pixels { db_view::PIXEL_ZOOM } else { db_view::WHEEL_ZOOM });
        let rects = rects(&s.cards);
        s.view.zoom_to(&rects, w, h, k, p.0, p.1, Some(at));
        drop(s);
        self.canvas.queue_draw();
    }

    fn card_at(&self, x: f64, y: f64) -> Option<usize> {
        let s = self.state.borrow();
        let (cx, cy) = s.view.to_canvas(x, y);
        s.cards.iter().rposition(|c| c.rect.x <= cx && cx <= c.rect.x + c.rect.w && c.rect.y <= cy && cy <= c.rect.y + c.rect.h)
    }

    fn mini(&self) -> Option<(f64, f64, f64, f64, f64, f64, f64)> {
        let (w, h) = (f64::from(self.canvas.width()), f64::from(self.canvas.height()));
        let s = self.state.borrow();
        db_view::minimap(
            &rects(&s.cards),
            w,
            h,
            crate::widgets::px("schema.mini-w") as f64,
            crate::widgets::px("schema.mini-h") as f64,
            crate::widgets::px("schema.mini-pad") as f64,
        )
    }

    fn in_mini(&self, x: f64, y: f64) -> bool {
        self.mini().is_some_and(|(mx, my, mw, mh, ..)| mx - 4. <= x && x <= mx + mw + 4. && my - 4. <= y && y <= my + mh + 4.)
    }

    fn mini_centre(&self, x: f64, y: f64) {
        let Some((mx, my, mw, mh, k, bx, by)) = self.mini() else { return };
        let (w, h) = self.size();
        let mut s = self.state.borrow_mut();
        let cx = bx + (x.clamp(mx, mx + mw) - mx) / k;
        let cy = by + (y.clamp(my, my + mh) - my) / k;
        s.view.ox = w / 2. - cx * s.view.scale;
        s.view.oy = h / 2. - cy * s.view.scale;
        let rects = rects(&s.cards);
        s.view.constrain(&rects, w, h);
        drop(s);
        self.canvas.queue_draw();
    }

    fn select(&self, i: Option<usize>) {
        self.state.borrow_mut().selected = i;
        self.rows_btn.set_sensitive(i.is_some());
        self.canvas.queue_draw();
    }

    /// A card selected and centred (zoomed in enough to read).
    fn focus(&self, i: usize) {
        self.select(Some(i));
        let (w, h) = self.size();
        let mut s = self.state.borrow_mut();
        let rects = rects(&s.cards);
        let (card, head) = (rects[i], s.head_h);
        s.wheel = None;
        s.view.focus(&rects, w, h, card, head);
        drop(s);
        self.canvas.queue_draw();
    }

    /// Find's text: every match highlighted, the first shown (a table named just so before any).
    fn find_changed(&self, text: &str) {
        let q = text.trim().to_lowercase();
        let matches = {
            let mut s = self.state.borrow_mut();
            let tables: Vec<DbTable> = s.cards.iter().map(|c| c.table.clone()).collect();
            s.matches = db_view::matches(&tables, &q);
            s.query = q.clone();
            s.match_at = None;
            s.mark_column = None;
            s.matches.clone()
        };
        self.canvas.queue_draw();
        if q.is_empty() {
            let summary = self.state.borrow().summary.clone();
            return self.say(&summary);
        }
        if matches.is_empty() {
            return self.say(&say("glossary.count", &[("matched", 0i64.into()), ("total", 0i64.into())]));
        }
        let exact = {
            let s = self.state.borrow();
            matches.iter().position(|(i, row)| row.is_none() && s.cards[*i].table.name.to_lowercase() == q).unwrap_or(0)
        };
        self.state.borrow_mut().match_at = exact.checked_sub(1).or(Some(matches.len() - 1));
        self.next_match(1);
    }

    /// The next match (1) or the one before (−1), round the end: its table centred, a column's row marked.
    fn next_match(&self, step: i64) {
        let (i, column, at, total) = {
            let mut s = self.state.borrow_mut();
            if s.matches.is_empty() {
                return;
            }
            let n = s.matches.len() as i64;
            let at = ((s.match_at.map_or(-1, |a| a as i64) + step).rem_euclid(n)) as usize;
            s.match_at = Some(at);
            let (i, row) = s.matches[at];
            let column = row.and_then(|r| s.cards[i].table.columns.as_ref()?.get(r).map(|c| c.name.clone()));
            s.mark_column = column.clone();
            (i, column, at, n)
        };
        let _ = column;
        self.focus(i);
        self.say(&say("glossary.count", &[("matched", (at as i64 + 1).into()), ("total", total.into())]));
    }

    /// A table's first rows, in the pane under the diagram.
    fn load_rows(self: &Rc<Self>, i: usize) {
        let client = self.client();
        let (container, database, table, seq) = {
            let mut s = self.state.borrow_mut();
            s.rows_generation += 1;
            let Some(container) = s.server.and_then(|k| s.servers.get(k)).map(|sv| sv.container.clone()) else { return };
            let Some(table) = s.cards.get(i).map(|c| c.table.clone()) else { return };
            (container, s.database.clone().unwrap_or_default(), table, s.rows_generation)
        };
        let label = format!("{}.{}", table.schema, table.name);
        self.rows_title.set_label(&format!("{label}: {}", say("databases.reading_rows", &[])));
        self.rows_box.set_visible(true);
        let height = self.root.height().max(800);
        if self.split.position() <= 0 || self.split.position() > height - 120 {
            self.split.set_position((f64::from(height) * 0.6) as i32);
        }
        self.rows_scroll.set_opacity(0.5);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = tokio_call::<_, DatabasesReply>(client, db_view::rows(&container, &database, &table.schema, &table.name)).await;
            let Some(view) = weak.upgrade() else { return };
            if view.state.borrow().rows_generation != seq {
                return;
            }
            view.rows_scroll.set_opacity(1.);
            let r = match reply {
                Ok(r) => r,
                Err(e) => return view.rows_title.set_label(&format!("{label}: {e}")),
            };
            if let Some(e) = r.error.filter(|e| !e.is_empty()) {
                return view.rows_title.set_label(&format!("{label}: {e}"));
            }
            let rows = r.rows.unwrap_or_default();
            view.rows_title.set_label(&format!("{label}: {}", say("databases.first_rows", &[("n", (rows.len() as i64).into())])));
            let cols: Vec<String> = table.columns.iter().flatten().map(|c| c.name.clone()).filter(|n| rows.iter().any(|r| r.contains_key(n))).collect();
            let cols = if cols.is_empty() { rows.first().map(|r| r.keys().cloned().collect()).unwrap_or_default() } else { cols };
            let grid = gtk::Grid::builder().margin_start(12).margin_end(12).margin_bottom(12).css_classes(["md-table"]).build();
            for (c, name) in cols.iter().enumerate() {
                grid.attach(&gtk::Label::builder().label(name).xalign(0.).css_classes(["md-head"]).build(), c as i32, 0, 1, 1);
            }
            for (r, row) in rows.iter().enumerate() {
                for (c, name) in cols.iter().enumerate() {
                    let (text, null) = db_view::cell(row.get(name).unwrap_or(&serde_json::Value::Null));
                    let cell = gtk::Label::builder().label(&text).xalign(0.).selectable(true).css_classes(["md-cell"]).build();
                    if null {
                        cell.add_css_class("dim-label");
                    }
                    grid.attach(&cell, c as i32, r as i32 + 1, 1, 1);
                }
            }
            view.rows_scroll.set_child(Some(&grid));
        });
    }

    // ---- drawing

    fn draw(&self, area: &gtk::DrawingArea, cr: &gtk::cairo::Context, w: f64, h: f64) {
        let s = self.state.borrow();
        let fg = area.color();
        let rgb = |path: &str, fallback: (f64, f64, f64, f64)| {
            crate::widgets::token_color(path).map_or(fallback, |[r, g, b, a]| (f64::from(r) / 255., f64::from(g) / 255., f64::from(b) / 255., f64::from(a) / 255.))
        };
        let (fr, fgg, fb) = (f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()));
        let accent = crate::widgets::accent_rgba(area);
        let accent = (f64::from(accent.red()), f64::from(accent.green()), f64::from(accent.blue()), 1.);
        let card_bg = rgb("schema.card", (0.2, 0.2, 0.22, 1.));
        let head_bg = rgb("schema.head", (fr, fgg, fb, 0.04));
        let border = rgb("schema.border", (fr, fgg, fb, 0.15));
        let pk = rgb("schema.pk", (0.9, 0.65, 0.04, 1.));
        let fkc = rgb("schema.fk", (0.2, 0.65, 0.4, 1.));
        let find = (0.96, 0.83, 0.18, 1.);
        let set = |c: (f64, f64, f64, f64)| cr.set_source_rgba(c.0, c.1, c.2, c.3);
        // (a dotted canvas, as the zoom's spacing allows)
        let step = crate::widgets::px("schema.grid") as f64 * s.view.scale;
        if step >= 8. {
            set((fr, fgg, fb, 0.06));
            let (x0, y0) = (s.view.ox.rem_euclid(step), s.view.oy.rem_euclid(step));
            let mut x = x0;
            while x < w {
                let mut y = y0;
                while y < h {
                    cr.rectangle(x, y, 1.5, 1.5);
                    y += step;
                }
                x += step;
            }
            let _ = cr.fill();
        }
        let near: std::collections::HashSet<usize> = match s.selected {
            Some(sel) => s.links.iter().filter_map(|(a, _, b, _)| if *a == sel { Some(*b) } else if *b == sel { Some(*a) } else { None }).chain(std::iter::once(sel)).collect(),
            None => Default::default(),
        };
        let _ = cr.save();
        cr.translate(s.view.ox, s.view.oy);
        cr.scale(s.view.scale, s.view.scale);
        for (a, ac, b, bc) in &s.links {
            let hot = s.selected.is_some_and(|sel| sel == *a || sel == *b);
            let (xa, ya, xb, yb, d) = link_ends(&s, *a, ac, *b, bc);
            set(if hot { accent } else { (fr, fgg, fb, 0.32) });
            cr.set_line_width(if hot { 2.2 } else { 1.3 });
            path(cr, *a == *b, xa, ya, xb, yb, d);
            let _ = cr.stroke();
            cr.rectangle(xb - 3., yb - 3., 6., 6.);
            let _ = cr.fill();
        }
        let (vx0, vy0) = s.view.to_canvas(0., 0.);
        let (vx1, vy1) = s.view.to_canvas(w, h);
        for (i, card) in s.cards.iter().enumerate() {
            let r = card.rect;
            if r.x > vx1 || r.x + r.w < vx0 || r.y > vy1 || r.y + r.h < vy0 {
                continue;
            }
            let selected = s.selected == Some(i);
            rounded(cr, r.x, r.y, r.w, r.h, 8.);
            let _ = cr.save();
            cr.clip_preserve();
            set(card_bg);
            let _ = cr.fill();
            set(head_bg);
            cr.rectangle(r.x, r.y, r.w, s.head_h);
            let _ = cr.fill();
            set(border);
            cr.rectangle(r.x, r.y + s.head_h, r.w, 1.);
            let _ = cr.fill();
            let pad = crate::widgets::px("schema.pad") as f64;
            let (hw, hh) = card.head.pixel_size();
            set((fr, fgg, fb, 1.));
            cr.move_to(r.x + pad, r.y + (s.head_h - f64::from(hh)) / 2.);
            pangocairo::functions::show_layout(cr, &card.head);
            let _ = hw;
            let (sw, sh) = card.sub.pixel_size();
            set((fr, fgg, fb, 0.55));
            cr.move_to(r.x + r.w - pad - f64::from(sw), r.y + (s.head_h - f64::from(sh)) / 2.);
            pangocairo::functions::show_layout(cr, &card.sub);
            let q = &s.query;
            if !q.is_empty() && card.table.name.to_lowercase().contains(q.as_str()) {
                set((find.0, find.1, find.2, 0.22));
                cr.rectangle(r.x, r.y, r.w, s.head_h);
                let _ = cr.fill();
            }
            for (k, (col, (name, ty))) in card.table.columns.iter().flatten().zip(&card.rows).enumerate() {
                let ry = r.y + s.head_h + k as f64 * s.row_h;
                if !q.is_empty() && col.name.to_lowercase().contains(q.as_str()) {
                    set((find.0, find.1, find.2, 0.16));
                    cr.rectangle(r.x, ry, r.w, s.row_h);
                    let _ = cr.fill();
                }
                if selected && s.mark_column.as_deref() == Some(col.name.as_str()) {
                    set((accent.0, accent.1, accent.2, 0.2));
                    cr.rectangle(r.x, ry, r.w, s.row_h);
                    let _ = cr.fill();
                }
                if k > 0 {
                    set((fr, fgg, fb, 0.18));
                    cr.rectangle(r.x + pad, ry, r.w - 2. * pad, 0.6);
                    let _ = cr.fill();
                }
                let mut bx = r.x + pad;
                for (flag, colour) in [(col.pk == Some(true), pk), (col.fk.clone().flatten().is_some(), fkc)] {
                    if flag {
                        set(colour);
                        cr.rectangle(bx, ry + s.row_h / 2. - 3., 6., 6.);
                        let _ = cr.fill();
                        bx += 9.;
                    }
                }
                let nh = f64::from(name.pixel_size().1);
                set((fr, fgg, fb, if col.null == Some(false) || col.pk == Some(true) { 1. } else { 0.55 }));
                cr.move_to(r.x + pad + 20., ry + (s.row_h - nh) / 2.);
                pangocairo::functions::show_layout(cr, name);
                let tw = f64::from(ty.pixel_size().0);
                set((fr, fgg, fb, 0.55));
                cr.move_to(r.x + r.w - pad - tw, ry + (s.row_h - nh) / 2.);
                pangocairo::functions::show_layout(cr, ty);
            }
            let _ = cr.restore();
            set(if selected { accent } else if near.contains(&i) { fkc } else { border });
            cr.set_line_width(if selected || near.contains(&i) { 2. } else { 1. });
            rounded(cr, r.x, r.y, r.w, r.h, 8.);
            let _ = cr.stroke();
        }
        let _ = cr.restore();
        // the minimap: every table small, the part in view a clear cutout in a greyed map
        drop(s);
        let Some((mx, my, mw, mh, k, bx, by)) = self.mini() else { return };
        let s = self.state.borrow();
        let dark = libadwaita::StyleManager::default().is_dark();
        rounded(cr, mx - 4., my - 4., mw + 8., mh + 8., 6.);
        let _ = cr.save();
        cr.clip_preserve();
        set((card_bg.0, card_bg.1, card_bg.2, 0.94));
        let _ = cr.fill();
        let found: std::collections::HashSet<usize> = s.matches.iter().map(|(i, _)| *i).collect();
        for (i, c) in s.cards.iter().enumerate() {
            set(if s.selected == Some(i) { accent } else if found.contains(&i) { find } else { (fr, fgg, fb, 0.38) });
            cr.rectangle(mx + (c.rect.x - bx) * k, my + (c.rect.y - by) * k, (c.rect.w * k).max(1.5), (c.rect.h * k).max(1.5));
            let _ = cr.fill();
        }
        let (cx0, cy0) = ((mx - 4.).max(mx + (vx0 - bx) * k), (my - 4.).max(my + (vy0 - by) * k));
        let (cx1, cy1) = ((mx + mw + 4.).min(mx + (vx1 - bx) * k), (my + mh + 4.).min(my + (vy1 - by) * k));
        cr.set_source_rgba(0., 0., 0., if dark { 0.45 } else { 0.28 });
        let (l, t, rr, bb) = (mx - 4., my - 4., mx + mw + 4., my + mh + 4.);
        if cx1 <= cx0 || cy1 <= cy0 {
            cr.rectangle(l, t, rr - l, bb - t);
        } else {
            for (x, y, ww, hh) in [(l, t, rr - l, cy0 - t), (l, cy1, rr - l, bb - cy1), (l, cy0, cx0 - l, cy1 - cy0), (cx1, cy0, rr - cx1, cy1 - cy0)] {
                if ww > 0. && hh > 0. {
                    cr.rectangle(x, y, ww, hh);
                }
            }
        }
        let _ = cr.fill();
        let _ = cr.restore();
        if cx1 > cx0 && cy1 > cy0 {
            set(accent);
            cr.set_line_width(1.5);
            rounded(cr, cx0, cy0, cx1 - cx0, cy1 - cy0, 2.);
            let _ = cr.stroke();
        }
        set(border);
        cr.set_line_width(1.);
        rounded(cr, mx - 4., my - 4., mw + 8., mh + 8., 6.);
        let _ = cr.stroke();
    }
}

fn rects(cards: &[Card]) -> Vec<Rect> {
    cards.iter().map(|c| c.rect).collect()
}

/// Where a link leaves its column's row and meets the referenced one's (and the way it leaves: 1 right, −1 left).
fn link_ends(s: &State, a: usize, ac: &str, b: usize, bc: &str) -> (f64, f64, f64, f64, f64) {
    let row_y = |i: usize, column: &str| {
        let c = &s.cards[i];
        c.table
            .columns
            .iter()
            .flatten()
            .position(|col| col.name == column)
            .map_or(c.rect.y + s.head_h / 2., |k| c.rect.y + s.head_h + k as f64 * s.row_h + s.row_h / 2.)
    };
    let (ca, cb) = (s.cards[a].rect, s.cards[b].rect);
    let (ya, yb) = (row_y(a, ac), row_y(b, bc));
    if ca.x + ca.w / 2. >= cb.x + cb.w / 2. { (ca.x, ya, cb.x + cb.w, yb, -1.) } else { (ca.x + ca.w, ya, cb.x, yb, 1.) }
}

fn path(cr: &gtk::cairo::Context, own: bool, xa: f64, ya: f64, xb: f64, yb: f64, d: f64) {
    cr.move_to(xa, ya);
    if own {
        // (a table referencing itself: a loop out and back)
        cr.curve_to(xa + 60., ya, xa + 60., yb, xa, yb);
    } else {
        let bend = 40f64.max((xb - xa).abs() / 2.);
        cr.curve_to(xa + d * bend, ya, xb - d * bend, yb, xb, yb);
    }
}

fn rounded(cr: &gtk::cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    let r = r.min(w / 2.).min(h / 2.);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -std::f64::consts::FRAC_PI_2, 0.);
    cr.arc(x + w - r, y + h - r, r, 0., std::f64::consts::FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
    cr.arc(x + r, y + r, r, std::f64::consts::PI, 1.5 * std::f64::consts::PI);
    cr.close_path();
}
