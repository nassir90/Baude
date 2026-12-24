//! A chat's background work: the subagents and background processes its agent runs (chatview.tasks, windowdrafts'
//! task events, windowsignal.task_from_result / task_from_note), what both the Subagents and the Processes pages list,
//! and the artifacts named on the way (artifacts.rs). Read from what the host relays of the chat: its transcript's
//! pages (a task told of there, from_file, which no live event ends) and its agent's live stream (system task_*
//! messages), and settled against its listing (running_tasks): one its agent no longer runs is interrupted, not
//! running for ever. What each subagent is comes from its meta.json, and the transcript of
//! the one whose page is open from its own file, both by the host's subagents op (Subagents).

use std::{
    collections::{BTreeMap, HashMap},
    sync::Arc,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{
    Integer,
    types::{
        File, ReadFile, ReadFileOp, Session, SessionState, Subagents as SubagentsRequest,
        SubagentsOp, SubagentsReply,
    },
};
use regex::Regex;
use serde::Deserialize;
// Raw Claude stream-json frames, tool_use.input, and Subagents.have [size, mtime] wire tuples.
use serde_json::Value;

use super::{
    artifacts::{Artifact, Artifacts},
    rows::{Mark, Row, tree_order},
};
use crate::{
    chat::fmt_tokens,
    connection::{Client, Error},
    copy::say,
    history::{ChatBlock, ChatHistory, grouped},
    state::{Transcript, TranscriptChunk},
};

/// What a task's agent said of it in its usage (task_progress, task_notification).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    pub tool_uses: u64,
    pub total_tokens: u64,
    pub duration_ms: u64,
}

/// A background task (a command, a subagent), as its events and transcript have told of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Task {
    pub task_id: String,
    /// local_agent for a subagent; local_bash and the rest for a process.
    pub task_type: String,
    pub tool_use_id: Option<String>,
    /// Its title (task_started's description).
    pub description: Option<String>,
    /// running, completed, interrupted, failed, killed…
    pub status: String,
    /// What it's doing now (task_progress's description).
    pub activity: Option<String>,
    pub subagent_type: Option<String>,
    pub usage: Usage,
    pub prompt: Option<String>,
    pub output_file: Option<String>,
    pub summary: Option<String>,
    /// Told of by the transcript, which no live event will end.
    pub from_file: bool,
    /// Its usage is as its agent told it (task_progress, task_notification, its note). Else it's worked out from its
    /// file while its page is open (Subagents::usage).
    pub told_usage: bool,
}

fn deserialize_present<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawUsage {
    tool_uses: Option<u64>,
    total_tokens: Option<u64>,
    duration_ms: Option<u64>,
}

impl RawUsage {
    fn is_some(&self) -> bool {
        self.tool_uses.is_some() || self.total_tokens.is_some() || self.duration_ms.is_some()
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct TaskFields {
    task_id: Option<String>,
    task_type: Option<String>,
    tool_use_id: Option<String>,
    description: Option<String>,
    subagent_type: Option<String>,
    prompt: Option<String>,
    output_file: Option<String>,
    summary: Option<String>,
    status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_present")]
    activity: Option<Option<String>>,
    usage: Option<RawUsage>,
}

#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
struct CallFields {
    description: Option<String>,
    command: Option<String>,
    subagent_type: Option<String>,
    prompt: Option<String>,
}

/// What a subagent's meta.json says of it (Claude Code keeps one beside each one's transcript).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubagentMeta {
    /// The Agent call it's of.
    tool_use_id: Option<String>,
    /// The subagent it was started in, if it was one.
    parent_agent_id: Option<String>,
    agent_type: Option<String>,
    description: Option<String>,
    finished: Option<bool>,
}

#[derive(Clone, Default, Deserialize)]
struct TokenUsage {
    input_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    output_tokens: Option<u64>,
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum MessageContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum ContentBlock {
    Text(String),
    Object(BlockFields),
}

#[derive(Clone, Default, Deserialize)]
struct BlockFields {
    #[serde(rename = "type")]
    kind: Option<String>,
    id: Option<String>,
    name: Option<String>,
    // Raw tool-call input JSON (schema-open per tool).
    #[serde(default)]
    input: Value,
    text: Option<String>,
    tool_use_id: Option<String>,
    content: Option<Box<MessageContent>>,
}

#[derive(Clone, Default, Deserialize)]
struct FrameMessage {
    content: Option<MessageContent>,
    usage: Option<TokenUsage>,
}

#[derive(Clone, Default, Deserialize)]
struct WorkFrame {
    #[serde(rename = "type")]
    kind: Option<String>,
    subtype: Option<String>,
    parent_tool_use_id: Option<String>,
    timestamp: Option<String>,
    message: Option<FrameMessage>,
    tasks: Option<Vec<TaskFields>>,
    patch: Option<TaskFields>,
    #[serde(rename = "frameUrl")]
    frame_url: Option<String>,
    title: Option<String>,
    path: Option<String>,
    task_id: Option<String>,
    task_type: Option<String>,
    tool_use_id: Option<String>,
    description: Option<String>,
    subagent_type: Option<String>,
    prompt: Option<String>,
    output_file: Option<String>,
    summary: Option<String>,
    status: Option<String>,
    #[serde(default, deserialize_with = "deserialize_present")]
    activity: Option<Option<String>>,
    usage: Option<RawUsage>,
}

impl WorkFrame {
    fn into_task_fields(self) -> TaskFields {
        TaskFields {
            task_id: self.task_id,
            task_type: self.task_type,
            tool_use_id: self.tool_use_id,
            description: self.description,
            subagent_type: self.subagent_type,
            prompt: self.prompt,
            output_file: self.output_file,
            summary: self.summary,
            status: self.status,
            activity: self.activity,
            usage: self.usage,
        }
    }
}

impl Task {
    pub fn is_agent(&self) -> bool {
        self.task_type == "local_agent"
    }

    /// Its fields as an event (task_started, task_updated's patch, task_notification…) gives them.
    fn take(&mut self, fields: TaskFields) {
        if let Some(kind) = fields.task_type {
            self.task_type = kind;
        }
        for (value, slot) in [
            (fields.tool_use_id, &mut self.tool_use_id),
            (fields.description, &mut self.description),
            (fields.subagent_type, &mut self.subagent_type),
            (fields.prompt, &mut self.prompt),
            (fields.output_file, &mut self.output_file),
            (fields.summary, &mut self.summary),
        ] {
            if let Some(value) = value.filter(|v| !v.is_empty()) {
                *slot = Some(value);
            }
        }
        if let Some(status) = fields.status {
            self.status = status;
        }
        if let Some(activity) = fields.activity {
            self.activity = activity;
        }
        if let Some(usage) = fields.usage
            && usage.is_some()
        {
            self.told_usage = true;
            self.usage = Usage {
                tool_uses: usage.tool_uses.unwrap_or(self.usage.tool_uses),
                total_tokens: usage.total_tokens.unwrap_or(self.usage.total_tokens),
                duration_ms: usage.duration_ms.unwrap_or(self.usage.duration_ms),
            };
        }
    }
}

/// A tool call the chat made, as far as the side panel needs it: its name and what's read of its input (not all of
/// it: a chat's calls hold every file it's written).
#[derive(Clone, Debug, Default, PartialEq)]
struct Call {
    name: String,
    fields: CallFields,
    /// An Artifact call's whole input, any JSON (Artifacts::published reads it); null for the rest.
    artifact: Value,
}

impl Call {
    fn new(name: String, input: Value) -> Self {
        let mut call = Self { name, ..Self::default() };
        if call.base() == "Artifact" {
            call.artifact = input;
        } else {
            call.fields = CallFields::deserialize(input).unwrap_or_default();
        }
        call
    }

    /// Its tool's name without its server (mcp__x__Artifact: Artifact).
    fn base(&self) -> &str {
        self.name.rsplit("__").next().unwrap_or(&self.name)
    }

    /// Whether it starts a subagent.
    fn starts_agent(&self) -> bool {
        matches!(self.base(), "Agent" | "Task")
    }
}

/// A chat's background work, read as more of its transcript comes (update): only what came since is read.
#[derive(Clone, Debug, Default)]
pub struct Work {
    /// Its tasks, in the order they were first told of.
    pub tasks: Vec<Task>,
    index: HashMap<String, usize>,
    /// Its tool calls by tool_use_id.
    calls: HashMap<String, Call>,
    /// The call each call was made in (a subagent's own calls: the Agent call's id).
    pub parents: HashMap<String, String>,
    pub artifacts: Artifacts,
    pages: BTreeMap<u64, u64>,
    live: usize,
    /// The subagents' files' version and the tasks there were as they were last taken in (take_subagents).
    subagents_taken: Option<(u64, u64)>,
}

fn backgrounded() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"Command (?:running in background|was manually backgrounded by user) with ID: (\S+?)\.?\s+Output is being written to: (\S+)",
        )
        .unwrap()
    })
}

fn agent_id() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"agentId: (\w+)").unwrap())
}

/// Tags parsed from a `<task-notification>` block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskNotification {
    pub status: String,
    pub summary: String,
    pub task_id: String,
    pub tool_use_id: String,
    pub output_file: String,
    pub result: String,
    pub usage: String,
}

/// What a <task-notification> says (baudelib.transcripts.task_notification): its tags, or None for other text.
pub fn task_notification(text: &str) -> Option<TaskNotification> {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?s)^\s*<task-notification>(.*?)</task-notification>").unwrap()
    });
    let body = re.captures(text)?.get(1)?.as_str().to_owned();
    let tag = |name: &str| {
        Regex::new(&format!(r"(?s)<{name}>(.*?)</{name}>"))
            .ok()
            .and_then(|re| re.captures(&body))
            .map(|c| c[1].trim().to_owned())
            .unwrap_or_default()
    };
    Some(TaskNotification {
        status: tag("status"),
        summary: tag("summary"),
        task_id: tag("task-id"),
        tool_use_id: tag("tool-use-id"),
        output_file: tag("output-file"),
        result: tag("result"),
        usage: tag("usage"),
    })
}

/// A tool result's text (its blocks' text joined).
fn result_text(content: Option<&MessageContent>) -> String {
    match content {
        Some(MessageContent::Text(text)) => text.clone(),
        Some(MessageContent::Blocks(blocks)) => blocks
            .iter()
            .map(|b| match b {
                ContentBlock::Text(text) => text.as_str(),
                ContentBlock::Object(obj) => obj.text.as_deref().unwrap_or_default(),
            })
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    }
}

impl Work {
    pub fn task(&self, task_id: &str) -> Option<&Task> {
        self.index.get(task_id).map(|&i| &self.tasks[i])
    }

    /// The subagent task whose Agent call is tool_use_id.
    pub fn agent(&self, tool_use_id: &str) -> Option<&Task> {
        self.tasks
            .iter()
            .find(|t| t.is_agent() && t.tool_use_id.as_deref().unwrap_or(&t.task_id) == tool_use_id)
    }

    /// Takes in what came of transcript since it was last updated: false if nothing did. Read again from the start
    /// when the transcript was replaced (rotated, reopened).
    pub fn update(&mut self, transcript: &Transcript) -> bool {
        let replaced = self.pages.iter().any(|(offset, next)| {
            transcript
                .chunks
                .get(offset)
                .is_none_or(|chunk| chunk.next != *next)
        }) || transcript.live.len() < self.live;
        let last = self.pages.keys().next_back().copied();
        let earlier = transcript.chunks.keys().any(|offset| {
            !self.pages.contains_key(offset) && last.is_some_and(|last| *offset < last)
        });
        if replaced || earlier {
            *self = Self::default();
        }
        let pages: Vec<_> = transcript
            .chunks
            .values()
            .filter(|chunk| !self.pages.contains_key(&chunk.offset))
            .collect();
        if pages.is_empty() && transcript.live.len() == self.live {
            return replaced || earlier;
        }
        for chunk in pages {
            for line in chunk.bytes.split(|byte| *byte == b'\n') {
                if let Ok(frame) = serde_json::from_slice::<WorkFrame>(line) {
                    self.take_frame(frame, true);
                }
            }
            self.pages.insert(chunk.offset, chunk.next);
        }
        for frame in &transcript.live[self.live..] {
            if let Some(frame) = frame.read() {
                self.take_frame(frame, false);
            }
        }
        self.live = transcript.live.len();
        true
    }

    /// One raw agent stream-json frame of the chat (a transcript line, or a live message): from_file for a transcript's.
    pub fn take(&mut self, frame: &Value, from_file: bool) {
        if let Ok(parsed) = serde_json::from_value::<WorkFrame>(frame.clone()) {
            self.take_frame(parsed, from_file);
        }
    }

    fn take_frame(&mut self, frame: WorkFrame, from_file: bool) {
        match frame.kind.as_deref() {
            Some("assistant") => {
                let parent = frame.parent_tool_use_id.as_deref();
                if let Some(content) = frame.message.and_then(|m| m.content) {
                    match content {
                        MessageContent::Text(text) => self.artifacts.linked(&text),
                        MessageContent::Blocks(blocks) => {
                            for block in blocks {
                                let ContentBlock::Object(block) = block else {
                                    continue;
                                };
                                match block.kind.as_deref() {
                                    Some("tool_use") => {
                                        let Some(id) = block.id else {
                                            continue;
                                        };
                                        self.calls.insert(
                                            id.clone(),
                                            Call::new(block.name.unwrap_or_default(), block.input),
                                        );
                                        if let Some(parent) = parent {
                                            self.parents.insert(id, parent.to_owned());
                                        }
                                    }
                                    Some("text") => {
                                        self.artifacts.linked(block.text.as_deref().unwrap_or(""))
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            Some("user") => {
                if let Some(content) = frame.message.and_then(|m| m.content) {
                    match content {
                        MessageContent::Text(text) => self.note(&text),
                        MessageContent::Blocks(blocks) => {
                            for block in blocks {
                                let ContentBlock::Object(block) = block else {
                                    continue;
                                };
                                match block.kind.as_deref() {
                                    Some("tool_result") => {
                                        let id = block.tool_use_id.unwrap_or_default();
                                        let Some(call) = self.calls.get(&id).cloned() else {
                                            continue;
                                        };
                                        let text = result_text(block.content.as_deref());
                                        self.from_result(&id, &call, &text, from_file);
                                        if call.base() == "Artifact" {
                                            self.artifacts.published(&call.artifact, &text);
                                        }
                                    }
                                    Some("text") => {
                                        self.note(block.text.as_deref().unwrap_or(""))
                                    }
                                    _ => {}
                                }
                            }
                        }
                    }
                }
            }
            Some("system") => match frame.subtype.as_deref() {
                Some(
                    kind
                    @ ("task_started" | "task_progress" | "task_updated" | "task_notification"),
                ) => {
                    let kind = kind.to_owned();
                    let patch = frame.patch.clone();
                    self.event(&kind, frame.into_task_fields(), patch);
                }
                Some("background_tasks_changed") => {
                    for task in frame.tasks.into_iter().flatten() {
                        if let Some(id) = task.task_id.clone() {
                            let i = self.ensure(&id);
                            self.tasks[i].take(task);
                        }
                    }
                }
                _ => {}
            },
            Some("frame-link") => {
                if let Some(url) = frame.frame_url {
                    self.artifacts.add(Artifact {
                        url,
                        title: frame.title,
                        path: frame.path,
                        ..Artifact::default()
                    });
                }
            }
            _ => {}
        }
    }

    fn ensure(&mut self, task_id: &str) -> usize {
        if let Some(&i) = self.index.get(task_id) {
            return i;
        }
        self.tasks.push(Task {
            task_id: task_id.to_owned(),
            status: "running".into(),
            ..Task::default()
        });
        self.index.insert(task_id.to_owned(), self.tasks.len() - 1);
        self.tasks.len() - 1
    }

    /// A task event (windowdrafts.on_task_event).
    fn event(&mut self, kind: &str, mut fields: TaskFields, patch: Option<TaskFields>) {
        let Some(tid) = fields.task_id.clone().filter(|t| !t.is_empty()) else {
            return;
        };
        // (one told of by a subagent's file first, by its call's id: its own id from now on)
        if !self.index.contains_key(&tid)
            && let Some(call) = fields.tool_use_id.as_deref()
            && let Some(i) = self.index.remove(call)
        {
            self.tasks[i].task_id = tid.clone();
            self.index.insert(tid.clone(), i);
        }
        let i = self.ensure(&tid);
        let task = &mut self.tasks[i];
        let notification_status = fields.status.clone();
        match kind {
            "task_updated" => {
                if let Some(patch) = patch {
                    task.take(patch);
                }
            }
            "task_progress" => {
                // (its description is what it's doing now, not its title)
                fields.activity = Some(fields.description.take());
                fields.status = None;
                task.take(fields);
            }
            _ => {
                if kind != "task_notification" {
                    fields.status = None;
                }
                task.take(fields);
            }
        }
        if kind == "task_notification" {
            task.status = notification_status
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "completed".into());
        }
    }

    /// A tool result that says its call went on in the background (task_from_result): a task of its own.
    fn from_result(&mut self, tool_use_id: &str, call: &Call, text: &str, from_file: bool) {
        let cf = call.fields.clone();
        let (tid, info) = if let Some(m) = backgrounded().captures(text) {
            let tid = m[1].to_owned();
            let description = cf
                .description
                .filter(|d| !d.is_empty())
                .or(cf.command);
            (
                tid,
                TaskFields {
                    task_type: Some("local_bash".into()),
                    output_file: Some(m[2].trim_end_matches('.').to_owned()),
                    description,
                    ..TaskFields::default()
                },
            )
        } else if text.contains("Async agent launched")
            && let Some(m) = agent_id().captures(text)
        {
            let tid = m[1].to_owned();
            (
                tid,
                TaskFields {
                    task_type: Some("local_agent".into()),
                    description: cf.description,
                    subagent_type: cf.subagent_type,
                    prompt: cf.prompt,
                    ..TaskFields::default()
                },
            )
        } else {
            return;
        };
        if self.index.contains_key(&tid) {
            return;
        }
        let i = self.ensure(&tid);
        self.tasks[i].take(info);
        self.tasks[i].tool_use_id = Some(tool_use_id.to_owned());
        self.tasks[i].from_file = from_file;
    }

    /// A <task-notification> in the chat (task_from_note): its task ended (made, if its start isn't in what's read).
    fn note(&mut self, text: &str) {
        let Some(note) = task_notification(text) else {
            return;
        };
        let tid = note.task_id;
        if tid.is_empty() {
            return;
        }
        if !self.index.contains_key(&tid) {
            let call = self.calls.get(&note.tool_use_id);
            let kind = if call.is_some_and(Call::starts_agent) {
                "local_agent"
            } else {
                "local_bash"
            };
            let i = self.ensure(&tid);
            self.tasks[i].take(TaskFields {
                tool_use_id: Some(note.tool_use_id.clone()),
                task_type: Some(kind.into()),
                description: Some(note.summary.clone()),
                ..TaskFields::default()
            });
            self.tasks[i].from_file = true;
        }
        let summary = [&note.result, &note.summary]
            .into_iter()
            .find(|s| !s.is_empty())
            .cloned();
        // (its usage, as Claude Code writes it in the note: "total_tokens: 18000" a line)
        let mut usage = RawUsage::default();
        for line in note.usage.lines() {
            if let Some((key, value)) = line.split_once(':')
                && let Ok(n) = value.trim().parse::<u64>()
            {
                match key.trim() {
                    "tool_uses" => usage.tool_uses = Some(n),
                    "total_tokens" => usage.total_tokens = Some(n),
                    "duration_ms" => usage.duration_ms = Some(n),
                    _ => {}
                }
            }
        }
        self.event(
            "task_notification",
            TaskFields {
                task_id: Some(tid),
                tool_use_id: Some(note.tool_use_id),
                status: Some(if note.status.is_empty() {
                    "completed".into()
                } else {
                    note.status
                }),
                summary,
                output_file: Some(note.output_file),
                usage: usage.is_some().then_some(usage),
                ..TaskFields::default()
            },
            None,
        );
    }

    /// A task's status as the chat's listing settles it (settle_tasks, reconcile_tasks): one running that the host
    /// says its agent isn't running (its agent gone, or not among running_tasks) was interrupted.
    pub fn status<'a>(&self, task: &'a Task, listing: Option<&Session>) -> &'a str {
        if task.status != "running" {
            return &task.status;
        }
        let Some(listing) = listing else {
            return if task.from_file {
                "interrupted"
            } else {
                "running"
            };
        };
        let alive = if listing.state == Some(SessionState::Stopped) {
            false
        } else if let Some(running) = &listing.running_tasks {
            running.contains(&task.task_id)
        } else {
            // (an older host, without running_tasks: at least a command missing from commands has ended)
            task.is_agent()
                || listing
                    .commands
                    .iter()
                    .flatten()
                    .any(|c| c.id == task.task_id)
        };
        if alive { "running" } else { "interrupted" }
    }

    /// The Subagents page's rows: every subagent, newest first, each under the one that started it (update_agent).
    pub fn agent_rows(&self, listing: Option<&Session>) -> Vec<Row> {
        let rows = self
            .tasks
            .iter()
            .filter(|t| t.is_agent())
            .map(|task| {
                let id = task
                    .tool_use_id
                    .clone()
                    .unwrap_or_else(|| task.task_id.clone());
                let status = self.status(task, listing);
                Row {
                    parent: self.parent_agent(&id),
                    id,
                    title: task
                        .description
                        .clone()
                        .filter(|d| !d.is_empty())
                        .unwrap_or_else(|| say("side_panel.subagent", &[])),
                    code: false,
                    line: row_line(task, status),
                    mark: Mark::of(status),
                    depth: 0,
                }
            })
            .collect();
        tree_order(rows)
    }

    /// The subagent whose call tool_use_id was made in, if it was made in one.
    fn parent_agent(&self, tool_use_id: &str) -> Option<String> {
        let parent = self.parents.get(tool_use_id)?;
        self.agent(parent).map(|_| parent.clone())
    }

    /// The Processes page's rows: every background task but subagents, newest first (update_process).
    pub fn process_rows(&self, listing: Option<&Session>) -> Vec<Row> {
        let rows = self
            .tasks
            .iter()
            .filter(|t| !t.is_agent() && !t.task_type.is_empty())
            .map(|task| {
                let status = self.status(task, listing);
                let (title, code) = self.process_title(task);
                Row {
                    id: task.task_id.clone(),
                    parent: None,
                    title,
                    code,
                    line: row_line(task, status),
                    mark: Mark::of(status),
                    depth: 0,
                }
            })
            .collect();
        tree_order(rows)
    }

    /// The command a process runs (its call's), if it's known.
    pub fn command(&self, task: &Task) -> String {
        task.tool_use_id
            .as_ref()
            .and_then(|id| self.calls.get(id))
            .and_then(|c| c.fields.command.clone())
            .unwrap_or_default()
    }

    /// A process's title: Claude's words for it (its call's description, or the task's own where there's no
    /// command), else the command's first line (300 characters at most), as code (never our own summary of it).
    pub fn process_title(&self, task: &Task) -> (String, bool) {
        let call = task.tool_use_id.as_ref().and_then(|id| self.calls.get(id));
        let cmd = self.command(task);
        let said = call.and_then(|c| c.fields.description.clone()).unwrap_or_default();
        let desc = task.description.as_deref().unwrap_or("");
        if !said.trim().is_empty()
            || (!desc.trim().is_empty() && desc.trim() != cmd.trim() && cmd.is_empty())
        {
            let title = if said.is_empty() { desc } else { said.as_str() };
            return (title.to_owned(), false);
        }
        let whole = [cmd.as_str(), desc, task.task_id.as_str()]
            .into_iter()
            .find(|s| !s.trim().is_empty())
            .unwrap_or(&task.task_id);
        let first = whole.trim().lines().next().unwrap_or(&task.task_id);
        (first.chars().take(300).collect(), true)
    }

    /// How many of its subagents and processes are running (the status bar's count).
    pub fn running(&self, listing: Option<&Session>) -> (usize, usize) {
        let running = self
            .tasks
            .iter()
            .filter(|t| self.status(t, listing) == "running");
        running.fold((0, 0), |(agents, procs), t| {
            if t.is_agent() {
                (agents + 1, procs)
            } else {
                (agents, procs + 1)
            }
        })
    }

    /// The tasks running, for the status bar's button (the side panel's running_tasks hook): each one's description
    /// and whether it's a subagent.
    pub fn running_tasks(&self, listing: Option<&Session>) -> Vec<super::RunningTask> {
        self.tasks
            .iter()
            .filter(|t| self.status(t, listing) == "running")
            .map(|t| super::RunningTask {
                description: t.description.clone().unwrap_or_default(),
                subagent: t.is_agent(),
            })
            .collect()
    }

    /// The tasks running, for the status bar's tooltip: their descriptions.
    pub fn running_names(&self, listing: Option<&Session>) -> Vec<String> {
        self.tasks
            .iter()
            .filter(|t| self.status(t, listing) == "running")
            .map(|t| t.description.clone().unwrap_or_else(|| t.task_id.clone()))
            .collect()
    }
}

/// A task's line on its list row (row_line): what it's doing while it runs; once ended, nothing, unless it went wrong
/// in a way its mark doesn't say (failed, killed).
pub fn row_line(task: &Task, status: &str) -> String {
    match status {
        "running" => task.activity.clone().unwrap_or_default(),
        "completed" | "interrupted" => String::new(),
        other => other.to_owned(),
    }
}

/// A task's state and what it's done so far (describe, marked): for its page's header, under its title. Its type,
/// the endings its mark doesn't say, its tool uses, tokens and seconds, and what it's doing while it runs.
pub fn describe(task: &Task, status: &str) -> String {
    let mut bits = Vec::new();
    if let Some(kind) = task.subagent_type.as_ref().filter(|k| !k.is_empty()) {
        bits.push(kind.clone());
    }
    if !matches!(status, "running" | "completed" | "interrupted") {
        bits.push(status.to_owned());
    }
    let usage = &task.usage;
    if usage.tool_uses > 0 {
        bits.push(say(
            "side_panel.tool_uses",
            &[("n", usage.tool_uses.into())],
        ));
    }
    if usage.total_tokens > 0 {
        bits.push(say(
            "side_panel.tokens",
            &[("n", fmt_tokens(usage.total_tokens).into())],
        ));
    }
    if usage.duration_ms > 0 {
        bits.push(say(
            "time.seconds",
            &[(
                "seconds",
                format!("{:.1}", usage.duration_ms as f64 / 1000.).into(),
            )],
        ));
    }
    if status == "running"
        && let Some(activity) = task.activity.as_ref().filter(|a| !a.is_empty())
    {
        bits.push(activity.clone());
    }
    bits.join(" · ")
}

// ------------------------------------------------------------------------------------------------- subagents' files

/// A chat's subagents' files, as the host's subagents op serves them: what each one's meta.json says of it, and the
/// transcript of the one whose page is open. The others' transcripts are never kept (a chat's come to hundreds of MB).
#[derive(Default)]
pub struct Subagents {
    /// What each subagent's meta.json says, by the subagent's id.
    metas: BTreeMap<String, SubagentMeta>,
    /// What the host's told is held of each file. Transcripts are in it only where the host is too old to leave them
    /// out: as had whole, so it doesn't send them.
    have: SubagentsHave,
    /// The listing's subagents mtime the metas were asked for at.
    stamp: Option<String>,
    /// Counts up as the metas change: what Work::take_subagents last took in is checked against it.
    version: u64,
    shown: Option<Shown>,
}

/// The subagent whose page is open: its transcript as it's drawn (not its bytes).
struct Shown {
    tool_use_id: String,
    task_id: Option<String>,
    /// Its file's name, how much of it's been read, and the listing's mtime it was last asked for at.
    file: String,
    next: usize,
    stamp: Option<String>,
    /// The pages the history has read, their bytes let go.
    transcript: Transcript,
    history: ChatHistory,
    blocks: Vec<Arc<ChatBlock>>,
    spent: Spent,
}

/// Each file the host is told is held: `name -> (size_bytes, mtime)`.
type SubagentsHave = BTreeMap<String, (usize, i64)>;

/// What to ask a chat's host for next (Subagents::ask), for fetch_subagents.
pub struct SubagentsAsk {
    have: SubagentsHave,
    /// The one file to read on, and from where; None: every subagent's meta.json.
    one: Option<(String, usize)>,
}

/// What the host sent (fetch_subagents), for Subagents::take.
pub struct SubagentsGot {
    have: SubagentsHave,
    metas: Vec<(String, SubagentMeta)>,
    one: Option<Part>,
}

/// What's new of a subagent's transcript.
struct Part {
    file: String,
    offset: usize,
    next: usize,
    /// Its lines as a chat's (no longer marked as a sidechain, so they're drawn as a chat's are).
    lines: Vec<u8>,
    spent: Spent,
}

/// What a transcript's lines say the subagent's done: its tool calls, the tokens its last reply had in play (input,
/// cache and output, as the CLI's total_tokens counts them), and when its first and last messages were (ms).
#[derive(Clone, Copy, Default)]
struct Spent {
    tool_uses: u64,
    total_tokens: u64,
    first: Option<i64>,
    last: Option<i64>,
}

impl Spent {
    fn line(&mut self, frame: WorkFrame) {
        if let Some(at) = frame
            .timestamp
            .as_deref()
            .and_then(|t| t.parse::<jiff::Timestamp>().ok())
        {
            let ms = at.as_millisecond();
            self.first = Some(self.first.map_or(ms, |f| f.min(ms)));
            self.last = Some(self.last.map_or(ms, |l| l.max(ms)));
        }
        if frame.kind.as_deref() != Some("assistant") {
            return;
        }
        let Some(message) = frame.message else { return };
        if let Some(MessageContent::Blocks(blocks)) = message.content {
            self.tool_uses += blocks
                .iter()
                .filter(|b| matches!(b, ContentBlock::Object(o) if o.kind.as_deref() == Some("tool_use")))
                .count() as u64;
        }
        if let Some(u) = message.usage {
            let total = u.input_tokens.unwrap_or(0)
                + u.cache_creation_input_tokens.unwrap_or(0)
                + u.cache_read_input_tokens.unwrap_or(0)
                + u.output_tokens.unwrap_or(0);
            if total > 0 {
                self.total_tokens = total;
            }
        }
    }

    /// later's added: what the lines after these say.
    fn add(&mut self, later: Spent) {
        self.tool_uses += later.tool_uses;
        if later.total_tokens > 0 {
            self.total_tokens = later.total_tokens;
        }
        self.first = self.first.into_iter().chain(later.first).min();
        self.last = self.last.into_iter().chain(later.last).max();
    }

    fn usage(&self) -> Usage {
        Usage {
            tool_uses: self.tool_uses,
            total_tokens: self.total_tokens,
            duration_ms: match (self.first, self.last) {
                (Some(first), Some(last)) => (last - first).max(0) as u64,
                _ => 0,
            },
        }
    }
}

/// The subagent's id in its file's name (agent-<id>.meta.json), None for a transcript's.
fn meta_id(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".meta.json")?;
    Some(stem.strip_prefix("agent-").unwrap_or(stem))
}

impl Shown {
    fn of(tool_use_id: &str, task_id: Option<&str>) -> Self {
        Self {
            tool_use_id: tool_use_id.to_owned(),
            task_id: task_id.map(str::to_owned),
            file: String::new(),
            next: 0,
            stamp: None,
            transcript: Transcript::default(),
            history: ChatHistory::default(),
            blocks: Vec::new(),
            spent: Spent::default(),
        }
    }

    fn take(&mut self, part: Part) {
        if part.file != self.file {
            return;
        }
        if part.offset == 0 && self.next > 0 {
            // (its file replaced, or cut short: read anew)
            let stamp = self.stamp.take();
            *self = Self {
                file: std::mem::take(&mut self.file),
                stamp,
                ..Self::of(&self.tool_use_id, self.task_id.as_deref())
            };
        } else if part.offset != self.next {
            return;
        }
        self.next = part.next;
        if part.lines.is_empty() {
            return;
        }
        self.spent.add(part.spent);
        let offset = self.transcript.size;
        let end = offset + part.lines.len() as u64;
        self.transcript.size = end;
        let page = |bytes: Arc<[u8]>| TranscriptChunk { offset, next: end, size: end, bytes };
        self.transcript.chunks.insert(offset, page(Arc::from(part.lines)));
        self.history.update(&self.transcript);
        // (read: only where it was is needed from here on)
        self.transcript.chunks.insert(offset, page(Arc::from([])));
        let blocks: Vec<_> = self.history.blocks.iter().cloned().map(Arc::new).collect();
        self.blocks = grouped(&blocks, &[]);
    }
}

impl Subagents {
    /// The subagent whose page is open: its Agent call's id and its task's. None: none is, and what was held of the
    /// last one's transcript is let go.
    pub fn show(&mut self, agent: Option<(&str, Option<&str>)>) {
        let Some((call, task_id)) = agent else {
            self.shown = None;
            return;
        };
        match &mut self.shown {
            // (its task told its own id since)
            Some(shown) if shown.tool_use_id == call => shown.task_id = task_id.map(str::to_owned),
            shown => *shown = Some(Shown::of(call, task_id)),
        }
    }

    /// What to ask the host for now, the listing's subagents mtime being stamp: every meta.json as any of the files
    /// change, then what's new of the transcript shown. None: nothing. Each is asked for once per stamp.
    pub fn ask(&mut self, stamp: Option<&str>) -> Option<SubagentsAsk> {
        let stamp = stamp.filter(|s| *s != "0")?;
        if self.stamp.as_deref() != Some(stamp) {
            self.stamp = Some(stamp.to_owned());
            return Some(SubagentsAsk { have: self.have.clone(), one: None });
        }
        let shown = self.shown.as_ref()?;
        let file = self.file_of(&shown.tool_use_id, shown.task_id.as_deref())?;
        let shown = self.shown.as_mut()?;
        if shown.file != file {
            *shown = Shown { file, ..Shown::of(&shown.tool_use_id, shown.task_id.as_deref()) };
        }
        if shown.stamp.as_deref() == Some(stamp) {
            return None;
        }
        shown.stamp = Some(stamp.to_owned());
        let mut have = self.have.clone();
        // (what's held of the others matters only to a host too old to send the one alone)
        if have.keys().all(|name| meta_id(name).is_some()) {
            have.clear();
        }
        Some(SubagentsAsk { have, one: Some((shown.file.clone(), shown.next)) })
    }

    /// The host's answer taken in.
    pub fn take(&mut self, got: SubagentsGot) {
        if let Some(part) = got.one {
            if let Some(shown) = &mut self.shown {
                shown.take(part);
            }
            return;
        }
        self.have = got.have;
        if !got.metas.is_empty() {
            self.version += 1;
            self.metas.extend(got.metas);
        }
    }

    /// The transcript's file of the subagent whose Agent call is tool_use_id (its meta.json names it; else by its
    /// task's id, the agent's: agent-<id>.jsonl).
    fn file_of(&self, tool_use_id: &str, task_id: Option<&str>) -> Option<String> {
        self.metas
            .iter()
            .find(|(_, meta)| meta.tool_use_id.as_deref() == Some(tool_use_id))
            .map(|(id, _)| id.as_str())
            .or(task_id)
            .map(|id| format!("agent-{id}.jsonl"))
    }

    /// The transcript of the subagent shown, as a chat's blocks.
    pub fn blocks(&self) -> &[Arc<ChatBlock>] {
        self.shown.as_ref().map_or(&[], |shown| &shown.blocks)
    }

    /// What the transcript of the subagent shown says it's done, as far as it's been read.
    pub fn usage(&self) -> Usage {
        self.shown.as_ref().map(|shown| shown.spent.usage()).unwrap_or_default()
    }

    /// The subagents started in another, each with the call it's of and the call that other's of: those that have
    /// finished in the order they did, then those that haven't.
    fn nested(&self) -> Vec<(&str, &str, &SubagentMeta)> {
        let mut out: Vec<_> = self
            .metas
            .iter()
            .filter_map(|(id, meta)| {
                let parent = self.metas.get(meta.parent_agent_id.as_deref()?)?;
                let at = self.have.get(&format!("agent-{id}.meta.json")).map(|(_, mtime)| *mtime);
                Some((at, meta.tool_use_id.as_deref()?, parent.tool_use_id.as_deref()?, meta))
            })
            .collect();
        out.sort_by_key(|(at, _, _, meta)| (meta.finished != Some(true), *at));
        out.into_iter().map(|(_, call, parent, meta)| (call, parent, meta)).collect()
    }
}

impl Work {
    /// What the subagents' files say of who started whom, taken in: a subagent's own subagents, whose starts were
    /// only in its agent's live stream, are told of by their meta.json (from_file).
    pub fn take_subagents(&mut self, files: &Subagents) {
        // (the same files, and no task since they were taken in: nothing to take in again)
        if self.subagents_taken == Some((files.version, self.tasks_now())) {
            return;
        }
        for (id, parent, meta) in files.nested() {
            self.parents.entry(id.to_owned()).or_insert_with(|| parent.to_owned());
            // (so a note of its end is known for a subagent's)
            self.calls
                .entry(id.to_owned())
                .or_insert_with(|| Call { name: "Agent".into(), ..Call::default() });
            if self.agent(id).is_none() {
                let i = self.ensure(id);
                self.tasks[i].take(TaskFields {
                    task_type: Some("local_agent".into()),
                    tool_use_id: Some(id.to_owned()),
                    description: meta.description.clone(),
                    subagent_type: meta.agent_type.clone(),
                    ..TaskFields::default()
                });
                self.tasks[i].from_file = true;
            }
            if meta.finished == Some(true)
                && let Some(task) = self.tasks.iter_mut().find(|t| t.tool_use_id.as_deref() == Some(id))
                && task.from_file
                && task.status == "running"
            {
                task.status = "completed".into();
            }
        }
        self.subagents_taken = Some((files.version, self.tasks_now()));
    }

    /// What of the tasks take_subagents reads, in a number: their ids, how they're known and their state (a task told
    /// its id, or set running again, since: taken in again).
    fn tasks_now(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for t in &self.tasks {
            (&t.task_id, &t.tool_use_id, &t.status, t.from_file).hash(&mut h);
        }
        h.finish()
    }
}

/// The host asked for what ask says of a chat's subagents' files, until it says there's no more.
pub async fn fetch_subagents(
    client: &Client,
    session: &str,
    ask: SubagentsAsk,
) -> Result<SubagentsGot, Error> {
    fetch_with(session, ask, |request| {
        let client = client.clone();
        async move { client.call(&request).await }
    })
    .await
}

/// How much a host too old to leave the transcripts out is asked for at a time: it sends some of each before it's told
/// it's had whole.
const OLD_HOST_LIMIT: i64 = 4096;
/// As many meta.json files as most chats have, in one answer; little enough that an old host's first answer is small.
const METAS_LIMIT: i64 = 64 << 10;

async fn fetch_with<F: Future<Output = Result<SubagentsReply, Error>>>(
    session: &str,
    ask: SubagentsAsk,
    call: impl Fn(SubagentsRequest) -> F,
) -> Result<SubagentsGot, Error> {
    let SubagentsAsk { mut have, one } = ask;
    let mut request = SubagentsRequest {
        op: SubagentsOp::Value,
        req: None,
        trace: None,
        session: session.to_owned(),
        name: one.as_ref().map(|(name, _)| name.clone()),
        metas: one.is_none().then_some(true),
        have: None,
        limit: one.is_none().then(|| METAS_LIMIT.into()),
    };
    let mut part = one.map(|(file, next)| {
        have.insert(file.clone(), (next, 0));
        Part { file, offset: next, next, lines: Vec::new(), spent: Spent::default() }
    });
    let mut metas = Vec::new();
    loop {
        // Wire schema `Subagents.have` maps each filename to a `[size, mtime]` JSON tuple.
        request.have = Some(
            have.iter()
                .map(|(name, (size, mtime))| (name.clone(), vec![Value::from(*size), Value::from(*mtime)]))
                .collect(),
        );
        let reply = match call(request.clone()).await {
            // (a host that refuses a field it doesn't know, rather than leaving it be: asked without)
            Err(Error::Refused { .. }) if request.name.is_some() || request.metas.is_some() => {
                request.name = None;
                request.metas = None;
                if part.is_none() {
                    request.limit = Some(OLD_HOST_LIMIT.into());
                }
                continue;
            }
            reply => reply?,
        };
        let more = reply.more == Some(true);
        let mut new = false;
        for file in reply.files.into_iter().flatten() {
            let Some(name) = file.name else { continue };
            let int = |n: Option<Integer>| n.and_then(|n| n.as_i64()).unwrap_or(0);
            let size = |n: Option<Integer>| int(n).max(0) as usize;
            let (offset, next, whole) = (size(file.offset), size(file.next), size(file.size));
            let mtime = int(file.mtime.flatten());
            let data = file.data.unwrap_or_default();
            let held = if let Some(part) = part.as_mut().filter(|part| part.file == name) {
                if !data.is_empty() {
                    part.take(offset, next, &STANDARD.decode(&data).unwrap_or_default());
                }
                (part.next, mtime)
            } else if let Some(id) = meta_id(&name) {
                if !data.is_empty()
                    && let Ok(meta) = serde_json::from_slice(&STANDARD.decode(&data).unwrap_or_default())
                {
                    metas.push((id.to_owned(), meta));
                }
                (next, mtime)
            } else {
                // (a transcript not asked for: the host is too old to leave it out. Said to be had whole from here on,
                // so no more of it is sent)
                if part.is_none() {
                    request.limit = Some(OLD_HOST_LIMIT.into());
                }
                (whole, mtime)
            };
            new |= have.insert(name, held) != Some(held);
        }
        // (an answer with nothing new in it: more would never end)
        if !more || !new {
            return Ok(SubagentsGot { have, metas, one: part });
        }
    }
}

impl Part {
    /// data, whole lines of the file from offset to next, put after what's been read of it.
    fn take(&mut self, offset: usize, next: usize, data: &[u8]) {
        if offset == 0 && self.next > 0 {
            // (its file replaced, or cut short: read anew)
            *self = Self { file: std::mem::take(&mut self.file), offset: 0, next: 0, lines: Vec::new(), spent: Spent::default() };
        } else if offset != self.next {
            return;
        }
        self.next = next;
        for line in data.split(|b| *b == b'\n') {
            // Raw agent transcript JSONL line: preserve arbitrary fields while stripping sidechain markers.
            if let Ok(mut frame) = serde_json::from_slice::<BTreeMap<String, Value>>(line) {
                frame.remove("isSidechain");
                frame.remove("parent_tool_use_id");
                self.lines.extend(serde_json::to_vec(&frame).unwrap_or_default());
                self.lines.push(b'\n');
            }
            if let Ok(frame) = serde_json::from_slice(line) {
                self.spent.line(frame);
            }
        }
    }
}

/// The last 4000 bytes of a process's output (read_tail), through its host (read_file), else from this machine.
pub async fn output_tail(client: Option<&Client>, session: &str, path: &str) -> String {
    const LIMIT: u64 = 4000;
    if let Some(client) = client {
        let read = async |offset: u64, limit: u64| -> Result<File, Error> {
            let ask = ReadFile {
                op: ReadFileOp::Value,
                req: None,
                trace: None,
                path: Some(path.to_owned()),
                limit: Some(Integer::from(limit as i64)),
                offset: Some(Integer::from(offset as i64)),
                session: Some(session.to_owned()),
            };
            client.call(&ask).await
        };
        if let Ok(first) = read(0, 1).await
            && first.error.is_none()
        {
            let size = first
                .size
                .as_ref()
                .and_then(|n| n.as_i64())
                .unwrap_or(0)
                .max(0) as u64;
            let from = size.saturating_sub(LIMIT);
            if let Ok(reply) = read(from, LIMIT).await {
                let data = STANDARD
                    .decode(reply.data.as_deref().unwrap_or(""))
                    .unwrap_or_default();
                let text = String::from_utf8_lossy(&data).into_owned();
                return if from > 0 {
                    format!("… {text}")
                } else {
                    text
                };
            }
        }
    }
    local_tail(path, LIMIT)
}

fn local_tail(path: &str, limit: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let size = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let from = size.saturating_sub(limit);
    let _ = file.seek(SeekFrom::Start(from));
    let mut data = Vec::new();
    let _ = file.read_to_end(&mut data);
    let text = String::from_utf8_lossy(&data).into_owned();
    if from > 0 {
        format!("… {text}")
    } else {
        text
    }
}

/// A task stopped (stop_task): its agent asked to, through the chat's input.
pub async fn stop_task(client: &Client, session: &str, task_id: &str) -> Result<(), Error> {
    client
        .control(
            session,
            &crate::chat::ControlRequest::StopTask {
                task_id: task_id.to_owned(),
            },
        )
        .await
        .map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(s: &str) -> Value {
        serde_json::from_str(s).unwrap()
    }

    fn live(frames: Vec<Value>) -> Transcript {
        Transcript {
            live: frames.into_iter().map(|frame| crate::state::LiveMessage::from(&frame)).collect(),
            ..Transcript::default()
        }
    }

    #[test]
    fn events_make_tasks_and_rows() {
        let mut work = Work::default();
        let transcript = live(vec![
            raw(r#"{"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "toolu_ag1", "name": "Agent", "input": {"description": "Audit"}}]}}"#),
            raw(r#"{"type": "system", "subtype": "task_started", "task_id": "ag1", "tool_use_id": "toolu_ag1", "description": "Audit", "task_type": "local_agent", "subagent_type": "Explore"}"#),
            raw(r#"{"type": "assistant", "parent_tool_use_id": "toolu_ag1", "message": {"content": [{"type": "tool_use", "id": "toolu_in", "name": "Agent", "input": {"description": "Inner"}}]}}"#),
            raw(r#"{"type": "system", "subtype": "task_started", "task_id": "in", "tool_use_id": "toolu_in", "description": "Inner", "task_type": "local_agent"}"#),
            raw(r#"{"type": "system", "subtype": "task_progress", "task_id": "ag1", "description": "Running Grep", "usage": {"total_tokens": 9000, "tool_uses": 1}}"#),
            raw(r#"{"type": "system", "subtype": "task_notification", "task_id": "in", "status": "completed"}"#),
            raw(r#"{"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "toolu_bg", "name": "Bash", "input": {"command": "sleep 2; make"}}]}}"#),
            raw(r#"{"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_bg", "content": "Command running in background with ID: bg1. Output is being written to: /tmp/x."}]}}"#),
        ]);
        assert!(work.update(&transcript));
        assert!(!work.update(&transcript));
        let rows = work.agent_rows(None);
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].id.as_str(), rows[0].depth), ("toolu_ag1", 0));
        assert_eq!(rows[0].line, "Running Grep");
        assert_eq!(
            (rows[1].id.as_str(), rows[1].depth, rows[1].mark),
            ("toolu_in", 1, Mark::Done)
        );
        let procs = work.process_rows(None);
        assert_eq!(procs.len(), 1);
        assert!(procs[0].code);
        assert_eq!(procs[0].title, "sleep 2; make");
        assert_eq!(
            work.task("bg1").unwrap().output_file.as_deref(),
            Some("/tmp/x")
        );
        let task = work.task("ag1").unwrap();
        assert!(describe(task, "running").contains("Explore"));
        assert_eq!(work.running(None), (1, 1));
    }

    /// A host's subagents op over files by name, as each age of host answers it.
    struct Host {
        files: BTreeMap<&'static str, String>,
        /// Whether it knows name and metas; if not, whether it refuses them (or takes no notice).
        knows: bool,
        refuses: bool,
        asked: std::cell::Cell<usize>,
        sent: std::cell::Cell<usize>,
    }

    impl Host {
        fn new(knows: bool, refuses: bool) -> Self {
            let outer = [
                r#"{"type": "user", "isSidechain": true, "timestamp": "2026-12-07T10:00:00.000Z", "message": {"content": "go"}}"#,
                r#"{"type": "assistant", "isSidechain": true, "timestamp": "2026-12-07T10:00:00.900Z", "message": {"usage": {"input_tokens": 9000, "cache_read_input_tokens": 8000, "output_tokens": 1000}, "content": [{"type": "text", "text": "Looking"}, {"type": "tool_use", "id": "toolu_in", "name": "Agent", "input": {"description": "Inner"}}]}}"#,
            ];
            let long = format!("{{\"type\": \"user\", \"message\": {{\"content\": \"{}\"}}}}\n", "x".repeat(1000));
            Self {
                files: BTreeMap::from([
                    ("agent-in1.jsonl", long.repeat(500)),
                    ("agent-in1.meta.json", r#"{"toolUseId": "toolu_in", "parentAgentId": "out1", "description": "Inner", "agentType": "Explore", "finished": true}"#.into()),
                    ("agent-in2.jsonl", long.repeat(500)),
                    ("agent-in2.meta.json", r#"{"toolUseId": "toolu_in2", "parentAgentId": "out1", "description": "Inner 2"}"#.into()),
                    ("agent-out1.jsonl", outer.iter().map(|l| format!("{l}\n")).collect()),
                    ("agent-out1.meta.json", r#"{"toolUseId": "toolu_out", "description": "Outer"}"#.into()),
                ]),
                knows,
                refuses,
                asked: Default::default(),
                sent: Default::default(),
            }
        }

        fn answer(&self, ask: SubagentsRequest) -> Result<SubagentsReply, Error> {
            self.asked.set(self.asked.get() + 1);
            if self.refuses && (ask.name.is_some() || ask.metas.is_some()) {
                return Err(Error::Refused { error: "no such field".into(), code: None, detail: None });
            }
            let have = ask.have.unwrap_or_default();
            let mut room = ask.limit.and_then(|n| n.as_i64()).unwrap_or(1 << 20);
            let (mut files, mut more) = (Vec::new(), false);
            for (name, text) in &self.files {
                if self.knows
                    && (ask.name.as_deref().is_some_and(|n| n != *name)
                        || ask.metas == Some(true) && !name.ends_with(".meta.json"))
                {
                    continue;
                }
                let at = have.get(*name).and_then(|h| h[0].as_u64()).unwrap_or(0) as usize;
                if at != text.len() && room <= 0 {
                    more = true;
                    break;
                }
                // (whole lines, one at least)
                let mut end = text.len();
                if name.ends_with(".jsonl") && end - at > room as usize {
                    end = at + text[at..at + room as usize].rfind('\n').unwrap_or_else(|| text[at..].find('\n').unwrap()) + 1;
                }
                room -= (end - at) as i64;
                more |= end < text.len();
                self.sent.set(self.sent.get() + end - at);
                files.push(baude_wire::types::SubagentFile {
                    name: Some((*name).into()),
                    size: Some(Integer::from(text.len() as i64)),
                    mtime: Some(Some(Integer::from(1))),
                    offset: Some(Integer::from(at as i64)),
                    next: Some(Integer::from(end as i64)),
                    data: Some(STANDARD.encode(&text[at..end])),
                });
            }
            Ok(SubagentsReply { op: baude_wire::types::SubagentsReplyOp::Value, req: None, session: "s".into(), files: Some(files), more: Some(more) })
        }

        /// Everything files wants now, asked for and taken in: how many bytes that sent.
        async fn give(&self, files: &mut Subagents, stamp: &str) -> usize {
            self.sent.set(0);
            while let Some(ask) = files.ask(Some(stamp)) {
                files.take(fetch_with("s", ask, |request| std::future::ready(self.answer(request))).await.unwrap());
            }
            self.sent.get()
        }
    }

    fn started() -> Work {
        let mut work = Work::default();
        work.take(
            &raw(r#"{"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "toolu_out", "name": "Agent", "input": {"description": "Outer"}}]}}"#),
            true,
        );
        work.take(
            &raw(r#"{"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_out", "content": "Async agent launched successfully.\nagentId: out1 (internal ID)"}]}}"#),
            true,
        );
        work
    }

    #[tokio::test]
    async fn subagents_are_listed_by_their_meta_files_and_only_the_open_ones_transcript_is_read() {
        for (knows, refuses) in [(true, false), (false, false), (false, true)] {
            let host = Host::new(knows, refuses);
            let (mut work, mut files) = (started(), Subagents::default());
            let all: usize = host.files.values().map(String::len).sum();
            // (the list: no transcript's kept, and an old host sends little of them)
            let sent = host.give(&mut files, "1").await;
            assert!(sent < if knows { 400 } else { all / 5 }, "{sent} of {all}, knows {knows}, refuses {refuses}");
            assert!(files.blocks().is_empty());
            work.take_subagents(&files);
            let rows = work.agent_rows(None);
            let ids: Vec<_> = rows.iter().map(|r| (r.id.as_str(), r.depth, r.mark)).collect();
            assert_eq!(
                ids,
                [
                    ("toolu_out", 0, Mark::Interrupted),
                    ("toolu_in2", 1, Mark::Interrupted),
                    ("toolu_in", 1, Mark::Done)
                ]
            );
            assert_eq!(work.agent("toolu_in").unwrap().subagent_type.as_deref(), Some("Explore"));
            // (its page opened: its transcript alone, as a chat's)
            files.show(Some(("toolu_out", Some("out1"))));
            let sent = host.give(&mut files, "1").await;
            assert_eq!(sent, host.files["agent-out1.jsonl"].len());
            assert_eq!(files.blocks().len(), 3);
            assert_eq!(files.usage(), Usage { tool_uses: 1, total_tokens: 18000, duration_ms: 900 });
            // (nothing's changed: nothing asked)
            assert!(files.ask(Some("1")).is_none());
            // (its page shut: let go)
            files.show(None);
            assert!(files.blocks().is_empty());
            assert_eq!(files.usage(), Usage::default());
        }
    }

    #[tokio::test]
    async fn an_open_subagents_transcript_is_read_on_as_it_grows_and_anew_when_replaced() {
        let mut host = Host::new(true, false);
        let mut files = Subagents::default();
        files.show(Some(("toolu_out", None)));
        host.give(&mut files, "1").await;
        let more = "{\"type\": \"user\", \"timestamp\": \"2026-12-07T10:00:02.000Z\", \"message\": {\"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"toolu_in\", \"content\": \"28\"}]}}\n{\"type\": \"assistant\", \"message\": {\"content\": [{\"type\": \"text\", \"text\": \"Done\"}]}}\n";
        host.files.get_mut("agent-out1.jsonl").unwrap().push_str(more);
        assert_eq!(host.give(&mut files, "2").await, more.len());
        assert_eq!(files.blocks().len(), 4);
        assert!(files.blocks().iter().any(|b| matches!(&**b, ChatBlock::Tool(t) if t.output.as_deref() == Some("28"))));
        assert_eq!(files.usage(), Usage { tool_uses: 1, total_tokens: 18000, duration_ms: 2000 });
        // (a page longer than one answer, then another one opened in its place)
        files.show(Some(("toolu_in", None)));
        assert!(files.blocks().is_empty());
        host.give(&mut files, "2").await;
        assert_eq!(files.shown.as_ref().unwrap().next, host.files["agent-in1.jsonl"].len());
        assert_eq!(files.blocks().len(), 500);
    }

    #[test]
    fn a_call_keeps_only_whats_read_of_its_input() {
        let big = "x".repeat(100_000);
        let write = Call::new("Write".into(), serde_json::json!({"file_path": "/a", "content": big}));
        assert_eq!(write, Call { name: "Write".into(), ..Call::default() });
        let bash = Call::new("Bash".into(), serde_json::json!({"command": "make"}));
        assert_eq!(bash.fields.command.as_deref(), Some("make"));
        let artifact = Call::new("mcp__x__Artifact".into(), serde_json::json!({"file_path": "/a.html"}));
        assert_eq!(artifact.artifact["file_path"], "/a.html");
    }

    #[test]
    fn notes_end_tasks_and_listing_settles_the_rest() {
        let mut work = Work::default();
        work.take(
            &raw(r#"{"type": "user", "message": {"content": "<task-notification>\n<task-id>b1</task-id>\n<tool-use-id>t</tool-use-id>\n<status>failed</status>\n<summary>x</summary>\n</task-notification>"}}"#),
            true,
        );
        let task = work.task("b1").unwrap().clone();
        assert_eq!(task.status, "failed");
        assert_eq!(row_line(&task, "failed"), "failed");
        work.take(
            &raw(r#"{"type": "system", "subtype": "task_started", "task_id": "b2", "task_type": "local_bash"}"#),
            false,
        );
        let b2 = work.task("b2").unwrap().clone();
        let listing: Session = serde_json::from_str(r#"{"id": "s", "running_tasks": []}"#).unwrap();
        assert_eq!(work.status(&b2, Some(&listing)), "interrupted");
        let listing: Session =
            serde_json::from_str(r#"{"id": "s", "running_tasks": ["b2"]}"#).unwrap();
        assert_eq!(work.status(&b2, Some(&listing)), "running");
    }
}
