//! A theme package's skin drawn in GPUI: the scene's sky behind the window, glass, the cards chats are drawn on
//! (papers, liquid-glass blobs), the Inbox's foil, the side panel's shelf of presents or orbs, and 3-slice art.
//! What it draws comes from baude_theme::Look; how it's drawn is here.

use std::sync::Arc;

use baude_theme::{
    Color, Look, Paper,
    stylesheet::{Extent, Node, Paint, Place, Span, Style, Stylesheet},
};
use gpui::{
    AnyElement, Bounds, BoxShadow, Corners, Div, Hsla, InteractiveElement, IntoElement,
    ParentElement, RenderImage, Rgba, StatefulInteractiveElement, Styled, StyledImage, canvas, div,
    linear_color_stop, linear_gradient, point, prelude::FluentBuilder, px, size,
};
use image::{ImageReader, RgbaImage};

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
    /// The pictures a Bot card's trim and ornament are drawn with (baude_theme::pictures: bows, the postmarked stamp,
    /// the perforation, baubles, holly, stars), by name.
    trims: std::collections::BTreeMap<String, Arc<RenderImage>>,
    /// The ribbon's colour on a red-toned card: the postcard's stamp.
    stamp: Hsla,
    pub presents: Vec<Arc<RenderImage>>,
    pub wood: Option<Arc<RenderImage>>,
    pub welcome: Option<Arc<RenderImage>>,
    /// The package's own theme.css (baude_theme::stylesheet), drawn where it styles Baude's widgets.
    css: Stylesheet,
    css_dark: Stylesheet,
    /// The package's options' choices drawn (settings.json's theme_options for it, as it was when this was made):
    /// another picked, the window makes its skin again.
    pub options_picked: std::collections::BTreeMap<String, String>,
    /// The CSS's pictures, decoded once.
    pictures:
        std::cell::RefCell<std::collections::BTreeMap<(u32, usize), Option<Arc<RenderImage>>>>,
    /// Whether the window's in its dark mode (set as it's drawn).
    dark: std::cell::Cell<bool>,
    gradients: std::cell::RefCell<std::collections::BTreeMap<String, Arc<RenderImage>>>,
    /// Narrow pictures stretched across a box, made wide (layers): by picture, and the axes made wide.
    widened: std::cell::RefCell<std::collections::BTreeMap<(u32, usize, bool, bool), Option<Arc<RenderImage>>>>,
}

/// A picture this narrow (px) stretched across a box is drawn from a copy repeated to WIDEN_TO px (Skin::widened).
const WIDEN_UNDER: i32 = 8;
const WIDEN_TO: u32 = 256;

/// The card an Inbox ask is on (Skin::ask_look): its kind, a drop's tint, and what's printed on it is in.
#[derive(Clone, Debug)]
pub struct AskLook {
    pub kind: String,
    pub tint: Option<Color>,
    pub inks: crate::worn::Inks,
}

impl Skin {
    pub fn new(theme: &baude_theme::Theme, pages: &[gpui::SharedString]) -> Self {
        Self::new_picked(theme, pages, options_picked(theme))
    }

    /// new, the theme's options' choices as given (settings.json's theme_options for it, as the window holds it).
    pub fn new_picked(
        theme: &baude_theme::Theme,
        pages: &[gpui::SharedString],
        options_picked: std::collections::BTreeMap<String, String>,
    ) -> Self {
        let look = theme.look();
        let textures = look
            .papers
            .iter()
            .filter_map(|(name, paper)| Some((name.clone(), decode_edged(paper.texture.as_deref()?)?)))
            .collect();
        // (a Bot card's trims: drawn as GTK's skin draws them, once, into a folder of this skin's own)
        let sk = theme.artwork().and_then(|a| a.skin.as_ref()).map(|s| s.properties.clone()).unwrap_or_default();
        let dir = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            serde_json::to_string(&sk).unwrap_or_default().hash(&mut h);
            format!("{:?}", look.gold).hash(&mut h);
            std::env::temp_dir().join(format!("baude-skin-pictures-{:x}", h.finish()))
        };
        let trims = if look.dressed() && baude_theme::pictures::draw(&look, &sk, &dir).is_ok() {
            ["bow-gold", "bow-red", "stamp-postmarked", "perforation", "bauble-gold", "bauble-red", "holly-gold", "holly-red", "star-gold", "star-red"]
                .iter()
                .filter_map(|n| Some(((*n).to_owned(), decode(&std::fs::read(dir.join(format!("{n}.png"))).ok()?)?)))
                .collect()
        } else {
            Default::default()
        };
        // (as the skin's colours are read: #AARRGGBB too)
        let stamp = sk
            .get("postcard")
            .and_then(|p| p.get("stamp"))
            .and_then(|v| v.as_str())
            .and_then(baude_theme::Color::from_skin)
            .map_or_else(|| gpui::rgb(0xc8261d).into(), hsla);
        let shelf = look.shelf.as_ref();
        // a present for each page, in turn, its icon on a label on its front (presents.rs)
        let presents = shelf
            .filter(|shelf| !shelf.presents.is_empty())
            .map(|shelf| {
                pages
                    .iter()
                    .enumerate()
                    .filter_map(|(page, icon)| {
                        let k = page % shelf.presents.len();
                        let face = shelf.faces.get(k).and_then(Option::as_ref);
                        let icon = crate::assets::icon(icon);
                        baude_theme::presents::dress(&shelf.presents[k], face, icon, shelf.tag_ink)
                            .map(render_image)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let wood = shelf.and_then(|shelf| decode_edged(shelf.wood.as_deref()?));
        let welcome = look
            .welcome
            .as_ref()
            .and_then(|picture| decode(&picture.bytes));
        Self {
            textures,
            trims,
            stamp,
            presents,
            wood,
            welcome,
            look,
            css: Stylesheet::of_theme_picked(theme, baude_theme::Mode::Light, &options_picked),
            css_dark: Stylesheet::of_theme_picked(theme, baude_theme::Mode::Dark, &options_picked),
            options_picked,
            dark: Default::default(),
            pictures: Default::default(),
            gradients: Default::default(),
            widened: Default::default(),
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

    /// Words that stand on the scene itself (the header's, a folder's name): the skin's shadow under them, so they
    /// read on a pale sky. Cut with an … where there's no room.
    pub fn over_scene(&self, words: gpui::SharedString) -> Div {
        // (a blurred shadow isn't drawn of text: a few copies under it, fainter the farther)
        const COPIES: [(f32, f32, f32); 5] = [(0., 1., 0.6), (-1., 1., 0.3), (1., 1., 0.3), (0., 2., 0.3), (0., 3., 0.15)];
        let shadow = self.look.header_shadow.filter(|_| self.scened()).map(hsla);
        let copies = shadow.into_iter().flat_map(|c| COPIES.map(|(x, y, a)| (x, y, c.opacity(a)))).map(|(x, y, c)| {
            div().absolute().left(px(x)).top(px(y)).w_full().truncate().text_color(c).child(words.clone())
        });
        div().relative().min_w_0().children(copies).child(div().relative().truncate().child(words.clone()))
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
                        .flex_grow(1.)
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

    /// The window as the package's CSS sees it: GTK's `window.background`, `.scene-on` while its scene's drawn.
    fn window_node(&self) -> Node<'static> {
        const SCENE: &[&str] = &["background", "scene-on"];
        const PLAIN: &[&str] = &["background"];
        Node::new("window", if self.scened() { SCENE } else { PLAIN })
    }

    /// What the package's own CSS paints on the widget at the end of `path` (from under the window, as GTK's
    /// widget tree has it), in the window's light or dark; empty where it says nothing.
    pub fn css(&self, path: &[Node<'_>]) -> Style {
        let sheet = if self.dark.get() {
            &self.css_dark
        } else {
            &self.css
        };
        if sheet.is_empty() {
            return Style::default();
        }
        let mut full = Vec::with_capacity(path.len() + 1);
        full.push(self.window_node());
        full.extend_from_slice(path);
        sheet.style(&full)
    }

    /// Which of the package's stylesheets (its light or its dark palette's colours) `css` reads.
    pub fn set_dark(&self, dark: bool) {
        self.dark.set(dark);
    }

    /// The widget at the end of `path` at rest, and what hovering and pressing it change (GTK's :hover, :active).
    pub fn look(&self, path: &[Node<'_>]) -> CssLook {
        let rest = self.css(path);
        let Some((last, up)) = path.split_last() else {
            return CssLook::default();
        };
        let with = |state: &str| {
            let mut states: Vec<&str> = last.states.to_vec();
            states.push(state);
            let mut full = up.to_vec();
            full.push(last.with_states(&states));
            rest.changed_by(&self.css(&full))
        };
        CssLook {
            hover: with("hover"),
            active: with("active"),
            rest,
        }
    }

    /// `inner` (a widget that paints nothing of its own) worn in `look`: a box painted as its rest style, changing
    /// as it's hovered and pressed.
    pub fn wear(
        &self,
        id: &'static str,
        look: &CssLook,
        inner: impl IntoElement,
    ) -> gpui::Stateful<Div> {
        let group = gpui::SharedString::from(format!("css-{id}"));
        let border = look.rest.border_width.unwrap_or(0.);
        let radius = look.rest.radius.unwrap_or_default();
        let mut el = div()
            .id(id)
            .group(group.clone())
            .flex()
            .items_center()
            .justify_center()
            .flex_shrink_0();
        el = self.dress(el, &look.rest);
        // (a state's gradient layers lie hidden over the rest's till it's in that state; the rest's hide under them)
        let rest_layers = look.rest.background_image.as_deref().unwrap_or_default();
        let (hover_layers, active_layers) = (
            look.hover.background_image.as_deref(),
            look.active.background_image.as_deref(),
        );
        // (a state's sizes and places, else the rest's)
        let sizes = |state: &Style| {
            state
                .background_size
                .as_deref()
                .or(look.rest.background_size.as_deref())
                .unwrap_or_default()
                .to_vec()
        };
        let places = |state: &Style| {
            state
                .background_position
                .as_deref()
                .or(look.rest.background_position.as_deref())
                .unwrap_or_default()
                .to_vec()
        };
        if !rest_layers.is_empty() && (hover_layers.is_some() || active_layers.is_some()) {
            // (dress drew the rest's; drawn again here they'd double: instead the rest's are hidden in a state)
            el = el.child(
                self.layers(
                    div().absolute().inset_0(),
                    rest_layers,
                    &sizes(&look.rest),
                    &places(&look.rest),
                    radius,
                    border,
                )
                .id(gpui::SharedString::from(format!("css-{id}-rest")))
                .when(hover_layers.is_some(), |el| {
                    el.group_hover(group.clone(), |s| s.invisible())
                })
                .when(active_layers.is_some(), |el| {
                    el.group_active(group.clone(), |s| s.invisible())
                }),
            );
        }
        if let Some(layers) = hover_layers.filter(|layers| !layers.is_empty()) {
            el = el.child(
                self.layers(
                    div().absolute().inset_0().invisible(),
                    layers,
                    &sizes(&look.hover),
                    &places(&look.hover),
                    radius,
                    border,
                )
                .group_hover(group.clone(), |s| s.visible()),
            );
        }
        if let Some(layers) = active_layers.filter(|layers| !layers.is_empty()) {
            el = el.child(
                self.layers(
                    div().absolute().inset_0().invisible(),
                    layers,
                    &sizes(&look.active),
                    &places(&look.active),
                    radius,
                    border,
                )
                .id(gpui::SharedString::from(format!("css-{id}-active")))
                .group_active(group.clone(), |s| s.visible()),
            );
        }
        let (hover, active) = (look.hover.clone(), look.active.clone());
        el.hover(move |s| refine(s, &hover))
            .active(move |s| refine(s, &active))
            .child(inner)
    }

    /// `el` painted as `style` says: its background colour under its gradient layers (drawn as pictures behind
    /// what's in it, so call this before adding children), inset shadows over them, its border (each side its own
    /// colour), corners, text colour, outer shadows and opacity. (text-shadow: GPUI's text has none.)
    pub fn dress<E: Styled + ParentElement>(&self, mut el: E, style: &Style) -> E {
        let radius = style.radius.unwrap_or_default();
        let border = style.border_width.unwrap_or(0.);
        let ink = style.color.map(hsla).unwrap_or(gpui::black());
        if let Some(width) = style.border_width {
            el = el.border(px(width));
        }
        let sides = style
            .border_color
            .filter(|[top, rest @ ..]| rest.iter().any(|c| c != top));
        if let Some([top, ..]) = style.border_color {
            el = el.border_color(if sides.is_some() {
                gpui::transparent_black()
            } else {
                hsla(top)
            });
        }
        if style.radius.is_some() {
            let [tl, tr, br, bl] = radius;
            el = el
                .rounded_tl(px(tl))
                .rounded_tr(px(tr))
                .rounded_br(px(br))
                .rounded_bl(px(bl));
        }
        if let Some(color) = style.color {
            el = el.text_color(hsla(color));
        }
        if let Some(opacity) = style.opacity {
            el = el.opacity(opacity);
        }
        let shadows = style.shadows.as_deref().unwrap_or_default();
        if style.shadows.is_some() {
            el = el.shadow(
                shadows
                    .iter()
                    .filter(|shadow| !shadow.inset)
                    .map(|shadow| BoxShadow {
                        inset: false,
                        color: shadow.color.map(hsla).unwrap_or(ink),
                        offset: point(px(shadow.x), px(shadow.y)),
                        blur_radius: px(shadow.blur),
                        spread_radius: px(shadow.spread),
                    })
                    .collect(),
            );
        }
        if let Some(color) = style.background_color {
            el = el.bg(hsla(color));
        } else if style.background_image.as_ref().is_some_and(Vec::is_empty) {
            el = el.bg(gpui::transparent_black());
        }
        let layers = style.background_image.as_deref().unwrap_or_default();
        let insets: Vec<_> = shadows.iter().filter(|shadow| shadow.inset).collect();
        if layers.is_empty() && insets.is_empty() && sides.is_none() {
            return el;
        }
        el = el.relative();
        if !layers.is_empty() {
            el = el.child(self.layers(
                div().absolute().inset_0(),
                layers,
                style.background_size.as_deref().unwrap_or_default(),
                style.background_position.as_deref().unwrap_or_default(),
                radius,
                border,
            ));
        }
        if !insets.is_empty() {
            el = el.child(inset_shadows(&insets, radius, border, ink));
        }
        if let Some([top, right, bottom, left]) = sides {
            // (GPUI draws one border colour: each side drawn alone over a transparent border)
            let side = |el: Div| {
                let [tl, tr, br, bl] = radius;
                el.absolute()
                    .top(px(-border))
                    .left(px(-border))
                    .right(px(-border))
                    .bottom(px(-border))
                    .rounded_tl(px(tl))
                    .rounded_tr(px(tr))
                    .rounded_br(px(br))
                    .rounded_bl(px(bl))
            };
            for (el_side, color) in [
                (side(div()).border_t(px(border)), top),
                (side(div()).border_r(px(border)), right),
                (side(div()).border_b(px(border)), bottom),
                (side(div()).border_l(px(border)), left),
            ] {
                el = el.child(el_side.border_color(hsla(color)));
            }
        }
        el
    }

    /// `holder` (an absolute box over the padding) holding `layers`, the top one last: gradients over the whole
    /// box, pictures at their sizes and places (`sizes` and `places` repeated over the layers, as CSS does).
    fn layers(
        &self,
        holder: Div,
        layers: &[Paint],
        sizes: &[(Span, Span)],
        places: &[(Place, Place)],
        radius: [f32; 4],
        border: f32,
    ) -> Div {
        let [tl, tr, br, bl] = radius.map(|r| px((r - border).max(0.)));
        let nth = |list: &[(Span, Span)], i: usize| list.get(i % list.len().max(1)).copied();
        layers
            .iter()
            .enumerate()
            .rev()
            .fold(holder, |holder, (i, paint)| match paint {
                Paint::Picture(picture) => {
                    let Some(image) = self.picture(picture) else {
                        return holder;
                    };
                    let natural = image.size(0).map(|n| gpui::DevicePixels(n.0 - 2)); // (its edge apart: edged)
                    let size = nth(sizes, i).unwrap_or((Span::Auto, Span::Auto));
                    // (a narrow picture stretched across its box (a 3-slice's middle) drawn from a copy made wide by
                    // repeating it: stretched many times over, the sampler blurred its ends into the box's)
                    let stretched = |span: Span, n: i32| matches!(span, Span::Part { .. }) && n <= WIDEN_UNDER;
                    let (wide, tall) = (stretched(size.0, natural.width.0), stretched(size.1, natural.height.0));
                    let image = if wide || tall { self.widened(picture, wide, tall).unwrap_or(image) } else { image };
                    let place = places
                        .get(i % places.len().max(1))
                        .copied()
                        .unwrap_or((Place::Start(0.), Place::Start(0.)));
                    holder.child(placed(
                        image,
                        size,
                        place,
                        (natural.width.0 as f32, natural.height.0 as f32),
                    ))
                }
                // (square: with its edge outside the box, as a picture's is, so that nothing beside it in the texture
                // shows. A rounded box can't be cut to its corners that way: a finer picture, whose outermost pixels
                // are a five-hundredth of the box)
                _ if radius.iter().all(|r| *r <= border) => {
                    let whole = Span::Part { of: 1., less: 0. };
                    holder.child(placed(self.gradient(paint, false), (whole, whole), (Place::Start(0.), Place::Start(0.)), (0., 0.)))
                }
                _ => holder.child(
                    gpui::img(self.gradient(paint, true))
                        .absolute()
                        .inset_0()
                        .size_full()
                        .rounded_tl(tl)
                        .rounded_tr(tr)
                        .rounded_br(br)
                        .rounded_bl(bl)
                        .object_fit(gpui::ObjectFit::Fill),
                ),
            })
    }

    /// A layer's picture, decoded once and kept (None: it isn't one that can be read).
    fn picture(&self, picture: &baude_theme::stylesheet::Picture) -> Option<Arc<RenderImage>> {
        self.pictures
            .borrow_mut()
            .entry((picture.key, picture.bytes.len()))
            .or_insert_with(|| decode_rgba(&picture.bytes).map(|rgba| render_image(edged(&rgba))))
            .clone()
    }

    /// A picture repeated along the axes it's stretched on till it's WIDEN_TO px there (layers), made once and kept.
    fn widened(&self, picture: &baude_theme::stylesheet::Picture, wide: bool, tall: bool) -> Option<Arc<RenderImage>> {
        let key = (picture.key, picture.bytes.len(), wide, tall);
        if let Some(image) = self.widened.borrow().get(&key) {
            return image.clone();
        }
        let made = decode_rgba(&picture.bytes).and_then(|rgba| {
            let (w, h) = rgba.dimensions();
            // (only along an axis it's the same all along (a 3-slice's middle): a narrow gradient or bevel strip, which
            // differs along it, is stretched as CSS says)
            // (near enough the same: rendered art's few levels of noise don't count)
            let near = |a: &image::Rgba<u8>, b: &image::Rgba<u8>| a.0.iter().zip(b.0).all(|(p, q)| p.abs_diff(q) <= 12);
            let wide = wide && (0..h).all(|y| (1..w).all(|x| near(rgba.get_pixel(x, y), rgba.get_pixel(0, y))));
            let tall = tall && (0..w).all(|x| (1..h).all(|y| near(rgba.get_pixel(x, y), rgba.get_pixel(x, 0))));
            if !wide && !tall {
                return None;
            }
            let times = |n: u32, on: bool| if on { WIDEN_TO.div_ceil(n.max(1)).max(1) } else { 1 };
            let (tw, th) = (times(w, wide), times(h, tall));
            let mut out = RgbaImage::new(w * tw, h * th);
            for ty in 0..th {
                for tx in 0..tw {
                    image::imageops::replace(&mut out, &rgba, i64::from(tx * w), i64::from(ty * h));
                }
            }
            Some(render_image(edged(&out)))
        });
        self.widened.borrow_mut().insert(key, made.clone());
        made
    }

    /// A gradient drawn once (and kept) as a small picture, stretched over the box it fills.
    fn gradient(&self, paint: &Paint, rounded: bool) -> Arc<RenderImage> {
        let key = format!("{rounded} {paint:?}");
        if let Some(image) = self.gradients.borrow().get(&key) {
            return image.clone();
        }
        let image = render_image(if rounded { gradient_image(paint, 256) } else { edged(&gradient_image(paint, 64)) });
        self.gradients.borrow_mut().insert(key, image.clone());
        image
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

    /// The sidebar's Inbox row in foil, when the skin dresses it so (not where the row's a blob):
    /// the skin's foil, else GTK's CSS's own colours for one that names foil and gives none.
    pub fn inbox_foil(&self) -> Option<baude_theme::Foil> {
        let row = self.look.surface("inboxRow").or_else(|| self.look.surface("inbox"));
        if row == Some("blob") && self.look.blob.is_some() || self.look.surface("inbox") != Some("foil") {
            return None;
        }
        let c = |hex: u32| baude_theme::Color([(hex >> 16) as u8, (hex >> 8) as u8, hex as u8, 255]);
        Some(self.look.foil.unwrap_or(baude_theme::Foil {
            from: c(0xa3141c),
            to: c(0x5e0b10),
            ink: c(0xf7dc8a),
            rule: c(0xe6bd5a),
            radius: 6.,
        }))
    }

    /// A row in foil, `content` on it: red lit from its top left (radial-gradient(circle at
    /// 20% 0%, from, to 120%): on a row this wide the circle's reach is nearly all across, so drawn as a sweep from left
    /// to right), a gold rule 5 px in, a drop shadow; its words and icon in the foil's ink, in the title's font 1.2
    /// times `size` (bold, without one). Lit while what it opens is shown; brighter under the pointer.
    pub fn foil(&self, foil: &baude_theme::Foil, id: &'static str, size: f32, lit: bool, content: Div) -> gpui::Stateful<Div> {
        let [a, b] = [foil.from.0, foil.to.0].map(|c| c.map(f32::from));
        // (t along from → to at 120%: a fifth of the way across is where the circle starts, the far corner 1/1.2)
        let at = |t: f32| hsla(baude_theme::Color(std::array::from_fn(|i| (a[i] + (b[i] - a[i]) * t).round() as u8)));
        let radius = px(foil.radius);
        let group: gpui::SharedString = format!("{id}-foil").into();
        div()
            .id(id)
            .group(group.clone())
            .relative()
            .flex()
            .items_center()
            .pr(px(10.))
            .min_h(px(34.))
            .my(px(2.))
            .rounded(radius)
            .cursor_pointer()
            .text_color(hsla(foil.ink))
            .map(|el| match self.font("title") {
                Some(family) => el.font_family(family).font_weight(gpui::FontWeight::NORMAL).text_size(px(size * 1.2)),
                None => el.font_weight(gpui::FontWeight::BOLD),
            })
            .shadow(vec![BoxShadow {
                inset: false,
                color: gpui::hsla(0., 0., 0., 0.45),
                offset: point(px(0.), px(3.)),
                blur_radius: px(6.),
                spread_radius: px(0.),
            }])
            // (the foil under what's on it: drawn first)
            .child(div().absolute().inset_0().rounded(radius).bg(linear_gradient(
                90.,
                linear_color_stop(at(0.25 / 1.2), 0.),
                linear_color_stop(at(1. / 1.2), 1.),
            )))
            // (lit, and the pointer's brightness(1.08): a white wash over it)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .when(lit, |el| el.bg(gpui::white().opacity(0.1)))
                    .group_hover(group, |s| s.bg(gpui::white().opacity(0.07))),
            )
            .child(
                div()
                    .absolute()
                    .inset(px(4.25))
                    .rounded(px((foil.radius - 4.).max(1.)))
                    .border(px(1.5))
                    .border_color(hsla(foil.rule)),
            )
            .child(content.relative().flex_1().min_w_0().min_h(px(34.)))
    }

    /// The card an Inbox ask's drawn on in the list under this skin, picked by key (its Bot's chat's id, else its own):
    /// one of the sidebar's papers, or a drop of liquid glass. None: the list's own plain card.
    pub fn ask_look(&self, key: &str) -> Option<AskLook> {
        let (kind, tint) = self.look.ask_card_for(key)?;
        if kind == "blob" {
            let blob = self.look.blob.as_ref()?;
            let [top, bottom] = blob.inbox.map(hsla);
            let inks = crate::worn::Inks {
                paper: gpui::white().blend(top.blend(bottom.opacity(0.5))),
                ink: hsla(blob.inbox_ink),
                dim: hsla(blob.dim),
                button: None,
            };
            return Some(AskLook { kind, tint: tint.and_then(|n| blob.tints.get(n).copied()), inks });
        }
        let paper = self.look.paper_of(&kind)?;
        let (sheet, ink) = (hsla(paper.paper), hsla(paper.ink));
        // (its first button: the season's red with pale words, or gold on dark paper)
        let button = if baude_theme::skin::luminance_of(paper.paper) < 0.2 {
            (self.gold(), sheet)
        } else {
            (gpui::rgb(0xb81a22).into(), gpui::rgb(0xfff8ec).into())
        };
        let inks = crate::worn::Inks { paper: sheet, ink, dim: paper.dim.map_or(ink, hsla), button: Some(button) };
        Some(AskLook { kind, tint: None, inks })
    }

    /// An ask's rows on its card; selected, ringed as the sidebar's chat is.
    pub fn ask_card(&self, look: &AskLook, selected: bool, content: Div) -> Div {
        let card = match (look.kind.as_str(), &self.look.blob) {
            ("blob", Some(blob)) => self.drop_of(blob, blob.inbox, blob.inbox_ink, content.p(px(16.)), look.tint, true),
            // (a postcard: its postmarked stamp, room at its right for it)
            ("postcard", _) => self.bot_card(("postcard", "stamp", "none"), "", content.py(px(5.))),
            (kind, _) => self.card(kind, "", false, content.py(px(5.))),
        };
        if selected { self.ringed(card) } else { card }
    }

    /// Liquid glass: a gradient drop with a gloss over its top half and a rim (tint: the chat's, over it).
    pub fn blob(&self, content: Div, tint: Option<Color>, whole: bool) -> Div {
        match &self.look.blob {
            Some(blob) => self.drop_of(blob, blob.fill, blob.ink, content, tint, whole),
            None => content,
        }
    }

    fn drop_of(&self, blob: &baude_theme::Blob, fill: [Color; 2], ink: Color, content: Div, tint: Option<Color>, whole: bool) -> Div {
        let [top, bottom] = fill;
        let drop = div()
            .relative()
            .bg(linear_gradient(
                180.,
                linear_color_stop(hsla(top), 0.),
                linear_color_stop(hsla(bottom), 1.),
            ))
            .border_1()
            .border_color(hsla(blob.rim).opacity(0.55))
            .text_color(hsla(ink))
            .shadow(vec![BoxShadow {
                inset: false,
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
        // (the gloss and the tint under the words, as a background is; the gloss the drop's whole shape, so its top
        // corners are the drop's own)
        drop.rounded(radius)
            .child(div().absolute().inset_0().rounded(radius).bg(linear_gradient(
                180.,
                linear_color_stop(gloss, 0.),
                linear_color_stop(gloss.opacity(0.), 0.45),
            )))
            .when_some(tint.filter(|tint| tint.0[3] > 0), |el, tint| {
                el.child(div().absolute().inset_0().rounded(radius).bg(hsla(tint)))
            })
            .child(content.relative())
    }

    /// A Bot's card: its paper, its trim (a gold rule just inside its edge; a ribbon down its right
    /// with a bow at its top; a postmarked stamp and a perforation) and its ornament (a bauble, holly, a star) at its top
    /// right, gold on greeting and evergreen paper, red on the rest; its rows kept clear of them.
    pub fn bot_card(&self, look: baude_theme::skin::BotLook, key: &str, content: Div) -> Div {
        let (paper, trim, orn) = look;
        let _ = key;
        let Some(sheet) = self.look.paper_of(paper) else { return content };
        let tone = if matches!(paper, "greeting" | "evergreen") { "gold" } else { "red" };
        let gold = self.gold();
        let pic = |name: String| self.trims.get(&name).cloned();
        let texture = match paper {
            "kraft" | "tag" => "kraft",
            "evergreen" => "evergreen",
            "greeting" => "greeting",
            _ => "postcard",
        };
        // (its paper alone, not its kind's own stamp or frame: a Bot look's trims are in their place, as GTK's bot_css's
        // rules over .card-<kind>'s; room at its right for them, 66 px whatever they are)
        let mut card = div()
            .relative()
            .rounded(px(sheet.radius))
            .bg(hsla(sheet.paper))
            .text_color(hsla(sheet.ink))
            .pl(px(14.))
            .pr(px(66.))
            .py(px(9.))
            .shadow(vec![BoxShadow {
                inset: false,
                color: gpui::black().opacity(0.45),
                offset: point(px(0.), px(3.)),
                blur_radius: px(5.),
                spread_radius: px(-1.),
            }]);
        if let Some(t) = self.textures.get(texture).cloned() {
            card = card.child(tile(t, sheet.radius));
        }
        // (the trims under the rows, as backgrounds are)
        card = match trim {
            "stamp" => card
                .child(
                    div().absolute().top_0().bottom_0().right(px(40.)).w(px(1.)).overflow_hidden().flex().flex_col().children(
                        pic("perforation".into()).map(|p| (0..120).map(move |_| gpui::img(p.clone()).w(px(1.)).h(px(6.)).flex_shrink_0())).into_iter().flatten(),
                    ),
                )
                .children(pic("stamp-postmarked".into()).map(|p| gpui::img(p).absolute().top(px(2.)).right(px(4.)).size(px(34.)))),
            "ribbon" => {
                let band = if tone == "gold" { gold } else { self.stamp };
                card.child(
                    div()
                        .absolute()
                        .top_0()
                        .bottom_0()
                        .right(px(18.))
                        .w(px(10.))
                        .flex()
                        .child(div().w(px(1.)).h_full().bg(gpui::black().opacity(0.25)))
                        .child(div().w(px(8.)).h_full().bg(band))
                        .child(div().w(px(1.)).h_full().bg(gpui::black().opacity(0.25))),
                )
                .children(pic(format!("bow-{tone}")).map(|p| gpui::img(p).absolute().top_0().right(px(4.)).w(px(38.)).h(px(26.))))
            }
            _ => card.child(div().absolute().inset(px(4.)).border_1().border_color(gold)),
        };
        if orn != "none" {
            let (top, right, w, h) = match orn {
                "bauble" => (0., 46., 18., 32.),
                "holly" => (4., 44., 24., 20.),
                _ => (6., 46., 20., 20.),
            };
            card = card.children(pic(format!("{orn}-{tone}")).map(|p| gpui::img(p).absolute().top(px(top)).right(px(right)).w(px(w)).h(px(h))));
        }
        card.child(content.relative())
    }

    /// A chat's row on its card (.card-<kind>): its paper and what's printed on it.
    pub fn card(&self, kind: &str, key: &str, selected: bool, content: Div) -> Div {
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
        if selected { self.ringed(card) } else { card }
    }

    /// A card that's the one picked: a gold ring round it.
    fn ringed(&self, card: Div) -> Div {
        card.child(
            div()
                .absolute()
                .inset_0()
                .rounded(px(4.))
                .border_2()
                .border_color(self.gold()),
        )
        .shadow(vec![BoxShadow {
            inset: false,
            color: gpui::black().opacity(0.5),
            offset: point(px(0.), px(3.)),
            blur_radius: px(6.),
            spread_radius: px(0.),
        }])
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
        // the paper's texture under the words, the decorations over both
        let mut card = div()
            .relative()
            .rounded(px(paper.radius))
            .bg(hsla(paper.paper))
            .text_color(ink)
            .px(px(14.))
            .py(px(9.))
            .shadow(vec![BoxShadow {
                inset: false,
                color: gpui::black().opacity(0.45),
                offset: point(px(0.), px(3.)),
                blur_radius: px(5.),
                spread_radius: px(-1.),
            }]);
        if let Some(texture) = self.textures.get(name).cloned() {
            card = card.child(tile(texture, paper.radius));
        }
        card = card.child(content.relative());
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
        // the board behind the tags, its snow along the top where the presents stand
        let board = div()
            .absolute()
            .left_0()
            .right_0()
            .bottom_0()
            .h(px(30.))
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
            );
        div().relative().child(board).child(content)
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
                inset: false,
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

/// A picture (decode_edged's) repeated over its box (a paper's texture, the shelf's wood).
fn tile(image: Arc<RenderImage>, radius: f32) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, (), window, _| {
            let size_px = image.size(0);
            let (w, h) = (size_px.width.0 as f32 - 2., size_px.height.0 as f32 - 2.);
            if w < 1. || h < 1. {
                return;
            }
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let mut y = 0.;
                while y < f32::from(bounds.size.height) {
                    let mut x = 0.;
                    while x < f32::from(bounds.size.width) {
                        let at = bounds.origin + point(px(x), px(y));
                        // (its own edge round it, cut: no line where two meet)
                        let _ = window.paint_image(
                            Bounds::new(at, size(px(w), px(h))),
                            Bounds::new(at - point(px(1.), px(1.)), size(px(w + 2.), px(h + 2.))),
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

fn decode_rgba(bytes: &[u8]) -> Option<RgbaImage> {
    let image = ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    Some(image.into_rgba8())
}

/// A picture's bytes (a PNG, a JPEG) as GPUI draws it, or None if they aren't one.
pub fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    decode_rgba(bytes).map(render_image)
}

/// decode, with its edge once more round it (edged): for tile.
fn decode_edged(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    decode_rgba(bytes).map(|rgba| render_image(edged(&rgba)))
}

pub use crate::scene::render_image;

/// A picture with each edge pixel once more around it. Drawn larger than it is, a picture's outermost pixels are mixed
/// with whatever lies beside it in the texture (other pictures): thin lines where two pieces of a slab meet. Drawn with
/// this edge outside its box (placed), what's mixed in is its own.
fn edged(rgba: &RgbaImage) -> RgbaImage {
    let (w, h) = rgba.dimensions();
    if w == 0 || h == 0 {
        return rgba.clone();
    }
    RgbaImage::from_fn(w + 2, h + 2, |x, y| *rgba.get_pixel(x.saturating_sub(1).min(w - 1), y.saturating_sub(1).min(h - 1)))
}

/// A picture layer (edged) sized and placed in its box as CSS's background-size and -position say (a part of the box
/// less px: inset from both sides, as `calc(100% - 40px)` at `20px` is). The box placed holds the picture
/// stretched over it (a picture on its own keeps its own size whatever its insets).
fn placed(
    image: Arc<RenderImage>,
    (sx, sy): (Span, Span),
    (px_, py): (Place, Place),
    natural: (f32, f32),
) -> Div {
    fn side(el: Div, span: Span, place: Place, natural: f32, x: bool) -> Div {
        let start = |el: Div, v: gpui::Length| if x { el.left(v) } else { el.top(v) };
        let end = |el: Div, v: gpui::Length| if x { el.right(v) } else { el.bottom(v) };
        let long = |el: Div, v: gpui::Length| if x { el.w(v) } else { el.h(v) };
        let shift = |el: Div, v: f32| if x { el.ml(px(v)) } else { el.mt(px(v)) };
        let len = |v: f32| -> gpui::Length { px(v).into() };
        let part = |v: f32| -> gpui::Length { gpui::relative(v).into() };
        let span = match span {
            Span::Auto => Span::Px(natural),
            span => span,
        };
        match (span, place) {
            (Span::Px(w), Place::Start(a)) => start(long(el, len(w)), len(a)),
            (Span::Px(w), Place::End(a)) => end(long(el, len(w)), len(a)),
            (Span::Px(w), Place::Center) => shift(start(long(el, len(w)), part(0.5)), -w / 2.),
            (Span::Px(w), Place::Part(q)) => shift(start(long(el, len(w)), part(q)), -w * q),
            (Span::Part { of, less }, place) if of >= 0.999 => match place {
                Place::Start(a) => end(start(el, len(a)), len(less - a)),
                Place::End(a) => start(end(el, len(a)), len(less - a)),
                Place::Center | Place::Part(_) => end(start(el, len(less / 2.)), len(less / 2.)),
            },
            (Span::Part { of, .. }, place) => {
                let el = long(el, part(of));
                match place {
                    Place::Start(a) => start(el, len(a)),
                    Place::End(a) => end(el, len(a)),
                    Place::Center => start(el, part((1. - of) / 2.)),
                    Place::Part(q) => start(el, part((1. - of) * q)),
                }
            }
            (Span::Auto, _) => el,
        }
    }
    let el = side(div().absolute(), sx, px_, natural.0, true);
    let drawn = image.size(0);
    let (edge_x, edge_y) = (1. / (drawn.width.0 - 2).max(1) as f32, 1. / (drawn.height.0 - 2).max(1) as f32);
    // (the picture absolute in it, so it gives the box no size of its own; its edge outside it, cut)
    side(el, sy, py, natural.1, false).overflow_hidden().child(
        gpui::img(image)
            .absolute()
            .left(gpui::relative(-edge_x))
            .top(gpui::relative(-edge_y))
            .w(gpui::relative(1. + 2. * edge_x))
            .h(gpui::relative(1. + 2. * edge_y))
            .object_fit(gpui::ObjectFit::Fill),
    )
}

/// A widget's look from its package's CSS: at rest, and what hovering and pressing it change.
#[derive(Clone, Debug, Default)]
pub struct CssLook {
    pub rest: Style,
    pub hover: Style,
    pub active: Style,
}

/// A state's changes as a refinement over the rest: colours, border colour, text colour, opacity (its gradient
/// layers are drawn by `wear`).
pub fn refine(mut s: gpui::StyleRefinement, change: &Style) -> gpui::StyleRefinement {
    if let Some(color) = change.background_color {
        s = s.bg(hsla(color));
    }
    if let Some([top, ..]) = change.border_color {
        s = s.border_color(hsla(top));
    }
    if let Some(color) = change.color {
        s = s.text_color(hsla(color));
    }
    if let Some(opacity) = change.opacity {
        s = s.opacity(opacity);
    }
    s
}

/// Inset shadows, as GPUI has none: the box's outside cast inwards. A strip outside each side (clipped to the
/// box, and kept off its rounded corners) casts the shadow's outer shadow, offset, blurred and spread as given,
/// over the padding.
fn inset_shadows(
    shadows: &[&baude_theme::stylesheet::Shadow],
    radius: [f32; 4],
    border: f32,
    ink: Hsla,
) -> Div {
    let mut holder = div()
        .absolute()
        .top(px(border))
        .left(px(border))
        .right(px(border))
        .bottom(px(border))
        .overflow_hidden();
    let [tl, tr, br, bl] = radius.map(|r| (r - border).max(0.));
    for shadow in shadows {
        let reach = shadow.blur * 2. + shadow.spread.abs() + shadow.x.abs() + shadow.y.abs() + 2.;
        let cast = vec![BoxShadow {
            inset: false,
            color: shadow.color.map(hsla).unwrap_or(ink),
            offset: point(px(shadow.x), px(shadow.y)),
            blur_radius: px(shadow.blur),
            spread_radius: px(shadow.spread),
        }];
        let strip = || div().absolute().shadow(cast.clone());
        holder = holder
            .child(
                strip()
                    .top(px(-reach))
                    .h(px(reach))
                    .left(px(tl))
                    .right(px(tr)),
            )
            .child(
                strip()
                    .bottom(px(-reach))
                    .h(px(reach))
                    .left(px(bl))
                    .right(px(br)),
            )
            .child(
                strip()
                    .left(px(-reach))
                    .w(px(reach))
                    .top(px(tl))
                    .bottom(px(bl)),
            )
            .child(
                strip()
                    .right(px(-reach))
                    .w(px(reach))
                    .top(px(tr))
                    .bottom(px(br)),
            );
    }
    holder
}

/// A CSS gradient over a `side`-square picture: linear along its angle (the line through the box's corners, as
/// CSS's), radial about its centre out to its extent.
fn gradient_image(paint: &Paint, side: u32) -> RgbaImage {
    use resvg::tiny_skia::{
        self, GradientStop, LinearGradient, Pixmap, Point, RadialGradient, Rect, SpreadMode,
        Transform,
    };
    let mut pixmap = Pixmap::new(side, side).expect("a picture's size");
    let s = side as f32;
    let stops = |stops: &[(f32, Color)]| -> Vec<GradientStop> {
        stops
            .iter()
            .map(|(at, Color([r, g, b, a]))| {
                GradientStop::new(*at, tiny_skia::Color::from_rgba8(*r, *g, *b, *a))
            })
            .collect()
    };
    let shader = match paint {
        Paint::Picture(_) => None,
        Paint::Linear { angle, stops: s_ } => {
            let (sin, cos) = angle.to_radians().sin_cos();
            let half = (s * sin.abs() + s * cos.abs()) / 2.;
            let (cx, cy) = (s / 2., s / 2.);
            LinearGradient::new(
                Point::from_xy(cx - sin * half, cy + cos * half),
                Point::from_xy(cx + sin * half, cy - cos * half),
                stops(s_),
                SpreadMode::Pad,
                Transform::identity(),
            )
        }
        Paint::Radial {
            center,
            extent,
            stops: s_,
        } => {
            let (cx, cy) = (center.0 * s, center.1 * s);
            let corners = [(0., 0.), (s, 0.), (0., s), (s, s)]
                .map(|(x, y): (f32, f32)| ((x - cx) * (x - cx) + (y - cy) * (y - cy)).sqrt());
            let sides = [cx, s - cx, cy, s - cy];
            let reach = match extent {
                Extent::ClosestSide => sides.into_iter().fold(f32::MAX, f32::min),
                Extent::FarthestSide => sides.into_iter().fold(0., f32::max),
                Extent::ClosestCorner => corners.into_iter().fold(f32::MAX, f32::min),
                Extent::FarthestCorner => corners.into_iter().fold(0., f32::max),
                Extent::Px(px) => *px,
            }
            .max(1.);
            RadialGradient::new(
                Point::from_xy(cx, cy),
                Point::from_xy(cx, cy),
                reach,
                stops(s_),
                SpreadMode::Pad,
                Transform::identity(),
            )
        }
    };
    if let Some(shader) = shader {
        let paint = tiny_skia::Paint {
            shader,
            ..Default::default()
        };
        pixmap.fill_rect(
            Rect::from_xywh(0., 0., s, s).expect("a rect"),
            &paint,
            Transform::identity(),
            None,
        );
    }
    let mut out = RgbaImage::new(side, side);
    for (pixel, color) in out.pixels_mut().zip(pixmap.pixels()) {
        let c = color.demultiply();
        pixel.0 = [c.red(), c.green(), c.blue(), c.alpha()];
    }
    out
}

/// The theme's options' choices picked (settings.json's theme_options for it: {option id: choice id}); none picked,
/// empty (each option's default drawn).
pub fn options_picked(theme: &baude_theme::Theme) -> std::collections::BTreeMap<String, String> {
    if theme.options().is_empty() {
        return Default::default();
    }
    client_core::state::Settings::load_default()
        .ok()
        .and_then(|settings| settings.theme_options)
        .and_then(|mut all| all.remove(&theme.name))
        .unwrap_or_default()
}
