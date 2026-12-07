//! What's attached to a box to send, and the strip over it that shows them, each with its × (chatinput.AttachTray,
//! attachment_widget): picked with +, or pasted (a copied image), images and PDFs (client_core::attachments).

use std::{cell::RefCell, rc::Rc};

use client_core::{
    attachments::{Attachment, Kind},
    copy::say,
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4 as gtk;

const THUMB: i32 = 48;

pub struct Tray {
    pub strip: gtk::ScrolledWindow,
    row: gtk::Box,
    items: RefCell<Vec<Attachment>>,
    /// What couldn't be attached, said (a toast).
    note: Box<dyn Fn(&str)>,
}

impl Tray {
    pub fn new(note: impl Fn(&str) + 'static) -> Rc<Self> {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let strip = gtk::ScrolledWindow::builder()
            .child(&row)
            .visible(false)
            .vexpand(false)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        Rc::new(Self {
            strip,
            row,
            items: RefCell::default(),
            note: Box::new(note),
        })
    }

    pub fn blocks(&self) -> Vec<serde_json::Value> {
        client_core::attachments::blocks(&self.items.borrow())
    }

    pub fn is_empty(&self) -> bool {
        self.items.borrow().is_empty()
    }

    pub fn clear(self: &Rc<Self>) {
        self.items.borrow_mut().clear();
        self.redraw();
    }

    pub fn add(self: &Rc<Self>, made: Result<Attachment, String>) {
        match made {
            Ok(a) => {
                self.items.borrow_mut().push(a);
                self.redraw();
            }
            Err(why) => (self.note)(&why),
        }
    }

    fn redraw(self: &Rc<Self>) {
        while let Some(c) = self.row.first_child() {
            self.row.remove(&c);
        }
        let items = self.items.borrow().clone();
        for (i, a) in items.iter().enumerate() {
            self.row.append(&self.chip(i, a));
        }
        self.strip.set_visible(!items.is_empty());
    }

    /// A thumbnail (an image) or icon and name, with its ×.
    fn chip(self: &Rc<Self>, i: usize, a: &Attachment) -> gtk::Box {
        let chip = gtk::Box::builder()
            .spacing(4)
            .valign(gtk::Align::Center)
            .tooltip_text(&a.name)
            .css_classes(["attach-chip"])
            .build();
        let thumb = (a.kind == Kind::Image)
            .then(|| crate::media::still_texture(&a.data, chip.scale_factor()))
            .flatten();
        match thumb {
            Some(tex) => {
                let pic = gtk::Picture::builder()
                    .paintable(&tex)
                    .content_fit(gtk::ContentFit::Cover)
                    .can_shrink(true)
                    .width_request(THUMB)
                    .height_request(THUMB)
                    .css_classes(["attach-thumb"])
                    .build();
                chip.append(&pic);
            }
            None => {
                chip.append(&gtk::Image::from_icon_name(if a.kind == Kind::Pdf {
                    "x-office-document-symbolic"
                } else {
                    "text-x-generic-symbolic"
                }));
                chip.append(
                    &gtk::Label::builder()
                        .label(&a.name)
                        .ellipsize(gtk::pango::EllipsizeMode::Middle)
                        .max_width_chars(22)
                        .build(),
                );
            }
        }
        let remove = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("common.remove", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        let weak = Rc::downgrade(self);
        remove.connect_clicked(move |_| {
            if let Some(tray) = weak.upgrade() {
                if i < tray.items.borrow().len() {
                    tray.items.borrow_mut().remove(i);
                }
                tray.redraw();
            }
        });
        chip.append(&remove);
        chip
    }

    /// Files picked to attach (+).
    pub fn pick(self: &Rc<Self>, window: Option<&gtk::Window>) {
        let dialog = gtk::FileDialog::builder()
            .title(say("attachments.attach_tip", &[]))
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        dialog.open_multiple(window, gio::Cancellable::NONE, move |picked| {
            let (Some(tray), Ok(files)) = (weak.upgrade(), picked) else {
                return;
            };
            for f in files.iter::<gio::File>().flatten() {
                if let Some(path) = f.path() {
                    tray.add(Attachment::from_path(&path));
                }
            }
        });
    }

    /// A copied image pasted in as an attachment; true if there was one (so the text isn't pasted too).
    pub fn paste(self: &Rc<Self>, widget: &impl IsA<gtk::Widget>) -> bool {
        let clipboard = widget.clipboard();
        let images = clipboard.formats().contains_type(gdk::Texture::static_type());
        if !images {
            return false;
        }
        let weak = Rc::downgrade(self);
        clipboard.read_texture_async(gio::Cancellable::NONE, move |got| {
            if let (Some(tray), Ok(Some(tex))) = (weak.upgrade(), got) {
                let bytes = tex.save_to_png_bytes();
                tray.add(Attachment::from_bytes("pasted.png", bytes.to_vec()));
            }
        });
        true
    }
}

/// A picture made of one colour, as PNG bytes (a scene's attachment: scenelib.png_bytes).
pub fn png_bytes(w: i32, h: i32, rgba: u32) -> Vec<u8> {
    let px = rgba.to_be_bytes();
    let data: Vec<u8> = (0..w * h).flat_map(|_| px).collect();
    let tex = gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from(&data), (w * 4) as usize);
    tex.save_to_png_bytes().to_vec()
}
