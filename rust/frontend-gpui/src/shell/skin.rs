//! A theme package's skin drawn in GPUI: the scene's sky behind the window, glass, the cards chats are drawn on
//! (papers, liquid-glass blobs), the Inbox's foil, the side panel's shelf of presents or orbs, and 3-slice art.
//! What it draws comes from baude_theme::Look; how, from themeskin.py's CSS.

use std::{rc::Rc, sync::Arc};

use baude_theme::{Color, Look, Paper};
use gpui::{
    AnyElement, Bounds, BoxShadow, Corners, Div, Hsla, IntoElement, ParentElement, Pixels,
    RenderImage, Rgba, Styled, Window, canvas, div, linear_color_stop, linear_gradient, point,
    prelude::FluentBuilder, px, size,
};
use image::{Frame, ImageReader, RgbaImage};

pub fn hsla(color: Color) -> Hsla {
    let [r, g, b, a] = color.0;
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: a as f32 / 255.,
    }
    .into()
}

pub struct Skin {
    pub look: Look,
    textures: std::collections::BTreeMap<String, Arc<RenderImage>>,
    pub presents: Vec<Arc<RenderImage>>,
    pub wood: Option<Arc<RenderImage>>,
    pub welcome: Option<Arc<RenderImage>>,
    pub tabs: Option<Rc<Slice>>,
    pub tabs_selected: Option<Rc<Slice>>,
}

impl Skin {
    pub fn new(theme: &baude_theme::Theme) -> Self {
        let look = theme.look();
        let textures = look
            .papers
            .iter()
            .filter_map(|(name, paper)| Some((name.clone(), decode(paper.texture.as_deref()?)?)))
            .collect();
        let shelf = look.shelf.as_ref();
        let presents = shelf
            .map(|shelf| {
                shelf
                    .presents
                    .iter()
                    .filter_map(|bytes| decode(bytes))
                    .collect()
            })
            .unwrap_or_default();
        let wood = shelf.and_then(|shelf| decode(shelf.wood.as_deref()?));
        let welcome = look
            .welcome
            .as_ref()
            .and_then(|picture| decode(&picture.bytes));
        let tab = theme
            .artwork()
            .and_then(|artwork| Some((artwork, artwork.skin.as_ref()?.tabs.as_ref()?)));
        let slice = |selected| {
            tab.and_then(|(artwork, spec)| Slice::new(spec, spec.image(artwork, selected)?))
                .map(Rc::new)
        };
        Self {
            textures,
            presents,
            wood,
            welcome,
            tabs: slice(false),
            tabs_selected: slice(true),
            look,
        }
    }

    /// A scene is drawn behind the window: its chrome see-through over the sky.
    pub fn scened(&self) -> bool {
        self.look.backdrop.is_some()
    }

    pub fn gold(&self) -> Hsla {
        self.look
            .gold
            .map(hsla)
            .unwrap_or_else(|| gpui::rgb(0xffd36b).into())
    }

    pub fn header_ink(&self) -> Option<Hsla> {
        self.look.header_ink.map(hsla)
    }

    pub fn font(&self, role: &str) -> Option<gpui::SharedString> {
        self.look
            .fonts
            .get(role)
            .map(|family| family.clone().into())
    }

    /// The sky the scene stands in, top to bottom: zenith to horizon over the top two thirds, then the ground.
    pub fn backdrop(&self) -> Option<Div> {
        let sky = self.look.backdrop?;
        let (zenith, horizon, ground) = (hsla(sky.zenith), hsla(sky.horizon), hsla(sky.ground));
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex_grow()
                        .h(gpui::relative(0.66))
                        .bg(linear_gradient(
                            180.,
                            linear_color_stop(zenith, 0.),
                            linear_color_stop(horizon, 1.),
                        )),
                )
                .child(div().h(gpui::relative(0.34)).bg(linear_gradient(
                    180.,
                    linear_color_stop(horizon, 0.),
                    linear_color_stop(ground, 1.),
                ))),
        )
    }

    /// A box of glass (the sidebar's head under a glass skin).
    pub fn glass(&self, content: Div) -> Div {
        match (self.look.glass, self.look.surface("search")) {
            (_, Some("blob")) if self.look.blob.is_some() => self.blob(content, None, true),
            (Some(glass), _) => content
                .rounded(px(glass.radius))
                .bg(hsla(glass.fill))
                .border_1()
                .border_color(hsla(glass.edge))
                .text_color(gpui::white()),
            _ => content,
        }
    }

    /// Liquid glass: a gradient drop with a gloss over its top half and a rim (tint: the chat's, over it).
    pub fn blob(&self, content: Div, tint: Option<Color>, whole: bool) -> Div {
        let Some(blob) = &self.look.blob else {
            return content;
        };
        let [top, bottom] = blob.fill;
        let content = content
            .relative()
            .bg(linear_gradient(
                180.,
                linear_color_stop(hsla(top), 0.),
                linear_color_stop(hsla(bottom), 1.),
            ))
            .border_1()
            .border_color(hsla(blob.rim).opacity(0.55))
            .text_color(hsla(blob.ink))
            .shadow(vec![BoxShadow {
                color: hsla(blob.shadow),
                offset: point(px(0.), px(6.)),
                blur_radius: px(14.),
                spread_radius: px(-4.),
            }]);
        let radius = px(if whole {
            blob.radius
        } else {
            blob.radius.min(20.)
        });
        let gloss = hsla(blob.gloss);
        content
            .rounded(radius)
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(gpui::relative(0.45))
                    .rounded_t(radius)
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(gloss, 0.),
                        linear_color_stop(gloss.opacity(0.), 1.),
                    )),
            )
            .when_some(tint.filter(|tint| tint.0[3] > 0), |el, tint| {
                el.child(div().absolute().inset_0().rounded(radius).bg(hsla(tint)))
            })
    }

    /// The Inbox's row: red foil with a gold rule inset (Christmas), or a blob in the Inbox's colours.
    pub fn inbox_row(&self, content: Div) -> Div {
        match self.look.surface("inbox") {
            Some("foil") if self.look.foil.is_some() => {
                let foil = self.look.foil.unwrap();
                content
                    .relative()
                    .rounded(px(foil.radius))
                    .min_h(px(34.))
                    .bg(linear_gradient(
                        160.,
                        linear_color_stop(hsla(foil.from), 0.),
                        linear_color_stop(hsla(foil.to), 1.),
                    ))
                    .text_color(hsla(foil.ink))
                    .shadow(vec![BoxShadow {
                        color: gpui::black().opacity(0.45),
                        offset: point(px(0.), px(3.)),
                        blur_radius: px(6.),
                        spread_radius: px(0.),
                    }])
                    .child(
                        div()
                            .absolute()
                            .inset(px(4.))
                            .rounded(px((foil.radius - 3.).max(1.)))
                            .border(px(1.5))
                            .border_color(hsla(foil.rule)),
                    )
            }
            Some("blob") if self.look.blob.is_some() => {
                let blob = self.look.blob.as_ref().unwrap();
                let [top, bottom] = blob.inbox;
                content
                    .relative()
                    .rounded(px(blob.radius))
                    .min_h(px(32.))
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(hsla(top), 0.),
                        linear_color_stop(hsla(bottom), 1.),
                    ))
                    .border_1()
                    .border_color(hsla(blob.rim).opacity(0.55))
                    .text_color(hsla(blob.inbox_ink))
                    .shadow(vec![BoxShadow {
                        color: hsla(blob.shadow),
                        offset: point(px(0.), px(6.)),
                        blur_radius: px(14.),
                        spread_radius: px(-4.),
                    }])
            }
            _ => content,
        }
    }

    /// A chat's row on its card (themeskin.css's .card-<kind>): its paper and what's printed on it.
    pub fn card(&self, kind: &str, key: &str, selected: bool, content: Div) -> Div {
        let gold = self.gold();
        let card = if kind == "blob" {
            let tint = self
                .look
                .blob
                .as_ref()
                .filter(|b| !b.tints.is_empty())
                .map(|b| *baude_theme::pick(key, &b.tints));
            self.blob(content.px(px(16.)).py(px(8.)), tint, false)
        } else if let Some(paper) = self.look.paper_of(kind) {
            self.paper(kind, paper, content)
        } else {
            content
        };
        card.when(selected, |card| {
            card.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(4.))
                    .border_2()
                    .border_color(gold),
            )
            .shadow(vec![BoxShadow {
                color: gpui::black().opacity(0.5),
                offset: point(px(0.), px(3.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
            }])
        })
    }

    fn paper(&self, kind: &str, paper: &Paper, content: Div) -> Div {
        let name = match kind {
            "kraft" | "tag" => "kraft",
            "evergreen" => "evergreen",
            "greeting" => "greeting",
            _ => "postcard",
        };
        let gold = self.gold();
        let ink = hsla(paper.ink);
        let mut card = content
            .relative()
            .rounded(px(paper.radius))
            .bg(hsla(paper.paper))
            .text_color(ink)
            .px(px(14.))
            .py(px(9.))
            .shadow(vec![BoxShadow {
                color: gpui::black().opacity(0.45),
                offset: point(px(0.), px(3.)),
                blur_radius: px(5.),
                spread_radius: px(-1.),
            }]);
        if let Some(texture) = self.textures.get(name).cloned() {
            card = card.child(tile(texture, paper.radius));
        }
        let red: Hsla = gpui::rgb(0xc8261d).into();
        let blue: Hsla = gpui::rgb(0x2b4c9a).into();
        match kind {
            "note" => card.border_l_4().border_color(gold).pl(px(12.)),
            "tag" => card.pl(px(30.)).child(
                div()
                    .absolute()
                    .left(px(8.))
                    .top(gpui::relative(0.5))
                    .mt(px(-5.))
                    .size(px(10.))
                    .rounded_full()
                    .bg(gpui::black().opacity(0.35))
                    .border_1()
                    .border_color(ink.opacity(0.4)),
            ),
            "ticket" => card
                .pr(px(40.))
                .child(
                    div()
                        .absolute()
                        .right(px(34.))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .border_l_1()
                        .border_dashed()
                        .border_color(ink.opacity(0.4)),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(12.))
                        .top(gpui::relative(0.5))
                        .mt(px(-5.))
                        .size(px(10.))
                        .rounded_full()
                        .bg(ink.opacity(0.25)),
                ),
            "postcard" => card
                .pr(px(44.))
                .child(
                    div()
                        .absolute()
                        .right(px(40.))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .border_l_1()
                        .border_dashed()
                        .border_color(ink.opacity(0.4)),
                )
                .child(
                    div()
                        .absolute()
                        .right(px(6.))
                        .top(px(4.))
                        .size(px(22.))
                        .bg(red)
                        .border_2()
                        .border_color(gpui::rgb(0xffe9b0)),
                ),
            "airmail" => card.child(airmail(red, blue)),
            "letter" => card.pl(px(26.)).child(
                div()
                    .absolute()
                    .left(px(16.))
                    .top_0()
                    .bottom_0()
                    .w(px(1.))
                    .bg(red.opacity(0.47)),
            ),
            "evergreen" | "greeting" => {
                card.child(div().absolute().inset(px(4.)).border_1().border_color(gold))
            }
            _ => card,
        }
    }

    /// The side panel's page switcher under the skin: presents on a shelf, orbs on a bar, or None (Baude's own).
    pub fn switcher(&self) -> Option<&'static str> {
        match self.look.surface("bottomBar") {
            Some("shelf") if !self.presents.is_empty() => Some("shelf"),
            Some("orbs") if self.look.orbs.is_some() => Some("orbs"),
            _ => None,
        }
    }

    /// A shelf's wood under its presents, snow along its front.
    pub fn shelf(&self, content: Div) -> Div {
        let Some(shelf) = &self.look.shelf else {
            return content;
        };
        let mut bar = content.relative();
        bar = bar.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(18.))
                .child(match &self.wood {
                    Some(wood) => tile(wood.clone(), 0.).into_any_element(),
                    None => div().size_full().bg(gpui::rgb(0x7a4a22)).into_any_element(),
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .h(px(4.))
                        .bg(hsla(shelf.snow)),
                ),
        );
        bar
    }

    pub fn present(&self, index: usize) -> Option<Arc<RenderImage>> {
        (!self.presents.is_empty()).then(|| self.presents[index % self.presents.len()].clone())
    }

    /// An orb: a glossy ball in the orb colours (picked: brighter and bigger).
    pub fn orb(&self, picked: bool, icon: AnyElement) -> Div {
        let Some(orbs) = &self.look.orbs else {
            return div().child(icon);
        };
        let colors = if picked { &orbs.colors } else { &orbs.idle };
        let (outer, inner) = (colors.first().copied(), colors.last().copied());
        let size = if picked { 40. } else { 34. };
        div()
            .relative()
            .size(px(size))
            .rounded_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(linear_gradient(
                180.,
                linear_color_stop(hsla(outer.unwrap()), 0.),
                linear_color_stop(hsla(inner.unwrap()), 1.),
            ))
            .border_1()
            .border_color(gpui::white().opacity(0.6))
            .shadow(vec![BoxShadow {
                color: hsla(orbs.shadow),
                offset: point(px(0.), px(3.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
            }])
            .text_color(hsla(orbs.icon))
            .child(
                div()
                    .absolute()
                    .top(px(1.))
                    .left(px(4.))
                    .right(px(4.))
                    .h(gpui::relative(0.48))
                    .rounded_full()
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(gpui::white().opacity(0.75), 0.),
                        linear_color_stop(gpui::white().opacity(0.), 1.),
                    )),
            )
            .child(icon)
    }
}

/// A picture repeated over its box (a paper's texture, the shelf's wood).
fn tile(image: Arc<RenderImage>, radius: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let size_px = image.size(0);
            let (w, h) = (size_px.width.0 as f32, size_px.height.0 as f32);
            if w < 1. || h < 1. {
                return;
            }
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let mut y = 0.;
                while y < f32::from(bounds.size.height) {
                    let mut x = 0.;
                    while x < f32::from(bounds.size.width) {
                        let frame =
                            Bounds::new(bounds.origin + point(px(x), px(y)), size(px(w), px(h)));
                        let _ = window.paint_image(
                            frame,
                            Corners::all(px(0.)),
                            image.clone(),
                            0,
                            false,
                        );
                        x += w;
                    }
                    y += h;
                }
            });
        },
    )
    .absolute()
    .inset_0()
    .rounded(px(radius))
}

/// Airmail's border: red and blue stripes round the card.
fn airmail(red: Hsla, blue: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let (w, h) = (f32::from(bounds.size.width), f32::from(bounds.size.height));
            let band = 3.;
            let mut paint = |x: f32, y: f32, bw: f32, bh: f32, color: Hsla| {
                window.paint_quad(gpui::fill(
                    Bounds::new(bounds.origin + point(px(x), px(y)), size(px(bw), px(bh))),
                    color,
                ));
            };
            let mut i = 0usize;
            let mut x = 0.;
            while x < w {
                let color = [Some(red), None, Some(blue), None][i % 4];
                if let Some(color) = color {
                    paint(x, 0., 6f32.min(w - x), band, color);
                    paint(x, h - band, 6f32.min(w - x), band, color);
                }
                x += 6.;
                i += 1;
            }
            let mut y = 0.;
            while y < h {
                let color = [Some(red), None, Some(blue), None][i % 4];
                if let Some(color) = color {
                    paint(0., y, band, 6f32.min(h - y), color);
                    paint(w - band, y, band, 6f32.min(h - y), color);
                }
                y += 6.;
                i += 1;
            }
        },
    )
    .absolute()
    .inset_0()
}

/// 3-slice art (skin.json's tabs and address): ends drawn as they are, the middle repeated to the width.
pub struct Slice {
    normal: Vec<Piece>,
    retina: Option<Vec<Piece>>,
    height: f32,
    padding: [u32; 4],
    ink: Option<Hsla>,
}

struct Piece {
    image: Arc<RenderImage>,
    width: f32,
}

impl Slice {
    fn new(spec: &baude_theme::ThreeSlice, art: baude_theme::Image<'_>) -> Option<Self> {
        Some(Self {
            normal: Self::pieces(art.art, art.middle, spec.slice, 1)?,
            retina: art
                .art2x
                .and_then(|art2x| Self::pieces(art2x, art.middle2x, spec.slice, 2)),
            height: spec.height as f32,
            padding: spec.padding,
            ink: art.ink.map(hsla),
        })
    }

    fn pieces(
        bytes: &[u8],
        underlay: Option<&[u8]>,
        [left, right]: [u32; 2],
        scale: u32,
    ) -> Option<Vec<Piece>> {
        let art = decode_rgba(bytes)?;
        let [left, right] = [left.checked_mul(scale)?, right.checked_mul(scale)?];
        let width = art.width();
        let center = width.checked_sub(left.checked_add(right)?)?;
        if center == 0 || art.height() == 0 {
            return None;
        }
        let mut pieces: Vec<_> = [(0, left), (left, center), (width - right, right)]
            .into_iter()
            .map(|(offset, width)| {
                let image =
                    image::imageops::crop_imm(&art, offset, 0, width, art.height()).to_image();
                Piece {
                    image: render_image(image),
                    width: width as f32 / scale as f32,
                }
            })
            .collect();
        if let Some(underlay) = underlay.and_then(decode_rgba) {
            pieces.push(Piece {
                image: render_image(underlay),
                width: 0.,
            });
        }
        Some(pieces)
    }

    pub fn wrap(self: &Rc<Self>, content: impl IntoElement) -> Div {
        let art = Rc::clone(self);
        let [top, right, bottom, left] = self.padding.map(|value| px(value as f32));
        div()
            .flex()
            .items_center()
            .relative()
            .flex_shrink_0()
            .min_h(px(self.height))
            .pt(top)
            .pr(right)
            .pb(bottom)
            .pl(left)
            .when_some(self.ink, |element, ink| element.text_color(ink))
            .child(
                canvas(
                    |_, _, _| {},
                    move |bounds, (), window, _| art.paint(bounds, window),
                )
                .absolute()
                .inset_0(),
            )
            .child(content)
    }

    fn paint(&self, bounds: Bounds<Pixels>, window: &mut Window) {
        let pieces = if window.scale_factor() >= 1.5 {
            self.retina.as_ref().unwrap_or(&self.normal)
        } else {
            &self.normal
        };
        let [left, middle, right] = &pieces[..3] else {
            return;
        };
        let outer = f32::from(bounds.size.width);
        let cap_scale = (outer / (left.width + right.width).max(outer)).min(1.);
        let left_width = left.width * cap_scale;
        let right_width = right.width * cap_scale;
        let width = (outer - left_width - right_width).max(0.);
        let repeats = (width / middle.width).round().max(1.) as usize;
        let tile = width / repeats as f32;
        let mut paint = |piece: &Piece, x: f32, width: f32| {
            if width <= 0. {
                return;
            }
            let frame = Bounds::new(
                bounds.origin + point(px(x), px(0.)),
                size(px(width), bounds.size.height),
            );
            let _ = window.paint_image(
                frame,
                Corners::default(),
                Arc::clone(&piece.image),
                0,
                false,
            );
        };
        if let Some(underlay) = pieces.get(3) {
            paint(underlay, (left_width - 1.).max(0.), width + 2.);
        }
        paint(left, 0., left_width);
        for i in 0..repeats {
            paint(middle, left_width + i as f32 * tile, tile);
        }
        paint(right, outer - right_width, right_width);
    }
}

fn decode_rgba(bytes: &[u8]) -> Option<RgbaImage> {
    let image = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    Some(image.into_rgba8())
}

pub fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    decode_rgba(bytes).map(render_image)
}

fn render_image(mut rgba: RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([Frame::new(rgba)]))
}
