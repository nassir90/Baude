use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    process::ExitCode,
    rc::Rc,
    time::Duration,
};

use client_core::{
    connection::{Client, DesktopEvent, DesktopSubscription, Endpoint, Error, Identity},
    desktop::{self, ChatOptions, ChatPart, ChatTranscript},
    state::{AppState, HostItem, LinkState, ViewState},
    wire::types::{Info, Session, SessionState},
};
use gtk::{gdk, gio, glib};
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};
use serde_json::{Value, json};

use crate::{chat::*, style::Style};

#[derive(Default)]
struct Launch {
    socket: Option<PathBuf>,
    cwd: Option<PathBuf>,
    theme: Option<PathBuf>,
    session: Option<String>,
    snapshot: Option<PathBuf>,
    size: Option<(i32, i32)>,
    panel: bool,
    dark: bool,
    read_back: bool,
}

impl Launch {
    fn parse() -> Result<Self, String> {
        let mut launch = Self::default();
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            let mut value = || args.next().ok_or_else(|| format!("{} requires a value", arg.to_string_lossy()));
            match arg.to_str() {
                Some("--socket") => launch.socket = Some(value()?.into()),
                Some("--cwd") => launch.cwd = Some(value()?.into()),
                Some("--theme") => launch.theme = Some(value()?.into()),
                Some("--session") => launch.session = Some(value()?.to_string_lossy().into_owned()),
                Some("--snapshot") => launch.snapshot = Some(value()?.into()),
                Some("--size") => {
                    let dimensions = value()?;
                    launch.size = dimensions.to_str().and_then(|size| {
                        let (width, height) = size.split_once('x')?;
                        Some((width.parse().ok()?, height.parse().ok()?))
                    }).filter(|(width, height)| *width > 0 && *height > 0);
                    if launch.size.is_none() {
                        return Err("Use --size WIDTHxHEIGHT".into());
                    }
                }
                Some("--panel") => launch.panel = true,
                Some("--dark") => launch.dark = true,
                Some("--read-back") => launch.read_back = true,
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
    let app = adw::Application::builder()
        .application_id("ie.mpts.Baude.Gtk")
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    let result = Rc::new(Cell::new(ExitCode::SUCCESS));
    app.connect_activate({
        let result = Rc::clone(&result);
        move |app| match Shell::new(app, &launch) {
            Ok(shell) => {
                shell.connect(&launch);
                shell.window.present();
                if let Some(path) = launch.snapshot.clone() {
                    shell.capture(app, path, launch.read_back, Rc::clone(&result));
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

struct Shell {
    window: adw::ApplicationWindow,
    runtime: tokio::runtime::Runtime,
    app: RefCell<AppState>,
    view: RefCell<ViewState>,
    clients: RefCell<BTreeMap<String, Client>>,
    local: RefCell<Option<String>>,
    connection_note: RefCell<String>,
    operation_note: RefCell<String>,
    options: RefCell<ChatOptions>,
    initial_session: RefCell<Option<String>>,
    cwd: RefCell<PathBuf>,
    default_cwd: PathBuf,
    pending: Cell<bool>,
    ready: Cell<bool>,
    drafts: RefCell<BTreeMap<Option<HostItem>, String>>,
    parts: RefCell<Vec<ChatPart>>,
    style: Style,

    title: gtk::Label,
    controls: gtk::Box,
    health: gtk::MenuButton,
    health_detail: gtk::Label,
    sidebar: gtk::Box,
    sidebar_list: gtk::ListBox,
    host_filter: gtk::MenuButton,
    group_filter: gtk::MenuButton,
    new_host: gtk::MenuButton,
    target_host: RefCell<Option<String>>,
    center: gtk::Stack,
    inbox: gtk::Box,
    transcript: gtk::Box,
    transcript_scroll: gtk::ScrolledWindow,
    input: gtk::TextView,
    send: gtk::Button,
    status: gtk::Label,
    status_host: gtk::Label,
    cost: gtk::Label,
    context: gtk::Label,
    working: gtk::Spinner,
    panel: gtk::Box,
    panel_stack: adw::ViewStack,
    processes: gtk::ListBox,
    process_indicator: gtk::Button,
}

impl Shell {
    fn new(app: &adw::Application, launch: &Launch) -> Result<Rc<Self>, Box<dyn std::error::Error>> {
        let runtime = tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build()?;
        let style = Style::new(launch.theme.as_deref(), launch.dark)?;
        let (width, height) = launch.size.unwrap_or((1150, 800));
        let window = adw::ApplicationWindow::builder()
            .application(app).title("Baude").default_width(width).default_height(height).build();
        let root = column(0);
        root.add_css_class("baude-frame");
        let header = adw::HeaderBar::new();
        let sidebar_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-symbolic").tooltip_text("Sessions sidebar (Ctrl+B)").active(true).build();
        let panel_toggle = gtk::ToggleButton::builder()
            .icon_name("sidebar-show-right-symbolic").tooltip_text("Side panel (Ctrl+Alt+B)").active(launch.panel).build();
        let health_detail = paragraph("");
        health_detail.set_max_width_chars(40);
        margins(&health_detail, 8, 8);
        let health_popup = gtk::Popover::builder().child(&health_detail).build();
        let health = gtk::MenuButton::builder().icon_name("network-offline-symbolic")
            .tooltip_text("Baude health").popover(&health_popup).css_classes(["flat", "health-light"]).build();
        let title = line("");
        title.add_css_class("title");
        title.add_css_class("baude-title");
        header.set_title_widget(Some(&title));
        header.pack_start(&sidebar_toggle);
        header.pack_start(&health);

        let menu = gtk::MenuButton::builder().icon_name("open-menu-symbolic").tooltip_text("Main menu").build();
        let menu_items = column(3);
        let light = gtk::Button::with_label("Light");
        let dark = gtk::Button::with_label("Dark");
        let system = gtk::Button::with_label("Follow system");
        let theme = gtk::Button::with_label("Open theme package…");
        let default_theme = gtk::Button::with_label("Default theme");
        for button in [&theme, &default_theme, &light, &dark, &system] {
            button.add_css_class("flat");
            menu_items.append(button);
        }
        menu.set_popover(Some(&gtk::Popover::builder().child(&menu_items).build()));
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        header.pack_end(&menu);
        header.pack_end(&panel_toggle);
        header.pack_end(&controls);
        root.append(&header);

        let middle = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        middle.set_vexpand(true);
        root.append(&middle);
        let sidebar = column(0);
        sidebar.set_width_request(250);
        sidebar.add_css_class("session-sidebar");
        sidebar.add_css_class("baude-sidebar");
        let top = column(4);
        margins(&top, 8, 6);
        top.add_css_class("sidebar-top");
        let new_row = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let new = side_action("document-new-symbolic", "New session");
        new.set_hexpand(true);
        new.set_tooltip_text(Some("New session (Ctrl+N)"));
        new_row.append(&new);
        let new_host = gtk::MenuButton::builder().label("Local").tooltip_text("Host for new sessions")
            .css_classes(["flat", "new-host"]).build();
        new_row.append(&new_host);
        top.append(&new_row);
        let folder = side_action("folder-open-symbolic", "Open folder");
        let inbox_button = side_action("mail-unread-symbolic", "Inbox");
        let meta = side_action("system-search-symbolic", "Meta");
        let shared = side_action("text-x-generic-symbolic", "Shared");
        for button in [&folder, &inbox_button, &meta, &shared] {
            top.append(button);
        }
        let search = gtk::SearchEntry::builder().placeholder_text("Search chats").margin_top(6).build();
        top.append(&search);
        let filters = gtk::Box::new(gtk::Orientation::Horizontal, 2);
        let host_filter = gtk::MenuButton::builder().label("Hosts").tooltip_text("Filter by host").css_classes(["flat", "filter-button"]).build();
        let group_filter = gtk::MenuButton::builder().label("Groups").tooltip_text("Filter by group").css_classes(["flat", "filter-button"]).build();
        filters.append(&host_filter);
        filters.append(&group_filter);
        top.append(&filters);
        sidebar.append(&top);
        let sidebar_list = gtk::ListBox::new();
        sidebar_list.add_css_class("navigation-sidebar");
        let sidebar_scroll = scrolled(&sidebar_list);
        sidebar.append(&sidebar_scroll);
        middle.append(&sidebar);

        let center = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        let main = column(0);
        let transcript = column(10);
        transcript.add_css_class("zoomable");
        margins(&transcript, 20, 14);
        let clamp = adw::Clamp::builder().maximum_size(880).tightening_threshold(650).child(&transcript).build();
        let transcript_scroll = scrolled(&clamp);
        transcript_scroll.add_css_class("chat-scroll");
        main.append(&transcript_scroll);

        let input = gtk::TextView::builder().wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(10).bottom_margin(10).left_margin(10).right_margin(44)
            .accepts_tab(false).build();
        let input_scroll = gtk::ScrolledWindow::builder().min_content_height(40).max_content_height(220)
            .propagate_natural_height(true).hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Automatic).child(&input).build();
        let composer = gtk::Overlay::builder().child(&input_scroll).overflow(gtk::Overflow::Hidden)
            .css_classes(["card", "composer-box"]).build();
        let actions = gtk::Box::builder().halign(gtk::Align::End).valign(gtk::Align::End)
            .margin_end(6).margin_bottom(6).css_classes(["composer-actions"]).build();
        let send = gtk::Button::builder().icon_name("go-up-symbolic")
            .tooltip_text("Send (Ctrl+Enter)\nNew line: Enter").css_classes(["composer-send", "suggested-action"]).build();
        actions.append(&send);
        composer.add_overlay(&actions);
        margins(&composer, 12, 6);
        main.append(&composer);

        let statusbar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        statusbar.add_css_class("statusbar");
        let working = gtk::Spinner::new();
        working.set_visible(false);
        let status_host = label("");
        status_host.add_css_class("host-tag");
        let status = line("");
        status.set_hexpand(true);
        let cost = label("");
        let context = label("");
        let process_indicator = icon("utilities-terminal-symbolic", "Background processes");
        for widget in [
            working.clone().upcast::<gtk::Widget>(), status_host.clone().upcast(), status.clone().upcast(),
            process_indicator.clone().upcast(), cost.clone().upcast(), context.clone().upcast(),
        ] {
            statusbar.append(&widget);
        }
        main.append(&statusbar);
        center.add_named(&main, Some("chat"));
        let inbox = column(8);
        margins(&inbox, 16, 12);
        center.add_named(&scrolled(&inbox), Some("inbox"));
        center.add_named(&adw::StatusPage::builder().title("Meta").icon_name("system-search-symbolic").build(), Some("meta"));
        center.add_named(&adw::StatusPage::builder().title("Shared").icon_name("text-x-generic-symbolic").build(), Some("shared"));
        center.add_css_class("baude-inside");
        middle.append(&center);

        let panel = column(0);
        panel.set_width_request(310);
        panel.set_visible(launch.panel);
        panel.add_css_class("side-panel");
        let panel_stack = adw::ViewStack::builder().vexpand(true).hhomogeneous(false).build();
        panel_stack.add_css_class("side-pages");
        let switcher = adw::ViewSwitcher::builder().stack(&panel_stack).policy(adw::ViewSwitcherPolicy::Narrow)
            .margin_top(6).margin_bottom(6).build();
        let switcher_scroll = gtk::ScrolledWindow::builder().child(&switcher)
            .hscrollbar_policy(gtk::PolicyType::Automatic).vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true).build();
        panel.append(&switcher_scroll);
        panel.append(&panel_stack);
        let processes = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).css_classes(["boxed-list"]).build();
        margins(&processes, 10, 4);
        let no_processes = label("No background processes");
        no_processes.set_halign(gtk::Align::Center);
        no_processes.add_css_class("dim-label");
        margins(&no_processes, 10, 14);
        processes.set_placeholder(Some(&no_processes));
        panel_stack.add_titled_with_icon(&scrolled(&processes), Some("processes"), "Processes", "utilities-terminal-symbolic");
        for (key, title, icon) in [
            ("subagents", "Subagents", "system-users-symbolic"),
            ("questions", "Side questions", "dialog-question-symbolic"),
            ("artifacts", "Artifacts", "package-x-generic-symbolic"),
            ("files", "Files", "folder-symbolic"),
            ("git", "Git", "vcs-normal-symbolic"),
            ("signal", "Signal", "insert-link-symbolic"),
        ] {
            panel_stack.add_titled_with_icon(&gtk::Box::default(), Some(key), title, icon);
        }
        panel_stack.set_visible_child_name("processes");
        middle.append(&panel);
        window.set_content(Some(&root));

        let default_cwd = launch.cwd.clone().unwrap_or(std::env::current_dir()?);
        let shell = Rc::new(Self {
            window, runtime, style, title, controls, health, health_detail, sidebar, sidebar_list, host_filter, group_filter,
            new_host, center, inbox, transcript, transcript_scroll, input, send, status, status_host, cost, context,
            working, panel, panel_stack, processes, process_indicator,
            app: RefCell::new(AppState::default()),
            view: RefCell::new(ViewState { side_panel_open: launch.panel, ..ViewState::default() }),
            clients: RefCell::default(), local: RefCell::default(), target_host: RefCell::default(),
            connection_note: RefCell::new("Connecting to the Baude host process…".into()),
            operation_note: RefCell::default(), options: RefCell::default(),
            initial_session: RefCell::new(launch.session.clone()), cwd: RefCell::new(default_cwd.clone()),
            default_cwd, pending: Cell::new(false), ready: Cell::new(false), drafts: RefCell::default(), parts: RefCell::default(),
        });
        let owner = RefCell::new(Some(Rc::clone(&shell)));
        shell.window.connect_close_request(move |_| { owner.borrow_mut().take(); glib::Propagation::Proceed });
        bind(&sidebar_toggle, &shell, |shell, toggle| shell.sidebar.set_visible(toggle.is_active()));
        bind(&panel_toggle, &shell, |shell, toggle| {
            shell.panel.set_visible(toggle.is_active());
            shell.view.borrow_mut().side_panel_open = toggle.is_active();
        });
        clicked(&shell.process_indicator, &shell, move |shell| {
            panel_toggle.set_active(true);
            shell.panel_stack.set_visible_child_name("processes");
        });
        clicked(&new, &shell, |shell| shell.new_chat(shell.default_cwd.clone()));
        clicked(&folder, &shell, |shell| shell.choose_folder());
        for (button, page) in [(inbox_button, "inbox"), (meta, "meta"), (shared, "shared")] {
            clicked(&button, &shell, move |shell| shell.center.set_visible_child_name(page));
        }
        clicked(&light, &shell, |_| Style::scheme(adw::ColorScheme::ForceLight));
        clicked(&dark, &shell, |_| Style::scheme(adw::ColorScheme::ForceDark));
        clicked(&system, &shell, |_| Style::scheme(adw::ColorScheme::Default));
        clicked(&theme, &shell, |shell| shell.choose_theme());
        clicked(&default_theme, &shell, |shell| {
            if let Err(error) = shell.style.load(None) {
                shell.note(error.to_string());
            }
        });
        clicked(&shell.send, &shell, |shell| {
            if shell.is_busy() {
                shell.control(json!({"subtype":"interrupt"}));
            } else {
                shell.send();
            }
        });
        let keys = gtk::EventControllerKey::new();
        let weak = Rc::downgrade(&shell);
        keys.connect_key_pressed(move |_, key, _, state| {
            let command = state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
            if command && let Some(shell) = weak.upgrade() {
                let handled = match key {
                    gdk::Key::Return | gdk::Key::KP_Enter if shell.input.has_focus() => { shell.send(); true }
                    gdk::Key::n => { shell.new_chat(shell.default_cwd.clone()); true }
                    gdk::Key::b if state.contains(gdk::ModifierType::ALT_MASK) => {
                        shell.panel.set_visible(!shell.panel.is_visible()); true
                    }
                    gdk::Key::b => { sidebar_toggle.set_active(!sidebar_toggle.is_active()); true }
                    _ => false,
                };
                if handled {
                    return glib::Propagation::Stop;
                }
            }
            glib::Propagation::Proceed
        });
        shell.window.add_controller(keys);
        search.connect_search_changed({
            let shell = Rc::downgrade(&shell);
            move |search| if let Some(shell) = shell.upgrade() {
                shell.view.borrow_mut().sidebar_query = search.text().into();
                shell.refresh_sidebar();
            }
        });
        shell.refresh_all();
        Ok(shell)
    }

    fn connect(self: &Rc<Self>, launch: &Launch) {
        let endpoint = launch.socket.clone().map(Endpoint::Unix).unwrap_or(Endpoint::Local);
        self.subscribe(endpoint, true);
    }

    fn subscribe(self: &Rc<Self>, endpoint: Endpoint, own: bool) {
        let mut subscription = {
            let _guard = self.runtime.enter();
            DesktopSubscription::spawn(endpoint, Identity::default())
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let mut host = None;
            while let Some(event) = subscription.events.recv().await {
                let Some(shell) = weak.upgrade() else { break };
                match event {
                    DesktopEvent::Connected { server, client } => {
                        let id = server.id.clone();
                        if let Err(error) = shell.app.borrow_mut().connected(*server) {
                            shell.note(error.to_string());
                            continue;
                        }
                        host = Some(id.clone());
                        shell.clients.borrow_mut().insert(id.clone(), client);
                        if own {
                            *shell.local.borrow_mut() = Some(id.clone());
                            shell.connection_note.borrow_mut().clear();
                        }
                        shell.refresh_all();
                        if let Some(item) = shell.view.borrow().selected_chat.clone().filter(|item| item.host == id) {
                            shell.fetch(item, true);
                        }
                    }
                    DesktopEvent::Update(packet) => {
                        if let Some(host) = &host {
                            shell.update(host, packet);
                        }
                    }
                    DesktopEvent::Disconnected { host: id, reason } => {
                        if let Some(id) = id {
                            shell.clients.borrow_mut().remove(&id);
                            shell.app.borrow_mut().disconnected(&id, reason.clone());
                        }
                        if own {
                            *shell.connection_note.borrow_mut() = format!("Lost the connection to the Baude host process. {reason}");
                        }
                        shell.refresh_all();
                    }
                }
            }
        });
    }

    fn update(self: &Rc<Self>, host: &str, packet: Value) {
        let op = packet["op"].as_str().unwrap_or("").to_owned();
        let session = packet["session"].as_str().map(str::to_owned);
        let result = self.app.borrow_mut().hosts.get_mut(host).map(|state| {
            // The daemon supplies external sessions too, as this head does not scan their files itself.
            state.apply(packet, false)
        });
        if let Some(Err(error)) = result {
            self.note(error.to_string());
            return;
        }
        match op.as_str() {
            "sessions" => {
                let initial = self.initial_session.borrow().clone();
                if let Some(id) = initial {
                    let item = HostItem { host: host.into(), id };
                    if self.app.borrow().session(&item).is_some() {
                        self.initial_session.borrow_mut().take();
                        self.open(item);
                    }
                } else {
                    if self.view.borrow().selected_chat.is_none() { self.ready.set(true); }
                    self.refresh_sidebar();
                }
                self.refresh_header();
                self.refresh_status();
                self.refresh_processes();
            }
            "inbox_reply" | "inbox_changed" => self.refresh_inbox(),
            "transcript" | "claude" | "turn_ended" => {
                if self.view.borrow().selected_chat.as_ref().is_some_and(|item| {
                    item.host == host && Some(item.id.as_str()) == session.as_deref()
                }) {
                    self.refresh_transcript(false);
                }
            }
            "attached" => self.refresh_status(),
            _ => {}
        }
    }

    fn refresh_all(self: &Rc<Self>) {
        self.refresh_header();
        self.refresh_sidebar();
        self.refresh_inbox();
        self.refresh_transcript(false);
        self.refresh_processes();
    }

    fn note(&self, message: String) {
        *self.operation_note.borrow_mut() = message;
        self.refresh_health();
    }

    fn refresh_health(&self) {
        let connection = self.connection_note.borrow();
        let operation = self.operation_note.borrow();
        let app = self.app.borrow();
        let mut notes = Vec::new();
        if !connection.is_empty() { notes.push(connection.to_string()); }
        if !operation.is_empty() { notes.push(operation.to_string()); }
        for state in app.hosts.values() {
            let Some(info) = &state.info else { continue };
            let name = host_name(info);
            if let LinkState::Disconnected(error) = &state.link {
                notes.push(format!("Lost the connection to {name}. {error}"));
            }
            if let Some(health) = &info.health {
                for item in health.items.iter().flatten() {
                    let details = serde_json::to_value(item).unwrap_or_default();
                    if let Some(kind) = details["kind"].as_str() {
                        notes.push(format!("{name} · {}", kind.replace('_', " ")));
                    }
                }
            }
        }
        self.health.set_visible(!notes.is_empty());
        self.health_detail.set_text(&notes.join("\n\n"));
    }

    fn selection_host(&self) -> Option<String> {
        self.view.borrow().selected_chat.as_ref().map(|item| item.host.clone())
            .or_else(|| self.target_host.borrow().clone())
            .or_else(|| self.local.borrow().clone())
    }

    fn refresh_header(self: &Rc<Self>) {
        self.refresh_health();
        let app = self.app.borrow();
        let view = self.view.borrow();
        let chat = view.selected_chat.as_ref().and_then(|item| app.session(item));
        self.title.set_text(chat.map(desktop::session_title).unwrap_or(""));
        self.window.set_title(Some(&chat.map(|chat| format!("Baude — {}", desktop::session_title(chat))).unwrap_or_else(|| "Baude".into())));
        let options = self.options.borrow();
        let host = self.selection_host();
        let info = host.as_ref().and_then(|id| app.hosts.get(id)?.info.as_ref());
        let models = info.and_then(|info| info.models.as_ref()).into_iter().flatten();
        let mut entries = vec![("".to_owned(), "Default".to_owned())];
        let mut effort = Vec::new();
        let mut fast = false;
        for model in models {
            let Some(value) = model.get("value").and_then(Value::as_str) else { continue };
            let name = model.get("displayName").and_then(Value::as_str).unwrap_or(value);
            if options.model.as_deref().unwrap_or("default") == value {
                fast = model.get("supportsFastMode").and_then(Value::as_bool).unwrap_or(false);
                effort = model.get("supportedEffortLevels").and_then(Value::as_array).into_iter().flatten()
                    .filter_map(Value::as_str).map(|level| (level.to_owned(), words(level))).collect();
            }
            if value != "default" && !value.is_empty() {
                entries.push((value.to_owned(), name.to_owned()));
            }
        }
        let make = |values: Vec<(String, String)>, selected: Option<&str>, fallback: &str| {
            let text = selected.and_then(|value| values.iter().find(|(key, _)| key == value).map(|(_, label)| label.as_str()))
                .or(selected).unwrap_or(fallback);
            let button = gtk::MenuButton::builder().label(text).css_classes(["flat", "top-picker"]).build();
            (button, values)
        };
        clear(&self.controls);
        let (model, entries) = make(entries, options.model.as_deref(), "Default");
        self.choices(&model, entries, |shell, key| {
            let model = if key.is_empty() { None } else { Some(key.clone()) };
            shell.options.borrow_mut().model = model;
            shell.options.borrow_mut().effort = None;
            shell.options.borrow_mut().fast = false;
            shell.control(json!({"subtype":"set_model", "model":key}));
            shell.refresh_header();
        });
        model.set_tooltip_text(Some("Model"));
        self.controls.append(&model);
        let (effort, levels) = make(effort, options.effort.as_deref(), "Effort");
        effort.set_sensitive(!levels.is_empty());
        effort.set_tooltip_text(Some("Effort"));
        self.choices(&effort, levels, |shell, key| {
            shell.options.borrow_mut().effort = Some(key.clone());
            shell.control(json!({"subtype":"apply_flag_settings", "settings":{"effortLevel":key}}));
            shell.refresh_header();
        });
        self.controls.append(&effort);
        let modes = [("default", "Manual"), ("acceptEdits", "Accept edits"), ("plan", "Plan"),
                     ("auto", "Auto"), ("bypassPermissions", "Bypass permissions")]
            .map(|(key, text)| (key.to_owned(), text.to_owned())).to_vec();
        let (mode, choices) = make(modes, options.mode.as_deref(), "Manual");
        mode.set_tooltip_text(Some("Permission mode"));
        self.choices(&mode, choices, |shell, key| {
            shell.options.borrow_mut().mode = Some(key.clone());
            shell.control(json!({"subtype":"set_permission_mode", "mode":key}));
            shell.refresh_header();
        });
        self.controls.append(&mode);
        if fast {
            let bolt = gtk::ToggleButton::builder().icon_name("power-profile-performance-symbolic")
                .tooltip_text("Fast mode").active(options.fast).css_classes(["flat", "fast-toggle"]).build();
            bind(&bolt, self, |shell, button| {
                let active = button.is_active();
                shell.options.borrow_mut().fast = active;
                shell.control(json!({"subtype":"apply_flag_settings", "settings":{"fastMode":active}}));
            });
            self.controls.append(&bolt);
        }
    }

    fn choices(self: &Rc<Self>, menu: &gtk::MenuButton, entries: Vec<(String, String)>, choose: impl Fn(&Rc<Self>, String) + 'static) {
        let content = column(0);
        let choose = Rc::new(choose);
        let popover = gtk::Popover::builder().child(&content).build();
        for (key, text) in entries {
            let button = side_action("", &text);
            content.append(&button);
            clicked(&button, self, {
                let choose = Rc::clone(&choose);
                let popover = popover.downgrade();
                move |shell| {
                    if let Some(popover) = popover.upgrade() { popover.popdown(); }
                    choose(shell, key.clone());
                }
            });
        }
        menu.set_popover(Some(&popover));
    }

    fn refresh_sidebar(self: &Rc<Self>) {
        let app = self.app.borrow();
        let view = self.view.borrow();
        let mut groups = BTreeSet::new();
        let mut hosts = Vec::new();
        let mut selected = None;
        let old_scroll = self.sidebar_list.ancestor(gtk::ScrolledWindow::static_type())
            .and_downcast::<gtk::ScrolledWindow>().map(|scroll| scroll.vadjustment());
        let before = old_scroll.as_ref().map(|adj| adj.value());
        self.sidebar_list.remove_all();
        for (id, host) in &app.hosts {
            let Some(info) = &host.info else { continue };
            hosts.push((id.clone(), host_name(info).to_owned()));
            groups.extend(info.groups.iter().flatten().filter(|group| !group.is_empty()).cloned());
            groups.extend(host.chats.iter().filter_map(|chat| chat.group.as_ref()?.as_ref())
                .filter(|group| !group.is_empty()).cloned());
            let sections = desktop::sidebar_groups(id, host, &view);
            if !sections.is_empty() && app.hosts.len() > 1 {
                self.sidebar_list.append(&heading(host_name(info), "network-server-symbolic"));
            }
            for section in sections {
                let folded = view.folded_groups.contains(&section.key);
                let group = heading(&section.title, if section.bots { "system-users-symbolic" } else { "folder-symbolic" });
                if let Some(button) = group.child().and_downcast::<gtk::Button>() {
                    let key = section.key;
                    clicked(&button, self, move |shell| {
                        let mut view = shell.view.borrow_mut();
                        if !view.folded_groups.remove(&key) { view.folded_groups.insert(key.clone()); }
                        drop(view);
                        shell.refresh_sidebar();
                    });
                }
                self.sidebar_list.append(&group);
                if folded { continue; }
                for session in section.chats {
                    let item = HostItem { host: id.clone(), id: session.id.clone() };
                    let row = gtk::ListBoxRow::builder().activatable(false).css_classes(["chat-row"]).build();
                    if section.bots { row.add_css_class("bot-row"); }
                    let action = side_action(if section.bots { "system-users-symbolic" } else { "" }, desktop::session_title(session));
                    if matches!(session.state, Some(SessionState::Working | SessionState::Waiting)) {
                        if let Some(content) = action.child().and_downcast::<gtk::Box>() {
                            let dot = gtk::Image::from_icon_name("media-record-symbolic");
                            dot.set_pixel_size(8);
                            dot.add_css_class(if session.state == Some(SessionState::Working) { "accent" } else { "warning" });
                            content.append(&dot);
                        }
                    }
                    row.set_child(Some(&action));
                    self.sidebar_list.append(&row);
                    if view.selected_chat.as_ref() == Some(&item) { selected = Some(row); }
                    clicked(&action, self, move |shell| shell.open(item.clone()));
                }
            }
        }
        if let Some(selected) = selected { self.sidebar_list.select_row(Some(&selected)); }
        if let (Some(adj), Some(before)) = (old_scroll, before) {
            glib::idle_add_local_once(move || adj.set_value(before));
        }
        let host_label = self.target_host.borrow().as_ref().or(self.local.borrow().as_ref())
            .and_then(|id| app.hosts.get(id)?.info.as_ref()).map(host_name).unwrap_or("Local");
        self.new_host.set_label(host_label);
        self.choices(&self.new_host, hosts.clone(), |shell, host| {
            *shell.target_host.borrow_mut() = Some(host);
            shell.refresh_sidebar();
            shell.refresh_header();
        });
        self.filters(&self.host_filter, hosts, &view.sidebar_hosts, true);
        let groups = groups.into_iter().map(|group| (group.clone(), group)).collect();
        self.filters(&self.group_filter, groups, &view.sidebar_groups, false);
    }

    fn filters(self: &Rc<Self>, menu: &gtk::MenuButton, entries: Vec<(String, String)>, selected: &BTreeSet<String>, hosts: bool) {
        let label = if hosts { "Hosts" } else { "Groups" };
        menu.set_label(&if selected.is_empty() { label.into() } else { format!("{label} · {}", selected.len()) });
        menu.set_sensitive(!entries.is_empty());
        let content = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::None).build();
        for (key, text) in entries {
            let row = gtk::ListBoxRow::new();
            let text = line(&text);
            margins(&text, 12, 6);
            row.set_child(Some(&text));
            if selected.contains(&key) { row.add_css_class("filter-picked"); }
            let press = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
            let weak = Rc::downgrade(self);
            press.connect_released(move |gesture, _, _, _| {
                let Some(shell) = weak.upgrade() else { return };
                let modifiers = gesture.current_event_state();
                let additive = modifiers.intersects(gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::CONTROL_MASK);
                let mut view = shell.view.borrow_mut();
                let picks = if hosts { &mut view.sidebar_hosts } else { &mut view.sidebar_groups };
                desktop::pick_filter(picks, &key, additive);
                drop(view);
                shell.refresh_sidebar();
                if additive {
                    if hosts { shell.host_filter.popup(); } else { shell.group_filter.popup(); }
                }
            });
            // Pointer gestures carry the modifiers, and row activation handles keyboard selection.
            row.add_controller(press);
            let weak = Rc::downgrade(self);
            let key = selected.iter().find(|_| false);
            let _ = (weak, key);
            content.append(&row);
        }
        menu.set_popover(Some(&gtk::Popover::builder().child(&scrolled_choices(&content)).build()));
    }

    fn refresh_inbox(self: &Rc<Self>) {
        clear(&self.inbox);
        let app = self.app.borrow();
        let mut asks = app.hosts.iter().flat_map(|(host, state)| state.inbox.iter().map(move |ask| (host, ask))).collect::<Vec<_>>();
        asks.sort_by(|(_, a), (_, b)| b.at.as_f64().partial_cmp(&a.at.as_f64()).unwrap_or_default());
        if asks.is_empty() {
            self.inbox.append(&adw::StatusPage::builder().title("Inbox").description("No asks").build());
        }
        for (host, ask) in asks {
            let item = HostItem { host: host.clone(), id: ask.id.clone() };
            let title = ask.question.as_ref().and_then(Option::as_deref).unwrap_or("Ask");
            let button = side_action("mail-unread-symbolic", title.lines().next().unwrap_or("Ask"));
            self.inbox.append(&button);
            clicked(&button, self, move |shell| {
                let app = shell.app.borrow();
                if let Some(ask) = app.hosts.get(&item.host).and_then(|host| host.inbox.iter().find(|ask| ask.id == item.id)) {
                    shell.view.borrow_mut().open_ask(item.clone());
                    let body = ask.question.as_ref().and_then(Option::as_deref).unwrap_or("");
                    let dialog = adw::AlertDialog::new(Some("Inbox"), Some(body));
                    dialog.add_response("close", "Close");
                    dialog.present(Some(&shell.window));
                }
            });
        }
    }

    fn refresh_transcript(&self, reset: bool) {
        let app = self.app.borrow();
        let view = self.view.borrow();
        let transcript = view.selected_chat.as_ref()
            .and_then(|item| app.hosts.get(&item.host)?.transcripts.get(&item.id))
            .map(ChatTranscript::read).unwrap_or_default();
        let mut shown = self.parts.borrow_mut();
        let keep = if reset { 0 } else {
            shown.iter().zip(&transcript.parts).take_while(|(a, b)| a == b).count()
        };
        if keep < shown.len() || keep < transcript.parts.len() || reset {
            let adjustment = self.transcript_scroll.vadjustment();
            let follow = reset || adjustment.upper() - adjustment.value() - adjustment.page_size() < 36.0;
            for _ in keep..shown.len() {
                if let Some(last) = self.transcript.last_child() { self.transcript.remove(&last); }
            }
            for part in &transcript.parts[keep..] {
                self.transcript.append(&render(part));
            }
            *shown = transcript.parts;
            if follow {
                self.transcript_scroll.add_tick_callback(move |_, _| {
                    adjustment.set_value((adjustment.upper() - adjustment.page_size()).max(0.0));
                    glib::ControlFlow::Break
                });
            }
        }
        self.cost.set_text(&transcript.cost.map(|cost| format!("${cost:.4}")).unwrap_or_default());
        drop(view);
        drop(app);
        self.refresh_status();
    }

    fn refresh_status(&self) {
        let app = self.app.borrow();
        let view = self.view.borrow();
        let chat = view.selected_chat.as_ref().and_then(|item| app.session(item));
        let host = self.selection_host().and_then(|id| app.hosts.get(&id)?.info.as_ref());
        self.status_host.set_text(host.map(host_name).unwrap_or("Local"));
        let cwd = self.cwd.borrow().to_string_lossy().into_owned();
        let path = chat.and_then(|chat| chat.cwd.as_ref()?.as_deref()).unwrap_or(&cwd);
        let path = host.and_then(|host| host.home.as_deref()).and_then(|home| {
            std::path::Path::new(path).strip_prefix(home).ok()
        }).map(|path| if path.as_os_str().is_empty() { "~".to_owned() } else { format!("~/{}", path.display()) })
            .unwrap_or_else(|| path.to_owned());
        self.status.set_text(&path);
        let busy = chat.is_some_and(busy);
        self.working.set_visible(busy);
        self.working.set_spinning(busy);
        self.send.set_icon_name(if busy { "media-playback-stop-symbolic" } else { "go-up-symbolic" });
        if busy { self.send.add_css_class("destructive-action"); self.send.remove_css_class("suggested-action"); }
        else { self.send.remove_css_class("destructive-action"); self.send.add_css_class("suggested-action"); }
        self.send.set_sensitive(!self.pending.get() && host.is_some());
        let context = chat.and_then(|chat| chat.context.as_ref()?.as_ref())
            .and_then(|context| serde_json::to_value(context).ok())
            .and_then(|context| context["used_percentage"].as_f64());
        self.context.set_text(&context.map(|pct| format!("{pct:.0}%")).unwrap_or_default());
    }

    fn refresh_processes(&self) {
        let app = self.app.borrow();
        let view = self.view.borrow();
        self.processes.remove_all();
        let commands = view.selected_chat.as_ref().and_then(|item| app.session(item))
            .and_then(|session| session.commands.as_ref());
        let mut count = 0;
        for command in commands.into_iter().flatten() {
            let row = adw::ActionRow::builder().title(command.what.as_deref().unwrap_or("Process"))
                .use_markup(false).build();
            let spinner = gtk::Spinner::builder().spinning(true).build();
            row.add_prefix(&spinner);
            self.processes.append(&row);
            count += 1;
        }
        self.process_indicator.set_visible(count > 0);
        self.process_indicator.set_tooltip_text(Some(&format!("{count} running processes")));
    }

    fn draft(&self) -> String {
        let buffer = self.input.buffer();
        buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string()
    }

    fn save_draft(&self) {
        let item = self.view.borrow().selected_chat.clone();
        let text = self.draft();
        if text.is_empty() { self.drafts.borrow_mut().remove(&item); }
        else { self.drafts.borrow_mut().insert(item, text); }
    }

    fn new_chat(self: &Rc<Self>, cwd: PathBuf) {
        self.save_draft();
        self.view.borrow_mut().selected_chat = None;
        *self.options.borrow_mut() = ChatOptions::default();
        *self.cwd.borrow_mut() = cwd;
        self.input.buffer().set_text(self.drafts.borrow().get(&None).map(String::as_str).unwrap_or(""));
        self.center.set_visible_child_name("chat");
        self.refresh_transcript(true);
        self.refresh_all();
        self.input.grab_focus();
    }

    fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Open folder").build();
        let weak = Rc::downgrade(self);
        dialog.select_folder(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(shell), Ok(file)) = (weak.upgrade(), result)
                && let Some(path) = file.path() {
                shell.new_chat(path);
            }
        });
    }

    fn choose_theme(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder().title("Open theme package").build();
        let filter = gtk::FileFilter::new();
        filter.set_name(Some("Baude theme packages"));
        filter.add_pattern("*.baudetheme");
        dialog.set_default_filter(Some(&filter));
        let weak = Rc::downgrade(self);
        dialog.open(Some(&self.window), gio::Cancellable::NONE, move |result| {
            if let (Some(shell), Ok(file)) = (weak.upgrade(), result)
                && let Some(path) = file.path()
                && let Err(error) = shell.style.load(Some(&path)) {
                shell.note(error.to_string());
            }
        });
    }

    fn open(self: &Rc<Self>, item: HostItem) {
        if self.view.borrow().selected_chat.as_ref() == Some(&item) {
            self.center.set_visible_child_name("chat");
            return;
        }
        self.save_draft();
        self.select(item.clone());
        self.fetch(item, true);
    }

    fn select(self: &Rc<Self>, item: HostItem) {
        self.ready.set(false);
        *self.options.borrow_mut() = self.app.borrow().session(&item).map(ChatOptions::from_session).unwrap_or_default();
        self.view.borrow_mut().open_chat(item.clone());
        self.input.buffer().set_text(self.drafts.borrow().get(&Some(item)).map(String::as_str).unwrap_or(""));
        self.center.set_visible_child_name("chat");
        self.refresh_transcript(true);
        self.refresh_all();
    }

    fn fetch(self: &Rc<Self>, item: HostItem, attach: bool) {
        let Some(client) = self.clients.borrow().get(&item.host).cloned() else { return };
        let id = item.id.clone();
        let task = self.runtime.spawn(async move {
            if attach { desktop::attach_chat(&client, &id).await?; }
            desktop::read_transcript(&client, &id).await
        });
        self.finish(task, move |shell, _| {
            if shell.view.borrow().selected_chat.as_ref() == Some(&item) {
                shell.ready.set(true);
            }
        });
    }

    fn is_busy(&self) -> bool {
        self.view.borrow().selected_chat.as_ref().and_then(|item| self.app.borrow().session(item).map(busy)).unwrap_or(false)
    }

    fn send(self: &Rc<Self>) {
        let text = self.draft();
        if text.trim().is_empty() || self.pending.get() { return; }
        let source = self.view.borrow().selected_chat.clone();
        let Some(host) = self.selection_host() else { return };
        let Some(client) = self.clients.borrow().get(&host).cloned() else { return };
        let local = self.local.borrow().as_deref() == Some(host.as_str());
        let cwd = if local {
            self.cwd.borrow().to_string_lossy().into_owned()
        } else {
            self.app.borrow().hosts.get(&host).and_then(|state| state.info.as_ref()?.home.clone()).unwrap_or_else(|| "~".into())
        };
        let options = self.options.borrow().clone();
        let origin = source.clone();
        let message = text.clone();
        let target = host.clone();
        self.pending.set(true);
        self.refresh_status();
        let task = self.runtime.spawn(async move {
            if let Some(item) = origin {
                desktop::say(&client, &item.id, &message).await?;
                Ok(None)
            } else {
                let started = desktop::start_chat(&client, &cwd, &options, &message).await?;
                Ok(started.session.map(|session| (target, session)))
            }
        });
        self.finish(task, move |shell, result: Option<(String, Session)>| {
            shell.pending.set(false);
            if shell.drafts.borrow().get(&source) == Some(&text) {
                shell.drafts.borrow_mut().remove(&source);
            }
            let still_here = shell.view.borrow().selected_chat == source;
            let newer = if still_here && shell.draft() != text { Some(shell.draft()) } else { None };
            if still_here && newer.is_none() { shell.input.buffer().set_text(""); }
            if let Some((host, session)) = result {
                let item = HostItem { id: session.id.clone(), host };
                if let Some(state) = shell.app.borrow_mut().hosts.get_mut(&item.host)
                    && !state.chats.iter().any(|chat| chat.id == item.id) {
                    state.chats.insert(0, session);
                }
                if still_here {
                    shell.select(item.clone());
                    if let Some(newer) = newer { shell.input.buffer().set_text(&newer); }
                    shell.fetch(item, false);
                } else {
                    shell.refresh_sidebar();
                }
            }
            shell.refresh_status();
        });
    }

    fn control(self: &Rc<Self>, request: Value) {
        let Some(item) = self.view.borrow().selected_chat.clone() else { return };
        let Some(client) = self.clients.borrow().get(&item.host).cloned() else { return };
        let task = self.runtime.spawn(async move { desktop::control(&client, &item.id, request).await });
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

    fn failed(&self, error: String) {
        self.pending.set(false);
        self.note(error);
        self.refresh_status();
    }

    fn capture(&self, app: &adw::Application, path: PathBuf, read_back: bool, result: Rc<Cell<ExitCode>>) {
        let app = app.clone();
        let window = self.window.clone();
        let scroll = self.transcript_scroll.clone();
        let ready = self.ready.clone();
        let owner = self.window.clone();
        // Keep the completion condition live by reading the window's shell via its mapped widgets.
        let _ = ready;
        let start = std::time::Instant::now();
        let mut settled = false;
        glib::timeout_add_local(Duration::from_millis(100), move || {
            if start.elapsed() < Duration::from_secs(2) || !owner.is_mapped() {
                if start.elapsed() < Duration::from_secs(15) { return glib::ControlFlow::Continue; }
            }
            if read_back && !settled {
                let adjustment = scroll.vadjustment();
                adjustment.set_value(adjustment.upper() / 3.0);
                settled = true;
                return glib::ControlFlow::Continue;
            }
            let shot = gtk::Snapshot::new();
            gtk::WidgetPaintable::new(Some(&window)).snapshot(&shot, f64::from(window.width()), f64::from(window.height()));
            let saved = shot.to_node().zip(window.renderer()).is_some_and(|(node, renderer)| {
                renderer.render_texture(&node, None).save_to_png(&path).is_ok()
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

fn host_name(info: &Info) -> &str {
    info.name.as_deref().or(info.host.as_deref()).unwrap_or("Local")
}

fn words(key: &str) -> String {
    let mut chars = key.chars();
    chars.next().into_iter().flat_map(char::to_uppercase).chain(chars).collect()
}

fn busy(chat: &Session) -> bool {
    matches!(chat.state, Some(SessionState::Working | SessionState::Waiting))
}

fn side_action(image: &str, text: &str) -> gtk::Button {
    let body = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    if !image.is_empty() { body.append(&gtk::Image::from_icon_name(image)); }
    let text = line(text);
    text.set_hexpand(true);
    body.append(&text);
    gtk::Button::builder().child(&body).css_classes(["flat", "sidebar-action"]).build()
}

fn heading(text: &str, icon: &str) -> gtk::ListBoxRow {
    let button = side_action(icon, text);
    button.add_css_class("sidebar-folder");
    gtk::ListBoxRow::builder().child(&button).selectable(false).activatable(false)
        .css_classes(["sidebar-header"]).build()
}

fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().child(child).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build()
}

fn scrolled_choices(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    gtk::ScrolledWindow::builder().child(child).hscrollbar_policy(gtk::PolicyType::Never)
        .min_content_width(150).max_content_height(360).propagate_natural_height(true).build()
}

fn clicked(button: &gtk::Button, shell: &Rc<Shell>, action: impl Fn(&Rc<Shell>) + 'static) {
    let weak = Rc::downgrade(shell);
    button.connect_clicked(move |_| if let Some(shell) = weak.upgrade() { action(&shell); });
}

fn bind(button: &gtk::ToggleButton, shell: &Rc<Shell>, action: impl Fn(&Rc<Shell>, &gtk::ToggleButton) + 'static) {
    let weak = Rc::downgrade(shell);
    button.connect_toggled(move |button| if let Some(shell) = weak.upgrade() { action(&shell, button); });
}
