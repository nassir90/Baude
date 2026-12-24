//! A theme's 3D scene behind the window: baude-scene's Backdrop (its own thread, as themescene.py's), its frames
//! turned into pictures for the window's backdrop and sent to the window's task.

use std::{path::PathBuf, sync::Arc};

pub use baude_scene::backdrop::{Backdrop, View};
use futures::channel::mpsc as async_mpsc;
use gpui::RenderImage;

/// What comes back from the scene.
pub enum Event {
    Frame(Arc<RenderImage>),
    /// The present under the pointer now (it hopped as the pointer came to it), or none.
    Hovered(Option<String>),
    /// A present was clicked (it jumped): its chat's to be opened.
    Open(String),
}

/// The scene of the package at path drawn on a thread of its own; frames arrive on the receiver returned.
pub fn start(path: PathBuf) -> (Backdrop, async_mpsc::UnboundedReceiver<Event>) {
    let (events, receiver) = async_mpsc::unbounded();
    let backdrop = Backdrop::start(
        move || frontend_gpui::theme::load(Some(&path)).map_err(|e| e.to_string()),
        move |event| {
            let event = match event {
                baude_scene::backdrop::Event::Frame(frame) => {
                    Event::Frame(super::skin::render_image(frame))
                }
                baude_scene::backdrop::Event::Hovered(key) => Event::Hovered(key),
                baude_scene::backdrop::Event::Open(key) => Event::Open(key),
            };
            events.unbounded_send(event).is_ok()
        },
    );
    (backdrop, receiver)
}
