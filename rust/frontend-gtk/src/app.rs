//! The window: its bar, the sessions sidebar, the chat and the side panel, laid out as baudewindow.py lays them out,
//! on client-core's Network (every host, kept connected) and view state.

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashSet},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    process::ExitCode,
    rc::Rc,
    time::Duration,
};

use client_core::{
    chat::{ChatAsked, ChatOptions, ChatSetting},
    connection::Error,
    copy::say,
    desktop,
    network::{Network, NetworkOptions},
    state::{HostItem, LinkState, SettingsFile, ViewState},
    transcript::{self as model, History, Link, Picture, act},
    wire::types::Session,
};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Value, json};

use crate::{
    sidebar::Sidebar,
    style::Style,
    transcript::{self, Actions, Ctx, TranscriptView},
    widgets::*,
};

/// The box's text margin, and its right one's beyond the buttons (composerview.Composer.PAD).

#[derive(Default)]
struct Launch {
    cwd: Option<PathBuf>,
    theme: Option<PathBuf>,
    session: Option<String>,
    snapshot: Option<PathBuf>,
    size: Option<(i32, i32)>,
    panel: bool,
    dark: bool,
    scroll: Option<f64>,
    /// Every toggle, group and summary in the transcript drawn open (a scene's).
    expand: bool,
    /// Built, connected and listed, never shown: what it found said on stdout, then it quits.
    check: bool,
    /// A file opened as code once it's settled (a scene's: PATH or PATH:LINE).
    code: Option<(String, Option<u32>)>,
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
                Some("--scroll") => {
                    launch.scroll = value()?.to_str().and_then(|v| v.parse().ok());
                }
                Some("--panel") => launch.panel = true,
                Some("--expand") => launch.expand = true,
                Some("--dark") => launch.dark = true,
                Some("--check") => launch.check = true,
                Some("--code") => {
                    let at = value()?.to_string_lossy().into_owned();
                    launch.code = Some(match at.rsplit_once(':') {
                        Some((path, line)) if line.parse::<u32>().is_ok() => (path.to_owned(), line.parse().ok()),
                        _ => (at, None),
                    });
                }
                Some("--open") => launch.open = Some(value()?.to_string_lossy().into_owned()),
                _ => return Err(format!("Unknown option {}", arg.to_string_lossy())),
            }
        }
        Ok(launch)
    }
}

pub fn run() -> ExitCode {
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
    app.connect_activate({
        let result = Rc::clone(&result);
        move |app| match Shell::new(app, &launch) {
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
                    shell.capture(app, path, launch.scroll, launch.code.clone(), Rc::clone(&result));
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

/// The chat's widgets: its conversation, its box and its status line (chatview.ChatView.build).
pub struct ChatPane {
    pub root: gtk::Box,
    pub transcript: gtk::Box,
    pub scroller: gtk::ScrolledWindow,
    /// The box (composer.rs), and its text view and send button as the rest of the window reaches them.
    pub composer: Rc<crate::composer::Composer>,
    pub input: gtk::TextView,
    pub send: gtk::Button,
    /// The status bar under it, and its working dots.
    pub bar: Rc<crate::composer::StatusBar>,
    pub dots: gtk::Label,
    pub clamp: adw::Clamp,
    /// Kept at the end as what's drawn grows (opened at its end, or followed there), till it's scrolled up.
    pub stick: Rc<Cell<bool>>,
}

/// The side panel: its page switcher and pages (sidepanel.SidePanel). Processes is the page that works.
pub struct SidePanel {
    pub root: gtk::Box,
    pub stack: adw::ViewStack,
    pub processes: gtk::ListBox,
}

pub struct Shell {
    pub window: adw::ApplicationWindow,
    pub network: Network,
    pub view: RefCell<ViewState>,
    pub style: Style,
    pub cwd: RefCell<PathBuf>,
    options: RefCell<ChatOptions>,
    /// settings.json, watched: what another app (or this) changes in it is taken as it's written.
    pub settings: SettingsFile,
    /// What each chat's agent was asked as it was opened (its models, effort, context), by chat.
    asked: RefCell<std::collections::HashMap<HostItem, ChatAsked>>,
    /// The mode last picked, till its agent answers (mode_answered).
    mode_ask: RefCell<Option<client_core::model_menus::ModeAsk>>,
    initial_session: RefCell<Option<String>>,
    pending: Cell<bool>,
    was_busy: Cell<bool>,
    /// Each chat's draft kept while another's open, and over a restart (windowdrafts.DRAFTS; "": the new chat's).
    pub drafts: RefCell<client_core::composer::Drafts>,
    /// The open chat's transcript as it's been taken in (History::update), and the chat it's of.
    history: RefCell<(Option<HostItem>, History)>,
    /// The chat this window last took up again for its host (session_missing: once).
    retaken: RefCell<Option<String>>,
    /// The transcript drawn, and what's been opened in it (a card's toggles, a group), kept as it's drawn again.
    transcript_view: Rc<TranscriptView>,
    opened: Rc<RefCell<HashSet<String>>>,
    /// Everything in the transcript drawn open (--expand).
    open_all: bool,
    /// What each part of the window was last drawn from, so a change elsewhere doesn't redraw it.
    drawn: RefCell<BTreeMap<&'static str, u64>>,
    note: RefCell<String>,
    /// A model of another program picked mid-turn, taken once the turn's over (move_after_turn).
    pending_model: RefCell<Option<String>>,
    /// When the agent was last heard (its transcript grew), and whether the dots' second's tick is set.
    heard: Cell<Option<std::time::Instant>>,
    dots_timer: Cell<bool>,
    /// What each model's sessions last said its window was, for the next one's before it says.
    windows: RefCell<std::collections::HashMap<String, u64>>,
    /// Side questions asked with /btw, for the side panel's Side questions page to take.
    pub side_questions: RefCell<Vec<String>>,
    /// This machine's Claude Code chats on disk (disk::list), read again every few seconds (B-4).
    pub disk: RefCell<Vec<Session>>,
    /// Unsent child draft under a Bot or chat (P578, P582, P766, P775).
    pub agent_draft: RefCell<Option<client_core::chat::AgentDraft>>,
    /// Fetched Bot pictures (host, session id) -> Some(bytes) or None when fetched & absent (P841).
    pub bot_pictures: RefCell<std::collections::HashMap<(String, String), Option<Vec<u8>>>>,
    /// Chat currently highlighted in the @ list, lit in the sidebar (P841).
    pub mention_lit: RefCell<Option<HostItem>>,

    title: gtk::Label,
    health: gtk::MenuButton,
    health_detail: gtk::Label,
    controls: Rc<crate::composer::Menus>,
    pub sidebar: Sidebar,
    pub main_stack: gtk::Stack,
    pub chat: ChatPane,
    pub panel: SidePanel,
    pub panel_btn: gtk::ToggleButton,
    pub chrome: crate::chat_chrome::Chrome,
}

impl Shell {
    fn new(
        app: &adw::Application,
        launch: &Launch,
    ) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        ensure_icons();
        let style = Style::new(launch.theme.as_deref(), launch.dark)?;
        let network = Network::start(NetworkOptions::default())?;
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
        header.pack_end(&menu_btn);
        header.pack_end(&panel_btn);
        header.pack_end(&signal_btn);
        let controls = crate::composer::Menus::new();
        header.pack_end(&controls.root);

        // the chat and the main area
        let chat = chat_pane();
        let main_stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        main_stack.add_named(&inside(&chat.root, true), Some("chat"));
        let inbox = column(8);
        margins(&inbox, 16, 12);
        main_stack.add_named(&inside(&scrolled(&inbox), true), Some("inbox"));
        for (name, title, icon) in [
            (
                "meta",
                say("meta_settings.title", &[]),
                "baude-meta-symbolic",
            ),
            (
                "shared",
                say("shared_docs.title", &[]),
                "text-x-generic-symbolic",
            ),
        ] {
            let page = adw::StatusPage::builder()
                .title(title)
                .icon_name(icon)
                .build();
            main_stack.add_named(&inside(&page, true), Some(name));
        }
        let main_column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .hexpand(true)
            .vexpand(true)
            .build();
        main_column.append(&main_stack);

        let panel = side_panel();
        panel.root.set_visible(launch.panel);
        panel.root.set_size_request(260, -1);
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .start_child(&main_column)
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
        toolbar.add_top_bar(&header);
        toolbar.set_content(Some(&outer));
        window.set_content(Some(&toolbar));
        // (the panel the width it was dragged to, else about a third of the window: windowdrafts.place_split)
        let place_split = {
            let split = split.clone();
            let panel_width = settings.current();
            move || {
                let width = split.width();
                if width > 0 {
                    let dragged = panel_width.0.get("panel_width").and_then(Value::as_i64);
                    let want = dragged.map_or_else(
                        || ((width as f64 * 0.36) as i32).clamp(320, 460),
                        |w| w as i32,
                    );
                    let chat = split
                        .start_child()
                        .map_or(0, |child| child.measure(gtk::Orientation::Horizontal, -1).0);
                    split.set_position(width - want.min(width - chat).max(320));
                }
            }
        };

        let cwd = launch.cwd.clone().unwrap_or(std::env::current_dir()?);
        let shell = Rc::new(Self {
            window,
            network,
            view: RefCell::new(ViewState {
                side_panel_open: launch.panel,
                ..ViewState::default()
            }),
            style,
            cwd: RefCell::new(cwd),
            options: RefCell::new(ChatOptions::new_chat()),
            settings,
            asked: RefCell::default(),
            mode_ask: RefCell::default(),
            initial_session: RefCell::new(launch.session.clone()),
            pending: Cell::new(false),
            was_busy: Cell::new(false),
            drafts: RefCell::new(client_core::composer::Drafts::load(
                client_core::composer::Drafts::default_path(),
            )),
            history: RefCell::default(),
            retaken: RefCell::default(),
            transcript_view: TranscriptView::new(
                chat.transcript.clone(),
                chat.scroller.clone(),
                Rc::clone(&chat.stick),
            ),
            opened: Rc::default(),
            open_all: launch.expand,
            drawn: RefCell::default(),
            note: RefCell::default(),
            pending_model: RefCell::default(),
            heard: Cell::new(None),
            dots_timer: Cell::new(false),
            windows: RefCell::default(),
            side_questions: RefCell::default(),
            disk: RefCell::new(client_core::disk::list()),
            agent_draft: RefCell::default(),
            bot_pictures: RefCell::default(),
            mention_lit: RefCell::default(),
            title,
            health,
            health_detail,
            controls,
            sidebar,
            main_stack,
            chat,
            panel,
            panel_btn: panel_btn.clone(),
            chrome: crate::chat_chrome::Chrome::new(),
        });
        let owner = RefCell::new(Some(Rc::clone(&shell)));
        shell.window.connect_close_request(move |_| {
            owner.borrow_mut().take();
            glib::Propagation::Proceed
        });
        shell.actions();
        shell.sidebar.connect(&shell);
        sidebar_btn
            .bind_property("active", &shell.sidebar.root, "visible")
            .sync_create()
            .build();
        let weak = Rc::downgrade(&shell);
        panel_btn.connect_toggled(move |button| {
            if let Some(shell) = weak.upgrade() {
                shell.panel.root.set_visible(button.is_active());
                shell.view.borrow_mut().side_panel_open = button.is_active();
            }
        });
        shell.panel.root.connect_map(move |_| {
            let place = place_split.clone();
            glib::idle_add_local_once(place);
        });
        clicked(&shell.chat.bar.tasks, &shell, |shell| {
            shell.panel_btn.set_active(true);
            shell.panel.stack.set_visible_child_name("processes");
        });
        clicked(&shell.chat.send, &shell, |shell| {
            if shell.is_busy() && shell.draft().trim().is_empty() {
                shell.control(ChatSetting::Interrupt);
            } else {
                shell.chat.composer.send_now();
            }
        });
        shell.connect_composer();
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
                gdk::Key::n => shell.new_chat(shell.cwd.borrow().clone()),
                gdk::Key::b if state.contains(gdk::ModifierType::ALT_MASK) => {
                    shell.panel_btn.set_active(!shell.panel_btn.is_active())
                }
                gdk::Key::b => sidebar_btn.set_active(!sidebar_btn.is_active()),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        shell.window.add_controller(keys);
        crate::chat_chrome::install(&shell);
        crate::dialogs::install(&shell);
        shell.refresh();
        Ok(shell)
    }

    fn actions(self: &Rc<Self>) {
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
        // (☰ → Read-only session: the open chat kept read-only by choice, its text box gone: read_only::choose)
        let readonly = gio::SimpleAction::new_stateful("readonly", None, &false.to_variant());
        readonly.set_enabled(false);
        let weak = Rc::downgrade(self);
        readonly.connect_change_state(move |_, value| {
            let (Some(shell), Some(on)) = (weak.upgrade(), value.and_then(|v| v.get::<bool>())) else {
                return;
            };
            shell.set_read_only(on);
        });
        for action in [theme, default_theme, scheme, readonly] {
            self.window.add_action(&action);
        }
    }

    /// Every change to the hosts heard, and the window drawn again where what it shows changed.
    fn watch(self: &Rc<Self>) {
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
            }
        });
        // (on-disk-only Claude Code chats refreshed every few seconds: B-4)
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                glib::timeout_future(Duration::from_secs(3)).await;
                let Some(shell) = weak.upgrade() else { break };
                let found = tokio::task::spawn_blocking(client_core::disk::list)
                    .await
                    .unwrap_or_default();
                let changed = {
                    let cur = shell.disk.borrow();
                    cur.len() != found.len()
                        || cur
                            .iter()
                            .zip(&found)
                            .any(|(a, b)| a.id != b.id || a.updated != b.updated)
                };
                if changed {
                    *shell.disk.borrow_mut() = found;
                    shell.sidebar.fill(&shell);
                }
                // (if the open chat is on disk only, re-read its transcript as it grows: B-4)
                let open = shell.view.borrow().selected_chat.clone();
                if let Some(open) = open
                    && shell.network.read(|app| app.session(&open).is_none())
                {
                    shell.refresh_transcript(false);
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

    pub fn settings(&self) -> &SettingsFile {
        &self.settings
    }

    /// Every part drawn again (the theme's light or dark changed).
    pub fn redraw_all(self: &Rc<Self>) {
        self.drawn.borrow_mut().clear();
        self.refresh();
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
        self.refresh_width();
        self.refresh_health();
        self.refresh_header();
        self.sidebar.refresh(self);
        self.refresh_transcript(false);
        self.refresh_status();
        self.refresh_box();
        self.refresh_processes();
        crate::chat_chrome::refresh(self);
    }

    /// The open chat's draft and queue as its host has them now (draft_changed, queue_changed): another head's
    /// writes taken into the box, its queue drawn again; its host back (or gone), the draft machine told.
    fn refresh_box(self: &Rc<Self>) {
        let Some(item) = self.view.borrow().selected_chat.clone() else {
            return;
        };
        let (alive, d, q) = self.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host);
            (
                remote.is_some_and(|r| r.alive()),
                remote
                    .and_then(|r| r.chat_drafts.get(&item.id).cloned().flatten())
                    .and_then(|d| serde_json::to_value(d).ok()),
                remote
                    .and_then(|r| r.queues.get(&item.id).cloned().flatten())
                    .and_then(|q| serde_json::to_value(q).ok()),
            )
        });
        let composer = Rc::clone(&self.chat.composer);
        if self.changed("box-alive", (&item, alive)) {
            composer.set_client(self.network.client(&item.host));
            let dos = composer.draft.borrow_mut().reattached(
                alive,
                d.as_ref(),
                &mut crate::composer::Boxed(&composer),
            );
            composer.run(dos);
            composer.gate("host", !alive);
        }
        if let Some(d) = &d
            && self.changed("box-draft", (&item, d.to_string()))
        {
            composer.draft_came(d);
        }
        if let Some(q) = &q
            && self.changed("box-queue", (&item, q.to_string()))
            && composer.state.borrow_mut().queue.host_in(q)
        {
            self.draw_queue();
        }
        // (the turn's over and messages are queued here that its host doesn't keep: sent as one, take_due)
        if !self.is_busy() && !self.pending.get() {
            let due = composer.state.borrow_mut().queue.take_due();
            if !due.is_empty() {
                let (text, atts, said) = client_core::composer::queue::joined(&due);
                self.draw_queue();
                self.send_to(&item, text, atts, said);
            }
        }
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
        let full = self.settings.current().full_width();
        if !self.changed("width", full) {
            return;
        }
        let (most, tighten) = if full {
            (100_000, 100_000)
        } else {
            (px("gap.chat-max"), px("gap.chat-tighten"))
        };
        self.chat.clamp.set_maximum_size(most);
        self.chat.clamp.set_tightening_threshold(tighten);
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

    /// New session under a live Bot or chat (P578, P582, P766, P775): blank child draft with parent's host, folder,
    /// model, effort, mode and subscription editable, created on first send under the parent.
    pub fn new_agent_chat(self: &Rc<Self>, parent: &HostItem) {
        let chat = self
            .network
            .read(|app| app.session(parent).cloned())
            .or_else(|| self.disk.borrow().iter().find(|c| c.id == parent.id).cloned());
        let Some(chat) = chat else {
            self.new_chat_on(&parent.host, self.cwd.borrow().clone());
            return;
        };
        let host_id = self.network.read(|app| {
            app.hosts
                .remotes
                .get(&parent.host)
                .and_then(|r| r.info.as_ref())
                .map(|i| i.id.clone())
        });
        let draft = client_core::chat::AgentDraft::from_parent(&chat, &parent.host, host_id.as_deref());
        self.save_draft();
        self.sidebar.pick_new_host(&parent.host);
        self.view.borrow_mut().selected_chat = None;
        let mut opts = ChatOptions::from_session(&chat);
        opts.spawned_by = Some(draft.parent.clone());
        opts.bot_of = draft.bot_of.clone();
        opts.group = draft.group.clone();
        opts.account = draft.account.clone();
        *self.options.borrow_mut() = opts;
        if let Some(cwd) = &draft.cwd {
            *self.cwd.borrow_mut() = PathBuf::from(cwd);
        }
        *self.agent_draft.borrow_mut() = Some(draft);
        self.load_draft(None);
        self.show_main("chat");
        self.refresh_transcript(true);
        crate::chat_chrome::chat_opened(self);
        self.redraw("sidebar");
        self.refresh();
        self.chat.input.grab_focus();
    }

    /// Cached Bot picture texture for (host, session id); kicks off an async fetch if not yet requested (P841).
    pub fn bot_picture_texture(self: &Rc<Self>, host: &str, session: &str) -> Option<gdk::Texture> {
        let key = (host.to_owned(), session.to_owned());
        if let Some(entry) = self.bot_pictures.borrow().get(&key) {
            return entry
                .as_ref()
                .and_then(|bytes| crate::transcript::still_texture(&format!("bot:{host}:{session}"), bytes));
        }
        // Mark as requested so we don't spam fetches while in flight.
        self.bot_pictures.borrow_mut().insert(key.clone(), None);
        let Some(client) = self.network.client(host) else {
            return None;
        };
        let (h, s) = key.clone();
        let req = s.clone();
        let task = tokio::spawn(async move { client.bot_picture(&req).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(Ok(Some(bytes))) = task.await else {
                return;
            };
            let Some(shell) = weak.upgrade() else { return };
            shell.bot_pictures.borrow_mut().insert((h, s), Some(bytes));
            shell.redraw("sidebar");
            shell.sidebar.fill(&shell);
        });
        None
    }

    /// Whether the composer has unsent text or attachments on a new chat / agent draft (B-136, P775).
    pub fn has_new_draft(&self) -> bool {
        if self.view.borrow().selected_chat.is_some() {
            return false;
        }
        !self.draft().trim().is_empty() || !self.chat.composer.state.borrow().atts.is_empty()
    }

    fn selection_host(&self) -> Option<String> {
        self.view
            .borrow()
            .selected_chat
            .as_ref()
            .map(|item| item.host.clone())
            .or_else(|| self.sidebar.new_host())
            .or_else(|| self.here())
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
                        let item = serde_json::to_value(item).unwrap_or_default();
                        if let Some(text) = item["detail"].as_str().or(item["kind"].as_str()) {
                            notes.push(format!("{name}: {text}"));
                        }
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

    /// Whether the open chat is read-only (read_only: chosen, archived, or its host lets this head only read it).
    pub fn open_read_only(&self) -> bool {
        let item = self.view.borrow().selected_chat.clone();
        let writes = !item
            .as_ref()
            .is_some_and(|item| self.asked.borrow().get(item).is_some_and(|a| a.reads_only));
        let settings = self.settings().current();
        self.network.read(|app| {
            client_core::read_only::open_read_only(
                &settings,
                item.as_ref().and_then(|item| app.session(item)),
                writes,
            )
        })
    }

    /// The open chat made read-only by choice, or not (set_read_only), kept in settings.json by its id.
    fn set_read_only(self: &Rc<Self>, on: bool) {
        let Some(item) = self.view.borrow().selected_chat.clone() else {
            return;
        };
        let writes = !self.asked.borrow().get(&item).is_some_and(|a| a.reads_only);
        let settings = self.settings().current();
        let change = self.network.read(|app| {
            app.session(&item)
                .and_then(|chat| client_core::read_only::choose(&settings, chat, writes, on))
        });
        if let Some(change) = change {
            if let Err(error) = self.settings().update(change) {
                self.failed(error.to_string());
            }
            self.refresh_header();
            crate::chat_chrome::refresh(self);
        }
    }

    fn refresh_header(self: &Rc<Self>) {
        let item = self.view.borrow().selected_chat.clone();
        let host = self.selection_host();
        let options = self.options.borrow().clone();
        let asked = item
            .as_ref()
            .and_then(|item| self.asked.borrow().get(item).cloned());
        let pending = self.pending_model.borrow().clone();
        let settings = self.settings().current();
        let (header, commands, menu_item) = self.network.read(|app| {
            // (☰ → Read-only session: checked as it is, greyed while it's forced or there's no chat)
            let chat = item.as_ref().and_then(|item| app.session(item));
            let writes = !asked.as_ref().is_some_and(|a| a.reads_only);
            let menu_item = chat.map(|chat| {
                (
                    client_core::read_only::read_only(&settings, chat, writes),
                    !client_core::read_only::forced(chat, writes),
                )
            });
            let said = asked
                .zip(item.as_ref())
                .map(|(asked, item)| asked.read(app, item))
                .unwrap_or_default();
            let header = client_core::header::read(
                app,
                item.as_ref(),
                host.as_deref(),
                &said,
                &options,
                pending.as_deref(),
            );
            let commands = client_core::header::chat_commands(app, host.as_deref(), &said);
            (header, commands, menu_item)
        });
        if let Some(action) = self
            .window
            .lookup_action("readonly")
            .and_downcast::<gio::SimpleAction>()
        {
            let (checked, enabled) = menu_item.unwrap_or((false, false));
            action.set_state(&checked.to_variant());
            action.set_enabled(enabled);
        }
        // (the @ list's chats made again once the hosts have listed theirs)
        let again = self.network.read(|app| self.chat.composer.state.borrow_mut().names_again(app, &[]));
        if again {
            self.chat.composer.restyle();
        }
        // (claude's commands and skills, as its initialize says them: the / list's)
        if !commands.is_empty() {
            let commands = client_core::composer::slash::commands(&commands);
            let mut st = self.chat.composer.state.borrow_mut();
            if st.commands != commands {
                st.commands = commands;
            }
        }
        if self.mode_ask.borrow().is_some() {
            self.mode_answered(&header.modes);
            if self.mode_ask.borrow().is_none() {
                return self.refresh_header();
            }
        }
        if !self.changed("header", format!("{header:?}")) {
            return;
        }
        let title = header
            .title
            .unwrap_or_else(|| say("sidebar.new_session", &[]));
        self.title.set_text(&title);
        self.window.set_title(Some(&title));
        self.controls
            .update(header.menu, header.efforts, header.modes, header.fast);
    }

    /// What the header's pickers pick, done (client_core::header::pick): the chat told, a quiet note where the Python
    /// app leaves one; a model of another program mid-turn waits for the turn's end.
    fn connect_controls(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.controls.on_pick(move |pick| {
            let Some(shell) = weak.upgrade() else { return };
            let was = shell.options.borrow().model.clone();
            let picked =
                client_core::header::pick(pick, was.as_deref(), shell.is_busy(), &shell.listed_models());
            if let Some(value) = picked.after_turn {
                *shell.pending_model.borrow_mut() = Some(value);
            }
            if let Some(setting) = picked.setting {
                shell.control(setting);
            }
            if let Some(note) = picked.note {
                shell.app_note(&note);
            }
            shell.refresh_header();
        });
    }

    /// The models the chat's claude listed (for names).
    fn listed_models(&self) -> Vec<Value> {
        let item = self.view.borrow().selected_chat.clone();
        let asked = item
            .as_ref()
            .and_then(|item| self.asked.borrow().get(item).cloned());
        self.network.read(|app| {
            asked
                .zip(item.as_ref())
                .map(|(asked, item)| asked.read(app, item).models)
                .unwrap_or_default()
        })
    }

    /// A quiet line the app adds to the open chat (a model, effort or mode taken; a resume), kept in its history.
    pub fn app_note(self: &Rc<Self>, text: &str) {
        self.history.borrow_mut().1.app_note(text.to_owned());
        self.refresh_transcript(false);
    }

    fn refresh_transcript(self: &Rc<Self>, reset: bool) {
        let item = self.view.borrow().selected_chat.clone();
        let (found, key, chat, home, mine) = self.network.read(|app| {
            let remote = item
                .as_ref()
                .and_then(|item| app.hosts.remotes.get(&item.host));
            let found = item
                .as_ref()
                .and_then(|item| remote?.transcripts.get(&item.id));
            let key = found.map(|t| {
                (
                    t.size,
                    t.chunks.len(),
                    t.chunks.values().map(|c| c.next).max(),
                    t.live.len(),
                )
            });
            let chat = item
                .as_ref()
                .and_then(|item| app.session(item).cloned())
                .or_else(|| {
                    let id = &item.as_ref()?.id;
                    self.disk.borrow().iter().find(|c| c.id == *id).cloned()
                });
            let mut history = self.history.borrow_mut();
            if history.0 != item {
                *history = (item.clone(), History::default());
            }
            if let Some(found) = found {
                history.1.update(found);
            } else if let Some(path) = chat
                .as_ref()
                .and_then(|c| c.transcript.as_ref().and_then(|p| p.as_ref()))
            {
                if let Some(disk_t) = client_core::disk::transcript(std::path::Path::new(path)) {
                    history.1 = History::read(&disk_t);
                }
            } else if item.is_some() {
                *history = (item.clone(), History::default());
            }
            let disk_len = history.1.items.len();
            (
                found.is_some() || disk_len > 0,
                key.or_else(|| (disk_len > 0).then_some((disk_len as u64, 0, None, 0))),
                chat,
                remote.and_then(|remote| remote.info.as_ref()?.home.clone()),
                remote.is_none_or(|remote| remote.mine()),
            )
        });
        let asks: Vec<(String, Option<String>, Option<Value>)> = chat
            .as_ref()
            .map(|chat| {
                chat.asks
                    .iter()
                    .flatten()
                    .map(|a| {
                        let input = a
                            .input
                            .clone()
                            .flatten()
                            .map(|m| Value::Object(m.into_iter().collect()));
                        (a.request_id.clone(), a.tool.clone().flatten(), input)
                    })
                    .collect()
            })
            .unwrap_or_default();
        // (the host's sender store fetched when it lists a newer one than is here: who messages are from)
        if let (Some(item), Some(listed)) = (
            item.clone(),
            chat.as_ref().and_then(|c| c.senders.as_ref()).and_then(|n| n.as_i64()),
        ) {
            let mut history = self.history.borrow_mut();
            if listed > 0 && history.1.senders_rev != Some(listed) {
                history.1.senders_rev = Some(listed);
                if let Some(client) = self.network.client(&item.host) {
                    let session = item.id.clone();
                    let task = tokio::spawn(async move { act::senders(&client, &session).await });
                    self.finish(task, move |shell, (rev, senders)| {
                        let mut history = shell.history.borrow_mut();
                        if history.0.as_ref() == Some(&item) {
                            history.1.set_senders(senders);
                            history.1.senders_rev = Some(rev);
                            drop(history);
                            shell.refresh_transcript(false);
                        }
                    });
                }
            }
        }
        let asked = {
            let mut history = self.history.borrow_mut();
            let me = item.as_ref().map(|item| item.id.clone());
            let meshed = self
                .network
                .read(|app| history.1.set_meshes(app, me.as_deref()));
            let asked = history.1.set_asks(&asks) || meshed;
            let inboxed = item.as_ref().is_some_and(|item| {
                self.network
                    .read(|app| history.1.set_inbox(app, &item.host, &item.id))
            });
            // (the chat's sign-in as its host has it: the card says it, unless this window's own goes on)
            let logged = item.as_ref().is_some_and(|item| {
                self.network.read(|app| {
                    let remote = app.hosts.remotes.get(&item.host);
                    let login = remote.and_then(|r| r.attached.get(&item.id)).and_then(|a| a.login.clone().flatten());
                    let mine = remote.is_none_or(|r| r.mine());
                    let host = remote.filter(|_| !mine).and_then(|r| r.label().map(str::to_owned));
                    history.1.set_chat_login(login.as_ref(), host.as_deref(), mine)
                })
            });
            let asked = asked || inboxed || logged;
            if found && !chat.as_ref().is_some_and(busy) {
                history.1.settle();
            }
            asked
        };
        let (known, reverting, calls) = {
            let history = self.history.borrow();
            // (what each call waits on, and its ask as the Inbox has it: drawn again as either changes)
            let calls: Vec<(Option<String>, String, bool)> = history
                .1
                .tool_calls()
                .filter(|c| c.asking.is_some() || c.ask.is_some())
                .map(|c| (c.asking.clone(), format!("{:?}", c.inbox), c.inbox_seen))
                .chain(history.1.login().map(|l| (None, format!("{l:?}"), false)))
                .collect();
            (history.1.senders.len(), history.1.reverting.as_ref().map(|r| r.uuid.clone()), calls)
        };
        if !self.changed("transcript", (&item, key, asked, known, reverting, calls)) && !reset {
            return;
        }
        if reset {
            self.opened.borrow_mut().clear();
        }
        // (the ask replied to answered elsewhere meanwhile, or another chat opened: the box the chat's again)
        if let Some(to) = crate::ask_card::replying()
            && (reset || !self.network.read(|app| to.still(app)))
        {
            crate::ask_card::set_replying(None);
        }
        let history = self.history.borrow().1.clone();
        let folder = chat
            .as_ref()
            .and_then(|chat| chat.cwd.clone().flatten())
            .map(PathBuf::from);
        let ctx = Ctx {
            paths: model::Paths {
                base: folder.clone(),
                home: if mine {
                    std::env::var_os("HOME").map(PathBuf::from)
                } else {
                    home.map(PathBuf::from)
                },
                // (another host's paths: not looked for here, so not made links)
                remote: (!mine).then(|| std::sync::Arc::new(|_: &str| false) as _),
            },
            repo: folder
                .filter(|_| mine)
                .and_then(|f| model::links::repo_of(&f)),
            actions: Rc::new(ShellActions(Rc::downgrade(self))),
            open: Rc::clone(&self.opened),
            claude: chat
                .as_ref()
                .and_then(|chat| chat.model.clone().flatten())
                .is_none_or(|m| client_core::models::program(&m) == "claude"),
            artifacts: Rc::new(RefCell::new(history.artifacts.clone())),
            open_all: self.open_all,
            view: Rc::downgrade(&self.transcript_view),
        };
        let adjustment = self.chat.scroller.vadjustment();
        let follow =
            reset || adjustment.upper() - adjustment.value() - adjustment.page_size() < 36.0;
        self.transcript_view.show(&history, &ctx, reset);
        if follow {
            self.chat.stick.set(true);
            adjustment.set_value((adjustment.upper() - adjustment.page_size()).max(0.0));
        }
    }

    fn refresh_status(self: &Rc<Self>) {
        use client_core::model_menus::Dots;
        let item = self.view.borrow().selected_chat.clone();
        let host = self.selection_host();
        let cwd = self.cwd.borrow().to_string_lossy().into_owned();
        let asked = item
            .as_ref()
            .and_then(|item| self.asked.borrow().get(item).cloned());
        if self.heard.get().is_none() || self.changed("heard", self.history.borrow().1.items.len())
        {
            self.heard.set(Some(std::time::Instant::now()));
        }
        let since = self
            .heard
            .get()
            .map_or(f64::MAX, |at| at.elapsed().as_secs_f64());
        let (input, busy) = self.network.read(|app| {
            let usage = asked
                .zip(item.as_ref())
                .and_then(|(asked, item)| asked.read(app, item).usage);
            client_core::status::read(
                app,
                client_core::status::Facts {
                    item: item.as_ref(),
                    host: host.as_deref(),
                    usage,
                    history: &self.history.borrow().1,
                    windows: &mut self.windows.borrow_mut(),
                    since,
                    cwd: &cwd,
                },
            )
        });
        if self.was_busy.replace(busy) && !busy {
            self.ask_usage(); // (a turn's over: what it's used now, windowproc.refresh_context)
            if let Some(value) = self.pending_model.borrow_mut().take() {
                self.control(ChatSetting::Model(value));
            }
        }
        self.chat.bar.update(&input);
        // (past the window, and no turn: Context Exhausted over the box, sending gated)
        let over = input.meter.over && !busy;
        self.chat.composer.exhausted.set_visible(over);
        self.chat.composer.gate("context", over);
        self.chat.composer.set_busy(busy);
        self.chat
            .composer
            .gate("pending", self.pending.get() || host.is_none());
        if busy && input.dots != Dots::None {
            // (looked at again each second while there's a turn: sync_dots)
            let weak = Rc::downgrade(self);
            if !self.dots_timer.replace(true) {
                glib::timeout_add_seconds_local(1, move || {
                    let Some(shell) = weak.upgrade() else {
                        return glib::ControlFlow::Break;
                    };
                    shell.dots_timer.set(false);
                    shell.refresh_status();
                    glib::ControlFlow::Break
                });
            }
        }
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
                .control(&id, json!({"subtype": "get_context_usage"}))
                .await
        });
        self.finish(task, move |shell, request_id| {
            if let Some(asked) = shell.asked.borrow_mut().get_mut(&item) {
                asked.usage = request_id;
            }
        });
    }

    fn refresh_processes(&self) {
        let item = self.view.borrow().selected_chat.clone();
        let commands: Vec<(String, String)> = self.network.read(|app| {
            item.as_ref()
                .and_then(|item| app.session(item))
                .and_then(|chat| chat.commands.clone())
                .unwrap_or_default()
                .into_iter()
                .map(|command| {
                    let value = serde_json::to_value(&command).unwrap_or_default();
                    (
                        value["what"].as_str().unwrap_or("").to_owned(),
                        value["command"].as_str().unwrap_or("").to_owned(),
                    )
                })
                .collect()
        });
        if !self.changed("processes", &commands) {
            return;
        }
        // (row by row: remove_all takes the list's placeholder with them)
        while let Some(row) = self.panel.processes.row_at_index(0) {
            self.panel.processes.remove(&row);
        }
        for (what, command) in commands {
            let row = adw::ActionRow::builder()
                .title(if what.is_empty() {
                    command.as_str()
                } else {
                    what.as_str()
                })
                .subtitle(if what.is_empty() {
                    ""
                } else {
                    command.as_str()
                })
                .use_markup(false)
                .css_classes(["process-row"])
                .build();
            row.add_prefix(&gtk::Spinner::builder().spinning(true).build());
            self.panel.processes.append(&row);
        }
    }

    /// The box's send, Escape, attach button, paste and drops wired to the window (on_send, on_key's Escape,
    /// AttachTray, paste_attachment, on_drop).
    fn connect_composer(self: &Rc<Self>) {
        let composer = Rc::clone(&self.chat.composer);
        let weak = Rc::downgrade(self);
        *composer.on_send.borrow_mut() = Some(Rc::new(move || {
            if let Some(shell) = weak.upgrade() {
                shell.send();
            }
        }));
        let weak = Rc::downgrade(self);
        *composer.on_escape.borrow_mut() = Some(Rc::new(move || {
            let Some(shell) = weak.upgrade() else {
                return false;
            };
            // (a tentative revert called off first: its message back, the box as it was)
            if shell.cancel_revert() {
                return true;
            }
            if shell.is_busy() {
                shell.control(ChatSetting::Interrupt);
                return true;
            }
            false
        }));
        let weak = Rc::downgrade(self);
        composer.attach.connect_clicked(move |_| {
            let Some(shell) = weak.upgrade() else { return };
            let dialog = gtk::FileDialog::builder()
                .title(say("attachments.attach_tip", &[]))
                .modal(true)
                .build();
            let weak = Rc::downgrade(&shell);
            dialog.open_multiple(
                Some(&shell.window),
                gtk::gio::Cancellable::NONE,
                move |result| {
                    let (Some(shell), Ok(files)) = (weak.upgrade(), result) else {
                        return;
                    };
                    let paths: Vec<PathBuf> = (0..files.n_items())
                        .filter_map(|i| files.item(i)?.downcast::<gtk::gio::File>().ok()?.path())
                        .collect();
                    shell.attach_paths(paths);
                },
            );
        });
        // (an image pasted: attached; files dropped on the chat: attached)
        let weak = Rc::downgrade(self);
        composer.view.connect_paste_clipboard(move |view| {
            let Some(shell) = weak.upgrade() else { return };
            let clipboard = view.clipboard();
            let formats = clipboard.formats();
            if formats.contain_mime_type("image/png")
                || formats.contains_type(gdk::Texture::static_type())
            {
                view.stop_signal_emission_by_name("paste-clipboard");
                let weak = Rc::downgrade(&shell);
                clipboard.read_texture_async(gtk::gio::Cancellable::NONE, move |result| {
                    let (Some(shell), Ok(Some(texture))) = (weak.upgrade(), result) else {
                        return;
                    };
                    let png = texture.save_to_png_bytes();
                    match client_core::composer::attach::Attachment::pasted(&png) {
                        Ok(att) => shell.chat.composer.add_attachments(vec![att]),
                        Err(error) => shell.failed(error),
                    }
                });
            }
        });
        let drop = gtk::DropTarget::new(gdk::FileList::static_type(), gdk::DragAction::COPY);
        let weak = Rc::downgrade(self);
        drop.connect_drop(move |_, value, _, _| {
            let Some(shell) = weak.upgrade() else {
                return false;
            };
            let Ok(files) = value.get::<gdk::FileList>() else {
                return false;
            };
            shell.attach_paths(files.files().iter().filter_map(|f| f.path()).collect());
            true
        });
        self.chat.root.add_controller(drop);
        // (P841: Bot pictures in @ list, and lighting the highlighted @ chat in the sidebar)
        let weak = Rc::downgrade(self);
        crate::composer::pick::set_bot_picture_lookup(move |host, id| {
            weak.upgrade().and_then(|s| s.bot_picture_texture(host, id))
        });
        let weak = Rc::downgrade(self);
        composer.refs.connect_highlight(move |chat| {
            if let Some(shell) = weak.upgrade() {
                let next = chat.map(|(host, id)| HostItem { host, id });
                if *shell.mention_lit.borrow() != next {
                    *shell.mention_lit.borrow_mut() = next;
                    shell.sidebar.fill(&shell);
                }
            }
        });
        // (B-136 / P775: show/hide unsaved draft row in sidebar as text is typed in a new chat)
        let weak = Rc::downgrade(self);
        composer.buffer.connect_changed(move |_| {
            if let Some(shell) = weak.upgrade()
                && shell.view.borrow().selected_chat.is_none()
            {
                shell.sidebar.fill(&shell);
            }
        });
    }

    fn attach_paths(self: &Rc<Self>, paths: Vec<PathBuf>) {
        let mut atts = Vec::new();
        for path in paths {
            atts.push(client_core::composer::attach::Attachment::from_path(&path));
        }
        self.chat.composer.add_attachments(atts);
    }

    pub fn draft(&self) -> String {
        self.chat.composer.markdown()
    }

    fn draft_key(item: Option<&HostItem>) -> String {
        client_core::composer::boxed::draft_key(item.map(|i| (i.host.as_str(), i.id.as_str())))
    }

    /// The open chat's draft kept as it's left (WindowDrafts.keep_draft): its text, caret, attachments, queue.
    fn save_draft(&self) {
        let item = self.view.borrow().selected_chat.clone();
        let composer = &self.chat.composer;
        let kept = composer.state.borrow_mut().keep(
            &mut composer.draft.borrow_mut(),
            composer.text(),
            composer.selection(),
        );
        let mut drafts = self.drafts.borrow_mut();
        let key = Self::draft_key(item.as_ref());
        drafts.forget(&key);
        drafts.keep(&key, kept, item.is_some());
        let _ = drafts.save();
    }

    /// A chat's kept draft put in the box as it's shown, then its host's (open_host_draft).
    fn load_draft(self: &Rc<Self>, item: Option<&HostItem>) {
        let key = Self::draft_key(item);
        let kept = self.drafts.borrow().get(&key).cloned().unwrap_or_default();
        let composer = &self.chat.composer;
        composer.put(&kept.text, kept.caret);
        composer.state.borrow_mut().load(&kept);
        composer.draw_attachments();
        self.draw_queue();
        composer.set_client(item.and_then(|item| self.network.client(&item.host)));
        let hosted = self.network.read(|app| {
            item.and_then(|item| {
                let remote = app.hosts.remotes.get(&item.host)?;
                Some((
                    remote.alive(),
                    remote
                        .chat_drafts
                        .get(&item.id)
                        .cloned()
                        .flatten()
                        .and_then(|d| serde_json::to_value(d).ok()),
                    remote
                        .queues
                        .get(&item.id)
                        .cloned()
                        .flatten()
                        .and_then(|q| serde_json::to_value(q).ok()),
                ))
            })
        });
        let (alive, d, q) = hosted.unwrap_or((false, None, None));
        composer.open_draft(
            item.map(|i| i.id.as_str()),
            alive,
            d.as_ref(),
            kept.dirty,
            kept.epoch,
            &kept.base,
        );
        if let Some(q) = q
            && composer.state.borrow_mut().queue.host_in(&q)
        {
            self.draw_queue();
        }
        if !kept.dirty {
            self.drafts.borrow_mut().forget(&key);
        }
        // (the @ list's catalogue for the chat's folder)
        if let Some(host) = item
            .map(|i| i.host.clone())
            .or_else(|| self.selection_host())
        {
            composer.set_client(self.network.client(&host));
            composer.fetch_catalogue(
                self.cwd.borrow().to_string_lossy().into_owned(),
                host,
                self.network.clone(),
            );
        }
        let commands = self.network.read(|app| {
            item.and_then(|item| app.session(item))
                .and_then(|c| serde_json::to_value(c).ok())
                .and_then(|v| v["slash_commands"].as_array().cloned())
                .unwrap_or_default()
        });
        composer.state.borrow_mut().commands = client_core::composer::slash::commands(&commands);
    }

    /// The queued messages under the conversation, their buttons wired (QueuedTurn's ✕ ↑ ↺).
    fn draw_queue(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        let ctx = self.queue_ctx();
        self.chat.composer.draw_queue(&ctx, move |id, act| {
            if let Some(shell) = weak.upgrade() {
                shell.queue_act(id, act);
            }
        });
    }

    fn queue_act(self: &Rc<Self>, id: &str, act: crate::composer::QueueAct) {
        let composer = Rc::clone(&self.chat.composer);
        let item = self.view.borrow().selected_chat.clone();
        let text = composer.text();
        let did = composer
            .state
            .borrow_mut()
            .queue_act(id, act, &text, item.is_some());
        if let (Some(op), Some(item)) = (did.op, &item) {
            composer.queue_op(&item.id, op, |_| {});
        }
        if let Some((text, caret, atts)) = did.put {
            composer.put(&text, Some((caret, caret)));
            composer.add_attachments(atts);
            composer.typed();
        }
        if did.interrupt {
            self.control(ChatSetting::Interrupt);
        }
        if let (Some((text, atts, said)), Some(item)) = (did.send, &item) {
            self.send_to(item, text, atts, said);
        }
        self.draw_queue();
    }

    /// The transcript's look for markdown drawn outside it (queued messages).
    fn queue_ctx(self: &Rc<Self>) -> Ctx {
        Ctx {
            paths: model::Paths {
                base: None,
                home: None,
                remote: None,
            },
            repo: None,
            actions: Rc::new(ShellActions(Rc::downgrade(self))),
            open: Rc::default(),
            claude: true,
            artifacts: Rc::default(),
            open_all: false,
            view: Rc::downgrade(&self.transcript_view),
        }
    }

    pub fn new_chat(self: &Rc<Self>, cwd: PathBuf) {
        self.save_draft();
        self.view.borrow_mut().selected_chat = None;
        *self.agent_draft.borrow_mut() = None;
        *self.options.borrow_mut() = ChatOptions::new_chat();
        *self.cwd.borrow_mut() = cwd;
        self.load_draft(None);
        self.show_main("chat");
        self.refresh_transcript(true);
        crate::chat_chrome::chat_opened(self);
        self.redraw("sidebar");
        self.refresh();
        self.chat.input.grab_focus();
    }

    pub fn show_main(&self, page: &str) {
        self.main_stack.set_visible_child_name(page);
        self.sidebar.main_shown(page);
    }

    pub fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title(say("feedback.open_folder", &[]))
            .build();
        let weak = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(shell), Ok(file)) = (weak.upgrade(), result)
                && let Some(path) = file.path()
            {
                shell.new_chat(path);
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
            return;
        }
        self.save_draft();
        self.select(item.clone());
        self.fetch(item, true);
    }

    fn select(self: &Rc<Self>, item: HostItem) {
        let chat = self
            .network
            .read(|app| app.session(&item).cloned())
            .or_else(|| self.disk.borrow().iter().find(|c| c.id == item.id).cloned());
        *self.agent_draft.borrow_mut() = None;
        *self.options.borrow_mut() = chat
            .as_ref()
            .map(ChatOptions::from_session)
            .unwrap_or_default();
        if let Some(cwd) = chat.as_ref().and_then(|chat| chat.cwd.as_ref().and_then(|c| c.as_ref())) {
            *self.cwd.borrow_mut() = cwd.into();
        }
        self.view.borrow_mut().open_chat(item.clone());
        self.load_draft(Some(&item));
        self.show_main("chat");
        self.refresh_transcript(true);
        self.redraw("sidebar");
        crate::chat_chrome::chat_opened(self);
        self.refresh();
        // (opening any writable chat focuses the box: P775)
        if !self.open_read_only() {
            self.chat.input.grab_focus();
        }
    }

    fn fetch(self: &Rc<Self>, item: HostItem, attach: bool) {
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let id = item.id.clone();
        let task = tokio::spawn(async move {
            if attach {
                // (this window answers what the chat asks)
                let writes = client.attach_chat(&id, true).await?;
                ChatAsked::ask(&client, &id)
                    .await
                    .map(|asked| Some(ChatAsked { reads_only: !writes, ..asked }))
            } else {
                client.read_chat(&id).await.map(|()| None)
            }
        });
        // (what goes wrong attaching is said in the chat's banner: #759)
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = task.await;
            let Some(shell) = weak.upgrade() else { return };
            match result {
                Ok(Ok(Some(asked))) => {
                    shell.asked.borrow_mut().insert(item, asked);
                }
                Ok(Ok(None)) => {}
                Ok(Err(error))
                    if attach
                        && client_core::banners::says_missing(&error.to_string())
                        && shell.view.borrow().selected_chat.as_ref() == Some(&item) =>
                {
                    shell.chat_missing(item, error.to_string());
                }
                Ok(Err(error)) => {
                    crate::chat_chrome::attach_failed(&shell, &item, &error.to_string())
                }
                Err(error) => shell.failed(error.to_string()),
            }
        });
    }

    /// The open chat's host has no session for it (session_missing): a chat that shows nothing becomes a new one, the
    /// box as it is; one this machine has a Claude transcript of is taken up again (once); else it's said once in the
    /// banner and not tried again.
    fn chat_missing(self: &Rc<Self>, item: HostItem, error: String) {
        let mine = self.here().as_deref() == Some(item.host.as_str());
        let shows_anything = {
            let history = self.history.borrow();
            history.0.as_ref() == Some(&item) && !history.1.items.is_empty()
        };
        let retaken = self.retaken.borrow().as_deref() == Some(item.id.as_str());
        match client_core::chat::missing(&item.id, mine, shows_anything, retaken) {
            client_core::chat::Missing::NewChat => {
                let text = self.chat.composer.text();
                let cwd = self.cwd.borrow().clone();
                self.new_chat(cwd);
                self.chat.composer.put(&text, None);
            }
            client_core::chat::Missing::TakeUp { cwd } => {
                *self.retaken.borrow_mut() = Some(item.id.clone());
                let Some(client) = self.network.client(&item.host) else {
                    return;
                };
                let options = self.options.borrow().clone();
                let id = item.id.clone();
                let task = tokio::spawn(async move { client.adopt_chat(&id, &cwd, &options).await });
                let weak = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let Some(shell) = weak.upgrade() else { return };
                    match task.await {
                        Ok(Ok(_)) => shell.fetch(item, true),
                        Ok(Err(why)) => crate::chat_chrome::take_up_failed(&shell, &item, &why.to_string()),
                        Err(why) => shell.failed(why.to_string()),
                    }
                });
            }
            client_core::chat::Missing::Say => crate::chat_chrome::attach_failed(self, &item, &error),
        }
    }

    fn is_busy(&self) -> bool {
        let item = self.view.borrow().selected_chat.clone();
        item.is_some_and(|item| {
            self.network
                .read(|app| app.session(&item).is_some_and(busy))
        })
    }

    /// Enter (or Send): what's written sent, queued or done (WindowProc.send_box, client-core's route).
    fn send(self: &Rc<Self>) {
        use client_core::composer::{Route, Situation, route};
        let composer = Rc::clone(&self.chat.composer);
        let text = self.draft();
        let source = self.view.borrow().selected_chat.clone();
        let busy = self.is_busy();
        let (out, gated, attached) = {
            let st = composer.state.borrow();
            let out = source.as_ref().is_some_and(|item| {
                self.network.read(|app| {
                    app.session(item).is_some_and(|c| {
                        c.account_disabled == Some(true) || c.account_exhausted == Some(true)
                    })
                })
            });
            (out, !st.gates.is_empty(), !st.atts.is_empty())
        };
        if self.pending.get() {
            return;
        }
        // (replying to an ask in the chat: what's written goes to it, the Inbox's way)
        if self.send_reply(&text) {
            return;
        }
        // (a send that makes the tentative revert: the chat rewound first, then what's in the box sent; another's
        // message reverted with the box empty sends nothing)
        let sends = !text.trim().is_empty() || attached;
        if self.commit_revert(&text, attached, move |shell| {
            if sends {
                shell.send();
            }
        }) {
            return;
        }
        let empty_box = |shell: &Rc<Self>| {
            shell.chat.composer.put("", None);
            shell.chat.composer.state.borrow_mut().atts.clear();
            shell.chat.composer.draw_attachments();
            shell.chat.composer.typed();
        };
        match route(
            &text,
            Situation {
                busy,
                gated,
                subscription_out: out,
                attached,
            },
        ) {
            Route::Nothing => {}
            Route::Interrupt => self.control(ChatSetting::Interrupt),
            Route::New => {
                empty_box(self);
                let host = self.selection_host();
                match host {
                    Some(host) if !self.is_here(&host) => {
                        let folder = self.cwd.borrow().clone();
                        self.new_chat_on(&host, folder);
                    }
                    _ => self.new_chat(self.cwd.borrow().clone()),
                }
            }
            Route::Cd(path) => {
                empty_box(self);
                let home = std::env::var("HOME").unwrap_or_default();
                let folder = if let Some(rest) = path.strip_prefix('~') {
                    PathBuf::from(format!("{home}{rest}"))
                } else {
                    PathBuf::from(path)
                };
                self.new_chat(folder);
            }
            Route::Btw(question) => {
                // (a side question: asked in the side panel's Side questions page, the chat's turn left alone)
                empty_box(self);
                self.side_questions.borrow_mut().push(question);
                self.panel_btn.set_active(true);
                self.panel.stack.set_visible_child_name("btw");
            }
            Route::Login(args) => {
                // (claude auth login on the chat's host, for the chat: its card drawn from what its host says)
                empty_box(self);
                if let Some(host) = self.selection_host()
                    && let Some(client) = self.network.client(&host)
                {
                    let mut message = serde_json::json!({"op": "login", "args": args});
                    if let Some(item) = &source {
                        message["session"] = item.id.clone().into();
                    }
                    let task =
                        tokio::spawn(async move { client.request(message).await.map(|_| ()) });
                    self.finish(task, |_, _| {});
                }
            }
            Route::Logout => {
                empty_box(self);
                let elsewhere = self.selection_host().is_some_and(|h| !self.is_here(&h));
                if elsewhere {
                    let host = self
                        .selection_host()
                        .map(|h| self.host_name(&h))
                        .unwrap_or_default();
                    self.app_note(&say("sign_in.signs_out_there", &[("host", host.into())]));
                } else {
                    self.app_note(&say("chat_notes.signing_out", &[]));
                    let task = tokio::spawn(client_core::composer::sign_out());
                    let weak = Rc::downgrade(self);
                    glib::spawn_future_local(async move {
                        if let (Some(shell), Ok(said)) = (weak.upgrade(), task.await) {
                            shell.app_note(&said);
                        }
                    });
                }
            }
            Route::Queue => {
                let atts = std::mem::take(&mut composer.state.borrow_mut().atts);
                empty_box(self);
                self.queue_typed(&text, atts, source);
            }
            Route::Send(message) => {
                crate::dialogs::telemetry_turn_sent(self);
                let atts = std::mem::take(&mut composer.state.borrow_mut().atts);
                match source {
                    Some(item) => {
                        // (the first message to a chat only viewed: "— Resumed —" in it, windowremote.begin_resume)
                        let running = self.network.read(|app| {
                            app.session(&item).is_some_and(|c| {
                                c.state.is_some_and(|s| {
                                    s != client_core::wire::types::SessionState::Stopped
                                })
                            })
                        });
                        let shown = !self.history.borrow().1.items.is_empty();
                        if let Some(note) =
                            client_core::transcript::resume_note(None, shown, running)
                        {
                            self.app_note(&note);
                        }
                        empty_box(self);
                        self.send_to(&item, message, atts, glib::uuid_string_random().to_string());
                    }
                    None => self.start(message, atts),
                }
            }
        }
        self.refresh_status();
    }

    /// What's written queued under the conversation (queue_message): its host asked to keep it, for every head.
    fn queue_typed(
        self: &Rc<Self>,
        text: &str,
        atts: Vec<client_core::composer::attach::Attachment>,
        source: Option<HostItem>,
    ) {
        let composer = Rc::clone(&self.chat.composer);
        let op = composer
            .state
            .borrow_mut()
            .queue
            .add(text, atts, source.is_some());
        if let (Some(item), Some(op)) = (source, op) {
            let id = op["add"]["id"].as_str().unwrap_or_default().to_owned();
            let weak = Rc::downgrade(self);
            composer.queue_op(&item.id, op, move |reply| {
                let Some(shell) = weak.upgrade() else { return };
                let mut st = shell.chat.composer.state.borrow_mut();
                if reply["op"] == "queue" {
                    st.queue.added(&id, &reply["queue"]);
                } else {
                    st.queue.add_refused(&id);
                }
                drop(st);
                shell.draw_queue();
            });
        }
        self.draw_queue();
    }

    /// The composer's scenes for the shots (tests/rust_shots_composer.py: the same text and files).
    pub fn composer_scene(self: &Rc<Self>, name: &str) {
        use client_core::composer::scenes;
        let composer = Rc::clone(&self.chat.composer);
        composer.view.grab_focus();
        match name {
            "typed" => composer.put(scenes::TYPED, None),
            "slash" | "mention" => {
                composer.put("", None);
                composer
                    .buffer
                    .insert_at_cursor(if name == "slash" { "/" } else { "@" });
            }
            "attached" => {
                let cwd = self.cwd.borrow().clone();
                self.attach_paths(scenes::FILES.iter().map(|f| cwd.join(f)).collect());
            }
            "queued" => {
                let source = self.view.borrow().selected_chat.clone();
                self.queue_typed(scenes::QUEUED, Vec::new(), source);
            }
            "model" => self.controls.model.popup(),
            "effort" | "mode" => {
                let dropdown = if name == "effort" { &self.controls.effort } else { &self.controls.mode };
                let mut stack: Vec<gtk::Widget> = vec![dropdown.clone().upcast()];
                while let Some(widget) = stack.pop() {
                    if let Ok(pop) = widget.clone().downcast::<gtk::Popover>() {
                        pop.popup();
                        break;
                    }
                    let mut child = widget.first_child();
                    while let Some(c) = child {
                        child = c.next_sibling();
                        stack.push(c);
                    }
                }
            }
            _ => {}
        }
    }

    /// A message sent to a chat (its attachments as content blocks, said: its uuid); put back in the box if its host
    /// won't take it.
    fn send_to(
        self: &Rc<Self>,
        item: &HostItem,
        text: String,
        atts: Vec<client_core::composer::attach::Attachment>,
        said: String,
    ) {
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let id = item.id.clone();
        let (t, a) = (text.clone(), atts.clone());
        let task = tokio::spawn(async move { client.send_message(&id, &t, &a, &said).await });
        let weak = Rc::downgrade(self);
        let item = item.clone();
        glib::spawn_future_local(async move {
            let reply = task.await;
            let Some(shell) = weak.upgrade() else { return };
            let refused = !matches!(&reply, Ok(Ok(r)) if r["op"] != "error");
            if refused && shell.view.borrow().selected_chat.as_ref() == Some(&item) {
                let composer = &shell.chat.composer;
                if composer.text().trim().is_empty() {
                    composer.put(&text, None);
                }
                composer.add_attachments(atts);
                if let Ok(Ok(r)) = reply {
                    shell.failed(r["error"].as_str().unwrap_or_default().to_owned());
                }
            }
            shell.refresh();
        });
    }

    /// A new chat started with what's written (a fresh session in the window's folder, on the chosen host).
    fn start(
        self: &Rc<Self>,
        message: String,
        atts: Vec<client_core::composer::attach::Attachment>,
    ) {
        let Some(host) = self.selection_host() else {
            return;
        };
        let Some(client) = self.network.client(&host) else {
            return;
        };
        let mine = self.here().as_deref() == Some(host.as_str());
        let draft = self.agent_draft.borrow().clone();
        let cwd = if let Some(d_cwd) = draft.as_ref().and_then(|d| d.cwd.clone()) {
            d_cwd
        } else if mine {
            self.cwd.borrow().to_string_lossy().into_owned()
        } else {
            self.network
                .read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone())
                .unwrap_or_else(|| "~".into())
        };
        let mut options = self.options.borrow().clone();
        if let Some(d) = &draft {
            options.spawned_by = Some(d.parent.clone());
            options.bot_of = d.bot_of.clone();
            options.group = d.group.clone();
        }
        let target = host.clone();
        self.pending.set(true);
        // (keep first message in view while the new session is starting: P582)
        if !message.trim().is_empty() {
            let mut history = self.history.borrow_mut();
            *history = (None, History::default());
            history.1.items.push(client_core::transcript::Item::User(
                client_core::transcript::Turn {
                    text: message.clone(),
                    attachments: Vec::new(),
                    uuid: None,
                    sender: None,
                    outgoing: false,
                    not_sent: None,
                },
            ));
            drop(history);
            self.refresh_transcript(false);
        }
        let composer = Rc::clone(&self.chat.composer);
        composer.put("", None);
        let first = message.clone();
        let task = tokio::spawn(async move {
            // (attached as it starts, so its first turn's live messages come: this window answers it)
            let session = client
                .start_chat(Some(&cwd), &options, &first, Some(true), mine)
                .await?;
            client.read_chat(&session.id).await?;
            let asked = ChatAsked::ask(&client, &session.id).await?;
            Ok((target, session, asked))
        });
        let kept = atts.clone();
        self.finish(task, move |shell, (host, session, asked): (String, Session, ChatAsked)| {
            shell.pending.set(false);
            *shell.agent_draft.borrow_mut() = None;
            shell.drafts.borrow_mut().forget("");
            let still_here = shell.view.borrow().selected_chat.is_none();
            let item = HostItem {
                id: session.id.clone(),
                host,
            };
            shell.asked.borrow_mut().insert(item.clone(), asked);
            if still_here {
                let newer = shell.chat.composer.text();
                shell.select(item.clone());
                shell.chat.composer.put(&newer, None);
                shell.fetch(item.clone(), true);
                // (what was attached goes as its next message: start takes text)
                if !kept.is_empty() {
                    shell.send_to(
                        &item,
                        String::new(),
                        kept,
                        glib::uuid_string_random().to_string(),
                    );
                }
            }
            shell.refresh();
        });
        let _ = atts;
    }

    /// A setting picked: the draft's options take it, and the open chat's agent is asked for it.
    fn control(self: &Rc<Self>, setting: ChatSetting) {
        let was = self.options.borrow().mode.clone();
        self.options.borrow_mut().apply(setting.clone());
        let Some(item) = self.view.borrow().selected_chat.clone() else {
            return;
        };
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let mode = match &setting {
            ChatSetting::Mode(value) => Some(value.clone()),
            _ => None,
        };
        let chat = item.clone();
        let task = tokio::spawn(async move { client.control_chat(&item.id, &setting).await });
        // (a mode: its note once it's taken, or the picker back with why it was refused: refresh_header)
        self.finish(task, move |shell, request| {
            if let Some(value) = mode {
                *shell.mode_ask.borrow_mut() = Some(client_core::model_menus::ModeAsk {
                    chat,
                    request,
                    value,
                    was,
                });
            }
        });
    }

    /// The agent's answer to the mode last picked, once given: its note, and on a refusal the picker back on the mode
    /// it's still in, unless another's been picked since (windowdrafts.mode_taken / mode_refused).
    fn mode_answered(self: &Rc<Self>, modes: &client_core::model_menus::ModeMenu) {
        use client_core::model_menus::ModeAnswer;
        let Some(ask) = self.mode_ask.borrow().clone() else {
            return;
        };
        let Some(answer) = self.network.read(|app| ask.answer(app, modes)) else {
            return;
        };
        *self.mode_ask.borrow_mut() = None;
        match answer {
            ModeAnswer::Taken(note) => self.app_note(&note),
            ModeAnswer::Refused { note, back } => {
                if let Some(back) = back.filter(|_| self.options.borrow().mode.as_deref() == Some(&ask.value)) {
                    self.options.borrow_mut().apply(ChatSetting::Mode(back));
                }
                self.app_note(&note);
            }
        }
    }

    fn finish<T: Send + 'static>(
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

    fn failed(self: &Rc<Self>, error: String) {
        self.pending.set(false);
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
        mut code: Option<(String, Option<u32>)>,
        result: Rc<Cell<ExitCode>>,
    ) {
        let app = app.clone();
        let weak = Rc::downgrade(self);
        let start = std::time::Instant::now();
        let mut quiet_since = None::<std::time::Instant>;
        let mut last = 0u64;
        let mut scrolled = false;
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
                    || crate::dialogs::scene_settling())
            {
                return glib::ControlFlow::Continue;
            }
            if let Some((path, line)) = code.take() {
                crate::code_view::open_file(&shell, &path, line);
                quiet_since = Some(std::time::Instant::now());
                return glib::ControlFlow::Continue;
            }
            if let Some(fraction) = scroll.filter(|_| !scrolled) {
                let adjustment = shell.chat.scroller.vadjustment();
                adjustment.set_value((adjustment.upper() - adjustment.page_size()) * fraction);
                scrolled = true;
                quiet_since = Some(std::time::Instant::now() - Duration::from_millis(1000));
                return glib::ControlFlow::Continue;
            }
            let window = &shell.window;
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
            let shot = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(window)).snapshot(
                &shot,
                f64::from(window.width()),
                f64::from(window.height()),
            );
            let saved = shot
                .to_node()
                .zip(window.renderer())
                .is_some_and(|(node, renderer)| {
                    renderer
                        .render_texture(&node, None)
                        .save_to_png(&path)
                        .is_ok()
                });
            if !saved {
                eprintln!("Could not render {}", path.display());
                result.set(ExitCode::FAILURE);
            }
            window.close();
            app.quit();
            glib::ControlFlow::Break
        });
    }
}

/// A DropDown over labels, as pickers.ChoiceDropDown: its list centred under it.

use client_core::status::busy;

/// The chat's column: its conversation in a clamp, its box, its status line (ChatView.build).
fn chat_pane() -> ChatPane {
    let transcript = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(10)
        .margin_top(px("gap.chat-v"))
        .margin_bottom(px("gap.chat-v"))
        .margin_start(px("gap.chat-h"))
        .margin_end(px("gap.chat-h"))
        .css_classes(["zoomable"])
        .build();
    let clamp = adw::Clamp::builder()
        .child(&transcript)
        .maximum_size(px("gap.chat-max"))
        .tightening_threshold(px("gap.chat-tighten"))
        .build();
    // (its parts at their natural heights: at the minimum a viewport gives by default, every code block shrank to a line)
    let viewport = gtk::Viewport::builder()
        .child(&clamp)
        .vscroll_policy(gtk::ScrollablePolicy::Natural)
        .build();
    let scroller = gtk::ScrolledWindow::builder()
        .child(&viewport)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let stick = Rc::new(Cell::new(true));
    let adjustment = scroller.vadjustment();
    adjustment.connect_upper_notify({
        let stick = Rc::clone(&stick);
        move |adj| {
            if stick.get() {
                adj.set_value((adj.upper() - adj.page_size()).max(0.0));
            }
        }
    });
    adjustment.connect_page_size_notify({
        let stick = Rc::clone(&stick);
        let transcript_root = transcript.clone();
        move |adj| {
            if adj.page_size() > 0.0 {
                transcript::set_code_max_height(
                    transcript_root.upcast_ref(),
                    adj.page_size() * 2.0 / 3.0,
                );
            }
            if stick.get() {
                adj.set_value((adj.upper() - adj.page_size()).max(0.0));
            }
        }
    });
    adjustment.connect_value_changed({
        let stick = Rc::clone(&stick);
        move |adj| stick.set(adj.upper() - adj.value() - adj.page_size() < 36.0)
    });
    let root = column(0);
    // (an open compaction summary's heading pinned over the chat while it's read: chatparts.SummaryPin)
    let over = gtk::Overlay::builder()
        .child(&scroller)
        .vexpand(true)
        .build();
    over.add_overlay(&transcript::summary_pin(&scroller));
    root.append(&over);

    // the box (composer.rs), the queued messages under the conversation
    let composer = crate::composer::Composer::new();
    // (replying to an ask in the chat: its bar just over the box, as chatview has it)
    composer
        .root
        .insert_child_after(&crate::ask_card::reply_bar(), Some(&composer.exhausted));
    transcript_column_queue(&clamp, &composer);
    root.append(&composer.root);
    // the status line
    let bar = crate::composer::StatusBar::new();
    root.append(&bar.root);
    ChatPane {
        root,
        transcript,
        scroller,
        input: composer.view.clone().upcast(),
        send: composer.send.clone(),
        dots: bar.dots.clone(),
        composer,
        bar,
        stick,
        clamp,
    }
}

/// The queued messages drawn in the transcript's column, after it (QueuedTurn: above the box).
fn transcript_column_queue(clamp: &adw::Clamp, composer: &crate::composer::Composer) {
    if let Some(transcript) = clamp.child() {
        let column = column(0);
        clamp.set_child(Some(&column));
        column.append(&transcript);
        column.append(&composer.queue_box);
    }
}

/// The side panel: a switcher over its pages, Processes the one that works (SidePanel).
fn side_panel() -> SidePanel {
    let root = column(0);
    root.add_css_class("side-panel");
    let stack = adw::ViewStack::builder()
        .vexpand(true)
        .hhomogeneous(false)
        .build();
    stack.add_css_class("side-pages");
    let switcher = adw::ViewSwitcher::builder()
        .stack(&stack)
        .policy(adw::ViewSwitcherPolicy::Narrow)
        .margin_top(6)
        .margin_bottom(6)
        .halign(gtk::Align::Center)
        .build();
    let switcher_scroll = gtk::ScrolledWindow::builder()
        .child(&switcher)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_width(true)
        .propagate_natural_height(true)
        .build();
    root.append(&switcher_scroll);
    root.append(&stack);
    let empty = |text: String| {
        gtk::Label::builder()
            .label(text)
            .margin_top(24)
            .margin_bottom(24)
            .css_classes(["dim-label"])
            .build()
    };
    let page_list = |placeholder: String| {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["boxed-list"])
            .build();
        list.set_placeholder(Some(&empty(placeholder)));
        list
    };
    let page_scroll = |child: &gtk::ListBox| {
        child.set_margin_start(10);
        child.set_margin_end(10);
        child.set_margin_top(10);
        child.set_margin_bottom(10);
        child.set_valign(gtk::Align::Start);
        gtk::ScrolledWindow::builder()
            .child(child)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build()
    };
    // (a chat's host's browser, its own Emission: the page's there for every chat, its view a later slice)
    stack
        .add_titled(
            &adw::StatusPage::builder()
                .icon_name("web-browser-symbolic")
                .build(),
            Some("browser"),
            &say("bot_browser.title", &[]),
        )
        .set_icon_name(Some("web-browser-symbolic"));
    let agents = page_list(say("side_panel.no_subagents", &[]));
    stack
        .add_titled(
            &page_scroll(&agents),
            Some("agents"),
            &say("side_panel.subagents", &[]),
        )
        .set_icon_name(Some("system-users-symbolic"));
    let processes = page_list(say("side_panel.no_processes", &[]));
    stack
        .add_titled(
            &page_scroll(&processes),
            Some("processes"),
            &say("side_panel.processes", &[]),
        )
        .set_icon_name(Some("utilities-terminal-symbolic"));
    for (name, title, icon) in [
        (
            "btw",
            say("side_panel.side_questions", &[]),
            "dialog-question-symbolic",
        ),
        (
            "artifacts",
            say("side_panel.artifacts", &[]),
            themed_icon("globe-symbolic", "web-browser-symbolic"),
        ),
        ("files", say("lookup.files", &[]), "folder-symbolic"),
        (
            "git",
            say("git.title", &[]),
            themed_icon("vcs-branch-symbolic", "media-playlist-shuffle-symbolic"),
        ),
        (
            "refs",
            say("side_panel.signal", &[]),
            themed_icon("insert-link-symbolic", "emblem-symbolic-link-symbolic"),
        ),
    ] {
        stack
            .add_titled(
                &adw::StatusPage::builder().icon_name(icon).build(),
                Some(name),
                &title,
            )
            .set_icon_name(Some(icon));
    }
    stack.set_visible_child_name("processes");
    SidePanel {
        root,
        stack,
        processes,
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
pub(crate) fn icons_folder() -> PathBuf {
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
            action(&shell);
        }
    });
}

/// The transcript's buttons, done by the window (Shell), weakly held.
struct ShellActions(std::rc::Weak<Shell>);

impl ShellActions {
    /// The open chat's agent sent something, through its host.
    fn with_chat<T: Send + 'static, F>(
        &self,
        call: impl FnOnce(client_core::connection::Client, String) -> F,
    ) where
        F: std::future::Future<Output = Result<T, Error>> + Send + 'static,
    {
        let Some(shell) = self.0.upgrade() else {
            return;
        };
        let Some(item) = shell.view.borrow().selected_chat.clone() else {
            return;
        };
        let Some(client) = shell.network.client(&item.host) else {
            return;
        };
        let task = tokio::spawn(call(client, item.id));
        shell.finish(task, |_, _| {});
    }

    fn call(&self, id: &str) -> Option<model::ToolCall> {
        self.0.upgrade()?.history.borrow().1.tool(id).cloned()
    }
}

impl Shell {
    /// Where the Glossary looks (refpopovers.RefPalette): the open chat's host (or the one the sidebar's on) and the
    /// folder its names are for.
    pub fn glossary_place(&self) -> (Option<String>, String) {
        let host = self.view.borrow().selected_chat.as_ref().map(|i| i.host.clone()).or_else(|| self.selection_host());
        (host, self.cwd.borrow().to_string_lossy().into_owned())
    }

    /// A Glossary name opened (refpopovers.palette_open): a chat opened, a file or page as its link opens, anything
    /// else said.
    pub fn open_name(self: &Rc<Self>, name: &client_core::glossary::Name) {
        let host = self.glossary_place().0;
        let host_name = self.network.read(|app| {
            host.as_ref()
                .and_then(|h| app.hosts.remotes.get(h))
                .and_then(|r| r.label().map(str::to_owned))
                .unwrap_or_default()
        });
        match name.opens(&host_name) {
            client_core::glossary::Opens::Chat(item) => self.open(item),
            client_core::glossary::Opens::Link(link) => ShellActions(Rc::downgrade(self)).open_link(&link),
            client_core::glossary::Opens::Say(text) => self.chrome.toast(&text),
        }
    }
}

impl Shell {
    /// An ask of the chat's replied to from its box (AskCard's Reply; windowproc.reply_to_ask): the bar over the box
    /// says so, and what's sent next goes to the ask (send_reply), not the chat.
    pub fn reply_to(self: &Rc<Self>, to: Option<client_core::ask_card::Replying>) {
        let focus = to.is_some();
        crate::ask_card::set_replying(to);
        if focus {
            self.chat.composer.view.grab_focus();
        }
    }

    /// What's written sent to the ask being replied to (windowproc.send_reply), if one is and it's for it (not one of
    /// Baude's /commands): put back, and said, if its host won't take it. Whether it took it (send does nothing more).
    pub fn send_reply(self: &Rc<Self>, text: &str) -> bool {
        use client_core::ask_card::{Replying, act};
        let Some(to) = crate::ask_card::replying() else { return false };
        let composer = Rc::clone(&self.chat.composer);
        let kept = composer.state.borrow().atts.clone();
        if !Replying::takes(text, kept.len()) {
            return false;
        }
        let Some(client) = self.network.client(&to.host) else { return false };
        let blocks: Vec<Value> = kept.iter().filter_map(|a| a.block()).collect();
        composer.put("", None);
        composer.state.borrow_mut().atts.clear();
        composer.draw_attachments();
        composer.typed();
        crate::ask_card::set_replying(None);
        let (typed, ask) = (text.trim().to_owned(), to.ask.clone());
        let said = typed.clone();
        let task = tokio::spawn(async move { act::say(&client, &ask, &said, blocks).await });
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(Err(error)) = task.await else { return };
            let Some(shell) = weak.upgrade() else { return };
            let composer = Rc::clone(&shell.chat.composer);
            if shell.draft().is_empty() {
                // (what's been written since is kept)
                composer.put(&typed, None);
            }
            if composer.state.borrow().atts.is_empty() {
                composer.state.borrow_mut().atts = kept;
                composer.draw_attachments();
            }
            shell.failed(error.to_string());
        });
        true
    }

    /// Esc on a revert not sent (windowdrafts.cancel_revert): what it hid shown again and the box as it was before.
    /// False: none pending.
    pub fn cancel_revert(self: &Rc<Self>) -> bool {
        let draft = self.history.borrow_mut().1.cancel_revert();
        let Some(draft) = draft else {
            return false;
        };
        self.chat.composer.put(&draft, None);
        self.refresh_transcript(false);
        true
    }

    /// A send that makes the pending revert (windowproc.on_send, commit_revert): the chat rewound to before its
    /// message by its agent, then sent (sent: what's in the box goes, as a send does; nothing for another's message
    /// sent with the box empty). False: no revert pending that this makes; send as ever.
    pub fn commit_revert(
        self: &Rc<Self>,
        typed: &str,
        attachments: bool,
        sent: impl FnOnce(&Rc<Self>) + 'static,
    ) -> bool {
        let revert = self.history.borrow_mut().1.take_revert(typed, attachments);
        let Some(revert) = revert else {
            return false;
        };
        let item = self.view.borrow().selected_chat.clone();
        let Some(client) = item.as_ref().and_then(|item| self.network.client(&item.host)) else {
            return true;
        };
        let session = item.map(|item| item.id).unwrap_or_default();
        let task = tokio::spawn(async move { act::rewind(&client, &session, &revert.uuid).await });
        self.finish(task, move |shell, _| sent(shell));
        true
    }
}

thread_local! {
    /// The sign-in going on from this window's chat card (letting go of it stops it on the chat's host).
    static SIGNING: RefCell<Option<model::login::Signing>> = const { RefCell::new(None) };
}

impl Actions for ShellActions {
    fn sign_in(&self) {
        let Some(shell) = self.0.upgrade() else { return };
        let Some(item) = shell.view.borrow().selected_chat.clone() else { return };
        let state = shell.history.borrow().1.login().map(|l| l.state.clone());
        if state.as_deref() == Some("signed_in") {
            // (Send again: what the failed turn sent, sent again, unless a turn's going)
            let text = shell.history.borrow().1.retry_text();
            if let Some(text) = text
                && !shell.is_busy()
            {
                shell.history.borrow_mut().1.login_resent();
                self.with_chat(move |client, session| async move { client.send_chat(&session, &text).await });
                shell.refresh_transcript(false);
            }
            return;
        }
        let Some((signing, mut events)) =
            model::login::Signing::start(&shell.network, &item.host, Some(&item.id), Vec::new())
        else {
            return;
        };
        SIGNING.replace(Some(signing));
        shell.history.borrow_mut().1.login_started();
        shell.refresh_transcript(false);
        let weak = Rc::downgrade(&shell);
        glib::spawn_future_local(async move {
            while let Some(event) = events.recv().await {
                let Some(shell) = weak.upgrade() else { return };
                if shell.view.borrow().selected_chat.as_ref() != Some(&item) {
                    continue;
                }
                match event {
                    model::login::Event::Said(line) => {
                        let open = shell.history.borrow_mut().1.login_heard(&line);
                        if let Some(url) = open {
                            // (a host on this machine opens no browser: the page opened from here)
                            gtk::UriLauncher::new(&url).launch(None::<&gtk::Window>, None::<&gio::Cancellable>, |_| {});
                        }
                    }
                    model::login::Event::End { why, code, who } => {
                        SIGNING.take();
                        shell.history.borrow_mut().1.login_ended(why, code, who);
                        if code == Some(0)
                            && let Some(client) = shell.network.client(&item.host)
                        {
                            // (the chat's claude started again on the new sign-in)
                            let session = item.id.clone();
                            let task = tokio::spawn(async move { model::login::restart(&client, &session).await });
                            shell.finish(task, |_, _| {});
                        }
                        shell.refresh_transcript(false);
                        return;
                    }
                }
                shell.refresh_transcript(false);
            }
        });
    }

    fn login_code(&self, code: &str) {
        let Some(shell) = self.0.upgrade() else { return };
        if SIGNING.with_borrow(|s| s.as_ref().is_some_and(|s| s.paste(code))) {
            shell.history.borrow_mut().1.login_checking();
            shell.refresh_transcript(false);
        }
    }

    fn login_cancel(&self) {
        let Some(shell) = self.0.upgrade() else { return };
        if SIGNING.take().is_some() {
            shell.history.borrow_mut().1.login_ended(None, Some(-15), None);
            shell.refresh_transcript(false);
        }
    }

    fn ask(&self, host: &str, ask: &str, act: client_core::ask_card::Act) {
        let Some(shell) = self.0.upgrade() else { return };
        let (network, host, ask) = (shell.network.clone(), host.to_owned(), ask.to_owned());
        let task = tokio::spawn(async move { client_core::ask_card::run(&network, &host, &ask, act).await });
        let weak = Rc::downgrade(&shell);
        glib::spawn_future_local(async move {
            // (its host's refusal said, as the Inbox says it: a toast)
            if let Ok(Err(why)) = task.await
                && let Some(shell) = weak.upgrade()
            {
                shell.chrome.toast(&why);
            }
        });
    }

    fn reply(&self, to: client_core::ask_card::Replying) {
        if let Some(shell) = self.0.upgrade() {
            shell.reply_to(Some(to));
        }
    }

    fn open_ask(&self, host: &str, ask: &str) {
        if let Some(shell) = self.0.upgrade() {
            shell.view.borrow_mut().open_ask(HostItem { host: host.to_owned(), id: ask.to_owned() });
            shell.refresh();
        }
    }

    fn bots(&self) -> Vec<client_core::ask_card::Bot> {
        self.0
            .upgrade()
            .map(|shell| shell.network.read(client_core::ask_card::bots))
            .unwrap_or_default()
    }

    fn ask_picture(
        &self,
        host: &str,
        ask: &str,
        media: &client_core::ask_card::Media,
        then: Box<dyn FnOnce(Option<std::sync::Arc<[u8]>>)>,
    ) {
        match self.0.upgrade() {
            Some(shell) => crate::ask_media::fetch(&shell, host, ask, media, then),
            None => then(None),
        }
    }

    fn open_chat(&self, item: &HostItem) {
        if let Some(shell) = self.0.upgrade() {
            shell.open(item.clone());
        }
    }

    fn toast(&self, text: &str) {
        if let Some(shell) = self.0.upgrade() {
            shell.chrome.toast(text);
        }
    }

    /// A message reverted, tentatively (windowdrafts.revert_to): it and all after it hidden, what it said put in the
    /// box (another's: the box left as it is), Esc puts them back (cancel_revert), sending makes it (commit_revert).
    fn revert(&self, uuid: &str) {
        let Some(shell) = self.0.upgrade() else {
            return;
        };
        let draft = shell.draft();
        let put = shell.history.borrow_mut().1.revert_to(uuid, draft);
        let Some(put) = put else {
            return;
        };
        if let Some(text) = put {
            let end = text.len();
            shell.chat.composer.put(&text, Some((end, end)));
        }
        shell.chat.composer.view.grab_focus();
        shell.chat.stick.set(true);
        shell.refresh_transcript(false);
    }

    /// Every chat's messages can be reverted, but not one only read here (windowdrafts.can_revert).
    fn can_revert(&self) -> bool {
        self.0
            .upgrade()
            .is_some_and(|shell| shell.view.borrow().selected_chat.is_some())
    }

    /// A link clicked (markdownview.on_link): a web page, pull request, issue or artifact in the browser, a file with
    /// the app that opens it.
    fn open_link(&self, link: &Link) {
        let Some(shell) = self.0.upgrade() else {
            return;
        };
        let window = shell.window.clone();
        match link {
            Link::Web(url)
            | Link::Artifact(url)
            | Link::Pr { url, .. }
            | Link::Issue { url, .. } => {
                gtk::UriLauncher::new(url).launch(Some(&window), gio::Cancellable::NONE, |_| {});
            }
            Link::File { path, line } if crate::code_view::open_file(&shell, path, *line) => {}
            Link::File { path, .. } => {
                gtk::FileLauncher::new(Some(&gio::File::for_path(path))).launch(
                    Some(&window),
                    gio::Cancellable::NONE,
                    |_| {},
                );
            }
            Link::Git { .. } => {}
        }
    }

    fn allow(&self, tool_id: &str, answer: &str) {
        let Some(call) = self.call(tool_id) else {
            return;
        };
        let Some(rid) = call.asking.clone() else {
            return;
        };
        let response = act::permission(answer, &call.input);
        let tool = (answer == "always").then(|| call.name.clone());
        self.with_chat(move |client, session| async move {
            if let Some(tool) = tool {
                act::always_allow(&client, &session, &tool).await?;
            }
            act::respond(&client, &session, &rid, response).await
        });
    }

    fn answer(&self, tool_id: &str, answers: &Value) {
        let Some(call) = self.call(tool_id) else {
            return;
        };
        let Some(rid) = call.asking.clone() else {
            return;
        };
        let response = act::answers(&call.input, answers);
        self.with_chat(move |client, session| async move {
            act::respond(&client, &session, &rid, response).await
        });
    }

    fn background(&self, tool_id: &str) {
        let id = tool_id.to_owned();
        self.with_chat(move |client, session| async move {
            act::background(&client, &session, &id).await
        });
    }

    fn continue_turn(&self) {
        let message = say("cut_short.message", &[]);
        self.with_chat(
            move |client, session| async move { client.send_chat(&session, &message).await },
        );
    }

    fn view_images(&self, pictures: Vec<Picture>, at: usize, from: &gtk::Widget) {
        let Some(shell) = self.0.upgrade() else {
            return;
        };
        crate::lightbox::open(&shell.window, pictures, at, Some(from));
    }
}
