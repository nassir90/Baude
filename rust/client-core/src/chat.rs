//! What a window does with a chat on its host: start one, attach to it and read its transcript, send it what's
//! typed, change its model, effort, mode or fast mode (and ask its agent what they are), as windowremote.py does.

use std::collections::BTreeMap;

use baude_wire::types::{
    Accepted, Attach, AttachOp, Attached, ContextUsage, Detach, DetachOp, Input, InputOp, Session,
    Start, StartOp, Started, Transcript as TranscriptRequest, TranscriptOp, TranscriptReply,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{
    connection::{Client, Error},
    copy::say,
    models::RawModel,
    state::{AppState, HostItem},
};

/// The model, effort, mode and fast mode a chat is started with (or a draft's, till it's started).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatOptions {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub fast: bool,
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
        }
    }

    /// The options once setting is picked: a new model has its own default effort and no fast mode.
    pub fn apply(&mut self, setting: ChatSetting) {
        match setting {
            ChatSetting::Model(value) => {
                self.model = (value != "default").then_some(value);
                self.effort = None;
                self.fast = false;
            }
            ChatSetting::Mode(value) => self.mode = Some(value),
            ChatSetting::Effort(value) => self.effort = Some(value),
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

/// Typed agent control request sent inside a stream-json `control_request` envelope.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "subtype", rename_all = "snake_case")]
pub enum ControlRequest {
    SetModel { model: String },
    SetPermissionMode { mode: String },
    ApplyFlagSettings { settings: FlagSettings },
    Interrupt,
    Initialize,
    GetSettings,
    GetContextUsage,
    StopTask { task_id: String },
}

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FlagSettings {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort_level: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub fast_mode: Option<bool>,
}

impl ChatSetting {
    /// The control request that asks for it.
    pub fn request(&self) -> ControlRequest {
        match self {
            Self::Model(model) => ControlRequest::SetModel {
                model: model.clone(),
            },
            Self::Mode(mode) => ControlRequest::SetPermissionMode { mode: mode.clone() },
            Self::Effort(level) => ControlRequest::ApplyFlagSettings {
                settings: FlagSettings {
                    effort_level: Some(level.clone()),
                    fast_mode: None,
                },
            },
            Self::Fast(fast) => ControlRequest::ApplyFlagSettings {
                settings: FlagSettings {
                    effort_level: None,
                    fast_mode: Some(*fast),
                },
            },
            Self::Interrupt => ControlRequest::Interrupt,
        }
    }
}

#[derive(Serialize)]
struct UserEnvelope<C: Serialize> {
    #[serde(rename = "type")]
    kind: &'static str,
    uuid: String,
    message: UserMessage<C>,
}

#[derive(Serialize)]
struct UserMessage<C: Serialize> {
    role: &'static str,
    content: C,
}

#[derive(Serialize)]
#[serde(untagged)]
enum OutgoingBlock {
    Text {
        #[serde(rename = "type")]
        kind: &'static str,
        text: String,
    },
    Attachment(crate::inboxask::AttachmentBlock),
}

#[derive(Serialize)]
struct ControlEnvelope<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    request_id: &'a str,
    request: &'a ControlRequest,
}

impl Client {
    /// A new chat in cwd (None: the host's home), with prompt as its first message; with none, a draft, as
    /// windowremote.py starts one when a window opens (what's typed is sent once it's there: send_chat).
    /// attach: Some(answers) attaches this window as it starts (attach_chat's answers), so nothing its first turn
    /// says is missed; None, the window attaches itself later.
    pub async fn start_chat(
        &self,
        cwd: Option<&str>,
        options: &ChatOptions,
        prompt: &str,
        attach: Option<bool>,
    ) -> Result<Session, Error> {
        let mode = options
            .mode
            .as_deref()
            .unwrap_or(default_mode(options.model.as_deref()))
            .to_owned();
        let request = Start {
            op: StartOp::Value,
            req: None,
            trace: None,
            browser_profile: None,
            prompt: Some(prompt.to_owned()),
            cwd: cwd.map(str::to_owned),
            model: options.model.clone().map(Some),
            fast: options.fast.then_some(true),
            effort: options.effort.clone().map(Some),
            account: None,
            mode: Some(Some(mode)),
            group: None,
            title: None,
            attach: attach.map(|_| true),
            answers: attach,
            spawned_by: None,
            bot_of: None,
            task_run: None,
            system: None,
            add_dirs: None,
            allowed_tools: None,
            disallowed_tools: None,
            fork_from: None,
            ask_timeout: None,
            ask_default: None,
            draft: prompt.is_empty().then_some(true),
            ephemeral: None,
            adopt: None,
            env: None,
            start_key: None,
            app_tools: None,
            grace: None,
            as_meta: None,
            r#as: None,
            bot: None,
        };
        let reply: Started = self.call(&request).await?;
        reply
            .session
            .ok_or_else(|| Error::Protocol("host started no session".into()))
    }

    /// The chat attached (its live messages come) and its transcript read. answers: this window answers what the
    /// chat asks (permissions, questions); false, the host leaves those to a window that does.
    pub async fn attach_chat(&self, session: &str, answers: bool) -> Result<(), Error> {
        self.attach_chat_from(session, answers, 0).await
    }

    /// Like `attach_chat`, resuming transcript fetch from `start_offset` so already-cached bytes aren't re-transferred.
    pub async fn attach_chat_from(
        &self,
        session: &str,
        answers: bool,
        start_offset: u64,
    ) -> Result<(), Error> {
        let _: Attached = self
            .call(&Attach {
                op: AttachOp::Value,
                req: None,
                trace: None,
                session: session.to_owned(),
                live: Some(true),
                answers: Some(answers),
                app_tools: None,
                always_allow: None,
                env: None,
            })
            .await?;
        self.read_chat_from(session, start_offset).await
    }

    pub async fn detach_chat(&self, session: &str) -> Result<(), Error> {
        self.send(&Detach {
            op: DetachOp::Value,
            req: None,
            trace: None,
            session: session.to_owned(),
        })
        .await
    }

    /// The chat's transcript read page by page into the host's state (Transcript.chunks).
    pub async fn read_chat(&self, session: &str) -> Result<(), Error> {
        self.read_chat_from(session, 0).await
    }

    /// Read a chat's transcript starting at `start_offset` (resuming past already-cached contiguous bytes).
    pub async fn read_chat_from(&self, session: &str, start_offset: u64) -> Result<(), Error> {
        let mut offset = start_offset as i64;
        loop {
            let frame: TranscriptReply = self
                .call(&TranscriptRequest {
                    op: TranscriptOp::Value,
                    req: None,
                    trace: None,
                    session: session.to_owned(),
                    offset: Some(offset.into()),
                    limit: Some((1024 * 1024).into()),
                })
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

    /// Send a typed agent stream-json message as an `Input` wire request.
    pub(crate) async fn send_agent_msg<M: Serialize + Sync>(
        &self,
        session: &str,
        message: &M,
    ) -> Result<(), Error> {
        // Schema Input.request.json `msg` is an open agent stream-json object (`BTreeMap<String, Value>`).
        let msg: BTreeMap<String, serde_json::Value> = match serde_json::to_value(message)? {
            serde_json::Value::Object(map) => map.into_iter().collect(),
            _ => return Err(Error::Protocol("agent input must be an object".into())),
        };
        let _: Accepted = self
            .call(&Input {
                op: InputOp::Value,
                req: None,
                trace: None,
                session: session.to_owned(),
                msg: Some(msg),
                as_agent: None,
                as_meta: None,
                r#as: None,
            })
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
        let mut blocks = vec![OutgoingBlock::Text {
            kind: "text",
            text: content.to_owned(),
        }];
        blocks.extend(
            attachments
                .iter()
                .map(|a| OutgoingBlock::Attachment(a.typed_block())),
        );
        self.send_agent_msg(
            session,
            &UserEnvelope {
                kind: "user",
                uuid: Uuid::new_v4().to_string(),
                message: UserMessage {
                    role: "user",
                    content: blocks,
                },
            },
        )
        .await
    }

    /// What's typed, sent to the chat.
    pub async fn send_chat(&self, session: &str, content: &str) -> Result<(), Error> {
        self.send_agent_msg(
            session,
            &UserEnvelope {
                kind: "user",
                uuid: Uuid::new_v4().to_string(),
                message: UserMessage {
                    role: "user",
                    content,
                },
            },
        )
        .await
    }

    /// A control request sent to a chat's agent; gives its request id, for control_reply to find its answer by.
    pub async fn control(
        &self,
        session: &str,
        request: &ControlRequest,
    ) -> Result<String, Error> {
        let request_id = Uuid::new_v4().to_string();
        self.send_agent_msg(
            session,
            &ControlEnvelope {
                kind: "control_request",
                request_id: &request_id,
                request,
            },
        )
        .await?;
        Ok(request_id)
    }

    pub async fn control_chat(
        &self,
        session: &str,
        setting: &ChatSetting,
    ) -> Result<String, Error> {
        self.control(session, &setting.request()).await
    }
}

#[derive(Deserialize)]
struct ControlResponseEnvelope<T> {
    #[serde(rename = "type")]
    kind: String,
    response: ControlResponseInner<T>,
}

#[derive(Deserialize)]
struct ControlResponseInner<T> {
    subtype: String,
    request_id: String,
    response: T,
}

/// The typed answer to a control request, once the agent's given it: decoded from what the chat's sent since it was
/// attached. None: not yet, or refused.
pub fn control_reply<T: DeserializeOwned>(
    app: &AppState,
    chat: &HostItem,
    request_id: &str,
) -> Option<T> {
    app.hosts
        .remotes
        .get(&chat.host)?
        .transcripts
        .get(&chat.id)?
        .live
        .iter()
        .rev()
        .find_map(|frame| {
            let env: ControlResponseEnvelope<T> = serde_json::from_value(frame.clone()).ok()?;
            (env.kind == "control_response"
                && env.response.subtype == "success"
                && env.response.request_id == request_id)
                .then_some(env.response.response)
        })
}

/// What a window asks a chat's agent as it opens it (windowremote.h_control_response): initialize (its models and
/// mode), get_settings (its effort) and get_context_usage (the context bar).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatAsked {
    pub initialize: String,
    pub settings: String,
    pub usage: String,
}

/// What the chat's agent said to ChatAsked's requests, so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatSettings {
    pub models: Vec<RawModel>,
    pub mode: Option<String>,
    pub effort: Option<String>,
    pub model: Option<String>,
    pub usage: Option<ContextUsage>,
}

#[derive(Default, Deserialize)]
struct InitResponse {
    #[serde(default)]
    models: Vec<RawModel>,
    #[serde(default)]
    current_permission_mode: Option<String>,
}

#[derive(Default, Deserialize)]
struct SettingsResponse {
    #[serde(default)]
    applied: AppliedSettings,
}

#[derive(Default, Deserialize)]
struct AppliedSettings {
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    model: Option<String>,
}

impl ChatAsked {
    pub async fn ask(client: &Client, id: &str) -> Result<Self, Error> {
        Ok(Self {
            initialize: client.control(id, &ControlRequest::Initialize).await?,
            settings: client.control(id, &ControlRequest::GetSettings).await?,
            usage: client.control(id, &ControlRequest::GetContextUsage).await?,
        })
    }

    pub fn read(&self, app: &AppState, chat: &HostItem) -> ChatSettings {
        let init: Option<InitResponse> = control_reply(app, chat, &self.initialize);
        let settings: Option<SettingsResponse> = control_reply(app, chat, &self.settings);
        let non_empty = |s: Option<String>| s.filter(|s| !s.is_empty());
        let (models, mode) = match init {
            Some(init) => (init.models, non_empty(init.current_permission_mode)),
            None => (Vec::new(), None),
        };
        let (effort, model) = match settings {
            Some(s) => (non_empty(s.applied.effort), non_empty(s.applied.model)),
            None => (None, None),
        };
        ChatSettings {
            models,
            mode,
            effort,
            model,
            usage: control_reply(app, chat, &self.usage),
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
pub fn context_count(usage: &ContextUsage) -> Option<(String, f64)> {
    let used = usage
        .total_tokens
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(baude_wire::Integer::as_i64)
        .and_then(|n| u64::try_from(n).ok())
        .unwrap_or(0);
    let total = usage
        .max_tokens
        .as_ref()
        .and_then(Option::as_ref)
        .and_then(baude_wire::Integer::as_i64)
        .and_then(|n| u64::try_from(n).ok())
        .filter(|t| *t > 0)?;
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
