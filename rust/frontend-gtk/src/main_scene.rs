//! A theme package's scene behind the window (themescene.py): baude-scene's Backdrop drawing on a thread of its own,
//! each frame shown in a picture under everything in the window's top overlay, the window's frame, sidebar and
//! inside see-through over it where the skin says (skin.rs's CSS, window.scene-on), and presents for the sidebar's
//! chats under the tree: a click on one where nothing of the window's own is opens its chat, a drag pulls it about on
//! its string. What the window shows is looked at a few times a second (the shot: home while the chat's empty, chat
//! once it has something in it, inbox while the Inbox is open; the stage it's framed in; the glass over it).
//!
//! With no package, or one without a scene, none of this is made.

use std::{cell::RefCell, path::PathBuf, rc::Rc, time::Duration};

use baude_scene::{
    Item, Pane, Rect, Shot,
    backdrop::{Backdrop, Event, View},
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use crate::app::Shell;

/// What the pointer can land on that's nothing of the window's own: the scene gets it there (themescene.EMPTY).
const EMPTY: &[&str] = &[
    "GtkBox",
    "GtkScrolledWindow",
    "GtkViewport",
    "GtkOverlay",
    "GtkStack",
    "AdwClamp",
    "AdwClampScrollable",
    "AdwToolbarView",
    "GtkPaned",
    "GtkRevealer",
    "AdwToastOverlay",
    "GtkPicture",
    "GtkListBox",
    "GtkCenterBox",
    "AdwViewStack",
];
const SHOTS: [&str; 3] = ["home", "chat", "inbox"];

struct Attached {
    /// Which of the window's scenes this is (a theme changed starts another): an old one's thread ending leaves the
    /// new one be.
    generation: u64,
    backdrop: Backdrop,
    picture: gtk::Picture,
    path: PathBuf,
    timer: Option<glib::SourceId>,
    controllers: Vec<gtk::EventController>,
    shot: Shot,
    framed: bool,
    pane: f32,
}

thread_local! {
    /// The windows closed (their serials, never reused): no scene attached to one again, as a theme change that was
    /// on its way as it closed is dressed.
    static CLOSED: RefCell<std::collections::HashSet<usize>> = RefCell::default();
    /// Each window's scene, by its shell (a window of its own each, Baude's ⌘N: each its own scene, drawn for what
    /// that window shows).
    static ATTACHED: RefCell<std::collections::HashMap<usize, Attached>> = RefCell::default();
}

fn key(shell: &Shell) -> usize {
    shell.serial
}

/// shell's window's scene, if it has one, to f (taken out meanwhile, put back after).
fn with_slot<R>(shell: &Shell, f: impl FnOnce(&mut Option<Attached>) -> R) -> R {
    let key = key(shell);
    let mut slot = ATTACHED.with_borrow_mut(|m| m.remove(&key));
    let out = f(&mut slot);
    if let Some(attached) = slot {
        ATTACHED.with_borrow_mut(|m| m.insert(key, attached));
    }
    out
}

/// Whether a scene's attached and its first frame isn't drawn yet (a snapshot waits for it).
pub fn waiting() -> bool {
    ATTACHED.with_borrow(|m| m.values().any(|a| !a.framed))
}

/// A window closed: its scene's thread ended.
pub fn forget(shell: &Shell) {
    CLOSED.with_borrow_mut(|c| c.insert(key(shell)));
    detach(shell);
}

/// The theme drawn (its package at path) behind the window, if it has a scene; else none (themescene.apply).
pub fn apply(shell: &Rc<Shell>, path: Option<PathBuf>) {
    if CLOSED.with_borrow(|c| c.contains(&key(shell))) {
        return;
    }
    let scened = shell
        .style
        .theme()
        .artwork()
        .is_some_and(|a| a.scene_for_window().is_some());
    let same = with_slot(shell, |a| {
        a.as_ref()
            .is_some_and(|a| Some(&a.path) == path.as_ref() && scened)
    });
    if same {
        return;
    }
    detach(shell);
    let (Some(path), true) = (path, scened) else {
        return;
    };
    let pane = shell.style.theme().look().glass.map_or(0.55, |g| g.pane);
    let picture = gtk::Picture::builder()
        .hexpand(true)
        .vexpand(true)
        .can_target(false)
        .can_focus(false)
        .content_fit(gtk::ContentFit::Fill)
        .css_classes(["scene-backdrop"])
        .build();
    let host = &shell.host;
    host.add_overlay(&picture);
    if let Some(child) = host.child() {
        picture.insert_before(host, Some(&child)); // (first of the overlay's children: drawn under the rest)
    }
    shell.window.add_css_class("scene-on");
    thread_local!(static GENERATIONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) });
    let generation = GENERATIONS.get() + 1;
    GENERATIONS.set(generation);
    let (events, mut received) = tokio::sync::mpsc::unbounded_channel();
    let load_path = path.clone();
    let backdrop = Backdrop::start(
        move || {
            let theme = if load_path.is_dir() {
                baude_theme::Theme::load_directory(&load_path, client_core::wire::constants::VERSION)
            } else {
                baude_theme::Theme::load(&load_path, client_core::wire::constants::VERSION)
            };
            theme.map_err(|e| e.to_string())
        },
        move |event| events.send(event).is_ok(),
    );
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        while let Some(event) = received.recv().await {
            let Some(shell) = weak.upgrade() else { return };
            match event {
                // (held still while the scroll fuzzer compares two shots: scene::FROZEN)
                Event::Frame(_) if crate::scene::FROZEN.load(std::sync::atomic::Ordering::Relaxed) => {}
                Event::Frame(frame) => {
                    let (w, h) = frame.dimensions();
                    let rgba = frame.into_raw();
                    with_slot(&shell, |a| {
                        // (an old scene's frames still on their way: not over the new one's)
                        if let Some(a) = a.as_mut().filter(|a| a.generation == generation) {
                            crate::scene::show_frame(&a.picture, w, h, rgba);
                            a.framed = true;
                        }
                    });
                }
                Event::Hovered(key) => shell
                    .host
                    .set_cursor_from_name(key.is_some().then_some("pointer")),
                Event::Open(key) => {
                    if let Some(item) = shell.sidebar.scene_item(&key) {
                        shell.open(item);
                    }
                }
            }
        }
        // (its thread ended: no scene after all; the window drawn as it is without one)
        if let Some(shell) = weak.upgrade()
            && with_slot(&shell, |a| a.as_ref().is_some_and(|a| a.generation == generation && !a.framed))
        {
            detach(&shell);
        }
    });
    let controllers = pointer(shell);
    let weak = Rc::downgrade(shell);
    let timer = glib::timeout_add_local(Duration::from_millis(300), move || {
        let Some(shell) = weak.upgrade() else {
            return glib::ControlFlow::Break;
        };
        follow(&shell);
        glib::ControlFlow::Continue
    });
    with_slot(shell, |a| {
        *a = Some(Attached {
            backdrop,
            picture,
            path,
            timer: Some(timer),
            controllers,
            shot: Shot::Home,
            framed: false,
            generation,
            pane,
        })
    });
    follow(shell);
}

fn detach(shell: &Shell) {
    let Some(mut attached) = with_slot(shell, Option::take) else {
        return;
    };
    shell.window.remove_css_class("scene-on");
    for name in SHOTS {
        shell.window.remove_css_class(&format!("scene-{name}"));
    }
    if let Some(timer) = attached.timer.take() {
        timer.remove();
    }
    for c in attached.controllers.drain(..) {
        shell.host.remove_controller(&c);
    }
    shell.host.set_cursor(None);
    shell.host.remove_overlay(&attached.picture);
}

/// The shot for what the window shows (BaudeWindow.scene_shot): inbox, home (the chat empty) or chat.
fn shot(shell: &Shell) -> Shot {
    match shell.main_stack.visible_child_name().as_deref() {
        Some("inbox") => Shot::Inbox,
        Some("chat") if shell.chat_len() == 0 => Shot::Home,
        _ => Shot::Chat,
    }
}

fn bounds(widget: &impl IsA<gtk::Widget>, host: &gtk::Overlay) -> Option<Rect> {
    if !widget.is_mapped() {
        return None;
    }
    let b = widget.compute_bounds(host)?;
    (b.width() > 4.0 && b.height() > 4.0).then(|| Rect {
        x: b.x(),
        y: b.y(),
        width: b.width(),
        height: b.height(),
    })
}

/// What the window shows sent to the scene (themescene._follow, BaudeWindow.scene_glass): the shot and its classes,
/// the stage, the glass over the scene, the sidebar's chats for its presents.
fn follow(shell: &Shell) {
    let shot = shot(shell);
    for name in SHOTS {
        let class = format!("scene-{name}");
        if name == shot.name() {
            shell.window.add_css_class(&class);
        } else {
            shell.window.remove_css_class(&class);
        }
    }
    let host = &shell.host;
    let pane = with_slot(shell, |a| a.as_ref().map_or(0.55, |a| a.pane));
    let stage = bounds(&shell.main_stack, host).filter(|r| r.width > 40.0 && r.height > 40.0);
    let mut frost = Vec::new();
    let mut glass = |widget: &gtk::Widget, radius: f32| {
        if let Some(rect) = bounds(widget, host) {
            frost.push(Pane { rect, radius });
        }
    };
    // (the sidebar frosted whole, as Python's #457; but where a skin draws its chats on cards of their own they stand
    // on the scene itself, and only its top box, glass, is frosted)
    if crate::skin::paper().is_some() {
        glass(shell.sidebar.top.upcast_ref(), 14.0);
    } else {
        glass(shell.sidebar.root.upcast_ref(), 0.0);
    }
    match shot {
        Shot::Chat | Shot::Inbox if pane > 0.0 => glass(shell.main_stack.upcast_ref(), 0.0),
        Shot::Home => glass(
            shell.chat().composer.upcast_ref(),
            crate::widgets::px("radius.composer") as f32,
        ),
        _ => {}
    }
    if shell.panel.root.is_visible() {
        glass(shell.panel.stack.upcast_ref(), 0.0);
    }
    let items: Vec<Item> = shell.sidebar.scene_items();
    let size = (host.width().max(1) as u32, host.height().max(1) as u32);
    with_slot(shell, |a| {
        if let Some(a) = a {
            a.shot = shot;
            a.backdrop.show(View {
                size,
                shot,
                stage,
                frost,
                items,
            });
        }
    });
}

/// Whether (x, y) is on nothing of the window's own, and on the scene where it's clear (themescene._empty_at).
fn empty_at(shell: &Shell, x: f64, y: f64) -> bool {
    let (shot, pane) = with_slot(shell, |a| a.as_ref().map_or((Shot::Chat, 0.55), |a| (a.shot, a.pane)));
    if shot != Shot::Home && !(shot == Shot::Inbox && pane <= 0.0) {
        return false;
    }
    match shell.host.pick(x, y, gtk::PickFlags::DEFAULT) {
        None => true,
        Some(w) => {
            w == *shell.host.upcast_ref::<gtk::Widget>() || EMPTY.contains(&w.type_().name())
        }
    }
}

fn with_backdrop(shell: &Shell, f: impl FnOnce(&Backdrop)) {
    with_slot(shell, |a| {
        if let Some(a) = a {
            f(&a.backdrop)
        }
    });
}

/// The pointer over the window: a present where nothing of the window's own is, the scene's.
fn pointer(shell: &Rc<Shell>) -> Vec<gtk::EventController> {
    let drag = gtk::GestureDrag::builder()
        .button(gdk::BUTTON_PRIMARY)
        .propagation_phase(gtk::PropagationPhase::Capture)
        .build();
    let start = Rc::new(std::cell::Cell::new((0.0, 0.0)));
    let held = Rc::new(std::cell::Cell::new(false));
    let weak = Rc::downgrade(shell);
    drag.connect_drag_begin({
        let (start, held) = (Rc::clone(&start), Rc::clone(&held));
        move |gesture, x, y| {
            let Some(shell) = weak.upgrade() else { return };
            if !empty_at(&shell, x, y) {
                gesture.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            start.set((x, y));
            held.set(true);
            with_backdrop(&shell, |b| b.press(x as f32, y as f32));
        }
    });
    // (each its own window's scene: the shell's, while it's there)
    let on = {
        let weak = Rc::downgrade(shell);
        move |f: &dyn Fn(&Backdrop)| {
            if let Some(shell) = weak.upgrade() {
                with_backdrop(&shell, f);
            }
        }
    };
    drag.connect_drag_update({
        let (start, held, on) = (Rc::clone(&start), Rc::clone(&held), on.clone());
        move |_, dx, dy| {
            if held.get() {
                let (x, y) = start.get();
                on(&|b| b.drag((x + dx) as f32, (y + dy) as f32));
            }
        }
    });
    drag.connect_drag_end({
        let (held, on) = (Rc::clone(&held), on.clone());
        move |_, _, _| {
            if held.replace(false) {
                on(&|b| b.release(false));
            }
        }
    });
    drag.connect_cancel({
        let on = on.clone();
        move |_, _| {
            if held.replace(false) {
                on(&|b| b.release(true));
            }
        }
    });
    let motion = gtk::EventControllerMotion::new();
    let weak = Rc::downgrade(shell);
    motion.connect_motion(move |_, x, y| {
        let Some(shell) = weak.upgrade() else { return };
        let at = empty_at(&shell, x, y).then_some((x as f32, y as f32));
        with_backdrop(&shell, |b| b.hover(at));
    });
    motion.connect_leave(move |_| on(&|b| b.hover(None)));
    let controllers: Vec<gtk::EventController> = vec![drag.upcast(), motion.upcast()];
    for c in &controllers {
        shell.host.add_controller(c.clone());
    }
    controllers
}
