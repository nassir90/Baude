//! Meta's conversation in a window (metachat.MetaChat, metacards.MetaCards): what's sent and how (submit), the reply
//! as it comes (the agent's messages), what its tools did and asked (asks), a message reverted (revert_to), the
//! conversation cleared or rotated away, and how much of its window the session's used. A window feeds it the
//! [`Event`]s its channel brings ([`MetaCore::handle`]), draws what [`super::view`] makes of it, and does what it
//! leaves in [`MetaCore::effects`].

use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::mpsc as std_mpsc,
};

use serde_json::{Value, json};
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use super::{
    CONFIRM_WAIT, EDIT_TOOLS,
    agent::{self, Agent, Permission, Spec},
    forms,
    journal,
    settings::{self, Settings},
    socket::{Call, ToolSocket},
    store::Store,
    text::{self, say, said_value},
    tools,
};
use crate::{network::Network, state::HostItem};

/// What comes to a window's Meta on its channel.
pub enum Event {
    /// A line of the session's (a stream-json message; its stderr as {"type": "_stderr"}).
    Agent { id: u64, msg: Value },
    /// The session's process ended.
    AgentExit { id: u64, code: i32 },
    /// A call of one of Meta's tools, on the app's socket.
    Tool(Call),
    /// A slow tool's work done (off the main loop): what's left of it done here.
    Later { id: u64, out: Value },
    /// A slow tool's work asks the user (a Deny / yes card), and waits for the answer.
    Confirm { text: String, yes: String, code: Option<String>, reply: std_mpsc::Sender<bool> },
    /// A host answered something Meta asked of it (a rename, an archive, a session started).
    Host { what: HostAsk, reply: Result<Value, String> },
    /// Something that went on in the background (a model fetched, an adapter built): said with the next message.
    Told(String),
    /// Every few seconds while the model's unavailable: looked at again.
    Tick,
}

/// What Meta asked a host, for what's done with its answer.
pub enum HostAsk {
    /// A chat renamed, archived or unarchived there: nothing more, unless it was refused (a toast).
    Done { said: String },
    /// A session started from the spawn_agent form: listed in its group and opened.
    Started { host: String, form: String, group: String, folder: String },
    /// An access rule's state on a host (a row's).
    Access { host: String },
}

/// What a window does for its Meta, left in [`MetaCore::effects`] after each call.
#[derive(Clone, Debug, PartialEq)]
pub enum Effect {
    /// The conversation drawn again.
    Redraw,
    /// Only the reply coming changed (its last part grew, a card's state).
    RedrawLive,
    /// What the left bar marks changed: the sidebar drawn again.
    MarksChanged,
    /// A chat opened as the sidebar opens one.
    OpenChat(HostItem),
    /// A host picked as New session's (its chats listed).
    PickHost(String),
    /// A chat's Move to Trash flow, with its confirmation.
    Trash(HostItem),
    Toast(String),
    /// A reply or question while Meta's out of sight: a desktop notification.
    Notify(String),
    /// What's in the box, put there (a revert, a message not sent).
    SetBox(String),
    /// The box's focus (a revert).
    FocusBox,
    /// A turn started or ended (the stop button, the working dots, Meta shell's bar).
    Busy(bool),
    /// A setting Meta changed: applied by the window (scales, full width, accent, theme).
    SettingChanged(String),
    /// What a card's actions changed, lit brighter in the left bar (or not).
    Light { keys: Vec<String>, on: bool },
}

/// What a window tells its Meta of itself.
#[derive(Clone, Debug, Default)]
pub struct WindowInfo {
    /// The app: Baude.
    pub app: String,
    /// The window's folder (its chat's): where Meta's session starts, and what it reads unasked.
    pub cwd: Option<PathBuf>,
    pub open_chat: Option<HostItem>,
    /// The themes installed (Settings' Theme row's choices).
    pub themes: Vec<String>,
    /// The code fonts there are.
    pub code_fonts: Vec<String>,
    /// Whether Meta's in sight (its page shown, the window active): no notification then.
    pub in_sight: bool,
    /// The effort and mode the top bar has (a started chat's): "medium", "default".
    pub effort: Option<String>,
    pub mode: Option<String>,
}

/// A turn: what the reply's made of as it comes (metacards' turn dict).
#[derive(Default)]
pub struct Turn {
    pub agent: u64,
    /// Its parts in order: {"kind": "text"|"tool"|"compact", ...}, as meta.json keeps a reply's items.
    pub items: Vec<Value>,
    pub actions: Vec<String>,
    pub shown: Vec<Value>,
    pub code: Vec<Value>,
    pub streamed: bool,
    /// The message it answers (its index in the conversation as sent).
    pub msg: Value,
    /// What Meta was to be told with it (kept, if it isn't sent).
    pub told: Vec<String>,
    /// Whether anything came before it in the conversation.
    pub carried: bool,
    /// What the user brought of the message (counted against a fresh window).
    pub brought: String,
    pub stopped: bool,
    /// The item a tool's call is on (its index).
    pub at: Option<usize>,
    /// run_python's card, while its code runs.
    pub nested: Option<usize>,
    /// The turn's change to what the left bar lists (an action's id).
    pub bundle: Option<String>,
    pub warned: Vec<String>,
    /// The text sent to the session.
    pub said: String,
}

impl Turn {
    pub fn text(&self) -> String {
        self.items
            .iter()
            .filter(|it| it["kind"] == "text")
            .filter_map(|it| it["text"].as_str())
            .collect::<Vec<_>>()
            .join("")
    }
}

/// A question to the user at the conversation's end: a read or command to allow, or a change to confirm.
pub struct Ask {
    pub id: u64,
    pub text: String,
    pub code: Option<String>,
    pub yes: String,
    pub kind: AskKind,
}

pub enum AskKind {
    Permission { agent: u64, rid: String, name: String, input: Value },
    Confirm(std_mpsc::Sender<bool>),
}

/// A message of yours being reverted, not sent yet (revert_to).
pub struct Revert {
    /// Its place in the conversation: it and what's after it hidden.
    pub at: usize,
    /// How many there were when it was pressed (what another window's added since is kept).
    pub upto: usize,
    pub draft: String,
}

/// How much of its window the session's said it's used.
#[derive(Clone, Debug, Default)]
pub struct Usage {
    pub used: Option<u64>,
    pub max: Option<u64>,
    pub categories: Vec<Value>,
}

/// What a tool answers with.
pub enum Answer {
    /// {"text", "data"?} or {"error"}: said to Meta at once.
    Now(Value),
    /// Slow: work() off the main loop, then done(core, out) here (only while its turn's still the one going).
    Later {
        work: Box<dyn FnOnce(&Confirmer) -> Value + Send>,
        done: Option<Box<dyn FnOnce(&mut MetaCore, Value) -> Value>>,
    },
}

impl Answer {
    pub fn text(text: impl Into<String>) -> Self {
        Self::Now(json!({"text": text.into()}))
    }
}

/// What a slow tool's work asks the user with: Deny or yes, waited for (a no, the turn stopped, or no answer in
/// CONFIRM_WAIT: false).
pub struct Confirmer {
    events: UnboundedSender<Event>,
}

impl Confirmer {
    pub fn confirm(&self, text: &str, yes: &str, code: Option<String>) -> bool {
        let (tx, rx) = std_mpsc::channel();
        if self
            .events
            .send(Event::Confirm { text: text.to_owned(), yes: yes.to_owned(), code, reply: tx })
            .is_err()
        {
            return false;
        }
        rx.recv_timeout(std::time::Duration::from_secs(CONFIRM_WAIT)).unwrap_or(false)
    }

    pub fn events(&self) -> UnboundedSender<Event> {
        self.events.clone()
    }
}

struct Pending {
    reply: oneshot::Sender<Value>,
    done: Option<Box<dyn FnOnce(&mut MetaCore, Value) -> Value>>,
    agent: u64,
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// A window's Meta.
pub struct MetaCore {
    pub store: Store,
    pub settings: Settings,
    pub network: Option<Network>,
    pub window: WindowInfo,
    pub events: UnboundedSender<Event>,
    socket: Option<ToolSocket>,
    /// The relay's command and its own first arguments (`<this program> --meta-relay`).
    pub relay: (PathBuf, Vec<String>),
    pub agent: Option<Agent>,
    next_id: u64,
    pub turn: Option<Turn>,
    pub asks: Vec<Ask>,
    pub reverting: Option<Revert>,
    /// The chats highlight_chats lit (their ids), till the next message.
    pub lit: Vec<String>,
    pub forms: BTreeMap<String, forms::Live>,
    pending: HashMap<u64, Pending>,
    pub usage: Usage,
    /// The session said the conversation's more than its window holds.
    pub outgrew: bool,
    /// The model whose window's too small for Meta's own instructions.
    pub too_small: Option<String>,
    /// Windows the sessions said they have, by model (their next session's, before it says).
    windows: HashMap<String, u64>,
    pub effects: Vec<Effect>,
    /// A session just stopped mid-turn: its turn ends after a while if it hasn't (STOP_WAIT).
    stopping: Option<(u64, std::time::Instant)>,
    /// Signed in while a turn ran: its next message on the new sign-in.
    pub signed_in_after: bool,
}

impl MetaCore {
    pub fn new(store: Store, settings: Settings, network: Option<Network>, events: UnboundedSender<Event>) -> Self {
        Self {
            store,
            settings,
            network,
            window: WindowInfo { app: "Baude".into(), ..WindowInfo::default() },
            events,
            socket: None,
            relay: (std::env::current_exe().unwrap_or_default(), vec!["--meta-relay".into()]),
            agent: None,
            next_id: 1,
            turn: None,
            asks: Vec::new(),
            reverting: None,
            lit: Vec::new(),
            forms: BTreeMap::new(),
            pending: HashMap::new(),
            usage: Usage::default(),
            outgrew: false,
            too_small: None,
            windows: HashMap::new(),
            effects: Vec::new(),
            stopping: None,
            signed_in_after: false,
        }
    }

    /// The app's socket Meta's tools come in on (run_python's calls too).
    pub fn socket_path(&self) -> String {
        self.socket.as_ref().map(|s| s.path.to_string_lossy().into_owned()).unwrap_or_default()
    }

    pub fn take_effects(&mut self) -> Vec<Effect> {
        let mut out = std::mem::take(&mut self.effects);
        out.dedup();
        out
    }

    fn effect(&mut self, effect: Effect) {
        self.effects.push(effect);
    }

    pub fn messages(&self) -> &[Value] {
        &self.store.messages
    }

    pub fn busy(&self) -> bool {
        self.turn.is_some()
    }

    /// Whether the conversation's to be shown again (another window's change to meta.json taken up).
    pub fn reload(&mut self) -> bool {
        if self.turn.is_some() {
            return false;
        }
        let changed = self.store.reload();
        if changed {
            self.effect(Effect::Redraw);
            self.effect(Effect::MarksChanged);
        }
        changed
    }

    pub fn save(&mut self) {
        if let Err(e) = self.store.save() {
            eprintln!("baude: Meta's conversation not kept: {e}");
        }
    }

    /// The model Meta runs on: settings.json's meta_model, else Haiku.
    pub fn model(&self) -> String {
        settings::model(&self.settings.current())
    }

    pub fn window_of(&self, model: &str) -> Option<u64> {
        self.windows.get(model).copied().or_else(|| agent::window_of(model))
    }

    // ---------------------------------------------------------------- the box

    /// What the box's state is over it: Context Exhausted, the model unavailable, a window too small; None: it sends.
    pub fn exhausted(&self) -> Option<String> {
        let model = self.model();
        if !settings::available(&model) {
            return Some(say("meta.unavailable", &[]));
        }
        if self.reverting.is_some() {
            return None;
        }
        if self.too_small.as_deref() == Some(model.as_str()) {
            return Some(say("meta.too_small", &[]));
        }
        let over = match (self.usage.used, self.usage_window()) {
            (Some(used), Some(max)) => used >= max,
            _ => false,
        };
        let outgrown = self.outgrew && self.agent.as_ref().is_some_and(|a| a.model == model);
        ((over || outgrown) && self.turn.is_none()).then(|| say("context_usage.exhausted", &[]))
    }

    /// The window the meter's in: the session's, if it's on the model picked, else the picked model's.
    pub fn usage_window(&self) -> Option<u64> {
        let model = self.model();
        match &self.agent {
            Some(a) if a.model == model => self.usage.max.or(a.window),
            _ => self.window_of(&model),
        }
    }

    /// The send button's tooltip: the model the next message asks, its effort and modes.
    pub fn send_tip(&self) -> String {
        let st = self.settings.current();
        let model = self.model();
        let mut name = settings::model_name(&st, &model);
        if let Some(effort) = settings::effort(&st) {
            name = format!("{name}, {}", settings::effort_label(&effort).to_lowercase());
        }
        if settings::runs_commands(&st) {
            name = say("meta.with_commands", &[("model", &name)]);
        }
        if settings::code_mode(&st) {
            name = say("meta.with_code_mode", &[("model", &name)]);
        }
        let shortcut = if cfg!(target_os = "macos") { "⌘Enter" } else { "Ctrl+Enter" };
        say("meta.send_tip", &[("model", &name), ("shortcut", shortcut)])
    }

    /// The context meter: its text, how full (None: no bar), its tooltip.
    pub fn meter(&self) -> (String, Option<f64>, String) {
        use crate::chat::fmt_tokens;
        let total = self.usage_window();
        match (self.usage.used, total) {
            (Some(used), Some(total)) if total > 0 => {
                let cats: Vec<String> = self
                    .usage
                    .categories
                    .iter()
                    .filter(|c| c["tokens"].as_u64().unwrap_or(0) > 0 && c["kind"] != "deferred")
                    .map(|c| format!("{}: {}", c["name"].as_str().unwrap_or(""), fmt_tokens(c["tokens"].as_u64().unwrap_or(0))))
                    .collect();
                let fill = (used as f64 / total as f64).min(1.0);
                let fill = if self.outgrew { 1.0 } else { fill };
                (
                    say("context_usage.count", &[("used", &fmt_tokens(used)), ("total", &fmt_tokens(total))]),
                    Some(fill),
                    say(
                        "context_usage.usage_percent",
                        &[("percent", &format!("{:.0}%", fill * 100.0)), ("categories", &cats.join("\n"))],
                    ),
                )
            }
            (Some(used), None) => (
                say("context_usage.used_no_limit", &[("used", &fmt_tokens(used))]),
                None,
                say("context_usage.tooltip", &[]),
            ),
            (None, Some(total)) => (
                say("context_usage.window_only", &[("total", &fmt_tokens(total))]),
                Some(0.0),
                crate::copy::say("context_usage.window_known", &[("total", total.into())]),
            ),
            _ => (say("context_usage.unknown_no_limit", &[]), None, say("context_usage.tooltip", &[])),
        }
    }

    // ---------------------------------------------------------------- sending

    /// The box sent (Ctrl+Enter, the send button): what was in it. Returns whether it was taken (the box cleared).
    pub fn submit(&mut self, text: &str) -> bool {
        let text = text.trim();
        let cleared = matches!(text.to_lowercase().as_str(), "clear" | "/clear");
        if cleared && self.turn.is_none() {
            self.clear(false);
            return true;
        }
        if self.turn.is_some() || self.exhausted().is_some() || text.is_empty() {
            return false;
        }
        if self.reverting.is_some() {
            self.commit_revert();
        }
        let msg = self.make_message(text);
        self.store.messages.push(msg.clone());
        if !self.lit.is_empty() {
            self.lit.clear();
            self.effect(Effect::MarksChanged);
        }
        let st = self.settings.current();
        let key = format!(
            "{}|{}|{}|{}|{}",
            self.window.cwd.as_ref().map(|p| p.display().to_string()).unwrap_or_default(),
            self.model(),
            settings::effort(&st).unwrap_or_default(),
            settings::code_mode(&st),
            settings::runs_commands(&st)
        );
        if self.agent.as_ref().is_some_and(|a| a.key != key) {
            self.close_agent();
        }
        if self.agent.is_none()
            && let Err(why) = self.start_agent(key)
        {
            self.store.messages.push(json!({"role": "meta", "text": why, "error": true, "t": now()}));
            self.save();
            self.effect(Effect::Redraw);
            return true;
        }
        let carried = self.store.messages[..self.store.messages.len() - 1]
            .iter()
            .any(|m| m["error"] != true);
        let told = self.store.told.clone();
        let agent_id = self.agent.as_ref().map_or(0, |a| a.id);
        let (said, brought) = self.message_for(&msg);
        self.turn = Some(Turn {
            agent: agent_id,
            items: Vec::new(),
            actions: Vec::new(),
            shown: Vec::new(),
            code: Vec::new(),
            streamed: false,
            msg,
            told,
            carried,
            brought,
            stopped: false,
            at: None,
            nested: None,
            bundle: None,
            warned: Vec::new(),
            said: said.clone(),
        });
        let agent = self.agent.as_mut().expect("started");
        if agent.fresh {
            agent.ask_usage("first");
        } else {
            agent.user(&said);
        }
        self.save();
        self.effect(Effect::Redraw);
        self.effect(Effect::Busy(true));
        true
    }

    /// A message as it's kept: what was written, and what it references.
    fn make_message(&self, text: &str) -> Value {
        let mut msg = json!({"role": "user", "text": text, "t": now()});
        let refs: Vec<Value> = tools::referenced(self, text)
            .into_iter()
            .map(|it| json!({"surface": it.surface, "what": format!("{}, {}", it.what, it.summary), "icon": it.icon}))
            .collect();
        if !refs.is_empty() {
            msg["refs"] = Value::Array(refs);
        }
        msg
    }

    /// What's sent for a message: a new session's index and what was said before it; what the user's done since;
    /// what it references; and what was written. And what of it the user brought.
    fn message_for(&mut self, msg: &Value) -> (String, String) {
        let mut own = Vec::new();
        if self.agent.as_ref().is_some_and(|a| a.fresh) {
            own.push(format!("<app_index>\n{}\n</app_index>", tools::index_text(self)));
            let earlier = text::earlier_said(&self.store.messages[..self.store.messages.len() - 1]);
            if !earlier.is_empty() {
                own.push(earlier);
            }
        }
        let mut brought = self.since();
        brought.extend(tools::context(self, msg["text"].as_str().unwrap_or("")));
        brought.push(msg["text"].as_str().unwrap_or("").to_owned());
        let join = |parts: &[String]| {
            parts
                .iter()
                .filter(|p| !p.is_empty())
                .map(|p| p.trim_matches('\n').to_owned())
                .collect::<Vec<_>>()
                .join("\n\n")
        };
        let all: Vec<String> = own.iter().chain(brought.iter()).cloned().collect();
        (join(&all), join(&brought))
    }

    /// What the user's done that Meta hasn't been told: its actions undone or redone, forms submitted, the settings
    /// changed with the rows under its replies.
    fn since(&mut self) -> Vec<String> {
        let mut out: Vec<String> = std::mem::take(&mut self.store.told);
        let st = self.settings.current();
        for m in &mut self.store.messages {
            let Some(items) = m.get_mut("items").and_then(Value::as_array_mut) else {
                continue;
            };
            for it in items.iter_mut().filter(|it| it["kind"] == "tool") {
                let Some(shown) = it.get_mut("shown").and_then(Value::as_array_mut) else {
                    continue;
                };
                for spec in shown.iter_mut() {
                    if spec["kind"] != "setting" || spec.get("set").is_none() {
                        continue;
                    }
                    let name = spec["name"].as_str().unwrap_or("").to_owned();
                    let Some(now) = settings::value(&st, &name, &self.window) else {
                        continue;
                    };
                    let was = spec.get("told").cloned().unwrap_or_else(|| spec["set"].clone());
                    if !settings::same(&now, &was) {
                        out.push(format!(
                            "(The user set {name} to {} with the row under your reply.)",
                            said_value(&now)
                        ));
                        spec["told"] = now;
                    }
                }
            }
        }
        out
    }

    fn start_agent(&mut self, key: String) -> Result<(), String> {
        if self.socket.is_none() {
            self.socket = Some(
                ToolSocket::start(self.events.clone())
                    .map_err(|e| say("meta.couldnt_run", &[("model", &self.model()), ("why", &e.to_string())]))?,
            );
        }
        let st = self.settings.current();
        let tools = tools::all_tools();
        let offered = if settings::code_mode(&st) { tools::code_tools() } else { tools.clone() };
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("/"));
        let cwd = self.window.cwd.clone().filter(|p| p.is_dir()).unwrap_or(home);
        let spec = Spec {
            model: self.model(),
            effort: settings::effort(&st),
            commands: settings::runs_commands(&st),
            system: tools::system(self, &tools),
            tools: offered,
            cwd,
            roots: self.window.cwd.iter().cloned().collect(),
            relay: self.relay.clone(),
            socket: self.socket.as_ref().map(|s| s.path.clone()).unwrap_or_default(),
            token: uuid::Uuid::new_v4().simple().to_string(),
        };
        let id = self.next_id;
        self.next_id += 1;
        let agent = Agent::start(id, key, spec, self.events.clone())?;
        self.agent = Some(agent);
        Ok(())
    }

    /// Its session stopped (the conversation cleared, the window gone, another model): the next message starts
    /// another, told what was said.
    pub fn close_agent(&mut self) {
        if let Some(mut agent) = self.agent.take() {
            agent.kill();
            if let Some(turn) = self.turn.take_if(|t| t.agent == agent.id) {
                let text = turn.text();
                self.done(turn, text.trim().to_owned(), None, DoneHow::Plain);
            }
        }
        self.usage = Usage::default();
        self.outgrew = false;
        self.too_small = None;
    }

    /// The turn interrupted (Esc, the stop button): what's been said kept; the session too, unless it won't stop.
    pub fn stop(&mut self) {
        let Some(turn) = self.turn.as_mut() else {
            return;
        };
        if turn.stopped {
            return;
        }
        turn.stopped = true;
        let agent_id = turn.agent;
        self.drop_asks(true);
        let fresh = self.agent.as_ref().is_some_and(|a| a.fresh);
        if fresh {
            if let Some(turn) = self.turn.take() {
                self.done(turn, String::new(), None, DoneHow::Plain);
            }
            return;
        }
        if let Some(agent) = self.agent.as_mut() {
            agent.control(json!({"subtype": "interrupt"}));
        }
        self.stopping = Some((agent_id, std::time::Instant::now()));
    }

    /// A tick of the window's (every second or so): a stopped turn that hasn't ended, its session stopped.
    pub fn tick(&mut self) {
        if let Some((id, at)) = self.stopping
            && at.elapsed() > std::time::Duration::from_millis(3000)
        {
            self.stopping = None;
            if self.turn.as_ref().is_some_and(|t| t.agent == id) && self.agent.as_ref().is_some_and(|a| a.id == id) {
                self.close_agent();
                self.effect(Effect::Redraw);
            }
        }
    }

    // ---------------------------------------------------------------- the conversation

    /// Clear (keep: Rotate, the old one kept as a Bot's past ones are).
    pub fn clear(&mut self, keep: bool) {
        if let Some(rev) = self.reverting.take() {
            self.effect(Effect::SetBox(rev.draft));
        }
        self.close_agent();
        if keep && !self.store.messages.is_empty() {
            let messages = std::mem::take(&mut self.store.messages);
            self.store.keep_past(messages, now());
        }
        self.store.messages.clear();
        self.forms.clear();
        self.save();
        self.effect(Effect::Redraw);
    }

    /// Whether a message of yours can be reverted now: not while Meta's answering.
    pub fn can_revert(&self) -> bool {
        self.turn.is_none()
    }

    /// A message of yours reverted, tentatively (its index): it and what came after hidden, what it said in the box
    /// (draft: what was in the box). Esc puts them back (cancel_revert); sending makes the revert.
    pub fn revert_to(&mut self, at: usize, draft: &str) {
        if !self.can_revert() || self.store.messages.get(at).is_none_or(|m| m["role"] != "user") {
            return;
        }
        let draft = self.reverting.take().map_or_else(|| draft.to_owned(), |r| r.draft);
        self.reverting = Some(Revert { at, upto: self.store.messages.len(), draft });
        let text = self.store.messages[at]["text"].as_str().unwrap_or("").to_owned();
        self.effect(Effect::SetBox(text));
        self.effect(Effect::FocusBox);
        self.effect(Effect::Redraw);
    }

    pub fn cancel_revert(&mut self) {
        if let Some(rev) = self.reverting.take() {
            self.effect(Effect::SetBox(rev.draft));
            self.effect(Effect::Redraw);
        }
    }

    /// A revert sent: the message and what came after it when it was pressed out of the conversation, the session
    /// stopped, so the next message's is a new one told only what's left. The actions its replies took stay.
    fn commit_revert(&mut self) {
        let Some(rev) = self.reverting.take() else {
            return;
        };
        let upto = rev.upto.min(self.store.messages.len());
        if rev.at < upto {
            self.store.messages.drain(rev.at..upto);
        }
        self.close_agent();
        self.save();
    }

    /// Esc in the box: the reply stopped, or the revert cancelled. Whether it was taken.
    pub fn escape(&mut self) -> bool {
        if self.turn.is_some() {
            self.stop();
            true
        } else if self.reverting.is_some() {
            self.cancel_revert();
            true
        } else {
            false
        }
    }

    // ---------------------------------------------------------------- events

    pub fn handle(&mut self, event: Event) {
        match event {
            Event::Agent { id, msg } => self.on_msg(id, msg),
            Event::AgentExit { id, code } => self.on_exit(id, code),
            Event::Tool(call) => self.on_call(call),
            Event::Later { id, out } => self.on_later(id, out),
            Event::Confirm { text, yes, code, reply } => {
                if self.turn.as_ref().is_none_or(|t| t.stopped) {
                    let _ = reply.send(false);
                    return;
                }
                self.ask(text, yes, code, AskKind::Confirm(reply));
            }
            Event::Host { what, reply } => tools::host_answered(self, what, reply),
            Event::Told(said) => {
                self.tell(said);
                self.save();
            }
            Event::Tick => {}
        }
    }

    fn agent_is(&self, id: u64) -> bool {
        self.agent.as_ref().is_some_and(|a| a.id == id && !a.closed)
    }

    fn on_msg(&mut self, id: u64, msg: Value) {
        if !self.agent_is(id) {
            return;
        }
        let kind = msg["type"].as_str().unwrap_or("").to_owned();
        let sub = msg["subtype"].as_str().unwrap_or("").to_owned();
        if kind == "system"
            && let Some(mode) = msg["permissionMode"].as_str()
        {
            if let Some(a) = self.agent.as_mut() {
                a.started_mode = Some(mode.to_owned());
            }
        }
        if kind == "system" && sub == "compact_boundary" {
            self.context_soon();
        }
        let in_turn = self.turn.as_ref().is_some_and(|t| t.agent == id);
        let said = if in_turn { compact_said(&msg) } else { None };
        if let Some((what, detail)) = &said
            && what != "summary"
        {
            self.compaction(what, detail.clone());
        }
        match kind.as_str() {
            "_stderr" => {
                let line = msg["text"].as_str().unwrap_or("").to_owned();
                if let Some(a) = self.agent.as_mut() {
                    a.stderr.push_back(line.clone());
                    while a.stderr.len() > 20 {
                        a.stderr.pop_front();
                    }
                }
                if msg["warn"] == true
                    && let Some(t) = self.turn.as_mut()
                {
                    t.warned.push(line);
                }
            }
            "control_request" => {
                let req = &msg["request"];
                let rid = msg["request_id"].as_str().unwrap_or("").to_owned();
                if req["subtype"] == "can_use_tool" {
                    let name = req["tool_name"].as_str().unwrap_or("").to_owned();
                    let input = req["input"].clone();
                    self.permission(rid, name, input);
                } else if let Some(a) = self.agent.as_ref() {
                    a.send(json!({"type": "control_response", "response": {"subtype": "error",
                        "request_id": rid, "error": format!("meta: unsupported {}", req["subtype"].as_str().unwrap_or(""))}}));
                }
            }
            "control_response" => {
                let r = &msg["response"];
                let rid = r["request_id"].as_str().unwrap_or("").to_owned();
                let ok = r["subtype"] == "success";
                if let Some(a) = self.agent.as_ref()
                    && rid == a.init_rid
                    && ok
                {
                    settings::listed(&self.settings, &r["response"]["models"]);
                }
                let then = self.agent.as_mut().and_then(|a| a.answers.remove(&rid));
                if let Some(then) = then {
                    let usage = if ok { r["response"].clone() } else { json!({}) };
                    self.usage_said(&then, usage);
                }
            }
            _ if !in_turn || !msg["parent_tool_use_id"].is_null() => {}
            "stream_event" => {
                let ev = &msg["event"];
                let turn = self.turn.as_mut().unwrap();
                if ev["type"] == "message_start" {
                    turn.streamed = false;
                    let text = turn.text();
                    if !text.trim().is_empty() && !text.ends_with("\n\n") {
                        push_text(turn, "\n\n");
                    }
                }
                let delta = &ev["delta"];
                if ev["type"] == "content_block_delta" && delta["type"] == "text_delta" {
                    let piece = delta["text"].as_str().unwrap_or("").to_owned();
                    push_text(turn, &piece);
                    turn.streamed = true;
                    self.effect(Effect::RedrawLive);
                }
            }
            "assistant" => {
                self.context_soon();
                let content = msg["message"]["content"].as_array().cloned().unwrap_or_default();
                for c in content {
                    if c["type"] == "tool_use" {
                        self.tool_started(&c);
                    } else if c["type"] == "text"
                        && let Some(text) = c["text"].as_str().filter(|t| !t.is_empty())
                    {
                        let turn = self.turn.as_mut().unwrap();
                        if !turn.streamed {
                            push_text(turn, text);
                            self.effect(Effect::RedrawLive);
                        }
                    }
                }
            }
            "user" => {
                if let Some(("summary", detail)) = said.as_ref().map(|(w, d)| (w.as_str(), d)) {
                    let summary_due = self.turn.as_ref().is_some_and(|t| {
                        t.items.last().is_some_and(|it| it["kind"] == "compact" && it["state"] == "done" && it["summary"].is_null())
                    });
                    if summary_due {
                        self.compaction("summary", detail.clone());
                    }
                } else {
                    for c in msg["message"]["content"].as_array().cloned().unwrap_or_default() {
                        if c["type"] == "tool_result" {
                            self.tool_ended(&c);
                        }
                    }
                }
            }
            "result" => {
                let Some(turn) = self.turn.take() else { return };
                let text = turn.text().trim().to_owned();
                let is_error = msg["is_error"] == true;
                let text = if text.is_empty() && !is_error {
                    msg["result"].as_str().unwrap_or("").trim().to_owned()
                } else {
                    text
                };
                let mut error = None;
                let mut how = DoneHow::Plain;
                if is_error && !turn.stopped {
                    let errors: Vec<String> = msg["errors"]
                        .as_array()
                        .map(|e| e.iter().map(|x| x.as_str().map_or_else(|| x.to_string(), str::to_owned)).collect())
                        .unwrap_or_default();
                    let mut said = msg["result"]
                        .as_str()
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned)
                        .or_else(|| (!errors.is_empty()).then(|| errors.join("; ")))
                        .unwrap_or_else(|| say("meta.claude_error", &[]));
                    said = tail(&said, 600);
                    if overflow(&said) {
                        how = DoneHow::Outgrown;
                    } else {
                        let lower = said.to_lowercase();
                        if lower.contains("log") && lower.contains("in") {
                            said = format!("{said}\n\n{}", say("meta.login_hint", &[]));
                        }
                        error = Some(said);
                    }
                }
                self.done(turn, text, error, how);
            }
            _ => {}
        }
    }

    fn on_exit(&mut self, id: u64, code: i32) {
        if self.agent.as_ref().is_none_or(|a| a.id != id) {
            return;
        }
        let mut agent = self.agent.take().unwrap();
        agent.closed = true;
        if let Some(turn) = self.turn.take_if(|t| t.agent == id) {
            let error = (!turn.stopped).then(|| {
                let lines: Vec<String> = agent.stderr.iter().rev().take(6).rev().cloned().collect();
                let said = lines.join("\n").trim().to_owned();
                let said = if said.is_empty() {
                    say("meta.exited", &[("program", &agent.runs), ("code", &code.to_string())])
                } else {
                    said
                };
                tail(&said, 600)
            });
            let text = turn.text().trim().to_owned();
            self.done(turn, text, error, DoneHow::Plain);
        }
        self.usage = Usage::default();
        self.drop_asks(false);
        self.effect(Effect::Busy(false));
        self.effect(Effect::Redraw);
    }

    /// What a session said of its window (get_context_usage), for what it was asked.
    fn usage_said(&mut self, what: &str, usage: Value) {
        let (model, max) = match self.agent.as_ref() {
            Some(a) => (a.model.clone(), usage["maxTokens"].as_u64()),
            None => return,
        };
        if let Some(max) = max {
            self.windows.insert(model.clone(), max);
            if let Some(a) = self.agent.as_mut() {
                a.window = Some(max);
            }
        }
        match what {
            "first" => self.first(usage),
            _ => self.show_usage(&usage),
        }
    }

    /// A session's first message, sent if its window holds it (Agent.first); else not sent, and the chat's
    /// exhausted with what it would take.
    fn first(&mut self, usage: Value) {
        let Some(turn) = self.turn.as_ref() else { return };
        if turn.stopped {
            return;
        }
        let Some(agent) = self.agent.as_ref() else { return };
        let window = usage["maxTokens"].as_u64().or(agent.window).unwrap_or(u64::MAX);
        let counted = usage["totalTokens"].as_u64().unwrap_or(0);
        let carried = turn.carried;
        let body = if carried { &turn.said } else { &turn.brought };
        let need = (if counted > 0 { counted } else if carried { agent.overhead } else { 0 })
            + text::weight(body).div_ceil(super::CHARS_PER_TOKEN) as u64;
        if counted > window || need > window {
            let small = counted > window;
            let model = agent.model.clone();
            let turn = self.turn.take().unwrap();
            self.unsent(&turn);
            self.too_small = small.then_some(model);
            self.usage.used = Some(need);
            self.usage.max = Some(window);
            self.done(turn, String::new(), None, DoneHow::Need);
            return;
        }
        let said = turn.said.clone();
        let agent = self.agent.as_mut().unwrap();
        agent.fresh = false;
        agent.user(&said);
    }

    fn show_usage(&mut self, usage: &Value) {
        if usage["maxTokens"].as_u64().is_some() || usage["showWithoutLimit"] == true {
            self.usage.used = Some(usage["totalTokens"].as_u64().unwrap_or(0));
            self.usage.max = usage["maxTokens"].as_u64();
            self.usage.categories = usage["categories"].as_array().cloned().unwrap_or_default();
        }
        self.effect(Effect::RedrawLive);
    }

    /// The context shown asked for again (after each step of a turn).
    pub fn context_soon(&mut self) {
        if let Some(a) = self.agent.as_mut()
            && !a.fresh
            && !a.closed
            && !a.answers.values().any(|w| w == "show")
        {
            a.ask_usage("show");
        }
    }

    /// A message that wasn't sent (more than its session's window holds): out of the conversation, its text back in
    /// the box, and what Meta was to be told with it kept for the next.
    fn unsent(&mut self, turn: &Turn) {
        if let Some(at) = self.store.messages.iter().rposition(|m| *m == turn.msg) {
            self.store.messages.remove(at);
            self.effect(Effect::SetBox(turn.msg["text"].as_str().unwrap_or("").to_owned()));
        }
        let mut told: Vec<String> = turn.told.iter().filter(|t| !self.store.told.contains(t)).cloned().collect();
        told.append(&mut self.store.told);
        self.store.told = told;
    }

    fn compaction(&mut self, what: &str, detail: Value) {
        let Some(turn) = self.turn.as_mut() else { return };
        let last_compact = turn.items.last().is_some_and(|it| {
            it["kind"] == "compact" && (it["state"] == "running" || what == "summary")
        });
        if what == "succeeded" || what == "ended" && !last_compact {
            return;
        }
        if what == "ended" {
            turn.items.pop();
        } else if what == "summary" {
            if let Some(it) = turn.items.last_mut() {
                it["summary"] = detail;
            }
        } else {
            if !last_compact {
                turn.items.push(json!({"kind": "compact", "state": "running"}));
            }
            let it = turn.items.last_mut().unwrap();
            it["state"] = json!(what);
            if !detail.is_null() {
                let key = match what {
                    "running" => "written",
                    "done" => "meta",
                    _ => "error",
                };
                it[key] = detail;
            }
        }
        self.effect(Effect::RedrawLive);
    }

    fn tool_started(&mut self, c: &Value) {
        let Some(turn) = self.turn.as_mut() else { return };
        let name = c["name"].as_str().unwrap_or("").to_owned();
        let input = if c["input"].is_null() { json!({}) } else { c["input"].clone() };
        let base = |n: &str| n.strip_prefix("mcp__meta__").unwrap_or(n).to_owned();
        let made = turn.items.iter_mut().find(|it| {
            it["kind"] == "tool" && it["id"].is_null() && it["input"] == input && base(it["name"].as_str().unwrap_or("")) == base(&name)
        });
        if let Some(made) = made {
            made["id"] = c["id"].clone();
            made["name"] = json!(name);
        } else {
            turn.items.push(json!({"kind": "tool", "id": c["id"], "name": name, "input": input, "state": "running",
                "actions": [], "shown": []}));
        }
        self.effect(Effect::RedrawLive);
    }

    fn tool_ended(&mut self, c: &Value) {
        let Some(turn) = self.turn.as_mut() else { return };
        let Some(item) = turn.items.iter_mut().find(|it| it["kind"] == "tool" && it["id"] == c["tool_use_id"]) else {
            return;
        };
        let content = &c["content"];
        let text = match content {
            Value::String(s) => s.clone(),
            Value::Array(blocks) => blocks
                .iter()
                .filter(|b| b["type"] == "text")
                .filter_map(|b| b["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            _ => String::new(),
        };
        item["result"] = json!(text::trimmed(&text, 4000, None));
        item["state"] = json!(if c["is_error"] == true { "error" } else { "done" });
        self.context_soon();
        self.effect(Effect::RedrawLive);
    }

    // ---------------------------------------------------------------- asks

    fn permission(&mut self, rid: String, name: String, input: Value) {
        let Some(agent) = self.agent.as_ref() else { return };
        match agent::permission(agent, &name, &input) {
            Permission::Allow => agent.respond(&rid, json!({"behavior": "allow", "updatedInput": input})),
            Permission::Deny(why) => agent.respond(&rid, json!({"behavior": "deny", "message": why})),
            Permission::Ask => {
                let (text, code) = ask_text(&name, &input, agent);
                let id = agent.id;
                self.ask(text, say("common.allow", &[]), code, AskKind::Permission { agent: id, rid, name, input });
            }
        }
    }

    fn ask(&mut self, text: String, yes: String, code: Option<String>, kind: AskKind) {
        let id = self.next_id;
        self.next_id += 1;
        if !self.window.in_sight {
            self.effect(Effect::Notify(text.clone()));
        }
        self.asks.push(Ask { id, text, code, yes, kind });
        self.effect(Effect::RedrawLive);
    }

    /// A question at the conversation's end answered (Deny: allow false).
    pub fn answer(&mut self, ask: u64, allow: bool) {
        let Some(at) = self.asks.iter().position(|a| a.id == ask) else { return };
        let ask = self.asks.remove(at);
        match ask.kind {
            AskKind::Confirm(reply) => {
                let _ = reply.send(allow);
            }
            AskKind::Permission { agent, rid, name, input } => {
                if let Some(a) = self.agent.as_mut().filter(|a| a.id == agent && !a.closed) {
                    if allow {
                        if super::READ_TOOLS.contains(&name.as_str())
                            && let Some(path) = input["file_path"].as_str().or(input["path"].as_str())
                        {
                            a.allow(path);
                        }
                        a.respond(&rid, json!({"behavior": "allow", "updatedInput": input}));
                    } else {
                        a.respond(&rid, json!({"behavior": "deny", "message": format!("The user didn't let you {name} that.")}));
                    }
                }
            }
        }
        self.effect(Effect::RedrawLive);
    }

    /// The asks dropped (a turn's end; deny: stopped, every one a no).
    fn drop_asks(&mut self, deny: bool) {
        let ids: Vec<u64> = self.asks.iter().map(|a| a.id).collect();
        for id in ids {
            let confirm = self.asks.iter().any(|a| a.id == id && matches!(a.kind, AskKind::Confirm(_)));
            if deny || confirm {
                self.answer(id, false);
            }
        }
        self.asks.clear();
    }

    // ---------------------------------------------------------------- tools

    fn on_call(&mut self, call: Call) {
        let agent_ok = self.agent.as_ref().is_some_and(|a| a.token == call.token && !a.closed);
        if call.tool == "_tools" {
            let st = self.settings.current();
            let tools = if !agent_ok {
                Vec::new()
            } else if settings::code_mode(&st) {
                tools::code_tools()
            } else {
                tools::all_tools()
            };
            let _ = call.reply.send(json!({"tools": tools}));
            return;
        }
        let in_turn = agent_ok && self.turn.as_ref().is_some_and(|t| Some(t.agent) == self.agent.as_ref().map(|a| a.id) && !t.stopped);
        if !in_turn {
            let _ = call.reply.send(json!({"error": "That conversation isn't open any more: nothing was done."}));
            return;
        }
        if call.tool == "run_python" {
            if call.nested {
                let _ = call.reply.send(json!({"error": "run_python's code can't run Python itself."}));
            } else {
                tools::run_python(self, call);
            }
            return;
        }
        let answer = self.run_tool(&call.tool, &call.args);
        self.answer_with(answer, call.reply);
    }

    /// One of Meta's tools, in the turn going.
    pub fn run_tool(&mut self, tool: &str, args: &Value) -> Answer {
        let at = self.item_for(tool, args);
        if let Some(turn) = self.turn.as_mut() {
            turn.at = at;
        }
        let answer = match tools::handle(self, tool, args) {
            Ok(answer) => answer,
            Err(e) => Answer::Now(json!({"error": e})),
        };
        self.effect(Effect::RedrawLive);
        answer
    }

    /// An answer given: at once, or once its slow work's done (off the main loop, then here).
    pub fn answer_with(&mut self, answer: Answer, reply: oneshot::Sender<Value>) {
        match answer {
            Answer::Now(value) => {
                let _ = reply.send(value);
            }
            Answer::Later { work, done } => {
                let id = self.next_id;
                self.next_id += 1;
                let agent = self.agent.as_ref().map_or(0, |a| a.id);
                self.pending.insert(id, Pending { reply, done, agent });
                let events = self.events.clone();
                let confirmer = Confirmer { events: events.clone() };
                std::thread::spawn(move || {
                    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&confirmer)))
                        .unwrap_or_else(|_| json!({"error": "it failed"}));
                    let _ = events.send(Event::Later { id, out });
                });
            }
        }
    }

    fn on_later(&mut self, id: u64, out: Value) {
        let Some(p) = self.pending.remove(&id) else { return };
        let out = match p.done {
            Some(done) if out.get("error").is_none() => {
                let going = self.agent.as_ref().is_some_and(|a| a.id == p.agent)
                    && self.turn.as_ref().is_some_and(|t| t.agent == p.agent && !t.stopped);
                if going { done(self, out) } else { json!({"error": "Stopped: nothing was done."}) }
            }
            _ => out,
        };
        self.effect(Effect::RedrawLive);
        let _ = p.reply.send(out);
    }

    /// The card a call of Meta's tool is on: run_python's while its code runs; else the call Claude Code made that
    /// has yet to be answered (its arguments the same, else the first), or one made for it.
    fn item_for(&mut self, tool: &str, args: &Value) -> Option<usize> {
        let turn = self.turn.as_mut()?;
        if turn.nested.is_some() {
            return turn.nested;
        }
        let waiting: Vec<usize> = turn
            .items
            .iter()
            .enumerate()
            .filter(|(_, it)| {
                it["kind"] == "tool"
                    && it["ran"] != true
                    && it["name"].as_str().unwrap_or("").strip_prefix("mcp__meta__").unwrap_or(it["name"].as_str().unwrap_or("")) == tool
                    && it["state"] == "running"
            })
            .map(|(i, _)| i)
            .collect();
        let at = waiting
            .iter()
            .copied()
            .find(|i| turn.items[*i]["input"] == *args)
            .or_else(|| waiting.first().copied());
        let at = match at {
            Some(at) => at,
            None => {
                turn.items.push(json!({"kind": "tool", "id": null, "name": tool, "input": args, "state": "running",
                    "actions": [], "shown": []}));
                turn.items.len() - 1
            }
        };
        turn.items[at]["ran"] = json!(true);
        Some(at)
    }

    /// UI under the card of the call that showed it.
    pub fn show(&mut self, spec: Value) {
        let Some(turn) = self.turn.as_mut() else { return };
        turn.shown.push(spec.clone());
        if let Some(at) = turn.at
            && let Some(item) = turn.items.get_mut(at)
        {
            if !item["shown"].is_array() {
                item["shown"] = json!([]);
            }
            item["shown"].as_array_mut().unwrap().push(spec);
        }
    }

    /// An action Meta's taken (done already): kept in the journal, under the reply it's in. A change to what the
    /// left bar lists joins the turn's change (bundle); a setting's is one of its own. Returns its id.
    pub fn act(&mut self, label: &str, kind: &str, undo: Value, redo: Value, marks: Vec<Value>) -> String {
        let bundle_id = self.turn.as_ref().and_then(|t| t.bundle.clone());
        let joined = (!marks.is_empty())
            .then(|| bundle_id.as_deref().and_then(|id| self.store.actions.iter().position(|a| a["id"] == id)))
            .flatten()
            .filter(|i| journal::done(&self.store.actions[*i]) && !journal::kept(&self.store.actions[*i]));
        let id = if let Some(i) = joined {
            let mut a = self.store.actions.remove(i);
            journal::bundle(&mut a, label, kind, undo, redo, &marks);
            let id = a["id"].as_str().unwrap_or("").to_owned();
            self.store.actions.push(a);
            id
        } else {
            let id = uuid::Uuid::new_v4().simple().to_string()[..6].to_owned();
            self.store.actions.push(json!({"id": id, "label": label, "kind": kind, "undo": undo, "redo": redo,
                "state": "done", "kept": marks.is_empty(), "marks": marks, "t": now()}));
            if !marks.is_empty()
                && let Some(t) = self.turn.as_mut()
            {
                t.bundle = Some(id.clone());
            }
            id
        };
        if let Some(turn) = self.turn.as_mut() {
            if !turn.actions.contains(&id) {
                turn.actions.push(id.clone());
            }
            if let Some(at) = turn.at
                && let Some(item) = turn.items.get_mut(at)
            {
                if !item["actions"].is_array() {
                    item["actions"] = json!([]);
                }
                let list = item["actions"].as_array_mut().unwrap();
                if !list.iter().any(|x| x == id.as_str()) {
                    list.push(json!(id));
                }
            }
        }
        self.save();
        if !marks.is_empty() {
            self.effect(Effect::MarksChanged);
        }
        id
    }

    /// An action undone (undo) or done again: a bundle's parts, the last first or in order, all or none.
    fn apply_action(&mut self, id: &str, undo: bool) -> Result<(), String> {
        let a = self.store.action(id).cloned().ok_or("that action isn't kept any more")?;
        let mut parts = journal::parts(&a);
        if undo {
            parts.reverse();
        }
        let mut done: Vec<Value> = Vec::new();
        for p in parts {
            let data = if undo { &p["undo"] } else { &p["redo"] };
            match tools::apply(self, p["kind"].as_str().unwrap_or(""), data) {
                Ok(()) => done.push(p),
                Err(e) => {
                    for p in done.iter().rev() {
                        let data = if undo { &p["redo"] } else { &p["undo"] };
                        let _ = tools::apply(self, p["kind"].as_str().unwrap_or(""), data);
                    }
                    return Err(e);
                }
            }
        }
        Ok(())
    }

    /// Actions taken back, the last first; told to Meta with the next message if the user did it. What can't be
    /// undone is left as it is, and said.
    pub fn undo_many(&mut self, ids: &[String], by_user: bool) -> Vec<String> {
        let mut failed = Vec::new();
        let order: Vec<String> = self
            .store
            .actions
            .iter()
            .filter(|a| ids.iter().any(|i| a["id"] == i.as_str()) && journal::done(a))
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .collect();
        for id in order.iter().rev() {
            let label = self.store.action(id).map(|a| a["label"].as_str().unwrap_or("").to_owned()).unwrap_or_default();
            match self.apply_action(id, true) {
                Ok(()) => {
                    if let Some(a) = self.store.action_mut(id) {
                        a["state"] = json!("undone");
                    }
                    if by_user {
                        self.store.told.push(format!("(The user undid your action {id}: {label}.)"));
                    }
                }
                Err(e) => failed.push(format!("{label}: {e}")),
            }
        }
        self.journal_changed();
        if !failed.is_empty() && by_user {
            self.effect(Effect::Toast(say("meta_actions.couldnt_undo", &[("failed", &failed.join("; "))])));
        }
        failed
    }

    /// Actions done again, in the order they were first done.
    pub fn redo_many(&mut self, ids: &[String], by_user: bool) -> Vec<String> {
        let mut failed = Vec::new();
        let order: Vec<String> = self
            .store
            .actions
            .iter()
            .filter(|a| ids.iter().any(|i| a["id"] == i.as_str()) && a["state"] == "undone")
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .collect();
        for id in order {
            let label = self.store.action(&id).map(|a| a["label"].as_str().unwrap_or("").to_owned()).unwrap_or_default();
            match self.apply_action(&id, false) {
                Ok(()) => {
                    if let Some(a) = self.store.action_mut(&id) {
                        a["state"] = json!("done");
                        let marked = !journal::marks(a).is_empty();
                        a["kept"] = json!(!marked);
                    }
                    if by_user {
                        self.store.told.push(format!("(The user redid your action {id}: {label}.)"));
                    }
                }
                Err(e) => {
                    if by_user {
                        self.effect(Effect::Toast(say("meta_actions.couldnt_redo", &[("action", &label), ("why", &e)])));
                    }
                    failed.push(e);
                }
            }
        }
        self.journal_changed();
        failed
    }

    /// Changes in the left bar kept: their marks gone (undo's still under their reply).
    pub fn keep(&mut self, ids: &[String]) {
        for a in &mut self.store.actions {
            if ids.iter().any(|i| a["id"] == i.as_str()) {
                a["kept"] = json!(true);
            }
        }
        self.journal_changed();
    }

    fn journal_changed(&mut self) {
        self.save();
        self.effect(Effect::MarksChanged);
        self.effect(Effect::Redraw);
    }

    /// The actions that marked the left bar and aren't kept.
    pub fn unkept(&self) -> Vec<String> {
        self.store
            .actions
            .iter()
            .filter(|a| journal::done(a) && !journal::kept(a))
            .filter_map(|a| a["id"].as_str().map(str::to_owned))
            .collect()
    }

    /// The marks on chat rows (by chat id) for the sidebar.
    pub fn chat_marks(&self) -> BTreeMap<String, journal::Mark> {
        journal::row_marks(&self.store.actions, "chat", &self.lit)
    }

    /// The changes bar's Keep and Undo: every unkept change at once.
    pub fn keep_all(&mut self) {
        let ids = self.unkept();
        self.keep(&ids);
    }

    pub fn undo_all(&mut self) {
        let ids = self.unkept();
        self.undo_many(&ids, true);
    }

    /// A card's actions lit in the left bar (the pointer over it) or not.
    pub fn light(&mut self, ids: &[String], on: bool) {
        let keys: Vec<String> = self
            .store
            .actions
            .iter()
            .filter(|a| ids.iter().any(|i| a["id"] == i.as_str()) && journal::done(a) && !journal::kept(a))
            .flat_map(journal::marks)
            .filter_map(|m| m[1].as_str().map(str::to_owned))
            .collect();
        self.effect(Effect::Light { keys, on });
    }

    // ---------------------------------------------------------------- a turn's end

    fn done(&mut self, turn: Turn, text: String, error: Option<String>, how: DoneHow) {
        self.stopping = None;
        self.drop_asks(false);
        self.effect(Effect::Busy(false));
        match how {
            DoneHow::Outgrown => {
                self.outgrew = true;
                if let Some(a) = self.agent.as_mut() {
                    a.ask_usage("show");
                }
            }
            DoneHow::Need => {}
            DoneHow::Plain => self.context_soon(),
        }
        let worked = turn.items.iter().any(|it| it["kind"] == "tool");
        let m = if error.is_some() || !text.trim().is_empty() || worked {
            let items: Vec<Value> = turn
                .items
                .iter()
                .map(|it| {
                    let mut it = it.clone();
                    if let Some(o) = it.as_object_mut() {
                        o.remove("ran");
                    }
                    if it["state"] == "running" {
                        it["state"] = json!("interrupted");
                    }
                    it
                })
                .collect();
            let model = self.agent.as_ref().map(|a| a.model.clone()).unwrap_or_else(|| self.model());
            let mut m = json!({"role": "meta", "text": text, "t": now(), "model": model, "items": items});
            if !turn.actions.is_empty() {
                m["actions"] = json!(turn.actions);
            }
            if !turn.warned.is_empty() {
                m["warned"] = json!(turn.warned);
            }
            if let Some(error) = &error {
                m["text"] = json!(error);
                m["error"] = json!(true);
            }
            Some(m)
        } else {
            None
        };
        if let Some(m) = m {
            self.store.messages.push(m);
            if !self.window.in_sight {
                let said = match &error {
                    Some(e) => say("meta.ended_error", &[("error", e)]),
                    None if !text.trim().is_empty() => text.trim().to_owned(),
                    None => say("meta.finished", &[]),
                };
                self.effect(Effect::Notify(said));
            }
        }
        if self.signed_in_after {
            self.signed_in_after = false;
            self.close_agent();
        }
        self.save();
        self.effect(Effect::Redraw);
    }

    // ---------------------------------------------------------------- forms

    /// A field of a form typed in (or picked).
    pub fn form_edit(&mut self, id: &str, field: &str, value: &str) {
        forms::edited(self, id, field, value);
    }

    pub fn form_submit(&mut self, id: &str) {
        forms::submit(self, id);
    }

    pub fn form_cancel(&mut self, id: &str) {
        forms::cancel(self, id);
    }

    pub fn form_pin(&mut self, id: &str, pinned: bool) {
        forms::set_pinned(self, id, pinned);
    }

    /// A form's spec as it's kept (under the reply that brought it up, or the turn going), by its id.
    pub fn form_spec_mut(&mut self, id: &str) -> Option<&mut Value> {
        let in_turn = self
            .turn
            .as_ref()
            .is_some_and(|t| t.shown.iter().any(|s| s["kind"] == "form" && s["id"] == id));
        if in_turn {
            let turn = self.turn.as_mut().unwrap();
            for it in turn.items.iter_mut() {
                if let Some(shown) = it["shown"].as_array_mut()
                    && let Some(s) = shown.iter_mut().find(|s| s["kind"] == "form" && s["id"] == id)
                {
                    return Some(s);
                }
            }
            return turn.shown.iter_mut().find(|s| s["kind"] == "form" && s["id"] == id);
        }
        for m in self.store.messages.iter_mut().rev() {
            let Some(items) = m["items"].as_array_mut() else { continue };
            for it in items.iter_mut() {
                if let Some(shown) = it["shown"].as_array_mut()
                    && let Some(s) = shown.iter_mut().find(|s| s["kind"] == "form" && s["id"] == id)
                {
                    return Some(s);
                }
            }
        }
        None
    }

    /// Something said to Meta with the next message.
    pub fn tell(&mut self, said: String) {
        self.store.told.push(said);
    }

    pub fn toast(&mut self, said: String) {
        self.effect(Effect::Toast(said));
    }

    pub fn open_chat(&mut self, item: HostItem) {
        self.effect(Effect::OpenChat(item));
    }

    pub fn push_effect(&mut self, effect: Effect) {
        self.effect(effect);
    }
}

#[derive(Clone, Copy)]
enum DoneHow {
    Plain,
    Outgrown,
    Need,
}

fn push_text(turn: &mut Turn, text: &str) {
    match turn.items.last_mut() {
        Some(last) if last["kind"] == "text" => {
            let now = format!("{}{text}", last["text"].as_str().unwrap_or(""));
            last["text"] = json!(now);
        }
        _ => turn.items.push(json!({"kind": "text", "text": text})),
    }
}

fn tail(text: &str, most: usize) -> String {
    let count = text.chars().count();
    if count <= most { text.to_owned() } else { text.chars().skip(count - most).collect() }
}

/// A turn's error that says the session's window was outgrown (meta.OVERFLOW_RE).
fn overflow(error: &str) -> bool {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r"(?i)prompt is too long|context (window|length|size)|exceed\w*[^.]{0,40}\b(context|tokens)\b|too many tokens|maximum context",
        )
        .unwrap()
    })
    .is_match(error)
}

/// What a message of claude's stream says of a compaction (chatparts.compact_said).
fn compact_said(msg: &Value) -> Option<(String, Value)> {
    if !msg["parent_tool_use_id"].is_null() {
        return None;
    }
    let kind = msg["type"].as_str()?;
    let sub = msg["subtype"].as_str().unwrap_or("");
    if kind == "system" && sub == "compact_boundary" {
        let meta = if msg["compact_metadata"].is_object() { msg["compact_metadata"].clone() } else { json!({}) };
        return Some(("done".into(), meta));
    }
    if kind == "system" && sub == "status" && msg["status"] == "compacting" {
        return Some(("running".into(), msg["compact_output_chars"].clone()));
    }
    if kind == "system" && sub == "status" && msg.get("status").is_some_and(Value::is_null) {
        return match msg["compact_result"].as_str() {
            Some("failed") => Some(("failed".into(), msg["compact_error"].clone())),
            Some("success") => Some(("succeeded".into(), Value::Null)),
            _ if msg.get("permissionMode").is_some() => None,
            _ => Some(("ended".into(), Value::Null)),
        };
    }
    let content = &msg["message"]["content"];
    if kind == "user" && msg["isSynthetic"] == true && msg["isReplay"] != true && content.is_string() {
        return Some(("summary".into(), content.clone()));
    }
    None
}

/// What a permission card asks (MetaCards.ask_permission): its text and the code under it.
fn ask_text(name: &str, input: &Value, agent: &Agent) -> (String, Option<String>) {
    let get = |k: &str| input[k].as_str().unwrap_or("").to_owned();
    let (mut text, code) = match name {
        "Bash" => {
            let why = get("description");
            let why = why.trim().trim_end_matches('.');
            let text = if why.is_empty() {
                say("meta_asks.run", &[])
            } else {
                let mut chars = why.chars();
                let lowered: String = chars.next().map(|c| c.to_lowercase().chain(chars).collect()).unwrap_or_default();
                say("meta_asks.run_why", &[("why", &lowered)])
            };
            (text, Some(text::trimmed(&get("command"), 600, None)))
        }
        n if EDIT_TOOLS.contains(&n) => {
            let path = text::tilde(&get("file_path"));
            let text = if n == "Edit" {
                say("meta_asks.edit", &[("path", &path)])
            } else {
                say("meta_asks.write", &[("path", &path)])
            };
            let code = if n == "Write" {
                text::trimmed(&get("content"), 600, None)
            } else {
                let lines: Vec<String> = get("old_string")
                    .lines()
                    .map(|l| format!("- {l}"))
                    .chain(get("new_string").lines().map(|l| format!("+ {l}")))
                    .collect();
                text::trimmed(&lines.join("\n"), 600, None)
            };
            (text, Some(code))
        }
        "WebFetch" => (say("meta_asks.fetch", &[("url", &get("url"))]), None),
        "WebSearch" => (say("meta_asks.search_web", &[("query", &get("query"))]), None),
        _ => {
            let raw = ["file_path", "path", "pattern", "glob"]
                .iter()
                .map(|k| get(k))
                .find(|v| !v.is_empty())
                .unwrap_or_default();
            let path = text::tilde(&raw);
            let text = match name {
                "Read" => say("meta_asks.read", &[("path", &path)]),
                "Grep" => say("meta_asks.grep", &[("path", &path)]),
                "Glob" => say("meta_asks.glob", &[("path", &path)]),
                other => say("meta_asks.other", &[("tool", other), ("path", &path)]),
            };
            (text, None)
        }
    };
    if super::COMMAND_TOOLS.contains(&name) && agent.started_mode.as_deref().is_some_and(|m| m != "auto") {
        let note = say("meta_settings.no_auto", &[("model", &agent.model)]);
        text = say("meta_asks.each_asked", &[("note", &note), ("question", &text)]);
    }
    (text, code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compaction_said() {
        assert_eq!(compact_said(&json!({"type": "system", "subtype": "compact_boundary"})).unwrap().0, "done");
        assert!(overflow("Prompt is too long"));
        assert!(!overflow("rate limited"));
    }
}
