//! How a page's Markdown looks, said once: its lines are read by client_core::markdown_page::line_looks, and drawn by
//! what's here whether the page is the one box it's written in (page_editor: Record's notes, the Memory and docs
//! pages) or line by line under an agent's changes (page_lines). The sizes are a chat's message's at the text's own
//! size, in proportion at any other (a page's zoom); a quote's and a bullet's come from the theme's markdown.* tokens.

use std::collections::BTreeSet;
use std::ops::Range;

use client_core::markdown_page::{self as page, LineKind, Look};
use gpui::{App, FontStyle, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, UnderlineStyle, px, rgba};
use gpui_kit::ActiveTheme;
use gpui_kit::input::{LineMark, PageLine, Styler};

/// The pages a page links to that have nothing on them yet, by name: their links are grey.
pub type EmptyLinks = std::rc::Rc<std::cell::RefCell<BTreeSet<String>>>;

/// A list's inset, a level's more, the column its bullet is in, and the space between that and its words.
const LIST_PAD: f32 = 6.;
const INDENT: f32 = 18.;
const MARKER_COL: f32 = 16.;
const MARKER_GAP: f32 = 6.;
/// How far a list item's words are in, at a level.
pub fn item_inset(level: u8) -> f32 {
    LIST_PAD + INDENT * level as f32 + MARKER_COL + MARKER_GAP
}
/// A code block's words in from its shade's sides.
pub const CODE_PAD: f32 = 12.;
pub const RULE: f32 = 2.;
/// The space over every line, against the text's size.
pub const LINE_SPACE: f32 = 0.25;

/// A heading: its size in px where the text is at its own size (a chat's message's: shell::view), its weight, and the
/// space over and under it against the text's size.
pub struct Heading {
    pub px: f32,
    pub weight: FontWeight,
    pub above: f32,
    pub below: f32,
}

pub fn heading(level: u8) -> Heading {
    let (px, weight, above, below) = match level {
        0 | 1 => (22., FontWeight::BOLD, 20., 6.),
        2 => (18., FontWeight::SEMIBOLD, 18., 6.),
        3 => (16., FontWeight::SEMIBOLD, 16., 4.),
        4 => (15., FontWeight::SEMIBOLD, 14., 4.),
        5 => (15., FontWeight::SEMIBOLD, 12., 4.),
        _ => (15., FontWeight::MEDIUM, 12., 4.),
    };
    Heading { px, weight, above: above / 11., below: below / 11. }
}

/// A heading's size against the text's.
pub fn heading_scale(level: u8, cx: &App) -> f32 {
    let text = crate::theme::desktop_size().unwrap_or_else(|| crate::theme::number_or("font.body", 15., cx));
    heading(level).px / text
}

/// A code block's shade.
pub fn code_shade(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.06)
}

pub fn quote_ink(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.background.blend(theme.foreground.opacity(crate::theme::number_or("markdown.quote-opacity", 0.85, cx)))
}

pub fn marker_ink(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.background.blend(theme.foreground.opacity(crate::theme::number_or("markdown.marker-opacity", 0.7, cx)))
}

/// Markup where it shows: faint.
pub fn markup_ink(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.background.blend(theme.foreground.opacity(0.35))
}

/// How a stretch of a line's words is drawn (markup as where it shows).
pub fn style(look: Look, cx: &App) -> HighlightStyle {
    let grey = gpui::hsla(0., 0., 0.54, 1.);
    let line = |color| Some(UnderlineStyle { thickness: px(1.), color, wavy: false });
    let none = HighlightStyle::default();
    match look {
        Look::Bold => HighlightStyle { font_weight: Some(FontWeight::BOLD), ..none },
        Look::Italic => HighlightStyle { font_style: Some(FontStyle::Italic), ..none },
        Look::Strike => {
            HighlightStyle { strikethrough: Some(StrikethroughStyle { thickness: px(1.), color: None }), ..none }
        }
        Look::Highlight => HighlightStyle { background_color: Some(gpui::hsla(0.14, 0.92, 0.57, 0.35)), ..none },
        Look::Code => HighlightStyle { background_color: Some(code_shade(cx)), ..none },
        // (links in the accent's words, light or dark, the picked one's: diaryeditor's accent_text_rgba)
        Look::Link => {
            let accent = crate::theme::accent_text(cx);
            HighlightStyle { color: Some(accent), underline: line(Some(accent)), ..none }
        }
        Look::NewLink => HighlightStyle {
            color: Some(grey),
            font_style: Some(FontStyle::Italic),
            underline: line(Some(grey)),
            ..none
        },
        Look::Ref => HighlightStyle {
            color: Some(rgba(0x2f8f72ff).into()),
            font_weight: Some(FontWeight::SEMIBOLD),
            background_color: Some(rgba(0x4f8a7c24).into()),
            ..none
        },
        Look::Number => none,
        Look::Markup | Look::Hidden => HighlightStyle { color: Some(markup_ink(cx)), ..none },
    }
}

fn bullet_style(cx: &App) -> HighlightStyle {
    HighlightStyle { color: Some(marker_ink(cx)), font_weight: Some(FontWeight::BOLD), ..Default::default() }
}

/// How much of a list item's start hangs before its words: its indent, its bullet or number, and the space after.
fn item_head(line: &str) -> usize {
    let mark = line.len() - line.trim_start().len();
    let end = line[mark..].find(char::is_whitespace).map_or(line.len(), |i| mark + i);
    line.len() - line[end..].trim_start().len()
}

/// A page's box's lines (InputState::page_layout). Markup's hidden but on the lines in shown.
pub fn layout(text: &str, shown: &BTreeSet<usize>, cx: &App) -> Vec<PageLine> {
    let theme = cx.theme();
    let looks = page::line_looks(text, &|_| true);
    let kinds: Vec<LineKind> = looks.iter().map(|l| l.kind).collect();
    let mut item = 0.;
    text.split('\n')
        .zip(looks)
        .enumerate()
        .map(|(n, (line, look))| {
            let mut out = PageLine { above: LINE_SPACE, ..Default::default() };
            let hides = !shown.contains(&n);
            match look.kind {
                LineKind::Heading(level) => {
                    let h = heading(level);
                    (out.scale, out.weight, out.above) = (heading_scale(level, cx), Some(h.weight), h.above);
                    if !matches!(kinds.get(n + 1), Some(LineKind::Heading(_))) {
                        out.below = h.below;
                    }
                }
                LineKind::Item { level, bullet } => {
                    item = item_inset(level);
                    (out.inset, out.hang) = (px(item), item_head(line));
                    // (a * or + is kept as it's written, and drawn as the bullet it is)
                    let at = line.len() - line.trim_start().len();
                    if hides && bullet && line[at..].starts_with(['-', '*', '+']) {
                        let glyph = if level % 2 == 1 { "◦" } else { "•" };
                        out.spans.hide(at..at + 1);
                        out.spans.insert(at, glyph, bullet_style(cx));
                    }
                }
                LineKind::ItemMore => {
                    (out.inset, out.hang) = (px(item), look.marker);
                }
                LineKind::Quote => {
                    out.inset = px(theme.quote_width + theme.quote_padding);
                    out.mark = LineMark::Quote;
                    if hides {
                        out.spans.hide(0..look.marker);
                    }
                }
                LineKind::Code { .. } => {
                    out.family = Some(theme.mono_font_family.clone());
                    out.scale = crate::fonts::code_scale(&theme.mono_font_family);
                    (out.inset, out.right) = (px(CODE_PAD), px(CODE_PAD));
                    out.mark = LineMark::Shade(code_shade(cx));
                }
                LineKind::Rule => out.mark = LineMark::Rule(theme.border, px(RULE)),
                LineKind::Plain => {}
            }
            // (an item's own mark is drawn, hanging: not hidden)
            let own = out.hang;
            if hides {
                for (range, look) in &look.spans {
                    if matches!(look, Look::Markup | Look::Hidden) && range.start >= own {
                        out.spans.hide(range.clone());
                    }
                }
            }
            out
        })
        .collect()
}

/// A page's box's words styled, empty's links grey.
pub fn styler(empty: EmptyLinks) -> Styler {
    std::rc::Rc::new(move |text, cx| {
        let looks = page::line_looks(text, &|name| !empty.borrow().contains(name));
        let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
        let mut at = 0;
        for (line, look) in text.split('\n').zip(looks) {
            let whole = at..at + line.len();
            let ink = |color| HighlightStyle { color: Some(color), ..Default::default() };
            match look.kind {
                LineKind::Heading(level) => out.push((
                    at + look.marker..whole.end,
                    HighlightStyle { font_weight: Some(heading(level).weight), ..Default::default() },
                )),
                LineKind::Quote => {
                    out.push((at..at + look.marker, ink(markup_ink(cx))));
                    out.push((at + look.marker..whole.end, ink(quote_ink(cx))));
                }
                _ => {}
            }
            let mut from = 0;
            if let LineKind::Item { bullet, .. } = look.kind {
                from = item_head(line);
                if bullet {
                    out.push((at..at + from, bullet_style(cx)));
                }
            }
            for (range, look) in look.spans {
                if range.start >= from {
                    out.push((at + range.start..at + range.end, style(look, cx)));
                }
            }
            at = whole.end + 1;
        }
        out
    })
}
