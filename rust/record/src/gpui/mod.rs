//! Record in GPUI: the same window as the gtk-rs one on client-core's notebooks: the window's
//! bar (the left bar's toggle, the host, the notebook open in its middle, ☰), the pages and the notebooks on the
//! left, what's open in tabs in the middle (a page of notes, a chat read), toasts as notifications. A page is drawn as
//! Markdown while it's read and is its plain text while it's typed in (gpui-component's editor colours text but can't
//! size or hide it: the gtk-rs page draws the markup on the caret's line only).

use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

use baude_theme::Theme;
use client_core::prefs::GeneralSettings as _;
use client_core::{
    copy::say,
    record::{
        BACKUP_EVERY_S, HOME, SAVE_MS, RIGHT_PAGES, TabTarget, backup_zip, book, hosted,
        export::{export_zip, zip_sizes},
        pages::{LINK_RE, page_target, resolve_page, short_page},
        short_dir,
        store::{Notebook, OpenChat, Store},
        time_ago,
        transcripts::{
            Reader as Records, Recent, Said, chat_text, citation_link, rename_chat, session_facts,
        },
    },
};
use frontend_gpui::{
    alert::{Alert, Kind as AlertKind},
    assets::Assets,
    chat_marks,
    page_editor,
    side_pages::{
        self as right_panel, Frame, PanelHost, Tab as PanelTab,
        files::FilesPage,
        git::{GitChat, GitPage, Link},
    },
    sidebar_tree as tree,
    skin::Skin,
    theme as gpui_theme,
    ui::Metrics,
};
use gpui::{
    App, AppContext, ClickEvent, Context, Entity, Hsla, Render, SharedString,
    Subscription, Window, WindowOptions, div, prelude::*,
    px,
};
use gpui_kit::press::OpensOnPress as _;
use gpui_kit::{
    ActiveTheme, Root, Selectable, Sizable, ThemeMode, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{ContextMenuExt, DropdownMenu, PopupMenu, PopupMenuItem},
    notification::Notification,
    text::TextView,
};

use crate::Launch;

mod edits;
mod proofing;
mod unexplained;
mod meta_panel;
mod pending;
mod comes_back;
#[cfg(feature = "snapshot")]
mod passage_scene;
#[cfg(feature = "snapshot")]
mod late_host_scene;
#[cfg(all(test, unix))]
mod reading_tests;
#[cfg(feature = "snapshot")]
mod typed_over_scene;
#[cfg(feature = "snapshot")]
mod unsent_scene;

pub fn run(launch: Launch) -> ExitCode {
    frontend_gpui::log_to_stderr();
    // (the theme: --theme's, else the one Settings → Theme picked (settings.json's, Baude's too: B-79's group))
    let theme_path = launch.theme.clone().or_else(|| {
        client_core::state::Settings::load_default().ok().and_then(|s| client_core::themes::picked_in(&s))
    });
    let package = match gpui_theme::load_at_start(theme_path.as_deref(), "record") {
        Ok(package) => package,
        Err(error) => {
            eprintln!("record: the theme: {error}");
            return ExitCode::FAILURE;
        }
    };
    frontend_gpui::app_window::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            if cfg!(windows) {
                frontend_gpui::notices::identify(&frontend_gpui::notices::RECORD, cx);
            }
            gpui_kit::init(cx);
            gpui_kit::motion::follow(cx);
            frontend_gpui::chat_find::bind_keys(cx);
            frontend_gpui::picture::init(cx);
            // (a chat's pictures from the web fetched, as Baude fetches them: only the web's own addresses)
            cx.set_http_client(frontend_gpui::http::Client::new());
            gpui_kit::text::set_web_image_filter(client_core::links::web_image_ok);
            frontend_gpui::markdown_style::colour_code();
            // (light or dark as the system has it, as Baude's window is (gpui_kit::init read it); --dark for a shot)
            let light = launch.snapshot.is_some() && launch.scene.iter().any(|s| s == "light");
            let mode = if light { ThemeMode::Light } else if launch.dark { ThemeMode::Dark } else { cx.theme().mode };
            // (text at Baude's size: the desktop's, every other size in proportion)
            let scale = frontend_gpui::theme::text_scale(&package);
            let package = std::rc::Rc::new(package);
            if let Err(error) = gpui_theme::apply_with_code_font(&package, mode, None, cx) {
                eprintln!("record: the theme {}: {error}", package.name);
            }
            let dress = frontend_gpui::scene::dress(&package, theme_path.as_deref(), cx);
            let bounds = frontend_gpui::app_window::place(launch.size, (1320., 860.), cx);
            let place = launch.kept.as_ref().map_or(gpui::WindowBounds::Windowed(bounds), |kept| {
                frontend_gpui::app_window::restored(&kept.place, bounds, cx)
            });
            let launch = launch.clone();
            let snapshot = launch.snapshot.clone();
            let hidden = frontend_gpui::snapshot::hidden(snapshot.is_some());
            // (a scene that only measures quits when it's done)
            #[cfg(feature = "snapshot")]
            let measures = frontend_gpui::opening_probe::chat(&launch.scene).is_some();
            // (opened once the app's running, as Multiplex's: an X11 window opened before that is never drawn)
            cx.spawn(async move |cx| {
                let opened = cx.open_window(
                    WindowOptions { window_bounds: Some(place), show: !hidden, focus: !hidden, ..frontend_gpui::app_window::options(bounds, Some(crate::APP_ID)) },
                    move |window, cx| {
                        #[cfg(feature = "snapshot")]
                        if launch.snapshot.is_some() && std::env::var("RECORD_ACT").as_deref()==Ok("page-check-wrap") {
                            gpui_kit::text::set_tables_unwrapped(true);
                        }
                        window.set_window_title("Record");
                        if !launch.dark && !light {
                            gpui_theme::follow_appearance(window);
                        }
                        let view = cx.new(|cx| {
                            link_hooks(window.window_handle().window_id(), cx.weak_entity(), cx);
                            picture_hooks(window.window_handle().window_id(), cx.weak_entity());
                            let mut me = Record::new(launch.clone(), dress.clone(), &package, window, cx);
                            me.scale = scale;
                            me.apply_sizes();
                            #[cfg(target_os = "macos")]
                            if !launch.still() {
                                let (weak, handle) = (cx.weak_entity(), window.window_handle());
                                let open = move |_, cx: &mut App| Record::meta_open_told(&weak, handle, cx);
                                // (its one window closed, it quits: a click then starts it again)
                                frontend_gpui::notices::join(&frontend_gpui::notices::RECORD, handle, open, |_, _| {}, cx);
                            }
                            me
                        });
                        cx.new(|cx| Root::new(view, window, cx))
                    },
                );
                match opened.await {
                    Ok(window) => {
                        #[cfg(feature = "snapshot")]
                        let snapshot = snapshot.filter(|_| !measures);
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

/// The left bar's width (the pages and the notebooks).
const SIDE_WIDTH: f32 = 200.;

/// A page of notes in a tab: its title, and its text in one box formatted as it's typed (frontend_gpui::page_editor,
/// as Baude's message boxes and the side panel's Memory page).
struct Note {
    page: String,
    title: Entity<InputState>,
    text: Entity<InputState>,
    /// The page as its box was given it, or as it's been typed since: its notebook's is another while a change from
    /// elsewhere hasn't reached the box.
    given: String,
    /// What the edits waiting on it would replace, marked on it (edits.rs).
    marks: page_editor::Marks,
    /// Its links to pages with nothing on them yet, drawn grey (P150-1).
    empty: frontend_gpui::page_looks::EmptyLinks,
}


/// Each Bot's notebook's pages as its host has them, by the notebook's id.
/// What this machine's records.json calls this machine, as the host picked.
const HERE_HOST: &str = "here";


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
    /// The compactions' summaries opened (Said::id's; its place's, if it has none).
    summaries: std::collections::BTreeSet<String>,
    unexplained: unexplained::Marks,
}

use client_core::record::meta::PageMark;

/// An exported file's size, as the file manager will say it.
fn size_said(n: usize) -> String {
    client_core::size::said(Some(n as f64), client_core::size::Bytes::Decimal)
}

fn page_tint(mark: &PageMark, cx: &App) -> gpui::Hsla {
    use frontend_gpui::theme::{number_or, token_or};
    let (key, fallback) = match mark {
        PageMark::Added => ("diff.added", cx.theme().success),
        PageMark::Edited => ("diff.edited", cx.theme().warning),
        PageMark::Moved => ("diff.moved", cx.theme().primary),
        PageMark::Removed(_) => ("diff.removed", cx.theme().danger),
    };
    token_or(key, fallback, cx).opacity(number_or("diff.mark-alpha", 0.22, cx))
}

enum Tab {
    /// A snapshot only. Never register it as an editable or persisted note.
    Deleted(String, String),
    Note(Note),
    Chat(Chat),
    /// ☰ → Ongoing Feedback: Baude's page (frontend_gpui::fixes_ui), in a tab of its own (B-70).
    Fixes,
    /// A file's code, from the Files page or Signal's names (P224-2).
    Code(CodeTab),
}

/// A file read in a tab: its path (its real one: the same file one tab) and its code view.
struct CodeTab {
    path: String,
    view: Entity<frontend_gpui::code_view::CodeView>,
}

pub struct Record {
    store: Store,
    current: Option<String>,
    tabs: Vec<Tab>,
    /// What scrolls a note's page (its box's caret and find brought into sight by it).
    note_scroll: gpui::ScrollHandle,
    zoom_anchor: Option<(Entity<InputState>, usize, gpui::Pixels, gpui::Pixels, u8)>,
    /// What scrolls a chat read, and the message a citation followed asks it to show (once it's drawn).
    chat_scroll: gpui::ScrollHandle,
    chat_place: frontend_gpui::reading_place::ReadingPlace,
    /// Find in the chat read, while its bar's open: over the chat it was opened in.
    chat_find: Option<(String, Entity<frontend_gpui::chat_find::ChatFind>)>,
    cited: Option<(String, String)>,
    project: Reading,
    catalogue_loading: Option<u64>,
    /// Recheck the transcript length every couple of seconds while the viewer is open.
    panel_probe: Option<u64>,
    selected: usize,
    side: bool,
    dress: frontend_gpui::scene::Dress,
    backdrop: Option<frontend_gpui::scene::Backdrop>,
    frame: Option<std::sync::Arc<gpui::RenderImage>>,
    saving: bool,
    zipping: bool,
    titled: String,
    proofing: proofing::Proofing,
    _subscriptions: Vec<Subscription>,
    /// ☰ → Terminal (frontend_gpui::term_view, Baude's): terminals run by this machine's host process.
    terminal: Option<Entity<frontend_gpui::term_view::TermView>>,
    /// The notes open to be set again from their notebook (changed elsewhere), at the next draw (it wants the window).
    reread: bool,
    /// The text's size, as Baude's window has it (frontend_gpui::theme::body_size), and the other sizes' scale.
    body: f32,
    scale: f32,
    /// The text's size before Settings' Size group (Text Scale, Global Scale) is taken in, and Baude's settings.json
    /// those are kept in, shared with Baude (B-76).
    base_metrics: Metrics,
    settings: Option<client_core::state::SettingsFile>,
    /// Settings open (drawn over the window, as Baude's), and its export rows (all notebooks, title, size once it's
    /// worked out).
    settings_open: bool,
    /// A picture opened large over the window.
    large: Option<frontend_gpui::large_view::Lightbox>,
    /// The menu scene's ☰ menu, drawn open under its button for a shot of it.
    scene_menu: Option<Entity<PopupMenu>>,
    /// ☰ open (Baude's ☰'s rows: frontend_gpui::menu_ui), when it was shut last (a press on ☰ that shut it doesn't
    /// open it again), its open drop-down (a split row's host list) and its usage row's read.
    menu_open: bool,
    menu_shut: Option<std::time::Instant>,
    /// ☰'s Changelog or Mesh over the window (frontend_gpui::app_dialogs_ui's, Baude's own: C-780).
    app_dialog: Option<AppDialog>,
    /// What's kept of the hosts' restarts shown.
    restarts: frontend_gpui::app_dialogs_ui::Restarts,
    /// Maximise the Chat: the left bar and the right panel as they were before (None: not maximised).
    maximised: Option<(bool, bool)>,
    /// A page's title being typed: the page, and what's typed (its left bar row and tab show it till it's kept).
    title_live: Option<(String, String)>,
    menu_drop: Option<String>,
    menu_usage: Option<(client_core::main_menu::UsageTarget, client_core::main_menu::UsageRow, std::time::Instant)>,
    /// Where a context:… scene's menu is drawn (left, top; a negative top: from the foot).
    scene_at: Option<(f32, f32)>,
    /// The window's toasts set to come over its bottom (once its Root's there).
    toasts_placed: bool,
    /// A file to show in a code tab (and its line) as the window's next drawn: the Files page's or Signal's, which ask
    /// without the window it needs.
    code_wanted: Option<(String, Option<usize>)>,
    /// @'s list over the page being written (frontend_gpui::ref_list), the page it's on, and the box as it was last
    /// seen (its text, its caret), to tell what's just been typed.
    at_list: Option<frontend_gpui::ref_list::AtList>,
    at_page: Option<String>,
    at_last: Option<(String, usize)>,
    /// Signal for the chat read in the tab shown (frontend_gpui::signal_ui, Baude's: B-48): its page's state.
    signal: frontend_gpui::signal_ui::State,
    /// #'s list's names: the folder of the chat read's GitHub issues and pull requests (its catalogue's), and the folder
    /// they're being asked for (asked once a # asks).
    issues: Option<(String, Vec<client_core::ref_search::RefItem>)>,
    issues_asked: Option<String>,
    /// A name's card, the pointer over its @name in the page (where it points), and which hover it's for (a later one
    /// or a going-off taking it).
    name_card: Option<(client_core::ref_search::RefItem, gpui::Point<gpui::Pixels>)>,
    /// Settings' open drop-down, installed themes and the theme Record started with.
    settings_list: Option<String>,
    themes: Option<client_core::wire::types::ThemesReply>,
    #[cfg(target_os = "linux")]
    window_logo: frontend_gpui::accent::WindowLogo,
    started_theme: Option<String>,
    /// Settings → Meta's model palette's search (frontend_gpui::model_palette, Baude's).
    model_search: Entity<InputState>,
    /// Settings' host pages (frontend_gpui::host_pages, Baude's): the page shown and each page's state; and whether
    /// its second's tick (Telemetry's reads again) is going.
    host_pages: frontend_gpui::host_pages::HostPages,
    settings_ticking: bool,
    /// ⌘K open (frontend_gpui::palette, Baude's).
    palette: Option<frontend_gpui::palette::Palette>,
    card_epoch: u64,
    /// Send Feedback (Baude's own dialog: frontend_gpui::feedback_ui): its state, which of its dialogs is shown, and the
    /// window its toasts go to (B-69).
    feedback: frontend_gpui::feedback_ui::FeedbackState,
    /// ☰ → Ongoing Feedback's page, Baude's (its tab: Tab::Fixes).
    fixes: frontend_gpui::fixes_ui::FixesPage,
    /// ☰ → Kubernetes and Databases: Baude's views over the window (frontend_gpui::resources, B-67), on this machine's
    /// host; Baude's settings they keep (settings.json's contexts, filters, folds), as it reads them; the host list's
    /// search their lists use.
    res_views: frontend_gpui::resources::ResViews,
    res_settings: client_core::state::Settings,
    host_search: Entity<gpui_kit::input::InputState>,
    feedback_shown: Option<frontend_gpui::feedback_ui::Shown>,
    handle: Option<gpui::AnyWindowHandle>,
    /// Drawn for a picture: nothing said on the desktop.
    still: bool,
    export_rows: Vec<(bool, String, Option<String>)>,
    /// The host picked's notebooks (client_core::record::hosted::Books): this machine's Bots' docs, or another host's
    /// notebooks and its Bots' docs, with what each host last had and the writes on their way.
    hosted: hosted::Books,
    /// Hosts left with what was written in them not yet sent: sent on with each save till it's all taken.
    parked: Vec<hosted::Books>,
    pending_writer: pending::Writer,
    reviewed_draft: Option<(String, String, String, Option<String>)>,
    flushed: bool,
    /// record.sock, as long as this is the Record running here.
    listener: Option<client_core::lines::Server>,
    /// The writes come back: (host, notebook, what it now is there, taken), taken in by writes_back.
    wake_writer: tokio::sync::mpsc::UnboundedSender<()>,
    wrote_tx: std::sync::mpsc::Sender<hosted::Progress>,
    wrote_rx: std::sync::mpsc::Receiver<hosted::Progress>,
    /// The Bots as Baude's left bar has them: each under the Bot that started it.
    drawer: hosted::Drawer<std::sync::Arc<gpui::RenderImage>>,
    /// Every host the app knows, reached as Baude reaches them (client_core::network, read-only: Baude keeps its list):
    /// the dropdown's hosts, each one's notebooks and Bots' docs through it.
    network: client_core::network::Network,
    /// A link right-clicked: its menu.
    link_menu: Option<gpui_kit::menu::MenuAt>,
    /// The host picked's notebooks read at least once since it was picked; its first notebook to be opened once they
    /// are (picked from the dropdown), and now (they're in).
    read_once: bool,
    /// A read of the host's notebooks on its way (one at a time).
    reading: bool,
    open_first: bool,
    pending_notebook: Option<String>,
    /// What a restart kept of the window, till its notebook's shown.
    coming_back: Option<client_core::record::kept_window::KeptWindow>,
    /// How far down the page and the chat it shows were scrolled, till they're laid out, and until when.
    scroll_back: Option<(f32, f32, std::time::Instant)>,
    want_first: bool,
    /// Why the Bots' docs couldn't be read, if they couldn't.
    hosted_error: Option<String>,
    /// The hosts whose last write failed, said once (a toast while nothing failed before it), not again
    /// with each retry, until one goes through.
    /// (each host's notebooks whose write it refused: said as the first goes in, not while any's still refused)
    save_failed: std::collections::BTreeMap<String, std::collections::BTreeSet<String>>,
    /// What the scenes ask (edit:LINE: the note in front written in at that line).
    scene: Vec<String>,
    /// The window's own focus, held while nothing in it has one (a page or a tab clicked): its keys (⌘W, ⌘N…) come
    /// to it only along the focused element's path.
    focus: gpui::FocusHandle,
    /// The dialog on top's, and what had the keys as each opened.
    dialog_focus: gpui::FocusHandle,
    dialog_keys: frontend_gpui::prefs_kit::DialogKeys,
    drawn_focus: frontend_gpui::prefs_kit::DrawnFocus,
    /// The right panel (as Baude's side panel): its place in the window (340 wide at the
    /// start, slid open and shut, its rule dragged), whether it's open, the page shown, its pages (Baude's own views,
    /// on the folder of the chat read beside the notes), the theme's skin and Baude's sizes it's drawn with.
    right: Frame,
    right_open: bool,
    right_page: usize,
    files: Entity<FilesPage>,
    git: Entity<GitPage>,
    skin: std::rc::Rc<Skin>,
    metrics: Metrics,
    /// Meta, the right panel's first page: your conversation with it (meta_panel).
    meta: meta_panel::MetaPanel,
    /// The edits waiting on the open notebook's pages (proposed by Meta, a Bot, an agent), as its host has them.
    edits: Vec<client_core::wire::types::Edit>,
    review_at: Option<String>,
    /// The edits accepted or rejected here, not listed again till their host no longer lists them as waiting.
    decided: std::collections::HashSet<String>,
}

use client_core::record::reading::{Loaded, Reading};

impl Tab {
    fn target(&self) -> TabTarget<gpui::EntityId> {
        match self {
            Tab::Note(n) => TabTarget::Note(n.text.entity_id()),
            Tab::Chat(c) => TabTarget::Chat(c.chat.path.clone()),
            Tab::Code(c) => TabTarget::Code(c.view.entity_id()),
            Tab::Deleted(page, _) => TabTarget::Deleted(page.clone()),
            Tab::Fixes => TabTarget::Feedback,
        }
    }
}

/// The right panel's width as the window opens.
const RIGHT_WIDTH: f32 = 340.;

impl PanelHost for Record {
    fn panel(&mut self) -> (&mut Frame, &mut bool) {
        (&mut self.right, &mut self.right_open)
    }
}

/// The Git page's requests, to this machine's host process (the one Record reaches), over one connection kept while it
/// lasts.
fn git_link() -> Link {
    let kept: std::sync::Arc<tokio::sync::Mutex<Option<client_core::connection::Connection>>> = Default::default();
    std::rc::Rc::new(move |_host, request| {
        let kept = kept.clone();
        let task = bots_runtime().spawn(async move {
            use client_core::{connection::{Connection, Endpoint, Identity}, side_panel::git::GitReply};
            let mut kept = kept.lock().await;
            if kept.as_ref().is_none_or(|c| c.disconnected.borrow().is_some()) {
                let identity = Identity { client: "record".into(), ..Identity::default() };
                match Connection::connect(&Endpoint::Local, &identity).await {
                    Ok(connection) => *kept = Some(connection),
                    Err(error) => return GitReply::Error(client_core::host_ask::conn_error(error)),
                }
            }
            let client = kept.as_ref().map(|c| c.client.clone()).unwrap();
            drop(kept);
            tokio::time::timeout(Duration::from_secs(60), request.send(&client))
                .await
                .unwrap_or_else(|_| GitReply::Error(say("host_status.no_answer", &[])))
        });
        Box::pin(async move {
            task.await
                .unwrap_or_else(|e| client_core::side_panel::git::GitReply::Error(e.to_string()))
        })
    })
}

impl Record {
    fn new(
        launch: Launch,
        dress: frontend_gpui::scene::Dress,
        package: &Theme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let store = Store::open();
        let (mut pending_writer, restored) = pending::Writer::open(Self::pending_path());
        let (mut parked, unreadable) = match restored {
            Ok((books, aside)) => (books, aside.map(|p| say("hosts.pending_bad", &[("file", p.display().to_string().into())]))),
            Err(error) => (vec![], pending_writer.warn_once(Some(error.to_string())).map(|why| say("hosts.pending_failed", &[("why", why.into())]))),
        };
        let recovering = !parked.is_empty();
        let hosted = parked.iter().position(|b| b.key == store.host)
            .map(|at| parked.remove(at)).unwrap_or_else(|| hosted::Books::new(&store.host));
        let settings = client_core::state::SettingsFile::open_default().ok();
        let res_settings = settings.as_ref().map(|f| f.current()).unwrap_or_default();
        let icons: Vec<gpui::SharedString> = std::iter::once(meta_panel::tab().icon)
            .chain(RIGHT_PAGES.iter().map(|p| right_panel::tab(*p).icon))
            .collect();
        let (wake_writer, mut wake) = tokio::sync::mpsc::unbounded_channel();
        cx.spawn(async move |this, cx| {
            while wake.recv().await.is_some() {
                if this.update(cx, |this, cx| this.writes_back(cx)).is_err() { break; }
            }
        }).detach();
        let (wrote_tx, wrote_rx) = std::sync::mpsc::channel();
        let mut me = Self {
            store,
            current: None,
            tabs: Vec::new(),
            note_scroll: gpui::ScrollHandle::new(),
            zoom_anchor: None,
            chat_scroll: gpui::ScrollHandle::new(),
            chat_place: Default::default(),
            chat_find: None,
            cited: None,
            project: Reading::default(),
            catalogue_loading: None,
            panel_probe: None,
            selected: 0,
            side: true,
            dress,
            backdrop: None,
            frame: None,
            saving: false,
            zipping: false,
            titled: String::new(),
            proofing: Default::default(),
            _subscriptions: Vec::new(),
            terminal: None,
            reread: false,
            body: 12.,
            scale: 1.,
            base_metrics: Metrics::of(package),
            settings,
            settings_open: false,
            large: None,
            scene_menu: None,
            menu_open: false,
            menu_shut: None,
            app_dialog: None,
            restarts: Default::default(),
            maximised: None,
            title_live: None,
            menu_drop: None,
            menu_usage: None,
            scene_at: None,
            toasts_placed: false,
            code_wanted: None,
            at_list: None,
            at_page: None,
            at_last: None,
            signal: Default::default(),
            issues: None,
            issues_asked: None,
            name_card: None,
            settings_list: None,
            themes: None,
            #[cfg(target_os = "linux")]
            window_logo: Default::default(),
            started_theme: None,
            host_pages: Default::default(),
            settings_ticking: false,
            palette: None,
            model_search: {
                let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("model_picker.search", &[])));
                cx.subscribe_in(&search, window, |_, _, event, _, cx| {
                    if matches!(event, gpui_kit::input::InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
                search
            },
            card_epoch: 0,
            feedback: Default::default(),
            fixes: Default::default(),
            link_menu: None,
            res_views: Default::default(),
            res_settings,
            host_search: frontend_gpui::host_list::search(window, cx),
            feedback_shown: None,
            handle: Some(window.window_handle()),
            still: launch.still(),
            export_rows: Vec::new(),
            hosted,
            parked,
            pending_writer,
            reviewed_draft: None,
            flushed: false,
            listener: None,
            wake_writer,
            wrote_tx,
            wrote_rx,
            drawer: Default::default(),
            network: {
                let _inside = bots_runtime().enter();
                client_core::network::Network::start(client_core::network::NetworkOptions {
                    readonly: true,
                    identity: client_core::connection::Identity { client: "record".into(), ..Default::default() },
                    ..Default::default()
                })
                .unwrap_or_else(|_| client_core::network::Network::in_browser(Default::default()))
            },
            read_once: false,
            reading: false,
            open_first: false,
            pending_notebook: None,
            coming_back: None,
            scroll_back: None,
            want_first: false,
            hosted_error: None,
            save_failed: Default::default(),
            scene: launch.scene.clone(),
            focus: cx.focus_handle(),
            dialog_focus: cx.focus_handle(),
            dialog_keys: Default::default(),
            drawn_focus: Default::default(),
            right: Frame::opening_at(RIGHT_WIDTH),
            // (open as the window opens; right-shut: a scene's shut)
            right_open: !launch.scene.iter().any(|s| s == "right-shut"),
            // (right:git: the panel on Git)
            right_page: launch
                .scene
                .iter()
                .find_map(|s| s.strip_prefix("right:"))
                .map(client_core::record::right_index)
                .unwrap_or(0),
            files: cx.new(|_| FilesPage::new(false).with_code()),
            git: cx.new(|_| GitPage::new(git_link(), None)),
            skin: std::rc::Rc::new(Skin::new(package, &icons)),
            metrics: Metrics::of(package),
            meta: meta_panel::MetaPanel::new(window, cx),
            edits: Vec::new(),
            review_at: None,
            decided: Default::default(),
        };
        me.meta_connect(window, cx);
        // (settings.json followed, Baude's: the accent applied as it's picked (cross-faded, as Baude's), the theme
        // Record started with kept, for Theme's row to say a new one's from the next start)
        me.started_theme = me.res_settings.theme().map(str::to_owned);
        frontend_gpui::accent::apply_with_logo("record", me.res_settings.accent(), cx);
        if let Some(file) = me.settings.as_ref() {
            let mut changes = file.subscribe();
            cx.spawn(async move |this, cx| {
                while changes.changed().await.is_ok() {
                    let settings = changes.borrow_and_update().clone();
                    if this
                        .update(cx, |this, cx| {
                            this.res_settings = settings;
                            this.apply_sizes();
                            frontend_gpui::accent::apply_with_logo("record", this.res_settings.accent(), cx);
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
        me.watch_edits(cx);
        if let Some(text) = unreadable {
            window.defer(cx, move |w, cx| w.push_notification(toast_of(text), cx));
        }
        if recovering {
            for b in std::iter::once(&me.hosted).chain(&me.parked).filter(|b| b.unsent()) {
                let bots = me.store.showing_bots(!hosted::drawer_bots(&b.books, &me.drawer.rows).is_empty());
                let drawn = me.side && me.hosted.key == b.key && me.store.drawer_mark_visible(me.read_once, bots);
                let marked = |id: &str| drawn && me.drawer.lists(id, bots, me.here());
                let Some(text) = b.launch_notice(&me.host_name(&b.key), marked) else { continue };
                window.defer(cx, move |w, cx| w.push_notification(toast_of(text), cx));
            }
        }
        cx.on_app_quit(|this, _| {
            this.finish_saves();
            async {}
        }).detach();
        cx.on_release(|this, _| this.finish_saves()).detach();
        if let Some(previous) = launch.previous_build.clone() {
            #[cfg(feature = "snapshot")]
            let snapshot = launch.snapshot.is_some();
            let notice = cx.background_executor().spawn(async move {
                client_core::app_update::build_info(client_core::app_update::this_app()).restarted_notice("Record", &previous)
            });
            cx.spawn_in(window, async move |this, cx| {
                if let Some(text) = notice.await {
                    // Hold the toast until it will still be visible on the snapshot's sixth second.
                    #[cfg(feature = "snapshot")]
                    if snapshot {
                        cx.background_executor().timer(Duration::from_secs(3)).await;
                    }
                    let _ = this.update_in(cx, |this, window, cx| this.toast(text, window, cx));
                }
            })
            .detach();
        }
        // (said to Meta once this machine's host is reached)
        // (feedback: Send Feedback… opened once the window's up, for a shot of it)
        if launch.scene.iter().any(|s| s == "feedback") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                let _ = this.update_in(cx, |this, window, cx| frontend_gpui::feedback_ui::open(this, window, cx));
            })
            .detach();
        }
        // (code:PATH|LINE (|LINE again for a second file: code:A|10,B|20): files' code in tabs, as the Files page opens
        // them, for a shot of them)
        if let Some(files) = launch.scene.iter().find_map(|s| s.strip_prefix("code:")).map(str::to_owned) {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1200)).await;
                for one in files.split(',') {
                    let (path, line) = one.split_once('|').map_or((one, None), |(p, l)| (p, l.parse().ok()));
                    let (path, line) = (path.to_owned(), line);
                    let _ = this.update_in(cx, |this, window, cx| {
                        if !this.show_code(&path, line, window, cx) {
                            eprintln!("record: code:{path}: not one to read here");
                        }
                    });
                }
            })
            .detach();
        }
        // (kubernetes, databases: ☰'s view opened once the window's up, for a shot of it)
        for (scene, action) in [("kubernetes", client_core::main_menu::Action::Kubernetes), ("databases", client_core::main_menu::Action::Databases)] {
            if launch.scene.iter().any(|s| s == scene) {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                    let _ = this.update_in(cx, |this, window, cx| this.open_resources(action, window, cx));
                })
                .detach();
            }
        }
        // (copy-link: ☰ → Copy Link to This Page (⌘⇧L) once the window's up, for a shot of what it says)
        // (late enough that its toast's still up when the shot's taken, about 6 s in)
        if launch.scene.iter().any(|s| s == "copy-link") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(3500)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    let at = this.selected;
                    this.copy_link(at, window, cx)
                });
            })
            .detach();
        }
        // (ref:NAME: an @name clicked in a page (open_ref), for a shot of where it goes or the toast saying it's not found;
        // save-failed:HOST|WHY: a write HOST refused come back, for a shot of its toast)
        if let Some(name) = launch.scene.iter().find_map(|s| s.strip_prefix("ref:")).map(str::to_owned) {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(3500)).await;
                let _ = this.update_in(cx, |this, window, cx| this.open_ref(&name, window, cx));
            })
            .detach();
        }
        if let Some((host, why)) = launch.scene.iter().find_map(|s| s.strip_prefix("save-failed:")?.split_once('|')) {
            let (back, host, why) = (me.wrote_tx.clone(), host.to_owned(), why.to_owned());
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(3000)).await;
                let _ = back.send(hosted::Progress::Finished((host, String::new(), None, Err(hosted::Failure::Connection(why)), vec![])));
            })
            .detach();
        }
        // (ask:rename, ask:delete, ask:new-page: the notebook's or a page's small question asked once the window's up)
        if let Some(ask) = launch.scene.iter().find_map(|s| s.strip_prefix("ask:")).map(str::to_owned) {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let _ = this.update_in(cx, |this, window, cx| match ask.as_str() {
                    "delete" => this.ask_delete(window, cx),
                    "new-page" => this.ask_new_page(None, window, cx),
                    // (+ beside Notebooks: a notebook made and named at once (B-85))
                    "new" => this.new_notebook(window, cx),
                    // (a page's menu's New Page… under it (B-87), and Delete… (B-88))
                    other if other.starts_with("new-page:") => this.ask_new_page(Some(other["new-page:".len()..].to_owned()), window, cx),
                    other if other.starts_with("delete-page:") => this.ask_delete_page(other["delete-page:".len()..].to_owned(), window, cx),
                    _ => this.ask_rename(&say("common.rename", &[]), &say("common.rename", &[]), window, cx),
                });
            })
            .detach();
        }
        // (export: Export Notebook… asked once the window's up, for a shot of its dialog)
        // (open-chat: ☰ → Open a Chat… opened once the window's up, for a shot of its dialog)
        if launch.scene.iter().any(|s| s == "open-chat") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let _ = this.update_in(cx, |this, window, cx| this.choose_chat(window, cx));
            })
            .detach();
        }
        if launch.scene.iter().any(|s| s == "export") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let _ = this.update_in(cx, |this, window, cx| this.ask_export(false, window, cx));
            })
            .detach();
        }
        // (fixes: ☰ → Ongoing Feedback opened once the window's up, for a shot of it)
        if launch.scene.iter().any(|s| s == "fixes") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                let _ = this.update_in(cx, |this, _, cx| this.open_fixes(cx));
            })
            .detach();
        }
        // (settings: Record's Settings opened once the window's up, for a shot of it)
        if launch.scene.iter().any(|s| s == "settings") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
                let _ = this.update_in(cx, |this, window, cx| this.settings(window, cx));
            })
            .detach();
        }
        #[cfg(feature = "snapshot")]
        if launch.scene.iter().any(|s| s == "meta-edits") {
            me.sample_edits();
        }
        #[cfg(feature = "snapshot")]
        if launch.scene.iter().any(|s| s == "meta-changes") {
            me.sample_changes();
        }
        let steps: Vec<String> = launch.scene.iter().filter(|s| ["meta:", "meta-revert:", "meta-find:", "meta-summary:", "meta-behind:"].iter().any(|p| s.starts_with(p))).cloned().collect();
        if !steps.is_empty() {
            me.meta_scene(steps, window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(chat) = frontend_gpui::opening_probe::chat(&launch.scene) {
            me.meta_open_scene(chat, true, window, cx);
        }
        // (meta-back:CHAT, or CHAT@UUID:ROWS: that conversation in Meta come back to, for a shot of it; read that many rows
        // from that message of yours)
        #[cfg(feature = "snapshot")]
        if let Some(chat) = launch.scene.iter().find_map(|s| s.strip_prefix("meta-back:")) {
            let (chat, at) = chat.split_once('@').map_or((chat, None), |(chat, at)| (chat, Some(at)));
            me.meta_read_at_scene(at);
            me.meta_open_scene(chat.to_owned(), false, window, cx);
        }
        // (meta-tool:NAME:JSON, each in turn: Meta's tool run as its call is, once the notebook's open)
        #[cfg(feature = "snapshot")]
        for (i, call) in launch.scene.iter().filter_map(|s| s.strip_prefix("meta-tool:")).enumerate() {
            let (tool, args) = call.split_once(':').unwrap_or((call, "{}"));
            let (tool, args) = (tool.to_owned(), args.to_owned());
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500 + 300 * i as u64)).await;
                let _ = this.update_in(cx, |this, window, cx| this.meta_tool_scene(&tool, &args, window, cx));
            })
            .detach();
        }
        // (meta-draft:TEXT: TEXT in Meta's box, not sent)
        if let Some(text) = launch.scene.iter().find_map(|s| s.strip_prefix("meta-draft:")) {
            let text = text.replace("\\n", "\n");
            me.right_open = true;
            me.right_page = 0;
            me.meta.input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        // (changelog, mesh: ☰'s dialogs, Baude's (Mesh once the network knows its hosts); maximise: Maximise the Chat:
        // C-780)
        for ask in ["changelog", "mesh", "maximise"] {
            if launch.scene.iter().any(|s| s == ask) {
                cx.spawn_in(window, async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                    let _ = this.update_in(cx, |this, _, cx| match ask {
                        "changelog" => frontend_gpui::app_dialogs_ui::AppDialogsHost::ad_open_changelog(this, None, cx),
                        "mesh" => {
                            this.open_mesh(cx);
                        }
                        _ => this.toggle_maximised(cx),
                    });
                })
                .detach();
            }
        }
        // (docker: ☰ → Docker opened on this machine's host, once the network knows it: C-781)
        if launch.scene.iter().any(|s| s == "docker") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(std::time::Duration::from_millis(1500)).await;
                let _ = this.update_in(cx, |this, window, cx| {
                    frontend_gpui::menu_ui::MenuHost::menu_open_view(this, client_core::main_menu::Action::Docker, None, window, cx)
                });
            })
            .detach();
        }
        // (terminal[:TEXT]: ☰ → Terminal opened, TEXT typed with Enter)
        if let Some(text) = launch.scene.iter().find_map(|s| if s == "terminal" { Some("") } else { s.strip_prefix("terminal:") }) {
            me.open_terminal(None, window, cx);
            if let Some(term) = me.terminal.as_ref().and_then(|v| v.read(cx).pane.read(cx).current())
                && !text.is_empty()
            {
                let _ = term.update(cx, |t, _| t.type_bytes(format!("{text}\r").as_bytes()));
            }
        }
        if let Some(path) = me.dress.scene.clone() {
            let (backdrop, mut frames) = frontend_gpui::scene::start(path);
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
        let open = me
            .store
            .open
            .clone()
            .filter(|id| me.store.find(id).is_some());
        let first = me.store.notebooks.first().map(|n| n.id.clone());
        if let Some(name) = launch.notebook.clone() {
            me.request_notebook(launch.host.as_deref(), name, window, cx);
        } else if let Some(id) = open.or(first).filter(|_| me.here()) {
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
        if let Some(kept) = launch.kept.clone() {
            me.come_back(kept, window, cx);
        }
        me.remember_reading(cx);
        me.listen(window, cx);
        // (RECORD_ACT: one of the window's actions (the gtk-rs window's names) done a moment after it's up, for the
        // screenshot drivers)
        if let Ok(act) = std::env::var("RECORD_ACT") {
            cx.spawn_in(window, async move |this, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = this.update_in(cx, |this, window, cx| match act.as_str() {
                    #[cfg(feature = "snapshot")]
                    action if action.starts_with("proof-") => this.proof_scene(action[6..].into(),window,cx),
                    #[cfg(feature = "snapshot")]
                    "late-host" => this.late_host_scene(window,cx),
                    #[cfg(feature = "snapshot")]
                    act if act.starts_with("typed-over:") => this.typed_over_scene(act["typed-over:".len()..].to_owned(), window, cx),
                    #[cfg(feature = "snapshot")]
                    act if act.starts_with("unsent:") => this.unsent_scene(act["unsent:".len()..].to_owned(), window, cx),
                    #[cfg(feature = "snapshot")]
                    "page-decisions" => this.decision_scene(window, cx),
                    #[cfg(feature = "snapshot")]
                    action if action.starts_with("page-check-") => this.page_check(action[11..].to_string(), window, cx),
                    #[cfg(feature = "snapshot")]
                    act if act.starts_with("unexplained") => this.unexplained_scene(act.strip_prefix("unexplained:").map(str::to_owned), cx),
                    // (summary:PX: the chat's compaction's summary opened, the chat scrolled PX past its mark)
                    #[cfg(feature = "snapshot")]
                    act if act.starts_with("summary:") => {
                        let past = act["summary:".len()..].parse().unwrap_or(0.);
                        let Some(Tab::Chat(c)) = this.tabs.get_mut(this.selected) else { return };
                        let Some((i, key)) = c.records.items.iter().enumerate().find_map(|(i, it)| matches!(it, Said::Compact { .. }).then(|| (i, summary_key(it, i)))) else { return };
                        c.summaries.insert(key);
                        cx.notify();
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(Duration::from_millis(500)).await;
                            let _ = this.update(cx, |this, cx| {
                                let Some(at) = this.chat_scroll.bounds_for_item(i) else { return };
                                let top = this.chat_scroll.bounds().top() + this.chat_scroll.offset().y;
                                this.chat_scroll.set_offset(gpui::point(px(0.), -(at.top() - top + px(past))));
                                cx.notify();
                            });
                        }).detach();
                    }
                    #[cfg(feature = "snapshot")]
                    action if action.starts_with("passages:") => this.passage_scene(action[9..].to_owned(), window, cx),
                    "settings" => this.settings(window, cx),
                    // (restart[:PROGRAM]: ☰ → Restart Record, onto that program)
                    act if act == "restart" || act.starts_with("restart:") => {
                        this.restart_onto(act.strip_prefix("restart:").map(PathBuf::from), window, cx);
                    }
                    // (as ☰ → Restart Daemon asks it, its toast up; the host reached and its terminal open first)
                    "restart-daemon" => {
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(3)).await;
                            let _ = this.update(cx, |this, cx| frontend_gpui::app_dialogs_ui::restart_daemon(this, cx));
                        })
                        .detach();
                    }
                    // (group-editor: Settings → Access, then a new host group's editor once its host's answered)
                    "group-editor" => {
                        use frontend_gpui::host_pages::HostPagesOps as _;
                        this.settings(window, cx);
                        this.host_pages.go_to(frontend_gpui::host_pages::Page::Access);
                        this.page_shown(window, cx);
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            let _ = this.update_in(cx, |this, window, cx| {
                                if let Some(host) = this.host_pages.access_listed.first().cloned() {
                                    this.edit_group(&host, None, window, cx);
                                }
                            });
                        })
                        .detach();
                    }
                    // (add-subscription, add-account[:PROVIDER]: Settings → Subscriptions, then Add Subscription, or its
                    // account form, the provider's (claude unless given), once the host's answered)
                    act if act == "add-subscription" || act.starts_with("add-account") => {
                        use frontend_gpui::host_pages::{FormKind, HostPagesOps as _, Page, SubDialog};
                        this.settings(window, cx);
                        this.host_pages.go_to(Page::Subscriptions);
                        this.page_shown(window, cx);
                        let provider = act.strip_prefix("add-account").map(|p| p.trim_start_matches(':').to_owned());
                        cx.spawn_in(window, async move |this, cx| {
                            cx.background_executor().timer(Duration::from_secs(2)).await;
                            let _ = this.update_in(cx, |this, window, cx| match provider {
                                None => this.sub_open(SubDialog::AddKind { host: 0 }, cx),
                                Some(p) => {
                                    let host = this.picked_host();
                                    let p = if p.is_empty() { "claude".to_owned() } else { p };
                                    this.account_form(&host, FormKind::Add, &p, None, window, cx);
                                }
                            });
                        })
                        .detach();
                    }
                    // (find:WORDS: the chat read's find bar open, the words in it)
                    act if act.starts_with("find:") => {
                        if let Some(find) = this.find_in_chat(window, cx) {
                            find.update(cx, |find, cx| find.look_for(&act["find:".len()..], window, cx));
                        }
                    }
                    // (palette[:WORDS]: ⌘K open, the words typed in its search)
                    act if act == "palette" || act.starts_with("palette:") => {
                        let words = act.strip_prefix("palette:").unwrap_or_default().to_owned();
                        frontend_gpui::palette::PaletteOps::open_palette(this, &words, window, cx);
                    }
                    // (settings:PAGE: Settings opened on one of its host pages)
                    page if page.starts_with("settings:") => {
                        use frontend_gpui::host_pages::HostPagesOps as _;
                        this.settings(window, cx);
                        this.host_pages.go_to(frontend_gpui::host_pages::Page::of(&page["settings:".len()..]));
                        this.page_shown(window, cx);
                        cx.notify();
                    }
                    // (Settings → Meta's Model opened: the model palette, Baude's)
                    "meta-model" => {
                        this.settings(window, cx);
                        this.settings_list = Some("meta-model".to_owned());
                        cx.notify();
                    }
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
        // (the host picked's notebooks: as soon as it's reached, and again every 20 s, as its Bots write)
        me.open_first = !me.here() || me.pending_notebook.is_some();
        cx.spawn(async move |this, cx| {
            let mut tick = 0u32;
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                tick += 1;
                let go = this.update(cx, |this, cx| {
                    this.writes_back(cx);
                    if tick % 2 == 0 && this.right_open && this.right_page != 0 {
                        this.check_panel_folder(cx);
                    }
                    // (what failed sent again; a host out of reach tried again every 5 s, not each second)
                    if tick % 5 == 0 {
                        this.save_hosted();
                    }
                    if (!this.read_once && (this.hosted_error.is_none() || tick % 5 == 0)) || tick % 20 == 0 {
                        this.read_host(cx);
                    }
                    // (the dropdown's hosts as they are now: one come or gone)
                    if tick % 5 == 0 {
                        cx.notify();
                    }
                });
                if go.is_err() {
                    break;
                }
            }
        })
        .detach();
        me
    }

    fn notebook(&self) -> Option<&Notebook> {
        let id = self.current.as_deref()?;
        self.hosted.find(id).or_else(|| self.here().then(|| self.store.find(id)).flatten())
    }

    fn notebook_mut(&mut self) -> Option<&mut Notebook> {
        let id = self.current.clone()?;
        if self.hosted.has(&id) {
            return self.hosted.find_mut(&id);
        }
        if self.here() { self.store.find_mut(&id) } else { None }
    }

    /// Whether the host picked is this machine (its notebooks records.json's; only its Bots' docs from its host).
    fn here(&self) -> bool {
        self.store.host == HERE_HOST
    }


    /// The host picked's connection and chats (this machine's own host process for its Bots' docs), from the network.
    fn host_link(&self) -> Option<(client_core::connection::Client, Vec<client_core::wire::types::Session>)> {
        let here = self.here();
        let key = self.store.host.clone();
        self.network.read(|app| {
            let remote = if here {
                app.hosts.remotes.values().find(|r| r.mine())
            } else {
                app.hosts.remotes.get(&key)
            }?;
            Some((remote.client.clone()?, remote.chats.clone()))
        })
    }

    /// The hosts the dropdown lists: this machine, then every other the network knows (not a
    /// phone: it keeps none), by name; (key, name, reachable).
    fn note_hosts(&self) -> Vec<(String, String, bool)> {
        let mut out = vec![(HERE_HOST.to_owned(), say("senders.local", &[]), true)];
        let mut others: Vec<(String, String, bool)> = self.network.read(|app| {
            app.hosts
                .remotes
                .iter()
                .filter(|(_, r)| !r.mine() && !r.phone())
                .map(|(k, r)| (k.clone(), r.label().unwrap_or(k).to_owned(), r.alive()))
                .collect()
        });
        others.sort_by_key(|(_, n, _)| n.to_lowercase());
        out.extend(others);
        out
    }

    /// A page's short name as its row and tab show it: what's typed in its title while it's being renamed (P247-1).
    fn page_label(&self, page: &str) -> String {
        // (only while that page's tab is the one shown: its title the one being typed in)
        let shown = matches!(self.tabs.get(self.selected), Some(Tab::Note(n)) if n.page == page);
        match &self.title_live {
            Some((p, typed)) if p == page && shown => typed.clone(),
            _ => short_page(page).to_string(),
        }
    }

    /// The host shown, another machine's, as its menu works on it: its key and whether it's deactivated (None: this
    /// machine's, or one the network doesn't know).
    fn host_menu_target(&self) -> Option<(String, bool)> {
        let key = self.store.host.clone();
        if key == HERE_HOST {
            return None;
        }
        self.network.read(|app| app.hosts.remotes.get(&key).map(|r| (key.clone(), r.deactivated)))
    }

    /// The host right-clicked → Deactivate (off), or Activate: as Baude's (Network.deactivate, kept in servers.json
    /// and by this machine's host process), said in a toast; the note over the notebooks says so while it is
    /// (P211-3).
    fn deactivate_host(&mut self, key: &str, off: bool, cx: &mut Context<Self>) {
        let name = self.network.read(|app| app.hosts.remotes.get(key).map(|r| r.label().unwrap_or(key).to_owned()));
        let Some(name) = name else { return };
        // (on the runtime the network's calls run on: it tells this machine's host process)
        let _inside = bots_runtime().enter();
        self.network.deactivate(key, off);
        let said = say(if off { "hosts.now_deactivated" } else { "hosts.now_activated" }, &[("host", name.into())]);
        frontend_gpui::feedback_ui::FeedbackHost::feedback_toast(self, said, None, 4, cx);
        cx.notify();
    }

    /// What's said over the notebooks while the host picked can't be read (client_core::record::hosted::host_said);
    /// None for this machine's, or one that's there.
    fn host_note(&self) -> Option<String> {
        let key = self.store.host.clone();
        if key == HERE_HOST {
            return None;
        }
        let name = self.note_hosts().into_iter().find(|(k, ..)| *k == key).map(|(_, n, _)| n)
            .or_else(|| self.network.read(|app| app.hosts.name_of(&key).map(str::to_owned)))
            .unwrap_or_else(|| say("hosts.these_notebooks", &[]));
        self.network.read(|app| hosted::host_said(app.hosts.remotes.get(&key), &name))
    }

    /// Another host picked in the dropdown: what's typed saved where it goes, its notebooks
    /// and Bots' docs listed, its first notebook opened once they're in.
    fn pick_host(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        if key == self.store.host {
            return;
        }
        self.save_now();
        // (records.json's open notebook kept: it's this machine's to come back to)
        let open = self.store.open.clone();
        self.show(None, window, cx);
        self.store.open = open;
        // (the host left, with anything not yet taken there, kept and sent on; a host parked before, picked again,
        // taken back)
        let left = std::mem::replace(&mut self.hosted, hosted::Books::new(&key));
        if left.unsent() {
            self.parked.push(left);
        }
        if let Some(at) = self.parked.iter().position(|b| b.key == key) {
            self.hosted = self.parked.remove(at);
        }
        self.want_first = false;
        self.store.host = key;
        self.drawer.switch_host();
        self.read_once = false;
        self.hosted_error = None;
        self.open_first = true;
        self.save_now();
        self.read_host(cx);
        cx.notify();
    }

    /// The host picked's notebooks (this machine's: only its Bots' docs) read again, with its Bots' tree and the
    /// pictures not had yet.
    fn read_host(&mut self, cx: &mut Context<Self>) {
        if self.reading {
            return;
        }
        let Some((client, chats)) = self.host_link() else {
            self.hosted_error = Some(say("host_status.no_answer", &[]));
            cx.notify();
            return;
        };
        let (generation, had) = self.drawer.request();
        let picked = self.store.host.clone();
        let stamp = self.hosted.stamp();
        self.reading = true;
        let task = cx.background_executor().spawn(async move {
            let (tx, rx) = tokio::sync::oneshot::channel();
            bots_runtime().spawn(async move {
                let _ = tx.send(hosted::list(&client, &chats, had).await);
            });
            rx.await.unwrap_or_else(|_| Err("stopped".into()))
        });
        cx.spawn(async move |this, cx| {
            let listed = task.await;
            let _ = this.update(cx, |this, cx| {
                this.host_listed(&picked, generation, stamp, listed, cx);
            });
        })
        .detach();
    }

    fn host_listed(
        &mut self, picked: &str, generation: u64, stamp: u64,
        listed: Result<hosted::Listing, String>, cx: &mut Context<Self>,
    ) {
        self.reading = false;
        // Switching away and back also invalidates the advertised picture stamps.
        if self.store.host != picked || !self.drawer.accepts(generation) {
            self.read_host(cx);
            return;
        }
        match listed {
            Ok(listing) => self.took_host(listing, stamp),
            Err(why) => self.hosted_error = Some(why),
        }
        cx.notify();
    }

    /// The host's notebooks taken in (this machine's: only its Bots'). One with changes here its host hasn't taken
    /// yet keeps them (a write that failed is sent again with the next save); the one shown is kept if the host no
    /// longer lists it, so what's typed in it isn't dropped.
    fn took_host(&mut self, listing: hosted::Listing, stamp: u64) {
        self.hosted_error = None;
        self.read_once = true;
        for (session, stamp, png) in listing.pictures {
            if let Some(face) = frontend_gpui::skin::decode(&png) {
                self.drawer.faces.insert((session, stamp), face);
            }
        }
        self.drawer.rows = listing.rows;
        let here = self.here();
        let listed: Vec<Notebook> = listing.books.into_iter().filter(|b| !here || hosted::is_bot_book(&b.id)).collect();
        let keep = self.current.clone();
        if !self.hosted.took(listed, stamp, keep.as_deref()) {
            // (a write came back since it was asked for: asked for again)
            self.read_once = false;
            return;
        }
        // (a Bot with no docs yet (a sub-Bot that's written none): an empty notebook, its first page making them)
        for r in &self.drawer.rows {
            let mut n = Notebook::new(&format!("{} (Bot)", r.name));
            n.id = r.book.clone();
            n.fresh = false;
            n.pages.clear();
            self.hosted.known_empty(n);
        }
        self.show_conflicts();
        self.reread = true;
        if std::mem::take(&mut self.open_first) {
            self.want_first = true;
        }
    }

    /// What's been written in the host's notebooks (and the hosts left with some not yet taken) sent to each: a
    /// notebook made once it's named, renamed, its pages written, added, deleted, a notebook deleted; each page with
    /// its text as the host had it. One write a notebook at a time; one that fails is sent again with the next save.
    fn save_hosted(&mut self) {
        let mut all: Vec<(String, Vec<hosted::Outgoing>)> = vec![(self.hosted.key.clone(), self.hosted.outgoing())];
        for b in &mut self.parked {
            all.push((b.key.clone(), b.outgoing()));
        }
        let mut requests = Vec::new();
        for (key, outgoing) in all {
            if outgoing.is_empty() { continue; }
            let client = self.client_of(&key);
            if let Some(b) = self.books_of(&key) {
                for o in outgoing {
                    if let Some(client) = &client {
                        requests.push((client.clone(), key.clone(), o));
                    } else {
                        b.wrote(&o.id, None, false);
                    }
                }
            }
        }
        let wake = self.wake_writer.clone();
        let back = self.wrote_tx.clone();
        let pending = self.pending_snapshot();
        self.pending_writer.submit(pending, move |saved| {
            for (client, key, o) in requests {
                if !saved {
                    let _ = back.send(hosted::Progress::Finished((key, o.id, o.now, Err(hosted::Failure::Local), vec![])));
                    continue;
                }
                let wake = wake.clone();
                let back = back.clone();
                bots_runtime().spawn(async move {
                    let _ = back.send(hosted::Progress::Finished(hosted::send(&client, key, o, &back, &wake).await));
                });
            }
        });
    }

    /// The writes come back taken in (each host's copy moved on, or the change to send again); the hosts left with
    /// nothing more to send let go of.
    fn receipt(&mut self, event: hosted::Progress) -> Option<hosted::Receipt> {
        match event {
            hosted::Progress::Prepare(key, id, changes, ack) => {
                if ack.is_closed() { return None; }
                let b = self.books_of(&key)?;
                b.prepare(&id, &changes);
                self.pending_writer.submit(self.pending_snapshot(), move |saved| { let _ = ack.send(saved); });
                None
            }
            hosted::Progress::Finished(result) => Some(result),
        }
    }

    fn writes_back(&mut self, cx: &mut Context<Self>) {
        let mut said = Vec::new();
        if let Some(error) = self.pending_writer.warn_once(None) {
            said.push(say("hosts.pending_failed", &[("why", error.into())]));
        }
        let mut changed = false;
        while let Ok(event) = self.wrote_rx.try_recv() {
            changed = true;
            let Some((key, id, now, wrote, accepted)) = self.receipt(event) else { continue };
            let host = self.host_name(&key);
            let mut undeleted = None;
            if let Some(b) = self.books_of(&key) {
                if let Err(failure) = &wrote {
                    b.failure(&id, now.as_ref().map(|(_, p)| p), failure);
                }
                b.received(&id, now, wrote.is_ok(), &accepted);
                undeleted = b.undeleted(&id, &host);
            }
            // (a failed write said once, its host by name, sent again with the next save)
            match wrote {
                Ok(()) => {
                    if let Some(ids) = self.save_failed.get_mut(&key) {
                        ids.retain(|entry| !entry.starts_with(&format!("{id}/")));
                    }
                }
                Err(hosted::Failure::Local) => {}
                Err(failure) => {
                    // (what the host has there: read now, to be shown beside what's written here)
                    if key == self.hosted.key && matches!(failure, hosted::Failure::Refused(..)) {
                        self.read_once = false;
                    }
                    if let Some(kept) = undeleted {
                        said.push(kept);
                        continue;
                    }
                    let (message, why) = match failure {
                        hosted::Failure::Refused(why, _) => ("hosts.pending_refused", why),
                        hosted::Failure::Connection(why) => ("hosts.pending_connection", why),
                        hosted::Failure::Local => unreachable!(),
                    };
                    if self.save_failed.entry(key).or_default().insert(format!("{id}/{message}")) {
                        said.push(say(message, &[("host", host.into()), ("why", why.into())]));
                    }
                }
            }
        }
        if !said.is_empty() {
            if let Some(w) = cx.windows().first() {
                let _ = w.update(cx, |_, window, cx| {
                    for s in said {
                        window.push_notification(toast_of(s), cx);
                    }
                });
            }
        }
        self.parked.retain(|b| b.unsent());
        if changed {
            cx.notify();
            self.keep_pending();
        }
    }

    /// A host's notebooks as held here (the one shown, or one left with writes still to go), by its key.
    fn books_of(&mut self, key: &str) -> Option<&mut hosted::Books> {
        if self.hosted.key == key {
            return Some(&mut self.hosted);
        }
        self.parked.iter_mut().find(|b| b.key == key)
    }

    /// A host's connection, by its key (this machine's own host process for HERE), from the network.
    fn client_of(&self, key: &str) -> Option<client_core::connection::Client> {
        let key = key.to_owned();
        self.network.read(|app| {
            let remote = if key == HERE_HOST {
                app.hosts.remotes.values().find(|r| r.mine())
            } else {
                app.hosts.remotes.get(&key)
            }?;
            remote.client.clone()
        })
    }

    fn toast(&self, said: impl Into<SharedString>, window: &mut Window, cx: &mut App) {
        window.push_notification(toast_of(said), cx);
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

    fn requested_id(&self, name: &str) -> Option<String> {
        let local = if self.here() { self.store.notebooks.as_slice() } else { &[] };
        client_core::record_launch::notebook_id(name, local, &self.hosted.books)
    }

    fn request_notebook(&mut self, host: Option<&str>, name: String, window: &mut Window, cx: &mut Context<Self>) {
        let key = host.filter(|h| !h.is_empty()).unwrap_or(HERE_HOST);
        let local = self.network.read(|app| app.hosts.remotes.get(key).is_some_and(|r| r.mine()));
        self.pick_host(if local { HERE_HOST } else { key }.to_owned(), window, cx);
        if let Some(id) = self.requested_id(&name) {
            let already_open = self.current.as_deref() == Some(id.as_str());
            self.show(Some(&id), window, cx);
            if already_open && !matches!(self.tabs.get(self.selected), Some(Tab::Note(_))) {
                let page = self.notebook().and_then(|n| n.page.clone()).unwrap_or_else(|| HOME.to_owned());
                self.open_note(&page, true, window, cx);
            }
        } else {
            self.pending_notebook = Some(name);
            self.open_first = true;
            self.read_host(cx);
        }
    }

    /// The Record running here, from now on: later starts' requests and other hosts' changes taken (record.sock,
    /// client-core listen).
    fn listen(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        self.listener = client_core::record::listen::listen(tx).inspect_err(|e| eprintln!("record: record.sock: {e}")).ok();
        cx.spawn_in(window, async move |this, cx| {
            while let Some(req) = rx.recv().await {
                if this.update_in(cx, |this, window, cx| this.asked(req, window, cx)).is_err() {
                    break;
                }
            }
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
                if let Some(name) = open.notebook {
                    self.request_notebook(open.host.as_deref(), name, window, cx);
                }
                window.activate_window();
            }
            Request::Notes { changes, taken } => {
                // (what's typed here first, so a page changed both ways keeps both)
                self.save_now();
                let ok = self.store.take_changes(&changes);
                self.notes_changed(window, cx);
                let _ = taken.send(ok);
            }
        }
    }

    fn host_name(&self, key: &str) -> String {
        self.note_hosts().into_iter().find(|(k, ..)| k == key)
            .map_or_else(|| key.to_owned(), |(_, n, _)| n)
    }

    fn review_pending(&mut self, key: &str, id: &str, page: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.pick_host(key.to_owned(), window, cx);
        if self.hosted.has(id) {
            let text = self.hosted.review_text(id,page).cloned();
            self.show(Some(id), window, cx);
            if !page.is_empty() && text.is_some() { self.open_note(page, true, window, cx); }
            else {
                let key = if page.is_empty() { "hosts.review_rename" } else { "hosts.review_deletion" };
                self.toast(say(key, &[("item", text.as_deref().unwrap_or(page).into())]), window, cx);
            }
            if self.hosted.refusal(id, page).is_some() {
                self.reviewed_draft = Some((key.into(), id.into(), page.into(), text));
            }
        }
        cx.notify();
    }

    fn ask_discard(&mut self, key: String, id: String, page: String, window: &mut Window, cx: &mut Context<Self>) {
        let host = self.host_name(&key);
        let Some(n) = self.hosted.find(&id) else { return };
        let before = self.hosted.review_text(&id,&page).cloned();
        let name = n.name.clone();
        Self::ask_sure(
            say(if page.is_empty() { "hosts.undo_rename" } else if before.is_none() { "hosts.undo_deletion" } else { "hosts.stop_retry" }, &[("page", page.as_str().into())]),
            say("hosts.stop_detail", &[("host", host.into()), ("name", name.into())]),
            say("hosts.discard_retry", &[]), window, cx,
            move |this, window, cx| {
                if this.hosted.key != key || this.hosted.review_text(&id,&page) != before.as_ref()
                    || !this.hosted.discard_page(&id, &page) {
                    return this.toast(say("hosts.review_again", &[]), window, cx);
                }
                this.reviewed_draft = None;
                if this.current.as_ref() == Some(&id) {
                    this.tabs.retain(|t| !matches!(t, Tab::Note(n) if n.page == page));
                    this.selected = this.selected.min(this.tabs.len().saturating_sub(1));
                    this.remember_reading(cx);
                }
                this.show_conflicts();
                this.read_once = false;
                this.save_failed.remove(&key);
                this.keep_pending();
                cx.notify();
            },
        );
    }

    fn pending_path() -> std::path::PathBuf {
        client_core::record::data_dir().join("pending-notebooks.json")
    }

    fn pending_snapshot(&self) -> Vec<hosted::Books> {
        hosted::Books::pending(std::iter::once(&self.hosted).chain(&self.parked))
    }

    fn keep_pending(&self) {
        self.pending_writer.submit(self.pending_snapshot(), |_| {});
    }

    fn finish_saves(&mut self) {
        // (a start from now on waits for this one to be gone, not to be told it's there)
        self.listener = None;
        if self.flushed { return; }
        self.flushed = true;
        if let Err(e) = self.flush_saves() {
            eprintln!("Record: could not keep notebook edits: {e}");
        }
    }

    // The host connections run on the independent Tokio runtime. Share one deadline across
    // all hosts and any edits made while an earlier revision was being sent.
    fn flush_saves(&mut self) -> std::io::Result<()> {
        let until = std::time::Instant::now() + Duration::from_secs(2);
        let network_until = until - Duration::from_millis(150);
        let local = self.store.save();
        self.save_hosted();
        while std::iter::once(&self.hosted).chain(&self.parked).any(hosted::Books::sending) {
            let Some(left) = network_until.checked_duration_since(std::time::Instant::now()) else { break };
            let Ok(event) = self.wrote_rx.recv_timeout(left) else { break };
            let Some((key, id, now, wrote, accepted)) = self.receipt(event) else { continue };
            if let Some(b) = self.books_of(&key) {
                if let Err(failure) = &wrote {
                    b.failure(&id, now.as_ref().map(|(_, p)| p), failure);
                }
                b.received(&id, now, wrote.is_ok(), &accepted);
                if wrote.is_ok() && b.dirty(&id) {
                    self.save_hosted();
                }
            }
        }
        self.pending_writer.finish(self.pending_snapshot(), until)?;

        local?;
        self.flushed = true;
        Ok(())
    }

    fn save_now(&mut self) {
        self.saving = false;
        self.save_hosted();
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
        self.save_now();
        self.pending_notebook = None;
        self.open_first = false;
        let was = self.current.clone();
        let changed = was.as_deref() != id;
        if changed
            && let Some(was) = &was
            && self.store.find(was).is_some_and(|n| n.is_blank())
        {
            self.store.delete(was);
        }
        // (a notebook made on another host and left unnamed: let go of, never sent)
        if changed {
            self.hosted.forget_unnamed(id);
        }
        self.current = id.map(String::from);
        // (another notebook's edits: its own read once its host's asked)
        if changed {
            self.edits.clear();
            self.show_conflicts();
            self.review_at = None;
            // (a page's quote a restart kept is this notebook's)
            let its = self.coming_back.as_ref().is_some_and(|kept| kept.notebook.as_deref() == id);
            if self.meta.passages.page.is_some() && !its {
                self.meta.passages = Default::default();
            }
        }
        // (a Bot's docs aren't records.json's: the notebook kept as open is the last of its own shown)
        if self.here() && id.is_some_and(|id| !self.hosted.has(id)) {
            self.store.open = id.map(String::from);
        }
        if changed {
            self.tabs.retain(|t| matches!(t, Tab::Chat(_) | Tab::Fixes | Tab::Code(_)));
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
            } else {
                self.remember_reading(cx);
            }
        }
        cx.notify();
    }

    fn free_name(&self) -> String {
        let used: std::collections::BTreeSet<String> = self
            .store
            .notebooks
            .iter()
            .chain(self.hosted.books.iter())
            .map(|n| n.full_name().to_lowercase())
            .collect();
        let (mut name, mut n) = (say("record.untitled", &[]), 2);
        while used.contains(&name.to_lowercase()) {
            name = say("record.untitled_n", &[("n", n.to_string().into())]);
            n += 1;
        }
        name
    }

    fn new_notebook(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.store.select_books_tab(false);
        self.save_soon(cx);
        if !self.here() {
            // (another host's: made here, sent to it with its first save)
            // (one made and not yet named reused, as this machine's blank one is: nothing's sent till it's named)
            let unnamed = self.hosted.books.iter().find(|n| n.fresh && n.pages.values().all(|t| t.trim().is_empty()));
            let id = match unnamed {
                Some(n) => n.id.clone(),
                None => {
                    let mut n = Notebook::new(&self.free_name());
                    n.pages.clear();
                    let id = n.id.clone();
                    self.hosted.books.insert(0, n);
                    id
                }
            };
            self.show(Some(&id), window, cx);
            self.ask_rename(&say("record.new_book", &[("book", book(false).into())]), &say("common.create", &[]), window, cx);
            return;
        }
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
            &say("record.new_book", &[("book", book(false).into())]),
            &say("common.create", &[]),
            window,
            cx,
        );
    }

    /// A name asked for in a dialog: heading, what the box says while it's empty, the text it starts with, its button; done(what's typed).
    fn ask_text(
        heading: String,
        body: String,
        placeholder: String,
        text: String,
        doing: String,
        window: &mut Window,
        cx: &mut Context<Self>,
        done: impl Fn(&mut Self, String, &mut Window, &mut Context<Self>) + 'static,
    ) {
        let entry = frontend_gpui::host_pages::rename_input(&placeholder, &text, window, cx);
        let typed_in = entry.clone();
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
                            el.child(div().text_center().child(frontend_gpui::words::words("alert-body", body.clone())))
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
        // (the dialog opened has taken the focus: the box's again)
        typed_in.update(cx, |e, cx| e.focus(window, cx));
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
        Self::ask_first(heading, body, doing, AlertKind::Destructive, window, cx, done)
    }

    /// Something asked first: Cancel, and doing (kind: what it looks like).
    fn ask_first(
        heading: String,
        body: String,
        doing: String,
        kind: AlertKind,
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
                    .then(|| div().w_full().text_center().child(frontend_gpui::words::words("alert-body", body.clone())).into_any_element()),
                tall: if body.is_empty() { 0. } else { 44. },
                cancel: say("common.cancel", &[]).into(),
                ok: doing.clone().into(),
                kind,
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
                // (records.json's, or the host's: its new name sent with the next save)
                let n = match this.hosted.find_mut(&id) {
                    Some(n) => Some(n),
                    None => this.store.find_mut(&id),
                };
                if let Some(n) = n {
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
            say("tasks.delete_heading", &[("name", name.into())]),
            say("record.delete_notes", &[("n", n.into())]),
            say("common.delete", &[]),
            window,
            cx,
            move |this, _window, cx| {
                if this.hosted.has(&id) {
                    this.hosted.delete(&id);
                    this.save_hosted();
                } else {
                    this.store.delete(&id);
                }
                this.current = None;
                this.save_now();
                this.want_first = true;
                cx.notify();
            },
        );
    }

    // ---- pages

    fn page_rows(&self, marks: &std::collections::BTreeMap<String, PageMark>) -> (Vec<String>, std::collections::BTreeSet<String>) {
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
        names.extend(marks.keys().cloned());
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
                self.selected = at;
            }
            cx.notify();
            return;
        }
        let title =
            cx.new(|cx| InputState::new(window, cx).default_value(short_page(&name).to_string()));
        let marks = page_editor::Marks::default();
        let empty = frontend_gpui::page_looks::EmptyLinks::default();
        let body = page_editor::new_input_marked(&text, &self.note_scroll, marks.clone(), empty.clone(), window, cx);
        self.attach_proofing(&body, cx);
        // (each change kept in its notebook as it's typed, saved a moment after)
        let typed = page_editor::watch(&body, window, cx, Self::note_typed);
        self._subscriptions.push(typed);
        let mut last = None;
        let mut staged = None;
        let observed = cx.observe_in(&body, window, move |this, input, _, cx| {
            if !this.right_open || this.right_page != 0 { return; }
            let Some(Tab::Note(note)) = this.tabs.get(this.selected) else { return };
            if note.text != input { return; }
            let state = input.read(cx);
            let range = state.selection_range();
            let len = state.text().len();
            if range.is_empty() {
                let previous = staged.take();
                if last.take().is_some_and(|(_, old_len)| old_len != len)
                    && this.meta.passages.update_note(&note.page, "", 0..0, previous.as_ref())
                {
                    cx.notify();
                }
                return;
            }
            if last.as_ref() == Some(&(range.clone(), len)) { return; }
            let previous = staged.take();
            let shrinking = last.as_ref().is_some_and(|(old, _): &(std::ops::Range<usize>, _)| {
                old.start == range.start || old.end == range.end
            });
            last = Some((range.clone(), len));
            if !this.meta.passages.update_note(&note.page, &state.value(), range, previous.as_ref().filter(|_| shrinking)) {
                return;
            }
            staged = this.meta.passages.page.is_some().then(|| this.meta.passages.clone());
            this.meta.marks.clear();
            this.meta.restored = false;
            cx.notify();
        });
        self._subscriptions.push(observed);
        let renamed = cx.subscribe_in(
            &title,
            window,
            move |this, input, event: &InputEvent, window, cx| {
                // (the page's name in the left bar and its tab following the title as it's typed (P247-1))
                if matches!(event, InputEvent::Change) {
                    let typed = input.read(cx).value().trim().to_string();
                    let page = this.tabs.iter().find_map(|t| match t {
                        Tab::Note(n) if n.title == *input => Some(n.page.clone()),
                        _ => None,
                    });
                    this.title_live = page.filter(|p| *p != HOME && !typed.is_empty() && typed != short_page(p)).map(|p| (p, typed));
                    cx.notify();
                }
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.title_live = None;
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
        self.tabs.push(Tab::Note(Note { page: name, title, text: body, given: text, marks, empty }));
        self.mark_edits();
        if select {
            self.selected = self.tabs.len() - 1;
        }
        self.keep_open(cx);
    }

    /// A note's box written in: its notebook's page made that.
    fn note_typed(&mut self, input: &Entity<InputState>, cx: &mut Context<Self>) {
        let note = self.tabs.iter_mut().find_map(|t| match t {
            Tab::Note(n) if n.text == *input => Some(n),
            _ => None,
        });
        let Some(note) = note else { return };
        let text = page_editor::written_over(&note.given, &input.read(cx).value());
        if text == note.given {
            return;
        }
        let given = std::mem::replace(&mut note.given, text.clone());
        let page = note.page.clone();
        let Some(book) = self.notebook_mut() else { return };
        book.fresh = book.fresh && text.trim().is_empty();
        let before = book.pages.get(&page).cloned().unwrap_or_default();
        let id = book.id.clone();
        if self.hosted.has(&id) {
            self.hosted.typed(&id, &page, &given, text.clone());
        } else {
            self.store.typed(&id, &page, &given, text.clone());
        }
        let now = self.notebook().and_then(|n| n.pages.get(&page)).cloned().unwrap_or_default();
        self.reread |= now != text;
        let delta = input.read(cx).page_delta(&given).filter(|_| before == given);
        for e in self.edits.iter_mut().filter(|e| e.page == page) {
            client_core::record::meta::track_edit(e, &before, &now, delta.clone());
        }
        self.show_conflicts();
        self.save_soon(cx);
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
        for tab in &mut self.tabs {
            if let Tab::Note(n) = tab
                && let Some(now) = moved.get(&n.page)
            {
                n.page = now.clone();
            }
        }
        self.reread_notes(window, cx);
        self.move_edits(&moved);
        self.mark_edits();
        self.save_now();
        self.keep_open(cx);
    }

    fn ask_new_page(&mut self, under: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.current.is_none() {
            return;
        }
        let body = under
            .as_ref()
            .map(|u| say("record.under", &[("page", u.as_str().into())]))
            .unwrap_or_default();
        Self::ask_text(
            say("record_meta.new_page", &[]),
            body,
            String::new(),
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
            say("tasks.delete_heading", &[("name", short_page(&page).into())]),
            String::new(),
            say("common.delete", &[]),
            window,
            cx,
            move |this, window, cx| {
                this.tabs
                    .retain(|t| !matches!(t, Tab::Note(n) if n.page == page));
                this.selected = this.selected.min(this.tabs.len().saturating_sub(1));
                this.remember_reading(cx);
                if let Some(n) = this.notebook_mut() {
                    n.delete_page(&page);
                }
                this.save_now();
                // (Meta's edits waiting on it: gone with it, rejected, its host told)
                let open = this.current.clone();
                let waiting: Vec<_> = this
                    .edits
                    .iter()
                    .filter(|e| Some(&e.notebook) == open.as_ref() && e.page == page)
                    .cloned()
                    .collect();
                for edit in &waiting {
                    this.decide_edit(edit, false, window, cx);
                }
                this.keep_open(cx);
            },
        );
    }

    /// Each note open given what's changed in its notebook (elsewhere: another host, a Bot, Meta), the one being typed in
    /// too: what's typed in it is in its notebook already. (One an input method's composing in, once that's done.)
    fn reread_notes(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reread = false;
        let pages = self.notebook().map(|n| n.pages.clone()).unwrap_or_default();
        for tab in &mut self.tabs {
            if let Tab::Note(n) = tab {
                let text = pages.get(&n.page).cloned().unwrap_or_default();
                if page_editor::change_text(&n.text, &text, window, cx) {
                    n.given = text;
                } else {
                    self.reread = true;
                }
            }
        }
    }

    /// A link in a note followed: a [[page]] opens it (made if it isn't yet); a web address in the browser.
    fn follow(&mut self, to: client_core::markdown_page::LinkTo, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::markdown_page::LinkTo;
        #[cfg(feature="snapshot")]
        if matches!(std::env::var("RECORD_ACT").as_deref(),Ok("page-check-web" | "page-check-mail" | "page-check-tel" | "page-check-rightlink")) && matches!(&to,LinkTo::Uri(_)) {
            panic!("table URL reached the editor as well as the cell");
        }
        let page = match to {
            LinkTo::Page(name) => match self.tabs.get(self.selected) {
                Some(Tab::Note(n)) => {
                    let all = self.notebook().map(|b| b.page_names()).unwrap_or_default();
                    page_target(&n.page, &name, &all)
                }
                _ => name,
            },
            // (a citation: its chat opened at the passage it cites, never a page of its name)
            LinkTo::Uri(uri) if uri.starts_with(client_core::record::transcripts::CITE_SCHEME) => {
                return self.open_citation(&uri, window, cx);
            }
            LinkTo::Uri(uri) if uri.contains("://") || uri.starts_with("mailto:") => return cx.open_url(&uri),
            // (a bookmark's source, its chat (BaudeInternal#621): opened as a citation's is, from its top)
            LinkTo::Uri(uri) if bookmark_chat(&uri).is_some() => {
                let Some(path) = bookmark_chat(&uri).and_then(|s| client_core::record::transcripts::session_path(&s)) else {
                    return self.toast(say("record.chat_elsewhere", &[]), window, cx);
                };
                return self.open_chat(&path.to_string_lossy(), true, cx);
            }
            LinkTo::Uri(uri) => uri.trim_end_matches(".md").replace("%20", " "),
            LinkTo::Ref(name) => return self.open_ref(&name, window, cx),
        };
        self.open_note(&page, true, window, cx);
    }

    /// An @name clicked in the notes: opened where it is (a page or a notebook, a chat, a name as
    /// its link opens it), as ⌘K opens it; one not found said, with the folder it was looked for in.
    fn open_ref(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::signal_ui::cancel_pick(self, cx);
        if self.store.reading.is_some() {
            self.project.pending = Some(name.to_owned());
            if !self.project.loading { self.reload_project(cx); }
        } else {
            self.resolve_ref(name, window, cx);
        }
    }

    fn resolve_ref(&mut self, name: &str, window: &mut Window, cx: &mut Context<Self>) {
        use frontend_gpui::palette::PaletteHost;
        let (items, _) = self.palette_space();
        if let Some(item) = items.into_iter().find(|i| i.surface.eq_ignore_ascii_case(name)) {
            return self.palette_open(&item, window, cx);
        }
        let folder = self.project.folder.clone();
        // (owner/name#12 of the read folder's repository, not listed now: its page is still there)
        if let (Some((repo, n)), Some(origin)) = (name.rsplit_once('#'), self.project.github.as_deref()) {
            if !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()) && repo.contains('/') {
                if origin.eq_ignore_ascii_case(repo) {
                    return cx.open_url(&format!("https://github.com/{repo}/issues/{n}"));
                }
            }
        }
        self.missing_reference(name, folder.as_deref(), window, cx);
    }

    fn missing_reference(&self, name: &str, folder: Option<&str>, window: &mut Window, cx: &mut Context<Self>) {
        let said = match folder {
            Some(f) => say("references.not_found_in", &[("name", name.into()), ("folders", short_dir(&f).as_str().into())]),
            None => say("references.not_found_no_folder", &[("name", name.into())]),
        };
        self.toast(said, window, cx);
    }

    // ---- chats

    /// A citation link followed: its chat opened, scrolled to the message it cites; one not on this computer said.
    fn open_citation(&mut self, url: &str, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::record::transcripts::{parse_citation, session_path};
        let Some((cite, path)) = parse_citation(url).and_then(|c| session_path(&c.session).map(|p| (c, p))) else {
            return self.toast(say("record.chat_elsewhere", &[]), window, cx);
        };
        let path = std::fs::canonicalize(&path).unwrap_or(path).to_string_lossy().into_owned();
        self.open_chat(&path, true, cx);
        self.cited = (!cite.message.is_empty()).then_some((path, cite.message));
        cx.notify();
    }

    fn open_chat(&mut self, path: &str, select: bool, cx: &mut Context<Self>) {
        if select {
            self.pending_notebook = None;
            self.open_first = false;
            self.want_first = false;
        }
        let path = std::fs::canonicalize(path)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|_| path.to_string());
        let existing = Reading::existing_tab(self.tabs.iter().map(|t| match t {
            Tab::Chat(c) => Some(&c.chat),
            _ => None,
        }), &path);
        if let Some(at) = existing {
            if select {
                return self.pick_tab(at, cx);
            }
            cx.notify();
            return;
        }
        let (title, cwd, _) = session_facts(Path::new(&path));
        let chat = OpenChat {
            path: path.clone(),
            title: if title.is_empty() {
                say("record.untitled_chat", &[])
            } else {
                title
            },
            cwd,
        };
        let mut records = Records::default();
        records.read_on(Path::new(&path));
        self.tabs.push(Tab::Chat(Chat {
            chat,
            records,
            summaries: Default::default(),
            unexplained: Default::default(),
        }));
        self.mark_unexplained_soon(&path, cx);
        if select {
            self.selected = self.tabs.len() - 1;
            self.remember_reading(cx);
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
                        this.mark_unexplained_soon(&watched, cx);
                        cx.notify();
                    }
                    this.known_changed(&watched, cx);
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
        let search = cx.new(|cx| InputState::new(window, cx).placeholder(say("panes.search", &[])));
        let found: Entity<Vec<Recent>> = cx.new(|_| Vec::new());
        let f = found.clone();
        // (a Bot's thread titled with its Bot's name)
        let bots = self.network.read(client_core::record::transcripts::bot_transcript_names);
        let task = cx
            .background_executor()
            .spawn(async move { client_core::record::transcripts::recent_sessions_named(80, &bots) });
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
                            el.child(div().text_xs().text_color(cx.theme().success).child(say("record.live", &[])))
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
                        .child(say("record.open_chat", &[])),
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
            say("record.rename_chat", &[]),
            String::new(),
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
                    this.toast(say("record.couldnt_rename_chat", &[("why", e.to_string().into())]), window, cx);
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

    /// ☰ → Restart Record: with a newer version in place it's asked first, as ☰ → Restart Baude does.
    fn restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match client_core::app_update::suite_restart("record") {
            Some(ready) => {
                self.app_dialog = Some(AppDialog::Update(ready));
                cx.notify();
            }
            None => self.restart_onto(None, window, cx),
        }
    }

    /// What's written saved and the window kept, then this process replaced by Record started again as it was (its
    /// arguments), on program if given (a newer version's), else the code built now, which puts the window back
    /// (comes_back.rs); why not, said.
    fn restart_onto(&mut self, program: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        self.keep_open(cx);
        let Some(program) = program.or_else(client_core::restart::program_path) else {
            return self.toast(say("record.no_program", &[]), window, cx);
        };
        let mut command = std::process::Command::new(program);
        command.args(std::env::args_os().skip(1));
        if let Some(version) = client_core::app_update::running_build().restart_version() {
            command.env(crate::PREVIOUS_BUILD, version);
        }
        // (done once)
        command.env_remove("RECORD_ACT");
        if let Err(e) = self.flush_saves() {
            return self.toast(e.to_string(), window, cx);
        }
        // (one that couldn't be kept isn't lost for it: no restart then)
        let error = match client_core::restart::keep(&self.kept_window(window, cx)) {
            Ok(()) => {
                // (on Windows this one waits while the next comes up, which is to be the Record here, not to hand what
                // it's for to this)
                self.listener = None;
                self.pending_writer = pending::Writer::ended();
                client_core::record::listen::leave_place();
                let error = client_core::restart::exec_command(&mut command);
                if !self.back(window, cx) {
                    // (the notebooks are another's now: nothing's saved over them on the way out)
                    client_core::restart::forget();
                    return cx.quit();
                }
                error
            }
            Err(error) => error,
        };
        client_core::restart::forget();
        self.flushed = false;
        self.toast(error.to_string(), window, cx);
    }

    /// The Record here again, after another couldn't be started in its place: whether it is, or one started meanwhile
    /// is. The notebooks are read again, as the host may have written them.
    fn back(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let end = std::time::Instant::now() + Duration::from_secs(5);
        loop {
            match client_core::record::listen::take_place() {
                Ok(true) => break,
                // (the host has it as it writes)
                Ok(false) if std::time::Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
                Ok(false) => return false,
                Err(e) => {
                    eprintln!("record: record.lock: {e}");
                    break;
                }
            }
        }
        self.pending_writer = pending::Writer::open(Self::pending_path()).0;
        self.store = Store::open();
        self.notes_changed(window, cx);
        self.listen(window, cx);
        true
    }

    /// The window as the notebooks are now, once they've been changed under it.
    fn notes_changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.reread_notes(window, cx);
        let open = self
            .store
            .open
            .clone()
            .filter(|id| self.store.find(id).is_some());
        // (a notebook asked for and still being read is the one to show)
        if self.pending_notebook.is_none() {
            self.show(open.as_deref(), window, cx);
        }
        cx.notify();
    }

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

    /// A tab dragged from at `from` to `to`, the one shown kept shown; their order kept for next time.
    fn move_tab(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        if from == to || from >= self.tabs.len() || to >= self.tabs.len() {
            return;
        }
        let shown = self.selected;
        let tab = self.tabs.remove(from);
        self.tabs.insert(to, tab);
        self.selected = if shown == from {
            to
        } else if from < shown && to >= shown {
            shown - 1
        } else if from > shown && to <= shown {
            shown + 1
        } else {
            shown
        };
        self.keep_open(cx);
        cx.notify();
    }

    /// A file's code in a tab of its own, at line (1-based; one open already: shown, at line), as Baude shows code.
    /// False if it isn't something to read here (a folder, a binary or very big file).
    fn show_code(&mut self, path: &str, line: Option<usize>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use frontend_gpui::code_view::{CodeEvent, CodeView};
        use frontend_gpui::resources::ResourcesHost as _;
        let real = std::fs::canonicalize(path).map_or_else(|_| path.to_owned(), |p| p.to_string_lossy().into_owned());
        if let Some(at) = self.tabs.iter().position(|t| matches!(t, Tab::Code(c) if c.path == real)) {
            if let Some(Tab::Code(c)) = self.tabs.get(at) {
                if line.is_some() {
                    c.view.update(cx, |v, cx| v.mark(line, None, cx));
                }
                window.focus(&gpui::Focusable::focus_handle(c.view.read(cx), cx), cx);
            }
            self.selected = at;
            cx.notify();
            return true;
        }
        let Ok(text) = client_core::code_view::read(std::path::Path::new(&real)) else { return false };
        let settings = self.res_settings();
        let (wrap, zoom) = (settings.flag(client_core::prefs::Flag::CodeWrap), settings.code_zoom.unwrap_or(1.));
        let view = cx.new(|cx| {
            let mut v = CodeView::new(wrap, zoom, window, cx);
            v.load(&real, &text, line, None, cx);
            v
        });
        // (wrap and the code's size: kept, every code tab alike)
        cx.subscribe(&view, |this, _, event, cx| {
            match *event {
                CodeEvent::Wrap(on) => this.res_save_setting(|s| s.code_wrap = Some(on)),
                CodeEvent::Zoom(z) => this.res_save_setting(|s| s.code_zoom = Some(z)),
            }
            for tab in &this.tabs {
                if let Tab::Code(c) = tab {
                    c.view.update(cx, |v, cx| match *event {
                        CodeEvent::Wrap(on) => v.set_wrap(on, cx),
                        CodeEvent::Zoom(z) => v.set_zoom(z, cx),
                    });
                }
            }
        })
        .detach();
        // (its keys its own from the start: ⌘F finds in it)
        window.focus(&gpui::Focusable::focus_handle(view.read(cx), cx), cx);
        self.tabs.push(Tab::Code(CodeTab { path: real, view }));
        self.selected = self.tabs.len() - 1;
        cx.notify();
        true
    }

    /// A code tab's page (code_view::page, Baude's own).
    fn code_page(&mut self, path: String, view: Entity<frontend_gpui::code_view::CodeView>, cx: &mut Context<Self>) -> gpui::AnyElement {
        use frontend_gpui::resources::ResourcesHost as _;
        use frontend_gpui::signal_ui::SignalHost as _;
        let actions = frontend_gpui::code_view::PageActions {
            wrap: |this: &mut Self, on, cx| {
                this.res_save_setting(|s| s.code_wrap = Some(on));
                for tab in &this.tabs {
                    if let Tab::Code(c) = tab {
                        c.view.update(cx, |v, cx| v.set_wrap(on, cx));
                    }
                }
            },
            reveal: |this, path, cx| {
                this.files.update(cx, |files, _| files.reveal(path));
                this.signal_show_page(client_core::side_panel::Page::Files, cx);
            },
            editor: |this| this.res_settings().editor.clone(),
        };
        let home = std::env::var("HOME").ok();
        frontend_gpui::code_view::page(path, view, home.as_deref(), actions, cx).size_full().into_any_element()
    }

    fn close_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        self.title_live = None;
        if at < self.tabs.len() {
            self.tabs.remove(at);
        }
        if self.selected >= self.tabs.len() {
            self.selected = self.tabs.len().saturating_sub(1);
        } else if at < self.selected {
            self.selected -= 1;
        }
        self.remember_reading(cx);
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
            Tab::Fixes | Tab::Deleted(..) => None,
            // (its file, at the line marked (MainTabs.copy_link: CodePage.tab_link))
            Tab::Code(c) => Some(c.path.clone()),
        }
    }

    /// ☰ → Kubernetes or Databases: Baude's view over the window, on this machine's host.
    fn open_resources(&mut self, action: client_core::main_menu::Action, window: &mut Window, cx: &mut Context<Self>) {
        use frontend_gpui::resources::{ResourcesHost, databases::DatabasesOps, kube::KubeOps};
        let host = self.res_local();
        match action {
            client_core::main_menu::Action::Databases => self.open_databases(host, window, cx),
            _ => self.open_kube(host, None, window, cx),
        }
    }

    /// @'s list followed as the page's box changes (frontend_gpui::ref_list::follow); another page shown, a list of
    /// the last one's gone.
    fn at_follow(&mut self, text: &Entity<InputState>, page: &str, cx: &mut Context<Self>) {
        let (value, caret) = {
            let t = text.read(cx);
            (t.value().to_string(), t.cursor())
        };
        if self.at_page.as_deref() != Some(page) {
            self.at_page = Some(page.to_owned());
            self.at_list = None;
            self.at_last = None;
        }
        if self.at_last.as_ref().is_some_and(|(v, c)| *v == value && *c == caret) {
            return;
        }
        let before = self.at_last.replace((value.clone(), caret)).map(|(v, _)| v);
        self.follow_reference(&value, caret, before.as_deref(), cx);
    }

    fn follow_reference(&mut self, value: &str, caret: usize, before: Option<&str>, cx: &mut Context<Self>) {
        let was = self.at_list.as_ref().map(|l| (l.mark, l.at));
        frontend_gpui::ref_list::follow(self, value, caret, before, None);
        let now = self.at_list.as_ref().map(|l| (l.mark, l.at));
        if let Some(request) = self.project.at_open(was, now) {
            self.load_project(request, cx);
        }
        if self.at_list.as_ref().is_some_and(|l| l.mark == '#') {
            self.ask_issues(cx);
        }
    }

    /// The pointer moved over the page's box: over an @name, its card under the pointer; off
    /// one, its card gone in a moment (CARD_LINGER), unless it's come onto another.
    fn hover_name(&mut self, text: &Entity<InputState>, at: gpui::Point<gpui::Pixels>, cx: &mut Context<Self>) {
        use frontend_gpui::ref_list::AtHost;
        let name = {
            let t = text.read(cx);
            t.page_hit(at).and_then(|byte| client_core::record::markdown::ref_at(t.value().as_ref(), byte))
        };
        match name {
            Some(name) => {
                if self.name_card.as_ref().is_some_and(|(item, _)| item.surface.eq_ignore_ascii_case(&name)) {
                    self.card_epoch += 1;
                    return;
                }
                let (items, _) = self.names_space();
                if let Some(item) = items.into_iter().find(|i| i.surface.eq_ignore_ascii_case(&name)) {
                    self.card_epoch += 1;
                    self.name_card = Some((item, at));
                    cx.notify();
                }
            }
            None if self.name_card.is_some() => {
                self.card_epoch += 1;
                let epoch = self.card_epoch;
                cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_millis(350)).await;
                    let _ = this.update(cx, |this, cx| {
                        if this.card_epoch == epoch {
                            this.name_card = None;
                            cx.notify();
                        }
                    });
                })
                .detach();
            }
            None => {}
        }
    }

    /// The folder of the chat read's GitHub issues and pull requests asked of this machine's host (its catalogue), once
    /// for that folder, off the window's thread; #'s list searched again once they're in.
    fn ask_issues(&mut self, cx: &mut Context<Self>) {
        use client_core::wire::types::{Catalogue, CatalogueReply};
        use frontend_gpui::resources::ResourcesHost;
        let Some(folder) = self.project.folder.clone() else { return };
        if self.issues_asked.as_deref() == Some(folder.as_str()) {
            return;
        }
        let Some(host) = self.res_local() else { return };
        let selection = self.project.selection;
        self.issues_asked = Some(folder.clone());
        let client = self.network.client(&host);
        let request = client_core::side_panel::signal::live::catalogue_request(&folder, false);
        let task = bots_runtime().spawn(async move { client_core::host_ask::call::<Catalogue, CatalogueReply>(client, &request).await });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(reply)) = task.await else { return };
            let entries = client_core::side_panel::signal::live::catalogue_entries(reply);
            let items = client_core::ref_search::issue_items(&entries, &host);
            let _ = this.update(cx, |this, cx| {
                if this.project.selection != selection || this.issues_asked.as_ref() != Some(&folder) { return; }
                this.issues = Some((folder, items));
                // (what's typed after the # searched again, the list now having what to list)
                if let Some(l) = this.at_list.as_mut() {
                    l.refresh = true;
                }
                this.at_last = None;
                cx.notify();
            });
        })
        .detach();
    }

    /// ☰ → Ongoing Feedback: its tab shown (made if it isn't open), the page read at once and again while it's shown.
    fn open_fixes(&mut self, cx: &mut Context<Self>) {
        self.selected = match self.tabs.iter().position(|t| matches!(t, Tab::Fixes)) {
            Some(at) => at,
            None => {
                self.tabs.push(Tab::Fixes);
                self.tabs.len() - 1
            }
        };
        frontend_gpui::fixes_ui::open(self, cx);
        cx.notify();
    }

    fn copy_link(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.link_of(at) {
            Some(link) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                self.toast(say("tabs.link_copied", &[]), window, cx);
            }
            None => self.toast(say("tabs.no_link", &[]), window, cx),
        }
    }

    /// The passage selected in the chat's message, as a citation link on the clipboard (GTK's reader.copy_citation):
    /// the message it's in, the words before it, the passage.
    fn copy_citation(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::record::transcripts::plain_words;
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else { return };
        let picked = gpui_kit::text::selected_as_written(window.window_handle().window_id(), cx);
        let found = picked.and_then(|(view, passage)| {
            // (this chat's own message: a selection left in another chat's names none of these)
            let at = (0..c.records.items.len()).position(|i| said_view(&view, c, i))?;
            let it = &c.records.items[at];
            // (its words: any white space one space, the words before it found so too)
            let passage = plain_words(&passage);
            let text = plain_words(it.passages());
            let before = text.find(&passage).map(|at| text[..at].to_string()).unwrap_or_default();
            let session = Path::new(&c.chat.path).file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
            Some(citation_link(&session, it.id().unwrap_or(""), &before, &passage))
        });
        match found {
            Some(link) => {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(link));
                self.toast(say("record.citation_copied", &[]), window, cx);
            }
            None => self.toast(say("record.cite_first", &[]), window, cx),
        }
    }

    /// ⌘D (Ctrl+D) in a chat: the passage selected kept on the notebook shown's Bookmarks page (made if it isn't
    /// there), its chat as its source (BaudeInternal#621, client_core::record::bookmarks::add_to_notebook).
    fn bookmark_passage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::record::bookmarks::{Bookmark, Source, add_to_notebook};
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else { return };
        let picked = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx);
        let passage = picked.and_then(|(view, passage)| {
            (0..c.records.items.len()).any(|i| said_view(&view, c, i)).then_some(passage)
        });
        let Some(passage) = passage.filter(|p| !p.trim().is_empty()) else {
            return self.toast(say("bookmarks.nothing_selected", &[]), window, cx);
        };
        let session = Path::new(&c.chat.path).file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_string();
        let bookmark = Bookmark::new(passage.trim(), "", Some(Source::chat(&c.chat.title, &session)));
        let Some(book) = self.notebook_mut() else {
            return self.toast(say("record.bookmark_where", &[]), window, cx);
        };
        let name = book.full_name();
        add_to_notebook(book, &bookmark);
        self.save_now();
        self.reread_notes(window, cx);
        self.toast(say("bookmarks.added_notebook", &[("notebook", name.into())]), window, cx);
        cx.notify();
    }

    fn copy_transcript(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else {
            self.toast(say("record.no_chat_open", &[]), window, cx);
            return;
        };
        // (Baude's report of it (client_core::transcript_report, Baude's Copy Transcript for an Issue): App Record,
        // the chat, its session, model, host and folder, then each message and tool call with when, what's too long
        // cut: P791-2)
        use client_core::transcript_report::{self as report, ReportEntry};
        let chat = c.chat.clone();
        let entries: Vec<ReportEntry> = std::fs::read(&chat.path)
            .unwrap_or_default()
            .split(|b| *b == b'\n')
            .filter_map(|line| serde_json::from_slice(line).ok())
            .collect();
        let model = entries.iter().rev().find_map(|e| e.message.as_ref()?.model.clone()).unwrap_or_else(|| "default".into());
        let session = Path::new(&chat.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let mut head = report::head(
            Some(&session),
            &model,
            None,
            None,
            "",
            &client_core::host_filter::this_machine(),
            None,
            &chat.cwd,
            "",
            None,
            &[],
        );
        if let Some(app) = head.first_mut() {
            app.1 = "Record".into();
        }
        head.insert(1, ("Chat".into(), chat.title.clone()));
        let text = report::report(&head, entries, report::REPORT_MOST);
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        self.toast(say("window.transcript_copied", &[]), window, cx);
    }

    fn ask_export(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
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
        let heading = say("record.export", &[("name", name.as_str().into())]);
        window.open_dialog(cx, move |dialog, window, cx| {
            let (extras2, notebooks, name, me) =
                (extras.clone(), notebooks.clone(), name.clone(), me.clone());
            let on = *extras.read(cx);
            let toggled = extras.clone();
            Alert {
                heading: heading.clone().into(),
                body: Some(
                    // (its tip what the glossary and the chats are)
                    div()
                        .id("extras-tip")
                        .tooltip(|window, cx| {
                            gpui_kit::tooltip::Tooltip::new(say("record.extras_tip", &[]))
                            .build(window, cx)
                        })
                        .child(
                            gpui_kit::checkbox::Checkbox::new("extras")
                                .label(say("record.extras", &[]))
                                .checked(on)
                                .on_click(move |v, _, cx| {
                                    toggled.update(cx, |x, cx| {
                                        *x = *v;
                                        cx.notify();
                                    })
                                }),
                        )
                        .into_any_element(),
                ),
                tall: 20.,
                cancel: say("common.cancel", &[]).into(),
                ok: say("record.export_button", &[]).into(),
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
                        // (Settings, if it was asked from there, closed: what's said is said over the window)
                        let _ = me.update(cx, |this, cx| {
                            this.settings_open = false;
                            cx.notify();
                        });
                        let r = cx
                            .background_executor()
                            .spawn(async move {
                                export_zip(&path, &notebooks, with).map_err(|e| e.to_string())
                            })
                            .await;
                        let said = match r {
                            Ok(()) => say("record.exported", &[("path", shown.to_string().into())]),
                            Err(e) => say("record.couldnt_export", &[("why", e.into())]),
                        };
                        let _ = me.update(cx, |_, cx| {
                            if let Some(w) = cx.windows().first() {
                                let _ = w.update(cx, |_, window, cx| {
                                    window.push_notification(toast_of(said), cx)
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

    fn reading_shortcuts(&self, window: &Window, cx: &App) -> bool {
        let meta = self.right_open && self.right_page == 0;
        match self.tabs.get(self.selected) {
            Some(Tab::Note(_) | Tab::Chat(_)) => true,
            Some(Tab::Code(tab)) => meta && !gpui::Focusable::focus_handle(tab.view.read(cx), cx).contains_focused(window, cx),
            _ => meta,
        }
    }

    fn reading_zoom(&self) -> f32 {
        self.store.reading_zoom(self.res_settings.zoom_default()) as f32
    }

    fn zoom_reading(&mut self, step: Option<f64>, cx: &mut Context<Self>) {
        self.store.zoom_by(step, self.res_settings.zoom_default());
        self.save_soon(cx);
        // Keep a byte inside the first visible line in place across rewrapping.
        if let Some(Tab::Note(note)) = self.tabs.get(self.selected) {
            let scroll = self.note_scroll.clone();
            let input = note.text.clone();
            let top = scroll.bounds().top();
            let text = input.read(cx);
            let at = text.index_for_mouse_position(gpui::point(scroll.bounds().left(), top + px(1.)));
            if scroll.offset().y < px(0.) && let Some(before) = text.bounds_for_offset(at) {
                self.zoom_anchor = Some((input, at, before.top(), scroll.offset().y, 3));
            }
        }
        cx.notify();
    }

    /// Recompute from the original base on both local and external writes.
    fn apply_sizes(&mut self) {
        use client_core::prefs::Scale;
        let settings = &self.res_settings;
        self.metrics = self.base_metrics.with_text_scale(settings);
        self.body = self.metrics.body;
        gpui_kit::set_display_scale(settings.scale(Scale::Text) as f32, settings.scale(Scale::Icon) as f32);
        gpui_kit::inner_scroll::set_code_wraps(settings.flag(client_core::prefs::Flag::CodeWrap));
    }

    /// ☰ → Settings… (⌘,): Record's Settings, drawn as Baude's (frontend_gpui::prefs_kit: its dialog, its groups of
    /// boxed rows, its switch, drop-down and spin rows; owner, 2026-12-16: "same as Baude"), over Record's window;
    /// the exports' sizes worked out meanwhile.
    fn settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use frontend_gpui::host_pages::HostPagesOps as _;
        if !self.settings_open {
            self.begin_settings();
        }
        self.proofing_status(cx);
        self.settings_open = true;
        self.page_shown(window, cx);
        // (each second while it's open: Telemetry's reads, Subscriptions' usage again, as Baude's)
        if !self.settings_ticking {
            self.settings_ticking = true;
            cx.spawn(async move |this, cx| {
                let mut n: u64 = 0;
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    n += 1;
                    let going = this.update(cx, |this, cx| {
                        if !this.settings_open {
                            this.settings_ticking = false;
                            return false;
                        }
                        frontend_gpui::host_pages::HostPagesOps::pages_tick(this, n, cx);
                        cx.notify();
                        true
                    });
                    if !matches!(going, Ok(true)) {
                        break;
                    }
                }
            })
            .detach();
        }
        // (Settings → Theme's list: the themes this machine's host keeps)
        {
            use frontend_gpui::resources::ResourcesHost;
            if let Some(here) = self.res_local() {
                self.settings_call::<_, client_core::wire::types::ThemesReply>(
                    &here,
                    client_core::host_ask::themes_msg(),
                    cx,
                    |this, reply, _| this.themes = reply.ok(),
                );
            }
        }
        let mut wanted: Vec<(bool, String, Vec<Notebook>)> = Vec::new();
        if let Some(n) = self.notebook() {
            wanted.push((false, say("record.export_menu", &[("name", book(false).into())]), vec![n.clone()]));
        }
        wanted.push((true, say("record.export_all", &[("books", book(true).into())]), self.store.notebooks.clone()));
        self.export_rows = wanted.iter().map(|(all, title, _)| (*all, title.clone(), None)).collect();
        for (at, (_, _, notebooks)) in wanted.into_iter().enumerate() {
            let visit = self.host_pages.visit.clone();
            let task = cx.background_executor().spawn(async move { zip_sizes(&notebooks) });
            cx.spawn(async move |this, cx| {
                let (alone, whole) = task.await;
                let said = match whole {
                    Some(whole) => say("record.size_both", &[("size", size_said(alone).into()), ("whole", size_said(whole).into())]),
                    None => say("record.size_alone", &[("size", size_said(alone).into())]),
                };
                let _ = this.update(cx, |this, cx| {
                    if !this.accepts_settings(&visit) { return; }
                    if let Some(row) = this.export_rows.get_mut(at) {
                        row.2 = Some(said);
                    }
                    cx.notify();
                });
            })
            .detach();
        }
        cx.notify();
    }

    /// Record's Settings as Baude's draws its General page: a dialog over the window (its header, its close), then
    /// groups of boxed rows: Full-width text; the version and the backup; Size (Text, Icon and
    /// Global Scale, Baude's settings.json's); the exports.
    fn settings_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        use frontend_gpui::prefs_kit as kit;
        let look = kit::Look::of(cx);
        let close = kit::close_button("record-settings-close").on_click(cx.listener(|this, _, _, cx| {
            this.settings_open = false;
            cx.notify();
        }));
        // (its pages switched as Baude's: General, then the host pages (frontend_gpui::host_pages))
        if let Some(body) = frontend_gpui::host_pages::HostPagesOps::page_body(self, look, window, cx) {
            let page = kit::column().id("record-settings-page").children(body);
            return frontend_gpui::host_pages::HostPagesOps::settings_frame(self, "record-settings", close, page, look, window, cx);
        }
        // (a switch row, as Baude's switch_row)
        let switch_row = |id: &'static str, title: String, subtitle: Option<String>, on: bool, cx: &mut Context<Self>, set: fn(&mut Record, bool)| {
            let sw = kit::switch(SharedString::from(format!("sw-{id}")), on, look).cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                set(this, !on);
                if id == "spelling" { this.refresh_proofing(cx); }
                this.save_now();
                cx.notify();
            }));
            kit::action_row(title, subtitle.map(Into::into), vec![], vec![sw.into_any_element()], look).into_any_element()
        };
        let check = switch_row("spelling", say("proofing.check", &[]), self.proofing.status.clone(), self.store.spell_check, cx, |r,v| r.store.spell_check=v);
        let full = switch_row("full", say("meta_settings.full_width", &[]), None, self.store.full_width, cx, |r, v| r.store.full_width = v);
        // (no Markup visibility: a page's markup shows on the caret's line alone: page_looks::layout)
        let (said, when) = crate::version::version();
        let version = kit::action_row(said, Some(when.into()), vec![], vec![], look).into_any_element();
        let backup = switch_row(
            "backup",
            say("record.extras_backup", &[]),
            Some(short_dir(&backup_zip().to_string_lossy())),
            self.store.backup_all,
            cx,
            |r, v| r.store.backup_all = v,
        );
        let sizes = frontend_gpui::settings_ui::size_rows(self, look, cx);
        // (the exports: rows opening their alert, each its size as it's known)
        let exports: Vec<gpui::AnyElement> = self
            .export_rows
            .clone()
            .into_iter()
            .enumerate()
            .map(|(at, (all, title, size))| {
                kit::row_button(kit::action_row(
                        title,
                        Some(size.unwrap_or_else(|| say("record.size_working", &[])).into()),
                        vec![],
                        vec![kit::icon("adwaita/go-next-symbolic.svg", 16.).text_color(look.dim).into_any_element()],
                        look,
                    ), ("export", at), look)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_open = false;
                        this.ask_export(all, window, cx);
                    }))
                    .into_any_element()
            })
            .collect();
        // (Send Feedback… and Ongoing Feedback: Settings closed first, a capture being of
        // the window, then Baude's own dialog or page: B-78)
        let feedback: Vec<gpui::AnyElement> = [(say("fixes.send_feedback", &[]), false), (say("window.ongoing_feedback", &[]), true)]
            .into_iter()
            .enumerate()
            .map(|(at, (title, fixes))| {
                kit::row_button(kit::action_row(
                        title,
                        None,
                        vec![],
                        vec![kit::icon("adwaita/go-next-symbolic.svg", 16.).text_color(look.dim).into_any_element()],
                        look,
                    ), ("settings-feedback", at), look)
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.settings_open = false;
                        if fixes {
                            this.open_fixes(cx);
                        } else {
                            frontend_gpui::feedback_ui::open(this, window, cx);
                        }
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        // (Meta first, Baude's own (frontend_gpui::settings_ui))
        let meta = frontend_gpui::settings_ui::meta_group(self, look, cx);
        // (Baude's own General rows: Code wrap, Code Font, Accent, Theme, Show in
        // Applications, Auto restart, Notifications (frontend_gpui::settings_ui, B-79, B-80))
        let shared = frontend_gpui::settings_ui::shared_rows(self, false, look, cx);
        let page = kit::column()
            .id("record-settings-page")
            .child(meta)
            .child(kit::group(None, None, [full,check].into_iter().chain(shared).collect(), look))
            .child(kit::group(None, None, vec![version, backup], look))
            .child(kit::group(Some(say("window.size", &[]).into()), None, sizes, look))
            .child(kit::group(None, None, exports, look))
            .child(kit::group(None, None, feedback, look));
        frontend_gpui::host_pages::HostPagesOps::settings_frame(self, "record-settings", close, page, look, window, cx)
    }

    // ---- drawing

    /// The left bar, drawn as Baude's left bar is (frontend_gpui::sidebar_tree's measures, its group headings, its
    /// rows and tree lines): the notebook's pages, each sub-page under its parent; at the foot Notebooks and, while
    /// this machine has any, Bots.
    fn side_bar(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let theme = cx.theme().clone();
        let me = cx.entity();
        let body = self.body;
        let marks = self.page_marks();
        let (order, grey) = self.page_rows(&marks);
        let tints: std::collections::BTreeMap<_,_> = marks.iter().map(|(name, mark)| (name, page_tint(mark, cx))).collect();
        let shown = match self.tabs.get(self.selected) {
            Some(Tab::Note(n)) => Some(n.page.clone()),
            Some(Tab::Deleted(name, _)) => Some(name.clone()),
            _ => None,
        };
        let ink = theme.foreground;
        // (a group's heading, as Baude's: its name small, bold and faint; its + at the end)
        let heading = |inset: f32, label: gpui::AnyElement, plus: Option<gpui::AnyElement>| {
            div()
                .flex()
                .items_center()
                .gap(px(2.))
                .mt(px(tree::HEADER_TOP + tree::SPACE))
                .mr(px(tree::MARGIN))
                .pl(px(inset))
                .pr(px(tree::PAD_H))
                .min_h(px(tree::ROW))
                .child(label)
                .child(div().flex_1())
                .children(plus)
        };
        let title = |text: String, on: bool| {
            div()
                .min_w_0()
                .truncate()
                .text_size(px(body * 0.85))
                .font_weight(gpui::FontWeight::BOLD)
                .text_color(ink)
                .opacity(if on { 0.6 } else { 0.35 })
                .child(text)
        };
        let plus = |id: &'static str, on_click: Box<dyn Fn(&mut Window, &mut App)>| {
            div()
                .id(id)
                .when(id == "new-book", |el| el.tooltip(|window, cx| {
                    let shortcut = if cfg!(target_os = "macos") { "⌘N" } else { "Ctrl+N" };
                    gpui_kit::tooltip::Tooltip::new(say("record.new_book_tip", &[("book", book(false).into()), ("shortcut", shortcut.into())])).build(window, cx)
                }))
                .size(px(24.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(4.))
                .opacity(0.75)
                .cursor_pointer()
                .hover(|s| s.bg(ink.opacity(0.08)))
                .child(gpui_kit::Icon::empty().path("adwaita/list-add-symbolic.svg").size(gpui_kit::icon_pixels(16.).min(px(24.))).text_color(ink))
                .on_click(move |_, window, cx| on_click(window, cx))
                .into_any_element()
        };
        // (a row, as a chat's in Baude's left bar: in from its padding by its depth, its tree's lines over the gap)
        let row = |id: gpui::ElementId, label: String, depth: usize, picked: bool, faint: bool, removed: bool, geometry: tree::Geometry| {
            let inner = tree::line(depth);
            #[cfg(feature = "snapshot")]
            let inner = if label=="Archive" { edits::measured(inner,label.clone()) } else { inner };
            let inner = inner.id(id)
                .rounded(px(6.))
                .when(picked, |el| el.bg(ink.opacity(0.1)))
                .when(!removed, |e| e.hover(|el| el.bg(ink.opacity(0.05))))
                .cursor_pointer()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .when(faint && !removed, |el| el.text_color(theme.muted_foreground))
                        .child(label),
                );
            let segments = geometry.segments(tree::ROW, ink.opacity(0.35));
            (inner, segments)
        };
        use frontend_gpui::sidebar_tree::wrap;
        let m = me.clone();
        let pages_head = heading(
            tree::MARGIN + tree::FOLD_SIZE + 2.,
            title(say("record.pages", &[]), true).into_any_element(),
            Some(plus("new-page", Box::new(move |window, cx| m.update(cx, |this, cx| this.ask_new_page(None, window, cx))))),
        );
        let depths: Vec<usize> = order.iter().map(|n| n.matches(':').count()).collect();
        let mut rows: Vec<gpui::AnyElement> = Vec::new();
        let marker = |kind: &'static str, i: usize, said: String| tree::warning_mark((kind, i), said, theme.muted_foreground);
        let host = self.host_name(&self.hosted.key);
        let book_mark = |id: &str, i: usize, label: &str| {
            let visible: &[String] = if self.current.as_deref() == Some(id) { &order } else { &[] };
            self.hosted.mark(id, label, &host, visible).map(|said| marker("unsent-book", i, said))
        };
        for (i, name) in order.iter().enumerate() {
            let picked = shown.as_deref() == Some(name.as_str());
            let geometry = tree::Geometry::pages(&depths, i);
            let (inner, segments) =
                row(("page", i).into(), self.page_label(name), depths[i], picked, grey.contains(name), matches!(marks.get(name), Some(PageMark::Removed(_))), geometry);
            let refusal = self.current.as_ref().and_then(|id| self.hosted.refusal(id, name));
            let inner = inner.children(refusal.map(|why| marker("unsent-page", i, hosted::unsent_mark(name, why))));
            // (a page Meta pointed at (highlight_pages): marked till the next message)
            let inner = inner.when_some(tints.get(name), |el, tint| el.bg(*tint));
            if let Some(PageMark::Removed(_)) = marks.get(name) {
                let name = name.clone();
                let m = me.clone();
                let removed = tints[&name];
                rows.push(wrap(inner.bg(removed).text_color(theme.danger).line_through().on_click(move |_, _, cx| m.update(cx, |this, cx| {
                    let Some(PageMark::Removed(text)) = this.page_marks().remove(&name) else { return };
                    let at = match this.tabs.iter().position(|t| matches!(t, Tab::Deleted(p, _) if *p == name)) {
                        Some(i) => i,
                        None => this.tabs.len(),
                    };
                    let tab = Tab::Deleted(name.clone(), text.to_owned());
                    if at == this.tabs.len() { this.tabs.push(tab); } else { this.tabs[at] = tab; }
                    this.pick_tab(at, cx);
                    cx.notify();
                })).into_any_element(), segments));
                continue;
            }
            let inner = inner.when(self.meta.lit.contains(name), |el| el.bg(theme.primary.opacity(0.35)));
            let (open, menu_page, me2, m) = (name.clone(), name.clone(), me.clone(), me.clone());
            let inner = inner
                .on_click(move |_, window, cx| m.update(cx, |this, cx| this.open_note(&open, true, window, cx)))
                .context_menu(move |menu, _, _| page_menu(menu, me2.clone(), menu_page.clone()));
            rows.push(wrap(inner.into_any_element(), segments));
        }
        // (the foot's drawer: Notebooks, and Bots beside it while this machine has any (each Bot's docs, a notebook
        // of its own); the Shared notebook among the notebooks)
        let listed = hosted::drawer_bots(&self.hosted.books, &self.drawer.rows);
        let has_bots = !listed.is_empty();
        let on_bots = self.store.showing_bots(has_bots);
        let folded = self.store.books_folded;
        let tab = |id: &'static str, label: String, on: bool| {
            let me = me.clone();
            div()
                .id(id)
                .cursor_pointer()
                .child(title(label, on))
                .on_click(move |_, _, cx| {
                    me.update(cx, |this, cx| {
                        if has_bots {
                            this.store.select_books_tab(id == "bots-tab");
                        } else {
                            this.store.toggle_books();
                        }
                        if id == "bots-tab" {
                            this.read_host(cx);
                        }
                        this.save_soon(cx);
                        cx.notify();
                    })
                })
        };
        let m = me.clone();
        let toggle = me.clone();
        let arrow = tree::fold_button("fold-books", folded, ink)
            .opacity(0.65)
            .on_click(move |_, _, cx| toggle.update(cx, |this, cx| {
                this.store.toggle_books();
                this.save_soon(cx);
                cx.notify();
            }));
        let books_head = heading(
            tree::MARGIN,
            div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(div().flex().items_center().gap(px(2.)).child(arrow).child(tab("books-tab", book(true), !on_bots)))
                .when(has_bots, |el| el.child(tab("bots-tab", say("common.bots", &[]), on_bots)))
                .into_any_element(),
            (!on_bots).then(|| plus("new-book", Box::new(move |window, cx| m.update(cx, |this, cx| this.new_notebook(window, cx))))),
        );
        // (the host picked isn't there, or is deactivated: said over its notebooks, as they were last listed
        // (P211-3))
        let note = self.host_note().map(|said| {
            frontend_gpui::host_list::away_note(said, body * 0.85, &theme).mx(px(tree::MARGIN)).mt(px(tree::SPACE))
        });
        let sidebar = div()
            .w(px(SIDE_WIDTH))
            .h_full()
            .flex()
            .flex_col()
            .children(note)
            .child(pages_head)
            .child(div().id("pages").flex_1().min_h_0().overflow_y_scroll().children(rows))
            .child(div().border_t_1().border_color(theme.border.opacity(0.5)).child(books_head));
        if folded {
            return sidebar.into_any_element();
        }
        // Match the taller list so the header stays put when switching tabs.
        let bots_height: f32 = listed.iter().map(|r| {
            tree::SPACE + if r.depth == 0 { tree::BOT_ROW } else { tree::ROW }
        }).sum();
        let mut books: Vec<(String, String)> = if self.here() {
            self.store.notebooks.iter().map(|n| (n.id.clone(), n.full_name())).collect()
        } else {
            self.hosted.books.iter().filter(|n| !hosted::is_bot_book(&n.id))
                .map(|n| (n.id.clone(), n.full_name())).collect()
        };
        if let Some(shared) = self.hosted.books.iter().find(|b| b.id == hosted::SHARED_BOOK) {
            books.push((shared.id.clone(), hosted::bot_name(shared)));
        }
        let books_height = books.len() as f32 * (tree::ROW + tree::SPACE);
        let drawer_height = (bots_height.max(books_height) + 6.).min(240.);
        let current = self.current.clone();
        let mut list: Vec<gpui::AnyElement> = Vec::new();
        if on_bots {
            // (each Bot as Baude's left bar draws it: its picture shaded into the page, a sub-Bot's smaller under the
            // Bot that started it, the tree's lines joining them)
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
                let face =
                    r.picture.as_ref().and_then(|stamp| self.drawer.faces.get(&(r.session.clone(), stamp.clone())).cloned());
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
                let inner = div()
                    .id(("bot", i))
                    .h(px(height))
                    .px(px(tree::PAD_H))
                    .flex()
                    .items_center()
                    .rounded(px(if top { 10. } else { 6. }))
                    .when(picked, |el| el.bg(ink.opacity(0.1)))
                    .hover(|el| el.bg(ink.opacity(0.05)))
                    .cursor_pointer()
                    .on_click(move |_, window, cx| m.update(cx, |this, cx| this.show(Some(&id), window, cx)))
                    .child(line.children(book_mark(&r.book,i,&r.name)));
                list.push(wrap(inner.into_any_element(), geometry.segments(height, ink.opacity(0.35))));
            }
        } else {
            let flat = vec![0usize; books.len()];
            for (i, (id, name)) in books.into_iter().enumerate() {
                let picked = current.as_deref() == Some(id.as_str());
                let geometry = tree::Geometry::of_depths(&flat, i, |_| 0., |_| 0.);
                let mark = book_mark(&id,i,&name);
                let (inner, segments) = row(("book", i).into(), name, 0, picked, false, false, geometry);
                let inner = inner.children(mark);
                let (m, me2, menu_id) = (me.clone(), me.clone(), id.clone());
                let mine = !hosted::is_bot_book(&id);
                let inner = inner.on_click(move |_, window, cx| m.update(cx, |this, cx| {
                    this.hosted.looked_at(&id);
                    this.show(Some(&id), window, cx);
                }));
                let inner: gpui::AnyElement = if !mine {
                    inner.into_any_element()
                } else {
                    inner
                        .context_menu(move |menu, _, _| book_menu(menu, me2.clone(), menu_id.clone()))
                        .into_any_element()
                };
                list.push(wrap(inner, segments));
            }
        }
        sidebar.child(div().id(if on_bots { "bot-list" } else { "books" })
                .pb(px(6.)).h(px(drawer_height)).overflow_y_scroll().children(list))
            .into_any_element()
    }

    /// The tabs' bar: Baude's own (frontend_gpui::tab_strip), each tab's tip by kind (a page's whole
    /// name, a chat's title and folder, the feedback's, a file's path), its right-click menu Copy Link (Rename… on a
    /// chat's).
    fn tab_strip(&mut self, cx: &mut Context<Self>) -> gpui::AnyElement {
        use frontend_gpui::tab_strip::{TabActions, TabLook};
        let looks: Vec<TabLook> = self
            .tabs
            .iter()
            .map(|tab| {
                let (label, icon, tip): (String, &'static str, String) = match tab {
                    Tab::Note(n) => (self.page_label(&n.page), "adwaita/text-x-generic-symbolic.svg", n.page.clone()),
                    Tab::Chat(c) => (
                        c.chat.title.clone(),
                        "baude/baude-claude-symbolic.svg",
                        format!("{} · {}", c.chat.title, short_dir(if c.chat.cwd.is_empty() { &c.chat.path } else { &c.chat.cwd })),
                    ),
                    Tab::Deleted(page, _) => (short_page(page).into(), "adwaita/text-x-generic-symbolic.svg", page.clone()),
                    Tab::Fixes => (say("window.ongoing_feedback", &[]), "adwaita/mail-send-symbolic.svg", say("window.feedback_tab_tip", &[])),
                    Tab::Code(c) => (
                        std::path::Path::new(&c.path).file_name().map_or_else(|| c.path.clone(), |n| n.to_string_lossy().into_owned()),
                        "adwaita/text-x-generic-symbolic.svg",
                        c.path.clone(),
                    ),
                };
                TabLook { label, icon, tip, closable: true }
            })
            .collect();
        let me = cx.entity();
        let menu = std::rc::Rc::new(move |m: PopupMenu, at: usize, cx: &App| {
            let Some(target) = me.read(cx).tabs.get(at).map(Tab::target) else { return m };
            tab_menu(m, me.clone(), target)
        });
        let actions = TabActions { pick: Self::pick_tab, close: Self::close_tab, moved: Self::move_tab, menu: Some(menu) };
        frontend_gpui::tab_strip::strip(looks, self.selected, cx.entity(), actions, cx)
    }

    // A note uses the last chat selected, including an already-open tab.
    fn remember_reading(&mut self, cx: &mut Context<Self>) {
        let visible = match self.tabs.get(self.selected) {
            // (not the first of those there while the notebook a restart kept, and which tab was shown, is still to come)
            Some(Tab::Chat(c)) if self.coming_back.is_none() => Some(&c.chat),
            _ => None,
        };
        if !self.project.select(visible, &mut self.store.reading) { return; }
        self.name_card = None;
        self.at_last = None;
        self.at_list = None;
        self.issues_asked = None;
        self.issues = None;
        self.panel_probe = None;
        self.reload_project(cx);
    }

    fn reload_project(&mut self, cx: &mut Context<Self>) {
        if let Some(request) = self.project.open() {
            self.load_project(request, cx);
        }
    }

    fn load_project(&mut self, request: client_core::record::reading::Load, cx: &mut Context<Self>) {
        let host = self.own_host().unwrap_or_default();
        let load = cx.background_executor().spawn(async move { request.run(&host) });
        cx.spawn(async move |weak, cx| {
            let (generation, result) = load.await;
            let _ = weak.update(cx, |this, cx| this.names_loaded(generation, result, cx));
        }).detach();
    }

    fn names_loaded(&mut self, generation: u64, result: Loaded, cx: &mut Context<Self>) {
        let old = self.project.folder.clone();
        if !self.project.loaded(generation, result) { return; }
        self.name_card = None;
        if old != self.project.folder {
            self.issues_asked = None;
            self.issues = None;
        }
        self.refresh_pickers(cx);
        if !self.names_asked() { return; }
        if self.catalogue_loading.is_some() { return; }
        self.load_catalogue(None, cx);
    }

    /// The names the folder's host has of it: what it has at once, then the rest (since: when the first were asked for).
    fn load_catalogue(&mut self, since: Option<std::time::Instant>, cx: &mut Context<Self>) {
        use frontend_gpui::resources::ResourcesHost;
        let (folder, place, host) = (self.project.folder.clone(), self.project.place.clone(), self.res_local());
        let client = host.as_ref().and_then(|h| self.network.client(h));
        let (Some(folder), Some(place), Some(host), Some(client)) = (folder, place, host, client) else {
            self.catalogue_loading = None;
            return;
        };
        let connection = client_core::side_panel::signal::live::Host { key: host.clone(), client: Some(client), runtime: self.res_runtime() };
        let generation = self.project.generation;
        if self.catalogue_loading.replace(generation).is_none() {
            frontend_gpui::ui::tick_dots_while(cx, |this: &Self| this.catalogue_loading.is_some());
        }
        let first = since.is_none();
        let since = since.unwrap_or_else(std::time::Instant::now);
        let task = self.res_runtime().spawn_blocking(move || client_core::folder_names::live_names(&folder, place, &host, connection, first));
        cx.spawn(async move |weak, cx| {
            let (names, more) = task.await.unwrap_or_default();
            let on = weak.update(cx, |this, cx| {
                cx.notify();
                if this.project.generation != generation {
                    if !this.project.loading && this.names_asked() {
                        this.load_catalogue(None, cx);
                    }
                    return false;
                }
                if !names.is_empty() && names != this.project.names {
                    this.project.names = names;
                    this.refresh_pickers(cx);
                }
                more == Some(true) && since.elapsed() < client_core::folder_names::PATIENCE
            }).unwrap_or(false);
            if on && !first {
                cx.background_executor().timer(client_core::folder_names::AGAIN).await;
            }
            let _ = weak.update(cx, |this, cx| {
                // (the folder changed meanwhile: its own ask is on)
                if this.catalogue_loading != Some(generation) { return; }
                if on && this.names_asked() {
                    return this.load_catalogue(Some(since), cx);
                }
                this.catalogue_loading = None;
                cx.notify();
            });
        }).detach();
    }

    /// The chats and the folder's names, as @ finds them.
    fn names_space(&self) -> (Vec<client_core::ref_search::RefItem>, String) {
        let (mut items, host) = self.network.read(|app| client_core::ref_search::chats_space(app, None));
        items.extend(self.project.names.iter().cloned());
        (items, host)
    }

    /// Whether a list of names is up.
    fn names_asked(&self) -> bool {
        self.palette.is_some() || self.at_list.as_ref().is_some_and(|l| l.mark == '@')
    }

    fn refresh_pickers(&mut self, cx: &mut Context<Self>) {
        use frontend_gpui::palette::PaletteHost;
        if self.palette.is_some() {
            let (items, host) = self.palette_space();
            if let Some(p) = self.palette.as_mut() { p.replace_items(items, host); }
        }
        if let Some(list) = self.at_list.as_mut().filter(|l| matches!(l.mark, '@' | '#')) {
            list.refresh = true;
            self.at_last = None;
        }
        cx.notify();
    }

    // Only the visible viewers need a periodic stat. A changed folder invalidates the names too.
    fn check_panel_folder(&mut self, cx: &mut Context<Self>) {
        if self.project.loading { return; }
        let Some(chat) = self.chat_read().cloned() else { return };
        let generation = self.project.generation;
        let probe = cx.background_executor().spawn(async move {
            let len = std::fs::metadata(&chat.path).map_or(0, |m| m.len());
            (chat.folder(), len)
        });
        cx.spawn(async move |weak, cx| {
            let (folder, len) = probe.await;
            let _ = weak.update(cx, |this, cx| {
                if this.project.generation != generation { return; }
                if this.project.folder != folder { this.reload_project(cx); }
                if this.panel_probe != Some(len) {
                    this.panel_probe = Some(len);
                    cx.notify();
                }
            });
        }).detach();
    }

    /// A tab clicked: shown, the line being written in the one left taken in and let go of.
    fn pick_tab(&mut self, at: usize, cx: &mut Context<Self>) {
        self.selected = at;
        self.remember_reading(cx);
        self.keep_open(cx);
    }

    /// Observe the text view's own selection. Copy, Cite and Bookmark continue
    /// to use that live selection even after the composer has kept a passage.
    fn quote_selected(&mut self, ev: &gpui::MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.button != gpui::MouseButton::Left { return; }
        let Some(start) = self.meta.reading.take() else { return };
        if !self.right_open || self.right_page != 0 { return; }
        let Some(Tab::Chat(chat)) = self.tabs.get(self.selected) else { return };
        let add = self.meta.adding && self.meta.passages.chat.as_ref().is_some_and(|c| c.path == chat.chat.path)
            && self.meta.passages.page.is_none() && self.meta.marks.count() == self.meta.passages.picks.len();
        let live = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx)
            .filter(|(view, _)| (0..chat.records.items.len()).any(|i| said_view(view, chat, i)));
        let marks = &self.meta.marks;
        let quote = &mut self.meta.passages;
        if let Some((view, words)) = live.filter(|(_, t)| (start != ev.position || ev.click_count > 1) && t.trim().chars().count() > 2) {
            let Some(removed) = marks.replace_intersections(&view, add) else { return };
            if !add {
                *quote = client_core::record::meta::Passages::of_chat(&chat.chat);
                self.meta.restored = false;
            } else {
                for index in removed { quote.remove(index); }
            }
            let count = quote.picks.len();
            quote.pick(&words, true);
            if quote.picks.len() > count { marks.keep(&quote.picks[count]); }
        } else if add {
            if let Some(index) = marks.remove_at(ev.position) {
                quote.remove(index);
            }
        }
        cx.notify();
    }

    fn page_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        // (Signal for the chat shown, as Baude's chat's: its names linked in its replies once known (B-48); signal-on, a
        // scene's: its switches on, for a shot of them)
        frontend_gpui::signal_ui::enter(cx.entity_id());
        frontend_gpui::signal_ui::window(self, cx);
        frontend_gpui::signal_ui::show_view(self, window, cx);
        if let Some(at) = self.scene.iter().position(|s| s == "signal-on")
            && matches!(self.tabs.get(self.selected), Some(Tab::Chat(_)))
        {
            self.scene.remove(at);
            frontend_gpui::signal_ui::set_signal(self, Some(true), Some(true), false, cx);
        }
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
                let (title, page, text) = (n.title.clone(), n.page.clone(), n.text.clone());
                // (its links to pages with nothing on them yet: grey, not in the accent (P150-1))
                let empty = n.empty.clone();
                if let Some(book) = self.notebook() {
                    let all = book.page_names();
                    let value = text.read(cx).value().to_string();
                    let mut set = std::collections::BTreeSet::new();
                    for line in value.split('\n') {
                        for (_, to) in client_core::markdown_page::links(line) {
                            if let client_core::markdown_page::LinkTo::Page(name) = to {
                                let target = page_target(&page, &name, &all);
                                if target != HOME && book.pages.get(&target).is_none_or(|t| t.trim().is_empty()) {
                                    set.insert(name);
                                }
                            }
                        }
                    }
                    *empty.borrow_mut() = set;
                }
                if let Some(at) = self.scene.iter().position(|s| s.starts_with("edit:")) {
                    // (edit:LINE: the note written in, its caret at that line's end)
                    let ask = self.scene.remove(at);
                    let line: usize = ask["edit:".len()..].parse().unwrap_or(0);
                    text.update(cx, |t, cx| {
                        let value = t.value().to_string();
                        let end = value.split('\n').take(line + 1).map(|l| l.len() + 1).sum::<usize>().saturating_sub(1);
                        t.set_cursor(end.min(value.len()), window, cx);
                    });
                    // (after the window's own first focus, which is put off to the end of this draw)
                    let text = text.clone();
                    window.defer(cx, move |window, cx| text.update(cx, |t, cx| t.focus(window, cx)));
                }
                // (title:TEXT: TEXT typed over the page's title, as a hand would (its row and tab follow it: P247-1))
                if let Some(at) = self.scene.iter().position(|s| s.starts_with("title:")) {
                    let typed = self.scene.remove(at)["title:".len()..].to_owned();
                    let title = title.clone();
                    cx.spawn_in(window, async move |_, cx| {
                        cx.background_executor().timer(std::time::Duration::from_millis(400)).await;
                        let _ = title.update_in(cx, |t, window, cx| {
                            let end = t.value().len();
                            t.replace_range(0..end, typed, window, cx);
                        });
                    })
                    .detach();
                }
                // (at:QUERY, after edit:LINE: an @ typed at the caret, then QUERY after it, as typing would: @'s list up;
                // at:+QUERY and at:#QUERY, + and #'s)
                else if let Some(at) = self.scene.iter().position(|s| s.starts_with("at:")) {
                    let query = self.scene.remove(at)["at:".len()..].to_owned();
                    let text = text.clone();
                    cx.spawn_in(window, async move |_, cx| {
                        // (at:+QUERY, at:#QUERY: + or # typed instead of @)
                        let (mark, query) = match query.chars().next() {
                            Some(c @ ('+' | '#')) => (c.to_string(), query[1..].to_owned()),
                            _ => ("@".to_owned(), query),
                        };
                        for piece in [mark, query] {
                            cx.background_executor().timer(std::time::Duration::from_millis(300)).await;
                            let _ = text.update_in(cx, |t, window, cx| {
                                let at = t.cursor();
                                t.replace_range(at..at, piece, window, cx);
                            });
                        }
                    })
                    .detach();
                }
                // (heading-key:KEY[:shift], after edit:LINE: what Alt and that arrow does there (page_editor::heading_key),
                // for a shot of it: a snapshot's window never has the keyboard, so a key sent it reaches nothing)
                else if let Some(at) = self.scene.iter().position(|s| s.starts_with("heading-key:")) {
                    let asked = self.scene.remove(at);
                    let mut parts = asked["heading-key:".len()..].split(':');
                    let key = parts.next().unwrap_or_default().to_owned();
                    let shift = parts.next() == Some("shift");
                    let text = text.clone();
                    cx.defer_in(window, move |_, window, cx| {
                        page_editor::heading_key(&text, &key, shift, window, cx);
                    });
                }
                let me = cx.entity().downgrade();
                // (@'s list over the page as an @word's typed, Baude's own (frontend_gpui::ref_list): B-52)
                self.at_follow(&text, &page, cx);
                let at_pop = frontend_gpui::ref_list::view(self, &text, window, cx);
                let body = page_editor::view("note-text", &text, self.body * self.reading_zoom(), true, move |to, window, cx| {
                    let _ = me.update(cx, |this, cx| this.follow(to, window, cx));
                });
                let hover = text.clone();
                // (Up on the text's first line: into the title, at the letter nearest straight above the caret (P93-1,
                // P94-1); not with Shift (a selection's), nor while @, + or #'s list is up)
                let (up_text, up_title, up_page) = (text.clone(), title.clone(), page.clone());
                let body = div()
                    .capture_action(cx.listener(|this, _: &gpui_kit::input::IndentInline, window, cx| {
                        if this.review_key(true, window, cx) { cx.stop_propagation(); }
                    }))
                    .capture_action(cx.listener(|this, _: &gpui_kit::input::Escape, window, cx| {
                        if this.review_key(false, window, cx) { cx.stop_propagation(); }
                    }))
                    .capture_action(cx.listener(move |this, _: &gpui_kit::input::MoveUp, window, cx| {
                    if up_page == HOME || this.at_list.as_ref().is_some_and(|l| !l.shown.is_empty()) {
                        return;
                    }
                    // (the first line as it's drawn: a long first paragraph wraps, and Up on its lower rows stays in it)
                    let (on_first, caret_x) = {
                        let t = up_text.read(cx);
                        let value = t.value();
                        let at = t.cursor().min(value.len());
                        let (caret, top) = (t.bounds_for_offset(at), t.bounds_for_offset(0));
                        let first_row = match (caret, top) {
                            (Some(c), Some(t)) => (c.origin.y - t.origin.y).abs() < c.size.height / 2.,
                            _ => !value[..at].contains('\n'),
                        };
                        (first_row, caret.map(|b| b.origin.x))
                    };
                    if !on_first {
                        return;
                    }
                    let to = up_title.read(cx).bounds_for_offset(0).zip(caret_x).map(|(b, x)| {
                        up_title.read(cx).index_for_mouse_position(gpui::point(x, b.origin.y + b.size.height / 2.))
                    });
                    up_title.update(cx, |t, cx| {
                        let end = t.value().len();
                        t.set_cursor(to.unwrap_or(end).min(end), window, cx);
                        t.focus(window, cx);
                    });
                    cx.stop_propagation();
                })).child(body);
                let body = frontend_gpui::ref_list::keys(div().id("note-at-keys").child(body), &text, cx)
                    // (the pointer over an @name: its card (B-52))
                    .on_mouse_move(cx.listener(move |this, ev: &gpui::MouseMoveEvent, _, cx| this.hover_name(&hover, ev.position, cx)))
                    .children(at_pop)
                    .into_any_element();
                let proposals = self.review_rows(&text, &page, window, cx);
                let body = div().relative().w_full().child(body).children(proposals);
                // (the page's name over it: large and heavy, its line as tall as its
                // letters so nothing under them is cut off)
                let tint = self.page_marks().get(&page).map(|mark| page_tint(mark, cx));
                let title_size = 26. * self.scale;
                div()
                    .id("note")
                    .size_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.note_scroll)
                    .child(
                        width(div(), 820.)
                            .px(px(22.))
                            .pt(px(8.))
                            .pb(px(40.))
                            .min_h_full()
                            .flex()
                            .flex_col()
                            .text_color(theme.foreground)
                            .child(
                                div()
                                    .when_some(tint, |el, color| el.bg(color))
                                    // (Escape in the title: its name back as it was (P247-1); Down or Enter into the text)
                                    .capture_action(cx.listener({
                                        let (title, page) = (title.clone(), page.clone());
                                        move |this, _: &gpui_kit::input::Escape, window, cx| {
                                            this.title_live = None;
                                            let own = short_page(&page).to_string();
                                            title.update(cx, |t, cx| t.set_value(own, window, cx));
                                            cx.stop_propagation();
                                            cx.notify();
                                        }
                                    }))
                                    .child(Input::new(&title)
                                    .appearance(false)
                                    .disabled(page == HOME)
                                    .text_size(px(title_size))
                                    .line_height(px(title_size * 1.35))
                                    .font_weight(gpui::FontWeight::EXTRA_BOLD)
                                    .h_auto()
                                    .py(px(4.))
                                    .px_0()),
                            )
                            .child(body)
                            // (the rest of the page: a click there writes at the end)
                            .child(
                                div().id("page-end").flex_1().min_h(px(40.)).cursor_text().on_click({
                                    let text = text.clone();
                                    move |_, window, cx| {
                                        text.update(cx, |t, cx| {
                                            t.set_cursor(t.text().len(), window, cx);
                                            t.focus(window, cx);
                                        })
                                    }
                                }),
                            ),
                    )
                    .into_any_element()
            }
            Some(Tab::Code(c)) => {
                let (path, view) = (c.path.clone(), c.view.clone());
                self.code_page(path, view, cx)
            }
            Some(Tab::Deleted(page, text)) => {
                let color = page_tint(&PageMark::Removed(""), cx);
                let body = div().bg(color).line_through().child(
                    gpui_kit::text::TextView::markdown("removed-body", text.clone(), window, cx).selectable(true),
                );
                #[cfg(feature = "snapshot")]
                let body = edits::measured(body, "removed-body".into());
                div().id("removed-page").size_full().overflow_y_scroll()
                    .child(width(div(), 820.).p(px(22.)).flex().flex_col().gap(px(8.))
                        .child(div().bg(color).text_size(px(26. * self.scale)).line_through().child(short_page(page).to_owned()))
                        .child(body))
                    .into_any_element()
            }
            Some(Tab::Fixes) => div()
                .id("fixes")
                .size_full()
                .flex()
                .child(frontend_gpui::fixes_ui::view(self, window, cx))
                .into_any_element(),
            Some(Tab::Chat(c)) => {
                let (weak, metrics) = (cx.entity().downgrade(), self.metrics.zoomed(self.reading_zoom()));
                // (its find bar, told what the chat says as it's drawn; another chat's let go of)
                let find = self.chat_find.as_ref().filter(|(path, _)| *path == c.chat.path).map(|(_, find)| find.clone());
                if let Some(find) = &find {
                    let said = c.records.items.iter().enumerate().map(|(i, it)| match it {
                        Said::User { text, .. } | Said::Assistant { text, .. } | Said::Start { text, .. }
                        | Said::Note { text, .. } => text.as_str().into(),
                        // (its summary's, while it's open)
                        Said::Compact { .. } if c.summaries.contains(&summary_key(it, i)) => it.passages().into(),
                        Said::Compact { .. } => "".into(),
                    });
                    let scroller = frontend_gpui::chat_find::Scroller::Page(self.chat_scroll.clone());
                    find.update(cx, |find, cx| find.read(scroller, said, false, window, cx));
                }
                let marks = (self.right_open && self.right_page == 0).then(|| self.meta.marks.clone());
                self.meta.marks.begin_frame();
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
                                        TextView::markdown(said_id(c, i), text.clone(), window, cx)
                                            .links_from(found_links).picture_lines(true).selectable(true).passage_marks(marks.clone()),
                                    ),
                            )
                            .into_any_element(),
                        // (a reply's names linked as Signal links them, as Baude's chat draws them (B-48); none
                        // with Signal off)
                        Said::Assistant { text, .. } => {
                            let names = frontend_gpui::signal_ui::names(text, &weak, cx);
                            let body = TextView::markdown(said_id(c, i), text.clone(), window, cx)
                                .shared_selection(cfg!(feature = "snapshot") && self.scene.iter().any(|s| s == "shared-wrap"))
                                .links_from(found_links).names(names).picture_lines(true).selectable(true).passage_marks(marks.clone()).red_words(c.unexplained.of(i, text));
                            div().px(px(2.)).py_1().child(body).into_any_element()
                        }
                        Said::Start { text, .. } => {
                            let said = TextView::markdown(said_id(c, i), text.clone(), window, cx)
                                .links_from(found_links).picture_lines(true).selectable(true).passage_marks(marks.clone())
                                .into_any_element();
                            let prompt = chat_marks::start_prompt(("start-prompt", i), Vec::new(), said, metrics.body, window, cx);
                            div().px(px(2.)).py_1().child(prompt).into_any_element()
                        }
                        Said::Note { text, failed, .. } => div()
                            .text_sm()
                            .text_color(if *failed {
                                theme.danger
                            } else {
                                theme.muted_foreground
                            })
                            .child(gpui_kit::text::findable(said_id(c, i), text.clone()))
                            .into_any_element(),
                        Said::Compact { compaction, .. } => {
                            let key = summary_key(it, i);
                            let open = c.summaries.contains(&key);
                            let summary = compaction.summary.as_ref().filter(|s| !s.is_empty()).map(|summary| {
                                let said = open.then(|| {
                                    TextView::markdown(said_id(c, i), summary.clone(), window, cx)
                                        .links_from(found_links).picture_lines(true).selectable(true).passage_marks(marks.clone()).into_any_element()
                                });
                                let (me, toggled) = (weak.clone(), key.clone());
                                let toggle = move |_: &mut Window, cx: &mut gpui::App| {
                                    let _ = me.update(cx, |this, cx| {
                                        if let Some(Tab::Chat(c)) = this.tabs.get_mut(this.selected) && !c.summaries.remove(&toggled) {
                                            c.summaries.insert(toggled.clone());
                                        }
                                        cx.notify();
                                    });
                                };
                                chat_marks::folded_summary(format!("summary:{key}"), compaction, said, metrics.body, toggle, cx)
                            });
                            let open = (open && summary.is_some()).then_some(key);
                            chat_marks::compact_mark(i, compaction, summary, open, metrics.body, cx).px(px(2.)).into_any_element()
                        }
                    })
                    .collect();
                let items: Vec<gpui::AnyElement> = match &find {
                    Some(find) => {
                        let find = find.read(cx);
                        items.into_iter().enumerate().map(|(i, item)| find.mark(i, item, cx)).collect()
                    }
                    None => items,
                };
                // (nothing said in it yet: said so, as GTK's reader's status page)
                if items.is_empty() {
                    return div()
                        .size_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xl()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(theme.muted_foreground)
                        .child(say("record.nothing_said", &[]))
                        .into_any_element();
                }
                // (each message a child of what scrolls, so a citation's can be scrolled to: as wide as the column)
                // (only in its own chat; its message at the top of the view, not just in it; read and not there: let go)
                // (a compaction's: its summary opened first, the passage is in it)
                let cited = self.cited.as_ref().filter(|(path, _)| *path == c.chat.path).map(|(_, message)| {
                    c.records.items.iter().position(|it| it.id() == Some(message.as_str()))
                });
                let folded = cited.flatten().map(|ix| (&c.records.items[ix], ix))
                    .filter(|(it, _)| matches!(it, Said::Compact { compaction, .. } if compaction.summary.is_some()))
                    .map(|(it, ix)| summary_key(it, ix))
                    .filter(|key| !c.summaries.contains(key));
                if let Some(key) = folded {
                    let me = weak.clone();
                    cx.defer(move |cx| {
                        let _ = me.update(cx, |this, cx| {
                            if let Some(Tab::Chat(c)) = this.tabs.get_mut(this.selected) {
                                c.summaries.insert(key);
                            }
                            cx.notify();
                        });
                    });
                } else if let Some(found) = cited {
                    self.cited = None;
                    if let Some(ix) = found {
                        self.chat_scroll.scroll_to_top_of_item(ix);
                    }
                }
                let place = self.chat_place.clone();
                let chat = div()
                    .id("chat")
                    .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, ev: &gpui::MouseDownEvent, _, _| {
                        this.meta.reading = Some(ev.position);
                        this.meta.adding = ev.modifiers.control || ev.modifiers.platform;
                        if !this.meta.adding && !this.meta.restored { this.meta.marks.clear(); }
                    }))
                    .capture_any_mouse_up(cx.listener(Self::quote_selected))
                    .on_mouse_up_out(gpui::MouseButton::Left, cx.listener(Self::quote_selected))
                    .text_size(px(metrics.body))
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scroll()
                    .track_scroll(&self.chat_scroll)
                    .flex()
                    .flex_col()
                    .items_center()
                    .pt(px(16.))
                    .pb(px(32.))
                    .gap(px(14.))
                    .children(items.into_iter().map(|item| {
                        let row = width(div(), 760.).relative().pr(px(20.)).child(item);
                        let Some(marks) = marks.clone() else { return place.row(row.pl(px(20.))) };
                        place.row(row.pl(px(40.)).child(gpui::canvas(
                            |_, _, _| (),
                            move |bounds, _, window, cx| marks.paint_labels(bounds, window, cx),
                        ).absolute().left(px(2.)).top_0().w(px(36.)).h_full()))
                    }));
                // (its place kept as a bar beside it slides, is dragged, opens or shuts)
                let chat = self.chat_place.around(&c.chat.path, &self.chat_scroll, chat).into_any_element();
                // (folded from there: its mark at the top)
                let chat = chat_marks::pinned(chat, theme.list, metrics.body, move |open, _, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if let Some(Tab::Chat(c)) = this.tabs.get_mut(this.selected) {
                            c.summaries.remove(&open.key);
                        }
                        this.chat_scroll.scroll_to_top_of_item(open.index);
                        cx.notify();
                    });
                })
                .w_full()
                .flex_1()
                .min_h_0();
                div().size_full().flex().flex_col().children(find).child(chat).into_any_element()
            }
            None => div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(theme.muted_foreground)
                .child(if self.current.is_none() {
                    say("record.make_book", &[("book", book(false).into())])
                } else {
                    String::new()
                })
                .into_any_element(),
        }
    }
}

impl Render for Record {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        frontend_gpui::large_view::new_frame();
        // The input records its new line bounds in paint. Defer from this
        // render rather than guessing when a display callback will run.
        if let Some((input, at, before, expected, remaining)) = self.zoom_anchor.take() {
            cx.defer_in(window, move |this, _, cx| {
                if matches!(this.tabs.get(this.selected), Some(Tab::Note(n)) if n.text == input)
                    && let Some(after) = input.read(cx).bounds_for_offset(at)
                {
                    let mut offset = this.note_scroll.offset();
                    // Tables can change height after the first layout pass.
                    // Stop correcting as soon as the reader scrolls independently.
                    if (offset.y - expected).abs() > px(1.) || this.zoom_anchor.is_some() {
                        return;
                    }
                    let shift = before - after.top();
                    if shift.abs() > px(0.5) {
                        offset.y += shift;
                        this.note_scroll.set_offset(offset);
                    }
                    if remaining > 0 {
                        this.zoom_anchor = Some((input, at, before, offset.y, remaining - 1));
                    }
                    if remaining > 0 || shift.abs() > px(0.5) { cx.notify(); }
                }
            });
        }
        #[cfg(target_os = "linux")]
        {
            use client_core::prefs::GeneralSettings as _;
            self.window_logo.sync("record", self.res_settings.accent(), window);
        }
        // (a chat's folder that's gone, a removed worktree, still says whose chat it is)
        let folder = self.project.folder.clone().or_else(|| match self.tabs.get(self.selected) {
            Some(Tab::Chat(open)) => Some(open.chat.cwd.clone()).filter(|cwd| !cwd.is_empty()),
            _ => None,
        });
        frontend_gpui::link_pills::set_place(
            self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone())).zip(folder),
        );
        frontend_gpui::fixes_ui::watch_notes(self, cx);
        if !self.project.loading && let Some(name) = self.project.pending.take() {
            self.resolve_ref(&name, window, cx);
        }
        // (a file clicked on the Files page, or a name's in Signal: its code in a tab; one that isn't to read here
        // (a binary, a very big file) in its app)
        if let Some(wanted) = self.files.update(cx, |files, _| files.take_code()) {
            self.code_wanted = Some(wanted);
        }
        if let Some((path, line)) = self.code_wanted.take()
            && !self.show_code(&path, line, window, cx)
        {
            client_core::side_panel::files::launch(&path, false);
        }
        // (toasts over the bottom of the window, centred: B-58; the Root that
        // draws them is there once the window's drawn)
        if !self.toasts_placed
            && let Some(Some(root)) = window.root::<Root>()
        {
            let list = root.read(cx).notification.clone();
            list.update(cx, |list, cx| {
                list.at_bottom = true;
                cx.notify();
            });
            self.toasts_placed = true;
        }
        // (a name's card, the pointer over its @name in a page (card:NAME, a scene's: shown as the pointer'd show it))
        if let Some(at) = self.scene.iter().position(|s| s.starts_with("card:")) {
            use frontend_gpui::ref_list::AtHost;
            let name = self.scene[at]["card:".len()..].to_owned();
            if let Some(item) = self.names_space().0.into_iter().find(|i| i.surface.eq_ignore_ascii_case(&name)) {
                self.scene.remove(at);
                self.name_card = Some((item, gpui::point(px(460.), px(300.))));
            }
        }
        let name_card = self
            .name_card
            .as_ref()
            .map(|(item, at)| frontend_gpui::ref_list::card(&frontend_gpui::ref_list::Row { item: item.clone(), face: None }, *at, cx));
        let link_menu = self.link_menu.as_ref().map(gpui_kit::menu::MenuAt::view);
        // (a picture opened large, over the dialog it was opened from or under any that opens later)
        let (large, large_over) = {
            use frontend_gpui::large_view::LargeView as _;
            (self.large_view(false, window, cx), self.large_view(true, window, cx))
        };
        // (Signal's popovers over the window: a name's, a lookup's)
        let signal_pops = frontend_gpui::signal_ui::overlay(self, window, cx);
        let settings = self.settings_open.then(|| self.settings_view(window, cx));
        // (⌘K over the window)
        let palette = self.palette.is_some().then(|| {
            let look = frontend_gpui::prefs_kit::Look::of(cx);
            frontend_gpui::palette::PaletteOps::palette_view(self, look, cx)
        });
        // (the host pages' dialogs over Settings (frontend_gpui::host_pages, Baude's): Access's host group editor,
        // Subscriptions' Add Subscription, account forms and Remove)
        let group_editor = self
            .settings_open
            .then(|| {
                use frontend_gpui::host_pages::HostPagesOps;
                let look = frontend_gpui::prefs_kit::Look::of(cx);
                self.group_view(look, cx).or_else(|| self.sub_dialog_view(look, cx))
            })
            .flatten();
        // (☰ → Kubernetes and Databases, Baude's views, over the window while they're open)
        let (kube, databases, docker) = {
            use frontend_gpui::resources::{databases::DatabasesOps, docker::DockerOps, kube::KubeOps};
            (self.kube_view(window, cx), self.databases_view(window, cx), self.docker_view(window, cx))
        };
        // (Send Feedback's dialog or Mark Regions over the window, and the Capture bar at its foot, Baude's own)
        let fb_look = frontend_gpui::prefs_kit::Look::of(cx);
        let feedback = match self.feedback_shown {
            Some(frontend_gpui::feedback_ui::Shown::Note) => Some(frontend_gpui::feedback_ui::dialog(self, fb_look, cx)),
            Some(frontend_gpui::feedback_ui::Shown::Marks) => Some(frontend_gpui::feedback_ui::regions(self, fb_look, cx)),
            None => None,
        };
        let capture_bar = self.feedback.capturing.then(|| frontend_gpui::feedback_ui::capture_bar(self, fb_look, cx));
        // (the menu scene: ☰'s menu, open under its button, the same items its button opens)
        // (menu-family:VIEW: with that view's split row's host list open)
        if let Some(at) = self.scene.iter().position(|s| s == "menu" || s.starts_with("menu-family:")) {
            let ask = self.scene.remove(at);
            self.menu_open = true;
            if let Some(view) = ask.strip_prefix("menu-family:") {
                self.menu_drop = Some(format!("family-{view}"));
            }
        }
        // (the wheel and the pointer over a dialog are its own, never the window's under it)
        let over = |dialog: gpui::AnyElement| div().absolute().inset_0().occlude().child(dialog);
        // (and Tab's stops, the one on top)
        let keys = self.dialog_focus.clone();
        let on_top = move |dialog: gpui::AnyElement| div().absolute().inset_0().occlude().track_focus(&keys).tab_group().child(dialog);
        let app_dialog = self.app_dialog_view(window, cx);
        let top = self.dialogs().last().copied();
        let hold = |dialog: gpui::AnyElement, name: Over| if top == Some(name) { on_top(dialog) } else { over(dialog) };
        // (a dialog opened by its keys with ☰ open: ☰ closes, as a press outside it closes it)
        if self.menu_open && (self.dialogs().len() > self.dialog_keys.open() || gpui_kit::WindowExt::has_active_dialog(window, cx)) {
            (self.menu_open, self.menu_drop) = (false, None);
        }
        let main_menu = self.menu_open.then(|| {
            let rows = self.menu_rows(cx);
            div().absolute().top(px(46.)).right(px(8.)).child(
                frontend_gpui::menu_ui::panel("record-menu", frontend_gpui::menu_ui::width(), cx)
                    .children(rows)
                    .on_mouse_down_out(cx.listener(|this, _, window, cx| {
                        use frontend_gpui::resources::ResourcesHost;
                        if frontend_gpui::menu_ui::over_list(this, window) {
                            return;
                        }
                        this.menu_open = false;
                        this.menu_shut = Some(std::time::Instant::now());
                        if this.menu_drop.take().is_some() {
                            this.res_list_closed(window, cx);
                        }
                        cx.notify();
                    })),
            )
        });
        // (context:page:NAME, context:book, context:tab:N: a right-click menu drawn open where it'd be, for a shot of it)
        if self.scene_menu.is_none()
            && let Some(ask) = self.scene.iter().find_map(|s| s.strip_prefix("context:")).map(str::to_owned)
            && self.current.is_some()
        {
            let me = cx.entity();
            let menu = match ask.split_once(':') {
                Some(("page", page)) => {
                    let page = page.to_owned();
                    PopupMenu::build(window, cx, move |m, _, _| page_menu(m, me, page))
                }
                Some(("tab", at)) => {
                    let at = at.parse().unwrap_or(0);
                    let target = self.tabs.get(at).map(Tab::target).unwrap_or(TabTarget::Feedback);
                    PopupMenu::build(window, cx, move |m, _, _| tab_menu(m, me, target))
                }
                _ => {
                    let id = self.current.clone().unwrap_or_default();
                    PopupMenu::build(window, cx, move |m, _, _| book_menu(m, me, id))
                }
            };
            self.scene_menu = Some(menu);
            self.scene_at = Some(match ask.split_once(':').map(|(k, _)| k) {
                Some("page") => (160., 150.),
                Some("tab") => (420., 100.),
                _ => (160., -1.),
            });
        }
        let scene_menu = self.scene_menu.clone().map(|m| match self.scene_at {
            Some((x, y)) if y < 0. => div().absolute().left(px(x)).bottom(px(60.)).child(m),
            Some((x, y)) => div().absolute().left(px(x)).top(px(y)).child(m),
            None => div().absolute().top(px(52.)).right(px(12.)).child(m),
        });
        if self.reread {
            self.reread_notes(window, cx);
        }
        // (host:NAME, a scene's: that host picked once the network knows it)
        if let Some(at) = self.scene.iter().position(|s| s.starts_with("host:")) {
            let name = self.scene[at]["host:".len()..].to_owned();
            // (once the network lists it, there or not: a host out of reach shows what's said of it)
            if let Some((key, ..)) = self.note_hosts().into_iter().find(|(_, n, _)| *n == name) {
                self.scene.remove(at);
                self.pick_host(key.clone(), window, cx);
                // (deactivate-host: then its menu's Deactivate, as a right-click would (P211-3))
                if let Some(at) = self.scene.iter().position(|s| s == "deactivate-host") {
                    self.scene.remove(at);
                    self.deactivate_host(&key, true, cx);
                }
            }
        }
        let ready = std::mem::take(&mut self.want_first);
        if ready && let Some(name) = self.pending_notebook.take()
            && let Some(id) = self.requested_id(&name)
        {
            self.show(Some(&id), window, cx);
        } else if ready && self.current.is_none() {
            // (this machine's: the notebook open last, else its first; another host's: its first notebook, else its first
            // Bot's docs)
            let first = if self.here() {
                let open = self.store.open.clone().filter(|id| self.store.find(id).is_some());
                open.or_else(|| self.store.notebooks.first().map(|n| n.id.clone()))
            } else {
                self.hosted
                    .books
                    .iter()
                    .find(|n| !hosted::is_bot_book(&n.id))
                    .or_else(|| self.hosted.books.first())
                    .map(|n| n.id.clone())
            };
            self.show(first.as_deref(), window, cx);
        }
        if ready {
            self.tabs_back(false, window, cx);
        }
        self.scrolled_back(window);
        self.focus_drawn(window, cx);
        let theme = cx.theme().clone();
        let viewport = window.viewport_size();
        let bar_h = frontend_gpui::header::HEIGHT;
        let (w, h) = (
            f32::from(viewport.width).max(1.),
            f32::from(viewport.height).max(1.),
        );
        let left = if self.side { SIDE_WIDTH } else { 0. };
        let open = !self.tabs.is_empty();
        // (the right panel placed for this frame: the width it's drawn at, sliding or not, and its pages' width)
        let right_now = self
            .right
            .lay_out(self.right_open, (w - left).max(1.), window);
        let right_w = right_now.map_or(0., |(drawn, _)| drawn);
        if let Some(b) = self.backdrop.as_mut() {
            // (the inside's the stage, home while nothing's open; on glass the left bar,
            // and the inside once something's open in it)
            let stage = baude_scene::Rect {
                x: left,
                y: bar_h,
                width: (w - left - right_w.max(6.)).max(1.),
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
            // (the right panel's pages on glass, as Baude's side panel's)
            if right_w > 0. {
                frost.push(right_panel::frost(w, h, bar_h, right_w));
            }
            b.show(frontend_gpui::scene::View {
                still: cx.reduce_motion(),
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
            // (its key said, as GTK's (C-580))
            .tooltip(say("record.side_tip", &[("shortcut", (if cfg!(target_os = "macos") { "⌘B" } else { "Ctrl+B" }).into())]))
            .on_click(move |_, _, cx| {
                m.update(cx, |this, cx| {
                    this.side = !this.side;
                    cx.notify();
                })
            });
        // (the host whose notebooks are shown, by its name (this machine's local), as Baude's New session has its hosts,
        // right of the notebooks' toggle: picked, its notebooks and its Bots' docs; one out of reach
        // greyed, and saying so once it's picked)
        let hosts = self.note_hosts();
        let picked = self.store.host.clone();
        let host_name = hosts.iter().find(|(k, ..)| *k == picked).map_or(picked.clone(), |(_, n, _)| n.clone());
        let host_me = me.clone();
        let host = Button::new("host")
            .ghost()
            .tooltip(say("hosts.notebook_picker", &[]))
            // (its name, then the arrow, as the gtk-rs window's dropdown)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .child(host_name)
                    .child(gpui_kit::Icon::empty().path("adwaita/pan-down-symbolic.svg").size(gpui_kit::icon_pixels(16.).min(px(24.)))),
            )
            .dropdown_menu(move |menu, _, _| {
                let mut menu = menu;
                for (key, name, alive) in hosts.clone() {
                    let me = host_me.clone();
                    let label = if alive { name } else { format!("{name} ({})", say("host_status.no_answer", &[])) };
                    menu = menu.item(PopupMenuItem::new(label).checked(key == picked).on_click(move |_, window, cx| {
                        me.update(cx, |this, cx| this.pick_host(key.clone(), window, cx))
                    }));
                }
                menu
            });
        let menu_me = me.clone();
        let menu = Button::new("menu")
            .ghost()
            .icon(gpui_kit::Icon::empty().path("adwaita/open-menu-symbolic.svg"))
            .selected(self.menu_open)
            .opens_on_press(self.menu_open, move |_, _, cx| {
                menu_me.update(cx, |this, cx| {
                    // (a press that shut it, as it went down outside: not opened again)
                    let just_shut = this.menu_shut.is_some_and(|at| at.elapsed() < Duration::from_millis(250));
                    this.menu_open = !this.menu_open && !just_shut;
                    cx.notify();
                })
            });
        let title = match &self.dress.title_font {
            Some(font) => self.dress.over_scene(name.clone()).text_color(head_ink).font_family(font.clone()).text_size(px(21.)),
            // (not bold: Record's title is a plain label)
            None => self.dress.over_scene(name.clone()).text_color(head_ink).text_size(px(self.body)),
        };
        // (the right panel's toggle, before ☰: pressed while it's shown, as the left bar's)
        let r = me.clone();
        let right_toggle = Button::new("right")
            .ghost()
            .selected(self.right_open)
            .icon(gpui_kit::Icon::empty().path("adwaita/sidebar-show-right-symbolic.svg"))
            .tooltip(say("window.record_right_tip", &[]))
            .on_click(move |_, _, cx| {
                r.update(cx, |this, cx| {
                    let show = !this.right_open;
                    right_panel::set_open(this, show, cx);
                })
            });
        // (right-click: the host's own menu, another machine's (Deactivate, or Activate for one that is: P211-2), as
        // Baude's New session's hosts have it)
        let host_menu_me = me.clone();
        let host = div().id("host-wrap").child(host).context_menu(move |menu, _, cx| {
            let me = host_menu_me.clone();
            let Some((key, off)) = me.read(cx).host_menu_target() else { return menu };
            let label = if off { say("hosts.activate", &[]) } else { say("hosts.deactivate", &[]) };
            menu.item(PopupMenuItem::new(label).on_click(move |_, _, cx| me.update(cx, |this, cx| this.deactivate_host(&key, !off, cx))))
        });
        let bar = frontend_gpui::header::Header::new()
            .start(toggle)
            .start(host)
            .title(title)
            .end(right_toggle)
            .end(menu);
        let side = if self.side {
            Some(self.side_bar(cx))
        } else {
            None
        };
        let strip = self.tab_strip(cx);
        let page = self.page_view(window, cx);
        let right = right_now.map(|(drawn, full)| {
            let panel = self.right_panel(full, window, cx);
            right_panel::column_with_rule(self, drawn, panel, cx)
        });
        // (on glass over a scene: the view colour kept as much as the skin's glass says, its edge round it; left
        // clear while nothing's open)
        let (inside, edge): (Hsla, Hsla) = match self.dress.glass {
            Some(_) if !open => (gpui::transparent_black(), gpui::transparent_black()),
            Some(glass) => (
                theme.list.opacity(glass.pane),
                frontend_gpui::skin::hsla(glass.edge),
            ),
            None => (theme.list, theme.border),
        };
        let reading_visible = kube.is_none() && databases.is_none() && docker.is_none()
            && settings.is_none() && app_dialog.is_none() && palette.is_none()
            && feedback.is_none() && capture_bar.is_none() && main_menu.is_none();
        right_panel::rule_listeners(div().id("record-root"), cx)
            .size_full()
            .relative()
            .track_focus(&self.focus)
            // (the window's keys, as the gtk-rs window's: Ctrl/⌘+N a notebook, +Shift+L the shown tab's link, +, Settings,
            // +W the tab closed)
            .capture_key_down(cx.listener(move |this, ev: &gpui::KeyDownEvent, window, cx| {
                // (the terminal over the window has its own Cmd+W, Cmd+T…: not the notebook's behind it)
                if this.terminal.as_ref().is_some_and(|t| t.read(cx).over_window()) {
                    return;
                }
                // (a picture open large has the keys: nothing behind it closed or moved)
                if frontend_gpui::large_view::LargeView::lightbox_focus(this, window).is_some() {
                    return;
                }
                // (nor the page's behind a dialog of ☰'s)
                if this.app_dialog.is_some() {
                    return;
                }
                // (Ctrl+Shift+Enter: Maximise the Chat, as Baude's: P344-2)
                if ev.keystroke.key == "enter" && ev.keystroke.modifiers.control && ev.keystroke.modifiers.shift {
                    this.toggle_maximised(cx);
                    cx.stop_propagation();
                    return;
                }
                if right_panel::is_sidebar_key(ev) {
                    this.side = !this.side;
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                // (Ctrl+Alt+B: the right panel shown or hidden, as Baude's side panel)
                if right_panel::is_toggle_key(ev) {
                    let show = !this.right_open;
                    right_panel::set_open(this, show, cx);
                    cx.stop_propagation();
                    return;
                }
                let m = ev.keystroke.modifiers;
                // (F2 alone: the notebook shown renamed, as its list's F2 did, as Baude's list renames a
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
                    ("=" | "+" | "-" | "_" | "0", _) if reading_visible
                        && this.reading_shortcuts(window, cx)
                        && !gpui_kit::WindowExt::has_active_dialog(window, cx) => {
                        let step = match ev.keystroke.key.as_str() {
                            "0" => None,
                            "-" | "_" => Some(-client_core::prefs::ZOOM_STEP),
                            _ => Some(client_core::prefs::ZOOM_STEP),
                        };
                        this.zoom_reading(step, cx);
                    }
                    // (find in the conversation with the keys: Meta's, else the chat read; a page's or a file's own
                    // is its view's)
                    ("f", false) if this.find_here(window, cx) => {}
                    ("n", false) => this.new_notebook(window, cx),
                    // (⌘K: every name, the notes' too, opened where it is)
                    ("k", false) => frontend_gpui::palette::PaletteOps::open_palette(this, "", window, cx),
                    // (Send Feedback…, as Baude's ⌘.; a capture pending: taken)
                    (".", false) => {
                        if this.feedback.capturing {
                            frontend_gpui::feedback_ui::take_capture(this, window, cx);
                        } else {
                            frontend_gpui::feedback_ui::open(this, window, cx);
                        }
                    }
                    // (the notebooks and pages shown or hidden, as its toggle's tip says: even in a page, as GTK's
                    // window-wide shortcut, C-580)
                    ("b", false) => {
                        this.side = !this.side;
                        cx.notify();
                    }
                    ("l", true) => {
                        let at = this.selected;
                        this.copy_link(at, window, cx);
                    }
                    // (a passage selected in a chat: a link to it, found again by its words (GTK's reader))
                    ("c", true) if matches!(this.tabs.get(this.selected), Some(Tab::Chat(_))) => this.copy_citation(window, cx),
                    // (the passage selected bookmarked on the notebook's Bookmarks page (BaudeInternal#621))
                    ("d", false) if matches!(this.tabs.get(this.selected), Some(Tab::Chat(_))) => this.bookmark_passage(window, cx),
                    (",", false) => this.settings(window, cx),
                    ("w", false) if !this.tabs.is_empty() => {
                        let at = this.selected;
                        this.close_tab(at, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
            }))
            // (Esc, once what has the keys has had it)
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                if ev.keystroke.key == "escape" && ev.keystroke.modifiers == gpui::Modifiers::default() && !ev.is_held
                    && !gpui_kit::WindowExt::has_active_dialog(window, cx)
                {
                    match this.dialogs().last() {
                        // (☰, a list open in it first)
                        _ if this.menu_open => {
                            if this.menu_drop.take().is_some() {
                                frontend_gpui::resources::ResourcesHost::res_list_closed(this, window, cx);
                            } else {
                                this.menu_open = false;
                            }
                            cx.notify();
                        }
                        Some(Over::App) => this.close_app_dialog(cx),
                        Some(Over::Settings | Over::Page) => this.escape_settings(window, cx),
                        Some(Over::Feedback) => frontend_gpui::feedback_ui::FeedbackHost::feedback_show(this, None, cx),
                        // (⌘K has its own)
                        Some(Over::Palette) => return,
                        None if this.escape_conversation(window, cx) => {}
                        None => return,
                    }
                    cx.stop_propagation();
                }
            }))
            .on_action(cx.listener(|this, _: &gpui_kit::FocusNext, window, cx| this.tab(true, window, cx)))
            .on_action(cx.listener(|this, _: &gpui_kit::FocusPrev, window, cx| this.tab(false, window, cx)))
            .flex()
            .flex_col()
            .when(self.frame.is_none(), |el| el.bg(theme.background))
            .text_color(ink)
            // (Baude's window's font at its size: frontend_gpui::theme::body_size)
            .font_family(theme.font_family.clone())
            .text_size(px(self.body))
            .children(self.frame.clone().map(frontend_gpui::scene::behind))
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
                            // (its margin the right panel's own while that's shown)
                            .when(right.is_none(), |el| el.mr(px(6.)))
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
                    )
                    .children(right),
            )
            // (☰ → Terminal over the window, while it's shown there)
            .children(self.terminal.clone().filter(|t| t.read(cx).over_window()))
            .children(kube)
            .children(docker)
            .children(databases)
            .children(signal_pops)
            .children(name_card)
            .children(large)
            .children(link_menu)
            // (Settings over the window, drawn as Baude's)
            .children(settings.map(|el| hold(el, Over::Settings)))
            .children(group_editor.map(|el| hold(el, Over::Page)))
            .children(palette.map(|el| hold(el.into_any_element(), Over::Palette)))
            .children(capture_bar)
            .children(feedback.map(|el| hold(el.into_any_element(), Over::Feedback)))
            .children(app_dialog.map(|el| hold(el, Over::App)))
            .children(scene_menu)
            .children(main_menu)
            .children(Root::render_dialog_layer(window, cx))
            .children(large_over)
            .children(Root::render_notification_layer(window, cx))
    }
}

impl Record {
    /// ⌘F in a conversation: Meta's if it has the keys, else the chat read's. false: neither's here.
    fn find_here(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.right_open && self.right_page == 0 && self.meta.focus.contains_focused(window, cx) {
            self.meta_find(window, cx);
            return true;
        }
        self.find_in_chat(window, cx).is_some()
    }

    /// The chat read's find bar opened.
    fn find_in_chat(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<Entity<frontend_gpui::chat_find::ChatFind>> {
        use frontend_gpui::chat_find::{ChatFind, Scroller};
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else { return None };
        let path = c.chat.path.clone();
        let open = self.chat_find.as_ref().filter(|(of, _)| *of == path).map(|(_, find)| find);
        let selected = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx).map(|(_, text)| text);
        let find = ChatFind::open(open, Scroller::Page(self.chat_scroll.clone()), selected, window, cx, |this: &mut Self, gone| {
            this.chat_find.take_if(|(_, find)| find == gone);
        });
        self.chat_find = Some((path, find.clone()));
        Some(find)
    }

    /// Esc in a conversation: Meta's find, its revert or its answer, else the chat read's find.
    fn escape_conversation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let in_meta = self.meta.focus.contains_focused(window, cx);
        let find = if in_meta { self.meta.find.clone() } else {
            // (the chat shown's only: another tab's isn't seen)
            let shown = match self.tabs.get(self.selected) { Some(Tab::Chat(c)) => Some(&c.chat.path), _ => None };
            self.chat_find.as_ref().filter(|(path, _)| Some(path) == shown).map(|(_, find)| find.clone())
        };
        if let Some(find) = find {
            find.update(cx, |find, cx| find.close(window, cx));
            return true;
        }
        in_meta && (self.meta_cancel_revert(window, cx) || self.meta_escape())
    }

    /// A link in a chat right-clicked: its items, and Copy where a passage is selected.
    fn show_link_menu(&mut self, copied: client_core::links::Copied, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::menu::PopupMenuItem;
        let mut items = frontend_gpui::link_menu::items(copied);
        if let Some((_, picked)) = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx) {
            items.push(PopupMenuItem::new(say("common.copy", &[])).on_click(move |_, _, cx| {
                cx.write_to_clipboard(gpui::ClipboardItem::new_string(picked.clone()));
            }));
        }
        self.show_chat_menu(items, at, window, cx);
    }

    /// The menu of what's right-clicked in a chat, at the pointer.
    fn show_chat_menu(&mut self, items: Vec<gpui_kit::menu::PopupMenuItem>, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        use gpui_kit::menu::{MenuAt, PopupMenu};
        self.link_menu = Some(MenuAt::open(
            at,
            None,
            window,
            cx,
            |menu, _, _| items.into_iter().fold(menu, PopupMenu::item),
            |this: &mut Self| this.link_menu = None,
        ));
    }

    /// The chat read beside the notes: the tab shown if it's a chat, else the one read last.
    fn chat_read(&self) -> Option<&OpenChat> {
        match self.tabs.get(self.selected) {
            Some(Tab::Chat(c)) => Some(&c.chat),
            _ => self.store.reading.as_ref(),
        }
    }

    /// The right panel, width wide: its switcher (Baude's side panel's), the page shown under it. Files and Git show
    /// the folder of the chat read beside the notes (none without one); Git lists the
    /// pull requests of the folder's checkout's branches, not a chat's.
    fn right_panel(&mut self, width: f32, window: &mut Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        let (skin, metrics) = (self.skin.clone(), self.metrics);
        // (Meta first, then Files and Git)
        let tabs: Vec<PanelTab> =
            std::iter::once(meta_panel::tab()).chain(RIGHT_PAGES.iter().copied().map(right_panel::tab)).collect();
        let shown = self.right_page.min(RIGHT_PAGES.len());
        let switcher = right_panel::switcher(
            self,
            &tabs,
            shown,
            width,
            &skin,
            metrics,
            window,
            cx,
            |this, index, cx| { frontend_gpui::signal_ui::cancel_pick(this, cx); this.right_page = index; },
        );
        if shown == 0 {
            let body = self.meta_view(window, cx);
            return right_panel::panel(width, switcher, body, &skin, cx).into_any_element();
        }
        let chat = self.chat_read().cloned();
        let folder = self.project.folder.clone();
        let length = self.panel_probe.unwrap_or_default();
        let scene = self.scene.clone();
        let body = match RIGHT_PAGES[shown - 1] {
            client_core::side_panel::Page::Git => {
                let target = folder.clone().map(|folder| client_core::side_panel::git::Target {
                    host: client_core::terminal::this_name(),
                    session: None,
                    folder: Some(folder),
                });
                // (read again as the chat goes on: its transcript grown)
                let went_on = chat.as_ref().map(|c| frontend_gpui::side_pages::git::went_on((&c.path, length)));
                let shown = GitChat {
                    revision: frontend_gpui::signal_ui::take_git_pick(self),
                    target,
                    went_on,
                    autofix: false,
                    desktop: false,
                    home: std::env::var("HOME").ok(),
                };
                self.git.update(cx, |git, cx| git.show(shown, width, &skin, metrics, &scene, cx));
                self.git.clone().into_any_element()
            }
            _ => {
                let key = chat.as_ref().map(|c| c.path.clone());
                self.files
                    .update(cx, |files, _| files.show(key, folder, width, metrics, &scene));
                self.files.clone().into_any_element()
            }
        };
        right_panel::panel(width, switcher, body, &skin, cx).into_any_element()
    }

    /// ☰ → Terminal (Baude's view, Record's run by this machine's host process: the host Record reaches): its
    /// terminals shown again, or a first one on it; Bots' terminal tools list them as Record's.
    fn open_terminal(&mut self, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        const HERE: &str = "here";
        // (another host's, picked from ☰'s caret: P416-2; this machine's own is HERE)
        let host = host.filter(|h| Some(h) != frontend_gpui::resources::ResourcesHost::res_local(self).as_ref());
        let view = match self.terminal.clone() {
            Some(view) => view,
            None => {
                frontend_gpui::term_bots::bots(cx).update(cx, |b, _| b.set_app("record", None));
                let runtime = bots_runtime().handle().clone();
                let network = self.network.clone();
                let runs: frontend_gpui::term_view::Runs = std::rc::Rc::new(move |key, _| {
                    if key != HERE {
                        return frontend_gpui::term::hosted_run(&network, &runtime, key, None);
                    }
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
        let open = match host {
            Some(key) => Some(key),
            None => empty.then(|| HERE.to_owned()),
        };
        view.update(cx, |v, cx| v.open(open, me, cx));
        cx.notify();
    }
}

#[allow(dead_code)]
fn unused(_: ClickEvent, _: PathBuf) {}

/// A chat's message's text view, named by its chat and its place in it (what a citation finds the selection's
/// message by: the same place in another chat isn't it).
fn said_view(view: &str, chat: &Chat, index: usize) -> bool {
    let key = said_id(chat, index).to_string();
    view == key || view.strip_prefix(&key).is_some_and(|suffix| suffix.starts_with('-'))
}

/// What a compaction's summary is kept open by (Chat::summaries).
fn summary_key(it: &Said, i: usize) -> String {
    it.id().map_or_else(|| i.to_string(), str::to_owned)
}

fn said_id(chat: &Chat, i: usize) -> gpui::ElementId {
    let path = &chat.chat.path;
    let message = chat.records.items[i].id().unwrap_or_default();
    gpui::ElementId::NamedInteger(format!("said:{path}:{message}").into(), i as u64)
}

/// A bookmark source's chat: link's session (client_core::record::bookmarks::Source::session).
fn bookmark_chat(uri: &str) -> Option<String> {
    let source = client_core::record::bookmarks::Source { label: String::new(), link: Some(uri.trim().to_owned()) };
    source.session().map(str::to_owned)
}

/// Record's ☰ menu, as its button opens it (and the menu scene draws it): its items, sections apart.
/// A page's right-click menu in the left column: New Page… (one under it), then Rename (its
/// title, all of it selected to type over) and Delete…, as a notebook's; Home's has only the first (B-46, B-47).
fn page_menu(menu: PopupMenu, me: Entity<Record>, page: String) -> PopupMenu {
    let (a, b, c) = (me.clone(), me.clone(), me);
    let (p1, p2, p3) = (page.clone(), page.clone(), page.clone());
    let menu = menu.item(PopupMenuItem::new(say("record.new_page_menu", &[])).on_click(move |_, window, cx| {
        a.update(cx, |this, cx| this.ask_new_page(Some(p1.clone()), window, cx))
    }));
    if page == HOME {
        return menu;
    }
    menu.separator()
        .item(PopupMenuItem::new(say("common.rename", &[])).on_click(move |_, window, cx| {
            b.update(cx, |this, cx| {
                this.open_note(&p2, true, window, cx);
                if let Some(Tab::Note(n)) = this.tabs.get(this.selected) {
                    n.title.update(cx, |t, cx| {
                        t.focus(window, cx);
                        t.select_all_text(cx);
                    });
                }
            })
        }))
        .item(PopupMenuItem::new(say("common.delete", &[])).on_click(move |_, window, cx| {
            c.update(cx, |this, cx| this.ask_delete_page(p3.clone(), window, cx))
        }))
}

/// A notebook's right-click menu: Rename and Delete, for the one clicked (shown first) (B-46).
fn book_menu(menu: PopupMenu, me: Entity<Record>, id: String) -> PopupMenu {
    let (a, b) = (me.clone(), me);
    let (i1, i2) = (id.clone(), id);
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
}


/// A tab's right-click menu: Copy Link, and Rename where it's a chat's (B-59).
fn tab_menu(menu: PopupMenu, me: Entity<Record>, target: TabTarget<gpui::EntityId>) -> PopupMenu {
    let copy = me.clone();
    let copied = target.clone();
    menu.item(PopupMenuItem::new(say("tabs.copy_link", &[])).on_click(move |_, window, cx| {
        copy.update(cx, |this, cx| {
            if let Some(at) = copied.find(this.tabs.iter().map(Tab::target)) {
                this.copy_link(at, window, cx);
            }
        })
    }))
    .item(
        PopupMenuItem::new(say("common.rename", &[]))
            .disabled(!target.can_rename())
            .on_click(move |_, window, cx| me.update(cx, |this, cx| {
                if let Some(at) = target.find(this.tabs.iter().map(Tab::target)) {
                    this.ask_rename_chat(at, window, cx);
                }
            })),
    )
}

/// What a toast of Record's says, shown for 4 s (B-58), its ✕ beside it.
fn toast_of(said: impl Into<SharedString>) -> Notification {
    Notification::new().message(said).shown_for(std::time::Duration::from_secs(4)).close_shown()
}

/// That toast with a button, which does act and puts the toast away.
fn with_button(note: Notification, label: String, act: impl Fn(&mut App) + 'static) -> Notification {
    let act = std::rc::Rc::new(act);
    note.action(move |_, _, cx| {
        let act = act.clone();
        Button::new("toast-button").outline().label(label.clone()).on_click(cx.listener(move |note, _, window, cx| {
            note.dismiss(window, cx);
            act(cx);
        }))
    })
}

impl Record {
    /// A toast shown in the window, once what asked for it is done.
    fn push_toast(&self, note: Notification, cx: &mut Context<Self>) {
        let Some(handle) = self.handle else { return };
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| window.push_notification(note, cx));
        });
    }

    /// ☰'s rows, Baude's ☰'s own (frontend_gpui::menu_ui), in Record's sections: the chat and the page, the view, the
    /// views over the window (each a split: its name on this machine's host, its caret another: P506-2), the chat's
    /// subscription's usage (P501-2), the notebooks' exports, Settings, the feedback, Restart.
    fn menu_rows(&mut self, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        use client_core::main_menu::Action;
        use frontend_gpui::menu_ui::{self, accel_said};
        let look = frontend_gpui::prefs_kit::Look::of(cx);
        let mut sections: Vec<Vec<gpui::AnyElement>> = vec![
            vec![
                menu_ui::item_row("rmenu-open", say("record.open_chat_menu", &[]), None, None, true, look, cx, |r: &mut Record, w, cx| r.choose_chat(w, cx)),
                menu_ui::item_row("rmenu-link", say("tabs.copy_link_to_page", &[]), None, None, true, look, cx, |r: &mut Record, w, cx| {
                    let at = r.selected;
                    r.copy_link(at, w, cx)
                }),
                menu_ui::item_row("rmenu-report", say("window.copy_transcript", &[]), None, None, true, look, cx, |r: &mut Record, w, cx| {
                    r.copy_transcript(w, cx)
                }),
            ],
            vec![
                menu_ui::item_row(
                    "rmenu-maximise",
                    Action::Maximise.label(),
                    None,
                    Action::Maximise.accel().map(accel_said),
                    true,
                    look,
                    cx,
                    |r: &mut Record, _, cx| r.toggle_maximised(cx),
                ),
                menu_ui::item_row(
                "rmenu-full",
                say("meta_settings.full_width", &[]),
                Some(self.store.full_width),
                None,
                true,
                look,
                cx,
                |r: &mut Record, _, _| {
                    r.store.full_width = !r.store.full_width;
                    r.save_now();
                },
                ),
                // (Wrap long lines: settings.json's, as Baude's ☰ and Settings keep it)
                menu_ui::item_row(
                    "rmenu-wrap",
                    Action::CodeWrap.label(),
                    Some(self.res_settings.flag(client_core::prefs::Flag::CodeWrap)),
                    None,
                    true,
                    look,
                    cx,
                    |r: &mut Record, _, _| {
                        use client_core::prefs::Flag;
                        use frontend_gpui::resources::ResourcesHost;
                        let on = r.res_settings.flag(Flag::CodeWrap);
                        r.res_save_setting(|s| Flag::CodeWrap.set(s, !on));
                    },
                ),
            ],
        ];
        let mut pending = Vec::new();
        for b in std::iter::once(&self.hosted).chain(&self.parked) {
            for id in b.pending_ids() {
                for page in b.review_pages(id) {
                    let key = b.key.clone();
                    let Some(n) = b.find(id) else { continue };
                    let discard = b.menu_discard(id, &page, (&self.hosted.key, self.current.as_ref()), self.reviewed_draft.as_ref());
                    let item = if page.is_empty() { say("hosts.rename_item",&[]) } else if !n.pages.contains_key(&page) {
                        say("hosts.delete_item",&[("page",page.as_str().into())])
                    } else { page.clone() };
                    let args = [("name", n.name.as_str().into()), ("page", item.into())];
                    let label = say(if discard { "hosts.discard_pending" } else { "hosts.review_pending" }, &args);
                    let id = id.clone();
                    pending.push(menu_ui::item_row(format!("retry-{}", pending.len()), label, None, None, true, look, cx,
                        move |r: &mut Record, w, cx| {
                            if discard { r.ask_discard(key.clone(), id.clone(), page.clone(), w, cx); }
                            else { r.review_pending(&key, &id, &page, w, cx); }
                        }));
                }
            }
        }
        sections.insert(0, pending);
        // (no terminals on Windows)
        let views = [Action::Kubernetes, Action::Docker, Action::Databases, Action::Terminal, Action::Browser];
        sections.push(
            views
                .into_iter()
                .filter(|a| cfg!(not(windows)) || *a != Action::Terminal)
                .map(|a| menu_ui::family_row(self, a, look, cx))
                .collect(),
        );
        if let Some(usage) = menu_ui::usage_row(self, look, cx) {
            sections.push(vec![usage]);
        }
        sections.push(vec![
            menu_ui::item_row("rmenu-export", say("record.export_menu", &[("name", book(false).into())]), None, None, true, look, cx, |r: &mut Record, w, cx| {
                r.ask_export(false, w, cx)
            }),
            menu_ui::item_row("rmenu-export-all", say("record.export_all", &[("books", book(true).into())]), None, None, true, look, cx, |r: &mut Record, w, cx| {
                r.ask_export(true, w, cx)
            }),
        ]);
        // (Settings, then Changelog and Mesh, Baude's own dialogs over Record's window: P244-2, P254-3)
        sections.push(vec![
            menu_ui::item_row(
                "rmenu-settings",
                say("window.settings_title", &[]),
                None,
                Action::Settings.accel().map(accel_said),
                true,
                look,
                cx,
                |r: &mut Record, w, cx| r.settings(w, cx),
            ),
            menu_ui::item_row("rmenu-changelog", Action::Changelog.label(), None, None, true, look, cx, |r: &mut Record, _, cx| {
                frontend_gpui::app_dialogs_ui::AppDialogsHost::ad_open_changelog(r, None, cx)
            }),
            menu_ui::item_row("rmenu-mesh", Action::Mesh.label(), None, None, true, look, cx, |r: &mut Record, _, cx| {
                r.open_mesh(cx)
            }),
        ]);
        // (Send Feedback… (⌘.), its own dialog over whatever's open (B-69); Ongoing Feedback, its page in a tab (B-70))
        sections.push(vec![
            menu_ui::item_row("rmenu-feedback", say("fixes.send_feedback", &[]), None, Action::Feedback.accel().map(accel_said), true, look, cx, |r: &mut Record, w, cx| {
                frontend_gpui::feedback_ui::open(r, w, cx)
            }),
            menu_ui::item_row("rmenu-fixes", say("window.ongoing_feedback", &[]), None, None, true, look, cx, |r: &mut Record, _, cx| r.open_fixes(cx)),
        ]);
        // (Restart Record: saved, and started again as it was on the code built now (B-71); Restart Daemon last, this
        // machine's host once nothing runs (P393-2))
        sections.push(vec![
            menu_ui::item_row(
                "rmenu-restart",
                say("code_apart.restart_app", &[("app", "Record".into())]),
                None,
                None,
                true,
                look,
                cx,
                |r: &mut Record, w, cx| r.restart(w, cx),
            ),
            menu_ui::item_row("rmenu-restart-daemon", Action::RestartDaemon.label(), None, None, true, look, cx, |r: &mut Record, _, cx| {
                frontend_gpui::app_dialogs_ui::restart_daemon(r, cx)
            }),
        ]);
        let mut rows = vec![];
        for part in sections.into_iter().filter(|p| !p.is_empty()) {
            if !rows.is_empty() {
                rows.push(menu_ui::separator(look));
            }
            rows.extend(part);
        }
        rows
    }
}

/// A dialog over the window: Settings, one of its pages' own (an account's form, a host group), ⌘K, Send Feedback or Mark
/// Regions, ☰'s Changelog or Mesh.
#[derive(Clone, Copy, PartialEq)]
enum Over {
    Settings,
    Page,
    Palette,
    Feedback,
    App,
}

/// ☰'s app dialog over Record's window.
enum AppDialog {
    Changelog { log: frontend_gpui::app_dialogs_ui::Changelog, all: bool },
    Mesh,
    /// A host's restart: what it waits for, Restart and Force Restart, the restart paused meanwhile; mesh: opened from
    /// Mesh, which it closes to.
    Restart { shown: client_core::restart_status::Shown, mesh: bool },
    /// Restart Record with a newer version in place: what it'd move to (frontend_gpui::update_dialog).
    Update(client_core::app_update::Ready),
}

impl Record {
    fn open_mesh(&mut self, cx: &mut Context<Self>) {
        self.app_dialog = Some(AppDialog::Mesh);
        frontend_gpui::app_dialogs_ui::watch_restarts(self, cx);
        cx.notify();
    }

    /// Maximise the Chat (☰, Ctrl+Shift+Enter): the left bar and the right panel put away, and again, back as they
    /// were (P344-2).
    fn toggle_maximised(&mut self, cx: &mut Context<Self>) {
        // (back only while both are still put away, as Baude's: one shown again by hand, it's maximised again)
        match self.maximised.take() {
            Some((side, right)) if !self.side && !self.right_open => {
                self.side = side;
                right_panel::set_open(self, right, cx);
            }
            _ => {
                self.maximised = Some((self.side, self.right_open));
                self.side = false;
                right_panel::set_open(self, false, cx);
            }
        }
        cx.notify();
    }

    /// ☰'s app dialog closed, as its ✕ and Esc do: a host's restart one to Mesh, if that's where it was opened.
    fn close_app_dialog(&mut self, cx: &mut Context<Self>) {
        frontend_gpui::app_dialogs_ui::AppDialogsHost::ad_restart_close(self, cx);
    }

    /// The keys to a dialog as it opens, never the page's under it, and back to what had them once it's closed.
    /// The focus kept on something the window draws (what had it closed, a menu's row pressed): the dialog, else the
    /// window. A dialog of gpui-kit's, drawn over them, has its own.
    fn focus_drawn(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (a picture open large keeps the keys, whatever Tab went on to behind it)
        let view = frontend_gpui::large_view::LargeView::lightbox_focus(self, window).cloned();
        if let Some(view) = view
            && (self.large.as_ref().is_some_and(|l| l.over_dialog()) || !gpui_kit::WindowExt::has_active_dialog(window, cx))
        {
            if !view.contains_focused(window, cx) {
                window.focus(&view, cx);
            }
            return;
        }
        if gpui_kit::WindowExt::has_active_dialog(window, cx) || gpui_kit::WindowExt::has_active_sheet(window, cx) {
            return;
        }
        let open = self.dialogs().len();
        // (a link's menu, drawn over them, has its own)
        let left = self.link_menu.is_none() && self.dialog_keys.keep(open, &self.focus, &self.dialog_focus, window, cx);
        if left || self.drawn_focus.lost(&self.focus, window, cx) {
            window.focus(if open > 0 { &self.dialog_focus } else { &self.focus }, cx);
        }
    }

    /// Esc in Settings: a list open in it put away, else its dialog on top, else Settings.
    fn escape_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if frontend_gpui::settings_ui::drop_closed(self, window, cx) {
            return;
        }
        let pages = &mut self.host_pages;
        if pages.group_editor.take().is_none() && pages.sub_dialog.take().is_none() {
            self.settings_open = false;
        }
        cx.notify();
    }

    /// The dialogs open over the window, the one on top last, as they're drawn.
    fn dialogs(&self) -> Vec<Over> {
        let pages = &self.host_pages;
        [
            (Over::Settings, self.settings_open),
            (Over::Page, self.settings_open && (pages.group_editor.is_some() || pages.sub_dialog.is_some())),
            (Over::Palette, self.palette.is_some()),
            (Over::Feedback, self.feedback_shown.is_some()),
            (Over::App, self.app_dialog.is_some()),
        ]
        .into_iter()
        .filter_map(|(over, open)| open.then_some(over))
        .collect()
    }

    /// Tab or Shift+Tab: kept to the dialog on top while one's open, else the window's next stop.
    fn tab(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.dialogs().is_empty() || gpui_kit::WindowExt::has_active_dialog(window, cx) {
            return cx.propagate();
        }
        frontend_gpui::prefs_kit::tab_in_dialog(&self.dialog_focus, forward, window, cx);
    }

    /// ☰'s Changelog or Mesh, Baude's dialogs (frontend_gpui::app_dialogs_ui), with a close button at the header's end.
    fn app_dialog_view(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        use frontend_gpui::prefs_kit as kit;
        let look = kit::Look::of(cx);
        let (id, title, end, body) = match self.app_dialog.as_ref()? {
            AppDialog::Changelog { log, all } => {
                let (log, all) = (log.clone(), *all);
                let (title, subtitle) = log.title();
                let body = frontend_gpui::app_dialogs_ui::changelog_body(&log, all, look, cx, |r: &mut Record, _| {
                    if let Some(AppDialog::Changelog { all, .. }) = r.app_dialog.as_mut() {
                        *all = true;
                    }
                });
                ("changelog", kit::window_title(title, Some(subtitle.into()), look).into_any_element(), vec![], body)
            }
            AppDialog::Mesh => {
                let (body, end) = frontend_gpui::app_dialogs_ui::mesh_body(self, look, cx);
                ("mesh", kit::heading(say("mesh_versions.title", &[])).into_any_element(), end, body)
            }
            AppDialog::Restart { shown, .. } => {
                let key = shown.key().to_owned();
                return Some(frontend_gpui::app_dialogs_ui::restart_dialog(self, &key, look, cx));
            }
            AppDialog::Update(ready) => {
                let ready = ready.clone();
                return Some(frontend_gpui::update_dialog::update_dialog(
                    &ready,
                    true,
                    look,
                    window,
                    cx,
                    |this: &mut Self, window, cx| {
                        this.close_app_dialog(cx);
                        this.restart_onto(None, window, cx);
                    },
                    |this, ready, window, cx| {
                        this.close_app_dialog(cx);
                        this.restart_onto(Some(ready.program), window, cx);
                    },
                ));
            }
        };
        let mut end = end;
        end.push(
            kit::close_button(SharedString::from(format!("{id}-close")))
                .on_click(cx.listener(|this, _, _, cx| this.close_app_dialog(cx)))
                .into_any_element(),
        );
        Some(kit::dialog(id, 640., Some(720.), kit::header(vec![], title, end), body, look).into_any_element())
    }
}

/// Record's window as ☰'s app dialogs' host (frontend_gpui::app_dialogs_ui, Baude's): its toasts, its own asks for a
/// host's new name and its removal.
impl frontend_gpui::app_dialogs_ui::AppDialogsHost for Record {
    fn ad_toast(&mut self, said: String, waiting: Option<String>, secs: u64, cx: &mut Context<Self>) {
        let mut note = toast_of(said).shown_for(std::time::Duration::from_secs(secs.max(4)));
        if let Some(key) = waiting {
            let me = cx.weak_entity();
            note = with_button(note, say("hosts.restart_details", &[]), move |cx| {
                let _ = me.update(cx, |this, cx| this.ad_restart_host(key.clone(), cx));
            });
        }
        self.push_toast(note, cx);
    }
    fn ad_open_changelog(&mut self, commit: Option<String>, cx: &mut Context<Self>) {
        self.app_dialog = Some(AppDialog::Changelog { log: frontend_gpui::app_dialogs_ui::Changelog::load(commit, cx), all: false });
        cx.notify();
    }
    fn ad_restart_host(&mut self, key: String, cx: &mut Context<Self>) {
        let mesh = matches!(self.app_dialog, Some(AppDialog::Mesh | AppDialog::Restart { mesh: true, .. }));
        self.app_dialog = Some(AppDialog::Restart { shown: client_core::restart_status::Shown::new(&self.network, &key), mesh });
        frontend_gpui::app_dialogs_ui::watch_restarts(self, cx);
        cx.notify();
    }
    fn ad_restart_close(&mut self, cx: &mut Context<Self>) {
        self.app_dialog = matches!(self.app_dialog, Some(AppDialog::Restart { mesh: true, .. })).then_some(AppDialog::Mesh);
        frontend_gpui::app_dialogs_ui::watch_restarts(self, cx);
        cx.notify();
    }
    fn ad_restarts(&mut self) -> &mut frontend_gpui::app_dialogs_ui::Restarts {
        &mut self.restarts
    }
    fn ad_restarts_shown(&self) -> frontend_gpui::app_dialogs_ui::RestartsShown {
        use frontend_gpui::app_dialogs_ui::RestartsShown;
        match &self.app_dialog {
            Some(AppDialog::Mesh) => RestartsShown::All,
            Some(AppDialog::Restart { shown, .. }) => RestartsShown::Of(shown.key().to_owned()),
            _ => RestartsShown::None,
        }
    }
    fn ad_rename_host(&mut self, key: String, window: &mut Window, cx: &mut Context<Self>) {
        let (label, own, alias) = self.network.read(|app| {
            let r = app.hosts.remotes.get(&key);
            (
                r.and_then(|r| r.label().map(str::to_owned)).unwrap_or_else(|| key.clone()),
                r.and_then(|r| r.info.as_ref().and_then(|i| i.name.clone())).unwrap_or_default(),
                r.and_then(|r| r.alias.clone()).unwrap_or_default(),
            )
        });
        Self::ask_text(
            say("mesh_versions.rename_heading", &[("host", label.into())]),
            say("mesh_versions.rename_body", &[("name", own.clone().into())]),
            own,
            alias,
            say("common.rename", &[]),
            window,
            cx,
            move |this, text, _, cx| {
                this.network.rename(&key, &text);
                cx.notify();
            },
        );
    }
    fn ad_remove_host(&mut self, key: String, label: String, window: &mut Window, cx: &mut Context<Self>) {
        Self::ask_sure(
            say("mesh_versions.remove_heading", &[("host", label.into())]),
            say("mesh_versions.remove_body", &[]),
            say("common.remove", &[]),
            window,
            cx,
            move |this, _, cx| {
                this.network.remove(&key);
                cx.notify();
            },
        );
    }
}

/// Record's window as ☰'s rows' host (frontend_gpui::menu_ui, Baude's ☰'s): its views open on the host picked, its
/// usage row the chat read's subscription, Settings → Subscriptions on a click.
impl frontend_gpui::menu_ui::MenuHost for Record {
    fn menu_drop(&mut self) -> &mut Option<String> {
        &mut self.menu_drop
    }
    fn menu_drop_open(&self) -> Option<&str> {
        self.menu_drop.as_deref()
    }
    fn menu_usage(&mut self) -> &mut Option<(client_core::main_menu::UsageTarget, client_core::main_menu::UsageRow, std::time::Instant)> {
        &mut self.menu_usage
    }
    fn menu_usage_now(&self) -> Option<&(client_core::main_menu::UsageTarget, client_core::main_menu::UsageRow, std::time::Instant)> {
        self.menu_usage.as_ref()
    }
    fn usage_target(&self) -> Option<client_core::main_menu::UsageTarget> {
        use frontend_gpui::signal_ui::SignalHost;
        frontend_gpui::menu_ui::chat_usage_target(&self.network, self.signal_chat().as_ref())
    }
    fn menu_close(&mut self, _cx: &mut Context<Self>) {
        self.menu_open = false;
        self.menu_drop = None;
    }
    fn menu_open_view(&mut self, action: client_core::main_menu::Action, host: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        use client_core::main_menu::Action;
        use frontend_gpui::resources::{ResourcesHost, databases::DatabasesOps, docker::DockerOps, kube::KubeOps};
        let here = self.res_local();
        let on = host.clone().or_else(|| here.clone());
        match action {
            Action::Kubernetes => self.open_kube(on, None, window, cx),
            Action::Docker => self.open_docker(on, None, window, cx),
            Action::Databases => self.open_databases(on, window, cx),
            Action::Terminal => self.open_terminal(host, window, cx),
            // (this machine's: its host brings Emission's window up, else starts it; another's: its browser in a
            // window of its own, Baude's (frontend_gpui::browser_pane))
            Action::Browser if client_core::main_menu::browser_here(action, host.as_deref(), here.as_deref()) => {
                if let Some(here) = here {
                    self.res_call_host::<_, client_core::wire::types::BrowserOpened>(
                        &here,
                        client_core::host_ask::browser_open_msg(),
                        cx,
                        |this, reply, cx| {
                            if let Err(e) = reply {
                                this.res_toast(e, cx);
                            }
                        },
                    );
                }
            }
            Action::Browser => {
                if let Some(host) = host {
                    frontend_gpui::browser_pane::open_profile_window(
                        self.network.clone(),
                        bots_runtime().handle().clone(),
                        Some(self.skin.clone()),
                        self.metrics,
                        host,
                        cx,
                    );
                }
            }
            _ => {}
        }
    }
    fn menu_open_usage(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        use frontend_gpui::host_pages::{HostPagesOps as _, Page};
        self.settings(window, cx);
        self.host_pages.go_to(Page::Subscriptions);
        self.page_shown(window, cx);
    }
}

/// Send Feedback in Record's window (Baude's own dialog, captures and Mark Regions): its state here, shown over the
/// window, Record's context with the note (the notebook, the chat read and its folder, the app, Record's version), the
/// chat read's transcript if it's asked for, toasts in Record's window.
impl frontend_gpui::feedback_ui::FeedbackHost for Record {
    fn feedback(&mut self) -> &mut frontend_gpui::feedback_ui::FeedbackState {
        &mut self.feedback
    }

    fn feedback_ref(&self) -> &frontend_gpui::feedback_ui::FeedbackState {
        &self.feedback
    }

    fn feedback_show(&mut self, shown: Option<frontend_gpui::feedback_ui::Shown>, cx: &mut Context<Self>) {
        self.feedback_shown = shown;
        cx.notify();
    }

    fn feedback_offers_transcript(&self) -> bool {
        self.chat_read().is_some()
    }

    fn feedback_context(&self, send_transcript: bool, _cx: &mut Context<Self>) -> Vec<String> {
        let mut context = vec!["- app: Record".to_owned()];
        if let Some(book) = self.notebook() {
            context.push(format!("- notebook: {}", book.full_name()));
        }
        if let Some(chat) = self.chat_read() {
            let session = Path::new(&chat.path).file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned();
            context.push(format!("- session: {session} ({})", chat.title));
            context.push(say("report.folder_line", &[("folder", chat.cwd.as_str().into())]));
        }
        context.push(format!(
            "- program: {}",
            std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
        ));
        context.push(format!("- code: {}", crate::version::version().0));
        if send_transcript && let Some(chat) = self.chat_read() {
            let text = chat_text(Path::new(&chat.path), &chat.title, &chat.cwd);
            let cut: String = text.chars().take(client_core::feedback::REPORT_MOST).collect();
            context.extend(client_core::feedback::report_lines(&[(say("report.the_chat", &[]), cut)]));
        }
        context
    }

    fn feedback_toast(
        &mut self,
        said: String,
        link: Option<(String, frontend_gpui::feedback_ui::Link)>,
        secs: u64,
        cx: &mut Context<Self>,
    ) {
        let mut note = toast_of(said).shown_for(std::time::Duration::from_secs(secs.max(4)));
        if let Some((label, to)) = link {
            let target = match to {
                frontend_gpui::feedback_ui::Link::Folder(folder) => format!("file://{}", folder.display()),
                frontend_gpui::feedback_ui::Link::Url(url) => url,
            };
            note = with_button(note, label, move |cx| cx.open_url(&target));
        }
        self.push_toast(note, cx);
    }
}

/// Ongoing Feedback in Record's window (Baude's page, B-70): read from this machine's host, in its tab; Merge and
/// Discard asked in Record's own alert; a round's picture opened large; + Send Feedback.
impl frontend_gpui::fixes_ui::FixesHost for Record {
    fn fixes(&mut self) -> &mut frontend_gpui::fixes_ui::FixesPage {
        &mut self.fixes
    }

    fn fixes_ref(&self) -> &frontend_gpui::fixes_ui::FixesPage {
        &self.fixes
    }

    fn fixes_client(&self) -> Option<client_core::connection::Client> {
        self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).and_then(|r| r.client.clone()))
    }

    fn fixes_runtime(&self) -> tokio::runtime::Handle {
        bots_runtime().handle().clone()
    }

    fn fixes_shown(&self) -> bool {
        matches!(self.tabs.get(self.selected), Some(Tab::Fixes))
    }

    fn fixes_toast(&mut self, said: String, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::FeedbackHost::feedback_toast(self, said, None, 4, cx);
    }

    fn fixes_ask(&mut self, heading: String, body: String, go: String, destructive: bool, what: &'static str, window: &mut Window, cx: &mut Context<Self>) {
        let kind = if destructive { AlertKind::Destructive } else { AlertKind::Suggested };
        Self::ask_first(heading, body, go, kind, window, cx, move |this, _, cx| frontend_gpui::fixes_ui::act(this, what, cx));
    }

    fn fixes_open_picture(&mut self, data: std::sync::Arc<client_core::encoded::Encoded>, name: String, path: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        use frontend_gpui::large_view::{LargeView as _, Shown};
        let shown = Shown { data, name, path, ..Shown::default() };
        self.open_picture_among(&shown, Some(vec![shown.clone()]), None, window, cx);
    }

    fn fixes_send_feedback(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::open(self, window, cx);
    }
}

/// Record's window as the host of Baude's ☰ views (Kubernetes, Databases: B-67): this machine's host, Baude's own
/// settings.json for what they keep, Record's toasts and alerts, no windows of its own to move them out to.
impl frontend_gpui::resources::ResourcesHost for Record {
    fn views(&self) -> &frontend_gpui::resources::ResViews {
        &self.res_views
    }

    fn views_mut(&mut self) -> &mut frontend_gpui::resources::ResViews {
        &mut self.res_views
    }

    fn res_settings(&self) -> &client_core::state::Settings {
        &self.res_settings
    }

    fn res_save_setting(&mut self, change: impl FnOnce(&mut client_core::state::Settings)) {
        // (Baude's settings.json, as Baude saves it: read again first, so what Baude changed since is kept)
        if let Some(file) = &self.settings {
            if let Err(error) = file.update(change) {
                eprintln!("record: settings.json: {error}");
            }
            self.res_settings = file.current();
            self.apply_sizes();
        }
    }

    fn res_network(&self) -> &client_core::network::Network {
        &self.network
    }

    fn res_runtime(&self) -> tokio::runtime::Handle {
        bots_runtime().handle().clone()
    }

    fn res_local(&self) -> Option<String> {
        self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))
    }

    fn res_host_for_new(&self) -> Option<String> {
        self.res_local()
    }

    fn res_toast(&mut self, said: impl Into<String>, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::FeedbackHost::feedback_toast(self, said.into(), None, 4, cx);
    }

    fn res_ask(&mut self, _id: &'static str, heading: String, body: String, go: String, ask: frontend_gpui::resources::ResAsk, cx: &mut Context<Self>) {
        use frontend_gpui::resources::{ResAsk, docker::DockerOps, kube::KubeOps};
        let Some(handle) = self.handle else { return };
        let ask = std::rc::Rc::new(ask);
        // (asked in Record's own alert, which needs the window: once this update's done)
        let me = cx.entity();
        cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| {
                me.update(cx, |_, cx| {
                    Self::ask_sure(heading, body, go, window, cx, move |this, _, cx| match &*ask {
                        ResAsk::DockerRemove { id, context, host } => this.docker_remove(id, context, host, cx),
                        ResAsk::KubeDelete { name, namespace, context, server, host, force } => {
                            this.kube_delete(name, namespace, context, server, host, *force, cx)
                        }
                    });
                });
            });
        });
    }

    fn res_host_search(&self) -> &Entity<gpui_kit::input::InputState> {
        &self.host_search
    }

    fn res_list_opened(&mut self, placeholder: &str, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::host_list::opened(&self.host_search, placeholder, window, cx);
    }

    fn res_list_closed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.res_focus_back(window, cx);
    }

    fn res_focus_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (the page shown, if it's a note: its text)
        if let Some(Tab::Note(n)) = self.tabs.get(self.selected) {
            let text = n.text.clone();
            text.update(cx, |t, cx| t.focus(window, cx));
        }
    }
}

/// Record's pages as @'s list's host (frontend_gpui::ref_list, Baude's own): every host's chats, and the names the
/// folder of the chat read beside the notes has looked up (recordnotes' @, B-52).
impl frontend_gpui::ref_list::AtHost for Record {
    fn at_list(&mut self) -> &mut Option<frontend_gpui::ref_list::AtList> {
        &mut self.at_list
    }

    fn at_list_ref(&self) -> Option<&frontend_gpui::ref_list::AtList> {
        self.at_list.as_ref()
    }

    fn at_marks(&self) -> &'static str {
        "@+#"
    }

    fn at_pages(&self, query: &str) -> Vec<client_core::ref_search::RefItem> {
        let (Some(book), Some(page)) = (self.notebook(), self.at_page.as_deref()) else { return Vec::new() };
        client_core::ref_search::page_items(&book.pages, page, query)
    }

    fn at_issues(&self, query: &str) -> Vec<client_core::ref_search::RefItem> {
        let folder = self.project.folder.clone();
        match &self.issues {
            Some((f, items)) if Some(f.as_str()) == folder.as_deref() => client_core::ref_search::issue_search(items, query),
            _ => Vec::new(),
        }
    }

    fn at_search(&self, query: &str, limit: usize) -> (Vec<client_core::ref_search::RefItem>, usize, usize) {
        let (chats, host) = self.network.read(|app| client_core::ref_search::chats_space(app, None));
        let names = &self.project.names;
        let (found, matched) = client_core::ref_search::search(chats.iter().chain(names), query, limit, &host);
        (found, matched, chats.len() + names.len())
    }

    fn names_loading(&self) -> bool {
        self.project.loading || self.catalogue_loading.is_some()
    }
}

/// Record's window under ⌘K (frontend_gpui::palette, Baude's): what @ finds (the chats, the
/// chat read's folder's names) and the notes (every notebook and its pages), each opened where it is: a page in its tab
/// (its notebook shown), a notebook, a chat on its Read tab, a name as its link opens it.
impl frontend_gpui::palette::PaletteHost for Record {
    fn palette(&mut self) -> &mut Option<frontend_gpui::palette::Palette> {
        &mut self.palette
    }

    fn palette_ref(&self) -> Option<&frontend_gpui::palette::Palette> {
        self.palette.as_ref()
    }

    fn palette_shown(&mut self, open: bool, cx: &mut Context<Self>) {
        frontend_gpui::signal_ui::cancel_pick(self, cx);
        if open { self.reload_project(cx); }
    }

    fn palette_space(&self) -> (Vec<client_core::ref_search::RefItem>, String) {
        let (mut items, host) = self.names_space();
        let books: Vec<&Notebook> = self.store.notebooks.iter().collect();
        items.extend(client_core::record::pages::notes_items(&books, self.current.as_deref()));
        (items, host)
    }

    fn palette_open(&mut self, item: &client_core::ref_search::RefItem, window: &mut Window, cx: &mut Context<Self>) {
        frontend_gpui::signal_ui::cancel_pick(self, cx);
        use client_core::{record::pages::NoteRef, ref_search::RefTarget};
        let books: Vec<&Notebook> = self.store.notebooks.iter().collect();
        match client_core::record::pages::note_of(item, &books, self.current.as_deref()) {
            Some(NoteRef::Notebook(id)) => return self.show(Some(&id), window, cx),
            Some(NoteRef::Page { notebook, page }) => {
                if self.current.as_deref() != Some(notebook.as_str()) {
                    self.show(Some(&notebook), window, cx);
                }
                return self.open_note(&page, true, window, cx);
            }
            None => {}
        }
        match &item.target {
            RefTarget::Chat { item: chat, .. } => match client_core::record::transcripts::session_path(&chat.id) {
                Some(path) => self.open_chat(&path.to_string_lossy(), true, cx),
                None => self.toast(say("record.chat_elsewhere", &[]), window, cx),
            },
            RefTarget::Name { .. } => frontend_gpui::signal_ui::open_project_name(self, item, window, cx),
        }
    }
}

/// Record's window as Signal's host (B-48, as Record GTK's Names): the chat read in the tab shown (its folder, what
/// it said), this machine's host, the right panel's Files and Git pages, Kubernetes and Databases as its own views; no
/// Signal page or header button of its own.
impl frontend_gpui::signal_ui::SignalHost for Record {
    fn signal_state(&mut self) -> &mut frontend_gpui::signal_ui::State {
        &mut self.signal
    }

    fn signal_chat(&self) -> Option<client_core::state::HostItem> {
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else { return None };
        let host = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()))?;
        let id = Path::new(&c.chat.path).file_stem()?.to_string_lossy().into_owned();
        Some(client_core::state::HostItem { host, id })
    }

    fn signal_cwd(&self) -> Option<String> {
        self.project.folder.clone()
    }

    fn signal_place(&self) -> Option<client_core::side_panel::signal::glossary::Place> {
        self.project.place.clone()
    }

    fn signal_history_len(&self) -> usize {
        match self.tabs.get(self.selected) {
            Some(Tab::Chat(c)) => c.records.items.len(),
            _ => 0,
        }
    }

    fn signal_events(&self) -> Vec<client_core::side_panel::signal::reader::Event> {
        use client_core::side_panel::signal::reader::Event;
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else { return Vec::new() };
        // (what was said: prose only, as Record reads a chat; no calls for the reader)
        c.records
            .items
            .iter()
            .filter_map(|it| match it {
                Said::User { text, .. } | Said::Start { text, .. } => Some(Event::You(text.clone())),
                Said::Assistant { text, .. } => Some(Event::Reply(text.clone())),
                _ => None,
            })
            .collect()
    }

    fn signal_scene(&self) -> Vec<String> {
        self.scene.clone()
    }

    fn signal_client(&self, host: &str) -> Option<client_core::connection::Client> {
        self.network.client(host)
    }

    fn signal_runtime(&self) -> tokio::runtime::Handle {
        bots_runtime().handle().clone()
    }

    fn signal_git(&self) -> Option<Entity<GitPage>> {
        Some(self.git.clone())
    }

    fn signal_files(&self) -> Option<Entity<FilesPage>> {
        Some(self.files.clone())
    }

    fn signal_show_page(&mut self, page: client_core::side_panel::Page, cx: &mut Context<Self>) {
        // (the right panel's tabs: Meta, then RIGHT_PAGES; a page it hasn't, Signal's, left as it is)
        if let Some(at) = RIGHT_PAGES.iter().position(|p| *p == page) {
            self.right_open = true;
            self.right_page = at + 1;
            cx.notify();
        }
    }

    fn signal_open_code(&mut self, path: &str, line: Option<i64>, cx: &mut Context<Self>) {
        // (a name's file, at its line, in a code tab, as the window's next drawn)
        self.code_wanted = Some((path.to_owned(), line.and_then(|l| usize::try_from(l).ok())));
        cx.notify();
    }

    fn signal_selection(&self) -> u64 { self.project.selection }

    fn signal_unresolved(&mut self, surface: &str, detail: Option<client_core::side_panel::signal::Ref>, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(r) = detail {
            if r.kind == "file" && r.status == "resolved" && r.locations.len() == 1 {
                self.toast(say("references.source_gone", &[("name", surface.into())]), window, cx);
            } else {
                frontend_gpui::signal_ui::show_definition(self, r, window, cx);
            }
        } else {
            self.missing_reference(surface, self.project.folder.as_deref(), window, cx);
        }
    }

    fn signal_open_url(this: &gpui::WeakEntity<Self>, url: &str, cx: &mut App) {
        if !open_feedback_issue(this, url, cx) {
            cx.open_url(url);
        }
    }

    fn signal_name_menu(this: &gpui::WeakEntity<Self>, copied: client_core::links::Copied, at: gpui::Point<gpui::Pixels>, window: &mut Window, cx: &mut App) {
        let _ = this.update(cx, |this, cx| {
            this.show_link_menu(copied, at, window, cx);
        });
    }
}

/// Links in Record's Markdown as Baude's replies have them: addresses in plain text linked, pull requests' as pills (where
/// they stand asked of this machine's host), a right-click's menu.
fn link_hooks(window: gpui::WindowId, me: gpui::WeakEntity<Record>, cx: &mut App) {
    gpui_kit::text::set_link_finder(web_links);
    let reached = me.clone();
    frontend_gpui::link_pills::install(
        move |host, cx| Some((reached.upgrade()?.read(cx).network.client(host)?, bots_runtime().handle().clone())),
        cx,
    );
    let opened = me.clone();
    gpui_kit::text::set_link_opener(move |url, _, cx| open_feedback_issue(&opened, url, cx));
    let (shown, told) = (me.clone(), me.clone());
    frontend_gpui::link_menu::install(
        move |items, at, window, cx| drop(shown.update(cx, |this, cx| this.show_chat_menu(items, at, window, cx))),
        move |why, window, cx| drop(told.update(cx, |this, cx| this.toast(why, window, cx))),
    );
    gpui_kit::text::set_link_menu(move |url, at, in_window: &mut Window, cx: &mut App| {
        in_window.window_handle().window_id() == window
            && me
                .update(cx, |this, cx| {
                    this.show_link_menu(client_core::links::Copied::Link(url.to_owned()), at, in_window, cx);
                })
                .is_ok()
    });
}

/// Record's window with Baude's large view (frontend_gpui::large_view): the pictures of the chat it reads.
impl frontend_gpui::large_view::LargeViewHost for Record {
    type Panel = ();

    fn large(&self) -> &Option<frontend_gpui::large_view::Lightbox> {
        &self.large
    }

    fn large_mut(&mut self) -> &mut Option<frontend_gpui::large_view::Lightbox> {
        &mut self.large
    }

    fn large_said(&mut self, said: String, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::FeedbackHost::feedback_toast(self, said, None, 4, cx);
    }

    fn large_failed(&mut self, why: String, window: &mut Window, cx: &mut Context<Self>) {
        self.toast(why, window, cx);
    }

    fn pictures(&self) -> Vec<frontend_gpui::large_view::Shown> {
        let Some(Tab::Chat(c)) = self.tabs.get(self.selected) else { return Vec::new() };
        let shown = c.records.items.iter().enumerate().filter_map(|(i, it)| match it {
            Said::User { text, .. } | Said::Assistant { text, .. } | Said::Start { text, .. } => Some(text.as_str()),
            Said::Compact { compaction, .. } if c.summaries.contains(&summary_key(it, i)) => compaction.summary.as_deref(),
            Said::Compact { .. } | Said::Note { .. } => None,
        });
        shown.flat_map(frontend_gpui::large_view::sources).filter_map(|src| frontend_gpui::large_view::Shown::at(&src)).collect()
    }
}

impl Record {
    /// A picture in a chat's Markdown opened large, among the chat's, out of where it was clicked (at; None: its menu's
    /// View). false: not one that can be.
    fn open_large(&mut self, src: &str, at: Option<gpui::Point<gpui::Pixels>>, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use frontend_gpui::large_view::{self, LargeView as _, LargeViewHost as _, Shown};
        // (one in a dialog of ☰'s, the update's notes: it would open under it)
        let Some(me) = Shown::at(src).filter(|_| self.app_dialog.is_none()) else { return false };
        let all = self.pictures();
        let found = all.iter().find(|s| s.path == me.path && s.url == me.url).cloned();
        let (me, all) = found.map_or_else(|| (me.clone(), vec![me.clone()]), |found| (found, all));
        if let Some(at) = at {
            large_view::clicked(src, at);
        }
        self.open_picture_among(&me, Some(all), at.map(|_| src.to_owned()), window, cx);
        true
    }
}

/// The pictures in a chat's Markdown as Baude's have them: where each is from over it, a link that opens it; opened
/// large by a click; and their right-click menu.
fn picture_hooks(window: gpui::WindowId, me: gpui::WeakEntity<Record>) {
    gpui_kit::text::set_picture_line(frontend_gpui::picture_links::over);
    let clicked = me.clone();
    gpui_kit::text::set_picture_opener(
        |url| frontend_gpui::large_view::Shown::at(url).is_some(),
        move |url, in_window, cx| {
            let at = in_window.mouse_position();
            in_window.window_handle().window_id() == window
                && clicked.update(cx, |this, cx| this.open_large(url, Some(at), in_window, cx)).unwrap_or(false)
        },
    );
    gpui_kit::text::set_picture_menu(move |url, at, in_window: &mut Window, cx: &mut App| {
        let (copied, failed) = (me.clone(), me.clone());
        let (viewed, src) = (me.clone(), url.to_owned());
        let view: frontend_gpui::picture_links::View = std::rc::Rc::new(move |window, cx| {
            let _ = viewed.update(cx, |this, cx| this.open_large(&src, None, window, cx));
        });
        let items = frontend_gpui::picture_links::menu(
            url,
            Some(view),
            move |window, cx| drop(copied.update(cx, |this, cx| this.toast(say("images.copied", &[]), window, cx))),
            move |why, window, cx| drop(failed.update(cx, |this, cx| this.toast(why, window, cx))),
        );
        in_window.window_handle().window_id() == window
            && !items.is_empty()
            && me.update(cx, |this, cx| this.show_chat_menu(items, at, in_window, cx)).is_ok()
    });
}

/// A link to an issue of Baude's own feedback, on Ongoing Feedback; false for any other.
fn open_feedback_issue(me: &gpui::WeakEntity<Record>, url: &str, cx: &mut App) -> bool {
    client_core::feedback::is_feedback_issue(url)
        && me
            .update(cx, |this, cx| {
                this.open_fixes(cx);
                frontend_gpui::fixes_ui::open_issue(this, url, cx);
            })
            .is_ok()
}

fn web_links(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    client_core::links::find_web(text).into_iter().map(|f| (f.start..f.end, f.target.href())).collect()
}

/// The web addresses in a chat's text, and the bare #12s that are its repository's pull requests.
fn found_links(text: &str) -> Vec<(std::ops::Range<usize>, String)> {
    frontend_gpui::link_pills::with_bare(text, web_links(text))
}

/// Record's Settings as the host of Baude's host pages (frontend_gpui::host_pages): their state and Record's host
/// picked; all five pages, as Baude's, their dialogs drawn over Settings.
impl frontend_gpui::host_pages::HostPagesHost for Record {
    fn hp(&self) -> &frontend_gpui::host_pages::HostPages {
        &self.host_pages
    }

    fn hp_open(&self) -> bool {
        self.settings_open
    }

    fn hp_mut(&mut self) -> &mut frontend_gpui::host_pages::HostPages {
        &mut self.host_pages
    }

    fn hp_new_host(&self) -> Option<String> {
        (!self.here()).then(|| self.store.host.clone())
    }
}

/// Record's Settings as the host of Baude's shared rows (frontend_gpui::settings_ui): settings.json (Baude's), its
/// drop-downs, the host's themes, its toasts and restart; a theme taken as it starts.
impl frontend_gpui::settings_ui::SettingsHost for Record {
    fn settings_now(&self) -> client_core::state::Settings {
        self.res_settings.clone()
    }

    fn save_settings(&mut self, change: impl FnOnce(&mut client_core::state::Settings)) {
        frontend_gpui::resources::ResourcesHost::res_save_setting(self, change);
    }

    fn settings_drop(&mut self) -> &mut Option<String> {
        &mut self.settings_list
    }

    fn meta_offered(&self) -> Vec<client_core::meta_settings::MetaModel> {
        let s = &self.res_settings;
        self.network.read(|app| client_core::meta_settings::models(s, app))
    }

    fn model_search(&self) -> &Entity<InputState> {
        &self.model_search
    }

    fn settings_had(&mut self) -> &mut Option<gpui::FocusHandle> {
        &mut self.host_pages.had
    }

    fn settings_themes(&self) -> Option<&client_core::wire::types::ThemesReply> {
        self.themes.as_ref()
    }

    fn settings_toast(&mut self, said: String, cx: &mut Context<Self>) {
        frontend_gpui::feedback_ui::FeedbackHost::feedback_toast(self, said, None, 4, cx);
    }

    fn settings_restart(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.settings_open = false;
        self.restart(window, cx);
    }

    fn app_name(&self) -> &'static str {
        "Record"
    }

    fn theme_next_start(&self) -> Option<String> {
        let picked = self.res_settings.theme().map(str::to_owned);
        (picked != self.started_theme).then(|| say("record.theme_next_start", &[]))
    }
}
