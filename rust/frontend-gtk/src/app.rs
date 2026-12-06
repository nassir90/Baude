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
    chat::{ChatAsked, ChatOptions, ChatSetting, context_count, effort_label, permission_modes},
    connection::Error,
    copy::say,
    desktop,
    models::{ModelChoice, ModelChoices},
    network::{Network, NetworkOptions},
    state::{HostItem, LinkState, SettingsFile, ViewState},
    transcript::{self as model, History, Link, Picture, act},
    wire::types::{Session, SessionState},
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
    open: bool,
    /// Built, connected and listed, never shown: what it found said on stdout, then it quits.
    check: bool,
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
                Some("--open") => launch.open = true,
                Some("--dark") => launch.dark = true,
                Some("--check") => launch.check = true,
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
                if let Some(path) = launch.snapshot.clone() {
                    shell.capture(app, path, launch.scroll, Rc::clone(&result));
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
    style: Style,
    pub cwd: RefCell<PathBuf>,
    options: RefCell<ChatOptions>,
    /// settings.json, watched: what another app (or this) changes in it is taken as it's written.
    settings: SettingsFile,
    /// What each chat's agent was asked as it was opened (its models, effort, context), by chat.
    asked: RefCell<std::collections::HashMap<HostItem, ChatAsked>>,
    initial_session: RefCell<Option<String>>,
    pending: Cell<bool>,
    was_busy: Cell<bool>,
    drafts: RefCell<BTreeMap<Option<HostItem>, String>>,
    /// The open chat's transcript as it's been taken in (History::update), and the chat it's of.
    history: RefCell<(Option<HostItem>, History)>,
    /// The transcript drawn, and what's been opened in it (a card's toggles, a group), kept as it's drawn again.
    transcript_view: Rc<TranscriptView>,
    opened: Rc<RefCell<HashSet<String>>>,
    /// Everything in the transcript drawn open (--open).
    open_all: bool,
    /// What each part of the window was last drawn from, so a change elsewhere doesn't redraw it.
    drawn: RefCell<BTreeMap<&'static str, u64>>,
    note: RefCell<String>,
    /// A model of another program picked mid-turn, taken once the turn's over (move_after_turn).
    pending_model: RefCell<Option<String>>,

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
        let menu = gio::Menu::new();
        let look = gio::Menu::new();
        look.append(Some("Open theme package…"), Some("win.theme"));
        look.append(Some("Default theme"), Some("win.default-theme"));
        menu.append_section(None, &look);
        let scheme = gio::Menu::new();
        scheme.append(Some("Light"), Some("win.scheme::light"));
        scheme.append(Some("Dark"), Some("win.scheme::dark"));
        scheme.append(Some("Follow system"), Some("win.scheme::system"));
        menu.append_section(None, &scheme);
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
            initial_session: RefCell::new(launch.session.clone()),
            pending: Cell::new(false),
            was_busy: Cell::new(false),
            drafts: RefCell::default(),
            history: RefCell::default(),
            transcript_view: TranscriptView::new(chat.transcript.clone(), chat.scroller.clone(), Rc::clone(&chat.stick)),
            opened: Rc::default(),
            open_all: launch.open,
            drawn: RefCell::default(),
            note: RefCell::default(),
            pending_model: RefCell::default(),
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
        clicked(&shell.chat.tasks, &shell, |shell| {
            shell.panel_btn.set_active(true);
            shell.panel.stack.set_visible_child_name("processes");
        });
        clicked(&shell.chat.send, &shell, |shell| {
            if shell.is_busy() {
                shell.control(ChatSetting::Interrupt);
            } else {
                shell.send();
            }
        });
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
                gdk::Key::Return | gdk::Key::KP_Enter if shell.chat.input.has_focus() => {
                    shell.send()
                }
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
        for action in [theme, default_theme, scheme] {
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
        self.refresh_processes();
        crate::chat_chrome::refresh(self);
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

    fn refresh_header(self: &Rc<Self>) {
        use client_core::model_menus::{EffortMenu, HostModels, ModeMenu, ModelMenu};
        let item = self.view.borrow().selected_chat.clone();
        let host = self.selection_host();
        let options = self.options.borrow().clone();
        let asked = item
            .as_ref()
            .and_then(|item| self.asked.borrow().get(item).cloned());
        let (title, said, models) = self.network.read(|app| {
            let title = item
                .as_ref()
                .and_then(|item| app.session(item))
                .map(desktop::chat_title);
            let said = asked
                .zip(item.as_ref())
                .map(|(asked, item)| asked.read(app, item))
                .unwrap_or_default();
            let models = host
                .as_deref()
                .map(|host| HostModels::read(app, host))
                .unwrap_or_default();
            (title, said, models)
        });
        let pending = self.pending_model.borrow().clone();
        let menu = ModelMenu::build(&models.input(&said.models, options.model.as_deref(), pending.as_deref()));
        let value = menu
            .pick
            .clone()
            .or_else(|| options.model.clone())
            .unwrap_or_else(|| "default".into());
        let name = menu.picked().map(|row| row.name.clone()).unwrap_or_default();
        let info = menu.picked_info().cloned();
        let effort = options.effort.clone().or_else(|| said.effort.clone());
        let efforts = EffortMenu::new(info.as_ref(), effort.as_deref(), &name, &value);
        let mode = options
            .mode
            .clone()
            .or_else(|| said.mode.clone())
            .unwrap_or_else(|| "default".into());
        let modes = ModeMenu::new(&value, Some(&mode), models.takes_modes);
        let fast = ModelChoices::new(&said.models)
            .shown(Some(&value))
            .is_some_and(|s| s.fast)
            .then_some(options.fast);
        if !self.changed(
            "header",
            (&title, format!("{menu:?}{efforts:?}{modes:?}"), fast),
        ) {
            return;
        }
        let title = title.unwrap_or_else(|| say("sidebar.new_session", &[]));
        self.title.set_text(&title);
        self.window.set_title(Some(&title));
        self.controls.update(menu, efforts, modes, fast);
    }

    /// What the header's pickers pick, done (on_model_changed, on_effort_changed, the mode and Fast): the chat told,
    /// a quiet note where the Python app leaves one; a model of another program mid-turn waits for the turn's end.
    fn connect_controls(self: &Rc<Self>) {
        use crate::composer::Pick;
        use client_core::model_menus::{ModelChange, effort_note, mode_note, model_change, model_name};
        let weak = Rc::downgrade(self);
        self.controls.on_pick(move |pick| {
            let Some(shell) = weak.upgrade() else { return };
            match pick {
                Pick::Model(value) | Pick::Provider(value) => {
                    let was = shell.options.borrow().model.clone();
                    let busy = shell.is_busy();
                    let listed = shell.listed_models();
                    match model_change(was.as_deref(), &value, busy, false) {
                        ModelChange::Same => {}
                        ModelChange::AfterTurn => {
                            *shell.pending_model.borrow_mut() = Some(value);
                        }
                        change => {
                            let note = client_core::model_menus::model_note(
                                &model_name(&value, &listed),
                                change == ModelChange::NewConversation,
                            );
                            shell.control(ChatSetting::Model(value));
                            shell.app_note(&note);
                        }
                    }
                }
                Pick::Effort(level) => {
                    shell.control(ChatSetting::Effort(level.clone()));
                    shell.app_note(&effort_note(&level));
                }
                Pick::Mode(mode) => {
                    let label = client_core::chat::permission_modes(shell.options.borrow().model.as_deref())
                        .into_iter()
                        .find(|(v, _)| *v == mode)
                        .map_or_else(|| mode.clone(), |(_, l)| l);
                    shell.control(ChatSetting::Mode(mode));
                    shell.app_note(&mode_note(&label));
                }
                Pick::Fast(on) => shell.control(ChatSetting::Fast(on)),
            }
            shell.refresh_header();
        });
    }

    /// The models the chat's claude listed (for names).
    fn listed_models(&self) -> Vec<Value> {
        let item = self.view.borrow().selected_chat.clone();
        let asked = item.as_ref().and_then(|item| self.asked.borrow().get(item).cloned());
        self.network.read(|app| {
            asked
                .zip(item.as_ref())
                .map(|(asked, item)| asked.read(app, item).models)
                .unwrap_or_default()
        })
    }

    /// A quiet line the app adds to the open chat (a model, effort or mode taken; a resume), kept in its history.
    pub fn app_note(self: &Rc<Self>, text: &str) {
        self.history.borrow_mut().1.app_note(text);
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
            let chat = item.as_ref().and_then(|item| app.session(item)).cloned();
            let mut history = self.history.borrow_mut();
            if history.0 != item || found.is_none() {
                *history = (item.clone(), History::default());
            }
            if let Some(found) = found {
                history.1.update(found);
            }
            (
                found.is_some(),
                key,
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
        let asked = {
            let mut history = self.history.borrow_mut();
            let asked = history.1.set_asks(&asks);
            if found && !chat.as_ref().is_some_and(busy) {
                history.1.settle();
            }
            asked
        };
        if !self.changed("transcript", (&item, key, asked)) && !reset {
            return;
        }
        if reset {
            self.opened.borrow_mut().clear();
        }
        let history = self.history.borrow().1.clone();
        self.chat.cost.set_text(&say(
            "status_bar.cost",
            &[("cost", format!("{:.4}", history.cost.unwrap_or(0.0)).into())],
        ));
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
        let context = usage.as_ref().and_then(context_count);
        let path = chat
            .as_ref()
            .and_then(|chat| chat.cwd.clone().flatten())
            .unwrap_or(cwd);
        let commands = chat
            .as_ref()
            .and_then(|chat| chat.commands.as_ref().map(Vec::len))
            .unwrap_or(0);
        let state = (
            busy,
            &path,
            &name,
            &home,
            mine,
            context.as_ref().map(|(c, f)| (c, f.to_bits())),
            commands,
            self.pending.get(),
        );
        if !self.changed("status", state) {
            return;
        }
        if self.was_busy.replace(busy) && !busy {
            self.ask_usage(); // (a turn's over: what it's used now, windowproc.refresh_context)
        }
        self.chat.host.set_text(&if mine || name.is_none() {
            say("senders.local", &[])
        } else {
            name.unwrap_or_default()
        });
        self.chat
            .status
            .set_text(&desktop::pretty_path(&path, home.as_deref()));
        self.chat.dots.set_visible(busy);
        self.chat.dots.set_text("•••");
        set_send_button(&self.chat.send, busy);
        self.chat
            .send
            .set_sensitive(busy || (!self.pending.get() && host.is_some()));
        let (count, fill) = context.unwrap_or_else(|| (say("context_usage.nothing", &[]), 0.0));
        self.chat.context_count.set_text(&count);
        self.chat.context_bar.set_value(fill);
        self.chat.tasks.set_visible(commands > 0);
        self.chat
            .tasks_label
            .set_text(&format!("{commands} running"));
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

    fn draft(&self) -> String {
        let buffer = self.chat.input.buffer();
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
        self.view.borrow_mut().selected_chat = None;
        *self.options.borrow_mut() = ChatOptions::new_chat();
        *self.cwd.borrow_mut() = cwd;
        self.chat.input.buffer().set_text(
            self.drafts
                .borrow()
                .get(&None)
                .map(String::as_str)
                .unwrap_or(""),
        );
        self.show_main("chat");
        self.refresh_transcript(true);
        crate::chat_chrome::chat_opened(self);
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
        let chat = self.network.read(|app| app.session(&item).cloned());
        *self.options.borrow_mut() = chat
            .as_ref()
            .map(ChatOptions::from_session)
            .unwrap_or_default();
        if let Some(cwd) = chat.and_then(|chat| chat.cwd.flatten()) {
            *self.cwd.borrow_mut() = cwd.into();
        }
        self.view.borrow_mut().open_chat(item.clone());
        self.chat.input.buffer().set_text(
            self.drafts
                .borrow()
                .get(&Some(item))
                .map(String::as_str)
                .unwrap_or(""),
        );
        self.show_main("chat");
        self.refresh_transcript(true);
        self.redraw("sidebar");
        crate::chat_chrome::chat_opened(self);
        self.refresh();
    }

    fn fetch(self: &Rc<Self>, item: HostItem, attach: bool) {
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let id = item.id.clone();
        let task = tokio::spawn(async move {
            if attach {
                // (this window answers what the chat asks)
                client.attach_chat(&id, true).await?;
                ChatAsked::ask(&client, &id).await.map(Some)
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
                Ok(Err(error)) => {
                    crate::chat_chrome::attach_failed(&shell, &item, &error.to_string())
                }
                Err(error) => shell.failed(error.to_string()),
            }
        });
    }

    fn is_busy(&self) -> bool {
        let item = self.view.borrow().selected_chat.clone();
        item.is_some_and(|item| {
            self.network
                .read(|app| app.session(&item).is_some_and(busy))
        })
    }

    fn send(self: &Rc<Self>) {
        let text = self.draft();
        if text.trim().is_empty() || self.pending.get() {
            return;
        }
        let source = self.view.borrow().selected_chat.clone();
        let Some(host) = self.selection_host() else {
            return;
        };
        let Some(client) = self.network.client(&host) else {
            return;
        };
        let mine = self.here().as_deref() == Some(host.as_str());
        let cwd = if mine {
            self.cwd.borrow().to_string_lossy().into_owned()
        } else {
            self.network
                .read(|app| app.hosts.remotes.get(&host)?.info.as_ref()?.home.clone())
                .unwrap_or_else(|| "~".into())
        };
        let options = self.options.borrow().clone();
        let origin = source.clone();
        let message = text.clone();
        let target = host.clone();
        self.pending.set(true);
        self.refresh_status();
        let task = tokio::spawn(async move {
            if let Some(item) = origin {
                client.send_chat(&item.id, &message).await?;
                Ok(None)
            } else {
                let session = client.start_chat(Some(&cwd), &options, &message).await?;
                Ok(Some((target, session)))
            }
        });
        self.finish(task, move |shell, result: Option<(String, Session)>| {
            shell.pending.set(false);
            if shell.drafts.borrow().get(&source) == Some(&text) {
                shell.drafts.borrow_mut().remove(&source);
            }
            let still_here = shell.view.borrow().selected_chat == source;
            let newer = (still_here && shell.draft() != text).then(|| shell.draft());
            if still_here && newer.is_none() {
                shell.chat.input.buffer().set_text("");
            }
            if let Some((host, session)) = result {
                let item = HostItem {
                    id: session.id.clone(),
                    host,
                };
                if still_here {
                    shell.select(item.clone());
                    if let Some(newer) = newer {
                        shell.chat.input.buffer().set_text(&newer);
                    }
                    shell.fetch(item, true);
                }
            }
            shell.refresh();
        });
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
                && (!shell.window.is_mapped() || waiting_for_chat || !settled || revision == 0)
            {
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

fn busy(chat: &Session) -> bool {
    matches!(
        chat.state,
        Some(SessionState::Working | SessionState::Waiting)
    )
}


/// The chat's column: its conversation in a clamp, its box, its status line (ChatView.build).
fn chat_pane() -> ChatPane {
    #[allow(non_snake_case)]
    let (COMPOSER_BUTTON, COMPOSER_INSET) = (px("composer.button"), px("composer.inset"));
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

impl Actions for ShellActions {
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
