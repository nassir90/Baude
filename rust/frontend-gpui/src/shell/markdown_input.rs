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
        let shade = HighlightStyle { background_color: Some(mix(0.08)), ..Default::default() };
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
        let link = HighlightStyle {
            color: Some(theme.link),
            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(theme.link), wavy: false }),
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
                Some(LineLook::Quote) => out.push((whole.clone(), faded(0.7))),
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
                        color: Some(theme.link),
                        font_weight: Some(FontWeight::SEMIBOLD),
                        ..Default::default()
                    },
                    Mark::Marker => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..faded(0.7) },
                    Mark::Markup | Mark::QuoteMarker => faded(0.35),
                };
                out.push((at + range.start..at + range.end, style));
            }
            at = whole.end + 1;
        }
        out
    })
}
