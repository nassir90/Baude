//! The dock under the log: a commit's files as tabs, each one's diff with its lines numbered and coloured as code, and
//! what the commit says; or a pull request, and what it says.

use std::{ops::Range, rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    links,
    side_panel::{
        diff::{Colours, Diff, Kind, Row},
        git::{self as core, CardView, FileChange, GitView, Pane, PullView, Tab, text},
    },
};
use gpui::{
    AnyElement, AppContext as _, Context, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    ParentElement, Render, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, point, prelude::FluentBuilder, px,
    relative, uniform_list,
};

use gpui_kit::text::TextView;

use super::{GitPage, Look, Menu, act, popover, tip_of};
use crate::{
    side_pages::widgets,
    ui::{column, flat, icon, row},
};

/// The dock's top edge, being dragged.
pub struct EdgeDrag;

struct Nothing;

impl Render for Nothing {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}

/// The diff as it's drawn: where it's scrolled, and its file's colours once they've been worked out.
#[derive(Default)]
pub struct DiffView {
    scroll: UniformListScrollHandle,
    /// Which diff's which file, light or dark, the colours are for.
    of: Option<(Arc<Diff>, usize, bool)>,
    colours: Rc<Vec<Colours>>,
}

pub fn dock(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> Option<AnyElement> {
    let parts = match page.state.view.pull.clone() {
        Some(pull) => vec![pull_title(&pull, look, cx), pull_said(&pull, look, window, cx)],
        None => commit(page, look, window, cx)?,
    };
    let edge = div()
        .id("git-dock-edge")
        .absolute()
        .top(px(-4.))
        .left_0()
        .right_0()
        .h(px(8.))
        .cursor_row_resize()
        .on_drag(EdgeDrag, |_, _, _, cx| cx.new(|_| Nothing));
    // (a line's colour clear of the round corners: only what's square is clipped)
    let dock = widgets::boxed_list(&look.skin, look.metrics, &look.theme).size_full().overflow_hidden().pb(px(8.)).children(parts);
    // (level with the log's rows)
    let around = div().relative().flex_none().h(relative(page.state.share)).pt(px(4.)).pl(px(4.)).pr(px((look.end - 10.).max(0.) + 4.));
    Some(around.child(dock).child(edge).into_any_element())
}

/// A commit's part of the dock: its title, its tabs, what the one shown has.
fn commit(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> Option<Vec<AnyElement>> {
    let card = page.state.view.card.clone()?;
    let theme = &look.theme;
    let pane = match card.pane() {
        Pane::Reading => widgets::empty(say("git.reading_commit", &[]), theme).into_any_element(),
        Pane::Said(said) => widgets::empty(said, theme).into_any_element(),
        Pane::Commit => said(page, &card, look, window, cx),
        Pane::File(diff, at) => file(page, diff, at, look, window, cx),
    };
    let tabs = card.card.is_some().then(|| tabs(page, &card, look, window, cx));
    let pane = div().flex_1().min_h_0().child(pane).into_any_element();
    Some([Some(title(&card, look, cx)), tabs, Some(pane)].into_iter().flatten().collect())
}

fn close(cx: &mut Context<GitPage>) -> gpui_kit::button::Button {
    flat("git-dock-close")
        .icon(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg"))
        .tooltip(say("common.close", &[]))
        .on_click(act(cx, |view| {
            view.close_dock();
            Vec::new()
        }))
}

/// A page on GitHub, opened in the browser.
fn github(url: &str) -> gpui_kit::button::Button {
    let open = url.to_owned();
    flat("git-github")
        .icon(gpui_kit::Icon::empty().path("links/external.svg"))
        .tooltip(format!("{}\n{url}", say("git.github_link", &[])))
        .on_click(move |_, _, cx| cx.open_url(&open))
}

/// A pull request's title, whole; its number, its page on GitHub, the dock's ×; under them where it stands, who opened
/// it and when.
fn pull_title(view: &PullView, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let tall = look.line + 9.;
    let line = (look.metrics.body * 1.4).round();
    let number = look.pull("git-dock-pull", &view.pull, text::pr_title(&view.pull, view.repo.as_deref()), cx);
    let title = div().line_height(px(line)).font_weight(FontWeight::BOLD).child(view.pull.title.clone());
    // (on the line of its own a narrow panel leaves it)
    let (beside, under) = if look.roomy { (Some(title.py(px((tall - line) / 2.))), None) } else { (None, Some(title.pr(px(7.)).pb(px(4.)))) };
    column()
        .flex_none()
        .pl(px(12.))
        .pr(px(5.))
        .pb(px(7.))
        .border_b_1()
        .border_color(theme.border)
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(8.))
                .child(row().flex_none().h(px(tall)).child(number))
                .child(div().flex_1().min_w_0().children(beside))
                .child(row().flex_none().h(px(tall)).gap(px(8.)).child(github(&view.pull.url)).child(close(cx))),
        )
        .children(under)
        .child(div().pr(px(7.)).text_size(px(look.metrics.caption)).text_color(theme.muted_foreground).child(view.about()))
        .into_any_element()
}

/// What a pull request says, as a chat's replies are drawn.
fn pull_said(view: &PullView, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let empty = |said| widgets::empty(said, &look.theme).into_any_element();
    let pane = match &view.page {
        None => empty(say("git.reading_pull", &[])),
        Some(Err(why)) => empty(why.clone()),
        Some(Ok(page)) if page.body.trim().is_empty() => empty(say("git.pull_no_body", &[])),
        Some(Ok(page)) => {
            let id = format!("git-pull-said:{}", view.pull.url);
            div()
                .id(gpui::SharedString::from(format!("{id}:scroll")))
                .size_full()
                .overflow_y_scroll()
                .px(px(12.))
                .py(px(10.))
                .child(markdown(id, links::githubs_pictures_only(&page.body), window, cx))
                .into_any_element()
        }
    };
    div().flex_1().min_h_0().child(pane).into_any_element()
}

fn markdown(id: String, said: String, window: &mut Window, cx: &mut Context<GitPage>) -> TextView {
    TextView::markdown(gpui::SharedString::from(id), said, window, cx).selectable(true)
}

/// The commit's title, who made it and how long ago, its page on GitHub, the dock's ×.
fn title(view: &CardView, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let muted = look.theme.muted_foreground;
    let small = || div().text_size(px(look.metrics.caption)).text_color(muted);
    let line = row().flex_none().h(px(look.line + 9.)).pl(px(12.)).pr(px(5.)).gap(px(8.)).whitespace_nowrap();
    let close = close(cx);
    let Some(card) = &view.card else {
        return line.child(div().flex_1()).child(close).into_any_element();
    };
    let sha = card.sha[..card.sha.len().min(7)].to_owned();
    let by = format!("{} · {}", card.author, text::time_ago(card.at, text::now()));
    let github = card.url.as_deref().map(github);
    line.child(div().min_w_0().truncate().font_weight(FontWeight::BOLD).child(GitView::card_title(card).0))
        // (who and when give way before the title does)
        .child(small().flex_1().flex_basis(px(0.)).min_w_0().truncate().child(by))
        .when(look.wide, |el| el.child(small().flex_none().font_family(look.theme.mono_font_family.clone()).child(sha)))
        .children(github)
        .child(close)
        .into_any_element()
}

fn counts(f: &FileChange, look: &Look) -> AnyElement {
    match f.added {
        Some(added) => look.delta(added, f.removed.unwrap_or(0)).into_any_element(),
        None => div().flex_none().text_color(look.theme.muted_foreground).child(say("git.binary", &[])).into_any_element(),
    }
}

/// How wide words are at a size.
pub fn wide(said: &str, size: f32, window: &Window) -> f32 {
    let run = window.text_style().to_run(said.len());
    f32::from(window.text_system().layout_line(said, px(size), &[run], None).width)
}

/// How wide the dock and the log are.
pub fn across(page: &GitPage, look: &Look) -> f32 {
    page.width - look.end - if look.wide { super::branches::SIDE } else { 0. }
}

/// The files as tabs, as many as there's room for (the one shown always among them), the rest listed under +N; what the
/// commit says at the end.
fn tabs(page: &GitPage, view: &CardView, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let files = view.card.as_ref().map(|c| c.files.as_slice()).unwrap_or_default();
    let shown = view.tab();
    let on = files.iter().position(|f| shown == Tab::File(f.path.clone()));
    let said_tab = say("lookup.commit", &[]);
    let small = look.metrics.caption;
    let room = across(page, look) - wide(&said_tab, small, window) - 90.;
    let width = |n: usize| {
        let f = &files[n];
        let counts: String = text::delta(f.added.unwrap_or(0), f.removed.unwrap_or(0)).into_iter().map(|t| t.text).collect();
        wide(core::tab_name(files, n), small, window) + wide(&counts, small, window) + 28.
    };
    // (the one shown first of all: the others in the room it leaves)
    let mut left = room - on.map_or(0., width);
    let mut fit: Vec<usize> = (0..files.len())
        .take_while(|&n| {
            left -= if Some(n) == on { 0. } else { width(n) };
            left >= 0.
        })
        .collect();
    fit.extend(on.filter(|on| !fit.contains(on)));
    let more = files.len() - fit.len();
    let tab = |id: gpui::ElementId, picked: bool| {
        let hovered = theme.foreground;
        row()
            .id(id)
            .flex_none()
            .h_full()
            .px(px(9.))
            .gap(px(6.))
            .cursor_pointer()
            .border_b_2()
            .map(|el| match picked {
                true => el.border_color(look.accent),
                false => el.border_color(gpui::transparent_black()).text_color(theme.muted_foreground).hover(move |el| el.text_color(hovered)),
            })
    };
    let open = |tab: Tab| move |view: &mut GitView| view.open_tab(tab.clone());
    let mut line = row()
        .relative()
        .flex_none()
        .h(px(look.line + 5.))
        .px(px(4.))
        .text_size(px(look.metrics.caption))
        .whitespace_nowrap()
        .border_b_1()
        .border_color(theme.border);
    for n in fit {
        let f = &files[n];
        line = line.child(
            tab(("git-tab", n).into(), on == Some(n))
                .tooltip(tip_of(f.named()))
                .child(core::tab_name(files, n).to_owned())
                .child(counts(f, look))
                .on_click(act(cx, open(Tab::File(f.path.clone())))),
        );
    }
    if more > 0 {
        let list = (page.state.menu == Some(Menu::Files)).then(|| {
            let tall = (files.len() as f32 * look.line).min(look.line * 8.5);
            let list = div().w(px((room + 40.).min(460.))).h(px(tall)).child(file_list(view, look, cx));
            popover(point(px(0.), px(4.)), gpui::Anchor::TopLeft, list, look, window, cx)
        });
        let button = tab("git-tabs-more".into(), false).child(format!("+{more}")).on_click(cx.listener(|page, _, _, cx| {
            page.state.menu = Some(Menu::Files);
            cx.notify();
        }));
        line = line.child(div().relative().h_full().child(button).children(list.into_iter().flatten()));
    }
    line.child(div().flex_1())
        .child(tab("git-tab-commit".into(), shown == Tab::Commit).child(said_tab).on_click(act(cx, open(Tab::Commit))))
        .into_any_element()
}

/// Every file of the commit, by its whole path.
fn file_list(view: &CardView, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let Some(card) = view.card.clone() else { return div().into_any_element() };
    let shown = view.tab();
    let (metrics, skin) = (look.metrics, look.skin.clone());
    let count = card.files.len();
    let draw = cx.processor(move |page: &mut GitPage, range: Range<usize>, _, cx| {
        let look = Look::new(&skin, metrics, page.width, cx);
        let draw = |n: usize| {
            let f: &FileChange = &card.files[n];
            let tab = Tab::File(f.path.clone());
            let hovered = look.hovered();
            look.row(("git-file", n))
                .cursor_pointer()
                .text_size(px(metrics.caption))
                .map(|el| if tab == shown { el.bg(look.picked()) } else { el.hover(move |el| el.bg(hovered)) })
                // (cut at its start: a file's name is at its end)
                .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis_start().child(f.named()))
                .child(counts(f, &look))
                .on_click(cx.listener(move |page, _, _, cx| {
                    page.state.menu = None;
                    let asks = page.state.view.open_tab(tab.clone());
                    super::send(page, asks, cx);
                    cx.notify();
                }))
        };
        range.map(draw).collect::<Vec<_>>()
    });
    uniform_list("git-file-list", count, draw).size_full().into_any_element()
}

/// What the commit says: its message, who and when, what in the chat made it, how much it changed, where it is.
fn said(page: &mut GitPage, view: &CardView, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let Some(card) = &view.card else { return div().into_any_element() };
    let small = || div().text_size(px(look.metrics.caption));
    let (title, rest) = GitView::card_title(card);
    let mut body = column().id("git-said").size_full().overflow_y_scroll().gap(px(8.)).px(px(12.)).py(px(10.));
    // (whole, where the dock's own line hasn't room for it)
    if wide(&title, look.metrics.body, window) * 1.08 > across(page, look) - 110. {
        body = body.child(div().font_weight(FontWeight::BOLD).child(title));
    }
    if !rest.is_empty() {
        body = body.child(div().w_full().flex_none().child(markdown(format!("git-commit-said:{}", card.sha), links::message_markdown(&rest), window, cx)));
    }
    let when = GitView::card_when(card);
    body = body.child(small().children(when.iter().enumerate().map(|(n, line)| div().child(look.words(("git-when", n), line)))));
    if let Some(made) = page.state.view.made_of(&card.sha) {
        let id = made.tool_use_id.clone();
        let show = row()
            .id("git-made")
            .px(px(10.))
            .py(px(5.))
            .gap(px(6.))
            .rounded(px(6.))
            .bg(look.chat.opacity(0.18))
            .text_color(look.chat)
            .cursor_pointer()
            .tooltip(tip_of(made.subject.clone()))
            .child(icon("links/spark.svg").size(px(look.metrics.caption)).text_color(look.chat))
            .child(say("git.made_by_chat_show", &[]))
            .on_click(cx.listener(move |page, _, _, cx| {
                let jump = page.jump.clone();
                if !id.as_deref().zip(jump).is_some_and(|(id, jump)| jump(id, cx)) {
                    page.state.view.toasts.push(say("git.chat_further_up", &[]));
                }
                cx.notify();
            }));
        body = body.child(div().flex().child(show));
    }
    let pull = |(n, (p, tip)): (usize, (core::Pull, String))| {
        let number = row().flex_none().h(px(look.line)).child(look.pull(("git-card-pull", n), &p, tip, cx));
        div().flex().items_start().w_full().gap(px(8.)).child(number).child(look.title(p.title.clone(), 3))
    };
    let pulls: Vec<_> = page.state.view.card_prs(card).into_iter().enumerate().map(pull).collect();
    body.child(look.words("git-total", &GitView::card_total(card)))
        .child(small().text_color(look.theme.muted_foreground).child(GitView::card_on(card)))
        .children(pulls)
        .child(small().text_color(look.theme.muted_foreground).font_family(look.theme.mono_font_family.clone()).child(card.sha.clone()))
        .into_any_element()
}

/// A file's rows, drawn as they come into sight.
fn file(page: &mut GitPage, diff: Arc<Diff>, at: usize, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    colour(page, &diff, at, theme.mode.is_dark(), cx);
    let (scroll, colours) = (page.state.diff.scroll.clone(), Rc::clone(&page.state.diff.colours));
    let f = &diff.files[at];
    // (its last file, if it was cut short there, says so after its last line)
    let cut = diff.cut && at + 1 == diff.files.len();
    let (rows, widest) = (f.rows.clone(), f.widest.0);
    let size = look.metrics.mono * 0.92;
    let line = (size * 1.5).round();
    let mono = theme.mono_font_family.clone();
    let font = window.text_system().resolve_font(&gpui::font(mono.clone()));
    let digit = window.text_system().ch_advance(font, px(size)).map_or(size * 0.6, f32::from);
    let last = diff.rows[rows.clone()].iter().rev().find_map(|r| match r {
        Row::Line { old, new, .. } => (*old).max(*new),
        Row::Hunk { .. } => None,
    });
    let numbers = last.unwrap_or(1).to_string().len().max(3) as f32 * digit + 12.;
    let (wide, muted, accent) = (look.wide, theme.muted_foreground, look.accent);
    let ink = [(Kind::Added, look.added, "diff.added-line"), (Kind::Removed, look.removed, "diff.removed-line")]
        .map(|(kind, ink, ground)| (kind, ink, crate::theme::token_or(ground, ink.opacity(0.16), cx)));
    let count = rows.len();
    let id = format!("git-diff:{}:{}", page.state.view.card.as_ref().map_or("", |c| &c.sha), f.path);
    let row_at = move |n: usize, window: &mut Window, cx: &mut gpui::App| {
        let base = div().w_full().h(px(line)).flex().items_center().whitespace_nowrap();
        let Some(row) = diff.rows[rows.clone()].get(n) else {
            return base.pl(px(12.)).text_color(muted).child(say("git.cut_short", &[])).into_any_element();
        };
        match row {
            Row::Hunk { within, old, new } => {
                let said = format!("{},{} → {},{}", old.0, old.1, new.0, new.1);
                base.bg(accent.opacity(0.08))
                    .text_color(muted)
                    .pl(px(12.))
                    .pr(px(12.))
                    .gap(px(8.))
                    .child("⋯")
                    .child(div().flex_1().min_w_0().truncate().child(diff.text(within).to_owned()))
                    .child(div().flex_none().opacity(0.8).child(said))
                    .into_any_element()
            }
            Row::Line { kind, old, new, text } => {
                let ink = ink.iter().find(|(k, ..)| k == kind);
                let number = |n: Option<u32>| {
                    let n = n.map_or_else(String::new, |n| n.to_string());
                    div().flex_none().w(px(numbers)).flex().justify_end().text_color(muted.opacity(0.75)).child(n)
                };
                let sign = match kind {
                    Kind::Added => "+",
                    Kind::Removed => "-",
                    Kind::Same => "",
                };
                let styles = colours.get(n).into_iter().flatten();
                let styles = styles.map(|(r, c)| (r.clone(), HighlightStyle { color: Some(crate::code_view::rgb(*c)), ..Default::default() }));
                // (a line with nothing in it is still one to select)
                let goes_on = diff.goes_on(text);
                let code = Some(diff.text(text)).filter(|t| !t.is_empty()).unwrap_or(" ").to_owned();
                let words = gpui_kit::text::SharedText::new(gpui::SharedString::from(format!("{id}:{n}")), code, styles.collect(), window, cx);
                base.when_some(ink, |el, (_, _, ground)| el.bg(*ground))
                    .when(wide, |el| el.child(number(*old)).child(number(*new)))
                    .when(!wide, |el| el.child(number(new.or(*old))))
                    .child(div().flex_none().w(px(digit * 3.)).flex().justify_center().when_some(ink, |el, (_, ink, _)| el.text_color(*ink)).child(sign))
                    .child(div().flex_none().when(!goes_on, |el| el.pr(px(12.))).child(words))
                    .when(goes_on, |el| el.child(div().flex_none().pr(px(12.)).text_color(muted).child("…")))
                    .into_any_element()
            }
        }
    };
    let list = uniform_list("git-diff", count + usize::from(cut), move |range, window, cx| range.map(|n| row_at(n, window, cx)).collect::<Vec<_>>())
        .with_width_from_item(Some(widest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&scroll)
        .size_full();
    // (the text's size set around the list: it measures a line before its own is)
    div().size_full().font_family(mono).text_size(px(size)).line_height(px(line)).child(list).into_any_element()
}

/// The file's colours worked out off the thread that draws, for this file in light or dark; another file's from its top.
fn colour(page: &mut GitPage, diff: &Arc<Diff>, at: usize, dark: bool, cx: &mut Context<GitPage>) {
    let same = |of: &Option<(Arc<Diff>, usize, bool)>| of.as_ref().is_some_and(|o| Arc::ptr_eq(&o.0, diff) && o.1 == at);
    let view = &mut page.state.diff;
    let shown = same(&view.of);
    if shown && view.of.as_ref().is_some_and(|o| o.2 == dark) {
        return;
    }
    if !shown {
        view.scroll = UniformListScrollHandle::new();
        view.colours = Rc::default();
    }
    view.of = Some((Arc::clone(diff), at, dark));
    let diff = Arc::clone(diff);
    cx.spawn(async move |this, cx| {
        let of = Arc::clone(&diff);
        let colours = cx.background_executor().spawn(async move { of.colours(at, dark) }).await;
        let _ = this.update(cx, |page, cx| {
            let view = &mut page.state.diff;
            if view.of.as_ref().is_some_and(|o| Arc::ptr_eq(&o.0, &diff) && o.1 == at && o.2 == dark) {
                view.colours = Rc::new(colours);
                cx.notify();
            }
        });
    })
    .detach();
}
