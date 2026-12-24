//! A chat's background work: the subagents and background processes its agent runs (chatview.tasks, windowdrafts'
//! task events, windowsignal.task_from_result / task_from_note), what both the Subagents and the Processes pages list,
//! and the artifacts named on the way (artifacts.rs). Read from what the host relays of the chat: its transcript's
//! pages (a task told of there, from_file, which no live event ends) and its agent's live stream (system task_*
//! messages), and settled against its listing (running_tasks): one its agent no longer runs is interrupted, not
//! running for ever. A subagent's own transcript comes from the host's subagents op (Subagents).

use std::{
    cell::RefCell,
    collections::{BTreeMap, HashMap},
    rc::Rc,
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
    /// Its usage as its agent told it (task_progress, task_notification, its note), not worked out from its file.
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

#[derive(Default, Deserialize)]
struct CallFields {
    description: Option<String>,
    command: Option<String>,
    subagent_type: Option<String>,
    prompt: Option<String>,
}

#[derive(Default, Deserialize)]
struct SubagentMeta {
    #[serde(rename = "toolUseId")]
    tool_use_id: Option<String>,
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
    is_error: Option<bool>,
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

/// A tool call the chat made, as far as the side panel needs it: its name and input.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Call {
    pub name: String,
    /// Raw tool-call JSON input (arbitrary JSON per tool).
    pub input: Value,
}

impl Call {
    /// Its tool's name without its server (mcp__x__Artifact: Artifact).
    pub fn base(&self) -> &str {
        self.name.rsplit("__").next().unwrap_or(&self.name)
    }

    fn fields(&self) -> CallFields {
        serde_json::from_value(self.input.clone()).unwrap_or_default()
    }
}

/// A chat's background work, read as more of its transcript comes (update): only what came since is read.
#[derive(Clone, Debug, Default)]
pub struct Work {
    /// Its tasks, in the order they were first told of.
    pub tasks: Vec<Task>,
    index: HashMap<String, usize>,
    /// Its tool calls by tool_use_id.
    pub calls: HashMap<String, Call>,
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
            self.take(frame, false);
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
                                            Call {
                                                name: block.name.unwrap_or_default(),
                                                input: block.input,
                                            },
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
                                            self.artifacts.published(&call.input, &text);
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
        let cf = call.fields();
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
            let kind = if call.is_some_and(|c| matches!(c.base(), "Agent" | "Task")) {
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
            .and_then(|c| c.fields().command)
            .unwrap_or_default()
    }

    /// A process's title: Claude's words for it (its call's description, or the task's own where there's no
    /// command), else the command's first line (300 characters at most), as code (never our own summary of it).
    pub fn process_title(&self, task: &Task) -> (String, bool) {
        let call = task.tool_use_id.as_ref().and_then(|id| self.calls.get(id));
        let cmd = self.command(task);
        let said = call.and_then(|c| c.fields().description).unwrap_or_default();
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

/// A chat's subagents' files as the host's subagents op serves them (read_subagents): each one's transcript, read on
/// from where the copy here is, and its meta.json (the Agent call it's of).
#[derive(Clone, Debug, Default)]
pub struct Subagents {
    /// Each file by name: (size, mtime, its bytes so far).
    files: BTreeMap<String, (i64, Option<i64>, Vec<u8>)>,
    /// The listing's subagents mtime these were fetched at.
    pub stamp: Option<String>,
    /// Counts up as the files change (take): what Work::take_subagents last took in is checked against it.
    version: u64,
    /// What reading the files gave, kept till they change: each subagent's usage, who started whom, every line.
    read: Rc<RefCell<SubagentsRead>>,
}

/// What reading a chat's subagents' files gave, kept till they change (a live chat is told of its newest lines many
/// times a minute, and each time every subagent's transcript was decoded again on the main thread).
#[derive(Debug, Default)]
struct SubagentsRead {
    usage: HashMap<(String, Option<String>), Usage>,
    parents: Option<Rc<Vec<(String, String)>>>,
    frames: Option<Rc<Vec<(String, WorkFrame)>>>,
}

impl std::fmt::Debug for WorkFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("WorkFrame")
    }
}

/// Each subagent file the client already has: `name -> (size_bytes, mtime)`.
pub type SubagentsHave = BTreeMap<String, (usize, i64)>;

impl Subagents {
    /// What to send the host as have: where each file's copy is.
    pub fn have(&self) -> SubagentsHave {
        self.files
            .iter()
            .map(|(name, (_, mtime, bytes))| (name.clone(), (bytes.len(), mtime.unwrap_or(0))))
            .collect()
    }

    /// The host's answer taken in.
    pub fn take(&mut self, reply: &SubagentsReply) {
        // (what was read of them is read again as they change)
        self.version += 1;
        *self.read.borrow_mut() = SubagentsRead::default();
        for file in reply.files.iter().flatten() {
            let Some(name) = file.name.clone() else {
                continue;
            };
            let data = STANDARD
                .decode(file.data.as_deref().unwrap_or(""))
                .unwrap_or_default();
            let entry = self.files.entry(name.clone()).or_default();
            let offset = file
                .offset
                .as_ref()
                .and_then(|n| n.as_i64())
                .unwrap_or(0)
                .max(0) as usize;
            if name.ends_with(".jsonl") {
                if offset == 0 || offset != entry.2.len() {
                    entry.2.truncate(offset.min(entry.2.len()));
                    if offset > entry.2.len() {
                        continue;
                    }
                }
                entry.2.extend_from_slice(&data);
            } else if !data.is_empty() || offset == 0 {
                entry.2 = data;
            }
            entry.0 = file
                .size
                .as_ref()
                .and_then(|n| n.as_i64())
                .unwrap_or(entry.0);
            entry.1 = file
                .mtime
                .clone()
                .flatten()
                .and_then(|n| n.as_i64())
                .or(entry.1);
        }
    }

    /// The transcript file of the subagent whose Agent call is tool_use_id (its meta.json names it; else by its task's
    /// id, the agent's: agent-<id>.jsonl).
    fn file_of(&self, tool_use_id: &str, task_id: Option<&str>) -> Option<&Vec<u8>> {
        let by_meta = self.files.iter().find_map(|(name, (_, _, bytes))| {
            let stem = name.strip_suffix(".meta.json")?;
            let meta: SubagentMeta = serde_json::from_slice(bytes).ok()?;
            (meta.tool_use_id.as_deref() == Some(tool_use_id)).then(|| format!("{stem}.jsonl"))
        });
        let name = by_meta.or_else(|| task_id.map(|id| format!("agent-{id}.jsonl")))?;
        self.files.get(&name).map(|(_, _, bytes)| bytes)
    }

    /// The subagent's transcript, as a chat's (its lines no longer marked as a sidechain, so they're drawn as a chat's
    /// are), for the frontends' transcript drawing.
    pub fn transcript(&self, tool_use_id: &str, task_id: Option<&str>) -> Transcript {
        let mut transcript = Transcript::default();
        let Some(bytes) = self.file_of(tool_use_id, task_id) else {
            return transcript;
        };
        let mut out = Vec::new();
        for line in bytes.split(|b| *b == b'\n') {
            // Raw agent transcript JSONL line: preserve arbitrary fields while stripping sidechain markers.
            if let Ok(mut frame) = serde_json::from_slice::<BTreeMap<String, Value>>(line) {
                frame.remove("isSidechain");
                frame.remove("parent_tool_use_id");
                out.extend(serde_json::to_vec(&frame).unwrap_or_default());
                out.push(b'\n');
            }
        }
        let size = out.len() as u64;
        transcript.size = size;
        transcript.chunks.insert(
            0,
            TranscriptChunk {
                offset: 0,
                next: size,
                size,
                bytes: std::sync::Arc::from(out),
            },
        );
        transcript
    }

    /// Every line of each subagent's transcript, with the Agent call it's of (its meta.json's).
    fn frames(&self) -> Rc<Vec<(String, WorkFrame)>> {
        if let Some(kept) = self.read.borrow().frames.clone() {
            return kept;
        }
        let read = Rc::new(self.frames_read());
        self.read.borrow_mut().frames = Some(Rc::clone(&read));
        read
    }

    fn frames_read(&self) -> Vec<(String, WorkFrame)> {
        let mut out = Vec::new();
        for (name, (_, _, bytes)) in &self.files {
            let Some(stem) = name.strip_suffix(".jsonl") else {
                continue;
            };
            let Some(owner) = self
                .files
                .get(&format!("{stem}.meta.json"))
                .and_then(|m| serde_json::from_slice::<SubagentMeta>(&m.2).ok())
                .and_then(|m| m.tool_use_id)
            else {
                continue;
            };
            for line in bytes.split(|b| *b == b'\n') {
                if let Ok(frame) = serde_json::from_slice::<WorkFrame>(line) {
                    out.push((owner.clone(), frame));
                }
            }
        }
        out
    }

    /// What a subagent's own transcript says it's done (its file: the Agent call tool_use_id is of, else agent-<task
    /// id>.jsonl): its tool calls, the tokens its last reply had in play (input, cache and output, as the CLI's
    /// total_tokens counts them), and the time from its first message to its last.
    pub fn usage(&self, tool_use_id: &str, task_id: Option<&str>) -> Usage {
        let key = (tool_use_id.to_owned(), task_id.map(str::to_owned));
        if let Some(kept) = self.read.borrow().usage.get(&key) {
            return kept.clone();
        }
        let usage = self.usage_read(tool_use_id, task_id);
        self.read.borrow_mut().usage.insert(key, usage.clone());
        usage
    }

    fn usage_read(&self, tool_use_id: &str, task_id: Option<&str>) -> Usage {
        let mut usage = Usage::default();
        let Some(bytes) = self.file_of(tool_use_id, task_id) else {
            return usage;
        };
        let (mut first, mut last) = (None::<i64>, None::<i64>);
        for line in bytes.split(|b| *b == b'\n') {
            let Ok(frame) = serde_json::from_slice::<WorkFrame>(line) else {
                continue;
            };
            if let Some(at) = frame
                .timestamp
                .as_deref()
                .and_then(|t| t.parse::<jiff::Timestamp>().ok())
            {
                let ms = at.as_millisecond();
                first = Some(first.map_or(ms, |f| f.min(ms)));
                last = Some(last.map_or(ms, |l| l.max(ms)));
            }
            if frame.kind.as_deref() != Some("assistant") {
                continue;
            }
            if let Some(message) = frame.message {
                if let Some(MessageContent::Blocks(blocks)) = message.content {
                    usage.tool_uses += blocks
                        .iter()
                        .filter(|b| {
                            matches!(b, ContentBlock::Object(o) if o.kind.as_deref() == Some("tool_use"))
                        })
                        .count() as u64;
                }
                if let Some(u) = message.usage {
                    let total = u.input_tokens.unwrap_or(0)
                        + u.cache_creation_input_tokens.unwrap_or(0)
                        + u.cache_read_input_tokens.unwrap_or(0)
                        + u.output_tokens.unwrap_or(0);
                    if total > 0 {
                        usage.total_tokens = total;
                    }
                }
            }
        }
        if let (Some(first), Some(last)) = (first, last) {
            usage.duration_ms = (last - first).max(0) as u64;
        }
        usage
    }

    /// The calls made in each subagent (the Agent call's id each file is of: its calls' parents), for nesting.
    fn parents(&self) -> Rc<Vec<(String, String)>> {
        if let Some(kept) = self.read.borrow().parents.clone() {
            return kept;
        }
        let read = Rc::new(self.parents_read());
        self.read.borrow_mut().parents = Some(Rc::clone(&read));
        read
    }

    fn parents_read(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        for (name, (_, _, bytes)) in &self.files {
            let Some(stem) = name.strip_suffix(".jsonl") else {
                continue;
            };
            let Some(meta) = self.files.get(&format!("{stem}.meta.json")) else {
                continue;
            };
            let Some(owner) = serde_json::from_slice::<SubagentMeta>(&meta.2)
                .ok()
                .and_then(|m| m.tool_use_id)
            else {
                continue;
            };
            for line in bytes.split(|b| *b == b'\n') {
                let Ok(frame) = serde_json::from_slice::<WorkFrame>(line) else {
                    continue;
                };
                if let Some(MessageContent::Blocks(blocks)) = frame.message.and_then(|m| m.content)
                {
                    for block in blocks {
                        if let ContentBlock::Object(b) = block
                            && b.kind.as_deref() == Some("tool_use")
                            && let Some(id) = b.id
                        {
                            out.push((id, owner.clone()));
                        }
                    }
                }
            }
        }
        out
    }
}

impl Work {
    /// What the subagents' files say of who started whom, taken in (a finished chat's nested subagents).
    pub fn take_subagents(&mut self, files: &Subagents) {
        // (the same files, and no task since they were taken in: nothing to take in again)
        let now = (files.version, self.tasks_now());
        if self.subagents_taken == Some(now) {
            return;
        }
        // (each subagent's numbers, where its stream and notes didn't give them: from its own transcript)
        for task in self.tasks.iter_mut().filter(|t| t.is_agent()) {
            let id = task
                .tool_use_id
                .clone()
                .unwrap_or_else(|| task.task_id.clone());
            if !task.told_usage {
                task.usage = files.usage(&id, Some(&task.task_id));
            }
        }
        for (id, parent) in files.parents().iter() {
            self.parents.entry(id.clone()).or_insert_with(|| parent.clone());
        }
        // (a subagent's own subagents, whose starts were only in its agent's live stream: told of by its file, its
        // Agent call and that call's result, from_file)
        let frames = files.frames();
        // (by reference: only what's taken in is copied)
        for (owner, frame) in frames.iter() {
            let is_assistant = frame.kind.as_deref() == Some("assistant");
            let Some(MessageContent::Blocks(blocks)) = frame.message.as_ref().and_then(|m| m.content.as_ref()) else {
                continue;
            };
            for block in blocks {
                let ContentBlock::Object(b) = block else {
                    continue;
                };
                if is_assistant
                    && b.kind.as_deref() == Some("tool_use")
                    && let Some(id) = b.id.clone()
                {
                    let call = Call {
                        name: b.name.clone().unwrap_or_default(),
                        input: b.input.clone(),
                    };
                    if matches!(call.base(), "Agent" | "Task") && self.agent(&id).is_none() {
                        let cf = call.fields();
                        let i = self.ensure(&id);
                        self.tasks[i].take(TaskFields {
                            task_type: Some("local_agent".into()),
                            tool_use_id: Some(id.clone()),
                            description: cf.description,
                            subagent_type: cf.subagent_type,
                            prompt: cf.prompt,
                            ..TaskFields::default()
                        });
                        self.tasks[i].from_file = true;
                    }
                    self.calls.entry(id.clone()).or_insert(call);
                    self.parents.entry(id).or_insert(owner.clone());
                } else if b.kind.as_deref() == Some("tool_result")
                    && let Some(id) = b.tool_use_id.as_ref()
                    && let Some(&i) = self.index.get(id)
                    && self.tasks[i].from_file
                    && self.tasks[i].status == "running"
                {
                    let text = result_text(b.content.as_deref());
                    if !text.contains("Async agent launched") {
                        self.tasks[i].status = if b.is_error == Some(true) {
                            "failed"
                        } else {
                            "completed"
                        }
                        .into();
                    }
                }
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
            (&t.task_id, &t.tool_use_id, &t.status, t.from_file, t.told_usage).hash(&mut h);
        }
        h.finish()
    }
}

/// The host asked for a chat's subagents' files, from where files has them, until it says there's no more.
pub async fn fetch_subagents(
    client: &Client,
    session: &str,
    mut have: SubagentsHave,
) -> Result<Vec<SubagentsReply>, Error> {
    let mut replies = Vec::new();
    for _ in 0..32 {
        let wire_have: BTreeMap<String, Vec<Value>> = have
            .iter()
            .map(|(name, (size, mtime))| {
                // Wire schema `Subagents.have` maps each filename to a `[size, mtime]` JSON tuple.
                (name.clone(), vec![Value::from(*size), Value::from(*mtime)])
            })
            .collect();
        let ask = SubagentsRequest {
            op: SubagentsOp::Value,
            req: None,
            trace: None,
            session: session.to_owned(),
            name: None,
            have: Some(wire_have),
            limit: None,
        };
        let reply: SubagentsReply = client.call(&ask).await?;
        let more = reply.more == Some(true);
        for file in reply.files.iter().flatten() {
            if let Some(name) = &file.name {
                let next = file
                    .next
                    .as_ref()
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0)
                    .max(0) as usize;
                let mtime = file
                    .mtime
                    .clone()
                    .flatten()
                    .and_then(|n| n.as_i64())
                    .unwrap_or(0);
                have.insert(name.clone(), (next, mtime));
            }
        }
        replies.push(reply);
        if !more {
            break;
        }
    }
    Ok(replies)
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
            live: frames.into_iter().map(std::sync::Arc::new).collect(),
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

    #[test]
    fn a_subagents_own_subagents_come_from_its_file() {
        use base64::Engine;
        let mut work = Work::default();
        work.take(
            &raw(r#"{"type": "assistant", "message": {"content": [{"type": "tool_use", "id": "toolu_out", "name": "Agent", "input": {"description": "Outer"}}]}}"#),
            true,
        );
        work.take(
            &raw(r#"{"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_out", "content": "Async agent launched successfully.\nagentId: out1 (internal ID)"}]}}"#),
            true,
        );
        let lines = [
            r#"{"type": "user", "timestamp": "2026-12-07T10:00:00.000Z", "message": {"content": "go"}}"#,
            r#"{"type": "assistant", "timestamp": "2026-12-07T10:00:00.900Z", "message": {"usage": {"input_tokens": 9000, "cache_read_input_tokens": 8000, "output_tokens": 1000}, "content": [{"type": "tool_use", "id": "toolu_in", "name": "Agent", "input": {"description": "Inner"}}]}}"#,
            r#"{"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "toolu_in", "content": "28"}]}}"#,
        ];
        let jsonl: String = lines.iter().map(|l| format!("{l}\n")).collect();
        let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
        let reply = SubagentsReply {
            op: baude_wire::types::SubagentsReplyOp::Value,
            req: None,
            session: "s".into(),
            files: Some(vec![
                baude_wire::types::SubagentFile {
                    name: Some("agent-out1.jsonl".into()),
                    size: Some(Integer::from(jsonl.len() as i64)),
                    mtime: Some(Some(Integer::from(1))),
                    offset: Some(Integer::from(0)),
                    next: Some(Integer::from(jsonl.len() as i64)),
                    data: Some(b64(&jsonl)),
                },
                baude_wire::types::SubagentFile {
                    name: Some("agent-out1.meta.json".into()),
                    size: Some(Integer::from(2)),
                    mtime: Some(Some(Integer::from(1))),
                    offset: Some(Integer::from(0)),
                    next: Some(Integer::from(2)),
                    data: Some(b64(r#"{"toolUseId": "toolu_out"}"#)),
                },
            ]),
            more: None,
        };
        let mut files = Subagents::default();
        files.take(&reply);
        work.take_subagents(&files);
        let rows = work.agent_rows(None);
        let ids: Vec<_> = rows
            .iter()
            .map(|r| (r.id.as_str(), r.depth, r.mark))
            .collect();
        assert_eq!(
            ids,
            [
                ("toolu_out", 0, Mark::Interrupted),
                ("toolu_in", 1, Mark::Done)
            ]
        );
        assert!(!files.transcript("toolu_out", None).chunks.is_empty());
        let outer = work.agent("toolu_out").unwrap();
        assert_eq!(
            outer.usage,
            Usage {
                tool_uses: 1,
                total_tokens: 18000,
                duration_ms: 900
            }
        );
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
