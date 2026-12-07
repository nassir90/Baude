//! A one-line text that, too long for its width, is cut and fades out at the cut instead of ending in "…"
//! (pickers.FadeLabel), what was searched for in it shaded with the find highlight (P780). GPUI has no alpha masks:
//! the letters under the fade are drawn more and more see-through, so whatever's behind shows through.

use gpui::{Hsla, IntoElement, SharedString, Styled, TextRun, canvas, px, relative};

/// px: how far in from the cut the fade begins (pickers.CUT_FADE).
const CUT_FADE: f32 = 28.;

/// text in the style it's in (its colour and font as its parent's), spans (characters) shaded found.
pub(super) fn fade_text(text: String, spans: Vec<(usize, usize)>, found: Option<Hsla>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, _, window, cx| {
            if text.is_empty() {
                return;
            }
            let style = window.text_style();
            let size = style.font_size.to_pixels(window.rem_size());
            let line_height = window.line_height();
            let font = style.font();
            let run = |len: usize, alpha: f32, marked: bool| TextRun {
                len,
                font: font.clone(),
                color: style.color.opacity(alpha),
                background_color: found.filter(|_| marked).map(|f| f.opacity(f.a * alpha)),
                underline: None,
                strikethrough: None,
            };
            let shared = SharedString::from(text.clone());
            let whole = window.text_system().shape_line(shared.clone(), size, &[run(text.len(), 1., false)], None);
            let width = f32::from(bounds.size.width);
            let fade = CUT_FADE.min(width / 3.);
            let cut = f32::from(whole.width) > width;
            let mut runs: Vec<TextRun> = Vec::new();
            for (n, (at, ch)) in text.char_indices().enumerate() {
                let alpha = if cut {
                    let x = f32::from(whole.x_for_index(at + ch.len_utf8()));
                    ((width - x) / fade + 1.).clamp(0., 1.).min(if x > width { 0. } else { 1. })
                } else {
                    1.
                };
                let marked = spans.iter().any(|&(a, b)| a <= n && n < b);
                match runs.last_mut() {
                    Some(last) if last.color == run(0, alpha, marked).color && last.background_color.is_some() == marked => {
                        last.len += ch.len_utf8()
                    }
                    _ => runs.push(run(ch.len_utf8(), alpha, marked)),
                }
            }
            let line = window.text_system().shape_line(shared, size, &runs, None);
            let y = bounds.origin.y + (bounds.size.height - line_height) / 2.;
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let _ = line.paint(gpui::point(bounds.origin.x, y), line_height, window, cx);
            });
        },
    )
    .w(relative(1.))
    .h(px(20.))
}
