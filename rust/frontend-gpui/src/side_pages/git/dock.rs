//! The dock under the log: a commit, what it changed and what it says; a file's diff once it's picked, its lines numbered
//! and coloured as code; or a pull request, and what it says.

use std::{rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    links,
    side_panel::{
        diff::{Colours, Diff, Kind, Row},
        git::{self as core, Card, CardView, FileChange, GitView, Pane, PullView, Tab, Who, text},
    },
};
use gpui::{
    AnyElement, Context, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ListHorizontalSizingBehavior,
    ParentElement, StatefulInteractiveElement, Styled, UniformListScrollHandle, Window, div, prelude::FluentBuilder, px,
    relative, uniform_list,
};

use gpui_kit::text::TextView;

use super::{GitPage, Look, act, faces_of, split::{self, Split}, tip_of};
use crate::{
    side_pages::widgets,
    ui::{column, flat, icon, row},
};

/// The files listed before the rest are asked for.
const FILES: usize = 12;
/// With this much room a commit's files are beside what it says, not over it.
const BESIDE: f32 = 560.;

/// The diff as it's drawn: where it's scrolled, and its file's colours once they've been worked out.
#[derive(Default)]
pub struct DiffView {
    scroll: UniformListScrollHandle,
    /// Which diff's which file (None: all of them), light or dark, the colours are for.
    of: Option<(Arc<Diff>, Option<usize>, bool)>,
    lines: Rc<Vec<Line>>,
    colours: Rc<Vec<Colours>>,
}

/// A line of the diff as it's listed.
#[derive(Clone, Copy)]
enum Line {
    /// A file's name, over its rows, where every file's listed.
    File(usize),
    /// A row, of the diff's.
    Row(usize),
    /// The diff was cut short here.
    Cut,
}

pub fn dock(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> Option<AnyElement> {
    let parts = match page.state.view.pull.clone() {
        Some(pull) => vec![pull_title(page, &pull, look, cx), pull_said(&pull, look, window, cx)],
        None => commit(page, look, window, cx)?,
    };
    // (a line's colour clear of the round corners: only what's square is clipped)
    let dock = widgets::boxed_list(&look.skin, look.metrics, &look.theme).flex_1().min_h_0().w_full().overflow_hidden().pb(px(8.)).children(parts);
    // (level with the log's rows)
    let around = column().flex_none().h(relative(page.share(Split::Dock).unwrap_or(0.42))).pl(px(4.)).pr(px((look.end - 10.).max(0.) + 4.));
    Some(around.child(split::grip(Split::Dock, look)).child(dock).into_any_element())
}

/// A commit's part of the dock: its title and who made it, what it changed and what it says; or, a file of it picked, that
/// file's diff.
fn commit(page: &mut GitPage, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> Option<Vec<AnyElement>> {
    let view = page.state.view.card.clone()?;
    let theme = &look.theme;
    let empty = |said| widgets::empty(said, theme).into_any_element();
    let top = match (&view.card, view.tab()) {
        (None, _) => row().flex_none().h(px(look.line + 9.)).pr(px(5.)).child(div().flex_1()).child(close(cx)).into_any_element(),
        (Some(card), Tab::Commit) => commit_top(page, card, look, cx),
        (Some(card), tab) => diff_top(card, &tab, look, cx),
    };
    let pane = match view.pane() {
        Pane::Reading => empty(say("git.reading_commit", &[])),
        Pane::Said(said) => empty(said),
        Pane::Commit => summary(page, &view, look, window, cx),
        Pane::File(diff, at) => diff_lines(page, diff, Some(at), look, window, cx),
        Pane::All(diff) => diff_lines(page, diff, None, look, window, cx),
    };
    Some(vec![top, div().flex_1().min_h_0().child(pane).into_any_element()])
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

/// The dock's top: what names it, its title whole, its page on GitHub and the dock's ×; under them who made it.
fn top(lead: Option<AnyElement>, title: String, url: Option<&str>, under: impl IntoElement, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    let tall = look.line + 9.;
    let line = (look.metrics.body * 1.4).round();
    let title = div().line_height(px(line)).font_weight(FontWeight::BOLD).child(title);
    // (after a pill, on a line of its own in a narrow panel)
    let (beside, below) = if look.roomy || lead.is_none() { (Some(title.py(px((tall - line) / 2.))), None) } else { (None, Some(title.pr(px(7.)).pb(px(4.)))) };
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
                .children(lead.map(|lead| row().flex_none().h(px(tall)).child(lead)))
                .child(div().flex_1().min_w_0().children(beside))
                .child(row().flex_none().h(px(tall)).gap(px(8.)).children(url.map(github)).child(close(cx))),
        )
        .children(below)
        .child(row().pr(px(7.)).gap(px(7.)).text_size(px(look.metrics.caption)).text_color(theme.muted_foreground).child(under))
        .into_any_element()
}

/// Who made it, pictured, and what's said of it beside them.
fn people(page: &mut GitPage, author: (&str, &str), co: &[Who], said: String, look: &Look) -> gpui::Div {
    let size = (look.metrics.caption * 1.6).round();
    row().min_w_0().gap(px(7.)).child(faces_of(&mut page.state, author, co, size, look.theme.list)).child(div().min_w_0().child(said))
}

fn pull_title(page: &mut GitPage, view: &PullView, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let number = look.pull("git-dock-pull", &view.pull, text::pr_title(&view.pull, view.repo.as_deref()), cx).into_any_element();
    let under = match &view.page {
        Some(Ok(said)) if !said.author.is_empty() => {
            let by = said.opener();
            people(page, (&by.name, &by.email), &said.co, view.about(), look)
        }
        _ => div().child(view.about()),
    };
    top(Some(number), view.pull.title.clone(), Some(&view.pull.url), under, look, cx)
}

fn commit_top(page: &mut GitPage, card: &Card, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let sha = &card.sha[..card.sha.len().min(7)];
    let by = format!("{} · {}", text::together(&card.author, &card.co), text::time_ago(card.at, text::now()));
    let people = people(page, (&card.author, &card.email), &card.co, by, look);
    let sha = look.wide.then(|| div().flex_none().font_family(look.theme.mono_font_family.clone()).child(sha.to_owned()));
    let under = row().flex_1().min_w_0().child(people.flex_1()).children(sha);
    top(None, GitView::card_title(card).0, card.url.as_deref(), under, look, cx)
}

/// Over a diff: back to the commit, the file's path (or how many there are), its lines added and removed.
fn diff_top(card: &Card, tab: &Tab, look: &Look, cx: &mut Context<GitPage>) -> AnyElement {
    let file = card.files.iter().find(|f| *tab == Tab::File(f.path.clone()));
    let back = flat("git-back")
        .icon(gpui_kit::Icon::empty().path("adwaita/go-previous-symbolic.svg"))
        .tooltip(say("git.back_to_commit", &[]))
        .on_click(act(cx, |view| view.open_tab(Tab::Commit)));
    let line = row().flex_none().h(px(look.line + 9.)).pl(px(5.)).pr(px(5.)).gap(px(8.)).border_b_1().border_color(look.theme.border).whitespace_nowrap();
    let line = line.child(back);
    match file {
        // (cut at its start: a file's name is at its end)
        Some(f) => line.child(div().min_w_0().overflow_hidden().text_ellipsis_start().child(f.named())).child(counts(f, look)),
        None => line.child(look.words("git-whole-total", &GitView::card_total(card))),
    }
    .child(div().flex_1())
    .child(close(cx))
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
    page.width - look.end - if look.wide { page.side() + split::GRIP } else { 0. }
}

/// What a commit changed and what it says: beside each other where there's room, else one under the other.
fn summary(page: &mut GitPage, view: &CardView, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let Some(card) = &view.card else { return div().into_any_element() };
    let beside = across(page, look) >= BESIDE;
    let (files, said) = (files(page, card, look, cx), said(page, card, look, window, cx));
    let part = |id: &'static str| div().id(id).overflow_y_scroll().px(px(12.)).py(px(10.));
    let key = |part: &str| gpui::SharedString::from(format!("{part}:{}", card.sha));
    if beside {
        let files = part("git-files").w(relative(0.42)).flex_none().h_full().border_r_1().border_color(look.theme.border).child(files);
        let said = part("git-said").flex_1().min_w_0().h_full().child(said);
        return div().id(key("git-summary")).size_full().flex().child(files).child(said).into_any_element();
    }
    div().id(key("git-summary")).size_full().child(part("git-both").size_full().child(column().gap(px(12.)).child(files).child(said))).into_any_element()
}

/// How much a commit changed: its files counted, its lines, and each file by its folder, a click away from its diff.
fn files(page: &mut GitPage, card: &Card, look: &Look, cx: &mut Context<GitPage>) -> gpui::Div {
    let (theme, small) = (&look.theme, look.metrics.caption);
    let link = |id: &'static str, said: String| {
        let (ink, hovered) = (look.accent, look.accent.opacity(0.1));
        row().id(id).flex_none().px(px(6.)).py(px(2.)).rounded(px(5.)).text_size(px(small)).text_color(ink).cursor_pointer().hover(move |el| el.bg(hovered)).child(said)
    };
    let mut all = column().w_full().flex_none();
    let whole = (card.files.len() > 1).then(|| {
        link("git-whole-diff", say("git.whole_diff", &[])).on_click(act(cx, |view| view.open_tab(Tab::All)))
    });
    all = all.child(row().w_full().flex_wrap().gap(px(8.)).child(look.words("git-total", &GitView::card_total(card))).child(div().flex_1()).children(whole));
    let every = page.state.all_files.as_ref() == Some(&card.sha) || card.files.len() <= FILES + 3;
    let mut left = if every { usize::MAX } else { FILES };
    for (folder, inside) in core::folders(&card.files) {
        if left == 0 {
            break;
        }
        if !folder.is_empty() {
            let name = div().w_full().min_w_0().overflow_hidden().text_ellipsis_start().whitespace_nowrap();
            all = all.child(name.pt(px(7.)).pb(px(2.)).text_size(px(small)).text_color(theme.muted_foreground).child(format!("{folder}/")));
        }
        for n in inside.into_iter().take(left) {
            left -= 1;
            let f: &FileChange = &card.files[n];
            let (tab, hovered) = (Tab::File(f.path.clone()), look.hovered());
            let name = client_core::side_panel::diff::name_and_folder(&f.path).0.to_owned();
            all = all.child(
                look.row(("git-file", n))
                    .cursor_pointer()
                    .hover(move |el| el.bg(hovered))
                    .tooltip(tip_of(f.named()))
                    .child(div().min_w_0().truncate().child(name))
                    .child(div().flex_1())
                    .child(counts(f, look).into_any_element())
                    .on_click(act(cx, move |view| view.open_tab(tab.clone()))),
            );
        }
    }
    if !every {
        let sha = card.sha.clone();
        let more = link("git-every-file", say("git.every_file", &[("n", card.files.len().into())]));
        all = all.child(div().flex().pt(px(4.)).child(more.on_click(cx.listener(move |page, _, _, cx| {
            page.state.all_files = Some(sha.clone());
            cx.notify();
        }))));
    }
    all
}

/// What the commit says: its message, who and when, what in the chat made it, where it is.
fn said(page: &mut GitPage, card: &Card, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> gpui::Div {
    let small = || div().text_size(px(look.metrics.caption));
    let rest = GitView::card_title(card).1;
    let mut body = column().w_full().flex_none().gap(px(8.));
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
    body.child(small().text_color(look.theme.muted_foreground).child(GitView::card_on(card)))
        .children(pulls)
        .child(small().text_color(look.theme.muted_foreground).font_family(look.theme.mono_font_family.clone()).child(card.sha.clone()))
}

/// A file's rows, or every file's under its name, drawn as they come into sight.
fn diff_lines(page: &mut GitPage, diff: Arc<Diff>, at: Option<usize>, look: &Look, window: &mut Window, cx: &mut Context<GitPage>) -> AnyElement {
    let theme = &look.theme;
    colour(page, &diff, at, theme.mode.is_dark(), cx);
    let shown = &page.state.diff;
    let (scroll, colours, lines) = (shown.scroll.clone(), Rc::clone(&shown.colours), Rc::clone(&shown.lines));
    // (its longest line, which the list is as wide as)
    let files = at.map_or(0..diff.files.len(), |at| at..at + 1);
    let longest = diff.files[files].iter().max_by_key(|f| f.widest.1).map_or(0, |f| f.rows.start + f.widest.0);
    let widest = lines.iter().position(|l| matches!(l, Line::Row(n) if *n == longest)).unwrap_or(0);
    let size = look.metrics.mono * 0.92;
    let line = (size * 1.5).round();
    let mono = theme.mono_font_family.clone();
    let font = window.text_system().resolve_font(&gpui::font(mono.clone()));
    let digit = window.text_system().ch_advance(font, px(size)).map_or(size * 0.6, f32::from);
    let last = lines.iter().filter_map(|l| match l {
        Line::Row(n) => match &diff.rows[*n] {
            Row::Line { old, new, .. } => (*old).max(*new),
            Row::Hunk { .. } => None,
        },
        _ => None,
    });
    let last = last.max();
    let numbers = last.unwrap_or(1).to_string().len().max(3) as f32 * digit + 12.;
    let (wide, muted, accent) = (look.wide, theme.muted_foreground, look.accent);
    let ink = [(Kind::Added, look.added, "diff.added-line"), (Kind::Removed, look.removed, "diff.removed-line")]
        .map(|(kind, ink, ground)| (kind, ink, crate::theme::token_or(ground, ink.opacity(0.16), cx)));
    let count = lines.len();
    let id = format!("git-diff:{}:{at:?}", page.state.view.card.as_ref().map_or("", |c| &c.sha));
    let (added, removed, over) = (look.added, look.removed, theme.foreground.opacity(0.07));
    let row_at = move |n: usize, window: &mut Window, cx: &mut gpui::App| {
        let base = div().w_full().h(px(line)).flex().items_center().whitespace_nowrap();
        let row = match lines[n] {
            Line::Row(at) => &diff.rows[at],
            Line::Cut => return base.pl(px(12.)).text_color(muted).child(say("git.cut_short", &[])).into_any_element(),
            Line::File(at) => {
                let f = &diff.files[at];
                let name = f.was.as_ref().map_or_else(|| f.path.clone(), |was| format!("{was} → {}", f.path));
                let counts = text::delta(f.added as u64, f.removed as u64).into_iter().map(|t| {
                    let ink = if t.tone == Some(text::Tone::Removed) { removed } else { added };
                    div().text_color(ink).child(t.text)
                });
                let binary = f.binary.then(|| div().text_color(muted).child(say("git.binary", &[])));
                return base.bg(over).pl(px(12.)).gap(px(10.)).font_weight(FontWeight::BOLD).child(name).child(row().flex_none().children(counts)).children(binary).into_any_element();
            }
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
    let list = uniform_list("git-diff", count, move |range, window, cx| range.map(|n| row_at(n, window, cx)).collect::<Vec<_>>())
        .with_width_from_item(Some(widest))
        .with_horizontal_sizing_behavior(ListHorizontalSizingBehavior::Unconstrained)
        .track_scroll(&scroll)
        .size_full();
    // (the text's size set around the list: it measures a line before its own is)
    div().size_full().font_family(mono).text_size(px(size)).line_height(px(line)).child(list).into_any_element()
}

/// The file's colours worked out off the thread that draws, for this file in light or dark; another file's from its top.
fn colour(page: &mut GitPage, diff: &Arc<Diff>, at: Option<usize>, dark: bool, cx: &mut Context<GitPage>) {
    let same = |of: &Option<(Arc<Diff>, Option<usize>, bool)>| of.as_ref().is_some_and(|o| Arc::ptr_eq(&o.0, diff) && o.1 == at);
    let view = &mut page.state.diff;
    let shown = same(&view.of);
    if shown && view.of.as_ref().is_some_and(|o| o.2 == dark) {
        return;
    }
    if !shown {
        view.scroll = UniformListScrollHandle::new();
        view.colours = Rc::default();
        let mut lines = Vec::new();
        for (n, f) in diff.files.iter().enumerate().filter(|(n, _)| at.is_none_or(|at| at == *n)) {
            lines.extend(at.is_none().then_some(Line::File(n)));
            lines.extend(f.rows.clone().map(Line::Row));
        }
        // (its last file, if it was cut short there, says so after its last line)
        lines.extend((diff.cut && at.is_none_or(|at| at + 1 == diff.files.len())).then_some(Line::Cut));
        view.lines = Rc::new(lines);
    }
    view.of = Some((Arc::clone(diff), at, dark));
    let diff = Arc::clone(diff);
    cx.spawn(async move |this, cx| {
        let of = Arc::clone(&diff);
        let colours = cx.background_executor().spawn(async move {
            match at {
                Some(at) => of.colours(at, dark),
                // (a file's name over its lines has none)
                None => (0..of.files.len()).flat_map(|at| std::iter::once(Colours::new()).chain(of.colours(at, dark))).collect(),
            }
        }).await;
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
