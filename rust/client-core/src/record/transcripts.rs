//! Claude Code's chats as Record reads them: only their prose, a background task's ending as one
//! quiet line, where a conversation was compacted; their titles and folders; the last ones used (Open a Chat…); a
//! link to a passage of one (a citation, found again by its words as a browser's link to a highlight is).

use baude_wire::text::{strip_reminders, unescape};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::LazyLock,
};

use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use regex::Regex;
use serde::{Deserialize, Serialize};

use crate::copy::say;

/// What a chat says, as Record shows it.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// What you typed.
    User { text: String, id: Option<String> },
    /// What Claude said: one item however many records it was written as.
    Assistant { text: String, id: Option<String> },
    /// The prompt it was started with from outside, drawn at its top.
    Start { text: String, id: Option<String> },
    /// A background task's ending, one quiet line: (its words, whether it failed).
    Note {
        text: String,
        failed: bool,
        id: Option<String>,
    },
    /// Where it was compacted (what its line says; empty: only its summary's here), and the summary written, once read,
    /// without the list of the tools used before it (tools).
    Compact {
        text: String,
        summary: Option<String>,
        tools: Vec<String>,
        id: Option<String>,
    },
}

impl Said {
    pub fn text(&self) -> &str {
        match self {
            Said::User { text, .. }
            | Said::Assistant { text, .. }
            | Said::Start { text, .. }
            | Said::Note { text, .. }
            | Said::Compact { text, .. } => text,
        }
    }

    /// The words a passage selected in it is from: a compaction's are its summary's, not its line's.
    pub fn passages(&self) -> &str {
        match self {
            Said::Compact { summary: Some(summary), .. } => summary,
            said => said.text(),
        }
    }

    pub fn id(&self) -> Option<&str> {
        match self {
            Said::User { id, .. }
            | Said::Assistant { id, .. }
            | Said::Start { id, .. }
            | Said::Note { id, .. }
            | Said::Compact { id, .. } => id.as_deref(),
        }
    }
}

static TASK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A\s*<task-notification>(.*?)</task-notification>").unwrap());

#[derive(Deserialize)]
#[serde(untagged)]
enum MessageContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct ContentBlock {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Default, Deserialize)]
struct TranscriptMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    content: Option<MessageContent>,
}

/// Metadata attached to a Claude Code `compact_boundary` record.
#[derive(Default, Deserialize)]
pub struct CompactMeta {
    #[serde(default, alias = "preTokens")]
    pub pre_tokens: Option<u64>,
    #[serde(default, alias = "postTokens")]
    pub post_tokens: Option<u64>,
    #[serde(default, alias = "durationMs")]
    pub duration_ms: Option<f64>,
    #[serde(default)]
    pub trigger: Option<String>,
}

#[derive(Default, Deserialize)]
struct AttachmentOrigin {
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Default, Deserialize)]
struct Attachment {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(rename = "commandMode", default)]
    command_mode: Option<String>,
    #[serde(default)]
    origin: Option<AttachmentOrigin>,
    #[serde(default)]
    timestamp: Option<String>,
}

#[derive(Default, Deserialize)]
struct TranscriptRecord {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    subtype: Option<String>,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    rewound: Option<bool>,
    #[serde(rename = "leafUuid", default)]
    leaf_uuid: Option<String>,
    #[serde(rename = "isSidechain", default)]
    is_sidechain: Option<bool>,
    #[serde(rename = "isMeta", default)]
    is_meta: Option<bool>,
    /// Claude Code's own row beside a turn (an image's scaling note), not always marked isMeta.
    #[serde(rename = "turnCompanion", default)]
    turn_companion: Option<bool>,
    #[serde(rename = "isCompactSummary", default)]
    is_compact_summary: Option<bool>,
    #[serde(rename = "turnOrigin", default)]
    turn_origin: Option<String>,
    #[serde(rename = "toolUseResult", default)]
    tool_use_result: Option<serde::de::IgnoredAny>,
    #[serde(rename = "compactMetadata", default)]
    compact_metadata: Option<CompactMeta>,
    #[serde(default)]
    message: Option<TranscriptMessage>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    timestamp: Option<String>,
    #[serde(default)]
    attachment: Option<Attachment>,
    #[serde(rename = "customTitle", default)]
    custom_title: Option<String>,
    #[serde(rename = "aiTitle", default)]
    ai_title: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    summary: Option<String>,
}

#[derive(Default, Deserialize)]
struct PriorSessionsFile {
    #[serde(rename = "priorCliSessionIds", default)]
    prior_cli_session_ids: Vec<String>,
}

#[derive(Serialize)]
struct CustomTitleLine<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(rename = "customTitle")]
    custom_title: &'a str,
    #[serde(rename = "sessionId")]
    session_id: &'a str,
}

/// A message's text, without the reminders a client put before what was typed.
fn text_of(content: Option<&MessageContent>) -> String {
    match content {
        Some(MessageContent::Text(s)) => strip_reminders(s).to_string(),
        Some(MessageContent::Blocks(blocks)) => blocks
            .iter()
            .filter(|b| b.kind == "text")
            .filter_map(|b| b.text.as_deref())
            .map(strip_reminders)
            .filter(|t| !t.trim().is_empty() && !baude_wire::is_image_scale_note(t))
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

/// What's written, whole (a summary's: its reminders read by history::summary_tools).
fn raw_text(content: Option<&MessageContent>) -> String {
    match content {
        Some(MessageContent::Text(s)) => s.clone(),
        Some(MessageContent::Blocks(blocks)) => blocks.iter().filter(|b| b.kind == "text").filter_map(|b| b.text.as_deref()).collect::<Vec<_>>().join("\n\n"),
        _ => String::new(),
    }
}

fn is_noise(text: &str) -> bool {
    let s = text.trim_start();
    s.is_empty()
        || baude_wire::is_image_scale_note(s)
        || [
            "<command-",
            "<local-command",
            "<system-reminder",
            "<ci-monitor-event",
            "Caveat:",
            "[Request interrupted",
            "This session is being continued from a previous conversation",
        ]
        .iter()
        .any(|p| s.starts_with(p))
}

fn tag<'a>(body: &'a str, name: &str) -> &'a str {
    let (open, close) = (format!("<{name}>"), format!("</{name}>"));
    body.find(&open)
        .and_then(|a| {
            body[a + open.len()..]
                .find(&close)
                .map(|b| body[a + open.len()..a + open.len() + b].trim())
        })
        .unwrap_or("")
}

/// A background task's ending as one quiet line, as Baude's chat says it: (its words,
/// whether it failed).
pub fn task_note(text: &str) -> Option<(String, bool)> {
    let body = TASK.captures(text)?.get(1)?.as_str();
    let status = Some(tag(body, "status"))
        .filter(|s| !s.is_empty())
        .unwrap_or("completed");
    let summary = unescape(
        Some(tag(body, "summary"))
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| say("transcript_notes.task_finished", &[]))
            .as_str(),
    );
    let what = if summary.starts_with("Agent") || summary.starts_with("Subagent") {
        say("common.agent", &[])
    } else {
        say("task_notes.background_command", &[])
    };
    let quoted = Regex::new(r#"(?s)^[^"]*"(.*)""#).unwrap();
    let desc = quoted
        .captures(&summary)
        .map_or(summary.as_str(), |c| c.get(1).unwrap().as_str())
        .trim();
    let mut desc = desc
        .lines()
        .next()
        .map(String::from)
        .unwrap_or_else(|| say("task_notes.unnamed", &[]));
    if desc.chars().count() > 80 {
        desc = desc.chars().take(79).collect::<String>() + "…";
    }
    let ending_key = match status {
        "completed" => "task_notes.finished",
        "failed" | "error" => "task_notes.failed",
        "killed" => "task_notes.stopped",
        _ => "",
    };
    let mut ending = if ending_key.is_empty() {
        status.to_string()
    } else {
        say(ending_key, &[])
    };
    if let Some(code) = Regex::new(r"exit code (\d+)").unwrap().captures(&summary) {
        ending = say(
            "task_notes.ending_exit",
            &[
                ("ending", ending.as_str().into()),
                ("code", code[1].to_string().as_str().into()),
            ],
        );
    }
    Some((
        format!("{what} · {desc} — {ending}"),
        matches!(status, "failed" | "killed" | "error"),
    ))
}

/// What a compaction did, as its marker says it: "Conversation compacted automatically · 167k tokens of context → 18k".
pub fn compact_text(meta: &CompactMeta) -> String {
    let mut parts = vec![match meta.trigger.as_deref() {
        Some("auto") => say("compaction.compacted_auto", &[]),
        Some("manual") => say("compaction.compacted_manual", &[]),
        _ => say("compaction.compacted", &[]),
    }];
    if let Some(pre) = meta.pre_tokens.filter(|p| *p > 0) {
        let pre = crate::chat::fmt_tokens(pre);
        parts.push(match meta.post_tokens.filter(|p| *p > 0) {
            Some(post) => say(
                "compaction.tokens_before_after",
                &[
                    ("pre", pre.as_str().into()),
                    ("post", crate::chat::fmt_tokens(post).as_str().into()),
                ],
            ),
            None => say("compaction.tokens_before", &[("pre", pre.as_str().into())]),
        });
    }
    if let Some(ms) = meta.duration_ms.filter(|t| *t >= 1000.0) {
        parts.push(crate::when::span(ms / 1000.0));
    }
    parts.join(" · ")
}

/// Reads a chat's records as they come (a chat followed live: its file read on from where it was).
#[derive(Default)]
pub struct Reader {
    pub items: Vec<Said>,
    /// Each record's uuid -> how many items there were after it (a revert takes back what came after).
    seen: BTreeMap<String, usize>,
    first_user: bool,
    /// A Bot started the chat on the mesh: its task is a message of yours, as any prompt is.
    pub spawned: bool,
    offset: u64,
    partial: String,
}

impl Reader {
    /// What's been added to the file since it was last read, taken in: whether anything changed.
    pub fn read_on(&mut self, path: &Path) -> bool {
        let Ok(mut f) = fs::File::open(path) else {
            return false;
        };
        let len = f.metadata().map(|m| m.len()).unwrap_or(0);
        if len < self.offset {
            *self = Self {
                spawned: self.spawned,
                ..Self::default()
            }; // (written anew: read again)
        }
        if f.seek(SeekFrom::Start(self.offset)).is_err() {
            return false;
        }
        let mut more = String::new();
        let Ok(n) = f.read_to_string(&mut more) else {
            return false;
        };
        if n == 0 {
            return false;
        }
        self.offset += n as u64;
        let mut text = std::mem::take(&mut self.partial) + &more;
        if !text.ends_with('\n') {
            let cut = text.rfind('\n').map_or(0, |i| i + 1);
            self.partial = text[cut..].to_string();
            text.truncate(cut);
        }
        let before = self.items.clone();
        self.take(text.lines());
        before != self.items
    }

    /// Transcript lines taken in.
    pub fn take<'a>(&mut self, lines: impl Iterator<Item = &'a str>) {
        let mut last: Option<String> = None;
        for line in lines {
            if let Some(uuid) = last.take() {
                self.seen.insert(uuid, self.items.len());
            }
            let Ok(d) = serde_json::from_str::<TranscriptRecord>(line) else {
                continue;
            };
            let uuid = d.uuid;
            if d.kind.as_deref() == Some("last-prompt") && d.rewound == Some(true) {
                let keep = match d.leaf_uuid.as_deref() {
                    None => Some(0),
                    Some(leaf) => self.seen.get(leaf).copied(),
                };
                if let Some(n) = keep {
                    self.items.truncate(n);
                }
                continue;
            }
            last = uuid.clone();
            let kind = d.kind.as_deref().unwrap_or_default();
            if kind == "system"
                && d.subtype.as_deref() == Some("compact_boundary")
                && d.is_sidechain != Some(true)
            {
                let meta = d.compact_metadata.unwrap_or_default();
                self.items.push(Said::Compact {
                    text: compact_text(&meta),
                    summary: None,
                    tools: Vec::new(),
                    id: uuid,
                });
                continue;
            }
            let msg = d.message;
            if d.is_compact_summary == Some(true) && d.is_sidechain != Some(true) {
                let (said, used) = crate::history::summary_tools(&raw_text(msg.as_ref().and_then(|m| m.content.as_ref())));
                let mark = self.items.iter_mut().rev().find(|i| matches!(i, Said::Compact { .. }));
                match mark {
                    Some(Said::Compact { summary: summary @ None, tools, .. }) => (*summary, *tools) = (Some(said), used),
                    // (where it happened isn't in it: alone)
                    _ => self.items.push(Said::Compact { text: String::new(), summary: Some(said), tools: used, id: uuid }),
                }
                continue;
            }
            if !matches!(kind, "user" | "assistant")
                || d.is_sidechain == Some(true)
                || d.is_meta == Some(true)
                || d.turn_companion == Some(true)
            {
                continue;
            }
            let text = text_of(msg.as_ref().and_then(|m| m.content.as_ref()))
                .trim()
                .to_string();
            if kind == "user" {
                let first = !self.first_user;
                self.first_user = true;
                let outside = !matches!(d.turn_origin.as_deref(), None | Some("human"));
                if first && outside && !self.spawned && !is_noise(&text) {
                    self.items.push(Said::Start { text, id: uuid });
                    continue;
                }
                if is_noise(&text) || d.tool_use_result.is_some() {
                    continue;
                }
                if let Some((note, failed)) = task_note(&text) {
                    self.items.push(Said::Note {
                        text: note,
                        failed,
                        id: uuid,
                    });
                    continue;
                }
                self.items.push(Said::User { text, id: uuid });
            } else if !text.is_empty() {
                let mid = msg.and_then(|m| m.id);
                if let Some(Said::Assistant { text: was, id }) = self.items.last_mut()
                    && mid.is_some()
                    && *id == mid
                {
                    was.push_str("\n\n");
                    was.push_str(&text);
                } else {
                    self.items.push(Said::Assistant { text, id: mid });
                }
            }
        }
        if let Some(uuid) = last {
            self.seen.insert(uuid, self.items.len());
        }
    }
}

/// What a chat says, read whole.
pub fn read_chat(path: &Path) -> Vec<Said> {
    let mut r = Reader::default();
    r.read_on(path);
    r.items
}

/// A chat as Markdown: its title and folder, then who said what (a task's ending said by neither).
pub fn chat_text(path: &Path, title: &str, cwd: &str) -> String {
    let title = if title.is_empty() {
        "Untitled chat"
    } else {
        title
    };
    let mut parts = vec![format!("# {title}\n\n{cwd}").trim().to_string()];
    for it in read_chat(path) {
        parts.push(match it {
            Said::User { text, .. } => format!("**You:**\n\n{text}"),
            Said::Start { text, .. } => format!("**Started with:**\n\n{text}"),
            Said::Assistant { text, .. } => format!("**Claude:**\n\n{text}"),
            Said::Note { .. } => continue,
            Said::Compact { text, summary, .. } => match summary {
                Some(s) if text.is_empty() => format!("**Summary of the earlier conversation:**\n\n{s}"),
                Some(s) if !s.is_empty() => {
                    format!("*{text}*\n\n**Summary of the earlier conversation:**\n\n{s}")
                }
                _ => format!("*{text}*"),
            },
        });
    }
    parts.join("\n\n")
}

/// A chat's title, folder and when it was last typed in (epoch seconds), from its first and last 256 KB: a custom
/// title (Rename), else the one Claude gave it, else its first words.
pub fn session_facts(path: &Path) -> (String, String, Option<f64>) {
    session_facts_named(path, None)
}

/// session_facts, a Bot's transcript titled with its Bot's name (bot: its name, if the transcript's a Bot's).
pub fn session_facts_named(path: &Path, bot: Option<&str>) -> (String, String, Option<f64>) {
    const CHUNK: u64 = 262_144;
    let Ok(mut f) = fs::File::open(path) else {
        return (String::new(), String::new(), None);
    };
    let size = f.metadata().map(|m| m.len()).unwrap_or(0);
    let mut head = vec![0; CHUNK.min(size) as usize];
    let _ = f.read_exact(&mut head);
    let mut tail = Vec::new();
    if size > CHUNK {
        let _ = f.seek(SeekFrom::Start(size - CHUNK));
        let _ = f.read_to_end(&mut tail);
    }
    let (mut title, mut ai_title, mut first, mut cwd, mut said): (
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
        Option<String>,
    ) = (None, None, None, None, None);
    for (chunk, is_last) in [(&head, tail.is_empty()), (&tail, true)] {
        for raw in chunk.split(|b| *b == b'\n') {
            if !raw.starts_with(b"{") {
                continue;
            }
            let Ok(d) = serde_json::from_slice::<TranscriptRecord>(raw) else {
                continue;
            };
            let nonempty = |o: Option<String>| o.filter(|v| !v.is_empty());
            if cwd.is_none() {
                cwd = nonempty(d.cwd.clone());
            }
            if is_last
                && let Some(when) = typed_at(&d)
                && said.as_deref().is_none_or(|w| when.as_str() > w)
            {
                said = Some(when);
            }
            match d.kind.as_deref() {
                Some("custom-title") => title = nonempty(d.custom_title).or(title),
                Some("ai-title" | "summary") => {
                    if ai_title.is_none() {
                        ai_title = nonempty(d.ai_title)
                            .or_else(|| nonempty(d.title))
                            .or_else(|| nonempty(d.summary));
                    }
                }
                Some("user") if first.is_none() && d.is_meta != Some(true) && d.turn_companion != Some(true) => {
                    let t = text_of(d.message.as_ref().and_then(|m| m.content.as_ref()))
                        .trim()
                        .to_string();
                    if !is_noise(&t) {
                        first = Some(t);
                    }
                }
                _ => {}
            }
        }
    }
    let first_line = first
        .and_then(|f| {
            f.lines()
                .next()
                .map(baude_plaintext::title)
        })
        .filter(|l| !l.is_empty());
    let title = bot
        .map(str::to_owned)
        .or(title)
        .or(ai_title)
        .or(first_line)
        .unwrap_or_else(|| "Untitled chat".into());
    let when = said
        .as_deref()
        .and_then(|s| s.parse::<jiff::Timestamp>().ok())
        .map(|t| t.as_millisecond() as f64 / 1000.0);
    (title, cwd.unwrap_or_default(), when)
}

/// When a record is something the person typed, its ISO time.
fn typed_at(rec: &TranscriptRecord) -> Option<String> {
    if rec.kind.as_deref() == Some("attachment") {
        let a = rec.attachment.as_ref()?;
        let typed = a.kind.as_deref() == Some("queued_command")
            && a.command_mode.as_deref().unwrap_or("prompt") == "prompt"
            && a.origin
                .as_ref()
                .and_then(|o| o.kind.as_deref())
                .unwrap_or("human")
                == "human";
        return typed
            .then(|| a.timestamp.clone().or_else(|| rec.timestamp.clone()))
            .flatten();
    }
    if rec.kind.as_deref() != Some("user")
        || rec.is_meta == Some(true)
        || rec.turn_companion == Some(true)
        || rec.is_sidechain == Some(true)
        || rec.is_compact_summary == Some(true)
        || matches!(
            rec.turn_origin.as_deref(),
            Some("task_notification" | "scheduled" | "peer")
        )
    {
        return None;
    }
    let content = rec.message.as_ref()?.content.as_ref()?;
    let text = match content {
        MessageContent::Blocks(blocks) => {
            if blocks.iter().any(|c| c.kind == "tool_result") {
                return None;
            }
            if blocks.iter().any(|c| c.kind == "image") {
                return rec.timestamp.clone();
            }
            blocks
                .iter()
                .filter(|c| c.kind == "text")
                .filter_map(|c| c.text.as_deref())
                .collect::<Vec<_>>()
                .join(" ")
        }
        MessageContent::Text(t) => t.clone(),
        MessageContent::Other(_) => return None,
    };
    let untyped = [
        "<task-notification>",
        "<ci-monitor-event>",
        "<side-sessions-event>",
        "<local-command-stdout>",
        "<local-command-stderr>",
        "[Request interrupted by user",
    ];
    let t = text.trim_start();
    (!t.is_empty() && !untyped.iter().any(|u| t.starts_with(u)))
        .then(|| rec.timestamp.clone())
        .flatten()
}

/// A chat Open a Chat… lists.
#[derive(Clone, Debug)]
pub struct Recent {
    pub path: PathBuf,
    pub title: String,
    pub cwd: String,
    /// When it was last typed in (else its file's time).
    pub used: f64,
    /// Its file's time: written in the last 3 minutes, it's live.
    pub mtime: f64,
}

/// Every Claude Code transcript on this machine (*.jsonl in its projects' folders), but those the desktop app left
/// behind when it restarted, forked or resumed a chat.
pub fn chat_transcripts() -> Vec<PathBuf> {
    let Some(root) = crate::disk::projects_dir() else {
        return Vec::new();
    };
    let gone = replaced_transcripts();
    fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .flat_map(|project| fs::read_dir(project.path()).into_iter().flatten().flatten())
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "jsonl"))
        .filter(|p| {
            p.file_stem()
                .and_then(|s| s.to_str())
                .is_none_or(|s| !gone.contains(s))
        })
        .collect()
}

fn replaced_transcripts() -> HashSet<String> {
    let base = if cfg!(target_os = "macos") {
        crate::folders::home().join("Library/Application Support/Claude")
    } else {
        crate::folders::config().join("Claude")
    };
    let mut out = HashSet::new();
    let mut stack = vec![base.join("claude-code-sessions")];
    while let Some(dir) = stack.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("local_") && n.ends_with(".json"))
                && let Some(v) = fs::read(&p)
                    .ok()
                    .and_then(|b| serde_json::from_slice::<PriorSessionsFile>(&b).ok())
            {
                out.extend(v.prior_cli_session_ids);
            }
        }
    }
    out
}

/// A chat's transcript on this computer, by its session's id (a citation's): None if it isn't here.
pub fn session_path(session: &str) -> Option<PathBuf> {
    chat_transcripts()
        .into_iter()
        .find(|p| p.file_stem().and_then(|s| s.to_str()) == Some(session))
}

/// The last `limit` chats by their files' times, newest typed in first (Open a Chat…).
pub fn recent_sessions(limit: usize) -> Vec<Recent> {
    recent_sessions_named(limit, &std::collections::HashMap::new())
}

/// Each Bot's transcript (its file's stem) and its Bot's name, of every Bot the network lists: a
/// Bot of this machine's by its CLI's session id where it has one (its transcript here is the CLI's), another host's
/// by its session id (the mirror's name).
pub fn bot_transcript_names(app: &crate::state::AppState) -> std::collections::HashMap<String, String> {
    let mut out = std::collections::HashMap::new();
    for remote in app.hosts.remotes.values() {
        let local = remote.mine();
        for chat in &remote.chats {
            let Some(Some(bot)) = &chat.bot else { continue };
            let key = if local { chat.cli_id.clone().flatten().filter(|c| !c.is_empty()).unwrap_or_else(|| chat.id.clone()) } else { chat.id.clone() };
            let name = if bot.name.is_empty() { "Bot".to_owned() } else { bot.name.clone() };
            out.insert(key, name);
        }
    }
    out
}

/// recent_sessions, a Bot's transcript titled with its Bot's name (bots: bot_transcript_names).
pub fn recent_sessions_named(limit: usize, bots: &std::collections::HashMap<String, String>) -> Vec<Recent> {
    let mtime = |p: &Path| {
        fs::metadata(p)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0.0, |d| d.as_secs_f64())
    };
    let mut paths: Vec<(f64, PathBuf)> = chat_transcripts()
        .into_iter()
        .map(|p| (mtime(&p), p))
        .collect();
    paths.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut out: Vec<Recent> = paths
        .into_iter()
        .take(limit)
        .map(|(m, path)| {
            let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let (title, cwd, said) = session_facts_named(&path, bots.get(&stem).map(String::as_str));
            Recent {
                path,
                title,
                cwd,
                used: said.unwrap_or(m),
                mtime: m,
            }
        })
        .filter(|r| !r.title.is_empty())
        .collect();
    out.sort_by(|a, b| b.used.total_cmp(&a.used));
    out
}

/// A chat renamed: a custom-title line added to its transcript (Claude Code shows it too).
pub fn rename_chat(path: &Path, title: &str) -> std::io::Result<()> {
    use std::io::Write;
    let session = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default();
    let line = serde_json::to_string(&CustomTitleLine {
        kind: "custom-title",
        custom_title: title,
        session_id: session,
    })
    .map_err(std::io::Error::other)?;
    let mut f = fs::OpenOptions::new().append(true).open(path)?;
    writeln!(f, "{line}")
}

pub const CITE_SCHEME: &str = "baude-chat:";
const CITE_WORDS: usize = 8;
const CITE_BEFORE: usize = 4;
/// What percent-encoding leaves as it is, but "-" (a text fragment's own mark).
const QUOTE: &AsciiSet = &NON_ALPHANUMERIC.remove(b'_').remove(b'.').remove(b'~');

fn quote(text: &str) -> String {
    utf8_percent_encode(text, QUOTE).to_string()
}

fn unquote(text: &str) -> String {
    percent_decode_str(text).decode_utf8_lossy().into_owned()
}

/// A passage as it's matched: any white space one space.
pub fn plain_words(text: &str) -> String {
    text.replace('\u{2063}', "")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A link to a passage of a chat, in Markdown, to paste into notes: found again by its words
/// (#:~:text=[prefix-,]start[,end]), from the message it's in.
pub fn citation_link(session: &str, message: &str, before: &str, passage: &str) -> String {
    let words: Vec<&str> = passage.split_whitespace().collect();
    let mut pieces: Vec<String> = if words.len() <= CITE_WORDS * 2 {
        vec![words.join(" ")]
    } else {
        vec![
            words[..CITE_WORDS].join(" "),
            words[words.len() - CITE_WORDS..].join(" "),
        ]
    };
    let before: Vec<&str> = before.split_whitespace().collect();
    let prefix = before[before.len().saturating_sub(CITE_BEFORE)..].join(" ");
    let fragment = if prefix.is_empty() {
        pieces
            .iter()
            .map(|p| quote(p))
            .collect::<Vec<_>>()
            .join(",")
    } else {
        pieces.insert(0, prefix.clone());
        std::iter::once(quote(&prefix) + "-")
            .chain(pieces[1..].iter().map(|p| quote(p)))
            .collect::<Vec<_>>()
            .join(",")
    };
    let url = format!(
        "{CITE_SCHEME}{}?message={}&length={}#:~:text={fragment}",
        quote(session),
        quote(message),
        passage.chars().count()
    );
    let shown = if passage.chars().count() <= 60 {
        passage.to_string()
    } else {
        let cut: String = passage.chars().take(60).collect();
        cut.rsplit_once(' ')
            .map_or(cut.clone(), |(a, _)| a.to_string())
            + "…"
    };
    let shown: String = shown.chars().filter(|c| !"[]*`@".contains(*c)).collect();
    format!("[“{shown}”]({url})")
}

/// What a citation link says.
#[derive(Clone, Debug, PartialEq)]
pub struct Citation {
    pub session: String,
    pub message: String,
    pub length: usize,
    pub prefix: String,
    pub start: String,
    pub end: String,
}

pub fn parse_citation(url: &str) -> Option<Citation> {
    let rest = url.strip_prefix(CITE_SCHEME)?;
    let (head, fragment) = rest.split_once("#:~:text=").unwrap_or((rest, ""));
    let (session, query) = head.split_once('?').unwrap_or((head, ""));
    let mut pieces: Vec<&str> = if fragment.is_empty() {
        Vec::new()
    } else {
        fragment.split(',').collect()
    };
    let prefix = if pieces.first().is_some_and(|p| p.ends_with('-')) {
        let p = pieces.remove(0);
        unquote(&p[..p.len() - 1])
    } else {
        String::new()
    };
    let session = unquote(session);
    if pieces.is_empty()
        || session.is_empty()
        || !session
            .chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    let field = |name: &str| {
        query.split('&').find_map(|kv| {
            kv.split_once('=')
                .filter(|(k, _)| *k == name)
                .map(|(_, v)| unquote(&v.replace('+', " ")))
        })
    };
    Some(Citation {
        session,
        message: field("message").unwrap_or_default(),
        length: field("length").and_then(|l| l.parse().ok()).unwrap_or(0),
        prefix,
        start: unquote(pieces[0]),
        end: pieces.get(1).map(|p| unquote(p)).unwrap_or_default(),
    })
}

/// Where a citation's passage is in texts (each as it's shown): [(which, start, end)] in characters, else None.
pub fn passage_in(texts: &[&str], cite: &Citation) -> Option<Vec<(usize, usize, usize)>> {
    let (mut chars, mut place): (Vec<char>, Vec<Option<(usize, usize)>>) = (Vec::new(), Vec::new());
    for (n, text) in texts.iter().enumerate() {
        let mut gap = !chars.is_empty();
        for (i, ch) in text.chars().enumerate() {
            if ch == '\u{2063}' {
                continue;
            }
            if ch.is_whitespace() {
                gap = !chars.is_empty();
                continue;
            }
            if gap {
                chars.push(' ');
                place.push(None);
                gap = false;
            }
            chars.push(ch);
            place.push(Some((n, i)));
        }
    }
    let find_all = |needle: &[char], from: usize| -> Vec<usize> {
        if needle.is_empty() || needle.len() > chars.len() {
            return Vec::new();
        }
        (from..=chars.len() - needle.len())
            .filter(|&i| chars[i..i + needle.len()] == *needle)
            .collect()
    };
    let start_w: Vec<char> = cite.start.chars().collect();
    let starts = find_all(&start_w, 0);
    let prefix: String = cite.prefix.clone();
    let start = *starts
        .iter()
        .find(|&&s| {
            !prefix.is_empty()
                && chars[..s]
                    .iter()
                    .collect::<String>()
                    .trim_end()
                    .ends_with(&prefix)
        })
        .or(starts.first())?;
    let mut stop = start + start_w.len();
    if !cite.end.is_empty() {
        let end_w: Vec<char> = cite.end.chars().collect();
        let ends: Vec<usize> = find_all(&end_w, stop)
            .into_iter()
            .map(|e| e + end_w.len())
            .collect();
        stop = if cite.length > 0 {
            *ends
                .iter()
                .min_by_key(|&&e| (e as i64 - start as i64 - cite.length as i64).abs())?
        } else {
            *ends.first()?
        };
    }
    let mut found: BTreeMap<usize, (usize, usize)> = BTreeMap::new();
    for (n, i) in place[start..stop].iter().flatten() {
        let e = found.entry(*n).or_insert((*i, *i));
        e.1 = *i;
    }
    Some(found.into_iter().map(|(n, (a, b))| (n, a, b + 1)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prose_only() {
        let lines = [
            r#"{"type":"user","uuid":"u1","message":{"content":"<system-reminder>x</system-reminder>\nHello"}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","content":[{"type":"text","text":"One"}]}}"#,
            r#"{"type":"assistant","uuid":"a2","message":{"id":"m1","content":[{"type":"tool_use","name":"Bash"}]}}"#,
            r#"{"type":"assistant","uuid":"a3","message":{"id":"m1","content":[{"type":"text","text":"Two"}]}}"#,
            r#"{"type":"user","uuid":"u2","toolUseResult":{},"message":{"content":[{"type":"tool_result"}]}}"#,
            r#"{"type":"user","uuid":"u3","message":{"content":"<task-notification><status>completed</status><summary>Background command \"cargo test\" completed (exit code 0)</summary></task-notification>"}}"#,
            r#"{"type":"user","uuid":"u4","message":{"content":"Later"}}"#,
        ];
        let mut r = Reader::default();
        r.take(lines.into_iter());
        assert_eq!(r.items.len(), 4);
        assert_eq!(r.items[0].text(), "Hello");
        assert_eq!(r.items[1].text(), "One\n\nTwo");
        assert!(
            matches!(&r.items[2], Said::Note { text, failed: false, .. } if text.contains("cargo test"))
        );
        r.take([r#"{"type":"last-prompt","rewound":true,"leafUuid":"a3"}"#].into_iter());
        assert_eq!(r.items.len(), 2);
    }

    #[test]
    fn a_compactions_summary_is_kept_under_its_mark_and_alone_without_one() {
        let summary = |uuid: &str, words: &str| {
            format!(r#"{{"type":"user","uuid":"{uuid}","isCompactSummary":true,"message":{{"content":"{words}"}}}}"#)
        };
        let mark = r#"{"type":"system","subtype":"compact_boundary","uuid":"c1","compactMetadata":{"trigger":"auto","preTokens":167000,"postTokens":18000}}"#;
        let (first, second) = (summary("s1", "We painted the shed."), summary("s2", "We planted the beans."));
        let mut r = Reader::default();
        // (a subagent's own, in the same file: not this chat's)
        let aside = summary("s0", "Counted the pots.").replacen('{', r#"{"isSidechain":true,"#, 1);
        r.take([aside.as_str(), mark, first.as_str(), second.as_str()].into_iter());
        assert_eq!(r.items.len(), 2);
        let Said::Compact { text, summary: Some(said), id, .. } = &r.items[0] else { panic!("expected a compaction") };
        assert!(text.contains("167k") && !text.contains("shed"), "{text}");
        assert_eq!((said.as_str(), id.as_deref()), ("We painted the shed.", Some("c1")));
        assert_eq!(r.items[0].passages(), "We painted the shed.");
        // (a second summary with no mark of its own: never in place of the first's)
        assert!(matches!(&r.items[1], Said::Compact { text, summary: Some(said), .. } if text.is_empty() && said == "We planted the beans."));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn a_lone_summary_is_copied_as_one_without_its_tools() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl");
        let lines = [
            r#"{"type":"user","uuid":"s1","isCompactSummary":true,"message":{"content":"We painted the shed.\n<system-reminder><tools-used-before-summary>Bash, Read</tools-used-before-summary></system-reminder>"}}"#,
            r#"{"type":"user","uuid":"u1","message":{"content":"And the fence?"}}"#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        assert_eq!(chat_text(&path, "Garden", "/sample"), "# Garden\n\n/sample\n\n**Summary of the earlier conversation:**\n\nWe painted the shed.\n\n**You:**\n\nAnd the fence?");
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn task_endings_are_notes_but_never_copied_as_speech() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("chat.jsonl");
        let lines = [
            r#"{"type":"user","uuid":"one","message":{"content":"Run both checks"}}"#,
            r#"{"type":"user","uuid":"two","message":{"content":"<task-notification><status>completed</status><summary>Background command \"build\" completed (exit code 0)</summary></task-notification>"}}"#,
            r#"{"type":"user","uuid":"three","message":{"content":"<task-notification><status>failed</status><summary>Background command \"lint\nsecond line\" failed (exit code 2)</summary></task-notification>"}}"#,
            r#"{"type":"assistant","uuid":"four","message":{"id":"m","content":[{"type":"text","text":"One passed."}]}}"#,
        ];
        std::fs::write(&path, lines.join("\n") + "\n").unwrap();
        let items = read_chat(&path);
        assert_eq!(items.len(), 4);
        for (item, name, failure) in [(&items[1], "build", false), (&items[2], "lint", true)] {
            let Said::Note { text, failed, .. } = item else { panic!("expected a task note") };
            assert_eq!(*failed, failure);
            assert!(text.contains(name));
            assert_eq!(text.lines().count(), 1);
            assert!(!text.contains('<'));
        }
        let copied = chat_text(&path, "Checks", "/sample");
        assert_eq!(copied, "# Checks\n\n/sample\n\n**You:**\n\nRun both checks\n\n**Claude:**\n\nOne passed.");
    }

    #[test]
    fn citations_round_trip() {
        let link = citation_link(
            "abc-1",
            "m1",
            "as I said before, the",
            "deploy goes out at noon",
        );
        assert!(link.starts_with(
            "[“deploy goes out at noon”](baude-chat:abc%2D1?message=m1&length=23#:~:text="
        ));
        let url = &link[link.find("](").unwrap() + 2..link.len() - 1];
        let cite = parse_citation(url).unwrap();
        assert_eq!(cite.session, "abc-1");
        assert_eq!(cite.prefix, "I said before, the");
        assert_eq!(cite.start, "deploy goes out at noon");
        let texts = ["as I said before, the deploy goes", "out at noon. Then"];
        assert_eq!(
            passage_in(&texts, &cite),
            Some(vec![(0, 22, 33), (1, 0, 11)])
        );
    }

    #[test]
    fn titles() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("s1.jsonl");
        fs::write(&p, "{\"type\":\"user\",\"cwd\":\"/w\",\"timestamp\":\"2026-01-02T03:04:05Z\",\"message\":{\"content\":\"Fix the build\\nplease\"}}\n").unwrap();
        let (title, cwd, when) = session_facts(&p);
        assert_eq!((title.as_str(), cwd.as_str()), ("Fix the build", "/w"));
        assert!(when.is_some());
        rename_chat(&p, "Build").unwrap();
        assert_eq!(session_facts(&p).0, "Build");
    }
}

#[cfg(test)]
mod bot_title_tests {
    use super::*;

    #[test]
    fn a_bots_transcript_is_titled_with_its_bots_name() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("abc.jsonl");
        std::fs::write(
            &path,
            "{\"type\":\"user\",\"cwd\":\"/tmp/w\",\"message\":{\"role\":\"user\",\"content\":\"hello there\"}}\n",
        )
        .unwrap();
        assert_eq!(session_facts(&path).0, "hello there");
        assert_eq!(session_facts_named(&path, Some("Baude")).0, "Baude");
        let mut bots = std::collections::HashMap::new();
        bots.insert("abc".to_owned(), "Baude".to_owned());
        assert_eq!(session_facts_named(&path, bots.get("abc").map(String::as_str)).1, "/tmp/w");
    }
}
