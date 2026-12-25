//! What a window does with a chat on its host: start one, attach to it and read its transcript, send it what's
//! typed, change its model, effort, mode or fast mode (and ask its agent what they are).

use std::collections::BTreeMap;

use baude_wire::types::{
    Accepted, Attach, AttachOp, Attached, ContextUsage, Detach, DetachOp, Input, InputOp, Session,
    Start, StartOp, Transcript as TranscriptRequest, TranscriptOp, TranscriptReply,
};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use uuid::Uuid;

use crate::{
    connection::{Client, Error},
    copy::say,
    models::RawModel,
    state::{AppState, HostItem, LiveKind},
};

/// The model, effort, mode and fast mode a chat is started with (or a draft's, till it's started).
/// A new chat started as another's child (a chat's right-click → New session): told
/// as started by it (spawned_by), so every head lists it under it; a Bot's, or a Bot's child's, started as that Bot's
/// (bot_of); in its group.
#[derive(Clone, Debug, PartialEq)]
pub struct ChildOf {
    /// The parent's host (a child's started there).
    pub host: String,
    pub spawned_by: String,
    pub bot_of: Option<crate::wire::types::StartBotOf>,
    pub group: Option<String>,
    /// The parent's model, effort and subscription, taken by the child.
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account: Option<String>,
}

impl ChildOf {
    /// The new session uses the parent's model and its matching subscription.
    /// Other drafts in the window can be on a different provider.
    pub fn inherit_options(&mut self, options: &mut ChatOptions) {
        if let Some(model) = &self.model {
            if options.model.as_ref() != Some(model) {
                options.apply(ChatSetting::Model(model.clone()));
            }
        } else if options.model.as_deref().and_then(crate::account_picker::program_of).is_some() {
            self.account = None;
        }
        if let Some(effort) = &self.effort {
            options.effort = Some(effort.clone());
        }
    }

    /// Of the chat parent, as its host lists it (None: it doesn't).
    pub fn of(app: &crate::state::AppState, parent: &crate::state::HostItem) -> Option<Self> {
        let remote = app.hosts.remotes.get(&parent.host)?;
        let chat = remote.chats.iter().find(|c| c.id == parent.id)?;
        let host_id = remote.info.as_ref().map(|i| i.id.clone()).filter(|i| !i.is_empty()).unwrap_or_else(|| parent.host.clone());
        let bot_of = match (chat.bot.clone().flatten(), chat.bot_of.clone().flatten()) {
            // (a Bot: its child; a Bot's child: a child of the same Bot)
            (Some(bot), _) => Some(crate::wire::types::StartBotOf {
                id: chat.id.clone(),
                name: Some(bot.name),
                host: Some(host_id),
                additional: Default::default(),
            }),
            (None, Some(of)) if baude_wire::text::is_id(&of.id) => Some(crate::wire::types::StartBotOf {
                id: of.id,
                name: of.name.flatten(),
                host: of.host.flatten().filter(|h| !h.is_empty()).or(Some(host_id)),
                additional: Default::default(),
            }),
            _ => None,
        };
        Some(Self {
            host: parent.host.clone(),
            spawned_by: chat.id.clone(),
            bot_of,
            group: chat.group.clone().flatten(),
            model: chat.model.clone().flatten(),
            effort: chat.effort.clone().flatten(),
            // ("" its CLI's own sign-in: said, not left to the host's default for new chats)
            account: Some(chat.account.clone().flatten().map(|a| a.id).unwrap_or_default()),
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatOptions {
    pub model: Option<String>,
    pub effort: Option<String>,
    pub mode: Option<String>,
    pub fast: bool,
    /// The group a new chat's started in (desktop::new_chat_group); a parent's own, for a child, comes first.
    pub group: Option<String>,
    /// The subscription it's started on, for one replacing a chat that had it; a parent's own, for a child, comes first.
    pub account: Option<String>,
}

/// One unsent session per parent. Text and attachments stay in the window's
/// ordinary per-chat stores so reopening uses the same composer and host draft.
#[derive(Clone, Debug)]
pub struct ChildDraft {
    pub chat: HostItem,
    pub child: ChildOf,
    pub cwd: Option<String>,
    pub options: ChatOptions,
}

#[derive(Default)]
pub struct ChildDrafts(BTreeMap<HostItem, ChildDraft>);

impl ChildDrafts {
    pub fn remember(&mut self, parent: HostItem, draft: ChildDraft) {
        self.0.insert(parent, draft);
    }

    pub fn resume(&self, parent: &HostItem) -> Option<&ChildDraft> {
        self.0.get(parent)
    }

    pub fn parent(&self, chat: &HostItem) -> Option<HostItem> {
        self.0.iter().find(|(_, d)| &d.chat == chat).map(|(p, _)| p.clone())
    }

    /// old is new from now on (the same chat, its host known by another id): as a parent, and as a child.
    pub fn renamed(&mut self, old: &HostItem, new: &HostItem) {
        if let Some(draft) = self.0.remove(old) {
            self.0.insert(new.clone(), draft);
        }
        for draft in self.0.values_mut() {
            if draft.chat == *old {
                draft.chat = new.clone();
                draft.child.host = new.host.clone();
            }
        }
    }

    pub fn account_selected(&mut self, chat: &HostItem, id: &str) {
        if let Some(saved) = self.0.values_mut().find(|d| &d.chat == chat) {
            saved.child.account = Some(id.to_owned());
        }
    }

    pub fn setting(&mut self, chat: &HostItem, setting: ChatSetting) {
        if let Some(saved) = self.0.values_mut().find(|d| &d.chat == chat) {
            if let ChatSetting::Model(model) = &setting {
                if saved.options.model.as_deref().and_then(crate::account_picker::program_of)
                    != crate::account_picker::program_of(model)
                {
                    saved.child.account = None;
                }
                saved.child.model = Some(model.clone());
            }
            saved.options.apply(setting);
        }
    }

    pub fn sent(&mut self, chat: &HostItem) {
        self.0.retain(|_, d| &d.chat != chat);
    }

    /// The draft at chat as it's begun on another host: its parent's, on that host's own subscription. The original's
    /// kept till the start succeeds.
    pub fn moved(&self, chat: &HostItem) -> Option<(HostItem, ChildDraft)> {
        let parent = self.parent(chat)?;
        let mut next = self.resume(&parent)?.clone();
        next.child.account = None;
        Some((parent, next))
    }

    /// Build a replacement without mutating the original until start succeeds.
    pub fn replacement(&self, chat: &HostItem, model: String) -> Option<(HostItem, ChildDraft)> {
        let parent = self.parent(chat)?;
        let mut next = self.resume(&parent)?.clone();
        next.options.apply(ChatSetting::Model(model));
        next.child.account = None;
        next.child.model = next.options.model.clone();
        next.child.effort = None;
        Some((parent, next))
    }
}

/// Nonempty composer copies in last-written order. Host drafts are independent
/// of this window cache and can still be fetched after eviction.
#[derive(Default)]
pub struct DraftCache<T>(std::collections::VecDeque<(HostItem, T)>);

impl<T: AsRef<str>> DraftCache<T> {
    pub fn get(&self, chat: &HostItem) -> Option<&T> {
        self.0.iter().rev().find(|(key, _)| key == chat).map(|(_, text)| text)
    }

    pub fn remove(&mut self, chat: &HostItem) {
        if let Some(i) = self.0.iter().rposition(|(key, _)| key == chat) {
            self.0.remove(i);
        }
    }

    pub fn insert(&mut self, chat: HostItem, text: T) {
        self.remove(&chat);
        if !text.as_ref().is_empty() {
            if self.0.len() == 200 {
                self.0.pop_front();
            }
            self.0.push_back((chat, text));
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &(HostItem, T)> {
        self.0.iter()
    }

    /// What's written for old, new's from now on (the same chat, its host known by another id).
    pub fn renamed(&mut self, old: &HostItem, new: &HostItem) {
        if self.get(new).is_none() && let Some((key, _)) = self.0.iter_mut().rfind(|(key, _)| key == old) {
            *key = new.clone();
        }
    }
}

/// Move only the replaced session's unsent contents after a host switch.
pub fn transfer_draft<T: AsRef<str>, A>(
    drafts: &mut DraftCache<T>,
    attachments: &mut BTreeMap<Option<HostItem>, Vec<A>>,
    old: &HostItem,
    new: &HostItem,
    text: T,
) {
    drafts.remove(old);
    drafts.insert(new.clone(), text);
    if let Some(files) = attachments.remove(&Some(old.clone())) {
        attachments.entry(Some(new.clone())).or_default().extend(files);
    }
}

/// How much of a long chat's transcript is read at a time from its end: its last page shown at once, older ones as
/// it's scrolled up to (a long chat read from its start held the window up while it came, worst over the mesh).
pub const TRANSCRIPT_PAGE: u64 = 512 * 1024;
/// How much of a long chat's end is read as it's opened: a screenful or more, small enough to come at once over the
/// mesh's relay (a few hundred KB a second).
pub const TRANSCRIPT_FIRST: u64 = 128 * 1024;
/// The end of that, asked for by itself first: a few messages, in sight while the rest comes. Each machine on the way
/// takes a page in whole before it passes it on, so a small one is there several times sooner on a slow way.
pub const TRANSCRIPT_NEWEST: u64 = 32 * 1024;

/// A place in a transcript, as its host said it.
pub(crate) fn unsigned(n: &Option<baude_wire::Integer>) -> Option<u64> {
    n.as_ref()?.as_i64()?.try_into().ok()
}

/// What of a chat's transcript is read as it's opened.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FirstRead {
    /// On from what's held.
    On { from: u64 },
    /// Its newest page.
    Newest(Newest),
}

/// A transcript's end: read alone from from, then what's before that back to rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Newest {
    pub from: u64,
    pub rest: u64,
}

impl Newest {
    /// That of a transcript size long.
    pub(crate) fn of(size: u64) -> Newest {
        Newest { from: size.saturating_sub(TRANSCRIPT_NEWEST), rest: size.saturating_sub(TRANSCRIPT_FIRST) }
    }
}

/// Where a chat's transcript is read from as it's opened (any head): one not held yet from its end, its last
/// TRANSCRIPT_FIRST bytes (older pages read as it's scrolled up: read_chat_before); one held, from where what's held
/// ends. Read from its start, a long chat came whole (a hundred MB) before it could be scrolled.
/// anew: it's just been opened, at its end: one grown by more than that since is read as one not held is, not all that
/// came between (what's held stays in sight till then).
pub fn first_read(app: &crate::state::AppState, item: &crate::state::HostItem, anew: bool) -> FirstRead {
    let held = app.hosts.remotes.get(&item.host).and_then(|r| r.transcripts.get(&item.id)).and_then(|t| t.held());
    let newest = newest(app, item);
    match held {
        Some((_, end)) if !anew || end >= newest.rest => FirstRead::On { from: end },
        _ => FirstRead::Newest(newest),
    }
}

/// A chat's newest page, whatever's held of it. (Its size not listed yet: from 0, as an empty one's.)
pub(crate) fn newest(app: &crate::state::AppState, item: &crate::state::HostItem) -> Newest {
    let size = app
        .session(item)
        .and_then(|s| s.size.as_ref())
        .and_then(crate::wire::Integer::as_i64)
        .map_or(0, |n| n.max(0) as u64);
    Newest::of(size)
}

impl ChatOptions {
    /// A new chat's: claude's own model and effort, its mode not the last one's: none picked, so it starts in its
    /// model's (default_mode: Codex's Manual, else Auto), as decided once its model is (BaudeInternal#697: a new
    /// Codex chat started in Auto, the mode fixed before its model was picked).
    pub fn new_chat() -> Self {
        Self::default()
    }

    /// The mode it starts in, or is shown in before one's picked: the one picked, else its model's (default_mode).
    pub fn mode_or_default(&self) -> String {
        let model = self.model.as_deref();
        let Some(mode) = self.mode.as_deref() else { return default_mode(model).into() };
        // Codex and Antigravity map a stale mode from another program to Manual.
        if matches!(mode_program(model), "codex" | "antigravity")
            && !mode_keys(model).iter().any(|(value, _)| *value == mode)
        {
            return "default".into();
        }
        mode.to_owned()
    }

    /// Only a new chat takes the draft choices. A listed chat's missing
    /// settings refer to its own model's defaults.
    pub fn for_header(&self, chat: Option<&Session>, default_model: Option<&str>) -> Self {
        let mut options = chat.map(Self::from_session).unwrap_or_else(|| self.clone());
        if chat.is_some() && options.mode.as_deref().is_none_or(str::is_empty) {
            options.mode = Some("default".into());
        }
        if matches!(options.model.as_deref(), None | Some("" | "default")) {
            options.model = default_model.map(str::to_owned);
        }
        options
    }

    pub fn from_session(chat: &Session) -> Self {
        Self {
            model: chat.model.clone().flatten(),
            effort: chat.effort.clone().flatten(),
            mode: chat.mode.clone().flatten(),
            fast: chat.fast.unwrap_or(false),
            group: None,
            account: None,
        }
    }

    /// The options once setting is picked: a new model has its own default effort and no fast mode.
    pub fn apply(&mut self, setting: ChatSetting) {
        match setting {
            ChatSetting::Model(value) => {
                let model = (value != "default").then_some(value);
                // (a model of another kind (Codex, Antigravity, Claude): a mode picked for the old one isn't one for
                // it, and Auto means another thing there: the new one's own, unless one's picked again)
                if mode_program(model.as_deref()) != mode_program(self.model.as_deref()) {
                    self.mode = None;
                }
                self.model = model;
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

/// The start of a new chat in cwd (None: the host's home), with prompt as its first message; with none, a draft, as
/// one is started when a window opens (what's typed is sent once it's there: send_chat).
/// attach: Some(answers) attaches this window as it starts (attach_chat's answers), so nothing its first turn
/// says is missed; None, the window attaches itself later. child: a child of another chat (ChildOf).
/// Network::start_session makes it, on whichever host.
pub fn start_request(cwd: Option<&str>, options: &ChatOptions, prompt: &str, attach: Option<bool>, child: Option<&ChildOf>) -> Start {
    let mode = options
        .mode
        .as_deref()
        .unwrap_or(default_mode(options.model.as_deref()))
        .to_owned();
    Start {
        op: StartOp::Value,
        req: None,
        trace: None,
        browser_profile: None,
        prompt: Some(prompt.to_owned()),
        cwd: cwd.map(str::to_owned),
        model: options.model.clone().map(Some),
        fast: options.fast.then_some(true),
        effort: options.effort.clone().map(Some),
        account: child.and_then(|c| c.account.clone()).or_else(|| options.account.clone()),
        mode: Some(Some(mode)),
        group: child.and_then(|c| c.group.clone()).or_else(|| options.group.clone().filter(|g| !g.is_empty())).map(Some),
        title: None,
        attach: attach.map(|_| true),
        answers: attach,
        spawned_by: child.map(|c| c.spawned_by.clone()),
        bot_of: child.and_then(|c| c.bot_of.clone()),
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
    SetPermissionMode {
        mode: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        save_for_next_launch: Option<bool>,
    },
    ApplyFlagSettings { settings: FlagSettings },
    Interrupt,
    Initialize,
    GetSettings,
    GetContextUsage,
    StopTask { task_id: String },
    /// A command or subagent running in the foreground moved to the background (Claude Code's Ctrl+B), where it goes
    /// on and the turn takes in what's sent meanwhile.
    BackgroundTasks { tool_use_id: String },
    /// A message of yours and everything after it taken back (claude's rewind; its turn stopped if it's running).
    RewindConversation { target_message_uuid: String, interrupt_if_running: bool },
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
            Self::Mode(mode) => ControlRequest::SetPermissionMode { mode: mode.clone(), save_for_next_launch: None },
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

/// A live attachment and its initial history read travel in parallel. Only
/// a failed attachment means the composer cannot send to this chat.
#[derive(Debug, thiserror::Error)]
pub enum ChatOpenError {
    #[error(transparent)]
    Attach(Error),
    #[error(transparent)]
    History(Error),
}

impl ChatOpenError {
    pub(crate) fn check(attached: Result<(), Error>, history: Result<(), Error>) -> Result<(), Self> {
        attached.map_err(Self::Attach)?;
        history.map_err(Self::History)
    }

    pub fn blocks_send(&self) -> bool {
        matches!(self, Self::Attach(_))
    }
}

#[test]
fn only_a_failed_live_attach_blocks_sending() {
    let both = ChatOpenError::check(Err(Error::Timeout), Err(Error::Closed)).unwrap_err();
    assert!(both.blocks_send());
    assert_eq!(both.to_string(), Error::Timeout.to_string());
    let history = ChatOpenError::check(Ok(()), Err(Error::Closed)).unwrap_err();
    assert!(!history.blocks_send());
    assert_eq!(history.to_string(), Error::Closed.to_string());
    assert!(ChatOpenError::check(Ok(()), Ok(())).is_ok());
}

impl Client {
    /// A conversation this machine keeps, taken up by its host again (it lost it), as it was: its model, effort, mode,
    /// folder, title, group and subscription.
    pub async fn take_up(&self, was: &Session) -> Result<Session, Error> {
        let reply: crate::wire::types::Started = self.call(&Start {
            adopt: Some(was.id.clone()),
            cwd: was.cwd.clone().flatten(),
            model: was.model.clone(),
            effort: was.effort.clone(),
            mode: was.mode.clone(),
            title: Some(was.title.clone().flatten()),
            group: Some(was.group.clone().flatten()),
            ..Default::default()
        }).await?;
        let session = reply.session.ok_or_else(|| Error::Protocol("host took up no session".into()))?;
        // (taken up on the CLI's own sign-in; one it had that's gone since leaves it there, as its header says)
        if let Some(account) = was.account.as_ref().and_then(Option::as_ref).filter(|a| !a.id.is_empty()) {
            let _ = self.call::<_, crate::wire::types::AccountsReply>(&crate::account_picker::use_msg(&was.id, &account.id)).await;
        }
        Ok(session)
    }

    /// The chat attached (its live messages come) and its transcript read. answers: this window answers what the
    /// chat asks (permissions, questions); false, the host leaves those to a window that does.
    pub async fn attach_chat(&self, session: &str, answers: bool) -> Result<(), Error> {
        self.attach_chat_from(session, answers, 0).await
    }

    /// Like `attach_chat`, its transcript read from `start_offset` at the same time as it's attached (neither waits
    /// on the other: over the mesh each is a round trip).
    pub async fn attach_chat_from(
        &self,
        session: &str,
        answers: bool,
        start_offset: u64,
    ) -> Result<(), Error> {
        self.open_chat_from(session, answers, start_offset).await.map_err(|error| match error {
            ChatOpenError::Attach(error) | ChatOpenError::History(error) => error,
        })
    }

    /// Like `attach_chat_from`, retaining which request failed for the chat UI.
    pub async fn open_chat_from(
        &self,
        session: &str,
        answers: bool,
        start_offset: u64,
    ) -> Result<(), ChatOpenError> {
        let (attached, read) = tokio::join!(
            self.attach_only(session, answers),
            self.read_chat_from(session, start_offset)
        );
        ChatOpenError::check(attached, read)
    }

    /// Bind voice tools without rereading history or changing who answers permissions.
    pub(crate) async fn attach_voice_tools(&self, session: &str) -> Result<(), Error> {
        let _: Attached = self.call(&Attach {
            session: session.into(), app_tools: Some(true), answers: Some(false),
            live: Some(true), ..Default::default()
        }).await?;
        Ok(())
    }

    pub async fn attach_app_tools(&self, session: &str) -> Result<(), Error> {
        let (attached, read) = tokio::join!(
            async {
                let _: Attached = self
                    .call(&Attach {
                        op: AttachOp::Value,
                        req: None,
                        trace: None,
                        session: session.to_owned(),
                        live: Some(true),
                        answers: Some(true),
                        app_tools: Some(true),
                        always_allow: None,
                        env: None,
                    })
                    .await?;
                Ok::<(), Error>(())
            },
            self.read_chat(session)
        );
        attached.and(read)
    }

    /// The chat attached (its live messages sent to this window; answers: this window answers what it asks).
    pub(crate) async fn attach_only(&self, session: &str, answers: bool) -> Result<(), Error> {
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
        Ok(())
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

    /// The page of a chat's transcript before `before` (where what's held of it starts): read as it's scrolled up
    /// to, a long chat having been opened at its end (TRANSCRIPT_PAGE).
    /// Its host ends a page at its last whole line: a page whose last line runs on past `before` (an image a tool read,
    /// one line of base64, often over 1 MB) ends where that line starts, short of what's held. What's between is read
    /// on, up to `before` (its host reads the line on to its end), or the line was never held whole and that call
    /// showed no output or picture for good (Call Bot, 2026-12-17).
    pub async fn read_chat_before(&self, session: &str, before: u64) -> Result<(), Error> {
        self.read_page_before(session, before, TRANSCRIPT_PAGE).await
    }

    /// read_chat_before, a page this long.
    pub(crate) async fn read_page_before(&self, session: &str, before: u64, page: u64) -> Result<(), Error> {
        let mut start = before.saturating_sub(page);
        while start < before {
            let got = self.read_transcript(session, start, before - start).await?;
            match unsigned(&got.next) {
                Some(next) if next > start => start = next,
                _ => break,
            }
        }
        Ok(())
    }

    /// Read a chat's transcript starting at `start_offset` (resuming past already-cached contiguous bytes).
    pub async fn read_chat_from(&self, session: &str, start_offset: u64) -> Result<(), Error> {
        self.read_on_from(session, start_offset).await.map(|_| ())
    }

    /// read_chat_from: how far that came, and where the line it starts part way through begins, if it does and its host
    /// says.
    pub(crate) async fn read_on_from(&self, session: &str, start: u64) -> Result<(u64, Option<u64>), Error> {
        let (mut offset, mut line) = (start, None);
        loop {
            let frame = self.read_transcript(session, offset, 1024 * 1024).await?;
            if offset == start {
                line = unsigned(&frame.line);
            }
            match (unsigned(&frame.next), unsigned(&frame.size)) {
                (Some(next), Some(size)) if next < size && next > offset => offset = next,
                (next, _) => return Ok((next.unwrap_or(offset), line)),
            }
        }
    }

    /// One read of a chat's transcript (its host sends whole lines: more than limit, for a line that's longer).
    pub(crate) async fn read_transcript(&self, session: &str, offset: u64, limit: u64) -> Result<TranscriptReply, Error> {
        self.read_part(session, offset, limit, false).await
    }

    /// The page of a chat's transcript that ends at before, no more than that, though it's a piece of a line. Whether its
    /// host sent just that (one from before it could sends on to the line's end).
    pub(crate) async fn read_piece_before(&self, session: &str, before: u64, page: u64) -> Result<bool, Error> {
        let start = before.saturating_sub(page);
        let got = self.read_part(session, start, before - start, true).await?;
        Ok(unsigned(&got.next).is_some_and(|next| next <= before))
    }

    /// The last limit bytes of a transcript, however long it is, on to its end. (Only of a host with Info's agent_pages.)
    pub(crate) async fn read_end(&self, session: &str, limit: u64) -> Result<TranscriptReply, Error> {
        self.read_at(session, -(limit as i64), limit, false).await
    }

    async fn read_part(&self, session: &str, offset: u64, limit: u64, exact: bool) -> Result<TranscriptReply, Error> {
        self.read_at(session, offset as i64, limit, exact).await
    }

    /// session: a chat's id, or a subagent's transcript's (state::agent_transcript).
    async fn read_at(&self, session: &str, offset: i64, limit: u64, exact: bool) -> Result<TranscriptReply, Error> {
        // (a host updated to an older one since: it'd take a subagent's transcript asked for as its chat's)
        if crate::state::of_agent(session).is_some() && !self.agent_pages {
            return Err(Error::Refused { error: "too old to send a subagent's pages".into(), code: None, detail: None });
        }
        let (session, agent) = crate::state::of_agent(session).map_or((session, None), |(chat, file)| (chat, Some(file)));
        self.call(&TranscriptRequest {
            op: TranscriptOp::Value,
            req: None,
            trace: None,
            session: session.to_owned(),
            agent: agent.map(str::to_owned),
            offset: Some(offset.into()),
            limit: Some((limit as i64).into()),
            exact: exact.then_some(true),
        })
        .await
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

    /// What's typed, sent to the chat with what's attached (images and PDFs, as content blocks after its text): the
    /// uuid it was sent with.
    pub async fn send_chat_with(
        &self,
        session: &str,
        content: &str,
        attachments: &[crate::inboxask::Attachment],
    ) -> Result<String, Error> {
        let uuid = Uuid::new_v4().to_string();
        self.send_chat_as(session, &uuid, content, attachments).await?;
        Ok(uuid)
    }

    /// send_chat_with, with the uuid the message already has (outbox).
    pub async fn send_chat_as(
        &self,
        session: &str,
        uuid: &str,
        content: &str,
        attachments: &[crate::inboxask::Attachment],
    ) -> Result<(), Error> {
        if attachments.is_empty() {
            let message = UserMessage { role: "user", content };
            return self.send_agent_msg(session, &UserEnvelope { kind: "user", uuid: uuid.to_owned(), message }).await;
        }
        // (no text block when nothing's written: an empty one is refused)
        let mut blocks = Vec::new();
        if !content.trim().is_empty() {
            blocks.push(OutgoingBlock::Text {
                kind: "text",
                text: content.to_owned(),
            });
        }
        blocks.extend(
            attachments
                .iter()
                .map(|a| OutgoingBlock::Attachment(a.typed_block())),
        );
        let message = UserMessage { role: "user", content: blocks };
        self.send_agent_msg(session, &UserEnvelope { kind: "user", uuid: uuid.to_owned(), message }).await
    }

    /// What's typed, sent to the chat: the uuid it was sent with.
    pub async fn send_chat(&self, session: &str, content: &str) -> Result<String, Error> {
        self.send_chat_with(session, content, &[]).await
    }

    /// A control request sent to a chat's agent; gives its request id, for control_reply to find its answer by.
    pub async fn control(&self, session: &str, request: &ControlRequest) -> Result<String, Error> {
        let request_id = Uuid::new_v4().to_string();
        self.send_control(session, &request_id, request).await?;
        Ok(request_id)
    }

    pub(crate) async fn send_control(&self, session: &str, request_id: &str, request: &ControlRequest) -> Result<(), Error> {
        self.send_agent_msg(session, &ControlEnvelope { kind: "control_request", request_id, request }).await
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
        .filter(|message| message.kind == LiveKind::Answer)
        .find_map(|message| {
            let env: ControlResponseEnvelope<T> = message.read()?;
            (env.response.subtype == "success"
                && env.response.request_id == request_id)
                .then_some(env.response.response)
        })
}

#[derive(Debug, PartialEq)]
pub enum ModeReply {
    Applied,
    NextLaunch,
    Refused(Option<String>),
}

/// Register before sending. A restart can clear the transcript before
/// the next UI refresh, including the answer to an interrupted request.
#[derive(Default)]
pub struct ModeRequests(BTreeMap<String, (String, tokio::sync::oneshot::Sender<ModeReply>)>);

impl ModeRequests {
    pub(crate) fn watch(&mut self, chat: &str, request: &str) -> tokio::sync::oneshot::Receiver<ModeReply> {
        self.0.retain(|_, (_, sender)| !sender.is_closed());
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.0.insert(request.to_owned(), (chat.to_owned(), sender));
        receiver
    }

    pub(crate) fn deliver(&mut self, session: &str, message: &crate::state::LiveMessage) {
        if self.0.is_empty() || message.kind != LiveKind::Answer {
            return;
        }
        #[derive(Deserialize)]
        struct Envelope {
            response: Answer,
        }
        #[derive(Deserialize)]
        struct Answer {
            request_id: String,
            subtype: String,
            error: Option<String>,
            next_permission_mode: Option<String>,
        }
        let Some(Envelope { response: answer }) = message.read() else { return };
        if !self.0.get(&answer.request_id).is_some_and(|(chat, _)| chat == session) {
            return;
        }
        let Some((_, sender)) = self.0.remove(&answer.request_id) else { return };
        let reply = if answer.subtype == "success" {
            ModeReply::Applied
        } else if answer.next_permission_mode.as_deref() == Some("bypassPermissions") {
            ModeReply::NextLaunch
        } else {
            ModeReply::Refused(answer.error.filter(|why| !why.trim().is_empty()))
        };
        let _ = sender.send(reply);
    }
}

#[test]
fn setting_reply_matches_the_agent_request_even_without_a_payload() {
    use crate::state::{DesktopUpdate, HostState};
    let mut host = HostState::default();
    let mut one = host.mode_requests.watch("chat", "one");
    let mut two = host.mode_requests.watch("chat", "two");
    let mut three = host.mode_requests.watch("chat", "three");
    let reply = |session: &str, response| DesktopUpdate::Claude(Box::new(serde_json::from_value(serde_json::json!({
        "op":"claude", "session":session, "msg":{"type":"control_response","response":response}
    })).unwrap()));
    host.apply(reply("other", serde_json::json!({"request_id":"one","subtype":"success"})), false).unwrap();
    assert!(one.try_recv().is_err());
    host.apply(reply("chat", serde_json::json!({"request_id":"two","subtype":"success"})), false).unwrap();
    host.apply(reply("chat", serde_json::json!({"request_id":"one","subtype":"error","error":"not available"})), false).unwrap();
    host.apply(reply("chat", serde_json::json!({"request_id":"three","subtype":"error","next_permission_mode":"bypassPermissions"})), false).unwrap();
    host.transcripts.clear();
    assert_eq!(one.try_recv().unwrap(), ModeReply::Refused(Some("not available".into())));
    assert_eq!(two.try_recv().unwrap(), ModeReply::Applied);
    assert_eq!(three.try_recv().unwrap(), ModeReply::NextLaunch);
    assert!(host.mode_requests.0.is_empty());
}

/// Whether the chat's agent moves a command or subagent it's running to the background when asked: only Claude Code does
/// (background_tasks); Codex, pi and Apple's model have no way to.
pub fn moves_to_background(chat: &Session) -> bool {
    chat.model.as_ref().and_then(Option::as_deref).is_none_or(|m| crate::account_picker::program_of(m) == Some("claude"))
}

/// What came of asking for a call to go to the background.
#[derive(Clone, Debug, PartialEq)]
pub enum ToBackground {
    /// Moved: its card goes on as its call does.
    Moved,
    /// No answer in time: it may have moved all the same.
    Unanswered,
    /// Not moved, and why, in words for the person.
    Not(String),
}

/// How a background_tasks request went, once the agent's answered:
/// Ok, moved; Err(None), nothing to move (it ended, or isn't a task yet: `backgrounded: false`); Err(Some(why)),
/// refused. None: no answer yet.
pub fn background_outcome(app: &AppState, chat: &HostItem, request_id: &str) -> Option<Result<(), Option<String>>> {
    #[derive(Deserialize)]
    struct Envelope {
        response: Inner,
    }
    #[derive(Deserialize)]
    struct Inner {
        subtype: String,
        request_id: String,
        #[serde(default)]
        error: Option<String>,
        #[serde(default)]
        response: Option<Moved>,
    }
    #[derive(Deserialize)]
    struct Moved {
        #[serde(default)]
        backgrounded: Option<bool>,
    }
    app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?.live.iter().rev().filter(|message| message.kind == LiveKind::Answer).find_map(|message| {
        let env: Envelope = message.read()?;
        (env.response.request_id == request_id).then(|| match env.response.subtype.as_str() {
            "success" if env.response.response.and_then(|m| m.backgrounded) == Some(false) => Err(None),
            "success" => Ok(()),
            _ => Err(Some(env.response.error.unwrap_or(env.response.subtype))),
        })
    })
}

/// What a window asks a chat's agent as it opens it: initialize (its models and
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
    pub fast: Option<bool>,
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
    #[serde(default, rename = "fastMode")]
    fast: Option<bool>,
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
        let fast = settings.as_ref().and_then(|s| s.applied.fast);
        let (effort, model) = match settings {
            Some(s) => (non_empty(s.applied.effort), non_empty(s.applied.model)),
            None => (None, None),
        };
        ChatSettings {
            fast,
            models,
            mode,
            effort,
            model,
            usage: control_reply(app, chat, &self.usage),
        }
    }
}

/// A token count as the context bar says it: 950, 24.5k, 1.2M.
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

/// Whether a model's run on your own machines, which costs nothing a token: Apple's, MLX's,
/// Ollama's, or one of those on another host of the mesh (as an agent there, or its mesh endpoint here).
pub fn runs_free(model: &str) -> bool {
    let local = |p: &str| model == p || model.starts_with(&format!("{p}/"));
    if ["apple", "mlx", "ollama", "agent"].iter().any(|p| local(p)) {
        return true;
    }
    model
        .strip_prefix("openai/mesh-")
        .and_then(|rest| rest.split('/').next())
        .and_then(|id| id.rsplit_once('-'))
        .is_some_and(|(member, provider)| {
            !member.is_empty()
                && member.len() <= 8
                && member.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
                && matches!(provider, "ollama" | "mlx" | "apple")
        })
}

/// What a chat's spent, as the status bar says it: $0.0125; a model run on your own machines while it's spent nothing,
/// "$0.00 (local)", so it reads as a price and not as one missing (P264-1).
pub fn cost_text(cost: Option<f64>, model: Option<&str>) -> String {
    if cost.is_none() && model.is_some_and(|m| m.starts_with("codex/")) {
        return say("status_bar.cost_unreported", &[]);
    }
    let cost = cost.unwrap_or(0.0);
    if cost == 0.0 && model.is_some_and(runs_free) {
        return say("status_bar.cost_local", &[]);
    }
    say("status_bar.cost", &[("cost", format!("{cost:.4}").into())])
}

/// The context bar as it's shown: its count, its fill and its tooltip. From get_context_usage's
/// answer: "24k / 200k", the share used, "Context window usage: 12%" and what the tokens are; the window it says is
/// remembered for its model. Before a session's said: the window its model last had, "— / 200k" (P286-1); else "—".
/// A line said at a chat's end, after its conversation, till something's
/// sent to it.
#[derive(Clone, Debug, PartialEq)]
pub enum EndLine {
    /// A restart cut its last turn short: "Cut short by a restart", and Continue.
    Cut,
    /// A usage limit stopped it and its host carries it on once the limit resets: "Resumes at 3:20 PM", and Cancel.
    Resume(String),
}

/// The lines at a chat's end, as its host lists it: cut short, then its resume.
pub fn end_lines(chat: &crate::wire::types::Session) -> Vec<EndLine> {
    let mut out = Vec::new();
    if chat.cut.as_ref().is_some_and(Option::is_some) {
        out.push(EndLine::Cut);
    }
    if let Some(at) = chat.resume_at.clone().flatten().and_then(|n| n.as_f64()) {
        out.push(EndLine::Resume(resume_line(at)));
    }
    out
}

/// Whether a chat's agent has been given nothing yet: a new chat, or one whose first message waits for its
/// subscription. Any program's model may still be picked for it.
pub fn untold(chat: &crate::wire::types::Session) -> bool {
    use crate::wire::types::SessionState::{Waiting, Working};
    chat.draft == Some(true)
        || (chat.size.as_ref().is_some_and(|n| n.as_i64() == Some(0)) && !matches!(chat.state, Some(Working | Waiting)))
}

fn account_resets(chat: &crate::wire::types::Session) -> Option<f64> {
    chat.account_resets.as_ref()?.as_ref()?.as_f64()
}

/// Whether the subscription a chat runs on is used up, as its host says: till its reset, and not once that's passed
/// (as the phone's subscriptionExhausted).
pub fn exhausted(chat: &crate::wire::types::Session) -> bool {
    chat.account_exhausted == Some(true) && !account_resets(chat).is_some_and(|at| at <= crate::when::now())
}

/// What's said of the subscription a chat runs on while it's out on its host (P765, P805): disabled, or exhausted
/// (with when its limit resets, while that's ahead); None while it's usable. What's sent meanwhile waits in the
/// chat's queue on its host and goes once it's back.
/// (Said till its reset: next_reset says when to look again.)
pub fn subscription_out(chat: &crate::wire::types::Session) -> Option<String> {
    let name = chat
        .account
        .clone()
        .flatten()
        .map(|a| a.name)
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| say("subscriptions.cli_default", &[]));
    if exhausted(chat) {
        return Some(match crate::when::resets_in(account_resets(chat)) {
            Some(resets) => say("subscriptions.exhausted_chat", &[("name", name.into()), ("resets", resets.into())]),
            None => say("subscriptions.exhausted_chat_open", &[("name", name.into())]),
        });
    }
    (chat.account_disabled == Some(true)).then(|| say("subscriptions.disabled_chat", &[("name", name.into())]))
}

/// When a chat's host resumes it: "Resumes at 3:20 PM", or "Resumes Tuesday at 3:20 PM" past today
pub fn resume_line(at: f64) -> String {
    let time = crate::when::clock_time(at);
    if crate::when::is_today(at) {
        say("limit_resume.line", &[("time", time.as_str().into())])
    } else {
        say("limit_resume.line_day", &[("day", crate::when::day_name(at).as_str().into()), ("time", time.as_str().into())])
    }
}

/// Whether a chat's conversation is more than its model's window holds (Exhausted):
/// "Context Exhausted" said over its box and its send button off, till a model with a bigger window's picked or the
/// conversation's cleared. Not while a turn runs (its Stop stays), and never for Codex, which compacts the thread
/// before its next turn.
pub fn context_exhausted(usage: Option<&ContextUsage>, model: Option<&str>, busy: bool) -> bool {
    let Some(usage) = usage.filter(|_| !busy) else { return false };
    if model.and_then(crate::account_picker::program_of) == Some("codex") {
        return false;
    }
    let number = |n: &Option<Option<baude_wire::Integer>>| n.as_ref().and_then(Option::as_ref).and_then(baude_wire::Integer::as_i64);
    match (number(&usage.total_tokens), number(&usage.max_tokens)) {
        (Some(used), Some(total)) if total > 0 => used > total,
        _ => false,
    }
}

pub fn context_shown(usage: Option<&ContextUsage>, model: Option<&str>) -> (String, f64, String) {
    // (claude's own default, no model picked: "default")
    let model = Some(model.filter(|m| !m.is_empty()).unwrap_or("default"));
    if let Some(usage) = usage
        && let Some((count, fill)) = context_count(usage)
    {
        let total = usage
            .max_tokens
            .as_ref()
            .and_then(Option::as_ref)
            .and_then(baude_wire::Integer::as_i64)
            .unwrap_or(0);
        if let Some(model) = model {
            windows::remember(model, total);
        }
        let categories: Vec<String> = usage
            .categories
            .iter()
            .flatten()
            .filter(|c| c.tokens.as_i64().unwrap_or(0) > 0 && c.kind.as_ref().and_then(Option::as_deref) != Some("deferred"))
            .map(|c| format!("{}: {}", c.name, fmt_tokens(c.tokens.as_i64().unwrap_or(0).max(0) as u64)))
            .collect();
        let tip = say(
            "context_usage.usage_percent",
            &[
                ("percent", format!("{:.0}%", fill * 100.0).into()),
                ("categories", categories.join("\n").into()),
            ],
        );
        return (count, fill, tip.trim_end().to_owned());
    }
    match model.and_then(windows::said) {
        Some(total) => (
            say("context_usage.window_only", &[("total", fmt_tokens(total).into())]),
            0.0,
            say("context_usage.window_known", &[("total", crate::copy::Arg::Number(total as f64))]),
        ),
        None => (say("context_usage.nothing", &[]), 0.0, say("context_usage.tooltip", &[])),
    }
}

/// The context window each model's sessions last said they had (get_context_usage's maxTokens), by the model's value,
/// for its next session's bar before that one's said: kept in the cache's windows.json.
pub(crate) mod windows {
    use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

    static KEPT: Mutex<Option<BTreeMap<String, u64>>> = Mutex::new(None);

    fn path() -> Option<PathBuf> {
        // (a test's own, not the person's cache)
        #[cfg(test)]
        return Some(std::env::temp_dir().join(format!("baude-windows-test-{}.json", std::process::id())));
        #[cfg(all(not(test), not(target_arch = "wasm32")))]
        {
            use etcetera::BaseStrategy;
            Some(etcetera::choose_base_strategy().ok()?.cache_dir().join("baude/windows.json"))
        }
        #[cfg(all(not(test), target_arch = "wasm32"))]
        None
    }

    fn with<R>(f: impl FnOnce(&mut BTreeMap<String, u64>) -> R) -> R {
        let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
        let map = kept.get_or_insert_with(|| {
            path()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        });
        f(map)
    }

    pub fn said(model: &str) -> Option<u64> {
        with(|m| m.get(model).copied())
    }

    /// said, else what its provider lists it with (listed), else what such models usually hold.
    pub fn likely(model: &str, listed: Option<u64>) -> Option<u64> {
        said(model).or(listed).or(match crate::models::runs_on(model) {
            "pi" => Some(32_768),
            "apple" => Some(4_096),
            _ => None,
        })
    }

    pub fn remember(model: &str, tokens: i64) {
        let Ok(tokens) = u64::try_from(tokens) else { return };
        if model.is_empty() || tokens == 0 || said(model) == Some(tokens) {
            return;
        }
        let all = with(|m| {
            m.insert(model.to_owned(), tokens);
            m.clone()
        });
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(p) = path() {
            let _ = std::fs::create_dir_all(p.parent().unwrap_or(&p));
            if let Ok(bytes) = serde_json::to_vec(&all) {
                let _ = crate::files::write_atomic(&p, &bytes);
            }
        }
        let _ = all;
    }
}

#[cfg(test)]
mod status_tests {
    use super::*;

    #[test]
    fn codex_fast_controls_do_not_overwrite_effort_or_assume_a_price() {
        let session: Session = serde_json::from_value(serde_json::json!({
            "id":"a", "model":"codex/default", "effort":"high", "fast":true
        })).unwrap();
        let mut options = ChatOptions::from_session(&session);
        assert!(options.fast);
        for fast in [false, true] {
            options.apply(ChatSetting::Fast(fast));
            assert_eq!(options.fast, fast);
            assert_eq!(options.effort.as_deref(), Some("high"));
            let control = serde_json::to_value(ChatSetting::Fast(fast).request()).unwrap();
            assert_eq!(control["settings"], serde_json::json!({"fastMode":fast}));
        }
        let applied: SettingsResponse = serde_json::from_value(serde_json::json!({
            "applied":{"fastMode":true,"model":"codex/default"}
        })).unwrap();
        assert_eq!(applied.applied.fast, Some(true));
        assert_eq!(cost_text(None, options.model.as_deref()), say("status_bar.cost_unreported", &[]));
        assert_eq!(cost_text(Some(0.125), options.model.as_deref()), "$0.1250");
        options.apply(ChatSetting::Model("codex/other".into()));
        assert!(!options.fast);
    }

    #[test]
    fn local_models_run_free() {
        assert!(runs_free("ollama/qwen3:8b"));
        assert!(runs_free("agent/studio/mlx"));
        assert!(runs_free("openai/mesh-ab12cd-ollama/llama3"));
        assert!(!runs_free("openai/work/gpt-6"));
        assert!(!runs_free("claude-opus-5-5"));
        assert_eq!(cost_text(Some(0.0), Some("ollama/qwen3:8b")), say("status_bar.cost_local", &[]));
        assert_ne!(cost_text(Some(0.0), Some("claude-opus-5-5")), say("status_bar.cost_local", &[]));
    }

    #[test]
    fn smaller_windows_only_block_idle_chats_over_the_limit() {
        let usage = |limit: u64| -> ContextUsage {
            serde_json::from_value(serde_json::json!({
                "totalTokens": 50000, "maxTokens": limit,
            }))
            .unwrap()
        };
        let model = Some("claude-opus-5-5");
        let small = usage(40000);
        assert!(context_exhausted(Some(&small), model, false));
        assert_eq!(context_count(&small).unwrap(), ("50k / 40k".into(), 1.0));
        assert!(!context_exhausted(Some(&small), model, true));
        assert!(!context_exhausted(Some(&small), Some("codex/gpt-5"), false));
        for limit in [0, 50000, 200000] {
            assert!(!context_exhausted(Some(&usage(limit)), model, false));
        }
        assert!(!context_exhausted(None, model, false));
    }

    #[test]
    fn the_context_bar_says_its_share_and_its_models_window_before_it_s_said() {
        let usage: ContextUsage = serde_json::from_value(serde_json::json!({
            "totalTokens": 50000, "maxTokens": 200000,
            "categories": [{"name": "Messages", "tokens": 30000}, {"name": "Tools", "tokens": 20000},
                           {"name": "Deferred", "tokens": 5, "kind": "deferred"}]
        }))
        .unwrap();
        let model = format!("test-model-{}", std::process::id());
        let (count, fill, tip) = context_shown(Some(&usage), Some(&model));
        assert_eq!(count, "50k / 200k");
        assert!((fill - 0.25).abs() < 1e-9);
        assert!(tip.contains("25%") && tip.contains("Messages: 30k") && !tip.contains("Deferred"));
        // (its next session's, before it says: the window it had)
        let (count, fill, _) = context_shown(None, Some(&model));
        assert_eq!((count.as_str(), fill), ("— / 200k", 0.0));
        assert_eq!(context_shown(None, Some("never-seen-model")).0, "—");
    }
}

fn mode_program(model: Option<&str>) -> &'static str {
    let value = model.unwrap_or_default();
    // Preserve older unqualified Codex IDs. An explicit provider wins.
    if !value.contains('/') && value.contains("-codex") {
        "codex"
    } else {
        crate::models::program(value)
    }
}

/// The mode a new chat starts in, not the last one's: Codex's manual, else auto.
pub fn default_mode(model: Option<&str>) -> &'static str {
    if mode_program(model) == "codex" {
        "default"
    } else {
        "auto"
    }
}

/// The program determines the available modes, even when another program's
/// name occurs inside a model ID. Keep the keys untranslated until display.
fn mode_keys(model: Option<&str>) -> &'static [(&'static str, &'static str)] {
    let program = mode_program(model);
    if program == "codex" {
        &[
            ("default", "manual"),
            ("auto", "auto"),
            ("bypassPermissions", "codex_bypass"),
        ]
    } else if program == "antigravity" {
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
    }
}

fn mode_label(key: &str) -> String {
    say(&format!("mode_effort.{key}"), &[])
}

/// The closed picker needs only the current mode's label.
pub fn permission_mode_label(model: Option<&str>, mode: &str) -> Option<String> {
    mode_keys(model).iter().find(|(value, _)| *value == mode).map(|(_, key)| mode_label(key))
}

pub fn permission_modes(model: Option<&str>) -> Vec<(&'static str, String)> {
    mode_keys(model).iter().map(|(value, key)| (*value, mode_label(key))).collect()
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

/// What a chat says once setting's its own: a model by its name as it's listed, another program's a new conversation
/// (a Bot's; one with something said in it can't be carried on by another).
pub fn setting_note(setting: &ChatSetting, was: Option<&str>, models: &crate::models::ModelChoices) -> Option<(String, bool)> {
    let of = |key: &str, name: &str, said: String| say(key, &[(name, said.as_str().into())]);
    Some(match setting {
        ChatSetting::Model(value) => {
            let new = crate::models::program(value) != crate::models::program(was.unwrap_or_default());
            let name = models.find(Some(value)).map_or_else(|| value.clone(), |m| m.label.clone());
            (of(if new { "chat_header.model_note_new" } else { "chat_header.model_note" }, "name", name), new)
        }
        ChatSetting::Effort(level) => (of("chat_header.effort_note", "label", effort_label(level)), false),
        ChatSetting::Mode(mode) => {
            let label = permission_mode_label(was, mode).unwrap_or_else(|| mode.clone());
            (of("chat_header.mode_note", "mode", label), false)
        }
        ChatSetting::Fast(on) => (say(if *on { "chat_header.fast_on" } else { "chat_header.fast_off" }, &[]), false),
        ChatSetting::Interrupt => return None,
    })
}

/// What's done to a chat from its row's menu: renamed, archived or brought back, its turn
/// stopped, or moved to the trash, by its host.
impl Client {
    pub async fn rename_chat(&self, session: &str, title: &str) -> Result<(), Error> {
        let _: baude_wire::types::Renamed = self
            .call(&baude_wire::types::Rename { session: session.to_owned(), title: Some(title.to_owned()), ..Default::default() })
            .await?;
        Ok(())
    }

    pub async fn archive_chat(&self, session: &str, archived: bool) -> Result<(), Error> {
        let session = session.to_owned();
        if archived {
            let _: baude_wire::types::Archived =
                self.call(&baude_wire::types::Archive { session, ..Default::default() }).await?;
        } else {
            let _: baude_wire::types::Unarchived =
                self.call(&baude_wire::types::Unarchive { session, ..Default::default() }).await?;
        }
        Ok(())
    }

    pub async fn stop_chat(&self, session: &str) -> Result<(), Error> {
        let _: baude_wire::types::Stopped =
            self.call(&baude_wire::types::Stop { session: session.to_owned(), ..Default::default() }).await?;
        Ok(())
    }

    /// Moved to the trash on its host (its agent stopped first): the folder it went to instead, if there was no trash
    /// there to take it.
    pub async fn trash_chat(&self, session: &str) -> Result<Option<String>, Error> {
        let trashed: baude_wire::types::Deleted =
            self.call(&baude_wire::types::Delete { session: session.to_owned(), ..Default::default() }).await?;
        Ok(trashed.kept_in)
    }

    /// A chat made a Bot, its name and picture changed, or (None) turned back into a chat: its host's answer.
    pub async fn set_bot(&self, session: &str, bot: Option<baude_wire::types::BotFields>) -> Result<(), Error> {
        let _: baude_wire::types::BotSetReply =
            self.call(&baude_wire::types::Bot { session: session.to_owned(), bot: Some(bot), ..Default::default() }).await?;
        Ok(())
    }

    /// A Bot's conversation archived as a past thread and the Bot carried on afresh (demote: that conversation a
    /// chat of its own under it); anyway: even while it's listed as running something.
    pub async fn rotate_bot(&self, session: &str, demote: bool, anyway: bool) -> Result<(), Error> {
        let _: baude_wire::types::Rotated = self
            .call(&baude_wire::types::Rotate {
                session: session.to_owned(),
                demote: demote.then_some(Some(true)),
                anyway: anyway.then_some(Some(true)),
                ..Default::default()
            })
            .await?;
        Ok(())
    }

    /// A Bot's finished child kept off its archive clock.
    pub async fn persist_chat(&self, session: &str) -> Result<(), Error> {
        let _: baude_wire::types::Persisted =
            self.call(&baude_wire::types::Persist { session: session.to_owned(), ..Default::default() }).await?;
        Ok(())
    }

    /// Move under a same-host parent, or to the root with an empty parent ID.
    pub async fn nest_chat(&self, session: &str, under: &str) -> Result<(), Error> {
        let _: baude_wire::types::Nested = self
            .call(&baude_wire::types::Nest { session: session.to_owned(), under: under.to_owned(), ..Default::default() })
            .await?;
        Ok(())
    }
}

#[cfg(test)]
mod child_tests {
    use super::*;
    use crate::state::{AppState, HostItem};
    use crate::wire::types::Session;

    #[test]
    fn a_child_is_spawned_by_its_parent_and_a_bots_is_the_bots() {
        let bot_id = "11111111-1111-1111-1111-111111111111";
        let mut app = AppState::default();
        let bot: Session = serde_json::from_value(serde_json::json!({"id": bot_id, "bot": {"name": "Baude"}, "group": "Work"})).unwrap();
        let kid: Session = serde_json::from_value(serde_json::json!({"id": "kid", "bot_of": {"id": bot_id, "name": "Baude"}})).unwrap();
        let plain: Session = serde_json::from_value(serde_json::json!({"id": "plain"})).unwrap();
        let mut remote = crate::hosts::Remote::new(0, "h".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        remote.chats = vec![bot, kid, plain];
        app.hosts.remotes.insert("h".into(), remote);
        let of = |id: &str| ChildOf::of(&app, &HostItem { host: "h".into(), id: id.into() }).unwrap();
        let b = of(bot_id);
        assert_eq!(b.spawned_by, bot_id);
        assert_eq!(b.bot_of.as_ref().map(|o| o.id.as_str()), Some(bot_id));
        // (P695: the Bot's own host named, so its docs and tools are found from any host the chat's started on)
        assert_eq!(b.bot_of.as_ref().and_then(|o| o.host.as_deref()), Some("h"));
        assert_eq!(b.bot_of.as_ref().and_then(|o| o.name.as_deref()), Some("Baude"));
        assert_eq!(b.host, "h", "started on the Bot's own host");
        assert_eq!(b.group.as_deref(), Some("Work"));
        let k = of("kid");
        assert_eq!(k.spawned_by, "kid");
        assert_eq!(k.bot_of.as_ref().map(|o| o.id.as_str()), Some(bot_id));
        let p = of("plain");
        assert_eq!(p.spawned_by, "plain");
        assert!(p.bot_of.is_none());
        assert_eq!(p.account.as_deref(), Some(""), "the CLI's own sign-in, said");
    }

    #[test]
    fn a_bot_on_another_host_is_named_by_that_hosts_own_id() {
        // (P695: the host's id from its info, not the key it's connected by, so the Bot's found from any host)
        let bot_id = "22222222-2222-2222-2222-222222222222";
        let mut app = AppState::default();
        let bot: Session = serde_json::from_value(serde_json::json!({"id": bot_id, "bot": {"name": "Far"}})).unwrap();
        let mut remote = crate::hosts::Remote::new(0, "far-key".into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
        remote.chats = vec![bot];
        let info = serde_json::from_value(serde_json::json!({"id": "far-host-id"}));
        let Ok(info) = info else { return eprintln!("(Info needs more fields: {info:?})") };
        remote.info = Some(info);
        app.hosts.remotes.insert("far-key".into(), remote);
        let of = ChildOf::of(&app, &HostItem { host: "far-key".into(), id: bot_id.into() }).unwrap();
        assert_eq!(of.host, "far-key", "started there, by its connection");
        assert_eq!(of.bot_of.as_ref().and_then(|o| o.host.as_deref()), Some("far-host-id"));
    }
}

#[cfg(test)]
mod mode_tests {
    use super::*;

    #[test]
    fn antigravity_mode_picker_follows_the_program() {
        let model = "antigravity/demo-codex";
        let modes = permission_modes(Some(model));
        let values = modes.iter().map(|(value, _)| *value).collect::<Vec<_>>();
        assert_eq!(values, ["default", "acceptEdits", "plan", "auto", "bypassPermissions"]);
        for (mode, label) in &modes {
            assert_eq!(permission_mode_label(Some(model), mode).as_ref(), Some(label));
        }
        let mut draft = ChatOptions::new_chat();
        draft.apply(ChatSetting::Model(model.into()));
        assert_eq!(draft.mode_or_default(), "auto");
        draft.apply(ChatSetting::Mode("plan".into()));
        draft.apply(ChatSetting::Model("antigravity/default".into()));
        assert_eq!(draft.mode_or_default(), "plan");
        draft.mode = Some("dontAsk".into());
        assert_eq!(draft.mode_or_default(), "default");
        draft.apply(ChatSetting::Model("codex/demo".into()));
        assert_eq!(draft.mode, None);
        assert_eq!(draft.mode_or_default(), "default");
        assert!(permission_mode_label(Some("codex/demo"), "plan").is_none());
        assert!(permission_mode_label(Some("openai/demo-codex"), "dontAsk").is_some());
        assert_eq!(default_mode(Some("gpt-5-codex")), "default");
    }

    /// BaudeInternal#697: a new chat's mode is its model's (Codex's Manual, Claude's Auto), not fixed before its
    /// model's picked; a model of another kind drops a mode picked for the old one.
    #[test]
    fn a_new_chat_starts_in_its_models_mode() {
        let mut draft = ChatOptions::new_chat();
        assert_eq!(draft.mode, None);
        assert_eq!(draft.mode_or_default(), "auto");
        draft.apply(ChatSetting::Model("codex/gpt-6.3-astra".into()));
        assert_eq!(draft.mode_or_default(), "default");
        draft.apply(ChatSetting::Mode("bypassPermissions".into()));
        draft.apply(ChatSetting::Model("codex/o3".into()));
        assert_eq!(draft.mode.as_deref(), Some("bypassPermissions"), "kept on a model of the same kind");
        draft.apply(ChatSetting::Model("opus".into()));
        assert_eq!(draft.mode, None);
        assert_eq!(draft.mode_or_default(), "auto");
        draft.apply(ChatSetting::Mode("acceptEdits".into()));
        draft.apply(ChatSetting::Model("codex/default".into()));
        assert_eq!(draft.mode_or_default(), "default");
    }
}

/// The soonest a subscription's exhaustion among chats resets, ahead of now (seconds since 1970): when what
/// subscription_out says of them changes by itself.
pub fn next_reset<'a>(chats: impl IntoIterator<Item = &'a crate::wire::types::Session>) -> Option<f64> {
    let now = crate::when::now();
    chats
        .into_iter()
        .filter(|c| c.account_exhausted == Some(true))
        .filter_map(|c| c.account_resets.clone().flatten().and_then(|n| n.as_f64()))
        .filter(|&at| at > now)
        .reduce(f64::min)
}

#[cfg(test)]
mod subscription_out_tests {
    use super::{EndLine, end_lines, subscription_out};
    use crate::wire::types::Session;

    fn chat(json: serde_json::Value) -> Session {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn cut_and_scheduled_resume_clear_independently() {
        let mut session = chat(serde_json::json!({"id":"chat", "cut":123, "resume_at":456}));
        assert!(matches!(end_lines(&session).as_slice(), [EndLine::Cut, EndLine::Resume(_)]));
        session.resume_at = Some(None);
        assert_eq!(end_lines(&session), [EndLine::Cut]);
        session.cut = Some(None);
        assert!(end_lines(&session).is_empty());
    }

    #[test]
    fn a_chat_whose_subscription_is_out_says_so() {
        let ahead = crate::when::now() + 2. * 3600. + 120.;
        let out = subscription_out(&chat(serde_json::json!({"id": "a", "account_exhausted": true, "account_resets": ahead,
            "account": {"id": "w", "provider": "claude", "name": "Work", "kind": "folder"}})))
        .unwrap();
        assert!(out.starts_with("Subscription Work is exhausted, resets in 2"), "{out}");
        assert_eq!(
            subscription_out(&chat(serde_json::json!({"id": "a", "account_exhausted": true}))).as_deref(),
            Some("Subscription CLI default is exhausted")
        );
        // (its reset passed: nothing said)
        let past = crate::when::now() - 60.;
        assert!(subscription_out(&chat(serde_json::json!({"id": "a", "account_exhausted": true, "account_resets": past}))).is_none());
        assert_eq!(
            subscription_out(&chat(serde_json::json!({"id": "a", "account_disabled": true,
                "account": {"id": "w", "provider": "claude", "name": "Work", "kind": "folder"}}))).as_deref(),
            Some("Subscription Work is disabled")
        );
        assert!(subscription_out(&chat(serde_json::json!({"id": "a"}))).is_none());
        // (disabled, its exhaustion's reset passed: disabled said)
        assert_eq!(
            subscription_out(&chat(serde_json::json!({"id": "a", "account_disabled": true, "account_exhausted": true,
                "account_resets": past}))).as_deref(),
            Some("Subscription CLI default is disabled")
        );
    }
}

#[cfg(test)]
mod child_draft_tests {
    use super::*;
    fn item(host: &str, id: &str) -> HostItem { HostItem { host: host.into(), id: id.into() } }

    fn setup() -> (ChildDrafts, HostItem, HostItem) {
        let parent = item("here", "parent");
        let chat = item("here", "draft");
        let mut saved = ChildDrafts::default();
        saved.remember(parent.clone(), ChildDraft {
            chat: chat.clone(),
            child: ChildOf {
                host: parent.host.clone(), spawned_by: parent.id.clone(),
                bot_of: Some(crate::wire::types::StartBotOf {
                    host: Some("host-id".into()), id: parent.id.clone(), name: None, additional: Default::default(),
                }),
                group: Some("work".into()), model: Some("opus".into()), effort: None, account: Some("local".into()),
            },
            cwd: Some("/work".into()),
            options: ChatOptions { model: Some("opus".into()), fast: true, ..Default::default() },
        });
        (saved, parent, chat)
    }

    #[test]
    fn child_uses_its_own_model_and_latest_successful_subscription() {
        let (mut saved, parent, chat) = setup();
        let mut child = saved.resume(&parent).unwrap().child.clone();
        let mut options = ChatOptions {
            model: Some("codex/gpt".into()), fast: true, effort: Some("high".into()), ..Default::default()
        };
        child.inherit_options(&mut options);
        assert!(!options.fast);
        assert!(options.effort.is_none());
        assert_eq!(options.model.as_deref(), Some("opus"));
        assert_eq!(child.account.as_deref(), Some("local"));
        saved.account_selected(&chat, "work");
        saved.setting(&chat, ChatSetting::Model("sonnet".into()));
        assert_eq!(saved.resume(&parent).unwrap().child.account.as_deref(), Some("work"));
        saved.account_selected(&chat, "");
        assert_eq!(saved.resume(&parent).unwrap().child.account.as_deref(), Some(""));
        saved.setting(&chat, ChatSetting::Model("codex/gpt".into()));
        assert!(saved.resume(&parent).unwrap().child.account.is_none());
    }

    #[test]
    fn same_host_keeps_the_composer_and_parent() {
        let (mut saved, parent, chat) = setup();
        let text = BTreeMap::from([(chat.clone(), "unsent")]);
        saved.setting(&chat, ChatSetting::Model("sonnet".into()));
        let next = saved.resume(&parent).unwrap();
        assert_eq!(text[&next.chat], "unsent");
        assert_eq!(next.options.model.as_deref(), Some("sonnet"));
        assert_eq!(next.child.spawned_by, parent.id);
        assert_eq!(next.child.bot_of.as_ref().unwrap().host.as_deref(), Some("host-id"));
    }

    #[test]
    fn a_chat_whose_hosts_known_by_another_id_keeps_what_was_written() {
        let at = |host: &str, id: &str| HostItem { host: host.into(), id: id.into() };
        let mut drafts = DraftCache::default();
        drafts.insert(at("old", "a"), "half a thought");
        drafts.insert(at("old", "b"), "another");
        drafts.renamed(&at("old", "a"), &at("new", "a"));
        assert_eq!((drafts.get(&at("new", "a")), drafts.get(&at("old", "a"))), (Some(&"half a thought"), None));
        // (never over what's written there already)
        drafts.insert(at("new", "b"), "newer");
        drafts.renamed(&at("old", "b"), &at("new", "b"));
        assert_eq!(drafts.get(&at("new", "b")), Some(&"newer"));
    }

#[test]
    fn draft_cache_keeps_the_last_200_nonempty_chats_by_host() {
        let mut drafts = DraftCache::default();
        for n in 0..200 {
            drafts.insert(item("here", &n.to_string()), "draft");
        }
        drafts.insert(item("here", "0"), "edited");
        drafts.insert(item("far", "0"), "remote");
        drafts.insert(item("far", "1"), "");
        assert_eq!(drafts.iter().count(), 200);
        assert!(drafts.get(&item("here", "1")).is_none());
        assert_eq!(drafts.get(&item("here", "0")), Some(&"edited"));
        assert_eq!(drafts.get(&item("far", "0")), Some(&"remote"));
        drafts.insert(item("here", "0"), "");
        assert_eq!(drafts.iter().count(), 199);
        assert!(drafts.get(&item("here", "0")).is_none());
    }

    #[test]
    fn remote_move_is_transactional_and_carries_files() {
        let (mut saved, parent, old) = setup();
        let (key, mut next) = saved.replacement(&old, "codex/gpt".into()).unwrap();
        assert_eq!(key, parent);
        assert_eq!(saved.resume(&parent).unwrap().options.model.as_deref(), Some("opus"));
        assert_eq!(next.options.model.as_deref(), Some("codex/gpt"));
        assert!(!next.options.fast);
        assert!(next.child.account.is_none());
        assert_eq!(next.child.spawned_by, parent.id);
        assert_eq!(next.child.bot_of.as_ref().unwrap().host.as_deref(), Some("host-id"));
        assert_eq!(next.child.group.as_deref(), Some("work"));
        assert_eq!(next.cwd.as_deref(), Some("/work"));
        let new = item("there", "draft2");
        next.chat = new.clone();
        saved.remember(key, next);
        let mut text = DraftCache::default();
        text.insert(old.clone(), "prior");
        let mut files = BTreeMap::from([(Some(old.clone()), vec!["file"])]);
        transfer_draft(&mut text, &mut files, &old, &new, "latest");
        assert_eq!(text.get(&new), Some(&"latest"));
        assert_eq!(files[&Some(new.clone())], vec!["file"]);
        assert!(text.get(&old).is_none());
        saved.sent(&old);
        assert_eq!(saved.parent(&new), Some(parent));
    }

    #[test]
    fn reopen_by_parent_until_sent() {
        let (mut saved, parent, chat) = setup();
        let other = item("other", "parent");
        let text = BTreeMap::from([(chat.clone(), "keep"), (other.clone(), "unrelated")]);
        assert!(saved.resume(&other).is_none());
        assert_eq!(text[&saved.resume(&parent).unwrap().chat], "keep");
        saved.sent(&chat);
        assert!(saved.resume(&parent).is_none());
    }
}

#[test]
fn listed_chat_defaults_ignore_unrelated_draft_choices() {
    let draft = ChatOptions {
        model: Some("opus".into()), mode: Some("plan".into()), effort: Some("high".into()),
        fast: true, ..Default::default()
    };
    assert_eq!(draft.for_header(None, None), draft);
    let chat = draft.for_header(Some(&Session::default()), Some("codex/test"));
    assert_eq!(chat.model.as_deref(), Some("codex/test"));
    assert_eq!(chat.mode_or_default(), "default");
    assert_eq!(chat.effort, None);
    assert!(!chat.fast);
    let listed = Session { model: Some(Some("default".into())), mode: Some(Some(String::new())), ..Default::default() };
    let listed = draft.for_header(Some(&listed), Some("opus"));
    assert_eq!(listed.model.as_deref(), Some("opus"));
    assert_eq!(listed.mode_or_default(), "default");
    assert_eq!(ChatOptions::default().for_header(None, Some("opus")).mode_or_default(), "auto");
}
