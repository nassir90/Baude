//! A chat's pictures opened large over the window (lightbox.Lightbox): what's behind dimmed, the picture flying out of
//! the one clicked and back into it, zoomed (wheel, pinch, a double click, + and −; 0 fits it again) around the pointer
//! and dragged about, ←/→ stepping through every picture in the chat, Esc or a click off it closing it. Its bar: the
//! file's name, its size and where it is in the sequence, Copy, Show in folder, Open, close.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    format::{ByteStyle, bytes},
    transcript::Picture,
};
use gtk::{gdk, gio, glib, graphene, gsk, subclass::prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

const FLY_MS: u32 = 240;
const SHADE: f32 = 0.94;
const ZOOM_MS: u32 = 160;
const ZOOM_KEY: f64 = 1.5;
const ZOOM_WHEEL: f64 = 1.25;
const MOST_PIXELS: f64 = 8.0;
const FROM_MIDDLE: f64 = 0.08;
const PIXELS_FROM: f64 = 3.0;

// ------------------------------------------------------------------------------------------------ the picture

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct ZoomPicture {
        pub texture: RefCell<Option<gdk::Texture>>,
        pub zoom: Cell<f64>,
        pub pan: Cell<(f64, f64)>,
        /// Small pictures shown at their own size, not blown up (SCALE_DOWN).
        pub scale_down: Cell<bool>,
        /// On its way in or out: how far (0 to 1), and where from in the picture's own coordinates.
        pub flight: Cell<Option<(f64, Option<graphene::Rect>)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ZoomPicture {
        const NAME: &'static str = "BaudeZoomPicture";
        type Type = super::ZoomPicture;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for ZoomPicture {
        fn constructed(&self) {
            self.parent_constructed();
            self.zoom.set(1.0);
            self.obj().set_overflow(gtk::Overflow::Visible);
        }
    }

    impl WidgetImpl for ZoomPicture {
        fn snapshot(&self, snap: &gtk::Snapshot) {
            let obj = self.obj();
            let Some(tex) = self.texture.borrow().clone() else {
                return;
            };
            if obj.width() == 0 || obj.height() == 0 {
                return;
            }
            let (x, y, w, h) = obj.rect();
            let (rect, opacity) = match self.flight.get() {
                None => ((x, y, w, h), 1.0),
                Some((t, None)) => {
                    let k = 1.0 - FROM_MIDDLE * (1.0 - t);
                    (
                        (
                            x + w * (1.0 - k) / 2.0,
                            y + h * (1.0 - k) / 2.0,
                            w * k,
                            h * k,
                        ),
                        t,
                    )
                }
                Some((t, Some(from))) => {
                    let lerp = |a: f32, b: f64| a as f64 + (b - a as f64) * t;
                    (
                        (
                            lerp(from.x(), x),
                            lerp(from.y(), y),
                            lerp(from.width(), w),
                            lerp(from.height(), h),
                        ),
                        1.0,
                    )
                }
            };
            snap.push_opacity(opacity);
            // (filtered for how far it's scaled, as a viewer does: mipmapped down, sharp pixels far in)
            let k = rect.2 / tex.width().max(1) as f64 * obj.scale_factor() as f64;
            let filter = if k < 1.0 {
                gsk::ScalingFilter::Trilinear
            } else if k >= PIXELS_FROM {
                gsk::ScalingFilter::Nearest
            } else {
                gsk::ScalingFilter::Linear
            };
            snap.append_scaled_texture(
                &tex,
                filter,
                &graphene::Rect::new(rect.0 as f32, rect.1 as f32, rect.2 as f32, rect.3 as f32),
            );
            snap.pop();
        }
    }
}

glib::wrapper! {
    /// The large view's picture: fitted (zoom 1, in the middle), or zoom times that and moved by pan from the middle.
    pub struct ZoomPicture(ObjectSubclass<imp::ZoomPicture>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl ZoomPicture {
    fn new() -> Self {
        glib::Object::builder()
            .property("hexpand", true)
            .property("vexpand", true)
            .property("margin-start", 56)
            .property("margin-end", 56)
            .property("margin-bottom", 40)
            .property("margin-top", 8)
            .build()
    }

    fn set_texture(&self, tex: Option<gdk::Texture>) {
        // (big images fill the window; small ones aren't blown up into a blur)
        self.imp().scale_down.set(
            tex.as_ref()
                .is_some_and(|t| t.width().max(t.height()) < 400),
        );
        self.imp().texture.replace(tex);
        self.queue_draw();
    }

    fn texture(&self) -> Option<gdk::Texture> {
        self.imp().texture.borrow().clone()
    }

    /// Its image's size fitted: (width, height).
    fn fitted(&self) -> (f64, f64) {
        let Some(tex) = self.texture() else {
            return (0.0, 0.0);
        };
        let (iw, ih) = (tex.width().max(1) as f64, tex.height().max(1) as f64);
        let mut k = (self.width() as f64 / iw).min(self.height() as f64 / ih);
        if self.imp().scale_down.get() {
            k = k.min(1.0);
        }
        (iw * k, ih * k)
    }

    /// Where its image is painted, in its own coordinates.
    fn rect(&self) -> (f64, f64, f64, f64) {
        let (w, h) = self.fitted();
        let zoom = self.imp().zoom.get();
        let (w, h) = (w * zoom, h * zoom);
        let (px, py) = self.imp().pan.get();
        (
            (self.width() as f64 - w) / 2.0 + px,
            (self.height() as f64 - h) / 2.0 + py,
            w,
            h,
        )
    }
}

// ------------------------------------------------------------------------------------------------ the view

struct Inner {
    root: gtk::Overlay,
    shade: gtk::DrawingArea,
    title: gtk::Label,
    info: gtk::Label,
    folder: gtk::Button,
    picture: ZoomPicture,
    prev: gtk::Button,
    next: gtk::Button,
    chrome: Vec<gtk::Widget>,
    items: RefCell<Vec<Picture>>,
    index: Cell<usize>,
    /// Where it's going: (zoom, pan x, pan y).
    target: Cell<(f64, f64, f64)>,
    anim: RefCell<Option<adw::TimedAnimation>>,
    flying: RefCell<Option<adw::TimedAnimation>>,
    shown: Cell<f64>,
    closing: Cell<bool>,
    pointer: Cell<Option<(f64, f64)>>,
    dragged_from: Cell<(f64, f64, f64)>,
    pinched_from: Cell<f64>,
    /// Where it came from in the window (the picture clicked), to fly back into.
    source: Cell<Option<graphene::Rect>>,
    focus_back: RefCell<Option<gtk::Widget>>,
}

thread_local! {
    static VIEWS: RefCell<Vec<(glib::WeakRef<gtk::Window>, Rc<Inner>)>> = const { RefCell::new(Vec::new()) };
}

/// The window's lightbox (made the first time, over its content: an overlay the content's put in).
fn of(window: &impl IsA<gtk::Window>) -> Rc<Inner> {
    let window = window.upcast_ref::<gtk::Window>().clone();
    if let Some(found) = VIEWS.with_borrow(|v| {
        v.iter()
            .find(|(w, _)| w.upgrade().as_ref() == Some(&window))
            .map(|(_, i)| Rc::clone(i))
    }) {
        return found;
    }
    let inner = build();
    let host = gtk::Overlay::new();
    if let Some(win) = window.downcast_ref::<adw::ApplicationWindow>() {
        let content = win.content();
        win.set_content(Some(&host));
        host.set_child(content.as_ref());
    } else {
        let content = window.child();
        window.set_child(Some(&host));
        host.set_child(content.as_ref());
    }
    host.add_overlay(&inner.root);
    VIEWS.with_borrow_mut(|v| v.push((window.downgrade(), Rc::clone(&inner))));
    inner
}

fn build() -> Rc<Inner> {
    let root = gtk::Overlay::builder()
        .visible(false)
        .focusable(true)
        .css_classes(["lightbox"])
        .build();
    // (what's behind it dimmed, here and not in the CSS: it fades with the flight, the image over it at full strength)
    let shade = gtk::DrawingArea::builder()
        .hexpand(true)
        .vexpand(true)
        .build();
    root.set_child(Some(&shade));
    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    root.add_overlay(&content);
    let bar = gtk::Box::builder()
        .spacing(8)
        .margin_start(16)
        .margin_end(12)
        .margin_top(10)
        .margin_bottom(6)
        .build();
    bar.add_css_class("view-bar");
    let title = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::Middle)
        .hexpand(true)
        .css_classes(["heading"])
        .build();
    let info = gtk::Label::builder().css_classes(["dim-label"]).build();
    bar.append(&title);
    bar.append(&info);
    let button = |label: &str, tip: &str| {
        let b = gtk::Button::builder()
            .label(label)
            .tooltip_text(tip)
            .build();
        bar.append(&b);
        b
    };
    let copy = button(&say("common.copy", &[]), &say("images.copy_image", &[]));
    let folder = button(
        &say("images.show_in_folder", &[]),
        &say("images.open_its_folder", &[]),
    );
    let open = button(
        &say("common.open", &[]),
        &say("images.open_with_the_default_app", &[]),
    );
    let close = gtk::Button::builder()
        .icon_name("window-close-symbolic")
        .tooltip_text(say("images.close", &[]))
        .css_classes(["circular"])
        .build();
    bar.append(&close);
    let handle = gtk::WindowHandle::builder().child(&bar).build();
    content.append(&handle);
    let stage = gtk::Overlay::builder()
        .vexpand(true)
        .hexpand(true)
        .overflow(gtk::Overflow::Hidden)
        .build();
    let picture = ZoomPicture::new();
    stage.set_child(Some(&picture));
    let arrow = |icon: &str, align: gtk::Align| {
        let b = gtk::Button::builder()
            .icon_name(icon)
            .halign(align)
            .valign(gtk::Align::Center)
            .margin_start(10)
            .margin_end(10)
            .css_classes(["circular", "osd", "lightbox-arrow"])
            .build();
        stage.add_overlay(&b);
        b
    };
    let prev = arrow("go-previous-symbolic", gtk::Align::Start);
    let next = arrow("go-next-symbolic", gtk::Align::End);
    content.append(&stage);
    let inner = Rc::new(Inner {
        root: root.clone(),
        shade: shade.clone(),
        title,
        info,
        folder: folder.clone(),
        picture: picture.clone(),
        prev: prev.clone(),
        next: next.clone(),
        chrome: vec![
            handle.upcast(),
            prev.clone().upcast(),
            next.clone().upcast(),
        ],
        items: RefCell::default(),
        index: Cell::new(0),
        target: Cell::new((1.0, 0.0, 0.0)),
        anim: RefCell::default(),
        flying: RefCell::default(),
        shown: Cell::new(0.0),
        closing: Cell::new(false),
        pointer: Cell::new(None),
        dragged_from: Cell::new((1.0, 0.0, 0.0)),
        pinched_from: Cell::new(1.0),
        source: Cell::new(None),
        focus_back: RefCell::default(),
    });
    {
        let weak = Rc::downgrade(&inner);
        shade.set_draw_func(move |area, cr, w, h| {
            let Some(inner) = weak.upgrade() else { return };
            let _ = area;
            cr.set_source_rgba(0.0, 0.0, 0.0, (SHADE as f64) * inner.shown.get());
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
    }
    let on = |b: &gtk::Button, f: fn(&Rc<Inner>)| {
        let weak = Rc::downgrade(&inner);
        b.connect_clicked(move |_| {
            if let Some(inner) = weak.upgrade() {
                f(&inner)
            }
        });
    };
    on(&copy, |i| i.copy());
    on(&folder, |i| i.show_folder());
    on(&open, |i| i.open_app());
    on(&close, |i| i.close());
    on(&prev, |i| i.step(-1));
    on(&next, |i| i.step(1));
    let weak = Rc::downgrade(&inner);
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    scroll.connect_scroll(move |controller, dx, dy| {
        let Some(i) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        let at = i.pointer.get();
        let held = controller
            .current_event_state()
            .intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
        let (zoom, x, y) = i.target.get();
        if controller.unit() == gdk::ScrollUnit::Wheel {
            i.zoom_to(zoom * ZOOM_WHEEL.powf(-dy), at, true);
        } else if i.zoomed() && !held {
            i.move_to(zoom, x - dx, y - dy, false);
        } else if dy != 0.0 {
            i.zoom_to(zoom * 1.01_f64.powf(-dy), at, false);
        }
        glib::Propagation::Stop
    });
    stage.add_controller(scroll);
    let motion = gtk::EventControllerMotion::new();
    {
        let (weak, stage_, pic) = (Rc::downgrade(&inner), stage.clone(), picture.clone());
        motion.connect_motion(move |_, x, y| {
            if let Some(i) = weak.upgrade() {
                i.pointer.set(
                    stage_
                        .compute_point(&pic, &graphene::Point::new(x as f32, y as f32))
                        .map(|p| (p.x() as f64, p.y() as f64)),
                );
            }
        });
    }
    stage.add_controller(motion);
    let drag = gtk::GestureDrag::builder()
        .button(gdk::BUTTON_PRIMARY)
        .build();
    {
        let weak = Rc::downgrade(&inner);
        drag.connect_drag_begin(move |_, _, _| {
            if let Some(i) = weak.upgrade() {
                i.dragged_from.set(i.target.get());
            }
        });
        let weak = Rc::downgrade(&inner);
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some(i) = weak.upgrade() {
                let (z, x, y) = i.dragged_from.get();
                if z > 1.001 {
                    i.move_to(z, x + dx, y + dy, false);
                }
            }
        });
    }
    stage.add_controller(drag);
    let pinch = gtk::GestureZoom::new();
    {
        let weak = Rc::downgrade(&inner);
        pinch.connect_begin(move |_, _| {
            if let Some(i) = weak.upgrade() {
                i.pinched_from.set(i.target.get().0);
            }
        });
        let (weak, stage_, pic) = (Rc::downgrade(&inner), stage.clone(), picture.clone());
        pinch.connect_scale_changed(move |g, scale| {
            if let Some(i) = weak.upgrade() {
                let at = g
                    .bounding_box_center()
                    .and_then(|(x, y)| {
                        stage_.compute_point(&pic, &graphene::Point::new(x as f32, y as f32))
                    })
                    .map(|p| (p.x() as f64, p.y() as f64));
                i.zoom_to(i.pinched_from.get() * scale, at, false);
            }
        });
    }
    stage.add_controller(pinch);
    let twice = gtk::GestureClick::builder()
        .button(gdk::BUTTON_PRIMARY)
        .build();
    {
        let weak = Rc::downgrade(&inner);
        twice.connect_pressed(move |_, n, x, y| {
            if let Some(i) = weak.upgrade()
                && n == 2
                && i.on_image(x, y)
            {
                i.zoom_to(if i.zoomed() { 1.0 } else { 2.0 }, Some((x, y)), true);
            }
        });
    }
    picture.add_controller(twice);
    let click = gtk::GestureClick::new();
    {
        let weak = Rc::downgrade(&inner);
        click.connect_released(move |_, _, x, y| {
            let Some(i) = weak.upgrade() else { return };
            // (a click off the image, not on a button, closes it)
            let hit = i.root.pick(x, y, gtk::PickFlags::DEFAULT);
            if hit.as_ref().is_some_and(|h| {
                h.ancestor(gtk::Button::static_type()).is_some() || h.is::<gtk::Button>()
            }) {
                return;
            }
            let Some(p) = i
                .root
                .compute_point(&i.picture, &graphene::Point::new(x as f32, y as f32))
            else {
                return;
            };
            if !i.on_image(p.x() as f64, p.y() as f64) {
                i.close();
            }
        });
    }
    root.add_controller(click);
    let keys = gtk::EventControllerKey::new();
    {
        let weak = Rc::downgrade(&inner);
        keys.connect_key_pressed(move |_, key, _, _| {
            let Some(i) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if i.on_key(key) {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    root.add_controller(keys);
    {
        let weak = Rc::downgrade(&inner);
        root.connect_notify_local(Some("width"), move |_, _| {
            if let Some(i) = weak.upgrade() {
                i.shade.queue_draw();
            }
        });
    }
    inner
}

impl Inner {
    fn current(&self) -> Option<Picture> {
        self.items.borrow().get(self.index.get()).cloned()
    }

    fn zoomed(&self) -> bool {
        self.target.get().0 > 1.001
    }

    fn most_zoom(&self) -> f64 {
        let Some(tex) = self.picture.texture() else {
            return 1.0;
        };
        let (fw, _) = self.picture.fitted();
        if fw <= 0.0 {
            return 1.0;
        }
        (MOST_PIXELS * tex.width() as f64 / fw).max(2.0)
    }

    /// How far an image of size can be moved from the middle of a picture of view, with margins it can use too.
    fn kept_in(size: f64, view: f64, before: f64, after: f64, pan: f64) -> f64 {
        if size <= view + before + after {
            return 0.0;
        }
        let middle = (view - size) / 2.0;
        pan.max(view + after - size - middle).min(-before - middle)
    }

    fn move_to(self: &Rc<Self>, zoom: f64, x: f64, y: f64, animate: bool) {
        let pic = &self.picture;
        let zoom = zoom.clamp(1.0, self.most_zoom());
        let (mut x, mut y) = (x, y);
        if pic.texture().is_some() && pic.width() > 0 {
            let (w, h) = pic.fitted();
            x = Self::kept_in(
                w * zoom,
                pic.width() as f64,
                pic.margin_start() as f64,
                pic.margin_end() as f64,
                x,
            );
            y = Self::kept_in(
                h * zoom,
                pic.height() as f64,
                pic.margin_top() as f64,
                pic.margin_bottom() as f64,
                y,
            );
        }
        self.target.set((zoom, x, y));
        if let Some(anim) = self.anim.take() {
            anim.pause();
        }
        let imp = pic.imp();
        if !animate || !pic.is_mapped() {
            imp.zoom.set(zoom);
            imp.pan.set((x, y));
            pic.queue_draw();
        } else {
            let (z0, (x0, y0)) = (imp.zoom.get(), imp.pan.get());
            let pic_ = pic.clone();
            let target = adw::CallbackAnimationTarget::new(move |t| {
                let imp = pic_.imp();
                imp.zoom.set(z0 * (zoom / z0).powf(t)); // (evenly, as it looks: each step the same ratio)
                imp.pan.set((x0 + (x - x0) * t, y0 + (y - y0) * t));
                pic_.queue_draw();
            });
            let anim = adw::TimedAnimation::new(pic, 0.0, 1.0, ZOOM_MS, target);
            anim.set_easing(adw::Easing::EaseOutCubic);
            anim.play();
            self.anim.replace(Some(anim));
        }
        self.zoom_shown();
    }

    /// Zoom times its fitted size, what's under at (in the picture; its middle if none) staying there.
    fn zoom_to(self: &Rc<Self>, zoom: f64, at: Option<(f64, f64)>, animate: bool) {
        let pic = &self.picture;
        let (now, x, y) = self.target.get();
        let zoom = zoom.clamp(1.0, self.most_zoom());
        let (w, h) = (pic.width() as f64, pic.height() as f64);
        let (ax, ay) = at.unwrap_or((w / 2.0, h / 2.0));
        let (ax, ay) = (ax - w / 2.0, ay - h / 2.0);
        self.move_to(
            zoom,
            ax - (ax - x) * zoom / now,
            ay - (ay - y) * zoom / now,
            animate,
        );
    }

    fn on_image(&self, x: f64, y: f64) -> bool {
        let (ix, iy, iw, ih) = self.picture.rect();
        (ix..=ix + iw).contains(&x) && (iy..=iy + ih).contains(&y)
    }

    /// The size in the bar ("1600×900 · 240 KB  ·  2 / 5  ·  200%"), the arrows (not while zoomed in), the pointer.
    fn zoom_shown(&self) {
        let n = self.items.borrow().len();
        let zoom = self.target.get().0;
        let what = match (self.picture.texture(), self.current()) {
            (Some(tex), Some(p)) => format!(
                "{}×{} · {}",
                tex.width(),
                tex.height(),
                bytes(
                    Some(original(&p).map_or(p.data.len(), |(d, _)| d.len()) as i64),
                    ByteStyle::Image,
                    false
                )
            ),
            _ => String::new(),
        };
        let place = if n > 1 {
            format!("{} / {n}", self.index.get() + 1)
        } else {
            String::new()
        };
        let zoomed = if self.zoomed() {
            format!("{}%", (zoom * 100.0).round())
        } else {
            String::new()
        };
        self.info.set_text(
            &[what, place, zoomed]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join("  ·  "),
        );
        self.prev.set_visible(n > 1 && !self.zoomed());
        self.next.set_visible(n > 1 && !self.zoomed());
        self.picture
            .set_cursor_from_name(self.zoomed().then_some("grab"));
    }

    /// The picture as it is here at once, then its file at full size if that's a better copy (P242), read off the
    /// main thread and put in its place: the same picture, so it stays where it is, only sharper.
    fn show_current(self: &Rc<Self>) {
        let Some(p) = self.current() else { return };
        let tex = gdk::Texture::from_bytes(&glib::Bytes::from(&p.data[..])).ok();
        self.picture.set_texture(tex);
        self.move_to(1.0, 0.0, 0.0, false);
        self.title.set_text(
            &p.path
                .as_deref()
                .and_then(|path| std::path::Path::new(path).file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| say("images.untitled", &[])),
        );
        self.folder.set_visible(
            p.path
                .as_deref()
                .is_some_and(|f| std::path::Path::new(f).exists()),
        );
        if p.path.is_some() {
            let (weak, index) = (Rc::downgrade(self), self.index.get());
            let picture = p.clone();
            glib::spawn_future_local(async move {
                let found = gio::spawn_blocking(move || original(&picture).map(|(d, _)| d))
                    .await
                    .ok()
                    .flatten();
                let Some(i) = weak.upgrade() else { return };
                if i.index.get() != index || !i.root.is_visible() {
                    return;
                }
                if let Some(tex) =
                    found.and_then(|d| gdk::Texture::from_bytes(&glib::Bytes::from_owned(d)).ok())
                {
                    let fitted = i.picture.fitted();
                    i.picture.set_texture(Some(tex));
                    if i.picture.fitted() != fitted {
                        i.move_to(1.0, 0.0, 0.0, false);
                    }
                    i.zoom_shown();
                }
            });
        }
        self.zoom_shown();
    }

    fn step(self: &Rc<Self>, delta: isize) {
        let n = self.items.borrow().len();
        if n > 1 {
            if let Some(f) = self.flying.borrow().as_ref() {
                f.skip();
            }
            self.index
                .set(((self.index.get() as isize + delta).rem_euclid(n as isize)) as usize);
            self.show_current();
        }
    }

    fn on_key(self: &Rc<Self>, key: gdk::Key) -> bool {
        if self.closing.get() {
            return false;
        }
        let (zoom, x, y) = self.target.get();
        use gdk::Key as K;
        let nudge = match key {
            K::Left | K::KP_Left => Some((1.0, 0.0)),
            K::Right | K::KP_Right => Some((-1.0, 0.0)),
            K::Up | K::KP_Up => Some((0.0, 1.0)),
            K::Down | K::KP_Down => Some((0.0, -1.0)),
            _ => None,
        };
        match key {
            K::Escape => self.close(),
            K::plus | K::equal | K::KP_Add => self.zoom_to(zoom * ZOOM_KEY, None, true),
            K::minus | K::underscore | K::KP_Subtract => self.zoom_to(zoom / ZOOM_KEY, None, true),
            K::_0 | K::KP_0 => self.zoom_to(1.0, None, true),
            _ if nudge.is_some() && self.zoomed() => {
                let (nx, ny) = nudge.unwrap();
                let pic = &self.picture;
                self.move_to(
                    zoom,
                    x + nx * pic.width() as f64 / 5.0,
                    y + ny * pic.height() as f64 / 5.0,
                    true,
                );
            }
            K::Left | K::KP_Left => self.step(-1),
            K::Right | K::KP_Right => self.step(1),
            _ => return false,
        }
        true
    }

    /// On its way in, or out: out of the picture clicked and back into it (or out of the middle, fading), what's
    /// behind dimming and coming back. With animations off, at once.
    fn fly(self: &Rc<Self>, opening: bool) {
        if let Some(f) = self.flying.take() {
            f.pause();
        }
        self.closing.set(!opening);
        self.root.set_can_target(opening);
        let from = self.source.get().and_then(|r| {
            let root = self.picture.root()?;
            let p = root.compute_point(&self.picture, &graphene::Point::new(r.x(), r.y()))?;
            Some(graphene::Rect::new(p.x(), p.y(), r.width(), r.height()))
        });
        self.picture
            .imp()
            .flight
            .set(Some((self.shown.get(), from)));
        let weak = Rc::downgrade(self);
        let frame = move |t: f64| {
            let Some(i) = weak.upgrade() else { return };
            i.shown.set(t);
            let flight = i.picture.imp().flight.get().map(|(_, f)| f).unwrap_or(None);
            i.picture.imp().flight.set(Some((t, flight)));
            for w in &i.chrome {
                w.set_opacity(t * t);
            }
            i.picture.queue_draw();
            i.shade.queue_draw();
        };
        let enabled = adw::is_animations_enabled(&self.root);
        if !enabled {
            frame(if opening { 1.0 } else { 0.0 });
            self.landed();
            return;
        }
        let target = adw::CallbackAnimationTarget::new(frame);
        let flying = adw::TimedAnimation::new(
            &self.root,
            self.shown.get(),
            if opening { 1.0 } else { 0.0 },
            FLY_MS,
            target,
        );
        flying.set_easing(adw::Easing::EaseInOutCubic);
        let weak = Rc::downgrade(self);
        flying.connect_done(move |_| {
            if let Some(i) = weak.upgrade() {
                i.landed();
            }
        });
        flying.play();
        self.flying.replace(Some(flying));
    }

    fn landed(self: &Rc<Self>) {
        self.flying.take();
        self.picture.imp().flight.set(None);
        let t = if self.closing.get() { 0.0 } else { 1.0 };
        self.shown.set(t);
        for w in &self.chrome {
            w.set_opacity(t);
        }
        self.shade.queue_draw();
        if self.closing.get() {
            self.closing.set(false);
            self.root.set_can_target(true);
            self.root.set_visible(false);
            self.picture.set_texture(None);
            self.items.borrow_mut().clear();
        }
    }

    fn close(self: &Rc<Self>) {
        if !self.closing.get() {
            self.fly(false);
            if let Some(w) = self.focus_back.take() {
                w.grab_focus();
            }
        }
    }

    // (its bar's buttons: ImageActions)

    fn copy(&self) {
        let Some(p) = self.current() else { return };
        let data = original(&p).map_or_else(|| p.data.to_vec(), |(d, _)| d);
        if let Ok(tex) = gdk::Texture::from_bytes(&glib::Bytes::from_owned(data)) {
            self.root.clipboard().set_texture(&tex);
        }
    }

    fn show_folder(&self) {
        let Some(path) = self.current().and_then(|p| p.path) else {
            return;
        };
        let window = self.root.root().and_downcast::<gtk::Window>();
        gtk::FileLauncher::new(Some(&gio::File::for_path(path))).open_containing_folder(
            window.as_ref(),
            gio::Cancellable::NONE,
            |_| {},
        );
    }

    fn open_app(&self) {
        let Some(p) = self.current() else { return };
        let path = match p.path.clone().filter(|f| std::path::Path::new(f).exists()) {
            Some(path) => PathBuf::from(path),
            None => {
                // (a picture with no file of its own: written out to open)
                let ext = p
                    .media_type
                    .as_deref()
                    .and_then(|m| m.strip_prefix("image/"))
                    .unwrap_or("png");
                let path =
                    std::env::temp_dir().join(format!("baude-image-{}.{ext}", glib::random_int()));
                if std::fs::write(&path, &p.data[..]).is_err() {
                    return;
                }
                path
            }
        };
        let window = self.root.root().and_downcast::<gtk::Window>();
        gtk::FileLauncher::new(Some(&gio::File::for_path(path))).launch(
            window.as_ref(),
            gio::Cancellable::NONE,
            |_| {},
        );
    }
}

/// A picture's file, if it's a better copy than what the chat has of it (bigger): its bytes and path.
fn original(p: &Picture) -> Option<(Vec<u8>, String)> {
    let path = p.path.as_ref()?;
    let meta = std::fs::metadata(path).ok()?;
    if meta.len() as usize <= p.data.len() || meta.len() > 200 << 20 {
        return None;
    }
    Some((std::fs::read(path).ok()?, path.clone()))
}

/// pictures opened large over window, from at; flying out of from (the picture clicked), if given.
pub fn open(
    window: &impl IsA<gtk::Window>,
    pictures: Vec<Picture>,
    at: usize,
    from: Option<&gtk::Widget>,
) {
    if pictures.is_empty() {
        return;
    }
    let inner = of(window);
    inner
        .focus_back
        .replace(GtkWindowExt::focus(window.upcast_ref::<gtk::Window>()));
    inner.source.set(from.and_then(|w| {
        let root = w.root()?;
        w.compute_bounds(&root)
    }));
    inner.index.set(at.min(pictures.len() - 1));
    inner.items.replace(pictures);
    inner.root.set_visible(true);
    inner.show_current();
    inner.root.grab_focus();
    inner.fly(true);
}
