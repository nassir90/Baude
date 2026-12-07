//! The Baude window: its state, what it does, and the network it shows. Drawing is in view.rs; a theme's skin in
//! skin.rs.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use baude_theme::Theme;
use client_core::{
    chat::{ChatOptions, ChatSetting},
    connection::Identity,
    desktop::{self, SidebarGroup},
    disk,
    history::ChatHistory,
    models::ModelChoices,
    network::{Network, NetworkOptions},
    state::{HostItem, LinkState, MainPage, ViewState},
    wire::{constants, types::Session},
};
use gpui::{
    App, AppContext, Application, Bounds, Context, Entity, ListAlignment, ListState,
    PathPromptOptions, SharedString, Window, WindowBounds, WindowDecorations, WindowOptions, point,
    px, size,
};
use gpui_component::{
    ActiveTheme, Root, ThemeMode, TitleBar,
    input::{InputEvent, InputState},
};

use crate::assets::Assets;
use client_core::copy::say;

mod ask;
mod feedback;
mod inbox;
mod meta;
mod metashell;
mod notify;
mod presents;
mod shared;
mod scene;
mod skin;
mod view;

/// The side panel's pages, in the Python app's order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Panel {
    Subagents,
    Processes,
    SideQuestions,
    Artifacts,
    Files,
    Git,
    Signal,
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
    Main,
}

#[derive(Default)]
struct Launch {
    theme: Option<PathBuf>,
    mode: Option<ThemeMode>,
    chat: Option<String>,
    cwd: Option<String>,
    panel: bool,
    size: Option<(f32, f32)>,
    /// The main area's page at launch (--page inbox|meta|shared|feedback; an ask's tab: --page ask:<id>).
    page: Option<String>,
    /// What a scene does once the window's drawn (--do ACTION, repeatable): Shell::act.
    dos: Vec<String>,
}

impl Launch {
    fn parse() -> Result<Self, Box<dyn std::error::Error>> {
        let mut result = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            let mut value = |flag: &str| args.next().ok_or_else(|| format!("{flag} needs a value"));
            match arg.as_str() {
                "--theme" => result.theme = Some(value("--theme")?.into()),
                "--light" => result.mode = Some(ThemeMode::Light),
                "--dark" => result.mode = Some(ThemeMode::Dark),
                "--chat" => result.chat = Some(value("--chat")?),
                "--cwd" => result.cwd = Some(value("--cwd")?),
                "--panel" => result.panel = true,
                "--page" => result.page = Some(value("--page")?),
                "--do" => result.dos.push(value("--do")?),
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

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let launch = Launch::parse()?;
    let package = load_theme(launch.theme.as_deref())?;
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
    Application::new()
        .with_assets(Assets)
        .run(move |cx: &mut App| {
            gpui_component::init(cx);
            let mode = launch.mode.unwrap_or_else(|| cx.theme().mode);
            if let Err(error) = frontend_gpui::theme::apply(&package, mode, None, cx) {
                eprintln!("baude: the theme {}: {error}", package.name);
            }
            let (width, height) = launch.size.unwrap_or((1250., 760.));
            let bounds = match launch.size {
                Some(_) => Bounds {
                    origin: point(px(0.), px(0.)),
                    size: size(px(width), px(height)),
                },
                None => Bounds::centered(None, size(px(width), px(height)), cx),
            };
            cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(bounds)),
                    titlebar: Some(TitleBar::title_bar_options()),
                    window_decorations: Some(WindowDecorations::Client),
                    app_id: Some("baude".into()),
                    ..Default::default()
                },
                |window, cx| {
                    window.set_window_title("Baude");
                    let shell =
                        cx.new(|cx| Shell::new(launch, package, runtime, network, window, cx));
                    cx.new(|cx| Root::new(shell, window, cx))
                },
            )
            .expect("open the Baude window");
            cx.activate(true);
        });
    Ok(())
}

fn load_theme(path: Option<&std::path::Path>) -> Result<Theme, baude_theme::Error> {
    match path {
        Some(path) if path.is_dir() => Theme::load_directory(path, constants::VERSION as i64),
        Some(path) => Theme::load(path, constants::VERSION as i64),
        None => Theme::from_files("Default", None, None),
    }
}

/// One host as the window lists it.
struct HostRow {
    key: String,
    label: String,
    /// How the link to it is, when that's worth saying (not while it's connected).
    link: Option<String>,
    alive: bool,
    local: bool,
}

/// What the window shows of the network, read out of it whenever it or the window's choices change.
#[derive(Default)]
struct Frame {
    groups: Vec<SidebarGroup>,
    hosts: Vec<HostRow>,
    all_groups: Vec<String>,
    local: Option<String>,
    current: Option<Session>,
    models: ModelChoices,
    /// What's wrong: a host lost, a host's health items.
    problems: Vec<String>,
}

struct Shell {
    network: Network,
    runtime: Arc<tokio::runtime::Runtime>,
    view: ViewState,
    panel: Panel,
    sidebar: bool,
    menu: Option<Menu>,
    /// The folder the window works in: the open chat's, else where it was started.
    cwd: Option<String>,
    home: Option<String>,
    new_host: Option<String>,
    frame: Frame,
    history: Rc<ChatHistory>,
    /// The chat history is of; for one read from disk, the file's (modified, length) when read.
    history_key: Option<HostItem>,
    disk_stamp: Option<(std::time::SystemTime, u64)>,
    /// This machine's Claude Code chats on disk (disk::list), read again every few seconds.
    disk: Rc<Vec<Session>>,
    window: gpui::AnyWindowHandle,
    list: ListState,
    disclosed: BTreeSet<(usize, &'static str)>,
    attached: Option<HostItem>,
    failure: Option<String>,
    pending: bool,
    draft_options: ChatOptions,
    drafts: BTreeMap<HostItem, SharedString>,
    composer: Entity<InputState>,
    search: Entity<InputState>,
    model_search: Entity<InputState>,
    package: Theme,
    skin: Rc<skin::Skin>,
    /// The theme's 3D scene, drawn on its own thread (scene.rs), and its last frame.
    backdrop: Option<scene::Backdrop>,
    scene_frame: Option<Arc<gpui::RenderImage>>,
    /// Start a new chat once this machine's host is reached (no chat was asked for).
    start_draft: bool,
    ready_file: Option<PathBuf>,
    inbox: inbox::InboxState,
    meta: meta::MetaState,
    meta_shell: metashell::MetashellState,
    shared: shared::SharedState,
    feedback: feedback::FeedbackState,
    notify: notify::NotifyState,
    /// The chat's ask being replied to from its box (its card's Reply): what's sent next goes to it.
    reply_ask: Option<HostItem>,
    /// The chat's asks seen waiting in it: Answered under their call's card once they're gone.
    asks_seen: std::collections::HashSet<HostItem>,
    /// settings.json, shared with the Python app and gtk-rs (the Inbox's view, filters, folds), followed as it changes.
    settings: Option<client_core::state::SettingsFile>,
    /// Bots' and asks' pictures, fetched from their hosts once.
    pictures: client_core::pictures::Pictures,
    /// What's said for a moment at the window's foot (widgets.toast), and which one it is (each hides its own).
    toast: Option<(String, u64)>,
    /// A scene's --do actions, done once its page is drawn.
    dos: Vec<String>,
}

impl Shell {
    fn new(
        launch: Launch,
        package: Theme,
        runtime: Arc<tokio::runtime::Runtime>,
        network: Network,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let composer = cx.new(|cx| InputState::new(window, cx).auto_grow(1, 10));
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(client_core::copy::say("sidebar.search", &[]))
        });
        let model_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(say("model_picker.search", &[])));
        // Enter is a new line; Ctrl+Enter (⌘Enter) sends, as composer.send says
        cx.subscribe_in(&composer, window, |this, _, event, window, cx| {
            if matches!(event, InputEvent::PressEnter { secondary: true }) {
                this.send(window, cx);
            }
            cx.notify();
        })
        .detach();
        cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.view.sidebar_query = input.read(cx).value().to_string();
                this.refresh(cx);
            }
        })
        .detach();
        cx.observe_window_activation(window, |this, window, cx| this.notify_activation(window, cx))
            .detach();
        cx.subscribe_in(&model_search, window, |_, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                cx.notify();
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(3)).await;
                let found = cx.background_executor().spawn(async { disk::list() }).await;
                let gone = weak
                    .update(cx, |this, cx| {
                        if found
                            .iter()
                            .map(|c| (&c.id, &c.title, &c.said))
                            .ne(this.disk.iter().map(|c| (&c.id, &c.title, &c.said)))
                        {
                            this.disk = Rc::new(found);
                            this.refresh(cx);
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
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
        let start_draft = launch.chat.is_none() && launch.page.is_none();
        let settings = match client_core::state::SettingsFile::open_default() {
            Ok(file) => Some(file),
            Err(error) => {
                eprintln!("baude: settings.json: {error}");
                None
            }
        };
        if let Some(file) = &settings {
            let mut changed = file.subscribe();
            cx.spawn(async move |weak, cx| {
                while changed.changed().await.is_ok() {
                    if weak.update(cx, |_, cx| cx.notify()).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        let pictures = client_core::pictures::Pictures::default();
        let mut came = pictures.changes();
        cx.spawn(async move |weak, cx| {
            while came.changed().await.is_ok() {
                if weak.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();
        let skin = Rc::new(skin::Skin::new(&package, &view::panel_icons()));
        let mut shell = Self {
            network,
            runtime,
            panel: Panel::Processes,
            sidebar: true,
            menu: None,
            cwd: launch.cwd.or_else(|| {
                std::env::current_dir()
                    .ok()
                    .map(|dir| dir.to_string_lossy().into_owned())
            }),
            home: std::env::var("HOME").ok(),
            new_host: None,
            frame: Frame::default(),
            history: Rc::new(ChatHistory::default()),
            history_key: None,
            disk_stamp: None,
            disk: Rc::new(disk::list()),
            window: window.window_handle(),
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            disclosed: BTreeSet::new(),
            attached: None,
            failure: None,
            pending: false,
            draft_options: ChatOptions::default(),
            drafts: BTreeMap::new(),
            composer,
            search,
            model_search,
            package,
            skin,
            backdrop: None,
            scene_frame: None,
            start_draft,
            ready_file: std::env::var_os("BAUDE_READY_FILE").map(PathBuf::from),
            view: ViewState::default(),
            inbox: inbox::InboxState::new(window, cx),
            meta: meta::MetaState::new(window, cx),
            meta_shell: metashell::MetashellState::new(window, cx),
            shared: shared::SharedState::new(window, cx),
            feedback: feedback::FeedbackState::new(window, cx),
            notify: notify::NotifyState::default(),
            reply_ask: None,
            asks_seen: Default::default(),
            settings,
            pictures,
            toast: None,
            dos: launch.dos,
        };
        if let Some(id) = launch.chat {
            // the host is known by its id once reached: picked then (refresh)
            view.selected_chat = Some(HostItem {
                host: String::new(),
                id,
            });
        }
        if let Some(page) = launch.page.as_deref() {
            if let Some(id) = page.strip_prefix("ask:") {
                // (an ask's tab: opened once its host lists it, as a launch's chat is)
                view.open_ask(HostItem {
                    host: String::new(),
                    id: id.to_owned(),
                });
            } else if let Some(main) = MainPage::from_name(page) {
                view.main = main;
            }
        }
        shell.view = view;
        shell.meta_connect(window, cx);
        if let Some(path) = launch.theme.clone() {
            shell.start_scene(path, window, cx);
        }
        shell.refresh(cx);
        shell
    }

    /// Reads what the window shows out of the network, attaches the open chat, and redraws.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let here = self.cwd.clone();
        let (frame, taken, before) = self.network.read(|state| {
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
                } else if let Some(local) = &local
                    && self.disk.iter().any(|c| c.id == chat.id)
                {
                    chat.host = local.clone();
                }
            }
            let selected = self
                .view
                .selected_chat
                .clone()
                .filter(|chat| !chat.host.is_empty());
            let current = selected.as_ref().and_then(|chat| {
                let remote = state.hosts.remotes.get(&chat.host)?;
                remote
                    .chats
                    .iter()
                    .find(|row| row.id == chat.id)
                    .cloned()
                    .or_else(|| remote.attached.get(&chat.id)?.session.clone())
                    .or_else(|| {
                        remote
                            .is_local()
                            .then(|| self.disk.iter().find(|c| c.id == chat.id).cloned())
                            .flatten()
                    })
            });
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
            let hosts = state
                .hosts
                .remotes
                .values()
                .map(|remote| {
                    let label = remote.label().unwrap_or(&remote.key).to_owned();
                    let link = match &remote.link {
                        LinkState::Connecting => {
                            Some(say("hosts.looking", &[("host", label.as_str().into())]))
                        }
                        LinkState::Connected => None,
                        LinkState::Disconnected(reason) => {
                            let line = say(
                                "hosts.down_because",
                                &[
                                    ("host", label.as_str().into()),
                                    ("why", reason.to_string().into()),
                                ],
                            );
                            if !remote.mine() || remote.chats.is_empty() {
                                problems.push(line.clone());
                            }
                            Some(line)
                        }
                        LinkState::Deactivated => {
                            Some(say("hosts.deactivated", &[("host", label.as_str().into())]))
                        }
                    };
                    if let Some(health) = remote.info.as_ref().and_then(|info| info.health.as_ref())
                        && let Ok(health) = serde_json::to_value(health)
                    {
                        for item in health["items"].as_array().into_iter().flatten() {
                            if let Some(text) = item["text"].as_str().or(item["title"].as_str()) {
                                problems.push(format!("{label}: {text}"));
                            }
                        }
                    }
                    HostRow {
                        key: remote.key.clone(),
                        label,
                        link,
                        alive: remote.alive(),
                        local: remote.is_local(),
                    }
                })
                .collect();
            let preferred = selected
                .as_ref()
                .map(|chat| chat.host.as_str())
                .or(self.new_host.as_deref())
                .or(local.as_deref());
            let frame = Frame {
                groups: desktop::sidebar_groups(state, &self.view, here_item.as_ref(), &self.disk),
                hosts,
                all_groups: state.hosts.groups(),
                models: ModelChoices::offered(state, preferred),
                local,
                current,
                problems,
            };
            // the open chat's transcript: only what came of it since taken in (ChatHistory::update)
            let before = self.history.blocks.len();
            let (settled, rebuilds) = (self.history.settled(), self.history.rebuilds);
            let taken = selected.as_ref().and_then(|chat| {
                let transcript = state
                    .hosts
                    .remotes
                    .get(&chat.host)?
                    .transcripts
                    .get(&chat.id)?;
                let fresh = self.history_key.as_ref() != Some(chat);
                if fresh {
                    self.history = Rc::new(ChatHistory::default());
                    self.history_key = Some(chat.clone());
                    self.disk_stamp = None;
                }
                let grew = Rc::make_mut(&mut self.history).update(transcript);
                Some((fresh, grew))
            });
            (frame, taken, (before, settled, rebuilds))
        });
        let (before, settled, rebuilds) = before;
        self.frame = frame;
        // one the host doesn't list: read from its file on disk, again when it changes
        let taken = taken.or_else(|| self.from_disk());
        if let Some((fresh, grew)) = taken {
            let now = self.history.blocks.len();
            if fresh {
                // (opened at its newest, as the Python chat is)
                self.list.reset(now);
                // (past the last: the list walks back up from its end as it's laid out)
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: now,
                    offset_in_item: px(0.),
                });
            } else if self.history.rebuilds != rebuilds {
                // (read again from the start: every block may differ)
                self.list.reset(now);
            } else if grew {
                // (the blocks streaming in again too: a reply grows in place)
                let keep = settled.min(before).min(now);
                self.list.splice(keep..before, now - keep);
            }
        }
        self.keep_attached(cx);
        if self.start_draft
            && let Some(local) = self.frame.local.clone()
            && self
                .frame
                .hosts
                .iter()
                .any(|host| host.key == local && host.alive)
        {
            self.start_draft = false;
            self.new_host = Some(local);
            self.start(self.cwd.clone(), None, cx);
        }
        self.notify_refresh(cx);
        self.maybe_ready(cx);
        cx.notify();
    }

    /// The open chat's history read from its transcript on disk, for a chat its host doesn't list: (fresh, grew), or
    /// None if it isn't one.
    fn from_disk(&mut self) -> Option<(bool, bool)> {
        let chat = self.view.selected_chat.clone()?;
        let path = self
            .disk
            .iter()
            .find(|c| c.id == chat.id)?
            .transcript
            .clone()
            .flatten()?;
        let meta = std::fs::metadata(&path).ok()?;
        let stamp = (meta.modified().ok()?, meta.len());
        let fresh = self.history_key.as_ref() != Some(&chat);
        if !fresh && self.disk_stamp == Some(stamp) {
            return Some((false, false));
        }
        let transcript = disk::transcript(std::path::Path::new(&path))?;
        self.history = Rc::new(ChatHistory::read(&transcript));
        self.history_key = Some(chat);
        self.disk_stamp = Some(stamp);
        Some((true, true))
    }

    /// The open chat attached on its host (its transcript and live messages come): once per connection.
    fn keep_attached(&mut self, cx: &mut Context<Self>) {
        let Some(chat) = self
            .view
            .selected_chat
            .clone()
            .filter(|chat| !chat.host.is_empty())
        else {
            return;
        };
        let alive = self
            .frame
            .hosts
            .iter()
            .any(|host| host.key == chat.host && host.alive);
        if !alive {
            if self.attached.as_ref() == Some(&chat) {
                self.attached = None;
            }
            return;
        }
        if self.attached.as_ref() == Some(&chat) {
            return;
        }
        // (one only on disk, which the host doesn't list, is read from its file instead: from_disk)
        let listed = self.network.read(|state| {
            state.hosts.remotes.get(&chat.host).is_some_and(|remote| {
                remote.chats.iter().any(|c| c.id == chat.id)
                    || remote.attached.contains_key(&chat.id)
            })
        });
        if !listed {
            return;
        }
        let Some(client) = self.network.client(&chat.host) else {
            return;
        };
        if let Some(previous) = self.attached.replace(chat.clone())
            && let Some(old) = self.network.client(&previous.host)
        {
            self.runtime.spawn(async move {
                let _ = old.detach_chat(&previous.id).await;
            });
        }
        let id = chat.id.clone();
        let task = self
            .runtime
            .spawn(async move { client.attach_chat(&id, false).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Err(error)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.failure = Some(error.to_string());
                    this.attached = None;
                    cx.notify();
                });
            }
        })
        .detach();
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
        // (a page of its own, or an ask's tab: once its host's listed what it shows)
        let page_ready = self.view.main != MainPage::Chat && self.page_ready();
        if (shown || empty_ready || page_ready) && !self.frame.groups.is_empty() && scene_in {
            self.ready_file = None;
            let dos = std::mem::take(&mut self.dos);
            let handle = self.window;
            cx.spawn(async move |weak, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(800))
                    .await;
                for what in dos {
                    let _ = cx.update_window(handle, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| this.act(&what, window, cx));
                    });
                    cx.background_executor()
                        .timer(Duration::from_millis(400))
                        .await;
                }
                // (pictures asked for as it drew come in this while)
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                let _ = std::fs::write(path, b"ready\n");
            })
            .detach();
        }
    }

    /// One of a scene's --do actions (tests' scenes do the same in the Python app and gtk-rs).
    fn act(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(what) = what.strip_prefix("feedback:") {
            self.feedback_act(what, window, cx);
        } else if what == "reply" || what == "replying" {
            // (the chat's ask's ↩ Reply pressed, words written to it; the chat at its end)
            if what == "replying"
                // (the ask still waiting on the person, of those the chat has shown)
                && let Some(key) = self
                    .asks_seen
                    .iter()
                    .find(|key| self.network.read(|app| client_core::inbox::in_chat(app, key)).is_some())
                    .cloned()
            {
                self.reply_to_ask(key, window, cx);
                self.composer.update(cx, |input, cx| {
                    input.set_value("Keep it, but call the branch tokenizer-flat and skip the full benchmark", window, cx)
                });
            }
            let n = self.history.blocks.len();
            if n > 0 {
                self.list.scroll_to_reveal_item(n - 1);
            }
        } else if client_core::meta::scene_step(what) {
            self.meta_scene_do(what, window, cx);
        } else {
            self.inbox_act(what, window, cx);
        }
        cx.notify();
    }

    /// A setting as settings.json has it now.
    fn setting_value(&self, key: &str) -> serde_json::Value {
        self.settings
            .as_ref()
            .and_then(|f| f.current().0.get(key).cloned())
            .unwrap_or(serde_json::Value::Null)
    }

    /// A setting kept over what's in settings.json.
    fn save_setting(&mut self, key: &str, value: serde_json::Value, cx: &mut Context<Self>) {
        let mut changes = serde_json::Map::new();
        changes.insert(key.to_owned(), value);
        if let Some(Err(error)) = self.settings.as_ref().map(|f| f.update(changes)) {
            self.toast(&error.to_string(), cx);
        }
        cx.notify();
    }

    /// Said for a moment at the window's foot.
    fn toast(&mut self, text: &str, cx: &mut Context<Self>) {
        if text.is_empty() {
            return;
        }
        let n = self.toast.as_ref().map_or(1, |(_, n)| n + 1);
        self.toast = Some((text.to_owned(), n));
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(Duration::from_secs(5)).await;
            let _ = weak.update(cx, |this, cx| {
                if this.toast.as_ref().is_some_and(|(_, m)| *m == n) {
                    this.toast = None;
                    cx.notify();
                }
            });
        })
        .detach();
        cx.notify();
    }

    /// A request of a host, its first reply given to done (an error reply too: op "error"). No host by that key, or
    /// no reply in time: done's given an error reply.
    fn request(
        &mut self,
        host: &str,
        message: serde_json::Value,
        done: impl FnOnce(&mut Shell, serde_json::Value, &mut Context<Shell>) + 'static,
        cx: &mut Context<Self>,
    ) {
        let client = self.network.client(host);
        let task = self.runtime.spawn(async move {
            let Some(client) = client else {
                return serde_json::json!({"op": "error", "error": say("sidebar.no_connection", &[])});
            };
            let reply = async {
                let mut replies = client.request(message).await.map_err(|e| e.to_string())?;
                tokio::time::timeout(Duration::from_secs(60), replies.recv())
                    .await
                    .map_err(|e| e.to_string())?
                    .map_err(|e| e.to_string())
            }
            .await;
            reply.unwrap_or_else(|error| serde_json::json!({"op": "error", "error": error}))
        });
        cx.spawn(async move |weak, cx| {
            let reply = task
                .await
                .unwrap_or_else(|error| serde_json::json!({"op": "error", "error": error.to_string()}));
            let _ = weak.update(cx, |this, cx| {
                done(this, reply, cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// A picture's bytes if they're here, else fetched (the window's drawn again as it comes).
    fn picture(&self, key: &client_core::pictures::PictureKey) -> Option<Arc<Vec<u8>>> {
        self.pictures.get(key, &self.network, self.runtime.handle())
    }

    fn host_for_new(&self) -> Option<String> {
        self.new_host.clone().or_else(|| self.frame.local.clone())
    }

    fn current(&self) -> Option<&Session> {
        self.frame.current.as_ref()
    }

    /// A page of its own in the main area in place of the chat's (the Inbox's, Meta's, Shared's, Feedback's).
    fn show_main(&mut self, page: MainPage, cx: &mut Context<Self>) {
        self.view.main = page;
        self.menu = None;
        // (Meta seen: its notification taken back)
        if page == MainPage::Meta
            && let Some(b) = &self.notify.banners
        {
            b.withdraw(&client_core::meta::notice_chat());
        }
        cx.notify();
    }

    fn open_chat(&mut self, chat: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.view.selected_chat.as_ref() != Some(&chat) {
            let text = self.composer.read(cx).value();
            if let Some(previous) = &self.view.selected_chat {
                self.drafts.insert(previous.clone(), text);
            }
            let draft = self.drafts.get(&chat).cloned().unwrap_or_default();
            self.composer
                .update(cx, |input, cx| input.set_value(draft, window, cx));
            self.view.open_chat(chat);
            self.failure = None;
            self.disclosed.clear();
            self.history = Rc::new(ChatHistory::default());
            self.history_key = None;
            self.list.reset(0);
            self.refresh(cx);
        }
        cx.notify();
    }

    fn folder_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some(say("feedback.open_folder", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await
                && let Some(path) = paths.first()
            {
                let cwd = path.to_string_lossy().into_owned();
                let _ = weak.update(cx, |this, cx| this.start(Some(cwd), None, cx));
            }
        })
        .detach();
    }

    /// A new chat on the host picked beside New session, in cwd; prompt sent once it's there.
    fn start(&mut self, cwd: Option<String>, prompt: Option<SharedString>, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let Some(host) = self.host_for_new() else {
            return;
        };
        let Some(client) = self.network.client(&host) else {
            return;
        };
        self.pending = true;
        self.failure = None;
        if let Some(cwd) = &cwd {
            self.cwd = Some(cwd.clone());
        }
        let options = self.draft_options.clone();
        let task = self
            .runtime
            .spawn(async move { client.start_chat(cwd.as_deref(), &options, "", None).await });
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
                        this.view.open_chat(chat.clone());
                        this.history = Rc::new(ChatHistory::default());
                        this.history_key = None;
                        this.list.reset(0);
                        this.refresh(cx);
                        if let Some(prompt) = prompt {
                            this.deliver(chat, prompt, cx);
                        }
                    }
                    Ok(Err(error)) => this.failure = Some(error.to_string()),
                    Err(error) => this.failure = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// What's in the composer, sent to the open chat; with none open, a new chat started with it.
    fn send(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let text = self.composer.read(cx).value();
        if text.trim().is_empty() {
            return;
        }
        if let Some(ask) = self.reply_ask.clone().filter(|_| !text.trim_start().starts_with('/')) {
            self.send_reply(ask, text.to_string(), window, cx);
            return;
        }
        match self
            .view
            .selected_chat
            .clone()
            .filter(|chat| !chat.host.is_empty())
        {
            Some(chat) => self.deliver(chat, text, cx),
            None => self.start(self.cwd.clone(), Some(text), cx),
        }
    }

    /// text sent to chat; the composer emptied once it's taken (if it still holds that text), else the draft
    /// kept for that chat dropped.
    fn deliver(&mut self, chat: HostItem, text: SharedString, cx: &mut Context<Self>) {
        let Some(client) = self.network.client(&chat.host) else {
            return;
        };
        self.pending = true;
        self.failure = None;
        let sent = text.clone();
        let id = chat.id.clone();
        let task = self
            .runtime
            .spawn(async move { client.send_chat(&id, sent.trim()).await });
        let window = self.window.clone();
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.pending = false;
                match result {
                    Ok(Ok(())) => {
                        if this.composer.read(cx).value() == text {
                            let composer = this.composer.clone();
                            let _ = window.update(cx, |_, window, cx| {
                                composer.update(cx, |input, cx| input.set_value("", window, cx));
                            });
                        }
                        this.drafts.remove(&chat);
                    }
                    Ok(Err(error)) => this.failure = Some(error.to_string()),
                    Err(error) => this.failure = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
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
                let Some(client) = self.network.client(&chat.host) else {
                    return;
                };
                let task = self
                    .runtime
                    .spawn(async move { client.control_chat(&chat.id, &setting).await });
                cx.spawn(async move |weak, cx| {
                    if let Ok(Err(error)) = task.await {
                        let _ = weak.update(cx, |this, cx| {
                            this.failure = Some(error.to_string());
                            cx.notify();
                        });
                    }
                })
                .detach();
            }
            None => self.draft_options.apply(setting),
        }
        cx.notify();
    }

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
                    match load_theme(Some(path)) {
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
        let (backdrop, mut frames) = scene::Backdrop::start(path);
        self.backdrop = Some(backdrop);
        cx.spawn_in(window, async move |weak, cx| {
            while let Some(frame) = frames.next().await {
                let gone = weak
                    .update_in(cx, |this, window, cx| {
                        if let Some(old) = this.scene_frame.replace(frame) {
                            let _ = window.drop_image(old);
                        }
                        this.maybe_ready(cx);
                        cx.notify();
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

    fn set_theme(&mut self, package: Theme, window: &mut Window, cx: &mut Context<Self>) {
        let mode = cx.theme().mode;
        match frontend_gpui::theme::apply(&package, mode, Some(window), cx) {
            Ok(()) => {
                self.skin = Rc::new(skin::Skin::new(&package, &view::panel_icons()));
                self.package = package;
            }
            Err(error) => self.failure = Some(error.to_string()),
        }
    }
}
