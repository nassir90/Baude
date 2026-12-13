//! The conversation kept at its end as it grows (client_core::follow, livefeed.FollowEnd): after each layout pass,
//! not as its height changes (set then, mid-layout, the new place never reached the screen and the line streaming
//! in stayed cut off at the bottom).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::follow::{self, Step};
use gtk::{glib, prelude::*};
use gtk4 as gtk;

pub struct FollowEnd {
    scroller: gtk::ScrolledWindow,
    /// Whether it follows the end: read all the way down, or just sent from.
    pub stick: Rc<Cell<bool>>,
    /// Set by it, not by the reader: the scroll it causes isn't taken for theirs.
    auto: Cell<bool>,
    last_set: Cell<f64>,
    /// While easing down to new content: from where, since when (µs), the tick doing it.
    glide: RefCell<Option<(f64, i64, gtk::TickCallbackId)>>,
}

impl FollowEnd {
    pub fn new(scroller: &gtk::ScrolledWindow, stick: Rc<Cell<bool>>) -> Rc<Self> {
        let me = Rc::new(Self {
            scroller: scroller.clone(),
            stick,
            auto: Cell::new(false),
            last_set: Cell::new(0.0),
            glide: RefCell::default(),
        });
        let weak = Rc::downgrade(&me);
        scroller.vadjustment().connect_value_changed(move |adj| {
            if let Some(me) = weak.upgrade() {
                me.scrolled(adj);
            }
        });
        let weak = Rc::downgrade(&me);
        scroller.connect_realize(move |scroller| {
            let Some(clock) = scroller.frame_clock() else { return };
            let weak = weak.clone();
            clock.connect_local("layout", true, move |_| {
                if let Some(me) = weak.upgrade() {
                    me.laid_out();
                }
                None
            });
        });
        me
    }

    fn scrolled(&self, adj: &gtk::Adjustment) {
        if self.auto.get() {
            return;
        }
        if self.glide.borrow().is_some() {
            if adj.value() >= self.last_set.get() - 1.0 {
                return; // (not the reader: GTK settling while the view eases down)
            }
            self.stop_glide(); // (the reader scrolled up mid-glide: let them)
        }
        self.stick.set(follow::at_end(adj.value(), adj.upper(), adj.page_size()));
    }

    fn put(&self, value: f64) {
        self.auto.set(true);
        self.last_set.set(value);
        self.scroller.vadjustment().set_value(value);
        self.auto.set(false);
    }

    /// Its scroller's adjustment (what's scrolled).
    pub fn adjustment(&self) -> gtk::Adjustment {
        self.scroller.vadjustment()
    }

    /// Whether the conversation's end is on screen.
    pub fn at_end(&self) -> bool {
        let adj = self.scroller.vadjustment();
        follow::at_end(adj.value(), adj.upper(), adj.page_size())
    }

    /// At the end now, and following it (a message sent, a chat opened).
    pub fn to_end(&self) {
        self.stick.set(true);
        let adj = self.scroller.vadjustment();
        self.put((adj.upper() - adj.page_size()).max(0.0));
    }

    fn laid_out(self: &Rc<Self>) {
        if !self.stick.get() || self.glide.borrow().is_some() {
            return;
        }
        let adj = self.scroller.vadjustment();
        let end = (adj.upper() - adj.page_size()).max(0.0);
        match follow::step(end - adj.value(), adj.page_size()) {
            Step::Stay => {}
            Step::Pin => self.put(end),
            Step::Glide => {
                let Some(clock) = self.scroller.frame_clock() else {
                    return self.put(end);
                };
                let weak = Rc::downgrade(self);
                let tick = self.scroller.add_tick_callback(move |_, clock| {
                    let Some(me) = weak.upgrade() else { return glib::ControlFlow::Break };
                    let Some((origin, start, _)) = me.glide.borrow().as_ref().map(|(o, s, _)| (*o, *s, ())) else {
                        return glib::ControlFlow::Break;
                    };
                    let adj = me.scroller.vadjustment();
                    let target = (adj.upper() - adj.page_size()).max(0.0);
                    let t = (clock.frame_time() - start) as f64 / (follow::GLIDE_MS * 1000.0);
                    me.put(follow::glided(origin, target, t));
                    if t >= 1.0 {
                        me.glide.borrow_mut().take();
                        return glib::ControlFlow::Break;
                    }
                    glib::ControlFlow::Continue
                });
                *self.glide.borrow_mut() = Some((adj.value(), clock.frame_time(), tick));
            }
        }
    }

    fn stop_glide(&self) {
        if let Some((_, _, tick)) = self.glide.borrow_mut().take() {
            tick.remove();
        }
    }
}
