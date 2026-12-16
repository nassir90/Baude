//! Bookmarks (BaudeInternal#621, client_core::record::bookmarks): a passage selected in a Bot's chat (or the Bot's own)
//! kept with a note on the Bot's Bookmarks page (its docs' Bookmarks.md, through the Bot's host: bookmark_add). The
//! chat's selection's right-click menu (Copy, Bookmark…), and the box Bookmark… opens: the passage, a note, Save.

use client_core::{copy::say, record::bookmarks::Source, state::HostItem};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, Pixels, Point, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
};
use gpui_kit::{ActiveTheme, input::{Input, InputState}};

use super::{
    Shell,
    area::Overlay,
    prefs_kit::{self as kit, Look, Response},
};

/// The Bot a passage of the open chat is bookmarked for: (its host, its session, its name). The chat itself if it's a
/// Bot; the Bot it's under if it's one of a Bot's chats (on the Bot's host, which may be another); else none.
pub(super) fn target(shell: &Shell) -> Option<(String, String, String)> {
    let item = shell.view.selected_chat.as_ref()?;
    let chat = shell.current()?;
    if let Some(bot) = chat.bot.clone().flatten() {
        return Some((item.host.clone(), item.id.clone(), bot.name));
    }
    let of = chat.bot_of.clone().flatten()?;
    let host = of.host.clone().flatten().filter(|h| !h.is_empty()).unwrap_or_else(|| item.host.clone());
    let name = of.name.clone().flatten().unwrap_or_else(|| of.id.chars().take(8).collect());
    Some((host, of.id, name))
}

/// The Bookmark… box's state: the Bot it goes to, the chat the passage is from (its title, for its source), the
/// passage, and the note being written.
#[derive(Clone)]
pub(super) struct Bookmarking {
    pub bot_host: String,
    pub bot: String,
    pub bot_name: String,
    pub chat: HostItem,
    pub title: String,
    pub quote: String,
    pub note: Entity<InputState>,
}

impl Shell {
    /// A right-click in the chat: with a passage selected, its menu (Copy, and Bookmark… in a Bot's chats) where the
    /// pointer is. Nothing selected: left to what's under it.
    pub(super) fn chat_sel_menu_at(&mut self, at: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        if self.chat_sel_text().is_none() {
            return false;
        }
        self.sel_menu = Some(at);
        cx.notify();
        true
    }

    /// The selection's menu: Copy; Bookmark… where the chat's a Bot's (taken on the press, gone on one elsewhere).
    pub(super) fn sel_menu_view(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let at = self.sel_menu?;
        let theme = cx.theme().clone();
        let item = |id: &'static str, label: String| {
            div().id(id).px(px(10.)).py(px(5.)).rounded(px(6.)).cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.08))).child(label)
        };
        let bookmarkable = target(self).is_some();
        Some(
            gpui::deferred(
                gpui::anchored().position(at).snap_to_window_with_margin(px(8.)).child(
                    div()
                        .min_w(px(180.))
                        .p(px(4.))
                        .rounded(px(8.))
                        .bg(theme.popover)
                        .text_color(theme.popover_foreground)
                        .shadow_md()
                        .occlude()
                        .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                            this.sel_menu = None;
                            cx.notify();
                        }))
                        .child(item("sel-copy", say("common.copy", &[])).on_mouse_down(
                            gpui::MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.sel_menu = None;
                                this.chat_sel_copy(cx);
                                cx.notify();
                            }),
                        ))
                        .when(bookmarkable, |el| {
                            el.child(item("sel-bookmark", say("bookmarks.bookmark", &[])).on_mouse_down(
                                gpui::MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.sel_menu = None;
                                    this.ask_bookmark(window, cx);
                                }),
                            ))
                        }),
                ),
            )
            .with_priority(4)
            .into_any_element(),
        )
    }

    /// Bookmark…: the selected passage in a box with a note to write, for the chat's Bot.
    fn ask_bookmark(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        let (Some(quote), Some((bot_host, bot, bot_name)), Some(chat)) =
            (self.chat_sel_text(), target(self), self.view.selected_chat.clone())
        else {
            return;
        };
        let title = self.current().map(client_core::desktop::chat_title).unwrap_or_default();
        let note = self.input(&say("bookmarks.note_hint", &[]), "", window, cx);
        note.update(cx, |s, cx| s.focus(window, cx));
        self.area.overlays.push(Overlay::Bookmark(Bookmarking { bot_host, bot, bot_name, chat, title, quote, note }));
        cx.notify();
    }

    /// The Bookmark… box: the passage (quoted, cut short), the note, Cancel and Save; Enter saves.
    pub(super) fn bookmark_view(&mut self, i: usize, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let Some(Overlay::Bookmark(b)) = self.area.overlays.get(i) else {
            return div().into_any_element();
        };
        let b = b.clone();
        let responses = vec![
            kit::response("bookmark-cancel", say("common.cancel", &[]), Response::Plain)
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| this.close_overlay(cx)))
                .into_any_element(),
            kit::response("bookmark-save", say("common.save", &[]), Response::Suggested)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| this.save_bookmark(i, cx)))
                .into_any_element(),
        ];
        let quote = div()
            .id("bookmark-quote")
            .w_full()
            .max_h(px(160.))
            .overflow_y_scroll()
            .pl(px(10.))
            .border_l_2()
            .border_color(look.dim.opacity(0.5))
            .text_color(look.dim)
            .child(SharedString::from(b.quote.clone()));
        let note = div()
            .w_full()
            .capture_action(cx.listener(move |this, _: &gpui_kit::input::Enter, _, cx| {
                this.save_bookmark(i, cx);
                cx.stop_propagation();
            }))
            .child(Input::new(&b.note));
        let extra = kit::column().gap(px(10.)).w_full().child(quote).child(note).into_any_element();
        kit::alert(
            "bookmark",
            say("bookmarks.heading", &[]),
            Some(say("bookmarks.body", &[("bot", b.bot_name.as_str().into())]).into()),
            Some(extra),
            responses,
            460.,
            look,
        )
        .into_any_element()
    }

    /// Save: the passage and note added to the Bot's Bookmarks page through its host, the chat as its source; done,
    /// said; refused, why.
    fn save_bookmark(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some(Overlay::Bookmark(b)) = self.area.overlays.get(i) else { return };
        let b = b.clone();
        let note = b.note.read(cx).value().to_string();
        self.area.overlays.remove(i);
        let Some(client) = self.network.client(&b.bot_host) else {
            let why = say("html_links.not_connected", &[]);
            self.failure = Some(say("bookmarks.failed", &[("why", why.as_str().into())]));
            cx.notify();
            return;
        };
        let source = Source::chat(&b.title, &b.chat.id);
        let (bot, quote) = (b.bot.clone(), b.quote.clone());
        let task = self.runtime.spawn(async move { client.bookmark_add(&bot, &quote, &note, Some(&source)).await });
        let name = b.bot_name;
        cx.spawn(async move |weak, cx| {
            let done = match task.await {
                Ok(Ok(_)) => Ok(()),
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let _ = weak.update(cx, |this, cx| {
                match done {
                    Ok(()) => this.toast(say("bookmarks.added", &[("bot", name.as_str().into())]), cx),
                    Err(why) => this.failure = Some(say("bookmarks.failed", &[("why", why.as_str().into())])),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}
