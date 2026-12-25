//! The Baude window: its state, what it does, and the network it shows. Drawing is in view.rs; a theme's skin in
//! skin.rs.

#[allow(unused_imports)]
use frontend_gpui::resources::{ResCore as _, databases::DatabasesOps as _, docker::DockerOps as _, kube::KubeOps as _, kube_home::KubeHomeOps as _};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use baude_theme::Theme;
use client_core::app_list::LauncherCommand;
use client_core::{
    chat::{ChatOptions, ChatSetting},
    connection::Identity,
    desktop::{self, SidebarGroup},
    history::ChatHistory,
    host_filter,
    models::ModelChoices,
    network::{Network, NetworkOptions},
    state::{HostItem, LinkState, ViewState},
    wire::types::{Session, SessionState},
};
use gpui::{
    App, AppContext, Bounds, Context, Entity, ListAlignment, ListState,
    PathPromptOptions, SharedString, Window, WindowBounds, WindowDecorations, WindowOptions, point,
    px, size,
};
use gpui_kit::{
    ActiveTheme, Root, ThemeMode, TitleBar,
    input::{InputEvent, InputState},
};

use crate::assets::Assets;
use client_core::copy::say;
use client_core::outbox::To;

mod account_menu;
mod agent_pane;
mod app_dialogs;
mod app_update;
mod area;
#[cfg(feature = "snapshot")]
mod attach_scene;
mod attachments;
mod resources_host;
mod bookmarks;
mod chat_line;
mod chat_login;
mod chat_select;
mod copied_text;
mod revert;
mod desktop_tell;
mod fade_text;
mod find;
mod host_draft;
mod host_list;
mod host_folder;
mod inbox;
mod jump;
mod task_field;
mod lightbox;
mod linked_media;
mod main_tabs;
pub(crate) mod docs_pane;
mod host_pages;
mod main_menu;
mod fixes_page;
mod terminal_view;
mod meta_page;
mod meta_forms;
mod frames;
mod model_palette;
#[cfg(feature = "snapshot")]
mod new_host_scene;
#[cfg(feature = "snapshot")]
mod names_scene;
#[cfg(feature = "snapshot")]
mod stream_scene;
#[cfg(feature = "snapshot")]
mod dictation_restart_scene;
mod unfinished;
#[cfg(feature = "snapshot")]
mod unfinished_scene;
#[cfg(feature = "snapshot")]
mod update_start_scene;
#[cfg(feature = "snapshot")]
mod notes_scene;
mod permission_mode;
mod markdown_input;
mod md_links;
mod prefs_kit;
#[cfg(feature = "snapshot")]
mod lost_answer_scene;
mod outgoing;
mod palette;
use frontend_gpui::app_window;
use frontend_gpui::resources;
mod row_menu;
mod scene;
mod session_list;
mod cycle_probe;
mod bar_probe;
mod switch_probe;
mod panels_scene;
#[cfg(any(test, feature = "snapshot"))]
mod disclosure_probe;
mod scroll_probe;
mod showing;
mod settings_view;
mod side_panel;
pub(crate) use frontend_gpui::sidebar_tree;
mod tool_cards;
mod transcript_search;
use frontend_gpui::skin;
mod view;
mod voice;
mod voice_widget;
mod wells;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Model,
    /// The chat's subscription (account_menu.rs).
    Account,
    Provider,
    Effort,
    Mode,
    Host,
    Hosts,
    Groups,
    Health,
    Main,
}

/// What the main area shows in the chat's place, beside the Inbox: Meta's page or the Shared docs', their sidebar row
/// lit while it's theirs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Aside {
    Meta,
    Shared,
}

#[derive(Default)]
struct Launch {
    launcher: Option<LauncherCommand>,
    theme: Option<PathBuf>,
    mode: Option<ThemeMode>,
    chat: Option<String>,
    cwd: Option<String>,
    panel: bool,
    /// The side panel page shown at launch (Page::key), the panel open.
    page: Option<client_core::side_panel::Page>,
    /// What the scenes ask of the side panel's pages.
    scene: Vec<String>,
    size: Option<(f32, f32)>,
    /// Drawn once it's settled into this PNG, then quit (the snapshot feature: gpui's own frame read back, no
    /// screen capture needed).
    snapshot: Option<PathBuf>,
    /// A dialog, page or menu opened once the window's ready (scenes): settings[:page], changelog, mesh, menu…
    open: Option<String>,
    /// A view moved out of another window (Move out): its kind (docker, kubernetes) and host, over this one.
    view_out: Option<(resources::ResourceWindow, String)>,
    /// A restart's panes, opened again once their chats are listed.
    layout: Option<client_core::panes::LayoutSpec>,
    /// A restart's Inbox: its page shown, its asks' tabs put back (inbox.rs put_inbox).
    inbox: Option<client_core::restart::InboxState>,
    /// A restart's dictation, begun again once its chat's box is back (voice_restart.rs).
    dictation: Option<client_core::restart::DictationState>,
    /// What a restart found written or picked in it and not sent (unfinished.rs).
    unfinished: client_core::restart::Unfinished,
    /// What was written in its new session as it restarted.
    new_session: Option<String>,
}

impl Launch {
    fn parse() -> Result<Self, Box<dyn std::error::Error>> {
        let mut result = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
            match arg.as_str() {
                flag if LauncherCommand::consume(flag, &mut result.launcher)? => {}
                "-h" | "--help" => {
                    println!("Baude\n\nbaude [--session ID] [--cwd DIR] [--theme PKG] [--light | --dark]\n      baude --install | --uninstall\n\n{}", LauncherCommand::help());
                    std::process::exit(0);
                }
                "--theme" => result.theme = Some(value("--theme")?.into()),
                "--light" => result.mode = Some(ThemeMode::Light),
                "--dark" => result.mode = Some(ThemeMode::Dark),
                "--chat" => result.chat = Some(value("--chat")?),
                // (as GTK's takes it: ButterBench's run.sh)
                "--session" => result.chat = Some(value("--session")?),
                "--cwd" => result.cwd = Some(value("--cwd")?),
                "--panel" => result.panel = true,
                "--page" => {
                    let key = value("--page")?;
                    result.page = Some(
                        client_core::side_panel::Page::from_key(&key)
                            .ok_or_else(|| format!("no side panel page {key}"))?,
                    );
                    result.panel = true;
                }
                "--scene" => result.scene.push(value("--scene")?),
                "--open" => result.open = Some(value("--open")?),
                "--snapshot" => result.snapshot = Some(frontend_gpui::snapshot::to(value("--snapshot")?)?),
                "--size" => {
                    let text = value("--size")?;
                    let (w, h) = text.split_once('x').ok_or("--size is WIDTHxHEIGHT")?;
                    result.size = Some((w.parse()?, h.parse()?));
                }
                other => return Err(format!("unknown argument {other}").into()),
            }
        }
        Ok(result)
    }
}

/// The app quitting: once it's done all it does as it goes, its process ends there, its libraries not taken down first.
/// The speech recogniser's threads may still be at work or letting go of their models (a dictation going, or just
/// over), and crash once its library's own statics are gone (BaudeInternal#796). Asked for only now, as what's asked
/// for last goes first, before those statics.
fn leave_at_exit() {
    // SAFETY: the C library's, on every system.
    unsafe extern "C" {
        fn atexit(run: extern "C" fn()) -> std::ffi::c_int;
        safe fn _exit(status: std::ffi::c_int) -> !;
    }
    extern "C" fn leave() {
        _exit(0)
    }
    // SAFETY: a function that's there as long as the process.
    unsafe { atexit(leave) };
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    // (every panic logged and told to the host's telemetry, a task's the app goes on without too: crash.rs)
    client_core::crash::install("baude");
    let launch = Launch::parse()?;
    if let Some(command) = launch.launcher {
        command.run()?;
        return Ok(());
    }
    // (a newer version put in place while this one was closed: that one opened, not a shot's or a scene's)
    if launch.snapshot.is_none() && launch.scene.is_empty() {
        client_core::app_start::onto_newer();
    }
    // (the commands in ~/.local/bin written again from this app's programs as it starts: Emission and the others
    // always found, never said not to be installed; a new version's once it's confirmed: app_start.rs)
    std::thread::spawn(|| {
        if client_core::app_start::unconfirmed(client_core::app_update::App::Gpui) {
            return;
        }
        if let Err(e) = client_core::app_list::refresh_bins() {
            eprintln!("baude: the commands in ~/.local/bin weren't written: {e}");
        }
    });
    // (text drawn as GTK's is: not thickened)
    frontend_gpui::fonts::plain_glyphs();
    let package = frontend_gpui::theme::load(launch.theme.as_deref())?;
    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()?,
    );
    let network = {
        let _guard = runtime.enter();
        Network::start(NetworkOptions {
            identity: Identity::default(),
            ..Default::default()
        })?
    };
    gpui_platform::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            if cfg!(windows) {
                frontend_gpui::notices::identify(&frontend_gpui::notices::BAUDE, cx);
            }
            gpui_kit::init(cx);
            gpui_kit::motion::follow(cx);
            frontend_gpui::picture::init(cx);
            cx.on_app_quit(|_| {
                leave_at_exit();
                async {}
            })
            .detach();
            // (images from the web fetched: without a client every one's an error, and nothing's drawn)
            cx.set_http_client(frontend_gpui::http::Client::new());
            gpui_kit::text::set_web_image_filter(client_core::links::web_image_ok);
            // (a file on this machine only if it's an Inbox ask's kept picture, whoever's text names it, as GTK's)
            gpui_kit::text::set_local_image_filter(client_core::inboxask::is_kept_picture);
            main_menu::bind_keys(cx);
            frontend_gpui::chat_find::bind_keys(cx);
            let mode = launch.mode.unwrap_or_else(|| cx.theme().mode);
            if let Err(error) = frontend_gpui::theme::apply_with_code_font(&package, mode, None, cx) {
                eprintln!("baude: the theme {}: {error}", package.name);
            }
            let (width, height) = launch.size.unwrap_or((1250., 760.));
            // (at the screen's corner only for a snapshot; a size given otherwise (a restart's) centred, as a window opens)
            let bounds = match launch.size.filter(|_| launch.snapshot.is_some()) {
                Some(_) => Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(width), px(height)),
                },
                None => Bounds::centered(None, size(px(width), px(height)), cx),
            };
            let snapshot = launch.snapshot.clone();
            // (wait:MS, as GTK's scene: the snapshot taken that much later than the window's settled)
            let wait = launch.scene.iter().find_map(|s| s.strip_prefix("wait:")?.parse::<u64>().ok()).unwrap_or(0);
            // (a ButterBench probe runs on the window's own frames and quits when it's done: its snapshot isn't taken)
            let probing = launch.scene.iter().any(|s| client_core::butterbench::Profile::from_scene(s).is_some())
                || cycle_probe::rest(&launch.scene).is_some()
                || bar_probe::step(&launch.scene).is_some()
                || switch_probe::rounds(&launch.scene).is_some();
            let snapshot = snapshot.filter(|_| !probing);

            let frame_scene = launch.scene.iter().any(|s| s == "voice:frame-meta" || s == "voice:frame-keys" || s == "voice:frame-links" || s == "voice:enter-sends:frame" || s == "voice:send-on:frame" || s == "voice:send-on:viewer:frame" || s == "select-edge:frame" || s == "copy-tools:frame" || s == "voice:click-media:frame" || s == "copy-tags:frame");
            let browser_window = launch.scene.iter().any(|s| s == "browser-window");
            // (resize:WxH: the window made that size just before the shot's last frame, for what has to follow a
            // resize (P543's glow); not settled first, so what lags a frame behind shows)
            let resize = launch.scene.iter().find_map(|s| {
                let (w, h) = s.strip_prefix("resize:")?.split_once('x')?;
                Some(gpui::size(gpui::px(w.parse().ok()?), gpui::px(h.parse().ok()?)))
            });
            let frames_asked = launch.scene.iter().find_map(|s| {
                let mut n = s.strip_prefix("frames:")?.split(':');
                let count = n.next()?.parse().ok()?;
                Some((count, point(px(n.next()?.parse().ok()?), px(n.next()?.parse().ok()?))))
            });
            let (first, others) = if snapshot.is_none() || client_core::restart::restarting() { app_dialogs::take_restored() } else { (None, Vec::new()) };
            let first_kept = first.clone();
            let mut launch = launch;
            if let Some(first) = first {
                launch.layout = first.layout();
                launch.inbox = first.inbox;
                launch.dictation = first.dictation;
                launch.unfinished = first.unfinished;
                launch.new_session = first.new_session;
            }
            let (theme_path, asked_mode) = (launch.theme.clone(), launch.mode);
            let (more_runtime, more_network) = (runtime.clone(), network.clone());
            // (a restart's first window where it was, maximized if it was: BaudeInternal#708)
            let first_bounds = match &first_kept {
                Some(kept) => app_window::restored(&kept.place, bounds, cx),
                None => WindowBounds::Windowed(bounds),
            };
            app_update::keep_at_quit(cx);
            let opening = open_shell(launch, package, runtime, network, first_bounds, cx);
            // (after a restart: the windows it had besides the first, each with its chat, folder, size and panel;
            // opened after the first, so it's still the one that answers Meta's tools)
            for (n, other) in others.into_iter().enumerate() {
                let Ok(package) = frontend_gpui::theme::load(theme_path.as_deref()) else { continue };
                let (w, h) = other.place.size.map_or((width, height), |(w, h)| (w as f32, h as f32));
                let step = px(28. * (n + 1) as f32);
                let mut bounds = Bounds::centered(None, size(px(w), px(h)), cx);
                bounds.origin = bounds.origin + point(step, step);
                let launch = Launch {
                    chat: other.session.clone(),
                    cwd: Some(other.cwd.clone()).filter(|c| !c.is_empty()),
                    panel: other.panel,
                    layout: other.layout(),
                    inbox: other.inbox.clone(),
                    dictation: other.dictation.clone(),
                    unfinished: other.unfinished.clone(),
                    new_session: other.new_session.clone(),
                    mode: asked_mode,
                    ..Launch::default()
                };
                let bounds = app_window::restored(&other.place, bounds, cx);
                open_shell(launch, package, more_runtime.clone(), more_network.clone(), bounds, cx).detach();
            }
            // (the magnifying glass over pictures that open large, as GTK's shows: gpui_kit::text::PICTURE_CURSOR)
            client_core::macos_cursor::glass_for_vertical_ibeam();
            match snapshot {
                Some(path) => snapshot_once_settled(opening, path, wait, frame_scene, browser_window, resize, frames_asked, cx),
                // (brought to the front once its window's there, as an app is: activated before, macOS let it be
                // put behind the window it was started from)
                None => cx
                    .spawn(async move |cx| match opening.await {
                        Ok(window) => cx.update(|cx| {
                            app_update::watch_start(cx);
                            if scene_restarts() {
                                return;
                            }
                            cx.activate(true);
                            let _ = window.update(cx, |_, window, _| window.activate_window());
                            client_core::dock::bring_to_front();
                        }),
                        Err(error) => {
                            eprintln!("baude: the window: {error}");
                            // (a new version that can't open one: ended, so the one before comes back)
                            if client_core::app_start::unconfirmed(client_core::app_update::App::Gpui) {
                                std::process::exit(1);
                            }
                        }
                    })
                    .detach(),
            }
        });
    Ok(())
}

/// --snapshot: the window drawn into path once it's settled (its ready file written: its chat shown, a scene's
/// dialog opened and its hosts answered; at most a minute), then the app quits. Its own frame read back
/// (snapshot::image).
fn snapshot_once_settled(
    opening: gpui::Task<gpui::Result<gpui::WindowHandle<Root>>>,
    path: PathBuf,
    wait: u64,
    frame_scene: bool,
    browser_window: bool,
    resize: Option<gpui::Size<gpui::Pixels>>,
    frames_asked: Option<(usize, gpui::Point<gpui::Pixels>)>,
    cx: &mut App,
) {
    #[cfg(not(feature = "snapshot"))]
    let _ = frames_asked;
    let ready = path.with_extension("ready");
    let _ = std::fs::remove_file(&ready);
    cx.spawn(async move |cx| {
        let window = match opening.await {
            Ok(window) => window,
            Err(error) => {
                eprintln!("baude: the window: {error}");
                return cx.update(|cx| cx.quit());
            }
        };
        // (frames drawn here, a few a second: macOS stops drawing a window that's covered, and what the app does
        // once a frame's drawn, its scene opened, would wait on that)
        // (through the window, not its root view: drawing renders the root, which an update of it would hold)
        let any: gpui::AnyWindowHandle = window.into();
        let draw = |cx: &mut gpui::AsyncApp| {
            let _ = cx.update_window(any, |_, window, cx| window.draw(cx).clear(cx));
        };
        for _ in 0..240 {
            draw(cx);
            if ready.exists() {
                break;
            }
            cx.background_executor()
                .timer(Duration::from_millis(250))
                .await;
        }
        let _ = std::fs::remove_file(&ready);
        eprintln!("baude: settled");
        // (wait:MS longer, drawn meanwhile, for what comes after the window's settled (another head's draft))
        let until = std::time::Instant::now() + Duration::from_millis(wait);
        while std::time::Instant::now() < until || frontend_gpui::snapshot::Undone::any() {
            draw(cx);
            cx.background_executor().timer(Duration::from_millis(250)).await;
        }
        // (a frame more, for what the last change asked to be drawn)
        cx.background_executor()
            .timer(Duration::from_millis(500))
            .await;
        if let Some(size) = resize {
            let _ = cx.update_window(any, |_, window, _| window.resize(size));
            cx.background_executor().timer(Duration::from_millis(100)).await;
        }
        #[cfg(feature = "snapshot")]
        let _ = cx.update_window(any, |_, window, cx| row_menu::snapshot_drag(window, cx));
        frontend_gpui::snapshot::pointer(any, cx).await;
        draw(cx);
        let any = if frame_scene { cx.update(|cx| frames::snapshot_frame(cx)).unwrap_or(any) } else { any };
        // (the browser-window scene: the Bot's browser's own window, the other one, is the shot)
        let any = if browser_window {
            let main = any.window_id();
            cx.update(|cx| cx.windows().into_iter().find(|w| w.window_id() != main)).unwrap_or(any)
        } else {
            any
        };
        // (BAUDE_SNAPSHOT_RENDER=1: gpui's own frame, not the screen's copy of the window, which is blank without the
        // screen recording permission (a shell, an agent))
        #[cfg(target_os="macos")]
        if std::env::var_os("BAUDE_SNAPSHOT_RENDER").is_none() && cx.update_window(any,|_,window,_|capture_native(window,&path)).ok().flatten().is_some(){
            return cx.update(|cx|cx.quit());
        }
        #[cfg(feature = "snapshot")]
        if let Some(asked) = frames_asked {
            let _ = cx.update_window(any, |_, window, cx| time_frames(asked, window, cx));
        }
        #[cfg(feature = "snapshot")]
        disclosure_probe::measure(any, &path, cx).await;
        #[cfg(feature = "snapshot")]
        frontend_gpui::snapshot::presented(cx.background_executor()).await;
        let drawn = cx.update_window(any, |_, window, _| frontend_gpui::snapshot::image(window));
        match drawn {
            Ok(Ok(image)) => {
                if let Err(error) = image.save(&path) {
                    eprintln!("baude: {}: {error}", path.display());
                }
            }
            Ok(Err(error)) => eprintln!("baude: the snapshot: {error}"),
            Err(error) => eprintln!("baude: the window went: {error}"),
        }
        cx.update(|cx| cx.quit());
    })
    .detach();
}

/// frames:N:X:Y (a scene): N frames drawn with the wheel turning over the window's X, Y, each timed; what they took is
/// said on stdout, for a page's cost to be compared before and after a change.
#[cfg(feature = "snapshot")]
fn time_frames((count, at): (usize, gpui::Point<gpui::Pixels>), window: &mut Window, cx: &mut App) {
    let mut took: Vec<f64> = (0..count.max(1))
        .map(|n| {
            // (down for the first half, then up again)
            let by = if n < count / 2 { -90. } else { 90. };
            window.dispatch_event(
                gpui::PlatformInput::Scroll(gpui::ScrollEvent {
                    position: at,
                    delta: gpui::ScrollDelta::Pixels(point(px(0.), px(by))),
                    ..Default::default()
                }),
                cx,
            );
            window.refresh();
            let start = std::time::Instant::now();
            window.draw(cx).clear(cx);
            start.elapsed().as_secs_f64() * 1000.
        })
        .collect();
    took.sort_by(f64::total_cmp);
    let part = |p: f64| took[((took.len() - 1) as f64 * p) as usize];
    println!("frames: {} drawn, p50 {:.2} ms, p95 {:.2} ms, worst {:.2} ms", took.len(), part(0.5), part(0.95), part(1.));
}

/// Whether this process is a scene's that restarts (dictation_restart_scene.rs, unfinished_scene.rs,
/// update_start_scene.rs).
fn scene_restarts() -> bool {
    #[cfg(feature = "snapshot")]
    return dictation_restart_scene::going() || unfinished_scene::going() || update_start_scene::going();
    #[cfg(not(feature = "snapshot"))]
    false
}

/// A Baude window: its shell over the network every window of the app shares.
fn open_shell(
    launch: Launch,
    package: Theme,
    runtime: Arc<tokio::runtime::Runtime>,
    network: Network,
    bounds: WindowBounds,
    cx: &mut App,
) -> gpui::Task<gpui::Result<gpui::WindowHandle<Root>>> {
    // (measured, not looked at: never put in front of whoever's at the screen)
    let hidden = cycle_probe::hidden(&launch.scene) || frontend_gpui::snapshot::hidden(launch.snapshot.is_some() || client_core::links::kept_in().is_some() || scene_restarts());
    cx.open_window(
        WindowOptions {
            window_bounds: Some(bounds),
            show: !hidden,
            focus: !hidden,
            titlebar: Some(TitleBar::title_bar_options()),
            window_decorations: Some(WindowDecorations::Client),
            // Wayland resolves the installed icon by desktop ID. X11's
            // embedded browser locates its parent by the existing WM_CLASS.
            app_id: Some(if cx.compositor_name() == "Wayland" {
                client_core::app_list::BAUDE_DESKTOP_ID.into()
            } else {
                "baude".into()
            }),
            ..Default::default()
        },
        |window, cx| {
            window.set_window_title("Baude");
            if launch.mode.is_none() {
                frontend_gpui::theme::follow_appearance(window);
            }
            let shell = cx.new(|cx| Shell::new(launch, package, runtime, network, window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        },
    )
}


/// What a window does to a chat's queue: a message queued at its end, one dropped (deleted, or taken back into the
/// box to edit), or one sent now (the turn interrupted, it and those before it sent).
enum QueueChange {
    Add(client_core::wire::types::QueuedMessage),
    Drop(String),
    SendNow(String),
}

/// What the window shows of the network, read out of it whenever it or the window's choices change.
#[derive(Default)]
struct Frame {
    groups: Vec<SidebarGroup>,
    /// Each row's tooltip (desktop::row_tips), made with the rows, not as they're drawn.
    row_tips: std::collections::HashMap<client_core::state::HostItem, String>,
    /// The Hosts filter's (host_filter::host_list's WithChats).
    hosts: Vec<client_core::host_filter::HostChoice>,
    /// New session's picker (host_filter::host_list's Reached).
    new_hosts: Vec<client_core::host_filter::HostChoice>,
    /// Each host's name and how its link is, when that's worth saying: the health menu's lines.
    host_lines: Vec<String>,
    all_groups: Vec<String>,
    local: Option<String>,
    current: Option<Session>,
    models: ModelChoices,
    /// What's wrong: a host lost, a host's health items.
    problems: Vec<String>,
    /// This machine's host's health, by its name (its list: its items, the memory it and its agents take).
    local_health: Option<(String, client_core::wire::types::Health)>,
}

struct Shell {
    network: Network,
    runtime: Arc<tokio::runtime::Runtime>,
    view: ViewState,
    side: side_panel::Side,
    /// The pages the skin's presents were dealt over.
    skin_pages: Vec<client_core::side_panel::Page>,
    sidebar: bool,
    menu: Option<Menu>,
    /// The folder the window works in: the open chat's, else where it was started.
    cwd: Option<String>,
    home: Option<String>,
    new_host: Option<String>,
    /// Where the open New session, nothing sent in it yet, is to move to: the host picked beside it (follow_pick).
    draft_to: Option<DraftTo>,
    /// Baude was started in a folder of this machine's (--cwd): its own new chat stays here.
    folder_given: bool,
    frame: Frame,
    history: Rc<ChatHistory>,
    /// The chat history is of.
    history_key: Option<HostItem>,
    reading_pages: Option<(HostItem, Rc<()>)>,
    window: gpui::AnyWindowHandle,
    list: ListState,
    /// Temporary bottom padding and the scroll offset before a card closed.
    collapse_room: Option<wells::CollapseRoom>,
    aside: Option<Aside>,
    /// What Ctrl+M left to show Meta: whether the Inbox was shown, and
    /// what had the keys; closing Meta with it goes back there.
    meta_back: Option<(bool, Option<gpui::FocusHandle>)>,
    /// The chats opened in this window, watched for their turns' ends while you aren't looking (desktop_tell).
    turn_watch: client_core::notify::Watch,
    /// The window in front, as it last said (observe_window_activation).
    window_active: bool,
    /// What's open in the chat's cards, by key: (a call's id, false) its input, (its id, true) its output; (a run's
    /// key, false) the run, (its key, true) that it was opened by itself once for a picture.
    disclosed: BTreeSet<(String, bool)>,
    /// Calls asked about (by id): whether their input was opened for it (folded again once answered).
    opened_to_ask: std::collections::HashMap<String, bool>,
    /// The pending clipboard write belongs to the current chat.
    report_copy: Option<gpui::Task<()>>,
    /// A chat or New session just opened: the box given the cursor as it's next drawn.
    focus_box: bool,
    /// The queued-asleep:TEXT scene: its queued messages shown as held for their subscription (their zzz).
    scene_queued_asleep: bool,
    /// The floating voice card or its session picker, drawn over the window for snapshots.
    scene_voice_widget: Option<String>,
    /// The chats told seen, each up to its end then (its last message's uuid): told once each (seen_to_tell); and when
    /// a telling last failed (the next tried a few seconds on, not every frame).
    seen_told: std::collections::HashMap<HostItem, String>,
    seen_failed: Option<std::time::Instant>,
    /// The calls asked to be moved to the background, not answered yet.
    backgrounding: BTreeSet<String>,
    /// The menu a press outside it just closed, and when: its own button's click that follows (the same press) isn't
    /// taken for opening it again (GTK's closes_on_its_button, BaudeInternal#662: it flickered off and back on).
    menu_closed: Option<(Menu, std::time::Instant)>,
    /// The queued messages last drawn (their ids and words): the list's last item measured again as they change.
    queued_seen: std::cell::RefCell<(usize, Vec<(String, String)>)>,
    /// The history's blocks shared (each made once), and as they're drawn: runs of calls folded (history::grouped).
    arcs: Vec<std::sync::Arc<client_core::history::ChatBlock>>,
    shown: Rc<Vec<std::sync::Arc<client_core::history::ChatBlock>>>,
    /// The `tools` scene's calls, drawn in the chat's place once it's read (tool_cards::scene_blocks).
    scene_blocks: Option<Rc<Vec<std::sync::Arc<client_core::history::ChatBlock>>>>,
    attached: Option<HostItem>,
    /// The chat on screen, its transcript held for it (attached or not: its host may be out of reach).
    showing: Option<showing::Showing>,
    /// What's attached to the message being written, each chat's own as its draft is (attachments.rs).
    attachments: BTreeMap<Option<HostItem>, Vec<attachments::Held>>,
    /// What's attached to an Inbox ask's box, by the ask (its host's, its id): sent with its reply.
    ask_attachments: BTreeMap<HostItem, Vec<attachments::Held>>,
    /// ⌘K while it's open, the @ list while an @word's typed, and the box as last followed (palette.rs).
    palette: Option<palette::Palette>,
    /// ⌘⇧F open (transcript_search.rs).
    transcript_search: Option<transcript_search::TranscriptSearch>,
    at_list: Option<palette::AtList>,
    /// The open chat's folder's names, as @ and ⌘K list them.
    folder_names: client_core::folder_names::FolderNames,
    /// The / list over the box (palette::SlashList).
    slash_list: Option<palette::SlashList>,
    at_last: Option<(String, usize)>,
    /// The palette:Q scene (⌘K opened, Q typed) and the at:TEXT scene (TEXT typed into the box a key at a time).
    scene_palette: Option<String>,
    scene_at: Option<(Vec<char>, usize)>,
    /// The box's text as its bullets were last made, and an undo or redo just asked for (what it puts back is left
    /// as it is: markdown_input::bullets_follow).
    bullets_seen: Option<String>,
    undoing: bool,
    /// Bullets being made: the box's changes then aren't typing (make_bullets tells the draft once, after).
    bullets_making: bool,
    /// This shell's entity (its window's Signal state is kept by it: let go of as it's dropped).
    me: Option<gpui::EntityId>,
    /// The new-window scene: ⌘N pressed once the window's settled.
    pick_frame:bool,
    quad:Option<frames::Quad>,
    quad_scene:Option<String>,
    /// split-main:VIEW:SIDE[:CHAT]: the window split as Meta's frame tool splits it, once there's a host (and the chat).
    split_scene:Option<String>,
    /// meta-tool:TOOL:ARGS, as many as given: Meta's own tools run in turn as its calls are, once the chats are listed.
    tool_scenes: Vec<(String, serde_json::Value)>,
    scene_new_window: bool,
    /// The working chats' pulsing dots, each a view of its own (fade_text::PulseDot); held still under a scene.
    pulse_dots: std::cell::RefCell<BTreeMap<HostItem, Entity<fade_text::PulseDot>>>,
    /// Each sidebar chat's skin card as last picked while not searching (GTK's STATE.kept): a search keeps them.
    cards_kept: std::cell::RefCell<std::collections::HashMap<String, String>>,
    /// The asks shown in the chat under the calls that made them, their views kept (tool_cards::InChat).
    ask_views: Rc<std::cell::RefCell<std::collections::HashMap<(String, String), Entity<inbox::AskInChat>>>>,
    scene_still: bool,
    /// --scene health-sample: this machine's host's health drawn as desktop::health_scene, not as it is.
    scene_health: bool,
    opened_health: Option<(String, client_core::wire::types::Health)>,
    /// An at: scene's typing (a render's, not the owner's): never saved over the real chat's draft, nor its draft put in.
    scene_no_draft: bool,
    /// The Shared page: the Shared notebook from the host that keeps it, the latest look for it, and its host now.
    shared: Option<Entity<docs_pane::DocsPane>>,
    shared_looking: u32,
    shared_target: Option<client_core::docs::DocsTarget>,
    /// The queued:TEXT scene: messages drawn as queued (\n a new line).
    scene_queued: Vec<client_core::wire::types::QueuedMessage>,
    /// The held:TEXT scene: answers drawn as held for the open chat, from a subagent (\n a new line).
    scene_held: Vec<client_core::held::Held>,
    /// The stopping:LEFT:TOTAL scene: this machine's host drawn as stopping, LEFT of TOTAL processes to stop.
    scene_stopping: Option<(i64, i64)>,
    /// The subscription-exhausted:SECS scene: the chat shown runs on a subscription exhausted on its host, its limit
    /// resetting SECS from now (P765's shots).
    scene_sub_exhausted: Option<f64>,
    /// The chat-line:KIND scene: the line over the box saying a state that can't be made for a picture (chat_line.rs).
    scene_chat_line: Option<chat_line::Scene>,
    /// The digest-models scene: two hosts' Ollama coder:latest, other models of one name, and one qwen3:8b on both.
    scene_digest_models: bool,
    /// A model the pick-model:KEY scene picks in the header, once it's offered and the chat's open.
    scene_pick_model: Option<String>,
    scene_provider: bool,
    provider_moves: BTreeMap<HostItem, (String, String)>,
    /// Only the latest mode choice in a chat can report back to its picker.
    mode_changes: permission_mode::Changes,
    _counters_now: (),
    /// The settings-end scene: Settings' page scrolled to its end.
    scene_settings_end: bool,
    /// The card-menu:NAME scene: Subscriptions' card NAME with its ⋮ open, once it's listed (taken then).
    scene_card_menu: Option<String>,
    /// The send-now scene: the open chat's first queued message sent now once its host lists it (taken then).
    pub(super) scene_send_now: bool,
    /// (the mesh-behind scene: set as the window's made; nothing kept)
    _mesh_behind: (),
    /// Held answers on their way (↑ or ✕ pressed, their host's answer to come): not drawn meanwhile.
    held_going: BTreeSet<String>,
    /// The chat a new one's to be started as a child of (a row's right-click → New session).
    new_child: Option<client_core::chat::ChildOf>,
    /// The Inbox's pictures asked of their hosts (host, ask, version, name): each once.
    inbox_fetching: BTreeMap<(String, String, usize, String), Option<std::time::Instant>>,
    /// The usage alerts toasted already, (host, subscription, window, when it resets): each said once in a toast too
    /// (BaudeInternal#543).
    alerts_said: std::collections::BTreeSet<(String, String, String, String)>,
    /// What Running's working chats' tools look at (peek), by chat, kept till the next answer, and when each was
    /// last asked (inbox.rs: fetched again every PEEK_S while the Inbox is shown).
    inbox_peeks: BTreeMap<HostItem, inbox::Peeked>,
    peek_asked: BTreeMap<HostItem, std::time::Instant>,
    /// The chats whose peek is still unanswered: not asked again till it is (a slow host isn't asked over and over).
    peek_flying: std::collections::BTreeSet<HostItem>,
    /// The Inbox's own clock while Running has pictures, drawing it again every PEEK_S.
    peek_clock: Option<gpui::Task<()>>,
    /// The main area's tabs: the chat, files' code, Ongoing Feedback (main_tabs.rs).
    main_tabs: main_tabs::MainTabs,
    /// Looked at again as a subscription's exhaustion resets (when, and the wait): what's said of it gone then
    /// (client_core::chat::subscription_out).
    reset_watch: Option<(f64, gpui::Task<()>)>,
    /// A selection across the chat's text, and the focus the chat takes as it's clicked (chat_select.rs).
    chat_sel: Option<chat_select::ChatSel>,
    /// The window's other chat wells (wells.rs: their state while another's active), the last one's number, which
    /// is active (its state the window's own) and the frame it's in; and whether one's being drawn with its state
    /// swapped in (focus-only work skipped).
    wells: Vec<wells::Well>,
    well_ids: client_core::wells::Wells,
    /// A restart's panes still to open again.
    restoring: Option<frames::Restoring>,
    /// The browser and terminal panes opened so far: the last one's number.
    panes_made: u32,
    active_frame: Option<u64>,
    drawing_inactive: bool,
    /// A message of yours being taken back, not sent yet (revert.rs).
    reverting: Option<revert::Reverting>,
    /// ⌘P's picker of a new pane's kind, open: the one picked (frames.rs).
    pane_picker: Option<usize>,
    /// The well being drawn now (its pictures' keys its own: lightbox::scope).
    drawing_well: client_core::wells::WellId,
    /// The sidebar's width (dragged at its right edge), and where a drag of it started (the pointer's x, the width).
    sidebar_width: f32,
    /// What the window has room for of it, as last drawn (Shell::room_for_sidebar).
    sidebar_room: f32,
    /// The left bar sliding open or shut: the width drawn meanwhile.
    sidebar_slide: Option<client_core::side_panel::slide::Slide>,
    /// Dragged shut: the width it opens at next, taken once it's out of sight.
    sidebar_after: Option<f32>,
    sidebar_drag: Option<(f32, f32)>,
    /// Words to go back in a chat's box (a message refused, a call hung up with words not sent) as the window's next
    /// drawn, in whichever well shows it.
    put_in_box: Vec<outgoing::PutBack>,
    /// Messages taken back whose last words are still coming (outgoing.rs).
    coming_back: Vec<outgoing::ComingBack>,
    /// The chats being cut back, each by the uuid of the message taken back: what's sent to them waits (revert.rs).
    cutting: Vec<(HostItem, Rc<str>)>,
    /// What's been sent, however it was, till its chat shows it (outgoing.rs).
    outbox: client_core::outbox::Outbox<outgoing::Parts>,
    /// One of Baude's own commands couldn't be done: left as written (outgoing.rs).
    command_left: bool,
    chat_focus: gpui::FocusHandle,
    /// What had the focus as the mouse went down, kept only till the click it makes is done: a press on a picture gives
    /// the focus to the transcript, or to the window, before the click opens anything (focus_before).
    pressed_from: Option<gpui::WeakFocusHandle>,
    /// The Escape now held closed the large view: its repeats aren't the dialog's under it, till it's let go of.
    escape_spent: bool,
    /// The select-all scene: ⌘A once the chat's in, what ⌘C would copy said on stderr.
    scene_select_all: Option<Option<std::time::Instant>>,
    /// The menu-cycle[:N] scene (C-13): every menu opened and closed N times over, a frame each; its step, how many
    /// to go, when it began and the longest gap between its frames.
    scene_menu_cycle: Option<(usize, usize, Option<std::time::Instant>, std::time::Duration, std::time::Instant)>,
    /// The drag:X1,Y1,X2,Y2 scene: a selection dragged between two window points once the chat's drawn.
    scene_drag: Option<(gpui::Point<gpui::Pixels>, gpui::Point<gpui::Pixels>, Option<std::time::Instant>)>,
    /// The groups made in settings as the Groups filter last took them (settings_changed refreshes when they change).
    applied_made_groups: Option<(Vec<String>, Vec<String>)>,
    /// Each host's subscriptions as last listed (when asked), and chats moved to another not listed so yet
    /// (account_menu.rs).
    host_accounts: std::cell::RefCell<BTreeMap<String, (std::time::Instant, Option<client_core::wire::types::AccountsReply>)>>,
    account_moved: std::cell::RefCell<BTreeMap<HostItem, String>>,
    /// The subagents the open chat's side panel lists, by their call's id (read each refresh).
    known_agents: BTreeSet<String>,
    /// What background commands that have ended wrote, by their chat and call, read as their card's Output is opened.
    task_outputs: Rc<BTreeMap<(HostItem, String), String>>,
    /// The header's two ends' widths as last laid out (the title kept clear of the wider).
    header_left: std::rc::Rc<std::cell::Cell<f32>>,
    /// The header's start (the sidebar's toggle, the status light) handed to the sidebar's top, under a skin whose
    /// sidebar is the window's whole height (sidebar_full): made with the header, drawn by the sidebar.
    sidebar_start: std::cell::RefCell<Option<gpui::AnyElement>>,
    /// The sidebar's search box and filters shown, under a skin that has a Search row for them (search_row).
    search_shown: bool,
    header_right: std::rc::Rc<std::cell::Cell<f32>>,
    header_width: std::rc::Rc<std::cell::Cell<f32>>,
    /// The title's insets as last drawn (left, right), the bar's width then and when: it glides to where it's centred
    /// (the window maximised, resized), never jumps; and whether a step's waiting to be drawn.
    title_glide: std::cell::Cell<Option<(f32, f32, f32, std::time::Instant)>>,
    title_gliding: std::rc::Rc<std::cell::Cell<bool>>,
    /// What each block drawn keeps its views by (rekey).
    shown_keys: Rc<Vec<usize>>,
    revert_targets: Rc<std::collections::BTreeMap<usize, String>>,
    /// A right-click → New session being written: the chat it's under (its grey row's), and the title it last had.
    pending_parent: Option<HostItem>,
    pending_title: String,
    /// The mesh calls' lines by their call's id (read_mesh_lines).
    mesh_lines: Rc<std::collections::HashMap<String, client_core::mesh_card::Line>>,
    /// The chat that New session started (its draft's), once its host has it: the grey row goes when it's listed as
    /// sent or another chat's open.
    pending_chat: Option<HostItem>,
    child_drafts: client_core::chat::ChildDrafts,
    carried_children: std::collections::BTreeSet<HostItem>,
    /// A right-click → New session's parent, taken by start (as new_child): only a start that goes ahead shows it.
    new_parent: Option<HostItem>,
    /// The chat its host lost that the next new one takes what's written from.
    new_carries: Option<HostItem>,
    /// The pending:ID scene: the launch's new chat started as New session under this machine's chat ID would be.
    scene_pending: Option<String>,
    /// The attach:PATH scene: files attached as the box's + would, once the window's up.
    scene_attach: Vec<std::path::PathBuf>,
    /// The zoom:Z scene: the chat drawn at zoom Z, the settings left as they are.
    scene_zoom: Option<f64>,
    /// The code blocks' height at most last drawn at (the list remeasured when it changes).
    applied_code_max: std::cell::Cell<Option<f32>>,
    /// How wide the chat's room was when it was last drawn.
    applied_room: std::cell::Cell<Option<f32>>,
    /// Text, icon and chat scales used for the last list measurements.
    #[cfg(target_os = "linux")]
    window_logo: frontend_gpui::accent::WindowLogo,
    applied_sizes: Option<((f64, f64, f64), bool)>,
    /// The open chat's box kept by its host (host_draft.rs), text it's to put in the box, the text last put (its
    /// change isn't typing), and what a send just took out of the box.
    host_draft: Option<host_draft::HostDraft>,
    draft_put: Option<String>,
    draft_putting: Option<String>,
    draft_sent: Option<String>,
    /// The type:TEXT scene: the box filled as typing would, 3 s after the chat's box is its host's (\n a new line);
    /// say:TEXT: the same, then sent.
    scene_type: Option<String>,
    scene_say: bool,
    /// ⌘↵ / Ctrl+↵ held in a busy chat's box: since when (or, in the jump-hold scene, how far it's filled); let go
    /// early, queued as ⌘↵ does; held past review::HOLD_MS (Accept's and GTK's), sent now (queue_jump).
    jump_hold: Option<JumpHold>,
    scene_type_since: Option<std::time::Instant>,
    /// The scrollprobe scene, while it runs (scroll_probe.rs).
    probe: Option<scroll_probe::Probe>,
    /// The older pages asked for (chat, where what was held of it started): each asked once.
    fetching_older: BTreeSet<(HostItem, u64)>,
    /// When an older page's read last failed: not asked again for a few seconds (asked as the window's drawn, it
    /// was asked again on every frame).
    older_failed: Option<std::time::Instant>,
    /// The to-top:SECS scene: the chat held at its top that long (older pages coming in), what's held said on stderr.
    scene_to_top: Option<(Duration, Option<std::time::Instant>)>,
    /// The older-after:SECS scene: how long a page of what's before is held back (its spinner, to be pictured).
    scene_older_after: Option<Duration>,
    /// Permission asks answered here, by their chat and request id, till they're gone from it (both buttons let go
    /// of). The chat too: Codex's ids are its JSON-RPC ids, 0, 1, 2… in each of its processes, so another chat's,
    /// or this one's after Codex started again, came already greyed (BaudeInternal#686).
    answered_asks: BTreeSet<(HostItem, String)>,
    /// One of the open chat's asks answered in words from the chat's own box (its card's Reply, BaudeInternal#499,
    /// #680): the chat, the ask. What's sent next goes to it (inbox_say), not the chat.
    pub(super) replying: Option<(HostItem, client_core::inbox::AskRef)>,
    /// The tools scene's ask (a Bash call waiting on the person's say), standing in for the chat's.
    scene_asks: Vec<client_core::wire::types::Ask>,
    /// Claude's questions' forms, by their ask's request (make_question_forms): kept while they're asked.
    questions: std::collections::HashMap<String, Rc<tool_cards::QuestionForm>>,
    /// What a restart kept that isn't back in its place yet: the questions of chats not opened since.
    unfinished: client_core::restart::Unfinished,
    /// Folders a note's Trust This Folder asked Claude to trust, on the open chat's host: true once it has.
    trusted: std::collections::BTreeMap<String, bool>,
    /// The ask-tints scene: the Inbox shows a sample ask with a button in every style.
    scene_inbox_select: bool,
    scene_ask_tints: bool,
    scene_ask_history: bool,
    /// The inbox-dismissed scene: the Inbox's Dismissed section with a sample of each way an ask's done (C-581).
    scene_inbox_dismissed: bool,
    /// inbox-peek: Running's working chats shown with a sample of what their tools look at (a browser page, a
    /// terminal's last lines), as peek would say them, for a shot without a browser at work.
    scene_inbox_peek: bool,
    /// The proposal scene: the sample asks, and one a model's answered with its form filled.
    scene_ask_proposal: bool,
    /// The chats picked with Ctrl/⌘ or Shift, and those cut (client_core::row_menu).
    picks: client_core::row_menu::Picks,
    sidebar_dirs: row_menu::FolderChecks,
    chat_drag: std::rc::Rc<std::cell::Cell<bool>>,
    /// The left bar's list of chats: where it is, and what it holds.
    sessions: session_list::SessionList,
    /// A right-click's menu, open where it was asked for: a chat's row's, a group's, a file link's, the selection's
    /// (show_popup).
    row_menu_open: Option<gpui_kit::menu::MenuAt>,
    /// The row-menu scene: the open chat's row's menu, opened once it's listed (row-menu:N, the nth row's).
    scene_row_menu: Option<usize>,
    host_press: Option<gpui::Task<()>>,
    host_button_bounds: Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    /// What the left bar's lists, as the frame has them, were made of.
    listed_by: Option<desktop::ListedBy>,
    scene_host_hold: bool,
    /// A chat picture opened large (lightbox.rs).
    lightbox: Option<lightbox::Lightbox<voice::ViewerCard>>,
    /// The `lightbox` scene: the conversation's newest picture opened large once it's drawn (0); `lightbox:ZOOM`: its
    /// oldest, zoomed so far.
    scene_lightbox: Option<f32>,
    /// The `busy` scene: the box drawn as while its chat works (Stop in Send's place).
    scene_busy: bool,
    #[cfg(feature = "snapshot")]
    scene_next_turn: bool,
    /// The "exhausted" scene: Context Exhausted over the box whatever the chat's usage.
    scene_exhausted: bool,
    /// The "end-lines" scene: cut short, and resuming in an hour, at the chat's end.
    scene_end_lines: bool,
    /// The chat whose Continue was pressed, till its host lists it as no longer cut short: "Continuing…".
    continuing: Option<HostItem>,
    /// The chat's sign-in card's state (chat_login.rs).
    login: chat_login::Login,
    /// Meta's forms (open_form), open and done (meta_forms.rs).
    meta_forms: Vec<frontend_gpui::meta_forms::MetaForm>,
    /// The folder a New session on another host starts in, by host (Open a folder on <host>); its home if none.
    remote_cwd: std::collections::HashMap<String, String>,
    /// The databases scene's ask (select, rows, find:TEXT), done once its cards are in.
    db_scene: Option<String>,
    /// ☰ → Docker, Kubernetes and Databases, once each is opened (frontend_gpui::resources).
    res_views: resources::ResViews,
    resource_window: bool,
    /// A view this window was opened to show (Move out from another): opened as it's first drawn.
    view_out: Option<(resources::ResourceWindow, String)>,
    /// The chat whose resume's Cancel was pressed and not answered: its Cancel off meanwhile.
    cancelling: Option<HostItem>,
    /// The chat and model the context usage was last shown for: another model picked asks it again.
    usage_for: Option<(Option<HostItem>, Option<String>)>,
    failure: Option<String>,
    pending: bool,
    draft_options: ChatOptions,
    drafts: client_core::chat::DraftCache<SharedString>,
    voice: voice::Voice,
    composer: Entity<InputState>,
    search: Entity<InputState>,
    model_search: Entity<InputState>,
    /// The one host list's search (host_list): one list's open at a time.
    host_search: Entity<InputState>,
    package: Theme,
    skin: Rc<skin::Skin>,
    /// Meta's page (meta_page): its conversation, its tools' link and actions, its box.
    meta: meta_page::MetaPage,
    /// ☰ → Ongoing Feedback's page (fixes_page).
    fixes: frontend_gpui::fixes_ui::FixesPage,
    /// ☰ → Terminal (terminal_view): its tabs, over the window or out in their own.
    terminal: Option<Entity<frontend_gpui::term_view::TermView>>,
    /// The terminal[:TEXT] scene: ☰ → Terminal on this machine's host once it's known, TEXT typed with Enter.
    scene_terminal: Option<String>,
    /// The terminal-tab scene's count: tabs more than the first.
    scene_terminal_tabs: usize,
    /// The theme's 3D scene, drawn on its own thread (scene.rs), and its last frame.
    backdrop: Option<scene::Backdrop>,
    scene_frame: Option<Arc<gpui::RenderImage>>,
    /// Where a present can be picked: the stage and the composer on it, while the chat's empty (the
    /// scene clear there); None otherwise.
    scene_open: Option<(baude_scene::Rect, baude_scene::Rect)>,
    /// The present under the pointer (its chat's opened on a click), and where the button went down.
    scene_hovered: Option<String>,
    /// The button went down on the scene (a present may be held).
    scene_down: bool,
    /// Start a new chat once this machine's host is reached (no chat was asked for).
    start_draft: bool,
    /// The start going is the launch's own new chat's (start_draft's): it leaves a page opened meanwhile shown.
    launch_start: bool,
    ready_file: Option<PathBuf>,
    /// Settings, ☰ and the app's dialogs (area.rs).
    area: area::Area,
    applied_theme: Option<String>,
    pending_theme: Option<Theme>,
    /// The scene of a theme Settings picked, started once the window's at hand (None inside: none drawn).
    pending_scene: Option<Option<PathBuf>>,
    /// ☰'s rows, made by render for the menu to draw.
    main_entries: std::cell::RefCell<Option<Vec<gpui::AnyElement>>>,
    /// The ready file, written once a scene's --open has settled (render takes it: it has the window).
    scene_path: Option<PathBuf>,
    /// Expanders opened (or closed) against how they start, by key.
    expanded: BTreeSet<String>,
    /// The dialog on top's: Tab and Shift+Tab stay among what's inside it.
    overlay_focus: gpui::FocusHandle,
    /// The window's root, tracked: what has the focus must be drawn under it, or keys reach nothing (focus_drawn).
    root_focus: gpui::FocusHandle,
    /// Whether what has the focus is still drawn (focus_drawn).
    drawn_focus: frontend_gpui::prefs_kit::DrawnFocus,
    /// What an update's dialog took the keys from, given them back as it closes.
    dialog_took: Option<gpui::FocusHandle>,
    /// Bot profile pictures fetched from their host over the mesh, cached by (host, session, mtime).
    bot_pictures: BTreeMap<(String, String, String), Arc<gpui::RenderImage>>,
    /// In-flight `bot_picture` requests.
    bot_fetching: BTreeSet<(String, String, String)>,
    /// The working dots over time (client_core::dots), and whether a redraw's asked for their next step.
    dots: std::cell::RefCell<client_core::dots::DotsClock>,
    dots_ticking: std::cell::Cell<bool>,
    /// The line over the box's own dots: a step waited for, and which they're at.
    line_ticking: std::cell::Cell<bool>,
    line_step: std::cell::Cell<usize>,
    /// Find in the chat, while its bar's open.
    find: Option<Entity<frontend_gpui::chat_find::ChatFind>>,
    /// What's typed into the Inbox's asks.
    inbox_inputs: inbox::InboxInputs,
}

/// How long a host's there without listing the open chat before it's asked for it.
const UNLISTED: Duration = Duration::from_secs(2);

/// The host picked beside a New session that's open.
struct DraftTo {
    /// The New session; None: the one being started as it was picked.
    chat: Option<HostItem>,
    host: String,
    state: Moving,
    /// Its box was sent meanwhile: sent once it's there.
    send: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Moving {
    /// Its own host hasn't listed it, or the one picked isn't reached yet.
    Waiting,
    Going,
    /// The host picked couldn't start it: tried again only as something's sent.
    Failed,
}

impl DraftTo {
    fn new(chat: Option<HostItem>, host: String) -> Self {
        Self { chat, host, state: Moving::Waiting, send: false }
    }
}

impl Shell {
    fn new(
        mut launch: Launch,
        package: Theme,
        runtime: Arc<tokio::runtime::Runtime>,
        network: Network,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| frontend_gpui::message_box::dress(InputState::new(window, cx), 10));
        // (the Git page's requests, to the open chat's host over the network; a commit the chat made shown in it)
        let git_link: side_panel::git::Link = {
            let (network, runtime) = (network.clone(), runtime.clone());
            Rc::new(move |host: String, request: client_core::side_panel::git::GitRequest| {
                let client = network.client(&host);
                let task = runtime.spawn(async move {
                    let Some(client) = client else {
                        return client_core::side_panel::git::GitReply::Error("the server isn't there".into());
                    };
                    tokio::time::timeout(Duration::from_secs(60), request.send(&client))
                        .await
                        .unwrap_or_else(|_| client_core::side_panel::git::GitReply::Error("the server didn't answer".into()))
                });
                Box::pin(async move {
                    task.await
                        .unwrap_or_else(|e| client_core::side_panel::git::GitReply::Error(e.to_string()))
                })
            })
        };
        let git_jump: Rc<dyn Fn(&str, &mut App) -> bool> = {
            let me = cx.entity().downgrade();
            Rc::new(move |id: &str, cx: &mut App| {
                me.update(cx, |shell, cx| {
                    let hit = shell.jump_to_tool(id);
                    cx.notify();
                    hit
                })
                .unwrap_or(false)
            })
        };
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(client_core::copy::say("sidebar.search", &[]))
        });
        let model_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(say("model_picker.search", &[])));
        let host_search = cx.new(|cx| InputState::new(window, cx).placeholder(say("subscriptions.search_hosts", &[])));
        cx.subscribe_in(&host_search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        Self::watch_composer(&composer, window, cx);
        Self::activate_on_focus(&composer, wells::MAIN, window, cx);
        cx.observe_window_activation(window, |this, window, cx| {
            this.window_active = window.is_window_active();
            // (come to the front: what's open looked at now, its dot cleared)
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.view.sidebar_query = input.read(cx).value().to_string();
                this.refresh(cx);
            }
            // (a skin's Search row (search_row): the field left empty, the row back in its place)
            if matches!(event, InputEvent::Blur) && this.view.sidebar_query.is_empty() && this.search_shown {
                this.search_shown = false;
                cx.notify();
            }
        })
        .detach();
        cx.subscribe_in(&model_search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        let mut changes = network.changes();
        cx.spawn(async move |weak, cx| {
            while changes.changed().await.is_ok() {
                if weak.update(cx, |this, cx| this.refresh(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        let mut view = ViewState {
            side_panel_open: launch.panel,
            ..Default::default()
        };
        let folder_given = launch.cwd.is_some();
        let resource_window = launch.view_out.is_some() || launch.scene.iter().any(|s| s == "database-window-sample");
        let start_draft = launch.chat.is_none() && !resource_window
            && !launch.scene.iter().any(|s| s == "host-hold")
            && !launch.open.as_deref().is_some_and(|s| s.starts_with("databases:sample"));
        // A native close bypasses the toolbar and Escape handlers.
        cx.on_release(|this, cx| {
            this.send_unsent();
            this.res_release(cx)
        })
        .detach();
        let skin = Rc::new(skin::Skin::new(
            &package,
            &side_panel::icons(&client_core::side_panel::pages(None)),
        ));
        let mut disclosed_scene = BTreeSet::new();
        let meta = meta_page::MetaPage::new(window, cx);
        let mut shell = Self {
            meta,
            fixes: Default::default(),
            terminal: None,
            scene_terminal: launch.scene.iter().find_map(|s| if s == "terminal" { Some(String::new()) } else { s.strip_prefix("terminal:").map(str::to_owned) }),
            scene_terminal_tabs: launch.scene.iter().filter(|s| *s == "terminal-tab").count(),
            network,
            runtime,
            side: side_panel::Side::new(
                launch.page.unwrap_or_default(),
                launch.scene.clone(),
                cx.new(|_| side_panel::files::FilesPage::new(true).with_code()),
                cx.new(|_| side_panel::git::GitPage::new(git_link, Some(git_jump))),
            ),
            skin_pages: client_core::side_panel::pages(None),
            sidebar: true,
            menu: None,
            cwd: launch.cwd.or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|dir| dir.to_string_lossy().into_owned())
            }),
            home: std::env::var("HOME").ok(),
            new_host: None,
            draft_to: None,
            folder_given,
            frame: Frame::default(),
            history: Rc::new(ChatHistory::default()),
            history_key: None,
            reading_pages: None,
            window: window.window_handle(),
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            collapse_room: None,
            disclosed: BTreeSet::new(),
            opened_to_ask: Default::default(),
            report_copy: None,
            focus_box: launch.chat.is_some() && launch.open.is_none(),
            scene_queued_asleep: launch.scene.iter().any(|s| s.starts_with("queued-asleep:")),
            scene_voice_widget: launch.scene.iter().find_map(|s| s.strip_prefix("voice-widget:")).map(str::to_owned),
            seen_told: Default::default(),
            seen_failed: None,
            backgrounding: BTreeSet::new(),
            menu_closed: None,
            queued_seen: Default::default(),
            aside: None,
            meta_back: None,
            turn_watch: Default::default(),
            window_active: window.is_window_active(),
            arcs: Vec::new(),
            shown: Rc::default(),
            // (md:TEXT: a reply drawn as it is, \n a new line, for a shot of how Markdown's drawn; as GTK's scene)
            // (sent:PATH, as GTK's scene: the files as pictures the person sent, over a line of what they wrote)
            scene_blocks: {
                let sent: Vec<client_core::history::ToolImage> = launch
                    .scene
                    .iter()
                    .filter_map(|s| s.strip_prefix("sent:"))
                    .filter_map(|p| {
                        let media_type = match p.rsplit('.').next().map(str::to_lowercase).as_deref() {
                            Some("jpg" | "jpeg") => "image/jpeg",
                            Some("gif") => "image/gif",
                            Some("webp") => "image/webp",
                            _ => "image/png",
                        };
                        Some(client_core::history::ToolImage { media_type: media_type.into(), data: std::sync::Arc::new(std::fs::read(p).ok()?.into()) })
                    })
                    .collect();
                (!sent.is_empty()).then(|| {
                    let mut blocks = vec![
                        std::sync::Arc::new(client_core::history::ChatBlock::Pictures(sent)),
                        std::sync::Arc::new(client_core::history::ChatBlock::User("Have a look at these".into())),
                    ];
                    // (with the tools scene too: its calls after, a picture a tool read among them, as C-76's chat)
                    if launch.scene.iter().any(|s| s == "tools") {
                        let (more, open) = tool_cards::scene_blocks();
                        disclosed_scene.extend(open);
                        blocks.extend(more);
                    }
                    Rc::new(blocks)
                })
            }.or_else(|| launch.scene.iter().any(|s| s == "ask-question").then(|| Rc::new(vec![std::sync::Arc::new(tool_cards::question_block())]))).or_else(|| launch.scene.iter().find_map(|s| s.strip_prefix("ask-user:")).map(|id| Rc::new(vec![std::sync::Arc::new(tool_cards::ask_user_block(id))]))).or_else(|| launch.scene.iter().find_map(|s| s.strip_prefix("md:")).map(|text| {
                Rc::new(vec![std::sync::Arc::new(client_core::history::ChatBlock::Reply(text.replace("\\n", "\n")))])
            }).or_else(|| linked_media::scene_blocks(&launch.scene).map(Rc::new)).or_else(|| {
                #[cfg(feature = "snapshot")]
                return disclosure_probe::scene_blocks(&launch.scene).map(Rc::new);
                #[cfg(not(feature = "snapshot"))]
                None
            }).or_else(|| launch.scene.iter().find(|s| *s == "tools" || *s == "quiet" || *s == "mesh" || s.starts_with("copy-tools") || s.starts_with("copy-tags")).map(|which| {
                let (blocks, open) = match which.as_str() {
                    #[cfg(feature = "snapshot")]
                    s if s.starts_with("copy-tools") => copied_text::scene_blocks(),
                    #[cfg(feature = "snapshot")]
                    s if s.starts_with("copy-tags") => copied_text::scene_tags(),
                    "quiet" => tool_cards::quiet_blocks(),
                    "mesh" => tool_cards::mesh_blocks(),
                    _ => tool_cards::scene_blocks(),
                };
                disclosed_scene.extend(open);
                Rc::new(blocks)
            }))),
            attached: None,
            showing: None,
            attachments: BTreeMap::new(),
            ask_attachments: BTreeMap::new(),
            palette: None,
            transcript_search: None,
            at_list: None,
            folder_names: Default::default(),
            slash_list: None,
            at_last: None,
            scene_palette: launch.scene.iter().find_map(|s| s.strip_prefix("palette:").or((s == "palette").then_some(""))).map(str::to_owned),
            scene_at: launch.scene.iter().find_map(|s| s.strip_prefix("at:")).map(|t| (t.chars().collect(), 0)),
            bullets_seen: None,
            undoing: false,
            bullets_making: false,
            me: Some(cx.entity_id()),
            pick_frame:false,
            quad:None,
            split_scene:launch.scene.iter().find_map(|s|s.strip_prefix("split-main:")).map(str::to_owned),
            tool_scenes: launch.scene.iter().filter_map(|s| {
                let (tool, args) = s.strip_prefix("meta-tool:")?.split_once(':')?;
                Some((tool.to_owned(), serde_json::from_str(args).inspect_err(|e| eprintln!("meta-tool: {e}")).ok()?))
            }).collect(),
            quad_scene:launch.scene.iter().find_map(|s|s.strip_prefix("voice:").filter(|s|s.starts_with("quad") || *s == "frame-meta").map(str::to_owned)),
            scene_new_window: launch.scene.iter().any(|s| s == "new-window"),
            pulse_dots: std::cell::RefCell::default(),
            cards_kept: std::cell::RefCell::default(),
            ask_views: Rc::default(),
            scene_still: !launch.scene.is_empty(),
            opened_health: None,
            scene_health: launch.scene.iter().any(|s| s == "health-sample"),
            scene_no_draft: launch.scene.iter().any(|s| s.starts_with("at:")),
            shared: None,
            shared_looking: 0,
            shared_target: None,
            // (made once, ids steady: made again each frame, the rows' hover state was lost)
            scene_queued: launch
                .scene
                .iter()
                .filter_map(|s| s.strip_prefix("queued:").or_else(|| s.strip_prefix("queued-asleep:")))
                .enumerate()
                .map(|(n, t)| {
                    let mut m = client_core::queue::message(&t.replace("\\n", "\n"));
                    m.id = format!("scene-{n}");
                    m
                })
                .collect(),
            scene_held: launch
                .scene
                .iter()
                .filter_map(|s| s.strip_prefix("held:"))
                .enumerate()
                .map(|(n, t)| client_core::held::Held {
                    id: format!("scene-held-{n}"),
                    sender: client_core::sender::Sender {
                        kind: "subagent".into(),
                        name: Some("Release check".into()),
                        ..Default::default()
                    },
                    said: t.replace("\\n", "\n"),
                })
                .collect(),
            held_going: BTreeSet::new(),
            scene_stopping: launch.scene.iter().find_map(|s| {
                let (left, total) = s.strip_prefix("stopping:")?.split_once(':')?;
                Some((left.parse().ok()?, total.parse().ok()?))
            }),
            scene_sub_exhausted: launch.scene.iter().find_map(|s| s.strip_prefix("subscription-exhausted:")?.parse().ok()),
            scene_chat_line: launch.scene.iter().find_map(|s| chat_line::Scene::named(s.strip_prefix("chat-line:")?)),
            scene_provider: launch.scene.iter().any(|s| s == "provider-sample" || s == "provider-sample:apple"),
            provider_moves: Default::default(),
            mode_changes: Default::default(),
            scene_pick_model: launch.scene.iter().find_map(|s| s.strip_prefix("pick-model:")).map(str::to_owned),
            scene_digest_models: launch.scene.iter().any(|s| s == "digest-models"),
            // (counters-now: what's counted told within seconds, not a minute: the Telemetry page's shot shows it)
            scene_settings_end: launch.scene.iter().any(|s| s == "settings-end"),
            scene_send_now: launch.scene.iter().any(|s| s == "send-now"),
            _mesh_behind: if launch.scene.iter().any(|s| s == "mesh-behind") {
                client_core::mesh_versions::scene_behind();
            },
            scene_card_menu: launch.scene.iter().find_map(|s| s.strip_prefix("card-menu:")).map(str::to_owned),
            _counters_now: if launch.scene.iter().any(|s| s == "counters-now") {
                client_core::counters::set_flush(2.);
            },
            new_child: None,
            inbox_fetching: BTreeMap::new(),
            alerts_said: Default::default(),
            inbox_peeks: BTreeMap::new(),
            peek_asked: BTreeMap::new(),
            peek_flying: Default::default(),
            peek_clock: None,
            main_tabs: Default::default(),
            reset_watch: None,
            chat_sel: None,
            wells: Vec::new(),
            well_ids: Default::default(),
            // (restore-layout:LAYOUT: a scene's, as a restart kept it)
            restoring: launch.layout.clone()
                .or_else(|| launch.scene.iter().find_map(|s| serde_json::from_str(s.strip_prefix("restore-layout:")?).ok()))
                .map(frames::Restoring::new),
            panes_made: 0,
            active_frame: None,
            drawing_inactive: false,
            reverting: None,
            pane_picker: None,
            drawing_well: wells::MAIN,
            sidebar_width: view::SIDEBAR_WIDTH,
            sidebar_room: f32::INFINITY,
            sidebar_slide: None,
            sidebar_after: None,
            sidebar_drag: None,
            put_in_box: Vec::new(),
            coming_back: Vec::new(),
            cutting: Vec::new(),
            outbox: Default::default(),
            command_left: false,
            chat_focus: cx.focus_handle(),
            pressed_from: None,
            escape_spent: false,
            scene_drag: launch.scene.iter().find_map(|s| {
                let n: Vec<f32> = s.strip_prefix("drag:")?.split(',').filter_map(|v| v.parse().ok()).collect();
                // (drag:X,Y, one point: a double-click there, its word selected)
                match n[..] {
                    [x0, y0, x1, y1] => Some((gpui::point(gpui::px(x0), gpui::px(y0)), gpui::point(gpui::px(x1), gpui::px(y1)), None)),
                    [x, y] => Some((gpui::point(gpui::px(x), gpui::px(y)), gpui::point(gpui::px(x), gpui::px(y)), None)),
                    _ => None,
                }
            }),
            scene_select_all: launch.scene.iter().any(|s| s == "select-all").then_some(None),
            scene_menu_cycle: launch.scene.iter().find_map(|s| {
                if s == "menu-cycle" { Some(3) } else { s.strip_prefix("menu-cycle:").and_then(|n| n.parse().ok()) }
            }).map(|rounds: usize| (0, rounds, None, std::time::Duration::ZERO, std::time::Instant::now())),
            applied_made_groups: None,
            host_accounts: std::cell::RefCell::default(),
            account_moved: std::cell::RefCell::default(),
            known_agents: BTreeSet::new(),
            task_outputs: Rc::default(),
            header_left: std::rc::Rc::default(),
            sidebar_start: Default::default(),
            search_shown: false,
            header_right: std::rc::Rc::default(),
            header_width: std::rc::Rc::default(),
            title_glide: std::cell::Cell::new(None),
            title_gliding: std::rc::Rc::default(),
            shown_keys: Rc::default(),
            revert_targets: Rc::default(),
            pending_parent: None,
            // (pending:ID, a scene: a New session under the local chat ID, grey where it'll be)
            scene_pending: launch.scene.iter().find_map(|s| s.strip_prefix("pending:")).map(str::to_owned),
            pending_title: String::new(),
            mesh_lines: Rc::default(),
            pending_chat: None,
            child_drafts: Default::default(),
            carried_children: Default::default(),
            new_parent: None,
            new_carries: None,
            scene_attach: launch.scene.iter().filter_map(|s| s.strip_prefix("attach:")).map(std::path::PathBuf::from).collect(),
            #[cfg(target_os = "linux")]
            window_logo: Default::default(),
            applied_sizes: None,
            applied_code_max: std::cell::Cell::new(None),
            applied_room: std::cell::Cell::new(None),
            scene_zoom: launch.scene.iter().find_map(|s| s.strip_prefix("zoom:")?.parse().ok()),
            host_draft: None,
            draft_put: None,
            draft_putting: None,
            draft_sent: None,
            scene_type_since: None,
            scene_type: launch.scene.iter().find_map(|s| s.strip_prefix("type:").or_else(|| s.strip_prefix("say:"))).map(|t| t.replace("\\n", "\n")),
            scene_say: launch.scene.iter().any(|s| s.starts_with("say:")),
            // (jump-hold:F: ⌘↵ held, filled F of the way, still)
            jump_hold: launch
                .scene
                .iter()
                .find_map(|s| s.strip_prefix("jump-hold:"))
                .and_then(|f| f.parse::<f32>().ok())
                .map(|f| JumpHold { at: std::time::Instant::now(), owner: None, fired: false, frozen: Some(f.clamp(0., 1.)) }),
            probe: scroll_probe::Probe::from_scene(&launch.scene),
            fetching_older: BTreeSet::new(),
            older_failed: None,
            scene_to_top: launch.scene.iter().find_map(|s| {
                Some((Duration::from_secs(s.strip_prefix("to-top:")?.parse().ok()?), None))
            }),
            scene_older_after: launch.scene.iter().find_map(|s| {
                Some(Duration::from_secs(s.strip_prefix("older-after:")?.parse().ok()?))
            }),
            answered_asks: BTreeSet::new(),
            replying: None,
            // (the tools scene: its running Bash call waits on the person's say)
            scene_inbox_select: launch.scene.iter().any(|s| s == "inbox-select"),
            scene_ask_tints: launch.scene.iter().any(|s| s == "ask-tints" || s == "ask-history"),
            scene_ask_history: launch.scene.iter().any(|s| s == "ask-history"),
            scene_inbox_dismissed: launch.scene.iter().any(|s| s.starts_with("inbox-dismissed")),
            scene_inbox_peek: launch.scene.iter().any(|s| s == "inbox-peek"),
            scene_ask_proposal: launch.scene.iter().any(|s| s == "ask-proposal"),
            scene_asks: {
                let mut asks: Vec<client_core::wire::types::Ask> = if launch.scene.iter().any(|s| s == "tools") {
                    serde_json::from_value(serde_json::json!([{"request_id": "scene-ask", "tool": "Bash", "input": {"command": "rm -rf build"}}]))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                };
                // (unplaced-ask: a computer-use approval no call shown fits, as Codex's are: its own card at the end)
                if launch.scene.iter().any(|s| s == "unplaced-ask") {
                    asks.extend(serde_json::from_value::<Vec<client_core::wire::types::Ask>>(serde_json::json!([{
                        "request_id": "scene", "tool": "mcp__cua_repl__js", "input": {"title": "Locating the browser window"}
                    }])).unwrap_or_default());
                }
                // (ask-question: claude's AskUserQuestion waiting, its input as its host sends it, cut short)
                if launch.scene.iter().any(|s| s == "ask-question") {
                    asks.extend(serde_json::from_value::<Vec<client_core::wire::types::Ask>>(serde_json::json!([{
                        "request_id": "scene-q", "tool": "AskUserQuestion", "input": {"questions": [
                            {"header": "Storage", "question": "Where should drafts be kept?", "multiSelect": false, "options": "(list)"},
                            {"header": "Platforms", "question": "Which builds should run?", "multiSelect": true, "options": "(list)"}]}
                    }])).unwrap_or_default());
                }
                asks
            },
            questions: Default::default(),
            unfinished: Default::default(),
            trusted: Default::default(),
            picks: Default::default(),
            sidebar_dirs: Default::default(),
            chat_drag: Default::default(),
            sessions: Default::default(),
            row_menu_open: None,
            host_press: None,
            host_button_bounds: Default::default(),
            listed_by: None,
            scene_host_hold: launch.scene.iter().any(|s| s == "host-hold"),
            scene_row_menu: launch.scene.iter().find_map(|s| {
                (s == "row-menu").then_some(usize::MAX).or_else(|| s.strip_prefix("row-menu:")?.parse().ok())
            }),
            lightbox: None,
            scene_lightbox: launch.scene.iter().find_map(|s| s.strip_prefix("lightbox:").map_or_else(|| (s == "lightbox").then_some(0.), |z| z.parse().ok())),
            scene_busy: launch.scene.iter().any(|s| s == "busy"),
            #[cfg(feature = "snapshot")]
            scene_next_turn: launch.scene.iter().any(|s| s == "next-turn"),
            scene_exhausted: launch.scene.iter().any(|s| s == "exhausted"),
            scene_end_lines: launch.scene.iter().any(|s| s == "end-lines"),
            continuing: None,
            meta_forms: Vec::new(),
            remote_cwd: Default::default(),
            db_scene: None,
            res_views: Default::default(),
            resource_window,
            view_out: launch.view_out.clone().or_else(|| launch.scene.iter().any(|s| s == "database-window-sample").then(|| (resources::ResourceWindow::Databases { sample: true }, "local".into()))),
            login: chat_login::Login::with_scene(launch.scene.iter().find_map(|s| s.strip_prefix("login:")).map(str::to_owned)),
            cancelling: None,
            usage_for: None,
            failure: None,
            pending: false,
            draft_options: ChatOptions::default(),
            drafts: Default::default(),
            voice: voice::Voice::load(),
            composer,
            search,
            model_search,
            host_search,
            package,
            skin,
            backdrop: None,
            scene_frame: None,
            scene_open: None,
            scene_hovered: None,
            scene_down: false,
            start_draft,
            launch_start: false,
            // (a snapshot waits on one of its own: its scene opened, the window settled)
            ready_file: std::env::var_os("BAUDE_READY_FILE")
                .map(PathBuf::from)
                .or_else(|| launch.snapshot.as_ref().map(|p| p.with_extension("ready"))),
            area: area::Area::default(),
            applied_theme: None,
            pending_theme: None,
            pending_scene: None,
            main_entries: Default::default(),
            scene_path: None,
            expanded: BTreeSet::new(),
            overlay_focus: cx.focus_handle(),
            root_focus: cx.focus_handle(),
            drawn_focus: Default::default(),
            dialog_took: None,
            bot_pictures: BTreeMap::new(),
            bot_fetching: BTreeSet::new(),
            dots: Default::default(),
            dots_ticking: Default::default(),
            line_ticking: Default::default(),
            line_step: Default::default(),
            find: None,
            inbox_inputs: Default::default(),
            view: ViewState::default(),
        };
        #[cfg(feature = "snapshot")]
        if shell.scene_voice_widget.as_deref() == Some("sessions") {
            shell.model_search.update(cx, |search, cx| search.set_value("transcription", window, cx));
        }
        shell.voice.scene_connection = launch.scene.iter().find_map(|s| baude_voice::Connection::scene(s.strip_prefix("voice:")?));
        #[cfg(feature = "snapshot")]
        for scene in &launch.scene {
            if let Some(path) = scene.strip_prefix("voice:viewer-mic:") {
                shell.scene_viewer_mic(path, window, cx);
            } else if scene == "voice:escape-image" {
                shell.scene_escape_media(None, window, cx);
            } else if let Some(path) = scene.strip_prefix("voice:escape-media:") {
                shell.scene_escape_media(Some(path), window, cx);
            } else if let Some(path) = scene.strip_prefix("voice:recording:") {
                shell.scene_recording(path, window, cx);
            } else if scene == "voice:click-media" {
                shell.scene_click_media(window, cx);
            } else if scene == "voice:attached" {
                shell.scene_attached(window, cx);
            } else if scene == "select-edge" {
                shell.scene_select_edge(window, cx);
            } else if scene == "select-edge:frame" {
                shell.scene_in_frame(Self::scene_select_edge, window, cx);
            } else if scene == "copy-tools" {
                shell.scene_copy_tools(window, cx);
            } else if scene == "copy-tools:frame" {
                shell.scene_in_frame(Self::scene_copy_tools, window, cx);
            } else if scene == "copy-tools:meta" {
                shell.scene_copy_meta(Self::scene_copy_tools, window, cx);
            } else if scene == "copy-tags" {
                shell.scene_copy_tags(window, cx);
            } else if scene == "copy-tags:frame" {
                shell.scene_in_frame(Self::scene_copy_tags, window, cx);
            } else if scene == "copy-tags:meta" {
                shell.scene_copy_meta(Self::scene_copy_tags, window, cx);
            } else if scene == "voice:files-picture" {
                shell.scene_files_picture(window, cx);
            } else if scene == "voice:send-on" {
                shell.scene_send_on(false, window, cx);
            } else if scene == "voice:send-on:viewer" {
                shell.scene_send_on(true, window, cx);
            } else if scene == "voice:send-on:frame" {
                shell.scene_in_frame(|shell, window, cx| shell.scene_send_on(false, window, cx), window, cx);
            } else if scene == "voice:send-on:viewer:frame" {
                shell.scene_in_frame(|shell, window, cx| shell.scene_send_on(true, window, cx), window, cx);
            } else if scene == "voice:enter-sends" {
                shell.scene_enter_sends(window, cx);
            } else if scene == "voice:enter-sends:frame" {
                shell.scene_in_frame(Self::scene_enter_sends, window, cx);
            } else if scene == "voice:frame-links" {
                shell.scene_in_frame(Self::scene_frame_links, window, cx);
            } else if scene == "voice:frame-keys" {
                shell.scene_in_frame(Self::scene_frame_keys, window, cx);
            } else if scene == "voice:web-picture" {
                shell.scene_web_picture(window, cx);
            } else if scene == "voice:click-media:frame" {
                shell.scene_click_media_frame(window, cx);
            }
        }
        #[cfg(feature = "snapshot")]
        shell.scene_dictation_restart(window, cx);
        #[cfg(feature = "snapshot")]
        shell.scene_unfinished(window, cx);
        #[cfg(feature = "snapshot")]
        shell.scene_update_start(window, cx);
        #[cfg(feature = "snapshot")]
        if let Some(chat) = launch.scene.iter().find_map(|s| s.strip_prefix("voice:send-timing")) {
            shell.scene_send_timing(chat, window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(spec) = launch.scene.iter().find_map(|s| s.strip_prefix("send-file:")) {
            shell.scene_attach_file(spec.to_owned(), window, cx);
        }
        #[cfg(feature = "snapshot")]
        if launch.scene.iter().any(|s| s == "ask-file:shown") {
            shell.scene_ask_file(window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(spec) = launch.scene.iter().find_map(|s| s.strip_prefix("stream:")) {
            shell.scene_stream(spec.to_owned(), window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(spec) = launch.scene.iter().find_map(|s| s.strip_prefix("new-host:")) {
            shell.scene_new_host(spec.to_owned(), window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(step) = launch.scene.iter().find_map(|s| s.strip_prefix("names:")) {
            shell.scene_names(step.to_owned(), window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(steps) = launch.scene.iter().find_map(|s| s.strip_prefix("notes:")) {
            shell.scene_notes(steps.to_owned(), window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(case) = launch.scene.iter().find_map(|s| s.strip_prefix("voice:send-edge:")) {
            shell.scene_send_edge(case.to_owned(), window, cx);
        }
        #[cfg(feature = "snapshot")]
        if let Some(case) = launch.scene.iter().find_map(|s| s.strip_prefix("voice:lost-answer:")) {
            shell.scene_lost_answer(case.to_owned(), window, cx);
        }
        if let Some((meta, gesture)) = launch.scene.iter().find_map(|s| {
            let state = s.strip_prefix("voice:")?;
            let gesture = baude_voice::Dictation::scene(state.strip_prefix("meta-").unwrap_or(state))?;
            Some((state.starts_with("meta-"), gesture))
        }) {
            shell.voice.dictating_meta = meta;
            shell.voice.dictation = Some(gesture);
            shell.scene_busy = !meta && launch.chat.is_some();
            if shell.voice.dictation.as_ref().is_some_and(|d| d.listening()) {
                shell.voice.dictation_owner = shell.box_key();
                shell.watch_dictation(shell.composer.clone(), window, cx);
            }
        }
        #[cfg(feature = "snapshot")]
        if let Some(state) = launch.scene.iter().find_map(|s| s.strip_prefix("voice:wrap-")) {
            shell.wrap_scene(state, window, cx);
        }
        #[cfg(feature = "snapshot")]
        if launch.scene.iter().any(|s| s == "voice:long-draft") {
            shell.composer.update(cx, |input, cx| {
                let text = (1..=16).map(|i| format!("Line {i}. Please keep the notes in their original order."))
                    .collect::<Vec<_>>().join("\n");
                input.set_transcript(text, window, cx);
            });
        }
        #[cfg(feature = "snapshot")]
        if launch.scene.iter().any(|s| s == "voice:typed-configure") {
            shell.composer.update(cx, |input, cx| input.set_transcript("Keep this draft when I change models.".into(), window, cx));
            shell.voice.menu = true;
        }
        if launch.scene.iter().any(|s| s == "voice:hold-configure") {
            shell.voice.menu = true;
            shell.scene_busy = true;
        }
        shell.voice.drawer = shell.voice.dictating_meta || launch.scene.iter().any(|s| matches!(s.as_str(), "voice:meta-shell" | "voice:quad-meta" | "voice:meta-working" | "voice:meta-typed") || s.starts_with("voice:wrap-meta-"));
        #[cfg(feature = "snapshot")]
        if launch.scene.iter().any(|s| s == "meta-changes") {
            shell.meta.journal.sample_turns();
        }
        #[cfg(feature = "snapshot")]
        {
            shell.meta.scene_yes = launch.scene.iter().any(|s| s == "meta-yes");
        }
        if launch.scene.iter().any(|s| s == "voice:meta-form") {
            shell.voice.drawer = true;
            shell.sidebar = false;
            let _ = frontend_gpui::meta_forms::MetaFormsOps::meta_form_open(&mut shell, "scene", "new_group", &Default::default(), window, cx);
        }
        if launch.scene.iter().any(|s| s == "voice:meta-working") {
            shell.sidebar = false;
            shell.meta.pending.begin("Open a new terminal on the right", 0);
        }
        if launch.scene.iter().any(|s| s == "voice:meta-typed") {
            shell.sidebar = false;
            shell.meta.input.update(cx, |input,cx| input.set_value("Open a new terminal on the right", window, cx));
        }
        // (Meta's last reply long: three lines of it over the shell's box, Show more for the rest)
        if launch.scene.iter().any(|s| s == "voice:meta-reply") {
            shell.sidebar = false;
            shell.voice.drawer = true;
            shell.meta.blocks = Rc::new(vec![std::sync::Arc::new(client_core::history::ChatBlock::Reply(
                "Opened a terminal on the right and split the chat beside it.\nThe terminal starts in the project folder, with the same shell as your other terminals.\nThe chat kept its place; drag the gutter to resize either side.\nSay \"close the terminal\" to put it back, or \"swap them\" to move the chat right.".into(),
            ))]);
        }
        if launch.scene.iter().any(|s| s == "voice:meta-page") {
            shell.aside = Some(Aside::Meta);
        }
        shell.disclosed.extend(disclosed_scene);
        #[cfg(feature = "snapshot")]
        disclosure_probe::of(&launch.scene, cx.entity().downgrade());
        #[cfg(feature = "snapshot")]
        if let Some(past) = launch.scene.iter().find_map(|s| s.strip_prefix("summary:")?.parse().ok()) {
            Self::summary_scene(past, cx);
        }
        // (open-tool:ID, a scene's: that call's Output open in the chat shown, as a click on its Output does)
        shell.disclosed.extend(
            launch.scene.iter().filter_map(|s| s.strip_prefix("open-tool:")).map(|id| (id.to_owned(), true)),
        );
        // (quitting: the open chat's box saved to its host, and a moment given for the save to go)
        cx.on_app_quit(|this, cx| {
            this.send_unsent();
            this.leave_draft(cx);
            // (the open chat's transcript kept for the next run (P644))
            if let Some(chat) = &this.attached {
                client_core::mirror::keep_now(&this.network, chat);
            }
            let timer = cx.background_executor().timer(Duration::from_millis(400));
            async move { timer.await }
        })
        .detach();
        if client_core::unsaved_pages::any() {
            side_panel::memory::pane(&mut shell, cx);
        }
        // (the Memory and Shared pages' writing saved as the app quits, not left to their debounce)
        cx.on_app_quit(|this, cx| {
            this.stop_pages(cx);
            async {}
        })
        .detach();
        // (the restart-watch scene: the rebuild watch on in a scene too, rust/scenes/restart-waits.sh's)
        if launch.scene.iter().any(|s| s == "restart-watch") {
            shell.watch_rebuilds(window, cx);
        }
        // (not under a screenshot or a scene: a build landing mid-run would restart it)
        if shell.ready_file.is_none() && !shell.scene_still {
            shell.watch_rebuilds(window, cx);
            // (not a window made for one view moved out of another: a chat isn't its to open)
            #[cfg(target_os = "macos")]
            if launch.view_out.is_none() {
                let (weak, handle) = (cx.weak_entity(), window.window_handle());
                let (runtime, network) = (shell.runtime.clone(), shell.network.clone());
                let another = move |chat: HostItem, cx: &mut App| {
                    let package = match frontend_gpui::theme::load(None) {
                        Ok(package) => package,
                        Err(error) => return eprintln!("baude: the theme: {error}"),
                    };
                    let bounds = WindowBounds::Windowed(Bounds::centered(None, size(px(1250.), px(760.)), cx));
                    let launch = Launch { chat: Some(chat.id), ..Launch::default() };
                    open_shell(launch, package, runtime.clone(), network.clone(), bounds, cx).detach();
                };
                frontend_gpui::notices::join(&frontend_gpui::notices::BAUDE, handle, move |chat, cx| Self::open_told(&weak, handle, chat, cx), another, cx);
            }
        }
        md_links::install(cx.entity().downgrade(), window.window_handle().window_id(), cx);
        shell.side.frame.open_settings(); // (the width a drag left the panel: panel_width)
        if let Some(id) = launch.chat {
            // the host is known by its id once reached: picked then (refresh)
            view.selected_chat = Some(HostItem {
                host: String::new(),
                id,
            });
        }
        // (Archived folded till it's opened)
        view.folded_groups.insert("archived".to_owned());
        shell.view = view;
        if shell.scene_provider {
            shell.menu = Some(Menu::Provider);
            let apple = launch.scene.iter().any(|s| s.ends_with(":apple"));
            shell.draft_options.model = Some(if apple { "apple" } else { "ollama/sample" }.into());
        }
        // (new-model:VALUE: a new session's model picked)
        if let Some(value) = launch.scene.iter().find_map(|s| s.strip_prefix("new-model:")) {
            shell.draft_options.model = Some(value.to_owned());
        }
        shell.area.scene = launch.open.clone().or_else(|| shell.scene_health.then(|| "health".into())).map(|o| (o, std::time::Instant::now()));
        shell.follow_settings(cx);
        // (a theme given at launch stays till another's picked in Settings: the one settings.json says now taken as
        // applied, so settings_changed doesn't put it over the launch's)
        if launch.theme.is_some() {
            shell.applied_theme = shell.area.settings.theme.clone();
        }
        shell.restored_drafts(launch.new_session.clone(), window, cx);
        shell.put_unfinished(std::mem::take(&mut launch.unfinished), window, cx);
        shell.resume_unanswered(app_dialogs::take_unanswered(), cx);
        if let Some(kept) = launch.dictation.clone() {
            shell.resume_dictation(kept, window, cx);
        }
        // (what sender_face reads, from the start: Bots known before any picture's come)
        view::keep_faces(&shell.network, &shell.bot_pictures);
        if let Some(step) = cycle_probe::scroll_cost(&launch.scene) {
            Self::scroll_cost(step, cycle_probe::after(&launch.scene), window.window_handle(), cx);
        }
        if let Some(step) = bar_probe::step(&launch.scene) {
            Self::bar_cost(step, cycle_probe::after(&launch.scene), window.window_handle(), cx);
        }
        if let Some(by) = bar_probe::scrolled(&launch.scene) {
            Self::bar_scrolled(by, cycle_probe::after(&launch.scene), window.window_handle(), cx);
        }
        Self::panels_scene(&launch.scene, window.window_handle(), cx);
        shell.side.scene_running = panels_scene::running(&launch.scene);
        if let Some(rounds) = switch_probe::rounds(&launch.scene) {
            Self::switch_chats(rounds, &launch.scene, window.window_handle(), cx);
        }
        if let Some(rounds) = cycle_probe::rounds(&launch.scene).or(cycle_probe::rest(&launch.scene).map(|_| 0)) {
            Self::cycle_chats(rounds, &launch.scene, window.window_handle(), cx);
        }
        // (the site looked at for a newer Baude, every 5 minutes; update-bar: one shown as ready, nothing downloaded)
        // (the Inbox's Dismissed section as it was left; inbox-dismissed:open: opened)
        shell.view.dismissed_inbox_open = shell.area.settings.inbox_dismissed_open.unwrap_or(false);
        // (inbox-search:WORDS: the Inbox searched for them, as if typed in its search)
        if let Some(words) = launch.scene.iter().find_map(|s| s.strip_prefix("inbox-search:")) {
            shell.view.inbox_query = words.to_owned();
        }
        // (Asks · Pictures as it was left; inbox-pictures: Pictures)
        shell.view.inbox_pictures = shell.area.settings.inbox_view.as_deref() == Some("pictures")
            || launch.scene.iter().any(|s| s == "inbox-pictures");
        // (a restart's panes: looked for as the window's drawn, so it's drawn each second till they're all back)
        if shell.restoring.is_some() {
            cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let waiting = weak.update(cx, |this: &mut Shell, cx| {
                        cx.notify();
                        this.restoring.is_some()
                    });
                    if !waiting.is_ok_and(|w| w) {
                        break;
                    }
                }
            })
            .detach();
        }
        // (a restart's Inbox: its page shown again at once; its asks' tabs once its hosts have said them, looked for
        // every second till RESTORE_WAIT's up (inbox.rs put_inbox))
        if let Some(state) = launch.inbox.clone() {
            shell.view.inbox_open |= state.shown;
            shell.inbox_inputs.restoring = Some((state, std::time::Instant::now()));
            cx.spawn(async move |weak, cx| {
                loop {
                    cx.background_executor().timer(Duration::from_secs(1)).await;
                    let Ok(waiting) = weak.update(cx, |this: &mut Shell, cx| {
                        let now = client_core::rt::now();
                        // (every ask, whatever the Inbox's filters: one it had open is put back even if they hide it)
                        let none = std::collections::BTreeSet::new();
                        let filters = client_core::inbox::Filters { query: "", bots: &none, hosts: &none };
                        let inbox = this.network.read(|app| client_core::inbox::inbox(app, &filters, now));
                        this.put_inbox(&inbox, cx);
                        this.inbox_inputs.restoring.is_some()
                    }) else { break };
                    if !waiting {
                        break;
                    }
                }
            })
            .detach();
        }
        if launch.scene.iter().any(|s| s == "inbox-dismissed:open") {
            shell.view.dismissed_inbox_open = true;
        }
        // (tables-unwrapped: tables start with each cell on one line, their wrap button shown)
        if launch.scene.iter().any(|s| s == "tables-unwrapped") {
            gpui_kit::text::set_tables_unwrapped(true);
        }
        if launch.scene.iter().any(|s| s == "update-failed") {
            app_update::preview_failed();
        }
        // (suite:ok, suite:broken: Show in Applications on, every app opening, or Record not)
        if let Some(state) = launch.scene.iter().find_map(|s| s.strip_prefix("suite:")) {
            settings_view::SUITE_SCENE.set(Some(state == "ok"));
        }
        // (update-bar-unverified: one whose checksum couldn't be checked)
        if let Some(s) = launch.scene.iter().find(|s| s.starts_with("update-bar")) {
            app_update::preview(s != "update-bar-unverified");
        } else if launch.snapshot.is_none() {
            shell.watch_updates(cx);
        }
        // (search:TEXT: TEXT typed in the sidebar's search, as typing would)
        if let Some(text) = launch.scene.iter().find_map(|s| s.strip_prefix("search:")) {
            let search = shell.search.clone();
            search.update(cx, |input, cx| input.set_value(text.to_owned(), window, cx));
            shell.view.sidebar_query = text.to_owned();
        }
        // (file:PATH: a file opened as a click on it in Files would: a picture large among its folder's)
        if let Some(path) = launch.scene.iter().find_map(|s| s.strip_prefix("file:")) {
            shell.side.files.update(cx, |files, _| files.open_file(path));
        }
        // (as GTK's scene: Meta's page opened and TEXT asked of it, once its host's there)
        let scenes = |of: &str| launch.scene.iter().filter_map(|s| s.strip_prefix(of).map(str::to_owned)).collect::<Vec<_>>();
        shell.meta.scene_ask = scenes("meta:");
        shell.meta.scene_then = scenes("meta-then:");
        if !shell.meta.scene_ask.is_empty() {
            shell.aside = Some(Aside::Meta);
            // (looked at till they've all been done: nothing else may change once one's answered)
            cx.spawn(async move |weak, cx| {
                let left = |this: &mut Self, cx: &mut Context<Self>| {
                    this.meta_refresh(cx);
                    !(this.meta.scene_ask.is_empty() && this.meta.scene_then.is_empty())
                };
                while weak.update(cx, left).unwrap_or(false) {
                    cx.background_executor().timer(Duration::from_millis(200)).await;
                }
            })
            .detach();
        }
        // (draft:TEXT: TEXT in the chat's box, not sent, the caret at its end)
        if let Some(text) = launch.scene.iter().find_map(|s| s.strip_prefix("draft:")) {
            let text = text.replace("\\n", "\n");
            shell.composer.update(cx, |input, cx| {
                input.set_value(text.clone(), window, cx);
                input.set_cursor(text.len(), window, cx);
            });
        }
        // (meta-draft:TEXT: TEXT in Meta's box, not sent)
        if let Some(text) = launch.scene.iter().find_map(|s| s.strip_prefix("meta-draft:")) {
            let text = text.replace("\\n", "\n");
            shell.meta.input.update(cx, |input, cx| input.set_value(text, window, cx));
            shell.aside = Some(Aside::Meta);
        }
        shell.meta_connect(cx);
        shell.show_picked_chats(cx);
        shell.settings_changed(cx);
        if let Some(path) = launch.theme.clone() {
            shell.start_scene(path, window, cx);
        }
        shell.refresh(cx);
        // (a Bot of this Mac's browser hosted here as its host asks: emission/host.rs; only a Bot of this Mac's own
        // host's, or its chats' own browser, "chats": another host's is its machine's)
        #[cfg(target_os = "macos")]
        {
            let network = shell.network.clone();
            frontend_gpui::emission::host::start(
                window.window_handle(),
                move |bot| {
                    bot == "chats"
                        || network.read(|state| {
                            state.hosts.remotes.values().any(|r| r.mine() && r.chats.iter().any(|c| c.id == bot))
                        })
                },
                cx,
            );
        }
        shell
    }

    fn link_base(&self) -> Option<md_links::Base> {
        // (paths in replies linked against the open chat's folder, while it's on this machine; a chat on another host's
        // HTML pages against its host and chat, to be served through it: BaudeInternal#695)
        let folder = self.current().and_then(|c| c.cwd.clone().flatten()).map(PathBuf::from);
        self.link_base_of(self.view.selected_chat.as_ref()?, folder)
    }

    /// The same of any chat, by its folder.
    fn link_base_of(&self, chat: &HostItem, folder: Option<PathBuf>) -> Option<md_links::Base> {
        if chat.host.is_empty() || chat.id.is_empty() {
            return None;
        }
        if self.frame.local.as_deref() == Some(chat.host.as_str()) {
            return folder.map(md_links::Base::Here);
        }
        let home = self.network.read(|app| app.hosts.remotes.get(&chat.host)?.info.as_ref()?.home.clone()).map(PathBuf::from);
        Some(md_links::Base::Remote { host: chat.host.clone(), session: chat.id.clone(), folder, home })
    }

    /// The open chat's host and folder: whose pull requests a bare #12 is one of, and who's asked where one stands.
    fn pull_place(&self) -> Option<(String, String)> {
        let chat = self.view.selected_chat.as_ref().filter(|c| !c.host.is_empty())?;
        Some((chat.host.clone(), self.current()?.cwd.clone().flatten()?))
    }

    /// Reads what the window shows out of the network, attaches the open chat, and redraws.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        #[cfg(feature = "snapshot")]
        if self.area.scene.as_ref().is_some_and(|(scene, _)| matches!(scene.as_str(), "menu-neon" | "menu-neon:soon"))
            && let Some(chat) = self.view.selected_chat.as_ref()
        {
            self.network.scene_neon(chat);
        }
        self.follow_host_ids(cx);
        let here = self.cwd.clone();
        let picked_new = self.picked_new_host();
        let scene_health = self.scene_health;
        let (meta, meta_chats) = (self.meta.chat(), self.area.settings.meta_chats.clone().unwrap_or_default());
        // (the left bar's lists as they were, if nothing they're made of has changed: most of what comes is an agent's
        // words. Not while a New session's row is put among them, below)
        let mut kept = self.listed_by.take().filter(|_| self.pending_parent.is_none() && !scene_health)
            .map(|by| (by, std::mem::take(&mut self.frame.groups), std::mem::take(&mut self.frame.row_tips)));
        let mut listed_by = None;
        let frame = self.network.read(|state| {
            let local = state
                .hosts
                .here_alive()
                .map(|remote| remote.key.clone())
                .or_else(|| {
                    state
                        .hosts
                        .remotes
                        .values()
                        .find(|remote| remote.mine())
                        .map(|remote| remote.key.clone())
                });
            // a chat asked for by id alone: on whichever host lists it
            if let Some(chat) = self
                .view
                .selected_chat
                .as_mut()
                .filter(|chat| chat.host.is_empty())
            {
                if let Some(remote) = state
                    .hosts
                    .remotes
                    .values()
                    .find(|r| r.chats.iter().any(|c| c.id == chat.id))
                {
                    chat.host = remote.key.clone();
                    // A launch by id resolves in place, bypassing open_chat.
                    if self.draft_put.is_none() && self.composer.read(cx).value().is_empty()
                        && let Some(saved) = self.drafts.get(chat)
                    {
                        self.draft_put = Some(saved.to_string());
                    }
                }
            }
            let selected = self
                .view
                .selected_chat
                .clone()
                .filter(|chat| !chat.host.is_empty());
            // (the subscription-exhausted scene: the chat shown's subscription out, as its host would list it)
            let scene_exhausted = self.scene_sub_exhausted.map(|secs| client_core::when::now() + secs);
            let exhaust = |mut chat: Session| {
                if let Some(at) = scene_exhausted {
                    chat.account_exhausted = Some(true);
                    chat.account_resets = serde_json::Number::from_f64(at).map(Some);
                }
                chat
            };
            let current = selected.as_ref().and_then(|chat| {
                let remote = state.hosts.remotes.get(&chat.host)?;
                remote
                    .chats
                    .iter()
                    .find(|row| row.id == chat.id)
                    .cloned()
                    .or_else(|| remote.attached.get(&chat.id)?.session.clone())
            })
            .map(exhaust);
            let cwd = current
                .as_ref()
                .and_then(|chat| chat.cwd.clone().flatten())
                .or(here);
            let here_item = cwd.map(|folder| HostItem {
                host: selected
                    .as_ref()
                    .map(|chat| chat.host.clone())
                    .or_else(|| local.clone())
                    .unwrap_or_default(),
                id: folder,
            });
            let mut problems = Vec::new();
            let mut local_health = None;
            let host_lines = state
                .hosts
                .remotes
                .values()
                .map(|remote| {
                    let label = remote.label().unwrap_or(&remote.key).to_owned();
                    // (stopping or restarting, how far along (P253-1): said as it goes, in place of its link's state,
                    // the health light lit for it; this machine's as the Daemon)
                    let stopping = (!remote.deactivated)
                        .then(|| remote.said_stopping(if remote.mine() { "Daemon" } else { label.as_str() }))
                        .flatten()
                        .or_else(|| {
                            let (left, total) = self.scene_stopping.filter(|_| remote.mine())?;
                            Some(client_core::hosts::stopping_line("Daemon", false, Some(left), Some(total)))
                        });
                    if let Some(said) = &stopping {
                        problems.push(said.clone());
                    }
                    let link = stopping.or_else(|| {
                        let said = remote.in_the_way(&label)?;
                        if matches!(remote.link, LinkState::Disconnected(_)) && (!remote.mine() || remote.chats.is_empty()) {
                            problems.push(said.clone());
                        }
                        Some(said)
                    });
                    // (a subscription out on it, once however many of its chats run on it (P765): the status light's)
                    let outs: std::collections::BTreeSet<String> = remote
                        .chats
                        .iter()
                        .filter_map(client_core::chat::subscription_out)
                        .chain(current.as_ref().filter(|c| scene_exhausted.is_some() && remote.chats.iter().any(|r| r.id == c.id)).and_then(client_core::chat::subscription_out))
                        .collect();
                    for said in outs {
                        problems.push(format!("{label}: {said}"));
                    }
                    // (this machine's host's health: the light's own list (local_health); another's, a line each)
                    if let Some(health) = remote.info.as_ref().and_then(|info| info.health.as_ref())
                    {
                        if remote.mine() {
                            local_health = Some((label.clone(), health.clone()));
                        } else {
                            for item in &health.items {
                                let text = desktop::health_item_label(item);
                                problems.push(format!("{label}: {text}"));
                            }
                        }
                    }
                    match link {
                        Some(link) => format!("{label}: {link}"),
                        None => label,
                    }
                })
                .collect();
            let preferred = selected
                .as_ref()
                .map(|chat| chat.host.as_str())
                .or(picked_new.as_deref())
                .or(local.as_deref());
            let by = desktop::ListedBy::of(state, &self.view, here_item.as_ref(), meta.as_ref(), &meta_chats);
            let (groups, row_tips) = match kept.take() {
                Some((was, groups, tips)) if was == by => (groups, tips),
                _ => {
                    let groups = desktop::sidebar_groups(state, &self.view, here_item.as_ref(), &[]);
                    let tips = desktop::row_tips(state, &self.view, &groups);
                    (groups, tips)
                }
            };
            listed_by = Some(by);
            if scene_health {
                local_health = Some(("Studio".into(), desktop::health_scene()));
            }
            let frame = Frame {
                row_tips,
                groups,
                hosts: host_filter::host_list(state, host_filter::Listed::WithChats),
                new_hosts: host_filter::host_list(state, host_filter::Listed::Reached),
                host_lines,
                // (and the groups made in settings, empty or not, as GTK's: desktop::filter_groups)
                all_groups: desktop::filter_groups(state, &self.area.settings),
                models: if self.scene_digest_models {
                    ModelChoices::offered_with(state, preferred, &client_core::models::digest_scene())
                } else {
                    ModelChoices::offered(state, preferred)
                },
                local,
                current,
                problems,
                local_health,
            };
            frame
        });
        if let (Some(chat), Some(listed)) = (self.view.selected_chat.as_ref(), frame.current.as_ref()) {
            self.mode_changes.listed(chat, listed.mode.as_ref().and_then(Option::as_deref).unwrap_or("default"),
                listed.next_permission_mode.as_deref());
        }
        self.frame = frame;
        self.check_sidebar_dirs(cx);
        // (a subscription's exhaustion resetting: looked at again then, at most an hour on)
        let next = self.network.read(|state| {
            client_core::chat::next_reset(state.hosts.remotes.values().flat_map(|r| r.chats.iter()))
        });
        match next {
            None => self.reset_watch = None,
            Some(at) if self.reset_watch.as_ref().is_some_and(|(was, _)| *was == at) => {}
            Some(at) => {
                let wait = (at - client_core::when::now()).clamp(1., 3600.) + 1.;
                let task = cx.spawn(async move |this, cx| {
                    cx.background_executor().timer(std::time::Duration::from_secs_f64(wait)).await;
                    let _ = this.update(cx, |this, cx| {
                        this.reset_watch = None;
                        this.refresh(cx);
                        cx.notify();
                    });
                });
                self.reset_watch = Some((at, task));
            }
        }
        self.meta_refresh(cx);
        // (its other chat wells, beside it and in its frames)
        self.refresh_wells(cx);
        self.agent_panes_read(cx);
        self.outgoing_seen();
        // (Meta's own conversations: its page's, not the left bar's)
        let meta_now = self.meta.chat();
        desktop::hide_meta_chats(&mut self.frame.groups, meta_now.as_ref(), &meta_chats);
        self.listed_by = listed_by.filter(|_| self.pending_parent.is_none() && meta_now == meta);
        self.read_mesh_lines();
        // (a right-click → New session being written: grey where it'll be, titled as its first words will title it,
        // till it's sent and its host lists it: desktop::place_pending, as GTK's)
        // (as a right-click → New session would: the launch's own new chat started under it, as its child (its model,
        // effort and subscription: C-67's picker on its parent's); once its host lists the parent, before that start)
        if self.start_draft
            && let Some(host) = self.frame.local.clone()
            && let Some(id) = self.scene_pending.clone()
            && let item = (HostItem { host, id })
            && let Some(child) = self.network.read(|app| client_core::chat::ChildOf::of(app, &item))
        {
            self.scene_pending = None;
            self.new_child = Some(child);
            self.new_parent = Some(item);
        }
        if let Some(parent) = self.pending_parent.clone() {
            // (gone once the chat it began is listed as sent, or once another chat's open; kept while it's starting)
            let gone = self.pending_chat.as_ref().is_some_and(|started| {
                self.view.selected_chat.as_ref() != Some(started)
                    || self.network.read(|app| {
                        app.hosts
                            .remotes
                            .get(&started.host)
                            .and_then(|r| r.chats.iter().find(|c| c.id == started.id))
                            .is_some_and(|c| c.draft != Some(true))
                    })
            });
            if gone {
                self.pending_chat = None;
                self.pending_parent = None;
            } else {
                let typed = self.composer.read(cx).value().to_string();
                if let Some(chat) = &self.pending_chat {
                    for group in &mut self.frame.groups {
                        group.rows.retain(|row| !row.unsaved || row.host != chat.host || row.chat.id != chat.id);
                    }
                }
                desktop::place_pending(&mut self.frame.groups, &parent, &typed);
            }
        }
        self.take_history(self.active_well(), cx);
        md_links::set_base(self.link_base());
        self.forget_answered_asks();
        self.forget_reply();
        self.open_asked_runs();
        self.keep_attached(cx);
        self.follow_lost(cx);
        self.follow_apart(cx);
        self.keep_draft(cx);
        self.tell_desktop(cx);
        self.tell_usage_alerts(cx);
        self.fetch_bot_pictures(cx);
        if self.start_draft
            && let Some(local) = self.frame.local.clone()
            && self
                .frame
                .hosts
                .iter()
                .any(|host| host.remote == local && host.alive)
        {
            self.start_draft = false;
            // (the launch's own new chat, here at once; to the host kept picked beside New session as that's reached)
            let picked = self.new_host.replace(local);
            // (the launch's own new chat: a page opened meanwhile (Ongoing Feedback, Meta) stays where it is)
            self.launch_start = true;
            self.start(self.cwd.clone(), cx);
            self.new_host = picked;
            self.draft_to = self.picked_new_host().filter(|_| !self.folder_given).map(|host| DraftTo::new(None, host));
        }
        self.follow_pick(cx);
        self.finish_provider_moves(cx);
        if let Some(key) = self.scene_pick_model.take_if(|key| {
            self.view.selected_chat.is_some() && self.frame.current.is_some() && self.frame.models.models.iter().any(|m| m.key == *key)
        }) {
            self.pick_header_model(key, cx);
        }
        self.maybe_ready(cx);
        // (the open chat's subagents and processes read as they come, the panel shown or not: the status bar's count)
        // (and the subagents it lists, kept for the cards' View; a card that loses its Output measured again)
        let agents: BTreeSet<String> = side_panel::lists::with(self, cx, |chat, listing, _| {
            chat.work.agent_rows(listing).into_iter().map(|r| r.id).collect()
        })
        .unwrap_or_default();
        if agents != self.known_agents {
            self.known_agents = agents;
            self.list.remeasure();
        }
        self.read_task_outputs(cx);
        // (the open chat's Signal: its two switches, and the replies it links)
        side_panel::signal::window(self, cx);
        // (the Shared page open with no notebook found yet, a host come back: looked for again)
        if self.aside == Some(Aside::Shared) && self.shared_target.is_none() && !self.frame.hosts.iter().all(|h| !h.alive) {
            self.show_shared(cx);
        }
        cx.notify();
    }

    /// Fetch profile pictures for any listed Bot across the mesh whose picture stamp isn't cached yet.
    fn fetch_bot_pictures(&mut self, cx: &mut Context<Self>) {
        let wanted: Vec<(String, String, String)> = self
            .frame
            .groups
            .iter()
            // (a Bot's, wherever it's listed, and a sub-Bot's under it: its picture small before its name)
            .flat_map(|g| g.rows.iter())
            .filter_map(|r| {
                let stamp = r
                    .chat
                    .bot
                    .as_ref()?
                    .as_ref()?
                    .picture
                    .as_ref()?
                    .as_ref()?
                    .to_string();
                Some((r.host.clone(), r.chat.id.clone(), stamp))
            })
            // (and every Bot Forward… lists, on any host, the left bar showing it or not)
            .chain(
                self.network
                    .read(client_core::inboxask::forward_bots)
                    .into_iter()
                    .filter_map(|b| Some((b.host, b.session, b.picture?))),
            )
            .filter(|key| !self.bot_pictures.contains_key(key) && !self.bot_fetching.contains(key))
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        for key in wanted {
            let Some(client) = self.network.client(&key.0) else {
                continue;
            };
            self.bot_fetching.insert(key.clone());
            let sid = key.1.clone();
            let task = self.runtime.spawn(async move {
                let png = client.bot_picture(&sid).await.ok().flatten()?;
                frontend_gpui::skin::decode(&png)
            });
            cx.spawn(async move |weak, cx| {
                let image = task.await.ok().flatten();
                let _ = weak.update(cx, |this, cx| {
                    this.bot_fetching.remove(&key);
                    if let Some(image) = image {
                        this.bot_pictures.insert(key, image);
                        view::keep_faces(&this.network, &this.bot_pictures);
                        cx.notify();
                    }
                });
            })
            .detach();
        }
    }

    /// The open chat attached on its host (its transcript and live messages come): once per connection.
    /// Whether the chat's host lists it.
    fn listed(&self, chat: &HostItem) -> bool {
        self.network.read(|state| {
            state.hosts.remotes.get(&chat.host).is_some_and(|remote| {
                remote.chats.iter().any(|c| c.id == chat.id)
                    || remote.attached.contains_key(&chat.id)
            })
        })
    }

    /// A chat well's message box watched: Enter is a new line, ⌘↵ sends, typing kept by the chat's host.
    fn watch_composer(composer: &Entity<InputState>, window: &mut Window, cx: &mut Context<Self>) {
        // Enter is a new line; Ctrl+Enter (⌘Enter) sends, as composer.send says
        // A detached well belongs to its own window, while the Shell
        // entity remains registered with the main one.
        let id = composer.entity_id();
        cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                return;
            }
            this.window_left();
            if this.composer.entity_id() == id {
                this.cancel_jump(cx);
            }
        }).detach();
        let shell = cx.weak_entity();
        window.subscribe(composer, cx, move |input, event: &InputEvent, window, cx| {
            let _ = shell.update(cx, |this, cx| {
                // (a well's box but the active one's: its events the active one's once it's clicked)
                if input.entity_id() != this.composer.entity_id() {
                    return;
                }
                if matches!(event, InputEvent::Blur) {
                    this.cancel_jump(cx);
                }
                // (⌘↵ in a busy chat: held, sent now; a repeat of the held key does nothing more)
                if matches!(event, InputEvent::PressEnter { secondary: true }) {
                    if this.jump_hold.is_some() {
                    } else if this.would_queue(cx) {
                        this.start_jump_hold(window, cx);
                    } else {
                        this.send(window, cx);
                    }
                }
                // (typing kept by the chat's host: a put of its own isn't typing; a send's emptying is the send's)
                if matches!(event, InputEvent::Change) {
                    let value = input.read(cx).value().to_string();
                    // Consume each committed edit, even if an IME commit leaves
                    // the visible text unchanged or a second key precedes paint.
                    let field = input.read(cx);
                    let (caret, edit) = (field.cursor(), field.last_edit());
                    this.slash_list_follow(&value, caret, Some(edit), cx);
                    // (a New session's grey row retitled as its first words change, only as they change it)
                    if this.pending_parent.is_some() {
                        let title = desktop::pending_title(&value);
                        if title != this.pending_title {
                            this.pending_title = title;
                            this.refresh(cx);
                        }
                    }
                    if this.bullets_making || this.draft_putting.take().is_some_and(|put| put == value) {
                    } else {
                        let sent = this.draft_sent.take();
                        this.draft_typed(sent.as_deref(), cx);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// The open chat's transcript taken in (only what came of it since: ChatHistory::update), and the list reshaped:
    /// opened at its end, an earlier page come in kept in place, a reply growing in place. A well's own, with its state
    /// swapped in (wells.rs), as the window's.
    fn take_history(&mut self, well: client_core::wells::WellId, cx: &mut Context<Self>) {
        let selected = self.view.selected_chat.clone().filter(|chat| !chat.host.is_empty());
        if let Some((chat, _)) = &self.reading_pages {
            if selected.as_ref() == Some(chat) {
                return;
            }
            self.reading_pages = None;
        }
        if let Some(chat) = selected {
            let fresh = self.history_key.as_ref() != Some(&chat);
            let empty = fresh.then(ChatHistory::default);
            let reader = empty.as_ref().unwrap_or(&self.history);
            let Some(snapshot) = self.network.read(|state| {
                let transcript = state.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
                Some(reader.snapshot(transcript))
            }) else {
                if fresh && self.history_key.is_some() {
                    self.history = Rc::new(ChatHistory::default());
                    self.history_key = None;
                    self.reshape(None);
                }
                return;
            };
            if let Some(empty) = empty {
                self.history = Rc::new(empty);
                self.history_key = Some(chat.clone());
            }
            if let Some(mut reader) = self.history.page_reader(&snapshot) {
                if fresh {
                    self.reshape(None);
                    self.list.set_follow_mode(gpui::FollowMode::Tail);
                }
                let token = Rc::new(());
                self.reading_pages = Some((chat.clone(), token.clone()));
                let source = Rc::downgrade(&self.history);
                cx.spawn(async move |weak, cx| {
                    let result = cx.background_executor().spawn(async move {
                        reader.apply_snapshot(snapshot);
                        reader
                    }).await;
                    let _ = weak.update(cx, |this, cx| {
                        let completed = this.with_well(well, |pane| {
                            if !pane.reading_pages.as_ref().is_some_and(|(_, t)| Rc::ptr_eq(t, &token)) {
                                return false;
                            }
                            pane.reading_pages = None;
                            if pane.view.selected_chat.as_ref() == Some(&chat)
                                && source.ptr_eq(&Rc::downgrade(&pane.history))
                                && pane.network.read(|state| state.hosts.remotes.get(&chat.host)
                                    .and_then(|host| host.transcripts.get(&chat.id))
                                    .is_some_and(|t| result.current_revision(t)))
                            {
                                pane.install_history(fresh, |history| {
                                    *history = Rc::new(result);
                                    true
                                });
                            }
                            true
                        });
                        // Pick up frames received while the worker was decoding.
                        if completed == Some(true) {
                            this.refresh(cx);
                            cx.notify();
                        }
                    });
                }).detach();
                return;
            }
            self.install_history(fresh, |history| Rc::make_mut(history).apply_snapshot(snapshot));
        }
    }

    fn install_history(&mut self, fresh: bool, apply: impl FnOnce(&mut Rc<ChatHistory>) -> bool) {

        let before = self.history.blocks.len();
        let (settled, rebuilds) = (self.history.settled(), self.history.rebuilds);
        let grew = apply(&mut self.history);
        let now = self.history.blocks.len();
        if fresh {
            // (opened at its newest, and kept there as it grows and as it's read again,
            // till it's scrolled up: back at its end, followed again; the list's tail following)
            self.reshape(None);
            self.list.set_follow_mode(gpui::FollowMode::Tail);
        } else if self.history.rebuilds != rebuilds {
            // (read again from the start, an earlier page come: every block may differ, but the newest are as they
            // were, so what's in sight is kept in sight: the same block, counted from the chat's end, at the same
            // place, as GTK's scroll anchoring. Reset to the top instead, the view jumped to the chat's start)
            // (the blocks that are as they were kept, matched from the end, so the list keeps what it measured and
            // only what's new is spliced in front: reset, every block was measured and laid out again, a frame of
            // 50-70 ms on each older page)
            // (and what's in sight kept in sight: the same block, counted from the chat's end, at the same place, as
            // GTK's scroll anchoring; the splice alone slipped where the first block held changed, a run of calls
            // joined across the page's edge)
            let (old, top) = (self.shown.len(), self.list.logical_scroll_top());
            let following = self.list.is_following_tail();
            self.reshape_rebuilt();
            if !following && old > 0 {
                let from_end = old.saturating_sub(top.item_ix);
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: self.shown.len().saturating_sub(from_end),
                    offset_in_item: top.offset_in_item,
                });
            }
        } else if grew {
            // (the blocks streaming in again too: a reply grows in place)
            self.reshape(Some(settled.min(before).min(now)));
        }
    }

    fn chat_open_error(&self) -> Option<&client_core::chat::ChatOpenError> {
        self.showing.as_ref()
            .filter(|shown| Some(&shown.chat) == self.view.selected_chat.as_ref())?
            .open_error.as_ref()
    }

    fn keep_attached(&mut self, cx: &mut Context<Self>) {
        // A blank draft or an unavailable destination must release the
        // old pane too. Other panes and voice calls keep their own holds.
        let leaving = if self.attached != self.view.selected_chat {
            self.attached.take().and_then(|previous| {
                let sent = leave_chat(&previous, &self.network, self.runtime.handle());
                // Only requests on the same connection need ordering.
                sent.filter(|_| self.view.selected_chat.as_ref().is_some_and(|next| next.host == previous.host))
            })
        } else {
            None
        };
        let Some(chat) = self
            .view
            .selected_chat
            .clone()
            .filter(|chat| !chat.host.is_empty())
        else {
            self.showing = None;
            return;
        };
        if self.showing.as_ref().is_none_or(|s| s.chat != chat) {
            self.showing = Some(showing::Showing::new(chat.clone(), &self.network));
            // (none of it held: its older pages, asked for before it was let go of, asked for again as it's scrolled up)
            if self.network.read(|app| app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?.held()).is_none() {
                self.fetching_older.retain(|(of, _)| *of != chat);
            }
        }
        let alive = self
            .frame
            .hosts
            .iter()
            .any(|host| host.remote == chat.host && host.alive);
        if !alive {
            if let Some(showing) = &mut self.showing {
                showing.attaching = None;
                showing.listed();
            }
            if self.attached.as_ref() == Some(&chat) {
                self.attached = None;
                held_attach(&chat, -1);
            }
            // (its host out of reach: what this machine kept of it, once there's its listing to go by)
            if self.listed(&chat)
                && let Some(showing) = &mut self.showing
            {
                showing.from_copy(self.runtime.handle());
            }
            return;
        }
        let (connection, relisted) = self.network.read(|app| {
            app.hosts.remotes.get(&chat.host).map_or((0, false), |r| (r.connection, r.state.chats_listed))
        });
        if self.attached.as_ref() == Some(&chat) {
            if self.showing.as_ref().is_some_and(|s| s.connection == connection) {
                return;
            }
            // (its host was lost and is back, or is reached another way, between two looks at it: that connection's
            // attachment went with it)
            self.attached = None;
            held_attach(&chat, -1);
        }
        // (one its host doesn't list: asked for a moment on, its list still coming in; the host having no such chat, said
        // once (chat_line), not asked again till it lists it or is connected to again)
        let listed = self.listed(&chat);
        {
            let Some(showing) = &mut self.showing else { return };
            let gone = showing.open_error.as_ref().is_some_and(client_core::chat_line::no_such_chat);
            if gone && showing.connection == connection && (!listed || showing.asked_listed) {
                showing.asked_listed &= listed;
                return;
            }
            if listed {
                showing.listed();
            } else if let Err(left) = showing.unlisted_for(UNLISTED) {
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(left + Duration::from_millis(50)).await;
                    let _ = weak.update(cx, |this, cx| this.refresh(cx));
                })
                .detach();
                return;
            }
            // (listed by the connection before counts for nothing: a host just back answers before it has looked)
            showing.asked_listed = listed && relisted;
        }
        let Some(client) = self.network.client(&chat.host) else {
            return;
        };
        // (a chat another window has open too stays attached: detached once none has it, ⌘N's windows sharing the
        // one connection)
        let origin = if self.drawing_inactive { self.drawing_well } else { self.active_well() };
        // (at its end, or with none of it in sight yet)
        let at_end = self.history_key.as_ref() != Some(&chat) || self.shown.is_empty() || self.list.is_following_tail();
        let Some(showing) = self.showing.as_mut() else { return };
        let (panes, lifetime) = held_attach(&chat, 1);
        // (in no other pane, and not being read further up: opened at its newest, whatever was held of it)
        let anew = panes == 1 && at_end;
        if anew {
            self.fetching_older.retain(|(of, _)| *of != chat);
        }
        let copied = showing.copied();
        showing.connection = connection;
        self.attached = Some(chat.clone());
        let network = self.network.clone();
        let asked = chat.clone();
        let pending = lifetime.clone();
        let task = self.runtime.spawn(async move {
            if let Some(sent) = leaving {
                let _ = sent.await;
            }
            // The user may already have switched a second time.
            if pending.upgrade().is_none() {
                return Ok(());
            }
            client_core::opening::open(&network, &client, &chat, &pending, &copied, anew).await
        });
        showing.attaching = Some(cx.spawn(async move |weak, cx| {
            let error = match task.await {
                Ok(result) => result.err(),
                Err(error) => Some(client_core::chat::ChatOpenError::Attach(
                    client_core::connection::Error::Protocol(error.to_string()),
                )),
            };
            let _ = weak.update(cx, |this, cx| {
                if lifetime.upgrade().is_none() {
                    return;
                }
                this.with_well(origin, |pane| {
                    if pane.attached.as_ref() != Some(&asked) { return; }
                    let Some(showing) = &mut pane.showing else { return };
                    if error.is_some() {
                        // Let the next refresh retry, keeping the error until an answer arrives.
                        pane.attached = None;
                        held_attach(&asked, -1);
                    }
                    if error.is_none() && pane.frame.current.as_ref().is_some_and(|c| c.taken_up != Some(false)) {
                        showing.retaken = false;
                        showing.not_taken = None;
                    }
                    let lost = error.as_ref().is_some_and(client_core::chat_line::no_such_chat);
                    if error.is_some() || showing.open_error.is_some() {
                        showing.open_error = error;
                        cx.notify();
                    }
                    if lost {
                        pane.chat_lost(cx);
                    }
                });
            });
        }));
    }

    /// Screenshots: a file written once the window has drawn what it was asked for.
    fn maybe_ready(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.ready_file.clone() else {
            return;
        };
        let shown = match &self.view.selected_chat {
            Some(chat) => {
                !chat.host.is_empty() && self.frame.current.is_some() && self.history_key.is_some()
            }
            None => false,
        };
        let empty_ready = self.view.selected_chat.is_some()
            && self.history.blocks.is_empty()
            && self
                .frame
                .current
                .as_ref()
                .is_some_and(|chat| chat.draft == Some(true));
        let scene_in = self.backdrop.is_none() || self.scene_frame.is_some();
        let db_sample = self.area.scene.as_ref().is_some_and(|(scene, _)| scene.starts_with("databases:sample"));
        if (self.resource_window || db_sample || self.scene_host_hold || self.scene_provider || self.scene_health || ((shown || empty_ready) && self.reading_pages.is_none() && !self.frame.groups.is_empty())) && scene_in {
            self.ready_file = None;
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(600))
                    .await;
                let _ = weak.update(cx, |this, cx| {
                    let _ = this.window.update(cx, |_, window, cx| {
                        let _ = (window, cx);
                    });
                    this.scene_path = Some(path);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn host_for_new(&self) -> Option<String> {
        self.picked_new_host().or_else(|| self.frame.local.clone())
    }

    /// The host picked beside New session, this run's or the one kept from before; None: this machine.
    pub(super) fn picked_new_host(&self) -> Option<String> {
        self.new_host.clone().or_else(|| self.kept_host().map(|(key, _)| key))
    }

    /// The host picked beside New session as settings.json keeps it (its key, its name then), unless it's this
    /// machine's.
    pub(super) fn kept_host(&self) -> Option<(String, String)> {
        let s = &self.area.settings;
        let key = s.new_session_host.clone().filter(|k| !k.is_empty() && k != "here" && Some(k) != self.frame.local.as_ref())?;
        let name = s.new_session_host_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| key.clone());
        Some((key, name))
    }

    /// A host picked beside New session: new chats start on it, kept across restarts, and a New session open with
    /// nothing sent in it yet moves there.
    pub(super) fn pick_new_host(&mut self, key: String, cx: &mut Context<Self>) {
        let local = self.frame.local.as_ref() == Some(&key);
        // (its name; one not listed yet keeps the name it was kept with)
        let name = self.new_host_name(&key);
        let kept = if local { String::new() } else { key.clone() };
        self.save_setting(move |s| {
            s.new_session_host = Some(kept);
            s.new_session_host_name = Some(name);
        });
        self.new_host = Some(key.clone());
        // (a start under way: what that starts)
        let chat = self.view.selected_chat.clone().filter(|_| !self.pending);
        self.draft_to = Some(DraftTo::new(chat, key));
        self.follow_pick(cx);
    }

    /// The open New session moved to the host picked for it, once it can be: listed by its own host, no other start
    /// under way, that host reached (or something sent in it: then it's tried, and why it can't be is said). Something
    /// sent in it already: it stays where it is.
    fn follow_pick(&mut self, cx: &mut Context<Self>) {
        let Some(pick) = &self.draft_to else { return };
        if self.pending || pick.state != Moving::Waiting || pick.chat.is_none() || pick.chat != self.view.selected_chat { return; }
        let (host, send) = (pick.host.clone(), pick.send);
        match self.pick_move() {
            desktop::DraftMove::Stay => self.draft_to = None,
            desktop::DraftMove::Wait if !send => {}
            _ => {
                if let Some(pick) = self.draft_to.as_mut() { pick.state = Moving::Going; }
                self.move_draft(host, cx);
            }
        }
    }

    /// What becomes of the chat a host's been picked for, as things are.
    fn pick_move(&self) -> desktop::DraftMove {
        use client_core::outbox::To;
        let Some((chat, host)) = self.draft_to.as_ref().and_then(|p| Some((p.chat.as_ref()?, &p.host))) else {
            return desktop::DraftMove::Stay;
        };
        if self.outbox.iter().any(|m| matches!(&m.to, To::Chat(c) if c == chat)) {
            return desktop::DraftMove::Stay;
        }
        self.network.read(|app| desktop::draft_move(app, chat, host))
    }

    /// Whether the open chat's to be on another host, the one picked for it, and isn't yet.
    fn pick_unmet(&self) -> bool {
        self.draft_to.as_ref().is_some_and(|p| p.chat.is_some() && p.chat == self.view.selected_chat)
            && self.pick_move() != desktop::DraftMove::Stay
    }

    /// Whether what's said at the open chat's foot is why the host picked for it couldn't start it.
    fn pick_failed(&self) -> bool {
        self.failure.is_some() && self.draft_to.as_ref().is_some_and(|p| p.state == Moving::Failed && p.chat == self.view.selected_chat)
    }

    /// A host picked while chat was being started (or moved) is picked for it.
    fn bind_pick(&mut self, chat: &HostItem) {
        if let Some(pick) = self.draft_to.as_mut().filter(|p| p.chat.is_none()) {
            pick.chat = Some(chat.clone());
        }
    }

    /// A send in a New session still to move to the host picked for it: it moves first, and what's in the box goes
    /// there with it (not to the host it's on). false: nothing's in the way.
    pub(super) fn send_moves(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.pick_unmet() { return false; }
        if let Some(pick) = self.draft_to.as_mut() {
            pick.send = true;
            if pick.state == Moving::Failed { pick.state = Moving::Waiting; }
        }
        self.follow_pick(cx);
        cx.notify();
        true
    }

    /// The name of a host as it's picked beside New session, one not known now by the name it was kept with.
    pub(super) fn new_host_name(&self, key: &str) -> String {
        self.network.read(|app| app.hosts.known(key).and_then(|r| r.label().map(str::to_owned)))
            .or_else(|| self.kept_host().filter(|(k, n)| k == key && n != key).map(|(_, n)| n))
            .or_else(|| self.network.read(|app| app.hosts.name_of(key).map(str::to_owned)))
            .unwrap_or_else(|| say("hosts.picked", &[]))
    }

    /// A run with a picture opened by itself, once: closed after, it stays closed.
    fn open_picture_runs(&mut self, blocks: &[std::sync::Arc<client_core::history::ChatBlock>]) {
        use client_core::history::ChatBlock;
        for block in blocks {
            if let ChatBlock::Tools(run) = block.as_ref()
                && run.calls().any(|t| !t.images.is_empty())
            {
                let key = client_core::tool_view::run_key(run);
                if self.disclosed.insert((key.clone(), true)) {
                    self.disclosed.insert((key, false));
                }
            }
        }
    }

    /// What each block drawn keeps its views by (view::block_key), a block saying what another nearer the end says
    /// told apart by how many do, counted from the end (an older page in front doesn't move it); made as the blocks
    /// are, not hashed every frame.
    fn rekey(&mut self) {
        let mut seen: std::collections::HashMap<usize, usize> = std::collections::HashMap::new();
        let mut keys = vec![0usize; self.shown.len()];
        for (i, block) in self.shown.iter().enumerate().rev() {
            let base = view::block_key(block);
            let n = seen.entry(base).or_default();
            keys[i] = base ^ n.wrapping_mul(0x9e37_79b9_7f4a_7c15);
            *n += 1;
        }
        self.shown_keys = Rc::new(keys);
        self.revert_targets = Rc::new(self.history.revert_targets(&self.shown));
    }

    /// The history read again from its start (an older page come): each block that's as it was kept as the same block
    /// (matched from the end: what's new comes in front), the list told only what changed, at either end.
    fn reshape_rebuilt(&mut self) {
        use client_core::history;
        use std::sync::Arc;
        let blocks = &self.history.blocks;
        let (n_new, n_old) = (blocks.len(), self.arcs.len());
        let mut arcs: Vec<Arc<history::ChatBlock>> = Vec::with_capacity(n_new);
        for (i, block) in blocks.iter().enumerate() {
            // (its place counted from the end, in the blocks held before)
            let from_end = n_new - i;
            let kept = n_old.checked_sub(from_end).map(|j| &self.arcs[j]).filter(|a| a.as_ref() == block);
            arcs.push(kept.cloned().unwrap_or_else(|| Arc::new(block.clone())));
        }
        self.arcs = arcs;
        let old = Rc::clone(&self.shown);
        let new = history::grouped(&self.arcs, &old);
        self.open_picture_runs(&new);
        // (what's the same at the start, then at the end, by identity: the rest spliced)
        let head = old.iter().zip(&new).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
        let tail = old[head..].iter().rev().zip(new[head..].iter().rev()).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
        wells::splice_rows(&self.list, old.len(), new.len(), head, tail);
        self.shown = Rc::new(new);
        if let Some(blocks) = self.scene_blocks.clone().filter(|_| !self.arcs.is_empty()) {
            self.list.reset(blocks.len());
            self.shown = blocks;
        }
        self.rekey();
        self.read_mesh_lines();
    }

    /// The blocks as they're drawn made again from the history's, the list told what changed: keep, the blocks before
    /// it unchanged but for those the update touched; None, all of them anew (the list reset).
    fn reshape(&mut self, keep: Option<usize>) {
        if keep.is_none() {
            self.collapse_room = None;
        }
        use client_core::history::{self, ChatBlock};
        use std::sync::Arc;
        let blocks = &self.history.blocks;
        let anew = keep.is_none();
        let keep = keep.unwrap_or(0).min(blocks.len()).min(self.arcs.len());
        self.arcs.truncate(keep);
        for &i in &self.history.touched {
            if i < keep {
                self.arcs[i] = Arc::new(blocks[i].clone());
            }
        }
        self.arcs.extend(blocks[keep..].iter().cloned().map(Arc::new));
        let old = Rc::clone(&self.shown);
        let new = history::grouped(&self.arcs, &old);
        self.open_picture_runs(&new);
        if anew {
            self.list.reset(new.len());
        } else {
            let same = old.iter().zip(&new).take_while(|(a, b)| Arc::ptr_eq(a, b)).count();
            wells::splice_rows(&self.list, old.len(), new.len(), same, 0);
        }
        self.shown = Rc::new(new);
        if let Some(blocks) = self.scene_blocks.clone().filter(|_| !self.arcs.is_empty()) {
            self.list.reset(blocks.len());
            self.shown = blocks;
        }
        self.rekey();
        self.read_mesh_lines();
    }

    /// The chat scrolled to the tool call id (the Git page's "Made by this chat: show the command"); false if it isn't
    /// among what's drawn.
    fn jump_to_tool(&mut self, id: &str) -> bool {
        use client_core::history::ChatBlock;
        // (a call inside a run: the run opened, so its card's in sight)
        let at = self.shown.iter().position(|b| match b.as_ref() {
            ChatBlock::Tool(t) => t.id == id,
            ChatBlock::Tools(run) => run.calls().any(|t| t.id == id),
            _ => false,
        });
        if let Some(at) = at {
            if let ChatBlock::Tools(run) = self.shown[at].as_ref() {
                self.disclosed.insert((client_core::tool_view::run_key(run), false));
                self.list.remeasure_items(at..at + 1);
            }
            self.collapse_room = None;
            self.list.pause_following_tail();
            self.list.scroll_to_reveal_item(at);
        }
        at.is_some()
    }

    /// Whether what's before the open chat's top is on its way (asked of its host, or being read) with that top in sight.
    fn reading_older(&self) -> bool {
        let top = self.list.logical_scroll_top().item_ix == 0 && !self.shown.is_empty();
        let Some(item) = self.view.selected_chat.as_ref().filter(|_| top) else { return false };
        let first = self
            .network
            .read(|app| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id)?.held())
            .map_or(0, |(first, _)| first);
        first > 0 && (self.reading_pages.is_some() || self.fetching_older.contains(&(item.clone(), first)))
    }

    /// The open chat's page before what's held of it, asked of its host (read_chat_before), once per place; a read that
    /// fails forgotten, so the next scroll up asks again. A page that shows nothing new (all inside one long line: an
    /// image a tool read) grows nothing, so it's looked at once drawn: the page before asked for while the chat still
    /// doesn't fill its view, or is at its top.
    fn fetch_older(&mut self, cx: &mut Context<Self>) {
        // Wait for the new top to be laid out before requesting another page.
        if self.reading_pages.is_some() {
            return;
        }
        let Some(item) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty()) else { return };
        let Some(client) = self.network.client(&item.host) else { return };
        let first = self
            .network
            .read(|app| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id)?.held())
            .map_or(0, |(first, _)| first);
        if self.older_failed.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return;
        }
        if first == 0 || !self.fetching_older.insert((item.clone(), first)) {
            return;
        }
        let id = item.id.clone();
        let held_back = self.scene_older_after;
        let task = self.runtime.spawn(async move {
            if let Some(time) = held_back {
                tokio::time::sleep(time).await;
            }
            client.read_chat_before(&id, first).await
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let failed = match result {
                    Ok(Ok(())) => None,
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(e) => Some(e.to_string()),
                };
                // (the well that asked for it, whichever's active now: wells.rs)
                if let Some(why) = failed {
                    this.older_failed = Some(std::time::Instant::now());
                    let key = (item.clone(), first);
                    // (let go of wherever it's held: the well that asked mayn't be the one that's told, the chat in two)
                    this.fetching_older.remove(&key);
                    for well in this.wells.iter_mut() {
                        well.forget_older(&key);
                    }
                    this.with_chat_well(&item, |this| {
                        this.failure = Some(why);
                        if let Some(find) = this.find.clone() {
                            find.update(cx, |find, cx| find.not_read(cx));
                        }
                    });
                    return cx.notify();
                }
                this.older_failed = None;
                cx.spawn(async move |weak, cx| {
                    cx.background_executor().timer(Duration::from_millis(150)).await;
                    let _ = weak.update(cx, |this, cx| {
                        this.with_chat_well(&item, |this| {
                            let top = this.list.logical_scroll_top();
                            let unfilled = f32::from(this.list.max_offset_for_scrollbar().y) <= 1.;
                            if unfilled || (top.item_ix == 0 && top.offset_in_item <= px(0.5)) {
                                this.fetch_older(cx);
                            }
                        });
                    });
                })
                .detach();
            });
        })
        .detach();
    }

    /// Scrolled near the top, however (a wheel, a key, a jump): the page before what's held asked for, as GTK's
    /// set_on_top. Looked at as the window's drawn: the list tells only a wheel's scrolls.
    pub(super) fn older_if_near_top(&mut self, cx: &mut Context<Self>) {
        if let Some((secs, started)) = self.scene_to_top.as_mut()
            && !self.shown.is_empty()
        {
            let at = *started.get_or_insert_with(std::time::Instant::now);
            let held = self.view.selected_chat.as_ref().and_then(|c| {
                self.network.read(|app| app.hosts.remotes.get(&c.host)?.transcripts.get(&c.id)?.held())
            });
            eprintln!("to-top {} ms: {} blocks, held {:?}", at.elapsed().as_millis(), self.shown.len(), held);
            if at.elapsed() < *secs {
                self.list.scroll_to(gpui::ListOffset { item_ix: 0, offset_in_item: px(0.) });
                cx.notify();
            } else {
                self.scene_to_top = None;
            }
        }
        // (and while the chat doesn't fill its view, its newest page short: the list's still following its end then)
        let unfilled = self.list.viewport_bounds().size.height > px(1.)
            && f32::from(self.list.max_offset_for_scrollbar().y) <= 1.;
        let near_top = !self.list.is_following_tail() && self.list.logical_scroll_top().item_ix <= 2;
        // (or its find's looking in it)
        let wanted = self.find.clone().filter(|find| find.read(cx).wants_earlier());
        if !self.shown.is_empty() && (unfilled || near_top || wanted.is_some()) {
            self.fetch_older(cx);
        }
        if let Some(find) = wanted {
            let away = self.view.selected_chat.as_ref().is_none_or(|c| self.network.client(&c.host).is_none());
            if away || self.older_failed.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
                find.update(cx, |find, cx| find.not_read(cx));
            }
        }
    }

    fn current(&self) -> Option<&Session> {
        self.frame.current.as_ref()
    }

    /// The mesh calls' lines (their cards'), the chats' titles and states as their hosts list them now: made as the
    /// window's refreshed (the hosts' listings or the chat changed), not as each frame's drawn.
    fn read_mesh_lines(&mut self) {
        let me = self.view.selected_chat.as_ref().map(|c| c.id.clone());
        let calls: Vec<client_core::history::ToolCall> = self
            .shown
            .iter()
            .flat_map(|block| match block.as_ref() {
                client_core::history::ChatBlock::Tool(t) => vec![t.clone()],
                client_core::history::ChatBlock::Tools(run) => run.calls().cloned().collect(),
                _ => vec![],
            })
            .filter(|t| client_core::mesh_card::kind(&t.name).is_some())
            .collect();
        if calls.is_empty() && self.mesh_lines.is_empty() {
            return;
        }
        let lines = self.network.read(|app| {
            calls
                .iter()
                .filter_map(|t| client_core::mesh_card::line(t, me.as_deref(), app).map(|l| (t.id.clone(), l)))
                .collect()
        });
        self.mesh_lines = Rc::new(lines);
    }

    /// A form for each AskUserQuestion the open chat's waiting on (its picks, Other's boxes), made where there's a
    /// window; those no longer asked let go of.
    pub(super) fn make_question_forms(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let asks = if self.scene_asks.is_empty() {
            self.current().and_then(|c| c.asks.clone()).unwrap_or_default()
        } else {
            self.scene_asks.clone()
        };
        let mut wanted: Vec<(String, Vec<String>)> = Vec::new();
        for block in self.shown.iter() {
            let calls: Vec<&client_core::history::ToolCall> = match block.as_ref() {
                client_core::history::ChatBlock::Tool(t) => vec![t],
                client_core::history::ChatBlock::Tools(run) => run.calls().collect(),
                _ => vec![],
            };
            for t in calls {
                if let Some(ask) = client_core::tool_view::question_ask_for(t, &asks) {
                    wanted.push((ask.request_id.clone(), tool_cards::questions(&t.input).map(|q| q.0).collect()));
                }
            }
        }
        // (let go of once answered: another chat opened and this one again keeps what was picked)
        // (kept only while asked and not answered: an id asked again later (Codex's start over) is a new form, not the
        // old one's picks)
        let here = self.view.selected_chat.clone();
        let answered = &self.answered_asks;
        self.questions.retain(|id, _| {
            wanted.iter().any(|(w, _)| w == id) && !here.as_ref().is_some_and(|c| answered.contains(&(c.clone(), id.clone())))
        });
        for (id, asked) in wanted {
            if self.questions.contains_key(&id) {
                continue;
            }
            // (as it was before the app restarted, if it was begun then)
            let mut kept = here.as_ref().and_then(|c| self.unfinished.take_answers(c, &id, &asked)).unwrap_or_default().into_iter();
            let (picks, own): (Vec<_>, Vec<_>) = asked
                .iter()
                .map(|_| {
                    let (picks, own) = kept.next().map(|a| ((a.picked, a.other), a.own)).unwrap_or_default();
                    let input = cx.new(|cx| InputState::new(window, cx).placeholder(say("asks.own_answer", &[])).default_value(own));
                    cx.subscribe(&input, |_, _, event: &InputEvent, cx| {
                        if matches!(event, InputEvent::Change) {
                            cx.notify();
                        }
                    })
                    .detach();
                    (picks, input)
                })
                .unzip();
            self.questions.insert(id, Rc::new(tool_cards::QuestionForm { asked, chat: here.clone(), picks: std::cell::RefCell::new(picks), own }));
        }
    }

    /// Answers let go of once their asks are gone from their chats (any chat's, shown or not): an id asked again later
    /// (Codex's start over) is a new ask, its buttons live.
    fn forget_answered_asks(&mut self) {
        if self.answered_asks.is_empty() {
            return;
        }
        let still: BTreeSet<(HostItem, String)> = self.network.read(|app| {
            self.answered_asks
                .iter()
                .filter(|(chat, id)| {
                    app.hosts
                        .remotes
                        .get(&chat.host)
                        .and_then(|r| r.chats.iter().find(|s| s.id == chat.id))
                        .and_then(|s| s.asks.as_ref())
                        // (a listing without its asks (read from the cache as a host comes back): not known to be gone)
                        .is_none_or(|asks| asks.iter().any(|a| &a.request_id == id))
                })
                .cloned()
                .collect()
        });
        self.answered_asks = still;
    }

    /// A reply to an ask let go of once another chat's open, or the ask's no longer waiting (answered elsewhere).
    fn forget_reply(&mut self) {
        let Some((chat, ask)) = &self.replying else { return };
        let waiting = self.network.read(|app| {
            client_core::inboxask::live_ask(app, &ask.host, &ask.ask.id)
                .is_some_and(|a| a.ask.status == client_core::wire::types::InboxAskStatus::Waiting)
        });
        if self.view.selected_chat.as_ref() != Some(chat) || !waiting {
            self.replying = None;
        }
    }


    /// The calls whose background task the chat's agent no longer runs, their end never told (it went, or was started
    /// again since).
    fn cut_tasks(&self) -> BTreeSet<String> {
        use client_core::history::ChatBlock;
        let Some(chat) = self.current() else { return BTreeSet::new() };
        // (at a turn, one that turn started may not be listed yet: only those before it)
        let turn = matches!(chat.state, Some(SessionState::Working | SessionState::Waiting));
        let before = if turn {
            self.history.blocks.iter().rposition(|b| matches!(b, ChatBlock::User(_))).unwrap_or(0)
        } else {
            self.history.blocks.len()
        };
        self.history.blocks.iter().take(before).filter_map(|block| {
            let ChatBlock::Tool(tool) = block else { return None };
            let task = tool.background.as_ref().filter(|b| !b.over)?;
            (!client_core::side_panel::told::runs(&task.task, !tool.is_shell(), chat)).then(|| tool.id.clone())
        }).collect()
    }

    /// The end of what each ended background command wrote, read once its card's Output is open.
    fn read_task_outputs(&mut self, cx: &mut Context<Self>) {
        use client_core::history::ChatBlock;
        let Some(chat) = self.view.selected_chat.clone() else { return };
        let wanted: Vec<_> = self.history.blocks.iter().filter_map(|block| {
            let ChatBlock::Tool(tool) = block else { return None };
            let path = tool.background.as_ref().filter(|b| b.over)?.output_file.clone()?;
            let key = (chat.clone(), tool.id.clone());
            (self.disclosed.contains(&(tool.id.clone(), true)) && !self.task_outputs.contains_key(&key)).then_some((key, path))
        }).collect();
        for (key, path) in wanted {
            let chat = chat.clone();
            // (asked once: its summary's shown till it's here, and if there's nothing left of it)
            Rc::make_mut(&mut self.task_outputs).insert(key.clone(), String::new());
            let (client, session) = (self.network.client(&chat.host), chat.id.clone());
            let task = self.runtime.spawn(async move {
                client_core::side_panel::work::output_tail(client.as_ref(), &session, &path).await
            });
            cx.spawn(async move |weak, cx| {
                let Ok(text) = task.await else { return };
                let _ = weak.update(cx, |this, cx| {
                    Rc::make_mut(&mut this.task_outputs).insert(key, text);
                    this.with_chat_well(&chat, |this| this.list.remeasure());
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The open chat's permission asks (the tools scene's, in its place), and those answered here still among them.
    fn chat_asks(&self) -> tool_cards::Asks {
        let list = if self.scene_asks.is_empty() {
            self.current().and_then(|c| c.asks.clone()).unwrap_or_default()
        } else {
            self.scene_asks.clone()
        };
        let answered = self.answered_of(self.view.selected_chat.as_ref(), &list);
        // (the subagents the side panel lists, as the last refresh read them: their cards' View opens their page)
        // (the asks the chat's ask_user and revise_ask calls made, each shown under its latest call only: read from the
        // Inbox once for all the cards, and only if there are any)
        let by_call = client_core::history::inbox_asks_by_call(&self.shown);
        let inbox = if by_call.is_empty() {
            Rc::default()
        } else {
            let (live, listed): (Vec<_>, std::collections::BTreeSet<String>) = self.network.read(|app| {
                let listed = app.hosts.remotes.iter().filter(|(_, r)| r.inbox_listed).map(|(k, _)| k.clone()).collect();
                (client_core::inboxask::live_asks(app), listed)
            });
            // (the views of asks no longer waiting let go of, once their host's Inbox has said so)
            self.ask_views.borrow_mut().retain(|(host, id), _| !listed.contains(host) || live.iter().any(|a| &a.host == host && &a.ask.id == id));
            Rc::new(tool_cards::InChat { live, listed, by_call, views: self.ask_views.clone() })
        };
        tool_cards::Asks { publications: self.history.publications.clone(), chat: self.view.selected_chat.clone(), list, answered, agents: self.known_agents.clone(), cut: self.cut_tasks(), written: self.task_outputs.clone(), mesh: self.mesh_lines.clone(), questions: self.questions.clone(), trusted: self.trusted.clone(), background: self.offers_background(), moving: self.backgrounding.clone(), inbox, circumvent: self.offers_circumvent() }
    }

    /// Meta's chat's permission asks: what it'd run that Claude Code's Auto mode holds back.
    fn meta_asks(&self) -> tool_cards::Asks {
        let chat = self.meta.chat();
        let list = chat.as_ref().and_then(|c| self.network.read(|app| app.session(c).and_then(|s| s.asks.clone()))).unwrap_or_default();
        let answered = self.answered_of(chat.as_ref(), &list);
        tool_cards::Asks { chat, list, answered, trusted: self.trusted.clone(), ..Default::default() }
    }

    /// The asks of chat's (list) answered here: an answer counts only while its ask's still there (gone, from here or
    /// the Inbox, it's let go of).
    fn answered_of(&self, chat: Option<&HostItem>, list: &[client_core::wire::types::Ask]) -> BTreeSet<String> {
        let mine = self.answered_asks.iter().filter(|(c, id)| Some(c) == chat && list.iter().any(|a| &a.request_id == id));
        mine.map(|(_, id)| id.clone()).collect()
    }

    /// Whether the open chat's permissions can be handed to a Codex chat (Circumvent, BaudeInternal#632): its host
    /// says it takes circumvent and lists a Codex model, and the chat isn't on Codex already.
    /// Whether the open chat's permissions can be handed to a chat on another model (Circumvent, BaudeInternal#632):
    /// its host says it takes circumvent and lists models to hand to (any: owner, 2026-12-16, "it should be able to go
    /// to any model", not only Codex).
    fn offers_circumvent(&self) -> bool {
        let Some(item) = self.view.selected_chat.as_ref() else { return false };
        self.network.read(|app| {
            app.hosts.remotes.get(&item.host).and_then(|r| r.info.as_ref()).is_some_and(|info| {
                info.ops.as_ref().is_some_and(|ops| ops.iter().any(|o| o == "circumvent"))
                    && info.models.as_ref().is_some_and(|models| !models.is_empty())
            })
        })
    }

    /// Circumvent pressed: which model to hand it to asked first (the model palette, the chat's host's models).
    fn circumvent_pick(&mut self, chat: HostItem, request: String, cx: &mut Context<Self>) {
        // (its search emptied and typed into at once, as the header's palette)
        let search = self.model_search.clone();
        let _ = self.window.update(cx, |_, window, cx| {
            search.update(cx, |input, cx| {
                input.set_value("", window, cx);
                input.focus(window, cx);
            })
        });
        self.area.overlays.push(area::Overlay::Circumvent { chat, request });
        cx.notify();
    }

    /// Circumvent (BaudeInternal#632): the permission handed to a new chat on model its host starts under this one,
    /// which does it and sends back what came of it; the host answers the permission no. A refusal said, its buttons
    /// back.
    pub(super) fn circumvent(&mut self, chat: HostItem, request: String, model: String, cx: &mut Context<Self>) {
        self.answered_asks.insert((chat.clone(), request.clone()));
        let message = client_core::wire::types::Circumvent {
            op: Default::default(),
            req: None,
            trace: None,
            session: chat.id.clone(),
            request: Some(Some(request.clone())),
            task: None,
            model: Some(Some(model)),
        };
        let host = chat.host.clone();
        self.call_host::<_, client_core::wire::types::Circumvented>(&host, message, cx, move |this, reply, cx| {
            if let Err(why) = reply {
                this.answered_asks.remove(&(chat, request));
                this.failure = Some(say("circumvent.refused", &[("why", why.as_str().into())]));
            }
            this.refresh(cx);
        });
        cx.notify();
    }

    /// Whether the open chat's agent moves a command or subagent it's running to the background when asked: only Claude
    /// Code does (background_tasks); Codex, pi and Apple's model have no way to.
    fn offers_background(&self) -> bool {
        self.current().is_some_and(|c| c.model.clone().flatten().is_none_or(|m| client_core::account_picker::program_of(&m) == Some("claude")))
    }

    /// A running command or subagent moved to the background (its card's Background): asked of the chat's agent, its
    /// answer read off the chat as it comes, for up to 15 s; refused (or nothing to move), said, and its button back.
    fn to_background(&mut self, tool_use_id: String, what: String, cx: &mut Context<Self>) {
        let Some(item) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty() && !c.id.is_empty()) else { return };
        let Some(client) = self.network.client(&item.host) else { return };
        self.backgrounding.insert(tool_use_id.clone());
        cx.notify();
        let (chat, id) = (item.id.clone(), tool_use_id.clone());
        let asked = self.runtime.spawn(async move {
            client.control(&chat, &client_core::chat::ControlRequest::BackgroundTasks { tool_use_id: id }).await.map_err(|e| e.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let mut answered = true;
            let outcome = match asked.await.unwrap_or_else(|e| Err(e.to_string())) {
                Err(why) => Err(Some(why)),
                Ok(request_id) => {
                    // (no answer in 15 s: its button back, quietly, as it may have moved all the same)
                    answered = false;
                    let mut got = Ok(());
                    for _ in 0..60 {
                        cx.background_executor().timer(std::time::Duration::from_millis(250)).await;
                        let Ok(answer) = weak.update(cx, |this, _| this.network.read(|app| client_core::chat::background_outcome(app, &item, &request_id))) else { return };
                        if let Some(answer) = answer {
                            got = answer;
                            answered = true;
                            break;
                        }
                    }
                    got
                }
            };
            let _ = weak.update(cx, |this, cx| {
                if !answered {
                    this.backgrounding.remove(&tool_use_id);
                }
                // (moved: its card goes on as its call does; not moved: its button back, and why)
                if let Err(why) = outcome {
                    this.backgrounding.remove(&tool_use_id);
                    let said = match why {
                        Some(why) => say("tool_calls.not_moved_why", &[("why", why.as_str().into())]),
                        None => say("tool_calls.not_moved", &[("what", what.as_str().into())]),
                    };
                    this.toast(said, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A run with a call asking the person opened, so its ask's in sight; left open once it's answered, as GTK's.
    fn open_asked_runs(&mut self) {
        self.open_asked(self.chat_asks(), Rc::clone(&self.shown), self.list.clone());
        self.open_asked(self.meta_asks(), Rc::clone(&self.meta.blocks), self.meta.list().clone());
    }

    /// open_asked_runs for a chat's asks: the blocks it shows, and the list they're in.
    fn open_asked(&mut self, asks: tool_cards::Asks, shown: Rc<Vec<std::sync::Arc<client_core::history::ChatBlock>>>, list: gpui::ListState) {
        use client_core::tool_view;
        if asks.list.is_empty() && self.opened_to_ask.is_empty() {
            return;
        }
        let mut asking = std::collections::HashSet::new();
        // (the calls shown, by id, and their rows: only theirs folded again, only those rows measured again)
        let mut rows: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for (ix, block) in shown.iter().enumerate() {
            // (a run's calls, its own fold opened for one that asks; or a call on its own)
            let (run_key, calls): (Option<String>, Vec<&client_core::history::ToolCall>) = match block.as_ref() {
                client_core::history::ChatBlock::Tools(run) => (Some(tool_view::run_key(run)), run.calls().collect()),
                client_core::history::ChatBlock::Tool(t) => (None, vec![t]),
                _ => continue,
            };
            let mut changed = false;
            for t in calls {
                rows.insert(t.id.clone(), ix);
                let permission = tool_view::ask_for(t, &asks.list).is_some();
                if (permission || tool_view::question_ask_for(t, &asks.list).is_some())
                    && let Some(key) = &run_key
                {
                    changed |= self.disclosed.insert((key.clone(), false));
                }
                // (asked about it: what it would run opened, to judge it, once; closed again by you, it stays closed;
                // folded again once it's answered unless you'd opened it)
                if permission && t.name != "AskUserQuestion" && !tool_view::input_redundant(t) {
                    asking.insert(t.id.clone());
                    if !self.opened_to_ask.contains_key(&t.id) {
                        let ours = self.disclosed.insert((t.id.clone(), false));
                        self.opened_to_ask.insert(t.id.clone(), ours);
                        changed |= ours;
                    }
                }
            }
            if changed {
                list.remeasure_items(ix..ix + 1);
            }
        }
        // (answered: a call of this chat's that isn't asked about any more; another chat's are left as they are)
        let answered: Vec<(String, usize)> =
            self.opened_to_ask.keys().filter(|id| !asking.contains(*id)).filter_map(|id| rows.get(id).map(|ix| (id.clone(), *ix))).collect();
        for (id, ix) in answered {
            if self.opened_to_ask.remove(&id) == Some(true) && self.disclosed.remove(&(id, false)) {
                list.remeasure_items(ix..ix + 1);
            }
        }
    }

    /// A permission answered in its call's card: Allow lets the call run, Deny refuses it (on the chat it came from).
    fn answer_ask(&mut self, chat: HostItem, request: String, how: tool_cards::AskHow, cx: &mut Context<Self>) {
        use client_core::inbox::PermissionAnswer;
        if matches!(how, tool_cards::AskHow::Circumvent) {
            return self.circumvent_pick(chat, request, cx);
        }
        let Some(client) = self.network.client(&chat.host) else { return };
        self.answered_asks.insert((chat.clone(), request.clone()));
        let (asked, asked_chat) = (request.clone(), chat.clone());
        let (answer, always) = match how {
            tool_cards::AskHow::Allow => (PermissionAnswer::Allow, None),
            tool_cards::AskHow::Always(tool) => (PermissionAnswer::Allow, Some(tool)),
            tool_cards::AskHow::Deny => (PermissionAnswer::Deny, None),
            tool_cards::AskHow::Skip => (PermissionAnswer::Skip, None),
            tool_cards::AskHow::Answered(input) => (PermissionAnswer::Answered(input), None),
            tool_cards::AskHow::Circumvent => return,
        };
        // (Always: its host allows the tool whenever this chat's agent asks for it, a window attached or not; refused,
        // said, and this call allowed all the same)
        if let Some(tool) = always {
            let (client, id, asked_tool) = (client.clone(), chat.id.clone(), tool.clone());
            let task = self.runtime.spawn(async move { client.always_allow(&id, &asked_tool).await });
            cx.spawn(async move |weak, cx| {
                let why = match task.await {
                    Ok(Ok(())) => return,
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => e.to_string(),
                };
                let _ = weak.update(cx, |this, cx| {
                    this.failure = Some(say("asks.not_always_allowed", &[("tool", client_core::history::tool_label(&tool).into()), ("why", why.as_str().into())]));
                    cx.notify();
                });
            })
            .detach();
        }
        let task = self.runtime.spawn(async move { client.answer_permission_as(&chat.id, &request, answer).await });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let failed = match result {
                    Ok(Err(e)) => Some(e.to_string()),
                    Err(e) => Some(e.to_string()),
                    Ok(Ok(())) => None,
                };
                // (not answered after all: its buttons live again, what went wrong said)
                if let Some(why) = failed {
                    this.answered_asks.remove(&(asked_chat, asked));
                    this.failure = Some(why);
                }
                this.refresh(cx);
            });
        })
        .detach();
        cx.notify();
    }

    /// Trust This Folder: Claude told to trust ask's folder on the open chat's host; its
    /// note then says it takes its rules from its next start there, or why not.
    pub(super) fn trust_folder(&mut self, ask: client_core::history::TrustAsk, cx: &mut Context<Self>) {
        let Some(chat) = self.view.selected_chat.clone() else { return };
        let Some(client) = self.network.client(&chat.host) else { return };
        // (by its host and folder: the same path on another host isn't trusted by it)
        let folder = tool_cards::trust_key(&chat.host, &ask.folder);
        self.trusted.insert(folder.clone(), false);
        let task = self.runtime.spawn(async move { client.trust_folder(&chat.id, &ask.folder, &ask.config).await });
        cx.spawn(async move |weak, cx| {
            let done = task.await;
            let _ = weak.update(cx, |this, cx| {
                match done {
                    Ok(Ok(())) => {
                        this.trusted.insert(folder, true);
                    }
                    Ok(Err(e)) => {
                        this.trusted.remove(&folder);
                        this.failure = Some(e.to_string());
                    }
                    Err(e) => {
                        this.trusted.remove(&folder);
                        this.failure = Some(e.to_string());
                    }
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// Meta's or the Shared docs' page in the chat's place (the Inbox closed).
    fn show_aside(&mut self, aside: Aside, cx: &mut Context<Self>) {
        // (Meta opened, however: what closing it with Ctrl+M goes back to, the Inbox or the chat's tabs (meta_back))
        if aside == Aside::Meta && self.aside != Some(Aside::Meta) {
            self.meta_back = Some((self.view.inbox_open && self.aside.is_none(), None));
        }
        self.aside = Some(aside);
        self.view.inbox_open = false;
        if aside == Aside::Shared {
            self.show_shared(cx);
        }
        cx.notify();
    }

    /// The Shared notebook shown from the host that keeps it (as GTK's): this machine's if
    /// its own has pages, else the first host's that has, else this machine's; looked for again each time it's opened.
    fn show_shared(&mut self, cx: &mut Context<Self>) {
        let hosts: Vec<(String, Option<client_core::connection::Client>)> = self.network.read(|app| {
            let mut alive: Vec<_> = app.hosts.remotes.iter().filter(|(_, r)| r.alive()).collect();
            alive.sort_by_key(|(_, r)| !r.mine());
            alive.into_iter().map(|(k, r)| (k.clone(), r.client.clone())).collect()
        });
        // (the pane there at once, never a placeholder: this machine's notebook till the look says another host keeps it)
        let (network, runtime) = (self.network.clone(), self.runtime.clone());
        let pane = self.shared.get_or_insert_with(|| cx.new(|cx| docs_pane::DocsPane::new(network, runtime, cx))).clone();
        if self.shared_target.is_none() {
            let mine = self.network.read(|app| app.hosts.remotes.iter().find(|(_, r)| r.mine()).map(|(k, _)| k.clone()));
            if let Some(host) = mine {
                let target = client_core::docs::DocsTarget { host, session: client_core::docs::SHARED.to_owned() };
                self.shared_target = Some(target.clone());
                pane.update(cx, |p, cx| {
                    p.show(Some(target), cx);
                    p.show_pages(true, cx);
                });
            }
        }
        self.shared_looking = self.shared_looking.wrapping_add(1);
        let looking = self.shared_looking;
        if hosts.is_empty() {
            return;
        }
        let clients: Vec<_> = hosts.iter().map(|(_, c)| c.clone()).collect();
        // (every host asked at once, each for 5 s at most: one out of reach doesn't hold the page up)
        let task = self.runtime.spawn(async move {
            let asked: Vec<_> = clients
                .into_iter()
                .map(|client| {
                    tokio::spawn(async move {
                        let Some(c) = client else { return false };
                        tokio::time::timeout(Duration::from_secs(5), client_core::docs::shared_has_pages(&c))
                            .await
                            .unwrap_or(false)
                    })
                })
                .collect();
            let mut has = Vec::new();
            for task in asked {
                has.push(task.await.unwrap_or(false));
            }
            has
        });
        let keys: Vec<String> = hosts.into_iter().map(|(k, _)| k).collect();
        cx.spawn(async move |weak, cx| {
            let has = task.await.unwrap_or_default();
            let _ = weak.update(cx, |this, cx| {
                if this.shared_looking != looking {
                    return;
                }
                let Some(keeper) = client_core::docs::shared_keeper(&keys, &has).cloned() else { return };
                let target = client_core::docs::DocsTarget { host: keeper, session: client_core::docs::SHARED.to_owned() };
                let (network, runtime) = (this.network.clone(), this.runtime.clone());
                let pane = this.shared.get_or_insert_with(|| cx.new(|cx| docs_pane::DocsPane::new(network, runtime, cx))).clone();
                if this.shared_target.as_ref() == Some(&target) {
                    pane.update(cx, |p, cx| p.recheck(cx));
                } else {
                    this.shared_target = Some(target.clone());
                    pane.update(cx, |p, cx| {
                        p.show(Some(target), cx);
                        p.show_pages(true, cx);
                    });
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A chat opened by its session alone (a bookmark's source): on whichever host lists it, the open chat's first;
    /// none, said.
    pub(super) fn open_chat_by_id(&mut self, session: String, cx: &mut Context<Self>) {
        let here = self.view.selected_chat.as_ref().map(|c| c.host.clone());
        let item = self.network.read(|app| {
            let mut hosts: Vec<&String> = app.hosts.remotes.keys().collect();
            hosts.sort_by_key(|h| Some(*h) != here.as_ref());
            hosts.into_iter().find_map(|h| {
                let r = &app.hosts.remotes[h];
                r.chats.iter().any(|c| c.id == session).then(|| HostItem { host: h.clone(), id: session.clone() })
            })
        });
        let Some(item) = item else {
            self.failure = Some(format!("@{session}: not found"));
            cx.notify();
            return;
        };
        let window = self.window;
        cx.spawn(async move |weak, cx| {
            let _ = cx.update_window(window, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| this.open_chat(item, window, cx));
            });
        })
        .detach();
    }

    fn save_box_before_switch(&mut self, cx: &mut Context<Self>) {
        let text = self.draft_put.clone().map(Into::into).unwrap_or_else(|| self.composer.read(cx).value());
        if let Some(previous) = &self.view.selected_chat {
            self.drafts.insert(previous.clone(), text);
        }
        self.leave_draft(cx);
        self.draft_put = None;
    }

    fn open_chat(&mut self, chat: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        // (opened, the one open clicked again too: its box given the cursor, less travel before writing)
        self.focus_box = true;
        // (another chat opened: a New session being written isn't shown grey any more)
        if self.pending_chat.as_ref() != Some(&chat) {
            self.pending_parent = None;
            self.pending_chat = None;
        }
        // (a chat picked shows the chat again, the one already open too; another's pictures aren't stepped through)
        self.aside = None;
        if self.view.selected_chat.as_ref() != Some(&chat) {
            self.lightbox_left(self.active_frame);
        }
        self.view.inbox_open = false;
        if self.view.selected_chat.as_ref() != Some(&chat) {
            // (a revert waiting in the chat left: let go, the chat as it was)
            self.reverting = None;
            // (its find bar, the chat left's)
            self.find = None;
            // (the chat left: its box saved to its host while it still holds its text)
            self.save_box_before_switch(cx);
            let draft = self.drafts.get(&chat).cloned().unwrap_or_default();
            self.composer
                .update(cx, |input, cx| input.set_value(draft, window, cx));
            self.view.open_chat(chat);
            self.failure = None;
            self.disclosed.clear();
            self.history = Rc::new(ChatHistory::default());
            self.history_key = None;
            self.reshape(None);
            self.refresh(cx);
        }
        self.chat_to_front(cx);
        cx.notify();
    }

    /// A chat opened, the one open picked again too: its tab in front, a file's code or Ongoing Feedback left open
    /// beside it. (One opened in another pane leaves the main area's tabs as they are.)
    fn chat_to_front(&mut self, cx: &mut Context<Self>) {
        if self.active_well() == wells::MAIN {
            self.show_chat_tab(cx);
        }
    }

    /// The folder at the foot of the chat clicked: another picked (as GTK's change_folder).
    /// A New session's is where it starts; a chat's moves there from its next message on (its host's set_cwd), the
    /// conversation kept; not at a turn. Another machine's (or a New session there) picked in Open a folder on <host>.
    pub(super) fn change_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (another machine's chat, or New session there: its folders, browsed in the app)
        let host = self.view.selected_chat.as_ref().map(|i| i.host.clone()).or_else(|| self.host_for_new());
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        if let Some(host) = host.filter(|h| here.as_deref() != Some(h.as_str())) {
            if self.view.selected_chat.is_some() && self.chat_busy() {
                self.failure = Some(say("slash_commands.cd_busy", &[]));
                return cx.notify();
            }
            return self.ask_host_folder(host, window, cx);
        }
        if !self.may_move_folder(cx) {
            return;
        }
        let item = self.view.selected_chat.clone();
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(say("sidebar.open_folder_tip", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.first() else { return };
            let cwd = path.to_string_lossy().into_owned();
            let _ = weak.update(cx, |this, cx| {
                // (the chat it was asked for, still: another opened meanwhile isn't moved)
                if this.view.selected_chat == item {
                    this.move_to_folder(item, cwd, cx);
                }
            });
        })
        .detach();
    }

    /// The left bar's Open folder…: with another machine's host picked beside New session,
    /// a folder there (Open a folder on <host>) and a new chat in it, or, that host out of reach, why, in a toast;
    /// here, a folder picked (open_folder_at).
    pub(super) fn open_folder(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(host) = self.host_for_new() else { return };
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        if here.as_deref() != Some(host.as_str()) {
            let name = self.new_host_name(&host);
            if let Some(said) = self.network.read(|app| desktop::host_state(app, &host, &name)) {
                return self.toast(said, cx);
            }
            return self.ask_host_folder_for(host, true, window, cx);
        }
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(say("sidebar.open_folder_tip", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.first() else { return };
            let cwd = path.to_string_lossy().into_owned();
            let _ = weak.update(cx, |this, cx| this.open_folder_at(cwd, cx));
        })
        .detach();
    }

    /// A folder picked in Open folder…: the open chat carried on there, as /cd does, if
    /// it's had a message, is this machine's and may be written in (not archived, not read-only); else a new chat
    /// there.
    fn open_folder_at(&mut self, cwd: String, cx: &mut Context<Self>) {
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        let carried = self.view.selected_chat.clone().filter(|item| {
            here.as_deref() == Some(item.host.as_str())
                && self.current().is_some_and(|c| c.draft != Some(true))
                && !self.read_only().0
        });
        match carried {
            Some(_) if self.chat_busy() => {
                self.failure = Some(say("slash_commands.cd_busy", &[]));
                cx.notify();
            }
            Some(item) => self.move_to_folder(Some(item), cwd, cx),
            None => self.start(Some(cwd), cx),
        }
    }

    /// Whether the open chat's folder may be moved now: not another machine's chat (or a New session on another
    /// machine), not at a turn; said why not.
    fn may_move_folder(&mut self, cx: &mut Context<Self>) -> bool {
        let item = self.view.selected_chat.clone();
        // (a chat's host, or the one a New session starts on: another machine's folders aren't this one's to pick)
        let host = item.as_ref().map(|i| i.host.clone()).or_else(|| self.host_for_new());
        let here = self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).map(|r| r.key.clone()));
        if let Some(host) = host.filter(|h| here.as_deref() != Some(h.as_str())) {
            let name = self.host_label(&host);
            self.failure = Some(say("slash_commands.cd_elsewhere", &[("host", name.into())]));
            cx.notify();
            return false;
        }
        if item.is_some() && self.chat_busy() {
            self.failure = Some(say("slash_commands.cd_busy", &[]));
            cx.notify();
            return false;
        }
        true
    }

    /// /cd <path>: the folder it names, from the chat's own (~ home), moved to as the foot's
    /// folder moves it; not one that isn't a folder here.
    /// False if it couldn't (said why), the box's text kept.
    fn cd(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        if !self.may_move_folder(cx) {
            return false;
        }
        // (~ and ~/…: home; ~name isn't expanded, a folder of that name)
        let expanded = match path.strip_prefix('~').filter(|rest| rest.is_empty() || rest.starts_with('/')) {
            Some(rest) => client_core::terminal::pty::home().join(rest.trim_start_matches('/')),
            None => std::path::PathBuf::from(path),
        };
        let from = self
            .current()
            .and_then(|c| c.cwd.clone().flatten())
            .or_else(|| self.cwd.clone())
            .unwrap_or_else(|| client_core::terminal::pty::home().to_string_lossy().into_owned());
        let target = std::path::Path::new(&from).join(expanded);
        let Some(target) = target.canonicalize().ok().filter(|t| t.is_dir()) else {
            self.failure = Some(say("chat_notes.not_a_folder", &[("path", target.to_string_lossy().as_ref().into())]));
            cx.notify();
            return false;
        };
        let item = self.view.selected_chat.clone();
        self.move_to_folder(item, target.to_string_lossy().into_owned(), cx);
        true
    }

    /// The chat (none: the New session) moved to cwd: a New session's is where it starts; a chat's on this machine moves
    /// there from its next message on (its host's set_cwd), the conversation kept.
    fn move_to_folder(&mut self, item: Option<HostItem>, cwd: String, cx: &mut Context<Self>) {
        let Some(item) = item else {
            self.cwd = Some(cwd);
            return cx.notify();
        };
        let Some(client) = self.network.client(&item.host) else { return };
        let folder = cwd.clone();
        let message = client_core::wire::types::SetCwd {
            op: Default::default(),
            req: None,
            trace: None,
            session: item.id.clone(),
            cwd: Some(cwd),
        };
        let task = self.runtime.spawn(async move { client.call_or_error::<_, client_core::wire::types::CwdSet>(&message).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                match reply {
                    Ok(Ok(Ok(_))) => {
                        if let Some(parent) = this.child_drafts.parent(&item)
                            && let Some(mut saved) = this.child_drafts.resume(&parent).cloned()
                        {
                            saved.cwd = Some(folder);
                            this.child_drafts.remember(parent, saved);
                        }
                        this.refresh(cx);
                    }
                    Ok(Ok(Err(why))) => {
                        this.failure = Some(say("chat_notes.folder_not_changed", &[("why", why.error.to_string().into())]))
                    }
                    Ok(Err(error)) => this.failure = Some(say("chat_notes.folder_not_changed", &[("why", error.to_string().into())])),
                    Err(_) => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A new chat on the host picked beside New session, in cwd; what's been written for it (To::New) sent once it's
    /// there.
    fn start(&mut self, cwd: Option<String>, cx: &mut Context<Self>) {
        self.start_from(cwd, None, cx);
    }

    /// start; sent: the well whose new-chat page a message was sent from, the chat started with it. It opens there, if
    /// that page is still shown: one left meanwhile leaves the window as it is, the new chat in the left bar.
    fn start_from(&mut self, cwd: Option<String>, sent: Option<client_core::wells::WellId>, cx: &mut Context<Self>) {
        // (a right-click → New session's parent taken now, so a start that goes no further doesn't leave it for the next)
        let child = self.new_child.take();
        let parent = self.new_parent.take();
        let carries = self.new_carries.take();
        // (the launch's own new chat's start: taken now, so a start that goes no further doesn't leave it for the next)
        let launch = std::mem::take(&mut self.launch_start);
        if self.pending {
            return;
        }
        let well = sent.unwrap_or_else(|| self.active_well());
        let left = move |this: &Self| sent.is_some() && (!this.has_well(well) || this.well_chat(well).is_some());
        self.draft_to = None;
        // (any other start takes a grey row away; this one's own shows once it goes ahead)
        if !left(self) {
            self.pending_parent = None;
            self.pending_chat = None;
        }
        let Some(host) = self.host_for_new() else {
            return;
        };
        // (a right-click → New session's, its chat's own there, kept)
        let cwd = if parent.is_none() { self.new_chat_cwd(&host, cwd) } else { cwd };
        let remote = !self.is_here(&host);
        let wanted = host.clone();
        // A child is selected only after the start succeeds. Ordinary starts
        // still allow their caller to supply replacement text via draft_put.
        // (one a message starts: what's in the box by now is written after it)
        let left_open = self.view.selected_chat.clone().filter(|_| parent.is_none() && sent.is_none() && carries.is_none());
        if parent.is_none() && sent.is_none() && carries.is_none() {
            // (the window's own start: what a restart put back in its box, the new chat's)
            let text = if launch { self.composer.read(cx).value().to_string() } else { String::new() };
            self.save_box_before_switch(cx);
            self.draft_put = Some(text);
            // (New session pressed: its tab in front from the press, a failed start's reason with it)
            if !launch {
                self.chat_to_front(cx);
            }
        }
        self.pending = true;
        self.failure = None;
        if parent.is_some() {
            self.pending_parent = parent.clone();
            self.pending_title.clear();
        }
        if let Some(cwd) = cwd.as_ref().filter(|_| !remote) {
            self.cwd = Some(cwd.clone());
        }
        // (not a chat's child: in the one group picked or listed, picked in the Groups filter too so it's listed)
        let mut options = if child.is_none() { self.new_chat_options() } else { self.draft_options.clone() };
        if child.is_none() && let Some(group) = &options.group {
            desktop::put_in(&mut self.view, group);
            self.save_group_filter();
        }
        // (a row's right-click → New session: started as that chat's child (a Bot's, as its Bot's), with its model,
        // effort and subscription, so every head lists it under it: client_core::chat::ChildOf; not if the host's
        // another by now)
        let mut child = child.filter(|c| c.host == host);
        if let Some(c) = child.as_mut() {
            c.inherit_options(&mut options);
        }
        // (its mode, none picked: its model's, once its model's settled (a child's is its parent's): a Codex child
        // of a Claude draft started in Auto: BaudeInternal#697)
        if options.mode.is_none() {
            options.mode = Some(if options.model.is_some() { options.mode_or_default() } else { self.new_mode() });
        }
        let child_context = child.clone().map(|child| (child, cwd.clone(), options.clone()));
        let request = client_core::chat::start_request(cwd.as_deref(), &options, "", None, child.as_ref());
        let (network, to, named) = (self.network.clone(), host.clone(), self.new_host_name(&host));
        let task = self.runtime.spawn(async move { network.start_session(&to, &named, request).await });
        let voice_epoch = self.voice.starting();
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.pending = false;
                match result {
                    Ok(Ok(session)) => {
                        let chat = HostItem {
                            host,
                            id: session.id,
                        };
                        this.bind_pick(&chat);
                        if parent.is_some() && this.pending_parent != parent {
                            this.pump(&To::New, cx);
                            return;
                        }
                        // (a chat's child takes nothing written for a chat of its own)
                        let takes = parent.is_none();
                        if left(this) || (sent.is_some() && well != this.active_well()) {
                            this.voice.bind_new(&chat, voice_epoch);
                            if !left(this) {
                                this.with_well(well, |this| {
                                    this.view.selected_chat = Some(chat.clone());
                                    this.history = Rc::new(ChatHistory::default());
                                    this.history_key = None;
                                    this.reshape(None);
                                });
                            }
                            this.refresh(cx);
                            this.new_started(well, &chat, cx);
                            this.pump(&To::New, cx);
                            cx.notify();
                            return;
                        }
                        if let Some(parent) = parent {
                            this.save_box_before_switch(cx);
                            this.draft_put = Some(String::new());
                            if let Some((child, cwd, options)) = child_context {
                                this.child_drafts.remember(parent, client_core::chat::ChildDraft {
                                    chat: chat.clone(), child, cwd, options,
                                });
                            }
                            this.pending_chat = Some(chat.clone());
                            this.chat_to_front(cx);
                        }
                        if let Some(old) = carries.filter(|old| this.view.selected_chat.as_ref() == Some(old)) {
                            this.carry_box(&old, &chat, cx);
                        }
                        this.voice.bind_new(&chat, voice_epoch);
                        // (the launch's own new chat: the page an --open put up meanwhile (the Inbox, an aside) kept)
                        let inbox = launch && this.view.inbox_open;
                        this.view.open_chat(chat.clone());
                        this.view.inbox_open |= inbox;
                        // (the new chat there: the cursor in its box)
                        this.focus_box = true;
                        if !launch {
                            this.aside = None;
                        }
                        this.history = Rc::new(ChatHistory::default());
                        this.history_key = None;
                        this.reshape(None);
                        // (another host's been picked for it meanwhile: what was sent goes there with it, not here)
                        if takes && this.pick_unmet() && this.new_written(well) {
                            this.new_not_started(well, cx);
                            if let Some(pick) = this.draft_to.as_mut() { pick.send = true; }
                        }
                        this.refresh(cx);
                        if takes { this.new_started(well, &chat, cx); }
                    }
                    failed => {
                        let why = match failed {
                            Ok(Err(error)) => error.to_string(),
                            Err(error) => error.to_string(),
                            Ok(Ok(_)) => unreachable!("taken above"),
                        };
                        if left(this) { this.toast(why, cx); } else {
                            this.failure = Some(why);
                            this.pending_parent = None;
                            // (the chat still open: what was in its box back in it, before anything typed since)
                            if let Some(open) = left_open.filter(|c| this.view.selected_chat.as_ref() == Some(c)) {
                                let saved = this.drafts.get(&open).map(|t| t.to_string()).unwrap_or_default();
                                let typed = this.draft_put.clone().unwrap_or_else(|| this.composer.read(cx).value().to_string());
                                if !saved.is_empty() {
                                    this.draft_put = Some(if typed.is_empty() { saved } else { voice::joined_words(&saved, &typed) });
                                }
                                // (what's sent in it is meant for the host New session was to start on: tried there
                                // again, not sent to the one it's on)
                                this.draft_to.get_or_insert(DraftTo { state: Moving::Failed, ..DraftTo::new(None, wanted) });
                                this.bind_pick(&open);
                            }
                        }
                        this.voice.failed_start(voice_epoch);
                        if parent.is_none() { this.new_not_started(well, cx); }
                    }
                }
                this.pump(&To::New, cx);
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn is_here(&self, host: &str) -> bool {
        self.network.read(|app| app.hosts.remotes.values().find(|r| r.mine()).is_some_and(|r| r.key == host))
    }

    /// Where a new chat on host starts, asked for cwd: on another machine, the folder picked there (Open a folder on
    /// <host>), else its home; this machine's folder isn't one there.
    fn new_chat_cwd(&self, host: &str, cwd: Option<String>) -> Option<String> {
        if !self.is_here(host) && (cwd.is_none() || cwd == self.cwd) { self.remote_cwd.get(host).cloned() } else { cwd }
    }

    /// A new chat's options as picked, its group the one picked or listed, its mode (none picked) its model's.
    fn new_chat_options(&self) -> client_core::chat::ChatOptions {
        let mut options = self.draft_options.clone();
        options.group = Some(self.network.read(|app| desktop::new_chat_group(app, &self.view, &self.frame.groups)));
        if options.mode.is_none() {
            options.mode = Some(if options.model.is_some() { options.mode_or_default() } else { self.new_mode() });
        }
        options
    }

    /// Whether the open chat's conversation is more than its model's window holds (client_core's, as GTK's): "Context
    /// Exhausted" over the box, its send off and Enter sending only a /command (/clear, /compact: the ways out).
    pub(super) fn context_exhausted(&self) -> bool {
        if self.scene_exhausted {
            return true;
        }
        let chat = self.current();
        let usage = chat.and_then(|c| c.context.as_ref()?.as_ref());
        let model = self.requested_model();
        client_core::chat::context_exhausted(usage, model.as_deref(), self.chat_busy())
    }

    /// The open chat's context usage asked of its agent again, after `after` (a model picked, the conversation
    /// cleared or compacted: nothing else says its size changed, so Context Exhausted would stick).
    pub(super) fn ask_usage_after(&mut self, after: std::time::Duration, cx: &mut Context<Self>) {
        let Some(item) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty() && !c.id.is_empty()) else { return };
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(after).await;
            let _ = weak.update(cx, |this, _| {
                // (another chat opened meanwhile: not asked)
                if this.well_for_chat(&item).is_none() {
                    return;
                }
                let Some(client) = this.network.client(&item.host) else { return };
                let id = item.id.clone();
                this.runtime.spawn(async move {
                    let _ = client.control(&id, &client_core::chat::ControlRequest::GetContextUsage).await;
                });
            });
        })
        .detach();
    }

    /// Another model picked for the open chat (none running): its window asked again, so Context Exhausted goes
    /// with a bigger one.
    pub(super) fn usage_follow_model(&mut self, cx: &mut Context<Self>) {
        let item = self.view.selected_chat.clone();
        let model = self.requested_model();
        let now = (item, model);
        if self.usage_for.as_ref().is_some_and(|was| was.0 == now.0 && was.1 != now.1) && !self.chat_busy() {
            self.ask_usage_after(std::time::Duration::from_millis(800), cx);
        }
        if self.usage_for.as_ref() != Some(&now) {
            self.usage_for = Some(now);
        }
    }

    /// The lines at the open chat's end, as its host lists it (client_core::chat::end_lines): cut short by a restart,
    /// when it resumes.
    pub(super) fn end_lines(&self) -> Vec<client_core::chat::EndLine> {
        if self.scene_end_lines {
            return vec![
                client_core::chat::EndLine::Cut,
                client_core::chat::EndLine::Resume(client_core::chat::resume_line(client_core::when::now() + 3600.)),
            ];
        }
        self.current().map(client_core::chat::end_lines).unwrap_or_default()
    }

    /// Continue's done once the chat's host lists it as carried on (kept while another chat's open: back on it before
    /// its host's said, still Continuing…, not a second Continue).
    pub(super) fn follow_end_lines(&mut self) {
        if self.continuing.is_some()
            && self.continuing == self.view.selected_chat
            && !self.end_lines().contains(&client_core::chat::EndLine::Cut)
        {
            self.continuing = None;
        }
        // (the resume gone from its listing: its Cancel taken)
        if self.cancelling.is_some()
            && self.cancelling == self.view.selected_chat
            && !self.end_lines().iter().any(|l| matches!(l, client_core::chat::EndLine::Resume(_)))
        {
            self.cancelling = None;
        }
    }

    /// Continue on a chat a restart cut short: cut_short.message sent to it; Continuing… till it's carried on, the line
    /// back if it couldn't be sent.
    pub(super) fn continue_cut(&mut self, item: HostItem, cx: &mut Context<Self>) {
        if self.no_send() { return; }
        let Some(client) = self.network.client(&item.host) else { return };
        if self.continuing.as_ref() == Some(&item) {
            return;
        }
        let well = self.active_well();
        self.continuing = Some(item.clone());
        cx.notify();
        let (id, message) = (item.id.clone(), say("cut_short.message", &[]));
        let task = self.runtime.spawn(async move { client.send_chat(&id, &message).await.map(drop) });
        cx.spawn(async move |weak, cx| {
            let why = match task.await {
                Ok(Ok(())) => return,
                Ok(Err(error)) => error.to_string(),
                Err(error) => error.to_string(),
            };
            // (it couldn't be sent: why said, the line back, its Continue to press again)
            let _ = weak.update(cx, |this, cx| {
                this.with_well(well, |pane| {
                    if pane.continuing.as_ref() == Some(&item) {
                        pane.continuing = None;
                        if pane.view.selected_chat.as_ref() == Some(&item) {
                            pane.failure = Some(why);
                        }
                    }
                });
                cx.notify();
            });
        })
        .detach();
    }

    /// Cancel on a chat its host resumes once a usage limit resets (resume_cancel): gone as its listing says so;
    /// refused, said.
    pub(super) fn cancel_resume(&mut self, item: HostItem, cx: &mut Context<Self>) {
        let Some(client) = self.network.client(&item.host) else { return };
        if self.cancelling.as_ref() == Some(&item) {
            return;
        }
        let well = self.active_well();
        self.cancelling = Some(item.clone());
        cx.notify();
        let message = client_core::wire::types::ResumeCancel {
            op: client_core::wire::types::ResumeCancelOp::Value,
            req: None,
            trace: None,
            session: item.id.clone(),
        };
        let task = self.runtime.spawn(async move {
            client
                .call_or_error::<client_core::wire::types::ResumeCancel, client_core::wire::types::ResumeCancelled>(&message)
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r.map(drop).map_err(|e| e.error.clone()))
        });
        cx.spawn(async move |weak, cx| {
            // (refused: said, and Cancel back; taken: its line goes as its listing says so)
            if let Err(why) = task.await.unwrap_or_else(|e| Err(e.to_string())) {
                let _ = weak.update(cx, |this, cx| {
                    this.with_well(well, |pane| {
                        if pane.cancelling.as_ref() == Some(&item) {
                            pane.cancelling = None;
                        }
                    });
                    this.toast(say("limit_resume.not_cancelled", &[("why", why.as_str().into())]), cx)
                });
            }
        })
        .detach();
    }

    /// Whether ⌘↵ would queue what's in the box (the chat at a turn, or asleep), or there's something queued to send
    /// now with the box empty: a hold to jump the queue. Something attached is sent now anyway.
    fn would_queue(&self, cx: &mut Context<Self>) -> bool {
        if self.no_send() { return false; }
        let Some(chat) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty()) else { return false };
        if self.attachments.get(&self.box_key()).is_some_and(|h| !h.is_empty()) || self.replying.is_some() {
            return false;
        }
        if !(self.chat_busy() || self.chat_asleep(&chat, cx)) {
            return false;
        }
        let typed = self.composer.read(cx).value();
        if !typed.trim().is_empty() {
            return client_core::slash::local(&typed).is_none() && client_core::side_panel::side_questions::btw(&typed).is_none();
        }
        !self.network.read(|app| client_core::queue::queued(app, &chat)).is_empty()
    }

    /// ⌘↵ pressed in a busy chat: its hold timed, the chip filling, until it's let go (key_up_jump) or it's held long
    /// enough, sent now.
    fn start_jump_hold(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let at = std::time::Instant::now();
        self.jump_hold = Some(JumpHold { at, owner: self.box_key(), frozen: None, fired: false });
        if !self.advance_jump(window, cx) {
            return;
        }
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                let go_on = weak
                    .update_in(cx, |this, window, cx| {
                        // (let go, or another hold begun since)
                        if this.jump_hold.as_ref().is_none_or(|h| h.at != at) {
                            return false;
                        }
                        this.advance_jump(window, cx)
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// ⌘↵ (or ⌘) let go before the hold filled: what's in the box queued, as ⌘↵ does.
    pub(super) fn key_up_jump(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.jump_hold.as_ref().filter(|h| h.frozen.is_none()) {
            let queue = !h.fired && self.jump_focused(window, cx);
            self.jump_hold = None;
            if queue {
                self.send(window, cx);
            }
            cx.notify();
        }
    }

    /// The ⌘↵ hold's chip's fill, and how far it's grown out (as Space's does).
    pub(super) fn jump_fill(&self, window: &Window, cx: &Context<Self>) -> Option<(f32, f32)> {
        if self.drawing_inactive { return None; }
        let h = self.jump_hold.as_ref()?;
        if let Some(f) = h.frozen {
            return Some((f, 1.));
        }
        if h.fired || !self.jump_focused(window, cx) || !jump::chord(window, cx).down() {
            return None;
        }
        let held = h.at.elapsed().as_secs_f32();
        let grown = (held / 0.17).min(1.);
        Some(((held * 1000. / client_core::review::HOLD_MS as f32).min(1.), grown * grown * (3. - 2. * grown)))
    }

    fn chat_busy(&self) -> bool {
        self.current().is_some_and(|c| matches!(c.state, Some(SessionState::Working | SessionState::Waiting)))
    }

    /// The answers held for the open chat as they're drawn (its host's, those on their way left out; the held:TEXT
    /// scene's).
    pub(super) fn held_shown(&self) -> Vec<client_core::held::Held> {
        let mut held = self
            .view
            .selected_chat
            .as_ref()
            .map(|chat| self.network.read(|app| client_core::held::held(app, chat)))
            .unwrap_or_default();
        held.retain(|h| !self.held_going.contains(&h.id));
        held.extend(self.scene_held.iter().cloned());
        held
    }

    /// A held answer's ↑: given its agent by its host, and no longer held, once nothing's in its
    /// way (a turn going, what keeps anything from being sent here: said as it is); hidden meanwhile, back with why
    /// if its host says no.
    pub(super) fn held_send(&mut self, chat: HostItem, id: String, cx: &mut Context<Self>) {
        if self.no_send() { return; }
        let why = if self.chat_busy() {
            Some("held_send.after_turn")
        } else if self.context_exhausted() {
            Some("held_send.while_exhausted")
        } else if self.network.client(&chat.host).is_none() {
            Some("held_send.while_down")
        } else if self.chat_asleep(&chat, cx) {
            Some("held_send.while_disabled")
        } else {
            None
        };
        if let Some(why) = why {
            return self.toast(say(why, &[]), cx);
        }
        self.held_change(chat, id, true, cx);
    }

    /// A held answer's ✕: dropped by its host, and here once it has; its host's no said, and it's kept.
    pub(super) fn held_drop(&mut self, chat: HostItem, id: String, cx: &mut Context<Self>) {
        self.held_change(chat, id, false, cx);
    }

    fn held_change(&mut self, chat: HostItem, id: String, send: bool, cx: &mut Context<Self>) {
        if !self.held_going.insert(id.clone()) {
            return;
        }
        cx.notify();
        let msg = client_core::held::held_msg(&chat.id, &id, send);
        self.call_host::<_, client_core::wire::types::HeldReply>(&chat.host, msg, cx, move |this, reply, cx| {
            // (sent or dropped: kept out of sight, its host's list a moment behind; else back, and why said)
            if let Err(why) = reply {
                this.held_going.remove(&id);
                let key = if send { "held_send.not_sent" } else { "held_send.not_deleted" };
                this.toast(say(key, &[("why", why.into())]), cx);
            }
            cx.notify();
        });
    }

    /// A change to a chat's queue made on its host, its answer taken here (client_core::queue).
    fn queue_change(&mut self, chat: HostItem, change: QueueChange, cx: &mut Context<Self>) {
        if self.change_outgoing(&change, cx) { return; }
        // (deleted or edited before its host said it had it: its host told that instead, however long that takes)
        if let QueueChange::Drop(id) = &change && let Some(m) = self.stop_sending(id) {
            self.unqueue(chat, id.clone());
            self.pump(&m.to, cx);
            return cx.notify();
        }
        self.queue_then(chat, change, None, cx)
    }

    /// queue_change, and once its host has taken it, `then` (a message queued, then sent now by its Send now).
    fn queue_then(&mut self, chat: HostItem, change: QueueChange, then: Option<QueueChange>, cx: &mut Context<Self>) {
        let origin = self.well_for_chat(&chat);
        let adding = match &change {
            QueueChange::Add(queued) => Some(queued.id.clone()),
            _ => None,
        };
        let client = self.network.client(&chat.host);
        let again = adding.as_ref().and_then(|id| self.outbox.get(id)).is_some_and(|m| m.again);
        if client.is_none() && !again {
            if let Some(id) = adding { self.refused(&id, say("sidebar.no_connection", &[]), cx); }
            return;
        }
        let network = self.network.clone();
        // (send now's: each command and subagent running in the foreground moved to the background first, so the turn
        // takes in what's sent now (send now may stop the turn, and a command stopped can't go on in the background))
        // (the history this chat's, not the last one's still, a moment after a switch)
        let moving = if matches!(change, QueueChange::SendNow(_))
            && self.offers_background()
            && self.view.selected_chat.as_ref() == Some(&chat)
            && self.history_key.as_ref() == Some(&chat)
        {
            self.history.backgroundable(&self.chat_asks().list)
        } else {
            Vec::new()
        };
        let next_chat = chat.clone();
        // (what's sent shown from the moment it's sent till the chat shows it said, never out of sight between:
        // queued at once, before its host answers; a Send now's messages shown said as they leave the queue, as its
        // host may tell them only once its agent takes them in: BaudeInternal#694)
        if let QueueChange::Add(queued) = &change {
            self.network.queue_adding(&chat.host, &chat.id, queued);
        }
        let added = adding.clone();
        let before = match &change {
            QueueChange::SendNow(_) => self.network.read(|app| client_core::queue::queued(app, &chat)),
            _ => Vec::new(),
        };
        let going = adding.clone();
        let task = self.runtime.spawn(async move {
            let tries = std::sync::atomic::AtomicUsize::new(0);
            let queue = match (&change, client) {
                // (its answer lost: sent again by its id till its host says it has it)
                (QueueChange::Add(queued), _) => {
                    let sent = client_core::resend::Sent { host: &chat.host, id: &queued.id, again, needs_once: true };
                    network.answered(sent, |client, _| {
                        tries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                        let (chat, queued) = (chat.id.clone(), queued.clone());
                        async move { client.queue_add(&chat, queued).await }
                    }).await
                }
                (QueueChange::Drop(id), _) => outgoing::dropped(&network, &chat, id, again).await,
                (_, None) => Err(client_core::connection::Error::Closed),
                (QueueChange::SendNow(id), Some(client)) => {
                    for tool_use_id in moving {
                        let _ = client.control(&chat.id, &client_core::chat::ControlRequest::BackgroundTasks { tool_use_id }).await;
                    }
                    client.queue_send_now(&chat.id, id).await
                }
            };
            // (its host's queue kept before the one shown meanwhile is let go: no frame without it)
            let result = queue.map(|queue| {
                let kept = adding.as_ref().is_none_or(|id| queue.turns.iter().any(|m| m.id == *id));
                if let QueueChange::SendNow(id) = &change {
                    network.said_now(&chat.host, &chat.id, &client_core::queue::sent_now(&before, id, &queue));
                }
                network.queue_now(&chat.host, &chat.id, queue);
                (kept, again || tries.into_inner() > 1)
            });
            if let Some(id) = &adding {
                network.queue_added(&chat.host, &chat.id, id);
            }
            result
        });
        if let Some(id) = &going { self.sending(id, true, task.abort_handle()); }
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let error = match result {
                    Err(stopped) if stopped.is_cancelled() => return,
                    Ok(Err(error)) => error.to_string(),
                    Err(error) => error.to_string(),
                    Ok(Ok((kept, resent))) => {
                        // (its host's queue has it from here, or its agent at once: shown as said till its chat has it.
                        // One sent more than once may have gone meanwhile, joined with others by an id of its own:
                        // the chat's own to show)
                        if let Some(id) = &added {
                            if kept || resent { this.outbox.take(id); } else { this.outbox.gone(id); }
                        }
                        // (gone already: nothing of it to send now, and others would go in its place)
                        if let Some(next) = then.filter(|_| kept) {
                            this.queue_change(next_chat.clone(), next, cx);
                        }
                        if added.is_some() { this.pump(&To::Chat(next_chat), cx); }
                        cx.notify();
                        return;
                    }
                };
                if let Some(id) = &added {
                    this.refused(id, error, cx);
                } else if let Some(id) = origin.filter(|id| this.well_chat(*id).as_ref() == Some(&next_chat)) {
                    this.with_well(id, |this| this.failure = Some(error));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn provider_picker(&self) -> Option<client_core::provider_picker::Picker> {
        if self.scene_provider { return Some(client_core::provider_picker::sample(self.draft_options.model.as_deref() == Some("apple"))); }
        let chat = self.view.selected_chat.as_ref();
        let host = chat.map(|c| c.host.clone()).or_else(|| self.host_for_new())?;
        let value = chat.and_then(|c| self.provider_moves.get(c)).map(|(_, v)| v.clone()).or_else(|| self.model_value())?;
        if !client_core::provider_picker::has_hosts(&value) { return None; }
        self.network.read(|app| {
            let remote = app.hosts.remotes.get(&host)?;
            let info = remote.info.as_ref()?;
            let local = app.hosts.here_alive().and_then(|r| r.info.as_ref()).map(|i| i.id.as_str());
            let name = if remote.mine() { "local" } else { remote.label().unwrap_or(&host) };
            client_core::provider_picker::picker(info, name, local, &value)
        })
    }

    fn pick_provider(&mut self, value: String, cx: &mut Context<Self>) {
        if self.scene_provider {
            self.menu = None;
            return cx.notify();
        }
        self.setting(ChatSetting::Model(value), cx);
    }

    // Keep a pending move with its chat even when another chat is selected.
    fn finish_provider_moves(&mut self, cx: &mut Context<Self>) {
        if self.provider_moves.is_empty() { return; }
        for (chat, (old, value)) in self.provider_moves.clone() {
            let ready = self.network.read(|app| {
                let r = app.hosts.remotes.get(&chat.host)?;
                if !r.alive() { return None; }
                let Some(c) = r.chats.iter().find(|c| c.id == chat.id) else { return Some(false) };
                if matches!(c.state, Some(SessionState::Working | SessionState::Waiting)) { return None; }
                Some(c.model.as_ref().and_then(|m| m.as_ref()).is_none_or(|m| m == &old))
            });
            if let Some(send) = ready {
                self.provider_moves.remove(&chat);
                if send { self.send_setting(chat, ChatSetting::Model(value), cx); }
            }
        }
    }

    fn send_setting(&mut self, chat: HostItem, setting: ChatSetting, cx: &mut Context<Self>) {
        if let ChatSetting::Mode(mode) = setting {
            return self.change_mode(chat, mode, cx);
        }
        let Some(client) = self.network.client(&chat.host) else {
            return;
        };
        let sent = (chat.clone(), setting.clone());
        let (was, same) = (self.model_of(&chat), self.already(&chat, &setting));
        let task = self.runtime.spawn(async move { client.control_chat(&chat.id, &setting).await });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                let error = match result {
                    Ok(Ok(_)) => {
                        if !same { this.note_setting(&sent.0, &sent.1, was.as_deref()); }
                        this.child_drafts.setting(&sent.0, sent.1);
                        cx.notify();
                        return;
                    }
                    Ok(Err(error)) => error.to_string(),
                    Err(error) => error.to_string(),
                };
                this.with_chat_well(&sent.0, |pane| pane.failure = Some(error));
                cx.notify();
            });
        })
        .detach();
    }

    /// Whether setting is what chat's on already, as its host lists it.
    pub(super) fn already(&self, chat: &HostItem, setting: &ChatSetting) -> bool {
        self.network.read(|app| {
            let listed = app.hosts.remotes.get(&chat.host)?.chats.iter().find(|c| c.id == chat.id)?;
            let on = client_core::chat::ChatOptions::default().for_header(Some(listed), self.frame.models.default.as_deref());
            Some(match setting {
                ChatSetting::Effort(level) => {
                    self.frame.models.find(on.model.as_deref())?.shown_effort(on.effort.as_deref()).as_ref() == Some(level)
                }
                ChatSetting::Mode(mode) => on.mode_or_default() == *mode,
                _ => false,
            })
        }).unwrap_or(false)
    }

    /// chat's model as its host lists it.
    pub(super) fn model_of(&self, chat: &HostItem) -> Option<String> {
        self.network.read(|app| app.hosts.remotes.get(&chat.host)?.chats.iter().find(|c| c.id == chat.id)?.model.clone().flatten())
    }

    /// A setting its agent has taken said in the chat, model was before it; nothing in one not written in yet.
    pub(super) fn note_setting(&self, chat: &HostItem, setting: &ChatSetting, was: Option<&str>) {
        let begun = self.network.read(|app| {
            let remote = app.hosts.remotes.get(&chat.host)?;
            Some(remote.chats.iter().find(|c| c.id == chat.id)?.draft != Some(true))
        });
        if begun == Some(true) && let Some((text, new)) = client_core::chat::setting_note(setting, was, &self.frame.models) {
            self.network.noted(chat, &text, None, new);
        }
    }

    fn setting(&mut self, setting: ChatSetting, cx: &mut Context<Self>) {
        self.menu = None;
        match self
            .view
            .selected_chat
            .clone()
            .filter(|chat| !chat.host.is_empty())
        {
            Some(chat) => {
                if let ChatSetting::Model(value) = &setting {
                    self.provider_moves.remove(&chat);
                    let old = self.model_of(&chat).unwrap_or_default();
                    // (the one it's on: at most one waiting is dropped)
                    if *value == old {
                        return cx.notify();
                    }
                    // (one that starts its agent again would stop the reply: once the turn's over. Another program's
                    // in a chat that's not a Bot's: refused, said now)
                    use client_core::models::{program, starts_again};
                    let taken = program(&old) == program(value) || self.current().is_some_and(|c| c.bot.clone().flatten().is_some());
                    if self.chat_busy() && taken && starts_again(&old, value) {
                        self.provider_moves.insert(chat, (old, value.clone()));
                        return cx.notify();
                    }
                }
                self.send_setting(chat, setting, cx);
            }
            None => self.draft_options.apply(setting),
        }
        cx.notify();
    }

    /// A theme package picked from disk (☰ no longer offers it: Settings → Theme picks the host's).
    #[allow(dead_code)]
    fn load_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: true,
            multiple: false,
            prompt: Some(say("theme_packages.install", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let _ = weak.update_in(cx, |this, window, cx| {
                    match frontend_gpui::theme::load(Some(path)) {
                        Ok(package) => {
                            this.set_theme(package, window, cx);
                            this.backdrop = None;
                            this.scene_frame = None;
                            this.start_scene(path.clone(), window, cx);
                        }
                        Err(error) => this.failure = Some(error.to_string()),
                    }
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// The scene of the package at path behind the window, its frames shown as they come (none: none drawn).
    fn start_scene(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        use futures::StreamExt;
        let (backdrop, mut frames) = scene::start(path);
        self.backdrop = Some(backdrop);
        cx.spawn_in(window, async move |weak, cx| {
            while let Some(event) = frames.next().await {
                let gone = weak
                    .update_in(cx, |this, window, cx| match event {
                        scene::Event::Frame(frame) => {
                            if let Some(old) = this.scene_frame.replace(frame) {
                                let _ = window.drop_image(old);
                            }
                            this.maybe_ready(cx);
                            cx.notify();
                        }
                        scene::Event::Hovered(key) => {
                            this.scene_hovered = key;
                            cx.notify();
                        }
                        // (a present's chat: the one of the sidebar's it was made for)
                        scene::Event::Open(key) => {
                            let chat = this
                                .frame
                                .groups
                                .iter()
                                .flat_map(|group| group.rows.iter())
                                .find(|row| row.chat.id == key)
                                .map(|row| row.item());
                            if let Some(chat) = chat {
                                this.open_chat(chat, window, cx);
                            }
                        }
                    })
                    .is_err();
                if gone {
                    return;
                }
            }
            // (its thread ended: the package has no scene, or it couldn't be drawn; the backdrop stands in)
            let _ = weak.update(cx, |this, cx| {
                if this.scene_frame.is_none() {
                    this.backdrop = None;
                    this.maybe_ready(cx);
                }
            });
        })
        .detach();
    }

    /// (x, y) over the scene where a present can be picked (scene_open), as the scene's px; None elsewhere.
    fn scene_at(&self, at: gpui::Point<gpui::Pixels>) -> Option<(f32, f32)> {
        let (stage, composer) = self.scene_open?;
        let (x, y) = (f32::from(at.x), f32::from(at.y));
        let inside = |r: &baude_scene::Rect| {
            x >= r.x && x <= r.x + r.width && y >= r.y && y <= r.y + r.height
        };
        (inside(&stage) && !inside(&composer)).then_some((x, y))
    }

    pub(super) fn scene_pointer(&mut self, at: gpui::Point<gpui::Pixels>) {
        let Some(backdrop) = &self.backdrop else {
            return;
        };
        if self.scene_down {
            // (a present held: its string follows the pointer wherever it goes)
            backdrop.drag(f32::from(at.x), f32::from(at.y));
        } else {
            backdrop.hover(self.scene_at(at));
        }
    }

    /// The button down on the scene where nothing of the window's own is: what's under it held.
    pub(super) fn scene_press(&mut self, at: gpui::Point<gpui::Pixels>) {
        if let (Some((x, y)), Some(backdrop)) = (self.scene_at(at), &self.backdrop) {
            self.scene_down = true;
            backdrop.press(x, y);
        }
    }

    /// The button up: a press that didn't move taps the present it held, which opens its chat.
    pub(super) fn scene_release(&mut self) {
        if std::mem::take(&mut self.scene_down)
            && let Some(backdrop) = &self.backdrop
        {
            backdrop.release(false);
        }
    }

    fn set_theme(&mut self, package: Theme, window: &mut Window, cx: &mut Context<Self>) {
        // (the Markdown parses kept were coloured for the theme that's going)
        gpui_kit::text::forget_parses();
        let mode = frontend_gpui::theme::asked_mode(cx);
        match frontend_gpui::theme::apply_with_code_font(&package, mode, Some(window), cx) {
            Ok(()) => {
                self.skin = Rc::new(skin::Skin::new(
                    &package,
                    &side_panel::icons(&self.skin_pages),
                ));
                self.package = package;
            }
            Err(error) => self.failure = Some(error.to_string()),
        }
    }
}

/// The code font this process draws with: Settings' as it started (a change since is the next start's).


impl Shell {
    /// ⌘N / Ctrl+N: another Baude window, as the app starts one (its chats and Settings' theme its own to pick),
    /// offset from this one, brought to the front.
    /// A window of the app's own for a view moved out of this one (Move out): the whole Docker or Kubernetes view,
    /// on the same host, over it.
    pub(super) fn open_view_window(&mut self, kind: resources::ResourceWindow, host: String, window: &mut Window, cx: &mut Context<Self>) -> Result<(), String> {
        let package = frontend_gpui::theme::load(None).map_err(|e| e.to_string())?;
        let here = window.bounds();
        let bounds = Bounds { origin: here.origin + point(px(28.), px(28.)), size: here.size };
        let launch = Launch { view_out: Some((kind, host.clone())), ..Launch::default() };
        let opening = open_shell(launch, package, self.runtime.clone(), self.network.clone(), WindowBounds::Windowed(bounds), cx);
        cx.spawn_in(window, async move |weak, cx| {
            let opened = opening.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                use resources::{ResourceWindow, Which};
                let target = match opened {
                    Ok(target) => target,
                    Err(error) => return this.toast(error.to_string(), cx),
                };
                match kind {
                    ResourceWindow::Databases { .. } if this.res_views.databases.as_ref().is_some_and(|d| d.host() == host) => this.db_close(cx),
                    ResourceWindow::Docker if this.res_views.docker.as_ref().and_then(|d| d.host.as_ref()) == Some(&host) => this.res_close(Which::Docker, window, cx),
                    ResourceWindow::Kubernetes if this.res_views.kube.as_ref().and_then(|k| k.host.as_ref()) == Some(&host) => this.res_close(Which::Kube, window, cx),
                    _ => {}
                }
                cx.activate(true);
                let _ = target.update(cx, |_, window, _| window.activate_window());
            });
        })
        .detach();
        Ok(())
    }

    pub(super) fn on_new_window(&mut self, _: &main_menu::NewWindow, window: &mut Window, cx: &mut Context<Self>) {
        let package = match frontend_gpui::theme::load(None) {
            Ok(package) => package,
            Err(error) => {
                self.failure = Some(error.to_string());
                cx.notify();
                return;
            }
        };
        let here = window.bounds();
        let bounds = Bounds { origin: here.origin + point(px(28.), px(28.)), size: here.size };
        let opening = open_shell(Launch::default(), package, self.runtime.clone(), self.network.clone(), WindowBounds::Windowed(bounds), cx);
        cx.spawn(async move |_, cx| {
            if let Ok(window) = opening.await {
                eprintln!("baude: another window opened");
                let _ = cx.update(|cx| {
                    cx.activate(true);
                    let _ = window.update(cx, |_, window, _| window.activate_window());
                });
            }
        })
        .detach();
    }
}

#[derive(Default)]
struct ChatHolds {
    count: usize,
    // A weak reference lets in-flight work distinguish reopening the
    // same chat from keeping it open in another pane.
    lifetime: std::sync::Arc<()>,
}

thread_local! {
    /// How many of the app's windows have each chat attached (one connection serves them all).
    static ATTACHED: std::cell::RefCell<BTreeMap<HostItem, ChatHolds>> = std::cell::RefCell::default();
}

/// A window's hold on chat's attach changed by `by`; how many windows hold it now.
fn held_attach(chat: &HostItem, by: isize) -> (usize, std::sync::Weak<()>) {
    ATTACHED.with_borrow_mut(|all| {
        let holds = all.entry(chat.clone()).or_default();
        holds.count = holds.count.saturating_add_signed(by);
        let now = holds.count;
        let lifetime = std::sync::Arc::downgrade(&holds.lifetime);
        if now == 0 {
            all.remove(chat);
        }
        (now, lifetime)
    })
}

#[test]
fn shared_attach_expires_only_when_the_last_pane_leaves() {
    let chat = HostItem { host: "host".into(), id: "session".into() };
    let (_, first) = held_attach(&chat, 1);
    let (_, other) = held_attach(&chat, 1);
    assert!(first.ptr_eq(&other));
    assert_eq!(held_attach(&chat, -1).0, 1);
    assert!(first.upgrade().is_some());
    assert_eq!(held_attach(&chat, -1).0, 0);
    let (_, reopened) = held_attach(&chat, 1);
    assert!(first.upgrade().is_none());
    assert!(reopened.upgrade().is_some());
    assert_eq!(held_attach(&chat, -1).0, 0);
}

/// A window's (a well's, a call's) hold on chat's attach let go of. The last one's: the chat's host told.
/// The returned task finishes when detach enters the connection queue.
/// Dropping the handle leaves it running, as when a window closes.
fn leave_chat(
    chat: &HostItem,
    network: &Network,
    runtime: &tokio::runtime::Handle,
) -> Option<tokio::task::JoinHandle<()>> {
    if held_attach(chat, -1).0 > 0 {
        return None;
    }
    let client = network.client(&chat.host)?;
    let id = chat.id.clone();
    Some(runtime.spawn(async move {
        let _ = client.detach_chat(&id).await;
    }))
}

impl Drop for Shell {
    /// A window closed: its hold on its chat's attach let go of, its other wells' too, and its Signal state.
    fn drop(&mut self) {
        let others = self.wells.iter_mut().filter_map(|well| well.attached.take());
        for chat in self.attached.take().into_iter().chain(others) {
            leave_chat(&chat, &self.network, self.runtime.handle());
        }
        if let Some(id) = self.me {
            side_panel::signal::forget(id);
        }
    }
}

impl Shell {
    /// Settings' Restart on binary change (GTK's watch_rebuilds): the app's own program file looked at every 2 s, and
    /// once a new build has replaced it and settled (client_core::restart::Rebuilt), the app restarts onto it as ☰ →
    /// Restart Baude does (its window, chat and drafts put back), while the setting's on. One window watches: a restart
    /// replaces the whole process.
    fn watch_rebuilds(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // (the window watching: any window takes it up when none does, its own closing letting it go)
        thread_local! {
            static WATCHER: std::cell::Cell<Option<gpui::EntityId>> = const { std::cell::Cell::new(None) };
            /// The process's one watch: the file as the app started from it (not as a later window found it).
            static REBUILT: std::cell::RefCell<client_core::restart::Rebuilt> =
                std::cell::RefCell::new(client_core::restart::Rebuilt::new(client_core::restart::program_stamp()));
        }
        REBUILT.with(|_| ());
        let me = cx.entity_id();
        cx.spawn_in(window, async move |weak, cx| {
            let mut checked = None;
            loop {
                cx.background_executor().timer(Duration::from_secs(2)).await;
                if WATCHER.with(|w| {
                    let held = w.get().unwrap_or(me);
                    w.set(Some(held));
                    held != me
                }) {
                    if weak.upgrade().is_none() {
                        return;
                    }
                    continue;
                }
                let now = cx.background_executor().spawn(async { client_core::restart::program_stamp() }).await;
                let mut settled = REBUILT.with_borrow_mut(|r| r.seen(now));
                // (checked by the system while the app's still up, whether it restarts by itself or is asked to; a build
                // since is looked at anew)
                if settled && checked != now {
                    checked = now;
                    settled = cx
                        .background_executor()
                        .spawn(async move {
                            if let Some(program) = client_core::restart::program_path() {
                                baude_children::checked(&program);
                            }
                            client_core::restart::program_stamp() == now
                        })
                        .await;
                }
                // (asked outside any window's update, as it looks into each; not now: again on the next tick)
                let clear = settled && gpui::AsyncApp::update(cx, app_update::may_restart);
                let Ok(failed) = weak.update_in(cx, |this, window, cx| {
                    if clear && this.area.settings.restart_on_rebuild == Some(true) {
                        eprintln!("baude: the program was rebuilt, restarting onto it");
                        this.restart_app(window, cx);
                        // (still here: it failed, said in a toast; not tried again for this build)
                        return true;
                    }
                    false
                }) else {
                    WATCHER.with(|w| w.set(None));
                    return;
                };
                if failed {
                    REBUILT.with_borrow_mut(|r| r.gave_up(now));
                }
            }
        })
        .detach();
    }
}

impl Shell {
    /// Ctrl+N: a new chat, as the sidebar's New session.
    pub(super) fn on_new_session(&mut self, _: &main_menu::NewSession, _: &mut Window, cx: &mut Context<Self>) {
        let cwd = self.cwd.clone();
        self.start(cwd, cx);
    }
}

#[cfg(target_os="macos")]
fn capture_native(window:&Window,path:&std::path::Path)->Option<()>{
    use raw_window_handle::{HasWindowHandle,RawWindowHandle};
    let RawWindowHandle::AppKit(raw)=HasWindowHandle::window_handle(window).ok()?.as_raw() else{return None};
    // The view is borrowed from this live GPUI window on the main thread.
    let view=unsafe{&*raw.ns_view.as_ptr().cast::<objc2_app_kit::NSView>()};
    client_core::frame::snapshot_window(&*view.window()?,path)
}

impl Shell {
    /// The open chat told seen to its host (the wire's seen, as the phone does: its blue unread dot cleared everywhere)
    /// once you're looking at its end: this window in front, the chat the page shown, scrolled to its newest. Told once
    /// a chat and end; a refusal forgotten, so the next look tells it again (client_core::desktop::seen_to_tell).
    fn tell_seen(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty() && !c.id.is_empty()) else { return };
        if !self.window_active || self.view.inbox_open || self.aside.is_some() || !self.area.overlays.is_empty() {
            return;
        }
        // (at its end, or all of it in sight once it's laid out: not a chat just opened, its heights not known yet)
        match self.list.is_scrolled_to_end() {
            Some(true) => {}
            None if f32::from(self.list.viewport_bounds().size.height) > 0. && self.list.item_count() == self.shown.len() => {}
            _ => return,
        }
        if self.seen_failed.is_some_and(|at| at.elapsed() < std::time::Duration::from_secs(5)) {
            return;
        }
        let Some((end, upto)) = self.network.read(|app| client_core::desktop::seen_to_tell(app, &item)) else { return };
        if self.seen_told.get(&item) == Some(&end) {
            return;
        }
        let Some(client) = self.network.client(&item.host) else { return };
        self.seen_told.insert(item.clone(), end.clone());
        let message = client_core::wire::types::Seen { op: client_core::wire::types::SeenOp::Value, req: None, trace: None, session: item.id.clone(), upto: upto.into() };
        let task = self.runtime.spawn(async move { client.call_or_error::<_, client_core::wire::types::SeenSet>(&message).await });
        let key = item.clone();
        cx.spawn(async move |weak, cx| {
            // (taken only if its host says it's seen up to that end, as GTK's: refused, short, or lost, told again later)
            let taken = matches!(task.await, Ok(Ok(Ok(set))) if set.seen.as_ref().and_then(Option::as_ref).is_some_and(|seen| seen.uuid == end));
            if !taken {
                let _ = weak.update(cx, |this, cx| {
                    this.seen_told.remove(&key);
                    this.seen_failed = Some(std::time::Instant::now());
                    // (looked at again once the wait's over)
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(std::time::Duration::from_secs(5)).await;
                        let _ = weak.update(cx, |_, cx| cx.notify());
                    })
                    .detach();
                });
            }
        })
        .detach();
    }
}

/// ⌘↵ held in a busy chat's box (Shell::start_jump_hold): since when; frozen, the scene's fill.
pub(crate) struct JumpHold {
    owner: Option<HostItem>,
    fired: bool,
    at: std::time::Instant,
    frozen: Option<f32>,
}
