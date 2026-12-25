//! Shared desktop state. Apply connection updates in the order they arrive.

use baude_wire::text::is_id;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
#[cfg(not(target_arch = "wasm32"))]
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{
    Message,
    types::{
        AppsUpdate, Attached, ChatDraft, ChatQueue, Claude, DraftChanged, Exited, InboxAsk, InboxChanged,
        InboxReply, Info, LoginState, QueueChanged, Session, SessionState, Sessions, ShowChat, Stopping, TaskRunReply, TasksReply,
        TranscriptReply, TurnEnded,
    },
};
#[cfg(not(target_arch = "wasm32"))]
use notify::{RecommendedWatcher, RecursiveMode};
#[cfg(not(target_arch = "wasm32"))]
use notify_debouncer_mini::{DebounceEventResult, Debouncer, new_debouncer};
use serde::{Deserialize, Serialize};
// Free-form settings.json preferences, and raw Claude stream-json frames as they come to Transcript.live.
use serde_json::{Map, Value};
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::watch;

use crate::{
    connection::{Error, Frame},
    hosts::HostBook,
};

#[derive(Default)]
pub struct AppState {
    pub hosts: HostBook,
    pub settings: Settings,
    /// Messages sent whose hosts haven't said whether they have them, by id (crate::resend).
    pub unanswered: std::collections::BTreeSet<String>,
    /// Goes up with each change but those that are only of what's in a chat (DesktopUpdate::in_a_chat): while it's the
    /// same, the hosts' lists of chats are, and what's made of them needn't be made again (BaudeInternal#582).
    pub listings: u64,
}

/// A list of a host's chats on its way in parts (Sessions' more).
#[derive(Default)]
pub(crate) struct Listing {
    /// The chats its parts have had.
    told: BTreeSet<String>,
    /// Those said to have changed or gone meanwhile: a part that's still to come has them as they were.
    newer: BTreeSet<String>,
}

#[derive(Default)]
pub struct HostState {
    pub info: Option<Info>,
    pub link: LinkState,
    /// The order supplied by the host is newest first.
    pub chats: Vec<Session>,
    /// Its chats have come on the connection there's now: one missing from them isn't there.
    pub chats_listed: bool,
    /// Its chats coming in parts: what's come so far.
    pub(crate) listing: Option<Listing>,
    pub inbox: Vec<InboxAsk>,
    /// Its Inbox has come (an InboxReply): till then, an ask missing from it isn't known to be answered.
    pub inbox_listed: bool,
    pub ask_drafts: BTreeMap<String, Option<ChatDraft>>,
    pub chat_drafts: BTreeMap<String, Option<ChatDraft>>,
    pub queues: BTreeMap<String, Option<ChatQueue>>,
    /// Messages this window has queued that its host hasn't answered for yet, by chat: shown queued at once, not
    /// gone from sight till the host's answer comes (BaudeInternal#694).
    pub queue_adding: BTreeMap<String, Vec<baude_wire::types::QueuedMessage>>,
    pub attached: BTreeMap<String, Attached>,
    pub transcripts: BTreeMap<String, Transcript>,
    pub mode_requests: crate::chat::ModeRequests,
    pub tasks: BTreeMap<String, TasksReply>,
    pub task_runs: BTreeMap<(String, String), TaskRunReply>,
    pub stopping: Option<Stopping>,
    pub update: Option<AppsUpdate>,
    /// Where its restart stands, as last asked (restart_status.rs).
    pub restart: crate::restart_status::Asked,
    pub turn_ended: BTreeMap<String, TurnEnded>,
    /// Chats whose agent went without being told to, since they were last written in: why, for the message that
    /// starts it again to say.
    pub gone: BTreeMap<String, Gone>,
    /// The chats open here with their agent running as the host's connection was lost.
    pub running_as_lost: BTreeSet<String>,
}

/// Why a chat's agent isn't running, where it wasn't told to stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Gone {
    /// It exited by itself.
    Exited,
    /// It went while its host couldn't be reached.
    Lost,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum LinkState {
    #[default]
    Connecting,
    Connected,
    Disconnected(String),
    /// Not reached until activated again.
    Deactivated,
}

/// Typed desktop-state update decoded from a host wire frame.
#[derive(Clone, Debug)]
pub enum DesktopUpdate {
    Sessions(Box<Sessions>),
    InboxReply(Box<InboxReply>),
    InboxChanged(Box<InboxChanged>),
    /// An ask whose status is from a newer host: not listed, and any previously listed copy is dropped.
    InboxDropped {
        id: String,
    },
    DraftChanged(Box<DraftChanged>),
    QueueChanged(Box<QueueChanged>),
    Attached(Box<Attached>),
    Transcript(Box<TranscriptReply>),
    Claude(Box<Claude>),
    Tasks(Box<TasksReply>),
    TaskRun(Box<TaskRunReply>),
    Stopping(Box<Stopping>),
    AppsUpdate(Box<AppsUpdate>),
    /// A chat picked in the host's menu bar item: for a window, not the state.
    ShowChat(Box<ShowChat>),
    TurnEnded(Box<TurnEnded>),
    Exited(Box<Exited>),
    /// A chat's sign-in changed on its host: kept with its attach's answer, whose login it updates.
    LoginState(Box<LoginState>),
    /// A line of a head's own tools (app_tools: Meta's), relayed by the host: for the app, not the state.
    AppTool(AppToolEvent),
}

impl DesktopUpdate {
    /// Only what's in a chat: its messages, its tasks and queue. No list of chats says anything of it.
    pub fn in_a_chat(&self) -> bool {
        matches!(self, Self::Claude(_) | Self::Transcript(_) | Self::Tasks(_) | Self::TaskRun(_) | Self::QueueChanged(_) | Self::AppTool(_))
    }
}

/// What a host relays of a chat's app tools (apptools.rs): a relay opened (mcp_open, its chat and server's name), a
/// line from the chat's claude (mcp), one closed (mcp_close), or an answer that came after its call was failed (mcp_late).
#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct AppToolEvent {
    #[serde(skip)]
    pub kind: AppToolKind,
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub conn: u64,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub line: Option<String>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum AppToolKind {
    #[default]
    Open,
    Line,
    Close,
    Late,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MaybeInboxAsk {
    Known(Box<InboxAsk>),
    Unknown {
        #[serde(default)]
        id: Option<String>,
    },
}

#[derive(Deserialize)]
struct RawInboxReply {
    op: baude_wire::types::InboxReplyOp,
    #[serde(default)]
    req: Option<Option<baude_wire::Integer>>,
    asks: Vec<MaybeInboxAsk>,
}

#[derive(Deserialize)]
struct RawInboxChanged {
    op: baude_wire::types::InboxChangedOp,
    #[serde(default)]
    req: Option<Option<baude_wire::Integer>>,
    ask: MaybeInboxAsk,
    #[serde(default)]
    removed: Option<Option<bool>>,
}

impl DesktopUpdate {
    /// Whether this wire op updates desktop state and must be delivered in wire order.
    pub fn handles(op: &str) -> bool {
        matches!(
            op,
            Sessions::OP
                | InboxReply::OP
                | InboxChanged::OP
                | DraftChanged::OP
                | QueueChanged::OP
                | Attached::OP
                | TranscriptReply::OP
                | Claude::OP
                | TasksReply::OP
                | TaskRunReply::OP
                | Stopping::OP
                | AppsUpdate::OP
                | ShowChat::OP
                | TurnEnded::OP
                | Exited::OP
                | LoginState::OP
        )
    }

    pub fn op(&self) -> &'static str {
        match self {
            Self::Sessions(_) => Sessions::OP,
            Self::InboxReply(_) => InboxReply::OP,
            Self::InboxChanged(_) | Self::InboxDropped { .. } => InboxChanged::OP,
            Self::DraftChanged(_) => DraftChanged::OP,
            Self::QueueChanged(_) => QueueChanged::OP,
            Self::Attached(_) => Attached::OP,
            Self::Transcript(_) => TranscriptReply::OP,
            Self::Claude(_) => Claude::OP,
            Self::Tasks(_) => TasksReply::OP,
            Self::TaskRun(_) => TaskRunReply::OP,
            Self::Stopping(_) => Stopping::OP,
            Self::AppsUpdate(_) => AppsUpdate::OP,
            Self::ShowChat(_) => ShowChat::OP,
            Self::TurnEnded(_) => TurnEnded::OP,
            Self::Exited(_) => Exited::OP,
            Self::LoginState(_) => LoginState::OP,
            Self::AppTool(_) => "mcp",
        }
    }

    /// Decode a received wire frame if it is one of the desktop-state ops.
    pub fn from_frame(frame: &Frame) -> Result<Option<Self>, Error> {
        Ok(match frame.op.as_str() {
            Sessions::OP => Some(Self::Sessions(Box::new(frame.decode()?))),
            InboxReply::OP => {
                let raw: RawInboxReply = frame.decode_as()?;
                let asks = raw
                    .asks
                    .into_iter()
                    .filter_map(|ask| match ask {
                        MaybeInboxAsk::Known(ask) => Some(*ask),
                        MaybeInboxAsk::Unknown { .. } => None,
                    })
                    .collect();
                Some(Self::InboxReply(Box::new(InboxReply {
                    op: raw.op,
                    req: raw.req,
                    asks,
                })))
            }
            InboxChanged::OP => {
                let raw: RawInboxChanged = frame.decode_as()?;
                match raw.ask {
                    MaybeInboxAsk::Known(ask) => Some(Self::InboxChanged(Box::new(InboxChanged {
                        op: raw.op,
                        req: raw.req,
                        ask: *ask,
                        removed: raw.removed,
                    }))),
                    MaybeInboxAsk::Unknown { id } => {
                        id.filter(|id| is_id(id)).map(|id| Self::InboxDropped { id })
                    }
                }
            }
            DraftChanged::OP => Some(Self::DraftChanged(Box::new(frame.decode()?))),
            QueueChanged::OP => Some(Self::QueueChanged(Box::new(frame.decode()?))),
            Attached::OP => Some(Self::Attached(Box::new(frame.decode()?))),
            TranscriptReply::OP => Some(Self::Transcript(Box::new(frame.decode()?))),
            Claude::OP => Some(Self::Claude(Box::new(frame.decode()?))),
            TasksReply::OP => Some(Self::Tasks(Box::new(frame.decode()?))),
            TaskRunReply::OP => Some(Self::TaskRun(Box::new(frame.decode()?))),
            Stopping::OP => Some(Self::Stopping(Box::new(frame.decode()?))),
            AppsUpdate::OP => Some(Self::AppsUpdate(Box::new(frame.decode()?))),
            ShowChat::OP => Some(Self::ShowChat(Box::new(frame.decode()?))),
            TurnEnded::OP => Some(Self::TurnEnded(Box::new(frame.decode()?))),
            Exited::OP => Some(Self::Exited(Box::new(frame.decode()?))),
            LoginState::OP => Some(Self::LoginState(Box::new(frame.decode()?))),
            "mcp_open" | "mcp" | "mcp_close" | "mcp_late" => {
                let mut event: AppToolEvent = frame.decode_as()?;
                event.kind = match frame.op.as_str() {
                    "mcp_open" => AppToolKind::Open,
                    "mcp" => AppToolKind::Line,
                    "mcp_close" => AppToolKind::Close,
                    _ => AppToolKind::Late,
                };
                Some(Self::AppTool(event))
            }
            _ => None,
        })
    }
}

impl HostState {
    /// Replies, broadcasts and reattachments can arrive in different orders.
    /// A host echo also confirms a pending add before its own reply arrives.
    pub(crate) fn accept_queue(&mut self, session: &str, queue: ChatQueue) -> bool {
        let rev = |q: &ChatQueue| q.rev.as_i64().unwrap_or(0);
        if self.queues.get(session).and_then(Option::as_ref).is_some_and(|had| rev(had) > rev(&queue)) {
            return false;
        }
        if !queue.turns.is_empty() {
            if let Some(adding) = self.queue_adding.get_mut(session) {
                adding.retain(|pending| !queue.turns.iter().any(|turn| turn.id == pending.id));
                if adding.is_empty() {
                    self.queue_adding.remove(session);
                }
            }
            if let Some(transcript) = self.transcripts.get_mut(session) {
                let ids: Vec<_> = queue.turns.iter().map(|turn| turn.id.clone()).collect();
                transcript.unsay(&ids);
            }
        }
        self.queues.insert(session.to_owned(), Some(queue));
        true
    }

    /// How long a chat's transcript is, as its host last listed it (0: not known).
    pub fn listed_size(&self, session: &str) -> u64 {
        let chat = self.chats.iter().find(|c| c.id == session);
        chat.and_then(|c| c.size.as_ref()).and_then(crate::wire::Integer::as_i64).map_or(0, |n| n.max(0) as u64)
    }

    /// What the chat says as a message starts its stopped agent again, and why it had stopped: nothing where it's
    /// running, or nothing's been said in it.
    pub fn resumes(&self, session: &str) -> Option<String> {
        use crate::copy::say;
        let chat = self.chats.iter().find(|c| c.id == session)?;
        if chat.draft == Some(true) || self.transcripts.get(session).is_some_and(Transcript::unsaid) {
            return None;
        }
        if chat.state != Some(SessionState::Stopped) {
            return None;
        }
        let reason = match self.gone.get(session) {
            Some(Gone::Exited) => "chat_notes.exited",
            Some(Gone::Lost) => "chat_notes.lost",
            None => return Some(say("chat_notes.resumed", &[])),
        };
        Some(say("chat_notes.resumed_from", &[("reason", say(reason, &[]).into())]))
    }

    /// Its chats as last said, but for those changed (some of them new) and those gone: newest first, as it says them.
    fn listed_since(&self, changed: Option<Vec<Session>>, gone: Option<Vec<String>>) -> Vec<Session> {
        let mut changed: BTreeMap<String, Session> =
            changed.unwrap_or_default().into_iter().map(|chat| (chat.id.clone(), chat)).collect();
        let gone: BTreeSet<String> = gone.unwrap_or_default().into_iter().collect();
        let kept = self.chats.iter().filter(|chat| !gone.contains(&chat.id));
        let mut chats: Vec<Session> = kept.map(|chat| changed.remove(&chat.id).unwrap_or_else(|| chat.clone())).collect();
        chats.extend(changed.into_values());
        let said = |chat: &Session| chat.said.as_ref().and_then(Option::as_ref).and_then(|at| at.as_f64()).unwrap_or(0.0);
        chats.sort_by(|a, b| said(b).total_cmp(&said(a)));
        chats
    }

    /// Its connection lost: the chats open here with their agent running, looked at again as it's back.
    pub(crate) fn lose_running(&mut self) {
        let running = |c: &&Session| self.attached.contains_key(&c.id) && !matches!(c.state, None | Some(SessionState::Stopped));
        let lost: Vec<_> = self.chats.iter().filter(running).map(|c| c.id.clone()).collect();
        self.running_as_lost.extend(lost);
    }

    /// Apply a typed desktop update in wire order.
    /// own_daemon: the main local host (its chats listed only are kept as any host's are).
    pub fn apply(&mut self, update: DesktopUpdate, own_daemon: bool) -> Result<(), Error> {
        match update {
            DesktopUpdate::Sessions(frame) => {
                if let Some(info) = frame.server {
                    self.info = Some(info);
                }
                let mut changed = (frame.changed, frame.gone);
                let since = matches!(changed, (Some(_), _) | (_, Some(_)))
                    && frame.sessions.is_none()
                    && (self.chats_listed || self.listing.is_some() || frame.more.is_some());
                let mut whole = None;
                if frame.sessions.is_some() {
                    self.listing = None;
                } else if let Some(more) = frame.more {
                    let mut listing = self.listing.take().unwrap_or_default();
                    let part = changed.0.get_or_insert_default();
                    listing.told.extend(part.iter().map(|chat| chat.id.clone()));
                    part.retain(|chat| !listing.newer.contains(&chat.id));
                    if more {
                        self.listing = Some(listing);
                    } else {
                        whole = Some(listing);
                    }
                } else if let Some(listing) = &mut self.listing {
                    listing.newer.extend(changed.0.iter().flatten().map(|chat| chat.id.clone()));
                    listing.newer.extend(changed.1.iter().flatten().cloned());
                }
                if let Some(mut chats) = if since { Some(self.listed_since(changed.0, changed.1)) } else { frame.sessions } {
                    // (all its parts come: one kept from before that's in none of them is gone)
                    if let Some(Listing { told, newer }) = whole {
                        chats.retain(|chat| told.contains(&chat.id) || newer.contains(&chat.id));
                    }
                    let listed = self.listing.is_none();
                    // (this machine's own host's chats listed only kept too: no head lists them from the disk now, the
                    // host does: plain_chats)
                    let _ = own_daemon;
                    chats.retain(|chat| is_id(&chat.id));
                    let old: BTreeMap<_, _> = self
                        .chats
                        .iter()
                        .map(|chat| (&chat.id, chat.rotated.as_ref().and_then(Option::as_ref)))
                        .collect();
                    let current: BTreeSet<_> = chats.iter().map(|chat| chat.id.as_str()).collect();
                    for id in old.keys().filter(|id| !current.contains(id.as_str())) {
                        self.transcripts.remove(*id);
                        self.chat_drafts.remove(*id);
                        self.queues.remove(*id);
                        self.attached.remove(*id);
                        self.tasks.remove(*id);
                        self.turn_ended.remove(*id);
                    }
                    // (and its subagents')
                    self.transcripts.retain(|id, _| of_agent(id).is_none_or(|(chat, _)| current.contains(chat)));
                    self.task_runs.retain(|(session, _), _| {
                        !old.contains_key(session) || current.contains(session.as_str())
                    });
                    for chat in &chats {
                        if old.get(&chat.id).copied().flatten()
                            != chat.rotated.as_ref().and_then(Option::as_ref)
                        {
                            // (its conversation another one now: only what was said of that stays)
                            if let Some(mut transcript) = self.transcripts.remove(&chat.id)
                                && transcript.keep_new()
                            {
                                self.transcripts.insert(chat.id.clone(), transcript);
                            }
                            self.turn_ended.remove(&chat.id);
                            self.attached.remove(&chat.id);
                            self.gone.remove(&chat.id);
                        }
                    }
                    for id in if listed { std::mem::take(&mut self.running_as_lost) } else { Default::default() } {
                        if chats.iter().any(|c| c.id == id && c.state == Some(SessionState::Stopped)) {
                            self.gone.entry(id).or_insert(Gone::Lost);
                        }
                    }
                    // (started again since, by this window or another: why it had stopped is over)
                    let stopped = |c: &Session| c.state == Some(SessionState::Stopped);
                    let was_stopped: BTreeSet<_> = self.chats.iter().filter(|c| stopped(c)).map(|c| c.id.clone()).collect();
                    self.gone.retain(|id, _| chats.iter().any(|c| &c.id == id && (stopped(c) || !was_stopped.contains(id))));
                    self.chats = chats;
                    self.chats_listed = listed;
                }
            }
            DesktopUpdate::InboxReply(mut frame) => {
                frame.asks.retain(|ask| is_id(&ask.id));
                self.ask_drafts.clear();
                for ask in &mut frame.asks {
                    if let Some(draft) = ask.draft.take() {
                        self.ask_drafts.insert(ask.id.clone(), draft);
                    }
                }
                self.inbox = frame.asks;
                self.inbox_listed = true;
            }
            DesktopUpdate::Exited(frame) => {
                let clean = frame.code.flatten().and_then(|c| c.as_i64()) == Some(0);
                if frame.stopped == Some(true) || clean {
                    self.gone.remove(&frame.session);
                } else {
                    self.gone.insert(frame.session, Gone::Exited);
                }
            }
            DesktopUpdate::InboxDropped { id } => {
                self.ask_drafts.remove(&id);
                self.inbox.retain(|ask| ask.id != id);
            }
            DesktopUpdate::InboxChanged(frame) => {
                let mut ask = frame.ask;
                if !is_id(&ask.id) {
                    return Ok(());
                }
                let index = self.inbox.iter().position(|old| old.id == ask.id);
                if frame.removed.flatten() == Some(true) {
                    self.ask_drafts.remove(&ask.id);
                    if let Some(index) = index {
                        self.inbox.remove(index);
                    }
                } else {
                    if let Some(draft) = ask.draft.take() {
                        self.ask_drafts.insert(ask.id.clone(), draft);
                    }
                    if let Some(index) = index {
                        self.inbox[index] = ask;
                    } else {
                        let index = self
                            .inbox
                            .partition_point(|old| old.at.as_f64() <= ask.at.as_f64());
                        self.inbox.insert(index, ask);
                    }
                }
            }
            DesktopUpdate::DraftChanged(frame) => {
                if let Some(ask) = frame.ask.filter(|id| is_id(id)) {
                    self.ask_drafts.insert(ask, Some(frame.draft));
                } else if let Some(session) = frame.session.filter(|id| is_id(id)) {
                    self.chat_drafts.insert(session, Some(frame.draft));
                }
            }
            DesktopUpdate::QueueChanged(frame) => {
                self.accept_queue(&frame.session, frame.queue);
            }
            DesktopUpdate::Attached(mut frame) => {
                // (ahead of the part of the list it's in: a Bot rotated since it was last listed has its old
                // conversation let go of now, not what's read of the new one as that part comes)
                if let Some(chat) = frame.session.as_ref().filter(|_| self.listing.is_some())
                    && self.chats.iter().find(|kept| kept.id == chat.id).map(|kept| &kept.rotated) != Some(&chat.rotated)
                {
                    let changed = Sessions { changed: Some(vec![chat.clone()]), ..Default::default() };
                    self.apply(DesktopUpdate::Sessions(Box::new(changed)), own_daemon)?;
                }
                if let Some(chat) = &frame.session {
                    let id = chat.id.clone();
                    self.chat_drafts
                        .insert(id.clone(), frame.draft.take().flatten());
                    self.transcripts.entry(id.clone()).or_default().clear_live();
                    if let Some(queue) = frame.queue.take().flatten() {
                        self.accept_queue(&id, queue);
                    } else {
                        // A read-only attach deliberately withholds the queue.
                        self.queues.insert(id.clone(), None);
                    }
                    self.attached.insert(id, *frame);
                }
            }
            DesktopUpdate::Transcript(frame) => {
                let chunk = TranscriptChunk::try_from(&*frame)?;
                let of = match &frame.agent {
                    Some(file) => agent_transcript(&frame.session, file),
                    None => frame.session,
                };
                self.transcripts
                    .entry(of)
                    .or_default()
                    .insert(chunk);
            }
            DesktopUpdate::Claude(frame) => {
                if let Some(message) = frame.msg {
                    let kind = message.get("type").and_then(Value::as_str);
                    let session = (kind == Some("control_response")).then(|| frame.session.clone());
                    let listed = if kind == Some("_said") { self.listed_size(&frame.session) } else { 0 };
                    let transcript = self.transcripts.entry(frame.session).or_default();
                    // Schema Claude.event.json `msg` is an open agent stream-json object.
                    let whole = kind == Some("assistant");
                    transcript.push_said(Value::Object(message.into_iter().collect()), listed);
                    if let (Some(session), Some(message)) = (session, transcript.live.last()) {
                        self.mode_requests.deliver(&session, message);
                    }
                    if whole {
                        transcript.settle();
                    }
                }
            }
            DesktopUpdate::Tasks(frame) => {
                self.tasks.insert(frame.session.clone(), *frame);
            }
            DesktopUpdate::TaskRun(frame) => {
                self.task_runs
                    .insert((frame.session.clone(), frame.run.id.clone()), *frame);
            }
            DesktopUpdate::Stopping(frame) => self.stopping = Some(*frame),
            DesktopUpdate::AppsUpdate(frame) => self.update = Some(*frame),
            DesktopUpdate::TurnEnded(frame) => {
                self.turn_ended.insert(frame.session.clone(), *frame);
            }
            DesktopUpdate::LoginState(frame) => {
                if let Some(attached) = self.attached.get_mut(&frame.session) {
                    attached.login = frame.login;
                }
            }
            // (the app's, handed to it by the network: nothing of the host's state)
            DesktopUpdate::AppTool(_) | DesktopUpdate::ShowChat(_) => {}
        }
        Ok(())
    }
}

/// What kind of live message one is: as much as those looking for one kind need to pass the others by unread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LiveKind {
    /// A spent delta, let go of (Transcript::settle): nothing's left to read.
    #[default]
    Spent,
    /// A message this window sent (`_said`).
    Said,
    /// A quiet line this window put in the chat (`_note`, note_frame).
    Note,
    /// A piece of a message as it streams (`stream_event`).
    Delta,
    /// The agent's answer to a control request (`control_response`).
    Answer,
    System,
    Other,
}

/// A live message as it's held: its JSON text, shared, read when it's wanted. Held read (as a Value), a chat's took
/// up to 4 times as much.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LiveMessage {
    pub kind: LiveKind,
    json: std::sync::Arc<str>,
    /// How long its chat's transcript was as it was said (a `_said`): the transcript's copy comes after that.
    after: u64,
}

impl From<&Value> for LiveMessage {
    fn from(frame: &Value) -> Self {
        let kind = match frame.get("type").and_then(Value::as_str) {
            Some("_said") => LiveKind::Said,
            Some("_note") => LiveKind::Note,
            Some("stream_event") => LiveKind::Delta,
            Some("control_response") => LiveKind::Answer,
            Some("system") => LiveKind::System,
            _ => LiveKind::Other,
        };
        Self { kind, json: frame.to_string().into(), after: 0 }
    }
}

/// A quiet line for a chat, in order with what's said in it. of: the message it goes with, gone if that's queued
/// instead. new: it starts a conversation.
pub fn note_frame(text: &str, of: Option<&str>, new: bool) -> Value {
    serde_json::json!({"type": "_note", "uuid": of.unwrap_or_default(), "text": text, "new": new})
}

impl LiveMessage {
    /// The id of a message said here.
    fn said_id(&self) -> Option<String> {
        #[derive(Deserialize)]
        struct Said {
            uuid: String,
        }
        (self.kind == LiveKind::Said).then(|| self.read::<Said>())?.map(|said| said.uuid).filter(|id| !id.is_empty())
    }

    /// Its JSON text, as it's kept across a restart (from_json).
    pub(crate) fn json(&self) -> &str {
        &self.json
    }

    pub(crate) fn from_json(text: &str) -> Option<Self> {
        Some(Self::from(&serde_json::from_str::<Value>(text).ok()?))
    }

    pub(crate) fn starts_new(&self) -> bool {
        #[derive(Deserialize)]
        struct Noted {
            #[serde(default)]
            new: bool,
        }
        self.kind == LiveKind::Note && self.read::<Noted>().is_some_and(|n| n.new)
    }

    /// Whether a message said here belongs before from: a transcript read only from there on hasn't its copy, however
    /// long ago it was said, and it's not to be shown as said after what's there.
    pub(crate) fn before(&self, from: u64) -> bool {
        self.kind == LiveKind::Said && self.after < from
    }

    /// What it says, as a T; None: nothing's left of it, or it isn't one.
    pub fn read<T: serde::de::DeserializeOwned>(&self) -> Option<T> {
        (self.kind != LiveKind::Spent).then(|| serde_json::from_str(&self.json).ok())?
    }
}

/// What a subagent's transcript is held by among its host's chats' (HostState::transcripts): its chat's id and its
/// file's name, which no chat's id is.
pub fn agent_transcript(chat: &str, file: &str) -> String {
    format!("{chat}/{file}")
}

/// The chat and the file of one held by that; None, a chat's own.
pub fn of_agent(id: &str) -> Option<(&str, &str)> {
    id.split_once('/')
}

#[derive(Clone, Default)]
pub struct Transcript {
    /// Raw JSONL byte ranges, including earlier pages loaded out of order. Ranges never overlap.
    pub chunks: BTreeMap<u64, TranscriptChunk>,
    pub size: u64,
    /// Live agent frames received since attaching (Claude.event.json `msg` is raw agent stream-json).
    /// History offsets refer only to persisted bytes.
    /// Each shared, so a copy of the transcript taken to read it off the main thread is cheap however long the
    /// turn's been (its frames copied whole, under the network's lock, held the network up: BaudeInternal#646).
    pub live: Vec<LiveMessage>,
    /// How many of live's first frames have had their spent deltas let go (settle).
    pub settled: usize,
    /// It's been opened at its newest page, not read on from what was held: a page further back that adjoins nothing is
    /// from before that, and let go of, but for the one that ends here (what's between passed over: opening).
    pub at_newest: Option<u64>,
    /// Shared by snapshots until existing frames or persisted bytes are discarded.
    /// Appending and settling spent deltas preserve incremental readers' positions.
    pub revision: std::sync::Arc<()>,
}

#[cfg(test)]
mod settle_tests {
    use super::*;

    #[test]
    fn a_page_from_mid_line_starts_at_its_next_line() {
        let file = b"line one\nline two\nline three\n";
        let mut transcript = Transcript::default();
        // (the end, read from the middle of "line two")
        transcript.seed_bytes(12, 29, file[12..].to_vec());
        assert_eq!(transcript.held(), Some((18, 29)));
        // (the page before it, from the middle of "line one": its cut line dropped, what follows kept whole)
        transcript.seed_bytes(3, 29, file[3..18].to_vec());
        assert_eq!(transcript.held(), Some((9, 29)));
        let chunk = &transcript.chunks[&9];
        assert_eq!(&chunk.bytes[..], b"line two\n");
        // (a page following one held isn't cut)
        transcript.seed_bytes(0, 29, file[..9].to_vec());
        assert_eq!(transcript.held(), Some((0, 29)));
    }

    #[test]
    fn a_page_all_inside_one_long_line_is_kept_so_paging_goes_on() {
        let file = b"one\nlooooooooong\nend\n";
        let mut transcript = Transcript::default();
        transcript.seed_bytes(16, 21, file[16..].to_vec());
        assert_eq!(transcript.held(), Some((17, 21)));
        // (the page before, all inside "looooooooong": kept, what's held moved back)
        transcript.seed_bytes(8, 21, file[8..17].to_vec());
        assert_eq!(transcript.held(), Some((8, 21)));
        // (the page before that makes the line whole: it's from "one"'s middle, cut there)
        transcript.seed_bytes(2, 21, file[2..8].to_vec());
        assert_eq!(transcript.held(), Some((4, 21)));
        let held: Vec<u8> = transcript.chunks.values().flat_map(|c| c.bytes.iter().copied()).collect();
        assert_eq!(&held[..], b"looooooooong\nend\n");
    }

    #[test]
    fn a_tools_own_copy_of_its_result_isnt_kept() {
        let mut transcript = Transcript::default();
        let frame = serde_json::json!({"type": "user", "uuid": "a", "message": {"content": "ok"}});
        for copy in ["tool_use_result", "toolUseResult"] {
            let mut came = frame.clone();
            came[copy] = serde_json::json!({"originalFile": "all of it"});
            transcript.push_live(came);
        }
        assert!(transcript.live.iter().all(|f| f.read::<Value>().as_ref() == Some(&frame)));
    }

    #[test]
    fn a_messages_deltas_are_let_go_once_it_comes_whole() {
        let mut transcript = Transcript::default();
        let frame = |kind: &str| serde_json::json!({"type": kind});
        for kind in ["stream_event", "stream_event", "assistant", "stream_event", "user", "assistant", "stream_event"] {
            transcript.push_live(frame(kind));
            if kind == "assistant" {
                transcript.settle();
            }
        }
        let kinds: Vec<_> = transcript.live.iter().map(|f| f.kind).collect();
        use LiveKind::{Delta, Other, Spent};
        assert_eq!(kinds, [Spent, Spent, Other, Spent, Other, Other, Delta]);
        assert!(transcript.live[0].read::<Value>().is_none());
        transcript.clear_live();
        assert!(transcript.live.is_empty() && transcript.settled == 0);
    }

    #[test]
    fn a_listing_of_whats_changed_is_the_whole_one_as_it_would_be() {
        let listed = |frame: Value| DesktopUpdate::Sessions(Box::new(serde_json::from_value(frame).unwrap()));
        let chat = |id: &str, said: u32, title: &str| serde_json::json!({"id": id, "said": said, "title": title});
        let mut host = HostState::default();
        // (before it's said them all, what's changed is nothing to go by)
        host.apply(listed(serde_json::json!({"op": "sessions", "changed": [chat("x", 9, "X")]})), false).unwrap();
        assert!(host.chats.is_empty() && !host.chats_listed);
        host.apply(listed(serde_json::json!({"op": "sessions", "sessions": [chat("c", 3, "C"), chat("b", 2, "B"), chat("a", 1, "A")]})), false).unwrap();
        host.transcripts.entry("b".into()).or_default().seed_bytes(0, 2, b"{\n".to_vec());
        host.transcripts.entry("c".into()).or_default().seed_bytes(0, 2, b"{\n".to_vec());
        host.apply(listed(serde_json::json!({"op": "sessions", "changed": [chat("a", 5, "A2"), chat("d", 4, "D")], "gone": ["c"]})), false).unwrap();
        let now: Vec<_> = host.chats.iter().map(|c| (c.id.as_str(), c.title.as_ref().unwrap().as_deref().unwrap())).collect();
        assert_eq!(now, [("a", "A2"), ("d", "D"), ("b", "B")]);
        assert!(host.transcripts.contains_key("b") && !host.transcripts.contains_key("c"), "a chat gone takes its transcript");
        // (what the host is, alone: its chats as they were)
        host.apply(listed(serde_json::json!({"op": "sessions", "server": {"id": "h"}})), false).unwrap();
        assert_eq!(host.chats.len(), 3);
    }

    #[test]
    fn a_listing_in_parts_adds_to_whats_there_and_ends_with_only_what_it_had() {
        let listed = |frame: Value| DesktopUpdate::Sessions(Box::new(serde_json::from_value(frame).unwrap()));
        let chat = |id: &str, said: u32, title: &str| serde_json::json!({"id": id, "said": said, "title": title});
        let now = |host: &HostState| host.chats.iter().map(|c| format!("{} {}", c.id, c.title.clone().flatten().unwrap())).collect::<Vec<_>>();
        let mut host = HostState::default();
        host.apply(listed(serde_json::json!({"op": "sessions", "sessions": [chat("old", 9, "Old"), chat("a", 1, "A")]})), false).unwrap();
        host.transcripts.entry("a".into()).or_default().seed_bytes(0, 2, b"{\n".to_vec());
        host.chats_listed = false; // (its connection lost, and back)
        host.apply(listed(serde_json::json!({"op": "sessions", "more": true, "changed": [chat("d", 8, "D"), chat("c", 7, "C")]})), false).unwrap();
        assert_eq!(now(&host), ["old Old", "d D", "c C", "a A"], "what was there stays till they've all come");
        assert!(!host.chats_listed);
        // (said meanwhile, ahead of the part that has them as they were)
        host.apply(listed(serde_json::json!({"op": "sessions", "changed": [chat("b", 10, "B2")], "gone": ["e"]})), false).unwrap();
        host.apply(listed(serde_json::json!({"op": "sessions", "more": true, "changed": [chat("b", 6, "B"), chat("e", 5, "E")]})), false).unwrap();
        assert!(!host.chats_listed);
        host.apply(listed(serde_json::json!({"op": "sessions", "more": false, "changed": [chat("a", 1, "A")]})), false).unwrap();
        assert_eq!(now(&host), ["b B2", "d D", "c C", "a A"]);
        assert!(host.chats_listed && host.transcripts.contains_key("a"));
    }

    #[test]
    fn a_bot_rotated_while_away_keeps_whats_read_of_its_new_conversation_as_its_list_comes() {
        let listed = |frame: Value| DesktopUpdate::Sessions(Box::new(serde_json::from_value(frame).unwrap()));
        let bot = |rotated: u32| serde_json::json!({"id": "bot", "said": 1, "rotated": rotated});
        let mut host = HostState::default();
        host.apply(listed(serde_json::json!({"op": "sessions", "sessions": [bot(1)]})), false).unwrap();
        host.transcripts.entry("bot".into()).or_default().seed_bytes(0, 2, b"{\n".to_vec());
        host.chats_listed = false; // (its connection lost, and back)
        host.apply(listed(serde_json::json!({"op": "sessions", "more": true, "changed": []})), false).unwrap();
        let attached = serde_json::json!({"op": "attached", "session": bot(2)});
        host.apply(DesktopUpdate::Attached(Box::new(serde_json::from_value(attached).unwrap())), false).unwrap();
        assert!(host.transcripts.get("bot").is_none_or(|t| t.held().is_none()), "the old conversation's");
        host.transcripts.entry("bot".into()).or_default().seed_bytes(0, 4, b"{ }\n".to_vec());
        host.apply(listed(serde_json::json!({"op": "sessions", "more": false, "changed": [bot(2)]})), false).unwrap();
        assert_eq!(host.transcripts["bot"].held(), Some((0, 4)));
        assert!(host.attached.contains_key("bot") && host.chats_listed);
    }

    #[test]
    fn a_chat_says_its_resumed_only_where_its_agent_is_started_again() {
        let chat = |state: &str| -> DesktopUpdate {
            let frame = serde_json::json!({"op": "sessions", "sessions": [{"id": "c1", "state": state}, {"id": "new", "state": "stopped", "draft": true}]});
            DesktopUpdate::Sessions(Box::new(serde_json::from_value(frame).unwrap()))
        };
        let exited = |code: i64, stopped: bool| {
            let frame = serde_json::json!({"op": "exited", "session": "c1", "code": code, "stopped": stopped});
            DesktopUpdate::Exited(Box::new(serde_json::from_value(frame).unwrap()))
        };
        let mut host = HostState::default();
        host.apply(chat("idle"), true).unwrap();
        assert_eq!(host.resumes("c1"), None, "attached to, not resumed");
        host.apply(chat("stopped"), true).unwrap();
        assert_eq!(host.resumes("c1").as_deref(), Some("— Resumed —"));
        assert_eq!(host.resumes("new"), None, "nothing said in it");
        host.apply(exited(-15, true), true).unwrap();
        host.apply(exited(0, false), true).unwrap();
        assert_eq!(host.resumes("c1").as_deref(), Some("— Resumed —"), "told to stop, or done");
        host.apply(exited(1, false), true).unwrap();
        assert_eq!(host.resumes("c1").as_deref(), Some("— Resumed from claude binary error —"));
        host.apply(chat("idle"), true).unwrap();
        assert_eq!(host.resumes("c1"), None, "started again by another window");
        host.apply(chat("stopped"), true).unwrap();
        assert_eq!(host.resumes("c1").as_deref(), Some("— Resumed —"), "why it had stopped before is over");
        // (its end told before the listing that says it's stopped)
        host.apply(chat("idle"), true).unwrap();
        host.apply(exited(1, false), true).unwrap();
        host.apply(chat("idle"), true).unwrap();
        host.apply(chat("stopped"), true).unwrap();
        assert_eq!(host.resumes("c1").as_deref(), Some("— Resumed from claude binary error —"));

        host.gone.clear();
        host.apply(chat("working"), true).unwrap();
        host.attached.insert("c1".into(), Attached::default());
        host.lose_running();
        host.apply(chat("stopped"), true).unwrap();
        assert_eq!(host.resumes("c1").as_deref(), Some("— Resumed from network error —"));

        let moved = host.transcripts.entry("c1".into()).or_default();
        moved.push_live(note_frame("Model → Sample: a new conversation", None, true));
        assert_eq!(host.resumes("c1"), None, "a conversation just started");
        let moved = host.transcripts.get_mut("c1").unwrap();
        moved.push_live(serde_json::json!({"type": "assistant", "message": {"id": "m1", "content": []}}));
        assert!(host.resumes("c1").is_some());
    }

    #[test]
    fn a_note_goes_with_what_came_before_it_unless_it_starts_the_conversation() {
        let mut transcript = Transcript::default();
        transcript.push_live(note_frame("Model → Opus", None, false));
        transcript.push_live(note_frame("Model → Sample: a new conversation", None, true));
        transcript.clear_live();
        assert_eq!(transcript.live.len(), 1);
        assert!(transcript.keep_new());
        assert_eq!(transcript.live[0].read::<Value>().unwrap()["text"], "Model → Sample: a new conversation");
        transcript.push_live(note_frame("— Resumed —", Some("m1"), false));
        transcript.push_live(serde_json::json!({"type": "_said", "uuid": "m1"}));
        transcript.unsay(&["m1".into()]);
        assert_eq!(transcript.live.len(), 1, "queued instead: nothing resumed");
    }

    #[test]
    fn a_message_said_stays_through_an_attach_again() {
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::json!({"type": "stream_event"}));
        transcript.push_live(serde_json::json!({"type": "_said", "uuid": "a"}));
        transcript.clear_live();
        assert_eq!(transcript.live.len(), 1);
        assert_eq!(transcript.live[0].read::<Value>().unwrap()["uuid"], "a");
    }

    /// BaudeInternal#782: kept for good, each was drawn again at the end of a chat read again from past it.
    #[test]
    fn a_message_said_goes_once_the_transcript_has_it_and_one_it_hasnt_stays_at_its_end() {
        let row = |id: &str| format!("{}\n", serde_json::json!({"type": "user", "uuid": id, "message": {"content": id}}));
        let taken = format!("{}\n", serde_json::json!({"type": "attachment", "uuid": "x", "attachment": {"type": "queued_command", "source_uuid": "b"}}));
        // (Claude Code's queue names the last too, a note of its own, and an answer what it answers: none's the message)
        let named = "{\"type\":\"attachment\",\"uuid\":\"y\",\"attachment\":{\"type\":\"queued_command\",\"isMeta\":true,\"source_uuid\":\"c\"}}\n{\"type\":\"queue-operation\",\"uuid\":\"c\"}\n{\"type\":\"assistant\",\"uuid\":\"r\",\"parentUuid\":\"c\"}\n";
        let file = format!("{}{taken}{named}", row("a"));
        let mut transcript = Transcript::default();
        for id in ["a", "b", "c"] {
            transcript.push_live(serde_json::json!({"type": "_said", "uuid": id}));
        }
        // (its lines cut between pages)
        let size = file.len() as u64;
        for (from, to) in [(0, 9), (9, 60), (60, file.len() - 3), (file.len() - 3, file.len())] {
            transcript.seed_bytes(from as u64, size, file.as_bytes()[from..to].to_vec());
        }
        let left = |t: &Transcript| t.live.iter().filter_map(LiveMessage::said_id).collect::<Vec<_>>();
        assert_eq!(left(&transcript), ["a", "b", "c"]);
        transcript.let_go();
        assert_eq!(left(&transcript), ["c"]);
        assert!(!transcript.live[0].before(size) && transcript.live[0].before(size + 1));
        // (gone on past it, and only its end read: not known to have it or not, so it stays as it was)
        let more = row("d").repeat(12);
        transcript.seed_bytes(size + 200, size + more.len() as u64, more.as_bytes()[200..].to_vec());
        transcript.clear_live();
        assert_eq!(left(&transcript), ["c"]);
        assert!(transcript.live[0].before(transcript.held_from()));
        // (the rest read, and it's not there: said after all of it)
        let whole = file.clone() + &more;
        transcript.seed_bytes(0, whole.len() as u64, whole.as_bytes()[..file.len() + 400].to_vec());
        transcript.clear_live();
        assert!(!transcript.live[0].before(transcript.size));
        assert_eq!(transcript.live.len(), 1);
        // (the transcript replaced by another, as a revert can leave it: what the old one had isn't said again)
        transcript.push_live(serde_json::json!({"type": "_said", "uuid": "d"}));
        let another = row("z");
        transcript.seed_bytes(0, another.len() as u64, another.clone().into_bytes());
        assert_eq!(left(&transcript), ["c"]);
    }

    /// BaudeInternal#803: what's held starts part way through a long line (a big file an agent read), and its host's
    /// answer to the page before goes on past that line's end, as it sends whole lines, 512 KB at a time.
    #[test]
    fn earlier_pages_come_on_through_a_line_longer_than_a_page() {
        use crate::chat::{Newest, TRANSCRIPT_PAGE};
        let row = |id: &str, long: usize| format!("{}\n", serde_json::json!({"type": "user", "uuid": id, "message": {"content": "r".repeat(long)}}));
        let file = row("first", 10) + &row("long", 1_620_000) + &row("last", 60);
        let (file, size) = (file.as_bytes(), file.len() as u64);
        // (chat.rs read_page_before, of daemon-core state.rs read_lines: read a page at a time till there's a line's end,
        // then sent up to the last; what's left of the page asked for from there)
        let read = |t: &mut Transcript, mut from: u64, before: u64| {
            while from < before {
                let mut to = from;
                while to < size && !file[from as usize..to as usize].contains(&b'\n') {
                    to = (to + before - from).min(size);
                }
                let sent = file[from as usize..to as usize].iter().rposition(|b| *b == b'\n').unwrap() + 1;
                t.seed_bytes(from, size, file[from as usize..from as usize + sent].to_vec());
                from += sent as u64;
            }
        };
        let mut t = Transcript { at_newest: Some(0), ..Default::default() };
        let Newest { from, rest } = Newest::of(size);
        read(&mut t, from, size);
        let first = t.held().unwrap().0;
        read(&mut t, rest, first);
        assert_eq!(t.held(), Some((rest, size)));
        while let Some((first, _)) = t.held().filter(|(first, _)| *first > 0) {
            read(&mut t, first.saturating_sub(TRANSCRIPT_PAGE), first);
            assert!(t.held().unwrap().0 < first, "nothing earlier than {first} came");
        }
        assert_eq!(t.held(), Some((0, size)));
        assert_eq!(t.chunks.values().flat_map(|c| c.bytes.iter().copied()).collect::<Vec<_>>(), file);
    }

    #[test]
    fn a_message_said_in_a_chat_not_read_is_placed_by_how_long_its_host_said_it_was() {
        let mut transcript = Transcript::default();
        transcript.push_said(serde_json::json!({"type": "_said", "uuid": "a"}), 5000);
        assert!(!transcript.live[0].before(5000) && transcript.live[0].before(6000));
    }

    /// An open chat's own size is what was last read of it: its host's listing had it longer as the message was sent.
    #[test]
    fn a_message_not_taken_in_stays_at_the_end_of_a_chat_that_grew_while_it_was_open() {
        let line = "{\"type\":\"assistant\"}\n";
        let mut transcript = Transcript::default();
        transcript.seed_bytes(0, line.len() as u64, line.as_bytes().to_vec());
        transcript.push_said(serde_json::json!({"type": "_said", "uuid": "a"}), 5000);
        transcript.let_go();
        assert!(!transcript.live[0].before(5000));
        // (its transcript cut back, by a revert: after what's left)
        transcript.seed_bytes(4000, 6000, line.repeat(4).into_bytes());
        transcript.insert(TranscriptChunk { offset: 0, next: line.len() as u64, size: 100, bytes: line.as_bytes().into() });
        assert!(transcript.live[0].before(101) && !transcript.live[0].before(100));
    }

    /// Sent again as the app started: its host may have had it all along, and its copy be far back.
    #[test]
    fn a_message_sent_again_is_placed_by_when_it_was_first_sent() {
        let mut transcript = Transcript { size: 9000, ..Default::default() };
        transcript.push_sent(serde_json::json!({"type": "_said", "uuid": "a"}), 5000);
        assert!(!transcript.live[0].before(5000) && transcript.live[0].before(8000));
    }

    #[test]
    fn a_message_its_host_queued_is_no_longer_shown_as_said() {
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::json!({"type": "assistant"}));
        transcript.push_live(serde_json::json!({"type": "_said", "uuid": "a"}));
        transcript.push_live(serde_json::json!({"type": "_said", "uuid": "b"}));
        transcript.settle();
        transcript.unsay(&["a".into()]);
        let uuids: Vec<_> = transcript.live.iter().map(|f| f.read::<Value>().unwrap()["uuid"].clone()).collect();
        assert_eq!(uuids, [Value::Null, "b".into()]);
        assert_eq!(transcript.settled, 1);
    }
}

impl Transcript {
    /// A live frame come. The copy it has of what its tool gave back, as the tool made it (a whole file, before and
    /// after an edit), is let go of: no one reads it here, and it's a quarter of what a chat says.
    pub fn push_live(&mut self, frame: Value) {
        self.push_said(frame, 0);
    }

    /// push_live, of a message said here: listed, the transcript's length as its host last listed it, for one not read.
    pub fn push_said(&mut self, mut frame: Value, listed: u64) {
        if let Some(frame) = frame.as_object_mut() {
            for copy in ["tool_use_result", "toolUseResult"] {
                frame.remove(copy);
            }
        }
        let mut frame = LiveMessage::from(&frame);
        frame.after = self.size.max(listed);
        self.live.push(frame);
    }

    /// push_said, of one its host may have had for a while (sent again as the app started, its answer lost): after, how
    /// long the transcript was as it was first sent. Its copy may be anywhere since.
    pub fn push_sent(&mut self, frame: Value, after: u64) {
        self.push_said(frame, 0);
        if let Some(frame) = self.live.last_mut() {
            frame.after = after;
        }
    }

    /// Where what's held up to its last page starts, with nothing missing between.
    pub(crate) fn held_from(&self) -> u64 {
        let mut pages = self.chunks.values().rev();
        let last = pages.next().map_or(0, |last| last.offset);
        pages.try_fold(last, |from, page| if page.next == from { Ok(page.offset) } else { Err(from) }).unwrap_or_else(|from| from)
    }

    /// The messages said here that what's held of the transcript has: their ids.
    fn copied(&self) -> std::collections::HashSet<String> {
        let said: std::collections::HashSet<_> = self.live.iter().filter_map(LiveMessage::said_id).collect();
        let mut copied = std::collections::HashSet::new();
        let mut look = |line: &[u8]| {
            let Ok(line) = std::str::from_utf8(line) else { return };
            // (read only if it names one: most of a transcript is what tools gave back)
            let mut named = line.match_indices("uuid\"").filter_map(|(at, key)| line[at + key.len()..].trim_start_matches([':', ' ', '"']).split('"').next());
            if !named.any(|id| said.contains(id)) {
                return;
            }
            // (another's record names one too: what it answers, its place in Claude Code's queue)
            copied.extend(crate::history::sent_id(line).filter(|id| said.contains(id)));
        };
        // (a line can go on into the next page)
        let (mut cut, mut end) = (Vec::new(), 0);
        for page in self.chunks.values() {
            if page.offset != end {
                cut.clear();
            }
            end = page.next;
            let mut lines = page.bytes.split(|b| *b == b'\n');
            let last = lines.next_back().unwrap_or_default();
            for line in lines {
                if cut.is_empty() {
                    look(line);
                } else {
                    cut.extend_from_slice(line);
                    look(&std::mem::take(&mut cut));
                }
            }
            cut.extend_from_slice(last);
        }
        look(&cut);
        copied
    }

    /// The messages said here that the transcript has, let go of; one it hasn't yet, though all that's come since it was
    /// said is held, comes after all of it.
    fn drop_copied(&mut self) {
        if !self.live.iter().any(|f| f.kind == LiveKind::Said) {
            return;
        }
        let (copied, from, size) = (self.copied(), self.held_from(), self.size);
        if !copied.is_empty() {
            self.live.retain(|f| f.said_id().is_none_or(|id| !copied.contains(&id)));
            (self.settled, self.revision) = (0, Default::default());
        }
        if self.chunks.values().next_back().is_none_or(|last| last.next < size) {
            return;
        }
        for frame in self.live.iter_mut().filter(|f| f.kind == LiveKind::Said && f.after >= from) {
            frame.after = frame.after.max(size);
        }
    }

    /// The messages this window showed as said (`_said`) that its host kept in the chat's queue instead (its
    /// subscription out): dropped, as they're shown queued; the history reads its live frames again.
    pub fn unsay(&mut self, queued: &[String]) {
        #[derive(Deserialize)]
        struct Sent {
            uuid: String,
        }
        let held = |f: &LiveMessage| {
            matches!(f.kind, LiveKind::Said | LiveKind::Note) && f.read::<Sent>().is_some_and(|sent| queued.contains(&sent.uuid))
        };
        if !self.live.iter().any(held) {
            return;
        }
        let before = self.live.len();
        let mut n = 0;
        let settled = self.settled;
        let mut gone_before_settled = 0;
        self.live.retain(|f| {
            let keep = !held(f);
            if !keep && n < settled {
                gone_before_settled += 1;
            }
            n += 1;
            keep
        });
        debug_assert!(self.live.len() < before);
        self.revision = Default::default();
        self.settled -= gone_before_settled;
    }

    /// Its live frames dropped, their room given back (a new attach's come from the start); but not the messages
    /// said here (`_said`) the transcript hasn't yet: an agent waiting on an ask writes them only once it takes them
    /// in, and dropped, they vanished till then (owner, 2026-12-14: "messages are sent in and hidden"). Those it has
    /// go: kept, each was shown again at the end of the chat once it was read only from past them (BaudeInternal#782).
    pub fn clear_live(&mut self) {
        let before = self.live.len();
        self.drop_copied();
        // (a note's place is after what came live before it: gone with that, but for one that starts a conversation)
        let nothing_read = self.chunks.is_empty();
        self.live.retain(|f| f.kind == LiveKind::Said || nothing_read && f.starts_new());
        if self.live.len() != before {
            self.revision = Default::default();
        }
        self.settled = 0;
    }

    /// Nothing said in it yet: a conversation just started.
    fn unsaid(&self) -> bool {
        self.size == 0 && !self.live.iter().any(|m| matches!(m.kind, LiveKind::Said | LiveKind::Delta | LiveKind::Other))
    }

    /// Only the note its conversation was started with kept, the rest another conversation's: whether there's one
    /// (the last of what's here: one with something said after it started the conversation that's over).
    fn keep_new(&mut self) -> bool {
        let said = |m: &LiveMessage| matches!(m.kind, LiveKind::Said | LiveKind::Delta | LiveKind::Spent | LiveKind::Other);
        let live = std::mem::take(&mut self.live);
        let since = live.iter().rposition(said).map_or(0, |at| at + 1);
        let live: Vec<_> = live.into_iter().skip(since).filter(LiveMessage::starts_new).last().into_iter().collect();
        *self = Self { live, ..Self::default() };
        !self.live.is_empty()
    }

    /// A message come whole: the deltas streamed before it, its text as it came, let go (left empty, so where
    /// each frame is stays put for those reading them). They're read no more, and they're most of a long turn's
    /// frames: kept, a chat left open through a long live turn grew without end (BaudeInternal#646).
    pub fn settle(&mut self) {
        let end = self.live.len().saturating_sub(1);
        for frame in &mut self.live[self.settled.min(end)..end] {
            if frame.kind == LiveKind::Delta {
                *frame = LiveMessage::default();
            }
        }
        self.settled = end;
    }

    /// Highest contiguous byte offset from `0` already cached in `chunks`.
    pub fn contiguous_end(&self) -> u64 {
        let mut end = 0u64;
        for chunk in self.chunks.values() {
            if chunk.offset > end {
                break;
            }
            end = end.max(chunk.next);
        }
        end
    }

    /// About how much memory it takes: its pages' bytes, and its live messages'.
    pub fn weight(&self) -> usize {
        self.chunks.values().map(|c| c.bytes.len()).sum::<usize>() + self.live.iter().map(|m| size_of::<LiveMessage>() + m.json.len()).sum::<usize>()
    }

    /// All of it let go of but the messages said here that the transcript hasn't yet (clear_live).
    pub fn let_go(&mut self) {
        self.clear_live();
        *self = Self { live: std::mem::take(&mut self.live), ..Self::default() };
    }

    /// What's held of it, if anything, up to its end: from where all of it is there to the end of its last page.
    pub fn held(&self) -> Option<(u64, u64)> {
        let end = self.chunks.values().next_back()?.next;
        Some((self.unbroken().0?.offset, end))
    }

    /// The bytes held from there on.
    pub(crate) fn from(&self, from: u64) -> Vec<u8> {
        self.chunks.values().filter(|c| c.next > from).flat_map(|c| &c.bytes[from.saturating_sub(c.offset) as usize..]).copied().collect()
    }

    /// What's not held yet just before that, an earlier page being there already: from, to.
    pub fn hole(&self) -> Option<(u64, u64)> {
        let (first, before) = self.unbroken();
        Some((before?.next, first?.offset))
    }

    /// The first of the pages its end follows on from with none missing, and the page before the one that is.
    fn unbroken(&self) -> (Option<&TranscriptChunk>, Option<&TranscriptChunk>) {
        let mut pages = self.chunks.values().rev();
        let mut first = pages.next();
        for page in pages {
            if first.is_some_and(|f| page.next < f.offset) {
                return (first, Some(page));
            }
            first = Some(page);
        }
        (first, None)
    }

    /// Raw transcript bytes read directly from local disk, from offset, the file size long.
    pub fn seed_bytes(&mut self, offset: u64, size: u64, bytes: Vec<u8>) {
        if bytes.is_empty() {
            return;
        }
        self.insert(TranscriptChunk {
            offset,
            next: offset + bytes.len() as u64,
            size: size.max(self.size),
            bytes: Arc::from(bytes),
        });
    }

    pub(crate) fn insert(&mut self, mut chunk: TranscriptChunk) {
        // (one past the end of what's held, what came between not read: a chat grown far since it was last looked at,
        // opened at its newest. What's older is let go of, to be read again as it's scrolled up to: kept, it would
        // read as if nothing came between)
        let held = self.held().filter(|_| !chunk.bytes.is_empty());
        if held.is_some_and(|(_, end)| chunk.offset > end) {
            self.chunks.clear();
            self.revision = Default::default();
        } else if let (Some((first, _)), Some(passed)) = (held, self.at_newest)
            && chunk.next < first
            && chunk.next != passed
            && !self.chunks.values().any(|old| old.offset <= chunk.next && old.next >= chunk.offset)
        {
            // (asked for before that, of what was held then: on its own here, it'd read as what the newest follows)
            return;
        }
        // A shorter file or conflicting bytes at the same offset invalidate the old history.
        if chunk.size < self.size
            || self.chunks.values().any(|old| {
                let from = old.offset.max(chunk.offset);
                let to = old.next.min(chunk.next);
                from < to
                    && old.bytes[(from - old.offset) as usize..(to - old.offset) as usize]
                        != chunk.bytes[(from - chunk.offset) as usize..(to - chunk.offset) as usize]
            })
        {
            // (what the old one had isn't on its way to the new one; the rest comes after all the new one has)
            self.drop_copied();
            for frame in &mut self.live {
                frame.after = frame.after.min(chunk.size);
            }
            self.chunks.clear();
            self.revision = Default::default();
        }
        self.size = chunk.size;
        // (a page from the middle of a line: one read from a chat's end, or the page before what's here; its cut
        // first line dropped, so every page starts where a line does)
        // A page that's all one line's middle, up to its end (a line longer than a page: an image a tool read is one line of base64,
        // often more than 512 KB) is kept whole: dropped, what's held never moved back, the page before it was asked
        // for again and again, and a chat stopped at its newest few blocks for good. Its line, cut, isn't read (it
        // isn't JSON) till the page before it comes and makes it whole.
        if chunk.offset > 0
            && !self.chunks.values().any(|old| old.next == chunk.offset)
            // (the newline ending the page doesn't count: a page before what's held ends where a line starts)
            && let Some(at) = chunk.bytes[..chunk.bytes.len().saturating_sub(1)].iter().position(|b| *b == b'\n')
            // (nor a line what's held starts part way through, or right after: the page brings more of it, and goes on
            // past its end, as its host sends whole lines. Dropped, nothing earlier ever came)
            && self.chunks.range(chunk.offset + 1..=chunk.offset + at as u64 + 1).next().is_none()
        {
            chunk.offset += at as u64 + 1;
            chunk.bytes = Arc::from(&chunk.bytes[at + 1..]);
        }
        if chunk.bytes.is_empty() {
            return;
        }

        let overlaps: Vec<_> = self
            .chunks
            .range(..chunk.next)
            .filter(|(_, old)| old.next > chunk.offset)
            .map(|(&offset, _)| offset)
            .collect();
        if !overlaps.is_empty() {
            let mut merged = chunk.bytes.to_vec();
            for offset in overlaps {
                let old = self.chunks.remove(&offset).unwrap();
                if old.offset < chunk.offset {
                    let mut start = old.bytes[..(chunk.offset - old.offset) as usize].to_vec();
                    start.extend_from_slice(&merged);
                    merged = start;
                    chunk.offset = old.offset;
                }
                if old.next > chunk.next {
                    merged.extend_from_slice(&old.bytes[(chunk.next - old.offset) as usize..]);
                    chunk.next = old.next;
                }
            }
            chunk.bytes = Arc::from(merged);
        }
        self.chunks.insert(chunk.offset, chunk);
    }
}

#[derive(Clone)]
pub struct TranscriptChunk {
    pub offset: u64,
    pub next: u64,
    pub size: u64,
    pub bytes: Arc<[u8]>,
}

impl TryFrom<&TranscriptReply> for TranscriptChunk {
    type Error = Error;

    fn try_from(frame: &TranscriptReply) -> Result<Self, Error> {
        let invalid = || Error::Protocol("invalid transcript byte range".into());
        let offset = frame
            .offset
            .as_ref()
            .and_then(baude_wire::Integer::as_i64)
            .and_then(|v| v.try_into().ok())
            .ok_or_else(invalid)?;
        let next = frame
            .next
            .as_ref()
            .and_then(baude_wire::Integer::as_i64)
            .and_then(|v| v.try_into().ok())
            .ok_or_else(invalid)?;
        let size = frame
            .size
            .as_ref()
            .and_then(baude_wire::Integer::as_i64)
            .and_then(|v| v.try_into().ok())
            .ok_or_else(invalid)?;
        let bytes = STANDARD
            .decode(frame.data.as_deref().unwrap_or_default())
            .map_err(|error| Error::Protocol(format!("invalid transcript data: {error}")))?;
        if next > size || (offset as u64).checked_add(bytes.len() as u64) != Some(next) {
            return Err(invalid());
        }
        Ok(Self {
            offset,
            next,
            size,
            bytes: Arc::from(bytes),
        })
    }
}

/// One `settings.json` key: its field, typed, and its name in the file (the field's own).
macro_rules! settings {
    ($( $(#[doc = $doc:literal])* $field:ident: $ty:ty, )*) => {
        /// settings.json, which Baude and Record share: the keys these apps read, each typed and
        /// None while unset; every other key kept as it is.
        #[derive(Clone, Debug, Default, PartialEq)]
        pub struct Settings {
            $( $(#[doc = $doc])* pub $field: Option<$ty>, )*
            /// Other apps' keys (and one of ours in a shape it can't have), passed through unread.
            pub rest: Map<String, Value>,
        }

        impl<'de> Deserialize<'de> for Settings {
            fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let mut rest = Map::deserialize(deserializer)?;
                for (old, new) in RENAMED {
                    if let Some(value) = rest.get(old).cloned() {
                        rest.entry(new).or_insert(value);
                    }
                }
                Ok(Self { $( $field: taken(&mut rest, stringify!($field)), )* rest })
            }
        }

        impl Serialize for Settings {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                let mut all = self.rest.clone();
                $(
                    if let Some(value) = &self.$field {
                        all.insert(stringify!($field).into(), serde_json::to_value(value).map_err(serde::ser::Error::custom)?);
                    }
                )*
                all.serialize(serializer)
            }
        }
    };
}

/// Keys older versions had under other names (the Signal page was the Referencer), taken up under the new.
const RENAMED: [(&str, &str); 10] = [
    ("referencer", "signal"),
    ("referencer_agent", "signal_reader"),
    ("referencer_agent_model", "signal_model"),
    ("referencer_agent_budget", "signal_budget"),
    ("referencer_agent_context", "signal_context"),
    ("referencer_agent_effort", "signal_effort"),
    ("referencer_evidence", "signal_evidence"),
    ("referencer_lsp", "signal_lsp"),
    ("referencer_tool_schemas", "signal_tool_schemas"),
    ("referencer_mcp_schemas", "signal_mcp_schemas"),
];

// (rest: settings.json's other keys, passed through unread; a key of ours whose value doesn't decode stays there)
fn taken<T: serde::de::DeserializeOwned>(rest: &mut Map<String, Value>, key: &str) -> Option<T> {
    let typed = T::deserialize(rest.get(key)?).ok()?;
    rest.remove(key);
    Some(typed)
}

/// A chat taken off the list while its host was away: when it was last updated, that it
/// was dead, when it was hidden. Back once its host is, or it's updated since, or it's at a turn.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct HiddenChat {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dead: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<f64>,
}

settings! {
    /// Full-width text: the chat's column as wide as the window.
    full_width: bool,
    /// Code blocks wrap rather than scroll (on unless false).
    code_wrap: bool,
    /// The code views' own text size (a file's code, Ctrl/⌘ + − 0 or Ctrl+scroll in it), kept across restarts; unset: 1.
    code_zoom: f64,
    /// Notifications (on unless false).
    notify: bool,
    /// Restart on update (off unless true).
    auto_update: bool,
    /// Restart on binary change: the app opens again, as it was, when its own program file is replaced (off unless true).
    restart_on_rebuild: bool,
    /// The theme picked, by name.
    theme: String,
    /// Each theme package's options picked (ThemeOption.json): {theme name: {option id: choice id}}.
    theme_options: std::collections::BTreeMap<String, std::collections::BTreeMap<String, String>>,
    /// The accent picked (one of prefs::ACCENTS; unset: System).
    accent: String,
    code_font: String,
    text_scale: f64,
    icon_scale: f64,
    /// Global Scale: the chat zoom Ctrl+0 goes back to.
    zoom_default: f64,
    /// The chat's text zoom now (Ctrl/⌘ + − 0), kept across restarts; unset: the Global Scale.
    zoom: f64,
    /// The group each chat's been put in (Move to Group), by its id: "" for none.
    chat_groups: std::collections::BTreeMap<String, String>,
    /// The groups made (New Group…), empty or not.
    group_names: Vec<String>,
    /// Chats of hosts not there, taken off the list (Delete), by id.
    hidden_remote: std::collections::BTreeMap<String, HiddenChat>,
    /// How a file's link opens in the person's editor: a command with {path} and {line}.
    editor: String,
    /// How the sidebar groups regular chats.
    sidebar_group: SidebarGrouping,
    /// Explicit filter picks, including groups on hosts still connecting.
    sidebar_groups: BTreeSet<String>,
    /// The host New session starts a chat on, by its key ("" or "here": this machine), kept across restarts
    /// and while it's gone or deactivated.
    new_session_host: String,
    /// Its name as it was picked, said while it isn't known.
    new_session_host_name: String,
    /// The width the side panel was last dragged to.
    panel_width: f64,
    /// How much each part of the Git page has of the room it shares, as its dividers were last dragged (0 to 1).
    git_shares: BTreeMap<String, f64>,
    /// The Inbox's sections folded ("warnings", "pending", "running"), as the person left them.
    inbox_folded: Vec<String>,
    /// The Inbox's Dismissed section opened, and kept so.
    inbox_dismissed_open: bool,
    /// The Inbox's Asks · Pictures switch: "pictures" or "asks".
    inbox_view: String,
    /// The Files page's gallery on.
    files_gallery: bool,
    /// Browsers kept read-only, by id.
    browser_read_only: BTreeMap<String, bool>,
    /// Chats kept read-only, by id.
    read_only_sessions: Vec<String>,
    /// Subscriptions' grouping.
    subscription_view: crate::subscriptions::View,
    /// Subscriptions' sort: a key, "-" before it descending.
    subscription_sort: String,
    /// The hosts each host page's filter picked.
    subscription_hosts: crate::host_filter::HostsPick,
    deps_hosts: crate::host_filter::HostsPick,
    access_hosts: crate::host_filter::HostsPick,
    /// Meta's model, effort and switches.
    meta_model: String,
    meta_effort: String,
    meta_code_mode: bool,
    meta_commands: bool,
    /// Meta's conversations, on this machine's host, oldest first: the last is the one its page goes on with; none of
    /// them listed in the left bar (they're Meta's page's).
    meta_chats: Vec<String>,
    /// Whether each of those was started to run commands; one not here (an older version's) isn't gone on with.
    meta_started: BTreeMap<String, bool>,
    /// Each chat's Signal switches (on, links), the most recently changed last.
    signal_chats: SignalChats,
    /// Signal's reader: its model and budget (dollars).
    signal_model: String,
    signal_budget: f64,
    /// Signal's options row.
    signal_reader: bool,
    signal_lsp: bool,
    signal_tool_schemas: bool,
    /// The Tasks page's log wraps its lines.
    task_log_wrap: bool,
    /// ☰ → Docker: the context shown last on this machine.
    docker_context: String,
    /// ☰ → Docker: an object inspected as "json" or "yaml".
    docker_inspect: String,
    /// ☰ → Docker's column filters: {page: {column title: [the values shown]}} (none: all).
    docker_filters: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<String>>>,
    /// ☰ → Kubernetes's and Docker's logs wrap their lines.
    kube_log_wrap: bool,
    /// ☰ → Kubernetes: the context shown last on this machine, and its server (the same cluster, not one made again).
    kube_context: String,
    kube_context_server: String,
    /// ☰ → Kubernetes's sidebar categories folded away.
    kube_folded: Vec<String>,
    /// ☰ → Kubernetes's column filters: {page: {column title: [the values shown]}} (none: all).
    kube_filters: std::collections::BTreeMap<String, std::collections::BTreeMap<String, Vec<String>>>,
}

/// One chat's Signal switches.
#[derive(Clone, Debug, PartialEq)]
pub struct ChatSwitches {
    pub chat: String,
    pub on: bool,
    pub links: bool,
}

/// settings.json's `signal_chats`: one object, a chat's `[on, links]` under its id, in the order they were changed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SignalChats(pub Vec<ChatSwitches>);

impl Serialize for SignalChats {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(self.0.len()))?;
        for c in &self.0 {
            map.serialize_entry(&c.chat, &(c.on, c.links))?;
        }
        map.end()
    }
}

impl<'de> Deserialize<'de> for SignalChats {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Chats;
        impl<'de> serde::de::Visitor<'de> for Chats {
            type Value = SignalChats;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a map of chat ids to [on, links]")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> Result<SignalChats, A::Error> {
                let mut out = Vec::new();
                while let Some((chat, (on, links))) = map.next_entry::<String, (bool, bool)>()? {
                    out.push(ChatSwitches { chat, on, links });
                }
                Ok(SignalChats(out))
            }
        }
        deserializer.deserialize_map(Chats)
    }
}

impl Settings {
    /// Claude models saved by General settings or an older version.
    pub fn claude_models(&self) -> Option<Vec<crate::models::RawModel>> {
        Vec::deserialize(self.rest.get("claude_models")?).ok()
    }

    /// Full-width text: the chat's column as wide as the window, not at most gap.chat-max.
    pub fn full_width(&self) -> bool {
        self.full_width.unwrap_or(false)
    }

    /// Where settings.json is, which Baude and Record share.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn default_path() -> io::Result<PathBuf> {
        use etcetera::BaseStrategy;
        let strategy = etcetera::choose_base_strategy().map_err(io::Error::other)?;
        Ok(strategy.config_dir().join("baude/settings.json"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Reads the default settings file. A first launch uses full-width text.
    pub fn load_default() -> io::Result<Self> {
        Self::load(&Self::default_path()?)
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Reads a settings file. A first launch uses full-width text.
    pub fn load(path: &Path) -> io::Result<Self> {
        match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                // Only a missing file is a new installation. Older files without
                // this key keep their original, constrained text column.
                Ok(Self { full_width: Some(true), ..Self::default() })
            }
            Err(error) => Err(error),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Writes the settings whole beside the file and moves them into place, so another app reading them as
    /// they are written never sees half of them.
    /// A settings file made new (the first save, Baude's or Record's) has full-width text on.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut fresh = self.clone();
        if !path.exists() {
            fresh.full_width.get_or_insert(true);
        }
        let mut bytes = serde_json::to_vec_pretty(&fresh)?;
        bytes.push(b'\n');
        crate::files::write_atomic(path, &bytes)
    }
}

#[cfg(not(target_arch = "wasm32"))]
/// The settings file, kept in step both ways: changes made here are saved over what is on disk, and changes
/// another app makes to the file are taken up.
pub struct SettingsFile {
    path: PathBuf,
    current: Arc<watch::Sender<Settings>>,
    /// Held while the file's read and what it says taken up, and while a change is made and saved: else what was read
    /// just before a save was taken up after it, and undid it till the file was read again.
    in_step: Arc<Mutex<()>>,
    _watcher: Debouncer<RecommendedWatcher>,
}

#[cfg(not(target_arch = "wasm32"))]
impl SettingsFile {
    /// Waits this long after a write's last event before reading the file.
    const SETTLE: Duration = Duration::from_millis(100);

    pub fn open_default() -> io::Result<Self> {
        Self::open(Settings::default_path()?)
    }

    pub fn open(path: PathBuf) -> io::Result<Self> {
        let current = Arc::new(watch::channel(Settings::load(&path)?).0);
        let folder = path
            .parent()
            .filter(|folder| !folder.as_os_str().is_empty())
            .unwrap_or(Path::new("."))
            .to_path_buf();
        fs::create_dir_all(&folder)?;
        let in_step = Arc::new(Mutex::new(()));
        let (target, sender, reading) = (path.clone(), Arc::clone(&current), Arc::clone(&in_step));
        let mut watcher = new_debouncer(Self::SETTLE, move |events: DebounceEventResult| {
            let _in_step = reading.lock().unwrap_or_else(PoisonError::into_inner);
            if events.is_ok()
                && let Ok(settings) = Settings::load(&target)
            {
                sender.send_if_modified(|current| {
                    let changed = *current != settings;
                    if changed {
                        *current = settings;
                    }
                    changed
                });
            }
        })
        .map_err(io::Error::other)?;
        // The folder is watched: a save puts a new file in place, which a watch on the old one would miss.
        watcher
            .watcher()
            .watch(&folder, RecursiveMode::NonRecursive)
            .map_err(io::Error::other)?;
        Ok(Self {
            path,
            current,
            in_step,
            _watcher: watcher,
        })
    }

    pub fn current(&self) -> Settings {
        self.current.borrow().clone()
    }

    /// Receives the settings whenever they change, here or in the file.
    pub fn subscribe(&self) -> watch::Receiver<Settings> {
        self.current.subscribe()
    }

    /// Keeps changes over the settings now on disk. A file made new has full-width text on. The settings in
    /// memory take the changes even if the disk can't be written.
    pub fn update(&self, change: impl FnOnce(&mut Settings)) -> io::Result<()> {
        let _in_step = self.in_step.lock().unwrap_or_else(PoisonError::into_inner);
        let mut settings = Settings::load(&self.path)?;
        change(&mut settings);
        self.current.send_replace(settings.clone());
        settings.save(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash)]
pub struct HostItem {
    pub host: String,
    pub id: String,
}

/// How the sessions sidebar groups regular chats (settings.json's `sidebar_group`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SidebarGrouping {
    #[default]
    Folder,
    Created,
    #[serde(alias = "date")]
    Updated,
}

impl HiddenChat {
    /// Whether chat, its host away, stays off the list: not once its host has been heard from since (seen), nor once
    /// it's been updated since.
    pub fn still(&self, chat: &crate::wire::types::Session, seen: f64) -> bool {
        let updated = chat.updated.as_ref().and_then(Option::as_ref).and_then(|n| n.as_f64());
        self.at.is_none_or(|at| seen <= at) && updated.is_none_or(|now| self.updated.is_none_or(|was| now <= was))
    }
}

impl SidebarGrouping {
    pub fn from_setting(settings: &Settings) -> Self {
        settings.sidebar_group.unwrap_or_default()
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Folder => "folder",
            Self::Created => "created",
            Self::Updated => "updated",
        }
    }
}

/// One window's navigation state, independent of host connections and widget instances.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ViewState {
    pub chats: Vec<ChatPane>,
    pub selected_chat: Option<HostItem>,
    pub inbox_open: bool,
    pub inbox_tabs: Vec<HostItem>,
    pub selected_ask: Option<HostItem>,
    pub dismissed_inbox_open: bool,
    pub sidebar_groups: BTreeSet<String>,
    /// The group each chat's been put in, by its id ("" for none), over the one it was started in (settings'
    /// chat_groups, as the window last read them).
    pub chat_groups: BTreeMap<String, String>,
    /// Chats of hosts not there that were taken off the list (Delete; settings' hidden_remote): not listed while
    /// their host's away.
    pub hidden_remote: BTreeMap<String, HiddenChat>,
    pub sidebar_hosts: BTreeSet<String>,
    pub sidebar_grouping: SidebarGrouping,
    pub inbox_hosts: BTreeSet<String>,
    /// The Inbox's search, and the Bots its filter picked (none: every one).
    pub inbox_query: String,
    pub inbox_bots: BTreeSet<String>,
    /// The Inbox's sections folded: "warnings", "pending", "running".
    pub inbox_folded: BTreeSet<String>,
    /// The Inbox shows its pictures (Asks · Pictures), kept for next time.
    pub inbox_pictures: bool,
    pub folded_groups: BTreeSet<String>,
    pub sidebar_query: String,
    pub side_panel_open: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ChatPane {
    pub chat: HostItem,
    pub scroll: ScrollAnchor,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub enum ScrollAnchor {
    #[default]
    End,
    /// The persisted transcript's byte position makes this portable across renderers.
    Transcript { offset: u64, from_bottom: f64 },
}

impl ViewState {
    /// What the settings say of the left bar's list, taken as the window reads them (at first, and as they change
    /// here or in another window): which group each chat's in, the groups picked, how it's grouped, the chats taken
    /// off it. True if any of it's another than it was: the list is to be made again.
    pub fn take_settings(&mut self, settings: &Settings) -> bool {
        fn put<T: PartialEq>(slot: &mut T, now: T) -> bool {
            let another = *slot != now;
            *slot = now;
            another
        }
        [
            put(&mut self.chat_groups, settings.chat_groups.clone().unwrap_or_default()),
            put(&mut self.hidden_remote, settings.hidden_remote.clone().unwrap_or_default()),
            put(&mut self.sidebar_groups, settings.sidebar_groups.clone().unwrap_or_default()),
            put(&mut self.sidebar_grouping, SidebarGrouping::from_setting(settings)),
        ]
        .contains(&true)
    }

    pub fn open_chat(&mut self, chat: HostItem) {
        if !self.chats.iter().any(|pane| pane.chat == chat) {
            self.chats.push(ChatPane {
                chat: chat.clone(),
                scroll: ScrollAnchor::End,
            });
        }
        self.selected_chat = Some(chat);
        // (a chat picked shows the chat again; the Inbox's tabs are kept for next time)
        self.inbox_open = false;
    }

    pub fn open_ask(&mut self, ask: HostItem) {
        if !self.inbox_tabs.contains(&ask) {
            self.inbox_tabs.push(ask.clone());
        }
        self.inbox_open = true;
        self.selected_ask = Some(ask);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn resetting_chat_zoom_keeps_the_global_scale_and_reading_width() {
        use crate::prefs::{GeneralSettings, zoom_step};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut saved = Settings::load(&path).unwrap();
        saved.zoom_default = Some(1.2);
        saved.full_width = Some(false);
        saved.zoom = zoom_step(saved.zoom(), saved.zoom_default(), Some(0.1)).unwrap().1;
        saved.save(&path).unwrap();
        let mut opened = Settings::load(&path).unwrap();
        assert_eq!(opened.zoom(), 1.3);
        assert!(!opened.full_width());
        opened.zoom = zoom_step(opened.zoom(), opened.zoom_default(), None).unwrap().1;
        opened.save(&path).unwrap();
        let reset = Settings::load(&path).unwrap();
        assert_eq!(reset.zoom(), 1.2);
        assert!(reset.zoom.is_none());
        assert!(!reset.full_width());
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn first_launch_width_is_visible_before_the_first_save() {
        use crate::prefs::{Flag, GeneralSettings};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let settings = Settings::load(&path).unwrap();
        assert!(settings.full_width() && settings.flag(Flag::FullWidth));
        assert!(!path.exists());
        settings.save(&path).unwrap();
        assert!(Settings::load(&path).unwrap().full_width());

        for (contents, expected) in [(r#"{}"#, None), (r#"{"full_width":false}"#, Some(false))] {
            fs::write(&path, contents).unwrap();
            let legacy = Settings::load(&path).unwrap();
            assert_eq!(legacy.full_width, expected);
            legacy.save(&path).unwrap();
            assert_eq!(Settings::load(&path).unwrap().full_width, expected);
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn first_launch_width_can_be_disabled_on_first_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let file = SettingsFile::open(path.clone()).unwrap();
        assert!(file.current().full_width());
        file.update(|settings| settings.full_width = Some(false)).unwrap();
        assert_eq!(file.current().full_width, Some(false));
        assert_eq!(Settings::load(&path).unwrap().full_width, Some(false));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn shared_settings_follow_atomic_saves_in_both_directions() {
        use crate::prefs::{GeneralSettings, Scale};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let baude = SettingsFile::open(path.clone()).unwrap();
        let record = SettingsFile::open(path).unwrap();
        let mut in_record = record.subscribe();
        let mut in_baude = baude.subscribe();
        baude.update(|s| {
            s.zoom = Some(1.7);
            s.text_scale = Some(1.2);
            s.icon_scale = Some(1.3);
            s.accent = Some("green".into());
            s.code_font = Some("Inconsolata".into());
            s.auto_update = Some(true);
            s.meta_model = Some("sample".into());
            s.meta_effort = Some("high".into());
        }).unwrap();
        let expected = baude.current();
        tokio::time::timeout(Duration::from_secs(5), in_record.wait_for(|s| *s == expected))
            .await.unwrap().unwrap();
        record.update(|s| {
            Scale::Text.step(s, true);
            Scale::Icon.step(s, false);
            Scale::Zoom.step(s, true);
        }).unwrap();
        let mut expected = expected;
        expected.text_scale = Some(1.3);
        expected.icon_scale = Some(1.2);
        expected.zoom_default = Some(1.1);
        assert_eq!(record.current(), expected);
        tokio::time::timeout(Duration::from_secs(5), in_baude.wait_for(|s| *s == expected))
            .await.unwrap().unwrap();
        assert_eq!(baude.current().zoom(), 1.7);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_change_made_here_is_never_undone_by_an_older_read_of_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = SettingsFile::open(dir.path().join("settings.json")).unwrap();
        // (long enough for the watcher to read among the saves a few times)
        let until = std::time::Instant::now() + Duration::from_millis(800);
        let mut n = 0.;
        while std::time::Instant::now() < until {
            n += 1.;
            file.update(|s| s.zoom = Some(n)).unwrap();
            for _ in 0..20 {
                assert_eq!(file.current().zoom, Some(n));
                std::thread::yield_now();
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn sidebar_grouping_survives_each_menu_choice_and_relaunch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = Settings::load(&path).unwrap();
        assert_eq!(SidebarGrouping::from_setting(&settings), SidebarGrouping::Folder);
        for mode in [SidebarGrouping::Created, SidebarGrouping::Updated, SidebarGrouping::Folder] {
            settings.sidebar_group = Some(mode);
            settings.save(&path).unwrap();
            settings = Settings::load(&path).unwrap();
            assert_eq!(SidebarGrouping::from_setting(&settings), mode);
        }
    }

    #[test]
    fn settings_keep_other_apps_keys_and_shapes_they_dont_read() {
        let text = r#"{"theme":"christmas","record_font":"Serif","text_scale":"big","sidebar_group":"date",
            "referencer_lsp":false,"signal_chats":{"b":[true,false],"a":[false,true]},"claude_models":[{"value":"x","extra":1}]}"#;
        let settings: Settings = serde_json::from_str(text).unwrap();
        assert_eq!(settings.theme.as_deref(), Some("christmas"));
        assert_eq!(settings.text_scale, None);
        assert_eq!(settings.sidebar_group, Some(SidebarGrouping::Updated));
        assert_eq!(settings.signal_lsp, Some(false));
        let chats = &settings.signal_chats.as_ref().unwrap().0;
        assert_eq!((chats[0].chat.as_str(), chats[0].on, chats[0].links), ("b", true, false));
        assert_eq!(settings.claude_models().unwrap()[0].value, "x");
        let again: Value = serde_json::to_value(&settings).unwrap();
        assert_eq!(again["record_font"], "Serif");
        assert_eq!(again["text_scale"], "big");
        assert_eq!(again["claude_models"][0]["extra"], 1);
        assert_eq!(again["signal_chats"], serde_json::json!({"b": [true, false], "a": [false, true]}));
        assert_eq!(serde_json::from_value::<Settings>(again).unwrap(), settings);
    }
}
