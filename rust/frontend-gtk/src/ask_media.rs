//! An Inbox ask's pictures in its card (inboxview.WidePicture, PicturePart, Previews, picture_button, show_media): a
//! picture between paragraphs as wide as the text and as tall as its shape (at most TALLEST of the window), a picture
//! button's over its label, a cut ask's taste of them in a row by its Show more (a button's numbered, "+n" on the
//! last); a GIF's frames advanced, an MP4 played without sound, looping; each fetched from its host once
//! (inbox_picture) and opened large on a click, the large view stepping through the ask's pictures.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    sync::Arc,
};

use client_core::{
    ask_card::{self, Media, PICTURE_TALL, PICTURES_KEPT, Shown, TALLEST, TALLEST_LEAST},
    copy::say,
    transcript::Picture,
};
use gtk::{gdk, gio, glib, prelude::*, subclass::prelude::ObjectSubclassIsExt};
use gtk4 as gtk;

use crate::{app::Shell, transcript::Ctx};

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk::{glib, prelude::*, subclass::prelude::*};
    use gtk4 as gtk;

    /// A picture at a shape of its own: Wide (as wide as the room, as tall as its shape, TALLEST of its window at
    /// most), Part (a picture button's: as wide as it, PICTURE_TALL times that at most).
    #[derive(Default)]
    pub struct Shaped {
        pub shape: Cell<(f32, f32)>,
        pub part: Cell<bool>,
        /// A preview's: this size exactly.
        pub fixed: Cell<Option<(i32, i32)>>,
        pub child: RefCell<Option<gtk::Picture>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Shaped {
        const NAME: &'static str = "BaudeAskPicture";
        type Type = super::Shaped;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Shaped {
        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
        }
    }

    impl WidgetImpl for Shaped {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            if let Some((w, h)) = self.fixed.get() {
                let n = if orientation == gtk::Orientation::Horizontal { w } else { h };
                return (n, n, -1, -1);
            }
            let (w, h) = self.shape.get();
            let obj = self.obj();
            let tallest = {
                let root_h = obj.root().map_or(800, |r| r.height()).max(1);
                (client_core::ask_card::TALLEST_LEAST).max((root_h as f32 * client_core::ask_card::TALLEST).round())
            };
            if self.part.get() {
                if orientation == gtk::Orientation::Horizontal {
                    return (0, w as i32, -1, -1);
                }
                let width = if for_size > 0 { for_size as f32 } else { w };
                let n = (width * (h / w).min(client_core::ask_card::PICTURE_TALL)).round() as i32;
                return (n, n, -1, -1);
            }
            if orientation == gtk::Orientation::Horizontal {
                return (0, ((tallest * w / h).round() as i32).max(1), -1, -1);
            }
            let width = if for_size > 0 { for_size as f32 } else { w };
            let n = ((width * h / w).round()).min(tallest) as i32;
            (n, n, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            if let Some(c) = self.child.borrow().as_ref() {
                c.allocate(width, height, baseline, None);
            }
        }
    }
}

mod grid {
    use std::cell::{Cell, RefCell};

    use gtk::{glib, prelude::*, subclass::prelude::*};
    use gtk4 as gtk;

    /// An ask's picture buttons, as many to a row as fit `least` wide each (`most` at most), each as wide as the row
    /// shares out, a row as tall as its tallest: a picture button wraps as a whole (PictureGrid).
    #[derive(Default)]
    pub struct PictureGrid {
        pub least: Cell<f32>,
        pub most: Cell<usize>,
        pub gap: Cell<f32>,
        pub kids: RefCell<Vec<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PictureGrid {
        const NAME: &'static str = "BaudeAskPictureGrid";
        type Type = super::PictureGrid;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for PictureGrid {
        fn dispose(&self) {
            for k in self.kids.take() {
                k.unparent();
            }
        }
    }

    impl PictureGrid {
        /// (columns, each one's width, and its rows: their kids and height) at this width.
        fn rows(&self, width: f32) -> (f32, Vec<(Vec<gtk::Widget>, i32)>) {
            let (n, w) = client_core::ask_card::grid_cells(width, self.least.get(), self.most.get(), self.gap.get());
            let kids = self.kids.borrow();
            let rows = kids
                .chunks(n)
                .map(|row| {
                    let h = row.iter().map(|k| k.measure(gtk::Orientation::Vertical, w as i32).1).max().unwrap_or(0);
                    (row.to_vec(), h)
                })
                .collect();
            (w, rows)
        }
    }

    impl WidgetImpl for PictureGrid {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let (least, most, gap) = (self.least.get(), self.most.get(), self.gap.get());
            if orientation == gtk::Orientation::Horizontal {
                let min = self.kids.borrow().iter().map(|k| k.measure(orientation, -1).0).max().unwrap_or(0);
                return (min, (least * most as f32 + gap * (most as f32 - 1.)) as i32, -1, -1);
            }
            let width = if for_size > 0 { for_size as f32 } else { least * most as f32 };
            let (_, rows) = self.rows(width);
            let h = rows.iter().map(|r| r.1).sum::<i32>() + gap as i32 * (rows.len() as i32 - 1).max(0);
            (h, h, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let gap = self.gap.get() as i32;
            let (w, rows) = self.rows(width as f32);
            let w = w as i32;
            let mut y = 0;
            for (row, h) in rows {
                for (c, k) in row.iter().enumerate() {
                    k.size_allocate(&gtk::Allocation::new(c as i32 * (w + gap), y, w, h), -1);
                }
                y += h + gap;
            }
        }
    }
}

glib::wrapper! {
    pub struct PictureGrid(ObjectSubclass<grid::PictureGrid>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl PictureGrid {
    pub fn new(least: f32, most: usize, gap: f32) -> Self {
        let g: Self = glib::Object::new();
        g.imp().least.set(least);
        g.imp().most.set(most);
        g.imp().gap.set(gap);
        g.set_hexpand(true);
        g
    }

    pub fn append(&self, child: &impl IsA<gtk::Widget>) {
        child.set_parent(self);
        self.imp().kids.borrow_mut().push(child.clone().upcast());
    }

    pub fn is_empty(&self) -> bool {
        self.imp().kids.borrow().is_empty()
    }
}

glib::wrapper! {
    pub struct Shaped(ObjectSubclass<imp::Shaped>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Shaped {
    fn new(media: &Media, part: bool) -> Self {
        let s: Self = glib::Object::new();
        s.imp().shape.set((media.width.max(1) as f32, media.height.max(1) as f32));
        s.imp().part.set(part);
        let pic = gtk::Picture::builder()
            .can_shrink(true)
            .content_fit(if part { gtk::ContentFit::Contain } else { gtk::ContentFit::Fill })
            .alternative_text(&media.alt)
            .build();
        pic.set_parent(&s);
        s.imp().child.replace(Some(pic));
        s.set_overflow(gtk::Overflow::Hidden);
        s.add_css_class("ask-picture");
        if !part {
            s.set_hexpand(true);
            s.set_halign(gtk::Align::Start);
        }
        s
    }

    fn picture(&self) -> gtk::Picture {
        self.imp().child.borrow().clone().expect("its picture")
    }
}

thread_local! {
    /// Each ask's picture buttons' grid and their plain twins (shown in the grid's place while it's tasting).
    static SWAPS: RefCell<HashMap<String, Vec<(glib::WeakRef<gtk::Widget>, bool)>>> = RefCell::new(HashMap::new());
    /// Pictures' bytes by (host, ask, version, name), the latest PICTURES_KEPT; and what's waiting on a fetch.
    static KEPT: RefCell<Vec<((String, String, i64, String), Arc<[u8]>)>> = const { RefCell::new(Vec::new()) };
    static WAITING: RefCell<HashMap<(String, String, i64, String), Vec<Box<dyn FnOnce(Option<Arc<[u8]>>)>>>> =
        RefCell::new(HashMap::new());
}

/// One of an ask's pictures' bytes, fetched from its host once (inboxview.picture).
pub fn fetch(shell: &Shell, host: &str, ask: &str, media: &Media, then: Box<dyn FnOnce(Option<Arc<[u8]>>)>) {
    let key = (host.to_owned(), ask.to_owned(), media.version, media.name.clone());
    if let Some(data) = KEPT.with_borrow(|k| k.iter().find(|(k, _)| *k == key).map(|(_, d)| Arc::clone(d))) {
        return then(Some(data));
    }
    let first = WAITING.with_borrow_mut(|w| {
        let list = w.entry(key.clone()).or_default();
        list.push(then);
        list.len() == 1
    });
    if !first {
        return;
    }
    let Some(client) = shell.network.client(host) else {
        for f in WAITING.with_borrow_mut(|w| w.remove(&key)).unwrap_or_default() {
            f(None);
        }
        return;
    };
    let (ask, m) = (ask.to_owned(), media.clone());
    let task = tokio::spawn(async move { ask_card::picture(&client, &ask, &m).await });
    glib::spawn_future_local(async move {
        let data: Option<Arc<[u8]>> = task.await.ok().flatten().map(Into::into);
        if let Some(d) = &data {
            KEPT.with_borrow_mut(|k| {
                k.push((key.clone(), Arc::clone(d)));
                if k.len() > PICTURES_KEPT {
                    k.remove(0);
                }
            });
        }
        for f in WAITING.with_borrow_mut(|w| w.remove(&key)).unwrap_or_default() {
            f(data.clone());
        }
    });
}

/// Bytes shown in a picture (show_media): an MP4 played without sound, looping; a GIF's frames advanced; else still.
fn show(pic: &gtk::Picture, data: &[u8], media: &Media) {
    if media.video() {
        // (GTK's media plays a file: the bytes written to one of its own, gone with the stream)
        let Ok((file, _)) = gio::File::new_tmp(Some("baude-ask-XXXXXX.mp4")) else { return };
        if file.replace_contents(data, None, false, gio::FileCreateFlags::NONE, gio::Cancellable::NONE).is_err() {
            return;
        }
        let stream = gtk::MediaFile::for_file(&file);
        stream.set_muted(true);
        stream.set_loop(true);
        stream.play();
        pic.set_paintable(Some(&stream));
        let weak = pic.downgrade();
        pic.connect_unrealize(move |_| {
            let _ = file.delete(gio::Cancellable::NONE);
            if let Some(p) = weak.upgrade() {
                p.set_paintable(None::<&gdk::Paintable>);
            }
        });
        return;
    }
    if media.gif() {
        let loader = gtk::gdk_pixbuf::PixbufLoader::with_type("gif");
        if let Ok(loader) = loader
            && loader.write(data).is_ok()
            && loader.close().is_ok()
            && let Some(anim) = loader.animation()
        {
            let frames = anim.iter(None);
            pic.set_paintable(Some(&gdk::Texture::for_pixbuf(&frames.pixbuf())));
            if !anim.is_static_image() {
                let weak = pic.downgrade();
                let frames = Rc::new(frames);
                fn next(weak: glib::WeakRef<gtk::Picture>, frames: Rc<gtk::gdk_pixbuf::PixbufAnimationIter>) {
                    let delay = frames.delay_time().map_or(100, |d| d.as_millis().max(20) as u64);
                    glib::timeout_add_local_once(std::time::Duration::from_millis(delay), move || {
                        let Some(pic) = weak.upgrade() else { return };
                        if !pic.is_mapped() && pic.root().is_none() {
                            return;
                        }
                        frames.advance(std::time::SystemTime::now());
                        pic.set_paintable(Some(&gdk::Texture::for_pixbuf(&frames.pixbuf())));
                        next(weak, frames);
                    });
                }
                next(weak, frames);
            }
            return;
        }
    }
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    let key = format!("ask:{}:{:x}", media.name, h.finish());
    if let Some(texture) = crate::transcript::still_texture(&key, data)
        .or_else(|| gdk::Texture::from_bytes(&glib::Bytes::from(data)).ok())
    {
        pic.set_paintable(Some(&texture));
    }
}

/// A picture of an ask's in a widget, its bytes put in once they come; a click opens the ask's pictures large there.
fn media_widget(shown: &Shown, media: &Media, pic: &gtk::Picture, ctx: &Ctx) {
    let weak = pic.downgrade();
    let m = media.clone();
    ctx.actions.ask_picture(
        &shown.host,
        &shown.ask.id,
        media,
        Box::new(move |data| {
            if let (Some(pic), Some(data)) = (weak.upgrade(), data) {
                show(&pic, &data, &m);
            }
        }),
    );
    let click = gtk::GestureClick::new();
    let (actions, shown, name) = (Rc::clone(&ctx.actions), shown.clone(), media.name.clone());
    let from = pic.downgrade();
    click.connect_released(move |g, _, _, _| {
        g.set_state(gtk::EventSequenceState::Claimed);
        let Some(from) = from.upgrade() else { return };
        open_large(&actions, &shown, &name, from.upcast_ref());
    });
    pic.add_controller(click);
    pic.set_cursor_from_name(Some("pointer"));
}

/// The ask's pictures (its still ones: the large view shows pictures) opened large at the one clicked (Lightbox.open).
fn open_large(actions: &Rc<dyn crate::transcript::Actions>, shown: &Shown, name: &str, from: &gtk::Widget) {
    let all: Vec<Media> = shown.all_media().into_iter().filter(|m| !m.video()).collect();
    let got: Rc<RefCell<Vec<Option<Picture>>>> = Rc::new(RefCell::new(vec![None; all.len()]));
    let left = Rc::new(Cell::new(all.len()));
    let at = all.iter().position(|m| m.name == name).unwrap_or(0);
    let from = from.downgrade();
    for (i, m) in all.iter().enumerate() {
        let (got, left, actions2, from, mime) = (Rc::clone(&got), Rc::clone(&left), Rc::clone(actions), from.clone(), m.mime.clone());
        actions.ask_picture(
            &shown.host,
            &shown.ask.id,
            m,
            Box::new(move |data| {
                got.borrow_mut()[i] = data.map(|d| Picture { data: d, path: None, media_type: Some(mime) });
                left.set(left.get() - 1);
                if left.get() == 0 {
                    let pictures: Vec<Picture> = got.borrow_mut().drain(..).flatten().collect();
                    if let Some(w) = from.upgrade() {
                        actions2.view_images(pictures, at, &w);
                    }
                }
            }),
        );
    }
}

/// A picture between paragraphs.
pub fn wide(shown: &Shown, media: &Media, ctx: &Ctx) -> gtk::Widget {
    let s = Shaped::new(media, false);
    media_widget(shown, media, &s.picture(), ctx);
    s.upcast()
}

/// A picture button: its picture over a button with its label (picture_button). (the whole, and that button)
pub fn picture_button(shown: &Shown, media: &Media, label: &str) -> (gtk::Box, gtk::Button, Shaped) {
    let s = Shaped::new(media, true);
    let frame = gtk::Overlay::builder().child(&s).overflow(gtk::Overflow::Hidden).css_classes(["ask-picture-frame"]).build();
    let text = gtk::Label::builder().label(label).wrap(true).justify(gtk::Justification::Center).wrap_mode(gtk::pango::WrapMode::WordChar).build();
    let button = gtk::Button::builder().child(&text).css_classes(["picture-press"]).build();
    let unit = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).valign(gtk::Align::Start).build();
    unit.append(&frame);
    unit.append(&button);
    let _ = shown;
    (unit, button, s)
}

/// A picture button's picture fetched and made to open large.
pub fn fill_button(shown: &Shown, media: &Media, s: &Shaped, ctx: &Ctx) {
    media_widget(shown, media, &s.picture(), ctx);
}

/// A cut ask's taste of its pictures in a row, its Show more at the row's end (Previews).
pub fn previews(shown: &Shown, show: &gtk::Button, ctx: &Ctx) -> gtk::Widget {
    let row = gtk::Box::builder().spacing(8).hexpand(true).build();
    let numbers = shown.numbers();
    let all = shown.previews();
    let (strip, more) = ask_card::preview_strip(&all);
    let last = strip.len().saturating_sub(1);
    for (i, (media, width)) in strip.iter().enumerate() {
        let shaped = Shaped::new(media, true);
        shaped.imp().fixed.set(Some((*width as i32, ask_card::PREVIEW_TALL as i32)));
        shaped.remove_css_class("ask-picture");
        let pic = shaped.picture();
        pic.set_content_fit(gtk::ContentFit::Cover);
        let frame = gtk::Overlay::builder().child(&shaped).valign(gtk::Align::Center).overflow(gtk::Overflow::Hidden).css_classes(["ask-preview"]).build();
        if let Some(n) = numbers.get(&media.name) {
            let badge = gtk::Label::builder()
                .label(n.to_string())
                .css_classes(["ask-number"])
                .halign(gtk::Align::Start)
                .valign(gtk::Align::Start)
                .margin_start(5)
                .margin_top(5)
                .width_chars(1)
                .xalign(0.5)
                .can_target(false)
                .build();
            frame.add_overlay(&badge);
        }
        if i == last && more > 0 {
            frame.add_overlay(
                &gtk::Label::builder()
                    .label(say("git.added", &[("n", more.into())]))
                    .css_classes(["ask-preview-more"])
                    .can_target(false)
                    .build(),
            );
        }
        media_widget(shown, media, &pic, ctx);
        row.append(&frame);
    }
    show.set_valign(gtk::Align::Center);
    row.append(show);
    row.upcast()
}

/// An ask's picture grid (twin: false) or a picture button's plain twin (true), swapped as it's tasting or not.
pub fn swapped(ask: &str, w: &impl IsA<gtk::Widget>, twin: bool, tasting: bool) {
    w.set_visible(twin == tasting);
    SWAPS.with_borrow_mut(|s| {
        let all = s.entry(ask.to_owned()).or_default();
        all.retain(|(w, _)| w.upgrade().is_some());
        all.push((w.upcast_ref::<gtk::Widget>().downgrade(), twin));
    });
}

/// Its picture buttons as they are (show_pictures): tasting, their pictures out, each a plain button with the rest.
pub fn show_pictures(ask: &str, tasting: bool) {
    SWAPS.with_borrow(|s| {
        for (w, twin) in s.get(ask).into_iter().flatten() {
            if let Some(w) = w.upgrade() {
                w.set_visible(*twin == tasting);
            }
        }
    });
}

/// A number's round badge (number_badge): what ties a preview to its button.
pub fn number_badge(n: usize) -> gtk::Label {
    gtk::Label::builder()
        .label(n.to_string())
        .css_classes(["ask-number"])
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Start)
        .width_chars(1)
        .xalign(0.5)
        .build()
}

// (sizes the picture widgets read: kept here so the measures and the model agree)
const _: (f32, f32, f32) = (TALLEST, TALLEST_LEAST, PICTURE_TALL);
