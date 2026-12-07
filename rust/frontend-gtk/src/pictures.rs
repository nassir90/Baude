//! An ask's pictures as the Inbox draws them (inboxview's WidePicture, SizedPicture, PicturePart, PictureGrid, Cut,
//! Previews), and a picture drawn once its bytes come from its host (client_core::pictures: wanted here, drawn as the
//! cache ticks).

use std::{cell::RefCell, rc::Rc, sync::Arc};

use client_core::{
    copy::say,
    inbox::{self, PICTURE_TALL, PREVIEW_SHAPES, PREVIEW_TALL, PREVIEWS, PREVIEWS_PORTRAIT},
    pictures::PictureKey,
    wire::types::InboxPicture as PictureMeta,
};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

use crate::{
    app::Shell,
    layout::{Layout, place, size},
    media::{self, Media},
};

/// A picture between paragraphs: its window's height this much at most, TALLEST_LEAST px at least.
const TALLEST: f64 = 0.55;
const TALLEST_LEAST: i32 = 280;

enum Target {
    /// A picture widget, drawn as media (clickable, to open large).
    Picture {
        picture: glib::WeakRef<gtk::Picture>,
        mime: String,
        alt: String,
        media_key: String,
    },
    /// A Bot's face: its picture in place of its initials.
    Avatar(glib::WeakRef<libadwaita::Avatar>),
}

struct Wanted {
    key: PictureKey,
    target: Target,
}

impl Wanted {
    fn gone(&self) -> bool {
        match &self.target {
            Target::Picture { picture, .. } => picture.upgrade().is_none(),
            Target::Avatar(avatar) => avatar.upgrade().is_none(),
        }
    }

    fn draw(&self, bytes: Arc<Vec<u8>>) {
        match &self.target {
            Target::Picture {
                picture,
                mime,
                alt,
                media_key,
            } => {
                if let Some(picture) = picture.upgrade() {
                    media::show(
                        &picture,
                        Media {
                            bytes,
                            mime: mime.clone(),
                            alt: alt.clone(),
                            key: media_key.clone(),
                        },
                    );
                }
            }
            Target::Avatar(avatar) => {
                if let Some(avatar) = avatar.upgrade()
                    && let Some(tex) = media::still_texture(&bytes, avatar.scale_factor())
                {
                    avatar.set_custom_image(Some(&tex));
                }
            }
        }
    }
}

thread_local! {
    static WANTED: RefCell<Vec<Wanted>> = RefCell::default();
}

fn wanted(shell: &Rc<Shell>, wanted: Wanted) {
    match shell.picture(&wanted.key) {
        Some(bytes) => wanted.draw(bytes),
        None => WANTED.with(|w| w.borrow_mut().push(wanted)),
    }
}

/// picture shows the ask picture key once its bytes are here (now, if they are).
pub fn want(shell: &Rc<Shell>, key: PictureKey, picture: &gtk::Picture, meta: &PictureMeta, alt: &str) {
    let media_key = match &key {
        PictureKey::Ask { ask, name, .. } => format!("{}/{}/{name}", ask.host, ask.id),
        PictureKey::Bot { chat, .. } => format!("bot/{}/{}", chat.host, chat.id),
    };
    let target = Target::Picture {
        picture: picture.downgrade(),
        mime: meta.mime.clone(),
        alt: alt.to_owned(),
        media_key,
    };
    wanted(shell, Wanted { key, target });
}

/// A Bot's face drawn with its picture once it's here (its initials till then).
pub fn want_face(shell: &Rc<Shell>, key: PictureKey, avatar: &libadwaita::Avatar) {
    wanted(
        shell,
        Wanted {
            key,
            target: Target::Avatar(avatar.downgrade()),
        },
    );
}

/// The pictures come since drawn where they're wanted (those whose widget's gone, let go of).
pub fn came(shell: &Rc<Shell>) {
    let waiting: Vec<Wanted> = WANTED.with(|w| std::mem::take(&mut *w.borrow_mut()));
    let mut still = vec![];
    for wanted in waiting {
        if wanted.gone() {
            continue;
        }
        match shell.picture(&wanted.key) {
            Some(bytes) => wanted.draw(bytes),
            None => still.push(wanted),
        }
    }
    WANTED.with(|w| w.borrow_mut().extend(still));
}

fn shape(meta: &PictureMeta) -> (i32, i32) {
    let w = inbox::flat(&meta.width).copied().unwrap_or(0) as i32;
    let h = inbox::flat(&meta.height).copied().unwrap_or(0) as i32;
    if inbox::is_video(&meta.mime) && (w == 0 || h == 0) {
        return (16, 9);
    }
    (if w > 0 { w } else { 4 }, if h > 0 { h } else { 3 })
}

fn picture(alt: &str, fit: gtk::ContentFit) -> gtk::Picture {
    gtk::Picture::builder()
        .can_shrink(true)
        .content_fit(fit)
        .alternative_text(alt)
        .overflow(gtk::Overflow::Hidden)
        .hexpand(true)
        .build()
}

/// A picture between paragraphs: as wide as the text, its height as its shape has it (TALLEST of its window's height at
/// most), rounded. (The holder, and its picture.)
pub fn wide(meta: &PictureMeta, alt: &str) -> (Layout, gtk::Picture) {
    let pic = picture(alt, gtk::ContentFit::Fill);
    pic.add_css_class("ask-picture");
    let (w, h) = shape(meta);
    let tallest = |layout: &Layout| {
        let h = layout.root().map_or(0, |r| r.height());
        TALLEST_LEAST.max(((if h > 0 { h } else { 800 }) as f64 * TALLEST).round() as i32)
    };
    let layout = Layout::new(
        move |layout, orientation, for_size| {
            if orientation == gtk::Orientation::Horizontal {
                return (0, ((tallest(layout) * w) as f64 / h as f64).round().max(1.) as i32);
            }
            let width = if for_size > 0 { for_size } else { w };
            let n = ((width * h) as f64 / w as f64).round() as i32;
            let n = n.min(tallest(layout));
            // (no width said: none needed, so a height asked of it before its width is known isn't less than its
            // least, which left it placed with no width, and not drawn)
            (if for_size > 0 { n } else { 0 }, n)
        },
        |layout, width, height| {
            for child in layout.children() {
                place(&child, 0, 0, width, height);
            }
        },
    );
    layout.set_halign(gtk::Align::Start);
    layout.set_hexpand(true);
    layout.add(&pic);
    (layout, pic)
}

/// A picture at a size of its own (a table cell's), its longest side edge at most.
pub fn sized(meta: &PictureMeta, edge: i32, alt: &str) -> gtk::Picture {
    let (w, h) = shape(meta);
    let scale = (edge as f64 / w.max(h) as f64).min(1.);
    let pic = picture(alt, gtk::ContentFit::Contain);
    pic.set_hexpand(false);
    pic.set_halign(gtk::Align::Start);
    pic.set_valign(gtk::Align::Start);
    pic.add_css_class("ask-picture");
    pic.set_size_request((w as f64 * scale).round() as i32, (h as f64 * scale).round() as i32);
    pic
}

/// A picture button's picture: as wide as its button, its height as its shape has it (PICTURE_TALL times its width at
/// most, shown whole in that).
pub fn part(meta: &PictureMeta, alt: &str) -> (Layout, gtk::Picture) {
    let pic = picture(alt, gtk::ContentFit::Contain);
    pic.add_css_class("ask-picture");
    let (w, h) = shape(meta);
    let tall = (h as f64 / w as f64).min(PICTURE_TALL as f64);
    let layout = Layout::new(
        move |_, orientation, for_size| {
            if orientation == gtk::Orientation::Horizontal {
                return (0, w);
            }
            let n = ((if for_size > 0 { for_size } else { w }) as f64 * tall).round() as i32;
            (n, n)
        },
        |layout, width, height| {
            for child in layout.children() {
                place(&child, 0, 0, width, height);
            }
        },
    );
    layout.add(&pic);
    (layout, pic)
}

/// Children as many to a row as fit, least wide each (most to a row at most), each as wide as the row shares out, a
/// row as tall as its tallest (inboxview.PictureGrid).
pub fn grid(least: i32, most: i32, gap: i32) -> Layout {
    let cells = move |width: i32| {
        let n = most.min((width + gap) / (least + gap)).max(1);
        (n, ((width - gap * (n - 1)) / n).max(1))
    };
    let rows = move |layout: &Layout, width: i32| {
        let (n, w) = cells(width);
        let kids = layout.children();
        let rows: Vec<(Vec<gtk::Widget>, i32)> = kids
            .chunks(n as usize)
            .map(|row| {
                let h = row
                    .iter()
                    .map(|k| size(k, gtk::Orientation::Vertical, w).1)
                    .max()
                    .unwrap_or(0);
                (row.to_vec(), h)
            })
            .collect();
        (w, rows)
    };
    let layout = Layout::new(
        move |layout, orientation, for_size| {
            if orientation == gtk::Orientation::Horizontal {
                let least_kid = layout
                    .children()
                    .iter()
                    .map(|k| size(k, orientation, -1).0)
                    .max()
                    .unwrap_or(0);
                return (least_kid, least * most + gap * (most - 1));
            }
            let (_, rows) = rows(layout, if for_size > 0 { for_size } else { least * most });
            let h = rows.iter().map(|r| r.1).sum::<i32>() + gap * (rows.len() as i32 - 1).max(0);
            (h, h)
        },
        move |layout, width, _| {
            let (w, rows) = rows(layout, width);
            let mut y = 0;
            for (row, h) in rows {
                for (c, kid) in row.iter().enumerate() {
                    place(kid, c as i32 * (w + gap), y, w, h);
                }
                y += h + gap;
            }
        },
    );
    layout.set_hexpand(true);
    layout
}

/// What a Cut shows: all of its child (open), or down to its height, faded over its last FADE px.
pub struct Cut {
    pub root: Layout,
    open: Rc<std::cell::Cell<bool>>,
}

impl Cut {
    /// child shown down to height at most; on_cut(bool) told as it's cut or not. text_end(width): how far down its text
    /// goes, where only text is worth cutting for (all of it shown when that's in height).
    pub fn new(
        child: &impl IsA<gtk::Widget>,
        height: i32,
        on_cut: impl Fn(bool) + 'static,
        text_end: Option<Rc<dyn Fn(i32) -> i32>>,
    ) -> Self {
        let open = Rc::new(std::cell::Cell::new(false));
        let cut: Rc<std::cell::Cell<Option<bool>>> = Rc::default();
        let on_cut = Rc::new(on_cut);
        let hides_text = {
            let text_end = text_end.clone();
            move |width: i32| text_end.as_ref().is_none_or(|end| end(width) > height + 1)
        };
        let hides = Rc::new(hides_text);
        let (o, h1) = (Rc::clone(&open), Rc::clone(&hides));
        let (o2, h2, cut2) = (Rc::clone(&open), Rc::clone(&hides), Rc::clone(&cut));
        let root = Layout::new(
            move |layout, orientation, for_size| {
                let Some(child) = layout.first_child() else {
                    return (0, 0);
                };
                let for_size = if orientation == gtk::Orientation::Horizontal && !o.get() {
                    -1
                } else {
                    for_size
                };
                let (least, natural) = size(&child, orientation, for_size);
                if orientation == gtk::Orientation::Vertical && !o.get() && h1(for_size) {
                    return (least.min(height), natural.min(height));
                }
                (least, natural)
            },
            move |layout, width, h| {
                let Some(child) = layout.first_child() else { return };
                let natural = size(&child, gtk::Orientation::Vertical, width).1;
                place(&child, 0, 0, width, h.max(natural));
                let now = natural > height + 1 && h2(width);
                if cut2.get() != Some(now) {
                    cut2.set(Some(now));
                    let on_cut = Rc::clone(&on_cut);
                    glib::idle_add_local_once(move || on_cut(now));
                }
            },
        );
        root.set_overflow(gtk::Overflow::Hidden);
        root.set_hexpand(true);
        root.add(child);
        let cut3 = Rc::clone(&cut);
        root.draw_with(move |layout, snapshot| {
            let Some(child) = layout.first_child() else { return };
            let (w, h) = (layout.width() as f32, layout.height() as f32);
            let fade = inbox::FADE;
            if cut3.get() != Some(true) || o2.get() || h <= fade {
                layout.snapshot_child(&child, snapshot);
                return;
            }
            // (a mask of the child itself, so it fades into whatever's under it, never a band of the card's colour)
            snapshot.push_mask(gtk::gsk::MaskMode::Alpha);
            let top = gdk::RGBA::BLACK;
            let bottom = gdk::RGBA::new(0., 0., 0., 0.);
            snapshot.append_color(&top, &gtk::graphene::Rect::new(0., 0., w, h - fade));
            snapshot.append_linear_gradient(
                &gtk::graphene::Rect::new(0., h - fade, w, fade),
                &gtk::graphene::Point::new(0., h - fade),
                &gtk::graphene::Point::new(0., h),
                &[gtk::gsk::ColorStop::new(0., top), gtk::gsk::ColorStop::new(1., bottom)],
            );
            snapshot.pop();
            layout.snapshot_child(&child, snapshot);
            snapshot.pop();
        });
        Self { root, open }
    }

    pub fn is_open(&self) -> bool {
        self.open.get()
    }

    pub fn set_open(&self, on: bool) {
        self.open.set(on);
        self.root.queue_resize();
        self.root.queue_draw();
    }
}

/// A picture's number on it (a picture button's, as its plain button has it): a circle.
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

/// A cut ask's pictures, a taste (inboxview.Previews): PREVIEWS at most (PREVIEWS_PORTRAIT if those are all portrait),
/// each PREVIEW_TALL tall and as wide as its shape (cropped to PREVIEW_SHAPES), "+n" on the last where there are more;
/// a picture button's with its number; then show (its Show more), at the row's end. Narrower than all that: the
/// pictures narrowed alike.
pub fn previews(
    shell: &Rc<Shell>,
    ask: &client_core::state::HostItem,
    version: usize,
    pictures: &[(String, String, PictureMeta)],
    show: Option<gtk::Widget>,
    numbers: &std::collections::BTreeMap<String, usize>,
) -> Layout {
    const GAP: i32 = 8;
    let tall = PREVIEW_TALL as i32;
    let portrait = pictures.len() >= PREVIEWS_PORTRAIT
        && pictures[..PREVIEWS_PORTRAIT].iter().all(|(_, _, m)| {
            inbox::flat(&m.height).copied().unwrap_or(0) > inbox::flat(&m.width).copied().unwrap_or(0)
        });
    let shown = &pictures[..pictures.len().min(if portrait { PREVIEWS_PORTRAIT } else { PREVIEWS })];
    let mut widths: Vec<i32> = vec![];
    let mut kids: Vec<gtk::Widget> = vec![];
    let (least, most) = PREVIEW_SHAPES;
    for (i, (name, alt, meta)) in shown.iter().enumerate() {
        let (w, h) = shape(meta);
        widths.push((tall as f32 * most.min(least.max(w as f32 / h as f32))).round() as i32);
        let pic = picture(alt, gtk::ContentFit::Cover);
        let frame = gtk::Overlay::builder()
            .child(&pic)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["ask-preview"])
            .build();
        if let Some(n) = numbers.get(name) {
            let badge = number_badge(*n);
            badge.set_valign(gtk::Align::Start);
            badge.set_margin_start(5);
            badge.set_margin_top(5);
            badge.set_can_target(false);
            frame.add_overlay(&badge);
        }
        if i == shown.len() - 1 && pictures.len() > shown.len() {
            frame.add_overlay(
                &gtk::Label::builder()
                    .label(say("git.added", &[("n", ((pictures.len() - shown.len()) as i64).into())]))
                    .css_classes(["ask-preview-more"])
                    .can_target(false)
                    .build(),
            );
        }
        want(
            shell,
            PictureKey::Ask {
                ask: ask.clone(),
                version,
                name: name.clone(),
            },
            &pic,
            meta,
            alt,
        );
        kids.push(frame.upcast());
    }
    let show = show.unwrap_or_else(|| gtk::Box::new(gtk::Orientation::Horizontal, 0).upcast());
    show.set_valign(gtk::Align::Center);
    let widths = Rc::new(widths);
    let (w1, w2) = (Rc::clone(&widths), Rc::clone(&widths));
    let layout = Layout::new(
        move |layout, orientation, _| {
            let kids = layout.children();
            let Some(show) = kids.last() else { return (0, 0) };
            let (sl, sn) = size(show, orientation, -1);
            if orientation == gtk::Orientation::Vertical {
                return (tall.max(sl), tall.max(sn));
            }
            let gaps = GAP * (kids.len() as i32 - 1);
            (sl + gaps, sn + gaps + w1.iter().sum::<i32>())
        },
        move |layout, width, height| {
            let kids = layout.children();
            let Some(show) = kids.last() else { return };
            let show_w = size(show, gtk::Orientation::Horizontal, -1).1;
            let room = width - show_w - GAP * (kids.len() as i32 - 1);
            let wanted = w2.iter().sum::<i32>().max(1);
            let scale = (room.max(0) as f64 / wanted as f64).min(1.);
            let mut x = 0;
            for (i, kid) in kids.iter().enumerate() {
                let (w, y, h) = match w2.get(i) {
                    Some(w) => (((*w as f64 * scale) as i32).max(1), 0, tall),
                    None => {
                        let h = size(kid, gtk::Orientation::Vertical, show_w).1;
                        (show_w, (height - h) / 2, h)
                    }
                };
                place(kid, x, y, w, h);
                x += w + GAP;
            }
        },
    );
    for kid in &kids {
        layout.add(kid);
    }
    layout.add(&show);
    layout.set_hexpand(true);
    layout
}
