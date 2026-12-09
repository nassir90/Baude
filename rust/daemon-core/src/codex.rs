//! Codex's App Server (baudelib/codex.py, with rpcsession.py's JSON-RPC): a chat's Codex thread spoken to over stdio
//! and said as Claude Code's stream-json (CodexWire, an agent.rs Wire), its model list (list_models, the catalog
//! hello lists), and a ChatGPT plan's quota (rate_limits: usage, and when a limit that stopped a turn resets).

use std::{
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex, Weak},
    time::{Duration, Instant},
};

use regex::Regex;
use serde::{Deserialize, Deserializer, Serialize, de::IgnoredAny};
use serde_json::{Map, Number, Value, json};

use crate::{
    agent::{Io, Wire},
    wording::say,
};

const LEVELS: [&str; 5] = ["TRACE", "DEBUG", "INFO", "WARN", "ERROR"];
const MAX_IMAGE: u64 = 8 << 20; // (bytes of a picture Codex looked at, at most, shown in its chat)
// Codex's own housekeeping (usage reporting, telemetry): nothing the user can do about it, at any level.
const QUIET_TARGETS: [&str; 3] = ["codex_analytics", "codex_otel", "codex_feedback"];
const SIGN_IN_ERRORS: [&str; 2] = [
    "codex account authentication required",
    "chatgpt authentication required",
];
pub(crate) const MODES: [&str; 3] = ["default", "auto", "bypassPermissions"];

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap());
// (a directive Codex's model writes on a line of its own for Codex's own app to draw: ::browser-complete{title="…"},
// ::git-stage{cwd="…"}: its title said in italics, one with none left out, BaudeInternal#511)
static DIRECTIVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^[ \t]*::([a-z][\w-]*)\{([^\n]*)\}[ \t]*$\n?").unwrap());
static DIRECTIVE_TITLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\btitle="((?:[^"\\]|\\.)*)""#).unwrap());
static NOT_SUPPORTED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"The '([^']+)' model is not supported when using Codex with a ChatGPT account")
        .unwrap()
});
static UNKNOWN_PROCESS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"write_stdin failed: Unknown process id\b").unwrap());
// (its tracing log as plain text: "2026-11-28T13:37:40.022626Z ERROR codex_core::tools::router: error=apply_patch …")
static PLAIN_LOG: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:\d{4}-\d\d-\d\dT\S+\s+)?(TRACE|DEBUG|INFO|WARN|ERROR)\s+([A-Za-z_][\w:]*):\s?(.*)$",
    )
    .unwrap()
});

fn lstrip(s: &str) -> &str {
    s.trim_start_matches(char::is_whitespace)
}

fn rstrip(s: &str) -> &str {
    s.trim_end_matches(char::is_whitespace)
}

fn strip(s: &str) -> &str {
    str::trim(s)
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ---- reading what Codex sends: its fields as they're used

/// A field that's what it should be (Is), or something else (Not: there, but not that).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Loose<T> {
    Is(T),
    Not(IgnoredAny),
}

impl<T> Loose<T> {
    fn get(&self) -> Option<&T> {
        match self {
            Loose::Is(t) => Some(t),
            Loose::Not(_) => None,
        }
    }
}

/// A field's value as Python's str() says it (a string its text, anything else its JSON), null's "null" too.
#[derive(Clone, Debug, Default)]
struct Said(String);

impl<'de> Deserialize<'de> for Said {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (any JSON: only its text is kept)
        Ok(Said(crate::text::str_of(&Value::deserialize(d)?)))
    }
}

/// Whether a field's value is truthy, as Python's bool() has it (whatever JSON it is).
#[derive(Clone, Copy, Debug, Default)]
struct Truthy(bool);

impl<'de> Deserialize<'de> for Truthy {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        // (any JSON: only whether it's truthy is kept)
        Ok(Truthy(crate::state::truthy(&Value::deserialize(d)?)))
    }
}

/// A count of tokens, from an integer or a float (cut to a whole one); anything else 0.
fn count<'de, D: Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    // (any JSON: a number's count kept)
    let v = Value::deserialize(d)?;
    Ok(v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0))
}

/// A text field that's a string and isn't empty.
fn text_of(v: &Option<Loose<String>>) -> &str {
    v.as_ref().and_then(Loose::get).map_or("", String::as_str)
}

/// One of Codex's JSON-RPC lines: a request or notification of its own (method), or the answer to one of ours.
#[derive(Deserialize)]
struct Incoming {
    #[serde(default)]
    id: Option<Value>,
    #[serde(default)]
    method: Option<Loose<String>>,
    // (a request's params, or an answer's result: decoded as the method, or the request it answers, says)
    #[serde(default)]
    params: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<Loose<RpcError>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RpcError {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default)]
    message: Option<Said>,
}

impl Incoming {
    fn method(&self) -> Option<&str> {
        self.method
            .as_ref()
            .and_then(Loose::get)
            .map(String::as_str)
            .filter(|m| !m.is_empty())
    }

    /// The error it answers with, as its message says it (Codex request failed, if it says none).
    fn error(&self) -> Option<(Option<i64>, String)> {
        self.error.as_ref().map(|e| {
            let e = e.get().cloned().unwrap_or_default();
            let message = e
                .message
                .map(|m| m.0)
                .filter(|m| !m.is_empty() && m != "null");
            (
                e.code,
                message.unwrap_or_else(|| "Codex request failed".to_owned()),
            )
        })
    }

    /// Its result, decoded as the request it answers wants it (its Default if there's none, or it isn't that).
    fn result<T: serde::de::DeserializeOwned + Default>(&self) -> T {
        decoded(self.result.clone())
    }
}

/// What's decoded where it's wanted, its Default if it isn't what it should be (as a missing field is).
fn decoded<T: serde::de::DeserializeOwned + Default>(value: Option<Value>) -> T {
    value
        .filter(crate::state::truthy)
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default()
}

// ---- what's sent to Codex

#[derive(Serialize)]
struct Request<P> {
    id: u64,
    method: &'static str,
    params: P,
}

#[derive(Serialize)]
struct Notification {
    method: &'static str,
}

#[derive(Serialize)]
struct Answer<R> {
    id: Value,
    result: R,
}

#[derive(Serialize)]
struct Refusal {
    id: Value,
    error: RpcErrorOut,
}

#[derive(Serialize)]
struct RpcErrorOut {
    code: i64,
    message: String,
}

/// A message to Codex, as it's written.
fn line(msg: impl Serialize) -> Value {
    serde_json::to_value(msg).expect("a Codex message encodes")
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitializeParams {
    client_info: ClientInfo,
}

#[derive(Serialize)]
struct ClientInfo {
    name: &'static str,
    version: &'static str,
}

/// How a thread (thread/start's, thread/resume's) or a turn (turn/start's) may act: who approves, and its sandbox.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Permissions {
    approval_policy: &'static str,
    approvals_reviewer: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox_policy: Option<SandboxPolicy>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum SandboxPolicy {
    #[serde(rename_all = "camelCase")]
    ReadOnly {
        network_access: bool,
    },
    DangerFullAccess,
    #[serde(rename_all = "camelCase")]
    WorkspaceWrite {
        writable_roots: Vec<String>,
        network_access: bool,
        exclude_tmpdir_env_var: bool,
        exclude_slash_tmp: bool,
    },
}

/// Manual and automatic review use the same workspace sandbox; writable: folders it may write besides its own
/// (a Bot's memory's), a turn's (a thread's are its config's: writable_config).
pub(crate) fn permission_params(
    mode: &str,
    turn: bool,
    read_only: bool,
    writable: &[String],
) -> Permissions {
    if read_only {
        return Permissions {
            approval_policy: "on-request",
            approvals_reviewer: "user",
            sandbox: (!turn).then_some("read-only"),
            sandbox_policy: turn.then_some(SandboxPolicy::ReadOnly {
                network_access: false,
            }),
        };
    }
    let full = mode == "bypassPermissions";
    Permissions {
        approval_policy: if full { "never" } else { "on-request" },
        approvals_reviewer: if mode == "auto" {
            "auto_review"
        } else {
            "user"
        },
        sandbox: (!turn).then_some(if full {
            "danger-full-access"
        } else {
            "workspace-write"
        }),
        sandbox_policy: turn.then(|| {
            if full {
                SandboxPolicy::DangerFullAccess
            } else {
                SandboxPolicy::WorkspaceWrite {
                    writable_roots: writable.to_vec(),
                    network_access: false,
                    exclude_tmpdir_env_var: false,
                    exclude_slash_tmp: false,
                }
            }
        }),
    }
}

/// A thread's config: its MCP servers, and the folders it may write besides its own.
#[derive(Clone, Debug, Default, Serialize)]
pub(crate) struct ThreadConfig {
    #[serde(skip_serializing_if = "Option::is_none")]
    mcp_servers: Option<McpServers>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sandbox_workspace_write: Option<WorkspaceWrite>,
}

#[derive(Clone, Debug, Serialize)]
struct WorkspaceWrite {
    writable_roots: Vec<String>,
}

/// A thread's config (thread/start's, thread/resume's) for the folders it may write besides its own
/// (permission_params's writable): only where it writes in a workspace sandbox.
fn writable_config(mode: &str, writable: &[String], read_only: bool) -> Option<WorkspaceWrite> {
    (!(read_only || writable.is_empty() || mode == "bypassPermissions")).then(|| WorkspaceWrite {
        writable_roots: writable.to_vec(),
    })
}

/// thread/start's and thread/resume's params.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ThreadParams {
    cwd: String,
    #[serde(flatten)]
    permissions: Permissions,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    thread_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    exclude_turns: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ephemeral: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    config: Option<ThreadConfig>,
    #[serde(skip_serializing_if = "Option::is_none")]
    developer_instructions: Option<String>,
}

/// One of a turn's input items (Codex's UserInput).
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum UserInput {
    Text {
        text: String,
        text_elements: [(); 0],
    },
    Image {
        url: String,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TurnParams<'a> {
    thread_id: Option<&'a str>,
    input: Vec<UserInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_user_message_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    effort: Option<String>,
    #[serde(flatten)]
    permissions: Permissions,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SteerParams<'a> {
    thread_id: Option<&'a str>,
    expected_turn_id: Option<&'a str>,
    input: Vec<UserInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    client_user_message_id: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InterruptParams<'a> {
    thread_id: Option<&'a str>,
    turn_id: &'a str,
}

#[derive(Serialize)]
struct Decision<'a> {
    decision: &'a str,
}

#[derive(Serialize)]
struct Elicited<'a> {
    action: &'a str,
    content: Option<()>,
}

#[derive(Default, Serialize)]
struct ModelListParams {
    #[serde(skip_serializing_if = "Option::is_none")]
    cursor: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RateLimitsParams {
    exclude_reset_credit_details: bool,
}

/// text with Codex's directives (DIRECTIVE) said as their titles, in italics, on their lines, else left out.
pub(crate) fn directives(text: &str) -> String {
    if !text.contains("::") {
        return text.to_owned();
    }
    DIRECTIVE
        .replace_all(text, |m: &regex::Captures| {
            let Some(title) = DIRECTIVE_TITLE.captures(&m[2]) else {
                return String::new();
            };
            let words = strip(&title[1].replace("\\\"", "\"")).replace('*', "\\*");
            if words.is_empty() {
                String::new()
            } else {
                format!("*{words}*\n")
            }
        })
        .into_owned()
}

/// One line of Codex's tracing log, as JSON.
#[derive(Deserialize)]
struct LogLine {
    #[serde(default)]
    level: Option<Said>,
    #[serde(default)]
    target: Option<Said>,
    // (a log record's fields: any names, any JSON, said as they are)
    #[serde(default)]
    fields: Option<Loose<Map<String, Value>>>,
}

/// (level, target, fields) of one line of Codex's tracing log, JSON or plain text (its message, without the
/// error= its field's named), or None for any other line.
fn log_record(line: &str) -> Option<(String, String, Map<String, Value>)> {
    let Ok(record) = serde_json::from_str::<Loose<LogLine>>(line) else {
        let m = PLAIN_LOG.captures(strip(line))?;
        let message = m[3].strip_prefix("error=").unwrap_or(&m[3]);
        let mut fields = Map::new();
        fields.insert("message".into(), json!(message));
        return Some((m[1].to_owned(), m[2].to_owned(), fields));
    };
    let record = match record {
        Loose::Is(r) if strip(line).starts_with('{') => r,
        _ => return None,
    };
    let level = record
        .level
        .map_or_else(String::new, |l| l.0)
        .to_uppercase();
    if !LEVELS.contains(&level.as_str()) {
        return None;
    }
    let target = record.target.map_or_else(String::new, |t| t.0);
    let fields = record
        .fields
        .and_then(|f| f.get().cloned())
        .unwrap_or_default();
    Some((level, target, fields))
}

/// An HTTP error's JSON body, as an error message quotes it.
#[derive(Deserialize)]
struct ErrorBody {
    error: Loose<ErrorField>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ErrorField {
    Text(String),
    Said {
        #[serde(default)]
        message: Option<Loose<String>>,
    },
}

/// An error message on one line: an HTTP error's JSON body down to its own message, cut to a sentence's size.
pub(crate) fn plain(message: &str, limit: usize) -> String {
    let mut message = message.to_owned();
    if let Some((head, body)) = message.split_once(": {")
        && let Ok(parsed) = serde_json::from_str::<ErrorBody>(&format!("{{{body}"))
    {
        let inner = match parsed.error.get() {
            Some(ErrorField::Text(t)) => Some(t.as_str()),
            Some(ErrorField::Said { message }) => {
                message.as_ref().and_then(Loose::get).map(String::as_str)
            }
            None => None,
        };
        if let Some(inner) = inner.filter(|s| !strip(s).is_empty()) {
            message = format!("{head}: {inner}");
        }
    }
    let message = crate::text::words(&message).join(" ");
    if message.chars().count() <= limit {
        return message;
    }
    let cut: String = message.chars().take(limit - 1).collect();
    format!("{}…", rstrip(&cut))
}

/// Whether a line of Codex's plain-text log goes on in the lines after it (its message ends in ':', the patch's
/// lines it couldn't find, say, following as lines of their own): those aren't shown, as its one line says it.
fn continues(line: &str) -> bool {
    let line = ANSI.replace_all(line, "");
    let line = rstrip(&line);
    !lstrip(line).starts_with('{') && PLAIN_LOG.is_match(strip(line)) && line.ends_with(':')
}

/// (kind, text) of what the user should see of one line of Codex's stderr, or None. Its tracing log is for Codex's
/// developers: warnings and below are dropped, but for the few that say something the user can act on (kind
/// "model": the chat's model, (id, name), isn't one this account can use); errors are kept, as one plain line
/// ("error"). Lines that aren't its log (a crash, say) are shown as they are ("raw").
pub(crate) fn stderr_notice(
    line: &str,
    model: Option<(&str, &str)>,
) -> Option<(&'static str, String)> {
    let line = ANSI.replace_all(line, "");
    let line = rstrip(&line);
    if strip(line).is_empty() {
        return None;
    }
    let Some((level, target, fields)) = log_record(line) else {
        return Some(("raw", line.to_owned()));
    };
    let mut message = fields
        .get("message")
        .map_or_else(String::new, crate::text::str_of);
    if continues(line) {
        message = rstrip(&message).trim_end_matches(':').to_owned();
    }
    if let Some(m) = NOT_SUPPORTED.captures(&message) {
        return match model {
            Some((id, name)) if &m[1] == id => Some((
                "model",
                say(
                    "model_providers.codex_unsupported",
                    &[("model", json!(name))],
                ),
            )),
            _ => None, // (another model's: one it tried ahead, say, not the one this chat asks for)
        };
    }
    if level != "ERROR" || QUIET_TARGETS.iter().any(|q| target.starts_with(q)) {
        return None;
    }
    let message = if strip(&message).is_empty() {
        let joined = fields
            .iter()
            .filter(|(k, _)| *k != "message")
            .map(|(k, v)| format!("{k}={}", crate::text::str_of(v)))
            .collect::<Vec<_>>()
            .join(" ");
        if joined.is_empty() {
            format!(
                "an error in {}",
                if target.is_empty() { "Codex" } else { &target }
            )
        } else {
            joined
        }
    } else {
        message
    };
    let plainly = UNKNOWN_PROCESS
        .is_match(&message)
        .then(|| say("model_providers.codex_process_ended", &[]));
    Some((
        "error",
        format!("Codex: {}", plainly.unwrap_or_else(|| plain(&message, 300))),
    ))
}

/// A thread's token totals (a TokenUsageBreakdown's: its inputTokens has its cached and cache-written ones in it,
/// its outputTokens its reasoning).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Tokens {
    #[serde(default, deserialize_with = "count")]
    input_tokens: i64,
    #[serde(default, deserialize_with = "count")]
    cached_input_tokens: i64,
    #[serde(default, deserialize_with = "count")]
    cache_write_input_tokens: i64,
    #[serde(default, deserialize_with = "count")]
    output_tokens: i64,
    #[serde(default)]
    total_tokens: Option<Loose<i64>>,
}

impl Tokens {
    fn minus(&self, other: &Tokens) -> Tokens {
        Tokens {
            input_tokens: self.input_tokens - other.input_tokens,
            cached_input_tokens: self.cached_input_tokens - other.cached_input_tokens,
            cache_write_input_tokens: self.cache_write_input_tokens
                - other.cache_write_input_tokens,
            output_tokens: self.output_tokens - other.output_tokens,
            total_tokens: None,
        }
    }
}

/// A turn's tokens, in a Claude Code result's usage's shape.
#[derive(Debug, Default, PartialEq, Serialize)]
pub(crate) struct TurnUsage {
    input_tokens: i64,
    cache_read_input_tokens: i64,
    cache_creation_input_tokens: i64,
    output_tokens: i64,
}

/// A turn's tokens, the thread's totals before it (before) and after (now): input not read from a cache or written
/// to it apart from those that were.
fn turn_usage(before: Option<Tokens>, now: Option<Tokens>) -> TurnUsage {
    let Some(now) = now else {
        return TurnUsage::default();
    };
    let d = now.minus(&before.unwrap_or_default());
    let (input, cached, written) = (
        d.input_tokens.max(0),
        d.cached_input_tokens.max(0),
        d.cache_write_input_tokens.max(0),
    );
    TurnUsage {
        input_tokens: (input - cached - written).max(0),
        cache_read_input_tokens: cached,
        cache_creation_input_tokens: written,
        output_tokens: d.output_tokens.max(0),
    }
}

// ---- what a head sends the chat (Claude Code's stream-json in)

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
enum HeadIn {
    User(UserIn),
    ControlResponse {
        #[serde(default)]
        response: HeadAnswer,
    },
    ControlRequest {
        #[serde(default)]
        request_id: Value,
        #[serde(default)]
        request: HeadRequest,
    },
    #[serde(rename = "_codex_catalog")]
    Catalog {
        // (the catalog as models() hands it out)
        #[serde(default)]
        catalog: Vec<Value>,
    },
    #[serde(other)]
    Other,
}

/// A message of the user's.
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct UserIn {
    #[serde(default)]
    uuid: Option<Said>,
    #[serde(default)]
    message: Option<UserMessage>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct UserMessage {
    #[serde(default)]
    content: Option<UserContent>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum UserContent {
    Text(String),
    Blocks(Vec<Loose<UserBlock>>),
    Other(IgnoredAny),
}

#[derive(Clone, Debug, Default, Deserialize)]
struct UserBlock {
    #[serde(rename = "type", default)]
    kind: Option<Value>,
    #[serde(default)]
    text: Option<Loose<String>>,
    #[serde(default)]
    source: Option<Loose<ImageSource>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ImageSource {
    #[serde(rename = "type", default)]
    kind: Option<Loose<String>>,
    #[serde(default)]
    media_type: Option<Loose<String>>,
    #[serde(default)]
    data: Option<Loose<String>>,
}

impl UserIn {
    /// Its message's content as a turn's input, or why it can't be one.
    fn input(&self) -> Result<Vec<UserInput>, String> {
        let message = self.message.as_ref().ok_or("'message'")?;
        user_input(message.content.as_ref().ok_or("'content'")?)
    }

    /// Its own id, if it has one.
    fn uuid(&self) -> Option<String> {
        self.uuid
            .as_ref()
            .map(|u| u.0.clone())
            .filter(|u| !u.is_empty() && u != "null")
    }
}

/// A user message's content as a turn's input (Codex's UserInput items), or why it can't be one.
fn user_input(content: &UserContent) -> Result<Vec<UserInput>, String> {
    let blocks = match content {
        UserContent::Text(s) => {
            return Ok(vec![UserInput::Text {
                text: s.clone(),
                text_elements: [],
            }]);
        }
        UserContent::Blocks(blocks) => blocks,
        UserContent::Other(_) => {
            return Err("Codex input must be text or a list of content blocks".into());
        }
    };
    let mut items = vec![];
    for block in blocks {
        let block = block.get().ok_or("Invalid Codex content block")?;
        let kind = block.kind.as_ref().and_then(Value::as_str);
        let text = block.text.as_ref().and_then(Loose::get);
        if kind == Some("text")
            && let Some(text) = text
        {
            items.push(UserInput::Text {
                text: text.clone(),
                text_elements: [],
            });
        } else if kind == Some("image") {
            let source = block.source.as_ref().and_then(Loose::get);
            let parts = source.and_then(|s| {
                let kind = s.kind.as_ref().and_then(Loose::get)?;
                Some((
                    kind,
                    s.media_type.as_ref().and_then(Loose::get)?,
                    s.data.as_ref().and_then(Loose::get)?,
                ))
            });
            let Some((_, media_type, data)) = parts.filter(|(kind, ..)| *kind == "base64") else {
                return Err("Codex images must have a base64 source".into());
            };
            items.push(UserInput::Image {
                url: format!("data:{media_type};base64,{data}"),
            });
        } else {
            // (its type as Python's f-string says it: a string's text, anything else its JSON)
            let kind = block
                .kind
                .as_ref()
                .map_or_else(|| "None".to_owned(), crate::text::str_of);
            return Err(format!(
                "Codex does not support {kind} attachments in Baude"
            ));
        }
    }
    Ok(items)
}

#[derive(Default, Deserialize)]
struct HeadAnswer {
    #[serde(default)]
    request_id: Value,
    #[serde(default)]
    response: Behavior,
}

#[derive(Default, Deserialize)]
struct Behavior {
    #[serde(default)]
    behavior: Option<Loose<String>>,
}

#[derive(Default, Deserialize)]
struct HeadRequest {
    #[serde(default)]
    subtype: Option<Said>,
    #[serde(default)]
    model: Option<Said>,
    #[serde(default)]
    mode: Option<Loose<String>>,
    #[serde(default)]
    settings: Option<Loose<FlagSettings>>,
}

#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct FlagSettings {
    #[serde(default)]
    effort_level: Option<Loose<String>>,
}

/// A chat's context use, as get_context_usage answers and codex_context says it.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct ContextUsage {
    total_tokens: i64,
    max_tokens: Option<Number>,
    show_without_limit: bool,
}

// ---- Codex's items and requests

/// What a command run (a commandExecution item, or an approval asked for one) says it is.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommandInfo {
    #[serde(default)]
    reason: Option<Loose<String>>,
    #[serde(default)]
    command_actions: Option<Loose<Vec<Loose<CommandAction>>>>,
    // (the command as Codex has it: a string, given the Bash call as it is)
    #[serde(default)]
    command: Option<Value>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct CommandAction {
    #[serde(rename = "type", default)]
    kind: Option<Loose<String>>,
    #[serde(default)]
    path: Option<Loose<String>>,
    #[serde(default)]
    name: Option<Loose<String>>,
    #[serde(default)]
    query: Option<Loose<String>>,
    #[serde(default)]
    command: Option<Loose<String>>,
}

impl CommandInfo {
    fn command_text(&self) -> &str {
        self.command.as_ref().and_then(Value::as_str).unwrap_or("")
    }
}

/// One of a thread's items (item/started's, item/completed's): the fields of those it says.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Item {
    #[serde(rename = "type", default)]
    kind: Option<Said>,
    #[serde(default)]
    id: Option<Said>,
    #[serde(default, deserialize_with = "present")]
    text: Option<Option<Loose<String>>>,
    #[serde(default)]
    summary: Option<Loose<Vec<Said>>>,
    #[serde(flatten)]
    command: CommandInfo,
    #[serde(default)]
    cwd: Option<Loose<String>>,
    #[serde(default)]
    aggregated_output: Option<Loose<String>>,
    #[serde(default)]
    exit_code: Option<Truthy>,
    #[serde(default)]
    status: Option<Loose<String>>,
    // (a file change's changes, as Codex has them: shown as they are)
    #[serde(default)]
    changes: Option<Value>,
    #[serde(default)]
    server: Option<Said>,
    #[serde(default)]
    tool: Option<Said>,
    // (an MCP tool's arguments, result and error, as its server gave them: any JSON)
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    result: Option<Value>,
    #[serde(default)]
    error: Option<Value>,
    #[serde(default)]
    query: Option<Loose<String>>,
    #[serde(default)]
    action: Option<Loose<SearchAction>>,
    #[serde(default)]
    results: Option<Loose<Vec<Loose<SearchResult>>>>,
    #[serde(default)]
    path: Option<Loose<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct SearchAction {
    #[serde(default)]
    query: Option<Loose<String>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct SearchResult {
    #[serde(default)]
    url: Option<Loose<String>>,
    #[serde(default)]
    title: Option<Loose<String>>,
}

/// An MCP tool call's result.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpResult {
    #[serde(default)]
    content: Option<Loose<Vec<McpContent>>>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum McpContent {
    Known(McpBlock),
    // (any other content: shown as its JSON)
    Other(Value),
}

#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum McpBlock {
    Text {
        #[serde(default)]
        text: Option<Said>,
    },
    Image {
        data: String,
        #[serde(rename = "mimeType", default)]
        mime_type: Option<Loose<String>>,
    },
}

/// An approval Codex asks for (a command's, a file change's, an MCP tool's elicitation).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Approval {
    #[serde(flatten)]
    command: CommandInfo,
    // (the network access asked for, as Codex says it: shown as the ask's input)
    #[serde(default)]
    network_approval_context: Option<Value>,
    #[serde(default)]
    additional_permissions: Option<Truthy>,
    #[serde(default)]
    cwd: Option<Loose<String>>,
    #[serde(default)]
    item_id: Option<Loose<String>>,
    #[serde(default)]
    grant_root: Option<Truthy>,
    #[serde(rename = "_meta", default, deserialize_with = "present")]
    meta: Option<Option<Loose<ElicitMeta>>>,
    #[serde(default)]
    server_name: Option<Said>,
    #[serde(default)]
    available_decisions: Option<Loose<Vec<Loose<String>>>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ElicitMeta {
    #[serde(default)]
    codex_approval_kind: Option<Loose<String>>,
    #[serde(default)]
    tool_name: Option<Loose<String>>,
    // (the MCP tool's arguments: any JSON)
    #[serde(default)]
    tool_params: Option<Value>,
}

/// A field that's there (even as null): Some.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<Option<T>, D::Error> {
    T::deserialize(d).map(Some)
}

/// The params of a request or notification: the thread it's for, if it says one.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadOf {
    #[serde(default)]
    thread_id: Option<Loose<String>>,
}

#[derive(Default, Deserialize)]
struct TurnEvent {
    #[serde(default)]
    turn: Option<Turn>,
}

/// A turn, as turn/started and turn/completed say it.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Turn {
    #[serde(default)]
    id: Option<Said>,
    #[serde(default)]
    status: Option<Value>,
    #[serde(default)]
    error: Option<Loose<TurnError>>,
    #[serde(default)]
    duration_ms: Option<Loose<Number>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnError {
    #[serde(default)]
    message: Option<Value>,
    // (Codex's kind of error: a string, or an object of one, as its kinds are)
    #[serde(default)]
    codex_error_info: Option<Value>,
}

impl Turn {
    /// How long it took (0 if it doesn't say).
    fn duration(&self) -> Number {
        self.duration_ms
            .as_ref()
            .and_then(Loose::get)
            .filter(|n| n.as_f64().is_some_and(|f| f != 0.0))
            .cloned()
            .unwrap_or_else(|| 0.into())
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DeltaEvent {
    #[serde(default)]
    item_id: Option<Said>,
    #[serde(default)]
    delta: Option<Loose<String>>,
}

#[derive(Default, Deserialize)]
struct ItemEvent {
    #[serde(default)]
    item: Option<Item>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LimitsEvent {
    // (a rate-limits snapshot, as the App Server has it: handed on as it is, to accounts and hostresume)
    #[serde(default)]
    rate_limits: Option<Value>,
}

/// What's read of a rate-limits snapshot here: whose it is, and whether a limit's reached.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LimitHead {
    #[serde(default)]
    limit_id: Option<Loose<String>>,
    #[serde(default)]
    rate_limit_reached_type: Option<Truthy>,
}

fn limit_head(snapshot: &Value) -> Option<LimitHead> {
    snapshot
        .is_object()
        .then(|| serde_json::from_value(snapshot.clone()).unwrap_or_default())
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenUsageEvent {
    #[serde(default)]
    token_usage: Option<Loose<TokenUsage>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TokenUsage {
    #[serde(default)]
    total: Option<Loose<Tokens>>,
    #[serde(default)]
    last: Option<Loose<Tokens>>,
    #[serde(default)]
    model_context_window: Option<Loose<Number>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Resolved {
    // (the request's JSON-RPC id: a number or a string)
    #[serde(default)]
    request_id: Option<Value>,
}

/// thread/start's or thread/resume's answer.
#[derive(Default, Deserialize)]
struct ThreadOpened {
    #[serde(default)]
    thread: Option<Loose<IdOf>>,
    #[serde(default)]
    model: Option<Loose<String>>,
}

#[derive(Default, Deserialize)]
struct IdOf {
    #[serde(default)]
    id: Option<Said>,
}

/// A field that must be there, said as a Python dict's KeyError says it if it isn't.
fn need<T>(v: Option<T>, key: &str) -> Result<T, String> {
    v.ok_or_else(|| format!("missing field {key:?}"))
}

/// Strip a leading shell wrapper (e.g. '/bin/zsh -lc ...') and return the first non-comment command line.
fn unwrap_shell(command: &str) -> String {
    let mut text = strip(command).to_owned();
    if text.is_empty() {
        return String::new();
    }
    if let Some(parts) = shlex::split(&text)
        && parts.len() == 3
        && ["sh", "bash", "zsh", "dash", "fish"]
            .contains(&parts[0].rsplit('/').next().unwrap_or(""))
        && ["-c", "-lc", "-cl"].contains(&parts[1].as_str())
    {
        text = strip(&parts[2]).to_owned();
    }
    let lines = crate::text::splitlines(&text);
    for line in &lines {
        let line = strip(line);
        if !line.is_empty() && !line.starts_with('#') {
            return line.to_owned();
        }
    }
    lines.first().map_or(String::new(), |l| strip(l).to_owned())
}

/// One-line summary for a Codex commandExecution item or approval request.
fn command_summary(item: &CommandInfo) -> String {
    let reason = strip(text_of(&item.reason));
    if !reason.is_empty() {
        return strip(crate::text::splitlines(reason)[0]).to_owned();
    }
    let mut parts: Vec<String> = vec![];
    let actions = item.command_actions.as_ref().and_then(Loose::get);
    for act in actions.into_iter().flatten().filter_map(Loose::get) {
        let line = match text_of(&act.kind) {
            "read" => {
                let path = strip(text_of(&act.path));
                let target = if path.is_empty() {
                    strip(text_of(&act.name))
                } else {
                    path
                };
                if target.is_empty() {
                    "Read file".to_owned()
                } else {
                    format!("Read {target}")
                }
            }
            "listFiles" => {
                let target = strip(text_of(&act.path));
                if target.is_empty() {
                    "List files".to_owned()
                } else {
                    format!("List {target}")
                }
            }
            "search" => {
                let (q, p) = (strip(text_of(&act.query)), strip(text_of(&act.path)));
                match (q.is_empty(), p.is_empty()) {
                    (false, false) => format!("Search {q} in {p}"),
                    (false, true) => format!("Search {q}"),
                    (true, false) => format!("Search {p}"),
                    (true, true) => "Search".to_owned(),
                }
            }
            _ => unwrap_shell(text_of(&act.command)),
        };
        if !line.is_empty() && !parts.contains(&line) {
            parts.push(line);
        }
    }
    if !parts.is_empty() {
        return parts.join("; ");
    }
    unwrap_shell(item.command_text())
}

/// An item that's a tool call: (its Claude Code name, its input, its result's content).
fn tool(item: &Item) -> Option<(String, Value, Value)> {
    match item.kind.as_ref()?.0.as_str() {
        "commandExecution" => {
            let mut inp = json!({"command": item.command.command.clone().unwrap_or(json!("")),
                "cwd": item.cwd.as_ref().and_then(Loose::get)});
            let desc = command_summary(&item.command);
            if !desc.is_empty() {
                inp["description"] = json!(desc);
            }
            Some(("Bash".into(), inp, json!(text_of(&item.aggregated_output))))
        }
        "fileChange" => Some((
            "Codex file changes".into(),
            json!({"changes": item.changes.clone().unwrap_or(json!([]))}),
            json!(text_of(&item.status)),
        )),
        "mcpToolCall" => {
            let args = item
                .arguments
                .clone()
                .filter(crate::state::truthy)
                .unwrap_or(json!({}));
            let name = |s: &Option<Said>| {
                s.as_ref()
                    .map_or_else(|| "null".to_owned(), |s| s.0.clone())
            };
            Some((
                format!("mcp__{}__{}", name(&item.server), name(&item.tool)),
                args,
                mcp_output(item),
            ))
        }
        _ => None,
    }
}

fn dumps(v: &impl Serialize) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// An MCP tool call's result as its tool_result's content, as Claude Code's is: its text and pictures as blocks of
/// their own (a screenshot a picture, not its base64 in a JSON string); an error, its message.
fn mcp_output(item: &Item) -> Value {
    if let Some(error) = item.error.as_ref().filter(|e| crate::state::truthy(e)) {
        #[derive(Deserialize)]
        struct Said_ {
            #[serde(default)]
            message: Option<Value>,
        }
        return match error {
            Value::Object(_) => match serde_json::from_value::<Said_>(error.clone()) {
                Ok(Said_ { message: Some(m) }) if crate::state::truthy(&m) => m,
                _ => json!(dumps(error)),
            },
            other => json!(crate::text::str_of(other)),
        };
    }
    let empty = json!({});
    let result = item
        .result
        .as_ref()
        .filter(|r| r.is_object())
        .unwrap_or(&empty);
    let parsed: McpResult = decoded(Some(result.clone()));
    let mut blocks = vec![];
    for c in parsed
        .content
        .as_ref()
        .and_then(Loose::get)
        .into_iter()
        .flatten()
    {
        match c {
            McpContent::Known(McpBlock::Text { text }) => {
                let text = text
                    .as_ref()
                    .map(|t| t.0.as_str())
                    .filter(|t| !t.is_empty() && *t != "null");
                blocks.push(json!({"type": "text", "text": text.unwrap_or("")}));
            }
            McpContent::Known(McpBlock::Image { data, mime_type }) => {
                let kind = mime_type
                    .as_ref()
                    .and_then(Loose::get)
                    .filter(|m| !m.is_empty());
                blocks.push(json!({"type": "image", "source": {"type": "base64",
                    "media_type": kind.map_or("image/png", String::as_str), "data": data}}));
            }
            McpContent::Other(c) if c.is_object() => {
                blocks.push(json!({"type": "text", "text": dumps(c)}))
            }
            McpContent::Other(_) => {}
        }
    }
    if !blocks.is_empty() {
        return Value::Array(blocks);
    }
    #[derive(Deserialize)]
    struct Structured {
        // (the tool's structured result: any JSON, shown as its JSON)
        #[serde(rename = "structuredContent", default, deserialize_with = "present")]
        structured: Option<Value>,
    }
    let structured = serde_json::from_value::<Structured>(result.clone())
        .ok()
        .and_then(|s| s.structured);
    json!(dumps(structured.as_ref().unwrap_or(result)))
}

// ---- the model catalog (models.py's codex_choices and codex_effort; server.py's codex_models)

/// One of the models model/list gives.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelEntry {
    #[serde(default)]
    model: Option<Loose<String>>,
    #[serde(default)]
    id: Option<Loose<String>>,
    #[serde(default)]
    hidden: Option<Truthy>,
    #[serde(default)]
    supported_reasoning_efforts: Option<Loose<Vec<Loose<EffortOption>>>>,
    #[serde(default)]
    display_name: Option<Said>,
    #[serde(default)]
    description: Option<Said>,
    #[serde(default)]
    default_reasoning_effort: Option<Loose<String>>,
    #[serde(default)]
    is_default: Option<Truthy>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct EffortOption {
    #[serde(default)]
    reasoning_effort: Option<Loose<String>>,
}

/// A model of Codex's as Baude's model picker (and hello) has it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Choice {
    value: String,
    #[serde(
        rename = "resolvedModel",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    resolved_model: Option<String>,
    #[serde(rename = "displayName")]
    display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    #[serde(
        rename = "supportsEffort",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    supports_effort: Option<bool>,
    #[serde(
        rename = "supportedEffortLevels",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    supported_effort_levels: Option<Vec<String>>,
    #[serde(
        rename = "defaultEffort",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    default_effort: Option<Option<String>>,
    #[serde(rename = "isDefault", default, skip_serializing_if = "Option::is_none")]
    is_default: Option<bool>,
}

fn default_choice() -> Choice {
    Choice {
        value: "codex/default".into(),
        resolved_model: None,
        display_name: "Codex (default model)".into(),
        description: None,
        supports_effort: None,
        supported_effort_levels: None,
        default_effort: None,
        is_default: None,
    }
}

/// The catalog as it's handed about (models()'s, a chat's Start's): its choices.
fn catalog_of(catalog: &[Value]) -> Vec<Choice> {
    catalog
        .iter()
        .filter_map(|c| serde_json::from_value(c.clone()).ok())
        .collect()
}

/// The visible Codex catalog as Baude's model picker has it.
fn choices(entries: &[ModelEntry]) -> Vec<Choice> {
    let mut choices: Vec<Choice> = vec![];
    let mut seen = HashSet::new();
    for entry in entries {
        let model = entry
            .model
            .as_ref()
            .and_then(Loose::get)
            .filter(|m| !m.is_empty());
        let id = model.or_else(|| entry.id.as_ref().and_then(Loose::get));
        let Some(id) = id.filter(|id| !id.is_empty() && *id != "default") else {
            continue;
        };
        if seen.contains(id) || entry.hidden.is_some_and(|h| h.0) {
            continue;
        }
        seen.insert(id.clone());
        let levels: Vec<String> = entry
            .supported_reasoning_efforts
            .as_ref()
            .and_then(Loose::get)
            .into_iter()
            .flatten()
            .filter_map(|o| {
                o.get()?
                    .reasoning_effort
                    .as_ref()?
                    .get()
                    .filter(|e| !e.is_empty())
                    .cloned()
            })
            .collect();
        let shown = entry
            .display_name
            .as_ref()
            .map(|d| d.0.clone())
            .filter(|d| !d.is_empty() && d != "null");
        let mut name = shown.unwrap_or_else(|| id.clone());
        if name.to_uppercase().starts_with("GPT-") {
            name = format!(
                "GPT {}",
                name.chars().skip(4).collect::<String>().replace('-', " ")
            );
            if let Some((prefix, variant)) = name.rsplit_once(' ')
                && ["sol", "astra", "terra", "luna"].contains(&variant.to_lowercase().as_str())
            {
                name = format!("{prefix} {}", title(variant));
            }
        }
        let description = entry
            .description
            .as_ref()
            .map(|d| d.0.clone())
            .filter(|d| !d.is_empty() && d != "null");
        choices.push(Choice {
            value: format!("codex/{id}"),
            resolved_model: Some(id.clone()),
            display_name: name,
            description: Some(description.unwrap_or_default()),
            supports_effort: Some(!levels.is_empty()),
            supported_effort_levels: Some(levels),
            default_effort: Some(
                entry
                    .default_reasoning_effort
                    .as_ref()
                    .and_then(Loose::get)
                    .cloned(),
            ),
            is_default: Some(entry.is_default.is_some_and(|d| d.0)),
        });
    }
    let alias = match choices.iter().find(|c| c.is_default == Some(true)) {
        Some(default) => Choice {
            value: "codex/default".into(),
            display_name: "Codex (default model)".into(),
            ..default.clone()
        },
        None => default_choice(),
    };
    let mut out = vec![alias];
    out.extend(choices);
    out
}

fn title(word: &str) -> String {
    let mut out = String::new();
    let mut start = true;
    for c in word.chars() {
        if start {
            out.extend(c.to_uppercase())
        } else {
            out.extend(c.to_lowercase())
        }
        start = !c.is_alphabetic();
    }
    out
}

/// The selected model's own effort default where a prior setting doesn't apply (catalog: as models() hands it out).
pub(crate) fn effort(catalog: &[Value], value: &str, effort: Option<String>) -> Option<String> {
    effort_of(&catalog_of(catalog), value, effort)
}

fn effort_of(catalog: &[Choice], value: &str, effort: Option<String>) -> Option<String> {
    let Some(choice) = catalog
        .iter()
        .find(|m| m.value == value)
        .filter(|c| c.resolved_model.as_ref().is_some_and(|r| !r.is_empty()))
    else {
        return effort;
    };
    let levels = choice
        .supported_effort_levels
        .as_deref()
        .unwrap_or_default();
    if effort.as_ref().is_some_and(|e| levels.contains(e)) {
        return effort;
    }
    if levels.is_empty() {
        None
    } else {
        choice.default_effort.clone().flatten()
    }
}

pub(crate) fn mode(mode: Option<&str>) -> &'static str {
    MODES
        .iter()
        .copied()
        .find(|m| Some(*m) == mode)
        .unwrap_or("default")
}

/// codex, unless Settings → Dependencies hides it.
pub(crate) fn exe() -> Option<PathBuf> {
    if crate::deps::hidden_has("codex") {
        return None;
    }
    crate::deps::program("codex")
}

struct Catalogs {
    by_profile: HashMap<String, Vec<Choice>>,
    refresh_at: HashMap<String, Instant>,
    refreshing: HashSet<String>,
}

static CATALOGS: LazyLock<Mutex<Catalogs>> = LazyLock::new(|| {
    Mutex::new(Catalogs {
        by_profile: HashMap::new(),
        refresh_at: HashMap::new(),
        refreshing: HashSet::new(),
    })
});
static HOST: Mutex<Option<Weak<crate::ownwatch::ServerLock>>> = Mutex::new(None);

/// The host the catalog tells of what it finds (info's models, its chats' agents).
pub(crate) fn start(host: &crate::server::Host) {
    *HOST.lock().unwrap() = Some(std::sync::Arc::downgrade(host));
}

/// Codex's models for an account (None: the one selected), as last listed; looked for again on a thread of its own
/// once that's due (a minute after a failure, five after a listing). None without codex.
pub(crate) fn models(profile: Option<&str>) -> Vec<Value> {
    // (hello's catalog, and the host's sessions' checks of a chat's model and effort, are JSON as yet)
    catalog(profile).iter().map(|c| json!(c)).collect()
}

fn catalog(profile: Option<&str>) -> Vec<Choice> {
    let Some(exe) = exe() else { return vec![] };
    let profile = profile.map_or_else(|| baude_accounts::selected("codex"), str::to_owned);
    let mut c = CATALOGS.lock().unwrap();
    if !c.refreshing.contains(&profile)
        && c.refresh_at
            .get(&profile)
            .is_none_or(|at| Instant::now() >= *at)
    {
        c.refreshing.insert(profile.clone());
        let p = profile.clone();
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn_blocking(move || refresh(&exe, &p));
        } else {
            let _ = std::thread::Builder::new()
                .name("codex-models".into())
                .spawn(move || refresh(&exe, &p));
        }
    }
    c.by_profile
        .get(&profile)
        .cloned()
        .unwrap_or_else(|| vec![default_choice()])
}

fn refresh(exe: &Path, profile: &str) {
    let (found, retry) = match list_models(exe, profile, Duration::from_secs(15)) {
        Ok(entries) => (Some(choices(&entries)), 300),
        Err(e) => {
            eprintln!("baude-server: Codex model discovery: {e}");
            (None, 60)
        }
    };
    let changed = {
        let mut c = CATALOGS.lock().unwrap();
        c.refresh_at.insert(
            profile.to_owned(),
            Instant::now() + Duration::from_secs(retry),
        );
        c.refreshing.remove(profile);
        match found {
            Some(found) if c.by_profile.get(profile) != Some(&found) => {
                c.by_profile.insert(profile.to_owned(), found.clone());
                Some(found)
            }
            _ => None,
        }
    };
    let Some(found) = changed else { return };
    let host = HOST.lock().unwrap().as_ref().and_then(Weak::upgrade);
    if let Some(host) = host {
        let mut server = host.lock().unwrap();
        for session in server.sessions.values() {
            if crate::sessions::program(session.meta.model.as_deref()) == "codex"
                && crate::accounts::profile(&session.meta) == profile
                && let Some(proc) = session.process.as_ref()
            {
                proc.send(json!({"type": "_codex_catalog", "catalog": found}));
            }
        }
        server.info_dirty = true;
    }
}

// ---- a one-off App Server (list_models, rate limits): blocking, on the caller's thread

/// The App Server's command line for an account ("": the CLI's own sign-in): its CODEX_HOME's own auth file.
fn app_server_args(profile: &str) -> Vec<&'static str> {
    let mut args = vec![];
    if !profile.is_empty() {
        args.extend(["-c", "cli_auth_credentials_store=\"file\""]);
    }
    args.extend(["app-server", "--listen", "stdio://"]);
    args
}

/// The environment a Codex run under an account has (accounts.environment's): its CODEX_HOME, nothing else that
/// would sign it in; an account signed out, said so.
pub(crate) fn environment(
    extra: &std::collections::BTreeMap<String, String>,
    profile: &str,
) -> Result<Option<std::collections::BTreeMap<String, String>>, String> {
    if profile.is_empty() {
        return Ok(None);
    }
    let mut env: std::collections::BTreeMap<String, String> = std::env::vars().collect();
    env.extend(extra.iter().map(|(k, v)| (k.clone(), v.clone())));
    baude_accounts::codex_environment(&env, Some(profile))
        .map(Some)
        .map_err(|e| crate::accounts::said(&e))
}

/// A line of Codex's, if it's one of its JSON-RPC messages (an object).
fn incoming(line: &str) -> Option<Incoming> {
    // (a struct would take a JSON array as its fields in turn: only an object's a message)
    if !line.trim_start().starts_with('{') {
        return None;
    }
    serde_json::from_str(line).ok()
}

/// A short-lived App Server: initialized, one exchange run through `talk`, then killed.
struct OneOff {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    lines: std::sync::mpsc::Receiver<Option<Incoming>>,
    ids: u64,
}

impl OneOff {
    fn start(exe: &Path, profile: &str) -> Result<Self, String> {
        let mut cmd = std::process::Command::new(exe);
        cmd.args(app_server_args(profile))
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null());
        crate::platform::detach_std(&mut cmd);
        if let Some(env) = environment(&Default::default(), profile)? {
            cmd.env_clear().envs(env);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| crate::state::os_text(&e, Some(exe)))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().unwrap();
        let (tx, lines) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in
                std::io::BufRead::lines(std::io::BufReader::new(stdout)).map_while(Result::ok)
            {
                if let Some(msg) = incoming(&line)
                    && tx.send(Some(msg)).is_err()
                {
                    return;
                }
            }
            let _ = tx.send(None);
        });
        Ok(Self {
            child,
            stdin,
            lines,
            ids: 0,
        })
    }

    fn write(&mut self, msg: impl Serialize) {
        if let Some(stdin) = self.stdin.as_mut() {
            let mut line = serde_json::to_vec(&msg).unwrap();
            line.push(b'\n');
            if std::io::Write::write_all(stdin, &line).is_err() {
                self.stdin = None;
            }
        }
    }

    /// method asked, and its answer waited for till deadline: Ok(its message), Err((its error's code, message)), or
    /// the App Server gone (its exit code) / the wait over (None).
    fn rpc(
        &mut self,
        method: &'static str,
        params: impl Serialize,
        deadline: Instant,
    ) -> Result<Incoming, Fail> {
        self.ids += 1;
        let id = self.ids;
        self.write(Request { id, method, params });
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(Some(msg)) => {
                    if let Some(method) = msg.method() {
                        if let Some(rid) = msg.id.clone().filter(|r| !r.is_null()) {
                            let message = format!("Unsupported Codex request: {method}");
                            self.write(Refusal {
                                id: rid,
                                error: RpcErrorOut {
                                    code: -32601,
                                    message,
                                },
                            });
                        }
                        continue;
                    }
                    if msg.id.as_ref().and_then(Value::as_u64) != Some(id) {
                        continue;
                    }
                    if let Some((code, message)) = msg.error() {
                        return Err(Fail::Said(code, message));
                    }
                    return Ok(msg);
                }
                Ok(None) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    let code = self.child.wait().ok().and_then(crate::platform::exit_code);
                    return Err(Fail::Exited(code));
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => return Err(Fail::Timeout),
            }
        }
    }

    fn initialize(&mut self, deadline: Instant) -> Result<(), Fail> {
        let params = InitializeParams {
            client_info: ClientInfo {
                name: "baude",
                version: "0.1",
            },
        };
        self.rpc("initialize", params, deadline)?;
        self.write(Notification {
            method: "initialized",
        });
        Ok(())
    }
}

impl Drop for OneOff {
    fn drop(&mut self) {
        self.stdin = None;
        let pid = self.child.id();
        crate::platform::terminate_group(pid);
        let until = Instant::now() + Duration::from_secs(2);
        while Instant::now() < until {
            if let Ok(Some(_)) = self.child.try_wait() {
                return;
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        crate::platform::kill_group(pid);
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

enum Fail {
    Said(Option<i64>, String),
    Exited(Option<i32>),
    Timeout,
}

fn exited(code: Option<i32>) -> String {
    format!(
        "App Server exited ({})",
        code.map_or("None".to_owned(), |c| c.to_string())
    )
}

/// model/list's answer: a page of the catalog.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelPage {
    #[serde(default)]
    data: Option<Loose<Vec<Loose<ModelEntry>>>>,
    #[serde(default)]
    next_cursor: Option<Loose<String>>,
}

/// The visible model catalog, without starting a Codex thread.
fn list_models(exe: &Path, profile: &str, timeout: Duration) -> Result<Vec<ModelEntry>, String> {
    let deadline = Instant::now() + timeout;
    let mut app = OneOff::start(exe, profile)?;
    let fail = |f: Fail| match f {
        Fail::Said(_, m) => m,
        Fail::Exited(code) => exited(code),
        Fail::Timeout => "Codex model list timed out".to_owned(),
    };
    app.initialize(deadline).map_err(fail)?;
    let (mut entries, mut cursors) = (vec![], HashSet::new());
    let mut params = ModelListParams::default();
    loop {
        let page: ModelPage = app
            .rpc("model/list", params, deadline)
            .map_err(fail)?
            .result();
        let data = page.data.and_then(|d| match d {
            Loose::Is(d) => Some(d),
            Loose::Not(_) => None,
        });
        entries.extend(data.into_iter().flatten().filter_map(|e| match e {
            Loose::Is(e) => Some(e),
            Loose::Not(_) => None,
        }));
        let Some(cursor) = page
            .next_cursor
            .as_ref()
            .and_then(Loose::get)
            .filter(|c| !c.is_empty())
        else {
            return Ok(entries);
        };
        if !cursors.insert(cursor.clone()) {
            return Err("Codex model list returned a repeated cursor".into());
        }
        params = ModelListParams {
            cursor: Some(cursor.clone()),
        };
    }
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateLimitsRead {
    // (a rate-limits snapshot, as the App Server has it: handed on as it is)
    #[serde(default)]
    rate_limits: Option<Value>,
}

/// Codex's App Server asked for a plan's limits: it refreshes an expired login first. None for a sign-in with no
/// ChatGPT plan.
fn rate_limits_app_server(
    exe: &Path,
    profile: &str,
    timeout: Duration,
) -> Result<Option<Value>, String> {
    let deadline = Instant::now() + timeout;
    let mut app = OneOff::start(exe, profile)?;
    let timed_out = || "Codex rate limits timed out".to_owned();
    match app.initialize(deadline) {
        Err(Fail::Said(_, m)) => return Err(m),
        Err(Fail::Exited(code)) => return Err(exited(code)),
        Err(Fail::Timeout) => return Err(timed_out()),
        Ok(()) => {}
    }
    let params = RateLimitsParams {
        exclude_reset_credit_details: true,
    };
    match app.rpc("account/rateLimits/read", params, deadline) {
        Ok(msg) => Ok(msg
            .result::<RateLimitsRead>()
            .rate_limits
            .filter(Value::is_object)),
        Err(Fail::Said(code, m)) => {
            let lower = m.to_lowercase();
            if code == Some(-32600) && SIGN_IN_ERRORS.iter().any(|t| lower.contains(t)) {
                Ok(None)
            } else {
                Err(m)
            }
        }
        Err(Fail::Exited(code)) => Err(exited(code)),
        Err(Fail::Timeout) => Err(timed_out()),
    }
}

pub(crate) enum LimitsError {
    SignedOut,
    Failed(String),
}

/// auth.json: how Codex is signed in.
#[derive(Default, Deserialize)]
struct AuthFile {
    #[serde(default)]
    auth_mode: Option<Loose<String>>,
    #[serde(rename = "OPENAI_API_KEY", default)]
    api_key: Option<Truthy>,
    #[serde(default)]
    tokens: Option<Loose<AuthTokens>>,
}

#[derive(Default, Deserialize)]
struct AuthTokens {
    #[serde(default)]
    access_token: Option<Loose<String>>,
    #[serde(default)]
    account_id: Option<Said>,
}

/// A ChatGPT plan's sign-in: what the usage endpoint's asked with.
#[derive(Debug, PartialEq, Serialize)]
struct Bearer {
    access_token: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    account_id: Option<String>,
}

/// A ChatGPT plan's Codex quota, read directly, without starting an agent or waiting for a turn. Codex owns its
/// rotating OAuth credentials: on an expired access token its App Server refreshes them and gives that reading.
/// API-key accounts have no ChatGPT subscription quota (None).
pub(crate) fn rate_limits(
    exe: Option<&Path>,
    profile: &str,
    timeout: Duration,
) -> Result<Option<Value>, LimitsError> {
    let home = if profile.is_empty() {
        std::env::var("CODEX_HOME")
            .ok()
            .filter(|h| !h.is_empty())
            .unwrap_or_else(|| {
                crate::state::home()
                    .join(".codex")
                    .to_string_lossy()
                    .into_owned()
            })
    } else {
        baude_accounts::codex_home(profile)
            .map_err(|e| LimitsError::Failed(crate::accounts::said(&e)))?
    };
    let path = Path::new(&home).join("auth.json");
    let auth = std::fs::read(&path).ok();
    if auth.is_none() && !profile.is_empty() {
        return Err(LimitsError::SignedOut);
    }
    let tokens = auth.as_deref().and_then(auth_tokens);
    let app =
        |exe: &Path| rate_limits_app_server(exe, profile, timeout).map_err(LimitsError::Failed);
    let Some(tokens) = tokens else {
        return match exe {
            Some(exe) if !path.is_file() => app(exe),
            _ => Ok(None),
        };
    };
    match fetch_usage(&tokens, timeout) {
        Ok(snapshot) => Ok(snapshot),
        Err(Usage::Status(401)) if exe.is_some() => app(exe.unwrap()),
        Err(Usage::Status(code)) => Err(LimitsError::Failed(format!(
            "Codex usage request failed ({code})"
        ))),
        Err(Usage::Other(e)) => Err(LimitsError::Failed(format!(
            "Codex usage request failed: {e}"
        ))),
        Err(Usage::Invalid) => Err(LimitsError::Failed(
            "Codex returned invalid usage data".into(),
        )),
    }
}

/// auth.json's ChatGPT sign-in, if it's signed in with a plan (not an API key) and has an access token.
fn auth_tokens(auth: &[u8]) -> Option<Bearer> {
    // (a struct would take a JSON array as its fields in turn: only an object's a sign-in)
    if !String::from_utf8_lossy(auth).trim_start().starts_with('{') {
        return None;
    }
    let auth: AuthFile = serde_json::from_slice(auth).ok()?;
    if text_of(&auth.auth_mode) == "apikey" {
        return None;
    }
    let tokens = auth.tokens.and_then(|t| match t {
        Loose::Is(t) => Some(t),
        Loose::Not(_) => None,
    });
    let signed = tokens
        .as_ref()
        .is_some_and(|t| t.access_token.is_some() || t.account_id.is_some());
    if auth.api_key.is_some_and(|k| k.0) && !signed {
        return None;
    }
    let tokens = tokens?;
    let access_token = text_of(&tokens.access_token);
    (!access_token.is_empty()).then(|| Bearer {
        access_token: access_token.to_owned(),
        account_id: tokens
            .account_id
            .map(|a| a.0)
            .filter(|a| !a.is_empty() && a != "null"),
    })
}

enum Usage {
    Status(u16),
    Other(String),
    Invalid,
}

fn fetch_usage(tokens: &Bearer, timeout: Duration) -> Result<Option<Value>, Usage> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut req = ureq::http::Request::builder()
        .uri("https://chatgpt.com/backend-api/wham/usage")
        .header("Authorization", format!("Bearer {}", tokens.access_token))
        .header("Accept", "application/json")
        .header("User-Agent", "codex-cli")
        .header("Origin", "https://chatgpt.com")
        .header("Referer", "https://chatgpt.com/");
    if let Some(account) = &tokens.account_id {
        req = req.header("ChatGPT-Account-Id", account);
    }
    let req = req.body(()).map_err(|e| Usage::Other(e.to_string()))?;
    let mut resp = agent
        .run(req)
        .map_err(|e| Usage::Other(format!("<urlopen error {}>", crate::providers::reason(&e))))?;
    if resp.status().as_u16() >= 400 {
        return Err(Usage::Status(resp.status().as_u16()));
    }
    let body = resp
        .body_mut()
        .with_config()
        .limit(16 << 20)
        .read_to_vec()
        .map_err(|e| Usage::Other(e.to_string()))?;
    usage_snapshot(&body)
}

/// The usage endpoint's answer.
#[derive(Default, Deserialize)]
struct UsageBody {
    // (two names for the one thing: whichever is set is decoded once it's picked)
    #[serde(default)]
    rate_limit: Option<Value>,
    #[serde(default)]
    rate_limits: Option<Value>,
}

#[derive(Default, Deserialize)]
struct UsageLimit {
    #[serde(default)]
    primary_window: Option<Loose<UsageWindow>>,
    #[serde(default)]
    secondary_window: Option<Loose<UsageWindow>>,
    #[serde(default)]
    limit_reached: Option<Truthy>,
}

#[derive(Default, Deserialize)]
struct UsageWindow {
    #[serde(default)]
    used_percent: Option<Loose<Number>>,
    #[serde(default)]
    limit_window_seconds: Option<Loose<i64>>,
    #[serde(default)]
    reset_at: Option<Loose<Number>>,
}

/// A rate-limits snapshot, as the App Server has it (primary, secondary and whether a limit's reached).
#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct Snapshot {
    #[serde(skip_serializing_if = "Option::is_none")]
    primary: Option<Window>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary: Option<Window>,
    #[serde(skip_serializing_if = "Option::is_none")]
    rate_limit_reached_type: Option<&'static str>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Window {
    used_percent: Option<Number>,
    window_duration_mins: Option<i64>,
    resets_at: Option<Number>,
}

/// The usage endpoint's answer as a rate-limits snapshot (the App Server's shape), or None for none.
fn usage_snapshot(body: &[u8]) -> Result<Option<Value>, Usage> {
    if !String::from_utf8_lossy(body).trim_start().starts_with('{') {
        return match serde_json::from_slice::<IgnoredAny>(body) {
            Ok(_) => Err(Usage::Invalid),
            Err(e) => Err(Usage::Other(e.to_string())),
        };
    }
    let body: UsageBody = serde_json::from_slice(body).map_err(|e| Usage::Other(e.to_string()))?;
    let limit = [body.rate_limit, body.rate_limits]
        .into_iter()
        .flatten()
        .find(crate::state::truthy)
        .unwrap_or(json!({}));
    if !limit.is_object() {
        return Err(Usage::Invalid);
    }
    let limit: UsageLimit = serde_json::from_value(limit).map_err(|_| Usage::Invalid)?;
    let window = |w: &Option<Loose<UsageWindow>>| {
        w.as_ref().and_then(Loose::get).map(|w| Window {
            used_percent: w.used_percent.as_ref().and_then(Loose::get).cloned(),
            window_duration_mins: w
                .limit_window_seconds
                .as_ref()
                .and_then(Loose::get)
                .map(|s| s.div_euclid(60)),
            resets_at: w.reset_at.as_ref().and_then(Loose::get).cloned(),
        })
    };
    let snapshot = Snapshot {
        primary: window(&limit.primary_window),
        secondary: window(&limit.secondary_window),
        rate_limit_reached_type: limit.limit_reached.is_some_and(|r| r.0).then_some("quota"),
    };
    let empty = snapshot.primary.is_none()
        && snapshot.secondary.is_none()
        && snapshot.rate_limit_reached_type.is_none();
    Ok((!empty).then(|| json!(snapshot)))
}

// ---- a chat's Codex thread (CodexProc)

/// One of a thread's MCP servers, as its config has it: agent_tools's entry, each tool run without asking (or, for
/// the mesh's that run code here, asked about), its longest wait.
#[derive(Clone, Debug, Serialize)]
struct ServerConfig {
    // (the server's own config, as agent_tools has it: any JSON, passed on as it is)
    #[serde(flatten)]
    entry: Map<String, Value>,
    default_tools_approval_mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_timeout_sec: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<BTreeMap<String, ToolApproval>>,
}

#[derive(Clone, Debug, Serialize)]
struct ToolApproval {
    approval_mode: &'static str,
}

/// A thread's MCP servers, by name.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct McpServers(BTreeMap<String, ServerConfig>);

/// agent_tools's servers as a Codex thread's mcp_servers config (serversessions.codex_servers): each tool run without
/// asking, as claude's --allowedTools has them, but for the mesh's that run code here (ASKED), asked about as a command
/// is but in full access; chat's and the mesh's given as long as their longest wait. None for none.
pub(crate) fn servers(servers: &Value, mode: &str, asked: &[&str]) -> Option<McpServers> {
    let servers = servers.as_object().filter(|s| !s.is_empty())?;
    let mut out = BTreeMap::new();
    for (name, entry) in servers {
        let mut entry = entry.as_object().cloned().unwrap_or_default();
        for k in ["default_tools_approval_mode", "tool_timeout_sec", "tools"] {
            entry.remove(k);
        }
        let mut config = ServerConfig {
            entry,
            default_tools_approval_mode: "approve",
            tool_timeout_sec: None,
            tools: None,
        };
        if name == "chat" {
            config.tool_timeout_sec = Some((crate::tools::chat::WAIT_MAX_S + 60).into());
        }
        if name == "mesh" {
            config.tool_timeout_sec = Some((crate::tools::mesh::WAIT_MAX_S as i64 + 60).into());
            if self::mode(Some(mode)) != "bypassPermissions" {
                config.tools = Some(
                    asked
                        .iter()
                        .map(|t| {
                            (
                                t.to_string(),
                                ToolApproval {
                                    approval_mode: "prompt",
                                },
                            )
                        })
                        .collect(),
                );
            }
        }
        out.insert(name.clone(), config);
    }
    Some(McpServers(out))
}

/// What a chat's Codex thread starts with (serversessions.py's CodexProc call).
pub(crate) struct Start {
    pub cwd: String,
    pub model: String,
    pub resume: Option<String>,
    pub effort: Option<String>,
    pub ephemeral: bool,
    /// Its account's catalog, as models() hands it out.
    pub catalog: Vec<Value>,
    pub mode: String,
    pub recover_empty: bool,
    pub profile: String,
    pub servers: Option<McpServers>,
    pub instructions: Option<String>,
    pub writable: Vec<String>,
}

enum Pending {
    Initialize,
    Open { resume: bool },
    TurnStart,
    Steer(UserIn),
    Interrupt,
}

const INIT_RID: &str = "baude_1"; // (the core's initialize: what its answer's for)

pub(crate) struct CodexWire {
    profile: String,
    model: String,
    catalog: Vec<Choice>,
    read_only: bool,
    mode: String,
    writable: Vec<String>,
    effort: Option<String>,
    recover_empty: bool,
    params: ThreadParams,
    ids: u64,
    pending: HashMap<u64, Pending>,
    asks: HashMap<String, (Value, Approval)>, // (its request's id, as text → (that id, what it asked))
    inputs: VecDeque<UserIn>,
    context_usage: Option<ContextUsage>,
    last_text: String,
    streams: HashMap<String, u64>,
    patches: HashMap<String, Value>,
    held: HashMap<String, String>,
    tools: HashSet<String>,
    steers: Vec<UserIn>,
    indices: u64,
    thread: Option<String>,
    turn: Option<String>,
    starting: bool,
    interrupting: bool,
    limits: Option<Value>,
    limits_at: f64,
    turn_at: f64,
    used_from: Option<Tokens>,
    used: Option<Tokens>,
    said: HashMap<String, &'static str>,
    continuing: bool,
    broken: bool,
    completing: Option<Turn>, // (a turn's end waiting on its limits being read: stopped_by_limit)
    reset: Option<f64>, // (when the usage limit that stopped its turn resets, for the host: hostresume.rs)
}

/// A chat's Codex thread: its App Server's command and the Wire that speaks to it.
pub(crate) fn spawn(
    start: Start,
    extra_env: &std::collections::BTreeMap<String, String>,
) -> Result<(tokio::process::Command, CodexWire), String> {
    let exe = exe().ok_or_else(|| "Codex isn't installed".to_owned())?;
    let mut command = tokio::process::Command::new(&exe);
    command
        .args(app_server_args(&start.profile))
        .current_dir(&start.cwd);
    match environment(extra_env, &start.profile)? {
        Some(env) => {
            command.env_clear().envs(env);
        }
        None => {
            command.envs(extra_env);
        }
    }
    Ok((command, wire(start)))
}

/// A chat's Codex thread's Wire, as it starts.
fn wire(start: Start) -> CodexWire {
    let read_only = start.ephemeral;
    let mode = if read_only {
        "default".to_owned()
    } else {
        mode(Some(&start.mode)).to_owned()
    };
    let catalog = catalog_of(&start.catalog);
    let effort = effort_of(&catalog, &start.model, start.effort.clone());
    let config = ThreadConfig {
        mcp_servers: start.servers.clone().filter(|s| !s.0.is_empty()),
        sandbox_workspace_write: writable_config(&mode, &start.writable, read_only),
    };
    let params = ThreadParams {
        cwd: start.cwd.clone(),
        permissions: permission_params(&mode, false, read_only, &[]),
        model: (start.model != "codex/default")
            .then(|| start.model.trim_start_matches("codex/").to_owned()),
        thread_id: start.resume.clone(),
        exclude_turns: start.resume.is_some().then_some(true),
        ephemeral: (start.resume.is_none() && start.ephemeral).then_some(true),
        config: (config.mcp_servers.is_some() || config.sandbox_workspace_write.is_some())
            .then_some(config),
        developer_instructions: start.instructions.clone().filter(|t| !t.is_empty()),
    };
    CodexWire {
        profile: start.profile,
        model: start.model,
        catalog,
        read_only,
        mode,
        writable: start.writable,
        effort,
        recover_empty: start.recover_empty,
        params,
        ids: 0,
        pending: HashMap::new(),
        asks: HashMap::new(),
        inputs: VecDeque::new(),
        context_usage: None,
        last_text: String::new(),
        streams: HashMap::new(),
        patches: HashMap::new(),
        held: HashMap::new(),
        tools: HashSet::new(),
        steers: vec![],
        indices: 0,
        thread: None,
        turn: None,
        starting: false,
        interrupting: false,
        limits: None,
        limits_at: 0.0,
        turn_at: 0.0,
        used_from: None,
        used: None,
        said: HashMap::new(),
        continuing: false,
        broken: false,
        completing: None,
        reset: None,
    }
}

fn emit(io: &mut Io, kind: &str, fields: Value) {
    let mut v = json!({"type": kind});
    if let Value::Object(fields) = fields {
        v.as_object_mut().unwrap().extend(fields);
    }
    io.emit.push(v);
}

impl CodexWire {
    fn rpc(&mut self, io: &mut Io, method: &'static str, params: impl Serialize, then: Pending) {
        self.ids += 1;
        self.pending.insert(self.ids, then);
        io.write.push(line(Request {
            id: self.ids,
            method,
            params,
        }));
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

    fn reject(&self, io: &mut Io, rid: &Value, message: &str) {
        let error = RpcErrorOut {
            code: -32601,
            message: message.to_owned(),
        };
        io.write.push(line(Refusal {
            id: rid.clone(),
            error,
        }));
    }

    fn result(&mut self, io: &mut Io, error: Option<&str>, interrupted: bool, duration: Number) {
        let used = turn_usage(self.used_from.take(), self.used.take());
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
            "is_error": error.is_some(), "duration_ms": duration, "num_turns": 1, "usage": used}),
        );
    }

    /// It can't go on: its start refused, the turn ended with why, and it's stopped.
    fn fail(&mut self, io: &mut Io, error: &str) {
        emit(io, "_stopping", json!({}));
        self.reply(io, &json!(INIT_RID), None, Some(error));
        self.result(io, Some(error), false, 0.into());
        io.kill = true;
    }

    /// The chat's model's choice in the catalog.
    fn choice(&self, value: &str) -> Option<&Choice> {
        self.catalog.iter().find(|m| m.value == value)
    }

    /// The model codex/default stands for, if the catalog says.
    fn resolved_default(&self) -> Option<String> {
        self.choice(&self.model)
            .and_then(|m| m.resolved_model.clone())
            .filter(|r| !r.is_empty())
    }

    fn current_model(&self) -> Option<(String, String)> {
        let mut model = self.model.clone();
        if model == "codex/default" {
            model = format!("codex/{}", self.resolved_default()?);
        }
        let id = model.trim_start_matches("codex/").to_owned();
        let name = self
            .choice(&model)
            .map(|m| m.display_name.clone())
            .filter(|n| !n.is_empty());
        Some((id.clone(), name.unwrap_or(id)))
    }

    fn notice(&mut self, line: &str, io: &mut Io) {
        if self.continuing
            && log_record(strip(&ANSI.replace_all(line, ""))).is_none()
            && !strip(line).is_empty()
        {
            return; // (the lines an error's ':' said follow: its one line says what's wrong, BaudeInternal#322)
        }
        self.continuing = continues(line);
        let model = self.current_model();
        let Some((kind, text)) =
            stderr_notice(line, model.as_ref().map(|(a, b)| (a.as_str(), b.as_str())))
        else {
            return;
        };
        if self.said.contains_key(&text) {
            return; // (each once: Codex repeats its warnings for every request)
        }
        self.said.insert(text.clone(), kind);
        emit(io, "_stderr", json!({"text": text}));
    }

    fn forget(&mut self, kinds: &[&str]) {
        self.said.retain(|_, kind| !kinds.contains(kind));
    }

    fn open(&mut self, io: &mut Io) {
        let resume = self.params.thread_id.is_some();
        let method = if resume {
            "thread/resume"
        } else {
            "thread/start"
        };
        let params = self.params.clone();
        self.rpc(io, method, params, Pending::Open { resume });
    }

    fn opened(&mut self, io: &mut Io, result: ThreadOpened) -> Result<(), String> {
        let thread = need(result.thread, "thread")?;
        let thread = need(thread.get().and_then(|t| t.id.clone()), "id")?.0;
        self.thread = Some(thread.clone());
        let model = text_of(&result.model);
        let model = if model.is_empty() {
            self.model.clone()
        } else {
            model.to_owned()
        };
        emit(
            io,
            "system",
            json!({"subtype": "init", "session_id": thread, "model": model}),
        );
        self.reply(
            io,
            &json!(INIT_RID),
            Some(json!({"current_permission_mode": self.mode, "commands": [],
            "applied": {"model": self.model, "effort": self.effort}})),
            None,
        );
        self.advance(io);
        Ok(())
    }

    fn event(
        &mut self,
        io: &mut Io,
        method: &str,
        rid: Option<Value>,
        params: Option<Value>,
    ) -> Result<(), String> {
        let of: ThreadOf = decoded(params.clone());
        if let Some(thread) = &of.thread_id
            && !thread
                .get()
                .is_some_and(|t| Some(t.as_str()) == self.thread.as_deref())
        {
            if let Some(rid) = rid {
                self.reject(io, &rid, "Request is for a different Codex thread");
            }
            return Ok(());
        }
        if let Some(rid) = rid {
            self.approval(io, method, rid, decoded(params));
            return Ok(());
        }
        match method {
            "turn/started" => {
                let turn = need(decoded::<TurnEvent>(params).turn, "turn")?;
                self.turn = Some(need(turn.id, "id")?.0);
                self.turn_at = now();
                self.starting = false;
                if self.interrupting {
                    self.interrupt(io);
                } else {
                    for msg in std::mem::take(&mut self.steers) {
                        self.steer(io, msg);
                    }
                }
                self.steers.clear();
                emit(
                    io,
                    "system",
                    json!({"subtype": "codex_turn_started", "session_id": self.thread}),
                );
            }
            "turn/completed" => {
                let turn = need(decoded::<TurnEvent>(params).turn, "turn")?;
                let (error, status) = completed_error(&turn);
                if error.is_some() && status != "interrupted" {
                    if let Some(job) = self.stopped_by_limit(&turn) {
                        self.completing = Some(turn);
                        io.jobs.push(job);
                        return Ok(());
                    }
                }
                self.finish(
                    io,
                    error.as_deref(),
                    turn.duration(),
                    status == "interrupted",
                );
            }
            "account/rateLimits/updated" => {
                let snapshot = decoded::<LimitsEvent>(params)
                    .rate_limits
                    .unwrap_or(Value::Null);
                if let Some(head) = limit_head(&snapshot) {
                    if head
                        .limit_id
                        .as_ref()
                        .is_none_or(|id| id.get().is_some_and(|id| id == "codex"))
                    {
                        self.limits = Some(snapshot.clone());
                        self.limits_at = now();
                    }
                    if baude_accounts::codex_exhausted(&snapshot) {
                        // (its subscription used up: the host disables it, and stops its chats: accounts.rs)
                        emit(
                            io,
                            "_codex_exhausted",
                            json!({"reset": crate::hostresume::codex_reset(&snapshot), "profile": self.profile}),
                        );
                    }
                }
            }
            "thread/tokenUsage/updated" => {
                let usage = decoded::<TokenUsageEvent>(params).token_usage;
                let usage = usage.as_ref().and_then(Loose::get);
                let total = usage
                    .and_then(|u| u.total.as_ref())
                    .and_then(Loose::get)
                    .cloned();
                let last = usage.and_then(|u| u.last.as_ref()).and_then(Loose::get);
                if let (Some(total), Some(last)) = (total, last) {
                    if self.used_from.is_none() {
                        self.used_from = Some(total.minus(last));
                    }
                    self.used = Some(total);
                }
                if let Some(used) = last
                    .and_then(|l| l.total_tokens.as_ref())
                    .and_then(Loose::get)
                {
                    let usage = ContextUsage {
                        total_tokens: *used,
                        max_tokens: usage
                            .and_then(|u| u.model_context_window.as_ref())
                            .and_then(Loose::get)
                            .cloned(),
                        show_without_limit: true,
                    };
                    self.context_usage = Some(usage.clone());
                    emit(
                        io,
                        "system",
                        json!({"subtype": "codex_context", "usage": usage}),
                    );
                }
            }
            "item/agentMessage/delta" => {
                let delta: DeltaEvent = decoded(params);
                let item = need(delta.item_id, "itemId")?.0;
                let delta = need(delta.delta, "delta")?;
                let delta = delta.get().ok_or("can only concatenate str")?;
                self.delta(io, &item, delta, false);
            }
            "item/started" | "item/completed" => {
                let item = need(decoded::<ItemEvent>(params).item, "item")?;
                self.item(io, &item, method == "item/completed")?;
            }
            "serverRequest/resolved" => {
                let resolved: Resolved = decoded(params);
                if let Some(key) = resolved
                    .request_id
                    .as_ref()
                    .and_then(crate::sessions::ask_key)
                {
                    self.asks.remove(&key);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A job reading the plan's limits, where a failed turn's error says a usage limit stopped it and none's been read
    /// since it began (stopped_by_limit's fetch); else the reset's worked out now and None.
    fn stopped_by_limit(&mut self, turn: &Turn) -> Option<Box<dyn FnOnce() -> Value + Send>> {
        let info = turn
            .error
            .as_ref()
            .and_then(Loose::get)
            .and_then(|e| e.codex_error_info.as_ref());
        let said_limit = info.is_some_and(|i| dumps(i).contains("usageLimitExceeded"));
        let fresh = self
            .limits
            .clone()
            .filter(|_| self.limits_at >= self.turn_at);
        if fresh.is_none()
            && said_limit
            && let Some(exe) = exe()
        {
            let profile = self.profile.clone();
            return Some(Box::new(move || {
                let fresh = rate_limits(Some(&exe), &profile, Duration::from_secs(10))
                    .ok()
                    .flatten();
                json!(Back { fresh })
            }));
        }
        self.reset = reset_of(said_limit, fresh.as_ref());
        None
    }

    fn finish(&mut self, io: &mut Io, error: Option<&str>, duration: Number, interrupted: bool) {
        if let Some(reset) = self.reset.take() {
            // (when the usage limit that stopped it resets: the host's, hostresume.rs)
            emit(io, "_limit_reset", json!({"reset": reset}));
        }
        self.turn = None;
        self.interrupting = false;
        self.streams.clear();
        self.held.clear();
        self.tools.clear();
        self.patches.clear();
        self.asks.clear();
        self.result(io, error, interrupted, duration);
        self.last_text.clear();
        self.starting = false;
        let steers = std::mem::take(&mut self.steers);
        self.inputs.extend(steers); // (sent as a turn that never started was: turns of their own)
        self.advance(io);
    }

    fn advance(&mut self, io: &mut Io) {
        loop {
            if self.thread.is_none()
                || self.turn.is_some()
                || self.starting
                || self.inputs.is_empty()
            {
                return;
            }
            let msg = self.inputs.pop_front().unwrap();
            let input = match msg.input() {
                Ok(input) => input,
                Err(error) => {
                    self.result(io, Some(&error), false, 0.into());
                    continue;
                }
            };
            let model = if self.model != "codex/default" {
                Some(self.model.trim_start_matches("codex/").to_owned())
            } else {
                self.resolved_default()
            };
            let params = line(TurnParams {
                thread_id: self.thread.as_deref(),
                input,
                client_user_message_id: msg.uuid(),
                model,
                effort: self.effort.clone().filter(|e| !e.is_empty()),
                permissions: permission_params(&self.mode, true, self.read_only, &self.writable),
            });
            self.starting = true;
            self.forget(&["error", "raw"]); // (a turn's own: one that comes back on a later turn is said again)
            self.rpc(io, "turn/start", params, Pending::TurnStart);
            return;
        }
    }

    /// A message sent at the turn going on given to it (turn/steer): Codex takes it in as the turn goes on, with no
    /// turn of its own; one the turn's over before it's taken (or that Codex won't take into it) runs as the next
    /// turn.
    fn steer(&mut self, io: &mut Io, msg: UserIn) {
        let Ok(input) = msg.input() else {
            return self.refused(io, msg); // (said as the turn it runs as fails, advance)
        };
        let params = line(SteerParams {
            thread_id: self.thread.as_deref(),
            expected_turn_id: self.turn.as_deref(),
            input,
            client_user_message_id: msg.uuid(),
        });
        self.rpc(io, "turn/steer", params, Pending::Steer(msg));
    }

    fn refused(&mut self, io: &mut Io, msg: UserIn) {
        self.inputs.push_back(msg);
        self.advance(io);
    }

    fn interrupt(&mut self, io: &mut Io) {
        self.interrupting = self.turn.is_none() && (self.starting || !self.inputs.is_empty());
        if let Some(turn) = self.turn.clone() {
            let params = line(InterruptParams {
                thread_id: self.thread.as_deref(),
                turn_id: &turn,
            });
            self.rpc(io, "turn/interrupt", params, Pending::Interrupt);
        }
    }

    /// Streamed text of an item's, sent on with its directives said as the finished reply says them (directives):
    /// a line that may be one held till it's whole; done: the item's finished, what's held sent.
    fn delta(&mut self, io: &mut Io, item_id: &str, text: &str, done: bool) {
        let mut text = self.held.remove(item_id).unwrap_or_default() + text;
        if !done {
            let start = text.rfind('\n').map_or(0, |i| i + 1);
            let tail = lstrip(&text[start..]);
            if !text[start..].is_empty()
                && (tail.is_empty() || tail == ":" || tail.starts_with("::"))
            {
                self.held
                    .insert(item_id.to_owned(), text[start..].to_owned());
                text.truncate(start);
            }
        }
        let text = directives(&text);
        if text.is_empty() {
            return;
        }
        if !self.streams.contains_key(item_id) {
            let index = self.indices;
            self.indices += 1;
            self.streams.insert(item_id.to_owned(), index);
            emit(
                io,
                "stream_event",
                json!({"event": {"type": "message_start", "message": {"id": item_id}}}),
            );
            emit(
                io,
                "stream_event",
                json!({"event": {"type": "content_block_start", "index": index, "content_block": {"type": "text"}}}),
            );
        }
        emit(
            io,
            "stream_event",
            json!({"event": {"type": "content_block_delta", "index": self.streams[item_id],
            "delta": {"type": "text_delta", "text": text}}}),
        );
    }

    fn assistant(&self, io: &mut Io, item_id: &str, block: Value) {
        emit(
            io,
            "assistant",
            json!({"message": {"id": item_id, "role": "assistant", "content": [block]}}),
        );
    }

    fn tool_result(&self, io: &mut Io, item_id: &str, content: Value, is_error: bool) {
        emit(
            io,
            "user",
            json!({"message": {"role": "user", "content": [{"type": "tool_result", "tool_use_id": item_id,
            "content": content, "is_error": is_error}]}}),
        );
    }

    fn item(&mut self, io: &mut Io, item: &Item, completed: bool) -> Result<(), String> {
        let kind = need(item.kind.clone(), "type")?.0;
        let item_id = need(item.id.clone(), "id")?.0;
        let summary = item
            .summary
            .as_ref()
            .and_then(Loose::get)
            .filter(|s| !s.is_empty());
        match kind.as_str() {
            "agentMessage" | "plan" if completed => {
                if self.held.contains_key(&item_id) {
                    self.delta(io, &item_id, "", true);
                }
                let text = need(item.text.as_ref(), "text")?;
                let text = directives(
                    text.as_ref()
                        .and_then(Loose::get)
                        .map_or("", String::as_str),
                );
                if kind == "agentMessage" {
                    self.last_text = text.clone();
                }
                self.assistant(io, &item_id, json!({"type": "text", "text": text}));
            }
            "reasoning" if completed && summary.is_some() => {
                let summary: Vec<&str> = summary
                    .into_iter()
                    .flatten()
                    .map(|s| s.0.as_str())
                    .collect();
                self.assistant(
                    io,
                    &item_id,
                    json!({"type": "thinking", "thinking": summary.join("\n")}),
                );
            }
            "contextCompaction" => {
                // (its conversation compacted: marked in the chat as Claude Code's is, #324)
                if !completed {
                    emit(
                        io,
                        "system",
                        json!({"subtype": "status", "status": "compacting"}),
                    );
                } else {
                    emit(
                        io,
                        "system",
                        json!({"subtype": "status", "status": null, "compact_result": "success"}),
                    );
                    emit(
                        io,
                        "system",
                        json!({"subtype": "compact_boundary", "compact_metadata": {"trigger": "auto"}}),
                    );
                }
            }
            "imageView" if completed => {
                if let Some(path) = item.path.as_ref().and_then(Loose::get) {
                    self.view_image(io, &item_id, path);
                }
            }
            "webSearch" if completed => {
                let action = item.action.as_ref().and_then(Loose::get);
                let query = [
                    text_of(&item.query),
                    action.map_or("", |a| text_of(&a.query)),
                ]
                .into_iter()
                .find(|q| !q.is_empty())
                .unwrap_or("");
                if self.tools.insert(item_id.clone()) {
                    self.assistant(io, &item_id, json!({"type": "tool_use", "id": item_id, "name": "WebSearch", "input": {"query": query}}));
                }
                let results = item.results.as_ref().and_then(Loose::get);
                let found: Vec<String> = results
                    .into_iter()
                    .flatten()
                    .filter_map(Loose::get)
                    .filter(|r| !text_of(&r.url).is_empty())
                    .map(|r| {
                        let title = text_of(&r.title);
                        format!(
                            "- [{}]({})",
                            if title.is_empty() {
                                text_of(&r.url)
                            } else {
                                title
                            },
                            text_of(&r.url)
                        )
                    })
                    .collect();
                self.tool_result(io, &item_id, json!(found.join("\n")), false);
            }
            _ => {
                if let Some((name, inp, output)) = tool(item) {
                    if kind == "fileChange" && !completed {
                        self.patches
                            .insert(item_id.clone(), need(item.changes.clone(), "changes")?);
                    }
                    if completed {
                        self.patches.remove(&item_id);
                    }
                    if self.tools.insert(item_id.clone()) {
                        self.assistant(
                            io,
                            &item_id,
                            json!({"type": "tool_use", "id": item_id, "name": name, "input": inp}),
                        );
                    }
                    if completed {
                        let failed = matches!(text_of(&item.status), "failed" | "declined")
                            || item.exit_code.is_some_and(|c| c.0);
                        self.tool_result(io, &item_id, output, failed);
                    }
                }
            }
        }
        Ok(())
    }

    /// Codex looked at a picture (its imageView): a Read of it, the picture its result, as Claude Code's Read of an
    /// image is; one that can't be read, said so.
    fn view_image(&mut self, io: &mut Io, item_id: &str, path: &str) {
        if !self.tools.insert(item_id.to_owned()) {
            return;
        }
        self.assistant(io, item_id, json!({"type": "tool_use", "id": item_id, "name": "Read", "input": {"file_path": path}}));
        let read = || -> std::io::Result<Vec<u8>> {
            let mut data = vec![];
            std::io::Read::read_to_end(
                &mut std::io::Read::take(std::fs::File::open(path)?, MAX_IMAGE + 1),
                &mut data,
            )?;
            if data.len() as u64 > MAX_IMAGE {
                let name = Path::new(path)
                    .file_name()
                    .map_or(String::new(), |n| n.to_string_lossy().into_owned());
                return Err(std::io::Error::other(format!(
                    "{name} is too large to show"
                )));
            }
            Ok(data)
        };
        let (content, error) = match read() {
            Ok(data) => {
                use base64::Engine;
                (
                    json!([{"type": "image", "source": {"type": "base64", "media_type": image_type(path),
                    "data": base64::engine::general_purpose::STANDARD.encode(data)}}]),
                    false,
                )
            }
            Err(e) => (
                json!(crate::state::os_text(&e, Some(Path::new(path)))),
                true,
            ),
        };
        self.tool_result(io, item_id, content, error);
    }

    fn approval(&mut self, io: &mut Io, method: &str, rid: Value, params: Approval) {
        let elicited = params.meta.clone().flatten().and_then(|m| match m {
            Loose::Is(m) => Some(m),
            Loose::Not(_) => None,
        });
        let truthy = |v: &Option<Value>| v.as_ref().filter(|v| crate::state::truthy(v)).cloned();
        let item_id = params.item_id.as_ref().and_then(Loose::get).cloned();
        let (name, inp) = if method == "item/commandExecution/requestApproval"
            && let Some(network) = truthy(&params.network_approval_context)
        {
            ("Codex network access".to_owned(), network)
        } else if method == "item/commandExecution/requestApproval"
            && let Some(command) = truthy(&params.command.command)
            && !params.additional_permissions.is_some_and(|p| p.0)
        {
            (
                "Bash".to_owned(),
                json!({"command": command, "cwd": params.cwd.as_ref().and_then(Loose::get),
                "description": command_summary(&params.command)}),
            )
        } else if method == "item/fileChange/requestApproval"
            && !params.grant_root.is_some_and(|g| g.0)
            && let Some(changes) = item_id.as_ref().and_then(|i| self.patches.get(i))
        {
            (
                "Codex file changes".to_owned(),
                json!({"changes": changes, "reason": text_of(&params.command.reason)}),
            )
        } else if method == "mcpServer/elicitation/request"
            && let Some(meta) = elicited.as_ref()
            && text_of(&meta.codex_approval_kind) == "mcp_tool_call"
            && let Some(tool) = meta.tool_name.as_ref().and_then(Loose::get)
        {
            // (an MCP tool asked about: Claude Code's name for it, as its own ask's)
            let inp = meta
                .tool_params
                .clone()
                .filter(Value::is_object)
                .unwrap_or(json!({}));
            let server = params
                .server_name
                .as_ref()
                .map_or_else(|| "null".to_owned(), |s| s.0.clone());
            (format!("mcp__{server}__{tool}"), inp)
        } else {
            return self.reject(io, &rid, &format!("Unsupported Codex request: {method}"));
        };
        let tool_use_id = if name == "Bash" { item_id } else { None };
        if let Some(key) = crate::sessions::ask_key(&rid) {
            self.asks.insert(key, (rid.clone(), params));
        }
        emit(
            io,
            "control_request",
            json!({"request_id": rid, "request": {"subtype": "can_use_tool", "tool_name": name,
            "input": inp, "tool_use_id": tool_use_id}}),
        );
    }

    /// At a turn: given it (steer); starting one, kept for it; else a turn of its own (false).
    fn steered(&mut self, io: &mut Io, msg: &UserIn) -> bool {
        if self.turn.is_some() && !self.interrupting {
            self.steer(io, msg.clone());
        } else if self.starting
            && self.thread.is_some()
            && !self.interrupting
            && self.inputs.is_empty()
        {
            self.steers.push(msg.clone());
        } else {
            return false;
        }
        true
    }

    fn decide(&mut self, io: &mut Io, rid: &Value, allow: bool) {
        let Some((rid, params)) = crate::sessions::ask_key(rid).and_then(|k| self.asks.remove(&k))
        else {
            return;
        };
        let mut decision = if allow { "accept" } else { "decline" };
        if params.meta.is_some() {
            // (an MCP tool's: an elicitation's answer)
            return io.write.push(line(Answer {
                id: rid,
                result: Elicited {
                    action: decision,
                    content: None,
                },
            }));
        }
        if let Some(available) = params
            .available_decisions
            .as_ref()
            .and_then(Loose::get)
            .filter(|a| !a.is_empty())
            && !available
                .iter()
                .any(|d| d.get().is_some_and(|d| d == decision))
        {
            decision = "cancel";
        }
        io.write.push(line(Answer {
            id: rid,
            result: Decision { decision },
        }));
    }

    fn request(&mut self, io: &mut Io, rid: &Value, request: HeadRequest) {
        let subtype = request.subtype.as_ref().map(|s| s.0.as_str());
        match subtype {
            Some("get_context_usage") => {
                // (as the host answers it for a Codex chat: what it last said, else that it has no limit to show)
                let usage = self
                    .context_usage
                    .as_ref()
                    .map_or(json!({"showWithoutLimit": true}), |u| json!(u));
                self.reply(io, rid, Some(usage), None)
            }
            Some("get_settings") => self.reply(
                io,
                rid,
                Some(json!({"applied": {"model": self.model, "effort": self.effort}})),
                None,
            ),
            Some("interrupt") => {
                self.interrupt(io);
                self.reply(io, rid, None, None);
            }
            Some("set_model")
                if request
                    .model
                    .as_ref()
                    .map_or("null", |m| m.0.as_str())
                    .starts_with("codex/") =>
            {
                self.model = request.model.map(|m| m.0).unwrap_or_default();
                self.forget(&["model"]); // (back to a model it can't use: said again)
                self.effort = effort_of(&self.catalog, &self.model, self.effort.clone());
                self.reply(io, rid, None, None);
            }
            Some("set_permission_mode")
                if request
                    .mode
                    .as_ref()
                    .and_then(Loose::get)
                    .is_some_and(|m| MODES.contains(&m.as_str())) =>
            {
                self.mode = text_of(&request.mode).to_owned();
                self.reply(io, rid, None, None);
            }
            Some("apply_flag_settings") => {
                let settings = request.settings.as_ref().and_then(Loose::get);
                let level = settings
                    .and_then(|s| s.effort_level.as_ref())
                    .and_then(Loose::get)
                    .cloned();
                self.effort = effort_of(&self.catalog, &self.model, level);
                self.reply(io, rid, None, None);
            }
            _ => self.reply(
                io,
                rid,
                None,
                Some(&format!(
                    "Codex backend does not support {}",
                    subtype.unwrap_or("null")
                )),
            ),
        }
    }

    fn answered(&mut self, io: &mut Io, msg: &Incoming) -> Result<(), String> {
        let rid = msg.id.as_ref().and_then(Value::as_u64);
        let Some(then) = rid.and_then(|r| self.pending.remove(&r)) else {
            return Ok(());
        };
        if let Some((_, message)) = msg.error() {
            match then {
                Pending::Initialize => self.fail(io, &message),
                Pending::TurnStart => self.finish(io, Some(&message), 0.into(), false),
                Pending::Open { resume } => {
                    if resume
                        && self.recover_empty
                        && message.to_lowercase().contains("no rollout found")
                    {
                        self.params.thread_id = None;
                        self.params.exclude_turns = None;
                        emit(
                            io,
                            "system",
                            json!({"subtype": "codex_discard_empty_thread"}),
                        );
                        let params = self.params.clone();
                        self.rpc(io, "thread/start", params, Pending::Open { resume: false });
                    } else {
                        self.fail(io, &message);
                    }
                }
                Pending::Steer(msg) => self.refused(io, msg),
                Pending::Interrupt => emit(io, "_stderr", json!({"text": message})),
            }
            return Ok(());
        }
        match then {
            Pending::Initialize => {
                io.write.push(line(Notification {
                    method: "initialized",
                }));
                self.open(io);
            }
            Pending::Open { .. } => self.opened(io, msg.result())?,
            _ => {}
        }
        Ok(())
    }
}

/// A limits job's answer (stopped_by_limit's): the snapshot it read, if it read one.
#[derive(Default, Serialize, Deserialize)]
struct Back {
    // (a rate-limits snapshot, as the App Server has it)
    #[serde(default)]
    fresh: Option<Value>,
}

/// When the usage limit that stopped a failed turn resets, where one did: its error says so (said_limit), or the
/// snapshot of its rate limits read since the turn began (fresh) says one's reached.
fn reset_of(said_limit: bool, fresh: Option<&Value>) -> Option<f64> {
    let reached = fresh
        .and_then(limit_head)
        .is_some_and(|h| h.rate_limit_reached_type.is_some_and(|r| r.0));
    if !said_limit && !reached {
        return None;
    }
    fresh.and_then(crate::hostresume::codex_reset)
}

/// A picture's type by its name, as Python's mimetypes guesses it; else PNG.
fn image_type(path: &str) -> &'static str {
    let ext = Path::new(path)
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "jpg" | "jpeg" | "jpe" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "svg" => "image/svg+xml",
        "tif" | "tiff" => "image/tiff",
        "ico" => "image/vnd.microsoft.icon",
        "heic" => "image/heic",
        "heif" => "image/heif",
        "avif" => "image/avif",
        _ => "image/png",
    }
}

impl Wire for CodexWire {
    fn start(&mut self, io: &mut Io) {
        let params = InitializeParams {
            client_info: ClientInfo {
                name: "baude",
                version: "0.1",
            },
        };
        self.rpc(io, "initialize", params, Pending::Initialize);
    }

    fn out(&mut self, line: &str, io: &mut Io) {
        if self.broken {
            return;
        }
        let Some(msg) = incoming(line) else {
            // (JSON that isn't a message is passed over; anything else is its log, on stdout)
            if serde_json::from_str::<IgnoredAny>(line).is_err() {
                self.notice(line, io);
            }
            return;
        };
        let rid = msg.id.clone().filter(|r| !r.is_null());
        let done = match msg.method() {
            Some(method) => {
                let method = method.to_owned();
                self.event(io, &method, rid, msg.params)
            }
            None => self.answered(io, &msg),
        };
        if let Err(e) = done {
            self.fail(io, &format!("Invalid Codex response: {e}"));
            self.broken = true; // (as Python's reader stops: its stdin closed, its end waited for)
            io.close = true;
        }
    }

    fn err(&mut self, line: &str, io: &mut Io) {
        self.notice(line, io);
    }

    fn input(&mut self, msg: Value, io: &mut Io) {
        // (a head's message: what's not one of these is passed over)
        match serde_json::from_value::<HeadIn>(msg).unwrap_or(HeadIn::Other) {
            HeadIn::User(msg) => {
                if !self.steered(io, &msg) {
                    self.inputs.push_back(msg);
                    self.advance(io);
                }
            }
            HeadIn::ControlResponse { response } => {
                let allow = response
                    .response
                    .behavior
                    .as_ref()
                    .and_then(Loose::get)
                    .is_some_and(|b| b == "allow");
                self.decide(io, &response.request_id, allow);
            }
            HeadIn::ControlRequest {
                request_id,
                request,
            } => self.request(io, &request_id, request),
            HeadIn::Catalog { catalog } => {
                self.catalog = catalog_of(&catalog);
                self.effort = effort_of(&self.catalog, &self.model, self.effort.clone());
            }
            HeadIn::Other => {}
        }
    }

    fn back(&mut self, back: Value, io: &mut Io) {
        let Some(turn) = self.completing.take() else {
            return;
        };
        let back: Back = serde_json::from_value(back).unwrap_or_default();
        self.reset = reset_of(true, back.fresh.as_ref().filter(|f| !f.is_null()));
        let (error, status) = completed_error(&turn);
        self.finish(
            io,
            error.as_deref(),
            turn.duration(),
            status == "interrupted",
        );
    }
}

/// (its error, its status) of a turn's turn/completed.
fn completed_error(turn: &Turn) -> (Option<String>, String) {
    let status = turn
        .status
        .as_ref()
        .filter(|s| !s.is_null())
        .map(crate::text::str_of)
        .unwrap_or_default();
    let message = turn
        .error
        .as_ref()
        .and_then(Loose::get)
        .and_then(|e| e.message.as_ref())
        .filter(|m| crate::state::truthy(m));
    let error = if let Some(message) = message {
        Some(crate::text::str_of(message))
    } else if !status.is_empty() && status != "completed" {
        Some(status.clone())
    } else {
        None
    };
    (error, status)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// model/list's entries as the catalog has them, as models() hands it out.
    fn listed(entries: &[Value]) -> Vec<Value> {
        let entries: Vec<ModelEntry> = entries
            .iter()
            .map(|e| serde_json::from_value(e.clone()).unwrap())
            .collect();
        choices(&entries).iter().map(|c| json!(c)).collect()
    }

    // (each expected value is codex.py's own answer for the same input)
    #[test]
    fn says_codex_as_codex_py_does() {
        let long = "x".repeat(400);
        assert_eq!(
            [
                r#"unexpected status 400: {"error": {"message": "bad  model"}}"#,
                "a\n b  c",
                &long,
                r#"h: {"error": "plain text"}"#,
                "h: {not json"
            ]
            .map(|m| plain(m, 300)),
            [
                "unexpected status 400: bad model".to_owned(),
                "a b c".into(),
                format!("{}…", "x".repeat(299)),
                "h: plain text".into(),
                "h: {not json".into()
            ]
        );
        let summaries = [
            json!({"reason": "why\nmore"}),
            json!({"command": "/bin/bash -lc 'echo hi\n# c'"}),
            json!({"commandActions": [{"type":"read","name":"a.py"},{"type":"read"},{"type":"search","path":"p"},{"type":"listFiles"},{"type":"x","command":"zsh -c 'ls'"}]}),
            json!({"command": "# only\n"}),
        ];
        assert_eq!(
            summaries.map(|i| command_summary(&serde_json::from_value(i).unwrap())),
            [
                "why",
                "echo hi",
                "Read a.py; Read file; Search p; List files; ls",
                "# only"
            ]
        );
        assert_eq!(
            [
                "::git-stage{cwd=\"/x\"}\nok",
                "a\n  ::browser-complete{title=\"Done \\\"it\\\" *now*\"}  \nb",
                "no :: here",
                "::x{title=\"\"}"
            ]
            .map(directives),
            ["ok", "a\n*Done \"it\" \\*now\\**\nb", "no :: here", ""]
        );
        let notices = [
            ("2026-11-28T13:37:40Z ERROR codex_core::x: error=boom", None),
            (r#"{"level":"error","target":"t","fields":{"a":1,"b":"x"}}"#, None),
            (r#"{"level":"warn","fields":{"message":"The 'gpt-9' model is not supported when using Codex with a ChatGPT account"}}"#, Some(("gpt-9", "GPT 9"))),
            ("\x1b[31mpanic!\x1b[0m", None),
            ("INFO a: b", None),
            (r#"{"level":"ERROR","target":"codex_otel::y"}"#, None),
            (r#"{"level":"ERROR","target":""}"#, None),
        ]
        .map(|(l, m)| stderr_notice(l, m).map(|(k, t)| (k, t.replace("can’t", "can't"))));
        assert_eq!(notices[0], Some(("error", "Codex: boom".into())));
        assert_eq!(notices[1], Some(("error", "Codex: a=1 b=x".into())));
        assert_eq!(notices[2].as_ref().unwrap().0, "model");
        assert_eq!(notices[3], Some(("raw", "panic!".into())));
        assert_eq!((notices[4].clone(), notices[5].clone()), (None, None));
        assert_eq!(
            notices[6],
            Some(("error", "Codex: an error in Codex".into()))
        );
        assert_eq!(
            json!(listed(&[
                json!({"id":"gpt-5.5","displayName":"GPT-5.5-terra","supportedReasoningEfforts":[{"reasoningEffort":"low"}],"isDefault":false}),
                json!({"model":"o3","displayName":"o3"})
            ])),
            json!([{"value": "codex/default", "displayName": "Codex (default model)"}, {"value": "codex/gpt-5.5", "resolvedModel": "gpt-5.5", "displayName": "GPT 5.5 Terra", "description": "", "supportsEffort": true, "supportedEffortLevels": ["low"], "defaultEffort": null, "isDefault": false}, {"value": "codex/o3", "resolvedModel": "o3", "displayName": "o3", "description": "", "supportsEffort": false, "supportedEffortLevels": [], "defaultEffort": null, "isDefault": false}])
        );
        let content = |v: Value| serde_json::from_value::<UserContent>(v).unwrap();
        assert_eq!(
            json!(user_input(&content(json!("hi"))).unwrap()),
            json!([{"type": "text", "text": "hi", "text_elements": []}])
        );
        assert_eq!(
            [
                json!(5),
                json!([1]),
                json!([{"type":"document"}]),
                json!([{"type":"image","source":{}}])
            ]
            .map(|b| user_input(&content(b)).unwrap_err()),
            [
                "Codex input must be text or a list of content blocks",
                "Invalid Codex content block",
                "Codex does not support document attachments in Baude",
                "Codex images must have a base64 source"
            ]
        );
    }

    /// A Codex App Server conversation, as recorded lines of its protocol: what the wire writes and emits at each
    /// step, kept in codex_golden.json (written by the code before its typing, BaudeInternal#618) to be the same.
    fn conversation(start: Start, steps: &[(&str, Value)]) -> Value {
        let mut w = wire(start);
        let mut io = Io::default();
        let mut out = vec![];
        let mut record = |what: &str, given: &Value, io: &mut Io| {
            out.push(json!({"step": what, "given": given, "write": std::mem::take(&mut io.write),
                "emit": std::mem::take(&mut io.emit), "jobs": io.jobs.len(), "kill": io.kill, "close": io.close}));
            io.jobs.clear();
        };
        w.start(&mut io);
        record("start", &Value::Null, &mut io);
        for (kind, v) in steps {
            match *kind {
                "out" => w.out(&v.to_string(), &mut io),
                "raw" => w.out(v.as_str().unwrap(), &mut io),
                "err" => w.err(v.as_str().unwrap(), &mut io),
                "in" => w.input(v.clone(), &mut io),
                "back" => w.back(v.clone(), &mut io),
                _ => unreachable!(),
            }
            record(kind, v, &mut io);
        }
        json!(out)
    }

    fn start(model: &str, resume: Option<&str>) -> Start {
        Start {
            cwd: "/w".into(),
            model: model.into(),
            resume: resume.map(str::to_owned),
            effort: Some("high".into()),
            ephemeral: false,
            catalog: listed(&[
                json!({"id": "gpt-5.5", "displayName": "GPT-5.5", "isDefault": true, "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "medium"}]}),
                json!({"model": "o3", "displayName": "o3", "description": "old"}),
            ]),
            mode: "default".into(),
            recover_empty: true,
            profile: "p".into(),
            servers: servers(
                &json!({"mesh": {"command": "m", "args": []}, "chat": {"url": "u"}}),
                "default",
                &["run"],
            ),
            instructions: Some("be brief".into()),
            writable: vec!["/mem".into()],
        }
    }

    fn golden() -> Value {
        let t = |m: &str, p: Value| json!({"method": m, "params": p});
        let th = |mut p: Value| {
            p["threadId"] = json!("th1");
            p
        };
        let a = conversation(
            start("codex/default", None),
            &[
                ("out", json!({"id": 1, "result": {"userAgent": "codex"}})),
                (
                    "out",
                    json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "gpt-5.5"}}),
                ),
                (
                    "in",
                    json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": [{"type": "text", "text": "hi"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA=="}}]}}),
                ),
                ("out", t("turn/started", th(json!({"turn": {"id": "tu1"}})))),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "and this"}}),
                ),
                ("out", json!({"id": 4, "result": {"turnId": "tu1"}})),
                (
                    "out",
                    t(
                        "item/agentMessage/delta",
                        th(json!({"itemId": "m1", "delta": "Hello\n::git-st"})),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/agentMessage/delta",
                        th(json!({"itemId": "m1", "delta": "age{title=\"Staged\"}\nmore"})),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "agentMessage", "id": "m1", "text": "Hello\n::git-stage{title=\"Staged\"}\nmore"}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "reasoning", "id": "r1", "summary": ["think", "more"]}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/started",
                        th(
                            json!({"item": {"type": "commandExecution", "id": "c1", "command": "/bin/zsh -lc 'ls -la'", "cwd": "/w",
                    "commandActions": [{"type": "listFiles", "path": "."}]}}),
                        ),
                    ),
                ),
                (
                    "out",
                    json!({"id": 50, "method": "item/commandExecution/requestApproval", "params": th(json!({"itemId": "c1",
                    "command": "ls -la", "cwd": "/w", "availableDecisions": ["accept", "decline"]}))}),
                ),
                (
                    "in",
                    json!({"type": "control_response", "response": {"request_id": 50, "response": {"behavior": "allow"}}}),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "commandExecution", "id": "c1", "command": "ls", "aggregatedOutput": "a\nb", "exitCode": 0, "status": "completed"}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/started",
                        th(
                            json!({"item": {"type": "fileChange", "id": "f1", "changes": [{"path": "a.py", "kind": "update", "diff": "@@"}]}}),
                        ),
                    ),
                ),
                (
                    "out",
                    json!({"id": "51", "method": "item/fileChange/requestApproval", "params": th(json!({"itemId": "f1", "reason": "edit"}))}),
                ),
                (
                    "in",
                    json!({"type": "control_response", "response": {"request_id": "51", "response": {"behavior": "deny"}}}),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "fileChange", "id": "f1", "changes": [], "status": "declined"}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "mcpToolCall", "id": "x1", "server": "mesh", "tool": "hosts", "arguments": {"a": 1},
                    "result": {"content": [{"type": "text", "text": "ok"}, {"type": "image", "data": "AA==", "mimeType": "image/jpeg"}, {"type": "audio"}]}}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "mcpToolCall", "id": "x2", "server": "s", "tool": "t", "error": {"message": "nope"}}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "mcpToolCall", "id": "x3", "server": "s", "tool": "t", "result": {"structuredContent": {"k": 2}}}}),
                        ),
                    ),
                ),
                (
                    "out",
                    json!({"id": 52, "method": "mcpServer/elicitation/request", "params": th(json!({"serverName": "mesh",
                    "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": "run", "tool_params": {"cmd": "x"}}}))}),
                ),
                (
                    "in",
                    json!({"type": "control_response", "response": {"request_id": 52, "response": {"behavior": "deny"}}}),
                ),
                (
                    "out",
                    json!({"id": 53, "method": "item/commandExecution/requestApproval", "params": th(json!({"itemId": "c2",
                    "networkApprovalContext": {"host": "x.com"}}))}),
                ),
                (
                    "out",
                    t("serverRequest/resolved", th(json!({"requestId": 53}))),
                ),
                (
                    "in",
                    json!({"type": "control_response", "response": {"request_id": 53, "response": {"behavior": "allow"}}}),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "webSearch", "id": "w1", "query": "", "action": {"query": "rust"},
                    "results": [{"url": "https://a", "title": "A"}, {"url": "https://b"}, {"title": "no url"}]}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(
                            json!({"item": {"type": "imageView", "id": "i1", "path": "/nonexistent/pic.png"}}),
                        ),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/started",
                        th(json!({"item": {"type": "contextCompaction", "id": "cc"}})),
                    ),
                ),
                (
                    "out",
                    t(
                        "item/completed",
                        th(json!({"item": {"type": "contextCompaction", "id": "cc"}})),
                    ),
                ),
                (
                    "out",
                    t(
                        "thread/tokenUsage/updated",
                        th(json!({"tokenUsage": {"modelContextWindow": 1000,
                    "total": {"inputTokens": 500, "cachedInputTokens": 100, "outputTokens": 50, "totalTokens": 550},
                    "last": {"inputTokens": 200, "cachedInputTokens": 50, "outputTokens": 20, "totalTokens": 220}}})),
                    ),
                ),
                (
                    "out",
                    t(
                        "account/rateLimits/updated",
                        json!({"rateLimits": {"limitId": "codex", "primary": {"usedPercent": 40, "windowDurationMins": 300, "resetsAt": 1900000000}}}),
                    ),
                ),
                (
                    "out",
                    json!({"id": 54, "method": "item/commandExecution/requestApproval", "params": {"threadId": "other", "itemId": "c3"}}),
                ),
                (
                    "out",
                    json!({"id": 55, "method": "workspace/doThing", "params": th(json!({}))}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "get_context_usage"}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r2", "request": {"subtype": "get_settings"}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r3", "request": {"subtype": "set_model", "model": "codex/o3"}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r4", "request": {"subtype": "set_permission_mode", "mode": "auto"}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r5", "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r6", "request": {"subtype": "rewind_files"}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r7", "request": {"subtype": "set_model", "model": "codex/gpt-5.5"}}),
                ),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r8", "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}}}),
                ),
                (
                    "in",
                    json!({"type": "_codex_catalog", "catalog": listed(&[json!({"id": "gpt-5.5", "supportedReasoningEfforts": [{"reasoningEffort": "xhigh"}], "defaultReasoningEffort": "xhigh"})])}),
                ),
                (
                    "err",
                    json!(
                        "2026-11-28T13:37:40Z ERROR codex_core::x: error=unexpected status 400: {\"error\": {\"message\": \"bad\"}}"
                    ),
                ),
                (
                    "err",
                    json!(
                        "2026-11-28T13:37:40Z ERROR codex_core::x: error=unexpected status 400: {\"error\": {\"message\": \"bad\"}}"
                    ),
                ),
                (
                    "err",
                    json!(
                        "{\"level\":\"WARN\",\"fields\":{\"message\":\"The 'gpt-5.5' model is not supported when using Codex with a ChatGPT account\"}}"
                    ),
                ),
                ("raw", json!("not json at all")),
                (
                    "in",
                    json!({"type": "control_request", "request_id": "r9", "request": {"subtype": "interrupt"}}),
                ),
                (
                    "out",
                    json!({"id": 5, "error": {"message": "no turn to interrupt"}}),
                ),
                (
                    "out",
                    t(
                        "turn/completed",
                        th(
                            json!({"turn": {"id": "tu1", "status": "interrupted", "durationMs": 1234}}),
                        ),
                    ),
                ),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": [{"type": "document"}]}}),
                ),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "next"}}),
                ),
                (
                    "out",
                    json!({"id": 6, "error": {"code": -32000, "message": "model overloaded"}}),
                ),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "again"}}),
                ),
                ("out", t("turn/started", th(json!({"turn": {"id": "tu2"}})))),
                (
                    "out",
                    t(
                        "turn/completed",
                        th(json!({"turn": {"id": "tu2", "status": "failed",
                    "error": {"message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded"}}})),
                    ),
                ),
                (
                    "back",
                    json!({"fresh": {"limitId": "codex", "rateLimitReachedType": "quota", "primary": {"usedPercent": 100, "resetsAt": 1900000500}}}),
                ),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "more"}}),
                ),
                ("out", t("turn/started", th(json!({"turn": {"id": "tu3"}})))),
                ("out", t("item/started", th(json!({"item": {"id": "z"}})))),
                (
                    "out",
                    t(
                        "turn/completed",
                        th(json!({"turn": {"id": "tu3", "status": "completed"}})),
                    ),
                ),
            ],
        );
        let b = conversation(
            start("codex/o3", Some("old")),
            &[
                ("out", json!({"id": 1, "result": {}})),
                (
                    "out",
                    json!({"id": 2, "error": {"code": -32600, "message": "No rollout found for thread id old"}}),
                ),
                ("out", json!({"id": 3, "result": {"thread": {"id": "th2"}}})),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "hi"}}),
                ),
                ("out", json!({"id": 4, "error": {"message": ""}})),
            ],
        );
        let mut ro = start("codex/gpt-5.5", None);
        ro.ephemeral = true;
        ro.mode = "bypassPermissions".into();
        let c = conversation(
            ro,
            &[
                ("out", json!({"id": 1, "result": {}})),
                ("out", json!({"id": 2, "result": {"thread": {}}})),
            ],
        );
        let mut full = start("codex/gpt-5.5", None);
        full.mode = "bypassPermissions".into();
        let d = conversation(
            full,
            &[(
                "out",
                json!({"id": 1, "error": {"message": "not logged in"}}),
            )],
        );
        let mut full = start("codex/gpt-5.5", None);
        full.mode = "bypassPermissions".into();
        let e = conversation(
            full,
            &[
                ("out", json!({"id": 1, "result": {}})),
                ("out", json!({"id": 2, "result": {"thread": {"id": "th3"}}})),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "go"}}),
                ),
                (
                    "in",
                    json!({"type": "user", "message": {"role": "user", "content": "steer early"}}),
                ),
                (
                    "out",
                    t(
                        "turn/started",
                        json!({"threadId": "th3", "turn": {"id": "t9"}}),
                    ),
                ),
                (
                    "out",
                    json!({"id": 4, "error": {"message": "no active turn"}}),
                ),
                (
                    "out",
                    t(
                        "item/agentMessage/delta",
                        json!({"threadId": "th3", "itemId": "m", "delta": 5}),
                    ),
                ),
            ],
        );
        let usage = [
            json!({"rate_limit": {"primary_window": {"used_percent": 12.5, "limit_window_seconds": 18000, "reset_at": 1900000000},
                "secondary_window": {"used_percent": 3, "limit_window_seconds": 604800}, "limit_reached": true}}),
            json!({"rate_limits": {"primary_window": {"used_percent": 1}}}),
            json!({"rate_limit": {}}),
            json!({"rate_limit": 5}),
            json!([1]),
        ]
        .map(|b| match usage_snapshot(&serde_json::to_vec(&b).unwrap()) {
            Ok(s) => json!({"ok": s}),
            Err(Usage::Invalid) => json!("invalid"),
            Err(_) => json!("other"),
        });
        let auth = [
            json!({"tokens": {"access_token": "at", "account_id": "acc"}}),
            json!({"auth_mode": "apikey", "tokens": {"access_token": "at"}}),
            json!({"OPENAI_API_KEY": "sk"}),
            json!({"OPENAI_API_KEY": "sk", "tokens": {"access_token": "at"}}),
            json!({"tokens": {"refresh_token": "r"}}),
            json!(3),
        ]
        .map(|a| json!(auth_tokens(&serde_json::to_vec(&a).unwrap())));
        let f = json!({"usage": usage, "auth": auth});
        json!({"a": a, "b": b, "c": c, "d": d, "e": e, "f": f})
    }

    #[test]
    fn its_conversations_are_as_they_were() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/codex_golden.json");
        let got = golden();
        if std::env::var_os("CODEX_GOLDEN_WRITE").is_some() {
            std::fs::write(&path, serde_json::to_string_pretty(&got).unwrap() + "\n").unwrap();
        }
        let want: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(got["f"], want["f"]);
        for k in ["a", "b", "c", "d", "e"] {
            let (got, want) = (got[k].as_array().unwrap(), want[k].as_array().unwrap());
            for (i, (g, w)) in got.iter().zip(want).enumerate() {
                assert_eq!(g, w, "conversation {k}, step {i}");
            }
            assert_eq!(got.len(), want.len(), "conversation {k}");
        }
    }
}
