//! A message box's Markdown styled as it's typed, in every box a message is written in (the chat's, Meta's, an Inbox
//! ask's reply, a side question's, the feedback note): client_core::markdown_box reads the text, as GTK's boxes do;
//! here its looks are the input's highlight styles. A style here can't change a stretch's size or font, so headings
//! are bold at the text's size and code is shaded; markup is faint rather than hidden (an input's text can't be).
//! A style's colour goes over the text's (gpui blends it), so faint and shade are the text's colour mixed with the
//! background's, opaque.

use std::rc::Rc;

use client_core::markdown_box::{self as md, LineLook, Mark};
use gpui::{FontStyle, FontWeight, HighlightStyle, UnderlineStyle, px};
use gpui_kit::{ActiveTheme, input::Styler};

/// The styler every message box is given (InputState::styled).
pub(super) fn styler() -> Styler {
    Rc::new(|text, cx| {
        let theme = cx.theme();
        let (fg, bg) = (theme.foreground, theme.background);
        let mix = |alpha: f32| bg.blend(fg.opacity(alpha));
        let faded = |alpha: f32| HighlightStyle { color: Some(mix(alpha)), ..Default::default() };
        // (code on the words' colour at .07, as Python's box drew its code: composerview)
        let shade = HighlightStyle { background_color: Some(mix(0.07)), ..Default::default() };
        // (a quote's words and a list's markers as faint as markdown.* says; links and @names in the accent's words)
        let quote = frontend_gpui::theme::number_or("markdown.quote-opacity", 0.85, cx);
        let marker = frontend_gpui::theme::number_or("markdown.marker-opacity", 0.7, cx);
        let accent = frontend_gpui::theme::accent_text(cx);
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let link = HighlightStyle {
            color: Some(accent),
            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(accent), wavy: false }),
            ..Default::default()
        };
        let mut out = Vec::new();
        let mut at = 0;
        for (line, marks) in text.split('\n').zip(md::marks(text, None)) {
            let whole = at..at + line.len();
            match marks.look {
                Some(LineLook::Code) => out.push((whole.clone(), shade)),
                Some(LineLook::Fence) => {
                    out.push((whole.clone(), shade));
                    out.push((whole.clone(), faded(0.45)));
                }
                Some(LineLook::Quote) => out.push((whole.clone(), faded(quote))),
                Some(LineLook::Heading(_)) => out.push((whole.clone(), bold)),
                Some(LineLook::Item(_)) | None => {}
            }
            for (range, mark) in marks.marks {
                let style = match mark {
                    Mark::Inline => shade,
                    Mark::Bold => bold,
                    Mark::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..Default::default() },
                    Mark::Link => link,
                    Mark::Mention => HighlightStyle {
                        color: Some(accent),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                    Mark::Marker => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..faded(marker) },
                    Mark::Markup | Mark::QuoteMarker => faded(0.35),
                };
                out.push((at + range.start..at + range.end, style));
            }
            at = whole.end + 1;
        }
        out
    })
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
