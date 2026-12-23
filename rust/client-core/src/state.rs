//! Shared desktop state. Apply connection updates in the order they arrive.

use std::collections::{BTreeMap, BTreeSet};
#[cfg(not(target_arch = "wasm32"))]
use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::types::{
    AppsUpdate, Attached, ChatDraft, ChatQueue, Claude, DraftChanged, InboxAsk, InboxChanged,
    InboxReply, Info, QueueChanged, Session, Sessions, Stopping, TaskRunReply, TasksReply,
    TranscriptReply, TurnEnded,
};
#[cfg(not(target_arch = "wasm32"))]
use notify::{RecommendedWatcher, RecursiveMode};
#[cfg(not(target_arch = "wasm32"))]
use notify_debouncer_mini::{DebounceEventResult, Debouncer, new_debouncer};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
#[cfg(not(target_arch = "wasm32"))]
use tokio::sync::watch;

use crate::{
    connection::{Error, valid_id},
    hosts::HostBook,
};

#[derive(Default)]
pub struct AppState {
    pub hosts: HostBook,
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
    /// What the host relayed of an MCP server the head runs for one of its sessions (start's app_tools):
    /// mcp_open, mcp, mcp_late and mcp_close frames, in order, till the head takes them (Network::relayed).
    pub relayed: Vec<Value>,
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
                let mut packet = packet;
                if let Some(asks) = packet["asks"].as_array_mut() {
                    asks.retain(|ask| known_status(&ask["status"]));
                }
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
                if !known_status(&packet["ask"]["status"]) {
                    // A status from a newer host: not listed, and one listed before it changed is dropped.
                    if let Some(id) = packet["ask"]["id"].as_str().filter(|id| valid_id(id)) {
                        self.ask_drafts.remove(id);
                        self.inbox.retain(|ask| ask.id != id);
                    }
                    return Ok(());
                }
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
                    self.transcripts.entry(id.clone()).or_default().attached();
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
            Some("mcp_open" | "mcp" | "mcp_late" | "mcp_close") => self.relayed.push(packet),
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

fn known_status(status: &Value) -> bool {
    matches!(
        status.as_str(),
        Some("waiting" | "stopped" | "answered" | "withdrawn")
    )
}

#[derive(Default)]
pub struct Transcript {
    /// Raw JSONL byte ranges, including earlier pages loaded out of order. Ranges never overlap.
    pub chunks: BTreeMap<u64, TranscriptChunk>,
    pub size: u64,
    /// Live agent frames received since attaching. History offsets refer only to persisted bytes.
    pub live: Vec<Value>,
    /// How many times live has been emptied (the connection lost): a reader that counts what it's read of live
    /// starts again from its start when this changes.
    pub cleared: u64,
    /// Where the frames since the chat was last attached start in live, and how many times it's been attached:
    /// those before came before the transcript was read again (a chat's history reads from live_from after a
    /// re-attach; a session kept nowhere, as Meta's, has only live, and reads it all).
    pub live_from: usize,
    pub attaches: u64,
}

impl Transcript {
    /// The live frames emptied: the connection gone.
    pub fn clear_live(&mut self) {
        self.live.clear();
        self.live_from = 0;
        self.cleared += 1;
    }

    /// Attached again: what comes from now is read after the transcript's pages, read again.
    pub fn attached(&mut self) {
        self.live_from = self.live.len();
        self.attaches += 1;
    }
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
            bytes,
        })
    }
}

/// Open settings retain keys introduced by other Baude heads.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Settings(pub Map<String, Value>);

impl Settings {
    /// Full-width text: the chat's column as wide as the window, not at most gap.chat-max.
    pub fn full_width(&self) -> bool {
        self.0
            .get("full_width")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// {session id: the group a chat's been put in, "" for none} (sessionlist.chat_groups).
    pub fn chat_groups(&self) -> BTreeMap<String, String> {
        self.0
            .get("chat_groups")
            .and_then(Value::as_object)
            .map(|found| {
                found
                    .iter()
                    .filter_map(|(id, group)| Some((id.clone(), group.as_str()?.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The groups made (New Group…), empty or not (sessionlist.made_groups).
    pub fn made_groups(&self) -> Vec<String> {
        self.0
            .get("group_names")
            .and_then(Value::as_array)
            .map(|found| {
                found
                    .iter()
                    .filter_map(Value::as_str)
                    .filter(|name| !name.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }

    /// Where the Python desktop keeps settings.json, which Baude and Record share.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn default_path() -> io::Result<PathBuf> {
        use etcetera::BaseStrategy;
        let strategy = etcetera::choose_base_strategy().map_err(io::Error::other)?;
        Ok(strategy.config_dir().join("baude/settings.json"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Reads the default settings file. An absent file means default settings.
    pub fn load_default() -> io::Result<Self> {
        Self::load(&Self::default_path()?)
    }

    #[cfg(not(target_arch = "wasm32"))]
    /// Reads a settings file. An absent file means default settings.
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

    #[cfg(not(target_arch = "wasm32"))]
    /// Writes the settings whole beside the file and moves them into place, so another app reading them as
    /// they are written never sees half of them.
    /// A settings file made new (the first save, Baude's or Record's) has full-width text on (widgets.save_settings).
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let mut fresh = self.clone();
        if !path.exists() {
            fresh.0.entry("full_width").or_insert(Value::Bool(true));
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
        let (target, sender) = (path.clone(), Arc::clone(&current));
        let mut watcher = new_debouncer(Self::SETTLE, move |events: DebounceEventResult| {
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
    pub fn update(&self, changes: Map<String, Value>) -> io::Result<()> {
        let mut settings = Settings::load(&self.path)?;
        if !self.path.exists() {
            settings.0.insert("full_width".into(), Value::Bool(true));
        }
        settings.0.extend(changes);
        self.current.send_replace(settings.clone());
        settings.save(&self.path)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, Hash)]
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
    /// Meta's page shown in the main area (opened from its row under the Inbox).
    pub meta_open: bool,
    pub inbox_tabs: Vec<HostItem>,
    pub selected_ask: Option<HostItem>,
    pub dismissed_inbox_open: bool,
    pub sidebar_groups: BTreeSet<String>,
    pub sidebar_hosts: BTreeSet<String>,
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
        self.meta_open = false;
    }

    pub fn open_ask(&mut self, ask: HostItem) {
        if !self.inbox_tabs.contains(&ask) {
            self.inbox_tabs.push(ask.clone());
        }
        self.show_inbox();
        self.selected_ask = Some(ask);
    }

    /// The Inbox shown in the main area, in Meta's place if it was there.
    pub fn show_inbox(&mut self) {
        self.inbox_open = true;
        self.meta_open = false;
    }

    /// Meta shown in the main area, in the Inbox's place if it was there.
    pub fn show_meta(&mut self) {
        self.meta_open = true;
        self.inbox_open = false;
    }
}
