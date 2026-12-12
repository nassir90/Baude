//! A one-line label that, too long for the width it's given, is cut and fades out at the cut instead of ending in "…"
//! (pickers.FadeLabel): as narrow as anything (its minimum width is nothing), its natural width the whole of it.
//! Right-to-left text shows its start, at the right, and fades at the left. Whatever's behind it (a row hovered or
//! picked, light or dark) shows through the fade: nothing's painted over it, the text itself is masked.

use gtk::{glib, graphene, gsk, prelude::*, subclass::prelude::*};
use gtk4 as gtk;

/// How far in from the cut the fade begins, px (pickers.CUT_FADE).
const CUT_FADE: f32 = 28.0;

#[derive(Default)]
pub struct Imp {
    /// Its text (a GtkLabel can't be subclassed: GTK 4's is final), measured and drawn here.
    label: std::cell::RefCell<Option<gtk::Label>>,
}

#[glib::object_subclass]
impl ObjectSubclass for Imp {
    const NAME: &'static str = "BaudeFadeLabel";
    type Type = FadeLabel;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for Imp {
    fn constructed(&self) {
        self.parent_constructed();
        self.obj().set_overflow(gtk::Overflow::Hidden);
    }

    fn dispose(&self) {
        if let Some(label) = self.label.borrow_mut().take() {
            label.unparent();
        }
    }
}

impl Imp {
    fn label(&self) -> gtk::Label {
        self.label.borrow().clone().expect("made with its label")
    }
}

impl WidgetImpl for Imp {
    fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
        let (low, nat, low_base, nat_base) = self.label().measure(orientation, for_size);
        if orientation == gtk::Orientation::Horizontal {
            // (as narrow as anything: it fades where it's cut)
            return (0, nat, -1, -1);
        }
        (low, nat, low_base, nat_base)
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        // (the label given its whole width, cut by this widget's own overflow, its start where it reads from)
        let label = self.label();
        let wide = label.measure(gtk::Orientation::Horizontal, -1).1.max(width);
        let rtl = label.layout().direction(0) == gtk::pango::Direction::Rtl;
        let x = if rtl { (width - wide) as f32 } else { 0.0 };
        label.allocate(wide, height, baseline, Some(gsk::Transform::new().translate(&graphene::Point::new(x, 0.0))));
    }

    fn snapshot(&self, snapshot: &gtk::Snapshot) {
        let me = self.obj();
        let label = self.label();
        let (width, height) = (me.width() as f32, me.height() as f32);
        let wide = label.width() as f32;
        if wide <= width {
            me.snapshot_child(&label, snapshot);
            return;
        }
        let rtl = label.layout().direction(0) == gtk::pango::Direction::Rtl;
        let draw = |s: &gtk::Snapshot| me.snapshot_child(&label, s);
        let fade = CUT_FADE.min(width / 3.0);
        let (strip, start, end, rest) = if rtl {
            (
                graphene::Rect::new(0.0, 0.0, fade, height),
                graphene::Point::new(fade, 0.0),
                graphene::Point::new(0.0, 0.0),
                graphene::Rect::new(fade, 0.0, width - fade, height),
            )
        } else {
            (
                graphene::Rect::new(width - fade, 0.0, fade, height),
                graphene::Point::new(width - fade, 0.0),
                graphene::Point::new(width, 0.0),
                graphene::Rect::new(0.0, 0.0, width - fade, height),
            )
        };
        // (the most of it as it is; the mask only over the end that fades: over the whole costs the renderer more)
        snapshot.push_clip(&rest);
        draw(snapshot);
        snapshot.pop();
        snapshot.push_mask(gsk::MaskMode::Alpha);
        let stops = [
            gsk::ColorStop::new(0.0, gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 1.0)),
            gsk::ColorStop::new(1.0, gtk::gdk::RGBA::new(0.0, 0.0, 0.0, 0.0)),
        ];
        snapshot.append_linear_gradient(&strip, &start, &end, &stops);
        snapshot.pop();
        snapshot.push_clip(&strip);
        draw(snapshot);
        snapshot.pop();
        snapshot.pop();
    }
}

glib::wrapper! {
    pub struct FadeLabel(ObjectSubclass<Imp>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FadeLabel {
    /// text, left-aligned, filling its row.
    pub fn new(text: &str) -> Self {
        let me: Self = glib::Object::new();
        let label = gtk::Label::builder().label(text).xalign(0.0).single_line_mode(true).build();
        label.set_parent(&me);
        *me.imp().label.borrow_mut() = Some(label);
        me.set_hexpand(true);
        me
    }

    /// Its label, for styling it (css classes, attributes).
    pub fn label(&self) -> gtk::Label {
        self.imp().label()
    }
}
