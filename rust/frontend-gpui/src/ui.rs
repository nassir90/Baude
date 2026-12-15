//! The small pieces every GPUI page is drawn with, Baude's and Record's alike: the sizes read from the theme's tokens
//! (Metrics), a column, a row, an icon, a flat button.

use gpui::{Div, Hsla, IntoElement, Styled, div, px, svg};
use gpui_kit::{Sizable, button::{Button, ButtonVariants}};

/// Sizes from schema/tokens, read once per frame from the theme.
#[derive(Clone, Copy)]
pub struct Metrics {
    pub body: f32,
    pub caption: f32,
    pub mono: f32,
    pub bar: f32,
    pub chat_max: f32,
    pub chat_tighten: f32,
    pub chat_h: f32,
    pub message: f32,
    /// The chat's padding above its first message and under its last (gap.chat-v).
    pub chat_v: f32,
    pub bubble: f32,
    pub card: f32,
    pub code: f32,
    pub composer: f32,
    /// A code block's height at most (replies' and tool outputs'): 2/3 of the chat's visible height, at least 160
    /// (CodeBlock.max_height, GTK's set_code_max_height); past it, it scrolls inside.
    pub code_max: f32,
}

impl Metrics {
    /// The chat's text at the zoom Ctrl/⌘ + − 0 set: its sizes in proportion (the sidebar's and header's left alone).
    pub fn zoomed(mut self, zoom: f32) -> Self {
        self.body *= zoom;
        self.caption *= zoom;
        self.mono *= zoom;
        self
    }

    pub fn of(theme: &baude_theme::Theme) -> Self {
        let n = |path, fallback| {
            theme
                .number(baude_theme::Mode::Light, path)
                .unwrap_or(fallback)
        };
        // (text at the size GTK's is on this desktop, every size in proportion: 12 on a Mac, not the tokens' 15)
        let body = n("font.body", 15.);
        let scale = crate::theme::text_scale(theme);
        Self {
            body: body * scale,
            caption: n("font.caption", 12.5) * scale,
            mono: n("font.mono", 13.5) * scale,
            bar: n("gap.bar", 46.),
            chat_max: n("gap.chat-max", 860.),
            chat_tighten: n("gap.chat-tighten", 600.),
            chat_h: n("gap.chat-h", 16.),
            message: n("gap.message", 8.),
            chat_v: n("gap.chat-v", 12.),
            bubble: n("radius.bubble", 12.),
            card: n("radius.card", 8.),
            code: n("radius.code", 6.),
            composer: n("radius.composer", 12.),
            code_max: 600.,
        }
    }
}

pub fn column() -> Div {
    div().flex().flex_col().min_h_0().min_w_0()
}

pub fn row() -> Div {
    div().flex().flex_row().items_center().min_w_0()
}

pub fn icon(path: &'static str) -> gpui::Svg {
    svg().path(path).size(px(16.)).flex_shrink_0()
}

pub fn tinted(path: &'static str, color: Hsla) -> impl IntoElement {
    icon(path).text_color(color)
}

/// A flat header or sidebar button: an icon, a label, or both (pressed: the toggle's shade).
pub fn flat(id: impl Into<gpui::ElementId>) -> Button {
    Button::new(id).ghost().small()
}

