//! A box a message is written in, the same wherever there's one: a chat's, Meta's (Baude's and Record's), a side
//! question's, an Inbox ask's reply. Its Markdown's styled as it's typed (markdown_style), "- " made a real bullet, a
//! quote's > drawn as its rule. Enter is a new line, a list's next item in a list; Shift+Enter a plain one; Tab and
//! Shift+Tab a list item in or out; ⌘Enter (Ctrl+Enter elsewhere) sends (BaudeInternal#588: P238-1, P772-1).

use client_core::{copy::say, markdown_box::{self as md, LineLook, Mark}};
use gpui::{App, Context, Entity, InteractiveElement, SharedString, Window, px};
use std::{cell::RefCell, rc::Rc};
use gpui_kit::{ActiveTheme, input::{Enter, IndentInline, InputEvent, InputState, LineMark, OutdentInline, PageLine}};

/// The keys that send, as they're said: "⌘Enter", or "Ctrl+Enter".
pub fn send_key() -> String {
    say(if cfg!(target_os = "macos") { "composer.send_key_mac" } else { "composer.send_key" }, &[])
}

/// A message box's text, growing up to `rows` lines.
pub fn dress(input: InputState, rows: usize) -> InputState {
    input
        .auto_grow(1, rows)
        .styled(crate::markdown_style::styler())
        .format_paste(md::pasted_list)
        .page_layout(|text, _, cx| quotes(text, cx))
        // (a table stays as it's written: a message box draws none)
        .page_changes(|input| vec![0..input.value().len()])
}

/// A quote's lines: their > hidden, always, its rule in its place. Every other line as it's written.
fn quotes(text: &str, cx: &App) -> Vec<PageLine> {
    let theme = cx.theme();
    md::marks(text, None)
        .into_iter()
        .map(|line| {
            let mut out = PageLine::default();
            let marker = line.marks.iter().find(|(_, mark)| *mark == Mark::QuoteMarker).map(|(range, _)| range.end);
            if let (Some(LineLook::Quote), Some(marker)) = (line.look, marker) {
                out.inset = px(theme.quote_width + theme.quote_padding);
                out.mark = LineMark::Quote(1);
                out.spans.lead(marker, 0);
            }
            out
        })
        .collect()
}

/// "- " made a real bullet as it's written in input: a box whose text is given back as Markdown as it's sent
/// (markdown_box::to_markdown).
pub fn follow_bullets<T: 'static>(input: &Entity<InputState>, window: &mut Window, cx: &mut Context<T>) {
    // (what it said before a bullet was made in it, and after: an undo back to the first leaves it)
    let made = Rc::new(RefCell::new(None::<(SharedString, SharedString)>));
    cx.subscribe_in(input, window, move |_, input, event, window, cx| {
        if !matches!(event, InputEvent::Change) {
            return;
        }
        let (input, made) = (input.clone(), made.clone());
        window.defer(cx, move |window, cx| {
            let was = input.read(cx).value();
            match &*made.borrow() {
                Some((before, after)) if *before == was || *after == was => return,
                _ => {}
            }
            crate::page_editor::make_bullets(&input, window, cx);
            let now = input.read(cx).value();
            *made.borrow_mut() = (now != was).then_some((was, now));
        });
    })
    .detach();
}

/// text, a message's Markdown, put back in input to be changed or sent again: its lists as they're written there, the
/// caret at its end.
pub fn put_back(input: &mut InputState, text: &str, window: &mut Window, cx: &mut Context<InputState>) {
    let text = md::with_bullets(text);
    let end = text.len();
    input.set_value(text, window, cx);
    input.set_cursor(end, window, cx);
}

/// Files picked with a box's +, named in it where the caret is.
pub fn name_files(input: &mut InputState, paths: &[std::path::PathBuf], window: &mut Window, cx: &mut Context<InputState>) {
    let names: String = paths.iter().map(|path| format!(" \"{}\" ", path.display())).collect();
    input.replace(names, window, cx);
}

/// What's selected, or the caret's line, a list's level (or a code block's lines) in or out.
pub fn indent(input: &Entity<InputState>, step: i32, window: &mut Window, cx: &mut App) {
    let editor = input.read(cx);
    if editor.is_composing() {
        return;
    }
    let text = editor.value().to_string();
    let selection = editor.selection_range();
    let reversed = !selection.is_empty() && editor.cursor() == selection.start;
    if let Some((next, kept)) = client_core::composer::indent_selection(&text, selection, step) {
        input.update(cx, |editor, cx| {
            editor.replace_range(0..text.len(), next, window, cx);
            editor.restore_selection(kept, reversed, cx);
        });
        cx.stop_propagation();
    }
}

/// The box's keys, on what's round it (el): what it does with them comes before the text's own.
pub fn keys<E: InteractiveElement, T: 'static>(
    el: E,
    input: &Entity<InputState>,
    send: impl Fn(&mut T, &mut Window, &mut Context<T>) + 'static,
    cx: &mut Context<T>,
) -> E {
    let (inward, outward, entered) = (input.clone(), input.clone(), input.clone());
    el.capture_action(move |_: &IndentInline, window, cx| indent(&inward, 1, window, cx))
        .capture_action(move |_: &OutdentInline, window, cx| indent(&outward, -1, window, cx))
        .capture_action(cx.listener(move |this, enter: &Enter, window, cx| {
            // (an input method composing: its Enter commits the text, nothing sent)
            if entered.read(cx).is_composing() {
                return cx.stop_propagation();
            }
            if enter.secondary {
                send(this, window, cx);
                cx.stop_propagation();
            } else if crate::page_editor::enter_continues_list(&entered, window, cx) {
                cx.stop_propagation();
            }
        }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, IntoElement, ParentElement, Render, Styled, TestAppContext, div};
    use gpui_kit::input::Input;

    struct Box {
        input: Entity<InputState>,
        sent: Vec<String>,
    }

    impl Render for Box {
        fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let send = |this: &mut Self, _: &mut Window, cx: &mut Context<Self>| {
                let text = md::to_markdown(&this.input.read(cx).value());
                this.sent.push(text);
            };
            keys(div().w(px(400.)).debug_selector(|| "box".into()), &self.input, send, cx).child(Input::new(&self.input))
        }
    }

    #[gpui::test]
    fn enter_goes_on_with_a_list_and_only_the_send_keys_send(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let mut made = None;
        let window = cx.add_window(|window, cx| {
            let view = cx.new(|cx| {
                let input = cx.new(|cx| dress(InputState::new(window, cx), 8));
                follow_bullets(&input, window, cx);
                input.update(cx, |input, cx| input.focus(window, cx));
                Box { input, sent: Vec::new() }
            });
            made = Some(view.clone());
            gpui_kit::Root::new(view, window, cx)
        });
        let view = made.unwrap();
        let cx = &mut gpui::VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        let value = |cx: &mut gpui::VisualTestContext| cx.update(|_, cx| view.read(cx).input.read(cx).value().to_string());
        cx.simulate_input("- one");
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.simulate_input("two");
        cx.run_until_parked();
        assert_eq!(value(cx), "• one\n• two");
        // (Enter on an empty item ends the list; a quote's > hidden, taken whole by Backspace at its words' start)
        cx.simulate_keystrokes("enter enter");
        cx.simulate_input("> said");
        cx.run_until_parked();
        assert!(value(cx).ends_with("\n> said"), "{}", value(cx));
        cx.simulate_keystrokes("home backspace");
        assert!(value(cx).ends_with("\nsaid"), "{}", value(cx));
        assert!(view.read_with(cx, |b, _| b.sent.is_empty()));
        cx.simulate_keystrokes(if cfg!(target_os = "macos") { "cmd-enter" } else { "ctrl-enter" });
        assert_eq!(view.read_with(cx, |b, _| b.sent.clone()), ["- one\n- two\nsaid"]);

        // (put back, a list has its bullets; an undo past one made stays undone)
        let put = |text: &str, cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| view.read(cx).input.clone().update(cx, |input, cx| put_back(input, text, window, cx)));
            cx.run_until_parked();
        };
        put("- one\n- two", cx);
        assert_eq!(value(cx), "• one\n• two");
        // (past its most lines it scrolls)
        let tall = |cx: &mut gpui::VisualTestContext| cx.debug_bounds("box").unwrap().size.height;
        put(&"line\n".repeat(7), cx);
        let most = tall(cx);
        put(&"line\n".repeat(60), cx);
        assert_eq!(tall(cx), most);
    }
}
