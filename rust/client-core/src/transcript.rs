//! A chat's transcript as the turn elements a window draws (windowview.render_history, windowdrafts.h_*): your
//! messages and others', the prompt a chat was started with, Claude's replies and thinking, tool calls (grouped when
//! two or more run on), API errors, quiet notes (interrupted, resumed, Claude Code's own events), compaction marks and
//! their summaries, background tasks' endings, CI events, artifacts, the sign-in card and the cut-short line. Taken in
//! as more of the transcript comes (History::update): only what came since is read.

pub mod highlight;
pub mod links;
pub mod markdown;
pub mod login;
pub mod mesh;
pub mod selection;
pub mod tool;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use base64::Engine;
use regex::Regex;
use serde_json::{Value, json};

use crate::{copy::say, state::Transcript};
pub use links::{Link, Paths};
pub use tool::{Artifact, Decision, InputPart, Output, Picture, Task, ToolCall, ToolState};

/// Who a message from another than you is from (a host's sender store, or the <baude-sender> line it carries).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sender {
    /// bot, chat, subagent, host, or another kind.
    pub kind: String,
    pub name: Option<String>,
    pub host: Option<String>,
    pub host_name: Option<String>,
    pub session: Option<String>,
    pub task_name: Option<String>,
}

impl Sender {
    /// Who it's from, as the from line says it (senders.*): "Ada, a Bot on mac", "“Fix tests”", "subagent “x”".
    pub fn who(&self) -> String {
        let name = self.name.as_deref().filter(|n| !n.is_empty());
        let who = match (self.kind.as_str(), name) {
            ("bot", Some(name)) => say("senders.bot", &[("name", name.into())]),
            ("bot", None) => say("senders.bot_unnamed", &[]),
            ("chat", Some(name)) => say("senders.chat", &[("name", name.into())]),
            ("chat", None) => say("senders.chat_unnamed", &[]),
            ("subagent", Some(name)) => say("senders.subagent", &[("name", name.into())]),
            ("subagent", None) => say("senders.subagent_unnamed", &[]),
            ("host", Some(name)) => return name.to_owned(),
            ("host", None) => return say("senders.host_unnamed", &[]),
            (_, Some(name)) => name.to_owned(),
            (_, None) => say("senders.another", &[]),
        };
        match self.host_name.as_deref().filter(|h| !h.is_empty()) {
            Some(host) => say("senders.on", &[("who", who.into()), ("where", host.into())]),
            None => who,
        }
    }

    /// A picture only for a Bot's message.
    pub fn has_picture(&self) -> bool {
        self.kind == "bot"
    }
}

/// An image attached to a message (a pasted picture) or a PDF's name.
#[derive(Clone, Debug, PartialEq)]
pub enum Attachment {
    Image(Picture),
    Document(String),
}

/// A message of yours, or one sent you by another (a SenderTurn).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Turn {
    pub text: String,
    pub attachments: Vec<Attachment>,
    /// The record's uuid: what a revert names.
    pub uuid: Option<String>,
    pub sender: Option<Sender>,
    /// An agent-to-agent message this chat sent (a message_chat call): at the left, "to <who>".
    pub outgoing: bool,
    /// A message_chat that failed: its reason, said once under it in the error colour.
    pub not_sent: Option<String>,
}

/// How a compaction stands (chatparts.CompactMark).
#[derive(Clone, Debug, PartialEq)]
pub enum Compaction {
    /// Under way; how many characters of summary it's written, if said.
    Running(Option<u64>),
    /// Done: what it did ("Conversation compacted automatically · 167k tokens of context → 18k · 41s").
    Done(String),
    /// Failed, or its turn ended first: what's said, in red.
    Failed(String),
}

/// A compaction's summary (summary_fold): its text without the tools list Claude Code puts in it, and those tools.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Summary {
    pub text: String,
    pub tools: Vec<String>,
}

impl Summary {
    pub fn of(text: &str) -> Self {
        let (text, tools) = summary_tools(text);
        Self { text, tools }
    }
}

/// A background task's ending whose card isn't drawn (task_note_widget).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct TaskNote {
    pub task_id: Option<String>,
    pub tool_use_id: Option<String>,
    /// What it was: the card's tool name, "Agent" or "Background command".
    pub what: String,
    pub description: String,
    /// finished / failed / stopped, with " (exit N)".
    pub ending: String,
    pub failed: bool,
    /// Its full summary: the tooltip.
    pub summary: String,
}

/// The sign-in card a turn that failed for want of signing in shows in place of its error (LoginCard).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Login {
    /// needed / signing_in / signed_in / failed (ChatLogin.state), or cancelled.
    pub state: String,
    /// The sign-in was there and ran out.
    pub expired: bool,
    /// The error's first sentence, at most 200 characters.
    pub reason: String,
    /// Another machine's chat: its host's name.
    pub host: Option<String>,
    /// Who it's signed in as, once it is.
    pub who: Option<String>,
    /// The sign-in page, once claude's said it.
    pub url: Option<String>,
    /// Checking a code pasted in.
    pub checking: bool,
    /// The turn it stands for can be sent again.
    pub can_send_again: bool,
    /// The sign-in going on is this window's (its page and its code box here; Cancel stops it).
    pub running: bool,
    /// The chat's host is this machine: its page is opened in the browser here.
    pub here: bool,
    /// What claude auth login said, kept for if it fails.
    pub said: Vec<String>,
    /// What the card said as this window's sign-in started: said again if it's cancelled.
    pub before: Option<Box<Login>>,
    /// Sent again once (Send again gone).
    pub resent: bool,
    /// What claude said of a pasted code ("Invalid code…": it asks again).
    pub heard: Option<String>,
}

impl Login {
    /// Its bold title line.
    pub fn title(&self) -> String {
        match (self.state.as_str(), self.expired, self.host.as_deref()) {
            ("signing_in", ..) => say("sign_in.signing_in", &[]),
            ("signed_in", ..) => say("sign_in.signed_in", &[]),
            ("failed", ..) => say("sign_in.failed", &[]),
            ("cancelled", ..) => say("sign_in.cancelled", &[]),
            (_, true, Some(host)) => say("sign_in.expired_on", &[("host", host.into())]),
            (_, true, None) => say("sign_in.expired", &[]),
            (_, false, Some(host)) => say("sign_in.not_signed_in_on", &[("host", host.into())]),
            (_, false, None) => say("sign_in.not_signed_in", &[]),
        }
    }

    /// The dim line under it.
    pub fn line(&self) -> String {
        match self.state.as_str() {
            "signing_in" if self.checking => say("sign_in.checking_code", &[]),
            // (another head's: its page and its code are its own; this one's page: page_line says it)
            "signing_in" if !self.running => String::new(),
            "signing_in" => match (&self.heard, &self.url) {
                (Some(heard), _) => heard.clone(),
                (None, Some(_)) => String::new(),
                (None, None) => say("sign_in.starting", &[]),
            },
            "signed_in" => match &self.who {
                Some(who) => say("sign_in.as_who", &[("who", who.as_str().into())]),
                None => say("sign_in.who_unknown", &[]),
            },
            _ => self.reason.clone(),
        }
    }

    /// The sign-in page's line, once claude's said it: its words with \0 where the link goes, and the link's words
    /// ("A browser window should have opened… If it didn't, open the sign-in page."; another machine's, "Open the
    /// sign-in page to sign in.").
    pub fn page_line(&self) -> Option<(String, String, String)> {
        let url = self.url.clone().filter(|_| self.state == "signing_in" && !self.checking && self.heard.is_none())?;
        Some(if self.here {
            (say("sign_in.browser_opened", &[("link", "\0".into())]), say("sign_in.open_page", &[]), url)
        } else {
            (say("sign_in.page_there", &[("link", "\0".into())]), say("sign_in.open_page_there", &[]), url)
        })
    }

    /// The code box and Continue: once the page is said, while this window's sign-in goes on.
    pub fn code_box(&self) -> bool {
        self.running && self.state == "signing_in" && self.url.is_some()
    }

    /// Cancel: while this window's sign-in goes on.
    pub fn can_cancel(&self) -> bool {
        self.running && self.state == "signing_in"
    }

    /// Its button: Sign in, Try Again, Send again; None while signing in.
    pub fn button(&self) -> Option<String> {
        match self.state.as_str() {
            "signing_in" => None,
            "signed_in" => (self.can_send_again && !self.resent).then(|| say("sign_in.send_again", &[])),
            "failed" | "cancelled" => Some(say("common.try_again", &[])),
            _ => Some(say("sign_in.sign_in", &[])),
        }
    }
}

/// One thing drawn in a chat, in order.
#[derive(Clone, Debug, PartialEq)]
pub enum Item {
    User(Turn),
    /// The prompt a session was started with from outside, at its top.
    StartPrompt(Turn),
    Reply {
        text: String,
        uuid: Option<String>,
    },
    /// Claude's narration between steps, dimmed; elide: a Gemini trace, folded into "› N Thoughts".
    Thinking {
        text: String,
        elide: bool,
    },
    Tool(ToolCall),
    /// "API Error: …", in the error red, "API Error" bold.
    ApiError(String),
    /// A quiet line; link: (its target, its words) after it; error: in red.
    Note {
        text: String,
        link: Option<(Link, String)>,
    },
    Compact {
        state: Compaction,
        summary: Option<Summary>,
    },
    /// A compaction's summary drawn before its mark.
    LoneSummary(Summary),
    TaskNote(TaskNote),
    /// A pull request event the desktop app reported: a dim fold, its text as markdown.
    CiEvent {
        title: String,
        text: String,
    },
    /// Claude Desktop's record of an artifact it published: "Published <title> ↗".
    Artifact {
        url: String,
        title: String,
    },
    Login(Login),
    /// A restart cut the last turn short: Continue; continuing: "Continuing…" till the turn starts.
    CutShort {
        continuing: bool,
    },
}

impl Item {
    /// The words a find or a copy reads in it.
    pub fn words(&self) -> String {
        match self {
            Item::User(turn) | Item::StartPrompt(turn) => turn.text.clone(),
            Item::Reply { text, .. } | Item::Thinking { text, .. } | Item::ApiError(text) => {
                text.clone()
            }
            Item::Note { text, .. } => text.clone(),
            Item::Tool(call) => format!("{} {}", call.title(), call.summary()),
            Item::Compact { state, .. } => match state {
                Compaction::Running(_) => say("compaction.running", &[]),
                Compaction::Done(text) | Compaction::Failed(text) => text.clone(),
            },
            Item::LoneSummary(summary) => summary.text.clone(),
            Item::TaskNote(note) => {
                format!("{} · {} — {}", note.what, note.description, note.ending)
            }
            Item::CiEvent { title, .. } => title.clone(),
            Item::Artifact { title, .. } => format!("Published {title} ↗"),
            Item::Login(login) => login.title(),
            Item::CutShort { .. } => say("cut_short.line", &[]),
        }
    }
}

/// How an item or a run of them is drawn: on its own, a run of two or more tool calls folded into "› N tool calls",
/// or elided thoughts folded into "› N Thoughts".
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Row {
    One(usize),
    Group(Vec<usize>),
    Thoughts(Vec<usize>),
}

impl Row {
    pub fn items(&self) -> &[usize] {
        match self {
            Row::One(i) => std::slice::from_ref(i),
            Row::Group(items) | Row::Thoughts(items) => items,
        }
    }
}

/// A group's line: "6 tool calls, 1 failed, 2 interrupted", and whether one in it runs (a spinner after it).
pub fn group_line(calls: &[&ToolCall]) -> (String, bool) {
    let failed = calls.iter().filter(|c| c.state == ToolState::Error).count();
    let cut = calls
        .iter()
        .filter(|c| c.state == ToolState::Interrupted)
        .count();
    let mut label = say("tool_calls.count", &[("n", calls.len().into())]);
    if failed > 0 {
        label.push_str(&say("tool_calls.failed", &[("n", failed.into())]));
    }
    if cut > 0 {
        label.push_str(&say("tool_calls.interrupted", &[("n", cut.into())]));
    }
    let running = calls.iter().any(|c| c.asking.is_none() && c.state.spins());
    (label, running)
}

/// Whether a group opens by itself: a call in it has pictures to show or is asking to be allowed.
pub fn group_opens(calls: &[&ToolCall]) -> bool {
    calls.iter().any(|c| c.has_media() || c.asking.is_some())
}

/// Distinct thoughts in a Gemini thinking trace (bold-headed sections; at least 1 if it has words).
pub fn thought_count(text: &str) -> usize {
    let text = text.trim();
    if text.is_empty() {
        return 0;
    }
    let re = Regex::new(r"(?:^|\n\n)\*\*[^*\n]{2,120}\*\*(?:\n|$)").unwrap();
    re.find_iter(text).count().max(1)
}

/// "› 1 Thought" / "› N Thoughts".
pub fn thoughts_line(texts: &[&str]) -> String {
    let n = texts.iter().map(|t| thought_count(t)).sum::<usize>().max(1);
    if n == 1 {
        say("tool_calls.thought_one", &[])
    } else {
        say("tool_calls.thought_many", &[("n", n.into())])
    }
}

/// Whether a model's thinking is elided (Gemini's verbose traces).
pub fn is_gemini(model: &str) -> bool {
    let m = model.to_lowercase();
    m.contains("gemini") || (m.starts_with("antigravity/") && !m.contains("claude"))
}

const STOPPED: &str = "[Request interrupted by user";
const NOT_TYPED: [&str; 7] = [
    "<system-reminder",
    "<local-command",
    "Caveat:",
    "<task-notification",
    "<ci-monitor-event",
    STOPPED,
    "<command-message>",
];

/// Text without the <system-reminder> blocks a client put before it (transcripts.strip_reminders).
pub fn strip_reminders(text: &str) -> String {
    if !text.trim_start().starts_with("<system-reminder>") {
        return text.to_owned();
    }
    let re = Regex::new(r"(?s)\A(?:\s*<system-reminder>.*?</system-reminder>)+\s*").unwrap();
    re.replace(text, "").into_owned()
}

/// A compaction summary without its tools list, and the tools' names (transcripts.summary_tools).
pub fn summary_tools(text: &str) -> (String, Vec<String>) {
    let mut names = Vec::new();
    let tools =
        Regex::new(r"(?s)<tools-used-before-summary>(.*?)</tools-used-before-summary>").unwrap();
    for caps in tools.captures_iter(text) {
        names.extend(
            caps[1]
                .split(',')
                .map(str::trim)
                .filter(|n| !n.is_empty())
                .map(str::to_owned),
        );
    }
    let text = tools.replace_all(text, "");
    let text = Regex::new(r"<system-reminder>\s*</system-reminder>")
        .unwrap()
        .replace_all(&text, "");
    let text = Regex::new(r"\n{3,}").unwrap().replace_all(&text, "\n\n");
    (text.trim().to_owned(), names)
}

/// '<command-name>/foo</command-name><command-args>x</command-args>' as '/foo x' (transcripts._command_text).
fn command_text(text: &str) -> String {
    let name = Regex::new(r"(?s)<command-name>(.*?)</command-name>").unwrap();
    let Some(caps) = name.captures(text) else {
        return text.to_owned();
    };
    let args = Regex::new(r"(?s)<command-args>(.*?)</command-args>").unwrap();
    let args = args
        .captures(text)
        .map(|c| c[1].trim().to_owned())
        .unwrap_or_default();
    format!("{} {args}", caps[1].trim()).trim().to_owned()
}

/// Paste wrappers clients put round pasted text, dropped (transcripts.clean_prompt).
fn clean_prompt(text: &str) -> String {
    Regex::new(r"</?pasted_content[^>]*>")
        .unwrap()
        .replace_all(text, "")
        .trim()
        .to_owned()
}

/// The <baude-sender …>…</baude-sender> line a host puts at a message's head for the agent: who it's from, and the
/// text without it (P602, SenderTurn: never shown).
pub fn baude_sender(text: &str) -> (Option<Sender>, String) {
    let re = Regex::new(r"(?s)\A\s*<baude-sender\b([^>]*)>.*?</baude-sender>\s*").unwrap();
    let Some(caps) = re.captures(text) else {
        return (None, text.to_owned());
    };
    let attrs = &caps[1];
    let attr = |name: &str| {
        Regex::new(&format!(r#"\b{name}="([^"]*)""#))
            .unwrap()
            .captures(attrs)
            .map(|c| c[1].replace("&quot;", "\"").replace("&amp;", "&"))
    };
    let sender = Sender {
        kind: attr("kind").unwrap_or_default(),
        name: attr("name"),
        host: attr("host"),
        host_name: attr("host_name"),
        session: attr("session"),
        task_name: attr("task_name"),
    };
    (Some(sender), text[caps.get(0).unwrap().end()..].to_owned())
}

/// What a <task-notification> says ({status, summary, task_id, tool_use_id, output_file}), else None.
pub fn task_notification(text: &str) -> Option<Task> {
    let body = Regex::new(r"(?s)\A\s*<task-notification>(.*?)</task-notification>").unwrap();
    let body = body.captures(text)?[1].to_owned();
    let tag = |name: &str| {
        Regex::new(&format!(r"(?s)<{name}>(.*?)</{name}>"))
            .unwrap()
            .captures(&body)
            .map(|c| c[1].trim().to_owned())
            .filter(|t| !t.is_empty())
    };
    Some(Task {
        task_id: tag("task-id").unwrap_or_default(),
        tool_use_id: tag("tool-use-id"),
        status: tag("status").unwrap_or_default(),
        task_type: None,
        description: None,
        summary: Some(tag("summary").unwrap_or_else(|| say("transcript_notes.task_finished", &[]))),
        output_file: tag("output-file"),
    })
}

/// What a <ci-monitor-event> says: (its title, its text), else None (transcripts.ci_event).
pub fn ci_event(text: &str) -> Option<(String, String)> {
    let re = Regex::new(r"(?s)\A\s*<ci-monitor-event>(.*?)(?:</ci-monitor-event>|\z)").unwrap();
    let body = re.captures(text)?[1].trim().to_owned();
    let said = body
        .split_once("\n\n")
        .map(|(_, rest)| rest.split("\n\n").next().unwrap_or(""))
        .unwrap_or("");
    let title = Regex::new(r" at head commit |\. |\n")
        .unwrap()
        .split(said)
        .next()
        .unwrap_or("")
        .trim();
    let title: String = title.chars().take(120).collect();
    let title = if title.is_empty() {
        say("transcript_notes.ci_event", &[])
    } else {
        title
    };
    Some((title, body))
}

/// A turn's end only saying it was stopped (toolcards.STOP_SAID_RE): not drawn as an error.
pub fn stop_said(text: &str) -> bool {
    let re = Regex::new(concat!(
        r"(?i)^\W*(api error:\s*)?((the )?(request|operation) (was )?(aborted|interrupted|cancell?ed)",
        r"( by (the )?user)?|this operation was aborted|aborted|interrupted|cancell?ed",
        r"|\[request interrupted by user[^\]]*\])\W*$"
    ))
    .unwrap();
    re.is_match(text)
}

/// Whether a turn's end (its result) is what stopping it says (toolcards.ended_by_stop).
pub fn ended_by_stop(result: &Value) -> bool {
    result["subtype"] == "error_during_execution"
        || stop_said(result["result"].as_str().unwrap_or(""))
}

/// Whether an error is one signing in again would fix (hostlogin.needs_login).
pub fn needs_login(text: &str) -> bool {
    let re = Regex::new(concat!(
        r"(?i)Please run /login|\brun /login\b|claude (?:auth )?login|claude setup-token|Invalid API key|",
        r"OAuth token (?:has )?(?:expired|revoked)|\b(?:not|n't) (?:logged|signed) in|authentication_(?:error|failed)|",
        r"Failed to authenticate|API Error: 401\b|",
        r"\b(?:login|sign-in|session|token|credentials?)\b[^.\n]{0,40}\b(?:expired|time limit|cannot be renewed|revoked)|",
        r"\b(?:log|sign) in again"
    ))
    .unwrap();
    !text.is_empty() && re.is_match(text)
}

/// A sign-in error as its card says why: its first sentence, at most 200 characters (hostlogin.reason).
pub fn login_reason(text: &str) -> String {
    let text = Regex::new(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[A-Za-z]")
        .unwrap()
        .replace_all(text, "");
    let text = text.trim();
    let first = Regex::new(r"[.!?]\s+")
        .unwrap()
        .find(text)
        .map_or(text, |m| &text[..m.start() + 1]);
    first.chars().take(200).collect()
}

/// What a compaction did, as its mark says it (chatparts.compact_text).
pub fn compact_text(meta: &Value) -> String {
    let pre = meta["pre_tokens"]
        .as_u64()
        .or(meta["preTokens"].as_u64())
        .filter(|n| *n > 0);
    let post = meta["post_tokens"]
        .as_u64()
        .or(meta["postTokens"].as_u64())
        .filter(|n| *n > 0);
    let took = meta["duration_ms"].as_f64().or(meta["durationMs"].as_f64());
    let mut parts = vec![say(
        match meta["trigger"].as_str() {
            Some("auto") => "compaction.compacted_auto",
            Some("manual") => "compaction.compacted_manual",
            _ => "compaction.compacted",
        },
        &[],
    )];
    if let Some(pre) = pre {
        let pre = crate::chat::fmt_tokens(pre);
        parts.push(match post {
            Some(post) => say(
                "compaction.tokens_before_after",
                &[
                    ("pre", pre.into()),
                    ("post", crate::chat::fmt_tokens(post).into()),
                ],
            ),
            None => say("compaction.tokens_before", &[("pre", pre.into())]),
        });
    }
    if let Some(took) = took.filter(|t| *t >= 1000.0) {
        parts.push(crate::format::span(took / 1000.0));
    }
    parts.join(" · ")
}

/// A note of Claude Code's own event (its system message) in the app's words (claude_events), and its link (a
/// repository change's Show in Git); None for one that says nothing.
pub fn claude_event(msg: &Value) -> Option<(String, Option<(Link, String)>)> {
    let subtype = msg["subtype"].as_str().unwrap_or("");
    if subtype == "vcs_state_changed" {
        let branch = msg["branch"].as_str().unwrap_or("");
        let said = say(
            "claude_events.repository",
            &[
                ("kind", msg["kind"].as_str().unwrap_or("").into()),
                ("branch", branch.into()),
            ],
        );
        let link = Link::Git {
            branch: (!branch.is_empty()).then(|| branch.to_owned()),
            folder: msg["cwd"]
                .as_str()
                .filter(|c| !c.is_empty())
                .map(str::to_owned),
        };
        return Some((said, Some((link, say("signal.show_in_git", &[])))));
    }
    if matches!(
        subtype,
        "init"
            | "status"
            | "compact_boundary"
            | "api_retry"
            | "session_title_changed"
            | "task_started"
            | "task_progress"
            | "task_updated"
            | "task_notification"
            | "background_tasks_changed"
            | "commands_changed"
            | "code_change_published"
            | "codex_turn_started"
            | "codex_context"
            | "baude_context"
    ) {
        return None;
    }
    let text = [&msg["content"], &msg["text"]]
        .into_iter()
        .find_map(|t| t.as_str().filter(|t| !t.trim().is_empty()))
        .unwrap_or("");
    let said = say(
        "claude_events.said",
        &[
            ("event", subtype.into()),
            ("level", msg["level"].as_str().unwrap_or("").into()),
            ("text", text.into()),
        ],
    );
    (!said.is_empty()).then_some((said, None))
}

fn task_of(msg: &Value) -> Task {
    let s = |key: &str| {
        msg[key]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
    };
    Task {
        task_id: s("task_id").unwrap_or_default(),
        tool_use_id: s("tool_use_id"),
        status: s("status").unwrap_or_else(|| "running".into()),
        task_type: s("task_type"),
        description: s("description"),
        summary: s("summary"),
        output_file: s("output_file"),
    }
}

fn merge_task(into: &mut Task, from: Task) {
    if !from.task_id.is_empty() {
        into.task_id = from.task_id;
    }
    into.tool_use_id = from.tool_use_id.or(into.tool_use_id.take());
    if !from.status.is_empty() {
        into.status = from.status;
    }
    into.task_type = from.task_type.or(into.task_type.take());
    into.description = from.description.or(into.description.take());
    into.summary = from.summary.or(into.summary.take());
    into.output_file = from.output_file.or(into.output_file.take());
}

/// A task's ending line (task_note_widget's words): what, its description, how it ended.
pub fn task_note(task: &Task, card: Option<&ToolCall>) -> TaskNote {
    let summary = task.summary.clone().unwrap_or_default();
    let summary = summary
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let mut ending = match task.status.as_str() {
        "completed" | "" => say("task_notes.finished", &[]),
        "failed" | "error" => say("task_notes.failed", &[]),
        "killed" => say("task_notes.stopped", &[]),
        other => other.to_owned(),
    };
    if let Some(caps) = Regex::new(r"exit code (\d+)").unwrap().captures(&summary) {
        ending = say(
            "task_notes.ending_exit",
            &[
                ("ending", ending.into()),
                ("code", caps[1].to_owned().into()),
            ],
        );
    }
    let what = match card {
        Some(card) => card.base().to_owned(),
        None if task.task_type.as_deref() == Some("local_agent")
            || summary.starts_with("Agent")
            || summary.starts_with("Subagent") =>
        {
            say("common.agent", &[])
        }
        None => say("task_notes.background_command", &[]),
    };
    let input = card.map(|c| &c.input);
    let mut description = input
        .and_then(|i| i["description"].as_str())
        .filter(|d| !d.is_empty())
        .map(str::to_owned)
        .or_else(|| task.description.clone().filter(|d| !d.is_empty()))
        .unwrap_or_else(|| {
            let quoted = Regex::new(r#"(?s)^[^"]*"(.*)""#).unwrap();
            let from = input
                .and_then(|i| i["command"].as_str())
                .map(str::to_owned)
                .or_else(|| quoted.captures(&summary).map(|c| c[1].to_owned()))
                .unwrap_or_else(|| summary.clone());
            from.trim()
                .lines()
                .next()
                .map(str::to_owned)
                .filter(|l| !l.is_empty())
                .unwrap_or_else(|| say("task_notes.unnamed", &[]))
        });
    if description.chars().count() > 80 {
        description = description.chars().take(79).collect::<String>() + "…";
    }
    TaskNote {
        task_id: (!task.task_id.is_empty()).then(|| task.task_id.clone()),
        tool_use_id: task.tool_use_id.clone(),
        what,
        description,
        ending,
        failed: task.failed(),
        summary,
    }
}

fn content_pictures(content: &Value) -> Vec<Attachment> {
    let mut out = Vec::new();
    for part in content.as_array().into_iter().flatten() {
        if part["type"] == "image" && part["source"]["type"] == "base64" {
            if let Ok(data) = base64::engine::general_purpose::STANDARD
                .decode(part["source"]["data"].as_str().unwrap_or(""))
            {
                out.push(Attachment::Image(Picture {
                    data: data.into(),
                    path: None,
                    media_type: part["source"]["media_type"].as_str().map(str::to_owned),
                }));
            }
        } else if part["type"] == "document" {
            out.push(Attachment::Document(
                part["title"].as_str().unwrap_or("document.pdf").to_owned(),
            ));
        }
    }
    out
}

/// What's said as a viewed chat is taken up again by your first message (windowremote.begin_resume): its claude gone
/// meanwhile, why it was (said even if it's running again); else "— Resumed —" only where its agent's started again
/// (the host lists it stopped), a history having been shown. None: nothing (one still running is attached to).
pub fn resume_note(
    reason: Option<&str>,
    history_shown: bool,
    agent_running: bool,
) -> Option<String> {
    match reason {
        Some(reason) => Some(say("chat_notes.resumed_from", &[("reason", reason.into())])),
        None if history_shown && !agent_running => Some(say("chat_notes.resumed", &[])),
        None => None,
    }
}

/// The parts of a user message the person wrote (transcripts._prompt_texts).
fn prompt_texts(content: &Value) -> Vec<String> {
    let texts: Vec<String> = match content {
        Value::String(text) => vec![text.clone()],
        Value::Array(parts) => parts
            .iter()
            .filter(|p| p["type"] == "text")
            .filter_map(|p| p["text"].as_str().map(str::to_owned))
            .collect(),
        _ => vec![],
    };
    texts
        .into_iter()
        .map(|t| strip_reminders(&t))
        .filter(|t| {
            !t.trim().is_empty() && !NOT_TYPED.iter().any(|p| t.trim_start().starts_with(p))
        })
        .collect()
}

/// A revert not sent yet: the message's uuid, the box's draft from before it, whether it was another's message.
#[derive(Clone, Debug, PartialEq)]
pub struct Revert {
    pub uuid: String,
    pub draft: String,
    pub theirs: bool,
}

impl Revert {
    /// Whether sending this makes the revert (windowproc.on_send): something typed or attached, or nothing for
    /// another's message (made with the box empty, nothing sent after); /clear, /new and /cd never.
    pub fn made_by(&self, typed: &str, attachments: bool) -> bool {
        let typed = typed.trim();
        let command = matches!(typed, "/clear" | "/new" | "/cd") || typed.starts_with("/cd ");
        !command && (!typed.is_empty() || attachments || self.theirs)
    }
}

/// A chat's transcript as the items to draw. Taken in as more of it comes (update).
#[derive(Default, Clone, Debug)]
pub struct History {
    pub items: Vec<Item>,
    pub cost: Option<f64>,
    /// The chat's model, as its records say (whether thinking is elided).
    pub model: Option<String>,
    /// Background tasks by id, as the chat's claude has told of them.
    pub tasks: BTreeMap<String, Task>,
    /// Artifacts' titles by URL (a reply's artifact link reads as its title).
    pub artifacts: BTreeMap<String, String>,
    /// Senders the host's store knows, by the message's uuid.
    pub senders: HashMap<String, Sender>,
    /// How many times it's been read again from the start (the transcript replaced, an earlier page come).
    pub rebuilds: u64,
    /// A revert not sent yet (windowdrafts.reverting): its message and all after it hidden till it's sent or Esc.
    pub reverting: Option<Revert>,
    /// The sender store's revision that's here (fetched again when its host lists a newer: client.sync_senders).
    pub senders_rev: Option<i64>,
    /// Whether the chat's claude is a Claude Code (a running call offers Background).
    pub claude: bool,
    seen: BTreeSet<String>,
    tools: HashMap<String, usize>,
    first_user: Option<String>,
    /// The calls drawn since your last message, and whether its stop was said.
    turn_calls: Vec<String>,
    stop_said: bool,
    /// Tool results that came before their calls (an older part read later).
    orphans: HashMap<String, Value>,
    /// The message streaming in (its content blocks), shown as the last items till it's whole.
    stream: Vec<Value>,
    streamed: usize,
    pages: BTreeMap<u64, u64>,
    live: usize,
    partial: Vec<u8>,
    /// The compaction under way (its mark's index), if one is.
    compacting: Option<usize>,
}

impl History {
    /// The chat as the side panel's Signal reads it (history::ChatBlock): your messages, replies, thoughts and calls,
    /// in order.
    pub fn chat_blocks(&self) -> Vec<crate::history::ChatBlock> {
        use crate::history::{ChatBlock, ToolCall as Call, summarize_tool};
        self.items
            .iter()
            .filter_map(|item| match item {
                Item::User(turn) => Some(ChatBlock::User(turn.text.clone())),
                Item::Reply { text, .. } => Some(ChatBlock::Reply(text.clone())),
                Item::Thinking { text, .. } => Some(ChatBlock::Thinking(text.clone())),
                Item::Tool(call) => Some(ChatBlock::Tool(Call {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    description: summarize_tool(&call.input),
                    body: call.input["command"].as_str().map(str::to_owned).unwrap_or_else(|| {
                        serde_json::to_string_pretty(&call.input).unwrap_or_default()
                    }),
                    input: call.input.clone(),
                    output: (!call.outputs.is_empty()).then(|| {
                        call.outputs.iter().map(|o| o.text.as_str()).collect::<Vec<_>>().join("\n")
                    }),
                    failed: call.state == ToolState::Error,
                })),
                _ => None,
            })
            .collect()
    }
}

impl History {
    pub fn read(transcript: &Transcript) -> Self {
        let mut history = Self::default();
        history.update(transcript);
        history
    }

    /// Takes in what came since it was last updated: false if nothing did. Read again from the start when the
    /// transcript was replaced or an earlier page came.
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
            let keep = (
                std::mem::take(&mut self.senders),
                self.senders_rev,
                self.claude,
                std::mem::take(&mut self.artifacts),
                self.reverting.take(),
            );
            *self = Self {
                rebuilds: self.rebuilds + 1,
                ..Self::default()
            };
            (
                self.senders,
                self.senders_rev,
                self.claude,
                self.artifacts,
                self.reverting,
            ) = keep;
        }
        let pages: Vec<_> = transcript
            .chunks
            .values()
            .filter(|chunk| !self.pages.contains_key(&chunk.offset))
            .collect();
        if pages.is_empty() && transcript.live.len() == self.live {
            return replaced || earlier;
        }
        let streamed = std::mem::take(&mut self.streamed);
        self.unstream(streamed);
        let mut whole_history = false;
        for chunk in pages {
            if self.pages.values().next_back() != Some(&chunk.offset) {
                self.partial.clear();
            }
            let mut bytes = std::mem::take(&mut self.partial);
            bytes.extend_from_slice(&chunk.bytes);
            let whole = chunk.next >= transcript.size;
            whole_history |= whole;
            // (the last line, with no newline after it yet: kept to read with the next page, unless the page ends the
            // transcript and it's whole)
            let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
            let mut rest = lines.pop().filter(|line| !line.is_empty());
            if whole && rest.is_some_and(|line| serde_json::from_slice::<Value>(line).is_ok()) {
                lines.extend(rest.take());
            }
            for line in lines {
                if let Ok(row) = serde_json::from_slice::<Value>(line) {
                    self.take(&row, false);
                }
            }
            self.partial = rest.map(<[u8]>::to_vec).unwrap_or_default();
            self.pages.insert(chunk.offset, chunk.next);
        }
        let live: Vec<Value> = transcript.live[self.live..].to_vec();
        for row in &live {
            self.take(row, true);
        }
        self.live = transcript.live.len();
        if whole_history && transcript.live.is_empty() {
            // (a finished chat read from its file: calls that never got a result were interrupted)
            self.settle();
        }
        let before = self.items.len();
        for block in self.stream.clone() {
            self.block(&block, false, None);
        }
        self.streamed = self.items.len() - before;
        true
    }

    fn unstream(&mut self, streamed: usize) {
        for item in self.items.drain(self.items.len() - streamed..) {
            if let Item::Tool(call) = item {
                self.tools.remove(&call.id);
            }
        }
    }

    /// How many items lead the stream's (those streaming in, last, may change on the next update).
    pub fn settled(&self) -> usize {
        self.items.len() - self.streamed
    }

    /// A quiet line the app says of what it did (a resume, a folder change, a failed attach), after what's been read
    /// and before the message streaming in.
    pub fn app_note(&mut self, text: String) {
        let streamed = std::mem::take(&mut self.streamed);
        self.unstream(streamed);
        self.note(text, None);
        let before = self.items.len();
        for block in self.stream.clone() {
            self.block(&block, false, None);
        }
        self.streamed = self.items.len() - before;
    }

    /// Calls still running and tasks never heard to end: interrupted (a saved chat, or its turn ended).
    pub fn settle(&mut self) {
        for item in &mut self.items {
            if let Item::Tool(call) = item
                && call.state == ToolState::Running
                && !self.orphans.contains_key(&call.id)
            {
                call.interrupt();
            } else if let Item::Tool(call) = item
                && call.state == ToolState::Background
                && call.task.as_ref().is_some_and(|t| t.running())
                && !self
                    .tasks
                    .get(&call.task.as_ref().unwrap().task_id)
                    .is_some_and(|t| !t.running())
            {
                call.state = ToolState::Interrupted;
            }
        }
    }

    fn push(&mut self, item: Item) {
        // (the cut-short line stays last)
        if let Some(Item::CutShort { .. }) = self.items.last() {
            let cut = self.items.pop();
            self.items.push(item);
            self.items.extend(cut);
        } else {
            self.items.push(item);
        }
    }

    fn note(&mut self, text: String, link: Option<(Link, String)>) {
        self.push(Item::Note { text, link });
    }

    /// A tool call's card, by its id.
    pub fn tool(&self, id: &str) -> Option<&ToolCall> {
        match self.items.get(*self.tools.get(id)?) {
            Some(Item::Tool(call)) => Some(call),
            _ => None,
        }
    }

    pub fn tool_mut(&mut self, id: &str) -> Option<&mut ToolCall> {
        match self.items.get_mut(*self.tools.get(id)?) {
            Some(Item::Tool(call)) => Some(call),
            _ => None,
        }
    }

    fn take(&mut self, row: &Value, live: bool) {
        let kind = row["type"].as_str().unwrap_or_default();
        if kind == "stream_event" {
            if row["parent_tool_use_id"].is_null() {
                stream(&mut self.stream, &row["event"]);
            }
            return;
        }
        if row["isSidechain"] == true || row["parent_tool_use_id"].is_string() {
            return;
        }
        if let Some(cost) = row["total_cost_usd"].as_f64() {
            self.cost = Some(cost);
        }
        match kind {
            "system" => return self.system(row),
            "result" => return self.result(row),
            "attachment" => return self.attachment(row),
            "frame-link" => {
                if let Some(url) = row["frameUrl"].as_str() {
                    let title = row["title"]
                        .as_str()
                        .filter(|t| !t.is_empty())
                        .map(str::to_owned)
                        .or_else(|| row["path"].as_str().and_then(tool::html_title))
                        .or_else(|| self.artifacts.get(url).cloned())
                        .unwrap_or_else(|| say("references.claude_artifact", &[]));
                    let drawn = self
                        .items
                        .iter()
                        .any(|i| matches!(i, Item::Tool(c) if c.artifact.as_ref().is_some_and(|a| a.url == url)));
                    if !drawn {
                        self.artifacts
                            .entry(url.to_owned())
                            .or_insert_with(|| title.clone());
                        self.push(Item::Artifact {
                            url: url.to_owned(),
                            title,
                        });
                    }
                }
                return;
            }
            "assistant" | "user" => {}
            _ => return,
        }
        if let Some(id) = row["uuid"].as_str().or_else(|| {
            row["message"]["id"]
                .as_str()
                .filter(|_| kind == "assistant")
        }) && !self.seen.insert(id.to_owned())
        {
            // (the same message again: a whole message after its stream, or the tail after the history; a persisted
            // page's rows are older than what's streaming in, so they don't end it)
            if kind == "assistant" && live {
                self.stream.clear();
            }
            return;
        }
        if row["isMeta"] == true {
            return;
        }
        let content = &row["message"]["content"];
        if kind == "assistant" {
            if live {
                self.stream.clear();
            }
            if let Some(model) = row["message"]["model"]
                .as_str()
                .filter(|m| *m != "<synthetic>")
            {
                self.model = Some(model.to_owned());
            }
            if self.compacting.is_some_and(|i| {
                matches!(
                    self.items.get(i),
                    Some(Item::Compact {
                        state: Compaction::Done(_),
                        ..
                    })
                )
            }) {
                self.compacting = None;
            }
            return self.assistant(row, live);
        }
        // a user record
        if row["isCompactSummary"] == true
            || (row["isSynthetic"] == true && row["isReplay"] != true && content.is_string())
        {
            let text = prompt_texts(content)
                .into_iter()
                .next()
                .unwrap_or_else(|| content.as_str().unwrap_or("").to_owned());
            return self.summary(&text);
        }
        if self.first_user.is_none() {
            self.first_user = row["uuid"].as_str().map(str::to_owned);
        }
        let stripped = content.as_str().map(strip_reminders);
        if let Some(task) = stripped.as_deref().and_then(task_notification) {
            return self.task_ended(task);
        }
        let first_text = stripped.clone().or_else(|| {
            content.as_array()?.iter().find(|p| p["type"] == "text")?["text"]
                .as_str()
                .map(str::to_owned)
        });
        if let Some((title, text)) = first_text.as_deref().and_then(ci_event) {
            return self.push(Item::CiEvent { title, text });
        }
        if stopped_mark(content) {
            return self.stopped();
        }
        if let Some(parts) = content.as_array()
            && parts.iter().any(|p| p["type"] == "tool_result")
        {
            for part in parts.iter().filter(|p| p["type"] == "tool_result") {
                self.tool_result(part, !live);
            }
            return;
        }
        let texts = prompt_texts(content);
        let attachments = content_pictures(content);
        if texts.is_empty() && attachments.is_empty() {
            return;
        }
        let text = texts
            .iter()
            .map(|t| clean_prompt(&command_text(t)))
            .collect::<Vec<_>>()
            .join("\n\n");
        // (the tag's only stripped: who it's from is the host's sender store's to say, never the tag's, wire.said_by)
        let (_, text) = baude_sender(&text);
        let uuid = row["uuid"].as_str().map(str::to_owned);
        let sender = uuid.as_ref().and_then(|u| self.senders.get(u).cloned());
        self.turn_calls.clear();
        self.stop_said = false;
        let outside = row["turnOrigin"].as_str().is_some_and(|o| o != "human");
        let turn = Turn {
            text,
            attachments,
            uuid: uuid.clone(),
            sender,
            ..Default::default()
        };
        if outside && self.first_user == uuid && turn.sender.is_none() {
            self.push(Item::StartPrompt(turn));
        } else {
            self.push(Item::User(turn));
        }
    }

    fn assistant(&mut self, row: &Value, live: bool) {
        let content = &row["message"]["content"];
        let text: String = match content {
            Value::String(text) => text.clone(),
            _ => content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|c| c["type"] == "text")
                .filter_map(|c| c["text"].as_str())
                .collect(),
        };
        let api_error = row["isApiErrorMessage"] == true
            || row["is_api_error_message"] == true
            || row["message"]["model"] == "<synthetic>";
        if api_error || row["error"] == "authentication_failed" {
            if live && (row["error"] == "authentication_failed" || needs_login(&text)) {
                // (a live turn's sign-in ran out: the card in its place)
                let reason = login_reason(if text.is_empty() {
                    row["error"].as_str().unwrap_or("")
                } else {
                    &text
                });
                let expired = Regex::new(
                    r"(?i)\b(?:expired|time limit|cannot be renewed|can't be renewed)\b",
                )
                .unwrap()
                .is_match(&text);
                self.items.retain(|i| !matches!(i, Item::Login(_)));
                return self.push(Item::Login(Login {
                    state: "needed".into(),
                    expired,
                    reason,
                    can_send_again: true,
                    ..Default::default()
                }));
            }
            if stop_said(text.trim()) {
                return self.stopped();
            }
            return self.push(Item::ApiError(text.trim().to_owned()));
        }
        let uuid = row["uuid"].as_str().map(str::to_owned);
        if let Some(text) = content.as_str() {
            if !text.trim().is_empty() {
                self.push(Item::Reply {
                    text: text.to_owned(),
                    uuid,
                });
            }
            return;
        }
        let model = row["message"]["model"].as_str().map(str::to_owned);
        for block in content.as_array().into_iter().flatten() {
            self.block(block, false, model.as_deref());
        }
        if let Some(Item::Reply { uuid: slot, .. }) = self.items.last_mut()
            && slot.is_none()
        {
            *slot = uuid;
        }
    }

    fn block(&mut self, block: &Value, user: bool, model: Option<&str>) {
        let text = |key: &str| block[key].as_str().filter(|text| !text.trim().is_empty());
        match block["type"].as_str() {
            Some("text") if !user => {
                if let Some(text) = text("text") {
                    for url in tool::artifact_url().find_iter(text) {
                        self.artifacts
                            .entry(url.as_str().to_owned())
                            .or_insert_with(|| say("references.claude_artifact", &[]));
                    }
                    self.push(Item::Reply {
                        text: text.to_owned(),
                        uuid: None,
                    });
                }
            }
            Some("thinking") if !user => {
                if let Some(text) = text("thinking") {
                    let elide = is_gemini(model.or(self.model.as_deref()).unwrap_or(""));
                    self.push(Item::Thinking {
                        text: text.to_owned(),
                        elide,
                    });
                }
            }
            Some("tool_use" | "server_tool_use") if !user => {
                let id = block["id"].as_str().unwrap_or_default().to_owned();
                if let Some(call) = self.tool_mut(&id) {
                    call.set_input(&block["input"]);
                } else {
                    let mut call = ToolCall::new(&id, block["name"].as_str().unwrap_or("Tool"));
                    if block["input"].as_object().is_some_and(|m| !m.is_empty())
                        || !block["partial"].is_string()
                    {
                        call.set_input(&block["input"]);
                    }
                    if let Some(partial) = block["partial"].as_str() {
                        call.add_partial(partial);
                        call.input_whole = false;
                    }
                    self.tools.insert(id.clone(), self.items.len());
                    self.turn_calls.push(id.clone());
                    self.push(Item::Tool(call));
                }
                if let Some(result) = self.orphans.remove(&id) {
                    self.tool_result(&result, true);
                }
            }
            Some(kind) if kind.ends_with("_tool_result") && !user => {
                let failed = block["content"]["type"]
                    .as_str()
                    .is_some_and(|t| t.ends_with("_error"));
                if let Some(call) = block["tool_use_id"]
                    .as_str()
                    .and_then(|id| self.tool_mut(id))
                {
                    call.state = if failed {
                        ToolState::Error
                    } else {
                        ToolState::Done
                    };
                }
            }
            _ => {}
        }
    }

    fn tool_result(&mut self, part: &Value, from_file: bool) {
        let Some(id) = part["tool_use_id"].as_str().map(str::to_owned) else {
            return;
        };
        if !self.tools.contains_key(&id) {
            self.orphans.insert(id, part.clone());
            return;
        }
        let content = part["content"].clone();
        let text = match &content {
            Value::String(t) => t.clone(),
            other => other
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        };
        // (a command its result says runs in the background: its task, known from here on)
        let backgrounded = Regex::new(
            r"Command (?:running in background|was manually backgrounded by user) with ID: (\S+?)\.?\s+Output is being written to: (\S+)",
        )
        .unwrap();
        let task = backgrounded.captures(&text).map(|caps| {
            let task_id = caps[1].to_owned();
            let task = self.tasks.entry(task_id.clone()).or_insert_with(|| Task {
                task_id: task_id.clone(),
                status: if from_file {
                    "running".into()
                } else {
                    "running".into()
                },
                task_type: Some("local_bash".into()),
                ..Default::default()
            });
            task.tool_use_id = Some(id.clone());
            task.output_file
                .get_or_insert(caps[2].trim_end_matches('.').to_owned());
            task.clone()
        });
        let is_error = part["is_error"] == true;
        let ended = task
            .as_ref()
            .and_then(|t| self.tasks.get(&t.task_id))
            .filter(|t| !t.running())
            .cloned();
        if let Some(call) = self.tool_mut(&id) {
            if let Some(task) = task {
                call.task = Some(task);
            }
            call.set_result(&content, is_error);
            if let Some(task) = ended {
                let tail = task
                    .output_file
                    .as_deref()
                    .map(|f| tool::read_tail(f, 6000));
                call.finish_task(task, tail);
            }
            if let Some(artifact) = call.artifact.clone() {
                self.artifacts.insert(artifact.url, artifact.title);
            }
        }
        // (its task's ending line drawn before it, an earlier part read later: the card says it ended now)
        self.items.retain(
            |item| !matches!(item, Item::TaskNote(n) if n.tool_use_id.as_deref() == Some(&id)),
        );
    }

    fn summary(&mut self, text: &str) {
        let summary = Summary::of(text);
        if let Some(Item::Compact {
            summary: slot @ None,
            ..
        }) = self
            .items
            .iter_mut()
            .rev()
            .find(|i| matches!(i, Item::Compact { .. }))
        {
            *slot = Some(summary);
            return;
        }
        self.push(Item::LoneSummary(summary));
    }

    fn compact_mark(&mut self, state: Compaction) {
        if let Some(index) = self.compacting
            && let Some(Item::Compact { state: slot, .. }) = self.items.get_mut(index)
            && matches!(slot, Compaction::Running(_))
        {
            *slot = state;
            return;
        }
        let running = matches!(state, Compaction::Running(_));
        self.push(Item::Compact {
            state,
            summary: None,
        });
        let index = self.items.len() - 1;
        if running {
            self.compacting = Some(index);
        }
        // (a summary drawn before its mark: adopted by it)
        if let Some(lone) = self
            .items
            .iter()
            .rposition(|i| matches!(i, Item::LoneSummary(_)))
            && let Item::LoneSummary(summary) = self.items.remove(lone)
            && let Some(Item::Compact { summary: slot, .. }) = self.items.last_mut()
        {
            *slot = Some(summary);
        }
    }

    fn system(&mut self, msg: &Value) {
        let subtype = msg["subtype"].as_str().unwrap_or("");
        match subtype {
            "init" => {
                if let Some(model) = msg["model"].as_str() {
                    self.model = Some(model.to_owned());
                }
            }
            "compact_boundary" => {
                let meta = if msg["compact_metadata"].is_object() {
                    &msg["compact_metadata"]
                } else {
                    &msg["compactMetadata"]
                };
                let done = Compaction::Done(compact_text(meta));
                if let Some(index) = self.compacting.filter(|i| {
                    matches!(
                        self.items.get(*i),
                        Some(Item::Compact {
                            state: Compaction::Running(_),
                            ..
                        })
                    )
                }) && let Some(Item::Compact { state, .. }) = self.items.get_mut(index)
                {
                    *state = done;
                } else {
                    self.compact_mark(done);
                    self.compacting = Some(self.items.len() - 1);
                }
            }
            "status" => {
                if msg["status"] == "compacting" {
                    let written = msg["compact_output_chars"].as_u64().filter(|n| *n > 0);
                    self.compact_mark(Compaction::Running(written));
                } else if msg["status"].is_null() {
                    match msg["compact_result"].as_str() {
                        Some("failed") => {
                            let said = match msg["compact_error"].as_str() {
                                Some(error) => {
                                    say("compaction.failed_because", &[("error", error.into())])
                                }
                                None => say("compaction.failed", &[]),
                            };
                            self.compact_mark(Compaction::Failed(said));
                            self.compacting = None;
                        }
                        Some("success") => {}
                        _ if msg.get("permissionMode").is_none() => {
                            // (it ended making none: its mark goes)
                            if let Some(index) = self.compacting.take()
                                && matches!(
                                    self.items.get(index),
                                    Some(Item::Compact {
                                        state: Compaction::Running(_),
                                        ..
                                    })
                                )
                            {
                                self.items.remove(index);
                                self.reindex();
                            }
                        }
                        _ => {}
                    }
                }
            }
            "task_started" | "task_progress" | "task_updated" | "task_notification" => {
                let mut incoming = task_of(msg);
                if subtype == "task_updated" {
                    incoming = task_of(&msg["patch"]);
                    incoming.task_id = msg["task_id"].as_str().unwrap_or("").to_owned();
                }
                if subtype == "task_progress" {
                    incoming.description = None;
                }
                if subtype != "task_notification" && subtype != "task_updated" {
                    incoming.status = "running".into();
                } else if subtype == "task_notification" && incoming.status.is_empty() {
                    incoming.status = "completed".into();
                }
                if incoming.task_id.is_empty() {
                    return;
                }
                let task = self
                    .tasks
                    .entry(incoming.task_id.clone())
                    .or_insert_with(|| Task {
                        task_id: incoming.task_id.clone(),
                        status: "running".into(),
                        ..Default::default()
                    });
                merge_task(task, incoming);
                let task = task.clone();
                if subtype == "task_started" {
                    if let Some(call) = task.tool_use_id.as_deref().and_then(|id| self.tool_mut(id))
                    {
                        call.bind_task(task);
                    }
                } else if subtype == "task_notification" {
                    self.task_ended(task);
                }
            }
            _ => {
                if let Some((said, link)) = claude_event(msg) {
                    self.note(said, link);
                }
            }
        }
    }

    fn reindex(&mut self) {
        self.tools = self
            .items
            .iter()
            .enumerate()
            .filter_map(|(i, item)| match item {
                Item::Tool(call) => Some((call.id.clone(), i)),
                _ => None,
            })
            .collect();
    }

    fn task_ended(&mut self, task: Task) {
        let mut task = task;
        if let Some(known) = self.tasks.get(&task.task_id) {
            let mut merged = known.clone();
            merge_task(&mut merged, task);
            task = merged;
        }
        if task.status.is_empty() {
            task.status = "completed".into();
        }
        if !task.task_id.is_empty() {
            self.tasks.insert(task.task_id.clone(), task.clone());
        }
        let card = task.tool_use_id.clone();
        if let Some(call) = card.as_deref().and_then(|id| self.tool_mut(id)) {
            if call.state.spins() || call.state == ToolState::Interrupted || call.task.is_none() {
                let tail = task
                    .output_file
                    .as_deref()
                    .map(|f| tool::read_tail(f, 6000));
                call.finish_task(task, tail);
            }
            return;
        }
        let noted = self.items.iter().any(|i| matches!(i, Item::TaskNote(n) if n.task_id.as_deref() == Some(&task.task_id) && !task.task_id.is_empty()));
        if !noted {
            self.push(Item::TaskNote(task_note(&task, None)));
        }
    }

    fn stopped(&mut self) {
        let cut = self.turn_calls.iter().any(|id| {
            self.tool(id)
                .is_some_and(|c| matches!(c.state, ToolState::Running | ToolState::Interrupted))
        });
        if !self.stop_said && !cut {
            self.note(say("chat_notes.interrupted", &[]), None);
        }
        self.stop_said = true;
    }

    fn result(&mut self, msg: &Value) {
        self.stream.clear();
        let mut cut = false;
        for id in self.turn_calls.clone() {
            if let Some(call) = self.tool_mut(&id)
                && call.state == ToolState::Running
            {
                call.interrupt();
                cut = true;
            }
        }
        if let Some(index) = self.compacting.take()
            && let Some(Item::Compact {
                state: state @ Compaction::Running(_),
                ..
            }) = self.items.get_mut(index)
        {
            *state = Compaction::Failed(say("compaction.unfinished", &[]));
        }
        if msg["is_error"] != true {
            return;
        }
        let said = msg["result"]
            .as_str()
            .unwrap_or("")
            .trim()
            .trim_start_matches('⚠')
            .trim()
            .to_owned();
        if ended_by_stop(msg) {
            if !cut && !self.stop_said {
                self.note(say("chat_notes.interrupted", &[]), None);
            }
            self.stop_said = true;
            return;
        }
        if needs_login(&said) {
            if !self.items.iter().any(|i| matches!(i, Item::Login(_))) {
                let expired = Regex::new(r"(?i)\b(?:expired|time limit|cannot be renewed)\b")
                    .unwrap()
                    .is_match(&said);
                self.push(Item::Login(Login {
                    state: "needed".into(),
                    expired,
                    reason: login_reason(&said),
                    can_send_again: true,
                    ..Default::default()
                }));
            }
            return;
        }
        // (unless the reply already showed this error as an API error line)
        let shown =
            self.items.iter().rev().take(4).any(
                |i| matches!(i, Item::ApiError(t) if t.trim_start_matches('⚠').trim() == said),
            );
        if !shown {
            let why = if said.is_empty() {
                msg["subtype"].as_str().unwrap_or("").to_owned()
            } else {
                said
            };
            self.note(say("chat_notes.turn_error", &[("why", why.into())]), None);
        }
    }

    fn attachment(&mut self, row: &Value) {
        let a = &row["attachment"];
        if a["type"] != "queued_command"
            || a["isMeta"] == true
            || a["commandMode"].as_str().unwrap_or("prompt") != "prompt"
            || a["origin"]["kind"] == "task-notification"
        {
            return;
        }
        let Some(prompt) = a["prompt"].as_str() else {
            return;
        };
        let text = command_text(&strip_reminders(prompt));
        if text.trim().is_empty() {
            return;
        }
        let uuid = a["source_uuid"]
            .as_str()
            .or(row["uuid"].as_str())
            .map(str::to_owned);
        if uuid.as_ref().is_some_and(|u| !self.seen.insert(u.clone())) {
            return;
        }
        // (the tag's only stripped: who it's from is the host's sender store's to say, never the tag's, wire.said_by)
        let (_, text) = baude_sender(&text);
        let sender = uuid.as_ref().and_then(|u| self.senders.get(u).cloned());
        self.turn_calls.clear();
        self.stop_said = false;
        self.push(Item::User(Turn {
            text,
            uuid,
            sender,
            ..Default::default()
        }));
    }

    /// The host's sender store came (or changed): messages it says are someone else's turn into theirs, in place.
    pub fn set_senders(&mut self, senders: HashMap<String, Sender>) {
        for item in &mut self.items {
            if let Item::User(turn) = item
                && let Some(sender) = turn.uuid.as_ref().and_then(|u| senders.get(u))
            {
                turn.sender = Some(sender.clone());
            }
        }
        self.senders = senders;
    }

    /// What the chat's agent is asking to be allowed, as its host lists it (Session.asks: a request id, the tool, its
    /// input): each on the latest unfinished call of that tool (its input the same, if one's is), which then draws
    /// amber with its input opened and the buttons under it; a call no longer asked, not asking. The host's list has
    /// no call id (claude's control_request's tool_use_id isn't kept), so the call's found as h_control_request's
    /// permission_card finds it when no id came: by the tool and what it was given.
    pub fn set_asks(&mut self, asks: &[(String, Option<String>, Option<Value>)]) -> bool {
        let before: Vec<Option<String>> = self.tool_calls().map(|c| c.asking.clone()).collect();
        let mut taken = HashSet::new();
        let mut asking: HashMap<usize, String> = HashMap::new();
        for (rid, tool, input) in asks {
            let Some(tool) = tool else { continue };
            let candidates: Vec<usize> = self
                .items
                .iter()
                .enumerate()
                .filter_map(|(i, item)| match item {
                    Item::Tool(c) if &c.name == tool && c.state.spins() && !taken.contains(&i) => {
                        Some(i)
                    }
                    _ => None,
                })
                .collect();
            let same = candidates.iter().rev().find(|i| {
                matches!(&self.items[**i], Item::Tool(c) if input.as_ref().is_some_and(|v| inputs_match(&c.input, v)))
            });
            if let Some(&i) = same.or(candidates.last()) {
                taken.insert(i);
                asking.insert(i, rid.clone());
            }
        }
        for (i, item) in self.items.iter_mut().enumerate() {
            if let Item::Tool(c) = item {
                c.asking = asking.remove(&i);
            }
        }
        before
            != self
                .tool_calls()
                .map(|c| c.asking.clone())
                .collect::<Vec<_>>()
    }

    pub fn tool_calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.items.iter().filter_map(|i| match i {
            Item::Tool(c) => Some(c),
            _ => None,
        })
    }

    /// The cut-short line at the end (a restart cut the last turn short), or gone.
    pub fn set_cut_short(&mut self, cut: bool) {
        self.items.retain(|i| !matches!(i, Item::CutShort { .. }));
        if cut {
            self.items.push(Item::CutShort { continuing: false });
        }
    }

    /// The rows to draw: tool calls run on folded into groups, elided thoughts into theirs (windowview.add_activity).
    pub fn rows(&self) -> Vec<Row> {
        // (a revert not sent: its message and what's after it not shown)
        let end = self
            .reverting
            .as_ref()
            .and_then(|r| self.turn_at(&r.uuid))
            .unwrap_or(self.items.len());
        let mut rows = Vec::new();
        let mut run: Vec<usize> = Vec::new();
        let mut thoughts: Vec<usize> = Vec::new();
        let flush_run = |rows: &mut Vec<Row>, run: &mut Vec<usize>| match run.len() {
            0 => {}
            1 => rows.push(Row::One(run.pop().unwrap())),
            _ => rows.push(Row::Group(std::mem::take(run))),
        };
        for (i, item) in self.items[..end].iter().enumerate() {
            match item {
                Item::Tool(call) if !call.stands_alone() => {
                    if !thoughts.is_empty() {
                        rows.push(Row::Thoughts(std::mem::take(&mut thoughts)));
                    }
                    run.push(i);
                }
                Item::Thinking { elide: true, .. } => {
                    flush_run(&mut rows, &mut run);
                    thoughts.push(i);
                }
                _ => {
                    flush_run(&mut rows, &mut run);
                    if !thoughts.is_empty() {
                        rows.push(Row::Thoughts(std::mem::take(&mut thoughts)));
                    }
                    rows.push(Row::One(i));
                }
            }
        }
        flush_run(&mut rows, &mut run);
        if !thoughts.is_empty() {
            rows.push(Row::Thoughts(thoughts));
        }
        rows
    }

    /// Each mesh call's chat looked up as the hosts here list it (mesh::listing), me: this chat's id (a start being
    /// made is found among the chats it started). True if any changed: their cards drawn again.
    pub fn set_meshes(&mut self, app: &crate::state::AppState, me: Option<&str>) -> bool {
        let mut taken: Vec<String> = Vec::new();
        let mut changed = false;
        for item in &mut self.items {
            if let Item::Tool(call) = item
                && call.is_mesh()
            {
                let found = mesh::listing(app, call, me, &taken);
                if let Some((at, _)) = &found {
                    taken.push(at.id.clone());
                }
                if call.listed != found {
                    call.listed = found;
                    changed = true;
                }
            }
        }
        changed
    }

    /// Each ask the chat's calls made, as its host's Inbox has it now (inboxview.AskInChat): an ask_user or
    /// revise_ask call's while it waits (or stopped), drawn in the call's place; an AskUserQuestion's its host made of
    /// it (BaudeInternal#477), in its form's. One gone from the Inbox (answered) leaves its call Answered in the
    /// Inbox. host: the chat's host's key; after set_asks (an AskUserQuestion's request). Whether anything changed.
    pub fn set_inbox(&mut self, app: &crate::state::AppState, host: &str, session: &str) -> bool {
        let mut changed = false;
        for item in &mut self.items {
            let Item::Tool(call) = item else { continue };
            let found = if let Some(id) = &call.ask {
                crate::ask_card::made(app, host, id)
            } else if call.base() == "AskUserQuestion"
                && let Some(request) = &call.asking
            {
                crate::ask_card::question(app, host, session, request)
            } else {
                None
            };
            let seen = call.inbox_seen || (found.is_some() && call.ask.is_some());
            if call.inbox != found || call.inbox_seen != seen {
                call.inbox = found;
                call.inbox_seen = seen;
                changed = true;
            }
        }
        changed
    }

    fn login_mut(&mut self) -> Option<&mut Login> {
        self.items.iter_mut().rev().find_map(|i| match i {
            Item::Login(l) => Some(l),
            _ => None,
        })
    }

    /// The sign-in card, if the chat has one.
    pub fn login(&self) -> Option<&Login> {
        self.items.iter().rev().find_map(|i| match i {
            Item::Login(l) => Some(l),
            _ => None,
        })
    }

    /// The chat's sign-in as its host has it (ChatLogin, the same on every head), on the card, unless this window's
    /// own goes on (it says how that goes itself). host: another machine's name; here: the chat's host is this one.
    /// Whether the card changed.
    pub fn set_chat_login(&mut self, login: Option<&baude_wire::types::ChatLogin>, host: Option<&str>, here: bool) -> bool {
        let Some(card) = self.login_mut() else { return false };
        let before = card.clone();
        card.host = host.map(str::to_owned);
        card.here = here;
        if !card.running && let Some(login) = login {
            let v = serde_json::to_value(login).unwrap_or_default();
            card.state = v["state"].as_str().unwrap_or("needed").to_owned();
            if let Some(reason) = v["reason"].as_str() {
                card.reason = reason.to_owned();
            }
            card.expired = v["expired"].as_bool().unwrap_or(card.expired);
            card.who = v["who"].as_str().map(str::to_owned).or(card.who.take());
        }
        *card != before
    }

    /// This window's sign-in started (LoginCard.start): Signing in…, Starting the sign-in…; what it said kept for if
    /// it's cancelled.
    pub fn login_started(&mut self) {
        let Some(card) = self.login_mut() else { return };
        let mut before = card.clone();
        before.before = None;
        card.before = Some(Box::new(before));
        card.state = "signing_in".into();
        card.running = true;
        card.url = None;
        card.heard = None;
        card.checking = false;
        card.said.clear();
    }

    /// A line claude auth login said (LoginCard.heard): the sign-in page's address (returned, to open it in the
    /// browser here, the first time, if the chat's host is this machine), or a line kept for if it fails (shown, if a
    /// pasted code's being checked: what claude says of it).
    pub fn login_heard(&mut self, line: &str) -> Option<String> {
        let card = self.login_mut()?;
        let line = login::clean(line);
        if let Some(url) = login::page(&line) {
            let first = card.url.is_none();
            card.url = Some(url.clone());
            return (first && card.here).then_some(url);
        }
        if !line.is_empty() && !line.starts_with("Opening browser") {
            card.said.push(line.clone());
            if card.checking {
                card.checking = false;
                card.heard = Some(line);
            }
        }
        None
    }

    /// A code pasted in and sent: Checking the code….
    pub fn login_checking(&mut self) {
        if let Some(card) = self.login_mut() {
            card.checking = true;
        }
    }

    /// This window's sign-in finished (LoginCard.done): signed in (who as); cancelled, the card as it was before it
    /// started; or why not, with Try Again.
    pub fn login_ended(&mut self, why: Option<String>, code: Option<i64>, who: Option<String>) {
        let Some(card) = self.login_mut() else { return };
        card.running = false;
        card.checking = false;
        if code == Some(0) {
            card.state = "signed_in".into();
            card.who = who;
            return;
        }
        if matches!(code, Some(-15) | Some(130)) && why.is_none() {
            match card.before.take() {
                Some(before) if before.state != "signing_in" => {
                    let (here, host) = (card.here, card.host.clone());
                    *card = *before;
                    card.here = here;
                    card.host = host;
                }
                _ => card.state = "cancelled".into(),
            }
            return;
        }
        card.reason = why
            .or_else(|| {
                card.said
                    .iter()
                    .rev()
                    .find(|x| {
                        let x = x.to_lowercase();
                        x.starts_with("login failed") || x.starts_with("error")
                    })
                    .cloned()
            })
            .or_else(|| card.said.last().cloned())
            .unwrap_or_default();
        card.state = "failed".into();
    }

    /// What the turn that failed for want of signing in sent (the last message of yours before its card), to send
    /// again once signed in (LoginCard.retry; its text).
    pub fn retry_text(&self) -> Option<String> {
        let at = self.items.iter().rposition(|i| matches!(i, Item::Login(_)))?;
        self.items[..at].iter().rev().find_map(|i| match i {
            Item::User(t) => Some(t.text.clone()).filter(|t| !t.trim().is_empty()),
            _ => None,
        })
    }

    /// Send again pressed: it's gone.
    pub fn login_resent(&mut self) {
        if let Some(card) = self.login_mut() {
            card.resent = true;
        }
    }

    /// Where a message (yours or another's) is in the items, by its uuid.
    fn turn_at(&self, uuid: &str) -> Option<usize> {
        self.items.iter().position(|i| match i {
            Item::User(t) | Item::StartPrompt(t) => t.uuid.as_deref() == Some(uuid),
            _ => false,
        })
    }

    /// A message reverted, tentatively (windowdrafts.revert_to): it and everything after it hidden, the box's draft
    /// kept to put back. Gives what goes in the box: its text, or None for another's (the box left as it is), and
    /// None as a whole when there's no such message. One already pending is let go of first, its draft kept (the one
    /// from before either).
    pub fn revert_to(&mut self, uuid: &str, draft: String) -> Option<Option<String>> {
        let at = self.turn_at(uuid)?;
        let (Item::User(turn) | Item::StartPrompt(turn)) = &self.items[at] else {
            return None;
        };
        let theirs = turn.sender.is_some();
        let text = (!theirs).then(|| turn.text.clone());
        let draft = self.reverting.take().map(|r| r.draft).unwrap_or(draft);
        self.reverting = Some(Revert {
            uuid: uuid.to_owned(),
            draft,
            theirs,
        });
        Some(text)
    }

    /// Esc on a revert not sent (cancel_revert): what it hid shown again; gives the draft to put back in the box.
    pub fn cancel_revert(&mut self) -> Option<String> {
        self.reverting.take().map(|r| r.draft)
    }

    /// The revert sent, if one's pending and what's sent makes it (Revert::made_by): taken, for the chat to be
    /// rewound to before its message, then what's in the box sent.
    pub fn take_revert(&mut self, typed: &str, attachments: bool) -> Option<Revert> {
        if self.reverting.as_ref()?.made_by(typed, attachments) {
            self.reverting.take()
        } else {
            None
        }
    }

    /// The tool calls of a row's items.
    pub fn calls<'a>(&'a self, row: &Row) -> Vec<&'a ToolCall> {
        row.items()
            .iter()
            .filter_map(|i| match self.items.get(*i) {
                Some(Item::Tool(call)) => Some(call),
                _ => None,
            })
            .collect()
    }
}

/// Whether a user message is only Claude Code's note of a turn stopped.
fn stopped_mark(content: &Value) -> bool {
    let texts: Vec<&str> = match content {
        Value::String(text) => vec![text.as_str()],
        Value::Array(parts) => {
            if parts.iter().any(|p| p["type"] != "text") {
                return false;
            }
            parts.iter().filter_map(|p| p["text"].as_str()).collect()
        }
        _ => return false,
    };
    let texts: Vec<_> = texts.into_iter().filter(|t| !t.trim().is_empty()).collect();
    !texts.is_empty() && texts.iter().all(|t| t.trim_start().starts_with(STOPPED))
}

/// A stream event taken into the message streaming in: its text, thinking and tool calls' input as they come.
fn stream(blocks: &mut Vec<Value>, event: &Value) {
    let index = || {
        event["index"]
            .as_u64()
            .and_then(|index| usize::try_from(index).ok())
    };
    match event["type"].as_str() {
        Some("message_start") => blocks.clear(),
        Some("content_block_start") if index() == Some(blocks.len()) => {
            blocks.push(event["content_block"].clone());
        }
        Some("content_block_delta") => {
            let delta = &event["delta"];
            if blocks.is_empty() && index().unwrap_or(0) == 0 && delta["text"].is_string() {
                blocks.push(json!({"type": "text", "text": ""}));
            }
            if let Some(block) = blocks.get_mut(index().unwrap_or(0)) {
                for (field, into) in [
                    ("text", "text"),
                    ("thinking", "thinking"),
                    ("partial_json", "partial"),
                ] {
                    if let Some(text) = delta[field].as_str() {
                        let mut combined = block[into].as_str().unwrap_or("").to_owned();
                        combined.push_str(text);
                        block[into] = json!(combined);
                    }
                }
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_goes_from_the_card_and_cancelled_says_what_it_said() {
        let mut h = History::default();
        h.items.push(Item::Login(Login { state: "needed".into(), reason: "OAuth token expired".into(), here: true, ..Default::default() }));
        h.login_started();
        assert_eq!(h.login().unwrap().line(), say("sign_in.starting", &[]));
        assert_eq!(h.login_heard("Opening browser to sign in…"), None);
        assert_eq!(h.login_heard("https://claude.ai/oauth/x").as_deref(), Some("https://claude.ai/oauth/x"));
        assert_eq!(h.login_heard("https://claude.ai/oauth/x"), None);
        assert!(h.login().unwrap().code_box() && h.login().unwrap().page_line().is_some());
        h.login_checking();
        h.login_heard("Invalid code");
        assert_eq!(h.login().unwrap().line(), "Invalid code");
        h.login_ended(None, Some(-15), None);
        let card = h.login().unwrap();
        assert_eq!((card.state.as_str(), card.reason.as_str(), card.running), ("needed", "OAuth token expired", false));
        h.login_started();
        h.login_heard("Login failed: denied");
        h.login_ended(None, Some(1), None);
        assert_eq!(h.login().unwrap().title(), say("sign_in.failed", &[]));
        assert_eq!(h.login().unwrap().line(), "Login failed: denied");
        h.login_started();
        h.login_ended(None, Some(0), Some("someone@example.com".into()));
        assert_eq!(h.login().unwrap().title(), say("sign_in.signed_in", &[]));
    }

    #[test]
    fn an_ask_takes_its_calls_place_till_its_answered() {
        use baude_wire::types::{Where, WhereVia};
        let mut app = crate::state::AppState::default();
        let address = Where {
            url: None,
            via: WhereVia::Local,
            dest: None,
            host: None,
            path: None,
            strict: None,
        };
        let mut remote =
            crate::hosts::Remote::new(0, "h".into(), address, crate::hosts::FoundBy::Local);
        remote.alias = Some("fixture-host".into());
        let ask = |status: &str| {
            serde_json::from_value::<baude_wire::types::InboxAsk>(
                json!({"id": "a1", "session": "s1", "at": 1.0,
                "status": status, "versions": [{"at": 1.0, "body": "Ship it?", "pictures": [],
                "buttons": [{"label": "Yes"}], "form": []}]}),
            )
            .unwrap()
        };
        remote.state.inbox.push(ask("waiting"));
        app.hosts.remotes.insert("h".into(), remote);
        let mut h = History::default();
        let mut call = ToolCall::new("t1", "mcp__chat__ask_user");
        call.ask = Some("a1".into());
        h.items.push(Item::Tool(call));
        assert!(h.set_inbox(&app, "h", "s1"));
        let shown = |h: &History| match &h.items[0] {
            Item::Tool(c) => (c.inbox.as_ref().map(|s| s.title()), c.inbox_seen),
            _ => unreachable!(),
        };
        assert_eq!(shown(&h), (Some("Ship it?".into()), true));
        assert!(!h.set_inbox(&app, "h", "s1"));
        app.hosts.remotes.get_mut("h").unwrap().state.inbox[0] = ask("answered");
        assert!(h.set_inbox(&app, "h", "s1"));
        assert_eq!(shown(&h), (None, true));
    }

    fn page(offset: u64, rows: &[Value]) -> crate::state::TranscriptChunk {
        let mut bytes = Vec::new();
        for row in rows {
            bytes.extend(serde_json::to_vec(row).unwrap());
            bytes.push(b'\n');
        }
        let next = offset + bytes.len() as u64;
        crate::state::TranscriptChunk {
            offset,
            next,
            size: next,
            bytes,
        }
    }

    fn of(rows: &[Value]) -> History {
        let mut transcript = Transcript::default();
        let chunk = page(0, rows);
        transcript.size = chunk.size;
        transcript.chunks.insert(0, chunk);
        History::read(&transcript)
    }

    fn user(id: &str, content: Value) -> Value {
        json!({"type": "user", "uuid": id, "message": {"content": content}})
    }

    fn assistant(id: &str, content: Value) -> Value {
        json!({"type": "assistant", "uuid": id, "message": {"content": content, "model": "claude-opus-4-7"}})
    }

    #[test]
    fn takes_in_only_what_came_and_matches_reading_it_whole() {
        let tool = assistant(
            "t",
            json!([{"type": "tool_use", "id": "x", "name": "Bash", "input": {"command": "ls"}}]),
        );
        let result = user(
            "r",
            json!([{"type": "tool_result", "tool_use_id": "x", "content": "a.txt"}]),
        );
        let mut transcript = Transcript::default();
        let first = page(0, &[user("1", json!("hi")), tool]);
        let next = first.next;
        transcript.chunks.insert(0, first);
        let mut history = History::read(&transcript);
        assert_eq!(history.items.len(), 2);
        let second = page(next, &[result]);
        transcript.size = second.size;
        transcript.chunks.insert(next, second);
        transcript
            .live
            .push(json!({"type": "stream_event", "event": {"type": "message_start"}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_delta", "delta": {"text": "so"}}}));
        assert!(history.update(&transcript));
        assert!(!history.update(&transcript));
        assert!(
            matches!(&history.items[1], Item::Tool(c) if c.outputs[0].text == "a.txt" && c.state == ToolState::Done)
        );
        assert!(matches!(history.items.last(), Some(Item::Reply { text, .. }) if text == "so"));
        transcript.live.push(assistant("a", json!("so done")));
        history.update(&transcript);
        assert!(
            matches!(history.items.last(), Some(Item::Reply { text, .. }) if text == "so done")
        );
        assert_eq!(history.items.len(), 3);
    }

    #[test]
    fn calls_run_on_fold_into_a_group_and_a_lone_one_stands() {
        let call = |id: &str| json!({"type": "tool_use", "id": id, "name": "Read", "input": {"file_path": "/a"}});
        let h = of(&[
            assistant("1", json!([call("a")])),
            assistant("2", json!([call("b")])),
            assistant("3", json!([{"type": "text", "text": "then"}])),
            assistant("4", json!([call("c")])),
        ]);
        let rows = h.rows();
        assert_eq!(rows, vec![Row::Group(vec![0, 1]), Row::One(2), Row::One(3)]);
        // (a saved chat's calls without results were interrupted)
        let (line, running) = group_line(&h.calls(&rows[0]));
        assert_eq!(line, "2 tool calls, 2 interrupted");
        assert!(!running);
    }

    #[test]
    fn a_stopped_turn_is_said_once_and_not_as_an_error() {
        let h = of(&[
            user("1", json!("go")),
            assistant("2", json!([{"type": "text", "text": "ok"}])),
            user(
                "3",
                json!([{"type": "text", "text": "[Request interrupted by user]"}]),
            ),
            json!({"type": "assistant", "uuid": "4", "isApiErrorMessage": true, "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "API Error: Request was aborted."}]}}),
        ]);
        let notes: Vec<_> = h
            .items
            .iter()
            .filter(|i| matches!(i, Item::Note { .. }))
            .collect();
        assert_eq!(notes.len(), 1);
        assert!(!h.items.iter().any(|i| matches!(i, Item::ApiError(_))));
        let h = of(&[
            json!({"type": "assistant", "uuid": "5", "isApiErrorMessage": true, "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "API Error: 529 Overloaded"}]}}),
        ]);
        assert!(matches!(&h.items[0], Item::ApiError(t) if t == "API Error: 529 Overloaded"));
    }

    #[test]
    fn compaction_marks_their_summaries_and_lone_summaries() {
        let h = of(&[
            json!({"type": "system", "subtype": "compact_boundary", "uuid": "b", "compactMetadata": {"trigger": "auto", "preTokens": 167000, "postTokens": 18000, "durationMs": 41000}}),
            json!({"type": "user", "uuid": "s", "isCompactSummary": true, "message": {"content": "Summary.\n<tools-used-before-summary>Bash, Read</tools-used-before-summary>"}}),
        ]);
        match &h.items[0] {
            Item::Compact {
                state: Compaction::Done(text),
                summary: Some(summary),
            } => {
                assert_eq!(
                    text,
                    "Conversation compacted automatically · 167k tokens of context → 18k · 41s"
                );
                assert_eq!(summary.tools, vec!["Bash", "Read"]);
                assert_eq!(summary.text, "Summary.");
            }
            other => panic!("{other:?}"),
        }
        let h = of(&[
            json!({"type": "user", "uuid": "s", "isCompactSummary": true, "message": {"content": "Alone"}}),
        ]);
        assert!(matches!(&h.items[0], Item::LoneSummary(s) if s.text == "Alone"));
    }

    #[test]
    fn a_revert_hides_its_message_and_after_till_sent_or_cancelled() {
        let mut h = of(&[
            user("1", json!("first")),
            assistant("a", json!([{"type": "text", "text": "one"}])),
            user("2", json!("second")),
            assistant("b", json!([{"type": "text", "text": "two"}])),
        ]);
        let all = h.rows().len();
        assert_eq!(
            h.revert_to("2", "draft".into()),
            Some(Some("second".into()))
        );
        assert_eq!(h.rows().len(), all - 2);
        // (another one reverted meanwhile: the first draft kept)
        assert_eq!(
            h.revert_to("1", "second".into()),
            Some(Some("first".into()))
        );
        assert_eq!(h.rows().len(), 0);
        assert!(h.take_revert("", false).is_none() && h.reverting.is_some());
        assert!(h.take_revert("/clear", false).is_none());
        assert_eq!(h.cancel_revert().as_deref(), Some("draft"));
        assert_eq!(h.rows().len(), all);
        h.revert_to("2", String::new());
        assert_eq!(
            h.take_revert("again", false).map(|r| r.uuid).as_deref(),
            Some("2")
        );
        assert_eq!(h.rows().len(), all);
        assert_eq!(h.revert_to("nope", String::new()), None);
    }

    #[test]
    fn a_page_doesnt_end_the_reply_streaming_in() {
        let mut transcript = Transcript::default();
        transcript
            .live
            .push(json!({"type": "stream_event", "event": {"type": "message_start"}}));
        transcript.live.push(json!({"type": "stream_event", "event": {"type": "content_block_start", "index": 0, "content_block": {"type": "text", "text": "hm"}}}));
        let mut history = History::read(&transcript);
        let old = page(0, &[assistant("o", json!("before"))]);
        transcript.size = old.next;
        transcript.chunks.insert(0, old);
        history.update(&transcript);
        assert!(matches!(history.items.last(), Some(Item::Reply { text, .. }) if text == "hm"));
        assert_eq!(history.settled(), history.items.len() - 1);
        assert_eq!(history.rebuilds, 0);
    }

    #[test]
    fn the_last_line_is_kept_till_its_whole() {
        let row = serde_json::to_vec(&user("1", json!("hi"))).unwrap();
        let cut = 10;
        let chunk = |from: usize, to: usize| crate::state::TranscriptChunk {
            offset: from as u64,
            next: to as u64,
            size: to as u64,
            bytes: row[from..to].to_vec(),
        };
        let mut transcript = Transcript {
            size: cut as u64,
            ..Transcript::default()
        };
        transcript.chunks.insert(0, chunk(0, cut));
        let mut history = History::read(&transcript);
        assert!(history.items.is_empty());
        transcript.size = row.len() as u64;
        transcript.chunks.insert(cut as u64, chunk(cut, row.len()));
        history.update(&transcript);
        assert!(matches!(&history.items[..], [Item::User(t)] if t.text == "hi"));
    }

    #[test]
    fn start_prompts_senders_and_injected_text() {
        let h = of(&[
            json!({"type": "user", "uuid": "1", "turnOrigin": "agent", "message": {"content": "<system-reminder>x</system-reminder>Do the thing"}}),
            user(
                "2",
                json!(
                    "<baude-sender name=\"Fern\" host=\"h\" host_name=\"mac\" kind=\"bot\">A message from Fern</baude-sender>\nHello"
                ),
            ),
            user("3", json!("<local-command-stdout>x</local-command-stdout>")),
            user(
                "4",
                json!("<command-name>/compact</command-name><command-args>now</command-args>"),
            ),
        ]);
        assert!(matches!(&h.items[0], Item::StartPrompt(t) if t.text == "Do the thing"));
        match &h.items[1] {
            Item::User(turn) => {
                // (the tag's stripped, but who it's from is the sender store's to say: wire.said_by)
                assert_eq!(turn.text, "Hello");
                assert!(turn.sender.is_none());
            }
            other => panic!("{other:?}"),
        }
        assert!(matches!(&h.items[2], Item::User(t) if t.text == "/compact now"));
    }

    #[test]
    fn background_task_endings_finish_their_cards_or_get_a_line() {
        let h = of(&[
            assistant(
                "1",
                json!([{"type": "tool_use", "id": "x", "name": "Bash", "input": {"command": "sleep 9", "description": "Wait"}}]),
            ),
            user(
                "2",
                json!([{"type": "tool_result", "tool_use_id": "x", "content": "Command running in background with ID: b1. Output is being written to: /nope"}]),
            ),
            user(
                "3",
                json!(
                    "<task-notification><task-id>b1</task-id><tool-use-id>x</tool-use-id><status>failed</status><summary>Background command \"sleep\" failed with exit code 2</summary></task-notification>"
                ),
            ),
            user(
                "4",
                json!(
                    "<task-notification><task-id>b9</task-id><status>completed</status><summary>Background command \"make all\" completed (exit code 0)</summary></task-notification>"
                ),
            ),
        ]);
        assert!(matches!(&h.items[0], Item::Tool(c) if c.state == ToolState::Error));
        match &h.items[1] {
            Item::TaskNote(note) => {
                assert_eq!(note.what, "Background command");
                assert_eq!(note.description, "make all");
                assert_eq!(note.ending, "finished (exit 0)");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn claude_events_and_ci_events_read_in_the_apps_words() {
        let h = of(&[
            json!({"type": "system", "subtype": "vcs_state_changed", "kind": "commit", "branch": "main"}),
            json!({"type": "system", "subtype": "agents_killed"}),
            json!({"type": "system", "subtype": "whatever"}),
            user(
                "c",
                json!(
                    "<ci-monitor-event>PR 12\n\nChecks failed at head commit abc</ci-monitor-event>"
                ),
            ),
        ]);
        assert!(
            matches!(&h.items[0], Item::Note { text, link: Some(_) } if text == "Committed on main")
        );
        assert!(
            matches!(&h.items[1], Item::Note { text, .. } if text == "Background agents stopped")
        );
        assert!(matches!(&h.items[2], Item::CiEvent { title, .. } if title == "Checks failed"));
    }

    #[test]
    fn a_live_sign_in_error_is_a_card() {
        let mut transcript = Transcript::default();
        transcript.live.push(json!({"type": "assistant", "uuid": "1", "isApiErrorMessage": true, "message": {"model": "<synthetic>", "content": [{"type": "text", "text": "OAuth token has expired. Please run /login"}]}}));
        let h = History::read(&transcript);
        match &h.items[0] {
            Item::Login(login) => {
                assert_eq!(login.title(), "Claude Code's sign-in expired");
                assert_eq!(login.line(), "OAuth token has expired.");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn gemini_thoughts_fold() {
        assert_eq!(thought_count("**Alpha**\nx\n\n**Beta**\ny"), 2);
        let h = of(&[
            json!({"type": "assistant", "uuid": "1", "message": {"model": "gemini-3-pro", "content": [{"type": "thinking", "thinking": "**A**\nx"}]}}),
        ]);
        assert_eq!(h.rows(), vec![Row::Thoughts(vec![0])]);
    }
}

/// Whether a call's input is what an ask lists (the host cuts its long strings short: a cut one matches the start).
fn inputs_match(call: &Value, asked: &Value) -> bool {
    match (call, asked) {
        (Value::Object(a), Value::Object(b)) => b
            .iter()
            .all(|(k, v)| a.get(k).is_some_and(|w| inputs_match(w, v))),
        (Value::String(a), Value::String(b)) => {
            a == b
                || a.starts_with(
                    b.trim_end_matches(['…', '.'])
                        .trim_end_matches("[cut]")
                        .trim_end(),
                )
        }
        (a, b) => a == b,
    }
}

#[cfg(test)]
mod asks_tests {
    use super::*;

    #[test]
    fn resumes_are_said_as_python_says_them() {
        assert_eq!(
            resume_note(Some("network error"), false, true).as_deref(),
            Some("— Resumed from network error —")
        );
        assert_eq!(
            resume_note(None, true, false).as_deref(),
            Some("— Resumed —")
        );
        assert_eq!(resume_note(None, true, true), None);
        assert_eq!(resume_note(None, false, false), None);
        let mut h = History::default();
        h.app_note("— Resumed —".into());
        assert!(matches!(&h.items[..], [Item::Note { text, .. }] if text == "— Resumed —"));
    }

    #[test]
    fn asks_land_on_their_calls() {
        let mut h = History::default();
        for (id, cmd) in [("a", "ls"), ("b", "rm -rf build")] {
            h.tools.insert(id.into(), h.items.len());
            h.items.push(Item::Tool(ToolCall {
                id: id.into(),
                name: "Bash".into(),
                input: json!({"command": cmd}),
                ..Default::default()
            }));
        }
        assert!(h.set_asks(&[(
            "r1".into(),
            Some("Bash".into()),
            Some(json!({"command": "ls"}))
        )]));
        assert_eq!(h.tool("a").unwrap().asking.as_deref(), Some("r1"));
        assert!(h.tool("b").unwrap().asking.is_none());
        assert!(h.set_asks(&[]));
        assert!(h.tool("a").unwrap().asking.is_none());
        assert!(!h.set_asks(&[]));
    }
}

/// What the transcript's buttons ask of a chat's agent, through its host (the "input" op, claude's stream-json):
/// a permission answered, a question answered, a call moved to the background, a message reverted, Continue.
pub mod act {
    use baude_wire::types::{Accepted, Allowed, AlwaysAllow, Input, SendersOp, SendersReply};
    use serde_json::{Value, json};
    use std::collections::HashMap;

    use super::Sender;
    use crate::connection::{Client, Error};

    async fn input(client: &Client, session: &str, msg: Value) -> Result<(), Error> {
        let _: Accepted = client
            .call(&serde_json::from_value::<Input>(
                json!({"op": "input", "session": session, "msg": msg}),
            )?)
            .await?;
        Ok(())
    }

    /// A permission's answer (h_control_request's card; inboxview.answer_permission): allow ("always" too, the tool
    /// then added to those its host allows by itself: always_allow), or deny.
    pub fn permission(answer: &str, input: &Value) -> Value {
        match answer {
            "allow" | "always" => json!({"behavior": "allow", "updatedInput": input}),
            _ => json!({"behavior": "deny", "message": "The user denied this tool use."}),
        }
    }

    /// AskUserQuestion's answers (QuestionForm): allowed with the answers in its input.
    pub fn answers(input: &Value, answers: &Value) -> Value {
        let mut given = input.clone();
        if let Some(map) = given.as_object_mut() {
            map.insert("answers".into(), answers.clone());
        }
        json!({"behavior": "allow", "updatedInput": given})
    }

    pub async fn respond(
        client: &Client,
        session: &str,
        request_id: &str,
        response: Value,
    ) -> Result<(), Error> {
        input(
            client,
            session,
            json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": response}}),
        )
        .await
    }

    /// A control request: its id (send_to_background's background_tasks, commit_revert's rewind_conversation).
    pub async fn control(client: &Client, session: &str, request: Value) -> Result<String, Error> {
        let request_id = uuid::Uuid::new_v4().to_string();
        input(
            client,
            session,
            json!({"type": "control_request", "request_id": request_id, "request": request}),
        )
        .await?;
        Ok(request_id)
    }

    /// The chat's host's sender store (who messages not from its user are from, by their uuid) and its revision.
    pub async fn senders(
        client: &Client,
        session: &str,
    ) -> Result<(i64, HashMap<String, Sender>), Error> {
        let reply: SendersReply = client
            .call(&serde_json::from_value::<SendersOp>(
                json!({"op": "senders", "session": session}),
            )?)
            .await?;
        let mut out = HashMap::new();
        for (uuid, stored) in reply.senders.unwrap_or_default() {
            let v = serde_json::to_value(&stored)?;
            let text = |k: &str| v[k].as_str().map(str::to_owned);
            out.insert(
                uuid,
                Sender {
                    kind: text("kind").unwrap_or_else(|| "host".into()),
                    name: text("name"),
                    host: text("host"),
                    host_name: text("host_name"),
                    session: text("session"),
                    task_name: text("task_name"),
                },
            );
        }
        Ok((reply.rev.as_ref().and_then(|n| n.as_i64()).unwrap_or(0), out))
    }

    /// A tool allowed in the chat whenever its agent asks for it, by its host (a head attached or not).
    pub async fn always_allow(client: &Client, session: &str, tool: &str) -> Result<(), Error> {
        let _: Allowed = client
            .call(&serde_json::from_value::<AlwaysAllow>(
                json!({"op": "always_allow", "session": session, "add": [tool]}),
            )?)
            .await?;
        Ok(())
    }

    pub async fn background(
        client: &Client,
        session: &str,
        tool_id: &str,
    ) -> Result<String, Error> {
        control(
            client,
            session,
            json!({"subtype": "background_tasks", "tool_use_id": tool_id}),
        )
        .await
    }

    pub async fn rewind(client: &Client, session: &str, uuid: &str) -> Result<String, Error> {
        control(
            client,
            session,
            json!({"subtype": "rewind_conversation", "target_message_uuid": uuid, "interrupt_if_running": true}),
        )
        .await
    }
}
