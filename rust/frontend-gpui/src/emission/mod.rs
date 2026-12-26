//! Emission in GPUI: its window (the bars on the title bar: back, forward, reload, the address with what's been to
//! before offered, a new tab, its profile, its menu with Save as PDF…; one borderless tab strip with more than one tab;
//! the page set into the frame), its pages on wry, its profile's socket for a Bot's tools (Control), its tabs kept
//! for the next browser on its profile, and the theme's scene behind it.

mod activity;
mod web;
#[cfg(target_os = "linux")]
mod pdf;
mod credentials;
#[cfg(target_os = "macos")]
pub mod host;
mod profile_menu;
mod asks;
#[cfg(target_os = "macos")]
mod edit;
#[cfg(target_os = "macos")]
mod unseen;
#[cfg(all(target_os = "macos", feature = "snapshot"))]
pub use unseen::Awake;
#[cfg(target_os = "linux")]
mod x11;
#[cfg(target_os = "linux")]
pub mod typing;

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    process::ExitCode,
    rc::Rc,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use crate::{assets::Assets, theme as gpui_theme};
use client_core::{
    copy::say,
    emission::{
        AGENT_IDLE_S, APP_ID, ICON, POLL_MS,
        address::{HOME_PAGE, address, download_path, downloads_folder, pdf_name},
        control::{Browser, Control, Fut, PageState, Web},
        history::{History, SHOWN},
        passwords, route,
        profiles::{
            self, add_profile, data_home, keep_pages, lock_profile, open_pages, profile_id,
            profile_socket,
        },
        protocol::{ControlRequest, DownloadInfo, ErrorReply, InfoReply, OkReply, OpenRequest, PhoneNoteRequest, RequestHead},
    },
    lines::{self, Asked},
};
use gpui::{
    App, AppContext, AsyncApp, Context, Entity, InteractiveElement, IntoElement,
    ParentElement, Render, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window,
    WindowHandle, WindowOptions, div,
    prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme, Disableable, Root, ThemeMode,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
    menu::{DropdownMenu, PopupMenuItem},
    wry,
};
use web::WryWeb;

pub struct Launch {
    pub profile: String,
    pub url: Option<String>,
    pub size: Option<(i32, i32)>,
    pub theme: Option<PathBuf>,
    /// The theme's Settings': another picked there while it's open is taken at once. (Not one it was started with.)
    pub settings_theme: bool,
    pub dark: bool,
    pub agent: bool,
    pub snapshot: Option<PathBuf>,
}

/// A tab being dragged along the strip, drawn as its title under the pointer.
#[derive(Clone)]
struct DragTab {
    id: String,
    label: String,
}

impl Render for DragTab {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::tab_strip::dragged(self.label.clone(), cx).text_size(cx.theme().font_size)
    }
}

struct Tab {
    id: String,
    web: Rc<WryWeb>,
    last: RefCell<PageState>,
    noted: RefCell<(String, String)>,
}

/// The window's pages and profile, as Control and the window both see them.
impl Model {
    /// Whether its page is to be seen: not hidden (its pane closed, its own dialog up), not out of sight for not being
    /// drawn, not covered by something its window draws over it (or covered, its picture still to come).
    fn shows(&self) -> bool {
        !self.hidden.get() && !self.unseen.get() && (!self.covered.get() || self.owed.get())
    }

    /// Something the window draws over it, or nothing now (BaudeInternal#573, #809: Send Feedback, a dialog, a menu
    /// over Baude's Browser page left the native page drawn over them). Covered: a picture of the page in its place,
    /// the page out of sight; uncovered: the page itself again.
    /// Whether that's a change.
    fn set_covered(&self, on: bool) -> bool {
        if self.covered.replace(on) == on {
            return false;
        }
        // (its own dialog's picture, if one's up, is its own, taken before the page was hidden)
        let dialog = self.dialog.borrow().is_some();
        if on {
            if !dialog {
                self.freeze();
            }
            return true;
        }
        self.owed.set(false);
        if !dialog {
            self.frozen.borrow_mut().take();
        }
        if let Some(view) = self.current().and_then(|t| t.web.view()) {
            let _ = view.set_visible(self.shows());
        }
        true
    }

    /// Whether something that floats is over the page, at bounds. (A toast or a tooltip isn't counted where there's no
    /// picture of a page to put in its place (Windows): it'd go blank for each. Nor once the page is typed in under it.)
    fn under(&self, bounds: gpui::Bounds<gpui::Pixels>, window: &mut Window, cx: &mut App) -> bool {
        use gpui_kit::{WindowExt, above::Over};
        let mut over = gpui_kit::above::over(window, bounds);
        if !window.notifications(cx).is_empty() {
            over = over.max(Over::Passing);
        }
        #[cfg(target_os = "linux")]
        if over != Over::Passing {
            self.typed_under.set(false);
        } else if self.typed_under.get() {
            return false;
        }
        over == Over::Held || over == Over::Passing && !cfg!(target_os = "windows")
    }

    /// Whether each page has the keys told to it as it's drawn: the one in front, while the window's focus is on it.
    #[cfg(target_os = "linux")]
    fn give_keys(&self, bounds: gpui::Bounds<gpui::Pixels>, window: &mut Window, cx: &mut App) {
        let has = self.focus.is_focused(window) && window.is_window_active() && self.shows();
        // (what was held when the keys went is let go of there, as the page hears no more of it)
        let had = self.had_keys.replace(has);
        let was = if has == had { self.held.get() } else { self.held.replace(if has { window.modifiers() } else { Default::default() }) };
        let front = self.selected.borrow().clone();
        for tab in self.tabs.borrow().iter() {
            let Some(view) = tab.web.view() else { continue };
            let mine = has && front.as_ref() == Some(&tab.id);
            if had && !has && front.as_ref() == Some(&tab.id) {
                typing::modifiers(&view, was, Default::default());
            }
            typing::focus(&view, mine);
            if mine {
                window.handle_input(&self.focus, typing::Written { view, bounds, marked: Rc::clone(&self.marked) }, cx);
            }
        }
    }

    /// The page in front given the keys as the window's focus comes back to it (a menu or a dialog over it closed: the
    /// click that opened it had made them GPUI's, keys_to_gpui). Only the page itself puts the focus on it otherwise, as
    /// it takes the keys (edit.rs).
    #[cfg(target_os = "macos")]
    fn give_keys(&self, window: &mut Window, cx: &mut App) {
        let has = self.focus.is_focused(window) && self.shows();
        let had = self.had_keys.replace(has);
        if let Some(view) = self.current().filter(|_| has && !had).and_then(|t| t.web.view()) {
            window.defer(cx, move |_, _| {
                let _ = view.focus();
            });
        }
    }

    /// Covered: the tab in front's picture taken, then the page put out of sight as the picture's shown in its place.
    /// Not in within FREEZE_MS (what's over the page mustn't wait for it): the page goes without it, and it's shown once
    /// it is. A picture come back for a tab no longer in front, or once uncovered, let go of.
    fn freeze(&self) {
        /// Long enough for a page's picture as a rule: hidden before it, every menu and tooltip had the page blink.
        const FREEZE_MS: u64 = 120;
        self.frozen.borrow_mut().take();
        let turn = self.freezes.get() + 1;
        self.freezes.set(turn);
        let (tab, cx) = (self.current(), self.cx.borrow().clone());
        let view = tab.as_ref().and_then(|t| t.web.view());
        self.owed.set(view.is_some() && cx.is_some());
        if let Some(view) = &view {
            let _ = view.set_visible(self.shows());
        }
        let (Some(tab), Some(cx), true) = (tab, cx, self.owed.get()) else { return };
        let (shot, me, id) = (tab.web.snapshot(), self.weak.clone(), tab.id.clone());
        cx.spawn(async move |cx| {
            // (still covered, by the same turn, the same tab in front)
            let still = || me.upgrade().filter(|me| me.covered.get() && me.freezes.get() == turn && me.current().is_some_and(|t| t.id == id));
            let settle = |picture: Option<_>| {
                let Some(me) = still() else { return };
                *me.frozen.borrow_mut() = picture.and_then(asks::render_picture);
                me.owed.set(false);
                if let Some(view) = me.current().and_then(|t| t.web.view()) {
                    let _ = view.set_visible(me.shows());
                }
                me.refresh();
            };
            let late = cx.background_executor().timer(Duration::from_millis(FREEZE_MS));
            match futures::future::select(shot, late).await {
                futures::future::Either::Left((picture, _)) => settle(picture.ok()),
                futures::future::Either::Right((_, shot)) => {
                    settle(None);
                    settle(shot.await.ok());
                }
            }
        })
        .detach();
    }
}

fn may_change(op: &str) -> bool {
    !matches!(op, "tabs" | "screenshot" | "zoom" | "read_page" | "find" | "get_text"
        | "wait" | "console" | "network" | "prompts" | "sites" | "downloads")
}

#[test]
fn retry_warning_is_for_potential_actions() {
    for op in ["screenshot", "read_page", "wait", "get_text", "tabs"] {
        assert!(!may_change(op));
    }
    for op in ["click", "type", "javascript", "navigate", "form_input", "key"] {
        assert!(may_change(op));
    }
}

struct PendingCommand<'a>(&'a Model);

impl Drop for PendingCommand<'_> {
    fn drop(&mut self) {
        self.0.interrupt("bot_browser.cancelled_during_action");
    }
}

/// What a page is made in: its window, by the system's own name for it, and how large it is.
struct PageWindow {
    #[cfg(not(target_os = "linux"))]
    native: raw_window_handle::WindowHandle<'static>,
    size: gpui::Size<gpui::Pixels>,
}

impl PageWindow {
    fn of(window: &Window) -> Option<Self> {
        Some(Self {
            // SAFETY: a page is made at once in a window that's open; closed meanwhile (Windows), making it fails.
            #[cfg(not(target_os = "linux"))]
            native: unsafe {
                use raw_window_handle::{HasWindowHandle, WindowHandle};
                WindowHandle::borrow_raw(HasWindowHandle::window_handle(window).ok()?.as_raw())
            },
            size: window.viewport_size(),
        })
    }
}

pub struct Model {
    weak: std::rc::Weak<Self>,
    hosted: bool,
    hidden: Cell<bool>,
    /// How many times something's covered it: a picture asked for in an earlier one isn't this one's.
    freezes: Cell<u32>,
    /// Covered, its picture still to come and not late yet: the page not hidden yet (freeze).
    owed: Cell<bool>,
    /// Out of sight because its place isn't drawn this frame (a Bot's browser hosted in Baude, host.rs): shown again
    /// as it's drawn. Apart from hidden (a dialog over it, its pane closed), which a draw doesn't undo.
    unseen: Cell<bool>,
    /// Covered by something its window draws over it (a dialog, Send Feedback, a sheet: Baude's, BaudeInternal#573):
    /// a native page is above everything the window draws, so it's put out of sight and a picture of it shown in its
    /// place till nothing's over it.
    covered: Cell<bool>,
    /// Its window's focus while the page has the keys (edit.rs, typing.rs).
    focus: gpui::FocusHandle,
    /// What was held (Shift, Ctrl, …) when the page was last told.
    #[cfg(target_os = "linux")]
    held: Cell<gpui::Modifiers>,
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    had_keys: Cell<bool>,
    /// Whether what an input method is composing is in the page (typing.rs).
    #[cfg(target_os = "linux")]
    marked: Rc<Cell<bool>>,
    /// Typed in under a toast or a tooltip: the page is live till that's gone.
    #[cfg(target_os = "linux")]
    typed_under: Cell<bool>,
    clicked: Rc<Cell<bool>>,
    listener: RefCell<Option<gpui::Task<()>>>,
    controller: RefCell<std::rc::Weak<Control<Model>>>,
    agent: bool,
    profile: RefCell<String>,
    routing: RefCell<route::Routing>,
    profile_id: RefCell<String>,
    tabs: RefCell<Vec<Rc<Tab>>>,
    selected: RefCell<Option<String>>,
    made: Cell<u32>,
    run: String,
    history: RefCell<History>,
    downloads: RefCell<Vec<DownloadInfo>>,
    /// What's to be said in the window's banner (a download saved, or why it wasn't), and the file it's about: taken
    /// by the window as it's drawn (EmissionView::tell).
    said: RefCell<Option<(String, Option<PathBuf>)>>,
    handle: RefCell<Option<WindowHandle<Root>>>,
    cx: RefCell<Option<AsyncApp>>,
    /// Pages a page asked to open in a window of their own: opened in tabs here.
    asked_open: Arc<Mutex<Vec<String>>>,
    kept: Cell<bool>,
    /// What the Bot's next request is told (its browser was on a phone till now: phone_note), and that its pages were
    /// opened again (restored from their addresses), each kept on disk till it's told (pending_note).
    note: RefCell<Option<String>>,
    reopened: RefCell<Option<String>>,
    /// Why it's going ("idle", "moved"), kept with its tabs for the next browser on its profile to tell its Bot.
    leaving: RefCell<Option<String>>,
    // The listener runs commands serially. Shutdown must answer the current
    // request before GPUI stops polling the cancelled listener task.
    command: RefCell<Option<(Asked, bool)>>,
    open_said: RefCell<Option<(Vec<String>, usize, Option<String>)>>,
    used: Cell<Instant>,
    done: Cell<bool>,
    /// A Bot's own window's size from before a watcher made the page its own size (fit), for once no one's watching.
    unfitted: Cell<Option<gpui::Size<gpui::Pixels>>>,
    /// A Bot's browser hosted in Baude (host.rs): what's done as it's let go of (its profile's lock let go of a moment
    /// on, unless it's taken again), in place of Drop's.
    released: RefCell<Option<Box<dyn Fn()>>>,
    /// A page's asks waiting (asks.rs): its alert, confirm, prompt, sign-in or files, the oldest first; how many made.
    waiting: RefCell<Vec<asks::Waiting>>,
    asked: Cell<u32>,
    /// The prompt whose dialog is up (a person's window).
    dialog: RefCell<Option<String>>,
    /// A picture of the page while a dialog's over it (the page itself out of sight).
    frozen: RefCell<Option<Arc<gpui::RenderImage>>>,
    #[cfg(not(target_os = "macos"))]
    contexts: RefCell<std::collections::HashMap<String, wry::WebContext>>,
}

pub fn run(launch: Launch) -> ExitCode {
    crate::log_to_stderr();
    // (a Bot's, started by Copy Sign-ins, has that thread's signals: macOS blocks them on its background ones, and it
    // stayed when told to stop)
    #[cfg(unix)]
    // SAFETY: an empty set of this thread's own; no others are running yet.
    unsafe {
        let mut none: libc::sigset_t = std::mem::zeroed();
        libc::sigemptyset(&mut none);
        libc::pthread_sigmask(libc::SIG_SETMASK, &none, std::ptr::null_mut());
    }
    let package = match gpui_theme::load_at_start(launch.theme.as_deref(), "emission") {
        Ok(package) => package,
        Err(error) => {
            eprintln!("emission: the theme: {error}");
            return ExitCode::FAILURE;
        }
    };
    // (wry's pages are WebKitGTK here: GTK 3 started on this thread, its events run beside GPUI's)
    #[cfg(target_os = "linux")]
    if let Err(error) = gtk3::init() {
        eprintln!("emission: GTK, for the pages: {error}");
        return ExitCode::FAILURE;
    }
    // (WebKitGTK sizes a page's text from GTK's font: the desktop's, as libadwaita gives the gtk-rs frontend's pages)
    #[cfg(target_os = "linux")]
    if let (Some(settings), Some((family, px))) =
        (gtk3::Settings::default(), crate::theme::desktop_font())
    {
        use gtk3::prelude::GtkSettingsExt;
        settings.set_gtk_font_name(Some(&format!("{family} {}", px * 72. / 96.)));
    }
    crate::app_window::application()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            // (its own logo on the Dock: only once GPUI's made its application, whose class it needs to be)
            client_core::app_list::show_logo(ICON);
            gpui_kit::init(cx);
            #[cfg(target_os = "linux")]
            typing::init(cx);
            #[cfg(target_os = "linux")]
            crate::asked::init(cx);
            gpui_kit::motion::follow(cx);
            crate::picture::init(cx);
            #[cfg(target_os = "linux")]
            gtk_beside(cx);
            // (light or dark as the system has it (gpui_kit::init read it), as Baude's and Record's are; --dark for a shot)
            let mode = if launch.dark { ThemeMode::Dark } else { cx.theme().mode };
            if let Err(error) = gpui_theme::apply(&package, mode, None, cx) {
                eprintln!("emission: the theme {}: {error}", package.name);
            }
            let dress = crate::scene::dress(&package, launch.theme.as_deref(), cx);
            let pid = profile_id(&launch.profile).unwrap_or_else(|| add_profile(&launch.profile));
            let model = Model::new(launch.profile.clone(), pid.clone(), launch.agent, false, cx);
            let control = Control::new(Rc::clone(&model));
            let bounds = crate::app_window::place(launch.size, (1280., 900.), cx);
            let m = Rc::clone(&model);
            let c = Rc::clone(&control);
            let opening = cx.open_window(
                WindowOptions {
                    show: !launch.agent && !crate::snapshot::hidden(launch.snapshot.is_some()),
                    ..crate::app_window::options(bounds, Some(APP_ID))
                },
                move |window, cx| {
                    window.set_window_title("Emission");
                    // Only a standalone Emission owns the native window. A hosted page keeps Baude's icon.
                    #[cfg(target_os = "linux")]
                    crate::accent::WindowLogo::default().sync(ICON, None, window);
                    if !launch.dark {
                        gpui_theme::follow_appearance(window);
                    }
                    let view = cx.new(|cx| {
                        let mut view = EmissionView::new(m, c, dress, window, cx);
                        if launch.settings_theme {
                            view.follow_theme(launch.theme.clone(), window, cx);
                        }
                        view
                    });
                    cx.new(|cx| Root::new(view, window, cx))
                },
            );
            // (the window opens as a task: the rest once it's open)
            cx.spawn(async move |cx| {
                let handle = opening.await.expect("open the Emission window");
                if let Some(path) = launch.snapshot.clone() {
                    crate::snapshot::once_settled(handle.into(), path, "emission", cx);
                }
                cx.update(|cx| {
                    *model.handle.borrow_mut() = Some(handle);
                    if lock_profile(&pid) {
                        listen(&model, &control, &pid, cx);
                        // (the tabs made once the app's running, outside any update: a page is set into the window through it)
                        let (m, url, agent) = (Rc::clone(&model), launch.url.clone(), launch.agent);
                        cx.spawn(async move |_| {
                            let (urls, selected, why) = open_pages(&pid);
                            m.told_reopened(&pid, &urls, why.as_deref());
                            for u in &urls {
                                m.open_tab(Some(u));
                            }
                            if let Some(url) = &url {
                                m.open_tab(Some(url));
                            } else if let Some(id) = urls
                                .get(selected)
                                .and(m.tabs.borrow().get(selected).map(|t| t.id.clone()))
                            {
                                m.select(&id);
                            } else if urls.is_empty() {
                                m.open_tab(Some(if agent { "about:blank" } else { HOME_PAGE }));
                            }
                            m.kept.set(true);
                        })
                        .detach();
                    }
                    let m = Rc::clone(&model);
                    cx.spawn(async move |cx| {
                        loop {
                            cx.background_executor()
                                .timer(Duration::from_millis(POLL_MS))
                                .await;
                            if m.done.get() || !m.tick(cx) {
                                break;
                            }
                        }
                    })
                    .detach();
                    std::mem::forget(model);
                    std::mem::forget(control);
                });
            })
            .detach();
        });
    ExitCode::SUCCESS
}

/// The profile's socket: each request answered on the app's thread.
fn listen(model: &Rc<Model>, control: &Rc<Control<Model>>, pid: &str, cx: &mut App) {
    model.controller.replace(Rc::downgrade(control));
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Asked>();
    let Ok(path) = profile_socket(pid) else {
        return;
    };
    let server = match lines::Server::listen(path, "emission-profile", tx) {
        Ok(s) => s,
        Err(why) => return eprintln!("emission: the profile's socket: {why}"),
    };
    let (model, control) = (Rc::clone(model), Rc::clone(control));
    let pid_here = pid.to_owned();
    let target = Rc::clone(&model);
    let task = cx.spawn(async move |cx| {
        let hub = Rc::new(RefCell::new(client_core::emission::watch::WatchHub::new()));
        let _server = server;
        while let Some(asked) = rx.recv().await {
            let head: RequestHead = asked.parse().unwrap_or_default();
            if head.op != "info" {
                model.used.set(Instant::now());
            }
            match head.op.as_str() {
                "info" => asked.answer_typed(&InfoReply {
                    agent: model.agent,
                    hosted: model.hosted,
                    profile: model.profile.borrow().clone(),
                    pid: std::process::id(),
                    tabs: model.tabs.borrow().len(),
                    // (in hand (a page loading, an ask waiting): not idle, whatever its last request's age)
                    idle_s: if model.busy() { 0.0 } else { model.used.get().elapsed().as_secs_f64() },
                    commit: option_env!("BAUDE_COMMIT").map(str::to_owned),
                    watchers: hub.borrow().len(),
                }),
                // (☰ → Browser: the person's own window of this profile brought to the front)
                "show" => {
                    if !model.agent && *model.profile_id.borrow() == *pid_here {
                        model.with_window(|window, _| window.activate_window());
                        asked.answer_typed(&OkReply { ok: true });
                    } else {
                        asked.answer_typed(&ErrorReply { error: "not a window of that profile's".into(), prompts: None });
                    }
                }
                // (its browser was on a phone till now: what the Bot's next request is told, in place of what a phone
                // said before; "": that taken out)
                "phone_note" => {
                    let Ok(said) = asked.parse::<PhoneNoteRequest>() else {
                        asked.fail("a phone_note needs its note");
                        continue;
                    };
                    *model.note.borrow_mut() = profiles::phone_note(&pid_here, &said.note.unwrap_or_default());
                    asked.answer_typed(&OkReply { ok: true });
                }
                // (asked to go (its Emission wanted elsewhere: moved into Baude, or let go of): left a moment on, so
                // the answer's sent)
                "quit" => {
                    asked.answer_typed(&OkReply { ok: true });
                    let m = Rc::clone(&model);
                    let why = head.from_pane.then_some("moved");
                    cx.spawn(async move |cx| {
                        cx.background_executor().timer(Duration::from_millis(100)).await;
                        m.leave(why);
                    })
                    .detach();
                }
                "open" => {
                    let req: OpenRequest = asked.parse().unwrap_or_default();
                    for u in &req.urls {
                        model.open_tab(Some(u));
                    }
                    asked.answer_typed(&OkReply { ok: true });
                }
                _ => {
                    let pid = model.profile_id.borrow().clone();
                    let bots = profiles::profiles()
                        .into_iter()
                        .any(|p| p.id == pid && p.bot.is_some());
                    if !bots && !head.from_pane {
                        asked.fail("Emission takes tools' requests for a Bot's own profile only");
                        continue;
                    }
                    if !model.agent && head.from_pane && Some(&pid) == profile_id(profiles::DEFAULT).as_ref() {
                        if head.op == "exit_nodes" {
                            model.routing.borrow().reply(asked);
                            continue;
                        }
                        if head.op == "exit_node" {
                            let key = asked.parse::<serde_json::Value>().ok()
                                .and_then(|v| v.get("node")?.as_str().map(str::to_owned));
                            let Some(key) = key else { asked.fail(say("emission.exit_node_missing", &[])); continue };
                            if model.routing.borrow().pending { asked.fail(say("emission.exit_node_busy", &[])); continue; }
                            model.routing.borrow_mut().pending = true;
                            let worker = cx.background_spawn(async move { route::Route::connect(key) });
                            let target = model.clone();
                            cx.spawn(async move |_| {
                                match target.apply_route(worker.await) {
                                    Ok(()) => target.routing.borrow().reply(asked),
                                    Err(e) => asked.fail(e),
                                }
                            }).detach();
                            continue;
                        }
                    }
                    // (a watcher's own size for the page: a Bot's window only, never a person's or one of Baude's; the
                    // Bot's size back once it's gone read-only, unless another's watching)
                    if head.op == "resize" {
                        if !head.from_pane {
                            model.unfitted.set(None); // (the Bot's own word on its size: kept)
                        } else if !model.agent || model.hosted {
                            asked.answer_typed(&OkReply { ok: true });
                            continue;
                        } else if head.restore {
                            if hub.borrow().len() <= 1 {
                                model.unfit();
                            }
                            asked.answer_typed(&OkReply { ok: true });
                            continue;
                        } else if model.unfitted.get().is_none() {
                            model.unfitted.set(model.with_window(|window, _| window.viewport_size()));
                        }
                        // (a window no one's seen hasn't been drawn: its page put where the bars leave it, or it's
                        // measured where open_tab guessed)
                        if !model.hosted {
                            model.draw_now();
                        }
                    }
                    if head.op == "watch" {
                        let request = asked.parse().unwrap_or_default();
                        if let Some((stream,leftover)) = asked.keep_async_with_leftover() {
                            let start = hub.borrow().is_empty();
                            hub.borrow_mut().add(stream,leftover,&request);
                            if start {
                                let (hub, owner, control) = (hub.clone(), Rc::downgrade(&model), control.clone());
                                // (watched: its window in, where no one sees it, so WebKit draws its page as it changes)
                                #[cfg(target_os = "macos")]
                                if model.agent
                                    && !model.hosted
                                    && let Some(win) = model.with_window(|window, _| unseen::native(window)).flatten()
                                {
                                    unseen::put_in(&win);
                                }
                                let kicked = hub.borrow().kicked();
                                cx.spawn(async move |cx| {
                                    use client_core::emission::protocol::{WatchState,PageNow};
                                    #[cfg(target_os = "macos")]
                                    let _awake = unseen::Awake::new("its browser is being watched");
                                    // (a Bot's browser hosted in Baude, out of sight while it's watched: since when)
                                    let mut unseen: Option<Instant> = None;
                                    loop {
                                        hub.borrow_mut().prune();
                                        let Some(m) = owner.upgrade() else { break };
                                        if hub.borrow().is_empty() || m.done.get() {break}
                                        let tab = m.current();
                                        let view = tab.as_ref().and_then(|t|t.web.view()).and_then(|v|v.bounds().ok())
                                            .map(|r| {let size=r.size.to_logical::<u32>(1.);[size.width,size.height]});
                                        let now = tab.as_ref().map(|t|{
                                            let s=t.web.state();
                                            PageNow { title:s.title,url:s.url,loading:s.loading,back:s.can_back,
                                                forward:s.can_forward,progress:t.web.progress() }
                                        });
                                        hub.borrow_mut().push_state(WatchState {
                                            profile:m.profile(),agent:m.agent,view,now,selected:m.selected(),
                                            tabs:m.tabs().iter().map(|(id,web)|control.describe(id,web)).collect(),
                                            downloads:m.downloads().into_iter().rev().take(5).collect(),
                                            prompts:m.prompts(None),pointer:control.pointer_log(),
                                        });
                                        if let Some(t)=tab && let Some(within) = hub.borrow_mut().want_capture() {
                                            let capture = t.web.frame(within);
                                            let frames = hub.clone();
                                            let source = owner.clone();
                                            cx.spawn(async move |_| match capture.await {
                                                Ok(pic) => frames.borrow_mut().push_frame(pic,view),
                                                Err(reason) => frames.borrow_mut().capture_failed(reason, source.upgrade().is_some_and(|m| m.handing_off())),
                                            }).detach();
                                        }
                                        // (hosted in Baude and not shown there, watched from elsewhere (a Browser page
                                        // in another app, the phone): its page isn't drawn here, so its frames would
                                        // never come. Let go of after a moment (Baude may be about to show it), as
                                        // GTK's: the Bot's again in an Emission of its own, which draws them where
                                        // no one sees, and its watchers (their sockets closed now) find it there)
                                        if m.release_hidden(&mut unseen, Instant::now()) {
                                            hub.borrow_mut().clear();
                                            break;
                                        }
                                        let delay=hub.borrow_mut().pace_ms();
                                        // (or at once, as something's done: not what's left of a wait begun at rest)
                                        tokio::select! {
                                            () = cx.background_executor().timer(Duration::from_millis(delay)) => {}
                                            () = kicked.notified() => {}
                                        }
                                    }
                                    if let Some(m) = owner.upgrade().filter(|m| m.agent && !m.hosted) {
                                        m.unfit();
                                    }
                                }).detach();
                            }
                        }
                        continue;
                    }
                    hub.borrow_mut().kick();
                    // (what the Bot's to be told of its browser (opened again, on a phone till now): with this reply,
                    // once; not to the person's Browser page)
                    let req: ControlRequest = match asked.parse() {
                        Ok(r) => r,
                        Err(e) => {
                            asked.fail(format!("bad request: {e}"));
                            continue;
                        }
                    };
                    // (taken only by a request that's run: one that couldn't be read leaves them for the next)
                    let told: Vec<String> =
                        [model.reopened.borrow().clone(), model.note.borrow().clone()].into_iter().flatten().collect();
                    let note = (!told.is_empty() && !head.from_pane).then(|| {
                        *model.note.borrow_mut() = None;
                        *model.reopened.borrow_mut() = None;
                        profiles::pending_note(&pid_here, Some(""), "note");
                        profiles::pending_note(&pid_here, Some(""), "reopen");
                        told.join(" ")
                    });
                    let can_change = may_change(&req.op);
                    model.command.replace(Some((asked, can_change)));
                    let _pending = PendingCommand(&model);
                    // Hold a real socket click at dispatch in the headless interruption test.
                    #[cfg(test)]
                    if pid_here == "personal-test" && req.op == "click" {
                        std::future::pending::<()>().await;
                    }
                    let mut reply = control.run(req).await;
                    let Some((asked, _)) = model.command.take() else { break };
                    if let Some(note) = note {
                        reply.set_note(note);
                    }
                    asked.answer_typed(&reply);
                }
            }
        }
    });
    target.listener.replace(Some(task));
}

impl Model {
    fn apply_route(&self, result: Result<Option<route::Route>, String>) -> Result<(), String> {
        let m = self;
        m.routing.borrow_mut().apply(result, |port| {
                    #[cfg(target_os = "macos")]
                    return route::set_proxy(&m.profile_id.borrow(), port);
                    #[cfg(target_os = "linux")]
                    {
                        use webkit2gtk::{
                            NetworkProxyMode, NetworkProxySettings, WebContextExt, WebViewExt,
                            WebsiteDataManagerExt,
                        };
                        use wry::WebViewExtUnix;
                        let manager = m
                            .current()
                            .and_then(|t| t.web.view())
                            .and_then(|v| v.webview().context())
                            .and_then(|c| c.website_data_manager())
                            .ok_or_else(|| say("emission.no_session", &[]))?;
                        if let Some(port) = port {
                            let mut config =
                                NetworkProxySettings::new(Some(&format!("socks5://127.0.0.1:{port}")), &[]);
                            manager.set_network_proxy_settings(NetworkProxyMode::Custom, Some(&mut config));
                        } else {
                            manager.set_network_proxy_settings(NetworkProxyMode::Default, None)
                        }
                        Ok(())
                    }
                    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
                    Err(say("emission.no_routing", &[]))
        })?;

        if let Some(t) = self.current() { t.web.reload(); }
        self.refresh();
        Ok(())
    }

    fn new(profile: String, pid: String, agent: bool, hosted: bool, cx: &App) -> Rc<Self> {
        Rc::new_cyclic(|weak| Model {
            weak: weak.clone(),
            hosted,
            hidden: Cell::new(false),
            covered: Cell::new(false),
            focus: cx.focus_handle(),
            #[cfg(target_os = "linux")]
            held: Cell::default(),
            #[cfg(any(target_os = "linux", target_os = "macos"))]
            had_keys: Cell::default(),
            #[cfg(target_os = "linux")]
            marked: Rc::default(),
            #[cfg(target_os = "linux")]
            typed_under: Cell::default(),
            unseen: Cell::new(false),
            freezes: Cell::new(0),
            owed: Cell::new(false),
            clicked: Rc::default(),
            listener: RefCell::default(),
            controller: RefCell::default(),
            agent: agent,
            profile: RefCell::new(profile),
            routing: RefCell::default(),
            profile_id: RefCell::new(pid.clone()),
            tabs: RefCell::new(Vec::new()),
            selected: RefCell::new(None),
            made: Cell::new(0),
            run: format!("-{:04x}", std::process::id() as u16),
            history: RefCell::new(History::new(&data_home(), &pid)),
            downloads: RefCell::new(Vec::new()),
            said: RefCell::new(None),
            handle: RefCell::new(None),
            cx: RefCell::new(Some(cx.to_async())),
            asked_open: Arc::default(),
            kept: Cell::new(false),
            note: RefCell::new(agent.then(|| profiles::pending_note(&pid, None, "note")).flatten()),
            reopened: RefCell::new(agent.then(|| profiles::pending_note(&pid, None, "reopen")).flatten()),
            leaving: RefCell::new(None),
            command: RefCell::default(),
            open_said: RefCell::new(None),
            used: Cell::new(Instant::now()),
            done: Cell::new(false),
            unfitted: Cell::new(None),
            released: RefCell::default(),
            waiting: RefCell::default(),
            asked: Cell::new(0),
            dialog: RefCell::default(),
            frozen: RefCell::default(),
            #[cfg(not(target_os = "macos"))]
            contexts: RefCell::new(std::collections::HashMap::new()),
        })
    }

    fn handing_off(&self) -> bool {
        self.released.borrow().is_some() && (self.hidden.get() || self.unseen.get())
    }

    fn release_hidden(&self, unseen: &mut Option<Instant>, now: Instant) -> bool {
        if !self.handing_off() {
            *unseen = None;
            return false;
        }
        if now.duration_since(*unseen.get_or_insert(now)) <= Duration::from_secs(2) {
            return false;
        }
        self.interrupt("bot_browser.hidden_during_action");
        self.let_go();
        true
    }

    fn interrupt(&self, cause: &str) {
        if let Some((asked, can_change)) = self.command.take() {
            let reason = say(cause, &[]);
            asked.interrupt(if can_change {
                say("bot_browser.interrupted", &[("reason", reason.into())])
            } else {
                reason
            });
        }
    }

    fn release_pages(&self) {
        self.interrupt(match self.leaving.borrow().as_deref() {
            Some("window_closed") => "bot_browser.closed_during_action",
            Some("idle") => "bot_browser.idle_during_action",
            Some("moved") => "bot_browser.moved_during_action",
            _ if self.hosted && !self.agent => "bot_browser.personal_during_action",
            _ => "bot_browser.cancelled_during_action",
        });
        self.listener.take();
        self.cancel_waiting(None);
        let control = self.controller.take().upgrade();
        for tab in self.tabs.take() {
            if let Some(c) = &control { c.forget_tab(&tab.id); }
            tab.web.close();
        }
    }

    /// Let go of (a Bot's browser hosted in Baude: asked to go, or idle out of sight): its tabs written down, its
    /// socket and pages closed, then released (host.rs: its lock let go of a moment on). Once.
    fn let_go(&self) {
        if self.done.replace(true) {
            return;
        }
        self.keep(true);
        self.release_pages();
        if let Some(release) = self.released.borrow().as_ref() {
            release();
        }
    }

    /// A Bot's browser opened again with its last one's pages: the Bot's told so with its next request (kept on disk
    /// till it is), why its last one went said (profiles::reopened_note, as the gtk-rs window's).
    fn told_reopened(&self, pid: &str, urls: &[String], why: Option<&str>) {
        if !self.agent {
            return;
        }
        let said = profiles::reopened_note(urls, why);
        profiles::pending_note(pid, Some(said.as_deref().unwrap_or("")), "reopen");
        *self.reopened.borrow_mut() = said;
    }

    /// Gone, for why ("idle", "moved", or its owner's quit): its tabs kept with why for the next browser on its profile,
    /// then let go of if Baude hosts it, else its window closed and the app quit.
    fn leave(&self, why: Option<&str>) {
        if self.done.get() {
            return;
        }
        if let Some(why) = why {
            *self.leaving.borrow_mut() = Some(why.to_owned());
        }
        if self.released.borrow().is_some() {
            return self.let_go();
        }
        // (the person's own browser hosted in Baude (its Browser page): its pages let go of, never Baude quit, as GTK's
        // leave only destroys a hosted window)
        if self.hosted {
            self.keep(true);
            self.done.set(true);
            self.release_pages();
            return;
        }
        self.keep(true);
        self.done.set(true);
        self.with_window(|_, cx| cx.quit());
    }

    /// Something's in hand: a page loading, or a page's ask waiting.
    fn busy(&self) -> bool {
        !self.waiting.borrow().is_empty() || self.tabs.borrow().iter().any(|t| t.last.borrow().loading)
    }

    fn with_window<T>(&self, f: impl FnOnce(&mut Window, &mut App) -> T) -> Option<T> {
        let handle = (*self.handle.borrow())?;
        let mut cx = self.cx.borrow().clone()?;
        handle.update(&mut cx, |_, window, cx| f(window, cx)).ok()
    }

    fn refresh(&self) {
        self.with_window(|window, _| window.refresh());
    }

    /// Its window drawn now: its page is put where the draw puts it, and a window no one sees isn't drawn by itself.
    /// (Not through with_window, which has the window's view out, to be drawn here.)
    fn draw_now(&self) {
        let (Some(handle), Some(mut cx)) = (*self.handle.borrow(), self.cx.borrow().clone()) else { return };
        let _ = cx.update_window(handle.into(), |_, window, cx| window.draw(cx).clear(cx));
    }

    /// Its window made size, and drawn so once it is.
    fn sized(&self, size: gpui::Size<gpui::Pixels>) {
        self.with_window(|window, _| window.resize(size));
        let Some(cx) = self.cx.borrow().clone() else { return };
        let me = self.weak.clone();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_millis(20)).await;
            if let Some(me) = me.upgrade() {
                me.draw_now();
            }
        })
        .detach();
    }

    /// The Bot's own size back, if a watcher had made the page its own.
    fn unfit(&self) {
        if let Some(size) = self.unfitted.take() {
            self.sized(size);
        }
    }

    fn open_tab(self: &Rc<Self>, url: Option<&str>) -> Rc<Tab> {
        self.made.set(self.made.get() + 1);
        let id = format!("tab{}{}", self.made.get(), self.run);
        let (web, pending) = WryWeb::new();
        let tab = Rc::new(Tab {
            id: id.clone(),
            web: Rc::clone(&web),
            last: RefCell::new(PageState::default()),
            noted: RefCell::new((String::new(), String::new())),
        });
        let pid = self.profile_id.borrow().clone();
        let url = url.map(address);
        let asked = Arc::clone(&self.asked_open);
        let me = Rc::downgrade(self);
        let (title, loading) = (Rc::clone(&web.title), Rc::clone(&web.loading));
        #[cfg(target_os = "macos")]
        let nav_page = Rc::downgrade(&web);
        let tab_id = id.clone();
        // (in the strip before its page is made: on Windows that runs the window's messages, more tabs asked for among them)
        self.tabs.borrow_mut().push(Rc::clone(&tab));
        let build = move |window: &PageWindow| {
            #[cfg(not(target_os = "macos"))]
            let mut contexts = me.upgrade().map(|m| m.contexts.borrow_mut().remove(&pid));
            #[cfg(not(target_os = "macos"))]
            let mut context = contexts
                .take()
                .flatten()
                .unwrap_or_else(|| wry::WebContext::new(Some(data_home().join("profiles").join(&pid))));
            #[cfg(target_os = "linux")]
            // Wry defaults to a handler which claims decide-destination before
            // our profile can distinguish a viewer PDF from a normal download.
            let builder = wry::WebViewBuilder::new_with_attributes(wry::WebViewAttributes {
                context: Some(&mut context),
                download_started_handler: None,
                ..Default::default()
            });
            #[cfg(not(any(target_os = "macos", target_os = "linux")))]
            let builder = wry::WebViewBuilder::new_with_web_context(&mut context);
            #[cfg(target_os = "macos")]
            let builder = {
                use wry::WebViewBuilderExtDarwin;
                let id = uuid_bytes(&pid);
                wry::WebViewBuilder::new()
                    .with_data_store_identifier(id)
                    .with_back_forward_navigation_gestures(true)
            };
            #[cfg(target_os="macos")]
            let builder={
                let owner=me.clone();
                let page=nav_page;
                builder.with_navigation_handler(move|url|{
                    let Some(owner)=owner.upgrade() else{return false};
                    let result=owner.routing.borrow_mut().navigation(&url);
                    if let Err(e)=result{
                        if let Some(page)=page.upgrade(){page.failed(&url,&e)}
                        return false
                    }
                    true
                })
            };
            let me2 = me.clone();
            let clicked=me.upgrade().map(|m|m.clicked.clone());
            let builder=if me.upgrade().is_some_and(|m|m.hosted){
                builder.with_initialization_script("window.addEventListener('pointerdown', e => { if(e.isTrusted) window.ipc.postMessage('pane.select'); }, true)")
            }else{builder};
            let receive = move |body: &str| {
                if body == "pane.select" {
                    if let Some(clicked) = &clicked { clicked.set(true); }
                } else {
                    web::answered(&pending, body);
                }
            };
            #[cfg(not(target_os = "linux"))]
            let builder = builder.with_ipc_handler(move |req| receive(req.body()));
            let builder = builder
                .with_url(url.clone().unwrap_or_else(|| "about:blank".into()))
                .with_document_title_changed_handler(move |t| *title.borrow_mut() = t)
                .with_on_page_load_handler({
                    let (owner, tab) = (me.clone(), tab_id.clone());
                    move |ev, _url| {
                        let started = matches!(ev, wry::PageLoadEvent::Started);
                        loading.set(started);
                        // (a new document committed (wry's Started is WebKit's didCommitNavigation on macOS: never a
                        // #fragment, a pushState, a download or a 204): what the old one left waiting answered no,
                        // as GTK's)
                        #[cfg(target_os = "macos")]
                        if started && let Some(m) = owner.upgrade() {
                            m.cancel_waiting(Some(&tab));
                        }
                    }
                })
                .with_new_window_req_handler(move |url, _| {
                    if let Ok(mut a) = asked.lock() {
                        a.push(url);
                    }
                    wry::NewWindowResponse::Deny
                });
            // (where each download under way was put, by its address: WebKit doesn't say once it's done, so on a Mac
            // nothing was ever said of one. Two of one address at once can be said in each other's place: the address
            // is all there is to tell them by)
            let going: Rc<RefCell<Vec<(String, PathBuf)>>> = Rc::default();
            #[cfg(not(target_os = "linux"))]
            let put = Rc::clone(&going);
            let completed = move |url: String, path: Option<PathBuf>, ok: bool| {
                let kept = {
                    let mut going = going.borrow_mut();
                    going.iter().position(|(u, _)| *u == url).map(|at| going.remove(at).1)
                };
                let path = path.or(kept);
                // (failed with nowhere to show for it: said, by the name its address gives)
                if let (Some(m), None, false) = (me2.upgrade(), &path, ok) {
                    let name = url.rsplit('/').next().filter(|n| !n.is_empty()).unwrap_or("download").to_string();
                    let why = say("emission.download_failed", &[]);
                    *m.said.borrow_mut() = Some((say("file_view.download_failed", &[("name", name.as_str().into()), ("why", why.as_str().into())]), None));
                    m.downloads.borrow_mut().push(DownloadInfo { name, path: None, error: Some(why) });
                    m.refresh();
                    return;
                }
                if let (Some(m), Some(path)) = (me2.upgrade(), path) {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                    // (said in the banner, its Show opening its folder; kept for
                    // the tools)
                    let why = (!ok).then(|| say("emission.download_failed", &[]));
                    *m.said.borrow_mut() = Some(match &why {
                        None => (say("emission.download_saved", &[("name", name.to_string().into())]), Some(path.clone())),
                        Some(why) => (say("file_view.download_failed", &[("name", name.as_str().into()), ("why", why.as_str().into())]), None),
                    });
                    m.downloads.borrow_mut().push(DownloadInfo {
                        name,
                        path: ok.then(|| path.to_string_lossy().into_owned()),
                        error: why,
                    });
                    m.refresh();
                }
            };
            #[cfg(not(target_os = "linux"))]
            let builder = builder.with_download_started_handler(move |url, path| {
                    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| {
                        url.rsplit('/').next().unwrap_or("download").to_string()
                    });
                    *path = download_path(&name);
                    put.borrow_mut().push((url, path.clone()));
                    true
                })
                .with_download_completed_handler(completed);
            // (on Linux into GPUI's X11 window as the X server has it: GPUI won't hand its handle over)
            #[cfg(target_os = "linux")]
            let view = {
                match x11::own_window(if me.upgrade().is_some_and(|m|m.hosted){"baude"}else{APP_ID}) {
                    Some(parent) => builder.build_as_child(&parent),
                    None => Err(wry::Error::UnsupportedWindowHandle),
                }
            };
            #[cfg(not(target_os = "linux"))]
            let view = builder.build_as_child(&window.native);
            // Wry 0.53 builds an HTTP request from the page URI and unwraps it
            // before invoking its IPC callback. Valid WebKit addresses (file:///…)
            // need not be HTTP URIs. Read the registered channel directly instead.
            #[cfg(target_os = "linux")]
            if let Ok(v) = &view {
                use webkit2gtk::{UserContentManagerExt, WebViewExt};
                use wry::WebViewExtUnix;
                pdf::install(&v.webview(), completed);
                let owner = me.clone();
                typing::install(v, move || {
                    if let Some(m) = owner.upgrade() {
                        m.later(|m, window, cx| window.focus(&m.focus, cx));
                    }
                });
                // (a page just opened has the keys, as on a Mac, unless they're in use: an address or a name being
                // typed; not a Bot's, nor one in another window's pane)
                if let Some(m) = me.upgrade().filter(|m| !m.hosted && !m.agent) {
                    m.with_window(|window, cx| {
                        if window.focused(cx).is_none() {
                            window.focus(&m.focus, cx);
                        }
                    });
                }
                if let Some(manager) = v.webview().user_content_manager() {
                    manager.connect_script_message_received(Some("ipc"), move |_, message| {
                        if let Some(value) = message.js_value() {
                            receive(&value.to_string());
                        }
                    });
                }
            }
            // (a place under the bar, the window's size, before it's drawn: a Bot's window is never shown, nor is a
            // Bot's browser hosted in Baude till its Browser page shows it, so neither's drawn, and a page with no size
            // has nothing on screen to click or read. Drawn, its place is page()'s)
            // (one hosted in another window and shown there (a frame's, the quad's) not: it's placed as it's drawn, and
            // till then it'd lie over the window's other panes)
            let unseen = me.upgrade().is_none_or(|m| !m.hosted || m.hidden.get() || m.unseen.get());
            let view = view.inspect(|v| {
                if !unseen {
                    return;
                }
                let size = window.size;
                let bar = crate::header::HEIGHT;
                let _ = v.set_bounds(wry::Rect {
                    position: wry::dpi::Position::Logical(wry::dpi::LogicalPosition::new(0., f64::from(bar))),
                    size: wry::dpi::Size::Logical(wry::dpi::LogicalSize::new(
                        f64::from(f32::from(size.width)),
                        f64::from((f32::from(size.height) - bar).max(1.)),
                    )),
                });
            });
            // (a Bot's page counts as seen with its window in unseen, under everything: unseen.rs)
            #[cfg(target_os = "macos")]
            let view = view.inspect(|v| {
                use wry::WebViewExtMacOS;
                // The native child has just been created on the AppKit thread.
                let page = v.webview();
                edit::keys(v);
                unsafe { page.setAllowsMagnification(true) };
                debug_assert!(unsafe { page.allowsMagnification() && page.allowsBackForwardNavigationGestures() });
                if me.upgrade().is_some_and(|m| m.agent && !m.hosted) {
                    unseen::never_covered(v);
                }
            });
            #[cfg(not(target_os = "macos"))]
            if let Some(m) = me.upgrade() {
                m.contexts.borrow_mut().insert(pid.clone(), context);
            }
            view
        };
        // (made with nothing of GPUI's in use: on Windows what the window's sent meanwhile is GPUI's to answer)
        let built = self.with_window(|window, _| PageWindow::of(window)).flatten().map(|window| build(&window));
        // (its tab closed meanwhile: its page goes too)
        let there = self.tabs.borrow().iter().any(|t| t.id == id);
        match built {
            _ if !there => {}
            Some(Ok(view)) => {
                // (the profile's tracking prevention, as it was left: Prevent Cross-Site Tracking)
                #[cfg(target_os = "macos")]
                web::block_tracking(&view, profiles::blocks_tracking(&self.profile_id.borrow()));
                // (what WebKit asks of the page (its dialogs, a sign-in, files) to this window: asks.rs)
                #[cfg(target_os = "macos")]
                asks::hooks::register(&view, self, &id);
                *web.view.borrow_mut() = Some(Rc::new(view))
            }
            Some(Err(why)) => eprintln!("emission: a page couldn't be made: {why}"),
            None => {}
        }
        if there {
            self.select(&id);
        }
        tab
    }

    /// A tab dragged to another's place in the strip.
    fn move_tab(&self, id: &str, to: usize) {
        let mut tabs = self.tabs.borrow_mut();
        if let Some(from) = tabs.iter().position(|t| t.id == id) {
            let tab = tabs.remove(from);
            let to = to.min(tabs.len());
            tabs.insert(to, tab);
        }
        drop(tabs);
        // (kept in its new order, as the next start restores them)
        self.keep(false);
        self.refresh();
    }

    fn current(&self) -> Option<Rc<Tab>> {
        let sel = self.selected.borrow().clone()?;
        self.tabs.borrow().iter().find(|t| t.id == sel).cloned()
    }

    fn close_tab(&self, id: &str) {
        let at = self.tabs.borrow().iter().position(|t| t.id == id);
        let tab = {
            let mut tabs = self.tabs.borrow_mut();
            tabs.iter().position(|t| t.id == id).map(|i| tabs.remove(i))
        };
        // (its page's asks let go of first: cancelled, as closing their dialogs would)
        self.cancel_waiting(Some(id));
        if let Some(t) = tab {
            if let Some(control) = self.controller.borrow().upgrade() {
                control.forget_tab(id);
            }
            t.web.close();
        }
        if self.selected.borrow().as_deref() == Some(id) {
            // (the tab that took its place, else the one before it, as libadwaita's tab view picks)
            let next = {
                let tabs = self.tabs.borrow();
                at.and_then(|i| tabs.get(i).or_else(|| i.checked_sub(1).and_then(|j| tabs.get(j)))).map(|t| t.id.clone())
            };
            *self.selected.borrow_mut() = None;
            if let Some(next) = next {
                Browser::select(self, &next);
            }
        }
        if self.tabs.borrow().is_empty() {
            self.keep(true);
            if self.hosted {
                self.asked_open.lock().unwrap().push(if self.agent { "about:blank" } else { HOME_PAGE }.into());
            } else {
                self.done.set(true);
                self.with_window(|_, cx| cx.quit());
            }
        }
        self.refresh();
    }

    fn keep(&self, fresh: bool) {
        if !self.kept.get() {
            return;
        }
        let now = self.selected.borrow().clone();
        let mut urls = Vec::new();
        let mut selected = 0;
        for t in self.tabs.borrow().iter() {
            let url = if fresh {
                t.web.state().url
            } else {
                t.last.borrow().url.clone()
            };
            if !url.is_empty() && url != "about:blank" {
                if now.as_deref() == Some(t.id.as_str()) {
                    selected = urls.len();
                }
                urls.push(url);
            }
        }
        // (why it went, for the next browser on its profile to tell its Bot; its owner's own, said as such)
        let why = self.leaving.borrow().clone().or_else(|| (!self.agent).then(|| "owner".to_string()));
        let said = (urls, selected, why);
        if self.open_said.borrow().as_ref() != Some(&said) {
            keep_pages(
                &self.profile_id.borrow(),
                &said.0,
                said.1,
                said.2.as_deref(),
            );
            *self.open_said.borrow_mut() = Some(said);
        }
    }

    /// The tabs' states read (each page's title, address, progress, back and forward), shown as they change.
    fn tick(self: &Rc<Self>, _cx: &mut AsyncApp) -> bool {
        // (a Bot's own Emission, unused a while with nothing waiting: gone, its tabs kept for the next to restore
        // and its Bot told why (hosted, its host lets it go when idle and out of sight))
        if self.agent
            && !self.hosted
            && self.used.get().elapsed() > Duration::from_secs(AGENT_IDLE_S)
            && self.waiting.borrow().is_empty()
        {
            self.leave(Some("idle"));
            return false;
        }
        let opened: Vec<String> = self
            .asked_open
            .lock()
            .map(|mut a| std::mem::take(&mut *a))
            .unwrap_or_default();
        for u in opened {
            self.open_tab(Some(&u));
        }
        let mut changed = self.routing.borrow_mut().check();
        for t in self.tabs.borrow().clone() {
            let now = t.web.state();
            let was = t.last.borrow().clone();
            if now.url != was.url
                || now.title != was.title
                || now.loading != was.loading
                || now.can_back != was.can_back
            {
                changed = true;
                if !now.loading
                    && !now.url.is_empty()
                    && t.web.failure.borrow().as_deref() != Some(now.url.as_str())
                {
                    let mut noted = t.noted.borrow_mut();
                    if now.url != noted.0 {
                        *noted = (now.url.clone(), now.title.clone());
                        let _ = self
                            .history
                            .borrow_mut()
                            .note(&now.url, &now.title, None, true);
                    } else if !now.title.is_empty() && now.title != noted.1 {
                        noted.1 = now.title.clone();
                        let _ = self
                            .history
                            .borrow_mut()
                            .note(&now.url, &now.title, None, false);
                    }
                }
                *t.last.borrow_mut() = now;
            }
        }
        // (the page in front loading, in sight: drawn again each tick, its progress moving)
        if changed || (!self.hidden.get() && self.current().is_some_and(|t| t.last.borrow().loading)) {
            self.refresh();
        }
        self.keep(false);
        true
    }
}

#[cfg(target_os = "macos")]
fn uuid_bytes(pid: &str) -> [u8; 16] {
    let hex: String = pid.chars().filter(char::is_ascii_hexdigit).collect();
    let mut out = [0u8; 16];
    for (i, b) in out.iter_mut().enumerate() {
        *b = hex
            .get(i * 2..i * 2 + 2)
            .and_then(|h| u8::from_str_radix(h, 16).ok())
            .unwrap_or(0);
    }
    out
}

impl Browser for Model {
    type Web = WryWeb;

    fn tabs(&self) -> Vec<(String, Rc<WryWeb>)> {
        self.tabs
            .borrow()
            .iter()
            .map(|t| (t.id.clone(), Rc::clone(&t.web)))
            .collect()
    }

    fn selected(&self) -> Option<String> {
        self.selected.borrow().clone()
    }

    fn select(&self, id: &str) {
        *self.selected.borrow_mut() = Some(id.to_string());
        for t in self.tabs.borrow().iter() {
            if let Some(v) = t.web.view() {
                let _ = v.set_visible(self.shows() && t.id == id);
            }
        }
        // (covered: the picture is the tab now in front's)
        if self.covered.get() && self.dialog.borrow().is_none() {
            self.freeze();
        }
        self.refresh();
    }

    fn open(&self, url: &str) -> (String, Rc<WryWeb>) {
        // (the model's Rc, found again: Control holds it)
        let me = self.weak.upgrade().expect("live browser");
        let t = me.open_tab(Some(url));
        (t.id.clone(), Rc::clone(&t.web))
    }

    fn close(&self, id: &str) {
        self.close_tab(id);
    }

    fn resize(&self, w: i64, h: i64, inner: (i64, i64)) {
        if self.hosted {
            return; // (Baude's window: a person's)
        }
        if let Some(now) = self.with_window(|window, _| window.viewport_size()) {
            let more = |now: gpui::Pixels, want: i64, had: i64| now + gpui::px((want - had) as f32);
            self.sized(gpui::size(more(now.width, w, inner.0), more(now.height, h, inner.1)));
        }
    }

    fn profile(&self) -> String {
        self.profile.borrow().clone()
    }

    fn downloads(&self) -> Vec<DownloadInfo> {
        self.downloads.borrow().clone()
    }

    fn prompts(&self, tab: Option<&str>) -> Vec<client_core::emission::protocol::PromptInfo> {
        self.waiting_prompts(tab)
    }

    fn answer_prompt(&self, ans: &client_core::emission::protocol::PromptAnswer) -> Result<(), String> {
        self.weak.upgrade().ok_or("the browser's closing")?.answer_waiting(ans)
    }

    fn cookies(&self) -> Fut<Result<Vec<client_core::emission::protocol::Cookie>, String>> {
        let view = self.current().and_then(|tab| tab.web.view());
        Box::pin(async move {
            let view = view.ok_or_else(|| say("emission.open_to_read", &[]))?;
            view.cookies().map_err(|error| error.to_string()).map(|cookies| {
                cookies.into_iter().map(|cookie| client_core::emission::protocol::Cookie {
                    name: cookie.name().to_owned(),
                    value: cookie.value().to_owned(),
                    domain: cookie.domain().unwrap_or_default().to_owned(),
                    path: cookie.path().unwrap_or("/").to_owned(),
                    expires: cookie.expires_datetime().map(|date| date.unix_timestamp()),
                    secure: cookie.secure().unwrap_or(false),
                    http_only: cookie.http_only().unwrap_or(false),
                    same_site: cookie.same_site().map(|policy| policy.to_string()),
                }).collect()
            })
        })
    }

    fn add_cookies(&self, cookies: Vec<client_core::emission::protocol::Cookie>) -> Fut<Result<usize, String>> {
        let view = self.current().and_then(|tab| tab.web.view());
        Box::pin(async move {
            let view = view.ok_or_else(|| say("emission.open_to_import", &[]))?;
            let mut added = 0;
            for cookie in cookies {
                let mut builder = wry::cookie::Cookie::build((cookie.name, cookie.value))
                    .domain(cookie.domain)
                    .path(if cookie.path.is_empty() { "/".to_owned() } else { cookie.path })
                    .secure(cookie.secure)
                    .http_only(cookie.http_only);
                if let Some(expires) = cookie.expires {
                    let date = wry::cookie::time::OffsetDateTime::from_unix_timestamp(expires)
                        .map_err(|_| say("emission.cookie_expiry", &[]))?;
                    builder = builder.expires(date);
                }
                if let Some(policy) = cookie.same_site {
                    let policy = match policy.to_ascii_lowercase().as_str() {
                        "strict" => wry::cookie::SameSite::Strict,
                        "lax" => wry::cookie::SameSite::Lax,
                        "none" => wry::cookie::SameSite::None,
                        _ => return Err(say("emission.cookie_same_site", &[])),
                    };
                    builder = builder.same_site(policy);
                }
                view.set_cookie(&builder.build()).map_err(|error| error.to_string())?;
                added += 1;
            }
            Ok(added)
        })
    }

    fn sleep(&self, d: Duration) -> Fut<()> {
        let cx = self.cx.borrow().clone();
        Box::pin(async move {
            if let Some(cx) = cx {
                cx.background_executor().timer(d).await;
            }
        })
    }
}

/// The window: its bars and tabs over the page, and the theme's scene behind.
pub struct EmissionView {
    model: Rc<Model>,
    control: Rc<Control<Model>>,
    address: Entity<InputState>,
    exit_search: Entity<InputState>,
    /// The header's width as last drawn.
    bar_width: Rc<Cell<f32>>,
    offers: Vec<client_core::emission::history::Suggestion>,
    dress: crate::scene::Dress,
    backdrop: Option<crate::scene::Backdrop>,
    frame: Option<Arc<gpui::RenderImage>>,
    /// The theme's scene's frames taken as they come: dropped with it, so none of one theme's is shown in another.
    frames: Option<gpui::Task<()>>,
    typing: bool,
    told: Option<(String, Option<PathBuf>)>,
    /// Which time the banner was told, so an older one's timer doesn't take a newer one away.
    told_at: u64,
    told_seen: Option<String>,
    /// The address's suggestion picked with ↑ ↓, if one is.
    offer_pick: Option<usize>,
}

impl EmissionView {
    fn new(
        model: Rc<Model>,
        control: Rc<Control<Model>>,
        dress: crate::scene::Dress,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let address =
            cx.new(|cx| InputState::new(window, cx).placeholder(say("browser.address", &[])));
        cx.subscribe_in(
            &address,
            window,
            |this, input, ev: &InputEvent, window, cx| match ev {
                InputEvent::PressEnter { .. } => {
                    // (the suggestion picked with ↑ ↓, else what's typed, as the gtk-rs address's popover)
                    let text = input.read(cx).value().to_string();
                    let to = match this.offer_pick.and_then(|i| this.offers.get(i)) {
                        Some(o) => o.url.clone(),
                        None => client_core::emission::address::address(&text),
                    };
                    if let Some(t) = this.model.current() {
                        t.web.load(&to);
                        // (what's typed next is for the page asked for)
                        #[cfg(target_os = "linux")]
                        window.focus(&this.model.focus, cx);
                    }
                    #[cfg(not(target_os = "linux"))]
                    let _ = window;
                    this.offers.clear();
                    this.offer_pick = None;
                    this.typing = false;
                    cx.notify();
                }
                InputEvent::Change => {
                    if this.typing {
                        let text = input.read(cx).value().to_string();
                        this.offers = this.model.history.borrow_mut().suggest(&text, None, SHOWN);
                        this.offer_pick = None;
                        cx.notify();
                    }
                }
                InputEvent::Focus => this.typing = true,
                InputEvent::Blur => {
                    // (a moment's grace, so a click on a suggestion lands before the list goes)
                    this.typing = false;
                    cx.spawn(async move |this, cx| {
                        cx.background_executor().timer(Duration::from_millis(150)).await;
                        let _ = this.update(cx, |this, cx| {
                            if !this.typing {
                                this.offers.clear();
                                this.offer_pick = None;
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                }
            },
        )
        .detach();
        let mut me = Self {
            model,
            control,
            exit_search: crate::host_list::search(window, cx),
            bar_width: Rc::default(),
            address,
            offers: Vec::new(),
            dress,
            backdrop: None,
            frame: None,
            frames: None,
            typing: false,
            told: None,
            told_at: 0,
            told_seen: None,
            offer_pick: None,
        };
        me.start_scene(window, cx);
        me
    }

    /// The theme's scene behind the window, its frames shown as they come (none: the plain background).
    fn start_scene(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        (self.backdrop, self.frames) = (None, None);
        // (each frame let go of once it's no longer shown: gpui keeps a picture it's drawn till it's told)
        if let Some(old) = self.frame.take() {
            let _ = window.drop_image(old);
        }
        let Some(path) = self.dress.scene.clone() else { return };
        let (backdrop, mut frames) = crate::scene::start(path);
        self.backdrop = Some(backdrop);
        self.frames = Some(cx.spawn_in(window, async move |this, cx| {
            use futures::StreamExt;
            while let Some(frame) = frames.next().await {
                let shown = this.update_in(cx, |this, window, cx| {
                    if let Some(old) = this.frame.replace(frame) {
                        let _ = window.drop_image(old);
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    break;
                }
            }
        }));
    }

    /// Settings' theme followed: another picked (in Baude, or any app) while this window's open is taken at once.
    /// on: the one it's in now.
    fn follow_theme(&mut self, mut on: Option<PathBuf>, window: &mut Window, cx: &mut Context<Self>) {
        let Ok(file) = client_core::state::SettingsFile::open_default() else { return };
        cx.spawn_in(window, async move |this, cx| {
            let mut changes = file.subscribe();
            // (one picked as it was starting, too)
            changes.mark_changed();
            while changes.changed().await.is_ok() {
                let picked = client_core::themes::picked_in(&changes.borrow_and_update());
                if picked == on {
                    continue;
                }
                if this.update_in(cx, |this, window, cx| this.take_theme(picked.as_deref(), window, cx)).is_err() {
                    return;
                }
                on = picked;
            }
        })
        .detach();
    }

    fn take_theme(&mut self, path: Option<&std::path::Path>, window: &mut Window, cx: &mut Context<Self>) {
        let mode = gpui_theme::asked_mode(cx);
        let taken = gpui_theme::load_picked(path).and_then(|package| {
            gpui_theme::apply(&package, mode, Some(window), cx).map_err(|e| e.to_string())?;
            Ok(package)
        });
        match taken {
            Ok(package) => {
                self.dress = crate::scene::dress(&package, path, cx);
                self.start_scene(window, cx);
                window.refresh();
            }
            // (one that can't be read: the window stays as it is)
            Err(error) => eprintln!("emission: the theme: {error}"),
        }
    }

    fn change_route(&mut self, name: String, cx: &mut Context<Self>) {
        if self.model.routing.borrow().pending {
            return;
        }
        self.model.routing.borrow_mut().pending = true;
        cx.notify();
        let task = cx.background_spawn(async move { route::Route::connect(name) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |this, cx| {
                let m = &this.model;
                if let Err(e) = m.apply_route(result) {
                    this.told = Some((e, None));
                }
                cx.notify();
            });
        })
        .detach();
    }

    fn clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let profile=self.model.profile.borrow().clone();
        cx.spawn_in(window, async move |this,cx| {
            let answer=cx.prompt(gpui::PromptLevel::Warning, &say("emission.clear_history_ask", &[("profile", profile.to_string().into())]), Some(&say("emission.clear_history_body", &[])), &[say("common.cancel", &[]).as_str(), &say("emission.clear_history", &[])]).await;
            if answer != Ok(1) {return;}
            let _=this.update(cx, |this,cx| {
                let result=this.model.history.borrow_mut().clear();
                this.offers.clear();
                this.told=Some((match result {Ok(())=>say("emission.history_cleared", &[]),Err(e)=>say("emission.history_not_cleared", &[("why", e.to_string().into())])},None));
                cx.notify();
            });
        }).detach();
    }

    fn import_passwords(&mut self, cx: &mut Context<Self>) {
        let pid = self.model.profile_id.borrow().clone();
        let paths = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some(say("emission.import_passwords", &[]).into()),
        });
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(paths))) = paths.await else { return };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            let msg = cx
                .background_spawn(async move { passwords::import(&pid, &path) })
                .await
                .unwrap_or_else(|e| e);
            let _ = this.update(cx, |this, cx| {
                this.told = Some((msg, None));
                cx.notify()
            });
        })
        .detach();
    }

    fn fill_password(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.model.current() else { return };
        let url = tab.web.state().url;
        let pid = self.model.profile_id.borrow().clone();
        let task = cx.background_spawn(async move { passwords::choices(&pid, &url) });
        cx.spawn_in(window, async move |this, cx| {
            let choices = match task.await {
                Err(e) => {
                    let _ = this.update(cx, |this, cx| {
                        this.told = Some((e, None));
                        cx.notify()
                    });
                    return;
                }
                Ok(c) => c,
            };
            let labels = choices.labels();
            let cancel = say("common.cancel", &[]);
            let buttons = labels.iter().chain([&cancel]).map(String::as_str).collect::<Vec<_>>();
            let Ok(i) = cx
                .prompt(
                    gpui::PromptLevel::Warning,
                    &say("emission.fill_ask", &[("site", choices.site.to_string().into())]),
                    Some(&say("emission.fill_warning", &[])),
                    &buttons,
                )
                .await
            else {
                return;
            };
            let Some(js) = choices.script(i) else { return };
            if !this
                .update(cx, |this, _| {
                    this.model.current().is_some_and(|t| Rc::ptr_eq(&t, &tab))
                })
                .unwrap_or(false)
                || passwords::origin(&tab.web.state().url).as_ref() != Some(&choices.site)
            {
                return;
            }
            if tab.web.run_js(js, false).await.as_deref() != Ok("true") {
                let _ = this.update(cx, |this, cx| {
                    this.told = Some((say("emission.no_login_form", &[]), None));
                    cx.notify()
                });
            }
        })
        .detach();
    }

    fn ask_pdf(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.model.current() else {
            return;
        };
        let st = tab.web.state();
        let name = pdf_name(&st.title, &st.url);
        let asked = cx.prompt_for_new_path(&downloads_folder(), Some(&name));
        let control = Rc::clone(&self.control);
        let _ = window;
        cx.spawn(async move |this, cx| {
            let Ok(Ok(Some(path))) = asked.await else {
                return;
            };
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let made = control.save_pdf(&tab.web, path.clone()).await;
            let _ = this.update(cx, |this, cx| {
                this.told = Some(match made {
                    Ok(()) => (
                        say("file_view.saved", &[("name", name.as_str().into())]),
                        Some(path),
                    ),
                    Err(why) => (
                        say(
                            "browser.couldnt_save_pdf",
                            &[("name", name.as_str().into()), ("why", why.as_str().into())],
                        ),
                        None,
                    ),
                });
                cx.notify();
            });
        })
        .detach();
    }
}

/// A bar narrower than this has Exit Node's icon alone, and one narrower than NARROWER the profile's too.
const NARROW: f32 = 680.;
const NARROWER: f32 = 560.;

impl Render for EmissionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        // (a download's word, from its handler: said in the banner)
        if let Some((text, path)) = self.model.said.borrow_mut().take() {
            self.told = Some((text, path));
            // (said again, the same words or not: its own 8 s from now)
            self.told_seen = None;
        }
        self.banner_timer(cx);
        let theme = cx.theme().clone();
        let ink = theme.foreground;
        let gap = gpui_theme::px("gap.inside");
        let viewport = window.viewport_size();
        if let Some(b) = self.backdrop.as_mut() {
            b.show(crate::scene::View {
                still: cx.reduce_motion(),
                size: (
                    f32::from(viewport.width).max(1.) as u32,
                    f32::from(viewport.height).max(1.) as u32,
                ),
                shot: baude_scene::Shot::Chat,
                stage: None,
                frost: Vec::new(),
                items: Vec::new(),
            });
        }
        let current = self.model.current();
        let st = current
            .as_ref()
            .map(|t| t.last.borrow().clone())
            .unwrap_or_default();
        if !self.typing {
            let shown = self.address.read(cx).value().to_string();
            if shown != st.url {
                let url = st.url.clone();
                self.address
                    .update(cx, |a, cx| a.set_value(url, window, cx));
            }
        }
        let title = if st.title.is_empty() {
            "Emission".to_string()
        } else {
            st.title.clone()
        };
        if !self.model.hosted {
            window.set_window_title(&format!("{title} — {}", self.model.profile.borrow()));
        }
        let m = Rc::clone(&self.model);
        let back = crate::ui::browser_button("back", "adwaita/go-previous-symbolic.svg")
            .tooltip(say("browser.back", &[]))
            .disabled(!st.can_back)
            .on_click(move |_, _, _| {
                if let Some(t) = m.current() {
                    t.web.back();
                }
            });
        let m = Rc::clone(&self.model);
        let fwd = crate::ui::browser_button("forward", "adwaita/go-next-symbolic.svg")
            .tooltip(say("browser.forward", &[]))
            .disabled(!st.can_forward)
            .on_click(move |_, _, _| {
                if let Some(t) = m.current() {
                    t.web.forward();
                }
            });
        let m = Rc::clone(&self.model);
        let loading = st.loading;
        let reload = crate::ui::browser_button("reload", if loading {
            "adwaita/process-stop-symbolic.svg"
        } else {
            "adwaita/view-refresh-symbolic.svg"
        })
            .tooltip(if loading { say("common.stop", &[]) } else { say("browser.reload", &[]) })
            .on_click(move |_, _, _| {
                if let Some(t) = m.current() {
                    if loading {
                        t.web.stop()
                    } else {
                        t.web.reload()
                    }
                }
            });
        let m = Rc::clone(&self.model);
        let new_tab = crate::ui::browser_button("new-tab", "adwaita/tab-new-symbolic.svg")
            .tooltip(say("browser.new_tab_shortcut", &[]))
            .on_click(move |_, _, _| {
                m.asked_open.lock().unwrap().push(HOME_PAGE.to_string());
            });
        let profile = self.model.profile.borrow().clone();
        // Profile selector, matching the other toolbar labels.
        let owner = Rc::downgrade(&self.model);
        let pick = cx.entity().downgrade();
        let standalone = !self.model.hosted && !self.model.agent;
        let route = self.model.routing.borrow().title(&say("emission.exit_node", &[]));
        // (not drawn yet: as if there's room)
        let bar_width = match self.bar_width.get() {
            0. => f32::INFINITY,
            width => width,
        };
        let exit = crate::host_list::picker(
            "exit-picker",
            // (a narrow bar: its icon alone, its words the tooltip's, the address given their room)
            Button::new("exit-button").ghost()
                .when(bar_width >= NARROW, |b| b.child(div().max_w(px(120.)).truncate().child(route.clone())))
                .tooltip(route).icon(gpui_kit::Icon::empty().path("adwaita/network-server-symbolic.svg")),
            &self.exit_search,
            move || {
                let selected = owner.upgrade().map(|m| m.routing.borrow().label().to_string()).unwrap_or_default();
                let items = route::nodes().into_iter().map(|(key,name)| crate::host_list::Item { faint: None,
                    icon: Some(if key==route::LOCAL { "adwaita/computer-symbolic.svg" } else { "adwaita/network-server-symbolic.svg" }.into()),
                    key,name,
                }).collect();
                (items,selected)
            },
            move |key,_,cx| if let Some(me)=pick.upgrade(){me.update(cx,|this,cx|this.change_route(key,cx))},
            cx,
        );
        let me_who = cx.entity().downgrade();
        let who = Button::new("who")
            .ghost()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1()
                    .map(|el| {
                        if bar_width >= NARROWER {
                            el.child(div().max_w(px(if bar_width >= NARROW { 120. } else { 80. })).truncate().child(profile.clone()))
                        } else {
                            el.child(gpui_kit::Icon::empty().path("adwaita/system-users-symbolic.svg").size(px(16.)))
                        }
                    })
                    .child(
                        gpui_kit::Icon::empty()
                            .path("adwaita/pan-down-symbolic.svg")
                            .size(px(14.)),
                    ),
            )
            .tooltip(profile.clone())
            .dropdown_menu(move |menu, _, cx| profile_menu::profile_menu(menu, me_who.clone(), standalone, cx));
        let me = cx.entity().downgrade();
        let menu = crate::ui::browser_button("menu", "adwaita/open-menu-symbolic.svg")
            .tooltip(say("chat_header.menu", &[]))
            .dropdown_menu(move |menu, _, _| {
                let import=me.clone();
                let fill=me.clone();
                let csv=me.clone();
                let clear=me.clone();
                let pdf=me.clone();
                menu.item(PopupMenuItem::new(say("emission.import_title", &[])).on_click(move |_,window,cx| {
                    if let Some(me)=import.upgrade(){let model=me.read(cx).model.clone();credentials::open(model,window,cx);}
                }))
                .item(PopupMenuItem::new(say("emission.fill_menu", &[])).on_click(move |_,window,cx|{if let Some(me)=fill.upgrade(){me.update(cx,|this,cx|this.fill_password(window,cx));}}))
                .item(PopupMenuItem::new(say("emission.import_csv", &[])).on_click(move |_,_,cx|{if let Some(me)=csv.upgrade(){me.update(cx,|this,cx|this.import_passwords(cx));}}))
                .separator()
                .item(PopupMenuItem::new(say("emission.clear_history_menu", &[])).on_click(move |_,window,cx|{if let Some(me)=clear.upgrade(){me.update(cx,|this,cx|this.clear_history(window,cx));}}))
                .item(PopupMenuItem::new(say("browser.save_pdf", &[])).on_click(move |_,window,cx|{if let Some(me)=pdf.upgrade(){me.update(cx,|this,cx|this.ask_pdf(window,cx));}}))
            });
        let bar = crate::header::Header::new()
            .width_to(self.bar_width.clone())
            .start(back)
            .start(fwd)
            .start(reload)
            // (as libadwaita centres its title widget: the bar's width less the wider end's on both sides, the ends
            // measured: Header::fill_title)
            .fill_title(
                // (↑ ↓ through the suggestions, Esc away with them, as the gtk-rs address's popover)
                div()
                    .w_full()
                    .capture_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, _, cx| {
                        if this.offers.is_empty() || ev.keystroke.modifiers != gpui::Modifiers::default() {
                            return;
                        }
                        let n = this.offers.len();
                        match ev.keystroke.key.as_str() {
                            "down" => this.offer_pick = Some(this.offer_pick.map_or(0, |i| (i + 1).min(n - 1))),
                            "up" => this.offer_pick = this.offer_pick.and_then(|i| i.checked_sub(1)),
                            "escape" => {
                                this.offers.clear();
                                this.offer_pick = None;
                            }
                            _ => return,
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }))
                    .child(crate::fields::address_field(Input::new(&self.address), self.dress.address.as_ref(), cx)),
            )
            .end(new_tab)
            .end(who)
            .end(exit)
            .end(menu);
        let tabs = self.model.tabs.borrow().clone();
        let selected = self.model.selected.borrow().clone();
        // (the tab a Bot's tools last acted in: glowing in the accent)
        let acted = self.control.acted();
        let accent = cx.theme().primary;
        let strip = (tabs.len() > 1).then(|| {
            let mut strip = div()
                .flex()
                .flex_row()
                .w_full()
                .h(px(34.)).flex_shrink_0()
                .gap(px(2.))
                .p(px(3.));
            for (i, t) in tabs.iter().enumerate() {
                let last = t.last.borrow();
                let label = [&last.title, &last.url]
                    .into_iter()
                    .find(|s| !s.is_empty())
                    .cloned()
                    .unwrap_or_else(|| say("browser.untitled_tab", &[]));
                let picked = selected.as_deref() == Some(t.id.as_str());
                let glowing = acted.as_deref() == Some(t.id.as_str());
                let tip = [last.title.clone(), last.url.clone()].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join("\n");
                let (m1, m2, id1, id2) = (
                    Rc::clone(&self.model),
                    Rc::clone(&self.model),
                    t.id.clone(),
                    t.id.clone(),
                );
                let (m3, id3, m4) = (Rc::clone(&self.model), t.id.clone(), Rc::clone(&self.model));
                let drag = DragTab { id: t.id.clone(), label: label.clone() };
                strip = strip.child(
                    div()
                        .id(("tab", i))
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .relative()
                        .px(px(28.))
                        .text_size(cx.theme().font_size)
                        .map(|el| crate::art::tab(el, self.dress.tabs.as_ref(), picked, ink))
                        .when(glowing, |el| {
                            el.shadow(vec![
                                gpui::BoxShadow {
                                    color: accent.opacity(0.55),
                                    offset: gpui::point(px(0.), px(0.)),
                                    blur_radius: px(6.),
                                    spread_radius: px(1.),
                                    inset: true,
                                },
                                gpui::BoxShadow {
                                    color: accent.opacity(0.35),
                                    offset: gpui::point(px(0.), px(0.)),
                                    blur_radius: px(0.),
                                    spread_radius: px(1.),
                                    inset: true,
                                },
                            ])
                        })
                        .when(!tip.is_empty(), |el| {
                            el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        })
                        // (the middle button closes it; dragged, it moves to where it's dropped: libadwaita's tab bar's)
                        .on_mouse_down(gpui::MouseButton::Middle, move |_, _, cx| {
                            cx.stop_propagation();
                            m3.close_tab(&id3);
                        })
                        .on_drag(drag, |d: &DragTab, _, _, cx| cx.new(|_| d.clone()))
                        .drag_over::<DragTab>(move |el, _, _, _| el.bg(accent.opacity(0.15)))
                        .on_drop(move |d: &DragTab, _, _| m4.move_tab(&d.id, i))
                        // (loading: a spinner before its title, as libadwaita's tab's)
                        .when(last.loading, |el| el.child(div().flex_shrink_0().mr(px(6.)).child(gpui_kit::Sizable::small(gpui_kit::spinner::Spinner::new()))))
                        .child(div().truncate().child(SharedString::from(label)))
                        // (× on the tab in front only, as libadwaita's tab bar)
                        .when(picked, |el| {
                            el.child(crate::tab_strip::close_button(("close", i), crate::art::tab_ink(self.dress.tabs.as_ref(), true, ink), move |_| m2.close_tab(&id2)))
                        })
                        .on_click(move |_, _, _| m1.select(&id1)),
                );
            }
            strip
        });
        if self.model.hosted {
            let bar = match strip {
                Some(tabs) => bar.fill_title(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.))
                        .child(div().flex_1().min_w_0().child(crate::fields::address_field(Input::new(&self.address), self.dress.address.as_ref(), cx)))
                        .child(div().flex_1().min_w_0().child(tabs)),
                ),
                None => bar,
            };
            return div().child(bar).children(Root::render_dialog_layer(window, cx)).into_any_element();
        }
        let page = self.page(window_overlay(window, cx));
        let offers = (!self.offers.is_empty()).then(|| {
            let mut list = div()
                .absolute()
                .top(px(40.))
                .left(px(120.))
                .w(px(480.))
                .bg(theme.popover)
                .border_1()
                .border_color(theme.border)
                .rounded(px(8.))
                .p(px(4.))
                .flex()
                .flex_col()
                .occlude();
            for (i, o) in self.offers.iter().enumerate() {
                let (url, m) = (o.url.clone(), Rc::clone(&self.model));
                let me = cx.entity().downgrade();
                list = list.child(
                    div()
                        .id(("offer", i))
                        .px(px(8.))
                        .py(px(4.))
                        .rounded(px(6.))
                        .hover(|el| el.bg(ink.opacity(0.07)))
                        .when(self.offer_pick == Some(i), |el| el.bg(ink.opacity(0.12)))
                        .child(div().font_weight(gpui::FontWeight::BOLD).truncate().child(
                            SharedString::from(if o.title.is_empty() {
                                o.url.clone()
                            } else {
                                o.title.clone()
                            }),
                        ))
                        .when(!o.title.is_empty(), |el| {
                            el.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(theme.muted_foreground)
                                    .child(SharedString::from(
                                        client_core::emission::address::domain(&o.url),
                                    )),
                            )
                        })
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            if let Some(t) = m.current() {
                                t.web.load(&url);
                            }
                            if let Some(me) = me.upgrade() {
                                me.update(cx, |this, cx| {
                                    this.offers.clear();
                                    cx.notify();
                                });
                            }
                        }),
                );
            }
            gpui_kit::above::above(list)
        });
        let told = self.told.clone().map(|(title, path)| {
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(12.))
                .py(px(6.))
                .bg(theme.accent)
                .text_color(theme.accent_foreground)
                .child(div().flex_1().min_w_0().truncate().child(SharedString::from(title)))
                // (its Show: the file shown in its folder, as the banner's button did)
                .children(path.map(|path| {
                    gpui_kit::Sizable::small(Button::new("told-show")).label(say("common.show", &[])).on_click(move |_, _, cx| cx.reveal_path(&path))
                }))
        });
        let address = self.address.clone();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            // (Ctrl+L, ⌘L on a Mac: the address focused, all of it picked, as every Emission bar has it)
            // (the tabs' keys, as GTK's (its actions and libadwaita's tab view): ⌘/Ctrl+T a new one, W the one in front
            // closed, R or F5 it loaded again; Ctrl+Tab and Ctrl+Page Up/Down to the next or the one before; Alt+1…9
            // the nth)
            .capture_key_down({
                let m = Rc::clone(&self.model);
                move |ev: &gpui::KeyDownEvent, window, cx| {
                    // (hosted in another app's window: no keys of its own, its host's are (as GTK's))
                    if m.hosted {
                        return;
                    }
                    let k = &ev.keystroke;
                    let md = k.modifiers;
                    let mine = if cfg!(target_os = "macos") { md.platform && !md.control } else { md.control && !md.platform };
                    let ids: Vec<String> = m.tabs.borrow().iter().map(|t| t.id.clone()).collect();
                    let at = m.selected.borrow().as_ref().and_then(|s| ids.iter().position(|i| i == s));
                    let step = |by: isize| at.map(|a| ids[(a as isize + by).rem_euclid(ids.len() as isize) as usize].clone());
                    let took = match k.key.as_str() {
                        "t" if mine && !md.shift && !md.alt => {
                            m.asked_open.lock().unwrap().push(HOME_PAGE.to_string());
                            true
                        }
                        "w" if mine && !md.shift && !md.alt => {
                            // (taken out first: closing it picks another)
                            let front = m.selected.borrow().clone();
                            if let Some(id) = front {
                                m.close_tab(&id);
                            }
                            true
                        }
                        "r" if mine && !md.shift && !md.alt => {
                            if let Some(t) = m.current() { t.web.reload(); }
                            true
                        }
                        "f5" if !md.control && !md.platform && !md.alt => {
                            if let Some(t) = m.current() { t.web.reload(); }
                            true
                        }
                        "tab" if md.control && !md.alt && ids.len() > 1 => {
                            if let Some(id) = step(if md.shift { -1 } else { 1 }) { m.select(&id); }
                            true
                        }
                        "pageup" | "pagedown" if md.control && !md.alt && !md.shift && ids.len() > 1 => {
                            if let Some(id) = step(if k.key == "pageup" { -1 } else { 1 }) { m.select(&id); }
                            true
                        }
                        // (the nth: ⌘1…9 on a Mac, as Safari's (Option's digits are characters typed there), Alt+1…9
                        // elsewhere, as libadwaita's)
                        d if (if cfg!(target_os = "macos") { md.platform && !md.alt } else { md.alt && !md.platform })
                            && !md.control
                            && !md.shift
                            && d.len() == 1
                            && ('1'..='9').contains(&d.chars().next().unwrap_or('0')) => {
                            let n = d.parse::<usize>().unwrap_or(1);
                            // (9: the last, as libadwaita's)
                            let id = if n == 9 { ids.last().cloned() } else { ids.get(n - 1).cloned() };
                            let found = id.is_some();
                            if let Some(id) = id { m.select(&id); }
                            found
                        }
                        _ => false,
                    };
                    if took {
                        cx.stop_propagation();
                        // (inside a key's handling the model can't reach the window itself (with_window): the last tab
                        // closed quits here, and the strip's drawn again here)
                        if m.tabs.borrow().is_empty() {
                            cx.quit();
                        }
                        window.refresh();
                    }
                }
            })
            .capture_key_down(move |ev: &gpui::KeyDownEvent, window, cx| {
                let m = ev.keystroke.modifiers;
                let mine = if cfg!(target_os = "macos") {
                    m.platform && !m.control
                } else {
                    m.control && !m.platform
                };
                if mine && !m.alt && !m.shift && ev.keystroke.key == "l" {
                    address.update(cx, |a, cx| a.focus(window, cx));
                    window.dispatch_action(Box::new(gpui_kit::input::SelectAll), cx);
                    cx.stop_propagation();
                }
            })
            .when(self.frame.is_none(), |el| el.bg(theme.background))
            .text_color(ink)
            .children(self.frame.clone().map(crate::scene::behind))
            .child(bar)
            // (the page in front loading: how far, a thin bar under the bar, as GTK's ProgressBar)
            .children(self.model.current().filter(|t| t.last.borrow().loading).map(|t| {
                let done = t.web.progress().clamp(0.05, 1.0) as f32;
                div().h(px(2.)).w_full().child(div().h_full().w(gpui::relative(done)).bg(cx.theme().primary))
            }))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .when(!self.model.agent, |el| {
                        el.m(px(gap))
                            .border_1()
                            .border_color(theme.border)
                    })
                    .bg(theme.list)
                    .overflow_hidden()
                    .children(strip)
                    .children(told)
                    .children(page),
            )
            .children(offers)
            .children(Root::render_dialog_layer(window, cx))
            // (a click on the bar, a dialog: the keys back from the page that had them)
            .capture_any_mouse_down(|_, window, _| crate::keys_to_gpui(window))
            .into_any_element()
    }
}


/// GTK's events, the pages', run beside gpui's from here on (once an app: its windows' pages are all on this thread).
#[cfg(target_os = "linux")]
fn gtk_beside(cx: &App) {
    thread_local! {
        static RUNS: Cell<bool> = const { Cell::new(false) };
    }
    if RUNS.replace(true) {
        return;
    }
    cx.spawn(async move |cx| {
        loop {
            while gtk3::events_pending() {
                gtk3::main_iteration_do(false);
            }
            cx.background_executor().timer(Duration::from_millis(8)).await;
        }
    })
    .detach();
}

/// place, where the page v is drawn, giving it the window's keys while it has the focus.
#[cfg(target_os = "linux")]
fn typed(place: gpui::Div, model: &Rc<Model>, v: &Rc<wry::WebView>) -> gpui::Div {
    let (down, up, held) = (Rc::clone(v), Rc::clone(v), Rc::clone(v));
    let (pressed, let_go, model) = (Rc::clone(model), Rc::clone(model), Rc::clone(model));
    place
        .key_context(typing::CONTEXT)
        .on_key_down(move |ev, window, cx| {
            // (out of sight it takes no keys: a toast over it doesn't keep it from being typed in)
            if pressed.covered.get() {
                pressed.typed_under.set(true);
                pressed.set_covered(false);
                typing::focus(&down, true);
                window.refresh();
            }
            typing::key(&down, &ev.keystroke, pressed.held.get(), true);
            cx.stop_propagation();
        })
        .on_key_up(move |ev, _, _| typing::key(&up, &ev.keystroke, let_go.held.get(), false))
        .on_modifiers_changed(move |ev, _, _| typing::modifiers(&held, model.held.replace(ev.modifiers), ev.modifiers))
}

/// Whether a dialog, a sheet or a question is over the window.
pub fn window_overlay(window: &mut Window, cx: &mut App) -> bool {
    use gpui_kit::WindowExt;
    // (a question or a message gpui draws itself, where the system has none of its own: Linux)
    window.has_active_dialog(cx) || window.has_active_sheet(cx) || window.has_active_prompt()
}

pub struct Selected;
impl gpui::EventEmitter<Selected> for EmissionView {}
impl EmissionView {
    /// The banner taken away 8 s after it's told something new.
    fn banner_timer(&mut self, cx: &mut Context<Self>) {
        let now = self.told.as_ref().map(|(t, p)| format!("{t}\u{0}{}", p.as_ref().map(|p| p.display().to_string()).unwrap_or_default()));
        if now == self.told_seen {
            return;
        }
        self.told_seen = now.clone();
        self.told_at += 1;
        if now.is_none() {
            return;
        }
        let at = self.told_at;
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(8)).await;
            let _ = this.update(cx, |this, cx| {
                if this.told_at == at {
                    this.told = None;
                    cx.notify();
                }
            });
        })
        .detach();
    }

    /// Its page where a pane of a window draws it: out of sight while something's over it (page).
    pub fn frame_page(view: &Entity<Self>, window: &mut Window, cx: &mut App) -> Option<impl IntoElement + use<>> {
        let over = window_overlay(window, cx);
        view.read(cx).page(over)
    }

    /// The page, laid over its place in the window. A native view: it's drawn over all the window draws, so
    /// a picture of it is there instead while over (a dialog, a sheet), or while anything that floats (a menu, a list,
    /// a tooltip, a view over the window: gpui_kit::above) reaches over its place. The one place it's decided.
    fn page(&self, over: bool) -> Option<impl IntoElement + use<>> {
        let (drawn, painted) = (Rc::clone(&self.model), Rc::clone(&self.model));
        let frozen = asks::frozen(&self.model);
        self.model.current().and_then(|t| t.web.view()).map(|v| {
            let place = div().track_focus(&self.model.focus);
            #[cfg(target_os = "linux")]
            let place = typed(place, &self.model, &v);
            place.flex_1().min_h_0().relative().children(frozen).child(
                gpui::canvas(
                    move |bounds, _, _| {
                        // (drawn: shown, if it was out of sight only for not being drawn (host.rs puts a Bot's
                        // so each frame till it's drawn), not hidden (a dialog over it))
                        if drawn.unseen.replace(false) && drawn.shows() {
                            let _ = v.set_visible(true);
                        }
                        let _ = v.set_bounds(wry::Rect {
                            position: wry::dpi::Position::Logical(wry::dpi::LogicalPosition::new(
                                f64::from(f32::from(bounds.origin.x)),
                                f64::from(f32::from(bounds.origin.y)),
                            )),
                            size: wry::dpi::Size::Logical(wry::dpi::LogicalSize::new(
                                f64::from(f32::from(bounds.size.width)),
                                f64::from(f32::from(bounds.size.height)),
                            )),
                        });
                    },
                    // (as it's painted: what floats is laid out after it)
                    move |bounds, _, window, cx| {
                        if painted.set_covered(over || painted.under(bounds, window, cx)) {
                            // (drawn before it was known: its picture there or gone in the next)
                            window.defer(cx, |window, _| window.refresh());
                        }
                        #[cfg(target_os = "linux")]
                        painted.give_keys(bounds, window, cx);
                        #[cfg(target_os = "macos")]
                        painted.give_keys(window, cx);
                    },
                )
                .size_full(),
            )
        })
    }
    /// The open page's title, if it has one yet.
    pub fn page_title(&self) -> Option<String> {
        self.model.current().map(|t| t.last.borrow().title.clone()).filter(|t| !t.is_empty())
    }
    /// Out of sight till it's drawn again (page()): its place isn't drawn this frame (host.rs's).
    pub fn out_of_sight(&self) {
        if !self.model.unseen.replace(true)
            && let Some(v) = self.model.current().and_then(|t| t.web.view())
        {
            let _ = v.set_visible(false);
        }
    }

    pub fn visible(&self, visible: bool) {
        if self.model.hidden.replace(!visible) == visible {
            if let Some(v) = self.model.current().and_then(|t| t.web.view()) {
                let _ = v.set_visible(self.model.shows());
            }
        }
    }
    pub fn preview_activity(&self) {
        if let Some(tab) = self.model.current() {
            tab.web.show_activity();
        }
    }
    pub fn hosted(
        profile: String,
        url: Option<String>,
        window: &mut Window,
        cx: &mut App,
    ) -> Result<Entity<Self>, String> {
        let pid = profile_id(&profile).unwrap_or_else(|| add_profile(&profile));
        if !lock_profile(&pid) {
            return Err(say("emission.profile_in_use", &[]));
        }
        Self::host_locked(profile, pid, url, window, cx)
    }

    /// A browser pane of a Baude window, on a profile of the panes' own (pane_profile).
    pub fn pane(window: &mut Window, cx: &mut App) -> Result<Entity<Self>, String> {
        let (profile, pid) = profiles::pane_profile().ok_or_else(|| say("emission.profile_in_use", &[]))?;
        Self::host_locked(profile, pid, None, window, cx)
    }

    fn host_locked(profile: String, pid: String, url: Option<String>, window: &mut Window, cx: &mut App) -> Result<Entity<Self>, String> {
        #[cfg(target_os = "linux")]
        {
            if let Err(e) = gtk3::init() {
                profiles::unlock_profile(&pid);
                return Err(e.to_string());
            }
            gtk_beside(cx);
        }
        Ok(Self::host_in(profile, pid, false, url, window, cx))
    }

    /// A Bot's browser hosted in Baude (host.rs), its profile locked already: its pages shown in window by whatever
    /// draws page(); release is what's done as it's let go of.
    pub fn bot(profile: String, pid: String, release: impl Fn() + 'static, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let view = Self::host_in(profile, pid, true, None, window, cx);
        *view.read(cx).model.released.borrow_mut() = Some(Box::new(release));
        view
    }

    /// How long since the Bot's tools last used it.
    pub fn idle_for(&self) -> Duration {
        self.model.used.get().elapsed()
    }

    /// Whether its page is in sight: drawn in the window's last frame (host.rs hides it each frame till it's drawn,
    /// and a frame stays on screen however long till the next).
    pub fn in_sight(&self) -> bool {
        !self.model.hidden.get() && !self.model.unseen.get()
    }

    /// Whether something's over it (Model::set_covered): told so where it's not drawn any more.
    pub fn covered(&self, on: bool) {
        self.model.set_covered(on);
    }

    /// Keep a window closing distinct from an idle timeout in the Bot's next reply.
    pub(super) fn let_go(&self, window_closed: bool) {
        let reason = if window_closed { "window_closed" } else { "idle" };
        *self.model.leaving.borrow_mut() = Some(reason.into());
        self.model.let_go();
    }

    fn host_in(profile: String, pid: String, agent: bool, url: Option<String>, window: &mut Window, cx: &mut App) -> Entity<Self> {
        let model = Model::new(profile, pid.clone(), agent, true, cx);
        *model.handle.borrow_mut() = window.window_handle().downcast::<Root>();
        let control = Control::new(model.clone());
        listen(&model, &control, &pid, cx);
        let view = cx.new(|cx| Self::new(model.clone(), control, Default::default(), window, cx));
        let weak = view.downgrade();
        cx.spawn(async move |cx| {
            if model.done.get() {
                return;
            }
            let (urls, index, why) = open_pages(&pid);
            model.told_reopened(&pid, &urls, why.as_deref());
            for u in &urls {
                model.open_tab(Some(u));
            }
            if let Some(url) = url.filter(|u| urls.get(index) != Some(u)) {
                model.open_tab(Some(&url));
            } else if urls.is_empty() {
                model.open_tab(Some(if agent { "about:blank" } else { HOME_PAGE }));
            } else {
                let restored = model.tabs.borrow().get(index).map(|t| t.id.clone());
                if let Some(id) = restored {
                    model.select(&id);
                }
            }
            model.kept.set(true);
            while !model.done.get() {
                if model.clicked.replace(false) {
                    let _ = weak.update(cx, |_, cx| cx.emit(Selected));
                }
                if !model.tick(cx) {
                    break;
                }
                cx.background_executor()
                    .timer(Duration::from_millis(POLL_MS))
                    .await;
            }
        })
        .detach();
        view
    }
}
impl Drop for EmissionView {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if self.model.routing.borrow().active.is_some() {
            let _ = route::set_proxy(&self.model.profile_id.borrow(), None);
        }
        self.model.routing.take();
        // A hosted browser may have saved and released its pages already.
        if self.model.hosted && !self.model.done.replace(true) {
            self.model.keep(true);
        }
        // Break the listener's reference to the model for standalone windows too.
        self.model.release_pages();
        if self.model.hosted {
            // (a Bot's hosted in Baude: let go of its own way, its lock a moment on (host.rs))
            if self.model.released.borrow().is_none() {
                profiles::unlock_profile(&self.model.profile_id.borrow());
            }
        }
    }
}
