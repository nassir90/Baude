//! The names' list over a box as an @word's typed: Baude's chat box and
//! Record's pages (B-52), and the one row every list of names draws (ref_row, ⌘K's too), so they
//! never drift apart. What's searched and where the box is are the host's (AtHost); the list is the same everywhere.

use std::{rc::Rc, sync::Arc};

use client_core::{
    caret_list::{Followed, Found, MarkList},
    copy::say,
    ref_search::{self, RefItem, RefTarget},
};
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement,
    Pixels, Point, RenderImage, ScrollStrategy, SharedString, StatefulInteractiveElement, Styled, StyledText,
    UniformListScrollHandle, Window, deferred, div, img, point, prelude::FluentBuilder, px, svg,
    uniform_list,
};
use gpui_kit::anchored;
use gpui_kit::{
    ActiveTheme,
    input::{Enter, Escape, IndentInline, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp},
};

use crate::ui::row;

/// A row's logo and face: this many px.
pub const ICON_PX: f32 = 18.;
/// A row's height: compact (3 px above and below a line).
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

/// The list while an @word's being typed (client_core::caret_list), and how it's drawn here.
pub struct AtList {
    /// The chat whose box it's in (another opened: it's gone).
    pub chat: Option<client_core::state::HostItem>,
    list: MarkList,
    pub shown: Rc<Vec<Row>>,
    /// Where the pointer first was over the list, and whether it's moved since (resting where the list came up, it
    /// picks nothing: it'd pick the row that came under it and Enter take that).
    rest: Option<Point<Pixels>>,
    live: bool,
    scroll: UniformListScrollHandle,
}

impl std::ops::Deref for AtList {
    type Target = MarkList;

    fn deref(&self) -> &MarkList {
        &self.list
    }
}

impl std::ops::DerefMut for AtList {
    fn deref_mut(&mut self) -> &mut MarkList {
        &mut self.list
    }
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

/// One name as every list shows it: its logo, or a Bot's face in its place; its name; a dim line on
/// where it is, never its kind (the logo says it); what was typed lit in both.
pub fn ref_row(r: &Row, words: &[String], picked: bool, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let item = &r.item;
    let bot = matches!(&item.target, RefTarget::Chat { .. }) && item.what == say("sidebar.bot", &[]);
    let logo: AnyElement = match (&r.face, &item.target) {
        (Some(face), RefTarget::Chat { .. }) => crate::faces::shaded(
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
    let name = middle(item.label.as_deref().unwrap_or(&item.surface), NAME_MOST);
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
    /// What @ finds for what's typed, best first, at most limit; how many matched, and out of how many
    /// (ref_search::search over the chats and the folder's names).
    fn at_search(&self, query: &str, limit: usize) -> (Vec<RefItem>, usize, usize);
    /// Whether the folder's names are still coming (the dots at a list's foot).
    fn names_loading(&self) -> bool {
        false
    }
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

/// The list followed as the box changes (MarkList::follow; chat: the box's chat, if it's a chat's), its rows made.
pub fn follow<H: AtHost>(this: &mut H, value: &str, caret: usize, before: Option<&str>, chat: Option<client_core::state::HostItem>) {
    let mut was = this.at_list().take();
    let list = was.as_mut().map(|l| std::mem::take(&mut l.list));
    let search = |mark: char, q: &str| match mark {
        '+' => {
            let pages = this.at_pages(q);
            let n = ref_search::pages_found(&pages);
            Found { items: pages, matched: n, total: n }
        }
        '#' => Found::all(this.at_issues(q)),
        _ => {
            let (items, matched, total) = this.at_search(q, PICK_LIMIT);
            Found { items, matched, total }
        }
    };
    let Some((list, followed)) = MarkList::follow(list, value, caret, before, this.at_marks(), search) else { return };
    let mut now = match was.filter(|_| followed != Followed::Begun) {
        Some(was) => AtList { list, ..was },
        None => AtList { chat, list, shown: Rc::default(), rest: None, live: false, scroll: UniformListScrollHandle::new() },
    };
    if followed != Followed::Same {
        now.shown = Rc::new(this.at_rows(now.items.to_vec()));
    }
    // (names that came leave the list where it's been scrolled to)
    match followed {
        Followed::Begun | Followed::Typed => now.scroll.scroll_to_item(now.pick, ScrollStrategy::Top),
        Followed::Refreshed if now.moved => now.scroll.scroll_to_item(now.pick, ScrollStrategy::Nearest),
        _ => {}
    }
    *this.at_list() = Some(now);
}

/// The @ list's shown (it has rows, and the box knows where its @ is drawn): only then does it take keys.
pub fn up<H: AtHost>(this: &H, input: &Entity<InputState>, cx: &App) -> bool {
    this.at_list_ref().is_some_and(|l| !l.shown.is_empty() && input.read(cx).bounds_for_offset(l.at).is_some())
}

pub fn step<H: AtHost>(this: &mut H, step: isize, cx: &mut Context<H>) {
    if let Some(l) = this.at_list().as_mut()
        && l.step(step)
    {
        l.scroll.scroll_to_item(l.pick, ScrollStrategy::Nearest);
        cx.notify();
    }
}

/// The picked name in place of the @word (@name, @{a name} with spaces), a space after it.
pub fn accept<H: AtHost>(this: &mut H, input: &Entity<InputState>, at: usize, window: &mut Window, cx: &mut Context<H>) {
    let Some(list) = this.at_list().take() else { return };
    input.update(cx, |input, cx| {
        if let Some((range, name)) = list.put(at, input.cursor()) {
            input.replace_range(range, name, window, cx);
        }
    });
    cx.notify();
}

/// A box's keys while its @ list is up (for a box with no / list: Record's pages): Up/Down/Page move the pick, Tab or
/// Enter take it, Esc leaves it; ⌘Enter / Ctrl+Enter always passes, and Enter's the box's own while what's typed
/// after the @ is more than a word, till the arrows move to a pick. Otherwise Enter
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
            if enter.secondary || this.at_list_ref().is_some_and(|l| !l.enter_takes()) {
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

/// Where the words a list's for are, from its mark at byte `at` to the caret: they may have gone onto another line.
pub fn written(input: &InputState, at: usize) -> Option<gpui::Bounds<Pixels>> {
    let mut words = input.bounds_for_offset(at)?;
    if let Some(caret) = input.bounds_for_offset(input.cursor()) {
        words.size.height = words.size.height.max(caret.bottom() - words.top());
    }
    Some(words)
}

/// The @ list by its line, its left on the @'s.
pub fn view<H: AtHost>(this: &H, input: &Entity<InputState>, window: &Window, cx: &mut Context<H>) -> Option<AnyElement> {
    // (nothing of the name yet, with more to come: the foot and its dots, for a word and not a sentence)
    let l = this.at_list_ref().filter(|l| l.shows(this.names_loading()))?;
    let spot = written(input.read(cx), l.at)?;
    let input = input.clone();
    let words: Rc<Vec<String>> = Rc::new(l.typed.clone().unwrap_or_default().split_whitespace().map(str::to_owned).collect());
    let (shown, pick, live) = (l.shown.clone(), l.pick, l.live);
    let host = cx.entity().downgrade();
    let rows = shown.len();
    let list = uniform_list("at-list", rows, move |range, _, cx| {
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
    .track_scroll(&l.scroll);
    // (+'s: how many pages, or that none's named that yet (recordnotes'); the rest: matched out of all)
    let count = ref_search::list_foot(l.mark, l.matched, l.total);
    let moved = cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
            let Some(l) = this.at_list().as_mut() else { return };
            match l.rest {
                None => l.rest = Some(ev.position),
                Some(r) if !l.live && (f32::from(ev.position.x - r.x).abs() + f32::from(ev.position.y - r.y).abs()) > 2. => {
                    l.live = true;
                    cx.notify();
                }
                _ => {}
            }
        });
    Some(crate::ui::caret_list("at-pop", AT_WIDTH, spot, list, rows, count, l.mark == '@' && this.names_loading(), |pop| pop.on_mouse_move(moved), window, cx))
}

/// A name's card, the pointer over it in a page: its row as the lists draw it (logo, name,
/// where it is) and what it is, just under the pointer.
pub fn card(row: &Row, at: Point<Pixels>, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let item = &row.item;
    let about = ref_search::card_about(item);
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
