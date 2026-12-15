//! A chat's pictures opened large over the window, as GTK's lightbox (lightbox.Lightbox, imageviews.ImageActions):
//! flown out of the picture clicked (out of the middle if it isn't in sight) as what's behind dims nearly away, and back
//! into it as it closes; a bar with its name, its size, Copy, Show in folder, Open and ✕; ← and → (and the side
//! arrows) step through every picture in the conversation; zoomed by a mouse wheel, a pinch, a double click, + and −
//! (0 fits it again), dragged or scrolled to go round it; a click off the picture, or Esc, closes it. And a picture's
//! own right-click menu: View, Copy image, Open with default app, Open in folder.

use std::{
    cell::RefCell,
    collections::HashMap,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::copy::say;
use gpui::{
    AnyElement, App, Bounds, Context, FocusHandle, InteractiveElement, IntoElement, MouseButton, ParentElement,
    Pixels, Point, ScrollDelta, StatefulInteractiveElement, Styled, Window, canvas, div, img,
    prelude::FluentBuilder, px,
};

use super::{
    Shell,
    view::{column, icon, row},
};

/// A picture as it's shown and acted on: its bytes, what it's called, and the file it came from if there is one. A
/// file's bytes can be left empty (a folder's pictures, Files): read as it's shown (Lightbox::read_shown).
#[derive(Clone)]
pub struct Shown {
    pub data: Arc<[u8]>,
    pub name: String,
    pub path: Option<String>,
    /// The web address it was fetched from (a picture a reply names on the web): Open in Browser.
    pub url: Option<String>,
}

const ZOOM_MOST: f32 = 8.;
const ZOOM_KEY: f32 = 1.5;
const ZOOM_WHEEL: f32 = 1.25;
/// Coming out of the middle: this much smaller as it starts to show (ZoomPicture.FROM_MIDDLE).
const FROM_MIDDLE: f32 = 0.08;
/// The stage's margins round the picture: its sides, above (under the bar) and below; and the bar's height.
const SIDE: f32 = 56.;
const ABOVE: f32 = 8.;
const BELOW: f32 = 40.;
const BAR: f32 = 50.;

/// How long a flight takes (BAUDE_LIGHTBOX_FLY_MS, as GTK's; 0: none).
fn fly() -> Duration {
    Duration::from_millis(
        std::env::var("BAUDE_LIGHTBOX_FLY_MS").ok().and_then(|v| v.parse().ok()).unwrap_or(240),
    )
}

thread_local! {
    /// Where each chat picture is drawn this frame (window coordinates), by its key, and where those in sight were
    /// last frame: what a flight starts from (one scrolled out of sight isn't there: out of the middle then).
    static PLACES: RefCell<HashMap<String, Bounds<Pixels>>> = RefCell::default();
    /// The well whose pictures are being drawn (scope): their keys its own.
    static SCOPE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static LAST: RefCell<HashMap<String, Bounds<Pixels>>> = RefCell::default();
    /// The picture a flight is flying out of or into: hidden in its card meanwhile (the one image that moves).
    static FLYING: RefCell<Option<String>> = const { RefCell::new(None) };
    /// The picture just clicked and where (window coordinates): its flight starts there (BaudeInternal#687).
    static CLICKED: RefCell<Option<(String, Point<Pixels>)>> = const { RefCell::new(None) };
}

/// A new frame of the chat: last frame's pictures kept as where they are, this frame's taken afresh.
pub fn new_frame() {
    let now = PLACES.with_borrow_mut(std::mem::take);
    LAST.with_borrow_mut(|last| *last = now);
}

/// The large view's state.
pub struct Lightbox {
    items: Vec<Shown>,
    /// Each picture's size, read once.
    sizes: Vec<(f32, f32)>,
    /// Where the focus was as it opened: given back as it closes (the box you write in, mostly).
    before: Option<FocusHandle>,
    /// Which opening this is: a closing's timer only takes away the view it closed.
    generation: u64,
    at: usize,
    /// The one opened, and its picture's key in the chat (flown from and back into while it's the one shown).
    first: usize,
    source: Option<String>,
    zoom: f32,
    /// Where the picture's middle is from the stage's, zoomed.
    pan: Point<f32>,
    opened: Instant,
    closing: Option<Instant>,
    /// Where its picture was as it was opened, checked against the click (BaudeInternal#687: a key drawn twice, or a
    /// row measured out of sight, flew it in from elsewhere): the flight out of it starts here.
    from: Option<Bounds<Pixels>>,
    /// A press on the stage: where, the pan then, and whether it's moved since (a drag, not a click).
    press: Option<(Point<Pixels>, Point<f32>, bool)>,
    focus: FocusHandle,
}

impl Lightbox {
    /// The picture shown read from its file if it wasn't yet (Files' pictures: a folder's not read all at once).
    fn read_shown(&mut self) {
        let Some(shown) = self.items.get_mut(self.at) else { return };
        if !shown.data.is_empty() {
            return;
        }
        let Some(bytes) = shown.path.as_ref().and_then(|p| std::fs::read(p).ok()) else { return };
        shown.data = Arc::from(bytes);
        if let Some(size) = self.sizes.get_mut(self.at) {
            *size = dims(&shown.data);
        }
    }
}

/// A folder's pictures (paths) as the large view goes through them, each read as it's shown.
pub(super) fn files(paths: &[String]) -> Vec<Shown> {
    paths
        .iter()
        .map(|p| Shown { data: Arc::from(Vec::new()), name: client_core::side_panel::files::base(p), path: Some(p.clone()), url: None })
        .collect()
}

fn ease(t: f32) -> f32 {
    // (in and out, cubic: libadwaita's EaseInOutCubic)
    if t < 0.5 { 4. * t * t * t } else { 1. - (-2. * t + 2.).powi(3) / 2. }
}

fn lerp(a: Bounds<Pixels>, b: Bounds<Pixels>, t: f32) -> Bounds<Pixels> {
    let m = |x: Pixels, y: Pixels| x + (y - x) * t;
    Bounds {
        origin: Point { x: m(a.origin.x, b.origin.x), y: m(a.origin.y, b.origin.y) },
        size: gpui::Size { width: m(a.size.width, b.size.width), height: m(a.size.height, b.size.height) },
    }
}

/// Its size in pixels, read from its bytes' header.
pub(super) fn dims(data: &[u8]) -> (f32, f32) {
    // (an SVG's from its own size: it has no raster header)
    if is_svg(data) {
        return resvg::usvg::Tree::from_data(data, &resvg::usvg::Options::default())
            .map_or((1., 1.), |t| (t.size().width().max(1.), t.size().height().max(1.)));
    }
    image::ImageReader::new(std::io::Cursor::new(data))
        .with_guessed_format()
        .ok()
        .and_then(|r| r.into_dimensions().ok())
        .map_or((1., 1.), |(w, h)| (w.max(1) as f32, h.max(1) as f32))
}

/// Whether the bytes are an SVG's (text, an <svg> in its first kilobyte).
fn is_svg(data: &[u8]) -> bool {
    let head = &data[..data.len().min(1024)];
    std::str::from_utf8(head).is_ok_and(|t| t.trim_start().starts_with('<') && t.contains("<svg"))
}

/// What gpui's to read the bytes as (Files' pictures can be any of the kinds it reads, not only what tools send).
pub(super) fn format_of(data: &[u8]) -> gpui::ImageFormat {
    if is_svg(data) {
        return gpui::ImageFormat::Svg;
    }
    match image::guess_format(data) {
        Ok(image::ImageFormat::Jpeg) => gpui::ImageFormat::Jpeg,
        Ok(image::ImageFormat::Gif) => gpui::ImageFormat::Gif,
        Ok(image::ImageFormat::WebP) => gpui::ImageFormat::Webp,
        Ok(image::ImageFormat::Bmp) => gpui::ImageFormat::Bmp,
        Ok(image::ImageFormat::Tiff) => gpui::ImageFormat::Tiff,
        Ok(image::ImageFormat::Ico) => gpui::ImageFormat::Ico,
        Ok(image::ImageFormat::Pnm) => gpui::ImageFormat::Pnm,
        _ => gpui::ImageFormat::Png,
    }
}

/// gpui's image of it, made once per picture (by its bytes).
pub(super) fn image_of(shown: &Shown) -> Arc<gpui::Image> {
    thread_local!(static MADE: RefCell<Vec<(std::sync::Weak<[u8]>, Arc<gpui::Image>)>> = RefCell::default());
    MADE.with_borrow_mut(|made| {
        made.retain(|(b, _)| b.strong_count() > 0);
        if let Some((_, i)) = made.iter().find(|(b, _)| b.upgrade().is_some_and(|b| Arc::ptr_eq(&b, &shown.data))) {
            return Arc::clone(i);
        }
        let i = Arc::new(gpui::Image::from_bytes(format_of(&shown.data), shown.data.to_vec()));
        made.push((Arc::downgrade(&shown.data), Arc::clone(&i)));
        i
    })
}

fn size_said(n: usize) -> String {
    if n >= 1_000_000 {
        say("images.size_mb", &[("mb", format!("{:.1}", n as f64 / 1e6).as_str().into())])
    } else {
        say("images.size_kb", &[("kb", format!("{}", (n as f64 / 1e3).ceil() as u64).as_str().into())])
    }
}

/// A file of it: the one it came from, else its bytes written to the temporary folder (opened or shown in its folder).
fn file_of(shown: &Shown) -> Option<std::path::PathBuf> {
    if let Some(path) = shown.path.as_deref().filter(|p| std::path::Path::new(p).is_file()) {
        return Some(path.into());
    }
    let ext = match format_of(&shown.data) {
        gpui::ImageFormat::Jpeg => "jpg",
        gpui::ImageFormat::Gif => "gif",
        gpui::ImageFormat::Webp => "webp",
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
    Some(path)
}

pub fn copy(shown: &Shown, cx: &mut App) {
    cx.write_to_clipboard(gpui::ClipboardItem::new_image(&image_of(shown)));
}

pub fn launch(shown: &Shown, folder: bool, cx: &mut App) {
    if let Some(path) = file_of(shown) {
        if folder { cx.reveal_path(&path) } else { cx.open_with_system(&path) }
    }
}

/// f run with the pictures it draws kept as well's: each pane's pictures its own (the same chat in two panes: a flight
/// out of one's picture hides that one, flies from where that one is).
pub fn scope<R>(well: u32, f: impl FnOnce() -> R) -> R {
    let was = SCOPE.with(|s| s.replace(well));
    let done = f();
    SCOPE.with(|s| s.set(was));
    done
}

/// A chat picture's element made one to click (to view large) and right-click (its menu), as make_image_interactive
/// did: its place kept for a flight out of it; hidden while one flies out of or into it.
pub fn interactive(
    el: gpui::Stateful<gpui::Div>,
    key: String,
    me: Shown,
    shell: gpui::WeakEntity<Shell>,
) -> AnyElement {
    interactive_among(el, key, me, None, shell)
}

/// interactive, the large view stepping through `among` (what's attached) rather than the conversation's pictures.
pub fn interactive_among(
    el: gpui::Stateful<gpui::Div>,
    key: String,
    me: Shown,
    among: Option<Vec<Shown>>,
    shell: gpui::WeakEntity<Shell>,
) -> AnyElement {
    // (the well's own: scope)
    let key = format!("{}:{key}", SCOPE.with(std::cell::Cell::get));
    use gpui_kit::menu::{ContextMenuExt, PopupMenuItem};
    let tip = say("images.click_tip", &[("name", me.path.clone().unwrap_or_else(|| me.name.clone()).as_str().into())]);
    let flying = FLYING.with_borrow(|f| f.as_deref() == Some(key.as_str()));
    let (k, m, s, a) = (key.clone(), me.clone(), shell.clone(), among.clone());
    let place = key.clone();
    el.relative()
        .cursor(gpui_kit::text::PICTURE_CURSOR)
        .when(flying, |el| el.opacity(0.))
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        .child(
            canvas(
                move |bounds, _, _| {
                    PLACES.with_borrow_mut(|p| {
                        p.insert(place.clone(), bounds);
                    })
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .on_click(move |ev, window, cx| {
            if ev.click_count() <= 1 {
                // (a pointer's click: where it was; a key's (no pointer): none, its picture's drawn place used)
                let at = (!matches!(ev, gpui::ClickEvent::Keyboard(_))).then(|| ev.position());
                CLICKED.with_borrow_mut(|c| *c = at.map(|at| (k.clone(), at)));
                let _ = s.update(cx, |this, cx| this.open_picture_among(&m, a.clone(), Some(k.clone()), window, cx));
            }
        })
        .context_menu(move |menu, _, _| {
            let (m1, m2, m3, m4) = (me.clone(), me.clone(), me.clone(), me.clone());
            let (s1, k1, a1) = (shell.clone(), key.clone(), among.clone());
            menu.item(PopupMenuItem::new(say("common.view", &[])).on_click(move |_, window, cx| {
                let _ = s1.update(cx, |this, cx| this.open_picture_among(&m1, a1.clone(), Some(k1.clone()), window, cx));
            }))
            .item(PopupMenuItem::new(say("images.copy_image", &[])).on_click(move |_, _, cx| copy(&m2, cx)))
            .item(PopupMenuItem::new(say("images.open_with_default_app", &[])).on_click(move |_, _, cx| launch(&m3, false, cx)))
            .item(PopupMenuItem::new(say("images.open_in_folder", &[])).on_click(move |_, _, cx| launch(&m4, true, cx)))
            // (a web picture's: the original where it came from (imageviews.image_menu))
            .when_some(me.url.clone(), |menu, url| {
                menu.item(PopupMenuItem::new(say("images.open_in_browser", &[])).on_click(move |_, _, cx| cx.open_url(&url)))
            })
        })
        .into_any_element()
}

impl Shell {
    /// Every picture of what's drawn, in order (the large view steps through them).
    pub(super) fn pictures(&self) -> Vec<Shown> {
        use client_core::history::{ChatBlock, ToolCall};
        let mut out = Vec::new();
        let take = |out: &mut Vec<Shown>, tool: &ToolCall| {
            out.extend(tool.images.iter().map(|i| shown_of(tool, i)));
        };
        for block in self.shown.iter() {
            match block.as_ref() {
                ChatBlock::Tool(tool) => take(&mut out, tool),
                ChatBlock::Tools(run) => run.calls().for_each(|t| take(&mut out, t)),
                // (those the person sent, where they are among the rest)
                ChatBlock::Pictures(images) => out.extend(images.iter().map(shown_sent)),
                _ => {}
            }
        }
        out
    }

    /// me opened large, among the conversation's pictures (alone if it isn't one of them), flown out of its picture.
    pub(super) fn open_picture(&mut self, me: &Shown, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picture_among(me, None, key, window, cx);
    }

    /// A picture a reply names on the web viewed large: fetched off the main thread (client_core::links'
    /// fetch_web_image, as both heads fetch them), then shown, its address kept for Open in Browser; one that won't
    /// come said.
    pub(super) fn open_web_picture(&mut self, url: String, cx: &mut Context<Self>) {
        let fetch = url.clone();
        let task = self.runtime.spawn_blocking(move || client_core::links::fetch_web_image(&fetch));
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            let got = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = handle.update(cx, |_, window, cx| {
                // (what came isn't a picture (a page, nothing): said, not shown blank)
                let got = got.and_then(|data| {
                    (!data.is_empty() && (is_svg(&data) || image::guess_format(&data).is_ok()))
                        .then_some(data)
                        .ok_or_else(|| say("images.not_a_picture", &[("url", url.as_str().into())]))
                });
                let _ = weak.update(cx, |this, cx| match got {
                    Ok(data) => {
                        let name = url.rsplit('/').next().filter(|n| !n.is_empty()).map(|n| n.split(['?', '#']).next().unwrap_or(n).to_owned()).unwrap_or_else(|| say("images.untitled", &[]));
                        let shown = Shown { data: Arc::from(data), name, path: None, url: Some(url.clone()) };
                        this.open_picture_among(&shown, None, None, window, cx);
                    }
                    Err(why) => {
                        this.failure = Some(why);
                        cx.notify();
                    }
                });
            });
        })
        .detach();
    }

    /// open_picture among `among` if it's given (what's attached), else among the conversation's pictures.
    pub(super) fn open_picture_among(
        &mut self,
        me: &Shown,
        among: Option<Vec<Shown>>,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // (the click this open came from, if it did: taken now, whatever happens, so a later open never reads it)
        let clicked = CLICKED.with_borrow_mut(Option::take);
        if self.lightbox.as_ref().is_some_and(|l| l.closing.is_none()) {
            return;
        }
        let all = among.unwrap_or_else(|| self.pictures());
        let (items, at) = match all.iter().position(|s| Arc::ptr_eq(&s.data, &me.data)) {
            Some(at) => (all, at),
            None => (vec![me.clone()], 0),
        };
        let focus = cx.focus_handle();
        let before = window.focused(cx);
        window.focus(&focus, cx);
        let generation = self.lightbox.as_ref().map_or(0, |l| l.generation + 1);
        // (where it flies out of: its picture as drawn, if the click was in it; else a small square at the click; else
        // (opened from a menu, a key) its picture as drawn)
        let clicked = clicked.filter(|(k, _)| Some(k) == key.as_ref()).map(|(_, at)| at);
        // (the frame just drawn first, the one before if it wasn't in it)
        let drawn = key.as_ref().and_then(|k| PLACES.with_borrow(|p| p.get(k).copied()).or_else(|| LAST.with_borrow(|p| p.get(k).copied())));
        let from = match (drawn, clicked) {
            (Some(b), Some(at)) if b.contains(&at) => Some(b),
            (_, Some(at)) => Some(Bounds { origin: Point { x: at.x - px(24.), y: at.y - px(24.) }, size: gpui::size(px(48.), px(48.)) }),
            (drawn, None) => drawn,
        };
        let mut lightbox = Lightbox {
            from,
            sizes: items.iter().map(|s| dims(&s.data)).collect(),
            before,
            generation,
            items,
            at,
            first: at,
            source: key,
            zoom: 1.,
            pan: Point::default(),
            opened: Instant::now(),
            closing: None,
            press: None,
            focus,
        };
        lightbox.read_shown();
        self.lightbox = Some(lightbox);
        cx.notify();
    }

    fn lightbox_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.lightbox.as_mut() else { return };
        if l.closing.is_some() {
            return;
        }
        l.zoom = 1.;
        l.pan = Point::default();
        // (the focus given back at once: typing goes to where it was as the view flies home)
        if let Some(before) = l.before.take() {
            window.focus(&before, cx);
        }
        // (from where it's got to, if it's still on its way in: as long back as it's come)
        let gone = l.opened.elapsed().min(fly());
        l.closing = Some(Instant::now() - (fly() - gone));
        let generation = l.generation;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(gone).await;
            let _ = weak.update(cx, |this, cx| {
                if this.lightbox.as_ref().is_some_and(|l| l.closing.is_some() && l.generation == generation) {
                    this.lightbox = None;
                    FLYING.with_borrow_mut(|f| *f = None);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn lightbox_step(&mut self, step: i64, cx: &mut Context<Self>) {
        if let Some(l) = self.lightbox.as_mut().filter(|l| l.closing.is_none()) {
            let n = l.items.len() as i64;
            if n > 0 {
                l.at = (l.at as i64 + step).rem_euclid(n) as usize;
                l.read_shown();
                l.zoom = 1.;
                l.pan = Point::default();
            }
        }
        cx.notify();
    }

    /// Zoomed to z about the point at (in window coordinates), as much of the picture under it kept there.
    fn lightbox_zoom(&mut self, z: f32, at: Option<Point<Pixels>>, window: &Window, cx: &mut Context<Self>) {
        let stage = stage(window);
        let Some(l) = self.lightbox.as_mut().filter(|l| l.closing.is_none()) else { return };
        let z = z.clamp(1., ZOOM_MOST);
        let k = z / l.zoom;
        let middle = stage.center();
        let at = at.unwrap_or(middle);
        let (cx0, cy0) = (f32::from(middle.x) + l.pan.x, f32::from(middle.y) + l.pan.y);
        let (px0, py0) = (f32::from(at.x), f32::from(at.y));
        l.zoom = z;
        l.pan = Point { x: px0 + (cx0 - px0) * k - f32::from(middle.x), y: py0 + (cy0 - py0) * k - f32::from(middle.y) };
        clamp(l, stage);
        cx.notify();
    }

    /// The large view, while it's open (or flying back into its picture).
    pub(super) fn lightbox_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        // (a picture clicked in Files: opened among its folder's, out of the middle)
        if let Some((paths, at)) = self.side.files.update(cx, |files, _| files.take_lightbox()) {
            let items = files(&paths);
            if let Some(me) = items.get(at).cloned() {
                self.open_picture_among(&me, Some(items), None, window, cx);
            }
        }
        let l = self.lightbox.as_ref()?;
        let shown = l.items.get(l.at)?.clone();
        let n = l.items.len();
        // (how far it's flown: 0 in the picture clicked, 1 open)
        let t = match l.closing {
            Some(at) => 1. - (at.elapsed().as_secs_f32() / fly().as_secs_f32().max(0.001)).min(1.),
            None => (l.opened.elapsed().as_secs_f32() / fly().as_secs_f32().max(0.001)).min(1.),
        };
        let flying = if fly().is_zero() { false } else { t < 1. || l.closing.is_some() };
        if flying {
            window.request_animation_frame();
        }
        let e = if fly().is_zero() { if l.closing.is_some() { 0. } else { 1. } } else { ease(t) };
        let source = l.source.clone().filter(|_| l.at == l.first);
        FLYING.with_borrow_mut(|f| *f = source.clone().filter(|_| flying));
        let stage_box = stage(window);
        let (iw, ih) = l.sizes.get(l.at).copied().unwrap_or((1., 1.));
        let fit = (f32::from(stage_box.size.width) / iw).min(f32::from(stage_box.size.height) / ih);
        let (w, h) = (iw * fit * l.zoom, ih * fit * l.zoom);
        let middle = stage_box.center();
        let to = Bounds {
            origin: Point { x: middle.x + px(l.pan.x - w / 2.), y: middle.y + px(l.pan.y - h / 2.) },
            size: gpui::size(px(w), px(h)),
        };
        // (where it flies from: its picture in the chat, if it was drawn; else out of the middle, a little smaller)
        // (opening: where it was clicked (from, checked); closing: where its picture is now, if that's still near there)
        let now = source.as_ref().and_then(|k| LAST.with_borrow(|p| p.get(k).copied()));
        // (only while it's the picture it was opened on: paged to another, that one fades as before)
        let opened_on = l.from.filter(|_| l.at == l.first);
        let from = if l.closing.is_none() {
            opened_on.or(now)
        } else if opened_on.is_none() {
            now
        } else {
            match (now, opened_on) {
                (Some(now), Some(was)) if now.intersects(&was) || was.size.width <= px(48.) => Some(now),
                (Some(_), Some(was)) => Some(was),
                (now, was) => now.or(was),
            }
        };
        let (rect, opacity) = match from {
            Some(from) if flying => (lerp(from, to, e), 1.),
            _ if flying => {
                let k = 1. - FROM_MIDDLE * (1. - e);
                let (sw, sh) = (to.size.width * k, to.size.height * k);
                (
                    Bounds {
                        origin: Point { x: to.origin.x + (to.size.width - sw) / 2., y: to.origin.y + (to.size.height - sh) / 2. },
                        size: gpui::size(sw, sh),
                    },
                    e,
                )
            }
            _ => (to, 1.),
        };
        let title = shown.path.clone().unwrap_or_else(|| shown.name.clone());
        let info = format!("{}×{} · {}", iw as u32, ih as u32, size_said(shown.data.len()));
        let focus = l.focus.clone();
        let button = |id: &'static str, label: String, tip: String| {
            // (as tall as Close beside them, 34, as Adwaita's buttons are: in line (BaudeInternal#683))
            div()
                .id(id)
                .h(px(34.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(6.))
                .cursor_pointer()
                .bg(gpui::white().opacity(0.1))
                .hover(|s| s.bg(gpui::white().opacity(0.18)))
                .child(label)
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        };
        let (s1, s2, s3) = (shown.clone(), shown.clone(), shown.clone());
        // (clear of the Mac's close, minimise and zoom buttons at the window's corner, as the header is: its title was
        // under them; full screen, they're hidden)
        let bar = row()
            .h(px(BAR))
            .gap(px(8.))
            .pl(px(frontend_gpui::header::start_inset(window.is_fullscreen()).max(16.)))
            .pr(px(12.))
            .pt(px(4.))
            .opacity(e)
            .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::BOLD).child(title))
            .child(div().text_color(gpui::white().opacity(0.7)).child(info))
            .child(button("lightbox-copy", say("common.copy", &[]), say("images.copy_image", &[])).on_click(move |_, _, cx| copy(&s1, cx)))
            .child(
                button("lightbox-folder", say("images.show_in_folder", &[]), say("images.open_its_folder", &[]))
                    .on_click(move |_, _, cx| launch(&s2, true, cx)),
            )
            .child(
                button("lightbox-open", say("common.open", &[]), say("images.open_with_the_default_app", &[]))
                    .on_click(move |_, _, cx| launch(&s3, false, cx)),
            )
            // (one fetched from the web: Open in Browser, its original there (lightbox.py's browser button))
            .when_some(shown.url.clone(), |bar, url| {
                bar.child(
                    button("lightbox-browser", say("images.open_in_browser", &[]), say("images.open_original_in_browser", &[]))
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                )
            })
            .child(
                div()
                    .id("lightbox-close")
                    .size(px(34.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_full()
                    .cursor_pointer()
                    .bg(gpui::white().opacity(0.1))
                    .hover(|s| s.bg(gpui::white().opacity(0.18)))
                    .child(icon("adwaita/window-close-symbolic.svg").text_color(gpui::white()))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("images.close", &[])).build(window, cx))
                    .on_click(cx.listener(|this, _, window, cx| this.lightbox_close(window, cx))),
            );
        let viewport = window.viewport_size();
        let arrows: Vec<Bounds<Pixels>> = if n > 1 {
            [px(10.), viewport.width - px(54.)]
                .into_iter()
                .map(|x| Bounds { origin: Point { x, y: middle.y - px(22.) }, size: gpui::size(px(44.), px(44.)) })
                .collect()
        } else {
            Vec::new()
        };
        let arrow = |id: &'static str, path: &'static str, step: i64| {
            div()
                .id(id)
                .absolute()
                .top(middle.y - px(22.))
                .size(px(44.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_full()
                .cursor_pointer()
                .opacity(e)
                .bg(gpui::black().opacity(0.55))
                .hover(|s| s.bg(gpui::black().opacity(0.75)))
                .child(icon(path).text_color(gpui::white()))
                .on_click(cx.listener(move |this, _, _, cx| this.lightbox_step(step, cx)))
        };
        // (inside the stage, which clips it zoomed; flying, it's drawn over the whole window)
        let inner = if flying { Point::default() } else { stage_box.origin };
        let picture = img(image_of(&shown))
            .absolute()
            .left(rect.origin.x - inner.x)
            .top(rect.origin.y - inner.y)
            .w(rect.size.width)
            .h(rect.size.height)
            .opacity(opacity);
        Some(
            div()
                .id("chat-lightbox")
                .absolute()
                .top_0()
                .left_0()
                .size_full()
                .occlude()
                .track_focus(&focus)
                .text_color(gpui::white())
                .bg(gpui::black().opacity(0.94 * e))
                .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                    let zoom = this.lightbox.as_ref().map_or(1., |l| l.zoom);
                    match ev.keystroke.key.as_str() {
                        "escape" => this.lightbox_close(window, cx),
                        "left" if zoom <= 1. => this.lightbox_step(-1, cx),
                        "right" if zoom <= 1. => this.lightbox_step(1, cx),
                        "+" | "=" => this.lightbox_zoom(zoom * ZOOM_KEY, None, window, cx),
                        "-" => this.lightbox_zoom(zoom / ZOOM_KEY, None, window, cx),
                        "0" => this.lightbox_zoom(1., None, window, cx),
                        _ => return,
                    }
                    cx.stop_propagation();
                }))
                // (a mouse wheel's notch zooms about the pointer; a trackpad's scroll goes round it, zoomed)
                .on_scroll(cx.listener(|this, ev: &gpui::ScrollEvent, window, cx| {
                    let zoom = this.lightbox.as_ref().map_or(1., |l| l.zoom);
                    // (a wheel's notch zooms, and a smooth scroll while it's fitted; zoomed, a smooth scroll goes round)
                    match ev.delta {
                        ScrollDelta::Lines(d) if d.y != 0. => {
                            this.lightbox_zoom(zoom * if d.y > 0. { ZOOM_WHEEL } else { 1. / ZOOM_WHEEL }, Some(ev.position), window, cx)
                        }
                        ScrollDelta::Pixels(d) if zoom <= 1. && d.y != px(0.) => {
                            this.lightbox_zoom(zoom * (1. + f32::from(d.y) / 200.).max(0.5), Some(ev.position), window, cx)
                        }
                        ScrollDelta::Pixels(d) if zoom > 1. => {
                            let stage = stage(window);
                            if let Some(l) = this.lightbox.as_mut().filter(|l| l.closing.is_none()) {
                                l.pan.x += f32::from(d.x);
                                l.pan.y += f32::from(d.y);
                                clamp(l, stage);
                            }
                            cx.notify();
                        }
                        _ => {}
                    }
                }))
                .on_pinch(cx.listener(|this, ev: &gpui::PinchEvent, window, cx| {
                    let zoom = this.lightbox.as_ref().map_or(1., |l| l.zoom);
                    this.lightbox_zoom(zoom * (1. + ev.delta), Some(ev.position), window, cx);
                }))
                // (a press: dragged, zoomed, it goes round it; let go where it was pressed, a click: off the picture it
                // closes; twice on it, zoomed in there or fitted again)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, _| {
                    if let Some(l) = this.lightbox.as_mut().filter(|l| l.closing.is_none()) {
                        // (one on the bar or a side arrow is theirs: no drag, no click on the stage)
                        let on_control = ev.position.y < px(BAR) || arrows.iter().any(|a| a.contains(&ev.position));
                        l.press = (!on_control).then_some((ev.position, l.pan, false));
                    }
                }))
                .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                    let stage = stage(window);
                    let Some(l) = this.lightbox.as_mut() else { return };
                    let Some((at, pan, moved)) = l.press.as_mut() else { return };
                    if ev.pressed_button != Some(MouseButton::Left) {
                        l.press = None;
                        return;
                    }
                    let (dx, dy) = (f32::from(ev.position.x - at.x), f32::from(ev.position.y - at.y));
                    if dx.abs() + dy.abs() > 3. {
                        *moved = true;
                    }
                    if l.zoom > 1. && *moved {
                        let start = *pan;
                        l.pan = Point { x: start.x + dx, y: start.y + dy };
                        clamp(l, stage);
                        cx.notify();
                    }
                }))
                .on_mouse_up(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseUpEvent, window, cx| {
                    let Some(l) = this.lightbox.as_mut() else { return };
                    let Some((_, _, moved)) = l.press.take() else { return };
                    if moved {
                        return;
                    }
                    let on_picture = l.zoom > 1. || to.contains(&ev.position);
                    if ev.click_count == 2 && on_picture {
                        let z = if l.zoom > 1. { 1. } else { 2.5 };
                        this.lightbox_zoom(z, Some(ev.position), window, cx);
                    } else if ev.click_count == 1 && !on_picture {
                        this.lightbox_close(window, cx);
                    }
                }))
                .child(column().size_full().child(bar))
                .map(|el| {
                    if flying {
                        el.child(picture)
                    } else {
                        el.child(
                            div()
                                .absolute()
                                .left(stage_box.origin.x)
                                .top(stage_box.origin.y)
                                .w(stage_box.size.width)
                                .h(stage_box.size.height)
                                .overflow_hidden()
                                .child(picture),
                        )
                    }
                })
                .when(n > 1, |el| {
                    el.child(arrow("lightbox-prev", "adwaita/go-previous-symbolic.svg", -1).left(px(10.)))
                        .child(arrow("lightbox-next", "adwaita/go-next-symbolic.svg", 1).right(px(10.)))
                })
                .into_any_element(),
        )
    }
}

/// A picture the person sent, as it's shown (it came with no file's name).
pub fn shown_sent(image: &client_core::history::ToolImage) -> Shown {
    Shown { data: Arc::clone(&image.data), name: say("images.untitled", &[]), path: None, url: None }
}

/// A tool's picture as the large view shows it: named for the file it read, if it read one.
pub fn shown_of(tool: &client_core::history::ToolCall, image: &client_core::history::ToolImage) -> Shown {
    let path = client_core::tool_view::read_path(tool);
    Shown {
        data: Arc::clone(&image.data),
        name: path
            .as_deref()
            .map(|p| p.rsplit('/').next().unwrap_or(p).to_owned())
            .unwrap_or_else(|| say("images.untitled", &[])),
        path,
        url: None,
    }
}

/// Where the picture's fitted: the window less the bar and the margins round it.
fn stage(window: &Window) -> Bounds<Pixels> {
    let size = window.viewport_size();
    Bounds {
        origin: Point { x: px(SIDE), y: px(BAR + ABOVE) },
        size: gpui::size(
            (size.width - px(2. * SIDE)).max(px(40.)),
            (size.height - px(BAR + ABOVE + BELOW)).max(px(40.)),
        ),
    }
}

/// The pan kept so a zoomed picture always covers the stage it's larger than, and stays in its middle where it isn't.
fn clamp(l: &mut Lightbox, stage: Bounds<Pixels>) {
    let Some(&(iw, ih)) = l.sizes.get(l.at) else { return };
    let (sw, sh) = (f32::from(stage.size.width), f32::from(stage.size.height));
    let fit = (sw / iw).min(sh / ih);
    let (w, h) = (iw * fit * l.zoom, ih * fit * l.zoom);
    let room = |big: f32, small: f32| ((big - small) / 2.).max(0.);
    let (rx, ry) = (room(w, sw), room(h, sh));
    l.pan.x = l.pan.x.clamp(-rx, rx);
    l.pan.y = l.pan.y.clamp(-ry, ry);
}

