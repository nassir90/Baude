//! A one-line label that, too long for its width, is cut and fades out at the cut instead of ending in "…"
//! (pickers.FadeLabel): as narrow as anything, its whole text its natural width. Whatever's behind it shows through
//! the fade: nothing's painted over it. (GtkLabel can't be subclassed in GTK 4: the label is this widget's child,
//! given its whole width and drawn through a mask at the end.)

use gtk::{glib, graphene, gsk, subclass::prelude::*};
use gtk4 as gtk;
use libadwaita::prelude::*;

/// px: how far in from the cut the fade begins (pickers.CUT_FADE).
const CUT_FADE: f32 = 28.;

mod imp {
    use std::cell::OnceCell;

    use super::*;

    #[derive(Default)]
    pub struct FadeLabel {
        pub label: OnceCell<gtk::Label>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FadeLabel {
        const NAME: &'static str = "BaudeRsFadeLabel";
        type Type = super::FadeLabel;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for FadeLabel {
        fn constructed(&self) {
            self.parent_constructed();
            let label = gtk::Label::builder().xalign(0.).single_line_mode(true).build();
            label.set_parent(&*self.obj());
            self.obj().set_overflow(gtk::Overflow::Hidden);
            let _ = self.label.set(label);
        }

        fn dispose(&self) {
            if let Some(label) = self.label.get() {
                label.unparent();
            }
        }
    }

    impl WidgetImpl for FadeLabel {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let label = self.label.get().unwrap();
            let (min, nat, min_base, nat_base) = label.measure(orientation, for_size);
            if orientation == gtk::Orientation::Horizontal { (0, nat, -1, -1) } else { (min, nat, min_base, nat_base) }
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            let label = self.label.get().unwrap();
            let (_, nat, _, _) = label.measure(gtk::Orientation::Horizontal, -1);
            label.allocate(width.max(nat), height, baseline, None);
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let widget = self.obj();
            let label = self.label.get().unwrap();
            let (width, height) = (widget.width() as f32, widget.height() as f32);
            if label.width() as f32 <= width {
                widget.snapshot_child(label, snapshot);
                return;
            }
            let fade = CUT_FADE.min(width / 3.);
            snapshot.push_clip(&graphene::Rect::new(0., 0., width - fade, height)); // (the most of it, as it is)
            widget.snapshot_child(label, snapshot);
            snapshot.pop();
            snapshot.push_mask(gsk::MaskMode::Alpha); // (the mask, then what it masks)
            let stops = [
                gsk::ColorStop::new(0., gtk::gdk::RGBA::new(0., 0., 0., 1.)),
                gsk::ColorStop::new(1., gtk::gdk::RGBA::new(0., 0., 0., 0.)),
            ];
            snapshot.append_linear_gradient(
                &graphene::Rect::new(width - fade, 0., fade, height),
                &graphene::Point::new(width - fade, 0.),
                &graphene::Point::new(width, 0.),
                &stops,
            );
            snapshot.pop();
            widget.snapshot_child(label, snapshot);
            snapshot.pop();
        }
    }
}

glib::wrapper! {
    pub struct FadeLabel(ObjectSubclass<imp::FadeLabel>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FadeLabel {
    /// text, what was typed in it shaded with found (the find highlight: find_spans' character spans).
    pub fn new(text: &str, spans: &[(usize, usize)], found: Option<gtk::gdk::RGBA>) -> Self {
        let fade: Self = glib::Object::builder().property("hexpand", true).build();
        let label = fade.label();
        label.set_label(text);
        if let (Some(rgba), false) = (found, spans.is_empty()) {
            let attrs = gtk::pango::AttrList::new();
            let byte = |c: usize| text.char_indices().nth(c).map_or(text.len(), |(b, _)| b) as u32;
            let channel = |v: f32| (v.clamp(0., 1.) * 65535.) as u16;
            for &(a, b) in spans {
                let mut bg = gtk::pango::AttrColor::new_background(channel(rgba.red()), channel(rgba.green()), channel(rgba.blue()));
                bg.set_start_index(byte(a));
                bg.set_end_index(byte(b));
                attrs.insert(bg);
                let mut alpha = gtk::pango::AttrInt::new_background_alpha(channel(rgba.alpha()));
                alpha.set_start_index(byte(a));
                alpha.set_end_index(byte(b));
                attrs.insert(alpha);
            }
            label.set_attributes(Some(&attrs));
        }
        fade
    }

    pub fn label(&self) -> &gtk::Label {
        self.imp().label.get().unwrap()
    }
}
