//! A side bar that's one side of a Gtk.Paned, opened and closed smoothly whatever opens it (panels.SideSlide,
//! PaneSlide): toggles kept in step, set_shown, toggle. It's visible from the moment it starts to open until it has
//! finished closing, and what's beside it moves over it meanwhile. The rule's drag is this one's, not the paned's: it
//! stops at the bar's least, and only dragged on till that would leave the bar SHUT wide does the bar slide shut, and
//! only let go there does it stay shut, opening again at the width it was.

use std::{
    cell::{Cell, RefCell},
    rc::{Rc, Weak},
};

use adw::prelude::*;
use client_core::side_panel::{slide::MS, width::SHUT};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

type Hook<T> = RefCell<Option<Box<dyn Fn(T)>>>;

pub struct Inner {
    host: gtk::Paned,
    pane: gtk::Widget,
    end: bool,
    toggles: RefCell<Vec<gtk::ToggleButton>>,
    target: Cell<bool>,
    quiet: Cell<bool>,
    anim: RefCell<Option<adw::TimedAnimation>>,
    glide: RefCell<Option<adw::TimedAnimation>>,
    held_shut: Cell<bool>,
    held_at: Cell<i32>,
    when_glided: RefCell<Option<Box<dyn FnOnce()>>>,
    open_size: Cell<Option<i32>>,
    begun: Cell<bool>,
    shrink: Cell<bool>,
    dragged_from: Cell<Option<i32>>,
    limits: Cell<(i32, i32)>,
    /// Told true as it starts to slide or be dragged, false once it's still.
    pub moving: Hook<bool>,
    /// Told the width it was, on closing by a drag.
    pub closed_by_drag: Hook<i32>,
}

#[derive(Clone)]
pub struct PaneSlide(pub Rc<Inner>);

/// The rule between a paned's children (widgets.paned_rule).
pub fn paned_rule(paned: &gtk::Paned) -> Option<gtk::Widget> {
    let ends = [paned.start_child(), paned.end_child()];
    let mut handle = paned.first_child();
    while let Some(widget) = handle.clone() {
        if !ends.iter().any(|end| end.as_ref() == Some(&widget)) {
            return Some(widget);
        }
        handle = widget.next_sibling();
    }
    None
}

/// paned, its rule picked before its end child (widgets.paned_grip): a press 6px either side of the rule drags it,
/// not just over the start child's side.
pub fn paned_grip(paned: &gtk::Paned) {
    if let (Some(handle), Some(end)) = (paned_rule(paned), paned.end_child()) {
        handle.insert_after(paned, Some(&end));
    }
}

impl PaneSlide {
    pub fn new(
        paned: &gtk::Paned,
        pane: &impl IsA<gtk::Widget>,
        toggles: &[gtk::ToggleButton],
        end: bool,
    ) -> Self {
        paned_grip(paned);
        let pane = pane.clone().upcast::<gtk::Widget>();
        let inner = Rc::new(Inner {
            host: paned.clone(),
            target: Cell::new(pane.is_visible()),
            pane: pane.clone(),
            end,
            toggles: RefCell::default(),
            quiet: Cell::new(false),
            anim: RefCell::default(),
            glide: RefCell::default(),
            held_shut: Cell::new(false),
            held_at: Cell::new(0),
            when_glided: RefCell::default(),
            open_size: Cell::new(None),
            begun: Cell::new(false),
            shrink: Cell::new(false),
            dragged_from: Cell::new(None),
            limits: Cell::new((0, 0)),
            moving: RefCell::default(),
            closed_by_drag: RefCell::default(),
        });
        let slide = Self(inner);
        for toggle in toggles {
            slide.add_toggle(toggle);
        }
        let weak = Rc::downgrade(&slide.0);
        pane.connect_visible_notify(move |_| {
            if let Some(inner) = weak.upgrade() {
                PaneSlide(inner).visible_set();
            }
        });
        // (GTK's own drag of the rule off: it'd have the rule jump by what CSS moves it)
        for controller in paned.observe_controllers().iter::<glib::Object>().flatten() {
            if let Some(drag) = controller.downcast_ref::<gtk::GestureDrag>() {
                drag.set_propagation_phase(gtk::PropagationPhase::None);
            }
        }
        let drag = gtk::GestureDrag::builder()
            .button(1)
            .propagation_phase(gtk::PropagationPhase::Capture)
            .build();
        let weak = Rc::downgrade(&slide.0);
        let with = move |f: &dyn Fn(PaneSlide)| {
            if let Some(inner) = weak.upgrade() {
                f(PaneSlide(inner))
            }
        };
        let w = with.clone();
        drag.connect_drag_begin(move |gesture, x, y| w(&|s| s.drag_begin(gesture, x, y)));
        let w = with.clone();
        drag.connect_drag_update(move |_, dx, _| w(&|s| s.drag_update(dx)));
        drag.connect_drag_end(move |_, _, _| with(&|s| s.drag_end()));
        paned.add_controller(drag);
        slide
    }

    /// The width it first opens at (panels.PaneSlide.open_size), till a drag gives it its own.
    pub fn set_open_size(&self, size: i32) {
        self.0.open_size.set(Some(size));
    }

    pub fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.0)
    }

    /// A toggle kept in step with it, and toggling it.
    pub fn add_toggle(&self, toggle: &gtk::ToggleButton) {
        toggle.set_active(self.0.target.get());
        let weak = self.weak();
        toggle.connect_toggled(move |toggle| {
            if let Some(inner) = weak.upgrade()
                && !inner.quiet.get()
            {
                PaneSlide(inner).set_shown(toggle.is_active());
            }
        });
        self.0.toggles.borrow_mut().push(toggle.clone());
    }

    /// Where it's going: open or shut.
    pub fn target(&self) -> bool {
        self.0.target.get()
    }

    fn visible_set(&self) {
        let i = &self.0;
        if i.quiet.get() {
            return;
        }
        i.target.set(i.pane.is_visible());
        self.sync_toggles();
        let was_moving =
            i.anim.borrow().is_some() || i.glide.borrow().is_some() || i.held_shut.get();
        if let Some(glide) = i.glide.take() {
            glide.pause();
        }
        i.held_shut.set(false);
        i.when_glided.take();
        if let Some(anim) = i.anim.take() {
            anim.pause();
        }
        if was_moving {
            self.settle();
            self.motion(false);
        }
    }

    fn sync_toggles(&self) {
        let i = &self.0;
        i.quiet.set(true);
        for toggle in i.toggles.borrow().iter() {
            toggle.set_active(i.target.get());
        }
        i.quiet.set(false);
    }

    fn set_visible(&self, on: bool) {
        let was = self.0.quiet.replace(true);
        self.0.pane.set_visible(on);
        self.0.quiet.set(was);
    }

    pub fn toggle(&self) {
        self.set_shown(!self.target());
    }

    pub fn set_shown(&self, show: bool) {
        let i = &self.0;
        if show == i.target.get() {
            return;
        }
        i.target.set(show);
        self.sync_toggles();
        let moving = i.anim.borrow().is_some();
        if let Some(anim) = i.anim.take() {
            // (turned back part way: from where it's got to)
            anim.pause();
        }
        if !i.host.is_mapped() {
            self.set_visible(show);
            if moving {
                self.settle();
            } else if show {
                self.restore_open();
            }
            return;
        }
        if !moving {
            self.begin();
            self.motion(true);
            if show && !i.pane.is_visible() {
                self.set_visible(true);
                self.remember_open();
                self.apply(self.closed_value());
            } else if !show {
                self.remember_open();
            }
        }
        let to = if show {
            self.open_value()
        } else {
            self.closed_value()
        };
        let anim = self.animation(to);
        let weak = self.weak();
        anim.connect_done(move |_| {
            if let Some(inner) = weak.upgrade() {
                PaneSlide(inner).done();
            }
        });
        i.anim.replace(Some(anim.clone()));
        anim.play();
    }

    fn animation(&self, to: f64) -> adw::TimedAnimation {
        let weak = self.weak();
        let target = adw::CallbackAnimationTarget::new(move |value| {
            if let Some(inner) = weak.upgrade() {
                PaneSlide(inner).apply(value);
            }
        });
        let anim = adw::TimedAnimation::new(&self.0.host, self.value(), to, MS as u32, target);
        anim.set_easing(adw::Easing::EaseOutCubic);
        anim
    }

    /// A drag going on: dragged shut, it slides shut but is all still there (the drag goes on with it), the toggles as
    /// they were; dragged out again, it slides back to at. Only let_go settles it. True while the drag's not to move it
    /// itself.
    fn hold(&self, shut: bool, at: i32) -> bool {
        let i = &self.0;
        i.held_at.set(at);
        if shut != i.held_shut.get() {
            i.held_shut.set(shut);
            self.glide_to(if shut { self.closed_value() } else { at as f64 });
        }
        shut || i.glide.borrow().is_some()
    }

    fn glide_to(&self, to: f64) {
        let i = &self.0;
        if let Some(glide) = i.glide.take() {
            glide.pause();
        }
        self.begin();
        if !i.host.is_mapped() {
            self.apply(to);
            self.glided();
            return;
        }
        let glide = self.animation(to);
        let weak = self.weak();
        glide.connect_done(move |_| {
            if let Some(inner) = weak.upgrade() {
                PaneSlide(inner).glided();
            }
        });
        i.glide.replace(Some(glide.clone()));
        glide.play();
    }

    fn glided(&self) {
        let i = &self.0;
        i.glide.take();
        if !i.held_shut.get() {
            // (out again)
            self.open_at(i.held_at.get());
            self.settle();
        }
        if let Some(then) = i.when_glided.take() {
            then();
        }
    }

    /// The drag's over. Shut as it ended: closed now (true), to open at at.
    fn let_go(&self, at: i32) -> bool {
        let i = &self.0;
        if !i.held_shut.get() {
            return false;
        }
        i.held_shut.set(false);
        if let Some(glide) = i.glide.take() {
            glide.pause();
        }
        self.set_shown(false);
        self.open_at(at);
        if i.anim.borrow().is_none() {
            self.settle();
        }
        true
    }

    fn done(&self) {
        let i = &self.0;
        i.anim.take();
        if !i.target.get() {
            self.set_visible(false);
        }
        self.settle();
        self.motion(false);
    }

    fn motion(&self, on: bool) {
        if let Some(moving) = self.0.moving.borrow().as_ref() {
            moving(on);
        }
    }

    fn drag_begin(&self, gesture: &gtk::GestureDrag, x: f64, y: f64) {
        let i = &self.0;
        if i.anim.borrow().is_some()
            || i.glide.borrow().is_some()
            || i.host.pick(x, y, gtk::PickFlags::DEFAULT) != paned_rule(&i.host)
        {
            gesture.set_state(gtk::EventSequenceState::Denied);
            return;
        }
        gesture.set_state(gtk::EventSequenceState::Claimed);
        i.dragged_from.set(Some(i.host.position()));
        i.limits.set((i.host.min_position(), i.host.max_position()));
        self.motion(true);
    }

    fn drag_update(&self, dx: f64) {
        let i = &self.0;
        let Some(from) = i.dragged_from.get() else {
            return;
        };
        let wanted = from as f64 + dx;
        let (lo, hi) = i.limits.get();
        let at = wanted.clamp(lo as f64, hi.max(lo) as f64).round() as i32;
        let size = if i.end {
            i.host.width() as f64 - wanted
        } else {
            wanted
        };
        if !self.hold(size <= SHUT as f64, at) {
            i.host.set_position(at);
        }
    }

    fn drag_end(&self) {
        let i = &self.0;
        let Some(from) = i.dragged_from.get() else {
            return;
        };
        if i.held_shut.get() {
            i.dragged_from.set(None);
            let size = if i.end { i.host.width() - from } else { from };
            if let Some(told) = i.closed_by_drag.borrow().as_ref() {
                told(size);
            }
            self.let_go(from);
        } else if i.glide.borrow().is_some() {
            // (on its way back to where it was let go: still the drag's)
            let weak = self.weak();
            i.when_glided.replace(Some(Box::new(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.dragged_from.set(None);
                    PaneSlide(inner).motion(false);
                }
            })));
        } else {
            i.dragged_from.set(None);
            self.motion(false);
        }
    }

    /// The rule's where a drag of it has put it, this moment: not sliding shut or back, nor slid by a toggle meanwhile.
    pub fn following(&self) -> bool {
        let i = &self.0;
        i.dragged_from.get().is_some()
            && !i.held_shut.get()
            && i.glide.borrow().is_none()
            && i.anim.borrow().is_none()
    }

    fn open_at(&self, position: i32) {
        let i = &self.0;
        i.open_size.set(Some(if i.end {
            i.host.width() - position
        } else {
            position
        }));
        i.host.notify("position");
    }

    fn value(&self) -> f64 {
        self.0.host.position() as f64
    }

    fn apply(&self, value: f64) {
        self.0.host.set_position(value.round() as i32);
    }

    fn closed_value(&self) -> f64 {
        if self.0.end {
            self.0.host.width() as f64
        } else {
            0.
        }
    }

    fn least(&self) -> i32 {
        self.0.pane.measure(gtk::Orientation::Horizontal, -1).0
    }

    fn remember_open(&self) {
        let i = &self.0;
        let position = i.host.position();
        let size = if i.end {
            i.host.width() - position
        } else {
            position
        };
        // (never less than it can be: closed since it started there's no position yet)
        let size = if size > 0 {
            size
        } else {
            i.open_size.get().unwrap_or(0)
        };
        i.open_size.set(Some(size.max(self.least())));
    }

    fn open_value(&self) -> f64 {
        let i = &self.0;
        let width = i.host.width();
        let mut size = i.open_size.get().unwrap_or(0);
        if width > 0 {
            let (other, shrink_other) = if i.end {
                (i.host.start_child(), i.host.shrinks_start_child())
            } else {
                (i.host.end_child(), i.host.shrinks_end_child())
            };
            let need = match other {
                Some(other) if !shrink_other => other.measure(gtk::Orientation::Horizontal, -1).0,
                _ => 0,
            };
            size = self.least().max(size.min(width - need - 1));
        }
        (if i.end { width - size } else { size }) as f64
    }

    fn restore_open(&self) {
        let i = &self.0;
        if i.open_size.get().is_none() {
            return;
        }
        let position = i.host.position();
        let size = if i.end {
            i.host.width() - position
        } else {
            position
        };
        if size <= 0 {
            self.apply(self.open_value());
        }
    }

    /// About to move: let it go narrower than it can be.
    fn begin(&self) {
        let i = &self.0;
        if !i.begun.replace(true) {
            if i.end {
                i.shrink.set(i.host.shrinks_end_child());
                i.host.set_shrink_end_child(true);
            } else {
                i.shrink.set(i.host.shrinks_start_child());
                i.host.set_shrink_start_child(true);
            }
        }
    }

    /// Moved: as it was.
    fn settle(&self) {
        let i = &self.0;
        if i.begun.replace(false) {
            if i.end {
                i.host.set_shrink_end_child(i.shrink.get());
            } else {
                i.host.set_shrink_start_child(i.shrink.get());
            }
        }
        if i.open_size.get().is_some() {
            // (shown again directly: at the width it was)
            self.apply(self.open_value());
        }
    }
}

/// A window's main pane alone (panels.toggle_maximised: Ctrl+Shift+Enter, ☰ → Maximise): its side bars slid away,
/// those shown remembered (was); again, they're back as they were. A bar opened meanwhile ends it: then this maximises
/// again, from how it is now. True: maximised now.
pub fn toggle_maximised(was: &Cell<Option<Vec<bool>>>, slides: &[PaneSlide]) -> bool {
    let shown: Vec<bool> = slides.iter().map(PaneSlide::target).collect();
    match was.take() {
        Some(before) if !shown.iter().any(|&on| on) => {
            for (slide, on) in slides.iter().zip(before) {
                slide.set_shown(on);
            }
            false
        }
        _ => {
            was.set(Some(shown));
            for slide in slides {
                slide.set_shown(false);
            }
            true
        }
    }
}
