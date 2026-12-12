//! The large view's picture on its way in or out (Lightbox.fly): painted between where it sits in the chat and where
//! it's fitted in the view, the decoded image moved and scaled each frame, nothing decoded again for it; cut off where
//! it was (by what scrolls it) and let out as it goes. With nowhere to come from (scrolled away, or another picture
//! stepped to), it comes out of the middle, a little smaller, fading in.
use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use gtk4 as gtk;

/// On its way in or out, ms (Lightbox.FLY_MS); BAUDE_LIGHTBOX_FLY_MS in its place, to watch it (a scene's).
pub fn fly_ms() -> u32 {
    std::env::var("BAUDE_LIGHTBOX_FLY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(240)
}
/// Coming out of the middle: this much smaller as it starts to show (ZoomPicture.FROM_MIDDLE).
const FROM_MIDDLE: f32 = 0.08;

/// A rectangle: x, y, width, height.
pub type Rect = (f32, f32, f32, f32);

#[derive(Default)]
pub struct Imp {
    texture: RefCell<Option<gdk::Texture>>,
    /// Where it came from (the image's rect, the part of it in sight), in this widget's coordinates; None: the middle.
    from: Cell<Option<(Rect, Rect)>>,
    /// Where it's going: the image's rect.
    to: Cell<Rect>,
    /// How far, 0 to 1.
    t: Cell<f32>,
}

#[glib::object_subclass]
impl ObjectSubclass for Imp {
    const NAME: &'static str = "BaudeLightboxFlight";
    type Type = Flight;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for Imp {}

fn between(a: Rect, b: Rect, t: f32) -> Rect {
    (a.0 + (b.0 - a.0) * t, a.1 + (b.1 - a.1) * t, a.2 + (b.2 - a.2) * t, a.3 + (b.3 - a.3) * t)
}

impl WidgetImpl for Imp {
    fn snapshot(&self, snapshot: &gtk::Snapshot) {
        let Some(texture) = self.texture.borrow().clone() else { return };
        let (t, to) = (self.t.get(), self.to.get());
        let whole = (0.0, 0.0, self.obj().width() as f32, self.obj().height() as f32);
        let ((x, y, w, h), room, opacity) = match self.from.get() {
            Some((rect, seen)) => (between(rect, to, t), between(seen, whole, t), 1.0),
            None => {
                let k = 1.0 - FROM_MIDDLE * (1.0 - t);
                ((to.0 + to.2 * (1.0 - k) / 2.0, to.1 + to.3 * (1.0 - k) / 2.0, to.2 * k, to.3 * k), whole, t)
            }
        };
        snapshot.push_clip(&graphene::Rect::new(room.0, room.1, room.2.max(0.0), room.3.max(0.0)));
        snapshot.push_opacity(f64::from(opacity));
        // (filtered for how far it's scaled, as a viewer does)
        let k = w / texture.width().max(1) as f32;
        let filter = if k < 1.0 { gsk::ScalingFilter::Trilinear } else { gsk::ScalingFilter::Linear };
        snapshot.append_scaled_texture(&texture, filter, &graphene::Rect::new(x, y, w.max(0.0), h.max(0.0)));
        snapshot.pop();
        snapshot.pop();
    }
}

glib::wrapper! {
    pub struct Flight(ObjectSubclass<Imp>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Flight {
    pub fn new(texture: &gdk::Texture) -> Self {
        let me: Self = glib::Object::new();
        *me.imp().texture.borrow_mut() = Some(texture.clone());
        me.set_can_target(false);
        me.set_hexpand(true);
        me.set_vexpand(true);
        me
    }

    /// This point of its flight: t (0 where it came from, 1 where it's going), from, to (in this widget's coordinates).
    pub fn set(&self, t: f64, from: Option<(Rect, Rect)>, to: Rect) {
        let imp = self.imp();
        imp.t.set(t as f32);
        imp.from.set(from);
        imp.to.set(to);
        self.queue_draw();
    }
}

/// Where a picture sits in `within` (the image's rect as it's painted there, letterboxed in its widget; and the part of
/// it in sight, cut off by what scrolls it), or None if none of it is.
pub fn where_from(widget: &gtk::Widget, within: &gtk::Widget, texture: &gdk::Texture) -> Option<(Rect, Rect)> {
    if !widget.is_mapped() {
        return None;
    }
    let b = widget.compute_bounds(within)?;
    let (x, y, w, h) = (b.x(), b.y(), b.width(), b.height());
    if w <= 0.0 || h <= 0.0 {
        return None;
    }
    let (mut left, mut top, mut right, mut bottom) = (x, y, x + w, y + h);
    let mut around = widget.parent();
    while let Some(a) = around {
        if let Some(ab) = a.compute_bounds(within) {
            left = left.max(ab.x());
            right = right.min(ab.x() + ab.width());
            top = top.max(ab.y());
            bottom = bottom.min(ab.y() + ab.height());
        }
        if &a == within {
            break;
        }
        around = a.parent();
    }
    if right <= left || bottom <= top {
        return None;
    }
    let (iw, ih) = (texture.width().max(1) as f32, texture.height().max(1) as f32);
    let k = (w / iw).min(h / ih);
    Some(((x + (w - iw * k) / 2.0, y + (h - ih * k) / 2.0, iw * k, ih * k), (left, top, right - left, bottom - top)))
}
