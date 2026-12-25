//! A theme's pictures for a bar: Emission's address bar and the browser's and the terminal's tabs, each a picture whose
//! two ends keep their shape and whose middle's stretched between them (a skin's "address" and "tabs").

use std::sync::Arc;

use baude_theme::{
    stylesheet::{Place, Span},
    Theme, ThreeSlice};
use gpui::{Div, Hsla, InteractiveElement, ParentElement, RenderImage, Styled, div, prelude::FluentBuilder, px};

use crate::{
    scene::render_image,
    skin::{edged, placed},
};

/// The tallest a bar is drawn, and the widest an end of it: a package saying more is wrong, not a window's bar.
const MOST: u32 = 200;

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
    /// The picture (its 2x if it has one), its middle, its words' ink; None without a picture, or with one that can't be
    /// cut as it says.
    fn cut(art: &baude_theme::Image, ends: [u32; 2], height: u32) -> Option<Self> {
        let read = |bytes: &[u8]| image::load_from_memory(bytes).ok().map(|i| i.to_rgba8());
        let whole = read(art.art2x.unwrap_or(art.art))?;
        if height == 0 || height > MOST || ends.iter().any(|e| *e > MOST) {
            return None;
        }
        let (height, ends) = (height as f32, ends.map(|e| e as f32));
        let scale = whole.height() as f32 / height;
        let [left, right] = ends.map(|e| (e * scale).round() as u32);
        let across = whole.width().checked_sub(left.checked_add(right)?)?;
        let cut = |x: u32, wide: u32| (wide > 0).then(|| image::imageops::crop_imm(&whole, x, 0, wide, whole.height()).to_image());
        // (stretched many times over: from a copy already wide, so its ends aren't blurred into the bar)
        let middle = art.middle2x.or(art.middle).and_then(read).or_else(|| cut(left, across));
        let middle = middle.map(|m| crate::skin::repeated(&m, true, false).unwrap_or(m));
        let parts = [cut(0, left), middle, cut(left + across, right)].map(|p| p.map(|p| render_image(edged(&p))));
        Some(Self { parts, ends, height, ink: art.ink.map(crate::skin::hsla) })
    }

    fn of(theme: &Theme, slice: &ThreeSlice, picked: bool) -> Option<Self> {
        Self::cut(&slice.image(theme.artwork()?, picked)?, slice.slice, slice.height)
    }

    /// The picture, as a box's first child: filling it, whatever its width.
    pub fn picture(&self) -> Div {
        let [left, middle, right] = self.parts.clone();
        let [l, r] = self.ends;
        let (start, all) = (Place::Start(0.), Span::Part { of: 1., less: 0. });
        let piece = |image: Option<Arc<RenderImage>>, wide: Span, at: Place| image.map(|i| placed(i, (wide, all), (at, start), (0., 0.)));
        div()
            .absolute()
            .inset_0()
            .children(piece(middle, Span::Part { of: 1., less: l + r }, Place::Start(l)))
            .children(piece(left, Span::Px(l), start))
            .children(piece(right, Span::Px(r), Place::End(0.)))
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
    Bar::of(theme, theme.artwork()?.skin.as_ref()?.address.as_ref()?, false)
}

/// The skin's art for tabs; one in front as the rest where it has none of its own.
pub fn tabs(theme: &Theme) -> Option<Tabs> {
    let slice = theme.artwork()?.skin.as_ref()?.tabs.as_ref()?;
    let rest = Bar::of(theme, slice, false)?;
    let picked = Bar::of(theme, slice, true).unwrap_or_else(|| rest.clone());
    Some(Tabs { rest, picked })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(wide: u32, tall: u32) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(wide, tall, image::Rgba([1, 2, 3, 255])).write_to(&mut out, image::ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn widths(bar: &Bar) -> [Option<i32>; 3] {
        // (its edge apart)
        bar.parts.clone().map(|p| p.map(|i| i.size(0).width.0 - 2))
    }

    #[test]
    fn a_bars_picture_is_cut_at_its_ends() {
        let (one, two) = (png(18, 26), png(36, 52));
        let art = baude_theme::Image { art: &one, art2x: None, middle: None, middle2x: None, ink: None };
        let bar = Bar::cut(&art, [7, 7], 26).unwrap();
        assert_eq!((widths(&bar), bar.ends, bar.height), ([Some(7), Some(256), Some(7)], [7., 7.], 26.));
        // (its 2x: twice the pixels, drawn as wide)
        let bar = Bar::cut(&baude_theme::Image { art2x: Some(&two), ..art }, [7, 7], 26).unwrap();
        assert_eq!((widths(&bar), bar.ends), ([Some(14), Some(256), Some(14)], [7., 7.]));
    }

    #[test]
    fn a_picture_that_cant_be_cut_as_said_is_none() {
        let one = png(18, 26);
        let art = |bytes| baude_theme::Image { art: bytes, art2x: None, middle: None, middle2x: None, ink: None };
        assert!(Bar::cut(&art(&one), [12, 12], 26).is_none());
        assert!(Bar::cut(&art(&one), [7, 7], 0).is_none());
        assert!(Bar::cut(&art(&one), [7, 7], u32::MAX).is_none());
        assert!(Bar::cut(&art(&one), [u32::MAX, u32::MAX], 26).is_none());
        assert!(Bar::cut(&art(b"not a picture"), [7, 7], 26).is_none());
    }
}
