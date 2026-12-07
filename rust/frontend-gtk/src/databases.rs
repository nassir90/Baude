//! The Databases view (schemaview.SchemaView and SchemaCanvas), over the whole window as ☰ opens it: client-core's
//! databases::Databases drawn (a server, database and schema picked; the tables as a diagram, panned and zoomed;
//! Find; a table's first rows under it), its requests sent to this machine's host.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
    time::Duration,
};

use client_core::{
    shots::Shot,
    copy::say,
    databases::{Databases, Measures, type_text},
    resources::Ask,
};
use gtk::{gdk, glib, graphene, gsk, pango, subclass::prelude::*};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::json;

use crate::{
    app::{Shell, inside},
    widgets::*,
};

const WAIT: Duration = Duration::from_secs(60);
/// Find's matches, as the cards' text marks them (FIND_RGB).
const FIND: (f32, f32, f32) = (0.96, 0.76, 0.07);

mod imp {
    use super::*;

    /// A widget drawn by a function given it (the diagram's canvas: snapshot's layouts, strokes and clips).
    #[derive(Default)]
    pub struct Canvas {
        pub draw: RefCell<Option<Box<dyn Fn(&gtk::Widget, &gtk::Snapshot)>>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Canvas {
        const NAME: &'static str = "BaudeSchemaCanvas";
        type Type = super::Canvas;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Canvas {}

    impl WidgetImpl for Canvas {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            if let Some(draw) = &*self.draw.borrow() {
                draw(self.obj().upcast_ref(), snapshot);
            }
        }
    }
}

glib::wrapper! {
    pub struct Canvas(ObjectSubclass<imp::Canvas>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Canvas {
    fn new() -> Self {
        glib::Object::builder().property("hexpand", true).property("vexpand", true).property("focusable", true).build()
    }
}

pub struct DatabasesPage {
    pub root: gtk::Box,
    shell: RefCell<Weak<Shell>>,
    model: RefCell<Databases>,
    host: RefCell<Option<String>>,
    started: Cell<bool>,
    syncing: Cell<bool>,
    host_label: gtk::Label,
    server: gtk::DropDown,
    database: gtk::DropDown,
    schema: gtk::DropDown,
    lists: RefCell<[Vec<String>; 3]>,
    find: gtk::SearchEntry,
    rows_btn: gtk::Button,
    canvas: Canvas,
    status: gtk::Label,
    missing: adw::StatusPage,
    rows_box: gtk::Box,
    rows_title: gtk::Label,
    rows_scroll: gtk::ScrolledWindow,
    drag: Cell<Option<Drag>>,
}

#[derive(Clone, Copy)]
enum Drag {
    Pan(f64, f64),
    Card(usize, (f64, f64)),
    Mini,
}

fn measures() -> Measures {
    Measures { head: px("schema.head-h") as f64, row: px("schema.row-h") as f64, pad: px("schema.pad") as f64, max_w: px("schema.max-w") as f64 }
}

fn mini() -> (f64, f64, f64) {
    (px("schema.mini-w") as f64, px("schema.mini-h") as f64, px("schema.mini-pad") as f64)
}

impl DatabasesPage {
    pub fn new() -> Rc<Self> {
        let root = column(0);
        root.add_css_class("baude-frame");
        root.set_focusable(true);
        let bar = gtk::Box::builder().spacing(6).margin_start(12).margin_end(10).margin_top(6).margin_bottom(6).build();
        let heading = label(&Databases::title());
        heading.add_css_class("heading");
        bar.append(&heading);
        let host_label = gtk::Label::builder().xalign(0.).ellipsize(pango::EllipsizeMode::End).max_width_chars(24).css_classes(["dim-label"]).build();
        bar.append(&host_label);
        let dropdown = |tip: String| {
            let dd = gtk::DropDown::builder().model(&gtk::StringList::new(&[])).tooltip_text(tip).build();
            bar.append(&dd);
            dd
        };
        let server = dropdown(say("databases.server_tip", &[]));
        let database = dropdown(say("databases.database", &[]));
        let schema = dropdown(say("databases.schema_tip", &[]));
        let find = gtk::SearchEntry::builder().placeholder_text(say("common.search", &[])).width_chars(22).build();
        bar.append(&find);
        bar.append(&gtk::Box::builder().hexpand(true).build());
        let rows_btn = gtk::Button::builder().label(say("databases.rows_button", &[])).sensitive(false).tooltip_text(say("databases.rows_tip", &[])).build();
        bar.append(&rows_btn);
        let zooms: Vec<(gtk::Button, i32)> = [
            ("zoom-out-symbolic", say("databases.zoom_out_tip", &[]), -1),
            ("zoom-in-symbolic", say("databases.zoom_in_tip", &[]), 1),
            ("zoom-fit-best-symbolic", say("databases.fit_tip", &[]), 0),
        ]
        .into_iter()
        .map(|(icon, tip, step)| {
            let b = icon_button(icon, &tip);
            bar.append(&b);
            (b, step)
        })
        .collect();
        let close = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("images.close", &[])).css_classes(["circular"]).build();
        let out = icon_button("window-new-symbolic", &say("common.move_out", &[]));
        bar.append(&out);
        bar.append(&close);
        root.append(&gtk::WindowHandle::builder().child(&bar).build());
        root.set_widget_name("dbschema");
        let stage = gtk::Overlay::builder().vexpand(true).build();
        let canvas = Canvas::new();
        canvas.add_css_class("schema-canvas");
        stage.set_child(Some(&canvas));
        let status = gtk::Label::builder().xalign(0.).halign(gtk::Align::Start).valign(gtk::Align::End).margin_start(12).margin_bottom(10).css_classes(["schema-status"]).build();
        stage.add_overlay(&status);
        let missing = adw::StatusPage::builder().icon_name("dialog-information-symbolic").visible(false).css_classes(["view"]).build();
        stage.add_overlay(&missing);
        let rows_box = column(0);
        rows_box.set_visible(false);
        rows_box.add_css_class("schema-rows");
        let head = gtk::Box::builder().spacing(6).margin_start(12).margin_end(8).margin_top(6).margin_bottom(6).build();
        let rows_title = label("");
        rows_title.add_css_class("heading");
        rows_title.set_hexpand(true);
        head.append(&rows_title);
        let hide = icon_button("window-close-symbolic", &say("databases.hide_rows", &[]));
        head.append(&hide);
        rows_box.append(&head);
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
        root.append(&inside(&split, true));
        let page = Rc::new(Self {
            root,
            shell: RefCell::new(Weak::new()),
            model: RefCell::new(Databases::new(measures())),
            host: RefCell::default(),
            started: Cell::new(false),
            syncing: Cell::new(false),
            host_label,
            server,
            database,
            schema,
            lists: RefCell::default(),
            find,
            rows_btn,
            canvas,
            status,
            missing,
            rows_box,
            rows_title,
            rows_scroll,
            drag: Cell::new(None),
        });
        page.connect(zooms, &close, &hide);
        let weak = Rc::downgrade(&page);
        out.connect_clicked(move |b| {
            if let Some(page) = weak.upgrade()
                && let Some(shell) = page.shell()
            {
                shell.move_out(page.root.upcast_ref(), &Databases::title());
                b.set_visible(false);
                let b = b.clone();
                page.root.connect_map(move |r| b.set_visible(r.root().and_downcast::<adw::ApplicationWindow>().is_some()));
            }
        });
        page
    }

    fn connect(self: &Rc<Self>, zooms: Vec<(gtk::Button, i32)>, close: &gtk::Button, hide: &gtk::Button) {
        for (b, step) in zooms {
            let weak = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.model.borrow_mut().diagram.zoom(step);
                    page.canvas.queue_draw();
                }
            });
        }
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                page.close();
            }
        });
        let rows = self.rows_box.clone();
        hide.connect_clicked(move |_| rows.set_visible(false));
        let weak = Rc::downgrade(self);
        self.rows_btn.connect_clicked(move |_| {
            if let Some(page) = weak.upgrade() {
                let sel = page.model.borrow().diagram.selected;
                if let Some(i) = sel {
                    page.load_rows(i);
                }
            }
        });
        for (k, dd) in [&self.server, &self.database, &self.schema].into_iter().enumerate() {
            let weak = Rc::downgrade(self);
            dd.connect_selected_notify(move |dd| {
                let Some(page) = weak.upgrade() else { return };
                if page.syncing.get() {
                    return;
                }
                let Some(value) = page.lists.borrow()[k].get(dd.selected() as usize).cloned() else { return };
                let ask = match k {
                    0 => page.model.borrow_mut().pick_server(dd.selected() as usize),
                    1 => Some(page.model.borrow_mut().load(&value)),
                    _ => {
                        let measure = page.measurer();
                        page.model.borrow_mut().show_namespace(&value, &measure, None);
                        None
                    }
                };
                page.draw();
                if let Some(ask) = ask {
                    page.send(ask);
                }
            });
        }
        let weak = Rc::downgrade(self);
        self.find.connect_search_changed(move |e| {
            let Some(page) = weak.upgrade() else { return };
            let said = page.model.borrow_mut().diagram.find(&e.text());
            match said {
                Some(said) => page.model.borrow_mut().status = said,
                None => page.model.borrow_mut().show_summary(),
            }
            page.draw();
        });
        for (signal, step) in [("activate", 1), ("next-match", 1), ("previous-match", -1)] {
            let weak = Rc::downgrade(self);
            self.find.connect_local(signal, false, move |_| {
                if let Some(page) = weak.upgrade() {
                    let said = page.model.borrow_mut().diagram.next_match(step);
                    if let Some(said) = said {
                        page.model.borrow_mut().status = said;
                    }
                    page.draw();
                }
                None
            });
        }
        let weak = Rc::downgrade(self);
        self.find.connect_stop_search(move |e| {
            if !e.text().is_empty() {
                e.set_text("");
            } else if let Some(page) = weak.upgrade() {
                page.close();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(self);
        keys.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape
                && let Some(page) = weak.upgrade()
            {
                if page.rows_box.is_visible() {
                    page.rows_box.set_visible(false);
                } else {
                    page.close();
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        self.root.add_controller(keys);
        self.canvas_input();
        let weak = Rc::downgrade(self);
        *self.canvas.imp().draw.borrow_mut() = Some(Box::new(move |w, snap| {
            if let Some(page) = weak.upgrade() {
                page.snapshot(w, snap);
            }
        }));
    }

    /// Dragging pans (a card: moves it; the minimap: centres there), a click selects, a double-click reads its rows,
    /// Ctrl+scroll zooms about the pointer, scroll pans.
    fn canvas_input(self: &Rc<Self>) {
        let drag = gtk::GestureDrag::new();
        let weak = Rc::downgrade(self);
        drag.connect_drag_begin(move |_, x, y| {
            let Some(page) = weak.upgrade() else { return };
            let m = page.model.borrow();
            let d = &m.diagram;
            let what = if d.in_mini(mini(), x, y) {
                Drag::Mini
            } else if let Some(i) = d.card_at(x, y) {
                Drag::Card(i, (d.cards[i].x, d.cards[i].y))
            } else {
                Drag::Pan(d.ox, d.oy)
            };
            drop(m);
            if let Drag::Mini = what {
                page.model.borrow_mut().diagram.mini_centre(mini(), x, y);
                page.canvas.queue_draw();
            }
            page.drag.set(Some(what));
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_update(move |g, dx, dy| {
            let Some(page) = weak.upgrade() else { return };
            let (sx, sy) = g.start_point().unwrap_or_default();
            {
                let mut m = page.model.borrow_mut();
                let d = &mut m.diagram;
                match page.drag.get() {
                    Some(Drag::Pan(ox, oy)) => {
                        d.ox = ox;
                        d.oy = oy;
                        d.pan_by(dx, dy);
                    }
                    Some(Drag::Card(i, from)) => d.move_card(i, from, dx, dy),
                    Some(Drag::Mini) => d.mini_centre(mini(), sx + dx, sy + dy),
                    None => {}
                }
            }
            page.canvas.queue_draw();
        });
        let weak = Rc::downgrade(self);
        drag.connect_drag_end(move |_, _, _| {
            if let Some(page) = weak.upgrade() {
                page.drag.set(None);
            }
        });
        self.canvas.add_controller(drag);
        let click = gtk::GestureClick::new();
        let weak = Rc::downgrade(self);
        click.connect_pressed(move |_, n, x, y| {
            let Some(page) = weak.upgrade() else { return };
            page.canvas.grab_focus();
            let hit = page.model.borrow().diagram.card_at(x, y);
            if page.model.borrow().diagram.in_mini(mini(), x, y) {
                return;
            }
            {
                let mut m = page.model.borrow_mut();
                m.diagram.selected = hit;
                m.diagram.mark_column = None;
            }
            page.rows_btn.set_sensitive(hit.is_some());
            if n == 2
                && let Some(i) = hit
            {
                page.load_rows(i);
            }
            page.canvas.queue_draw();
        });
        self.canvas.add_controller(click);
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        let weak = Rc::downgrade(self);
        scroll.connect_scroll(move |ctl, dx, dy| {
            let Some(page) = weak.upgrade() else { return glib::Propagation::Proceed };
            let ctrl = ctl.current_event_state().contains(gdk::ModifierType::CONTROL_MASK);
            let pixels = ctl.unit() == gdk::ScrollUnit::Surface;
            {
                let mut m = page.model.borrow_mut();
                if ctrl {
                    let (px, py) = ctl
                        .current_event()
                        .and_then(|e| e.position())
                        .unwrap_or((m.diagram.size.0 / 2., m.diagram.size.1 / 2.));
                    m.diagram.wheel_zoom(dy, pixels, px, py);
                } else {
                    let step = if pixels { 1. } else { client_core::databases::WHEEL_PAN };
                    m.diagram.pan_by(-dx * step, -dy * step);
                }
            }
            page.canvas.queue_draw();
            glib::Propagation::Stop
        });
        self.canvas.add_controller(scroll);
    }

    pub fn attach(&self, shell: &Rc<Shell>) {
        *self.shell.borrow_mut() = Rc::downgrade(shell);
    }

    fn close(&self) {
        if let Some(shell) = self.shell() {
            shell.close_view(self.root.upcast_ref());
        }
    }

    fn shell(&self) -> Option<Rc<Shell>> {
        self.shell.borrow().upgrade()
    }

    /// The width a text takes in the canvas's font (bold: a table's name).
    fn measurer(&self) -> impl Fn(&str, bool) -> f64 + use<> {
        let canvas = self.canvas.clone();
        move |text: &str, bold: bool| {
            let layout = canvas.create_pango_layout(Some(text));
            if bold {
                layout.set_attributes(Some(&bold_attrs()));
            }
            layout.pixel_size().0 as f64
        }
    }

    pub fn open(self: &Rc<Self>) {
        self.root.grab_focus();
        let Some(shell) = self.shell() else { return };
        let host = shell.picked_host();
        if self.started.replace(true) {
            if *self.host.borrow() == host {
                return;
            }
            *self.model.borrow_mut() = Databases::new(measures());
        }
        self.host_label.set_text(&host.as_deref().map(|h| shell.network.read(|app| app.hosts.view_label(h))).unwrap_or_default());
        *self.host.borrow_mut() = host;
        let ask = self.model.borrow_mut().look();
        self.draw();
        self.send(ask);
    }

    /// A screenshot's scene: the diagram drawn from its sample file (client_core::shots), not the host's answers.
    pub fn shot_sample(self: &Rc<Self>, shot: &Shot) -> bool {
        let measure = self.measurer();
        let drawn = shot.sample(&mut self.model.borrow_mut(), &measure);
        self.draw();
        drawn
    }

    fn load_rows(self: &Rc<Self>, card: usize) {
        let ask = self.model.borrow_mut().load_rows(card);
        self.draw_rows();
        if let Some(ask) = ask {
            self.send(ask);
        }
    }

    fn send(self: &Rc<Self>, ask: Ask) {
        let client = self.shell().zip(self.host.borrow().clone()).and_then(|(s, h)| s.network.client(&h));
        let Some(client) = client else {
            let measure = self.measurer();
            self.model.borrow_mut().answer(&ask, &json!({"error": say("sidebar.no_connection", &[])}), &measure);
            self.draw();
            return;
        };
        let request = ask.request.clone();
        let task = tokio::spawn(async move { client.ask(request, WAIT).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = match task.await {
                Ok(Ok(reply)) => reply,
                Ok(Err(error)) => json!({"error": error.to_string()}),
                Err(error) => json!({"error": error.to_string()}),
            };
            let Some(page) = weak.upgrade() else { return };
            let measure = page.measurer();
            let next = page.model.borrow_mut().answer(&ask, &reply, &measure);
            page.draw();
            if let Some(next) = next {
                page.send(next);
            }
        });
    }

    fn draw(self: &Rc<Self>) {
        self.syncing.set(true);
        let (servers, dbs, spaces, at) = {
            let m = self.model.borrow();
            let at = [
                m.server,
                m.database.as_ref().and_then(|d| m.database_names().iter().position(|n| n == d)),
                m.namespaces().iter().position(|n| *n == m.namespace),
            ];
            (m.server_labels(), m.database_names(), m.namespaces(), at)
        };
        for (k, (dd, list)) in [(&self.server, servers), (&self.database, dbs), (&self.schema, spaces)].into_iter().enumerate() {
            if self.lists.borrow()[k] != list {
                dd.set_model(Some(&gtk::StringList::new(&list.iter().map(String::as_str).collect::<Vec<_>>())));
                self.lists.borrow_mut()[k] = list.clone();
            }
            dd.set_visible(!list.is_empty());
            if let Some(i) = at[k] {
                dd.set_selected(i as u32);
            }
        }
        let m = self.model.borrow();
        self.status.set_text(&m.status);
        self.status.set_visible(!m.status.is_empty());
        match &m.missing {
            Some(dep) => {
                self.missing.set_title(dep["title"].as_str().or(dep["name"].as_str()).unwrap_or_default());
                self.missing.set_description(dep["why"].as_str().or(dep["install"].as_str()));
                self.missing.set_visible(true);
            }
            None => self.missing.set_visible(false),
        }
        self.rows_btn.set_sensitive(m.diagram.selected.is_some());
        drop(m);
        self.draw_rows();
        self.canvas.queue_draw();
        self.syncing.set(false);
    }

    /// A table's first rows, under the diagram (NULL dim).
    fn draw_rows(&self) {
        let m = self.model.borrow();
        let Some((title, cols, rows)) = &m.rows else {
            self.rows_box.set_visible(false);
            return;
        };
        self.rows_box.set_visible(true);
        self.rows_title.set_text(title);
        let grid = gtk::Grid::builder().column_spacing(18).row_spacing(4).build();
        margins(&grid, 12, 6);
        for (i, c) in cols.iter().enumerate() {
            let l = label(c);
            l.add_css_class("heading");
            grid.attach(&l, i as i32, 0, 1, 1);
        }
        for (r, row) in rows.iter().enumerate() {
            for (i, cell) in row.iter().enumerate() {
                let l = gtk::Label::builder().label(cell.as_deref().unwrap_or("NULL")).xalign(0.).selectable(true).ellipsize(pango::EllipsizeMode::End).max_width_chars(48).build();
                if cell.is_none() {
                    l.add_css_class("dim-label");
                }
                grid.attach(&l, i as i32, r as i32 + 1, 1, 1);
            }
        }
        self.rows_scroll.set_child(Some(&grid));
    }

    /// The diagram (SchemaCanvas.do_snapshot): a dotted ground, the links, the cards in view, the minimap.
    fn snapshot(&self, w: &gtk::Widget, snap: &gtk::Snapshot) {
        let (width, height) = (w.width() as f64, w.height() as f64);
        {
            let mut m = self.model.borrow_mut();
            m.diagram.resize(width, height);
            if m.fit_pending && width > 0. {
                m.fit_pending = false;
                m.diagram.fit();
            }
        }
        let m = self.model.borrow();
        let d = &m.diagram;
        let col = self.colors(w);
        let step = px("schema.grid") as f64 * d.scale;
        if step >= px("schema.grid-min") as f64 {
            let (x0, y0) = (d.ox.rem_euclid(step), d.oy.rem_euclid(step));
            for gx in 0..(width / step) as i32 + 2 {
                for gy in 0..(height / step) as i32 + 2 {
                    snap.append_color(&col.grid, &rect(x0 + gx as f64 * step, y0 + gy as f64 * step, 1.5, 1.5));
                }
            }
        }
        snap.save();
        snap.translate(&graphene::Point::new(d.ox as f32, d.oy as f32));
        snap.scale(d.scale as f32, d.scale as f32);
        let near = d.near();
        for link in &d.links {
            let hot = d.selected.is_some_and(|s| s == link.0 || s == link.2);
            let c = d.link_curve(link);
            let color = if hot { &col.accent } else { &col.link };
            snap.append_stroke(&curve(&c), &gsk::Stroke::new(if hot { 2.2 } else { 1.3 }), color);
            snap.append_color(color, &rect(c[3].0 - 3., c[3].1 - 3., 6., 6.));
        }
        let (vx0, vy0) = d.to_canvas(0., 0.);
        let (vx1, vy1) = d.to_canvas(width, height);
        for (i, card) in d.cards.iter().enumerate() {
            if card.x > vx1 || card.y > vy1 || card.x + card.w < vx0 || card.y + card.h < vy0 {
                continue;
            }
            self.card(w, snap, d, i, &col, d.selected == Some(i), near.contains(&i));
        }
        snap.restore();
        self.minimap(snap, d, &col, (width, height));
    }

    #[allow(clippy::too_many_arguments)]
    fn card(&self, w: &gtk::Widget, snap: &gtk::Snapshot, d: &client_core::databases::Diagram, i: usize, col: &Colors, selected: bool, near: bool) {
        let card = &d.cards[i];
        let m = d.m;
        let (x, y, cw, ch) = (card.x, card.y, card.w, card.h);
        let outline = gsk::RoundedRect::from_rect(rect(x, y, cw, ch), 8.);
        snap.push_rounded_clip(&outline);
        snap.append_color(&col.card, &rect(x, y, cw, ch));
        snap.append_color(&col.head, &rect(x, y, cw, m.head));
        snap.append_color(&col.border, &rect(x, y + m.head, cw, 1.));
        let head = w.create_pango_layout(Some(&card.table.name));
        head.set_attributes(Some(&bold_attrs()));
        let hh = head.pixel_size().1 as f64;
        text(snap, &head, x + m.pad, y + (m.head - hh) / 2., &col.fg);
        let sub = w.create_pango_layout(Some(&card.table.sub()));
        let (sw, sh) = sub.pixel_size();
        text(snap, &sub, x + cw - m.pad - sw as f64, y + (m.head - sh as f64) / 2., &col.dim);
        if d.name_matches(i) {
            snap.append_color(&tint(&col.find, 0.22), &rect(x, y, cw, m.head));
        }
        for (k, c) in card.table.columns.iter().enumerate() {
            let ry = y + m.head + k as f64 * m.row;
            if d.column_matches(i, k) {
                snap.append_color(&tint(&col.find, 0.16), &rect(x, ry, cw, m.row));
            }
            if selected && d.mark_column.as_deref() == Some(c.name.as_str()) {
                snap.append_color(&tint(&col.accent, 0.2), &rect(x, ry, cw, m.row));
            }
            if k > 0 {
                snap.append_color(&col.faint, &rect(x + m.pad, ry, cw - 2. * m.pad, 0.6));
            }
            let mut bx = x + m.pad;
            for (flag, color) in [(c.pk, &col.pk), (c.fk, &col.fk)] {
                if flag {
                    snap.append_color(color, &rect(bx, ry + m.row / 2. - 3., 6., 6.));
                    bx += 9.;
                }
            }
            let name = w.create_pango_layout(Some(&c.name));
            let nh = name.pixel_size().1 as f64;
            text(snap, &name, x + m.pad + 20., ry + (m.row - nh) / 2., if !c.null || c.pk { &col.fg } else { &col.dim });
            let typ = w.create_pango_layout(Some(&type_text(c)));
            let tw = typ.pixel_size().0 as f64;
            text(snap, &typ, x + cw - m.pad - tw, ry + (m.row - nh) / 2., &col.dim);
        }
        snap.pop();
        let border = if selected { &col.accent } else if near { &col.fk } else { &col.border };
        let width = if selected || near { 2. } else { 1. };
        snap.append_border(&outline, &[width; 4], &[*border; 4]);
    }

    /// The minimap (draw_mini): the tables small, what's in view cut out of a grey veil.
    fn minimap(&self, snap: &gtk::Snapshot, d: &client_core::databases::Diagram, col: &Colors, (width, height): (f64, f64)) {
        let Some(g) = d.mini(mini()) else { return };
        let dark = self.shell().is_some_and(|s| s.dark());
        let (l, t, r, b) = (g.x - 4., g.y - 4., g.x + g.w + 4., g.y + g.h + 4.);
        let frame = gsk::RoundedRect::from_rect(rect(l, t, r - l, b - t), 6.);
        snap.push_rounded_clip(&frame);
        snap.append_color(&tint(&col.card, 0.94), &rect(l, t, r - l, b - t));
        snap.save();
        snap.translate(&graphene::Point::new((g.x - g.bx * g.k) as f32, (g.y - g.by * g.k) as f32));
        snap.scale(g.k as f32, g.k as f32);
        for link in &d.links {
            let hot = d.selected.is_some_and(|s| s == link.0 || s == link.2);
            let stroke = gsk::Stroke::new(((if hot { 1.4 } else { 0.9 }) / g.k) as f32);
            snap.append_stroke(&curve(&d.link_curve(link)), &stroke, &if hot { col.accent } else { tint(&col.fg, 0.3) });
        }
        snap.restore();
        let found: Vec<usize> = d.matches.iter().map(|(i, _)| *i).collect();
        for (i, c) in d.cards.iter().enumerate() {
            let color = if d.selected == Some(i) {
                col.accent
            } else if found.contains(&i) {
                col.find
            } else {
                tint(&col.fg, 0.38)
            };
            snap.append_color(&color, &rect(g.x + (c.x - g.bx) * g.k, g.y + (c.y - g.by) * g.k, (c.w * g.k).max(1.5), (c.h * g.k).max(1.5)));
        }
        let (vx0, vy0) = d.to_canvas(0., 0.);
        let (vx1, vy1) = d.to_canvas(width, height);
        let (cx0, cy0) = (l.max(g.x + (vx0 - g.bx) * g.k), t.max(g.y + (vy0 - g.by) * g.k));
        let (cx1, cy1) = (r.min(g.x + (vx1 - g.bx) * g.k), b.min(g.y + (vy1 - g.by) * g.k));
        let grey = gdk::RGBA::new(0., 0., 0., if dark { 0.45 } else { 0.28 });
        if cx1 <= cx0 || cy1 <= cy0 {
            snap.append_color(&grey, &rect(l, t, r - l, b - t));
        } else {
            for (x, y, ww, hh) in [(l, t, r - l, cy0 - t), (l, cy1, r - l, b - cy1), (l, cy0, cx0 - l, cy1 - cy0), (cx1, cy0, r - cx1, cy1 - cy0)] {
                if ww > 0. && hh > 0. {
                    snap.append_color(&grey, &rect(x, y, ww, hh));
                }
            }
        }
        snap.pop();
        if cx1 > cx0 && cy1 > cy0 {
            let cut = gsk::RoundedRect::from_rect(rect(cx0, cy0, cx1 - cx0, cy1 - cy0), 2.);
            snap.append_border(&cut, &[1.5; 4], &[col.accent; 4]);
        }
        snap.append_border(&frame, &[1.; 4], &[col.border; 4]);
    }

    fn colors(&self, w: &gtk::Widget) -> Colors {
        let fg = w.color();
        let shell = self.shell();
        let token = |name: &str, or: gdk::RGBA| shell.as_ref().and_then(|s| s.token_color(name)).unwrap_or(or);
        let alpha = |a: f32| gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), a);
        Colors {
            fg,
            dim: alpha(0.55),
            faint: alpha(0.18),
            link: alpha(0.32),
            grid: alpha(0.06),
            card: token("schema.card", gdk::RGBA::WHITE),
            head: token("schema.head", alpha(0.06)),
            border: token("schema.border", alpha(0.2)),
            pk: token("schema.pk", gdk::RGBA::new(0.9, 0.65, 0.04, 1.)),
            fk: token("schema.fk", gdk::RGBA::new(0.2, 0.65, 0.4, 1.)),
            accent: adw::StyleManager::default().accent_color_rgba(),
            find: gdk::RGBA::new(FIND.0, FIND.1, FIND.2, 1.),
        }
    }
}

struct Colors {
    fg: gdk::RGBA,
    dim: gdk::RGBA,
    faint: gdk::RGBA,
    link: gdk::RGBA,
    grid: gdk::RGBA,
    card: gdk::RGBA,
    head: gdk::RGBA,
    border: gdk::RGBA,
    pk: gdk::RGBA,
    fk: gdk::RGBA,
    accent: gdk::RGBA,
    find: gdk::RGBA,
}

fn rect(x: f64, y: f64, w: f64, h: f64) -> graphene::Rect {
    graphene::Rect::new(x as f32, y as f32, w as f32, h as f32)
}

fn tint(c: &gdk::RGBA, a: f32) -> gdk::RGBA {
    gdk::RGBA::new(c.red(), c.green(), c.blue(), a)
}

fn curve(c: &[(f64, f64); 4]) -> gsk::Path {
    let path = gsk::PathBuilder::new();
    path.move_to(c[0].0 as f32, c[0].1 as f32);
    path.cubic_to(c[1].0 as f32, c[1].1 as f32, c[2].0 as f32, c[2].1 as f32, c[3].0 as f32, c[3].1 as f32);
    path.to_path()
}

fn text(snap: &gtk::Snapshot, layout: &pango::Layout, x: f64, y: f64, color: &gdk::RGBA) {
    snap.save();
    snap.translate(&graphene::Point::new(x as f32, y as f32));
    snap.append_layout(layout, color);
    snap.restore();
}

fn bold_attrs() -> pango::AttrList {
    let attrs = pango::AttrList::new();
    attrs.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
    attrs
}
