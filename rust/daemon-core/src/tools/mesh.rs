//! The mesh's tools, for a Bot's agent and Meta's: through the chat's host process it reaches every member of the
//! mesh, as a head does, so its agent can see the hosts and their models, start a session on any of them, read and
//! write to the other chats there, run its tasks and call a host's wire operations. Each is called by the agent as
//! mcp__mesh__<tool>.

use std::{
    cell::RefCell,
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{
    Integer, Message, constants,
    starting::{self, Came, Next, Starting},
    types as wire,
};
use regex::Regex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Map, Value};

use super::{
    Error, args,
    client::{self, Channel, From, Line, Where},
    mcp::{self, Cancel, Content, ToolResult},
};
use crate::state::{now, number};

pub(crate) const NAME: &str = "mesh";
const WAIT_S: f64 = 600.0;
pub(crate) const WAIT_MAX_S: f64 = 3600.0;
const NOTIFY_S: f64 = 86400.0;
/// How long the answer of a chat whose subscription is out is waited for: past any limit's reset, and a while disabled.
const WAITING_S: f64 = 30.0 * 86400.0;
const TEXT_MAX: usize = 20000;
const BACK_S: f64 = 120.0;
const AGAIN_S: f64 = 2.0;
const SEARCH_LIMIT: i64 = 20;
const SEARCH_MAX: i64 = 200;
const OWN_FIELDS: [&str; 5] = ["op", "req", "as", "as_meta", "as_agent"];
const TOOLS: &str = super::lists::MESH;
const TASK_DOCS: &str = include_str!("../../../../site/docs/tasks.md");
const RUN_HEAD: &str = "## The run: `baudetask`";
/// The request numbers a tool's own requests carry: what it asks (1), and what it says to a chat (2).
const ASKED: i64 = 1;
const SAID: i64 = 2;
/// The fields of a task set_task gives the host: those it's given, the rest kept as they were.
const TASK_FIELDS: [&str; 12] = [
    "name",
    "runtime",
    "script",
    "form",
    "triggers",
    "variables",
    "bindings",
    "notify_failure",
    "notify_exit",
    "timeout_s",
    "paused",
    "stop_on",
];

thread_local! {
    /// The tool call this thread runs: its cancellation (a request's channel shut once it's set).
    pub(crate) static CALL: RefCell<Option<Cancel>> = const { RefCell::new(None) };
}

type R<T> = Result<T, Error>;

fn secs(s: f64) -> Duration {
    Duration::from_secs_f64(s.max(0.0))
}

/// The chat's reach into the mesh, through its host process.
#[derive(Clone)]
pub(crate) struct Mesh {
    pub from: From,
    pub local: Where,
    relay: Option<PathBuf>,
}

/// The Bot this agent's chat is of, as its host said as it started it (BAUDE_BOT_OF: {id, name, host}).
pub(crate) fn bot_lineage() -> Option<wire::StartBotOf> {
    serde_json::from_str(&std::env::var("BAUDE_BOT_OF").unwrap_or_default()).ok()
}

/// Text cut to TEXT_MAX characters, with how many more there were.
pub(crate) fn cut(parts: &[&str]) -> String {
    let text = parts
        .iter()
        .filter(|p| !p.is_empty())
        .copied()
        .collect::<Vec<_>>()
        .join("\n");
    let n = text.chars().count();
    if n <= TEXT_MAX {
        return text;
    }
    format!(
        "{}\n(… {} more characters)",
        text.chars().take(TEXT_MAX).collect::<String>(),
        n - TEXT_MAX
    )
}

pub(crate) use crate::state::tag;

/// An agent-protocol message (one of the wire's objects of any JSON: the agent's own, passed on) read as the fields a
/// tool reads of it.
fn read_as<T: DeserializeOwned + Default>(m: &BTreeMap<String, Value>) -> T {
    serde_json::to_value(m)
        .ok()
        .and_then(|v| T::deserialize(v).ok())
        .unwrap_or_default()
}

/// A struct as one of the wire's objects of any JSON (an agent-protocol message, as the wire passes them on).
fn object_of<T: Serialize>(t: &T) -> BTreeMap<String, Value> {
    serde_json::to_value(t)
        .ok()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

/// What a user says to a chat, as the agent protocol has it.
#[derive(Serialize)]
struct UserSaid<'a> {
    r#type: &'static str,
    message: UserMessage<'a>,
}

#[derive(Serialize)]
struct UserMessage<'a> {
    role: &'static str,
    content: [TextBlock<'a>; 1],
}

#[derive(Serialize)]
struct TextBlock<'a> {
    r#type: &'static str,
    text: &'a str,
}

/// The input that says text to a session, from this chat (as), Meta (as_meta) or an agent outside the apps.
fn said_to(session: &str, text: &str, from: &From) -> wire::Input {
    wire::Input {
        session: session.to_owned(),
        req: Some(Some(SAID.into())),
        r#as: from.me.clone().filter(|m| !m.is_empty()),
        as_meta: from.meta.then_some(true),
        as_agent: from
            .agent
            .clone()
            .filter(|_| from.me.is_none() && !from.meta),
        msg: Some(object_of(&UserSaid {
            r#type: "user",
            message: UserMessage {
                role: "user",
                content: [TextBlock {
                    r#type: "text",
                    text,
                }],
            },
        })),
        ..Default::default()
    }
}

/// An agent-protocol message as the tools read it: a transcript's record, a claude event's msg, an ask.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AgentMsg {
    #[serde(rename = "type", deserialize_with = "args::text")]
    kind: Option<String>,
    #[serde(deserialize_with = "args::lenient")]
    message: AgentMessage,
    /// A result's text (a string, any other: none).
    #[serde(deserialize_with = "args::string")]
    result: Option<String>,
    #[serde(deserialize_with = "args::truthy")]
    is_error: bool,
    /// A control_request's request.
    #[serde(deserialize_with = "args::lenient")]
    request: ControlAsk,
    /// Claude Code's own rows kept as the user's (a caveat, a reminder) or beside a turn (an image's scaling note):
    /// nobody said them.
    #[serde(rename = "isMeta", deserialize_with = "args::truthy")]
    is_meta: bool,
    #[serde(rename = "turnCompanion", deserialize_with = "args::truthy")]
    turn_companion: bool,
    /// The summary claude wrote as it compacted: in its user's place, not theirs.
    #[serde(rename = "isCompactSummary", deserialize_with = "args::truthy")]
    is_compact_summary: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AgentMessage {
    #[serde(deserialize_with = "args::lenient")]
    content: Said,
}

/// A message's content: its text, or its blocks (those that are objects).
#[derive(Default, Deserialize)]
#[serde(untagged)]
enum Said {
    Text(String),
    Blocks(#[serde(deserialize_with = "args::each")] Vec<Block>),
    #[default]
    #[serde(skip)]
    Nothing,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Block {
    #[serde(rename = "type", deserialize_with = "args::text")]
    kind: Option<String>,
    #[serde(deserialize_with = "args::text")]
    text: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ControlAsk {
    #[serde(deserialize_with = "args::text")]
    subtype: Option<String>,
    #[serde(deserialize_with = "args::said")]
    tool_name: String,
}

impl AgentMsg {
    fn is(&self, kind: &str) -> bool {
        self.kind.as_deref() == Some(kind)
    }

    /// The tool a permission (or question) asks its user for, if it's one.
    fn asked_tool(&self) -> Option<String> {
        (self.is("control_request") && self.request.subtype.as_deref() == Some("can_use_tool"))
            .then(|| self.request.tool_name.clone())
    }

    /// Its text blocks' text, in order.
    fn texts(&self) -> Vec<String> {
        match &self.message.content {
            Said::Blocks(blocks) => blocks
                .iter()
                .filter(|b| b.kind.as_deref() == Some("text"))
                .filter_map(|b| b.text.clone())
                .filter(|t| !baude_wire::is_image_scale_note(t))
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// The tool a permission (or question) among an attach's asks asks its user for.
fn asked_tool(asks: &[AgentMsg]) -> Option<String> {
    asks.iter().find_map(AgentMsg::asked_tool)
}

/// A transcript record as a chat's reader takes it: (who, text, a tool's call or result is in it).
fn said_of(rec: &AgentMsg) -> Option<(String, String, bool)> {
    let who = rec
        .kind
        .as_deref()
        .filter(|t| matches!(*t, "user" | "assistant"))?;
    if rec.is_meta || rec.turn_companion || rec.is_compact_summary {
        return None;
    }
    let (text, tool) = match &rec.message.content {
        Said::Text(s) if baude_wire::is_image_scale_note(s) => (String::new(), false),
        Said::Text(s) => (s.clone(), false),
        Said::Blocks(blocks) => (
            rec.texts().join("\n"),
            blocks
                .iter()
                .any(|b| matches!(b.kind.as_deref(), Some("tool_use" | "tool_result"))),
        ),
        Said::Nothing => (String::new(), false),
    };
    Some((who.to_owned(), text, tool))
}

/// A message's text without the sender tag said_by put at its head.
fn unsaid(text: &str) -> &str {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r#"^<baude-sender((?: [a-z_]+="[^"<>]*")*)>[^<]*</baude-sender>(?:\n\n|\n|$)"#)
            .unwrap()
    });
    match re.find(text) {
        Some(m) => &text[m.end()..],
        None => text,
    }
}

/// (id, name) of each member, link and gone member a host knows of.
fn known(view: &wire::MeshView) -> Vec<(Option<&str>, Option<&str>)> {
    let members = view
        .members
        .iter()
        .flatten()
        .map(|m| (Some(m.id.as_str()), m.name.as_deref()));
    let gone = view
        .gone
        .iter()
        .flatten()
        .map(|g| (g.id.as_deref(), g.name.as_deref()));
    let links = view.links.iter().flatten().map(|l| {
        (
            l.id.as_ref().and_then(Option::as_deref),
            l.name.as_ref().and_then(Option::as_deref),
        )
    });
    members.chain(gone).chain(links).collect()
}

/// The models a host runs, by the value each is picked by.
fn models_of(info: &wire::Info) -> Vec<String> {
    info.models.iter().flatten().map(|m| m.value.clone()).filter(|v| !v.is_empty()).collect()
}

/// A host: its id, its name, where it is.
pub(crate) type Place = (Option<String>, Option<String>, Where);

/// A host as hosts lists it.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct HostListed {
    pub id: Option<String>,
    pub name: Option<String>,
    pub here: bool,
    pub reachable: bool,
    pub models: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// The host a reply's from: {host, host_name}.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct HostNamed {
    pub host: Option<String>,
    pub host_name: Option<String>,
}

/// A host's subscriptions as subscriptions lists them (or why they couldn't be read).
#[derive(Clone, Debug, Serialize)]
struct HostSubscriptions {
    host: Option<String>,
    host_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    subscriptions: Option<Vec<Subscription>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct Subscription {
    id: String,
    provider: String,
    name: String,
    kind: String,
    default: bool,
    disabled: bool,
    models: Vec<String>,
    usage: Vec<Usage>,
}

#[derive(Clone, Debug, Serialize)]
struct Usage {
    window: String,
    percent: serde_json::Number,
    #[serde(skip_serializing_if = "Option::is_none")]
    resets: Option<serde_json::Number>,
    read: serde_json::Number,
}

/// What a chat said when it was asked or started: its answer, or how far it got and what stopped it.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct Answered {
    session: String,
    /// A wait taken up again as the host started whose chat has had a later turn since the one waited on: its
    /// answer's long been there, and isn't sent (waits.rs).
    #[serde(skip)]
    superseded: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    host: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sent: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<Option<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    lost: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    asking: Option<String>,
    /// Its subscription's out: the message is in its queue till that's back, and why.
    #[serde(skip_serializing_if = "Option::is_none")]
    waiting: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    still_working: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exited: Option<Option<Integer>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    said_so_far: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    interrupted: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<Failed>,
    #[serde(skip_serializing_if = "Option::is_none")]
    notify: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    host_name: Option<Option<String>>,
}

/// What the host's own follower of a wait (waits.rs) is given: what the chat's told, how the turn ended (None: it hasn't,
/// it's asking), whether it's waiting on its user (said once, then followed on), and the host it's on.
pub(crate) struct Followed {
    pub text: String,
    pub over: Option<wire::StoredSenderOver>,
    pub asking: bool,
    pub host: Option<String>,
    pub host_name: Option<String>,
    /// Taken up again as the host started, its chat had a later turn since: not to be sent.
    pub superseded: bool,
    /// It ran out, or its chat's turn ended saying nothing: nothing to tell a chat that didn't wait on it (a notify
    /// wait's), whose agent would be woken only to read that (BaudeInternal, 2026-12-17: 93 "The wait ran out." kept
    /// for the orchestrator).
    pub quiet: bool,
}

impl Mesh {
    /// A wait (waits_on's) followed to its end, as the call that made it would have: till the
    /// chat's turn is over, or (asks) a permission or question it waits on its user for.
    pub(crate) fn follow(
        &self, w: &crate::meta::WaitOn, asks: bool, resumed: bool, replaced: bool,
        watch: Arc<crate::waits::Subscription>,
    ) -> Followed {
        let place = match self.where_(w.host.as_deref()) {
            Ok(place) => place,
            Err(e) => {
                return Followed {
                    text: e.text,
                    over: Some(wire::StoredSenderOver::Failed),
                    asking: false,
                    host: w.host.clone(),
                    host_name: None,
                    superseded: false,
                    quiet: false,
                };
            }
        };
        let named = self.named(&place);
        let left = w.until - now();
        let (host, host_name) = (named.host.clone(), named.host_name.clone());
        if left <= 0.0 {
            return Followed {
                text: crate::wording::say("held_answer.expired", &[]),
                over: None,
                asking: false,
                host,
                host_name,
                superseded: false,
                quiet: true,
            };
        }
        let kind = match w.kind {
            crate::meta::WaitKind::Chat => wire::WaitTargetKind::Chat,
            crate::meta::WaitKind::Subagent => wire::WaitTargetKind::Subagent,
        };
        let got = self
            .answer(
                None,
                &place,
                &w.session,
                true,
                left,
                Answer {
                    text: w.text.clone(),
                    kind,
                    offset: w.offset.max(0) as u64,
                    end: Some(Instant::now() + secs(left)),
                    title: w.title.clone(),
                    asks,
                    skip_first: w.skip.map(i64::from),
                    // The host already owns this registration, including
                    // a synchronous wait resumed after a restart.
                    recover_finished: replaced || (resumed && !w.notify),
                    watch: Some(watch),
                    resumed,
                    ..Default::default()
                },
            )
            .unwrap_or_else(|e| Answered { error: Some(Failed::Said(e.text)), ..Answered::of(&w.session) });
        Followed {
            text: got.shown(),
            over: got.over(),
            asking: got.asking.is_some(),
            host,
            host_name,
            superseded: got.superseded,
            quiet: got.quiet(),
        }
    }
}

impl Answered {
    /// What a chat's told of it: the answer (an error's said so), the permission or question it waits on, or what
    /// became of it in a line.
    pub(crate) fn shown(&self) -> String {
        use crate::wording::say;
        if let Some(tool) = &self.asking {
            return if tool == "AskUserQuestion" {
                say("held_answer.question", &[])
            } else {
                crate::wording::say_with("held_answer.permission", &[("tool", tool.as_str().into())])
            };
        }
        if let Some(waiting) = &self.waiting {
            return waiting.clone();
        }
        if let Some(answer) = self.answer.clone().flatten().filter(|a| !a.trim().is_empty()) {
            return if matches!(self.error, Some(Failed::Ended(true))) {
                crate::wording::say_with("held_answer.error", &[("answer", answer.as_str().into())])
            } else {
                answer
            };
        }
        if self.interrupted.is_some() {
            return say("held_answer.interrupted", &[]);
        }
        if self.still_working == Some(true) {
            return say("held_answer.still_working", &[]);
        }
        if let Some(exited) = &self.exited {
            return match exited.as_ref().and_then(Integer::as_i64) {
                Some(code) => crate::wording::say_with("held_answer.exited", &[("code", code.into())]),
                None => say("held_answer.exited_plain", &[]),
            };
        }
        if let Some(Failed::Said(why)) = &self.error
            && !why.trim().is_empty()
        {
            return why.clone();
        }
        if self.lost == Some(true) {
            return say("held_answer.lost", &[]);
        }
        say("held_answer.nothing", &[])
    }

    /// Whether it says nothing a waiter needs told: no answer, no ask, no failure; it ran out still working, or the
    /// turn ended saying nothing.
    pub(crate) fn quiet(&self) -> bool {
        self.asking.is_none()
            && self.waiting.is_none()
            && self.answer.clone().flatten().is_none_or(|a| a.trim().is_empty())
            && self.interrupted.is_none()
            && self.exited.is_none()
            && self.lost != Some(true)
            && !matches!(&self.error, Some(Failed::Said(why)) if !why.trim().is_empty())
            && !matches!(self.error, Some(Failed::Ended(true)))
    }

    /// How the turn it says ended, or None if it hasn't.
    pub(crate) fn over(&self) -> Option<wire::StoredSenderOver> {
        use wire::StoredSenderOver as Over;
        if matches!(self.answer, Some(Some(_))) {
            return Some(if matches!(self.error, Some(Failed::Ended(true))) { Over::Failed } else { Over::Finished });
        }
        if self.interrupted.is_some() {
            return Some(Over::Stopped);
        }
        if self.exited.is_some() || self.lost == Some(true) || matches!(self.error, Some(Failed::Said(_))) {
            return Some(Over::Failed);
        }
        None
    }
}

/// An answer's error: whether the turn ended in one, or what kept the answer from being read.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
enum Failed {
    Ended(bool),
    Said(String),
}

impl Answered {
    fn of(session: &str) -> Self {
        Answered {
            session: session.to_owned(),
            ..Default::default()
        }
    }

    fn answer(session: &str, answer: &str, error: bool) -> Self {
        Answered {
            answer: Some(Some(cut(&[answer]))),
            error: Some(Failed::Ended(error)),
            ..Answered::of(session)
        }
    }

    /// No answer yet: what was said so far.
    fn so_far(session: &str, said: String) -> Self {
        Answered {
            answer: Some(None),
            said_so_far: Some(said),
            ..Answered::of(session)
        }
    }

    /// As from the host named.
    fn on(self, named: &HostNamed) -> Self {
        Answered {
            host: Some(named.host.clone()),
            host_name: Some(named.host_name.clone()),
            ..self
        }
    }
}

/// A tool's answer as its agent reads it: its JSON (or its text), then the pictures it shows.
pub(crate) struct Told {
    text: String,
    pictures: Vec<wire::InboxPictureData>,
}

impl Told {
    pub fn json<T: Serialize>(t: &T) -> Self {
        Told {
            text: serde_json::to_string_pretty(t).unwrap_or_default(),
            pictures: Vec::new(),
        }
    }

    pub fn text(text: impl Into<String>) -> Self {
        Told {
            text: text.into(),
            pictures: Vec::new(),
        }
    }

    /// As MCP content: its text, then its pictures.
    pub fn content(self) -> ToolResult {
        let mut content = vec![Content::text(self.text)];
        content.extend(self.pictures.into_iter().map(|p| {
            let mime = p.mime.flatten().filter(|m| !m.is_empty());
            Content::image(p.data.unwrap_or_default(), mime.unwrap_or_else(|| "image/png".into()))
        }));
        ToolResult::of(content, false)
    }
}

/// A tool's arguments that name a host (and a Bot's session, for a Bot's tools).
#[derive(Default, Deserialize)]
#[serde(default)]
struct OnHost {
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::text")]
    session: Option<String>,
}

/// access's arguments.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AccessArgs {
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::text")]
    chat: Option<String>,
    #[serde(deserialize_with = "args::text")]
    who: Option<String>,
    #[serde(deserialize_with = "args::text")]
    level: Option<String>,
    #[serde(deserialize_with = "args::text")]
    share: Option<String>,
    only: Option<bool>,
}

impl Mesh {
    pub fn new(
        me: Option<String>,
        socket: Option<PathBuf>,
        meta: bool,
        agent: Option<String>,
    ) -> Self {
        let mut socket = socket;
        if socket.is_none() && me.is_none() && std::env::var_os("BAUDE_TASK_RUN").is_some() {
            socket = std::env::var("BAUDE_SOCKET")
                .ok()
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
        }
        Mesh {
            from: From { me, meta, agent },
            local: Where::Local(socket.clone()),
            relay: socket,
        }
    }

    fn me(&self) -> Option<&str> {
        self.from.me.as_deref()
    }

    fn mesh(&self, host: &str) -> Where {
        Where::Mesh(host.to_owned(), self.relay.clone())
    }

    pub fn channel(&self, place: &Where) -> R<(Channel, wire::Info)> {
        client::reach(place, secs(10.0), &self.from)
    }

    pub fn here(&self) -> R<wire::Info> {
        let (ch, info) = self.channel(&self.local)?;
        ch.close();
        Ok(info)
    }

    pub fn hosts(&self) -> R<Vec<HostListed>> {
        let here = self.here()?;
        let view = here.mesh.clone().unwrap_or_default();
        let mut out = vec![HostListed {
            id: Some(here.id.clone()),
            name: here.name.clone(),
            here: true,
            reachable: true,
            models: models_of(&here),
            error: None,
        }];
        let found: Vec<Arc<Mutex<HostListed>>> = view
            .members
            .iter()
            .flatten()
            .map(|m| {
                Arc::new(Mutex::new(HostListed {
                    id: Some(m.id.clone()),
                    name: m.name.clone(),
                    here: false,
                    reachable: false,
                    models: Vec::new(),
                    error: None,
                }))
            })
            .collect();
        let threads: Vec<_> = found
            .iter()
            .filter(|e| {
                e.lock()
                    .unwrap()
                    .id
                    .as_deref()
                    .is_some_and(|id| !id.is_empty())
            })
            .map(|entry| {
                let (entry, mesh) = (entry.clone(), self.clone());
                std::thread::spawn(move || {
                    let id = entry.lock().unwrap().id.clone().unwrap_or_default();
                    match mesh.channel(&mesh.mesh(&id)) {
                        Ok((ch, info)) => {
                            ch.close();
                            let mut e = entry.lock().unwrap();
                            e.reachable = true;
                            e.models = models_of(&info);
                        }
                        Err(err) => entry.lock().unwrap().error = Some(err.text),
                    }
                })
            })
            .collect();
        let end = Instant::now() + secs(30.0);
        for t in threads {
            while !t.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        out.extend(found.iter().map(|e| e.lock().unwrap().clone()));
        out.extend(view.gone.iter().flatten().map(|g| HostListed {
            id: g.id.clone(),
            name: g.name.clone(),
            here: false,
            reachable: false,
            models: Vec::new(),
            error: Some("out of reach now (restarting, say)".into()),
        }));
        Ok(out)
    }

    /// Who may do what, or what a change would do (access_explain): said by the host from the rules it enforces.
    fn access(&self, a: &AccessArgs) -> R<wire::AccessExplained> {
        let place = self.where_(a.host.as_deref())?;
        let session = a.chat.clone().map(Some);
        let ask = |who: Option<String>, set: Option<wire::AccessTry>| -> R<wire::AccessExplained> {
            let ask = wire::AccessExplain { session: session.clone(), who: who.map(Some), set, ..Default::default() };
            self.request_as(&place, ask, 30.0)
        };
        let everybody = ask(None, None)?;
        // (by name, as a person says it: one of those the host just listed)
        let who = match a.who.as_deref().filter(|w| !w.is_empty()) {
            None => None,
            Some(who) if who == "operators" || who.contains(':') => Some(who.to_owned()),
            Some(who) => {
                let named: Vec<&wire::AccessWho> = everybody.people.iter().filter(|p| p.name.eq_ignore_ascii_case(who)).collect();
                match named[..] {
                    [one] => Some(one.who.clone()),
                    [] => return Err(Error::value(format!("nobody known there is called {who:?}"))),
                    _ => return Err(Error::value(format!("more than one is called {who:?}: give operator:<id> or machine:<id>"))),
                }
            }
        };
        let tries = a.level.is_some() || a.share.is_some() || a.only.is_some();
        if !tries {
            return if who.is_none() { Ok(everybody) } else { ask(who, None) };
        }
        fn word<T: DeserializeOwned>(given: &str) -> R<T> {
            crate::access::of_text(given).ok_or_else(|| Error::value(format!("no level {given:?}")))
        }
        let share = |given: &str| if given == "none" { Ok(None) } else { word(given).map(Some) };
        let set = wire::AccessTry {
            session: session.clone(),
            who,
            level: a.level.as_deref().map(word).transpose()?,
            share: a.share.as_deref().map(share).transpose()?,
            only: a.only,
        };
        ask(None, Some(set))
    }

    fn subscriptions(&self, a: &OnHost) -> R<Vec<HostSubscriptions>> {
        let places = self.places(a.host.as_deref())?;
        let out: Vec<Arc<Mutex<HostSubscriptions>>> = places
            .iter()
            .map(|(i, n, _)| {
                Arc::new(Mutex::new(HostSubscriptions {
                    host: i.clone(),
                    host_name: n.clone(),
                    subscriptions: None,
                    error: None,
                }))
            })
            .collect();
        let threads: Vec<_> = out
            .iter()
            .zip(places.iter())
            .map(|(entry, (_, _, place))| {
                let (entry, mesh, place) = (entry.clone(), self.clone(), place.clone());
                std::thread::spawn(move || {
                    let got = (|| -> R<(wire::Info, Vec<Subscription>)> {
                        let (ch, info) = mesh.channel(&place)?;
                        ch.close();
                        let accounts: wire::AccountsReply = mesh.request_as(
                            &place,
                            wire::Accounts {
                                what: wire::AccountsWhat::List,
                                ..Default::default()
                            },
                            30.0,
                        )?;
                        let listed = subscriptions_of(&info, &accounts)?;
                        Ok((info, listed))
                    })();
                    let mut e = entry.lock().unwrap();
                    match got {
                        Ok((info, listed)) => {
                            e.host = Some(info.id);
                            e.host_name = info.name;
                            e.subscriptions = Some(listed);
                        }
                        Err(err) => e.error = Some(err.text),
                    }
                })
            })
            .collect();
        let end = Instant::now() + secs(30.0);
        for t in threads {
            while !t.is_finished() && Instant::now() < end {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
        Ok(out.iter().map(|e| e.lock().unwrap().clone()).collect())
    }

    /// [(its id, its name, where it is)] for a host, or for every reachable one, this one first.
    pub fn places(&self, host: Option<&str>) -> R<Vec<Place>> {
        if let Some(host) = host.filter(|h| !h.is_empty()) {
            let place = self.where_(Some(host))?;
            return Ok(vec![(
                place.host().map(str::to_owned),
                Some(host.to_owned()),
                place,
            )]);
        }
        let listed = self.hosts()?;
        let here = listed.iter().find(|h| h.here);
        let mut out = vec![(
            here.and_then(|h| h.id.clone()),
            here.and_then(|h| h.name.clone()),
            self.local.clone(),
        )];
        for h in &listed {
            if !h.here && h.reachable {
                let id = h.id.clone().unwrap_or_default();
                out.push((h.id.clone(), h.name.clone(), self.mesh(&id)));
            }
        }
        Ok(out)
    }

    /// Where a host is, by its id or name; this one for none.
    pub fn where_(&self, host: Option<&str>) -> R<Where> {
        let Some(host) = host.filter(|h| !h.is_empty()) else {
            return Ok(self.local.clone());
        };
        let here = self.here()?;
        if here.id == host || here.name.as_deref() == Some(host) {
            return Ok(self.local.clone());
        }
        let view = here.mesh.unwrap_or_default();
        let inactive = view.inactive.clone().unwrap_or_default();
        for (id, name) in known(&view) {
            if let Some(id) = id.filter(|id| !id.is_empty())
                && (id == host || name == Some(host))
                && !inactive.iter().any(|i| i == id)
            {
                return Ok(self.mesh(id));
            }
        }
        Err(Error::value(format!(
            "no host {host:?} in the mesh: hosts lists them"
        )))
    }

    /// (channel, info), tried every AGAIN_S till end: a host restarting is back in a while.
    fn again(&self, place: &Where, end: Instant, watch: Option<&crate::waits::Subscription>) -> R<(Channel, wire::Info)> {
        loop {
            if watch.is_some_and(|w| w.cancelled()) {
                return Err(Error::value("wait replaced"));
            }
            match self.channel(place) {
                Ok(got) => return Ok(got),
                Err(e) => {
                    if Instant::now() + secs(AGAIN_S) > end {
                        return Err(Error::os(e.text));
                    }
                }
            }
            std::thread::sleep(secs(AGAIN_S));
        }
    }

    /// The host where is, as a reply names it: {host, host_name}.
    pub(crate) fn named(&self, place: &Where) -> HostNamed {
        let Ok(here) = self.here() else {
            return HostNamed {
                host: place.host().map(str::to_owned),
                host_name: None,
            };
        };
        let Some(host) = place.host() else {
            return HostNamed {
                host: Some(here.id),
                host_name: here.name,
            };
        };
        let view = here.mesh.unwrap_or_default();
        let name = view
            .members
            .iter()
            .flatten()
            .map(|m| (Some(m.id.as_str()), m.name.as_deref()))
            .chain(
                view.gone
                    .iter()
                    .flatten()
                    .map(|g| (g.id.as_deref(), g.name.as_deref())),
            )
            .find(|(id, _)| *id == Some(host))
            .and_then(|(_, name)| name.map(str::to_owned));
        HostNamed {
            host: Some(host.to_owned()),
            host_name: name,
        }
    }

    /// Any op of a host's, its fields as the agent gave them: its answer as the host gave it, but its req.
    /// (any op's answer, as the host gives it: any JSON)
    fn call_op(&self, a: &CallOp) -> R<Value> {
        let op =
            a.op.as_deref()
                .map(str::trim)
                .filter(|o| !o.is_empty())
                .ok_or_else(|| Error::value("call_op needs an op"))?;
        // (the request: any op, so its fields are whatever the agent gave, but those that say who it's from)
        let mut msg = Map::new();
        msg.insert("op".into(), Value::String(op.to_owned()));
        for (k, v) in a.args.iter().flatten() {
            if !OWN_FIELDS.contains(&k.as_str()) {
                msg.insert(k.clone(), v.clone());
            }
        }
        let timeout = a
            .timeout_s
            .filter(|t| *t > 0 && *t <= 600)
            .map_or(30.0, |t| t as f64);
        let got = self.exchange(
            &self.where_(a.host.as_deref())?,
            &msg,
            timeout,
        )?;
        // (any op's answer, so any JSON: given as it came, but the request number this end picked)
        let mut out = got.into_raw();
        if let Some(m) = out.as_object_mut() {
            m.shift_remove("req");
        }
        Ok(out)
    }

    /// A request of a host's, answered as its reply's type (an error reply refused, as what it says).
    pub fn request_as<Q: Message, A: DeserializeOwned>(
        &self,
        place: &Where,
        q: Q,
        timeout: f64,
    ) -> R<A> {
        self.exchange(place, &q, timeout)?.as_()
    }

    /// msg sent to a host (any of its requests: call_op's are as its agent gave them), and its answer: the line
    /// that answers it, an error refused.
    fn exchange(&self, place: &Where, msg: &impl Serialize, timeout: f64) -> R<Line> {
        let msg = serde_json::to_value(msg).map_err(|e| Error::value(e.to_string()))?;
        let (ch, _) = self.channel(place)?;
        let ch = Arc::new(ch);
        let done = Arc::new(AtomicBool::new(false));
        if let Some(cancel) = CALL.with(|c| c.borrow().clone()) {
            let (ch, done) = (ch.clone(), done.clone());
            std::thread::spawn(move || {
                while !done.load(Ordering::SeqCst) {
                    if cancel.load(Ordering::SeqCst) {
                        ch.shutdown();
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(200));
                }
            });
        }
        let result = (|| {
            ch.set_timeout(Some(secs(timeout)));
            let mut msg = msg;
            if let Some(m) = msg.as_object_mut() {
                m.insert("req".into(), ASKED.into());
            }
            ch.send(&msg);
            while let Some(r) = ch.reply() {
                if r.head.req == Some(ASKED) {
                    if r.is("error") {
                        return Err(Error::value(r.said()));
                    }
                    return Ok(r);
                }
            }
            Err(Error::os(
                "lost the connection to the host before it answered",
            ))
        })();
        done.store(true, Ordering::SeqCst);
        ch.close();
        result
    }

    /// A host's chats, archived ones too.
    pub fn sessions(&self, place: &Where) -> R<Vec<wire::Session>> {
        let got: wire::Sessions = self.request_as(
            place,
            wire::Subscribe {
                archived: Some(true),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(got.sessions.unwrap_or_default())
    }

    /// (where, its listing) for a session, on host or wherever it is (bots: a Bot's name too).
    fn find(&self, session: &str, host: Option<&str>, bots: bool) -> R<(Where, wire::Session)> {
        let key = session.trim().to_lowercase();
        let mut named = Vec::new();
        for (_, _, place) in self.places(host)? {
            let listed = match self.sessions(&place) {
                Ok(listed) => listed,
                Err(e) if host.is_some_and(|h| !h.is_empty()) => return Err(e),
                Err(_) => continue,
            };
            for s in listed {
                if s.id == session {
                    return Ok((place, s));
                }
                let bot = s.bot.clone().flatten();
                if bots && bot.is_some_and(|b| b.name.trim().to_lowercase() == key) {
                    named.push((place.clone(), s));
                }
            }
        }
        if named.len() == 1 {
            return Ok(named.pop().unwrap());
        }
        if !named.is_empty() {
            return Err(Error::value(format!(
                "{} Bots are called {session}: give its session id, or its host (chats lists them, bots: true)",
                named.len()
            )));
        }
        let what = if bots { "Bot" } else { "chat" };
        let place = match host.filter(|h| !h.is_empty()) {
            Some(h) => format!("on {h}"),
            None => "in the mesh".into(),
        };
        Err(Error::value(format!(
            "no {what} {session} {place}: chats lists them{}",
            if bots { " (bots: true)" } else { "" }
        )))
    }

    /// A chat's transcript's size now.
    fn transcript_size(&self, place: &Where, session: &str) -> R<i64> {
        let got: wire::TranscriptReply = self.request_as(
            place,
            wire::Transcript {
                session: session.to_owned(),
                offset: Some(0.into()),
                limit: Some(1.into()),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(got
            .size
            .ok_or_else(|| Error::key("size"))?
            .as_i64()
            .unwrap_or(0))
    }

    /// The attach that follows a chat's turn as it goes.
    fn attach(session: &str) -> wire::Attach {
        wire::Attach {
            session: session.to_owned(),
            live: Some(true),
            answers: Some(false),
            req: Some(Some(ASKED.into())),
            ..Default::default()
        }
    }

    /// text sent to a session, from this chat; its answer waited for, unless not wait.
    #[allow(clippy::too_many_arguments)]
    fn ask(
        &self,
        place: &Where,
        session: &str,
        text: &str,
        wait: bool,
        timeout_s: f64,
        title: Option<String>,
        notify: bool,
    ) -> R<Answered> {
        let (ch, _) = self.channel(place)?;
        let ch = Arc::new(ch);
        let prepared = (|| -> R<(wire::Session, u64, wire::Input)> {
            ch.send_msg(Self::attach(session));
            let got = ch.reply();
            let Some(got) = got.filter(|g| g.is("attached")) else {
                return Err(Error::value("the host didn't answer"));
            };
            let attached: wire::Attached = got.as_()?;
            ch.keep_alive();
            let offset = if wait || notify {
                self.transcript_size(place, session)?.max(0) as u64
            } else {
                0
            };
            let sent = said_to(session, text, &self.from);
            ch.send_msg(sent.clone());
            Ok((attached.session.unwrap_or_default(), offset, sent))
        })();
        let (chat, offset, sent) = match prepared {
            Ok(p) => p,
            Err(e) => {
                ch.close();
                return Err(e);
            }
        };
        self.answer(
            Some(ch),
            place,
            session,
            wait,
            timeout_s,
            Answer {
                skip: if chat.state == Some(wire::SessionState::Working) { 1 } else { 0 },
                chat,
                req: Some(sent),
                text: Some(text.to_owned()),
                kind: wire::WaitTargetKind::Chat,
                offset,
                title,
                notify,
                ..Answer::default()
            },
        )
    }

    /// The turn's answer, read off ch (attached, live), or as far as it got.
    fn answer(
        &self,
        ch: Option<Arc<Channel>>,
        place: &Where,
        session: &str,
        wait: bool,
        timeout_s: f64,
        a: Answer,
    ) -> R<Answered> {
        let Answer {
            mut skip,
            mut req,
            text,
            kind,
            offset,
            end,
            title,
            notify,
            asks,
            mut skip_first,
            watch,
            recover_finished,
            resumed,
            chat: listed,
            mut kept,
        } = a;
        let host = place.host().map(str::to_owned);
        let wait_on =
            |until: f64, done: bool, notify: bool, key: Option<String>, skip: Option<i64>| {
                self.waiting(&Waiting {
                    host: host.clone(),
                    session,
                    kind,
                    text: text.clone(),
                    offset,
                    until,
                    done,
                    title: title.clone(),
                    notify,
                    key,
                    skip,
                })
            };
        let sent = |lost: bool, skip: i64| -> Answered {
            let notified = notify
                && wait_on(
                    now() + NOTIFY_S,
                    false,
                    true,
                    Some(uuid::Uuid::new_v4().to_string()),
                    Some(skip),
                );
            Answered {
                sent: Some(true),
                lost: lost.then_some(true),
                notify: notified.then_some(true),
                ..Answered::of(session)
            }
        };
        // (in its queue, its subscription out: said at once, however long a wait was asked for, and its answer sent as a
        // message once there's one, where this is a chat's)
        let waits = |chat: &wire::Session, skip: i64| -> Answered {
            let told = (wait || notify)
                && wait_on(now() + WAITING_S, false, true, Some(uuid::Uuid::new_v4().to_string()), Some(skip));
            Answered {
                waiting: Some(subscription_wait(chat, told)),
                notify: told.then_some(true),
                ..Answered::of(session)
            }
        };
        if kept {
            if let Some(ch) = &ch {
                ch.close();
            }
            return Ok(waits(&listed, skip));
        }
        if !wait && req.is_none() {
            if let Some(ch) = &ch {
                ch.close();
            }
            return Ok(sent(false, skip));
        }
        let timeout_s = if timeout_s > 0.0 { timeout_s } else { WAIT_S };
        let end = end
            .unwrap_or_else(|| Instant::now() + secs(5f64.max(timeout_s.trunc().min(WAIT_MAX_S))));
        let until = || now() + end.saturating_duration_since(Instant::now()).as_secs_f64();
        let told = wait && watch.is_none() && wait_on(until(), false, false, None, None);
        let again = req.clone();
        let mut ch = ch;
        let mut said: Vec<String> = Vec::new();
        // (a wait the host follows: the message is in the chat's queue, no turn of its own yet)
        let mut queued = false;
        let result = (|| -> R<Answered> {
            loop {
                if ch.is_none() {
                    if !wait {
                        return Ok(sent(true, skip));
                    }
                    let back = end.min(Instant::now() + secs(BACK_S));
                    let (c, got) = match self.reattach(place, session, back, watch.as_deref()) {
                        Ok(r) => r,
                        Err(why) => {
                            return Ok(Answered {
                                lost: Some(true),
                                error: Some(Failed::Said(why)),
                                ..Answered::so_far(session, cut_owned(&said))
                            });
                        }
                    };
                    let s = got.session.clone().unwrap_or_default();
                    let stopped = s.cut.as_ref().and_then(Option::as_ref).is_some_and(|n| n.as_f64() != Some(0.0));
                    let working = matches!(
                        s.state,
                        Some(wire::SessionState::Working | wire::SessionState::Waiting)
                    ) && !stopped;
                    let read = || self.chat(place, session, text.as_deref(), offset);
                    let mut chat = read();
                    if recover_finished && !working && !stopped {
                        // A result may still be reaching the transcript. A
                        // missing message may also be held or queued, so
                        // retain the live subscription after these reads.
                        for delay in [50, 100, 200, 400, 800] {
                            let pause = Duration::from_millis(delay);
                            if chat.asked
                                || Instant::now() + pause >= end
                                || watch.as_ref().is_some_and(|w| w.cancelled())
                            {
                                break;
                            }
                            std::thread::sleep(pause);
                            chat = read();
                        }
                    }
                    let there = !chat.asked && got.queue.iter().flatten().any(|q| queued_in(q, text.as_deref()));
                    // (kept in its queue, the answer that said so lost on the way)
                    if there && watch.is_none() && (s.account_disabled == Some(true) || s.account_exhausted == Some(true)) {
                        c.close();
                        return Ok(waits(&s, if working { 1 } else { 0 }));
                    }
                    queued = there && watch.is_some();
                    if chat.asked {
                        req = None;
                        if stopped && !chat.next {
                            c.close();
                            return Ok(Answered {
                                host: Some(host.clone()),
                                interrupted: Some(
                                    "Its host process restarted as it worked, which stopped it at this turn. To carry it on, message_chat it (this session); read_chat shows how far it got.",
                                ),
                                ..Answered::so_far(session, cut(&[&chat.said]))
                            });
                        }
                        // (taken up again as the host started, and the chat's had a later turn since: what was waited
                        // on was answered long ago, and the waiter's moved on: not sent again)
                        if resumed && chat.next {
                            c.close();
                            return Ok(Answered { superseded: true, ..Answered::of(session) });
                        }
                        // An idle turn can end with a tool call and no closing
                        // text. Only a missing turn should await another event.
                        if chat.next || !working {
                            c.close();
                            return Ok(Answered::answer(session, &chat.answer, false));
                        }
                        if asks
                            && let Some(tool) = asked_tool(
                                &got.asks.iter().flatten().map(read_as::<AgentMsg>).collect::<Vec<_>>(),
                            )
                        {
                            c.close();
                            return Ok(Answered {
                                asking: Some(tool),
                                ..Answered::so_far(session, cut(&[&chat.said]))
                            });
                        }
                        skip = 0;
                        said.clear();
                    } else if queued {
                        // (it goes by itself, once its subscription's back: never sent again, though a restart cut the
                        // chat's last turn short)
                        req = None;
                        skip = if working { 1 } else { 0 };
                        said.clear();
                    } else if stopped && let Some(text) = text.as_deref() {
                        let r = again
                            .clone()
                            .unwrap_or_else(|| said_to(session, text, &self.from));
                        c.send_msg(r.clone());
                        req = Some(r);
                        skip = 0;
                        said.clear();
                    } else {
                        skip = skip_first.unwrap_or(if working { 1 } else { 0 });
                        said.clear();
                    }
                    skip_first = None;
                    ch = Some(c);
                }
                let c = ch.as_ref().unwrap().clone();
                c.set_timeout(Some(secs(constants::SILENT_S as f64)));
                while let Some(msg) = c.read() {
                    if Instant::now() > end {
                        return Ok(Answered {
                            still_working: Some(true),
                            ..Answered::so_far(session, cut_owned(&said))
                        });
                    }
                    let of_this = msg.head.session.as_deref() == Some(session);
                    // (its agent stopped as its subscription went or was changed, the message still to be sent)
                    if msg.is("exited") && of_this && queued {
                        skip = 0;
                        said.clear();
                        continue;
                    }
                    if msg.is("exited") && of_this {
                        let exited: wire::Exited = msg.as_().unwrap_or_default();
                        return Ok(Answered {
                            exited: Some(exited.code.flatten()),
                            ..Answered::so_far(session, cut_owned(&said))
                        });
                    }
                    // (said before the answer to what put it there)
                    if msg.is("queue_changed") && of_this {
                        let changed: wire::QueueChanged = msg.as_().unwrap_or_default();
                        let there = queued_in(&changed.queue, text.as_deref());
                        kept |= req.is_some() && there;
                        queued = watch.is_some() && there;
                        continue;
                    }
                    if req.is_some() && msg.head.req == Some(SAID) {
                        if msg.is("error") {
                            let s = msg.said();
                            return Err(Error::value(if s.is_empty() {
                                "the host didn't take it".into()
                            } else {
                                s
                            }));
                        }
                        req = None;
                        if kept && watch.is_none() {
                            return Ok(waits(&listed, skip));
                        }
                        if !wait {
                            return Ok(sent(false, skip));
                        }
                        continue;
                    }
                    if !msg.is("claude") || !of_this {
                        continue;
                    }
                    let claude: wire::Claude = msg.as_().unwrap_or_default();
                    let m: AgentMsg = read_as(&claude.msg.unwrap_or_default());
                    if asks
                        && skip == 0
                        && let Some(tool) = m.asked_tool()
                    {
                        return Ok(Answered {
                            asking: Some(tool),
                            ..Answered::so_far(session, cut_owned(&said))
                        });
                    }
                    if m.is("assistant") {
                        said.extend(m.texts().into_iter().filter(|t| !t.is_empty()));
                    } else if m.is("result") && (skip > 0 || queued) {
                        skip = (skip - 1).max(0);
                        said.clear();
                    } else if m.is("result") {
                        let answer = m.result.clone().unwrap_or_else(|| said.join("\n"));
                        return Ok(Answered::answer(session, &answer, m.is_error));
                    }
                }
                c.close();
                ch = None;
            }
        })();
        if let Some(c) = &ch {
            c.close();
        }
        if told {
            wait_on(until(), true, false, None, None);
        }
        result
    }

    /// (channel, attached) for a session whose host went, once it's back; Err(what's wrong) if it isn't.
    fn reattach(
        &self,
        place: &Where,
        session: &str,
        end: Instant,
        watch: Option<&crate::waits::Subscription>,
    ) -> Result<(Arc<Channel>, wire::Attached), String> {
        loop {
            let (ch, _info) = match self.again(place, end, watch) {
                Ok(got) => got,
                Err(e) => {
                    return Err(format!(
                        "lost the connection to its host, and it didn't come back in time: {}",
                        e.text
                    ));
                }
            };
            let ch = Arc::new(ch);
            if watch.is_some_and(|w| !w.attach(&ch)) {
                ch.close();
                return Err("wait replaced".into());
            }
            ch.set_timeout(Some(secs(30.0)));
            ch.send_msg(Self::attach(session));
            let got = ch.reply();
            if let Some(got) = got.as_ref().filter(|g| g.is("attached")) {
                let attached: wire::Attached = got.as_().map_err(|e| e.text)?;
                ch.keep_alive();
                return Ok((ch, attached));
            }
            ch.close();
            let error = got.map(|g| g.said()).unwrap_or_default();
            if !error.is_empty() && !error.contains("host process is stopping") {
                return Err(error);
            }
            if Instant::now() + secs(AGAIN_S) > end {
                return Err(
                    "lost the connection to its host, and it didn't come back in time".into(),
                );
            }
            std::thread::sleep(secs(AGAIN_S));
        }
    }

    /// This chat's host told what its agent waits on, or that it's done (waits_on). Told: true.
    fn waiting(&self, w: &Waiting) -> bool {
        let Some(me) = self.me().filter(|m| !m.is_empty()) else {
            return false;
        };
        let on = wire::WaitTarget {
            session: w.session.to_owned(),
            host: Some(w.host.clone()),
            kind: Some(w.kind),
            text: Some(w.text.clone()),
            offset: Some((w.offset as i64).into()),
            until: Some(number(w.until)),
            title: w.title.clone(),
            key: w.key.clone().filter(|k| !k.is_empty()),
            skip: w.skip.map(Integer::from),
            notify: w.notify.then_some(true),
        };
        self.request_as::<_, wire::WaitsOnReply>(
            &self.local,
            wire::WaitsOnOp {
                session: me.to_owned(),
                done: Some(w.done),
                on: Some(on),
                ..Default::default()
            },
            10.0,
        )
        .is_ok()
    }

    fn start_session(&self, a: &StartArgs) -> R<Answered> {
        let prompt = a.prompt.clone();
        let title = a.title.clone().unwrap_or_else(|| {
            crate::text::words(&prompt)
                .join(" ")
                .chars()
                .take(60)
                .collect()
        });
        let place = self.where_(a.host.as_deref())?;
        let mut start = wire::Start {
            prompt: Some(prompt.clone()),
            title: Some(Some(title.clone())),
            // (none asked: the host gives it its parent's, else auto: BaudeInternal#636)
            mode: a.mode.clone().map(Some),
            attach: Some(true),
            answers: Some(false),
            req: Some(Some(ASKED.into())),
            model: a.model.clone().map(Some),
            cwd: a.cwd.clone(),
            bot_of: bot_lineage(),
            account: a.account.clone(),
            browser_profile: a.browser_profile.clone(),
            ..Default::default()
        };
        let wait = a.wait;
        let timeout_s = a.timeout_s.map_or(WAIT_S, |t| t as f64);
        let notify = a.notify;
        if let Some(me) = self.me().filter(|m| !m.is_empty()) {
            start.spawned_by = Some(me.to_owned());
            start.r#as = Some(me.to_owned());
        } else if self.from.meta {
            start.as_meta = Some(true);
        } else {
            let (bot, run, token) = (
                std::env::var("BAUDE_SPAWNED_BY").ok(),
                std::env::var("BAUDE_TASK_RUN").ok(),
                std::env::var("BAUDE_TASK_TOKEN").ok(),
            );
            if let Some(bot) = bot.filter(|b| crate::state::is_id(b)) {
                start.spawned_by = Some(bot);
                if place == self.local
                    && let (Some(run), Some(token)) = (
                        run.filter(|r| !r.is_empty()),
                        token.filter(|t| !t.is_empty()),
                    )
                {
                    start.task_run = Some(wire::StartTaskRun { run, token });
                }
            }
        }
        let named = self.named(&place);
        // (as the app starts one: baude_wire::starting)
        let mut starting = Starting::new(start, uuid::Uuid::new_v4().to_string(), secs(BACK_S));
        let began = Instant::now();
        let end = began + secs(BACK_S);
        let first = || Answer {
            text: Some(prompt.clone()),
            title: Some(title.clone()),
            notify,
            ..Answer::default()
        };
        loop {
            let (ch, _) = match self.again(&place, end, None) {
                Ok(got) => got,
                Err(e) => {
                    let who = a.host.as_deref().unwrap_or("this host");
                    return Err(Error::os(format!(
                        "{who} wasn't reached within {} s: {}",
                        BACK_S as i64, e.text
                    )));
                }
            };
            if starting.lost()
                && let Some(sid) = self
                    .sessions(&place)
                    .ok()
                    .and_then(|listed| starting.started(&listed).map(|s| s.id.clone()))
            {
                ch.close();
                let got = self.answer(None, &place, &sid, wait, timeout_s, first())?;
                return Ok(got.on(&named));
            }
            ch.set_timeout(Some(secs(60.0)));
            ch.send_msg(starting.request().clone());
            let (mut r, mut kept) = (None, false);
            while let Some(got) = ch.reply() {
                if got.is("queue_changed") {
                    kept = true; // (its subscription's out: its prompt is in its queue)
                } else if got.head.req == Some(ASKED) {
                    r = Some(got);
                    break;
                }
            }
            if let Some(r) = r.as_ref().filter(|r| !r.is("error")) {
                let started: wire::Started = r.as_()?;
                let ch = Arc::new(ch);
                ch.keep_alive();
                let chat = started.session.unwrap_or_default();
                let sid = chat.id.clone();
                let got = self.answer(Some(ch), &place, &sid, wait, timeout_s, Answer { chat, kept, ..first() })?;
                return Ok(got.on(&named));
            }
            ch.close();
            let refused = r.as_ref().and_then(Line::error);
            let came = match &refused {
                Some(e) => Came::Refused { error: e.error.clone(), code: e.code },
                None => Came::Lost(String::new()),
            };
            match starting.after(came, began.elapsed()) {
                Next::Now => {}
                Next::Again => std::thread::sleep(starting::AGAIN),
                Next::Failed(Came::Refused { error, .. }) if !error.contains("host process is stopping") => {
                    let s = refused.as_ref().map(client::said_of).unwrap_or_default();
                    return Err(Error::value(if s.is_empty() {
                        "the host didn't take it".into()
                    } else {
                        s
                    }));
                }
                Next::Failed(_) => {
                    return Err(Error::os(format!(
                        "lost the connection to its host while the subagent was starting, and it didn't come back within {} s",
                        BACK_S as i64
                    )));
                }
            }
        }
    }

    /// (where, session id) of the Bot a tool's for.
    fn bot_at(&self, a: &OnHost) -> R<(Where, String)> {
        let (lineage, sid) = (bot_lineage(), a.session.as_deref());
        if let Some(lineage) = &lineage
            && sid.is_none_or(|s| lineage.id == s)
        {
            return Ok((self.where_(lineage.host.as_deref())?, lineage.id.clone()));
        }
        if sid.is_none() || sid == self.me() {
            let me = self
                .me()
                .filter(|m| !m.is_empty())
                .ok_or_else(|| Error::value("which Bot's? (session)"))?;
            return Ok((self.local.clone(), me.to_owned()));
        }
        let (place, found) = self.find(sid.unwrap(), a.host.as_deref(), true)?;
        Ok((place, found.id))
    }

    fn bot_docs(&self, a: &BotDocsArgs) -> R<BotDocsSaid> {
        let (place, sid) = self.bot_at(&a.on)?;
        let got: wire::BotDocsReply = self.request_as(
            &place,
            wire::BotDocs {
                session: sid,
                action: a.action,
                path: a.path.clone(),
                text: a.text.clone(),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(BotDocsSaid {
            entries: got.entries,
            path: got.path,
            text: got.text,
        })
    }

    /// A chat made a Bot (named), or a Bot renamed, as Promote… does (the bot op): yours if no session's given.
    fn promote(&self, a: &PromoteArgs) -> R<PromotedSaid> {
        let name = a.name.as_deref().map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| Error::key("name"))?;
        let (place, session) = match a.on.session.as_deref().filter(|s| Some(*s) != self.me()) {
            Some(sid) => {
                let (place, found) = self.find(sid, a.on.host.as_deref(), true)?;
                (place, found.id)
            }
            None => {
                let me = self.me().filter(|m| !m.is_empty()).ok_or_else(|| Error::value("which chat's? (session)"))?;
                (self.local.clone(), me.to_owned())
            }
        };
        let _: wire::BotSetReply = self.request_as(
            &place,
            wire::Bot {
                session: session.clone(),
                bot: Some(Some(wire::BotFields { name: name.to_owned(), picture: None })),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(PromotedSaid { session, name: name.to_owned() })
    }

    fn tasks(&self, a: &OnHost) -> R<Vec<wire::Task>> {
        let (place, sid) = self.bot_at(a)?;
        let got: wire::TasksReply = self.request_as(
            &place,
            wire::Tasks {
                session: sid,
                ..Default::default()
            },
            30.0,
        )?;
        got.tasks.ok_or_else(|| Error::key("tasks"))
    }

    /// A Bot's task as the host has it (its script too, if script).
    fn task_of(&self, place: &Where, sid: &str, id: &str, script: bool) -> R<wire::TaskReply> {
        self.request_as(
            place,
            wire::TaskGet {
                session: sid.to_owned(),
                id: id.to_owned(),
                script: script.then_some(true),
                ..Default::default()
            },
            30.0,
        )
    }

    fn task(&self, a: &TaskArgs) -> R<TaskSaid> {
        let (place, sid) = self.bot_at(&a.on)?;
        let id = a.id.as_deref().ok_or_else(|| Error::key("id"))?;
        let got = self.task_of(&place, &sid, id, true)?;
        Ok(TaskSaid {
            task: got.task.ok_or_else(|| Error::key("task"))?,
            runs: got.runs.unwrap_or_default(),
        })
    }

    fn set_task(&self, a: &SetTaskArgs) -> R<Told> {
        let (place, sid) = self.bot_at(&a.on)?;
        if a.delete {
            let _: wire::TasksReply = self.request_as(
                &place,
                wire::Tasks {
                    session: sid,
                    delete: Some(a.id.clone().unwrap_or_default()),
                    ..Default::default()
                },
                30.0,
            )?;
            #[derive(Serialize)]
            struct Deleted<'a> {
                deleted: Option<&'a str>,
            }
            return Ok(Told::json(&Deleted {
                deleted: a.id.as_deref(),
            }));
        }
        // (the task as set: the schema's set is an object of any JSON, a task's fields as the agent gave them)
        let given = |k: &str| a.fields.get(k).cloned();
        let mut task: BTreeMap<String, Value> = BTreeMap::new();
        if let Some(id) = &a.id {
            let old = self.task_of(&place, &sid, id, false)?;
            let old = object_of(&old.task.ok_or_else(|| Error::key("task"))?);
            for k in TASK_FIELDS.iter().filter(|k| **k != "script") {
                task.insert((*k).into(), old.get(*k).cloned().unwrap_or(Value::Null));
            }
            task.insert("id".into(), Value::String(id.clone()));
        }
        for k in TASK_FIELDS {
            if let Some(v) = given(k) {
                task.insert(k.into(), v);
            }
        }
        let got: wire::TasksReply = self.request_as(
            &place,
            wire::Tasks {
                session: sid,
                set: Some(task),
                ..Default::default()
            },
            30.0,
        )?;
        let saved = got.saved.flatten();
        got.tasks
            .ok_or_else(|| Error::key("tasks"))?
            .into_iter()
            .find(|t| Some(&t.id) == saved.as_ref())
            .map(|t| Told::json(&t))
            .ok_or_else(|| Error::value("saved task not found in reply"))
    }

    fn run_task(&self, a: &RunTaskArgs, once: bool) -> R<Told> {
        let (place, sid) = self.bot_at(&a.on)?;
        let own = Some(sid.as_str()) == self.me() || bot_lineage().is_some_and(|l| l.id == sid);
        let wait = a.wait.unwrap_or(!own || once);
        let mut run = wire::RunTask {
            session: sid.clone(),
            inputs: Some(a.inputs.clone().unwrap_or_default()),
            waited: Some(Some(own && wait)),
            // (the chat that asked for it, for a head to go back to: BaudeInternal#654)
            from: Some(self.me().filter(|m| !m.is_empty()).map(str::to_owned)),
            ..Default::default()
        };
        if once {
            run.script = a.script.clone();
            run.runtime = a.runtime;
            run.name = a.name.clone();
            run.timeout_s = a.timeout_s.clone();
            run.stop_on = a.stop_on.clone();
            run.description = Some(a.description.clone());
        } else {
            run.id = Some(a.id.clone().ok_or_else(|| Error::key("id"))?);
            run.stop_on = a.stop_on.clone().filter(|s| match s {
                wire::RunTaskStopOn::String(s) => !s.is_empty(),
                wire::RunTaskStopOn::Array(a) => !a.is_empty(),
            });
        }
        let started: wire::TaskStarted = self.request_as(&place, run, 30.0)?;
        let id = started.run.id;
        let end = Instant::now() + secs(WAIT_MAX_S);
        while wait && Instant::now() < end {
            let got = self.task_run_of(&place, &sid, &id, false)?;
            let status = got.run.status;
            if !matches!(
                status,
                wire::TaskRunStatus::Running | wire::TaskRunStatus::Asking
            ) || own && status == wire::TaskRunStatus::Asking
            {
                break;
            }
            std::thread::sleep(Duration::from_secs(1));
        }
        Ok(self.task_run_of(&place, &sid, &id, true)?.told())
    }

    fn task_run_of(&self, place: &Where, sid: &str, run: &str, pictures: bool) -> R<TaskRunSaid> {
        let got: wire::TaskRunReply = self.request_as(
            place,
            wire::TaskRunGet {
                session: sid.to_owned(),
                run: run.to_owned(),
                pictures: Some(Some(pictures)),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(TaskRunSaid {
            run: got.run,
            log: got.log.unwrap_or_default(),
            pictures: got.pictures.unwrap_or_default(),
        })
    }

    fn task_sdk(&self, a: &SdkArgs) -> R<Told> {
        let text = TASK_DOCS;
        let mut starts: Vec<usize> = Vec::new();
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            if line.starts_with("## ") {
                starts.push(at);
            }
            at += line.len();
        }
        let intro = &text[..starts.first().copied().unwrap_or(text.len())];
        let sections: Vec<&str> = starts
            .iter()
            .enumerate()
            .map(|(i, &s)| &text[s..starts.get(i + 1).copied().unwrap_or(text.len())])
            .collect();
        let heading = |p: &str| p.lines().next().unwrap_or_default()[3..].to_owned();
        let heads = sections
            .iter()
            .map(|p| format!("- {}", heading(p)))
            .collect::<Vec<_>>()
            .join("\n");
        let topic = a.topic.as_deref().unwrap_or_default().trim().to_lowercase();
        if topic.is_empty() {
            let run: String = sections
                .iter()
                .filter(|p| p.starts_with(RUN_HEAD))
                .copied()
                .collect();
            return Ok(Told::text(format!(
                "{intro}{run}## Sections\n\nAsk for one by a word of its heading, or a call's name:\n\n{heads}\n"
            )));
        }
        let found: String = sections
            .iter()
            .filter(|p| {
                p.lines()
                    .next()
                    .unwrap_or_default()
                    .to_lowercase()
                    .contains(&topic)
                    || p.lines()
                        .any(|l| l.starts_with("### ") && l.to_lowercase().contains(&topic))
            })
            .copied()
            .collect();
        if found.is_empty() {
            return Ok(Told::text(format!(
                "No section of the SDK's reference is about {topic:?}. Its sections:\n\n{heads}\n"
            )));
        }
        Ok(Told::text(found))
    }

    fn answer_task(&self, a: &AnswerTaskArgs) -> R<TaskAnsweredSaid> {
        let (place, sid) = self.bot_at(&a.on)?;
        let got: wire::TaskAnswered = self.request_as(
            &place,
            wire::AnswerTask {
                session: sid,
                run: a.run.clone().ok_or_else(|| Error::key("run"))?,
                answer: a.answer.clone(),
                text: a.text.clone(),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(TaskAnsweredSaid {
            task: got.task,
            run: got.run,
            values: got.values,
            text: got.text,
        })
    }

    fn answer_ask(&self, a: &AnswerAskArgs) -> R<AskSaid> {
        let place = self.where_(a.host.as_deref())?;
        let ask = a.ask.clone().ok_or_else(|| Error::key("ask"))?;
        let _: wire::InboxDone = self.request_as(
            &place,
            wire::InboxPress {
                ask: ask.clone(),
                button: a.button.clone().ok_or_else(|| Error::key("button"))?,
                values: Some(Some(a.values.clone().unwrap_or_default())),
                r#as: Some(self.me().map(str::to_owned)),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(AskSaid {
            ask,
            ..Default::default()
        })
    }

    fn revise_ask(&self, a: &ReviseAskArgs) -> R<AskSaid> {
        let got: wire::InboxRaised = self.request_as(
            &self.local,
            wire::InboxRevise {
                ask: a.ask.clone().ok_or_else(|| Error::key("ask"))?,
                title: a.title.clone(),
                body: a.body.clone(),
                buttons: a.buttons.clone(),
                form: a.form.clone(),
                ..Default::default()
            },
            30.0,
        )?;
        Ok(AskSaid {
            ask: got.ask,
            version: Some(got.version),
        })
    }

    fn chats(&self, a: &ChatsArgs) -> R<Vec<ChatListed>> {
        let mut out = Vec::new();
        for s in self.sessions(&self.where_(a.host.as_deref())?)? {
            let bot = s.bot.clone().flatten().map(|b| b.name);
            if bot.is_none() && (a.bots || s.draft == Some(true)) {
                continue;
            }
            out.push(ChatListed {
                id: s.id,
                title: s.title.flatten(),
                state: s.state,
                bot,
                cwd: s.cwd.flatten(),
                model: s.model.flatten(),
                archived: s.archived == Some(true),
            });
        }
        let me = self.me();
        out.sort_by_key(|s| me.is_none_or(|m| s.id != m));
        out.truncate(200);
        Ok(out)
    }

    fn read_chat(&self, a: &ReadChatArgs) -> R<ChatRead> {
        let session = a.session.clone().ok_or_else(|| Error::key("session"))?;
        let (place, _) = self.find(&session, a.host.as_deref(), false)?;
        let offset = a.offset.filter(|o| *o >= 0);
        let mut said: Vec<(String, String)> = Vec::new();
        for (who, text, _) in self.records(&place, &session, offset)? {
            if text.trim().is_empty() {
                continue;
            }
            match said.last_mut() {
                Some(last) if last.0 == who => {
                    last.1.push('\n');
                    last.1.push_str(&text);
                }
                _ => said.push((who, text)),
            }
        }
        let n = a.last.unwrap_or(6).max(1) as usize;
        let shown: Vec<&(String, String)> = if offset.is_some() {
            said.iter().take(n).collect()
        } else {
            said.iter().skip(said.len().saturating_sub(n)).collect()
        };
        Ok(ChatRead {
            session,
            messages: shown
                .iter()
                .map(|(who, text)| ChatMessage {
                    who: who.clone(),
                    text: cut(&[text]),
                })
                .collect(),
        })
    }

    fn search_chats(&self, a: &SearchArgs) -> R<Searched> {
        let query = a
            .query
            .clone()
            .filter(|q| !q.trim().is_empty())
            .ok_or_else(|| Error::value("query: the text to look for"))?;
        let limit = a.limit.unwrap_or(SEARCH_LIMIT).clamp(1, SEARCH_MAX);
        let msg = wire::SearchChats {
            query,
            regex: Some(a.regex),
            bots: Some(a.bots),
            limit: Some(limit.into()),
            since: a
                .days
                .filter(|d| *d > 0.0)
                .map(|days| number(now() - days * 86400.0)),
            ..Default::default()
        };
        let hits: Arc<Mutex<Vec<Hit>>> = Arc::default();
        let missed: Arc<Mutex<Vec<Missed>>> = Arc::default();
        let threads: Vec<_> = self
            .places(a.host.as_deref())?
            .into_iter()
            .map(|(_, name, place)| {
                let (mesh, msg, hits, missed) =
                    (self.clone(), msg.clone(), hits.clone(), missed.clone());
                std::thread::spawn(move || {
                    match mesh.request_as::<_, wire::SearchChatsReply>(&place, msg, 120.0) {
                        Ok(got) => {
                            hits.lock()
                                .unwrap()
                                .extend(got.hits.into_iter().map(|hit| Hit {
                                    host: name.clone(),
                                    hit,
                                }))
                        }
                        Err(e) => missed.lock().unwrap().push(Missed {
                            host: name,
                            error: e.text,
                        }),
                    }
                })
            })
            .collect();
        for t in threads {
            let _ = t.join();
        }
        let mut hits = std::mem::take(&mut *hits.lock().unwrap());
        hits.sort_by(|x, y| {
            let at = |h: &Hit| crate::search::ref_epoch_str(h.hit.at.clone().flatten().as_deref()).unwrap_or(0.0);
            at(y)
                .partial_cmp(&at(x))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        hits.truncate(limit as usize);
        let missed = std::mem::take(&mut *missed.lock().unwrap());
        Ok(Searched {
            hits,
            missed: (!missed.is_empty()).then_some(missed),
        })
    }

    /// A chat's messages, in order: [(who, text, tool)], from offset to its end, else from its last 2 MiB.
    fn records(
        &self,
        place: &Where,
        session: &str,
        offset: Option<i64>,
    ) -> R<Vec<(String, String, bool)>> {
        let size = self.transcript_size(place, session)?;
        let mut at = match offset {
            None => (size - (2 << 20)).max(0),
            Some(o) => o.min(size),
        };
        let mut data = Vec::new();
        loop {
            let got: wire::TranscriptReply = self.request_as(
                place,
                wire::Transcript {
                    session: session.to_owned(),
                    offset: Some(at.into()),
                    limit: Some((4 << 20).into()),
                    ..Default::default()
                },
                30.0,
            )?;
            data.extend(
                STANDARD
                    .decode(got.data.as_deref().unwrap_or_default())
                    .unwrap_or_default(),
            );
            let next = got.next.and_then(|n| n.as_i64()).unwrap_or(at);
            let size = got.size.and_then(|n| n.as_i64()).unwrap_or(0);
            if next <= at || next >= size || data.len() > 64 << 20 {
                break;
            }
            at = next;
        }
        let text = String::from_utf8_lossy(&data);
        Ok(crate::text::splitlines(&text)
            .into_iter()
            .filter_map(|line| serde_json::from_str::<AgentMsg>(line).ok())
            .filter_map(|rec| said_of(&rec))
            .collect())
    }

    /// How far a chat's got with what it was asked.
    fn chat(&self, place: &Where, session: &str, text: Option<&str>, offset: u64) -> Chat {
        let records = self
            .records(place, session, Some(offset as i64))
            .unwrap_or_default();
        let mut at = None;
        for (i, (who, said, tool)) in records.iter().enumerate() {
            if who == "user"
                && !tool
                && !said.trim().is_empty()
                && text.is_none_or(|t| str::trim(unsaid(said)) == str::trim(t))
            {
                at = Some(i);
                if text.is_some() {
                    break;
                }
            }
        }
        let Some(at) = at else { return Chat::default() };
        let (mut said, mut last, mut after) = (Vec::new(), Vec::new(), false);
        for (who, words, tool) in &records[at + 1..] {
            if who == "user" && !tool && !words.trim().is_empty() {
                after = true;
                break;
            }
            if who == "assistant" {
                if !words.trim().is_empty() {
                    said.push(words.clone());
                }
                if *tool {
                    last.clear();
                } else if !words.trim().is_empty() {
                    last.push(words.clone());
                }
            }
        }
        Chat {
            asked: true,
            answer: last.join("\n"),
            said: said.join("\n"),
            next: after,
        }
    }

    /// The same message to each of sessions (and session, if given too), none waited on: what each was told, or why
    /// not, in the order given.
    fn message_chats(&self, a: &MessageArgs) -> R<Vec<ToldOne>> {
        let text = a.text.clone().ok_or_else(|| Error::key("text"))?;
        let mut all: Vec<String> = a.session.iter().cloned().chain(a.sessions.iter().cloned()).collect();
        let mut seen = std::collections::HashSet::new();
        all.retain(|s| seen.insert(s.clone()));
        Ok(all
            .into_iter()
            .map(|session| {
                let one = MessageArgs { session: Some(session.clone()), sessions: Vec::new(), text: Some(text.clone()), host: a.host.clone(), wait: false, notify: a.notify, timeout_s: None };
                match self.message_chat(&one) {
                    Ok(told) => ToldOne { session, told: Some(told), error: None },
                    Err(e) => ToldOne { session, told: None, error: Some(e.said()) },
                }
            })
            .collect())
    }

    fn message_chat(&self, a: &MessageArgs) -> R<Answered> {
        let session = a.session.clone().ok_or_else(|| Error::key("session"))?;
        if Some(session.as_str()) == self.me() {
            return Err(Error::value("that's this chat"));
        }
        let (place, s) = self.find(&session, a.host.as_deref(), true)?;
        if Some(s.id.as_str()) == self.me() {
            return Err(Error::value("that's this chat"));
        }
        let named = self.named(&place);
        let text = a.text.clone().ok_or_else(|| Error::key("text"))?;
        let got = self.ask(
            &place,
            &s.id,
            &text,
            a.wait,
            a.timeout_s.map_or(WAIT_S, |t| t as f64),
            chat_name(&s),
            a.notify,
        )?;
        Ok(got.on(&named))
    }

    /// A mesh tool's call: its arguments read as that tool's.
    pub fn call(&self, a: &mcp::Arguments) -> R<Told> {
        let name = a.tool.as_str();
        match name {
            "hosts" => told(&self.hosts()?),
            "subscriptions" => told(&self.subscriptions(&a.read()?)?),
            "access" => told(&self.access(&a.read()?)?),
            "start_session" => told(&self.start_session(&a.read()?)?),
            "chats" => told(&self.chats(&a.read()?)?),
            "bot_docs" => told(&self.bot_docs(&a.read()?)?),
            "promote" => told(&self.promote(&a.read()?)?),
            "read_chat" => told(&self.read_chat(&a.read()?)?),
            "search_chats" => told(&self.search_chats(&a.read()?)?),
            "message_chat" => {
                let m: MessageArgs = a.read()?;
                if m.sessions.is_empty() { told(&self.message_chat(&m)?) } else { told(&self.message_chats(&m)?) }
            }
            "tasks" => told(&self.tasks(&a.read()?)?),
            "task" => told(&self.task(&a.read()?)?),
            "set_task" => self.set_task(&a.read()?),
            "run_task" => self.run_task(&a.read()?, false),
            "inline_task" => self.run_task(&a.read()?, true),
            "task_sdk" => self.task_sdk(&a.read()?),
            "task_run" => {
                let a: TaskRunArgs = a.read()?;
                let (place, sid) = self.bot_at(&a.on)?;
                let run = a.run.ok_or_else(|| Error::key("run"))?;
                Ok(self.task_run_of(&place, &sid, &run, true)?.told())
            }
            "answer_task" => told(&self.answer_task(&a.read()?)?),
            "answer_ask" => told(&self.answer_ask(&a.read()?)?),
            "revise_ask" => told(&self.revise_ask(&a.read()?)?),
            "call_op" => told(&self.call_op(&a.read()?)?),
            _ => Err(Error::value(format!("unknown mesh tool {name:?}"))),
        }
    }
}

/// One of message_chat's sessions: what it was told (its Answered), or why it couldn't be.
#[derive(Serialize)]
struct ToldOne {
    session: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    told: Option<Answered>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// Any answer a tool gives as JSON, told as its agent reads it.
fn told<T: Serialize>(t: &T) -> R<Told> {
    Ok(Told::json(t))
}

/// Whether text is in a chat's queue.
fn queued_in(queue: &wire::ChatQueue, text: Option<&str>) -> bool {
    text.is_some_and(|text| queue.turns.iter().any(|t| str::trim(&t.text) == str::trim(text)))
}

/// What a chat's told of another whose subscription is out, its message in that one's queue: why, till when, and (told)
/// that it'll be sent the answer.
fn subscription_wait(chat: &wire::Session, told: bool) -> String {
    use crate::wording::say;
    let resets = chat.account_resets.clone().flatten().and_then(|n| n.as_f64()).filter(|at| *at > now());
    let why = match resets {
        _ if chat.account_disabled == Some(true) => say("held_answer.subscription_disabled", &[]),
        Some(at) => say("held_answer.subscription_until", &[("time", crate::accounts::local_time(at).into())]),
        None => say("held_answer.subscription_out", &[]),
    };
    if told { format!("{why} {}", say("held_answer.sent_later", &[])) } else { why }
}

/// What a listed chat's called: its Bot's name, else its title (None for one with neither).
pub(crate) fn chat_name(s: &wire::Session) -> Option<String> {
    s.bot
        .clone()
        .flatten()
        .map(|b| b.name)
        .filter(|n| !n.is_empty())
        .or_else(|| s.title.clone().flatten().filter(|t| !t.is_empty()))
}

#[derive(Default)]
struct Chat {
    asked: bool,
    answer: String,
    said: String,
    next: bool,
}

/// answer's keyword arguments.
struct Answer {
    skip: i64,
    req: Option<wire::Input>,
    text: Option<String>,
    kind: wire::WaitTargetKind,
    offset: u64,
    end: Option<Instant>,
    title: Option<String>,
    notify: bool,
    asks: bool,
    skip_first: Option<i64>,
    watch: Option<Arc<crate::waits::Subscription>>,
    recover_finished: bool,
    /// A wait taken up again as the host started (waits.rs): one whose chat's had a later turn since is superseded.
    resumed: bool,
    /// The chat as its host last listed it.
    chat: wire::Session,
    /// The message is in its queue already, its subscription out.
    kept: bool,
}

impl Default for Answer {
    fn default() -> Self {
        Answer {
            skip: 0,
            req: None,
            text: None,
            kind: wire::WaitTargetKind::Subagent,
            offset: 0,
            end: None,
            title: None,
            notify: false,
            asks: false,
            skip_first: None,
            watch: None,
            recover_finished: false,
            resumed: false,
            chat: wire::Session::default(),
            kept: false,
        }
    }
}

/// What this chat's agent waits on, as its host is told (waits_on).
struct Waiting<'a> {
    host: Option<String>,
    session: &'a str,
    kind: wire::WaitTargetKind,
    text: Option<String>,
    offset: u64,
    until: f64,
    done: bool,
    title: Option<String>,
    notify: bool,
    key: Option<String>,
    skip: Option<i64>,
}

fn cut_owned(parts: &[String]) -> String {
    cut(&parts.iter().map(String::as_str).collect::<Vec<_>>())
}

// The tools' arguments, each tool's own.

#[derive(Default, Deserialize)]
#[serde(default)]
struct CallOp {
    #[serde(deserialize_with = "args::text")]
    op: Option<String>,
    /// The op's own fields: whatever that op takes, any JSON.
    #[serde(deserialize_with = "args::given")]
    args: Option<Map<String, Value>>,
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::whole")]
    timeout_s: Option<i64>,
}

fn yes() -> bool {
    true
}

#[derive(Deserialize)]
struct StartArgs {
    #[serde(deserialize_with = "args::said")]
    prompt: String,
    #[serde(default, deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    model: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    browser_profile: Option<String>,
    #[serde(default, deserialize_with = "args::given")]
    account: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    cwd: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    title: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    mode: Option<String>,
    #[serde(default = "yes", deserialize_with = "args::truthy")]
    wait: bool,
    #[serde(default = "yes", deserialize_with = "args::unless_false")]
    notify: bool,
    #[serde(default, deserialize_with = "args::int")]
    timeout_s: Option<i64>,
}

#[derive(Deserialize)]
struct MessageArgs {
    #[serde(default, deserialize_with = "args::said_opt")]
    session: Option<String>,
    /// Several chats or Bots told the same at once (BaudeInternal#661): none waited on, each one's answer its own
    /// message once its turn ends.
    #[serde(default, deserialize_with = "args::each")]
    sessions: Vec<String>,
    #[serde(default, deserialize_with = "args::said_opt")]
    text: Option<String>,
    #[serde(default, deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(default = "yes", deserialize_with = "args::truthy")]
    wait: bool,
    #[serde(default = "yes", deserialize_with = "args::unless_false")]
    notify: bool,
    #[serde(default, deserialize_with = "args::int")]
    timeout_s: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ChatsArgs {
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::truthy")]
    bots: bool,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ReadChatArgs {
    #[serde(deserialize_with = "args::said_opt")]
    session: Option<String>,
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::int")]
    last: Option<i64>,
    #[serde(deserialize_with = "args::whole")]
    offset: Option<i64>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SearchArgs {
    #[serde(deserialize_with = "args::text")]
    query: Option<String>,
    #[serde(deserialize_with = "args::only_true")]
    regex: bool,
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::only_true")]
    bots: bool,
    #[serde(deserialize_with = "args::number")]
    days: Option<f64>,
    #[serde(deserialize_with = "args::int")]
    limit: Option<i64>,
}

#[derive(Deserialize)]
struct BotDocsArgs {
    #[serde(flatten)]
    on: OnHost,
    action: wire::BotDocsAction,
    #[serde(default, deserialize_with = "args::given")]
    path: Option<String>,
    #[serde(default, deserialize_with = "args::given")]
    text: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PromoteArgs {
    #[serde(flatten)]
    on: OnHost,
    #[serde(deserialize_with = "args::text")]
    name: Option<String>,
}

#[derive(Default, Deserialize)]
struct TaskArgs {
    #[serde(flatten)]
    on: OnHost,
    #[serde(default, deserialize_with = "args::said_opt")]
    id: Option<String>,
}

#[derive(Default, Deserialize)]
struct SetTaskArgs {
    #[serde(flatten)]
    on: OnHost,
    #[serde(default, deserialize_with = "args::text")]
    id: Option<String>,
    #[serde(default, deserialize_with = "args::truthy")]
    delete: bool,
    /// The task's fields as given: a task's, any JSON the host's set takes.
    #[serde(flatten)]
    fields: BTreeMap<String, Value>,
}

#[derive(Default, Deserialize)]
struct RunTaskArgs {
    #[serde(flatten)]
    on: OnHost,
    #[serde(default, deserialize_with = "args::text")]
    id: Option<String>,
    /// The task's form filled in: an object of any JSON, as run_task's inputs are.
    #[serde(default, deserialize_with = "args::truthy_as")]
    inputs: Option<BTreeMap<String, Value>>,
    #[serde(default, deserialize_with = "args::given")]
    stop_on: Option<wire::RunTaskStopOn>,
    #[serde(default, deserialize_with = "args::flag")]
    wait: Option<bool>,
    #[serde(default, deserialize_with = "args::given")]
    script: Option<String>,
    #[serde(default, deserialize_with = "args::given")]
    runtime: Option<wire::RunTaskRuntime>,
    #[serde(default, deserialize_with = "args::given")]
    name: Option<String>,
    #[serde(default, deserialize_with = "args::given")]
    timeout_s: Option<Integer>,
    #[serde(default, deserialize_with = "args::text")]
    description: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct SdkArgs {
    #[serde(deserialize_with = "args::text")]
    topic: Option<String>,
}

#[derive(Default, Deserialize)]
struct TaskRunArgs {
    #[serde(flatten)]
    on: OnHost,
    #[serde(default, deserialize_with = "args::said_opt")]
    run: Option<String>,
}

#[derive(Default, Deserialize)]
struct AnswerTaskArgs {
    #[serde(flatten)]
    on: OnHost,
    #[serde(default, deserialize_with = "args::said_opt")]
    run: Option<String>,
    /// The asking run's form filled in: an object of any JSON, as answer_task's answer is.
    #[serde(default, deserialize_with = "args::given")]
    answer: Option<BTreeMap<String, Value>>,
    #[serde(default, deserialize_with = "args::given")]
    text: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct AnswerAskArgs {
    #[serde(deserialize_with = "args::given")]
    ask: Option<String>,
    #[serde(deserialize_with = "args::text")]
    host: Option<String>,
    #[serde(deserialize_with = "args::given")]
    button: Option<Integer>,
    /// The ask's form filled in: an object of any JSON, as inbox_press's values are.
    #[serde(deserialize_with = "args::truthy_as")]
    values: Option<BTreeMap<String, Value>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ReviseAskArgs {
    #[serde(deserialize_with = "args::given")]
    ask: Option<String>,
    #[serde(deserialize_with = "args::present")]
    title: Option<Option<String>>,
    #[serde(deserialize_with = "args::present")]
    body: Option<Option<String>>,
    #[serde(deserialize_with = "args::present")]
    buttons: Option<Option<Vec<wire::InboxButton>>>,
    #[serde(deserialize_with = "args::present")]
    form: Option<Option<Vec<wire::TaskField>>>,
}

// The tools' answers, each tool's own.

#[derive(Serialize)]
struct PromotedSaid {
    session: String,
    name: String,
}

#[derive(Serialize)]
struct BotDocsSaid {
    #[serde(skip_serializing_if = "Option::is_none")]
    entries: Option<Vec<wire::BotDocsReplyEntriesItem>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

#[derive(Serialize)]
struct TaskSaid {
    task: wire::Task,
    runs: Vec<wire::TaskRun>,
}

/// A task's run as task_run gives it: its run, its log, and its pictures (shown after its JSON).
struct TaskRunSaid {
    run: wire::TaskRun,
    log: Vec<wire::TaskLogLine>,
    pictures: Vec<wire::InboxPictureData>,
}

impl TaskRunSaid {
    fn told(self) -> Told {
        #[derive(Serialize)]
        struct Run<'a> {
            run: &'a wire::TaskRun,
            log: &'a [wire::TaskLogLine],
        }
        Told {
            pictures: self.pictures,
            ..Told::json(&Run {
                run: &self.run,
                log: &self.log,
            })
        }
    }
}

#[derive(Serialize)]
struct TaskAnsweredSaid {
    task: String,
    run: String,
    /// The form's values as the run took them: an object of any JSON.
    #[serde(skip_serializing_if = "Option::is_none")]
    values: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    text: Option<String>,
}

/// An ask as answer_ask and revise_ask give it.
#[derive(Default, Serialize)]
pub(crate) struct AskSaid {
    pub ask: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<Integer>,
}

#[derive(Serialize)]
struct ChatListed {
    id: String,
    title: Option<String>,
    state: Option<wire::SessionState>,
    bot: Option<String>,
    cwd: Option<String>,
    model: Option<String>,
    /// Archived: listed so it can be found, said so it isn't taken for a live chat (BaudeInternal#627).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    archived: bool,
}

#[derive(Serialize)]
struct ChatRead {
    session: String,
    messages: Vec<ChatMessage>,
}

#[derive(Serialize)]
struct ChatMessage {
    who: String,
    text: String,
}

#[derive(Serialize)]
struct Hit {
    host: Option<String>,
    #[serde(flatten)]
    hit: wire::SearchChatsReplyHitsItem,
}

#[derive(Serialize)]
struct Missed {
    host: Option<String>,
    error: String,
}

#[derive(Serialize)]
struct Searched {
    hits: Vec<Hit>,
    #[serde(skip_serializing_if = "Option::is_none")]
    missed: Option<Vec<Missed>>,
}

/// A host's subscriptions (its hello's info; got: its accounts list's answer), each with the models it runs.
fn subscriptions_of(info: &wire::Info, got: &wire::AccountsReply) -> R<Vec<Subscription>> {
    if let Some(e) = got.error.as_deref().filter(|e| !e.is_empty()) {
        return Err(Error::value(e));
    }
    let providers = ["claude", "codex", "antigravity"];
    let other: Vec<&str> = info
        .providers
        .iter()
        .flatten()
        .flat_map(|p| p.models.iter().flatten())
        .map(|m| m.value.as_str())
        .collect();
    let mut runs: BTreeMap<&str, Vec<String>> =
        providers.iter().map(|p| (*p, Vec::new())).collect();
    for m in info.models.iter().flatten() {
        if let Some(v) = Some(m.value.clone()).filter(|v| !v.is_empty())
            && !other.contains(&v.as_str())
            && !v.starts_with("agent/")
        {
            let p = if v.starts_with("codex/") {
                "codex"
            } else if v.starts_with("antigravity/") {
                "antigravity"
            } else {
                "claude"
            };
            runs.get_mut(p).unwrap().push(v);
        }
    }
    let defaults = got.defaults.clone().unwrap_or_default();
    let default_of = |p: &str| -> String {
        match p {
            "claude" => defaults.claude.clone(),
            "codex" => defaults.codex.clone(),
            _ => defaults.antigravity.clone(),
        }
        .unwrap_or_default()
    };
    let off = got.disabled.clone().unwrap_or_default();
    let missing = got.missing.clone().unwrap_or_default();
    let has = |p: &str| match p {
        "claude" => got.claude_cli == Some(true) || !runs["claude"].is_empty(),
        "codex" => !missing.contains_key("codex"),
        _ => !missing.contains_key("antigravity") && got.antigravity_cli == Some(true),
    };
    let cli_name = crate::wording::say("subscriptions.cli_default", &[]);
    let mut all: Vec<(String, String, String, String)> = providers
        .iter()
        .filter(|p| has(p))
        .map(|p| {
            (
                String::new(),
                (*p).to_owned(),
                cli_name.clone(),
                "cli".to_owned(),
            )
        })
        .collect();
    all.extend(
        got.accounts
            .iter()
            .flatten()
            .map(|a| (a.id.clone(), tag(&a.provider), a.name.clone(), tag(&a.kind))),
    );
    let last = got.last_usage.clone().unwrap_or_default();
    Ok(all
        .into_iter()
        .map(|(id, provider, name, kind)| {
            let usage_key = if !id.is_empty() {
                id.as_str()
            } else if provider == "claude" {
                ""
            } else {
                provider.as_str()
            };
            let usage = last
                .get(usage_key)
                .map(|reading| {
                    reading
                        .usage
                        .iter()
                        .map(|u| Usage {
                            window: u
                                .key
                                .clone()
                                .filter(|k| !k.is_empty())
                                .unwrap_or_else(|| u.name.clone()),
                            percent: u.percent.clone(),
                            resets: u.resets.clone(),
                            read: reading.read.clone(),
                        })
                        .collect()
                })
                .unwrap_or_default();
            let off_key = if !id.is_empty() {
                id.as_str()
            } else if provider == "codex" || provider == "antigravity" {
                provider.as_str()
            } else {
                ""
            };
            Subscription {
                default: default_of(&provider) == id,
                disabled: off.iter().any(|o| o == off_key),
                models: runs.get(provider.as_str()).cloned().unwrap_or_default(),
                usage,
                id,
                provider,
                name,
                kind,
            }
        })
        .collect())
}

/// An MCP server of tools, each called as call(its tool and arguments), its answer told as JSON or text.
pub(crate) fn serve_tools(
    name: &'static str,
    list: Vec<mcp::Tool>,
    call: impl Fn(&mcp::Arguments) -> R<Told> + Send + Sync + 'static,
) {
    let names: Vec<String> = list.iter().map(|t| t.name.clone()).collect();
    let title = match name {
        "chat" => "Chat",
        "mesh" => "Mesh",
        "emission" => "Emission",
        "multiplex" => "Multiplex",
        other => other,
    };
    mcp::serve(
        name,
        title,
        list,
        Arc::new(move |a: &mcp::Arguments, cancel: Cancel| {
            CALL.with(|c| *c.borrow_mut() = Some(cancel));
            if !names.iter().any(|n| *n == a.tool) {
                return Err(Error::value(format!("no tool {}", a.tool)));
            }
            Ok(Some(call(a)?.content()))
        }),
    );
}

pub(crate) fn serve(
    me: Option<String>,
    socket: Option<PathBuf>,
    meta: bool,
    only: Option<Vec<String>>,
) {
    let mesh = Mesh::new(me, socket, meta, None);
    serve_tools(
        NAME,
        mcp::listed(TOOLS, only.as_deref()),
        move |a| mesh.call(a),
    );
}

/// What a mesh tool says about waiting to be told, which an agent outside the apps (no chat of its own) can't be.
const NOTIFIED: &str = " With wait false, its answer comes to you as a message from it once its turn ends (or what \
                        stopped it, or the permission it waits on).";

/// The mesh's tools and Record's notebooks for an agent outside the apps (`baude-daemon mcp`, baude-mcp): by is who
/// it is, to the chats it messages and on the edits it proposes.
pub(crate) fn serve_outside(socket: Option<PathBuf>, by: String) {
    let mut tools = mcp::listed(TOOLS, None);
    for t in &mut tools {
        t.description = t.description.replace(NOTIFIED, "");
        // (an input's JSON Schema: its properties, but notify, which this agent can't be)
        if let Some(props) = t
            .input_schema
            .get_mut("properties")
            .and_then(Value::as_object_mut)
        {
            props.shift_remove("notify");
        }
    }
    let notebooks = mcp::listed(super::lists::NOTEBOOKS, None);
    let notebook_names: Vec<String> = notebooks.iter().map(|t| t.name.clone()).collect();
    tools.extend(notebooks);
    let mesh = Mesh::new(None, socket, false, Some(by.clone()));
    serve_tools("baude", tools, move |a| {
        if notebook_names.contains(&a.tool) {
            super::notebooks::call(&mesh, &by, a)
        } else {
            mesh.call(a)
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn message_chat_takes_several_sessions() {
        // (BaudeInternal#661: one message to several chats or Bots; one alone stays as it was)
        let many: MessageArgs = crate::given::read(&serde_json::json!({"sessions": ["a", "Bunsen", 3], "text": "hi"})).unwrap();
        assert_eq!(many.sessions, ["a", "Bunsen"]);
        assert!(many.session.is_none());
        let one: MessageArgs = crate::given::read(&serde_json::json!({"session": "a", "text": "hi"})).unwrap();
        assert!(one.sessions.is_empty() && one.wait);
    }

    use super::*;

    fn record(line: &str) -> Option<(String, String, bool)> {
        said_of(&serde_json::from_str::<AgentMsg>(line).unwrap())
    }

    #[test]
    fn claude_codes_own_rows_and_image_notes_are_never_read_as_said() {
        let note = "[Image: original 1900x2269, displayed at 1758x2100. Multiply coordinates by 1.08 to map to original image.]";
        assert_eq!(record(&format!(r#"{{"type":"user","isMeta":true,"message":{{"content":"{note}"}}}}"#)), None);
        assert_eq!(record(r#"{"type":"user","turnCompanion":true,"message":{"content":"x"}}"#), None);
        assert_eq!(record(r#"{"type":"user","isCompactSummary":true,"message":{"content":"x"}}"#), None);
        assert_eq!(
            record(&format!(r#"{{"type":"user","message":{{"content":"{note}\n{note}"}}}}"#)),
            Some(("user".into(), String::new(), false))
        );
        assert_eq!(
            record(&format!(r#"{{"type":"user","message":{{"content":[{{"type":"tool_result","content":"ok"}},{{"type":"text","text":"{note}"}}]}}}}"#)),
            Some(("user".into(), String::new(), true))
        );
        let asked = format!("Can I stop getting stuff like this: {note}");
        assert_eq!(record(&format!(r#"{{"type":"user","message":{{"content":"{asked}"}}}}"#)), Some(("user".into(), asked, false)));
    }

    #[test]
    fn a_wait_that_ran_out_or_heard_nothing_tells_nothing() {
        // (a notify wait's: only a real answer, an ask or a failure is kept to tell the chat that made it)
        let of = || Answered::of("s");
        assert!(of().quiet(), "ended saying nothing");
        assert!(Answered { still_working: Some(true), ..of() }.quiet(), "ran out still working");
        assert!(Answered { answer: Some(Some("  ".into())), ..of() }.quiet());
        assert!(!Answered { answer: Some(Some("Done.".into())), ..of() }.quiet(), "an answer");
        assert!(!Answered { asking: Some("Bash".into()), ..of() }.quiet(), "a permission it waits on");
        assert!(!Answered { exited: Some(Some(1.into())), ..of() }.quiet(), "its agent exited");
        assert!(!Answered { lost: Some(true), ..of() }.quiet(), "lost");
        assert!(!Answered { interrupted: Some("cut"), ..of() }.quiet(), "cut short by a restart");
        assert!(!Answered { error: Some(Failed::Said("no such chat".into())), ..of() }.quiet(), "an error");
        assert!(!Answered { error: Some(Failed::Ended(true)), ..of() }.quiet(), "its turn failed, saying nothing");
    }

    #[test]
    fn transcript_records_are_read_as_said() {
        assert_eq!(
            record(r#"{"type":"user","message":{"content":"hello"}}"#),
            Some(("user".into(), "hello".into(), false))
        );
        assert_eq!(
            record(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"a"},7,{"type":"tool_use"},{"type":"text","text":"b"}]}}"#
            ),
            Some(("assistant".into(), "a\nb".into(), true))
        );
        assert_eq!(
            record(r#"{"type":"system","message":{"content":"x"}}"#),
            None
        );
        assert_eq!(
            record(r#"{"type":"user","message":"odd"}"#),
            Some(("user".into(), String::new(), false))
        );
    }

    #[test]
    fn asks_name_their_tool() {
        let ask: BTreeMap<String, Value> = serde_json::from_str(
            r#"{"type":"control_request","request":{"subtype":"can_use_tool","tool_name":"Bash"}}"#,
        )
        .unwrap();
        assert_eq!(asked_tool(&[read_as(&ask)]), Some("Bash".into()));
        assert_eq!(asked_tool(&[]), None);
    }

    #[test]
    fn answers_keep_their_shape() {
        let named = HostNamed {
            host: Some("h".into()),
            host_name: None,
        };
        let got = serde_json::to_value(Answered::answer("s", "ok", false).on(&named)).unwrap();
        assert_eq!(
            got,
            serde_json::from_str::<Value>(
                r#"{"session":"s","host":"h","answer":"ok","error":false,"host_name":null}"#
            )
            .unwrap()
        );
        let lost = Answered {
            lost: Some(true),
            error: Some(Failed::Said("gone".into())),
            ..Answered::so_far("s", String::new())
        };
        assert_eq!(
            serde_json::to_value(lost).unwrap(),
            serde_json::from_str::<Value>(
                r#"{"session":"s","answer":null,"lost":true,"said_so_far":"","error":"gone"}"#
            )
            .unwrap()
        );
    }

    #[test]
    fn arguments_are_read_as_leniently_as_given() {
        let a: StartArgs = args::read(
            &serde_json::from_str(
                r#"{"prompt":"hi","title":"","wait":0,"notify":null,"timeout_s":"90"}"#,
            )
            .unwrap(),
        )
        .unwrap();
        assert_eq!(
            (a.title, a.wait, a.notify, a.timeout_s),
            (None, false, true, Some(90))
        );
        let bad = args::read::<StartArgs>(
            &serde_json::from_str(r#"{"prompt":"hi","timeout_s":"soon"}"#).unwrap(),
        );
        assert!(bad.is_err_and(|e| e.text.contains("invalid integer")));
    }
}
