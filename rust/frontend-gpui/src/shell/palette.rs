//! ⌘K (pickers.RefPalette) and the @ list over the box (metalook.RefCompleter, widgets.PickList), as GTK's
//! palette.rs: the same names (client_core::ref_search), each drawn by the one row both use (ref_row: widgets.RefRow),
//! so they never drift apart.

use std::rc::Rc;

use client_core::{
    copy::say,
    ref_search::{self, RefItem, RefTarget},
};
use gpui::{
    AnyElement, App, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    ScrollStrategy, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, anchored, deferred, div, point, prelude::FluentBuilder, px,
    uniform_list,
};
use gpui_kit::{
    ActiveTheme,
    input::{Enter, Escape, IndentInline, Input, InputState, MoveDown, MovePageDown, MovePageUp, MoveUp},
};

use super::{Shell, area::Overlay, prefs_kit as kit, prefs_kit::Look};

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

pub(super) use frontend_gpui::ref_list::AtList;
use frontend_gpui::ref_list::{self, AT_HEIGHT, AT_WIDTH, AtHost, ICON_PX, ROW_H, Row, ref_row};

/// Baude's chat box as the @ list's host (frontend_gpui::ref_list): what it searches, its rows with the Bots' faces.
impl AtHost for Shell {
    fn at_list(&mut self) -> &mut Option<AtList> {
        &mut self.at_list
    }

    fn at_list_ref(&self) -> Option<&AtList> {
        self.at_list.as_ref()
    }

    fn at_space(&self) -> (Vec<RefItem>, String) {
        self.ref_space()
    }

    fn at_rows(&self, items: Vec<RefItem>) -> Vec<Row> {
        self.rows_of(items)
    }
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
        ref_list::follow(self, &value, caret, before.as_deref(), self.view.selected_chat.clone());
    }

    fn at_list_up(&self, cx: &App) -> bool {
        ref_list::up(self, &self.composer, cx)
    }

    fn at_step(&mut self, step: isize, cx: &mut Context<Self>) {
        ref_list::step(self, step, cx)
    }

    fn at_accept(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let composer = self.composer.clone();
        ref_list::accept(self, &composer, at, window, cx)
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
                // (not while an input method composes, nor over a selection (Enter replaces it): page_editor's, a
                // page's box does the same)
                let composer = this.composer.clone();
                if !enter.secondary && frontend_gpui::page_editor::enter_continues_list(&composer, window, cx) {
                    cx.stop_propagation();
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

    /// The @ list over the box, its left on the @'s (frontend_gpui::ref_list).
    pub(super) fn at_list_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let composer = self.composer.clone();
        ref_list::view(self, &composer, cx)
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
