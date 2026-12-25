//! A chat's pictures opened large over the window, Baude's and Record's (LargeViewHost: what each app says of its own):
//! flown out of the picture clicked (out of the middle if it isn't in sight) as what's behind dims nearly away, and back
//! into it as it closes; a bar with its name, its size, Copy, Show in folder, Open and ✕; ← and → (and the side
//! arrows) step through every picture in the conversation; zoomed by a mouse wheel, a pinch, a double click, + and −
//! (0 fits it again), dragged or scrolled to go round it; a click off the picture, or Esc, closes it. And a picture's
//! own right-click menu: View, Copy image, Open with default app, Open in folder. A video, a sound or a PDF a reply links
//! (linked_media.rs) is one of them too: played or read there, brought here first if it's another host's.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, atomic::{AtomicU64, Ordering}},
    time::{Duration, Instant},
};

use client_core::{copy::say, linked_media::Kind};
use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Pixels, Point, ScrollDelta, StatefulInteractiveElement, Styled, Task, WeakEntity, Window, canvas, div, img,
    prelude::FluentBuilder, px,
};

use crate::link_menu::LinkMenu as _;
use crate::{
    media::{self, File, Media, pdf::PdfView, play::{self, Playing}},
    picture::is_svg,
    ui::{column, icon, row},
};

type Bytes = Arc<client_core::encoded::Encoded>;

/// A window with a large view: where it's kept, and what only the app knows of the pictures it shows. What's not said
/// is an app's whose pictures are all this machine's or the web's.
pub trait LargeViewHost: Sized + 'static {
    /// What the app keeps with the view while it's open (Baude's voice card).
    type Panel: 'static;

    fn large(&self) -> &Option<Lightbox<Self::Panel>>;
    fn large_mut(&mut self) -> &mut Option<Lightbox<Self::Panel>>;
    /// Said for a moment (a picture copied).
    fn large_said(&mut self, said: String, cx: &mut Context<Self>);
    /// Said of a picture that couldn't be had.
    fn large_failed(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>);

    /// Every picture the view steps through, where what opens it says none.
    fn pictures(&self) -> Vec<Shown> {
        Vec::new()
    }
    /// A host's file brought here, if it's small enough to be fetched unasked.
    fn light_file(&self, _from: (String, String), _path: PathBuf, _cx: &mut Context<Self>) -> Task<Option<PathBuf>> {
        Task::ready(None)
    }
    /// A file to be read or played (got: how much of it has come).
    fn media(&self, file: &File, _got: Arc<AtomicU64>, _cx: &mut Context<Self>) -> Task<Result<Media, String>> {
        Task::ready(Ok(Media::Here(file.path.clone())))
    }
    /// A sound's or a video's player.
    fn player(file: &File, media: Media, _shell: &WeakEntity<Self>, cx: &mut App) -> Entity<Playing> {
        let (kind, media) = (file.kind, std::cell::Cell::new(Some(media)));
        let path = file.path.clone();
        cx.new(|_| Playing::new(kind, Duration::ZERO, move |_: &mut App| Task::ready(Ok(media.take().unwrap_or_else(|| Media::Here(path.clone()))))))
    }
    /// A sound's shape, and a file's preview, if they've been made.
    fn peaks(_file: &File) -> Vec<f32> {
        Vec::new()
    }
    fn preview(_file: &File) -> Option<Bytes> {
        None
    }
    /// A picture still to be fetched: asked for; Some(whether it failed), None: it's here.
    fn need_picture(&mut self, _path: &str, _cx: &mut Context<Self>) -> Option<bool> {
        None
    }
    /// What to give the focus back to once a view opened now closes.
    fn focus_before(&mut self, window: &Window, cx: &App) -> Option<FocusHandle> {
        window.focused(cx)
    }
    /// Escape pressed in it (held: still down).
    fn large_escape(&mut self, held: bool, window: &mut Window, cx: &mut Context<Self>) {
        if !held {
            self.lightbox_close(window, cx);
        }
    }
    /// What the app draws over the view's corner (its button made as the view's are, this far from the bottom).
    fn large_corner(&self, _button: impl FnOnce() -> gpui::Stateful<gpui::Div>, _bottom: f32, _window: &Window, _cx: &mut Context<Self>) -> Option<AnyElement> {
        None
    }
    /// One opened in its default app: a host's is brought here for it.
    fn open_outside(&mut self, shown: &Shown, cx: &mut Context<Self>) {
        launch(shown, false, cx);
    }
    fn show_in_files(&mut self, _path: &std::path::Path, _cx: &mut Context<Self>) {}
}

/// A picture as it's shown and acted on: its bytes, what it's called, and the file it came from if there is one. A
/// file's bytes can be left empty (a folder's pictures, Files): read as it's shown (Lightbox::read_shown).
#[derive(Clone, Default)]
pub struct Shown {
    pub data: Bytes,
    pub name: String,
    pub path: Option<String>,
    /// The host path is on, with the chat there that read it: None, this machine.
    pub from: Option<(String, String)>,
    /// The web address it was fetched from (a picture a reply names on the web): Open in Browser.
    pub url: Option<String>,
    /// A file a reply links, or one of Files' that isn't a picture: data's its preview, drawn till it's open.
    pub media: Option<File>,
}

impl Shown {
    /// A picture Markdown shows by its source: a file's whole path, or a web address; read as it's shown.
    pub fn at(src: &str) -> Option<Self> {
        let named = |from: &str| Some(from.rsplit('/').next()?.split(['?', '#']).next()?.to_owned()).filter(|n| !n.is_empty());
        let untitled = || say("images.untitled", &[]);
        if client_core::links::web_image_ok(src) {
            return Some(Self { name: named(src).unwrap_or_else(untitled), url: Some(src.to_owned()), ..Self::default() });
        }
        // (as Markdown finds it: only a file:// address is escaped)
        let path = if src.starts_with("file://") { client_core::linked_media::whole_path(src)? } else { PathBuf::from(src) };
        if !path.is_absolute() {
            return None;
        }
        let name = path.file_name().map_or_else(untitled, |n| n.to_string_lossy().into_owned());
        Some(Self { name, path: Some(path.to_string_lossy().into_owned()), ..Self::default() })
    }

    pub fn same(&self, other: &Self) -> bool {
        match (&self.media, &other.media) {
            (Some(a), Some(b)) => a == b,
            (None, None) => Arc::ptr_eq(&self.data, &other.data),
            _ => false,
        }
    }

    /// The file it came from, if that's on this machine.
    pub fn file(&self) -> Option<&std::path::Path> {
        self.path.as_deref().filter(|_| self.from.is_none()).map(std::path::Path::new)
    }

    /// It's this machine's: its file's, or it came with none.
    fn here(&self) -> bool {
        self.from.is_none() && self.media.as_ref().is_none_or(|f| f.from.is_none())
    }

    fn kind(&self) -> Kind {
        self.media.as_ref().map_or(Kind::Image, |f| f.kind)
    }

    /// Its size as it's fitted in the view, in pixels.
    fn size(&self) -> (f32, f32) {
        match self.kind() {
            Kind::Image => dims(&self.data),
            _ if !self.data.is_empty() => dims(&self.data),
            Kind::Pdf => (77., 100.),
            _ => (1280., 720.),
        }
    }
}

/// The pictures a Markdown text shows, in order, each source as Markdown reads it.
pub fn sources(text: &str) -> Vec<String> {
    use pulldown_cmark::{Event, Options, Parser, Tag};
    let parser = Parser::new_ext(text, Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TASKLISTS);
    parser.filter_map(|e| if let Event::Start(Tag::Image { dest_url, .. }) = e { Some(dest_url.into_string()) } else { None }).collect()
}

/// A picture's file read: only a file (never a device or a pipe a text names), and only a picture.
fn read_picture(path: &str) -> Result<Vec<u8>, String> {
    let name = || path.rsplit('/').next().unwrap_or(path).to_owned();
    let not_fetched = |why: String| media::not_fetched(&name(), &why);
    let cant = || say("linked_media.not_a_pdf", &[("name", name().as_str().into())]);
    if !std::fs::metadata(path).map_err(|e| not_fetched(e.to_string()))?.is_file() {
        return Err(cant());
    }
    let data = std::fs::read(path).map_err(|e| not_fetched(e.to_string()))?;
    if crate::picture::is_picture(&data) { Ok(data) } else { Err(cant()) }
}

/// What a linked file is in the view.
pub enum Stage {
    /// Being brought here (how much of it has come) and read.
    Coming(Arc<AtomicU64>, Task<()>),
    /// A picture: drawn as any other.
    Picture,
    Playing(Entity<Playing>),
    Pages(Entity<PdfView>),
    Failed(String),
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

/// How long a flight takes (BAUDE_LIGHTBOX_FLY_MS; 0: none, as with the system set to reduce motion).
fn fly(cx: &App) -> Duration {
    if cx.reduce_motion() {
        return Duration::ZERO;
    }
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

/// The pictures as last drawn, by their keys, top to bottom (the voice:click-media scene).
#[cfg(feature = "snapshot")]
pub fn places() -> Vec<(String, Bounds<Pixels>)> {
    let mut all: Vec<_> = PLACES.with_borrow(|p| p.iter().map(|(k, b)| (k.clone(), *b)).collect());
    all.sort_by(|(a, x), (b, y)| f32::from(x.origin.y).total_cmp(&f32::from(y.origin.y)).then_with(|| a.cmp(b)));
    all
}

fn toolbar_button(id: &'static str) -> gpui::Stateful<gpui::Div> {
    row().id(id).h(px(34.)).px(px(12.)).rounded(px(6.)).cursor_pointer()
        .bg(gpui::white().opacity(0.1))
        .hover(|s| s.bg(gpui::white().opacity(0.18)))
}

/// The large view's state.
pub struct Lightbox<P = ()> {
    /// The window it's over (the Baude window, or a frame's with a chat in it): drawn in it alone, its keys that one's.
    pub window: gpui::AnyWindowHandle,
    /// Opened from a dialog (a Markdown file's): drawn over it. Else under any that opens later.
    over_dialog: bool,
    /// The app's own, gone with the view.
    pub panel: Option<P>,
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
    /// The linked file shown, as far as it's opened; None: a picture that isn't one.
    pub stage: Option<Stage>,
    /// The file the picture shown was read from, where that's a better copy of it than the chat has (Shell::original):
    /// drawn in its place, copied for it.
    full: Option<Bytes>,
}

impl<P> Lightbox<P> {
    /// Whether it's drawn over the window's dialogs.
    pub fn over_dialog(&self) -> bool {
        self.over_dialog
    }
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
pub fn dims(data: &Bytes) -> (f32, f32) {
    // (an SVG's from its own size: it has no raster header)
    if is_svg(data) {
        return resvg::usvg::Tree::from_data(data, &resvg::usvg::Options::default())
            .map_or((1., 1.), |t| (t.size().width().max(1.), t.size().height().max(1.)));
    }
    crate::picture::size(data).map_or((1., 1.), |(w, h)| (w.max(1) as f32, h.max(1) as f32))
}

pub fn size_said(n: usize) -> String {
    client_core::size::said(Some(n as f64), client_core::size::Bytes::Image)
}

/// A file of it: the one it came from, else its bytes written to the temporary folder (opened or shown in its folder).
fn file_of(shown: &Shown) -> Option<std::path::PathBuf> {
    if let Some(path) = shown.file().filter(|p| p.is_file()) {
        return Some(path.into());
    }
    crate::picture::kept(&shown.data)
}

/// It copied: the file it came from, if that's the better copy of it (Shell::original), and said.
pub fn copy<H: LargeViewHost>(shown: &Shown, shell: &WeakEntity<H>, cx: &mut App) {
    let _ = shell.update(cx, |this, cx| {
        let full = this.large().as_ref().filter(|l| l.items.get(l.at).is_some_and(|s| s.same(shown))).and_then(|l| l.full.clone());
        let file = shown.media.as_ref().and_then(File::local);
        let original = if full.is_some() || file.is_some() { Task::ready(full) } else { this.original(shown, cx) };
        let own = Arc::clone(&shown.data);
        cx.spawn(async move |weak, cx| {
            // (a linked picture's own file: what's held is its preview)
            let whole = match file {
                Some(file) => cx.background_spawn(async move { std::fs::read(file).ok() }).await,
                None => None,
            };
            let data = match whole {
                Some(data) => data,
                None => original.await.unwrap_or(own).to_vec(),
            };
            let _ = weak.update(cx, |this, cx| {
                crate::picture::copy(data, cx);
                this.large_said(say("images.copied", &[]), cx);
            });
        })
        .detach();
    });
}

/// It opened in the app the system opens it with.
pub fn open_outside<H: LargeViewHost>(shown: &Shown, shell: &WeakEntity<H>, cx: &mut App) {
    let _ = shell.update(cx, |this, cx| this.open_outside(shown, cx));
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

/// A picture that isn't drawn by interactive (one in Markdown) clicked at a point: the view opened with key next flies
/// out of there.
pub fn clicked(key: &str, at: Point<Pixels>) {
    CLICKED.with_borrow_mut(|c| *c = Some((key.to_owned(), at)));
}

/// The well being drawn: kept by what's made later in the frame (a preview, as it comes in sight), to be made as its own.
pub fn well() -> u32 {
    SCOPE.with(std::cell::Cell::get)
}

/// A chat picture's element made one to click (to view large) and right-click (its menu), as make_image_interactive
/// did: its place kept for a flight out of it; hidden while one flies out of or into it.
pub fn interactive<H: LargeViewHost>(
    el: gpui::Stateful<gpui::Div>,
    key: String,
    me: Shown,
    shell: WeakEntity<H>,
) -> AnyElement {
    interactive_among(el, key, me, None, shell)
}

/// interactive, the large view stepping through `among` (what's attached) rather than the conversation's pictures.
pub fn interactive_among<H: LargeViewHost>(
    el: gpui::Stateful<gpui::Div>,
    key: String,
    me: Shown,
    among: Option<Vec<Shown>>,
    shell: WeakEntity<H>,
) -> AnyElement {
    // (the well's own: scope)
    let key = format!("{}:{key}", well());
    let tip = say("images.click_tip", &[("name", me.path.clone().unwrap_or_else(|| me.name.clone()).as_str().into())]);
    let flying = FLYING.with_borrow(|f| f.as_deref() == Some(key.as_str()));
    let (k, m, s, a) = (key.clone(), me.clone(), shell.clone(), among.clone());
    let place = key.clone();
    let el = el
        .relative()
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
            // (its corner said: absolute alone leaves it where the flow would, under the picture)
            .absolute()
            .inset_0()
            .size_full(),
        )
        .on_click(move |ev, window, cx| {
            // (one in a line that opens on a click too: only it)
            cx.stop_propagation();
            if ev.click_count() <= 1 {
                // (a pointer's click: where it was; a key's (no pointer): none, its picture's drawn place used)
                let at = (!matches!(ev, gpui::ClickEvent::Keyboard(_))).then(|| ev.position());
                CLICKED.with_borrow_mut(|c| *c = at.map(|at| (k.clone(), at)));
                let _ = s.update(cx, |this, cx| this.open_picture_among(&m, a.clone(), Some(k.clone()), window, cx));
            }
        });
    with_menu(el, me, among, Some(key), shell).into_any_element()
}

/// el right-clicked: me's menu. View (a video or a sound: Play), Copy image, Open with default app, Open in folder (one
/// of this machine's), a linked file's Open in Files and Copy Path, a web picture's Open in Browser.
pub fn with_menu<H: LargeViewHost>(
    el: gpui::Stateful<gpui::Div>,
    me: Shown,
    among: Option<Vec<Shown>>,
    key: Option<String>,
    shell: WeakEntity<H>,
) -> impl IntoElement {
    use gpui_kit::menu::{ContextMenuExt, PopupMenuItem};
    el.context_menu(move |menu, _, _| {
        let (m1, m2, m3, m4) = (me.clone(), me.clone(), me.clone(), me.clone());
        let (s1, s2, s3, k1, a1) = (shell.clone(), shell.clone(), shell.clone(), key.clone(), among.clone());
        let plays = matches!(me.kind(), Kind::Video | Kind::Audio);
        let view = if plays { say("linked_media.play", &[]) } else { say("common.view", &[]) };
        let menu = menu
            .item(PopupMenuItem::new(view).on_click(move |_, window, cx| {
                let _ = s1.update(cx, |this, cx| this.open_picture_among(&m1, a1.clone(), k1.clone(), window, cx));
            }))
            // (a linked picture's, once its preview's come: what's copied is read then)
            .when(me.kind() == Kind::Image && me.media.as_ref().is_none_or(|f| f.local().is_some()), |menu| {
                menu.item(PopupMenuItem::new(say("images.copy_image", &[])).on_click(move |_, _, cx| copy(&m2, &s2, cx)))
            })
            .item(PopupMenuItem::new(say("images.open_with_default_app", &[])).on_click(move |_, _, cx| open_outside(&m3, &s3, cx)))
            .when(me.here(), |menu| {
                menu.item(PopupMenuItem::new(say("images.open_in_folder", &[])).on_click(move |_, _, cx| launch(&m4, true, cx)))
            });
        // (a web picture's: the original where it came from)
        let menu = menu.when_some(me.url.clone(), |menu, url| {
            crate::link_menu::items(client_core::links::Copied::Link(url)).into_iter().fold(menu, gpui_kit::menu::PopupMenu::item)
        });
        menu.when_some(me.media.clone(), |menu, file| {
            let (shell, path) = (shell.clone(), file.path.clone());
            menu.item(PopupMenuItem::new(say("linked_media.open_in_files", &[])).on_click(move |_, _, cx| {
                let _ = shell.update(cx, |this, cx| this.show_in_files(&path, cx));
            }))
            .item(PopupMenuItem::new(say("code_view.copy_path", &[])).on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(file.path.to_string_lossy().into_owned()));
            }))
        })
    })
}

/// The large view itself, for every window that has one.
pub trait LargeView: LargeViewHost {
    /// me opened large, among the conversation's pictures (alone if it isn't one of them), flown out of its picture.
    fn open_picture(&mut self, me: &Shown, key: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.open_picture_among(me, None, key, window, cx);
    }

    /// A picture a reply names on the web viewed large: fetched off the main thread (client_core::links'
    /// fetch_web_image, as both heads fetch them), then shown, its address kept for Open in Browser; one that won't
    /// come said.
    fn open_web_picture(&mut self, url: String, window: &mut Window, cx: &mut Context<Self>) {
        // (clicked in a document: wanted while it's open, never brought up over what's done after it's closed)
        let of_dialog = gpui_kit::WindowExt::has_active_dialog(window, cx);
        let fetch = url.clone();
        let task = cx.background_spawn(async move { client_core::links::fetch_web_image(&fetch) });
        let handle = window.window_handle();
        cx.spawn(async move |weak, cx| {
            let got = task.await;
            let _ = handle.update(cx, |_, window, cx| {
                if of_dialog && !gpui_kit::WindowExt::has_active_dialog(window, cx) {
                    return;
                }
                // (what came isn't a picture (a page, nothing): said, not shown blank)
                let got = got.and_then(|data| {
                    crate::picture::is_picture(&data)
                        .then_some(data)
                        .ok_or_else(|| say("images.not_a_picture", &[("url", url.as_str().into())]))
                });
                let _ = weak.update(cx, |this, cx| match got {
                    Ok(data) => {
                        let name = url.rsplit('/').next().filter(|n| !n.is_empty()).map(|n| n.split(['?', '#']).next().unwrap_or(n).to_owned()).unwrap_or_else(|| say("images.untitled", &[]));
                        let shown = Shown { data: Arc::new(data.into()), name, url: Some(url.clone()), ..Shown::default() };
                        this.open_picture_among(&shown, None, None, window, cx);
                    }
                    Err(why) => this.large_failed(why, window, cx),
                });
            });
        })
        .detach();
    }

    /// open_picture among `among` if it's given (what's attached), else among the conversation's pictures.
    fn open_picture_among(
        &mut self,
        me: &Shown,
        among: Option<Vec<Shown>>,
        key: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // (the click this open came from, if it did: taken now, whatever happens, so a later open never reads it)
        let clicked = CLICKED.with_borrow_mut(Option::take);
        let here = window.window_handle();
        if let Some(l) = self.large_mut().as_mut().filter(|l| l.closing.is_none()) {
            if l.window == here {
                return;
            }
            // (one open in another window: this one instead, that window's keys back where they were)
            let (there, before) = (l.window, l.before.take());
            cx.defer(move |cx| {
                let _ = there.update(cx, |_, window, cx| match before {
                    Some(before) => window.focus(&before, cx),
                    None => window.blur(cx),
                });
            });
        }
        let mut all = among.unwrap_or_else(|| self.pictures());
        let (items, at) = match all.iter().position(|s| s.same(me)) {
            Some(at) => {
                all[at] = me.clone();
                (all, at)
            }
            None => (vec![me.clone()], 0),
        };
        let focus = cx.focus_handle();
        let before = self.focus_before(window, cx);
        window.focus(&focus, cx);
        let generation = self.large().as_ref().map_or(0, |l| l.generation + 1);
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
        let lightbox = Lightbox {
            window: here,
            panel: None,
            over_dialog: gpui_kit::WindowExt::has_active_dialog(window, cx),
            from,
            sizes: items.iter().map(Shown::size).collect(),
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
            stage: None,
            full: None,
        };
        *self.large_mut() = Some(lightbox);
        self.lightbox_enter(cx);
        cx.notify();
    }

    /// The file a picture was read from, where that's a better copy of it (client_core::pictures::original: a tool's is
    /// made smaller for the model); a host's brought here for it, if it's small enough to be fetched unasked.
    fn original(&self, shown: &Shown, cx: &mut Context<Self>) -> Task<Option<Bytes>> {
        let Some(path) = shown.path.clone().filter(|_| shown.media.is_none() && shown.url.is_none() && !shown.data.is_empty()) else {
            return Task::ready(None);
        };
        let own = Arc::clone(&shown.data);
        let file = match &shown.from {
            None => Task::ready(Some(PathBuf::from(path))),
            Some(from) => self.light_file(from.clone(), path.into(), cx),
        };
        cx.background_spawn(async move { client_core::pictures::original(&own, &file.await?).map(|full| Arc::new(full.into())) })
    }

    /// The picture shown drawn from its original once that's read, if there's a better one: the same picture, so where it
    /// is, its zoom and what's looked at stay; only sharper.
    fn sharpen(&mut self, cx: &mut Context<Self>) {
        // (this view of it, by its keys' handle: an earlier one's, read late, isn't this one's)
        let Some((shown, focus, at)) = self.large().as_ref().and_then(|l| Some((l.items.get(l.at)?.clone(), l.focus.clone(), l.at))) else { return };
        let original = self.original(&shown, cx);
        cx.spawn(async move |weak, cx| {
            let Some(full) = original.await else { return };
            let _ = weak.update(cx, |this, cx| {
                let Some(l) = this.large_mut().as_mut().filter(|l| l.focus == focus && l.at == at && l.closing.is_none()) else { return };
                l.sizes[at] = dims(&full);
                l.full = Some(full);
                cx.notify();
            });
        })
        .detach();
    }

    /// The file now shown opened, if it's a linked one: brought here, then a picture drawn whole, a video or a sound
    /// played, a PDF's pages.
    fn resume_ask_picture(&mut self, path: &str, cx: &mut Context<Self>) {
        if self.large().as_ref().is_some_and(|l| l.items[l.at].path.as_deref() == Some(path)) {
            self.lightbox_enter(cx);
        }
    }

    fn lightbox_enter(&mut self, cx: &mut Context<Self>) {
        play::hush(cx);
        if let Some(l) = self.large().as_ref().filter(|l| !l.items.is_empty()) {
            let n = l.items.len();
            let paths = [l.at, (l.at + 1) % n, (l.at + n - 1) % n].map(|i| l.items[i].path.clone());
            let pending = paths.map(|p| p.and_then(|path| self.need_picture(&path, cx)));
            if let Some(failed) = pending[0] {
                if let Some(l) = self.large_mut().as_mut() {
                    l.stage = failed.then(|| Stage::Failed(format!("⊠ {}", l.items[l.at].name)));
                }
                return;
            }
        }
        let Some(l) = self.large_mut().as_mut() else { return };
        l.stage = None;
        l.full = None;
        let Some(shown) = l.items.get(l.at) else { return };
        // (its own size again, till a better copy's read again)
        if shown.media.is_none() && !shown.data.is_empty() {
            l.sizes[l.at] = shown.size();
        }
        let Some(file) = shown.media.clone() else {
            if !shown.data.is_empty() {
                return self.sharpen(cx);
            }
            // (a picture known by where it is only: read, or fetched from the web, as it's shown)
            let (path, url, name) = (shown.path.clone(), shown.url.clone(), shown.name.clone());
            if path.is_none() && url.is_none() {
                return;
            }
            let at = l.at;
            let focus = l.focus.clone();
            cx.spawn(async move |weak, cx| {
                let result = cx.background_spawn(async move {
                    match (path, url) {
                        (Some(path), _) => read_picture(&path),
                        (None, url) => {
                            let url = url.unwrap_or_default();
                            let data = client_core::links::fetch_web_image(&url).map_err(|why| media::not_fetched(&name, &why))?;
                            if crate::picture::is_picture(&data) { Ok(data) } else { Err(say("images.not_a_picture", &[("url", url.as_str().into())])) }
                        }
                    }
                }).await;
                let _ = weak.update(cx, |this, cx| {
                    let Some(l) = this.large_mut().as_mut().filter(|l| l.at == at && l.focus == focus) else {
                        return;
                    };
                    let bytes = match result {
                        Ok(bytes) => bytes,
                        Err(why) => {
                            l.stage = Some(Stage::Failed(why));
                            cx.notify();
                            return;
                        }
                    };
                    l.items[at].data = Arc::new(bytes.into());
                    l.sizes[at] = dims(&l.items[at].data);
                    cx.notify();
                });
            })
            .detach();
            return;
        };
        let (generation, at) = (l.generation, l.at);
        let got = Arc::new(AtomicU64::new(0));
        let brought = self.media(&file, Arc::clone(&got), cx);
        let kind = file.kind;
        let task = cx.spawn(async move |weak, cx| {
            let read = |path: PathBuf| async move { std::fs::read(path).map(|data| Arc::new(client_core::encoded::Encoded::from(data))).map_err(|e| e.to_string()) };
            let ready = match brought.await {
                Ok(Media::Here(path)) if kind == Kind::Image => cx.background_spawn(read(path.clone())).await.map(|data| (Media::Here(path), Some(data))),
                Ok(media) => Ok((media, None)),
                Err(why) => Err(why),
            };
            let _ = weak.update(cx, |this, cx| {
                let shell = cx.entity().downgrade();
                let Some(l) = this.large_mut().as_mut().filter(|l| l.generation == generation && l.at == at && l.closing.is_none()) else { return };
                l.stage = Some(match ready {
                    Err(why) => Stage::Failed(media::not_fetched(&file.name(), &why)),
                    Ok((_, Some(data))) => {
                        l.sizes[at] = dims(&data);
                        l.items[at].data = data;
                        Stage::Picture
                    }
                    Ok((Media::Here(path), None)) if kind == Kind::Pdf => Stage::Pages(cx.new(|cx| PdfView::new(&path, cx))),
                    Ok((media, None)) => {
                        // (a sound's the same one its card plays: it goes on from there)
                        let playing = Self::player(&file, media, &shell, cx);
                        playing.update(cx, |p, cx| p.play(cx));
                        cx.observe(&playing, |_, _, cx| cx.notify()).detach();
                        Stage::Playing(playing)
                    }
                });
                cx.notify();
            });
        });
        if let Some(l) = self.large_mut().as_mut() {
            l.stage = Some(Stage::Coming(got, task));
        }
        // (how much of it has come, a few times a second)
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let coming = weak.update(cx, |this, cx| {
                    let coming = this.large().as_ref().is_some_and(|l| {
                        l.generation == generation && l.at == at && l.closing.is_none() && matches!(l.stage, Some(Stage::Coming(..)))
                    });
                    if coming {
                        cx.notify();
                    }
                    coming
                });
                if !coming.unwrap_or(false) {
                    return;
                }
            }
        })
        .detach();
    }

    /// A palette or dialog dismissed over a viewer returns its keys to that
    /// viewer. A closing viewer has already restored the previous focus.
    fn lightbox_focus(&self, window: &Window) -> Option<&FocusHandle> {
        self.large().as_ref().filter(|l| l.closing.is_none() && l.window == window.window_handle()).map(|l| &l.focus)
    }

    /// Whether it's over window, open or on its way back.
    fn lightbox_over(&self, window: &Window) -> bool {
        self.large().as_ref().is_some_and(|l| l.window == window.window_handle())
    }

    /// What's shown and how far it's got (the voice:click-media scene).
    #[cfg(feature = "snapshot")]
    fn lightbox_scene(&self, cx: &gpui::App) -> Option<(String, &'static str)> {
        let l = self.large().as_ref()?;
        let shown = l.items.get(l.at)?;
        let state = match &l.stage {
            None if shown.data.is_empty() => "opening",
            None | Some(Stage::Picture) => "picture",
            Some(Stage::Coming(..)) => "opening",
            Some(Stage::Failed(_)) => "failed",
            Some(Stage::Playing(p)) => p.read(cx).scene().0,
            Some(Stage::Pages(p)) if p.read(cx).failed() => "failed",
            Some(Stage::Pages(p)) => if p.read(cx).drawn() { "pages" } else { "opening" },
        };
        Some((shown.name.clone(), state))
    }

    /// What's shown is a picture: zoomed and gone round.
    fn lightbox_zooms(&self) -> bool {
        self.large().as_ref().and_then(|l| l.items.get(l.at)).is_some_and(|s| s.kind() == Kind::Image)
    }

    fn lightbox_close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(l) = self.large_mut().as_mut() else { return };
        if l.closing.is_some() {
            return;
        }
        l.zoom = 1.;
        l.pan = Point::default();
        l.stage = None;
        play::hush(cx);
        let Some(l) = self.large_mut().as_mut() else { return };
        // (the focus given back at once: typing goes to where it was as the view flies home)
        if let Some(before) = l.before.take() {
            window.focus(&before, cx);
        }
        // (from where it's got to, if it's still on its way in: as long back as it's come)
        let gone = l.opened.elapsed().min(fly(cx));
        l.closing = Some(Instant::now() - (fly(cx) - gone));
        let generation = l.generation;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(gone).await;
            let _ = weak.update(cx, |this, cx| {
                if this.large().as_ref().is_some_and(|l| l.closing.is_some() && l.generation == generation) {
                    *this.large_mut() = None;
                    FLYING.with_borrow_mut(|f| *f = None);
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn lightbox_step(&mut self, step: i64, cx: &mut Context<Self>) {
        if let Some(l) = self.large_mut().as_mut().filter(|l| l.closing.is_none()) {
            let n = l.items.len() as i64;
            if n > 0 {
                l.at = (l.at as i64 + step).rem_euclid(n) as usize;
                l.zoom = 1.;
                l.pan = Point::default();
                self.lightbox_enter(cx);
            }
        }
        cx.notify();
    }

    /// Zoomed to z about the point at (in window coordinates), as much of the picture under it kept there.
    fn lightbox_zoom(&mut self, z: f32, at: Option<Point<Pixels>>, window: &Window, cx: &mut Context<Self>) {
        let stage = stage(window);
        if !self.lightbox_zooms() {
            return;
        }
        let Some(l) = self.large_mut().as_mut().filter(|l| l.closing.is_none()) else { return };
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

    /// The large view, while it's open (or flying back into its picture): over the dialogs or under them, asked for each.
    fn large_view(&mut self, over_dialog: bool, window: &mut Window, cx: &mut Context<Self>) -> Option<AnyElement> {
        let l = self.large().as_ref().filter(|l| l.window == window.window_handle() && l.over_dialog == over_dialog)?;
        let shown = l.items.get(l.at)?.clone();
        let n = l.items.len();
        // (how far it's flown: 0 in the picture clicked, 1 open)
        let t = match l.closing {
            Some(at) => 1. - (at.elapsed().as_secs_f32() / fly(cx).as_secs_f32().max(0.001)).min(1.),
            None => (l.opened.elapsed().as_secs_f32() / fly(cx).as_secs_f32().max(0.001)).min(1.),
        };
        let flying = if fly(cx).is_zero() { false } else { t < 1. || l.closing.is_some() };
        if flying {
            window.request_animation_frame();
        }
        let e = if fly(cx).is_zero() { if l.closing.is_some() { 0. } else { 1. } } else { ease(t) };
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
        let kind = shown.kind();
        let full = l.full.clone();
        let bytes = shown.media.as_ref().map_or(full.as_ref().unwrap_or(&shown.data).len(), |f| f.size as usize);
        let whole = matches!(l.stage, None | Some(Stage::Picture));
        let info = if kind == Kind::Image && whole { format!("{}×{} · {}", iw as u32, ih as u32, size_said(bytes)) } else { size_said(bytes) };
        let title = shown.media.as_ref().filter(|f| f.from.is_some()).map_or(title, |f| f.path.to_string_lossy().into_owned());
        // (nothing of it yet, or ever: nothing to copy; opened only if its file's there)
        let had = shown.media.is_some() || !shown.data.is_empty();
        let opens = had || shown.file().is_some_and(std::path::Path::is_file);
        let here = shown.here() && opens;
        let shell = cx.entity().downgrade();
        let focus = l.focus.clone();
        let zoomed = l.zoom > 1.;
        let button = |id: &'static str, label: String, tip: String| {
            toolbar_button(id)
                .child(label)
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
        };
        let (s1, s2, s3) = (shown.clone(), shown.clone(), shown.clone());
        let to_copy = shell.clone();
        // (clear of the Mac's close, minimise and zoom buttons at the window's corner, as the header is: its title was
        // under them; full screen, they're hidden)
        let bar = row()
            .h(px(BAR))
            .gap(px(8.))
            .pl(px(crate::header::start_inset(window.is_fullscreen()).max(16.)))
            .pr(px(12.))
            .pt(px(4.))
            .opacity(e)
            .child(div().flex_1().min_w_0().truncate().font_weight(gpui::FontWeight::BOLD).child(title))
            .when(bytes > 0, |bar| bar.child(div().text_color(gpui::white().opacity(0.7)).child(info)))
            .when(kind == Kind::Image && whole && had, |bar| bar.child(button("lightbox-copy", say("common.copy", &[]), say("images.copy_image", &[])).on_click(move |_, _, cx| copy(&s1, &to_copy, cx))))
            .when(here, |bar| {
                bar.child(
                    button("lightbox-folder", say("images.show_in_folder", &[]), say("images.open_its_folder", &[]))
                        .on_click(move |_, _, cx| launch(&s2, true, cx)),
                )
            })
            .when(opens, |bar| bar.child(
                button("lightbox-open", say("common.open", &[]), say("images.open_with_the_default_app", &[]))
                    .on_click(move |_, _, cx| open_outside(&s3, &shell, cx)),
            ))
            // (one fetched from the web: Open in Browser, its original there)
            .when_some(shown.url.clone(), |bar, url| {
                bar.child(
                    button("lightbox-browser", say("images.open_in_browser", &[]), say("images.open_original_in_browser", &[]))
                        .link_menu(url.as_str())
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
        // (a video's looping GIF by its path: played a frame at a time, as in the ask behind it)
        let looping = shown.file().filter(|p| crate::looping_video::is_looping(p));
        let opened = if flying { None } else { self.lightbox_opened(&shown, to, stage_box, window, cx) };
        let controls = opened.as_ref().is_some_and(|(_, controls)| controls.is_some());
        // (decoded for how large it's shown open, not on its way there; a linked one's preview till its file's decoded)
        let drawn = || {
            let meanwhile = match &full {
                Some(_) => Some(Arc::clone(&shown.data)),
                None => shown.media.as_ref().and_then(Self::preview),
            };
            crate::picture::source_at(full.as_ref().unwrap_or(&shown.data), to.size.height, meanwhile)
        };
        let picture = img(looping.map_or_else(drawn, |gif| gif.to_owned().into()))
            .absolute()
            .left(rect.origin.x - inner.x)
            .top(rect.origin.y - inner.y)
            .w(rect.size.width)
            .h(rect.size.height)
            .opacity(opacity);
        // (one with no preview: its icon, till it's open)
        let picture = if shown.data.is_empty() && looping.is_none() {
            div()
                .absolute()
                .left(rect.origin.x - inner.x)
                .top(rect.origin.y - inner.y)
                .w(rect.size.width)
                .h(rect.size.height)
                .opacity(opacity)
                .flex()
                .items_center()
                .justify_center()
                .child(if shown.media.is_none() && shown.path.is_some() {
                    crate::picture::loading(cx)()
                } else {
                    icon(media::icon(kind)).size(px(96.)).text_color(gpui::white().opacity(0.8)).into_any_element()
                })
                .into_any_element()
        } else {
            picture.into_any_element()
        };
        let viewer = div()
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
                    let zoom = this.large().as_ref().map_or(1., |l| l.zoom);
                    let key = ev.keystroke.key.as_str();
                    match this.large().as_ref().and_then(|l| l.stage.as_ref()) {
                        Some(Stage::Playing(p)) if key == "space" => {
                            if !ev.is_held {
                                p.clone().update(cx, |p, cx| p.toggle(cx));
                            }
                            return cx.stop_propagation();
                        }
                        Some(Stage::Pages(pages)) if pages.clone().update(cx, |p, cx| p.key(key, cx)) => return cx.stop_propagation(),
                        _ => {}
                    }
                    match key {
                        "escape" => {
                            this.large_escape(ev.is_held, window, cx);
                        }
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
                    let zoom = this.large().as_ref().map_or(1., |l| l.zoom);
                    // (a wheel's notch zooms, and a smooth scroll while it's fitted; zoomed, a smooth scroll goes round)
                    match ev.delta {
                        ScrollDelta::Lines(d) if d.y != 0. => {
                            this.lightbox_zoom(zoom * if d.y > 0. { ZOOM_WHEEL } else { 1. / ZOOM_WHEEL }, Some(ev.position), window, cx)
                        }
                        ScrollDelta::Pixels(d) if zoom <= 1. && d.y != px(0.) => {
                            this.lightbox_zoom(zoom * (1. + f32::from(d.y) / 200.).max(0.5), Some(ev.position), window, cx)
                        }
                        ScrollDelta::Pixels(d) if zoom > 1. && this.lightbox_zooms() => {
                            let stage = stage(window);
                            if let Some(l) = this.large_mut().as_mut().filter(|l| l.closing.is_none()) {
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
                    let zoom = this.large().as_ref().map_or(1., |l| l.zoom);
                    this.lightbox_zoom(zoom * (1. + ev.delta), Some(ev.position), window, cx);
                }))
                // (a press: dragged, zoomed, it goes round it; let go where it was pressed, a click: off the picture it
                // closes; twice on it, zoomed in there or fitted again)
                .on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &gpui::MouseDownEvent, _, _| {
                    if let Some(l) = this.large_mut().as_mut().filter(|l| l.closing.is_none()) {
                        // (one on the bar or a side arrow is theirs: no drag, no click on the stage)
                        let on_control = ev.position.y < px(BAR)
                            || controls && ev.position.y > px(f32::from(viewport.height) - BELOW)
                            || arrows.iter().any(|a| a.contains(&ev.position));
                        l.press = (!on_control).then_some((ev.position, l.pan, false));
                    }
                }))
                .on_mouse_move(cx.listener(|this, ev: &gpui::MouseMoveEvent, window, cx| {
                    let stage = stage(window);
                    let Some(l) = this.large_mut().as_mut() else { return };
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
                    let Some(l) = this.large_mut().as_mut() else { return };
                    let Some((_, _, moved)) = l.press.take() else { return };
                    if moved {
                        return;
                    }
                    let on_picture = l.zoom > 1. || to.contains(&ev.position);
                    match &l.stage {
                        // (a click on a video, or a sound's picture: played, or paused)
                        Some(Stage::Playing(p)) if on_picture => return p.clone().update(cx, |p, cx| p.toggle(cx)),
                        // (among a PDF's pages: theirs)
                        Some(Stage::Pages(_)) if pages_box(window).contains(&ev.position) => return,
                        _ => {}
                    }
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
                    } else if let Some((opened, controls)) = opened {
                        el.child(opened).children(controls)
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
                .into_any_element();
        // Keep the controls outside the viewer's click, pan and playback handlers.
        let bottom = if matches!(kind, Kind::Audio | Kind::Video) { 48. } else { 10. };
        let mic_button = || {
            // Stay inside SIDE alongside a page or movie. A zoomed picture
            // can extend under the white glyphs, so darken their backing.
            toolbar_button("viewer-mic").gap(px(8.))
                .when(matches!(kind, Kind::Pdf | Kind::Video), |b| b.px(px(4.)).gap(px(4.)))
                .when(zoomed, |b| b.bg(gpui::black().opacity(0.8)))
        };
        let Some(mic) = self.large_corner(mic_button, bottom, window, cx) else { return Some(viewer) };
        Some(div().absolute().inset_0().child(viewer).child(mic).into_any_element())
    }

    /// The linked file shown, as far as it's opened (over the picture it's shown by, to), and what's under it: a video's
    /// or a sound's bar. None: a picture, drawn as any other.
    fn lightbox_opened(
        &self,
        shown: &Shown,
        to: Bounds<Pixels>,
        stage: Bounds<Pixels>,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<(AnyElement, Option<AnyElement>)> {
        let at = |b: Bounds<Pixels>| div().absolute().left(b.origin.x).top(b.origin.y).w(b.size.width).h(b.size.height);
        let poster = |b: Bounds<Pixels>, faint: f32| {
            at(b).flex().items_center().justify_center().map(|el| {
                if shown.data.is_empty() {
                    el.child(icon(media::icon(shown.kind())).size(px(96.)).text_color(gpui::white().opacity(0.8 * faint)))
                } else {
                    el.child(img(crate::picture::source(&shown.data)).absolute().size_full().opacity(faint))
                }
            })
        };
        // (said over it, a word in the middle)
        let note = |words: String| {
            at(stage).flex().items_center().justify_center().child(
                div().max_w(px(520.)).px(px(16.)).py(px(8.)).rounded(px(10.)).bg(gpui::black().opacity(0.7)).text_center().child(words),
            )
        };
        let layer = |els: Vec<gpui::Div>| div().absolute().inset_0().children(els).into_any_element();
        let l = self.large().as_ref()?;
        let name = shown.name.as_str();
        match l.stage.as_ref()? {
            Stage::Picture => None,
            // (a picture there's nothing of: why, alone)
            Stage::Failed(why) => {
                let behind = (!shown.data.is_empty() || shown.kind() != Kind::Image).then(|| poster(to, 0.35));
                Some((layer(behind.into_iter().chain([note(why.clone())]).collect()), None))
            }
            Stage::Coming(got, _) => {
                // (said once it's taken a moment: one that's here opens at once)
                let slow = l.opened.elapsed() > Duration::from_millis(600);
                let total = shown.media.as_ref().map_or(0, |f| f.size as usize);
                let done = got.load(Ordering::Relaxed) as usize;
                let mut els = vec![poster(to, 1.)];
                let video = shown.kind() == Kind::Video;
                if slow && video && done == 0 {
                    if shown.data.is_empty() {
                        els.clear();
                    }
                    els.push(waiting(at(to)));
                } else if slow && total > 0 && shown.media.as_ref().is_some_and(|f| f.from.is_some()) {
                    els.push(note(say(if video { "linked_media.fetching_whole" } else { "linked_media.fetching" }, &[
                        ("name", name.into()),
                        ("done", size_said(done).as_str().into()),
                        ("total", size_said(total).as_str().into()),
                    ])));
                }
                Some((layer(els), None))
            }
            Stage::Pages(pages) => {
                if pages.read(cx).failed() {
                    return Some((layer(vec![note(say("linked_media.not_a_pdf", &[("name", name.into())]))]), None));
                }
                Some((at(pages_box(window)).child(pages.clone()).into_any_element(), None))
            }
            Stage::Playing(playing) => {
                let why = playing.read(cx).why().map(|why| say("linked_media.stopped", &[("name", name.into()), ("why", why.into())]));
                if playing.read(cx).failed() && why.is_none() {
                    return Some((layer(vec![poster(to, 0.35), note(say("linked_media.not_played", &[("name", name.into())]))]), None));
                }
                let peaks = Self::peaks(shown.media.as_ref()?);
                let waits = playing.read(cx).waits();
                let body = match playing.read(cx).drawn() {
                    // (no icon under the spinner)
                    None if waits && shown.data.is_empty() => at(to),
                    Some(frame) => at(to).child(frame).when(why.is_some(), |el| el.child(div().absolute().inset_0().bg(gpui::black().opacity(0.65)))),
                    None => poster(to, if why.is_some() { 0.35 } else { 1. }),
                };
                let mut els = vec![body];
                if waits {
                    els.push(waiting(at(to)));
                }
                // (stopped, its bar still under it: ▶ goes on from where it was)
                els.extend(why.map(note));
                let wide = (f32::from(window.viewport_size().width) - 32.).min(if peaks.is_empty() { 820. } else { 560. });
                let accent = gpui_kit::ActiveTheme::theme(&**cx).primary;
                let bar = div()
                    .absolute()
                    .bottom(px(8.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(div().w(px(wide)).child(play::bar(playing, name, &peaks, gpui::white(), accent, cx)));
                Some((layer(els), Some(bar.into_any_element())))
            }
        }
    }
}

impl<H: LargeViewHost> LargeView for H {}

/// Over a video that waits for more of it to come: a spinner in its middle.
fn waiting(over: gpui::Div) -> gpui::Div {
    use gpui_kit::Sizable as _;
    over.flex().items_center().justify_center().child(
        div()
            .id("video-waits")
            .p(px(10.))
            .rounded_full()
            .bg(gpui::black().opacity(0.45))
            .child(gpui_kit::spinner::Spinner::new().with_size(px(26.)).color(gpui::white()))
            .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("linked_media.buffering", &[])).build(window, cx)),
    )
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

/// Where a PDF's pages are: all under the bar, between the arrows.
fn pages_box(window: &Window) -> Bounds<Pixels> {
    let size = window.viewport_size();
    Bounds {
        origin: Point { x: px(SIDE), y: px(BAR + ABOVE) },
        size: gpui::size((size.width - px(2. * SIDE)).max(px(40.)), (size.height - px(BAR + ABOVE)).max(px(40.))),
    }
}

/// The pan kept so a zoomed picture always covers the stage it's larger than, and stays in its middle where it isn't.
fn clamp<P>(l: &mut Lightbox<P>, stage: Bounds<Pixels>) {
    let Some(&(iw, ih)) = l.sizes.get(l.at) else { return };
    let (sw, sh) = (f32::from(stage.size.width), f32::from(stage.size.height));
    let fit = (sw / iw).min(sh / ih);
    let (w, h) = (iw * fit * l.zoom, ih * fit * l.zoom);
    let room = |big: f32, small: f32| ((big - small) / 2.).max(0.);
    let (rx, ry) = (room(w, sw), room(h, sh));
    l.pan.x = l.pan.x.clamp(-rx, rx);
    l.pan.y = l.pan.y.clamp(-ry, ry);
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pictures_a_text_shows() {
        let text = "One ![a](/g/a%20b.png) and [a link](/g/no.png).\n\n```\n![c](/g/code.png)\n```\n\n- ![w [1]](https://trail.invalid/w_(b).png?a=1&amp;b=2 \"W\")\n- `![q](/g/quoted.png)`\n- ![s](</g/a space.png>) ![r][ref]\n\n[ref]: /g/ref.png";
        assert_eq!(sources(text), ["/g/a%20b.png", "https://trail.invalid/w_(b).png?a=1&b=2", "/g/a space.png", "/g/ref.png"]);
    }

    #[test]
    fn a_source_names_the_file_markdown_draws() {
        let path = |src: &str| Shown::at(src).and_then(|s| s.path);
        assert_eq!(path("/g/50%20off.png").as_deref(), Some("/g/50%20off.png"));
        assert_eq!(path("file:///g/50%20off.png").as_deref(), Some("/g/50 off.png"));
        assert_eq!(path("charts/a.png"), None);
    }

    #[test]
    fn only_a_picture_in_a_file_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let words = dir.path().join("words.png");
        std::fs::write(&words, "no picture").unwrap();
        for path in ["/dev/zero", dir.path().to_str().unwrap(), words.to_str().unwrap(), "/not/there.png"] {
            assert!(read_picture(path).is_err(), "{path}");
        }
    }
}
