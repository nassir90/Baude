//! Codex's App Server: a chat's Codex thread spoken to over stdio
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
    agentmsg::HeadSaid,
    agentmsg::out::{
        Answer, Applied, AssistantMessage, Block, CanUseTool, CompactMetadata, ContextUsage,
        ControlResponse, ImageData, MessageHead, Out, ResultBlock, RpcId, StreamEvent, System,
        Delta, ToolContent, ToolInput, ToolResults, TurnResult, Usage,
    },
    jsonfields::{Loose, Said, Truthy, present},
    state::now,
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
// (a file Codex's model cites inline for Codex's own app to draw as a chip: :codex-file-citation{path="…" purpose="…"},
// said as the path in code, which the apps draw as a chip and Signal opens: BaudeInternal#652)
static CITATION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r":codex-file-citation\{([^}\n]*)\}").unwrap());
static CITATION_PATH: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bpath="((?:[^"\\]|\\.)*)""#).unwrap());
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

// ---- reading what Codex sends: its fields as they're used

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

/// One of Codex's JSON-RPC lines: a request or notification of its own (method), or the answer to one of ours. Its
/// params (or result) are decoded from its line as its method (or the request it answers) says they are.
struct Incoming {
    head: Head,
    line: String,
}

#[derive(Deserialize)]
struct Head {
    #[serde(default)]
    id: Option<Loose<RpcId>>,
    #[serde(default)]
    method: Option<Loose<String>>,
    #[serde(default)]
    error: Option<Loose<RpcError>>,
}

#[derive(Deserialize)]
struct WithParams<T> {
    #[serde(default = "Option::default")]
    params: Option<T>,
}

#[derive(Deserialize)]
struct WithResult<T> {
    #[serde(default = "Option::default")]
    result: Option<T>,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RpcError {
    #[serde(default)]
    code: Option<i64>,
    #[serde(default)]
    message: Option<Said>,
}

impl Incoming {
    fn id(&self) -> Option<RpcId> {
        self.head.id.as_ref().and_then(Loose::get).cloned()
    }

    fn method(&self) -> Option<&str> {
        self.head
            .method
            .as_ref()
            .and_then(Loose::get)
            .map(String::as_str)
            .filter(|m| !m.is_empty())
    }

    /// The error it answers with, as its message says it (Codex request failed, if it says none).
    fn error(&self) -> Option<(Option<i64>, String)> {
        self.head.error.as_ref().map(|e| {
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
        serde_json::from_str::<WithResult<T>>(&self.line)
            .ok()
            .and_then(|r| r.result)
            .unwrap_or_default()
    }

    /// Its params, decoded as its method says they are (their Default if there are none, or they aren't that).
    fn params<T: serde::de::DeserializeOwned + Default>(&self) -> T {
        serde_json::from_str::<WithParams<T>>(&self.line)
            .ok()
            .and_then(|r| r.params)
            .unwrap_or_default()
    }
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
struct Answered<R> {
    id: RpcId,
    result: R,
}

#[derive(Serialize)]
struct Refusal {
    id: RpcId,
    error: RpcErrorOut,
}

#[derive(Serialize)]
struct RpcErrorOut {
    code: i64,
    message: String,
}

/// A message written to Codex (agent.rs's Io takes it as JSON).
fn write(io: &mut Io, msg: impl Serialize) {
    io.write
        .push(serde_json::to_value(msg).expect("a Codex message encodes"));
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
/// A mode as a contained chat may have it: Bypass Permissions has no sandbox.
fn within(mode: String, forced: bool) -> String {
    if forced && mode == "bypassPermissions" { "default".into() } else { mode }
}

impl Permissions {
    /// A contained chat's: what its sandbox stops is stopped, not asked about (an approval would run it outside).
    fn kept(self, forced: bool) -> Self {
        Self { approval_policy: if forced { "never" } else { self.approval_policy }, ..self }
    }
}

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
    // Omission inherits the CLI or resumed thread setting. Null explicitly clears it.
    service_tier: Option<&'static str>,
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
    // Omission inherits the CLI or resumed thread setting. Null explicitly clears it.
    service_tier: Option<&'static str>,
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
    let text = citations(text);
    if !text.contains("::") {
        return text;
    }
    DIRECTIVE
        .replace_all(&text, |m: &regex::Captures| {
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

/// Where in line a citation starts that isn't closed yet (or the start of one may be what ends it).
fn citation_begun(line: &str) -> Option<usize> {
    const OPEN: &str = ":codex-file-citation{";
    let at = line.rfind(':')?;
    let tail = &line[at..];
    let open = if tail.starts_with(OPEN) {
        !tail.contains('}')
    } else {
        OPEN.starts_with(tail)
    };
    open.then_some(at)
}

/// text with each file Codex's model cites (CITATION) said as its path, in code; one with no path left out.
fn citations(text: &str) -> String {
    if !text.contains(":codex-file-citation{") {
        return text.to_owned();
    }
    CITATION
        .replace_all(text, |m: &regex::Captures| {
            CITATION_PATH
                .captures(&m[1])
                .map(|path| path[1].replace("\\\"", "\"").replace('`', ""))
                .filter(|path| !path.is_empty())
                .map_or_else(String::new, |path| format!("`{path}`"))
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

/// (level, target, fields: free form, a tracing record's own) of one line of Codex's tracing log, JSON or plain text (its message, without the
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

/// What was said in a voice call, as Codex takes it into the thread.
#[derive(Serialize)]
struct VoiceItem {
    #[serde(rename = "type")]
    kind: &'static str,
    role: Option<String>,
    content: [VoiceText; 1],
}

#[derive(Serialize)]
struct VoiceText {
    #[serde(rename = "type")]
    kind: &'static str,
    text: Option<String>,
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
                    &[("model", name.into())],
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

/// A turn's tokens, the thread's totals before it (before) and after (now): input not read from a cache or written
/// to it apart from those that were.
fn turn_usage(before: Option<Tokens>, now: Option<Tokens>) -> Usage {
    let Some(now) = now else {
        let none = Some(0);
        return Usage {
            input_tokens: none,
            cache_read_input_tokens: none,
            cache_creation_input_tokens: none,
            output_tokens: none,
        };
    };
    let d = now.minus(&before.unwrap_or_default());
    let (input, cached, written) = (
        d.input_tokens.max(0),
        d.cached_input_tokens.max(0),
        d.cache_write_input_tokens.max(0),
    );
    Usage {
        input_tokens: Some((input - cached - written).max(0)),
        cache_read_input_tokens: Some(cached),
        cache_creation_input_tokens: Some(written),
        output_tokens: Some(d.output_tokens.max(0)),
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
        request_id: Option<RpcId>,
        #[serde(default)]
        request: HeadRequest,
    },
    #[serde(rename = "_codex_catalog")]
    Catalog {
        #[serde(default)]
        catalog: Vec<Choice>,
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
    kind: Option<Said>,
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
        let kind = block.kind.as_ref().map(|k| k.0.as_str());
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
            // (its type: a string's text, anything else its JSON)
            let kind = kind.unwrap_or("None");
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
    request_id: Option<RpcId>,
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
    #[serde(default, deserialize_with = "present")]
    effort_level: Option<Option<Loose<String>>>,
    #[serde(default, deserialize_with = "present")]
    fast_mode: Option<Option<bool>>,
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
    #[serde(default)]
    command: Option<Loose<String>>,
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
        text_of(&self.command)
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
    #[serde(default)]
    changes: Option<Loose<Vec<FileChange>>>,
    #[serde(default)]
    server: Option<Said>,
    #[serde(default)]
    tool: Option<Said>,
    // (an MCP tool's arguments: free form, its own input schema's)
    #[serde(default)]
    arguments: Option<Value>,
    #[serde(default)]
    result: Option<Loose<McpResult>>,
    #[serde(default)]
    error: Option<McpError>,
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

/// One of a file change's files, as Codex says it (and a Codex file changes call's input shows it).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct FileChange {
    #[serde(default)]
    path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kind: Option<ChangeKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    diff: Option<String>,
}

/// What a change does to its file: its name (add, delete, update), or that and where it's moved to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum ChangeKind {
    Named(String),
    Tagged(PatchKind),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct PatchKind {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    move_path: Option<String>,
}

/// An MCP tool call's result.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct McpResult {
    #[serde(default)]
    content: Option<Loose<Vec<McpContent>>>,
    // (the tool's structured result: free form, its own output schema's; shown as its JSON)
    #[serde(default, deserialize_with = "present")]
    structured_content: Option<Value>,
}

/// An MCP tool call's error: its text, or an object with its message.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum McpError {
    Text(String),
    Said {
        #[serde(default)]
        message: Option<Loose<String>>,
    },
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum McpContent {
    Known(McpBlock),
    // (any other content block, of the tool's: passed on unread, shown as its JSON)
    Other(Value),
}

#[derive(Clone, Debug, Deserialize)]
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
    // (the network access asked for, as Codex says it: passed on unread, the ask's input)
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
    status: Option<Said>,
    #[serde(default)]
    error: Option<Loose<TurnError>>,
    #[serde(default)]
    duration_ms: Option<Loose<Number>>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TurnError {
    #[serde(default)]
    message: Option<Said>,
    #[serde(default)]
    codex_error_info: Option<ErrorInfo>,
}

/// Codex's kind of error: its name, or an object named by it (and what it says of it).
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum ErrorInfo {
    Name(String),
    Detail(BTreeMap<String, IgnoredAny>),
    Other(IgnoredAny),
}

impl ErrorInfo {
    /// Whether it says a usage limit stopped the turn.
    fn usage_limit(&self) -> bool {
        match self {
            ErrorInfo::Name(n) => n.contains("usageLimitExceeded"),
            ErrorInfo::Detail(d) => d.keys().any(|k| k.contains("usageLimitExceeded")),
            ErrorInfo::Other(_) => false,
        }
    }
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
    #[serde(default)]
    rate_limits: Option<Loose<RateLimits>>,
}

/// A rate-limits snapshot, as the App Server has it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct RateLimits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    limit_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    primary: Option<RateWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    secondary: Option<RateWindow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    rate_limit_reached_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spend_control_reached: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    credits: Option<Credits>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RateWindow {
    #[serde(default)]
    used_percent: Option<Number>,
    #[serde(default)]
    window_duration_mins: Option<i64>,
    #[serde(default)]
    resets_at: Option<ResetAt>,
}

/// When a window resets: a time in seconds (or milliseconds), or an ISO time.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
enum ResetAt {
    Number(Number),
    Text(String),
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Credits {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    spend_control_reached: Option<bool>,
}

impl RateLimits {
    /// Whether it's Codex's own (not another limit's).
    fn codex(&self) -> bool {
        self.limit_id.as_deref().is_none_or(|id| id == "codex")
    }

    fn reached(&self) -> bool {
        self.rate_limit_reached_type
            .as_deref()
            .is_some_and(|r| !r.is_empty())
    }

    /// Its primary and secondary windows, each with how much is used (one that doesn't say: none).
    fn windows(&self) -> impl Iterator<Item = (&'static str, &RateWindow)> {
        [("primary", &self.primary), ("secondary", &self.secondary)]
            .into_iter()
            .filter_map(|(which, w)| Some((which, w.as_ref()?)))
    }

    /// Its windows as limits: (name, percent used, when it resets).
    pub(crate) fn limits(&self) -> Vec<baude_accounts::Limit> {
        self.windows()
            .filter_map(|(which, w)| {
                let used = w.used_percent.as_ref()?.as_f64()?;
                let minutes = w.window_duration_mins.map_or(Value::Null, Value::from);
                Some((baude_accounts::codex_window_key(&minutes, which), used, w.resets()))
            })
            .collect()
    }

    /// Whether its subscription's used up.
    fn exhausted(&self) -> bool {
        self.codex()
            && (self.reached()
                || self.spend_control_reached == Some(true)
                || self.credits.as_ref().is_some_and(|c| c.spend_control_reached == Some(true))
                || baude_accounts::limits_exhausted(&self.limits(), "codex", None))
    }

    /// When its used-up windows reset (those full, else any): the latest.
    pub(crate) fn reset(&self) -> Option<f64> {
        let full: Vec<&RateWindow> = self
            .windows()
            .map(|(_, w)| w)
            .filter(|w| w.used_percent.as_ref().and_then(Number::as_f64).unwrap_or(0.0) >= 100.0)
            .collect();
        let pick: Vec<&RateWindow> = if full.is_empty() { self.windows().map(|(_, w)| w).collect() } else { full };
        pick.iter().filter_map(|w| w.resets()).reduce(f64::max)
    }
}

impl RateWindow {
    /// When it resets: an ISO time, or seconds or milliseconds since 1970.
    fn resets(&self) -> Option<f64> {
        let said = match self.resets_at.as_ref()? {
            ResetAt::Number(n) => Value::Number(n.clone()),
            ResetAt::Text(t) => Value::String(t.clone()),
        };
        baude_accounts::reset_time(&said)
    }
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
    #[serde(default)]
    request_id: Option<RpcId>,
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

/// A field that must be there, or an error naming it.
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
fn tool(item: &Item) -> Option<(String, ToolInput, ToolContent)> {
    match item.kind.as_ref()?.0.as_str() {
        "commandExecution" => {
            let desc = command_summary(&item.command);
            let input = ToolInput::Bash {
                command: Some(text_of(&item.command.command).to_owned()),
                cwd: item.cwd.as_ref().and_then(Loose::get).cloned(),
                description: (!desc.is_empty()).then_some(desc),
            };
            Some((
                "Bash".into(),
                input,
                ToolContent::Text(text_of(&item.aggregated_output).to_owned()),
            ))
        }
        "fileChange" => Some((
            "Codex file changes".into(),
            ToolInput::FileChanges {
                changes: item.changes(),
                reason: None,
            },
            ToolContent::Text(text_of(&item.status).to_owned()),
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
                ToolInput::Free(args),
                mcp_output(item),
            ))
        }
        _ => None,
    }
}

impl Item {
    /// Its file changes (none if it says none).
    fn changes(&self) -> Vec<FileChange> {
        self.changes
            .as_ref()
            .and_then(Loose::get)
            .cloned()
            .unwrap_or_default()
    }
}

fn dumps(v: &impl Serialize) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// What Codex's Sites app says of a Site its call deployed. The rest of its structured result isn't read: some of its
/// calls answer with credentials.
#[derive(Deserialize)]
struct DeployedSite {
    title: String,
    url: String,
}

/// Whether a call's one of Codex's Sites app.
fn of_sites(item: &Item) -> bool {
    let named = |s: &Option<Said>, is: fn(&str) -> bool| s.as_ref().is_some_and(|s| is(&s.0));
    named(&item.server, |s| s == "codex_apps") && named(&item.tool, |t| t.starts_with("sites."))
}

/// The title of the Site a Sites call says is up: only its structured result has it, its text is the address alone. Told
/// in the result's text, for a head to list the Site by (client-core's artifacts.rs, the phone's Chats.kt).
fn site_title(item: &Item, result: &McpResult) -> Option<String> {
    if !of_sites(item) {
        return None;
    }
    let site = DeployedSite::deserialize(result.structured_content.as_ref()?).ok()?;
    let title = site.title.split_whitespace().collect::<Vec<_>>().join(" ");
    (!site.url.is_empty() && !title.is_empty()).then_some(title)
}

/// An MCP tool call's result as its tool_result's content, as Claude Code's is: its text and pictures as blocks of
/// their own (a screenshot a picture, not its base64 in a JSON string); an error, its message.
fn mcp_output(item: &Item) -> ToolContent {
    match &item.error {
        Some(McpError::Text(t)) if !t.is_empty() => return ToolContent::Text(t.clone()),
        Some(McpError::Said { message: Some(m) }) => {
            return ToolContent::Text(match m.get().filter(|m| !m.is_empty()) {
                Some(m) => m.clone(),
                None => "{}".to_owned(),
            });
        }
        _ => {}
    }
    let result = item
        .result
        .as_ref()
        .and_then(Loose::get)
        .cloned()
        .unwrap_or_default();
    let mut blocks = vec![];
    for c in result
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
                blocks.push(ResultBlock::Text {
                    text: text.unwrap_or("").to_owned(),
                });
            }
            McpContent::Known(McpBlock::Image { data, mime_type }) => {
                let kind = mime_type
                    .as_ref()
                    .and_then(Loose::get)
                    .filter(|m| !m.is_empty());
                blocks.push(ResultBlock::Image {
                    source: ImageData {
                        kind: "base64",
                        media_type: kind.map_or("image/png", String::as_str).to_owned(),
                        data: data.clone(),
                    },
                });
            }
            McpContent::Other(c) if c.is_object() => {
                blocks.push(ResultBlock::Text { text: dumps(c) })
            }
            McpContent::Other(_) => {}
        }
    }
    if let Some(title) = site_title(item, &result) {
        blocks.push(ResultBlock::Text { text: format!("Site title: {title}") });
    }
    if !blocks.is_empty() {
        return ToolContent::Blocks(blocks);
    }
    ToolContent::Text(match result.structured_content.as_ref().filter(|_| !of_sites(item)) {
        Some(structured) => dumps(structured),
        None => "{}".to_owned(),
    })
}

// ---- the model catalog

#[derive(Deserialize)]
struct ServiceTier {
    id: String,
}

/// One of the models model/list gives.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ModelEntry {
    #[serde(default)]
    service_tiers: Option<Loose<Vec<Loose<ServiceTier>>>>,
    #[serde(default)]
    additional_speed_tiers: Option<Loose<Vec<Loose<String>>>>,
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
    #[serde(rename = "supportsFastMode", default, skip_serializing_if = "Option::is_none")]
    supports_fast_mode: Option<bool>,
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

impl Choice {
    /// As a host's Info lists it.
    pub(crate) fn listed(&self) -> baude_wire::types::ListedModel {
        baude_wire::types::ListedModel {
            value: self.value.clone(),
            display_name: Some(self.display_name.clone()),
            resolved_model: self.resolved_model.clone(),
            description: self.description.clone(),
            supports_effort: self.supports_effort,
            supported_effort_levels: self.supported_effort_levels.clone(),
            default_effort: self.default_effort.clone(),
            is_default: self.is_default,
            supports_fast_mode: self.supports_fast_mode,
        }
    }
}

fn default_choice() -> Choice {
    Choice {
        value: "codex/default".into(),
        resolved_model: None,
        display_name: "Codex (default model)".into(),
        description: None,
        supports_effort: None,
        supports_fast_mode: None,
        supported_effort_levels: None,
        default_effort: None,
        is_default: None,
    }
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
            // The current catalog calls Fast "priority". Older app servers
            // only advertise additionalSpeedTiers. Other tiers are not Fast.
            supports_fast_mode: entry.service_tiers.as_ref().and_then(Loose::get)
                .map(|tiers| tiers.iter().filter_map(Loose::get).any(|t| t.id == "priority"))
                .or_else(|| entry.additional_speed_tiers.as_ref().and_then(Loose::get)
                    .map(|tiers| tiers.iter().filter_map(Loose::get).any(|t| t == "fast"))),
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

/// No resolved listing yet means discovery is still pending. Preserve a
/// previously saved choice during cold starts, but never infer it from a name.
pub(crate) fn fast_support(catalog: &[Choice], model: &str) -> Option<bool> {
    if !catalog.iter().any(|c| c.resolved_model.is_some()) {
        return None;
    }
    Some(catalog.iter().any(|c| c.value == model && c.supports_fast_mode == Some(true)))
}

fn service_tier(fast: bool) -> Option<&'static str> {
    fast.then_some("priority")
}

/// The selected model's own effort default where a prior setting doesn't apply.
pub(crate) fn effort_of(catalog: &[Choice], value: &str, effort: Option<String>) -> Option<String> {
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

/// What a turn carried on under a new permission mode starts with: that the mode changed, what it lets the agent do
/// now, and to carry on (BaudeInternal#697).
fn remode_note(mode: &str) -> UserIn {
    let now = match self::mode(Some(mode)) {
        "bypassPermissions" => "Bypass Permissions: no sandbox, and nothing is asked first",
        "auto" => "Auto: in the workspace sandbox, with Codex's reviewer approving anything outside it",
        _ => "Manual: in the workspace sandbox, asking the person before anything outside it",
    };
    let text = format!(
        "(Baude: the person changed this chat's permissions to {now}. Carry on with what you were doing, and retry \
         anything the old permissions stopped.)"
    );
    serde_json::from_value(json!({"message": {"content": text}})).unwrap_or_default()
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
pub(crate) fn catalog(profile: Option<&str>) -> Vec<Choice> {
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
        let dir = server.dir.clone();
        let mut dirty = false;
        for session in server.sessions.values_mut() {
            if crate::sessions::program(session.meta.model.as_deref()) != "codex"
                || crate::accounts::profile(&session.meta) != profile
            {
                continue;
            }
            if session.meta.fast
                && fast_support(&found, session.meta.model.as_deref().unwrap_or_default()) == Some(false)
            {
                session.meta.fast = false;
                dirty = true;
                if let Err(e) = session.save(&dir) {
                    eprintln!("baude-server: saving Codex fast mode: {e}");
                }
            }
            if let Some(proc) = session.process.as_ref() {
                proc.send(json!({"type": "_codex_catalog", "catalog": found}));
            }
        }
        server.dirty |= dirty;
        server.info_dirty.set();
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

/// The environment a Codex run under an account has: its CODEX_HOME, nothing else that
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
    let head = serde_json::from_str(line).ok()?;
    Some(Incoming {
        head,
        line: line.to_owned(),
    })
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
                        if let Some(rid) = msg.id() {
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
                    if msg.id() != Some(RpcId::Num(id as i64)) {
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
    #[serde(default)]
    rate_limits: Option<Loose<RateLimits>>,
}

/// Codex's App Server asked for a plan's limits: it refreshes an expired login first. None for a sign-in with no
/// ChatGPT plan.
fn rate_limits_app_server(
    exe: &Path,
    profile: &str,
    timeout: Duration,
) -> Result<Option<RateLimits>, String> {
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
            .and_then(|r| match r {
                Loose::Is(r) => Some(r),
                Loose::Not(_) => None,
            })),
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
/// A ChatGPT plan's Codex quota.
pub(crate) fn read_limits(
    exe: Option<&Path>,
    profile: &str,
    timeout: Duration,
) -> Result<Option<RateLimits>, LimitsError> {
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
        Err(UsageError::Status(401)) if exe.is_some() => app(exe.unwrap()),
        Err(UsageError::Status(code)) => Err(LimitsError::Failed(format!(
            "Codex usage request failed ({code})"
        ))),
        Err(UsageError::Other(e)) => Err(LimitsError::Failed(format!(
            "Codex usage request failed: {e}"
        ))),
        Err(UsageError::Invalid) => Err(LimitsError::Failed(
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

enum UsageError {
    Status(u16),
    Other(String),
    Invalid,
}

fn fetch_usage(tokens: &Bearer, timeout: Duration) -> Result<Option<RateLimits>, UsageError> {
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
    let req = req.body(()).map_err(|e| UsageError::Other(e.to_string()))?;
    let mut resp = agent.run(req).map_err(|e| {
        UsageError::Other(format!("<urlopen error {}>", crate::providers::reason(&e)))
    })?;
    if resp.status().as_u16() >= 400 {
        return Err(UsageError::Status(resp.status().as_u16()));
    }
    let body = resp
        .body_mut()
        .with_config()
        .limit(16 << 20)
        .read_to_vec()
        .map_err(|e| UsageError::Other(e.to_string()))?;
    usage_snapshot(&body)
}

/// The usage endpoint's answer.
#[derive(Default, Deserialize)]
struct UsageBody {
    // (two names for the one thing: whichever says something)
    #[serde(default)]
    rate_limit: Option<Loose<UsageLimit>>,
    #[serde(default)]
    rate_limits: Option<Loose<UsageLimit>>,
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

/// The usage endpoint's answer as a rate-limits snapshot (the App Server's shape), or None for none.
fn usage_snapshot(body: &[u8]) -> Result<Option<RateLimits>, UsageError> {
    if !String::from_utf8_lossy(body).trim_start().starts_with('{') {
        return match serde_json::from_slice::<IgnoredAny>(body) {
            Ok(_) => Err(UsageError::Invalid),
            Err(e) => Err(UsageError::Other(e.to_string())),
        };
    }
    let body: UsageBody =
        serde_json::from_slice(body).map_err(|e| UsageError::Other(e.to_string()))?;
    let says = |l: &UsageLimit| {
        l.primary_window.is_some() || l.secondary_window.is_some() || l.limit_reached.is_some()
    };
    let mut limit = UsageLimit::default();
    for l in [body.rate_limit, body.rate_limits].into_iter().flatten() {
        match l {
            Loose::Is(l) if says(&l) => {
                limit = l;
                break;
            }
            Loose::Is(_) => {}
            // (one that's there but not an object)
            Loose::Not(_) => return Err(UsageError::Invalid),
        }
    }
    let window = |w: &Option<Loose<UsageWindow>>| {
        w.as_ref().and_then(Loose::get).map(|w| RateWindow {
            used_percent: w.used_percent.as_ref().and_then(Loose::get).cloned(),
            window_duration_mins: w
                .limit_window_seconds
                .as_ref()
                .and_then(Loose::get)
                .map(|s| s.div_euclid(60)),
            resets_at: w
                .reset_at
                .as_ref()
                .and_then(Loose::get)
                .cloned()
                .map(ResetAt::Number),
        })
    };
    let snapshot = RateLimits {
        primary: window(&limit.primary_window),
        secondary: window(&limit.secondary_window),
        rate_limit_reached_type: limit
            .limit_reached
            .is_some_and(|r| r.0)
            .then(|| "quota".to_owned()),
        ..Default::default()
    };
    Ok((snapshot != RateLimits::default()).then_some(snapshot))
}

// ---- a chat's Codex thread (CodexProc)

/// One of a thread's MCP servers, as its config has it: agent_tools's entry, each tool run without asking (or, for
/// the mesh's that run code here, asked about), its longest wait.
#[derive(Clone, Debug, Serialize)]
struct ServerConfig {
    #[serde(flatten)]
    entry: McpServerSpec,
    default_tools_approval_mode: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    tool_timeout_sec: Option<Number>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tools: Option<BTreeMap<String, ToolApproval>>,
}

/// One of agent_tools's MCP servers: how it's run (a command, its args and env) or reached (a URL).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub(crate) struct McpServerSpec {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<BTreeMap<String, String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct ToolApproval {
    approval_mode: &'static str,
}

/// A thread's MCP servers, by name.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct McpServers(BTreeMap<String, ServerConfig>);

/// agent_tools's servers as a Codex thread's mcp_servers config: each tool run without
/// asking, as claude's --allowedTools has them, but for the mesh's that run code here (ASKED), asked about as a command
/// is but in full access; chat's and the mesh's given as long as their longest wait. None for none.
pub(crate) fn servers(
    servers: &BTreeMap<String, McpServerSpec>,
    mode: &str,
    asked: &[&str],
) -> Option<McpServers> {
    if servers.is_empty() {
        return None;
    }
    let mut out = BTreeMap::new();
    for (name, entry) in servers {
        let mut config = ServerConfig {
            entry: entry.clone(),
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

/// What a chat's Codex thread starts with.
pub(crate) struct Start {
    pub cwd: String,
    pub model: String,
    pub resume: Option<String>,
    pub effort: Option<String>,
    pub fast: bool,
    pub ephemeral: bool,
    /// It only reads, whatever its mode: an app's Meta.
    pub reads: bool,
    /// It's contained by its policy: its sandbox stays on whatever mode it's put in, and nothing's asked outside it.
    pub forced: bool,
    /// Its account's catalog (catalog()'s).
    pub catalog: Vec<Choice>,
    pub mode: String,
    pub recover_empty: bool,
    pub profile: String,
    pub servers: Option<McpServers>,
    pub instructions: Option<String>,
    pub writable: Vec<String>,
}

enum Pending {
    Inject,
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
    /// An app's Meta: what it asks to do beyond reading is declined, never put to the user.
    reads: bool,
    /// Contained by its policy: its sandbox isn't left, whatever its mode or anybody allows.
    forced: bool,
    mode: String,
    writable: Vec<String>,
    effort: Option<String>,
    fast: bool,
    recover_empty: bool,
    params: ThreadParams,
    ids: u64,
    pending: HashMap<u64, Pending>,
    asks: HashMap<String, (RpcId, Approval)>, // (its request's id, as text → (that id, what it asked))
    inputs: VecDeque<UserIn>,
    voice_history: Vec<VoiceItem>,
    context_usage: Option<ContextUsage>,
    last_text: String,
    streams: HashMap<String, u64>,
    patches: HashMap<String, Vec<FileChange>>,
    held: HashMap<String, String>,
    tools: HashSet<String>,
    steers: Vec<UserIn>,
    indices: u64,
    thread: Option<String>,
    turn: Option<String>,
    starting: bool,
    interrupting: bool,
    /// The permission mode changed while a turn went on: that turn's interrupted, and the work carried on at once as a
    /// turn of the new mode's (Codex takes a sandbox and approval policy only as a turn starts, and what's sent while
    /// one goes on is steered into it: BaudeInternal#697).
    remode: bool,
    /// Stop pressed for the turn going on: a mode picked before it's over doesn't carry it on.
    stopped: bool,
    limits: Option<RateLimits>,
    limits_at: f64,
    turn_at: f64,
    used_from: Option<Tokens>,
    used: Option<Tokens>,
    said: HashMap<String, &'static str>,
    continuing: bool,
    broken: bool,
    limit_exe: fn() -> Option<PathBuf>, // Resolve on demand. A recorded conversation supplies its own lookup.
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
    let read_only = start.ephemeral || start.reads;
    let mode = if read_only {
        "default".to_owned()
    } else {
        mode(Some(&start.mode)).to_owned()
    };
    let catalog = start.catalog;
    let effort = effort_of(&catalog, &start.model, start.effort.clone());
    let config = ThreadConfig {
        mcp_servers: start.servers.clone().filter(|s| !s.0.is_empty()),
        sandbox_workspace_write: writable_config(&mode, &start.writable, read_only),
    };
    let mut instructions = start.instructions.clone().unwrap_or_default();
    if let Some(servers) = &config.mcp_servers
        && let Some(server) = ["voice", "frames", "app"].into_iter().find(|name| servers.0.contains_key(*name))
    {
        if !instructions.is_empty() { instructions.push_str("\n\n"); }
        instructions.push_str(&format!(
            "When the user asks to transfer or end a Baude voice call, use the voice tool on the {server} MCP server. Use action meta to open Meta Shell, list to find bots, switch to transfer to one, or end to hang up. Only report success after the tool confirms it."
        ));
    }
    let fast = start.fast && fast_support(&catalog, &start.model) != Some(false);
    let params = ThreadParams {
        service_tier: service_tier(fast),
        cwd: start.cwd.clone(),
        permissions: permission_params(&mode, false, read_only, &[]).kept(start.forced),
        model: (start.model != "codex/default")
            .then(|| start.model.trim_start_matches("codex/").to_owned()),
        thread_id: start.resume.clone(),
        exclude_turns: start.resume.is_some().then_some(true),
        ephemeral: (start.resume.is_none() && start.ephemeral).then_some(true),
        config: (config.mcp_servers.is_some() || config.sandbox_workspace_write.is_some())
            .then_some(config),
        developer_instructions: (!instructions.is_empty()).then_some(instructions),
    };
    CodexWire {
        profile: start.profile,
        model: start.model,
        catalog,
        read_only,
        reads: start.reads,
        forced: start.forced,
        mode,
        writable: start.writable,
        effort,
        fast,
        recover_empty: start.recover_empty,
        params,
        ids: 0,
        pending: HashMap::new(),
        asks: HashMap::new(),
        inputs: VecDeque::new(),
        voice_history: Vec::new(),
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
        remode: false,
        stopped: false,
        limits: None,
        limits_at: 0.0,
        turn_at: 0.0,
        used_from: None,
        used: None,
        said: HashMap::new(),
        continuing: false,
        broken: false,
        limit_exe: exe,
        completing: None,
        reset: None,
    }
}

impl CodexWire {
    fn rpc(&mut self, io: &mut Io, method: &'static str, params: impl Serialize, then: Pending) {
        self.ids += 1;
        self.pending.insert(self.ids, then);
        write(
            io,
            Request {
                id: self.ids,
                method,
                params,
            },
        );
    }

    fn reply(&self, io: &mut Io, rid: Option<RpcId>, answer: Result<Answer, &str>) {
        let response = match answer {
            Ok(response) => ControlResponse::Success {
                request_id: rid,
                response,
            },
            Err(error) => ControlResponse::Error {
                request_id: rid,
                error: error.to_owned(),
            },
        };
        crate::agentmsg::out::emit(io, Out::ControlResponse { response });
    }

    fn reject(&self, io: &mut Io, rid: RpcId, message: &str) {
        let error = RpcErrorOut {
            code: -32601,
            message: message.to_owned(),
        };
        write(io, Refusal { id: rid, error });
    }

    fn result(&mut self, io: &mut Io, error: Option<&str>, interrupted: bool, duration: Number) {
        let usage = turn_usage(self.used_from.take(), self.used.take());
        let subtype = if interrupted {
            "error_during_execution"
        } else if error.is_some() {
            "error"
        } else {
            "success"
        };
        crate::agentmsg::out::emit(
            io,
            Out::Result(TurnResult {
                subtype,
                result: error.map_or(self.last_text.clone(), str::to_owned),
                is_error: error.is_some(),
                duration_ms: duration,
                num_turns: 1,
                total_cost_usd: None,
                usage,
            }),
        );
    }

    /// It can't go on: its start refused, the turn ended with why, and it's stopped.
    fn fail(&mut self, io: &mut Io, error: &str) {
        crate::agentmsg::out::emit(io, Out::Stopping {});
        self.reply(io, Some(RpcId::Text(INIT_RID.into())), Err(error));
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
        crate::agentmsg::out::emit(io, Out::Stderr { subtype: None, text });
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
        let mut params = self.params.clone();
        params.service_tier = service_tier(self.fast);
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
        crate::agentmsg::out::emit(
            io,
            Out::System(System::Init {
                session_id: Some(thread),
                cwd: None,
                model,
                tools: None,
                permission_mode: None,
            }),
        );
        let applied = Applied {
            fast_mode: self.choice(&self.model).and_then(|c| c.supports_fast_mode).map(|_| self.fast),
            model: Some(self.model.clone()),
            effort: self.effort.clone(),
        };
        let answer = Answer::Initialize {
            current_permission_mode: self.mode.clone(),
            commands: [],
            applied: Some(applied),
            models: None,
        };
        self.reply(io, Some(RpcId::Text(INIT_RID.into())), Ok(answer));
        self.advance(io);
        Ok(())
    }

    fn event(&mut self, io: &mut Io, method: &str, msg: &Incoming) -> Result<(), String> {
        let of: ThreadOf = msg.params();
        let rid = msg.id();
        if let Some(thread) = &of.thread_id
            && !thread
                .get()
                .is_some_and(|t| Some(t.as_str()) == self.thread.as_deref())
        {
            if let Some(rid) = rid {
                self.reject(io, rid, "Request is for a different Codex thread");
            }
            return Ok(());
        }
        if let Some(rid) = rid {
            self.approval(io, method, rid, msg.params());
            return Ok(());
        }
        match method {
            "turn/started" => {
                let turn = need(msg.params::<TurnEvent>().turn, "turn")?;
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
                if !self.remode {
                    self.steers.clear();
                } // (interrupted for a new mode: what was sent meanwhile runs after it, as finish has it)
                let session_id = self.thread.clone();
                crate::agentmsg::out::emit(io, Out::System(System::CodexTurnStarted { session_id }));
            }
            "turn/completed" => {
                let turn = need(msg.params::<TurnEvent>().turn, "turn")?;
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
                if let Some(Loose::Is(snapshot)) = msg.params::<LimitsEvent>().rate_limits {
                    if snapshot.codex() {
                        self.limits = Some(snapshot.clone());
                        self.limits_at = now();
                    }
                    if snapshot.exhausted() {
                        // (its subscription used up: the host disables it, and stops its chats: accounts.rs)
                        let (reset, profile) = (snapshot.reset(), self.profile.clone());
                        crate::agentmsg::out::emit(io, Out::CodexExhausted { reset, profile });
                    }
                }
            }
            "thread/tokenUsage/updated" => {
                let usage = msg.params::<TokenUsageEvent>().token_usage;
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
                    let max = usage
                        .and_then(|u| u.model_context_window.as_ref())
                        .and_then(Loose::get)
                        .cloned();
                    let usage = ContextUsage {
                        total_tokens: Some(Some(*used)),
                        max_tokens: Some(max),
                        show_without_limit: Some(true),
                        ..Default::default()
                    };
                    self.context_usage = Some(usage.clone());
                    crate::agentmsg::out::emit(io, Out::System(System::CodexContext { usage }));
                }
            }
            "item/agentMessage/delta" => {
                let delta: DeltaEvent = msg.params();
                let item = need(delta.item_id, "itemId")?.0;
                let delta = need(delta.delta, "delta")?;
                let delta = delta.get().ok_or("can only concatenate str")?;
                self.delta(io, &item, delta, false);
            }
            "item/started" | "item/completed" => {
                let item = need(msg.params::<ItemEvent>().item, "item")?;
                self.item(io, &item, method == "item/completed")?;
            }
            "serverRequest/resolved" => {
                if let Some(rid) = msg.params::<Resolved>().request_id {
                    self.asks.remove(&rid.key());
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A job reading the plan's limits, where a failed turn's error says a usage limit stopped it and none's been read
    /// since it began (stopped_by_limit's fetch); else the reset's worked out now and None.
    // (a job answers as JSON: agent.rs's Io)
    /// (Claude Code's stream-json as the host sends it: any JSON, the agent's own protocol)
    fn stopped_by_limit(&mut self, turn: &Turn) -> Option<Box<dyn FnOnce() -> Value + Send>> {
        let info = turn
            .error
            .as_ref()
            .and_then(Loose::get)
            .and_then(|e| e.codex_error_info.as_ref());
        let said_limit = info.is_some_and(ErrorInfo::usage_limit);
        let fresh = self
            .limits
            .clone()
            .filter(|_| self.limits_at >= self.turn_at);
        if fresh.is_none()
            && said_limit
            && let Some(exe) = (self.limit_exe)()
        {
            let profile = self.profile.clone();
            // (a job's answer: JSON, as agent.rs's Io hands it back to back())
            return Some(Box::new(move || {
                let fresh = read_limits(Some(&exe), &profile, Duration::from_secs(10))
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
            crate::agentmsg::out::emit(io, Out::LimitReset { reset });
        }
        self.turn = None;
        self.interrupting = false;
        self.streams.clear();
        self.held.clear();
        self.tools.clear();
        self.patches.clear();
        self.asks.clear();
        let remode = std::mem::take(&mut self.remode);
        self.stopped = false;
        if remode && interrupted {
            // (interrupted for a new mode: no end said, as the work goes on at once as a turn of the new mode's, told
            // why; what was steered into the old one follows it)
            self.inputs.push_front(remode_note(&self.mode));
        } else {
            self.result(io, error, interrupted, duration);
        }
        self.last_text.clear();
        self.starting = false;
        let steers = std::mem::take(&mut self.steers);
        let at = usize::from(remode && interrupted);
        for (i, steer) in steers.into_iter().enumerate() {
            self.inputs.insert(at + i, steer); // (sent as a turn that never started was: turns of their own)
        }
        self.advance(io);
    }

    fn advance(&mut self, io: &mut Io) {
        loop {
            if self.thread.is_none() || self.turn.is_some() || self.starting
                || self.pending.values().any(|p| matches!(p, Pending::Inject))
            {
                return;
            }
            if !self.voice_history.is_empty() {
                let items = std::mem::take(&mut self.voice_history);
                self.rpc(io, "thread/inject_items", json!({"threadId":self.thread, "items":items}), Pending::Inject);
                return;
            }
            if self.inputs.is_empty() { return; }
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
            let thread = self.thread.clone();
            let params = TurnParams {
                // Stable app-server API: apply a changed setting on the next
                // turn without interrupting or restarting work already billed.
                service_tier: service_tier(self.fast),
                thread_id: thread.as_deref(),
                input,
                client_user_message_id: msg.uuid(),
                model,
                effort: self.effort.clone().filter(|e| !e.is_empty()),
                permissions: permission_params(&self.mode, true, self.read_only, &self.writable).kept(self.forced),
            };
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
        let (thread, turn) = (self.thread.clone(), self.turn.clone());
        let params = SteerParams {
            thread_id: thread.as_deref(),
            expected_turn_id: turn.as_deref(),
            input,
            client_user_message_id: msg.uuid(),
        };
        self.rpc(io, "turn/steer", params, Pending::Steer(msg));
    }

    fn refused(&mut self, io: &mut Io, msg: UserIn) {
        self.inputs.push_back(msg);
        self.advance(io);
    }

    fn interrupt(&mut self, io: &mut Io) {
        self.interrupting = self.turn.is_none() && (self.starting || !self.inputs.is_empty());
        if let Some(turn) = self.turn.clone() {
            let thread = self.thread.clone();
            let params = InterruptParams {
                thread_id: thread.as_deref(),
                turn_id: &turn,
            };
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
            } else if let Some(at) = citation_begun(&text[start..]) {
                // (a citation not yet closed: held till it is, so it's never seen half drawn)
                let at = start + at;
                self.held.insert(item_id.to_owned(), text[at..].to_owned());
                text.truncate(at);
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
            let message = MessageHead { id: item_id.to_owned(), ..Default::default() };
            crate::agentmsg::out::emit(
                io,
                Out::StreamEvent {
                    event: StreamEvent::MessageStart { message },
                },
            );
            let event = StreamEvent::ContentBlockStart {
                index,
                content_block: Block::Text { text: String::new() },
            };
            crate::agentmsg::out::emit(io, Out::StreamEvent { event });
        }
        let event = StreamEvent::ContentBlockDelta {
            index: self.streams[item_id],
            delta: Delta::TextDelta { text },
        };
        crate::agentmsg::out::emit(io, Out::StreamEvent { event });
    }

    fn assistant(&self, io: &mut Io, item_id: &str, block: Block) {
        let message = AssistantMessage::of(item_id, None, vec![block]);
        crate::agentmsg::out::emit(
            io,
            Out::Assistant {
                parent_tool_use_id: None,
                message,
            },
        );
    }

    fn tool_use(&self, io: &mut Io, item_id: &str, name: &str, input: ToolInput) {
        self.assistant(
            io,
            item_id,
            Block::ToolUse {
                id: Some(item_id.to_owned()),
                name: name.to_owned(),
                input,
            },
        );
    }

    fn tool_result(&self, io: &mut Io, item_id: &str, content: ToolContent, is_error: bool) {
        let message = ToolResults::one(item_id, content, is_error);
        crate::agentmsg::out::emit(
            io,
            Out::User {
                parent_tool_use_id: None,
                message,
            },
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
                self.assistant(io, &item_id, Block::Text { text });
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
                    Block::Thinking {
                        thinking: summary.join("\n"),
                        signature: None,
                    },
                );
            }
            "contextCompaction" => {
                // (its conversation compacted: marked in the chat as Claude Code's is, #324)
                if !completed {
                    let status = System::Status {
                        status: Some("compacting".into()),
                        compact_result: None,
                        permission_mode: None,
                    };
                    crate::agentmsg::out::emit(io, Out::System(status));
                } else {
                    let status = System::Status {
                        status: None,
                        compact_result: Some("success"),
                        permission_mode: None,
                    };
                    crate::agentmsg::out::emit(io, Out::System(status));
                    let compact_metadata = CompactMetadata { trigger: "auto" };
                    crate::agentmsg::out::emit(
                        io,
                        Out::System(System::CompactBoundary { compact_metadata: Some(compact_metadata) }),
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
                    self.tool_use(
                        io,
                        &item_id,
                        "WebSearch",
                        ToolInput::WebSearch {
                            query: query.to_owned(),
                        },
                    );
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
                self.tool_result(io, &item_id, ToolContent::Text(found.join("\n")), false);
            }
            _ => {
                if let Some((name, inp, output)) = tool(item) {
                    if kind == "fileChange" && !completed {
                        need(item.changes.as_ref(), "changes")?;
                        self.patches.insert(item_id.clone(), item.changes());
                    }
                    if completed {
                        self.patches.remove(&item_id);
                    }
                    if self.tools.insert(item_id.clone()) {
                        self.tool_use(io, &item_id, &name, inp);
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
        self.tool_use(
            io,
            item_id,
            "Read",
            ToolInput::Read {
                file_path: path.to_owned(),
            },
        );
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
                let source = ImageData {
                    kind: "base64",
                    media_type: image_type(path).to_owned(),
                    data: base64::engine::general_purpose::STANDARD.encode(data),
                };
                (
                    ToolContent::Blocks(vec![ResultBlock::Image { source }]),
                    false,
                )
            }
            Err(e) => (
                ToolContent::Text(crate::state::os_text(&e, Some(Path::new(path)))),
                true,
            ),
        };
        self.tool_result(io, item_id, content, error);
    }

    fn approval(&mut self, io: &mut Io, method: &str, rid: RpcId, params: Approval) {
        let elicited = params.meta.clone().flatten().and_then(|m| match m {
            Loose::Is(m) => Some(m),
            Loose::Not(_) => None,
        });
        let item_id = params.item_id.as_ref().and_then(Loose::get).cloned();
        let command = text_of(&params.command.command);
        let (name, inp) = if method == "item/commandExecution/requestApproval"
            && let Some(network) = params
                .network_approval_context
                .clone()
                .filter(crate::state::truthy)
        {
            ("Codex network access".to_owned(), ToolInput::Free(network))
        } else if method == "item/commandExecution/requestApproval"
            && !command.is_empty()
            && !params.additional_permissions.is_some_and(|p| p.0)
        {
            let input = ToolInput::Bash {
                command: Some(command.to_owned()),
                cwd: params.cwd.as_ref().and_then(Loose::get).cloned(),
                description: Some(command_summary(&params.command)),
            };
            ("Bash".to_owned(), input)
        } else if method == "item/fileChange/requestApproval"
            && !params.grant_root.is_some_and(|g| g.0)
            && let Some(changes) = item_id.as_ref().and_then(|i| self.patches.get(i))
        {
            let reason = Some(text_of(&params.command.reason).to_owned());
            (
                "Codex file changes".to_owned(),
                ToolInput::FileChanges {
                    changes: changes.clone(),
                    reason,
                },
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
            (format!("mcp__{server}__{tool}"), ToolInput::Free(inp))
        } else {
            return self.reject(io, rid, &format!("Unsupported Codex request: {method}"));
        };
        let tool_use_id = if name == "Bash" { item_id } else { None };
        let accepts = params.meta.is_some()
            || params.available_decisions.as_ref().and_then(Loose::get).is_none_or(|a| {
                a.is_empty() || a.iter().any(|d| d.get().is_some_and(|d| d == "accept"))
            });
        let mcp = params.meta.is_some();
        self.asks.insert(rid.key(), (rid.clone(), params));
        if (self.reads || self.forced) && !mcp {
            // (allowed, it would run outside its sandbox)
            return self.decide(io, Some(&rid), false);
        }
        if self.mode == "bypassPermissions" && !self.read_only && accepts {
            // (Bypass Permissions asks nothing: what Codex still asks, with a thread's approvals as they were before
            // the mode changed (its MCP tools'), or a turn started before it did, allowed at once: BaudeInternal#697)
            return self.decide(io, Some(&rid), true);
        }
        let request = CanUseTool {
            subtype: "can_use_tool",
            tool_name: name,
            input: inp,
            tool_use_id,
        };
        crate::agentmsg::out::emit(
            io,
            Out::ControlRequest {
                request_id: Some(rid),
                request,
            },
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

    fn decide(&mut self, io: &mut Io, rid: Option<&RpcId>, allow: bool) {
        let Some((rid, params)) = rid.and_then(|r| self.asks.remove(&r.key())) else {
            return;
        };
        let mut decision = if allow { "accept" } else { "decline" };
        if params.meta.is_some() {
            // (an MCP tool's: an elicitation's answer)
            return write(
                io,
                Answered {
                    id: rid,
                    result: Elicited {
                        action: decision,
                        content: None,
                    },
                },
            );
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
        write(
            io,
            Answered {
                id: rid,
                result: Decision { decision },
            },
        );
    }

    fn request(&mut self, io: &mut Io, rid: Option<RpcId>, request: HeadRequest) {
        let subtype = request.subtype.as_ref().map(|s| s.0.as_str());
        let applied = || Applied {
            fast_mode: self.choice(&self.model).and_then(|c| c.supports_fast_mode).map(|_| self.fast),
            model: Some(self.model.clone()),
            effort: self.effort.clone(),
        };
        match subtype {
            Some("get_context_usage") => {
                // (as the host answers it for a Codex chat: what it last said, else that it has no limit to show)
                let usage = self.context_usage.clone().unwrap_or(ContextUsage {
                    show_without_limit: Some(true),
                    ..Default::default()
                });
                self.reply(io, rid, Ok(Answer::Usage(usage)))
            }
            Some("get_settings") => {
                self.reply(io, rid, Ok(Answer::Settings { applied: applied() }))
            }
            Some("interrupt") => {
                self.remode = false; // (stopped: not carried on)
                self.stopped = self.turn.is_some() || self.starting;
                self.interrupt(io);
                self.reply(io, rid, Ok(Answer::Empty {}));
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
                self.fast &= fast_support(&self.catalog, &self.model) != Some(false);
                self.effort = effort_of(&self.catalog, &self.model, self.effort.clone());
                self.reply(io, rid, Ok(Answer::Empty {}));
            }
            Some("set_permission_mode")
                if request
                    .mode
                    .as_ref()
                    .and_then(Loose::get)
                    .is_some_and(|m| MODES.contains(&m.as_str())) =>
            {
                let mode = text_of(&request.mode).to_owned();
                let mode = within(mode, self.forced);
                let changed = mode != self.mode;
                self.mode = mode;
                self.reply(io, rid, Ok(Answer::Empty {}));
                // (a turn going on keeps the sandbox and approvals it started with: it's carried on under the new
                // ones now, not when it's done: BaudeInternal#697)
                if changed && !self.read_only && !self.stopped && (self.turn.is_some() || self.starting) {
                    self.interrupt(io);
                    self.remode = true;
                }
            }
            Some("apply_flag_settings") => {
                let settings = request.settings.as_ref().and_then(Loose::get);
                if let Some(settings) = settings {
                    if let Some(fast) = settings.fast_mode {
                        self.fast = fast == Some(true) && fast_support(&self.catalog, &self.model) != Some(false);
                    }
                    if let Some(effort) = &settings.effort_level {
                        let level = effort.as_ref().and_then(Loose::get).cloned();
                        self.effort = effort_of(&self.catalog, &self.model, level);
                    }
                }
                self.reply(io, rid, Ok(Answer::Empty {}));
            }
            _ => {
                let error = format!(
                    "Codex backend does not support {}",
                    subtype.unwrap_or("null")
                );
                self.reply(io, rid, Err(&error))
            }
        }
    }

    fn answered(&mut self, io: &mut Io, msg: &Incoming) -> Result<(), String> {
        let rid = match msg.id() {
            Some(RpcId::Num(n)) => u64::try_from(n).ok(),
            _ => None,
        };
        let Some(then) = rid.and_then(|r| self.pending.remove(&r)) else {
            return Ok(());
        };
        if let Some((_, message)) = msg.error() {
            match then {
                Pending::Inject => {
                    crate::agentmsg::out::emit(io, Out::Stderr { subtype: None, text: format!("Could not add voice context to Codex: {message}") });
                    self.advance(io);
                }
                Pending::Initialize => self.fail(io, &message),
                Pending::TurnStart => self.finish(io, Some(&message), 0.into(), false),
                Pending::Open { resume } => {
                    if resume
                        && self.recover_empty
                        && message.to_lowercase().contains("no rollout found")
                    {
                        self.params.thread_id = None;
                        self.params.exclude_turns = None;
                        crate::agentmsg::out::emit(io, Out::System(System::CodexDiscardEmptyThread {}));
                        let mut params = self.params.clone();
                        params.service_tier = service_tier(self.fast);
                        self.rpc(io, "thread/start", params, Pending::Open { resume: false });
                    } else {
                        self.fail(io, &message);
                    }
                }
                Pending::Steer(msg) => self.refused(io, msg),
                Pending::Interrupt => crate::agentmsg::out::emit(io, Out::Stderr { subtype: None, text: message }),
            }
            return Ok(());
        }
        match then {
            Pending::Initialize => {
                write(
                    io,
                    Notification {
                        method: "initialized",
                    },
                );
                self.open(io);
            }
            Pending::Inject => self.advance(io),
            Pending::Open { .. } => self.opened(io, msg.result())?,
            _ => {}
        }
        Ok(())
    }
}

/// A limits job's answer (stopped_by_limit's): the snapshot it read, if it read one.
#[derive(Default, Serialize, Deserialize)]
struct Back {
    #[serde(default)]
    fresh: Option<RateLimits>,
}

/// When the usage limit that stopped a failed turn resets, where one did: its error says so (said_limit), or the
/// snapshot of its rate limits read since the turn began (fresh) says one's reached.
fn reset_of(said_limit: bool, fresh: Option<&RateLimits>) -> Option<f64> {
    if !said_limit && !fresh.is_some_and(RateLimits::reached) {
        return None;
    }
    fresh.and_then(RateLimits::reset)
}

/// A picture's type by its name; else PNG.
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

// (Wire's input and back are agent.rs's: they hand a head's message, and a job's answer, as JSON)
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
        let done = match msg.method() {
            Some(method) => {
                let method = method.to_owned();
                self.event(io, &method, &msg)
            }
            None => self.answered(io, &msg),
        };
        if let Err(e) = done {
            self.fail(io, &format!("Invalid Codex response: {e}"));
            self.broken = true; // (its stdin closed, its end waited for)
            io.close = true;
        }
    }

    fn err(&mut self, line: &str, io: &mut Io) {
        self.notice(line, io);
    }

    /// (Claude Code's stream-json as the host sends it: any JSON, the agent's own protocol)
    fn input(&mut self, msg: Value, io: &mut Io) {
        if msg["type"] == "realtime_message" {
            let HeadSaid { role, text, .. } = HeadSaid::of(&msg);
            let kind = if role.as_deref() == Some("assistant") { "output_text" } else { "input_text" };
            self.voice_history.push(VoiceItem { kind: "message", role, content: [VoiceText { kind, text }] });
            self.advance(io);
            return;
        }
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
                self.decide(io, response.request_id.as_ref(), allow);
            }
            HeadIn::ControlRequest {
                request_id,
                request,
            } => self.request(io, request_id, request),
            HeadIn::Catalog { catalog } => {
                self.catalog = catalog;
                self.fast &= fast_support(&self.catalog, &self.model) != Some(false);
                self.effort = effort_of(&self.catalog, &self.model, self.effort.clone());
            }
            HeadIn::Other => {}
        }
    }

    /// (Claude Code's stream-json as the host sends it: any JSON, the agent's own protocol)
    fn back(&mut self, back: Value, io: &mut Io) {
        let Some(turn) = self.completing.take() else {
            return;
        };
        let back: Back = serde_json::from_value(back).unwrap_or_default();
        self.reset = reset_of(true, back.fresh.as_ref());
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
        .map(|s| s.0.clone())
        .unwrap_or_default();
    let message = turn
        .error
        .as_ref()
        .and_then(Loose::get)
        .and_then(|e| e.message.as_ref())
        .map(|m| m.0.clone())
        .filter(|m| !m.is_empty());
    let error = if let Some(message) = message {
        Some(message)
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

    /// A catalog as JSON lists it, as its choices.
    fn catalog_of(catalog: &[Value]) -> Vec<Choice> {
        catalog.iter().filter_map(|c| serde_json::from_value(c.clone()).ok()).collect()
    }

    /// model/list's entries as the catalog has them, as models() hands it out.
    fn listed(entries: &[Value]) -> Vec<Value> {
        let entries: Vec<ModelEntry> = entries
            .iter()
            .map(|e| serde_json::from_value(e.clone()).unwrap())
            .collect();
        choices(&entries).iter().map(|c| json!(c)).collect()
    }

    // (each expected value was recorded from an earlier version, for the same input)
    #[test]
    fn restricted_denial_declines_the_codex_request() {
        let mut adapter = wire(start("codex/default", None));
        let mut io = Io::default();
        let params = serde_json::from_value(json!({"command":"ls", "itemId":"c1"})).unwrap();
        adapter.approval(&mut io, "item/commandExecution/requestApproval", RpcId::Num(51), params);
        assert_eq!(io.emit.last().unwrap()["request_id"], 51);
        adapter.input(crate::sessions::member_denial(&json!(51)), &mut io);
        assert!(!serde_json::to_string(&io.write).unwrap().contains("member supplied text"));
        assert_eq!(io.write, vec![json!({"id":51,"result":{"decision":"decline"}})]);
        assert!(adapter.asks.is_empty());
    }

    #[test]
    fn settings_controls_at_the_agent_boundary() {
        let mut adapter = wire(start("codex/default", None));
        for kind in ["apply_flag_settings", "mcp_set_servers", "update_environment_variables"] {
            let mut io = Io::default();
            let request = json!({"type":"control_request","request_id":"settings","request":{
                "subtype":kind,"settings":{"effortLevel":"low"}}});
            adapter.input(request, &mut io);
            let result = if kind == "apply_flag_settings" { "success" } else { "error" };
            assert_eq!(io.emit[0]["response"]["subtype"], result, "{kind}: {:?}", io.emit);
            assert!(io.write.is_empty());
            assert_eq!(adapter.effort.as_deref(), Some("low"));
        }
    }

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
        assert_eq!(
            directives("Wrote :codex-file-citation{path=\"/p/out/a.pdf\" purpose=\"output\"} and :codex-file-citation{purpose=\"x\"}."),
            "Wrote `/p/out/a.pdf` and ."
        );
        assert_eq!(citation_begun("see :codex-file-cit"), Some(4));
        assert_eq!(citation_begun("see :codex-file-citation{path=\"/a"), Some(4));
        assert_eq!(citation_begun("see :codex-file-citation{path=\"/a\"} ok"), None);
        assert_eq!(citation_begun("a: b"), None);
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
        // Conversation a supplies a recorded limits reply. Queue that job even on a host without
        // Codex. The recorder counts and drops jobs without ever running the executable.
        w.limit_exe = || Some("codex".into());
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
            fast: false,
            ephemeral: false,
            reads: false,
            forced: false,
            catalog: catalog_of(&listed(&[
                json!({"id": "gpt-5.5", "displayName": "GPT-5.5", "isDefault": true, "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "medium"}]}),
                json!({"model": "o3", "displayName": "o3", "description": "old"}),
            ])),
            mode: "default".into(),
            recover_empty: true,
            profile: "p".into(),
            servers: servers(
                &serde_json::from_value(json!({"mesh": {"command": "m", "args": []}, "chat": {"url": "u"}})).unwrap(),
                "default",
                &["run"],
            ),
            instructions: Some("be brief".into()),
            writable: vec!["/mem".into()],
        }
    }

    #[test]
    fn fast_catalog_prefers_service_tiers_and_includes_the_default_alias() {
        let catalog = catalog_of(&listed(&[
            json!({"model":"one","isDefault":true,"serviceTiers":[{"id":"priority","name":"Fast"}]}),
            json!({"model":"two","serviceTiers":[],"additionalSpeedTiers":["fast"]}),
            json!({"model":"three","additionalSpeedTiers":["fast"]}),
            json!({"model":"four","serviceTiers":[{"id":"flex"}]}),
            json!({"model":"five"}),
        ]));
        let flags: Vec<_> = catalog.iter().map(|m| m.listed().supports_fast_mode).collect();
        assert_eq!(flags, [Some(true), Some(true), Some(false), Some(true), Some(false), None]);
        assert_eq!(fast_support(&catalog, "codex/default"), Some(true));
        assert_eq!(fast_support(&catalog, "codex/unknown"), Some(false));
    }

    #[test]
    fn fast_session_setting_survives_reopening() {
        for fast in [true, false] {
            let meta = crate::meta::SessionMeta {
                model: Some("codex/one".into()),
                fast,
                ..Default::default()
            };
            let saved = serde_json::to_vec(&meta).unwrap();
            let reopened: crate::meta::SessionMeta = serde_json::from_slice(&saved).unwrap();
            assert_eq!(reopened.fast, fast);
        }
    }

    #[test]
    fn fast_cold_start_explicitly_sets_or_clears_the_tier_on_both_requests() {
        for fast in [true, false] {
            let mut options = start("codex/one", Some("th1"));
            options.catalog = vec![default_choice()];
            options.fast = fast;
            let steps = conversation(options, &[
                ("out", json!({"id":1, "result":{"userAgent":"codex"}})),
                ("out", json!({"id":2,"result":{"thread":{"id":"th1"},"model":"one"}})),
                ("in", json!({"type":"user","message":{"role":"user","content":"Hello"}})),
            ]);
            for (at, method) in [(1, "thread/resume"), (3, "turn/start")] {
                let sent = steps[at]["write"].as_array().unwrap().iter()
                    .find(|m| m["method"] == method).unwrap();
                assert_eq!(sent["params"].get("serviceTier"), Some(&json!(fast.then_some("priority"))));
            }
        }
    }

    #[test]
    fn fast_on_start_resume_and_next_turn_is_independent_of_effort() {
        for resume in [None, Some("th1")] {
            for fast in [false, true] {
                let mut options = start("codex/default", resume);
                options.catalog = catalog_of(&listed(&[json!({
                    "model":"one", "isDefault":true, "serviceTiers":[{"id":"priority"}],
                    "supportedReasoningEfforts":[{"reasoningEffort":"high"},{"reasoningEffort":"low"}],
                    "defaultReasoningEffort":"low"
                })]));
                options.fast = fast;
                let steps = conversation(options, &[
                    ("out", json!({"id":1, "result":{"userAgent":"codex"}})),
                    ("out", json!({"id":2,"result":{"thread":{"id":"th1"},"model":"one"}})),
                    ("in", json!({"type":"control_request","request_id":"switch","request":{
                        "subtype":"apply_flag_settings","settings":{"fastMode":!fast}}})),
                    ("in", json!({"type":"user","message":{"role":"user","content":"Hello"}})),
                ]);
                let sent = |at: usize, method: &str| steps[at]["write"].as_array().unwrap().iter()
                    .find(|v| v["method"] == method).unwrap()["params"].clone();
                let open = sent(1, if resume.is_some() { "thread/resume" } else { "thread/start" });
                assert_eq!(open.get("serviceTier"), Some(&json!(fast.then_some("priority"))));
                let turn = sent(4, "turn/start");
                assert_eq!(turn.get("serviceTier"), Some(&json!((!fast).then_some("priority"))));
                assert_eq!(turn["effort"], "high");
            }
        }
    }

    #[test]
    fn fast_is_not_carried_to_an_unsupported_model() {
        let mut options = start("codex/one", None);
        options.fast = true;
        options.catalog = catalog_of(&listed(&[
            json!({"model":"one","serviceTiers":[{"id":"priority"}]}),
            json!({"model":"two","serviceTiers":[]}),
        ]));
        let mut wire = wire(options);
        let mut io = Io::default();
        for request in [
            json!({"subtype":"apply_flag_settings","settings":{"effortLevel":"low"}}),
            json!({"subtype":"set_model","model":"codex/two"}),
            json!({"subtype":"apply_flag_settings","settings":{"fastMode":true}}),
        ] {
            wire.request(&mut io, None, serde_json::from_value(request).unwrap());
            assert_eq!(wire.fast, wire.model == "codex/one");
        }
        assert_eq!(service_tier(wire.fast), None);
    }

    #[test]
    fn realtime_history_precedes_typed_input_without_starting_a_turn() {
        let steps = conversation(start("codex/default", None), &[
            ("out", json!({"id":1, "result":{"userAgent":"codex"}})),
            ("in", json!({"type":"realtime_message","role":"user","text":"Hello"})),
            ("in", json!({"type":"realtime_message","role":"assistant","text":"Hi"})),
            ("out", json!({"id":2,"result":{"thread":{"id":"th1"},"model":"gpt-5.5"}})),
            ("in", json!({"type":"user","message":{"role":"user","content":"Continue"}})),
            ("out", json!({"id":3,"result":{}})),
        ]);
        assert_eq!(steps[4]["write"][0]["method"], "thread/inject_items");
        let items = &steps[4]["write"][0]["params"]["items"];
        assert_eq!(items[0]["content"][0]["type"], "input_text");
        assert_eq!(items[1]["content"][0]["type"], "output_text");
        assert_eq!(steps[5]["write"], json!([]));
        assert_eq!(steps[6]["write"][0]["method"], "turn/start");
    }

    /// BaudeInternal#697: a mode picked while a turn goes on is taken at once (the turn interrupted, the work carried
    /// on as a turn of the new mode's, its end not said in between), and Bypass Permissions answers Codex's asks itself.
    #[test]
    fn a_mode_picked_mid_turn_is_taken_at_once() {
        let t = |m: &str, p: Value| json!({"method": m, "params": p});
        let steps = conversation(start("codex/default", None), &[
            ("out", json!({"id": 1, "result": {"userAgent": "codex"}})),
            ("out", json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "gpt-5.5"}})),
            ("in", json!({"type": "user", "message": {"role": "user", "content": "ssh in"}})),
            ("out", t("turn/started", json!({"threadId": "th1", "turn": {"id": "tu1"}}))),
            // 5: Bypass picked as it runs
            ("in", json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "set_permission_mode", "mode": "bypassPermissions"}})),
            // 6: an ask of the old turn's: allowed, not asked of the person
            ("out", json!({"id": 60, "method": "item/commandExecution/requestApproval", "params": {"threadId": "th1", "itemId": "c1",
                "command": "ssh host", "cwd": "/w", "availableDecisions": ["accept", "decline"]}})),
            // 7: what's sent meanwhile is steered into it
            ("in", json!({"type": "user", "message": {"role": "user", "content": "Continue"}})),
            // 8: it ends as interrupted
            ("out", t("turn/completed", json!({"threadId": "th1", "turn": {"id": "tu1", "status": "interrupted"}}))),
        ]);
        let writes = |i: usize| steps[i]["write"].as_array().unwrap().clone();
        let emits = |i: usize| steps[i]["emit"].as_array().unwrap().clone();
        assert!(writes(5).iter().any(|w| w["method"] == "turn/interrupt"), "{:?}", writes(5));
        assert_eq!(writes(6), vec![json!({"id": 60, "result": {"decision": "accept"}})]);
        assert!(!emits(6).iter().any(|e| e["type"] == "control_request"));
        let started = writes(8);
        let turn = started.iter().find(|w| w["method"] == "turn/start").expect("carried on at once");
        assert_eq!(turn["params"]["approvalPolicy"], "never");
        assert_eq!(turn["params"]["sandboxPolicy"]["type"], "dangerFullAccess");
        let said = turn["params"]["input"][0]["text"].as_str().unwrap();
        assert!(said.contains("Bypass Permissions"), "{said}");
        assert!(!emits(8).iter().any(|e| e["type"] == "result"), "no end said between: {:?}", emits(8));
    }

    #[test]
    fn a_mode_picked_between_turns_or_with_a_stop_doesnt_carry_on() {
        let t = |m: &str, p: Value| json!({"method": m, "params": p});
        let steps = conversation(start("codex/default", None), &[
            ("out", json!({"id": 1, "result": {"userAgent": "codex"}})),
            ("out", json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "gpt-5.5"}})),
            ("in", json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "set_permission_mode", "mode": "auto"}})),
            ("in", json!({"type": "user", "message": {"role": "user", "content": "go"}})),
            ("out", t("turn/started", json!({"threadId": "th1", "turn": {"id": "tu1"}}))),
            ("in", json!({"type": "control_request", "request_id": "r2", "request": {"subtype": "set_permission_mode", "mode": "default"}})),
            ("in", json!({"type": "control_request", "request_id": "r3", "request": {"subtype": "interrupt"}})),
            ("out", t("turn/completed", json!({"threadId": "th1", "turn": {"id": "tu1", "status": "interrupted"}}))),
        ]);
        let writes = |i: usize| steps[i]["write"].as_array().unwrap().clone();
        assert!(!writes(3).iter().any(|w| w["method"] == "turn/interrupt"));
        let turn = writes(4).into_iter().find(|w| w["method"] == "turn/start").unwrap();
        assert_eq!(turn["params"]["approvalsReviewer"], "auto_review");
        assert!(!writes(8).iter().any(|w| w["method"] == "turn/start"));
        assert!(steps[8]["emit"].as_array().unwrap().iter().any(|e| e["type"] == "result"));
    }

    #[test]
    fn whats_sent_as_a_turn_starts_isnt_lost_to_a_new_mode_and_a_stop_stays_a_stop() {
        let t = |m: &str, p: Value| json!({"method": m, "params": p});
        let steps = conversation(start("codex/default", None), &[
            ("out", json!({"id": 1, "result": {"userAgent": "codex"}})),
            ("out", json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "gpt-5.5"}})),
            ("in", json!({"type": "user", "message": {"role": "user", "content": "go"}})),
            ("in", json!({"type": "user", "message": {"role": "user", "content": "and A"}})),
            ("in", json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "set_permission_mode", "mode": "bypassPermissions"}})),
            ("out", t("turn/started", json!({"threadId": "th1", "turn": {"id": "tu1"}}))),
            ("out", t("turn/completed", json!({"threadId": "th1", "turn": {"id": "tu1", "status": "interrupted"}}))),
        ]);
        let started: Vec<Value> = steps[7]["write"].as_array().unwrap().iter().filter(|w| w["method"] == "turn/start").cloned().collect();
        assert_eq!(started.len(), 1);
        assert!(started[0]["params"]["input"][0]["text"].as_str().unwrap().contains("Bypass Permissions"));
        assert_eq!(started[0]["params"]["approvalPolicy"], "never");
        // ("and A" runs next, as its own turn, once the carried-on one's over)
        let steps = conversation(start("codex/default", None), &[
            ("out", json!({"id": 1, "result": {"userAgent": "codex"}})),
            ("out", json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "gpt-5.5"}})),
            ("in", json!({"type": "user", "message": {"role": "user", "content": "go"}})),
            ("out", t("turn/started", json!({"threadId": "th1", "turn": {"id": "tu1"}}))),
            ("in", json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "interrupt"}})),
            ("in", json!({"type": "control_request", "request_id": "r2", "request": {"subtype": "set_permission_mode", "mode": "auto"}})),
            ("out", t("turn/completed", json!({"threadId": "th1", "turn": {"id": "tu1", "status": "interrupted"}}))),
        ]);
        assert!(!steps[6]["write"].as_array().unwrap().iter().any(|w| w["method"] == "turn/interrupt" && w["id"] != json!(4)));
        assert!(!steps[7]["write"].as_array().unwrap().iter().any(|w| w["method"] == "turn/start"));
        assert!(steps[7]["emit"].as_array().unwrap().iter().any(|e| e["type"] == "result"));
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
                    json!({"id": 6, "error": {"message": "no turn to interrupt"}}),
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
                    json!({"id": 7, "error": {"code": -32000, "message": "model overloaded"}}),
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
            Err(UsageError::Invalid) => json!("invalid"),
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
    fn an_apps_meta_only_reads_whatever_mode_its_started_in() {
        let mut meta = start("codex/gpt-5.5", None);
        (meta.reads, meta.mode) = (true, "bypassPermissions".into());
        let w = wire(meta);
        assert!(w.read_only && w.mode == "default");
        // (what it asks to do outside its sandbox isn't the user's to allow; its app's own tools are asked about)
        let mut w = w;
        let mut io = Io::default();
        for method in ["item/commandExecution/requestApproval", "item/fileChange/requestApproval"] {
            w.patches.insert("c1".into(), vec![]);
            let params = serde_json::from_value(json!({"command": "touch x", "itemId": "c1"})).unwrap();
            w.approval(&mut io, method, RpcId::Num(51), params);
        }
        assert!(io.emit.is_empty() && w.asks.is_empty());
        assert_eq!(io.write, vec![json!({"id": 51, "result": {"decision": "decline"}}); 2]);
        let params = json!({"serverName": "app", "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": "show", "tool_params": {}}});
        w.approval(&mut io, "mcpServer/elicitation/request", RpcId::Num(52), serde_json::from_value(params).unwrap());
        assert_eq!(io.emit.len(), 1);
        let mut chat = start("codex/gpt-5.5", None);
        chat.mode = "bypassPermissions".into();
        assert!(!wire(chat).read_only);
    }

    #[test]
    fn usage_limit_without_codex_finishes_immediately() {
        let mut w = wire(start("codex/default", None));
        w.limit_exe = || None;
        let mut io = Io::default();
        let message = "You've hit your usage limit.";
        let completed = json!({"method": "turn/completed", "params": {"turn": {
            "id": "tu2", "status": "failed",
            "error": {"message": message, "codexErrorInfo": "usageLimitExceeded"}
        }}});
        w.out(&completed.to_string(), &mut io);
        assert!(io.jobs.is_empty());
        assert!(w.completing.is_none());
        assert_eq!(io.emit.len(), 1);
        assert_eq!(io.emit[0]["type"], "result");
        assert_eq!(io.emit[0]["is_error"], true);
        assert_eq!(io.emit[0]["result"], message);
    }

    #[test]
    fn a_deployed_sites_title_is_told_and_no_more_of_its_result() {
        let said = |server: &str, tool: &str, text: &str, structured: Value| {
            let item: Item = serde_json::from_value(json!({"type": "mcpToolCall", "id": "s", "server": server, "tool": tool,
                "result": {"content": [{"type": "text", "text": text}], "structuredContent": structured}})).unwrap();
            serde_json::to_value(mcp_output(&item)).unwrap()
        };
        let url = "https://garden-planner-12.example-0001.chatgpt.site";
        let up = json!({"title": "Garden\nplanner", "url": url, "status": "succeeded", "token": "secret"});
        assert_eq!(
            said("codex_apps", "sites.get_deployment_status", &format!("Site URL: {url}"), up.clone()),
            json!([{"type": "text", "text": format!("Site URL: {url}")}, {"type": "text", "text": "Site title: Garden planner"}])
        );
        // (not up yet, a Site read, another server's tool: as they were)
        let one = |text: &str| json!([{"type": "text", "text": text}]);
        assert_eq!(said("codex_apps", "sites.deploy_site_version", "Deployment pending.", json!({"title": "Garden", "url": null})), one("Deployment pending."));
        assert_eq!(said("codex_apps", "sites.get_site", "Action completed.", json!({"title": "Garden", "current_live_url": url})), one("Action completed."));
        assert_eq!(said("other", "sites.x", "ok", up), one("ok"));
        // (one that says nothing: its credentials aren't said in its place)
        let item: Item = serde_json::from_value(json!({"type": "mcpToolCall", "id": "s", "server": "codex_apps", "tool": "sites.get_site",
            "result": {"content": [], "structuredContent": {"token": "secret"}}})).unwrap();
        assert_eq!(serde_json::to_value(mcp_output(&item)).unwrap(), json!("{}"));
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
