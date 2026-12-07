//! Signal's reader (signalreader.SignalReader): a model session (Claude Code, Sonnet by default) that reads the chat
//! in order, part by part, like a person following along, and decides what each name in each reply points at, with
//! Signal's lookups as its tools (known, lookup, kube, schema, decide) served over MCP: the frontend's own binary,
//! run with --signal-mcp SOCKET, relays them (mcp_relay) to the socket this listens on (serve). Its decisions are
//! checked (the reply writes the name; a linked path exists) and kept per reply; links follow them. Its spending is
//! capped.

#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, ChildStdin, Command, Stdio},
    sync::{Arc, Mutex, Weak},
};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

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

/// An entry of the reader's chat (reader_said): part (given), assistant (its message's content), results (its tool
/// calls' results), glossary (what the checks kept), done, refused.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub when: f64,
    pub kind: String,
    pub value: Value,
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
        input: Value,
    },
    Result {
        id: String,
        text: String,
    },
    Reply(String),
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
    let s = |k: &str| input[k].as_str().unwrap_or("").to_owned();
    let what = match name {
        "Read" | "Edit" | "Write" | "NotebookEdit" | "MultiEdit" => {
            let mut w = if s("file_path").is_empty() {
                s("notebook_path")
            } else {
                s("file_path")
            };
            if input.get("offset").is_some() || input.get("limit").is_some() {
                w += &format!(" (from line {}", input["offset"].as_i64().unwrap_or(1));
                w += &input["limit"]
                    .as_i64()
                    .map(|l| format!(", {l} lines)"))
                    .unwrap_or_else(|| ")".into());
            }
            w
        }
        "Grep" => format!(
            "{:?}{}{}",
            s("pattern"),
            if s("path").is_empty() {
                String::new()
            } else {
                format!(" in {}", s("path"))
            },
            if s("glob").is_empty() {
                String::new()
            } else {
                format!(" ({})", s("glob"))
            }
        ),
        "Glob" => format!(
            "{}{}",
            s("pattern"),
            if s("path").is_empty() {
                String::new()
            } else {
                format!(" in {}", s("path"))
            }
        ),
        "Bash" => s("command"),
        "Agent" | "Task" => format!(
            "{} ({})",
            s("description"),
            if s("subagent_type").is_empty() {
                "general-purpose".into()
            } else {
                s("subagent_type")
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
        let last = self.chat.last().map(|e| e.kind.as_str());
        if running && self.busy() {
            return "running";
        }
        if last == Some("refused") {
            return "error";
        }
        if !matches!(last, Some("done") | None)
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
            return format!("Reading replies {a} to {b}");
        }
        for e in self.chat.iter().rev() {
            if matches!(e.kind.as_str(), "part" | "done" | "refused")
                && let Some(t) = e.value.as_str()
            {
                return t.to_owned();
            }
            if e.kind == "assistant" {
                let said: Vec<&str> = e
                    .value
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c.get("type").and_then(Value::as_str) == Some("text"))
                    .filter_map(|c| c.get("text").and_then(Value::as_str))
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

    fn said(&mut self, kind: &str, value: Value) {
        self.chat.push(Entry {
            when: now(),
            kind: kind.into(),
            value,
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

/// The reader's tools, as Claude Code sees them (SIGNAL_READER_TOOLS).
pub fn tools() -> Value {
    json!([
        {"name": "known", "description": "What Baude knows about some names: the rules' answer (places, or why not found) and the decisions made for them in earlier replies.",
         "inputSchema": {"type": "object", "required": ["names"], "properties": {"names": {"type": "array", "items": {"type": "string"}, "maxItems": 60}, "reply": {"type": "integer"}}}},
        {"name": "lookup", "description": "Search the repository for a name as Baude's rules do: files by the end of their path, definitions, env vars, HTTP routes, config keys, Kubernetes objects. Returns the matches.",
         "inputSchema": {"type": "object", "required": ["name"], "properties": {"name": {"type": "string"}, "kind": {"type": "string"}}}},
        {"name": "schema", "description": "The live databases' tables and their columns (read-only).",
         "inputSchema": {"type": "object", "properties": {"table": {"type": "string"}, "column": {"type": "string"}}}},
        {"name": "kube", "description": "The Kubernetes objects this repository defines, each with its place; by name or part of one, kind or namespace.",
         "inputSchema": {"type": "object", "properties": {"name": {"type": "string"}, "kind": {"type": "string"}, "namespace": {"type": "string"}}}},
        {"name": "decide", "description": "Record decisions about names in replies. Each is checked: the reply must write the name, a linked path must exist, and not_in_code needs a search first. Returns what was kept and what was rejected, and why.",
         "inputSchema": {"type": "object", "required": ["decisions"], "properties": {"decisions": {"type": "array", "maxItems": 200, "items": {"type": "object", "required": ["reply", "name", "verdict"], "properties": {
             "reply": {"type": "integer"}, "name": {"type": "string"}, "verdict": {"type": "string", "enum": ["link", "plain", "not_in_code"]},
             "kind": {"type": "string"}, "path": {"type": "string"}, "line": {"type": "integer"}, "role": {"type": "string"},
             "why": {"type": "string", "enum": ["proposed", "external", "elsewhere", "not_found"]}, "note": {"type": "string"}}}}}}}
    ])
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
    child: Child,
    stdin: ChildStdin,
}

impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.child.kill();
    }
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
                let asked: Value = serde_json::from_str(&line).unwrap_or_default();
                let answer = match signal.upgrade() {
                    Some(s) => s.tool(asked["name"].as_str().unwrap_or(""), &asked["arguments"]),
                    None => json!({"error": "Signal is gone"}),
                };
                let mut out = &stream;
                let _ = writeln!(out, "{answer}");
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
                let asked: Value = serde_json::from_str(&line).unwrap_or_default();
                if asked["secret"].as_str() != Some(secret.as_str()) {
                    return;
                }
                let answer = match signal.upgrade() {
                    Some(s) => s.tool(asked["name"].as_str().unwrap_or(""), &asked["arguments"]),
                    None => json!({"error": "Signal is gone"}),
                };
                let mut out = &stream;
                let _ = writeln!(out, "{answer}");
            });
        }
    });
    Some(path)
}

fn relay_call(socket: &Path, payload: &Value) -> Option<String> {
    #[cfg(unix)]
    let mut s = UnixStream::connect(socket).ok()?;
    #[cfg(not(unix))]
    let (mut s, payload) = {
        let file = std::fs::read_to_string(socket).ok()?;
        let mut lines = file.lines();
        let (addr, secret) = (lines.next()?, lines.next()?);
        let mut payload = payload.clone();
        payload["secret"] = Value::String(secret.to_owned());
        (std::net::TcpStream::connect(addr.trim()).ok()?, payload)
    };
    writeln!(s, "{payload}").ok()?;
    let mut back = String::new();
    BufReader::new(s).read_line(&mut back).ok()?;
    Some(back)
}

/// The MCP server Claude Code starts for the reader: initialize, tools/list, and each tools/call relayed to socket
/// (the frontends run this for --signal-mcp SOCKET, on stdio).
pub fn mcp_relay(socket: &Path) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let id = msg.get("id").cloned();
        let result = match msg["method"].as_str().unwrap_or("") {
            "initialize" => {
                json!({"protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or("2025-06-18"),
                                   "capabilities": {"tools": {}}, "serverInfo": {"name": "signal", "version": "1"}})
            }
            "tools/list" => json!({"tools": tools()}),
            "tools/call" => {
                let payload =
                    json!({"name": msg["params"]["name"], "arguments": msg["params"]["arguments"]});
                let answer = relay_call(socket, &payload)
                    .unwrap_or_else(|| "{\"error\": \"Baude isn't answering\"}".into());
                json!({"content": [{"type": "text", "text": answer.trim()}]})
            }
            _ => {
                if id.is_none() {
                    continue; // (a notification)
                }
                json!({})
            }
        };
        if let Some(id) = id {
            let _ = writeln!(
                stdout,
                "{}",
                json!({"jsonrpc": "2.0", "id": id, "result": result})
            );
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
                r.model = super::files::setting("signal_model")
                    .and_then(|v| v.as_str().map(str::to_owned))
                    .unwrap_or_else(|| "sonnet".into());
                r.budget = super::files::setting("signal_budget")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(5.);
            }
            let known: Vec<(String, String)> = events
                .iter()
                .filter_map(|e| match e {
                    Event::Reply(t) => Some((t.clone(), super::links::message_key(t))),
                    _ => None,
                })
                .collect();
            if known.len() < r.replies.len()
                || known.iter().zip(&r.replies).any(|(a, b)| a.1 != b.1)
            {
                r.replies = known; // (another chat's, or its start rewritten: read afresh)
                r.given = 0;
            } else {
                r.replies = known;
            }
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
            r.said(
                "part",
                json!(format!("Part {k} · replies {a} to {b} of {total}")),
            );
            (k, a, b, text, r.model.clone())
        };
        self.say_activity(Some(format!(
            "{}: reading part {k} (replies {a} to {b})…",
            super::refs::capitalise(&model)
        )));
        let mut session = self.session.lock().unwrap();
        if session.is_none() {
            *session = self.spawn_reader(&model);
        }
        let sent = session.as_mut().is_some_and(|s| {
            let msg = json!({"type": "user", "message": {"role": "user", "content": text}});
            writeln!(s.stdin, "{msg}")
                .and_then(|_| s.stdin.flush())
                .is_ok()
        });
        if !sent {
            *session = None;
            drop(session);
            self.update(|st| {
                st.reader.part = None;
                st.reader.stopped = true;
                st.reader.said(
                    "refused",
                    json!("The reader couldn't start: Claude Code isn't here to run"),
                );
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
        let mcp =
            json!({"mcpServers": {"signal": {"command": exe, "args": ["--signal-mcp", socket]}}});
        std::fs::write(&cfg, mcp.to_string()).ok()?;
        let agent = json!({"signal-reader": {"description": "Baude Signal's reader: links the names in a chat's replies", "prompt": intro(&self.root)}});
        let settings = json!({"autoMemoryEnabled": false, "disableClaudeAiConnectors": true});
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
                &agent.to_string(),
                "--agent",
                "signal-reader",
                "--tools",
                "Read,Grep,Glob,Bash",
                "--disable-slash-commands",
                "--setting-sources",
                "user",
                "--settings",
                &settings.to_string(),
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
                if let Ok(msg) = serde_json::from_str::<Value>(&line) {
                    signal.on_reader(&msg);
                }
            }
            if let Some(signal) = weak.upgrade() {
                *signal.session.lock().unwrap() = None;
                signal.update(|st| st.reader.part = None);
            }
        });
        Some(Session { child, stdin })
    }

    fn respond(&self, request_id: &str, response: Value) {
        if let Some(s) = self.session.lock().unwrap().as_mut() {
            let msg = json!({"type": "control_response", "response": {"subtype": "success", "request_id": request_id, "response": response}});
            let _ = writeln!(s.stdin, "{msg}");
            let _ = s.stdin.flush();
        }
    }

    /// A message of the reader's session (SignalReader.on_msg).
    fn on_reader(self: &Arc<Self>, msg: &Value) {
        match msg["type"].as_str().unwrap_or("") {
            "assistant" if msg.get("parent_tool_use_id").is_none_or(Value::is_null) => {
                let content = msg["message"]["content"].clone();
                let call = content
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find(|c| c["type"] == "tool_use")
                    .map(|c| {
                        let inp = &c["input"];
                        let what = ["name", "pattern", "command", "file_path"]
                            .iter()
                            .find_map(|k| inp[k].as_str().map(str::to_owned))
                            .or_else(|| {
                                inp["decisions"]
                                    .as_array()
                                    .map(|d| format!("{} decisions", d.len()))
                            })
                            .unwrap_or_default();
                        format!(
                            "{} {}",
                            c["name"]
                                .as_str()
                                .unwrap_or("")
                                .trim_start_matches("mcp__signal__"),
                            what.chars().take(70).collect::<String>()
                        )
                    });
                self.update(|st| {
                    if let Some(call) = call {
                        let (model, k) = (
                            super::refs::capitalise(&st.reader.model),
                            st.reader.part.map_or(0, |p| p.0),
                        );
                        st.activity = Some(format!("{model}, part {k}: {call}"));
                    }
                    st.reader.said("assistant", content);
                });
            }
            "user" if msg["message"]["content"].is_array() => {
                let content = msg["message"]["content"].clone();
                self.update(|st| st.reader.said("results", content));
            }
            "control_request" if msg["request"]["subtype"] == "can_use_tool" => {
                let req = &msg["request"];
                let name = req["tool_name"].as_str().unwrap_or("");
                let inp = req["input"].clone();
                let rid = msg["request_id"].as_str().unwrap_or("").to_owned();
                let ok = name.starts_with("mcp__signal__")
                    || matches!(name, "Read" | "Grep" | "Glob" | "LS")
                    || (name == "Bash" && bash_ok(inp["command"].as_str().unwrap_or("")));
                let kubeconfig = inp.to_string().contains("kube/config")
                    || inp.to_string().contains("kubeconfig");
                if ok && !name.starts_with("mcp__signal__") && kubeconfig {
                    self.respond(&rid, json!({"behavior": "deny", "message": "Signal's reader doesn't read kubeconfig files (they hold cluster credentials): mcp__signal__kube lists their contexts' names, clusters and namespaces."}));
                    self.update(|st| {
                        st.reader.said(
                            "refused",
                            json!(format!("Refused: reading a kubeconfig ({name})")),
                        )
                    });
                } else if ok {
                    self.respond(&rid, json!({"behavior": "allow", "updatedInput": inp}));
                } else {
                    self.respond(&rid, json!({"behavior": "deny", "message": "Signal's reader is read-only: use Grep, Glob, Read, read-only git commands, or the mcp__signal__ tools."}));
                    let what = inp["command"]
                        .as_str()
                        .map(str::to_owned)
                        .unwrap_or_else(|| inp.to_string());
                    self.update(|st| {
                        st.reader.said(
                            "refused",
                            json!(format!(
                                "Refused: {name} {}",
                                what.chars().take(100).collect::<String>()
                            )),
                        )
                    });
                }
            }
            "result" => {
                let total = msg["total_cost_usd"].as_f64().unwrap_or(0.);
                let more = self.update_with(|st| {
                    let r = &mut st.reader;
                    let delta = (total - r.cost).max(0.);
                    r.cost = r.cost.max(total);
                    if let Some((k, _a, b)) = r.part.take() {
                        r.given = b;
                        let took = now() - r.started;
                        let cost = r.cost;
                        r.said(
                            "done",
                            json!(format!(
                                "Part {k} read in {took:.0} s ({}; {} so far)",
                                money(delta),
                                money(cost)
                            )),
                        );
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

    /// One of the reader's tools answered (Signal._job_tool).
    pub fn tool(self: &Arc<Self>, name: &str, args: &Value) -> Value {
        match name {
            "known" => {
                let names: Vec<String> = args["names"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .take(60)
                    .map(str::to_owned)
                    .collect();
                self.with(|st| {
                    let number: BTreeMap<&str, usize> = st.reader.replies.iter().enumerate().map(|(i, (_, h))| (h.as_str(), i + 1)).collect();
                    let out: Vec<Value> = names
                        .iter()
                        .map(|n| {
                            let key = names::key(n.trim_matches('`'));
                            let mut item = json!({"name": n});
                            if let Some(r) = st.refs.get(&key) {
                                item["kind"] = json!(r.kind);
                                item["status"] = json!(r.status);
                                item["places"] = json!(places(r, 5));
                                if !r.reason.is_empty() {
                                    item["why"] = json!(r.reason);
                                }
                            }
                            let decided: Vec<Value> = st.reader.decisions.values().filter(|d| d.surface == key).take(4)
                                .map(|d| json!({"reply": number.get(d.message.as_str()), "verdict": d.verdict, "place": d.path, "why": d.why, "note": d.note}))
                                .collect();
                            if !decided.is_empty() {
                                item["decided"] = json!(decided);
                            }
                            item
                        })
                        .collect();
                    json!({"names": out})
                })
            }
            "lookup" => {
                let name = names::key(args["name"].as_str().unwrap_or("").trim_matches('`'));
                if name.is_empty() {
                    return json!({"error": "no name"});
                }
                let kind = args["kind"]
                    .as_str()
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
                json!({"name": name, "kind": r.kind, "status": r.status, "places": places(&r, 12), "why": (!r.reason.is_empty()).then_some(r.reason)})
            }
            "kube" => {
                let want = args["name"].as_str().unwrap_or("");
                let mut repo = super::resolve::Repo::new(&self.folder);
                let r = repo.kube(want);
                let objects: Vec<Value> = r.locations.iter().map(|l| json!({"kind": l.role, "name": want, "place": format!("{}:{}", l.path, l.line.unwrap_or(1))})).collect();
                json!({"objects": objects})
            }
            "schema" => json!({"error": "no live databases here"}),
            "decide" => self.decide(args),
            other => json!({"error": format!("no tool {other}")}),
        }
    }

    /// The reader's decisions, checked one by one, kept for their reply (_tool_decide).
    fn decide(self: &Arc<Self>, args: &Value) -> Value {
        let (mut kept, mut rejected, mut rows) = (0, Vec::new(), Vec::new());
        let replies: Vec<(String, String)> = self.with(|st| st.reader.replies.clone());
        for (i, d) in args["decisions"]
            .as_array()
            .into_iter()
            .flatten()
            .enumerate()
        {
            let Some(n) = d["reply"].as_i64() else {
                rejected.push(json!({"i": i, "why": "reply must be a number"}));
                continue;
            };
            let name = d["name"]
                .as_str()
                .unwrap_or("")
                .trim()
                .trim_matches('`')
                .to_owned();
            let Some((text, message)) = replies.get((n - 1).max(0) as usize).filter(|_| n >= 1)
            else {
                rejected
                    .push(json!({"i": i, "name": name, "why": format!("there is no reply {n}")}));
                continue;
            };
            let key = names::key(&name);
            let surface = if text.contains(&key) {
                key.clone()
            } else if let Some(at) = text.to_lowercase().find(&key.to_lowercase()) {
                text[at..at + key.len()].to_owned()
            } else {
                rejected.push(json!({"i": i, "name": name, "why": format!("reply {n} doesn't write {name:?}")}));
                continue;
            };
            let verdict = d["verdict"].as_str().unwrap_or("").to_owned();
            let mut row = Decision {
                message: message.clone(),
                surface: surface.clone(),
                verdict: verdict.clone(),
                kind: d["kind"].as_str().map(|k| k.chars().take(20).collect()),
                note: d["note"]
                    .as_str()
                    .map(|t| t.lines().next().unwrap_or("").chars().take(160).collect()),
                ..Decision::default()
            };
            match verdict.as_str() {
                "link" => {
                    let rel = d["path"]
                        .as_str()
                        .unwrap_or("")
                        .trim_start_matches("./")
                        .trim_start_matches(&format!("{}/", self.root))
                        .to_owned();
                    let full = Path::new(&self.root).join(&rel);
                    if rel.is_empty() || !full.exists() {
                        rejected.push(json!({"i": i, "name": name, "why": format!("{:?} isn't in this checkout ({}); not_in_code with why elsewhere, if it's somewhere else", d["path"], self.root)}));
                        continue;
                    }
                    row.line = d["line"].as_i64().filter(|_| full.is_file());
                    row.role = Some(d["role"].as_str().map(str::to_owned).unwrap_or_else(|| {
                        if full.is_dir() {
                            "folder".into()
                        } else {
                            "definition".into()
                        }
                    }));
                    row.path = Some(rel);
                }
                "not_in_code" => {
                    let why = d["why"]
                        .as_str()
                        .filter(|w| ["proposed", "external", "elsewhere", "not_found"].contains(w))
                        .unwrap_or("not_found");
                    let searched = self.with(|st| {
                        st.reader.searched.contains(&surface)
                            || st.refs.get(&surface).is_some_and(|r| r.status != "pending")
                    });
                    if why != "external" && !searched {
                        rejected.push(json!({"i": i, "name": name, "why": format!("search for {surface:?} first (lookup, or Grep): it may be in the code")}));
                        continue;
                    }
                    row.why = Some(why.into());
                }
                "plain" => {
                    if names::kind(&surface).is_some()
                        && !names::cloud_provider(&surface)
                        && surface.contains(['_', '/', '.', '('])
                    {
                        rejected.push(json!({"i": i, "name": name, "why": format!("{surface:?} is written as code, not English: link it, or not_in_code")}));
                        continue;
                    }
                }
                _ => {
                    rejected.push(json!({"i": i, "name": name, "why": "verdict is link, plain or not_in_code"}));
                    continue;
                }
            }
            rows.push(row);
            kept += 1;
        }
        let n_rejected = rejected.len();
        if !rows.is_empty() {
            let glossary: Vec<Value> = rows
                .iter()
                .map(|r| json!({"surface": r.surface, "kind": r.kind, "verdict": r.verdict}))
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
                st.reader.said(
                    "glossary",
                    json!({"rows": glossary, "rejected": n_rejected}),
                );
            });
        }
        json!({"kept": kept, "rejected": rejected})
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
    for entry in chat.iter().filter(|e| e.kind == "results") {
        for c in entry.value.as_array().into_iter().flatten() {
            if c["type"] == "tool_result" {
                let text = match &c["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(parts) => parts
                        .iter()
                        .filter_map(|p| p["text"].as_str())
                        .collect::<Vec<_>>()
                        .join("\n"),
                    _ => String::new(),
                };
                results.insert(
                    c["tool_use_id"].as_str().unwrap_or("").to_owned(),
                    (text, c["is_error"].as_bool().unwrap_or(false)),
                );
            }
        }
    }
    let mut out = Vec::new();
    for entry in chat {
        match entry.kind.as_str() {
            "assistant" => {
                for c in entry.value.as_array().into_iter().flatten() {
                    match c["type"].as_str() {
                        Some("text")
                            if c["text"].as_str().is_some_and(|t| !t.trim().is_empty()) =>
                        {
                            out.push(Item::Reply(c["text"].as_str().unwrap().trim().to_owned()));
                        }
                        Some("tool_use") => {
                            let id = c["id"].as_str().unwrap_or("").to_owned();
                            let name = c["name"].as_str().unwrap_or("").to_owned();
                            let input = c["input"].clone();
                            let what = ["name", "pattern", "command", "file_path"]
                                .iter()
                                .find_map(|k| input[k].as_str().map(str::to_owned))
                                .unwrap_or_default();
                            let (output, failed) = results
                                .get(&id)
                                .cloned()
                                .map_or((None, false), |(t, f)| (Some(t), f));
                            out.push(Item::Tool(crate::history::ToolCall {
                                id,
                                name,
                                body: serde_json::to_string_pretty(&input).unwrap_or_default(),
                                input,
                                description: what,
                                output,
                                failed,
                            }));
                        }
                        _ => {}
                    }
                }
            }
            "glossary" => {
                let rows = entry.value["rows"].as_array().cloned().unwrap_or_default();
                let of = |v: &str| {
                    rows.iter()
                        .filter(|r| r["verdict"] == v)
                        .collect::<Vec<_>>()
                };
                let mut parts = Vec::new();
                let links = of("link");
                if !links.is_empty() {
                    let named: Vec<String> = links
                        .iter()
                        .take(30)
                        .map(|r| {
                            let kind = r["kind"]
                                .as_str()
                                .filter(|k| !k.is_empty())
                                .map(|k| format!(" ({})", e(k)))
                                .unwrap_or_default();
                            format!("<tt>{}</tt>{kind}", e(r["surface"].as_str().unwrap_or("")))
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
                            .map(|r| format!("<tt>{}</tt>", e(r["surface"].as_str().unwrap_or(""))))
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
                            .map(|r| e(r["surface"].as_str().unwrap_or("")))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ));
                }
                if let Some(n) = entry.value["rejected"].as_u64().filter(|n| *n > 0) {
                    parts.push(format!("{n} rejected by the checks"));
                }
                out.push(Item::Glossary {
                    markup: parts.join("\n"),
                    when: entry.when,
                });
            }
            "results" => {}
            kind => out.push(Item::Line {
                kind: kind.to_owned(),
                text: entry.value.as_str().unwrap_or("").to_owned(),
                when: entry.when,
            }),
        }
    }
    let cut = out.len().saturating_sub(400);
    out.drain(..cut);
    out
}

/// The reader's row and page header: (shown, its mark, its title, its line).
pub fn row(signal: &Signal, running: bool) -> (bool, &'static str, String, String) {
    signal.with(|st| {
        let r = &st.reader;
        let title = if r.model.is_empty() {
            "Reader".to_owned()
        } else {
            super::refs::capitalise(&r.model)
        };
        (!r.chat.is_empty(), r.mark(running), title, r.line())
    })
}
