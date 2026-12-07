//! The chat's chrome in GPUI (Banners.region, FindBar.region, UpdateBar, Shortcuts.region, MainTabs.region,
//! Tiles.region, Dialogs.region, SessionRowMenu.menu, ChatNotification.element): the chat banner over the chat, the
//! find bar, toasts at the window's foot, Update and the host state note in the sidebar, the window's keys and the
//! chat's zoom, a row's right-click menu and several rows picked, the alerts its items open, the Groups filter's Group
//! by and New Group…, panes, and notifications. What each says and does is client-core's (banners, find, update_bar,
//! shortcuts, session_menu, dialogs, groups, tiles, tabs, notify); this draws it.

use std::{
    collections::{BTreeSet, HashMap},
    path::PathBuf,
    time::{Duration, Instant},
};

use client_core::{
    banners::{self, BannerAction, ChatWatch, Gates, RestartToasts},
    chat_chrome as appwide,
    copy::say,
    dialogs::{self, Alert, GroupAsk, Look, TrashWhat},
    find::Find,
    groups::{self, GroupBy},
    notify::{self, Looking, Tell, Watch},
    session_menu::{self, Action, Entry, Menu as RowMenuItems, Picks, RowInfo},
    shortcuts::{self, Press, Shortcut, Zoom},
    state::{HostItem, LinkState, Settings, SettingsFile},
    tabs::Tabs,
    tiles::{Axis, Node, Tiles},
    update_bar::{self, Next, Updater},
};
use gpui::{
    AnyElement, AppContext, ClickEvent, Context, Div, Entity, FontWeight, InteractiveElement,
    IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Point,
    SharedString, StatefulInteractiveElement, Styled, Window, anchored, deferred, div,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme,
    button::ButtonVariants,
    input::{Input, InputEvent, InputState},
};
use serde_json::{Value, json};

use super::Shell;

/// A toast at the window's foot (adw's), gone after its time; its button does what it says.
pub(super) struct Toast {
    id: u64,
    text: String,
    button: Option<(String, ToastDoes)>,
    until: Instant,
    /// Restart toasts: the host it's of (gone: the restart let go on).
    restart: Option<String>,
}

#[derive(Clone)]
pub(super) enum ToastDoes {
    WaitingFor(String),
    Undo(groups::GroupState),
    RestartDaemon,
}

/// A row's menu, open.
pub(super) struct RowMenu {
    items: Vec<HostItem>,
    menu: RowMenuItems,
    at: Point<Pixels>,
    /// The submenu shown beside it (Move to Group): its (section, entry).
    sub: Option<(usize, usize)>,
}

/// An alert, open, and what its answer's for.
pub(super) struct Dialog {
    alert: Alert,
    input: Option<Entity<InputState>>,
    then: DialogFor,
}

#[derive(Clone)]
enum DialogFor {
    Rename {
        item: HostItem,
        current: String,
        bot: bool,
    },
    Trash(Vec<HostItem>),
    Group(GroupAsk),
    RotateAnyway {
        item: HostItem,
        demote: bool,
    },
    WaitingFor(String),
}

pub(super) struct Chrome {
    pub settings: Option<SettingsFile>,
    pub watch: ChatWatch,
    pub banner: Option<banners::Banner>,
    pub gates: Gates,
    dots: usize,
    toasts: Vec<Toast>,
    next_toast: u64,
    zoom_toast: Option<u64>,
    /// The zoom settings last said (another window's change taken in once, never this one's own put back before it's
    /// saved).
    zoom_said: Option<f64>,
    restart: RestartToasts,
    pub find: Find,
    pub find_open: bool,
    find_input: Entity<InputState>,
    pub zoom: Zoom,
    updater: Updater,
    root: PathBuf,
    quiet: update_bar::Quiet,
    pub tabs: Tabs,
    pub tiles: Tiles,
    pub picks: Picks,
    pub row_menu: Option<RowMenu>,
    /// A group's right-click menu in the Groups filter: the group, where.
    pub group_menu: Option<(String, Point<Pixels>)>,
    /// A link's right-click menu in the transcript: (label, value to copy) items, where (P763).
    pub link_menu: Option<(Vec<(String, String)>, Point<Pixels>)>,
    pub dialog: Option<Dialog>,
    notes: Watch,
    notified: HashMap<String, Option<u32>>,
    looked_apart: Option<(Option<i64>, Option<String>)>,
    host_note: Option<String>,
    update_shown: update_bar::UpdateShown,
    grouped_by: GroupBy,
}

impl Chrome {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let find_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(say("find.placeholder", &[])));
        cx.subscribe_in(
            &find_input,
            window,
            |this: &mut Shell, input, event, _, cx| match event {
                InputEvent::Change => {
                    let query = input.read(cx).value().to_string();
                    let texts = block_texts(this);
                    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
                    let first = this.first_visible_part();
                    this.chrome.find.search(&refs, &query, first);
                    this.reveal_match();
                    this.redraw_rows();
                    cx.notify();
                }
                InputEvent::PressEnter { secondary } => {
                    this.find_step(if *secondary { -1 } else { 1 }, cx);
                }
                _ => {}
            },
        )
        .detach();
        let settings = SettingsFile::open_default().ok();
        let current = settings
            .as_ref()
            .map(SettingsFile::current)
            .unwrap_or_default();
        let (commit, root) = update_bar::started();
        Self {
            zoom: Zoom::from_settings(&current),
            grouped_by: GroupBy::from_settings(&current),
            settings,
            watch: ChatWatch::default(),
            banner: None,
            gates: Gates::default(),
            dots: 1,
            toasts: Vec::new(),
            next_toast: 0,
            zoom_toast: None,
            zoom_said: None,
            restart: RestartToasts::default(),
            find: Find::default(),
            find_open: false,
            find_input,
            updater: Updater::new(commit),
            root,
            quiet: update_bar::Quiet::default(),
            tabs: Tabs::new(),
            tiles: Tiles::new(None, &say("sidebar.new_session", &[]), ""),
            picks: Picks::default(),
            row_menu: None,
            group_menu: None,
            link_menu: None,
            dialog: None,
            notes: Watch::default(),
            notified: HashMap::new(),
            looked_apart: None,
            host_note: None,
            update_shown: update_bar::UpdateShown::default(),
        }
    }

    pub fn settings(&self) -> Settings {
        self.settings
            .as_ref()
            .map(SettingsFile::current)
            .unwrap_or_default()
    }

    pub(super) fn save(&self, changes: serde_json::Map<String, Value>) -> Option<String> {
        self.settings
            .as_ref()
            .and_then(|s| s.update(changes).err())
            .map(|e| e.to_string())
    }

    pub(super) fn toast(&mut self, text: String, button: Option<(String, ToastDoes)>, seconds: u64) -> u64 {
        self.next_toast += 1;
        self.toasts.push(Toast {
            id: self.next_toast,
            text,
            button,
            until: Instant::now() + Duration::from_secs(seconds),
            restart: None,
        });
        self.next_toast
    }
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Each block's text, as find looks in it.
fn block_texts(shell: &Shell) -> Vec<String> {
    shell
        .history
        .items
        .iter()
        .map(client_core::transcript::Item::words)
        .collect()
}

impl Shell {
    /// The chrome's timers: the banner's dots and the toasts' time (every 350 ms), Update's looks (every 30 s), and a
    /// scene's state once settled (BAUDE_SCENE).
    pub(super) fn start_chrome(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(banners::DOTS_STEP_MS))
                    .await;
                let gone = weak
                    .update(cx, |this, cx| {
                        let before = this.chrome.toasts.len();
                        let now = Instant::now();
                        let mut let_go = Vec::new();
                        this.chrome.toasts.retain(|t| {
                            let keep = t.until > now;
                            if !keep && let Some(host) = &t.restart {
                                let_go.push(host.clone());
                            }
                            keep
                        });
                        for host in let_go {
                            if this.chrome.restart.gone(&host) {
                                this.send_restart(&host, "free");
                            }
                        }
                        let dots = this.chrome.banner.as_ref().is_some_and(|b| b.dots);
                        if dots {
                            this.chrome.dots = this.chrome.dots % 3 + 1;
                        }
                        if dots || this.chrome.toasts.len() != before {
                            cx.notify();
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_secs(update_bar::CHECK_S))
                    .await;
                if weak.update(cx, |this, cx| this.update_tick(cx)).is_err() {
                    break;
                }
            }
        })
        .detach();
        if let Ok(name) = std::env::var("BAUDE_SCENE") {
            // (the ready file's written once the scene's drawn, not once the chat is)
            let ready = self.ready_file.take();
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_secs(9)).await;
                let _ = weak.update(cx, |this, cx| {
                    this.chrome_scene(&name, cx);
                    cx.notify();
                });
                cx.background_executor()
                    .timer(Duration::from_millis(1500))
                    .await;
                if let Some(ready) = ready {
                    let _ = std::fs::write(ready, b"ready\n");
                }
            })
            .detach();
        }
    }

    fn chrome_scene(&mut self, name: &str, cx: &mut Context<Self>) {
        let first_row = || {
            self.frame
                .groups
                .iter()
                .filter(|g| !g.bots)
                .flat_map(|g| g.rows.iter())
                .find(|r| r.depth == 0)
                .map(|r| r.item())
        };
        eprintln!(
            "scene {name}: first row {:?}, {} groups",
            first_row(),
            self.frame.groups.len()
        );
        match name {
            "find" => {
                self.chrome.find_open = true;
                let texts = block_texts(self);
                let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
                self.chrome.find.open(None);
                let first = self.first_visible_part();
                self.chrome.find.search(&refs, "the", first);
                self.reveal_match();
                self.redraw_rows();
                let input = self.chrome.find_input.clone();
                let window = self.window;
                let _ = window.update(cx, |_, window, cx| {
                    input.update(cx, |input, cx| input.set_value("the", window, cx));
                });
            }
            "menu" => {
                if let Some(item) = first_row() {
                    // (where the Python scene points it: 60 px in, on the first chat row)
                    self.open_row_menu(item, gpui::point(px(70.), px(330.)), cx);
                    eprintln!("scene menu: open {}", self.chrome.row_menu.is_some());
                }
            }
            "rename" => {
                if let Some(item) = first_row() {
                    self.ask_rename(&item, cx);
                }
            }
            "trash" => {
                if let Some(item) = first_row() {
                    self.ask_trash(vec![item], cx);
                }
            }
            "groups" => self.menu = Some(super::Menu::Groups),
            "zoom" => {
                // (from the default: the zoom's kept in settings, so a run before this one's would add to it)
                self.chrome.zoom.key(Shortcut::ZoomReset);
                for _ in 0..2 {
                    self.chrome.zoom.key(Shortcut::ZoomIn);
                }
                self.zoom_changed();
            }
            "tiles" => {
                let chat = self.view.selected_chat.clone();
                let local = say("senders.local", &[]);
                self.chrome.tiles = Tiles::new(chat, &self.window_title(), &local);
                let spec = json!({"row": [self.chrome.tiles.layout(), {"kind": "chat"}]});
                let mut make = |ask: &client_core::tiles::NewPane| {
                    Ok(client_core::tiles::Pane {
                        id: String::new(),
                        kind: ask.kind,
                        title: say("sidebar.new_session", &[]),
                        host: ask.host.clone().unwrap_or_else(|| local.clone()),
                        chat: None,
                    })
                };
                if let Err(error) = self.chrome.tiles.set_layout(&spec, &mut make) {
                    eprintln!("scene tiles: {error}");
                }
            }
            other if other.starts_with("transcript-") => self.transcript_scene(other, cx),
            other => self.composer_scene(other, cx),
        }
    }

    fn window_title(&self) -> String {
        self.current()
            .map(desktop_title)
            .unwrap_or_else(|| say("sidebar.new_session", &[]))
    }

    /// After every refresh: the banner, the host note, Update, restart toasts, notifications, the groups.
    pub(super) fn chrome_refresh(&mut self, cx: &mut Context<Self>) {
        let mut watch = std::mem::take(&mut self.chrome.watch);
        let mut inputs = self
            .network
            .read(|app| banners::inputs_for(app, &mut watch, "Baude", now()));
        self.chrome.watch = watch;
        inputs.read_only = self.open_read_only();
        self.chrome.banner = banners::chat_banner(&inputs);
        self.chrome.gates = banners::gates(&inputs);
        let settings = self.chrome.settings();
        self.view.chat_groups = groups::chat_groups(&settings);
        self.chrome.grouped_by = GroupBy::from_settings(&settings);
        let said = settings.0.get("zoom").and_then(Value::as_f64);
        if said != self.chrome.zoom_said {
            self.chrome.zoom_said = said;
            if let Some(zoom) = said
                && (zoom - self.chrome.zoom.zoom).abs() > 0.001
            {
                self.chrome.zoom.set(zoom);
                self.redraw_rows();
            }
        }
        // the host state note: the host a new chat goes to, when it isn't reached
        let host = self.host_for_new();
        self.chrome.host_note = host.and_then(|host| {
            self.network.read(|app| {
                let r = app.hosts.remotes.get(&host)?;
                banners::host_state_note(&banners::HostSaid {
                    name: r.label().unwrap_or(&r.key).to_owned(),
                    mine: r.mine(),
                    reach: banners::Reach::of(&r.link),
                    stopping: r
                        .stopping
                        .as_ref()
                        .filter(|_| r.link != LinkState::Connected)
                        .map(|s| banners::Stop {
                            restart: s.restart == Some(true),
                            left: s.left.as_ref().and_then(|n| n.as_i64()),
                            procs: s.procs.as_ref().and_then(|n| n.as_i64()),
                        }),
                })
            })
        });
        // Update: the app's newer version, this machine's host process's waiting update
        let daemon = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine() && r.alive())
                .and_then(|r| r.info.as_ref()?.update.clone().flatten())
                .map(|u| u.to.map(|to| vec![to]).unwrap_or_default())
        });
        let blockers = update_bar::window_blockers(&[], self.chrome.dialog.is_some(), false);
        self.chrome.update_shown = update_bar::shown(
            &self.chrome.updater,
            daemon.as_deref(),
            &say("senders.local", &[]),
            &blockers,
        );
        self.restart_toasts();
        self.notifications();
        self.look_apart(cx);
    }

    /// This machine's host process and the app on different code: looked at off the main thread as its pid or
    /// commit changes, said once it's lasted (at once for another checkout's).
    fn look_apart(&mut self, cx: &mut Context<Self>) {
        let local = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .find(|r| r.mine() && r.alive())
                .and_then(|r| {
                    let info = r.info.as_ref()?;
                    Some((
                        info.pid.as_ref().and_then(|n| n.as_i64()),
                        info.commit.clone().flatten(),
                        info.checkout.clone().flatten(),
                        info.update.as_ref().is_some_and(Option::is_some),
                    ))
                })
        });
        let Some((pid, commit, checkout, daemon_waits)) = local else {
            return;
        };
        let key = (pid, commit.clone());
        if self.chrome.looked_apart.as_ref() == Some(&key) {
            return;
        }
        self.chrome.looked_apart = Some(key.clone());
        let started = self.chrome.updater.started.clone();
        let app_waits = self.chrome.updater.pending();
        let root = self.chrome.root.clone();
        let task = cx.background_executor().spawn(async move {
            banners::code_apart(
                started.as_deref(),
                commit.as_deref(),
                checkout.as_deref(),
                &root,
            )
            .map(|a| (a, checkout))
        });
        cx.spawn(async move |weak, cx| {
            let Ok((Some(apart), checkout)) = task.await else {
                return;
            };
            cx.background_executor()
                .timer(banners::apart_after(apart))
                .await;
            let _ = weak.update(cx, |this, cx| {
                if this.chrome.looked_apart.as_ref() != Some(&key) {
                    return;
                }
                if let Some(apart) = banners::apart_shown(apart, app_waits, daemon_waits) {
                    let folder = checkout.map(|c: String| {
                        client_core::desktop::pretty_path(&c, this.home.as_deref())
                    });
                    this.chrome.watch.apart = Some((apart, folder));
                    if apart == banners::Apart::Daemon {
                        // (#191: said as a toast too, with its restart)
                        this.chrome.toast(
                            banners::apart_said(apart, "Baude", None).0,
                            Some((
                                say("code_apart.restart_daemon", &[]),
                                ToastDoes::RestartDaemon,
                            )),
                            5,
                        );
                    }
                    this.refresh(cx);
                }
            });
        })
        .detach();
    }

    fn restart_toasts(&mut self) {
        let hosts: Vec<(String, String, bool, usize, bool)> = self.network.read(|app| {
            app.hosts
                .remotes
                .values()
                .filter(|r| r.alive())
                .filter_map(|r| {
                    let restart = r.info.as_ref()?.restart.clone().flatten()?;
                    Some((
                        r.key.clone(),
                        r.label().unwrap_or(&r.key).to_owned(),
                        r.mine(),
                        restart.blockers.len(),
                        restart.paused,
                    ))
                })
                .collect()
        });
        let lines = banners::restart_lines(&hosts);
        for line in self.chrome.restart.say(&lines, true) {
            self.chrome
                .toasts
                .retain(|t| t.restart.as_deref() != Some(line.key.as_str()));
            let id = self.chrome.toast(
                line.said.clone(),
                Some((
                    say("hosts.restart_details", &[]),
                    ToastDoes::WaitingFor(line.key.clone()),
                )),
                banners::RESTART_TOAST_S,
            );
            if let Some(t) = self.chrome.toasts.iter_mut().find(|t| t.id == id) {
                t.restart = Some(line.key.clone());
            }
        }
    }

    fn send_restart(&self, host: &str, how: &'static str) {
        if let Some(client) = self.network.client(host) {
            self.runtime.spawn(async move {
                let _ = appwide::ask(&client, json!({"op": "restart", "do": how})).await;
            });
        }
    }

    fn notifications(&mut self) {
        let (listings, fronts, ids) = self.network.read(|app| {
            let mut listings = Vec::new();
            let mut fronts = BTreeSet::new();
            let mut ids = HashMap::new();
            for r in app.hosts.remotes.values() {
                listings.push((r.key.clone(), r.chats.clone()));
                if let Some(info) = &r.info {
                    ids.insert(r.key.clone(), info.id.clone());
                    for front in info.front.iter().flatten() {
                        fronts.insert((front.host.clone(), front.session.clone()));
                    }
                }
            }
            (listings, fronts, ids)
        });
        let looking = Looking {
            here: self.view.selected_chat.clone(),
            fronts,
            on: self
                .chrome
                .settings()
                .0
                .get("notifications")
                .and_then(Value::as_bool)
                != Some(false),
        };
        let mut tells = Vec::new();
        for (host, chats) in &listings {
            tells.extend(self.chrome.notes.listed(host, chats));
        }
        for tell in tells {
            match tell {
                Tell::Post {
                    item,
                    happened,
                    title,
                } => {
                    let host_id = ids.get(&item.host).cloned().unwrap_or_default();
                    if !notify::should_post(&looking, &item, &host_id) {
                        continue;
                    }
                    let key = notify::key(&item);
                    let body = happened.body(&title);
                    let logo = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../schema/icons/apps/baude.svg");
                    let bot = self.network.read(|app| {
                        app.session(&item)
                            .is_some_and(|c| c.bot.as_ref().is_some_and(Option::is_some))
                    });
                    let client = bot.then(|| self.network.client(&item.host)).flatten();
                    let session = item.id.clone();
                    // (posted off the main thread, with the Bot's picture beside it: P449)
                    let task = self.runtime.spawn(async move {
                        let mut icon = Some(logo);
                        if let Some(client) = client
                            && let Ok(Some(bytes)) = client.bot_picture(&session).await
                            && let Some(png) = notify::bot_picture(&bytes, None)
                        {
                            let path = std::env::temp_dir().join(format!("baude-bot-{session}.png"));
                            if std::fs::write(&path, png).is_ok() {
                                icon = Some(path);
                            }
                        }
                        let _ = tokio::task::spawn_blocking(move || {
                            notify::post(&key, &title, &body, icon.as_deref())
                        })
                        .await;
                    });
                    let key = notify::key(&item);
                    self.chrome.notified.insert(key, None);
                    drop(task);
                }
                Tell::Withdraw(key) => {
                    if let Some(id) = self.chrome.notified.remove(&key) {
                        self.runtime.spawn_blocking(move || notify::withdraw(id));
                    }
                }
            }
        }
    }

    fn update_tick(&mut self, cx: &mut Context<Self>) {
        let auto = update_bar::auto_restart(&self.chrome.settings());
        let next = self.chrome.updater.tick(auto);
        self.run_update(next, cx);
    }

    fn run_update(&mut self, next: Next, cx: &mut Context<Self>) {
        let Some(started) = self.chrome.updater.started.clone() else {
            return;
        };
        let root = self.chrome.root.clone();
        match next {
            Next::Nothing => {}
            Next::Restart => restart_app(),
            Next::LookOffered | Next::LookCheck => {
                let check = next == Next::LookCheck;
                let clicked = self.chrome.updater.busy;
                let task = cx.background_executor().spawn(async move {
                    if check {
                        update_bar::check(
                            &started,
                            &root,
                            &update_bar::cargo_builds("frontend-gpui", "gpui"),
                        )
                    } else {
                        update_bar::offered(&started, &root)
                    }
                });
                cx.spawn(async move |weak, cx| {
                    let look = task.await;
                    let _ = weak.update(cx, |this, cx| {
                        let next = if clicked {
                            this.chrome.updater.applied(look)
                        } else if check {
                            let idle = this.chrome.quiet.quiet(true);
                            this.chrome.updater.found(look, idle)
                        } else {
                            this.chrome.updater.seen(look)
                        };
                        this.run_update(next, cx);
                        this.refresh(cx);
                    });
                })
                .detach();
            }
        }
    }

    // ---- keys and the zoom

    /// A key pressed anywhere in the window (taken before the focused input: ⌘B, ⌘F are the window's).
    pub(super) fn chrome_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chrome.quiet.input();
        let keys = &event.keystroke;
        let key = match keys.key.as_str() {
            "enter" => "return",
            "-" => "minus",
            "=" => "equal",
            "+" => "plus",
            "0" => "0",
            other => other,
        }
        .to_lowercase();
        // (a row's menu open: its items' own keys pick them)
        if let Some(menu) = &self.chrome.row_menu
            && !keys.modifiers.control
            && !keys.modifiers.platform
            && let Some(c) = key.chars().next().filter(|_| key.chars().count() == 1)
        {
            if let Some((s, e)) = session_menu::by_key(&menu.menu, c) {
                cx.stop_propagation();
                self.row_menu_pick(s, e, None, cx);
                return;
            }
        }
        let press = Press {
            key: &key,
            ctrl: keys.modifiers.control,
            alt: keys.modifiers.alt,
            shift: keys.modifiers.shift,
            meta: keys.modifiers.platform,
            mac: cfg!(target_os = "macos"),
            on_row: false,
            in_box: false,
        };
        let Some(shortcut) = shortcuts::resolve(&press) else {
            return;
        };
        if self.shortcut(shortcut, window, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn shortcut(
        &mut self,
        shortcut: Shortcut,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // (a code tab shown: its find, its Esc, its zoom)
        if matches!(shortcut, Shortcut::Find | Shortcut::Escape | Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::ZoomReset)
            && self.code_key(shortcut, window, cx)
        {
            return true;
        }
        match shortcut {
            Shortcut::CloseTab => {
                let key = self.chrome.tabs.selected.clone();
                self.close_tab(Some(&key), cx)
            }
            Shortcut::Back | Shortcut::Forward => {
                let went = if shortcut == Shortcut::Back { self.chrome.tabs.back() } else { self.chrome.tabs.forward() };
                match went {
                    client_core::tabs::Went::Nothing => false,
                    client_core::tabs::Went::Shown(key) => {
                        let line = self.chrome.tabs.place().and_then(|p| p.line);
                        self.code_went(&key, line);
                        true
                    }
                    client_core::tabs::Went::Reopen(_) => {
                        self.chrome.tabs.gone();
                        true
                    }
                }
            }
            Shortcut::Escape => {
                if super::glossary::is_open() {
                    self.close_glossary(cx);
                } else if self.chrome.dialog.is_some() {
                    self.answer("cancel", cx);
                } else if self.chrome.row_menu.is_some() {
                    self.chrome.row_menu = None;
                } else if self.chrome.find_open {
                    self.close_find();
                } else if self.menu.is_some() {
                    self.menu = None;
                } else {
                    return false;
                }
                true
            }
            Shortcut::NewChat => {
                let cwd = self.cwd.clone();
                self.start(cwd, String::new(), Vec::new(), cx);
                true
            }
            Shortcut::ToggleSidebar => {
                self.sidebar = !self.sidebar;
                true
            }
            Shortcut::TogglePanel => {
                self.view.side_panel_open = !self.view.side_panel_open;
                true
            }
            Shortcut::FocusSearch => {
                self.sidebar = true;
                let search = self.search.clone();
                search.update(cx, |input, cx| input.focus(window, cx));
                true
            }
            Shortcut::Find => {
                self.chrome.find_open = true;
                self.chrome.find.open(None);
                let input = self.chrome.find_input.clone();
                input.update(cx, |input, cx| input.focus(window, cx));
                true
            }
            Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::ZoomReset => {
                if self.chrome.zoom.key(shortcut) {
                    self.zoom_changed();
                }
                true
            }
            Shortcut::Palette => {
                self.open_glossary(window, cx);
                true
            }
            Shortcut::Rename => {
                if let Some(item) = self.view.selected_chat.clone() {
                    self.ask_rename(&item, cx);
                }
                true
            }
            _ => false,
        }
    }

    /// A tab's ×, or Ctrl+W on the tab shown: closed unless pinned (a code tab's page let go). Whether it closed.
    fn close_tab(&mut self, key: Option<&str>, cx: &mut Context<Self>) -> bool {
        let Some(key) = key else { return false };
        let closed = self.chrome.tabs.close(key).is_some();
        if closed {
            super::transcript::code_closed(key);
            cx.notify();
        }
        closed
    }

    /// Ctrl+scroll over the chat: its zoom (60 px a step on a touchpad).
    pub(super) fn chrome_scroll(&mut self, event: &gpui::ScrollWheelEvent, cx: &mut Context<Self>) {
        let primary =
            event.modifiers.control || cfg!(target_os = "macos") && event.modifiers.platform;
        if !primary {
            return;
        }
        let (dy, wheel) = match event.delta {
            gpui::ScrollDelta::Lines(lines) => (-f64::from(lines.y), true),
            gpui::ScrollDelta::Pixels(pixels) => (-f64::from(f32::from(pixels.y)), false),
        };
        if dy != 0.0 && self.chrome.zoom.scroll(dy, wheel) {
            self.zoom_changed();
        }
        cx.stop_propagation();
        cx.notify();
    }

    fn zoom_changed(&mut self) {
        let _ = self.chrome.save(self.chrome.zoom.saved());
        self.chrome.zoom_said = Some(self.chrome.zoom.zoom);
        self.redraw_rows();
        let title = shortcuts::zoom_toast(self.chrome.zoom.zoom);
        if let Some(id) = self.chrome.zoom_toast
            && let Some(toast) = self.chrome.toasts.iter_mut().find(|t| t.id == id)
        {
            toast.text = title;
            toast.until = Instant::now() + Duration::from_secs(shortcuts::ZOOM_TOAST_S.max(1));
            return;
        }
        self.chrome.zoom_toast = Some(self.chrome.toast(
            title,
            None,
            shortcuts::ZOOM_TOAST_S.max(1),
        ));
    }

    // ---- find

    /// First history item index currently visible at the top of the transcript scroller (B-127).
    fn first_visible_part(&self) -> Option<usize> {
        let top = self.list.logical_scroll_top().item_ix;
        self.rows
            .get(top)
            .and_then(|r| r.items().first().copied())
            .or_else(|| self.rows.last().and_then(|r| r.items().first().copied()))
    }

    fn find_step(&mut self, by: isize, cx: &mut Context<Self>) {
        let texts = block_texts(self);
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        self.chrome.find.step(&refs, by);
        self.reveal_match();
        self.redraw_rows();
        cx.notify();
    }

    fn reveal_match(&mut self) {
        if let Some(m) = self.chrome.find.current_match()
            && let Some(row) = self.rows.iter().position(|r| r.items().contains(&m.part))
        {
            self.list.scroll_to_reveal_item(row);
        }
    }

    fn close_find(&mut self) {
        self.chrome.find.close();
        self.chrome.find_open = false;
        self.redraw_rows();
    }

    /// The block with the current match, for the transcript's mark.
    pub(super) fn found_part(&self) -> Option<usize> {
        self.chrome
            .find_open
            .then(|| self.chrome.find.current_match().map(|m| m.part))
            .flatten()
    }

    // ---- drawn

    /// Over the chat: its banner, then the find bar; the chat (or its panes, tiled) under them.
    pub(super) fn chrome_chat(&self, body: Div, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let banner = self.chrome.banner.as_ref().map(|banner| {
            let (shown, rest) = if banner.dots {
                banners::dotted(&banner.text, self.chrome.dots)
            } else {
                (banner.text.clone(), String::new())
            };
            let label = gpui::StyledText::new(format!("{shown}{rest}")).with_highlights([(
                shown.len()..shown.len() + rest.len(),
                gpui::HighlightStyle {
                    fade_out: Some(1.0),
                    ..Default::default()
                },
            )]);
            div()
                .id("chat-banner")
                .flex()
                .flex_row()
                .items_center()
                .justify_center()
                .gap(px(12.))
                .min_h(px(46.))
                .px(px(12.))
                .py(px(6.))
                .bg(theme.accent)
                .text_color(theme.accent_foreground)
                .child(div().flex_shrink().text_center().child(label))
                .children(banner.button.clone().map(|(label, action)| {
                    gpui_component::button::Button::new("banner-button")
                        .label(label)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.banner_clicked(action.clone(), cx)
                        }))
                }))
        });
        let find = self.chrome.find_open.then(|| {
            let count = self.chrome.find.count().text();
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(4.))
                .px(px(12.))
                .py(px(6.))
                .border_b_1()
                .border_color(theme.border)
                .child(
                    div()
                        .flex_1()
                        .child(Input::new(&self.chrome.find_input).cleanable(true)),
                )
                .child(
                    div()
                        .min_w(px(80.))
                        .text_right()
                        .text_size(px(12.))
                        .text_color(theme.muted_foreground)
                        .child(count),
                )
                .child(
                    super::view::flat_icon(
                        "find-prev",
                        "adwaita/go-up-symbolic.svg",
                        theme.foreground,
                    )
                    .tooltip(say("find.previous", &[]))
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(-1, cx))),
                )
                .child(
                    super::view::flat_icon(
                        "find-next",
                        "adwaita/go-down-symbolic.svg",
                        theme.foreground,
                    )
                    .tooltip(say("find.next", &[]))
                    .on_click(cx.listener(|this, _, _, cx| this.find_step(1, cx))),
                )
                .child(
                    super::view::flat_icon(
                        "find-close",
                        "adwaita/window-close-symbolic.svg",
                        theme.foreground,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.close_find();
                        cx.notify();
                    })),
                )
        });
        let tabs = self.chrome.tabs.bar_shown().then(|| self.tab_bar(cx));
        // (a code tab shown: its page in the chat's place)
        let ctx = self.transcript_ctx(600., cx);
        let body = match self.code_page(&ctx, cx) {
            Some(code) => div().flex().flex_col().flex_1().min_h_0().child(code),
            None => body,
        };
        let main = if self.chrome.tiles.tiled() {
            self.tiled(body, cx)
        } else {
            body
        };
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h_0()
            .children(banner)
            .children(find)
            .children(tabs)
            .child(main)
            .on_scroll_wheel(cx.listener(|this, event, _, cx| this.chrome_scroll(event, cx)))
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let mut bar = div()
            .flex()
            .flex_row()
            .h(px(34.))
            .gap(px(2.))
            .px(px(6.))
            .border_b_1()
            .border_color(theme.border);
        for tab in &self.chrome.tabs.tabs {
            let current = tab.key == self.chrome.tabs.selected;
            let key = tab.key.clone();
            bar = bar.child(
                div()
                    .id(SharedString::from(format!("tab:{}", tab.key)))
                    .flex()
                    .items_center()
                    .px(px(10.))
                    .rounded(px(6.))
                    .when(current, |el| el.bg(theme.foreground.opacity(0.1)))
                    .gap(px(6.))
                    .tooltip({
                        let tip: SharedString = tab.tooltip.clone().into();
                        move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                    })
                    .child({
                        // Its themed icon, text-x-generic-symbolic where that isn't drawn (as GTK's names fall back).
                        let dir = if tab.icon.starts_with("baude-") { "baude" } else { "adwaita" };
                        let path = format!("{dir}/{}.svg", tab.icon);
                        let path = if crate::assets::icon(&path).is_some() {
                            path
                        } else {
                            "adwaita/text-x-generic-symbolic.svg".to_owned()
                        };
                        gpui::svg().path(path).size(px(16.)).flex_shrink_0().text_color(theme.foreground)
                    })
                    .child(tab.title.clone())
                    .when(!tab.pinned, |el| {
                        let key = tab.key.clone();
                        el.child(
                            div()
                                .id(SharedString::from(format!("tab-close:{}", tab.key)))
                                .rounded(px(4.))
                                .hover(|el| el.bg(theme.foreground.opacity(0.1)))
                                .child(gpui::svg().path("adwaita/window-close-symbolic.svg").size(px(14.)).text_color(theme.foreground))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.close_tab(Some(&key), cx);
                                })),
                        )
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chrome.tabs.show(&key, None);
                        cx.notify();
                    })),
            );
        }
        bar
    }

    /// The panes, as the layout has them: the chat with the keys drawn, the others their kind and host till
    /// they're open here.
    fn tiled(&self, body: Div, cx: &mut Context<Self>) -> Div {
        let theme = cx.theme().clone();
        let tiles = &self.chrome.tiles;
        let keyed = tiles.keyed_chat().map(|p| p.id.clone());
        let mut body = Some(body);
        fn build(
            node: &Node,
            tiles: &Tiles,
            keyed: &Option<String>,
            body: &mut Option<Div>,
            theme: &gpui_component::Theme,
        ) -> AnyElement {
            match node {
                Node::Pane(id) => {
                    let pane = &tiles.panes[id];
                    let inner: AnyElement = if keyed.as_ref() == Some(id)
                        && let Some(b) = body.take()
                    {
                        b.into_any_element()
                    } else {
                        div()
                            .flex()
                            .flex_col()
                            .flex_1()
                            .items_center()
                            .justify_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::BOLD)
                                    .child(pane.title.clone()),
                            )
                            .child(
                                div()
                                    .text_color(theme.muted_foreground)
                                    .child(pane.host.clone()),
                            )
                            .into_any_element()
                    };
                    let current = tiles.current == *id;
                    div()
                        .flex()
                        .flex_col()
                        .flex_1()
                        .min_w_0()
                        .min_h_0()
                        .border_2()
                        .border_color(if current {
                            theme.ring
                        } else {
                            gpui::transparent_black()
                        })
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap(px(7.))
                                .px(px(8.))
                                .py(px(4.))
                                .child(
                                    div()
                                        .font_weight(FontWeight::BOLD)
                                        .child(pane.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_color(theme.muted_foreground)
                                        .child(pane.host.clone()),
                                ),
                        )
                        .child(div().flex().flex_1().min_h_0().child(inner))
                        .into_any_element()
                }
                Node::Split {
                    axis,
                    children,
                    sizes,
                } => {
                    let total: f64 = sizes.iter().sum();
                    let mut split = div().flex().flex_1().min_h_0().min_w_0().gap(px(1.));
                    split = match axis {
                        Axis::Row => split.flex_row(),
                        Axis::Column => split.flex_col(),
                    };
                    for (child, size) in children.iter().zip(sizes) {
                        split = split.child(
                            div()
                                .flex()
                                .flex_basis(gpui::relative((size / total) as f32))
                                .flex_grow()
                                .min_w_0()
                                .min_h_0()
                                .child(build(child, tiles, keyed, body, theme)),
                        );
                    }
                    split.into_any_element()
                }
            }
        }
        div()
            .flex()
            .flex_1()
            .min_h_0()
            .child(build(&tiles.root, tiles, &keyed, &mut body, &theme))
    }

    fn banner_clicked(&mut self, action: BannerAction, cx: &mut Context<Self>) {
        match action {
            BannerAction::NewChat => {
                let cwd = self.cwd.clone();
                self.start(cwd, String::new(), Vec::new(), cx);
            }
            BannerAction::Apart(_) => {
                self.chrome.watch.apart = None;
                restart_app();
            }
            BannerAction::Subscriptions | BannerAction::RestartWedged(_) => {}
        }
        cx.notify();
    }

    /// The sidebar's foot: Update (or why a newer version can't be restarted onto).
    pub(super) fn update_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let shown = &self.chrome.update_shown;
        if !shown.visible() {
            return None;
        }
        let theme = cx.theme().clone();
        Some(
            div()
                .flex()
                .flex_col()
                .border_t_1()
                .border_color(theme.border)
                .when(shown.button, |el| {
                    el.child(
                        div().p(px(4.)).child(
                            gpui_component::button::Button::new("update")
                                .ghost()
                                .label(say("update_bar.update", &[]))
                                .loading(shown.busy)
                                .tooltip(shown.tooltip.clone())
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let next = this.chrome.updater.apply();
                                    this.run_update(next, cx);
                                    cx.notify();
                                })),
                        ),
                    )
                })
                .children(shown.reason.clone().map(|why| {
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .text_size(px(12.5))
                        .text_color(theme.muted_foreground)
                        .child(why)
                })),
        )
    }

    /// Under the sidebar's filters: what's become of the host a new chat goes to.
    pub(super) fn host_note(&self, cx: &mut Context<Self>) -> Option<Div> {
        let note = self.chrome.host_note.clone()?;
        let theme = cx.theme().clone();
        Some(
            div()
                .mx(px(8.))
                .mb(px(6.))
                .p(px(12.))
                .rounded(px(8.))
                .text_center()
                .text_color(theme.muted_foreground)
                .child(note),
        )
    }

    /// Over everything: toasts, an open row menu, an open alert.
    pub(super) fn chrome_overlays(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let theme = cx.theme().clone();
        let mut out = Vec::new();
        if let Some(menu) = &self.chrome.row_menu {
            out.push(self.row_menu_view(menu, cx).into_any_element());
        }
        if !self.chrome.toasts.is_empty() {
            let mut column = div().flex().flex_col().items_center().gap(px(6.));
            for toast in self.chrome.toasts.iter().rev().take(1) {
                let id = toast.id;
                column = column.child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.))
                        .min_h(px(42.))
                        .pl(px(18.))
                        .pr(px(6.))
                        .rounded_full()
                        .bg(gpui::hsla(0., 0., 0.2, 0.95))
                        .text_color(gpui::white())
                        .shadow_md()
                        .child(toast.text.clone())
                        .children(toast.button.clone().map(|(label, does)| {
                            gpui_component::button::Button::new(SharedString::from(format!(
                                "toast-button-{id}"
                            )))
                            .ghost()
                            .label(label)
                            .on_click(cx.listener(
                                move |this, _, window, cx| {
                                    this.toast_clicked(id, does.clone(), window, cx)
                                },
                            ))
                        }))
                        .child(
                            super::view::flat_icon(
                                SharedString::from(format!("toast-close-{id}")),
                                "adwaita/window-close-symbolic.svg",
                                gpui::white(),
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    this.chrome.toasts.retain(|t| t.id != id);
                                    cx.notify();
                                },
                            )),
                        ),
                );
            }
            out.push(
                div()
                    .absolute()
                    .bottom(px(24.))
                    .left_0()
                    .right_0()
                    .flex()
                    .justify_center()
                    .child(column)
                    .into_any_element(),
            );
        }
        if let Some((items, at)) = self.chrome.link_menu.clone() {
            let mut menu = div()
                .id("link-menu")
                .flex()
                .flex_col()
                .min_w(px(170.))
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .shadow_md()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _, _, cx| {
                    this.chrome.link_menu = None;
                    cx.notify();
                }));
            for (i, (label, copied)) in items.into_iter().enumerate() {
                menu = menu.child(
                    super::view::menu_button_pub(
                        SharedString::from(format!("link-menu-{i}")),
                        label,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.chrome.link_menu = None;
                        cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()));
                        cx.notify();
                    })),
                );
            }
            out.push(
                div()
                    .absolute()
                    .left(at.x)
                    .top(at.y)
                    .child(menu)
                    .into_any_element(),
            );
        }
        if let Some((group, at)) = self.chrome.group_menu.clone() {
            let mut menu = div()
                .id("group-menu")
                .flex()
                .flex_col()
                .min_w(px(180.))
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .shadow_md()
                .occlude()
                .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                    this.chrome.group_menu = None;
                    cx.notify();
                }));
            for (key, delete) in [
                ("sidebar.rename_group_ellipsis", false),
                ("sidebar.delete_group", true),
            ] {
                let group = group.clone();
                menu = menu.child(
                    super::view::menu_button_pub(key, say(key, &[]), false).on_click(cx.listener(
                        move |this, _, _, cx| {
                            this.chrome.group_menu = None;
                            if delete {
                                this.delete_group(&group, cx);
                            } else {
                                this.ask_group(GroupAsk::Rename { old: group.clone() }, cx);
                            }
                        },
                    )),
                );
            }
            out.push(
                deferred(anchored().position(at).child(menu))
                    .with_priority(3)
                    .into_any_element(),
            );
        }
        if let Some(dialog) = &self.chrome.dialog {
            out.push(self.dialog_view(dialog, &theme, cx).into_any_element());
        }
        out.extend(self.glossary_view(cx));
        out
    }

    fn toast_clicked(
        &mut self,
        id: u64,
        does: ToastDoes,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.chrome.toasts.retain(|t| t.id != id);
        match does {
            ToastDoes::WaitingFor(host) => self.waiting_for(host, cx),
            ToastDoes::Undo(before) => {
                if let Some(error) = self.chrome.save(before.restored()) {
                    self.chrome.toast(error, None, 5);
                }
                self.refresh(cx);
            }
            ToastDoes::RestartDaemon => {
                if let Some(host) = self.frame.local.clone() {
                    self.send_restart(&host, "free");
                }
            }
        }
        cx.notify();
    }

    fn waiting_for(&mut self, host: String, cx: &mut Context<Self>) {
        self.send_restart(&host, "pause");
        let blockers: Vec<String> = self.network.read(|app| {
            app.hosts
                .remotes
                .get(&host)
                .and_then(|r| r.info.as_ref()?.restart.clone().flatten())
                .map(|r| r.blockers.into_iter().map(|b| b.name).collect())
                .unwrap_or_default()
        });
        let body = if blockers.is_empty() {
            say("hosts.restart_nothing", &[])
        } else {
            blockers.join("\n")
        };
        self.chrome.dialog = Some(Dialog {
            alert: Alert {
                heading: say("hosts.restart_blockers", &[]),
                body: Some(body),
                entry: None,
                responses: vec![
                    dialogs::Response {
                        id: "free",
                        label: say("common.close", &[]),
                        look: Look::Plain,
                    },
                    dialogs::Response {
                        id: "now",
                        label: say("hosts.force_restart", &[]),
                        look: Look::Destructive,
                    },
                ],
                default: "free",
                close: "free",
            },
            input: None,
            then: DialogFor::WaitingFor(host),
        });
        cx.notify();
    }

    // ---- a row's menu

    /// A row right-clicked (or several picked): its menu, at the pointer.
    pub(super) fn open_row_menu(
        &mut self,
        item: HostItem,
        at: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        let many = self.chrome.picks.many(&item.id);
        let (menu, items) = if let Some(n) = many {
            let items = self
                .chrome
                .picks
                .chosen
                .iter()
                .map(|id| HostItem {
                    host: item.host.clone(),
                    id: id.clone(),
                })
                .collect();
            (session_menu::many_menu(n), items)
        } else {
            let settings = self.chrome.settings();
            let cut = self.chrome.picks.cut.len();
            let chat = self.chat_of(&item);
            let menu = self.network.read(|app| {
                let remote = app.hosts.remotes.get(&item.host)?;
                let chat = chat.as_ref()?;
                let host_group = remote.info.as_ref().and_then(|i| i.group.as_deref());
                let chats = app.hosts.remotes.values().flat_map(|r| {
                    let g = r.info.as_ref().and_then(|i| i.group.as_deref());
                    r.chats.iter().map(move |c| (c, g))
                });
                Some(session_menu::row_menu(&RowInfo {
                    chat: Some(chat),
                    // (on a host: one its host lists, not one only read from this machine's disk)
                    remote: remote.chats.iter().any(|c| c.id == chat.id),
                    host_alive: remote.alive(),
                    host_deactivated: remote.deactivated,
                    dead: !remote.alive(),
                    host_ops: remote
                    .info
                    .as_ref()
                    .and_then(|i| i.ops.as_ref())
                    .map(|ops| ops.iter().cloned().collect()),
                    top: chat.spawned_by.as_ref().is_none_or(Option::is_none),
                    unsaved: false,
                    archived: chat.archived == Some(true),
                    active: session_menu::working(chat),
                    group: groups::chat_group(chat, host_group, &groups::chat_groups(&settings)),
                    groups: groups::known_groups(&settings, chats),
                    cut,
                }))
            });
            let Some(menu) = menu else { return };
            (menu, vec![item])
        };
        if menu.is_empty() {
            return;
        }
        self.menu = None;
        self.chrome.row_menu = Some(RowMenu {
            items,
            menu,
            at,
            sub: None,
        });
        cx.notify();
    }

    /// A row clicked with Ctrl/⌘ or Shift: picked with the others (#856). True: taken (not opened).
    pub(super) fn row_clicked(&mut self, item: &HostItem, event: &ClickEvent) -> bool {
        let m = event.modifiers();
        let toggle = m.control || m.platform;
        let order: Vec<String> = self
            .frame
            .groups
            .iter()
            .flat_map(|g| g.rows.iter().map(|r| r.chat.id.clone()))
            .collect();
        self.chrome.picks.click(&item.id, toggle, m.shift, &order);
        toggle || m.shift
    }

    pub(super) fn row_lit(&self, item: &HostItem) -> (bool, bool) {
        (
            self.chrome.picks.lit(&item.id),
            self.chrome.picks.is_cut(&item.id),
        )
    }

    fn row_menu_view(&self, menu: &RowMenu, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let theme = cx.theme().clone();
        let marks = session_menu::menu_mnemonics(&menu.menu);
        let column = |id: &'static str| {
            div()
                .id(id)
                .flex()
                .flex_col()
                .min_w(px(180.))
                .p_1()
                .rounded_lg()
                .border_1()
                .border_color(theme.border)
                .bg(theme.popover)
                .text_color(theme.popover_foreground)
                .shadow_md()
                .occlude()
        };
        let entry_row =
            |id: SharedString, label: String, enabled: bool, ticked: bool, arrow: bool| {
                div()
                    .id(id)
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.))
                    .h(px(30.))
                    .px(px(10.))
                    .rounded(px(6.))
                    .when(enabled, |el| {
                        el.cursor_pointer()
                            .hover(|s| s.bg(theme.foreground.opacity(0.08)))
                    })
                    .when(!enabled, |el| el.opacity(0.5))
                    .child(div().flex_1().child(label))
                    .when(ticked, |el| el.child("✓"))
                    .when(arrow, |el| el.child("›"))
            };
        let mut main = column("row-menu");
        let mut sub_view = None;
        for (s, section) in menu.menu.iter().enumerate() {
            if s > 0 {
                main = main.child(div().h(px(1.)).my(px(4.)).bg(theme.border));
            }
            for (e, entry) in section.iter().enumerate() {
                let _ = marks.get(s).and_then(|m| m.get(e));
                match entry {
                    Entry::Item {
                        label,
                        enabled,
                        ticked,
                        ..
                    } => {
                        let enabled = *enabled;
                        main = main.child(
                            entry_row(
                                SharedString::from(format!("row-menu-{s}-{e}")),
                                label.clone(),
                                enabled,
                                *ticked,
                                false,
                            )
                            .when(enabled, |el| {
                                el.on_click(cx.listener(move |this, _, _, cx| {
                                    this.row_menu_pick(s, e, None, cx)
                                }))
                            }),
                        );
                    }
                    Entry::Submenu { label, sections } => {
                        main = main.child(
                            entry_row(
                                SharedString::from(format!("row-menu-{s}-{e}")),
                                label.clone(),
                                true,
                                false,
                                true,
                            )
                            .on_click(cx.listener(
                                move |this, _, _, cx| {
                                    if let Some(menu) = this.chrome.row_menu.as_mut() {
                                        menu.sub = if menu.sub == Some((s, e)) {
                                            None
                                        } else {
                                            Some((s, e))
                                        };
                                    }
                                    cx.notify();
                                },
                            )),
                        );
                        if menu.sub == Some((s, e)) {
                            let mut sub = column("row-submenu");
                            for (ss, part) in sections.iter().enumerate() {
                                if ss > 0 {
                                    sub = sub.child(div().h(px(1.)).my(px(4.)).bg(theme.border));
                                }
                                for (ee, item) in part.iter().enumerate() {
                                    if let Entry::Item { label, ticked, .. } = item {
                                        sub = sub.child(
                                            entry_row(
                                                SharedString::from(format!("row-sub-{ss}-{ee}")),
                                                label.clone(),
                                                true,
                                                *ticked,
                                                false,
                                            )
                                            .on_click(
                                                cx.listener(move |this, _, _, cx| {
                                                    this.row_menu_pick(s, e, Some((ss, ee)), cx)
                                                }),
                                            ),
                                        );
                                    }
                                }
                            }
                            sub_view = Some(sub);
                        }
                    }
                }
            }
        }
        let at = menu.at;
        deferred(
            anchored()
                .position(at)
                .snap_to_window_with_margin(px(8.))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(2.))
                        .on_mouse_down_out(cx.listener(|this, _: &MouseDownEvent, _, cx| {
                            this.chrome.row_menu = None;
                            cx.notify();
                        }))
                        .child(main)
                        .children(sub_view),
                ),
        )
        .with_priority(2)
    }

    fn row_menu_pick(
        &mut self,
        s: usize,
        e: usize,
        sub: Option<(usize, usize)>,
        cx: &mut Context<Self>,
    ) {
        let Some(menu) = self.chrome.row_menu.take() else {
            return;
        };
        let entry = menu.menu.get(s).and_then(|sec| sec.get(e));
        let action = match (entry, sub) {
            (Some(Entry::Item { action, .. }), None) => Some(action.clone()),
            (Some(Entry::Submenu { sections, .. }), Some((ss, ee))) => {
                match sections.get(ss).and_then(|p| p.get(ee)) {
                    Some(Entry::Item { action, .. }) => Some(action.clone()),
                    _ => None,
                }
            }
            (Some(Entry::Submenu { .. }), None) => {
                self.chrome.row_menu = Some(RowMenu {
                    sub: Some((s, e)),
                    ..menu
                });
                cx.notify();
                return;
            }
            _ => None,
        };
        if let Some(action) = action {
            self.act_on(action, menu.items, cx);
        }
        cx.notify();
    }

    fn act_on(&mut self, action: Action, items: Vec<HostItem>, cx: &mut Context<Self>) {
        let Some(first) = items.first().cloned() else {
            return;
        };
        match action {
            Action::Rename => self.ask_rename(&first, cx),
            Action::Trash => self.ask_trash(vec![first], cx),
            Action::TrashMany => self.ask_trash(items, cx),
            Action::ArchiveMany => {
                for item in &items {
                    self.send_action(item, &Action::Archive, cx);
                }
                self.chrome.picks.chosen.clear();
            }
            Action::Cut => {
                self.chrome.picks.cut = items.iter().map(|i| i.id.clone()).collect();
                self.chrome.picks.chosen.clear();
            }
            Action::Paste => {
                let cut = std::mem::take(&mut self.chrome.picks.cut);
                if let Some(client) = self.network.client(&first.host) {
                    let requests = session_menu::paste_requests(&first.id, &cut);
                    self.runtime.spawn(async move {
                        for request in requests {
                            let _ = appwide::ask(&client, request).await;
                        }
                    });
                }
            }
            Action::MoveToGroup(group) => {
                let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
                let changes = groups::move_to_group(&self.chrome.settings(), &ids, &group);
                self.save_groups(changes, cx);
            }
            Action::NewGroup => self.ask_group(
                GroupAsk::New {
                    move_chat: Some(first.id.clone()),
                },
                cx,
            ),
            Action::NewSession => {
                let _ = self.window.update(cx, |_, window, cx| {
                    let _ = (window, cx);
                });
                // (open blank child draft under the Bot or chat: P578, P582, P766, P775)
                let parent = first;
                let window_handle = self.window;
                cx.spawn(async move |weak, cx| {
                    let _ = window_handle.update(cx, |_, window, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            this.new_agent_chat(parent, window, cx);
                        });
                    });
                })
                .detach();
            }
            Action::Rotate | Action::Demote => {
                self.rotate(first, action == Action::Demote, false, cx)
            }
            Action::BotSettings | Action::Access => {}
            Action::Delete => {
                let mut hidden: Vec<Value> = self
                    .chrome
                    .settings()
                    .0
                    .get("hidden_sessions")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                hidden.push(Value::String(first.id.clone()));
                let mut changes = serde_json::Map::new();
                changes.insert("hidden_sessions".into(), Value::Array(hidden));
                self.save_groups(changes, cx);
            }
            other => self.send_action(&first, &other, cx),
        }
    }

    fn save_groups(&mut self, changes: serde_json::Map<String, Value>, cx: &mut Context<Self>) {
        if let Some(error) = self.chrome.save(changes) {
            self.chrome.toast(error, None, 5);
        }
        self.refresh(cx);
    }

    fn send_action(&mut self, item: &HostItem, action: &Action, cx: &mut Context<Self>) {
        let Some(request) = session_menu::request(action, &item.id) else {
            return;
        };
        self.chrome_ask_host(item, request, cx);
    }

    /// A request to the chat's host; what it refuses said in a toast.
    fn chrome_ask_host(&mut self, item: &HostItem, request: Value, cx: &mut Context<Self>) {
        let op = request["op"].as_str().unwrap_or("").to_owned();
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let host = self.network.read(|app| {
            app.hosts
                .remotes
                .get(&item.host)
                .map(|r| r.label().unwrap_or(&r.key).to_owned())
                .unwrap_or_default()
        });
        let task = self
            .runtime
            .spawn(async move { appwide::ask(&client, request).await });
        cx.spawn(async move |weak, cx| {
            let said = match task.await {
                Ok(Ok(reply)) => session_menu::refused(&reply, &host, &op),
                Ok(Err(error)) => Some(error.to_string()),
                Err(_) => None,
            };
            if let Some(said) = said {
                let _ = weak.update(cx, |this, cx| {
                    this.chrome.toast(said, None, 5);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    fn rotate(&mut self, item: HostItem, demote: bool, anyway: bool, cx: &mut Context<Self>) {
        let request = if anyway {
            session_menu::rotate_anyway_request(&item.id, demote)
        } else {
            session_menu::request(
                if demote {
                    &Action::Demote
                } else {
                    &Action::Rotate
                },
                &item.id,
            )
            .unwrap_or_default()
        };
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let task = self
            .runtime
            .spawn(async move { appwide::ask(&client, request).await });
        cx.spawn(async move |weak, cx| {
            let Ok(Ok(reply)) = task.await else { return };
            let _ = weak.update(cx, |this, cx| {
                if let Some(what) = session_menu::background_running(&reply).filter(|_| !anyway) {
                    this.chrome.dialog = Some(Dialog {
                        alert: dialogs::rotate_anyway(&what),
                        input: None,
                        then: DialogFor::RotateAnyway { item, demote },
                    });
                } else if let Some(said) = session_menu::refused(&reply, "", "rotate") {
                    this.chrome.toast(said, None, 5);
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- alerts

    fn alert_with_entry(&mut self, alert: Alert, then: DialogFor, cx: &mut Context<Self>) {
        let input = alert.entry.clone().map(|text| {
            let window = self.window;
            let made = window.update(cx, |_, window, cx| {
                let input = cx.new(|cx| InputState::new(window, cx));
                input.update(cx, |state, cx| {
                    state.set_value(text.clone(), window, cx);
                    state.focus(window, cx);
                });
                input
            });
            made.ok()
        });
        let input = input.flatten();
        if let Some(input) = &input {
            cx.subscribe(input, |this: &mut Shell, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::PressEnter { .. })
                    && let Some(dialog) = &this.chrome.dialog
                {
                    let default = dialog.alert.default;
                    this.answer(default, cx);
                }
            })
            .detach();
        }
        self.chrome.dialog = Some(Dialog { alert, input, then });
        cx.notify();
    }

    /// A chat by its row: as its host lists it, else (the local host's) as it's on this machine's disk, as the sidebar
    /// lists it.
    pub(super) fn chat_of(&self, item: &HostItem) -> Option<client_core::wire::types::Session> {
        let (listed, local) = self.network.read(|app| match app.hosts.remotes.get(&item.host) {
            Some(remote) => (remote.chats.iter().find(|c| c.id == item.id).cloned(), remote.is_local()),
            None => (None, false),
        });
        listed.or_else(|| local.then(|| self.disk.iter().find(|c| c.id == item.id).cloned()).flatten())
    }

    pub(super) fn ask_rename(&mut self, item: &HostItem, cx: &mut Context<Self>) {
        let Some((current, bot)) = self.chat_of(item).map(|chat| {
            let bot = chat.bot.as_ref().and_then(Option::as_ref);
            (
                bot.map(|b| b.name.clone())
                    .unwrap_or_else(|| client_core::desktop::chat_title(&chat)),
                bot.is_some(),
            )
        }) else {
            return;
        };
        let alert = dialogs::rename(&current, bot);
        self.alert_with_entry(
            alert,
            DialogFor::Rename {
                item: item.clone(),
                current,
                bot,
            },
            cx,
        );
    }

    fn ask_trash(&mut self, items: Vec<HostItem>, cx: &mut Context<Self>) {
        let alert = if items.len() > 1 {
            dialogs::trash_many(items.len())
        } else {
            let Some(item) = items.first() else { return };
            let chat = self.chat_of(item);
            let Some(what) = self.network.read(|app| {
                let remote = app.hosts.remotes.get(&item.host)?;
                let chat = chat.as_ref()?;
                Some(TrashWhat {
                    name: chat
                        .bot
                        .as_ref()
                        .and_then(Option::as_ref)
                        .map(|b| b.name.clone())
                        .or_else(|| chat.title.clone().flatten()),
                    host: (!remote.mine())
                        .then(|| remote.label().unwrap_or(&remote.key).to_owned()),
                    copies: 0,
                    codex: session_menu::on_codex(chat),
                })
            }) else {
                return;
            };
            dialogs::trash(&what)
        };
        self.chrome.dialog = Some(Dialog {
            alert,
            input: None,
            then: DialogFor::Trash(items),
        });
        cx.notify();
    }

    pub(super) fn ask_group(&mut self, ask: GroupAsk, cx: &mut Context<Self>) {
        self.menu = None;
        let alert = dialogs::group_name(&ask);
        self.alert_with_entry(alert, DialogFor::Group(ask), cx);
    }

    fn group_members(&self, group: &str) -> Vec<String> {
        let settings = self.chrome.settings();
        self.network.read(|app| {
            let chats = app.hosts.remotes.values().flat_map(|r| {
                let g = r.info.as_ref().and_then(|i| i.group.as_deref());
                r.chats.iter().map(move |c| (c, g))
            });
            groups::group_members(group, &groups::chat_groups(&settings), chats)
        })
    }

    pub(super) fn delete_group(&mut self, group: &str, cx: &mut Context<Self>) {
        self.menu = None;
        let settings = self.chrome.settings();
        let before = groups::GroupState::of(&settings);
        let members = self.group_members(group);
        let Some(changes) = groups::delete_group(&settings, group, &members) else {
            return;
        };
        self.save_groups(changes, cx);
        self.chrome.toast(
            say("sidebar.group_deleted", &[("name", group.into())]),
            Some((say("common.undo", &[]), ToastDoes::Undo(before))),
            5,
        );
    }

    fn answer(&mut self, response: &str, cx: &mut Context<Self>) {
        let Some(dialog) = self.chrome.dialog.take() else {
            return;
        };
        let typed = dialog
            .input
            .as_ref()
            .map(|i| i.read(cx).value().to_string())
            .unwrap_or_default();
        match dialog.then {
            DialogFor::Rename { item, current, bot } => {
                if let Some(name) = dialogs::renamed(response, &typed, &current) {
                    self.chrome_ask_host(
                        &item,
                        session_menu::rename_request(&item.id, &name, bot),
                        cx,
                    );
                }
            }
            DialogFor::Trash(items) => {
                if response == "trash" {
                    for item in &items {
                        self.send_action(item, &Action::Trash, cx);
                    }
                    self.chrome.picks.chosen.clear();
                }
            }
            DialogFor::Group(ask) => {
                if let Some(name) = dialogs::group_named(&ask, response, &typed) {
                    let settings = self.chrome.settings();
                    match &ask {
                        GroupAsk::New { move_chat } => {
                            let mut changes =
                                groups::make_group(&settings, &name).unwrap_or_default();
                            if let Some(id) = move_chat {
                                let mut after = settings.clone();
                                after.0.extend(changes.clone());
                                changes.extend(groups::move_to_group(
                                    &after,
                                    std::slice::from_ref(id),
                                    &name,
                                ));
                            }
                            self.save_groups(changes, cx);
                        }
                        GroupAsk::Rename { old } => {
                            let members = self.group_members(old);
                            if let Some(changes) =
                                groups::rename_group(&settings, old, &name, &members)
                            {
                                self.save_groups(changes, cx);
                            }
                        }
                    }
                }
            }
            DialogFor::RotateAnyway { item, demote } => {
                if response == "go" {
                    self.rotate(item, demote, true, cx);
                }
            }
            DialogFor::WaitingFor(host) => {
                self.send_restart(&host, if response == "now" { "now" } else { "free" })
            }
        }
        cx.notify();
    }

    /// An alert as libadwaita draws one: a card in the middle over a shade, its heading, its text, its field, and its
    /// answers in a row along its foot.
    fn dialog_view(
        &self,
        dialog: &Dialog,
        theme: &gpui_component::Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let alert = &dialog.alert;
        let mut answers = div().flex().flex_row().gap(px(12.)).pt(px(24.));
        for response in &alert.responses {
            let id = response.id;
            let color = match response.look {
                Look::Plain => theme.foreground,
                Look::Suggested => theme.primary,
                Look::Destructive => theme.danger,
            };
            answers = answers.child(
                div()
                    .id(SharedString::from(format!("answer-{id}")))
                    .flex_1()
                    .flex()
                    .justify_center()
                    .items_center()
                    .h(px(36.))
                    .rounded(px(8.))
                    .bg(theme.foreground.opacity(0.08))
                    .hover(|s| s.bg(theme.foreground.opacity(0.13)))
                    .cursor_pointer()
                    .text_color(color)
                    .font_weight(FontWeight::BOLD)
                    .child(response.label.clone())
                    .on_click(cx.listener(move |this, _, _, cx| this.answer(id, cx))),
            );
        }
        div()
            .id("alert-shade")
            .absolute()
            .inset_0()
            .flex()
            .items_center()
            .justify_center()
            .bg(gpui::hsla(0., 0., 0., 0.3))
            .occlude()
            .child(
                div()
                    .w(px(372.))
                    .p(px(24.))
                    .rounded(px(13.))
                    .bg(theme.popover)
                    .text_color(theme.popover_foreground)
                    .shadow_lg()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        div()
                            .text_size(px(20.))
                            .font_weight(FontWeight::BOLD)
                            .text_center()
                            .child(alert.heading.clone()),
                    )
                    .children(
                        alert
                            .body
                            .clone()
                            .map(|body| div().text_center().child(body)),
                    )
                    .children(
                        dialog
                            .input
                            .as_ref()
                            .map(|input| div().w_full().pt(px(6.)).child(Input::new(input))),
                    )
                    .child(answers.w_full()),
            )
    }
}

fn desktop_title(chat: &client_core::wire::types::Session) -> String {
    client_core::desktop::chat_title(chat)
}

/// This process replaced by a fresh one on the new version, with the arguments it was started with.
fn restart_app() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let _ = std::process::Command::new(exe).args(args).exec();
    }
    #[cfg(not(unix))]
    {
        let _ = std::process::Command::new(exe).args(args).spawn();
        std::process::exit(0);
    }
}

/// What the Groups filter has under its list: Group by and New Group….
pub(super) fn groups_extra(
    shell: &Shell,
    entries: gpui::Stateful<Div>,
    cx: &mut Context<Shell>,
) -> gpui::Stateful<Div> {
    let theme = cx.theme().clone();
    let by = shell.chrome.grouped_by;
    let mut entries = entries
        .child(div().h(px(1.)).my(px(4.)).bg(theme.border))
        .child(
            div()
                .px(px(8.))
                .pt(px(4.))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(theme.muted_foreground)
                .child(say("sidebar.group_by", &[])),
        );
    for choice in [GroupBy::Folder, GroupBy::Created, GroupBy::Updated] {
        entries = entries.child(
            super::view::menu_button_pub(
                SharedString::from(format!("by-{}", choice.key())),
                choice.label(),
                choice == by,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                let _ = this.chrome.save(choice.saved());
                this.refresh(cx);
            })),
        );
    }
    entries
        .child(div().h(px(1.)).my(px(4.)).bg(theme.border))
        .child(
            super::view::menu_button_pub(
                "new-group",
                say("sidebar.new_group_ellipsis", &[]),
                false,
            )
            .on_click(
                cx.listener(|this, _, _, cx| this.ask_group(GroupAsk::New { move_chat: None }, cx)),
            ),
        )
}

/// A group's row in the Groups filter: right-click for Rename Group… / Delete Group (not Desktop or No group).
pub(super) fn group_row_menu<E: InteractiveElement>(
    row: E,
    group: &str,
    cx: &mut Context<Shell>,
) -> E {
    if group.is_empty() || group == groups::desktop_group() {
        return row;
    }
    let group = group.to_owned();
    row.on_mouse_down(
        MouseButton::Right,
        cx.listener(move |this, event: &MouseDownEvent, _, cx| {
            this.chrome.row_menu = None;
            this.chrome.group_menu = Some((group.clone(), event.position));
            cx.notify();
        }),
    )
}
