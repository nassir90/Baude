//! Codex's App Server (baudelib/codex.py, with rpcsession.py's JSON-RPC): a chat's Codex thread spoken to over stdio
//! and said as Claude Code's stream-json (CodexWire, an agent.rs Wire), its model list (list_models, the catalog
//! hello lists), and a ChatGPT plan's quota (rate_limits: usage, and when a limit that stopped a turn resets).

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

fn truthy(v: &Value) -> bool {
    crate::state::truthy(v)
}

/// A value as Python's str() says it, for a str its text.
fn said(v: &Value) -> String {
    crate::text::str_of(v)
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Manual and automatic review use the same workspace sandbox; writable: folders it may write besides its own
/// (a Bot's memory's), a turn's (a thread's are its config's: writable_config).
pub(crate) fn permission_params(
    mode: &str,
    turn: bool,
    read_only: bool,
    writable: &[String],
) -> Map<String, Value> {
    let mut params = Map::new();
    if read_only {
        params.insert("approvalPolicy".into(), json!("on-request"));
        params.insert("approvalsReviewer".into(), json!("user"));
        if turn {
            params.insert(
                "sandboxPolicy".into(),
                json!({"type": "readOnly", "networkAccess": false}),
            );
        } else {
            params.insert("sandbox".into(), json!("read-only"));
        }
        return params;
    }
    let full = mode == "bypassPermissions";
    params.insert(
        "approvalPolicy".into(),
        json!(if full { "never" } else { "on-request" }),
    );
    params.insert(
        "approvalsReviewer".into(),
        json!(if mode == "auto" {
            "auto_review"
        } else {
            "user"
        }),
    );
    if !turn {
        params.insert(
            "sandbox".into(),
            json!(if full {
                "danger-full-access"
            } else {
                "workspace-write"
            }),
        );
    } else if full {
        params.insert("sandboxPolicy".into(), json!({"type": "dangerFullAccess"}));
    } else {
        params.insert(
            "sandboxPolicy".into(),
            json!({"type": "workspaceWrite", "writableRoots": writable, "networkAccess": false,
                   "excludeTmpdirEnvVar": false, "excludeSlashTmp": false}),
        );
    }
    params
}

/// A thread's config (thread/start's, thread/resume's) for the folders it may write besides its own
/// (permission_params's writable): only where it writes in a workspace sandbox.
pub(crate) fn writable_config(
    mode: &str,
    writable: &[String],
    read_only: bool,
) -> Map<String, Value> {
    let mut config = Map::new();
    if !(read_only || writable.is_empty() || mode == "bypassPermissions") {
        config.insert(
            "sandbox_workspace_write".into(),
            json!({"writable_roots": writable}),
        );
    }
    config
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

/// (level, target, fields) of one line of Codex's tracing log, JSON or plain text (its message, without the
/// error= its field's named), or None for any other line.
fn log_record(line: &str) -> Option<(String, String, Map<String, Value>)> {
    let Ok(record) = serde_json::from_str::<Value>(line) else {
        let m = PLAIN_LOG.captures(strip(line))?;
        let message = m[3].strip_prefix("error=").unwrap_or(&m[3]);
        let mut fields = Map::new();
        fields.insert("message".into(), json!(message));
        return Some((m[1].to_owned(), m[2].to_owned(), fields));
    };
    let level = said(record.get("level").unwrap_or(&json!(""))).to_uppercase();
    if !record.is_object() || !LEVELS.contains(&level.as_str()) {
        return None;
    }
    let target = said(record.get("target").unwrap_or(&json!("")));
    Some((
        level,
        target,
        record["fields"].as_object().cloned().unwrap_or_default(),
    ))
}

/// An error message on one line: an HTTP error's JSON body down to its own message, cut to a sentence's size.
pub(crate) fn plain(message: &str, limit: usize) -> String {
    let mut message = message.to_owned();
    if let Some((head, body)) = message.split_once(": {")
        && let Ok(parsed) = serde_json::from_str::<Value>(&format!("{{{body}"))
        && let Some(error) = parsed.as_object().and_then(|o| o.get("error"))
    {
        let inner = if error.is_object() {
            error.get("message").cloned().unwrap_or(Value::Null)
        } else {
            error.clone()
        };
        if let Some(inner) = inner.as_str().filter(|s| !strip(s).is_empty()) {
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
    let Some((level, target, mut fields)) = log_record(line) else {
        return Some(("raw", line.to_owned()));
    };
    if continues(line) {
        let message = said(fields.get("message").unwrap_or(&json!("")));
        fields.insert(
            "message".into(),
            json!(rstrip(&message).trim_end_matches(':')),
        );
    }
    let message = said(fields.get("message").unwrap_or(&json!("")));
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
            .map(|(k, v)| format!("{k}={}", python_str(v)))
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

/// A value as an f-string says it (a dict's or list's repr).
fn python_str(v: &Value) -> String {
    if v.is_string() {
        said(v)
    } else {
        crate::text::json_str(v)
    }
}

// (a TokenUsageBreakdown's: its inputTokens has its cached and cache-written ones in it, its outputTokens its
// reasoning)
const USED: [&str; 4] = [
    "inputTokens",
    "cachedInputTokens",
    "cacheWriteInputTokens",
    "outputTokens",
];

fn tokens(v: &Value) -> i64 {
    v.as_i64()
        .or_else(|| v.as_f64().map(|f| f as i64))
        .unwrap_or(0)
}

/// A turn's tokens, the thread's totals before it (before) and after (now), in a Claude Code result's usage's
/// shape: input not read from a cache or written to it apart from those that were.
pub(crate) fn turn_usage(
    before: Option<&Map<String, Value>>,
    now: Option<&Map<String, Value>>,
) -> Value {
    let d = |k: &str| match now {
        Some(now) if !now.is_empty() => {
            (now.get(k).map_or(0, tokens) - before.and_then(|b| b.get(k)).map_or(0, tokens)).max(0)
        }
        _ => 0,
    };
    json!({"input_tokens": (d("inputTokens") - d("cachedInputTokens") - d("cacheWriteInputTokens")).max(0),
           "cache_read_input_tokens": d("cachedInputTokens"),
           "cache_creation_input_tokens": d("cacheWriteInputTokens"), "output_tokens": d("outputTokens")})
}

/// A user message's content as a turn's input (Codex's UserInput items), or why it can't be one.
pub(crate) fn user_input(content: &Value) -> Result<Vec<Value>, String> {
    let blocks = match content {
        Value::String(s) => vec![json!({"type": "text", "text": s})],
        Value::Array(a) => a.clone(),
        _ => return Err("Codex input must be text or a list of content blocks".into()),
    };
    let mut items = vec![];
    for block in &blocks {
        if !block.is_object() {
            return Err("Invalid Codex content block".into());
        }
        let kind = &block["type"];
        if kind == "text" && block["text"].is_string() {
            items.push(json!({"type": "text", "text": block["text"], "text_elements": []}));
        } else if kind == "image" {
            let source = &block["source"];
            if !source.is_object()
                || source["type"] != "base64"
                || !source["media_type"].is_string()
                || !source["data"].is_string()
            {
                return Err("Codex images must have a base64 source".into());
            }
            items.push(json!({"type": "image", "url": format!("data:{};base64,{}", said(&source["media_type"]), said(&source["data"]))}));
        } else {
            let kind = block.get("type").map_or("None".to_owned(), python_str);
            return Err(format!(
                "Codex does not support {kind} attachments in Baude"
            ));
        }
    }
    Ok(items)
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

fn text_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}

/// One-line summary for a Codex commandExecution item or approval request.
pub(crate) fn command_summary(item: &Value) -> String {
    let reason = strip(text_of(item, "reason"));
    if !reason.is_empty() {
        return strip(crate::text::splitlines(reason)[0]).to_owned();
    }
    let mut parts: Vec<String> = vec![];
    for act in item["commandActions"].as_array().into_iter().flatten() {
        if !act.is_object() {
            continue;
        }
        let line = match act["type"].as_str() {
            Some("read") => {
                let target = strip(if truthy(&act["path"]) {
                    text_of(act, "path")
                } else {
                    text_of(act, "name")
                });
                if target.is_empty() {
                    "Read file".to_owned()
                } else {
                    format!("Read {target}")
                }
            }
            Some("listFiles") => {
                let target = strip(text_of(act, "path"));
                if target.is_empty() {
                    "List files".to_owned()
                } else {
                    format!("List {target}")
                }
            }
            Some("search") => {
                let (q, p) = (strip(text_of(act, "query")), strip(text_of(act, "path")));
                match (q.is_empty(), p.is_empty()) {
                    (false, false) => format!("Search {q} in {p}"),
                    (false, true) => format!("Search {q}"),
                    (true, false) => format!("Search {p}"),
                    (true, true) => "Search".to_owned(),
                }
            }
            _ => unwrap_shell(text_of(act, "command")),
        };
        if !line.is_empty() && !parts.contains(&line) {
            parts.push(line);
        }
    }
    if !parts.is_empty() {
        return parts.join("; ");
    }
    unwrap_shell(text_of(item, "command"))
}

/// An item that's a tool call: (its Claude Code name, its input, its result's content).
fn tool(item: &Value) -> Option<(String, Value, Value)> {
    match item["type"].as_str()? {
        "commandExecution" => {
            let mut inp = json!({"command": item.get("command").cloned().unwrap_or(json!("")), "cwd": item.get("cwd").cloned().unwrap_or(Value::Null)});
            let desc = command_summary(item);
            if !desc.is_empty() {
                inp["description"] = json!(desc);
            }
            let out = if truthy(&item["aggregatedOutput"]) {
                item["aggregatedOutput"].clone()
            } else {
                json!("")
            };
            Some(("Bash".into(), inp, out))
        }
        "fileChange" => {
            let out = if truthy(&item["status"]) {
                item["status"].clone()
            } else {
                json!("")
            };
            Some((
                "Codex file changes".into(),
                json!({"changes": item.get("changes").cloned().unwrap_or(json!([]))}),
                out,
            ))
        }
        "mcpToolCall" => {
            let args = if truthy(&item["arguments"]) {
                item["arguments"].clone()
            } else {
                json!({})
            };
            Some((
                format!("mcp__{}__{}", said(&item["server"]), said(&item["tool"])),
                args,
                mcp_output(item),
            ))
        }
        _ => None,
    }
}

fn dumps(v: &Value) -> String {
    serde_json::to_string(v).unwrap_or_default()
}

/// An MCP tool call's result as its tool_result's content, as Claude Code's is: its text and pictures as blocks of
/// their own (a screenshot a picture, not its base64 in a JSON string); an error, its message.
fn mcp_output(item: &Value) -> Value {
    let error = &item["error"];
    if truthy(error) {
        if error.is_object() {
            return if truthy(&error["message"]) {
                error["message"].clone()
            } else {
                json!(dumps(error))
            };
        }
        return json!(said(error));
    }
    let empty = json!({});
    let result = if item["result"].is_object() {
        &item["result"]
    } else {
        &empty
    };
    let mut blocks = vec![];
    for c in result["content"].as_array().into_iter().flatten() {
        if !c.is_object() {
            continue;
        }
        if c["type"] == "text" {
            blocks.push(json!({"type": "text", "text": if truthy(&c["text"]) { said(&c["text"]) } else { String::new() }}));
        } else if c["type"] == "image" && c["data"].is_string() {
            let kind = if truthy(&c["mimeType"]) {
                c["mimeType"].clone()
            } else {
                json!("image/png")
            };
            blocks.push(json!({"type": "image", "source": {"type": "base64", "media_type": kind, "data": c["data"]}}));
        } else {
            blocks.push(json!({"type": "text", "text": dumps(c)}));
        }
    }
    if !blocks.is_empty() {
        return Value::Array(blocks);
    }
    json!(dumps(result.get("structuredContent").unwrap_or(result)))
}

// ---- the model catalog (models.py's codex_choices and codex_effort; server.py's codex_models)

pub(crate) fn default_choice() -> Value {
    json!({"value": "codex/default", "displayName": "Codex (default model)"})
}

/// The visible Codex catalog as Baude's model picker has it.
pub(crate) fn choices(entries: &[Value]) -> Vec<Value> {
    let mut choices = vec![];
    let mut seen = HashSet::new();
    for entry in entries {
        let id = if truthy(&entry["model"]) {
            &entry["model"]
        } else {
            &entry["id"]
        };
        let Some(id) = id.as_str().filter(|id| !id.is_empty() && *id != "default") else {
            continue;
        };
        if seen.contains(id) || truthy(&entry["hidden"]) {
            continue;
        }
        seen.insert(id.to_owned());
        let levels: Vec<Value> = entry["supportedReasoningEfforts"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|o| truthy(&o["reasoningEffort"]))
            .map(|o| o["reasoningEffort"].clone())
            .collect();
        let mut name = if truthy(&entry["displayName"]) {
            said(&entry["displayName"])
        } else {
            id.to_owned()
        };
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
        choices.push(json!({
            "value": format!("codex/{id}"), "resolvedModel": id, "displayName": name,
            "description": if truthy(&entry["description"]) { entry["description"].clone() } else { json!("") },
            "supportsEffort": !levels.is_empty(), "supportedEffortLevels": levels,
            "defaultEffort": entry.get("defaultReasoningEffort").cloned().unwrap_or(Value::Null),
            "isDefault": truthy(&entry["isDefault"]),
        }));
    }
    let alias = match choices.iter().find(|c| c["isDefault"] == true) {
        Some(default) => {
            let mut alias = default.clone();
            alias["value"] = json!("codex/default");
            alias["displayName"] = json!("Codex (default model)");
            alias
        }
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

/// The selected model's own effort default where a prior setting doesn't apply.
pub(crate) fn effort(catalog: &[Value], value: &str, effort: Option<String>) -> Option<String> {
    let Some(choice) = catalog
        .iter()
        .find(|m| m["value"] == value)
        .filter(|c| truthy(&c["resolvedModel"]))
    else {
        return effort;
    };
    let levels = choice["supportedEffortLevels"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    if effort
        .as_ref()
        .is_some_and(|e| levels.iter().any(|l| l == e.as_str()))
    {
        return effort;
    }
    if levels.is_empty() {
        None
    } else {
        choice["defaultEffort"].as_str().map(str::to_owned)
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
    by_profile: HashMap<String, Vec<Value>>,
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

/// A short-lived App Server: initialized, one exchange run through `talk`, then killed.
struct OneOff {
    child: std::process::Child,
    stdin: Option<std::process::ChildStdin>,
    lines: std::sync::mpsc::Receiver<Option<Value>>,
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
                if let Ok(v) = serde_json::from_str::<Value>(&line)
                    && v.is_object()
                    && tx.send(Some(v)).is_err()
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

    fn write(&mut self, v: &Value) {
        if let Some(stdin) = self.stdin.as_mut() {
            let mut line = serde_json::to_vec(v).unwrap();
            line.push(b'\n');
            if std::io::Write::write_all(stdin, &line).is_err() {
                self.stdin = None;
            }
        }
    }

    /// method asked, and its answer waited for till deadline: Ok(result), Err((its error's code, message)), or the
    /// App Server gone (its exit code) / the wait over (None).
    fn rpc(&mut self, method: &str, params: Value, deadline: Instant) -> Result<Value, Fail> {
        self.ids += 1;
        let id = self.ids;
        self.write(&json!({"id": id, "method": method, "params": params}));
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.lines.recv_timeout(left) {
                Ok(Some(msg)) => {
                    if msg.get("method").is_some_and(truthy) {
                        if let Some(rid) = msg.get("id").filter(|r| !r.is_null()) {
                            self.write(&json!({"id": rid, "error": {"code": -32601, "message": format!("Unsupported Codex request: {}", said(&msg["method"]))}}));
                        }
                        continue;
                    }
                    if msg["id"] != id {
                        continue;
                    }
                    if let Some(error) = msg.get("error") {
                        let e = error.as_object().cloned().unwrap_or_default();
                        let message = e
                            .get("message")
                            .filter(|m| truthy(m))
                            .map_or("Codex request failed".to_owned(), said);
                        return Err(Fail::Said(e.get("code").and_then(Value::as_i64), message));
                    }
                    return Ok(msg
                        .get("result")
                        .filter(|r| truthy(r))
                        .cloned()
                        .unwrap_or(json!({})));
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
        self.rpc(
            "initialize",
            json!({"clientInfo": {"name": "baude", "version": "0.1"}}),
            deadline,
        )?;
        self.write(&json!({"method": "initialized"}));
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

/// The visible model catalog, without starting a Codex thread.
pub(crate) fn list_models(
    exe: &Path,
    profile: &str,
    timeout: Duration,
) -> Result<Vec<Value>, String> {
    let deadline = Instant::now() + timeout;
    let mut app = OneOff::start(exe, profile)?;
    let fail = |f: Fail| match f {
        Fail::Said(_, m) => m,
        Fail::Exited(code) => exited(code),
        Fail::Timeout => "Codex model list timed out".to_owned(),
    };
    app.initialize(deadline).map_err(fail)?;
    let (mut entries, mut cursors) = (vec![], HashSet::new());
    let mut params = json!({});
    loop {
        let result = app.rpc("model/list", params, deadline).map_err(fail)?;
        entries.extend(result["data"].as_array().cloned().unwrap_or_default());
        let cursor = &result["nextCursor"];
        if !truthy(cursor) {
            return Ok(entries);
        }
        if !cursors.insert(cursor.to_string()) {
            return Err("Codex model list returned a repeated cursor".into());
        }
        params = json!({"cursor": cursor});
    }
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
    match app.rpc(
        "account/rateLimits/read",
        json!({"excludeResetCreditDetails": true}),
        deadline,
    ) {
        Ok(result) => Ok(result.get("rateLimits").filter(|s| s.is_object()).cloned()),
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
    let auth = std::fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    if auth.is_none() && !profile.is_empty() {
        return Err(LimitsError::SignedOut);
    }
    let tokens = auth_tokens(auth.as_ref());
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

/// auth.json's ChatGPT tokens, if it's signed in with a plan (not an API key) and has an access token.
fn auth_tokens(auth: Option<&Value>) -> Option<Value> {
    auth.filter(|a| a.is_object()).and_then(|auth| {
        if auth["auth_mode"] == "apikey"
            || (truthy(&auth["OPENAI_API_KEY"]) && !truthy(&auth["tokens"]))
        {
            return None;
        }
        let tokens = if truthy(&auth["tokens"]) {
            auth["tokens"].clone()
        } else {
            json!({})
        };
        truthy(&tokens["access_token"]).then_some(tokens)
    })
}

enum Usage {
    Status(u16),
    Other(String),
    Invalid,
}

fn fetch_usage(tokens: &Value, timeout: Duration) -> Result<Option<Value>, Usage> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        .http_status_as_error(false)
        .build()
        .new_agent();
    let mut req = ureq::http::Request::builder()
        .uri("https://chatgpt.com/backend-api/wham/usage")
        .header(
            "Authorization",
            format!("Bearer {}", said(&tokens["access_token"])),
        )
        .header("Accept", "application/json")
        .header("User-Agent", "codex-cli")
        .header("Origin", "https://chatgpt.com")
        .header("Referer", "https://chatgpt.com/");
    if truthy(&tokens["account_id"]) {
        req = req.header("ChatGPT-Account-Id", said(&tokens["account_id"]));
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
    let body: Value = serde_json::from_slice(&body).map_err(|e| Usage::Other(e.to_string()))?;
    usage_snapshot(&body)
}

/// The usage endpoint's answer as a rate-limits snapshot (the App Server's shape), or None for none.
fn usage_snapshot(body: &Value) -> Result<Option<Value>, Usage> {
    if !body.is_object() {
        return Err(Usage::Invalid);
    }
    let limit = [&body["rate_limit"], &body["rate_limits"]]
        .into_iter()
        .find(|l| truthy(l))
        .cloned()
        .unwrap_or(json!({}));
    if !limit.is_object() {
        return Err(Usage::Invalid);
    }
    let mut snapshot = Map::new();
    for (source, target) in [
        ("primary_window", "primary"),
        ("secondary_window", "secondary"),
    ] {
        let window = &limit[source];
        if window.is_object() {
            let seconds = window["limit_window_seconds"].as_i64();
            snapshot.insert(target.into(), json!({"usedPercent": window.get("used_percent").cloned().unwrap_or(Value::Null),
                "windowDurationMins": seconds.map(|s| s.div_euclid(60)), "resetsAt": window.get("reset_at").cloned().unwrap_or(Value::Null)}));
        }
    }
    if truthy(&limit["limit_reached"]) {
        snapshot.insert("rateLimitReachedType".into(), json!("quota"));
    }
    Ok((!snapshot.is_empty()).then_some(Value::Object(snapshot)))
}

// ---- a chat's Codex thread (CodexProc)

/// agent_tools's servers as a Codex thread's mcp_servers config (serversessions.codex_servers): each tool run without
/// asking, as claude's --allowedTools has them, but for the mesh's that run code here (ASKED), asked about as a command
/// is but in full access; chat's and the mesh's given as long as their longest wait. None for none.
pub(crate) fn servers(servers: &Value, mode: &str, asked: &[&str]) -> Option<Value> {
    let servers = servers.as_object().filter(|s| !s.is_empty())?;
    let mut out = Map::new();
    for (name, entry) in servers {
        let mut e = entry.as_object().cloned().unwrap_or_default();
        e.insert("default_tools_approval_mode".into(), json!("approve"));
        if name == "chat" {
            e.insert(
                "tool_timeout_sec".into(),
                json!(crate::tools::chat::WAIT_MAX_S + 60),
            );
        }
        if name == "mesh" {
            e.insert(
                "tool_timeout_sec".into(),
                json!(crate::tools::mesh::WAIT_MAX_S as i64 + 60),
            );
            if self::mode(Some(mode)) != "bypassPermissions" {
                e.insert(
                    "tools".into(),
                    Value::Object(
                        asked
                            .iter()
                            .map(|t| (t.to_string(), json!({"approval_mode": "prompt"})))
                            .collect(),
                    ),
                );
            }
        }
        out.insert(name.clone(), Value::Object(e));
    }
    Some(Value::Object(out))
}

/// What a chat's Codex thread starts with (serversessions.py's CodexProc call).
pub(crate) struct Start {
    pub cwd: String,
    pub model: String,
    pub resume: Option<String>,
    pub effort: Option<String>,
    pub ephemeral: bool,
    pub catalog: Vec<Value>,
    pub mode: String,
    pub recover_empty: bool,
    pub profile: String,
    pub servers: Option<Value>,
    pub instructions: Option<String>,
    pub writable: Vec<String>,
}

enum Pending {
    Initialize,
    Open { resume: bool },
    TurnStart,
    Steer(Value),
    Interrupt,
}

const INIT_RID: &str = "baude_1"; // (the core's initialize: what its answer's for)

pub(crate) struct CodexWire {
    profile: String,
    model: String,
    catalog: Vec<Value>,
    read_only: bool,
    mode: String,
    writable: Vec<String>,
    effort: Option<String>,
    recover_empty: bool,
    params: Map<String, Value>,
    ids: u64,
    pending: HashMap<u64, Pending>,
    asks: HashMap<String, (Value, Value)>, // (its request's id, as text → (that id, its params))
    inputs: VecDeque<Value>,
    context_usage: Value,
    last_text: String,
    streams: HashMap<String, u64>,
    patches: HashMap<String, Value>,
    held: HashMap<String, String>,
    tools: HashSet<String>,
    steers: Vec<Value>,
    indices: u64,
    thread: Option<String>,
    turn: Option<String>,
    starting: bool,
    interrupting: bool,
    limits: Option<Value>,
    limits_at: f64,
    turn_at: f64,
    used_from: Option<Map<String, Value>>,
    used: Option<Map<String, Value>>,
    said: HashMap<String, &'static str>,
    continuing: bool,
    broken: bool,
    completing: Option<Value>, // (a turn's end waiting on its limits being read: stopped_by_limit)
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
    let effort = effort(&start.catalog, &start.model, start.effort.clone());
    let mut params = Map::new();
    params.insert("cwd".into(), json!(start.cwd));
    params.extend(permission_params(&mode, false, read_only, &[]));
    if start.model != "codex/default" {
        params.insert(
            "model".into(),
            json!(start.model.trim_start_matches("codex/")),
        );
    }
    if let Some(resume) = &start.resume {
        params.insert("threadId".into(), json!(resume));
        params.insert("excludeTurns".into(), json!(true));
    } else if start.ephemeral {
        params.insert("ephemeral".into(), json!(true));
    }
    let mut config = Map::new();
    if let Some(servers) = start.servers.as_ref().filter(|s| truthy(s)) {
        config.insert("mcp_servers".into(), servers.clone());
    }
    config.extend(writable_config(&mode, &start.writable, read_only));
    if !config.is_empty() {
        params.insert("config".into(), Value::Object(config));
    }
    if let Some(told) = start.instructions.as_ref().filter(|t| !t.is_empty()) {
        params.insert("developerInstructions".into(), json!(told));
    }
    CodexWire {
        profile: start.profile,
        model: start.model,
        catalog: start.catalog,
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
        context_usage: json!({}),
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

/// A key a Python dict would raise KeyError for, said as it says it.
fn need<'a>(v: &'a Value, key: &str) -> Result<&'a Value, String> {
    v.get(key).ok_or_else(|| format!("missing field {key:?}"))
}

impl CodexWire {
    fn rpc(&mut self, io: &mut Io, method: &str, params: Value, then: Pending) {
        self.ids += 1;
        self.pending.insert(self.ids, then);
        io.write
            .push(json!({"id": self.ids, "method": method, "params": params}));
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
        io.write
            .push(json!({"id": rid, "error": {"code": -32601, "message": message}}));
    }

    fn result(&mut self, io: &mut Io, error: Option<&str>, interrupted: bool, duration: Value) {
        let used = turn_usage(self.used_from.as_ref(), self.used.as_ref());
        self.used_from = None;
        self.used = None;
        let subtype = if interrupted {
            "error_during_execution"
        } else if error.is_some() {
            "error"
        } else {
            "success"
        };
        let duration = if truthy(&duration) {
            duration
        } else {
            json!(0)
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
        self.result(io, Some(error), false, Value::Null);
        io.kill = true;
    }

    fn current_model(&self) -> Option<(String, String)> {
        let mut model = self.model.clone();
        if model == "codex/default" {
            let resolved = self
                .catalog
                .iter()
                .find(|m| m["value"] == model)
                .map(|m| m["resolvedModel"].clone())
                .unwrap_or(Value::Null);
            if !truthy(&resolved) {
                return None;
            }
            model = format!("codex/{}", said(&resolved));
        }
        let id = model.trim_start_matches("codex/").to_owned();
        let name = self
            .catalog
            .iter()
            .find(|m| m["value"] == model.as_str())
            .map(|m| m["displayName"].clone())
            .unwrap_or(Value::Null);
        Some((id.clone(), if truthy(&name) { said(&name) } else { id }))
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
        let resume = self.params.contains_key("threadId");
        let method = if resume {
            "thread/resume"
        } else {
            "thread/start"
        };
        self.rpc(
            io,
            method,
            Value::Object(self.params.clone()),
            Pending::Open { resume },
        );
    }

    fn opened(&mut self, io: &mut Io, result: &Value) -> Result<(), String> {
        let thread = need(need(result, "thread")?, "id")?;
        self.thread = Some(said(thread));
        let model = if truthy(&result["model"]) {
            result["model"].clone()
        } else {
            json!(self.model)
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
        params: &Value,
    ) -> Result<(), String> {
        let thread = params.get("threadId").unwrap_or(&Value::Null);
        if !thread.is_null()
            && (thread.as_str().is_none() || thread.as_str() != self.thread.as_deref())
        {
            if let Some(rid) = rid {
                self.reject(io, &rid, "Request is for a different Codex thread");
            }
            return Ok(());
        }
        if let Some(rid) = rid {
            self.approval(io, method, rid, params);
            return Ok(());
        }
        match method {
            "turn/started" => {
                self.turn = Some(said(need(need(params, "turn")?, "id")?));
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
                let turn = need(params, "turn")?.clone();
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
                    turn.get("durationMs").cloned().unwrap_or(Value::Null),
                    status == "interrupted",
                );
            }
            "account/rateLimits/updated" => {
                let snapshot = params.get("rateLimits").cloned().unwrap_or(Value::Null);
                if snapshot.is_object()
                    && (snapshot["limitId"].is_null() || snapshot["limitId"] == "codex")
                {
                    self.limits = Some(snapshot.clone());
                    self.limits_at = now();
                }
                if snapshot.is_object() && baude_accounts::codex_exhausted(&snapshot) {
                    // (its subscription used up: the host disables it, and stops its chats: accounts.rs)
                    emit(
                        io,
                        "_codex_exhausted",
                        json!({"reset": crate::hostresume::codex_reset(&snapshot), "profile": self.profile}),
                    );
                }
            }
            "thread/tokenUsage/updated" => {
                let usage = if truthy(&params["tokenUsage"]) {
                    params["tokenUsage"].clone()
                } else {
                    json!({})
                };
                if let (Some(total), Some(last)) =
                    (usage["total"].as_object(), usage["last"].as_object())
                {
                    if self.used_from.is_none() {
                        self.used_from = Some(
                            USED.iter()
                                .map(|k| {
                                    (
                                        (*k).to_owned(),
                                        json!(
                                            total.get(*k).map_or(0, tokens)
                                                - last.get(*k).map_or(0, tokens)
                                        ),
                                    )
                                })
                                .collect(),
                        );
                    }
                    self.used = Some(
                        USED.iter()
                            .map(|k| ((*k).to_owned(), json!(total.get(*k).map_or(0, tokens))))
                            .collect(),
                    );
                }
                let used = &usage["last"]["totalTokens"];
                if used.is_i64() || used.is_u64() {
                    self.context_usage = json!({"totalTokens": used, "maxTokens": usage.get("modelContextWindow").cloned().unwrap_or(Value::Null), "showWithoutLimit": true});
                    emit(
                        io,
                        "system",
                        json!({"subtype": "codex_context", "usage": self.context_usage}),
                    );
                }
            }
            "item/agentMessage/delta" => {
                let item = said(need(params, "itemId")?);
                let delta = need(params, "delta")?
                    .as_str()
                    .ok_or("can only concatenate str")?
                    .to_owned();
                self.delta(io, &item, &delta, false);
            }
            "item/started" | "item/completed" => {
                let item = need(params, "item")?.clone();
                self.item(io, &item, method == "item/completed")?;
            }
            "serverRequest/resolved" => {
                if let Some(key) = params.get("requestId").and_then(crate::sessions::ask_key) {
                    self.asks.remove(&key);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// A job reading the plan's limits, where a failed turn's error says a usage limit stopped it and none's been read
    /// since it began (stopped_by_limit's fetch); else the reset's worked out now and None.
    fn stopped_by_limit(&mut self, turn: &Value) -> Option<Box<dyn FnOnce() -> Value + Send>> {
        let said_limit = serde_json::to_string(&turn["error"]["codexErrorInfo"])
            .unwrap_or_default()
            .contains("usageLimitExceeded");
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
                json!({"fresh": fresh})
            }));
        }
        self.reset = reset_of(said_limit, fresh.as_ref());
        None
    }

    fn finish(&mut self, io: &mut Io, error: Option<&str>, duration: Value, interrupted: bool) {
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
            let input = msg
                .get("message")
                .ok_or_else(|| "'message'".to_owned())
                .and_then(|m| m.get("content").ok_or_else(|| "'content'".to_owned()))
                .and_then(user_input);
            let input = match input {
                Ok(input) => input,
                Err(error) => {
                    self.result(io, Some(&error), false, Value::Null);
                    continue;
                }
            };
            let mut params = json!({"threadId": self.thread, "input": input});
            if truthy(&msg["uuid"]) {
                params["clientUserMessageId"] = msg["uuid"].clone();
            }
            if self.model != "codex/default" {
                params["model"] = json!(self.model.trim_start_matches("codex/"));
            } else if let Some(resolved) = self
                .catalog
                .iter()
                .find(|m| m["value"] == self.model.as_str())
                .map(|m| &m["resolvedModel"])
                .filter(|r| truthy(r))
            {
                params["model"] = resolved.clone();
            }
            if let Some(effort) = self.effort.as_ref().filter(|e| !e.is_empty()) {
                params["effort"] = json!(effort);
            }
            params.as_object_mut().unwrap().extend(permission_params(
                &self.mode,
                true,
                self.read_only,
                &self.writable,
            ));
            self.starting = true;
            self.forget(&["error", "raw"]); // (a turn's own: one that comes back on a later turn is said again)
            self.rpc(io, "turn/start", params, Pending::TurnStart);
            return;
        }
    }

    /// A message sent at the turn going on given to it (turn/steer): Codex takes it in as the turn goes on, with no
    /// turn of its own; one the turn's over before it's taken (or that Codex won't take into it) runs as the next
    /// turn.
    fn steer(&mut self, io: &mut Io, msg: Value) {
        let input = msg
            .get("message")
            .and_then(|m| m.get("content"))
            .ok_or(())
            .and_then(|c| user_input(c).map_err(|_| ()));
        let Ok(input) = input else {
            return self.refused(io, msg); // (said as the turn it runs as fails, advance)
        };
        let mut params =
            json!({"threadId": self.thread, "expectedTurnId": self.turn, "input": input});
        if truthy(&msg["uuid"]) {
            params["clientUserMessageId"] = msg["uuid"].clone();
        }
        self.rpc(io, "turn/steer", params, Pending::Steer(msg));
    }

    fn refused(&mut self, io: &mut Io, msg: Value) {
        self.inputs.push_back(msg);
        self.advance(io);
    }

    fn interrupt(&mut self, io: &mut Io) {
        self.interrupting = self.turn.is_none() && (self.starting || !self.inputs.is_empty());
        if let Some(turn) = self.turn.clone() {
            self.rpc(
                io,
                "turn/interrupt",
                json!({"threadId": self.thread, "turnId": turn}),
                Pending::Interrupt,
            );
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

    fn item(&mut self, io: &mut Io, item: &Value, completed: bool) -> Result<(), String> {
        let kind = said(need(item, "type")?);
        let item_id = said(need(item, "id")?);
        match kind.as_str() {
            "agentMessage" | "plan" if completed => {
                if self.held.contains_key(&item_id) {
                    self.delta(io, &item_id, "", true);
                }
                let text = directives(need(item, "text")?.as_str().unwrap_or(""));
                if kind == "agentMessage" {
                    self.last_text = text.clone();
                }
                self.assistant(io, &item_id, json!({"type": "text", "text": text}));
            }
            "reasoning" if completed && truthy(&item["summary"]) => {
                let summary: Vec<String> = item["summary"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(said)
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
            "imageView" if completed => self.view_image(io, &item_id, &item["path"]),
            "webSearch" if completed => {
                let action_query = if item["action"].is_object() {
                    item["action"]["query"].clone()
                } else {
                    json!("")
                };
                let query = [&item["query"], &action_query]
                    .into_iter()
                    .find(|q| truthy(q))
                    .cloned()
                    .unwrap_or(json!(""));
                if self.tools.insert(item_id.clone()) {
                    self.assistant(io, &item_id, json!({"type": "tool_use", "id": item_id, "name": "WebSearch", "input": {"query": query}}));
                }
                let found: Vec<String> = item["results"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|r| r.is_object() && truthy(&r["url"]))
                    .map(|r| {
                        format!(
                            "- [{}]({})",
                            said(if truthy(&r["title"]) {
                                &r["title"]
                            } else {
                                &r["url"]
                            }),
                            said(&r["url"])
                        )
                    })
                    .collect();
                self.tool_result(io, &item_id, json!(found.join("\n")), false);
            }
            _ => {
                if let Some((name, inp, output)) = tool(item) {
                    if kind == "fileChange" && !completed {
                        self.patches
                            .insert(item_id.clone(), need(item, "changes")?.clone());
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
                        let failed = matches!(item["status"].as_str(), Some("failed" | "declined"))
                            || truthy(&item["exitCode"]);
                        self.tool_result(io, &item_id, output, failed);
                    }
                }
            }
        }
        Ok(())
    }

    /// Codex looked at a picture (its imageView): a Read of it, the picture its result, as Claude Code's Read of an
    /// image is; one that can't be read, said so.
    fn view_image(&mut self, io: &mut Io, item_id: &str, path: &Value) {
        let Some(path) = path.as_str() else { return };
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

    fn approval(&mut self, io: &mut Io, method: &str, rid: Value, params: &Value) {
        let meta = &params["_meta"];
        let (name, inp) = if method == "item/commandExecution/requestApproval"
            && truthy(&params["networkApprovalContext"])
        {
            (
                "Codex network access".to_owned(),
                params["networkApprovalContext"].clone(),
            )
        } else if method == "item/commandExecution/requestApproval"
            && truthy(&params["command"])
            && !truthy(&params["additionalPermissions"])
        {
            (
                "Bash".to_owned(),
                json!({"command": params["command"], "cwd": params.get("cwd").cloned().unwrap_or(Value::Null),
                "description": command_summary(params)}),
            )
        } else if method == "item/fileChange/requestApproval"
            && !truthy(&params["grantRoot"])
            && let Some(changes) = params["itemId"].as_str().and_then(|i| self.patches.get(i))
        {
            (
                "Codex file changes".to_owned(),
                json!({"changes": changes, "reason": if truthy(&params["reason"]) { params["reason"].clone() } else { json!("") }}),
            )
        } else if method == "mcpServer/elicitation/request"
            && meta.is_object()
            && meta["codex_approval_kind"] == "mcp_tool_call"
            && meta["tool_name"].is_string()
        {
            // (an MCP tool asked about: Claude Code's name for it, as its own ask's)
            let inp = if meta["tool_params"].is_object() {
                meta["tool_params"].clone()
            } else {
                json!({})
            };
            (
                format!(
                    "mcp__{}__{}",
                    said(params.get("serverName").unwrap_or(&Value::Null)),
                    said(&meta["tool_name"])
                ),
                inp,
            )
        } else {
            return self.reject(io, &rid, &format!("Unsupported Codex request: {method}"));
        };
        if let Some(key) = crate::sessions::ask_key(&rid) {
            self.asks.insert(key, (rid.clone(), params.clone()));
        }
        let tool_use_id = if name == "Bash" {
            params.get("itemId").cloned().unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        emit(
            io,
            "control_request",
            json!({"request_id": rid, "request": {"subtype": "can_use_tool", "tool_name": name,
            "input": inp, "tool_use_id": tool_use_id}}),
        );
    }

    /// At a turn: given it (steer); starting one, kept for it; else a turn of its own (false).
    fn steered(&mut self, io: &mut Io, msg: &Value) -> bool {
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
        if params.get("_meta").is_some() {
            // (an MCP tool's: an elicitation's answer)
            return io
                .write
                .push(json!({"id": rid, "result": {"action": decision, "content": null}}));
        }
        if let Some(available) = params["availableDecisions"]
            .as_array()
            .filter(|a| !a.is_empty())
            && !available.iter().any(|d| d == decision)
        {
            decision = "cancel";
        }
        io.write
            .push(json!({"id": rid, "result": {"decision": decision}}));
    }

    fn request(&mut self, io: &mut Io, rid: &Value, request: &Value) {
        let subtype = request.get("subtype").unwrap_or(&Value::Null);
        match subtype.as_str() {
            Some("get_context_usage") => {
                // (as the host answers it for a Codex chat: what it last said, else that it has no limit to show)
                let usage = if truthy(&self.context_usage) {
                    self.context_usage.clone()
                } else {
                    json!({"showWithoutLimit": true})
                };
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
                if said(request.get("model").unwrap_or(&Value::Null)).starts_with("codex/") =>
            {
                self.model = said(&request["model"]);
                self.forget(&["model"]); // (back to a model it can't use: said again)
                self.effort = effort(&self.catalog, &self.model, self.effort.clone());
                self.reply(io, rid, None, None);
            }
            Some("set_permission_mode")
                if request["mode"].as_str().is_some_and(|m| MODES.contains(&m)) =>
            {
                self.mode = said(&request["mode"]);
                self.reply(io, rid, None, None);
            }
            Some("apply_flag_settings") => {
                let level = request["settings"]["effortLevel"]
                    .as_str()
                    .map(str::to_owned);
                self.effort = effort(&self.catalog, &self.model, level);
                self.reply(io, rid, None, None);
            }
            _ => self.reply(
                io,
                rid,
                None,
                Some(&format!("Codex backend does not support {}", said(subtype))),
            ),
        }
    }

    fn answered(&mut self, io: &mut Io, rid: &Value, msg: &Value) -> Result<(), String> {
        let Some(then) = rid.as_u64().and_then(|r| self.pending.remove(&r)) else {
            return Ok(());
        };
        if let Some(error) = msg.get("error") {
            let e = error.as_object().cloned().unwrap_or_default();
            let message = e
                .get("message")
                .filter(|m| truthy(m))
                .map_or("Codex request failed".to_owned(), said);
            match then {
                Pending::Initialize | Pending::TurnStart => {
                    if matches!(then, Pending::TurnStart) {
                        self.finish(io, Some(&message), Value::Null, false);
                    } else {
                        self.fail(io, &message);
                    }
                }
                Pending::Open { resume } => {
                    if resume
                        && self.recover_empty
                        && message.to_lowercase().contains("no rollout found")
                    {
                        self.params.remove("threadId");
                        self.params.remove("excludeTurns");
                        emit(
                            io,
                            "system",
                            json!({"subtype": "codex_discard_empty_thread"}),
                        );
                        self.rpc(
                            io,
                            "thread/start",
                            Value::Object(self.params.clone()),
                            Pending::Open { resume: false },
                        );
                    } else {
                        self.fail(io, &message);
                    }
                }
                Pending::Steer(msg) => self.refused(io, msg),
                Pending::Interrupt => emit(io, "_stderr", json!({"text": message})),
            }
            return Ok(());
        }
        let result = msg
            .get("result")
            .filter(|r| truthy(r))
            .cloned()
            .unwrap_or(json!({}));
        match then {
            Pending::Initialize => {
                io.write.push(json!({"method": "initialized"}));
                self.open(io);
            }
            Pending::Open { .. } => self.opened(io, &result)?,
            _ => {}
        }
        Ok(())
    }
}

/// When the usage limit that stopped a failed turn resets, where one did: its error says so (said_limit), or the
/// snapshot of its rate limits read since the turn began (fresh) says one's reached.
fn reset_of(said_limit: bool, fresh: Option<&Value>) -> Option<f64> {
    let reached = fresh.is_some_and(|f| f.is_object() && truthy(&f["rateLimitReachedType"]));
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
        self.rpc(
            io,
            "initialize",
            json!({"clientInfo": {"name": "baude", "version": "0.1"}}),
            Pending::Initialize,
        );
    }

    fn out(&mut self, line: &str, io: &mut Io) {
        if self.broken {
            return;
        }
        let Ok(msg) = serde_json::from_str::<Value>(line) else {
            return self.notice(line, io);
        };
        if !msg.is_object() {
            return;
        }
        let method = msg.get("method").filter(|m| truthy(m));
        let rid = msg.get("id").filter(|r| !r.is_null()).cloned();
        let done = match method {
            Some(method) => {
                let params = msg
                    .get("params")
                    .filter(|p| truthy(p))
                    .cloned()
                    .unwrap_or(json!({}));
                self.event(io, &said(method), rid, &params)
            }
            None => self.answered(io, rid.as_ref().unwrap_or(&Value::Null), &msg),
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
        match msg["type"].as_str() {
            Some("user") => {
                if !self.steered(io, &msg) {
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
            Some("_codex_catalog") => {
                self.catalog = msg["catalog"].as_array().cloned().unwrap_or_default();
                self.effort = effort(&self.catalog, &self.model, self.effort.clone());
            }
            _ => {}
        }
    }

    fn back(&mut self, back: Value, io: &mut Io) {
        let Some(turn) = self.completing.take() else {
            return;
        };
        let fresh = back.get("fresh").filter(|f| !f.is_null());
        self.reset = reset_of(true, fresh);
        let (error, status) = completed_error(&turn);
        self.finish(
            io,
            error.as_deref(),
            turn.get("durationMs").cloned().unwrap_or(Value::Null),
            status == "interrupted",
        );
    }
}

/// (its error, its status) of a turn's turn/completed.
fn completed_error(turn: &Value) -> (Option<String>, String) {
    let status = turn
        .get("status")
        .filter(|s| !s.is_null())
        .map(said)
        .unwrap_or_default();
    let message = &turn["error"]["message"];
    let error = if truthy(message) {
        Some(said(message))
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
            summaries.map(|i| command_summary(&i)),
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
            json!(choices(&[
                json!({"id":"gpt-5.5","displayName":"GPT-5.5-terra","supportedReasoningEfforts":[{"reasoningEffort":"low"}],"isDefault":false}),
                json!({"model":"o3","displayName":"o3"})
            ])),
            json!([{"value": "codex/default", "displayName": "Codex (default model)"}, {"value": "codex/gpt-5.5", "resolvedModel": "gpt-5.5", "displayName": "GPT 5.5 Terra", "description": "", "supportsEffort": true, "supportedEffortLevels": ["low"], "defaultEffort": null, "isDefault": false}, {"value": "codex/o3", "resolvedModel": "o3", "displayName": "o3", "description": "", "supportsEffort": false, "supportedEffortLevels": [], "defaultEffort": null, "isDefault": false}])
        );
        assert_eq!(
            user_input(&json!("hi")).unwrap(),
            vec![json!({"type": "text", "text": "hi", "text_elements": []})]
        );
        assert_eq!(
            [
                json!(5),
                json!([1]),
                json!([{"type":"document"}]),
                json!([{"type":"image","source":{}}])
            ]
            .map(|b| user_input(&b).unwrap_err()),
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
            catalog: choices(&[
                json!({"id": "gpt-5.5", "displayName": "GPT-5.5", "isDefault": true, "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [{"reasoningEffort": "low"}, {"reasoningEffort": "medium"}]}),
                json!({"model": "o3", "displayName": "o3", "description": "old"}),
            ]),
            mode: "default".into(),
            recover_empty: true,
            profile: "p".into(),
            servers: servers(&json!({"mesh": {"command": "m", "args": []}, "chat": {"url": "u"}}), "default", &["run"]),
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
                ("out", json!({"id": 2, "result": {"thread": {"id": "th1"}, "model": "gpt-5.5"}})),
                ("in", json!({"type": "user", "uuid": "u1", "message": {"role": "user", "content": [{"type": "text", "text": "hi"},
                    {"type": "image", "source": {"type": "base64", "media_type": "image/png", "data": "AA=="}}]}})),
                ("out", t("turn/started", th(json!({"turn": {"id": "tu1"}})))),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "and this"}})),
                ("out", json!({"id": 4, "result": {"turnId": "tu1"}})),
                ("out", t("item/agentMessage/delta", th(json!({"itemId": "m1", "delta": "Hello\n::git-st"})))),
                ("out", t("item/agentMessage/delta", th(json!({"itemId": "m1", "delta": "age{title=\"Staged\"}\nmore"})))),
                ("out", t("item/completed", th(json!({"item": {"type": "agentMessage", "id": "m1", "text": "Hello\n::git-stage{title=\"Staged\"}\nmore"}})))),
                ("out", t("item/completed", th(json!({"item": {"type": "reasoning", "id": "r1", "summary": ["think", "more"]}})))),
                ("out", t("item/started", th(json!({"item": {"type": "commandExecution", "id": "c1", "command": "/bin/zsh -lc 'ls -la'", "cwd": "/w",
                    "commandActions": [{"type": "listFiles", "path": "."}]}})))),
                ("out", json!({"id": 50, "method": "item/commandExecution/requestApproval", "params": th(json!({"itemId": "c1",
                    "command": "ls -la", "cwd": "/w", "availableDecisions": ["accept", "decline"]}))})),
                ("in", json!({"type": "control_response", "response": {"request_id": 50, "response": {"behavior": "allow"}}})),
                ("out", t("item/completed", th(json!({"item": {"type": "commandExecution", "id": "c1", "command": "ls", "aggregatedOutput": "a\nb", "exitCode": 0, "status": "completed"}})))),
                ("out", t("item/started", th(json!({"item": {"type": "fileChange", "id": "f1", "changes": [{"path": "a.py", "kind": "update", "diff": "@@"}]}})))),
                ("out", json!({"id": "51", "method": "item/fileChange/requestApproval", "params": th(json!({"itemId": "f1", "reason": "edit"}))})),
                ("in", json!({"type": "control_response", "response": {"request_id": "51", "response": {"behavior": "deny"}}})),
                ("out", t("item/completed", th(json!({"item": {"type": "fileChange", "id": "f1", "changes": [], "status": "declined"}})))),
                ("out", t("item/completed", th(json!({"item": {"type": "mcpToolCall", "id": "x1", "server": "mesh", "tool": "hosts", "arguments": {"a": 1},
                    "result": {"content": [{"type": "text", "text": "ok"}, {"type": "image", "data": "AA==", "mimeType": "image/jpeg"}, {"type": "audio"}]}}})))),
                ("out", t("item/completed", th(json!({"item": {"type": "mcpToolCall", "id": "x2", "server": "s", "tool": "t", "error": {"message": "nope"}}})))),
                ("out", t("item/completed", th(json!({"item": {"type": "mcpToolCall", "id": "x3", "server": "s", "tool": "t", "result": {"structuredContent": {"k": 2}}}})))),
                ("out", json!({"id": 52, "method": "mcpServer/elicitation/request", "params": th(json!({"serverName": "mesh",
                    "_meta": {"codex_approval_kind": "mcp_tool_call", "tool_name": "run", "tool_params": {"cmd": "x"}}}))})),
                ("in", json!({"type": "control_response", "response": {"request_id": 52, "response": {"behavior": "deny"}}})),
                ("out", json!({"id": 53, "method": "item/commandExecution/requestApproval", "params": th(json!({"itemId": "c2",
                    "networkApprovalContext": {"host": "x.com"}}))})),
                ("out", t("serverRequest/resolved", th(json!({"requestId": 53})))),
                ("in", json!({"type": "control_response", "response": {"request_id": 53, "response": {"behavior": "allow"}}})),
                ("out", t("item/completed", th(json!({"item": {"type": "webSearch", "id": "w1", "query": "", "action": {"query": "rust"},
                    "results": [{"url": "https://a", "title": "A"}, {"url": "https://b"}, {"title": "no url"}]}})))),
                ("out", t("item/completed", th(json!({"item": {"type": "imageView", "id": "i1", "path": "/nonexistent/pic.png"}})))),
                ("out", t("item/started", th(json!({"item": {"type": "contextCompaction", "id": "cc"}})))),
                ("out", t("item/completed", th(json!({"item": {"type": "contextCompaction", "id": "cc"}})))),
                ("out", t("thread/tokenUsage/updated", th(json!({"tokenUsage": {"modelContextWindow": 1000,
                    "total": {"inputTokens": 500, "cachedInputTokens": 100, "outputTokens": 50, "totalTokens": 550},
                    "last": {"inputTokens": 200, "cachedInputTokens": 50, "outputTokens": 20, "totalTokens": 220}}})))),
                ("out", t("account/rateLimits/updated", json!({"rateLimits": {"limitId": "codex", "primary": {"usedPercent": 40, "windowDurationMins": 300, "resetsAt": 1900000000}}}))),
                ("out", json!({"id": 54, "method": "item/commandExecution/requestApproval", "params": {"threadId": "other", "itemId": "c3"}})),
                ("out", json!({"id": 55, "method": "workspace/doThing", "params": th(json!({}))})),
                ("in", json!({"type": "control_request", "request_id": "r1", "request": {"subtype": "get_context_usage"}})),
                ("in", json!({"type": "control_request", "request_id": "r2", "request": {"subtype": "get_settings"}})),
                ("in", json!({"type": "control_request", "request_id": "r3", "request": {"subtype": "set_model", "model": "codex/o3"}})),
                ("in", json!({"type": "control_request", "request_id": "r4", "request": {"subtype": "set_permission_mode", "mode": "auto"}})),
                ("in", json!({"type": "control_request", "request_id": "r5", "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}}})),
                ("in", json!({"type": "control_request", "request_id": "r6", "request": {"subtype": "rewind_files"}})),
                ("in", json!({"type": "control_request", "request_id": "r7", "request": {"subtype": "set_model", "model": "codex/gpt-5.5"}})),
                ("in", json!({"type": "control_request", "request_id": "r8", "request": {"subtype": "apply_flag_settings", "settings": {"effortLevel": "low"}}})),
                ("in", json!({"type": "_codex_catalog", "catalog": choices(&[json!({"id": "gpt-5.5", "supportedReasoningEfforts": [{"reasoningEffort": "xhigh"}], "defaultReasoningEffort": "xhigh"})])})),
                ("err", json!("2026-11-28T13:37:40Z ERROR codex_core::x: error=unexpected status 400: {\"error\": {\"message\": \"bad\"}}")),
                ("err", json!("2026-11-28T13:37:40Z ERROR codex_core::x: error=unexpected status 400: {\"error\": {\"message\": \"bad\"}}")),
                ("err", json!("{\"level\":\"WARN\",\"fields\":{\"message\":\"The 'gpt-5.5' model is not supported when using Codex with a ChatGPT account\"}}")),
                ("raw", json!("not json at all")),
                ("in", json!({"type": "control_request", "request_id": "r9", "request": {"subtype": "interrupt"}})),
                ("out", json!({"id": 5, "error": {"message": "no turn to interrupt"}})),
                ("out", t("turn/completed", th(json!({"turn": {"id": "tu1", "status": "interrupted", "durationMs": 1234}})))),
                ("in", json!({"type": "user", "message": {"role": "user", "content": [{"type": "document"}]}})),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "next"}})),
                ("out", json!({"id": 6, "error": {"code": -32000, "message": "model overloaded"}})),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "again"}})),
                ("out", t("turn/started", th(json!({"turn": {"id": "tu2"}})))),
                ("out", t("turn/completed", th(json!({"turn": {"id": "tu2", "status": "failed",
                    "error": {"message": "You've hit your usage limit.", "codexErrorInfo": "usageLimitExceeded"}}})))),
                ("back", json!({"fresh": {"limitId": "codex", "rateLimitReachedType": "quota", "primary": {"usedPercent": 100, "resetsAt": 1900000500}}})),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "more"}})),
                ("out", t("turn/started", th(json!({"turn": {"id": "tu3"}})))),
                ("out", t("item/started", th(json!({"item": {"id": "z"}})))),
                ("out", t("turn/completed", th(json!({"turn": {"id": "tu3", "status": "completed"}})))),
            ],
        );
        let b = conversation(
            start("codex/o3", Some("old")),
            &[
                ("out", json!({"id": 1, "result": {}})),
                ("out", json!({"id": 2, "error": {"code": -32600, "message": "No rollout found for thread id old"}})),
                ("out", json!({"id": 3, "result": {"thread": {"id": "th2"}}})),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "hi"}})),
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
            &[
                ("out", json!({"id": 1, "error": {"message": "not logged in"}})),
            ],
        );
        let mut full = start("codex/gpt-5.5", None);
        full.mode = "bypassPermissions".into();
        let e = conversation(
            full,
            &[
                ("out", json!({"id": 1, "result": {}})),
                ("out", json!({"id": 2, "result": {"thread": {"id": "th3"}}})),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "go"}})),
                ("in", json!({"type": "user", "message": {"role": "user", "content": "steer early"}})),
                ("out", t("turn/started", json!({"threadId": "th3", "turn": {"id": "t9"}}))),
                ("out", json!({"id": 4, "error": {"message": "no active turn"}})),
                ("out", t("item/agentMessage/delta", json!({"threadId": "th3", "itemId": "m", "delta": 5}))),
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
        .map(|b| match usage_snapshot(&b) {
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
        .map(|a| json!(auth_tokens(Some(&a))));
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
