use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
};

use baude_theme::Theme;
use client_core::{
    connection::{Client, DesktopEvent, DesktopSubscription, Endpoint, Identity},
    desktop::{ChatHistory, ChatOptions, ChatSetting},
    state::{AppState, HostItem, LinkState, ViewState},
    wire::{constants, types::Session},
};
use gpui::{
    App, AppContext, Application, Bounds, Context, Entity, ListAlignment, ListState, PathPromptOptions,
    SharedString, Window, WindowBounds, WindowOptions, px, size,
};
use gpui_component::{ActiveTheme, Root, ThemeMode, input::{InputEvent, InputState}};

use crate::assets::Assets;

mod view;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Chat,
    Inbox,
    Meta,
    Shared,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Subagents,
    Processes,
    Artifacts,
    Git,
    Files,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Model,
    Effort,
    Mode,
    Host,
    Hosts,
    Groups,
    Health,
    Appearance,
}

#[derive(Default)]
struct Launch {
    socket: Option<PathBuf>,
    theme: Option<PathBuf>,
    mode: Option<ThemeMode>,
    chat: Option<String>,
    panel: bool,
}

impl Launch {
    fn parse() -> Result<Self, Box<dyn std::error::Error>> {
        let mut result = Self::default();
        let mut args = std::env::args_os().skip(1);
        while let Some(arg) = args.next() {
            match arg.to_str() {
                Some("--socket") => result.socket = Some(args.next().ok_or("--socket requires a path")?.into()),
                Some("--theme") => result.theme = Some(args.next().ok_or("--theme requires a path")?.into()),
                Some("--light") => result.mode = Some(ThemeMode::Light),
                Some("--dark") => result.mode = Some(ThemeMode::Dark),
                Some("--chat") => result.chat = Some(args.next().ok_or("--chat requires a session id")?.into_string().map_err(|_| "invalid session id")?),
                Some("--panel") => result.panel = true,
                _ => return Err(format!("unknown argument {}", arg.to_string_lossy()).into()),
            }
        }
        Ok(result)
    }
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let launch = Launch::parse()?;
    let package = match launch.theme.as_ref() {
        Some(path) if path.is_dir() => Theme::load_directory(path, constants::VERSION as i64)?,
        Some(path) => Theme::load(path, constants::VERSION as i64)?,
        None => Theme::from_files("Default", None, None)?,
    };
    let runtime = Arc::new(tokio::runtime::Builder::new_multi_thread().enable_all().build()?);
    Application::new().with_assets(Assets).run(move |cx: &mut App| {
        gpui_component::init(cx);
        let mode = launch.mode.unwrap_or_else(|| cx.theme().mode);
        if let Err(error) = frontend_gpui::theme::apply(&package, mode, None, cx) {
            eprintln!("{error}");
            cx.quit();
            return;
        }
        let bounds = Bounds::centered(None, size(px(1200.), px(800.)), cx);
        cx.open_window(WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(gpui::TitlebarOptions { title: Some("Baude".into()), ..Default::default() }),
            ..Default::default()
        }, |window, cx| {
            let shell = cx.new(|cx| Shell::new(launch, package, runtime, window, cx));
            cx.new(|cx| Root::new(shell, window, cx))
        }).expect("open the Baude window");
        cx.activate(true);
    });
    Ok(())
}

struct Shell {
    state: AppState,
    view: ViewState,
    page: Page,
    panel: Panel,
    sidebar: bool,
    menu: Option<Menu>,
    runtime: Arc<tokio::runtime::Runtime>,
    clients: BTreeMap<String, Client>,
    local: Option<String>,
    new_host: Option<String>,
    autoselect: Option<String>,
    link_error: Option<String>,
    failure: Option<String>,
    pending: bool,
    draft_options: ChatOptions,
    drafts: BTreeMap<HostItem, SharedString>,
    fresh_draft: SharedString,
    composer: Entity<InputState>,
    search: Entity<InputState>,
    model_search: Entity<InputState>,
    list: ListState,
    history: Rc<ChatHistory>,
    disclosed: BTreeSet<(usize, &'static str)>,
    package: Theme,
    artwork: view::ChromeArt,
}

impl Shell {
    fn new(
        launch: Launch, package: Theme, runtime: Arc<tokio::runtime::Runtime>,
        window: &mut Window, cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| InputState::new(window, cx).auto_grow(3, 10).placeholder("Message"));
        let search = cx.new(|cx| InputState::new(window, cx).placeholder("Search sessions"));
        let model_search = cx.new(|cx| InputState::new(window, cx).placeholder("Search models"));
        cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: true }) {
                this.send(window, cx);
            }
            cx.notify();
        }).detach();
        cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.view.sidebar_query = input.read(cx).value().to_string();
                cx.notify();
            }
        }).detach();
        cx.subscribe_in(&model_search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        }).detach();
        let endpoint = launch.socket.map(Endpoint::Unix).unwrap_or(Endpoint::Local);
        let mut subscription = {
            let _guard = runtime.enter();
            DesktopSubscription::spawn(endpoint, Identity::default())
        };
        cx.spawn_in(window, async move |weak, cx| {
            while let Some(event) = subscription.events.recv().await {
                if weak.update_in(cx, |this, window, cx| this.event(event, window, cx)).is_err() {
                    break;
                }
            }
        }).detach();
        let artwork = view::ChromeArt::new(&package);
        Self {
            state: AppState::default(),
            view: ViewState { side_panel_open: launch.panel, ..Default::default() },
            page: Page::Chat, panel: Panel::Processes, sidebar: true, menu: None,
            runtime, clients: BTreeMap::new(), local: None, new_host: None,
            autoselect: launch.chat, link_error: None, failure: None, pending: false,
            draft_options: ChatOptions::default(), drafts: BTreeMap::new(), fresh_draft: "".into(),
            composer, search, model_search,
            list: ListState::new(0, ListAlignment::Bottom, px(500.)),
            history: Rc::new(ChatHistory::default()), disclosed: BTreeSet::new(),
            package, artwork,
        }
    }

    fn event(&mut self, event: DesktopEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            DesktopEvent::Connected { server, client } => {
                let id = server.id.clone();
                match self.state.connected(*server) {
                    Ok(_) => {
                        self.link_error = None;
                        self.clients.insert(id.clone(), client);
                        self.local = Some(id.clone());
                        if let Some(chat) = self.view.selected_chat.clone().filter(|chat| chat.host == id) {
                            self.attach(chat, window, cx);
                        }
                    }
                    Err(error) => self.link_error = Some(error.to_string()),
                }
            }
            DesktopEvent::Update(packet) => {
                if let Some(host) = self.local.clone() {
                    let op = packet["op"].as_str().unwrap_or_default().to_owned();
                    let session = packet["session"].as_str().map(str::to_owned);
                    if let Some(error) = packet["msg"]["response"]["error"].as_str()
                        && op == "claude" && packet["msg"]["response"]["subtype"] == "error"
                        && session.as_deref() == self.view.selected_chat.as_ref().map(|chat| chat.id.as_str())
                    {
                        self.failure = Some(error.to_owned());
                    }
                    if let Err(error) = self.state.hosts.entry(host.clone()).or_default().apply(packet, false) {
                        self.failure = Some(error.to_string());
                    }
                    if op == "sessions" && let Some(id) = self.autoselect.take() {
                        self.open_chat(HostItem { host, id }, window, cx);
                    } else if matches!(op.as_str(), "transcript" | "claude" | "exited" | "attached") {
                        self.refresh_history();
                    }
                }
            }
            DesktopEvent::Disconnected { host, reason } => {
                if let Some(host) = host {
                    self.clients.remove(&host);
                    self.state.disconnected(&host, reason.clone());
                }
                self.link_error = Some(reason);
            }
        }
        cx.notify();
    }

    fn host_for_new(&self) -> Option<String> {
        self.new_host.clone().or_else(|| self.local.clone())
    }

    fn current(&self) -> Option<&Session> {
        let chat = self.view.selected_chat.as_ref()?;
        let host = self.state.hosts.get(&chat.host)?;
        host.chats.iter().find(|row| row.id == chat.id)
            .or_else(|| host.attached.get(&chat.id)?.session.as_ref())
    }

    fn current_client(&self) -> Option<(&Client, &HostItem)> {
        let chat = self.view.selected_chat.as_ref()?;
        Some((self.clients.get(&chat.host)?, chat))
    }

    fn refresh_history(&mut self) {
        let history = self.view.selected_chat.as_ref().and_then(|chat| {
            self.state.hosts.get(&chat.host)?.transcripts.get(&chat.id)
        }).map(ChatHistory::read).unwrap_or_default();
        let old = self.history.blocks.len();
        let new = history.blocks.len();
        if new > old {
            self.list.splice(old..old, new - old);
        } else if new < old {
            self.list.splice(new..old, 0);
        }
        self.history = Rc::new(history);
    }

    fn open_chat(&mut self, chat: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        self.page = Page::Chat;
        self.menu = None;
        if self.view.selected_chat.as_ref() != Some(&chat) {
            let text = self.composer.read(cx).value();
            if let Some(previous) = &self.view.selected_chat {
                self.drafts.insert(previous.clone(), text);
                if let Some(client) = self.clients.get(&previous.host).cloned() {
                    let id = previous.id.clone();
                    self.runtime.spawn(async move { let _ = client.detach_chat(&id).await; });
                }
            } else {
                self.fresh_draft = text;
            }
            let draft = self.drafts.get(&chat).cloned().unwrap_or_default();
            self.composer.update(cx, |input, cx| input.set_value(draft, window, cx));
            self.view.open_chat(chat.clone());
            self.failure = None;
            self.disclosed.clear();
            self.refresh_history();
            self.list.reset(self.history.blocks.len());
            self.attach(chat, window, cx);
        }
        cx.notify();
    }

    fn attach(&self, chat: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(client) = self.clients.get(&chat.host).cloned() {
            let task = self.runtime.spawn(async move { client.attach_chat(&chat.id).await });
            cx.spawn_in(window, async move |weak, cx| {
                if let Ok(Err(error)) = task.await {
                    let _ = weak.update_in(cx, |this, _, cx| {
                        this.failure = Some(error.to_string());
                        cx.notify();
                    });
                }
            }).detach();
        }
    }

    fn folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false, directories: true, multiple: false, prompt: Some("Open folder".into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await && let Some(path) = paths.first() {
                let cwd = path.to_string_lossy().into_owned();
                let _ = weak.update_in(cx, |this, window, cx| this.start(Some(cwd), None, window, cx));
            }
        }).detach();
    }

    fn start(&mut self, cwd: Option<String>, prompt: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending { return; }
        let Some(host) = self.host_for_new() else { return };
        let Some(client) = self.clients.get(&host).cloned() else { return };
        self.pending = true;
        self.failure = None;
        let options = self.draft_options.clone();
        let task = self.runtime.spawn(async move { client.start_chat(cwd.as_deref(), &options).await });
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.pending = false;
                match result {
                    Ok(Ok(session)) => {
                        let chat = HostItem { host, id: session.id.clone() };
                        let chats = &mut this.state.hosts.entry(chat.host.clone()).or_default().chats;
                        if !chats.iter().any(|entry| entry.id == chat.id) {
                            chats.insert(0, session);
                        }
                        this.open_chat(chat, window, cx);
                        if let Some(prompt) = prompt {
                            this.fresh_draft = "".into();
                            this.composer.update(cx, |input, cx| input.set_value(prompt, window, cx));
                            this.send(window, cx);
                        }
                    }
                    Ok(Err(error)) => this.failure = Some(error.to_string()),
                    Err(error) => this.failure = Some(error.to_string()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending || self.page != Page::Chat { return; }
        let text = self.composer.read(cx).value();
        if text.trim().is_empty() { return; }
        if self.view.selected_chat.is_none() {
            self.start(None, Some(text.to_string()), window, cx);
            return;
        }
        let Some((client, chat)) = self.current_client() else { return };
        let (client, chat) = (client.clone(), chat.clone());
        self.pending = true;
        self.failure = None;
        let sent = text.clone();
        let id = chat.id.clone();
        let task = self.runtime.spawn(async move { client.send_chat(&id, sent.trim()).await });
        cx.spawn_in(window, async move |weak, cx| {
            let result = task.await;
            let _ = weak.update_in(cx, |this, window, cx| {
                this.pending = false;
                match result {
                    Ok(Ok(())) => {
                        if this.view.selected_chat.as_ref() == Some(&chat) {
                            if this.composer.read(cx).value() == text {
                                this.composer.update(cx, |input, cx| input.set_value("", window, cx));
                            }
                        } else if this.drafts.get(&chat) == Some(&text) {
                            this.drafts.remove(&chat);
                        }
                    }
                    Ok(Err(error)) => this.failure = Some(error.to_string()),
                    Err(error) => this.failure = Some(error.to_string()),
                }
                cx.notify();
            });
        }).detach();
        cx.notify();
    }

    fn setting(&mut self, setting: ChatSetting, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if let Some((client, chat)) = self.current_client() {
            let (client, id) = (client.clone(), chat.id.clone());
            let task = self.runtime.spawn(async move { client.control_chat(&id, setting).await });
            cx.spawn_in(window, async move |weak, cx| {
                if let Ok(Err(error)) = task.await {
                    let _ = weak.update_in(cx, |this, _, cx| {
                        this.failure = Some(error.to_string());
                        cx.notify();
                    });
                }
            }).detach();
        } else if self.view.selected_chat.is_none() {
            self.draft_options.apply(setting);
        }
        cx.notify();
    }

    fn connected(&self) -> bool {
        self.host_for_new().and_then(|id| self.state.hosts.get(&id))
            .is_some_and(|host| host.link == LinkState::Connected)
    }

    fn load_theme(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true, directories: true, multiple: false, prompt: Some("Load theme".into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await && let Some(path) = paths.first() {
                let _ = weak.update_in(cx, |this, window, cx| {
                    let result = if path.is_dir() {
                        Theme::load_directory(path, constants::VERSION as i64)
                    } else {
                        Theme::load(path, constants::VERSION as i64)
                    };
                    match result {
                        Ok(package) => this.set_theme(package, window, cx),
                        Err(error) => this.failure = Some(error.to_string()),
                    }
                    cx.notify();
                });
            }
        }).detach();
    }

    fn set_theme(&mut self, package: Theme, window: &mut Window, cx: &mut Context<Self>) {
        let mode = cx.theme().mode;
        match frontend_gpui::theme::apply(&package, mode, Some(window), cx) {
            Ok(()) => {
                self.artwork = view::ChromeArt::new(&package);
                self.package = package;
            }
            Err(error) => self.failure = Some(error.to_string()),
        }
    }
}
