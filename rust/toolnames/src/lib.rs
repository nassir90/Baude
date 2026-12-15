//! A tool's name as every app says it (Python's baudelib/toolnames): Claude Code names an MCP server's tool
//! mcp__<server>__<tool>; shown as its server's title and its tool's ("Chat / Ask user", "Slack / Send message").
//! One copy for the daemon (its tool_names, its "doing" lines) and every head (client-core's tool_label).

use std::sync::LazyLock;

pub const SERVERS: &[(&str, &str)] = &[
    ("mesh", "Mesh"),
    ("chat", "Chat"),
    ("host", "Host"),
    ("emission", "Emission"),
    ("multiplex", "Multiplex"),
    ("baude", "Baude"),
    ("meta", "Meta"),
    ("signal", "Signal"),
    ("app", "Baude"),
];
pub const TITLES: &[(&str, &str, &str)] = &[
    ("emission", "tabs_context", "Tabs"),
    ("emission", "javascript_tool", "Run JavaScript"),
    ("emission", "save_pdf", "Save as PDF"),
    ("mesh", "call_op", "Call operation"),
];
pub const BRANDS: &[(&str, &str)] = &[
    ("github", "GitHub"),
    ("gitlab", "GitLab"),
    ("gmail", "Gmail"),
    ("gdrive", "Google Drive"),
    ("google_drive", "Google Drive"),
    ("gcal", "Google Calendar"),
    ("google_calendar", "Google Calendar"),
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
pub fn key(server: &str) -> String {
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
pub fn humanize(identifier: &str) -> String {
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
pub fn server_title(name: &str) -> String {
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

pub static UUID: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"\A[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}\z").unwrap());
pub static FROM_WHERE: LazyLock<regex::Regex> =
    LazyLock::new(|| regex::Regex::new(r"^(claude_ai_|plugin_[^_]+_)").unwrap());

/// mcp__<server>__<tool>: (its server's key, its tool's name); None for a tool not an MCP server's. The server's the
/// longest known key it starts with (a key can have __ in it), else what's before the next __.
pub fn split(name: &str) -> Option<(String, String)> {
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
pub fn capitalized(word: &str) -> String {
    let mut chars = word.chars();
    chars
        .next()
        .map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
}

/// (the server's title, the tool's title) for an MCP server's tool; None for any other.
pub fn describe(name: &str) -> Option<(Option<String>, String)> {
    let (server, mut tool) = split(name)?;
    // (mcp__foo__: no tool named: as it is)
    if tool.is_empty() {
        return None;
    }
    let title =
        if let Some((_, _, title)) = TITLES.iter().find(|(s, t, _)| *s == server && *t == tool) {
            (*title).to_owned()
        } else {
            let bare = FROM_WHERE.replace(&server, "").into_owned();
            // (byte-wise, ASCII case only: a non-ASCII name whose lowercase changes length is never cut mid-character)
            let head = bare.len() + 1;
            if tool.len() > head
                && tool.is_char_boundary(head)
                && tool[..head].eq_ignore_ascii_case(&format!("{bare}_"))
            {
                tool = tool[head..].to_owned();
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
        } else if bare.chars().any(|c| c.is_uppercase()) {
            // (a name written in its own case (a claude.ai connector's "PostHog"): kept as written, its _ spaces)
            Some(bare.replace('_', " "))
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

/// An MCP server's tool as it's shown, "Server / Tool" (unnamed: what a server known only by an id is called); None
/// for a tool not an MCP server's.
pub fn mcp_label(name: &str, unnamed: &str) -> Option<String> {
    let (source, title) = describe(name)?;
    Some(format!("{} / {title}", source.filter(|s| !s.is_empty()).as_deref().unwrap_or(unnamed)))
}
