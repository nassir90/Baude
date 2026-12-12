//! A picture sized to the room it's given: as wide as that at most, as tall as `max_height` at most, its shape kept,
//! never larger than it is (chatcards' image sizing). A gtk::Picture alone asks for its own width (a wide screenshot:
//! thousands of px) or, given a width to keep its shape, pushes the card it's in off the side of the window.
use std::cell::{Cell, RefCell};

use gtk::{glib, prelude::*, subclass::prelude::*};
use gtk4 as gtk;

#[derive(Default)]
pub struct Imp {
    picture: RefCell<Option<gtk::Picture>>,
    /// The picture's own size, px.
    size: Cell<(i32, i32)>,
    max_height: Cell<i32>,
}

#[glib::object_subclass]
impl ObjectSubclass for Imp {
    const NAME: &'static str = "BaudeFitPicture";
    type Type = FitPicture;
    type ParentType = gtk::Widget;
}

impl ObjectImpl for Imp {
    fn dispose(&self) {
        if let Some(picture) = self.picture.borrow_mut().take() {
            picture.unparent();
        }
    }
}

impl Imp {
    /// Its size given `width` px across (any width: None): its shape kept, no taller than max_height, no bigger than
    /// it is.
    fn fit(&self, width: Option<i32>) -> (i32, i32) {
        let (w, h) = self.size.get();
        let (w, h) = (w.max(1) as f64, h.max(1) as f64);
        let mut scale = (self.max_height.get() as f64 / h).min(1.0);
        if let Some(width) = width {
            scale = scale.min(width.max(0) as f64 / w);
        }
        ((w * scale).round() as i32, (h * scale).round() as i32)
    }
}

impl WidgetImpl for Imp {
    fn request_mode(&self) -> gtk::SizeRequestMode {
        gtk::SizeRequestMode::HeightForWidth
    }

    fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
        match orientation {
            // (any width down to none: it shrinks to what it's given)
            gtk::Orientation::Horizontal => (0, self.fit(None).0, -1, -1),
            // (given a width, its height there; not given one, none at least, its own at most: it may be given any width)
            _ if for_size >= 0 => {
                let h = self.fit(Some(for_size)).1;
                (h, h, -1, -1)
            }
            _ => (0, self.fit(None).1, -1, -1),
        }
    }

    fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
        if let Some(picture) = self.picture.borrow().as_ref() {
            // (at its start, its own shape: not centred in room wider than it)
            let (w, h) = self.fit(Some(width));
            let h = h.min(height);
            let w = if self.size.get().1 > 0 { w.min((h as f64 * self.size.get().0 as f64 / self.size.get().1 as f64).round() as i32) } else { w };
            picture.allocate(w, h, baseline, None);
        }
    }

    fn snapshot(&self, snapshot: &gtk::Snapshot) {
        if let Some(picture) = self.picture.borrow().as_ref() {
            self.obj().snapshot_child(picture, snapshot);
        }
    }
}

glib::wrapper! {
    pub struct FitPicture(ObjectSubclass<Imp>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl FitPicture {
    pub fn new(texture: &gtk::gdk::Texture, max_height: i32) -> Self {
        let me = Self::sized((texture.width(), texture.height()), max_height);
        me.set_texture(texture);
        me
    }

    /// One of size (the picture's own, from its header) whose pixels come later (set_texture): laid out as it'll be.
    pub fn sized(size: (i32, i32), max_height: i32) -> Self {
        let me: Self = glib::Object::new();
        let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).build();
        picture.set_parent(&me);
        *me.imp().picture.borrow_mut() = Some(picture);
        me.imp().size.set(size);
        me.imp().max_height.set(max_height);
        // (its own width, or the room's if less: the room beside a narrow one not its to click)
        me.set_halign(gtk::Align::Start);
        me
    }

    /// Its pixels (decoded at the size it's shown at, or the file's own): its size stays the picture's own.
    pub fn set_texture(&self, texture: &gtk::gdk::Texture) {
        if let Some(picture) = self.imp().picture.borrow().as_ref() {
            picture.set_paintable(Some(texture));
        }
    }
}
