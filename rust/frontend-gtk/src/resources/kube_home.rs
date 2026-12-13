//! ☰ → Kubernetes' Home (kubehome.KubeHome): the whole stack's CPU and memory as the host adds them up (kube's
//! summary): a card each with Requested, Used and Limits as bars against what the nodes can give pods (allocatable),
//! and how they went (a history line); then the same by namespace, and by node on a cluster of more than one, each a
//! table sorted by any column, the first few shown and the rest added up in an "Other (n)" row.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use gtk::{gdk, prelude::*};
use gtk4 as gtk;

use client_core::{
    copy::say,
    kube_view,
    wire::types::{KubeSample, KubeShare, KubeShareColumn, KubeShareColumnKind, KubeSummary, KubeUse},
};

const MEASURES: [&str; 3] = ["requested", "used", "limits"];

fn num(n: &Option<serde_json::Number>) -> Option<f64> {
    n.as_ref().and_then(serde_json::Number::as_f64)
}

fn num2(n: &Option<Option<serde_json::Number>>) -> Option<f64> {
    n.as_ref().and_then(|n| n.as_ref()).and_then(serde_json::Number::as_f64)
}

fn named(widget: &impl IsA<gtk::Widget>, name: &str) -> gdk::RGBA {
    #[allow(deprecated)]
    widget.as_ref().style_context().lookup_color(name).unwrap_or_else(|| widget.as_ref().color())
}

/// A measure's bar: its track the card's scale (the most of allocatable and the measures); the measure filled in its
/// colour up to allocatable, any part past it orange, a tick at allocatable when the scale goes past it.
struct Bar {
    area: gtk::DrawingArea,
    shown: Rc<Cell<(f64, f64, f64)>>,
}

impl Bar {
    fn new(measure: &'static str) -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(16).valign(gtk::Align::Center).build();
        let shown: Rc<Cell<(f64, f64, f64)>> = Rc::new(Cell::new((0., 0., 1.)));
        let s = Rc::clone(&shown);
        area.set_draw_func(move |area, cr, w, h| {
            let (value, alloc, scale) = s.get();
            let (w, h) = (f64::from(w), f64::from(h));
            let fg = area.color();
            let bar_h = 10.;
            let y = (h - bar_h) / 2.;
            let round = |cr: &gtk::cairo::Context, x: f64, width: f64, left: bool, right: bool| {
                let r = (bar_h / 2.).min(width / 2.);
                cr.new_sub_path();
                if right {
                    cr.arc(x + width - r, y + r, r, -std::f64::consts::FRAC_PI_2, std::f64::consts::FRAC_PI_2);
                } else {
                    cr.move_to(x + width, y);
                    cr.line_to(x + width, y + bar_h);
                }
                if left {
                    cr.arc(x + r, y + r, r, std::f64::consts::FRAC_PI_2, 1.5 * std::f64::consts::PI);
                } else {
                    cr.line_to(x, y + bar_h);
                    cr.line_to(x, y);
                }
                cr.close_path();
            };
            cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), 0.1);
            round(cr, 0., w, true, true);
            let _ = cr.fill();
            let colour = match measure {
                "requested" => crate::widgets::accent_rgba(area),
                "used" => named(area, "success_color"),
                _ => {
                    let mut c = fg;
                    c.set_alpha(fg.alpha() * 0.45);
                    c
                }
            };
            let within = value.min(alloc) * w / scale;
            let past = value > alloc;
            if within > 0. {
                cr.set_source_rgba(f64::from(colour.red()), f64::from(colour.green()), f64::from(colour.blue()), f64::from(colour.alpha()));
                round(cr, 0., within.max(2.), true, !past);
                let _ = cr.fill();
            }
            if past {
                let over = named(area, "warning_color");
                cr.set_source_rgba(f64::from(over.red()), f64::from(over.green()), f64::from(over.blue()), 1.);
                round(cr, within, ((value - alloc) * w / scale).max(2.), within <= 0., true);
                let _ = cr.fill();
            }
            if scale > alloc * 1.001 {
                cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), 0.75);
                cr.rectangle(alloc * w / scale - 1., y - 3., 2., bar_h + 6.);
                let _ = cr.fill();
            }
        });
        Self { area, shown }
    }

    fn set(&self, value: f64, alloc: f64, scale: f64) {
        self.shown.set((value, alloc, if scale > 0. { scale } else { 1. }));
        self.area.queue_draw();
    }
}

/// How a resource went: used, a line in the used bar's colour, and requested, dashed in the accent, across the last
/// `minutes`; allocatable and limits dashed across while in view. Hovered: the nearest sample's values.
struct Spark {
    area: gtk::DrawingArea,
    data: Rc<RefCell<SparkData>>,
}

#[derive(Default)]
struct SparkData {
    samples: Vec<(f64, Option<f64>, Option<f64>)>,
    minutes: f64,
    every: f64,
    allocatable: Option<f64>,
    limits: Option<f64>,
    memory: bool,
    full: bool,
    hover: Option<usize>,
}

impl SparkData {
    fn fmt(&self, n: Option<f64>) -> String {
        if self.memory { kube_view::fmt_bytes(n) } else { kube_view::fmt_cores(n) }
    }

    fn lines(&self) -> Vec<usize> {
        [2, 1].into_iter().filter(|&i| self.samples.iter().filter(|s| if i == 1 { s.1.is_some() } else { s.2.is_some() }).count() >= 2).collect()
    }

    fn value(s: &(f64, Option<f64>, Option<f64>), i: usize) -> Option<f64> {
        if i == 1 { s.1 } else { s.2 }
    }

    fn x(&self, at: f64, w: f64) -> f64 {
        let last = self.samples.last().map_or(0., |s| s.0);
        1. + (w - 2.) * (1. - (last - at) / (60. * self.minutes))
    }
}

impl Spark {
    fn new() -> Self {
        let area = gtk::DrawingArea::builder().hexpand(true).content_height(48).margin_top(6).has_tooltip(true).css_classes(["kube-spark"]).build();
        let data = Rc::new(RefCell::new(SparkData { minutes: 30., every: 10., ..SparkData::default() }));
        let d = Rc::clone(&data);
        area.set_draw_func(move |area, cr, w, h| {
            let mut d = d.borrow_mut();
            let (w, h) = (f64::from(w), f64::from(h));
            let lines = d.lines();
            if lines.is_empty() || w <= 0. {
                return;
            }
            let peak = d.samples.iter().flat_map(|s| lines.iter().filter_map(|&i| SparkData::value(s, i))).fold(0., f64::max);
            let (top, full) = kube_view::spark_top(peak, d.allocatable, d.full);
            d.full = full;
            let y = |v: f64| h - 2. - (h - 4.) * v / top;
            let fg = area.parent().map_or_else(|| area.color(), |p| p.color());
            for (value, alpha, dash, width) in [(d.allocatable, 0.6, [4., 3.], 1.2), (d.limits, 0.45, [6., 3.], 1.5)] {
                if let Some(v) = value.filter(|v| *v > 0. && *v <= top) {
                    cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), alpha);
                    cr.set_line_width(width);
                    cr.set_dash(&dash, 0.);
                    cr.move_to(1., y(v));
                    cr.line_to(w - 1., y(v));
                    let _ = cr.stroke();
                }
            }
            for &i in &lines {
                let c = if i == 2 { crate::widgets::accent_rgba(area) } else { area.color() };
                cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), 0.9);
                cr.set_line_width(1.5);
                cr.set_dash(if i == 2 { &[3., 3.] } else { &[] }, 0.);
                let mut before: Option<f64> = None;
                for s in &d.samples {
                    let Some(v) = SparkData::value(s, i) else {
                        before = None;
                        continue;
                    };
                    let x = d.x(s.0, w);
                    if before.is_some_and(|b| s.0 - b <= 2. * d.every) {
                        cr.line_to(x, y(v));
                    } else {
                        cr.move_to(x, y(v));
                    }
                    before = Some(s.0);
                }
                let _ = cr.stroke();
            }
            if let Some(s) = d.hover.and_then(|i| d.samples.get(i)).copied() {
                let x = d.x(s.0, w);
                cr.set_dash(&[], 0.);
                cr.set_source_rgba(f64::from(fg.red()), f64::from(fg.green()), f64::from(fg.blue()), 0.35);
                cr.set_line_width(1.);
                cr.move_to(x, 0.);
                cr.line_to(x, h);
                let _ = cr.stroke();
                for &i in &lines {
                    if let Some(v) = SparkData::value(&s, i) {
                        let c = if i == 2 { crate::widgets::accent_rgba(area) } else { area.color() };
                        cr.set_source_rgba(f64::from(c.red()), f64::from(c.green()), f64::from(c.blue()), 1.);
                        cr.arc(x, y(v), 2.5, 0., std::f64::consts::TAU);
                        let _ = cr.fill();
                    }
                }
            }
        });
        let d = Rc::clone(&data);
        area.connect_query_tooltip(move |area, x, _, _, tooltip| {
            let mut d = d.borrow_mut();
            let w = f64::from(area.width());
            let lines = d.lines();
            let general = say("kube.history_tip", &[("minutes", (d.minutes as i64).into())]);
            let last = d.samples.last().map_or(0., |s| s.0);
            let at = last - 60. * d.minutes * (1. - (f64::from(x) - 1.) / (w - 2.));
            let near = d
                .samples
                .iter()
                .enumerate()
                .filter(|(_, s)| lines.iter().any(|&i| SparkData::value(s, i).is_some()))
                .min_by(|a, b| (a.1.0 - at).abs().total_cmp(&(b.1.0 - at).abs()))
                .map(|(i, s)| (i, *s));
            let hit = near.filter(|(_, s)| !lines.is_empty() && w > 2. && (s.0 - at).abs() <= 2. * d.every);
            let was = d.hover;
            match hit {
                None => {
                    d.hover = None;
                    tooltip.set_text(Some(&general));
                }
                Some((i, s)) => {
                    d.hover = Some(i);
                    let when = kube_view::clock(s.0);
                    tooltip.set_text(Some(&format!(
                        "{when}\n{}  {}\n{}  {}\n{}  {}\n{}  {}",
                        say("kube.used", &[]),
                        d.fmt(s.1),
                        say("kube.requested", &[]),
                        d.fmt(s.2),
                        say("kube.limits", &[]),
                        d.fmt(d.limits),
                        say("kube.allocatable", &[]),
                        d.fmt(d.allocatable)
                    )));
                }
            }
            if was != d.hover {
                area.queue_draw();
            }
            true
        });
        let motion = gtk::EventControllerMotion::new();
        let (d, a) = (Rc::clone(&data), area.downgrade());
        motion.connect_leave(move |_| {
            d.borrow_mut().hover = None;
            if let Some(a) = a.upgrade() {
                a.queue_draw();
            }
        });
        area.add_controller(motion);
        Self { area, data }
    }
}

/// One resource's totals: its name, allocatable, then Requested, Used and Limits each a bar, its amount and its share
/// of allocatable; past allocatable, how far the most over is; how it went under them.
struct Card {
    root: gtk::Box,
    title: gtk::Label,
    allocatable: gtk::Label,
    bars: Vec<Bar>,
    amounts: Vec<gtk::Label>,
    shares: Vec<gtk::Label>,
    over: gtk::Label,
    spark: Spark,
}

impl Card {
    fn new() -> Self {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).hexpand(true).css_classes(["kube-home-card"]).build();
        let head = gtk::Box::builder().spacing(8).margin_bottom(4).build();
        let title = gtk::Label::builder().xalign(0.).hexpand(true).css_classes(["heading"]).build();
        let allocatable = gtk::Label::builder().xalign(1.).tooltip_text(say("kube.allocatable_tip", &[])).css_classes(["dim-label"]).build();
        head.append(&title);
        head.append(&allocatable);
        root.append(&head);
        let grid = gtk::Grid::builder().column_spacing(10).row_spacing(7).build();
        let (mut bars, mut amounts, mut shares) = (Vec::new(), Vec::new(), Vec::new());
        for (i, key) in MEASURES.iter().enumerate() {
            let i = i as i32;
            grid.attach(&gtk::Label::builder().label(say(&format!("kube.{key}"), &[])).xalign(0.).tooltip_text(say(&format!("kube.{key}_tip"), &[])).build(), 0, i, 1, 1);
            let bar = Bar::new(key);
            grid.attach(&bar.area, 1, i, 1, 1);
            let amount = gtk::Label::builder().xalign(1.).width_chars(9).css_classes(["numeric"]).build();
            grid.attach(&amount, 2, i, 1, 1);
            let share = gtk::Label::builder().xalign(1.).width_chars(5).css_classes(["numeric", "dim-label"]).build();
            grid.attach(&share, 3, i, 1, 1);
            bars.push(bar);
            amounts.push(amount);
            shares.push(share);
        }
        root.append(&grid);
        let over = gtk::Label::builder().xalign(0.).visible(false).margin_top(2).css_classes(["kube-warn"]).build();
        root.append(&over);
        let spark = Spark::new();
        root.append(&spark.area);
        Self { root, title, allocatable, bars, amounts, shares, over, spark }
    }

    fn show(&self, using: &KubeUse, samples: Vec<(f64, Option<f64>, Option<f64>)>, minutes: f64, every: f64, memory: bool) {
        self.title.set_label(using.title.as_deref().unwrap_or(""));
        let cells = using.cells.clone().unwrap_or_default();
        let shares = using.shares.clone().unwrap_or_default();
        self.allocatable.set_label(cells.get(3).map_or("", String::as_str));
        let alloc = num2(&using.allocatable);
        let values = [num(&using.requests), num2(&using.used), num2(&using.limits)];
        let scale = values.iter().flatten().fold(alloc.unwrap_or(0.), |a, b| a.max(*b));
        for (i, v) in values.iter().enumerate() {
            self.bars[i].area.set_visible(alloc.is_some_and(|a| a > 0.));
            self.bars[i].set(v.unwrap_or(0.), alloc.unwrap_or(0.), scale);
            self.amounts[i].set_label(cells.get(i).map_or("", String::as_str));
            self.shares[i].set_label(shares.get(i).map_or("", String::as_str));
        }
        // (under 5% over: no "1.0×")
        let over = alloc.filter(|a| *a > 0.).and_then(|a| {
            values.iter().enumerate().filter_map(|(i, v)| v.filter(|v| *v >= a * 1.05).map(|v| (v, i))).max_by(|x, y| x.0.total_cmp(&y.0)).map(|(v, i)| (v / a, i))
        });
        self.over.set_visible(over.is_some());
        if let Some((times, i)) = over {
            self.over.set_label(&say("kube.over_allocatable", &[("what", say(&format!("kube.{}", MEASURES[i]), &[]).into()), ("times", format!("{times:.1}").into())]));
        }
        {
            let mut d = self.spark.data.borrow_mut();
            d.samples = samples;
            d.minutes = if minutes > 0. { minutes } else { 30. };
            d.every = if every > 0. { every } else { 10. };
            d.allocatable = alloc;
            d.limits = values[2];
            d.memory = memory;
            if d.hover.is_some_and(|h| h >= d.samples.len()) {
                d.hover = None;
            }
        }
        self.spark.area.queue_draw();
    }
}

/// A table of namespaces' or nodes' parts: its columns' titles each sorting by it (again: the other way), the first
/// `shown` rows as sorted and the rest added up in "Other (n)". A namespace's name is a link: only its objects.
struct Shares {
    root: gtk::ScrolledWindow,
    grid: gtk::Grid,
    state: RefCell<SharesState>,
    on_namespace: Option<Rc<dyn Fn(String)>>,
}

#[derive(Default)]
struct SharesState {
    columns: Vec<KubeShareColumn>,
    shares: Vec<KubeShare>,
    shown: usize,
    metrics: bool,
    text: String,
    sort: Option<(usize, bool)>,
}

impl Shares {
    fn new(on_namespace: Option<Rc<dyn Fn(String)>>) -> Rc<Self> {
        let grid = gtk::Grid::builder().column_spacing(22).row_spacing(6).margin_top(18).css_classes(["kube-home-table"]).build();
        let root = gtk::ScrolledWindow::builder().child(&grid).vscrollbar_policy(gtk::PolicyType::Never).propagate_natural_height(true).build();
        Rc::new(Self { root, grid, state: RefCell::new(SharesState { shown: 10, metrics: true, ..SharesState::default() }), on_namespace })
    }

    fn show(self: &Rc<Self>, columns: Vec<KubeShareColumn>, shares: Vec<KubeShare>, sorted_by: Option<usize>, shown: usize, metrics: bool) {
        {
            let mut s = self.state.borrow_mut();
            let titles = |c: &[KubeShareColumn]| c.iter().map(|c| c.title.clone()).collect::<Vec<_>>();
            if titles(&columns) != titles(&s.columns) {
                s.sort = sorted_by.map(|c| (c, true));
            }
            s.columns = columns;
            s.shares = shares;
            s.shown = shown;
            s.metrics = metrics;
        }
        self.lay();
    }

    fn refilter(self: &Rc<Self>, text: &str) {
        self.state.borrow_mut().text = text.to_owned();
        self.lay();
    }

    fn sort_by(self: &Rc<Self>, col: usize) {
        {
            let mut s = self.state.borrow_mut();
            s.sort = match s.sort {
                Some((c, desc)) if c == col => Some((col, !desc)),
                _ => Some((col, s.columns.get(col).is_none_or(|c| c.kind != KubeShareColumnKind::Name))),
            };
        }
        self.lay();
    }

    fn lay(self: &Rc<Self>) {
        while let Some(c) = self.grid.first_child() {
            self.grid.remove(&c);
        }
        let s = self.state.borrow();
        let q = s.text.trim().to_lowercase();
        let mut rows: Vec<KubeShare> = s.shares.iter().filter(|r| q.is_empty() || r.cells.iter().flatten().any(|c| c.to_lowercase().contains(&q))).cloned().collect();
        if let Some((col, desc)) = s.sort {
            rows = kube_view::share_order(rows, col, desc);
        }
        let mut other = false;
        if rows.len() > s.shown + 1 {
            let rest = rows.split_off(s.shown);
            rows.push(kube_view::shares_other(&s.columns, &rest, &say("kube.other", &[("n", (rest.len() as i64).into())]), s.metrics));
            other = true;
        }
        for (i, column) in s.columns.iter().enumerate() {
            let head = gtk::Box::builder().spacing(2).halign(if i == 0 { gtk::Align::Start } else { gtk::Align::End }).build();
            head.append(&gtk::Label::new(Some(&column.title)));
            if let Some((c, desc)) = s.sort
                && c == i
            {
                head.append(&gtk::Image::builder().icon_name(if desc { "pan-down-symbolic" } else { "pan-up-symbolic" }).pixel_size(10).build());
            }
            let button = gtk::Button::builder().child(&head).hexpand(i == 0).halign(gtk::Align::Fill).css_classes(["flat", "kube-home-head"]).build();
            let weak = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(t) = weak.upgrade() {
                    glib_idle(move || t.sort_by(i));
                }
            });
            self.grid.attach(&button, i as i32, 0, 1, 1);
        }
        let last = rows.len();
        for (r, share) in rows.into_iter().enumerate() {
            let is_other = other && r + 1 == last;
            for (i, text) in share.cells.iter().flatten().enumerate() {
                let cell: gtk::Widget = if i == 0 && !is_other && let Some(open) = &self.on_namespace {
                    let label = gtk::Label::builder().label(text).xalign(0.).build();
                    let button = gtk::Button::builder()
                        .child(&label)
                        .halign(gtk::Align::Start)
                        .tooltip_text(say("kube.only_namespace", &[("namespace", text.as_str().into())]))
                        .css_classes(["flat", "kube-link"])
                        .build();
                    let (open, ns) = (Rc::clone(open), share.name.clone().unwrap_or_default());
                    button.connect_clicked(move |_| open(ns.clone()));
                    button.upcast()
                } else {
                    let label = gtk::Label::builder().label(text).xalign(if i == 0 { 0. } else { 1. }).css_classes(["numeric"]).build();
                    if is_other && i == 0 {
                        label.add_css_class("dim-label");
                    }
                    label.upcast()
                };
                self.grid.attach(&cell, i as i32, r as i32 + 1, 1, 1);
            }
        }
    }
}

/// (a sort clicked: the grid laid out again once the click's done with its button)
fn glib_idle(f: impl FnOnce() + 'static) {
    gtk::glib::idle_add_local_once(f);
}

pub struct Home {
    pub root: gtk::ScrolledWindow,
    cpu: Card,
    memory: Card,
    namespaces: Rc<Shares>,
    nodes: Rc<Shares>,
    text: RefCell<String>,
}

impl Home {
    pub fn new(on_namespace: Rc<dyn Fn(String)>) -> Self {
        let root = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).hexpand(true).build();
        let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_start(22).margin_end(22).margin_top(18).margin_bottom(18).build();
        let cards = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .homogeneous(true)
            .max_children_per_line(2)
            .min_children_per_line(1)
            .column_spacing(18)
            .row_spacing(18)
            .build();
        let (cpu, memory) = (Card::new(), Card::new());
        for card in [&cpu, &memory] {
            cards.append(&card.root);
            if let Some(child) = card.root.parent() {
                child.set_focusable(false);
            }
        }
        column.append(&cards);
        let namespaces = Shares::new(Some(on_namespace));
        column.append(&namespaces.root);
        let nodes = Shares::new(None);
        column.append(&nodes.root);
        root.set_child(Some(&column));
        Self { root, cpu, memory, namespaces, nodes, text: RefCell::new(String::new()) }
    }

    /// The summary shown, with its history (as kept by the view: only the samples since are sent).
    pub fn show(&self, summary: &KubeSummary, history: &[KubeSample]) {
        let minutes = summary.minutes.as_ref().and_then(|n| n.as_i64()).unwrap_or(0) as f64;
        let every = summary.every.as_ref().and_then(|n| n.as_i64()).unwrap_or(0) as f64;
        let points = |cpu: bool| -> Vec<(f64, Option<f64>, Option<f64>)> {
            history
                .iter()
                .map(|s| {
                    let at = num(&s.at).unwrap_or(0.);
                    if cpu { (at, num2(&s.cpu_used), num(&s.cpu_requests)) } else { (at, num2(&s.memory_used), num(&s.memory_requests)) }
                })
                .collect()
        };
        let empty = KubeUse { title: None, requests: None, used: None, limits: None, allocatable: None, cells: None, shares: None };
        self.cpu.show(summary.cpu.as_ref().unwrap_or(&empty), points(true), minutes, every, false);
        self.memory.show(summary.memory.as_ref().unwrap_or(&empty), points(false), minutes, every, true);
        let sorted_by = summary.sorted_by.as_ref().and_then(|n| n.as_i64()).map(|n| n as usize);
        let shown = summary.shown.as_ref().and_then(|n| n.as_i64()).filter(|n| *n > 0).unwrap_or(10) as usize;
        let metrics = summary.metrics == Some(true);
        self.namespaces.show(summary.namespace_columns.clone().unwrap_or_default(), summary.namespaces.clone().unwrap_or_default(), sorted_by, shown, metrics);
        let nodes = summary.nodes.clone().unwrap_or_default();
        // (as the Nodes page: one node's is the stack's own)
        self.nodes.root.set_visible(nodes.len() > 1);
        self.nodes.show(summary.node_columns.clone().unwrap_or_default(), nodes, sorted_by, shown, metrics);
        let text = self.text.borrow().clone();
        self.namespaces.refilter(&text);
        self.nodes.refilter(&text);
    }

    pub fn refilter(&self, text: &str) {
        *self.text.borrow_mut() = text.to_owned();
        self.namespaces.refilter(text);
        self.nodes.refilter(text);
    }
}
