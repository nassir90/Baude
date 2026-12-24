//! The branches to choose from and the pull requests the chat touches: a picker's list and a line of pills over the
//! log, or a column beside it.

use std::sync::Arc;

use client_core::{
    copy::say,
    side_panel::git::{BranchRow, Lists},
};
use gpui::{
    AnyElement, Context, FontWeight, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement, Styled, Window,
    div, point, prelude::FluentBuilder, px, uniform_list,
};

use super::{GitPage, Look, Menu, State, popover, send, tip_of};
use crate::ui::{column, icon, row};

/// The column's width, in a wide panel.
pub const SIDE: f32 = 232.;

/// The picker's width, and its list's: all the line's but its two buttons', or in a roomier panel enough for a name.
fn picker_width(width: f32, look: &Look) -> f32 {
    if look.roomy { 240. } else { (width - look.end - 108.).max(120.) }
}

/// The branch shown, over its list: a click shows another alone, Shift or ⌘ and a click adds it or takes it off.
pub fn picker(state: &mut State, width: f32, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let (name, more, tip) = state.view.picker();
    let across = picker_width(width, look);
    let button = row()
        .id("git-picker")
        .w_full()
        .h(px(look.line + 5.))
        .px(px(9.))
        .gap(px(6.))
        .rounded(px(7.))
        .bg(theme.foreground.opacity(0.08))
        .hover(|el| el.bg(theme.foreground.opacity(0.12)))
        .cursor_pointer()
        .tooltip(tip_of(tip))
        .child(icon("links/branch.svg").text_color(theme.foreground))
        .child(div().min_w_0().truncate().font_weight(FontWeight::MEDIUM).child(name))
        .when(more > 0, |el| el.child(div().flex_none().text_color(theme.muted_foreground).child(format!("+{more}"))))
        .child(div().flex_1())
        .child(icon("adwaita/pan-down-symbolic.svg").text_color(theme.foreground))
        .on_click(cx.listener(|page, _, _, cx| {
            page.state.menu = Some(Menu::Branches);
            cx.notify();
        }));
    let list = (state.menu == Some(Menu::Branches)).then(|| {
        let lists = state.view.lists();
        let tall = (Rows::of(&lists).count() as f32 * look.line).min(420.);
        // (as wide as the picker, with what's around it)
        let list = div().w(px(across - 14.)).h(px(tall)).child(list(lists, look, cx));
        popover(point(px(0.), px(4.)), gpui::Anchor::TopLeft, list, look, window, cx)
    });
    div().relative().flex_none().w(px(across)).child(button).children(list.into_iter().flatten()).into_any_element()
}

/// The branch list's rows: a heading over the branches the chat touched, another over the rest (none if there's only
/// one kind).
struct Rows {
    touched: usize,
    all: usize,
}

enum Row {
    Heading(String),
    Branch(usize),
}

impl Rows {
    fn of(lists: &Lists) -> Self {
        Self { touched: lists.touched, all: lists.branches.len() }
    }

    fn headed(&self) -> bool {
        self.touched > 0
    }

    fn count(&self) -> usize {
        self.all + usize::from(self.headed()) + usize::from(self.headed() && self.touched < self.all)
    }

    fn at(&self, n: usize) -> Row {
        match n {
            n if !self.headed() => Row::Branch(n),
            0 => Row::Heading(say("panes.this_chat", &[])),
            n if n <= self.touched => Row::Branch(n - 1),
            n if n == self.touched + 1 => Row::Heading(say("git.other_branches", &[])),
            n => Row::Branch(n - 2),
        }
    }
}

fn heading(said: String, look: &Look) -> gpui::Div {
    row()
        .w_full()
        .h(px(look.line))
        .px(px(8.))
        .text_size(px(look.metrics.caption))
        .font_weight(FontWeight::MEDIUM)
        .text_color(look.theme.muted_foreground)
        .child(said)
}

fn list(lists: Arc<Lists>, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let rows = Rows::of(&lists);
    let count = rows.count();
    let (metrics, skin) = (look.metrics, look.skin.clone());
    let draw = cx.processor(move |page: &mut GitPage, range: std::ops::Range<usize>, _, cx| {
        let look = Look::new(&skin, metrics, page.width, cx);
        let draw = |n| match rows.at(n) {
            Row::Heading(said) => {
                let rule = n > 0;
                heading(said, &look).when(rule, |el| el.border_t_1().border_color(look.theme.border)).into_any_element()
            }
            Row::Branch(n) => branch(n, &lists.branches[n], &look, cx),
        };
        range.map(draw).collect::<Vec<_>>()
    });
    uniform_list("git-branch-list", count, draw).size_full().into_any_element()
}

fn branch(n: usize, b: &BranchRow, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let rev = b.rev.clone();
    let count = |arrow: char, n: u64| (n > 0).then(|| format!("{arrow}{n}"));
    let small = || div().flex_none().text_size(px(look.metrics.caption));
    let hovered = look.hovered();
    look.row(("git-branch", n))
        .cursor_pointer()
        .map(|el| if b.picked { el.bg(look.picked()) } else { el.hover(move |el| el.bg(hovered)) })
        .tooltip(tip_of(b.tip.clone()))
        .child(icon("links/branch.svg").text_color(theme.muted_foreground))
        .child(div().flex_1().min_w_0().truncate().child(b.label.clone()))
        .when(b.mine, |el| el.child(icon("links/spark.svg").size(px(look.metrics.caption)).text_color(look.chat)))
        .children(count('↑', b.ahead).map(|n| small().text_color(look.added).child(n)))
        .children(count('↓', b.behind).map(|n| small().text_color(theme.muted_foreground).child(n)))
        .on_click(cx.listener(move |page, e: &gpui::ClickEvent, _, cx| {
            let m = e.modifiers();
            let add = m.shift || m.control || m.platform;
            if !add {
                page.state.menu = None;
            }
            let asks = page.state.view.pick_branch(&rev, add);
            send(page, asks, cx);
            cx.notify();
        }))
        .into_any_element()
}

/// Another chat's or checkout's pull requests start from the top.
fn pulls_scroll(state: &mut State) -> &gpui::ScrollHandle {
    if std::mem::take(&mut state.view.pulls_top) {
        state.pulls.set_offset(point(px(0.), px(0.)));
    }
    &state.pulls
}

/// The pull requests as a line of pills, their names said by their tooltips, after what's to go before them; past two
/// lines it scrolls.
pub fn pills(state: &mut State, lists: &Lists, before: Option<AnyElement>, look: &Look) -> Option<AnyElement> {
    let pill = |(n, (p, tip)): (usize, &(_, String))| look.pull(("git-pull", n), p, tip.clone());
    let line = |scroll| {
        div()
            .id("git-pulls")
            .flex()
            .flex_none()
            .flex_wrap()
            .gap(px(5.))
            .pl(px(10.))
            .pr(px(look.end))
            .pb(px(6.))
            .max_h(px(look.line * 2.2))
            .overflow_y_scroll()
            .track_scroll(scroll)
            .items_center()
    };
    let any = before.is_some() || !lists.pulls.is_empty();
    any.then(|| line(pulls_scroll(state)).children(before).children(lists.pulls.iter().enumerate().map(pill)).into_any_element())
}

/// The column beside the log: the branches, and under them the pull requests with their names.
pub fn side(state: &mut State, lists: &Arc<Lists>, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let scroll = pulls_scroll(state).clone();
    let hovered = look.hovered();
    let pull = |(n, (p, tip)): (usize, &(client_core::side_panel::git::Pull, String))| {
        let url = p.url.clone();
        look.row(("git-pull-row", n))
            .cursor_pointer()
            .hover(move |el| el.bg(hovered))
            .tooltip(tip_of(tip.clone()))
            .child(look.pull(("git-pull", n), p, tip.clone()))
            .child(div().flex_1().min_w_0().truncate().child(p.title.clone()))
            .on_click(move |_, _, cx| cx.open_url(&url))
    };
    let pulls = (!lists.pulls.is_empty()).then(|| {
        let rows = column().id("git-pulls").overflow_y_scroll().track_scroll(&scroll).max_h(px(look.line * 8.5));
        column()
            .flex_none()
            .pt(px(6.))
            .border_t_1()
            .border_color(look.theme.border)
            .child(heading(say("lookup.pull_requests", &[]), look))
            .child(rows.children(lists.pulls.iter().enumerate().map(pull)))
    });
    column()
        .flex_none()
        .w(px(SIDE))
        .h_full()
        .pl(px(8.))
        .py(px(8.))
        .gap(px(6.))
        .child(div().flex_1().min_h_0().child(list(Arc::clone(lists), look, cx)))
        .children(pulls)
        .into_any_element()
}
