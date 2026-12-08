//! A theme's 3D scene behind a window of one inside (Multiplex's, Emission's), as themescene.window puts it: the
//! window's frame in an overlay with the scene under it, the frame and its bar see-through over it (skin.rs's
//! scene_css, on `window.scene-on`), the inside (a terminal, a page) opaque over it. The scene is drawn by
//! baude-scene on a thread of its own, where its GL context lives; each frame comes back as a texture. A window whose
//! panes are on glass (Record's: themescene.hook's "glass") gives them instead: the scene's frosted under each, and its
//! insides (.baude-inside) keep only as much of their colour as the skin's glass says.

use std::{
    cell::RefCell,
    path::{Path, PathBuf},
    rc::{Rc, Weak},
    sync::mpsc::{self, Receiver, Sender, TryRecvError},
    time::{Duration, Instant},
};

use baude_scene::{Pane, Rect, SceneRenderer, Shot};
use client_core::wire::constants::VERSION;
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

/// Frames at most this often (the snow and the lights move; nothing needs more).
const FRAME: Duration = Duration::from_millis(33);

#[derive(Clone, PartialEq)]
struct View {
    size: (u32, u32),
    stage: Option<Rect>,
    shot: Shot,
    frost: Vec<Pane>,
}

/// The shot to frame and the panes on glass, as they are now.
type Glass = Box<dyn Fn() -> (Shot, Vec<gtk::Widget>)>;

struct Hooked {
    win: glib::WeakRef<gtk::Window>,
    host: glib::WeakRef<gtk::Overlay>,
    inside: glib::WeakRef<gtk::Widget>,
    glass: Option<Glass>,
    backdrop: Option<Backdrop>,
}

struct Backdrop {
    picture: gtk::Picture,
    views: Sender<View>,
    tick: Option<glib::SourceId>,
}

thread_local! {
    static HOOKED: RefCell<Vec<Rc<RefCell<Hooked>>>> = const { RefCell::new(Vec::new()) };
    static SHOWN: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

/// A window of one inside under its bar: frame (its .baude-frame, the bar on it, inside set into it) put in the
/// overlay a theme's scene goes under, which is returned for the window's content.
pub fn window(
    win: &impl IsA<gtk::Window>,
    frame: &impl IsA<gtk::Widget>,
    inside: &impl IsA<gtk::Widget>,
) -> gtk::Overlay {
    inside.add_css_class("over-scene");
    hook(win, frame, inside.upcast_ref(), None)
}

/// A window with panes on glass: as window, stage where the shot's framed, glass() the shot now and the panes the
/// scene's frosted under (they're left see-through, their insides tinted: skin.rs's scene_css).
pub fn window_on_glass(
    win: &impl IsA<gtk::Window>,
    frame: &impl IsA<gtk::Widget>,
    stage: &impl IsA<gtk::Widget>,
    glass: impl Fn() -> (Shot, Vec<gtk::Widget>) + 'static,
) -> gtk::Overlay {
    hook(win, frame, stage.upcast_ref(), Some(Box::new(glass)))
}

fn hook(
    win: &impl IsA<gtk::Window>,
    frame: &impl IsA<gtk::Widget>,
    inside: &gtk::Widget,
    glass: Option<Glass>,
) -> gtk::Overlay {
    let host = gtk::Overlay::new();
    host.set_child(Some(frame));
    let hooked = Rc::new(RefCell::new(Hooked {
        win: win.upcast_ref::<gtk::Window>().downgrade(),
        host: host.downgrade(),
        inside: inside.downgrade(),
        glass,
        backdrop: None,
    }));
    if let Some(path) = SHOWN.with(|s| s.borrow().clone()) {
        attach(&hooked, &path);
    }
    let weak = Rc::downgrade(&hooked);
    win.upcast_ref::<gtk::Window>()
        .connect_destroy(move |_| forget(&weak));
    HOOKED.with(|h| h.borrow_mut().push(hooked));
    host
}

fn forget(weak: &Weak<RefCell<Hooked>>) {
    if let Some(hooked) = weak.upgrade() {
        detach(&hooked);
        HOOKED.with(|h| h.borrow_mut().retain(|o| !Rc::ptr_eq(o, &hooked)));
    }
}

/// The theme package at path drawn behind every hooked window, if it has a scene (None: none behind any).
pub fn apply(path: Option<&Path>) {
    let path = path.filter(|p| has_scene(p)).map(Path::to_path_buf);
    SHOWN.with(|s| *s.borrow_mut() = path.clone());
    HOOKED.with(|h| {
        for hooked in h.borrow().iter() {
            detach(hooked);
            if let Some(path) = &path {
                attach(hooked, path);
            }
        }
    });
}

fn load(path: &Path) -> Option<baude_theme::Theme> {
    let theme = if path.is_dir() {
        baude_theme::Theme::load_directory(path, VERSION)
    } else {
        baude_theme::Theme::load(path, VERSION)
    };
    theme.ok()
}

fn has_scene(path: &Path) -> bool {
    load(path).is_some_and(|t| t.artwork().is_some_and(|a| a.scene_for_window().is_some()))
}

fn attach(hooked: &Rc<RefCell<Hooked>>, path: &Path) {
    let (Some(win), Some(host)) = (
        hooked.borrow().win.upgrade(),
        hooked.borrow().host.upgrade(),
    ) else {
        return;
    };
    let picture = gtk::Picture::new();
    picture.set_content_fit(gtk::ContentFit::Fill);
    picture.set_can_target(false);
    picture.set_can_focus(false);
    host.add_overlay(&picture);
    picture.insert_before(&host, host.child().as_ref());
    host.set_measure_overlay(&picture, false);
    win.add_css_class("scene-on");
    let (views, wanted) = mpsc::channel();
    let (frames_tx, frames) = mpsc::channel::<Result<image::RgbaImage, String>>();
    let path = path.to_path_buf();
    std::thread::Builder::new()
        .name("scene".into())
        .spawn(move || run(&path, wanted, frames_tx))
        .ok();
    let weak = Rc::downgrade(hooked);
    let tick = glib::timeout_add_local(FRAME, move || {
        let Some(hooked) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        follow(&hooked);
        let mut last = None;
        loop {
            match frames.try_recv() {
                Ok(Ok(frame)) => last = Some(frame),
                Ok(Err(why)) => {
                    eprintln!("baude: the theme's scene couldn't be drawn: {why}");
                    if let Some(b) = hooked.borrow_mut().backdrop.as_mut() {
                        b.tick = None;
                    }
                    detach(&hooked);
                    return glib::ControlFlow::Break;
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return glib::ControlFlow::Break,
            }
        }
        if let (Some(frame), Some(b)) = (last, hooked.borrow().backdrop.as_ref()) {
            let (w, h) = frame.dimensions();
            let bytes = glib::Bytes::from_owned(frame.into_raw());
            let texture = gdk::MemoryTexture::new(
                w as i32,
                h as i32,
                gdk::MemoryFormat::R8g8b8a8,
                &bytes,
                w as usize * 4,
            );
            b.picture.set_paintable(Some(&texture));
        }
        glib::ControlFlow::Continue
    });
    hooked.borrow_mut().backdrop = Some(Backdrop {
        picture,
        views,
        tick: Some(tick),
    });
    follow(hooked);
}

/// The size and the stage (the inside's area, where the shot's framed) sent to the scene's thread.
fn follow(hooked: &Rc<RefCell<Hooked>>) {
    let h = hooked.borrow();
    let (Some(b), Some(host)) = (h.backdrop.as_ref(), h.host.upgrade()) else {
        return;
    };
    let (w, ht) = (host.width().max(1) as u32, host.height().max(1) as u32);
    let rect = |r: gtk::graphene::Rect| Rect {
        x: r.x(),
        y: r.y(),
        width: r.width(),
        height: r.height(),
    };
    let stage = h
        .inside
        .upgrade()
        .filter(WidgetExt::is_mapped)
        .and_then(|inside| inside.compute_bounds(&host))
        .map(rect);
    let (shot, panes) = h
        .glass
        .as_ref()
        .map_or((Shot::Chat, Vec::new()), |glass| glass());
    let frost = panes
        .iter()
        .filter(|p| p.is_mapped())
        .filter_map(|p| p.compute_bounds(&host))
        .map(|r| Pane {
            rect: rect(r),
            radius: 0.,
        })
        .collect();
    let _ = b.views.send(View {
        size: (w, ht),
        stage,
        shot,
        frost,
    });
}

fn detach(hooked: &Rc<RefCell<Hooked>>) {
    let mut h = hooked.borrow_mut();
    let Some(mut b) = h.backdrop.take() else {
        return;
    };
    if let Some(tick) = b.tick.take() {
        tick.remove();
    }
    if let Some(win) = h.win.upgrade() {
        win.remove_css_class("scene-on");
    }
    if let Some(host) = h.host.upgrade() {
        host.remove_overlay(&b.picture);
    }
}

fn run(path: &Path, views: Receiver<View>, frames: Sender<Result<image::RgbaImage, String>>) {
    let Some(theme) = load(path) else { return };
    let mut scene = match SceneRenderer::new(&theme) {
        Ok(Some(scene)) => scene,
        Ok(None) => return,
        Err(error) => {
            let _ = frames.send(Err(error.to_string()));
            return;
        }
    };
    drop(theme);
    let started = Instant::now();
    let Ok(mut view) = views.recv() else { return };
    loop {
        loop {
            match views.try_recv() {
                Ok(next) => view = next,
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }
        scene.set_stage(view.stage);
        scene.set_frost(view.frost.clone());
        let begun = Instant::now();
        match scene.render(
            view.size.0,
            view.size.1,
            started.elapsed().as_secs_f64(),
            view.shot,
        ) {
            Ok(frame) => {
                if frames.send(Ok(frame)).is_err() {
                    return;
                }
            }
            Err(error) => {
                let _ = frames.send(Err(error.to_string()));
                return;
            }
        }
        if let Some(rest) = FRAME.checked_sub(begun.elapsed()) {
            std::thread::sleep(rest);
        }
    }
}
