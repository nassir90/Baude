//! Settings → Telemetry (telemetryview.Page) drawn from client-core's telemetry_page: Host, Collect Telemetry and
//! Sample the Machine, then each group as the host answers, in a fixed order (made once, never moved; a group's rows
//! made again only as what it shows changes), read again every 5 s while it's shown.

use std::{cell::RefCell, collections::BTreeMap, rc::Rc};

use adw::prelude::*;
use client_core::{
    copy::say,
    deps_page,
    host_filter::HostChoice,
    models,
    telemetry_page::{self as tp, ProcTable, Row, Telemetry, TelemetryRequest},
    wire::types::{Dep, DepsReply, TelemetryReadWhatItem},
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use super::{tokio_call, wide_page};
use crate::app::Shell;

struct Slot {
    group: adw::PreferencesGroup,
    rows: RefCell<Vec<gtk::Widget>>,
    drawn: RefCell<Option<String>>,
}

struct Page {
    shell: std::rc::Weak<Shell>,
    page: adw::PreferencesPage,
    host: HostChoice,
    model: RefCell<Telemetry>,
    top: adw::PreferencesGroup,
    switches: RefCell<Vec<adw::SwitchRow>>,
    slots: BTreeMap<&'static str, Slot>,
    taking: std::cell::Cell<bool>,
}

pub fn page(shell: &Rc<Shell>, _dialog: &adw::PreferencesDialog) -> adw::PreferencesPage {
    let page = wide_page(
        &say("telemetry.title", &[]),
        "document-open-recent-symbolic",
    );
    let host = picked_host(shell);
    let top = adw::PreferencesGroup::new();
    let name = adw::ActionRow::builder()
        .title(say("new_session.host", &[]))
        .build();
    name.add_suffix(
        &gtk::Label::builder()
            .label(&host.name)
            .css_classes(["dim-label"])
            .build(),
    );
    top.add(&name);
    page.add(&top);
    let slots = tp::GROUPS
        .iter()
        .map(|key| {
            let group = adw::PreferencesGroup::builder().visible(false).build();
            page.add(&group);
            (
                *key,
                Slot {
                    group,
                    rows: RefCell::default(),
                    drawn: RefCell::default(),
                },
            )
        })
        .collect();
    let this = Rc::new(Page {
        shell: Rc::downgrade(shell),
        page: page.clone(),
        host,
        model: RefCell::new(Telemetry::new()),
        top,
        switches: RefCell::default(),
        slots,
        taking: std::cell::Cell::new(false),
    });
    this.host_models();
    this.draw();
    for msg in Telemetry::first_reads() {
        this.read(msg);
    }
    let weak = Rc::downgrade(&this);
    glib::timeout_add_seconds_local(tp::REFRESH_S as u32, move || {
        let Some(page) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        if page.page.is_mapped() {
            let reads = page.model.borrow_mut().tick_reads();
            for msg in reads {
                page.read(msg);
            }
        }
        glib::ControlFlow::Continue
    });
    unsafe {
        page.set_data("baude-telemetry", this);
    }
    page
}

/// The host picked beside New session (the sidebar's), as Dependencies has it.
pub fn picked_host(shell: &Rc<Shell>) -> HostChoice {
    let hosts = shell.network.read(client_core::host_filter::hosts_here);
    let here = shell.here();
    let key = shell
        .sidebar
        .new_host()
        .filter(|k| Some(k) != here.as_ref());
    key.and_then(|k| hosts.iter().find(|h| h.key == k).cloned())
        .or_else(|| hosts.first().cloned())
        .unwrap_or(HostChoice {
            key: "local".into(),
            remote: here.unwrap_or_default(),
            name: client_core::host_filter::this_machine(),
        })
}

impl Page {
    fn host_models(&self) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let models = shell.network.read(|app| {
            app.hosts
                .remotes
                .get(&self.host.remote)
                .and_then(|r| r.info.as_ref())
                .map(models::models_from_info)
                .unwrap_or_default()
        });
        self.model.borrow_mut().host_models = models;
    }

    fn read(self: &Rc<Self>, msg: TelemetryRequest) {
        let Some(shell) = self.shell.upgrade() else {
            return;
        };
        let client = shell.network.client(&self.host.remote);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let reply = msg.send(client.clone()).await;
            let Some(page) = weak.upgrade() else { return };
            let wants_deps = page.model.borrow_mut().took(&msg, &reply);
            page.draw();
            if wants_deps {
                let reply = tokio_call::<_, DepsReply>(client, deps_page::deps_msg()).await;
                if let Some(page) = weak.upgrade() {
                    page.model
                        .borrow_mut()
                        .took_deps(reply.as_ref().map_err(String::as_str));
                    page.draw();
                }
            }
        });
    }

    fn set(self: &Rc<Self>, key: &str, on: bool) {
        self.read(tp::set_msg(key, on));
        if key == "machine" {
            let weak = Rc::downgrade(self);
            glib::timeout_add_seconds_local_once(3, move || {
                if let Some(page) = weak.upgrade() {
                    page.read(tp::read_msg(
                        client_core::when::now() - 180.0,
                        &[TelemetryReadWhatItem::Metrics],
                        Some(5),
                    ));
                }
            });
        }
    }

    fn draw(self: &Rc<Self>) {
        let model = self.model.borrow().clone();
        let switches = model.switches();
        if self.switches.borrow().is_empty() {
            for r in &switches {
                if let Some(sw) = self.row(r).downcast::<adw::SwitchRow>().ok() {
                    self.top.add(&sw);
                    self.switches.borrow_mut().push(sw);
                }
            }
        } else {
            self.taking.set(true);
            for (sw, r) in self.switches.borrow().iter().zip(&switches) {
                if let Row::Switch {
                    on,
                    sensitive,
                    visible,
                    ..
                } = r
                {
                    sw.set_active(*on);
                    sw.set_sensitive(*sensitive);
                    sw.set_visible(*visible);
                }
            }
            self.taking.set(false);
        }
        let shown = model.shown();
        for (key, slot) in &self.slots {
            let found = shown.iter().find(|(k, ..)| k == key);
            let said = found.map(|(_, t, r)| format!("{t:?}{r:?}"));
            if *slot.drawn.borrow() == said {
                continue;
            }
            *slot.drawn.borrow_mut() = said;
            for r in slot.rows.borrow_mut().drain(..) {
                slot.group.remove(&r);
            }
            let Some((_, title, rows)) = found else {
                slot.group.set_visible(false);
                continue;
            };
            slot.group.set_title(
                &title
                    .as_deref()
                    .map(|t| glib::markup_escape_text(t).to_string())
                    .unwrap_or_default(),
            );
            for row in rows {
                let w = self.row(row);
                slot.group.add(&w);
                slot.rows.borrow_mut().push(w);
            }
            slot.group.set_visible(true);
        }
    }

    fn row(self: &Rc<Self>, row: &Row) -> gtk::Widget {
        match row {
            Row::Plain {
                title,
                values,
                sensitive,
                mono,
                logo,
                tip,
                fit,
                subtitle,
            } => {
                let r = adw::ActionRow::builder()
                    .title(glib::markup_escape_text(title).as_str())
                    .sensitive(*sensitive)
                    .build();
                if let Some(s) = subtitle {
                    r.set_subtitle(&glib::markup_escape_text(s));
                    r.set_subtitle_lines(2);
                }
                if *mono {
                    r.add_css_class("monospace");
                    r.set_title_lines(1);
                }
                if let Some(logo) = logo {
                    r.add_prefix(
                        &gtk::Image::builder()
                            .icon_name(logo)
                            .pixel_size(tp::LOGO_PX)
                            .build(),
                    );
                }
                if let Some(tip) = tip {
                    r.set_tooltip_text(Some(tip));
                }
                for v in values.iter().filter(|v| !v.is_empty()) {
                    let label = gtk::Label::builder()
                        .label(v.as_str())
                        .css_classes(["dim-label", "numeric"])
                        .build();
                    if *fit {
                        label.set_ellipsize(gtk::pango::EllipsizeMode::Middle);
                        label.set_max_width_chars(60);
                        label.set_tooltip_text(Some(v));
                    }
                    r.add_suffix(&label);
                }
                r.upcast()
            }
            Row::Expander {
                title,
                subtitle,
                logo,
                suffix,
                tip,
                children,
                expanded,
                ..
            } => {
                let r = adw::ExpanderRow::builder()
                    .title(glib::markup_escape_text(title).as_str())
                    .expanded(*expanded)
                    .title_lines(1)
                    .build();
                if let Some(s) = subtitle {
                    r.set_subtitle(&glib::markup_escape_text(s));
                }
                if let Some(logo) = logo {
                    r.add_prefix(
                        &gtk::Image::builder()
                            .icon_name(logo)
                            .pixel_size(tp::LOGO_PX)
                            .build(),
                    );
                }
                if let Some(tip) = tip {
                    r.set_tooltip_text(Some(tip));
                }
                for s in suffix {
                    r.add_suffix(
                        &gtk::Label::builder()
                            .label(s.as_str())
                            .css_classes(["dim-label", "numeric"])
                            .build(),
                    );
                }
                for c in children {
                    r.add_row(&self.row(c));
                }
                r.upcast()
            }
            Row::Switch {
                title,
                key,
                on,
                sensitive,
                visible,
                tip,
            } => {
                let r = adw::SwitchRow::builder()
                    .title(title.as_str())
                    .active(*on)
                    .sensitive(*sensitive)
                    .visible(*visible)
                    .build();
                if let Some(tip) = tip {
                    r.set_tooltip_text(Some(tip));
                }
                let (weak, key) = (Rc::downgrade(self), *key);
                r.connect_active_notify(move |r| {
                    if let Some(page) = weak.upgrade()
                        && !page.taking.get()
                    {
                        r.set_sensitive(false);
                        page.set(key, r.is_active());
                    }
                });
                r.upcast()
            }
            Row::Boxed(rows) => {
                let list = gtk::ListBox::builder()
                    .selection_mode(gtk::SelectionMode::None)
                    .css_classes(["boxed-list"])
                    .build();
                for r in rows {
                    list.append(&self.row(r));
                }
                list.upcast()
            }
            Row::Grid { days } => gtk::ListBoxRow::builder()
                .activatable(false)
                .child(&token_grid(days.clone()))
                .build()
                .upcast(),
            Row::Procs(table) => self.proc_table(table),
            Row::Missing(dep) => missing(dep),
        }
    }

    fn proc_table(self: &Rc<Self>, table: &ProcTable) -> gtk::Widget {
        let grid = gtk::Grid::builder()
            .column_spacing(12)
            .hexpand(true)
            .margin_start(12)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(8)
            .build();
        let frame = gtk::Frame::builder()
            .child(&grid)
            .css_classes(["card", "proc-table"])
            .build();
        grid.attach(
            &gtk::Label::builder()
                .label(say("telemetry.process", &[]))
                .xalign(0.0)
                .hexpand(true)
                .css_classes(["dim-label", "proc-head"])
                .build(),
            0,
            0,
            1,
            1,
        );
        for (col, key, title) in [
            (1, "cpu", "telemetry.cpu_history"),
            (3, "rss", "telemetry.memory_history"),
        ] {
            let b = gtk::Box::new(gtk::Orientation::Horizontal, 2);
            b.append(
                &gtk::Label::builder()
                    .label(say(title, &[]))
                    .css_classes(["proc-head"])
                    .build(),
            );
            if key == table.sort {
                b.append(
                    &gtk::Image::builder()
                        .icon_name("pan-down-symbolic")
                        .pixel_size(12)
                        .build(),
                );
            }
            let button = gtk::Button::builder()
                .child(&b)
                .css_classes(["flat", "dim-label", "proc-sort"])
                .halign(gtk::Align::Start)
                .build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(page) = weak.upgrade() {
                    page.model.borrow_mut().resort(key);
                    page.draw();
                }
            });
            grid.attach(&button, col, 0, 2, 1);
        }
        let mut y = 1;
        for line in &table.lines {
            let cell = gtk::Box::builder()
                .spacing(10)
                .margin_top(4)
                .margin_bottom(4)
                .build();
            cell.append(
                &gtk::Image::builder()
                    .icon_name(&line.logo)
                    .pixel_size(tp::LOGO_PX)
                    .build(),
            );
            cell.append(
                &gtk::Label::builder()
                    .label(&line.name)
                    .xalign(0.0)
                    .ellipsize(gtk::pango::EllipsizeMode::End)
                    .build(),
            );
            grid.attach(&cell, 0, y, 1, 1);
            grid.attach(&spark(line.cpu_points.clone()), 1, y, 1, 1);
            grid.attach(
                &gtk::Label::builder()
                    .label(&line.cpu)
                    .xalign(1.0)
                    .css_classes(["numeric"])
                    .build(),
                2,
                y,
                1,
                1,
            );
            grid.attach(&spark(line.rss_points.clone()), 3, y, 1, 1);
            grid.attach(
                &gtk::Label::builder()
                    .label(&line.rss)
                    .xalign(1.0)
                    .css_classes(["numeric"])
                    .build(),
                4,
                y,
                1,
                1,
            );
            y += 1;
        }
        grid.attach(
            &gtk::Separator::builder()
                .margin_top(4)
                .margin_bottom(4)
                .build(),
            0,
            y,
            5,
            1,
        );
        grid.attach(
            &gtk::Label::builder()
                .label(say("telemetry.total", &[]))
                .xalign(0.0)
                .css_classes(["heading"])
                .margin_top(4)
                .margin_bottom(4)
                .build(),
            0,
            y + 1,
            1,
            1,
        );
        for (col, text) in [(2, &table.total_cpu), (4, &table.total_rss)] {
            grid.attach(
                &gtk::Label::builder()
                    .label(text.as_str())
                    .xalign(1.0)
                    .css_classes(["heading", "numeric"])
                    .build(),
                col,
                y + 1,
                1,
                1,
            );
        }
        frame.upcast()
    }
}

/// A year of tokens, a square a day, a column a week (Sunday at the top), today's the last; each as dark as its
/// day's share of the busiest day's, in the accent; none, faint. Its tooltip says the day's.
fn token_grid(days: Vec<tp::Day>) -> gtk::DrawingArea {
    const GAP: i32 = 3;
    let area = gtk::DrawingArea::builder()
        .hexpand(true)
        .has_tooltip(true)
        .margin_top(12)
        .margin_bottom(12)
        .margin_start(12)
        .margin_end(12)
        .content_height(7 * 14)
        .build();
    let most = days.iter().map(|d| d.tokens).fold(0.0, f64::max);
    let days = Rc::new(days);
    let weeks = tp::WEEKS as i32;
    let cell = move |width: i32| ((width - (weeks - 1) * GAP) / weeks).clamp(4, 14);
    let d = Rc::clone(&days);
    area.set_draw_func(move |area, cr, width, _| {
        let size = cell(width);
        let want = 7 * (size + GAP) - GAP;
        if area.content_height() != want {
            let area = area.clone();
            glib::idle_add_local_once(move || area.set_content_height(want));
        }
        let accent = adw::StyleManager::default().accent_color_rgba();
        let fg = area.color();
        let left = ((width - (weeks * size + (weeks - 1) * GAP)) / 2).max(0);
        for (i, day) in d.iter().enumerate() {
            let i = i as i32;
            let level = tp::level(day.tokens, most);
            if level > 0 {
                cr.set_source_rgba(
                    accent.red().into(),
                    accent.green().into(),
                    accent.blue().into(),
                    tp::level_alpha(level),
                );
            } else {
                cr.set_source_rgba(fg.red().into(), fg.green().into(), fg.blue().into(), 0.08);
            }
            let (x, y) = (left + i / 7 * (size + GAP), i % 7 * (size + GAP));
            cr.rectangle(x.into(), y.into(), size.into(), size.into());
            let _ = cr.fill();
        }
    });
    area.connect_query_tooltip(move |area, x, y, _, tooltip| {
        let width = area.width();
        let size = cell(width);
        let left = ((width - (weeks * size + (weeks - 1) * GAP)) / 2).max(0);
        if x < left {
            return false;
        }
        let (col, row) = ((x - left) / (size + GAP), y / (size + GAP));
        if !(0..weeks).contains(&col) || !(0..7).contains(&row) {
            return false;
        }
        match days.get((col * 7 + row) as usize) {
            Some(day) => {
                tooltip.set_text(Some(&day.tip));
                true
            }
            None => false,
        }
    });
    area
}

/// A process's line over the last ten minutes (ProcSpark).
fn spark(points: Vec<Option<(f64, f64)>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .width_request(tp::SPARK_W)
        .height_request(tp::SPARK_H)
        .valign(gtk::Align::Center)
        .css_classes(["proc-spark"])
        .build();
    area.set_draw_func(move |area, cr, w, h| {
        if points.iter().flatten().count() < 2 || w <= 2 {
            return;
        }
        let c = area.color();
        cr.set_source_rgba(c.red().into(), c.green().into(), c.blue().into(), 0.9);
        cr.set_line_width(1.5);
        let mut pen = false;
        for p in &points {
            match p {
                Some((x, y)) => {
                    let (px, py) = (
                        1.0 + f64::from(w - 2) * x,
                        f64::from(h) - 2.0 - f64::from(h - 4) * y,
                    );
                    if pen {
                        cr.line_to(px, py);
                    } else {
                        cr.move_to(px, py);
                        pen = true;
                    }
                }
                None => pen = false,
            }
        }
        let _ = cr.stroke();
    });
    area
}

/// A feature without what it needs (depsview.Missing): its icon, "<feature> needs <dep>", its command with Copy.
pub fn missing(dep: &Dep) -> gtk::Widget {
    let column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .halign(gtk::Align::Center)
        .valign(gtk::Align::Center)
        .margin_top(24)
        .margin_bottom(24)
        .margin_start(24)
        .margin_end(24)
        .css_classes(["dep-missing"])
        .build();
    column.append(
        &gtk::Image::builder()
            .icon_name("package-x-generic-symbolic")
            .pixel_size(32)
            .css_classes(["dim-label"])
            .build(),
    );
    column.append(
        &gtk::Label::builder()
            .label(deps_page::title(dep, "telemetry.line_profiling"))
            .wrap(true)
            .justify(gtk::Justification::Center)
            .css_classes(["title-3"])
            .build(),
    );
    if let Some(fix) = dep.fix.as_ref().and_then(Option::as_deref) {
        let line = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::Center)
            .css_classes(["dep-fix"])
            .build();
        line.append(
            &gtk::Label::builder()
                .label(fix)
                .selectable(true)
                .css_classes(["mono"])
                .wrap(true)
                .build(),
        );
        let copy = gtk::Button::builder()
            .icon_name("edit-copy-symbolic")
            .css_classes(["flat"])
            .valign(gtk::Align::Center)
            .build();
        let fix = fix.to_owned();
        copy.connect_clicked(move |b| b.clipboard().set_text(&fix));
        line.append(&copy);
        column.append(&line);
    }
    gtk::ListBoxRow::builder()
        .activatable(false)
        .child(&column)
        .build()
        .upcast()
}
