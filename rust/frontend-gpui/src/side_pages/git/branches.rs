//! The branches to choose from and the pull requests the chat touches: a picker's list and the pull requests' names
//! over the log, or a column beside it.

use std::{collections::HashMap, rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    side_panel::git::{BranchRow, Lists},
};
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, Stateful, StatefulInteractiveElement, Styled, Window,
    div, point, prelude::FluentBuilder, px, relative, uniform_list,
};

use gpui_kit::input::{Input, InputState};

use super::{GitPage, Look, Menu, State, popover, send, split::{self, Split}, tip_of};
use crate::{
    host_list::{self, Item},
    ui::{column, icon, row},
};

/// The column's width in a wide panel, till it's dragged.
pub const SIDE: f32 = 232.;

/// The picker's width: all the line's but its two buttons', or in a roomier panel enough for a name.
fn picker_width(width: f32, look: &Look) -> f32 {
    if look.roomy { 240. } else { (width - look.end - 108.).max(120.) }
}

/// The branch list's search, made when it's first wanted.
fn search(page: &mut GitPage, window: &mut Window, cx: &mut Context<GitPage>) -> Entity<InputState> {
    if let Some(search) = &page.state.search {
        return search.clone();
    }
    let search = host_list::search(window, cx);
    search.update(cx, |s, cx| s.set_placeholder(say("git.search_branches", &[]), window, cx));
    page.state.search = Some(search.clone());
    search
}

/// The branch shown, over its list: a click shows another alone, Shift or ⌘ and a click adds it or takes it off.
pub fn picker(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let (name, more, tip) = page.state.view.picker();
    let across = picker_width(page.width, look);
    let search = search(page, window, cx);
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
        .on_click(cx.listener({
            let search = search.clone();
            move |page, _, window, cx| {
                page.state.menu = Some(Menu::Branches);
                host_list::opened(&search, &say("git.search_branches", &[]), window, cx);
                cx.notify();
            }
        }));
    let list = (page.state.menu == Some(Menu::Branches)).then(|| {
        let lists = page.state.view.lists();
        let items = lists.branches.iter().map(|b| Item { key: b.rev.clone(), name: b.label.clone(), icon: None, faint: None });
        let picked: Vec<String> = lists.branches.iter().filter(|b| b.picked).map(|b| b.rev.clone()).collect();
        let by_rev: HashMap<&str, &BranchRow> = lists.branches.iter().map(|b| (b.rev.as_str(), b)).collect();
        let pick = Rc::new(|page: &mut GitPage, rev: String, add: bool, _: &mut Window, cx: &mut Context<GitPage>| pick(page, &rev, add, cx));
        let list = host_list::dressed_list(&search, "git-branch", items.collect(), &picked, pick, |rev, row| {
            match by_rev.get(rev) {
                Some(b) => dressed(row, b, look),
                None => row,
            }
        }, cx);
        // (room for a long name, in the panel)
        let list = host_list::dropdown("git-branches", list, crate::prefs_kit::Look::of(cx), across.max((page.width - 24.).min(340.)));
        popover(None, point(px(0.), px(4.)), gpui::Anchor::TopLeft, list, window, cx)
    });
    div().relative().flex_none().w(px(across)).child(button).children(list.into_iter().flatten()).into_any_element()
}

/// A branch clicked: it alone, its list closed; or (add) with those shown already, or no longer.
fn pick(page: &mut GitPage, rev: &str, add: bool, cx: &mut Context<GitPage>) {
    if !add {
        page.state.menu = None;
    }
    let asks = page.state.view.pick_branch(rev, add);
    send(page, asks, cx);
    cx.notify();
}

/// What a branch's row has after its name: the chat's own marked, how far it is from what it tracks.
fn dressed(row: Stateful<Div>, b: &BranchRow, look: &Look) -> Stateful<Div> {
    let count = |arrow: char, n: u64| (n > 0).then(|| format!("{arrow}{n}"));
    let small = || div().flex_none().text_size(px(look.metrics.caption));
    row.tooltip(tip_of(b.tip.clone()))
        .when(b.mine, |el| el.child(icon("links/spark.svg").size(px(look.metrics.caption)).text_color(look.chat)))
        .children(count('↑', b.ahead).map(|n| small().text_color(look.added).child(n)))
        .children(count('↓', b.behind).map(|n| small().text_color(look.theme.muted_foreground).child(n)))
}

/// The branches in the column, as the dropdown has them: a search, those shown, a rule, the rest (only those in sight
/// drawn: there can be hundreds, and they're here whenever the log is).
fn list(page: &mut GitPage, lists: &Arc<Lists>, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> Div {
    let search = search(page, window, cx);
    let wanted = search.read(cx).value().to_lowercase();
    let found = |n: &usize| wanted.is_empty() || lists.branches[*n].label.to_lowercase().contains(&wanted);
    let (shown, rest): (Vec<usize>, Vec<usize>) = (0..lists.branches.len()).filter(found).partition(|n| lists.branches[*n].picked);
    let picked: Vec<_> = shown.iter().map(|n| branch(*n, &lists.branches[*n], look, cx)).collect();
    let rule = !shown.is_empty() && !rest.is_empty();
    let (metrics, skin, lists) = (look.metrics, look.skin.clone(), Arc::clone(lists));
    let count = rest.len();
    let draw = cx.processor(move |page: &mut GitPage, range: std::ops::Range<usize>, _, cx| {
        let look = Look::new(&skin, metrics, page.width, cx);
        range.map(|at| branch(rest[at], &lists.branches[rest[at]], &look, cx)).collect::<Vec<_>>()
    });
    column()
        .size_full()
        .text_size(px(host_list::TEXT))
        .child(div().flex_none().pb(px(4.)).child(crate::fields::search_field(Input::new(&search), cx)))
        .child(column().id("git-branches-shown").flex_none().max_h(relative(0.5)).overflow_y_scroll().children(picked))
        .when(rule, |el| el.child(host_list::rule(&look.theme)))
        .child(div().flex_1().min_h_0().child(uniform_list("git-branch-list", count, draw).size_full()))
}

fn branch(n: usize, b: &BranchRow, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let rev = b.rev.clone();
    let row = host_list::option(("git-branch", n), b.picked, &look.theme).w_full().child(div().flex_1().min_w_0().truncate().child(b.label.clone()));
    dressed(row, b, look)
        .on_click(cx.listener(move |page, e: &gpui::ClickEvent, _, cx| {
            let m = e.modifiers();
            pick(page, &rev, m.shift || m.control || m.platform, cx);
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

/// The pull requests, each its number and its name (three lines of it at most): a click shows what it says in the dock.
fn pulls(state: &mut State, lists: &Lists, look: &Look, cx: &mut Context<GitPage>) -> Option<gpui::Stateful<gpui::Div>> {
    if lists.pulls.is_empty() {
        return None;
    }
    let docked = state.view.pull.as_ref().map(|p| p.pull.number);
    let hovered = look.hovered();
    // (every name starts where the widest number leaves off)
    let digits = lists.pulls.iter().map(|(p, _)| p.number.to_string().len()).max().unwrap_or(0) as f32;
    let numbers = 22. + look.metrics.caption * (1. + digits * 0.62);
    let mut rows = column().id("git-pulls").overflow_y_scroll().track_scroll(pulls_scroll(state));
    for (n, (p, tip)) in lists.pulls.iter().enumerate() {
        let number = row().flex_none().h(px(look.line)).min_w(px(numbers)).child(look.pull(("git-pull", n), p, tip.clone(), cx));
        rows = rows.child(
            div()
                .id(("git-pull-row", n))
                .flex()
                .flex_none()
                .items_start()
                .w_full()
                .px(px(8.))
                .gap(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .map(|el| if docked == Some(p.number) { el.bg(look.picked()) } else { el.hover(move |el| el.bg(hovered)) })
                .tooltip(tip_of(tip.clone()))
                .child(number)
                .child(look.title(p.title.clone(), 3))
                .on_click(super::open_pull(p, cx)),
        );
    }
    Some(rows)
}

/// The pull requests over the log and the divider between them, in a panel without a column for them: up to half their
/// room till it's dragged, then they scroll.
pub fn over(page: &mut GitPage, lists: &Lists, look: &Look, cx: &mut Context<GitPage>) -> Option<[AnyElement; 2]> {
    let share = page.share(Split::Over);
    let rows = pulls(&mut page.state, lists, look, cx)?;
    let rows = rows.min_h_0().pl(px(4.)).pr(px((look.end - 10.).max(0.) + 4.)).map(|el| match share {
        Some(share) => el.h(relative(share)),
        None => el.flex_none().max_h(relative(0.5)),
    });
    Some([rows.into_any_element(), split::grip(Split::Over, look).into_any_element()])
}

/// The column beside the log: the branches, and under them the pull requests with their names.
pub fn side(page: &mut GitPage, lists: &Arc<Lists>, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let across = page.side();
    if across <= 0. {
        return div().into_any_element();
    }
    let share = page.share(Split::Pulls);
    let pulls = pulls(&mut page.state, lists, look, cx).map(|rows| {
        let rows = rows.min_h_0().map(|el| match share {
            Some(share) => el.h(relative(share)),
            None => el.flex_none().max_h(relative(0.5)),
        });
        [split::grip(Split::Pulls, look).into_any_element(), rows.into_any_element()]
    });
    let branches = div().flex_1().min_h_0().overflow_hidden().child(list(page, lists, look, window, cx));
    let column = column().flex_none().w(px(across)).h_full().pl(px(8.)).py(px(8.)).child(branches).children(pulls.into_iter().flatten());
    split::shared(column, Split::Pulls, cx).into_any_element()
}
