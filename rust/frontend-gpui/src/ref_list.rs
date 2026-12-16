//! The names' list over a box as an @word's typed (metalook.RefCompleter, widgets.PickList): Baude's chat box and
//! Record's pages (B-52), and the one row every list of names draws (ref_row: widgets.RefRow, ⌘K's too), so they
//! never drift apart. What's searched and where the box is are the host's (AtHost); the list is the same everywhere.

use std::{rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    ref_search::{self, RefItem, RefTarget},
};
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, RenderImage, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, StyledText,
    UniformListScrollHandle, Window, anchored, deferred, div, img, point, prelude::FluentBuilder, px, svg,
    uniform_list,
};
use gpui_kit::{
    ActiveTheme,
    input::{Enter, Escape, IndentInline, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp},
};

use crate::{prefs_kit as kit, ui::row};

/// A row's logo and face: this many px.
pub const ICON_PX: f32 = 18.;
/// A row's height: as compact as pre-Sayonara's PickList (its 3 px above and below a line), GTK's ref-list rows'.
pub const ROW_H: f32 = 24.;
/// The @ list's rows at most (its foot still counts them all).
pub const PICK_LIMIT: usize = 100;
/// A name's letters at most before it's cut in its middle (max_width_chars).
pub const NAME_MOST: usize = 36;
/// The @ list's width, and its rows' height at most before it scrolls.
pub const AT_WIDTH: f32 = 520.;
pub const AT_HEIGHT: f32 = 360.;

/// One row: its name and, for a Bot, its face as the sidebar has it.
#[derive(Clone)]
pub struct Row {
    pub item: RefItem,
    pub face: Option<Arc<RenderImage>>,
}

/// The @ list while an @word's being typed: where its @ is (a byte offset in the box), what's typed after it, what it
/// shows, and whether the arrows have moved the pick (Enter then takes it, even past a space).
pub struct AtList {
    /// The chat whose box it's in (another opened: it's gone).
    pub chat: Option<client_core::state::HostItem>,
    /// The mark it came up for: @ (names), + (pages), # (GitHub's issues and pull requests).
    pub mark: char,
    pub at: usize,
    pub typed: Option<String>,
    pub shown: Rc<Vec<Row>>,
    matched: usize,
    total: usize,
    pub pick: usize,
    pub moved: bool,
    /// Where the pointer first was over the list, and whether it's moved since (resting where the list came up, it
    /// picks nothing: it'd pick the row that came under it and Enter take that).
    rest: Option<Point<Pixels>>,
    live: bool,
    scroll: UniformListScrollHandle,
}

/// text with what was typed lit (bold; letters: letter by letter where a word isn't whole, as ⌘K matches).
pub fn lit(text: &str, words: &[String], letters: bool) -> StyledText {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let bytes: Vec<usize> = text.char_indices().map(|(b, _)| b).chain([text.len()]).collect();
    let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
    let highlights = ref_search::find_spans(text, &words, letters)
        .into_iter()
        .filter(|(a, b)| a < b && *b < bytes.len())
        .map(|(a, b)| (bytes[a]..bytes[b], bold))
        .collect::<Vec<_>>();
    StyledText::new(SharedString::from(text.to_owned())).with_highlights(highlights)
}

/// One name as every list shows it (widgets.RefRow): its logo, or a Bot's face in its place; its name; a dim line on
/// where it is, never its kind (the logo says it); what was typed lit in both.
pub fn ref_row(r: &Row, words: &[String], picked: bool, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let item = &r.item;
    let bot = matches!(&item.target, RefTarget::Chat { .. }) && item.what == say("sidebar.bot", &[]);
    let logo: AnyElement = match (&r.face, &item.target) {
        (Some(face), RefTarget::Chat { .. }) => crate::side_pages::git::shaded(
            gpui::StyledImage::object_fit(img(face.clone()).size_full().rounded_full(), gpui::ObjectFit::Cover),
            ICON_PX,
        ),
        (None, RefTarget::Chat { bot_picture: Some(_), .. }) => crate::side_pages::git::avatar(&item.surface, None, ICON_PX),
        _ if bot => crate::side_pages::git::avatar(&item.surface, None, ICON_PX),
        _ => {
            let file = match item.icon.as_deref() {
                Some("pr_open" | "pr_merged" | "pr_closed") => "merge",
                Some("issue_closed") => "issue",
                Some(other) => other,
                None => "file",
            };
            svg().path(format!("links/{file}.svg")).size(px(ICON_PX)).flex_shrink_0().text_color(theme.foreground).into_any_element()
        }
    };
    let name = middle(&item.surface, NAME_MOST);
    let said = if item.summary != item.what { item.summary.as_str() } else { "" };
    let tip = item.tip.clone().filter(|t| !t.is_empty());
    row()
        .w_full()
        .h(px(ROW_H))
        .px(px(6.))
        .gap(px(8.))
        .rounded(px(6.))
        .when(picked, |r| r.bg(theme.foreground.opacity(0.1)))
        .when(item.faint, |r| r.opacity(0.6))
        .child(div().flex_shrink_0().size(px(ICON_PX)).flex().items_center().justify_center().child(logo))
        .child(div().flex_shrink_0().max_w(px(320.)).overflow_hidden().whitespace_nowrap().child(lit(&name, words, true)))
        .child(
            div()
                .id("about")
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .text_size(px(12.))
                .text_color(theme.muted_foreground)
                .when_some(tip, |d, tip| {
                    d.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                })
                .child(lit(said, words, false)),
        )
}

/// text cut in its middle to n letters at most (… where it's cut).
pub fn middle(text: &str, n: usize) -> String {
    let letters: Vec<char> = text.chars().collect();
    if letters.len() <= n {
        return text.to_owned();
    }
    let head = (n - 1).div_ceil(2);
    let tail = n - 1 - head;
    letters[..head].iter().chain(['…'].iter()).chain(letters[letters.len() - tail..].iter()).collect()
}

/// A window with a box an @ list comes over: where its list is kept, what @ searches, and its rows.
pub trait AtHost: Sized + 'static {
    fn at_list(&mut self) -> &mut Option<AtList>;
    fn at_list_ref(&self) -> Option<&AtList>;
    /// What @ searches now (ref_search::space's), and the host it's from (its names first).
    fn at_space(&self) -> (Vec<RefItem>, String);
    /// The marks that bring a list up as they're typed: @ (names) everywhere; + (the notebook's pages) and # (the
    /// folder's GitHub issues and pull requests) where the host has them (Record's pages: recordnotes').
    fn at_marks(&self) -> &'static str {
        "@"
    }
    /// +'s list for what's typed after the + (client_core::record::pages::link_items), each item's canonical the
    /// link it's written as.
    fn at_pages(&self, _query: &str) -> Vec<RefItem> {
        Vec::new()
    }
    /// #'s list for what's typed after the # (the catalogue's issues and pull requests), each item's canonical what's
    /// written (#123).
    fn at_issues(&self, _query: &str) -> Vec<RefItem> {
        Vec::new()
    }
    /// Rows for items: a Bot's face where the window has it.
    fn at_rows(&self, items: Vec<RefItem>) -> Vec<Row> {
        items.into_iter().map(|item| Row { item, face: None }).collect()
    }
}

/// The @ list followed as the box changes (value and caret now; before: its text before this change, if known): an @
/// typed at a word's start starts it (chat: the box's chat, if it's a chat's); what's typed after it is its search
/// (spaces and all); a new line, the caret back before the @, or the @ gone ends it.
pub fn follow<H: AtHost>(this: &mut H, value: &str, caret: usize, before: Option<&str>, chat: Option<client_core::state::HostItem>) {
    // (an edit at or before the @ moves it, as GTK's mark moves: followed, or the list gone if its @ went)
    if let (Some(l), Some(b)) = (this.at_list().as_mut(), before) {
        let same = b.bytes().zip(value.bytes()).take_while(|(x, y)| x == y).count();
        if same <= l.at {
            let moved = l.at as isize + value.len() as isize - b.len() as isize;
            let mark = l.mark;
            match usize::try_from(moved).ok().filter(|&m| value.get(m..).is_some_and(|t| t.starts_with(mark))) {
                Some(m) => l.at = m,
                _ => *this.at_list() = None,
            }
        }
    }
    // (just typed: one mark more, before the caret; @ and + at a word's start, # wherever it asks (issue_query))
    let marks = this.at_marks();
    let typed_at = caret.checked_sub(1).and_then(|at| {
        let mark = value.get(at..caret)?.chars().next().filter(|c| marks.contains(*c))?;
        let just_typed = before.is_some_and(|b| b.len() + 1 == value.len() && b == format!("{}{}", &value[..at], &value[caret..]));
        let word_start = value[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{\"'".contains(c));
        (just_typed && (mark == '#' || word_start)).then_some((at, mark))
    });
    if let Some((at, mark)) = typed_at {
        *this.at_list() = Some(AtList {
            chat: chat.clone(),
            mark,
            at,
            typed: None,
            shown: Rc::default(),
            matched: 0,
            total: 0,
            pick: 0,
            moved: false,
            rest: None,
            live: false,
            scroll: UniformListScrollHandle::new(),
        });
    }
    let Some((at, mark)) = this.at_list_ref().map(|l| (l.at, l.mark)) else { return };
    let Some(q) = mark_word(value, at, caret, mark) else {
        *this.at_list() = None;
        return;
    };
    if this.at_list_ref().is_some_and(|l| l.typed.as_deref() == Some(q.as_str())) {
        return;
    }
    let (found, matched, total) = match mark {
        '+' => {
            let pages = this.at_pages(&q);
            let n = pages.iter().filter(|p| p.what != "New sub-page").count();
            (pages, n, n)
        }
        // (a line's first # with nothing after it yet waits to see: a heading's, as like as not)
        '#' if q.is_empty() && value[value[..at].rfind('\n').map_or(0, |n| n + 1)..at].trim().is_empty() => (Vec::new(), 0, 0),
        '#' => {
            let issues = this.at_issues(&q);
            let n = issues.len();
            (issues, n, n)
        }
        _ => {
            let (items, host) = this.at_space();
            let (found, matched) = ref_search::search(&items, &q, PICK_LIMIT, &host);
            (found, matched, items.len())
        }
    };
    let rows = this.at_rows(found);
    if let Some(l) = this.at_list().as_mut() {
        l.shown = Rc::new(rows);
        l.matched = matched;
        l.total = total;
        l.pick = 0;
        l.typed = Some(q);
        l.scroll.scroll_to_item(0, ScrollStrategy::Top);
    }
}

/// What's been typed after the list's mark at byte at, the caret at caret, if it's still asking (else the list goes):
/// @'s word (ref_search::at_word); +'s page name (letters, digits, . - _ :); #'s query where issue_query says it
/// asks, on its line.
fn mark_word(value: &str, at: usize, caret: usize, mark: char) -> Option<String> {
    match mark {
        '+' => {
            let typed = value.get(at + 1..caret.max(at + 1))?;
            (value.get(at..at + 1) == Some("+") && typed.chars().all(|c| c.is_alphanumeric() || "_.-:".contains(c)))
                .then(|| typed.to_owned())
        }
        '#' => {
            let line_start = value[..at].rfind('\n').map_or(0, |n| n + 1);
            let before = value.get(line_start..caret)?;
            (value.get(at..at + 1) == Some("#") && caret > at)
                .then(|| client_core::record::pages::issue_query(before, at - line_start))
                .flatten()
        }
        _ => ref_search::at_word(value, at, caret),
    }
}

/// The @ list's shown (it has rows, and the box knows where its @ is drawn): only then does it take keys.
pub fn up<H: AtHost>(this: &H, input: &Entity<InputState>, cx: &App) -> bool {
    this.at_list_ref().is_some_and(|l| !l.shown.is_empty() && input.read(cx).bounds_for_offset(l.at).is_some())
}

pub fn step<H: AtHost>(this: &mut H, step: isize, cx: &mut Context<H>) {
    if let Some(l) = this.at_list().as_mut()
        && !l.shown.is_empty()
    {
        l.pick = (l.pick as isize + step).clamp(0, l.shown.len() as isize - 1) as usize;
        l.scroll.scroll_to_item(l.pick, ScrollStrategy::Nearest);
        l.moved = true;
        cx.notify();
    }
}

/// The picked name in place of the @word (@name, @{a name} with spaces), a space after it.
pub fn accept<H: AtHost>(this: &mut H, input: &Entity<InputState>, at: usize, window: &mut Window, cx: &mut Context<H>) {
    let Some(list) = this.at_list().take() else { return };
    let Some(row) = list.shown.get(at) else { return };
    let name = match list.mark {
        // (a page: as a link from here is written (+Ideas for a sub-page); an issue: its number)
        '+' => format!("[[{}]] ", row.item.canonical),
        '#' => format!("{} ", row.item.canonical),
        _ => ref_search::mention(&row.item),
    };
    input.update(cx, |input, cx| {
        let caret = input.cursor();
        input.replace_range(list.at..caret.max(list.at), name, window, cx);
    });
    cx.notify();
}

/// A box's keys while its @ list is up (for a box with no / list: Record's pages): Up/Down/Page move the pick, Tab or
/// Enter take it, Esc leaves it; ⌘Enter / Ctrl+Enter always passes, and Enter's the box's own while what's typed
/// after the @ is more than a word, till the arrows move to a pick (chatinput.ChatRefCompleter). Otherwise Enter
/// continues a list, as a page's box does.
pub fn keys<H: AtHost>(el: gpui::Stateful<gpui::Div>, input: &Entity<InputState>, cx: &mut Context<H>) -> gpui::Stateful<gpui::Div> {
    let (i1, i2, i3) = (input.clone(), input.clone(), input.clone());
    let step_by = move |by: isize, input: Entity<InputState>| {
        move |this: &mut H, _: &dyn std::any::Any, _: &mut Window, cx: &mut Context<H>| {
            if up(this, &input, cx) {
                step(this, by, cx);
                cx.stop_propagation();
            }
        }
    };
    let (u, d, pu, pd) = (step_by(-1, input.clone()), step_by(1, input.clone()), step_by(-10, input.clone()), step_by(10, input.clone()));
    el.capture_action(cx.listener(move |this, a: &MoveUp, w, cx| u(this, a, w, cx)))
        .capture_action(cx.listener(move |this, a: &MoveDown, w, cx| d(this, a, w, cx)))
        .capture_action(cx.listener(move |this, a: &MovePageUp, w, cx| pu(this, a, w, cx)))
        .capture_action(cx.listener(move |this, a: &MovePageDown, w, cx| pd(this, a, w, cx)))
        .capture_action(cx.listener(move |this, _: &IndentInline, window, cx| {
            if up(this, &i1, cx) {
                let at = this.at_list_ref().map_or(0, |l| l.pick);
                accept(this, &i1, at, window, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(move |this, enter: &Enter, window, cx| {
            if !up(this, &i2, cx) {
                return;
            }
            let words = this.at_list_ref().is_some_and(|l| !l.moved && l.typed.as_deref().is_some_and(|q| q.trim().contains(' ')));
            if enter.secondary || words {
                *this.at_list() = None;
                return;
            }
            let at = this.at_list_ref().map_or(0, |l| l.pick);
            accept(this, &i2, at, window, cx);
            cx.stop_propagation();
        }))
        .capture_action(cx.listener(move |this, _: &Escape, _, cx| {
            let shown = up(this, &i3, cx);
            if this.at_list().take().is_some() && shown {
                cx.notify();
                cx.stop_propagation();
            }
        }))
}

/// The @ list over the box, its left on the @'s.
pub fn view<H: AtHost>(this: &H, input: &Entity<InputState>, cx: &mut Context<H>) -> Option<AnyElement> {
    let l = this.at_list_ref().filter(|l| !l.shown.is_empty())?;
    let spot = input.read(cx).bounds_for_offset(l.at)?;
    let input = input.clone();
    let theme = cx.theme().clone();
    let words: Rc<Vec<String>> = Rc::new(l.typed.clone().unwrap_or_default().split_whitespace().map(str::to_owned).collect());
    let (shown, pick, live) = (l.shown.clone(), l.pick, l.live);
    let host = cx.entity().downgrade();
    let height = (shown.len() as f32 * ROW_H).min(AT_HEIGHT);
    let list = uniform_list("at-list", shown.len(), move |range, _, cx| {
        range
            .map(|i| {
                let (s, input) = (host.clone(), input.clone());
                ref_row(&shown[i], &words, i == pick, cx).id(("at-row", i)).when(live, |r| {
                    r.cursor_pointer().on_click(move |_, window, cx| {
                        let _ = s.update(cx, |this, cx| accept(this, &input, i, window, cx));
                    })
                })
            })
            .collect()
    })
    .track_scroll(&l.scroll)
    .h(px(height));
    // (+'s: how many pages, or that none's named that yet (recordnotes'); the rest: matched out of all)
    let count = match (l.mark, l.matched) {
        ('+', 0) => "No page named that yet".to_owned(),
        ('+', 1) => "1 page".to_owned(),
        ('+', n) => format!("{n} pages"),
        _ => say("glossary.count", &[("matched", (l.matched as i64).into()), ("total", (l.total as i64).into())]),
    };
    let pop = kit::column()
        .id("at-pop")
        .w(px(AT_WIDTH))
        .p(px(4.))
        .gap(px(4.))
        .rounded(px(10.))
        .bg(theme.popover)
        .shadow_lg()
        .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
            let Some(l) = this.at_list().as_mut() else { return };
            match l.rest {
                None => l.rest = Some(ev.position),
                Some(r) if !l.live && (f32::from(ev.position.x - r.x).abs() + f32::from(ev.position.y - r.y).abs()) > 2. => {
                    l.live = true;
                    cx.notify();
                }
                _ => {}
            }
        }))
        .child(list)
        .child(div().w_full().flex().justify_end().text_size(px(12.)).text_color(theme.muted_foreground).child(count));
    Some(
        deferred(
            anchored()
                .position(point(spot.origin.x - px(10.), spot.origin.y - px(6.)))
                .anchor(gpui::Anchor::BottomLeft)
                .snap_to_window_with_margin(px(8.))
                .child(pop),
        )
        .with_priority(2)
        .into_any_element(),
    )
}

/// A name's card (recordhosts.ref_card), the pointer over it in a page: its row as the lists draw it (logo, name,
/// where it is) and what it is, just under the pointer.
pub fn card(row: &Row, at: Point<Pixels>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let item = &row.item;
    let about = [item.what.as_str(), item.tip.as_deref().unwrap_or_default()]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    deferred(
        anchored().position(point(at.x, at.y + px(14.))).snap_to_window_with_margin(px(8.)).child(
            div()
                .id("name-card")
                .w(px(AT_WIDTH * 0.75))
                .p(px(4.))
                .flex()
                .flex_col()
                .gap(px(2.))
                .rounded(px(10.))
                .bg(theme.popover)
                .shadow_lg()
                .occlude()
                .child(ref_row(row, &[], false, cx))
                .when(!about.is_empty(), |el| {
                    el.child(div().px(px(6.)).pb(px(2.)).text_size(px(12.)).text_color(theme.muted_foreground).child(about))
                }),
        ),
    )
    .with_priority(3)
    .into_any_element()
}
