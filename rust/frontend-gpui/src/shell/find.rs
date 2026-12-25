//! Find in the chat (⌘F/Ctrl+F): a bar over the chat with
//! the words looked for, its count ("3 of 12", "No matches"), previous, next and ×; the matching's client-core's
//! (find). Each match is marked where it is in the found.match tint, the current one in found.current's (the views
//! mark them: gpui-kit's set_find), and its message scrolled to. Enter steps on, wrapping; Esc or × closes it.

use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, Subscription, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use client_core::{copy::say, find};

use super::{Shell, main_menu::OpenFind};

pub(super) struct Find {
    input: Entity<InputState>,
    matches: Vec<(usize, usize)>,
    at: Option<usize>,
    _changes: Subscription,
}

impl Shell {
    pub(super) fn on_open_find(&mut self, _: &OpenFind, window: &mut Window, cx: &mut Context<Self>) {
        if self.find.is_none() {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(say("find.placeholder", &[])));
            let changes = cx.subscribe_in(&input, window, |this, input, event, _, cx| match event {
                InputEvent::Change => {
                    let words = input.read(cx).value().to_string();
                    this.find_look(&words, cx);
                }
                InputEvent::PressEnter { .. } => this.find_step(true, cx),
                _ => {}
            });
            self.find = Some(Find { input, matches: Vec::new(), at: None, _changes: changes });
        }
        if let Some(f) = &self.find {
            let input = f.input.clone();
            input.update(cx, |s, cx| s.focus(window, cx));
            let words = input.read(cx).value().to_string();
            self.find_look(&words, cx);
        }
        cx.notify();
    }

    pub(super) fn find_look(&mut self, words: &str, cx: &mut Context<Self>) {
        let blocks = std::rc::Rc::clone(&self.shown);
        if let Some(f) = &mut self.find {
            // (counted in the text as it's drawn (Markdown's words, not its marks), as the views mark them)
            f.matches = blocks
                .iter()
                .enumerate()
                .flat_map(|(i, b)| (0..find::occurrences(&drawn_text(find::block_text(b)), words).len()).map(move |n| (i, n)))
                .collect();
            f.at = f.matches.len().checked_sub(1);
        }
        self.find_show(cx);
    }

    pub(super) fn find_step(&mut self, forward: bool, cx: &mut Context<Self>) {
        if let Some(f) = &mut self.find {
            f.at = find::step(f.at, f.matches.len(), forward);
        }
        self.find_show(cx);
    }

    fn find_show(&mut self, cx: &mut Context<Self>) {
        if let Some(block) = self.find_current() {
            self.list.pause_following_tail();
            self.list.scroll_to_reveal_item(block);
            gpui_kit::text::reveal_found(self.sel_window());
            // (drawn again once it's laid out where it's scrolled to: the current match's place is read a frame on)
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(30)).await;
                let _ = weak.update(cx, |_, cx| cx.notify());
            })
            .detach();
        }
        cx.notify();
    }

    pub(super) fn find_close(&mut self, cx: &mut Context<Self>) {
        self.find = None;
        cx.notify();
    }

    /// The bar's input, while it's open.
    pub(super) fn find_input(&self) -> Option<Entity<InputState>> {
        self.find.as_ref().map(|f| f.input.clone())
    }

    /// The block of the current match.
    pub(super) fn find_current(&self) -> Option<usize> {
        let f = self.find.as_ref()?;
        f.matches.get(f.at?).map(|(b, _)| *b)
    }

    /// What the views mark this frame: the words looked for in found.*'s tints (light or dark), the current match's
    /// block (where it's drawn) and which of its matches it is; none while find's closed or looks for nothing.
    pub(super) fn find_marks(&self, cx: &gpui::App) -> Option<gpui_kit::text::FindMarks> {
        let f = self.find.as_ref()?;
        let words = f.input.read(cx).value().to_string();
        if words.trim().is_empty() {
            return None;
        }
        let at = f.at.and_then(|at| f.matches.get(at).copied());
        Some(gpui_kit::text::FindMarks {
            words,
            found: frontend_gpui::theme::token_or("found.match", gpui::hsla(0.13, 1., 0.5, 0.3), cx),
            current: frontend_gpui::theme::token_or("found.current", gpui::hsla(0.1, 1., 0.5, 0.7), cx),
            current_in: at.and_then(|(block, _)| self.list.bounds_for_item(block)),
            current_n: at.map_or(usize::MAX, |(_, n)| n),
        })
    }

    /// The bar, while it's open.
    pub(super) fn find_bar(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let f = self.find.as_ref()?;
        let theme = cx.theme().clone();
        let words = f.input.read(cx).value().to_string();
        let count = find::count(f.at, f.matches.len(), &words);
        // (↑ ↓ and × alike, as GTK's find bar has them: flat buttons of one size, each an icon, in line; they were three
        // characters, each its own size and height (BaudeInternal#683))
        let fg = theme.foreground;
        let button = |id: &'static str, icon: &'static str, tip: String| {
            super::view::flat(id).tooltip(tip).child(super::view::icon(icon).text_color(fg))
        };
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(12.))
                .py(px(6.))
                .w_full()
                .border_b_1()
                .border_color(theme.border)
                .child(div().flex_1().child(Input::new(&f.input)))
                .child(div().text_color(theme.muted_foreground).text_size(px(12.)).child(count))
                .child(button("find-prev", "adwaita/go-up-symbolic.svg", say("find.previous", &[])).on_click(cx.listener(|this, _, _, cx| this.find_step(false, cx))))
                .child(button("find-next", "adwaita/go-down-symbolic.svg", say("find.next", &[])).on_click(cx.listener(|this, _, _, cx| this.find_step(true, cx))))
                .child(button("find-close", "adwaita/window-close-symbolic.svg", say("common.close", &[])).on_click(cx.listener(|this, _, _, cx| this.find_close(cx))))
                .when(f.matches.is_empty() && !words.trim().is_empty(), |el| el)
                .into_any_element(),
        )
    }
}

/// Markdown's text as it's drawn: its words and code, not its marks, links' targets or fences (each paragraph, item
/// and block a line of its own), so a match counted here is one a view marks. A picture's alt text isn't: it's drawn.
fn drawn_text(markdown: &str) -> String {
    use pulldown_cmark::{Event, Parser, Tag, TagEnd};
    let mut out = String::new();
    let mut in_picture = false;
    for event in Parser::new(markdown) {
        match event {
            Event::Start(Tag::Image { .. }) => in_picture = true,
            Event::End(TagEnd::Image) => in_picture = false,
            Event::Text(_) | Event::Code(_) if in_picture => {}
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak => out.push('\n'),
            Event::End(TagEnd::Paragraph | TagEnd::Heading(_) | TagEnd::Item | TagEnd::CodeBlock) => out.push('\n'),
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_links_target_and_marks_arent_counted() {
        let drawn = super::drawn_text("see [docs](https://x/login) then **login**");
        assert_eq!(client_core::find::occurrences(&drawn, "login").len(), 1);
        assert_eq!(super::drawn_text("![the login page](login.png)\n\nIts login").trim(), "Its login");
    }
}
