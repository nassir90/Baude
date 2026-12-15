//! A person's or a Bot's picture in the round, set into the page as GTK's .picture-shade sets it, or their initials on
//! their colour when there's no picture: Baude's left bar, the Git page's authors and Record's Bots tab draw them so.

use std::sync::Arc;

use client_core::side_panel::git::text;
use gpui::{AnyElement, FontWeight, Hsla, IntoElement, ParentElement, RenderImage, StyledImage, Styled, div, img, px};

fn hex(c: &str) -> Hsla {
    gpui::Rgba::try_from(c).map(Into::into).unwrap_or(gpui::black())
}

/// A picture (or initials) in the round, set into the page (tokens picture-shade.*): three inset shadows over it,
/// its rim darker inward and its middle as it is: a blur all round, one from the top edge, and a hairline ring just
/// inside the edge. inside rounds itself: GPUI's clip is square.
pub fn shaded(inside: impl IntoElement, size_px: f32) -> AnyElement {
    let shadow = |y: f32, blur: f32, spread: f32, alpha: f32| gpui::BoxShadow {
        color: gpui::black().opacity(alpha),
        offset: gpui::point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(spread),
        inset: true,
    };
    div()
        .relative()
        .size(px(size_px))
        .flex_none()
        .rounded_full()
        .overflow_hidden()
        .child(inside)
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded_full()
                .shadow(vec![shadow(0., 4., 0., 0.2), shadow(1., 2., 0., 0.28), shadow(0., 0., 1., 0.11)]),
        )
        .into_any_element()
}

/// Someone's or a Bot's initials on their colour, in the round, set into the page (shaded).
pub fn initials(name: &str, size_px: f32) -> AnyElement {
    let (top, bottom, ink) = text::avatar_colors(name);
    shaded(
        div()
            .size_full()
            .rounded_full()
            .bg(gpui::linear_gradient(
                180.,
                gpui::linear_color_stop(hex(top), 0.),
                gpui::linear_color_stop(hex(bottom), 1.),
            ))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(size_px * 0.42))
            .font_weight(FontWeight::BOLD)
            .text_color(hex(ink))
            .child(text::initials(name)),
        size_px,
    )
}

/// A Bot's face as Baude's left bar draws it: its picture, shaded, else its initials.
pub fn bot_face(name: &str, picture: Option<Arc<RenderImage>>, size_px: f32) -> AnyElement {
    match picture {
        Some(picture) => {
            shaded(img(picture).size_full().rounded_full().object_fit(gpui::ObjectFit::Cover), size_px)
        }
        None => initials(name, size_px),
    }
}

/// A picture's bytes (a PNG, a JPEG) as GPUI draws it, or None if they aren't one.
pub fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let rgba = image::load_from_memory(bytes).ok()?.to_rgba8();
    Some(crate::scene::render_image(rgba))
}
