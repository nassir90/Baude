//! The log: a line a commit, its slice of the graph, its marks and title, and at the end how much it changed, who made
//! it and how long ago.

use std::sync::Arc;

use client_core::{
    copy::say,
    side_panel::git::{
        self as core, GitView, LogRow,
        lanes::{self, LaneRow},
        text::{self, Mark, RefKind},
    },
};
use gpui::{
    AnyElement, Bounds, Context, FontWeight, InteractiveElement, IntoElement, ListAlignment, ListOffset, ListState, ParentElement,
    PathBuilder, StatefulInteractiveElement, Styled, Window, canvas, div, list, point, prelude::FluentBuilder, px, size,
};

use super::{GitPage, Look, State, act, avatar, picture, tip_of};
use crate::{
    faces::hex,
    side_pages::widgets,
    ui::{flat, icon, row},
};

/// A commit's marks drawn before its title, at most (its tooltip has them all).
const MARKS: usize = 4;
/// The bar that says how much a commit changed.
const BAR: f32 = 28.;
/// A commit that fills it.
const BIG: f32 = 1000.;

pub fn log(page: &mut GitPage, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let log = page.state.view.log();
    let rows = lay_rows(&mut page.state, log);
    let around = div().flex_1().min_h_0();
    if page.state.log.rows.is_empty() {
        let none = !page.state.view.reading && page.state.view.is_repo();
        return around.when(none, |el| el.child(widgets::empty(say("git.no_commits", &[]), &look.theme))).into_any_element();
    }
    let (metrics, skin) = (look.metrics, look.skin.clone());
    let draw = cx.processor(move |page: &mut GitPage, n, _: &mut Window, cx| {
        let look = Look::new(&skin, metrics, page.width, cx);
        log_row(page, n, &look, cx)
    });
    // (the scrollbar's side is clear of every row's end)
    around.pl(px(4.)).pr(px((look.end - 10.).max(0.) + 4.)).child(list(rows, draw).size_full()).into_any_element()
}

/// The log's rows given to its list, where the same commit's at its top as was (what's new above it doesn't move what's
/// being read), or as the view wants it scrolled.
fn lay_rows(state: &mut State, log: Arc<core::Log>) -> ListState {
    let more = usize::from(state.view.more && state.view.is_repo());
    let count = log.rows.len() + more;
    let rows = state.rows.get_or_insert_with(|| ListState::new(0, ListAlignment::Top, px(400.))).clone();
    if !Arc::ptr_eq(&state.log, &log) || rows.item_count() != count {
        let top = rows.logical_scroll_top();
        let same = state.log.rows.get(top.item_ix).filter(|_| top.item_ix > 0 || top.offset_in_item > px(0.));
        let now = same.and_then(|was| {
            let at = |r: &LogRow| r.commit.sha == was.commit.sha;
            // (most often where it was)
            log.rows.get(top.item_ix).filter(|r| at(r)).map(|_| top.item_ix).or_else(|| log.rows.iter().position(at))
        });
        rows.reset(count);
        rows.scroll_to(ListOffset { item_ix: now.unwrap_or(0), offset_in_item: now.map_or(px(0.), |_| top.offset_in_item) });
        state.log = log;
    }
    if let Some(at) = state.view.scroll_wanted.take() {
        rows.scroll_to(ListOffset { item_ix: at.row.min(count), offset_in_item: px(at.into) });
    }
    if std::mem::take(&mut state.view.scroll_found) {
        let found = state.view.card.as_ref();
        if let Some(n) = found.and_then(|c| state.log.rows.iter().position(|r| r.commit.sha.starts_with(&c.sha))) {
            // (a few of the commits it came after shown above it)
            rows.scroll_to(ListOffset { item_ix: n.saturating_sub(3), offset_in_item: px(0.) });
        }
    }
    rows
}

/// The log's row n (after its last commit: Show more).
fn log_row(page: &mut GitPage, n: usize, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let log = Arc::clone(&page.state.log);
    let Some(r) = log.rows.get(n) else {
        let more = flat("git-more").label(say("git.show_more", &[])).on_click(act(cx, GitView::show_more));
        return div().w_full().flex().justify_center().pt(px(6.)).pb(px(10.)).child(more).into_any_element();
    };
    let view = &page.state.view;
    let sha = r.commit.sha.clone();
    let docked = view.card.as_ref().is_some_and(|c| !c.sha.is_empty() && sha.starts_with(&c.sha));
    let lit = view.hover.as_deref() == Some(sha.as_str());
    let (muted, small) = (theme.muted_foreground, look.metrics.caption);
    // (narrow, one mark at most: the branch's own before its pull request, whose pill is over the log)
    let marks: Vec<&Mark> = if look.wide {
        r.refs.iter().take(MARKS).collect()
    } else {
        r.refs.iter().find(|m| matches!(m, Mark::Ref { .. })).or(r.refs.first()).into_iter().collect()
    };
    let title = row()
        .flex_1()
        .min_w_0()
        .gap(px(5.))
        .when(r.dim, |el| el.opacity(0.6))
        .children(marks.into_iter().enumerate().map(|(i, m)| mark(m, n * 16 + i, look)))
        .children(r.number.clone().map(|n| div().flex_none().text_color(muted).child(n)))
        .child(div().flex_1().min_w_0().truncate().when(r.own, |el| el.font_weight(FontWeight::MEDIUM)).child(r.title.clone()));
    let made = r.made.is_some().then(|| icon("links/spark.svg").size(px(small)).text_color(look.chat));
    let merge = r.merge.then(|| {
        let (path, tip) = if r.opened {
            ("adwaita/pan-down-symbolic.svg", "git.hide_merged")
        } else {
            ("adwaita/pan-end-symbolic.svg", "git.show_merged")
        };
        let sha = sha.clone();
        let toggle = act(cx, move |view| view.toggle_merge(&sha));
        let hovered = theme.foreground.opacity(0.1);
        div()
            .id(("git-merge", n))
            .flex_none()
            .p(px(2.))
            .rounded(px(4.))
            .hover(move |el| el.bg(hovered))
            .tooltip(tip_of(say(tip, &[])))
            .child(icon(path).size(px(small)).text_color(muted))
            .on_click(move |e, window, cx| {
                cx.stop_propagation();
                toggle(e, window, cx);
            })
    });
    let face = (look.line * 0.72).round();
    let who = match picture(&mut page.state, &r.commit.email) {
        Some(picture) => avatar(&r.commit.author, Some(picture), face),
        None => {
            let initials = text::initials(&r.commit.author);
            div().text_size(px(small * 0.92)).font_weight(FontWeight::BOLD).text_color(muted).child(initials).into_any_element()
        }
    };
    let when = div().flex_none().w(px(small * 2.6)).flex().justify_end().text_size(px(small)).text_color(muted).child(r.when.clone());
    let hovered = look.hovered();
    let dock = act(cx, move |view| view.open_card(&sha));
    look.row(("git-row", n))
        .pl(px(0.))
        .gap(px(6.))
        .cursor_pointer()
        .map(|el| match () {
            () if docked => el.bg(look.picked()),
            () if lit => el.bg(theme.primary.opacity(0.1)),
            () => el.hover(move |el| el.bg(hovered)),
        })
        .tooltip(tip_of(r.tip.clone()))
        .child(lane(&r.lane, log.cols, look, r))
        .child(title)
        .children(made)
        .children(merge)
        .child(bar(r.commit.added, r.commit.removed, look))
        .child(div().flex_none().w(px(face + 2.)).flex().justify_center().child(who))
        .child(when)
        .on_click(dock)
        .into_any_element()
}

fn mark(mark: &Mark, id: usize, look: &Look) -> AnyElement {
    let theme = &look.theme;
    match mark {
        Mark::Pull { pull, tip } => look.pull(("git-row-pull", id), pull, tip.clone()).into_any_element(),
        Mark::Ref { text: name, kind } => {
            let small = look.metrics.caption;
            let branch = (look.roomy && *kind == RefKind::Head).then(|| icon("links/branch.svg").size(px(small)).text_color(look.accent));
            // (in a narrow panel, room left for the title)
            let name = if look.roomy { name.clone() } else { text::middle_cut(name, 12) };
            let chip = look.chip().children(branch).child(name);
            let tag = look.ink(lanes::tag());
            match kind {
                RefKind::Head => chip.bg(look.accent.opacity(0.16)).text_color(look.accent).font_weight(FontWeight::BOLD),
                RefKind::Local => chip.bg(look.accent.opacity(0.1)).text_color(look.accent),
                RefKind::Remote => chip.border_1().border_color(theme.muted_foreground.opacity(0.4)).text_color(theme.muted_foreground),
                RefKind::Tag => chip.bg(tag.opacity(0.16)).text_color(tag),
            }
            .into_any_element()
        }
    }
}

/// How much a commit changed, and how much of that was added: a line's a sliver, a thousand fill it.
fn bar(added: u64, removed: u64, look: &Look) -> AnyElement {
    let all = (added + removed) as f32;
    let filled = BAR * ((1. + all).ln() / (1. + BIG).ln()).min(1.);
    let part = |n: u64, color| div().h_full().w(px(if all > 0. { filled * n as f32 / all } else { 0. })).bg(color);
    div()
        .flex_none()
        .flex()
        .w(px(BAR))
        .h(px(4.))
        .bg(look.theme.foreground.opacity(0.1))
        .child(part(added, look.added))
        .child(part(removed, look.removed))
        .into_any_element()
}

/// A row's slice of the graph: its lanes, a dot for its commit, a ring for a merge.
fn lane(lane: &LaneRow, cols: usize, look: &Look, r: &LogRow) -> AnyElement {
    const DOT: f32 = 4.;
    let (lane, ring) = (lane.clone(), r.commit.parents.len() > 1);
    let dot = hex(if r.made.is_some() { lanes::chat() } else { lanes::color(lane.id) });
    let paint = move |bounds: Bounds<gpui::Pixels>, _: (), window: &mut Window, _: &mut gpui::App| {
        let o = bounds.origin;
        let h = f32::from(bounds.size.height);
        let (mid, at) = (h / 2., lanes::x(lane.col));
        let p = |x: f32, y: f32| point(o.x + px(x), o.y + px(y));
        let line = |window: &mut Window, from: (f32, f32), to: (f32, f32), id: usize| {
            let mut b = PathBuilder::stroke(px(1.6));
            b.move_to(p(from.0, from.1));
            if (from.0 - to.0).abs() < 0.1 {
                b.line_to(p(to.0, to.1));
            } else {
                let m = (from.1 + to.1) / 2.;
                b.cubic_bezier_to(p(to.0, to.1), p(from.0, m), p(to.0, m));
            }
            if let Ok(path) = b.build() {
                window.paint_path(path, hex(lanes::color(id)));
            }
        };
        // (a ring's open: the lines stop at it)
        let edge = if ring { DOT } else { 0. };
        for &(c, id) in &lane.through {
            line(window, (lanes::x(c), 0.), (lanes::x(c), h), id);
        }
        for &(c, id) in &lane.into {
            line(window, (lanes::x(c), 0.), (at, mid - edge), id);
        }
        for &(c, id) in &lane.out {
            line(window, (at, mid + edge), (lanes::x(c), h), id);
        }
        let around = Bounds::new(p(at - DOT, mid - DOT), size(px(DOT * 2.), px(DOT * 2.)));
        window.paint_quad(if ring {
            gpui::outline(around, dot, gpui::BorderStyle::Solid).border_widths(px(1.8)).corner_radii(px(DOT))
        } else {
            gpui::fill(around, dot).corner_radii(px(DOT))
        });
    };
    canvas(|_, _, _| (), paint).w(px(lanes::width(cols))).h(px(look.line)).flex_none().into_any_element()
}
