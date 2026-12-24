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
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Number, Value, json};

use crate::{
    agent::{Io, Wire},
    agentmsg::out::{
        Answer, Applied, AssistantMessage, Block, CanUseTool, ContextUsage, ControlResponse,
        MessageHead, Out, RpcId, StreamEvent, System, Delta, ToolContent, ToolInput,
        ToolResults, TurnResult, Usage,
    },
    codex::McpServerSpec,
    server::Server,
    state::now,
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

/// A text agy (or a head) sent, whatever JSON it came as: a string as it is, anything else as its JSON (str()'s).
fn any_text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    // (any JSON: only its text is kept)
    Ok(Option::<Value>::deserialize(d)?
        .filter(|v| !v.is_null())
        .map(|v| crate::text::str_of(&v)))
}

/// A text that's there and not empty.
fn told(text: &Option<String>) -> Option<&str> {
    text.as_deref().filter(|t| !t.is_empty())
}

// ---- ACP: what's sent to agy

#[derive(Serialize)]
struct Request<P> {
    jsonrpc: &'static str,
    id: u64,
    method: &'static str,
    params: P,
}

#[derive(Serialize)]
struct Notification<P> {
    jsonrpc: &'static str,
    method: &'static str,
    params: P,
}

#[derive(Serialize)]
struct Response<R> {
    jsonrpc: &'static str,
    id: RpcId,
    #[serde(flatten)]
    answer: R,
}

#[derive(Serialize)]
struct Answered<R> {
    result: R,
}

#[derive(Serialize)]
struct Refused {
    error: RpcErrorOut,
}

#[derive(Serialize)]
struct RpcErrorOut {
    code: i64,
    message: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InitializeParams {
    protocol_version: u32,
    client_capabilities: ClientCapabilities,
    client_info: ClientInfo,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ClientCapabilities {
    fs: FsCapabilities,
    terminal: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FsCapabilities {
    read_text_file: bool,
    write_text_file: bool,
}

#[derive(Serialize)]
struct ClientInfo {
    name: &'static str,
    title: &'static str,
    version: &'static str,
}

/// session/new's (and, with its id, session/resume's or session/load's) params.
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct OpenParams {
    cwd: String,
    mcp_servers: Vec<McpServer>,
    #[serde(skip_serializing_if = "Option::is_none")]
    system_prompt: Option<SystemPrompt>,
    #[serde(rename = "_meta", skip_serializing_if = "Option::is_none")]
    meta: Option<MetaOut>,
    #[serde(skip_serializing_if = "Option::is_none")]
    session_id: Option<String>,
}

#[derive(Clone, Serialize)]
struct SystemPrompt {
    mode: &'static str,
    content: Vec<PromptBlock>,
}

#[derive(Clone, Serialize)]
struct MetaOut {
    antigravity: AgyMetaOut,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct AgyMetaOut {
    system_prompt: AppendOut,
}

#[derive(Clone, Serialize)]
struct AppendOut {
    append: String,
}

/// One of a chat's MCP servers, as ACP's McpServerStdio has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct McpServer {
    name: String,
    command: String,
    args: Vec<String>,
    env: Vec<EnvVar>,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
struct EnvVar {
    name: String,
    value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetModeParams {
    session_id: Option<String>,
    mode_id: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetConfigParams {
    session_id: Option<String>,
    config_id: &'static str,
    value: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SetModelParams {
    session_id: Option<String>,
    model_id: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PromptParams {
    session_id: Option<String>,
    prompt: Vec<PromptBlock>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CancelParams<'a> {
    session_id: Option<&'a str>,
}

/// One of a prompt's blocks, as ACP's ContentBlock has it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub(crate) enum PromptBlock {
    Text {
        text: String,
    },
    Image {
        data: Option<String>,
        #[serde(rename = "mimeType")]
        mime_type: String,
    },
}

/// session/request_permission's answer.
#[derive(Serialize)]
struct PermissionResult<'a> {
    outcome: Outcome<'a>,
}

#[derive(Serialize)]
#[serde(tag = "outcome", rename_all = "camelCase")]
enum Outcome<'a> {
    Selected {
        #[serde(rename = "optionId")]
        option_id: &'a str,
    },
    Cancelled,
}

// ---- ACP: what agy sends

/// A line of agy's: a request or notification of its own (method), or the answer to one of ours (id). Its params
/// (or result) are decoded from its line as its method (or the request it answers) says they are.
#[derive(Deserialize)]
struct Incoming {
    #[serde(default)]
    id: Option<RpcId>,
    #[serde(default)]
    method: Option<String>,
    #[serde(default)]
    error: Option<RpcError>,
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

#[derive(Deserialize)]
struct RpcError {
    #[serde(default, deserialize_with = "any_text")]
    message: Option<String>,
}

/// A line's params, decoded as its method says they are (their Default if there are none, or they aren't that).
fn params<T: serde::de::DeserializeOwned + Default>(line: &str) -> T {
    serde_json::from_str::<WithParams<T>>(line)
        .ok()
        .and_then(|p| p.params)
        .unwrap_or_default()
}

/// A line's result, decoded as the request it answers wants it (its Default if there's none, or it isn't that).
fn result<T: serde::de::DeserializeOwned + Default>(line: &str) -> T {
    serde_json::from_str::<WithResult<T>>(line)
        .ok()
        .and_then(|r| r.result)
        .unwrap_or_default()
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitializeResult {
    #[serde(default)]
    protocol_version: Option<i64>,
    #[serde(default)]
    agent_info: AgentInfo,
    #[serde(default)]
    agent_capabilities: AgentCapabilities,
}

#[derive(Default, Deserialize)]
struct AgentInfo {
    #[serde(default, deserialize_with = "any_text")]
    version: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgentCapabilities {
    #[serde(default)]
    session_capabilities: SessionCapabilities,
    #[serde(default)]
    load_session: bool,
    #[serde(rename = "_meta", default)]
    meta: AgyMetaIn,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct SessionCapabilities {
    // (whether it's there is all that's read of these)
    #[serde(default)]
    system_prompt: Option<serde::de::IgnoredAny>,
    #[serde(default)]
    resume: Option<serde::de::IgnoredAny>,
}

#[derive(Default, Deserialize)]
struct AgyMetaIn {
    #[serde(default)]
    antigravity: AgyCapabilities,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct AgyCapabilities {
    #[serde(default)]
    system_prompt: AppendIn,
}

#[derive(Default, Deserialize)]
struct AppendIn {
    #[serde(default)]
    append: bool,
}

/// session/new's (or resume's, or load's) answer.
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Opened {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    config_options: Vec<ConfigOption>,
    #[serde(default)]
    modes: Modes,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Modes {
    #[serde(default)]
    available_modes: Vec<ModeIn>,
    #[serde(default)]
    current_mode_id: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
struct ModeIn {
    #[serde(default)]
    id: String,
}

/// One of a session's config options (its model's, a select of them).
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct ConfigOption {
    #[serde(default)]
    id: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    options: Vec<OptionEntry>,
}

/// A select's option, or a group of them.
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct OptionEntry {
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    options: Option<Vec<OptionEntry>>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ConfigSet {
    #[serde(default)]
    config_options: Vec<ConfigOption>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PromptOver {
    #[serde(default)]
    stop_reason: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct UpdateParams {
    #[serde(default)]
    session_id: Option<String>,
    #[serde(default)]
    update: Update,
}

/// A session/update's update, or a permission request's tool call (its tool fields).
#[derive(Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Update {
    #[serde(default)]
    session_update: String,
    #[serde(default)]
    content: Option<UpdateContent>,
    #[serde(default)]
    tool_call_id: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    title: Option<String>,
    // (a tool's input and output, as agy has them: free form, each tool's own)
    #[serde(default)]
    raw_input: Option<Value>,
    /// (any JSON: agy's own, passed on unread / Claude Code's stream-json as the host sends it)
    #[serde(default)]
    raw_output: Option<Value>,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    config_options: Vec<ConfigOption>,
    #[serde(default)]
    used: Option<i64>,
    #[serde(default)]
    size: Option<i64>,
    #[serde(default)]
    cost: Option<Cost>,
}

/// A chunk's content block, or a tool call's content.
#[derive(Clone, Deserialize)]
#[serde(untagged)]
enum UpdateContent {
    Block(TextIn),
    Parts(Vec<AcpToolContent>),
    // (anything else: none)
    Other(serde::de::IgnoredAny),
}

#[derive(Clone, Default, Deserialize)]
struct TextIn {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default, deserialize_with = "any_text")]
    text: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
struct AcpToolContent {
    #[serde(default)]
    content: Option<TextIn>,
    #[serde(default)]
    text: Option<String>,
}

#[derive(Clone, Default, Deserialize)]
struct Cost {
    #[serde(default)]
    amount: Option<f64>,
    #[serde(default)]
    currency: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermissionParams {
    #[serde(default)]
    tool_call: Update,
    #[serde(default)]
    options: Vec<PermissionOption>,
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PermissionOption {
    #[serde(default)]
    kind: String,
    #[serde(default)]
    option_id: String,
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
    #[serde(other)]
    Other,
}

/// A message of the user's.
#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct UserIn {
    #[serde(default)]
    message: UserMessage,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct UserMessage {
    #[serde(default)]
    content: Option<UserContent>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub(crate) enum UserContent {
    Text(String),
    Blocks(Vec<UserBlock>),
    // (anything else: no blocks)
    Other(serde::de::IgnoredAny),
}

#[derive(Clone, Debug, Default, Deserialize)]
pub(crate) struct UserBlock {
    #[serde(rename = "type", default, deserialize_with = "any_text")]
    kind: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    text: Option<String>,
    #[serde(default)]
    source: ImageSource,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct ImageSource {
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default)]
    media_type: Option<String>,
    #[serde(default)]
    data: Option<String>,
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
    behavior: Option<String>,
}

#[derive(Default, Deserialize)]
struct HeadRequest {
    #[serde(default, deserialize_with = "any_text")]
    subtype: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    model: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    mode: Option<String>,
}

// ---- the catalog's entries

/// One of the models an account's agy offers, as hello lists it.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct Choice {
    pub value: String,
    #[serde(
        rename = "resolvedModel",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub resolved_model: Option<String>,
    #[serde(rename = "displayName")]
    pub display_name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

impl Choice {
    /// As a host's Info lists it.
    pub(crate) fn listed(&self) -> baude_wire::types::ListedModel {
        baude_wire::types::ListedModel {
            value: self.value.clone(),
            display_name: Some(self.display_name.clone()),
            resolved_model: self.resolved_model.clone(),
            description: self.description.clone(),
            ..Default::default()
        }
    }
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
pub(crate) fn content_blocks(content: Option<&UserContent>) -> Result<Vec<PromptBlock>, String> {
    let blocks = match content {
        None => {
            return Ok(vec![PromptBlock::Text {
                text: String::new(),
            }]);
        }
        Some(UserContent::Text(text)) => return Ok(vec![PromptBlock::Text { text: text.clone() }]),
        Some(UserContent::Blocks(blocks)) => blocks,
        Some(UserContent::Other(_)) => return Ok(vec![]),
    };
    let mut out = vec![];
    for block in blocks {
        match block.kind.as_deref() {
            Some("text") => out.push(PromptBlock::Text {
                text: block.text.clone().unwrap_or_default(),
            }),
            Some("image") => {
                if block.source.kind.as_deref() != Some("base64") {
                    return Err("Antigravity images must contain base64 data".into());
                }
                out.push(PromptBlock::Image {
                    data: block.source.data.clone(),
                    mime_type: told(&block.source.media_type)
                        .unwrap_or("image/png")
                        .to_owned(),
                });
            }
            kind => {
                return Err(format!(
                    "Antigravity cannot send a {} attachment",
                    kind.unwrap_or("None")
                ));
            }
        }
    }
    Ok(out)
}

pub(crate) fn default_choice() -> Choice {
    Choice {
        value: "antigravity/default".into(),
        resolved_model: None,
        display_name: "Antigravity (default model)".into(),
        description: None,
    }
}

/// Models in agy's ACP session config, grouped choices included (models.py's antigravity_choices).
fn choices(options: &[OptionEntry]) -> Vec<Choice> {
    let mut out = vec![default_choice()];
    let mut seen = HashSet::new();
    for option in options {
        let entries = option
            .options
            .as_deref()
            .unwrap_or(std::slice::from_ref(option));
        for entry in entries {
            let Some(value) = told(&entry.value) else {
                continue;
            };
            if !seen.insert(value.to_owned()) {
                continue;
            }
            out.push(Choice {
                value: format!("antigravity/{value}"),
                resolved_model: Some(value.to_owned()),
                display_name: told(&entry.name).unwrap_or(value).to_owned(),
                description: Some(told(&entry.description).unwrap_or_default().to_owned()),
            });
        }
    }
    out
}

fn model_options(config: &[ConfigOption]) -> Vec<Choice> {
    config
        .iter()
        .find(|o| o.id == "model" && o.kind == "select")
        .map(|o| choices(&o.options))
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
fn normalize_tool(update: &Update) -> (String, ToolInput) {
    let title = told(&update.title).unwrap_or("Antigravity tool").to_owned();
    let raw = update
        .raw_input
        .clone()
        .filter(crate::state::truthy)
        .unwrap_or(json!({}));
    let inp = if raw.is_object() {
        raw
    } else {
        json!({"input": raw})
    };
    if WEB_SEARCH_NAMES.contains(&title.trim().to_lowercase().as_str()) {
        return ("WebSearch".into(), ToolInput::Free(inp));
    }
    let (name, inp) =
        crate::toolnames::normalize_call(&title, &inp, update.kind.as_deref(), Some(true));
    (name, ToolInput::Free(inp))
}

fn tool_output(update: &Update) -> String {
    let parts: Vec<&str> = match &update.content {
        Some(UpdateContent::Parts(parts)) => parts
            .iter()
            .filter_map(|p| {
                p.content
                    .as_ref()
                    .and_then(|c| told(&c.text))
                    .or_else(|| told(&p.text))
            })
            .collect(),
        _ => vec![],
    };
    let output = parts.join("\n");
    if output.is_empty()
        && let Some(raw) = update.raw_output.as_ref().filter(|r| !r.is_null())
    {
        return raw.as_str().map_or_else(
            || serde_json::to_string_pretty(raw).unwrap_or_default(),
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

/// A subagent's tool argument as agy records it (free form, the tool's own): a string of JSON as what it holds,
/// anything else as it is.
fn arg(value: &Value) -> Value {
    value
        .as_str()
        .and_then(|s| serde_json::from_str(s).ok())
        .unwrap_or_else(|| value.clone())
}

// ---- agy's subagents, followed in its own records (#341)

/// A subagent's record (brain/<thread>/.system_generated/subagents/*.json): its conversation and role.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SubagentRecord {
    #[serde(default)]
    conversation_id: Option<String>,
    #[serde(default)]
    subagent_descriptor: SubagentDescriptor,
}

#[derive(Default, Deserialize)]
struct SubagentDescriptor {
    #[serde(default)]
    role: Option<String>,
}

/// One of a subagent's steps (its transcript.jsonl's lines).
#[derive(Deserialize)]
struct Step {
    #[serde(default, deserialize_with = "any_text")]
    step_index: Option<String>,
    #[serde(rename = "type", default)]
    kind: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    content: Option<String>,
    #[serde(default)]
    tool_calls: Vec<StepCall>,
    #[serde(default)]
    status: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    error: Option<String>,
}

#[derive(Deserialize)]
struct StepCall {
    #[serde(default, deserialize_with = "any_text")]
    name: Option<String>,
    // (a tool's arguments, as agy has them: any JSON, strings of JSON among them)
    #[serde(default)]
    args: serde_json::Map<String, Value>,
}

/// A subagent's task started: what it was asked (Agent's input).
#[derive(Default, Deserialize)]
struct AgentInput {
    #[serde(default, deserialize_with = "any_text")]
    description: Option<String>,
    #[serde(default, deserialize_with = "any_text")]
    subagent_type: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
}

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
    fn started(&mut self, io: &mut Io, tool_id: &str, inp: &ToolInput) {
        let task = format!("agy-{tool_id}");
        let inp: AgentInput = match inp {
            ToolInput::Free(v) => serde_json::from_value(v.clone()).unwrap_or_default(),
            _ => AgentInput::default(),
        };
        let role = told(&inp.description).unwrap_or_default().to_owned();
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
        let started = System::TaskStarted {
            task_id: task,
            tool_use_id: tool_id.to_owned(),
            task_type: "local_agent",
            description: told(&inp.description).unwrap_or("Subagent").to_owned(),
            subagent_type: told(&inp.subagent_type).map(str::to_owned),
            prompt: inp.prompt,
        };
        crate::agentmsg::out::emit(io, Out::System(started));
    }

    fn open(&self) -> bool {
        self.calls.iter().any(|(_, c)| !c.done)
    }

    fn poll(&mut self, io: &mut Io, thread: Option<&str>) {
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
            let Some(rec) = std::fs::read(&path)
                .ok()
                .and_then(|b| serde_json::from_slice::<SubagentRecord>(&b).ok())
            else {
                continue;
            };
            let Ok(made) = std::fs::metadata(&path).and_then(|m| m.modified()) else {
                continue;
            };
            let made = made
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            let role = rec.subagent_descriptor.role.as_deref().unwrap_or("");
            if let Some(conv) = rec.conversation_id
                && !self.taken.contains(&conv)
                && made >= call.since - 5.0
                && (call.role.is_empty() || role == call.role)
            {
                found.push((made, conv));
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
        if let Ok(step) = serde_json::from_slice::<Step>(line) {
            step_of(io, tool_id, call, &step);
        }
    }
}

/// One of a subagent's steps, told as its message: the model's words and tool calls, a tool's result, and its report
/// sent back (its summary, the task over).
fn step_of(io: &mut Io, tool_id: &str, call: &mut Call, step: &Step) {
    let at = step.step_index.as_deref().unwrap_or("None");
    match step.kind.as_deref() {
        Some("PLANNER_RESPONSE") => {
            let mut content = vec![];
            if let Some(text) = step.content.as_deref().filter(|t| !t.trim().is_empty()) {
                content.push(Block::Text {
                    text: text.to_owned(),
                });
            }
            for (i, tc) in step.tool_calls.iter().enumerate() {
                let args: serde_json::Map<String, Value> =
                    tc.args.iter().map(|(k, v)| (k.clone(), arg(v))).collect();
                let raw = told(&tc.name).unwrap_or("tool").to_owned();
                if raw == "send_message"
                    && let Some(m) = args.get("Message").and_then(Value::as_str)
                {
                    call.report = Some(m.to_owned());
                }
                let (name, inp) = if raw != "send_message" {
                    let (name, inp) = crate::toolnames::normalize_call(
                        &raw,
                        &Value::Object(args),
                        None,
                        Some(true),
                    );
                    (name, ToolInput::Free(inp))
                } else {
                    let text = |k: &str| args.get(k).and_then(Value::as_str).map(str::to_owned);
                    (
                        "SendMessage".to_owned(),
                        ToolInput::SendMessage {
                            message: text("Message"),
                            to: text("Recipient"),
                        },
                    )
                };
                let cid = format!("{tool_id}:{at}:{i}");
                call.tools.push_back(cid.clone());
                content.push(Block::ToolUse {
                    id: Some(cid),
                    name,
                    input: inp,
                });
            }
            if !content.is_empty() {
                let message = AssistantMessage::of(format!("{tool_id}:{at}"), None, content);
                crate::agentmsg::out::emit(
                    io,
                    Out::Assistant {
                        parent_tool_use_id: Some(tool_id.to_owned()),
                        message,
                    },
                );
            }
        }
        Some("GENERIC") if !call.tools.is_empty() => {
            let cid = call.tools.pop_front().unwrap();
            let error = step.status.as_deref() == Some("ERROR");
            let text = if error { &step.error } else { &step.content };
            let text = text.as_deref().unwrap_or_default();
            let chars: Vec<char> = text.chars().collect();
            let tail: String = chars[chars.len().saturating_sub(MOST_OUTPUT)..]
                .iter()
                .collect();
            let message = ToolResults::one(cid, ToolContent::Text(tail), error);
            crate::agentmsg::out::emit(
                io,
                Out::User {
                    parent_tool_use_id: Some(tool_id.to_owned()),
                    message,
                },
            );
            if call.report.is_some() && call.tools.is_empty() && !call.done {
                call.done = true;
                let done = System::TaskNotification {
                    task_id: call.task.clone(),
                    tool_use_id: tool_id.to_owned(),
                    status: "completed",
                    summary: call.report.clone().filter(|r| !r.is_empty()),
                };
                crate::agentmsg::out::emit(io, Out::System(done));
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
    pub servers: Vec<McpServer>,
    pub allowed_tools: Vec<String>,
}

enum Then {
    Initialized,
    Opened,
    Unknown(OpenParams), // (a resume agy doesn't know: a new session, with these params)
    SetMode(Option<(HeadId, String)>), // (the open's, else a head's request: its id and the mode)
    Model(Option<HeadId>, bool), // (the open's model picked, else a head's set_model: its id; by its config option)
    Prompt(Option<UserIn>), // (a turn's session/prompt; Some: a steer, kept for a turn of its own if refused)
}

/// A head's request's id, as it sent it (if it did).
type HeadId = Option<RpcId>;

/// agent_tools's servers ({name: spec}) as ACP's McpServerStdio list.
pub(crate) fn mcp_servers(
    servers: &std::collections::BTreeMap<String, McpServerSpec>,
) -> Vec<McpServer> {
    servers
        .iter()
        .filter_map(|(name, entry)| {
            Some(McpServer {
                name: name.clone(),
                command: entry.command.clone().filter(|c| !c.is_empty())?,
                args: entry.args.clone().unwrap_or_default(),
                env: entry
                    .env
                    .iter()
                    .flatten()
                    .map(|(k, v)| EnvVar {
                        name: k.clone(),
                        value: v.clone(),
                    })
                    .collect(),
            })
        })
        .collect()
}

pub(crate) struct AgyWire {
    cwd: String,
    model: String,
    mode: String,
    profile: String,
    servers: Vec<McpServer>,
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
    config: Vec<ConfigOption>,
    available_modes: Vec<ModeIn>,
    inputs: VecDeque<UserIn>,
    asks: Vec<(String, RpcId, Vec<PermissionOption>)>, // (its key, its request id, the options)
    context_usage: Option<ContextUsage>,
    last_text: String,
    subagents: Subagents,
    poll_at: Option<Instant>,
    stopped: bool,
    /// Whether it opened its session (the core's initialize answered: true), or couldn't (false); None, not yet.
    opened: Option<bool>,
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
        context_usage: None,
        last_text: String::new(),
        subagents: Subagents {
            brain: brain_dir(home),
            calls: vec![],
            taken: HashSet::new(),
        },
        poll_at: None,
        stopped: false,
        opened: None,
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().to_string()
}

/// A message written to agy (agent.rs's Io takes it as JSON).
fn write(io: &mut Io, msg: impl Serialize) {
    io.write
        .push(serde_json::to_value(msg).expect("an ACP message encodes"));
}

impl AgyWire {
    /// A tool a chat's own allowed tools name (its title, or its name as normalized): run without asking.
    fn auto_allowed(&self, tool: &Update) -> bool {
        if self.allowed_tools.is_empty() {
            return false;
        }
        let title = tool.title.as_deref().unwrap_or_default().trim();
        self.allowed_tools.contains(title) || self.allowed_tools.contains(&normalize_tool(tool).0)
    }

    fn rpc(
        &mut self,
        io: &mut Io,
        method: &'static str,
        params: impl Serialize,
        then: Then,
    ) -> u64 {
        self.ids += 1;
        self.pending.insert(self.ids, then);
        write(
            io,
            Request {
                jsonrpc: "2.0",
                id: self.ids,
                method,
                params,
            },
        );
        self.ids
    }

    fn notify(&self, io: &mut Io, method: &'static str, params: impl Serialize) {
        write(
            io,
            Notification {
                jsonrpc: "2.0",
                method,
                params,
            },
        );
    }

    fn answer(&self, io: &mut Io, id: RpcId, answer: impl Serialize) {
        write(
            io,
            Response {
                jsonrpc: "2.0",
                id,
                answer,
            },
        );
    }

    /// A permission request of agy's answered: the option picked, or cancelled (None).
    fn permit(&self, io: &mut Io, id: RpcId, option: Option<&str>) {
        let outcome = match option {
            Some(option_id) => Outcome::Selected { option_id },
            None => Outcome::Cancelled,
        };
        self.answer(
            io,
            id,
            Answered {
                result: PermissionResult { outcome },
            },
        );
    }

    fn cancel(&self, io: &mut Io) {
        self.notify(
            io,
            "session/cancel",
            CancelParams {
                session_id: self.thread.as_deref(),
            },
        );
    }

    fn reply(&self, io: &mut Io, rid: &HeadId, answer: Result<Answer, &str>) {
        let request_id = rid.clone();
        let response = match answer {
            Ok(response) => ControlResponse::Success {
                request_id,
                response,
            },
            Err(error) => ControlResponse::Error {
                request_id,
                error: error.to_owned(),
            },
        };
        crate::agentmsg::out::emit(io, Out::ControlResponse { response });
    }

    fn applied(&self) -> Applied {
        Applied {
            fast_mode: None,
            model: self.model.clone(),
            effort: None,
        }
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
        let result = TurnResult {
            subtype,
            result: error.map_or(self.last_text.clone(), str::to_owned),
            is_error: error.is_some(),
            duration_ms: Number::from(duration),
            num_turns: 1,
            total_cost_usd: None,
            usage: Usage::default(),
        };
        crate::agentmsg::out::emit(io, Out::Result(result));
    }

    fn fail(&mut self, io: &mut Io, error: &str) {
        self.flush_thought(io);
        crate::agentmsg::out::emit(io, Out::Stopping {});
        if self.opened.is_none() {
            self.opened = Some(false);
        }
        self.reply(io, &Some(RpcId::Text(INIT_RID.into())), Err(error));
        self.result(io, Some(error), false);
        self.kill(io);
    }

    fn kill(&mut self, io: &mut Io) {
        self.stopped = true;
        self.own_turn = None;
        self.poll_at = None;
        io.kill = true;
    }

    fn initialized(&mut self, io: &mut Io, result: InitializeResult) {
        if result.protocol_version != Some(1) {
            return self.fail(io, "Antigravity does not support ACP v1");
        }
        let version = result.agent_info.version;
        if !supported_version(version.as_deref()) {
            let v = version.as_deref().unwrap_or("None");
            return self.fail(
                io,
                &format!("Antigravity {v} cannot serve Baude; update agy to 1.5.1 or later"),
            );
        }
        let caps = result.agent_capabilities;
        let mut params = OpenParams {
            cwd: self.cwd.clone(),
            mcp_servers: self.servers.clone(),
            system_prompt: None,
            meta: None,
            session_id: None,
        };
        if let Some(told) = self.instructions.clone().filter(|t| !t.is_empty()) {
            if caps.session_capabilities.system_prompt.is_some() {
                params.system_prompt = Some(SystemPrompt {
                    mode: "append",
                    content: vec![PromptBlock::Text { text: told }],
                });
                self.instructions = None;
            } else if caps.meta.antigravity.system_prompt.append {
                params.meta = Some(MetaOut {
                    antigravity: AgyMetaOut {
                        system_prompt: AppendOut { append: told },
                    },
                });
                self.instructions = None;
            }
        }
        if let Some(resume) = self.resume.clone() {
            let fresh = params.clone();
            params.session_id = Some(resume);
            let method = if caps.session_capabilities.resume.is_some() {
                "session/resume"
            } else if caps.load_session {
                "session/load"
            } else {
                return self.fail(io, "Antigravity cannot resume this session");
            };
            self.rpc(io, method, params, Then::Unknown(fresh));
            return;
        }
        self.rpc(io, "session/new", params, Then::Opened);
    }

    fn opened(&mut self, io: &mut Io, result: Opened) {
        self.thread = result
            .session_id
            .filter(|s| !s.is_empty())
            .or_else(|| self.resume.clone());
        if self.thread.is_none() {
            return self.fail(io, "Antigravity did not return a session ID");
        }
        self.set_config(io, result.config_options);
        self.available_modes = result.modes.available_modes;
        if let Some(why) = self.unoffered(&self.mode.clone()) {
            return self.fail(io, &why);
        }
        let native = native(&self.mode).unwrap_or("default");
        let current = told(&result.modes.current_mode_id).unwrap_or("default");
        if native != current {
            // (agy opens and resumes each session in Default)
            let params = SetModeParams {
                session_id: self.thread.clone(),
                mode_id: native,
            };
            self.rpc(io, "session/set_mode", params, Then::SetMode(None));
        } else {
            self.select_model(io, None);
        }
    }

    fn ready(&mut self, io: &mut Io) {
        self.opened = Some(true);
        let init = System::Init {
            session_id: self.thread.clone(),
            cwd: None,
            model: self.model.clone(),
            tools: None,
            permission_mode: None,
        };
        crate::agentmsg::out::emit(io, Out::System(init));
        let answer = Answer::Initialize {
            current_permission_mode: self.mode.clone(),
            commands: [],
            applied: Some(self.applied()),
            models: None,
        };
        self.reply(io, &Some(RpcId::Text(INIT_RID.into())), Ok(answer));
        self.advance(io);
    }

    /// Why this agy can't run in Baude's permission mode, or None when it can.
    fn unoffered(&self, mode: &str) -> Option<String> {
        let Some(native) = native(mode) else {
            return Some(format!("Unsupported Antigravity permission mode: {mode}"));
        };
        if native != "default" && !self.available_modes.iter().any(|m| m.id == native) {
            return Some(format!(
                "This Antigravity runtime does not offer {native} mode"
            ));
        }
        None
    }

    fn set_config(&mut self, io: &mut Io, options: Vec<ConfigOption>) {
        self.config = options;
        let choices = model_options(&self.config);
        if !choices.is_empty() {
            // (the host's catalog for this account: models.rs's picker, hello's list)
            crate::agentmsg::out::emit(
                io,
                Out::AgyModels {
                    choices,
                    profile: self.profile.clone(),
                },
            );
        }
    }

    /// The chat's model picked in agy's session (for: a head's set_model's request id; None, the open's).
    fn select_model(&mut self, io: &mut Io, for_rid: Option<HeadId>) {
        let wanted = self.model.trim_start_matches("antigravity/").to_owned();
        if wanted == "default" {
            return self.model_done(io, for_rid, None);
        }
        let choices = model_options(&self.config);
        if !choices.is_empty()
            && !choices
                .iter()
                .any(|c| c.resolved_model.as_deref() == Some(wanted.as_str()))
        {
            return self.model_done(
                io,
                for_rid,
                Some(format!(
                    "Antigravity model {wanted} is unavailable for this account"
                )),
            );
        }
        let session_id = self.thread.clone();
        if !self.config.is_empty() {
            let params = SetConfigParams {
                session_id,
                config_id: "model",
                value: wanted,
            };
            self.rpc(
                io,
                "session/set_config_option",
                params,
                Then::Model(for_rid, true),
            );
        } else {
            let params = SetModelParams {
                session_id,
                model_id: wanted,
            };
            self.rpc(io, "session/set_model", params, Then::Model(for_rid, false));
        }
    }

    fn model_done(&mut self, io: &mut Io, for_rid: Option<HeadId>, error: Option<String>) {
        match (for_rid, error) {
            (None, None) => self.ready(io),
            (None, Some(e)) => self.fail(io, &e),
            (Some(rid), None) => self.reply(io, &rid, Ok(Answer::Empty {})),
            (Some(rid), Some(e)) => self.reply(io, &rid, Err(&e)),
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

    fn prompt(&mut self, io: &mut Io, prompt: Vec<PromptBlock>, then: Then) {
        let params = PromptParams {
            session_id: self.thread.clone(),
            prompt,
        };
        let rid = self.rpc(io, "session/prompt", params, then);
        self.prompts.insert(rid);
    }

    fn advance(&mut self, io: &mut Io) {
        if self.thread.is_none() || self.turn || self.inputs.is_empty() {
            return;
        }
        let msg = self.inputs.pop_front().unwrap();
        self.begin();
        self.tools.clear();
        let mut prompt = match content_blocks(msg.message.content.as_ref()) {
            Ok(p) => p,
            Err(e) => return self.finish(io, Some(e), false),
        };
        if let Some(told) = self.instructions.take().filter(|t| !t.is_empty()) {
            prompt.insert(0, PromptBlock::Text { text: told });
        }
        self.prompt(io, prompt, Then::Prompt(None));
    }

    /// A message sent while a turn's going given to it at once (agy's steer); one it refuses kept for a turn of its own.
    fn steer(&mut self, io: &mut Io, msg: UserIn) {
        let Ok(prompt) = content_blocks(msg.message.content.as_ref()) else {
            self.inputs.push_back(msg);
            return;
        };
        self.split = true;
        self.prompt(io, prompt, Then::Prompt(Some(msg)));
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
    fn said_unprompted(&mut self, update: &Update) {
        if self.turn && self.own_turn.is_none() {
            return;
        }
        if !self.turn {
            if matches!(
                update.session_update.as_str(),
                "tool_call" | "tool_call_update"
            ) && update
                .tool_call_id
                .as_ref()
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
            crate::agentmsg::out::emit(io, Out::LimitReset { reset });
            let (profile, model) = (self.profile.clone(), self.model.clone());
            crate::agentmsg::out::emit(
                io,
                Out::AgyExhausted {
                    reset,
                    profile,
                    model,
                },
            );
            error = Some(str::trim(&self.last_text).to_owned());
        }
        self.turn = false;
        self.asks.clear();
        self.result(io, error.as_deref(), interrupted);
        self.advance(io);
    }

    fn text(&mut self, io: &mut Io, update: &Update, thinking: bool) {
        let Some(UpdateContent::Block(block)) = &update.content else {
            return;
        };
        let Some(text) = told(&block.text)
            .filter(|_| block.kind == "text")
            .map(str::to_owned)
        else {
            return;
        };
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
            crate::agentmsg::out::emit(
                io,
                Out::StreamEvent {
                    event: StreamEvent::MessageStart {
                        message: MessageHead { id, ..Default::default() },
                    },
                },
            );
            let event = StreamEvent::ContentBlockStart {
                index: 0,
                content_block: Block::Text { text: String::new() },
            };
            crate::agentmsg::out::emit(io, Out::StreamEvent { event });
        }
        self.text_parts.push(text.clone());
        self.last_text.push_str(&text);
        let event = StreamEvent::ContentBlockDelta {
            index: 0,
            delta: Delta::TextDelta { text },
        };
        crate::agentmsg::out::emit(io, Out::StreamEvent { event });
    }

    fn flush_thought(&mut self, io: &mut Io) {
        if !self.thought_parts.is_empty() {
            let content = vec![Block::Thinking {
                thinking: self.thought_parts.concat(),
                signature: None,
            }];
            let message = AssistantMessage::of(new_id(), Some(self.model.clone()), content);
            crate::agentmsg::out::emit(
                io,
                Out::Assistant {
                    parent_tool_use_id: None,
                    message,
                },
            );
            self.thought_parts.clear();
        }
    }

    fn flush_text(&mut self, io: &mut Io) {
        if !self.text_parts.is_empty() {
            let message = AssistantMessage {
                id: self.text_id.clone(),
                role: "assistant",
                model: Some(self.model.clone()),
                content: vec![Block::Text {
                    text: self.text_parts.concat(),
                }],
                stop_reason: None,
                usage: None,
            };
            crate::agentmsg::out::emit(
                io,
                Out::Assistant {
                    parent_tool_use_id: None,
                    message,
                },
            );
            self.text_parts.clear();
            self.text_id = None;
        }
    }

    fn tool_use(&self, io: &mut Io, id: &str, name: &str, input: ToolInput) {
        let content = vec![Block::ToolUse {
            id: Some(id.to_owned()),
            name: name.to_owned(),
            input,
        }];
        let message = AssistantMessage::of(id, None, content);
        crate::agentmsg::out::emit(
            io,
            Out::Assistant {
                parent_tool_use_id: None,
                message,
            },
        );
    }

    fn tool(&mut self, io: &mut Io, update: &Update) {
        let Some(tool_id) = told(&update.tool_call_id).map(str::to_owned) else {
            return;
        };
        if !self.tools.contains_key(&tool_id) {
            self.flush_thought(io);
            self.flush_text(io);
            let (name, inp) = normalize_tool(update);
            self.tools.insert(tool_id.clone(), name.clone());
            self.tool_use(io, &tool_id, &name, inp.clone());
            if name == "Agent" {
                self.subagents.started(io, &tool_id, &inp);
            }
        }
        if matches!(update.status.as_deref(), Some("completed" | "failed")) {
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
            let failed = update.status.as_deref() == Some("failed");
            let message = ToolResults::one(tool_id.clone(), ToolContent::Text(output), failed);
            crate::agentmsg::out::emit(
                io,
                Out::User {
                    parent_tool_use_id: None,
                    message,
                },
            );
            self.tools.remove(&tool_id);
        }
    }

    fn updated(&mut self, io: &mut Io, params: UpdateParams) {
        if self.thread.is_none() || params.session_id != self.thread {
            return;
        }
        let update = params.update;
        let kind = update.session_update.as_str();
        if matches!(
            kind,
            "agent_message_chunk" | "agent_thought_chunk" | "tool_call" | "tool_call_update"
        ) {
            self.said_unprompted(&update);
        }
        match kind {
            "agent_message_chunk" => self.text(io, &update, false),
            "agent_thought_chunk" => self.text(io, &update, true),
            "tool_call" | "tool_call_update" => self.tool(io, &update),
            "config_option_update" => self.set_config(io, update.config_options),
            "usage_update" => {
                let usage = ContextUsage {
                    total_tokens: Some(update.used),
                    max_tokens: Some(update.size.map(Number::from)),
                    show_without_limit: Some(true),
                    ..Default::default()
                };
                self.context_usage = Some(usage.clone());
                crate::agentmsg::out::emit(io, Out::System(System::CodexContext { usage }));
                let cost = update.cost.unwrap_or_default();
                if let (Some(used), Some(size)) = (update.used, update.size)
                    && let Err(e) = baude_accounts::note_antigravity_usage(
                        &self.profile,
                        self.thread.as_deref().unwrap_or(""),
                        used,
                        size,
                        cost.amount,
                        cost.currency.as_deref(),
                    )
                {
                    let text = format!(
                        "Antigravity usage could not be saved: {}",
                        crate::accounts::said(&e)
                    );
                    crate::agentmsg::out::emit(io, Out::Stderr { text });
                }
            }
            _ => {}
        }
    }

    fn asked(&mut self, io: &mut Io, rid: RpcId, params: PermissionParams) {
        let tool = params.tool_call;
        let options = params.options;
        if self.mode == "bypassPermissions" || self.auto_allowed(&tool) {
            let choice = options
                .iter()
                .find(|o| o.kind == "allow_once")
                .or_else(|| options.iter().find(|o| o.kind == "allow_always"));
            if let Some(choice) = choice {
                return self.permit(io, rid, Some(&choice.option_id));
            }
        }
        let key = rid.key();
        self.asks.retain(|(k, _, _)| *k != key);
        self.asks.push((key, rid.clone(), options));
        let (name, inp) = normalize_tool(&tool);
        let request = CanUseTool {
            subtype: "can_use_tool",
            tool_name: name,
            input: inp,
            tool_use_id: tool.tool_call_id,
        };
        crate::agentmsg::out::emit(
            io,
            Out::ControlRequest {
                request_id: Some(rid),
                request,
            },
        );
    }

    fn decide(&mut self, io: &mut Io, rid: &HeadId, allowed: bool) {
        let Some(rid) = rid else { return };
        let key = rid.key();
        let (rid, options) = match self.asks.iter().position(|(k, _, _)| *k == key) {
            Some(i) => {
                let (_, rid, options) = self.asks.remove(i);
                (rid, options)
            }
            None => (rid.clone(), vec![]),
        };
        let kinds: &[&str] = if allowed {
            &["allow_once", "allow_always"]
        } else {
            &["reject_once", "reject_always"]
        };
        let choice = options.iter().find(|o| kinds.contains(&o.kind.as_str()));
        self.permit(io, rid, choice.map(|c| c.option_id.as_str()));
    }

    fn request(&mut self, io: &mut Io, rid: &HeadId, request: HeadRequest) {
        match request.subtype.as_deref() {
            Some("get_context_usage") => {
                let usage = self
                    .context_usage
                    .clone()
                    .map_or(Answer::Empty {}, Answer::Usage);
                self.reply(io, rid, Ok(usage))
            }
            Some("get_settings") => self.reply(
                io,
                rid,
                Ok(Answer::Settings {
                    applied: self.applied(),
                }),
            ),
            Some("interrupt") => {
                if self.own_turn.is_some() {
                    // (agy's own: no prompt to cancel, so over now)
                    self.cancel(io);
                    self.reply(io, rid, Ok(Answer::Running { running: true }));
                    return self.own_turn_quiet(io, true);
                }
                if self.turn {
                    for (_, ask, _) in std::mem::take(&mut self.asks) {
                        self.permit(io, ask, None);
                    }
                    self.cancel(io);
                }
                self.reply(io, rid, Ok(Answer::Running { running: self.turn }));
            }
            Some("set_model")
                if request
                    .model
                    .as_deref()
                    .unwrap_or("")
                    .starts_with("antigravity/") =>
            {
                self.model = request.model.unwrap_or_default();
                self.select_model(io, Some(rid.clone()));
            }
            Some("set_permission_mode") => {
                let wanted = told(&request.mode).unwrap_or("default").to_owned();
                if self.unoffered(&wanted).is_some() {
                    return self.reply(
                        io,
                        rid,
                        Err("Antigravity does not support that permission mode"),
                    );
                }
                let native = native(&wanted).unwrap();
                let params = SetModeParams {
                    session_id: self.thread.clone(),
                    mode_id: native,
                };
                self.rpc(
                    io,
                    "session/set_mode",
                    params,
                    Then::SetMode(Some((rid.clone(), wanted))),
                );
            }
            Some("apply_flag_settings") => self.reply(io, rid, Ok(Answer::Empty {})),
            subtype => {
                let error = format!(
                    "Antigravity backend does not support {}",
                    subtype.unwrap_or("None")
                );
                self.reply(io, rid, Err(&error))
            }
        }
    }

    fn answered(&mut self, io: &mut Io, rid: u64, line: &str, error: Option<RpcError>) {
        let Some(then) = self.pending.remove(&rid) else {
            return;
        };
        let error = error.map(|e| {
            told(&e.message)
                .unwrap_or("Antigravity request failed")
                .to_owned()
        });
        match (then, error) {
            (Then::Initialized, None) => self.initialized(io, result(line)),
            (Then::Opened | Then::Unknown(_), None) => self.opened(io, result(line)),
            (Then::Unknown(fresh), Some(_)) => {
                // (a session this agy has never seen or has dropped: a new one, the message still sent)
                self.resume = None;
                self.rpc(io, "session/new", fresh, Then::Opened);
            }
            (Then::SetMode(None), None) => self.select_model(io, None),
            (Then::SetMode(Some((for_rid, wanted))), None) => {
                self.mode = wanted;
                self.reply(io, &for_rid, Ok(Answer::Empty {}));
            }
            (Then::SetMode(Some((for_rid, _))), Some(e)) => self.reply(io, &for_rid, Err(&e)),
            (Then::Model(for_rid, by_config), None) => {
                if by_config {
                    let set: ConfigSet = result(line);
                    let options = if set.config_options.is_empty() {
                        self.config.clone()
                    } else {
                        set.config_options
                    };
                    self.set_config(io, options);
                }
                self.model_done(io, for_rid, None);
            }
            (Then::Model(for_rid, _), Some(e)) => self.model_done(io, for_rid, Some(e)),
            (Then::Prompt(_), None) => {
                let reason = result::<PromptOver>(line).stop_reason;
                let error = reason
                    .as_deref()
                    .filter(|r| !matches!(*r, "end_turn" | "cancelled"))
                    .map(str::to_owned);
                self.prompt_over(io, rid, error, reason.as_deref() == Some("cancelled"));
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
        let params = InitializeParams {
            protocol_version: 1,
            client_capabilities: ClientCapabilities {
                fs: FsCapabilities {
                    read_text_file: false,
                    write_text_file: false,
                },
                terminal: false,
            },
            client_info: ClientInfo {
                name: "baude",
                title: "Baude",
                version: "1",
            },
        };
        self.rpc(io, "initialize", params, Then::Initialized);
    }

    fn out(&mut self, line: &str, io: &mut Io) {
        let Ok(msg) = serde_json::from_str::<Incoming>(line) else {
            if !line.trim().is_empty() {
                crate::agentmsg::out::emit(
                    io,
                    Out::Stderr {
                        text: line.trim().to_owned(),
                    },
                );
            }
            return;
        };
        let rid = msg.id;
        match msg.method.filter(|m| !m.is_empty()) {
            Some(method) => match (method.as_str(), rid) {
                ("session/update", _) => self.updated(io, params(line)),
                ("session/request_permission", Some(rid)) => self.asked(io, rid, params(line)),
                (_, Some(rid)) => self.answer(
                    io,
                    rid,
                    Refused {
                        error: RpcErrorOut {
                            code: -32601,
                            message: format!("Unsupported Antigravity request: {method}"),
                        },
                    },
                ),
                (_, None) => {}
            },
            None => {
                if let Some(RpcId::Num(rid)) = rid
                    && let Ok(rid) = u64::try_from(rid)
                {
                    self.answered(io, rid, line, msg.error);
                }
            }
        }
        self.rewake(io);
    }

    // (agent.rs's Wire: a head's message handed as JSON)
    /// (any JSON: agy's own, passed on unread / Claude Code's stream-json as the host sends it)
    fn input(&mut self, msg: Value, io: &mut Io) {
        // (a head's message: what's not one of these is passed over)
        match serde_json::from_value::<HeadIn>(msg).unwrap_or(HeadIn::Other) {
            HeadIn::User(msg) => {
                if self.turn && !self.prompts.is_empty() {
                    self.steer(io, msg);
                } else {
                    self.inputs.push_back(msg);
                    self.advance(io);
                }
            }
            HeadIn::ControlResponse { response } => self.decide(
                io,
                &response.request_id,
                response.response.behavior.as_deref() == Some("allow"),
            ),
            HeadIn::ControlRequest {
                request_id,
                request,
            } => self.request(io, &request_id, request),
            HeadIn::Other => {}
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
            self.subagents.poll(io, thread.as_deref());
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
) -> (bool, Vec<Choice>) {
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
    crate::platform::detach_std(&mut cmd);
    let mut authed = false;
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
            io.emit.clear();
            if let Some(opened) = wire.opened {
                authed = opened;
                break 'run;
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
        let pid = child.id();
        crate::platform::terminate_group(pid);
        std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(3);
            while Instant::now() < until {
                if let Ok(Some(_)) = child.try_wait() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            crate::platform::kill_group(pid);
            let _ = child.kill();
            let _ = child.wait();
        });
    }
    let _ = std::fs::remove_dir_all(&folder);
    (authed, model_options(&wire.config))
}

fn tempfile_dir() -> std::io::Result<PathBuf> {
    let dir = std::env::temp_dir().join(format!("baude-antigravity-{}", &new_id()[..8]));
    std::fs::create_dir(&dir)?;
    Ok(dir)
}

// ---- the catalog: each account's models, and whether the CLI's own sign-in is signed in (server.py's)

#[derive(Default)]
struct Catalogs {
    by_profile: HashMap<String, Vec<Choice>>,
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
pub(crate) fn catalog(profile: Option<&str>) -> Vec<Choice> {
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
        if let Ok(rt) = tokio::runtime::Handle::try_current() {
            rt.spawn_blocking(move || refresh(&exe, &p));
        } else {
            let _ = std::thread::Builder::new()
                .name("agy-models".into())
                .spawn(move || refresh(&exe, &p));
        }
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
        catalog(Some(profile));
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
        catalog(Some(profile));
    }
}

/// What a chat's agy said its account's models are (its session's config). Whether that's news (heads told: the
/// caller holds the host).
/// (any JSON: agy's own, passed on unread / Claude Code's stream-json as the host sends it)
pub(crate) fn model_update(choices: Vec<Value>, profile: &str) -> bool {
    // (as accounts.rs reads them off the chat's _agy_models message, JSON: decoded here)
    let choices: Vec<Choice> = choices
        .into_iter()
        .filter_map(|c| serde_json::from_value(c).ok())
        .collect();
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn start(model: &str) -> AgyWire {
        wire(
            Start {
                cwd: "/w".into(),
                model: model.into(),
                resume: None,
                mode: "default".into(),
                instructions: Some("be brief".into()),
                profile: String::new(),
                home: Some("/tmp/agy-test-home".into()),
                servers: mcp_servers(
                    &serde_json::from_value(json!({"t": {"command": "x", "args": ["a"], "env": {"K": "1"}}, "none": {}}))
                        .unwrap(),
                ),
                allowed_tools: vec![],
            },
            Some("/tmp/agy-test-home"),
        )
    }

    fn said(w: &mut AgyWire, io: &mut Io, line: Value) {
        w.out(&line.to_string(), io);
    }

    #[test]
    fn settings_controls_at_the_agent_boundary() {
        let mut adapter = start("antigravity/gemini-4-neon");
        for kind in ["apply_flag_settings", "mcp_set_servers", "update_environment_variables"] {
            let mut io = Io::default();
            let request = json!({"type":"control_request","request_id":"settings","request":{
                "subtype":kind,"settings":{"effortLevel":"low"}}});
            adapter.input(request, &mut io);
            let result = if kind == "apply_flag_settings" { "success" } else { "error" };
            assert_eq!(io.emit[0]["response"]["subtype"], result, "{kind}: {:?}", io.emit);
            assert!(io.write.is_empty());
        }
    }

    #[test]
    fn a_session_opens_and_a_turn_runs() {
        let mut w = start("antigravity/gemini-4-neon");
        let mut io = Io::default();
        w.start(&mut io);
        assert_eq!(
            io.write.remove(0),
            json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": 1,
                "clientCapabilities": {"fs": {"readTextFile": false, "writeTextFile": false}, "terminal": false},
                "clientInfo": {"name": "baude", "title": "Baude", "version": "1"}}})
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1,
            "agentInfo": {"version": "1.6.0"}, "agentCapabilities": {"sessionCapabilities": {"systemPrompt": {}}}}}),
        );
        assert_eq!(
            io.write.remove(0),
            json!({"jsonrpc": "2.0", "id": 2, "method": "session/new", "params": {"cwd": "/w",
                "mcpServers": [{"name": "t", "command": "x", "args": ["a"], "env": [{"name": "K", "value": "1"}]}],
                "systemPrompt": {"mode": "append", "content": [{"type": "text", "text": "be brief"}]}}})
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 2, "result": {"sessionId": "s1",
            "configOptions": [{"id": "model", "type": "select", "options": [
                {"options": [{"value": "gemini-4-neon", "name": "Neon"}, {"value": "gemini-4-neon"}]},
                {"value": "flash", "description": "fast"}]}],
            "modes": {"currentModeId": "default", "availableModes": [{"id": "default"}]}}}),
        );
        let models = io.emit.iter().find(|e| e["type"] == "_agy_models").unwrap();
        assert_eq!(
            models["choices"],
            json!([{"value": "antigravity/default", "displayName": "Antigravity (default model)"},
                {"value": "antigravity/gemini-4-neon", "resolvedModel": "gemini-4-neon", "displayName": "Neon", "description": ""},
                {"value": "antigravity/flash", "resolvedModel": "flash", "displayName": "flash", "description": "fast"}])
        );
        assert_eq!(
            io.write.remove(0),
            json!({"jsonrpc": "2.0", "id": 3, "method": "session/set_config_option",
                "params": {"sessionId": "s1", "configId": "model", "value": "gemini-4-neon"}})
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 3, "result": {}}),
        );
        assert_eq!(w.opened, Some(true));
        let ready = io
            .emit
            .iter()
            .find(|e| e["type"] == "control_response")
            .unwrap();
        assert_eq!(ready["response"]["subtype"], "success");
        io.emit.clear();
        w.input(json!({"type": "user", "message": {"role": "user", "content": [{"type": "text", "text": "hi"},
            {"type": "image", "source": {"type": "base64", "data": "AA=="}}]}}), &mut io);
        assert_eq!(
            io.write.remove(0),
            json!({"jsonrpc": "2.0", "id": 4, "method": "session/prompt", "params": {"sessionId": "s1", "prompt": [
                {"type": "text", "text": "hi"}, {"type": "image", "data": "AA==", "mimeType": "image/png"}]}})
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1",
            "update": {"sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "hello"}}}}),
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1",
            "update": {"sessionUpdate": "tool_call", "toolCallId": "t1", "title": "web_search", "rawInput": {"q": "x"},
                "status": "completed", "content": [{"type": "content", "content": {"type": "text", "text": "found"}}]}}}),
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": "s1",
            "update": {"sessionUpdate": "usage_update", "used": 10, "size": 100}}}),
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 4, "result": {"stopReason": "end_turn"}}),
        );
        let types: Vec<&str> = io
            .emit
            .iter()
            .map(|e| e["type"].as_str().unwrap())
            .collect();
        assert_eq!(
            types,
            [
                "stream_event",
                "stream_event",
                "stream_event",
                "assistant",
                "assistant",
                "user",
                "system",
                "result"
            ]
        );
        assert_eq!(io.emit[4]["message"]["content"][0]["name"], "WebSearch");
        assert_eq!(io.emit[5]["message"]["content"][0]["content"], "found");
        assert_eq!(
            io.emit[6]["usage"],
            json!({"totalTokens": 10, "maxTokens": 100, "showWithoutLimit": true})
        );
        assert_eq!(io.emit[7]["result"], "hello");
        assert_eq!(io.emit[7]["subtype"], "success");
    }

    #[test]
    fn permissions_are_asked_and_answered() {
        let mut w = start("antigravity/default");
        let mut io = Io::default();
        w.thread = Some("s1".into());
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": "p1", "method": "session/request_permission", "params": {
            "sessionId": "s1", "toolCall": {"toolCallId": "t2", "title": "run", "rawInput": "ls"},
            "options": [{"kind": "allow_once", "optionId": "yes"}, {"kind": "reject_once", "optionId": "no"}]}}),
        );
        let ask = io.emit.pop().unwrap();
        assert_eq!(ask["request_id"], "p1");
        assert_eq!(ask["request"]["tool_use_id"], "t2");
        assert_eq!(ask["request"]["input"], json!({"input": "ls"}));
        w.input(crate::sessions::member_denial(&ask["request_id"]), &mut io);
        assert!(!serde_json::to_string(&io.write).unwrap().contains("member supplied text"));
        assert_eq!(
            io.write.pop().unwrap(),
            json!({"jsonrpc": "2.0", "id": "p1", "result": {"outcome": {"outcome": "selected", "optionId": "no"}}})
        );
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 9, "method": "fs/read_text_file", "params": {}}),
        );
        assert_eq!(
            io.write.pop().unwrap(),
            json!({"jsonrpc": "2.0", "id": 9, "error": {"code": -32601,
                "message": "Unsupported Antigravity request: fs/read_text_file"}})
        );
        w.input(json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "rewind"}}), &mut io);
        assert_eq!(
            io.emit.pop().unwrap()["response"]["error"],
            "Antigravity backend does not support rewind"
        );
        w.turn = true;
        w.input(json!({"type": "control_request", "request_id": "r2", "request": {"subtype": "interrupt"}}), &mut io);
        assert_eq!(
            io.write.pop().unwrap(),
            json!({"jsonrpc": "2.0", "method": "session/cancel", "params": {"sessionId": "s1"}})
        );
    }

    #[test]
    fn an_old_agy_or_an_error_says_why() {
        let mut w = start("antigravity/default");
        let mut io = Io::default();
        w.start(&mut io);
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 1, "result": {"protocolVersion": 1, "agentInfo": {"version": "1.4.9"}}}),
        );
        assert_eq!(w.opened, Some(false));
        let failed = io
            .emit
            .iter()
            .find(|e| e["type"] == "control_response")
            .unwrap();
        assert_eq!(
            failed["response"]["error"],
            "Antigravity 1.4.9 cannot serve Baude; update agy to 1.5.1 or later"
        );
        let mut w = start("antigravity/default");
        let mut io = Io::default();
        w.start(&mut io);
        said(
            &mut w,
            &mut io,
            json!({"jsonrpc": "2.0", "id": 1, "error": {"code": -32000, "message": "Authentication required"}}),
        );
        let failed = io
            .emit
            .iter()
            .find(|e| e["type"] == "control_response")
            .unwrap();
        assert_eq!(failed["response"]["error"], "Authentication required");
        assert!(io.kill);
    }

    #[test]
    fn attachments_it_cant_send_are_refused() {
        let blocks: UserContent = serde_json::from_value(json!([{"type": "document"}])).unwrap();
        assert_eq!(
            content_blocks(Some(&blocks)).unwrap_err(),
            "Antigravity cannot send a document attachment"
        );
        let image: UserContent =
            serde_json::from_value(json!([{"type": "image", "source": {"type": "url"}}])).unwrap();
        assert_eq!(
            content_blocks(Some(&image)).unwrap_err(),
            "Antigravity images must contain base64 data"
        );
        assert_eq!(
            content_blocks(None).unwrap(),
            vec![PromptBlock::Text {
                text: String::new()
            }]
        );
    }
}
