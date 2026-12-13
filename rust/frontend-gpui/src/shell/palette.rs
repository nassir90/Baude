//! ⌘K (pickers.RefPalette) and the @ list over the box (metalook.RefCompleter, widgets.PickList), as GTK's
//! palette.rs: the same names (client_core::ref_search), each drawn by the one row both use (ref_row: widgets.RefRow),
//! so they never drift apart.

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
    input::{Enter, Escape, IndentInline, Input, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp},
};

use super::{Shell, area::Overlay, prefs_kit as kit, prefs_kit::Look, view::row};

/// A row's logo and face: this many px.
const ICON_PX: f32 = 18.;
/// A row's height (.ref-list's rows: a fixed height, so long lists scroll smoothly).
/// A row's height: as compact as pre-Sayonara's PickList (its 3 px above and below a line), GTK's ref-list rows'.
const ROW_H: f32 = 24.;
/// The @ list's rows at most (its foot still counts them all).
const PICK_LIMIT: usize = 100;
/// A name's letters at most before it's cut in its middle (max_width_chars).
const NAME_MOST: usize = 36;
/// The @ list's width, and its rows' height at most before it scrolls.
const AT_WIDTH: f32 = 520.;
const AT_HEIGHT: f32 = 360.;

/// One row: its name and, for a Bot, its face as the sidebar has it.
#[derive(Clone)]
pub(super) struct Row {
    item: RefItem,
    face: Option<Arc<RenderImage>>,
}

/// ⌘K open: its search, what it searches, what it shows now.
pub(super) struct Palette {
    query: Entity<InputState>,
    items: Rc<Vec<RefItem>>,
    host: String,
    /// What was searched for last (None: not yet).
    typed: Option<String>,
    shown: Rc<Vec<Row>>,
    matched: usize,
    pick: usize,
    scroll: UniformListScrollHandle,
}

/// The @ list while an @word's being typed: where its @ is (a byte offset in the box), what's typed after it, what it
/// shows, and whether the arrows have moved the pick (Enter then takes it, even past a space).
pub(super) struct AtList {
    /// The chat whose box it's in (another opened: it's gone).
    chat: Option<client_core::state::HostItem>,
    at: usize,
    typed: Option<String>,
    shown: Rc<Vec<Row>>,
    matched: usize,
    total: usize,
    pick: usize,
    moved: bool,
    /// Where the pointer first was over the list, and whether it's moved since (resting where the list came up, it
    /// picks nothing: it'd pick the row that came under it and Enter take that).
    rest: Option<Point<Pixels>>,
    live: bool,
    scroll: UniformListScrollHandle,
}

/// text with what was typed lit (bold; letters: letter by letter where a word isn't whole, as ⌘K matches).
fn lit(text: &str, words: &[String], letters: bool) -> StyledText {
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
fn ref_row(r: &Row, words: &[String], picked: bool, cx: &App) -> gpui::Div {
    let theme = cx.theme();
    let item = &r.item;
    let bot = matches!(&item.target, RefTarget::Chat { .. }) && item.what == say("sidebar.bot", &[]);
    let logo: AnyElement = match (&r.face, &item.target) {
        (Some(face), RefTarget::Chat { .. }) => super::side_panel::git::shaded(
            gpui::StyledImage::object_fit(img(face.clone()).size_full().rounded_full(), gpui::ObjectFit::Cover),
            ICON_PX,
        ),
        (None, RefTarget::Chat { bot_picture: Some(_), .. }) => kit::avatar(&item.surface, ICON_PX),
        _ if bot => kit::avatar(&item.surface, ICON_PX),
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
    let name = super::attachments::middle(&item.surface, NAME_MOST);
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

impl Shell {
    /// Rows for items, a Bot's face as the sidebar has fetched it.
    fn rows_of(&self, items: Vec<RefItem>) -> Vec<Row> {
        items
            .into_iter()
            .map(|item| {
                let face = match &item.target {
                    RefTarget::Chat { item: chat, bot_picture: Some(stamp) } => {
                        self.bot_pictures.get(&(chat.host.clone(), chat.id.clone(), stamp.clone())).cloned()
                    }
                    _ => None,
                };
                Row { item, face }
            })
            .collect()
    }

    /// What ⌘K and @ search now.
    fn ref_space(&self) -> (Vec<RefItem>, String) {
        let open = self.view.selected_chat.clone();
        self.network.read(|app| ref_search::space(app, open.as_ref()))
    }

    /// A name opened: a chat, opened; a name, at its card on the Signal page (as its link opens it).
    fn open_ref_item(&mut self, item: &RefItem, window: &mut Window, cx: &mut Context<Self>) {
        match &item.target {
            RefTarget::Chat { item: chat, .. } => self.open_chat(chat.clone(), window, cx),
            RefTarget::Name { .. } => super::side_panel::signal::show_ref(self, &item.surface, cx),
        }
        cx.notify();
    }

    /// ⌘K / Ctrl+K: every name, searched as you type (each word, any order, best first), Up/Down/Page keys pick,
    /// Enter or a click opens it, Esc closes; "matched out of total" at its foot (pickers.RefPalette).
    pub(super) fn open_palette(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        // (one at a time: ⌘K in it again just leaves it be)
        if matches!(self.area.overlays.last(), Some(Overlay::Palette)) {
            return;
        }
        self.at_list = None;
        let (items, host) = self.ref_space();
        let input = self.input(&say("common.search", &[]), query, window, cx);
        input.update(cx, |i, cx| i.focus(window, cx));
        self.palette = Some(Palette {
            query: input,
            items: Rc::new(items),
            host,
            typed: None,
            shown: Rc::default(),
            matched: 0,
            pick: 0,
            scroll: UniformListScrollHandle::new(),
        });
        self.area.overlays.push(Overlay::Palette);
        cx.notify();
    }

    pub(super) fn on_open_palette(&mut self, _: &super::main_menu::OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette("", window, cx);
    }

    fn palette_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(p) = self.palette.as_mut()
            && !p.shown.is_empty()
        {
            p.pick = (p.pick as isize + step).clamp(0, p.shown.len() as isize - 1) as usize;
            p.scroll.scroll_to_item(p.pick, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn palette_choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(row) = self.palette.as_ref().and_then(|p| p.shown.get(at).cloned()) else { return };
        if matches!(self.area.overlays.last(), Some(Overlay::Palette)) {
            self.close_overlay(cx);
        }
        self.palette = None;
        self.open_ref_item(&row.item, window, cx);
    }

    /// ⌘K's dialog, searched again when what's typed has changed.
    pub(super) fn palette_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(p) = self.palette.as_ref() else { return div().into_any_element() };
        let q = p.query.read(cx).value().to_string();
        if p.typed.as_deref() != Some(q.as_str()) {
            let (found, matched) = ref_search::search(&p.items, &q, ref_search::SEARCH_LIMIT, &p.host);
            let rows = self.rows_of(found);
            if let Some(p) = self.palette.as_mut() {
                p.shown = Rc::new(rows);
                p.matched = matched;
                p.pick = 0;
                p.typed = Some(q.clone());
                p.scroll.scroll_to_item(0, ScrollStrategy::Top);
            }
        }
        let Some(p) = self.palette.as_ref() else { return div().into_any_element() };
        let words: Rc<Vec<String>> = Rc::new(q.split_whitespace().map(str::to_owned).collect());
        let (shown, pick) = (p.shown.clone(), p.pick);
        let shell = cx.entity().downgrade();
        let list = uniform_list("palette-list", shown.len(), move |range, _, cx| {
            range
                .map(|i| {
                    let s = shell.clone();
                    ref_row(&shown[i], &words, i == pick, cx)
                        .id(("palette-row", i))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            let _ = s.update(cx, |this, cx| this.palette_choose(i, window, cx));
                        })
                })
                .collect()
        })
        .track_scroll(&p.scroll)
        .flex_1();
        let count = say("glossary.count", &[("matched", (p.matched as i64).into()), ("total", (p.items.len() as i64).into())]);
        let body = kit::column()
            .size_full()
            .gap(px(4.))
            .px(px(6.))
            .pt(px(8.))
            .pb(px(6.))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.palette_step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.palette_step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageUp, _, cx| {
                this.palette_step(-10, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MovePageDown, _, cx| {
                this.palette_step(10, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                let at = this.palette.as_ref().map_or(0, |p| p.pick);
                this.palette_choose(at, window, cx);
                cx.stop_propagation();
            }))
            .child(Input::new(&p.query))
            .child(div().flex_1().min_h_0().flex().flex_col().child(list))
            .child(div().w_full().flex().justify_end().text_size(px(12.)).text_color(look.dim).child(count));
        // (no title over it: the search is its top, as the owner has it)
        kit::dialog("palette", 760., Some(520.), div(), body.into_any_element(), look).into_any_element()
    }

    /// The @ list followed as the box changes: an @ typed at a word's start starts it; what's typed after it is its
    /// search (spaces and all); a new line, the caret back before the @, or the @ gone ends it.
    pub(super) fn at_list_follow(&mut self, cx: &mut Context<Self>) {
        let (value, caret) = {
            let input = self.composer.read(cx);
            (input.value().to_string(), input.cursor())
        };
        if self.at_last.as_ref().is_some_and(|(v, c)| *v == value && *c == caret) {
            return;
        }
        let before = self.at_last.replace((value.clone(), caret)).map(|(v, _)| v);
        // (and the / list, from the same change)
        self.slash_list_follow(&value, caret, before.as_deref(), cx);
        // (another chat's box: its list isn't this one's)
        if self.at_list.as_ref().is_some_and(|l| l.chat != self.view.selected_chat) {
            self.at_list = None;
        }
        // (an edit at or before the @ moves it, as GTK's mark moves: followed, or the list gone if its @ went)
        if let (Some(l), Some(b)) = (self.at_list.as_mut(), before.as_deref()) {
            let same = b.bytes().zip(value.bytes()).take_while(|(x, y)| x == y).count();
            if same <= l.at {
                let moved = l.at as isize + value.len() as isize - b.len() as isize;
                match usize::try_from(moved).ok().filter(|&m| value.get(m..).is_some_and(|t| t.starts_with('@'))) {
                    Some(m) => l.at = m,
                    _ => self.at_list = None,
                }
            }
        }
        // (just typed: one @ more, before the caret, at a word's start)
        let typed_at = caret.checked_sub(1).filter(|&at| {
            value.get(at..caret) == Some("@")
                && before.as_deref().is_some_and(|b| b.len() + 1 == value.len() && b == format!("{}{}", &value[..at], &value[caret..]))
                && ref_search::at_starts_word(&value, at)
        });
        if let Some(at) = typed_at {
            self.at_list = Some(AtList {
                chat: self.view.selected_chat.clone(),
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
        let Some(at) = self.at_list.as_ref().map(|l| l.at) else { return };
        let Some(q) = ref_search::at_word(&value, at, caret) else {
            self.at_list = None;
            return;
        };
        if self.at_list.as_ref().is_some_and(|l| l.typed.as_deref() == Some(q.as_str())) {
            return;
        }
        let (items, host) = self.ref_space();
        let (found, matched) = ref_search::search(&items, &q, PICK_LIMIT, &host);
        let rows = self.rows_of(found);
        if let Some(l) = self.at_list.as_mut() {
            l.shown = Rc::new(rows);
            l.matched = matched;
            l.total = items.len();
            l.pick = 0;
            l.typed = Some(q);
            l.scroll.scroll_to_item(0, ScrollStrategy::Top);
        }
    }

    /// The @ list's shown (it has rows, and the box knows where its @ is drawn): only then does it take keys.
    fn at_list_up(&self, cx: &App) -> bool {
        self.at_list.as_ref().is_some_and(|l| !l.shown.is_empty() && self.composer.read(cx).bounds_for_offset(l.at).is_some())
    }

    fn at_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(l) = self.at_list.as_mut()
            && !l.shown.is_empty()
        {
            l.pick = (l.pick as isize + step).clamp(0, l.shown.len() as isize - 1) as usize;
            l.scroll.scroll_to_item(l.pick, ScrollStrategy::Nearest);
            l.moved = true;
            cx.notify();
        }
    }

    /// The picked name in place of the @word (@name, @{a name} with spaces), a space after it.
    fn at_accept(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.at_list.take() else { return };
        let Some(row) = list.shown.get(at) else { return };
        let name = ref_search::mention(&row.item);
        let composer = self.composer.clone();
        composer.update(cx, |input, cx| {
            let caret = input.cursor();
            input.replace_range(list.at..caret.max(list.at), name, window, cx);
        });
        cx.notify();
    }

    /// The box's keys while the @ list is up: Up/Down/Page move the pick, Tab or Enter take it, Esc leaves it.
    /// ⌘Enter / Ctrl+Enter always sends, and Enter's a new line while what's typed after the @ is more than a word,
    /// till the arrows move to a pick (chatinput.ChatRefCompleter).
    pub(super) fn at_keys(&self, el: gpui::Div, cx: &mut Context<Self>) -> gpui::Div {
        // (an undo or redo puts back what it puts back: bullets not made again over it)
        el.capture_action(cx.listener(|this, _: &gpui_kit::input::Undo, _, _| this.undoing = true))
        .capture_action(cx.listener(|this, _: &gpui_kit::input::Redo, _, _| this.undoing = true))
        .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
            if this.slash_list_up(cx) {
                this.slash_step(-1, cx);
                return cx.stop_propagation();
            }
            if this.at_list_up(cx) {
                this.at_step(-1, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
            if this.slash_list_up(cx) {
                this.slash_step(1, cx);
                return cx.stop_propagation();
            }
            if this.at_list_up(cx) {
                this.at_step(1, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &MovePageUp, _, cx| {
            if this.slash_list_up(cx) {
                this.slash_step(-10, cx);
                return cx.stop_propagation();
            }
            if this.at_list_up(cx) {
                this.at_step(-10, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &MovePageDown, _, cx| {
            if this.slash_list_up(cx) {
                this.slash_step(10, cx);
                return cx.stop_propagation();
            }
            if this.at_list_up(cx) {
                this.at_step(10, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, _: &IndentInline, window, cx| {
            if this.slash_list_up(cx) {
                let at = this.slash_list.as_ref().map_or(0, |l| l.pick);
                this.slash_accept(at, window, cx);
                return cx.stop_propagation();
            }
            if this.at_list_up(cx) {
                let at = this.at_list.as_ref().map_or(0, |l| l.pick);
                this.at_accept(at, window, cx);
                cx.stop_propagation();
            }
        }))
        .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
            // (the / list's pick put in on Enter; ⌘Enter / Ctrl+Enter sends as ever)
            if this.slash_list_up(cx) && !enter.secondary {
                let at = this.slash_list.as_ref().map_or(0, |l| l.pick);
                this.slash_accept(at, window, cx);
                return cx.stop_propagation();
            }
            if !this.at_list_up(cx) {
                // (Enter on a list item: the next item, its number the next; on an empty one, its marker taken away:
                // client_core::composer::continue_list, as GTK's box; ⌘Enter / Ctrl+Enter sends as ever)
                // (not while an input method composes, nor over a selection (Enter replaces it), as bullets_follow)
                let composer = this.composer.clone();
                let busy = composer.read(cx).is_composing() || composer.read(cx).has_selection();
                if !enter.secondary && !busy {
                    let (value, cursor) = {
                        let c = composer.read(cx);
                        (c.value().to_string(), c.cursor())
                    };
                    let caret = value[..cursor.min(value.len())].chars().count();
                    if let Some((text, at)) = client_core::composer::continue_list(&value, caret) {
                        // (put in as an edit, what differs between the two (the next item's marker, or the empty one
                        // taken away), so undo has it, rather than the whole text set again)
                        let head = value.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
                        let head = (0..=head).rev().find(|&h| value.is_char_boundary(h) && text.is_char_boundary(h)).unwrap_or(0);
                        let tail = value[head..].bytes().rev().zip(text[head..].bytes().rev()).take_while(|(a, b)| a == b).count();
                        let tail = (0..=tail).rev().find(|&t| value.is_char_boundary(value.len() - t) && text.is_char_boundary(text.len() - t)).unwrap_or(0);
                        let put = text[head..text.len() - tail].to_owned();
                        let byte = text.char_indices().nth(at).map_or(text.len(), |(b, _)| b);
                        composer.update(cx, |c, cx| {
                            c.replace_range(head..value.len() - tail, put, window, cx);
                            c.set_cursor(byte, window, cx);
                        });
                        cx.stop_propagation();
                    }
                }
                return;
            }
            let words = this.at_list.as_ref().is_some_and(|l| !l.moved && l.typed.as_deref().is_some_and(|q| q.trim().contains(' ')));
            if enter.secondary || words {
                this.at_list = None;
                return;
            }
            let at = this.at_list.as_ref().map_or(0, |l| l.pick);
            this.at_accept(at, window, cx);
            cx.stop_propagation();
        }))
        .capture_action(cx.listener(|this, _: &Escape, _, cx| {
            if this.slash_list_up(cx) {
                this.slash_list = None;
                cx.notify();
                return cx.stop_propagation();
            }
            // (a list that isn't shown ends quietly, Esc going on to what else it closes)
            let up = this.at_list_up(cx);
            if this.at_list.take().is_some() && up {
                cx.notify();
                cx.stop_propagation();
            }
        }))
    }

    /// The @ list over the box, its left on the @'s.
    pub(super) fn at_list_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.at_list.as_ref().filter(|l| !l.shown.is_empty())?;
        let spot = self.composer.read(cx).bounds_for_offset(l.at)?;
        let theme = cx.theme().clone();
        let words: Rc<Vec<String>> = Rc::new(l.typed.clone().unwrap_or_default().split_whitespace().map(str::to_owned).collect());
        let (shown, pick, live) = (l.shown.clone(), l.pick, l.live);
        let shell = cx.entity().downgrade();
        let height = (shown.len() as f32 * ROW_H).min(AT_HEIGHT);
        let list = uniform_list("at-list", shown.len(), move |range, _, cx| {
            range
                .map(|i| {
                    let s = shell.clone();
                    ref_row(&shown[i], &words, i == pick, cx).id(("at-row", i)).when(live, |r| {
                        r.cursor_pointer().on_click(move |_, window, cx| {
                            let _ = s.update(cx, |this, cx| this.at_accept(i, window, cx));
                        })
                    })
                })
                .collect()
        })
        .track_scroll(&l.scroll)
        .h(px(height));
        let count = say("glossary.count", &[("matched", (l.matched as i64).into()), ("total", (l.total as i64).into())]);
        let pop = kit::column()
            .id("at-pop")
            .w(px(AT_WIDTH))
            .p(px(4.))
            .gap(px(4.))
            .rounded(px(10.))
            .bg(theme.popover)
            .shadow_lg()
            .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, _, cx| {
                let Some(l) = this.at_list.as_mut() else { return };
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
}

/// The / list over the chat's box (chatinput.SlashCompleter, client_core::slash): while the word the caret's at the
/// end of is a /word (the prompt's first, or a / just typed at a word's start, not in code nor a path), the commands
/// that fit it, Baude's own and then the agent's (its host's), each with its other names, arguments and what it does.
pub(super) struct SlashList {
    chat: Option<client_core::state::HostItem>,
    /// Its /'s byte.
    at: usize,
    typed: String,
    shown: Rc<Vec<client_core::slash::Command>>,
    total: usize,
    pick: usize,
    scroll: UniformListScrollHandle,
}

impl Shell {
    /// The / list followed as the box changes: a /word typed (the first word, or a / just typed at a word's start)
    /// starts it, what's typed after the / its search; the word left, or pasted in, ends it.
    pub(super) fn slash_list_follow(&mut self, value: &str, caret: usize, before: Option<&str>, cx: &mut Context<Self>) {
        if self.slash_list.as_ref().is_some_and(|l| l.chat != self.view.selected_chat) {
            self.slash_list = None;
        }
        // (one character typed: a list opens on typing, not on what's pasted in)
        let typed_one = before.is_some_and(|b| b.len() + value.len().saturating_sub(b.len()) == value.len() && value.chars().count() == b.chars().count() + 1);
        let just_slash = caret.checked_sub(1).filter(|&at| value.get(at..caret) == Some("/") && typed_one);
        let keep = self.slash_list.as_ref().map(|l| l.at);
        let found = client_core::slash::word(value, caret, keep.or(just_slash));
        let Some((at, q)) = found.filter(|(at, _)| keep == Some(*at) || typed_one) else {
            self.slash_list = None;
            return;
        };
        if self.slash_list.as_ref().is_some_and(|l| l.at == at && l.typed == q) {
            return;
        }
        // (the agent's commands as its host lists them (its claude's init), Baude's own before them)
        let host = self.view.selected_chat.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
        let agents = self.network.read(|app| {
            let init = host.as_ref().and_then(|h| app.hosts.remotes.get(h)?.info.as_ref()?.init.clone().flatten());
            client_core::slash::from_init(init.as_ref())
        });
        let all = client_core::slash::commands(&agents);
        let shown = client_core::slash::matches(&all, &q);
        let scroll = self.slash_list.take().map(|l| l.scroll).unwrap_or_default();
        scroll.scroll_to_item(0, ScrollStrategy::Top);
        self.slash_list = Some(SlashList { chat: self.view.selected_chat.clone(), at, typed: q, total: all.len(), shown: Rc::new(shown), pick: 0, scroll });
        cx.notify();
    }

    /// The / list's shown (it has rows and the box knows where its / is): only then does it take keys.
    pub(super) fn slash_list_up(&self, cx: &App) -> bool {
        self.slash_list.as_ref().is_some_and(|l| !l.shown.is_empty() && self.composer.read(cx).bounds_for_offset(l.at).is_some())
    }

    pub(super) fn slash_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(l) = self.slash_list.as_mut()
            && !l.shown.is_empty()
        {
            l.pick = (l.pick as isize + step).clamp(0, l.shown.len() as isize - 1) as usize;
            l.scroll.scroll_to_item(l.pick, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    /// The command picked in place of its /word, a space after it.
    pub(super) fn slash_accept(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(list) = self.slash_list.take() else { return };
        let Some(command) = list.shown.get(at) else { return };
        let put = format!("/{} ", command.name);
        let composer = self.composer.clone();
        composer.update(cx, |input, cx| {
            let caret = input.cursor();
            // (a space already after the word: kept as the one, not doubled)
            let end = caret.max(list.at);
            let end = if input.value()[end..].starts_with(' ') { end + 1 } else { end };
            input.replace_range(list.at..end, put, window, cx);
        });
        cx.notify();
    }

    /// The / list over the box, its left on the /.
    pub(super) fn slash_list_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.slash_list.as_ref().filter(|l| !l.shown.is_empty())?;
        let spot = self.composer.read(cx).bounds_for_offset(l.at)?;
        let theme = cx.theme().clone();
        let (shown, pick) = (l.shown.clone(), l.pick);
        let shell = cx.entity().downgrade();
        let height = (shown.len() as f32 * ROW_H).min(AT_HEIGHT);
        let list = uniform_list("slash-list", shown.len(), move |range, _, cx| {
            let theme = cx.theme().clone();
            range
                .map(|i| {
                    let c = &shown[i];
                    let s = shell.clone();
                    div()
                        .id(("slash-row", i))
                        .w_full()
                        .h(px(ROW_H))
                        .px(px(6.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .when(i == pick, |r| r.bg(theme.foreground.opacity(0.1)))
                        .cursor_pointer()
                        .on_click(move |_, window, cx| {
                            let _ = s.update(cx, |this, cx| this.slash_accept(i, window, cx));
                        })
                        // (whose: Claude Code's own with its logo, Baude's with none)
                        .child(div().w(px(ICON_PX)).flex_shrink_0().when(c.claude, |d| {
                            d.child(super::view::icon("baude/baude-claude-symbolic.svg").size(px(14.)).text_color(theme.muted_foreground))
                        }))
                        .child(div().flex_shrink_0().child(format!("/{}", c.name)))
                        // (as a RefRow: its name plain, a small dim line about it)
                        .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(client_core::slash::about(c)))
                })
                .collect()
        })
        .track_scroll(&l.scroll)
        .h(px(height));
        let count = say("glossary.count", &[("matched", (l.shown.len() as i64).into()), ("total", (l.total as i64).into())]);
        let pop = kit::column()
            .id("slash-pop")
            .w(px(AT_WIDTH))
            .p(px(4.))
            .gap(px(4.))
            .rounded(px(10.))
            .bg(theme.popover)
            .shadow_lg()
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
}
