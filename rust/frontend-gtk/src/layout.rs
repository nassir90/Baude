//! A widget laid out by closures (the Python app's Gtk.Widget subclasses that measure and place their children by
//! hand: inboxview.WidePicture, PictureGrid, Cut, Previews): what it measures, where its children go, and, if it
//! draws itself differently, how. Height-for-width, as those are.

use std::cell::RefCell;

use gtk::{glib, prelude::*, subclass::prelude::*};
use gtk4 as gtk;

type Measure = Box<dyn Fn(&Layout, gtk::Orientation, i32) -> (i32, i32)>;
type Allocate = Box<dyn Fn(&Layout, i32, i32)>;
type Snapshot = Box<dyn Fn(&Layout, &gtk::Snapshot)>;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Layout {
        pub measure: RefCell<Option<Measure>>,
        pub allocate: RefCell<Option<Allocate>>,
        pub snapshot: RefCell<Option<Snapshot>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Layout {
        const NAME: &'static str = "BaudeLayout";
        type Type = super::Layout;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Layout {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
            self.measure.take();
            self.allocate.take();
            self.snapshot.take();
        }
    }

    impl WidgetImpl for Layout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            match &*self.measure.borrow() {
                Some(measure) => {
                    let (least, natural) = measure(&self.obj(), orientation, for_size);
                    (least, natural.max(least), -1, -1)
                }
                None => self.parent_measure(orientation, for_size),
            }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            match &*self.allocate.borrow() {
                Some(allocate) => allocate(&self.obj(), width, height),
                None => self.parent_size_allocate(width, height, baseline),
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            match &*self.snapshot.borrow() {
                Some(draw) => draw(&self.obj(), snapshot),
                None => self.parent_snapshot(snapshot),
            }
        }
    }
}

glib::wrapper! {
    pub struct Layout(ObjectSubclass<imp::Layout>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Layout {
    pub fn new(
        measure: impl Fn(&Layout, gtk::Orientation, i32) -> (i32, i32) + 'static,
        allocate: impl Fn(&Layout, i32, i32) + 'static,
    ) -> Self {
        let layout: Self = glib::Object::new();
        layout.imp().measure.replace(Some(Box::new(measure)));
        layout.imp().allocate.replace(Some(Box::new(allocate)));
        layout
    }

    /// Drawn by draw, not as its children are by themselves.
    pub fn draw_with(&self, draw: impl Fn(&Layout, &gtk::Snapshot) + 'static) {
        self.imp().snapshot.replace(Some(Box::new(draw)));
    }

    pub fn add(&self, child: &impl IsA<gtk::Widget>) {
        child.set_parent(self);
    }

    pub fn children(&self) -> Vec<gtk::Widget> {
        let mut out = vec![];
        let mut child = self.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            out.push(c);
        }
        out
    }
}

/// child placed at (x, y), w by h.
pub fn place(child: &impl IsA<gtk::Widget>, x: i32, y: i32, w: i32, h: i32) {
    child.size_allocate(&gtk::Allocation::new(x, y, w.max(0), h.max(0)), -1);
}

/// A child's (least, natural) along orientation, for_size the other way.
pub fn size(child: &impl IsA<gtk::Widget>, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
    let (least, natural, _, _) = child.measure(orientation, for_size);
    (least, natural)
}
