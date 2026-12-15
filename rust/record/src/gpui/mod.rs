//! Record in GPUI: the same window as the gtk-rs one (recordwindow.Window) on client-core's notebooks: the window's
//! bar (the left bar's toggle, the host, the notebook open in its middle, ☰), the pages and the notebooks on the
//! left, what's open in tabs in the middle (a page of notes, a chat read), toasts as notifications. A page is drawn as
//! Markdown while it's read and is its plain text while it's typed in (gpui-component's editor colours text but can't
//! size or hide it: the gtk-rs page draws the markup on the caret's line only).

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use baude_theme::Theme;
use client_core::{
    copy::say,
    record::{
        BACKUP_EVERY_S, HOME, SAVE_MS, backup_zip, book, bots,
        export::{export_zip, size_text, zip_sizes},
        pages::{LINK_RE, page_target, resolve_page, short_page},
        short_dir,
        store::{Notebook, OpenChat, Store},
        time_ago,
        transcripts::{
            Reader as Records, Recent, Said, chat_text, recent_sessions, rename_chat, session_facts,
        },
    },
    wire::constants,
};
use frontend_gpui::{
    alert::{Alert, Kind as AlertKind},
    assets::Assets,
    page_lines::{self, PageHost, PageLines},
    theme as gpui_theme,
};
use gpui::{
    App, AppContext, Bounds, ClickEvent, Context, Entity, Hsla, Render, SharedString,
    Subscription, Window, WindowBounds, WindowDecorations, WindowOptions, div, point, prelude::*,
    px, size,
};
use gpui_kit::{
    ActiveTheme, Root, Selectable, Sizable, ThemeMode, TitleBar, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenuItem},
    notification::Notification,
    switch::Switch,
    text::TextView,
};

use crate::Launch;

pub fn run(launch: Launch) -> ExitCode {
    frontend_gpui::log_to_stderr();
    let package = match load_theme(launch.theme.as_deref()) {
        Ok(package) => package,
        Err(error) => {
            eprintln!("record: the theme: {error}");
            return ExitCode::FAILURE;
        }
    };
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            // (its own logo on the Dock: only once GPUI's made its application, whose class it needs to be)
            client_core::app_list::show_logo("record");
            gpui_kit::init(cx);
            let fonts: Vec<Cow<'static, [u8]>> = client_core::fonts::BUNDLED
                .iter()
                .map(|(_, bytes)| Cow::Borrowed(*bytes))
                .collect();
            if let Err(error) = cx.text_system().add_fonts(fonts) {
                eprintln!("record: the bundled fonts: {error}");
            }
            // (light or dark as the system has it, as Baude's window is (gpui_kit::init read it); --dark for a shot)
            let mode = if launch.dark { ThemeMode::Dark } else { cx.theme().mode };
            let package = std::rc::Rc::new(package);
            if let Err(error) = gpui_theme::apply(&package, mode, None, cx) {
                eprintln!("record: the theme {}: {error}", package.name);
            }
            let dress = frontend_gpui::scene::dress(&package, launch.theme.as_deref(), cx);
            let (w, h) = launch
                .size
                .map(|(w, h)| (w as f32, h as f32))
                .unwrap_or((1320., 860.));
            let bounds = match launch.size {
                Some(_) => Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(w), px(h)),
                },
                None => Bounds::centered(None, size(px(w), px(h)), cx),
            };
            let launch = launch.clone();
            let snapshot = launch.snapshot.clone();
            // (opened once the app's running, as Multiplex's: an X11 window opened before that is never drawn)
            cx.spawn(async move |cx| {
                let opened = cx.open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(bounds)),
                        titlebar: Some(TitleBar::title_bar_options()),
                        window_decorations: Some(WindowDecorations::Client),
                        app_id: Some(crate::APP_ID.into()),
                        ..Default::default()
                    },
                    move |window, cx| {
                        window.set_window_title("Record");
                        let follow = (!launch.dark).then(|| package.clone());
                        let view = cx.new(|cx| {
                            let me = Record::new(launch.clone(), dress.clone(), window, cx);
                            // (the system's light or dark changed while it's open: the theme's other half drawn)
                            if let Some(package) = follow {
                                cx.observe_window_appearance(window, move |_, window, cx| {
                                    let mode = match window.appearance() {
                                        gpui::WindowAppearance::Dark | gpui::WindowAppearance::VibrantDark => {
                                            ThemeMode::Dark
                                        }
                                        _ => ThemeMode::Light,
                                    };
                                    if cx.theme().mode != mode {
                                        let _ = gpui_theme::apply(&package, mode, Some(window), cx);
                                        cx.notify();
                                    }
                                })
                                .detach();
                            }
                            me
                        });
                        cx.new(|cx| Root::new(view, window, cx))
                    },
                );
                match opened.await {
                    Ok(window) => {
                        if let Some(path) = snapshot {
                            frontend_gpui::snapshot::once_settled(window.into(), path, "record", cx);
                        }
                    }
                    Err(error) => {
                        eprintln!("record: the window: {error}");
                        let _ = cx.update(|cx| cx.quit());
                    }
                }
            })
            .detach();
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();
        });
    ExitCode::SUCCESS
}

fn load_theme(path: Option<&Path>) -> Result<Theme, baude_theme::Error> {
    match path {
        Some(path) if path.is_dir() => Theme::load_directory(path, constants::VERSION as i64),
        Some(path) => Theme::load(path, constants::VERSION as i64),
        None => Theme::from_files("Default", None, None),
    }
}

/// The left bar's width (the pages and the notebooks).
const SIDE_WIDTH: f32 = 200.;

/// A page of notes in a tab: its title, and its lines, each drawn as it reads and written in a line at a time
/// (frontend_gpui::page_lines, as the side panel's Memory page writes in a Bot's docs).
struct Note {
    page: String,
    title: Entity<InputState>,
    lines: PageLines,
}

/// The notes' text size.
const BODY: f32 = 15.;

/// Each Bot's notebook's pages as its host has them, by the notebook's id.
type BotsWas = std::sync::Arc<
    std::sync::Mutex<std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>>,
>;

/// A runtime for asking this machine's host process (its Bots' docs, the terminals): one thread, started once.
fn bots_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: std::sync::OnceLock<tokio::runtime::Runtime> = std::sync::OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for the host's connections")
    })
}

/// A chat read in a tab: its records read on as they're written.
struct Chat {
    chat: OpenChat,
    records: Records,
}

enum Tab {
    Note(Note),
    Chat(Chat),
}

pub struct Record {
    store: Store,
    current: Option<String>,
    tabs: Vec<Tab>,
    selected: usize,
    side: bool,
    dress: frontend_gpui::scene::Dress,
    backdrop: Option<frontend_gpui::scene::Backdrop>,
    frame: Option<std::sync::Arc<gpui::RenderImage>>,
    saving: bool,
    zipping: bool,
    titled: String,
    _subscriptions: Vec<Subscription>,
    /// ☰ → Terminal (frontend_gpui::term_view, Baude's): terminals run by this machine's host process.
    terminal: Option<Entity<frontend_gpui::term_view::TermView>>,
    /// The lines answered for while no note's in front (PageHost wants some).
    blank: PageLines,
    /// A page a link's asked for, opened at the next draw (opening one wants the window).
    want_open: Option<String>,
    /// This machine's Bots' docs, each a notebook (client_core::record::bots), as its host process last gave them.
    bots: Vec<Notebook>,
    /// Each Bot's notebook's pages as its host last had them (read, or written there): what a write says they were.
    /// Shared with the writes, which move it on only once the host's taken them.
    bots_was: BotsWas,
    /// The Bots as Baude's left bar has them: each under the Bot that started it.
    bot_rows: Vec<bots::BotRow>,
    /// The Bots' notebooks a write's on its way for.
    bots_sending: std::sync::Arc<std::sync::Mutex<std::collections::BTreeSet<String>>>,
    /// Their pictures, by (session, stamp).
    bot_faces: std::collections::HashMap<(String, String), std::sync::Arc<gpui::RenderImage>>,
    /// Why the Bots' docs couldn't be read, if they couldn't.
    bots_error: Option<String>,
    /// What the scenes ask (edit:LINE: the note in front written in at that line).
    scene: Vec<String>,
    /// The window's own focus, held while nothing in it has one (a page or a tab clicked): its keys (⌘W, ⌘N…) come
    /// to it only along the focused element's path.
    focus: gpui::FocusHandle,
}

impl Record {
    fn new(
        launch: Launch,
        dress: frontend_gpui::scene::Dress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = Store::open();
        let mut me = Self {
            store,
            current: None,
            tabs: Vec::new(),
            selected: 0,
            side: true,
            dress,
            backdrop: None,
            frame: None,
            saving: false,
            zipping: false,
            titled: String::new(),
            _subscriptions: Vec::new(),
            terminal: None,
            blank: PageLines::new(BODY),
            want_open: None,
            bots: Vec::new(),
            bots_was: Default::default(),
            bot_rows: Vec::new(),
            bots_sending: Default::default(),
            bot_faces: Default::default(),
            bots_error: None,
            scene: launch.scene.clone(),
            focus: cx.focus_handle(),
        };
        // (terminal[:TEXT]: ☰ → Terminal opened, TEXT typed with Enter)
        if let Some(text) = launch.scene.iter().find_map(|s| if s == "terminal" { Some("") } else { s.strip_prefix("terminal:") }) {
            me.open_terminal(window, cx);
            if let Some(term) = me.terminal.as_ref().and_then(|v| v.read(cx).pane.read(cx).current())
                && !text.is_empty()
            {
                let _ = term.update(cx, |t, _| t.type_bytes(format!("{text}\r").as_bytes()));
            }
        }
        if let Some(path) = me.dress.scene.clone() {
            let (backdrop, mut frames) = frontend_gpui::scene::Backdrop::start(path);
            me.backdrop = Some(backdrop);
            cx.spawn(async move |this, cx| {
                use futures_util::StreamExt;
                while let Some(frame) = frames.next().await {
                    if this
                        .update(cx, |this, cx| {
                            this.frame = Some(frame);
                            cx.notify();
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .detach();
        }
        let chats = me.store.chats.clone();
        let wanted = launch.notebook.as_ref().and_then(|name| {
            me.store
                .notebooks
                .iter()
                .find(|n| n.full_name().to_lowercase() == name.to_lowercase())
                .map(|n| n.id.clone())
        });
        let open = me
            .store
            .open
            .clone()
            .filter(|id| me.store.find(id).is_some());
        let first = me.store.notebooks.first().map(|n| n.id.clone());
        if let Some(id) = wanted.or(open).or(first) {
            me.show(Some(&id), window, cx);
        }
        for chat in chats {
            if Path::new(&chat.path).exists() {
                me.open_chat(&chat.path, false, cx);
            }
        }
        if let Some(chat) = launch.chat.clone() {
            me.open_chat(&chat, true, cx);
        }
        // (the Record running here: later starts' requests, other hosts' changes: record.sock, client-core listen)
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        match client_core::record::listen::listen(tx) {
            Ok(listener) => {
                cx.spawn_in(window, async move |this, cx| {
                    let _listener = listener; // (the socket kept as long as requests are taken)
                    while let Some(req) = rx.recv().await {
                        if this
                            .update_in(cx, |this, window, cx| this.asked(req, window, cx))
                            .is_err()
                        {
                            break;
                        }
                    }
                })
                .detach();
            }
            Err(e) => eprintln!("record: record.sock: {e}"),
        }
        // (RECORD_ACT: one of the window's actions (the gtk-rs window's names) done a moment after it's up, for the
        // screenshot drivers)
        if let Ok(act) = std::env::var("RECORD_ACT") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |this, window, cx| match act.as_str() {
                    "settings" => this.settings(window, cx),
                    "openchat" => this.choose_chat(window, cx),
                    "export" => this.ask_export(false, window, cx),
                    "exportall" => this.ask_export(true, window, cx),
                    "rename" => this.ask_rename(
                        &say("common.rename", &[]),
                        &say("common.rename", &[]),
                        window,
                        cx,
                    ),
                    "delete" => this.ask_delete(window, cx),
                    "new" => this.new_notebook(window, cx),
                    _ => eprintln!("record: no action {act}"),
                });
            })
            .detach();
        }
        // (the notebooks rolled into the one zip every 10 minutes, if they've changed)
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(BACKUP_EVERY_S))
                    .await;
                if this.update(cx, |this, cx| this.roll_backup(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        // (this machine's Bots' docs, from its host process: now, and again every so often, as Bots write them)
        me.read_bots(cx);
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(20)).await;
                if this.update(cx, |this, cx| this.read_bots(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        me
    }

    fn notebook(&self) -> Option<&Notebook> {
        let id = self.current.as_deref()?;
        self.store.find(id).or_else(|| self.bots.iter().find(|n| n.id == id))
    }

    fn notebook_mut(&mut self) -> Option<&mut Notebook> {
        let id = self.current.clone()?;
        if bots::is_bot_book(&id) {
            return self.bots.iter_mut().find(|n| n.id == id);
        }
        self.store.find_mut(&id)
    }

    /// Whether the notebook shown is a Bot's docs (written through its host, not records.json).
    fn on_bot(&self) -> bool {
        self.current.as_deref().is_some_and(bots::is_bot_book)
    }

    /// This machine's Bots' docs read again from its host process (the left bar's Bots tab), with the Bots' tree
    /// and the pictures not had yet.
    fn read_bots(&mut self, cx: &mut Context<Self>) {
        let had: std::collections::BTreeSet<(String, String)> = self.bot_faces.keys().cloned().collect();
        let task = cx.background_executor().spawn(async move {
            let (tx, rx) = tokio::sync::oneshot::channel();
            bots_runtime().spawn(async move {
                let _ = tx.send(bots::list(had).await);
            });
            rx.await.unwrap_or_else(|_| Err("stopped".into()))
        });
        cx.spawn(async move |this, cx| {
            let listed = task.await;
            let _ = this.update(cx, |this, cx| {
                match listed {
                    Ok(listing) => this.took_bots(listing),
                    Err(why) => this.bots_error = Some(why),
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The host's Bots' docs taken in. A Bot's notebook with pages written here the host hasn't taken yet keeps
    /// them (a write that failed is sent again with the next save); one the host no longer lists is kept while it's
    /// the one shown, so what's typed in it isn't dropped.
    fn took_bots(&mut self, listing: bots::Listing) {
        self.bots_error = None;
        for (session, stamp, png) in listing.pictures {
            if let Some(face) = frontend_gpui::faces::decode(&png) {
                self.bot_faces.insert((session, stamp), face);
            }
        }
        self.bot_rows = listing.rows;
        let mut was = self.bots_was.lock().unwrap();
        let mut books = Vec::new();
        for b in listing.books {
            let local = self.bots.iter().find(|o| o.id == b.id);
            let dirty = local.is_some_and(|o| was.get(&o.id).is_none_or(|w| *w != o.pages));
            match local {
                Some(local) if dirty => books.push(Notebook { pages: local.pages.clone(), ..b }),
                _ => {
                    was.insert(b.id.clone(), b.pages.clone());
                    books.push(b);
                }
            }
        }
        // (a Bot with no docs yet (a sub-Bot that's written none): an empty notebook, its first page making them)
        for r in &self.bot_rows {
            if !books.iter().any(|b| b.id == r.book) {
                let local = self.bots.iter().find(|o| o.id == r.book && !o.pages.is_empty());
                books.push(Notebook {
                    id: r.book.clone(),
                    name: format!("{} (Bot)", r.name),
                    pages: local.map(|l| l.pages.clone()).unwrap_or_default(),
                    fresh: false,
                    host: None,
                    page: None,
                    open: Vec::new(),
                    created: None,
                    messages: Vec::new(),
                    rest: Default::default(),
                });
            }
        }
        if let Some(shown) = self.current.as_deref().filter(|id| bots::is_bot_book(id))
            && !books.iter().any(|b| b.id == shown)
            && let Some(kept) = self.bots.iter().find(|b| b.id == shown)
        {
            books.push(kept.clone());
        }
        drop(was);
        self.bots = books;
        self.reread_notes();
    }

    /// Each Bot's notebook's pages written since its host last had them, sent to it: those changed, added, and those
    /// deleted or renamed away (null). The host's copy moves on only once it's taken them, so a write that fails is
    /// sent again with the next save.
    fn save_bot(&mut self) {
        let was_all = self.bots_was.clone();
        for n in &self.bots {
            // (one write a Bot at a time: the next save sends what's changed since it was taken)
            if !self.bots_sending.lock().unwrap().insert(n.id.clone()) {
                continue;
            }
            let was = was_all.lock().unwrap().get(&n.id).cloned().unwrap_or_default();
            let mut changed: std::collections::BTreeMap<String, Option<String>> = n
                .pages
                .iter()
                .filter(|(k, v)| was.get(*k).map_or(!v.trim().is_empty(), |w| w != *v))
                .map(|(k, v)| (k.clone(), Some(v.clone())))
                .collect();
            changed.extend(was.keys().filter(|k| !n.pages.contains_key(*k)).map(|k| (k.clone(), None)));
            if changed.is_empty() {
                self.bots_sending.lock().unwrap().remove(&n.id);
                continue;
            }
            let before: std::collections::BTreeMap<String, String> =
                changed.keys().filter_map(|k| was.get(k).map(|w| (k.clone(), w.clone()))).collect();
            let (id, now, was_all, sending) = (n.id.clone(), n.pages.clone(), was_all.clone(), self.bots_sending.clone());
            bots_runtime().spawn(async move {
                let wrote = bots::write(id.clone(), changed, before).await;
                sending.lock().unwrap().remove(&id);
                match wrote {
                    Ok(()) => {
                        was_all.lock().unwrap().insert(id, now);
                    }
                    Err(e) => eprintln!("record: a Bot's docs couldn't be written (sent again with the next save): {e}"),
                }
            });
        }
    }

    fn toast(&self, said: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        window.push_notification(Notification::new().message(said), cx);
    }

    // ---- saving

    fn save_soon(&mut self, cx: &mut Context<Self>) {
        if self.saving {
            return;
        }
        self.saving = true;
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(SAVE_MS))
                .await;
            let _ = this.update(cx, |this, _| this.save_now());
        })
        .detach();
    }

    /// A request on record.sock: what a later start was for, or another host's changes taken in.
    fn asked(
        &mut self,
        req: client_core::record::listen::Request,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use client_core::record::listen::Request;
        match req {
            Request::Open(open) => {
                if let Some(chat) = open.chat.filter(|c| Path::new(c).exists()) {
                    self.open_chat(&chat, true, cx);
                }
                let id = open.notebook.and_then(|name| {
                    self.store
                        .notebooks
                        .iter()
                        .find(|n| {
                            n.id == name || n.full_name().to_lowercase() == name.to_lowercase()
                        })
                        .map(|n| n.id.clone())
                });
                if let Some(id) = id {
                    self.show(Some(&id), window, cx);
                }
                window.activate_window();
            }
            Request::Notes { changes, taken } => {
                // (what's typed here first, so a page changed both ways keeps both)
                self.take_typed(cx);
                self.save_now();
                let ok = self.store.take_changes(&changes);
                self.reread_notes();
                let open = self
                    .store
                    .open
                    .clone()
                    .filter(|id| self.store.find(id).is_some());
                self.show(open.as_deref(), window, cx);
                cx.notify();
                let _ = taken.send(ok);
            }
        }
    }

    fn save_now(&mut self) {
        self.saving = false;
        self.save_bot();
        if let Err(e) = self.store.save() {
            eprintln!("record: couldn't save the notes: {e}");
        }
    }

    fn roll_backup(&mut self, cx: &mut Context<Self>) {
        let written = self
            .store
            .notebooks
            .iter()
            .any(|n| n.pages.values().any(|t| !t.trim().is_empty()));
        if !written || !(self.store.unzipped || self.store.backup_all) || self.zipping {
            return;
        }
        self.zipping = true;
        self.store.unzipped = false;
        let (notebooks, all) = (self.store.notebooks.clone(), self.store.backup_all);
        let task = cx.background_executor().spawn(async move {
            export_zip(&backup_zip(), &notebooks, all).map_err(|e| e.to_string())
        });
        cx.spawn(async move |this, cx| {
            let r = task.await;
            let _ = this.update(cx, |this, _| {
                this.zipping = false;
                if let Err(e) = r {
                    this.store.unzipped = true;
                    eprintln!("Record: the backup: {e}");
                }
            });
        })
        .detach();
    }

    // ---- notebooks

    fn show(&mut self, id: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        self.take_typed(cx);
        self.save_now();
        let was = self.current.clone();
        let changed = was.as_deref() != id;
        if changed
            && let Some(was) = &was
            && self.store.find(was).is_some_and(|n| n.is_blank())
        {
            self.store.delete(was);
        }
        self.current = id.map(String::from);
        // (a Bot's docs aren't records.json's: the notebook kept as open is the last of its own shown)
        if !id.is_some_and(bots::is_bot_book) {
            self.store.open = id.map(String::from);
        }
        if changed {
            self.tabs.retain(|t| matches!(t, Tab::Chat(_)));
            self.selected = 0;
            if let Some(n) = self.notebook() {
                let shown = n
                    .page
                    .as_deref()
                    .filter(|p| n.pages.contains_key(*p))
                    .unwrap_or(HOME)
                    .to_string();
                let open: Vec<String> = n
                    .open
                    .iter()
                    .filter(|p| n.pages.contains_key(*p) && p.as_str() != shown)
                    .cloned()
                    .collect();
                for name in open {
                    self.open_note(&name, false, window, cx);
                }
                self.open_note(&shown, true, window, cx);
            }
        }
        cx.notify();
    }

    fn free_name(&self) -> String {
        let used: std::collections::BTreeSet<String> = self
            .store
            .notebooks
            .iter()
            .map(|n| n.full_name().to_lowercase())
            .collect();
        let (mut name, mut n) = ("Untitled".to_string(), 2);
        while used.contains(&name.to_lowercase()) {
            name = format!("Untitled {n}");
            n += 1;
        }
        name
    }

    fn new_notebook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let id = match self.store.notebooks.iter().find(|n| n.is_blank()) {
            Some(n) => n.id.clone(),
            None => {
                let name = self.free_name();
                let id = self.store.add(&name);
                self.save_now();
                id
            }
        };
        self.show(Some(&id), window, cx);
        self.ask_rename(
            &format!("New {}", book(false)),
            &say("common.create", &[]),
            window,
            cx,
        );
    }

    /// A name asked for in a dialog: heading, the text it starts with, its button; done(what's typed).
    fn ask_text(
        heading: String,
        body: String,
        text: String,
        doing: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let entry = cx.new(|cx| InputState::new(window, cx).default_value(text));
        entry.update(cx, |e, cx| e.focus(window, cx));
        let me = cx.entity().downgrade();
        let done = std::rc::Rc::new(done);
        window.open_dialog(cx, move |dialog, window, cx| {
            let (entry2, me, done) = (entry.clone(), me.clone(), done.clone());
            Alert {
                heading: heading.clone().into(),
                body: Some(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .when(!body.is_empty(), |el| {
                            el.child(div().text_center().child(body.clone()))
                        })
                        .child(Input::new(&entry))
                        .into_any_element(),
                ),
                tall: if body.is_empty() { 36. } else { 64. },
                cancel: say("common.cancel", &[]).into(),
                ok: doing.clone().into(),
                kind: AlertKind::Suggested,
            }
            .dialog(
                dialog,
                window,
                cx,
                std::rc::Rc::new(move |window, cx| {
                    let typed = entry2.read(cx).value().to_string();
                    let done = done.clone();
                    let _ = me.update(cx, |this, cx| done(this, typed, window, cx));
                    true
                }),
            )
        });
    }

    /// Something that can't be undone, asked first.
    fn ask_sure(
        heading: String,
        body: String,
        doing: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let me = cx.entity().downgrade();
        let done = std::rc::Rc::new(done);
        window.open_dialog(cx, move |dialog, window, cx| {
            let (me, done) = (me.clone(), done.clone());
            Alert {
                heading: heading.clone().into(),
                body: (!body.is_empty())
                    .then(|| div().text_center().child(body.clone()).into_any_element()),
                tall: if body.is_empty() { 0. } else { 44. },
                cancel: say("common.cancel", &[]).into(),
                ok: doing.clone().into(),
                kind: AlertKind::Destructive,
            }
            .dialog(
                dialog,
                window,
                cx,
                std::rc::Rc::new(move |window, cx| {
                    let done = done.clone();
                    let _ = me.update(cx, |this, cx| done(this, window, cx));
                    true
                }),
            )
        });
    }

    fn ask_rename(
        &mut self,
        heading: &str,
        doing: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((id, name)) = self
            .notebook()
            .map(|n| (n.id.clone(), client_core::record::base_name(&n.name)))
        else {
            return;
        };
        Self::ask_text(
            heading.into(),
            String::new(),
            name,
            doing.into(),
            window,
            cx,
            move |this, typed, _, cx| {
                let typed = client_core::record::base_name(&typed);
                if typed.is_empty() {
                    return;
                }
                if let Some(n) = this.store.find_mut(&id) {
                    n.name = typed;
                    n.fresh = false;
                }
                this.save_now();
                cx.notify();
            },
        );
    }

    fn ask_delete(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some((id, name, n)) = self
            .notebook()
            .map(|n| (n.id.clone(), n.full_name(), n.pages.len()))
        else {
            return;
        };
        Self::ask_sure(
            format!("Delete {name}?"),
            format!("Its notes ({n} pages) go with it."),
            say("common.delete", &[]),
            window,
            cx,
            move |this, window, cx| {
                this.store.delete(&id);
                this.current = None;
                this.save_now();
                let first = this.store.notebooks.first().map(|n| n.id.clone());
                this.show(first.as_deref(), window, cx);
            },
        );
    }

    // ---- pages

    fn page_rows(&self) -> (Vec<String>, std::collections::BTreeSet<String>) {
        let open: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| {
                if let Tab::Note(n) = t {
                    Some(n.page.clone())
                } else {
                    None
                }
            })
            .collect();
        let Some(n) = self.notebook() else {
            return Default::default();
        };
        let mut names: std::collections::BTreeSet<String> = n
            .pages
            .iter()
            .filter(|(_, t)| !t.trim().is_empty())
            .map(|(k, _)| k.clone())
            .collect();
        names.insert(HOME.into());
        names.extend(open);
        let all = n.page_names();
        for (page, text) in &n.pages {
            for m in LINK_RE.captures_iter(text) {
                if !m[1].trim_start().starts_with('@') {
                    names.insert(page_target(page, &m[1], &all));
                }
            }
        }
        for name in names.clone() {
            let mut n = name.as_str();
            while let Some((parent, _)) = n.rsplit_once(':') {
                names.insert(parent.to_string());
                n = parent;
            }
        }
        let grey = names
            .iter()
            .filter(|p| *p != HOME && n.pages.get(*p).is_none_or(|t| t.trim().is_empty()))
            .cloned()
            .collect();
        let mut order: Vec<String> = names.into_iter().collect();
        order.sort_by_key(|p| {
            (
                p.split(':').next() != Some(HOME),
                p.split(':').map(str::to_lowercase).collect::<Vec<_>>(),
            )
        });
        (order, grey)
    }

    fn open_note(&mut self, name: &str, select: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.notebook_mut() else { return };
        let name = resolve_page(name, &n.page_names());
        let text = n.pages.entry(name.clone()).or_default().clone();
        if let Some(at) = self
            .tabs
            .iter()
            .position(|t| matches!(t, Tab::Note(x) if x.page == name))
        {
            if select && at != self.selected {
                self.take_typed(cx);
                self.selected = at;
            }
            cx.notify();
            return;
        }
        let title =
            cx.new(|cx| InputState::new(window, cx).default_value(short_page(&name).to_string()));
        let mut lines = PageLines::new(BODY);
        lines.set_text(&text);
        let renamed = cx.subscribe_in(
            &title,
            window,
            move |this, input, event: &InputEvent, window, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let typed = input.read(cx).value().trim().to_string();
                    let page = this.tabs.iter().find_map(|t| {
                        if let Tab::Note(n) = t
                            && n.title == *input
                        {
                            Some(n.page.clone())
                        } else {
                            None
                        }
                    });
                    if let Some(page) = page {
                        this.rename_from_title(&page, &typed, input.clone(), window, cx);
                    }
                }
            },
        );
        self._subscriptions.push(renamed);
        self.take_typed(cx);
        self.tabs.push(Tab::Note(Note { page: name, title, lines }));
        if select {
            self.selected = self.tabs.len() - 1;
        }
        self.keep_open(cx);
    }

    fn rename_from_title(
        &mut self,
        page: &str,
        typed: &str,
        title: Entity<InputState>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let own = short_page(page).to_string();
        if page == HOME || typed.is_empty() || typed == own {
            title.update(cx, |t, cx| t.set_value(own, window, cx));
            return;
        }
        let to = match page.rsplit_once(':') {
            Some((parent, _)) => format!("{parent}:{typed}"),
            None => typed.to_string(),
        };
        let moved = match self.notebook_mut().map(|n| n.rename_page(page, &to)) {
            Some(Ok(m)) => m,
            Some(Err(why)) => {
                self.toast(why, window, cx);
                title.update(cx, |t, cx| t.set_value(own, window, cx));
                return;
            }
            None => return,
        };
        let pages = self.notebook().map(|n| n.pages.clone()).unwrap_or_default();
        for tab in &mut self.tabs {
            if let Tab::Note(n) = tab {
                if let Some(now) = moved.get(&n.page) {
                    n.page = now.clone();
                }
                let text = pages.get(&n.page).cloned().unwrap_or_default();
                if n.lines.text() != text {
                    n.lines.set_text(&text);
                }
            }
        }
        self.save_now();
        self.keep_open(cx);
    }

    fn ask_new_page(&mut self, under: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.current.is_none() {
            return;
        }
        let body = under
            .as_ref()
            .map(|u| format!("Under {u}"))
            .unwrap_or_default();
        Self::ask_text(
            "New page".into(),
            body,
            String::new(),
            say("common.add", &[]),
            window,
            cx,
            move |this, typed, window, cx| {
                let typed = typed.trim().to_string();
                if !typed.is_empty() {
                    this.open_note(
                        &under
                            .as_ref()
                            .map_or(typed.clone(), |u| format!("{u}:{typed}")),
                        true,
                        window,
                        cx,
                    );
                }
            },
        );
    }

    fn ask_delete_page(&mut self, page: String, window: &mut Window, cx: &mut Context<Self>) {
        if page == HOME {
            return;
        }
        Self::ask_sure(
            format!("Delete {}?", short_page(&page)),
            String::new(),
            say("common.delete", &[]),
            window,
            cx,
            move |this, _, cx| {
                this.tabs
                    .retain(|t| !matches!(t, Tab::Note(n) if n.page == page));
                this.selected = this.selected.min(this.tabs.len().saturating_sub(1));
                if let Some(n) = this.notebook_mut() {
                    n.delete_page(&page);
                }
                this.save_now();
                this.keep_open(cx);
            },
        );
    }

    /// What's typed in the line being written in (the note in front's), kept; written in nowhere after.
    fn take_typed(&mut self, cx: &mut Context<Self>) {
        if let Some(Tab::Note(n)) = self.tabs.get(self.selected)
            && n.lines.editing_line().is_some()
        {
            page_lines::take_typed(self, cx);
            if let Some(Tab::Note(n)) = self.tabs.get_mut(self.selected) {
                n.lines.stop();
            }
        }
    }

    /// Each note open as its notebook has it now (changed elsewhere: another host, a Bot), but the line written in.
    fn reread_notes(&mut self) {
        let pages = self.notebook().map(|n| n.pages.clone()).unwrap_or_default();
        for tab in &mut self.tabs {
            if let Tab::Note(n) = tab
                && n.lines.editing_line().is_none()
            {
                let text = pages.get(&n.page).cloned().unwrap_or_default();
                if n.lines.text() != text {
                    n.lines.set_text(&text);
                }
            }
        }
    }

    // ---- chats

    fn open_chat(&mut self, path: &str, select: bool, cx: &mut Context<Self>) {
        let path = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_string());
        if let Some(at) = self
            .tabs
            .iter()
            .position(|t| matches!(t, Tab::Chat(c) if c.chat.path == path))
        {
            if select && at != self.selected {
                self.take_typed(cx);
                self.selected = at;
            }
            cx.notify();
            return;
        }
        let (title, cwd, _) = session_facts(Path::new(&path));
        let chat = OpenChat {
            path: path.clone(),
            title: if title.is_empty() {
                "Untitled chat".into()
            } else {
                title
            },
            cwd,
        };
        let mut records = Records::default();
        records.read_on(Path::new(&path));
        self.tabs.push(Tab::Chat(Chat {
            chat: chat.clone(),
            records,
        }));
        if select {
            self.selected = self.tabs.len() - 1;
            self.store.reading = Some(chat);
        }
        // (followed as it's written)
        let watched = path.clone();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let Ok(open) = this.update(cx, |this, cx| {
                    let Some(Tab::Chat(c)) = this
                        .tabs
                        .iter_mut()
                        .find(|t| matches!(t, Tab::Chat(c) if c.chat.path == watched))
                    else {
                        return false;
                    };
                    if c.records.read_on(Path::new(&watched)) {
                        cx.notify();
                    }
                    true
                }) else {
                    break;
                };
                if !open {
                    break;
                }
            }
        })
        .detach();
        self.keep_open(cx);
        self.save_now();
    }

    fn choose_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search chats"));
        let found: Entity<Vec<Recent>> = cx.new(|_| Vec::new());
        let f = found.clone();
        let task = cx
            .background_executor()
            .spawn(async move { recent_sessions(80) });
        cx.spawn(async move |_, cx| {
            let got = task.await;
            let _ = f.update(cx, |list, cx| {
                *list = got;
                cx.notify();
            });
        })
        .detach();
        let me = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, window, cx| {
            let q = search.read(cx).value().to_lowercase();
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let rows: Vec<_> = found
                .read(cx)
                .iter()
                .filter(|s| {
                    q.trim().is_empty()
                        || s.title.to_lowercase().contains(q.trim())
                        || s.cwd.to_lowercase().contains(q.trim())
                })
                .enumerate()
                .map(|(i, s)| {
                    let (path, me) = (s.path.clone(), me.clone());
                    div()
                        .id(("chat", i))
                        .px_3()
                        .py_2()
                        .rounded(px(6.))
                        .hover(|el| el.bg(cx.theme().list_hover))
                        .flex()
                        .items_center()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(div().truncate().child(s.title.clone()))
                                .child(
                                    div()
                                        .text_sm()
                                        .text_color(cx.theme().muted_foreground)
                                        .child(format!(
                                            "{} · {}",
                                            short_dir(&s.cwd),
                                            time_ago(s.used)
                                        )),
                                ),
                        )
                        .when(now - s.mtime < 180.0, |el| {
                            el.child(div().text_xs().text_color(cx.theme().success).child("live"))
                        })
                        .cursor_pointer().on_click(move |_, window, cx| {
                            let path = path.to_string_lossy().into_owned();
                            let _ = me.update(cx, |this, cx| this.open_chat(&path, true, cx));
                            window.close_dialog(cx);
                        })
                })
                .collect();
            // as the gtk-rs dialog: 560 by 620, centred, its heading bold and centred, the chats one card
            let top = ((f32::from(window.viewport_size().height) - 620.) / 2.).max(16.);
            let ink = cx.theme().foreground;
            let card = cx.theme().popover;
            let count = rows.len();
            dialog
                .title(
                    div()
                        .w_full()
                        .text_center()
                        .font_weight(gpui::FontWeight::BOLD)
                        .child("Open a chat"),
                )
                .w(px(560.))
                .h(px(620.))
                .margin_top(px(top))
                .bg(cx.theme().background)
                .rounded(px(13.))
                .pt(px(16.))
                .px(px(12.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(6.))
                        .child(
                            Input::new(&search).prefix(
                                gpui_kit::Icon::empty().path("adwaita/system-search-symbolic.svg")
                                    .text_color(ink.opacity(0.6)),
                            ),
                        )
                        .child(
                            div()
                                .id("chats")
                                .max_h(px(500.))
                                .overflow_y_scroll()
                                .rounded(px(8.))
                                .bg(card)
                                .children(rows.into_iter().enumerate().map(|(i, r)| {
                                    r.rounded(px(0.)).when(i + 1 < count, |el| {
                                        el.border_b_1().border_color(ink.opacity(0.08))
                                    })
                                })),
                        ),
                )
        });
    }

    fn ask_rename_chat(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Tab::Chat(c)) = self.tabs.get(at) else {
            return;
        };
        let (path, title) = (c.chat.path.clone(), c.chat.title.clone());
        Self::ask_text(
            "Rename chat".into(),
            String::new(),
            title.clone(),
            say("common.rename", &[]),
            window,
            cx,
            move |this, typed, window, cx| {
                let typed = typed.split_whitespace().collect::<Vec<_>>().join(" ");
                if typed.is_empty() || typed == title {
                    return;
                }
                if let Err(e) = rename_chat(Path::new(&path), &typed) {
                    this.toast(format!("Couldn't rename the chat: {e}"), window, cx);
                    return;
                }
                if let Some(Tab::Chat(c)) = this
                    .tabs
                    .iter_mut()
                    .find(|t| matches!(t, Tab::Chat(c) if c.chat.path == path))
                {
                    c.chat.title = typed;
                }
                this.keep_open(cx);
            },
        );
    }

    // ---- tabs

    fn keep_open(&mut self, cx: &mut Context<Self>) {
        let pages: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| {
                if let Tab::Note(n) = t {
                    Some(n.page.clone())
                } else {
                    None
                }
            })
            .collect();
        let shown = match self.tabs.get(self.selected) {
            Some(Tab::Note(n)) => Some(n.page.clone()),
            _ => None,
        };
        let chats: Vec<OpenChat> = self
            .tabs
            .iter()
            .filter_map(|t| {
                if let Tab::Chat(c) = t {
                    Some(c.chat.clone())
                } else {
                    None
                }
            })
            .collect();
        if let Some(n) = self.notebook_mut() {
            n.open = pages;
            if let Some(shown) = shown {
                n.page = Some(shown);
            }
        }
        self.store.chats = chats;
        self.save_soon(cx);
        cx.notify();
    }

    fn close_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        self.take_typed(cx);
        if at < self.tabs.len() {
            self.tabs.remove(at);
        }
        if self.selected >= self.tabs.len() {
            self.selected = self.tabs.len().saturating_sub(1);
        } else if at < self.selected {
            self.selected -= 1;
        }
        self.keep_open(cx);
    }

    fn link_of(&mut self, at: usize) -> Option<String> {
        match self.tabs.get(at)? {
            Tab::Note(n) => {
                let (id, page) = (self.current.clone()?, n.page.clone());
                self.store
                    .page_file(&id, &page)
                    .map(|p| p.to_string_lossy().into_owned())
            }
            Tab::Chat(c) => Some(c.chat.path.clone()),
        }
    }

    fn copy_link(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.take_typed(cx);
        match self.link_of(at) {
            Some(link) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                self.toast("Link copied", window, cx);
            }
            None => self.toast("This page has no link to copy", window, cx),
        }
    }

    fn copy_transcript(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else {
            self.toast("No chat open", window, cx);
            return;
        };
        let chat = c.chat.clone();
        let when = jiff::Zoned::now().strftime("%Y-%m-%d %H:%M").to_string();
        let text = format!(
            "App: Record\nChat: {}\nFolder: {}\nTime: {when}\n\n{}",
            chat.title,
            chat.cwd,
            chat_text(Path::new(&chat.path), &chat.title, &chat.cwd)
        );
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.toast("Transcript copied", window, cx);
    }

    fn ask_export(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.take_typed(cx);
        let (notebooks, name) = if all {
            (self.store.notebooks.clone(), book(true))
        } else {
            match self.notebook() {
                Some(n) => (vec![n.clone()], n.full_name()),
                None => return,
            }
        };
        let extras = cx.new(|_| false);
        let me = cx.entity().downgrade();
        let heading = format!("Export {name}");
        window.open_dialog(cx, move |dialog, window, cx| {
            let (extras2, notebooks, name, me) =
                (extras.clone(), notebooks.clone(), name.clone(), me.clone());
            let on = *extras.read(cx);
            let toggled = extras.clone();
            Alert {
                heading: heading.clone().into(),
                body: Some(
                    gpui_kit::checkbox::Checkbox::new("extras")
                        .label("Include glossary and chats")
                        .checked(on)
                        .on_click(move |v, _, cx| {
                            toggled.update(cx, |x, cx| {
                                *x = *v;
                                cx.notify();
                            })
                        })
                        .into_any_element(),
                ),
                tall: 20.,
                cancel: say("common.cancel", &[]).into(),
                ok: "Export…".into(),
                kind: AlertKind::Suggested,
            }
            .dialog(
                dialog,
                window,
                cx,
                std::rc::Rc::new(move |_, cx| {
                    let with = *extras2.read(cx);
                    let (notebooks, name, me) = (notebooks.clone(), name.clone(), me.clone());
                    let dir = client_core::terminal::pty::home();
                    let chosen = cx.prompt_for_new_path(
                        &dir,
                        Some(&format!(
                            "{}.zip",
                            client_core::record::pages::file_part(&name)
                        )),
                    );
                    cx.spawn(async move |cx| {
                        let Ok(Ok(Some(path))) = chosen.await else {
                            return;
                        };
                        let shown = path.display().to_string();
                        let r = cx
                            .background_executor()
                            .spawn(async move {
                                export_zip(&path, &notebooks, with).map_err(|e| e.to_string())
                            })
                            .await;
                        let said = match r {
                            Ok(()) => format!("Exported to {shown}"),
                            Err(e) => format!("Couldn't export: {e}"),
                        };
                        let _ = me.update(cx, |_, cx| {
                            if let Some(w) = cx.windows().first() {
                                let _ = w.update(cx, |_, window, cx| {
                                    window.push_notification(Notification::new().message(said), cx)
                                });
                            }
                        });
                    })
                    .detach();
                    true
                }),
            )
        });
    }

    /// ☰ → Settings… (Ctrl/⌘+,): Record's own rows, each taken at once and kept, as the gtk-rs window's.
    fn settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let me = cx.entity().downgrade();
        // (the export rows: this notebook, if one's open, and all of them; their sizes worked out off the main thread)
        let mut wanted: Vec<(bool, String, Vec<Notebook>)> = Vec::new();
        if let Some(n) = self.notebook() {
            wanted.push((false, format!("Export {}…", book(false)), vec![n.clone()]));
        }
        wanted.push((
            true,
            format!("Export All {}…", book(true)),
            self.store.notebooks.clone(),
        ));
        let sizes: Entity<Vec<Option<String>>> = cx.new(|_| vec![None; wanted.len()]);
        for (at, (_, _, notebooks)) in wanted.iter().enumerate() {
            let (s, notebooks) = (sizes.clone(), notebooks.clone());
            let task = cx
                .background_executor()
                .spawn(async move { zip_sizes(&notebooks) });
            cx.spawn(async move |_, cx| {
                let (alone, whole) = task.await;
                let said = match whole {
                    Some(whole) => format!(
                        "{}, or {} with glossary and chats",
                        size_text(alone),
                        size_text(whole)
                    ),
                    None => format!("{}; with glossary and chats, not known", size_text(alone)),
                };
                let _ = s.update(cx, |x, cx| {
                    x[at] = Some(said);
                    cx.notify();
                });
            })
            .detach();
        }
        let exports: Vec<(bool, String)> = wanted
            .into_iter()
            .map(|(all, title, _)| (all, title))
            .collect();
        let (said, when) = crate::version::version();
        window.open_dialog(cx, move |dialog, _, cx| {
            let Some(this) = me.upgrade() else {
                return dialog;
            };
            let (full, backup_all, markup) = {
                let r = this.read(cx);
                (
                    r.store.full_width,
                    r.store.backup_all,
                    r.store.markup.clone(),
                )
            };
            let muted = cx.theme().muted_foreground;
            let row = |title: SharedString, sub: Option<String>, end: gpui::AnyElement| {
                div()
                    .flex()
                    .items_center()
                    .gap_3()
                    .py_2()
                    .child(
                        div()
                            .flex_1()
                            .child(title)
                            .children(sub.map(|s| div().text_sm().text_color(muted).child(s))),
                    )
                    .child(end)
            };
            let t1 = this.clone();
            let t2 = this.clone();
            let marks = client_core::record::store::MARKUP_MODES
                .iter()
                .map(|(key, said)| {
                    let t = this.clone();
                    let key = key.to_string();
                    Button::new(SharedString::from(format!("markup-{key}")))
                        .label(*said)
                        .small()
                        .when(markup == key, |b| b.primary())
                        .on_click(move |_, _, cx| {
                            t.update(cx, |this, cx| {
                                this.store.markup = key.clone();
                                this.save_now();
                                cx.notify();
                            })
                        })
                });
            let sized = sizes.read(cx).clone();
            let export_rows = exports.iter().enumerate().map(|(at, (all, title))| {
                let (t, all) = (this.clone(), *all);
                div()
                    .id(("export", at))
                    .rounded(px(6.))
                    .hover(|el| el.bg(cx.theme().list_hover))
                    .cursor_pointer()
                    .child(row(
                        title.clone().into(),
                        Some(
                            sized
                                .get(at)
                                .cloned()
                                .flatten()
                                .unwrap_or_else(|| "Working out size…".into()),
                        ),
                        gpui_kit::Icon::empty().path("adwaita/pan-end-symbolic.svg")
                            .size(px(16.))
                            .into_any_element(),
                    ))
                    .on_click(move |_, window, cx| {
                        window.close_dialog(cx);
                        t.update(cx, |this, cx| this.ask_export(all, window, cx));
                    })
            });
            dialog
                .title(say("window.settings_title", &[]))
                .w(px(820.))
                .child(row(
                    say("meta_settings.full_width", &[]).into(),
                    None,
                    Switch::new("full")
                        .checked(full)
                        .on_click(move |v, _, cx| {
                            t1.update(cx, |this, cx| {
                                this.store.full_width = *v;
                                this.save_now();
                                cx.notify();
                            })
                        })
                        .into_any_element(),
                ))
                .child(row(
                    "Markup visibility".into(),
                    None,
                    div().flex().gap_1().children(marks).into_any_element(),
                ))
                .child(row(
                    said.clone().into(),
                    Some(when.clone()),
                    div().into_any_element(),
                ))
                .child(row(
                    "Include glossary and chats in backup".into(),
                    Some(short_dir(&backup_zip().to_string_lossy())),
                    Switch::new("backup")
                        .checked(backup_all)
                        .on_click(move |v, _, cx| {
                            t2.update(cx, |this, cx| {
                                this.store.backup_all = *v;
                                this.save_now();
                                cx.notify();
                            })
                        })
                        .into_any_element(),
                ))
                .child(
                    div()
                        .border_t_1()
                        .border_color(cx.theme().border)
                        .mt_2()
                        .pt_2()
                        .children(export_rows),
                )
        });
    }

    // ---- drawing

    fn side_bar(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let me = cx.entity();
        let (order, grey) = self.page_rows();
        let shown = match self.tabs.get(self.selected) {
            Some(Tab::Note(n)) => Some(n.page.clone()),
            _ => None,
        };
        let header =
            |label: SharedString, id: &'static str, on_plus: Box<dyn Fn(&mut Window, &mut App)>| {
                div()
                    .flex()
                    .items_center()
                    .px(px(12.))
                    .pt(px(10.))
                    .pb(px(2.))
                    .child(
                        div()
                            .flex_1()
                            .text_xs()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(theme.muted_foreground)
                            .child(label),
                    )
                    .child(
                        Button::new(id)
                            .ghost()
                            .small()
                            .icon(
                                gpui_kit::Icon::empty()
                                    .path("adwaita/list-add-symbolic.svg")
                                    .size(px(16.)),
                            )
                            .on_click(move |_, window, cx| on_plus(window, cx)),
                    )
            };
        let m = me.clone();
        let pages_head = header(
            "Pages".into(),
            "new-page",
            Box::new(move |window, cx| {
                m.update(cx, |this, cx| this.ask_new_page(None, window, cx))
            }),
        );
        let guide_ink = theme.foreground.opacity(0.3);
        let rows = order.iter().cloned().enumerate().map(|(i, name)| {
            let depth = name.matches(':').count() as f32;
            // (Baude's tree lines: down from each page to its last sub-page, then across to each)
            let guides = page_lines::page_guides(&order, i, 14., guide_ink);
            let picked = shown.as_deref() == Some(name.as_str());
            let (open, menu_page, me2) = (name.clone(), name.clone(), me.clone());
            let m = me.clone();
            div()
                .id(("page", i))
                .mx(px(6.))
                .relative()
                .pl(px(8.) + px(page_lines::INDENT * depth))
                .pr(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .when(picked, |el| el.bg(theme.foreground.opacity(0.1)))
                .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                .when(grey.contains(&name), |el| {
                    el.text_color(theme.muted_foreground).italic()
                })
                .children(guides)
                .child(div().truncate().child(short_page(&name).to_string()))
                .cursor_pointer().on_click(move |_, window, cx| {
                    m.update(cx, |this, cx| this.open_note(&open, true, window, cx))
                })
                .context_menu(move |menu, _, _| {
                    let (a, b, c) = (me2.clone(), me2.clone(), me2.clone());
                    let (p1, p2, p3) = (menu_page.clone(), menu_page.clone(), menu_page.clone());
                    let menu = menu.item(PopupMenuItem::new("New Page…").on_click(
                        move |_, window, cx| {
                            a.update(cx, |this, cx| {
                                this.ask_new_page(Some(p1.clone()), window, cx)
                            })
                        },
                    ));
                    if menu_page == HOME {
                        return menu;
                    }
                    menu.separator()
                        .item(PopupMenuItem::new(say("common.rename", &[])).on_click(
                            move |_, window, cx| {
                                b.update(cx, |this, cx| {
                                    this.open_note(&p2, true, window, cx);
                                    if let Some(Tab::Note(n)) = this.tabs.get(this.selected) {
                                        n.title.update(cx, |t, cx| t.focus(window, cx));
                                    }
                                })
                            },
                        ))
                        .item(PopupMenuItem::new(say("common.delete", &[])).on_click(
                            move |_, window, cx| {
                                c.update(cx, |this, cx| {
                                    this.ask_delete_page(p3.clone(), window, cx)
                                })
                            },
                        ))
                })
        });
        // (the foot's drawer: Notebooks, and Bots beside it while this machine has any (each Bot's docs, a notebook
        // of its own, as recordwindow's books tabs); the Shared notebook among the notebooks)
        let has_bots = self.bots.iter().any(|b| b.id != bots::SHARED_BOOK);
        let on_bots = has_bots && self.store.books_tab == "bots";
        let tab = |id: &'static str, label: String, on: bool, me: Entity<Self>| {
            div()
                .id(id)
                .px(px(8.))
                .py(px(2.))
                .rounded(px(6.))
                .text_xs()
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(if on { theme.foreground } else { theme.muted_foreground })
                .when(on && has_bots, |el| el.bg(theme.foreground.opacity(0.08)))
                .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                .cursor_pointer()
                .child(label)
                .on_click(move |_, _, cx| {
                    me.update(cx, |this, cx| {
                        this.store.books_tab = if id == "bots-tab" { "bots" } else { "notebooks" }.into();
                        if id == "bots-tab" {
                            this.read_bots(cx);
                        }
                        this.save_soon(cx);
                        cx.notify();
                    })
                })
        };
        let m = me.clone();
        let books_head = div()
            .flex()
            .items_center()
            .gap_1()
            .px(px(6.))
            .pt(px(8.))
            .pb(px(2.))
            .child(tab("books-tab", book(true), !on_bots, me.clone()))
            .when(has_bots, |el| el.child(tab("bots-tab", say("common.bots", &[]), on_bots, me.clone())))
            .child(div().flex_1())
            .when(!on_bots, |el| {
                el.child(
                    Button::new("new-book")
                        .ghost()
                        .small()
                        .icon(gpui_kit::Icon::empty().path("adwaita/list-add-symbolic.svg").size(px(16.)))
                        .on_click(move |_, window, cx| m.update(cx, |this, cx| this.new_notebook(window, cx))),
                )
            });
        let current = self.current.clone();
        let row = |i: usize, id: String, label: String, picked: bool| {
            let m = me.clone();
            div()
                .id(("book", i))
                .mx(px(6.))
                .px(px(8.))
                .py(px(4.))
                .rounded(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .when(picked, |el| el.bg(theme.foreground.opacity(0.1)))
                .hover(|el| el.bg(theme.foreground.opacity(0.06)))
                .child(div().flex_1().min_w_0().truncate().child(label))
                .cursor_pointer()
                .on_click(move |_, window, cx| m.update(cx, |this, cx| this.show(Some(&id), window, cx)))
        };
        let mut list: Vec<gpui::AnyElement> = Vec::new();
        if on_bots {
            // (each Bot as Baude's left bar draws it (frontend_gpui::sidebar_tree's measures): its picture shaded into
            // the page, a sub-Bot's smaller under the Bot that started it, the tree's lines joining them)
            use frontend_gpui::sidebar_tree as tree;
            let listed: Vec<&bots::BotRow> =
                self.bot_rows.iter().filter(|r| self.bots.iter().any(|b| b.id == r.book)).collect();
            let depths: Vec<usize> = listed.iter().map(|r| r.depth).collect();
            let anchor = |i: usize| {
                tree::MARGIN
                    + tree::PAD_H
                    + if depths[i] == 0 { tree::BOT_START } else { tree::START + depths[i] as f32 * tree::INDENT }
            };
            let half = |i: usize| if depths[i] == 0 { tree::AVATAR / 2. } else { tree::SUB_AVATAR / 2. };
            for (i, r) in listed.iter().enumerate() {
                let top = r.depth == 0;
                let height = if top { tree::BOT_ROW } else { tree::ROW };
                let face = r.picture.as_ref().and_then(|stamp| self.bot_faces.get(&(r.session.clone(), stamp.clone())).cloned());
                let picked = current.as_deref() == Some(r.book.as_str());
                let geometry = tree::Geometry::of_depths(&depths, i, anchor, half);
                let (id, m) = (r.book.clone(), me.clone());
                let line = div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .pr(px(tree::END))
                    .gap(px(if top { tree::AVATAR_GAP } else { tree::GAP }))
                    .when(top, |el| el.pl(px(tree::BOT_START)))
                    .when(!top, |el| el.pl(px(tree::START + r.depth as f32 * tree::INDENT)))
                    .child(frontend_gpui::faces::bot_face(&r.name, face, if top { tree::AVATAR } else { tree::SUB_AVATAR }))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(top, |el| el.font_weight(gpui::FontWeight::SEMIBOLD))
                            .when(!top, |el| el.opacity(0.85))
                            .child(r.name.clone()),
                    );
                list.push(
                    div()
                        .relative()
                        .pt(px(tree::SPACE))
                        .px(px(tree::MARGIN))
                        .child(
                            div()
                                .id(("bot", i))
                                .h(px(height))
                                .px(px(tree::PAD_H))
                                .flex()
                                .items_center()
                                .rounded(px(if top { 10. } else { 6. }))
                                .when(picked, |el| el.bg(theme.foreground.opacity(0.1)))
                                .hover(|el| el.bg(theme.foreground.opacity(0.05)))
                                .cursor_pointer()
                                .on_click(move |_, window, cx| m.update(cx, |this, cx| this.show(Some(&id), window, cx)))
                                .child(line),
                        )
                        .children(geometry.segments(height, theme.foreground.opacity(0.35)))
                        .into_any_element(),
                );
            }
        } else {
            for (i, n) in self.store.notebooks.iter().enumerate() {
                let picked = current.as_deref() == Some(n.id.as_str());
                let (me2, menu_id) = (me.clone(), n.id.clone());
                list.push(
                    row(i, n.id.clone(), n.full_name(), picked)
                        .context_menu(move |menu, _, _| {
                            let (a, b) = (me2.clone(), me2.clone());
                            let (i1, i2) = (menu_id.clone(), menu_id.clone());
                            menu.item(PopupMenuItem::new(say("common.rename", &[])).on_click(move |_, window, cx| {
                                a.update(cx, |this, cx| {
                                    this.show(Some(&i1), window, cx);
                                    this.ask_rename(&say("common.rename", &[]), &say("common.rename", &[]), window, cx);
                                })
                            }))
                            .item(PopupMenuItem::new(say("common.delete", &[])).on_click(move |_, window, cx| {
                                b.update(cx, |this, cx| {
                                    this.show(Some(&i2), window, cx);
                                    this.ask_delete(window, cx);
                                })
                            }))
                        })
                        .into_any_element(),
                );
            }
            if let Some(shared) = self.bots.iter().find(|b| b.id == bots::SHARED_BOOK) {
                let picked = current.as_deref() == Some(shared.id.as_str());
                list.push(row(999, shared.id.clone(), bots::bot_name(shared), picked).into_any_element());
            }
        }
        let books = list;
        div()
            .w(px(SIDE_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .text_size(theme.font_size)
            .child(pages_head)
            .child(
                div()
                    .id("pages")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .children(rows),
            )
            .child(
                div()
                    .border_t_1()
                    .border_color(theme.border.opacity(0.5))
                    .child(books_head),
            )
            .child(div().id("books").pb(px(6.)).max_h(px(260.)).overflow_y_scroll().children(books))
            .into_any_element()
    }

    fn tab_strip(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let ink = theme.foreground;
        let me = cx.entity();
        let mut strip = div()
            .flex()
            .flex_row()
            .w_full()
            .h(px(34.))
            .gap(px(2.))
            .pb(px(3.));
        for (i, tab) in self.tabs.iter().enumerate() {
            let (label, icon): (String, &'static str) = match tab {
                Tab::Note(n) => (short_page(&n.page).to_string(), "adwaita/text-x-generic-symbolic.svg"),
                Tab::Chat(c) => (c.chat.title.clone(), "baude/baude-claude-symbolic.svg"),
            };
            let picked = i == self.selected;
            let chat = matches!(tab, Tab::Chat(_));
            let (pick, close, menu) = (me.clone(), me.clone(), me.clone());
            strip = strip.child(
                div()
                    .id(("tab", i))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .gap_2()
                    .relative()
                    .rounded(px(6.))
                    .px(px(28.))
                    .text_color(ink)
                    // (as embedded Emission's tabs: on the bar's colour, the one in front a shade darker)
                    .when(picked, |el| el.bg(ink.opacity(0.1)))
                    .hover(|el| el.bg(ink.opacity(0.07)))
                    .child(gpui_kit::Icon::empty().path(icon).size(px(14.)))
                    .child(div().truncate().child(label))
                    .when(picked, |el| {
                        el.child(
                            div()
                                .id(("close", i))
                                .absolute()
                                .right(px(6.))
                                .size(px(20.))
                                .rounded_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .hover(|el| el.bg(ink.opacity(0.1)))
                                .child(gpui_kit::Icon::empty().path("adwaita/window-close-symbolic.svg").size(px(14.)))
                                .cursor_pointer().on_click(move |_, _, cx| {
                                    cx.stop_propagation();
                                    close.update(cx, |this, cx| this.close_tab(i, cx));
                                }),
                        )
                    })
                    .on_click(move |_, _, cx| {
                        pick.update(cx, |this, cx| {
                            // (the line being written in, in the tab left, taken in and let go of)
                            this.take_typed(cx);
                            this.selected = i;
                            this.keep_open(cx);
                        })
                    })
                    .context_menu(move |m, _, _| {
                        let (a, b) = (menu.clone(), menu.clone());
                        m.item(
                            PopupMenuItem::new("Copy Link").on_click(move |_, window, cx| {
                                a.update(cx, |this, cx| this.copy_link(i, window, cx))
                            }),
                        )
                        .item(
                            PopupMenuItem::new(say("common.rename", &[]))
                                .disabled(!chat)
                                .on_click(move |_, window, cx| {
                                    b.update(cx, |this, cx| this.ask_rename_chat(i, window, cx))
                                }),
                        )
                    }),
            );
        }
        strip.into_any_element()
    }

    fn page_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let full = self.store.full_width;
        let width = |el: gpui::Div, max: f32| {
            if full {
                el.w_full()
            } else {
                el.w_full().max_w(px(max)).mx_auto()
            }
        };
        match self.tabs.get(self.selected) {
            Some(Tab::Note(n)) => {
                let (title, page) = (n.title.clone(), n.page.clone());
                if let Some(at) = self.scene.iter().position(|s| s.starts_with("edit:")) {
                    // (edit:LINE: the note in front written in at that line's end)
                    let ask = self.scene.remove(at);
                    let line: usize = ask["edit:".len()..].parse().unwrap_or(0);
                    if let Some(Tab::Note(n)) = self.tabs.get_mut(self.selected) {
                        let len = n.lines.lines.get(line).map_or(0, String::len);
                        n.lines.want_edit = Some((line, len));
                    }
                }
                let rows = match self.tabs.get(self.selected) {
                    Some(Tab::Note(n)) => n.lines.plain_rows(),
                    _ => Vec::new(),
                };
                let lines = page_lines::rows_view(self, rows, window, cx);
                // (the page's name, as the gtk-rs page's .diary-title: 26px, heavy; its line as tall as its letters, so
                // nothing under them is cut off)
                let title_size = 26.;
                div()
                    .id("note")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        width(div(), 820.)
                            .px(px(page_lines::MARGIN))
                            .pt(px(8.))
                            .pb(px(40.))
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .text_color(theme.foreground)
                            .child(
                                Input::new(&title)
                                    .appearance(false)
                                    .disabled(page == HOME)
                                    .text_size(px(title_size))
                                    .line_height(px(title_size * 1.35))
                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                    .h_auto()
                                    .py(px(4.))
                                    .px_0(),
                            )
                            .children(lines),
                    )
                    .into_any_element()
            }
            Some(Tab::Chat(c)) => {
                let items: Vec<gpui::AnyElement> = c
                    .records
                    .items
                    .iter()
                    .enumerate()
                    .map(|(i, it)| match it {
                        Said::User { text, .. } => div()
                            .flex()
                            .justify_end()
                            .child(
                                div()
                                    .max_w(px(560.))
                                    .px_3()
                                    .py_2()
                                    .rounded(px(14.))
                                    .bg(theme.foreground.opacity(0.06))
                                    .child(
                                        TextView::markdown(("said", i), text.clone(), window, cx)
                                            .selectable(true),
                                    ),
                            )
                            .into_any_element(),
                        Said::Assistant { text, .. } | Said::Start { text, .. } => div()
                            .px(px(2.))
                            .py_1()
                            .child(
                                TextView::markdown(("said", i), text.clone(), window, cx)
                                    .selectable(true),
                            )
                            .into_any_element(),
                        Said::Note { text, failed, .. } => div()
                            .text_sm()
                            .text_color(if *failed {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .child(text.clone())
                            .into_any_element(),
                        Said::Compact { text, .. } => div()
                            .text_sm()
                            .text_center()
                            .text_color(theme.muted_foreground)
                            .child(text.clone())
                            .into_any_element(),
                    })
                    .collect();
                div()
                    .id("chat")
                    .size_full()
                    .overflow_y_scroll()
                    .child(
                        width(div(), 760.)
                            .px(px(20.))
                            .pt(px(16.))
                            .pb(px(32.))
                            .flex()
                            .flex_col()
                            .gap(px(14.))
                            .children(items),
                    )
                    .into_any_element()
            }
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(if self.current.is_none() {
                    format!("Make a {}", book(false))
                } else {
                    String::new()
                })
                .into_any_element(),
        }
    }
}

impl Render for Record {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(page) = self.want_open.take() {
            self.open_note(&page, true, window, cx);
        }
        if window.focused(cx).is_none() {
            let focus = self.focus.clone();
            window.defer(cx, move |window, cx| window.focus(&focus, cx));
        }
        let theme = cx.theme().clone();
        let viewport = window.viewport_size();
        let bar_h = frontend_gpui::header::HEIGHT;
        let (w, h) = (
            f32::from(viewport.width).max(1.),
            f32::from(viewport.height).max(1.),
        );
        let left = if self.side { SIDE_WIDTH } else { 0. };
        let open = !self.tabs.is_empty();
        if let Some(b) = self.backdrop.as_mut() {
            // (as recordwindow's scene hook: the inside's the stage, home while nothing's open; on glass the left bar,
            // and the inside once something's open in it)
            let stage = baude_scene::Rect {
                x: left,
                y: bar_h,
                width: (w - left - 6.).max(1.),
                height: (h - bar_h - 6.).max(1.),
            };
            let mut frost = Vec::new();
            if self.side {
                frost.push(baude_scene::Pane {
                    rect: baude_scene::Rect {
                        x: 0.,
                        y: bar_h,
                        width: SIDE_WIDTH,
                        height: h - bar_h,
                    },
                    radius: 0.,
                });
            }
            if open {
                frost.push(baude_scene::Pane {
                    rect: stage,
                    radius: 0.,
                });
            }
            b.show(frontend_gpui::scene::View {
                size: (w as u32, h as u32),
                shot: if open {
                    baude_scene::Shot::Chat
                } else {
                    baude_scene::Shot::Home
                },
                stage: Some(stage),
                frost,
                items: Vec::new(),
            });
        }
        let ink = theme.foreground;
        let head_ink = self.dress.header_ink.unwrap_or(ink);
        let name = self
            .notebook()
            .map(|n| n.full_name())
            .unwrap_or_else(|| "Record".into());
        if self.titled != name {
            window.set_window_title(&name);
            self.titled = name.clone();
        }
        let me = cx.entity();
        let m = me.clone();
        let toggle = Button::new("side")
            .ghost()
            .selected(self.side) // (pressed while the bar's shown, as the gtk-rs window's toggle)
            .icon(gpui_kit::Icon::empty().path("adwaita/sidebar-show-symbolic.svg"))
            .on_click(move |_, _, cx| {
                m.update(cx, |this, cx| {
                    this.side = !this.side;
                    cx.notify();
                })
            });
        // (dimmed, as there's no other host to pick)
        let host = div()
            .px_2()
            .flex()
            .items_center()
            .gap_1()
            .opacity(0.55)
            .text_sm()
            .child(say("senders.local", &[]))
            .child(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg").size(px(12.)));
        let menu_me = me.clone();
        let menu = Button::new("menu")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/open-menu-symbolic.svg"))
            .dropdown_menu(move |menu, _, _| {
                let items: [(&str, fn(&mut Record, &mut Window, &mut Context<Record>)); 8] = [
                    ("Open a Chat…", |r, w, cx| r.choose_chat(w, cx)),
                    ("Copy Link to This Page", |r, w, cx| {
                        let at = r.selected;
                        r.copy_link(at, w, cx)
                    }),
                    ("Copy Transcript for an Issue", |r, w, cx| {
                        r.copy_transcript(w, cx)
                    }),
                    ("Full-width text", |r, _, cx| {
                        r.store.full_width = !r.store.full_width;
                        r.save_now();
                        cx.notify();
                    }),
                    // (Baude's views over the window: Terminal, on this machine's host, the one Record reaches)
                    ("Terminal", |r, w, cx| r.open_terminal(w, cx)),
                    ("Export Notebook…", |r, w, cx| r.ask_export(false, w, cx)),
                    ("Export All Notebooks…", |r, w, cx| {
                        r.ask_export(true, w, cx)
                    }),
                    ("Settings…", |r, w, cx| r.settings(w, cx)),
                ];
                let mut menu = menu;
                for (i, (label, f)) in items.into_iter().enumerate() {
                    if matches!(i, 3 | 4 | 5 | 7) {
                        menu = menu.separator();
                    }
                    let me = menu_me.clone();
                    let label = if label == "Copy Transcript for an Issue" {
                        say("window.copy_transcript", &[])
                    } else if label == "Full-width text" {
                        say("meta_settings.full_width", &[])
                    } else if label == "Terminal" {
                        say("multiplex.terminal_menu", &[])
                    } else if label == "Settings…" {
                        say("window.settings_title", &[])
                    } else {
                        label.to_string()
                    };
                    menu = menu.item(PopupMenuItem::new(label).on_click(move |_, window, cx| {
                        me.update(cx, |this, cx| f(this, window, cx))
                    }));
                }
                menu
            });
        let title = match &self.dress.title_font {
            Some(font) => div()
                .text_color(head_ink)
                .font_family(font.clone())
                .text_size(px(21.))
                .child(name.clone()),
            // (not bold: Record's title is a plain label, as Python's)
            None => div()
                .text_color(head_ink)
                .text_size(theme.font_size)
                .child(name.clone()),
        };
        let bar = frontend_gpui::header::Header::new()
            .start(toggle)
            .start(host)
            .title(title)
            .end(menu);
        let side = if self.side {
            Some(self.side_bar(cx))
        } else {
            None
        };
        let strip = self.tab_strip(cx);
        let page = self.page_view(window, cx);
        // (on glass over a scene: the view colour kept as much as the skin's glass says, its edge round it; left
        // clear while nothing's open)
        let (inside, edge): (Hsla, Hsla) = match self.dress.glass {
            Some(_) if !open => (gpui::transparent_black(), gpui::transparent_black()),
            Some(glass) => (
                theme.list.opacity(glass.pane),
                frontend_gpui::scene::hsla(glass.edge),
            ),
            None => (theme.list, theme.border),
        };
        div()
            .size_full()
            .relative()
            .track_focus(&self.focus)
            // (the window's keys, as the gtk-rs window's: Ctrl/⌘+N a notebook, +Shift+L the shown tab's link, +, Settings,
            // +W the tab closed)
            .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                // (the terminal over the window has its own Cmd+W, Cmd+T…: not the notebook's behind it)
                if this.terminal.as_ref().is_some_and(|t| t.read(cx).over_window()) {
                    return;
                }
                let m = ev.keystroke.modifiers;
                // (F2 alone: the notebook shown renamed, as its list's F2 did (recordwindow), as Baude's list renames a
                // chat)
                // (not while a dialog's open: the rename itself, Settings; a second one not stacked on it)
                if ev.keystroke.key == "f2"
                    && m == gpui::Modifiers::default()
                    && this.notebook().is_some()
                    && !gpui_kit::WindowExt::has_active_dialog(window, cx)
                {
                    this.ask_rename(&say("common.rename", &[]), &say("common.rename", &[]), window, cx);
                    cx.stop_propagation();
                    return;
                }
                let mine = if cfg!(target_os = "macos") {
                    m.platform && !m.control
                } else {
                    m.control && !m.platform
                };
                if !mine || m.alt {
                    return;
                }
                match (ev.keystroke.key.as_str(), m.shift) {
                    ("n", false) => this.new_notebook(window, cx),
                    ("l", true) => {
                        let at = this.selected;
                        this.copy_link(at, window, cx);
                    }
                    (",", false) => this.settings(window, cx),
                    ("w", false) if !this.tabs.is_empty() => {
                        let at = this.selected;
                        this.close_tab(at, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .flex()
            .flex_col()
            .when(self.frame.is_none(), |el| el.bg(theme.background))
            .text_color(ink)
            .children(self.frame.clone().map(|f| {
                gpui::img(gpui::ImageSource::Render(f))
                    .absolute()
                    .inset_0()
                    .size_full()
                    .object_fit(gpui::ObjectFit::Fill)
            }))
            .child(bar)
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_row()
                    .children(side)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .mr(px(6.))
                            .mb(px(6.))
                            // (the tabs over the page, on the window's colour as embedded Emission's are, not the page's)
                            .child(strip)
                            .child(
                                div()
                                    .flex_1()
                                    .min_h_0()
                                    .border_1()
                                    .border_color(edge)
                                    .bg(inside)
                                    .overflow_hidden()
                                    .child(page),
                            ),
                    ),
            )
            // (☰ → Terminal over the window, while it's shown there)
            .children(self.terminal.clone().filter(|t| t.read(cx).over_window()))
            .children(Root::render_dialog_layer(window, cx))
            .children(Root::render_notification_layer(window, cx))
    }
}

impl Record {
    /// ☰ → Terminal (Baude's view, Record's run by this machine's host process: the host Record reaches): its
    /// terminals shown again, or a first one on it; Bots' terminal tools list them as Record's.
    fn open_terminal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        const HERE: &str = "here";
        let view = match self.terminal.clone() {
            Some(view) => view,
            None => {
                frontend_gpui::term_bots::bots(cx).update(cx, |b, _| b.set_app("record", None));
                let runtime = bots_runtime().handle().clone();
                let runs: frontend_gpui::term_view::Runs = std::rc::Rc::new(move |key, _| {
                    (key == HERE).then(|| {
                        frontend_gpui::term::Run::Hosted(frontend_gpui::term::Hosted {
                            key: HERE.to_owned(),
                            name: client_core::terminal::this_name(),
                            endpoint: client_core::connection::Endpoint::Local,
                            identity: client_core::connection::Identity::default(),
                            runtime: runtime.clone(),
                            argv: None,
                            cwd: None,
                            attach: None,
                        })
                    })
                });
                let view = cx.new(|cx| frontend_gpui::term_view::TermView::new(runs, crate::APP_ID, cx));
                cx.subscribe(&view, |_, _, _: &frontend_gpui::term_view::TermViewEvent, cx| cx.notify()).detach();
                self.terminal = Some(view.clone());
                view
            }
        };
        let empty = view.read(cx).pane.read(cx).terms.is_empty();
        let me = window.window_handle();
        view.update(cx, |v, cx| v.open(empty.then(|| HERE.to_owned()), me, cx));
        cx.notify();
    }
}

impl PageHost for Record {
    fn page_lines(&self) -> &PageLines {
        match self.tabs.get(self.selected) {
            Some(Tab::Note(n)) => &n.lines,
            _ => &self.blank,
        }
    }

    fn page_lines_mut(&mut self) -> &mut PageLines {
        match self.tabs.get_mut(self.selected) {
            Some(Tab::Note(n)) => &mut n.lines,
            _ => &mut self.blank,
        }
    }

    fn written(&self, name: &str) -> bool {
        self.notebook().is_some_and(|n| {
            let page = resolve_page(name, &n.page_names());
            n.pages.get(&page).is_some_and(|t| !t.trim().is_empty())
        })
    }

    fn can_write(&self) -> bool {
        matches!(self.tabs.get(self.selected), Some(Tab::Note(_)))
    }

    /// The note in front's text kept in its notebook, saved a moment after.
    fn lines_changed(&mut self, cx: &mut Context<Self>) {
        let Some(Tab::Note(n)) = self.tabs.get(self.selected) else { return };
        let (page, text) = (n.page.clone(), n.lines.text());
        if let Some(book) = self.notebook_mut()
            && book.pages.get(&page) != Some(&text)
        {
            book.fresh = book.fresh && text.trim().is_empty();
            book.pages.insert(page, text);
            self.save_soon(cx);
        }
    }

    /// A [[page]] opens it (made if it isn't yet); a web address opens in the browser.
    fn follow(&mut self, to: client_core::markdown_page::LinkTo, cx: &mut Context<Self>) {
        use client_core::markdown_page::LinkTo;
        match to {
            LinkTo::Page(name) => {
                let page = match self.tabs.get(self.selected) {
                    Some(Tab::Note(n)) => {
                        let all = self.notebook().map(|b| b.page_names()).unwrap_or_default();
                        page_target(&n.page, &name, &all)
                    }
                    _ => name,
                };
                self.want_open = Some(page);
                cx.notify();
            }
            LinkTo::Uri(uri) if uri.contains("://") || uri.starts_with("mailto:") => cx.open_url(&uri),
            LinkTo::Uri(uri) => {
                self.want_open = Some(uri.trim_end_matches(".md").replace("%20", " "));
                cx.notify();
            }
            LinkTo::Ref(_) => {}
        }
    }
}

#[allow(dead_code)]
fn unused(_: ClickEvent, _: PathBuf) {}
