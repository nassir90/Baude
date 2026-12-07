//! A theme's 3D scene behind a window (baude-scene, as themescene.py's Backdrop): Baude's, Multiplex's, Emission's: drawn on a thread of its own,
//! where its GL context lives, frame after frame on a real clock, with what the window shows sent to it (its size,
//! the shot, the stage the shot's framed in, the glass panes over it, the chats for its presents). Each frame comes
//! back as a picture for the window's backdrop.

use std::{
    path::PathBuf,
    sync::{
        Arc,
        mpsc::{self, Receiver, Sender, TryRecvError},
    },
    time::{Duration, Instant},
};

use baude_scene::{Item, Pane, Rect, SceneRenderer, Shot};
use futures::channel::mpsc as async_mpsc;
use gpui::RenderImage;

/// What the window shows, as the scene needs it.
#[derive(Clone, PartialEq)]
pub struct View {
    pub size: (u32, u32),
    pub shot: Shot,
    pub stage: Option<Rect>,
    pub frost: Vec<Pane>,
    pub items: Vec<Item>,
}

/// The scene's thread: what the window shows goes in; frames come out of `frames`.
pub struct Backdrop {
    view: Sender<View>,
    last: Option<View>,
}

impl Backdrop {
    /// The scene of the package at path drawn on a thread of its own; None if it has none (or none can be drawn: said
    /// once, on stderr). Frames arrive on the receiver returned.
    pub fn start(path: PathBuf) -> (Self, async_mpsc::UnboundedReceiver<Arc<RenderImage>>) {
        let (view, views) = mpsc::channel();
        let (frames, receiver) = async_mpsc::unbounded();
        std::thread::Builder::new()
            .name("scene".into())
            .spawn(move || run(path, views, frames))
            .expect("start the scene's thread");
        (Self { view, last: None }, receiver)
    }

    /// What the window shows now: sent on only when it changed.
    pub fn show(&mut self, view: View) {
        if self.last.as_ref() != Some(&view) {
            self.last = Some(view.clone());
            let _ = self.view.send(view);
        }
    }
}

/// Frames at most this often (the scene's lights and snow move; nothing needs more).
const FRAME: Duration = Duration::from_millis(33);

fn run(
    path: PathBuf,
    views: Receiver<View>,
    frames: async_mpsc::UnboundedSender<Arc<RenderImage>>,
) {
    let loaded = if path.is_dir() {
        baude_theme::Theme::load_directory(&path, client_core::wire::constants::VERSION as i64)
    } else {
        baude_theme::Theme::load(&path, client_core::wire::constants::VERSION as i64)
    };
    let theme = match loaded {
        Ok(theme) => theme,
        Err(error) => return eprintln!("baude: the theme's scene: {error}"),
    };
    let mut scene = match SceneRenderer::new(&theme) {
        Ok(Some(scene)) => scene,
        Ok(None) => return,
        Err(error) => return eprintln!("baude: the theme's scene couldn't be drawn: {error}"),
    };
    drop(theme);
    let started = Instant::now();
    let Ok(mut view) = views.recv() else { return };
    let mut items = None;
    loop {
        loop {
            match views.try_recv() {
                Ok(next) => view = next,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        if items.as_ref() != Some(&view.items) {
            if let Err(error) = scene.set_items(&view.items) {
                eprintln!("baude: the scene's presents: {error}");
            }
            items = Some(view.items.clone());
        }
        scene.set_stage(view.stage);
        scene.set_frost(view.frost.clone());
        let begun = Instant::now();
        let (w, h) = view.size;
        match scene.render(w, h, started.elapsed().as_secs_f64(), view.shot) {
            Ok(frame) => {
                if frames
                    .unbounded_send(render_image(frame))
                    .is_err()
                {
                    return;
                }
            }
            Err(error) => return eprintln!("baude: the theme's scene couldn't be drawn: {error}"),
        }
        if let Some(rest) = FRAME.checked_sub(begun.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}

/// A frame (RGBA) as GPUI's image (BGRA).
pub fn render_image(mut rgba: image::RgbaImage) -> Arc<RenderImage> {
    for pixel in rgba.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    Arc::new(RenderImage::new([image::Frame::new(rgba)]))
}

/// How a window of one inside is dressed over its theme's scene (themeskin.scene_css's, for GPUI): the title in the
/// skin's title font, the bar's words in the header's ink; the package's fonts given to GPUI first.
#[derive(Clone, Default)]
pub struct Dress {
    /// The scene's to be drawn behind the window (the package at this path has one, its skin isn't plain).
    pub scene: Option<PathBuf>,
    pub title_font: Option<gpui::SharedString>,
    pub header_ink: Option<gpui::Hsla>,
    /// The skin's glass, where there's a scene: the panes it frosts and how much of the view colour they keep.
    pub glass: Option<baude_theme::Glass>,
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
        glass: scene.as_ref().and(theme.look().glass),
        scene,
    }
}

/// A theme colour as GPUI's.
pub fn hsla(color: baude_theme::Color) -> gpui::Hsla {
    let [r, g, b, a] = color.0;
    gpui::Hsla::from(gpui::Rgba { r: f32::from(r) / 255., g: f32::from(g) / 255., b: f32::from(b) / 255., a: f32::from(a) / 255. })
}
