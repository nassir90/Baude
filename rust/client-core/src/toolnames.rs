//! How a tool call is named where it's shown (baudelib/toolnames.py): a permission's title, a tool's name as people
//! read it (an MCP server's as "Server / Tool", a call named by its title cut to its first line).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

/// A title that names a call nothing else names: at most this long.
pub const TITLE_MOST: usize = 40;

static NAME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]+$").unwrap());
static WEB_SEARCH: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"^"(.*)" on (\S+)$"#).unwrap());

/// Whether a call's name is a sentence about it (ACP's title) rather than a tool's name, or one of its own arguments.
pub fn is_title(name: &str, input: Option<&Value>) -> bool {
    !NAME.is_match(name)
        || (!name.starts_with("mcp__")
            && input.and_then(Value::as_object).is_some_and(|args| {
                args.values()
                    .any(|v| v.as_str().is_some_and(|v| v.trim() == name.trim()))
            }))
}

/// A title's first line, at most TITLE_MOST characters (… where cut).
pub fn cut_title(title: &str) -> String {
    let first = title.trim().lines().next().unwrap_or("").trim();
    if first.chars().count() <= TITLE_MOST {
        first.to_owned()
    } else {
        let cut: String = first.chars().take(TITLE_MOST - 1).collect();
        format!("{}…", cut.trim_end())
    }
}

/// "snake_case_words" as "Snake case words".
pub fn humanize(name: &str) -> String {
    let words = name.replace(['_', '-'], " ");
    let mut chars = words.trim().chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

/// (server, tool) of an MCP tool's name (mcp__server__tool), else None.
pub fn split(name: &str) -> Option<(&str, &str)> {
    name.strip_prefix("mcp__")?.split_once("__")
}

/// A tool's name as it's shown: an MCP server's as "Server / Tool", a web search title as "WebSearch", a title cut
/// to its first line, any other as it is.
pub fn label(name: &str) -> String {
    if let Some(m) = WEB_SEARCH.captures(name.trim())
        && (m[2].eq_ignore_ascii_case("web") || m[2].contains('.'))
    {
        return "WebSearch".into();
    }
    if is_title(name, None) {
        return cut_title(name);
    }
    match split(name) {
        Some((server, tool)) => {
            let bare = server
                .trim_start_matches("claude_ai_")
                .split_once("plugin_")
                .map_or(server, |(_, rest)| {
                    rest.split_once('_').map_or(rest, |(_, r)| r)
                });
            let tool = tool.strip_prefix(&format!("{bare}_")).unwrap_or(tool);
            format!("{} / {}", humanize(bare), humanize(tool))
        }
        None => name.to_owned(),
    }
}

/// A permission's call title (its description or title argument), or its tool's name when the call has none.
pub fn permission_title(name: &str, input: Option<&Value>) -> String {
    let described = input
        .and_then(|i| i.get("description").or_else(|| i.get("title")))
        .and_then(Value::as_str)
        .map(|d| d.split_whitespace().collect::<Vec<_>>().join(" "))
        .filter(|d| !d.is_empty());
    if let Some(d) = described {
        return d;
    }
    if name.is_empty() {
        String::new()
    } else {
        label(name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn names() {
        assert_eq!(
            permission_title("Bash", Some(&json!({"command": "ls"}))),
            "Bash"
        );
        assert_eq!(
            permission_title("Bash", Some(&json!({"description": "List  files"}))),
            "List files"
        );
        assert_eq!(label("mcp__mesh__start_session"), "Mesh / Start session");
        assert_eq!(label(r#""rust gpui" on Web"#), "WebSearch");
        assert!(label("ls -la && echo done and a very long command line here").ends_with('…'));
    }
}
