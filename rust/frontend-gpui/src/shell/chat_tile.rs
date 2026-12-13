//! A chat in a pane of its own, split beside the window's chat or in a frame (owner, 2026-12-13: "people put multiple
//! chats on one window all the time… multiple claude code instances in tmux"; GTK's chat_tile.rs): its conversation,
//! selectable as the chat's is, a message box that sends to it, and a title that picks which chat it shows. The window's
//! own chat still answers what any of them asks; a pane only reads and writes.

use std::{rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    state::HostItem,
    wire::types::SessionState,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ListAlignment, ListState, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, list, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use super::{
    Shell,
    view::{Metrics, column, row},
};

/// What a pane's block views are kept by: apart from the chat's, Meta's (1 << 48) and each other's.
fn keys(n: usize) -> usize {
    (n + 2) << 48
}

/// The most chats its title's picker lists.
const PICKABLE: usize = 40;

pub(super) struct ChatTile {
    /// Its number: its pane's id is chat-N.
    pub n: usize,
    /// The frame window it's in (None: the Baude window's own panes).
    pub frame: Option<u64>,
    pub chat: HostItem,
    pub blocks: Rc<Vec<Arc<ChatBlock>>>,
    pub list: ListState,
    /// What it was last drawn from (its transcript's size), so it's drawn again only as that changes.
    drawn: u64,
    input: Entity<InputState>,
    search: Entity<InputState>,
    picking: bool,
    note: Option<String>,
    /// Its hold on its chat's attach (the window's chat and other panes share the one connection): let go of as it
    /// shows another or goes, the chat detached once nothing here has it.
    held: Option<Held>,
}

struct Held {
    /// Held by its attach till that's done: a detach waits on it, so it never goes first and leaves the attach behind.
    gate: Arc<tokio::sync::Mutex<()>>,
    chat: HostItem,
    client: client_core::connection::Client,
    runtime: Arc<tokio::runtime::Runtime>,
}

impl Drop for Held {
    fn drop(&mut self) {
        if super::held_attach(&self.chat, -1) == 0 {
            let (client, id, gate) = (self.client.clone(), self.chat.id.clone(), Arc::clone(&self.gate));
            self.runtime.spawn(async move {
                let _done = gate.lock().await;
                let _ = client.detach_chat(&id).await;
            });
        }
    }
}

impl Shell {
    pub(super) fn tile(&self, n: usize) -> Option<&ChatTile> {
        self.tiles.iter().find(|t| t.n == n)
    }

    fn tile_mut(&mut self, n: usize) -> Option<&mut ChatTile> {
        self.tiles.iter_mut().find(|t| t.n == n)
    }

    /// The chat a pane's to show: named (its session id, or a title it contains), else the window's own.
    pub(super) fn chat_named(&self, named: Option<&str>) -> Result<HostItem, String> {
        let selected = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        self.network.read(|app| client_core::chat_tiles::named(app, selected.as_ref(), named))
    }

    /// A new pane showing chat (in frame, or the window's own panes): its number. Attached to it, its conversation
    /// fetched.
    pub(super) fn new_tile(&mut self, chat: HostItem, frame: Option<u64>, window: &mut Window, cx: &mut Context<Self>) -> usize {
        self.tile_seq += 1;
        let n = self.tile_seq;
        let input = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 8).placeholder(say("chat_tile.send_tip", &[])));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("chat_tile.search", &[])));
        cx.subscribe_in(&input, window, |_: &mut Shell, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        // (its search: Enter takes the top one)
        cx.subscribe_in(&search, window, move |this: &mut Shell, _, event, _, cx| match event {
            InputEvent::Change => cx.notify(),
            InputEvent::PressEnter { .. } => {
                let filter = this.tile(n).map(|t| t.search.read(cx).value().to_string()).unwrap_or_default();
                let top = this.network.read(|app| client_core::chat_tiles::pickable(app, &filter, 1)).into_iter().next();
                if let Some((chat, _)) = top {
                    this.tile_show(n, chat, cx);
                }
            }
            _ => {}
        })
        .detach();
        self.tiles.push(ChatTile {
            n,
            frame,
            chat,
            blocks: Rc::default(),
            list: ListState::new(0, ListAlignment::Bottom, px(800.)),
            drawn: u64::MAX,
            input,
            search,
            picking: false,
            note: None,
            held: None,
        });
        self.tile_attach(n, cx);
        self.refresh_tiles(cx);
        n
    }

    /// Shown instead: chat, its conversation drawn afresh.
    fn tile_show(&mut self, n: usize, chat: HostItem, cx: &mut Context<Self>) {
        let Some(t) = self.tile_mut(n) else { return };
        t.picking = false;
        if t.chat == chat {
            cx.notify();
            return;
        }
        t.held = None;
        t.chat = chat;
        t.drawn = u64::MAX;
        t.note = None;
        let old = t.blocks.len();
        t.blocks = Rc::default();
        t.list.splice(0..old, 0);
        self.tile_attach(n, cx);
        self.refresh_tiles(cx);
        cx.notify();
    }

    /// Its transcript fetched and kept coming (its host tells it of each change). This window answers its asks, as it
    /// does for any chat it opens: attaching without would take the window off the chat's answerers (the host's
    /// attach), and the window's own chat, if it's the same, would wait on asks no one sees.
    fn tile_attach(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(chat) = self.tile(n).map(|t| t.chat.clone()) else { return };
        let Some(client) = self.network.client(&chat.host) else {
            return self.tile_noted(n, &chat, say("chat_tile.host_away", &[("host", chat.host.as_str().into())]));
        };
        super::held_attach(&chat, 1);
        let gate = Arc::new(tokio::sync::Mutex::new(()));
        let Ok(attaching) = Arc::clone(&gate).try_lock_owned() else { return };
        let held = Held { gate, chat: chat.clone(), client: client.clone(), runtime: self.runtime.clone() };
        if let Some(t) = self.tile_mut(n) {
            t.held = Some(held);
        }
        let id = chat.id.clone();
        let task = self.runtime.spawn(async move {
            let _attaching = attaching;
            client.attach_chat(&id, true).await.map_err(|e| e.to_string())
        });
        cx.spawn(async move |weak, cx| {
            if let Ok(Err(e)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.tile_noted(n, &chat, e);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Said under its conversation, if it still shows chat (a late error from a chat it's moved on from goes).
    fn tile_noted(&mut self, n: usize, chat: &HostItem, text: String) {
        if let Some(t) = self.tile_mut(n).filter(|t| t.chat == *chat) {
            t.note = (!text.is_empty()).then_some(text);
        }
    }

    /// Every pane's conversation drawn again as its transcript has grown.
    pub(super) fn refresh_tiles(&mut self, cx: &mut Context<Self>) {
        // (one whose host was away when it was made or picked: attached once the host's back)
        let waiting: Vec<usize> =
            self.tiles.iter().filter(|t| t.held.is_none() && self.network.client(&t.chat.host).is_some()).map(|t| t.n).collect();
        for n in waiting {
            if let Some(t) = self.tile_mut(n) {
                t.note = None;
            }
            self.tile_attach(n, cx);
        }
        let mut changed = false;
        for t in &mut self.tiles {
            let chat = &t.chat;
            let size = self.network.read(|app| {
                let tr = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
                Some(tr.size + tr.live.len() as u64)
            });
            let Some(size) = size.filter(|s| *s != t.drawn) else { continue };
            let Some(history) =
                self.network.read(|app| Some(ChatHistory::read(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?)))
            else {
                continue;
            };
            t.drawn = size;
            let blocks: Vec<Arc<ChatBlock>> = history.blocks.into_iter().map(Arc::new).collect();
            let old = Rc::clone(&t.blocks);
            let grouped = client_core::history::grouped(&blocks, &old);
            // (what's as it was kept, so it isn't measured again and the place it's scrolled to stays; a first draw
            // from its end, as the list's bottom-aligned)
            let same = old.iter().zip(&grouped).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
            t.list.splice(same..old.len(), grouped.len() - same);
            t.blocks = Rc::new(grouped);
            changed = true;
        }
        if changed {
            cx.notify();
        }
    }

    fn tile_send(&mut self, n: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(t) = self.tile(n) else { return };
        let (chat, input) = (t.chat.clone(), t.input.clone());
        let text = input.read(cx).value().trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some(client) = self.network.client(&chat.host) else {
            return self.tile_noted(n, &chat, say("chat_tile.host_away", &[("host", chat.host.as_str().into())]));
        };
        self.tile_noted(n, &chat, String::new());
        input.update(cx, |i, cx| i.set_value("", window, cx));
        if let Some(t) = self.tile(n) {
            t.list.scroll_to_end();
        }
        let (network, said, id, host) = (self.network.clone(), text.clone(), chat.id.clone(), chat.host.clone());
        // (shown at once: the host tells only the chat's other windows)
        let task = self.runtime.spawn(async move {
            client.send_chat(&id, &said).await.map(|uuid| network.said(&host, &id, &uuid, &said)).map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Err(e)) = task.await else { return };
            let _ = weak.update_in(cx, |this, window, cx| {
                let Some(t) = this.tile(n).filter(|t| t.chat == chat) else { return };
                // (given back to the box when nothing's been typed since, never lost)
                let input = t.input.clone();
                if input.read(cx).value().is_empty() {
                    input.update(cx, |i, cx| i.set_value(text, window, cx));
                }
                this.tile_noted(n, &chat, e);
                cx.notify();
            });
        })
        .detach();
    }

    fn tile_interrupt(&mut self, n: usize, cx: &mut Context<Self>) {
        let Some(chat) = self.tile(n).map(|t| t.chat.clone()) else { return };
        let Some(client) = self.network.client(&chat.host) else { return };
        let id = chat.id.clone();
        let task = self.runtime.spawn(async move { client.stop_chat(&id).await.map_err(|e| e.to_string()) });
        cx.spawn(async move |weak, cx| {
            if let Ok(Err(e)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.tile_noted(n, &chat, e);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// Its title and whether it's working or waiting, as its host says.
    fn tile_state(&self, chat: &HostItem) -> (String, bool) {
        self.network.read(|app| {
            let session = app.session(chat);
            let title = session.map(client_core::desktop::chat_title).unwrap_or_else(|| say("sidebar.new_session", &[]));
            let busy = session.is_some_and(|s| matches!(s.state, Some(SessionState::Working | SessionState::Waiting)));
            (title, busy)
        })
    }

    /// A pane: its title (a picker of the chat it shows), its conversation, a note, its box.
    pub(super) fn tile_view(&mut self, n: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(t) = self.tile(n) else { return div().into_any_element() };
        let theme = cx.theme().clone();
        let metrics = Metrics::of(&self.package);
        let (title, busy) = self.tile_state(&t.chat);
        let (input, search, picking, note, t_frame) = (t.input.clone(), t.search.clone(), t.picking, t.note.clone(), t.frame);
        let skin = Rc::clone(&self.skin);
        let blocks = Rc::clone(&t.blocks);
        let entity = cx.entity().downgrade();
        let disclosed = self.disclosed.clone();
        let asks = Rc::new(super::tool_cards::Asks::default());
        let dark = theme.mode.is_dark();
        let base = keys(n);
        let conversation = list(t.list.clone(), move |index, window, cx| {
            let Some(block) = blocks.get(index) else { return div().into_any_element() };
            super::view::transcript_item(&skin, block, index, base + index, &disclosed, &asks, &entity, metrics, dark, window, cx)
        })
        .flex_1()
        .min_h_0()
        .w_full()
        .pt(px(8.));
        // (its title picks the chat it shows: the chats last used first, a search over their titles)
        let picker = picking.then(|| {
            let filter = search.read(cx).value().to_string();
            let chats = self.network.read(|app| client_core::chat_tiles::pickable(app, &filter, PICKABLE));
            let hover = theme.foreground.opacity(0.08);
            let rows = chats.into_iter().enumerate().map(|(i, (chat, title))| {
                div()
                    .id(("tile-pick", i))
                    .px(px(8.))
                    .py(px(5.))
                    .rounded(px(5.))
                    .truncate()
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .child(title)
                    .on_click(cx.listener(move |this, _, _, cx| this.tile_show(n, chat.clone(), cx)))
            });
            gpui::deferred(
                gpui::anchored().snap_to_window_with_margin(px(8.)).child(
                    column()
                        .id(("tile-picker", n))
                        .mt(px(30.))
                        .w(px(300.))
                        .p(px(6.))
                        .gap(px(4.))
                        .rounded(px(8.))
                        .border_1()
                        .border_color(theme.border)
                        .bg(theme.popover)
                        .shadow_lg()
                        .child(Input::new(&search))
                        .child(column().id(("tile-picks", n)).max_h(px(360.)).overflow_y_scroll().children(rows))
                        .on_mouse_down_out(cx.listener(move |this, _, _, cx| {
                            if let Some(t) = this.tile_mut(n) {
                                t.picking = false;
                                cx.notify();
                            }
                        })),
                ),
            )
            .with_priority(2)
        });
        let header = row()
            .h(px(34.))
            .flex_shrink_0()
            .justify_center()
            .border_b_1()
            .border_color(theme.border)
            .child(
                div()
                    .id(("tile-title", n))
                    .relative()
                    .px(px(10.))
                    .py(px(3.))
                    .rounded(px(6.))
                    .max_w(px(420.))
                    .truncate()
                    .cursor_pointer()
                    .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("chat_tile.pick_tip", &[])).build(window, cx))
                    .child(title)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        let Some(t) = this.tile_mut(n) else { return };
                        t.picking = !t.picking;
                        let (open, search) = (t.picking, t.search.clone());
                        if open {
                            search.update(cx, |s, cx| {
                                s.set_value("", window, cx);
                                s.focus(window, cx);
                            });
                        }
                        cx.notify();
                    }))
                    .children(picker),
            );
        let button = |id: &'static str| {
            div().id((id, n)).size(px(28.)).flex_shrink_0().flex().items_center().justify_center().rounded(px(8.)).cursor_pointer()
        };
        let send = (!input.read(cx).value().trim().is_empty()).then(|| {
            button("tile-send")
                .bg(theme.foreground.opacity(0.1))
                .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("chat_tile.send_tip", &[])).build(window, cx))
                .child(super::view::tinted("baude/baude-return-symbolic.svg", theme.foreground))
                .on_click(cx.listener(move |this, _, window, cx| this.tile_send(n, window, cx)))
        });
        let stop = busy.then(|| {
            button("tile-stop")
                .bg(theme.danger.opacity(0.22))
                .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("chat_tile.stop", &[])).build(window, cx))
                .child(super::view::tinted("adwaita/media-playback-stop-symbolic.svg", theme.danger))
                .on_click(cx.listener(move |this, _, _, cx| this.tile_interrupt(n, cx)))
        });
        let composer = row()
            .w_full()
            .gap(px(6.))
            .pl(px(10.))
            .pr(px(4.))
            .py(px(4.))
            .rounded(px(metrics.composer))
            .border_1()
            .border_color(frontend_gpui::theme::token_or("baude.rule", theme.input, cx))
            .bg(theme.muted)
            // (Enter sends, unless an input method's composing; Shift+Enter a new line; Esc stops it while it works:
            // as the chat's box. The box's Enter action caught before its own, which makes a new line)
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .capture_action(cx.listener(move |this, action: &gpui_kit::input::Enter, window, cx| {
                        if action.secondary {
                            return;
                        }
                        let composing = this.tile(n).is_some_and(|t| t.input.read(cx).is_composing());
                        if !composing {
                            this.tile_send(n, window, cx);
                        }
                        cx.stop_propagation();
                    }))
                    .capture_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                        let Some(input) = this.tile(n).map(|t| t.input.clone()) else { return };
                        if ev.keystroke.key == "enter" && ev.keystroke.modifiers.shift && !input.read(cx).is_composing() {
                            input.update(cx, |i, cx| i.paste_text("\n", window, cx));
                            cx.stop_propagation();
                        } else if ev.keystroke.key == "escape" && busy {
                            this.tile_interrupt(n, cx);
                            cx.stop_propagation();
                        }
                    }))
                    .child(Input::new(&input).appearance(false).px(px(0.)).py(px(4.))),
            )
            .child(row().gap(px(4.)).children(stop).children(send));
        // (a frame's pane: its window's selection given here, as the Baude window's chat gives its own)
        if t_frame.is_some() {
            self.share_selection(window);
        }
        column()
            .size_full()
            .min_h_0()
            .bg(theme.list)
            .child(header)
            // (a selection across its text, as the chat's: chat_select.rs, on this pane's once pressed in)
            .child(
                div()
                    .id(("tile-transcript", n))
                    .flex()
                    .flex_1()
                    .min_h_0()
                    .px(px(metrics.chat_h))
                    .capture_any_mouse_down(cx.listener(move |this, _, _, _| this.sel_tile = Some(n)))
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, ev, window, cx| this.chat_sel_down(ev, window, cx)))
                    .on_mouse_move(cx.listener(|this, ev, window, cx| this.chat_sel_move(ev, window, cx)))
                    .on_mouse_up(gpui::MouseButton::Left, cx.listener(|this, ev, _, cx| this.chat_sel_up(ev, cx)))
                    .child(conversation),
            )
            .child(
                column()
                    .flex_shrink_0()
                    .gap(px(4.))
                    .px(px(12.))
                    .pt(px(6.))
                    .pb(px(10.))
                    .when_some(note, |el, note| el.child(div().text_xs().text_color(theme.danger).child(note)))
                    .child(composer),
            )
            .into_any_element()
    }
}
