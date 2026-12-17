//! A message box's Markdown styled as it's typed (shell::markdown_input's styler, and a page's line written in: page_lines):
//! client_core::markdown_box reads the text, as GTK's boxes do; here its looks are the input's highlight styles. A
//! style here can't change a stretch's size or font, so headings are bold at the text's size and code is shaded;
//! markup is faint rather than hidden (an input's text can't be). A style's colour goes over the text's (gpui blends
//! it), so faint and shade are the text's colour mixed with the background's, opaque.

use std::rc::Rc;

use client_core::markdown_box::{self as md, LineLook, Mark};
use gpui::{FontStyle, FontWeight, HighlightStyle, UnderlineStyle, px};
use gpui_kit::{ActiveTheme, input::Styler};

/// The styler every message box is given (InputState::styled).
pub fn styler() -> Styler {
    Rc::new(|text, cx| {
        let theme = cx.theme();
        let (fg, bg) = (theme.foreground, theme.background);
        let mix = |alpha: f32| bg.blend(fg.opacity(alpha));
        let faded = |alpha: f32| HighlightStyle { color: Some(mix(alpha)), ..Default::default() };
        // (code on the words' colour at .07, as Python's box drew its code: composerview)
        let shade = HighlightStyle { background_color: Some(mix(0.07)), ..Default::default() };
        // (a quote's words and a list's markers as faint as markdown.* says; links and @names in the accent's words)
        let quote = crate::theme::number_or("markdown.quote-opacity", 0.85, cx);
        let marker = crate::theme::number_or("markdown.marker-opacity", 0.7, cx);
        let accent = crate::theme::accent_text(cx);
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


/// A page's styler (page_editor): a message box's, and its [[links]] to other pages in the accent's words, underlined,
/// as a page draws its links (their brackets faint).
pub fn page_styler() -> Styler {
    page_styler_with(None)
}

/// The links of a page (as written between [[ ]]) whose pages have nothing on them yet: drawn grey, not in the accent
/// (recordnotes' empty-page links: P150-1).
pub type EmptyLinks = Rc<std::cell::RefCell<std::collections::BTreeSet<String>>>;

/// page_styler, empty's links grey.
pub fn page_styler_with(empty: Option<EmptyLinks>) -> Styler {
    let base = styler();
    Rc::new(move |text, cx| {
        let mut out = base(text, cx);
        let theme = cx.theme();
        let (fg, bg) = (theme.foreground, theme.background);
        let faint = HighlightStyle { color: Some(bg.blend(fg.opacity(0.35))), ..Default::default() };
        let accent = crate::theme::accent_text(cx);
        let link = HighlightStyle {
            color: Some(accent),
            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(accent), wavy: false }),
            ..Default::default()
        };
        let mut at = 0;
        for line in text.split('\n') {
            for (range, to) in client_core::markdown_page::links(line) {
                if let client_core::markdown_page::LinkTo::Page(name) = &to
                    && line[range.clone()].starts_with("[[")
                {
                    let (s, e) = (at + range.start, at + range.end);
                    let grey = empty.as_ref().is_some_and(|e| e.borrow().contains(name));
                    let style = if grey {
                        let dim = bg.blend(fg.opacity(0.5));
                        HighlightStyle {
                            color: Some(dim),
                            underline: Some(UnderlineStyle { thickness: px(1.), color: Some(dim), wavy: false }),
                            ..Default::default()
                        }
                    } else {
                        link
                    };
                    out.push((s..s + 2, faint));
                    out.push((s + 2..e.saturating_sub(2).max(s + 2), style));
                    out.push((e.saturating_sub(2)..e, faint));
                }
            }
            at += line.len() + 1;
        }
        out
    })
}
