//! A chat's pictures opened large over the window (lightbox.Lightbox, imageviews.ImageActions): over the window
//! dimmed, a bar with its name, its size, Copy, Show in folder, Open and ✕; ← and → (and the side arrows) step
//! through every picture in the conversation; zoomed by a mouse wheel, a pinch, a double click, + and − (0 fits it
//! again), dragged or scrolled to go round it; a click off the picture, or Esc, closes it. And an image's own
//! right-click menu: View, Copy image, Open with default app, Open in folder.

use std::{cell::Cell, rc::Rc, sync::Arc};

use client_core::copy::say;
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::prelude::*;

/// A picture as it's shown and acted on: its bytes, what it's called, and the file it came from if there is one.
#[derive(Clone)]
pub struct Shown {
    pub data: Arc<[u8]>,
    pub name: String,
    pub path: Option<String>,
}

thread_local! {
    /// Every picture of each conversation drawn now, in order (TranscriptView::sync keeps it): what ← and → step
    /// through, by the conversation it's in (each pane's own: two panes on one chat never share or swap theirs).
    static CONVERSATION: std::cell::RefCell<std::collections::HashMap<usize, (glib::WeakRef<gtk::Widget>, Vec<Shown>)>> = std::cell::RefCell::default();
    /// The windows the large view's open over (one at a time in each).
    static OPEN: std::cell::RefCell<std::collections::HashSet<usize>> = std::cell::RefCell::default();
}

/// A window, as these keep what's its.
fn window_key(w: &gtk::Window) -> usize {
    use gtk::glib::translate::ToGlibPtr;
    let p: *mut gtk::ffi::GtkWindow = w.to_glib_none().0;
    p as usize
}

/// A widget, as these keep what's its.
fn widget_key(w: &gtk::Widget) -> usize {
    use gtk::glib::translate::ToGlibPtr;
    let p: *mut gtk::ffi::GtkWidget = w.to_glib_none().0;
    p as usize
}

/// The pictures of the conversation drawn in list (a pane's transcript), as it's drawn now.
pub fn set_conversation(list: &impl IsA<gtk::Widget>, pictures: Vec<Shown>) {
    let list = list.as_ref();
    CONVERSATION.with_borrow_mut(|c| {
        // (those of conversations gone let go of)
        c.retain(|_, (w, _)| w.upgrade().is_some());
        c.insert(widget_key(list), (list.downgrade(), pictures));
    });
}

/// The pictures of the conversation widget is drawn in (its pane's: the nearest conversation it's inside), else of
/// the window being used.
pub fn conversation_of(widget: &gtk::Widget) -> Vec<Shown> {
    let mut at = Some(widget.clone());
    while let Some(w) = at {
        if let Some(found) = CONVERSATION.with_borrow(|c| c.get(&widget_key(&w)).map(|(_, p)| p.clone())) {
            return found;
        }
        at = w.parent();
    }
    conversation()
}

/// A window closed: what's kept of it let go.
pub fn forget(window: &gtk::Window) {
    let key = window_key(window);
    CONVERSATION.with_borrow_mut(|c| c.retain(|_, (w, _)| w.upgrade().is_some_and(|w| w.root().as_ref().map(|r| r.upcast_ref::<gtk::Widget>()) != Some(window.upcast_ref()))));
    OPEN.with_borrow_mut(|o| o.remove(&key));
}

/// What ← and → step through from a picture of the conversation: the active pane's of the window being used.
pub fn conversation() -> Vec<Shown> {
    let Some(shell) = crate::app::active_shell() else { return Vec::new() };
    let list = shell.chat().transcript.list.clone().upcast::<gtk::Widget>();
    CONVERSATION.with_borrow(|c| c.get(&widget_key(&list)).map(|(_, p)| p.clone()).unwrap_or_default())
}

const ZOOM_MOST: f64 = 8.0;
const ZOOM_KEY: f64 = 1.5;
const ZOOM_WHEEL: f64 = 1.25;

/// widget made a picture to click (to view large) and right-click (its menu), as make_image_interactive did. items:
/// every picture of the conversation (stepped through), at: this one's place among them.
pub fn interactive(widget: &impl IsA<gtk::Widget>, items: Rc<dyn Fn() -> Vec<Shown>>, me: Shown) {
    let widget = widget.as_ref();
    widget.set_tooltip_text(Some(&say(
        "images.click_tip",
        &[("name", me.path.clone().unwrap_or_else(|| me.name.clone()).as_str().into())],
    )));
    widget.set_cursor_from_name(Some("zoom-in"));
    // (opened as the click's let go of, so a drag or a scroll begun on it isn't taken; its menu on a right-click)
    let click = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
    let (m, all) = (me.clone(), items.clone());
    click.connect_released(move |gesture, n, _, _| {
        let Some(widget) = gesture.widget() else { return };
        if n == 1 {
            let (list, at) = among(all(), &m);
            open(&widget, list, at);
        }
    });
    widget.add_controller(click);
    let right = gtk::GestureClick::builder().button(gdk::BUTTON_SECONDARY).build();
    right.connect_pressed(move |gesture, _, x, y| {
        let Some(widget) = gesture.widget() else { return };
        gesture.set_state(gtk::EventSequenceState::Claimed);
        menu(&widget, &me, items.clone(), x, y);
    });
    widget.add_controller(right);
}

/// The pictures stepped through and where me is among them; me alone if it isn't.
fn among(all: Vec<Shown>, me: &Shown) -> (Vec<Shown>, usize) {
    match all.iter().position(|s| Arc::ptr_eq(&s.data, &me.data)) {
        Some(at) => (all, at),
        None => (vec![me.clone()], 0),
    }
}

fn menu(widget: &gtk::Widget, me: &Shown, items: Rc<dyn Fn() -> Vec<Shown>>, x: f64, y: f64) {
    let group = gio::SimpleActionGroup::new();
    let add = |name: &str, run: Box<dyn Fn(&gtk::Widget)>| {
        let action = gio::SimpleAction::new(name, None);
        let held = widget.downgrade();
        action.connect_activate(move |_, _| {
            if let Some(widget) = held.upgrade() {
                run(&widget);
            }
        });
        group.add_action(&action);
    };
    let (m, all) = (me.clone(), items.clone());
    add("view", Box::new(move |w| {
        let (list, at) = among(all(), &m);
        open(w, list, at);
    }));
    let m = me.clone();
    add("copy", Box::new(move |w| copy(w, &m)));
    let m = me.clone();
    add("open", Box::new(move |w| launch(w, &m, false)));
    let m = me.clone();
    add("folder", Box::new(move |w| launch(w, &m, true)));
    widget.insert_action_group("img", Some(&group));
    let model = gio::Menu::new();
    model.append(Some(&say("common.view", &[])), Some("img.view"));
    model.append(Some(&say("images.copy_image", &[])), Some("img.copy"));
    model.append(Some(&say("images.open_with_default_app", &[])), Some("img.open"));
    model.append(Some(&say("images.open_in_folder", &[])), Some("img.folder"));
    let popover = gtk::PopoverMenu::from_model(Some(&model));
    popover.set_has_arrow(false);
    popover.set_parent(widget);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || {
            if p.parent().is_some() {
                p.unparent();
            }
        });
    });
    popover.popup();
}

fn texture(shown: &Shown) -> Option<gdk::Texture> {
    gdk::Texture::from_bytes(&glib::Bytes::from(&shown.data[..])).ok()
}

/// A file of it: the one it came from, else its bytes written to the cache (opened or shown in its folder).
fn file_of(shown: &Shown) -> Option<gio::File> {
    if let Some(path) = shown.path.as_deref().filter(|p| std::path::Path::new(p).is_file()) {
        return Some(gio::File::for_path(path));
    }
    let ext = match image::guess_format(&shown.data) {
        Ok(image::ImageFormat::Jpeg) => "jpg",
        Ok(image::ImageFormat::Gif) => "gif",
        Ok(image::ImageFormat::WebP) => "webp",
        _ => "png",
    };
    let digest = {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        shown.data.hash(&mut h);
        h.finish()
    };
    let dir = std::env::temp_dir().join("baude-images");
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("{digest:016x}.{ext}"));
    if !path.is_file() {
        std::fs::write(&path, &shown.data).ok()?;
    }
    Some(gio::File::for_path(path))
}

fn copy(widget: &gtk::Widget, shown: &Shown) {
    if let Some(texture) = texture(shown) {
        widget.clipboard().set_texture(&texture);
    }
}

fn launch(widget: &gtk::Widget, shown: &Shown, folder: bool) {
    let Some(file) = file_of(shown) else { return };
    let window = widget.root().and_downcast::<gtk::Window>();
    let launcher = gtk::FileLauncher::new(Some(&file));
    if folder {
        launcher.open_containing_folder(window.as_ref(), gio::Cancellable::NONE, |_| {});
    } else {
        launcher.launch(window.as_ref(), gio::Cancellable::NONE, |_| {});
    }
}

fn size_said(n: usize) -> String {
    if n >= 1_000_000 {
        say("images.size_mb", &[("mb", format!("{:.1}", n as f64 / 1e6).as_str().into())])
    } else {
        say("images.size_kb", &[("kb", format!("{}", (n as f64 / 1e3).ceil() as u64).as_str().into())])
    }
}

/// How far into the window its own buttons (gtk::WindowControls on side, shown, with buttons in it) reach from that
/// side: 0 where there are none.
fn window_buttons_end(window: &impl IsA<gtk::Widget>, side: gtk::PackType) -> i32 {
    let window = window.as_ref();
    let width = window.width() as f32;
    let mut stack = vec![window.clone()];
    let mut most = 0.0f32;
    while let Some(w) = stack.pop() {
        if let Some(controls) = w.downcast_ref::<gtk::WindowControls>()
            && controls.side() == side
            && controls.is_mapped()
            && !controls.is_empty()
            && let Some(b) = controls.compute_bounds(window)
        {
            let reach = match side {
                gtk::PackType::Start => b.x() + b.width(),
                _ => width - b.x(),
            };
            most = most.max(reach);
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            c = x.next_sibling();
            stack.push(x);
        }
    }
    most.ceil() as i32
}

/// The first picture in the chat a click opens, opened as that click would (the lightbox-click scene).
pub fn click_first(root: &gtk::Widget) -> bool {
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        if w.is::<crate::fit_picture::FitPicture>() && w.is_mapped() {
            // (a Markdown picture (an Inbox ask's): stepped through with those beside it)
            match unsafe { w.data::<Shown>("md-shown") }.map(|m| unsafe { m.as_ref() }.clone()) {
                Some(me) => {
                    let (list, at) = among(crate::chat::markdown_pictures_beside(&w), &me);
                    open(&w, list, at);
                }
                None => open(&w, conversation_of(&w), 0),
            }
            return true;
        }
        let mut c = w.last_child();
        while let Some(x) = c {
            c = x.prev_sibling();
            stack.push(x);
        }
    }
    false
}

/// The large view, over the window widget is in (its content an overlay: Baude's host).
pub fn open(widget: &impl IsA<gtk::Widget>, items: Vec<Shown>, at: usize) {
    let Some(window) = widget.as_ref().root().and_downcast::<gtk::Window>() else { return };
    let key = window_key(&window);
    if OPEN.with_borrow(|o| o.contains(&key)) {
        return;
    }
    let Some(host) = window
        .downcast_ref::<libadwaita::ApplicationWindow>()
        .and_then(|w| w.content())
        .and_downcast::<gtk::Overlay>()
    else {
        return;
    };
    // (the picture clicked: flown out of and back into, if it's one and in sight)
    let source = Some(widget.as_ref().clone()).filter(|w| !w.is::<gtk::Window>());
    let items = Rc::new(items);
    let first = at.min(items.len().saturating_sub(1));
    let index = Rc::new(Cell::new(first));
    let zoom = Rc::new(Cell::new(1.0f64));

    let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).focusable(true).css_classes(["lightbox"]).build();
    let bar = gtk::Box::builder().spacing(8).margin_start(16).margin_end(12).margin_top(10).margin_bottom(6).build();
    let title = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::Middle).css_classes(["heading"]).build();
    let info = gtk::Label::builder().css_classes(["dim-label"]).build();
    bar.append(&title);
    bar.append(&info);
    let button = |label: String, tip: String| gtk::Button::builder().label(label).tooltip_text(tip).build();
    let copy_btn = button(say("common.copy", &[]), say("images.copy_image", &[]));
    let folder_btn = button(say("images.show_in_folder", &[]), say("images.open_its_folder", &[]));
    let open_btn = button(say("common.open", &[]), say("images.open_with_the_default_app", &[]));
    let close_btn = gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("images.close", &[])).css_classes(["circular"]).build();
    for b in [&copy_btn, &folder_btn, &open_btn, &close_btn] {
        bar.append(b);
    }
    root.append(&gtk::WindowHandle::builder().child(&bar).build());
    // (clear of the window's own buttons where they're drawn in it (macOS's close, minimise and zoom at the left of
    // its header): the bar starts after them, as the header's own title does)
    // (fullscreen: the header and its buttons are hidden away, nothing to clear)
    if let Some(window) = host.root().filter(|w| !w.downcast_ref::<gtk::Window>().is_some_and(|w| w.is_fullscreen())) {
        let clear = window_buttons_end(&window, gtk::PackType::Start);
        if clear > 0 {
            bar.set_margin_start(clear + 12);
        }
        let clear = window_buttons_end(&window, gtk::PackType::End);
        if clear > 0 {
            bar.set_margin_end(clear + 12);
        }
    }

    // (the picture fitted to the stage at zoom 1; zoomed, its scroller lets it be gone round)
    let picture = gtk::Picture::builder().content_fit(gtk::ContentFit::Contain).can_shrink(true).hexpand(true).vexpand(true).build();
    let scroller = gtk::ScrolledWindow::builder().child(&picture).hexpand(true).vexpand(true).build();
    scroller.set_margin_start(56);
    scroller.set_margin_end(56);
    scroller.set_margin_bottom(40);
    scroller.set_margin_top(8);
    let stage = gtk::Overlay::builder().child(&scroller).vexpand(true).hexpand(true).build();
    stage.set_overflow(gtk::Overflow::Hidden);
    root.append(&stage);

    // (the picture's own size, as it was shown: fitted from it, never decoded again for it)
    let dims = Rc::new(Cell::new((1.0f64, 1.0f64)));
    let fit = {
        let (scroller, dims) = (scroller.downgrade(), dims.clone());
        move || -> (f64, f64) {
            let (iw, ih) = dims.get();
            let Some(scroller) = scroller.upgrade() else { return (iw, ih) };
            let (sw, sh) = (scroller.width().max(1) as f64, scroller.height().max(1) as f64);
            let k = (sw / iw).min(sh / ih);
            (iw * k, ih * k)
        }
    };
    // (zoom z about (px, py) in the scroller, as much of the picture under the pointer kept there)
    let set_zoom = {
        let (picture, scroller, zoom, fit) = (picture.downgrade(), scroller.downgrade(), zoom.clone(), fit.clone());
        Rc::new(move |z: f64, px: f64, py: f64| {
            let (Some(picture), Some(scroller)) = (picture.upgrade(), scroller.upgrade()) else { return };
            let z = z.clamp(1.0, ZOOM_MOST);
            let old = zoom.get();
            zoom.set(z);
            let (fw, fh) = fit();
            if z <= 1.0 {
                picture.set_size_request(-1, -1);
                picture.set_can_shrink(true);
                scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);
                return;
            }
            scroller.set_policy(gtk::PolicyType::Automatic, gtk::PolicyType::Automatic);
            picture.set_can_shrink(false);
            picture.set_size_request((fw * z) as i32, (fh * z) as i32);
            let (h, v) = (scroller.hadjustment(), scroller.vadjustment());
            let k = z / old;
            let (hx, vy) = ((h.value() + px) * k - px, (v.value() + py) * k - py);
            glib::idle_add_local_once(move || {
                h.set_value(hx);
                v.set_value(vy);
            });
        })
    };
    scroller.set_policy(gtk::PolicyType::Never, gtk::PolicyType::Never);

    let show = {
        let (picture, title, info, items, index, set_zoom, dims) =
            (picture.downgrade(), title.downgrade(), info.downgrade(), items.clone(), index.clone(), set_zoom.clone(), dims.clone());
        Rc::new(move |step: i64| {
            let (Some(picture), Some(title), Some(info)) = (picture.upgrade(), title.upgrade(), info.upgrade()) else { return };
            let n = items.len() as i64;
            if n == 0 {
                return;
            }
            let i = (index.get() as i64 + step).rem_euclid(n) as usize;
            index.set(i);
            let shown = &items[i];
            let tex = texture(shown);
            if let Some(t) = &tex {
                dims.set((t.width().max(1) as f64, t.height().max(1) as f64));
            }
            picture.set_paintable(tex.as_ref());
            title.set_label(shown.path.as_deref().unwrap_or(&shown.name));
            info.set_label(&tex.map_or_else(String::new, |t| {
                format!("{}×{} · {}", t.width(), t.height(), size_said(shown.data.len()))
            }));
            set_zoom(1.0, 0.0, 0.0);
        })
    };
    show(0);

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let close = {
        let (host, root, input, win, keys) = (
            host.downgrade(),
            root.downgrade(),
            gtk::prelude::GtkWindowExt::focus(&window).map(|w| w.downgrade()),
            window.downgrade(),
            keys.downgrade(),
        );
        // (its flight landed: taken off the window; OPEN and the keys were let go as it began to go)
        let _ = (&win, &keys);
        Rc::new(move || {
            if let (Some(host), Some(root)) = (host.upgrade(), root.upgrade())
                && root.parent().is_some()
            {
                host.remove_overlay(&root);
            }
            if let Some(input) = input.as_ref().and_then(|w| w.upgrade()) {
                input.grab_focus();
            }
        })
    };
    // (on its way in (true) or out, then done(): out of the picture clicked and back into it, while it's the one shown
    // and in sight (hidden meanwhile: the one image that moves), else out of the middle; what's behind it dimming and
    // coming back; at once with animations off)
    // (the flight on its way now, and its picture: turned back part way, it goes back from where it's got to)
    let flying: Rc<std::cell::RefCell<Option<(libadwaita::TimedAnimation, crate::lightbox_flight::Flight)>>> = Rc::default();
    // (what a flight hid shown again, its picture let go: as it lands, is turned back, or the view goes before it lands)
    let unhide = {
        let (host, picture, source, flying) = (host.downgrade(), picture.downgrade(), source.clone(), flying.clone());
        Rc::new(move || {
            if let Some((animation, flight)) = flying.borrow_mut().take() {
                animation.pause();
                if let Some(host) = host.upgrade()
                    && flight.parent().is_some()
                {
                    host.remove_overlay(&flight);
                }
            }
            if let Some(p) = picture.upgrade() {
                p.set_opacity(1.0);
            }
            if let Some(s) = &source {
                s.set_opacity(1.0);
            }
        })
    };
    let fly = {
        let (host, root, picture, scroller, source, index, dims, flying, unhide) =
            (host.downgrade(), root.downgrade(), picture.downgrade(), scroller.downgrade(), source.clone(), index.clone(), dims.clone(), flying.clone(), unhide.clone());
        Rc::new(move |opening: bool, done: Rc<dyn Fn()>| {
            let from_t = flying.borrow().as_ref().map(|(a, _)| a.value());
            unhide();
            let (Some(host), Some(root), Some(picture), Some(scroller)) = (host.upgrade(), root.upgrade(), picture.upgrade(), scroller.upgrade()) else {
                return done();
            };
            let texture = picture.paintable().and_downcast::<gdk::Texture>();
            let source = source.clone().filter(|_| index.get() == first);
            let Some(texture) = texture.filter(|_| libadwaita::is_animations_enabled(&root) && crate::lightbox_flight::fly_ms() > 0) else {
                root.set_opacity(1.0);
                return done();
            };
            root.set_can_target(opening);
            let flight = crate::lightbox_flight::Flight::new(&texture);
            host.add_overlay(&flight);
            picture.set_opacity(0.0);
            if let Some(s) = &source {
                s.set_opacity(0.0);
            }
            let frame = {
                let (host, root, flight, scroller, source, dims, texture) =
                    (host.downgrade(), root.downgrade(), flight.downgrade(), scroller.downgrade(), source.clone(), dims.clone(), texture.clone());
                move |t: f64| {
                    let (Some(host), Some(root), Some(flight), Some(scroller)) = (host.upgrade(), root.upgrade(), flight.upgrade(), scroller.upgrade()) else { return };
                    root.set_opacity(t);
                    // (where it's going: fitted in the view, in its middle; worked out each frame, as it's laid out)
                    let Some(b) = scroller.compute_bounds(&host) else { return };
                    let (iw, ih) = dims.get();
                    let k = (f64::from(b.width()) / iw).min(f64::from(b.height()) / ih);
                    let (w, h) = ((iw * k) as f32, (ih * k) as f32);
                    let to = (b.x() + (b.width() - w) / 2.0, b.y() + (b.height() - h) / 2.0, w, h);
                    let from = source.as_ref().and_then(|s| crate::lightbox_flight::where_from(s, host.upcast_ref(), &texture));
                    flight.set(t, from, to);
                }
            };
            let target = libadwaita::CallbackAnimationTarget::new(frame);
            let (a, b) = (from_t.unwrap_or(if opening { 0.0 } else { 1.0 }), if opening { 1.0 } else { 0.0 });
            let animation = libadwaita::TimedAnimation::new(&root, a, b, crate::lightbox_flight::fly_ms(), target);
            animation.set_easing(libadwaita::Easing::EaseInOutCubic);
            let unhide_done = unhide.clone();
            animation.connect_done(move |_| {
                unhide_done();
                done();
            });
            *flying.borrow_mut() = Some((animation.clone(), flight));
            // (next frame: counted from a frame's time, laid out by then)
            let weak = animation.downgrade();
            root.add_tick_callback(move |_, _| {
                if let Some(a) = weak.upgrade() {
                    a.play();
                }
                glib::ControlFlow::Break
            });
        })
    };
    let close = {
        let (finish, fly, set_zoom, closing, win, keys) =
            (close.clone(), fly.clone(), set_zoom.clone(), Rc::new(Cell::new(false)), window.downgrade(), keys.downgrade());
        Rc::new(move || {
            if closing.replace(true) {
                return;
            }
            // (going: a click on a picture opens it again at once, and the keys are the window's again)
            OPEN.with_borrow_mut(|o| {
                o.remove(&key);
            });
            if let (Some(win), Some(keys)) = (win.upgrade(), keys.upgrade()) {
                win.remove_controller(&keys);
            }
            set_zoom(1.0, 0.0, 0.0);
            let finish = finish.clone();
            fly(false, Rc::new(move || finish()));
        })
    };
    for (icon, step, align) in [("go-previous-symbolic", -1i64, gtk::Align::Start), ("go-next-symbolic", 1, gtk::Align::End)] {
        let arrow = gtk::Button::builder()
            .icon_name(icon)
            .halign(align)
            .valign(gtk::Align::Center)
            .margin_start(10)
            .margin_end(10)
            .css_classes(["circular", "osd", "lightbox-arrow"])
            .visible(items.len() > 1)
            .build();
        let show = show.clone();
        arrow.connect_clicked(move |_| show(step));
        stage.add_overlay(&arrow);
    }
    let current = {
        let (items, index) = (items.clone(), index.clone());
        move || items.get(index.get()).cloned()
    };
    let c = current.clone();
    copy_btn.connect_clicked(move |b| {
        if let Some(s) = c() {
            copy(b.upcast_ref(), &s);
        }
    });
    let c = current.clone();
    folder_btn.connect_clicked(move |b| {
        if let Some(s) = c() {
            launch(b.upcast_ref(), &s, true);
        }
    });
    let c = current.clone();
    open_btn.connect_clicked(move |b| {
        if let Some(s) = c() {
            launch(b.upcast_ref(), &s, false);
        }
    });
    let c = close.clone();
    close_btn.connect_clicked(move |_| c());

    // (a mouse wheel's notch zooms about the pointer; a trackpad's scroll goes round it, zoomed)
    let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES | gtk::EventControllerScrollFlags::DISCRETE);
    wheel.set_propagation_phase(gtk::PropagationPhase::Capture);
    let pointer = Rc::new(Cell::new((0.0, 0.0)));
    let (z, sz, p) = (zoom.clone(), set_zoom.clone(), pointer.clone());
    wheel.connect_scroll(move |c, _, dy| {
        let mouse = c.current_event().and_then(|e| e.device()).is_some_and(|d| d.source() == gdk::InputSource::Mouse);
        if !mouse && z.get() > 1.0 {
            return glib::Propagation::Proceed;
        }
        let (x, y) = p.get();
        sz(z.get() * if dy < 0.0 { ZOOM_WHEEL } else { 1.0 / ZOOM_WHEEL }, x, y);
        glib::Propagation::Stop
    });
    scroller.add_controller(wheel);
    let motion = gtk::EventControllerMotion::new();
    let p = pointer.clone();
    motion.connect_motion(move |_, x, y| p.set((x, y)));
    scroller.add_controller(motion);
    let pinch = gtk::GestureZoom::new();
    let from = Rc::new(Cell::new(1.0));
    let (z, f) = (zoom.clone(), from.clone());
    pinch.connect_begin(move |_, _| f.set(z.get()));
    let (sz, f, p) = (set_zoom.clone(), from.clone(), pointer.clone());
    pinch.connect_scale_changed(move |_, scale| {
        let (x, y) = p.get();
        sz(f.get() * scale, x, y);
    });
    scroller.add_controller(pinch);
    // (dragged, zoomed: gone round)
    let drag = gtk::GestureDrag::builder().button(gdk::BUTTON_PRIMARY).build();
    let start = Rc::new(Cell::new((0.0, 0.0)));
    let (s, sc) = (start.clone(), scroller.downgrade());
    drag.connect_drag_begin(move |_, _, _| {
        if let Some(sc) = sc.upgrade() {
            s.set((sc.hadjustment().value(), sc.vadjustment().value()));
        }
    });
    let (s, sc, z) = (start.clone(), scroller.downgrade(), zoom.clone());
    drag.connect_drag_update(move |_, dx, dy| {
        let Some(sc) = sc.upgrade() else { return };
        if z.get() > 1.0 {
            let (h0, v0) = s.get();
            sc.hadjustment().set_value(h0 - dx);
            sc.vadjustment().set_value(v0 - dy);
        }
    });
    scroller.add_controller(drag);
    // (a double click on the picture: zoomed in there, or fitted again; a click off it closes)
    let clicks = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
    let (z, sz, c) = (zoom.clone(), set_zoom.clone(), close.clone());
    let fitted = fit.clone();
    let sc = scroller.downgrade();
    clicks.connect_released(move |gesture, n, x, y| {
        let Some(sc) = sc.upgrade() else { return };
        let (fw, fh) = fitted();
        let (sw, sh) = (sc.width() as f64, sc.height() as f64);
        let on_picture = z.get() > 1.0 || ((x - sw / 2.0).abs() <= fw / 2.0 && (y - sh / 2.0).abs() <= fh / 2.0);
        if n == 2 && on_picture {
            sz(if z.get() > 1.0 { 1.0 } else { 2.5 }, x, y);
        } else if n == 1 && !on_picture {
            gesture.set_state(gtk::EventSequenceState::Claimed);
            c();
        }
    });
    scroller.add_controller(clicks);
    // (on the window, before anything in it, while it's open: the keys are its wherever the focus has gone)
    let (show_k, c, z, sz) = (show.clone(), close.clone(), zoom.clone(), set_zoom.clone());
    let sc = scroller.downgrade();
    keys.connect_key_pressed(move |_, key, _, _| {
        let Some(sc) = sc.upgrade() else { return glib::Propagation::Proceed };
        let middle = (sc.width() as f64 / 2.0, sc.height() as f64 / 2.0);
        match key {
            gdk::Key::Escape => c(),
            gdk::Key::Left if z.get() <= 1.0 => show_k(-1),
            gdk::Key::Right if z.get() <= 1.0 => show_k(1),
            gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => sz(z.get() * ZOOM_KEY, middle.0, middle.1),
            gdk::Key::minus | gdk::Key::KP_Subtract => sz(z.get() / ZOOM_KEY, middle.0, middle.1),
            gdk::Key::_0 | gdk::Key::KP_0 => sz(1.0, 0.0, 0.0),
            _ => return glib::Propagation::Proceed,
        }
        glib::Propagation::Stop
    });
    window.add_controller(keys);
    host.add_overlay(&root);
    OPEN.with_borrow_mut(|o| {
        o.insert(key);
    });
    root.set_opacity(0.0);
    // (gone before its flight lands (the window closed): what it hid shown again)
    let u = unhide.clone();
    root.connect_unrealize(move |_| u());
    root.grab_focus();
    fly(true, Rc::new(|| {}));
}
