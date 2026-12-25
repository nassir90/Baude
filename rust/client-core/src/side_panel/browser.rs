//! The Browser page (schema/ui/Browser.panel.json): the browser the open chat's tools drive
//! (a Bot's own, its Bot's, or the chats' shared one: whose_for), on its chat's host or another it uses, watched while
//! the page is shown and driven with the same input the Bot's tools use. Every frontend draws the frames streamed from
//! its host (emission_watch), the tab strip, the bar, the prompts a page waits on and the Bot's pointer and glow; what
//! happens (frames, state, answers, the page's timers) comes back through Pane's events, handled in order.
//!
//! Pane holds everything a page needs; a frontend makes one per page (the side panel's, and one in each window a
//! Bot's browser is moved out into), drains its events into handle(), and draws it again after each.

pub mod history;
pub mod input;
pub mod pointer;
pub mod watch;

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
    time::Duration,
};

use baude_wire::{
    Integer,
    types::{PointerEvent, PointerEventKind, Session, SessionState, WatchState},
};
use serde::Deserialize;
// Free-form settings.json preferences and schema-open BrowserPromptsReply entries.
use serde_json::Value;
use tokio::sync::mpsc;

use crate::{
    connection::Endpoint,
    copy::say,
    network::Network,
    rt::{self, Home, Instant},
    state::{HostItem, Settings},
};
use input::{Button, Clicks, Key, Mods, PaneCall, Press, Scroll};
pub use watch::Whose;
use watch::{Asks, CallResult, Ended, Frame, Said, Watch};

/// The side panel's address at its narrowest: the bar, every button shown, fits the panel.
pub const ADDRESS_PX: i32 = 74;
/// A browser not started as it'd be a blank page: looked at again this often while it's shown (#484).
pub const IDLE_S: u64 = 5;
/// A window's browser that stopped, the window in front: watched again after this long.
pub const RETRY_S: u64 = 3;
/// What the bar says where schema/copy has no words for it.
pub const MOVE_OUT: &str = "Move to Its Own Window";
pub const PUT_BACK: &str = "Put Back in the Side Panel";
pub const DISEMBODIED: &str = "Currently disembodied";
pub const HOST: &str = "Profile";

/// The settings key read-only is kept under, for each browser's id.

/// The browsers out in windows of their own (this process's), by their id: the side panel's page says so instead.
static OUT: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());

pub fn is_out(id: &str) -> bool {
    OUT.lock().unwrap().contains(id)
}

pub fn set_out(id: &str, out: bool) {
    let mut set = OUT.lock().unwrap();
    if out {
        set.insert(id.to_owned());
    } else {
        set.remove(id);
    }
}

/// The browser a chat has: a Bot's own; else the profile its host says its tools drive (a named one, its Bot's, the
/// chats' shared one); else, from a host that doesn't say, the chats' shared one (whose_for).
pub fn whose_for(chat: &Session) -> Whose {
    if let Some(Some(bot)) = &chat.bot {
        let name = if bot.name.is_empty() {
            "Bot".to_owned()
        } else {
            bot.name.clone()
        };
        return Whose {
            id: chat.id.clone(),
            name,
            default: false,
        };
    }
    if let Some(Some(browser)) = &chat.browser
        && !browser.id.is_empty()
    {
        return Whose {
            id: browser.id.clone(),
            name: browser
                .name
                .clone()
                .flatten()
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| browser.id.clone()),
            default: false,
        };
    }
    Whose {
        id: "chats".into(),
        name: "Chats".into(),
        default: false,
    }
}

/// Whether read-only is kept on for browser id (settings.json's browser_read_only).
#[cfg(not(target_arch = "wasm32"))]
pub fn read_only_held(id: &str) -> bool {
    Settings::load_default()
        .ok()
        .and_then(|s| s.browser_read_only?.get(id).copied())
        .unwrap_or(false)
}

/// Read-only kept on or off for browser id in settings.
pub fn hold_read_only(settings: &mut Settings, id: &str, on: bool) {
    let held = settings.browser_read_only.get_or_insert_default();
    if on {
        held.insert(id.to_owned(), true);
    } else {
        held.remove(id);
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn keep_read_only(id: &str, on: bool) {
    let Ok(path) = Settings::default_path() else {
        return;
    };
    let Ok(mut settings) = Settings::load(&path) else {
        return;
    };
    if settings.browser_read_only.as_ref().and_then(|held| held.get(id).copied()).unwrap_or(false) == on {
        return;
    }
    hold_read_only(&mut settings, id, on);
    let _ = settings.save(&path);
}

/// A tab as the strip shows it.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Tab {
    pub id: String,
    pub title: String,
    pub url: String,
    pub loading: bool,
    pub selected: bool,
    /// Glowing inside its edge in the accent: the tab the Bot's at, while it's at its tools (#483).
    pub acting: bool,
}

/// What a prompt card shows (show_prompts): its text, its fields, its buttons.
#[derive(Clone, Debug, PartialEq, Hash)]
pub struct Card {
    pub id: String,
    pub text: String,
    /// A prompt's text field and its default.
    pub text_field: Option<String>,
    /// A sign-in's user name and password.
    pub sign_in: bool,
    /// Cancel (only an alert has none).
    pub cancel: bool,
    /// OK takes nothing here (a file upload: files are the Bot's to give, from its host).
    pub ok_disabled: bool,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum PromptId {
    Str(String),
    Num(serde_json::Number),
    Other(serde::de::IgnoredAny),
}

impl PromptId {
    fn into_string(self) -> String {
        match self {
            PromptId::Str(s) => s,
            PromptId::Num(n) => n.to_string(),
            PromptId::Other(_) => String::new(),
        }
    }
}

#[derive(Default, Deserialize)]
struct PromptFields {
    id: Option<PromptId>,
    kind: Option<String>,
    host: Option<String>,
    realm: Option<String>,
    message: Option<String>,
    default: Option<String>,
}

impl Card {
    /// Wire schema `WatchState.prompts` holds open JSON objects (`BTreeMap<String, Value>`).
    pub fn of(p: &BTreeMap<String, Value>) -> Self {
        let fields: PromptFields =
            serde_json::from_value(Value::Object(p.iter().map(|(k, v)| (k.clone(), v.clone())).collect()))
                .unwrap_or_default();
        let kind = fields.kind.as_deref().unwrap_or("");
        let host = fields
            .host
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| say("browser.a_site", &[]));
        let text = match kind {
            "sign_in" => match fields.realm.as_deref().filter(|r| !r.is_empty()) {
                Some(realm) => say(
                    "browser.sign_in_realm",
                    &[("host", host.into()), ("realm", realm.into())],
                ),
                None => say("browser.sign_in", &[("host", host.into())]),
            },
            "files" => say("bot_browser.asks_for_files", &[]),
            _ => fields.message.unwrap_or_default(),
        };
        Self {
            id: fields.id.map(PromptId::into_string).unwrap_or_default(),
            text,
            text_field: (kind == "prompt").then(|| fields.default.unwrap_or_default()),
            sign_in: kind == "sign_in",
            cancel: kind != "alert",
            ok_disabled: kind == "files",
        }
    }
}

fn empty_state() -> WatchState {
    WatchState {
        profile: None,
        agent: None,
        view: None,
        selected: None,
        tabs: None,
        prompts: None,
        downloads: None,
        now: None,
        pointer: None,
    }
}

/// What the page's body shows.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Body {
    /// The centred placeholder: a title and a line under it.
    Status { title: String, text: String },
    /// The page's frames.
    Page,
    /// Out in a window of its own.
    Out,
}

/// The dim line under the page.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SaidLine {
    pub text: String,
    pub tip: Option<String>,
    stopped: bool,
}

/// What comes back to a pane, handled in order by handle().
pub enum Event {
    Watch(u64, Said),
    Answered {
        generation: u64,
        op: &'static str,
        then: Then,
        got: Result<CallResult, String>,
    },
    Timer(Timer, u64),
}

/// What's done once an ask is answered.
pub enum Then {
    Nothing,
    /// Save as PDF…: the PDF written to this file of this machine's, said on the page's line.
    SavePdf(std::path::PathBuf),
    /// Copy or cut: what's selected put on this machine's clipboard, or (Ctrl+C with nothing) the key sent.
    Copied(char),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Timer {
    Hover,
    Typing,
    Scroll,
    Size,
    Idle,
    Woken,
    Retry,
    Scene,
    PdfResult,
}

/// Which live profile to open on the selected owner.
pub enum ProfileTarget {
    Chat(HostItem),
    Default(String),
}

/// One Browser page (the side panel's, or a window's).
pub struct Pane {
    runtime: Home,
    network: Network,
    asks: Asks,
    events: mpsc::UnboundedSender<Event>,
    watch_out: mpsc::UnboundedSender<(u64, Said)>,
    /// A window's (bound to one browser, whatever chat's open), not the side panel's.
    pub window: bool,
    /// The chat whose browser it is, and the browser.
    pub chat: Option<HostItem>,
    pub whose: Option<Whose>,
    /// The host it's watched on (the chat's to begin with).
    pub remote: Option<String>,
    /// The hosts there are (key, name), the chat's first.
    pub hosts: Vec<(String, String)>,
    pub exit_nodes: Vec<(String,String)>,
    pub exit_node: String,
    queried: Option<u64>,
    pub body: Body,
    pub state: WatchState,
    pub frame: Option<Frame>,
    /// The page's size, CSS pixels.
    pub view_size: Option<(f64, f64)>,
    pub said: Option<SaidLine>,
    pub read_only: bool,
    /// Its browser's on a phone (its host's listing): not watched here.
    pub phoned: bool,
    /// Started though it'd be blank (an address typed): #484.
    woken: bool,
    /// Watches the host let go of quietly since the last frame: the panel asks again after the first only (one that
    /// keeps closing at once isn't asked forever).
    quiet_ends: u8,
    idle: bool,
    /// The Bot's turn is at Emission's tools: the glow and pointer drawn.
    pub acting: bool,
    pub pointer: pointer::BotPointer,
    pointer_seen: Option<i64>,
    capture_delay: u64,
    /// Something was done in the browser while its page was being looked at again: looked at once more, as soon as that fails.
    look_again: bool,
    after_pdf: Option<SaidLine>,
    watch: Option<Watch>,
    /// Counts each watch and each browser shown: what a stale one says is let be.
    generation: u64,
    shown: bool,
    /// The picture's size (CSS pixels) and the display's scale.
    picture: (f64, f64),
    scale: f64,
    sized_to: Option<(i64, i64)>,
    size_due: bool,
    /// A scene's state or frame shown: not watched (what it'd say would put them out).
    still: bool,
    /// A scene's state set: what the watch says of it let be.
    scene_state: bool,
    /// A scene's Bot at its tools (browser-acting).
    scene_acting: bool,
    /// A scene's steps (go to an address, click, type), done in turn once real frames come.
    scene_steps: std::collections::VecDeque<String>,
    scene_stepping: bool,
    /// A scene waits for a real frame (browser-live), and for its steps to be done and drawn.
    scene_live: bool,
    scene_done: Option<Instant>,
    scroll_due: bool,
    press: Option<Press>,
    clicks: Clicks,
    typed: String,
    scroll: Scroll,
    pointer_at: Option<(f64, f64)>,
    timers: [u64; 9],
    born: Instant,
    /// What's to go on this machine's clipboard (taken by the frontend).
    pub clipboard: Option<String>,
    /// A PDF to give the person as a download, its name and bytes (taken by the frontend): a browser has no file of
    /// theirs to write it to.
    #[cfg(target_arch = "wasm32")]
    pub download: Option<(String, Vec<u8>)>,
    /// The browsers kept read-only, as the account's settings have them (held_came).
    #[cfg(target_arch = "wasm32")]
    held: BTreeMap<String, bool>,
    /// The address bar's text is to be the selected tab's (not while it's being typed in: the frontend says).
    pub address: String,
}

impl Pane {
    /// A pane and the events its frontend drains into handle().
    pub fn new(
        runtime: impl Into<Home>,
        network: Network,
        window: bool,
    ) -> (Self, mpsc::UnboundedReceiver<Event>) {
        let runtime = runtime.into();
        let (events, rx) = mpsc::unbounded_channel();
        let (watch_out, mut watch_rx) = mpsc::unbounded_channel::<(u64, Said)>();
        let forward = events.clone();
        runtime.detach(async move {
            while let Some((generation, said)) = watch_rx.recv().await {
                if forward.send(Event::Watch(generation, said)).is_err() {
                    break;
                }
            }
        });
        let asks = Asks::new(&runtime);
        let pane = Self {
            runtime,
            network,
            asks,
            events,
            watch_out,
            window,
            chat: None,
            whose: None,
            remote: None,
            hosts: Vec::new(),
            exit_nodes: Vec::new(),
            exit_node: String::new(),
            queried: None,
            body: Body::Status {
                title: say("bot_browser.no_pages", &[]),
                text: String::new(),
            },
            state: empty_state(),
            frame: None,
            view_size: None,
            said: None,
            read_only: false,
            phoned: false,
            woken: false,
            quiet_ends: 0,
            idle: false,
            acting: false,
            pointer: pointer::BotPointer::default(),
            pointer_seen: None,
            capture_delay: 0,
            look_again: false,
            after_pdf: None,
            watch: None,
            generation: 0,
            shown: false,
            picture: (0., 0.),
            scale: 1.,
            sized_to: None,
            size_due: false,
            still: false,
            scene_state: false,
            scene_acting: false,
            scene_steps: std::collections::VecDeque::new(),
            scene_stepping: false,
            scene_live: false,
            scene_done: None,
            scroll_due: false,
            press: None,
            clicks: Clicks::default(),
            typed: String::new(),
            scroll: Scroll::default(),
            pointer_at: None,
            timers: [0; 9],
            born: Instant::now(),
            clipboard: None,
            #[cfg(target_arch = "wasm32")]
            download: None,
            #[cfg(target_arch = "wasm32")]
            held: BTreeMap::new(),
            address: String::new(),
        };
        (pane, rx)
    }

    // ------------------------------------------------------------------------------------ whose browser, where --

    /// The open chat (None: none, or not a host's): its browser watched while the page is shown, on its chat's host
    /// to begin with (BrowserPane.show).
    pub fn show_chat(&mut self, chat: Option<HostItem>) {
        if self.chat != chat {
            self.quiet_ends = 0;
        }
        let session = chat
            .as_ref()
            .and_then(|item| self.network.read(|app| app.session(item).cloned()));
        let whose = session.as_ref().map(whose_for);
        let chat = chat.filter(|_| whose.is_some());
        if whose.as_ref().map(|w| &w.id) == self.whose.as_ref().map(|w| &w.id)
            && chat.as_ref().map(|c| &c.host) == self.chat.as_ref().map(|c| &c.host)
        {
            self.chat = chat.or(self.chat.take());
            self.presence_check();
            return;
        }
        self.stop(false);
        self.stop_idle();
        self.woken = false;
        self.phoned = false;
        self.still = false;
        self.scene_state = false;
        self.pointer = pointer::BotPointer::default();
        self.pointer_seen = None;
        self.generation += 1;
        self.remote = chat.as_ref().map(|c| c.host.clone());
        self.chat = chat;
        self.whose = whose;
        self.read_only = self.whose.as_ref().is_some_and(|w| self.held_read_only(&w.id));
        self.said = None;
        self.list_hosts();
        self.set_state(empty_state());
        self.show_out();
        self.watch_if_shown();
        self.presence_check();
    }

    /// The selected machine owns this profile. Its live Emission keeps all site state.
    pub fn show_profile(&mut self, target: ProfileTarget) {
        let host = match target {
            ProfileTarget::Chat(chat) => return self.show_chat(Some(chat)),
            ProfileTarget::Default(host) => host,
        };
        self.stop(false);
        self.generation += 1;
        self.chat = None;
        self.whose = Some(Whose { id: String::new(), name: "Default".into(), default: true });
        self.remote = Some(host);
        self.woken = true;
        self.phoned = false;
        self.list_hosts();
        self.set_state(empty_state());
        self.watch_if_shown();
    }

    /// The hosts that are there (the chat's first): the Bot has a browser of its own on each it's used.
    fn list_hosts(&mut self) {
        let Some(home) = self.chat.as_ref().map(|c| c.host.clone()).or_else(||self.remote.clone()) else {
            self.hosts.clear();
            return;
        };
        // (the Bot's home first, then the rest of the one host list)
        self.hosts = self.network.read(|app| {
            let listed = crate::host_filter::host_list(app, crate::host_filter::Listed::Reached);
            let home_name = listed.iter().find(|h| h.remote == home).map(|h| h.name.clone()).unwrap_or_else(|| {
                app.hosts.remotes.get(&home).and_then(|r| r.label().map(str::to_owned)).unwrap_or_else(|| home.clone())
            });
            std::iter::once((home.clone(), home_name))
                .chain(listed.into_iter().filter(|h| h.remote != home).map(|h| (h.remote, h.name)))
                .collect()
        });
    }

    pub fn owner(&self) -> &str {
        self.hosts.iter().find(|(k,_)| Some(k) == self.remote.as_ref())
            .map(|(_,n)| n.as_str()).or(self.remote.as_deref()).unwrap_or_default()
    }

    /// The host picker's tooltip.
    pub fn host_tip(&self) -> String {
        let name = self
            .remote
            .as_ref()
            .and_then(|r| self.hosts.iter().find(|(k, _)| k == r))
            .map(|(_, n)| n.clone());
        match name {
            Some(name) => format!("{HOST}: {name}"),
            None => HOST.into(),
        }
    }

    /// Another host's browser of this Bot watched instead.
    pub fn pick_host(&mut self, index: usize) {
        let Some((key, _)) = self.hosts.get(index).cloned() else {
            return;
        };
        if self.whose.is_none() || self.remote.as_deref() == Some(key.as_str()) {
            return;
        }
        self.stop(false);
        self.generation += 1;
        self.exit_nodes.clear();
        self.exit_node.clear();
        self.address.clear();
        self.view_size = None;
        self.remote = Some(key);
        self.phoned = false;
        self.said = None;
        self.woken = self.whose.as_ref().is_some_and(|w| w.default);
        self.pointer = pointer::BotPointer::default();
        self.pointer_seen = None;
        self.set_state(empty_state());
        self.watch_if_shown();
    }

    /// Out in a window of its own (the side panel's page: not here, then).
    pub fn is_out(&self) -> bool {
        !self.window && self.whose.as_ref().is_some_and(|w| is_out(&w.id))
    }

    /// The side panel's page as its browser is: out in a window (it says so, and only that), or here.
    pub fn show_out(&mut self) {
        if self.window {
            return;
        }
        if self.is_out() {
            self.stop(false);
            self.body = Body::Out;
        } else if self.body == Body::Out {
            self.body = Body::Status {
                title: say("bot_browser.no_pages", &[]),
                text: String::new(),
            };
        }
    }

    /// Its browser out in a window of its own (on), or back here: the frontend opens or closes the window, then calls
    /// this.
    pub fn set_out(&mut self, on: bool) {
        if let Some(whose) = &self.whose {
            set_out(&whose.id, on);
        }
        if !on {
            self.read_only = self.whose.as_ref().is_some_and(|w| self.held_read_only(&w.id));
        }
        self.show_out();
        self.watch_if_shown();
        self.presence_check();
    }

    /// The window's title: "<page title or address> — <Bot name>".
    pub fn window_title(&self) -> String {
        let now = self.selected();
        let title = now
            .map(|t| {
                if t.title.is_empty() {
                    t.url.clone()
                } else {
                    t.title.clone()
                }
            })
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| "Emission".into());
        let name = self.whose.as_ref().map_or("Bot", |w| w.name.as_str());
        format!("{title} — {name}")
    }

    /// The profile's name (a window's bar shows it greyed).
    pub fn profile(&self) -> String {
        self.state
            .profile
            .as_ref()
            .and_then(Option::as_deref)
            .map(str::to_owned)
            .or_else(|| self.whose.as_ref().map(|w| w.name.clone()))
            .unwrap_or_default()
    }

    // --------------------------------------------------------------------------------------------- watching --

    /// The page shown or hidden: watched while it's shown, let go of while it isn't (#304).
    pub fn set_shown(&mut self, shown: bool) {
        if shown == self.shown {
            return;
        }
        self.shown = shown;
        if shown {
            // (shown again: asked afresh, a quiet end asked again once more)
            self.quiet_ends = 0;
            self.watch_if_shown();
            self.presence_check();
        } else {
            self.stop(true);
        }
    }

    pub fn shown(&self) -> bool {
        self.shown
    }

    fn listing(&self) -> Option<Session> {
        let chat = self.chat.as_ref()?;
        self.network.read(|app| app.session(chat).cloned())
    }

    /// Whether the browser is on a phone now (its host's listing).
    fn on_phone(&self) -> bool {
        self.whose.is_some()
            && self.remote.as_ref() == self.chat.as_ref().map(|c| &c.host)
            && self.listing().is_some_and(|s| s.on_phone.unwrap_or(false))
    }

    fn watch_if_shown(&mut self) {
        if !self.shown {
            self.stop(true);
            return;
        }
        if self.whose.is_none() || self.watch.is_some() || self.is_out() || self.still {
            return;
        }
        if self.on_phone() {
            return self.show_phone();
        }
        let Some(endpoint) = self.endpoint() else {
            if self.capture_delay != 0 {
                return self.ended(Ended::Stopped(None));
            }
            self.status(
                say("bot_browser.couldnt_open", &[]),
                say("bot_browser.cant_connect", &[]),
            );
            return;
        };
        if self.capture_delay == 0 {
            self.status(say("bot_browser.connecting", &[]), String::new());
        }
        self.pointer_seen = None;
        self.generation += 1;
        self.watch = Some(Watch::start(
            &self.runtime,
            endpoint,
            self.whose.clone().unwrap(),
            self.wanted_size(),
            !self.woken,
            self.generation,
            self.watch_out.clone(),
        ));
    }

    fn endpoint(&self) -> Option<Endpoint> {
        let key = self.remote.as_ref()?;
        let address = self
            .network
            .read(|app| app.hosts.remotes.get(key).map(|r| r.way()))?;
        Endpoint::try_from(address).ok()
    }

    fn show_phone(&mut self) {
        self.stop(true);
        self.phoned = true;
        self.body = Body::Status {
            title: say("bot_browser.on_phone", &[]),
            text: String::new(),
        };
    }

    /// No more watching (keep: the same browser's, watched again once the page is shown again).
    fn stop(&mut self, keep: bool) {
        self.capture_delay = 0;
        self.look_again = false;
        self.after_pdf = None;
        self.timers[Timer::PdfResult as usize] += 1;
        self.timers[Timer::Retry as usize] += 1;
        self.sized_to = None;
        self.watch = None;
        self.stop_idle();
        if !keep {
            self.said = None;
            self.frame = None;
            if self.body == Body::Page {
                self.body = Body::Status {
                    title: say("bot_browser.no_pages", &[]),
                    text: String::new(),
                };
            }
        }
    }

    /// Not started, as it'd only be a blank page (#484): nothing said (BaudeInternal#624), the address there to
    /// type in (which starts it), looked at again every IDLE_S while it's shown.
    fn show_idle(&mut self) {
        self.frame = None;
        self.said = None;
        self.body = Body::Status {
            title: String::new(),
            text: String::new(),
        };
        self.idle = true;
        self.later(Timer::Idle, Duration::from_secs(IDLE_S));
        if self.scene_live
            && !self.scene_stepping
            && self
                .scene_steps
                .front()
                .is_some_and(|s| s.starts_with("browser-go:"))
        {
            self.scene_stepping = true;
            self.later(Timer::Scene, Duration::from_millis(500));
        }
    }

    fn stop_idle(&mut self) {
        self.idle = false;
        self.timers[Timer::Idle as usize] += 1;
    }

    fn status(&mut self, title: String, text: String) {
        if self.frame.is_none() {
            self.body = Body::Status { title, text };
        } else if let Body::Status { .. } = self.body {
            self.body = Body::Page;
        }
    }

    fn ended(&mut self, why: Ended) {
        self.watch = None;
        let look_again = std::mem::take(&mut self.look_again);
        let (capture, why) = match why {
            Ended::Idle => {
                self.capture_delay = 0;
                self.after_pdf = None;
                self.timers[Timer::PdfResult as usize] += 1;
                self.timers[Timer::Retry as usize] += 1;
                return self.show_idle();
            }
            Ended::Capture(reason) => (true, Some(reason)),
            Ended::Stopped(why) => (false, why),
        };
        // A watch can end quietly or fail to open during recovery. Until a
        // picture arrives, preserve the first error and continue backing off.
        if self.capture_delay != 0 {
            self.capture_delay = (self.capture_delay * 2).min(60);
            self.later(Timer::Retry, if look_again { Duration::ZERO } else { Duration::from_secs(self.capture_delay) });
            return;
        }
        if capture {
            self.capture_delay = RETRY_S;
        }
        // (a window tries again soon; so does the panel when its host let the watch go without a word: the browser
        // moved (a hosted Bot browser handed back to the Bot's own Emission), and asked again it's found where it is
        // now; one that's gone answers idle (or, once it's been used, closes again: asked once only till a frame comes))
        if why.is_none() {
            self.quiet_ends = self.quiet_ends.saturating_add(1);
        }
        let soon = capture || self.window || why.is_none() && self.quiet_ends <= 1;
        let again = if soon {
            say("bot_browser.restarts_soon", &[])
        } else {
            say("bot_browser.restarts_on_open", &[])
        };
        if soon {
            self.later(Timer::Retry, Duration::from_secs(self.capture_delay.max(RETRY_S)));
        }
        match (&why, &self.frame) {
            (Some(why), None) => {
                self.body = Body::Status {
                    title: say("bot_browser.couldnt_open", &[]),
                    text: why.clone(),
                }
            }
            _ => {
                if self.frame.is_none() {
                    self.body = Body::Status {
                        title: say("bot_browser.stopped", &[]),
                        text: again.clone(),
                    };
                }
            }
        }
        self.said = self.frame.is_some().then(|| SaidLine {
            text: say("bot_browser.stopped_again", &[("again", again.into())]),
            tip: why,
            stopped: true,
        });
    }

    /// The glow as the Bot's turn is (its host's listing: acting, at Emission's tools, working), and its browser on a
    /// phone or back (presence_check). Called as listings change; whether anything did, for the page to be drawn again.
    pub fn presence_check(&mut self) -> bool {
        if self.whose.is_none() || !self.shown {
            return false;
        }
        let before = (self.phoned, self.acting, self.pointer.acting());
        if self.on_phone() != self.phoned {
            if self.phoned {
                self.phoned = false;
                self.watch_if_shown();
            } else {
                self.show_phone();
            }
        }
        let listed = self.listing();
        let alive = self.chat.as_ref().is_some_and(|c| {
            self.network
                .read(|app| app.hosts.remotes.get(&c.host).is_some_and(|r| r.alive()))
        });
        let acting = listed
            .as_ref()
            .is_some_and(|s| s.acting.unwrap_or(false) && s.state == Some(SessionState::Working))
            && !self.is_out()
            && alive
            || self.scene_acting;
        self.acting = acting;
        self.pointer
            .set_acting(acting && (self.watch.is_some() || self.scene_acting));
        before != (self.phoned, self.acting, self.pointer.acting())
    }

    // ----------------------------------------------------------------------------------------- what comes --

    /// One event (from the receiver new gave): true when the page is to be drawn again.
    pub fn handle(&mut self, event: Event) -> bool {
        match event {
            Event::Watch(generation, said) => {
                if generation != self.generation {
                    return false;
                }
                match said {
                    Said::Frame(frame) => self.got_frame(frame),
                    Said::State(state) if !self.scene_state => {
                        self.set_state(*state);
                        if !self.read_only && self.queried != Some(generation) && self.whose.as_ref().is_some_and(|w| w.default) {
                            self.queried = Some(generation);
                            self.ask(PaneCall::ExitNodes);
                        }
                    }
                    Said::State(_) => {}
                    Said::Ended(why) => self.ended(why),
                }
                true
            }
            Event::Answered {
                generation,
                op,
                then,
                got,
            } => {
                if generation != self.generation && !matches!(then, Then::Copied(_) | Then::SavePdf(_)) {
                    return false;
                }
                self.answered(op, then, got);
                true
            }
            Event::Timer(timer, n) => {
                if self.timers[timer as usize] != n {
                    return false;
                }
                self.timer(timer)
            }
        }
    }

    fn got_frame(&mut self, frame: Frame) {
        self.capture_delay = 0;
        self.look_again = false;
        self.after_pdf = None;
        self.timers[Timer::PdfResult as usize] += 1;
        self.quiet_ends = 0;
        let first = self.frame.is_none();
        if !self.scene_stepping && !self.scene_steps.is_empty() {
            self.scene_stepping = true;
            self.later(Timer::Scene, Duration::from_millis(1500));
        }
        if let Some((w, h)) = frame.view
            && w > 0
            && h > 0
        {
            self.view_size = Some((w as f64, h as f64));
        }
        self.frame = Some(frame);
        if first {
            self.presence_check();
        }
        self.body = Body::Page;
        if self.said.as_ref().is_some_and(|s| s.stopped) {
            self.said = None;
        }
    }

    /// The frame seq is on screen (decoded and drawn): the next may come.
    pub fn frame_shown(&self, seq: i64) {
        if let Some(watch) = &self.watch {
            watch.ack(seq);
        }
    }

    /// The browser's state, as its watch says it (or a scene sets it).
    pub fn set_state(&mut self, state: WatchState) {
        self.state = state;
        if let Some(Some(view)) = &self.state.view
            && let (Some(w), Some(h)) = (
                view.first().and_then(|n| n.as_number().as_f64()),
                view.get(1).and_then(|n| n.as_number().as_f64()),
            )
            && w > 0.
            && h > 0.
        {
            self.view_size = Some((w, h));
            if self.watch.is_some() && self.agent() {
                self.fit_page();
            }
        }
        let log = self.state.pointer.clone().unwrap_or_default();
        self.play_pointer(&log);
        if let Some(now) = self.selected() {
            self.address = now.url;
        }
    }

    fn agent(&self) -> bool {
        self.state.agent.unwrap_or(false)
    }

    fn play_pointer(&mut self, log: &[PointerEvent]) {
        if self.watch.is_none() {
            return;
        }
        let seq = |e: &PointerEvent| e.seq.as_i64().unwrap_or(0);
        let top = log.iter().map(seq).max().unwrap_or(0);
        match self.pointer_seen {
            Some(seen) if top >= seen => {
                let mut log: Vec<&PointerEvent> = log.iter().filter(|e| seq(e) > seen).collect();
                log.sort_by_key(|e| seq(e));
                for ev in log {
                    self.pointer.play(ev);
                }
            }
            _ => {}
        }
        self.pointer_seen = Some(top);
    }

    /// Its tabs, in order, as the strip shows them.
    pub fn tabs(&self) -> Vec<Tab> {
        self.state
            .tabs
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(|t| {
                let url = t.url.clone().unwrap_or_default();
                let title = t
                    .title
                    .as_deref()
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .unwrap_or_else(|| {
                        if url.is_empty() {
                            say("browser.untitled_tab", &[])
                        } else {
                            url.clone()
                        }
                    });
                Tab {
                    id: t.tab.clone().unwrap_or_default(),
                    title,
                    url,
                    loading: t.loading.unwrap_or(false),
                    selected: t.selected.unwrap_or(false),
                    acting: t.acted.unwrap_or(false) && self.acting,
                }
            })
            .collect()
    }

    /// The tab in front.
    pub fn selected(&self) -> Option<Tab> {
        self.tabs().into_iter().find(|t| t.selected)
    }

    fn tab(&self) -> Option<String> {
        self.state
            .selected
            .as_ref()
            .and_then(Option::as_deref)
            .map(str::to_owned)
            .or_else(|| self.selected().map(|t| t.id))
    }

    /// Whether the tab in front is loading (Reload is a stop button then).
    pub fn loading(&self) -> bool {
        self.selected().is_some_and(|t| t.loading)
    }

    /// What the pages wait on, each a card.
    pub fn cards(&self) -> Vec<Card> {
        self.state
            .prompts
            .as_deref()
            .unwrap_or_default()
            .iter()
            .map(Card::of)
            .collect()
    }

    /// Whether the bar, tabs and prompts can be used (not read-only, not on a phone).
    pub fn drives(&self) -> bool {
        !self.read_only && !self.phoned
    }

    /// Whether the glow and pointer are drawn over the page now.
    pub fn presence_shown(&self) -> bool {
        self.watch.is_some() && self.body == Body::Page
    }

    // ---------------------------------------------------------------------------------- what's done here --

    fn later(&mut self, timer: Timer, after: Duration) {
        let slot = timer as usize;
        self.timers[slot] += 1;
        let (n, events) = (self.timers[slot], self.events.clone());
        self.runtime.detach(async move {
            rt::sleep(after).await;
            let _ = events.send(Event::Timer(timer, n));
        });
    }

    fn timer(&mut self, timer: Timer) -> bool {
        match timer {
            Timer::Hover => {
                if self.watch.is_none() || self.press.is_some() || self.asks.pending() > 0 {
                    return false;
                }
                if let Some(at) = self.pointer_at.and_then(|p| self.to_page(p)) {
                    let tab = self.tab();
                    self.ask(PaneCall::Hover {
                        tab,
                        x: at.0,
                        y: at.1,
                        css: true,
                    });
                }
                false
            }
            Timer::Typing => {
                self.flush_typing();
                false
            }
            Timer::Scroll => {
                self.scroll_due = false;
                let at = self.pointer_at.and_then(|p| self.to_page(p));
                if let Some(call) = self.scroll.take(self.tab().as_deref(), at) {
                    self.ask(call);
                }
                false
            }
            Timer::Size => {
                self.size_due = false;
                let want = self.wanted_size();
                if let Some(watch) = &mut self.watch
                    && watch.size != want
                {
                    watch.resize(want);
                }
                if self.agent() {
                    self.fit_page();
                }
                false
            }
            Timer::Idle => {
                if !self.shown || !self.idle || self.watch.is_some() || self.woken {
                    return false;
                }
                self.idle = false;
                self.watch_if_shown();
                true
            }
            Timer::Woken => {
                self.watch_if_shown();
                true
            }
            Timer::Scene => {
                if let Some(step) = self.scene_steps.pop_front() {
                    self.scene_step(&step);
                    self.later(Timer::Scene, Duration::from_millis(1500));
                } else {
                    self.scene_done = Some(Instant::now());
                }
                true
            }
            Timer::PdfResult => {
                self.said = self.after_pdf.take();
                true
            }
            Timer::Retry => {
                if self.shown && self.watch.is_none() {
                    self.watch_if_shown();
                    return true;
                }
                false
            }
        }
    }

    /// call to the browser (as its tools' are: real input there), after what was asked before it. Nothing while it's
    /// read-only.
    pub fn ask(&mut self, call: PaneCall) {
        self.ask_then(call, Then::Nothing);
    }

    fn ask_then(&mut self, call: PaneCall, then: Then) {
        // (read-only: the page not driven, but a PDF of it still made; on a phone, nothing from here)
        if (self.read_only && !matches!(call, PaneCall::SavePdf { .. })) || self.phoned {
            return;
        }
        let (Some(whose), Some(remote)) = (self.whose.clone(), self.remote.clone()) else {
            return;
        };
        let Some(client) = self.network.client(&remote) else {
            if self.capture_delay != 0 { return; }
            self.said = Some(SaidLine {
                text: say("bot_browser.cant_connect", &[]),
                tip: None,
                stopped: false,
            });
            return;
        };
        let op = call.op();
        let answer = self.asks.put(client, whose, call);
        let (events, generation) = (self.events.clone(), self.generation);
        self.runtime.detach(async move {
            let got = answer
                .await
                .unwrap_or_else(|_| Err("the server's gone".into()));
            let _ = events.send(Event::Answered {
                generation,
                op,
                then,
                got,
            });
        });
    }

    /// Save as PDF… (a Bot browser window's menu): the page in front made a PDF where the Bot's
    /// browser is, written to path here.
    pub fn save_pdf(&mut self, path: std::path::PathBuf) {
        let tab = self.tab();
        self.ask_then(PaneCall::SavePdf { tab, data: true }, Then::SavePdf(path));
    }

    /// The name Save as PDF… suggests for the page in front (Emission's: its title, else its address).
    pub fn pdf_name(&self) -> Option<String> {
        let now = self.tabs().into_iter().find(|t| t.selected)?;
        Some(crate::emission::address::pdf_name(&now.title, &now.url))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn write_pdf(&mut self, path: &std::path::Path, _name: &str, bytes: Vec<u8>) -> Result<(), String> {
        std::fs::write(path, bytes).map_err(|e| e.to_string())
    }

    #[cfg(target_arch = "wasm32")]
    fn write_pdf(&mut self, _path: &std::path::Path, name: &str, bytes: Vec<u8>) -> Result<(), String> {
        self.download = Some((name.to_owned(), bytes));
        Ok(())
    }

    pub fn choose_exit(&mut self, node: String) {
        if self.whose.as_ref().is_some_and(|w| w.default) && self.exit_nodes.iter().any(|(id,_)| id==&node) {
            self.ask(PaneCall::ExitNode { node });
        }
    }

    pub fn exit_label(&self) -> String {
        match self.exit_nodes.iter().find(|(id,_)| id == &self.exit_node) {
            Some((_,name)) => format!("Exit Node · {name}"),
            None => "Exit Node".into(),
        }
    }

    fn answered(&mut self, op: &str, then: Then, got: Result<CallResult, String>) {
        if matches!(op, "exit_nodes" | "exit_node") {
            if let Ok(reply) = &got {
                self.exit_nodes = reply.exit_nodes.clone().unwrap_or_default();
                if let Some((_,name)) = self.exit_nodes.first_mut() {
                    *name = "Profile host".into();
                }
                self.exit_node = reply.exit_node.clone().unwrap_or_default();
            } else if op == "exit_nodes" {
                // Older hosts or peers without shell access have no remote route control.
                self.exit_nodes.clear();
                return;
            }
        }
        match &got {
            Err(why) if op != "resize" && self.capture_delay == 0 => {
                self.said = Some(SaidLine {
                    text: if watch::unreached(why) {
                        say("bot_browser.cant_connect", &[])
                    } else {
                        say("bot_browser.couldnt_do", &[("op", op.into())])
                    },
                    tip: Some(why.clone()),
                    stopped: false,
                });
            }
            Ok(_) if self.capture_delay == 0 && !self.said.as_ref().is_some_and(|s| s.stopped) => self.said = None,
            // (no picture of the page before: looked at again now, not once the wait since is over, BaudeInternal#791)
            Ok(_) if self.capture_delay != 0 && matches!(op, "navigate" | "select_tab" | "close_tab" | "new_tab") => {
                if self.watch.is_some() {
                    self.look_again = true;
                } else {
                    self.later(Timer::Retry, Duration::ZERO);
                }
            }
            _ => {}
        }
        if let Then::SavePdf(path) = &then {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            use base64::Engine as _;
            let written = got.as_ref().map_err(Clone::clone)
                .and_then(|r| r.data.as_deref().ok_or_else(|| "no PDF came back".to_owned()))
                .and_then(|d| base64::engine::general_purpose::STANDARD.decode(d).map_err(|e| e.to_string()))
                .and_then(|bytes| self.write_pdf(path, &name, bytes));
            if self.capture_delay != 0 {
                if self.said.as_ref().is_some_and(|s| s.stopped) {
                    self.after_pdf = self.said.take();
                }
                self.later(Timer::PdfResult, Duration::from_secs(4));
            }
            self.said = Some(SaidLine {
                text: match &written {
                    Ok(()) => say("file_view.saved", &[("name", name.as_str().into())]),
                    Err(why) => say("browser.couldnt_save_pdf", &[("name", name.as_str().into()), ("why", why.as_str().into())]),
                },
                tip: None,
                stopped: false,
            });
            return;
        }
        if let (Then::Copied(key), Ok(r)) = (then, got) {
            if let Some(text) = r.text.filter(|t| !t.is_empty()) {
                self.clipboard = Some(text);
            } else if key == 'c' && !input::primary_is_cmd() && r.handled != Some(true) {
                let tab = self.tab();
                self.ask(PaneCall::Key {
                    tab,
                    keys: "ctrl+c".into(),
                });
            }
        }
    }

    pub fn back(&mut self) {
        let tab = self.tab();
        self.ask(PaneCall::Navigate {
            url: "back".into(),
            tab,
        });
    }

    pub fn forward(&mut self) {
        let tab = self.tab();
        self.ask(PaneCall::Navigate {
            url: "forward".into(),
            tab,
        });
    }

    pub fn reload(&mut self) {
        let tab = self.tab();
        self.ask(PaneCall::Navigate {
            url: "reload".into(),
            tab,
        });
    }

    pub fn new_tab(&mut self) {
        self.ask(PaneCall::NewTab {
            url: "about:blank".into(),
        });
    }

    pub fn select_tab(&mut self, id: &str) {
        if self.tab().as_deref() != Some(id) {
            self.ask(PaneCall::SelectTab { tab: id.to_owned() });
        }
    }

    pub fn close_tab(&mut self, id: &str) {
        self.ask(PaneCall::CloseTab { tab: id.to_owned() });
    }

    /// An address typed and Enter pressed: opened in the tab in front (blank: nothing). A browser not started is
    /// started by it (#484).
    pub fn submit_address(&mut self, text: &str) {
        let url = text.trim();
        if url.is_empty() {
            return;
        }
        if !self.woken {
            self.woken = true;
            self.stop_idle();
            if self.watch.is_none() {
                self.later(Timer::Woken, Duration::from_millis(500));
            }
        }
        let tab = self.tab();
        self.ask(PaneCall::Navigate {
            url: url.to_owned(),
            tab,
        });
    }

    /// A prompt answered: OK (accept) or Cancel, with what its fields have.
    pub fn answer_prompt(&mut self, id: &str, accept: bool, fields: &[(&str, String)]) {
        self.ask(PaneCall::AnswerPrompt {
            id: id.to_owned(),
            accept,
            fields: fields
                .iter()
                .map(|(k, v)| ((*k).to_owned(), v.clone()))
                .collect(),
        });
    }

    /// Read-only on or off: kept for the browser; a streamed Bot's page fitted to the panel again, or its own size.
    pub fn set_read_only(&mut self, on: bool) {
        if on == self.read_only {
            return;
        }
        if self.watch.is_some() && self.agent() {
            self.sized_to = None;
            if on {
                self.view_size = None;
                self.read_only = false;
                self.ask(PaneCall::Resize {
                    width: None,
                    height: None,
                    fit: None,
                    restore: Some(true),
                });
            }
        }
        self.read_only = on;
        if !on && self.watch.is_some() && self.agent() {
            self.fit_page();
        }
        if let Some(whose) = &self.whose {
            #[cfg(not(target_arch = "wasm32"))]
            keep_read_only(&whose.id, on);
            // (the account's settings are the frontend's to change: hold_read_only)
            #[cfg(target_arch = "wasm32")]
            self.held.insert(whose.id.clone(), on);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn held_read_only(&self, id: &str) -> bool {
        read_only_held(id)
    }

    #[cfg(target_arch = "wasm32")]
    fn held_read_only(&self, id: &str) -> bool {
        self.held.get(id).copied().unwrap_or(false)
    }

    /// The account's settings came, or changed on another page: the browser shown is read-only as they have it.
    #[cfg(target_arch = "wasm32")]
    pub fn held_came(&mut self, settings: &Settings) {
        self.held = settings.browser_read_only.clone().unwrap_or_default();
        self.read_only = self.whose.as_ref().is_some_and(|w| self.held_read_only(&w.id));
    }

    /// Suggestions for an address typed: the browser's history, where it keeps it on this machine.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn suggest(&self, typed: &str) -> Vec<history::Offer> {
        let (Some(whose), Some(remote)) = (&self.whose, &self.remote) else {
            return Vec::new();
        };
        let mine = self
            .network
            .read(|app| app.hosts.remotes.get(remote).is_some_and(|r| r.mine()));
        if !mine {
            return Vec::new();
        }
        let pid = if whose.default {
            "default".to_owned()
        } else {
            history::bot_profile_id(&whose.id)
        };
        history::suggest(&pid, typed)
    }

    // -------------------------------------------------------------------------------------- the page itself --

    /// The picture's size (CSS pixels) and the display's scale, as it's laid out: frames asked for at it once it
    /// settles (SIZE_MS after).
    pub fn set_picture(&mut self, w: f64, h: f64, scale: f64) {
        if (w, h, scale) == (self.picture.0, self.picture.1, self.scale) {
            return;
        }
        self.picture = (w, h);
        self.scale = if scale > 0. { scale } else { 1. };
        if self.watch.is_some() && !self.size_due {
            self.size_due = true;
            self.later(Timer::Size, Duration::from_millis(input::SIZE_MS));
        }
    }

    fn wanted_size(&self) -> (u32, u32) {
        let w = if self.picture.0 > 0. {
            self.picture.0
        } else {
            800.
        };
        let h = if self.picture.1 > 0. {
            self.picture.1
        } else {
            600.
        };
        (
            ((w * self.scale) as u32).max(200),
            ((h * self.scale) as u32).max(200),
        )
    }

    fn page_size(&self) -> (i64, i64) {
        (
            (self.picture.0 as i64).max(200),
            (self.picture.1 as i64).max(200),
        )
    }

    /// A streamed Bot's page laid out at the panel's shape, once for each size it's shown at; not while read-only.
    fn fit_page(&mut self) {
        if self.read_only {
            return;
        }
        let size = self.page_size();
        if Some(size) == self.sized_to {
            return;
        }
        self.sized_to = Some(size);
        if self.view_size == Some((size.0 as f64, size.1 as f64)) {
            return;
        }
        self.ask(PaneCall::Resize {
            width: Some(size.0),
            height: Some(size.1),
            fit: Some(true),
            restore: None,
        });
    }

    /// Where the frame's drawn in the picture: (x, y, width, height) and its CSS pixels' scale (sx, sy).
    pub fn frame_rect(&self) -> Option<(f64, f64, f64, f64, f64, f64)> {
        self.frame_place()?.rect(self.picture)
    }

    /// Whether the page shown is a scene's picture (browser-frame), not a live page's.
    pub fn still(&self) -> bool {
        self.still
    }

    /// The frame's size and the page's (what frame_rect places it by), for placing it at a picture size set_picture
    /// hasn't heard of yet: where it sits this frame, mid resize (the glow and the Bot's pointer fit to it, P543).
    pub fn frame_place(&self) -> Option<FramePlace> {
        let frame = self.frame.as_ref()?;
        Some(FramePlace { frame: (frame.w as f64, frame.h as f64), view: self.view_size })
    }

    fn to_page(&self, at: (f64, f64)) -> Option<(f64, f64)> {
        let frame = self.frame.as_ref()?;
        input::to_page(
            at,
            (frame.w as f64, frame.h as f64),
            self.picture,
            self.view_size,
        )
    }

    fn now(&self) -> f64 {
        self.born.elapsed().as_secs_f64()
    }

    /// A press on the picture at (its point).
    pub fn pressed(&mut self, at: (f64, f64), button: Button, mods: Mods) {
        self.press = Some(Press::new(at, button, mods));
    }

    /// The pointer moved to at (pressed or not): a drag's path, or (still for HOVER_MS) a hover.
    pub fn moved(&mut self, at: (f64, f64)) {
        self.pointer_at = Some(at);
        if let Some(press) = &mut self.press {
            press.moved(at);
        }
        self.later(Timer::Hover, Duration::from_millis(input::HOVER_MS));
    }

    /// The press let go: a click (counted) or a drag.
    pub fn released(&mut self) {
        let Some(press) = self.press.take() else {
            return;
        };
        self.flush_typing();
        let now = self.now();
        let tab = self.tab();
        let frame = self.frame.as_ref().map(|f| (f.w as f64, f.h as f64));
        let (picture, view) = (self.picture, self.view_size);
        let to_page = |p| input::to_page(p, frame?, picture, view);
        if let Some(call) =
            input::release_call(&press, &mut self.clicks, now, tab.as_deref(), to_page)
        {
            self.ask(call);
        }
    }

    /// A wheel's or trackpad's turn at the pointer: merged with those close by.
    pub fn scrolled(&mut self, dx: f64, dy: f64, wheel: bool) {
        self.scroll.add(dx, dy, wheel);
        if !self.scroll_due {
            self.scroll_due = true;
            self.later(Timer::Scroll, Duration::from_millis(input::SCROLL_MS));
        }
    }

    /// A key on the page: whether it was the page's (else it goes on to the window).
    pub fn key(&mut self, name: &str, ch: Option<char>, mods: Mods) -> bool {
        match input::key(name, ch, mods, !self.typed.is_empty()) {
            Key::Text(text) => {
                self.typed.push_str(&text);
                self.later(Timer::Typing, Duration::from_millis(input::TYPE_MS));
                true
            }
            Key::Pass => false,
            Key::Clipboard(c) => {
                self.flush_typing();
                if c != 'v' {
                    let tab = self.tab();
                    self.ask_then(PaneCall::Copy { tab, cut: c == 'x' }, Then::Copied(c));
                }
                // (paste: the frontend reads this machine's clipboard and calls paste)
                true
            }
            Key::Press(combo) => {
                self.flush_typing();
                let tab = self.tab();
                self.ask(PaneCall::Key { tab, keys: combo });
                true
            }
        }
    }

    /// This machine's clipboard's text pasted into the page.
    pub fn paste(&mut self, text: &str) {
        if !text.is_empty() {
            let tab = self.tab();
            self.ask(PaneCall::Paste {
                tab,
                text: text.to_owned(),
            });
        }
    }

    fn flush_typing(&mut self) {
        self.timers[Timer::Typing as usize] += 1;
        if !self.typed.is_empty() {
            let text = std::mem::take(&mut self.typed);
            let tab = self.tab();
            self.ask(PaneCall::Type {
                tab,
                text,
                anywhere: true,
            });
        }
    }

    /// A --scene ask for this page: `browser-state:<json>` (its state),
    /// `browser-frame:<path>` (a picture shown as its page), `browser-acting` (the Bot at its tools: glow and
    /// pointer), `browser-read-only` (watched only), `browser-out` (out in a window of its own). True when it was one.
    pub fn scene(&mut self, ask: &str) -> bool {
        if ask == "browser-live" {
            self.scene_live = true;
            return true;
        }
        if ["browser-go:", "browser-click:", "browser-type:"]
            .iter()
            .any(|p| ask.starts_with(p))
        {
            self.scene_steps.push_back(ask.to_owned());
            return true;
        }
        if let Some(state) = ask.strip_prefix("browser-state:") {
            if let Ok(state) = serde_json::from_str::<WatchState>(state) {
                self.scene_state = true;
                self.set_state(state);
            }
            return true;
        }
        if let Some(path) = ask.strip_prefix("browser-frame:") {
            if let Ok(bytes) = std::fs::read(path) {
                let (w, h) = jpeg_size(&bytes).unwrap_or((1280, 800));
                self.still = true;
                self.watch = None;
                self.frame = Some(Frame {
                    seq: 0,
                    w,
                    h,
                    jpeg: std::sync::Arc::new(bytes),
                    view: None,
                });
                self.body = Body::Page;
            }
            return true;
        }
        if ask == "browser-acting" {
            self.scene_acting = true;
            self.acting = true;
            self.pointer.set_acting(true);
            self.pointer.play(&PointerEvent {
                seq: Integer::from(1),
                kind: Some(PointerEventKind::Hover),
                x: Some(serde_json::Number::from(240)),
                y: Some(serde_json::Number::from(180)),
                path: None,
                count: None,
                dx: None,
                dy: None,
            });
            return true;
        }
        if ask == "browser-read-only" {
            self.read_only = true;
            return true;
        }
        if ask == "browser-out" {
            if let Some(whose) = &self.whose {
                set_out(&whose.id, true);
            }
            self.show_out();
            return true;
        }
        false
    }

    /// Whether the glow and pointer are drawn for a scene's frame too (browser-acting).
    pub fn presence_wanted(&self) -> bool {
        (self.watch.is_some() || self.acting) && self.body == Body::Page
    }
}

impl Pane {
    /// Whether what a scene asked of the page is drawn: its real frame in (browser-live), its steps done and what
    /// they changed come back (3 s after the last). A shot waits for it.
    pub fn scene_settled(&self) -> bool {
        if self.scene_live && self.frame.is_none() {
            return false;
        }
        if self.scene_stepping {
            return self
                .scene_done
                .is_some_and(|at| at.elapsed() > Duration::from_secs(3));
        }
        !(self.scene_live && !self.scene_steps.is_empty())
    }

    /// One of a scene's steps, done as a person would: an address typed and Enter pressed (`browser-go:URL`), a
    /// click at a point of the page, CSS pixels (`browser-click:X,Y`: pressed and let go on the picture where that
    /// point is drawn), text typed on the page (`browser-type:TEXT`: key by key).
    fn scene_step(&mut self, step: &str) {
        if let Some(url) = step.strip_prefix("browser-go:") {
            self.submit_address(url);
        } else if let Some(at) = step.strip_prefix("browser-click:") {
            let mut xy = at.split(',').filter_map(|v| v.trim().parse::<f64>().ok());
            if let (Some(cx), Some(cy), Some((x, y, _, _, sx, sy))) =
                (xy.next(), xy.next(), self.frame_rect())
            {
                let at = (x + cx * sx, y + cy * sy);
                self.moved(at);
                self.pressed(at, Button::Left, Mods::default());
                self.released();
            }
        } else if let Some(text) = step.strip_prefix("browser-type:") {
            for c in text.chars() {
                let name = if c == ' ' {
                    "space".to_owned()
                } else {
                    c.to_string()
                };
                self.key(&name, Some(c), Mods::default());
            }
        }
    }
}

/// A picture's size from its header (PNG or JPEG), for a scene's frame.
fn jpeg_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.starts_with(b"\x89PNG") && bytes.len() > 24 {
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((w, h));
    }
    let mut i = 2;
    while i + 9 < bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        let marker = bytes[i + 1];
        let len = u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]) as usize;
        if (0xC0..=0xCF).contains(&marker) && ![0xC4, 0xC8, 0xCC].contains(&marker) {
            let h = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]) as u32;
            let w = u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]) as u32;
            return Some((w, h));
        }
        i += 2 + len;
    }
    None
}

/// A frame's size and its page's (Pane::frame_place).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FramePlace {
    frame: (f64, f64),
    view: Option<(f64, f64)>,
}

impl FramePlace {
    /// The frame in a picture laid out picture big (CSS pixels): its x, y, width and height there, and the page's
    /// pixels to the picture's, across and down (Pane::frame_rect).
    pub fn rect(self, picture: (f64, f64)) -> Option<(f64, f64, f64, f64, f64, f64)> {
        let (fw, fh) = self.frame;
        let (ox, oy, s) = input::fit((fw, fh), picture)?;
        let (vw, vh) = self.view.unwrap_or((fw, fh));
        Some((ox, oy, fw * s, fh * s, fw * s / vw, fh * s / vh))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prompt_map(s: &str) -> BTreeMap<String, Value> {
        serde_json::from_str(s).unwrap()
    }

    #[test]
    fn capture_retries_preserve_the_reason_until_a_frame_resets_the_delay() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let home = tempfile::tempdir().unwrap();
        let net = Network::start(crate::network::NetworkOptions {
            home: Some(home.path().into()), ..Default::default()
        }).unwrap();
        let (mut pane, _rx) = Pane::new(rt.handle().clone(), net, true);
        let frame = || Frame { seq: 1, w: 1, h: 1, jpeg: Default::default(), view: None };
        pane.got_frame(frame());
        for (i, delay) in [3, 6, 12, 24, 48, 60, 60].into_iter().enumerate() {
            let end = match i {
                1 => Ended::Stopped(None),
                2 => Ended::Stopped(Some("timeout".into())),
                _ => Ended::Capture("No frame".into()),
            };
            let previous = pane.timers[Timer::Retry as usize];
            pane.ended(end);
            assert_eq!(pane.timers[Timer::Retry as usize], previous + 1);
            assert_eq!(pane.capture_delay, delay);
            pane.answered("click", Then::Nothing, Err("offline".into()));
            pane.answered("click", Then::Nothing, Ok(CallResult::default()));
            assert_eq!(pane.said.as_ref().unwrap().tip.as_deref(), Some("No frame"));
            // (another tab picked: looked at again at once, the wait after the next failure as it was)
            assert_eq!(pane.timers[Timer::Retry as usize], previous + 1);
            pane.answered("select_tab", Then::Nothing, Ok(CallResult::default()));
            assert_eq!(pane.timers[Timer::Retry as usize], previous + 2);
            assert_eq!(pane.capture_delay, delay);
        }
        let generation = pane.generation;
        pane.generation += 1; // a retry started before the export replied
        let export = |path| Event::Answered {
            generation, op: "save_pdf", then: Then::SavePdf(path),
            got: Ok(CallResult { data: Some("YQ==".into()), ..Default::default() }),
        };
        let saved = home.path().join("saved.pdf");
        assert!(pane.handle(export(saved.clone())));
        assert_eq!(std::fs::read(saved).unwrap(), b"a");
        assert!(pane.said.as_ref().unwrap().text.contains("saved.pdf"));
        assert!(pane.handle(export(home.path().join("missing/failed.pdf"))));
        assert!(pane.said.as_ref().unwrap().text.contains("failed.pdf"));
        pane.timer(Timer::PdfResult);
        assert_eq!(pane.said.as_ref().unwrap().tip.as_deref(), Some("No frame"));
        pane.got_frame(frame());
        assert_eq!(pane.capture_delay, 0);
        assert!(pane.said.is_none());
        pane.ended(Ended::Capture("Again".into()));
        assert_eq!(pane.capture_delay, 3);
        pane.ended(Ended::Idle);
        assert!(pane.idle && pane.said.is_none() && pane.frame.is_none());
        assert_eq!(pane.capture_delay, 0);
        pane.got_frame(frame());
        pane.ended(Ended::Capture("Old profile".into()));
        assert!(pane.said.is_some());
        pane.show_profile(ProfileTarget::Default("other".into()));
        assert!(pane.said.is_none());
    }

    #[test]
    fn a_tab_picked_as_its_page_is_tried_again_is_looked_at_once_thats_failed() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let home = tempfile::tempdir().unwrap();
        let net = Network::start(crate::network::NetworkOptions {
            home: Some(home.path().into()), ..Default::default()
        }).unwrap();
        let (mut pane, mut rx) = Pane::new(rt.handle().clone(), net, true);
        let mut soon = || rt.block_on(async {
            let until = tokio::time::Instant::now() + Duration::from_millis(300);
            while let Ok(Some(event)) = tokio::time::timeout_at(until, rx.recv()).await {
                if matches!(event, Event::Timer(Timer::Retry, _)) { return true; }
            }
            false
        });
        pane.ended(Ended::Capture("No frame".into()));
        assert!(!soon());
        // (picked with a try under way, its watch there)
        pane.look_again = true;
        pane.ended(Ended::Capture("No frame".into()));
        assert!(soon());
        assert_eq!(pane.capture_delay, 6);
        pane.ended(Ended::Capture("No frame".into()));
        assert!(!soon());
    }

    #[test]
    fn profile_change_discards_the_last_owners_exit_nodes_and_late_replies() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let home = tempfile::tempdir().unwrap();
        let net = Network::start(crate::network::NetworkOptions {
            home: Some(home.path().into()), ..Default::default()
        }).unwrap();
        let (mut pane, _rx) = Pane::new(rt.handle().clone(), net, true);
        pane.show_profile(ProfileTarget::Default("one".into()));
        let target = pane.whose.as_ref().unwrap();
        assert_eq!(target.wire_target().1, Some(true));
        assert!(target.wire_target().0.is_none());
        let reply: CallResult = serde_json::from_str(
            r#"{"exit_node":"studio","exit_nodes":[["This device","This device"],["studio","Studio"]]}"#
        ).unwrap();
        let generation = pane.generation;
        pane.answered("exit_nodes", Then::Nothing, Ok(reply.clone()));
        assert_eq!(pane.exit_label(), "Exit Node · Studio");
        pane.hosts = vec![("one".into(), "One".into()), ("two".into(), "Two".into())];
        pane.pick_host(1);
        assert_eq!(pane.owner(), "Two");
        assert!(pane.exit_nodes.is_empty());
        assert!(!pane.handle(Event::Answered {
            generation, op: "exit_node", then: Then::Nothing, got: Ok(reply)
        }));
        assert!(pane.exit_nodes.is_empty());
    }

    #[test]
    fn a_retina_watch_fills_the_pane_and_keeps_input_in_page_pixels() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let home = tempfile::tempdir().unwrap();
        let net = Network::start(crate::network::NetworkOptions {
            home: Some(home.path().into()), ..Default::default()
        }).unwrap();
        let (mut pane, _rx) = Pane::new(rt.handle().clone(), net, true);
        pane.read_only = true;
        pane.set_picture(320., 240., 2.);
        pane.fit_page();
        assert_eq!(pane.sized_to, None);
        pane.read_only = false;
        for (w, h) in [(320, 240), (400, 640)] {
            pane.set_picture(w as f64, h as f64, 2.);
            pane.fit_page();
            assert_eq!(pane.sized_to, Some((w as i64, h as i64)));
            assert_eq!(pane.wanted_size(), (2 * w, 2 * h));
            pane.got_frame(Frame {
                seq: w as i64, w: 2 * w, h: 2 * h, jpeg: Default::default(), view: Some((w, h)),
            });
            assert_eq!(pane.frame_rect(), Some((0., 0., w as f64, h as f64, 1., 1.)));
            assert_eq!(pane.to_page((123., 91.)), Some((123., 91.)));
        }
    }

    #[test]
    fn the_frame_fits_the_picture_as_it_is_laid_out_now() {
        // (P543: a resize under way, the glow and pointer placed at the picture's new size, not its last)
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let home = tempfile::tempdir().unwrap();
        let net = Network::start(crate::network::NetworkOptions {
            home: Some(home.path().into()), ..Default::default()
        }).unwrap();
        let (mut pane, _rx) = Pane::new(rt.handle().clone(), net, true);
        pane.frame = Some(Frame { seq: 0, w: 1280, h: 800, jpeg: std::sync::Arc::new(Vec::new()), view: None });
        pane.set_picture(640., 400., 1.);
        assert_eq!(pane.frame_rect(), Some((0., 0., 640., 400., 0.5, 0.5)));
        // (wider than the page: the frame as tall as the picture, centred)
        assert_eq!(pane.frame_place().unwrap().rect((1600., 400.)), Some((480., 0., 640., 400., 0.5, 0.5)));
        assert_eq!(pane.frame_place().unwrap().rect((1280., 800.)), Some((0., 0., 1280., 800., 1., 1.)));
        assert_eq!(pane.frame_place().unwrap().rect((0., 800.)), None);
    }

    #[test]
    fn a_saved_pdf_is_written_and_said() {
        use base64::Engine as _;
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let _guard = rt.enter();
        let home = tempfile::tempdir().unwrap();
        let net = Network::start(crate::network::NetworkOptions {
            home: Some(home.path().into()), ..Default::default()
        }).unwrap();
        let (mut pane, _rx) = Pane::new(rt.handle().clone(), net, true);
        let path = home.path().join("Page.pdf");
        let reply = CallResult { data: Some(base64::engine::general_purpose::STANDARD.encode(b"%PDF-1.7 x")), ..Default::default() };
        pane.answered("save_pdf", Then::SavePdf(path.clone()), Ok(reply));
        assert_eq!(std::fs::read(&path).unwrap(), b"%PDF-1.7 x");
        assert_eq!(pane.said.as_ref().map(|s| s.text.as_str()), Some("Saved Page.pdf"));
        // (none came back: said, nothing written)
        let gone = home.path().join("None.pdf");
        pane.answered("save_pdf", Then::SavePdf(gone.clone()), Ok(CallResult::default()));
        assert!(!gone.exists());
        assert!(pane.said.as_ref().is_some_and(|s| s.text.contains("None.pdf")), "{:?}", pane.said.as_ref().map(|s| &s.text));
    }

    #[test]
    fn cards() {
        let card = Card::of(&prompt_map(
            r#"{"id": 3, "kind": "sign_in", "host": "", "realm": "r"}"#,
        ));
        assert!(card.sign_in && card.cancel && !card.ok_disabled);
        assert_eq!(card.id, "3");
        let alert = Card::of(&prompt_map(
            r#"{"id": "a", "kind": "alert", "message": "hi"}"#,
        ));
        assert!(!alert.cancel);
        assert_eq!(alert.text, "hi");
        assert!(Card::of(&prompt_map(r#"{"id": "f", "kind": "files"}"#)).ok_disabled);
        assert_eq!(
            Card::of(&prompt_map(
                r#"{"id": "p", "kind": "prompt", "default": "x"}"#
            ))
            .text_field,
            Some("x".into())
        );
    }

    #[test]
    fn png_size() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&640u32.to_be_bytes());
        png.extend_from_slice(&480u32.to_be_bytes());
        png.extend_from_slice(&[0; 8]);
        assert_eq!(jpeg_size(&png), Some((640, 480)));
    }

    #[test]
    fn submit_address_wakes_idle_browser() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _guard = rt.enter();
        let net = Network::start(crate::network::NetworkOptions::default()).unwrap();
        let (mut pane, _rx) = Pane::new(rt.handle().clone(), net, false);
        pane.show_idle();
        assert!(pane.idle);
        assert!(!pane.woken);
        pane.submit_address("https://example.com");
        assert!(pane.woken);
        assert!(!pane.idle);
    }
}
