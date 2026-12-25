//! A theme's pictures for a bar: Emission's address bar and the browser's and the terminal's tabs, each a picture whose
//! two ends keep their shape and whose middle's stretched between them (a skin's "address" and "tabs").

use std::sync::Arc;

use baude_theme::{Color, Theme};
use gpui::{Div, Hsla, InteractiveElement, ParentElement, RenderImage, Styled, StyledImage as _, div, img, prelude::FluentBuilder, px};
use image::RgbaImage;
use serde_json::Value;

use crate::scene::render_image;

/// A bar's picture, cut in three, and the ink of the words on it (none said: the window's).
#[derive(Clone)]
pub struct Bar {
    /// Left end, middle, right end; how wide each end is drawn.
    parts: [Option<Arc<RenderImage>>; 3],
    ends: [f32; 2],
    pub height: f32,
    pub ink: Option<Hsla>,
}

/// The tabs': one not in front, and the one in front.
#[derive(Clone)]
pub struct Tabs {
    pub rest: Bar,
    pub picked: Bar,
}

impl Bar {
    /// spec's picture art (its 2x if it has one), its middle, its words' ink; None without a picture, or with one that
    /// can't be cut as it says.
    fn of(theme: &Theme, spec: &Value, art: &str, middle: &str, ink: &str) -> Option<Self> {
        let picture = |key: &str| {
            let file = |key: &str| theme.artwork()?.asset(spec.get(key)?.as_str()?);
            let bytes = file(&format!("{key}2x")).or_else(|| file(key))?;
            image::load_from_memory(bytes).ok().map(|i| i.to_rgba8())
        };
        let whole = picture(art)?;
        let height = spec.get("height")?.as_f64()? as f32;
        let ends = match spec.get("slice") {
            None => [0., 0.],
            Some(slice) => {
                let of = |i: usize| slice.get(i)?.as_f64().map(|v| v.max(0.) as f32);
                [of(0)?, of(1)?]
            }
        };
        if height <= 0. {
            return None;
        }
        let scale = whole.height() as f32 / height;
        let [left, right] = ends.map(|e| (e * scale).round() as u32);
        let across = whole.width().checked_sub(left + right)?;
        let cut = |x: u32, wide: u32| {
            (wide > 0).then(|| render_image(image::imageops::crop_imm(&whole, x, 0, wide, whole.height()).to_image()))
        };
        let middle = picture(middle).map(|m: RgbaImage| render_image(m)).or_else(|| cut(left, across));
        Some(Self {
            parts: [cut(0, left), middle, cut(left + across, right)],
            ends,
            height,
            ink: spec.get(ink).and_then(Value::as_str).and_then(Color::from_skin).map(crate::skin::hsla),
        })
    }

    /// The picture, as a box's first child: filling it, whatever its width.
    pub fn picture(&self) -> Div {
        let [left, middle, right] = self.parts.clone();
        let piece = |image: Option<Arc<RenderImage>>, place: Div| {
            image.map(|i| place.absolute().top_0().bottom_0().overflow_hidden().child(img(i).size_full().object_fit(gpui::ObjectFit::Fill)))
        };
        let [l, r] = self.ends.map(px);
        div()
            .absolute()
            .inset_0()
            .children(piece(middle, div().left(l).right(r)))
            .children(piece(left, div().left_0().w(l)))
            .children(piece(right, div().right_0().w(r)))
    }
}

/// What a tab's words are in: the picture's ink, else the strip's.
pub fn tab_ink(art: Option<&Tabs>, picked: bool, ink: Hsla) -> Hsla {
    art.and_then(|t| if picked { t.picked.ink } else { t.rest.ink }).unwrap_or(ink)
}

/// A tab (its first child yet to come) on the skin's picture, standing on the strip's foot; without one, the one in
/// front a shade darker.
pub fn tab<E: Styled + ParentElement + InteractiveElement + FluentBuilder>(tab: E, art: Option<&Tabs>, picked: bool, ink: Hsla) -> E {
    match art {
        Some(tabs) => {
            let bar = if picked { &tabs.picked } else { &tabs.rest };
            tab.h(px(bar.height)).self_end().text_color(tab_ink(art, picked, ink)).child(bar.picture())
        }
        None => tab
            .rounded(px(6.))
            .text_color(ink)
            .when(picked, |el| el.bg(ink.opacity(0.1)))
            .hover(|el| el.bg(ink.opacity(0.07))),
    }
}

/// The skin's art for the address bar.
pub fn address(theme: &Theme) -> Option<Bar> {
    Bar::of(theme, skin(theme, "address")?, "art", "middle", "ink")
}

/// The skin's art for tabs; one in front as the rest where it has none of its own.
pub fn tabs(theme: &Theme) -> Option<Tabs> {
    let spec = skin(theme, "tabs")?;
    let rest = Bar::of(theme, spec, "art", "middle", "ink")?;
    let picked = Bar::of(theme, spec, "selected", "selectedMiddle", "selectedInk").unwrap_or_else(|| rest.clone());
    Some(Tabs { rest, picked })
}

fn skin<'a>(theme: &'a Theme, key: &str) -> Option<&'a Value> {
    theme.artwork()?.skin.as_ref()?.properties.get(key)
}
