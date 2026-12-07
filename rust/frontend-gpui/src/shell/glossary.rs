//! The Glossary dialog in GPUI (⌘K / Ctrl+K; refpopovers.RefPalette, schema/ui Glossary.dialog): every name for the
//! open chat's folder and every chat, searched as it's typed, drawn as the @ list's rows, the working dots and
//! "<matched> out of <total>" under them; a click, or Enter on the picked row, closes it and opens that name. From
//! client-core's glossary.

use std::{cell::RefCell, time::Duration};

use client_core::{
    copy::say,
    glossary::{self, Glossary, Opens},
};
use gpui::{
    AnyElement, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::FluentBuilder, px, svg,
};
use gpui_component::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use super::{
    Shell,
    transcript::Act,
    view::{column, row},
};

/// The dialog's size (Glossary.dialog: about 760 by 520).
const WIDTH: f32 = 760.;
const HEIGHT: f32 = 520.;

struct Open {
    state: Glossary,
    search: Entity<InputState>,
    _typed: Subscription,
    /// Its host, for the names' "<name>: <kind> on <host>".
    host: Option<String>,
    /// Which time it's been opened (a fetch for an earlier one dropped).
    turn: u64,
}

thread_local! {
    static OPEN: RefCell<Option<Open>> = const { RefCell::new(None) };
    static TURNS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64())
}

/// A themed icon's asset path by its GTK name, as the @ list has it.
fn icon_path(name: &str) -> SharedString {
    if name.starts_with("baude-") { format!("baude/{name}.svg").into() } else { format!("adwaita/{name}.svg").into() }
}

pub(super) fn is_open() -> bool {
    OPEN.with_borrow(Option::is_some)
}

impl Shell {
    /// The dialog shown, its search focused, the folder's names asked of its host.
    pub(super) fn open_glossary(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let host = self
            .view
            .selected_chat
            .as_ref()
            .map(|c| c.host.clone())
            .filter(|h| !h.is_empty())
            .or_else(|| self.host_for_new());
        let cwd = self
            .current()
            .and_then(|c| c.cwd.clone().flatten())
            .or(self.cwd.clone())
            .unwrap_or_default();
        let disk = std::rc::Rc::clone(&self.disk);
        let chats = self.network.read(|app| glossary::chats(app, &disk, now()));
        let search = gpui::AppContext::new(cx, |cx| InputState::new(window, cx).placeholder(say("common.search", &[])));
        let typed = cx.subscribe_in(&search, window, |this, input, event, window, cx| match event {
            InputEvent::Change => {
                let q = input.read(cx).value().to_string();
                OPEN.with_borrow_mut(|o| {
                    if let Some(o) = o {
                        o.state.search(&q, now());
                    }
                });
                cx.notify();
            }
            InputEvent::PressEnter { .. } => {
                if let Some(p) = OPEN.with_borrow(|o| o.as_ref().and_then(|o| o.state.picked)) {
                    this.glossary_open(p, window, cx);
                }
            }
            _ => {}
        });
        search.update(cx, |input, cx| input.focus(window, cx));
        let turn = TURNS.get() + 1;
        TURNS.set(turn);
        OPEN.replace(Some(Open {
            state: Glossary::new(chats.clone(), host.clone(), host.is_some(), now()),
            search,
            _typed: typed,
            host: host.clone(),
            turn,
        }));
        if let Some(host) = host {
            self.glossary_fetch(turn, chats, host, cwd, cx);
        }
        cx.notify();
    }

    pub(super) fn close_glossary(&mut self, cx: &mut Context<Self>) {
        OPEN.replace(None);
        cx.notify();
    }

    /// The folder's catalogue from its host, the list filled in with it, asked again while it's still finding names.
    fn glossary_fetch(&mut self, turn: u64, chats: Vec<glossary::Name>, host: String, cwd: String, cx: &mut Context<Self>) {
        let Some(client) = self.network.client(&host) else {
            OPEN.with_borrow_mut(|o| {
                if let Some(o) = o {
                    o.state.busy = false;
                }
            });
            return;
        };
        let path = cwd.clone();
        let task = self.runtime.spawn(async move { glossary::catalogue(&client, &path).await });
        cx.spawn(async move |weak, cx| {
            let Ok(Ok((names, busy))) = task.await else { return };
            let still = OPEN.with_borrow_mut(|o| match o {
                Some(o) if o.turn == turn => {
                    let mut all = chats.clone();
                    all.extend(names);
                    o.state.refill(all, busy, now());
                    true
                }
                _ => false,
            });
            if !still || weak.update(cx, |_, cx| cx.notify()).is_err() {
                return;
            }
            if busy {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = weak.update(cx, |this, cx| this.glossary_fetch(turn, chats, host, cwd, cx));
            }
        })
        .detach();
    }

    /// A row opened: the dialog closed, the name opened as its link is (palette_open).
    fn glossary_open(&mut self, row: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some((name, host)) =
            OPEN.with_borrow(|o| o.as_ref().and_then(|o| Some((o.state.name(row)?.clone(), o.host.clone()))))
        else {
            return;
        };
        self.close_glossary(cx);
        let host_name = self.network.read(|app| {
            host.as_ref()
                .and_then(|h| app.hosts.remotes.get(h))
                .and_then(|r| r.label().map(str::to_owned))
                .unwrap_or_default()
        });
        let act = match name.opens(&host_name) {
            Opens::Chat(item) => Act::OpenChat(item),
            Opens::Link(link) => Act::Open(link),
            Opens::Say(text) => Act::Toast(text),
        };
        self.act(act, window, cx);
    }

    /// Down / Up (Page Down / Page Up: ten rows) moving the pick while the search keeps the keys.
    fn glossary_step(&mut self, by: i32, cx: &mut Context<Self>) {
        OPEN.with_borrow_mut(|o| {
            if let Some(o) = o {
                o.state.step(by);
            }
        });
        cx.notify();
    }

    /// The dialog over the window, a shade behind it (a click on the shade closes it).
    pub(super) fn glossary_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let theme = cx.theme().clone();
        let (rows, picked, count, busy, search) = OPEN.with_borrow(|o| {
            let o = o.as_ref()?;
            Some((o.state.rows(), o.state.picked, o.state.count(), o.state.busy, o.search.clone()))
        })?;
        let caption = theme.font_size * 0.85;
        let mut list = column().w_full();
        for (i, item) in rows.into_iter().enumerate() {
            let on = picked == Some(i);
            let about = (!item.about.is_empty()).then(|| {
                div().text_color(theme.muted_foreground).text_size(caption).truncate().child(item.about.clone())
            });
            let icon = item
                .icon
                .as_deref()
                .map(|name| svg().path(icon_path(name)).size(px(16.)).flex_shrink_0().text_color(theme.foreground));
            let tip: Option<SharedString> = item.tip.clone().map(Into::into);
            list = list.child(
                row()
                    .id(("glossary", i))
                    .w_full()
                    .gap(px(8.))
                    .px(px(8.))
                    .py(px(4.))
                    .rounded(px(6.))
                    .when(on, |el| el.bg(theme.accent))
                    .when(item.faint, |el| el.opacity(0.55))
                    .hover(|el| el.bg(theme.accent.opacity(0.6)))
                    .when_some(tip, |el, tip| {
                        el.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .children(icon)
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .child(div().font_weight(FontWeight::MEDIUM).truncate().child(item.name.clone()))
                            .children(about),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| this.glossary_open(i, window, cx))),
            );
        }
        let foot = row()
            .w_full()
            .gap(px(8.))
            .px(px(12.))
            .py(px(8.))
            .text_size(caption)
            .text_color(theme.muted_foreground)
            .when(busy, |el| el.child(gpui_component::spinner::Spinner::new()))
            .child(div().flex_1())
            .child(count);
        let dialog = column()
            .id("glossary")
            .w(px(WIDTH))
            .h(px(HEIGHT))
            .rounded(px(13.))
            .bg(theme.popover)
            .text_color(theme.popover_foreground)
            .shadow_lg()
            .occlude()
            .on_click(|_, _, cx| cx.stop_propagation())
            .capture_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, _, cx| {
                let by = match event.keystroke.key.as_str() {
                    "down" => 1,
                    "up" => -1,
                    "pagedown" => 10,
                    "pageup" => -10,
                    _ => return,
                };
                cx.stop_propagation();
                this.glossary_step(by, cx);
            }))
            .child(
                div()
                    .w_full()
                    .py(px(12.))
                    .text_center()
                    .font_weight(FontWeight::BOLD)
                    .child(say("glossary.title", &[])),
            )
            .child(div().w_full().px(px(12.)).child(Input::new(&search)))
            .child(
                div()
                    .id("glossary-rows")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .px(px(12.))
                    .pt(px(8.))
                    .child(list),
            )
            .child(foot);
        Some(
            div()
                .id("glossary-shade")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .bg(gpui::hsla(0., 0., 0., 0.3))
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_glossary(cx)))
                .child(dialog)
                .into_any_element(),
        )
    }
}
