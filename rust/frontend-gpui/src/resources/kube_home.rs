//! ☰ → Kubernetes' Home (kubehome.KubeHome, GTK's resources::kube_home): the whole stack's CPU and memory as the host
//! adds them up (kube's summary): a card each with Requested, Used and Limits as bars against what the nodes can give
//! pods (allocatable), and how they went (a history line, its values on hover); then the same by namespace, and by
//! node on a cluster of more than one, each a table sorted by any column, the first few shown and the rest added up in
//! an "Other (n)" row.

use std::{cell::Cell, rc::Rc};

use client_core::{
    copy::say,
    kube_view,
    wire::types::{KubeSample, KubeShare, KubeShareColumn, KubeShareColumnKind, KubeSummary, KubeUse},
};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, Hsla, InteractiveElement, IntoElement, MouseMoveEvent, ParentElement, PathBuilder, Pixels,
    StatefulInteractiveElement, Styled, canvas, div, point, prelude::FluentBuilder, px, relative,
};
use gpui_kit::ActiveTheme;

use super::ResourcesHost;
use super::{KubeOps, ResCore};

const MEASURES: [&str; 3] = ["requested", "used", "limits"];

/// Home's state: its samples so far and whose (host, context, namespaces: another's is read whole), the summary
/// shown, each table's sort, each card's history scale and the sample hovered.
#[derive(Default)]
pub struct HomeState {
    pub key: Option<(Option<String>, String, Option<Vec<String>>)>,
    pub history: Vec<KubeSample>,
    pub summary: Option<KubeSummary>,
    /// The next read is Refresh's: read now, not from the host's last.
    pub fresh: bool,
    /// The namespaces' and nodes' tables: the column sorted by, descending; and the columns it was for.
    sorts: [Option<(usize, bool)>; 2],
    sorted_titles: [Vec<String>; 2],
    /// Each card's history line scaled to allocatable (once it's reached it).
    full: [bool; 2],
    /// The card whose history's hovered, and where (0..1 across it).
    hover: Option<(usize, f32)>,
}

fn num(n: &Option<serde_json::Number>) -> Option<f64> {
    n.as_ref().and_then(serde_json::Number::as_f64)
}

fn num2(n: &Option<Option<serde_json::Number>>) -> Option<f64> {
    n.as_ref().and_then(|n| n.as_ref()).and_then(serde_json::Number::as_f64)
}

impl HomeState {
    /// A summary come in, with the history as the view keeps it: each table's sort kept unless its columns changed.
    pub fn show(&mut self, summary: KubeSummary, history: Vec<KubeSample>) {
        let sorted_by = summary.sorted_by.as_ref().and_then(|n| n.as_i64()).map(|n| n as usize);
        for (i, columns) in [summary.namespace_columns.as_deref(), summary.node_columns.as_deref()].into_iter().enumerate() {
            let titles: Vec<String> = columns.unwrap_or_default().iter().map(|c| c.title.clone()).collect();
            if titles != self.sorted_titles[i] {
                self.sorts[i] = sorted_by.map(|c| (c, true));
                self.sorted_titles[i] = titles;
            }
        }
        self.history = history;
        self.summary = Some(summary);
    }

    /// Its history no longer hovered (another page shown: its leaving isn't heard).
    pub fn clear_hover(&mut self) {
        self.hover = None;
    }

    /// Another cluster's (or namespaces'): nothing of the last kept.
    pub fn forget(&mut self) {
        self.hover = None;
        self.key = None;
        self.history.clear();
        self.summary = None;
    }
}

pub trait KubeHomeOps: ResCore {
    /// Home, in the table's place.
    fn kube_home(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let q = self.res_query(super::Which::Kube, cx);
        let Some(k) = self.views().kube.as_ref() else { return div().into_any_element() };
        let Some(summary) = k.home.summary.clone() else { return div().into_any_element() };
        let minutes = summary.minutes.as_ref().and_then(|n| n.as_i64()).unwrap_or(0) as f64;
        let every = summary.every.as_ref().and_then(|n| n.as_i64()).unwrap_or(0) as f64;
        let points = |cpu: bool| -> Vec<(f64, Option<f64>, Option<f64>)> {
            k.home
                .history
                .iter()
                .map(|s| {
                    let at = num(&s.at).unwrap_or(0.);
                    if cpu { (at, num2(&s.cpu_used), num(&s.cpu_requests)) } else { (at, num2(&s.memory_used), num(&s.memory_requests)) }
                })
                .collect()
        };
        let empty = KubeUse { title: None, requests: None, used: None, limits: None, allocatable: None, cells: None, shares: None };
        let (cpu, memory) = (summary.cpu.clone().unwrap_or(empty.clone()), summary.memory.clone().unwrap_or(empty));
        let (cpu_points, memory_points) = (points(true), points(false));
        let shown = summary.shown.as_ref().and_then(|n| n.as_i64()).filter(|n| *n > 0).unwrap_or(10) as usize;
        let metrics = summary.metrics == Some(true);
        let nodes = summary.nodes.clone().unwrap_or_default();
        let cards = div()
            .flex()
            .flex_wrap()
            .gap(px(18.))
            .child(self.home_card(0, &cpu, cpu_points, minutes, every, false, cx))
            .child(self.home_card(1, &memory, memory_points, minutes, every, true, cx));
        let namespaces = self.home_shares(0, summary.namespace_columns.clone().unwrap_or_default(), summary.namespaces.clone().unwrap_or_default(), shown, metrics, &q, cx);
        // (as the Nodes page: one node's is the stack's own)
        let nodes = (nodes.len() > 1).then(|| self.home_shares(1, summary.node_columns.clone().unwrap_or_default(), nodes, shown, metrics, &q, cx));
        div()
            .id("kube-home")
            .size_full()
            .overflow_y_scroll()
            .child(div().flex().flex_col().px(px(22.)).py(px(18.)).child(cards).child(namespaces).children(nodes))
            .into_any_element()
    }

    /// One resource's totals: its name, allocatable, then Requested, Used and Limits each a bar, its amount and its
    /// share of allocatable; past allocatable, how far the most over is; how it went under them.
    #[allow(clippy::too_many_arguments)]
    fn home_card(&mut self, n: usize, using: &KubeUse, samples: Vec<(f64, Option<f64>, Option<f64>)>, minutes: f64, every: f64, memory: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let cells = using.cells.clone().unwrap_or_default();
        let shares = using.shares.clone().unwrap_or_default();
        let alloc = num2(&using.allocatable);
        let values = [num(&using.requests), num2(&using.used), num2(&using.limits)];
        let scale = values.iter().flatten().fold(alloc.unwrap_or(0.), |a, b| a.max(*b));
        let scale = if scale > 0. { scale } else { 1. };
        let accent = theme.primary;
        let colours = [accent, theme.success, theme.foreground.opacity(0.45)];
        let mut grid = div().flex().flex_col().gap(px(7.));
        for (i, key) in MEASURES.iter().enumerate() {
            let tip = say(&format!("kube.{key}_tip"), &[]);
            let bar = alloc.filter(|a| *a > 0.).map(|a| bar(values[i].unwrap_or(0.), a, scale, colours[i], theme.warning, theme.foreground));
            grid = grid.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(div().id(("kube-measure", n * 3 + i)).w(px(84.)).flex_shrink_0().child(say(&format!("kube.{key}"), &[])).tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)))
                    .child(div().flex_1().min_w_0().children(bar))
                    .child(div().w(px(80.)).flex_shrink_0().text_right().child(cells.get(i).cloned().unwrap_or_default()))
                    .child(div().w(px(46.)).flex_shrink_0().text_right().text_color(theme.muted_foreground).child(shares.get(i).cloned().unwrap_or_default())),
            );
        }
        // (under 5% over: no "1.0×")
        let over = alloc.filter(|a| *a > 0.).and_then(|a| values.iter().enumerate().filter_map(|(i, v)| v.filter(|v| *v >= a * 1.05).map(|v| (v, i))).max_by(|x, y| x.0.total_cmp(&y.0)).map(|(v, i)| (v / a, i)));
        let over = over.map(|(times, i)| say("kube.over_allocatable", &[("what", say(&format!("kube.{}", MEASURES[i]), &[]).into()), ("times", format!("{times:.1}").into())]));
        let allocatable = cells.get(3).cloned().unwrap_or_default();
        let spark = self.home_spark(n, samples, minutes, every, alloc, values[2], memory, cx);
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .flex_1()
            .min_w(px(320.))
            .p(px(14.))
            .rounded(px(10.))
            .bg(theme.foreground.opacity(0.04))
            .child(
                div()
                    .flex()
                    .items_center()
                    .mb(px(4.))
                    .child(div().flex_1().font_weight(FontWeight::BOLD).child(using.title.clone().unwrap_or_default()))
                    .child(
                        div()
                            .id(("kube-alloc", n))
                            .text_color(theme.muted_foreground)
                            .child(allocatable)
                            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("kube.allocatable_tip", &[])).build(window, cx)),
                    ),
            )
            .child(grid)
            .children(over.map(|o| div().mt(px(2.)).text_color(theme.warning).child(o)))
            .child(spark)
            .into_any_element()
    }

    /// How a resource went: used, a line in the text's colour, and requested, dashed in the accent, across the last
    /// `minutes`; allocatable and limits dashed across while in view. Hovered: the nearest sample's values.
    #[allow(clippy::too_many_arguments)]
    fn home_spark(&mut self, n: usize, samples: Vec<(f64, Option<f64>, Option<f64>)>, minutes: f64, every: f64, allocatable: Option<f64>, limits: Option<f64>, memory: bool, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let minutes = if minutes > 0. { minutes } else { 30. };
        let every = if every > 0. { every } else { 10. };
        let value = |s: &(f64, Option<f64>, Option<f64>), i: usize| if i == 1 { s.1 } else { s.2 };
        let lines: Vec<usize> = [2usize, 1].into_iter().filter(|&i| samples.iter().filter(|s| value(s, i).is_some()).count() >= 2).collect();
        let peak = samples.iter().flat_map(|s| lines.iter().filter_map(move |&i| value(s, i))).fold(0., f64::max);
        let Some(k) = self.views_mut().kube.as_mut() else { return div().into_any_element() };
        let (top, full) = kube_view::spark_top(peak, allocatable, k.home.full[n]);
        k.home.full[n] = full;
        let last = samples.last().map_or(0., |s| s.0);
        let fmt = move |v: Option<f64>| if memory { kube_view::fmt_bytes(v) } else { kube_view::fmt_cores(v) };
        // (the sample nearest where it's hovered, within two samples' time)
        let hovered = k.home.hover.filter(|(c, _)| *c == n).and_then(|(_, at)| {
            let t = last - 60. * minutes * (1. - f64::from(at));
            samples
                .iter()
                .enumerate()
                .filter(|(_, s)| lines.iter().any(|&i| value(s, i).is_some()))
                .min_by(|a, b| (a.1.0 - t).abs().total_cmp(&(b.1.0 - t).abs()))
                .filter(|(_, s)| (s.0 - t).abs() <= 2. * every)
                .map(|(i, _)| i)
        });
        let words = match hovered.and_then(|i| samples.get(i)) {
            Some(s) => format!(
                "{}  ·  {} {}  ·  {} {}  ·  {} {}  ·  {} {}",
                kube_view::clock(s.0),
                say("kube.used", &[]),
                fmt(s.1),
                say("kube.requested", &[]),
                fmt(s.2),
                say("kube.limits", &[]),
                fmt(limits),
                say("kube.allocatable", &[]),
                fmt(allocatable)
            ),
            None => String::new(),
        };
        let fg = theme.foreground;
        let accent = theme.primary;
        let bounds: Rc<Cell<Option<Bounds<Pixels>>>> = Rc::new(Cell::new(None));
        let (b_paint, b_move) = (Rc::clone(&bounds), Rc::clone(&bounds));
        let general = say("kube.history_tip", &[("minutes", (minutes as i64).into())]);
        let drawing = canvas(
            move |b, _, _| b_paint.set(Some(b)),
            move |b, _, window, _| {
                if lines.is_empty() || b.size.width <= px(2.) {
                    return;
                }
                let (w, h) = (f64::from(b.size.width), f64::from(b.size.height));
                let x = |at: f64| b.origin.x + px((1. + (w - 2.) * (1. - (last - at) / (60. * minutes))) as f32);
                let y = |v: f64| b.origin.y + px((h - 2. - (h - 4.) * v / top) as f32);
                for (v, alpha, dash, width) in [(allocatable, 0.6, [4., 3.], 1.2), (limits, 0.45, [6., 3.], 1.5)] {
                    if let Some(v) = v.filter(|v| *v > 0. && *v <= top) {
                        let mut p = PathBuilder::stroke(px(width)).dash_array(&[px(dash[0]), px(dash[1])]);
                        p.move_to(point(b.origin.x + px(1.), y(v)));
                        p.line_to(point(b.origin.x + b.size.width - px(1.), y(v)));
                        if let Ok(path) = p.build() {
                            window.paint_path(path, fg.opacity(alpha));
                        }
                    }
                }
                for &i in &lines {
                    let mut p = PathBuilder::stroke(px(1.5));
                    if i == 2 {
                        p = p.dash_array(&[px(3.), px(3.)]);
                    }
                    let mut before: Option<f64> = None;
                    for s in &samples {
                        let Some(v) = value(s, i) else {
                            before = None;
                            continue;
                        };
                        if before.is_some_and(|t| s.0 - t <= 2. * every) {
                            p.line_to(point(x(s.0), y(v)));
                        } else {
                            p.move_to(point(x(s.0), y(v)));
                        }
                        before = Some(s.0);
                    }
                    if let Ok(path) = p.build() {
                        window.paint_path(path, if i == 2 { accent } else { fg }.opacity(0.9));
                    }
                }
                if let Some(s) = hovered.and_then(|i| samples.get(i)) {
                    let mut p = PathBuilder::stroke(px(1.));
                    p.move_to(point(x(s.0), b.origin.y));
                    p.line_to(point(x(s.0), b.origin.y + b.size.height));
                    if let Ok(path) = p.build() {
                        window.paint_path(path, fg.opacity(0.35));
                    }
                    for &i in &lines {
                        if let Some(v) = value(s, i) {
                            let c = if i == 2 { accent } else { fg };
                            window.paint_quad(gpui::fill(Bounds::centered_at(point(x(s.0), y(v)), gpui::size(px(5.), px(5.))), c).corner_radii(px(2.5)));
                        }
                    }
                }
            },
        )
        .size_full();
        let entity = cx.entity().downgrade();
        let leave = cx.entity().downgrade();
        div()
            .id(("kube-spark", n))
            .relative()
            .h(px(48.))
            .mt(px(6.))
            .child(drawing)
            .when(!words.is_empty(), |el| {
                el.child(div().absolute().top(px(-18.)).left_0().right_0().truncate().text_size(px(11.)).text_color(theme.muted_foreground).child(words))
            })
            .when(hovered.is_none(), |el| el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(general.clone()).build(window, cx)))
            .on_mouse_move(move |e: &MouseMoveEvent, _, cx| {
                let Some(b) = b_move.get() else { return };
                let at = (f32::from(e.position.x - b.origin.x) / f32::from(b.size.width).max(1.)).clamp(0., 1.);
                let _ = entity.update(cx, |this, cx| {
                    if let Some(k) = this.views_mut().kube.as_mut() {
                        k.home.hover = Some((n, at));
                    }
                    cx.notify();
                });
            })
            .on_hover(move |on, _, cx| {
                if !*on {
                    let _ = leave.update(cx, |this, cx| {
                        if let Some(k) = this.views_mut().kube.as_mut() {
                            k.home.hover = None;
                        }
                        cx.notify();
                    });
                }
            })
            .into_any_element()
    }

    /// A table of namespaces' or nodes' parts: its columns' titles each sorting by it (again: the other way), the
    /// first `shown` rows as sorted and the rest added up in "Other (n)". A namespace's name is a link: only its objects.
    #[allow(clippy::too_many_arguments)]
    fn home_shares(&mut self, n: usize, columns: Vec<KubeShareColumn>, shares: Vec<KubeShare>, shown: usize, metrics: bool, q: &str, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let Some(k) = self.views().kube.as_ref() else { return div().into_any_element() };
        let sort = k.home.sorts[n];
        let mut rows: Vec<KubeShare> = shares.into_iter().filter(|r| q.is_empty() || r.cells.iter().flatten().any(|c| c.to_lowercase().contains(q))).collect();
        if let Some((col, desc)) = sort {
            rows = kube_view::share_order(rows, col, desc);
        }
        let mut other = false;
        if rows.len() > shown + 1 {
            let rest = rows.split_off(shown);
            rows.push(kube_view::shares_other(&columns, &rest, &say("kube.other", &[("n", (rest.len() as i64).into())]), metrics));
            other = true;
        }
        // (a column each its width, the name's at least; wider than there's room: scrolled sideways)
        let cell = |i: usize| {
            let d = div().px(px(8.)).py(px(3.)).whitespace_nowrap();
            if i == 0 { d.flex_1().min_w(px(180.)) } else { d.w(px(124.)).flex_shrink_0().text_right() }
        };
        let width = 180. + 124. * columns.len().saturating_sub(1) as f32;
        let mut head = div().flex().items_center().mt(px(18.)).bg(theme.table_head).text_color(theme.table_head_foreground).rounded(px(6.)).text_size(px(12.)).font_weight(FontWeight::BOLD);
        for (i, c) in columns.iter().enumerate() {
            let name_col = c.kind == KubeShareColumnKind::Name;
            let arrow = sort.filter(|(s, _)| *s == i).map(|(_, desc)| if desc { "adwaita/go-down-symbolic.svg" } else { "adwaita/go-up-symbolic.svg" });
            head = head.child(
                cell(i)
                    .id(("kube-share-col", n * 100 + i))
                    .flex()
                    .items_center()
                    .gap(px(3.))
                    .when(i > 0, |el| el.justify_end())
                    .cursor_pointer()
                    .child(c.title.clone())
                    .children(arrow.map(|a| gpui::svg().path(a).size(px(10.)).text_color(theme.muted_foreground)))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Some(k) = this.views_mut().kube.as_mut() {
                            k.home.sorts[n] = match k.home.sorts[n] {
                                Some((c, desc)) if c == i => Some((i, !desc)),
                                _ => Some((i, !name_col)),
                            };
                        }
                        cx.notify();
                    })),
            );
        }
        let mut table = div().flex().flex_col().min_w(px(width)).child(head);
        let last = rows.len();
        for (r, share) in rows.into_iter().enumerate() {
            let is_other = other && r + 1 == last;
            let mut line = div().flex().items_center().border_b_1().border_color(theme.border.opacity(0.4));
            for (i, text) in share.cells.iter().flatten().enumerate() {
                let c = cell(i);
                line = line.child(if i == 0 && n == 0 && !is_other {
                    let ns = share.name.clone().unwrap_or_default();
                    let tip = say("kube.only_namespace", &[("namespace", text.as_str().into())]);
                    c.id(("kube-share-ns", r))
                        .text_color(theme.link)
                        .cursor_pointer()
                        .hover(|s| s.underline())
                        .child(text.clone())
                        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        .on_click(cx.listener(move |this, _, _, cx| this.kube_set_namespace(Some(ns.clone()), cx)))
                        .into_any_element()
                } else {
                    c.when(is_other && i == 0, |el| el.text_color(theme.muted_foreground)).child(text.clone()).into_any_element()
                });
            }
            table = table.child(line);
        }
        div().id(("kube-shares", n)).w_full().overflow_x_scroll().child(table).into_any_element()
    }
}

impl<H: ResourcesHost> KubeHomeOps for H {}

/// A measure's bar: its track the card's scale (the most of allocatable and the measures); the measure filled in its
/// colour up to allocatable, any part past it orange, a tick at allocatable when the scale goes past it.
fn bar(value: f64, alloc: f64, scale: f64, colour: Hsla, over: Hsla, fg: Hsla) -> AnyElement {
    let within = (value.min(alloc) / scale) as f32;
    let past = ((value - alloc).max(0.) / scale) as f32;
    let tick = (scale > alloc * 1.001).then_some((alloc / scale) as f32);
    div()
        .relative()
        .h(px(16.))
        .flex()
        .items_center()
        .child(
            div()
                .relative()
                .w_full()
                .h(px(10.))
                .rounded_full()
                .bg(fg.opacity(0.1))
                .overflow_hidden()
                .when(within > 0., |el| el.child(div().absolute().left_0().top_0().h_full().w(relative(within)).bg(colour)))
                .when(past > 0., |el| el.child(div().absolute().left(relative(within)).top_0().h_full().w(relative(past)).bg(over))),
        )
        .children(tick.map(|t| div().absolute().left(relative(t)).top(px(0.)).w(px(2.)).h(px(16.)).bg(fg.opacity(0.75))))
        .into_any_element()
}
