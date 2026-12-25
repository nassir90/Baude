//! What a host keeps of each chat: sessions/<id>.json, read at start and written as it changes. Its parts the
//! apps see are the wire's own types; the rest is the host's.

use std::collections::BTreeMap;

use baude_wire::types::{BotOf, BotRef, ChatDraft, ChatQueue, ContextUsage, HeldMessage, TaskRunRef, TurnEnd};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// A field's default where a file has null for it (as older hosts wrote "none").
fn or_default<'de, D: serde::Deserializer<'de>, T: Deserialize<'de> + Default>(d: D) -> Result<T, D::Error> {
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A chat's older rules (some that can't be read: nobody's).
fn old_rules<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<crate::access::old::ChatRules>, D::Error> {
    let given = Value::deserialize(d)?;
    Ok((!given.is_null()).then(|| serde_json::from_value(given).unwrap_or(crate::access::old::ChatRules::One(crate::access::old::Rule::Nobody))))
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// A chat's kept state.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct SessionMeta {
    pub id: String,
    /// The folder its agent runs in.
    #[serde(default, deserialize_with = "or_default")]
    pub cwd: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    /// Its permission mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<String>,
    /// The next launch can differ from the live mode. Persist a safer
    /// choice before asking the agent, in case it exits mid-request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_permission_mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Its first message.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt: Option<String>,
    /// When it was made, epoch seconds.
    #[serde(default, deserialize_with = "or_default")]
    pub created: f64,
    /// When something was last said in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<f64>,
    /// The start's own options for its agent.
    #[serde(default, deserialize_with = "or_default")]
    pub options: StartOptions,
    /// The chat (its agent's id) it was forked from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fork_from: Option<String>,
    /// How long an ask waits before ask_default answers it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_timeout: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask_default: Option<String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub ephemeral: bool,
    /// An ephemeral chat's: how long it's kept once its agent's gone idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grace: Option<f64>,
    /// The chat whose tools started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_key: Option<String>,
    /// A new chat not written in yet.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub draft: bool,
    /// Only listed (a Claude Desktop chat not taken up): never written.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub listed_only: bool,
    /// The subscription account its agent runs under, by program ("": the CLI's own sign-in).
    #[serde(default, deserialize_with = "or_default")]
    pub profiles: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub account_picked: bool,
    /// The accounts picked for it while a turn was going (by program, as profiles): the ones it's on from then, carried
    /// out as its agent's next started (accounts::settle).
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "BTreeMap::is_empty")]
    pub profiles_next: BTreeMap<String, String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub fast: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_by: Option<StartedBy>,
    /// The operator it was started for: whose chat it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    /// The operator whose message began the turn going on, or the last one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_by: Option<String>,
    /// Its agent's profile, or a policy of its own (policy.rs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    #[serde(default, deserialize_with = "crate::policy::kept", skip_serializing_if = "Option::is_none")]
    pub policy: Option<crate::policy::Policy>,
    /// A copy of another chat that only answers questions about it: no tools, whoever asks.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub asks: bool,
    /// What each operator but this machine's own has seen of it (seen, that one's).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub seen_by: BTreeMap<String, TurnEnd>,
    /// And their drafts in its box (composer, that one's).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub drafts: BTreeMap<String, ChatDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task_run: Option<TaskRunKept>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot: Option<BotMeta>,
    /// A Bot's folder under bots/ (its id's if none).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_folder: Option<String>,
    /// The folder a Bot's docs are being moved from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_moving: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_of: Option<BotOf>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub bot_child_done: bool,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub bot_child_reused: bool,
    /// Its head's own tool servers (start's app_tools: Meta's), kept so they're its again as its head attaches after
    /// the host's restarted (apptools.rs keeps who they go to only while it runs).
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub app_tools: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bot_child_archive_at: Option<f64>,
    /// The Shared notebook's chat.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub shared: bool,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub archived: bool,
    /// The id its agent has for it where that's another (a fork's, a rotated Bot's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cli_id: Option<String>,
    /// Its transcript, where its agent writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Its transcript's size as its own agent last left it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub written: Option<u64>,
    /// When the host stopped its agent mid-turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<f64>,
    /// A Bot's: when it was last rotated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rotated: Option<f64>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub rotating: bool,
    /// A rotated Bot's past thread: the Bot it's of; a Bot's: its last past thread.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_of: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_thread: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<TurnEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seen: Option<TurnEnd>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_usage: Option<ContextUsage>,
    /// What its agent said of itself as it started (claude's initialize answer: any JSON it says). Shared, not copied,
    /// as the meta's cloned (the host's tick snapshots every chat's meta each second: BaudeInternal#618), and its parts
    /// with every other chat's that said the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init: Option<crate::agentinit::AgentInit>,
    /// Its composer's text, kept across heads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub composer: Option<ChatDraft>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue: Option<ChatQueue>,
    /// Private authorizations, keyed by queued turn id. Never taken from a head.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub queue_writers: BTreeMap<String, crate::agent_access::Writer>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub queue_paused: bool,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub held: Vec<HeldMessage>,
    /// Its sender store's revision.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_zero")]
    pub senders: u64,
    /// The message uuids taken in from other chats.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub taken: Vec<String>,
    /// The ids of the queued messages taken out of its queue, the last few: one of them added again late (its head
    /// never having heard it was queued) stays out. Not `taken`: the phone's Send now takes one out and sends it.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub dropped: Vec<String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub waits_on: Vec<WaitOn>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub reports: Vec<Report>,
    /// When its host sends it a message to carry on after a usage limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume_at: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resumed: Option<Resumed>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autofix: Option<crate::autofix::Kept>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub autofix_note: Option<String>,
    /// Who may see and use it, past the host's own levels.
    #[serde(default, deserialize_with = "crate::given::each", skip_serializing_if = "Vec::is_empty")]
    pub shares: Vec<crate::access::Share>,
    /// Only they, and whoever may read the host's files.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub only: bool,
    /// The rules an older host kept of it, made shares once (access::shares_of_old_rules) and left as they were.
    #[serde(default, rename = "access", deserialize_with = "old_rules", skip_serializing_if = "Option::is_none")]
    pub old_access: Option<crate::access::old::ChatRules>,
    /// The browser profile, by name, its browser tools drive (start's browser_profile), not its Bot's or the
    /// chats' shared one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub browser_profile: Option<String>,
    /// Claude Desktop's.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub desktop: bool,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub codex_started: bool,
    /// A Bot's routines from before tasks: moved to its tasks once read.
    #[serde(default, deserialize_with = "crate::given::each", skip_serializing_if = "Vec::is_empty")]
    pub routines: Vec<crate::tasks::Routine>,
}

impl SessionMeta {
    /// What an operator has seen of it (None, or this machine's own: seen).
    pub fn seen_of(&self, who: Option<&str>) -> Option<TurnEnd> {
        match who {
            Some(who) => self.seen_by.get(who).cloned(),
            None => self.seen.clone(),
        }
    }

    pub fn set_seen(&mut self, who: Option<&str>, seen: Option<TurnEnd>) {
        match who {
            Some(who) => {
                if let Some(seen) = seen {
                    self.seen_by.insert(who.to_owned(), seen);
                }
            }
            None => self.seen = seen,
        }
    }

    /// A turn's end every operator has seen (it was carried on, or put away).
    pub fn all_seen(&mut self) {
        self.seen = self.ended.clone();
        match &self.ended {
            Some(ended) => self.seen_by.values_mut().for_each(|seen| seen.clone_from(ended)),
            None => self.seen_by.clear(),
        }
    }

    pub fn set_draft(&mut self, who: Option<&str>, draft: ChatDraft) {
        match who {
            Some(who) => {
                self.drafts.insert(who.to_owned(), draft);
            }
            None => self.composer = Some(draft),
        }
    }

    /// An operator's draft in its box.
    pub fn draft_of(&self, who: Option<&str>) -> Option<&ChatDraft> {
        match who {
            Some(who) => self.drafts.get(who),
            None => self.composer.as_ref(),
        }
    }

    /// A rotated Bot's conversation's own (what the Bot doesn't keep once it's carried on afresh).
    pub fn clear_thread(&mut self) {
        self.path = None;
        self.cli_id = None;
        self.title = None;
        self.prompt = None;
        self.said = None;
        self.written = None;
        self.cut = None;
        self.context_usage = None;
        self.codex_started = false;
        self.fork_from = None;
        self.desktop = false;
        self.ended = None;
        self.seen = None;
    }

    /// A Bot's own (what its past thread doesn't take).
    pub fn clear_bot(&mut self) {
        self.bot = None;
        self.autofix = None;
        self.held.clear();
        self.waits_on.clear();
        self.reports.clear();
        self.routines.clear();
        self.task_run = None;
        self.spawned_by = None;
        self.start_key = None;
        self.rotated = None;
        self.last_thread = None;
        self.composer = None;
        self.bot_folder = None;
        self.bot_moving = None;
        self.queue = None;
        self.queue_writers.clear();
    }

    /// The id its agent knows it by.
    pub fn agent_id(&self) -> &str {
        self.cli_id.as_deref().filter(|c| !c.is_empty()).unwrap_or(&self.id)
    }

    /// Its Bot's name, if it's a Bot.
    /// The browser its own profile is, if it was started with one: what its browser tools drive and what it lists.
    pub fn profile_browser(&self) -> Option<BotRef> {
        let named = profile_name(self.browser_profile.as_deref()?)?;
        Some(BotRef { id: format!("profile:{named}"), name: Some(Some(named)) })
    }

    pub fn bot_name(&self) -> Option<&str> {
        self.bot.as_ref().map(|b| b.name.as_str())
    }

    /// Meta (a chat its head runs tools of its own for: start's app_tools) on a local model, which reads and acts
    /// with its tools, and runs no commands.
    pub fn local_meta(&self) -> bool {
        self.app_tools == ["app"] && matches!(crate::sessions::program(self.model.as_deref()), "apple" | "pi")
    }
}

/// The start's options for its agent.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct StartOptions {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub add_dirs: Vec<String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub allowed_tools: Vec<String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub disallowed_tools: Vec<String>,
}

/// Who started a chat (a mesh member's connection, or a task's run's starter).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct StartedBy {
    pub id: String,
    #[serde(default)]
    pub verified: bool,
    /// The operator it acted for then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    /// The operator the chat it was acted for, and the most its tools might do (Origin's).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acting: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub most: Option<crate::access::Level>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub chat: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ours: bool,
    /// That chat: it may always write in itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub session: Option<String>,
}

impl StartedBy {
    pub fn of(origin: &crate::server::Origin) -> Self {
        Self {
            id: origin.member.clone(),
            verified: origin.verified,
            operator: origin.operator.clone(),
            acting: origin.acting.clone(),
            most: origin.most,
            chat: origin.chat,
            ours: origin.ours,
            session: origin.session.clone(),
        }
    }

    /// As a connection of theirs would come now.
    pub fn origin(&self) -> crate::server::Origin {
        crate::server::Origin {
            member: self.id.clone(),
            verified: self.verified,
            operator: self.operator.clone(),
            acting: self.acting.clone(),
            most: self.most,
            chat: self.chat,
            ours: self.ours,
            session: self.session.clone(),
            ..Default::default()
        }
    }
}

/// The task's run that started a chat, and what it's still to tell its Bot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct TaskRunKept {
    #[serde(flatten)]
    pub run: TaskRunRef,
    /// What it said at its turns' ends, not yet given its Bot, oldest first.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<TaskRunSaid>,
    /// Its run's over: nothing more's told its Bot.
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub ended: bool,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub told: bool,
}

/// What a task's run's chat said at a turn's end, for its Bot.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct TaskRunSaid {
    pub id: String,
    pub text: String,
    /// finished, stopped or failed.
    pub over: String,
}

/// A Bot's own: its name and when it became one.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct BotMeta {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since: Option<f64>,
}

/// Its resumes after usage limits that haven't got a turn through, in a row.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Resumed {
    pub n: u32,
    pub at: f64,
}

/// What a chat waits on (its waits_on): another chat's or a subagent's turn.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct WaitOn {
    /// Who asked for the report. The sender shown in the chat is the source, not this writer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<crate::agent_access::Writer>,
    pub session: String,
    /// Its host (None: this one).
    #[serde(default)]
    pub host: Option<String>,
    pub kind: WaitKind,
    #[serde(default)]
    pub text: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub offset: i64,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default, deserialize_with = "or_default")]
    pub until: f64,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub notify: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub skip: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub asked: bool,
    /// The host follows it itself (waits.rs): a notify wait a host before that kept but never followed hasn't this,
    /// and isn't taken up as a host starts (it'd replay a day of old answers: BaudeInternal, 2026-12-17).
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "is_false")]
    pub followed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum WaitKind {
    Chat,
    #[default]
    Subagent,
}

fn no_time(x: &f64) -> bool {
    *x == 0.0
}

/// A report sent to a chat, kept till it's taken in.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Report {
    /// Who asked for the report. The sender shown in the chat is the source, not this writer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<crate::agent_access::Writer>,
    pub id: String,
    pub text: String,
    /// Who sent it (a stored sender).
    #[serde(default)]
    pub sender: Option<baude_wire::types::StoredSender>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// When it's tried again, after its chat couldn't take it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry: Option<f64>,
    /// When it was kept (seconds since 1970; 0: before this was kept).
    #[serde(default, deserialize_with = "or_default", skip_serializing_if = "no_time")]
    pub at: f64,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a JSON value says, nulls, falses, zeros and empties left out (what reads as none either way).
    /// value without what says nothing: a field that's null, false, 0 (or 0.0) or empty, as one left out is read.
    fn said(value: &Value) -> Value {
        match value {
            Value::Object(o) => Value::Object(
                o.iter()
                    .map(|(k, v)| (k.clone(), said(v)))
                    .filter(|(_, v)| !matches!(v, Value::Null | Value::Bool(false)) && v.as_f64() != Some(0.) && !empty(v))
                    .collect(),
            ),
            Value::Array(a) => Value::Array(a.iter().map(said).collect()),
            other => other.clone(),
        }
    }

    fn empty(v: &Value) -> bool {
        v.as_object().is_some_and(|o| o.is_empty()) || v.as_array().is_some_and(|a| a.is_empty())
    }

    /// What each operator wrote and read is their own, and the machine's own operator's is where a host from before
    /// operators looks for it.
    #[test]
    fn drafts_and_whats_read_are_each_operators() {
        let draft = |text: &str| -> ChatDraft { serde_json::from_value(serde_json::json!({"rev": 1, "text": text})).unwrap() };
        let text = |m: &SessionMeta, who| m.draft_of(who).map(|d| serde_json::json!(d)["text"].clone());
        let mut meta = SessionMeta::default();
        meta.set_draft(None, draft("mine"));
        meta.set_draft(Some("sam"), draft("theirs"));
        assert_eq!(text(&meta, None), Some("mine".into()));
        assert_eq!(text(&meta, Some("sam")), Some("theirs".into()));
        assert_eq!(text(&meta, Some("mina")), None);
        assert_eq!(serde_json::json!(meta.composer)["text"], "mine");
        // (a machine with no operator: its user's own)
        assert_eq!(text(&meta, None), Some("mine".into()));

        let end = |uuid: &str| -> TurnEnd { serde_json::from_value(serde_json::json!({"uuid": uuid, "size": 1})).unwrap() };
        meta.ended = Some(end("one"));
        meta.set_seen(Some("sam"), Some(end("one")));
        assert!(meta.seen_of(None).is_none());
        assert_eq!(meta.seen_of(Some("sam")), meta.ended);
    }

    /// Every chat file this machine's host has kept loads, and saved again says all it said (but fields no host
    /// reads: "adopted", "follow_ups").
    #[test]
    fn kept_chats_load_and_save_all_they_say() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let dir = std::env::var_os("BAUDE_TEST_SESSIONS").map_or_else(
            || std::path::Path::new(&home).join(".local/share/baude/server/sessions"),
            std::path::PathBuf::from,
        );
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            let text = std::fs::read_to_string(&path).unwrap();
            let mut was: Value = serde_json::from_str(&text).unwrap();
            for gone in ["adopted", "follow_ups"] {
                was.as_object_mut().unwrap().shift_remove(gone);
            }
            let meta: SessionMeta = serde_json::from_value(was.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert_eq!(said(&serde_json::to_value(&meta).unwrap()), said(&was), "{}", path.display());
        }
    }
}

/// A browser profile's name as it's kept: its words, one space apart, 60 characters at most (None for none).
pub(crate) fn profile_name(asked: &str) -> Option<String> {
    let named: String = crate::text::words(asked).join(" ").chars().take(60).collect();
    (!named.is_empty()).then_some(named)
}

#[cfg(test)]
mod profile_tests {
    use super::*;

    #[test]
    fn a_chats_own_profile_is_its_browser() {
        assert_eq!(profile_name("  Work   stuff "), Some("Work stuff".into()));
        assert_eq!(profile_name("   "), None);
        let meta = SessionMeta { browser_profile: Some("Research".into()), ..Default::default() };
        let own = meta.profile_browser().unwrap();
        assert_eq!((own.id.as_str(), own.name), ("profile:Research", Some(Some("Research".into()))));
        assert!(SessionMeta::default().profile_browser().is_none());
    }
}

/// A chat's meta as its Session keeps it: shared (Arc), so a snapshot of it (the host's tick takes every chat's each
/// second, under its lock) is a pointer, not a copy; written through (as a SessionMeta, by deref) it's copied first
/// only if a snapshot still holds it (copy on write). Read and written as the SessionMeta it is (BaudeInternal#618).
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Shared(std::sync::Arc<SessionMeta>);

impl Shared {
    pub(crate) fn new(meta: SessionMeta) -> Self {
        crate::chats::written();
        Self(std::sync::Arc::new(meta))
    }

    /// The meta as it is now, shared.
    pub(crate) fn shared(&self) -> &std::sync::Arc<SessionMeta> {
        &self.0
    }

    /// The meta as it is now, owned (a copy only if a snapshot holds it too).
    pub(crate) fn into_inner(self) -> SessionMeta {
        std::sync::Arc::unwrap_or_clone(self.0)
    }
}

impl From<SessionMeta> for Shared {
    fn from(meta: SessionMeta) -> Self {
        Self::new(meta)
    }
}

impl std::ops::Deref for Shared {
    type Target = SessionMeta;
    fn deref(&self) -> &SessionMeta {
        &self.0
    }
}

impl std::ops::DerefMut for Shared {
    fn deref_mut(&mut self) -> &mut SessionMeta {
        crate::chats::written();
        std::sync::Arc::make_mut(&mut self.0)
    }
}

impl Serialize for Shared {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(s)
    }
}

impl<'de> Deserialize<'de> for Shared {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        SessionMeta::deserialize(d).map(Self::new)
    }
}

#[cfg(test)]
mod clone_cost {
    /// (by hand: how long the tick's snapshot takes to clone every chat's meta here, a hundred times)
    #[test]
    #[ignore]
    fn clone_cost() {
        let dir = std::path::PathBuf::from(std::env::var("HOME").unwrap()).join(".local/share/baude/server/sessions");
        let metas: Vec<super::SessionMeta> = std::fs::read_dir(dir).unwrap().flatten()
            .filter_map(|e| serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()).collect();
        let t = std::time::Instant::now();
        let mut n = 0usize;
        for _ in 0..100 { for m in &metas { let c = m.clone(); n += c.id.len(); } }
        eprintln!("{} metas, {:?} per tick's deep copy of all ({n})", metas.len(), t.elapsed() / 100);
        let shared: Vec<super::Shared> = metas.into_iter().map(super::Shared::new).collect();
        let t = std::time::Instant::now();
        for _ in 0..100 { for m in &shared { let c = m.clone(); n += c.id.len(); } }
        eprintln!("{} metas, {:?} per tick's snapshot of all, shared ({n})", shared.len(), t.elapsed() / 100);
    }
}

#[cfg(test)]
mod no_tags {
    #[test]
    fn a_chats_old_tags_are_dropped_as_its_kept_again() {
        // (P102: network chats have no tags; one kept with them by an older host loses them as it's saved)
        let kept = serde_json::json!({"id": "a", "cwd": "/w", "tags": ["x", "y"], "title": "T"});
        let meta: super::SessionMeta = serde_json::from_value(kept).unwrap();
        let saved = serde_json::to_value(&meta).unwrap();
        assert!(saved.get("tags").is_none(), "{saved}");
        assert_eq!(saved["id"], "a");
    }
}
