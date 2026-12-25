//! The log: a commit's slice of the graph, its marks and title (two lines of it at most), and at the end how much it
//! changed, who made it and how long ago.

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

use super::{GitPage, Look, State, act, dock::{across, wide}, faces_of, faces_wide, tip_of};
use crate::{
    faces::hex,
    side_pages::widgets,
    ui::{flat, icon, row},
};

/// A commit's marks drawn before its title, at most (its tooltip has them all).
const MARKS: usize = 4;
/// The least a title longer than that is left beside its marks: with less they go over it.
const TITLE: f32 = 220.;

pub fn log(page: &mut GitPage, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let log = page.state.view.log();
    let rows = lay_rows(&mut page.state, log);
    let around = div().flex_1().min_h_0();
    if page.state.log.rows.is_empty() {
        let none = !page.state.view.reading && page.state.view.is_repo();
        return around.when(none, |el| el.child(widgets::empty(say("git.no_commits", &[]), &look.theme))).into_any_element();
    }
    let (metrics, skin) = (look.metrics, look.skin.clone());
    let draw = cx.processor(move |page: &mut GitPage, n, window: &mut Window, cx| {
        let look = Look::new(&skin, metrics, page.width, cx);
        log_row(page, n, &look, window, cx)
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
fn log_row(page: &mut GitPage, n: usize, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let log = Arc::clone(&page.state.log);
    let Some(r) = log.rows.get(n) else {
        let more = flat("git-more").label(say("git.show_more", &[])).on_click(act(cx, GitView::show_more));
        return div().w_full().flex().justify_center().pt(px(6.)).pb(px(10.)).child(more).into_any_element();
    };
    let view = &page.state.view;
    let sha = r.commit.sha.clone();
    let docked = view.pull.is_none() && view.card.as_ref().is_some_and(|c| !c.sha.is_empty() && sha.starts_with(&c.sha));
    let lit = view.hover.as_deref() == Some(sha.as_str());
    let (muted, small) = (theme.muted_foreground, look.metrics.caption);
    // (what's beside the title stays on its first line)
    let beside = || row().flex_none().h(px(look.line));
    let marks: Vec<AnyElement> = r.refs.iter().take(MARKS).enumerate().map(|(i, m)| mark(m, n * 16 + i, look, cx)).collect();
    // (a commit whose marks would squeeze its title has them over it, and the title the row's width to itself)
    let fits = || {
        let end = look.metrics.caption * 2.6 + faces_wide(log.beside, look.line) + 90.;
        let taken: f32 = r.refs.iter().take(MARKS).map(|m| mark_wide(m, look, window) + 5.).sum();
        across(page, look) - lanes::width(log.cols) - end - taken
            >= TITLE.min(wide(r.number.as_deref().unwrap_or_default(), look.metrics.body, window) + wide(&r.title, look.metrics.body, window) + 12.)
    };
    let (over, before) = if marks.is_empty() || look.wide && fits() { (None, marks) } else { (Some(marks), Vec::new()) };
    let dim = |el: gpui::Div| el.when(r.dim, |el| el.opacity(0.6));
    let title = look.title(r.title.clone(), 2).when(r.own, |el| el.font_weight(FontWeight::MEDIUM));
    let title = dim(div().flex_1().min_w_0().flex().items_start().gap(px(5.)))
        .when(!before.is_empty(), |el| el.child(beside().gap(px(5.)).children(before)))
        .children(r.number.clone().map(|n| beside().text_color(muted).child(n)))
        .child(title);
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
    let author = core::Who { name: r.commit.author.clone(), email: r.commit.email.clone(), login: None };
    let people = std::iter::once(author).chain(r.commit.co.iter().cloned()).collect();
    let who = faces_of(("git-row-faces", n), &mut page.state, people, face, theme.background, cx);
    let when = div().flex_none().w(px(small * 2.6)).flex().justify_end().text_size(px(small)).text_color(muted).child(r.when.clone());
    let hovered = look.hovered();
    let dock = act(cx, move |view| view.open_card(&sha));
    let end = beside()
        .gap(px(6.))
        .children(made)
        .children(merge)
        .child(look.delta(r.commit.added, r.commit.removed).text_size(px(small)))
        .child(div().flex_none().w(px(faces_wide(log.beside, face))).child(who))
        .child(when);
    let wide = lanes::width(log.cols);
    div()
        .id(("git-row", n))
        .relative()
        .w_full()
        .flex()
        .items_start()
        .pl(px(wide + 6.))
        .pr(px(8.))
        .gap(px(6.))
        .rounded(px(6.))
        .whitespace_nowrap()
        .cursor_pointer()
        .map(|el| match () {
            () if docked => el.bg(look.picked()),
            () if lit => el.bg(theme.primary.opacity(0.1)),
            () => el.hover(move |el| el.bg(hovered)),
        })
        .tooltip(tip_of(r.tip.clone()))
        // (as tall as the row, however many lines its title takes)
        .child(div().absolute().top_0().bottom_0().left_0().w(px(wide)).child(lane(&r.lane, look, r)))
        .map(|el| match over {
            Some(marks) => {
                // (who made it on the marks' line, which its dot is level with)
                let marks = dim(row().flex_1().min_w_0().flex_wrap().gap(px(5.)).py(px(3.)).children(marks));
                el.flex_col().gap(px(0.)).child(div().w_full().flex().items_start().gap(px(6.)).child(marks).child(end)).child(title.w_full())
            }
            None => el.child(title).child(end),
        })
        .on_click(dock)
        .into_any_element()
}

/// About how wide a mark's drawn.
fn mark_wide(mark: &Mark, look: &Look, window: &Window) -> f32 {
    let small = look.metrics.caption;
    16. + match mark {
        Mark::Pull { pull, .. } => wide(&pull.number.to_string(), small, window),
        Mark::Ref { text, kind } => wide(text, small, window) * 1.05 + if *kind == RefKind::Head { small + 3. } else { 0. },
    }
}

fn mark(mark: &Mark, id: usize, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    match mark {
        Mark::Pull { pull, tip } => look.pull(("git-row-pull", id), pull, tip.clone(), cx).into_any_element(),
        Mark::Ref { text: name, kind } => {
            let small = look.metrics.caption;
            let branch = (look.roomy && *kind == RefKind::Head).then(|| icon("links/branch.svg").size(px(small)).text_color(look.accent));
            // (in a narrow panel, room left for the title)
            let whole = name.clone();
            let name = if look.roomy { name.clone() } else { text::middle_cut(name, 12) };
            // (cut short where its line hasn't the room for it: whole in its tip)
            let chip = look.chip().id(("git-row-ref", id)).max_w_full().tooltip(tip_of(whole)).children(branch).child(div().min_w_0().truncate().child(name));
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

/// A row's slice of the graph: its lanes, a dot level with its first line for its commit, a ring for a merge; faint for
/// a commit the branch hasn't.
fn lane(lane: &LaneRow, look: &Look, r: &LogRow) -> AnyElement {
    const DOT: f32 = 4.;
    let (lane, ring) = (lane.clone(), r.commit.parents.len() > 1);
    let (level, alpha) = (look.line / 2., if r.dim { 0.45 } else { 1. });
    let dot = hex(if r.made.is_some() { lanes::chat() } else { lanes::color(lane.id) }).opacity(alpha);
    let paint = move |bounds: Bounds<gpui::Pixels>, _: (), window: &mut Window, _: &mut gpui::App| {
        let o = bounds.origin;
        let h = f32::from(bounds.size.height);
        let (mid, at) = (level, lanes::x(lane.col));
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
                window.paint_path(path, hex(lanes::color(id)).opacity(alpha));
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
    canvas(|_, _, _| (), paint).size_full().into_any_element()
}
