//! How a page's Markdown looks, said once: its lines are read by client_core::markdown_page::line_looks, and drawn by
//! what's here in the box it's written in (page_editor: Record's notes, the Memory and docs pages), and in those that
//! show what an agent's changes put in. The sizes are a chat's message's at the text's own
//! size, in proportion at any other (a page's zoom); a quote's and a bullet's come from the theme's markdown.* tokens.

use std::collections::BTreeSet;
use std::ops::Range;

use client_core::markdown_page::{self as page, LineKind, Look};
use gpui::{App, FontStyle, FontWeight, HighlightStyle, Hsla, StrikethroughStyle, UnderlineStyle, px, rgba};
use gpui_kit::ActiveTheme;
use gpui_kit::input::{InputState, LineMark, PageLine, Styler};
pub use gpui_kit::text::{code_shade, heading, heading_scale};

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
/// In a message box, as in the chat: a list's bullet's column, at its edge, a digit of its number's, and a level's
/// more; and the space round a heading against the text's size.
const CLOSE_COL: f32 = 9.;
const CLOSE_DIGIT: f32 = 7.;
const CLOSE_INDENT: f32 = 12.;
const CLOSE: f32 = 0.3;
/// About as wide as a list's number has a digit.
const DIGIT: f32 = 8.;
/// A code block's words in from its shade's sides.
pub const CODE_PAD: f32 = 12.;
pub const RULE: f32 = 2.;
/// The space over every line, against the text's size.
pub const LINE_SPACE: f32 = 0.25;

/// The space over and under a heading, against the text's size. Its size and weight are every heading's
/// (gpui_kit::text::heading).
pub fn heading_space(level: u8) -> (f32, f32) {
    let (above, below) = match level {
        0 | 1 => (20., 6.),
        2 => (18., 6.),
        3 => (16., 4.),
        4 => (14., 4.),
        _ => (12., 4.),
    };
    (above / 11., below / 11.)
}

pub fn quote_ink(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.background.blend(theme.foreground.opacity(theme.quote_opacity))
}

pub fn marker_ink(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.background.blend(theme.foreground.opacity(theme.marker_opacity))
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
        // (links in the accent's words, light or dark, the picked one's)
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
    lines(text, shown, false, cx)
}

/// A message box's: a page's, its lines close together and its lists at its edge, as the message will be sent.
fn message_layout(text: &str, shown: &BTreeSet<usize>, cx: &App) -> Vec<PageLine> {
    lines(text, shown, true, cx)
}

/// A box a message is written in: its Markdown as the chat will show it, its markup on the caret's line only.
pub fn message(input: InputState) -> InputState {
    input.page_layout(message_layout).plain_tables().styled(std::rc::Rc::new(|text, cx| {
        let names = HighlightStyle { color: Some(crate::theme::accent_text(cx)), font_weight: Some(FontWeight::SEMIBOLD), ..Default::default() };
        styles(text, page::message_looks(text), names, cx)
    }))
}

fn lines(text: &str, shown: &BTreeSet<usize>, close: bool, cx: &App) -> Vec<PageLine> {
    let theme = cx.theme();
    let looks = if close { page::message_looks(text) } else { page::line_looks(text, &|_| true) };
    let kinds: Vec<LineKind> = looks.iter().map(|l| l.kind).collect();
    let mut item = 0.;
    text.split('\n')
        .zip(looks)
        .enumerate()
        .map(|(n, (line, look))| {
            let mut out = PageLine { above: if close { 0. } else { LINE_SPACE }, ..Default::default() };
            let hides = !shown.contains(&n);
            match look.kind {
                LineKind::Heading(level) => {
                    // (none over a message's first line)
                    let (above, below) = match (close, n) {
                        (false, _) => heading_space(level),
                        (true, 0) => (0., CLOSE),
                        (true, _) => (CLOSE, CLOSE),
                    };
                    (out.scale, out.weight, out.above) = (heading_scale(level, cx), Some(heading(level).1), above);
                    if !matches!(kinds.get(n + 1), Some(LineKind::Heading(_))) {
                        out.below = below;
                    }
                }
                LineKind::Item { level, bullet } => {
                    // (a long number has the room it takes)
                    let digits = if bullet { 0. } else { line[..item_head(line)].trim().len() as f32 };
                    item = match close {
                        true => CLOSE_COL.max(CLOSE_DIGIT * digits) + CLOSE_INDENT * level as f32,
                        false => item_inset(level) + (DIGIT * (digits + 1.) - MARKER_COL - MARKER_GAP).max(0.),
                    };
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
                    // (a bar for each >, side by side; Backspace takes the last of them)
                    let mark = &line[..look.marker];
                    let deep = mark.matches('>').count();
                    out.inset = px((theme.quote_width + theme.quote_padding) * deep as f32);
                    out.mark = LineMark::Quote(deep);
                    // (its > is the bar, on the caret's line too)
                    out.spans.lead(look.marker, mark.rfind('>').unwrap_or(0));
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
            let mut code: Vec<_> = look.spans.iter().filter(|(_, l)| *l == Look::Code).map(|(r, _)| r.clone()).collect();
            code.sort_by_key(|r| r.start);
            if !code.is_empty() {
                out.code = Some((theme.mono_font_family.clone(), code));
            }
            out.bold = look
                .spans
                .iter()
                .filter_map(|(r, l)| Some((r.clone(), style(*l, cx).font_weight?)))
                .collect();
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
    std::rc::Rc::new(move |text, cx| styles(text, page::line_looks(text, &|name| !empty.borrow().contains(name)), style(Look::Ref, cx), cx))
}

/// (names: how an @name is drawn: a message's in the accent's colour, a page's as its references)
fn styles(text: &str, looks: Vec<page::LineLook>, names: HighlightStyle, cx: &App) -> Vec<(Range<usize>, HighlightStyle)> {
    let mut out: Vec<(Range<usize>, HighlightStyle)> = Vec::new();
    let mut at = 0;
    for (line, look) in text.split('\n').zip(looks) {
        let whole = at..at + line.len();
        let ink = |color| HighlightStyle { color: Some(color), ..Default::default() };
        match look.kind {
            LineKind::Heading(level) => out.push((
                at + look.marker..whole.end,
                HighlightStyle { font_weight: Some(heading(level).1), ..Default::default() },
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
                let drawn = if look == Look::Ref { names } else { style(look, cx) };
                out.push((at + range.start..at + range.end, drawn));
            }
        }
        at = whole.end + 1;
    }
    out
}
