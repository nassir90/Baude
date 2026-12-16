//! The window: its bar, the sessions sidebar, the chat and the side panel, laid out as baudewindow.py lays them out,
//! on client-core's Network (every host, kept connected) and view state.

use std::{
    cell::{Cell, RefCell},
    collections::BTreeMap,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use client_core::{
    chat::{ChatAsked, ChatOptions, ChatSetting, effort_label, permission_modes},
    connection::Error,
    copy::say,
    desktop,
    history::{ChatBlock, ChatHistory},
    models::{ModelChoice, ModelChoices},
    network::{Network, NetworkOptions},
    state::{HostItem, LinkState, SettingsFile, SidebarGrouping, ViewState},
    wire::types::{Session, SessionState},
};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::{chat, side_panel::SidePanel, sidebar::Sidebar, style::Style, widgets::*};

/// The box's text margin, and its right one's beyond the buttons (composerview.Composer.PAD).
const COMPOSER_PAD: i32 = 10;

#[derive(Default)]
struct Launch {
    cwd: Option<PathBuf>,
    theme: Option<PathBuf>,
    session: Option<String>,
    snapshot: Option<PathBuf>,
    size: Option<(i32, i32)>,
    panel: bool,
    /// The side panel page shown at launch (its key: client_core::side_panel::Page::key); the panel open.
    page: Option<String>,
    /// What the scenes ask of the side panel's pages once the chat's in (each page reads those it knows: Shell.scene).
    scene: Vec<String>,
    dark: bool,
    scroll: Option<f64>,
    /// --fuzz SEED:STEPS: the deterministic scroll fuzzer (crate::fuzz).
    fuzz: Option<(u64, u32)>,
    /// Built, connected and listed, never shown: what it found said on stdout, then it quits.
    check: bool,
    /// A dialog, page or menu opened once the window's up (scenes): settings[:page], changelog, mesh, feedback, menu…
    open: Option<String>,
}

impl Launch {
    fn parse() -> Result<Self, String> {
        let mut launch = Self::default();
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || {
                args.next()
                    .ok_or_else(|| format!("{} needs a value", arg.to_string_lossy()))
            };
            match arg.to_str() {
                Some("--cwd") => launch.cwd = Some(value()?.into()),
                Some("--theme") => launch.theme = Some(value()?.into()),
                Some("--session") => launch.session = Some(value()?.to_string_lossy().into_owned()),
                Some("--snapshot") => launch.snapshot = Some(value()?.into()),
                Some("--size") => {
                    let size = value()?;
                    launch.size = size
                        .to_str()
                        .and_then(|size| {
                            let (w, h) = size.split_once('x')?;
                            Some((w.parse().ok()?, h.parse().ok()?))
                        })
                        .filter(|(w, h)| *w > 0 && *h > 0);
                    if launch.size.is_none() {
                        return Err("Use --size WIDTHxHEIGHT".into());
                    }
                }
                Some("--fuzz") => {
                    let value = value()?.to_string_lossy().into_owned();
                    let (seed, steps) = value.split_once(':').unwrap_or((value.as_str(), "40"));
                    launch.fuzz = Some((seed.parse().map_err(|_| "Use --fuzz SEED:STEPS")?, steps.parse().map_err(|_| "Use --fuzz SEED:STEPS")?));
                }
                Some("--scroll") => {
                    launch.scroll = value()?.to_str().and_then(|v| v.parse().ok());
                }
                Some("--panel") => launch.panel = true,
                Some("--page") => {
                    launch.page = Some(value()?.to_string_lossy().into_owned());
                    launch.panel = true;
                }
                Some("--scene") => {
                    let scene = value()?.to_string_lossy().into_owned();
                    // (tables-unwrapped: tables start with each cell on one line, their wrap button shown)
                    if scene == "tables-unwrapped" {
                        crate::chat::set_tables_unwrapped(true);
                    }
                    if scene == "tables-hover" {
                        crate::chat::set_tables_hovered(true);
                    }
                    launch.scene.push(scene);
                }
                Some("--dark") => launch.dark = true,
                Some("--check") => launch.check = true,
                Some("--open") => launch.open = Some(value()?.to_string_lossy().into_owned()),
                _ => return Err(format!("Unknown option {}", arg.to_string_lossy())),
            }
        }
        Ok(launch)
    }
}

/// When the app started, for BAUDE_STALLS's log: main-thread stalls, and each time the chat's rows are drawn.
static STARTED: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();

fn since_start() -> u128 {
    STARTED.get().map_or(0, |at| at.elapsed().as_millis())
}

/// With BAUDE_STALLS: every main-thread stall over 40 ms logged, with when it ended.
fn watch_stalls() {
    if std::env::var_os("BAUDE_STALLS").is_none() {
        return;
    }
    let last = Cell::new(std::time::Instant::now());
    glib::timeout_add_local(Duration::from_millis(5), move || {
        let gap = last.get().elapsed().as_millis();
        if gap > 40 {
            eprintln!("stall {gap} ms ending at {} ms", since_start());
        }
        last.set(std::time::Instant::now());
        glib::ControlFlow::Continue
    });
}

pub fn run() -> ExitCode {
    STARTED.get_or_init(std::time::Instant::now);
    let launch = match Launch::parse() {
        Ok(launch) => Rc::new(launch),
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    let runtime = match tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::FAILURE;
        }
    };
    // (the GTK thread is in the runtime's context: Network spawns its connections from there)
    let _entered = runtime.enter();
    let app = adw::Application::builder()
        .application_id("ie.mpts.Baude.Gtk")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let result = Rc::new(Cell::new(ExitCode::SUCCESS));
    app.connect_startup(|app| {
        watch_stalls();
        // (a Bot of this Mac's browser hosted here as its host asks: emission_host.rs)
        #[cfg(target_os = "macos")]
        crate::emission_host::start(app, |bot| {
            // (only a Bot of this Mac's own host's, or its chats' own browser, "chats": another host's is its machine's)
            bot == "chats" || crate::app::active_shell().is_some_and(|shell| {
                shell.network.read(|state| state.hosts.remotes.values().any(|r| r.mine() && r.chats.iter().any(|c| c.id == bot)))
            })
        });
        // (the pointer's shape shown on macOS as it moves, and the magnifying glass over images: pointers.start)
        crate::pointers::start();
    });
    app.connect_activate({
        let result = Rc::clone(&result);
        move |app| match {
            crate::widgets::pointer_cursors();
            Shell::new(app, &launch)
        } {
            Ok(shell) => {
                shell.watch();
                if launch.check {
                    shell.check(app, Rc::clone(&result));
                    return;
                }
                shell.window.present();
                if let Some(open) = launch.open.clone() {
                    crate::dialogs::open_scene(&shell, &open);
                }
                if let Some(path) = launch.snapshot.clone() {
                    shell.capture(app, path, launch.scroll, Rc::clone(&result));
                }
                // (the fuzzer once the window's listed its chats and opened the one asked for)
                if let Some((seed, steps)) = launch.fuzz {
                    let weak = Rc::downgrade(&shell);
                    glib::timeout_add_local_once(Duration::from_secs(8), move || {
                        if let Some(shell) = weak.upgrade() {
                            crate::fuzz::run(&shell, seed, steps);
                        }
                    });
                }
            }
            Err(error) => {
                eprintln!("{error}");
                result.set(ExitCode::FAILURE);
                app.quit();
            }
        }
    });
    let _ = app.run_with_args(&["baude-gtk"]);
    result.get()
}

/// Cheap fingerprint of a host's raw `Transcript` so unchanged refreshes skip parsing and locking.
type TranscriptStamp = (u64, usize, Option<u64>, usize);

/// Small LRU cache of parsed chats so switching back to a recently opened chat is instantaneous.
type TranscriptCacheEntry = (
    HostItem,
    TranscriptStamp,
    Arc<ChatHistory>,
    Arc<Vec<Arc<ChatBlock>>>,
);
const TRANSCRIPT_CACHE_CAP: usize = 8;

thread_local! {
    /// A scene's zoom (zoom:Z), drawn in place of the settings' without saving anything.
    static SCENE_ZOOM: Cell<Option<f64>> = const { Cell::new(None) };
}

/// The chat's widgets: its conversation, its box and its status line (chatview.ChatView.build).

/// A chat well of the window's beside the active one, as it's kept while another's active: its well, the chat it
/// shows, and what the window draws for a chat (what it last drew, its parsed history, a parse going on, a send
/// going on). Drawn by the same code as the active one's: swapped in for a moment (Shell::swap_well).
pub(crate) struct Well {
    pub(crate) pane: Rc<ChatPane>,
    pub(crate) chat: Option<HostItem>,
    drawn: BTreeMap<&'static str, u64>,
    history: (Option<HostItem>, Arc<ChatHistory>),
    parts: Arc<Vec<Arc<ChatBlock>>>,
    parse_gen: u64,
    in_flight_parse: Option<(Option<HostItem>, Option<TranscriptStamp>)>,
    pending: bool,
    was_busy: bool,
}

impl Well {
    fn new(pane: Rc<ChatPane>, chat: Option<HostItem>) -> Self {
        Self {
            pane,
            chat,
            drawn: BTreeMap::new(),
            history: (None, Arc::new(ChatHistory::default())),
            parts: Arc::new(Vec::new()),
            parse_gen: 0,
            in_flight_parse: None,
            pending: false,
            was_busy: false,
        }
    }
}

/// A revert not sent yet (pre-Sayonara's windowdrafts.reverting): the message (its block, hidden with all after it, and
/// its record's uuid), its chat, the box's text before it (Esc's), and whether the rewind's been asked.
struct Reverting {
    block: Arc<ChatBlock>,
    uuid: String,
    chat: HostItem,
    draft: String,
    asked: bool,
}

pub struct ChatPane {
    voice: Rc<voice::Voice>,
    voice_ui: voice::VoiceUi,
    pub root: gtk::Box,
    pub transcript: chat::TranscriptView,
    /// The messages queued while the agent works, under the conversation (chat::queued_turn), and what they were
    /// last drawn for.
    /// The lines at the chat's end (client_core::chat::end_lines) and what they were last drawn for.
    pub end_lines: gtk::Box,
    /// The asks no call in the chat waits on, each a card of its own at its end (chat::unplaced_ask_card).
    unplaced: gtk::Box,
    /// The column the end lines and sign-in card are in: the chat's width, or the window's with Full-width text.
    ends_clamp: adw::Clamp,
    /// The chat's sign-in card (crate::chat_login).
    pub login_card: Rc<crate::chat_login::LoginCard>,
    end_drawn: RefCell<Option<(HostItem, Vec<client_core::chat::EndLine>, bool)>>,
    /// The chat whose Continue was pressed, till its host lists it as no longer cut short: "Continuing…".
    continuing: RefCell<Option<HostItem>>,
    /// "Context Exhausted", over the box while the conversation's more than its model's window holds.
    pub exhausted: gtk::Label,
    /// Replying to one of the chat's asks from its own box (BaudeInternal#499, #680): its bar over the box, and the ask.
    reply_bar: gtk::Box,
    replying: RefCell<Option<client_core::inbox::AskRef>>,
    pub queued: gtk::Box,
    pub queued_for: RefCell<Vec<(String, String)>>,
    /// A message of yours being taken back, not sent yet (⟳: Shell::start_revert).
    reverting: RefCell<Option<Reverting>>,
    /// The box you write in (a scene's glass over it while the chat's empty).
    pub composer: gtk::Overlay,
    /// A skin's greeting over the empty chat (skin.json's welcome).
    pub greeting: crate::skin::Greeting,
    pub scroller: gtk::ScrolledWindow,
    pub input: gtk::TextView,
    pub send: gtk::Button,
    pub work_mic: gtk::Button,
    /// The box's +: attach images, PDFs or files (attachments).
    pub attach: gtk::Button,
    /// What's attached, as chips over the box (attachments::strip).
    pub attached: gtk::Box,
    pub status: gtk::Label,
    /// The folder's button at the foot (status is its label).
    pub folder: gtk::Button,
    pub host: gtk::Label,
    pub cost: gtk::Label,
    pub context_bar: gtk::LevelBar,
    /// The count drawn in the bar ("24k / 200k"), chatparts.ContextMeter's.
    pub context_count: gtk::Label,
    /// Kept at the end as what's drawn grows (opened at its end, or followed there), till it's scrolled up.
    pub stick: Rc<Cell<bool>>,
    pub follow: Rc<crate::follow::FollowEnd>,
    pub dots: gtk::Label,
    pub tasks: gtk::Button,
    pub tasks_label: gtk::Label,
    /// Find in the chat (⌘F): its bar over the chat.
    pub find: Rc<crate::find::FindBar>,
}

/// The bar's controls for the chat (ChatView.make_header).
struct Controls {
    /// The chat's subscription, where its host has more than one for its model (client_core::account_picker).
    account: gtk::DropDown,
    account_choices: Rc<RefCell<Vec<client_core::account_picker::Choice>>>,
    fast: gtk::ToggleButton,
    model: gtk::MenuButton,
    /// The chat's own models and the one picked, as the header last worked them out: the palette's made from them
    /// as it opens (model_menu), so it's never an older one's.
    model_choices: RefCell<(Vec<ModelChoice>, String)>,
    model_icon: gtk::Image,
    model_label: gtk::Label,
    effort: gtk::DropDown,
    effort_values: RefCell<Vec<String>>,
    mode: gtk::DropDown,
    /// The modes the dropdown lists (chat::permission_modes for the chat's model), by position.
    mode_values: RefCell<Vec<&'static str>>,
    syncing: Cell<bool>,
}

/// A host's subscriptions as it last listed them, and when (asked again after ACCOUNTS_S), for the chat header's
/// picker; Some(None) while it's being asked.
type HostAccounts = RefCell<std::collections::HashMap<String, (std::time::Instant, Option<client_core::wire::types::AccountsReply>)>>;
const ACCOUNTS_S: u64 = 30;

thread_local! {
    /// The app's network, shared by its windows.
    static APP_NETWORK: RefCell<Option<Network>> = const { RefCell::new(None) };
    /// The app's windows (their shells), as they're opened.
    static SHELLS: RefCell<Vec<std::rc::Weak<Shell>>> = const { RefCell::new(Vec::new()) };
}

/// The window w is in, as its shell; else the one being used (active), else the first.
pub fn shell_for(w: &impl IsA<gtk::Widget>) -> Option<Rc<Shell>> {
    let root = w.as_ref().root().and_downcast::<gtk::Window>();
    SHELLS.with_borrow(|shells| {
        let live: Vec<Rc<Shell>> = shells.iter().filter_map(std::rc::Weak::upgrade).collect();
        live.iter()
            .find(|s| root.as_ref().is_some_and(|r| r == s.window.upcast_ref::<gtk::Window>()))
            .or_else(|| live.iter().find(|s| s.window.is_active()))
            .or_else(|| live.first())
            .cloned()
    })
}

/// The window being used, as its shell; else the first.
pub(crate) fn desktops()->Vec<Rc<Shell>> {
    SHELLS.with_borrow(|shells|shells.iter().filter_map(std::rc::Weak::upgrade).collect())
}
pub fn active_shell() -> Option<Rc<Shell>> {
    SHELLS.with_borrow(|shells| {
        let live: Vec<Rc<Shell>> = shells.iter().filter_map(std::rc::Weak::upgrade).collect();
        live.iter().find(|s| s.window.is_active()).or_else(|| live.first()).cloned()
    })
}

/// A window a restart kept (restart::others), opened again as it was: its folder, its chat, its size, its panel.
pub(crate) fn reopen_window(app: &adw::Application, window: &client_core::restart::WindowState) -> Option<Rc<Shell>> {
    let launch = Launch {
        theme: active_shell().and_then(|s| s.theme_given.clone()),
        cwd: Some(PathBuf::from(&window.cwd)).filter(|c| !c.as_os_str().is_empty()),
        session: window.session.clone(),
        size: window.size,
        panel: window.panel,
        ..Launch::default()
    };
    match Shell::new(app, &launch) {
        Ok(shell) => {
            shell.watch();
            shell.window.present();
            Some(shell)
        }
        Err(e) => {
            eprintln!("baude: a window kept by the restart didn't open again: {e}");
            None
        }
    }
}

/// A new Baude window (⌘N on a Mac, Ctrl+Shift+N elsewhere): the same hosts and chats, a new chat in it.
pub fn new_window(app: &adw::Application) {
    // (the theme the window it's opened from has, so a theme given at launch isn't undone by Settings' in a second
    // window: the skin's CSS is the whole app's)
    let launch = Launch { theme: active_shell().and_then(|s| s.theme_given.clone()), ..Launch::default() };
    match Shell::new(app, &launch) {
        Ok(shell) => {
            shell.watch();
            shell.window.present();
        }
        Err(e) => eprintln!("baude: no new window: {e}"),
    }
}

mod voice;

pub struct Shell {
    /// The chat a new one's to be started as a child of (a row's right-click → New session), till it's sent.
    new_child: RefCell<Option<client_core::chat::ChildOf>>,
    /// Each host's subscriptions as last listed (the header's subscription picker).
    host_accounts: HostAccounts,
    /// A chat moved onto another subscription here, till its host lists it so (the picker shows it picked meanwhile);
    /// and a count that redraws the picker as a move's answered either way.
    account_moved: RefCell<std::collections::HashMap<HostItem, String>>,
    account_rev: Cell<u32>,
    pub window: adw::ApplicationWindow,
    /// This window's number, never another's (a closed window's state, kept by it, isn't taken for a new one's).
    pub serial: usize,
    /// The window's own frame: its chat area the first of its tiles, split beside as any frame's (frames.rs).
    pub(crate) main_frame: Rc<crate::frames::Frame>,
    /// The theme given at launch (--theme), over Settings', if one was: a new window opened from this one has it too.
    pub theme_given: Option<PathBuf>,
    /// The window's content in an overlay: a theme's scene goes under it (scene.rs).
    pub host: gtk::Overlay,
    pub network: Network,
    pub view: RefCell<ViewState>,
    pub style: Style,
    pub cwd: RefCell<PathBuf>,
    options: RefCell<ChatOptions>,
    /// settings.json, watched: what another app (or this) changes in it is taken as it's written.
    pub settings: SettingsFile,
    /// What each chat's agent was asked as it was opened (its models, effort, context), by chat.
    asked: RefCell<std::collections::HashMap<HostItem, ChatAsked>>,
    initial_session: RefCell<Option<String>>,
    pending: Cell<bool>,
    was_busy: Cell<bool>,
    /// The working dots over time: when the open chat's agent last said something (client_core::dots).
    dots: RefCell<client_core::dots::DotsClock>,
    pub drafts: RefCell<BTreeMap<Option<HostItem>, String>>,
    /// The chats opened in this window, watched for their turns' ends while you aren't looking (desktop notifications).
    turn_watch: RefCell<client_core::notify::Watch>,
    /// The open chat's box kept by its host (host_draft): every head's the same, on any machine.
    pub host_draft: RefCell<Option<crate::host_draft::HostDraft>>,
    /// What's attached to the message being written (attachments).
    /// What's attached to the message being written, a chat's own as its draft is (attachments).
    pub attachments: RefCell<BTreeMap<Option<HostItem>, Vec<client_core::inboxask::Attachment>>>,
    /// The open chat's transcript as it's been taken in (ChatHistory::update), and the chat it's of.
    history: RefCell<(Option<HostItem>, Arc<ChatHistory>)>,
    /// The last turn's end told its host as seen (the chat, the end's uuid): told once each (tell_seen).
    seen_told: RefCell<Option<(HostItem, String)>>,
    /// The folder a New session on another host starts in, by host (Open a folder on <host>); its home if none.
    remote_cwd: RefCell<std::collections::HashMap<String, String>>,
    /// The chat and model the context usage was last shown for: a model picked since asks it again.
    usage_for: RefCell<Option<(Option<HostItem>, Option<String>)>>,
    /// The parsed blocks of the open chat (shared via Arc with the virtualised ListView).
    parts: RefCell<Arc<Vec<Arc<ChatBlock>>>>,
    /// Recently parsed chats kept in memory so switching back needs zero re-parsing.
    transcript_cache: RefCell<Vec<TranscriptCacheEntry>>,
    /// Generation counter for off-main-thread transcript parses; stale results are discarded.
    parse_gen: Cell<u64>,
    /// The `(item, stamp)` currently being parsed off-thread, to avoid duplicate spawns.
    in_flight_parse: RefCell<Option<(Option<HostItem>, Option<TranscriptStamp>)>>,
    /// The older pages asked for (chat, where what was held of it started): each asked once.
    fetching_older: RefCell<std::collections::BTreeSet<(HostItem, u64)>>,
    /// What each part of the window was last drawn from, so a change elsewhere doesn't redraw it.
    drawn: RefCell<BTreeMap<&'static str, u64>>,
    note: RefCell<String>,

    title: gtk::Label,
    health: gtk::MenuButton,
    health_detail: gtk::Label,
    controls: Controls,
    pub sidebar: Sidebar,
    pub main_stack: gtk::Stack,
    pub(crate) workspace: gtk::Box,
    pub frame_headers: gtk::Stack,
    /// The Shared page: the Shared notebook, from the host that keeps it.
    shared: Rc<crate::docs_pane::DocsPane>,
    /// Which look for that host is the latest (an older one's answer let go).
    shared_looking: Cell<u32>,
    shared_target: RefCell<Option<client_core::docs::DocsTarget>>,
    /// The active chat well: the window's open chat, what its header, side panel and left bar follow (wells).
    chat: RefCell<Rc<ChatPane>>,
    /// The window's chat wells (the chat column, as many times as it's split to hold: owner, 2026-12-13), each with
    /// the chat it shows; which is active (client_core::wells).
    pub(crate) wells: RefCell<client_core::wells::Wells>,
    pub(crate) well_panes: RefCell<std::collections::HashMap<client_core::wells::WellId, Well>>,
    /// An inactive well being drawn (swapped in for it): what's only the open chat's (marked seen, told the desktop,
    /// its draft kept, the focus) not done.
    pub(crate) drawing_inactive: Cell<bool>,
    pub panel: SidePanel,
    /// The Inbox page (inbox.rs).
    pub inbox: Rc<crate::inbox::InboxPage>,
    /// Meta's page: its conversation, actions and box (meta_page.rs).
    pub meta: Rc<crate::meta_page::MetaPage>,
    pub fixes: Rc<crate::fixes_page::FixesPage>,
    /// What the scenes asked of the side panel's pages (--scene), for the pages to act on once their data's in.
    pub scene: Vec<String>,
    /// The header's Signal button (side_panel::signal::header), and the window's toasts.
    pub signal_btn: gtk::MenuButton,
    pub toasts: adw::ToastOverlay,
}

impl Shell {
    /// The active chat well's widgets wired (its box, its send and attach buttons, its @ and / lists, its find bar, its
    /// status line's folder and tasks, its scrolling): every well is, as it's made, each while it's the active one, so
    /// what they do acts on whichever well is active then (a well's made active as it's pressed or focused).
    pub(crate) fn wire_well(self: &Rc<Self>) {
        let shell = self;
        shell.chat().find.connect(shell);
        // (a right-click → New session being written: its grey row in the sidebar titled as it's typed)
        let weak = Rc::downgrade(shell);
        // (drawn again only as its would-be title changes: a word typed, not each letter)
        let titled = RefCell::new(None::<String>);
        shell.chat().input.buffer().connect_changed(move |_| {
            let Some(shell) = weak.upgrade() else { return };
            crate::host_draft::changed(&shell);
            let Some((_, typed)) = shell.pending_child() else {
                titled.borrow_mut().take();
                return;
            };
            let title = client_core::desktop::pending_title(&typed);
            if titled.borrow().as_deref() != Some(title.as_str()) {
                *titled.borrow_mut() = Some(title);
                shell.sidebar.fill(&shell);
            }
        });
        // (the folder at its foot, a button of just its text: lit as the pointer's over it, a click to work in
        // another, as ☰'s Open folder did)
        clicked(&shell.chat().folder, shell, |shell| shell.change_folder());
        clicked(&shell.chat().tasks, shell, |shell| {
            shell.panel.show_panel(shell, true, None);
        });
        clicked(&shell.chat().send, shell, |shell| {
            // (a revert waiting, not asked yet: sending makes it; once asked, the button's Stop again)
            if shell.chat().reverting.borrow().as_ref().is_some_and(|r| !r.asked) {
                shell.send();
            } else if shell.voice_here() && (shell.chat().voice.stopping() || shell.is_busy()) {
                shell.cancel_voice_reply();
            } else if !shell.voice_here() && shell.is_busy() {
                shell.control(ChatSetting::Interrupt);
            } else if shell.finish_dictation(false) {
                return;
            } else if shell.voice_button() {
                shell.toggle_voice();
            } else {
                shell.send();
            }
        });
        // (⟳ beside your messages: the well it's in is the active one by then, its press made it so)
        let (weak, can) = (Rc::downgrade(shell), Rc::downgrade(shell));
        shell.chat().transcript.set_revert(
            Rc::new(move |block| {
                if let Some(shell) = weak.upgrade() {
                    shell.start_revert(block);
                }
            }),
            Rc::new(move || can.upgrade().is_some_and(|s| s.can_revert())),
        );
        // (the reply bar's ×: what's sent goes to the chat again)
        if let Some(off) = shell.chat().reply_bar.last_child().and_downcast::<gtk::Button>() {
            let weak = Rc::downgrade(shell);
            off.connect_clicked(move |_| {
                if let Some(shell) = weak.upgrade() {
                    shell.reply_to(None);
                }
            });
        }
        // (Esc in the pane, nothing in it taking it first: a revert not sent put back)
        let esc = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(shell);
        esc.connect_key_pressed(move |_, key, _, _| {
            if key == gdk::Key::Escape && weak.upgrade().is_some_and(|s| s.cancel_revert()) {
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        shell.chat().root.add_controller(esc);
        crate::attachments::wire(shell);
        crate::palette::attach_at_list(shell, &shell.chat().input);
        // (the / list: Baude's own commands and the agent's)
        crate::slash_list::attach(shell, &shell.chat().input);
        // (⌘↩ / Ctrl+Enter: sent; while the chat's at a turn, a tap queues it, held for review::HOLD_MS it jumps the
        // queue and goes now)
        wire_send_hold(shell);
        // (scrolled to its top: its own chat's older page, whether or not it's the active well)
        let (weak, pane) = (Rc::downgrade(shell), Rc::downgrade(&shell.chat()));
        shell.chat().transcript.set_on_top(move || {
            let (Some(shell), Some(pane)) = (weak.upgrade(), pane.upgrade()) else { return };
            if Rc::ptr_eq(&shell.chat(), &pane) {
                return shell.fetch_older();
            }
            let id = shell.well_panes.borrow().iter().find(|(_, w)| Rc::ptr_eq(&w.pane, &pane)).map(|(id, _)| *id);
            if let Some(id) = id {
                shell.with_well(id, |s| s.fetch_older());
            }
        });
        shell.chat().login_card.wire(shell);
        // (scrolled to its end: seen, if the rest holds)
        let weak = Rc::downgrade(shell);
        shell.chat().follow.adjustment().connect_value_changed(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.tell_seen();
            }
        });
        // (and as its content's laid out: a short chat's end is on screen with nothing scrolled)
        let weak = Rc::downgrade(shell);
        shell.chat().follow.adjustment().connect_upper_notify(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.tell_seen();
            }
        });
        shell.wire_voice_well();
    }

    /// Well id's kept state and the window's (the active well's) exchanged: done once to draw it as the window
    /// draws its chat, and again to put it back (or, on activate, left so).
    fn swap_well(&self, well: &mut Well) {
        std::mem::swap(&mut *self.chat.borrow_mut(), &mut well.pane);
        std::mem::swap(&mut self.view.borrow_mut().selected_chat, &mut well.chat);
        std::mem::swap(&mut *self.drawn.borrow_mut(), &mut well.drawn);
        std::mem::swap(&mut *self.history.borrow_mut(), &mut well.history);
        std::mem::swap(&mut *self.parts.borrow_mut(), &mut well.parts);
        well.parse_gen = self.parse_gen.replace(well.parse_gen);
        std::mem::swap(&mut *self.in_flight_parse.borrow_mut(), &mut well.in_flight_parse);
        well.pending = self.pending.replace(well.pending);
        well.was_busy = self.was_busy.replace(well.was_busy);
    }

    /// f run with well id swapped in as the window's chat (the active one's state kept aside meanwhile).
    fn with_well<T>(self: &Rc<Self>, id: client_core::wells::WellId, f: impl FnOnce(&Rc<Self>) -> T) -> Option<T> {
        let mut well = self.well_panes.borrow_mut().remove(&id)?;
        self.swap_well(&mut well);
        let was = self.drawing_inactive.replace(true);
        let out = f(self);
        self.drawing_inactive.set(was);
        self.swap_well(&mut well);
        self.well_panes.borrow_mut().insert(id, well);
        Some(out)
    }

    /// Well id made the active one: the window's open chat its chat, its header, side panel and left bar following it.
    pub(crate) fn activate_well(self: &Rc<Self>, id: client_core::wells::WellId) {
        // (never while a well's swapped in to be drawn: what's active and what's kept would part)
        if self.drawing_inactive.get() {
            return;
        }
        let old = self.wells.borrow().active();
        if old == id || !self.well_panes.borrow().contains_key(&id) {
            return;
        }
        // (the box let go of as a chat switched away from is: what's typed in it saved for its chat, by its own box)
        crate::host_draft::leave(self);
        self.save_draft();
        self.wells.borrow_mut().activate(id);
        let Some(mut well) = self.well_panes.borrow_mut().remove(&id) else { return };
        self.swap_well(&mut well);
        // (what the window draws for its open chat drawn again whole: the side panel's pages, the header)
        self.drawn.borrow_mut().clear();
        // (its options and folder the chat's own, as opening it does)
        if let Some(item) = self.view.borrow().selected_chat.clone() {
            let chat = self.network.read(|app| app.session(&item).cloned());
            *self.options.borrow_mut() = chat.as_ref().map(ChatOptions::from_session).unwrap_or_default();
            if let Some(cwd) = chat.and_then(|chat| chat.cwd.flatten()) {
                *self.cwd.borrow_mut() = cwd.into();
            }
        }
        // (what was active kept as the others are)
        self.well_panes.borrow_mut().insert(old, well);
        for (wid, w) in self.well_panes.borrow().iter() {
            w.pane.root.remove_css_class("well-active");
            let _ = wid;
        }
        self.chat().root.add_css_class("well-active");
        self.refresh();
    }

    /// A new chat well showing chat (None: a new chat's), wired as every well is, not yet active: its id and widget.
    pub(crate) fn add_well(self: &Rc<Self>, chat: Option<HostItem>) -> (client_core::wells::WellId, gtk::Widget) {
        let pane = Rc::new(chat_pane(Rc::clone(&self.chat().voice)));
        let id = self.wells.borrow_mut().add();
        let widget = pane.root.clone().upcast::<gtk::Widget>();
        // (wired as it's made, active for the moment it takes)
        let mut well = Well::new(Rc::clone(&pane), chat.clone());
        self.swap_well(&mut well);
        self.wire_well();
        self.swap_well(&mut well);
        self.well_panes.borrow_mut().insert(id, well);
        // (its chat's draft in its box, as opening it puts it)
        if let Some(text) = self.drafts.borrow().get(&chat).cloned() {
            pane.input.buffer().set_text(&text);
        }
        self.activates_well(&widget, id);
        // (fetched and attached as the window's open chat is: its transcript from where it's held, its asks and
        // usage, its turns watched)
        if let Some(chat) = chat {
            self.network.read(|app| self.turn_watch.borrow_mut().watch(app, &chat));
            self.with_well(id, |s| s.fetch(chat, true));
        }
        self.draw_inactive_wells();
        (id, widget)
    }

    /// widget (a well's) made the window's active well as it's pressed (before what's pressed acts) or focused (Tab).
    fn activates_well(self: &Rc<Self>, widget: &gtk::Widget, id: client_core::wells::WellId) {
        // (any button: a right-click's menu (Bookmark…) is the well's own chat's)
        let press = gtk::GestureClick::builder().button(0).build();
        press.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(self);
        press.connect_pressed(move |_, _, _, _| {
            if let Some(shell) = weak.upgrade() {
                shell.activate_well(id);
            }
        });
        widget.add_controller(press);
        let focus = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(self);
        focus.connect_enter(move |_| {
            if let Some(shell) = weak.upgrade() {
                shell.activate_well(id);
            }
        });
        widget.add_controller(focus);
    }

    /// Well id closed (the window's first never is): the next made active if it was.
    pub(crate) fn close_well(self: &Rc<Self>, id: client_core::wells::WellId) -> Result<(), String> {
        let active = self.wells.borrow().active();
        if id == active {
            let next = self.wells.borrow().ids().iter().copied().find(|w| *w != id).ok_or("The window's only chat stays")?;
            self.activate_well(next);
        }
        self.wells.borrow_mut().remove(id)?;
        // (the keys given back to the active well's box: never left on a pane that's gone)
        let input = self.chat().input.clone();
        glib::idle_add_local_once(move || {
            if input.is_mapped() {
                input.grab_focus();
            }
        });
        // (what's typed in its box kept as its chat's draft)
        if let Some(well) = self.well_panes.borrow_mut().remove(&id) {
            let buffer = well.pane.input.buffer();
            let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).trim().to_owned();
            if !text.is_empty() {
                self.drafts.borrow_mut().insert(well.chat.clone(), text);
            }
        }
        Ok(())
    }

    /// Every well but the active one drawn as the window draws its chat: its conversation, its status line (working
    /// dots, model, cost, context), the lines at its end.
    pub(crate) fn draw_inactive_wells(self: &Rc<Self>) {
        let ids: Vec<_> = self.wells.borrow().inactive().collect();
        for id in ids {
            self.with_well(id, |shell| {
                shell.refresh_width();
                shell.refresh_end_lines();
                shell.chat().login_card.refresh(shell);
                shell.refresh_transcript(false);
                shell.refresh_asks();
                shell.refresh_queue();
                shell.refresh_status();
                shell.chat().greeting.follow(shell.chat_len() == 0 && !shell.chat().voice_ui.bubble.get_visible());
            });
        }
    }

    /// The chat well id shows (the active one's: the window's open chat).
    pub(crate) fn well_chat(&self, id: client_core::wells::WellId) -> Option<HostItem> {
        if id == self.wells.borrow().active() {
            self.view.borrow().selected_chat.clone()
        } else {
            self.well_panes.borrow().get(&id).and_then(|w| w.chat.clone())
        }
    }

    /// The window's wells beside its first, as a restart keeps them (each split to the right of the last), and which
    /// is active.
    pub(crate) fn well_states(&self) -> (Vec<client_core::wells::WellState>, client_core::wells::WellId) {
        let wells = self.wells.borrow();
        let states = wells
            .ids()
            .iter()
            .copied()
            .filter(|id| *id != 0)
            .map(|id| client_core::wells::WellState {
                id,
                session: self.well_chat(id).map(|c| c.id),
                of: 0,
                side: "right".into(),
            })
            .collect();
        (states, wells.active())
    }

    /// The active chat well.
    pub(crate) fn chat(&self) -> Rc<ChatPane> {
        Rc::clone(&self.chat.borrow())
    }

    fn new(
        app: &adw::Application,
        launch: &Launch,
    ) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        ensure_icons();
        // (the theme Settings picked unless one's given; one that won't load leaves Default: BaudeInternal#1043)
        let picked = launch
            .theme
            .is_none()
            .then(client_core::themes::picked)
            .flatten();
        let style = match Style::new(launch.theme.as_deref().or(picked.as_deref()), launch.dark) {
            Ok(style) => style,
            Err(error) if picked.is_some() => {
                eprintln!("baude: the theme picked in Settings didn't load: {error}");
                Style::new(None, launch.dark)?
            }
            Err(error) => return Err(error),
        };
        // (one network for every window: their lists the same, the hosts reached once)
        let network = match APP_NETWORK.with_borrow(Clone::clone) {
            Some(network) => network,
            None => {
                let network = Network::start(NetworkOptions::default())?;
                APP_NETWORK.with_borrow_mut(|n| *n = Some(network.clone()));
                network
            }
        };
        let settings = SettingsFile::open_default()?;
        let (width, height) = launch.size.unwrap_or((1150, 800));
        let window = adw::ApplicationWindow::builder()
            .application(app)
            .title("Baude")
            .default_width(width)
            .default_height(height)
            .build();

        // the bar
        let header = adw::HeaderBar::new();
        let sidebar_btn = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic")
            .tooltip_text("Sessions sidebar (Ctrl+B)")
            .active(true)
            .build();
        header.pack_start(&sidebar_btn);
        let health_detail = paragraph("");
        health_detail.set_max_width_chars(44);
        margins(&health_detail, 10, 8);
        let health = gtk::MenuButton::builder()
            .icon_name("document-open-recent-symbolic")
            .valign(gtk::Align::Center)
            .margin_start(2)
            .popover(&gtk::Popover::builder().child(&health_detail).build())
            .css_classes(["flat"])
            .build();
        header.pack_start(&health);
        let title = gtk::Label::builder()
            .label(say("sidebar.new_session", &[]))
            .max_width_chars(48)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["title", "baude-title"])
            .build();
        header.set_title_widget(Some(&title));
        let panel_btn = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-right-symbolic")
            .tooltip_text(format!(
                "{} (Ctrl+Alt+B)",
                say("side_panel.toggle_tip", &[])
            ))
            .active(launch.panel)
            .build();
        // (☰, in sections as the Python app's: main_menu)
        let menu = crate::main_menu::model();
        let menu_btn = gtk::MenuButton::builder()
            .icon_name("open-menu-symbolic")
            .menu_model(&menu)
            .tooltip_text(say("chat_header.menu", &[]))
            .build();
        let signal_btn = gtk::MenuButton::builder()
            .icon_name("insert-link-symbolic")
            .sensitive(false)
            .build();
        let toasts = adw::ToastOverlay::new();
        header.pack_end(&menu_btn);
        header.pack_end(&panel_btn);
        header.pack_end(&signal_btn);
        let model_icon = gtk::Image::builder().pixel_size(16).visible(false).build();
        let model_label = gtk::Label::new(None);
        let model_face = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        model_face.append(&model_icon);
        model_face.append(&model_label);
        let account_choices: Rc<RefCell<Vec<client_core::account_picker::Choice>>> = Rc::default();
        let controls = Controls {
            account: account_dropdown(Rc::clone(&account_choices)),
            account_choices,
            fast: gtk::ToggleButton::builder()
                .icon_name("baude-fast-symbolic")
                .tooltip_text(say("chat_header.fast_tip", &[]))
                .valign(gtk::Align::Center)
                .visible(false)
                .build(),
            model: gtk::MenuButton::builder()
                .child(&model_face)
                .tooltip_text(say("common.model", &[]))
                .always_show_arrow(true)
                .css_classes(["choice", "model-picker"])
                .build(),
            model_choices: RefCell::default(),
            model_icon,
            model_label,
            effort: choice_dropdown(&say("chat_header.effort_tip", &[])),
            effort_values: RefCell::default(),
            mode: choice_dropdown(&say("chat_header.mode_tip", &[])),
            mode_values: RefCell::default(),
            syncing: Cell::new(false),
        };
        controls.fast.add_css_class("baude-fast"); // (added: css_classes would drop a toggle's own "toggle")
        controls.effort.set_sensitive(false);
        let control_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        for widget in [
            controls.account.upcast_ref::<gtk::Widget>(),
            controls.fast.upcast_ref::<gtk::Widget>(),
            controls.model.upcast_ref(),
            controls.effort.upcast_ref(),
            controls.mode.upcast_ref(),
        ] {
            control_box.append(widget);
        }
        header.pack_end(&control_box);
        // (split the window, as a frame splits: a terminal, browser, Kubernetes or Docker beside the chat: frames.rs)
        header.pack_end(&crate::frames::split_menu());

        // the chat and the main area
        let chat = chat_pane(Rc::new(voice::Voice::new()));
        // (as narrow as the page shown needs, not the widest of them all: a page it isn't showing never holds a split chat open)
        let main_stack = gtk::Stack::builder().hexpand(true).vexpand(true).hhomogeneous(false).build();
        main_stack.add_named(&inside(&chat.root, true), Some("chat"));
        let inbox = crate::inbox::InboxPage::new();
        main_stack.add_named(&inside(&inbox.root, true), Some("inbox"));
        // (the Shared notebook, as a Bot's Memory page shows a Bot's: shareddocs.SharedPage)
        let shared = crate::docs_pane::DocsPane::new();
        // (not wrapped dark: its breadcrumb and list on the frame's colour, only the page on the dark inside, as the
        // Memory page has them)
        main_stack.add_named(&shared.root, Some("shared"));
        // (Meta: its conversation, its actions and its box: meta_page.rs)
        let meta = crate::meta_page::MetaPage::new();
        main_stack.add_named(&inside(&meta.root, true), Some("meta"));
        // (☰ → Ongoing Feedback: fixes_page.rs)
        let fixes = crate::fixes_page::FixesPage::new();
        main_stack.add_named(&inside(&fixes.root, true), Some("fixes"));
        let main_column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .build();
        main_column.append(&main_stack);
        let frame_headers = crate::frames::headers();

        let panel = SidePanel::new();
        panel.root.set_visible(launch.panel);
        // (the main column the first pane of the window's tiles: split beside, as any frame's, by its header's menu
        // or Meta: frames::main_frame)
        let main_frame = crate::frames::main_frame(&window, &frame_headers, main_column.upcast_ref());
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&main_frame.body())
            .end_child(&panel.root)
            .resize_start_child(true)
            .resize_end_child(false)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .wide_handle(false)
            .css_classes(["main-split", "inside-before"])
            .build();
        let sidebar = Sidebar::new();
        let outer = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&sidebar.root)
            .end_child(&split)
            .resize_start_child(false)
            .resize_end_child(true)
            .shrink_start_child(false)
            .shrink_end_child(false)
            .wide_handle(false)
            .css_classes(["main-split", "inside-after"])
            .build();
        let toolbar = adw::ToolbarView::new();
        toolbar.add_css_class("baude-frame");
        frame_headers.add_named(&header, Some("chat"));
        crate::frames::track(&main_column, &frame_headers, &header);
        toolbar.add_top_bar(&frame_headers);
        let workspace = gtk::Box::new(gtk::Orientation::Vertical, 0);
        outer.set_vexpand(true);
        workspace.append(&outer);
        toasts.set_child(Some(&workspace));
        toolbar.set_content(Some(&toasts));
        // (an overlay over the whole window: a theme's scene goes under it, main_scene)
        let host = gtk::Overlay::builder().child(&toolbar).build();
        window.set_content(Some(&host));
        let cwd = launch.cwd.clone().unwrap_or(std::env::current_dir()?);
        let shell = Rc::new(Self {
            main_frame,
            new_child: RefCell::default(),
            host_accounts: RefCell::default(),
            account_moved: RefCell::default(),
            account_rev: Cell::new(0),
            window,
            host,
            network,
            view: RefCell::new(ViewState {
                side_panel_open: launch.panel,
                sidebar_grouping: SidebarGrouping::from_setting(&settings.current()),
                chat_groups: settings.current().chat_groups.clone().unwrap_or_default(),
                hidden_chats: settings.current().hidden_remote.clone().unwrap_or_default().into_keys().collect(),
                ..ViewState::default()
            }),
            style,
            cwd: RefCell::new(cwd),
            options: RefCell::new(ChatOptions::new_chat()),
            settings,
            asked: RefCell::default(),
            initial_session: RefCell::new(launch.session.clone()),
            pending: Cell::new(false),
            was_busy: Cell::new(false),
            dots: RefCell::default(),
            drafts: RefCell::default(),
            turn_watch: RefCell::default(),
            host_draft: RefCell::default(),
            attachments: RefCell::default(),
            history: RefCell::new((None, Arc::new(ChatHistory::default()))),
            seen_told: RefCell::default(),
            remote_cwd: RefCell::default(),
            usage_for: RefCell::default(),
            parts: RefCell::new(Arc::new(Vec::new())),
            transcript_cache: RefCell::default(),
            parse_gen: Cell::new(0),
            in_flight_parse: RefCell::default(),
            fetching_older: RefCell::default(),
            drawn: RefCell::default(),
            note: RefCell::default(),
            title,
            health,
            health_detail,
            controls,
            sidebar,
            main_stack,
            workspace,
            frame_headers,
            shared,
            meta,
            fixes,
            shared_looking: Cell::new(0),
            shared_target: RefCell::default(),
            chat: RefCell::new(Rc::new(chat)),
            wells: RefCell::default(),
            well_panes: RefCell::default(),
            drawing_inactive: Cell::new(false),
            panel,
            inbox,
            scene: launch.scene.clone(),
            theme_given: launch.theme.clone(),
            serial: {
                thread_local!(static SERIALS: Cell<usize> = const { Cell::new(0) });
                SERIALS.set(SERIALS.get() + 1);
                SERIALS.get()
            },
            signal_btn: signal_btn.clone(),
            toasts: toasts.clone(),
        });
        SHELLS.with_borrow_mut(|shells| {
            shells.retain(|s| s.upgrade().is_some());
            shells.push(Rc::downgrade(&shell));
        });
        let owner = RefCell::new(Some(Rc::clone(&shell)));
        shell.window.connect_close_request(move |window| {
            if let Some(shell) = owner.borrow_mut().take() {
                crate::side_panel::signal::forget(&shell);
                crate::main_scene::forget(&shell);
            }
            crate::lightbox::forget(window.upcast_ref());
            glib::Propagation::Proceed
        });
        shell.actions();
        shell.meta.connect(&shell);
        if launch.theme.is_none() {
            shell.follow_theme();
        }
        // (not a scene's or a snapshot's run: a build landing mid-run would restart it without them)
        if launch.snapshot.is_none() && launch.scene.is_empty() && launch.open.is_none() && launch.fuzz.is_none() {
            watch_rebuilds(&shell);
            crate::app_update::start(&shell);
            crate::app_update::attach(&shell);
        }
        let weak = Rc::downgrade(&shell);
        crate::skin::on_change(move || {
            if let Some(shell) = weak.upgrade() {
                glib::idle_add_local_once(move || shell.dress());
            }
        });
        shell.dress();
        shell.sidebar.connect(&shell);
        shell.panel.connect(&shell);
        if let Some(page) = launch.page.as_deref() {
            match client_core::side_panel::Page::from_key(page) {
                Some(page) => shell.panel.show(page),
                None => eprintln!("baude: no side panel page {page}"),
            }
        }
        // (the side bars slide in and out, the panel at the width it was dragged to: side_panel::slide)
        shell.panel.attach(
            &shell,
            &split,
            &panel_btn,
            &outer,
            shell.sidebar.root.upcast_ref(),
            &sidebar_btn,
        );
        // The first chat can be selected before the window maps, when GTK otherwise
        // gives Space to the first sidebar action.
        let input = shell.chat().input.clone();
        shell.window.connect_map(move |_| {
            if input.is_mapped() { input.grab_focus(); }
        });
        let escape=gtk::EventControllerKey::new();
        escape.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak=Rc::downgrade(&shell);
        escape.connect_key_pressed(move|_,key,_,state|{
            if let Some(shell)=weak.upgrade() {
                if key==gdk::Key::Escape && shell.meta_in(&shell.workspace){
                    shell.meta_shell(false);
                    return glib::Propagation::Stop
                }
                if key==gdk::Key::slash && state.intersects(gdk::ModifierType::CONTROL_MASK|gdk::ModifierType::META_MASK){
                    shell.meta_shell(!shell.meta_in(&shell.workspace));
                    return glib::Propagation::Stop
                }
            }
            glib::Propagation::Proceed
        });
        shell.window.add_controller(escape);
        shell.wire_voice();
        shell.connect_controls();
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&shell);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(shell) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if !state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK) {
                return glib::Propagation::Proceed;
            }
            match key {
                // (text zoom, as Python's: + and = both, − and _, 0 back to the Global Scale)
                gdk::Key::plus | gdk::Key::equal | gdk::Key::KP_Add => shell.zoom_by(Some(0.1)),
                gdk::Key::minus | gdk::Key::underscore | gdk::Key::KP_Subtract => shell.zoom_by(Some(-0.1)),
                gdk::Key::_0 | gdk::Key::KP_0 => shell.zoom_by(None),
                // (⌘K / Ctrl+K: every name, searched: pickers.RefPalette)
                gdk::Key::k | gdk::Key::K => crate::palette::open_palette(&shell),
                // (⌘P / Ctrl+P: a new pane, its kind picked, beside the one with the focus)
                gdk::Key::p | gdk::Key::P if !state.contains(gdk::ModifierType::SHIFT_MASK) => crate::frames::pane_picker(&shell),
                // (⌘⇧F / Ctrl+Shift+F: every chat's words on every host searched)
                gdk::Key::f | gdk::Key::F if state.contains(gdk::ModifierType::SHIFT_MASK) => crate::transcript_search::open(&shell),
                // (a new window: ⌘N on a Mac, Ctrl+Shift+N elsewhere; Ctrl+N a new chat, as Python's)
                gdk::Key::n | gdk::Key::N
                    if (cfg!(target_os = "macos") && state.contains(gdk::ModifierType::META_MASK))
                        || (!cfg!(target_os = "macos")
                            && state.contains(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::SHIFT_MASK)) =>
                {
                    if let Some(app) = shell.window.application().and_downcast::<adw::Application>() {
                        if state.contains(gdk::ModifierType::SHIFT_MASK){crate::frames::choose(&shell,&app);}else{new_window(&app)}
                    }
                }
                gdk::Key::n => {
                    let cwd = shell.cwd.borrow().clone();
                    shell.new_chat(cwd)
                }
                gdk::Key::b if state.contains(gdk::ModifierType::ALT_MASK) => {
                    shell.panel.toggle_panel(&shell)
                }
                gdk::Key::b => shell.panel.frame().sidebar_slide.toggle(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        shell.window.add_controller(keys);
        shell.wire_well();
        shell.activates_well(&shell.chat().root.clone().upcast(), 0);
        crate::dialogs::install(&shell);
        shell.refresh();
        Ok(shell)
    }

    /// The watched chats whose turn ended, or that wait on you, while you weren't looking: said by the desktop
    /// (windowsignal.tell_desktop); the open chat's notification taken back once it's seen (seen_chat).
    /// The lines at the open chat's end (baudewindow.show_cut, show_resume): "Cut short by a restart" and Continue,
    /// "Resumes at 3:20 PM" and Cancel; drawn again only when they change.
    fn refresh_end_lines(self: &Rc<Self>) {
        let item = self.view.borrow().selected_chat.clone();
        let mut lines = self.current_chat().map(|c| client_core::chat::end_lines(&c)).unwrap_or_default();
        // (a scene's end-lines: cut short, and resuming in an hour)
        if self.scene.iter().any(|s| s == "end-lines") {
            lines = vec![
                client_core::chat::EndLine::Cut,
                client_core::chat::EndLine::Resume(client_core::chat::resume_line(client_core::when::now() + 3600.0)),
            ];
        }
        let continuing = {
            let pane = self.chat();
            let mut going = pane.continuing.borrow_mut();
            // (its host lists it as carried on: Continue's done)
            // (kept while another chat's open: back on it before its host's said, still Continuing…, not a second Continue)
            if going.is_some() && going.as_ref() == item.as_ref() && !lines.contains(&client_core::chat::EndLine::Cut) {
                *going = None;
            }
            going.is_some() && going.as_ref() == item.as_ref()
        };
        let state = item.clone().map(|i| (i, lines.clone(), continuing));
        if *self.chat().end_drawn.borrow() == state {
            return;
        }
        *self.chat().end_drawn.borrow_mut() = state;
        let holder = &self.chat().end_lines;
        while let Some(child) = holder.first_child() {
            holder.remove(&child);
        }
        let Some(item) = item else { return };
        for line in lines {
            let row = gtk::Box::builder().spacing(8).halign(gtk::Align::Start).css_classes(["cut-note"]).build();
            let said = |text: &str| gtk::Label::builder().label(text).xalign(0.0).css_classes(["dim-label"]).build();
            match line {
                client_core::chat::EndLine::Cut if continuing => {
                    row.append(&gtk::Spinner::builder().spinning(true).build());
                    row.append(&said(&say("cut_short.continuing", &[])));
                }
                client_core::chat::EndLine::Cut => {
                    row.append(&said(&say("cut_short.line", &[])));
                    let message = say("cut_short.message", &[]);
                    let go = gtk::Button::builder()
                        .label(say("common.continue", &[]))
                        .tooltip_text(say("cut_short.tip", &[("message", message.as_str().into())]))
                        .build();
                    let (weak, item) = (Rc::downgrade(self), item.clone());
                    go.connect_clicked(move |_| {
                        let Some(shell) = weak.upgrade() else { return };
                        let Some(client) = shell.network.client(&item.host) else { return };
                        *shell.chat().continuing.borrow_mut() = Some(item.clone());
                        shell.refresh_end_lines();
                        let (id, message) = (item.id.clone(), message.clone());
                        let task = tokio::spawn(async move { client.send_chat(&id, &message).await.map(drop) });
                        // (it couldn't be sent: the line back, its Continue to press again)
                        shell.finish_or(task, |_, ()| {}, |shell| {
                            shell.chat().continuing.borrow_mut().take();
                            shell.refresh_end_lines();
                        });
                    });
                    row.append(&go);
                }
                client_core::chat::EndLine::Resume(text) => {
                    row.append(&said(&text));
                    let cancel = gtk::Button::builder().label(say("common.cancel", &[])).build();
                    let (weak, item) = (Rc::downgrade(self), item.clone());
                    cancel.connect_clicked(move |button| {
                        let Some(shell) = weak.upgrade() else { return };
                        let Some(client) = shell.network.client(&item.host) else { return };
                        button.set_sensitive(false);
                        let message = client_core::wire::types::ResumeCancel {
                            op: client_core::wire::types::ResumeCancelOp::Value,
                            req: None,
                            trace: None,
                            session: item.id.clone(),
                        };
                        let (window, button) = (shell.window.clone(), button.downgrade());
                        glib::spawn_future_local(async move {
                            let answer = tokio::spawn(async move {
                                client
                                    .call_or_error::<client_core::wire::types::ResumeCancel, client_core::wire::types::ResumeCancelled>(&message)
                                    .await
                                    .map_err(|e| e.to_string())
                                    .and_then(|r| r.map(drop).map_err(|e| e.error.clone()))
                            })
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()));
                            // (gone as its listing says so; refused: said, and Cancel back)
                            if let Err(why) = answer {
                                if let Some(b) = button.upgrade() {
                                    b.set_sensitive(true);
                                }
                                crate::dialogs::toast(&window, &say("limit_resume.not_cancelled", &[("why", why.as_str().into())]));
                            }
                        });
                    });
                    row.append(&cancel);
                }
            }
            holder.append(&row);
        }
    }

    /// The open chat seen, if it is (windowsignal.tell_seen): this window in front, on the chat, scrolled to its end:
    /// its host told its last turn's end is seen, once for each end (the host then clears every head's dot).
    pub fn tell_seen(self: &Rc<Self>) {
        let Some(item) = self.view.borrow().selected_chat.clone() else { return };
        if !self.window.is_active() || self.main_stack.visible_child_name().as_deref() != Some("chat") || !self.chat().follow.at_end() {
            return;
        }
        let Some((end, upto)) = self.network.read(|app| client_core::desktop::seen_to_tell(app, &item)) else { return };
        let told = (item.clone(), end);
        if self.seen_told.borrow().as_ref() == Some(&told) {
            return;
        }
        let Some(client) = self.network.client(&item.host) else { return };
        *self.seen_told.borrow_mut() = Some(told.clone());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let message = client_core::wire::types::Seen {
                op: client_core::wire::types::SeenOp::Value,
                req: None,
                trace: None,
                session: item.id.clone(),
                upto: upto.into(),
            };
            let end = told.1.clone();
            // (taken only if its answer says that end's seen: one it didn't take, upto short of it, told again)
            let said = tokio::spawn(async move {
                client
                    .call_or_error::<client_core::wire::types::Seen, client_core::wire::types::SeenSet>(&message)
                    .await
                    .is_ok_and(|answer| answer.is_ok_and(|set| set.seen.flatten().is_some_and(|seen| seen.uuid == end)))
            })
            .await
            .unwrap_or(false);
            // (not taken: told again as it's next looked at)
            if !said
                && let Some(shell) = weak.upgrade()
                && shell.seen_told.borrow().as_ref() == Some(&told)
            {
                *shell.seen_told.borrow_mut() = None;
            }
        });
    }

    fn tell_desktop(self: &Rc<Self>) {
        use client_core::{notify, prefs::GeneralSettings};
        let tells = self.network.read(|app| self.turn_watch.borrow_mut().changes(app));
        let open = self.view.borrow().selected_chat.clone();
        let looking = |item: &HostItem| {
            self.window.is_active()
                && open.as_ref() == Some(item)
                && self.main_stack.visible_child_name().as_deref() == Some("chat")
        };
        let app = self.window.application();
        if let Some(item) = open.as_ref().filter(|i| looking(i))
            && let Some(app) = &app
        {
            app.withdraw_notification(&notify::Watch::key(item));
        }
        if !self.settings.current().notify() {
            return;
        }
        for tell in tells.into_iter().filter(|t| !looking(&t.item)) {
            let body = notify::body_line(&tell.body);
            let title = if tell.title.is_empty() { say("common.untitled", &[]) } else { tell.title.clone() };
            // (macOS: Notification Center through osascript, as Python's fallback; elsewhere GLib's, a click opening
            // the chat)
            if cfg!(target_os = "macos") {
                // (waited for off the main loop: a child never waited for stays a zombie till Baude's gone)
                if let Ok(mut child) = std::process::Command::new("osascript")
                    .args(["-e", &notify::macos_script(&title, &body)])
                    .stdin(std::process::Stdio::null())
                    .stdout(std::process::Stdio::null())
                    .stderr(std::process::Stdio::null())
                    .spawn()
                {
                    std::thread::spawn(move || child.wait());
                }
                continue;
            }
            let Some(app) = &app else { continue };
            let n = gio::Notification::new(&title);
            n.set_body(Some(&body));
            n.set_default_action_and_target_value("app.open-chat", Some(&format!("{}\n{}", tell.item.host, tell.item.id).to_variant()));
            app.send_notification(Some(&notify::Watch::key(&tell.item)), &n);
        }
    }

    fn actions(self: &Rc<Self>) {
        // (a notification clicked: its chat opened, its window brought up; one action for the app, whichever window
        // posted it)
        if let Some(app) = self.window.application()
            && app.lookup_action("open-chat").is_none()
        {
            let open = gio::SimpleAction::new("open-chat", Some(glib::VariantTy::STRING));
            open.connect_activate(|_, target| {
                let Some((host, id)) = target.and_then(|t| t.str()).and_then(|t| t.split_once('\n')).map(|(h, i)| (h.to_owned(), i.to_owned())) else { return };
                let Some(shell) = active_shell() else { return };
                shell.window.present();
                shell.show_main("chat");
                shell.open(HostItem { host, id });
            });
            app.add_action(&open);
        }
        // (the window come to the front: its open chat's notification taken back at once, not at the next change)
        let weak = Rc::downgrade(self);
        self.window.connect_is_active_notify(move |w| {
            if w.is_active()
                && let Some(shell) = weak.upgrade()
            {
                shell.tell_desktop();
                shell.tell_seen();
            }
        });
        // (Bookmark… on a selection in a Bot's chat: crate::bookmarks)
        let bookmark = gio::SimpleAction::new("bookmark", None);
        let weak = Rc::downgrade(self);
        bookmark.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                crate::bookmarks::bookmark_selection(&shell);
            }
        });
        self.window.add_action(&bookmark);
        let theme = gio::SimpleAction::new("theme", None);
        let weak = Rc::downgrade(self);
        theme.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                shell.choose_theme();
            }
        });
        let default_theme = gio::SimpleAction::new("default-theme", None);
        let weak = Rc::downgrade(self);
        default_theme.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade()
                && let Err(error) = shell.style.load(None)
            {
                shell.failed(error.to_string());
            }
        });
        let scheme = gio::SimpleAction::new("scheme", Some(glib::VariantTy::STRING));
        scheme.connect_activate(|_, value| {
            Style::scheme(match value.and_then(|v| v.str()) {
                Some("light") => adw::ColorScheme::ForceLight,
                Some("dark") => adw::ColorScheme::ForceDark,
                _ => adw::ColorScheme::Default,
            });
        });
        // (⌘F / Ctrl+F: find in the chat, P271-1)
        let find = gio::SimpleAction::new("find", None);
        let weak = Rc::downgrade(self);
        find.connect_activate(move |_, _| {
            if let Some(shell) = weak.upgrade() {
                // (the keys in a page (Memory, docs): that page's own find, not the chat's)
                if let Some(focus) = gtk::prelude::GtkWindowExt::focus(&shell.window)
                    && (focus.has_css_class("page-box") || focus.ancestor(gtk::TextView::static_type()).is_some_and(|v| v.has_css_class("page-box")))
                    && focus.activate_action("page.find", None).is_ok()
                {
                    return;
                }
                shell.chat().find.open(&shell);
            }
        });
        for action in [theme, default_theme, scheme, find] {
            self.window.add_action(&action);
        }
        if let Some(app) = self.window.application() {
            app.set_accels_for_action("win.find", &["<primary>f"]);
        }
    }

    /// Every change to the hosts heard, and the window drawn again where what it shows changed.
    fn watch(self: &Rc<Self>) {
        // (the working dots: moved each step while the agent's at it, and set as the turn goes)
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(client_core::dots::STEP, move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            shell.refresh_dots();
            glib::ControlFlow::Continue
        });
        let mut changes = self.network.changes();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while changes.changed().await.is_ok() {
                let Some(shell) = weak.upgrade() else { break };
                shell.refresh();
                // (a burst of updates drawn once a frame, at most)
                glib::timeout_future(Duration::from_millis(16)).await;
            }
        });
        let mut settings = self.settings.subscribe();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            while settings.changed().await.is_ok() {
                let Some(shell) = weak.upgrade() else { break };
                shell.refresh_width();
                let now = shell.settings.current();
                let grouping = SidebarGrouping::from_setting(&now);
                let chat_groups = now.chat_groups.clone().unwrap_or_default();
                let hidden: std::collections::BTreeSet<String> = now.hidden_remote.clone().unwrap_or_default().into_keys().collect();
                let changed = {
                    let view = shell.view.borrow();
                    view.sidebar_grouping != grouping || view.chat_groups != chat_groups || view.hidden_chats != hidden
                };
                if changed {
                    {
                        let mut view = shell.view.borrow_mut();
                        view.sidebar_grouping = grouping;
                        view.chat_groups = chat_groups;
                        view.hidden_chats = hidden;
                    }
                    shell.sidebar.refresh(&shell);
                }
            }
        });
        #[cfg(feature = "hotpatch")]
        self.watch_patches();
    }

    /// Under dx serve --hot-patch: patches taken as they come (dioxus-devtools), and the window drawn again from
    /// scratch after each, timed from the patch's arrival to its redraw (eprintln: "baude: patched, drawn in …").
    #[cfg(feature = "hotpatch")]
    fn watch_patches(self: &Rc<Self>) {
        use std::sync::{Arc, Mutex};
        let arrived: Arc<Mutex<Option<std::time::Instant>>> = Arc::default();
        dioxus_devtools::connect_subsecond();
        subsecond::register_handler(Arc::new({
            let arrived = Arc::clone(&arrived);
            move || *arrived.lock().unwrap() = Some(std::time::Instant::now())
        }));
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if let Some(at) = arrived.lock().unwrap().take() {
                shell.drawn.borrow_mut().clear();
                shell.refresh_transcript(true);
                shell.refresh();
                eprintln!("baude: patched, drawn in {:?}", at.elapsed());
            }
            glib::ControlFlow::Continue
        });
    }

    /// Whether what a part of the window is drawn from changed since it was last drawn.
    pub fn changed(&self, part: &'static str, what: impl Hash) -> bool {
        let mut hasher = DefaultHasher::new();
        what.hash(&mut hasher);
        let hash = hasher.finish();
        self.drawn.borrow_mut().insert(part, hash) != Some(hash)
    }

    fn redraw(&self, part: &'static str) {
        self.drawn.borrow_mut().remove(part);
    }

    pub fn refresh(self: &Rc<Self>) {
        // (under dx serve --hot-patch: through subsecond, so a patched drawing function is the one called)
        #[cfg(feature = "hotpatch")]
        return subsecond::call(|| self.refresh_parts());
        #[cfg(not(feature = "hotpatch"))]
        self.refresh_parts();
    }

    fn refresh_parts(self: &Rc<Self>) {
        self.open_initial();
        self.tell_desktop();
        crate::chat::asks_in_chat::refresh(self);
        self.refresh_end_lines();
        self.chat().login_card.refresh(self);
        // (after the chat's laid out: before, its scroller still says the last chat's place, or none)
        let weak = Rc::downgrade(self);
        glib::idle_add_local_once(move || {
            if let Some(shell) = weak.upgrade() {
                shell.tell_seen();
            }
        });
        crate::host_draft::keep(self);
        self.unhide_returned();
        // (the folder paths in replies are linked against: the open chat's, on this machine; a new chat's, its own)
        let base = match self.current_chat() {
            Some(chat) if self.view.borrow().selected_chat.as_ref().is_some_and(|i| self.is_here(&i.host)) => {
                chat.cwd.clone().flatten().map(PathBuf::from)
            }
            Some(_) => None,
            None => Some(self.cwd.borrow().clone()),
        };
        self.chat().transcript.set_link_base(base);
        let selected = self.view.borrow().selected_chat.clone();
        let remote = match (self.current_chat(), selected) {
            (Some(chat), Some(item)) if !self.is_here(&item.host) => Some((item.host.clone(), item.id.clone(), chat.cwd.clone().flatten().map(PathBuf::from))),
            _ => None,
        };
        self.chat().transcript.set_remote(remote);
        // (the mesh calls' cards, as the chats they started or messaged change)
        chat::refresh_mesh_cards();
        self.refresh_width();
        self.refresh_health();
        self.refresh_header();
        self.sidebar.refresh(self);
        self.inbox.refresh(self);
        self.meta.refresh(self);
        crate::side_panel::signal::window(self);
        self.refresh_transcript(false);
        // (after the transcript: a chat switched to draws its own asks, not the last's rows the new ones)
        self.refresh_asks();
        self.refresh_queue();
        self.refresh_status();
        self.panel.refresh(self);
        self.chat().greeting.follow(self.chat_len() == 0 && !self.chat().voice_ui.bubble.get_visible());
        // (the window's other chat wells, as this one is)
        if !self.drawing_inactive.get() {
            self.draw_inactive_wells();
        }
    }

    /// The open chat's history as last read (Signal's reader reads it; its tool cards' calls).
    pub fn chat_blocks(&self) -> Vec<client_core::history::ChatBlock> {
        self.history
            .try_borrow()
            .map(|h| h.1.blocks.clone())
            .unwrap_or_default()
    }

    /// How long the open chat's history is (what Signal follows changed or not).
    pub fn chat_len(&self) -> usize {
        self.history
            .try_borrow()
            .map(|h| h.1.blocks.len())
            .unwrap_or(0)
    }

    /// The visible replies whose links changed drawn again, where they are (Signal's links changed: WindowSignal's relink).
    pub fn relink(&self) {
        self.chat().transcript.relink();
    }

    /// A theme's skin drawn (or taken away): the parts it dresses dressed again, its scene behind the window or not.
    fn dress(self: &Rc<Self>) {
        self.sidebar.dress();
        self.chat().greeting.follow(self.chat_len() == 0 && !self.chat().voice_ui.bubble.get_visible());
        crate::main_scene::apply(self, self.style.path());
    }

    /// The chat asked for at launch, opened once its host lists it.
    fn open_initial(self: &Rc<Self>) {
        let Some(id) = self.initial_session.borrow().clone() else {
            return;
        };
        let host = self.network.read(|app| {
            app.hosts
                .remotes
                .iter()
                .find(|(_, remote)| remote.chats.iter().any(|chat| chat.id == id))
                .map(|(key, _)| key.clone())
        });
        if let Some(host) = host {
            self.initial_session.borrow_mut().take();
            self.open(HostItem { host, id });
        }
    }

    /// The chat scrolled to the tool call id (the Git page's "Made by this chat: show the command"); false if it isn't
    /// among what's loaded.
    pub fn jump_to_tool(&self, id: &str) -> bool {
        // (among what's drawn: a call folded into a run is its run's)
        let at = self
            .chat()
            .transcript
            .blocks()
            .iter()
            .rposition(|p| match p.as_ref() {
                ChatBlock::Tool(t) => t.id == id,
                ChatBlock::Tools(run) => run.calls().any(|t| t.id == id),
                // (a scene's tool:compaction: the newest compaction's mark)
                ChatBlock::Compaction(_) => id == "compaction",
                _ => false,
            });
        let Some(at) = at else {
            return false;
        };
        self.chat().stick.set(false);
        self.chat().transcript.open_run(at);
        self.chat().transcript.jump_to(at)
    }

    /// Whether the open chat's agent moves a command or subagent it's running to the background when asked: only Claude
    /// Code does (background_tasks); Codex, pi and Apple's model have no way to (windowdrafts.offers_background).
    pub fn offers_background(&self) -> bool {
        self.current_chat()
            .is_some_and(|c| c.model.flatten().is_none_or(|m| client_core::account_picker::program_of(&m) == Some("claude")))
    }

    /// Where the open chat's permissions can be handed (Circumvent, BaudeInternal#632): its host's models, where its
    /// host takes circumvent and lists any (any model: owner, 2026-12-16, #1609); None: not offered. The "circumvent"
    /// scene offers two.
    pub fn circumvent_to(&self) -> Option<Rc<crate::chat::Circumvent>> {
        let own = self.current_chat().and_then(|c| c.model.flatten());
        if self.scene.iter().any(|s| s == "circumvent") {
            let models = [("codex/gpt-5.5", "GPT-5.5"), ("claude-sonnet-5-5", "Sonnet 5.5")];
            return Some(Rc::new(crate::chat::Circumvent { models: models.iter().map(|(v, l)| (v.to_string(), l.to_string())).collect(), own }));
        }
        let item = self.view.borrow().selected_chat.clone()?;
        let models = self.network.read(|app| {
            let info = app.hosts.remotes.get(&item.host)?.info.as_ref()?;
            info.ops.as_ref()?.iter().any(|o| o == "circumvent").then(|| {
                client_core::models::models_from_info(info)
                    .into_iter()
                    .filter(|m| !m.value.is_empty())
                    .map(|m| (m.value.clone(), m.display_name.clone().unwrap_or(m.value)))
                    .collect::<Vec<_>>()
            })
        })?;
        (!models.is_empty()).then(|| Rc::new(crate::chat::Circumvent { models, own }))
    }

    pub fn current_chat(&self) -> Option<Session> {
        let item = self.view.borrow().selected_chat.clone()?;
        self.network.read(|app| app.session(&item).cloned())
    }

    /// The model menu opened or closed (the scroll fuzzer's step).
    pub fn fuzz_model_menu(&self, open: bool) {
        if open {
            self.controls.model.popup();
        } else {
            self.controls.model.popdown();
        }
    }

    pub fn here(&self) -> Option<String> {
        self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|remote| remote.mine())
                .map(|remote| remote.key.clone())
        })
    }

    /// The window's folder on this machine's host, as the sidebar puts it first (desktop::sidebar_groups' here).
    pub fn here_folder(&self) -> Option<HostItem> {
        Some(HostItem {
            host: self.here()?,
            id: self.cwd.borrow().to_string_lossy().into_owned(),
        })
    }

    /// The chat's column as Full-width text says (windowview.apply_full_width): a clamp at gap.chat-max, or none.
    fn refresh_width(&self) {
        self.refresh_zoom();
        let full = self.settings.current().full_width();
        if !self.changed("width", full) {
            return;
        }
        self.chat().transcript.set_full_width(full);
        // (the lines at its end (cut short by a restart, resumes at…) at its rows' left edge, as wide as they are)
        let (most, tighten) = chat::clamp_sizes(full);
        self.chat().ends_clamp.set_maximum_size(most);
        self.chat().ends_clamp.set_tightening_threshold(tighten);
        self.inbox.set_full_width(full);
        self.meta.set_full_width(full);
    }

    /// Chats taken off the list while their host was away brought back (sidebarmenu.unhide_remote): their host there
    /// again, or the chat updated since, or at a turn.
    fn unhide_returned(&self) {
        let hidden = self.settings.current().hidden_remote.clone().unwrap_or_default();
        if hidden.is_empty() {
            return;
        }
        let back: Vec<String> = self.network.read(|app| {
            hidden
                .iter()
                .filter(|(id, h)| {
                    app.hosts.remotes.values().any(|r| {
                        r.chats.iter().find(|c| &c.id == *id).is_some_and(|c| {
                            let updated = c.updated.clone().flatten().and_then(|n| n.as_f64());
                            r.alive()
                                || updated.zip(h.updated).is_some_and(|(now, then)| now > then)
                                || matches!(c.state, Some(SessionState::Working | SessionState::Waiting))
                        })
                    })
                })
                .map(|(id, _)| id.clone())
                .collect()
        });
        if !back.is_empty() {
            let _ = self.settings.update(|s| {
                if let Some(h) = s.hidden_remote.as_mut() {
                    for id in &back {
                        h.remove(id);
                    }
                }
            });
        }
    }

    /// The open chat's permission asks, put in its running calls' cards (TranscriptView::set_asks) as they change.
    fn refresh_asks(self: &Rc<Self>) {
        let item = self.view.borrow().selected_chat.clone();
        let mut asks = self.current_chat().and_then(|c| c.asks.clone()).unwrap_or_default();
        // (the unplaced-ask scene: a computer-use approval no call shown fits, as Codex's are)
        if self.scene.iter().any(|s| s == "unplaced-ask") {
            asks.push(client_core::wire::types::Ask {
                request_id: "scene".into(),
                tool: Some(Some("mcp__cua_repl__js".into())),
                input: Some(Some([("title".to_owned(), serde_json::json!("Locating the browser window"))].into_iter().collect())),
            });
        }
        let ids: Vec<String> = asks.iter().map(|a| a.request_id.clone()).collect();
        let circumvent = self.circumvent_to();
        // (and as the chat's calls change: an ask with no call shown yet placed once its call is)
        let parts = Arc::clone(&self.parts.borrow());
        let offered = circumvent.as_ref().map(|c| (c.models.clone(), c.own.clone()));
        if !self.changed("asks", (&item, &ids, parts.len(), offered)) {
            return;
        }
        let (weak, asked_in) = (Rc::downgrade(self), item.clone());
        let answer: crate::chat::AnswerAsk = Rc::new(move |request: String, tool: String, how: crate::chat::AskAnswer| {
                use client_core::inbox::PermissionAnswer;
                let Some(shell) = weak.upgrade() else { return };
                // (the chat the ask came from, whichever's open now)
                let Some(item) = asked_in.clone() else { return };
                let Some(client) = shell.network.client(&item.host) else { return };
                // (Circumvent: handed to a Codex chat its host starts under this one; the host answers it no)
                if let crate::chat::AskAnswer::Circumvent(model) = &how {
                    let message = client_core::wire::types::Circumvent {
                        session: item.id.clone(),
                        request: Some(Some(request)),
                        model: Some(Some(model.clone())),
                        ..Default::default()
                    };
                    let task = tokio::spawn(async move {
                        Ok(client
                            .call::<_, client_core::wire::types::Circumvented>(&message)
                            .await
                            .map(|_| ())
                            .map_err(|e| e.to_string()))
                    });
                    shell.finish(task, |shell, done: Result<(), String>| {
                        if let Err(why) = done {
                            shell.noted(say("circumvent.refused", &[("why", why.into())]));
                        }
                        shell.refresh();
                    });
                    return;
                }
                let (answer, always) = match how {
                    crate::chat::AskAnswer::Allow => (PermissionAnswer::Allow, false),
                    crate::chat::AskAnswer::Always => (PermissionAnswer::Allow, true),
                    crate::chat::AskAnswer::Deny => (PermissionAnswer::Deny, false),
                    crate::chat::AskAnswer::Skip => (PermissionAnswer::Skip, false),
                    crate::chat::AskAnswer::Answered(input) => (PermissionAnswer::Answered(input), false),
                    crate::chat::AskAnswer::Circumvent(_) => return,
                };
                // (Always: its host allows it whenever the agent asks again, a head attached or not; refused, said, and
                // this call allowed all the same)
                if always {
                    let (client, id, asked) = (client.clone(), item.id.clone(), tool.clone());
                    let task = tokio::spawn(async move { Ok(client.always_allow(&id, &asked).await.map_err(|e| e.to_string())) });
                    shell.finish(task, move |shell, kept: Result<(), String>| {
                        if let Err(why) = kept {
                            shell.noted(say("asks.not_always_allowed", &[("tool", client_core::history::tool_label(&tool).into()), ("why", why.into())]));
                        }
                    });
                }
                let task = tokio::spawn(async move { client.answer_permission_as(&item.id, &request, answer).await });
                shell.finish(task, |shell, ()| shell.refresh());
            });
        // (an ask no call shown waits on: a card of its own at the chat's end, never nothing to press)
        let holder = self.chat().unplaced.clone();
        while let Some(child) = holder.first_child() {
            holder.remove(&child);
        }
        for ask in client_core::tool_view::unplaced_asks(&parts, &asks) {
            holder.append(&crate::chat::unplaced_ask_card(ask, answer.clone(), circumvent.clone()));
        }
        self.chat().transcript.set_asks(asks, answer, circumvent);
        self.chat().transcript.redraw_running();
    }

    /// The chat's text drawn at the zoom the settings keep (.zoomable's font size: widgets' text zoom).
    fn refresh_zoom(&self) {
        use client_core::prefs::GeneralSettings;
        let zoom = SCENE_ZOOM.get().unwrap_or_else(|| self.settings.current().zoom());
        self.apply_zoom(zoom);
    }

    /// .zoomable's text drawn at zoom (1.0 its usual size).
    fn apply_zoom(&self, zoom: f64) {
        if !self.changed("zoom", (zoom * 100.0).round() as i64) {
            return;
        }
        thread_local!(static ZOOM_CSS: gtk::CssProvider = {
            let css = gtk::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_USER + 30);
            }
            css
        });
        ZOOM_CSS.with(|css| css.load_from_string(&format!(".zoomable {{ font-size: {zoom:.2}em; }}")));
    }

    /// Ctrl/⌘ + − 0: the chat's text zoomed a step, or back to the Global Scale (windowview.set_zoom), kept, and said
    /// in a toast for a moment.
    pub fn zoom_by(self: &Rc<Self>, step: Option<f64>) {
        use client_core::prefs::GeneralSettings;
        let now = self.settings.current();
        // (0: the kept zoom let go of, so the chat follows the Global Scale again as it changes: prefs::zoom_step,
        // both heads')
        let Some((zoom, kept)) = client_core::prefs::zoom_step(now.zoom(), now.zoom_default(), step) else {
            return;
        };
        if self.settings.update(|s| s.zoom = kept).is_err() {
            return;
        }
        self.apply_zoom(zoom);
        let toast = adw::Toast::builder()
            .title(say("chat_zoom.toast", &[("percent", ((zoom * 100.0).round() as i64).into())]))
            .timeout(1)
            .build();
        self.toasts.add_toast(toast);
    }

    pub fn is_here(&self, host: &str) -> bool {
        self.here().as_deref() == Some(host)
    }

    /// A host's name as the window shows it.
    pub fn host_name(&self, host: &str) -> String {
        self.network.read(|app| {
            app.hosts.remotes.get(host).map_or_else(
                || host.to_owned(),
                |r| r.label().unwrap_or(&r.key).to_owned(),
            )
        })
    }

    /// A new chat in folder on host (a folder heading's +).
    pub fn new_chat_on(self: &Rc<Self>, host: &str, folder: PathBuf) {
        self.sidebar.pick_new_host(host);
        self.new_chat(folder);
    }

    /// A new chat as parent's child (a row's right-click → New session, windowremote.new_agent_session): on its host,
    /// in its folder, started as its (a Bot's: as that Bot's child), so every head lists it under it.
    pub fn new_child_chat(self: &Rc<Self>, parent: &HostItem, folder: PathBuf) {
        let child = self.network.read(|app| client_core::chat::ChildOf::of(app, parent));
        self.new_chat_on(&parent.host, folder);
        // (its parent's model and effort, as Python's draft took them; its subscription goes with the start)
        if let Some(c) = &child {
            let mut options = self.options.borrow_mut();
            options.model = c.model.clone().or(options.model.take());
            options.effort = c.effort.clone().or(options.effort.take());
        }
        *self.new_child.borrow_mut() = child;
        self.refresh_header();
        self.sidebar.fill(self);
    }

    /// A right-click → New session being written (not sent: nothing started yet): its parent, and what's typed so far,
    /// for the sidebar's grey row where it'll be (desktop::place_pending).
    pub fn pending_child(&self) -> Option<(HostItem, String)> {
        if self.view.borrow().selected_chat.is_some() {
            return None;
        }
        let child = self.new_child.borrow().clone()?;
        let buffer = self.chat().input.buffer();
        let typed = buffer.text(&buffer.start_iter(), &buffer.end_iter(), false).to_string();
        Some((HostItem { host: child.host, id: child.spawned_by }, typed))
    }

    pub(crate) fn selection_host(&self) -> Option<String> {
        self.view
            .borrow()
            .selected_chat
            .as_ref()
            .map(|item| item.host.clone())
            .or_else(|| self.sidebar.new_host())
            .or_else(|| self.here())
    }

    /// The health button's detail opened (the health scene).
    pub fn open_health(&self) {
        self.health.popup();
    }

    fn refresh_health(&self) {
        let note = self.note.borrow().clone();
        let notes = self.network.read(|app| {
            let mut notes = Vec::new();
            for remote in app.hosts.remotes.values() {
                let name = remote.label().unwrap_or(&remote.key).to_owned();
                if let LinkState::Disconnected(reason) = &remote.link
                    && (remote.mine() || remote.by_hand)
                {
                    notes.push(say(
                        "hosts.down_because",
                        &[
                            ("host", name.as_str().into()),
                            ("why", reason.to_string().into()),
                        ],
                    ));
                }
                if let Some(health) = remote.info.as_ref().and_then(|info| info.health.as_ref()) {
                    for item in &health.items {
                        let text = desktop::health_item_label(item);
                        notes.push(format!("{name}: {text}"));
                    }
                }
            }
            notes
        });
        let mut notes = notes;
        if !note.is_empty() {
            notes.push(note);
        }
        if !self.changed("health", &notes) {
            return;
        }
        self.health.set_icon_name(if notes.is_empty() {
            "document-open-recent-symbolic"
        } else {
            "dialog-warning-symbolic"
        });
        self.health_detail.set_text(&if notes.is_empty() {
            say("health.nothing_yet", &[])
        } else {
            notes.join("\n\n")
        });
    }

    fn refresh_header(self: &Rc<Self>) {
        let item = self.view.borrow().selected_chat.clone();
        let host = self.selection_host();
        let options = self.options.borrow().clone();
        let asked = item
            .as_ref()
            .and_then(|item| self.asked.borrow().get(item).cloned());
        let (title, said, listed, listing) = self.network.read(|app| {
            let title = item
                .as_ref()
                .and_then(|item| app.session(item))
                .map(desktop::chat_title);
            let said = asked
                .zip(item.as_ref())
                .map(|(asked, item)| asked.read(app, item))
                .unwrap_or_default();
            // (no chat's agent asked yet: Claude's models as the host last heard them, its info's init)
            let listed = host
                .as_ref()
                .and_then(|host| {
                    app.hosts
                        .remotes
                        .get(host)?
                        .info
                        .as_ref()?
                        .init
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map(client_core::models::models_from_init)
                })
                .unwrap_or_default();
            let listing = item.as_ref().and_then(|item| app.session(item)).cloned();
            (title, said, listed, listing)
        });
        let listed = if said.models.is_empty() {
            listed
        } else {
            said.models.clone()
        };
        let choices = ModelChoices::new(&listed);
        let shown = choices.shown(options.model.as_deref());
        let model = options.model.as_deref()
            .or_else(|| listing.as_ref()?.model.as_ref()?.as_deref())
            .or_else(|| shown.as_ref().map(|m| m.value.as_str()));
        self.chat().voice.codex.set(model.is_some_and(|m| client_core::models::program(m) == "codex"));
        let mut models = choices.models.clone();
        if let Some(shown) = shown
            .as_ref()
            .filter(|s| !models.iter().any(|m| m.value == s.value))
        {
            models.push(shown.clone());
        }
        let efforts = shown
            .as_ref()
            .map(|s| s.efforts.clone())
            .unwrap_or_default();
        let effort = options
            .effort
            .clone()
            .or_else(|| said.effort.clone())
            .filter(|e| efforts.contains(e))
            .or_else(|| {
                shown
                    .as_ref()
                    .and_then(|s| s.default_effort.clone())
                    .filter(|e| efforts.contains(e))
            })
            // (none said: Medium, as the Python app's picker shows it then; a dropdown can't show none picked)
            .or_else(|| efforts.iter().find(|e| *e == "medium").cloned());
        let modes = permission_modes(shown.as_ref().map(|s| s.value.as_str()));
        let mode = options
            .mode
            .clone()
            .or_else(|| said.mode.clone())
            // (none said yet: the shown model's own (Auto on Claude, Manual on Codex: BaudeInternal#697))
            .unwrap_or_else(|| client_core::chat::default_mode(shown.as_ref().map(|s| s.value.as_str())).into());
        // (the chat's subscriptions, where its host has more than one for its model: a chat's, not a new one's draft)
        let account = listing.as_ref().zip(item.as_ref()).and_then(|(chat, item)| {
            // (its model as picked, else as its host lists it)
            let value = shown.as_ref().map(|s| s.value.clone()).or_else(|| chat.model.clone().flatten()).unwrap_or_default();
            let program = client_core::account_picker::program_of(&value)?;
            let accounts = self.accounts_of(&item.host)?;
            // (moved here, not listed so yet: shown on the one it's moved to)
            let mut chat = chat.clone();
            let listed = chat.account.clone().flatten().map(|a| a.id).unwrap_or_default();
            let moved = self.account_moved.borrow().get(item).cloned();
            match moved {
                Some(to) if to == listed => {
                    self.account_moved.borrow_mut().remove(item);
                }
                Some(to) => {
                    chat.account = Some(accounts.accounts.iter().flatten().find(|a| a.id == to).cloned());
                    chat.account_gone = Some(false);
                }
                None => {}
            }
            client_core::account_picker::picker(program, Some(&chat), None, &accounts)
        });
        // (a New session draft under another chat, a Bot's above all: the subscription it'll start on, its parent's at
        // first, picked here (windowdrafts.sync_accounts' agent_draft); nothing's moved till it's sent)
        let account = account.or_else(|| {
            if item.is_some() {
                return None;
            }
            let child = self.new_child.borrow().clone()?;
            let value = shown.as_ref().map(|s| s.value.clone()).or_else(|| child.model.clone()).unwrap_or_default();
            let program = client_core::account_picker::program_of(&value)?;
            let accounts = self.accounts_of(&child.host)?;
            client_core::account_picker::picker(program, None, Some(child.account.as_deref().unwrap_or("")), &accounts)
        });
        if !self.changed(
            "header",
            (&title, &models, &shown, &effort, &mode, options.fast, &account, self.account_rev.get()),
        ) {
            return;
        }
        let title = title.unwrap_or_else(|| say("sidebar.new_session", &[]));
        self.title.set_text(&title);
        self.window.set_title(Some(&title));
        let controls = &self.controls;
        controls.syncing.set(true);
        match &account {
            Some(picker) => {
                let labels: Vec<&str> = picker.choices.iter().map(|c| c.label.as_str()).collect();
                controls.account.set_model(Some(&gtk::StringList::new(&labels)));
                *controls.account_choices.borrow_mut() = picker.choices.clone();
                controls.account.set_selected(picker.picked as u32);
                controls.account.set_visible(true);
            }
            None => {
                controls.account_choices.borrow_mut().clear();
                controls.account.set_visible(false);
            }
        }
        controls
            .model_label
            .set_text(shown.as_ref().map_or("", |s| s.label.as_str()));
        let icon = shown.as_ref().and_then(ModelChoice::icon);
        controls.model_icon.set_icon_name(icon.as_deref());
        controls.model_icon.set_visible(icon.is_some());
        self.model_menu(&models, shown.as_ref().map_or("", |s| s.value.as_str()));
        let strings = gtk::StringList::new(&[]);
        if efforts.is_empty() {
            strings.append(&say("meta_settings.effort", &[]));
        }
        for level in &efforts {
            strings.append(&effort_label(level));
        }
        controls.effort.set_model(Some(&strings));
        controls.effort.set_sensitive(!efforts.is_empty());
        controls.effort.set_selected(if efforts.is_empty() {
            0
        } else {
            effort
                .and_then(|effort| efforts.iter().position(|l| *l == effort))
                .map_or(gtk::INVALID_LIST_POSITION, |at| at as u32)
        });
        *controls.effort_values.borrow_mut() = efforts;
        let values: Vec<&'static str> = modes.iter().map(|(value, _)| *value).collect();
        if *controls.mode_values.borrow() != values {
            let strings = gtk::StringList::new(&[]);
            for (_, label) in &modes {
                strings.append(label);
            }
            controls.mode.set_model(Some(&strings));
            *controls.mode_values.borrow_mut() = values;
        }
        controls.mode.set_selected(
            modes
                .iter()
                .position(|(key, _)| *key == mode)
                .map_or(gtk::INVALID_LIST_POSITION, |at| at as u32),
        );
        controls
            .fast
            .set_visible(shown.as_ref().is_some_and(|s| s.fast));
        controls.fast.set_active(options.fast);
        controls.syncing.set(false);
    }

    /// The header's model palette (model_palette's, Settings → Meta's too), made as it opens from what the header
    /// last worked out: the chat's own models first, then every other the hosts offer. In a chat already going, one
    /// that runs on another program than its own is greyed (its host won't carry the conversation on with it; not in a
    /// Bot: its host rotates it onto the model picked, its conversation kept as a past thread); in a new session, one
    /// the host it'd start on doesn't offer moves New session's host to one that does.
    fn model_menu(self: &Rc<Self>, models: &[ModelChoice], current: &str) {
        *self.controls.model_choices.borrow_mut() = (models.to_vec(), current.to_owned());
        let weak = Rc::downgrade(self);
        self.controls.model.set_create_popup_func(move |button| {
            let Some(shell) = weak.upgrade() else { return };
            button.set_popover(Some(&shell.model_palette()));
        });
    }

    fn model_palette(self: &Rc<Self>) -> gtk::Popover {
        let (models, current) = self.controls.model_choices.borrow().clone();
        let going = self.view.borrow().selected_chat.is_some()
            && !client_core::side_panel::is_bot(self.current_chat().as_ref());
        let host = self.selection_host();
        let offered = self.network.read(|app| client_core::models::ModelChoices::offered(app, host.as_deref()));
        let mut all = models;
        for m in offered.models {
            if !all.iter().any(|a| a.value.eq_ignore_ascii_case(&m.value)) {
                all.push(m);
            }
        }
        let own = client_core::models::runs_on(&current);
        let entries: Vec<crate::model_palette::Entry> = all
            .iter()
            .map(|m| crate::model_palette::Entry {
                value: m.value.clone(),
                label: m.label.clone(),
                not_here: (going && client_core::models::runs_on(&m.value) != own)
                    .then(|| say("host_errors.other_model", &[])),
            })
            .collect();
        let weak = Rc::downgrade(self);
        crate::model_palette::palette(
            &entries,
            Some(&current),
            Rc::new(move |value| {
                let Some(shell) = weak.upgrade() else { return };
                if shell.view.borrow().selected_chat.is_none() {
                    // (a new session: started on a host that offers it, this one if it does)
                    let here = shell.selection_host();
                    let hosts = shell.network.read(|app| client_core::models::ModelChoices::hosts_with(app, &value, here.as_deref()));
                    if let Some(there) = hosts.first().filter(|h| Some(h.as_str()) != here.as_deref()) {
                        shell.sidebar.pick_new_host(there);
                        shell.refresh();
                    }
                }
                shell.control(ChatSetting::Model(value));
                shell.refresh_header();
            }),
        )
    }

    /// The chat's host's subscriptions as last listed (asked for again once they're ACCOUNTS_S old; the header
    /// redrawn as they come).
    fn accounts_of(self: &Rc<Self>, host: &str) -> Option<client_core::wire::types::AccountsReply> {
        let (fresh, kept) = match self.host_accounts.borrow().get(host) {
            Some((at, kept)) => (at.elapsed() < Duration::from_secs(ACCOUNTS_S), kept.clone()),
            None => (false, None),
        };
        if !fresh {
            self.host_accounts.borrow_mut().insert(host.to_owned(), (std::time::Instant::now(), kept.clone()));
            let (client, weak, host) = (self.network.client(host), Rc::downgrade(self), host.to_owned());
            glib::spawn_future_local(async move {
                let reply = crate::settings::tokio_call::<_, client_core::wire::types::AccountsReply>(client, client_core::subscriptions::list_msg()).await;
                let Some(shell) = weak.upgrade() else { return };
                if let Ok(reply) = reply {
                    // (Antigravity's CLI still being looked for: asked again in a second, not in ACCOUNTS_S)
                    let pending = reply.antigravity_cli_pending == Some(true);
                    let at = if pending {
                        std::time::Instant::now().checked_sub(Duration::from_secs(ACCOUNTS_S - 1)).unwrap_or_else(std::time::Instant::now)
                    } else {
                        std::time::Instant::now()
                    };
                    shell.host_accounts.borrow_mut().insert(host, (at, Some(reply)));
                    shell.refresh_header();
                    // (its subscriptions' state as read now: the queued messages' zzz with it)
                    shell.refresh_queue();
                    if pending {
                        let weak = Rc::downgrade(&shell);
                        glib::timeout_add_local_once(Duration::from_millis(1100), move || {
                            if let Some(shell) = weak.upgrade() {
                                shell.refresh_header();
                            }
                        });
                    }
                }
            });
        }
        kept
    }

    /// The chat goes on under the subscription picked (accounts' use), said in a note as it does.
    fn use_account(self: &Rc<Self>, choice: client_core::account_picker::Choice) {
        // (a New session draft's: the one it'll start on, nothing asked of its host yet)
        if self.view.borrow().selected_chat.is_none() {
            if let Some(child) = self.new_child.borrow_mut().as_mut() {
                child.account = Some(choice.id.clone());
            }
            self.account_rev.set(self.account_rev.get().wrapping_add(1));
            self.refresh_header();
            return;
        }
        let Some(item) = self.view.borrow().selected_chat.clone() else { return };
        let (client, weak) = (self.network.client(&item.host), Rc::downgrade(self));
        glib::spawn_future_local(async move {
            let reply = crate::settings::tokio_call::<_, client_core::wire::types::AccountsReply>(
                client,
                client_core::account_picker::use_msg(&item.id, &choice.id),
            )
            .await;
            let Some(shell) = weak.upgrade() else { return };
            let said = match reply {
                Ok(r) if r.error.is_none() => {
                    // (its host's list as it answered: the picker drawn from it, on the one it's moved to)
                    shell.host_accounts.borrow_mut().insert(item.host.clone(), (std::time::Instant::now(), Some(r)));
                    shell.account_moved.borrow_mut().insert(item.clone(), choice.id.clone());
                    client_core::account_picker::moved_note(&choice.label)
                }
                Ok(r) => r.error.unwrap_or_else(|| say("subscriptions.gone", &[])),
                Err(e) => e,
            };
            crate::dialogs::toast(&shell.window, &said);
            // (redrawn either way: refused, back on the one it's on)
            shell.account_rev.set(shell.account_rev.get().wrapping_add(1));
            shell.refresh_header();
        });
    }

    fn connect_controls(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.controls.account.connect_selected_notify(move |dropdown| {
            let Some(shell) = weak.upgrade() else { return };
            if shell.controls.syncing.get() {
                return;
            }
            let Some(choice) = shell.controls.account_choices.borrow().get(dropdown.selected() as usize).cloned() else {
                return;
            };
            // (taken up once the dropdown's done with the click: its list redrawn from inside its own signal is a
            // crash waiting to happen)
            if !choice.gone {
                glib::idle_add_local_once(move || shell.use_account(choice));
            }
        });
        let weak = Rc::downgrade(self);
        self.controls
            .effort
            .connect_selected_notify(move |dropdown| {
                let Some(shell) = weak.upgrade() else { return };
                if shell.controls.syncing.get() {
                    return;
                }
                let Some(level) = shell
                    .controls
                    .effort_values
                    .borrow()
                    .get(dropdown.selected() as usize)
                    .cloned()
                else {
                    return;
                };
                shell.control(ChatSetting::Effort(level));
            });
        let weak = Rc::downgrade(self);
        self.controls.mode.connect_selected_notify(move |dropdown| {
            let Some(shell) = weak.upgrade() else { return };
            if shell.controls.syncing.get() {
                return;
            }
            let Some(mode) = shell
                .controls
                .mode_values
                .borrow()
                .get(dropdown.selected() as usize)
                .copied()
            else {
                return;
            };
            shell.control(ChatSetting::Mode(mode.to_owned()));
        });
        let weak = Rc::downgrade(self);
        self.controls.fast.connect_toggled(move |button| {
            let Some(shell) = weak.upgrade() else { return };
            if shell.controls.syncing.get() {
                return;
            }
            shell.control(ChatSetting::Fast(button.is_active()));
        });
    }

    fn apply_parsed_transcript(
        self: &Rc<Self>,
        item: Option<HostItem>,
        stamp: Option<TranscriptStamp>,
        history: Arc<ChatHistory>,
        blocks: Arc<Vec<Arc<ChatBlock>>>,
        reset: bool,
    ) {
        if let (Some(it), Some(st)) = (&item, stamp) {
            let mut cache = self.transcript_cache.borrow_mut();
            cache.retain(|(k, ..)| k != it);
            cache.push((it.clone(), st, Arc::clone(&history), Arc::clone(&blocks)));
            if cache.len() > TRANSCRIPT_CACHE_CAP {
                cache.remove(0);
            }
        }
        let model = self
            .network
            .read(|app| item.as_ref().and_then(|i| app.session(i)).and_then(|s| s.model.clone().flatten()));
        self.chat()
            .cost
            .set_text(&client_core::chat::cost_text(history.cost, model.as_deref()));
        let drawn_at = std::time::Instant::now();
        let block_count = blocks.len();
        *self.history.borrow_mut() = (item, history);
        *self.parts.borrow_mut() = Arc::clone(&blocks);
        self.chat()
            .transcript
            .sync(&blocks, reset, &self.chat().stick, &self.chat().scroller);
        if std::env::var_os("BAUDE_STALLS").is_some() {
            eprintln!(
                "drawn {block_count} blocks at {} ms, in {} ms",
                since_start(),
                drawn_at.elapsed().as_millis()
            );
        }
        if !self.drawing_inactive.get() {
            crate::side_panel::signal::window(self);
        }
    }

    fn refresh_transcript(self: &Rc<Self>, reset: bool) {
        let item = self.view.borrow().selected_chat.clone();
        // Read only a lightweight stamp under the global network mutex — never parse JSONL while holding it.
        let stamp: Option<TranscriptStamp> = self.network.read(|app| {
            let found = item
                .as_ref()
                .and_then(|item| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id))?;
            Some((
                found.size,
                found.chunks.len(),
                found.chunks.values().map(|c| c.next).max(),
                found.live.len(),
            ))
        });
        if !self.changed("transcript", (&item, stamp)) && !reset {
            return;
        }
        let (Some(item_key), Some(stamp_val)) = (item.clone(), stamp) else {
            self.parse_gen.set(self.parse_gen.get().wrapping_add(1));
            *self.in_flight_parse.borrow_mut() = None;
            let empty_hist = Arc::new(ChatHistory::default());
            let empty_blocks = Arc::new(Vec::new());
            self.apply_parsed_transcript(item, None, empty_hist, empty_blocks, reset);
            return;
        };
        // (a reply waiting in this pane is its old chat's ask's: let go of as another chat's opened, cached or not)
        if reset && self.chat().replying.borrow().as_ref().is_some_and(|a| a.host != item_key.host || a.ask.session != item_key.id) {
            self.reply_to(None);
        }
        // Fast path: LRU hit for recently opened chat (0 ms parse time).
        let cached = self
            .transcript_cache
            .borrow()
            .iter()
            .find(|(k, st, ..)| *k == item_key && *st == stamp_val)
            .map(|(_, _, h, b)| (Arc::clone(h), Arc::clone(b)));
        if let Some((hist, blocks)) = cached {
            self.parse_gen.set(self.parse_gen.get().wrapping_add(1));
            *self.in_flight_parse.borrow_mut() = None;
            self.apply_parsed_transcript(Some(item_key), Some(stamp_val), hist, blocks, reset);
            return;
        }
        // Avoid spawning duplicate background parses for the exact same (item, stamp).
        if !reset
            && *self.in_flight_parse.borrow() == Some((Some(item_key.clone()), Some(stamp_val)))
        {
            return;
        }
        // Shallow O(chunks) Arc<[u8]> snapshot — releases the network mutex in microseconds.
        let Some(snapshot) = self.network.read(|app| {
            app.hosts
                .remotes
                .get(&item_key.host)?
                .transcripts
                .get(&item_key.id)
                .cloned()
        }) else {
            return;
        };
        let generation = self.parse_gen.get().wrapping_add(1);
        self.parse_gen.set(generation);
        *self.in_flight_parse.borrow_mut() = Some((Some(item_key.clone()), Some(stamp_val)));
        // When switching to a new uncached chat, clear the old chat's rows immediately so the UI feels instant.
        if reset && self.history.borrow().0.as_ref() != Some(&item_key) {
            // (a revert waiting in this pane is its old chat's)
            self.drop_revert();
            self.reply_to(None);
            let empty_hist = Arc::new(ChatHistory::default());
            let empty_blocks = Arc::new(Vec::new());
            *self.history.borrow_mut() = (Some(item_key.clone()), empty_hist);
            *self.parts.borrow_mut() = Arc::clone(&empty_blocks);
            self.chat()
                .transcript
                .sync(&empty_blocks, true, &self.chat().stick, &self.chat().scroller);
        }
        let prev_history = {
            let cur = self.history.borrow();
            if cur.0.as_ref() == Some(&item_key) {
                (*cur.1).clone()
            } else {
                ChatHistory::default()
            }
        };
        let prev_blocks = if self.history.borrow().0.as_ref() == Some(&item_key) {
            Arc::clone(&self.parts.borrow())
        } else {
            Arc::new(Vec::new())
        };
        let task = tokio::task::spawn_blocking(move || {
            let mut history = prev_history;
            let settled_before = history.settled();
            let rebuilds_before = history.rebuilds;
            history.update(&snapshot);
            // Reuse existing Arc<ChatBlock> handles for unchanged prefix blocks so ListView skips rebinding them.
            let reuse = if history.rebuilds == rebuilds_before {
                settled_before
                    .min(prev_blocks.len())
                    .min(history.blocks.len())
            } else {
                0
            };
            let mut blocks = Vec::with_capacity(history.blocks.len());
            // (but those it changed in place: a call's output come, its turn over)
            for (at, b) in prev_blocks[..reuse].iter().enumerate() {
                blocks.push(if history.touched.contains(&at) {
                    Arc::new(history.blocks[at].clone())
                } else {
                    Arc::clone(b)
                });
            }
            for b in &history.blocks[reuse..] {
                blocks.push(Arc::new(b.clone()));
            }
            (Arc::new(history), Arc::new(blocks))
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok((history, blocks)) = task.await else {
                return;
            };
            let Some(shell) = weak.upgrade() else { return };
            let apply = |shell: &Rc<Shell>| {
                if shell.parse_gen.get() == generation && shell.view.borrow().selected_chat.as_ref() == Some(&item_key) {
                    *shell.in_flight_parse.borrow_mut() = None;
                    shell.apply_parsed_transcript(Some(item_key.clone()), Some(stamp_val), history.clone(), blocks.clone(), reset);
                }
            };
            // (the active well's chat, and every other well showing it: drawn in each, swapped in for it)
            if shell.view.borrow().selected_chat.as_ref() == Some(&item_key) {
                apply(&shell);
            }
            {
                let wells: Vec<_> = shell
                    .well_panes
                    .borrow()
                    .iter()
                    .filter(|(_, w)| w.chat.as_ref() == Some(&item_key))
                    .map(|(id, _)| *id)
                    .collect();
                for id in wells {
                    shell.with_well(id, |s| apply(s));
                }
            }
        });
    }

    /// The working dots as the open chat's turn is (client_core::dots: windowproc.sync_dots).
    fn refresh_dots(&self) {
        let item = self.view.borrow().selected_chat.clone();
        let dots = self
            .network
            .read(|app| self.dots.borrow_mut().read(app, item.as_ref()));
        if !self.changed("dots", format!("{dots:?}")) {
            return;
        }
        let label = &self.chat().dots;
        label.set_visible(dots != client_core::dots::Dots::None);
        label.set_markup(&dots.markup());
        for class in ["dots-asking", "dots-quiet"] {
            label.remove_css_class(class);
        }
        if let Some(class) = dots.class() {
            label.add_css_class(class);
        }
        label.set_tooltip_text(
            match dots {
                client_core::dots::Dots::Working(_) => Some(say("common.working", &[])),
                client_core::dots::Dots::Asking => Some(say("status_bar.needs_you", &[])),
                client_core::dots::Dots::Quiet(seconds) => {
                    Some(say("status_bar.quiet", &[("seconds", seconds.into())]))
                }
                client_core::dots::Dots::None => None,
            }
            .as_deref(),
        );
    }

    fn refresh_status(self: &Rc<Self>) {
        let item = self.view.borrow().selected_chat.clone();
        let host = self.selection_host();
        let cwd = self.cwd.borrow().to_string_lossy().into_owned();
        let asked = item
            .as_ref()
            .and_then(|item| self.asked.borrow().get(item).cloned());
        let (chat, name, home, mine, usage) = self.network.read(|app| {
            let chat = item.as_ref().and_then(|item| app.session(item)).cloned();
            let usage = asked
                .zip(item.as_ref())
                .and_then(|(asked, item)| asked.read(app, item).usage);
            let remote = host.as_ref().and_then(|host| app.hosts.remotes.get(host));
            (
                chat,
                remote.map(|remote| remote.label().unwrap_or(&remote.key).to_owned()),
                remote.and_then(|remote| remote.info.as_ref()?.home.clone()),
                remote.is_some_and(|remote| remote.mine()),
                usage,
            )
        });
        let busy = chat.as_ref().is_some_and(busy);
        // (its model's: the chat's, else what the new chat's picked)
        let model = chat
            .as_ref()
            .and_then(|c| c.model.clone().flatten())
            .or_else(|| self.options.borrow().model.clone());
        let context = client_core::chat::context_shown(usage.as_ref(), model.as_deref());
        // (another model picked: its window asked again, so Context Exhausted goes with a bigger one)
        let usage_for = (item.clone(), model.clone());
        if self.usage_for.borrow().as_ref().is_some_and(|was| was.0 == usage_for.0 && was.1 != usage_for.1) && !busy {
            let weak = Rc::downgrade(self);
            glib::timeout_add_local_once(Duration::from_millis(800), move || {
                if let Some(shell) = weak.upgrade() {
                    shell.ask_usage();
                }
            });
        }
        *self.usage_for.borrow_mut() = Some(usage_for);
        let exhausted = client_core::chat::context_exhausted(usage.as_ref(), model.as_deref(), busy);
        // (a New session on another host: the folder picked there, else its home; not this machine's)
        let elsewhere = (!mine && item.is_none())
            .then(|| host.as_ref().and_then(|h| self.remote_cwd.borrow().get(h).cloned()).or_else(|| home.clone()))
            .flatten();
        let path = chat
            .as_ref()
            .and_then(|chat| chat.cwd.clone().flatten())
            .or(elsewhere)
            .unwrap_or(cwd);
        // (the status bar's ⚙ button: what runs in the background, update_tasks_indicator)
        let commands = client_core::side_panel::running_line(&self.panel.running_tasks(self));
        let state = (
            busy,
            &path,
            &name,
            &home,
            mine,
            (&context.0, context.1.to_bits(), &context.2),
            exhausted,
            &commands,
            self.pending.get(),
        );
        if !self.changed("status", state) {
            return;
        }
        if self.was_busy.replace(busy) && !busy {
            self.ask_usage(); // (a turn's over: what it's used now, windowproc.refresh_context)
        }
        self.chat().host.set_text(&if mine || name.is_none() {
            say("senders.local", &[])
        } else {
            name.unwrap_or_default()
        });
        self.chat()
            .status
            .set_text(&desktop::pretty_path(&path, home.as_deref()));
        self.refresh_dots();
        self.refresh_voice_button(busy);
        self.chat()
            .send
            .set_sensitive(self.chat().voice.active() || busy || (!self.pending.get() && host.is_some() && !exhausted));
        self.chat().exhausted.set_visible(exhausted);
        let (count, fill, tip) = context;
        self.chat().context_count.set_text(&count);
        self.chat().context_bar.set_value(fill);
        // (the share used and what the tokens are, or the model's window till its session says: P239-1, P286-1)
        self.chat().context_count.set_tooltip_text(Some(&tip));
        self.chat().context_bar.set_tooltip_text(Some(&tip));
        self.chat().tasks.set_visible(commands.is_some());
        let (said, tip) = commands.unwrap_or_default();
        self.chat().tasks_label.set_text(&said);
        self.chat()
            .tasks
            .set_tooltip_text((!tip.is_empty()).then_some(tip.as_str()));
    }

    fn ask_usage(self: &Rc<Self>) {
        let Some(item) = self.view.borrow().selected_chat.clone() else {
            return;
        };
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let id = item.id.clone();
        let task = tokio::spawn(async move {
            client
                .control(&id, &client_core::chat::ControlRequest::GetContextUsage)
                .await
        });
        self.finish(task, move |shell, request_id| {
            if let Some(asked) = shell.asked.borrow_mut().get_mut(&item) {
                asked.usage = request_id;
            }
        });
    }

    fn draft(&self) -> String {
        let buffer = self.chat().input.buffer();
        buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), true)
            .to_string()
    }

    fn save_draft(&self) {
        let item = self.view.borrow().selected_chat.clone();
        let text = self.draft();
        if text.is_empty() {
            self.drafts.borrow_mut().remove(&item);
        } else {
            self.drafts.borrow_mut().insert(item, text);
        }
    }

    pub fn new_chat(self: &Rc<Self>, cwd: PathBuf) {
        self.save_draft();
        crate::host_draft::leave(self);
        self.new_child.borrow_mut().take();
        self.view.borrow_mut().selected_chat = None;
        *self.options.borrow_mut() = ChatOptions::new_chat();
        *self.cwd.borrow_mut() = cwd;
        let kept = self.drafts.borrow().get(&None).cloned().unwrap_or_default();
        crate::host_draft::shown(self, &kept);
        crate::attachments::redraw(self);
        self.show_main("chat");
        // (its box ready to write in: no click to start)
        let input = self.chat().input.clone();
        glib::idle_add_local_once(move || {
            input.grab_focus();
        });
        self.chat().transcript.clear_disclosed();
        self.refresh_transcript(true);
        self.refresh();
        self.chat().input.grab_focus();
    }

    pub fn show_main(self: &Rc<Self>, page: &str) {
        self.main_stack.set_visible_child_name(page);
        // (Meta's page looked at: its last conversation taken up, drawn)
        if page == "meta" {
            self.meta_shell(false);
            self.meta.refresh(self);
            self.meta.input.grab_focus();
        }
        self.sidebar.main_shown(page);
        if page == "shared" {
            self.show_shared();
        }
    }

    /// The Shared notebook shown from the host that keeps it (shareddocs.SharedPage.show): this machine's if its own
    /// has pages, else the first host's that has, else this machine's; looked for again each time it's opened.
    fn show_shared(self: &Rc<Self>) {
        let hosts: Vec<(String, Option<client_core::connection::Client>)> = self.network.read(|app| {
            let mut alive: Vec<(&String, &client_core::hosts::Remote)> = app.hosts.remotes.iter().filter(|(_, r)| r.alive()).collect();
            alive.sort_by_key(|(_, r)| !r.mine());
            alive.into_iter().map(|(k, r)| (k.clone(), r.client.clone())).collect()
        });
        if hosts.is_empty() {
            return;
        }
        let looking = self.shared_looking.get().wrapping_add(1);
        self.shared_looking.set(looking);
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // (every host asked at once, each for 5 s at most: one out of reach doesn't hold the page up)
            let asked: Vec<_> = hosts
                .iter()
                .map(|(_, client)| {
                    let client = client.clone();
                    tokio::spawn(async move {
                        let Some(c) = client else { return false };
                        tokio::time::timeout(Duration::from_secs(5), client_core::docs::shared_has_pages(&c)).await.unwrap_or(false)
                    })
                })
                .collect();
            let mut has = Vec::new();
            for task in asked {
                has.push(task.await.unwrap_or(false));
            }
            let keys: Vec<String> = hosts.iter().map(|(k, _)| k.clone()).collect();
            let Some(keeper) = client_core::docs::shared_keeper(&keys, &has).cloned() else { return };
            let Some(shell) = weak.upgrade() else { return };
            if shell.shared_looking.get() != looking {
                return;
            }
            let target = client_core::docs::DocsTarget { host: keeper, session: client_core::docs::SHARED.to_owned() };
            let same = shell.shared_target.borrow().as_ref() == Some(&target);
            if same {
                shell.shared.recheck(&shell.network);
            } else {
                *shell.shared_target.borrow_mut() = Some(target.clone());
                shell.shared.show(&shell.network, Some(target));
                shell.shared.show_pages(true);
            }
        });
    }

    /// The folder at the foot of the chat clicked: another picked (windowdrafts.change_cwd). A New session's is where
    /// it starts; a chat's on this machine moves there from its next message on (its host's set_cwd), the conversation
    /// kept. Another machine's chat stays in its folder there; not at a turn.
    pub fn change_folder(self: &Rc<Self>) {
        // (another machine's chat, or New session there: its folders, browsed in the app)
        if let Some(host) = self.selection_host().filter(|host| !self.is_here(host)) {
            if self.view.borrow().selected_chat.is_some() && self.is_busy() {
                return self.noted(say("slash_commands.cd_busy", &[]));
            }
            return self.ask_host_folder(host);
        }
        if !self.may_move_folder() {
            return;
        }
        let item = self.view.borrow().selected_chat.clone();
        let dialog = gtk::FileDialog::builder()
            .title(say("sidebar.open_folder_tip", &[]))
            .initial_folder(&gio::File::for_path(&*self.cwd.borrow()))
            .build();
        let weak = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |result| {
            let (Some(shell), Ok(file)) = (weak.upgrade(), result) else { return };
            let Some(path) = file.path() else { return };
            // (the chat it was asked for, still: another opened meanwhile isn't moved)
            if shell.view.borrow().selected_chat != item {
                return;
            }
            shell.move_folder(item, path);
        });
    }

    /// Open a folder on another host (windowremote.ask_host_folder): a path typed, from the chat's folder there (else
    /// the host's home), the host's folders listed under it as it's typed (list_dir); one clicked is gone into; Open
    /// moves the chat there (a New session there starts there).
    fn ask_host_folder(self: &Rc<Self>, host: String) {
        use client_core::folder_browser as fb;
        let item = self.view.borrow().selected_chat.clone();
        let home = self.network.read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone()).unwrap_or_else(|| "/".into());
        let start = match &item {
            Some(_) => self.current_chat().and_then(|c| c.cwd.flatten()),
            None => self.remote_cwd.borrow().get(&host).cloned(),
        }
        .unwrap_or_else(|| home.clone());
        let entry = gtk::Entry::builder().text(format!("{}/", start.trim_end_matches('/'))).activates_default(true).width_chars(44).build();
        let rows = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        let scroll = gtk::ScrolledWindow::builder()
            .child(&rows)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .min_content_height(240)
            .max_content_height(240)
            .build();
        let body = gtk::Box::new(gtk::Orientation::Vertical, 8);
        body.append(&entry);
        body.append(&scroll);
        let dialog = adw::AlertDialog::builder()
            .heading(say("sidebar.open_folder_on", &[("host", self.host_name(&host).into())]))
            .extra_child(&body)
            .default_response("open")
            .close_response("cancel")
            .build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("open", &say("common.open", &[]));
        dialog.set_response_appearance("open", adw::ResponseAppearance::Suggested);
        // (each listing asked for anew as it's typed; an answer to an older one dropped)
        let asked = Rc::new(Cell::new(0u64));
        let list: Rc<dyn Fn()> = {
            let (weak, entry, rows, host, home, asked) = (Rc::downgrade(self), entry.clone(), rows.clone(), host.clone(), home.clone(), Rc::clone(&asked));
            Rc::new(move || {
                let Some(shell) = weak.upgrade() else { return };
                let Some(client) = shell.network.client(&host) else { return };
                let (dir, part) = fb::listing_for(&entry.text(), &home);
                let n = asked.get() + 1;
                asked.set(n);
                let message = client_core::wire::types::ListDir { op: Default::default(), req: None, trace: None, path: Some(dir.clone()) };
                let (rows, entry, asked) = (rows.clone(), entry.clone(), Rc::clone(&asked));
                glib::spawn_future_local(async move {
                    let got = tokio::spawn(async move {
                        client.call_or_error::<_, client_core::wire::types::Dir>(&message).await.ok().and_then(Result::ok)
                    })
                    .await
                    .ok()
                    .flatten();
                    if asked.get() != n {
                        return;
                    }
                    while let Some(child) = rows.first_child() {
                        rows.remove(&child);
                    }
                    let Some(listed) = got else { return };
                    let entries: Vec<(String, bool)> =
                        listed.entries.iter().flatten().filter_map(|e| Some((e.name.clone()?, e.dir.unwrap_or(false)))).collect();
                    for name in fb::shown(&dir, &part, &entries) {
                        let row = gtk::Button::builder()
                            .child(&gtk::Label::builder().label(&name).xalign(0.0).build())
                            .css_classes(["flat"])
                            .build();
                        let (entry, dir) = (entry.clone(), dir.clone());
                        row.connect_clicked(move |_| {
                            entry.set_text(&fb::into(&dir, &name));
                            entry.set_position(-1);
                        });
                        rows.append(&row);
                    }
                });
            })
        };
        let again = Rc::clone(&list);
        entry.connect_changed(move |_| again());
        list();
        let (weak, entry2, home2) = (Rc::downgrade(self), entry.clone(), home.clone());
        dialog.connect_response(None, move |_, response| {
            let Some(shell) = weak.upgrade() else { return };
            if response != "open" {
                return;
            }
            let path = fb::opened(&entry2.text(), &home2);
            // (the chat it was asked for, still: another opened meanwhile isn't moved)
            if shell.view.borrow().selected_chat != item {
                return;
            }
            match &item {
                Some(_) => shell.move_folder(item.clone(), PathBuf::from(path)),
                None => {
                    shell.remote_cwd.borrow_mut().insert(host.clone(), path);
                    shell.refresh();
                }
            }
        });
        dialog.present(Some(&self.window));
        entry.grab_focus();
        entry.set_position(-1);
    }

    /// /cd <path> (windowdrafts.change_cwd): the folder it names, from the chat's own, moved to as the foot's folder
    /// moves it; not one that isn't a folder here.
    /// Whether it went ahead (its folder found and the chat movable): else said why, nothing moved.
    pub fn cd(self: &Rc<Self>, path: &str) -> bool {
        if !self.may_move_folder() {
            return false;
        }
        let expanded = match path.strip_prefix('~') {
            Some(rest) => client_core::terminal::pty::home().join(rest.trim_start_matches('/')),
            None => PathBuf::from(path),
        };
        let target = self.cwd.borrow().join(expanded);
        let Ok(target) = target.canonicalize().map_err(|_| ()).and_then(|t| if t.is_dir() { Ok(t) } else { Err(()) }) else {
            self.noted(say("chat_notes.not_a_folder", &[("path", target.to_string_lossy().as_ref().into())]));
            return false;
        };
        let item = self.view.borrow().selected_chat.clone();
        self.move_folder(item, target);
        true
    }

    /// Whether the open chat's folder may be moved now: not another machine's chat (or a New session on another
    /// machine), not at a turn; said why not.
    fn may_move_folder(self: &Rc<Self>) -> bool {
        let item = self.view.borrow().selected_chat.clone();
        // (a chat's host, or the one a New session starts on: another machine's folders aren't this one's to pick)
        if let Some(host) = self.selection_host().filter(|host| !self.is_here(host)) {
            self.noted(say("slash_commands.cd_elsewhere", &[("host", self.host_name(&host).into())]));
            return false;
        }
        if item.is_some() && self.is_busy() {
            self.noted(say("slash_commands.cd_busy", &[]));
            return false;
        }
        true
    }

    /// The chat (none: the New session) moved to path: a New session's is where it starts; a chat's on this machine
    /// moves there from its next message on (its host's set_cwd), the conversation kept.
    fn move_folder(self: &Rc<Self>, item: Option<HostItem>, path: PathBuf) {
        let Some(item) = item else {
            *self.cwd.borrow_mut() = path;
            return self.refresh();
        };
        let Some(client) = self.network.client(&item.host) else { return };
        let message = client_core::wire::types::SetCwd {
            op: Default::default(),
            req: None,
            trace: None,
            session: item.id.clone(),
            cwd: Some(path.to_string_lossy().into_owned()),
        };
        let task = tokio::spawn(async move { Ok(client.call_or_error::<_, client_core::wire::types::CwdSet>(&message).await?) });
        self.finish(task, move |shell, reply| match reply {
            Ok(_) => {
                if shell.view.borrow().selected_chat.as_ref() == Some(&item) {
                    *shell.cwd.borrow_mut() = path;
                }
                shell.refresh();
            }
            Err(why) => shell.noted(say("chat_notes.folder_not_changed", &[("why", why.error.to_string().into())])),
        });
    }

    /// The theme Settings picks (here or in another app) drawn as it's picked.
    fn follow_theme(self: &Rc<Self>) {
        let shown = RefCell::new(self.settings.current().theme);
        let weak = Rc::downgrade(self);
        crate::settings::follow(self, &self.window, Rc::default(), move |settings| {
            if settings.theme == *shown.borrow() {
                return;
            }
            shown.replace(settings.theme.clone());
            if let Some(shell) = weak.upgrade()
                && let Err(error) = shell
                    .style
                    .load(client_core::themes::picked_in(settings).as_deref())
            {
                shell.failed(error.to_string());
            }
        });
    }

    fn choose_theme(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title("Open theme package")
            .build();
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Baude theme packages"));
        filter.add_pattern("*.baudetheme");
        dialog.set_default_filter(Some(&filter));
        let weak = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(shell), Ok(file)) = (weak.upgrade(), result)
                && let Some(path) = file.path()
                && let Err(error) = shell.style.load(Some(&path))
            {
                shell.failed(error.to_string());
            }
        });
    }

    pub fn open(self: &Rc<Self>, item: HostItem) {
        if self.view.borrow().selected_chat.as_ref() == Some(&item) {
            self.show_main("chat");
            self.chat().input.grab_focus();
            return;
        }
        self.save_draft();
        self.select(item.clone());
        self.fetch(item, true);
    }

    fn select(self: &Rc<Self>, item: HostItem) {
        // (another chat opened: a New session that wasn't sent is let go, its grey row with it)
        self.new_child.borrow_mut().take();
        // (watched from now on: its turn's end said if you aren't looking then)
        self.network.read(|app| self.turn_watch.borrow_mut().watch(app, &item));
        let chat = self.network.read(|app| app.session(&item).cloned());
        *self.options.borrow_mut() = chat
            .as_ref()
            .map(ChatOptions::from_session)
            .unwrap_or_default();
        if let Some(cwd) = chat.and_then(|chat| chat.cwd.flatten()) {
            *self.cwd.borrow_mut() = cwd.into();
        }
        crate::host_draft::leave(self);
        self.view.borrow_mut().open_chat(item.clone());
        let kept = self.drafts.borrow().get(&Some(item)).cloned().unwrap_or_default();
        crate::host_draft::shown(self, &kept);
        crate::attachments::redraw(self);
        self.show_main("chat");
        // (its box ready to write in: no click to start)
        let input = self.chat().input.clone();
        glib::idle_add_local_once(move || {
            input.grab_focus();
        });
        self.chat().transcript.clear_disclosed();
        self.refresh_transcript(true);
        self.redraw("sidebar");
        self.refresh();
    }

    fn fetch(self: &Rc<Self>, item: HostItem, attach: bool) {
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        // (a chat not held yet read from its end, its last page; one held, from where what's held ends)
        let (have_offset, size, local_path) = self.network.read(|app| {
            let Some(remote) = app.hosts.remotes.get(&item.host) else {
                return (0, 0, None);
            };
            let size: u64 = app
                .session(&item)
                .and_then(|s| s.size.as_ref())
                .and_then(client_core::wire::Integer::as_i64)
                .map_or(0, |n| n.max(0) as u64);
            let held = remote.transcripts.get(&item.id).and_then(|t| t.held());
            let have = held.map_or(size.saturating_sub(client_core::chat::TRANSCRIPT_FIRST), |(_, end)| end);
            let local_path = (held.is_none() && remote.mine())
                .then(|| {
                    app.session(&item)?
                        .transcript
                        .as_ref()?
                        .as_ref()
                        .map(PathBuf::from)
                        .filter(|p| p.is_file())
                })
                .flatten();
            (have, size, local_path)
        });
        let network = self.network.clone();
        let host = item.host.clone();
        let id = item.id.clone();
        let probe = std::env::var_os("BAUDE_STALLS").is_some();
        if probe {
            eprintln!("fetch {} from {have_offset} of {size} at {} ms", item.id, since_start());
        }
        let task = tokio::spawn(async move {
            let mut offset = have_offset;
            // Local host fast-path: its file's end read directly off-thread instead of base64-streaming it over socket.
            if let Some(path) = local_path
                && let Ok(Ok((bytes, size))) =
                    tokio::task::spawn_blocking(move || read_from(&path, offset, None)).await
                && !bytes.is_empty()
            {
                let start = offset;
                offset += bytes.len() as u64;
                network.seed_transcript(&host, &id, start, size.max(offset), bytes);
            }

            if attach {
                // (this window answers what the chat asks)
                client.attach_chat_from(&id, true, offset).await?;
                if probe {
                    eprintln!("attached and read at {} ms", since_start());
                }
                ChatAsked::ask(&client, &id).await.map(Some)
            } else {
                client.read_chat_from(&id, offset).await.map(|()| None)
            }
        });
        self.finish(task, move |shell, asked| {
            if let Some(asked) = asked {
                shell.asked.borrow_mut().insert(item, asked);
            }
        });
    }

    /// The page of the open chat's transcript before what's held of it, read as the conversation's scrolled up to
    /// its top (a long chat's opened at its end): from its file, on this machine, else from its host.
    fn fetch_older(self: &Rc<Self>) {
        let Some(item) = self.view.borrow().selected_chat.clone() else { return };
        let Some(client) = self.network.client(&item.host) else { return };
        let (first, local_path) = self.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host)?;
            let (first, _) = remote.transcripts.get(&item.id)?.held()?;
            let path = remote
                .mine()
                .then(|| app.session(&item)?.transcript.clone().flatten().map(PathBuf::from))
                .flatten()
                .filter(|p| p.is_file());
            Some((first, path))
        })
        .unwrap_or((0, None));
        if first == 0 || !self.fetching_older.borrow_mut().insert((item.clone(), first)) {
            return;
        }
        let (network, host, id) = (self.network.clone(), item.host.clone(), item.id.clone());
        let task = tokio::spawn(async move {
            let start = first.saturating_sub(client_core::chat::TRANSCRIPT_PAGE);
            // (a read that fails is forgotten, so the next scroll up asks again rather than the chat stopping there)
            let read: Result<(), String> = match local_path {
                Some(path) => match tokio::task::spawn_blocking(move || read_from(&path, start, Some(first))).await {
                    Ok(Ok((bytes, size))) => Ok(network.seed_transcript(&host, &id, start, size, bytes)),
                    Ok(Err(error)) => Err(error.to_string()),
                    Err(error) => Err(error.to_string()),
                },
                None => client.read_chat_before(&id, first).await.map_err(|e| e.to_string()),
            };
            Ok::<_, Error>(read)
        });
        self.finish(task, move |shell, read| {
            if let Err(error) = read {
                shell.fetching_older.borrow_mut().remove(&(item, first));
                shell.failed(error);
                return;
            }
            // (a page that showed nothing new (all inside one long line: an image a tool read) grows nothing, so
            // nothing asks again: looked at once it's drawn, and the page before asked for while the chat still
            // doesn't fill its view, or is scrolled to its top)
            let weak = Rc::downgrade(shell);
            glib::timeout_add_local_once(Duration::from_millis(150), move || {
                let Some(shell) = weak.upgrade() else { return };
                let adj = shell.chat().scroller.vadjustment();
                let still = shell.view.borrow().selected_chat.as_ref() == Some(&item);
                if still && (adj.upper() <= adj.page_size() + 1.0 || adj.value() <= 0.0) {
                    shell.fetch_older();
                }
            });
        });
    }

    /// The open chat's queued messages drawn under its conversation, again only as they change.
    fn refresh_queue(self: &Rc<Self>) {
        let item = self.view.borrow().selected_chat.clone();
        let turns = item
            .as_ref()
            .map(|item| self.network.read(|app| client_core::queue::queued(app, item)))
            .unwrap_or_default();
        // (its subscription disabled or used up: its host holds them till it's back, each with a muted zzz)
        let asleep = item.as_ref().is_some_and(|item| self.chat_asleep(item));
        let shown: Vec<(String, String)> = turns.iter().map(|t| (t.id.clone(), format!("{}{}", u8::from(asleep), t.text))).collect();
        if *self.chat().queued_for.borrow() == shown {
            return;
        }
        *self.chat().queued_for.borrow_mut() = shown;
        while let Some(child) = self.chat().queued.first_child() {
            self.chat().queued.remove(&child);
        }
        let Some(item) = item else { return };
        let full = self.settings.current().full_width.unwrap_or(false);
        for turn in turns {
            // (each button's change to the queue, made on its host and taken here as it answers)
            let act = |what: &'static str| {
                let (weak, item, id, text) = (Rc::downgrade(self), item.clone(), turn.id.clone(), turn.text.clone());
                move || {
                    let Some(shell) = weak.upgrade() else { return };
                    let Some(client) = shell.network.client(&item.host) else { return };
                    if what == "edit" {
                        let typed = shell.draft();
                        let put = shell.chat().voice.restore_queued(&typed, &text);
                        shell.chat().input.buffer().set_text(&put);
                        shell.chat().input.buffer().place_cursor(&shell.chat().input.buffer().end_iter());
                        shell.chat().input.grab_focus();
                    }
                    if what == "send" {
                        return shell.queue_send_now_turn(item.clone(), id.clone());
                    }
                    let (network, item, id) = (shell.network.clone(), item.clone(), id.clone());
                    let task = tokio::spawn(async move {
                        let queue = client.queue_drop(&item.id, &id).await?;
                        network.queue_now(&item.host, &item.id, queue);
                        Ok(())
                    });
                    shell.finish(task, |shell, ()| shell.refresh());
                }
            };
            self.chat()
                .queued
                .append(&chat::queued_turn(&turn.text, full, asleep, act("drop"), act("send"), act("edit")));
        }
    }

    /// A queued message sent now: its Send now button, and Space held while dictating (once queued). The one way it's
    /// done: each command and subagent running in the foreground moved to the background, so the turn takes in
    /// what's sent now (unsaid if one can't be: windowdrafts.move_foreground), then the host told.
    fn queue_send_now_turn(self: &Rc<Self>, item: HostItem, id: String) {
        let Some(client) = self.network.client(&item.host) else { return };
        let network = self.network.clone();
        let moving = if self.offers_background() && self.history.borrow().0.as_ref() == Some(&item) { self.history.borrow().1.backgroundable(&self.chat().transcript.asks()) } else { Vec::new() };
        // (the queue as it's pressed: what its host's answer took out of it is shown said at once, as its host may tell
        // a message sent mid-turn only once its agent takes it in: BaudeInternal#694)
        let before = self.network.read(|app| client_core::queue::queued(app, &item));
        let task = tokio::spawn(async move {
            // (moved first: send now may stop the turn, and a command stopped can't go on in the background)
            for tool_use_id in moving {
                let _ = client.control(&item.id, &client_core::chat::ControlRequest::BackgroundTasks { tool_use_id }).await;
            }
            let queue = client.queue_send_now(&item.id, &id).await?;
            // (said before the queue's let go of them: no frame without them)
            network.said_now(&item.host, &item.id, &client_core::queue::sent_now(&before, &id, &queue));
            network.queue_now(&item.host, &item.id, queue);
            Ok(())
        });
        self.finish(task, |shell, ()| shell.refresh());
    }

    /// Whether what's sent to the open chat waits for its subscription (disabled, or used up till it resets): its host
    /// keeps it queued, sent once it's back (account_picker::asleep).
    fn chat_asleep(self: &Rc<Self>, item: &HostItem) -> bool {
        self.current_chat().is_some_and(|chat| chat.id == item.id && client_core::account_picker::asleep(&chat, self.accounts_of(&item.host).as_ref()))
    }

    /// One of the open chat's asks replied to from its own box (Reply on it in the chat), or none (× on the bar, the
    /// chat left): the bar over the box said so.
    pub(crate) fn reply_to(&self, ask: Option<client_core::inbox::AskRef>) {
        let pane = self.chat();
        if let Some(subject) = pane.reply_bar.first_child().and_then(|i| i.next_sibling()).and_downcast::<gtk::Label>() {
            subject.set_label(&ask.as_ref().map(|a| a.title()).unwrap_or_default());
        }
        pane.reply_bar.set_visible(ask.is_some());
        let focus = ask.is_some();
        *pane.replying.borrow_mut() = ask;
        // (never while another pane's drawn in its place: the focus is the active one's)
        if focus && !self.drawing_inactive.get() {
            pane.input.grab_focus();
        }
    }

    /// What's in the box sent to the ask replied to (inbox_say); put back, and the reply kept, if it isn't taken.
    fn send_reply(self: &Rc<Self>) {
        let Some(ask) = self.chat().replying.borrow().clone() else { return };
        let text = client_core::markdown_box::to_markdown(&self.draft()).trim().to_owned();
        if text.is_empty() {
            return;
        }
        let Some(client) = self.network.client(&ask.host) else {
            return self.noted(say("chat_tile.host_away", &[("host", self.host_name(&ask.host).into())]));
        };
        let typed = self.draft();
        // (sent as any send is: the box's kept draft let go of)
        crate::host_draft::sent(self);
        self.chat().input.buffer().set_text("");
        self.reply_to(None);
        let well = self.wells.borrow().active();
        let id = ask.ask.id.clone();
        let task = tokio::spawn(async move { client.inbox_say(&id, &text, &[]).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let failed = match task.await {
                Ok(Ok(_)) => None,
                Ok(Err(e)) => Some(e.to_string()),
                Err(e) => Some(e.to_string()),
            };
            let (Some(shell), Some(why)) = (weak.upgrade(), failed) else { return };
            // (not taken: in the pane it was sent from (whichever's active now), its words back in its box and still
            // replying, if it's still that chat; why said either way)
            shell.in_well(well, |shell| {
                let same = shell.view.borrow().selected_chat.as_ref().is_some_and(|c| c.host == ask.host && c.id == ask.ask.session);
                if same {
                    if shell.draft().is_empty() {
                        shell.chat().input.buffer().set_text(&typed);
                    }
                    shell.reply_to(Some(ask.clone()));
                }
            });
            shell.noted(why);
        });
    }

    /// Whether a message of yours can be taken back now: the open chat's, on a host that's there, no rewind asked.
    fn can_revert(&self) -> bool {
        let chat = self.view.borrow().selected_chat.clone();
        chat.is_some_and(|c| self.network.client(&c.host).is_some())
            && !self.chat().reverting.borrow().as_ref().is_some_and(|r| r.asked)
    }

    /// ⟳ on a message of yours (chatparts.UserTurn, windowdrafts.revert_to): it and everything after it hidden, what it
    /// said put in the box; Esc puts them back and the box as it was (cancel_revert), sending makes the revert
    /// (commit_revert). One already waiting is put back first, its box's text the one kept.
    pub(crate) fn start_revert(self: &Rc<Self>, block: &Arc<ChatBlock>) {
        let ChatBlock::User(text) = block.as_ref() else { return };
        let Some(chat) = self.view.borrow().selected_chat.clone() else { return };
        if !self.can_revert() {
            return;
        }
        let uuid = {
            let history = self.history.borrow();
            let nth = self.chat().transcript.user_ordinal(block);
            nth.and_then(|n| history.1.user_uuids().get(n).cloned().flatten())
        };
        let Some(uuid) = uuid else { return };
        let draft = match self.chat().reverting.borrow_mut().take() {
            Some(was) => was.draft,
            None => self.draft(),
        };
        *self.chat().reverting.borrow_mut() = Some(Reverting { block: Arc::clone(block), uuid, chat, draft, asked: false });
        self.chat().transcript.hide_from(Some(Arc::clone(block)));
        let buffer = self.chat().input.buffer();
        buffer.set_text(text);
        buffer.place_cursor(&buffer.end_iter());
        self.chat().input.grab_focus();
        self.chat().stick.set(true);
    }

    /// Esc on a revert not sent: what it hid shown again, the box as it was. false: none (or its rewind's asked).
    fn cancel_revert(self: &Rc<Self>) -> bool {
        if self.chat().reverting.borrow().as_ref().is_none_or(|r| r.asked) {
            return false;
        }
        let Some(was) = self.chat().reverting.borrow_mut().take() else { return false };
        self.chat().transcript.hide_from(None);
        let buffer = self.chat().input.buffer();
        buffer.set_text(&was.draft);
        buffer.place_cursor(&buffer.end_iter());
        true
    }

    /// A revert waiting let go of without putting the box back (another chat opened in its pane).
    fn drop_revert(&self) {
        if self.chat().reverting.borrow_mut().take().is_some() {
            self.chat().transcript.hide_from(None);
        }
    }

    /// Sending with a revert waiting (windowdrafts.commit_revert): claude asked to take the message and everything
    /// after it back (rewind_conversation, a turn at it stopped); once the chat's history has dropped it (and a turn it
    /// stopped has ended, or had a moment to), what's in the box sent. Not within a while, or refused: said, the revert
    /// left waiting (Esc puts it back, sending asks again). false: none waiting.
    fn commit_revert(self: &Rc<Self>) -> bool {
        let pane = self.chat();
        let (chat, uuid) = {
            let mut reverting = pane.reverting.borrow_mut();
            let Some(rev) = reverting.as_mut() else { return false };
            if rev.asked {
                return true;
            }
            if self.view.borrow().selected_chat.as_ref() != Some(&rev.chat) {
                *reverting = None;
                drop(reverting);
                self.chat().transcript.hide_from(None);
                return false;
            }
            rev.asked = true;
            (rev.chat.clone(), rev.uuid.clone())
        };
        let well = self.wells.borrow().active();
        let refused = move |shell: &Rc<Self>, why: String| {
            shell.in_well(well, |shell| {
                if let Some(r) = shell.chat().reverting.borrow_mut().as_mut() {
                    r.asked = false;
                }
                shell.noted(say("chat_turns.couldnt_revert", &[("why", why.into())]));
            });
        };
        let Some(client) = self.network.client(&chat.host) else {
            refused(self, say("chat_tile.host_away", &[("host", self.host_name(&chat.host).into())]));
            return true;
        };
        let (id, target) = (chat.id.clone(), uuid.clone());
        let task = tokio::spawn(async move {
            client
                .control(&id, &client_core::chat::ControlRequest::RewindConversation { target_message_uuid: target, interrupt_if_running: true })
                .await
        });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let asked = task.await.map_err(|e| e.to_string()).and_then(|r| r.map_err(|e| e.to_string()));
            let Some(shell) = weak.upgrade() else { return };
            if let Err(why) = asked {
                return refused(&shell, why);
            }
            drop(shell);
            for tick in 0..100 {
                glib::timeout_future(std::time::Duration::from_millis(200)).await;
                let Some(shell) = weak.upgrade() else { return };
                // (looked for in the well that asked, whichever's active now)
                let state = shell
                    .in_well(well, |shell| {
                        let waiting = shell.chat().reverting.borrow().as_ref().is_some_and(|r| r.uuid == uuid);
                        if !waiting || shell.view.borrow().selected_chat.as_ref() != Some(&chat) {
                            return None;
                        }
                        let gone = !shell.history.borrow().1.user_uuids().iter().flatten().any(|u| *u == uuid);
                        Some((gone, shell.is_busy()))
                    })
                    .flatten();
                let Some((gone, busy)) = state else { return };
                if gone && (!busy || tick > 15) {
                    if shell.wells.borrow().active() != well {
                        shell.activate_well(well);
                    }
                    shell.chat().reverting.borrow_mut().take();
                    shell.chat().transcript.hide_from(None);
                    shell.send();
                    return;
                }
            }
            if let Some(shell) = weak.upgrade() {
                refused(&shell, say("host_status.no_answer", &[]));
            }
        });
        true
    }

    /// f run with well id as the window's chat: as it is if it's the active one, else swapped in (with_well).
    fn in_well<T>(self: &Rc<Self>, id: client_core::wells::WellId, f: impl FnOnce(&Rc<Self>) -> T) -> Option<T> {
        if self.wells.borrow().active() == id {
            return Some(f(self));
        }
        self.with_well(id, f)
    }

    fn is_busy(&self) -> bool {
        let item = self.view.borrow().selected_chat.clone();
        item.is_some_and(|item| {
            self.network
                .read(|app| app.session(&item).is_some_and(busy))
        })
    }

    fn send(self: &Rc<Self>) {
        // (a revert waiting: made first, then what's in the box sent once the chat's cut back (nothing, if it's empty:
        // the revert alone); not for Baude's own commands, which aren't sent)
        let own_command = client_core::slash::local(&client_core::markdown_box::to_markdown(&self.draft())).is_some();
        if !own_command && self.commit_revert() {
            return;
        }
        // (replying to one of the chat's asks: what's written goes to it (inbox_say), not the chat; Baude's own
        // commands still the chat's; with files attached the chat's too, the reply let go of (an ask's answer is words))
        // (only ever the open chat's own ask: one of another chat's let go of, what's written the chat's)
        let selected = self.view.borrow().selected_chat.clone();
        if self.chat().replying.borrow().as_ref().is_some_and(|a| selected.as_ref().is_none_or(|c| c.host != a.host || c.id != a.ask.session)) {
            self.reply_to(None);
        }
        if !own_command && self.chat().replying.borrow().is_some() {
            if self.chat().attached.first_child().is_some() {
                self.reply_to(None);
            } else {
                return self.send_reply();
            }
        }
        // (its bullets "-" again: markdown_input; what's in the box kept as it is too, to know the box still holds it)
        let typed = self.draft();
        let text = client_core::markdown_box::to_markdown(&typed);
        // (Baude's own commands, handled here and never sent: /new and /clear a fresh session, /cd another folder)
        match client_core::slash::local(&text) {
            Some(client_core::slash::Local::New) => {
                crate::host_draft::sent(self);
                // (on the chat's own host, in its folder: windowproc's new_session_on)
                if let Some(item) = self.view.borrow().selected_chat.clone() {
                    self.sidebar.pick_new_host(&item.host);
                }
                let cwd = self.cwd.borrow().clone();
                return self.new_chat(cwd);
            }
            // (refused (another machine's chat, a turn running): what's typed stays in the box)
            // (/login: signed in to again in the chat, its card; /logout: this machine's Claude signed out of)
            Some(client_core::slash::Local::Login(args)) => {
                crate::host_draft::sent(self);
                if self.view.borrow().selected_chat.is_some() {
                    self.chat().login_card.start(self, args);
                } else {
                    self.noted(say("chat_notes.login_needs_chat", &[]));
                }
                return;
            }
            Some(client_core::slash::Local::Logout) => {
                crate::host_draft::sent(self);
                match self.selection_host().filter(|h| !self.is_here(h)) {
                    Some(host) => self.noted(say("sign_in.signs_out_there", &[("host", self.host_name(&host).into())])),
                    None => {
                        // (off the window's thread: claude takes a moment)
                        let weak = Rc::downgrade(self);
                        glib::spawn_future_local(async move {
                            let out = gio::spawn_blocking(|| std::process::Command::new("claude").args(["auth", "logout"]).output()).await;
                            let said = match out {
                                Ok(Ok(o)) if o.status.success() => say("chat_notes.signed_out", &[]),
                                Ok(Ok(o)) => String::from_utf8_lossy(&o.stderr).trim().to_owned(),
                                Ok(Err(why)) => why.to_string(),
                                Err(_) => say("sign_in.failed", &[]),
                            };
                            if let Some(shell) = weak.upgrade() {
                                shell.noted(said);
                            }
                        });
                    }
                }
                return;
            }
            Some(client_core::slash::Local::Cd(path)) => {
                if self.cd(&path) {
                    crate::host_draft::sent(self);
                }
                return;
            }
            None => {}
        }
        // ("/btw <question>": asked on the side, even mid-turn, saving nothing)
        if let Some(question) = client_core::side_panel::side_questions::btw(&text) {
            if let Some(question) = question
                && self.view.borrow().selected_chat.is_some()
            {
                crate::host_draft::sent(self);
                crate::side_panel::side_questions::ask(self, &question);
                self.panel.show_panel(
                    self,
                    true,
                    Some(client_core::side_panel::Page::SideQuestions),
                );
            }
            return;
        }
        let attached = !crate::attachments::held(self).is_empty();
        if (text.trim().is_empty() && !attached) || self.pending.get() {
            return;
        }
        // (Context Exhausted: nothing sent, Enter too, but a command (/clear, /compact): the way out of it)
        if self.chat().exhausted.is_visible() && !text.trim_start().starts_with('/') {
            return;
        }
        let source = self.view.borrow().selected_chat.clone();
        // (written while its agent's at a turn: queued, kept by its host and sent as the turn ends: P288-1; with
        // something attached, which the queue doesn't keep, sent now, as Claude Code takes a message mid-turn)
        // (its subscription disabled or used up: queued the same way, held by its host till it's back, a zzz beside it)
        if let Some(item) = source.clone().filter(|item| (self.is_busy() || self.chat_asleep(item)) && !attached) {
            if self.enqueue_message(item, text) {
                crate::host_draft::sent(self);
                self.drafts.borrow_mut().remove(&source);
            }
            return;
        }
        self.send_message(typed, text, source, None);
    }

    /// Send again, once signed in: what the turn that failed for want of it sent (the chat's last message of yours).
    pub fn send_again(self: &Rc<Self>) {
        let Some(item) = self.view.borrow().selected_chat.clone() else { return };
        let text = self.history.borrow().1.blocks.iter().rev().find_map(|b| match b {
            ChatBlock::User(t) => Some(t.clone()),
            _ => None,
        });
        if let Some(text) = text {
            self.send_message(text.clone(), text, Some(item), None);
        }
    }

    /// ⌘↩ held while the chat's at a turn: what's in the box queued and sent now (as Space held while dictating does);
    /// with nothing in it, the last message queued sent now.
    fn jump_queue(self: &Rc<Self>) {
        let Some(item) = self.view.borrow().selected_chat.clone() else { return };
        let typed = client_core::markdown_box::to_markdown(&self.draft());
        if !typed.trim().is_empty() || !crate::attachments::held(self).is_empty() {
            let voice = &self.chat().voice;
            voice.dictated_now.set(true);
            self.send();
            voice.dictated_now.set(false);
            return;
        }
        let last = self.network.read(|app| client_core::queue::queued(app, &item)).last().map(|q| q.id.clone());
        if let Some(id) = last {
            self.queue_send_now_turn(item, id);
        }
    }

    fn enqueue_message(self: &Rc<Self>, item: HostItem, text: String) -> bool {
        let Some(client) = self.network.client(&item.host) else {return false;};
        let network = self.network.clone();
        let queued = client_core::queue::message(&text);
        // (Space held while dictating: once queued, sent now by the queued message's own Send now)
        let now = self.chat().voice.dictated_now.get().then(|| (item.clone(), queued.id.clone()));
        // (shown queued from the moment it's sent, before its host answers, never out of sight between: BaudeInternal#694)
        self.network.queue_adding(&item.host, &item.id, &queued);
        let (back, back_to) = (text, item.clone());
        let task = tokio::spawn(async move {
            let id = queued.id.clone();
            let result = client.queue_add(&item.id, queued).await.map(|queue| network.queue_now(&item.host, &item.id, queue));
            // (its host's queue kept before the one shown meanwhile is let go: no frame without it)
            network.queue_added(&item.host, &item.id, &id);
            result
        });
        self.finish_or(
            task,
            move |shell, ()| {
                shell.refresh();
                if let Some((item, id)) = now { shell.queue_send_now_turn(item, id); }
            },
            move |shell| {
                // (its host wouldn't queue it: never lost. Back in its box, before anything written since; its chat left
                // meanwhile, in what that chat keeps for its box)
                if shell.view.borrow().selected_chat.as_ref() == Some(&back_to) {
                    let now = shell.draft();
                    let text = if now.trim().is_empty() { back.clone() } else { format!("{back}\n\n{now}") };
                    shell.chat().input.buffer().set_text(&text);
                } else {
                    let key = Some(back_to.clone());
                    let mut drafts = shell.drafts.borrow_mut();
                    let kept = drafts.get(&key).cloned().unwrap_or_default();
                    let text = if kept.trim().is_empty() { back.clone() } else { format!("{back}\n\n{kept}") };
                    drafts.insert(key, text);
                }
                shell.refresh();
            },
        );
        true
    }

    fn send_message(self: &Rc<Self>, typed: String, text: String, source: Option<HostItem>, call_id: Option<u64>) {
        self.dispatch_message(typed, Some(text), source, call_id);
    }

    /// None starts the Realtime session without sending a synthetic user turn.
    fn dispatch_message(self: &Rc<Self>, typed: String, text: Option<String>, source: Option<HostItem>, call_id: Option<u64>) {
        let start_only = text.is_none();
        if !start_only { crate::dialogs::telemetry_turn_sent(self); }
        let text = text.unwrap_or_default();
        // (what's typed and sent is shown at the end, and the reply followed as it comes, as Python's stick_bottom; a
        // voice call's turns and its start leave the conversation where it's scrolled to: owner, 2026-12-13; so do
        // dictation's sends, owner 2026-12-15)
        if !start_only && call_id.is_none() && !self.chat().voice.dictated.get() {
            self.chat().follow.to_end();
        }
        let Some(host) = self.selection_host() else {
            return;
        };
        let Some(client) = self.network.client(&host) else {
            return;
        };
        let mine = self.here().as_deref() == Some(host.as_str());
        let cwd = if mine {
            self.cwd.borrow().to_string_lossy().into_owned()
        } else if let Some(picked) = self.remote_cwd.borrow().get(&host).cloned() {
            picked
        } else {
            self.network
                .read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone())
                .unwrap_or_else(|| "~".into())
        };
        let options = self.options.borrow().clone();
        // (kept till it's sent: a send that fails leaves them attached, as it leaves what's written)
        let attachments = if call_id.is_some() { Vec::new() } else { crate::attachments::held(self) };
        let sent_with = attachments.len();
        let origin = source.clone();
        let message = text.clone();
        let target = host.clone();
        let network = self.network.clone();
        // (a new chat picked as another's child: started as its)
        // (its host changed in the header since: not that chat's child)
        let child = if source.is_none() { self.new_child.borrow_mut().take().filter(|c| c.host == host) } else { None };
        // (its grey row gone with it: the chat itself is listed there once it's started)
        self.sidebar.fill(self);
        self.pending.set(true);
        self.refresh_status();
        // (what's written leaves the box as it's sent, as Python's did: not when its host has taken it, which for a
        // long message or a new chat is a while, and its host's draft echoed back meanwhile kept it there; put back
        // only if the send fails)
        if call_id.is_none() {
            crate::host_draft::sent(self);
            self.drafts.borrow_mut().remove(&source);
        }
        // (held by its host for its subscription: listed in its queue, not shown as said)
        let held = origin.as_ref().is_some_and(|item| self.chat_asleep(item));
        let task = tokio::spawn(async move {
            if let Some(item) = origin {
                let uuid = client.send_chat_with(&item.id, &message, &attachments).await?;
                // (shown at once, as the host tells this chat's other windows, till its transcript has it)
                if !held {
                    network.said_with(&item.host, &item.id, &uuid, &message, &attachments);
                }
                Ok(None)
            } else {
                // (attached as it starts, so its first turn's live messages come: this window answers it)
                // (with something attached: started empty, then sent the message with it, which a start can't carry)
                // (a child: started empty, then sent, as a person's New session draft is: the host doesn't take it for
                // an agent's child, archived ten minutes after its turn)
                let prompt = if attachments.is_empty() && child.is_none() { message.as_str() } else { "" };
                let session = client.start_chat_of(Some(&cwd), &options, prompt, Some(true), child.as_ref()).await?;
                if !start_only && prompt.is_empty() {
                    client.send_chat_with(&session.id, &message, &attachments).await?;
                }
                client.read_chat(&session.id).await?;
                let asked = ChatAsked::ask(&client, &session.id).await?;
                Ok(Some((target, session, asked)))
            }
        });
        // (/clear or /compact: the conversation's size changes with no turn of its own to say so: its usage asked again)
        let resized = ["/clear", "/compact"].iter().any(|c| text.trim_start().starts_with(c));
        let (back, back_to) = (typed.clone(), source.clone());
        self.finish_or(
            task,
            move |shell, result: Option<(String, Session, ChatAsked)>| {
                shell.pending.set(false);
                if resized {
                    let weak = Rc::downgrade(&shell);
                    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
                        if let Some(shell) = weak.upgrade() {
                            shell.ask_usage();
                        }
                    });
                }
                crate::attachments::sent(&shell, &source, sent_with);
                let still_here = shell.view.borrow().selected_chat == source;
                // (written meanwhile, in the box the send left empty: carried into the chat it started)
                let newer = still_here.then(|| shell.draft()).filter(|t| !t.trim().is_empty());
                if let Some((host, session, asked)) = result {
                    let item = HostItem {
                        id: session.id.clone(),
                        host,
                    };
                    shell.asked.borrow_mut().insert(item.clone(), asked);
                    shell.chat().voice.bind_new(call_id, &item);
                    if still_here {
                        shell.select(item);
                        if let Some(newer) = newer {
                            shell.chat().input.buffer().set_text(&newer);
                        }
                    }
                }
                shell.refresh();
            },
            move |shell| {
                // (it didn't go: never lost. Back in its box, before anything written since; its chat left
                // meanwhile, in what that chat keeps for its box)
                if call_id.is_some() {
                    if start_only { shell.failed_voice_start(call_id); }
                    return;
                }
                if shell.view.borrow().selected_chat == back_to {
                    let now = shell.draft();
                    let text = if now.trim().is_empty() { back.clone() } else { format!("{back}\n\n{now}") };
                    shell.chat().input.buffer().set_text(&text);
                } else {
                    let mut drafts = shell.drafts.borrow_mut();
                    let kept = drafts.get(&back_to).cloned().unwrap_or_default();
                    let text = if kept.trim().is_empty() { back.clone() } else { format!("{back}\n\n{kept}") };
                    drafts.insert(back_to.clone(), text);
                }
            },
        );
    }

    /// A setting picked: the draft's options take it, and the open chat's agent is asked for it.
    fn control(self: &Rc<Self>, setting: ChatSetting) {
        self.options.borrow_mut().apply(setting.clone());
        let Some(item) = self.view.borrow().selected_chat.clone() else {
            return;
        };
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let task = tokio::spawn(async move { client.control_chat(&item.id, &setting).await });
        self.finish(task, |_, _| {});
    }

    /// finish's, and on failure (said in the status line) failed run too.
    pub(crate) fn finish_or<T: Send + 'static>(
        self: &Rc<Self>,
        task: tokio::task::JoinHandle<Result<T, Error>>,
        done: impl FnOnce(&Rc<Self>, T) + 'static,
        failed: impl FnOnce(&Rc<Self>) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(shell) = weak.upgrade() else { return };
            match result {
                Ok(Ok(value)) => done(&shell, value),
                Ok(Err(error)) => {
                    shell.failed(error.to_string());
                    failed(&shell);
                }
                Err(error) => {
                    shell.failed(error.to_string());
                    failed(&shell);
                }
            }
        });
    }

    pub(crate) fn finish<T: Send + 'static>(
        self: &Rc<Self>,
        task: tokio::task::JoinHandle<Result<T, Error>>,
        done: impl FnOnce(&Rc<Self>, T) + 'static,
    ) {
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(shell) = weak.upgrade() else { return };
            match result {
                Ok(Ok(value)) => done(&shell, value),
                Ok(Err(error)) => shell.failed(error.to_string()),
                Err(error) => shell.failed(error.to_string()),
            }
        });
    }

    pub fn failed(self: &Rc<Self>, error: String) {
        self.pending.set(false);
        self.noted(error);
    }

    /// A problem said in the status line, a send under way left as it is.
    pub fn noted(self: &Rc<Self>, error: String) {
        *self.note.borrow_mut() = error;
        self.redraw("status");
        self.refresh_health();
        self.refresh_status();
    }

    /// --check: the window built but never shown; once the host's listing has settled (or 20 s), says whether the
    /// icons were found, which hosts it reached and how many chats the sidebar lists, then quits.
    fn check(self: &Rc<Self>, app: &adw::Application, result: Rc<Cell<ExitCode>>) {
        let icons = icons_folder();
        let theme = gdk::Display::default().map(|display| gtk::IconTheme::for_display(&display));
        let found = [
            "baude-fast-symbolic",
            "baude-dot-symbolic",
            "baude-model-claude-symbolic",
        ]
        .into_iter()
        .filter(|name| theme.as_ref().is_some_and(|theme| theme.has_icon(name)))
        .count();
        println!("icons: {} ({found} of 3 probes found)", icons.display());
        let weak = Rc::downgrade(self);
        let app = app.clone();
        let (ticks, last) = (Cell::new(0), Cell::new(usize::MAX));
        glib::timeout_add_local(Duration::from_millis(500), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let here = shell.here_folder();
            let view = shell.view.borrow().clone();
            let (hosts, chats) = shell.network.read(|app| {
                let hosts: Vec<String> = app
                    .hosts
                    .remotes
                    .values()
                    .filter(|remote| remote.alive())
                    .map(|remote| remote.label().unwrap_or(&remote.key).to_owned())
                    .collect();
                let chats = desktop::sidebar_groups(app, &view, here.as_ref(), &[])
                    .iter()
                    .map(|group| group.rows.len())
                    .sum::<usize>();
                (hosts, chats)
            });
            ticks.set(ticks.get() + 1);
            let settled = chats > 0 && chats == last.replace(chats);
            if settled || ticks.get() >= 40 {
                println!(
                    "hosts reached: {}",
                    if hosts.is_empty() {
                        "none".into()
                    } else {
                        hosts.join(", ")
                    }
                );
                println!("chats listed: {chats}");
                if chats == 0 || found < 3 {
                    result.set(ExitCode::FAILURE);
                }
                app.quit();
                return glib::ControlFlow::Break;
            }
            glib::ControlFlow::Continue
        });
    }

    /// The window drawn to a PNG once it has settled (what's asked for listed and drawn), then closed: the scenes'.
    fn capture(
        self: &Rc<Self>,
        app: &adw::Application,
        path: PathBuf,
        scroll: Option<f64>,
        result: Rc<Cell<ExitCode>>,
    ) {
        let app = app.clone();
        let weak = Rc::downgrade(self);
        let mut start = std::time::Instant::now();
        let mut quiet_since = None::<std::time::Instant>;
        let mut last = 0u64;
        let mut scrolled = false;
        let mut attached_scene = false;
        let mut selected_all = false;
        let mut zoomed = false;
        let mut lightbox_opened = false;
        let mut measured = false;
        let mut outputs_opened = false;
        let mut md_drawn = false;
        let mut row_menu_opened = false;
        let mut model_picked = false;
        let mut account_picked = false;
        let mut menu_probed = false;
        let mut pane_probed = false;
        let mut settings_scene = false;
        let mut palette_scene = false;
        let mut meta_asked = false;
        let (mut sent, mut sent_at) = (false, None::<std::time::Instant>);
        let mut quad_at = None;
        let mut quad_step = 0;
        let mut churned = false;
        let mut churn_until = None::<std::time::Instant>;
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let waiting_for_chat = shell.initial_session.borrow().is_some();
            let revision = *shell.network.changes().borrow();
            if revision != last {
                last = revision;
                quiet_since = Some(std::time::Instant::now());
            }
            let settled = quiet_since.is_some_and(|at| at.elapsed() > Duration::from_millis(1500));
            if start.elapsed() < Duration::from_secs(30)
                && (!shell.window.is_mapped()
                    || waiting_for_chat
                    || !settled
                    || revision == 0
                    || crate::side_panel::signal::settling(&shell)
                    || crate::dialogs::scene_settling()
                    || crate::main_scene::waiting())
            {
                return glib::ControlFlow::Continue;
            }
            // (a scene's queued message, queued:TEXT, \n a new line: put under the chat with its buttons shown as the
            // pointer shows them, once, then the shot; queued-asleep:TEXT, held for its subscription, its zzz beside it)
            let queued_scene = shell.scene.iter().find_map(|s| {
                s.strip_prefix("queued:").map(|t| (t, false)).or_else(|| s.strip_prefix("queued-asleep:").map(|t| (t, true)))
            });
            if let Some((text, asleep)) = queued_scene.filter(|_| !sent) {
                let queued = chat::queued_turn(&text.replace("\\n", "\n"), false, asleep, || {}, || {}, || {});
                fn shown(w: &gtk::Widget) {
                    if w.has_css_class("revert-turn")
                        && let Some(row) = w.parent()
                    {
                        row.set_opacity(1.0);
                    }
                    let mut c = w.first_child();
                    while let Some(child) = c {
                        shown(&child);
                        c = child.next_sibling();
                    }
                }
                shown(&queued);
                shell.chat().queued.append(&queued);
                sent = true;
                quiet_since = Some(std::time::Instant::now() - Duration::from_millis(1000));
                return glib::ControlFlow::Continue;
            }
            // Voice snapshots exercise the composer without opening an audio device.
            if let Some(state) = shell.scene.iter().find_map(|s| s.strip_prefix("voice:")).filter(|_| !sent) {
                match state {
                    "picker" => shell.open_voice_picker(),
                    "hold-configure" => shell.configure_while_working(),
                    "meta-shell" => shell.meta_shell(true),
                    "update-bar" => crate::app_update::preview(&shell),
                    "meta-page" => shell.show_main("meta"),
                    "meta-working" => {
                        shell.sidebar.root.set_visible(false);
                        shell.meta_shell(true);
                        // (once its replies are counted: begun before, the first refresh takes it as answered)
                        let weak = Rc::downgrade(&shell);
                        glib::timeout_add_local_once(Duration::from_millis(800), move || {
                            if let Some(shell) = weak.upgrade() {
                                shell.meta.preview_working();
                            }
                        });
                    }
                    "widget"|"widget-speaking"|"widget-working"|"widget-muted"=>shell.widget_scene(state),
                    "quad" | "quad-meta" | "quad-activity" | "quad-browser" | "quad-terminal" | "quad-series" => {
                        // Never include an unsent draft in preview exports.
                        shell.chat().input.set_opacity(0.);
                        if let Err(e) = crate::frames::quad(&shell, Some("https://openai.com/")) {
                            eprintln!("Quad failed: {e}");
                        } else {
                            crate::frames::snapshot_select(&shell, state);
                            if state == "quad-meta" { shell.meta_shell(true); }
                        }
                        quad_at = Some(std::time::Instant::now());
                    }
                    "frame-split" => {
                        if let Err(e)=crate::frames::snapshot_frame(&shell){eprintln!("Frame snapshot failed: {e}")}
                    }
                    "frames" => {
                        if let Some(app)=shell.window.application().and_downcast::<adw::Application>(){
                            crate::frames::choose(&shell,&app);
                        }
                    }
                    _ => shell.voice_scene(state),
                }
                sent = true;
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (a scene's New session pressed, as a click does: new-session; once, then the shot of what it opened)
            if shell.scene.iter().any(|s| s == "new-session") && !sent {
                shell.sidebar.new_btn.emit_clicked();
                sent = true;
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (a scene's message typed and sent, send:TEXT; then the shot taken once the chat's settled after it, or
            // wait:MS has passed)
            if let Some(text) = shell
                .scene
                .iter()
                .find_map(|s| s.strip_prefix("send:"))
                .filter(|_| !sent)
            {
                shell.chat().input.buffer().set_text(text);
                shell.send();
                sent = true;
                sent_at = Some(std::time::Instant::now());
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (a scene's composer filled, not sent, type:TEXT, \n a new line: once, then the shot after it's drawn)
            // (pane-probe:ICON: the button with that icon clicked (posted moves and clicks, the real pointer left be), then
            // moves over the composer: does GTK still follow the pointer, and what cursor's set)
            if let Some(icon) = shell.scene.iter().find_map(|s| s.strip_prefix("pane-probe:")).map(str::to_owned)
                && !pane_probed
                && start.elapsed() > Duration::from_millis(3000)
            {
                pane_probed = true;
                quiet_since = None;
                let window = shell.window.clone();
                // (a widget's middle, in AppKit's content coordinates: from the bottom left)
                let appkit = {
                    let window = window.clone();
                    move |w: &gtk::Widget| -> Option<(f64, f64)> {
                        let b = w.compute_bounds(&window)?;
                        let (tx, ty) = window.surface_transform();
                        let h = window.surface()?.height() as f64;
                        let (x, y) = (b.x() as f64 + b.width() as f64 / 2.0 + tx, b.y() as f64 + b.height() as f64 / 2.0 + ty);
                        Some((x, h - y))
                    }
                };
                let find = |pred: &dyn Fn(&gtk::Widget) -> bool| {
                    let mut stack = vec![window.clone().upcast::<gtk::Widget>()];
                    while let Some(w) = stack.pop() {
                        if w.is_mapped() && pred(&w) {
                            return Some(w);
                        }
                        let mut c = w.first_child();
                        while let Some(x) = c {
                            c = x.next_sibling();
                            stack.push(x);
                        }
                    }
                    None
                };
                let composer = find(&|w| w.is::<gtk::TextView>() && w.ancestor(gtk::Popover::static_type()).is_none());
                // (moves GTK hands the window (before any widget), and the composer, and where the last was)
                let seen = Rc::new(Cell::new((0u32, 0u32, 0.0f64, 0.0f64)));
                let wm = gtk::EventControllerMotion::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
                let s2 = Rc::clone(&seen);
                wm.connect_motion(move |_, x, y| { let v = s2.get(); s2.set((v.0 + 1, v.1, x, y)); });
                window.add_controller(wm);
                if let Some(composer) = &composer {
                    let cm = gtk::EventControllerMotion::new();
                    let s3 = Rc::clone(&seen);
                    cm.connect_motion(move |_, _, _| { let v = s3.get(); s3.set((v.0, v.1 + 1, v.2, v.3)); });
                    composer.add_controller(cm);
                }
                let report = {
                    let window = window.clone();
                    let seen = Rc::clone(&seen);
                    move |when: &str| {
                        let (wn, cn, x, y) = seen.get();
                        let picked = window.pick(x, y, gtk::PickFlags::DEFAULT).map(|w| w.type_().name().to_string());
                        eprintln!("pane-probe {when}: window saw {wn} moves (last {x:.0},{y:.0} → {picked:?}), composer {cn}");
                        let pointer = gtk::gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.pointer());
                        let cursor = window.surface().zip(pointer.clone()).and_then(|(s, p)| s.device_cursor(&p)).and_then(|c| c.name());
                        let mods = pointer.as_ref().map(|p| p.modifier_state());
                        eprintln!("pane-probe {when}: gdk cursor={cursor:?} macos={} mods={mods:?} windows: {}", client_core::macos_cursor::shown(), client_core::macos_cursor::windows_said());
                    }
                };
                // (each icon's button clicked in turn, found as it's come into sight; moves over the composer after each)
                let icons: Vec<String> = icon.split('+').map(str::to_owned).collect();
                let Some(c) = composer.as_ref().and_then(&appkit) else {
                    eprintln!("pane-probe: no composer");
                    return glib::ControlFlow::Continue;
                };
                fn step(at: usize, icons: Rc<Vec<String>>, c: (f64, f64), report: Rc<dyn Fn(&str)>, locate: Rc<dyn Fn(&str) -> Option<(f64, f64)>>) {
                    let c = locate("\u{1}composer").unwrap_or(c);
                    eprintln!("pane-probe: composer at {c:?}");
                    for k in 0..4 {
                        client_core::macos_cursor::post_move(c.0 + f64::from(k) * 3.0, c.1);
                    }
                    glib::timeout_add_local_once(Duration::from_millis(500), move || {
                        report(&format!("over the composer, {at} clicked"));
                        if client_core::macos_cursor::shown() != "text" {
                            // (stuck: a release alone, then moves again)
                            client_core::macos_cursor::post_release(c.0, c.1);
                            for k in 0..4 {
                                client_core::macos_cursor::post_move(c.0 + f64::from(k) * 3.0, c.1);
                            }
                            let r = Rc::clone(&report);
                            glib::timeout_add_local_once(Duration::from_millis(300), move || r("  after a release alone"));
                        }
                        let Some(icon) = icons.get(at).cloned() else { return };
                        let Some(b) = locate(&icon) else {
                            eprintln!("pane-probe: no button {icon}");
                            return;
                        };
                        client_core::macos_cursor::post_move(b.0, b.1);
                        client_core::macos_cursor::post_click(b.0, b.1);
                        glib::timeout_add_local_once(Duration::from_millis(1200), move || {
                            report(&format!("{icon} clicked"));
                            step(at + 1, icons, c, report, locate);
                        });
                    });
                }
                let locate: Rc<dyn Fn(&str) -> Option<(f64, f64)>> = {
                    let window = window.clone();
                    Rc::new(move |icon: &str| {
                        let mut stack = vec![window.clone().upcast::<gtk::Widget>()];
                        while let Some(w) = stack.pop() {
                            let named = w.downcast_ref::<gtk::Button>().and_then(|b| b.icon_name())
                                .or_else(|| w.downcast_ref::<gtk::ToggleButton>().and_then(|b| b.icon_name()))
                                .or_else(|| w.downcast_ref::<gtk::MenuButton>().and_then(|b| b.icon_name()))
                                .or_else(|| w.downcast_ref::<gtk::Image>().and_then(|i| i.icon_name()));
                            let composer = icon == "\u{1}composer" && w.is::<gtk::TextView>() && w.ancestor(gtk::Popover::static_type()).is_none();
                            if w.is_mapped() && (composer || named.as_deref() == Some(icon)) {
                                return appkit(&w);
                            }
                            let mut ch = w.first_child();
                            while let Some(x) = ch {
                                ch = x.next_sibling();
                                stack.push(x);
                            }
                        }
                        None
                    })
                };
                step(0, Rc::new(icons), c, Rc::new(report), locate);
                quiet_since = Some(std::time::Instant::now() + Duration::from_millis(12000));
            }
            // (menu-probe: ☰ opened then closed; what macOS says of the app's windows before, open and after)
            if shell.scene.iter().any(|s| s == "menu-probe") && !menu_probed && start.elapsed() > Duration::from_millis(2500) {
                menu_probed = true;
                eprintln!("menu-probe before: {}", client_core::macos_cursor::windows_said());
                // (the moves the window's own motion controller sees, and where: counted as moves are posted)
                let seen = Rc::new(Cell::new((0u32, 0.0f64, 0.0f64)));
                let motion = gtk::EventControllerMotion::new();
                let s2 = Rc::clone(&seen);
                motion.connect_motion(move |_, x, y| s2.set((s2.get().0 + 1, x, y)));
                shell.window.add_controller(motion);
                let probe = {
                    let seen = Rc::clone(&seen);
                    move |when: &'static str| {
                        let before = seen.get().0;
                        for k in 0..5 {
                            client_core::macos_cursor::post_move(300.0 + f64::from(k) * 7.0, 300.0);
                        }
                        let seen = Rc::clone(&seen);
                        glib::timeout_add_local_once(Duration::from_millis(250), move || {
                            let (n, x, y) = seen.get();
                            let pointer = gtk::gdk::Display::default().and_then(|d| d.default_seat()).and_then(|s| s.pointer());
                            let at = pointer.as_ref().map(|p| p.surface_at_position());
                            let said = at.map(|(surface, sx, sy)| {
                                let kind = surface.as_ref().map(|s| s.type_().name().to_string()).unwrap_or_else(|| "none".into());
                                let mapped = surface.as_ref().is_some_and(|s| s.is_mapped());
                                format!("{kind} mapped={mapped} at {sx:.0},{sy:.0}")
                            });
                            eprintln!("menu-probe moves {when}: {} seen, last at {x:.0},{y:.0}; GDK has the pointer over {said:?}", n - before);
                        });
                    }
                };
                let probe = Rc::new(probe);
                probe("before");
                let mut stack = vec![shell.window.clone().upcast::<gtk::Widget>()];
                let mut found = None;
                while let Some(w) = stack.pop() {
                    if let Some(b) = w.downcast_ref::<gtk::MenuButton>()
                        && b.icon_name().as_deref() == Some("open-menu-symbolic")
                    {
                        found = Some(b.clone());
                        break;
                    }
                    let mut c = w.first_child();
                    while let Some(x) = c {
                        c = x.next_sibling();
                        stack.push(x);
                    }
                }
                if let Some(button) = found {
                    let probe = Rc::clone(&probe);
                    button.popup();
                    glib::timeout_add_local_once(Duration::from_millis(700), move || {
                        eprintln!("menu-probe open: {}", client_core::macos_cursor::windows_said());
                        button.popdown();
                        let probe = Rc::clone(&probe);
                        glib::timeout_add_local_once(Duration::from_millis(700), move || {
                            eprintln!("menu-probe after: {}", client_core::macos_cursor::windows_said());
                            probe("after");
                        });
                    });
                }
                quiet_since = Some(std::time::Instant::now());
            }
            // (settings, settings:PAGE: Settings opened, on that page)
            if !settings_scene && start.elapsed() > Duration::from_millis(1500) {
                settings_scene = true;
                if let Some(page) = shell.scene.iter().find_map(|s| s.strip_prefix("settings:").map(Some).or((s == "settings").then_some(None))) {
                    crate::settings::open(&shell, page);
                    quiet_since = Some(std::time::Instant::now());
                }
            }
            // (row-menu: the open chat's row's right-click menu, once it's had time to be listed; row-menu:N, the Nth
            // chat row's from the top, 0 first)
            let row_menu = shell.scene.iter().find_map(|s| if s == "row-menu" { Some(None) } else { s.strip_prefix("row-menu:").and_then(|n| n.parse().ok()).map(Some) });
            if let Some(nth) = row_menu.filter(|_| !row_menu_opened && start.elapsed() > Duration::from_millis(2500)) {
                row_menu_opened = true;
                shell.sidebar.open_row_menu(&shell, nth);
            }
            // (new-child: a right-click → New session on the open chat, as its menu does; with type:TEXT, typed into)
            if shell.scene.iter().any(|s| s == "new-child") && !row_menu_opened && start.elapsed() > Duration::from_millis(2000) {
                row_menu_opened = true;
                if let Some(parent) = shell.view.borrow().selected_chat.clone() {
                    let folder = shell.current_chat().and_then(|c| c.cwd.clone().flatten()).map(PathBuf::from).unwrap_or_else(|| shell.cwd.borrow().clone());
                    let shell = Rc::clone(&shell);
                    glib::idle_add_local_once(move || shell.new_child_chat(&parent, folder));
                }
                quiet_since = Some(std::time::Instant::now());
            }
            // (pick-model:VALUE then pick-account:N, after new-child: a model picked in the header, then the Nth
            // subscription in its dropdown, as clicks pick them)
            if let Some(value) = shell.scene.iter().find_map(|s| s.strip_prefix("pick-model:")).filter(|_| !model_picked && start.elapsed() > Duration::from_millis(6000)) {
                model_picked = true;
                shell.control(ChatSetting::Model(value.to_owned()));
            }
            if let Some(n) = shell.scene.iter().find_map(|s| s.strip_prefix("pick-account:")).and_then(|n| n.parse::<u32>().ok()).filter(|_| !account_picked && start.elapsed() > Duration::from_millis(8000)) {
                account_picked = true;
                shell.controls.account.set_selected(n);
            }
            // (meta:TEXT: Meta's page opened and TEXT asked of it)
            if let Some(text) = shell.scene.iter().find_map(|s| s.strip_prefix("meta:")).filter(|_| !meta_asked && start.elapsed() > Duration::from_millis(3000)) {
                meta_asked = true;
                shell.show_main("meta");
                shell.meta.ask(&text.replace("\\n", "\n"));
                quiet_since = Some(std::time::Instant::now());
            }
            // (meta-form:NAME: Meta's page with one of its forms up, as open_form brings it, values as it starts)
            if let Some(name) = shell.scene.iter().find_map(|s| s.strip_prefix("meta-form:")).filter(|_| !meta_asked) {
                meta_asked = true;
                shell.show_main("meta");
                let mut given = client_core::meta_forms::Values::new();
                if name == "add_host" {
                    given.insert("destination".into(), "naza@".into());
                }
                let values = shell.network.read(|app| client_core::meta_forms::start_values(name, app, &given));
                let _ = crate::meta_forms::open(&shell, &shell.meta.forms_box(), "scene", name, &values);
                quiet_since = Some(std::time::Instant::now());
            }
            // (model-menu: the header's model palette opened)
            // (model-menu:Q: Q typed in its search)
            let model_menu = shell.scene.iter().find_map(|s| if s == "model-menu" { Some("") } else { s.strip_prefix("model-menu:") }).map(str::to_owned);
            if let Some(query) = model_menu.filter(|_| !palette_scene && start.elapsed() > Duration::from_millis(2500)) {
                palette_scene = true;
                shell.refresh_header();
                shell.controls.model.popup();
                if let Some(search) = shell.controls.model.popover().and_then(|p| p.child()).and_then(|c| c.first_child()).and_downcast::<gtk::SearchEntry>() {
                    let search = search.clone();
                    glib::idle_add_local_once(move || search.set_text(&query));
                }
                quiet_since = Some(std::time::Instant::now());
            }
            // (palette:Q: ⌘K opened, Q typed in its search; at:TEXT: TEXT typed key by key in the box, its @ list up)
            if !palette_scene && start.elapsed() > Duration::from_millis(2500) {
                palette_scene = true;
                if let Some(q) = shell.scene.iter().find_map(|s| s.strip_prefix("palette:").or((s == "palette").then_some(""))) {
                    crate::palette::open_palette(&shell);
                    if let Some(entry) = gtk::prelude::GtkWindowExt::focus(&shell.window).and_downcast::<gtk::Text>() {
                        entry.set_text(q);
                    }
                    quiet_since = Some(std::time::Instant::now());
                }
                if let Some(text) = shell.scene.iter().find_map(|s| s.strip_prefix("at:")) {
                    shell.chat().input.grab_focus();
                    let buffer = shell.chat().input.buffer();
                    for c in text.chars() {
                        buffer.insert_at_cursor(&c.to_string());
                    }
                    quiet_since = Some(std::time::Instant::now());
                }
                return glib::ControlFlow::Continue;
            }
            // (tool-output:TEXT: a call whose output is TEXT, drawn with its output open)
            if let Some(text) = shell.scene.iter().find_map(|s| s.strip_prefix("tool-output:")).filter(|_| !md_drawn) {
                md_drawn = true;
                let tool = client_core::history::ToolCall {
                    id: "scene-tool".into(),
                    name: "Agent".into(),
                    input: serde_json::Value::Null,
                    description: "a scene's call".into(),
                    body: String::new(),
                    output: Some(text.replace("\\n", "\n")),
                    images: Vec::new(),
                    failed: false,
                    ended: true,
                    interrupted: false,
                };
                // (tool-output with "interrupted": the call stopped before it gave anything back)
                let mut tool = tool;
                // (with "read": a Read of a Python file, its numbered output opened)
                if shell.scene.iter().any(|s| s == "read") {
                    tool.name = "Read".into();
                    tool.input = serde_json::json!({"file_path": "/tmp/x.py"});
                    tool.output = Some("     1→#!/usr/bin/env python3\n     2→# a comment\n     3→def f(x):\n     4→    return x + 1  # one more\n".into());
                }
                // (with image:PATH, once or more: a Read whose result is those pictures)
                for path in shell.scene.iter().filter_map(|s| s.strip_prefix("image:")) {
                    tool.name = "Read".into();
                    tool.input = serde_json::json!({"file_path": path});
                    tool.output = None;
                    if let Ok(data) = std::fs::read(path) {
                        tool.images.push(client_core::history::ToolImage { media_type: "image/png".into(), data: data.into() });
                    }
                }
                // (with "ask-user": an ask_user call whose result made the ask TEXT names, that ask shown under it)
                if shell.scene.iter().any(|s| s == "ask-user") {
                    tool.name = "mcp__chat__ask_user".into();
                    tool.output = Some(serde_json::json!({"ask": text, "status": "waiting"}).to_string());
                }
                // (with "ask": a Bash call still running that waits on the person's say, asked in its card)
                if shell.scene.iter().any(|s| s == "ask") {
                    tool.name = "Bash".into();
                    tool.input = serde_json::json!({"command": "rm -rf build"});
                    // (what a shell's card shows: its command, as a call read from a transcript has it)
                    tool.body = "rm -rf build".into();
                    tool.output = None;
                    tool.ended = false;
                    let ask: client_core::wire::types::Ask =
                        serde_json::from_value(serde_json::json!({"request_id": "scene-ask", "tool": "Bash", "input": {"command": "rm -rf build"}})).unwrap();
                    shell.chat().transcript.set_asks(vec![ask], Rc::new(|_, _, _| {}), shell.circumvent_to());
                }
                // (with "ask-question": claude's AskUserQuestion waiting, its form in its card)
                if shell.scene.iter().any(|s| s == "ask-question") {
                    let input = serde_json::json!({"questions": [
                        {"header": "Storage", "question": "Where should drafts be kept?", "multiSelect": false, "options": [
                            {"label": "On the host", "description": "The same on every device"},
                            {"label": "On this Mac", "description": "Only this window sees it"}]},
                        {"header": "Platforms", "question": "Which builds should run?", "multiSelect": true, "options": [
                            {"label": "macOS"}, {"label": "Linux"}, {"label": "Windows"}]}]});
                    tool.name = "AskUserQuestion".into();
                    tool.input = input.clone();
                    tool.output = None;
                    tool.ended = false;
                    let ask: client_core::wire::types::Ask =
                        // (its input as its host sends it, cut short: options three deep come as "(list)")
                        serde_json::from_value(serde_json::json!({"request_id": "scene-q", "tool": "AskUserQuestion", "input": {"questions": [
                            {"header": "Storage", "question": "Where should drafts be kept?", "multiSelect": false, "options": "(list)"},
                            {"header": "Platforms", "question": "Which builds should run?", "multiSelect": true, "options": "(list)"}]}})).unwrap();
                    shell.chat().transcript.set_asks(vec![ask], Rc::new(|_, _, _| {}), shell.circumvent_to());
                }
                // (with "shell-mcp": a Bash call that runs MCP tools as commands, its input opened: what it calls under it)
                if shell.scene.iter().any(|s| s == "shell-mcp") {
                    let command = "for id in $(mcp__mesh__chats --host cache | jq -r '.[].id'); do\n  mcp__mesh__read_chat --session \"$id\" --last 1\ndone | mcp__chat__ask_user --text \"$(cat)\"";
                    tool.name = "Bash".into();
                    tool.input = serde_json::json!({"command": command, "description": "Read each chat's last message"});
                    tool.body = command.into();
                    tool.output = Some(text.replace("\\n", "\n"));
                    shell.chat().transcript.open_input("scene-tool");
                }
                // (with "mcp": an MCP tool's call, its input opened: its arguments as a table)
                if shell.scene.iter().any(|s| s == "mcp") {
                    tool.name = "mcp__mesh__start_session".into();
                    tool.input = serde_json::json!({"host": "cache", "model": "opus", "title": "Fix the build", "prompt": "Do the thing.\nThen the other.", "cwd": ""});
                    tool.output = Some(r#"{"session":"scene-child","host_name":"cache","answer":"Fixed: the **build** passes again."}"#.into());
                    shell.chat().transcript.open_input("scene-tool");
                }
                // (with "message": a message_chat to another chat, waited on)
                if shell.scene.iter().any(|s| s == "message") {
                    tool.name = "mcp__mesh__message_chat".into();
                    tool.input = serde_json::json!({"session": "0123456789abcdef", "text": "Can you look at the **failing test** in `ci.yml`?"});
                    tool.output = None;
                    tool.ended = false;
                }
                // (with "todo": a TodoWrite, its input opened: its checklist)
                if shell.scene.iter().any(|s| s == "todo") {
                    tool.name = "TodoWrite".into();
                    tool.input = serde_json::json!({"todos": [
                        {"content": "Read the code", "status": "completed"},
                        {"content": "Write the fix", "status": "in_progress"},
                        {"content": "Ship it", "status": "pending"}]});
                    tool.output = None;
                    shell.chat().transcript.open_input("scene-tool");
                }
                // (with "edit": an Edit of a file, its input opened: its hunk)
                if shell.scene.iter().any(|s| s == "edit") {
                    tool.name = "Edit".into();
                    tool.input = serde_json::json!({"file_path": "/tmp/x.rs", "old_string": "fn one() {}\nfn two() {}", "new_string": "fn one() -> u8 { 1 }\nfn two() {}\nfn three() {}"});
                    tool.output = Some("The file /tmp/x.rs has been updated successfully.".into());
                    shell.chat().transcript.open_input("scene-tool");
                }
                if shell.scene.iter().any(|s| s == "interrupted") {
                    tool.output = None;
                    tool.interrupted = true;
                }
                shell.chat().transcript.open_output("scene-tool");
                // (tool-output-run:TEXT: the same, second of a run of two, the run open)
                let run = shell.scene.iter().any(|s| s == "in-run");
                let mut list = vec![std::sync::Arc::new(ChatBlock::Tool(tool.clone()))];
                if run {
                    let mut first = tool.clone();
                    first.id = "scene-tool-0".into();
                    first.output = Some("ok".into());
                    list.insert(0, std::sync::Arc::new(ChatBlock::Tool(first)));
                    shell.chat().transcript.open_run_key("run:scene-tool-0");
                }
                // (with sent:PATH, once or more: those pictures sent with a message before the call, "look" its text)
                let sent: Vec<client_core::history::ToolImage> = shell
                    .scene
                    .iter()
                    .filter_map(|s| s.strip_prefix("sent:"))
                    .filter_map(|path| std::fs::read(path).ok())
                    .map(|data| client_core::history::ToolImage { media_type: "image/png".into(), data: data.into() })
                    .collect();
                if !sent.is_empty() {
                    list.insert(0, std::sync::Arc::new(ChatBlock::User("look".into())));
                    list.insert(0, std::sync::Arc::new(ChatBlock::Pictures(sent)));
                }
                let blocks = std::sync::Arc::new(list);
                shell.chat().transcript.sync(&blocks, true, &shell.chat().stick, &shell.chat().scroller);
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (paste: what's on the clipboard pasted into the box, as ⌘V does, the box emptied first)
            if shell.scene.iter().any(|s| s == "paste") && !md_drawn {
                md_drawn = true;
                shell.chat().input.buffer().set_text("");
                shell.chat().input.emit_paste_clipboard();
            }
            // (login:needed, login:page: the chat's sign-in card as its host asks for it, or at its page)
            if let Some(which) = shell.scene.iter().find_map(|s| s.strip_prefix("login:")) {
                shell.chat().login_card.scene(which);
            }
            // (split-main:VIEW:SIDE: the window split as Meta's window tool splits it, VIEW beside the chat at SIDE)
            if let Some(spec) = shell.scene.iter().find_map(|s| s.strip_prefix("split-main:")).filter(|_| !md_drawn) {
                md_drawn = true;
                // (split-main:VIEW:SIDE, a chat pane's chat after: split-main:chat:right:CHAT)
                let mut parts = spec.splitn(3, ':');
                let (view, side, chat) = (parts.next().unwrap_or("terminal"), parts.next().unwrap_or("right"), parts.next());
                if let Err(e) = crate::frames::command(&shell, &serde_json::json!({"action": "split", "view": view, "side": side, "chat": chat})) {
                    eprintln!("baude: split-main: {e}");
                }
                // (activate-well:N: well N made the active one once it's drawn)
                if let Some(id) = shell.scene.iter().find_map(|s| s.strip_prefix("activate-well:")).and_then(|n| n.parse().ok()) {
                    let weak = Rc::downgrade(&shell);
                    glib::timeout_add_local_once(Duration::from_millis(600), move || {
                        if let Some(shell) = weak.upgrade() {
                            shell.activate_well(id);
                        }
                    });
                }
            }
            // (host-folder: Open a folder on <host>, for the open chat's host as if it were another's)
            if shell.scene.iter().any(|s| s == "host-folder")
                && !md_drawn
                && let Some(host) = shell.selection_host()
            {
                md_drawn = true;
                shell.ask_host_folder(host);
            }
            // (add-host: the host menu's Add Host… dialog open, a destination typed)
            if shell.scene.iter().any(|s| s == "add-host") && !md_drawn {
                md_drawn = true;
                crate::sidebar::ask_add_host(&shell);
            }
            // (exhausted: the chat as its conversation outgrows its model's window: Context Exhausted over the box)
            if shell.scene.iter().any(|s| s == "exhausted") && !shell.chat().exhausted.is_visible() {
                shell.chat().exhausted.set_visible(true);
                shell.chat().send.set_sensitive(false);
            }
            // (md:TEXT: a reply drawn into the chat as it is, \n a new line, for a shot of how Markdown's drawn)
            if let Some(text) = shell.scene.iter().find_map(|s| s.strip_prefix("md:")).filter(|_| !md_drawn) {
                md_drawn = true;
                let blocks = std::sync::Arc::new(vec![std::sync::Arc::new(ChatBlock::Reply(text.replace("\\n", "\n")))]);
                shell.chat().transcript.sync(&blocks, true, &shell.chat().stick, &shell.chat().scroller);
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (lightbox: the conversation's newest picture opened large)
            // (lightbox-click: the first picture opened as a click would, flying out of it)
            if shell.scene.iter().any(|s| s == "lightbox-click") && !lightbox_opened && start.elapsed() > Duration::from_millis(2000) {
                // (none drawn yet (an Inbox ask's page still opening: --open inbox-ask): looked for again, for 8 s)
                lightbox_opened = crate::lightbox::click_first(shell.window.upcast_ref()) || start.elapsed() > Duration::from_secs(8);
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            if shell.scene.iter().any(|s| s == "lightbox") && !lightbox_opened {
                lightbox_opened = true;
                let all = crate::lightbox::conversation();
                if !all.is_empty() {
                    let at = all.len() - 1;
                    crate::lightbox::open(&shell.window, all, at);
                }
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (open-outputs: every drawn call's output opened, for a shot of their code blocks)
            if shell.scene.iter().any(|s| s == "open-outputs") && !outputs_opened && start.elapsed() > Duration::from_secs(6) {
                outputs_opened = true;
                shell.chat().transcript.open_all_outputs();
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (measure-code: each code block's height against its text's, on stderr, once it's all settled)
            if shell.scene.iter().any(|s| s == "measure-code") && !measured && start.elapsed() > Duration::from_secs(12) {
                measured = true;
                crate::chat::measure_code(shell.window.upcast_ref());
            }
            // (zoom:Z: the chat's text drawn at zoom Z, the settings left as they are)
            if let Some(z) = shell.scene.iter().find_map(|s| s.strip_prefix("zoom:")?.parse::<f64>().ok()).filter(|_| !zoomed) {
                zoomed = true;
                SCENE_ZOOM.set(Some(z));
                shell.apply_zoom(z);
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (select-all: the chat's text selected across its paragraphs, as ⌘A; what ⌘C would copy said on stderr)
            if shell.scene.iter().any(|s| s == "select-all") && !selected_all {
                selected_all = true;
                crate::chat_select::select_all_main();
                eprintln!("baude: selected {:?}", crate::chat_select::main_text());
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            // (attach:PATH: a file attached, as the box's + would)
            if !attached_scene {
                attached_scene = true;
                let paths: Vec<PathBuf> = shell.scene.iter().filter_map(|s| s.strip_prefix("attach:")).map(PathBuf::from).collect();
                crate::attachments::add_paths(&shell, paths);
            }
            if let Some(text) = shell
                .scene
                .iter()
                .find_map(|s| s.strip_prefix("type:"))
                .filter(|_| !sent)
            {
                let buffer = shell.chat().input.buffer();
                buffer.set_text(&text.replace("\\n", "\n"));
                // (the cursor at its end, in sight, as typing leaves it)
                buffer.place_cursor(&buffer.end_iter());
                shell.chat().input.scroll_mark_onscreen(&buffer.get_insert());
                shell.chat().input.grab_focus();
                sent = true;
                quiet_since = Some(std::time::Instant::now() - Duration::from_millis(1000));
                return glib::ControlFlow::Continue;
            }
            let wait = shell
                .scene
                .iter()
                .find_map(|s| s.strip_prefix("wait:")?.parse::<u64>().ok());
            if let (Some(wait), Some(at)) = (wait, sent_at.or(Some(start)))
                && at.elapsed() < Duration::from_millis(wait)
            {
                return glib::ControlFlow::Continue;
            }
            // (tool:ID: the chat scrolled to that tool call, for a shot of its card)
            // (scrolled up, so older pages load, until it's among them; 20 s at most)
            if let Some(id) = shell.scene.iter().find_map(|s| s.strip_prefix("tool:")).filter(|_| !scrolled) {
                if shell.jump_to_tool(id) {
                    scrolled = true;
                    start = std::time::Instant::now();
                } else if start.elapsed() > Duration::from_secs(20) {
                    scrolled = true;
                    let parts = shell.parts.borrow();
                    let images = parts.iter().filter(|p| matches!(p.as_ref(), ChatBlock::Tool(t) if !t.images.is_empty())).count();
                    eprintln!("baude: scene tool:{id}: not among what's loaded ({} blocks, {images} with pictures)", parts.len());
                } else {
                    shell.chat().scroller.vadjustment().set_value(0.0);
                }
                return glib::ControlFlow::Continue;
            }
            if let Some(fraction) = scroll.filter(|_| !scrolled) {
                // (the Inbox's page while it's shown, else the chat)
                let adjustment = if shell.main_stack.visible_child_name().as_deref() == Some("inbox") {
                    shell.inbox.scroller.vadjustment()
                } else {
                    shell.chat().scroller.vadjustment()
                };
                adjustment.set_value((adjustment.upper() - adjustment.page_size()) * fraction);
                scrolled = true;
                // (a scene's jitter: where the chat's scrolled to, every 50 ms for 6 s, as it settles: BaudeInternal#639)
                // (jitter:STEP: scrolled STEP px a frame, as a wheel does, for 3 s first; the value asked for logged too)
                if let Some(step) = shell.scene.iter().find_map(|s| {
                    s.strip_prefix("jitter").map(|n| n.trim_start_matches(':').parse::<f64>().unwrap_or(0.0))
                }) {
                    let (adjustment, at) = (adjustment.clone(), std::time::Instant::now());
                    glib::timeout_add_local(Duration::from_millis(16), move || {
                        let mut asked = adjustment.value();
                        if at.elapsed() < Duration::from_secs(3) && step != 0.0 {
                            asked += step;
                            adjustment.set_value(asked);
                        }
                        eprintln!(
                            "jitter {} {:.1} {:.1} {:.1}",
                            at.elapsed().as_millis(),
                            adjustment.value(),
                            adjustment.upper(),
                            asked
                        );
                        if at.elapsed() < Duration::from_secs(7) {
                            glib::ControlFlow::Continue
                        } else {
                            glib::ControlFlow::Break
                        }
                    });
                    churn_until = Some(std::time::Instant::now() + Duration::from_millis(7500));
                    return glib::ControlFlow::Continue;
                }
                quiet_since = Some(std::time::Instant::now() - Duration::from_millis(1000));
                return glib::ControlFlow::Continue;
            }
            // (a scene's scrollprobe:PX_PER_S:SECONDS: as soon as the chat's drawn (a cold start), scrolled up at that
            // steady speed for that long and back down as long, a step each frame by the frame clock: the ideal wheel.
            // Each frame the input so far, where the scroller is, and every row in sight (its place in the chat, its top)
            // written to BAUDE_SCROLL_PROBE (a CSV, /tmp/scrollprobe.csv if unset) for rust/parity/butterbench/analyze.py)
            // (ButterBench, rust/parity/butterbench: butterbench:PROFILE, the input a profile's; scrollprobe:V:S, steady)
            let probe = shell.scene.iter().find_map(|s| {
                if let Some(rest) = s.strip_prefix("scrollprobe:") {
                    return client_core::butterbench::Profile::parse(&format!("steady:{rest}"));
                }
                client_core::butterbench::Profile::parse(s.strip_prefix("butterbench:")?)
            });
            let drawn = || !shell.chat().transcript.probe_rows(shell.chat().scroller.upcast_ref()).is_empty();
            if let Some(profile) = probe.filter(|_| !churned && !waiting_for_chat && drawn()) {
                churned = true;
                use std::io::Write;
                let path = std::env::var("BAUDE_SCROLL_PROBE").unwrap_or_else(|_| "/tmp/scrollprobe.csv".into());
                let out = Rc::new(RefCell::new(std::io::BufWriter::new(std::fs::File::create(&path).expect("scroll probe file"))));
                let _ = writeln!(out.borrow_mut(), "# butterbench {}\nkind,t_ms,a,b,c,d,e,f", profile.name());
                let secs = profile.seconds();
                let profile = Rc::new(profile);
                let state = Rc::new(Cell::new((None::<i64>, 0.0f64, 0.0f64)));
                // (each frame's phases, for the judge to say where a long one went, timed from its start (before-paint):
                // to the end of its layout (its ticks and GTK's layout: these handlers run after GTK's own), then to the
                // end of its paint (GTK's snapshot and render); a frame with no layout, its layout nothing. None: not
                // known (no clock yet))
                let phases: Rc<Cell<Option<(f64, f64)>>> = Rc::default();
                let mut hooked = Vec::new();
                let clock = shell.chat().scroller.frame_clock();
                if let Some(clock) = &clock {
                    let stamps = Rc::new(Cell::new((std::time::Instant::now(), None::<std::time::Instant>)));
                    let s = Rc::clone(&stamps);
                    hooked.push(clock.connect_before_paint(move |_| s.set((std::time::Instant::now(), None))));
                    let s = Rc::clone(&stamps);
                    hooked.push(clock.connect_layout(move |_| s.set((s.get().0, Some(std::time::Instant::now())))));
                    let (s, p) = (Rc::clone(&stamps), Rc::clone(&phases));
                    hooked.push(clock.connect_paint(move |_| {
                        let (start, laid) = s.get();
                        let ms = |a: std::time::Instant, b: std::time::Instant| b.duration_since(a).as_secs_f64() * 1000.0;
                        let now = std::time::Instant::now();
                        let layout = laid.map_or(0.0, |l| ms(start, l));
                        p.set(Some((layout, ms(start, now) - layout)));
                    }));
                }
                let unhook = Rc::new(RefCell::new(clock.map(|c| (c, hooked))));
                let weak = Rc::downgrade(&shell);
                shell.chat().scroller.add_tick_callback(move |scroller, clock| {
                    let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
                    let now = clock.frame_time();
                    let (first, last_t, input) = state.get();
                    let first = first.unwrap_or(now);
                    let t = (now - first) as f64 / 1000.0;
                    let dt = t - last_t;
                    let adj = scroller.vadjustment();
                    // (the input's step this frame: where the profile's input is now less where it was)
                    let step = profile.position(t / 1000.0) - input;
                    let (start, total) = shell.chat().transcript.probe_window();
                    let mut w = out.borrow_mut();
                    let (layout, paint) = phases.get().map_or((String::new(), String::new()), |(l, p)| (format!("{l:.2}"), format!("{p:.2}")));
                    let _ = writeln!(w, "F,{t:.2},{dt:.2},{input:.2},{:.2},{:.2},{:.2},{start}/{total},{layout},{paint}", adj.value(), adj.upper(), adj.page_size());
                    for (key, y, h) in shell.chat().transcript.probe_rows(scroller.upcast_ref()) {
                        let _ = writeln!(w, "R,{t:.2},{key},{y:.2},{h:.2},,,");
                    }
                    if t >= secs * 1000.0 + 300.0 {
                        let _ = w.flush();
                        if let Some((clock, ids)) = unhook.borrow_mut().take() {
                            for id in ids {
                                clock.disconnect(id);
                            }
                        }
                        eprintln!("scrollprobe done");
                        return glib::ControlFlow::Break;
                    }
                    adj.set_value(adj.value() + step);
                    state.set((Some(first), t, input + step));
                    glib::ControlFlow::Continue
                });
                churn_until = Some(std::time::Instant::now() + Duration::from_secs_f64(secs + 1.5));
            }
            // (a scene's churn:SECONDS: the chat scrolled end to end and back, a step a frame, for that long, this
            // process's RSS said every 5 s: BaudeInternal#646)
            // (rss:SECONDS: only the RSS said, the chat left where it is)
            let still = shell.scene.iter().any(|s| s.starts_with("rss:"));
            if let Some(secs) = shell.scene.iter().find_map(|s| {
                s.strip_prefix("churn:").or_else(|| s.strip_prefix("rss:"))?.parse::<u64>().ok()
            }) && !churned
            {
                churned = true;
                let (adjustment, at, mut said) = (shell.chat().scroller.vadjustment(), std::time::Instant::now(), 0);
                let mut down = false;
                glib::timeout_add_local(Duration::from_millis(16), move || {
                    let step = if still { 0.0 } else { adjustment.page_size() * 0.5 };
                    let next = adjustment.value() + if down { step } else { -step };
                    adjustment.set_value(next);
                    if still {
                    } else if adjustment.value() <= 0.0 || adjustment.value() >= adjustment.upper() - adjustment.page_size() - 1.0 {
                        down = !down;
                    }
                    let elapsed = at.elapsed().as_secs();
                    if elapsed >= said {
                        let rss = std::process::Command::new("ps")
                            .args(["-o", "rss=", "-p", &std::process::id().to_string()])
                            .output()
                            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
                            .unwrap_or_default();
                        // (with GOBJECT_DEBUG=instance-count: how many of each kind of object are alive)
                        let counts: Vec<String> = [
                            "GtkLabel", "GtkBox", "GtkTextView", "GtkTextBuffer", "PangoLayout", "AdwClamp",
                            "BaudeTranscriptItem", "GtkImage", "GtkButton", "GdkTexture", "GtkListItem",
                        ]
                        .iter()
                        .filter_map(|name| {
                            let ty = glib::Type::from_name(*name)?;
                            // SAFETY: a registered type's count, as GObject keeps it.
                            let n = unsafe { glib::gobject_ffi::g_type_get_instance_count(glib::translate::IntoGlib::into_glib(ty)) };
                            Some(format!("{name}={n}"))
                        })
                        .collect();
                        eprintln!("rss {elapsed} {rss} {}", counts.join(" "));
                        said += 5;
                    }
                    if elapsed < secs { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
                });
                churn_until = Some(std::time::Instant::now() + Duration::from_secs(secs + 1));
                return glib::ControlFlow::Continue;
            }
            if churn_until.is_some_and(|until| std::time::Instant::now() < until) {
                return glib::ControlFlow::Continue;
            }
            // (a scene's reflow: the side panel opened and its split dragged across and back a step a frame for 4 s, each
            // frame's time logged: how fast the chat's text wraps again, BaudeInternal#660)
            let reflow = shell.scene.iter().find_map(|s| {
                (s == "reflow").then_some(4.0).or_else(|| s.strip_prefix("reflow:")?.parse::<f64>().ok())
            });
            if let Some(secs) = reflow.filter(|_| !churned) {
                churned = true;
                shell.panel.show_panel(&shell, true, None);
                eprintln!("reflow started");
                let split = shell.panel.frame().split.clone();
                let (at, last, times) = (std::time::Instant::now(), Cell::new(0i64), Rc::new(RefCell::new(Vec::new())));
                let times_out = Rc::clone(&times);
                shell.window.add_tick_callback(move |_, clock| {
                    let now = clock.frame_time();
                    if last.get() > 0 {
                        times.borrow_mut().push((now - last.get()) as f64 / 1000.0);
                    }
                    last.set(now);
                    let t = at.elapsed().as_secs_f64();
                    let width = split.width();
                    // (from 360 px of panel to 640 and back, over and over)
                    let phase = (t * 1.5) % 2.0;
                    let panel = 360.0 + 280.0 * if phase < 1.0 { phase } else { 2.0 - phase };
                    split.set_position(width - panel as i32);
                    if t < secs {
                        return glib::ControlFlow::Continue;
                    }
                    let mut ms = times_out.borrow().clone();
                    ms.sort_by(f64::total_cmp);
                    let pick = |q: f64| ms.get(((ms.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(0.0);
                    eprintln!(
                        "reflow frames {} median {:.1} ms p95 {:.1} ms max {:.1} ms over 16 ms {} over 33 ms {}",
                        ms.len(), pick(0.5), pick(0.95), pick(1.0),
                        ms.iter().filter(|m| **m > 16.7).count(), ms.iter().filter(|m| **m > 33.4).count()
                    );
                    glib::ControlFlow::Break
                });
                churn_until = Some(std::time::Instant::now() + Duration::from_secs_f64(secs + 1.0));
                return glib::ControlFlow::Continue;
            }
            // (a scene's typing / scrolling: a letter typed into the box, or the chat scrolled up 40 px, each frame for 4 s,
            // each frame's time logged)
            let action = shell.scene.iter().find_map(|s| match s.as_str() {
                "typing" | "scrolling" => Some(s.clone()),
                _ => None,
            });
            if let Some(action) = action.filter(|_| !churned) {
                churned = true;
                shell.chat().input.grab_focus();
                let (at, last, times) = (std::time::Instant::now(), Cell::new(0i64), RefCell::new(Vec::new()));
                let weak = Rc::downgrade(&shell);
                shell.window.add_tick_callback(move |_, clock| {
                    let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
                    let now = clock.frame_time();
                    if last.get() > 0 {
                        times.borrow_mut().push((now - last.get()) as f64 / 1000.0);
                    }
                    last.set(now);
                    if action == "typing" {
                        let buffer = shell.chat().input.buffer();
                        buffer.insert_at_cursor(if times.borrow().len() % 9 == 8 { " " } else { "a" });
                    } else {
                        let adj = shell.chat().scroller.vadjustment();
                        adj.set_value((adj.value() - 40.0).max(0.0));
                    }
                    if at.elapsed().as_secs_f64() < 4.0 {
                        return glib::ControlFlow::Continue;
                    }
                    let mut ms = times.borrow().clone();
                    ms.sort_by(f64::total_cmp);
                    let pick = |q: f64| ms.get(((ms.len() as f64 - 1.0) * q) as usize).copied().unwrap_or(0.0);
                    eprintln!(
                        "{action} frames {} median {:.1} ms p95 {:.1} ms max {:.1} ms over 16 ms {} over 33 ms {}",
                        ms.len(), pick(0.5), pick(0.95), pick(1.0),
                        ms.iter().filter(|m| **m > 16.7).count(), ms.iter().filter(|m| **m > 33.4).count()
                    );
                    glib::ControlFlow::Break
                });
                churn_until = Some(std::time::Instant::now() + Duration::from_secs(5));
                return glib::ControlFlow::Continue;
            }
            // (a scene's follow:TEXT: scrolled to the top, TEXT sent, then where the view is against its end every
            // 100 ms for 9 s, scrolled up 300 px by hand at 4 s: it should jump to the end on send, stay at it as the
            // reply streams, and stay where it's put once scrolled up)
            if let Some(text) = shell.scene.iter().find_map(|s| s.strip_prefix("follow:")).filter(|_| !churned) {
                churned = true;
                let adjustment = shell.chat().scroller.vadjustment();
                adjustment.set_value(0.0);
                shell.chat().input.buffer().set_text(text);
                shell.send();
                let (at, mut moved) = (std::time::Instant::now(), false);
                let weak = Rc::downgrade(&shell);
                glib::timeout_add_local(Duration::from_millis(100), move || {
                    let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
                    let adj = shell.chat().scroller.vadjustment();
                    if !moved && at.elapsed() >= Duration::from_secs(4) {
                        moved = true;
                        adj.set_value((adj.value() - 300.0).max(0.0));
                    }
                    eprintln!(
                        "follow {} value {:.0} gap {:.0} upper {:.0} stick {}",
                        at.elapsed().as_millis(),
                        adj.value(),
                        adj.upper() - adj.page_size() - adj.value(),
                        adj.upper(),
                        shell.chat().stick.get()
                    );
                    if at.elapsed() < Duration::from_secs(9) { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
                });
                churn_until = Some(std::time::Instant::now() + Duration::from_secs(10));
                return glib::ControlFlow::Continue;
            }
            // (the Browser page's scenes: its live page settled, or the browser's own window drawn instead)
            let own = shell.scene.iter().any(|s| s == "browser-window");
            let own_terminal = shell.scene.iter().any(|s| s == "terminal-window");
            let frame_scene=shell.scene.iter().any(|s|s=="voice:frame-split");
            if quad_at.is_some_and(|at| at.elapsed()>=Duration::from_secs(12)) && shell.scene.iter().any(|s|s=="voice:quad-activity"){
                crate::frames::preview_activity(&shell);
            }
            if quad_at.is_some_and(|at| at.elapsed() < Duration::from_secs(if quad_step == 0 { 14 } else { 2 })) {
                return glib::ControlFlow::Continue;
            }
            let widget=shell.scene.iter().any(|s|s.starts_with("voice:widget"));
            let browser = own
                .then(crate::side_panel::browser::window_shown)
                .flatten()
                .or_else(||widget.then(||shell.widget_window()).flatten())
                .or_else(||frame_scene.then(crate::frames::snapshot_window).flatten())
                .or_else(|| {
                    #[cfg(not(windows))]
                    return own_terminal.then(crate::terminal::view::out_window).flatten();
                    #[cfg(windows)]
                    None
                });
            if start.elapsed() < Duration::from_secs(45)
                && (((own || own_terminal) && browser.is_none()) || !shell.panel.pages.browser.scene_settled())
            {
                return glib::ControlFlow::Continue;
            }
            let window: gtk::Window = browser
                .clone()
                .unwrap_or_else(|| shell.window.clone().upcast());
            let window = &window;
            #[cfg(target_os="macos")]
            if quad_at.is_some() && shell.scene.iter().any(|s| s=="voice:quad-series") && quad_step < 2 {
                let (suffix, next) = if quad_step == 0 { ("chat.png","quad-browser") } else { ("browser.png","quad-terminal") };
                if emission_gtk::snapshot_window(window.upcast_ref(), &path.with_extension(suffix)).is_none() {
                    result.set(ExitCode::FAILURE);
                }
                crate::frames::snapshot_select(&shell, next);
                quad_step += 1;
                quad_at = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            #[cfg(target_os="macos")]
            if quad_at.is_some() && emission_gtk::snapshot_window(window.upcast_ref(),&path).is_some(){
                window.close();
                app.quit();
                return glib::ControlFlow::Break;
            }
            if std::env::var_os("BAUDE_GRAB_SCREEN").is_some() {
                // (a menu's popover is a surface of its own, not in the window's snapshot: the screen grabbed)
                let size = format!("{}x{}", window.width(), window.height());
                let grabbed = std::process::Command::new("python3")
                    .args(["-c", "import sys; from PIL import ImageGrab; w, h = map(int, sys.argv[2].split('x')); ImageGrab.grab(bbox=(0, 0, w, h)).save(sys.argv[1])"])
                    .arg(&path)
                    .arg(size)
                    .status()
                    .is_ok_and(|s| s.success());
                if !grabbed {
                    result.set(ExitCode::FAILURE);
                }
                window.close();
                app.quit();
                return glib::ControlFlow::Break;
            }
            // (a scene's survey of the cursors the clickable and typeable widgets show: BaudeInternal#639)
            if shell.scene.iter().any(|s| s == "cursors") {
                for (kind, count) in crate::widgets::cursor_survey(window.upcast_ref()) {
                    eprintln!("cursor {kind} {count}");
                }
            }
            let shot = gtk::Snapshot::new();
            if widget {shot.scale(3.,3.)}
            gtk::WidgetPaintable::new(Some(window)).snapshot(
                &shot,
                f64::from(window.width()),
                f64::from(window.height()),
            );
            if browser.is_none() {
                snapshot_popovers(&shell.window, &shot);
            }
            let node = shot.to_node();
            // (a window snapshotted between a layout and its paint has no node yet, as when a scene has just moved the
            // panel's split: the next tick's, once it's drawn)
            if (node.is_none() || window.renderer().is_none())
                && start.elapsed() < Duration::from_secs(40)
            {
                return glib::ControlFlow::Continue;
            }
            let shot_node_some = node.is_some();
            let saved = node.zip(window.renderer()).is_some_and(|(node, renderer)| {
                renderer
                    .render_texture(&node, None)
                    .save_to_png(&path)
                    .is_ok()
            });
            if !saved && start.elapsed() < Duration::from_secs(40) {
                // (the renderer couldn't make it this frame: said, and tried again on the next)
                eprintln!(
                    "baude: render of {} retried (node {shot_node_some})",
                    path.display()
                );
                return glib::ControlFlow::Continue;
            }
            if !saved {
                eprintln!(
                    "Could not render {} (node {}, renderer {}, mapped {}, {}x{})",
                    path.display(),
                    shot_node_some,
                    window.renderer().is_some(),
                    window.is_mapped(),
                    window.width(),
                    window.height()
                );
                result.set(ExitCode::FAILURE);
            }
            shell.window.close();
            app.quit();
            glib::ControlFlow::Break
        });
    }
}

/// The popovers open in window (a menu: a surface of its own, so not in the window's paintable) painted over shot,
/// each under the widget it hangs from (over it if it opens above), centred on it, as GTK places one (--snapshot's).
/// The open popovers (menus) drawn into a window's snapshot where they show: they're surfaces of their own.
pub fn snapshot_popovers(window: &adw::ApplicationWindow, shot: &gtk::Snapshot) {
    let mut stack = vec![window.clone().upcast::<gtk::Widget>()];
    while let Some(widget) = stack.pop() {
        if let Some(pop) = widget.downcast_ref::<gtk::Popover>()
            && pop.is_mapped()
            && let Some(parent) = pop.parent()
            && let Some(at) = parent.compute_bounds(window)
        {
            let (w, h) = (pop.width() as f32, pop.height() as f32);
            // (where it points, if it's told: a spot in a label, as a Signal link's popover is; else its parent's foot)
            let (cx, top, bottom) = match pop.pointing_to() {
                (true, r) => (
                    at.x() + r.x() as f32 + r.width() as f32 / 2.,
                    at.y() + r.y() as f32,
                    at.y() + (r.y() + r.height()) as f32,
                ),
                _ => (at.x() + at.width() / 2., at.y(), at.y() + at.height()),
            };
            let x = (cx - w / 2.).max(0.);
            // (one asked to open above, as the box's @ list is, over it, where there's room)
            let y = if pop.position() == gtk::PositionType::Top && top >= h { top - h } else { bottom };
            shot.save();
            shot.translate(&gtk::graphene::Point::new(x, y));
            gtk::WidgetPaintable::new(Some(pop)).snapshot(shot, f64::from(w), f64::from(h));
            shot.restore();
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
}

/// The chat's subscription picker (windowdrafts.sync_accounts): its choices' labels, a disabled one dimmed in the list
/// (Controls.account_choices says which).
fn account_dropdown(choices: Rc<RefCell<Vec<client_core::account_picker::Choice>>>) -> gtk::DropDown {
    let dropdown = choice_dropdown(&say("subscriptions.account_tip", &[]));
    dropdown.set_visible(false);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        if let Some(item) = item.downcast_ref::<gtk::ListItem>() {
            item.set_child(Some(&gtk::Label::builder().xalign(0.0).build()));
        }
    });
    factory.connect_bind(move |_, item| {
        let Some(item) = item.downcast_ref::<gtk::ListItem>() else { return };
        let (Some(label), Some(text)) = (item.child().and_downcast::<gtk::Label>(), item.item().and_downcast::<gtk::StringObject>()) else {
            return;
        };
        label.set_label(&text.string());
        // (dimmed: its subscription's disabled on its host)
        let dimmed = choices.borrow().get(item.position() as usize).is_some_and(|c| c.dimmed);
        label.set_opacity(if dimmed { 0.5 } else { 1.0 });
    });
    dropdown.set_list_factory(Some(&factory));
    dropdown
}

/// A DropDown over labels, as pickers.ChoiceDropDown: its list centred under it.
fn choice_dropdown(tooltip: &str) -> gtk::DropDown {
    let dropdown = gtk::DropDown::builder()
        .tooltip_text(tooltip)
        .css_classes(["choice"])
        .build();
    if tooltip == say("chat_header.mode_tip", &[]) {
        let strings = gtk::StringList::new(&[]);
        for (_, label) in permission_modes(None) {
            strings.append(&label);
        }
        dropdown.set_model(Some(&strings));
    }
    dropdown
}

fn busy(chat: &Session) -> bool {
    matches!(
        chat.state,
        Some(SessionState::Working | SessionState::Waiting)
    )
}

fn set_send_button(send: &gtk::Button, busy: bool) {
    if busy {
        send.set_icon_name("media-playback-stop-symbolic");
        send.set_tooltip_text(Some(&say("composer.stop", &[])));
        send.add_css_class("destructive-action");
    } else {
        send.set_icon_name("baude-return-symbolic");
        send.set_tooltip_text(Some(&say("composer.send", &[("key", client_core::keys::submit_key().into())])));
        send.remove_css_class("destructive-action");
    }
}

/// ⌘↩ / Ctrl+Enter in the chat's box (client_core::keys): sent at once while the chat's idle; while it's at a turn,
/// decided as it's let go: a tap queues what's written, as ever; held for review::HOLD_MS (the Send button filling as
/// it's held), it jumps the queue and goes now (Shell::jump_queue). Key repeats are let be; never a new line.
fn wire_send_hold(shell: &Rc<Shell>) {
    use gtk::gdk;
    struct Hold {
        at: std::time::Instant,
        tick: glib::SourceId,
        done: bool,
    }
    let held: Rc<RefCell<Option<Hold>>> = Rc::default();
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let enter = |key: gdk::Key| matches!(key, gdk::Key::Return | gdk::Key::KP_Enter);
    {
        let (weak, held) = (Rc::downgrade(shell), Rc::clone(&held));
        keys.connect_key_pressed(move |_, key, _, state| {
            if !client_core::keys::submits(
                enter(key),
                state.contains(gdk::ModifierType::META_MASK),
                state.contains(gdk::ModifierType::CONTROL_MASK),
            ) {
                return glib::Propagation::Proceed;
            }
            let Some(shell) = weak.upgrade() else { return glib::Propagation::Proceed };
            // (a repeat while it's held)
            if held.borrow().is_some() {
                return glib::Propagation::Stop;
            }
            if !shell.is_busy() {
                shell.send();
                return glib::Propagation::Stop;
            }
            let (weak, held_t) = (Rc::downgrade(&shell), Rc::clone(&held));
            let tick = glib::timeout_add_local(Duration::from_millis(16), move || {
                let Some(shell) = weak.upgrade() else { return glib::ControlFlow::Break };
                let mut held = held_t.borrow_mut();
                let Some(hold) = held.as_mut() else { return glib::ControlFlow::Break };
                let fill = (hold.at.elapsed().as_millis() as f32 / client_core::review::HOLD_MS as f32).min(1.);
                send_fill(&shell.chat().send, fill);
                if fill < 1. {
                    return glib::ControlFlow::Continue;
                }
                hold.done = true;
                drop(held);
                send_fill(&shell.chat().send, 0.);
                shell.jump_queue();
                glib::ControlFlow::Break
            });
            *held.borrow_mut() = Some(Hold { at: std::time::Instant::now(), tick, done: false });
            glib::Propagation::Stop
        });
    }
    {
        let (weak, held) = (Rc::downgrade(shell), Rc::clone(&held));
        keys.connect_key_released(move |_, key, _, _| {
            if !enter(key) {
                return;
            }
            let Some(hold) = held.borrow_mut().take() else { return };
            let Some(shell) = weak.upgrade() else { return };
            send_fill(&shell.chat().send, 0.);
            if !hold.done {
                hold.tick.remove();
                // (let go before it filled: queued, as a tap is)
                shell.send();
            }
        });
    }
    shell.chat().input.add_controller(keys);
}

/// The Send button filled from its left by fill (0 to 1) as ⌘↩ is held: the sweep Accept's hold has.
pub(crate) fn send_fill(send: &gtk::Button, fill: f32) {
    thread_local!(static FILL: RefCell<Option<gtk::CssProvider>> = const { RefCell::new(None) });
    FILL.with_borrow_mut(|provider| {
        let provider = provider.get_or_insert_with(|| {
            let p = gtk::CssProvider::new();
            if let Some(display) = gtk::gdk::Display::default() {
                gtk::style_context_add_provider_for_display(&display, &p, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
            }
            p
        });
        if fill <= 0. {
            send.remove_css_class("send-holding");
            provider.load_from_string("");
            return;
        }
        send.add_css_class("send-holding");
        let at = (fill * 100.).round();
        provider.load_from_string(&format!(
            ".composer-actions button.composer-send.send-holding {{ background-image: linear-gradient(to right, alpha(@accent_color, 0.55) {at}%, transparent {at}%); }}"
        ));
    });
}

/// The chat's column: its virtualised conversation ListView, its box, its status line (ChatView.build).
fn chat_pane(voice: Rc<voice::Voice>) -> ChatPane {
    #[allow(non_snake_case)]
    let (COMPOSER_BUTTON, COMPOSER_INSET) = (px("composer.button"), px("composer.inset"));
    let transcript = chat::TranscriptView::new();
    // (not scrolled to what takes the focus: a click in a reply would move the conversation)
    let queued = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .css_classes(["queued-turns"])
        .build();
    let conversation = column(0);
    conversation.append(&transcript.list);
    // (what's said at its end till something's sent to it: cut short by a restart, when it resumes: baudewindow)
    let end_lines = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(px("gap.chat-h"))
        .margin_end(px("gap.chat-h"))
        .build();
    // (in the chat's column, as its rows are)
    // (and under them the chat's sign-in card, when there's one: chatinput.LoginCard)
    let login_card = crate::chat_login::LoginCard::new();
    let ends = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    let unplaced = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
    ends.append(&unplaced);
    ends.append(&end_lines);
    login_card.root.set_margin_start(px("gap.chat-h"));
    login_card.root.set_margin_end(px("gap.chat-h"));
    ends.append(&login_card.root);
    let (most, tighten) = chat::clamp_sizes(false);
    let ends_clamp = adw::Clamp::builder().child(&ends).maximum_size(most).tightening_threshold(tighten).build();
    conversation.append(&ends_clamp);
    conversation.append(&queued);
    let voice_ui = voice::VoiceUi::new();

    // (a selection across the chat's paragraphs shaded over it: chat_select)
    let marks = gtk::DrawingArea::builder().can_target(false).build();
    let over = gtk::Overlay::builder().child(&conversation).build();
    over.add_overlay(&marks);
    over.set_measure_overlay(&marks, false);
    let viewport = gtk::Viewport::builder()
        .child(&over)
        .scroll_to_focus(false)
        .build();
    // (as narrow as the pane's split to: a row wider than that (a bubble's buttons) cut at the edge, not holding it)
    let scroller = gtk::ScrolledWindow::builder()
        .child(&viewport)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::External)
        .build();
    transcript.attach_scroller(&scroller);
    crate::chat_select::attach(&scroller, conversation.upcast_ref(), &marks);
    // (Bookmark… on a selection's right-click, in a Bot's chat: crate::bookmarks)
    crate::bookmarks::offer(&scroller, "win.bookmark", || {
        if let Some(shell) = active_shell()
            && let Some(action) = shell.window.lookup_action("bookmark").and_downcast::<gio::SimpleAction>()
        {
            action.set_enabled(crate::bookmarks::has_keeper(&shell));
        }
    });
    let stick = Rc::new(Cell::new(true));
    // (kept at the end as it grows once read all the way down, left where it's scrolled up to: crate::follow)
    let follow = crate::follow::FollowEnd::new(&scroller, Rc::clone(&stick));
    let adjustment = scroller.vadjustment();
    adjustment.connect_page_size_notify({
        let transcript_root = transcript.list.clone();
        move |adj| {
            if adj.page_size() > 0.0 {
                chat::set_code_max_height(
                    transcript_root.upcast_ref(),
                    adj.page_size() * 2.0 / 3.0,
                );
            }
        }
    });
    let root = column(0);
    let find = crate::find::FindBar::new();
    root.append(&crate::widgets::shrinkable(&find.bar));
    // (the conversation under a skin's greeting while it's empty: themeskin.dress_window)
    let greeting = crate::skin::Greeting::new();
    let over_chat = gtk::Overlay::builder().child(&scroller).vexpand(true).build();
    over_chat.add_overlay(&greeting.root);
    root.append(&over_chat);

    // the box (composerview.Composer)
    let input = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(COMPOSER_PAD)
        .bottom_margin(COMPOSER_PAD)
        .left_margin(COMPOSER_PAD)
        .right_margin(COMPOSER_INSET + 2 * COMPOSER_BUTTON + 4 + COMPOSER_PAD)
        .accepts_tab(false)
        .css_classes(["zoomable"])
        .build();
    crate::markdown_input::dress(&input);
    let input_scroll = gtk::ScrolledWindow::builder()
        .min_content_height(COMPOSER_BUTTON + 2 * COMPOSER_INSET)
        .max_content_height(220)
        .propagate_natural_height(true)
        .hexpand(true)
        .child(&input)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::External)
        .build();
    // (the box grows a line after its text has scrolled for it, and GTK leaves its page the line it was: once it's
    // grown to hold all its text, scrolled back to its top, or what it now has room for stays cut off at its top, a
    // gap under it, BaudeInternal#639; looked at for a few frames after each change, not every frame)
    input.buffer().connect_changed({
        let input = input.clone();
        move |_| {
            let frames = std::cell::Cell::new(0);
            input.add_tick_callback(move |input, _| {
                if let Some(adj) = input.vadjustment()
                    && f64::from(input.height()) >= adj.upper()
                    && adj.value() > 0.0
                {
                    adj.set_value(0.0);
                }
                frames.set(frames.get() + 1);
                if frames.get() < 4 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
            });
        }
    });
    let head = column(0);
    head.add_css_class("composer-head");
    let body = column(0);
    body.append(&head);
    body.append(&input_scroll);
    let composer = gtk::Overlay::builder()
        .child(&body)
        .hexpand(true)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card", "composer-box"])
        .build();
    let actions = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(COMPOSER_INSET)
        .margin_bottom(COMPOSER_INSET)
        .css_classes(["composer-actions"])
        .build();
    let attach = gtk::Button::builder()
        .icon_name("list-add-symbolic")
        .tooltip_text(say("attachments.attach_tip", &[]))
        .css_classes(["flat"])
        .build();
    let send = gtk::Button::builder()
        .css_classes(["composer-send"])
        .build();
    set_send_button(&send, false);
    actions.append(&attach);
    let work_mic = gtk::Button::builder().visible(false)
        .icon_name("audio-input-microphone-symbolic")
        .css_classes(["composer-send", "voice-idle"]).build();
    // Reserve room for the visible overlay buttons on the final line.
    let weak_input = input.downgrade();
    work_mic.connect_visible_notify(move |mic| {
        if let Some(input) = weak_input.upgrade() {
            let count = if mic.get_visible() { 3 } else { 2 };
            input.set_right_margin(COMPOSER_INSET + COMPOSER_PAD + count * COMPOSER_BUTTON + (count - 1) * 4);
        }
    });
    actions.append(&voice_ui.hold.root);
    actions.append(&work_mic);
    actions.append(&send);
    composer.add_overlay(&voice_ui.bubble);
    // (the box as tall as what's being said, wrapped)
    composer.set_measure_overlay(&voice_ui.bubble, true);
    composer.add_overlay(&actions);
    let composer_column = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(6)
        .margin_start(12)
        .margin_end(12)
        .margin_bottom(6)
        .build();
    let attached = crate::attachments::strip();
    composer_column.append(&attached);
    // (the conversation more than its model's window holds: said over the box, in plain grey, its send off:
    // chatparts.Exhausted)
    let exhausted = gtk::Label::builder()
        .label(say("context_usage.exhausted", &[]))
        .xalign(0.0)
        .wrap(true)
        .max_width_chars(1)
        .hexpand(true)
        .margin_start(10)
        .margin_end(10)
        .visible(false)
        .css_classes(["dim-label"])
        .build();
    composer_column.append(&exhausted);
    // (replying to an ask of the chat's: its sign, its subject, × to let it go: what's sent goes to it)
    let reply_bar = gtk::Box::builder().spacing(6).visible(false).css_classes(["reply-bar"]).build();
    reply_bar.append(&gtk::Image::from_icon_name("mail-reply-sender-symbolic"));
    reply_bar.append(&gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["reply-subject", "caption"]).build());
    reply_bar.append(&gtk::Button::builder().icon_name("window-close-symbolic").tooltip_text(say("inbox.reply_off", &[])).css_classes(["flat", "circular", "reply-off"]).build());
    composer_column.append(&reply_bar);
    composer_column.append(&voice_ui.away);
    composer_column.append(&composer);
    root.append(&composer_column);

    // the status line
    let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    statusbar.add_css_class("statusbar");
    let dots = gtk::Label::builder().xalign(0.0).visible(false).build();
    let host = gtk::Label::builder()
        .label(say("senders.local", &[]))
        .valign(gtk::Align::Center)
        .css_classes(["host-tag", "chat-host", "mono"])
        .build();
    let status = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    let folder = gtk::Button::builder()
        .child(&status)
        .halign(gtk::Align::Start)
        .hexpand(true)
        .tooltip_text(say("sidebar.open_folder_tip", &[]))
        .css_classes(["flat", "chat-folder"])
        .build();
    folder.set_cursor_from_name(Some("pointer"));
    let tasks_label = gtk::Label::builder()
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .xalign(0.0)
        .build();
    let tasks = gtk::Button::builder()
        .visible(false)
        .tooltip_text(say("status_bar.tasks", &[]))
        .child(&tasks_label)
        .css_classes(["flat", "tasks-indicator"])
        .build();
    let cost = gtk::Label::builder()
        .xalign(1.0)
        .tooltip_text(say("status_bar.cost_tip", &[]))
        .build();
    let (context_box, context_bar, context_count) = context_meter();
    for widget in [
        dots.upcast_ref::<gtk::Widget>(),
        host.upcast_ref(),
        folder.upcast_ref(),
        voice_ui.connection.upcast_ref(),
        tasks.upcast_ref(),
        cost.upcast_ref(),
        context_box.upcast_ref(),
    ] {
        statusbar.append(widget);
    }
    root.append(&crate::widgets::shrinkable(&statusbar));
    ChatPane {
        voice,
        voice_ui,
        root,
        end_lines,
        unplaced,
        ends_clamp,
        login_card,
        end_drawn: RefCell::default(),
        continuing: RefCell::default(),
        exhausted,
        reply_bar,
        replying: RefCell::default(),
        queued,
        queued_for: RefCell::default(),
        reverting: RefCell::default(),
        composer,
        greeting,
        transcript,
        scroller,
        input,
        send,
        work_mic,
        attach,
        attached,
        status,
        folder,
        host,
        cost,
        context_bar,
        context_count,
        stick,
        follow,
        dots,
        tasks,
        tasks_label,
        find,
    }
}

/// widget made the inside of the window: the box the work's read and written in, set into the frame (widgets.inside).
pub fn inside(widget: &impl IsA<gtk::Widget>, under_bar: bool) -> gtk::Widget {
    let widget = widget.upcast_ref::<gtk::Widget>();
    widget.add_css_class("baude-inside");
    if under_bar {
        widget.add_css_class("baude-under-bar");
    }
    widget.set_overflow(gtk::Overflow::Hidden);
    let gap = px("gap.inside");
    widget.set_margin_start(gap);
    widget.set_margin_end(gap);
    widget.set_margin_bottom(gap);
    widget.clone()
}

/// Baude's icons, where the icon theme looks for them (widgets.ensure_icons).
/// Where Baude's icons are: an icons folder beside the binary (a copied build's), else the checkout's schema/icons
/// (a dev run's, from cargo).
pub fn icons_folder() -> PathBuf {
    let beside = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.canonicalize().ok())
        .and_then(|exe| Some(exe.parent()?.join("icons")));
    beside
        .filter(|folder| folder.join("baude").is_dir())
        .unwrap_or_else(|| Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/icons"))
}

fn ensure_icons() {
    let Some(display) = gdk::Display::default() else {
        return;
    };
    let theme = gtk::IconTheme::for_display(&display);
    let icons = icons_folder();
    for folder in ["baude", "kube", "adwaita", "models"] {
        theme.add_search_path(icons.join(folder));
    }
}

pub fn clicked(button: &gtk::Button, shell: &Rc<Shell>, action: impl Fn(&Rc<Shell>) + 'static) {
    let weak = Rc::downgrade(shell);
    button.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            survive(&shell, || action(&shell));
        }
    });
}

/// What a button does, run so that a bug in it (a panic) is said and logged rather than taking the app down: a panic
/// in a GTK callback can't unwind into C, so it aborts the whole app (BaudeInternal#663).
pub fn survive(shell: &Rc<Shell>, action: impl FnOnce()) {
    if let Err(panic) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(action)) {
        let why = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_owned())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "a bug".into());
        eprintln!("baude: a click failed: {why}");
        let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            shell.failed(format!("That didn't work (a bug): {why}"));
        }));
    }
}

/// A file's bytes from start to end (its end: None), read without the rest, and the file's size.
fn read_from(path: &std::path::Path, start: u64, end: Option<u64>) -> std::io::Result<(Vec<u8>, u64)> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let end = end.unwrap_or(size).min(size);
    file.seek(SeekFrom::Start(start.min(end)))?;
    let mut bytes = Vec::with_capacity((end - start.min(end)) as usize);
    file.take(end - start.min(end)).read_to_end(&mut bytes)?;
    Ok((bytes, size))
}

/// The context meter (chatparts.ContextMeter): a bar in the accent, how much of the window's used over it; a chat's
/// status bar's and Meta's.
pub(crate) fn context_meter() -> (gtk::Box, gtk::LevelBar, gtk::Label) {
    let context_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let context_bar = gtk::LevelBar::builder()
        .min_value(0.0)
        .max_value(1.0)
        .valign(gtk::Align::Center)
        .width_request(110)
        .css_classes(["context-meter"])
        .build();
    // (the context bar's levels, every one the accent: chatparts.meter_levels)
    for name in ["low", "high", "full"] {
        context_bar.remove_offset_value(Some(name));
    }
    for (name, at) in [("ctx-low", 0.6), ("ctx-mid", 0.85), ("ctx-high", 1.0)] {
        context_bar.add_offset_value(name, at);
    }
    let context_count = gtk::Label::builder()
        .label(say("context_usage.nothing", &[]))
        .css_classes(["context-count"])
        .build();
    let attrs = gtk::pango::AttrList::new();
    attrs.insert(gtk::pango::AttrFloat::new_scale(0.8));
    context_count.set_attributes(Some(&attrs));
    let meter = gtk::Overlay::builder()
        .child(&context_bar)
        .tooltip_text(say("context_usage.tooltip", &[]))
        .build();
    meter.add_overlay(&context_count);
    context_box.append(&meter);
    (context_box, context_bar, context_count)
}

/// Settings' Restart on binary change: the app's own program file looked at every 2 s, and once a new build has replaced
/// it and settled, the app restarts onto it the way ☰ → Restart Baude does (dialogs::restart_app: the window, its chat
/// and drafts put back), while the setting's on.
/// One timer for the whole app (a second window doesn't start another): it restarts from the window in use.
fn watch_rebuilds(_first: &Rc<Shell>) {
    thread_local! {
        static WATCHING: Cell<bool> = const { Cell::new(false) };
    }
    if WATCHING.replace(true) {
        return;
    }
    let rebuilt = RefCell::new(client_core::restart::Rebuilt::new(client_core::restart::program_stamp()));
    glib::timeout_add_local(Duration::from_secs(2), move || {
        let Some(shell) = active_shell() else {
            return glib::ControlFlow::Continue;
        };
        let now = client_core::restart::program_stamp();
        // (not under a dialog the person has open: looked at again on the next tick once it's closed)
        if shell.window.visible_dialog().is_some() {
            return glib::ControlFlow::Continue;
        }
        if rebuilt.borrow_mut().seen(now) && shell.settings.current().restart_on_rebuild == Some(true) {
            crate::dialogs::restart_app(&shell);
            // (still here: it failed, said in a toast; not tried again for this build)
            rebuilt.borrow_mut().gave_up(now);
        }
        glib::ControlFlow::Continue
    });
}
