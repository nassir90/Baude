//! Google Antigravity's `agy acp` agent (baudelib/antigravity.py): a chat's ACP session (newline-delimited JSON-RPC
//! over stdio) said as Claude Code's stream-json (AgyWire, an agent.rs Wire), agy's subagents followed in its own
//! records, a disposable session asked whether an account's signed in and what models it offers (probe), and the
//! catalog hello lists (models).

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, Weak},
    time::{Duration, Instant},
};

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    agent::{Io, Wire},
    server::Server,
};

const OWN_TURN_QUIET: Duration = Duration::from_secs(3);
const POLL: Duration = Duration::from_secs(1);
const MOST_OUTPUT: usize = 32_000;
const INIT_RID: &str = "baude_1"; // (the core's initialize: what its answer's for)
const ISOLATION_KEYS: [&str; 7] = [
    "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
    "ANTIGRAVITY_CREDENTIAL_SCOPE",
    "ANTIGRAVITY_GEMINI_DIR",
    "ANTIGRAVITY_APP_DATA_DIR",
    "JETSKI_OAUTH_TOKEN",
    "GEMINI_API_KEY",
    "AGY_ADC_AUTH",
];
const WEB_SEARCH_NAMES: [&str; 7] = [
    "search_web",
    "web_search",
    "websearch",
    "search web",
    "search the web",
    "web search",
    "google_web_search",
];
pub(crate) const NATIVE: [(&str, &str); 5] = [
    ("default", "default"),
    ("acceptEdits", "accept-edits"),
    ("plan", "plan"),
    ("auto", "auto"),
    ("bypassPermissions", "default"),
];

// (agy's word that its subscription's quota is used up, said as a reply of the model's, its turn ending as any does:
// "⚠ Individual quota reached. Please upgrade your subscription to increase your limits. Resets in 3h50m55s.")
static QUOTA_SAID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)quota reached\b[^\n]*?\bResets in\s+(?:(?P<h>\d+)h)?\s*(?:(?P<m>\d+)m)?\s*(?:(?P<s>\d+)s)?").unwrap()
});
static VERSION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:v|agy_acp_server_)?(\d+)\.(\d+)\.(\d+)").unwrap());

fn truthy(v: &Value) -> bool {
    crate::state::truthy(v)
}

fn said(v: &Value) -> String {
    baude_wire::py::py_str(v)
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

pub(crate) fn native(mode: &str) -> Option<&'static str> {
    NATIVE.iter().find(|(m, _)| *m == mode).map(|(_, n)| *n)
}

/// A mode an Antigravity chat can be in: one of agy's, else Manual.
pub(crate) fn mode(mode: Option<&str>) -> &'static str {
    NATIVE
        .iter()
        .map(|(m, _)| *m)
        .find(|m| Some(*m) == mode)
        .unwrap_or("default")
}

/// A user message's content as ACP prompt blocks, or why it can't be one.
pub(crate) fn content_blocks(content: &Value) -> Result<Vec<Value>, String> {
    if let Some(text) = content.as_str() {
        return Ok(vec![json!({"type": "text", "text": text})]);
    }
    let mut blocks = vec![];
    for block in content.as_array().into_iter().flatten() {
        match block["type"].as_str() {
            Some("text") => blocks.push(json!({"type": "text", "text": if truthy(&block["text"]) { block["text"].clone() } else { json!("") }})),
            Some("image") => {
                let source = &block["source"];
                if source["type"] != "base64" {
                    return Err("Antigravity images must contain base64 data".into());
                }
                let mime = if truthy(&source["media_type"]) { source["media_type"].clone() } else { json!("image/png") };
                blocks.push(json!({"type": "image", "data": source.get("data").cloned().unwrap_or(Value::Null), "mimeType": mime}));
            }
            _ => {
                let kind = block.get("type").map_or("None".to_owned(), said);
                return Err(format!("Antigravity cannot send a {kind} attachment"));
            }
        }
    }
    Ok(blocks)
}

pub(crate) fn default_choice() -> Value {
    json!({"value": "antigravity/default", "displayName": "Antigravity (default model)"})
}

/// Models in agy's ACP session config, grouped choices included (models.py's antigravity_choices).
pub(crate) fn choices(options: &[Value]) -> Vec<Value> {
    let mut out = vec![default_choice()];
    let mut seen = HashSet::new();
    for option in options {
        let entries = match option.get("options") {
            Some(Value::Array(a)) => a.clone(),
            _ if option.is_object() => vec![option.clone()],
            _ => vec![],
        };
        for entry in entries {
            let Some(value) = entry["value"].as_str().filter(|v| !v.is_empty()) else {
                continue;
            };
            if !seen.insert(value.to_owned()) {
                continue;
            }
            out.push(json!({"value": format!("antigravity/{value}"), "resolvedModel": value,
                "displayName": if truthy(&entry["name"]) { entry["name"].clone() } else { json!(value) },
                "description": if truthy(&entry["description"]) { entry["description"].clone() } else { json!("") }}));
        }
    }
    out
}

pub(crate) fn model_options(config: &[Value]) -> Vec<Value> {
    config
        .iter()
        .find(|o| o["id"] == "model" && o["type"] == "select")
        .map(|o| choices(o["options"].as_array().map_or(&[][..], |a| a)))
        .unwrap_or_default()
}

/// agy 1.5.1 is the first release that serves non-allowlisted ACP clients.
fn supported_version(value: Option<&str>) -> bool {
    match VERSION.captures(value.unwrap_or("")) {
        None => true,
        Some(m) => {
            let v: Vec<u64> = (1..=3).map(|i| m[i].parse().unwrap_or(0)).collect();
            (v[0], v[1], v[2]) >= (1, 5, 1)
        }
    }
}

/// When the quota agy's reply says is used up resets, or None if it doesn't say one is.
pub(crate) fn quota_reset(text: &str, at: f64) -> Option<f64> {
    let m = QUOTA_SAID.captures(text)?;
    let part = |k: &str| m.name(k).map(|g| g.as_str().parse::<f64>().unwrap_or(0.0));
    if ["h", "m", "s"]
        .iter()
        .all(|k| m.name(k).is_none_or(|g| g.as_str().is_empty()))
    {
        return None;
    }
    Some(
        at + part("h").unwrap_or(0.0) * 3600.0
            + part("m").unwrap_or(0.0) * 60.0
            + part("s").unwrap_or(0.0),
    )
}

/// An ACP tool_call or request_permission object as Baude's canonical (name, input).
fn normalize_tool(update: &Value) -> (String, Value) {
    let title = if truthy(&update["title"]) {
        said(&update["title"])
    } else {
        "Antigravity tool".to_owned()
    };
    let raw = if truthy(&update["rawInput"]) {
        update["rawInput"].clone()
    } else {
        json!({})
    };
    let inp = if raw.is_object() {
        raw
    } else {
        json!({"input": raw})
    };
    if WEB_SEARCH_NAMES.contains(&baude_wire::py::strip(&title).to_lowercase().as_str()) {
        return ("WebSearch".into(), inp);
    }
    crate::toolnames::normalize_call(&title, &inp, update["kind"].as_str(), Some(true))
}

fn tool_output(update: &Value) -> String {
    let mut parts = vec![];
    for part in update["content"].as_array().into_iter().flatten() {
        if !part.is_object() {
            continue;
        }
        let inner = &part["content"];
        if let Some(t) = inner["text"]
            .as_str()
            .filter(|t| !t.is_empty() && inner.is_object())
        {
            parts.push(t.to_owned());
        } else if let Some(t) = part["text"].as_str().filter(|t| !t.is_empty()) {
            parts.push(t.to_owned());
        }
    }
    let output = parts.join("\n");
    if output.is_empty()
        && let Some(raw) = update.get("rawOutput").filter(|r| !r.is_null())
    {
        return raw.as_str().map_or_else(
            || {
                baude_wire::py::write(
                    raw,
                    baude_wire::py::Style {
                        ascii: false,
                        indent: Some(2),
                        ..Default::default()
                    },
                )
            },
            str::to_owned,
        );
    }
    output
}

fn realpath(path: &str) -> String {
    let expanded = if let Some(rest) = path.strip_prefix("~/") {
        crate::state::home().join(rest)
    } else if path == "~" {
        crate::state::home()
    } else {
        PathBuf::from(path)
    };
    std::fs::canonicalize(&expanded)
        .unwrap_or(expanded)
        .to_string_lossy()
        .into_owned()
}

/// The isolated Gemini directory of a named account (or BAUDE_ANTIGRAVITY_HOME), or None for the CLI's own sign-in.
pub(crate) fn resolve_home(profile: &str) -> Option<String> {
    let home = if profile.is_empty() {
        std::env::var("BAUDE_ANTIGRAVITY_HOME")
            .ok()
            .filter(|h| !h.is_empty())
    } else {
        baude_accounts::antigravity_home(profile).ok()
    };
    home.map(|h| realpath(&h))
}

/// A stable credential scope per directory, so isolated accounts never share or touch the CLI's own sign-in.
fn credential_scope(home: &str) -> String {
    let digest = ring::digest::digest(&ring::digest::SHA256, realpath(home).as_bytes());
    format!("baude-{}", &hex::encode(digest.as_ref())[..16])
}

/// (argv, env) for `agy acp` (or `agy acp --login`), each account's credentials kept apart: an isolated home its own
/// file-backed tokens in its --gemini-dir under a scope of its own; none, the CLI's own sign-in.
pub(crate) fn launch_spec(
    exe: &Path,
    home: Option<&str>,
    extra: &std::collections::BTreeMap<String, String>,
    login: bool,
) -> (Vec<String>, std::collections::BTreeMap<String, String>) {
    let mut args = vec![exe.to_string_lossy().into_owned(), "acp".into()];
    let mut env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    env.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
    env.retain(|k, _| !ISOLATION_KEYS.contains(&k.as_str()));
    if let Some(home) = home.filter(|h| !h.is_empty()) {
        let real = realpath(home);
        args.extend([
            "--gemini-dir".into(),
            real.clone(),
            "--app-data-dir".into(),
            "antigravity-acp".into(),
        ]);
        env.insert("AGY_CLI_FORCE_FILE_TOKEN_STORAGE".into(), "1".into());
        env.insert(
            "ANTIGRAVITY_CREDENTIAL_SCOPE".into(),
            credential_scope(&real),
        );
    }
    if login {
        args.push("--login".into());
    }
    (args, env)
}

/// Where agy keeps its conversations: an account's isolated directory's, else the CLI's own sign-in's.
fn brain_dir(home: Option<&str>) -> PathBuf {
    match home {
        Some(home) => Path::new(&realpath(home))
            .join("antigravity-acp")
            .join("brain"),
        None => crate::state::home()
            .join(".gemini")
            .join("antigravity-cli")
            .join("brain"),
    }
}

/// agy, unless Settings → Dependencies hides it.
pub(crate) fn exe() -> Option<PathBuf> {
    if crate::deps::hidden_has("antigravity") {
        return None;
    }
    crate::deps::program("antigravity")
}

fn arg(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| value.clone())
}

// ---- agy's subagents, followed in its own records (#341)

struct Call {
    task: String,
    role: String,
    since: f64,
    conv: Option<String>,
    offset: u64,
    tools: VecDeque<String>,
    done: bool,
    report: Option<String>,
}

struct Subagents {
    brain: PathBuf,
    calls: Vec<(String, Call)>,
    taken: HashSet<String>,
}

impl Subagents {
    fn started(&mut self, io: &mut Io, tool_id: &str, inp: &Value) {
        let task = format!("agy-{tool_id}");
        let role = if truthy(&inp["description"]) {
            said(&inp["description"])
        } else {
            String::new()
        };
        self.calls.push((
            tool_id.to_owned(),
            Call {
                task: task.clone(),
                role,
                since: now(),
                conv: None,
                offset: 0,
                tools: VecDeque::new(),
                done: false,
                report: None,
            },
        ));
        let mut m = json!({"type": "system", "subtype": "task_started", "task_id": task, "tool_use_id": tool_id, "task_type": "local_agent",
            "description": if truthy(&inp["description"]) { inp["description"].clone() } else { json!("Subagent") }});
        if truthy(&inp["subagent_type"]) {
            m["subagent_type"] = inp["subagent_type"].clone();
        }
        if inp["prompt"].is_string() {
            m["prompt"] = inp["prompt"].clone();
        }
        io.emit.push(m);
    }

    fn open(&self) -> bool {
        self.calls.iter().any(|(_, c)| !c.done)
    }

    fn poll(&mut self, io: &mut Io, thread: Option<&str>, model: &str) {
        let _ = model;
        for i in 0..self.calls.len() {
            if self.calls[i].1.done {
                continue;
            }
            if self.calls[i].1.conv.is_none() {
                let found = self.find(thread, &self.calls[i].1);
                if let Some(conv) = found {
                    self.taken.insert(conv.clone());
                    self.calls[i].1.conv = Some(conv);
                }
            }
            if self.calls[i].1.conv.is_some() {
                let brain = self.brain.clone();
                let (tool_id, call) = &mut self.calls[i];
                read(&brain, io, tool_id, call);
            }
        }
    }

    fn find(&self, thread: Option<&str>, call: &Call) -> Option<String> {
        let folder = self
            .brain
            .join(thread?)
            .join(".system_generated")
            .join("subagents");
        let mut found = vec![];
        for entry in std::fs::read_dir(folder).ok()?.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                continue;
            }
            let Ok(rec) = std::fs::read(&path)
                .map_err(|_| ())
                .and_then(|b| serde_json::from_slice::<Value>(&b).map_err(|_| ()))
            else {
                continue;
            };
            let Ok(made) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
                continue;
            };
            let made = made
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let role = rec["subagentDescriptor"]["role"].as_str().unwrap_or("");
            if let Some(conv) = rec["conversationId"].as_str()
                && !self.taken.contains(conv)
                && made >= call.since - 5.0
                && (call.role.is_empty() || role == call.role)
            {
                found.push((made, conv.to_owned()));
            }
        }
        found
            .into_iter()
            .min_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal))
            .map(|f| f.1)
    }
}

fn read(brain: &Path, io: &mut Io, tool_id: &str, call: &mut Call) {
    let path = brain
        .join(call.conv.as_deref().unwrap())
        .join(".system_generated")
        .join("logs")
        .join("transcript.jsonl");
    let Ok(mut f) = std::fs::File::open(path) else {
        return;
    };
    let mut data = vec![];
    if std::io::Seek::seek(&mut f, std::io::SeekFrom::Start(call.offset)).is_err()
        || std::io::Read::read_to_end(&mut f, &mut data).is_err()
    {
        return;
    }
    let Some(end) = data.iter().rposition(|b| *b == b'\n') else {
        return;
    };
    call.offset += end as u64 + 1;
    for line in data[..end].split(|b| *b == b'\n') {
        if let Ok(step) = serde_json::from_slice::<Value>(line)
            && step.is_object()
        {
            step_of(io, tool_id, call, &step);
        }
    }
}

/// One of a subagent's steps, told as its message: the model's words and tool calls, a tool's result, and its report
/// sent back (its summary, the task over).
fn step_of(io: &mut Io, tool_id: &str, call: &mut Call, step: &Value) {
    let at = step
        .get("step_index")
        .map_or("None".to_owned(), baude_wire::py::repr);
    match step["type"].as_str() {
        Some("PLANNER_RESPONSE") => {
            let mut content = vec![];
            if let Some(text) = step["content"]
                .as_str()
                .filter(|t| !baude_wire::py::strip(t).is_empty())
            {
                content.push(json!({"type": "text", "text": text}));
            }
            for (i, tc) in step["tool_calls"]
                .as_array()
                .into_iter()
                .flatten()
                .enumerate()
            {
                if !tc.is_object() {
                    continue;
                }
                let args: Map<String, Value> = tc["args"]
                    .as_object()
                    .map(|a| a.iter().map(|(k, v)| (k.clone(), arg(v))).collect())
                    .unwrap_or_default();
                let raw = if truthy(&tc["name"]) {
                    said(&tc["name"])
                } else {
                    "tool".to_owned()
                };
                if raw == "send_message"
                    && let Some(m) = args.get("Message").and_then(Value::as_str)
                {
                    call.report = Some(m.to_owned());
                }
                let (name, inp) = if raw != "send_message" {
                    crate::toolnames::normalize_call(&raw, &Value::Object(args), None, Some(true))
                } else {
                    (
                        "SendMessage".to_owned(),
                        json!({"message": args.get("Message").cloned().unwrap_or(Value::Null), "to": args.get("Recipient").cloned().unwrap_or(Value::Null)}),
                    )
                };
                let cid = format!("{tool_id}:{at}:{i}");
                call.tools.push_back(cid.clone());
                content.push(json!({"type": "tool_use", "id": cid, "name": name, "input": inp}));
            }
            if !content.is_empty() {
                io.emit.push(json!({"type": "assistant", "parent_tool_use_id": tool_id,
                    "message": {"id": format!("{tool_id}:{at}"), "role": "assistant", "content": content}}));
            }
        }
        Some("GENERIC") if !call.tools.is_empty() => {
            let cid = call.tools.pop_front().unwrap();
            let error = step["status"] == "ERROR";
            let text = if error {
                &step["error"]
            } else {
                &step["content"]
            };
            let text = if truthy(text) {
                said(text)
            } else {
                String::new()
            };
            let chars: Vec<char> = text.chars().collect();
            let tail: String = chars[chars.len().saturating_sub(MOST_OUTPUT)..]
                .iter()
                .collect();
            io.emit.push(json!({"type": "user", "parent_tool_use_id": tool_id, "message": {"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": cid, "content": tail, "is_error": error}]}}));
            if call.report.is_some() && call.tools.is_empty() && !call.done {
                call.done = true;
                let mut m = json!({"type": "system", "subtype": "task_notification", "task_id": call.task, "tool_use_id": tool_id, "status": "completed"});
                if let Some(report) = call.report.as_ref().filter(|r| !r.is_empty()) {
                    m["summary"] = json!(report);
                }
                io.emit.push(m);
            }
        }
        _ => {}
    }
}

// ---- a chat's ACP session (AntigravityProc)

pub(crate) struct Start {
    pub cwd: String,
    pub model: String,
    pub resume: Option<String>,
    pub mode: String,
    pub instructions: Option<String>,
    pub profile: String,
    pub home: Option<String>,
    pub servers: Vec<Value>,
    pub allowed_tools: Vec<String>,
}

enum Then {
    Initialized,
    Opened,
    Unknown(Value), // (a resume agy doesn't know: a new session, with these params)
    SetMode(Option<(Value, String)>), // (the open's, else a head's request: its id and the mode)
    Model(Option<Value>, bool), // (the open's model picked, else a head's set_model: its id; by its config option)
    Prompt(Option<Value>), // (a turn's session/prompt; Some: a steer, kept for a turn of its own if refused)
}

/// agent_tools's {name: {command, args, env}} as ACP's McpServerStdio list.
pub(crate) fn mcp_servers(servers: &Value) -> Vec<Value> {
    let Some(servers) = servers.as_object() else {
        return vec![];
    };
    servers
        .iter()
        .filter(|(_, entry)| entry.is_object() && truthy(&entry["command"]))
        .map(|(name, entry)| {
            let env: Vec<Value> = entry["env"]
                .as_object()
                .map(|env| {
                    env.iter()
                        .map(|(k, v)| json!({"name": k, "value": baude_wire::py::py_str(v)}))
                        .collect()
                })
                .unwrap_or_default();
            let args = entry["args"].as_array().cloned().unwrap_or_default();
            json!({"name": name, "command": entry["command"], "args": args, "env": env})
        })
        .collect()
}

pub(crate) struct AgyWire {
    cwd: String,
    model: String,
    mode: String,
    profile: String,
    servers: Vec<Value>,
    allowed_tools: std::collections::HashSet<String>,
    instructions: Option<String>,
    resume: Option<String>,
    ids: u64,
    pending: HashMap<u64, Then>,
    thread: Option<String>,
    turn: bool,
    own_turn: Option<Instant>,
    prompts: HashSet<u64>,
    turn_error: Option<String>,
    turn_cancelled: bool,
    split: bool,
    text_parts: Vec<String>,
    text_id: Option<String>,
    thought_parts: Vec<String>,
    tools: HashMap<String, String>,
    started_at: Option<Instant>,
    config: Vec<Value>,
    available_modes: Vec<Value>,
    inputs: VecDeque<Value>,
    asks: Vec<(String, Value, Value)>, // (its key, its request id, the options)
    context_usage: Value,
    last_text: String,
    subagents: Subagents,
    poll_at: Option<Instant>,
    stopped: bool,
}

pub(crate) fn spawn(
    start: Start,
    extra_env: &std::collections::BTreeMap<String, String>,
) -> Result<(tokio::process::Command, AgyWire), String> {
    let exe = exe().ok_or_else(|| "Antigravity isn't installed".to_owned())?;
    let home = start
        .home
        .clone()
        .map(|h| realpath(&h))
        .or_else(|| resolve_home(&start.profile));
    let (args, env) = launch_spec(&exe, home.as_deref(), extra_env, false);
    let mut command = tokio::process::Command::new(&args[0]);
    command
        .args(&args[1..])
        .current_dir(&start.cwd)
        .env_clear()
        .envs(env);
    Ok((command, wire(start, home.as_deref())))
}

fn wire(start: Start, home: Option<&str>) -> AgyWire {
    AgyWire {
        cwd: start.cwd,
        model: start.model,
        mode: start.mode,
        profile: start.profile,
        servers: start.servers,
        allowed_tools: start.allowed_tools.into_iter().collect(),
        instructions: start.instructions,
        resume: start.resume,
        ids: 0,
        pending: HashMap::new(),
        thread: None,
        turn: false,
        own_turn: None,
        prompts: HashSet::new(),
        turn_error: None,
        turn_cancelled: false,
        split: false,
        text_parts: vec![],
        text_id: None,
        thought_parts: vec![],
        tools: HashMap::new(),
        started_at: None,
        config: vec![],
        available_modes: vec![],
        inputs: VecDeque::new(),
        asks: vec![],
        context_usage: json!({}),
        last_text: String::new(),
        subagents: Subagents {
            brain: brain_dir(home),
            calls: vec![],
            taken: HashSet::new(),
        },
        poll_at: None,
        stopped: false,
    }
}

fn emit(io: &mut Io, kind: &str, fields: Value) {
    let mut v = json!({"type": kind});
    if let Value::Object(fields) = fields {
        v.as_object_mut().unwrap().extend(fields);
    }
    io.emit.push(v);
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

impl AgyWire {
    /// A tool a chat's own allowed tools name (its title, or its name as normalized): run without asking.
    fn auto_allowed(&self, tool: &Value) -> bool {
        if self.allowed_tools.is_empty() {
            return false;
        }
        let title = tool["title"].as_str().unwrap_or_default().trim();
        self.allowed_tools.contains(title) || self.allowed_tools.contains(&normalize_tool(tool).0)
    }

    fn write(&self, io: &mut Io, msg: Value) {
        let mut v = json!({"jsonrpc": "2.0"});
        v.as_object_mut()
            .unwrap()
            .extend(msg.as_object().cloned().unwrap_or_default());
        io.write.push(v);
    }

    fn rpc(&mut self, io: &mut Io, method: &str, params: Value, then: Then) -> u64 {
        self.ids += 1;
        self.pending.insert(self.ids, then);
        self.write(
            io,
            json!({"id": self.ids, "method": method, "params": params}),
        );
        self.ids
    }

    fn reply(&self, io: &mut Io, rid: &Value, result: Option<Value>, error: Option<&str>) {
        let response = match error {
            Some(error) => json!({"request_id": rid, "subtype": "error", "error": error}),
            None => {
                json!({"request_id": rid, "subtype": "success", "response": result.unwrap_or(json!({}))})
            }
        };
        emit(io, "control_response", json!({"response": response}));
    }

    fn result(&mut self, io: &mut Io, error: Option<&str>, interrupted: bool) {
        let duration = self
            .started_at
            .map_or(0, |at| at.elapsed().as_millis() as u64);
        let subtype = if interrupted {
            "error_during_execution"
        } else if error.is_some() {
            "error"
        } else {
            "success"
        };
        emit(
            io,
            "result",
            json!({"subtype": subtype, "result": error.map_or(self.last_text.clone(), str::to_owned),
            "is_error": error.is_some(), "duration_ms": duration, "num_turns": 1, "usage": {}}),
        );
    }

    fn fail(&mut self, io: &mut Io, error: &str) {
        self.flush_thought(io);
        emit(io, "_stopping", json!({}));
        self.reply(io, &json!(INIT_RID), None, Some(error));
        self.result(io, Some(error), false);
        self.kill(io);
    }

    fn kill(&mut self, io: &mut Io) {
        self.stopped = true;
        self.own_turn = None;
        self.poll_at = None;
        io.kill = true;
    }

    fn initialized(&mut self, io: &mut Io, result: &Value) {
        if result["protocolVersion"] != 1 {
            return self.fail(io, "Antigravity does not support ACP v1");
        }
        let version = result["agentInfo"]["version"].as_str();
        if !supported_version(version) {
            let v = result["agentInfo"]
                .get("version")
                .map_or("None".to_owned(), said);
            return self.fail(
                io,
                &format!("Antigravity {v} cannot serve Baude; update agy to 1.5.1 or later"),
            );
        }
        let caps = if truthy(&result["agentCapabilities"]) {
            result["agentCapabilities"].clone()
        } else {
            json!({})
        };
        let mut params = json!({"cwd": self.cwd, "mcpServers": self.servers});
        if let Some(told) = self.instructions.clone().filter(|t| !t.is_empty()) {
            if !caps["sessionCapabilities"]["systemPrompt"].is_null() {
                params["systemPrompt"] =
                    json!({"mode": "append", "content": [{"type": "text", "text": told}]});
                self.instructions = None;
            } else if truthy(&caps["_meta"]["antigravity"]["systemPrompt"]["append"]) {
                params["_meta"] = json!({"antigravity": {"systemPrompt": {"append": told}}});
                self.instructions = None;
            }
        }
        if let Some(resume) = self.resume.clone() {
            let fresh = params.clone();
            params["sessionId"] = json!(resume);
            let method = if caps["sessionCapabilities"].get("resume").is_some() {
                "session/resume"
            } else if truthy(&caps["loadSession"]) {
                "session/load"
            } else {
                return self.fail(io, "Antigravity cannot resume this session");
            };
            self.rpc(io, method, params, Then::Unknown(fresh));
            return;
        }
        self.rpc(io, "session/new", params, Then::Opened);
    }

    fn opened(&mut self, io: &mut Io, result: &Value) {
        self.thread = result["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .or_else(|| self.resume.clone());
        if self.thread.is_none() {
            return self.fail(io, "Antigravity did not return a session ID");
        }
        self.set_config(
            io,
            result["configOptions"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
        );
        let modes = if truthy(&result["modes"]) {
            result["modes"].clone()
        } else {
            json!({})
        };
        self.available_modes = modes["availableModes"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if let Some(why) = self.unoffered(&self.mode.clone()) {
            return self.fail(io, &why);
        }
        let native = native(&self.mode).unwrap_or("default");
        let current = modes["currentModeId"]
            .as_str()
            .filter(|m| !m.is_empty())
            .unwrap_or("default");
        if native != current {
            // (agy opens and resumes each session in Default)
            self.rpc(
                io,
                "session/set_mode",
                json!({"sessionId": self.thread, "modeId": native}),
                Then::SetMode(None),
            );
        } else {
            self.select_model(io, None);
        }
    }

    fn ready(&mut self, io: &mut Io) {
        emit(
            io,
            "system",
            json!({"subtype": "init", "session_id": self.thread, "model": self.model}),
        );
        self.reply(
            io,
            &json!(INIT_RID),
            Some(json!({"current_permission_mode": self.mode, "commands": [],
            "applied": {"model": self.model, "effort": null}})),
            None,
        );
        self.advance(io);
    }

    /// Why this agy can't run in Baude's permission mode, or None when it can.
    fn unoffered(&self, mode: &str) -> Option<String> {
        let Some(native) = native(mode) else {
            return Some(format!("Unsupported Antigravity permission mode: {mode}"));
        };
        if native != "default" && !self.available_modes.iter().any(|m| m["id"] == native) {
            return Some(format!(
                "This Antigravity runtime does not offer {native} mode"
            ));
        }
        None
    }

    fn set_config(&mut self, io: &mut Io, options: Vec<Value>) {
        self.config = options;
        let choices = model_options(&self.config);
        if !choices.is_empty() {
            // (the host's catalog for this account: models.rs's picker, hello's list)
            emit(
                io,
                "_agy_models",
                json!({"choices": choices, "profile": self.profile}),
            );
        }
    }

    /// The chat's model picked in agy's session (for: a head's set_model's request id; None, the open's).
    fn select_model(&mut self, io: &mut Io, for_rid: Option<Value>) {
        let wanted = self.model.trim_start_matches("antigravity/").to_owned();
        if wanted == "default" {
            return self.model_done(io, for_rid, None);
        }
        let choices = model_options(&self.config);
        if !choices.is_empty()
            && !choices
                .iter()
                .any(|c| c["resolvedModel"] == wanted.as_str())
        {
            return self.model_done(
                io,
                for_rid,
                Some(format!(
                    "Antigravity model {wanted} is unavailable for this account"
                )),
            );
        }
        if !self.config.is_empty() {
            self.rpc(
                io,
                "session/set_config_option",
                json!({"sessionId": self.thread, "configId": "model", "value": wanted}),
                Then::Model(for_rid, true),
            );
        } else {
            self.rpc(
                io,
                "session/set_model",
                json!({"sessionId": self.thread, "modelId": wanted}),
                Then::Model(for_rid, false),
            );
        }
    }

    fn model_done(&mut self, io: &mut Io, for_rid: Option<Value>, error: Option<String>) {
        match (for_rid, error) {
            (None, None) => self.ready(io),
            (None, Some(e)) => self.fail(io, &e),
            (Some(rid), e) => self.reply(io, &rid, None, e.as_deref()),
        }
    }

    fn begin(&mut self) {
        self.turn = true;
        self.last_text.clear();
        self.text_parts.clear();
        self.text_id = None;
        self.thought_parts.clear();
        self.started_at = Some(Instant::now());
        self.turn_error = None;
        self.turn_cancelled = false;
    }

    fn advance(&mut self, io: &mut Io) {
        if self.thread.is_none() || self.turn || self.inputs.is_empty() {
            return;
        }
        let msg = self.inputs.pop_front().unwrap();
        self.begin();
        self.tools.clear();
        let content = msg["message"].get("content").cloned().unwrap_or(json!(""));
        let mut prompt = match content_blocks(&content) {
            Ok(p) => p,
            Err(e) => return self.finish(io, Some(e), false),
        };
        if let Some(told) = self.instructions.take().filter(|t| !t.is_empty()) {
            prompt.insert(0, json!({"type": "text", "text": told}));
        }
        let rid = self.rpc(
            io,
            "session/prompt",
            json!({"sessionId": self.thread, "prompt": prompt}),
            Then::Prompt(None),
        );
        self.prompts.insert(rid);
    }

    /// A message sent while a turn's going given to it at once (agy's steer); one it refuses kept for a turn of its own.
    fn steer(&mut self, io: &mut Io, msg: Value) {
        let content = msg["message"].get("content").cloned().unwrap_or(json!(""));
        let Ok(prompt) = content_blocks(&content) else {
            self.inputs.push_back(msg);
            return;
        };
        self.split = true;
        let rid = self.rpc(
            io,
            "session/prompt",
            json!({"sessionId": self.thread, "prompt": prompt}),
            Then::Prompt(Some(msg)),
        );
        self.prompts.insert(rid);
    }

    fn prompt_over(&mut self, io: &mut Io, rid: u64, error: Option<String>, cancelled: bool) {
        self.prompts.remove(&rid);
        if self.turn_error.is_none() {
            self.turn_error = error;
        }
        self.turn_cancelled |= cancelled;
        if !self.prompts.is_empty() || !self.turn {
            return;
        }
        let (error, interrupted) = (
            self.turn_error.clone(),
            self.turn_cancelled && self.turn_error.is_none(),
        );
        self.finish(io, error, interrupted);
    }

    /// agy said something: with no turn going, one of its own begun (a call's end alone isn't); with one of its own
    /// going, its quiet timer started again.
    fn said_unprompted(&mut self, kind: &str, update: &Value) {
        if self.turn && self.own_turn.is_none() {
            return;
        }
        if !self.turn {
            if matches!(kind, "tool_call" | "tool_call_update")
                && update["toolCallId"]
                    .as_str()
                    .is_some_and(|t| self.tools.contains_key(t))
            {
                return;
            }
            self.begin();
        }
        self.own_turn = Some(Instant::now() + OWN_TURN_QUIET);
    }

    fn own_turn_quiet(&mut self, io: &mut Io, interrupted: bool) {
        if self.own_turn.take().is_none() {
            return;
        }
        self.finish(io, None, interrupted);
    }

    fn finish(&mut self, io: &mut Io, error: Option<String>, interrupted: bool) {
        self.flush_thought(io);
        self.flush_text(io);
        let mut error = error;
        if error.is_none()
            && !interrupted
            && let Some(reset) = quota_reset(&self.last_text, now())
        {
            // (its quota notice: the turn a usage limit's stopped, as Claude's and Codex's are, BaudeInternal#346)
            emit(io, "_limit_reset", json!({"reset": reset}));
            emit(
                io,
                "_agy_exhausted",
                json!({"reset": reset, "profile": self.profile, "model": self.model}),
            );
            error = Some(baude_wire::py::strip(&self.last_text).to_owned());
        }
        self.turn = false;
        self.asks.clear();
        self.result(io, error.as_deref(), interrupted);
        self.advance(io);
    }

    fn text(&mut self, io: &mut Io, update: &Value, thinking: bool) {
        let block = &update["content"];
        if block["type"] != "text" || !truthy(&block["text"]) {
            return;
        }
        let text = said(&block["text"]);
        if self.split {
            self.split = false;
            self.flush_thought(io);
            self.flush_text(io);
        }
        if thinking {
            self.flush_text(io);
            self.thought_parts.push(text);
            return;
        }
        self.flush_thought(io);
        if self.text_parts.is_empty() {
            let id = new_id();
            self.text_id = Some(id.clone());
            emit(
                io,
                "stream_event",
                json!({"event": {"type": "message_start", "message": {"id": id}}}),
            );
            emit(
                io,
                "stream_event",
                json!({"event": {"type": "content_block_start", "index": 0, "content_block": {"type": "text"}}}),
            );
        }
        self.text_parts.push(text.clone());
        self.last_text.push_str(&text);
        emit(
            io,
            "stream_event",
            json!({"event": {"type": "content_block_delta", "index": 0, "delta": {"type": "text_delta", "text": text}}}),
        );
    }

    fn flush_thought(&mut self, io: &mut Io) {
        if !self.thought_parts.is_empty() {
            emit(
                io,
                "assistant",
                json!({"message": {"id": new_id(), "role": "assistant", "model": self.model,
                "content": [{"type": "thinking", "thinking": self.thought_parts.concat()}]}}),
            );
            self.thought_parts.clear();
        }
    }

    fn flush_text(&mut self, io: &mut Io) {
        if !self.text_parts.is_empty() {
            emit(
                io,
                "assistant",
                json!({"message": {"id": self.text_id, "role": "assistant", "model": self.model,
                "content": [{"type": "text", "text": self.text_parts.concat()}]}}),
            );
            self.text_parts.clear();
            self.text_id = None;
        }
    }

    fn tool(&mut self, io: &mut Io, update: &Value) {
        let Some(tool_id) = update["toolCallId"]
            .as_str()
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
        else {
            return;
        };
        if !self.tools.contains_key(&tool_id) {
            self.flush_thought(io);
            self.flush_text(io);
            let (name, inp) = normalize_tool(update);
            self.tools.insert(tool_id.clone(), name.clone());
            emit(
                io,
                "assistant",
                json!({"message": {"id": tool_id, "role": "assistant", "content": [
                {"type": "tool_use", "id": tool_id, "name": name, "input": inp}]}}),
            );
            if name == "Agent" {
                self.subagents.started(io, &tool_id, &inp);
            }
        }
        if matches!(update["status"].as_str(), Some("completed" | "failed")) {
            let mut output = tool_output(update);
            let chars: Vec<char> = output.chars().collect();
            if chars.len() > MOST_OUTPUT {
                output = format!(
                    "[Earlier output truncated]\n{}",
                    chars[chars.len() - MOST_OUTPUT..]
                        .iter()
                        .collect::<String>()
                );
            }
            emit(
                io,
                "user",
                json!({"message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": tool_id,
                "content": output, "is_error": update["status"] == "failed"}]}}),
            );
            self.tools.remove(&tool_id);
        }
    }

    fn event(&mut self, io: &mut Io, method: &str, rid: Option<Value>, params: &Value) {
        if method == "session/update" {
            if params.get("sessionId").and_then(Value::as_str) != self.thread.as_deref()
                || self.thread.is_none()
            {
                return;
            }
            let update = if truthy(&params["update"]) {
                params["update"].clone()
            } else {
                json!({})
            };
            let kind = update["sessionUpdate"].as_str().unwrap_or("").to_owned();
            if matches!(
                kind.as_str(),
                "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update"
            ) {
                self.said_unprompted(&kind, &update);
            }
            match kind.as_str() {
                "agent_message_chunk" => self.text(io, &update, false),
                "agent_thought_chunk" => self.text(io, &update, true),
                "tool_call" | "tool_call_update" => self.tool(io, &update),
                "config_option_update" => self.set_config(
                    io,
                    update["configOptions"]
                        .as_array()
                        .cloned()
                        .unwrap_or_default(),
                ),
                "usage_update" => {
                    self.context_usage = json!({"totalTokens": update.get("used").cloned().unwrap_or(Value::Null),
                        "maxTokens": update.get("size").cloned().unwrap_or(Value::Null), "showWithoutLimit": true});
                    emit(
                        io,
                        "system",
                        json!({"subtype": "codex_context", "usage": self.context_usage}),
                    );
                    let cost = if update["cost"].is_object() {
                        update["cost"].clone()
                    } else {
                        json!({})
                    };
                    if let (Some(used), Some(size)) =
                        (update["used"].as_i64(), update["size"].as_i64())
                    {
                        let amount = cost["amount"].as_f64();
                        if let Err(e) = baude_accounts::note_antigravity_usage(
                            &self.profile,
                            self.thread.as_deref().unwrap_or(""),
                            used,
                            size,
                            amount,
                            cost["currency"].as_str(),
                        ) {
                            emit(
                                io,
                                "_stderr",
                                json!({"text": format!("Antigravity usage could not be saved: {}", crate::accounts::said(&e))}),
                            );
                        }
                    }
                }
                _ => {}
            }
        } else if method == "session/request_permission"
            && let Some(rid) = rid
        {
            let tool = if truthy(&params["toolCall"]) {
                params["toolCall"].clone()
            } else {
                json!({})
            };
            let options = params["options"].as_array().cloned().unwrap_or_default();
            if self.mode == "bypassPermissions" || self.auto_allowed(&tool) {
                let choice = options
                    .iter()
                    .find(|o| o["kind"] == "allow_once")
                    .or_else(|| options.iter().find(|o| o["kind"] == "allow_always"));
                if let Some(choice) = choice {
                    return self.write(io, json!({"id": rid, "result": {"outcome": {"outcome": "selected", "optionId": choice["optionId"]}}}));
                }
            }
            if let Some(key) = crate::sessions::ask_key(&rid) {
                self.asks.retain(|(k, _, _)| *k != key);
                self.asks.push((key, rid.clone(), Value::Array(options)));
            }
            let (name, inp) = normalize_tool(&tool);
            emit(
                io,
                "control_request",
                json!({"request_id": rid, "request": {"subtype": "can_use_tool", "tool_name": name,
                "input": inp, "tool_use_id": tool.get("toolCallId").cloned().unwrap_or(Value::Null)}}),
            );
        } else if let Some(rid) = rid {
            self.write(io, json!({"id": rid, "error": {"code": -32601, "message": format!("Unsupported Antigravity request: {method}")}}));
        }
    }

    fn decide(&mut self, io: &mut Io, rid: &Value, allowed: bool) {
        let key = crate::sessions::ask_key(rid);
        let (rid, options) = match self
            .asks
            .iter()
            .position(|(k, _, _)| Some(k) == key.as_ref())
        {
            Some(i) => {
                let (_, rid, options) = self.asks.remove(i);
                (rid, options)
            }
            None => (rid.clone(), json!([])),
        };
        let kinds: &[&str] = if allowed {
            &["allow_once", "allow_always"]
        } else {
            &["reject_once", "reject_always"]
        };
        let choice = options
            .as_array()
            .into_iter()
            .flatten()
            .find(|o| o["kind"].as_str().is_some_and(|k| kinds.contains(&k)));
        let outcome = match choice {
            Some(c) => json!({"outcome": "selected", "optionId": c["optionId"]}),
            None => json!({"outcome": "cancelled"}),
        };
        self.write(io, json!({"id": rid, "result": {"outcome": outcome}}));
    }

    fn request(&mut self, io: &mut Io, rid: &Value, request: &Value) {
        let subtype = request.get("subtype").unwrap_or(&Value::Null);
        match subtype.as_str() {
            Some("get_context_usage") => {
                self.reply(io, rid, Some(self.context_usage.clone()), None)
            }
            Some("get_settings") => self.reply(
                io,
                rid,
                Some(json!({"applied": {"model": self.model, "effort": null}})),
                None,
            ),
            Some("interrupt") => {
                if self.own_turn.is_some() {
                    // (agy's own: no prompt to cancel, so over now)
                    self.write(
                        io,
                        json!({"method": "session/cancel", "params": {"sessionId": self.thread}}),
                    );
                    self.reply(io, rid, Some(json!({"running": true})), None);
                    return self.own_turn_quiet(io, true);
                }
                if self.turn {
                    for (_, ask, _) in std::mem::take(&mut self.asks) {
                        self.write(
                            io,
                            json!({"id": ask, "result": {"outcome": {"outcome": "cancelled"}}}),
                        );
                    }
                    self.write(
                        io,
                        json!({"method": "session/cancel", "params": {"sessionId": self.thread}}),
                    );
                }
                self.reply(io, rid, Some(json!({"running": self.turn})), None);
            }
            Some("set_model")
                if said(request.get("model").unwrap_or(&json!(""))).starts_with("antigravity/") =>
            {
                self.model = said(&request["model"]);
                self.select_model(io, Some(rid.clone()));
            }
            Some("set_permission_mode") => {
                let wanted = if truthy(&request["mode"]) {
                    said(&request["mode"])
                } else {
                    "default".to_owned()
                };
                if self.unoffered(&wanted).is_some() {
                    return self.reply(
                        io,
                        rid,
                        None,
                        Some("Antigravity does not support that permission mode"),
                    );
                }
                let native = native(&wanted).unwrap();
                self.rpc(
                    io,
                    "session/set_mode",
                    json!({"sessionId": self.thread, "modeId": native}),
                    Then::SetMode(Some((rid.clone(), wanted))),
                );
            }
            Some("apply_flag_settings") => self.reply(io, rid, None, None),
            _ => self.reply(
                io,
                rid,
                None,
                Some(&format!(
                    "Antigravity backend does not support {}",
                    said(subtype)
                )),
            ),
        }
    }

    fn answered(&mut self, io: &mut Io, rid: &Value, msg: &Value) {
        let Some(then) = rid.as_u64().and_then(|r| self.pending.remove(&r)) else {
            return;
        };
        let error = msg.get("error").map(|e| {
            let e = e.as_object().cloned().unwrap_or_default();
            e.get("message")
                .filter(|m| truthy(m))
                .map_or("Antigravity request failed".to_owned(), said)
        });
        let result = msg
            .get("result")
            .filter(|r| truthy(r))
            .cloned()
            .unwrap_or(json!({}));
        let rid = rid.as_u64().unwrap();
        match (then, error) {
            (Then::Initialized, None) => self.initialized(io, &result),
            (Then::Opened, None) => self.opened(io, &result),
            (Then::Unknown(_), None) => self.opened(io, &result),
            (Then::Unknown(fresh), Some(_)) => {
                // (a session this agy has never seen or has dropped: a new one, the message still sent)
                self.resume = None;
                self.rpc(io, "session/new", fresh, Then::Opened);
            }
            (Then::SetMode(None), None) => self.select_model(io, None),
            (Then::SetMode(Some((for_rid, wanted))), None) => {
                self.mode = wanted;
                self.reply(io, &for_rid, None, None);
            }
            (Then::SetMode(Some((for_rid, _))), Some(e)) => {
                self.reply(io, &for_rid, None, Some(&e))
            }
            (Then::Model(for_rid, by_config), None) => {
                if by_config {
                    let options = result["configOptions"]
                        .as_array()
                        .filter(|o| !o.is_empty())
                        .cloned()
                        .unwrap_or_else(|| self.config.clone());
                    self.set_config(io, options);
                }
                self.model_done(io, for_rid, None);
            }
            (Then::Model(for_rid, _), Some(e)) => self.model_done(io, for_rid, Some(e)),
            (Then::Prompt(steer), None) => {
                let reason = result.get("stopReason").cloned().unwrap_or(Value::Null);
                let error = (!reason.is_null() && reason != "end_turn" && reason != "cancelled")
                    .then(|| said(&reason));
                drop(steer);
                self.prompt_over(io, rid, error, reason == "cancelled");
            }
            (Then::Prompt(Some(steer)), Some(_)) => {
                self.inputs.push_back(steer);
                self.prompt_over(io, rid, None, false);
            }
            (Then::Prompt(None), Some(e)) => self.prompt_over(io, rid, Some(e), false),
            (Then::Initialized | Then::Opened | Then::SetMode(None), Some(e)) => self.fail(io, &e),
        }
    }

    /// Its timers asked for: its own turn's quiet, its subagents' records looked at again.
    fn rewake(&mut self, io: &mut Io) {
        if self.stopped {
            io.wake = Some(None);
            return;
        }
        if self.subagents.open() && self.poll_at.is_none() {
            self.poll_at = Some(Instant::now() + POLL);
        }
        if !self.subagents.open() {
            self.poll_at = None;
        }
        let at = [self.own_turn, self.poll_at].into_iter().flatten().min();
        io.wake = Some(at.map(|at| at.saturating_duration_since(Instant::now())));
    }
}

impl Wire for AgyWire {
    fn start(&mut self, io: &mut Io) {
        self.rpc(io, "initialize", json!({"protocolVersion": 1,
            "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
            "clientInfo": {"name": "baude", "title": "Baude", "version": "1"}}), Then::Initialized);
    }

    fn out(&mut self, line: &str, io: &mut Io) {
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            if !line.trim().is_empty() {
                emit(io, "_stderr", json!({"text": line.trim()}));
            }
            return;
        };
        if !msg.is_object() {
            return;
        }
        let rid = msg.get("id").filter(|r| !r.is_null()).cloned();
        match msg.get("method").filter(|m| truthy(m)) {
            Some(method) => {
                let params = msg
                    .get("params")
                    .filter(|p| truthy(p))
                    .cloned()
                    .unwrap_or(json!({}));
                self.event(io, &said(method), rid, &params);
            }
            None => self.answered(io, rid.as_ref().unwrap_or(&Value::Null), &msg),
        }
        self.rewake(io);
    }

    fn input(&mut self, msg: Value, io: &mut Io) {
        match msg["type"].as_str() {
            Some("user") => {
                if self.turn && !self.prompts.is_empty() {
                    self.steer(io, msg);
                } else {
                    self.inputs.push_back(msg);
                    self.advance(io);
                }
            }
            Some("control_response") => {
                let answer = &msg["response"];
                self.decide(
                    io,
                    &answer["request_id"].clone(),
                    answer["response"]["behavior"] == "allow",
                );
            }
            Some("control_request") => {
                self.request(io, &msg["request_id"].clone(), &msg["request"].clone())
            }
            _ => {}
        }
        self.rewake(io);
    }

    fn tick(&mut self, io: &mut Io) {
        let now = Instant::now();
        if self.own_turn.is_some_and(|at| at <= now) {
            self.own_turn_quiet(io, false);
        }
        if self.poll_at.is_some_and(|at| at <= now) {
            self.poll_at = None;
            let thread = self.thread.clone();
            self.subagents.poll(io, thread.as_deref(), &self.model);
        }
        self.rewake(io);
    }
}

// ---- a disposable session: signed in, and the models it offers (probe)

/// Whether an account (profile; or an isolated directory, home) is signed in, and the models its agy offers: a
/// disposable ACP session asked, in a folder of its own, for at most timeout.
pub(crate) fn probe(
    exe: &Path,
    profile: &str,
    home: Option<&str>,
    timeout: Duration,
) -> (bool, Vec<Value>) {
    let Ok(folder) = tempfile_dir() else {
        return (false, vec![]);
    };
    let home = home.map(realpath).or_else(|| resolve_home(profile));
    let (args, env) = launch_spec(exe, home.as_deref(), &Default::default(), false);
    let start = Start {
        cwd: folder.to_string_lossy().into_owned(),
        model: "antigravity/default".into(),
        resume: None,
        mode: "default".into(),
        instructions: None,
        profile: profile.to_owned(),
        home: home.clone(),
        servers: vec![],
        allowed_tools: vec![],
    };
    let mut wire = wire(start, home.as_deref());
    let mut cmd = std::process::Command::new(&args[0]);
    cmd.args(&args[1..])
        .current_dir(&folder)
        .env_clear()
        .envs(env)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null());
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let (mut authed, mut found) = (false, vec![]);
    if let Ok(mut child) = cmd.spawn() {
        let mut stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in
                std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok)
            {
                if tx.send(line).is_err() {
                    return;
                }
            }
        });
        let deadline = Instant::now() + timeout;
        let mut io = Io::default();
        wire.start(&mut io);
        'run: loop {
            for v in io.write.drain(..) {
                if let Some(w) = stdin.as_mut() {
                    let mut line = serde_json::to_vec(&v).unwrap();
                    line.push(b'\n');
                    if std::io::Write::write_all(w, &line).is_err() {
                        stdin = None;
                    }
                }
            }
            for v in io.emit.drain(..) {
                if v["type"] == "_agy_models" {
                    found.extend(v["choices"].as_array().cloned().unwrap_or_default());
                }
                if v["type"] == "control_response" {
                    authed = v["response"]["subtype"] == "success";
                    break 'run;
                }
            }
            if io.kill {
                break;
            }
            match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
                Ok(line) => wire.out(&line, &mut io),
                Err(_) => break,
            }
        }
        drop(stdin);
        let pid = child.id() as i32;
        unsafe { libc::kill(-pid, libc::SIGTERM) };
        std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            unsafe { libc::kill(-pid, libc::SIGKILL) };
            let _ = child.wait();
        });
    }
    let _ = std::fs::remove_dir_all(&folder);
    (authed, found)
}

fn tempfile_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("baude-antigravity-{}", &new_id()[..8]));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

// ---- the catalog: each account's models, and whether the CLI's own sign-in is signed in (server.py's)

#[derive(Default)]
struct Catalogs {
    by_profile: HashMap<String, Vec<Value>>,
    refresh_at: HashMap<String, Instant>,
    refreshing: HashSet<String>,
    again: HashSet<String>,
    cli_authed: bool,
    cli_checked: bool,
}

static CATALOGS: LazyLock<Mutex<Catalogs>> = LazyLock::new(|| Mutex::new(Catalogs::default()));
static HOST: Mutex<Option<Weak<crate::ownwatch::ServerLock>>> = Mutex::new(None);

pub(crate) fn start(host: &crate::server::Host) {
    *HOST.lock().unwrap() = Some(std::sync::Arc::downgrade(host));
}

fn changed() {
    let host = HOST.lock().unwrap().as_ref().and_then(Weak::upgrade);
    if let Some(host) = host {
        host.lock().unwrap().info_dirty = true;
    }
}

/// An account's models (None: the one selected), as last found; looked for again on a thread of its own once due.
pub(crate) fn models(profile: Option<&str>) -> Vec<Value> {
    let Some(exe) = exe() else {
        let mut c = CATALOGS.lock().unwrap();
        c.cli_authed = false;
        c.cli_checked = true;
        return vec![];
    };
    if profile.is_none() && cli_pending() {
        cli_signed_in();
    }
    let profile = profile.map_or_else(|| baude_accounts::selected("antigravity"), str::to_owned);
    let mut c = CATALOGS.lock().unwrap();
    if !c.refreshing.contains(&profile)
        && c.refresh_at
            .get(&profile)
            .is_none_or(|at| Instant::now() >= *at)
    {
        c.refreshing.insert(profile.clone());
        let p = profile.clone();
        std::thread::Builder::new()
            .name("agy-models".into())
            .spawn(move || refresh(&exe, &p))
            .ok();
    }
    c.by_profile
        .get(&profile)
        .cloned()
        .unwrap_or_else(|| vec![default_choice()])
}

fn refresh(exe: &Path, profile: &str) {
    // (agy unpacks a large runtime on launch: a failed sign-in mustn't start a probe every minute)
    let (signed_in, choices) = probe(exe, profile, None, Duration::from_secs(90));
    let again = {
        let mut c = CATALOGS.lock().unwrap();
        c.refresh_at.insert(
            profile.to_owned(),
            Instant::now() + Duration::from_secs(if signed_in { 300 } else { 600 }),
        );
        c.refreshing.remove(profile);
        let mut was_changed = false;
        if profile.is_empty() {
            if c.cli_authed != signed_in {
                c.cli_authed = signed_in;
                was_changed = true;
            }
            if !signed_in {
                c.by_profile.remove("");
            }
            c.cli_checked = true;
        }
        if !choices.is_empty() && c.by_profile.get(profile) != Some(&choices) {
            c.by_profile.insert(profile.to_owned(), choices);
            was_changed = true;
        }
        if was_changed {
            drop(c);
            changed();
            c = CATALOGS.lock().unwrap();
        }
        let again = c.again.remove(profile);
        if again {
            c.refresh_at.remove(profile);
        }
        again
    };
    if again {
        models(Some(profile));
    }
}

/// Whether the first look at the CLI's own sign-in hasn't answered yet.
pub(crate) fn cli_pending() -> bool {
    !CATALOGS.lock().unwrap().cli_checked
}

/// Whether the CLI's own sign-in is signed in (a look started in the background when it's stale).
pub(crate) fn cli_signed_in() -> bool {
    let Some(exe) = exe() else {
        let mut c = CATALOGS.lock().unwrap();
        c.cli_authed = false;
        c.cli_checked = true;
        return false;
    };
    let mut c = CATALOGS.lock().unwrap();
    if !c.refreshing.contains("") && c.refresh_at.get("").is_none_or(|at| Instant::now() >= *at) {
        c.refreshing.insert(String::new());
        std::thread::Builder::new()
            .name("agy-models".into())
            .spawn(move || refresh(&exe, ""))
            .ok();
    }
    c.cli_authed
}

/// An account's sign-in confirmed: its models looked for now (once more after a look already going); a new chat's
/// account made this one where the one selected can't run.
pub(crate) fn signed_in(server: &mut Server, profile: &str) {
    let busy = {
        let mut c = CATALOGS.lock().unwrap();
        c.refresh_at.remove(profile);
        let chosen = baude_accounts::selected("antigravity");
        let stuck = chosen != profile
            && (baude_accounts::disabled(&baude_accounts::usage_key("antigravity", &chosen))
                || if chosen.is_empty() {
                    !c.cli_authed
                } else {
                    baude_accounts::account(&chosen).is_none()
                });
        drop(c);
        if stuck && !profile.is_empty() {
            crate::accounts::account_kept(server, "antigravity", profile);
        }
        let mut c = CATALOGS.lock().unwrap();
        if c.refreshing.contains(profile) {
            c.again.insert(profile.to_owned());
            true
        } else {
            false
        }
    };
    if !busy {
        models(Some(profile));
    }
}

/// What a chat's agy said its account's models are (its session's config). Whether that's news (heads told: the
/// caller holds the host).
pub(crate) fn model_update(choices: Vec<Value>, profile: &str) -> bool {
    let mut c = CATALOGS.lock().unwrap();
    let mut was_changed = false;
    if profile.is_empty() && !choices.is_empty() {
        if !c.cli_authed {
            c.cli_authed = true;
            was_changed = true;
        }
        c.cli_checked = true;
    }
    if !choices.is_empty() && c.by_profile.get(profile) != Some(&choices) {
        c.by_profile.insert(profile.to_owned(), choices);
        c.refresh_at.insert(
            profile.to_owned(),
            Instant::now() + Duration::from_secs(300),
        );
        was_changed = true;
    }
    was_changed
}
