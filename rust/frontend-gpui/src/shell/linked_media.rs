//! The files a reply links shown with it (schema/ui/LinkedMedia.element.json): its pictures, videos and PDFs under the
//! paragraph that links them (or beside it: Place), its sounds each a card to play there; and those a folded run of
//! tool calls read, small at the end of its line (ToolGroup.element.json). Which files is client_core::linked_media's;
//! they're looked for, read and drawn small off the window's thread, a host's brought here first
//! (client_core::host_files), but for a video, of which only its start and its index are read (Stream::peek); opened large by lightbox.rs.

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex, PoisonError, Weak, atomic::AtomicU64},
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    host_files,
    host_stream::{OnHost, Stream, Trouble},
    linked_media::{self as core, Kind, Place, clock, token},
};
use frontend_gpui::media::{self, Media, Preview, play::{self, Playing}};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement, ParentElement, SharedString, StatefulInteractiveElement as _, Styled,
    Task, WeakEntity, div, linear_color_stop, linear_gradient, prelude::FluentBuilder, px, relative,
};
use gpui_kit::{
    ActiveTheme as _,
    thumbnail::{Visit, visible},
};

use super::{
    Shell,
    lightbox::{self, Shown},
    md_links::{self, Base},
    view::{column, icon, row},
};

/// A file of the kinds shown: on this machine, or (from) on a host, with the chat there that links it.
#[derive(Clone, Debug, PartialEq)]
pub struct File {
    pub kind: Kind,
    pub from: Option<(String, String)>,
    pub path: PathBuf,
    pub size: u64,
    /// Which writing of it this is: one written again is read again.
    pub stamp: String,
    /// The source a reply embeds it by (![alt](src)): drawn where it's written, larger, under that.
    pub embedded: Option<core::Embed>,
    /// An embedded picture's own size, if it's known before it's read.
    pub natural: Option<(u32, u32)>,
}

impl File {
    /// One on this machine, if it's there and of a kind that's shown.
    pub fn here(path: &Path) -> Option<Self> {
        let kind = Kind::of(path)?;
        let meta = std::fs::metadata(path).ok().filter(std::fs::Metadata::is_file)?;
        let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).unwrap_or_default();
        Some(Self { kind, from: None, path: path.to_owned(), size: meta.len(), stamp: format!("{}:{}", meta.len(), changed.as_nanos()), embedded: None, natural: None })
    }

    pub fn name(&self) -> String {
        self.path.file_name().unwrap_or_default().to_string_lossy().into_owned()
    }

    fn key(&self) -> String {
        let host = self.from.as_ref().map_or("", |(host, _)| host.as_str());
        format!("{host}\0{}\0{}\0{}", self.path.display(), self.stamp, self.tall())
    }

    /// Which preview of it is kept on disk: this writing's, this tall.
    fn kept_as(&self) -> String {
        format!("{}\0{}", self.stamp, self.tall())
    }

    /// How tall its preview's kept: the tallest it's shown, on a dense screen.
    fn tall(&self) -> u32 {
        if self.embedded.is_some() { EMBEDDED as u32 * 2 } else { TALL }
    }

    /// Where it is on this machine: itself, or a host's once it's been brought here.
    pub fn local(&self) -> Option<PathBuf> {
        match &self.from {
            None => Some(self.path.clone()),
            Some((host, _)) => host_files::here(host, &self.path, &self.stamp),
        }
    }

    /// A video that's on its host only: read there, a part at a time.
    fn film_there(&self) -> bool {
        self.kind == Kind::Video && self.local().is_none()
    }

    /// Small enough to be fetched for its preview before it's asked for.
    fn light(&self) -> bool {
        self.from.is_none() || self.size as f32 <= token("fetch-most") * 1024. * 1024.
    }

    /// As the large view has it.
    pub fn shown(&self) -> Shown {
        let preview = known(self);
        Shown {
            data: preview.and_then(|p| p.picture.clone()).unwrap_or_else(|| Arc::default()),
            name: self.name(),
            path: self.from.is_none().then(|| self.path.to_string_lossy().into_owned()),
            media: Some(self.clone()),
            ..Shown::default()
        }
    }
}

/// A reply's block (its bytes) and the files shown with it.
type Blocks = Rc<Vec<(Range<usize>, Vec<File>)>>;
type Linked = Vec<(Range<usize>, Vec<core::Link>)>;
/// What files are looked for by: the chat's folder and host, and the text (or the paths) they're named in.
type Key = (Base, u64);

struct Plan {
    linked: Rc<Linked>,
    files: Blocks,
    looked: Instant,
    asked: u64,
}

enum Want {
    Look(Key),
    Preview(File, Visit),
}

#[derive(Default)]
struct Held {
    plans: HashMap<Key, Plan>,
    /// Each file's preview (None: being made), and when it was last asked for.
    previews: HashMap<String, (Option<Rc<Preview>>, u64)>,
    pending: HashMap<String, Visit>,
    shown: HashMap<String, Visit>,
    shapes: HashMap<String, (f32, u64)>,
    sounds: HashMap<String, (Entity<Playing>, u64)>,
    asks: u64,
    wanted: Vec<Want>,
    /// How many previews are being made.
    making: usize,
    /// The shell's been told there's something wanted.
    told: bool,
    /// The reply still being written (its place in the chat drawn now): its files come once it's done.
    writing: Option<usize>,
    place: Option<Place>,
}

thread_local!(static HELD: RefCell<Held> = RefCell::default());

/// Files are looked at again after this long (this machine's, a host's): one a reply names may be written after it, or
/// again.
const LOOK_AGAIN: (Duration, Duration) = (Duration::from_secs(20), Duration::from_secs(60));
const PLANS: usize = 1024;
const PREVIEWS: usize = 240;
const SOUNDS: usize = 64;
/// A linked file's preview is this tall (File::tall).
const TALL: u32 = 400;
/// An embedded picture's longest side at most (MarkdownImage.element.json).
const EMBEDDED: f32 = 480.;
/// Its line to it.
const LINE_GAP: f32 = 4.;
/// Previews made at a time.
const MAKING: usize = 3;
/// Videos looked into there at a time, whatever asks (a chat's cards, Files).
static LOOKS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(MAKING);
/// One look at a time at each video (File::key).
fn turn(key: String) -> Arc<tokio::sync::Mutex<()>> {
    static TURNS: Mutex<BTreeMap<String, Weak<tokio::sync::Mutex<()>>>> = Mutex::new(BTreeMap::new());
    let mut turns = TURNS.lock().unwrap_or_else(PoisonError::into_inner);
    turns.retain(|_, turn| turn.strong_count() > 0);
    if let Some(turn) = turns.get(&key).and_then(Weak::upgrade) {
        return turn;
    }
    let turn = Arc::default();
    turns.insert(key, Arc::downgrade(&turn));
    turn
}

/// A preview its host was away for is made again this long after, or as it's back.
const ANEW: Duration = Duration::from_secs(10);

/// A video's first part's waited for this long.
const OPENS: Duration = Duration::from_secs(15);

/// A video's preview made of what little of it (stream) that takes, and kept. None: its host's gone (there), or it's
/// out of sight.
async fn film(stream: Stream, file: File, visit: Visit, there: impl Fn() -> bool) -> Option<Result<Preview, String>> {
    let read = Media::There(stream.clone());
    let mut made = tokio::task::spawn_blocking(move || {
        let made = media::film(&read, file.tall())?;
        keep(&file, &made);
        Ok(made)
    });
    let mut dropped = false;
    loop {
        tokio::select! {
            made = &mut made => {
                let made = made.unwrap_or_else(|e| Err(e.to_string()));
                // (the system gives up on one that's stopped coming by itself, sooner than this does)
                return (made.is_ok() || !dropped && !stream.was_away()).then_some(made);
            }
            () = tokio::time::sleep(Duration::from_millis(250)) => if !dropped && (!visit.current() || !there() || stream.lost().is_some()) {
                dropped = true;
                stream.close();
            }
        }
    }
}

/// The preview kept of a video there from when it was last made.
fn kept(file: &File) -> Option<Preview> {
    let (host, _) = file.from.as_ref()?;
    let (picture, length) = host_files::preview(host, &file.path, &file.kept_as())?;
    let size = client_core::pictures::size(&picture)?;
    Some(Preview { picture: Some(Arc::new(picture.into())), size, length: Duration::from_millis(length), ..Preview::default() })
}

fn keep(file: &File, made: &Preview) {
    let (Some((host, _)), Some(picture)) = (&file.from, &made.picture) else { return };
    if let Err(why) = host_files::keep_preview(host, &file.path, &file.kept_as(), picture, made.length.as_millis() as u64) {
        eprintln!("{}: its preview isn't kept: {why}", file.path.display());
    }
}

/// What's drawn next is a chat whose reply at writing is still being written, its files where place says.
pub(super) fn enter(writing: Option<usize>, place: Place) {
    HELD.with_borrow_mut(|h| {
        h.writing = writing;
        h.place = Some(place);
    });
}

/// The least lately asked for let go of, past most.
pub(super) fn trim<K: Clone + Eq + std::hash::Hash, V>(map: &mut HashMap<K, V>, most: usize, asked: impl Fn(&V) -> u64) {
    if map.len() <= most {
        return;
    }
    let mut all: Vec<(u64, K)> = map.iter().map(|(k, v)| (asked(v), k.clone())).collect();
    all.sort_unstable_by_key(|(asked, _)| *asked);
    for (_, k) in all.into_iter().take(map.len() - most * 3 / 4) {
        map.remove(&k);
    }
}

/// Wanted of the shell, once it's done drawing.
fn want(want: Want, shell: &WeakEntity<Shell>, cx: &mut App) {
    let told = HELD.with_borrow_mut(|h| {
        h.wanted.push(want);
        std::mem::replace(&mut h.told, true)
    });
    if !told {
        let shell = shell.clone();
        cx.defer(move |cx| {
            HELD.with_borrow_mut(|h| h.told = false);
            let _ = shell.update(cx, |this, cx| this.linked_work(cx));
        });
    }
}

/// The files linked names, those known to be there; looked for if they haven't been (lately).
fn planned(what: u64, linked: impl FnOnce(&Base) -> Linked, shell: &WeakEntity<Shell>, cx: &mut App) -> Option<Blocks> {
    let key = (md_links::base()?, what);
    let (files, look) = HELD.with_borrow_mut(|h| {
        h.asks += 1;
        let asked = h.asks;
        let mut look = false;
        if !h.plans.contains_key(&key) {
            let linked = Rc::new(linked(&key.0));
            look = !linked.is_empty();
            h.plans.insert(key.clone(), Plan { linked, files: Rc::default(), looked: Instant::now(), asked });
            trim(&mut h.plans, PLANS, |p| p.asked);
        }
        let plan = h.plans.get_mut(&key)?;
        plan.asked = asked;
        let again = if matches!(key.0, Base::Here(_)) { LOOK_AGAIN.0 } else { LOOK_AGAIN.1 };
        if !plan.linked.is_empty() && plan.looked.elapsed() > again {
            plan.looked = Instant::now();
            look = true;
        }
        Some((Rc::clone(&plan.files), look))
    })?;
    if look {
        want(Want::Look(key), shell, cx);
    }
    (!files.is_empty()).then_some(files)
}

fn plan(text: &str, shell: &WeakEntity<Shell>, cx: &mut App) -> Option<Blocks> {
    planned(
        frontend_gpui::ui::hash(text),
        |base| {
            let (folder, home) = match base {
                Base::Here(folder) => (Some(folder.clone()), Some(client_core::links::home())),
                Base::Remote { folder, home, .. } => (folder.clone(), home.clone()),
            };
            core::linked(text, folder.as_deref(), home.as_deref())
        },
        shell,
        cx,
    )
}

/// The files a reply already drawn shows, in order (the large view steps through them).
pub(super) fn of_reply(text: &str, base: Option<&Base>) -> Vec<File> {
    let Some(base) = base.cloned() else { return Vec::new() };
    HELD.with_borrow(|h| {
        let blocks = h.plans.get(&(base, frontend_gpui::ui::hash(text))).map(|p| Rc::clone(&p.files)).unwrap_or_default();
        blocks.iter().flat_map(|(_, files)| files.iter().cloned()).collect()
    })
}

/// A file's preview, if it's been made.
fn known(file: &File) -> Option<Rc<Preview>> {
    HELD.with_borrow(|h| h.previews.get(&file.key()).and_then(|(p, _)| p.clone()))
}

/// A sound's shape, if it's been read.
pub(super) fn peaks(file: &File) -> Vec<f32> {
    known(file).map(|p| p.peaks.clone()).unwrap_or_default()
}

impl Held {
    fn complete(&mut self, key: String, visit: &Visit, made: Preview) {
        if !self.pending.get(&key).is_some_and(|v| v.same(visit)) {
            return;
        }
        self.pending.remove(&key);
        if !visit.current() {
            self.previews.remove(&key);
            self.shown.remove(&key);
            return;
        }
        if made.picture.is_some() {
            let ratio = made.size.0 as f32 / made.size.1.max(1) as f32;
            self.shapes.insert(key.clone(), (ratio, self.asks));
            trim(&mut self.shapes, 4096, |(_, asked)| *asked);
        }
        if let Some((kept, _)) = self.previews.get_mut(&key) {
            *kept = Some(Rc::new(made));
        }
        self.trim_finished();
    }

    fn trim_finished(&mut self) {
        while self.previews.len() > PREVIEWS {
            let victim = self.previews.iter()
                .filter(|(key, (made, _))| made.is_some() && !self.shown.get(*key).is_some_and(Visit::current))
                .min_by_key(|(_, (_, asked))| *asked)
                .map(|(key, _)| key.clone());
            let Some(key) = victim else { break };
            self.previews.remove(&key);
            self.shown.remove(&key);
        }
    }

    fn request_preview(&mut self, key: String, visit: &Visit) -> (Option<Rc<Preview>>, bool) {
        let h = self;
        h.asks += 1;
        let asked = h.asks;
        h.shown.insert(key.clone(), visit.clone());
        if h.pending.get(&key).is_some_and(|ticket| !ticket.current()) {
            h.pending.remove(&key);
            h.previews.remove(&key);
        }
        match h.previews.get_mut(&key) {
            Some((made, when)) => {
                *when = asked;
                (made.clone(), false)
            }
            None => {
                h.pending.insert(key.clone(), visit.clone());
                h.previews.insert(key, (None, asked));
                h.trim_finished();
                (None, true)
            }
        }
    }
}

/// A file's preview, made if it hasn't been.
fn preview(file: &File, visit: Visit, shell: &WeakEntity<Shell>, cx: &mut App) -> Option<Rc<Preview>> {
    let (found, make) = HELD.with_borrow_mut(|h| h.request_preview(file.key(), &visit));
    if make {
        want(Want::Preview(file.clone(), visit), shell, cx);
    }
    found
}

/// A sound's player: the same one wherever it's shown.
pub(super) fn sound(file: &File, shell: &WeakEntity<Shell>, cx: &mut App) -> Entity<Playing> {
    let key = file.key();
    let asked = HELD.with_borrow_mut(|h| {
        h.asks += 1;
        h.asks
    });
    if let Some(found) = HELD.with_borrow_mut(|h| {
        h.sounds.get_mut(&key).map(|(p, when)| {
            *when = asked;
            p.clone()
        })
    }) {
        return found;
    }
    let made = playing(file, None, shell, cx);
    HELD.with_borrow_mut(|h| {
        h.sounds.insert(key, (made.clone(), asked));
        // (one playing isn't the least lately asked for while it's drawn; let go of, it stops)
        trim(&mut h.sounds, SOUNDS, |(_, asked)| *asked);
    });
    made
}

/// The sounds' players (the voice:click-media scene).
#[cfg(feature = "snapshot")]
pub(super) fn sounds() -> Vec<Entity<Playing>> {
    HELD.with_borrow(|h| h.sounds.values().map(|(p, _)| p.clone()).collect())
}

/// A video or a sound to be played: had (Shell::media) as it's first told to; opened, it's had already.
pub(super) fn playing(file: &File, opened: Option<Media>, shell: &WeakEntity<Shell>, cx: &mut App) -> Entity<Playing> {
    let (file, shell) = (file.clone(), shell.clone());
    let (kind, told) = (file.kind, known(&file).map_or(Duration::ZERO, |p| p.length));
    let opened = std::cell::Cell::new(opened);
    cx.new(|_| {
        Playing::new(kind, told, move |cx: &mut App| {
            if let Some(opened) = opened.take() {
                return Task::ready(Ok(opened));
            }
            // (asked for a moment later: it's told to play from within the window's own update, as the large view opens)
            let (file, shell) = (file.clone(), shell.clone());
            cx.spawn(async move |cx| match shell.update(cx, |this, cx| this.media(&file, Arc::default(), cx)) {
                Ok(brought) => brought.await,
                Err(e) => Err(e.to_string()),
            })
        })
    })
}

impl Shell {
    /// A file here to be read: itself, or a host's fetched (got: how much of it has come).
    pub(super) fn bring(&self, file: &File, got: Arc<AtomicU64>, cx: &mut Context<Self>) -> Task<Result<PathBuf, String>> {
        match (file.local(), &file.from) {
            (Some(here), _) => Task::ready(Ok(here)),
            (None, Some(from)) => self.bring_from(from, &file.path, &file.stamp, got, cx),
            (None, None) => Task::ready(Ok(file.path.clone())),
        }
    }

    /// A host's file read there as it comes; peek: only a look at a little of it, its host not hurried to if it's away.
    fn stream(&self, file: &File, peek: bool) -> Option<impl Future<Output = Result<Stream, Trouble>> + Send + use<>> {
        let (host, session) = file.from.clone()?;
        let (name, network, path) = (self.host_label(&host), self.network.clone(), file.path.clone());
        let client = move || if peek { network.client(&host) } else { network.wanted(&host) };
        let source = OnHost { client, session, path: path.clone() };
        Some(async move { if peek { Stream::peek(source, &path, &name).await } else { Stream::open(source, &path, &name).await } })
    }

    /// A file to be played: itself, a host's video as it comes, any other of a host's fetched (got: how much of it has
    /// come), as a video is whose host can't send part of one.
    pub(super) fn media(&self, file: &File, got: Arc<AtomicU64>, cx: &mut Context<Self>) -> Task<Result<Media, String>> {
        if !file.film_there() {
            let brought = self.bring(file, got, cx);
            return cx.background_spawn(async move { brought.await.map(Media::Here) });
        }
        let Some(opened) = self.stream(file, false) else { return Task::ready(Err(say("linked_media.host_gone", &[]))) };
        let opened = self.runtime.spawn(opened);
        let file = file.clone();
        cx.spawn(async move |weak, cx| match opened.await.map_err(|e| e.to_string())? {
            Ok(stream) => Ok(Media::There(stream)),
            Err(Trouble::Refused(why)) => Err(why),
            Err(Trouble::Away) => Err(say("linked_media.host_gone", &[])),
            Err(Trouble::Whole) => {
                let brought = weak.update(cx, |this, cx| this.bring(&file, got, cx)).map_err(|e| e.to_string())?;
                brought.await.map(Media::Here)
            }
        })
    }

    /// Any file on a host (its chat) fetched: where it is here.
    fn bring_from(&self, from: &(String, String), path: &Path, stamp: &str, got: Arc<AtomicU64>, cx: &mut Context<Self>) -> Task<Result<PathBuf, String>> {
        let (host, session) = from.clone();
        let Some(client) = self.network.client(&host) else {
            return Task::ready(Err(say("linked_media.host_gone", &[])));
        };
        let (path, stamp) = (path.to_owned(), stamp.to_owned());
        let task = self.runtime.spawn(async move { host_files::fetch(&host, &client, &session, &path, &stamp, &got).await });
        cx.background_spawn(async move { task.await.unwrap_or_else(|e| Err(e.to_string())) })
    }

    /// A path on a host opened: a folder in Files; what the large view shows there (among beside, Files' folder of it);
    /// any other file brought here, then read as this machine's is. All over the window it was asked for in.
    pub(super) fn open_there(&mut self, from: (String, String), path: PathBuf, beside: Vec<File>, over: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        self.open_there_at(from, path, None, beside, over, cx);
    }

    /// open_there, a file read as code or text at a line of it.
    pub(super) fn open_there_at(&mut self, from: (String, String), path: PathBuf, line: Option<i64>, beside: Vec<File>, over: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if self.network.client(&from.0).is_none() {
            self.failure = Some(not_fetched(&name, &say("linked_media.host_gone", &[])));
            return cx.notify();
        }
        // (the box the click took the keys from: theirs again once what's come is left, if they've gone nowhere since)
        let pressed = self.pressed_from.clone();
        let listed = self.item_there(&from.0, &path, cx);
        cx.spawn(async move |weak, cx| {
            let item = listed.await;
            if item.as_ref().is_some_and(|i| i.dir) {
                let _ = weak.update(cx, |this, cx| {
                    this.open_in_files(&path, true, cx);
                    this.main_in_front(Some(over), cx);
                });
                return;
            }
            if let Some(file) = item.as_ref().and_then(|i| there(&from, &path, i)) {
                let _ = over.update(cx, |_, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        let among = (!beside.is_empty()).then(|| beside.iter().map(File::shown).collect());
                        this.pressed_from = pressed;
                        this.open_picture_among(&file.shown(), among, None, window, cx);
                        this.pressed_from = None;
                    });
                });
                return;
            }
            // (not listed there: fetched all the same, for its host to say why not)
            let stamp = item.map(|i| i.stamp).unwrap_or_default();
            let Ok(brought) = weak.update(cx, |this, cx| this.bring_from(&from, &path, &stamp, Arc::default(), cx)) else { return };
            let brought = brought.await;
            let _ = over.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let here = match brought {
                        Ok(here) => here.to_string_lossy().into_owned(),
                        Err(why) => {
                            this.failure = Some(not_fetched(&name, &why));
                            return cx.notify();
                        }
                    };
                    let editor = this.area.settings.editor.clone();
                    if frontend_gpui::markdown_file::open(&here, editor.clone(), window, cx) {
                    } else if this.want_code(&here, line.and_then(|n| n.try_into().ok()), cx) {
                        this.main_in_front(Some(over), cx);
                    } else {
                        frontend_gpui::markdown_file::open_in_editor(editor.as_deref(), &here, line.and_then(|n| n.try_into().ok()), cx);
                    }
                });
            });
        })
        .detach();
    }

    /// What a host says is at path there.
    fn item_there(&self, host: &str, path: &Path, cx: &Context<Self>) -> Task<Option<host_files::Item>> {
        let Some(client) = self.network.client(host) else { return Task::ready(None) };
        let (host, path) = (host.to_owned(), path.to_owned());
        let task = self.runtime.spawn(async move { host_files::there(&host, &client, std::slice::from_ref(&path)).await.remove(&path) });
        cx.background_spawn(async move { task.await.ok().flatten() })
    }

    /// A picture's file on a host (its chat) brought here unasked: None, it isn't there, or isn't small enough for that.
    pub(super) fn light_file(&self, from: (String, String), path: PathBuf, cx: &mut Context<Self>) -> Task<Option<PathBuf>> {
        let listed = self.item_there(&from.0, &path, cx);
        cx.spawn(async move |weak, cx| {
            let file = there(&from, &path, &listed.await?).filter(|f| f.kind == Kind::Image && f.light())?;
            weak.update(cx, |this, cx| this.bring(&file, Arc::default(), cx)).ok()?.await.ok()
        })
    }

    /// A tool's picture (held: the chat's copy) opened in the app the system opens it with: the file it was read from, on
    /// a host (its chat), brought here if it's a picture or a PDF; what's held if it's anything else, or can't be had.
    pub(super) fn open_picture_outside(&mut self, from: (String, String), path: PathBuf, held: Arc<client_core::encoded::Encoded>, cx: &mut Context<Self>) {
        if !matches!(Kind::of(&path), Some(Kind::Image | Kind::Pdf)) {
            if let Some(kept) = frontend_gpui::picture::kept(&held) {
                cx.open_with_system(&kept);
            }
            return;
        }
        let listed = self.item_there(&from.0, &path, cx);
        cx.spawn(async move |weak, cx| {
            // (not listed there: fetched all the same, for its host to say why not)
            let stamp = listed.await.map(|i| i.stamp).unwrap_or_default();
            let Ok(brought) = weak.update(cx, |this, cx| this.bring_from(&from, &path, &stamp, Arc::default(), cx)) else { return };
            let brought = brought.await;
            let _ = weak.update(cx, |this, cx| match brought.or_else(|why| frontend_gpui::picture::kept(&held).ok_or(why)) {
                Ok(here) => cx.open_with_system(&here),
                Err(why) => {
                    this.failure = Some(not_fetched(&path.file_name().unwrap_or_default().to_string_lossy(), &why));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// A link to a picture, a video, a sound or a PDF opened from its menu: large, or in its own app.
    pub(super) fn open_media(&mut self, linked: md_links::Linked, outside: bool, over: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        let file = match linked {
            md_links::Linked::Here { path, .. } => File::here(&path),
            md_links::Linked::Remote { host, session, path } => match host_files::known(&host, &path) {
                Some(item) => there(&(host, session), &path, &item),
                None => return self.open_there((host, session), path, Vec::new(), over, cx),
            },
        };
        let Some(file) = file else { return };
        if outside {
            return self.open_file_outside(&file, cx);
        }
        cx.spawn(async move |weak, cx| {
            let _ = over.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.open_picture(&file.shown(), None, window, cx));
            });
        })
        .detach();
    }

    /// What was wanted as the window was drawn: files looked for, previews made; drawn again as they come.
    fn linked_work(&mut self, cx: &mut Context<Self>) {
        let mut later = Vec::new();
        for want in HELD.with_borrow_mut(|h| std::mem::take(&mut h.wanted)) {
            match want {
                Want::Look(key) => self.look(key, cx),
                Want::Preview(file, visit) => {
                    if !visit.current() {
                        forget(&file, &visit);
                        continue;
                    }
                    // (a video there waits its turn at LOOKS instead, maybe behind Files' ones: it holds up nothing here)
                    let counted = !file.film_there();
                    let room = !counted || HELD.with_borrow_mut(|h| {
                        let room = h.making < MAKING;
                        h.making += usize::from(room);
                        room
                    });
                    if room {
                        self.make_preview(file, visit, counted, cx)
                    } else {
                        later.push(Want::Preview(file, visit))
                    }
                }
            }
        }
        HELD.with_borrow_mut(|h| h.wanted.extend(later));
    }

    fn look(&mut self, key: Key, cx: &mut Context<Self>) {
        let Some(linked) = HELD.with_borrow(|h| h.plans.get(&key).map(|p| Rc::clone(&p.linked))) else { return };
        let paths: Vec<PathBuf> = linked.iter().flat_map(|(_, links)| links.iter().map(|l| l.path.clone())).collect();
        let embedded: std::collections::HashSet<PathBuf> =
            linked.iter().flat_map(|(_, links)| links).filter(|l| l.embedded.is_some()).map(|l| l.path.clone()).collect();
        let found: Task<HashMap<PathBuf, File>> = match &key.0 {
            Base::Here(_) => cx.background_spawn(async move {
                paths
                    .into_iter()
                    .filter_map(|p| {
                        // (one drawn in the reply has its place there at once)
                        let file = File::here(&p)?;
                        let natural = embedded.contains(&p).then(|| client_core::pictures::size_of(&p)).flatten();
                        Some((p, File { natural, ..file }))
                    })
                    .collect()
            }),
            Base::Remote { host, session, .. } => {
                let (host, session) = (host.clone(), session.clone());
                let Some(client) = self.network.client(&host) else {
                    // (its host isn't connected: looked for again as the chat's next drawn)
                    HELD.with_borrow_mut(|h| h.plans.remove(&key));
                    return;
                };
                let task = self.runtime.spawn(async move {
                    let found = host_files::there(&host, &client, &paths).await;
                    let from = (host, session);
                    found.into_iter().filter(|(_, item)| !item.dir).filter_map(|(path, item)| Some((path.clone(), there(&from, &path, &item)?))).collect()
                });
                cx.background_spawn(async move { task.await.unwrap_or_default() })
            }
        };
        cx.spawn(async move |weak, cx| {
            let found = found.await;
            let files: Vec<(Range<usize>, Vec<File>)> = linked
                .iter()
                .map(|(range, links)| {
                    let file = |l: &core::Link| Some(File { embedded: l.embedded.clone(), ..found.get(&l.path)?.clone() });
                    (range.clone(), links.iter().filter_map(file).collect::<Vec<_>>())
                })
                .filter(|(_, files)| !files.is_empty())
                .collect();
            let changed = HELD.with_borrow_mut(|h| {
                let plan = h.plans.get_mut(&key).filter(|p| *p.files != files)?;
                plan.files = Rc::new(files);
                Some(())
            });
            if changed.is_some() {
                let _ = weak.update(cx, |_, cx| cx.notify());
            }
        })
        .detach();
    }

    /// file's preview made and kept (counted: as one of MAKING).
    fn make_preview(&mut self, file: File, visit: Visit, counted: bool, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let made = Self::made_preview(&weak, &file, &visit, cx).await;
            let away = made.is_none();
            // (one that can't be read is shown by its name: opened, it says why)
            let made = made.unwrap_or_else(|| Ok(Preview::default())).unwrap_or_else(|why| {
                eprintln!("{}: no preview of it: {why}", file.path.display());
                Preview::default()
            });
            let key = file.key();
            HELD.with_borrow_mut(|h| {
                h.making -= usize::from(counted);
                h.complete(key.clone(), &visit, made);
            });
            let drawn = weak.update(cx, |this, cx| {
                this.linked_work(cx);
                cx.notify();
            });
            if !away || drawn.is_err() {
                return;
            }
            if Self::anew(&weak, &file, &visit, cx).await.is_err() {
                return;
            }
            // (what's shown of it stays till it's made; unless it's being made already)
            let again = HELD.with_borrow_mut(|h| {
                if h.pending.contains_key(&key) {
                    return false;
                }
                if !visit.current() || !h.previews.contains_key(&key) {
                    h.previews.remove(&key);
                    return false;
                }
                h.pending.insert(key, visit.clone());
                h.wanted.push(Want::Preview(file, visit));
                true
            });
            if again {
                let _ = weak.update(cx, |this, cx| this.linked_work(cx));
            }
        })
        .detach();
    }

    /// Waits till a preview file's host was away for is to be made again: ANEW later, as it's back, or as it's
    /// been made for something else that shows it (or it's not shown).
    async fn anew(weak: &WeakEntity<Self>, file: &File, visit: &Visit, cx: &mut gpui::AsyncApp) -> anyhow::Result<()> {
        let (since, mut gone) = (Instant::now(), false);
        while visit.current() && since.elapsed() < ANEW || gone {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let there = weak.update(cx, |this, _| this.host_there(file))?;
            let known = file.clone();
            if !visit.current() || gone && there || cx.background_spawn(async move { kept(&known).is_some() }).await {
                break;
            }
            gone = !there;
        }
        Ok(())
    }

    fn host_there(&self, file: &File) -> bool {
        file.from.as_ref().is_none_or(|(host, _)| self.network.client(host).is_some())
    }

    /// file's preview: a video there looked into, anything else brought here if it's small (nothing, if it isn't). None:
    /// its host's away.
    async fn made_preview(weak: &WeakEntity<Self>, file: &File, visit: &Visit, cx: &mut gpui::AsyncApp) -> Option<Result<Preview, String>> {
        let tall = file.tall();
        // (one fetched whole keeps its turn till it's here)
        let mut _held = None;
        if file.film_there() {
            let (of, seen) = (file.clone(), visit.clone());
            let made = weak.update(cx, |this, _| {
                let opened = this.stream(file, true)?;
                let (network, (host, _)) = (this.network.clone(), file.from.clone()?);
                Some(this.runtime.spawn(async move {
                    let hidden = async {
                        while seen.current() {
                            tokio::time::sleep(Duration::from_millis(250)).await;
                        }
                    };
                    let turn = turn(of.key());
                    let known = of.clone();
                    let opened = async {
                        // (its card and Files both want it: one looks, the other has what's kept)
                        let turn = turn.lock_owned().await;
                        if let Ok(Some(kept)) = tokio::task::spawn_blocking(move || kept(&known)).await {
                            return Err(kept);
                        }
                        let look = LOOKS.acquire().await;
                        Ok((tokio::time::timeout(OPENS, opened).await.unwrap_or(Err(Trouble::Away)), look, turn))
                    };
                    let (opened, look, turn) = tokio::select! {
                        opened = opened => match opened {
                            Ok(opened) => opened,
                            Err(kept) => return Ok(Some(Ok(kept))),
                        },
                        () = hidden => return Ok(None),
                    };
                    Ok(match opened {
                        Ok(stream) => film(stream, of, seen, || network.client(&host).is_some()).await,
                        Err(Trouble::Away) => None,
                        // (a host that can't send part of one: by the rule for any other file, below)
                        Err(Trouble::Whole) => return Err((look, turn)),
                        Err(Trouble::Refused(why)) => Some(Err(why)),
                    })
                }))
            });
            match made.ok()??.await {
                Ok(Ok(made)) => return made,
                Ok(Err(held)) => _held = Some(held),
                Err(e) => return Some(Err(e.to_string())),
            }
        }
        if !file.light() && file.local().is_none() {
            return Some(Ok(Preview::default()));
        }
        let here = match weak.update(cx, |this, cx| this.bring(file, Arc::default(), cx)).ok()?.await {
            Ok(here) => here,
            Err(why) => return weak.update(cx, |this, _| this.host_there(file)).ok()?.then_some(Err(why)),
        };
        if !visit.current() {
            return Some(Ok(Preview::default()));
        }
        let kind = file.kind;
        Some(cx.background_spawn(async move { media::preview(&here, kind, tall) }).await)
    }

    /// A file opened in the app the system opens it with, a host's brought here first.
    pub(super) fn open_file_outside(&mut self, file: &File, cx: &mut Context<Self>) {
        let (brought, name) = (self.bring(file, Arc::default(), cx), file.name());
        cx.spawn(async move |weak, cx| {
            let brought = brought.await;
            let _ = weak.update(cx, |this, cx| match brought {
                Ok(path) => cx.open_with_system(&path),
                Err(why) => {
                    this.failure = Some(not_fetched(&name, &why));
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// How Files reads chat's folder, on another host: through that host.
    pub(super) fn files_there(&self, chat: &client_core::state::HostItem, cx: &mut Context<Self>) -> frontend_gpui::side_pages::files::Elsewhere {
        let home = self.network.read(|app| app.hosts.remotes.get(&chat.host)?.info.as_ref()?.home.clone());
        let (host, from) = (chat.host.clone(), (chat.host.clone(), chat.id.clone()));
        let (lists, fetches, films) = (cx.entity().downgrade(), cx.entity().downgrade(), cx.entity().downgrade());
        let filmed = from.clone();
        frontend_gpui::side_pages::files::Elsewhere {
            host: host.clone(),
            home,
            list: Rc::new(move |folder, cx| {
                let (host, folder) = (host.clone(), PathBuf::from(folder));
                let asked = lists.update(cx, |this, cx| {
                    let Some(client) = this.network.client(&host) else { return Task::ready(Err(say("linked_media.host_gone", &[]))) };
                    let task = this.runtime.spawn(async move { host_files::list(&host, &client, &folder).await });
                    cx.background_spawn(async move { task.await.unwrap_or_else(|e| Err(e.to_string())) })
                });
                asked.unwrap_or_else(|e| Task::ready(Err(e.to_string())))
            }),
            fetch: Rc::new(move |path, item, cx| {
                let file = there(&from, path, item);
                let brought = fetches.update(cx, |this, cx| match &file {
                    Some(file) => this.bring(file, Arc::default(), cx),
                    None => Task::ready(Err(String::new())),
                });
                brought.unwrap_or_else(|e| Task::ready(Err(e.to_string())))
            }),
            film: Rc::new(move |path, item, visit, cx| {
                let (file, shell) = (there(&filmed, path, item), films.clone());
                cx.spawn(async move |cx| {
                    let file = file?;
                    let made = loop {
                        match Self::made_preview(&shell, &file, &visit, cx).await {
                            Some(made) => break made,
                            None if !visit.current() => return None,
                            None => Self::anew(&shell, &file, &visit, cx).await.ok()?,
                        }
                    };
                    made.inspect_err(|why| eprintln!("{}: no preview of it: {why}", file.path.display())).ok()?.picture
                })
            }),
        }
    }

    /// Files opened at path (a folder's or a file's, in the open chat's), beside the chat.
    pub(super) fn open_in_files(&mut self, path: &Path, folder: bool, cx: &mut Context<Self>) {
        let path = path.to_string_lossy().into_owned();
        self.side.files.update(cx, |files, _| files.go_to(&path, folder));
        self.show_page(client_core::side_panel::Page::Files, cx);
    }
}

/// A file at path on a host (its chat), if it's of a kind that's shown.
pub(super) fn there(from: &(String, String), path: impl AsRef<Path>, item: &host_files::Item) -> Option<File> {
    let path = path.as_ref();
    Some(File { kind: Kind::of(path)?, from: Some(from.clone()), path: path.to_owned(), size: item.size.unwrap_or(0), stamp: item.stamp.clone(), embedded: None, natural: None })
}

pub(super) fn not_fetched(name: &str, why: &str) -> String {
    say("linked_media.not_fetched", &[("name", name.into()), ("why", why.into())])
}

/// A reply with the files it links shown with it: its text drawn a piece at a time (draw: its number, its Markdown),
/// each piece's files after it. None: it links none, and it's drawn whole.
pub(super) fn reply(
    text: &str,
    index: usize,
    key: usize,
    shell: &WeakEntity<Shell>,
    draw: &mut dyn FnMut(usize, &str, &mut App) -> AnyElement,
    cx: &mut App,
) -> Option<AnyElement> {
    let (writing, place) = HELD.with_borrow(|h| (h.writing, h.place.unwrap_or(Place::DEFAULT)));
    if writing == Some(index) {
        return None;
    }
    let blocks = plan(text, shell, cx)?;
    let gap = px(token("gap"));
    let mut out = column().w_full().gap(gap);
    let mut from = 0;
    let mut n = 0;
    for (i, (range, files)) in blocks.iter().enumerate() {
        // (beside: the text before it by itself, for the files to start level with their own block)
        let start = if place == Place::Beside { range.start } else { from };
        if !text[from..start].trim().is_empty() {
            out = out.child(draw(n, &text[from..start], cx));
            n += 1;
        }
        // (a line that's only pictures drawn here isn't said as well)
        let block = core::without_embeds(&text[range.clone()], |src| files.iter().any(|f| f.embedded.as_ref().is_some_and(|e| e.src == src)));
        let block = format!("{}{block}", &text[start..range.start]);
        from = range.end;
        if block.trim().is_empty() {
            out = out.child(strip(files, &format!("{key}:{i}"), shell, cx));
            continue;
        }
        let said = draw(n, &block, cx);
        n += 1;
        let strip = strip(files, &format!("{key}:{i}"), shell, cx);
        out = match place {
            Place::Below => out.child(said).child(strip),
            // (side by side while there's the width for both, the files under it on anything narrower)
            Place::Beside => {
                let (wide, share) = (token("beside-from"), token("beside-share"));
                out.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_wrap()
                        .items_start()
                        .gap(gap)
                        .child(div().flex_grow(1.).flex_shrink(1.).flex_basis(px(wide * (1. - share) - token("gap"))).min_w_0().child(said))
                        .child(div().flex_none().w(relative(share)).min_w(px(wide * share)).child(strip)),
                )
            }
        };
    }
    if !text[from..].trim().is_empty() {
        out = out.child(draw(n, &text[from..], cx));
    }
    Some(out.into_any_element())
}

/// A block's files: the pictures it embeds, each under where it's from; its other pictures, videos and PDFs in a row (a
/// lone one larger); its sounds each a card under them.
fn strip(files: &[File], key: &str, shell: &WeakEntity<Shell>, cx: &mut App) -> AnyElement {
    let embedded: Vec<AnyElement> = files
        .iter()
        .enumerate()
        .filter_map(|(i, f)| Some(embedded(f, &f.embedded.as_ref()?.src, format!("embedded:{key}:{i}"), shell, cx)))
        .collect();
    let seen: Vec<&File> = files.iter().filter(|f| f.kind != Kind::Audio && f.embedded.is_none()).collect();
    let tall = token(if seen.len() == 1 { "one" } else { "many" });
    let gap = px(token("gap"));
    let tiles: Vec<AnyElement> = seen
        .iter()
        .enumerate()
        .map(|(i, f)| tile(f, tall, seen.len() > 1 || f.kind == Kind::Pdf, format!("linked:{key}:{i}"), shell, cx))
        .collect();
    let sounds: Vec<AnyElement> = files.iter().filter(|f| f.kind == Kind::Audio).map(|f| sound_card(f, format!("linked:{key}:{}", f.path.display()), shell, cx)).collect();
    column()
        .w_full()
        .gap(gap)
        .children(embedded)
        .when(!tiles.is_empty(), |el| el.child(div().w_full().flex().flex_wrap().items_start().gap(gap).children(tiles)))
        .children(sounds)
        .into_any_element()
}

/// A picture a reply embeds: where it's from (as it was written), a link that opens it, over the picture; both have its
/// menu.
fn embedded(file: &File, src: &str, key: String, shell: &WeakEntity<Shell>, cx: &mut App) -> AnyElement {
    let (opened, to) = (file.clone(), shell.clone());
    let line = frontend_gpui::picture_links::line(SharedString::from(format!("{key}/line")), src, say("images.open_with_default_app", &[]), cx)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            let _ = to.update(cx, |this, cx| this.open_file_outside(&opened, cx));
        });
    let line = lightbox::with_menu(line, file.shown(), None, None, shell.clone());
    let own = file.natural.or_else(|| known(file).map(|p| p.size).filter(|(w, h)| *w > 0 && *h > 0));
    let (w, h) = match own {
        Some((w, h)) => fitted(w as f32, h as f32),
        // (a host's, not read yet: its shape if it was once)
        None => match HELD.with_borrow(|h| h.shapes.get(&file.key()).copied()) {
            Some((ratio, _)) => fitted(EMBEDDED * ratio, EMBEDDED),
            None => (320., 240.),
        },
    };
    let (file, shell, well, id) = (file.clone(), shell.clone(), lightbox::well(), key.clone());
    let picture = div().w(px(w)).max_w_full().relative().child(div().w_full().aspect_ratio(w / h)).child(
        visible(frontend_gpui::ui::hash(&key), move |visit, window, cx| {
            let made = preview(&file, visit, &shell, cx);
            lightbox::scope(well, || {
                let radius = px(token("radius"));
                let el = div().id(SharedString::from(id.clone())).size_full().rounded(radius).overflow_hidden()
                    .child(div().absolute().inset_0().size_full().child(slot(&file, made.as_deref(), px(h), window, cx)));
                lightbox::interactive(el, id, file.shown(), shell.clone())
            })
        })
        .absolute()
        .inset_0()
        .size_full(),
    );
    column().w_full().items_start().gap(px(LINE_GAP)).child(div().max_w_full().child(line)).child(picture).into_any_element()
}

/// w × h as an embedded picture's drawn: its longest side at most EMBEDDED, never made larger.
fn fitted(w: f32, h: f32) -> (f32, f32) {
    let scale = (EMBEDDED / w.max(h)).min(1.);
    ((w * scale).max(1.), (h * scale).max(1.))
}

/// ▶ on a picture.
fn play_badge(side: f32) -> AnyElement {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div().size(px(side)).rounded_full().bg(gpui::black().opacity(0.55)).flex().items_center().justify_center().child(
                icon("adwaita/media-playback-start-symbolic.svg").size(px(side * 0.45)).text_color(gpui::white()),
            ),
        )
        .into_any_element()
}

pub(super) fn pages_said(n: usize) -> String {
    if n == 1 { say("linked_media.one_page", &[]) } else { say("linked_media.pages", &[("n", n.to_string().as_str().into())]) }
}

/// A picture, a video's first frame (▶ and how long it is on it) or a PDF's first page: a click opens it large, a right
/// click its menu. named: its name on it (where which is which isn't plain).
fn forget(file: &File, visit: &Visit) {
    let key = file.key();
    HELD.with_borrow_mut(|h| {
        if h.pending.get(&key).is_some_and(|v| v.same(visit)) {
            h.pending.remove(&key);
            h.previews.remove(&key);
            h.shown.remove(&key);
        }
    });
}

fn slot(file: &File, made: Option<&Preview>, tall: gpui::Pixels, window: &mut gpui::Window, cx: &mut App) -> AnyElement {
    match made {
        Some(p) => match &p.picture {
            Some(data) => gpui_kit::thumbnail::image(frontend_gpui::picture::source_in(data, tall), &file.name(), gpui::ObjectFit::Cover, px(token("radius")), window, cx),
            None if file.kind != Kind::Image => div().size_full().flex().items_center().justify_center()
                .child(icon(media::icon(file.kind)).size(px(32.)).text_color(cx.theme().muted_foreground)).into_any_element(),
            // (one a reply embeds: its alt text, as Markdown says one it can't draw)
            None => match file.embedded.as_ref().map(|e| e.alt.trim()).filter(|alt| !alt.is_empty()) {
                Some(alt) => div().italic().child(alt.to_owned()).into_any_element(),
                None => gpui_kit::thumbnail::unavailable(&file.name(), cx),
            },
        },
        None => frontend_gpui::picture::loading(cx)(),
    }
}

fn tile(file: &File, tall: f32, named: bool, key: String, shell: &WeakEntity<Shell>, _cx: &mut App) -> AnyElement {
    let shape = match HELD.with_borrow(|h| h.shapes.get(&file.key()).copied()) {
        Some((ratio, _)) => ratio.clamp(token("narrowest"), token("widest")),
        None => match file.kind {
            Kind::Video => 16. / 9.,
            Kind::Pdf => 0.77,
            _ => 4. / 3.,
        },
    };
    let (file, shell, well) = (file.clone(), shell.clone(), lightbox::well());
    div()
        .flex_shrink(1.)
        .min_w_0()
        .w(px((tall * shape).round()))
        // Include the original 1px card border in the aspect calculation.
        .child(div().w_full().p(px(1.)).child(div().w_full().aspect_ratio(shape)))
        .child(
            visible(frontend_gpui::ui::hash(file.key()), move |visit, window, cx| {
                let made = preview(&file, visit, &shell, cx);
                lightbox::scope(well, || visible_tile(&file, tall, named, key, &shell, made, window, cx))
            })
            .absolute()
            .inset_0()
            .size_full(),
        )
        .into_any_element()
}

fn visible_tile(
    file: &File,
    tall: f32,
    named: bool,
    key: String,
    shell: &WeakEntity<Shell>,
    made: Option<Rc<Preview>>,
    window: &mut gpui::Window,
    cx: &mut App,
) -> AnyElement {
    let theme = cx.theme().clone();
    let picture = made.as_ref().and_then(|p| p.picture.clone());
    let more = match made.as_deref() {
        Some(p) if file.kind == Kind::Video && !p.length.is_zero() => Some(clock(p.length.as_millis() as u64)),
        Some(p) if p.pages > 0 => Some(pages_said(p.pages)),
        Some(_) if picture.is_none() => Some(lightbox::size_said(file.size as usize)),
        _ => None,
    };
    let name = (named || made.is_some() && picture.is_none()).then(|| file.name());
    let radius = px(token("radius"));
    let el = div()
        .id(SharedString::from(key.clone()))
        .size_full()
        .rounded(radius)
        .overflow_hidden()
        .bg(theme.foreground.opacity(0.06))
        .border_1()
        .border_color(theme.foreground.opacity(0.1))
        .child(div().absolute().inset_0().size_full().child(slot(file, made.as_deref(), px(tall), window, cx)))
        .when(file.kind == Kind::Video, |el| {
            el.child(play_badge(if tall >= token("one") { 48. } else { 36. }))
        })
        .when(name.is_some() || more.is_some(), |el| {
            el.child(
                row()
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .gap(px(6.))
                    .px(px(6.))
                    .pt(px(14.))
                    .pb(px(4.))
                    .rounded_b(radius)
                    .bg(linear_gradient(
                        180.,
                        linear_color_stop(gpui::black().opacity(0.), 0.),
                        linear_color_stop(gpui::black().opacity(0.72), 1.),
                    ))
                    .text_size(px(12.))
                    .text_color(gpui::white())
                    .child(div().flex_1().min_w_0().truncate().children(name))
                    .children(more.map(|m| div().flex_none().text_color(gpui::white().opacity(0.85)).child(m))),
            )
        });
    lightbox::interactive(el, key, file.shown(), shell.clone())
}

/// A sound: ▶, its name over its shape, how long it is; played in its place.
fn sound_card(file: &File, key: String, shell: &WeakEntity<Shell>, _cx: &mut App) -> AnyElement {
    let (file, shell) = (file.clone(), shell.clone());
    visible(frontend_gpui::ui::hash(file.key()), move |visit, window, cx| {
        visible_sound(&file, key, &shell, visit, window, cx)
    }).w_full().max_w(px(token("audio"))).h(px(token("audio-height"))).into_any_element()
}

fn visible_sound(
    file: &File, key: String, shell: &WeakEntity<Shell>, visit: Visit, window: &mut gpui::Window, cx: &mut App,
) -> AnyElement {
    let made = preview(file, visit, shell, cx);
    let playing = sound(file, shell, cx);
    let theme = cx.theme().clone();
    let failed = playing.read(cx).failed();
    let name = file.name();
    let peaks = made.as_ref().map(|p| p.peaks.clone()).unwrap_or_default();
    if let Some(p) = &made {
        playing.update(cx, |playing, _| playing.told(p.length));
    }
    let said = if failed { say("linked_media.not_played", &[("name", name.as_str().into())]) } else { name.clone() };
    // The same sound can appear in several rows. Keyboard focus belongs to
    // the card that was touched, not the shared playback or the composer.
    let state = window.use_keyed_state(SharedString::from(format!("{key}/focus")), cx, |_, cx| {
        (cx.focus_handle(), None::<gpui::WeakFocusHandle>)
    });
    let focus = state.read(cx).0.clone();
    let pressed = state.clone();
    let player = playing.clone();
    let el = column()
        .id(SharedString::from(key))
        .track_focus(&focus)
        // The scrubber consumes mouse down in bubble phase.
        .capture_any_mouse_down(move |ev, window, cx| {
            if ev.button == gpui::MouseButton::Left && !focus.is_focused(window) {
                let previous = window.focused(cx).map(|h| h.downgrade());
                pressed.update(cx, |s, _| s.1 = previous);
                window.focus(&focus, cx);
            }
        })
        .on_key_down(move |ev, window, cx| {
            if ev.keystroke.modifiers != gpui::Modifiers::default() { return; }
            match ev.keystroke.key.as_str() {
                "space" if !ev.is_held => player.update(cx, |p, cx| p.toggle(cx)),
                "escape" if !ev.is_held => {
                    player.update(cx, |p, cx| p.pause(cx));
                    if let Some(before) = state.read(cx).1.as_ref().and_then(|h| h.upgrade()) {
                        window.focus(&before, cx);
                    } else {
                        window.blur(cx);
                    }
                }
                "space" | "escape" => {}
                _ => return,
            }
            cx.stop_propagation();
        })
        .w_full()
        .max_w(px(token("audio")))
        .min_h(px(token("audio-height")))
        .rounded(px(token("radius") * 1.5))
        .bg(theme.foreground.opacity(0.06))
        .px(px(8.))
        .py(px(4.))
        .child(div().w_full().px(px(4.)).text_size(px(12.)).when(!failed, |el| el.truncate()).child(said))
        .child(play::bar(&playing, &name, &peaks, theme.foreground, theme.primary, cx));
    lightbox::with_menu(el, file.shown(), None, None, shell.clone()).into_any_element()
}

/// A folded run's thumbnail's side.
pub(super) fn run_side() -> gpui::Pixels {
    px(token("run-side"))
}

/// What a folded run's calls read, small at the end of its line: the first few, then +N for the rest; each opens the
/// large view on it among all the run's, +N on the first it stands for.
pub(super) fn run_thumbs(run: &client_core::history::ToolRun, key: &str, shell: &WeakEntity<Shell>, cx: &mut App) -> Option<AnyElement> {
    let read = core::read_by(run);
    if read.is_empty() {
        return None;
    }
    let named: Vec<&str> = read.iter().filter_map(|r| if let core::Read::File(_, path) = r { Some(*path) } else { None }).collect();
    let files = if named.is_empty() {
        None
    } else {
        planned(
            frontend_gpui::ui::hash(&named),
            |base| {
                let (folder, home) = match base {
                    Base::Here(folder) => (Some(folder.clone()), Some(client_core::links::home())),
                    Base::Remote { folder, home, .. } => (folder.clone(), home.clone()),
                };
                // (each by itself, for it to be found again by its place)
                named
                    .iter()
                    .enumerate()
                    .filter_map(|(i, p)| {
                        let path = client_core::links::absolute_on(p, folder.as_deref(), home.as_deref())?;
                        Some((i..i + 1, vec![core::Link { path, embedded: None }]))
                    })
                    .collect()
            },
            shell,
            cx,
        )
    };
    let mut nth = 0;
    let items: Vec<Shown> = read
        .iter()
        .filter_map(|r| match r {
            core::Read::Image(tool, image) => Some(lightbox::shown_of(tool, image)),
            core::Read::File(..) => {
                nth += 1;
                files.as_ref()?.iter().find(|(range, _)| range.start == nth - 1)?.1.first().map(File::shown)
            }
        })
        .collect();
    if items.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    let most = token("run-most") as usize;
    let (side, radius) = (run_side(), px(token("run-radius")));
    let square = |id: String| {
        div()
            .id(SharedString::from(id))
            .relative()
            .flex_none()
            .size(side)
            .rounded(radius)
            .overflow_hidden()
            .bg(theme.foreground.opacity(0.08))
            .border_1()
            .border_color(theme.foreground.opacity(0.12))
            .flex()
            .items_center()
            .justify_center()
    };
    let mut line = row().flex_none().gap(px(token("run-gap")));
    for (i, item) in items.iter().take(most).enumerate() {
        let key = format!("run:{key}:{i}");
        let el = square(key.clone())
            .child(match &item.media {
                Some(file) => {
                    let (file, shell) = (file.clone(), shell.clone());
                    visible(frontend_gpui::ui::hash(file.key()), move |visit, window, cx| {
                        if file.kind == Kind::Video
                            && let Some(p) = preview(&file, visit, &shell, cx)
                            && p.picture.is_some()
                        {
                            return div().relative().size_full().flex().items_center().justify_center()
                                .child(slot(&file, Some(&p), side * 1.5, window, cx))
                                .child(play_badge(18.)).into_any_element();
                        }
                        div().size_full().flex().items_center().justify_center()
                            .child(icon(media::icon(file.kind)).text_color(cx.theme().foreground.opacity(0.7)))
                            .into_any_element()
                    })
                    .size_full()
                    .into_any_element()
                }
                None => frontend_gpui::picture::rounded_thumbnail(&item.data, side * 1.5, gpui::ObjectFit::Cover, radius)
                    .size_full()
                    .into_any_element(),
            });
        line = line.child(lightbox::interactive_among(
            el,
            key,
            item.clone(),
            Some(items.clone()),
            shell.clone(),
        ));
    }
    if items.len() > most {
        let n = (items.len() - most).to_string();
        let tip = say("linked_media.more_tip", &[("n", n.as_str().into())]);
        let (me, all, shell) = (items[most].clone(), items.clone(), shell.clone());
        line = line.child(
            gpui::StatefulInteractiveElement::on_click(
                gpui::StatefulInteractiveElement::tooltip(square(format!("run:{key}:more")), move |window, cx| {
                    gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.14)))
                .text_size(px(12.))
                .child(say("linked_media.more", &[("n", n.as_str().into())])),
                move |_, window, cx| {
                    cx.stop_propagation();
                    let _ = shell.update(cx, |this, cx| this.open_picture_among(&me, Some(all.clone()), None, window, cx));
                },
            ),
        );
    }
    Some(line.into_any_element())
}

/// The linked scenes, of the garden in the chat's folder (photos/, plans/): `linked`, replies that link pictures, a
/// video, a sound, a PDF and a folder; `linked-run`, folded runs that read them.
pub(super) fn scene_blocks(scene: &[String]) -> Option<Vec<Arc<client_core::history::ChatBlock>>> {
    use client_core::history::{ChatBlock, ToolCall, ToolImage, ToolRun};
    let user = |t: &str| Arc::new(ChatBlock::User(t.into()));
    let reply = |t: &str| Arc::new(ChatBlock::Reply(t.into()));
    let call = |id: &str, name: &str, path: &str| {
        let folder = std::env::current_dir().unwrap_or_default();
        let data = (Kind::of(path) == Some(Kind::Image)).then(|| std::fs::read(folder.join(path)).ok()).flatten();
        let media_type = if path.ends_with(".png") { "image/png" } else { "image/jpeg" };
        Arc::new(ChatBlock::Tool(ToolCall {
            id: id.into(),
            name: name.into(),
            input: serde_json::json!({ if name == "Bash" { "command" } else { "file_path" }: path }),
            description: String::new(),
            body: String::new(),
            output: None,
            failed: false,
            ended: true,
            interrupted: false,
            background: None,
            images: data.into_iter().map(|d| ToolImage { media_type: media_type.into(), data: Arc::new(d.into()) }).collect(),
        }))
    };
    if scene.iter().any(|s| s == "linked-run") {
        let run = |calls| Arc::new(ChatBlock::Tools(ToolRun(calls)));
        return Some(vec![
            user("Look through the photos and pick three to print."),
            run(vec![
                call("c0", "Bash", "ls photos"),
                call("c1", "Read", "photos/dawn.jpg"),
                call("c2", "Read", "photos/west-path.jpg"),
                call("c3", "Read", "photos/dusk.jpg"),
                call("c4", "Read", "photos/seedlings.mp4"),
                call("c5", "Read", "plans/bed-plan.png"),
            ]),
            reply("Dawn, the west path and dusk. The plan needs its labels larger before it's printed."),
            run(vec![call("d0", "Read", "photos/seedlings.mp4"), call("d1", "Bash", "lp plans/bed-plan.png")]),
            reply("Sent the plan to the printer."),
            // (one read by itself: its picture in its card)
            call("e0", "Read", "plans/bed-plan.png"),
        ]);
    }
    if scene.iter().any(|s| s.starts_with("select-edge")) {
        return Some((1..=60).flat_map(|n| [user(&format!("What's in bed {n}?")), reply(&format!("Bed {n} has carrots at the front and marigolds along the path."))]).collect());
    }
    // (`pictures`: a picture a tool read, sent smaller than its file (stations-sent.png, for charts/stations.png), and
    // a reply that shows two in its text, one here and one on the web)
    if scene.iter().any(|s| s == "pictures") {
        let folder = std::env::current_dir().unwrap_or_default();
        let sent = std::fs::read(folder.join("charts/stations-sent.png")).unwrap_or_default();
        let ChatBlock::Tool(mut read) = Arc::unwrap_or_clone(call("p0", "Read", &folder.join("charts/stations.png").to_string_lossy())) else { return None };
        read.description = client_core::history::summarize_tool(&read.name, &read.input);
        read.images = vec![ToolImage { media_type: "image/png".into(), data: Arc::new(sent.into()) }];
        return Some(vec![
            user("Which stations still need a gauge?"),
            Arc::new(ChatBlock::Tool(read)),
            reply("Three of them, in red here:\n\n![Stations by the river](charts/river.png)\n\nLast spring there were five, as the project's page has it:\n\n![Last spring](https://trail.invalid/spring.png)\n\nI'd start with the one by the weir."),
        ]);
    }
    if scene.iter().any(|s| s == "linked-web") {
        return Some(vec![
            user("Where did we get to with the beds?"),
            reply("As they're drawn now:\n\n![The beds](https://garden.invalid/bed-plan.png)"),
            reply("[Everything we settled on, bed by bed, with what goes in when](plans/notes.md)"),
        ]);
    }
    scene.iter().any(|s| s == "linked").then(|| {
        vec![
            user("How's the north bed coming along?"),
            reply("I drew the beds in `plans/bed-plan.png`, six of them, with the marigolds at the end nearest the path. Tomatoes go beside the basil, and the carrots get the deeper soil."),
            reply("The time-lapse of the seedlings is at [seedlings](photos/seedlings.mp4): eight days in eight seconds."),
            reply("Everything's in the `photos/` folder. The three I'd print:\n\n- `photos/dawn.jpg`, from the gate\n- `photos/west-path.jpg`\n- `photos/dusk.jpg`, the best of them\n\nThe birds at six are in `photos/birdsong.m4a`, and what to sow when is in `plans/planting-guide.pdf`."),
        ]
    })
}

#[cfg(feature = "snapshot")]
impl Shell {
    /// `linked-open:NAME`: the file so named opened large once its preview's come; `linked-files:PATH`: Files at it;
    /// `linked-menu:PATH`: its link's menu; `linked-picture-menu:URL`: a web picture's.
    pub(super) fn scene_linked(&mut self, window: &mut gpui::Window, cx: &mut Context<Self>) {
        thread_local!(static ASKS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) });
        let args: Vec<String> = std::env::args().collect();
        let asks = ASKS.with_borrow_mut(|a| {
            std::mem::take(a.get_or_insert_with(|| args.windows(2).filter(|w| w[0] == "--scene" && w[1].starts_with("linked-")).map(|w| w[1].clone()).collect()))
        });
        let mut left = Vec::new();
        for ask in asks {
            let done = if let Some(name) = ask.strip_prefix("linked-open:") {
                let found = self.pictures().into_iter().find(|s| s.name == name && s.media.as_ref().is_some_and(|f| known(f).is_some()));
                found.map(|s| self.open_picture(&s, None, window, cx)).is_some()
            } else if let Some(path) = ask.strip_prefix("linked-files:") {
                self.current().is_some() && {
                    let folder = path.ends_with('/');
                    self.open_in_files(&PathBuf::from(self.current().and_then(|c| c.cwd.clone().flatten()).unwrap_or_default()).join(path), folder, cx);
                    true
                }
            } else if let Some(url) = ask.strip_prefix("linked-picture-menu:") {
                let (shell, url) = (cx.weak_entity(), url.to_owned());
                window.defer(cx, move |window, cx| {
                    md_links::picture_menu(&shell, &url, gpui::point(px(480.), px(880.)), window, cx);
                });
                true
            } else if let Some(path) = ask.strip_prefix("linked-menu:") {
                let menu = md_links::Menu::of(path);
                // (a file's once the chat's folder is known)
                let ready = matches!(menu, md_links::Menu::File(_)) || path.contains("://");
                if ready {
                    self.link_menu(menu, gpui::point(px(620.), px(420.)), window, cx);
                }
                ready
            } else {
                true
            };
            if !done {
                left.push(ask);
                window.request_animation_frame();
            }
        }
        ASKS.with_borrow_mut(|a| *a = Some(left));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_least_lately_asked_for_go() {
        let mut map: HashMap<u64, u64> = (0..9).map(|n| (n, n)).collect();
        trim(&mut map, 8, |n| *n);
        assert_eq!({ let mut left: Vec<u64> = map.into_keys().collect(); left.sort_unstable(); left }, [3, 4, 5, 6, 7, 8]);
    }

    #[test]
    fn one_look_at_a_time_at_each_video() {
        let first = turn("a".into());
        let looking = first.try_lock().unwrap();
        assert!(turn("a".into()).try_lock().is_err() && turn("b".into()).try_lock().is_ok());
        drop(looking);
        assert!(turn("a".into()).try_lock().is_ok());
    }

    #[test]
    fn a_file_here_is_known_by_its_writing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        assert_eq!(File::here(&path), None);
        std::fs::write(&path, "one").unwrap();
        let one = File::here(&path).unwrap();
        assert_eq!((one.kind, one.size, one.local().as_deref()), (Kind::Image, 3, Some(path.as_path())));
        std::fs::write(&path, "three").unwrap();
        assert_ne!(File::here(&path).unwrap().key(), one.key());
        std::fs::create_dir(dir.path().join("b.png")).unwrap();
        assert_eq!(File::here(&dir.path().join("b.png")), None);
    }
}

#[test]
fn pending_sounds_and_tiny_tiles_are_never_requeued_under_pressure() {
    for suffix in ["wav", "png"] {
        let mut held = Held::default();
        let visit = Visit::default();
        for pass in 0..3 {
            for i in 0..300 {
                let key = format!("{i}.{suffix}");
                assert_eq!(held.request_preview(key, &visit).1, pass == 0);
            }
            assert_eq!(held.pending.len(), 300);
        }
        for i in 0..300 {
            held.complete(format!("{i}.{suffix}"), &visit, Preview::default());
        }
        for i in 0..300 {
            let (ready, requested) = held.request_preview(format!("{i}.{suffix}"), &visit);
            assert!(ready.is_some() && !requested);
        }
    }
}

#[test]
fn superseded_preview_cannot_fill_the_replacement_slot() {
    let mut held = Held::default();
    let key = String::from("poster.png");
    let old = Visit::default();
    let next = Visit::default();
    held.request_preview(key.clone(), &next);
    held.complete(key.clone(), &old, Preview::default());
    assert!(held.pending[&key].same(&next));
    assert!(held.previews[&key].0.is_none());
    held.complete(key.clone(), &next, Preview::default());
    assert!(held.previews[&key].0.is_some());
}
