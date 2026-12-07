//! Meta's words and how it says things: copy (say), a setting's value (said_value), a long text's start
//! (trimmed), a transcript as text (transcript_text), what was said before a session (earlier_said), the @names in
//! what was written (refs), a tool's title and summary as its card says them (toolnames.label, call_summary).

use std::{fs, path::Path, sync::OnceLock};

use regex::Regex;
use serde_json::Value;

use super::{CHARS_PER_TOKEN, EARLIER_LIMIT, NAME, READ_TOOLS, COMMAND_TOOLS};
use crate::copy::{self, Arg};

/// schema/copy's message, its args all text (numbers as given).
pub fn say(key: &str, args: &[(&str, &str)]) -> String {
    let args: Vec<(&str, Arg)> = args.iter().map(|(k, v)| (*k, Arg::from(*v))).collect();
    copy::say(key, &args)
}

/// schema/copy's message with a count (n), and other args as text.
pub fn say_n(key: &str, n: usize, args: &[(&str, &str)]) -> String {
    let mut all: Vec<(&str, Arg)> = args.iter().map(|(k, v)| (*k, Arg::from(*v))).collect();
    all.push(("n", Arg::from(n)));
    copy::say(key, &all)
}

/// 1.0, 1.2, 1.25: a size or a zoom as Settings shows it (widgets.fmt_scale).
pub fn fmt_scale(scale: f64) -> String {
    let text = format!("{scale:.2}");
    let text = text.trim_end_matches('0');
    if text.ends_with('.') { format!("{text}0") } else { text.to_owned() }
}

/// A setting's value as the index and the replies say it: on/off, a number as Settings shows it, a name (quoted if
/// it has more than word characters).
pub fn said_value(value: &Value) -> String {
    match value {
        Value::Bool(on) => if *on { "on" } else { "off" }.to_owned(),
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if n.is_f64() || n.to_string().contains('.') { fmt_scale(f) } else { n.to_string() }
        }
        Value::String(s) => plain_word(s),
        Value::Null => "None".to_owned(),
        other => serde_json::to_string(&other.to_string()).unwrap_or_default(),
    }
}

fn plain_word(s: &str) -> String {
    static WORD: OnceLock<Regex> = OnceLock::new();
    let word = WORD.get_or_init(|| Regex::new(r"^[\w.\-]+$").unwrap());
    if word.is_match(s) { s.to_owned() } else { serde_json::to_string(s).unwrap_or_default() }
}

/// text, or its start as far as limit and what's left said (with where to read the rest).
pub fn trimmed(text: &str, limit: usize, place: Option<&str>) -> String {
    let count = text.chars().count();
    if count <= limit {
        return text.to_owned();
    }
    let more = count - limit;
    let start: String = text.chars().take(limit).collect();
    let note = match place {
        Some(place) => say_n("report.more_characters_read", more, &[("where", place)]),
        None => say_n("report.more_characters", more, &[]),
    };
    format!("{}\n{note}", start.trim_end())
}

/// HTML's escaping of an attribute's value (meta.attr).
pub fn attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// How big text is as a window's room is counted: its ASCII characters, and each other one as CHARS_PER_TOKEN.
pub fn weight(text: &str) -> usize {
    text.chars()
        .map(|c| if c.is_ascii() { 1 } else { CHARS_PER_TOKEN })
        .sum()
}

/// A Claude Code chat's transcript as text: who said what, each tool call a line; its end, as far as limit.
pub fn transcript_text(path: &Path, limit: usize) -> String {
    let raw = match fs::read_to_string(path) {
        Ok(raw) => raw,
        Err(e) => return format!("(not read: {e})"),
    };
    let mut lines = Vec::new();
    for line in raw.lines() {
        let Ok(e) = serde_json::from_str::<Value>(line) else {
            continue;
        };
        let kind = e["type"].as_str().unwrap_or("");
        if !matches!(kind, "user" | "assistant") || e["isSidechain"] == true || e["isMeta"] == true {
            continue;
        }
        let content = &e["message"]["content"];
        let blocks: Vec<Value> = match content {
            Value::String(text) => vec![serde_json::json!({"type": "text", "text": text})],
            Value::Array(items) => items.clone(),
            _ => Vec::new(),
        };
        let mut parts = Vec::new();
        for c in blocks {
            match c["type"].as_str() {
                Some("text") if c["text"].as_str().is_some_and(|t| !t.trim().is_empty()) => {
                    parts.push(c["text"].as_str().unwrap().trim().to_owned())
                }
                Some("tool_use") => {
                    let input = serde_json::to_string(&c["input"]).unwrap_or_default();
                    let input: String = input.chars().take(200).collect();
                    parts.push(format!("[{} {input}]", c["name"].as_str().unwrap_or("")));
                }
                _ => {}
            }
        }
        if !parts.is_empty() {
            let who = if kind == "user" { "User: " } else { "Claude: " };
            lines.push(format!("{who}{}", parts.join("\n")));
        }
    }
    let text = lines.join("\n\n");
    let count = text.chars().count();
    if count <= limit {
        return text;
    }
    let tail: String = text.chars().skip(count - limit).collect();
    format!(
        "[… its first {} characters not put here: Read {}]\n{tail}",
        count - limit,
        path.display()
    )
}

/// What was said before this session (a new one: the app started again, another model), the newest as far back as
/// EARLIER_LIMIT.
pub fn earlier_said(messages: &[Value]) -> String {
    let mut lines = Vec::new();
    let mut size = 0;
    for m in messages.iter().rev().filter(|m| m["error"] != true) {
        let who = if m["role"] == "user" { "User" } else { NAME };
        let mut body = m["text"].as_str().unwrap_or("").to_owned();
        if let Some(quote) = m["quote"].as_str().filter(|q| !q.is_empty()) {
            let quote: String = quote.chars().take(1500).collect();
            body = format!("[quoting] {quote} [/quoting]\n{body}");
        }
        size += body.chars().count();
        if size > EARLIER_LIMIT && !lines.is_empty() {
            break;
        }
        lines.push(format!("{who}: {body}"));
    }
    if lines.is_empty() {
        return String::new();
    }
    lines.reverse();
    format!("<earlier_conversation>\n{}\n</earlier_conversation>", lines.join("\n\n"))
}

/// @name, @{a name}: the names written in a message (meta.REF_RE).
pub fn ref_regex() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    // (Rust's regex has no look-behind: the character before an @ is matched by the group before it, and left out)
    RE.get_or_init(|| Regex::new(r"(^|[^\w@])@(?:\{([^}\n]+)\}|([\w][\w./:\-]*[\w/]|\w))").unwrap())
}

/// The names @-referenced in text, in order, each once: (the name, where its @ starts, where it ends) .
pub fn refs_in(text: &str) -> Vec<(String, usize, usize)> {
    let mut out: Vec<(String, usize, usize)> = Vec::new();
    for found in ref_regex().captures_iter(text) {
        let name = found.get(2).or_else(|| found.get(3)).map(|m| m.as_str().to_owned());
        let lead = found.get(1).map_or(0, |m| m.len());
        let whole = found.get(0).unwrap();
        if let Some(name) = name {
            out.push((name, whole.start() + lead, whole.end()));
        }
    }
    out
}

/// A name as plain @ has it: @name, or @{name} when it has characters a bare one can't.
pub fn plain_ref(surface: &str) -> String {
    static BARE: OnceLock<Regex> = OnceLock::new();
    let bare = BARE.get_or_init(|| Regex::new(r"^(?:[\w][\w./:\-]*[\w/]|\w)$").unwrap());
    if bare.is_match(surface) { format!("@{surface}") } else { format!("@{{{surface}}}") }
}

fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// An MCP server's tool as every chat's cards say it (toolnames.label): "Server / Tool".
pub fn mcp_label(name: &str) -> String {
    let Some((server, tool)) = name.strip_prefix("mcp__").and_then(|r| r.split_once("__")) else {
        return name.to_owned();
    };
    let source = match server {
        "mesh" => "Mesh".to_owned(),
        "chat" => "Chat".to_owned(),
        "host" => "Host".to_owned(),
        "emission" => "Emission".to_owned(),
        "multiplex" => "Multiplex".to_owned(),
        "baude" => "Baude".to_owned(),
        "meta" => "Meta".to_owned(),
        "signal" => "Signal".to_owned(),
        other => other.replace('_', " ").split(' ').map(capital).collect::<Vec<_>>().join(" "),
    };
    let title = match (server, tool) {
        ("mesh", "call_op") => "Call operation".to_owned(),
        _ => capital(&tool.replace('_', " ")),
    };
    format!("{source} / {title}")
}

/// A tool's name as its card says it: Claude Code's as they are (Read), Meta's own in words (Move chats), another
/// MCP server's as every chat's cards say it (Mesh / Start session); a call with no name: Changes.
pub fn tool_title(name: &str) -> String {
    let name = name.strip_prefix("mcp__meta__").unwrap_or(name);
    if name.starts_with("mcp__") {
        return mcp_label(name);
    }
    if name.is_empty() {
        return say("meta.tool_changes", &[]);
    }
    if READ_TOOLS.contains(&name) || COMMAND_TOOLS.contains(&name) {
        return name.to_owned();
    }
    capital(&name.replace('_', " ").to_lowercase())
}

fn short(value: &Value) -> String {
    match value {
        Value::Array(items) => items.iter().map(plain).collect::<Vec<_>>().join(", "),
        other => plain(other),
    }
}

fn plain(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        Value::Null => "None".to_owned(),
        other => other.to_string(),
    }
}

fn first_line(text: &str) -> String {
    text.lines().find(|l| !l.trim().is_empty()).unwrap_or("").to_owned()
}

/// What a call of a tool was for, in a line: a file read, a pattern, the command's first line, the URL, the query,
/// a setting and its value, show's what and items, the code's first line; else the arguments joined (200 at most).
pub fn tool_summary(name: &str, input: &Value) -> String {
    let name = name.strip_prefix("mcp__meta__").unwrap_or(name);
    let get = |key: &str| input.get(key).cloned().unwrap_or(Value::Null);
    match name {
        "run_python" => first_line(get("code").as_str().unwrap_or("")),
        "set_setting" => format!("{} → {}", plain(&get("name")), said_value(&get("value"))),
        "show" => [plain_or_empty(&get("what")), short(&get("items"))]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · "),
        "Read" | "Edit" | "Write" | "MultiEdit" | "NotebookEdit" => {
            let path = get("file_path").as_str().or(get("notebook_path").as_str()).unwrap_or("").to_owned();
            path.trim_end_matches('/').rsplit('/').next().unwrap_or("").to_owned()
        }
        "Grep" | "Glob" => plain_or_empty(&get("pattern")),
        "Bash" | "PowerShell" => first_line(get("command").as_str().unwrap_or("")),
        "WebFetch" => plain_or_empty(&get("url")),
        "WebSearch" => plain_or_empty(&get("query")),
        _ => {
            let joined = input
                .as_object()
                .map(|o| {
                    o.values()
                        .filter(|v| !matches!(v, Value::Null) && *v != "" && *v != &Value::Array(vec![]) && !v.as_object().is_some_and(|o| o.is_empty()))
                        .map(short)
                        .collect::<Vec<_>>()
                        .join(" · ")
                })
                .unwrap_or_default();
            joined.chars().take(200).collect()
        }
    }
}

fn plain_or_empty(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        other => plain(other),
    }
}

/// A path under home said with ~ (paths.tilde).
pub fn tilde(path: &str) -> String {
    match std::env::var("HOME") {
        Ok(home) if !home.is_empty() && (path == home || path.starts_with(&format!("{home}/"))) => {
            format!("~{}", &path[home.len()..])
        }
        _ => path.to_owned(),
    }
}

/// How long ago a time was, as the sidebar says it (widgets.time_ago).
pub fn time_ago(t: f64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64());
    let s = (now - t).max(0.0) as u64;
    if t <= 0.0 {
        return String::new();
    }
    match s {
        0..60 => "just now".to_owned(),
        60..3600 => format!("{}m ago", s / 60),
        3600..86_400 => format!("{}h ago", s / 3600),
        _ => format!("{}d ago", s / 86_400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn titles_and_summaries() {
        assert_eq!(tool_title("mcp__meta__move_chats"), "Move chats");
        assert_eq!(tool_title("Read"), "Read");
        assert_eq!(tool_title("mcp__mesh__start_session"), "Mesh / Start session");
        assert_eq!(tool_summary("mcp__meta__set_setting", &json!({"name": "accent", "value": "blue"})), "accent → blue");
        assert_eq!(tool_summary("Read", &json!({"file_path": "/a/b/c.txt"})), "c.txt");
        assert_eq!(tool_summary("mcp__meta__show", &json!({"what": "chats", "items": ["a", "b"]})), "chats · a, b");
    }

    #[test]
    fn refs() {
        let found = refs_in("look at @Planning and @{the build box}, not a@b");
        let names: Vec<_> = found.iter().map(|f| f.0.as_str()).collect();
        assert_eq!(names, ["Planning", "the build box"]);
        assert_eq!(plain_ref("the build box"), "@{the build box}");
    }

    #[test]
    fn values() {
        assert_eq!(said_value(&json!(true)), "on");
        assert_eq!(said_value(&json!(1.25)), "1.25");
        assert_eq!(said_value(&json!(1.0)), "1.0");
        assert_eq!(said_value(&json!("a b")), "\"a b\"");
    }
}
