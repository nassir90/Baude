//! What a window does with a chat on its host: start one, attach to it and read its transcript, send it what's
//! typed, change its model, effort, mode or fast mode (and ask its agent what they are), as windowremote.py does.

use baude_wire::types::{
    Accepted, Attach, Attached, Input, Session, Start, Started, Transcript as TranscriptRequest,
    TranscriptReply,
};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::{
    connection::{Client, Error},
    copy::say,
    state::{AppState, HostItem},
};

/// A Bot's (or any chat's) blank child draft (windowremote.agent_draft: P578, P582, P766, P775):
/// host, folder, model, effort, mode and subscription are editable until the first message creates the session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct AgentDraft {
    pub parent: String,
    pub parent_host: String,
    pub host: String,
    pub cwd: Option<String>,
    pub group: Option<String>,
    pub account: Option<String>,
    pub bot_of: Option<Value>,
}

impl AgentDraft {
    pub fn from_parent(parent: &Session, host: &str, host_id: Option<&str>) -> Self {
        let bot_of = if let Some(Some(bot)) = &parent.bot {
            Some(json!({
                "id": parent.id,
                "name": bot.name,
                "host": host_id.unwrap_or(host),
            }))
        } else {
            serde_json::to_value(parent)
                .ok()
                .and_then(|v| v.get("bot_of").filter(|b| b.is_object()).cloned())
        };
        let account = serde_json::to_value(parent)
            .ok()
            .and_then(|v| v["account"]["id"].as_str().map(str::to_owned));
        Self {
            parent: parent.id.clone(),
            parent_host: host.to_owned(),
            host: host.to_owned(),
            cwd: parent.cwd.clone().flatten(),
            group: parent.group.clone().flatten(),
            account,
            bot_of,
        }
    }
}

/// The model, effort, mode and fast mode a chat is started with (or a draft's, till it's started).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatOptions {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub fast: bool,
    /// The effort was picked in this window (on_effort_changed), not read from the chat's listing: what its agent
    /// says it has (get_settings: sync_effort) shown over the listing's, never over a pick.
    pub effort_picked: bool,
    /// The mode picked in this window, likewise: else what its agent said (initialize: sync_mode).
    pub mode_picked: bool,
    /// Optional Bot/parent child draft fields sent on start (P578, P582, P766, P775).
    pub spawned_by: Option<String>,
    pub bot_of: Option<Value>,
    pub account: Option<String>,
    pub group: Option<String>,
}

impl ChatOptions {
    /// A new chat's: claude's own model and effort, its mode not the last one's (default_mode).
    pub fn new_chat() -> Self {
        Self {
            mode: Some(default_mode(None).into()),
            ..Self::default()
        }
    }

    pub fn from_session(chat: &Session) -> Self {
        Self {
            model: chat.model.clone().flatten(),
            effort: chat.effort.clone().flatten(),
            mode: chat.mode.clone().flatten(),
            fast: chat.fast.unwrap_or(false),
            ..Self::default()
        }
    }

    /// The mode shown: picked here, else what the chat's agent said, else the listing's.
    pub fn mode_shown(&self, said: Option<&str>) -> Option<String> {
        if self.mode_picked {
            self.mode.clone()
        } else {
            said.map(str::to_owned).or_else(|| self.mode.clone())
        }
    }

    /// The effort shown: picked here, else what the chat's agent said (said), else the listing's.
    pub fn effort_shown(&self, said: Option<&str>) -> Option<String> {
        if self.effort_picked {
            self.effort.clone()
        } else {
            said.map(str::to_owned).or_else(|| self.effort.clone())
        }
    }

    /// The options once setting is picked: a new model has its own default effort and no fast mode.
    pub fn apply(&mut self, setting: ChatSetting) {
        match setting {
            ChatSetting::Model(value) => {
                self.model = (value != "default").then_some(value);
                self.effort = None;
                self.effort_picked = false;
                self.fast = false;
            }
            ChatSetting::Mode(value) => {
                self.mode = Some(value);
                self.mode_picked = true;
            }
            ChatSetting::Effort(value) => {
                self.effort = Some(value);
                self.effort_picked = true;
            }
            ChatSetting::Fast(value) => self.fast = value,
            ChatSetting::Interrupt => {}
        }
    }
}

/// A change asked of a chat's agent (a control request).
#[derive(Clone, Debug, PartialEq)]
pub enum ChatSetting {
    Model(String),
    Mode(String),
    Effort(String),
    Fast(bool),
    Interrupt,
}

impl ChatSetting {
    /// The control request that asks for it.
    pub fn request(&self) -> Value {
        match self {
            Self::Model(model) => json!({"subtype": "set_model", "model": model}),
            Self::Mode(mode) => json!({"subtype": "set_permission_mode", "mode": mode}),
            Self::Effort(level) => {
                json!({"subtype": "apply_flag_settings", "settings": {"effortLevel": level}})
            }
            Self::Fast(fast) => {
                json!({"subtype": "apply_flag_settings", "settings": {"fastMode": fast}})
            }
            Self::Interrupt => json!({"subtype": "interrupt"}),
        }
    }
}

impl Client {
    /// A new chat in cwd (None: the host's home), with prompt as its first message; with none, a draft, as
    /// windowremote.py starts one when a window opens (what's typed is sent once it's there: send_chat).
    /// attach: Some(answers) attaches this window as it starts (attach_chat's answers), so nothing its first turn
    /// says is missed; None, the window attaches itself later.
    /// A new chat (mine: on this machine's own host process).
    pub async fn start_chat(
        &self,
        cwd: Option<&str>,
        options: &ChatOptions,
        prompt: &str,
        attach: Option<bool>,
        mine: bool,
    ) -> Result<Session, Error> {
        let mut request = json!({"op": "start", "prompt": prompt});
        let fields = request.as_object_mut().unwrap();
        // (this machine's own host process: the agent gets this window's environment, as Python's start gives it)
        if mine {
            fields.insert("env".into(), json!(claude_env()));
        }
        if let Some(answers) = attach {
            fields.insert("attach".into(), json!(true));
            fields.insert("answers".into(), json!(answers));
        }
        if prompt.is_empty() {
            fields.insert("draft".into(), json!(true));
        }
        for (key, value) in [
            ("cwd", cwd),
            ("model", options.model.as_deref()),
            (
                "mode",
                Some(
                    options
                        .mode
                        .as_deref()
                        .unwrap_or(default_mode(options.model.as_deref())),
                ),
            ),
            ("effort", options.effort.as_deref()),
        ] {
            if let Some(value) = value {
                fields.insert(key.into(), json!(value));
            }
        }
        if options.fast {
            fields.insert("fast".into(), json!(true));
        }
        if let Some(parent) = &options.spawned_by {
            fields.insert("spawned_by".into(), json!(parent));
        }
        if let Some(bot_of) = &options.bot_of {
            fields.insert("bot_of".into(), bot_of.clone());
        }
        if let Some(account) = &options.account {
            fields.insert("account".into(), json!(account));
        }
        if let Some(group) = &options.group {
            fields.insert("group".into(), json!(group));
        }
        let reply: Started = self
            .call(&serde_json::from_value::<Start>(request)?)
            .await?;
        reply
            .session
            .ok_or_else(|| Error::Protocol("host started no session".into()))
    }

    /// A chat this machine has a Claude transcript of, that its host has no session for, taken up again by its id with
    /// the window's model, mode and effort (session_missing's adopt), on this machine's own host process.
    pub async fn adopt_chat(&self, session: &str, cwd: &str, options: &ChatOptions) -> Result<Session, Error> {
        let mut request = json!({"op": "start", "adopt": session, "cwd": cwd, "group": "", "env": claude_env(),
                                 "mode": options.mode.as_deref().unwrap_or(default_mode(options.model.as_deref()))});
        let fields = request.as_object_mut().unwrap();
        for (key, value) in [("model", options.model.as_deref()), ("effort", options.effort.as_deref())] {
            if let Some(value) = value {
                fields.insert(key.into(), json!(value));
            }
        }
        let reply: Started = self
            .call(&serde_json::from_value::<Start>(request)?)
            .await?;
        reply
            .session
            .ok_or_else(|| Error::Protocol("host started no session".into()))
    }

    /// The chat attached (its live messages come) and its transcript read. answers: this window answers what the
    /// chat asks (permissions, questions); false, the host leaves those to a window that does. Whether this head may
    /// change the chat (writes: false, its host lets it only read it).
    pub async fn attach_chat(&self, session: &str, answers: bool) -> Result<bool, Error> {
        let attached: Attached = self
            .call(&serde_json::from_value::<Attach>(
                json!({"op": "attach", "session": session, "live": true, "answers": answers}),
            )?)
            .await?;
        self.read_chat(session).await?;
        Ok(attached.writes != Some(false))
    }

    pub async fn detach_chat(&self, session: &str) -> Result<(), Error> {
        self.notify(json!({"op": "detach", "session": session}))
            .await
    }

    /// The chat's transcript read page by page into the host's state (Transcript.chunks).
    pub async fn read_chat(&self, session: &str) -> Result<(), Error> {
        let mut offset = 0;
        loop {
            let frame: TranscriptReply = self
                .call(&serde_json::from_value::<TranscriptRequest>(json!({
                    "op": "transcript", "session": session, "offset": offset, "limit": 1024 * 1024
                }))?)
                .await?;
            match (
                frame.next.as_ref().and_then(baude_wire::Integer::as_i64),
                frame.size.as_ref().and_then(baude_wire::Integer::as_i64),
            ) {
                (Some(next), Some(size)) if next < size && next > offset => offset = next,
                _ => return Ok(()),
            }
        }
    }

    pub(crate) async fn chat_input(&self, session: &str, message: Value) -> Result<(), Error> {
        let _: Accepted = self
            .call(&serde_json::from_value::<Input>(
                json!({"op": "input", "session": session, "msg": message}),
            )?)
            .await?;
        Ok(())
    }

    /// What's typed, sent to the chat with what's attached (images and PDFs, as content blocks after its text).
    pub async fn send_chat_with(
        &self,
        session: &str,
        content: &str,
        attachments: &[crate::inboxask::Attachment],
    ) -> Result<(), Error> {
        if attachments.is_empty() {
            return self.send_chat(session, content).await;
        }
        let mut blocks = vec![json!({"type": "text", "text": content})];
        blocks.extend(attachments.iter().map(crate::inboxask::Attachment::block));
        self.chat_input(
            session,
            json!({
                "type": "user", "uuid": Uuid::new_v4().to_string(),
                "message": {"role": "user", "content": blocks}
            }),
        )
        .await
    }

    /// What's typed, sent to the chat.
    pub async fn send_chat(&self, session: &str, content: &str) -> Result<(), Error> {
        self.chat_input(
            session,
            json!({
                "type": "user", "uuid": Uuid::new_v4().to_string(),
                "message": {"role": "user", "content": content}
            }),
        )
        .await
    }

    /// A control request sent to a chat's agent; gives its request id, for control_reply to find its answer by.
    pub async fn control(&self, session: &str, request: Value) -> Result<String, Error> {
        let request_id = Uuid::new_v4().to_string();
        self.chat_input(
            session,
            json!({"type": "control_request", "request_id": request_id, "request": request}),
        )
        .await?;
        Ok(request_id)
    }

    pub async fn control_chat(
        &self,
        session: &str,
        setting: &ChatSetting,
    ) -> Result<String, Error> {
        self.control(session, setting.request()).await
    }
}

/// The answer to a control request (its response's response), once the agent's given it: read from what the chat's
/// sent since it was attached. None: not yet, or refused.
pub fn control_reply<'a>(
    app: &'a AppState,
    chat: &HostItem,
    request_id: &str,
) -> Option<&'a Value> {
    control_answer(app, chat, request_id)?.ok()
}

/// A control request's answer either way, once given: Ok its response, Err why the agent refused it (its error, maybe
/// empty).
pub fn control_answer<'a>(
    app: &'a AppState,
    chat: &HostItem,
    request_id: &str,
) -> Option<Result<&'a Value, String>> {
    app.hosts
        .remotes
        .get(&chat.host)?
        .transcripts
        .get(&chat.id)?
        .live
        .iter()
        .rev()
        .find_map(|frame| {
            let response = &frame["response"];
            (frame["type"] == "control_response" && response["request_id"] == request_id).then(|| {
                if response["subtype"] == "success" {
                    Ok(&response["response"])
                } else {
                    Err(response["error"].as_str().unwrap_or_default().to_owned())
                }
            })
        })
}

/// What a window asks a chat's agent as it opens it (windowremote.h_control_response): initialize (its models and
/// mode), get_settings (its effort) and get_context_usage (the context bar).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatAsked {
    pub initialize: String,
    pub settings: String,
    pub usage: String,
    /// Its host lets this head only read the chat (attach's writes false): no text box (read_only).
    pub reads_only: bool,
}

/// What the chat's agent said to ChatAsked's requests, so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatSettings {
    pub models: Vec<Value>,
    /// Claude's commands and skills (initialize's commands: the / list's).
    pub commands: Vec<Value>,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub model: Option<String>,
    pub usage: Option<Value>,
}

impl ChatAsked {
    pub async fn ask(client: &Client, id: &str) -> Result<Self, Error> {
        Ok(Self {
            initialize: client.control(id, json!({"subtype": "initialize"})).await?,
            settings: client
                .control(id, json!({"subtype": "get_settings"}))
                .await?,
            usage: client
                .control(id, json!({"subtype": "get_context_usage"}))
                .await?,
            reads_only: false,
        })
    }

    pub fn read(&self, app: &AppState, chat: &HostItem) -> ChatSettings {
        let init = control_reply(app, chat, &self.initialize);
        let applied = control_reply(app, chat, &self.settings).map(|r| &r["applied"]);
        let text = |v: Option<&Value>| {
            v.and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
        };
        ChatSettings {
            models: init
                .and_then(|r| r["models"].as_array())
                .cloned()
                .unwrap_or_default(),
            commands: init
                .and_then(|r| r["commands"].as_array())
                .cloned()
                .unwrap_or_default(),
            mode: text(init.map(|r| &r["current_permission_mode"])),
            effort: text(applied.map(|a| &a["effort"])),
            model: text(applied.map(|a| &a["model"])),
            usage: control_reply(app, chat, &self.usage).cloned(),
        }
    }
}

/// A token count as the context bar says it (chatparts.fmt_tokens): 950, 24.5k, 1.2M.
pub fn fmt_tokens(n: u64) -> String {
    let short = |v: f64| format!("{v:.1}").trim_end_matches(".0").to_owned();
    if n >= 1_000_000 {
        say("tokens.millions", &[("n", short(n as f64 / 1e6).into())])
    } else if n >= 1000 {
        say("tokens.thousands", &[("n", short(n as f64 / 1e3).into())])
    } else {
        n.to_string()
    }
}

/// The context bar's count and fill from get_context_usage's answer ("24k / 200k", 0.12); None: no window known.
pub fn context_count(usage: &Value) -> Option<(String, f64)> {
    let used = usage["totalTokens"].as_u64().unwrap_or(0);
    let total = usage["maxTokens"].as_u64().filter(|t| *t > 0)?;
    let count = say(
        "context_usage.count",
        &[
            ("used", fmt_tokens(used).into()),
            ("total", fmt_tokens(total).into()),
        ],
    );
    Some((count, (used as f64 / total as f64).min(1.0)))
}

/// The mode a new chat starts in, not the last one's (windowdrafts.default_mode): Codex's manual, else auto.
pub fn default_mode(model: Option<&str>) -> &'static str {
    if permission_modes(model).len() == 3 {
        "default"
    } else {
        "auto"
    }
}

/// The permission modes a chat on this model can be in (baudelib.claude.MODES, fewer for Codex and Antigravity):
/// (value, its words in schema/copy mode_effort).
pub fn permission_modes(model: Option<&str>) -> Vec<(&'static str, String)> {
    let model = model.unwrap_or_default();
    let modes: &[(&str, &str)] = if model.starts_with("codex/") || model.contains("-codex") {
        &[
            ("default", "manual"),
            ("auto", "auto"),
            ("bypassPermissions", "codex_bypass"),
        ]
    } else if model.starts_with("antigravity/") {
        &[
            ("default", "manual"),
            ("acceptEdits", "accept_edits"),
            ("plan", "plan"),
            ("auto", "auto"),
            ("bypassPermissions", "bypass"),
        ]
    } else {
        &[
            ("default", "manual"),
            ("acceptEdits", "accept_edits"),
            ("plan", "plan"),
            ("auto", "auto"),
            ("dontAsk", "dont_ask"),
            ("bypassPermissions", "bypass"),
        ]
    };
    modes
        .iter()
        .map(|(value, key)| (*value, say(&format!("mode_effort.{key}"), &[])))
        .collect()
}

/// An effort level's words (schema/copy mode_effort.effort_*); one it doesn't know, as it is.
pub fn effort_label(effort: &str) -> String {
    match effort {
        "off" | "low" | "medium" | "high" | "xhigh" | "max" => {
            say(&format!("mode_effort.effort_{effort}"), &[])
        }
        other => other.to_owned(),
    }
}

/// What a chat's agent started from this window inherits (claude.HOST_SESSION_ENV): this machine's environment, less
/// what would make it another Claude session's (its labels, session id, messaging socket, login refresh).
pub const HOST_SESSION_ENV: &[&str] = &[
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

/// This machine's environment for a chat's agent (claude.claude_env).
pub fn claude_env() -> std::collections::BTreeMap<String, String> {
    std::env::vars()
        .filter(|(k, _)| !HOST_SESSION_ENV.contains(&k.as_str()))
        .collect()
}

/// What a window does with a chat its host answered it has no session for (session_missing).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Missing {
    /// Nothing of it shown and nothing sent (a draft its host dropped): a new chat in its place, the box as it is.
    NewChat,
    /// On this machine, with its Claude transcript here (in cwd): taken up again by its id (adopt_chat), once.
    TakeUp { cwd: String },
    /// Said once in the banner (with New chat), send off, not tried again till its host lists it again.
    Say,
}

/// mine: its host is this machine's; shows_anything: a turn's drawn, or a transcript's viewed; retaken: this window
/// already took it up once (a loss after that is said, not taken up again).
pub fn missing(session: &str, mine: bool, shows_anything: bool, retaken: bool) -> Missing {
    if mine && !shows_anything {
        return Missing::NewChat;
    }
    match crate::disk::find(session).filter(|_| mine && !retaken) {
        Some(found) => Missing::TakeUp {
            cwd: found.cwd.flatten().unwrap_or_else(|| "~".into()),
        },
        None => Missing::Say,
    }
}
