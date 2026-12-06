//! Shared desktop state. Apply connection updates in the order they arrive.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::Path,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::types::{
    AppsUpdate, Attached, ChatDraft, ChatQueue, Claude, DraftChanged, InboxAsk, InboxChanged,
    InboxReply, Info, QueueChanged, Session, Sessions, Stopping, TaskRunReply, TasksReply,
    TranscriptReply, TurnEnded,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::connection::{Error, valid_id};

#[derive(Default)]
pub struct AppState {
    pub hosts: BTreeMap<String, HostState>,
    pub settings: Settings,
}

#[derive(Default)]
pub struct HostState {
    pub info: Option<Info>,
    pub link: LinkState,
    /// The order supplied by the host is newest first.
    pub chats: Vec<Session>,
    pub inbox: Vec<InboxAsk>,
    pub ask_drafts: BTreeMap<String, Option<ChatDraft>>,
    pub chat_drafts: BTreeMap<String, Option<ChatDraft>>,
    pub queues: BTreeMap<String, Option<ChatQueue>>,
    pub attached: BTreeMap<String, Attached>,
    pub transcripts: BTreeMap<String, Transcript>,
    pub tasks: BTreeMap<String, TasksReply>,
    pub task_runs: BTreeMap<(String, String), TaskRunReply>,
    pub stopping: Option<Stopping>,
    pub update: Option<AppsUpdate>,
    pub turn_ended: BTreeMap<String, TurnEnded>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub enum LinkState {
    #[default]
    Connecting,
    Connected,
    Disconnected(String),
}

impl AppState {
    pub fn connected(&mut self, info: Info) -> Result<&mut HostState, Error> {
        if !valid_id(&info.id) {
            return Err(Error::Protocol("host hello has no valid host id".into()));
        }
        let host = self.hosts.entry(info.id.clone()).or_default();
        host.info = Some(info);
        host.link = LinkState::Connected;
        host.stopping = None;
        Ok(host)
    }

    pub fn disconnected(&mut self, host: &str, reason: String) {
        if let Some(state) = self.hosts.get_mut(host) {
            state.link = LinkState::Disconnected(reason);
            state.attached.clear();
            for transcript in state.transcripts.values_mut() {
                transcript.live.clear();
            }
        }
    }
}

impl HostState {
    /// Apply a desktop update. Unknown operations remain available to callers on the stream.
    /// Use own_daemon for the main local host, whose taken_up=false chats the desktop lists itself.
    pub fn apply(&mut self, packet: Value, own_daemon: bool) -> Result<(), Error> {
        match packet["op"].as_str() {
            Some("sessions") => {
                let frame: Sessions = serde_json::from_value(packet)?;
                if let Some(info) = frame.server {
                    self.info = Some(info);
                }
                if let Some(mut chats) = frame.sessions {
                    chats.retain(|chat| {
                        valid_id(&chat.id) && !(own_daemon && chat.taken_up == Some(false))
                    });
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
                    self.task_runs.retain(|(session, _), _| {
                        !old.contains_key(session) || current.contains(session.as_str())
                    });
                    for chat in &chats {
                        if old.get(&chat.id).copied().flatten()
                            != chat.rotated.as_ref().and_then(Option::as_ref)
                        {
                            self.transcripts.remove(&chat.id);
                            self.turn_ended.remove(&chat.id);
                            self.attached.remove(&chat.id);
                        }
                    }
                    self.chats = chats;
                }
            }
            Some("inbox_reply") => {
                let mut frame: InboxReply = serde_json::from_value(packet)?;
                frame.asks.retain(|ask| valid_id(&ask.id));
                self.ask_drafts.clear();
                for ask in &mut frame.asks {
                    if let Some(draft) = ask.draft.take() {
                        self.ask_drafts.insert(ask.id.clone(), draft);
                    }
                }
                self.inbox = frame.asks;
            }
            Some("inbox_changed") => {
                let frame: InboxChanged = serde_json::from_value(packet)?;
                let mut ask = frame.ask;
                if !valid_id(&ask.id) {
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
            Some("draft_changed") => {
                let frame: DraftChanged = serde_json::from_value(packet)?;
                if let Some(ask) = frame.ask.filter(|id| valid_id(id)) {
                    self.ask_drafts.insert(ask, Some(frame.draft));
                } else if let Some(session) = frame.session.filter(|id| valid_id(id)) {
                    self.chat_drafts.insert(session, Some(frame.draft));
                }
            }
            Some("queue_changed") => {
                let frame: QueueChanged = serde_json::from_value(packet)?;
                self.queues.insert(frame.session, Some(frame.queue));
            }
            Some("attached") => {
                let mut frame: Attached = serde_json::from_value(packet)?;
                if let Some(chat) = &frame.session {
                    let id = chat.id.clone();
                    self.chat_drafts
                        .insert(id.clone(), frame.draft.take().flatten());
                    self.queues.insert(id.clone(), frame.queue.take().flatten());
                    self.transcripts.entry(id.clone()).or_default().live.clear();
                    self.attached.insert(id, frame);
                }
            }
            Some("transcript") => {
                let frame: TranscriptReply = serde_json::from_value(packet)?;
                let chunk = TranscriptChunk::try_from(&frame)?;
                self.transcripts
                    .entry(frame.session)
                    .or_default()
                    .insert(chunk);
            }
            Some("claude") => {
                let frame: Claude = serde_json::from_value(packet)?;
                if let Some(message) = frame.msg {
                    let log = &mut self.transcripts.entry(frame.session).or_default().live;
                    log.push(Value::Object(message.into_iter().collect()));
                }
            }
            Some("tasks") => {
                let frame: TasksReply = serde_json::from_value(packet)?;
                self.tasks.insert(frame.session.clone(), frame);
            }
            Some("task_run") => {
                let frame: TaskRunReply = serde_json::from_value(packet)?;
                self.task_runs
                    .insert((frame.session.clone(), frame.run.id.clone()), frame);
            }
            Some("stopping") => self.stopping = Some(serde_json::from_value(packet)?),
            Some("apps_update") => self.update = Some(serde_json::from_value(packet)?),
            Some("turn_ended") => {
                let frame: TurnEnded = serde_json::from_value(packet)?;
                self.turn_ended.insert(frame.session.clone(), frame);
            }
            _ => {}
        }
        Ok(())
    }
}

#[derive(Default)]
pub struct Transcript {
    /// Raw JSONL byte ranges, including earlier pages loaded out of order. Ranges never overlap.
    pub chunks: BTreeMap<u64, TranscriptChunk>,
    pub size: u64,
    /// Live agent frames received since attaching. History offsets refer only to persisted bytes.
    pub live: Vec<Value>,
}

impl Transcript {
    fn insert(&mut self, mut chunk: TranscriptChunk) {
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
            self.chunks.clear();
        }
        self.size = chunk.size;
        if chunk.bytes.is_empty() {
            return;
        }

        let overlaps: Vec<_> = self
            .chunks
            .range(..chunk.next)
            .filter(|(_, old)| old.next > chunk.offset)
            .map(|(&offset, _)| offset)
            .collect();
        for offset in overlaps {
            let old = self.chunks.remove(&offset).unwrap();
            if old.offset < chunk.offset {
                let mut start = old.bytes[..(chunk.offset - old.offset) as usize].to_vec();
                start.extend_from_slice(&chunk.bytes);
                chunk.bytes = start;
                chunk.offset = old.offset;
            }
            if old.next > chunk.next {
                chunk
                    .bytes
                    .extend_from_slice(&old.bytes[(chunk.next - old.offset) as usize..]);
                chunk.next = old.next;
            }
        }
        self.chunks.insert(chunk.offset, chunk);
    }
}

pub struct TranscriptChunk {
    pub offset: u64,
    pub next: u64,
    pub size: u64,
    pub bytes: Vec<u8>,
}

impl TryFrom<&TranscriptReply> for TranscriptChunk {
    type Error = Error;

    fn try_from(frame: &TranscriptReply) -> Result<Self, Error> {
        let invalid = || Error::Protocol("invalid transcript byte range".into());
        let offset = frame
            .offset
            .and_then(|v| v.try_into().ok())
            .ok_or_else(invalid)?;
        let next = frame
            .next
            .and_then(|v| v.try_into().ok())
            .ok_or_else(invalid)?;
        let size = frame
            .size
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
            bytes,
        })
    }
}

/// Open settings retain keys introduced by other Baude heads.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Settings(pub Map<String, Value>);

impl Settings {
    /// Reads an explicit settings file. An absent file means default settings.
    pub fn load(path: &Path) -> io::Result<Self> {
        let mut settings: Self = match fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other)?,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        for (old, new) in [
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
        ] {
            if let Some(value) = settings.0.get(old).cloned() {
                settings.0.entry(new).or_insert(value);
            }
        }
        Ok(settings)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct HostItem {
    pub host: String,
    pub id: String,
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
    pub sidebar_hosts: BTreeSet<String>,
    pub sidebar_groups: BTreeSet<String>,
    pub inbox_hosts: BTreeSet<String>,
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
    pub fn open_chat(&mut self, chat: HostItem) {
        if !self.chats.iter().any(|pane| pane.chat == chat) {
            self.chats.push(ChatPane {
                chat: chat.clone(),
                scroll: ScrollAnchor::End,
            });
        }
        self.selected_chat = Some(chat);
    }

    pub fn open_ask(&mut self, ask: HostItem) {
        if !self.inbox_tabs.contains(&ask) {
            self.inbox_tabs.push(ask.clone());
        }
        self.inbox_open = true;
        self.selected_ask = Some(ask);
    }
}
