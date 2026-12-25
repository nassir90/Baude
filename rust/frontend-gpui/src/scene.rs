//! A theme's 3D scene behind a window of Record, Multiplex or Emission: baude-scene's Backdrop (its own thread), each
//! frame a picture for the window's backdrop. Nothing in it is clicked there: only its frames come back.

use std::{path::PathBuf, sync::Arc};

pub use baude_scene::backdrop::{Backdrop, View};
use baude_scene::backdrop::Event;
use futures::channel::mpsc as async_mpsc;
use gpui::RenderImage;

/// The scene of the package at path drawn on a thread of its own; None drawn if it has none. Frames arrive on the
/// receiver returned.
pub fn start(path: PathBuf) -> (Backdrop, async_mpsc::UnboundedReceiver<Arc<RenderImage>>) {
    let (frames, receiver) = async_mpsc::unbounded();
    let backdrop = Backdrop::start(
        move || crate::theme::load(Some(&path)).map_err(|e| e.to_string()),
        move |event| match event {
            Event::Frame(frame) => frames.unbounded_send(render_image(frame)).is_ok(),
            _ => true,
        },
    );
    (backdrop, receiver)
}

/// A frame drawn behind all a window shows.
pub fn behind(frame: Arc<RenderImage>) -> gpui::Img {
    use gpui::{Styled as _, StyledImage as _};
    gpui::img(gpui::ImageSource::Render(frame)).absolute().inset_0().size_full().object_fit(gpui::ObjectFit::Fill)
}

/// A frame (RGBA) as GPUI's image (BGRA).
pub fn render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

/// How a window of one inside is dressed over its theme's scene (for GPUI): the title in the
/// skin's title font, the bar's words in the header's ink; the package's fonts given to GPUI first.
#[derive(Clone, Default)]
pub struct Dress {
    /// The scene's to be drawn behind the window (the package at this path has one, its skin isn't plain).
    pub scene: Option<PathBuf>,
    pub title_font: Option<gpui::SharedString>,
    pub header_ink: Option<gpui::Hsla>,
    /// What the header's words cast on the scene.
    pub header_shadow: Option<gpui::Hsla>,
    /// The skin's glass, where there's a scene: the panes it frosts and how much of the view colour they keep.
    pub glass: Option<baude_theme::Glass>,
    /// The skin's own pictures for the address bar and the tabs, with a scene or without.
    pub address: Option<crate::art::Bar>,
    pub tabs: Option<crate::art::Tabs>,
}

impl Dress {
    /// The header's words, the skin's shadow under them.
    pub fn over_scene(&self, words: impl Into<gpui::SharedString>) -> gpui::Div {
        shadowed(words.into(), self.header_shadow)
    }
}

/// Words with a shadow under them, so they read on a pale sky (none: as they are). Cut with an … where there's no room.
pub fn shadowed(words: gpui::SharedString, shadow: Option<gpui::Hsla>) -> gpui::Div {
    use gpui::{ParentElement as _, Styled as _, div, px};
    let copies = copies(shadow).map(|(x, y, c)| {
        div().absolute().left(px(x)).top(px(y)).w_full().truncate().text_color(c).child(words.clone())
    });
    div().relative().min_w_0().children(copies).child(div().relative().truncate().child(words.clone()))
}

/// An icon in this ink with a shadow under it, as shadowed's words have.
pub fn shadowed_icon(path: &'static str, ink: gpui::Hsla, shadow: Option<gpui::Hsla>) -> gpui::Div {
    use gpui::{ParentElement as _, Styled as _, div, px};
    let copies = copies(shadow).map(|(x, y, c)| crate::ui::icon(path).absolute().left(px(x)).top(px(y)).text_color(c));
    div().relative().flex_shrink_0().children(copies).child(crate::ui::icon(path).relative().text_color(ink))
}

/// A shadow's copies, each its place and its colour: gpui blurs a box's shadow, not words' or an icon's, so a few
/// under them, fainter the farther.
fn copies(shadow: Option<gpui::Hsla>) -> impl Iterator<Item = (f32, f32, gpui::Hsla)> {
    const COPIES: [(f32, f32, f32); 5] = [(0., 1., 0.6), (-1., 1., 0.3), (1., 1., 0.3), (0., 2., 0.3), (0., 3., 0.15)];
    shadow.into_iter().flat_map(|c| COPIES.map(|(x, y, a)| (x, y, c.opacity(a))))
}

pub fn dress(theme: &baude_theme::Theme, path: Option<&std::path::Path>, cx: &mut gpui::App) -> Dress {
    let Some(artwork) = theme.artwork() else { return Dress::default() };
    let fonts: Vec<std::borrow::Cow<'static, [u8]>> =
        artwork.fonts.values().map(|f| std::borrow::Cow::Owned(f.bytes.to_vec())).collect();
    if !fonts.is_empty()
        && let Err(error) = cx.text_system().add_fonts(fonts)
    {
        eprintln!("baude: the theme's fonts: {error}");
    }
    let ink = artwork
        .skin
        .as_ref()
        .and_then(|s| s.properties.get("header"))
        .and_then(|h| h.get("ink"))
        .and_then(|i| i.as_str())
        .and_then(baude_theme::Color::from_skin)
        .map(|c| {
            let [r, g, b, a] = c.0;
            gpui::Hsla::from(gpui::Rgba { r: f32::from(r) / 255., g: f32::from(g) / 255., b: f32::from(b) / 255., a: f32::from(a) / 255. })
        });
    let scene = artwork.scene_for_window().and(path).map(std::path::Path::to_path_buf);
    Dress {
        title_font: scene.as_ref().and(artwork.font("title")).and_then(|f| f.families.first().cloned()).map(Into::into),
        header_ink: scene.as_ref().and(ink),
        header_shadow: scene.as_ref().and(theme.look().header_shadow).map(crate::skin::hsla),
        glass: scene.as_ref().and(theme.look().glass),
        address: crate::art::address(theme),
        tabs: crate::art::tabs(theme),
        scene,
    }
}
