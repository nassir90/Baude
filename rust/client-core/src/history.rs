//! A chat's transcript as the blocks a window shows (what the user said, Claude's replies and thinking, its tool
//! calls with what they gave back), and how a tool call is described.

use baude_wire::text::{strip_reminders, unescape};
use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
// Raw Claude stream-json `tool_use.input` objects have per-tool schemas.
use serde_json::Value;

use crate::{
    copy::say,
    side_panel::told::{TaskNotification, started, task_notification},
    state::Transcript,
};

/// Claude Code's note, kept as a message of yours, that a turn was stopped ("[Request interrupted by user]", "… for
/// tool use]"): not something you typed, so not shown as yours.
fn stopped_mark(text: &str) -> bool {
    text.trim_start().starts_with("[Request interrupted by user")
}

#[derive(Clone, Debug, PartialEq)]
pub enum ChatBlock {
    User(String),
    /// What a chat started from outside (another chat, a Bot, a script, the desktop app) was first asked: at its
    /// top under "Started with this prompt", not as yours. With the pictures sent with it.
    StartPrompt { text: String, images: Vec<ToolImage> },
    Reply(String),
    Thinking(String),
    Tool(ToolCall),
    /// Where Claude Code compacted the conversation: a quiet line, its summary folded under it.
    Compaction(Compaction),
    /// A background task's ending, as one quiet line (a <task-notification>).
    TaskNote(TaskNote),
    /// Something said to the chat that isn't typed, folded under its title (a <ci-monitor-event>).
    Fold { title: String, text: String },
    /// An Inbox answer as its asker's told it (a <baude-inbox> block): drawn as a card, not its markup.
    InboxReply(InboxReply),
    /// What Claude Code says in place of a reply that didn't come ("API Error: …"): red, "API Error" bold
    ApiError(String),
    /// Where a turn was stopped (Claude Code's "[Request interrupted by user]"), said once, quietly, when no call it
    /// stopped says so itself.
    Interrupted,
    /// One of Claude Code's own events said as a quiet line (claude_events: a commit, a push, background agents stopped,
    /// a warning…), a commit's or a push's with where to see it on the Git page.
    Note(Note),
    /// The pictures sent with a message (pasted or attached), in order, beside its text: drawn on the person's side, stepped through
    /// with the chat's other pictures in the large view.
    Pictures(Vec<ToolImage>),
    /// A run of tool calls one after another, folded into one line, "› 5 tool calls, 1 failed":
    /// made as it's drawn (grouped), never read from a transcript.
    Tools(ToolRun),
}

/// A note of Claude Code's own event: what it says, and (the repository changed) where to see it.
#[derive(Clone, Debug, PartialEq)]
pub struct Note {
    pub text: String,
    pub git: Option<GitAt>,
    /// Claude ignoring the chat's folder's permission rules as it isn't trusted: what Trust This Folder trusts.
    pub trust: Option<TrustAsk>,
    pub artifact_url: Option<String>,
}

/// A folder Claude doesn't trust yet, and the .claude.json its trust is written to.
#[derive(Clone, Debug, PartialEq)]
pub struct TrustAsk {
    pub folder: String,
    pub config: String,
}

/// (the folder, the .claude.json to say it in, how many rules are ignored) for Claude's line saying a workspace isn't
/// trusted, else None.
pub fn untrusted(text: &str) -> Option<(String, String, u64)> {
    static SAID: std::sync::OnceLock<regex_lite::Regex> = std::sync::OnceLock::new();
    let said = SAID.get_or_init(|| {
        regex_lite::Regex::new(r#"(?s)Ignoring (\d+) permissions?\.\w+ entr(?:y|ies) from .*?this workspace has not been trusted.*?projects\["([^"]+)"\]\.hasTrustDialogAccepted: true in (\S+?\.claude\.json)"#)
            .expect("a regex")
    });
    let m = said.captures(text)?;
    Some((m[2].to_owned(), m[3].trim_end_matches(['.', ',']).to_owned(), m[1].parse().ok()?))
}

/// Where the Git page shows a repository change: its branch ("" none said), and its folder if it isn't the chat's.
#[derive(Clone, Debug, PartialEq)]
pub struct GitAt {
    pub branch: String,
    pub folder: Option<String>,
}

/// A whole number if what was given is one, else none (a row's never dropped for an odd value).
fn count<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    Ok(<Value as serde::Deserialize>::deserialize(d)?.as_u64())
}

/// True or false if what was given is one, else none.
fn flag<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
    Ok(<Value as serde::Deserialize>::deserialize(d)?.as_bool())
}

/// Words if what was given is a string, else none (an event's text or content, which may be anything).
fn words<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Ok(match serde_json::Value::deserialize(d)? {
        serde_json::Value::String(s) => Some(s),
        _ => None,
    })
}

/// A run's calls: the blocks themselves, shared, not copies (a run's made again every time the chat's drawn).
#[derive(Clone, Debug)]
pub struct ToolRun(pub Vec<std::sync::Arc<ChatBlock>>);

impl ToolRun {
    /// Its calls, in order.
    pub fn calls(&self) -> impl Iterator<Item = &ToolCall> {
        self.0.iter().filter_map(|b| match b.as_ref() {
            ChatBlock::Tool(t) => Some(t),
            _ => None,
        })
    }

    pub fn to_vec(&self) -> Vec<ToolCall> {
        self.calls().cloned().collect()
    }

    /// The same calls, the same blocks (not just equal ones).
    fn same(&self, other: &ToolRun) -> bool {
        self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| std::sync::Arc::ptr_eq(a, b))
    }
}

impl PartialEq for ToolRun {
    fn eq(&self, other: &Self) -> bool {
        self.same(other) || (self.0.len() == other.0.len() && self.0.iter().zip(&other.0).all(|(a, b)| a == b))
    }
}

/// The latest visible call for each Inbox ask, indexed by call ID so
/// drawing a card never has to parse its output a second time. Grouping
/// leaves these calls standalone, so skip folded runs entirely.
pub fn inbox_asks_by_call(blocks: &[std::sync::Arc<ChatBlock>]) -> std::collections::HashMap<String, String> {
    let mut latest = std::collections::HashMap::new();
    for block in blocks {
        if let ChatBlock::Tool(tool) = block.as_ref()
            && !tool.id.is_empty()
            && !tool.failed
            && crate::inboxask::ASKS_PERSON.contains(&tool.name.as_str())
            && let Some(id) = tool.output.as_deref().and_then(crate::inboxask::ask_made)
        {
            latest.insert(id, &tool.id);
        }
    }
    latest.into_iter().map(|(ask, call)| (call.clone(), ask)).collect()
}

/// Which of the messages shown are somebody else's, and whose, by their place among the blocks (user_uuids: each
/// message's, in order). Those left out are mine.
pub fn theirs<'a>(look: &crate::sender::Look, uuids: &[Option<String>], shown: impl IntoIterator<Item = &'a ChatBlock>) -> BTreeMap<usize, crate::sender::Sender> {
    let mut uuids = uuids.iter();
    shown
        .into_iter()
        .enumerate()
        .filter_map(|(row, block)| match block {
            ChatBlock::User(text) => Some((row, look.theirs(uuids.next().and_then(Option::as_deref), text)?)),
            _ => None,
        })
        .collect()
}

/// Which of the blocks shown are messages of yours that can be reverted, and by which uuid (user_uuids: each of yours in
/// order, those shown the same ones however the calls between them are folded). theirs: the ones that aren't.
pub fn revert_targets<'a>(
    uuids: &[Option<String>],
    theirs: &BTreeMap<usize, crate::sender::Sender>,
    shown: impl IntoIterator<Item = &'a ChatBlock>,
) -> BTreeMap<usize, String> {
    let visible = shown.into_iter().enumerate().filter_map(|(i, b)| match b {
        ChatBlock::User(_) => Some(i),
        _ => None,
    });
    uuids.iter().zip(visible).filter_map(|(uuid, row)| (!theirs.contains_key(&row)).then(|| Some((row, uuid.clone()?))).flatten()).collect()
}

/// The first of old's blocks, from there on, that's still among new (the very same), and where it is in each.
pub fn still_there(old: &[std::sync::Arc<ChatBlock>], new: &[std::sync::Arc<ChatBlock>], from: usize) -> Option<(usize, usize)> {
    let now: std::collections::HashMap<_, _> = new.iter().enumerate().map(|(at, block)| (std::sync::Arc::as_ptr(block), at)).collect();
    old.iter().enumerate().skip(from).find_map(|(at, block)| Some((at, *now.get(&std::sync::Arc::as_ptr(block))?)))
}

/// held, what a view keeps of the history's blocks, brought up to them after an update: a block that's as it was stays
/// the very same one, so what's drawn of it is kept. keep: those before it are as they were but for those the update
/// touched; None, it was read again from its start, and they're matched by what they say, from both ends (what's new may
/// have come in front, or its end been cut off). shown: a block as this view has it, where that isn't as it is.
pub fn share(
    held: &mut Vec<std::sync::Arc<ChatBlock>>,
    history: &ChatHistory,
    keep: Option<usize>,
    shown: impl Fn(&ChatBlock) -> Option<ChatBlock>,
) {
    use std::sync::Arc;
    let blocks = &history.blocks;
    let made = |block: &ChatBlock| Arc::new(shown(block).unwrap_or_else(|| block.clone()));
    if let Some(keep) = keep {
        let keep = keep.min(blocks.len()).min(held.len());
        held.truncate(keep);
        for &i in history.touched.range(..keep) {
            held[i] = made(&blocks[i]);
        }
        held.extend(blocks[keep..].iter().map(made));
        return;
    }
    let same = |old: &Arc<ChatBlock>, new: &ChatBlock| match shown(new) {
        Some(new) => **old == new,
        None => **old == *new,
    };
    let head = held.iter().zip(blocks).take_while(|(old, new)| same(old, new)).count();
    let (n_new, n_old) = (blocks.len(), held.len());
    let rest: Vec<Arc<ChatBlock>> = (head..n_new)
        .map(|i| {
            // (its place counted from the end, in those held before)
            let from_end = n_old.checked_sub(n_new - i).filter(|at| *at >= head).map(|at| &held[at]);
            from_end.filter(|old| same(old, &blocks[i])).cloned().unwrap_or_else(|| made(&blocks[i]))
        })
        .collect();
    held.truncate(head);
    held.extend(rest);
}

/// blocks as they're drawn: two or more tool calls in a row, with nothing said between
/// them, folded into one Tools block; a run of the same blocks as one in before (what was drawn last) is that one,
/// so it's seen unchanged and not drawn again.
pub fn grouped(blocks: &[std::sync::Arc<ChatBlock>], before: &[std::sync::Arc<ChatBlock>]) -> Vec<std::sync::Arc<ChatBlock>> {
    let earlier: std::collections::HashMap<*const ChatBlock, &std::sync::Arc<ChatBlock>> = before
        .iter()
        .filter_map(|b| match b.as_ref() {
            ChatBlock::Tools(run) => Some((std::sync::Arc::as_ptr(run.0.first()?), b)),
            _ => None,
        })
        .collect();
    let mut out = Vec::with_capacity(blocks.len());
    let mut run: Vec<std::sync::Arc<ChatBlock>> = Vec::new();
    let flush = |run: &mut Vec<std::sync::Arc<ChatBlock>>, out: &mut Vec<std::sync::Arc<ChatBlock>>| {
        if run.len() >= 2 {
            let made = ToolRun(std::mem::take(run));
            let kept = made.0.first().and_then(|f| earlier.get(&std::sync::Arc::as_ptr(f))).filter(
                |b| matches!(b.as_ref(), ChatBlock::Tools(r) if r.same(&made)),
            );
            out.push(kept.map_or_else(|| std::sync::Arc::new(ChatBlock::Tools(made)), |b| std::sync::Arc::clone(b)));
        } else {
            out.append(run);
        }
    };
    for block in blocks {
        match block.as_ref() {
            // (an ask of the person's, Meta's open_form, whose form is in its place under it, and what published an
            // artifact, its title in its place: never in a run)
            ChatBlock::Tool(t) if !crate::inboxask::ASKS_PERSON.contains(&t.name.as_str()) && t.name.rsplit("__").next() != Some("open_form") && !in_artifacts_place(t) => {
                run.push(std::sync::Arc::clone(block))
            }
            _ => {
                flush(&mut run, &mut out);
                out.push(std::sync::Arc::clone(block));
            }
        }
    }
    flush(&mut run, &mut out);
    out
}

/// Whether a call is told of by what it published: Claude's Artifact, and a Sites call once its Site is up (its calls
/// before that are in runs like any other).
fn in_artifacts_place(t: &ToolCall) -> bool {
    use crate::side_panel::artifacts::{Artifacts, SiteTitles, publishes};
    publishes(&t.name)
        && (t.name.rsplit("__").next() == Some("Artifact")
            || !t.failed && Artifacts::publication(&t.name, &t.input, t.output.as_deref().unwrap_or_default(), false, &SiteTitles::default()).is_some())
}

/// What a run's line says: "5 tool calls, 1 failed, 1 interrupted".
pub fn run_line(run: &ToolRun) -> String {
    let tools: Vec<&ToolCall> = run.calls().collect();
    let failed = tools.iter().filter(|t| t.failed).count();
    let cut = tools.iter().filter(|t| !t.failed && t.output.is_none() && t.interrupted).count();
    let mut line = say("tool_calls.count", &[("n", (tools.len() as i64).into())]);
    if failed > 0 {
        line += &say("tool_calls.failed", &[("n", (failed as i64).into())]);
    }
    if cut > 0 {
        line += &say("tool_calls.interrupted", &[("n", (cut as i64).into())]);
    }
    line
}

/// An Inbox answer's parts: the ask's title, the task it's from, who pressed (a Bot), the button
/// pressed, the form's values, what the person wrote, that they dismissed it, the ask itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InboxReply {
    pub title: String,
    pub task: Option<String>,
    pub by: Option<String>,
    pub pressed: Option<String>,
    pub fields: Vec<(String, String)>,
    pub wrote: Option<String>,
    pub dismissed: bool,
    pub the_ask: Option<String>,
}

/// A <baude-inbox …>…</baude-inbox> message (the whole of it), as its parts; None for any other text.
fn inbox_reply(text: &str) -> Option<InboxReply> {
    let text = text.trim();
    let rest = text.strip_prefix("<baude-inbox")?;
    let body_at = rest.find('>')?;
    let (attrs, body) = (&rest[..body_at], &rest[body_at + 1..]);
    let body = body.strip_suffix("</baude-inbox>")?;
    let attr = |all: &str, name: &str| -> Option<String> {
        let key = format!("{name}=\"");
        let from = all.find(&key)? + key.len();
        let to = all[from..].find('"')? + from;
        Some(unescape(&all[from..to]))
    };
    let mut reply = InboxReply {
        title: attr(attrs, "title").unwrap_or_default(),
        task: attr(attrs, "task").filter(|t| !t.is_empty()),
        by: attr(attrs, "by").filter(|b| !b.is_empty()),
        ..InboxReply::default()
    };
    // (each part in turn: <pressed>, <field label="…">, <wrote>, <ask>, <dismissed>)
    let mut at = body;
    while let Some(open) = at.find('<') {
        let after = &at[open + 1..];
        let Some(tag_end) = after.find(|c: char| c == '>' || c.is_whitespace()) else { break };
        let tag = &after[..tag_end];
        let Some(head_end) = after.find('>') else { break };
        let head = &after[..head_end];
        let close = format!("</{tag}>");
        let inner_from = open + 1 + head_end + 1;
        let Some(inner_len) = at[inner_from..].find(&close) else { break };
        let inner = unescape(at[inner_from..inner_from + inner_len].trim_matches('\n'));
        match tag {
            "pressed" => reply.pressed = Some(inner),
            "field" => reply.fields.push((attr(head, "label").or_else(|| attr(head, "name")).unwrap_or_default(), inner)),
            "wrote" => reply.wrote = Some(inner),
            "dismissed" => reply.dismissed = true,
            "ask" => reply.the_ask = Some(inner),
            _ => {}
        }
        at = &at[inner_from + inner_len + close.len()..];
    }
    Some(reply)
}

/// A background task's ending: "**Background command** · what it was — finished (exit 0)".
#[derive(Clone, Debug, PartialEq)]
pub struct TaskNote {
    pub what: String,
    pub desc: String,
    pub ending: String,
    pub failed: bool,
}

/// The inside of a tag in text, trimmed: `<name>…</name>`.
fn tag<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    let open = format!("<{name}>");
    let from = text.find(&open)? + open.len();
    let to = text[from..].find(&format!("</{name}>")).map_or(text.len(), |at| from + at);
    Some(text[from..to].trim())
}

/// The value of name="…" in a message's opening tag.
fn tag_attr(text: &str, name: &str) -> Option<String> {
    let head = &text[..text.find('>')?];
    let key = format!("{name}=\"");
    let from = head.find(&key)? + key.len();
    let to = head[from..].find('"')? + from;
    Some(unescape(&head[from..to]))
}

/// What a <task-notification> says, as its line.
fn task_note(told: &TaskNotification) -> TaskNote {
    let status = if told.status.is_empty() { "completed" } else { &told.status };
    let summary = unescape(&told.summary);
    let what = if summary.starts_with("Agent") || summary.starts_with("Subagent") {
        say("common.agent", &[])
    } else {
        say("task_notes.background_command", &[])
    };
    // (what it was: the quoted part of its summary, else the summary's first line, 80 characters at most)
    let quoted = summary.find('"').and_then(|a| summary.rfind('"').filter(|b| *b > a).map(|b| &summary[a + 1..b]));
    let mut desc = quoted.unwrap_or(&summary).trim().lines().next().unwrap_or("").to_owned();
    if desc.is_empty() {
        desc = say("task_notes.unnamed", &[]);
    }
    if desc.chars().count() > 80 {
        desc = desc.chars().take(79).collect::<String>() + "…";
    }
    let mut ending = match status {
        "completed" => say("task_notes.finished", &[]),
        "failed" => say("task_notes.failed", &[]),
        "killed" | "stopped" => say("task_notes.stopped", &[]),
        other => other.to_owned(),
    };
    if let Some(code) = summary.split("exit code ").nth(1).map(|r| r.chars().take_while(char::is_ascii_digit).collect::<String>()).filter(|c| !c.is_empty()) {
        ending = say("task_notes.ending_exit", &[("ending", ending.as_str().into()), ("code", code.as_str().into())]);
    }
    TaskNote { what, desc, ending, failed: matches!(status, "failed" | "killed" | "error") }
}

/// What a <ci-monitor-event> says: its title (what happened: its second paragraph's first
/// words) and all of it.
fn ci_event(text: &str) -> Option<(String, String)> {
    let rest = text.trim_start().strip_prefix("<ci-monitor-event>")?;
    let body = rest.split("</ci-monitor-event>").next().unwrap_or(rest).trim().to_owned();
    let said = body.split("\n\n").nth(1).unwrap_or("");
    let cut = [" at head commit ", ". ", "\n"].iter().filter_map(|sep| said.find(sep)).min().unwrap_or(said.len());
    let title: String = said[..cut].trim().chars().take(120).collect();
    let title = if title.is_empty() { say("transcript_notes.ci_event", &[]) } else { title };
    Some((title, body))
}

/// text without the <app_index>…</app_index> blocks in it (Meta's index, sent with its first message), the blank
/// lines round them closed up.
pub fn strip_app_index(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    let mut stripped = false;
    // (a block as meta::first_message puts one: the tag on a line of its own, closed on one of its own; one in prose,
    // or never closed, is what was said)
    while let Some(at) = rest.find("<app_index>\n") {
        let line_start = at == 0 || rest[..at].ends_with('\n');
        let close = rest[at..].find("\n</app_index>").map(|e| at + e + "\n</app_index>".len());
        match close.filter(|_| line_start) {
            Some(end) => {
                out.push_str(&rest[..at]);
                rest = &rest[end..];
                stripped = true;
            }
            None => {
                out.push_str(&rest[..at + "<app_index>\n".len()]);
                rest = &rest[at + "<app_index>\n".len()..];
            }
        }
    }
    out.push_str(rest);
    if !stripped {
        return text.to_owned();
    }
    let mut text = out.trim().to_owned();
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    text
}

/// Codex's thread taken by another of its processes ("thread-store conflict: thread … already has an active writer",
/// as each of its layers says it: BaudeInternal#668).
fn thread_busy(text: &str) -> bool {
    text.contains("already has an active writer")
}

/// A program's line said plainly where it's one we know (thread_busy), else as it is.
fn plain_note(text: &str) -> String {
    if thread_busy(text) { say("chat_notes.codex_thread_busy", &[]) } else { text.to_owned() }
}

/// A message of the person's as the chat draws it (a scene's, a head's that has only its text): said's.
pub fn said_block(text: &str) -> Option<ChatBlock> {
    said(text)
}

/// What a message of yours is as it's drawn (transcripts' _prompt_texts, task_notification, ci_event, _command_text,
/// clean_prompt): what you typed, a note, a fold, or nothing (what Claude Code or a client put in: a reminder, a
/// local command's output, a caveat, the mark of a stopped turn).
fn said(text: &str) -> Option<ChatBlock> {
    let text = strip_reminders(text);
    // (Meta's index, sent with its first message (meta::first_message): the app's, never shown as what you said)
    let unindexed;
    let text = if text.contains("<app_index>") {
        unindexed = strip_app_index(text);
        unindexed.as_str()
    } else {
        text
    };
    // (an Inbox answer, a sender's line before it (from the Inbox, its host): the card, which says whose it is)
    let unsent = crate::sender::said_by(text).map_or(text, |(_, said)| said);
    if let Some(reply) = inbox_reply(text).or_else(|| inbox_reply(unsent.trim())) {
        return Some(ChatBlock::InboxReply(reply));
    }
    if let Some(told) = task_notification(text) {
        return Some(ChatBlock::TaskNote(task_note(&told)));
    }
    if let Some((title, text)) = ci_event(text) {
        return Some(ChatBlock::Fold { title, text });
    }
    let start = text.trim_start();
    if start.is_empty()
        || stopped_mark(start)
        || baude_wire::is_image_scale_note(start)
        || ["<system-reminder", "<local-command", "Caveat:"].iter().any(|p| start.starts_with(p))
    {
        return None;
    }
    // ("<command-name>/foo</command-name><command-args>x</command-args>": "/foo x")
    // (only a message that is one: starting with the tag, closed)
    let command = start.starts_with("<command-name>") && start.contains("</command-name>");
    let text = match tag(start, "command-name").filter(|_| command) {
        Some(name) => format!("{name} {}", tag(start, "command-args").unwrap_or("")).trim().to_owned(),
        None => text.to_owned(),
    };
    // (the wrappers clients put round what's pasted)
    let mut clean = String::with_capacity(text.len());
    let mut rest = text.as_str();
    // (the nearer of an opening or closing wrapper, each time; one never closed with ">" left as it is)
    while let Some(at) = [rest.find("<pasted_content"), rest.find("</pasted_content")].into_iter().flatten().min() {
        let Some(end) = rest[at..].find('>') else { break };
        clean.push_str(&rest[..at]);
        rest = &rest[at + end + 1..];
    }
    clean.push_str(rest);
    let clean = clean.trim();
    (!clean.is_empty()).then(|| ChatBlock::User(clean.to_owned()))
}

/// A compaction: how it went, what it did, and the summary it wrote once that's come.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Compaction {
    pub state: CompactState,
    pub meta: CompactMeta,
    /// The summary, without the list of tools Claude Code puts in it (`tools`).
    pub summary: Option<String>,
    /// The tools the conversation had used before it (its <tools-used-before-summary>).
    pub tools: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum CompactState {
    /// Under way (claude's status "compacting"), and how many characters of its summary it says are written.
    Running(Option<u64>),
    #[default]
    Done,
    /// Only its summary's known: where it happened isn't read (yet).
    Unmarked,
    /// Failed, and claude's compact_error if it gave one.
    Failed(Option<String>),
    /// Its status ended with no result: none made (a PreCompact hook stopped it; nothing to do).
    Unfinished,
}

/// A compact_boundary's metadata: as claude streams it (snake case) or as the transcript keeps it (camel case).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct CompactMeta {
    #[serde(default)]
    pub trigger: Option<String>,
    #[serde(default, alias = "preTokens")]
    pub pre_tokens: Option<u64>,
    #[serde(default, alias = "postTokens")]
    pub post_tokens: Option<u64>,
    #[serde(default, alias = "durationMs")]
    pub duration_ms: Option<f64>,
}

impl Compaction {
    /// What its line says (nothing: it has none): "Conversation compacted automatically ·
    /// 167k tokens of context → 18k · 41s"; "Compacting the conversation"; "Compaction failed: …".
    pub fn line(&self) -> String {
        match &self.state {
            CompactState::Running(Some(written)) if *written > 0 => {
                say("compaction.running_written", &[("written", (*written as i64).into())])
            }
            CompactState::Running(_) => say("compaction.running", &[]),
            CompactState::Failed(Some(error)) => say("compaction.failed_because", &[("error", error.as_str().into())]),
            CompactState::Failed(None) => say("compaction.failed", &[]),
            CompactState::Unfinished => say("compaction.unfinished", &[]),
            CompactState::Unmarked => String::new(),
            CompactState::Done => self.meta.line(),
        }
    }
}

impl CompactMeta {
    /// What it did: "Conversation compacted automatically · 167k tokens of context → 18k · 41s".
    pub fn line(&self) -> String {
        let mut parts = vec![say(
            match self.trigger.as_deref() {
                Some("auto") => "compaction.compacted_auto",
                Some("manual") => "compaction.compacted_manual",
                _ => "compaction.compacted",
            },
            &[],
        )];
        if let Some(pre) = self.pre_tokens.filter(|n| *n > 0) {
            let pre = crate::chat::fmt_tokens(pre);
            parts.push(match self.post_tokens.filter(|n| *n > 0) {
                Some(post) => say(
                    "compaction.tokens_before_after",
                    &[("pre", pre.as_str().into()), ("post", crate::chat::fmt_tokens(post).as_str().into())],
                ),
                None => say("compaction.tokens_before", &[("pre", pre.as_str().into())]),
            });
        }
        if let Some(ms) = self.duration_ms.filter(|ms| *ms >= 1000.0) {
            parts.push(crate::when::span(ms / 1000.0));
        }
        parts.join(" · ")
    }
}

/// How Claude Code opens the summary it writes of a conversation it compacted.
pub const SUMMARY_OPENS: &str = "This session is being continued from a previous conversation";

/// A compaction's summary as it's read: its text without the list of tools the
/// conversation had used that Claude Code puts in it (<tools-used-before-summary>, in a <system-reminder> or not;
/// a reminder left with nothing else in it goes too), and those tools' names.
pub fn summary_tools(text: &str) -> (String, Vec<String>) {
    const OPEN: &str = "<tools-used-before-summary>";
    const CLOSE: &str = "</tools-used-before-summary>";
    let mut text = text.to_owned();
    let mut names = Vec::new();
    while let Some(from) = text.find(OPEN) {
        let Some(to) = text[from..].find(CLOSE).map(|at| from + at) else { break };
        names.extend(text[from + OPEN.len()..to].split(',').map(str::trim).filter(|n| !n.is_empty()).map(str::to_owned));
        text.replace_range(from..to + CLOSE.len(), "");
    }
    // (a reminder that held only the list, emptied)
    loop {
        let Some(from) = text.find("<system-reminder>") else { break };
        let Some(to) = text[from..].find("</system-reminder>").map(|at| from + at) else { break };
        if !text[from + "<system-reminder>".len()..to].trim().is_empty() {
            break;
        }
        text.replace_range(from..to + "</system-reminder>".len(), "");
    }
    while text.contains("\n\n\n") {
        text = text.replace("\n\n\n", "\n\n");
    }
    (text.trim().to_owned(), names)
}

#[derive(Clone, Debug, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    /// What it was called with, as Claude sent it (arbitrary JSON per tool schema).
    pub input: Value,
    /// One line on what it's for (summarize_tool).
    pub description: String,
    /// What its input toggle opens: a command as it is, else the input as JSON.
    pub body: String,
    pub output: Option<String>,
    /// The pictures its result carried (an image the Read tool read), decoded, in order.
    pub images: Vec<ToolImage>,
    pub failed: bool,
    /// Its turn ended with no output for it (a result came, or a message after it): it isn't running.
    pub ended: bool,
    /// Its turn was stopped before it gave anything back (a stop ended it, not just a turn's end).
    pub interrupted: bool,
    /// The task it goes on as in the background, once its result has said so.
    pub background: Option<Background>,
}

/// A call going on in the background, past its first result (which only says it started): a command or a subagent.
#[derive(Clone, Debug, PartialEq)]
pub struct Background {
    /// Its task's id, as its chat's listing names those running.
    pub task: String,
    /// The file a command writes its output to; a subagent has none.
    pub output_file: Option<String>,
    /// It ended, and its call's output is what it came to.
    pub over: bool,
}

/// A picture in a tool's result: its bytes as the file held them (PNG, JPEG, GIF, WebP) and their media type.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolImage {
    pub media_type: String,
    pub data: std::sync::Arc<crate::encoded::Encoded>,
}

/// An MCP tool an Antigravity chat called as its host kept it before BaudeInternal#699: Bash, with {ServerName,
/// ToolName, Arguments, description: "MCP Tool <name>"} and no command; as mcp__<server>__<tool> with its arguments,
/// as the host names one now (daemon toolnames::antigravity_mcp). None for any other call.
/// (input: the tool's own arguments, free form)
fn mcp_kept_as_command(name: &str, input: &Value) -> Option<(String, Value)> {
    let inp = input.as_object().filter(|_| name == "Bash")?;
    let text = |k: &str| inp.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let (server, tool) = (text("ServerName")?, text("ToolName")?);
    if inp.contains_key("command") {
        return None;
    }
    let args = match inp.get("Arguments") {
        Some(Value::Object(args)) => Value::Object(args.clone()),
        Some(Value::String(text)) => serde_json::from_str::<Value>(text).ok().filter(Value::is_object).unwrap_or_else(|| serde_json::json!({})),
        _ => serde_json::json!({}),
    };
    Some((format!("mcp__{}__{tool}", baude_toolnames::key(server)), args))
}

impl ToolCall {
    // (input: the tool's own arguments, free form; only its command is read)
    fn new(id: &str, name: &str, input: &Value) -> Self {
        // (an MCP tool an Antigravity chat called, kept before its host named it as one: as it'd be named now)
        let kept = mcp_kept_as_command(name, input);
        let (name, input) = kept.as_ref().map_or((name, input), |(n, i)| (n.as_str(), i));
        let command = input
            .as_object()
            .and_then(|o| o.get("command"))
            .and_then(Value::as_str);
        Self {
            id: id.into(),
            name: name.into(),
            description: summarize_tool(name, input),
            body: command
                .map(str::to_owned)
                .unwrap_or_else(|| serde_json::to_string_pretty(input).unwrap_or_default()),
            input: input.clone(),
            output: None,
            images: Vec::new(),
            failed: false,
            ended: false,
            interrupted: false,
            background: None,
        }
    }

    /// Whether it's still running: no output yet, and its turn not over; or it went on in the background and hasn't
    /// ended.
    pub fn running(&self) -> bool {
        self.output.is_none() && !self.ended || self.in_background()
    }

    /// Whether it's running in the background, its first result come.
    pub fn in_background(&self) -> bool {
        self.background.as_ref().is_some_and(|b| !b.over)
    }

    pub fn is_shell(&self) -> bool {
        is_shell(&self.name)
    }

    /// Whether Claude Code could move it to the background (its Ctrl+B, background_tasks by its call): a command or a
    /// subagent still running in the foreground.
    pub fn backgroundable(&self) -> bool {
        let base = self.name.rsplit("__").next().unwrap_or(&self.name);
        // BashOutput reads an existing job. It uses the shell card but cannot itself be moved.
        self.running() && !self.in_background() && !self.interrupted && matches!(base, "Bash" | "PowerShell" | "Agent" | "Task")
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct TranscriptRow {
    #[serde(rename = "frameUrl")]
    frame_url: Option<String>,
    title: Option<String>,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default, rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(default)]
    parent_tool_use_id: Option<String>,
    #[serde(default)]
    total_cost_usd: Option<f64>,
    #[serde(default)]
    message: Option<RowMessage>,
    #[serde(default)]
    event: Option<StreamEvent>,
    #[serde(default)]
    subtype: Option<String>,
    /// Claude Code's own rows kept as the user's (a command's caveat, a reminder): never drawn.
    #[serde(default, rename = "isMeta")]
    is_meta: Option<bool>,
    /// Claude Code's own row beside a turn (an image's scaling note), not always marked isMeta: never drawn.
    #[serde(default, rename = "turnCompanion")]
    turn_companion: Option<bool>,
    /// A `_said` this window made up for a Send now's run of several messages (Network::said_now), whose host sends
    /// it with a uuid of its own: its copy known by its text.
    #[serde(default, rename = "_local")]
    local: Option<bool>,
    /// Who began the turn a user row starts: "human" typed; another (a session, a script) started it from outside.
    #[serde(default, rename = "turnOrigin")]
    turn_origin: Option<String>,
    /// A compaction's summary, as the transcript keeps it.
    #[serde(default, rename = "isCompactSummary")]
    is_compact_summary: Option<bool>,
    /// The summary as claude streams it: the message after its boundary (not one of the conversation's replayed).
    #[serde(default, rename = "isSynthetic")]
    is_synthetic: Option<bool>,
    #[serde(default, rename = "isReplay")]
    is_replay: Option<bool>,
    #[serde(default, rename = "compactMetadata", alias = "compact_metadata")]
    compact_metadata: Option<CompactMeta>,
    /// A status row's status: absent, null (one ended) or a word ("compacting").
    #[serde(default, deserialize_with = "present")]
    status: Option<Option<String>>,
    /// A background task's ending, as it happens: which, its call, what it came to and the file it wrote.
    #[serde(default)]
    task_id: Option<String>,
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    summary: Option<String>,
    #[serde(default)]
    output_file: Option<String>,
    #[serde(default)]
    compact_result: Option<String>,
    #[serde(default)]
    compact_error: Option<String>,
    #[serde(default)]
    compact_output_chars: Option<u64>,
    #[serde(default, rename = "permissionMode")]
    permission_mode: Option<String>,
    /// A vcs_state_changed's: what changed (commit, push, merge, rebase), on which branch, in which folder.
    #[serde(default, rename = "kind", alias = "vcs_kind")]
    vcs_kind: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(default)]
    cwd: Option<String>,
    /// Another event's level (warning, error) and what it said.
    #[serde(default)]
    level: Option<String>,
    #[serde(default, deserialize_with = "words")]
    text: Option<String>,
    /// An event's message, when it's words (another row's content is its message's, not this).
    #[serde(default, deserialize_with = "words")]
    content: Option<String>,
    /// A reply that's Claude Code's word that the API failed, not the model's.
    #[serde(default, rename = "isApiErrorMessage")]
    is_api_error: Option<bool>,
    /// A turn's end (result): whether it failed, and what it said.
    #[serde(default, deserialize_with = "flag")]
    is_error: Option<bool>,
    /// A revert's mark (last-prompt, rewound): the last record it keeps, what came after it dropped.
    #[serde(default, deserialize_with = "flag")]
    rewound: Option<bool>,
    #[serde(default, rename = "leafUuid", deserialize_with = "words")]
    leaf_uuid: Option<String>,
    /// A _stderr's: Claude Code's own (said as its stderr), not another program's or the host's note.
    #[serde(default, deserialize_with = "flag")]
    claude: Option<bool>,
    #[serde(default, deserialize_with = "words")]
    result: Option<String>,
    /// An api_retry's: which attempt of how many, and the API's status, if it answered.
    #[serde(default, deserialize_with = "count")]
    attempt: Option<u64>,
    #[serde(default, deserialize_with = "count")]
    max_retries: Option<u64>,
    #[serde(default, deserialize_with = "count")]
    error_status: Option<u64>,
    /// What Claude Code keeps beside the conversation: a message sent while a turn ran is one (queued_command).
    #[serde(default)]
    attachment: Option<RowAttachment>,
}

/// An attachment row's: a message sent mid-turn, as Claude Code keeps it.
#[derive(Clone, Debug, Default, Deserialize)]
struct RowAttachment {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    prompt: Option<RowContent>,
    #[serde(default, rename = "isMeta")]
    is_meta: Option<bool>,
    #[serde(default, rename = "commandMode")]
    command_mode: Option<String>,
    #[serde(default)]
    origin: Option<AttachmentOrigin>,
    /// What it was sent with: the uuid its echo was shown by (a revert names it too).
    #[serde(default)]
    source_uuid: Option<String>,
}

impl RowAttachment {
    /// A message sent while a turn ran, taken into it: not one of Claude Code's own, a command's, or a task's ending.
    fn sent(&self) -> bool {
        self.kind == "queued_command"
            && self.is_meta != Some(true)
            && self.command_mode.as_deref().is_none_or(|m| m == "prompt")
            && self.origin.as_ref().and_then(|o| o.kind.as_deref()) != Some("task-notification")
    }
}

/// The id a transcript's line has a message sent by, if it's one: what its echo here (`_said`) was shown by.
pub(crate) fn sent_id(line: &str) -> Option<String> {
    let row = serde_json::from_str::<TranscriptRow>(line).ok()?;
    match row.kind.as_str() {
        "user" => row.uuid,
        "attachment" => row.attachment.filter(RowAttachment::sent)?.source_uuid,
        _ => None,
    }
}

#[derive(Clone, Debug, Default, Deserialize)]
struct AttachmentOrigin {
    #[serde(default)]
    kind: Option<String>,
}

/// A field there, even null (Some(None)), told from one missing (None, by serde's default).
fn present<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Option<String>>, D::Error> {
    Option::<String>::deserialize(d).map(Some)
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RowMessage {
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    content: Option<RowContent>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum RowContent {
    Text(String),
    Blocks(Vec<ContentBlock>),
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ContentBlock {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
    #[serde(default)]
    id: Option<String>,
    #[serde(default)]
    name: Option<String>,
    /// Arbitrary JSON tool input per tool schema.
    #[serde(default)]
    input: Value,
    #[serde(default)]
    tool_use_id: Option<String>,
    #[serde(default)]
    content: Option<ToolResultContent>,
    #[serde(default)]
    is_error: Option<bool>,
    /// A picture's, in a message the person sent (`{"type":"image","source":{…}}`).
    #[serde(default)]
    source: Option<ImageSource>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum ToolResultContent {
    Text(String),
    Parts(Vec<TextPart>),
}

/// One part of a tool's result: text, or an image (`{"type":"image","source":{"type":"base64",…}}`).
#[derive(Clone, Debug, Default, Deserialize)]
struct TextPart {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    source: Option<ImageSource>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ImageSource {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    media_type: String,
    #[serde(default)]
    data: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct StreamEvent {
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    index: Option<usize>,
    #[serde(default)]
    content_block: Option<ContentBlock>,
    #[serde(default)]
    delta: Option<StreamDelta>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct StreamDelta {
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    thinking: Option<String>,
}

pub type Publications = std::sync::Arc<BTreeMap<usize, (Option<String>, crate::side_panel::artifacts::Artifact)>>;

/// A chat's transcript as blocks to show. Taken in as more of it comes (update): only what came since is read, so a
/// long chat streaming in isn't read again whole on every frame.
#[derive(Default, Clone, Debug)]
pub struct ChatHistory {
    /// Publication block -> (tool id for a tool result, metadata). Shared with the visible rows.
    pub publications: Publications,
    sites: crate::side_panel::artifacts::SiteTitles,
    pub blocks: Vec<ChatBlock>,
    pub cost: Option<f64>,
    /// A subagent's own transcript: its lines, marked as a side chain's of its chat, are what's shown.
    agent: bool,
    seen: BTreeSet<String>,
    /// Every call's block, by its id: a result finds its call by it, even one that comes after its turn ended.
    tools: BTreeMap<String, usize>,
    /// Where each record's blocks end (its uuid's): a revert keeping it cuts the chat back to there.
    ends: std::collections::HashMap<String, usize>,
    /// Where the transcript's last record read ends: a record of its this window was never told live, showing nothing,
    /// ends there too, not after the live messages already shown.
    written: Option<usize>,
    /// Your messages' records: each User block's index, the uuid of the user record that put it there (a revert names it).
    user_marks: std::collections::HashMap<usize, String>,
    /// The calls of the turn going on (their blocks), till it ends: what a turn's end, or a stop, ends.
    open: Vec<usize>,
    /// The message streaming in (its content blocks as they come), shown as the last blocks until it's whole.
    stream: Vec<ContentBlock>,
    /// How many of the last blocks are the stream's.
    streamed: usize,
    /// The persisted pages read (by offset, with where each ended), and how many live frames.
    pages: BTreeMap<u64, u64>,
    revision: Option<std::sync::Arc<()>>,
    live: usize,
    /// The chat's own folder, as its messages' rows give it: a repository change there isn't pinned to a folder.
    cwd: Option<String>,
    /// A persisted page's last line, cut where the page ended: read with the next page.
    partial: Vec<u8>,
    /// Something before what's been read of it, or between, hasn't been.
    partway: bool,
    /// How many times it's been read again from the start (the transcript replaced): a list drawn from blocks
    /// is drawn again whole when this changes.
    pub rebuilds: u64,
    /// The model's API being tried again, and which attempt it is: what the line over the box says (chat_line) till the
    /// next thing comes, or the turn's over. Nothing of it is kept in the chat.
    pub retrying: Option<String>,
    /// The turn going on was stopped: its end, an error, is the stop's, not a failure to say.
    stopped: bool,
    /// A prompt's been taken in: a later one, started from outside or not, is never the start prompt.
    prompted: bool,
    /// Messages a window said (`_said`: this one's as it's sent, another's as the host tells it) that the
    /// transcript hasn't yet, by uuid: its copy of one is left out when it comes.
    said: Vec<String>,
    /// A message was said here before the pages that may have its transcript's copy came: what they bring goes before it,
    /// so the chat's read again from the start as they do (needs_rebuild). Kept apart from `said`, which a turn's end
    /// empties whether or not its page has come.
    early: bool,
    /// Where each message said (`_said`) put its User block, by uuid: its transcript's copy, left out, gives that block
    /// its record's uuid (user_marks), so it can be reverted as one taken in from the transcript can (BaudeInternal#698:
    /// a message sent in this window had no ⟳ till the chat was read again).
    said_at: std::collections::HashMap<String, usize>,
    /// Those said before the turn going on began (`answering`): it takes them in, so its end commits them (the host
    /// tells an attached window nothing of the transcript's copy of a message: only a reading of it does). One said
    /// while it goes on waits for the next's.
    in_turn: Vec<String>,
    answering: bool,
    /// How many turns have ended since the window was attached.
    pub ended: usize,
    /// The texts of the messages said here with no uuid their host knows (a Send now's run of several, `_local`) that
    /// the transcript hasn't yet: its copy of one, and its host's word of it, are left out by their text.
    local_said: Vec<(String, Option<usize>)>,
    /// The texts of the messages taken in from the transcript (or its host's word of one), how many of each: a Send now's run said here (`_local`)
    /// that one of them already is, read after it (the chat read again from the start: an attach again, a reconnect,
    /// an older page come), isn't shown a second time at the chat's end. Looked for only among the last 8 blocks, every
    /// run ever sent with Send now came back at the bottom on each (BaudeInternal, 2026-12-17: "a boatload of
    /// duplicated messages").
    taken_texts: std::collections::HashMap<String, usize>,
    /// The live frame being taken was taken before (the chat read again from the start): one said here is looked for
    /// among all the texts taken in (taken_texts), not only the last few blocks.
    replaying: bool,
    /// The blocks the last update changed in place (a call's output come, its turn over): a view that keeps what
    /// it drew of the blocks before draws these again.
    pub touched: BTreeSet<usize>,
    /// The row being taken has had a picture: its next one joins that block (a message's pictures one block; the
    /// next message's its own).
    pictures_open: bool,
    /// Where the chat's compaction last told of is, while it's under way or its summary's still to come: a message sent
    /// meanwhile comes after it.
    compacting: Option<usize>,
}

/// A short-lived snapshot for one refresh. The live slice starts after frames
/// already consumed by this history unless a rebuild needs them again.
pub struct HistoryUpdate {
    transcript: Transcript,
    start: usize,
}

impl ChatHistory {
    /// A quiet line pushed, unless it only repeats the one just before it (a failure each of a program's layers says).
    fn note(&mut self, text: String) {
        if matches!(self.blocks.last(), Some(ChatBlock::Note(n)) if n.text == text) {
            return;
        }
        self.blocks.push(ChatBlock::Note(Note { text, artifact_url: None, git: None, trust: None }));
    }
}

impl ChatHistory {
    /// Queue replies and live frames arrive independently. Match only
    /// the very same ID, never merely a repeated message.
    pub fn shows_turn(&self, id: &str) -> bool {
        !id.is_empty() && self.seen.contains(id) && (self.said_at.contains_key(id) || self.user_marks.values().any(|u| u == id))
    }

    /// Revert buttons belong to committed user rows. Grouping tools changes
    /// row indices but preserves user order, including uncommitted echoes.
    pub fn revert_targets(&self, theirs: &BTreeMap<usize, crate::sender::Sender>, shown: &[std::sync::Arc<ChatBlock>]) -> BTreeMap<usize, String> {
        revert_targets(&self.user_uuids(), theirs, shown.iter().map(|b| b.as_ref()))
    }

    /// Whose the messages shown are, where they aren't mine.
    pub fn theirs(&self, look: &crate::sender::Look, shown: &[std::sync::Arc<ChatBlock>]) -> BTreeMap<usize, crate::sender::Sender> {
        theirs(look, &self.user_uuids(), shown.iter().map(|b| b.as_ref()))
    }

    pub fn has_user_turn(&self, uuid: &str) -> bool {
        self.user_marks.values().any(|id| id == uuid)
    }

    /// Each of the chat's User blocks' record uuid, in order (None: one not kept by one, a message only shown): what a
    /// revert names to take it and all after it back.
    pub fn user_uuids(&self) -> Vec<Option<String>> {
        self.blocks
            .iter()
            .enumerate()
            .filter(|(_, b)| matches!(b, ChatBlock::User(_)))
            .map(|(i, _)| self.user_marks.get(&i).cloned())
            .collect()
    }
}

impl ChatHistory {
    /// The calls of the chat Claude Code could move to the background now (send now's).
    /// A call waiting on a permission (one of `asks`) is left as it is.
    pub fn backgroundable(&self, asks: &[crate::wire::types::Ask]) -> Vec<String> {
        let free = |t: &&ToolCall| t.backgroundable() && crate::tool_view::ask_for(t, asks).is_none();
        let mut ids = Vec::new();
        for block in &self.blocks {
            match block {
                ChatBlock::Tool(t) => ids.extend(std::iter::once(t).filter(free).map(|t| t.id.clone())),
                ChatBlock::Tools(run) => ids.extend(run.calls().filter(free).map(|t| t.id.clone())),
                _ => {}
            }
        }
        ids
    }

    /// The calls whose background task the chat's agent no longer runs, their end never told (it went, or was started
    /// again since).
    pub fn cut_tasks(&self, chat: &crate::wire::types::Session) -> BTreeSet<String> {
        use crate::wire::types::SessionState;
        // (at a turn, one that turn started may not be listed yet: only those before it)
        let turn = matches!(chat.state, Some(SessionState::Working | SessionState::Waiting));
        let before = if turn {
            self.blocks.iter().rposition(|b| matches!(b, ChatBlock::User(_))).unwrap_or(0)
        } else {
            self.blocks.len()
        };
        self.blocks.iter().take(before).filter_map(|block| {
            let ChatBlock::Tool(tool) = block else { return None };
            let task = tool.background.as_ref().filter(|b| !b.over)?;
            (!crate::side_panel::told::runs(&task.task, !tool.is_shell(), chat)).then(|| tool.id.clone())
        }).collect()
    }

    pub fn read(transcript: &Transcript) -> Self {
        let mut history = Self::default();
        history.update(transcript);
        history
    }

    /// One for the transcript held by id: a chat's, or a subagent's (state::agent_transcript).
    pub fn of(id: &str) -> Self {
        Self { agent: crate::state::of_agent(id).is_some(), ..Self::default() }
    }

    /// Whether it's read from past its start: there may be nothing to show of that, all of it reverted.
    pub fn starts_partway(&self) -> bool {
        self.partway
    }

    /// How many blocks lead the stream's (those streaming in, last, may change on the next update).
    pub fn settled(&self) -> usize {
        self.blocks.len() - self.streamed
    }

    fn needs_rebuild(&self, transcript: &Transcript) -> bool {
        // A reconnect can refill the same number of frames between updates.
        let changed = self.revision.as_ref().is_some_and(|old| !std::sync::Arc::ptr_eq(old, &transcript.revision));
        let replaced = changed || self.pages.iter().any(|(offset, next)| {
            transcript
                .chunks
                .get(offset)
                .is_none_or(|chunk| chunk.next != *next)
        }) || transcript.live.len() < self.live;
        let last = self.pages.keys().next_back().copied();
        let earlier = transcript.chunks.keys().any(|offset| {
            !self.pages.contains_key(offset) && last.is_some_and(|last| *offset < last)
        });
        // (a page come after what was said here was drawn, its own copy maybe in it: that was drawn too early, before
        // what came between: a chat left and opened again, grown meanwhile, BaudeInternal#797. Not for one with a revert
        // in it: what it cuts from the chat as drawn would come back, taken in again after it)
        let mut new = transcript.chunks.iter().filter(|(offset, _)| !self.pages.contains_key(offset)).map(|(_, page)| page).peekable();
        let before = self.early && new.peek().is_some()
            && !new.any(|page| String::from_utf8_lossy(&page.bytes).contains("\"rewound\":true"));
        replaced || earlier || before
    }

    /// Whether the transcript has a page not read yet, though what was said live has been: read now, the page's would go
    /// after what came later (a new conversation's first message, which its host says only there, under its answer).
    pub fn page_after_live(&self, transcript: &Transcript) -> bool {
        self.live > 0 && transcript.chunks.keys().any(|offset| !self.pages.contains_key(offset))
    }

    /// Take under the network lock, then apply to this same history after releasing it.
    /// No JSON or images are decoded while taking the snapshot.
    pub fn snapshot(&self, transcript: &Transcript) -> HistoryUpdate {
        let start = if self.needs_rebuild(transcript) { 0 } else { self.live };
        HistoryUpdate {
            transcript: Transcript {
                chunks: transcript.chunks.clone(),
                size: transcript.size,
                live: transcript.live[start..].to_vec(),
                revision: transcript.revision.clone(),
                ..Default::default()
            },
            start,
        }
    }

    /// Cold reads and earlier pages can be decoded independently. Carry only
    /// replay metadata, never clone the displayed blocks.
    pub fn page_reader(&self, update: &HistoryUpdate) -> Option<Self> {
        if update.start != 0 || update.transcript.chunks.is_empty() {
            return None;
        }
        if self.revision.is_none() {
            return Some(Self { agent: self.agent, ..Self::default() });
        }
        // An attach can first deliver an empty transcript, setting revision
        // before any persisted page arrives.
        ((self.pages.is_empty() && self.live == 0) || self.needs_rebuild(&update.transcript)).then(|| Self {
            revision: self.revision.clone(),
            live: self.live,
            pages: self.pages.clone(),
            seen: self.seen.clone(),
            early: self.early,
            agent: self.agent,
            rebuilds: self.rebuilds,
            ..Self::default()
        })
    }

    pub fn current_revision(&self, transcript: &Transcript) -> bool {
        self.revision.as_ref().is_some_and(|r| std::sync::Arc::ptr_eq(r, &transcript.revision))
    }

    /// Apply immediately, with no intervening edits to this history. A suffix
    /// cannot be applied after its reader has reset or already advanced.
    pub fn apply_snapshot(&mut self, update: HistoryUpdate) -> bool {
        if update.start > 0 && (self.live != update.start || self.revision.as_ref()
            .is_none_or(|old| !std::sync::Arc::ptr_eq(old, &update.transcript.revision)))
        {
            return false;
        }
        self.update_from(&update.transcript, update.start)
    }

    /// Takes in what came since it was last updated: false if nothing did. Read again from the start when the
    /// transcript was replaced or an earlier page came.
    pub fn update(&mut self, transcript: &Transcript) -> bool {
        self.update_from(transcript, 0)
    }

    fn update_from(&mut self, transcript: &Transcript, start: usize) -> bool {
        self.touched.clear();
        let cold = self.revision.is_none();
        let rebuild = start == 0 && self.needs_rebuild(transcript);
        let live_end = start + transcript.live.len();
        // A fresh Send now can occupy a discarded frame's old slot. Only replay
        // local sends whose UUIDs were actually seen before this rebuild.
        let mut previously_seen = BTreeSet::new();
        if rebuild {
            previously_seen = std::mem::take(&mut self.seen);
            *self = Self {
                rebuilds: self.rebuilds + 1,
                agent: self.agent,
                ..Self::default()
            };
        }
        self.revision = Some(transcript.revision.clone());
        let pages: Vec<_> = transcript
            .chunks
            .values()
            .filter(|chunk| !self.pages.contains_key(&chunk.offset))
            .collect();
        if pages.is_empty() && live_end == self.live {
            return rebuild;
        }
        let prior = std::sync::Arc::downgrade(&self.publications);
        let streamed = std::mem::take(&mut self.streamed);
        self.blocks.truncate(self.blocks.len() - streamed);
        for chunk in pages {
            // (read from past the transcript's start (its tail first): its first prompt not among these, so none of them
            // is its start prompt; read again from the start once the first page comes)
            if self.pages.is_empty() && chunk.offset > 0 {
                self.prompted = true;
            }
            self.partway |= chunk.offset > self.pages.values().next_back().copied().unwrap_or(0);
            // (a page that doesn't follow the last one read: what was cut at its end is dropped)
            if self.pages.values().next_back() != Some(&chunk.offset) {
                self.partial.clear();
            }
            let mut bytes = std::mem::take(&mut self.partial);
            bytes.extend_from_slice(&chunk.bytes);
            // (the last line, with no newline after it yet: kept to read with the next page, unless the page ends the
            // transcript and it's whole)
            let mut lines: Vec<&[u8]> = bytes.split(|byte| *byte == b'\n').collect();
            let mut rest = lines.pop().filter(|line| !line.is_empty());
            if chunk.next >= transcript.size
                && rest.is_some_and(|line| serde_json::from_slice::<TranscriptRow>(line).is_ok())
            {
                lines.extend(rest.take());
            }
            let rest = rest.map(<[u8]>::to_vec).unwrap_or_default();
            for line in lines {
                if let Ok(mut row) = serde_json::from_slice::<TranscriptRow>(line) {
                    if self.agent {
                        (row.is_sidechain, row.parent_tool_use_id) = (None, None);
                    }
                    self.take(row, false);
                }
            }
            self.partial = rest;
            self.pages.insert(chunk.offset, chunk.next);
        }
        // (said here before where what's been read starts: the transcript's copy is in the pages before that)
        let from = transcript.held_from();
        for raw in transcript.live.iter().skip(self.live - start).filter(|raw| !raw.before(from)) {
            if let Some(row) = raw.read::<TranscriptRow>() {
                self.replaying = row.local == Some(true)
                    && (cold || row.uuid.as_ref().is_some_and(|id| previously_seen.contains(id)));
                self.take(row, true);
            }
        }
        self.replaying = false;
        self.live = live_end;
        let before = self.blocks.len();
        for block in self.stream.clone() {
            self.block(&block, false);
        }
        self.streamed = self.blocks.len() - before;
        if !cold && !rebuild && !prior.ptr_eq(&std::sync::Arc::downgrade(&self.publications)) {
            // A newly published title can change the height of an earlier reply.
            for (i, block) in self.blocks.iter().enumerate() {
                if matches!(block, ChatBlock::Reply(text) if crate::side_panel::artifacts::may_link(text)) {
                    self.touched.insert(i);
                }
            }
        }
        true
    }

    /// One of Claude Code's own events (a system row of a subtype not drawn otherwise) said as a note, once
    /// (claude_events): the repository changing (vcs_state_changed) with where to see it on the Git page; background
    /// agents stopped, the disk full, a warning's or an error's own words; nothing for the rest. True if it was one.
    fn event_note(&mut self, row: &TranscriptRow, live: bool) -> bool {
        if row.kind != "system" {
            return false;
        }
        let Some(event) = row.subtype.as_deref() else { return false };
        if row.uuid.as_deref().is_some_and(|id| !self.seen.insert(id.to_owned())) {
            return true;
        }
        // (Claude Code retrying the model's API: said over the box while it lasts; a subagent's its own to wait out)
        if event == "api_retry" {
            let what = match row.error_status {
                Some(status) => say("chat_banner.api_status", &[("status", (status as i64).into())]),
                None => say("chat_banner.api_silent", &[]),
            };
            let text = match (row.attempt, row.max_retries) {
                (Some(attempt), Some(max)) => say(
                    "chat_banner.retrying_attempt",
                    &[("what", what.as_str().into()), ("attempt", (attempt as i64).into()), ("max", (max as i64).into())],
                ),
                _ => say("chat_banner.retrying", &[("what", what.as_str().into())]),
            };
            self.retrying = Some(text).filter(|_| live);
            return true;
        }
        if event == "task_notification" {
            self.task_ended(&TaskNotification {
                status: row.status.clone().flatten().unwrap_or_default(),
                summary: row.summary.clone().unwrap_or_default(),
                task_id: row.task_id.clone().unwrap_or_default(),
                tool_use_id: row.tool_use_id.clone().unwrap_or_default(),
                output_file: row.output_file.clone().unwrap_or_default(),
                ..TaskNotification::default()
            });
            return true;
        }
        if event == "vcs_state_changed" {
            let branch = row.branch.clone().unwrap_or_default();
            let text = say(
                "claude_events.repository",
                &[("kind", row.vcs_kind.clone().unwrap_or_default().as_str().into()), ("branch", branch.as_str().into())],
            );
            // (the folder it was in, if not the chat's: chatwindow's repository_changed)
            let folder = row.cwd.as_deref().map(|c| c.trim_end_matches('/')).filter(|c| !c.is_empty() && self.cwd.as_deref() != Some(c)).map(str::to_owned);
            self.blocks.push(ChatBlock::Note(Note { text, artifact_url: None, git: Some(GitAt { branch, folder }), trust: None }));
            return true;
        }
        let words = row.content.clone().or_else(|| row.text.clone()).filter(|t| !t.trim().is_empty()).unwrap_or_default();
        let text = say(
            "claude_events.said",
            &[
                ("event", event.into()),
                ("level", row.level.clone().unwrap_or_default().as_str().into()),
                ("text", words.as_str().into()),
            ],
        );
        if !text.trim().is_empty() {
            self.blocks.push(ChatBlock::Note(Note { text, artifact_url: None, git: None, trust: None }));
        }
        true
    }

    /// One transcript row taken in; live: one the chat sent since it was attached (a persisted page's rows are
    /// older than what's streaming in, so they don't end it).
    /// A row of a compaction's (transcripts' compact_boundary and isCompactSummary), taken
    /// into its mark: true if it was one.
    fn compaction(&mut self, row: &TranscriptRow, live: bool) -> bool {
        let system = row.kind == "system";
        match row.subtype.as_deref() {
            Some("compact_boundary") if system => {
                if row.uuid.as_deref().is_some_and(|id| !self.seen.insert(id.to_owned())) {
                    // (read from the transcript before the word that it had begun came: that's over too. One read there
                    // after it was told live says nothing of a mark since)
                    if live && let Some(at) = self.compacting && self.running_mark().is_some() {
                        if at + 1 == self.blocks.len() {
                            self.blocks.pop();
                            self.touched.remove(&at);
                        } else {
                            // (with no line and no summary: nothing's drawn)
                            self.blocks[at] = ChatBlock::Compaction(Compaction { state: CompactState::Unmarked, ..Compaction::default() });
                            self.touched.insert(at);
                        }
                        self.compacting = None;
                    }
                    return true;
                }
                let made = Compaction { meta: row.compact_metadata.clone().unwrap_or_default(), ..Compaction::default() };
                match self.running_mark() {
                    Some(c) => *c = made,
                    None => self.mark_compaction(made),
                }
                return true;
            }
            Some("status") if system => {
                match &row.status {
                    Some(Some(status)) if status == "compacting" => {
                        let state = CompactState::Running(row.compact_output_chars);
                        match self.running_mark() {
                            Some(c) => c.state = state,
                            None => self.mark_compaction(Compaction { state, ..Compaction::default() }),
                        }
                    }
                    Some(None) if row.permission_mode.is_none() => {
                        let state = match row.compact_result.as_deref() {
                            Some("failed") => Some(CompactState::Failed(row.compact_error.clone())),
                            Some("success") => None,
                            _ => Some(CompactState::Unfinished),
                        };
                        if let (Some(state), Some(c)) = (state, self.running_mark()) {
                            c.state = state;
                        }
                    }
                    _ => {}
                }
                return true;
            }
            _ => {}
        }
        let summary = row.kind == "user"
            && (row.is_compact_summary == Some(true) || (row.is_synthetic == Some(true) && row.is_replay != Some(true)));
        if !summary {
            return false;
        }
        let text = match row.message.as_ref().and_then(|m| m.content.as_ref()) {
            Some(RowContent::Text(text)) => text.clone(),
            // (streamed as a string for /compact, as blocks for one claude did itself, mid-turn. Other synthetic rows,
            // a skill's text, come as blocks too)
            Some(RowContent::Blocks(blocks)) => {
                let text = blocks.iter().filter_map(|b| b.text.as_deref()).collect::<Vec<_>>().join("\n\n");
                if row.is_compact_summary != Some(true) && !text.starts_with(SUMMARY_OPENS) && (text.trim().is_empty() || !self.awaits_summary()) {
                    return false;
                }
                text
            }
            None => return false,
        };
        if row.uuid.as_deref().is_some_and(|id| !self.seen.insert(id.to_owned())) {
            return true;
        }
        let (text, tools) = summary_tools(&text);
        // (under the mark it follows; one drawn before its mark, alone: LoneSummary)
        // (the mark its boundary made, or the one just before it)
        let at = self.compacting.take().or(self.blocks.len().checked_sub(1));
        match at.and_then(|at| self.mark_at(at)).filter(|c| c.summary.is_none()) {
            Some(c) => {
                c.summary = Some(text);
                c.tools = tools;
            }
            None => self.blocks.push(ChatBlock::Compaction(Compaction { state: CompactState::Unmarked, summary: Some(text), tools, ..Compaction::default() })),
        }
        true
    }

    /// The compaction's mark there, to be changed in place: drawn again by a view that keeps the rest.
    fn mark_at(&mut self, at: usize) -> Option<&mut Compaction> {
        let Some(ChatBlock::Compaction(c)) = self.blocks.get_mut(at) else { return None };
        self.touched.insert(at);
        Some(c)
    }

    /// Whether the last compaction is done and its summary hasn't come.
    fn awaits_summary(&self) -> bool {
        let mark = self.compacting.and_then(|at| self.blocks.get(at));
        matches!(mark, Some(ChatBlock::Compaction(c)) if c.state == CompactState::Done && c.summary.is_none())
    }

    /// The mark of a compaction still under way.
    fn running_mark(&mut self) -> Option<&mut Compaction> {
        self.mark_at(self.compacting?).filter(|c| matches!(c.state, CompactState::Running(_)))
    }

    fn mark_compaction(&mut self, compaction: Compaction) {
        self.compacting = Some(self.blocks.len());
        self.blocks.push(ChatBlock::Compaction(compaction));
    }

    fn mark_turn(&mut self, at: usize, uuid: &str) {
        if !uuid.is_empty() && matches!(self.blocks.get(at), Some(ChatBlock::User(_))) {
            self.user_marks.entry(at).or_insert_with(|| uuid.to_owned());
            self.ends.entry(uuid.to_owned()).or_insert(at + 1);
            self.touched.insert(at);
        }
    }

    /// A queued_command is itself the committed turn. Its source UUID
    /// identifies the same row as the earlier live echo.
    fn commit_echo(&mut self, uuid: &str) -> bool {
        if uuid.is_empty() { return false; }
        let pending = self.said.iter().position(|u| u == uuid);
        if let Some(at) = pending {
            self.said.remove(at);
        }
        if let Some(block) = self.said_at.remove(uuid) {
            self.mark_turn(block, uuid);
            return true;
        }
        pending.is_some()
    }

    /// A message sent while a turn ran (an attachment, queued_command): drawn as what was said, once (its echo, shown
    /// as it was sent, is it); not one of Claude Code's own, a command's, or a task's ending.
    fn queued(&mut self, row: &TranscriptRow) {
        let Some(a) = row.attachment.as_ref().filter(|a| a.kind == "queued_command") else { return };
        if !a.sent() {
            // (a task that ended mid-turn: its call says so)
            if let Some(RowContent::Text(text)) = &a.prompt
                && let Some(told) = task_notification(text)
            {
                self.task_ended(&told);
            }
            return;
        }
        let uuid = a.source_uuid.clone().filter(|u| !u.is_empty()).or_else(|| row.uuid.clone()).unwrap_or_default();
        if self.commit_echo(&uuid) {
            return;
        }
        if !uuid.is_empty() && !self.seen.insert(uuid.clone()) {
            return;
        }
        if let Some(text) = match &a.prompt {
            Some(RowContent::Text(text)) => Some(text.clone()),
            Some(RowContent::Blocks(blocks)) => Some(blocks.iter().filter_map(|b| b.text.clone()).collect::<Vec<_>>().join("\n")),
            None => None,
        } {
            if let Some(at) = self.local_copy(&text) {
                if let Some(at) = at.filter(|_| !uuid.is_empty()) {
                    self.mark_turn(at, &uuid);
                }
                return;
            }
            self.taken(&text);
        }
        // (another agent's message to this one (a subagent's hand-back, a peer's): folded, quiet, what it said inside)
        let prompt_text = match &a.prompt {
            Some(RowContent::Text(text)) => Some(text.clone()),
            Some(RowContent::Blocks(blocks)) => Some(blocks.iter().filter_map(|b| b.text.clone()).collect::<Vec<_>>().join("\n")),
            None => None,
        };
        if a.origin.as_ref().and_then(|o| o.kind.as_deref()) == Some("peer")
            && let Some(text) = prompt_text.as_deref().map(str::trim).filter(|t| t.starts_with("<agent-message"))
        {
            let from = tag_attr(text, "from").unwrap_or_default();
            let inner = text
                .find('>')
                .map(|i| &text[i + 1..])
                .map(|t| t.rsplit_once("</agent-message>").map_or(t, |(body, _)| body))
                .unwrap_or(text)
                .trim();
            self.blocks.push(ChatBlock::Fold {
                title: say("chat_notes.agent_message", &[("from", from.as_str().into())]),
                text: unescape(inner),
            });
            return;
        }
        let start = self.blocks.len();
        match &a.prompt {
            Some(RowContent::Text(text)) => self.blocks.extend(said(text)),
            Some(RowContent::Blocks(blocks)) => {
                self.pictures_open = false;
                for block in blocks {
                    self.block(block, true);
                }
            }
            None => {}
        }
        if !uuid.is_empty()
            && let Some(at) = (start..self.blocks.len()).find(|&at| matches!(self.blocks[at], ChatBlock::User(_)))
        {
            self.mark_turn(at, &uuid);
        }
    }

    /// Whether text is a copy of a message said here with no uuid its host knows (local_said): let go of, as it's come;
    /// Some(the block it put, if it put one).
    /// A message's text taken in from the transcript (taken_texts).
    fn taken(&mut self, text: &str) {
        let text = text.trim();
        if !text.is_empty() {
            *self.taken_texts.entry(text.to_owned()).or_default() += 1;
        }
    }

    fn local_copy(&mut self, text: &str) -> Option<Option<usize>> {
        let at = self.local_said.iter().position(|(t, _)| t == text.trim())?;
        Some(self.local_said.remove(at).1)
    }

    /// A record taken in, where its blocks end kept; a revert's mark, the chat cut back to what it keeps.
    fn take(&mut self, row: TranscriptRow, live: bool) {
        if row.kind == "last-prompt" && row.rewound == Some(true) {
            return self.rewind(row.leaf_uuid.as_deref());
        }
        // (no record of the chat's: what a message is reverted to is never a note)
        if row.kind == "_note" {
            if let Some(text) = row.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                self.note(text.to_owned());
            }
            return;
        }
        if live && self.retrying.is_some() && row.parent_tool_use_id.is_none()
            && matches!(row.kind.as_str(), "stream_event" | "assistant" | "user" | "result" | "_said")
        {
            self.retrying = None;
        }
        let id = row.uuid.clone();
        let (before, user) = (self.blocks.len(), row.kind == "user");
        let sent = matches!(row.kind.as_str(), "_said" | "attachment");
        self.take_row(row, live);
        // Local sends and queued commands bypass regular prompt handling.
        // Only a new message starts another turn, never its duplicate echo.
        if sent && self.stopped && self.blocks.iter().skip(before)
            .any(|b| matches!(b, ChatBlock::User(_) | ChatBlock::Pictures(_)))
        {
            self.stopped = false;
        }
        // (the user record's own blocks: theirs, by index, what a revert of one names)
        if user && let Some(id) = &id {
            for at in before..self.blocks.len() {
                if matches!(self.blocks[at], ChatBlock::User(_)) {
                    self.user_marks.entry(at).or_insert_with(|| id.clone());
                }
            }
        }
        // (where it was first taken: a copy of it later (a message shown as sent, then its transcript's) doesn't move it
        // past what came between)
        let end = self.blocks.len();
        let shows = end != before;
        if let Some(id) = id {
            let end = if live || shows { end } else { self.written.unwrap_or(end) };
            let end = *self.ends.entry(id).or_insert(end);
            if !live {
                self.written = Some(end);
            }
        } else if !live && shows {
            self.written = Some(end);
        }
    }

    /// A revert (claude's rewind_conversation): what came after the last record it keeps
    /// (kept; none: nothing kept) gone from the chat, the transcript only ever appended to; drawn again whole.
    fn rewind(&mut self, kept: Option<&str>) {
        let to = match kept {
            Some(id) => match self.ends.get(id) {
                Some(&end) => end,
                // (it's in what's before, not read yet: all that has been is after it)
                None if self.partway => 0,
                // (one this chat never read: nothing to cut against)
                None => return,
            },
            None => 0,
        };
        if to >= self.blocks.len() {
            return;
        }
        self.blocks.truncate(to);
        std::sync::Arc::make_mut(&mut self.publications).retain(|at, _| *at < to);
        self.prompted = self.blocks.iter().any(|b| matches!(b, ChatBlock::User(_) | ChatBlock::StartPrompt { .. }));
        self.tools.retain(|_, at| *at < to);
        self.open.retain(|&at| at < to);
        self.ends.retain(|_, end| *end <= to);
        self.written = self.written.map(|end| end.min(to));
        self.user_marks.retain(|at, _| *at < to);
        self.said_at.retain(|_, at| *at < to);
        self.local_said.retain(|(_, at)| at.is_none_or(|at| at < to));
        self.touched.retain(|&at| at < to);
        self.compacting = self.compacting.filter(|&at| at < to);
        // (a stop it dropped isn't the turn's going on)
        self.stopped = false;
        self.rebuilds += 1;
    }

    fn take_row(&mut self, row: TranscriptRow, live: bool) {
        self.pictures_open = false;
        // (what the agent's program wrote to stderr, its host passing it on: a quiet line)
        // (Claude Code's own said as its stderr; another program's, and the host's own notes, as they are)
        if row.kind == "_stderr" {
            if let Some(text) = row.text.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
                // (Claude ignoring the folder's rules as it isn't trusted: said plainly, Trust This Folder beside it,
                // not a line telling you to edit JSON)
                if row.claude == Some(true)
                    && let Some((folder, config, n)) = untrusted(text)
                {
                    let said = say("chat_notes.untrusted", &[("folder", folder.as_str().into()), ("n", (n as i64).into())]);
                    self.blocks.push(ChatBlock::Note(Note { text: said, artifact_url: None, git: None, trust: Some(TrustAsk { folder, config }) }));
                    return;
                }
                let text = if row.claude == Some(true) { say("chat_notes.stderr", &[("text", text.into())]) } else { plain_note(text) };
                self.note(text);
            }
            return;
        }
        // (a subagent's rows, in a folder of its own, aren't the chat's)
        if matches!(row.kind.as_str(), "user" | "assistant")
            && row.is_sidechain != Some(true)
            && row.parent_tool_use_id.is_none()
            && let Some(cwd) = row.cwd.as_deref().filter(|c| !c.is_empty())
        {
            self.cwd = Some(cwd.trim_end_matches('/').to_owned());
        }
        if row.kind == "_said" {
            let (text, pictures) = match row.message.and_then(|m| m.content) {
                Some(RowContent::Text(text)) => (text, Vec::new()),
                Some(RowContent::Blocks(blocks)) => (
                    blocks.iter().filter_map(|b| b.text.as_deref()).collect::<Vec<_>>().join("\n"),
                    blocks.into_iter().filter(|b| b.kind == "image").collect(),
                ),
                None => (String::new(), Vec::new()),
            };
            let uuid = row.uuid.unwrap_or_default();
            if text.trim().is_empty() && pictures.is_empty() || !self.seen.insert(uuid.clone()) {
                return;
            }
            self.early = true;
            // (a Send now's run of several, said here: left out if its host's word of it came first; its copies known
            // by text from now on. Its host's word of one said here that way: left out)
            if row.local == Some(true) {
                // (read again: its transcript's copy, or its host's word, may be anywhere before it; said just now: its
                // host's word only just come)
                let shown = if self.replaying {
                    match self.taken_texts.get_mut(text.trim()) {
                        Some(n) if *n > 0 => {
                            *n -= 1;
                            true
                        }
                        _ => false,
                    }
                } else {
                    self.blocks.iter().rev().take(8).any(|b| matches!(b, ChatBlock::User(t) if t.trim() == text.trim()))
                };
                if !shown {
                    self.local_said.push((text.trim().to_owned(), Some(self.blocks.len())));
                    self.blocks.push(ChatBlock::User(text));
                }
                return;
            }
            if let Some(at) = self.local_copy(&text) {
                if let Some(at) = at {
                    self.said_at.insert(uuid, at);
                }
                return;
            }
            self.said.push(uuid.clone());
            if !self.answering {
                self.in_turn.push(uuid.clone());
            }
            // (said here: the chat's first prompt is this one, not one that comes later)
            self.prompted = true;
            // (its pictures with it: the transcript's copy, left out as it comes, won't bring them; a block of their own,
            // not joined to the last message's)
            self.pictures_open = false;
            for picture in &pictures {
                self.block(picture, true);
            }
            if !text.trim().is_empty() {
                // (its host's word of a Send now's run, said here too: that one left out by this text)
                self.taken(&text);
                self.said_at.insert(uuid, self.blocks.len());
                self.blocks.push(ChatBlock::User(text));
            }
            return;
        }
        if live && row.parent_tool_use_id.is_none() && matches!(row.kind.as_str(), "stream_event" | "assistant") {
            self.answering = true;
        }
        if row.kind == "stream_event" {
            if let Some(event) = row.event {
                stream(&mut self.stream, event);
            }
            return;
        }
        if row.is_sidechain == Some(true) || row.parent_tool_use_id.is_some() || row.is_meta == Some(true) || row.turn_companion == Some(true) {
            return;
        }
        if self.compaction(&row, live) {
            return;
        }
        // (it went on with no summary said: what comes later isn't one)
        if row.kind == "assistant" && self.awaits_summary() {
            self.compacting = None;
        }
        if self.event_note(&row, live) {
            return;
        }
        if row.kind == "attachment" {
            self.queued(&row);
            return;
        }
        let id = row
            .uuid
            .as_deref()
            .or_else(|| row.message.as_ref().and_then(|m| m.id.as_deref()));
        if row.kind == "user" && row.uuid.as_deref().is_some_and(|id| self.commit_echo(id)) {
            return;
        }
        // (the transcript's copy of a Send now's run said here: by its text, its uuid the host's own)
        if row.kind == "user"
            && !self.local_said.is_empty()
            && let Some(text) = match row.message.as_ref().and_then(|m| m.content.as_ref()) {
                Some(RowContent::Text(text)) => Some(text.clone()),
                Some(RowContent::Blocks(blocks)) => Some(blocks.iter().filter_map(|b| b.text.clone()).collect::<Vec<_>>().join("\n")),
                None => None,
            }
            && let Some(block) = self.local_copy(&text)
        {
            if let Some(id) = row.uuid.as_deref() {
                self.seen.insert(id.to_owned());
                if let Some(block) = block.filter(|&b| matches!(self.blocks.get(b), Some(ChatBlock::User(_)))) {
                    self.user_marks.entry(block).or_insert_with(|| id.to_owned());
                }
            }
            return;
        }
        if id.is_some_and(|id| !self.seen.insert(id.to_owned())) {
            return;
        }
        if row.kind == "user"
            && let Some(text) = match row.message.as_ref().and_then(|m| m.content.as_ref()) {
                Some(RowContent::Text(text)) => Some(text.clone()),
                Some(RowContent::Blocks(blocks)) => Some(blocks.iter().filter_map(|b| b.text.clone()).collect::<Vec<_>>().join("\n")),
                None => None,
            }
        {
            self.taken(&text);
        }
        if let Some(cost) = row.total_cost_usd {
            self.cost = Some(cost);
        }
        if row.kind == "frame-link" {
            use crate::side_panel::artifacts::{Artifact, address};
            if let Some(url) = row.frame_url.as_deref().and_then(address).map(str::to_owned) {
                let info = Artifact { url: url.clone(), title: row.title, ..Default::default() };
                let text = say("artifacts.published", &[("title", info.title().into())]);
                std::sync::Arc::make_mut(&mut self.publications).insert(self.blocks.len(), (None, info));
                self.blocks.push(ChatBlock::Note(Note { text, artifact_url: Some(url), git: None, trust: None }));
            }
            return;
        }
        let role = row.kind.as_str();
        // (a turn's end, or the user's next message: its calls still without output aren't running any more)
        let prompt = role == "user"
            && row
                .message
                .as_ref()
                .and_then(|m| m.content.as_ref())
                .is_some_and(|c| {
                    // (what you typed, or the mark of a stopped turn: not a note or reminder put in mid-turn, which
                    // would end calls still running and lose their output)
                    let typed = |text: &str| stopped_mark(text) || matches!(said(text), Some(ChatBlock::User(_)));
                    match c {
                        RowContent::Text(text) => typed(text),
                        RowContent::Blocks(blocks) => {
                            blocks.iter().any(|b| b.kind == "text" && b.text.as_deref().is_some_and(typed))
                        }
                    }
                });
        // (calls still running as this comes: a stop's ends them, and they say it, not a note)
        // (a stop: the calls still running as it comes it ends, and they say so, not a note; looked at only for one)
        let stop = role == "user"
            && row.message.as_ref().and_then(|m| m.content.as_ref()).is_some_and(|c| match c {
                RowContent::Text(text) => stopped_mark(text),
                RowContent::Blocks(blocks) => blocks.iter().any(|b| b.kind == "text" && b.text.as_deref().is_some_and(stopped_mark)),
            });
        // A single cancellation can arrive as an API abort, one or more
        // user markers, and a failed result. Keep it until the turn ends.
        let stopped = self.stopped;
        let mut show_stop = stop && !stopped && !self.has_unanswered_call();
        if stop {
            self.stopped = true;
        } else if role == "result" || prompt {
            self.stopped = false;
        }
        if role == "result" || prompt {
            self.end_open(stop);
        }
        if role == "result" {
            // (stopped, or its agent gone, before it was done)
            if let Some(c) = self.running_mark() {
                c.state = CompactState::Unfinished;
            }
            self.ended += 1;
            self.answering = false;
            for uuid in std::mem::take(&mut self.in_turn) {
                self.commit_echo(&uuid);
            }
            self.in_turn = self.said.clone();
        }
        // (a turn that failed, not stopped: why, in a quiet line, unless it only repeats the reply it ended on)
        if role == "result"
            && row.is_error == Some(true)
            && !stopped
            && row.subtype.as_deref() != Some("error_during_execution")
        {
            let why = row.result.clone().filter(|r| !r.trim().is_empty()).or_else(|| row.subtype.clone()).unwrap_or_default();
            let said = why.trim().trim_start_matches('⚠').trim();
            let repeats = match self.blocks.last() {
                Some(ChatBlock::Reply(reply)) => reply.trim() == said,
                // (the API's failure already said in its red line)
                Some(ChatBlock::ApiError(_) | ChatBlock::Interrupted) => true,
                _ => false,
            };
            if !why.is_empty() && !repeats {
                // (one Codex says in words already (its thread taken): that, not the turn's raw error once more)
                let text = if thread_busy(&why) { say("chat_notes.codex_thread_busy", &[]) } else { say("chat_notes.turn_error", &[("why", why.as_str().into())]) };
                self.note(text);
            }
        }
        if !matches!(role, "assistant" | "user") {
            return;
        }
        if role == "assistant" && live {
            self.stream.clear();
        }
        let user = role == "user";
        // (the API's failure said in a reply's place: one red line, not a reply)
        if role == "assistant" && row.is_api_error == Some(true) {
            let text = match row.message.and_then(|m| m.content) {
                Some(RowContent::Text(text)) => text,
                Some(RowContent::Blocks(blocks)) => blocks.iter().filter_map(|b| b.text.clone()).collect::<Vec<_>>().join("\n"),
                None => String::new(),
            };
            // (a turn ended only by its stop, "API Error: Request was aborted.", is a stop, not an error: P97-2)
            if text.contains("Request was aborted") {
                if !self.stopped && !self.has_unanswered_call() {
                    self.blocks.push(ChatBlock::Interrupted);
                }
                self.stopped = true;
                self.end_open(true);
            } else if !text.trim().is_empty() {
                self.blocks.push(ChatBlock::ApiError(text));
            }
            return;
        }
        // (the chat's first prompt, started from outside: its start prompt, once)
        // (another session's, a schedule's, the host's own: not typed in a head, which claude marks "human" or, through
        // Baude's stream-json, "sdk")
        let outside = user && !self.prompted && matches!(row.turn_origin.as_deref(), Some("peer" | "scheduled" | "host_synthetic" | "system"));
        let before = self.blocks.len();
        if let Some(content) = row.message.and_then(|m| m.content) {
            match content {
                RowContent::Text(text) if user && stopped_mark(&text) => {
                    if show_stop {
                        self.blocks.push(ChatBlock::Interrupted);
                    }
                }
                RowContent::Text(text) if user => self.said_or_ended(&text),
                RowContent::Text(text) if !text.is_empty() => self.blocks.push(ChatBlock::Reply(text)),
                RowContent::Blocks(blocks) => {
                    for block in &blocks {
                        if user && block.kind == "text" && block.text.as_deref().is_some_and(stopped_mark) {
                            if show_stop {
                                self.blocks.push(ChatBlock::Interrupted);
                                show_stop = false;
                            }
                            continue;
                        }
                        self.block(block, user);
                    }
                }
                _ => {}
            }
        }
        if user && self.blocks[before..].iter().any(|b| matches!(b, ChatBlock::User(_))) {
            if outside {
                // (one its host says another sent (a Bot, a chat): drawn as theirs, who it's from on top)
                let ours = |b: &ChatBlock| matches!(b, ChatBlock::User(t) if crate::sender::said_by(t).is_none());
                if self.blocks[before..].iter().any(ours) {
                    let (mut texts, mut images, mut rest) = (Vec::new(), Vec::new(), Vec::new());
                    for b in self.blocks.drain(before..) {
                        match b {
                            ChatBlock::Pictures(sent) => images.extend(sent),
                            b if ours(&b) => {
                                if let ChatBlock::User(text) = b {
                                    texts.push(text);
                                }
                            }
                            b => rest.push(b),
                        }
                    }
                    self.blocks.push(ChatBlock::StartPrompt { text: texts.join("\n\n"), images });
                    self.blocks.append(&mut rest);
                }
            }
            self.prompted = true;
        }
    }

    pub fn has_unanswered_call(&self) -> bool {
        self.open.iter().any(|&i| matches!(self.blocks.get(i), Some(ChatBlock::Tool(t)) if t.output.is_none()))
    }

    /// The turn's calls still without output ended (stopped: by a stop, so interrupted, not just left unanswered).
    fn end_open(&mut self, stopped: bool) {
        for index in std::mem::take(&mut self.open) {
            if let Some(ChatBlock::Tool(tool)) = self.blocks.get_mut(index)
                && tool.output.is_none()
            {
                tool.ended = true;
                tool.interrupted |= stopped;
                self.touched.insert(index);
            }
        }
    }

    /// What a message of yours is drawn as; a background task's ending, on its call's card instead while the chat has
    /// it.
    fn said_or_ended(&mut self, text: &str) {
        if !task_notification(text).is_some_and(|told| self.task_ended(&told)) {
            self.blocks.extend(said(text));
        }
    }

    /// A background task's ending put on its call: what it came to in place of the result that said it had started.
    /// False if its call isn't in the chat.
    fn task_ended(&mut self, told: &TaskNotification) -> bool {
        let Some(&index) = self.tools.get(&told.tool_use_id).filter(|_| !told.tool_use_id.is_empty()) else { return false };
        let Some(ChatBlock::Tool(tool)) = self.blocks.get_mut(index) else { return false };
        // (told twice, as it happens and by the transcript: the one with what it came to wins)
        let came_to = Some(&told.result).filter(|r| !r.is_empty()).unwrap_or(&told.summary);
        let began = tool.background.take();
        let first = began.as_ref().is_none_or(|b| !b.over);
        if !came_to.is_empty() && (first || !told.result.is_empty()) {
            tool.output = Some(unescape(came_to));
        }
        tool.failed = !matches!(told.status.as_str(), "" | "completed");
        tool.background = Some(Background {
            task: told.task_id.clone(),
            output_file: Some(told.output_file.clone())
                .filter(|f| !f.is_empty())
                .or_else(|| began.and_then(|b| b.output_file))
                .filter(|_| tool.is_shell()),
            over: true,
        });
        self.touched.insert(index);
        true
    }

    fn block(&mut self, block: &ContentBlock, user: bool) {
        match block.kind.as_str() {
            "text" => {
                match block.text.as_deref().filter(|t| !t.is_empty()) {
                    Some(text) if user => self.said_or_ended(text),
                    Some(text) => self.blocks.push(ChatBlock::Reply(text.into())),
                    None => {}
                }
            }
            "thinking" if !user => {
                if let Some(text) = block.thinking.as_deref().filter(|t| !t.is_empty()) {
                    self.blocks.push(ChatBlock::Thinking(text.into()));
                }
            }
            "tool_use" if !user => {
                let id = block.id.as_deref().unwrap_or_default();
                let name = block
                    .name
                    .as_deref()
                    .filter(|n| !n.is_empty())
                    .unwrap_or("Tool");
                self.sites.called(name, &block.input);
                self.tools.insert(id.to_owned(), self.blocks.len());
                self.open.push(self.blocks.len());
                self.blocks
                    .push(ChatBlock::Tool(ToolCall::new(id, name, &block.input)));
            }
            "image" if user => {
                use base64::Engine;
                let Some(source) = block.source.as_ref().filter(|s| s.kind == "base64" && s.media_type.starts_with("image/")) else {
                    return;
                };
                let Ok(data) = base64::engine::general_purpose::STANDARD.decode(source.data.as_bytes()) else { return };
                let image = ToolImage { media_type: source.media_type.clone(), data: crate::encoded::Encoded::away(data) };
                // (a message's pictures one block, however many; another message's its own)
                match self.blocks.last_mut() {
                    Some(ChatBlock::Pictures(pictures)) if self.pictures_open => pictures.push(image),
                    _ => self.blocks.push(ChatBlock::Pictures(vec![image])),
                }
                self.pictures_open = true;
            }
            "tool_result" if user => {
                if let Some(index) = block
                    .tool_use_id
                    .as_deref()
                    .and_then(|id| self.tools.get(id))
                    && let Some(ChatBlock::Tool(tool)) = self.blocks.get_mut(*index)
                    // (a task over before its call's result said it had started: the ending stays)
                    && tool.background.as_ref().is_none_or(|b| !b.over)
                {
                    tool.output = Some(content_text(block.content.as_ref()));
                    tool.images = content_images(block.content.as_ref());
                    tool.failed = block.is_error == Some(true);
                    tool.background = tool.output.as_deref().filter(|_| !tool.failed).and_then(started).map(|(task, output_file)| Background { task, output_file, over: false });
                    if !tool.failed
                        && let Some(info) = crate::side_panel::artifacts::Artifacts::publication(
                            &tool.name, &tool.input, tool.output.as_deref().unwrap_or_default(), false, &self.sites,
                        )
                    {
                        std::sync::Arc::make_mut(&mut self.publications).insert(*index, (Some(tool.id.clone()), info));
                    }
                    self.touched.insert(*index);
                }
            }
            _ => {}
        }
    }
}

fn content_text(content: Option<&ToolResultContent>) -> String {
    match content {
        Some(ToolResultContent::Text(text)) => text.clone(),
        Some(ToolResultContent::Parts(parts)) => parts
            .iter()
            .filter_map(|p| p.text.as_deref())
            .collect::<Vec<_>>()
            .join("\n"),
        None => String::new(),
    }
}

/// The pictures in a tool's result, decoded (any that aren't base64 data are left out).
fn content_images(content: Option<&ToolResultContent>) -> Vec<ToolImage> {
    use base64::Engine;
    let Some(ToolResultContent::Parts(parts)) = content else { return Vec::new() };
    parts
        .iter()
        .filter_map(|p| p.source.as_ref())
        .filter(|s| s.kind == "base64" && s.media_type.starts_with("image/"))
        .filter_map(|s| {
            let data = base64::engine::general_purpose::STANDARD.decode(s.data.as_bytes()).ok()?;
            Some(ToolImage { media_type: s.media_type.clone(), data: crate::encoded::Encoded::away(data) })
        })
        .collect()
}

/// A stream event taken into the message streaming in: its text and thinking as they come.
fn stream(blocks: &mut Vec<ContentBlock>, event: StreamEvent) {
    match event.kind.as_str() {
        "message_start" => blocks.clear(),
        "content_block_start" if event.index == Some(blocks.len()) => {
            if let Some(block) = event.content_block {
                blocks.push(block);
            }
        }
        "content_block_delta" => {
            let Some(delta) = event.delta else { return };
            let index = event.index.unwrap_or(0);
            // (a delta with no block started: the text block it'd be)
            if blocks.is_empty() && index == 0 && delta.text.is_some() {
                blocks.push(ContentBlock {
                    kind: "text".into(),
                    text: Some(String::new()),
                    ..ContentBlock::default()
                });
            }
            if let Some(block) = blocks.get_mut(index) {
                if let Some(text) = delta.text {
                    block.text.get_or_insert_with(String::new).push_str(&text);
                }
                if let Some(thinking) = delta.thinking {
                    block
                        .thinking
                        .get_or_insert_with(String::new)
                        .push_str(&thinking);
                }
            }
        }
        _ => {}
    }
}

fn base(name: &str) -> &str {
    name.rsplit("__").next().unwrap_or(name)
}

pub fn is_shell(name: &str) -> bool {
    matches!(base(name), "Bash" | "BashOutput" | "PowerShell")
}

/// The schema/copy key of what a card's input toggle says: Command, Prompt, Diff or Input.
pub fn input_key(name: &str) -> &'static str {
    match base(name) {
        "Bash" | "BashOutput" | "PowerShell" => "common.command",
        "Task" | "Agent" => "common.prompt",
        "Edit" | "MultiEdit" => "tool_calls.diff",
        _ => "meta.input",
    }
}

/// Whether a call's whole result is only that it went through (an edit or write made, a skill started): no Output
/// to open, the card says it already.
pub fn said_nothing(name: &str, output: &str, failed: bool) -> bool {
    // (a path with " (" after it is something more than the sentence)
    static FILE_WRITTEN: std::sync::LazyLock<fancy_regex::Regex> = std::sync::LazyLock::new(|| {
        fancy_regex::Regex::new(concat!(
            r"^(?:The file (?:(?! \()[^\n])+ has been updated successfully\.",
            r"|File created successfully at: (?:(?! \()[^\n])+",
            r"|The file was (?:edited|created|written|updated)\.?)",
            r"(?:\s+\(file state is current in your context[^()\n]*\))?$"
        ))
        .unwrap()
    });
    let text = output.trim();
    !failed
        && (matches!(base(name), "Edit" | "MultiEdit" | "Write") && FILE_WRITTEN.is_match(text).unwrap_or(false)
            || base(name) == "Skill" && text.starts_with("Launching skill: ") && !text.contains('\n'))
}

/// What a card's input toggle says (input_key).
pub fn input_word(name: &str) -> String {
    say(input_key(name), &[])
}

/// A tool's name as it's shown (the one copy in baude-toolnames, as the host's own): an MCP
/// server's tool as "Server / Tool" (one known only by an id: "MCP / Tool"), any other as it is.
pub fn tool_label(name: &str) -> String {
    baude_toolnames::mcp_label(name, &say("tool_calls.mcp", &[])).unwrap_or_else(|| name.to_owned())
}

/// Tools named as they're shown (tool_label: an MCP server's as "Server / Tool", not mcp__server__tool), in a line:
/// what a compaction's summary says the conversation had used (BaudeInternal#678).
pub fn tools_said(names: &[String]) -> String {
    names.iter().map(|n| tool_label(n)).collect::<Vec<_>>().join(", ")
}

/// ToolSearch accepts either free text or an explicit comma-separated selection.
pub(crate) fn selected_tools(name: &str, input: &Value) -> Option<Vec<String>> {
    if name != "ToolSearch" {
        return None;
    }
    let names = input.get("query")?.as_str()?.strip_prefix("select:")?;
    let labels: Vec<_> = names.split(',').map(str::trim).filter(|n| !n.is_empty()).map(tool_label).collect();
    (!labels.is_empty()).then_some(labels)
}

/// One line on what a call is for: Claude's description, or what it touches; a command
/// without a description gets nothing. (input: the tool's own arguments, free form; only those named are read)
pub fn summarize_tool(name: &str, input: &Value) -> String {
    if let Some(labels) = selected_tools(name, input) {
        return labels.join(", ");
    }
    let Some(obj) = input.as_object() else {
        return String::new();
    };
    let str_field = |key: &str| obj.get(key).and_then(Value::as_str);
    let described = str_field("description").is_some_and(|text| !text.trim().is_empty());
    if str_field("command").is_some() && !described {
        return String::new();
    }
    [
        "description",
        "command",
        "file_path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "prompt",
        "path",
        "skill",
    ]
    .into_iter()
    .filter_map(str_field)
    .find(|text| !text.trim().is_empty())
    .map(|text| {
        text.trim()
            .lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(120)
            .collect()
    })
    .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// BaudeInternal#699: an Antigravity chat's MCP call kept as a command titled "MCP Tool <name>" shows as the MCP
    /// tool it was.
    #[test]
    fn an_antigravity_mcp_call_kept_as_a_command_is_its_tool() {
        let kept = serde_json::json!({"Arguments": {"host": "Mac"}, "ServerName": "mesh", "ToolName": "chats", "description": "MCP Tool chats"});
        let call = ToolCall::new("t1", "Bash", &kept);
        assert_eq!(call.name, "mcp__mesh__chats");
        assert_eq!(call.input, serde_json::json!({"host": "Mac"}));
        assert_eq!(tools_said(&[call.name.clone()]), "Mesh / Chats");
        let command = serde_json::json!({"command": "ls", "ServerName": "mesh", "ToolName": "chats"});
        assert_eq!(ToolCall::new("t2", "Bash", &command).name, "Bash");
    }

    #[test]
    fn tools_said_names_mcp_tools_as_their_servers_and_titles() {
        let names = vec!["Bash".to_owned(), "mcp__chat__ask_user".to_owned(), "mcp__mesh__start_session".to_owned()];
        assert_eq!(tools_said(&names), "Bash, Chat / Ask user, Mesh / Start session");
    }

    fn page(offset: u64, rows: &[&str]) -> crate::state::TranscriptChunk {
        let mut bytes = Vec::new();
        for row in rows {
            bytes.extend_from_slice(row.as_bytes());
            bytes.push(b'\n');
        }
        let next = offset + bytes.len() as u64;
        crate::state::TranscriptChunk {
            offset,
            next,
            size: next,
            bytes: std::sync::Arc::from(bytes),
        }
    }

    fn val(raw: &str) -> Value {
        serde_json::from_str(raw).unwrap()
    }

    #[test]
    fn stopping_keeps_the_actual_api_failure_once_live_and_on_reopen() {
        let rows = [
            r#"{"type":"assistant","uuid":"e1","isApiErrorMessage":true,"message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"API Error: 529 overloaded"}]}}"#,
            r#"{"type":"assistant","uuid":"e2","isApiErrorMessage":true,"message":{"id":"m2","role":"assistant","content":"API Error: Request was aborted."}}"#,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"API Error: Request was aborted."}"#,
        ];
        let expected = vec![
            ChatBlock::ApiError("API Error: 529 overloaded".into()),
            ChatBlock::Interrupted,
        ];
        let mut live = Transcript::default();
        let mut history = ChatHistory::read(&live);
        for row in rows {
            live.push_live(val(row));
            history.update(&live);
        }
        assert_eq!(history.blocks, expected);
        let saved = page(0, &rows);
        let mut reopened = Transcript::default();
        reopened.seed_bytes(0, saved.next, saved.bytes.to_vec());
        assert_eq!(ChatHistory::read(&reopened).blocks, expected);
    }

    #[test]
    fn snapshot_keeps_only_new_frames_and_survives_a_concurrent_reattach() {
        let mut transcript = Transcript::default();
        let frame = |text: &str| serde_json::json!({"type":"user","uuid":text,"message":{"content":text}});
        transcript.push_live(frame("first"));
        let mut history = ChatHistory::read(&transcript);
        let idle = history.snapshot(&transcript);
        assert!(idle.transcript.live.is_empty());
        assert!(!history.apply_snapshot(idle));
        transcript.push_live(frame("second"));
        let pending = history.snapshot(&transcript);
        assert_eq!(pending.transcript.live.len(), 1);
        assert!(!ChatHistory::default().apply_snapshot(history.snapshot(&transcript)));
        transcript.clear_live();
        transcript.push_live(frame("new"));
        transcript.push_live(frame("tail"));
        assert!(history.apply_snapshot(pending));
        assert!(matches!(&history.blocks[..], [ChatBlock::User(a), ChatBlock::User(b)] if a == "first" && b == "second"));
        let reset = history.snapshot(&transcript);
        assert_eq!(reset.start, 0);
        assert!(history.apply_snapshot(reset));
        assert_eq!(history.blocks, ChatHistory::read(&transcript).blocks);
    }

    #[test]
    fn same_length_page_replacement_refreshes_text_and_images() {
        let raw = r#"{"type":"user","uuid":"u1","message":{"content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw=="}},{"type":"text","text":"old"}]}}"#;
        let mut transcript = Transcript::default();
        let first = page(0, &[raw]);
        transcript.seed_bytes(0, first.next, first.bytes.to_vec());
        let mut history = ChatHistory::read(&transcript);
        assert!(!history.update(&transcript.clone()));
        let updated = raw.replace("old", "new").replace("iVBORw==", "R0lGOA==");
        let replacement = page(0, &[&updated]);
        assert_eq!(replacement.next, transcript.size);
        transcript.seed_bytes(0, replacement.next, replacement.bytes.to_vec());
        assert!(history.update(&transcript));
        assert!(matches!(&history.blocks[..], [ChatBlock::Pictures(p), ChatBlock::User(t)]
            if &p[0].data[..] == b"GIF8" && t == "new"));
        assert!(!history.update(&transcript));
    }

    #[test]
    fn a_message_said_before_the_first_page_comes_is_after_it() {
        let mut transcript = Transcript::default();
        transcript.push_live(val(r#"{"type":"_said","uuid":"m1","message":{"content":"buy milk"}}"#));
        let mut history = ChatHistory::read(&transcript);
        let said = |history: &ChatHistory| history.blocks.iter().filter_map(|b| match b {
            ChatBlock::User(text) => Some(text.to_string()),
            _ => None,
        }).collect::<Vec<_>>();
        assert_eq!(said(&history), ["buy milk"]);
        let first = page(0, &[r#"{"type":"user","uuid":"m0","message":{"content":"list the files"}}"#]);
        transcript.size = first.size;
        transcript.chunks.insert(0, first);
        assert!(history.update(&transcript));
        assert_eq!(said(&history), ["list the files", "buy milk"]);
    }

    #[test]
    fn same_length_live_replacement_after_reattach_drops_the_old_turn() {
        let mut transcript = Transcript::default();
        transcript.push_live(val(r#"{"type":"user","uuid":"u1","message":{"content":"first"}}"#));
        let mut history = ChatHistory::read(&transcript);
        transcript.clear_live();
        transcript.push_live(val(r#"{"type":"user","uuid":"u2","message":{"content":"next"}}"#));
        assert!(history.update(&transcript));
        assert!(matches!(&history.blocks[..], [ChatBlock::User(t)] if t == "next"));
        let rebuilds = history.rebuilds;
        transcript.push_live(val(r#"{"type":"user","uuid":"u3","message":{"content":"last"}}"#));
        assert!(history.update(&transcript));
        assert_eq!(history.rebuilds, rebuilds);
    }

    #[test]
    fn first_page_after_empty_attach_is_read_off_thread() {
        let mut transcript = Transcript::default();
        let mut shown = ChatHistory::read(&transcript);
        let chunk = page(0, &[r#"{"type":"user","uuid":"first","message":{"content":"hi"}}"#]);
        transcript.size = chunk.next;
        transcript.chunks.insert(0, chunk);
        let update = shown.snapshot(&transcript);
        let mut reader = shown.page_reader(&update).unwrap();
        reader.apply_snapshot(update);
        shown.update(&transcript);
        assert_eq!(reader.blocks, shown.blocks);
        assert_eq!(reader.blocks.len(), 1);
    }

    #[test]
    fn background_pages_keep_replay_state_and_accept_later_live_frames() {
        let mut transcript = Transcript::default();
        for offset in [500, 0] {
            let chunk = page(offset, &[r#"{"type":"user","uuid":"a","message":{"content":"hi"}}"#]);
            transcript.size = transcript.size.max(chunk.next);
            transcript.chunks.insert(offset, chunk);
            let mut shown = ChatHistory::default();
            if offset == 0 {
                let mut tail = transcript.clone();
                tail.chunks.remove(&0);
                shown.update(&tail);
            }
            let update = shown.snapshot(&transcript);
            let mut reader = shown.page_reader(&update).unwrap();
            let mut reader = std::thread::spawn(move || {
                reader.apply_snapshot(update);
                reader
            }).join().unwrap();
            shown.update(&transcript);
            assert_eq!(reader.blocks, shown.blocks);
            assert_eq!(reader.rebuilds, shown.rebuilds);
            assert!(reader.current_revision(&transcript));
            assert!(!reader.current_revision(&Transcript::default()));
            assert!(reader.page_reader(&reader.snapshot(&transcript)).is_none());
            transcript.push_live(val(r#"{"type":"user","uuid":"b","message":{"content":"later"}}"#));
            reader.apply_snapshot(reader.snapshot(&transcript));
            shown.update(&transcript);
            assert_eq!(reader.blocks, shown.blocks);
        }
    }

    #[test]
    fn published_artifacts_keep_their_titles_until_rewound() {
        let rows = [
            r#"{"type":"assistant","uuid":"a","message":{"content":[{"type":"tool_use","id":"publish","name":"Artifact","input":{"title":"Weekly sales"}}]}}"#,
            r#"{"type":"user","uuid":"b","message":{"content":[{"type":"tool_result","tool_use_id":"publish","content":"Published chart at https://claude.ai/artifact/chart"}]}}"#,
            r#"{"type":"frame-link","uuid":"c","title":"Dashboard","frameUrl":"https://claude.ai/code/artifact/dashboard"}"#,
            r#"{"type":"frame-link","uuid":"d","title":"Invalid","frameUrl":"file:///tmp/x"}"#,
        ];
        let chunk = page(0, &rows);
        let mut transcript = Transcript::default();
        transcript.size = chunk.next;
        transcript.chunks.insert(0, chunk);
        let mut history = ChatHistory::read(&transcript);
        assert_eq!(history.publications.len(), 2);
        assert_eq!(history.publications[&0].1.title(), "Weekly sales");
        assert!(matches!(&history.blocks[1], ChatBlock::Note(n) if n.text == "Published Dashboard ↗" && n.artifact_url.is_some()));
        history.rewind(None);
        assert!(history.publications.is_empty());
    }

    #[test]
    fn a_site_is_published_in_its_calls_place_once_its_up() {
        let call = |id: &str, action: &str, input: &str| {
            format!(r#"{{"type":"assistant","uuid":"c{id}","message":{{"content":[{{"type":"tool_use","id":"{id}","name":"mcp__codex_apps__sites.{action}","input":{input}}}]}}}}"#)
        };
        let result = |id: &str, text: &str| {
            format!(r#"{{"type":"user","uuid":"r{id}","message":{{"content":[{{"type":"tool_result","tool_use_id":"{id}","content":[{{"type":"text","text":"{text}"}}]}}]}}}}"#)
        };
        let rows = [
            call("1", "create_site", r#"{"title":"Garden planner","slug":"garden-planner-12"}"#),
            result("1", "Site created."),
            call("2", "save_version_and_deploy_private", "{}"),
            result("2", "Deployment pending."),
            call("3", "get_deployment_status", "{}"),
            result("3", "Site URL: https://garden-planner-12.example-0001.chatgpt.site"),
        ];
        let chunk = page(0, &rows.each_ref().map(String::as_str));
        let mut transcript = Transcript::default();
        transcript.size = chunk.next;
        transcript.chunks.insert(0, chunk);
        let history = ChatHistory::read(&transcript);
        assert_eq!(history.publications.iter().map(|(at, p)| (*at, p.1.title())).collect::<Vec<_>>(), [(2, "Garden planner".to_owned())]);
        let blocks: Vec<_> = history.blocks.iter().cloned().map(std::sync::Arc::new).collect();
        let shown = grouped(&blocks, &[]);
        assert!(matches!(shown[0].as_ref(), ChatBlock::Tools(run) if run.calls().count() == 2));
        assert!(matches!(shown[1].as_ref(), ChatBlock::Tool(t) if t.id == "3"));
    }

    #[test]
    fn history_takes_in_only_what_came_and_matches_reading_it_whole() {
        let user = r#"{"type":"user","uuid":"1","message":{"content":"hi"}}"#;
        let tool = r#"{"type":"assistant","uuid":"t","message":{"content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#;
        let result = r#"{"type":"user","uuid":"r","message":{"content":[{"type":"tool_result","tool_use_id":"x","content":"a.txt"}]}}"#;
        let mut transcript = Transcript::default();
        let first = page(0, &[user, tool]);
        let next = first.next;
        transcript.size = next;
        transcript.chunks.insert(0, first);
        let mut history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks.len(), 2);
        let second = page(next, &[result]);
        transcript.size = second.next;
        transcript.chunks.insert(next, second);
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"message_start"}}"#,
        ));
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
        ));
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"thinking":"hm"}}}"#,
        ));
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"text","text":""}}}"#,
        ));
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"text":"so"}}}"#,
        ));
        assert!(history.update(&transcript));
        assert!(!history.update(&transcript));
        let whole = ChatHistory::read(&transcript);
        assert_eq!(history.blocks, whole.blocks);
        assert!(
            matches!(&history.blocks[1], ChatBlock::Tool(tool) if tool.output.as_deref() == Some("a.txt") && tool.body == "ls")
        );
        assert!(matches!(&history.blocks[2], ChatBlock::Thinking(text) if text == "hm"));
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so"));
        transcript.push_live(val(
            r#"{"type":"assistant","uuid":"a","message":{"content":"so done"}}"#,
        ));
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(text)) if text == "so done"));
        assert_eq!(history.blocks.len(), 3);
    }

    #[test]
    fn a_picture_sent_shows_with_its_message_at_once() {
        // (a 1×1 PNG, as an attachment's block)
        let png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
        let mut transcript = Transcript::default();
        transcript.push_live(val(&format!(
            r#"{{"type":"_said","uuid":"u1","message":{{"role":"user","content":[{{"type":"text","text":"see this"}},{{"type":"image","source":{{"type":"base64","media_type":"image/png","data":"{png}"}},"title":"shot.png"}}]}}}}"#
        )));
        let history = ChatHistory::read(&transcript);
        assert!(history.blocks.iter().any(|b| matches!(b, ChatBlock::Pictures(p) if p.len() == 1)), "{:?}", history.blocks);
        assert!(history.blocks.iter().any(|b| matches!(b, ChatBlock::User(t) if t == "see this")));
    }

    #[test]
    fn a_message_sent_shows_at_once_and_once() {
        let mut transcript = Transcript::default();
        transcript.push_live(val(
            r#"{"type":"_said","uuid":"u1","message":{"role":"user","content":"hello"}}"#,
        ));
        let mut history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks, vec![ChatBlock::User("hello".into())]);
        assert!(super::stopped_mark("[Request interrupted by user for tool use]"));
        assert!(!super::stopped_mark("I was interrupted by a user"));
        // (the transcript's copy, as claude writes it with the uuid it was sent with: left out)
        let first = page(
            0,
            &[r#"{"type":"user","uuid":"u1","message":{"content":"hello"}}"#],
        );
        transcript.size = first.next;
        transcript.chunks.insert(0, first);
        transcript.push_live(val(
            r#"{"type":"assistant","uuid":"a","message":{"content":"hi"}}"#,
        ));
        history.update(&transcript);
        assert_eq!(
            history.blocks,
            vec![
                ChatBlock::User("hello".into()),
                ChatBlock::Reply("hi".into())
            ]
        );
        // (read again whole: the same)
        assert_eq!(ChatHistory::read(&transcript).blocks, history.blocks);
    }

    #[test]
    fn a_call_left_without_output_stops_running_as_its_turn_ends() {
        let mut transcript = Transcript::default();
        transcript.push_live(val(
            r#"{"type":"assistant","uuid":"t","message":{"content":[{"type":"tool_use","id":"x","name":"Bash","input":{"command":"ls"}}]}}"#,
        ));
        let mut history = ChatHistory::read(&transcript);
        assert!(history.has_unanswered_call());
        assert!(matches!(&history.blocks[0], ChatBlock::Tool(tool) if tool.running()));
        transcript.push_live(val(
            r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#,
        ));
        history.update(&transcript);
        assert!(!history.has_unanswered_call());
        assert!(
            matches!(&history.blocks[0], ChatBlock::Tool(tool) if !tool.running() && tool.output.is_none())
        );
        // (in a persisted transcript, with no result: the next message ends it)
        let rows = [
            r#"{"type":"assistant","uuid":"t2","message":{"content":[{"type":"tool_use","id":"y","name":"Bash","input":{}}]}}"#,
            r#"{"type":"user","uuid":"p","message":{"content":"next"}}"#,
        ];
        let mut transcript = Transcript::default();
        let first = page(0, &rows);
        transcript.size = first.next;
        transcript.chunks.insert(0, first);
        let history = ChatHistory::read(&transcript);
        assert!(matches!(&history.blocks[0], ChatBlock::Tool(tool) if !tool.running()));
    }

    #[test]
    fn metas_index_is_never_shown_as_what_was_said() {
        assert_eq!(said("hi there\n\n<app_index>\nsettings: x\n</app_index>"), Some(ChatBlock::User("hi there".into())));
        assert_eq!(said("<app_index>\nchats: 3\n</app_index>\n\nadd a host"), Some(ChatBlock::User("add a host".into())));
        assert_eq!(said("<app_index>\nchats: 3\n</app_index>"), None);
        assert_eq!(said("what does <app_index> do?"), Some(ChatBlock::User("what does <app_index> do?".into())));
        assert_eq!(strip_app_index("a\n\n\nb"), "a\n\n\nb");
    }

    #[test]
    fn a_chat_started_from_outside_shows_its_first_prompt_as_the_start_prompt() {
        let rows = [
            r#"{"type":"user","uuid":"1","turnOrigin":"peer","message":{"content":"look into the build"}}"#,
            r#"{"type":"assistant","uuid":"2","message":{"content":"on it"}}"#,
            r#"{"type":"user","uuid":"3","turnOrigin":"peer","message":{"content":"and the tests"}}"#,
        ];
        let mut transcript = Transcript::default();
        let first = page(0, &rows);
        transcript.size = first.next;
        transcript.chunks.insert(0, first);
        let history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks[0], ChatBlock::StartPrompt { text: "look into the build".into(), images: vec![] });
        assert_eq!(history.blocks[2], ChatBlock::User("and the tests".into()));
        // (with a picture, and said in two pieces after a reminder: one prompt, its picture in it)
        let pictured = [
            r#"{"type":"user","uuid":"1","turnOrigin":"peer","message":{"content":[{"type":"text","text":"<system-reminder>x</system-reminder>look at this"},{"type":"image","source":{"type":"base64","media_type":"image/png","data":"AQID"}},{"type":"text","text":"and say"}]}}"#,
        ];
        let mut transcript = Transcript::default();
        let first = page(0, &pictured);
        transcript.size = first.next;
        transcript.chunks.insert(0, first);
        let history = ChatHistory::read(&transcript);
        assert!(matches!(&history.blocks[..], [ChatBlock::StartPrompt { text, images }] if text == "look at this\n\nand say" && images.len() == 1), "{:?}", history.blocks);
        // (a typed first prompt, in a terminal ("human") or through Baude ("sdk"): yours)
        let typed = [r#"{"type":"user","uuid":"1","turnOrigin":"sdk","message":{"content":"hi"}}"#];
        let mut transcript = Transcript::default();
        let first = page(0, &typed);
        transcript.size = first.next;
        transcript.chunks.insert(0, first);
        assert_eq!(ChatHistory::read(&transcript).blocks[0], ChatBlock::User("hi".into()));
        // (read from its tail: none of its prompts is the start prompt till its first page comes)
        let mut transcript = Transcript::default();
        let tail = page(500, &rows[2..]);
        transcript.size = tail.next;
        transcript.chunks.insert(500, tail);
        assert_eq!(ChatHistory::read(&transcript).blocks[0], ChatBlock::User("and the tests".into()));
    }

    #[test]
    fn a_line_cut_between_pages_is_read_whole() {
        let bytes = br#"{"type":"user","uuid":"1","message":{"content":"hi"}}
"#;
        let mut transcript = Transcript {
            size: bytes.len() as u64,
            ..Transcript::default()
        };
        let cut = 10;
        for (offset, part) in [(0, &bytes[..cut]), (cut, &bytes[cut..])] {
            transcript.chunks.insert(
                offset as u64,
                crate::state::TranscriptChunk {
                    offset: offset as u64,
                    next: (offset + part.len()) as u64,
                    size: bytes.len() as u64,
                    bytes: std::sync::Arc::from(part.to_vec()),
                },
            );
        }
        assert_eq!(
            ChatHistory::read(&transcript).blocks,
            [ChatBlock::User("hi".into())]
        );
    }

    #[test]
    fn a_page_doesnt_end_the_reply_streaming_in() {
        let mut transcript = Transcript::default();
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"message_start"}}"#,
        ));
        transcript.push_live(val(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":"hm"}}}"#,
        ));
        let mut history = ChatHistory::read(&transcript);
        let old = page(
            0,
            &[r#"{"type":"assistant","uuid":"o","message":{"content":"before"}}"#],
        );
        transcript.size = old.next;
        transcript.chunks.insert(0, old);
        history.update(&transcript);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Thinking(text)) if text == "hm"));
        assert_eq!(history.settled(), history.blocks.len() - 1);
    }

    #[test]
    fn the_last_line_is_kept_till_its_whole() {
        let row = br#"{"type":"user","uuid":"1","message":{"content":"hi"}}"#;
        let cut = 10;
        let mut transcript = Transcript {
            size: cut as u64,
            ..Transcript::default()
        };
        transcript.chunks.insert(
            0,
            crate::state::TranscriptChunk {
                offset: 0,
                next: cut as u64,
                size: cut as u64,
                bytes: std::sync::Arc::from(row[..cut].to_vec()),
            },
        );
        let mut history = ChatHistory::read(&transcript);
        assert!(history.blocks.is_empty());
        transcript.size = row.len() as u64;
        transcript.chunks.insert(
            cut as u64,
            crate::state::TranscriptChunk {
                offset: cut as u64,
                next: row.len() as u64,
                size: row.len() as u64,
                bytes: std::sync::Arc::from(row[cut..].to_vec()),
            },
        );
        history.update(&transcript);
        assert_eq!(history.blocks, [ChatBlock::User("hi".into())]);
    }

    #[test]
    fn tools_are_described_as_toolcards_describes_them() {
        assert_eq!(summarize_tool("Bash", &val(r#"{"command":"ls"}"#)), "");
        assert_eq!(
            summarize_tool("Bash", &val(r#"{"command":"ls","description":"List"}"#)),
            "List"
        );
        assert_eq!(summarize_tool("Read", &val(r#"{"file_path":"/a/b"}"#)), "/a/b");
        assert_eq!(tool_label("mcp__chat_tools__ask_user"), "Chat Tools / Ask user");
        // (BaudeInternal#678)
        assert_eq!(tool_label("mcp__chat__ask_user"), "Chat / Ask user");
        assert_eq!(tool_label("mcp__mesh__call_op"), "Mesh / Call operation");
        assert_eq!(tool_label("mcp__emission__tabs_context"), "Emission / Tabs");
        assert_eq!(tool_label("mcp__github__create_issue"), "GitHub / Create issue");
        assert_eq!(tool_label("mcp__claude_ai_Slack__slack_send_message"), "Slack / Send message");
        assert_eq!(tool_label("mcp__claude_ai_Google_Calendar__list_events"), "Google Calendar / List events");
        assert_eq!(tool_label("mcp__cua_repl__js"), "Cua Repl / Js");
        assert_eq!(tool_label("Bash"), "Bash");
        assert_eq!(tool_label("mcp__claude_ai_PostHog__query"), "PostHog / Query");
        assert_eq!(tool_label("mcp__foo__"), "mcp__foo__");
    }
}

#[cfg(test)]
mod turn_tests {
    use super::*;

    #[test]
    fn a_message_sent_mid_turn_shows_once() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"attachment","uuid":"x1","attachment":{"type":"queued_command","prompt":"also do this","source_uuid":"s1"}}"#,
            r#"{"type":"attachment","uuid":"x2","attachment":{"type":"queued_command","prompt":"<task-notification><status>completed</status></task-notification>","origin":{"kind":"task-notification"}}}"#,
            r#"{"type":"attachment","uuid":"x3","attachment":{"type":"queued_command","prompt":"also do this","source_uuid":"s1"}}"#,
        ] {
            transcript.push_live(v(row));
        }
        let history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks, vec![ChatBlock::User("also do this".into())]);
        let mut transcript = Transcript::default();
        transcript.push_live(v(r#"{"type":"attachment","uuid":"p1","attachment":{"type":"queued_command","prompt":"<agent-message from=\"a1b2\">\nDone: all green.\n</agent-message>","origin":{"kind":"peer"}}}"#));
        assert_eq!(
            ChatHistory::read(&transcript).blocks,
            vec![ChatBlock::Fold { title: "A message from a1b2".into(), text: "Done: all green.".into() }]
        );
    }

    #[test]
    fn an_inbox_answer_is_a_card_not_its_markup() {
        let text = "<baude-inbox ask=\"a1\" title=\"Merge it? Don&#x27;t wait\" task=\"Deploy\">\n<pressed index=\"0\">Merge</pressed>\n<field label=\"Branch\">main &amp; dev</field>\n<ask>Should I merge?</ask>\n</baude-inbox>";
        let Some(ChatBlock::InboxReply(r)) = said(text) else { panic!("{:?}", said(text)) };
        assert_eq!(r.title, "Merge it? Don't wait");
        assert_eq!(r.task.as_deref(), Some("Deploy"));
        assert_eq!(r.pressed.as_deref(), Some("Merge"));
        assert_eq!(r.fields, vec![("Branch".to_owned(), "main & dev".to_owned())]);
        assert_eq!(r.the_ask.as_deref(), Some("Should I merge?"));
        assert!(said("I mentioned <baude-inbox> in passing").is_some_and(|b| matches!(b, ChatBlock::User(_))));
        // (from the Inbox, its sender's line before it: still the card)
        let sent = "<baude-sender kind=\"host\" name=\"Inbox\" host=\"h1\" host_name=\"Mac\" session=\"s1\">A message from Inbox, not from your user</baude-sender>\n\n<baude-inbox ask=\"a2\" title=\"Which pills?\" version=\"1\">\n<dismissed>The person dismissed it without answering.</dismissed>\n</baude-inbox>";
        match said(sent) {
            Some(ChatBlock::InboxReply(reply)) => assert!(reply.dismissed && reply.title == "Which pills?", "{reply:?}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn an_api_error_is_its_own_line_not_a_reply() {
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::from_str(r#"{"type":"assistant","uuid":"e1","isApiErrorMessage":true,"message":{"id":"m","content":[{"type":"text","text":"API Error: 529 overloaded"}]}}"#).unwrap());
        let history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks, vec![ChatBlock::ApiError("API Error: 529 overloaded".into())]);
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::from_str(r#"{"type":"assistant","uuid":"e2","isApiErrorMessage":true,"message":{"id":"m2","content":[{"type":"text","text":"API Error: Request was aborted."}]}}"#).unwrap());
        assert_eq!(ChatHistory::read(&transcript).blocks, vec![ChatBlock::Interrupted], "a stop, not an error");
    }

    #[test]
    fn inbox_calls_split_runs_and_only_the_latest_revision_owns_the_card() {
        let call = |id: &str, name: &str, output: Option<&str>| {
            let mut tool = ToolCall::new(id, name, &Value::Null);
            tool.output = output.map(str::to_owned);
            std::sync::Arc::new(ChatBlock::Tool(tool))
        };
        let bash = |id| call(id, "Bash", None);
        let ask = call("original", "mcp__chat__ask_user", Some(r#"{"ask":"a"}"#));
        let revision = call("revision", "mcp__chat__revise_ask",
            Some(r#"{"content":[{"text":"{\"ask\":\"a\"}"}]}"#));
        let blocks = [bash("1"), bash("2"), ask, bash("3"), bash("4"), revision, bash("5"), bash("6")];
        let missing = call("", "mcp__chat__ask_user", Some(r#"{"ask":"a"}"#));
        assert!(inbox_asks_by_call(&[missing]).is_empty());
        let first = grouped(&blocks[..5], &[]);
        assert_eq!(inbox_asks_by_call(&first)["original"], "a");
        let shown = grouped(&blocks, &first);
        assert_eq!(shown.len(), 5);
        assert!(std::sync::Arc::ptr_eq(&shown[1], &blocks[2]));
        assert!(std::sync::Arc::ptr_eq(&shown[3], &blocks[5]));
        let asks = inbox_asks_by_call(&shown);
        assert_eq!(asks.len(), 1);
        assert_eq!(asks["revision"], "a");
    }

    #[test]
    fn a_run_of_the_same_calls_is_the_one_drawn_before() {
        let call = |id: &str| std::sync::Arc::new(ChatBlock::Tool(ToolCall::new(id, "Bash", &Value::Null)));
        let blocks = vec![call("a"), call("b"), std::sync::Arc::new(ChatBlock::Reply("x".into())), call("c")];
        let first = grouped(&blocks, &[]);
        assert_eq!(first.len(), 3, "a run of two, the reply, the lone call");
        let again = grouped(&blocks, &first);
        assert!(std::sync::Arc::ptr_eq(&first[0], &again[0]), "the same calls: the same run");
        let mut more = blocks.clone();
        more.insert(2, call("d"));
        let grown = grouped(&more, &first);
        assert!(!std::sync::Arc::ptr_eq(&first[0], &grown[0]), "a call more: a new run");
        let ChatBlock::Tools(run) = grown[0].as_ref() else { panic!() };
        assert_eq!(run.calls().count(), 3);
    }

    #[test]
    fn a_result_after_its_turn_ended_still_lands_and_isnt_interrupted() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Task","input":{}}]}}"#,
            r#"{"type":"user","uuid":"u2","message":{"content":"next thing"}}"#,
            r#"{"type":"user","uuid":"r1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"done"}]}}"#,
        ] {
            transcript.push_live(v(row));
        }
        let history = ChatHistory::read(&transcript);
        let Some(ChatBlock::Tool(t)) = history.blocks.iter().find(|b| matches!(b, ChatBlock::Tool(_))) else { panic!() };
        assert_eq!(t.output.as_deref(), Some("done"));
        assert!(!t.interrupted);
    }

    #[test]
    fn an_edit_that_only_says_it_went_through_has_no_output() {
        assert!(said_nothing("Edit", "The file /a/b.rs has been updated successfully.", false));
        assert!(said_nothing("Write", "File created successfully at: /a/b.rs (file state is current in your context — no need to Read it back)", false));
        assert!(!said_nothing("Edit", "The file /a/b.rs has been updated successfully.", true));
        assert!(!said_nothing("Bash", "The file was edited.", false));
        assert!(said_nothing("Skill", "Launching skill: walkthrough", false));
        assert!(!said_nothing("Write", "File created successfully at: /a/b.rs (warning: it was empty)", false));
    }

    #[test]
    fn a_cancel_reported_several_ways_appears_once_and_does_not_hide_the_next_failure() {
        let val = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let abort = r#"{"type":"assistant","uuid":"a","isApiErrorMessage":true,"message":{"content":"API Error: Request was aborted."}}"#;
        let marker = r#"{"type":"user","uuid":"s","message":{"content":[{"type":"text","text":"[Request interrupted by user]"},{"type":"text","text":"[Request interrupted by user]"}]}}"#;
        for pair in [[abort, marker], [marker, abort]] {
            let mut t = Transcript::default();
            let mut h = ChatHistory::default();
            for row in pair {
                t.push_live(val(row));
                h.update(&t);
            }
            t.push_live(val(r#"{"type":"result","is_error":true,"result":"cancelled"}"#));
            h.update(&t);
            assert_eq!(h.blocks, vec![ChatBlock::Interrupted]);
            t.push_live(val(r#"{"type":"user","uuid":"next","message":{"content":"retry"}}"#));
            t.push_live(val(r#"{"type":"result","is_error":true,"result":"connection failed"}"#));
            h.update(&t);
            assert!(matches!(h.blocks.last(), Some(ChatBlock::Note(n)) if n.text.contains("connection failed")));
        }
    }

    #[test]
    fn a_local_send_after_a_stop_without_result_can_fail() {
        let mut t = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"stop","message":{"content":"[Request interrupted by user]"}}"#,
            r#"{"type":"_said","uuid":"next","message":{"content":"retry"}}"#,
            r#"{"type":"user","uuid":"next","message":{"content":"retry"}}"#,
            r#"{"type":"result","is_error":true,"result":"connection failed"}"#,
        ] {
            t.push_live(serde_json::from_str(row).unwrap());
        }
        let history = ChatHistory::read(&t);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::Note(n)) if n.text.contains("connection failed")));
    }

    #[test]
    fn a_stop_is_one_note_unless_a_call_it_stopped_says_so() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"u1","message":{"content":"go"}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","content":[{"type":"text","text":"ok"}]}}"#,
            r#"{"type":"user","uuid":"s1","message":{"content":"[Request interrupted by user]"}}"#,
            r#"{"type":"assistant","uuid":"a2","message":{"id":"m2","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"sleep 9"}}]}}"#,
            r#"{"type":"user","uuid":"s2","message":{"content":[{"type":"text","text":"[Request interrupted by user for tool use]"}]}}"#,
        ] {
            transcript.push_live(v(row));
        }
        let history = ChatHistory::read(&transcript);
        let notes = history.blocks.iter().filter(|b| matches!(b, ChatBlock::Interrupted)).count();
        assert_eq!(notes, 1, "{:?}", history.blocks);
        let Some(ChatBlock::Tool(t)) = history.blocks.iter().find(|b| matches!(b, ChatBlock::Tool(_))) else { panic!() };
        assert!(t.ended && t.interrupted && t.output.is_none(), "the call says it was stopped: {t:?}");
    }

    #[test]
    fn a_background_task_ends_on_its_calls_card_and_only_without_one_as_a_line() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let ending = |uuid: &str, status: &str| {
            let text = format!("<task-notification>\n<task-id>b7</task-id>\n<tool-use-id>t1</tool-use-id>\n<output-file>/tmp/b7.output</output-file>\n<status>{status}</status>\n<summary>Background command \"Build\" ended (exit code 2)</summary>\n</task-notification>");
            serde_json::json!({"type": "user", "uuid": uuid, "message": {"content": text}})
        };
        let call = |history: &ChatHistory| match &history.blocks[0] {
            ChatBlock::Tool(tool) => tool.clone(),
            other => panic!("{other:?}"),
        };
        let mut transcript = Transcript::default();
        transcript.push_live(v(r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"make","run_in_background":true}}]}}"#));
        transcript.push_live(v(r#"{"type":"user","uuid":"r1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":"Command running in background with ID: b7. Output is being written to: /tmp/b7.output."}]}}"#));
        transcript.push_live(v(r#"{"type":"result","uuid":"e1"}"#));
        let mut history = ChatHistory::read(&transcript);
        let started = call(&history);
        assert!(started.running() && started.in_background() && !started.backgroundable(), "past its turn's end: {started:?}");
        assert_eq!(started.background.as_ref().unwrap().output_file.as_deref(), Some("/tmp/b7.output"));

        // (as it happens, then as the transcript tells it: one ending, on the card)
        transcript.push_live(v(r#"{"type":"system","subtype":"task_notification","uuid":"n1","task_id":"b7","tool_use_id":"t1","status":"failed","summary":"Build failed","output_file":"/tmp/b7.output"}"#));
        transcript.push_live(ending("n2", "failed"));
        history.update(&transcript);
        assert_eq!(history.blocks.len(), 1, "{:?}", history.blocks);
        assert!(history.touched.contains(&0));
        let over = call(&history);
        assert!(over.failed && !over.running());
        assert_eq!(over.output.as_deref(), Some("Build failed"));

        let mut alone = Transcript::default();
        alone.push_live(ending("n3", "completed"));
        assert!(matches!(ChatHistory::read(&alone).blocks.as_slice(), [ChatBlock::TaskNote(note)] if note.ending == "finished (exit 2)"));
    }

    #[test]
    fn what_isnt_typed_isnt_drawn_as_yours() {
        let note = "<task-notification>\n<task-id>b1</task-id>\n<status>completed</status>\n<summary>Background command \"Rebuild the app\" completed (exit code 0)</summary>\n</task-notification>";
        let Some(ChatBlock::TaskNote(n)) = said(note) else { panic!("{:?}", said(note)) };
        assert_eq!((n.what.as_str(), n.desc.as_str(), n.ending.as_str(), n.failed), ("Background command", "Rebuild the app", "finished (exit 0)", false));
        assert_eq!(said("<system-reminder>be nice</system-reminder>\nhello"), Some(ChatBlock::User("hello".into())));
        assert_eq!(said("<local-command-stdout>x</local-command-stdout>"), None);
        assert_eq!(said("Caveat: the messages below"), None);
        assert_eq!(said("<command-name>/compact</command-name><command-args>keep it short</command-args>"), Some(ChatBlock::User("/compact keep it short".into())));
        assert_eq!(said("<pasted_content id=\"1\">some text</pasted_content>"), Some(ChatBlock::User("some text".into())));
        assert_eq!(said("why does <command-name>x</command-name> show?"), Some(ChatBlock::User("why does <command-name>x</command-name> show?".into())));
        assert_eq!(said("a</pasted_content> b <pasted_content id=\"2\">c"), Some(ChatBlock::User("a b c".into())));
        let ci = "<ci-monitor-event>Watching PR\n\n2 CI checks failed on owner/repo PR #2243. More\n</ci-monitor-event>";
        assert!(matches!(said(ci), Some(ChatBlock::Fold { title, .. }) if title == "2 CI checks failed on owner/repo PR #2243"));
    }

    #[test]
    fn claude_codes_image_scaling_notes_are_never_shown_as_said() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let note = "[Image: original 1900x2269, displayed at 1758x2100. Multiply coordinates by 1.08 to map to original image.]";
        let mut transcript = Transcript::default();
        for row in [
            format!(r#"{{"type":"user","uuid":"c1","isMeta":true,"turnCompanion":true,"message":{{"content":"{note}"}}}}"#),
            format!(r#"{{"type":"user","uuid":"c2","turnCompanion":true,"message":{{"content":[{{"type":"text","text":"anything"}}]}}}}"#),
            format!(r#"{{"type":"user","uuid":"c3","message":{{"content":"{note}\n{note}"}}}}"#),
            r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/x.png"}}]}}"#.to_owned(),
            format!(r#"{{"type":"user","uuid":"r1","message":{{"content":[{{"type":"tool_result","tool_use_id":"t1","content":"read"}},{{"type":"text","text":"{note}"}}]}}}}"#),
            format!(r#"{{"type":"user","uuid":"u1","message":{{"content":"Can I stop getting stuff like this: {note}"}}}}"#),
        ] {
            transcript.push_live(v(&row));
        }
        let history = ChatHistory::read(&transcript);
        let said: Vec<_> = history.blocks.iter().filter_map(|b| if let ChatBlock::User(t) = b { Some(t.as_str()) } else { None }).collect();
        assert_eq!(said, [format!("Can I stop getting stuff like this: {note}").as_str()], "{:?}", history.blocks);
        assert!(history.blocks.iter().any(|b| matches!(b, ChatBlock::Tool(t) if t.output.is_some())), "the call's output kept: {:?}", history.blocks);
    }

    #[test]
    fn a_compaction_is_one_mark_with_its_summary_under_it() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"m0","isMeta":true,"message":{"content":"<local-command-caveat>x</local-command-caveat>"}}"#,
            r#"{"type":"system","subtype":"compact_boundary","uuid":"b1","compactMetadata":{"trigger":"auto","preTokens":167000,"postTokens":18000,"durationMs":41000}}"#,
            r#"{"type":"user","uuid":"s1","isCompactSummary":true,"message":{"content":"This session is being continued.\n<system-reminder>\n<tools-used-before-summary>Bash, Read</tools-used-before-summary>\n</system-reminder>\nSummary: did things"}}"#,
        ] {
            transcript.push_live(v(row));
        }
        let history = ChatHistory::read(&transcript);
        assert_eq!(history.blocks.len(), 1, "{:?}", history.blocks);
        let ChatBlock::Compaction(c) = &history.blocks[0] else { panic!("{:?}", history.blocks) };
        assert_eq!(c.tools, ["Bash", "Read"]);
        assert_eq!(c.summary.as_deref(), Some("This session is being continued.\n\nSummary: did things"));
        assert_eq!(c.line(), "Conversation compacted automatically · 167k tokens of context → 18k · 41s");
    }

    #[test]
    fn a_compaction_read_before_its_told_live_is_not_left_running() {
        let mut transcript = Transcript::default();
        let mark = r#"{"type":"system","subtype":"compact_boundary","uuid":"b1","compactMetadata":{"trigger":"auto"}}"#;
        let summary = r#"{"type":"user","uuid":"s1","isCompactSummary":true,"message":{"content":"Did things"}}"#;
        let reply = r#"{"type":"assistant","uuid":"a1","message":{"role":"assistant","id":"m1","content":[{"type":"text","text":"On"}]}}"#;
        let begun = r#"{"type":"system","subtype":"status","status":"compacting"}"#;
        let ended = r#"{"type":"system","subtype":"status","status":null,"compact_result":"success"}"#;
        for row in [mark, summary, reply, begun, ended, mark, summary] {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        let history = ChatHistory::read(&transcript);
        assert!(
            matches!(&history.blocks[..], [ChatBlock::Compaction(c), ChatBlock::Reply(_)] if c.state == CompactState::Done && c.summary.is_some()),
            "{:?}", history.blocks
        );
    }

    #[test]
    fn a_summary_streamed_as_blocks_is_the_marks_own_not_a_message() {
        let begun = r#"{"type":"system","subtype":"status","status":"compacting"}"#;
        let ended = r#"{"type":"system","subtype":"status","status":null,"compact_result":"success"}"#;
        let mark = r#"{"type":"system","subtype":"compact_boundary","uuid":"b1","compact_metadata":{"trigger":"auto"}}"#;
        let words = r#""message":{"role":"user","content":[{"type":"text","text":"This session is being continued from a previous conversation.\n<system-reminder>\n<tools-used-before-summary>Bash, Read</tools-used-before-summary>\n</system-reminder>\nSummary: did things"}]}}"#;
        let live = &format!(r#"{{"type":"user","uuid":"s1","isSynthetic":true,{words}"#);
        let kept = &format!(r#"{{"type":"user","uuid":"s1","isCompactSummary":true,{words}"#);
        let other = r#"{"type":"user","uuid":"s1","isSynthetic":true,"message":{"content":[{"type":"text","text":"Worded"},{"type":"text","text":"anew"}]}}"#;
        let skill = r#"{"type":"user","uuid":"k1","isSynthetic":true,"message":{"content":[{"type":"text","text":"How to paint"}]}}"#;
        let read = |rows: &[&str]| {
            let mut transcript = Transcript::default();
            for row in rows {
                transcript.push_live(serde_json::from_str(row).unwrap());
            }
            ChatHistory::read(&transcript).blocks
        };
        // (live; its transcript read after; and reopened)
        for rows in [&[begun, ended, mark, live][..], &[begun, ended, mark, live, mark, kept], &[mark, kept]] {
            let blocks = read(rows);
            let [ChatBlock::Compaction(c)] = &blocks[..] else { panic!("{blocks:?}") };
            assert_eq!(c.tools, ["Bash", "Read"]);
            assert!(c.summary.as_deref().is_some_and(|s| s.ends_with("Summary: did things")), "{c:?}");
        }
        // (attached after the mark: alone, still no message)
        assert!(matches!(&read(&[live])[..], [ChatBlock::Compaction(c)] if c.state == CompactState::Unmarked));
        // (worded another way, it's still what comes after the mark)
        assert!(matches!(&read(&[mark, other])[..], [ChatBlock::Compaction(c)] if c.summary.as_deref() == Some("Worded\n\nanew")));
        // (a skill's text is no summary, nor when the mark's never came)
        let reply = r#"{"type":"assistant","uuid":"a1","message":{"role":"assistant","id":"m1","content":[{"type":"text","text":"On"}]}}"#;
        for rows in [&[skill][..], &[mark, live, skill], &[mark, reply, skill]] {
            let blocks = read(rows);
            assert!(!blocks.iter().any(|b| matches!(b, ChatBlock::Compaction(c) if c.summary.as_deref() == Some("How to paint"))), "{blocks:?}");
        }
    }

    #[test]
    fn a_message_sent_while_it_compacts_comes_after_the_one_mark() {
        let begun = r#"{"type":"system","subtype":"status","status":"compacting","compact_output_chars":900}"#;
        let said = r#"{"type":"user","uuid":"u2","message":{"role":"user","content":"And then?"}}"#;
        let ended = r#"{"type":"system","subtype":"status","status":null,"compact_result":"success"}"#;
        let mark = r#"{"type":"system","subtype":"compact_boundary","uuid":"b1","compactMetadata":{"trigger":"auto"}}"#;
        let summary = r#"{"type":"user","uuid":"s1","isSynthetic":true,"message":{"content":"Did things"}}"#;
        let result = r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#;
        let read = |rows: &[&str]| {
            let mut transcript = Transcript::default();
            for row in rows {
                transcript.push_live(serde_json::from_str(row).unwrap());
            }
            ChatHistory::read(&transcript).blocks
        };
        let blocks = read(&[begun, said, begun, ended, mark, summary]);
        assert!(
            matches!(&blocks[..], [ChatBlock::Compaction(c), ChatBlock::User(_)] if c.state == CompactState::Done && c.summary.is_some()),
            "{blocks:?}"
        );
        // (its turn over with no word that it was done)
        let blocks = read(&[begun, said, result]);
        assert!(matches!(&blocks[0], ChatBlock::Compaction(c) if c.state == CompactState::Unfinished), "{blocks:?}");
        // (begun told late, a message sent since)
        let blocks = read(&[mark, summary, begun, said, ended, mark, summary]);
        assert!(!blocks.iter().any(|b| matches!(b, ChatBlock::Compaction(c) if matches!(c.state, CompactState::Running(_)))), "{blocks:?}");
    }

    #[test]
    fn pictures_sent_with_a_message_are_kept_before_its_text() {
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::from_str(
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw=="}},{"type":"image","source":{"type":"base64","media_type":"image/jpeg","data":"/9j/"}},{"type":"text","text":"look"}]}}"#,
        ).unwrap());
        let history = ChatHistory::read(&transcript);
        match &history.blocks[..] {
            [ChatBlock::Pictures(pictures), ChatBlock::User(text)] => {
                assert_eq!(pictures.len(), 2);
                assert_eq!(&pictures[0].data[..4], b"\x89PNG");
                assert_eq!(text, "look");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_revert_drops_what_came_after_what_it_keeps() {
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"first"}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"role":"assistant","id":"m1","content":[{"type":"text","text":"one"}]}}"#,
            r#"{"type":"user","uuid":"u2","message":{"role":"user","content":"second"}}"#,
            r#"{"type":"assistant","uuid":"a2","message":{"role":"assistant","id":"m2","content":[{"type":"text","text":"two"}]}}"#,
            r#"{"type":"last-prompt","rewound":true,"leafUuid":"a1"}"#,
            r#"{"type":"user","uuid":"u3","message":{"role":"user","content":"third"}}"#,
        ] {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        let history = ChatHistory::read(&transcript);
        let said: Vec<&str> = history.blocks.iter().filter_map(|b| match b { ChatBlock::User(t) | ChatBlock::Reply(t) => Some(t.as_str()), _ => None }).collect();
        assert_eq!(said, ["first", "one", "third"]);
    }

    #[test]
    fn a_revert_to_a_record_never_told_live_cuts_where_its_written() {
        let mut transcript = Transcript::default();
        let first = [
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"first"}}"#,
            r#"{"type":"assistant","uuid":"a1","message":{"role":"assistant","id":"m1","content":[{"type":"text","text":"one"}]}}"#,
        ];
        let second = [
            r#"{"type":"user","uuid":"u2","message":{"role":"user","content":"second"}}"#,
            r#"{"type":"assistant","uuid":"a2","message":{"role":"assistant","id":"m2","content":[{"type":"text","text":"two"}]}}"#,
        ];
        for row in first.iter().chain(&second) {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        let mut history = ChatHistory::default();
        history.update(&transcript);
        // (then its transcript: a record of the turn's own between the two, and the revert back to it)
        let written = [&first[..], &[r#"{"type":"system","subtype":"turn_duration","uuid":"s1"}"#], &second[..],
            &[r#"{"type":"last-prompt","rewound":true,"leafUuid":"s1"}"#]].concat().join("\n") + "\n";
        let size = written.len() as u64;
        transcript.size = size;
        transcript.chunks.insert(0, crate::state::TranscriptChunk { offset: 0, next: size, size, bytes: written.into_bytes().into() });
        history.update(&transcript);
        let said: Vec<&str> = history.blocks.iter().filter_map(|b| match b { ChatBlock::User(t) | ChatBlock::Reply(t) => Some(t.as_str()), _ => None }).collect();
        assert_eq!(said, ["first", "one"]);
    }

    #[test]
    fn an_untrusted_folder_is_said_with_its_trust() {
        let line = "Ignoring 2 permissions.allow entries from /p/.claude/settings.json: this workspace has not been trusted. Set projects[\"/p\"].hasTrustDialogAccepted: true in /Users/n/.claude.json.";
        assert_eq!(untrusted(line), Some(("/p".into(), "/Users/n/.claude.json".into(), 2)));
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::json!({"type": "_stderr", "text": line, "claude": true}));
        let history = ChatHistory::read(&transcript);
        let Some(ChatBlock::Note(note)) = history.blocks.last() else { panic!("{:?}", history.blocks) };
        assert_eq!(note.trust, Some(TrustAsk { folder: "/p".into(), config: "/Users/n/.claude.json".into() }));
        assert!(note.text.contains("/p"), "{}", note.text);
    }

    #[test]
    fn stderr_lines_are_quiet_notes() {
        let mut transcript = Transcript::default();
        transcript.push_live(serde_json::from_str(r#"{"type":"_stderr","text":"  warning: low disk  ","claude":true}"#).unwrap());
        transcript.push_live(serde_json::from_str(r#"{"type":"_stderr","text":"   ","claude":true}"#).unwrap());
        // (another program's, or the host's own note: as it is)
        transcript.push_live(serde_json::from_str(r#"{"type":"_stderr","text":"Codex: unexpected status 400","warn":true}"#).unwrap());
        let history = ChatHistory::read(&transcript);
        let notes: Vec<&str> = history.blocks.iter().filter_map(|b| match b { ChatBlock::Note(n) => Some(n.text.as_str()), _ => None }).collect();
        assert_eq!(notes, [say("chat_notes.stderr", &[("text", "warning: low disk".into())]).as_str(), "Codex: unexpected status 400"]);
    }

    #[test]
    fn a_taken_codex_thread_is_said_once_plainly() {
        // (BaudeInternal#668: each of Codex's layers says the same conflict; the turn's error after it)
        let mut transcript = Transcript::default();
        for line in [
            "Codex: failed to initialize thread persistence: thread-store conflict: thread 01a2 already has an active writer",
            "Codex: Failed to create session: thread-store conflict: thread 01a2 already has an active writer",
        ] {
            transcript.push_live(serde_json::json!({"type": "_stderr", "text": line, "warn": true}));
        }
        transcript.push_live(serde_json::json!({"type": "result", "subtype": "error", "is_error": true, "result": "thread 01a2 already has an active writer"}));
        let history = ChatHistory::read(&transcript);
        let notes: Vec<&str> = history.blocks.iter().filter_map(|b| match b { ChatBlock::Note(n) => Some(n.text.as_str()), _ => None }).collect();
        assert_eq!(notes, [say("chat_notes.codex_thread_busy", &[]).as_str()]);
    }

    #[test]
    fn a_failed_turn_and_api_retries_are_said_quietly() {
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"go"}}"#,
            r#"{"type":"system","subtype":"api_retry","uuid":"r1","attempt":1,"max_retries":10,"error_status":529}"#,
            r#"{"type":"system","subtype":"api_retry","uuid":"r2","attempt":2,"max_retries":10,"error_status":529}"#,
            r#"{"type":"system","subtype":"api_retry","uuid":"r3","attempt":1,"max_retries":10,"parent_tool_use_id":"t1"}"#,
            r#"{"type":"result","subtype":"error_max_turns","is_error":true,"result":""}"#,
            r#"{"type":"result","subtype":"error_during_execution","is_error":true}"#,
            // (a stop, then its turn's end in an error of another kind: the stop's, not said)
            r#"{"type":"user","uuid":"u2","message":{"role":"user","content":"[Request interrupted by user]"}}"#,
            r#"{"type":"result","subtype":"error_aborted","is_error":true,"result":"aborted"}"#,
        ] {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        let history = ChatHistory::read(&transcript);
        let notes: Vec<&str> = history.blocks.iter().filter_map(|b| match b { ChatBlock::Note(n) => Some(n.text.as_str()), _ => None }).collect();
        assert_eq!(notes, [say("chat_notes.turn_error", &[("why", "error_max_turns".into())])]);
        assert_eq!(history.retrying, None, "its turn's over");
    }

    #[test]
    fn an_api_retry_is_said_only_while_it_lasts() {
        let mut transcript = Transcript::default();
        let mut history = ChatHistory::default();
        let mut after = |row: &str| {
            transcript.push_live(serde_json::from_str(row).unwrap());
            history.update(&transcript);
            history.retrying.clone()
        };
        after(r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"go"}}"#);
        after(r#"{"type":"system","subtype":"api_retry","uuid":"r1","attempt":1,"max_retries":10,"error_status":529}"#);
        let said = after(r#"{"type":"system","subtype":"api_retry","uuid":"r2","attempt":2,"max_retries":10,"error_status":529}"#);
        assert_eq!(said.as_deref(), Some("The API returned 529: retrying, attempt 2 of 10"));
        // (a subagent's own retry, and what it does meanwhile, says nothing of the chat's)
        let kept = after(r#"{"type":"system","subtype":"api_retry","uuid":"r3","attempt":1,"max_retries":10,"parent_tool_use_id":"t1"}"#);
        assert_eq!(kept, said);
        let gone = after(r#"{"type":"assistant","uuid":"a1","message":{"id":"m","role":"assistant","content":[{"type":"text","text":"Here"}]}}"#);
        assert_eq!(gone, None);
    }

    #[test]
    fn claude_codes_own_events_are_notes() {
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"u0","cwd":"/proj","message":{"role":"user","content":"go"}}"#,
            r#"{"type":"assistant","uuid":"s0","isSidechain":true,"cwd":"/proj/.worktree","message":{"role":"assistant","content":"sub"}}"#,
            r#"{"type":"system","subtype":"vcs_state_changed","uuid":"v1","kind":"push","branch":"main","cwd":"/proj/"}"#,
            r#"{"type":"system","subtype":"vcs_state_changed","uuid":"v2","kind":"commit","branch":"","cwd":"/elsewhere"}"#,
            r#"{"type":"system","subtype":"agents_killed","uuid":"v3"}"#,
            r#"{"type":"system","subtype":"something_new","uuid":"v4","level":"warning","content":"Watch out"}"#,
            r#"{"type":"system","subtype":"something_quiet","uuid":"v5"}"#,
            r#"{"type":"system","subtype":"init","uuid":"v6"}"#,
        ] {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        let history = ChatHistory::read(&transcript);
        let notes: Vec<&Note> = history.blocks.iter().filter_map(|b| match b { ChatBlock::Note(n) => Some(n), _ => None }).collect();
        assert_eq!(notes.len(), 4, "{:?}", history.blocks);
        assert_eq!(notes[0].text, "Pushed main");
        assert_eq!(notes[0].git.as_ref().unwrap().branch, "main");
        assert_eq!(notes[0].git.as_ref().unwrap().folder, None, "the chat's own folder isn't pinned");
        assert_eq!(notes[1].text, "Committed");
        assert_eq!(notes[1].git.as_ref().unwrap().folder.as_deref(), Some("/elsewhere"));
        assert_eq!(notes[2].text, "Background agents stopped");
        assert!(notes[2].git.is_none());
        assert_eq!(notes[3].text, "Watch out");
    }

    #[test]
    fn two_messages_pictures_stay_apart() {
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"u1","message":{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw=="}}]}}"#,
            r#"{"type":"user","uuid":"u2","message":{"role":"user","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw=="}}]}}"#,
        ] {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        let history = ChatHistory::read(&transcript);
        assert!(matches!(&history.blocks[..], [ChatBlock::Pictures(a), ChatBlock::Pictures(b)] if a.len() == 1 && b.len() == 1), "{:?}", history.blocks);
    }

    #[test]
    fn revert_targets_follow_display_rows_after_grouping_and_paging() {
        let mut history = ChatHistory::default();
        history.blocks = vec![
            ChatBlock::User("pending".into()),
            ChatBlock::Reply("one".into()),
            ChatBlock::Reply("two".into()),
            ChatBlock::User("<baude-sender>Bot</baude-sender>\nhello".into()),
            ChatBlock::User("own".into()),
        ];
        history.user_marks.insert(3, "other".into());
        history.user_marks.insert(4, "mine".into());
        let shown = |h: &ChatHistory| h.blocks.iter().filter(|b| !matches!(b, ChatBlock::Reply(_)))
            .cloned().map(std::sync::Arc::new).collect::<Vec<_>>();
        let mine = |h: &ChatHistory| h.revert_targets(&h.theirs(&crate::sender::Look::default(), &shown(h)), &shown(h));
        assert_eq!(mine(&history), BTreeMap::from([(2, "mine".into())]));
        history.blocks.insert(0, ChatBlock::User("older".into()));
        history.user_marks = [(0, "old".into()), (4, "other".into()), (5, "mine".into())].into();
        assert_eq!(mine(&history), BTreeMap::from([(0, "old".into()), (3, "mine".into())]));
        assert!(history.has_user_turn("mine"));
        assert!(!history.has_user_turn("gone"));
    }

    #[test]
    fn a_send_nows_run_is_shown_once_after_the_chat_is_read_again() {
        // (BaudeInternal, 2026-12-17, Call Bot: "a boatload of duplicated messages". A Send now's run kept as said
        // through an attach again, read after its transcript's copy, came back at the bottom once it was more than 8
        // blocks back)
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let mut transcript = Transcript::default();
        let mut history = ChatHistory::default();
        transcript.push_live(v(r#"{"type":"_said","uuid":"l1","_local":true,"message":{"role":"user","content":"one\n\ntwo"}}"#));
        history.update(&transcript);
        let mut file = String::from(r#"{"type":"user","uuid":"h1","message":{"role":"user","content":"one\n\ntwo"}}"#);
        file.push('\n');
        for i in 0..12 {
            file.push_str(&format!(r#"{{"type":"assistant","uuid":"a{i}","message":{{"id":"m{i}","role":"assistant","content":[{{"type":"text","text":"reply {i}"}}]}}}}"#));
            file.push('\n');
        }
        transcript.seed_bytes(0, file.len() as u64, file.clone().into_bytes());
        history.update(&transcript);
        let users = |h: &ChatHistory| h.blocks.iter().filter(|b| matches!(b, ChatBlock::User(_))).count();
        assert_eq!(users(&history), 1, "{:?}", history.blocks);
        for _ in 0..3 {
            // (attached again: live dropped but what was said here, the chat read again from the start)
            transcript.clear_live();
            history.update(&transcript);
            assert_eq!(users(&history), 1, "{:?}", history.blocks);
            assert!(matches!(history.blocks.last(), Some(ChatBlock::Reply(r)) if r == "reply 11"));
        }
        // A new pane has no previous seen set when it replays the tail.
        let cold = ChatHistory::read(&transcript);
        assert_eq!(users(&cold), 1);
        assert_eq!(cold.user_uuids(), [Some("h1".into())]);
        // A fresh send can take the previous send's slot before the next refresh.
        transcript.unsay(&["l1".to_owned()]);
        // (the same words sent with Send now again, later: shown at once, not taken for the earlier one's copy)
        transcript.push_live(v(r#"{"type":"_said","uuid":"l2","_local":true,"message":{"role":"user","content":"one\n\ntwo"}}"#));
        history.update(&transcript);
        assert_eq!(users(&history), 2, "{:?}", history.blocks);
        assert!(matches!(history.blocks.last(), Some(ChatBlock::User(t)) if t == "one\n\ntwo"));
    }

    /// BaudeInternal#782: the messages sent from this window, drawn again at a chat's end once its transcript had been
    /// let go of and read from its end.
    #[test]
    fn a_message_said_here_is_not_drawn_again_at_the_end_of_a_chat_opened_again_from_its_end() {
        let row = |kind: &str, id: &str, text: &str| format!("{}\n", serde_json::json!({"type": kind, "uuid": id, "message": {"id": id, "role": kind, "content": text}}));
        let (mut file, mut transcript) = (String::new(), Transcript::default());
        let mut history = ChatHistory::default();
        for n in 1..=4 {
            let (id, text) = (format!("u{n}"), format!("question {n}"));
            transcript.push_live(crate::network::said_frame(&id, &text, &[]));
            let from = file.len() as u64;
            file += &row("user", &id, &text);
            file += &row("assistant", &format!("a{n}"), &format!("answer {n}"));
            transcript.seed_bytes(from, file.len() as u64, file[from as usize..].as_bytes().to_vec());
            history.update(&transcript);
        }
        let said = |h: &ChatHistory| h.blocks.iter().filter_map(|b| match b { ChatBlock::User(t) => Some(t.clone()), _ => None }).collect::<Vec<_>>();
        assert_eq!(said(&history), ["question 1", "question 2", "question 3", "question 4"]);
        transcript.let_go();
        let from = file.rfind("\n{\"type\":\"user\"").unwrap();
        transcript.seed_bytes(from as u64, file.len() as u64, file[from..].as_bytes().to_vec());
        assert_eq!(said(&ChatHistory::read(&transcript)), ["question 4"]);
        // (left at once, before its pages had come: known by where it was said)
        let mut unread = Transcript::default();
        unread.push_said(crate::network::said_frame("u1", "question 1", &[]), 0);
        unread.push_said(crate::network::said_frame("next", "one more", &[]), file.len() as u64);
        unread.seed_bytes(from as u64, file.len() as u64, file[from..].as_bytes().to_vec());
        assert_eq!(said(&ChatHistory::read(&unread)), ["question 4", "one more"]);
        // (scrolled up: each where it was sent, and the one not taken in yet still at the end)
        unread.seed_bytes(0, file.len() as u64, file[..from].as_bytes().to_vec());
        assert_eq!(said(&ChatHistory::read(&unread)), ["question 1", "question 2", "question 3", "question 4", "one more"]);
    }

    /// A chat left with messages sent in it and opened again, grown meanwhile: its pages come after what was said here
    /// is drawn, some of them without any of it.
    #[test]
    fn messages_said_here_are_where_they_were_sent_as_a_chats_newer_pages_come() {
        let row = |kind: &str, id: &str, text: &str| format!("{}\n", serde_json::json!({"type": kind, "uuid": id, "message": {"id": id, "role": kind, "content": text}}));
        let turn = |n: usize| row("user", &format!("u{n}"), &format!("question {n}")) + &row("assistant", &format!("a{n}"), &format!("answer {n}"));
        let words = |h: &ChatHistory| h.blocks.iter().filter_map(|b| match b { ChatBlock::User(t) | ChatBlock::Reply(t) => Some(t.to_string()), _ => None }).collect::<Vec<_>>();
        // (as the app does: a page read by a reader of its own)
        let update = |history: &mut ChatHistory, transcript: &Transcript| {
            let snapshot = history.snapshot(transcript);
            if let Some(mut reader) = history.page_reader(&snapshot) {
                reader.apply_snapshot(snapshot);
                *history = reader;
            } else {
                history.apply_snapshot(snapshot);
            }
        };
        let pages = [turn(0), turn(1) + &turn(2), row("assistant", "a3", "meanwhile"), turn(4)];
        let size: usize = pages.iter().map(String::len).sum();
        let (mut transcript, mut history) = (Transcript::default(), ChatHistory::default());
        transcript.seed_bytes(0, pages[0].len() as u64, pages[0].clone().into_bytes());
        update(&mut history, &transcript);
        for n in [1, 2, 4, 5] {
            transcript.push_live(crate::network::said_frame(&format!("u{n}"), &format!("question {n}"), &[]));
            update(&mut history, &transcript);
        }
        // (left, and opened again; the turn going on ending before the pages come, or not)
        let whole = ["question 0", "answer 0", "question 1", "answer 1", "question 2", "answer 2", "meanwhile", "question 4", "answer 4", "question 5"];
        for ended in [false, true] {
            let (mut transcript, mut history) = (transcript.clone(), history.clone());
            transcript.clear_live();
            update(&mut history, &transcript);
            if ended {
                transcript.push_live(serde_json::json!({"type": "result", "subtype": "success", "is_error": false}));
                update(&mut history, &transcript);
            }
            let mut from = pages[0].len();
            // (after each: what's been read, then what's said and not read yet)
            for (page, read) in pages[1..].iter().zip([6, 7, 9]) {
                transcript.seed_bytes(from as u64, size as u64, page.clone().into_bytes());
                from += page.len();
                update(&mut history, &transcript);
                let mut now = whole[..read].to_vec();
                now.extend(whole[read..].iter().filter(|w| w.starts_with("question")));
                assert_eq!(words(&history), now, "ended: {ended}");
            }
            assert_eq!(words(&ChatHistory::read(&transcript)), whole);
        }
    }

    /// A revert read after a message said here and a note told only live: what it cuts stays gone.
    #[test]
    fn a_revert_read_after_a_message_said_here_keeps_its_note_gone() {
        let row = |kind: &str, id: &str, text: &str| format!("{}\n", serde_json::json!({"type": kind, "uuid": id, "message": {"id": id, "role": kind, "content": text}}));
        let first = row("user", "u0", "first") + &row("assistant", "a0", "one");
        let then = row("user", "u1", "second") + &row("assistant", "a1", "two") + "{\"type\":\"last-prompt\",\"rewound\":true,\"leafUuid\":\"a0\"}\n";
        let (from, size) = (first.len() as u64, (first.len() + then.len()) as u64);
        let (mut transcript, mut history) = (Transcript::default(), ChatHistory::default());
        transcript.seed_bytes(0, from, first.into_bytes());
        history.update(&transcript);
        transcript.push_live(crate::network::said_frame("u1", "second", &[]));
        transcript.push_live(serde_json::json!({"type": "_note", "text": "told live"}));
        history.update(&transcript);
        assert_eq!(history.blocks.len(), 4);
        transcript.seed_bytes(from, size, then.into_bytes());
        history.update(&transcript);
        assert!(matches!(&history.blocks[..], [ChatBlock::User(u), ChatBlock::Reply(r)] if u == "first" && &**r == "one"), "{:?}", history.blocks);
    }

    #[test]
    fn a_revert_to_before_whats_been_read_cuts_all_that_has() {
        let row = |kind: &str, id: &str, text: &str| format!("{}\n", serde_json::json!({"type": kind, "uuid": id, "message": {"id": id, "role": kind, "content": text}}));
        let first = row("user", "u0", "first") + &row("assistant", "a0", "one");
        let then = row("assistant", "a1", "two") + "{\"type\":\"last-prompt\",\"rewound\":true,\"leafUuid\":\"a0\"}\n" + &row("user", "u2", "instead");
        let (from, size) = (first.len() as u64, (first.len() + then.len()) as u64);
        let (mut transcript, mut history) = (Transcript::default(), ChatHistory::default());
        // (from the end of the line before: that one's left out)
        transcript.seed_bytes(from - 1, size, format!("\n{then}").into_bytes());
        history.update(&transcript);
        assert!(matches!(&history.blocks[..], [ChatBlock::User(u)] if u == "instead"), "{:?}", history.blocks);
        assert!(history.starts_partway());
        transcript.seed_bytes(0, size, first.into_bytes());
        history.update(&transcript);
        assert!(matches!(&history.blocks[..], [ChatBlock::User(_), ChatBlock::Reply(r), ChatBlock::User(u)] if &**r == "one" && u == "instead"), "{:?}", history.blocks);
        assert!(!history.starts_partway());
    }

    #[test]
    fn a_message_said_here_can_be_reverted_once_its_transcript_has_it() {
        // (BaudeInternal#698: shown as said, then its transcript's copy left out; its block given the record's uuid)
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"user","uuid":"u0","message":{"role":"user","content":"from before"}}"#,
            r#"{"type":"assistant","uuid":"a0","message":{"id":"m0","role":"assistant","content":[{"type":"text","text":"ok"}]}}"#,
            r#"{"type":"_said","uuid":"u1","message":{"role":"user","content":"said here"}}"#,
            r#"{"type":"_said","uuid":"l1","_local":true,"message":{"role":"user","content":"one\n\ntwo"}}"#,
        ] {
            transcript.push_live(serde_json::from_str(row).unwrap());
        }
        assert_eq!(ChatHistory::read(&transcript).user_uuids(), [Some("u0".into()), None, None]);
        transcript.push_live(serde_json::from_str(r#"{"type":"user","uuid":"u1","message":{"role":"user","content":"said here"}}"#).unwrap());
        transcript.push_live(serde_json::from_str(r#"{"type":"user","uuid":"h2","message":{"role":"user","content":"one\n\ntwo"}}"#).unwrap());
        assert_eq!(ChatHistory::read(&transcript).user_uuids(), [Some("u0".into()), Some("u1".into()), Some("h2".into())]);
    }

    #[test]
    fn a_message_said_here_can_be_reverted_once_its_turns_over() {
        let mut transcript = Transcript::default();
        let mut after = |row: &str| {
            transcript.push_live(serde_json::from_str(row).unwrap());
            ChatHistory::read(&transcript)
        };
        assert_eq!(after(r#"{"type":"_said","uuid":"u1","message":{"role":"user","content":"first"}}"#).user_uuids(), [None]);
        after(r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","role":"assistant","content":[{"type":"text","text":"ok"}]}}"#);
        // (said while it's answered: not known to be in the transcript till the turn that takes it is over)
        after(r#"{"type":"_said","uuid":"u2","message":{"role":"user","content":"second"}}"#);
        let result = r#"{"type":"result","subtype":"success","is_error":false,"result":"ok"}"#;
        assert_eq!(after(result).user_uuids(), [Some("u1".into()), None]);
        let over = after(result);
        assert_eq!(over.user_uuids(), [Some("u1".into()), Some("u2".into())]);
        // (its transcript's copy, come later, isn't shown again)
        let copied = after(r#"{"type":"user","uuid":"u2","message":{"role":"user","content":"second"}}"#);
        assert_eq!((copied.blocks.len(), copied.ended), (over.blocks.len(), 2));
    }

    #[test]
    fn a_send_nows_messages_said_here_are_shown_once_through_their_hosts_word_and_transcript() {
        // (BaudeInternal#694: one sent now, its host's word of it by its uuid; two joined, by their text)
        let users = |rows: &[&str]| {
            let mut transcript = Transcript::default();
            for row in rows {
                transcript.push_live(serde_json::from_str(row).unwrap());
            }
            ChatHistory::read(&transcript)
                .blocks
                .into_iter()
                .filter_map(|b| match b { ChatBlock::User(t) => Some(t), _ => None })
                .collect::<Vec<_>>()
        };
        let one = r#"{"type":"_said","uuid":"q1","message":{"role":"user","content":"look again"}}"#;
        let joined = r#"{"type":"_said","uuid":"l1","_local":true,"message":{"role":"user","content":"first\n\nsecond"}}"#;
        let host_word = r#"{"type":"_said","uuid":"h1","message":{"role":"user","content":"first\n\nsecond"}}"#;
        let transcript_copy = r#"{"type":"user","uuid":"h1","message":{"role":"user","content":"first\n\nsecond"}}"#;
        assert_eq!(users(&[one, one]), ["look again"]);
        assert_eq!(users(&[joined, host_word, transcript_copy]), ["first\n\nsecond"]);
        assert_eq!(users(&[joined, transcript_copy]), ["first\n\nsecond"]);
        // (its host's word come first: the one said here left out)
        assert_eq!(users(&[host_word, joined, transcript_copy]), ["first\n\nsecond"]);
    }

    #[test]
    fn host_echo_and_queue_attachment_keep_the_committed_revert_target() {
        let local = serde_json::json!({"type":"_said","_local":true,"uuid":"temporary","message":{"content":"joined"}});
        let host = serde_json::json!({"type":"_said","uuid":"real","message":{"content":"joined"}});
        let queued = serde_json::json!({"type":"attachment","uuid":"event","attachment":{"type":"queued_command","source_uuid":"real","prompt":"joined"}});
        for frames in [vec![local.clone(), host.clone()], vec![host.clone(), queued.clone()], vec![queued.clone()], vec![local, queued]] {
            let mut t = Transcript::default();
            let mut h = ChatHistory::default();
            for frame in frames {
                t.push_live(frame);
                h.update(&t);
            }
            assert!(h.shows_turn("real"));
            assert!(!h.shows_turn("other"));
            let committed = t.live.iter().any(|frame| frame.read::<Value>().unwrap()["type"] == "attachment");
            assert_eq!(h.user_uuids(), [committed.then(|| "real".to_owned())]);
            assert_eq!(ChatHistory::read(&t).user_uuids(), h.user_uuids());
            for id in ["real", "real", "other"] {
                t.push_live(serde_json::json!({"type":"user","uuid":id,"message":{"role":"user","content":"joined"}}));
                h.update(&t);
            }
            assert_eq!(h.user_uuids(), [Some("real".into()), Some("other".into())]);
            h.rewind(Some("real"));
            assert_eq!(h.user_uuids(), [Some("real".into())]);
        }
    }

    #[test]
    fn an_image_a_tool_read_is_kept_with_its_call() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let mut transcript = Transcript::default();
        for row in [
            r#"{"type":"assistant","uuid":"a1","message":{"id":"m1","content":[{"type":"tool_use","id":"t1","name":"Read","input":{"file_path":"/tmp/x.png"}}]}}"#,
            // ("iVBORw==" is the PNG signature's first bytes, base64)
            r#"{"type":"user","uuid":"r1","message":{"content":[{"type":"tool_result","tool_use_id":"t1","content":[{"type":"image","source":{"type":"base64","media_type":"image/png","data":"iVBORw=="}}]}]}}"#,
        ] {
            transcript.push_live(v(row));
        }
        let history = ChatHistory::read(&transcript);
        let Some(ChatBlock::Tool(tool)) = history.blocks.iter().find(|b| matches!(b, ChatBlock::Tool(_))) else {
            panic!("no tool call: {:?}", history.blocks)
        };
        assert_eq!(tool.images.len(), 1);
        assert_eq!(tool.images[0].media_type, "image/png");
        assert_eq!(&tool.images[0].data[..4], b"\x89PNG");
    }

    #[test]
    fn a_turns_calls_are_told_changed_as_their_output_comes_and_their_turn_ends() {
        let v = |s: &str| -> Value { serde_json::from_str(s).unwrap() };
        let turn = |k: &str| -> Vec<String> {
            vec![
                format!(r#"{{"type":"system","subtype":"init","uuid":"i{k}"}}"#),
                format!(
                    r#"{{"type":"stream_event","event":{{"type":"message_start","message":{{"id":"m1{k}"}}}}}}"#
                ),
                format!(
                    r#"{{"type":"stream_event","event":{{"type":"content_block_start","index":0,"content_block":{{"type":"tool_use","id":"t1{k}","name":"mcp__emission__navigate","input":{{}}}}}}}}"#
                ),
                format!(
                    r#"{{"type":"assistant","uuid":"a{k}","message":{{"id":"m1{k}","content":[{{"type":"tool_use","id":"t1{k}","name":"Bash","input":{{"command":"sleep"}}}},{{"type":"tool_use","id":"t2{k}","name":"mcp__multiplex__read","input":{{}}}}]}}}}"#
                ),
                format!(
                    r#"{{"type":"user","uuid":"r{k}","message":{{"content":[{{"type":"tool_result","tool_use_id":"t1{k}","content":[{{"type":"text","text":"ok"}}]}}]}}}}"#
                ),
                format!(
                    r#"{{"type":"assistant","uuid":"d{k}","message":{{"id":"m2{k}","content":[{{"type":"text","text":"Done here."}}]}}}}"#
                ),
                format!(
                    r#"{{"type":"result","uuid":"e{k}","subtype":"success","result":"Done here."}}"#
                ),
            ]
        };
        let mut transcript = Transcript::default();
        transcript.push_live(v(
            r#"{"type":"_said","uuid":"s2","message":{"role":"user","content":"second"}}"#,
        ));
        let mut history = ChatHistory::read(&transcript);
        let mut touched = BTreeSet::new();
        for row in turn("2") {
            transcript.push_live(v(&row));
            history.update(&transcript);
            touched.extend(history.touched.iter().copied());
        }
        // (the calls changed in place: their output came, their turn ended: told, for a view to draw them again)
        assert!(touched.contains(&1) && touched.contains(&2), "{touched:?}");
        let tools: Vec<_> = history
            .blocks
            .iter()
            .filter_map(|b| {
                if let ChatBlock::Tool(t) = b {
                    Some((t.id.clone(), t.output.clone(), t.running()))
                } else {
                    None
                }
            })
            .collect();
        assert!(tools.iter().all(|t| !t.2), "{tools:?}");
        assert_eq!(tools[0].1.as_deref(), Some("ok"));
    }
}

#[cfg(test)]
mod paging_bench {
    use super::*;
    use crate::state::{Transcript, TranscriptChunk};

    /// Older pages arriving in front (each a read again from the start, replaying kept pages) give exactly what
    /// reading the whole transcript does: a call in one page, its result in a later one; a line cut across pages.
    #[test]
    fn older_pages_replayed_read_as_the_whole() {
        let mut text = String::new();
        for i in 0..30 {
            text.push_str(&format!(r#"{{"type":"user","uuid":"u{i}","message":{{"role":"user","content":"question {i}"}}}}"#));
            text.push('\n');
            text.push_str(&format!(r#"{{"type":"assistant","uuid":"a{i}","message":{{"role":"assistant","content":[{{"type":"text","text":"answer {i}"}},{{"type":"tool_use","id":"t{i}","name":"Bash","input":{{"command":"echo {i}"}}}}]}}}}"#));
            text.push('\n');
            text.push_str(&format!(r#"{{"type":"user","uuid":"r{i}","message":{{"role":"user","content":[{{"type":"tool_result","tool_use_id":"t{i}","content":"{i}"}}]}}}}"#));
            text.push('\n');
        }
        let bytes = text.as_bytes();
        let whole = Transcript {
            size: bytes.len() as u64,
            chunks: [(0, TranscriptChunk { offset: 0, next: bytes.len() as u64, size: bytes.len() as u64, bytes: bytes.into() })].into(),
            ..Transcript::default()
        };
        let want = format!("{:?}", ChatHistory::read(&whole).blocks);
        // (pages of 700 bytes from the end back, cut anywhere: lines split across them)
        let mut transcript = Transcript { size: bytes.len() as u64, ..Transcript::default() };
        let mut history = ChatHistory::default();
        let mut end = bytes.len();
        while end > 0 {
            let from = end.saturating_sub(700);
            transcript.chunks.insert(from as u64, TranscriptChunk { offset: from as u64, next: end as u64, size: bytes.len() as u64, bytes: bytes[from..end].into() });
            history.update(&transcript);
            end = from;
        }
        assert!(history.rebuilds > 3, "read again from the start as older pages came");
        assert_eq!(format!("{:?}", history.blocks), want);
    }

    /// Older pages arriving one by one, as paging up delivers them, on a big real transcript (BAUDE_BENCH_TRANSCRIPT):
    /// each update's time, and a plain JSON decode of the same lines for comparison.
    #[test]
    #[ignore = "reads a transcript on this machine"]
    fn older_pages_one_by_one() {
        let Ok(path) = std::env::var("BAUDE_BENCH_TRANSCRIPT") else { return };
        let all = std::fs::read(path).unwrap();
        const PAGE: usize = 256 * 1024;
        let most: usize = std::env::var("BAUDE_BENCH_MB").ok().and_then(|v| v.parse().ok()).unwrap_or(12) * 1024 * 1024;
        let start = all.len().saturating_sub(most);
        let start = start + all[start..].iter().position(|b| *b == b'\n').map_or(0, |i| i + 1);
        let bytes = &all[start..];
        // (pages from the end back, each starting on a line)
        let mut cuts = vec![bytes.len()];
        let mut at = bytes.len();
        while at > 0 {
            let want = at.saturating_sub(PAGE);
            // (back to the start of the line want is in: a line longer than a page, a picture's, stays whole)
            let cut = bytes[..want].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
            if cut >= at { break; }
            cuts.push(cut);
            at = cut;
        }
        let mut transcript = Transcript { size: bytes.len() as u64, ..Transcript::default() };
        let mut history = ChatHistory::default();
        let began = std::time::Instant::now();
        for w in cuts.windows(2) {
            let (end, from) = (w[0], w[1]);
            transcript.chunks.insert(from as u64, TranscriptChunk { offset: from as u64, next: end as u64, size: bytes.len() as u64, bytes: bytes[from..end].into() });
            let t = std::time::Instant::now();
            history.update(&transcript);
            eprintln!("page at {:>9}: {:>6.1} ms, {} blocks", from, t.elapsed().as_secs_f64() * 1e3, history.blocks.len());
        }
        eprintln!("all pages: {:.0} ms", began.elapsed().as_secs_f64() * 1e3);
        let t = std::time::Instant::now();
        let n = bytes.split(|b| *b == b'\n').filter(|l| serde_json::from_slice::<TranscriptRow>(l).is_ok()).count();
        eprintln!("decode only, once: {:.1} ms for {n} rows", t.elapsed().as_secs_f64() * 1e3);
        let rows: Vec<TranscriptRow> = bytes.split(|b| *b == b'\n').filter_map(|l| serde_json::from_slice(l).ok()).collect();
        let t = std::time::Instant::now();
        let mut h = ChatHistory::default();
        for row in rows {
            h.take(row, false);
        }
        eprintln!("take only, once: {:.1} ms", t.elapsed().as_secs_f64() * 1e3);
    }
}

#[cfg(test)]
mod callbot_replay {
    //! The Call Bot transcript (BaudeInternal, 2026-12-17: "a boatload of duplicated messages") read every way a window
    //! reads one: whole, tail first, forward in chunks, live then from disk, across attaches again.
    use super::*;
    use crate::state::Transcript;
    use std::collections::HashMap;

    const PATH: &str = "/tmp/callbot.jsonl";

    fn said(h: &ChatHistory) -> Vec<String> {
        h.blocks
            .iter()
            .filter_map(|b| match b {
                ChatBlock::User(t) | ChatBlock::Reply(t) => Some(t.chars().take(80).collect()),
                _ => None,
            })
            .collect()
    }

    fn dups(h: &ChatHistory, base: &[String]) -> Vec<String> {
        let mut want: HashMap<&String, i32> = HashMap::new();
        for s in base {
            *want.entry(s).or_default() += 1;
        }
        let mut got: HashMap<String, i32> = HashMap::new();
        for s in said(h) {
            *got.entry(s).or_default() += 1;
        }
        let mut out: Vec<String> = got
            .into_iter()
            .filter(|(s, n)| *n > *want.get(s).unwrap_or(&0))
            .map(|(s, n)| format!("{n}x {s}"))
            .collect();
        out.sort();
        out
    }

    fn file() -> Option<Vec<u8>> {
        std::fs::read(PATH).ok()
    }

    #[test]
    #[ignore]
    fn callbot_every_way() {
        let Some(bytes) = file() else { return };
        let size = bytes.len() as u64;
        let mut whole = Transcript::default();
        whole.seed_bytes(0, size, bytes.clone());
        let base_h = ChatHistory::read(&whole);
        let base = said(&base_h);
        eprintln!("baseline: {} blocks, {} said", base_h.blocks.len(), base.len());

        // tail first, then pages back
        let mut t = Transcript::default();
        let mut h = ChatHistory::default();
        let mut from = size.saturating_sub(128 * 1024);
        t.seed_bytes(from, size, bytes[from as usize..].to_vec());
        h.update(&t);
        while from > 0 {
            let held = t.held().unwrap().0;
            let start = held.saturating_sub(512 * 1024);
            t.seed_bytes(start, size, bytes[start as usize..held as usize].to_vec());
            h.update(&t);
            from = t.held().unwrap().0;
            if from == held { break }
        }
        eprintln!("tail-first: {} blocks, dups {:?}", h.blocks.len(), dups(&h, &base));
        let tools = |h: &ChatHistory| -> Vec<String> {
            h.blocks.iter().filter_map(|b| match b {
                ChatBlock::Tool(t) => Some(format!("{} out:{} img:{}", t.id, t.output.is_some(), t.images.len())),
                _ => None,
            }).collect()
        };
        let base_tools = tools(&base_h);
        let lost: Vec<_> = tools(&h).into_iter().zip(&base_tools).filter(|(a, b)| a != *b).map(|(a, b)| format!("{a} (whole: {b})")).collect();
        eprintln!("tail-first tools differing: {lost:?}");
        // tail first while the end grows: the last 200 lines come after, as the file grows, between older pages
        let lines_at: Vec<u64> = std::iter::once(0).chain(bytes.iter().enumerate().filter(|(_, b)| **b == b'\n').map(|(i, _)| i as u64 + 1)).collect();
        let cut = lines_at[lines_at.len() - 200];
        let mut t = Transcript::default();
        let mut h = ChatHistory::default();
        let mut end = cut;
        let from = end.saturating_sub(128 * 1024);
        t.seed_bytes(from, end, bytes[from as usize..end as usize].to_vec());
        h.update(&t);
        let mut grow = lines_at.len() - 200;
        loop {
            // (the file grows by 10 lines)
            if grow + 10 < lines_at.len() {
                let next = lines_at[grow + 10];
                t.seed_bytes(end, next, bytes[end as usize..next as usize].to_vec());
                h.update(&t);
                end = next;
                grow += 10;
            }
            let held = t.held().unwrap().0;
            if held == 0 { break }
            let start = held.saturating_sub(512 * 1024);
            t.seed_bytes(start, end, bytes[start as usize..held as usize].to_vec());
            h.update(&t);
        }
        if end < size {
            t.seed_bytes(end, size, bytes[end as usize..].to_vec());
            h.update(&t);
        }
        let lost: Vec<_> = tools(&h).into_iter().zip(&base_tools).filter(|(a, b)| a != *b).map(|(a, b)| format!("{a} (whole: {b})")).collect();
        eprintln!("tail-first growing: {} blocks, tools differing: {lost:?}", h.blocks.len());
        assert!(lost.is_empty(), "growing");
        // as the host reads it (state.rs read_lines): limit bytes, read on past it till a newline, cut to the last
        let host_page = |file: &[u8], offset: u64, limit: u64| -> (u64, Vec<u8>) {
            let size = file.len() as u64;
            let mut end = offset;
            loop {
                let to = (end + limit).min(size);
                let got = &file[end as usize..to as usize];
                end = to;
                if got.is_empty() || got.contains(&b'\n') || end - offset >= (64 << 20) { break }
            }
            let data = &file[offset as usize..end as usize];
            let keep = data.iter().rposition(|b| *b == b'\n').map_or(0, |n| n + 1);
            (size, data[..keep].to_vec())
        };
        for (grow_by, fixed) in [(0usize, false), (0, true), (10, true)] {
            let mut t = Transcript::default();
            let mut h = ChatHistory::default();
            let mut len = lines_at[lines_at.len() - 200] as usize;
            let mut grow = lines_at.len() - 200;
            // (opened: read_chat_from(size - 128 KB), 1 MB at a time)
            let read_from = |t: &mut Transcript, h: &mut ChatHistory, len: usize, mut at: u64| loop {
                let (size, data) = host_page(&bytes[..len], at, 1 << 20);
                let next = at + data.len() as u64;
                t.seed_bytes(at, size, data);
                h.update(t);
                if !(next < size && next > at) { break }
                at = next;
            };
            read_from(&mut t, &mut h, len, (len as u64).saturating_sub(128 * 1024));
            loop {
                if grow_by > 0 && grow + grow_by < lines_at.len() {
                    let end = t.held().unwrap().1;
                    grow += grow_by;
                    len = lines_at[grow] as usize;
                    read_from(&mut t, &mut h, len, end);
                }
                let before = t.held().unwrap().0;
                if before == 0 { break }
                // (chat.rs read_chat_before: on up to `before`, a page its host ended short of it)
                let mut start = before.saturating_sub(512 * 1024);
                while start < before {
                    let (size, data) = host_page(&bytes[..len], start, before - start);
                    let next = start + data.len() as u64;
                    t.seed_bytes(start, size, data);
                    h.update(&t);
                    if next <= start || !fixed { break }
                    start = next;
                }
                if t.held().unwrap().0 == before {
                    eprintln!("stuck at {before}");
                    break;
                }
            }
            let end = t.held().unwrap().1;
            read_from(&mut t, &mut h, bytes.len(), end);
            let lost: Vec<_> = tools(&h).into_iter().zip(&base_tools).filter(|(a, b)| a != *b).map(|(a, b)| format!("{a} (whole: {b})")).collect();
            eprintln!("as the host pages it (growing by {grow_by}, read on to before: {fixed}): {} blocks, tools differing: {lost:?}, said same: {}", h.blocks.len(), said(&h) == base);
            if fixed {
                assert!(lost.is_empty() && h.blocks.len() == base_h.blocks.len() && said(&h) == base, "as the host pages it");
            }
        }

        assert_eq!(said(&h), base, "growing");

        assert_eq!(said(&h), base, "tail first");

        // forward chunks of 1 MB
        let mut t = Transcript::default();
        let mut h = ChatHistory::default();
        let mut at = 0;
        while at < size {
            let end = (at + (1 << 20)).min(size);
            t.seed_bytes(at, size, bytes[at as usize..end as usize].to_vec());
            h.update(&t);
            at = end;
        }
        assert_eq!(said(&h), base, "forward");

        // live then disk: lines up to k on disk, k..m live, then attach again (live cleared) and the rest from disk
        let lines: Vec<&[u8]> = bytes.split_inclusive(|b| *b == b'\n').collect();
        for (k, m, local) in [(290, 420, false), (600, 1060, false), (1200, 1260, false), (290, 420, true), (600, 1060, true), (1200, 1260, true), (1340, 1381, false)] {
            let m = m.min(lines.len());
            let off = |i: usize| lines[..i].iter().map(|l| l.len() as u64).sum::<u64>();
            let (ok, om) = (off(k), off(m));
            let mut t = Transcript::default();
            let mut h = ChatHistory::default();
            t.seed_bytes(0, ok, bytes[..ok as usize].to_vec());
            h.update(&t);
            for l in &lines[k..m] {
                let v: Value = serde_json::from_slice(l).unwrap();
                // (a message sent mid-turn: its _said as this window sent it, before the transcript keeps it)
                if v["type"] == "attachment" && v["attachment"]["type"] == "queued_command" && v["attachment"]["commandMode"] == "prompt" {
                    let uuid = v["attachment"]["source_uuid"].clone();
                    let frame = if local {
                        serde_json::json!({"type":"_said","uuid":format!("local-{uuid}"),"_local":true,"message":{"role":"user","content":v["attachment"]["prompt"].clone()}})
                    } else {
                        serde_json::json!({"type":"_said","uuid":uuid,"message":{"role":"user","content":v["attachment"]["prompt"].clone()}})
                    };
                    t.push_live(frame);
                    h.update(&t);
                    // (and the transcript's copy, as it's kept)
                    t.push_live(v);
                    h.update(&t);
                    continue;
                }
                t.push_live(v);
                h.update(&t);
            }
            // the disk catching up while still attached
            t.seed_bytes(ok, om, bytes[ok as usize..om as usize].to_vec());
            h.update(&t);
            let d1 = dups(&h, &base);
            // attach again: live cleared, the rest from disk
            t.clear_live();
            t.seed_bytes(om, size, bytes[om as usize..].to_vec());
            h.update(&t);
            let d2 = dups(&h, &base);
            // and once more (another reconnect, or an older page come: read again from the start)
            t.clear_live();
            h.update(&t);
            let d3 = dups(&h, &base);
            eprintln!("live at {k}..{m} (local {local}): attached dups {d1:?}; after attach again {d2:?}; again {d3:?}");
            assert!(d1.is_empty() && d2.is_empty() && d3.is_empty(), "live at {k}");
        }
    }
}
