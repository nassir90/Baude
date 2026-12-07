//! A picture opened large over the window (lightbox.Lightbox): what's behind it dimmed, its name and size at the top
//! with Copy, Open and ×; ← and → (and the side arrows) step through the others in what it's in (an ask's, the
//! gallery's); a click outside it or Esc closes it.

use std::cell::{Cell, RefCell};

use client_core::copy::say;
use gtk::{gdk, gio, glib, prelude::*};
use gtk4 as gtk;

use crate::media::{self, Media, media_of};

pub struct Lightbox {
    pub root: gtk::Box,
    title: gtk::Label,
    info: gtk::Label,
    picture: gtk::Picture,
    prev: gtk::Button,
    next: gtk::Button,
    items: RefCell<Vec<Media>>,
    index: Cell<usize>,
}

thread_local! {
    static SHOWN: RefCell<Option<std::rc::Rc<Lightbox>>> = const { RefCell::new(None) };
}

/// The window's lightbox, made once and put over overlay.
pub fn install(overlay: &gtk::Overlay) {
    let lightbox = std::rc::Rc::new(Lightbox::new());
    overlay.add_overlay(&lightbox.root);
    SHOWN.with(|s| s.replace(Some(lightbox)));
}

/// The large view shown, stepped by (a scene's step).
pub fn step(by: i32) {
    if let Some(l) = SHOWN.with(|s| s.borrow().clone()) {
        l.step(by);
    }
}

/// widget's picture opened large, the others in what it's in to step through.
pub fn open(widget: &gtk::Widget) {
    let Some(lightbox) = SHOWN.with(|s| s.borrow().clone()) else {
        return;
    };
    let mut group = widget.parent();
    while let Some(g) = group.as_ref() {
        if g.has_css_class("image-group") {
            break;
        }
        group = g.parent();
    }
    let source = group.unwrap_or_else(|| widget.root().map_or_else(|| widget.clone(), |r| r.upcast()));
    let mut found: Vec<gtk::Widget> = vec![];
    walk(&source, &mut found);
    if !found.contains(widget) {
        found.push(widget.clone());
    }
    let mut items: Vec<(Media, gtk::Widget)> = vec![];
    for w in found {
        let Some(m) = media_of(&w) else { continue };
        match items.iter().position(|(x, _)| x.key == m.key) {
            Some(at) if &w == widget => items[at] = (m, w),
            Some(_) => {}
            None => items.push((m, w)),
        }
    }
    let index = items.iter().position(|(_, w)| w == widget).unwrap_or(0);
    lightbox.items.replace(items.into_iter().map(|(m, _)| m).collect());
    lightbox.index.set(index);
    lightbox.show_current();
    lightbox.root.set_visible(true);
    lightbox.root.grab_focus();
}

fn walk(widget: &gtk::Widget, out: &mut Vec<gtk::Widget>) {
    if widget.is::<gtk::Picture>() && media_of(widget).is_some() {
        out.push(widget.clone());
    }
    let mut child = widget.first_child();
    while let Some(c) = child {
        walk(&c, out);
        child = c.next_sibling();
    }
}

impl Lightbox {
    fn new() -> Self {
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .visible(false)
            .focusable(true)
            .css_classes(["lightbox"])
            .build();
        let bar = gtk::Box::builder()
            .spacing(8)
            .margin_start(16)
            .margin_end(12)
            .margin_top(10)
            .margin_bottom(6)
            .build();
        let title = gtk::Label::builder()
            .xalign(0.0)
            .hexpand(true)
            .ellipsize(gtk::pango::EllipsizeMode::Middle)
            .css_classes(["heading"])
            .build();
        let info = gtk::Label::builder().css_classes(["dim-label"]).build();
        bar.append(&title);
        bar.append(&info);
        let copy = gtk::Button::builder()
            .label(say("common.copy", &[]))
            .tooltip_text(say("images.copy_image", &[]))
            .build();
        let open = gtk::Button::builder()
            .label(say("common.open", &[]))
            .tooltip_text(say("images.open_with_the_default_app", &[]))
            .build();
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("images.close", &[]))
            .css_classes(["circular"])
            .build();
        bar.append(&copy);
        bar.append(&open);
        bar.append(&close);
        root.append(&gtk::WindowHandle::builder().child(&bar).build());
        let stage = gtk::Overlay::builder()
            .vexpand(true)
            .hexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .build();
        let picture = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(gtk::ContentFit::ScaleDown)
            .margin_start(56)
            .margin_end(56)
            .margin_bottom(40)
            .margin_top(8)
            .build();
        stage.set_child(Some(&picture));
        let arrow = |icon: &str, align| {
            gtk::Button::builder()
                .icon_name(icon)
                .halign(align)
                .valign(gtk::Align::Center)
                .margin_start(10)
                .margin_end(10)
                .css_classes(["circular", "osd", "lightbox-arrow"])
                .build()
        };
        let prev = arrow("go-previous-symbolic", gtk::Align::Start);
        let next = arrow("go-next-symbolic", gtk::Align::End);
        stage.add_overlay(&prev);
        stage.add_overlay(&next);
        root.append(&stage);
        let lightbox = Self {
            root,
            title,
            info,
            picture,
            prev,
            next,
            items: RefCell::default(),
            index: Cell::new(0),
        };
        lightbox.wire(&copy, &open, &close, &stage);
        lightbox
    }

    fn wire(&self, copy: &gtk::Button, open: &gtk::Button, close: &gtk::Button, stage: &gtk::Overlay) {
        let me = || SHOWN.with(|s| s.borrow().clone());
        close.connect_clicked(move |_| {
            if let Some(l) = me() {
                l.close();
            }
        });
        self.prev.connect_clicked(move |_| {
            if let Some(l) = me() {
                l.step(-1);
            }
        });
        self.next.connect_clicked(move |_| {
            if let Some(l) = me() {
                l.step(1);
            }
        });
        copy.connect_clicked(move |button| {
            let Some(l) = me() else { return };
            if let Some(tex) = l.picture.paintable().and_downcast::<gdk::Texture>() {
                button.clipboard().set_texture(&tex);
            }
        });
        open.connect_clicked(move |button| {
            let Some(l) = me() else { return };
            let Some(m) = l.current() else { return };
            let ext = match m.mime.as_str() {
                "image/jpeg" => "jpg",
                "image/gif" => "gif",
                "image/webp" => "webp",
                "video/mp4" => "mp4",
                _ => "png",
            };
            let path = std::env::temp_dir().join(format!("baude-picture-{:x}.{ext}", m.bytes.len()));
            if std::fs::write(&path, m.bytes.as_slice()).is_ok() {
                let window = button.root().and_downcast::<gtk::Window>();
                gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(
                    window.as_ref(),
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
        });
        // (a click outside the picture: closed)
        let click = gtk::GestureClick::new();
        click.connect_released(move |gesture, _, x, y| {
            let Some(l) = me() else { return };
            let Some(stage) = gesture.widget() else { return };
            let inside = stage
                .compute_point(&l.picture, &gtk::graphene::Point::new(x as f32, y as f32))
                .is_some_and(|p| l.picture.contains(p.x() as f64, p.y() as f64));
            if !inside {
                l.close();
            }
        });
        stage.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(l) = me() else {
                return glib::Propagation::Proceed;
            };
            match key {
                gdk::Key::Escape => l.close(),
                gdk::Key::Left => l.step(-1),
                gdk::Key::Right => l.step(1),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.root.add_controller(keys);
        // (what's behind it dimmed: inbox.css's .lightbox-shaded, SHADE)
        self.root.add_css_class("lightbox-shaded");
    }

    fn current(&self) -> Option<Media> {
        self.items.borrow().get(self.index.get()).cloned()
    }

    fn show_current(&self) {
        let Some(m) = self.current() else { return };
        self.title.set_label(&m.alt);
        let n = self.items.borrow().len();
        self.prev.set_visible(n > 1);
        self.next.set_visible(n > 1);
        if media::is_video(&m.mime) {
            let stream = gio::MemoryInputStream::from_bytes(&glib::Bytes::from(m.bytes.as_slice()));
            let file = gtk::MediaFile::for_input_stream(&stream);
            file.set_muted(true);
            file.set_loop(true);
            file.play();
            self.picture.set_paintable(Some(&file));
            self.info.set_label(&format_bytes(m.bytes.len()));
            return;
        }
        match gdk::Texture::from_bytes(&glib::Bytes::from(m.bytes.as_slice())) {
            Ok(tex) => {
                self.info.set_label(&format!(
                    "{}×{} · {}",
                    tex.width(),
                    tex.height(),
                    format_bytes(m.bytes.len())
                ));
                self.picture.set_paintable(Some(&tex));
            }
            Err(_) => self.picture.set_paintable(gdk::Paintable::NONE),
        }
    }

    fn step(&self, by: i32) {
        let n = self.items.borrow().len() as i32;
        if n < 2 {
            return;
        }
        self.index.set((self.index.get() as i32 + by).rem_euclid(n) as usize);
        self.show_current();
    }

    fn close(&self) {
        self.root.set_visible(false);
        self.picture.set_paintable(gdk::Paintable::NONE);
        self.items.borrow_mut().clear();
    }
}

/// A picture's size in bytes as a person reads it (wording.format_bytes, its "image" style).
fn format_bytes(n: usize) -> String {
    let v = n as f64;
    if v >= (1u64 << 20) as f64 {
        say("images.size_mb", &[("mb", format!("{:.1}", v / (1u64 << 20) as f64).into())])
    } else {
        say("images.size_kb", &[("kb", format!("{:.0}", v / 1024.).into())])
    }
}
