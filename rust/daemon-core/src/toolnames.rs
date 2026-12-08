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
