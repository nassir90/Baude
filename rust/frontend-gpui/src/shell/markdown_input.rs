//! A message box's Markdown styled as it's typed, in every box a message is written in (the chat's, Meta's, an Inbox
//! ask's reply, a side question's, the feedback note): client_core::markdown_box reads the text, as GTK's boxes do;
//! here its looks are the input's highlight styles. A style here can't change a stretch's size or font, so headings
//! are bold at the text's size and code is shaded; markup is faint rather than hidden (an input's text can't be).
//! A style's colour goes over the text's (gpui blends it), so faint and shade are the text's colour mixed with the
//! background's, opaque.


use client_core::markdown_box as md;
use gpui::{Context, Entity, Window};
use gpui_kit::input::{InputState, Styler};
use super::Shell;

pub(super) fn indent_message(input: &Entity<InputState>, step: i32, window: &mut Window, cx: &mut Context<Shell>) {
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

/// The styler every message box is given (InputState::styled): the library's, a page's line written in has it too.
pub(super) fn styler() -> Styler {
    frontend_gpui::markdown_style::styler()
}

impl super::Shell {
    /// "- " made a real bullet in the chat's box as it's written (markdown_box::bullets_to_make, as GTK's box): a
    /// character for a character, the caret kept where it was; sent as "-" again (Shell::send). Not over what an undo
    /// or redo puts back, nor while an input method composes or text's selected (made once that's over). Made after
    /// the frame (not while the window's drawn), as one change to the chat's host-kept draft.
    pub(super) fn bullets_follow(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        // (an undo or redo asked for: what the next look finds is what it put back, even if nothing changed)
        let undoing = std::mem::take(&mut self.undoing);
        let (value, caret, busy) = {
            let input = self.composer.read(cx);
            (input.value().to_string(), input.cursor(), input.is_composing() || input.has_selection())
        };
        if busy || self.bullets_seen.as_deref() == Some(value.as_str()) {
            return;
        }
        self.bullets_seen = Some(value.clone());
        if undoing {
            return;
        }
        let line = value[..caret.min(value.len())].matches('\n').count();
        if md::bullets_to_make(&value, Some(line)).is_empty() {
            return;
        }
        cx.defer_in(window, move |this, window, cx| this.make_bullets(&value, window, cx));
    }

    fn make_bullets(&mut self, value: &str, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) {
        let (now, caret, busy) = {
            let input = self.composer.read(cx);
            (input.value().to_string(), input.cursor(), input.is_composing() || input.has_selection())
        };
        // (changed since it was looked at: the next look makes them)
        if busy || now != value {
            self.bullets_seen = None;
            return;
        }
        let line = value[..caret.min(value.len())].matches('\n').count();
        let starts: Vec<usize> = std::iter::once(0).chain(value.match_indices('\n').map(|(i, _)| i + 1)).collect();
        let mut changes: Vec<(usize, usize, String)> = md::bullets_to_make(value, Some(line))
            .into_iter()
            .filter_map(|(line, byte, glyph)| {
                let at = starts.get(line)? + byte;
                let len = value.get(at..)?.chars().next()?.len_utf8();
                Some((at, len, glyph.to_string()))
            })
            .collect();
        // (from the end, so each edit's place is as it was found)
        changes.sort_by_key(|c| std::cmp::Reverse(c.0));
        let moved: isize = changes.iter().filter(|(at, ..)| *at < caret).map(|(_, len, g)| g.len() as isize - *len as isize).sum();
        let composer = self.composer.clone();
        self.bullets_making = true;
        composer.update(cx, |input, cx| {
            for (at, len, glyph) in &changes {
                input.replace_range(*at..at + len, glyph.clone(), window, cx);
            }
            input.set_cursor((caret as isize + moved).max(0) as usize, window, cx);
        });
        self.bullets_making = false;
        self.bullets_seen = Some(self.composer.read(cx).value().to_string());
        // (the draft kept by its host told once, the bullets in it)
        self.draft_typed(None, cx);
        cx.notify();
    }
}
