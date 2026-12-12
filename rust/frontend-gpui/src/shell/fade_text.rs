//! A one-line name that, too long for its place, is cut and fades out at the cut instead of ending in "…"
//! (pickers.FadeLabel, snapshot_faded): its last CUT_FADE px (a third of its width at most) going from as it is to
//! gone, whatever's behind it (a row hovered, picked, a theme's card) showing through, nothing painted over it. gpui
//! has no alpha mask, so the fade is the line painted again in thin strips, each clipped to its strip and fainter
//! than the last: a ramp, one strip FADE_STEP px wide. And a working chat's dot pulsing (PulseDot).

use gpui::{
    Bounds, ContentMask, IntoElement, Pixels, SharedString, Styled, TextAlign, TextRun, canvas, point, px, rems, size,
};

/// How far in from the cut the fade begins (pickers.CUT_FADE).
const CUT_FADE: f32 = 28.;
/// One strip of the ramp.
const FADE_STEP: f32 = 4.;

/// text in the inherited text style, faded at its end where it's cut; as narrow as anything (its least width nothing).
pub(super) fn fade_text(text: impl Into<SharedString>) -> impl IntoElement {
    // (one line: a title with a new line in it drawn on one)
    let text: SharedString = text.into();
    let text: SharedString = if text.contains('\n') { text.replace('\n', " ").into() } else { text };
    canvas(
        |_, _, _| (),
        move |bounds: Bounds<Pixels>, _, window, cx| {
            if text.is_empty() {
                return;
            }
            let style = window.text_style();
            let font_size = style.font_size.to_pixels(window.rem_size());
            let line_height = window.line_height();
            let shaped = |alpha: f32, window: &mut gpui::Window| {
                let run = TextRun {
                    len: text.len(),
                    font: style.font(),
                    color: style.color.opacity(alpha),
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                };
                window.text_system().shape_line(text.clone(), font_size, &[run], None)
            };
            let origin = point(bounds.origin.x, bounds.origin.y + (bounds.size.height - line_height) / 2.);
            let line = shaped(1., window);
            let width = bounds.size.width;
            if line.width <= width {
                let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
                return;
            }
            let fade = px(CUT_FADE).min(width / 3.);
            let rest = Bounds::new(bounds.origin, size(width - fade, bounds.size.height));
            window.with_content_mask(Some(ContentMask { bounds: rest }), |window| {
                let _ = line.paint(origin, line_height, TextAlign::Left, None, window, cx);
            });
            let steps = (f32::from(fade) / FADE_STEP).ceil().max(1.) as usize;
            for i in 0..steps {
                let from = width - fade + fade * (i as f32 / steps as f32);
                let to = width - fade + fade * ((i + 1) as f32 / steps as f32);
                let alpha = 1. - (i as f32 + 0.5) / steps as f32;
                let strip = Bounds::new(point(bounds.origin.x + from, bounds.origin.y), size(to - from, bounds.size.height));
                let faded = shaped(alpha, window);
                window.with_content_mask(Some(ContentMask { bounds: strip }), |window| {
                    let _ = faded.paint(origin, line_height, TextAlign::Left, None, window, cx);
                });
            }
        },
    )
    .flex_1()
    .min_w_0()
    // (room for the line's height at the sidebar's sizes: gpui's line is about 1.6 of the text's size)
    .h(rems(1.7))
}

/// A working chat's dot, its opacity pulsing (client_core::desktop::pulse) PULSE_FPS times a second while its window's
/// the one looked at; a view of its own, so only it's drawn again. Held at full under a scene (shots alike).
pub(super) struct PulseDot {
    pub colour: gpui::Hsla,
    still: bool,
    due: bool,
}

impl PulseDot {
    pub(super) fn new(colour: gpui::Hsla, still: bool) -> Self {
        PulseDot { colour, still, due: false }
    }
}

impl gpui::Render for PulseDot {
    fn render(&mut self, window: &mut gpui::Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        // (every dot in step: one start for all)
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        let looked_at = window.is_window_active();
        let level = if self.still {
            1.
        } else {
            client_core::desktop::pulse(START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64(), looked_at)
        };
        if looked_at && !self.still && !self.due {
            self.due = true;
            cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(1000 / client_core::desktop::PULSE_FPS))
                    .await;
                let _ = this.update(cx, |this, cx| {
                    this.due = false;
                    cx.notify();
                });
            })
            .detach();
        }
        super::view::tinted("baude/baude-dot-symbolic.svg", self.colour.opacity(level))
    }
}
