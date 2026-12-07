//! A tool's name as every app says it: Claude Code names an MCP server's tool mcp__<server>__<tool>; a host says in
//! its info's tool_names the titles of Baude's own servers and of those its claude said it has (Python's toolnames).

use serde_json::{Map, Value, json};

const SERVERS: &[(&str, &str)] = &[
    ("mesh", "Mesh"),
    ("chat", "Chat"),
    ("host", "Host"),
    ("emission", "Emission"),
    ("multiplex", "Multiplex"),
    ("baude", "Baude"),
    ("meta", "Meta"),
    ("signal", "Signal"),
];
const TITLES: &[(&str, &str, &str)] = &[
    ("emission", "tabs_context", "Tabs"),
    ("emission", "javascript_tool", "Run JavaScript"),
    ("emission", "save_pdf", "Save as PDF"),
    ("mesh", "call_op", "Call operation"),
];
const BRANDS: &[(&str, &str)] = &[
    ("github", "GitHub"),
    ("gitlab", "GitLab"),
    ("gmail", "Gmail"),
    ("gdrive", "Google Drive"),
    ("google_drive", "Google Drive"),
    ("gcal", "Google Calendar"),
    ("slack", "Slack"),
    ("notion", "Notion"),
    ("linear", "Linear"),
    ("jira", "Jira"),
    ("figma", "Figma"),
    ("postgres", "Postgres"),
    ("sqlite", "SQLite"),
    ("playwright", "Playwright"),
    ("sentry", "Sentry"),
];

/// A server's name as Claude Code puts it in its tools' names.
fn key(server: &str) -> String {
    server
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

/// snake_case / camelCase / kebab-case as lower-case words.
fn humanize(identifier: &str) -> String {
    let mut out = String::new();
    let mut prev: Option<char> = None;
    for c in identifier.chars() {
        if c.is_ascii_uppercase()
            && prev.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            out.push(' ');
        }
        out.push(if c == '_' || c == '-' { ' ' } else { c });
        prev = Some(c);
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// A server's title from the name it's configured as.
fn server_title(name: &str) -> String {
    let name = name
        .strip_prefix("claude.ai")
        .filter(|rest| rest.starts_with(char::is_whitespace))
        .map_or(name, str::trim_start);
    let name = if name.starts_with("plugin:") {
        name.rsplit(':').next().unwrap_or(name)
    } else {
        name
    };
    if let Some((_, title)) = SERVERS.iter().find(|(k, _)| *k == name) {
        return (*title).to_owned();
    }
    if let Some((_, title)) = BRANDS.iter().find(|(k, _)| *k == name.to_lowercase()) {
        return (*title).to_owned();
    }
    if name == name.to_lowercase() {
        let words: Vec<String> = humanize(name)
            .split(' ')
            .filter(|w| !w.is_empty())
            .map(|w| {
                let mut c = w.chars();
                c.next()
                    .map(|f| f.to_uppercase().chain(c).collect())
                    .unwrap_or_default()
            })
            .collect();
        if !words.is_empty() {
            return words.join(" ");
        }
    }
    name.to_owned()
}

/// What a host says of the tools' names: Baude's own servers and the ones its claude said it has.
pub(crate) fn table(servers: &Value) -> Value {
    let mut out = Map::new();
    for name in servers
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        if !name.is_empty() {
            out.insert(key(name), json!(server_title(name)));
        }
    }
    for (k, title) in SERVERS {
        out.insert((*k).to_owned(), json!(title));
    }
    let tools: Map<String, Value> = TITLES
        .iter()
        .map(|(s, t, title)| (format!("mcp__{s}__{t}"), json!(title)))
        .collect();
    json!({"servers": out, "tools": tools})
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
}

// ---- a call named by a title (an ACP agent's, Antigravity's) given a tool's name (Python's normalize_call)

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
    baude_wire::py::strip(s)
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
        strip(baude_wire::py::splitlines(strip(title))[0])
    };
    if first.chars().count() <= TITLE_MOST {
        return first.to_owned();
    }
    let cut: String = first.chars().take(TITLE_MOST - 1).collect();
    format!("{}…", cut.trim_end_matches(baude_wire::py::is_space))
}

fn step_status(s: &str) -> &'static str {
    match strip(s).to_lowercase().as_str() {
        "completed" | "complete" | "done" | "finished" => "completed",
        "in_progress" | "in-progress" | "running" | "active" | "current" => "in_progress",
        _ => "pending",
    }
}

/// agy's update_steps list ([{status, title}]) as TodoWrite's todos, or None for anything else.
fn steps_todos(steps: &Value) -> Option<Value> {
    let steps = steps.as_array().filter(|s| !s.is_empty())?;
    if !steps.iter().all(|s| s["title"].is_string()) {
        return None;
    }
    Some(Value::Array(
        steps
            .iter()
            .map(|s| {
                let status = if crate::state::truthy(&s["status"]) {
                    baude_wire::py::py_str(&s["status"])
                } else {
                    String::new()
                };
                json!({"content": s["title"], "status": step_status(&status)})
            })
            .collect(),
    ))
}

/// (the tool Claude Code calls for it, its input in that tool's words) for an Antigravity tool's arguments, or None.
fn antigravity_input(inp: &Map<String, Value>, kind: Option<&str>) -> Option<(String, Value)> {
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

/// Canonical (name, input) for a tool call (Python's normalize_call): a call named by a title (titled: an ACP
/// agent's always is; None: guessed) gets the name of the tool its arguments, else its ACP kind, say it is, the title
/// kept as its description; an Antigravity web-search title becomes WebSearch. Any other call is unchanged.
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

static UUID: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\A[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\z").unwrap());
static FROM_WHERE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(claude_ai_|plugin_[^_]+_)").unwrap());

/// mcp__<server>__<tool>: (its server's key, its tool's name); None for a tool not an MCP server's. The server's the
/// longest known key it starts with (a key can have __ in it), else what's before the next __.
fn split(name: &str) -> Option<(String, String)> {
    if !name.starts_with("mcp__") || name.matches("__").count() < 2 {
        return None;
    }
    let rest = &name[5..];
    let mut keys: Vec<&str> = SERVERS.iter().map(|(k, _)| *k).collect();
    keys.sort_by_key(|k| std::cmp::Reverse(k.len()));
    for k in keys {
        if rest.starts_with(&format!("{k}__")) && rest.len() > k.len() + 2 {
            return Some((k.to_owned(), rest[k.len() + 2..].to_owned()));
        }
    }
    let (server, tool) = rest.split_once("__").unwrap_or((rest, ""));
    Some((server.to_owned(), tool.to_owned()))
}

/// Each word's first letter capitalised, as Python's w[:1].upper() + w[1:].
fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// (the server's title, the tool's title) for an MCP server's tool; None for any other.
fn describe(name: &str) -> Option<(Option<String>, String)> {
    let (server, mut tool) = split(name)?;
    let title =
        if let Some((_, _, title)) = TITLES.iter().find(|(s, t, _)| *s == server && *t == tool) {
            (*title).to_owned()
        } else {
            let bare = FROM_WHERE.replace(&server, "").into_owned();
            if tool
                .to_lowercase()
                .starts_with(&format!("{}_", bare.to_lowercase()))
            {
                tool = tool[bare.len() + 1..].to_owned();
            }
            let said = capitalized(&humanize(&tool));
            if said.is_empty() { tool.clone() } else { said }
        };
    let source = if let Some((_, title)) = SERVERS.iter().find(|(k, _)| *k == server) {
        Some((*title).to_owned())
    } else {
        let bare = FROM_WHERE.replace(&server, "").into_owned();
        if UUID.is_match(&bare) {
            None
        } else if let Some((_, brand)) = BRANDS.iter().find(|(k, _)| *k == bare.to_lowercase()) {
            Some((*brand).to_owned())
        } else {
            Some(
                humanize(&bare)
                    .split_whitespace()
                    .map(capitalized)
                    .collect::<Vec<_>>()
                    .join(" "),
            )
        }
    };
    Some((source, title))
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

/// str(v or ""), as Python says a value it was given.
fn said_or_empty(v: Option<&Value>) -> String {
    v.filter(|v| crate::state::truthy(v))
        .map(baude_wire::py::py_str)
        .unwrap_or_default()
}

/// What a call of a tool was for, in a line: the file read or changed, the pattern, the command's first line, the
/// page, the search; any other tool's arguments, joined.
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
            baude_wire::py::splitlines(&text)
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
                        .map(baude_wire::py::py_str)
                        .collect::<Vec<_>>()
                        .join(", "),
                    None => baude_wire::py::py_str(v),
                })
                .collect();
            parts.join(" · ").chars().take(200).collect()
        }
    }
}

/// A call of a tool in plain words, as Inbox Running says what a chat's doing (BaudeInternal#492): its own
/// description if it has one (a command's), else its tool's name and what it was for.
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

#[cfg(test)]
mod doing_tests {
    /// Each call as Python's toolnames.doing says it (doing_cases.json: [name, input, said], made by it).
    #[test]
    fn doing_as_python_says_it() {
        let cases: Vec<(String, serde_json::Value, String)> =
            serde_json::from_str(include_str!("doing_cases.json")).unwrap();
        for (name, inp, said) in cases {
            assert_eq!(super::doing(&name, &inp), said, "{name} {inp}");
        }
    }
}
