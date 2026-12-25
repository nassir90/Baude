//! Signal's reader: a model session (Claude Code, Sonnet by default) that reads the chat
//! in order, part by part, like a person following along, and decides what each name in each reply points at, with
//! Signal's lookups as its tools (known, lookup, kube, schema, decide) served over MCP: the frontend's own binary,
//! run with --signal-mcp SOCKET, relays them (mcp_relay) to the socket this listens on (serve). Its decisions are
//! checked (the reply writes the name; a linked path exists) and kept per reply; links follow them. Its spending is
//! capped.

#[cfg(unix)]
use crate::copy::say;
use std::os::unix::net::{UnixListener, UnixStream};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, Weak},
};

use serde::{Deserialize, Serialize};
// Arbitrary JSON tool inputs, MCP arguments, and JSON-RPC request ids.
use serde_json::Value;

use super::{Signal, names, now};

/// A decision about a name in a reply (REF_DECISION_FIELDS).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Decision {
    pub message: String,
    pub surface: String,
    pub verdict: String,
    pub kind: Option<String>,
    pub path: Option<String>,
    pub line: Option<i64>,
    pub role: Option<String>,
    pub note: Option<String>,
    pub why: Option<String>,
}

/// One content block from an assistant message in the reader's stream-json output.
#[derive(Clone, Debug, PartialEq)]
pub enum AssistantBlock {
    Text(String),
    ToolUse {
        id: String,
        name: String,
        /// Arbitrary tool-call JSON input from Claude Code's stream-json.
        input: Value,
    },
}

/// One tool_result block from a user message in the reader's stream-json output.
#[derive(Clone, Debug, PartialEq)]
pub struct ToolResultBlock {
    pub tool_use_id: String,
    pub text: String,
    pub is_error: bool,
}

/// One accepted decision shown in the reader's glossary line.
#[derive(Clone, Debug, PartialEq)]
pub struct GlossaryRow {
    pub surface: String,
    pub kind: Option<String>,
    pub verdict: String,
}

/// Typed payload for an entry of the reader's chat (`Entry`).
#[derive(Clone, Debug, PartialEq)]
pub enum EntryContent {
    Part(String),
    Done(String),
    Refused(String),
    Assistant(Vec<AssistantBlock>),
    Results(Vec<ToolResultBlock>),
    Glossary {
        rows: Vec<GlossaryRow>,
        rejected: usize,
    },
}

/// An entry of the reader's chat (reader_said): part (given), assistant (its message's content), results (its tool
/// calls' results), glossary (what the checks kept), done, refused.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub when: f64,
    pub content: EntryContent,
}

/// The reader's state, in Signal's.
#[derive(Default)]
pub struct ReaderState {
    pub model: String,
    pub budget: f64,
    pub cost: f64,
    /// The replies given to it so far (their texts and hashes, numbered from 1), and how many it's read.
    pub replies: Vec<(String, String)>,
    pub given: usize,
    /// The part being read: (k, a, b).
    pub part: Option<(usize, usize, usize)>,
    pub parts: usize,
    pub chat: Vec<Entry>,
    pub stopped: bool,
    pub decisions: BTreeMap<(String, String), Decision>,
    /// The names it searched for (not_in_code needs a search first).
    pub searched: std::collections::BTreeSet<String>,
    started: f64,
    /// The chat's events as last followed.
    pub events: Vec<Event>,
}

/// What the chat is made of, in order, as a reader of it sees it (signal_reader_events).
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    You(String),
    Call {
        id: String,
        name: String,
        /// Arbitrary tool-call JSON input from the chat transcript.
        input: Value,
    },
    Result {
        id: String,
        text: String,
    },
    Reply(String),
}

/// Known fields pulled out of an arbitrary tool-call JSON input for one-line summaries.
#[derive(Default, Deserialize)]
struct CallInputFields {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    file_path: Option<String>,
    #[serde(default)]
    notebook_path: Option<String>,
    #[serde(default)]
    offset: Option<i64>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    pattern: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    glob: Option<String>,
    #[serde(default)]
    command: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    subagent_type: Option<String>,
    #[serde(default)]
    decisions: Option<Vec<serde::de::IgnoredAny>>,
}

impl CallInputFields {
    // (input: a tool's own arguments, free form; only the fields named above are read)
    fn from_value(input: &Value) -> Self {
        serde_json::from_value(input.clone()).unwrap_or_default()
    }

    fn summary_arg(&self) -> Option<String> {
        self.name
            .as_deref()
            .or(self.pattern.as_deref())
            .or(self.command.as_deref())
            .or(self.file_path.as_deref())
            .map(str::to_owned)
    }
}

/// text cut to about limit characters, its start and end kept (_ref_trim).
fn trim(text: &str, limit: usize) -> String {
    let n = text.chars().count();
    if n <= limit {
        return text.to_owned();
    }
    let head: String = text.chars().take(limit * 7 / 10).collect();
    let tail: String = text.chars().skip(n - limit * 3 / 10).collect();
    format!(
        "{} […{} more…] {}",
        head.trim_end(),
        n - limit,
        tail.trim_start()
    )
}

/// A tool call in one line: its name and what it's about (_ref_call_line).
fn call_line(name: &str, input: &Value) -> String {
    let f = CallInputFields::from_value(input);
    fn str_or(v: &Option<String>) -> &str {
        v.as_deref().unwrap_or("")
    }
    let what = match name {
        "Read" | "Edit" | "Write" | "NotebookEdit" | "MultiEdit" => {
            let mut w = if str_or(&f.file_path).is_empty() {
                str_or(&f.notebook_path).to_owned()
            } else {
                str_or(&f.file_path).to_owned()
            };
            if f.offset.is_some() || f.limit.is_some() {
                w += &format!(" (from line {}", f.offset.unwrap_or(1));
                w += &f
                    .limit
                    .map(|l| format!(", {l} lines)"))
                    .unwrap_or_else(|| ")".into());
            }
            w
        }
        "Grep" => format!(
            "{:?}{}{}",
            str_or(&f.pattern),
            if str_or(&f.path).is_empty() {
                String::new()
            } else {
                format!(" in {}", str_or(&f.path))
            },
            if str_or(&f.glob).is_empty() {
                String::new()
            } else {
                format!(" ({})", str_or(&f.glob))
            }
        ),
        "Glob" => format!(
            "{}{}",
            str_or(&f.pattern),
            if str_or(&f.path).is_empty() {
                String::new()
            } else {
                format!(" in {}", str_or(&f.path))
            }
        ),
        "Bash" => str_or(&f.command).to_owned(),
        "Agent" | "Task" => format!(
            "{} ({})",
            str_or(&f.description),
            if str_or(&f.subagent_type).is_empty() {
                "general-purpose"
            } else {
                str_or(&f.subagent_type)
            }
        ),
        _ => input.to_string(),
    };
    format!(
        "{name}: {}",
        what.lines()
            .next()
            .unwrap_or("")
            .chars()
            .take(220)
            .collect::<String>()
    )
}

/// A part's events as its text (signal_reader_render, in full): your messages, Claude's calls with the start of
/// each result, its replies.
fn render(part: &[(usize, Event)]) -> String {
    let mut lines = Vec::new();
    let mut calls: BTreeMap<String, String> = BTreeMap::new();
    for (n, e) in part {
        match e {
            Event::You(t) => lines.push(format!("[you] {}", trim(t, 2500))),
            Event::Reply(t) => lines.push(format!("[reply {n}]\n{t}")),
            Event::Call { id, name, input } => {
                calls.insert(id.clone(), name.clone());
                lines.push(format!("[Claude → {}]", call_line(name, input)));
            }
            Event::Result { id, text } => {
                let limit = if matches!(calls.get(id).map(String::as_str), Some("Agent" | "Task")) {
                    1200
                } else {
                    900
                };
                let body: Vec<String> = trim(text, limit)
                    .lines()
                    .take(24)
                    .map(|l| format!("  | {l}"))
                    .collect();
                if !body.is_empty() {
                    lines.push(body.join("\n"));
                }
            }
        }
    }
    lines.join("\n")
}

impl ReaderState {
    pub fn busy(&self) -> bool {
        !self.stopped
            && (self.part.is_some() || (self.given < self.replies.len() && self.cost < self.budget))
    }

    /// Its mark, as a subagent's is (SignalPage.reader_state): running, error (its last call refused), interrupted
    /// (stopped partway), done.
    pub fn mark(&self, running: bool) -> &'static str {
        let last = self.chat.last().map(|e| &e.content);
        if running && self.busy() {
            return "running";
        }
        if matches!(last, Some(EntryContent::Refused(_))) {
            return "error";
        }
        if !matches!(last, Some(EntryContent::Done(_)) | None)
            || (self.cost >= self.budget && self.part.is_some())
            || (self.stopped && self.given < self.replies.len())
        {
            return "interrupted";
        }
        "done"
    }

    /// What its row says under its name (reader_line_text): the part it's on, else the last thing it did or said.
    pub fn line(&self) -> String {
        if let (true, Some((_, a, b))) = (self.busy(), self.part) {
            return say("signal.reading_replies", &[("a", a.to_string().into()), ("b", b.to_string().into())]);
        }
        for e in self.chat.iter().rev() {
            match &e.content {
                EntryContent::Part(t) | EntryContent::Done(t) | EntryContent::Refused(t) => {
                    return t.clone();
                }
                EntryContent::Assistant(blocks) => {
                    let said: Vec<&str> = blocks
                        .iter()
                        .filter_map(|b| match b {
                            AssistantBlock::Text(t) => Some(t.as_str()),
                            AssistantBlock::ToolUse { .. } => None,
                        })
                        .collect();
                    let said = said
                        .join(" ")
                        .split_whitespace()
                        .collect::<Vec<_>>()
                        .join(" ");
                    if !said.is_empty() {
                        return said;
                    }
                }
                EntryContent::Results(_) | EntryContent::Glossary { .. } => {}
            }
        }
        String::new()
    }

    /// What a name points at in a reply (Signal.decision): its own decision, else the nearest earlier reply's (a name
    /// means the same until the reader says otherwise), else a later one's.
    pub fn decision(&self, message: &str, surface: &str) -> Option<&Decision> {
        if let Some(d) = self
            .decisions
            .get(&(message.to_owned(), surface.to_owned()))
        {
            return Some(d);
        }
        let order: BTreeMap<&str, usize> = self
            .replies
            .iter()
            .enumerate()
            .map(|(i, (_, h))| (h.as_str(), i))
            .collect();
        let here = *order.get(message)?;
        self.decisions
            .values()
            .filter(|d| d.surface == surface)
            .filter_map(|d| order.get(d.message.as_str()).map(|i| (*i, d)))
            .min_by_key(|(i, _)| {
                if *i < here {
                    (0, here - i)
                } else {
                    (1, i - here)
                }
            })
            .map(|(_, d)| d)
    }

    fn said(&mut self, content: EntryContent) {
        self.chat.push(Entry {
            when: now(),
            content,
        });
        let cut = self.chat.len().saturating_sub(400);
        self.chat.drain(..cut);
    }
}

/// The reader's system prompt (SIGNAL_READER_INTRO, the replies-only form).
pub fn intro(root: &str) -> String {
    format!(
        "You are Baude's Signal reader. Baude shows a person an AI coding assistant's conversation (Claude Code) and \
turns the names in Claude's replies into links. You read the conversation in order, part by part, the way a person \
following along would, and decide for each reply which names in it a reader may want to jump to, and where each one \
points, in this repository ({root}).\n\nEach part has Claude's replies ([reply N]). After it: the names Baude's rules \
found in those replies, with the rules' answers.\n\nDecide every name in the part's replies a reader may want to \
open: files and folders, functions, classes, methods, fields, database tables and columns, constants, env vars, HTTP \
routes, config keys, Kubernetes and Helm objects, services and components, packages, commands, tests, commits, \
branches, PRs, external tools, and the tools Claude itself calls. Read every sentence: many of these are written in \
plain prose, without backticks. Every name gets a decision, including the ones that aren't in this repository: \
outside tools and products are not_in_code, why external, except well-known cloud and hosting providers, which need \
no decision; a name the conversation proposes that isn't written yet is proposed; one elsewhere is elsewhere.\n\n\
Tools:\n- mcp__signal__known: what Baude knows about names.\n- mcp__signal__lookup: search the repository for a name \
the way Baude's rules do.\n- mcp__signal__schema: the live database's tables.\n- mcp__signal__kube: the Kubernetes \
objects this repository defines.\n- Read, Grep, Glob and read-only Bash, to read the code yourself.\n- \
mcp__signal__decide: record your decisions for the part, all in one call; call it again to fix any it rejects. Each \
decision: reply (its number), name (exactly as the reply writes it), verdict (link, plain or not_in_code), and: for \
link, path (repository-relative), line, role and kind; for not_in_code, why (proposed, external, elsewhere, \
not_found); a short note on what it is, always. Work read-only and never repeat secrets. When the part's decisions \
are in, answer with one short line."
    )
}

#[derive(Serialize)]
struct JsonSchema {
    #[serde(rename = "type")]
    kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    required: Option<Vec<&'static str>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    properties: Option<BTreeMap<&'static str, JsonSchema>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    items: Option<Box<JsonSchema>>,
    #[serde(rename = "maxItems", skip_serializing_if = "Option::is_none")]
    max_items: Option<usize>,
    #[serde(rename = "enum", skip_serializing_if = "Option::is_none")]
    variants: Option<Vec<&'static str>>,
}

impl JsonSchema {
    fn scalar(kind: &'static str) -> Self {
        Self {
            kind,
            required: None,
            properties: None,
            items: None,
            max_items: None,
            variants: None,
        }
    }

    fn string_enum(variants: Vec<&'static str>) -> Self {
        Self {
            variants: Some(variants),
            ..Self::scalar("string")
        }
    }

    fn array(items: JsonSchema, max_items: usize) -> Self {
        Self {
            items: Some(Box::new(items)),
            max_items: Some(max_items),
            ..Self::scalar("array")
        }
    }

    fn object(
        required: Option<Vec<&'static str>>,
        props: impl IntoIterator<Item = (&'static str, JsonSchema)>,
    ) -> Self {
        Self {
            required,
            properties: Some(props.into_iter().collect()),
            ..Self::scalar("object")
        }
    }
}

/// An MCP tool definition exposed to the Signal reader.
#[derive(Serialize)]
pub struct McpToolDef {
    name: &'static str,
    description: &'static str,
    #[serde(rename = "inputSchema")]
    input_schema: JsonSchema,
}

/// The reader's tools, as Claude Code sees them (SIGNAL_READER_TOOLS).
pub fn tools() -> Vec<McpToolDef> {
    let decision_item = JsonSchema::object(
        Some(vec!["reply", "name", "verdict"]),
        [
            ("reply", JsonSchema::scalar("integer")),
            ("name", JsonSchema::scalar("string")),
            (
                "verdict",
                JsonSchema::string_enum(vec!["link", "plain", "not_in_code"]),
            ),
            ("kind", JsonSchema::scalar("string")),
            ("path", JsonSchema::scalar("string")),
            ("line", JsonSchema::scalar("integer")),
            ("role", JsonSchema::scalar("string")),
            (
                "why",
                JsonSchema::string_enum(vec!["proposed", "external", "elsewhere", "not_found"]),
            ),
            ("note", JsonSchema::scalar("string")),
        ],
    );
    vec![
        McpToolDef {
            name: "known",
            description: "What Baude knows about some names: the rules' answer (places, or why not found) and the decisions made for them in earlier replies.",
            input_schema: JsonSchema::object(
                Some(vec!["names"]),
                [
                    ("names", JsonSchema::array(JsonSchema::scalar("string"), 60)),
                    ("reply", JsonSchema::scalar("integer")),
                ],
            ),
        },
        McpToolDef {
            name: "lookup",
            description: "Search the repository for a name as Baude's rules do: files by the end of their path, definitions, env vars, HTTP routes, config keys, Kubernetes objects. Returns the matches.",
            input_schema: JsonSchema::object(
                Some(vec!["name"]),
                [
                    ("name", JsonSchema::scalar("string")),
                    ("kind", JsonSchema::scalar("string")),
                ],
            ),
        },
        McpToolDef {
            name: "schema",
            description: "The live databases' tables and their columns (read-only).",
            input_schema: JsonSchema::object(
                None,
                [
                    ("table", JsonSchema::scalar("string")),
                    ("column", JsonSchema::scalar("string")),
                ],
            ),
        },
        McpToolDef {
            name: "kube",
            description: "The Kubernetes objects this repository defines, each with its place; by name or part of one, kind or namespace.",
            input_schema: JsonSchema::object(
                None,
                [
                    ("name", JsonSchema::scalar("string")),
                    ("kind", JsonSchema::scalar("string")),
                    ("namespace", JsonSchema::scalar("string")),
                ],
            ),
        },
        McpToolDef {
            name: "decide",
            description: "Record decisions about names in replies. Each is checked: the reply must write the name, a linked path must exist, and not_in_code needs a search first. Returns what was kept and what was rejected, and why.",
            input_schema: JsonSchema::object(
                Some(vec!["decisions"]),
                [("decisions", JsonSchema::array(decision_item, 200))],
            ),
        },
    ]
}

/// Whether a Bash command only reads (ref_agent_bash_ok).
pub fn bash_ok(command: &str) -> bool {
    let cmd = regex::Regex::new(r"^\s*cd\s+[^;&|<>`$]+?\s*(&&|;)\s*")
        .unwrap()
        .replace(command, "")
        .into_owned();
    if regex::Regex::new(r"[;&><`\n]|\$\(|\s-(exec|execdir|delete|ok|fprint)\b|--output\b")
        .unwrap()
        .is_match(&cmd)
    {
        return false;
    }
    let mut parts = cmd.split('|').map(str::trim);
    let first = parts.next().unwrap_or("");
    let ok_first = regex::Regex::new(r"^(git\s+(log|show|grep|ls-files|ls-tree|rev-parse|branch|status|diff|cat-file|for-each-ref|blame|describe)|rg|grep|ls|wc|find|head|tail|cat|file|stat|tree)\b").unwrap();
    ok_first.is_match(first)
        && parts.all(|p| {
            regex::Regex::new(r"^(head|tail|wc|grep|sort|uniq|cut)\b")
                .unwrap()
                .is_match(p)
        })
}

fn money(x: f64) -> String {
    if x < 1. {
        format!("${x:.3}")
    } else {
        format!("${x:.2}")
    }
}

/// A running session: its stdin.
pub struct Session {
    _child: baude_children::Kept,
    stdin: ChildStdin,
}

/// A tool call relayed from the MCP server Claude Code runs to this process's socket.
#[derive(Clone, Default, Serialize, Deserialize)]
struct RelayAsk {
    #[serde(default)]
    name: String,
    /// The call's arguments, passed on unread from Claude Code's MCP request (decoded where they're served:
    /// `arguments_of`).
    #[serde(default)]
    arguments: Value,
    #[allow(dead_code)]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secret: Option<String>,
}

/// The socket the reader's tools are asked over, served by this process for one Signal.
#[cfg(unix)]
pub fn serve(signal: Weak<Signal>) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join(format!("baude-signal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("tools-{:x}.sock", signal.as_ptr() as usize));
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path).ok()?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let signal = signal.clone();
            std::thread::spawn(move || {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let asked: RelayAsk = serde_json::from_str(&line).unwrap_or_default();
                let answer = match signal.upgrade() {
                    Some(s) => s.tool(&asked.name, &line),
                    None => ToolReply::Error {
                        error: "Signal is gone".into(),
                    },
                };
                if let Ok(encoded) = serde_json::to_string(&answer) {
                    let mut out = &stream;
                    let _ = writeln!(out, "{encoded}");
                }
            });
        }
    });
    Some(path)
}

/// On non-Unix platforms, serve the reader's tools on an ephemeral loopback TCP port written into a file.
#[cfg(not(unix))]
pub fn serve(signal: Weak<Signal>) -> Option<PathBuf> {
    let dir = std::env::temp_dir().join(format!("baude-signal-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("tools-{:x}.port", signal.as_ptr() as usize));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").ok()?;
    let addr = listener.local_addr().ok()?;
    // (a loopback port anyone on the machine can reach: each call carries a secret from the port file, which is
    // in this user's own temp folder)
    let secret = uuid::Uuid::new_v4().simple().to_string();
    std::fs::write(&path, format!("{addr}\n{secret}")).ok()?;
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let signal = signal.clone();
            let secret = secret.clone();
            std::thread::spawn(move || {
                let mut line = String::new();
                let mut reader = BufReader::new(&stream);
                if reader.read_line(&mut line).is_err() {
                    return;
                }
                let asked: RelayAsk = serde_json::from_str(&line).unwrap_or_default();
                if asked.secret.as_deref() != Some(secret.as_str()) {
                    return;
                }
                let answer = match signal.upgrade() {
                    Some(s) => s.tool(&asked.name, &line),
                    None => ToolReply::Error {
                        error: "Signal is gone".into(),
                    },
                };
                if let Ok(encoded) = serde_json::to_string(&answer) {
                    let mut out = &stream;
                    let _ = writeln!(out, "{encoded}");
                }
            });
        }
    });
    Some(path)
}

fn relay_call(socket: &Path, payload: &RelayAsk) -> Option<String> {
    #[cfg(unix)]
    let mut s = UnixStream::connect(socket).ok()?;
    #[cfg(not(unix))]
    let (mut s, payload) = {
        let file = std::fs::read_to_string(socket).ok()?;
        let mut lines = file.lines();
        let (addr, secret) = (lines.next()?, lines.next()?);
        let mut payload = payload.clone();
        payload.secret = Some(secret.to_owned());
        (std::net::TcpStream::connect(addr.trim()).ok()?, payload)
    };
    let encoded = serde_json::to_string(&payload).ok()?;
    writeln!(s, "{encoded}").ok()?;
    let mut back = String::new();
    BufReader::new(s).read_line(&mut back).ok()?;
    Some(back)
}

/// A JSON-RPC id: a number or a string, sent back as it came.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
enum RpcId {
    Num(i64),
    Text(String),
}

#[derive(Deserialize)]
struct McpRpcIn {
    /// JSON-RPC 2.0 request id (none: a notification).
    id: Option<RpcId>,
    #[serde(default)]
    method: String,
    #[serde(default)]
    params: McpRpcParams,
}

#[derive(Default, Deserialize)]
struct McpRpcParams {
    #[serde(rename = "protocolVersion")]
    protocol_version: Option<String>,
    #[serde(default)]
    name: String,
    /// A tool call's arguments, passed on unread to this process's socket (RelayAsk's).
    #[serde(default)]
    arguments: Value,
}

#[derive(Serialize)]
struct EmptyObj {}

#[derive(Serialize)]
struct McpCapabilities {
    tools: EmptyObj,
}

#[derive(Serialize)]
struct McpServerInfo {
    name: &'static str,
    version: &'static str,
}

#[derive(Serialize)]
struct McpInitResult {
    #[serde(rename = "protocolVersion")]
    protocol_version: String,
    capabilities: McpCapabilities,
    #[serde(rename = "serverInfo")]
    server_info: McpServerInfo,
}

#[derive(Serialize)]
struct McpTextContent {
    #[serde(rename = "type")]
    kind: &'static str,
    text: String,
}

#[derive(Serialize)]
#[serde(untagged)]
enum McpResult {
    Initialize(McpInitResult),
    ToolsList { tools: Vec<McpToolDef> },
    ToolCall { content: Vec<McpTextContent> },
    Empty(EmptyObj),
}

#[derive(Serialize)]
struct McpRpcOut {
    jsonrpc: &'static str,
    id: RpcId,
    result: McpResult,
}

/// The MCP server Claude Code starts for the reader: initialize, tools/list, and each tools/call relayed to socket
/// (the frontends run this for --signal-mcp SOCKET, on stdio).
pub fn mcp_relay(socket: &Path) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<McpRpcIn>(&line) else {
            continue;
        };
        let id = msg.id;
        let result = match msg.method.as_str() {
            "initialize" => McpResult::Initialize(McpInitResult {
                protocol_version: msg
                    .params
                    .protocol_version
                    .unwrap_or_else(|| "2025-06-18".into()),
                capabilities: McpCapabilities { tools: EmptyObj {} },
                server_info: McpServerInfo {
                    name: "signal",
                    version: "1",
                },
            }),
            "tools/list" => McpResult::ToolsList { tools: tools() },
            "tools/call" => {
                let payload = RelayAsk {
                    name: msg.params.name,
                    arguments: msg.params.arguments,
                    secret: None,
                };
                let answer = relay_call(socket, &payload)
                    .unwrap_or_else(|| "{\"error\": \"Baude isn't answering\"}".into());
                McpResult::ToolCall {
                    content: vec![McpTextContent {
                        kind: "text",
                        text: answer.trim().to_owned(),
                    }],
                }
            }
            _ => {
                if id.is_none() {
                    continue; // (a notification)
                }
                McpResult::Empty(EmptyObj {})
            }
        };
        if let Some(id) = id
            && let Ok(encoded) = serde_json::to_string(&McpRpcOut {
                jsonrpc: "2.0",
                id,
                result,
            })
        {
            let _ = writeln!(stdout, "{encoded}");
            let _ = stdout.flush();
        }
    }
}

impl Signal {
    /// The chat's replies (in order) for the reader to read: what's new given to it as a part, once it's free.
    pub fn follow_replies(self: &Arc<Self>, replies: &[String]) {
        let events: Vec<Event> = replies.iter().map(|t| Event::Reply(t.clone())).collect();
        self.follow_chat(&events);
    }

    /// The chat shown, in order, as a person following along sees it (signal_reader_events: your messages, Claude's
    /// tool calls and their results, its replies): what's new given to the reader as a part, once it's free; and its
    /// tool cards' calls (the card's "Called N times").
    pub fn follow_chat(self: &Arc<Self>, events: &[Event]) {
        let start = {
            let mut st = self.state.lock().unwrap();
            st.chat_events = events.to_vec();
            if st.halted || !super::options().reader {
                return;
            }
            let r = &mut st.reader;
            if r.model.is_empty() {
                let settings = super::files::settings();
                r.model = settings.signal_model.unwrap_or_else(|| "sonnet".into());
                r.budget = settings.signal_budget.unwrap_or(5.);
            }
            let known: Vec<(String, String)> = events
                .iter()
                .filter_map(|e| match e {
                    Event::Reply(t) => Some((t.clone(), super::links::message_key(t))),
                    _ => None,
                })
                .collect();
            // (which replies come before which: what a name decided in one is in another)
            let moved = known.iter().map(|k| &k.1).ne(r.replies.iter().map(|k| &k.1));
            if known.len() < r.replies.len()
                || known.iter().zip(&r.replies).any(|(a, b)| a.1 != b.1)
            {
                r.given = 0; // (another chat's, or its start rewritten: read afresh)
            }
            r.replies = known;
            st.generation += u64::from(moved);
            let r = &mut st.reader;
            r.events = events.to_vec();
            r.part.is_none() && !r.stopped && r.given < r.replies.len() && r.cost < r.budget
        };
        if start {
            self.read_part();
        }
    }

    fn read_part(self: &Arc<Self>) {
        let (k, a, b, text, model) = {
            let mut st = self.state.lock().unwrap();
            let (a, b) = (st.reader.given + 1, st.reader.replies.len());
            // (the part's events: from after the reply read last to its last reply, numbered as the chat's replies)
            let mut part = Vec::new();
            let mut n = 0;
            for e in &st.reader.events {
                // (a reply is its own; what comes before it, your message and the calls, goes with it)
                let segment = if matches!(e, Event::Reply(_)) {
                    n += 1;
                    n
                } else {
                    n + 1
                };
                if segment > b {
                    break;
                }
                if segment >= a {
                    part.push((segment, e.clone()));
                }
            }
            let body = render(&part);
            // (the names Baude's rules found in its replies, with their answers: _job_reader_part)
            let mut lines = Vec::new();
            for (n, e) in &part {
                let Event::Reply(text) = e else { continue };
                let mut hints = BTreeMap::new();
                let cands = names::candidates(text, &[], &[], &mut hints);
                if cands.is_empty() {
                    continue;
                }
                let bits: Vec<String> = cands
                    .keys()
                    .take(30)
                    .map(|s| match st.refs.get(s) {
                        None => format!("`{s}` (not looked up)"),
                        Some(r) if r.status == "pending" => format!("`{s}` (not looked up)"),
                        Some(r) if r.status == "not_found" => {
                            format!(
                                "`{s}`: not found ({})",
                                r.reason
                                    .lines()
                                    .next()
                                    .unwrap_or("")
                                    .chars()
                                    .take(60)
                                    .collect::<String>()
                            )
                        }
                        Some(r) => {
                            let at = r
                                .locations
                                .first()
                                .map(|l| {
                                    format!(
                                        "{}{}",
                                        l.path,
                                        l.line.map(|n| format!(":{n}")).unwrap_or_default()
                                    )
                                })
                                .unwrap_or_default();
                            let many = if r.status == "ambiguous" {
                                format!("{} matches, first ", r.locations.len())
                            } else {
                                String::new()
                            };
                            format!("`{s}`: {many}{at}")
                                .trim_end_matches([':', ' '])
                                .to_owned()
                        }
                    })
                    .collect();
                lines.push(format!("- reply {n}: {}", bits.join("; ")));
            }
            let names_block = if lines.is_empty() {
                "Baude's rules found no backticked names here: the names are yours to find.\n"
                    .to_owned()
            } else {
                format!(
                    "The backticked names Baude's rules found (and the routes in code blocks), with their answers (decide what each means there; the names written in prose are yours to add):\n{}\n",
                    lines.join("\n")
                )
            };
            let r = &mut st.reader;
            r.parts += 1;
            let k = r.parts;
            let text = format!(
                "Part {k}: replies {a} to {b}.\n\n{body}\n\n{names_block}\nDecide every name in replies {a} to {b} with mcp__signal__decide."
            );
            r.part = Some((k, a, b));
            r.started = now();
            let total = r.replies.len();
            r.said(EntryContent::Part(say("signal.reading_part_of", &[("k", k.to_string().into()), ("a", a.to_string().into()), ("b", b.to_string().into()), ("total", total.to_string().into())])));
            (k, a, b, text, r.model.clone())
        };
        self.say_activity(Some(say("signal.reading_part", &[("model", (crate::models::unlisted_name(&model)).to_string().into()), ("k", k.to_string().into()), ("a", a.to_string().into()), ("b", b.to_string().into())])));
        let mut session = self.session.lock().unwrap();
        if session.is_none() {
            *session = self.spawn_reader(&model);
        }
        let sent = session.as_mut().is_some_and(|s| {
            let msg = ReaderUserMsg {
                kind: "user",
                message: ReaderUserBody {
                    role: "user",
                    content: &text,
                },
            };
            serde_json::to_string(&msg).ok().is_some_and(|encoded| {
                writeln!(s.stdin, "{encoded}")
                    .and_then(|_| s.stdin.flush())
                    .is_ok()
            })
        });
        if !sent {
            *session = None;
            drop(session);
            self.update(|st| {
                st.reader.part = None;
                st.reader.stopped = true;
                st.reader.said(EntryContent::Refused(
                    say("signal.reader_not_started", &[]),
                ));
            });
            self.say_activity(None);
        }
    }

    fn say_activity(&self, activity: Option<String>) {
        self.update(|st| st.activity = activity);
    }

    /// A Claude Code session as the reader (session_args): its instructions the system prompt, only the tools it
    /// uses, Signal's MCP server and no other.
    fn spawn_reader(self: &Arc<Self>, model: &str) -> Option<Session> {
        let socket = {
            let mut s = self.tools_socket.lock().unwrap();
            if s.is_none() {
                *s = serve(Arc::downgrade(self));
            }
            s.clone()?
        };
        let exe = std::env::current_exe().ok()?;
        let cfg = socket.with_extension("json");
        let mcp = McpConfigFile {
            mcp_servers: McpServers {
                signal: McpServerEntry {
                    command: exe,
                    args: vec![
                        "--signal-mcp".to_owned(),
                        socket.to_string_lossy().into_owned(),
                    ],
                },
            },
        };
        std::fs::write(&cfg, serde_json::to_string(&mcp).ok()?).ok()?;
        let agent = ReaderAgentsFlag {
            signal_reader: ReaderAgentSpec {
                description: "Baude Signal's reader: links the names in a chat's replies",
                prompt: intro(&self.root),
            },
        };
        let agent_json = serde_json::to_string(&agent).ok()?;
        let settings = ReaderSettingsFlag {
            auto_memory_enabled: false,
            disable_claude_ai_connectors: true,
        };
        let settings_json = serde_json::to_string(&settings).ok()?;
        let claude = std::env::var("BAUDE_CLAUDE")
            .ok()
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| "claude".into());
        let mut child = Command::new(claude)
            .args([
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--permission-prompt-tool",
                "stdio",
                "--model",
                model,
                "--no-session-persistence",
                "--mcp-config",
            ])
            .arg(&cfg)
            .args([
                "--strict-mcp-config",
                "--max-turns",
                "80",
                "--agents",
                &agent_json,
                "--agent",
                "signal-reader",
                "--tools",
                "Read,Grep,Glob,Bash",
                "--disable-slash-commands",
                "--setting-sources",
                "user",
                "--settings",
                &settings_json,
            ])
            .current_dir(&self.root)
            .envs([
                ("ENABLE_TOOL_SEARCH", "false"),
                ("CLAUDE_CODE_DISABLE_AUTO_MEMORY", "1"),
                ("ENABLE_CLAUDEAI_MCP_SERVERS", "false"),
                ("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC", "1"),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let stdin = child.stdin.take()?;
        let stdout = child.stdout.take()?;
        let weak = Arc::downgrade(self);
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let Some(signal) = weak.upgrade() else { return };
                if let Ok(msg) = serde_json::from_str::<ReaderStreamMsg>(&line) {
                    signal.on_reader(msg);
                }
            }
            if let Some(signal) = weak.upgrade() {
                *signal.session.lock().unwrap() = None;
                signal.update(|st| st.reader.part = None);
            }
        });
        Some(Session { _child: baude_children::Kept::new(child), stdin })
    }

    fn respond(&self, request_id: &str, response: PermissionResponse) {
        if let Some(s) = self.session.lock().unwrap().as_mut() {
            let msg = ControlResponseOut {
                kind: "control_response",
                response: ControlResponseInner {
                    subtype: "success",
                    request_id,
                    response,
                },
            };
            if let Ok(encoded) = serde_json::to_string(&msg) {
                let _ = writeln!(s.stdin, "{encoded}");
                let _ = s.stdin.flush();
            }
        }
    }

    /// A message of the reader's session (SignalReader.on_msg).
    fn on_reader(self: &Arc<Self>, msg: ReaderStreamMsg) {
        match msg.kind.as_str() {
            "assistant" if msg.parent_tool_use_id.is_none() => {
                let blocks: Vec<AssistantBlock> = match msg.message.and_then(|m| m.content) {
                    Some(StreamContent::Blocks(items)) => items
                        .into_iter()
                        .filter_map(|b| match b.kind.as_str() {
                            "text" => Some(AssistantBlock::Text(b.text)),
                            "tool_use" => Some(AssistantBlock::ToolUse {
                                id: b.id,
                                name: b.name,
                                input: b.input,
                            }),
                            _ => None,
                        })
                        .collect(),
                    _ => Vec::new(),
                };
                let call = blocks.iter().find_map(|b| match b {
                    AssistantBlock::ToolUse { name, input, .. } => {
                        let fields = CallInputFields::from_value(input);
                        let what = fields
                            .summary_arg()
                            .or_else(|| {
                                fields
                                    .decisions
                                    .as_ref()
                                    .map(|d| format!("{} decisions", d.len()))
                            })
                            .unwrap_or_default();
                        Some(format!(
                            "{} {}",
                            name.trim_start_matches("mcp__signal__"),
                            what.chars().take(70).collect::<String>()
                        ))
                    }
                    AssistantBlock::Text(_) => None,
                });
                self.update(|st| {
                    if let Some(call) = call {
                        let (model, k) = (
                            crate::models::unlisted_name(&st.reader.model),
                            st.reader.part.map_or(0, |p| p.0),
                        );
                        st.activity = Some(say("signal.reading_call", &[("model", model.to_string().into()), ("k", k.to_string().into()), ("call", call.to_string().into())]));
                    }
                    st.reader.said(EntryContent::Assistant(blocks));
                });
            }
            "user" => {
                let Some(StreamContent::Blocks(items)) = msg.message.and_then(|m| m.content) else {
                    return;
                };
                let results: Vec<ToolResultBlock> = items
                    .into_iter()
                    .filter(|b| b.kind == "tool_result")
                    .map(|b| ToolResultBlock {
                        tool_use_id: b.tool_use_id,
                        text: b.content.into_text(),
                        is_error: b.is_error,
                    })
                    .collect();
                self.update(|st| st.reader.said(EntryContent::Results(results)));
            }
            "control_request" => {
                let Some(req) = msg.request.filter(|r| r.subtype == "can_use_tool") else {
                    return;
                };
                let name = req.tool_name;
                let inp = req.input;
                let rid = msg.request_id.unwrap_or_default();
                let fields = CallInputFields::from_value(&inp);
                let ok = name.starts_with("mcp__signal__")
                    || matches!(name.as_str(), "Read" | "Grep" | "Glob" | "LS")
                    || (name == "Bash" && bash_ok(fields.command.as_deref().unwrap_or("")));
                let inp_str = inp.to_string();
                let kubeconfig = inp_str.contains("kube/config") || inp_str.contains("kubeconfig");
                if ok && !name.starts_with("mcp__signal__") && kubeconfig {
                    self.respond(
                        &rid,
                        PermissionResponse::Deny {
                            message: "Signal's reader doesn't read kubeconfig files (they hold cluster credentials): mcp__signal__kube lists their contexts' names, clusters and namespaces.",
                        },
                    );
                    self.update(|st| {
                        st.reader.said(EntryContent::Refused(format!(
                            "Refused: reading a kubeconfig ({name})"
                        )))
                    });
                } else if ok {
                    self.respond(&rid, PermissionResponse::Allow { updated_input: inp });
                } else {
                    self.respond(
                        &rid,
                        PermissionResponse::Deny {
                            message: "Signal's reader is read-only: use Grep, Glob, Read, read-only git commands, or the mcp__signal__ tools.",
                        },
                    );
                    let what = fields.command.unwrap_or(inp_str);
                    self.update(|st| {
                        st.reader.said(EntryContent::Refused(format!(
                            "Refused: {name} {}",
                            what.chars().take(100).collect::<String>()
                        )))
                    });
                }
            }
            "result" => {
                let total = msg.total_cost_usd.unwrap_or(0.);
                let more = self.update_with(|st| {
                    let r = &mut st.reader;
                    let delta = (total - r.cost).max(0.);
                    r.cost = r.cost.max(total);
                    if let Some((k, _a, b)) = r.part.take() {
                        r.given = b;
                        let took = now() - r.started;
                        let cost = r.cost;
                        r.said(EntryContent::Done(say("signal.part_read", &[("k", k.into()), ("s", format!("{took:.0}").into()), ("cost", money(delta).into()), ("total", money(cost).into())])));
                    }
                    st.activity = None;
                    !st.halted
                        && !st.reader.stopped
                        && st.reader.given < st.reader.replies.len()
                        && st.reader.cost < st.reader.budget
                });
                if more {
                    self.read_part();
                }
            }
            _ => {}
        }
    }

    /// One of the reader's tools answered (Signal._job_tool): its call as relayed (a RelayAsk's line), its arguments
    /// decoded as that tool takes them.
    pub fn tool(self: &Arc<Self>, name: &str, relayed: &str) -> ToolReply {
        match name {
            "known" => {
                let parsed: KnownArgs = arguments_of(relayed);
                let names: Vec<String> = parsed.names.into_iter().take(60).collect();
                self.with(|st| {
                    let number: BTreeMap<&str, usize> = st
                        .reader
                        .replies
                        .iter()
                        .enumerate()
                        .map(|(i, (_, h))| (h.as_str(), i + 1))
                        .collect();
                    let out: Vec<KnownNameOut> = names
                        .iter()
                        .map(|n| {
                            let key = names::key(n.trim_matches('`'));
                            let mut item = KnownNameOut {
                                name: n.clone(),
                                kind: None,
                                status: None,
                                places: None,
                                why: None,
                                decided: None,
                            };
                            if let Some(r) = st.refs.get(&key) {
                                item.kind = Some(r.kind.clone());
                                item.status = Some(r.status.clone());
                                item.places = Some(places(r, 5));
                                if !r.reason.is_empty() {
                                    item.why = Some(r.reason.clone());
                                }
                            }
                            let decided: Vec<KnownDecidedOut> = st
                                .reader
                                .decisions
                                .values()
                                .filter(|d| d.surface == key)
                                .take(4)
                                .map(|d| KnownDecidedOut {
                                    reply: number.get(d.message.as_str()).copied(),
                                    verdict: d.verdict.clone(),
                                    place: d.path.clone(),
                                    why: d.why.clone(),
                                    note: d.note.clone(),
                                })
                                .collect();
                            if !decided.is_empty() {
                                item.decided = Some(decided);
                            }
                            item
                        })
                        .collect();
                    ToolReply::Known { names: out }
                })
            }
            "lookup" => {
                let parsed: LookupArgs = arguments_of(relayed);
                let name = names::key(parsed.name.trim_matches('`'));
                if name.is_empty() {
                    return ToolReply::Error {
                        error: "no name".into(),
                    };
                }
                let kind = parsed
                    .kind
                    .as_deref()
                    .filter(|k| !k.is_empty())
                    .map(|k| match k {
                        "file" => "file",
                        "env" => "env",
                        "constant" => "constant",
                        "route" => "route",
                        "config" => "config",
                        "k8s" => "k8s",
                        "commit" => "commit",
                        "branch" => "branch",
                        _ => "symbol",
                    })
                    .or_else(|| names::kind(&name))
                    .unwrap_or("symbol");
                self.update(|st| {
                    st.reader.searched.insert(name.clone());
                });
                let mut repo = super::resolve::Repo::new(&self.folder);
                let r = repo.resolve(&name, kind, &[], &self.agents);
                ToolReply::Lookup(LookupOut {
                    name,
                    kind: r.kind.clone(),
                    status: r.status.clone(),
                    places: places(&r, 12),
                    why: (!r.reason.is_empty()).then_some(r.reason),
                })
            }
            "kube" => {
                let parsed: KubeArgs = arguments_of(relayed);
                let want = parsed.name.as_str();
                let mut repo = super::resolve::Repo::new(&self.folder);
                let r = repo.kube(want);
                let objects: Vec<KubeObjectOut> = r
                    .locations
                    .iter()
                    .map(|l| KubeObjectOut {
                        kind: l.role.clone(),
                        name: want.to_owned(),
                        place: format!("{}:{}", l.path, l.line.unwrap_or(1)),
                    })
                    .collect();
                ToolReply::Kube { objects }
            }
            "schema" => ToolReply::Error {
                error: "no live databases here".into(),
            },
            "decide" => self.decide(arguments_of(relayed)),
            other => ToolReply::Error {
                error: format!("no tool {other}"),
            },
        }
    }

    /// The reader's decisions, checked one by one, kept for their reply (_tool_decide).
    fn decide(self: &Arc<Self>, parsed: DecideArgs) -> ToolReply {
        let (mut kept, mut rejected, mut rows) = (0, Vec::new(), Vec::new());
        let replies: Vec<(String, String)> = self.with(|st| st.reader.replies.clone());
        for (i, d) in parsed.decisions.into_iter().enumerate() {
            let Some(n) = d.reply.and_then(|v| v.as_i64()) else {
                rejected.push(RejectedDecision {
                    i,
                    name: None,
                    why: "reply must be a number".into(),
                });
                continue;
            };
            let name = d
                .name
                .as_deref()
                .unwrap_or("")
                .trim()
                .trim_matches('`')
                .to_owned();
            let Some((text, message)) = replies.get((n - 1).max(0) as usize).filter(|_| n >= 1)
            else {
                rejected.push(RejectedDecision {
                    i,
                    name: Some(name),
                    why: format!("there is no reply {n}"),
                });
                continue;
            };
            let key = names::key(&name);
            let surface = if text.contains(&key) {
                key.clone()
            } else if let Some(at) = text.to_lowercase().find(&key.to_lowercase()) {
                text[at..at + key.len()].to_owned()
            } else {
                rejected.push(RejectedDecision {
                    i,
                    name: Some(name.clone()),
                    why: format!("reply {n} doesn't write {name:?}"),
                });
                continue;
            };
            let verdict = d.verdict.unwrap_or_default();
            let mut row = Decision {
                message: message.clone(),
                surface: surface.clone(),
                verdict: verdict.clone(),
                kind: d.kind.as_deref().map(|k| k.chars().take(20).collect()),
                note: d
                    .note
                    .as_deref()
                    .map(|t| t.lines().next().unwrap_or("").chars().take(160).collect()),
                ..Decision::default()
            };
            match verdict.as_str() {
                "link" => {
                    let raw_path = d.path.as_deref().unwrap_or("");
                    let rel = raw_path
                        .trim_start_matches("./")
                        .trim_start_matches(&format!("{}/", self.root))
                        .to_owned();
                    let full = Path::new(&self.root).join(&rel);
                    if rel.is_empty() || !full.exists() {
                        rejected.push(RejectedDecision {
                            i,
                            name: Some(name),
                            why: format!(
                                "{:?} isn't in this checkout ({}); not_in_code with why elsewhere, if it's somewhere else",
                                raw_path, self.root
                            ),
                        });
                        continue;
                    }
                    row.line = d.line.and_then(|v| v.as_i64()).filter(|_| full.is_file());
                    row.role = Some(d.role.unwrap_or_else(|| {
                        if full.is_dir() {
                            "folder".into()
                        } else {
                            "definition".into()
                        }
                    }));
                    row.path = Some(rel);
                }
                "not_in_code" => {
                    let why = d
                        .why
                        .as_deref()
                        .filter(|w| ["proposed", "external", "elsewhere", "not_found"].contains(w))
                        .unwrap_or("not_found");
                    let searched = self.with(|st| {
                        st.reader.searched.contains(&surface)
                            || st.refs.get(&surface).is_some_and(|r| r.status != "pending")
                    });
                    if why != "external" && !searched {
                        rejected.push(RejectedDecision {
                            i,
                            name: Some(name),
                            why: format!(
                                "search for {surface:?} first (lookup, or Grep): it may be in the code"
                            ),
                        });
                        continue;
                    }
                    row.why = Some(why.into());
                }
                "plain" => {
                    if names::kind(&surface).is_some()
                        && !names::cloud_provider(&surface)
                        && surface.contains(['_', '/', '.', '('])
                    {
                        rejected.push(RejectedDecision {
                            i,
                            name: Some(name),
                            why: format!(
                                "{surface:?} is written as code, not English: link it, or not_in_code"
                            ),
                        });
                        continue;
                    }
                }
                _ => {
                    rejected.push(RejectedDecision {
                        i,
                        name: Some(name),
                        why: "verdict is link, plain or not_in_code".into(),
                    });
                    continue;
                }
            }
            rows.push(row);
            kept += 1;
        }
        let n_rejected = rejected.len();
        if !rows.is_empty() {
            let glossary: Vec<GlossaryRow> = rows
                .iter()
                .map(|r| GlossaryRow {
                    surface: r.surface.clone(),
                    kind: r.kind.clone(),
                    verdict: r.verdict.clone(),
                })
                .collect();
            self.update(|st| {
                for r in &rows {
                    st.reader
                        .decisions
                        .insert((r.message.clone(), r.surface.clone()), r.clone());
                    if r.verdict == "link" {
                        st.strong.insert(r.surface.clone());
                    }
                }
                st.reader.said(EntryContent::Glossary {
                    rows: glossary,
                    rejected: n_rejected,
                });
            });
        }
        ToolReply::Decide { kept, rejected }
    }

    /// Activate Signal off, or its cap: the reader stops at once.
    pub fn stop_reader(&self) {
        *self.session.lock().unwrap() = None;
        self.update(|st| {
            st.reader.stopped = true;
            st.reader.part = None;
        });
    }

    pub fn start_reader(&self) {
        self.update(|st| st.reader.stopped = false);
    }

    fn update_with<R>(&self, f: impl FnOnce(&mut super::State) -> R) -> R {
        let (out, generation) = {
            let mut st = self.state.lock().unwrap();
            let out = f(&mut st);
            st.generation += 1;
            (out, st.generation)
        };
        self.changed.send_replace(generation);
        out
    }
}

fn places(r: &super::Ref, n: usize) -> Vec<String> {
    r.locations
        .iter()
        .take(n)
        .map(|l| {
            format!(
                "{}{} ({}{})",
                l.path,
                l.line.map(|n| format!(":{n}")).unwrap_or_default(),
                l.role,
                l.note
                    .as_deref()
                    .filter(|n| !n.is_empty())
                    .map(|n| format!(", {n}"))
                    .unwrap_or_default()
            )
        })
        .collect()
}

#[allow(dead_code)]
type Shared<T> = Arc<Mutex<T>>;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn read_only_commands() {
        assert!(bash_ok("git log --oneline -3"));
        assert!(bash_ok("rg foo | head"));
        assert!(!bash_ok("rm -rf svc"));
        assert!(!bash_ok("git log > x"));
    }

    #[test]
    fn decisions_carry_forward() {
        let mut r = ReaderState::default();
        r.replies = vec![
            ("a".into(), "h1".into()),
            ("b".into(), "h2".into()),
            ("c".into(), "h3".into()),
        ];
        r.decisions.insert(
            ("h1".into(), "x".into()),
            Decision {
                message: "h1".into(),
                surface: "x".into(),
                verdict: "link".into(),
                ..Default::default()
            },
        );
        assert_eq!(r.decision("h3", "x").unwrap().message, "h1");
        assert!(r.decision("h3", "y").is_none());
    }
}

/// One of the reader's chat's items as its page draws it (SignalPage.show_reader): Baude's own lines quiet (a part
/// given, a part done, a refusal, what the checks kept), the reader's words as replies, its calls as tool cards
/// with their results.
#[derive(Clone, Debug)]
pub enum Item {
    Line {
        kind: String,
        text: String,
        when: f64,
    },
    Glossary {
        markup: String,
        when: f64,
    },
    Reply(String),
    Tool(crate::history::ToolCall),
}

pub fn items(chat: &[Entry]) -> Vec<Item> {
    let e = super::page::esc;
    let mut results: BTreeMap<String, (String, bool)> = BTreeMap::new();
    for entry in chat {
        if let EntryContent::Results(blocks) = &entry.content {
            for b in blocks {
                results.insert(b.tool_use_id.clone(), (b.text.clone(), b.is_error));
            }
        }
    }
    let mut out = Vec::new();
    for entry in chat {
        match &entry.content {
            EntryContent::Assistant(blocks) => {
                for b in blocks {
                    match b {
                        AssistantBlock::Text(text) if !text.trim().is_empty() => {
                            out.push(Item::Reply(text.trim().to_owned()));
                        }
                        AssistantBlock::ToolUse { id, name, input } => {
                            let what = CallInputFields::from_value(input)
                                .summary_arg()
                                .unwrap_or_default();
                            let (output, failed) = results
                                .get(id)
                                .cloned()
                                .map_or((None, false), |(t, f)| (Some(t), f));
                            out.push(Item::Tool(crate::history::ToolCall {
                                id: id.clone(),
                                name: name.clone(),
                                body: serde_json::to_string_pretty(input).unwrap_or_default(),
                                input: input.clone(),
                                description: what,
                                output,
                                images: Vec::new(),
                                failed,
                                ended: false,
                                interrupted: false,
                                background: None,
                            }));
                        }
                        AssistantBlock::Text(_) => {}
                    }
                }
            }
            EntryContent::Glossary { rows, rejected } => {
                let of = |v: &str| rows.iter().filter(|r| r.verdict == v).collect::<Vec<_>>();
                let mut parts = Vec::new();
                let links = of("link");
                if !links.is_empty() {
                    let named: Vec<String> = links
                        .iter()
                        .take(30)
                        .map(|r| {
                            let kind = r
                                .kind
                                .as_deref()
                                .filter(|k| !k.is_empty())
                                .map(|k| format!(" ({})", e(k)))
                                .unwrap_or_default();
                            format!("<tt>{}</tt>{kind}", e(&r.surface))
                        })
                        .collect();
                    let more = if links.len() > 30 {
                        format!(" and {} more", links.len() - 30)
                    } else {
                        String::new()
                    };
                    parts.push(format!("Linked {}{more}", named.join(", ")));
                }
                let absent = of("not_in_code");
                if !absent.is_empty() {
                    parts.push(format!(
                        "Not in the code: {}",
                        absent
                            .iter()
                            .take(20)
                            .map(|r| format!("<tt>{}</tt>", e(&r.surface)))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                let plain = of("plain");
                if !plain.is_empty() {
                    parts.push(format!(
                        "Plain words: {}",
                        plain
                            .iter()
                            .take(20)
                            .map(|r| e(&r.surface))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if *rejected > 0 {
                    parts.push(format!("{rejected} rejected by the checks"));
                }
                out.push(Item::Glossary {
                    markup: parts.join("\n"),
                    when: entry.when,
                });
            }
            EntryContent::Results(_) => {}
            EntryContent::Part(text) => out.push(Item::Line {
                kind: "part".into(),
                text: text.clone(),
                when: entry.when,
            }),
            EntryContent::Done(text) => out.push(Item::Line {
                kind: "done".into(),
                text: text.clone(),
                when: entry.when,
            }),
            EntryContent::Refused(text) => out.push(Item::Line {
                kind: "refused".into(),
                text: text.clone(),
                when: entry.when,
            }),
        }
    }
    let cut = out.len().saturating_sub(400);
    out.drain(..cut);
    out
}

#[derive(Serialize)]
struct ReaderUserMsg<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    message: ReaderUserBody<'a>,
}

#[derive(Serialize)]
struct ReaderUserBody<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct McpConfigFile {
    #[serde(rename = "mcpServers")]
    mcp_servers: McpServers,
}

#[derive(Serialize)]
struct McpServers {
    signal: McpServerEntry,
}

#[derive(Serialize)]
struct McpServerEntry {
    command: PathBuf,
    args: Vec<String>,
}

#[derive(Serialize)]
struct ReaderAgentsFlag {
    #[serde(rename = "signal-reader")]
    signal_reader: ReaderAgentSpec,
}

#[derive(Serialize)]
struct ReaderAgentSpec {
    description: &'static str,
    prompt: String,
}

#[derive(Serialize)]
struct ReaderSettingsFlag {
    #[serde(rename = "autoMemoryEnabled")]
    auto_memory_enabled: bool,
    #[serde(rename = "disableClaudeAiConnectors")]
    disable_claude_ai_connectors: bool,
}

#[derive(Serialize)]
struct ControlResponseOut<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    response: ControlResponseInner<'a>,
}

#[derive(Serialize)]
struct ControlResponseInner<'a> {
    subtype: &'static str,
    request_id: &'a str,
    response: PermissionResponse,
}

#[derive(Serialize)]
#[serde(tag = "behavior")]
enum PermissionResponse {
    #[serde(rename = "allow")]
    Allow {
        /// Arbitrary tool-call JSON input echoed back to Claude Code's permission prompt.
        #[serde(rename = "updatedInput")]
        updated_input: Value,
    },
    #[serde(rename = "deny")]
    Deny { message: &'static str },
}

#[derive(Deserialize)]
struct ReaderStreamMsg {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    parent_tool_use_id: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    message: Option<StreamMessageBody>,
    #[serde(default)]
    request: Option<ControlRequestBody>,
    #[serde(default)]
    request_id: Option<String>,
    #[serde(default)]
    total_cost_usd: Option<f64>,
}

#[derive(Deserialize)]
struct StreamMessageBody {
    #[serde(default)]
    content: Option<StreamContent>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum StreamContent {
    Blocks(Vec<StreamBlock>),
    Other(serde::de::IgnoredAny),
}

#[derive(Deserialize)]
struct StreamBlock {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    text: String,
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    /// Arbitrary tool-call JSON input from Claude Code's stream-json.
    #[serde(default)]
    input: Value,
    #[serde(default)]
    tool_use_id: String,
    #[serde(default)]
    is_error: bool,
    #[serde(default)]
    content: ToolResultContent,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ToolResultContent {
    Text(String),
    Parts(Vec<TextPart>),
    Other(serde::de::IgnoredAny),
}

impl Default for ToolResultContent {
    fn default() -> Self {
        Self::Other(serde::de::IgnoredAny)
    }
}

impl ToolResultContent {
    fn into_text(self) -> String {
        match self {
            Self::Text(s) => s,
            Self::Parts(parts) => parts
                .into_iter()
                .filter_map(|p| p.text)
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Other(_) => String::new(),
        }
    }
}

#[derive(Deserialize)]
struct TextPart {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct ControlRequestBody {
    #[serde(default)]
    subtype: String,
    #[serde(default)]
    tool_name: String,
    /// Arbitrary tool-call JSON input from Claude Code's permission prompt.
    #[serde(default)]
    input: Value,
}

#[derive(Default, Deserialize)]
struct KnownArgs {
    #[serde(default)]
    names: Vec<String>,
}

#[derive(Default, Deserialize)]
struct LookupArgs {
    #[serde(default)]
    name: String,
    #[serde(default)]
    kind: Option<String>,
}

#[derive(Default, Deserialize)]
struct KubeArgs {
    #[serde(default)]
    name: String,
}

/// A relayed call's arguments, as T (its tool's own; T's Default if they aren't that).
fn arguments_of<T: serde::de::DeserializeOwned + Default>(relayed: &str) -> T {
    #[derive(Deserialize)]
    struct Called<T> {
        #[serde(default = "Option::default")]
        arguments: Option<T>,
    }
    serde_json::from_str::<Called<T>>(relayed)
        .ok()
        .and_then(|c| c.arguments)
        .unwrap_or_default()
}

#[derive(Default, Deserialize)]
struct DecideArgs {
    #[serde(default)]
    decisions: Vec<RawDecision>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum MaybeI64 {
    Int(i64),
    Other(serde::de::IgnoredAny),
}

impl MaybeI64 {
    fn as_i64(self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(n),
            Self::Other(_) => None,
        }
    }
}

#[derive(Default, Deserialize)]
struct RawDecision {
    #[serde(default)]
    reply: Option<MaybeI64>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    verdict: Option<String>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    line: Option<MaybeI64>,
    #[serde(default)]
    role: Option<String>,
    #[serde(default)]
    why: Option<String>,
    #[serde(default)]
    note: Option<String>,
}

/// Typed reply serialized back over the Signal reader's MCP socket.
#[derive(Serialize)]
#[serde(untagged)]
pub enum ToolReply {
    Known {
        names: Vec<KnownNameOut>,
    },
    Lookup(LookupOut),
    Kube {
        objects: Vec<KubeObjectOut>,
    },
    Decide {
        kept: usize,
        rejected: Vec<RejectedDecision>,
    },
    Error {
        error: String,
    },
}

#[derive(Serialize)]
pub struct KnownNameOut {
    name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    places: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    decided: Option<Vec<KnownDecidedOut>>,
}

#[derive(Serialize)]
pub struct KnownDecidedOut {
    reply: Option<usize>,
    verdict: String,
    place: Option<String>,
    why: Option<String>,
    note: Option<String>,
}

#[derive(Serialize)]
pub struct LookupOut {
    name: String,
    kind: String,
    status: String,
    places: Vec<String>,
    why: Option<String>,
}

#[derive(Serialize)]
pub struct KubeObjectOut {
    kind: String,
    name: String,
    place: String,
}

#[derive(Serialize)]
pub struct RejectedDecision {
    i: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    why: String,
}

/// The reader's row and page header: (shown, its mark, its title, its line).
pub fn row(signal: &Signal, running: bool) -> (bool, &'static str, String, String) {
    signal.with(|st| {
        let r = &st.reader;
        let title = if r.model.is_empty() {
            "Reader".to_owned()
        } else {
            crate::models::unlisted_name(&r.model)
        };
        (!r.chat.is_empty(), r.mark(running), title, r.line())
    })
}
