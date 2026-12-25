//! The Files page (schema/ui/Files.panel.json): the chat's folder as a tree (closed and open folder
//! icons, no expanders; joined tree lines from each open folder to its last row; what git ignores dimmed; the system's
//! thumbnails), or one folder at a time as a gallery (its folders as buttons, then its pictures in justified rows).
//! What's read and laid out is client_core::side_panel::files'. A view of its own (FilesPage), given the folder of the
//! chat it's for: Baude's side panel shows the open chat's, Record's right panel the chat read beside the notes. A chat
//! on another host's folder is read through that host (Elsewhere), its files brought here to be shown.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    path::{Path, PathBuf},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    host_files::Item,
    linked_media::{Kind, token},
    side_panel::files::{self as core, ChatFiles, Copy, Entry, GalleryRow, thumbs, watch::{Changed, FolderWatch}},
};
use gpui::{
    AnyElement, App, AppContext as _, Task, ClipboardItem, Context, InteractiveElement, IntoElement, MouseButton,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, Window,
    div, prelude::FluentBuilder, px,
};
use gpui_kit::{ActiveTheme, Disableable, Selectable, Sizable, press::OpensOnRightClick as _, thumbnail::{Visit, visible}, tooltip::Tooltip};

use super::PANEL_WIDTH;
use crate::ui::{Metrics, column, flat, icon, row};

use crate::sidebar_tree as tree;

/// Another host's files, as the window's way there reads them.
#[derive(Clone)]
pub struct Elsewhere {
    pub host: String,
    pub home: Option<String>,
    /// A folder's entries there.
    pub list: Rc<dyn Fn(&str, &mut App) -> Task<Result<Arc<Vec<Item>>, String>>>,
    /// A file there brought here: where it is.
    pub fetch: Rc<dyn Fn(&str, &Item, &mut App) -> Task<Result<PathBuf, String>>>,
    /// A video there's first frame, of only as much of it as that takes (None: it's not to be had now).
    pub film: Rc<dyn Fn(&str, &Item, Visit, &mut App) -> Task<Option<Arc<client_core::encoded::Encoded>>>>,
}

/// A host's folder is read again as it's drawn this long after it was.
const REREAD: Duration = Duration::from_secs(60);
/// A changed picture that couldn't be made is tried again this long after.
const RETRY: Duration = Duration::from_secs(10);
/// Pictures' shapes kept, besides those of the folder shown.
const SHAPES: usize = 4096;

/// What the page keeps while another is shown: each chat's place, what's been read of the folders, the thumbnails.
#[derive(Default)]
struct State {
    chat: Option<String>,
    chats: HashMap<String, ChatFiles>,
    now: ChatFiles,
    /// Each folder's entries as last read (shown while it's read again).
    listed: HashMap<String, Vec<Entry>>,
    /// The folders read since the page was last read again, and those being read now (off the main loop).
    fresh: HashSet<String>,
    listing: HashSet<String>,
    /// Folders drawn that want reading.
    wanted: Vec<String>,
    ignored: BTreeSet<String>,
    asked_ignored: HashSet<String>,
    thumbs: HashMap<(String, u32), (Visit, Option<Arc<client_core::encoded::Encoded>>)>,
    shapes: HashMap<String, f32>,
    /// What's changed on the disk since it was read, shown as it was till it's read again: the folders whose reading
    /// was on its way, the gallery's, the thumbnails; and the thumbnails being made again.
    again: HashSet<String>,
    gallery_old: bool,
    stale: HashSet<(String, u32)>,
    remaking: HashSet<(String, u32)>,
    /// When each of a host's folders was last read (this machine's are watched).
    read_at: HashMap<String, Instant>,
    gallery_scroll: gpui::ScrollHandle,
    gallery_layout: (String, Vec<(String, f32)>),
    folder_height: Rc<std::cell::Cell<f32>>,
    gallery_entries: Option<(String, Vec<Entry>, Vec<(Entry, f32, bool)>)>,
    reading: Option<String>,
    /// A row's menu open: its path, where it was asked for.
    menu: Option<gpui_kit::menu::MenuAt>,
    /// "Path copied", while it shows.
    copied: Option<std::time::Instant>,
    /// A picture clicked: its folder's pictures and the one clicked, opened in the large view as the window's next
    /// drawn (Shell::lightbox_view: the chat's own, GTK's Lightbox.open_files).
    lightbox: Option<(Vec<String>, usize)>,
    /// A file clicked to read in the window's code view (its window has one: FilesPage::with_code), taken by it next
    /// drawn (take_code).
    code: Option<(String, Option<usize>)>,
    /// The host whose files were last read (None: this machine's), and what each of them there is.
    host: Option<String>,
    items: HashMap<String, Item>,
    /// A host's file clicked, for its window to open: with those beside it, if the large view shows it.
    elsewhere: Option<(String, Vec<(String, Item)>)>,
    /// Where the page's to go once it shows its chat (go_to): a path, and whether it's a folder.
    go: Option<(String, bool)>,
    scened: BTreeSet<String>,
}

/// The Files page: what it keeps (State), and what its window last gave it (the chat it's for and its folder, the
/// panel's width, the sizes it's drawn at, the scenes' asks).
pub struct FilesPage {
    state: State,
    /// The chat it shows the folder of (a key its window makes; None: no chat), and that folder (None: none, the page
    /// empty, as Record's while no chat's been read beside its notes).
    chat: Option<String>,
    folder: Option<String>,
    /// How its files are read, if they're another host's.
    elsewhere: Option<Elsewhere>,
    /// The folders shown watched, if they're this machine's, and what's done as they change.
    watch: Option<(FolderWatch, Task<()>)>,
    width: f32,
    metrics: Option<Metrics>,
    scene: Vec<String>,
    /// The window has a large view for pictures (Baude's lightbox): a picture clicked waits for it (take_lightbox);
    /// without one it opens in its app, as any other file.
    large_view: bool,
    /// The window shows a file's code (a tab of its own: Record's, Baude's): a file clicked that isn't a picture or
    /// Markdown waits for it (take_code), read there; without one it opens in its app.
    code_view: bool,
}

impl FilesPage {
    pub fn new(large_view: bool) -> Self {
        Self {
            state: State::default(),
            chat: None,
            folder: None,
            elsewhere: None,
            watch: None,
            width: PANEL_WIDTH,
            metrics: None,
            scene: Vec::new(),
            large_view,
            code_view: false,
        }
    }

    /// One whose window shows a file's code: a file clicked is read there (take_code).
    pub fn with_code(mut self) -> Self {
        self.code_view = true;
        self
    }

    /// A file clicked, for the window's code view, and the line it's wanted at (it opens it in its app if it isn't
    /// one to read there).
    pub fn take_code(&mut self) -> Option<(String, Option<usize>)> {
        self.state.code.take()
    }

    /// path shown in its folder, selected, the folders down to it open (a code tab's Show in Files).
    pub fn reveal(&mut self, path: &str) {
        reveal(&mut self.state, path);
    }

    /// path shown as the page next shows its chat's (a link's, in it): a file selected in its folder, a folder open.
    pub fn go_to(&mut self, path: &str, folder: bool) {
        self.state.go = Some((path.to_owned(), folder));
    }

    /// How its chat's files are read: through another host (None: they're this machine's).
    pub fn elsewhere(&mut self, elsewhere: Option<Elsewhere>) {
        self.elsewhere = elsewhere;
    }

    /// A host's file clicked: its path, and those the large view goes through with it (none: it isn't one it shows).
    pub fn take_elsewhere(&mut self) -> Option<(String, Vec<(String, Item)>)> {
        self.state.elsewhere.take()
    }

    /// What it's drawn for next: the chat (its window's key for it) and its folder, the panel's width, the sizes, the
    /// scenes' asks (files-open:PATH, files-gallery[:PATH], files-tip:PATH).
    pub fn show(
        &mut self,
        chat: Option<String>,
        folder: Option<String>,
        width: f32,
        metrics: Metrics,
        scene: &[String],
    ) {
        self.chat = chat;
        self.folder = folder;
        self.width = width;
        self.metrics = Some(metrics);
        if self.scene.as_slice() != scene {
            self.scene = scene.to_vec();
        }
    }

    /// One clicked waits to be opened by the window's next draw (take_lightbox, take_elsewhere).
    pub fn opening(&self) -> bool {
        self.state.lightbox.is_some() || self.state.elsewhere.is_some()
    }

    /// A picture clicked, for the window's large view: its folder's pictures and the one clicked.
    pub fn take_lightbox(&mut self) -> Option<(Vec<String>, usize)> {
        self.state.lightbox.take()
    }

    /// A file clicked (here, or a path in a chat): a picture large with its folder's others; anything else in its app.
    pub fn open_file(&mut self, path: &str) {
        open_file(self, path);
    }

    /// The same, at a line (1-based) where the window shows code (Signal's places).
    pub fn open_file_at(&mut self, path: &str, line: Option<usize>) {
        open_file(self, path);
        if let Some((_, at)) = self.state.code.as_mut() {
            *at = line;
        }
    }
}

impl Render for FilesPage {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        match self.metrics {
            Some(metrics) if self.folder.is_some() => render(self, metrics, window, cx),
            _ => div().into_any_element(),
        }
    }
}

/// An icon's asset path: Adwaita's where it's here, else the generic file's.
fn icon_asset(name: &str) -> SharedString {
    let path = format!("adwaita/{name}.svg");
    if crate::assets::icon(&path).is_some() {
        path.into()
    } else if name.starts_with("video") {
        "adwaita/image-x-generic-symbolic.svg".into()
    } else {
        "adwaita/text-x-generic-symbolic.svg".into()
    }
}

impl State {
    /// folder's entries as last read (none if it hasn't been yet); it's wanted if it's not been read since the page
    /// was last read again (list_wanted reads it).
    fn children(&mut self, folder: &str) -> Vec<Entry> {
        if self.long_ago(folder) {
            self.fresh.remove(folder);
        }
        if !self.fresh.contains(folder) && !self.listing.contains(folder) {
            self.wanted.push(folder.to_owned());
        }
        self.listed.get(folder).cloned().unwrap_or_default()
    }

    /// Whether folder's a host's, read long enough ago to be read again.
    fn long_ago(&self, folder: &str) -> bool {
        self.host.is_some() && self.read_at.get(folder).is_some_and(|at| at.elapsed() > REREAD)
    }

    /// folder read: its entries kept. It's read again if it changed meanwhile.
    fn read(&mut self, folder: String, entries: Vec<Entry>) {
        self.listing.remove(&folder);
        if !self.again.remove(&folder) {
            self.fresh.insert(folder.clone());
        }
        if self.listed.get(&folder) != Some(&entries) {
            self.asked_ignored.remove(&folder);
            self.listed.insert(folder, entries);
        }
    }

    /// Something in folder changed (path: only that): it's read again, and its thumbnails made again, as they're next
    /// drawn.
    fn changed(&mut self, folder: &str, path: Option<&str>) {
        self.fresh.remove(folder);
        if self.listing.contains(folder) {
            self.again.insert(folder.to_owned());
        }
        self.gallery_old |= self.reading.as_deref() == Some(folder) || self.gallery_entries.as_ref().is_some_and(|(f, _, _)| f == folder);
        let of = |of: &str| path.map_or_else(|| Path::new(of).parent() == Some(Path::new(folder)), |path| path == of);
        self.stale.extend(self.thumbs.keys().filter(|(p, _)| of(p)).cloned());
        // (one with no thumbnail kept has its shape read again with it)
        let made: HashSet<&String> = self.thumbs.keys().map(|(p, _)| p).collect();
        self.shapes.retain(|p, _| !of(p) || made.contains(p));
    }

    /// path's shape kept. Whether it's another than before.
    fn shaped(&mut self, path: &str, ratio: f32) -> bool {
        if self.shapes.len() >= SHAPES && !self.shapes.contains_key(path) {
            let shown = self.now.gallery.as_deref().map(Path::new);
            self.shapes.retain(|p, _| Path::new(p).parent() == shown);
        }
        self.shapes.insert(path.to_owned(), ratio) != Some(ratio)
    }

    fn open_set(&self) -> BTreeSet<String> {
        self.now.open.iter().cloned().collect()
    }
}

// Group requests by resolution, independently of exact row layout.
fn gallery_px(w: f32, h: f32, scale: f32) -> u32 {
    let need = (w.max(h) * scale).ceil() as u32;
    let mut bucket = 480u32;
    while bucket < need { bucket = bucket.saturating_mul(2); }
    bucket
}

fn fallback_icon(path: &str, gallery: bool, cx: &App) -> AnyElement {
    let theme = cx.theme();
    let icon = icon(icon_asset(core::file_icon(path)));
    if gallery {
        icon.size(px(32.)).text_color(theme.muted_foreground).into_any_element()
    } else {
        icon.text_color(theme.foreground).into_any_element()
    }
}

impl State {
    // Prefer a larger thumbnail to upscaling. A failed target bucket is
    // only a failure when no other resolution can draw this file.
    fn ready_preview(&self, key: &(String, u32), gallery: bool) -> Option<(u32, Visit, Arc<client_core::encoded::Encoded>)> {
        let ready = |size| {
            let (ticket, data) = self.thumbs.get(&(key.0.clone(), size))?;
            Some((size, ticket.clone(), data.clone()?))
        };
        let exact = ready(key.1);
        if !gallery || exact.as_ref().is_some_and(|(_, _, data)| !data.is_empty()) {
            return exact;
        }
        let mut size = 480u32;
        let mut smaller = None;
        loop {
            if let Some(other) = ready(size).filter(|(_, _, data)| !data.is_empty()) {
                if size > key.1 { return Some(other); }
                smaller = Some(other);
            }
            let Some(next) = size.checked_mul(2) else { break; };
            size = next;
        }
        smaller.or(exact)
    }
}

fn thumbnail(page: gpui::WeakEntity<FilesPage>, path: String, size: u32, w: f32, h: f32, gallery: bool) -> AnyElement {
    let key = crate::ui::hash((&path, size));
    visible(key, move |visit, window, cx| {
        let key = (path, size);
        let Some(entity) = page.upgrade() else { return div().into_any_element() };
        let state = &entity.read(cx).state;
        let start = !state.thumbs.get(&key).is_some_and(|(ticket, data)| ticket.current() || data.is_some()) || state.remade(&key);
        let ready = state.ready_preview(&key, gallery);
        let pin = ready.as_ref().and_then(|(size, old, _)| (!old.same(&visit)).then_some(*size));
        if start || pin.is_some() {
            let key = key.clone();
            cx.defer(move |cx| {
                let _ = page.update(cx, |page, cx| {
                    if !visit.current() { return; }
                    if let Some(size) = pin
                        && let Some((ticket, Some(_))) = page.state.thumbs.get_mut(&(key.0.clone(), size))
                    {
                        *ticket = visit.clone();
                    }
                    // Every visible fallback must be pinned before any job trims the cache.
                    if start {
                        let weak = cx.entity().downgrade();
                        cx.defer(move |cx| {
                            let _ = weak.update(cx, |page, cx| start_thumbnail(page, key, visit, cx));
                        });
                    }
                });
            });
        }
        let fallback = |cx: &App| div().size_full().flex().items_center().justify_center()
            .child(fallback_icon(&key.0, gallery, cx)).into_any_element();
        let Some((used, _, bytes)) = ready else { return crate::picture::loading(cx)() };
        if bytes.is_empty() { return fallback(cx); }
        match gpui_kit::thumbnail::resolve(crate::picture::source(&bytes), window, cx) {
            None => crate::picture::loading(cx)(),
            Some(Err(_)) => {
                // A native preview can succeed but still be unreadable by GPUI.
                // Mark only that resolution bad, then try the other cached sizes.
                let path = key.0.clone();
                let weak = entity.downgrade();
                cx.defer(move |cx| {
                    let _ = weak.update(cx, |page, cx| {
                        if let Some((_, Some(current))) = page.state.thumbs.get_mut(&(path, used))
                            && Arc::ptr_eq(current, &bytes)
                        {
                            *current = Arc::default();
                            cx.notify();
                        }
                    });
                });
                fallback(cx)
            },
            Some(Ok(image)) => gpui_kit::thumbnail::image(image.into(), &core::base(&key.0),
                if gallery { gpui::ObjectFit::Cover } else { gpui::ObjectFit::Contain },
                px(if gallery { 6. } else if size == core::THUMB * 2 { 3. } else { 0. }), window, cx),
        }
    })
    .w(px(w))
    .h(px(h))
    .into_any_element()
}

fn remote_preview(state: &State, path: &str) -> bool {
    state.items.get(path).is_some_and(|i| match Kind::of(path) {
        Some(Kind::Image) => i.size.is_some_and(|n| n as f32 <= token("fetch-most") * 1024. * 1024.),
        Some(Kind::Video) => true,
        _ => false,
    })
}

impl State {
    /// Whether key's thumbnail, made already, is to be made again.
    fn remade(&self, key: &(String, u32)) -> bool {
        self.stale.contains(key) && !self.remaking.contains(key) && self.thumbs.get(key).is_some_and(|(_, data)| data.is_some())
    }
}

fn trim_thumbnails(state: &mut State, mut spare: usize) {
    state.thumbs.retain(|_, (ticket, data)| ticket.current() || data.as_ref().is_some_and(|d| {
        let cost = d.len() + 256;
        if cost > spare { return false; }
        spare -= cost;
        true
    }));
    state.stale.retain(|key| state.thumbs.contains_key(key));
}

fn start_thumbnail(page: &mut FilesPage, key: (String, u32), visit: Visit, cx: &mut Context<FilesPage>) {
    trim_thumbnails(&mut page.state, 16 * 1024 * 1024);
    let again = page.state.remade(&key);
    if !visit.current() || !again && page.state.thumbs.contains_key(&key) {
        return;
    }
    let (path, size) = key.clone();
    if again {
        page.state.stale.remove(&key);
        page.state.remaking.insert(key.clone());
    }
    // (what's shown of it stays till it's made again)
    page.state.thumbs.entry(key.clone()).or_insert((visit.clone(), None)).0 = visit.clone();
    let there = page.elsewhere.is_some();
    let read_shape = page.elsewhere.is_none() && (again || !page.state.shapes.contains_key(&path));
    let remote = page.elsewhere.as_ref().map(|there| {
        page.state
            .items
            .get(&path)
            .filter(|_| size > core::THUMB * 2 && remote_preview(&page.state, &path))
            .map(|item| {
                let visit = visit.clone();
                if Kind::of(&path) == Some(Kind::Video) {
                    return (there.film)(&path, item, visit, cx);
                }
                let fetched = (there.fetch)(&path, item, cx);
                cx.background_spawn(async move {
                    let here = fetched.await.ok()?;
                    visit.current().then(|| crate::media::preview(&here, Kind::Image, size).ok()?.picture).flatten()
                })
            })
    });
    cx.spawn(async move |weak, cx| {
        let shape = if read_shape && visit.current() {
            let path = path.clone();
            Some(cx.background_spawn(async move { core::shape(&path) }).await)
        } else { None };
        if let Some(Some(ratio)) = shape {
            let _ = weak.update(cx, |this, cx| {
                if this.state.thumbs.get(&key).is_some_and(|(ticket, _)| ticket.same(&visit))
                    && this.state.shaped(&key.0, ratio)
                    && ratio != 1. {
                    cx.notify();
                }
            });
        }
        let active = visit.clone();
        let image: Option<Arc<client_core::encoded::Encoded>> = match remote {
            None if shape == Some(None) => None,
            Some(Some(made)) => made.await,
            Some(None) => None,
            None => {
                cx.background_spawn(async move {
                    if !active.current() {
                        return None;
                    }
                    let (tx, rx) = futures::channel::oneshot::channel();
                    thumbs::thumbnail(
                        &path,
                        size,
                        move |t| {
                            let _ = tx.send(t);
                        },
                        Some(Box::new(move || active.current())),
                    );
                    rx.await.ok().flatten().map(|t| Arc::new(t.png.clone().into()))
                })
                .await
            }
        };
        // (whether one that can't be made may be soon: a host's, or written just now)
        let written = again && image.is_none() && (there || {
            let path = PathBuf::from(&key.0);
            cx.background_spawn(async move { std::fs::metadata(path).and_then(|m| m.modified()).is_ok_and(|at| at.elapsed().is_ok_and(|since| since < RETRY)) }).await
        });
        let _ = weak.update(cx, |this, cx| {
            let state = &mut this.state;
            state.remaking.remove(&key);
            if let Some((ticket, data)) = state.thumbs.get_mut(&key)
                && ticket.same(&visit)
                && visit.current()
            {
                if again && image.is_none() && written {
                    // (part written, or its host is away: what's shown stays, and it's tried again)
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(RETRY).await;
                        let _ = this.update(cx, |this, cx| {
                            this.state.stale.insert(key);
                            cx.notify();
                        });
                    })
                    .detach();
                    return;
                }
                *data = Some(image.unwrap_or_default());
                if again {
                    // (its other sizes are of what it was)
                    let old = |k: &(String, u32)| k.0 == key.0 && k.1 != key.1;
                    state.thumbs.retain(|k, _| !(old(k) && state.stale.contains(k)));
                }
                cx.notify();
            } else if again {
                state.stale.insert(key);
                cx.notify();
            }
        });
    })
    .detach();
}

/// The folders drawn that want reading read off the main loop, the page drawn again as each comes.
fn list_wanted(page: &mut FilesPage, cx: &mut Context<FilesPage>) {
    let state = &mut page.state;
    for folder in std::mem::take(&mut state.wanted) {
        if !state.listing.insert(folder.clone()) {
            continue;
        }
        if let Some(there) = page.elsewhere.clone() {
            read_there(&there, folder, |_, _, _, _| {}, cx);
            continue;
        }
        cx.spawn(async move |weak, cx| {
            let read = folder.clone();
            let entries = cx
                .background_executor()
                .spawn(async move { core::children(&read) })
                .await;
            let _ = weak.update(cx, |this, cx| {
                this.state.read(folder, entries);
                cx.notify();
            });
        })
        .detach();
    }
}

/// The folders drawn watched for what changes in them, if they're this machine's.
fn watch(page: &mut FilesPage, folders: BTreeSet<String>, cx: &mut Context<FilesPage>) {
    if page.elsewhere.is_some() {
        page.watch = None;
        return;
    }
    let (watching, _) = page.watch.get_or_insert_with(|| {
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<BTreeSet<Changed>>();
        let told = cx.spawn(async move |weak, cx| {
            while let Some(all) = futures::StreamExt::next(&mut rx).await {
                let drawn = weak.update(cx, |this, cx| {
                    for change in all {
                        this.state.changed(&change.folder, change.path.as_deref());
                    }
                    cx.notify();
                });
                if drawn.is_err() {
                    return;
                }
            }
        });
        (FolderWatch::start(move |all| drop(tx.unbounded_send(all))), told)
    });
    watching.show(folders);
}

/// A host's folder read through it (what it ignores with it), then done with its entries, the page drawn again.
fn read_there(
    there: &Elsewhere,
    folder: String,
    done: impl FnOnce(&mut State, String, Vec<Entry>, &HashMap<String, Item>) + 'static,
    cx: &mut Context<FilesPage>,
) {
    let (host, listed) = (there.host.clone(), (there.list)(&folder, cx));
    cx.spawn(async move |weak, cx| {
        let items = listed.await.inspect_err(|why| eprintln!("{folder}: not listed: {why}"));
        let _ = weak.update(cx, |this, cx| {
            let state = &mut this.state;
            // (another host's by now: not this one's to keep)
            if state.host.as_ref() != Some(&host) {
                return;
            }
            state.read_at.insert(folder.clone(), Instant::now());
            // (not to be had now: what it had is still shown)
            let mut entries = items.is_err().then(|| state.listed.get(&folder).cloned()).flatten().unwrap_or_default();
            for item in items.iter().flat_map(|items| items.iter()).filter(|i| i.name != ".git") {
                let path = core::join(&folder, &item.name);
                if item.ignored {
                    state.ignored.insert(path.clone());
                }
                let was = state.items.insert(path.clone(), item.clone());
                if was.is_some_and(|was| was.stamp != item.stamp) {
                    // (one out of sight, as a row's tooltip's, is made anew when it's next wanted)
                    state.thumbs.retain(|(p, _), (ticket, _)| *p != path || ticket.current());
                    state.stale.extend(state.thumbs.keys().filter(|(p, _)| *p == path).cloned());
                }
                entries.push(Entry { path, name: item.name.clone(), is_dir: item.dir });
            }
            state.read(folder.clone(), entries.clone());
            let items = std::mem::take(&mut state.items);
            done(state, folder, entries, &items);
            state.items = items;
            cx.notify();
        });
    })
    .detach();
}

/// The folders listed now asked about git's ignores, off the main loop.
fn mark_ignored(page: &mut FilesPage, folders: Vec<String>, cx: &mut Context<FilesPage>) {
    if page.elsewhere.is_some() {
        return;
    }
    let state = &mut page.state;
    let mut paths = Vec::new();
    for folder in folders {
        if state.fresh.contains(&folder)
            && let Some(entries) = state.listed.get(&folder)
            && state.asked_ignored.insert(folder.clone())
        {
            paths.extend(entries.iter().map(|e| e.path.clone()));
        }
    }
    if paths.is_empty() {
        return;
    }
    cx.spawn(async move |weak, cx| {
        let hits = cx
            .background_executor()
            .spawn(async move { core::ignored(&paths) })
            .await;
        if !hits.is_empty() {
            let _ = weak.update(cx, |this, cx| {
                this.state.ignored.extend(hits);
                cx.notify();
            });
        }
    })
    .detach();
}

/// folder's gallery read (shapes off the main loop), the page drawn again once it is.
fn read_gallery(page: &mut FilesPage, folder: &str, cx: &mut Context<FilesPage>) {
    if page.state.reading.as_deref() == Some(folder) {
        return;
    }
    page.state.reading = Some(folder.to_owned());
    page.state.gallery_old = false;
    let folder = folder.to_owned();
    if let Some(there) = page.elsewhere.clone() {
        let read = |state: &mut State, folder: String, entries: Vec<Entry>, _: &HashMap<String, Item>| {
            state.reading = None;
            let (folders, files): (Vec<Entry>, Vec<Entry>) = entries.into_iter().partition(|e| e.is_dir);
            let mut files: Vec<(Entry, f32, bool)> = files
                .into_iter()
                .map(|e| {
                    let shape = match Kind::of(&e.path) {
                        Some(Kind::Image) => Some(4. / 3.),
                        Some(Kind::Video) => Some(16. / 9.),
                        _ => None,
                    };
                    (e, shape.unwrap_or(1.), shape.is_some())
                })
                .collect();
            files.sort_by_key(|(_, _, picture)| !*picture);
            state.gallery_entries = Some((folder, folders, files));
        };
        return read_there(&there, folder, read, cx);
    }
    cx.spawn(async move |weak, cx| {
        let f = folder.clone();
        let (folders, files) = cx
            .background_executor()
            .spawn(async move { core::gallery_entries(&f) })
            .await;
        let _ = weak.update(cx, |this, cx| {
            this.state.reading = None;
            this.state.gallery_entries = Some((folder, folders, files));
            cx.notify();
        });
    })
    .detach();
}

fn keep(state: &mut State) {
    if let Some(chat) = state.chat.clone() {
        state.chats.insert(chat, state.now.clone());
    }
}

fn show_gallery(page: &mut FilesPage, on: bool, folder: Option<String>, save: bool) {
    let state = &mut page.state;
    if save {
        // Free-form user preferences stored in settings.json.
        core::keep_gallery(on);
    }
    state.now.gallery = if on {
        folder.or_else(|| state.now.root.clone())
    } else {
        None
    };
    keep(state);
}

fn reveal(state: &mut State, path: &str) {
    state.now.gallery = None;
    let roots: Vec<&str> = state.now.root.as_deref().into_iter().collect();
    let root = core::root_for(path, &roots);
    if state.now.root.as_deref() != Some(root.as_str()) {
        state.now.root = Some(root.clone());
        state.now.open.clear();
    }
    for folder in core::reveal(&root, path) {
        if !state.now.open.contains(&folder) {
            state.now.open.push(folder);
        }
    }
    state.now.selected = Some(path.to_owned());
    keep(state);
}

/// path under root's tree, or None where it's outside it.
fn under(root: Option<&str>, path: &str) -> bool {
    root.map(|r| r.trim_end_matches('/')).is_some_and(|r| path == r || path.strip_prefix(r).is_some_and(|p| p.starts_with('/')))
}

/// The page gone to path: a file selected in its folder, a folder open (in its chat's tree if it's there, else as a tree
/// of its own).
fn go(page: &mut FilesPage, path: &str, folder: bool) {
    let path = if path.len() > 1 { path.trim_end_matches('/') } else { path };
    let state = &mut page.state;
    if !under(state.now.root.as_deref(), path) && (folder || page.elsewhere.is_some()) {
        state.now.root = Some(if folder { path.to_owned() } else { core::parent(path) });
        state.now.open.clear();
    }
    if page.elsewhere.is_some() {
        state.now.gallery = None;
        for folder in core::reveal(state.now.root.as_deref().unwrap_or("/"), path) {
            if !state.now.open.contains(&folder) {
                state.now.open.push(folder);
            }
        }
        state.now.selected = Some(path.to_owned());
    } else {
        reveal(state, path);
    }
    if folder && !state.now.open.iter().any(|o| o == path) {
        state.now.open.push(path.to_owned());
    }
    keep(state);
}

/// A file clicked: a picture large with its folder's others; one to read in the window's code view, if it has one;
/// anything else in its app.
fn open_file(page: &mut FilesPage, path: &str) {
    open_file_in(page, path, None);
}

/// A file clicked in the page: a picture large (if the large view's on), a Markdown file rendered (BaudeInternal#642),
/// anything else in its own app.
fn open_file_in(page: &mut FilesPage, path: &str, window: Option<(&mut Window, &mut gpui::App)>) {
    if page.elsewhere.is_some() {
        let state = &mut page.state;
        let mut beside = Vec::new();
        if Kind::of(path).is_some() {
            let folder = state.listed.get(&core::parent(path)).cloned().unwrap_or_default();
            beside = folder
                .iter()
                .filter(|e| !e.is_dir && Kind::of(&e.path).is_some())
                .filter_map(|e| Some((e.path.clone(), state.items.get(&e.path)?.clone())))
                .collect();
        }
        state.elsewhere = Some((path.to_owned(), beside));
        return;
    }
    if let Some((window, cx)) = window
        && !(page.large_view && core::is_shown_large(path))
        && client_core::side_panel::files::is_markdown(path)
    {
        let editor = client_core::state::Settings::load_default().ok().and_then(|s| s.editor);
        if crate::markdown_file::open(path, editor, window, cx) {
            return;
        }
    }
    if page.large_view && core::is_shown_large(path) {
        page.state.lightbox = Some(core::pictures_beside(path));
    } else if page.code_view && !core::is_shown_large(path) && !client_core::side_panel::files::is_markdown(path) {
        page.state.code = Some((path.to_owned(), None));
    } else {
        core::launch(path, false);
    }
}

fn render(
    page: &mut FilesPage,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<FilesPage>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let home = page.elsewhere.as_ref().map_or_else(|| std::env::var("HOME").ok(), |e| e.home.clone());
    // (another machine's files: what was read of the one before's isn't theirs)
    let host = page.elsewhere.as_ref().map(|e| e.host.clone());
    if page.state.host != host {
        let state = &mut page.state;
        state.host = host;
        state.listed.clear();
        state.fresh.clear();
        state.listing.clear();
        state.wanted.clear();
        state.ignored.clear();
        state.asked_ignored.clear();
        state.folder_height.set(0.);
        state.thumbs.clear();
        state.shapes.clear();
        state.items.clear();
        state.read_at.clear();
        state.again.clear();
        state.stale.clear();
        state.gallery_entries = None;
        state.reading = None;
    }
    // (the chat before's place kept, this one's shown as it was left, or its folder the first time)
    let item = page.chat.clone();
    if page.state.chat != item || page.state.now.root.is_none() {
        keep(&mut page.state);
        let cwd = page.folder.clone().unwrap_or_default();
        let state = &mut page.state;
        state.chat = item.clone();
        let mut kept = item
            .as_ref()
            .and_then(|i| state.chats.get(i).cloned())
            .unwrap_or_default();
        if kept.root.is_none() {
            // (a host's: its chat's folder, as it is)
            kept.root = Some(if page.elsewhere.is_some() { cwd } else { core::root_for_chat(&cwd) });
            if core::gallery_on() {
                kept.gallery = kept.root.clone();
            }
        }
        state.now = kept;
    }
    if let Some((path, folder)) = page.state.go.take() {
        go(page, &path, folder);
    }
    let root = page.state.now.root.clone().unwrap_or_default();
    // (the scenes' asks: files-open:PATH, files-gallery, files-gallery:PATH)
    for ask in page.scene.clone() {
        if !page.state.scened.insert(ask.clone()) {
            continue;
        }
        if let Some(path) = ask.strip_prefix("files-open:") {
            reveal(&mut page.state, &core::join(&root, path));
        } else if ask == "files-gallery" {
            show_gallery(page, true, None, false);
        } else if let Some(path) = ask.strip_prefix("files-gallery:") {
            show_gallery(page, true, Some(core::join(&root, path)), false);
        } else if let Some(path) = ask.strip_prefix("files-tip:") {
            page.state.now.selected = Some(core::join(&root, path));
        }
    }
    let gallery = page.state.now.gallery.clone();
    let (title, where_) = core::header(gallery.as_deref().unwrap_or(&root), home.as_deref());
    let at_root = gallery
        .as_deref()
        .is_none_or(|g| g.trim_end_matches('/') == root.trim_end_matches('/'));
    let dim = theme.muted_foreground;
    let head = row()
        .gap(px(6.))
        .pl(px(10.))
        .pr(px(8.))
        .pt(px(8.))
        .pb(px(4.))
        .when(gallery.is_some(), |el| {
            el.child(
                flat("files-up")
                    .tooltip(Copy::up())
                    .disabled(at_root)
                    .child(icon("adwaita/go-up-symbolic.svg").text_color(theme.foreground))
                    .on_click(cx.listener(|this, _, _, cx| {
                        let state = &mut this.state;
                        if let (Some(g), Some(r)) =
                            (state.now.gallery.clone(), state.now.root.clone())
                            && g.trim_end_matches('/') != r.trim_end_matches('/')
                        {
                            state.now.gallery = Some(core::parent(&g));
                            keep(state);
                        }
                        cx.notify();
                    })),
            )
        })
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(
                    row().w_full().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(gpui::FontWeight::BOLD)
                            .child(title),
                    ),
                )
                .child(
                    div()
                        .text_size(px(metrics.caption))
                        .text_color(dim)
                        .truncate()
                        .child(where_),
                ),
        )
        .child(
            flat("files-mode")
                .tooltip(if gallery.is_some() {
                    Copy::show_tree()
                } else {
                    Copy::show_gallery()
                })
                .selected(gallery.is_some())
                .child(
                    icon(if gallery.is_some() {
                        "adwaita/view-list-symbolic.svg"
                    } else {
                        "adwaita/view-grid-symbolic.svg"
                    })
                    .text_color(theme.foreground),
                )
                .on_click(cx.listener(|this, _, _, cx| {
                    let on = this.state.now.gallery.is_none();
                    show_gallery(this, on, None, true);
                    cx.notify();
                })),
        )
        .child(
            flat("files-refresh")
                .tooltip(Copy::read_again())
                .child(icon("adwaita/view-refresh-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|this, _, _, cx| {
                    let state = &mut this.state;
                    state.fresh.clear();
                    state.folder_height.set(0.);
                    state.thumbs.clear();
                    state.shapes.clear();
                    state.ignored.clear();
                    state.asked_ignored.clear();
                    state.gallery_entries = None;
                    cx.notify();
                })),
        )
        .children(page.elsewhere.is_none().then(|| {
            flat("files-manager")
                .tooltip(Copy::file_manager())
                .child(icon("adwaita/folder-open-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|this, _, _, _| {
                    let now = &this.state.now;
                    if let Some(p) = now
                        .gallery
                        .clone()
                        .or(now.selected.clone())
                        .or(now.root.clone())
                    {
                        core::launch(&p, true);
                    }
                }))
        }));
    let body = match gallery {
        Some(folder) => gallery_view(page, &folder, metrics, window, cx),
        None => tree_view(page, &root, metrics, cx),
    };
    let mut out = column().size_full().relative().child(head).child(body);
    out = out.children(page.state.menu.as_ref().map(gpui_kit::menu::MenuAt::view));
    if page
        .state
        .copied
        .is_some_and(|t| t.elapsed().as_secs_f32() < 2.5)
    {
        out = out.child(
            div()
                .absolute()
                .bottom(px(16.))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(
                    div()
                        .px(px(14.))
                        .py(px(8.))
                        .rounded(px(18.))
                        .bg(theme.popover)
                        .border_1()
                        .border_color(theme.border)
                        .child(Copy::path_copied()),
                ),
        );
    }
    out.into_any_element()
}

fn tree_view(
    page: &mut FilesPage,
    root: &str,
    metrics: Metrics,
    cx: &mut Context<FilesPage>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let open = page.state.open_set();
    let mut listed_now = Vec::new();
    let rows = {
        let state = &mut page.state;
        let mut list = |f: &str| {
            listed_now.push(f.to_owned());
            state.children(f)
        };
        core::tree_rows(root, &open, &mut list)
    };
    watch(page, listed_now.iter().cloned().collect(), cx);
    list_wanted(page, cx);
    mark_ignored(page, listed_now, cx);
    let line = theme.foreground.opacity(0.3);
    let selected = page.state.now.selected.clone();
    let mut list = column().py(px(tree::END));
    let home = page.elsewhere.as_ref().map_or_else(|| std::env::var("HOME").ok(), |e| e.home.clone());
    for (i, r) in rows.iter().enumerate() {
        let path = r.entry.path.clone();
        let lines = tree::Geometry::branch(&r.passing, r.last, r.open && r.has_open_children, core::THUMB as f32 / 2.);
        let lines = tree::drawn(&lines, tree::ROW, line);
        let name = r.entry.name.clone();
        let face: AnyElement = if r.entry.is_dir {
            icon(icon_asset(core::folder_icon(r.open)))
                .text_color(theme.foreground)
                .into_any_element()
        } else if thumbs::wanted(&path) && page.elsewhere.is_none() {
            thumbnail(
                cx.entity().downgrade(),
                path.clone(),
                core::THUMB * 2,
                core::THUMB as f32,
                core::THUMB as f32,
                false,
            )
        } else {
            icon(icon_asset(core::file_icon(&name)))
                .text_color(theme.foreground)
                .into_any_element()
        };
        let dimmed = page.state.ignored.contains(&path);
        let picked = selected.as_deref() == Some(path.as_str());
        let tip = client_core::desktop::pretty_path(&path, home.as_deref());
        let big = (!r.entry.is_dir && thumbs::wanted(&path)
            && (page.elsewhere.is_none() || remote_preview(&page.state, &path)))
            .then(|| (cx.entity().downgrade(), path.clone()));
        let (p1, p2, is_dir) = (path.clone(), path.clone(), r.entry.is_dir);
        list = list.child(tree::wrap(
            div()
                .id(SharedString::from(format!("file:{i}:{path}")))
                .when(cfg!(test), |row| row.debug_selector(|| name.clone()))
                .relative()
                .h(px(tree::ROW))
                .rounded(px(6.))
                .when(picked, |el| el.bg(theme.foreground.opacity(0.08)))
                .hover(|el| el.bg(theme.foreground.opacity(0.05)))
                .opacity(if dimmed { 0.55 } else { 1. })
                .child(
                    tree::line(r.depth)
                        .child(
                            div()
                                .w(px(core::THUMB as f32))
                                .flex()
                                .justify_center()
                                .child(face),
                        )
                        .child(div().flex_1().min_w_0().truncate().child(name)),
                )
                .tooltip(move |window, cx| {
                    let tip = tip.clone();
                    let big = big.clone();
                    Tooltip::element(move |_, cx| {
                        column()
                            .gap(px(6.))
                            .when_some(big.clone(), |el, (page, path)| {
                                let key = (path.clone(), core::PREVIEW);
                                let ready = page.upgrade().and_then(|entity|
                                    entity.read(cx).state.thumbs.get(&key).and_then(|(_, data)| data.clone()));
                                match ready {
                                    Some(data) if data.is_empty() => el,
                                    Some(data) => el.child(gpui::img(crate::picture::source(&data))
                                        .max_w(px(core::PREVIEW as f32)).max_h(px(core::PREVIEW as f32))),
                                    None => el.child(thumbnail(page, path, core::PREVIEW, 20., 20., false)),
                                }
                            })
                            .child(tip.clone())
                    })
                    .build(window, cx)
                })
                .cursor_pointer().on_click(cx.listener(move |this, _, window, cx| {
                    let state = &mut this.state;
                    state.menu = None;
                    state.now.selected = Some(p1.clone());
                    if is_dir {
                        if let Some(i) = state.now.open.iter().position(|o| *o == p1) {
                            state.now.open.remove(i);
                        } else {
                            state.now.open.push(p1.clone());
                        }
                        keep(state);
                    } else {
                        keep(state);
                        open_file_in(this, &p1, Some((window, &mut **cx)));
                    }
                    cx.notify();
                }))
                .opens_on_right_click({
                    let page = cx.entity();
                    move |at, on, window, cx| page.update(cx, |this, cx| open_menu(this, &p2, at, on, window, cx))
                }).into_any_element(),
            lines,
        ));
    }
    let _ = metrics;
    div()
        .id("files-tree")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(list)
        .into_any_element()
}

// Record every tile, since the first tile in a row can become the
// second or third when an earlier row learns its dimensions.
fn gallery_positions(rows: &[GalleryRow], folder_height: f32) -> Vec<(String, f32)> {
    let mut y = 6.;
    let mut positions = Vec::new();
    for row in rows {
        if matches!(row, GalleryRow::Folders(_)) { y += folder_height; }
        if let GalleryRow::Tiles(tiles) = row {
            positions.extend(tiles.iter().map(|t| (t.entry.path.clone(), y)));
            if let Some(first) = tiles.first() {
                y += first.height + core::GAP;
            }
        }
    }
    positions
}

fn anchor_delta(old: &[(String, f32)], new: &[(String, f32)], top: f32) -> f32 {
    let Some((_, y)) = old.iter().rev().find(|(_, y)| *y <= top) else { return 0. };
    let Some((name, _)) = old.iter().find(|(_, pos)| pos == y) else { return 0. };
    new.iter().find(|(path, _)| path == name).map_or(0., |(_, now)| now - y)
}

#[test]
fn regrouping_keeps_the_first_visible_file() {
    let old = [("a".into(), 6.), ("b".into(), 130.), ("c".into(), 130.)];
    let new = [("a".into(), 6.), ("b".into(), 6.), ("c".into(), 110.)];
    assert_eq!(anchor_delta(&old, &new, 145.), -124.);
    assert_eq!(anchor_delta(&old, &new, 0.), 0.);
}

impl State {
    fn layout_gallery(&mut self, folder: &str, folders: &[Entry], mut files: Vec<(Entry, f32, bool)>, width: f32) -> Vec<GalleryRow> {
        for (entry, shape, _) in &mut files {
            if let Some(known) = self.shapes.get(&entry.path) { *shape = *known; }
        }
        let rows = core::justify(folders, &files, width.max(120.));
        let scroll = &self.gallery_scroll;
        let (previous, layout) = &mut self.gallery_layout;
        // Folder buttons wrap. Measure their actual extent including the gap.
        let height = self.folder_height.clone();
        if previous != folder { height.set(0.); }
        let next = gallery_positions(&rows, height.get());
        // Layout was captured before prepaint measured the buttons. Rebase
        // both layouts to the same folder height before comparing rows.
        if let (Some((_, was)), Some((_, now))) = (layout.first(), next.first()) {
            let shift = now - was;
            for (_, y) in layout.iter_mut() { *y += shift; }
        }
        if previous == folder {
            let mut offset = scroll.offset();
            let delta = anchor_delta(layout, &next, -f32::from(offset.y));
            if delta != 0. {
                offset.y -= px(delta);
                scroll.set_offset(offset);
            }
        } else {
            *previous = folder.to_owned();
            scroll.set_offset(gpui::point(px(0.),px(0.)));
        }
        *layout = next;
        rows
    }
}

#[test]
fn gallery_reflows_around_the_visible_row_below_wrapped_folder_buttons() {
    let entry = |path: &str, is_dir| Entry { path: path.into(), name: path.into(), is_dir };
    let folders = [entry("subfolder", true)];
    let files = ["a","b","c","d","e","f","g","h"].map(|p| (entry(p, false), 1., true));
    let mut state = State::default();
    state.layout_gallery("root", &folders, files.to_vec(), 240.);
    state.folder_height.set(80.);
    state.gallery_scroll.set_offset(gpui::point(px(0.), px(-282.)));
    state.shapes.insert("a".into(), 4.);
    let rows = state.layout_gallery("root", &folders, files.to_vec(), 240.);
    let GalleryRow::Tiles(first) = &rows[1] else { panic!("no tiles") };
    assert_eq!(first[0].width, 240.);
    let pos = |name| state.gallery_layout.1.iter().find(|(path, _)| path == name).unwrap().1;
    assert_eq!(pos("a"), 86.);
    // The first visible tile was c. Its row shared the same offset as d.
    let before = 86. + (240. - core::GAP) / 2. + core::GAP;
    assert_eq!(pos("c") + f32::from(state.gallery_scroll.offset().y), before - 282.);
    assert_eq!(gallery_px(551., 100., 2.), 1920);
    assert_eq!(gallery_px(144., 110., 2.), gallery_px(190., 120., 2.));
}

fn gallery_view(
    page: &mut FilesPage,
    folder: &str,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<FilesPage>,
) -> AnyElement {
    let theme = cx.theme().clone();
    watch(page, [folder.to_owned()].into(), cx);
    // (what's shown of it stays till it's read again)
    if (page.state.gallery_old || page.state.long_ago(folder)) && page.state.reading.is_none() {
        read_gallery(page, folder, cx);
    }
    let read = page
        .state
        .gallery_entries
        .as_ref()
        .filter(|(f, _, _)| f == folder)
        .map(|(_, d, f)| (d.clone(), f.clone()));
    let Some((folders, files)) = read else {
        read_gallery(page, folder, cx);
        return div().flex_1().into_any_element();
    };
    let width = page.width - 16. - 16. - 16.;
    let mut grid = column().gap(px(core::GAP)).px(px(8.)).py(px(6.));
    if folders.is_empty() && files.is_empty() {
        grid = grid.child(
            div()
                .py(px(24.))
                .flex()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(Copy::empty_folder()),
        );
    }
    let rows = page.state.layout_gallery(folder, &folders, files, width);
    let height = page.state.folder_height.clone();
    if !folders.is_empty() {
        grid = grid.on_children_prepainted(move |bounds, _, _| {
            if let [buttons, tiles, ..] = bounds.as_slice() {
                height.set(f32::from(tiles.origin.y - buttons.origin.y));
            }
        });
    }
    for (r, line) in rows
        .into_iter()
        .enumerate()
    {
        match line {
            GalleryRow::Folders(folders) => {
                let mut flow = div().flex().flex_wrap().gap(px(core::GAP));
                for (i, e) in folders.into_iter().enumerate() {
                    let path = e.path.clone();
                    flow = flow.child(
                        gpui_kit::button::Button::new(SharedString::from(format!(
                            "gfolder:{i}"
                        )))
                        .outline()
                        .small()
                        .tooltip(e.name.clone())
                        .child(
                            row()
                                .gap(px(6.))
                                .child(
                                    icon("adwaita/folder-symbolic.svg")
                                        .text_color(theme.foreground),
                                )
                                .child(core::short_name(&e.name, 18)),
                        )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.state.now.gallery = Some(path.clone());
                            keep(&mut this.state);
                            cx.notify();
                        })),
                    );
                }
                grid = grid.child(flow);
            }
            GalleryRow::Tiles(tiles) => {
                let mut line = row().gap(px(core::GAP)).items_start();
                for (i, tile) in tiles.into_iter().enumerate() {
                    let path = tile.entry.path.clone();
                    let px_want = gallery_px(tile.width, tile.height, window.scale_factor());
                    let file_icon = icon(icon_asset(core::file_icon(&tile.entry.name)))
                        .size(px(32.))
                        .text_color(theme.muted_foreground);
                    let picture = tile.thumbnailed && (page.elsewhere.is_none() || remote_preview(&page.state, &path));
                    let face: AnyElement = match (picture, tile.thumbnailed) {
                        (true, _) => thumbnail(cx.entity().downgrade(), path.clone(), px_want, tile.width, tile.height, true),
                        (false, true) => file_icon.into_any_element(),
                        (false, false) => column()
                            .items_center()
                            .gap(px(4.))
                            .child(file_icon)
                            .child(
                                div()
                                    .text_size(px(metrics.caption))
                                    .max_w(px(tile.width - 8.))
                                    .truncate()
                                    .child(tile.entry.name.clone()),
                            )
                            .into_any_element(),
                    };
                    let name = tile.entry.name.clone();
                    line = line.child(
                        div()
                            .id(SharedString::from(format!("tile:{r}:{i}")))
                            .w(px(tile.width))
                            .h(px(tile.height))
                            .rounded(px(6.))
                            .bg(theme.foreground.opacity(0.06))
                            .flex()
                            .items_center()
                            .justify_center()
                            .when(!tile.thumbnailed, |d| d.overflow_hidden())
                            .cursor_pointer()
                            .child(face)
                            .tooltip(move |window, cx| Tooltip::new(name.clone()).build(window, cx))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                open_file_in(this, &path, Some((window, &mut **cx)));
                                cx.notify();
                            })),
                    );
                }
                grid = grid.child(line);
            }
        }
    }
    div()
        .id("files-gallery")
        .track_scroll(&page.state.gallery_scroll)
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(grid)
        .into_any_element()
}

/// A row's menu (FilesPage.menu): Show as a gallery (a folder's), Copy Path, Open in your file manager.
fn open_menu(page: &mut FilesPage, path: &str, at: gpui::Point<gpui::Pixels>, on: Option<gpui::Bounds<gpui::Pixels>>, window: &mut Window, cx: &mut Context<FilesPage>) {
    use gpui_kit::menu::{MenuAt, PopupMenuItem};
    let is_dir = if page.elsewhere.is_some() { page.state.items.get(path).is_some_and(|i| i.dir) } else { std::path::Path::new(path).is_dir() };
    let here = page.elsewhere.is_none();
    let (gallery, copy, copied, manager) = (path.to_owned(), path.to_owned(), cx.entity(), path.to_owned());
    let shown = cx.entity();
    let fill = move |menu: gpui_kit::menu::PopupMenu, _: &mut Window, _: &mut Context<gpui_kit::menu::PopupMenu>| {
        menu.when(is_dir, |menu| {
            menu.item(PopupMenuItem::new(Copy::show_gallery()).on_click(move |_, _, cx| {
                shown.update(cx, |this, cx| {
                    show_gallery(this, true, Some(gallery.clone()), true);
                    cx.notify();
                });
            }))
        })
        .item(PopupMenuItem::new(Copy::copy_path()).on_click(move |_, _, cx| {
            cx.write_to_clipboard(ClipboardItem::new_string(copy.clone()));
            copied.update(cx, |this, cx| {
                this.state.copied = Some(std::time::Instant::now());
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(2600)).await;
                    let _ = this.update(cx, |_, cx| cx.notify());
                })
                .detach();
                cx.notify();
            });
        }))
        .when(here, |menu| {
            menu.item(PopupMenuItem::new(Copy::file_manager()).on_click(move |_, _, _| core::launch(&manager, true)))
        })
    };
    page.state.menu = Some(MenuAt::open(at, on, window, cx, fill, |page: &mut FilesPage| page.state.menu = None));
}

#[cfg(test)]
fn files_window(cx: &mut gpui::TestAppContext, page: FilesPage) -> (gpui::Entity<FilesPage>, &mut gpui::VisualTestContext) {
    cx.update(crate::picture::init);
    let mut view = None;
    let (_, cx) = cx.add_window_view(|window, cx| {
        let entity = cx.new(|_| page);
        view = Some(entity.clone());
        gpui_kit::Root::new(entity, window, cx)
    });
    (view.unwrap(), cx)
}

/// Exercise the same list, prepaint measurement, scale and thumbnail slots as a real Files window.
#[cfg(test)]
#[gpui::test]
fn gallery_measures_wrapping_and_keeps_a_visible_preview_across_scale_changes(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let entry = |name: &str, is_dir| Entry { path: format!("/fixture/{name}"), name: name.into(), is_dir };
    let photo = entry("pano.png", false);
    let path = photo.path.clone();
    let (page, cx) = files_window(cx, {
        let mut page = FilesPage::new(false);
        page.width = 528.;
        page.metrics = Some(Metrics::of(&crate::theme::load(None).unwrap()));
        page.folder = Some("/fixture".into());
        page.state.now.root = page.folder.clone();
        page.state.now.gallery = page.folder.clone();
        page.state.gallery_entries = Some(("/fixture".into(),
            (0..20).map(|i| entry(&format!("Folder number {i}"), true)).collect(),
            vec![(photo, 4., true)]));
        // A fixture whose 480 px preview has already landed. The 960 px job has failed.
        let mut png = Vec::new();
        image::RgbaImage::new(4, 1).write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        page.state.thumbs.insert((path.clone(), 480), (Visit::default(), Some(Arc::new(png.into()))));
        page.state.thumbs.insert((path.clone(), 960), (Visit::default(), Some(Arc::default())));
        page
    });
    cx.simulate_resize(gpui::size(px(528.), px(900.)));
    cx.simulate_scale_factor_change(1.);
    cx.run_until_parked();
    let key = (path.clone(), 480);
    let first = page.read_with(cx, |page, _| {
        assert!(page.state.folder_height.get() > 40., "folder buttons did not wrap");
        page.state.thumbs[&key].0.clone()
    });
    cx.simulate_scale_factor_change(2.);
    page.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    page.read_with(cx, |page, _| {
        let pinned = &page.state.thumbs[&key].0;
        assert!(!first.same(pinned), "the 2x slot must pin the 1x result after the 2x job fails");
        assert!(pinned.current());
    });
    assert!(!first.current(), "the old visit must actually have ended");
    page.update(cx, |page, _| {
        trim_thumbnails(&mut page.state, 0);
        assert!(page.state.thumbs.contains_key(&key), "trim evicted the visible fallback");
    });
    // Resize back down with only a higher-resolution preview available.
    page.update(cx, |page, cx| {
        let ready = page.state.thumbs.remove(&key).unwrap();
        page.state.thumbs.insert((path.clone(), 960), ready);
        page.state.thumbs.insert(key.clone(), (Visit::default(), None));
        cx.notify();
    });
    cx.simulate_scale_factor_change(1.);
    cx.run_until_parked();
    page.read_with(cx, |page, _| {
        let fallback = &page.state.thumbs[&(path, 960)].0;
        assert!(fallback.current() && !first.same(fallback), "the 1x slot must pin the larger result");
    });
}


#[cfg(test)]
#[gpui::test]
fn remote_tree_only_asks_for_what_is_hovered(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let requests = Rc::new(std::cell::RefCell::new(Vec::new()));
    let (got, films) = (requests.clone(), requests.clone());
    let (page, cx) = files_window(cx, {
        let mut page = FilesPage::new(false);
        page.width = 528.;
        page.metrics = Some(Metrics::of(&crate::theme::load(None).unwrap()));
        page.folder = Some("/fixture".into());
        page.state.now.root = page.folder.clone();
        page.elsewhere(Some(Elsewhere {
            host: "test".into(),
            home: None,
            list: Rc::new(|_, _| Task::ready(Ok(Arc::new(["a.pdf","b.png","c.mp4"].map(|name| Item {
                // (a video that's too big to be fetched unasked)
                name: name.into(), dir: false, ignored: false, size: Some(if name == "c.mp4" { 1 << 30 } else { 20 }), stamp: "one".into(),
            }).to_vec())))),
            fetch: Rc::new(move |path, _, _| {
                got.borrow_mut().push(path.to_string());
                Task::ready(Err("offline".into()))
            }),
            film: Rc::new(move |path, _, visit, _| {
                assert!(visit.current());
                films.borrow_mut().push(format!("film {path}"));
                Task::ready(None)
            }),
        }));
        page
    });
    cx.simulate_resize(gpui::size(px(528.),px(600.)));
    cx.run_until_parked();
    assert!(requests.borrow().is_empty());
    for name in ["a.pdf", "b.png", "c.mp4"] {
        let bounds = cx.debug_bounds(name).expect("remote row");
        cx.simulate_mouse_move(bounds.center(), None, Default::default());
        cx.executor().advance_clock(std::time::Duration::from_secs(2));
        cx.run_until_parked();
        if name == "a.pdf" {
            page.read_with(cx, |page,_| assert!(page.state.thumbs.is_empty()));
        }
    }
    assert_eq!(requests.borrow().as_slice(), ["/fixture/b.png", "film /fixture/c.mp4"]);
}

/// A host's picture changes: what was shown stays till the folder's been read again and the new one's made, however
/// often that fails.
#[cfg(test)]
#[gpui::test]
fn a_changed_picture_is_made_again_while_what_was_shown_stays(cx: &mut gpui::TestAppContext) {
    cx.update(gpui_kit::init);
    let dir = tempfile::tempdir().unwrap();
    let here = dir.path().join("plan.png");
    let write = |w: u32| image::RgbaImage::new(w, 100).save(&here).unwrap();
    write(200);
    // (the picture's stamp there, whether the host's there, how often it was fetched)
    let there = Rc::new(std::cell::RefCell::new(("one", true, 0)));
    let (listed, fetched, brought) = (there.clone(), there.clone(), here.clone());
    let (page, cx) = files_window(cx, {
        let mut page = FilesPage::new(false);
        page.width = 528.;
        page.metrics = Some(Metrics::of(&crate::theme::load(None).unwrap()));
        page.folder = Some("/fixture".into());
        page.state.now.root = page.folder.clone();
        page.state.now.gallery = page.folder.clone();
        page.elsewhere(Some(Elsewhere {
            host: "test".into(),
            home: None,
            list: Rc::new(move |_, _| Task::ready(Ok(Arc::new(vec![Item {
                name: "plan.png".into(), dir: false, ignored: false, size: Some(20), stamp: listed.borrow().0.into(),
            }])))),
            fetch: Rc::new(move |_, _, _| {
                let mut there = fetched.borrow_mut();
                there.2 += 1;
                Task::ready(if there.1 { Ok(brought.clone()) } else { Err("offline".into()) })
            }),
            film: Rc::new(|_, _, _, _| Task::ready(None)),
        }));
        page
    });
    cx.simulate_resize(gpui::size(px(528.), px(600.)));
    cx.run_until_parked();
    let made = |cx: &mut gpui::VisualTestContext| page.read_with(cx, |page, _| {
        assert_eq!(page.state.thumbs.len(), 1);
        page.state.thumbs.values().next().and_then(|(_, data)| data.clone()).filter(|data| !data.is_empty()).expect("a picture shown")
    });
    let first = made(cx);
    assert_eq!(there.borrow().2, 1);
    // Drawn again soon after, nothing's asked for.
    page.update(cx, |_, cx| cx.notify());
    cx.run_until_parked();
    assert_eq!(there.borrow().2, 1);
    let long_ago = |cx: &mut gpui::VisualTestContext| {
        page.update(cx, |page, cx| {
            let at = page.state.read_at.get_mut("/fixture").unwrap();
            *at = at.checked_sub(REREAD * 2).unwrap();
            cx.notify();
        });
        cx.run_until_parked();
    };
    // It changed there, and its host went away.
    write(300);
    *there.borrow_mut() = ("two", false, 0);
    long_ago(cx);
    assert_eq!(there.borrow().2, 1);
    assert!(Arc::ptr_eq(&made(cx), &first), "still shown");
    there.borrow_mut().1 = true;
    cx.executor().advance_clock(RETRY + Duration::from_secs(1));
    cx.run_until_parked();
    assert_eq!(there.borrow().2, 2);
    assert!(!Arc::ptr_eq(&made(cx), &first), "the new one");
    page.read_with(cx, |page, _| assert!(page.state.stale.is_empty() && page.state.remaking.is_empty()));
}

/// What's marked as a folder of this machine's changes.
#[test]
fn a_change_marks_what_it_is_of_and_no_more() {
    let mut state = State::default();
    let png = || Some(Arc::new(vec![1].into()));
    for path in ["/f/a.png", "/f/b.png", "/f/in/c.png"] {
        state.thumbs.insert((path.into(), 480), (Visit::default(), png()));
        state.shapes.insert(path.into(), 2.);
    }
    state.shapes.insert("/f/away.png".into(), 2.);
    state.gallery_entries = Some(("/f".into(), vec![], vec![]));
    state.changed("/f", Some("/f/a.png"));
    let stale = |state: &State| state.stale.iter().map(|(p, _)| p.clone()).collect::<BTreeSet<_>>();
    assert_eq!(stale(&state), ["/f/a.png".to_owned()].into());
    assert!(state.gallery_old && state.shapes.len() == 4);
    state.changed("/f", None);
    assert_eq!(stale(&state), ["/f/a.png".to_owned(), "/f/b.png".to_owned()].into());
    assert!(!state.shapes.contains_key("/f/away.png") && state.shapes.contains_key("/f/a.png"));
}

#[test]
fn a_folder_changed_while_its_read_is_read_again() {
    let mut state = State::default();
    let one = vec![Entry { path: "/f/a".into(), name: "a".into(), is_dir: false }];
    assert!(state.children("/f").is_empty());
    assert_eq!(std::mem::take(&mut state.wanted), ["/f"]);
    state.listing.insert("/f".into());
    state.changed("/f", Some("/f/b"));
    state.read("/f".into(), one.clone());
    assert_eq!(state.children("/f"), one);
    assert_eq!(std::mem::take(&mut state.wanted), ["/f"], "it changed meanwhile");
    state.read("/f".into(), one.clone());
    assert!(state.children("/f") == one && state.wanted.is_empty());
}

#[test]
fn shapes_kept_are_the_folder_shown_s_past_the_most() {
    let mut state = State::default();
    state.now.gallery = Some("/shown".into());
    assert!(state.shaped("/shown/a", 2.) && !state.shaped("/shown/a", 2.));
    for n in 0..SHAPES * 2 {
        state.shaped(&format!("/other/{n}"), 1.5);
        assert!(state.shapes.len() <= SHAPES);
    }
    assert_eq!(state.shapes.get("/shown/a"), Some(&2.));
}
