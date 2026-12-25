//! A chat's background work: the subagents and background processes its agent runs, from its
//! task events: what both the Subagents and the Processes pages list,
//! and the artifacts named on the way (artifacts.rs). Read from what the host relays of the chat: its transcript's
//! pages (a task told of there, from_file, which no live event ends) and its agent's live stream (system task_*
//! messages), and settled against its listing (running_tasks): one its agent no longer runs is interrupted, not
//! running for ever. What each subagent is comes from its meta.json, by the host's
//! subagents op; the transcript of the one whose page is open is read as a chat's is (Subagents, opening::open_agent).

use std::{
    collections::{BTreeMap, HashMap},
    sync::{Arc, Weak},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_agentdone::Done;
use baude_wire::{
    Integer,
    types::{
        File, ReadFile, ReadFileOp, Session, Subagents as SubagentsRequest,
        SubagentsOp, SubagentsReply,
    },
};
use serde::Deserialize;
// Raw Claude stream-json frames, tool_use.input, and Subagents.have [size, mtime] wire tuples.
use serde_json::Value;

use super::{
    artifacts::{Artifact, Artifacts, publishes},
    rows::{Mark, Row, tree_order},
    told::{runs, started, task_notification},
};
use crate::{
    chat::fmt_tokens,
    connection::{Client, Error},
    copy::say,
    history::{ChatBlock, ChatHistory, HistoryUpdate, grouped, kept_blocks},
    network::Network,
    state::{HostItem, Transcript, TranscriptChunk},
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
pub struct SubagentMeta {
    /// The Agent call it's of.
    tool_use_id: Option<String>,
    /// The subagent it was started in, if it was one.
    parent_agent_id: Option<String>,
    agent_type: Option<String>,
    description: Option<String>,
    finished: Option<bool>,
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
}

#[derive(Clone, Default, Deserialize)]
struct WorkFrame {
    #[serde(rename = "type")]
    kind: Option<String>,
    subtype: Option<String>,
    parent_tool_use_id: Option<String>,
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
    /// The whole input of a call that can publish an artifact, any JSON (Artifacts::published reads it); null for the
    /// rest.
    artifact: Value,
}

impl Call {
    fn new(name: String, input: Value) -> Self {
        let mut call = Self { name, ..Self::default() };
        if publishes(&call.name) {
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
                                        let name = block.name.unwrap_or_default();
                                        self.artifacts.called(&name, &block.input);
                                        self.calls.insert(
                                            id.clone(),
                                            Call::new(name, block.input),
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
                                        self.artifacts.published(&call.name, &call.artifact, &text);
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

    /// A task event.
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
        let Some((tid, output_file)) = started(text) else { return };
        let info = if output_file.is_some() {
            TaskFields {
                task_type: Some("local_bash".into()),
                output_file,
                description: cf.description.filter(|d| !d.is_empty()).or(cf.command),
                ..TaskFields::default()
            }
        } else {
            TaskFields {
                task_type: Some("local_agent".into()),
                description: cf.description,
                subagent_type: cf.subagent_type,
                prompt: cf.prompt,
                ..TaskFields::default()
            }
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
        let alive = match listing {
            Some(listing) => runs(&task.task_id, task.is_agent(), listing),
            None => !task.from_file,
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
        bits.push(crate::when::span((usage.duration_ms as f64 / 1000.).max(1.)));
    }
    if status == "running"
        && let Some(activity) = task.activity.as_ref().filter(|a| !a.is_empty())
    {
        bits.push(activity.clone());
    }
    bits.join(" · ")
}

// ------------------------------------------------------------------------------------------------- subagents' files

/// A chat's subagents' files: what each one's meta.json says of it, and the transcript of the one whose page is open,
/// held and read as a chat's is (state::agent_transcript, opening), from its end. The others' transcripts are never read
/// (a chat's come to hundreds of MB).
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

/// What a subagent's own file says of it: what it was started for, and whether it's over.
pub struct Told {
    pub description: Option<String>,
    pub finished: bool,
}

/// The subagent whose page is open.
pub struct AgentPage<'a> {
    /// Its Agent call's id, and its task's once that's known.
    pub call: &'a str,
    pub task: Option<&'a str>,
    /// Whether what it's done is wanted (Subagents::usage): not where its own stream or note says.
    pub counted: bool,
}

/// Its transcript as it's drawn: what's held of it is among its host's chats'.
struct Shown {
    tool_use_id: String,
    task_id: Option<String>,
    counted: bool,
    /// Its file's name, the transcript it's held as, and the listing's mtime it was last asked for at.
    file: String,
    item: Option<HostItem>,
    stamp: Option<String>,
    history: ChatHistory,
    /// What of the transcript the history has (Subagents::read): its revision, its pages, its size.
    has: Option<Has>,
    arcs: Vec<Arc<ChatBlock>>,
    blocks: Vec<Arc<ChatBlock>>,
    /// blocks have changed since they were last asked about (Subagents::changed): Some(true), an earlier page come among
    /// what has.
    changed: Option<bool>,
    /// What's come is being read apart (Reading).
    reading: Option<Arc<()>>,
    /// It's been asked for.
    opened: bool,
    done: Option<Counted>,
    /// Whether that's been asked for of what's held now.
    counting: bool,
    /// Where the page before what's held was last asked for from.
    earlier: Option<u64>,
}

/// A transcript's revision, how many pages of it are held, from where to where, its size.
type Has = (Weak<()>, usize, Option<(u64, u64)>, u64);

/// What a transcript's lines say its subagent's done: all those before to, of that revision of it.
pub struct Counted {
    done: Done,
    to: u64,
    of: Weak<()>,
}

/// What's come of a transcript, for its history to be read (run) apart from the window: its first pages, or all that's
/// held of it again as an earlier page has come.
pub struct Reading {
    token: Arc<()>,
    has: Has,
    history: ChatHistory,
    update: Option<HistoryUpdate>,
}

impl Reading {
    pub fn run(mut self) -> Self {
        if let Some(update) = self.update.take() {
            self.history.apply_snapshot(update);
        }
        self
    }
}

/// Each file the host is told is held: `name -> (size_bytes, mtime)`.
type SubagentsHave = BTreeMap<String, (usize, i64)>;

/// What to ask a chat's host for next (Subagents::ask), for fetch_subagents.
pub struct SubagentsAsk {
    have: SubagentsHave,
    /// The one transcript to read on; None: every subagent's meta.json.
    one: Option<One>,
}

struct One {
    file: String,
    item: HostItem,
    /// Nothing of it's drawn, or it's just been opened: its newest first, whatever's held.
    anew: bool,
    /// What it's done is to be said too.
    count: bool,
}

/// What the host sent (fetch_subagents), for Subagents::take.
pub enum SubagentsGot {
    Metas { have: SubagentsHave, metas: Vec<(String, SubagentMeta)> },
    /// The transcript's read as far as it goes: what it says it's done, if that was asked.
    One { file: String, count: Option<Counted> },
}

/// The subagent's id in its file's name (agent-<id>.meta.json), None for a transcript's.
fn meta_id(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".meta.json")?;
    Some(stem.strip_prefix("agent-").unwrap_or(stem))
}

impl Shown {
    fn of(agent: &AgentPage) -> Self {
        Self {
            tool_use_id: agent.call.to_owned(),
            task_id: agent.task.map(str::to_owned),
            counted: agent.counted,
            file: String::new(),
            item: None,
            stamp: None,
            history: ChatHistory::default(),
            has: None,
            arcs: Vec::new(),
            blocks: Vec::new(),
            changed: None,
            reading: None,
            opened: false,
            done: None,
            counting: false,
            earlier: None,
        }
    }

    /// What's come of its transcript taken in, or to be read apart first.
    fn read(&mut self, network: &Network) -> Option<Reading> {
        let item = self.item.as_ref().filter(|_| self.reading.is_none())?;
        let read = network.read(|app| {
            let t = app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id).filter(|t| t.held().is_some())?;
            let has = (Arc::downgrade(&t.revision), t.chunks.len(), t.held(), t.size);
            let same = self.has.as_ref().is_some_and(|had| had.0.ptr_eq(&has.0) && (had.1, had.2, had.3) == (has.1, has.2, has.3));
            // (what's come since it was counted)
            let since = self.done.as_ref().filter(|d| !same && d.of.ptr_eq(&has.0)).map(|d| t.from(d.to));
            Some((!same).then(|| (has, since, self.history.snapshot(t))))
        });
        let Some(read) = read else {
            // (none of it's held any more, its chat gone from its host's list for a while: opened again. What's drawn stays
            // till then)
            if self.has.take().is_some() {
                (self.stamp, self.opened, self.earlier, self.done, self.counting) = (None, false, None, None, false);
            }
            return None;
        };
        let (has, since, update) = read?;
        match (&mut self.done, since) {
            (Some(count), Some(since)) => count.lines(&since),
            // (its file replaced: counted again)
            (Some(_), None) => (self.done, self.counting) = (None, false),
            _ => {}
        }
        if self.has.as_ref().is_some_and(|had| !had.0.ptr_eq(&has.0)) {
            self.earlier = None;
        }
        if let Some(history) = self.history.page_reader(&update) {
            let token = Arc::new(());
            self.reading = Some(Arc::clone(&token));
            return Some(Reading { token, has, history, update: Some(update) });
        }
        let rebuilds = self.history.rebuilds;
        self.history.apply_snapshot(update);
        self.drawn(has, self.history.rebuilds != rebuilds);
        None
    }

    fn drawn(&mut self, has: Has, rebuilt: bool) {
        self.has = Some(has);
        self.arcs = kept_blocks(&self.history.blocks, &self.arcs, rebuilt);
        self.blocks = grouped(&self.arcs, &self.blocks);
        self.changed = Some(rebuilt || self.changed == Some(true));
    }
}

impl Counted {
    /// The bytes that follow on: their whole lines.
    fn lines(&mut self, bytes: &[u8]) {
        let end = bytes.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
        bytes[..end].split(|b| *b == b'\n').for_each(|line| self.done.line(line));
        self.to += end as u64;
    }
}

impl Subagents {
    /// The subagent whose page is open. None: none is.
    pub fn show(&mut self, agent: Option<AgentPage>) {
        match (&mut self.shown, agent) {
            // (its task told its own id since)
            (Some(shown), Some(agent)) if shown.tool_use_id == agent.call => {
                (shown.task_id, shown.counted) = (agent.task.map(str::to_owned), agent.counted);
            }
            (shown, agent) => *shown = agent.as_ref().map(Shown::of),
        }
    }

    /// What the transcript shown is held as, once its file's known: whoever shows it holds on to it (Network::chat_opened)
    /// and lets it go after (chat_left).
    pub fn item(&self) -> Option<&HostItem> {
        self.shown.as_ref()?.item.as_ref()
    }

    /// What to ask chat's host for now, the listing's subagents mtime being stamp: every meta.json as any of the files
    /// change, then what's new of the transcript shown (first, where none of it's been read and its file is known: it's
    /// what's waited for). None: nothing. Each is asked for once per stamp.
    pub fn ask(&mut self, chat: &HostItem, stamp: Option<&str>) -> Option<SubagentsAsk> {
        let stamp = stamp.filter(|s| *s != "0")?;
        let file = self.shown.as_ref().and_then(|shown| self.file_of(&shown.tool_use_id, shown.task_id.as_deref()));
        let unread = file.is_some() && self.shown.as_ref().is_some_and(|shown| shown.stamp.is_none());
        if self.stamp.as_deref() != Some(stamp) && !unread {
            self.stamp = Some(stamp.to_owned());
            return Some(SubagentsAsk { have: self.have.clone(), one: None });
        }
        let (file, shown) = (file?, self.shown.as_mut()?);
        // (its host can be known by another id since, its chat with it)
        let item = HostItem { host: chat.host.clone(), id: crate::state::agent_transcript(&chat.id, &file) };
        if shown.item.as_ref() != Some(&item) {
            *shown = Shown {
                history: ChatHistory::of(&item.id),
                item: Some(item),
                file,
                ..Shown::of(&AgentPage { call: &shown.tool_use_id, task: shown.task_id.as_deref(), counted: shown.counted })
            };
        }
        let count = shown.counted && shown.done.is_none();
        if shown.stamp.as_deref() == Some(stamp) && (!count || shown.counting) {
            return None;
        }
        shown.stamp = Some(stamp.to_owned());
        shown.counting = count;
        let anew = !std::mem::replace(&mut shown.opened, true) || shown.blocks.is_empty();
        let mut have = self.have.clone();
        // (what's held of the others matters only to a host too old to send the one alone)
        if have.keys().all(|name| meta_id(name).is_some()) {
            have.clear();
        }
        let one = One {
            file: shown.file.clone(),
            item: shown.item.clone()?,
            anew,
            count,
        };
        Some(SubagentsAsk { have, one: Some(one) })
    }

    /// The host's answer taken in.
    pub fn take(&mut self, network: &Network, got: SubagentsGot) {
        match got {
            SubagentsGot::Metas { have, metas } => {
                self.have = have;
                if !metas.is_empty() {
                    self.version += 1;
                    self.metas.extend(metas);
                }
            }
            SubagentsGot::One { file, count } => {
                let Some(shown) = self.shown.as_mut().filter(|shown| shown.file == file) else { return };
                let (Some(mut count), Some(item)) = (count, &shown.item) else { return };
                let since = network.read(|app| {
                    let t = app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id)?;
                    count.of.ptr_eq(&Arc::downgrade(&t.revision)).then(|| t.from(count.to))
                });
                if let Some(since) = since {
                    count.lines(&since);
                    shown.done = Some(count);
                }
            }
        }
    }

    /// What's come of the transcript shown taken in (its pages come one by one while it's asked for). What's longer to
    /// read: for Reading::run, and then come.
    pub fn read(&mut self, network: &Network) -> Option<Reading> {
        self.shown.as_mut()?.read(network)
    }

    /// That read, if it's of what's still shown: read again then, for what's come meanwhile.
    pub fn come(&mut self, read: Reading) {
        if let Some(shown) = self.shown.as_mut().filter(|shown| shown.reading.as_ref().is_some_and(|t| Arc::ptr_eq(t, &read.token))) {
            shown.reading = None;
            shown.history = read.history;
            shown.drawn(read.has, true);
        }
    }

    /// Whether what's drawn has changed since this was last asked: Some(true), all of it read again (an earlier page's come
    /// in front).
    pub fn changed(&mut self) -> Option<bool> {
        self.shown.as_mut()?.changed.take()
    }

    /// The page before what's held of the transcript shown, for Client::read_chat_before: wanted as it's scrolled up to.
    /// Once per place.
    pub fn earlier(&mut self) -> Option<(HostItem, u64)> {
        let shown = self.shown.as_mut()?;
        let (first, _) = shown.has.as_ref()?.2.filter(|(first, _)| *first > 0 && shown.earlier != Some(*first))?;
        shown.earlier = Some(first);
        Some((shown.item.clone()?, first))
    }

    /// It didn't come: to be asked for again.
    pub fn earlier_failed(&mut self) {
        if let Some(shown) = &mut self.shown {
            shown.earlier = None;
        }
    }

    /// Whether there's more of the transcript shown before what's held.
    pub fn has_earlier(&self) -> bool {
        self.shown.as_ref().and_then(|shown| shown.has.as_ref()?.2).is_some_and(|(first, _)| first > 0)
    }

    /// What's asked for may not have come (its host lost on the way): asked for again.
    pub fn unasked(&mut self) {
        self.stamp = None;
        if let Some(shown) = &mut self.shown {
            (shown.stamp, shown.counting) = (None, false);
        }
    }

    /// What a subagent's meta.json says of it, once it's come.
    pub fn told(&self, tool_use_id: &str) -> Option<Told> {
        let meta = self.metas.values().find(|m| m.tool_use_id.as_deref() == Some(tool_use_id))?;
        Some(Told { description: meta.description.clone(), finished: meta.finished == Some(true) })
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

    /// What the transcript of the subagent shown says it's done (nothing till all of it's counted).
    pub fn usage(&self) -> Usage {
        let done = self.shown.as_ref().and_then(|shown| shown.done.as_ref()).map(|count| count.done).unwrap_or_default();
        Usage { tool_uses: done.tool_uses, total_tokens: done.total_tokens, duration_ms: done.duration_ms() }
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

/// chat's host asked for what ask says of its subagents' files, until it says there's no more. lifetime: gone once the
/// transcript asked for is shown no more.
pub async fn fetch_subagents(
    network: &Network,
    client: &Client,
    chat: &HostItem,
    ask: SubagentsAsk,
    lifetime: &Weak<()>,
) -> Result<SubagentsGot, Error> {
    let call = |request| {
        let client = client.clone();
        async move { client.call(&request).await }
    };
    let SubagentsAsk { have, one } = ask;
    let Some(One { file, item, anew, count }) = one else {
        return fetch_metas(&chat.id, have, call).await;
    };
    if client.agent_pages {
        crate::opening::open_agent(network, client, &item, lifetime, anew).await?;
    } else {
        fetch_whole(network, &chat.id, have, &file, &item, lifetime, call).await?;
    }
    let count = if count && lifetime.upgrade().is_some() { counted(network, client, chat, &file, &item).await? } else { None };
    crate::opening::fill_holes(network, client, &item, lifetime).await;
    Ok(SubagentsGot::One { file, count })
}

/// What a transcript says its subagent's done: its host's count of the lines before what's held, and those held.
async fn counted(network: &Network, client: &Client, chat: &HostItem, file: &str, item: &HostItem) -> Result<Option<Counted>, Error> {
    let now = |from: Option<u64>| {
        network.read(|app| {
            let t = app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id)?;
            Some((Arc::downgrade(&t.revision), t.held()?.0, from.map(|from| t.from(from)).unwrap_or_default()))
        })
    };
    let Some((of, first, _)) = now(None) else { return Ok(None) };
    let before = if first == 0 { Some(Done::default()) } else { done_before(client, &chat.id, file, first).await? };
    // (its file replaced meanwhile: counted again)
    let (Some(done), Some((_, _, held))) = (before, now(Some(first)).filter(|(is, ..)| is.ptr_eq(&of))) else { return Ok(None) };
    let mut count = Counted { done, to: first, of };
    count.lines(&held);
    Ok(Some(count))
}

fn held(network: &Network, item: &HostItem) -> Option<(u64, u64)> {
    network.read(|app| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id)?.held())
}

/// What a subagent's lines before there come to, its host's count.
async fn done_before(client: &Client, session: &str, file: &str, before: u64) -> Result<Option<Done>, Error> {
    let reply: SubagentsReply = client.call(&SubagentsRequest {
        name: Some(file.to_owned()),
        before: Some((before as i64).into()),
        ..request(session)
    }).await?;
    let done = reply.files.into_iter().flatten().find(|f| f.name.as_deref() == Some(file)).and_then(|f| f.done);
    let int = |n: Option<Integer>| n.and_then(|n| n.as_i64());
    Ok(done.map(|d| Done {
        tool_uses: int(d.tool_uses).unwrap_or(0).max(0) as u64,
        total_tokens: int(d.total_tokens).unwrap_or(0).max(0) as u64,
        first: int(d.first),
        last: int(d.last),
    }))
}

fn request(session: &str) -> SubagentsRequest {
    SubagentsRequest {
        op: SubagentsOp::Value,
        req: None,
        trace: None,
        session: session.to_owned(),
        name: None,
        metas: None,
        before: None,
        have: None,
        limit: None,
    }
}

/// How much a host too old to leave the transcripts out is asked for at a time: it sends some of each before it's told
/// it's had whole.
const OLD_HOST_LIMIT: i64 = 4096;
/// As many meta.json files as most chats have, in one answer; little enough that an old host's first answer is small.
const METAS_LIMIT: i64 = 64 << 10;

/// One file of the host's answers: its name, where its data starts and the next read does, its size, its data.
struct Sent {
    name: String,
    offset: usize,
    next: usize,
    size: usize,
    data: Vec<u8>,
}

/// The host asked by request till it says there's no more: take has each file it sends, and says how much of it's held
/// (None: it's one not asked for, from a host too old to leave it out: said to be had whole from here on, so no more of
/// it is sent).
async fn fetch_files<F: Future<Output = Result<SubagentsReply, Error>>>(
    mut request: SubagentsRequest,
    mut have: SubagentsHave,
    call: impl Fn(SubagentsRequest) -> F,
    mut take: impl FnMut(Sent) -> Option<usize>,
) -> Result<SubagentsHave, Error> {
    let of_metas = request.metas.is_some();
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
                (request.name, request.metas) = (None, None);
                if of_metas {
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
            let at = |n: Option<Integer>| int(n).max(0) as usize;
            let (size, mtime) = (at(file.size), int(file.mtime.flatten()));
            let data = STANDARD.decode(file.data.unwrap_or_default()).unwrap_or_default();
            let sent = Sent { name: name.clone(), offset: at(file.offset), next: at(file.next), size, data };
            let held = take(sent).unwrap_or_else(|| {
                if of_metas {
                    request.limit = Some(OLD_HOST_LIMIT.into());
                }
                size
            });
            new |= have.insert(name, (held, mtime)) != Some((held, mtime));
        }
        // (an answer with nothing new in it: more would never end)
        if !more || !new {
            return Ok(have);
        }
    }
}

/// Every subagent's meta.json that's changed.
async fn fetch_metas<F: Future<Output = Result<SubagentsReply, Error>>>(
    session: &str,
    have: SubagentsHave,
    call: impl Fn(SubagentsRequest) -> F,
) -> Result<SubagentsGot, Error> {
    let mut metas = Vec::new();
    let ask = SubagentsRequest { metas: Some(true), limit: Some(METAS_LIMIT.into()), ..request(session) };
    let have = fetch_files(ask, have, call, |sent| {
        let id = meta_id(&sent.name)?;
        if let Ok(meta) = serde_json::from_slice(&sent.data) {
            metas.push((id.to_owned(), meta));
        }
        Some(sent.next)
    }).await?;
    Ok(SubagentsGot::Metas { have, metas })
}

/// A subagent's transcript of a host that sends its files only from where they're had: all of it, from its start.
async fn fetch_whole<F: Future<Output = Result<SubagentsReply, Error>>>(
    network: &Network,
    session: &str,
    mut have: SubagentsHave,
    file: &str,
    item: &HostItem,
    lifetime: &Weak<()>,
    call: impl Fn(SubagentsRequest) -> F,
) -> Result<(), Error> {
    let mut next = held(network, item).map_or(0, |(_, end)| end as usize);
    have.insert(file.to_owned(), (next, 0));
    fetch_files(SubagentsRequest { name: Some(file.to_owned()), ..request(session) }, have, call, |sent| {
        if sent.name != file {
            return meta_id(&sent.name).map(|_| sent.next);
        }
        // (from its start again: its file replaced, or cut short)
        if !sent.data.is_empty() && (sent.offset == next || sent.offset == 0) && lifetime.upgrade().is_some() {
            next = sent.next;
            let [offset, next, size] = [sent.offset, sent.next, sent.size].map(|n| n as u64);
            network.page_came(item, TranscriptChunk { offset, next, size, bytes: sent.data.into() });
        }
        Some(next)
    }).await.map(drop)
}

/// The last 6000 bytes of a process's output, through its host (read_file), else from this machine.
pub async fn output_tail(client: Option<&Client>, session: &str, path: &str) -> String {
    const LIMIT: u64 = 6000;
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
                // (shorter than what's had: another file, from its start)
                let at = have.get(*name).and_then(|h| h[0].as_u64()).filter(|at| *at <= text.len() as u64).unwrap_or(0) as usize;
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
                    done: None,
                });
            }
            Ok(SubagentsReply { op: baude_wire::types::SubagentsReplyOp::Value, req: None, session: "s".into(), files: Some(files), more: Some(more) })
        }

        /// Everything files wants now, asked for and taken in: how many bytes that sent.
        async fn give(&self, network: &Network, files: &mut Subagents, stamp: &str) -> usize {
            self.sent.set(0);
            let lifetime = Arc::new(());
            while let Some(ask) = files.ask(&chat(), Some(stamp)) {
                let call = |request| std::future::ready(self.answer(request));
                let got = match ask.one {
                    None => fetch_metas("s", ask.have, call).await.unwrap(),
                    Some(One { file, item, count, .. }) => {
                        fetch_whole(network, "s", ask.have, &file, &item, &Arc::downgrade(&lifetime), call).await.unwrap();
                        SubagentsGot::One { file, count: count.then(|| count_of(network, &item, 0, Done::default())) }
                    }
                };
                files.take(network, got);
                read(files, network);
            }
            self.sent.get()
        }
    }

    /// What's come read, as the window does it apart: whether what's drawn changed, and was read again from its start.
    fn read(files: &mut Subagents, network: &Network) -> Option<bool> {
        while let Some(reading) = files.read(network) {
            assert!(files.read(network).is_none());
            files.come(reading.run());
        }
        files.changed()
    }

    fn count_of(network: &Network, item: &HostItem, from: u64, done: Done) -> Counted {
        network.read(|app| {
            let t = &app.hosts.remotes[&item.host].transcripts[&item.id];
            let mut count = Counted { done, to: from, of: Arc::downgrade(&t.revision) };
            count.lines(&t.from(from));
            count
        })
    }

    fn chat() -> HostItem {
        HostItem { host: "studio".into(), id: "s".into() }
    }

    fn network() -> Network {
        let network = Network::in_browser(Default::default());
        network.with_host("studio");
        network
    }

    /// The subagent of that call, its page open.
    fn page<'a>(call: &'a str, task: Option<&'a str>) -> Option<AgentPage<'a>> {
        Some(AgentPage { call, task, counted: true })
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
            let network = network();
            let all: usize = host.files.values().map(String::len).sum();
            // (the list: no transcript's kept, and an old host sends little of them)
            let sent = host.give(&network, &mut files, "1").await;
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
            files.show(page("toolu_out", Some("out1")));
            let sent = host.give(&network, &mut files, "1").await;
            assert_eq!(sent, host.files["agent-out1.jsonl"].len());
            assert_eq!(files.blocks().len(), 3);
            assert_eq!(files.usage(), Usage { tool_uses: 1, total_tokens: 18000, duration_ms: 900 });
            // (nothing's changed: nothing asked)
            assert!(files.ask(&chat(), Some("1")).is_none());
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
        let network = network();
        files.show(page("toolu_out", None));
        host.give(&network, &mut files, "1").await;
        let more = "{\"type\": \"user\", \"timestamp\": \"2026-12-07T10:00:02.000Z\", \"message\": {\"content\": [{\"type\": \"tool_result\", \"tool_use_id\": \"toolu_in\", \"content\": \"28\"}]}}\n{\"type\": \"assistant\", \"message\": {\"content\": [{\"type\": \"text\", \"text\": \"Done\"}]}}\n";
        host.files.get_mut("agent-out1.jsonl").unwrap().push_str(more);
        assert_eq!(host.give(&network, &mut files, "2").await, more.len());
        assert_eq!(files.blocks().len(), 4);
        assert!(files.blocks().iter().any(|b| matches!(&**b, ChatBlock::Tool(t) if t.output.as_deref() == Some("28"))));
        assert_eq!(files.usage(), Usage { tool_uses: 1, total_tokens: 18000, duration_ms: 2000 });
        // (a page longer than one answer, then another one opened in its place)
        files.show(page("toolu_in", None));
        assert!(files.blocks().is_empty());
        host.give(&network, &mut files, "2").await;
        assert_eq!(held(&network, files.item().unwrap()), Some((0, host.files["agent-in1.jsonl"].len() as u64)));
        assert_eq!(files.blocks().len(), 500);
        // (the first one's file written anew, shorter: what it said before isn't shown, nor counted)
        files.show(page("toolu_out", None));
        host.files.insert("agent-out1.jsonl", "{\"type\": \"user\", \"message\": {\"content\": \"again\"}}\n".into());
        host.give(&network, &mut files, "3").await;
        assert!(matches!(&files.blocks()[..], [b] if matches!(&**b, ChatBlock::User(t) if t == "again")), "{:?}", files.blocks());
        assert_eq!(files.usage(), Usage::default());
    }

    #[tokio::test]
    async fn a_page_before_whats_held_comes_in_front_and_whats_drawn_stays_the_same() {
        let network = network();
        let mut files = Subagents { metas: BTreeMap::from([("a1".into(), SubagentMeta { tool_use_id: Some("toolu_a".into()), ..Default::default() })]), stamp: Some("1".into()), ..Default::default() };
        let lines: Vec<String> = (0..6)
            .map(|i| format!("{{\"type\": \"assistant\", \"isSidechain\": true, \"message\": {{\"usage\": {{\"output_tokens\": {}}}, \"content\": [{{\"type\": \"text\", \"text\": \"said {i}\"}}]}}}}\n", 100 * (i + 1)))
            .collect();
        let before = lines[..3].iter().map(String::len).sum::<usize>() as u64;
        let whole = lines.concat();
        let put = |offset: u64, end: u64| {
            let bytes = whole.as_bytes()[offset as usize..end as usize].to_vec().into();
            network.page_came(files_item(), TranscriptChunk { offset, next: end, size: whole.len() as u64, bytes });
        };
        files.show(page("toolu_a", None));
        let ask = files.ask(&chat(), Some("1")).unwrap();
        assert!(ask.one.as_ref().is_some_and(|one| one.anew && one.count && one.item == *files_item()));
        // (its newest page: shown, what it's done not said till the host's counted what's before)
        // (from part way through the line before: that one's left out)
        put(before - 10, whole.len() as u64);
        assert_eq!(held(&network, files_item()), Some((before, whole.len() as u64)));
        assert!(read(&mut files, &network).is_some() && read(&mut files, &network).is_none());
        assert_eq!((files.blocks().len(), files.usage()), (3, Usage::default()));
        assert!(files.ask(&chat(), Some("1")).is_none());
        files.take(&network, SubagentsGot::One { file: "agent-a1.jsonl".into(), count: Some(count_of(&network, files_item(), before, Done { tool_uses: 7, total_tokens: 300, first: None, last: None })) });
        assert_eq!(files.usage(), Usage { tool_uses: 7, total_tokens: 600, duration_ms: 0 });
        // (scrolled up to: asked for once, again if it didn't come)
        assert_eq!(files.earlier(), Some((files_item().clone(), before)));
        assert_eq!(files.earlier(), None);
        files.earlier_failed();
        assert!(files.earlier().is_some());
        let drawn = files.blocks().to_vec();
        put(0, before);
        assert_eq!((read(&mut files, &network), read(&mut files, &network)), (Some(true), None));
        assert!(!files.has_earlier() && files.earlier().is_none());
        assert_eq!(files.blocks().len(), 6);
        assert!(drawn.iter().zip(&files.blocks()[3..]).all(|(a, b)| Arc::ptr_eq(a, b)));
        assert_eq!(files.usage(), Usage { tool_uses: 7, total_tokens: 600, duration_ms: 0 });
        // (asked on from there as it grows; its chat gone from its host's list and back: from its newest again)
        assert!(files.ask(&chat(), Some("1")).is_none());
        files.stamp = Some("2".into());
        assert!(files.ask(&chat(), Some("2")).unwrap().one.is_some_and(|one| !one.anew));
        network.gone("studio", &files_item().id);
        assert_eq!((read(&mut files, &network), files.blocks().len()), (None, 6));
        assert!(files.ask(&chat(), Some("2")).unwrap().one.is_some_and(|one| one.anew && one.count));
        // (its host known by another id: read from there)
        let renamed = HostItem { host: "studio-2".into(), id: "s".into() };
        assert!(files.ask(&renamed, Some("2")).unwrap().one.is_some_and(|one| one.anew && one.item.host == "studio-2"));
    }

    fn files_item() -> &'static HostItem {
        static ITEM: std::sync::LazyLock<HostItem> = std::sync::LazyLock::new(|| HostItem { host: "studio".into(), id: "s/agent-a1.jsonl".into() });
        &ITEM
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
