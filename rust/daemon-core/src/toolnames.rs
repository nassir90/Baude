//! A tool's name as every app says it: Claude Code names an MCP server's tool mcp__<server>__<tool>; a host says in
//! its info's tool_names the titles of Baude's own servers and of those its claude said it has.

use std::collections::BTreeMap;

use baude_wire::types as wire;
use serde_json::{Map, Value, json};

use baude_toolnames::{SERVERS, TITLES, describe, key, server_title};

use crate::given;

/// What a host says of the tools' names: Baude's own servers and the ones its claude said it has.
pub(crate) fn table<'a>(servers: impl Iterator<Item = &'a str>) -> wire::ToolNames {
    let mut out = BTreeMap::new();
    for name in servers {
        if !name.is_empty() {
            out.insert(key(name), server_title(name));
        }
    }
    for (k, title) in SERVERS {
        out.insert((*k).to_owned(), (*title).to_owned());
    }
    let tools: BTreeMap<String, String> = TITLES
        .iter()
        .map(|(s, t, title)| (format!("mcp__{s}__{t}"), (*title).to_owned()))
        .collect();
    wire::ToolNames {
        servers: Some(out),
        tools: Some(tools),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configured_servers_are_titled_as_python_titles_them() {
        assert_eq!(server_title("claude.ai Slack"), "Slack");
        assert_eq!(server_title("plugin:github:github"), "GitHub");
        assert_eq!(server_title("my_server-tools"), "My Server Tools");
        assert_eq!(server_title("MixedCase"), "MixedCase");
        assert_eq!(key("claude.ai Slack"), "claude_ai_Slack");
    }

    /// BaudeInternal#699: an MCP tool Antigravity calls is named as Claude Code names one, not "MCP Tool <name>".
    #[test]
    fn antigravitys_mcp_calls_are_named_as_mcp_tools() {
        let inp = json!({"ServerName": "mesh", "ToolName": "chats", "Arguments": {"host": "Mac"}});
        assert_eq!(
            normalize_call("MCP Tool chats", &inp, Some("execute"), Some(true)),
            ("mcp__mesh__chats".to_owned(), json!({"host": "Mac"}))
        );
        let inp = json!({"ServerName": "claude.ai Slack", "ToolName": "send", "Arguments": "{\"to\": \"x\"}"});
        assert_eq!(normalize_call("MCP Tool send", &inp, None, Some(true)).0, "mcp__claude_ai_Slack__send");
        assert_eq!(normalize_call("MCP Tool send", &inp, None, Some(true)).1, json!({"to": "x"}));
        let inp = json!({"ServerName": "mesh", "ToolName": "chats"});
        assert_eq!(normalize_call("MCP Tool chats", &inp, Some("execute"), Some(true)).1, json!({}));
        // (a command is still a command)
        let inp = json!({"CommandLine": "ls", "ServerName": "x", "ToolName": "y"});
        assert_eq!(normalize_call("ls", &inp, Some("execute"), Some(true)).0, "Bash");
    }

    #[test]
    fn antigravitys_steps_are_a_to_do_list_only_if_every_one_has_a_title() {
        let todos = steps_todos(&json!([{"title": "Read it", "status": "nonsense"}, {"title": "", "status": 4}])).unwrap();
        assert_eq!(todos, json!([
            {"content": "Read it", "status": step_status("nonsense")},
            {"content": "", "status": step_status("")},
        ]));
        for none in [json!([]), json!("x"), json!([{"title": "a"}, {"status": "b"}]), json!([{"title": 1}])] {
            assert_eq!(steps_todos(&none), None, "{none}");
        }
    }
}

// ---- a call named by a title (an ACP agent's, Antigravity's) given a tool's name

use std::sync::LazyLock;

static WEB_SEARCH_TITLE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r#"(?s)\A("(?:[^"\\]|\\.)*")\s+on\s+(\S+)\z"#).unwrap());
static WEB_SEARCH_DOMAIN: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(r"\A(?:https?://)?[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+\z").unwrap()
});
static NAME: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\A[A-Za-z0-9_-]{1,64}\z").unwrap());
static ESCAPED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"(?s)\\(.)").unwrap());

// (Antigravity's own tools, as agy's ACP calls give their arguments (rawInput): the tool Claude Code calls for the same
// thing, the keys that say it's that one, and each argument as that tool names it; any other argument kept as it came)
const ANTIGRAVITY_TOOLS: &[(&str, &[&str], &[(&str, &str)])] = &[
    (
        "Bash",
        &["CommandLine"],
        &[
            ("CommandLine", "command"),
            ("toolSummary", "description"),
            ("Cwd", "cwd"),
        ],
    ),
    (
        "Edit",
        &["Path", "Target", "Replacement"],
        &[
            ("Path", "file_path"),
            ("Target", "old_string"),
            ("Replacement", "new_string"),
        ],
    ),
    (
        "Write",
        &["Path", "Content"],
        &[("Path", "file_path"), ("Content", "content")],
    ),
    (
        "Agent",
        &["Prompt", "TypeName"],
        &[
            ("Prompt", "prompt"),
            ("Role", "description"),
            ("TypeName", "subagent_type"),
        ],
    ),
    ("Read", &["Path"], &[("Path", "file_path")]),
];
// (an ACP tool call's kind, when its arguments don't say which tool it is: the name its card goes by)
const KIND_NAMES: &[(&str, &str)] = &[
    ("read", "Read"),
    ("edit", "Edit"),
    ("delete", "Delete"),
    ("move", "Move"),
    ("search", "Search"),
    ("execute", "Bash"),
    ("think", "Think"),
    ("fetch", "WebFetch"),
    ("switch_mode", "Mode"),
];
const NOT_WEB_SEARCH: &[&str] = &[
    "path",
    "file_path",
    "pattern",
    "directory",
    "dir",
    "url",
    "SearchPath",
    "Directory",
    "TargetFile",
    "AbsolutePath",
];
const TITLE_MOST: usize = 40; // (a title that names a call nothing else names: at most this long)

fn strip(s: &str) -> &str {
    str::trim(s)
}

/// Undo JSON or Go %q double-quoting around a string.
fn unquote(quoted: &str) -> String {
    if let Ok(Value::String(s)) = serde_json::from_str::<Value>(quoted) {
        return s;
    }
    let inner: String = quoted
        .chars()
        .skip(1)
        .take(quoted.chars().count().saturating_sub(2))
        .collect();
    ESCAPED
        .replace_all(&inner, |m: &regex::Captures| match &m[1] {
            "n" => "\n".to_owned(),
            "r" => "\r".to_owned(),
            "t" => "\t".to_owned(),
            other => other.to_owned(),
        })
        .into_owned()
}

/// An Antigravity ACP web-search title ('"<quoted query>" on Web' or 'on <domain>'): (unescaped query, domain or
/// None), or None for any other tool name.
pub(crate) fn web_search(name: &str) -> Option<(String, Option<String>)> {
    let m = WEB_SEARCH_TITLE.captures(strip(name))?;
    let target = strip(&m[2]);
    if target.to_lowercase() == "web" {
        return Some((unquote(&m[1]), None));
    }
    WEB_SEARCH_DOMAIN
        .is_match(target)
        .then(|| (unquote(&m[1]), Some(target.to_owned())))
}

/// Whether a call's name is a sentence about it rather than a tool's name.
/// (a tool call's input: any JSON, each tool's own shape)
fn is_title(name: &str, inp: &Map<String, Value>) -> bool {
    !NAME.is_match(name)
        || !name.starts_with("mcp__")
            && inp
                .values()
                .any(|v| v.as_str().is_some_and(|v| strip(v) == strip(name)))
}

/// A title's first line, at most TITLE_MOST characters (… where cut).
fn cut_title(title: &str) -> String {
    let first = if strip(title).is_empty() {
        ""
    } else {
        strip(crate::text::splitlines(strip(title))[0])
    };
    if first.chars().count() <= TITLE_MOST {
        return first.to_owned();
    }
    let cut: String = first.chars().take(TITLE_MOST - 1).collect();
    format!("{}…", cut.trim_end_matches(char::is_whitespace))
}

fn step_status(s: &str) -> &'static str {
    match strip(s).to_lowercase().as_str() {
        "completed" | "complete" | "done" | "finished" => "completed",
        "in_progress" | "in-progress" | "running" | "active" | "current" => "in_progress",
        _ => "pending",
    }
}

/// agy's update_steps list ([{status, title}]) as TodoWrite's todos, or None for anything else.
/// (a tool call's input: any JSON, each tool's own shape)
fn steps_todos(steps: &Value) -> Option<Value> {
    #[derive(serde::Deserialize)]
    struct Step {
        title: String,
        #[serde(default, deserialize_with = "given::string")]
        status: Option<String>,
    }
    #[derive(serde::Serialize)]
    struct Todo {
        content: String,
        status: &'static str,
    }
    let steps: Vec<given::Object<Step>> = given::read_as(steps).ok().filter(|s: &Vec<_>| !s.is_empty())?;
    let todo = |given::Object(s): given::Object<Step>| Todo { content: s.title, status: step_status(s.status.as_deref().unwrap_or_default()) };
    serde_json::to_value(steps.into_iter().map(todo).collect::<Vec<_>>()).ok()
}

/// An MCP tool Antigravity called (its arguments {ServerName, ToolName, Arguments}; its title "MCP Tool <name>"): named
/// as Claude Code names one, mcp__<server>__<tool>, with its own arguments, so its card is the server's and the tool's
/// ("Mesh / Chats") as every MCP tool's is, not a command titled "MCP Tool chats" (BaudeInternal#699).
/// (a tool call's input: any JSON, the MCP tool's own)
pub(crate) fn antigravity_mcp(inp: &Map<String, Value>) -> Option<(String, Value)> {
    let text = |k: &str| inp.get(k).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let (server, tool) = (text("ServerName")?, text("ToolName")?);
    if inp.contains_key("CommandLine") || inp.contains_key("command") {
        return None;
    }
    let args = match inp.get("Arguments") {
        Some(Value::Object(args)) => Value::Object(args.clone()),
        // (its arguments as JSON text, as some of its calls give them)
        Some(Value::String(text)) => serde_json::from_str::<Value>(text).ok().filter(Value::is_object).unwrap_or_else(|| json!({})),
        _ => json!({}),
    };
    Some((format!("mcp__{}__{tool}", key(server)), args))
}

/// (the tool Claude Code calls for it, its input in that tool's words) for an Antigravity tool's arguments, or None.
/// (a tool call's input: any JSON, each tool's own shape)
fn antigravity_input(inp: &Map<String, Value>, kind: Option<&str>) -> Option<(String, Value)> {
    if let Some(got) = antigravity_mcp(inp) {
        return Some(got);
    }
    if inp.len() == 1
        && inp.contains_key("steps")
        && let Some(todos) = steps_todos(&inp["steps"])
    {
        return Some(("TodoWrite".into(), json!({"todos": todos})));
    }
    for (tool, needs, keys) in ANTIGRAVITY_TOOLS {
        if needs.iter().all(|k| inp.contains_key(*k))
            && (*tool != "Read" || matches!(kind, None | Some("read")))
        {
            let rename = |k: &str| {
                keys.iter()
                    .find(|(from, _)| *from == k)
                    .map_or(k.to_owned(), |(_, to)| (*to).to_owned())
            };
            let mut out: Map<String, Value> =
                inp.iter().map(|(k, v)| (rename(k), v.clone())).collect();
            if *tool == "Read"
                && let Some(start) = inp
                    .get("StartLine")
                    .and_then(Value::as_i64)
                    .filter(|_| inp["StartLine"].is_i64())
            {
                let v = out.shift_remove("StartLine").unwrap();
                out.insert("offset".into(), v);
                if let Some(end) = inp
                    .get("EndLine")
                    .and_then(Value::as_i64)
                    .filter(|e| *e >= start)
                {
                    out.insert("limit".into(), json!(end - start + 1));
                    out.shift_remove("EndLine");
                }
            }
            return Some(((*tool).to_owned(), Value::Object(out)));
        }
    }
    None
}

/// Canonical (name, input) for a tool call: a call named by a title (titled: an ACP
/// agent's always is; None: guessed) gets the name of the tool its arguments, else its ACP kind, say it is, the title
/// kept as its description; an Antigravity web-search title becomes WebSearch. Any other call is unchanged.
/// (a tool call's input: any JSON, each tool's own shape)
pub(crate) fn normalize_call(
    name: &str,
    inp: &Value,
    kind: Option<&str>,
    titled: Option<bool>,
) -> (String, Value) {
    if let Some((query, domain)) = web_search(name) {
        let mut out = inp.as_object().cloned().unwrap_or_default();
        if !out
            .get("query")
            .and_then(Value::as_str)
            .is_some_and(|q| !strip(q).is_empty())
            && !query.is_empty()
        {
            out.insert("query".into(), json!(query));
        }
        if let Some(domain) = domain.filter(|_| {
            !out.get("domain")
                .and_then(Value::as_str)
                .is_some_and(|d| !strip(d).is_empty())
        }) {
            out.insert("domain".into(), json!(domain));
        }
        return ("WebSearch".into(), Value::Object(out));
    }
    let Some(map) = inp
        .as_object()
        .filter(|m| titled.unwrap_or_else(|| is_title(name, m)))
    else {
        return (
            name.to_owned(),
            if inp.is_null() {
                json!({})
            } else {
                inp.clone()
            },
        );
    };
    if let Some(got) = antigravity_input(map, kind) {
        return got;
    }
    if titled.is_none() && NAME.is_match(name) {
        return (name.to_owned(), inp.clone());
    }
    if map
        .get("query")
        .and_then(Value::as_str)
        .is_some_and(|q| !strip(q).is_empty())
        && matches!(kind, None | Some("search" | "fetch"))
        && !NOT_WEB_SEARCH.iter().any(|k| map.contains_key(*k))
        && (kind.is_some() || map.keys().all(|k| k == "query" || k == "domain"))
    {
        return ("WebSearch".into(), inp.clone());
    }
    let kind_name = kind.and_then(|k| {
        KIND_NAMES
            .iter()
            .find(|(from, _)| *from == k)
            .map(|(_, to)| *to)
    });
    if kind_name.is_none() && NAME.is_match(name) {
        return (name.to_owned(), inp.clone());
    }
    let mut out = map.clone();
    let title = strip(name);
    let tool = kind_name.map_or_else(|| cut_title(title), str::to_owned);
    if !title.is_empty()
        && title != tool
        && !out
            .get("description")
            .and_then(Value::as_str)
            .is_some_and(|d| !strip(d).is_empty())
    {
        out.insert("description".into(), json!(title));
    }
    (tool, Value::Object(out))
}


/// A tool's name as it's shown: an MCP server's as "Server / Tool" (one known only by an id: "MCP / Tool"), an
/// Antigravity web search title as "WebSearch", a title cut to its first line, any other as it is.
fn label(name: &str) -> String {
    if web_search(name).is_some() {
        return "WebSearch".into();
    }
    if is_title(name, &Map::new()) {
        return cut_title(name);
    }
    match describe(name) {
        Some((source, title)) => format!(
            "{} / {title}",
            source.filter(|s| !s.is_empty()).as_deref().unwrap_or("MCP")
        ),
        None => name.to_owned(),
    }
}

/// v as text, "" if it's empty.
/// (a tool call's input: any JSON, each tool's own shape)
fn said_or_empty(v: Option<&Value>) -> String {
    v.filter(|v| crate::state::truthy(v))
        .map(crate::text::str_of)
        .unwrap_or_default()
}

/// What a call of a tool was for, in a line: the file read or changed, the pattern, the command's first line, the
/// page, the search; any other tool's arguments, joined.
/// (a tool call's input: any JSON, each tool's own shape)
fn call_summary(name: &str, inp: &Map<String, Value>) -> String {
    match name {
        "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let path = said_or_empty(
                inp.get("file_path")
                    .filter(|v| crate::state::truthy(v))
                    .or(inp.get("notebook_path")),
            );
            let path = path.trim_end_matches('/');
            path.rsplit('/').next().unwrap_or_default().to_owned()
        }
        "Grep" | "Glob" => said_or_empty(inp.get("pattern")),
        "Bash" | "PowerShell" => {
            let text = said_or_empty(inp.get("command"));
            crate::text::splitlines(&text)
                .into_iter()
                .find(|l| !strip(l).is_empty())
                .unwrap_or_default()
                .to_owned()
        }
        "WebFetch" => said_or_empty(inp.get("url")),
        "WebSearch" => said_or_empty(inp.get("query")),
        _ => {
            let parts: Vec<String> = inp
                .values()
                .filter(|v| {
                    !(v.is_null()
                        || v.as_str() == Some("")
                        || v.as_array().is_some_and(Vec::is_empty)
                        || v.as_object().is_some_and(Map::is_empty))
                })
                .map(|v| match v.as_array() {
                    Some(items) => items
                        .iter()
                        .map(crate::text::str_of)
                        .collect::<Vec<_>>()
                        .join(", "),
                    None => crate::text::str_of(v),
                })
                .collect();
            parts.join(" · ").chars().take(200).collect()
        }
    }
}

/// A call of a tool in plain words, as Inbox Running says what a chat's doing (BaudeInternal#492): its own
/// description if it has one (a command's), else its tool's name and what it was for.
/// (a tool call's input: any JSON, each tool's own shape)
pub(crate) fn doing(name: &str, inp: &Value) -> String {
    let (name, inp) = normalize_call(name, inp, None, None);
    let inp = inp.as_object().cloned().unwrap_or_default();
    if let Some(d) = inp
        .get("description")
        .and_then(Value::as_str)
        .filter(|d| !strip(d).is_empty())
    {
        return d
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(200)
            .collect();
    }
    let what = call_summary(&name, &inp)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    strip(&format!("{} {what}", label(&name)))
        .chars()
        .take(200)
        .collect()
}
