//! The Baude window: its state, what it does, and the network it shows. Drawing is in view.rs; a theme's skin in
//! skin.rs.

use std::{collections::BTreeSet, path::PathBuf, rc::Rc, sync::Arc, time::Duration};

use baude_theme::Theme;
use client_core::{
    chat::{ChatOptions, ChatSetting},
    connection::Identity,
    desktop::{self, SidebarGroup},
    disk,
    network::{Network, NetworkOptions},
    state::{HostItem, LinkState, ViewState},
    transcript::{History, Item, Row},
    wire::{constants, types::Session},
};
use gpui::{
    App, AppContext, Application, Bounds, Context, Entity, ListAlignment, ListState,
    PathPromptOptions, Window, WindowBounds, WindowDecorations, WindowOptions, point,
    px, size,
};
use gpui_component::{
    ActiveTheme, Root, ThemeMode, TitleBar,
    input::{InputEvent, InputState},
};

use crate::assets::Assets;
use client_core::copy::say;

mod app_dialogs;
mod area;
mod capture;
mod chat_chrome;
mod composer;
mod composer_view;
mod editor;
mod glossary;
pub(crate) mod docs_pane;
mod host_pages;
mod main_menu;
mod prefs_kit;
mod scene;
mod settings_view;
mod side_panel;
mod skin;
mod transcript;
mod view;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Menu {
    Model,
    Provider,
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
    /// The side panel page shown at launch (Page::key), the panel open.
    page: Option<client_core::side_panel::Page>,
    /// What the scenes ask of the side panel's pages.
    scene: Vec<String>,
    size: Option<(f32, f32)>,
    /// A dialog, page or menu opened once the window's ready (scenes): settings[:page], changelog, mesh, menu…
    open: Option<String>,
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
            main_menu::bind_keys(cx);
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
    /// The groups known (key, label): settings' and the hosts' (#541), No group last.
    all_groups: Vec<(String, String)>,
    local: Option<String>,
    current: Option<Session>,
    /// What's wrong: a host lost, a host's health items.
    problems: Vec<String>,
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
    frame: Frame,
    history: Rc<History>,
    /// The chat this window last took up again for its host (session_missing: once).
    retaken: Option<String>,
    /// Its rows (History::rows), and what each was drawn from, to redraw only what changed.
    rows: Rc<Vec<Row>>,
    drawn_rows: Vec<(Row, Vec<Item>)>,
    /// What's been opened in the transcript (a card's toggles, a group, a summary), by key.
    opened: Rc<std::cell::RefCell<std::collections::HashSet<String>>>,
    /// What's opened in the side panel's transcripts (a subagent's), apart from the chat's.
    side_opened: Rc<std::cell::RefCell<std::collections::HashSet<String>>>,
    /// The large view of a chat's pictures, while it's open.
    lightbox: Option<transcript::Lightbox>,
    /// Focused by a click in the transcript's text: ⌘C / Ctrl+C there copies what's selected.
    transcript_focus: gpui::FocusHandle,
    /// The chat history is of; for one read from disk, the file's (modified, length) when read.
    history_key: Option<HostItem>,
    disk_stamp: Option<(std::time::SystemTime, u64)>,
    /// This machine's Claude Code chats on disk (disk::list), read again every few seconds.
    disk: Rc<Vec<Session>>,
    window: gpui::AnyWindowHandle,
    list: ListState,
    attached: Option<HostItem>,
    failure: Option<String>,
    pending: bool,
    draft_options: ChatOptions,
    /// Unsent child draft under a Bot or chat (P578, P582, P766, P775).
    agent_draft: Option<client_core::chat::AgentDraft>,
    /// Cached Bot picture bytes (host, session id) -> Some(bytes) or None when fetched & absent (P841).
    bot_pictures: std::collections::HashMap<(String, String), Option<Vec<u8>>>,
    composer: composer::Composer,
    search: Entity<InputState>,
    model_search: Entity<InputState>,
    package: Theme,
    skin: Rc<skin::Skin>,
    /// The theme's 3D scene, drawn on its own thread (scene.rs), and its last frame.
    backdrop: Option<scene::Backdrop>,
    scene_frame: Option<Arc<gpui::RenderImage>>,
    /// Where a present can be picked: the stage and the composer on it, while the chat's empty (themescene's
    /// _empty_at: the scene clear there); None otherwise.
    scene_open: Option<(baude_scene::Rect, baude_scene::Rect)>,
    /// The present under the pointer (its chat's opened on a click), and where the button went down.
    scene_hovered: Option<String>,
    /// The button went down on the scene (a present may be held).
    scene_down: bool,
    /// Start a new chat once this machine's host is reached (no chat was asked for).
    start_draft: bool,
    ready_file: Option<PathBuf>,
    chrome: chat_chrome::Chrome,
    /// Settings, ☰ and the app's dialogs (area.rs).
    area: area::Area,
    applied_accent: Option<String>,
    applied_theme: Option<String>,
    /// The theme's own primary colour (System's accent), before an accent's drawn over it.
    theme_primary: Option<gpui::Hsla>,
    pending_theme: Option<Theme>,
    capture_pending: bool,
    /// ☰'s rows, made by render for the menu to draw.
    main_entries: std::cell::RefCell<Option<Vec<gpui::AnyElement>>>,
    /// The ready file, written once a scene's --open has settled (render takes it: it has the window).
    scene_path: Option<PathBuf>,
    /// Expanders opened (or closed) against how they start, by key.
    expanded: BTreeSet<String>,
    /// The dialog on top's: Tab and Shift+Tab stay among what's inside it.
    overlay_focus: gpui::FocusHandle,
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
        let composer = composer::Composer::new(window, cx);
        let search = cx.new(|cx| {
            InputState::new(window, cx).placeholder(client_core::copy::say("sidebar.search", &[]))
        });
        let model_search =
            cx.new(|cx| InputState::new(window, cx).placeholder(say("model_picker.search", &[])));
        cx.subscribe_in(&search, window, |this, input, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.view.sidebar_query = input.read(cx).value().to_string();
                this.refresh(cx);
            }
        })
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
        let start_draft = launch.chat.is_none();
        let skin = Rc::new(skin::Skin::new(
            &package,
            &side_panel::icons(&client_core::side_panel::pages(None)),
        ));
        let mut shell = Self {
            network,
            runtime,
            side: side_panel::Side {
                page: launch.page.unwrap_or_default(),
                scene: launch.scene.clone(),
                ..Default::default()
            },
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
            frame: Frame::default(),
            history: Rc::new(History::default()),
            retaken: None,
            rows: Rc::default(),
            drawn_rows: Vec::new(),
            opened: Rc::default(),
            side_opened: Rc::default(),
            lightbox: None,
            transcript_focus: cx.focus_handle(),
            history_key: None,
            disk_stamp: None,
            disk: Rc::new(disk::list()),
            window: window.window_handle(),
            list: ListState::new(0, ListAlignment::Top, px(800.)),
            attached: None,
            failure: None,
            pending: false,
            draft_options: ChatOptions::default(),
            agent_draft: None,
            bot_pictures: std::collections::HashMap::new(),
            composer,
            search,
            model_search,
            package,
            skin,
            backdrop: None,
            scene_frame: None,
            scene_open: None,
            scene_hovered: None,
            scene_down: false,
            start_draft,
            ready_file: std::env::var_os("BAUDE_READY_FILE").map(PathBuf::from),
            area: area::Area::default(),
            applied_accent: None,
            applied_theme: None,
            theme_primary: None,
            pending_theme: None,
            capture_pending: false,
            main_entries: Default::default(),
            scene_path: None,
            expanded: BTreeSet::new(),
            overlay_focus: cx.focus_handle(),
            view: ViewState::default(),
            chrome: chat_chrome::Chrome::new(window, cx),
        };
        shell.side.frame.open_settings(); // (the width a drag left the panel: panel_width)
        if let Some(id) = launch.chat {
            // the host is known by its id once reached: picked then (refresh)
            view.selected_chat = Some(HostItem {
                host: String::new(),
                id,
            });
        }
        shell.view = view;
        shell.area.scene = launch.open.clone().map(|o| (o, std::time::Instant::now()));
        shell.applied_theme = launch.theme.as_ref().map(|_| String::from("\u{0}launch"));
        shell.follow_settings(cx);
        shell.restored_drafts();
        shell.settings_changed(cx);
        if let Some(path) = launch.theme.clone() {
            shell.start_scene(path, window, cx);
        }
        shell.start_chrome(cx);
        shell.refresh(cx);
        shell
    }

    /// Reads what the window shows out of the network, attaches the open chat, and redraws.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let here = self.cwd.clone();
        let draft_text = self.box_text(cx);
        let draft_has_atts = !self.composer.state.atts.is_empty();
        let draft_host = self.new_host.clone();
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
            let settings = self.chrome.settings();
            let chats = state.hosts.remotes.values().flat_map(|r| {
                let g = r.info.as_ref().and_then(|i| i.group.as_deref());
                r.chats.iter().map(move |c| (c, g))
            });
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let mut groups = client_core::groups::regroup(
                desktop::sidebar_groups(state, &self.view, here_item.as_ref(), &self.disk),
                client_core::groups::GroupBy::from_settings(&settings),
                now,
            );
            if self.view.selected_chat.is_none()
                && (!draft_text.trim().is_empty() || draft_has_atts)
            {
                let host = draft_host.clone().or_else(|| local.clone()).unwrap_or_default();
                let cwd = self
                    .agent_draft
                    .as_ref()
                    .and_then(|d| d.cwd.clone())
                    .or_else(|| self.cwd.clone())
                    .unwrap_or_default();
                let title = draft_text
                    .lines()
                    .find(|l| !l.trim().is_empty())
                    .map(|l| l.trim().to_owned())
                    .unwrap_or_else(|| say("sidebar.new_session", &[]));
                let home = state
                    .hosts
                    .remotes
                    .get(&host)
                    .and_then(|r| r.info.as_ref()?.home.as_deref());
                let local_host = local.as_deref();
                let host_label = state
                    .hosts
                    .remotes
                    .get(&host)
                    .map(|r| r.label().unwrap_or(&r.key));
                desktop::insert_draft(
                    &mut groups,
                    &desktop::DraftRow {
                        host,
                        title,
                        cwd,
                        spawned_by: self.agent_draft.as_ref().map(|d| d.parent.clone()),
                    },
                    home,
                    local_host,
                    host_label,
                );
            }
            let frame = Frame {
                groups,
                hosts,
                all_groups: client_core::groups::known_groups(&settings, chats),
                local,
                current,
                problems,
            };
            // the open chat's transcript: only what came of it since taken in (History::update)
            let before = self.rows.len();
            let taken = selected.as_ref().and_then(|chat| {
                let transcript = state
                    .hosts
                    .remotes
                    .get(&chat.host)?
                    .transcripts
                    .get(&chat.id)?;
                let fresh = self.history_key.as_ref() != Some(chat);
                if fresh {
                    self.history = Rc::new(History::default());
                    transcript::forget_selection();
                    self.history_key = Some(chat.clone());
                    self.disk_stamp = None;
                }
                let grew = Rc::make_mut(&mut self.history).update(transcript);
                Some((fresh, grew))
            });
            (frame, taken, before)
        });
        self.frame = frame;
        // one the host doesn't list: read from its file on disk, again when it changes
        let taken = taken.or_else(|| self.from_disk());
        if let Some((fresh, _grew)) = taken {
            let keep = self.take_rows(fresh);
            let now = self.rows.len();
            if fresh {
                // (opened at its newest, as the Python chat is)
                self.list.reset(now);
                // (past the last: the list walks back up from its end as it's laid out)
                self.list.scroll_to(gpui::ListOffset {
                    item_ix: now,
                    offset_in_item: px(0.),
                });
            } else if keep < before || keep < now {
                // (from the first row that changed: a reply streaming in grows in place)
                self.list.splice(keep..before, now - keep);
            }
        }
        self.keep_attached(cx);
        self.sync_senders(cx);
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
            self.start(self.cwd.clone(), String::new(), Vec::new(), cx);
        }
        self.refresh_box(cx);
        self.refresh_composer(cx);
        self.chrome_refresh(cx);
        self.prefetch_bot_pictures(cx);
        self.maybe_ready(cx);
        // (the open chat's subagents and processes read as they come, the panel shown or not: the status bar's count)
        side_panel::lists::with(self, cx, |_, _, _| ());
        // (the open chat's Signal: its two switches, and the replies it links)
        side_panel::signal::window(self, cx);
        cx.notify();
    }

    /// The history's rows taken in (the asks its host lists put on their calls, a saved chat's running calls
    /// settled): how many rows from the start are as they were drawn (all of them, if fresh: none).
    fn take_rows(&mut self, fresh: bool) -> usize {
        let chat = self.current().cloned();
        let asks: Vec<(String, Option<String>, Option<serde_json::Value>)> = chat
            .as_ref()
            .and_then(|c| c.asks.clone())
            .into_iter()
            .flatten()
            .map(|a| {
                let input = a
                    .input
                    .flatten()
                    .map(|m| serde_json::Value::Object(m.into_iter().collect()));
                (a.request_id, a.tool.flatten(), input)
            })
            .collect();
        let me = self.view.selected_chat.as_ref().map(|c| c.id.clone());
        let history = Rc::make_mut(&mut self.history);
        history.set_asks(&asks);
        // (each mesh call's chat as the hosts here list it: its card's title, state, ›)
        self.network
            .read(|app| history.set_meshes(app, me.as_deref()));
        // (each ask the chat's calls made, as its host's Inbox has it: in its call's place, or its form's)
        if let Some(item) = self.view.selected_chat.clone() {
            self.network.read(|app| {
                history.set_inbox(app, &item.host, &item.id);
                // (the chat's sign-in as its host has it: the card says it, unless this window's own goes on)
                let remote = app.hosts.remotes.get(&item.host);
                let login = remote.and_then(|r| r.attached.get(&item.id)).and_then(|a| a.login.clone().flatten());
                let mine = remote.is_none_or(|r| r.mine());
                let host = remote.filter(|_| !mine).and_then(|r| r.label().map(str::to_owned));
                history.set_chat_login(login.as_ref(), host.as_deref(), mine);
            });
        }
        // (the ask replied to answered elsewhere meanwhile: the box the chat's again)
        if let Some(to) = transcript::replying()
            && !self.network.read(|app| to.still(app))
        {
            transcript::set_replying(None);
        }
        if chat
            .as_ref()
            .is_none_or(|c| c.state != Some(client_core::wire::types::SessionState::Working))
        {
            history.settle();
        }
        let rows = history.rows();
        let now: Vec<(Row, Vec<Item>)> = rows
            .iter()
            .map(|r| {
                (
                    r.clone(),
                    r.items()
                        .iter()
                        .map(|i| history.items[*i].clone())
                        .collect(),
                )
            })
            .collect();
        let keep = if fresh {
            0
        } else {
            self.drawn_rows
                .iter()
                .zip(&now)
                .take_while(|(a, b)| a == b)
                .count()
        };
        self.rows = Rc::new(rows);
        self.drawn_rows = now;
        keep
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
        self.history = Rc::new(History::read(&transcript));
        transcript::forget_selection();
        self.history_key = Some(chat);
        self.disk_stamp = Some(stamp);
        Some((true, true))
    }

    /// The open chat attached on its host (its transcript and live messages come): once per connection.
    /// Whether the chat's host lists it (else it's one only on disk here: disk::list).
    fn listed(&self, chat: &HostItem) -> bool {
        self.network.read(|state| {
            state.hosts.remotes.get(&chat.host).is_some_and(|remote| {
                remote.chats.iter().any(|c| c.id == chat.id)
                    || remote.attached.contains_key(&chat.id)
            })
        })
    }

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
        if !self.listed(&chat) {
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
            match task.await {
                Ok(Ok(writes)) => {
                    let _ = weak.update(cx, |this, cx| this.ask_chat(chat, !writes, cx));
                }
                Ok(Err(error)) if client_core::banners::says_missing(&error.to_string()) => {
                    // (kept as attached: not tried again till its host's connection comes back)
                    let _ = weak.update(cx, |this, cx| this.chat_missing(chat, error.to_string(), cx));
                }
                Ok(Err(error)) => {
                let _ = weak.update(cx, |this, cx| {
                    // (said in the chat's banner too: #759)
                    this.chrome.watch.attach_failed(&error.to_string());
                    this.failure = Some(error.to_string());
                    this.attached = None;
                    cx.notify();
                });
                }
                Err(_) => {}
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
        let empty_ready = (self.view.selected_chat.is_none()
            || (self.view.selected_chat.is_some()
                && self
                    .frame
                    .current
                    .as_ref()
                    .is_some_and(|chat| chat.draft == Some(true))))
            && self.history.items.is_empty();
        let scene_in = self.backdrop.is_none() || self.scene_frame.is_some();
        if (shown || empty_ready) && !self.frame.groups.is_empty() && scene_in {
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
        self.new_host.clone().or_else(|| self.frame.local.clone())
    }

    /// The chat scrolled to the tool call id (the Git page's "Made by this chat: show the command"); false if it isn't
    /// among what's drawn.
    fn jump_to_tool(&mut self, id: &str) -> bool {
        let at = self.rows.iter().position(|row| {
            row.items().iter().any(|&i| {
                matches!(&self.history.items[i], client_core::transcript::Item::Tool(t) if t.id == id)
            })
        });
        if let Some(at) = at {
            self.list.scroll_to_reveal_item(at);
        }
        at.is_some()
    }

    fn current(&self) -> Option<&Session> {
        self.frame.current.as_ref()
    }

    /// The open chat's host has no session for it (session_missing): a chat that shows nothing becomes a new one, the
    /// box as it is; one this machine has a Claude transcript of is taken up again (once); else it's said once in the
    /// banner and not tried again.
    fn chat_missing(&mut self, chat: HostItem, error: String, cx: &mut Context<Self>) {
        if self.view.selected_chat.as_ref() != Some(&chat) {
            return;
        }
        let mine = self.frame.local.as_deref() == Some(chat.host.as_str());
        let shows_anything = !self.history.items.is_empty();
        let retaken = self.retaken.as_deref() == Some(chat.id.as_str());
        match client_core::chat::missing(&chat.id, mine, shows_anything, retaken) {
            client_core::chat::Missing::NewChat => {
                let cwd = self.cwd.clone();
                self.start(cwd, String::new(), Vec::new(), cx);
            }
            client_core::chat::Missing::TakeUp { cwd } => {
                self.retaken = Some(chat.id.clone());
                let Some(client) = self.network.client(&chat.host) else { return };
                let options = self.draft_options.clone();
                let id = chat.id.clone();
                let task = self.runtime.spawn(async move { client.adopt_chat(&id, &cwd, &options).await });
                cx.spawn(async move |weak, cx| {
                    let result = task.await;
                    let _ = weak.update(cx, |this, cx| {
                        match result {
                            Ok(Ok(_)) => {
                                this.attached = None;
                                this.keep_attached(cx);
                            }
                            Ok(Err(why)) => this.chrome.watch.take_up_failed(&why.to_string()),
                            Err(why) => this.failure = Some(why.to_string()),
                        }
                        this.chrome_refresh(cx);
                        cx.notify();
                    });
                })
                .detach();
            }
            client_core::chat::Missing::Say => {
                self.chrome.watch.attach_failed(&error);
                self.chrome_refresh(cx);
                cx.notify();
            }
        }
    }

    /// Whether the open chat's attach said this head may change it (false: its host lets it only read it).
    fn writes(&self) -> bool {
        !self
            .view
            .selected_chat
            .as_ref()
            .and_then(|chat| self.composer.asked.get(chat))
            .is_some_and(|asked| asked.reads_only)
    }

    /// Whether the open chat is read-only (read_only: chosen, archived, or its host lets this head only read it).
    pub(super) fn open_read_only(&self) -> bool {
        client_core::read_only::open_read_only(&self.chrome.settings(), self.current(), self.writes())
    }

    /// The open chat made read-only by choice, or not (☰ → Read-only session: set_read_only).
    pub(super) fn set_read_only(&mut self, on: bool, cx: &mut Context<Self>) {
        let Some(chat) = self.current() else { return };
        let change = client_core::read_only::choose(&self.chrome.settings(), chat, self.writes(), on);
        if let Some(change) = change
            && let Some(error) = self.chrome.save(change)
        {
            self.failure = Some(error);
        }
        self.menu = None;
        self.chrome_refresh(cx);
        cx.notify();
    }

    /// Open a blank new-chat draft (not listed in sidebar until typed/attached: B-136).
    pub(super) fn new_chat_draft(&mut self, host: Option<String>, cwd: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.save_draft(cx);
        self.menu = None;
        self.agent_draft = None;
        if let Some(h) = host {
            self.new_host = Some(h);
        }
        if let Some(c) = cwd {
            self.cwd = Some(c);
        }
        self.view.selected_chat = None;
        self.draft_options = ChatOptions::new_chat();
        self.history = Rc::new(History::default());
        self.rows = Rc::default();
        self.drawn_rows.clear();
        self.list.reset(0);
        transcript::forget_selection();
        self.history_key = None;
        self.load_draft(cx);
        self.refresh(cx);
        self.focus_box(window, cx);
    }

    /// Open a blank child draft under a Bot or chat (P578, P582, P766, P775).
    pub(super) fn new_agent_chat(&mut self, parent: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        let chat = self
            .network
            .read(|app| app.session(&parent).cloned())
            .or_else(|| self.disk.iter().find(|c| c.id == parent.id).cloned());
        let Some(chat) = chat else {
            self.new_chat_draft(Some(parent.host), self.cwd.clone(), window, cx);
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
        self.save_draft(cx);
        self.menu = None;
        self.new_host = Some(parent.host.clone());
        self.view.selected_chat = None;
        let mut opts = ChatOptions::from_session(&chat);
        opts.spawned_by = Some(draft.parent.clone());
        opts.bot_of = draft.bot_of.clone();
        opts.group = draft.group.clone();
        opts.account = draft.account.clone();
        self.draft_options = opts;
        if let Some(cwd) = &draft.cwd {
            self.cwd = Some(cwd.clone());
        }
        self.agent_draft = Some(draft);
        self.history = Rc::new(History::default());
        self.rows = Rc::default();
        self.drawn_rows.clear();
        self.list.reset(0);
        transcript::forget_selection();
        self.history_key = None;
        self.load_draft(cx);
        self.refresh(cx);
        self.focus_box(window, cx);
    }

    /// Cached Bot picture RenderImage (read-only; fetched in prefetch_bot_pictures: P841).
    pub(super) fn bot_avatar(&self, host: &str, session: &str) -> Option<Arc<gpui::RenderImage>> {
        let bytes = self
            .bot_pictures
            .get(&(host.to_owned(), session.to_owned()))?
            .as_ref()?;
        transcript::still_image(&format!("bot:{host}:{session}"), bytes)
    }

    /// Start async bot_picture fetches for any listed Bot whose picture hasn't been requested yet (P841).
    fn prefetch_bot_pictures(&mut self, cx: &mut Context<Self>) {
        let bots: Vec<(String, String)> = self
            .frame
            .groups
            .iter()
            .filter(|g| g.bots)
            .flat_map(|g| g.rows.iter().filter(|r| r.depth == 0))
            .map(|r| (r.host.clone(), r.chat.id.clone()))
            .collect();
        for (host, session) in bots {
            let key = (host.clone(), session.clone());
            if self.bot_pictures.contains_key(&key) {
                continue;
            }
            self.bot_pictures.insert(key, None);
            let Some(client) = self.network.client(&host) else {
                continue;
            };
            let (h, s) = (host, session);
            let req = s.clone();
            let task = self.runtime.spawn(async move { client.bot_picture(&req).await });
            cx.spawn(async move |weak, cx| {
                let Ok(Ok(Some(bytes))) = task.await else {
                    return;
                };
                let _ = weak.update(cx, |this, cx| {
                    this.bot_pictures.insert((h, s), Some(bytes));
                    cx.notify();
                });
            })
            .detach();
        }
    }

    fn open_chat(&mut self, chat: HostItem, window: &mut Window, cx: &mut Context<Self>) {
        self.menu = None;
        if self.view.selected_chat.as_ref() != Some(&chat) {
            self.save_draft(cx);
            self.agent_draft = None;
            self.chrome.watch.open(Some(chat.clone()));
            self.chrome.tabs.chat_swapped();
            self.view.open_chat(chat);
            self.failure = None;
            self.opened.borrow_mut().clear();
            self.history = Rc::new(History::default());
            transcript::forget_selection();
            self.history_key = None;
            self.list.reset(0);
            self.load_draft(cx);
            self.refresh(cx);
            if !self.open_read_only() {
                self.focus_box(window, cx);
            }
        }
        cx.notify();
    }

    /// A chat just started here shown (its box the new chat's, moved to it).
    fn show_chat(&mut self, chat: HostItem, cx: &mut Context<Self>) {
        self.chrome.watch.open(Some(chat.clone()));
        self.view.open_chat(chat);
        self.history = Rc::new(History::default());
        transcript::forget_selection();
        self.history_key = None;
        self.list.reset(0);
        self.load_draft(cx);
        self.refresh(cx);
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
                let _ = weak.update(cx, |this, cx| this.start(Some(cwd), String::new(), Vec::new(), cx));
            }
        })
        .detach();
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
                // (the picker on it at once, as the Python app's is; a mode's put back if it's refused: mode_answered)
                let was = self.draft_options.mode.clone();
                self.draft_options.apply(setting.clone());
                let mode = match &setting {
                    ChatSetting::Mode(value) => Some(value.clone()),
                    _ => None,
                };
                let id = chat.id.clone();
                let task = self
                    .runtime
                    .spawn(async move { client.control_chat(&id, &setting).await });
                cx.spawn(async move |weak, cx| {
                    let result = task.await;
                    let _ = weak.update(cx, |this, cx| {
                        match result {
                            Ok(Ok(request)) => {
                                if let Some(value) = mode {
                                    this.composer.mode_ask = Some(client_core::model_menus::ModeAsk {
                                        chat,
                                        request,
                                        value,
                                        was,
                                    });
                                }
                            }
                            Ok(Err(error)) => this.failure = Some(error.to_string()),
                            Err(_) => {}
                        }
                        cx.notify();
                    });
                })
                .detach();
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

    /// The button down on the scene where nothing of the window's own is: what's under it held (scenerender.press).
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
        let mode = cx.theme().mode;
        match frontend_gpui::theme::apply(&package, mode, Some(window), cx) {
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
fn dialogs_running_font() -> String {
    use client_core::prefs::GeneralSettings;
    static RUNNING: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    RUNNING
        .get_or_init(|| {
            client_core::state::Settings::load_default()
                .map(|s| s.code_font())
                .unwrap_or_else(|_| client_core::prefs::DEFAULT_CODE_FONT.to_owned())
        })
        .clone()
}

/// What a claude Baude starts inherits of this process's environment (baudelib.claude.claude_env): all but what
/// would make it take the session Baude runs inside (a terminal's claude, Claude Desktop's) for its own: its
/// transcript's label, its id, its messaging socket, its login and account, its claude's path, effort and --bare.
fn claude_env() -> std::collections::BTreeMap<String, String> {
    const HOST_SESSION_ENV: &[&str] = &[
        "CLAUDECODE",
        "CLAUDE_CODE_ENTRYPOINT",
        "CLAUDE_CODE_SESSION_ID",
        "CLAUDE_CODE_HOST_SESSION_ID",
        "CLAUDE_CODE_CHILD_SESSION",
        "CLAUDE_CODE_MESSAGING_SOCKET",
        "CLAUDE_CODE_MESSAGING_TOKEN",
        "CLAUDE_PID",
        "CLAUDE_CODE_DESKTOP_APP_VERSION",
        "CLAUDE_CODE_SESSION_ATTENDED",
        "CLAUDE_CODE_SDK_HAS_HOST_AUTH_REFRESH",
        "CLAUDE_CODE_HOST_AUTH_REFRESH_TIMEOUT_MS",
        "CLAUDE_CODE_SDK_HAS_OAUTH_REFRESH",
        "CLAUDE_CODE_SDK_HAS_SESSIONS_OAUTH_REFRESH",
        "CLAUDE_CODE_OAUTH_SCOPES",
        "CLAUDE_CODE_ACCOUNT_UUID",
        "CLAUDE_CODE_ORGANIZATION_UUID",
        "CLAUDE_CODE_USER_EMAIL",
        "CLAUDE_CODE_EXECPATH",
        "CLAUDE_EFFORT",
        "CLAUDE_CODE_SIMPLE",
    ];
    std::env::vars()
        .filter(|(key, _)| !HOST_SESSION_ENV.contains(&key.as_str()))
        .collect()
}
