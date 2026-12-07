//! A theme's 3D scene behind the window (baude-scene, as themescene.py's Backdrop): drawn on a thread of its own,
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
    let theme = match super::load_theme(Some(&path)) {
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
                    .unbounded_send(super::skin::render_image(frame))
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
