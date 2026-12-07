//! A theme's 3D scene behind the window (baude-scene, as themescene.py's Backdrop): drawn on a thread of its own,
//! where its GL context lives, frame after frame on a real clock, with what the window shows sent to it (its size,
//! the shot, the stage the shot's framed in, the glass panes over it, the chats for its presents). Each frame comes
//! back as a picture for the window's backdrop; the pointer over it picks presents (hovered: one hops; clicked: its
//! chat's opened), as themescene's.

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

/// What goes to the scene's thread.
enum Ask {
    View(View),
    /// The pointer at (x, y), over the scene where nothing of the window's own is; None: it's left.
    Hover(Option<(f32, f32)>),
    /// The button pressed there, the pointer moved with it down, and let go (cancelled: it went off the scene).
    Press(f32, f32),
    Drag(f32, f32),
    Release {
        cancel: bool,
    },
}

/// What comes back from it.
pub enum Event {
    Frame(Arc<RenderImage>),
    /// The present under the pointer now (it hopped as the pointer came to it), or none.
    Hovered(Option<String>),
    /// A present was clicked (it jumped): its chat's to be opened.
    Open(String),
}

/// The scene's thread: what the window shows and the pointer over the scene go in; frames and the presents the
/// pointer's on come out of the receiver `start` gives.
pub struct Backdrop {
    asks: Sender<Ask>,
    last: Option<View>,
}

impl Backdrop {
    /// The scene of the package at path drawn on a thread of its own; None if it has none (or none can be drawn: said
    /// once, on stderr). Frames arrive on the receiver returned.
    pub fn start(path: PathBuf) -> (Self, async_mpsc::UnboundedReceiver<Event>) {
        let (asks, asked) = mpsc::channel();
        let (events, receiver) = async_mpsc::unbounded();
        std::thread::Builder::new()
            .name("scene".into())
            .spawn(move || run(path, asked, events))
            .expect("start the scene's thread");
        (Self { asks, last: None }, receiver)
    }

    /// What the window shows now: sent on only when it changed.
    pub fn show(&mut self, view: View) {
        if self.last.as_ref() != Some(&view) {
            self.last = Some(view.clone());
            let _ = self.asks.send(Ask::View(view));
        }
    }

    /// The pointer over the scene where nothing of the window's own is (None: it's gone from there).
    pub fn hover(&self, at: Option<(f32, f32)>) {
        let _ = self.asks.send(Ask::Hover(at));
    }

    /// The button pressed on the scene where nothing of the window's own is: a present there held on its string.
    pub fn press(&self, x: f32, y: f32) {
        let _ = self.asks.send(Ask::Press(x, y));
    }

    /// The pointer moved with the button down (from a press on the scene).
    pub fn drag(&self, x: f32, y: f32) {
        let _ = self.asks.send(Ask::Drag(x, y));
    }

    /// The button let go: a press that didn't move taps the present it was on, which opens its chat.
    pub fn release(&self, cancel: bool) {
        let _ = self.asks.send(Ask::Release { cancel });
    }
}

/// Frames at most this often (the scene's lights and snow move; nothing needs more).
const FRAME: Duration = Duration::from_millis(33);

fn run(path: PathBuf, asked: Receiver<Ask>, events: async_mpsc::UnboundedSender<Event>) {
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
    let mut view = loop {
        match asked.recv() {
            Ok(Ask::View(view)) => break view,
            Ok(_) => {}
            Err(_) => return,
        }
    };
    let mut items = None;
    let mut hovered: Option<String> = None;
    // (still where the GL's the CPU's or animations are off, or once five frames in a row took over SLOW: themescene)
    let calm = !animations();
    scene.set_still(scene.software() || calm);
    let mut took: Vec<Duration> = Vec::new();
    loop {
        // (what's asked, against the frame last drawn; a still scene drawn, and settled, waits for a change)
        let mut changed = false;
        loop {
            let waiting = !changed && scene.still() && scene.drawn() >= 3 && !scene.held();
            let ask = if waiting {
                match asked.recv() {
                    Ok(ask) => ask,
                    Err(_) => return,
                }
            } else {
                match asked.try_recv() {
                    Ok(ask) => ask,
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => return,
                }
            };
            match ask {
                Ask::View(next) => {
                    view = next;
                    changed = true;
                }
                Ask::Hover(at) => {
                    let key = at.and_then(|(x, y)| scene.present_at(x, y));
                    if key != hovered {
                        if let Some(key) = &key {
                            changed |= scene.hop(key);
                        }
                        hovered = key.clone();
                        if events.unbounded_send(Event::Hovered(key)).is_err() {
                            return;
                        }
                    }
                }
                Ask::Press(x, y) => changed |= scene.press(x, y),
                Ask::Drag(x, y) => {
                    scene.drag(x, y);
                    changed |= scene.held();
                }
                Ask::Release { cancel } => {
                    if let Some(key) = scene.release(cancel) {
                        changed = true;
                        if events.unbounded_send(Event::Open(key)).is_err() {
                            return;
                        }
                    }
                }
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
                if events
                    .unbounded_send(Event::Frame(super::skin::render_image(frame)))
                    .is_err()
                {
                    return;
                }
            }
            Err(error) => return eprintln!("baude: the theme's scene couldn't be drawn: {error}"),
        }
        let spent = begun.elapsed();
        if !scene.still() {
            took.push(spent);
            if took.len() > 5 {
                took.remove(0);
            }
            if took.len() == 5 && took.iter().all(|t| *t > SLOW) {
                let mean = took.iter().sum::<Duration>().as_millis() / 5;
                eprintln!(
                    "baude: the theme's scene draws a still frame here (frames of {mean} ms)"
                );
                scene.set_still(true);
            }
        }
        if let Some(rest) = FRAME.checked_sub(spent) {
            std::thread::sleep(rest);
        }
    }
}

/// A frame taking longer than this, five in a row: still frames instead (themescene's SLOW_S).
const SLOW: Duration = Duration::from_millis(60);

/// Whether the desktop animates (GNOME's enable-animations, as GTK's gtk-enable-animations): yes where it can't say.
fn animations() -> bool {
    !cfg!(target_os = "linux")
        || std::process::Command::new("gsettings")
            .args(["get", "org.gnome.desktop.interface", "enable-animations"])
            .stderr(std::process::Stdio::null())
            .output()
            .ok()
            .filter(|out| out.status.success())
            .is_none_or(|out| String::from_utf8_lossy(&out.stdout).trim() != "false")
}
