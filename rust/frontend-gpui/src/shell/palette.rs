//! ⌘K and the @ list over the box, as GTK's
//! palette.rs: the same names (client_core::ref_search), each drawn by the one row both use (ref_row),
//! so they never drift apart.

use std::rc::Rc;

use client_core::{
    copy::say,
    folder_names::{self, Folder},
    ref_search::{self, RefItem, RefTarget},
    side_panel::signal::live::Entry,
};
use gpui::{
    AnyElement, App, Context, InteractiveElement, IntoElement, ParentElement,
    ScrollStrategy, StatefulInteractiveElement, Styled,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder, px,
    uniform_list,
};
use gpui_kit::{
    ActiveTheme,
    input::{Enter, Escape, IndentInline, MoveDown, MovePageDown, MovePageUp, MoveUp},
};

use super::{Shell, area::Overlay};
pub(super) use frontend_gpui::palette::Palette;
use frontend_gpui::palette::{PaletteHost, PaletteOps as _};

pub(super) use frontend_gpui::ref_list::AtList;
use frontend_gpui::ref_list::{self, AT_HEIGHT, AT_WIDTH, AtHost, ICON_PX, ROW_H, Row};

/// Baude's chat box as the @ list's host (frontend_gpui::ref_list): what it searches, its rows with the Bots' faces.
impl AtHost for Shell {
    fn at_list(&mut self) -> &mut Option<AtList> {
        &mut self.at_list
    }

    fn at_list_ref(&self) -> Option<&AtList> {
        self.at_list.as_ref()
    }

    fn at_search(&self, query: &str, limit: usize) -> (Vec<RefItem>, usize, usize) {
        let (chats, host) = self.chats_space();
        let names = self.folder_names.of(self.names_folder().as_ref());
        let (found, matched) = ref_search::search(chats.iter().chain(names), query, limit, &host);
        (found, matched, chats.len() + names.len())
    }

    fn names_loading(&self) -> bool {
        self.folder_names.loading().is_some()
    }

    fn at_rows(&self, items: Vec<RefItem>) -> Vec<Row> {
        self.rows_of(items)
    }
}

/// Baude's window under ⌘K (frontend_gpui::palette): what its @ list searches, a name opened as its link opens it, kept
/// in the stack of dialogs over the window.
impl PaletteHost for Shell {
    fn palette(&mut self) -> &mut Option<Palette> {
        &mut self.palette
    }

    fn palette_ref(&self) -> Option<&Palette> {
        self.palette.as_ref()
    }

    fn palette_space(&self) -> (Vec<RefItem>, String) {
        let (mut items, host) = self.chats_space();
        items.extend_from_slice(self.folder_names.of(self.names_folder().as_ref()));
        (items, host)
    }

    fn palette_open(&mut self, item: &RefItem, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::signal_ui::cancel_pick(self, cx);
        self.open_ref_item(item, window, cx);
    }

    fn palette_shown(&mut self, open: bool, cx: &mut Context<Self>) {
        frontend_gpui::signal_ui::cancel_pick(self, cx);
        if open {
            self.ask_names(cx);
            self.area.overlays.push(Overlay::Palette);
        } else if matches!(self.area.overlays.last(), Some(Overlay::Palette)) {
            self.close_overlay(cx);
        }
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

    /// Every host's chats, and the host ranked first.
    fn chats_space(&self) -> (Vec<RefItem>, String) {
        let open = self.view.selected_chat.clone();
        self.network.read(|app| ref_search::chats_space(app, open.as_ref()))
    }

    /// The folder whose names are listed: the open chat's on its host, else this machine's one a new chat starts in (its
    /// host lists that once a chat has been in it; till then there's what's saved of it).
    fn names_folder(&self) -> Option<Folder> {
        let (host, path) = match &self.view.selected_chat {
            Some(open) => (open.host.clone(), self.network.read(|app| ref_search::open_folder(app, open))?),
            None if self.picked_new_host().is_none() => (self.frame.local.clone()?, self.cwd.clone()?),
            None => return None,
        };
        Some(Folder { host, path })
    }

    /// The folder's names asked of its host as a list of them opens, the lists filled as they come.
    fn ask_names(&mut self, cx: &mut Context<Self>) {
        let folder = self.names_folder();
        let Some(asked) = self.folder_names.open(folder.clone()) else { return };
        let Some(folder) = folder else { return };
        let here = self.frame.local.as_ref() == Some(&folder.host);
        let (client, runtime) = (self.network.client(&folder.host), self.runtime.handle().clone());
        cx.spawn(async move |weak, cx| {
            if here {
                // (what's saved of it first: read from this disk)
                let of = folder.clone();
                let saved = cx.background_executor().spawn(async move { ref_search::palette_names(&of.path, &of.host) }).await;
                let _ = weak.update(cx, |this, cx| this.names_came(asked, Some(saved), true, cx));
            }
            let mut first = true;
            loop {
                let (of, client, handle) = (folder.clone(), client.clone(), runtime.clone());
                let came = match client {
                    Some(client) if here => {
                        let reading = runtime.spawn_blocking(move || {
                            let place = client_core::side_panel::signal::glossary::place(&of.path);
                            let connection = client_core::side_panel::signal::live::Host { key: of.host.clone(), client: Some(client), runtime: handle };
                            let (names, more) = folder_names::live_names(&of.path, place, &of.host, connection, first);
                            more.map(|more| (names, more))
                        });
                        reading.await.ok().flatten()
                    }
                    client => runtime.spawn(async move { folder_names::ask(client, &of, first).await }).await.ok().flatten(),
                };
                let (names, more) = came.map_or((None, false), |(names, more)| (Some(names), more));
                if !weak.update(cx, |this, cx| this.names_came(asked, names, more, cx)).unwrap_or(false) {
                    return;
                }
                if !first {
                    cx.background_executor().timer(folder_names::AGAIN).await;
                }
                first = false;
            }
        })
        .detach();
        frontend_gpui::ui::tick_dots_while(cx, Self::names_loading);
    }

    /// Names that came, put in the lists open now. Whether to ask for more.
    fn names_came(&mut self, asked: u64, names: Option<Vec<RefItem>>, more: bool, cx: &mut Context<Self>) -> bool {
        let shown = self.palette.is_some() || self.at_list.is_some();
        let came = self.folder_names.found(asked, names, more, shown);
        cx.notify();
        if !came.changed {
            return came.on;
        }
        if self.palette.is_some() {
            let (items, host) = self.palette_space();
            if let Some(p) = self.palette.as_mut() {
                p.replace_items(items, host);
            }
        }
        if let Some(list) = self.at_list.as_mut() {
            list.refresh = true;
            self.at_last = None;
        }
        came.on
    }

    /// The chat picked in ⌘K or the @ list now: lit in the left bar.
    pub(super) fn lit_chat(&self) -> Option<&client_core::state::HostItem> {
        let picked = match &self.palette {
            Some(p) => p.picked(),
            None => self.at_list.as_ref().and_then(|l| l.shown.get(l.pick)).map(|row| &row.item),
        };
        match &picked?.target {
            RefTarget::Chat { item, .. } => Some(item),
            RefTarget::Name { .. } => None,
        }
    }

    pub(super) fn on_open_palette(&mut self, _: &super::main_menu::OpenPalette, window: &mut Window, cx: &mut Context<Self>) {
        self.open_palette("", window, cx);
    }

    /// A name opened: a chat, opened; a name, at its card on the Signal page (as its link opens it).
    fn open_ref_item(&mut self, item: &RefItem, window: &mut Window, cx: &mut Context<Self>) {
        match &item.target {
            RefTarget::Chat { item: chat, .. } => self.open_chat(chat.clone(), window, cx),
            RefTarget::Name { found: Some(found), .. } if self.frame.local.as_ref() != Some(&item.host) => {
                self.open_name_there(&item.surface, item.host.clone(), found, window, cx);
            }
            RefTarget::Name { .. } => frontend_gpui::signal_ui::open_project_name(self, item, window, cx),
        }
        cx.notify();
    }

    /// A name of another host's folder opened.
    fn open_name_there(&mut self, name: &str, host: String, found: &Entry, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::side_panel::signal::page::{Click, Destination, destination_there};
        use frontend_gpui::resources::{databases::DatabasesOps as _, kube::{KubeOps as _, KubeScene}};
        match destination_there(name, found) {
            Some(Destination::Link(Click::Url(url))) => cx.open_url(&url),
            Some(Destination::Link(Click::Open { path, line })) => {
                let session = self.view.selected_chat.as_ref().map(|c| c.id.clone()).unwrap_or_default();
                self.open_there_at((host, session), path.into(), line, Vec::new(), window.window_handle(), cx);
            }
            Some(Destination::Kubernetes { context, namespace, resource, name }) => {
                self.open_kube(Some(host), Some(KubeScene::target(context, namespace, Some((resource, name)))), window, cx);
            }
            Some(Destination::Context(context)) => {
                self.open_kube(Some(host), Some(KubeScene::target(Some(context), None, None)), window, cx);
            }
            Some(Destination::Database(target)) => self.open_diagram(Some(host), false, Some(target), window, cx),
            other => {
                let host = self.network.read(|app| app.hosts.remotes.get(&host).and_then(|r| r.label().map(str::to_owned))).unwrap_or(host);
                let key = if matches!(other, Some(Destination::Several)) { "glossary.several_there" } else { "glossary.only_there" };
                let said = say(key, &[("name", name.into()), ("host", host.into())]);
                frontend_gpui::signal_ui::tell(self, said, cx);
            }
        }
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
        self.slash_list_follow(&value, caret, None, cx);
        // (another chat's box: its list isn't this one's)
        if self.at_list.as_ref().is_some_and(|l| l.chat != self.view.selected_chat) {
            self.at_list = None;
        }
        let was = self.at_list.as_ref().map(|l| l.at);
        ref_list::follow(self, &value, caret, before.as_deref(), self.view.selected_chat.clone());
        if was.is_none() && self.at_list.is_some() {
            self.ask_names(cx);
        }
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
    /// till the arrows move to a pick.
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
                return cx.stop_propagation();
            }
            frontend_gpui::message_box::indent(&this.composer, 1, window, cx);
        }))
        .capture_action(cx.listener(|this, _: &gpui_kit::input::OutdentInline, window, cx| {
            frontend_gpui::message_box::indent(&this.composer, -1, window, cx);
        }))
        .capture_action(cx.listener(|this, enter: &Enter, window, cx| {
            let again = this.enter_again();
            // (the / list's pick put in on Enter; ⌘Enter / Ctrl+Enter sends as ever)
            if this.slash_list_up(cx) && !enter.secondary {
                let at = this.slash_list.as_ref().map_or(0, |l| l.pick);
                this.slash_accept(at, window, cx);
                return cx.stop_propagation();
            }
            let words = this.at_list.as_ref().is_some_and(|l| !l.moved && l.typed.as_deref().is_some_and(|q| q.trim().contains(' ')));
            let picking = this.at_list_up(cx) && !words;
            if !picking && !enter.secondary && this.enter_sends_dictated(again, window, cx) {
                this.at_list = None;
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

/// The / list over the chat's box (client_core::slash): while the word the caret's at the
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
    pub(super) fn slash_list_follow(&mut self, value: &str, caret: usize, edit: Option<(usize, Option<char>)>, cx: &mut Context<Self>) {
        if self.slash_list.as_ref().is_some_and(|l| l.chat != self.view.selected_chat) {
            self.slash_list = None;
        }
        let keep = self.slash_list.as_ref().map(|l| l.at);
        let Some((at, q)) = client_core::slash::completion(value, caret, keep, edit) else {
            self.slash_list = None;
            return;
        };
        if self.slash_list.as_ref().is_some_and(|l| l.at == at && l.typed == q) {
            return;
        }
        // (the agent's commands as its host lists them (its claude's init), Baude's own before them)
        let host = self.view.selected_chat.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
        let agents = self.network.read(|app| {
            let init = host.as_ref().and_then(|h| app.hosts.remotes.get(h)?.info.as_ref()?.init.as_ref()?.as_ref());
            client_core::slash::from_init(init)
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
        Some(frontend_gpui::ui::caret_list("slash-pop", AT_WIDTH, spot.origin, list, count, false, |pop| pop, cx))
    }
}
