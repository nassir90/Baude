//! A tool call as a card shows it (toolcards.ToolCard): its name, the line on what it's for, its toggles' words, what
//! its Input view holds (never raw JSON), what came back, and how it ended. Both frontends draw these as they are.

use std::sync::Arc;

use regex::Regex;
use serde_json::Value;

use crate::copy::say;

/// How a call stands (ToolCard.state).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ToolState {
    #[default]
    Running,
    Done,
    Error,
    /// The CLI moved it to a background task: running till the task ends.
    Background,
    /// Its turn ended before it did (stopped with Esc, or a saved chat whose call never got a result).
    Interrupted,
}

impl ToolState {
    /// Drawn in the error red (border and content).
    pub fn red(self) -> bool {
        matches!(self, Self::Error | Self::Interrupted)
    }

    /// A spinner after its line.
    pub fn spins(self) -> bool {
        matches!(self, Self::Running | Self::Background)
    }
}

/// A permission prompt's answer for this call (ToolCard.set_decision): only a denial is said.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    AlwaysAllowed,
    Denied,
}

/// One piece of what a call gave back: text drawn as a code block (lang: its tag, "output" for a task's), or markdown
/// (a subagent's report, a web search's answer).
#[derive(Clone, Debug, PartialEq)]
pub struct Output {
    pub text: String,
    pub lang: String,
    pub markdown: bool,
}

/// An image a call gave back: its encoded bytes (dropped by a frontend once it's decoded) and the file it is, for a
/// Read of one.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub data: Arc<[u8]>,
    pub path: Option<String>,
    pub media_type: Option<String>,
}

/// An artifact Claude published (toolcards.artifact_from_tool).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Artifact {
    pub url: String,
    pub title: String,
    pub path: Option<String>,
    pub icon: Option<String>,
    pub version: Option<u64>,
    pub description: Option<String>,
}

/// A background task the CLI runs a call as (its task_* events, or a <task-notification>).
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Task {
    pub task_id: String,
    pub tool_use_id: Option<String>,
    pub status: String,
    pub task_type: Option<String>,
    pub description: Option<String>,
    pub summary: Option<String>,
    pub output_file: Option<String>,
}

impl Task {
    pub fn running(&self) -> bool {
        self.status.is_empty() || self.status == "running"
    }

    pub fn failed(&self) -> bool {
        matches!(self.status.as_str(), "failed" | "killed" | "error")
    }
}

/// What an Input view holds, part by part, in order (toolcards.tool_input_view).
#[derive(Clone, Debug, PartialEq)]
pub enum InputPart {
    /// Code in a code block: a command, a pattern, a file's contents.
    Code {
        text: String,
        lang: String,
        path: String,
    },
    /// An edit's change: the old lines on red, the new on green, coloured as the file's code.
    Diff {
        old: String,
        new: String,
        path: String,
    },
    /// A path in the code's letters, with a dim note after it (lines 1–40, 3 edits).
    Path { path: String, extra: String },
    /// A line of plain text.
    Text(String),
    /// A line in bold, then a dim note (a question and its header).
    Strong { text: String, dim: String },
    /// Markdown (a prompt).
    Markdown(String),
    /// A web address, as a link.
    Link(String),
    /// A to-do: its mark, its words, struck when done.
    Todo {
        mark: &'static str,
        text: String,
        done: bool,
    },
    /// Labelled rows: a key (in words) and its value.
    Rows(Vec<(String, Value)>),
}

/// Tools whose call asks the person (an Inbox ask in the chat): never folded into a group.
pub const ASKS_PERSON: [&str; 2] = ["mcp__chat__ask_user", "mcp__chat__revise_ask"];
/// A Bot's answer to its task's ask.
pub const ANSWER_TASK: &str = "mcp__mesh__answer_task";
/// What Claude Code moves to the background when asked.
pub const BACKGROUNDABLE: [&str; 4] = ["Bash", "PowerShell", "Agent", "Task"];

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("a valid pattern")
}

/// A tool's name without its MCP server (mcp__mesh__tasks: tasks).
pub fn base(name: &str) -> &str {
    if name.starts_with("mcp__") {
        name.rsplit("__").next().unwrap_or(name)
    } else {
        name
    }
}

/// Baude's own MCP servers by the name each is configured as: its title (toolnames.SERVERS).
const SERVERS: [(&str, &str); 8] = [
    ("mesh", "Mesh"),
    ("chat", "Chat"),
    ("host", "Host"),
    ("emission", "Emission"),
    ("multiplex", "Multiplex"),
    ("baude", "Baude"),
    ("meta", "Meta"),
    ("signal", "Signal"),
];
/// A tool of theirs whose name in words doesn't say it (toolnames.TITLES).
const TITLES: [(&str, &str, &str); 4] = [
    ("emission", "tabs_context", "Tabs"),
    ("emission", "javascript_tool", "Run JavaScript"),
    ("emission", "save_pdf", "Save as PDF"),
    ("mesh", "call_op", "Call operation"),
];
/// Well-known servers written all lower case: as their makers write them (toolnames.BRANDS).
const BRANDS: [(&str, &str); 15] = [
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

/// snake_case / camelCase / kebab-case as words (toolnames.humanize).
pub fn humanize(identifier: &str) -> String {
    let spaced = re(r"([a-z0-9])([A-Z])").replace_all(identifier, "$1 $2");
    spaced
        .replace(['_', '-'], " ")
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn title_words(text: &str) -> String {
    humanize(text)
        .split(' ')
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        })
        .collect::<Vec<String>>()
        .join(" ")
}

/// (the server's title or None for one known only by an id, the tool's title) for an MCP tool (toolnames.describe).
pub fn describe(name: &str) -> Option<(Option<String>, String)> {
    let rest = name.strip_prefix("mcp__")?;
    if name.matches("__").count() < 2 {
        return None;
    }
    let (server, tool) = SERVERS
        .iter()
        .map(|(key, _)| *key)
        .find(|key| rest.starts_with(&format!("{key}__")) && rest.len() > key.len() + 2)
        .map(|key| (key.to_owned(), rest[key.len() + 2..].to_owned()))
        .unwrap_or_else(|| {
            let (s, t) = rest.split_once("__").unwrap_or((rest, ""));
            (s.to_owned(), t.to_owned())
        });
    let bare = re(r"^(claude_ai_|plugin_[^_]+_)")
        .replace(&server, "")
        .into_owned();
    let title =
        if let Some((_, _, title)) = TITLES.iter().find(|(s, t, _)| *s == server && *t == tool) {
            (*title).to_owned()
        } else {
            let mut tool = tool.as_str();
            let prefix = format!("{}_", bare.to_lowercase());
            if tool.to_lowercase().starts_with(&prefix) {
                tool = &tool[prefix.len()..];
            }
            let words = humanize(tool);
            let mut chars = words.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().chain(chars).collect(),
                None => tool.to_owned(),
            }
        };
    let source = if let Some((_, title)) = SERVERS.iter().find(|(key, _)| *key == server) {
        Some((*title).to_owned())
    } else if re(r"^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$").is_match(&bare) {
        None
    } else {
        Some(
            BRANDS
                .iter()
                .find(|(key, _)| *key == bare.to_lowercase())
                .map(|(_, brand)| (*brand).to_owned())
                .unwrap_or_else(|| title_words(&bare)),
        )
    };
    Some((source, title))
}

/// A tool's name as it's shown everywhere (toolnames.label): an MCP server's as "Server / Tool".
pub fn label(name: &str) -> String {
    match describe(name) {
        Some((source, title)) => format!(
            "{} / {title}",
            source.unwrap_or_else(|| say("tool_calls.mcp", &[]))
        ),
        None => name.to_owned(),
    }
}

/// ToolSearch's "select:a,b": the tools it names; None for a search (toolnames.selected).
pub fn selected(query: &Value) -> Option<Vec<String>> {
    let rest = query.as_str()?.strip_prefix("select:")?;
    Some(
        rest.split(',')
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .map(str::to_owned)
            .collect(),
    )
}

/// A value's first line, at most `limit` characters (toolcards._first_line).
pub fn first_line(text: &str, limit: usize) -> String {
    text.trim()
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(limit)
        .collect()
}

fn json_short(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// An answer_task call's answer in a line (toolcards.answer_line).
pub fn answer_line(answer: &Value, text: &Value) -> String {
    let parsed;
    let mut fields = answer;
    if let Some(raw) = answer.as_str()
        && let Ok(value) = serde_json::from_str::<Value>(raw)
    {
        parsed = value;
        fields = &parsed;
    }
    if let Some(map) = fields.as_object() {
        let joined = map
            .iter()
            .map(|(key, value)| format!("{key} = {}", first_line(&json_short(value), 120)))
            .collect::<Vec<_>>()
            .join(" · ");
        return first_line(&joined, 120);
    }
    text.as_str()
        .map(|text| first_line(text, 120))
        .unwrap_or_default()
}

/// What a Write, Edit or Skill's whole result says when it only went through (toolcards.FILE_WRITTEN, SKILL_LAUNCHED).
pub fn said_nothing(base: &str, text: &str, is_error: bool) -> bool {
    if is_error {
        return false;
    }
    let text = text.trim();
    let written = re(concat!(
        r"^(?:The file [^\n]+? has been updated successfully\.",
        r"|File created successfully at: [^\n]+?",
        r"|The file was (?:edited|created|written|updated)\.?)",
        r"(?:\s+\(file state is current in your context[^()\n]*\))?$"
    ));
    (matches!(base, "Edit" | "MultiEdit" | "Write") && written.is_match(text))
        || (base == "Skill" && re(r"^Launching skill: [^\n]+$").is_match(text))
        || (base == "Codex file changes" && text == "completed")
}

/// One line on what a call is for (toolcards.summarize_tool): Claude's description, else what it touches; a command
/// without a description gets nothing.
pub fn summarize(name: &str, input: &Value) -> String {
    let Some(map) = input.as_object() else {
        return String::new();
    };
    if name == "AskUserQuestion"
        && let Some(questions) = input["questions"]
            .as_array()
            .filter(|q| q.first().is_some_and(Value::is_object))
    {
        if let Some(answers) = input["answers"].as_object().filter(|a| !a.is_empty()) {
            return questions
                .iter()
                .filter_map(|q| {
                    let asked = q["question"].as_str()?;
                    let picked = answers.get(asked)?;
                    let head = q["header"]
                        .as_str()
                        .filter(|h| !h.is_empty())
                        .unwrap_or(asked);
                    Some(format!("{head}: {}", json_short(picked)))
                })
                .collect::<Vec<_>>()
                .join(" · ");
        }
        return String::new();
    }
    if name == ANSWER_TASK {
        return answer_line(&input["answer"], &input["text"]);
    }
    if name == "mcp__mesh__call_op"
        && let Some(op) = input["op"].as_str()
    {
        return match input["host"].as_str().filter(|h| !h.is_empty()) {
            Some(host) => format!("{op} on {host}"),
            None => op.to_owned(),
        };
    }
    if name == "ToolSearch"
        && let Some(picked) = selected(&input["query"])
    {
        return picked
            .iter()
            .map(|n| label(n))
            .collect::<Vec<_>>()
            .join(", ");
    }
    if input["command"].is_string()
        && input["description"]
            .as_str()
            .is_none_or(|d| d.trim().is_empty())
    {
        return String::new();
    }
    for key in [
        "description",
        "command",
        "file_path",
        "notebook_path",
        "pattern",
        "url",
        "query",
        "prompt",
        "path",
        "skill",
    ] {
        if let Some(text) = map
            .get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.trim().is_empty())
        {
            return first_line(text, 120);
        }
    }
    String::new()
}

/// What a card's Input toggle says (toolcards._input_word): Command, Prompt, Diff or Input.
pub fn input_word(base: &str) -> String {
    say(
        match base {
            "Bash" | "BashOutput" | "PowerShell" => "common.command",
            "Task" | "Agent" => "common.prompt",
            "Edit" | "MultiEdit" => "tool_calls.diff",
            _ => "meta.input",
        },
        &[],
    )
}

/// A file's language by its extension (toolcards.LANG_BY_EXT).
pub fn lang_of(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, ext)| ext).unwrap_or("");
    match ext {
        "py" => "python",
        "js" => "javascript",
        "ts" => "typescript",
        "sh" => "bash",
        "rs" => "rust",
        "go" => "go",
        "json" => "json",
        "md" => "markdown",
        "html" => "html",
        "css" => "css",
        "c" | "h" => "c",
        "cpp" => "cpp",
        "java" => "java",
        "rb" => "ruby",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "sql" => "sql",
        "tsx" => "tsx",
        "jsx" => "jsx",
        _ => "",
    }
}

fn rows(input: &Value, skip: &[&str]) -> Option<InputPart> {
    let rows: Vec<_> = input
        .as_object()?
        .iter()
        .filter(|(key, value)| {
            !skip.contains(&key.as_str())
                && !matches!(value, Value::Null)
                && *value != &Value::String(String::new())
                && *value != &Value::Array(vec![])
                && *value != &Value::Object(Default::default())
        })
        .map(|(key, value)| (humanize(key), value.clone()))
        .collect();
    (!rows.is_empty()).then_some(InputPart::Rows(rows))
}

/// How a row's value reads (toolcards._value_widget): None for one that's code (a multi-line string) or nested.
pub fn value_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) if text.contains('\n') => None,
        Value::String(text) => Some(text.clone()),
        Value::Bool(on) => Some(say(
            if *on {
                "tool_calls.yes"
            } else {
                "tool_calls.no"
            },
            &[],
        )),
        Value::Number(n) => Some(n.to_string()),
        Value::Array(items) if items.iter().all(|x| !x.is_object() && !x.is_array()) => {
            Some(items.iter().map(json_short).collect::<Vec<_>>().join(", "))
        }
        Value::Array(items)
            if items
                .iter()
                .all(|x| x.as_object().is_some_and(|o| o.len() == 1)) =>
        {
            Some(
                items
                    .iter()
                    .filter_map(|x| x.as_object()?.values().next().map(json_short))
                    .collect::<Vec<_>>()
                    .join(", "),
            )
        }
        _ => None,
    }
}

/// What a call's Input view holds (toolcards.tool_input_view): never raw JSON, never the description again.
pub fn input_view(name: &str, input: &Value) -> Vec<InputPart> {
    let mut out = Vec::new();
    let Some(map) = input.as_object().filter(|m| !m.is_empty()) else {
        return out;
    };
    let text = |key: &str| {
        map.get(key)
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned()
    };
    let base = base(name);
    let rest = match base {
        "Bash" | "BashOutput" | "PowerShell" if map.contains_key("command") => {
            let shell = if base == "PowerShell" {
                "powershell"
            } else {
                "bash"
            };
            out.push(InputPart::Code {
                text: text("command"),
                lang: shell.into(),
                path: String::new(),
            });
            rows(input, &["command", "description"])
        }
        "Codex file changes" => {
            for change in input["changes"].as_array().into_iter().flatten() {
                out.push(InputPart::Path {
                    path: change["path"].as_str().unwrap_or("").into(),
                    extra: String::new(),
                });
                out.push(InputPart::Code {
                    text: change["diff"].as_str().unwrap_or("").into(),
                    lang: "diff".into(),
                    path: String::new(),
                });
            }
            rows(input, &["changes"])
        }
        "Edit" if map.contains_key("file_path") => {
            if input["replace_all"] == true {
                out.push(InputPart::Text(say("tool_calls.all_occurrences", &[])));
            }
            out.push(InputPart::Diff {
                old: text("old_string"),
                new: text("new_string"),
                path: text("file_path"),
            });
            None
        }
        "MultiEdit" if map.contains_key("file_path") => {
            let edits = input["edits"].as_array().cloned().unwrap_or_default();
            out.push(InputPart::Path {
                path: text("file_path"),
                extra: say("tool_calls.edits", &[("n", edits.len().into())]),
            });
            for edit in edits {
                out.push(InputPart::Diff {
                    old: edit["old_string"].as_str().unwrap_or("").into(),
                    new: edit["new_string"].as_str().unwrap_or("").into(),
                    path: text("file_path"),
                });
            }
            None
        }
        "Write" if map.contains_key("file_path") => {
            let content = text("content");
            let lines: Vec<&str> = content.lines().collect();
            out.push(InputPart::Text(say(
                "tool_calls.line_count",
                &[("n", lines.len().into())],
            )));
            let mut shown = lines
                .iter()
                .take(2000)
                .copied()
                .collect::<Vec<_>>()
                .join("\n");
            if lines.len() > 2000 {
                shown.push('\n');
                shown.push_str(&say(
                    "tool_calls.more_lines",
                    &[("n", (lines.len() - 2000).into())],
                ));
            }
            let path = text("file_path");
            out.push(InputPart::Code {
                text: shown,
                lang: lang_of(&path).into(),
                path,
            });
            None
        }
        "Read" if map.contains_key("file_path") => {
            let offset = input["offset"].as_u64();
            let limit = input["limit"].as_u64();
            let extra = if offset.is_some() || limit.is_some() {
                let start = offset.filter(|o| *o > 0).unwrap_or(1);
                match limit {
                    Some(limit) => say(
                        "code_view.lines",
                        &[
                            ("start", start.into()),
                            ("end", (start + limit).saturating_sub(1).into()),
                        ],
                    ),
                    None => say("tool_calls.from_line", &[("start", start.into())]),
                }
            } else {
                String::new()
            };
            out.push(InputPart::Path {
                path: text("file_path"),
                extra,
            });
            rows(input, &["file_path", "offset", "limit"])
        }
        "Grep" | "Glob" if map.contains_key("pattern") => {
            let lang = if base == "Grep" { "regex" } else { "glob" };
            out.push(InputPart::Code {
                text: text("pattern"),
                lang: lang.into(),
                path: String::new(),
            });
            rows(input, &["pattern"])
        }
        "WebFetch" if map.contains_key("url") => {
            out.push(InputPart::Link(text("url")));
            if !text("prompt").is_empty() {
                out.push(InputPart::Markdown(text("prompt")));
            }
            None
        }
        "Task" | "Agent" if map.contains_key("prompt") => {
            out.push(InputPart::Markdown(text("prompt")));
            rows(input, &["prompt", "description"])
        }
        "AskUserQuestion" if input["questions"].is_array() => {
            let answers = input["answers"].as_object().cloned().unwrap_or_default();
            for q in input["questions"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|q| q.is_object())
            {
                let asked = q["question"].as_str().unwrap_or("").to_owned();
                out.push(InputPart::Strong {
                    text: asked.clone(),
                    dim: String::new(),
                });
                for option in q["options"].as_array().into_iter().flatten() {
                    let (label, desc) = match option {
                        Value::Object(_) => (
                            json_short(&option["label"]),
                            option["description"].as_str().unwrap_or("").to_owned(),
                        ),
                        other => (json_short(other), String::new()),
                    };
                    out.push(InputPart::Strong {
                        text: format!("  •  {label}"),
                        dim: desc,
                    });
                }
                if let Some(answer) = answers.get(&asked) {
                    out.push(InputPart::Text(format!("  →  {}", json_short(answer))));
                }
            }
            // (the bullets aren't bold: Strong's text is drawn plain when it starts with its indent)
            None
        }
        "TodoWrite" if input["todos"].is_array() => {
            for todo in input["todos"].as_array().into_iter().flatten() {
                let status = todo["status"].as_str().unwrap_or("");
                let words = todo["content"]
                    .as_str()
                    .or(todo["activeForm"].as_str())
                    .unwrap_or("")
                    .to_owned();
                out.push(InputPart::Todo {
                    mark: match status {
                        "completed" => "☑",
                        "in_progress" => "◐",
                        _ => "☐",
                    },
                    text: words,
                    done: status == "completed",
                });
            }
            None
        }
        _ if name == "mcp__mesh__call_op" => input["args"]
            .is_object()
            .then(|| rows(&input["args"], &[]))
            .flatten(),
        "ToolSearch" if selected(&input["query"]).is_some() => {
            for picked in selected(&input["query"]).unwrap_or_default() {
                out.push(InputPart::Text(label(&picked)));
            }
            rows(input, &["query"])
        }
        _ => rows(input, &[]),
    };
    out.extend(rest);
    out
}

/// Whether an artifact link's URL is claude.ai's (toolcards.ARTIFACT_URL).
pub fn artifact_url() -> Regex {
    re(r"https://claude\.ai/(?:code/)?artifact/[A-Za-z0-9_-]+")
}

/// The title a published page says it has (toolcards.html_title): an HTML file's <title>, a Markdown file's first #.
pub fn html_title(path: &str) -> Option<String> {
    let bytes = std::fs::read(path).ok()?;
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(200_000)]).into_owned();
    if let Some(caps) = re(r"(?is)<title[^>]*>(.*?)</title>").captures(&head) {
        let words = caps[1].split_whitespace().collect::<Vec<_>>().join(" ");
        let words = words
            .replace("&amp;", "&")
            .replace("&lt;", "<")
            .replace("&gt;", ">")
            .replace("&quot;", "\"")
            .replace("&#39;", "'");
        return (!words.is_empty()).then_some(words);
    }
    re(r"(?m)^#\s+(.+)$")
        .captures(&head)
        .map(|caps| caps[1].trim().to_owned())
}

/// What an Artifact call published (toolcards.artifact_from_tool), or None.
pub fn artifact_from_tool(input: &Value, result: &str) -> Option<Artifact> {
    let published = re(&format!(
        r"Published (\S+) at ({})",
        artifact_url().as_str()
    ));
    let caps = published.captures(result);
    let mut url = caps.as_ref().map(|c| c[2].to_owned());
    if url.is_none() && input["type_url"].as_str().is_some_and(|t| !t.is_empty()) {
        url = artifact_url().find(result).map(|m| m.as_str().to_owned());
    }
    let url = url?;
    let path = caps
        .as_ref()
        .map(|c| c[1].to_owned())
        .or_else(|| input["file_path"].as_str().map(str::to_owned));
    let version = re(r"\(Version (\d+)")
        .captures(result)
        .and_then(|c| c[1].parse().ok());
    let icon = re(r#"Icon: "([\w-]+)""#)
        .captures(result)
        .map(|c| c[1].to_owned())
        .or_else(|| input["icon"].as_str().map(str::to_owned));
    let title = input["title"]
        .as_str()
        .filter(|t| !t.is_empty())
        .map(str::to_owned)
        .or_else(|| path.as_deref().and_then(html_title))
        .or_else(|| {
            let path = path.as_deref()?;
            let stem = path
                .rsplit('/')
                .next()?
                .rsplit_once('.')
                .map_or(path, |(stem, _)| stem);
            let words = humanize(stem);
            let mut chars = words.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
        })
        .unwrap_or_else(|| say("artifacts.untitled", &[]));
    Some(Artifact {
        url,
        title,
        path,
        icon,
        version,
        description: input["description"].as_str().map(str::to_owned),
    })
}

/// The ask an ask_user or revise_ask call made (its result's ask id), or None (toolcards.ask_made).
pub fn ask_made(text: &str) -> Option<String> {
    let mut got: Value = serde_json::from_str(text).ok()?;
    if let Some(content) = got["content"].as_array() {
        let joined: String = content.iter().filter_map(|c| c["text"].as_str()).collect();
        got = serde_json::from_str(&joined).ok()?;
    }
    got["ask"]
        .as_str()
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
}

/// What an answer_task call came back with ({task, run, values or text}), or None (toolcards.answer_result).
pub fn answer_result(text: &str) -> Option<Value> {
    let mut got: Value = serde_json::from_str(text).ok()?;
    if let Some(content) = got["content"].as_array() {
        let joined: String = content.iter().filter_map(|c| c["text"].as_str()).collect();
        got = serde_json::from_str(&joined).ok()?;
    }
    got["task"].is_string().then_some(got)
}

/// One tool call, as its card shows it.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub input: Value,
    /// All of its input has come (not while it streams in).
    pub input_whole: bool,
    /// Its input as it streams in (input_json_delta), till it parses.
    pub partial: String,
    pub state: ToolState,
    pub outputs: Vec<Output>,
    pub pictures: Vec<Picture>,
    /// An image that couldn't be decoded says so in its place.
    pub undecoded: usize,
    pub artifact: Option<Artifact>,
    pub decision: Option<Decision>,
    /// Waiting on the person to allow it (a permission prompt): the request's id.
    pub asking: Option<String>,
    /// A task's ask answered (answer_task's result).
    pub answer: Option<Value>,
    /// The ask (an Inbox ask's id) an ask_user call made.
    pub ask: Option<String>,
    pub task: Option<Task>,
    /// A subagent's final report, once it's said.
    pub report: Option<String>,
    /// Asked to move to the background: its Background button hidden meanwhile.
    pub moving: bool,
    /// The subagent's call it ran inside (a nested call), if any.
    pub parent: Option<String>,
    /// A mesh chat call's reply (mesh.rs): the chat started or messaged, what it said back, how the wait went.
    pub mesh: Option<Value>,
    /// A message that couldn't be sent: why, under its bubble.
    pub failure: Option<String>,
    /// A mesh call's chat as the hosts here list it (History::set_meshes), and where it is.
    pub listed: Option<(crate::state::HostItem, super::mesh::Listed)>,
    /// The Inbox ask it made (an ask_user call's), or its host made of it (an AskUserQuestion's), while it waits:
    /// drawn in the call's place, or its form's (History::set_asks).
    pub inbox: Option<crate::ask_card::Shown>,
    /// Its ask was shown, and is out of the Inbox now (answered): the call's own card, Answered in the Inbox.
    pub inbox_seen: bool,
}

impl ToolCall {
    pub fn new(id: &str, name: &str) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            input: Value::Object(Default::default()),
            ..Default::default()
        }
    }

    pub fn base(&self) -> &str {
        base(&self.name)
    }

    /// The name in bold at its line's start: "Server / Tool", or "Answered <task>".
    pub fn title(&self) -> String {
        match self.answer.as_ref().and_then(|a| a["task"].as_str()) {
            Some(task) => say("tool_calls.answered_task", &[("task", task.into())]),
            None => label(&self.name),
        }
    }

    /// Whether its title is cut at 40 characters with … (a long name, or a task's answer).
    pub fn title_cut(&self) -> bool {
        self.answer.is_some() || self.title().chars().count() > 40
    }

    /// The line on what it's for, without its dim tail.
    pub fn summary(&self) -> String {
        match &self.answer {
            Some(answer) => answer_line(&answer["values"], &answer["text"]),
            None => summarize(&self.name, &self.input),
        }
    }

    /// Whether the summary is drawn in the code's letters (a search's pattern, as it's written).
    pub fn summary_mono(&self) -> bool {
        matches!(self.base(), "Grep" | "Glob")
            && !self.summary().is_empty()
            && self.summary() == first_line(self.input["pattern"].as_str().unwrap_or(""), 120)
    }

    /// Whether the summary is the path of an image it read: the link that opens it.
    pub fn summary_image_link(&self) -> Option<String> {
        let path = self.pictures.iter().find_map(|p| p.path.clone())?;
        (self.summary() == first_line(&path, 120)).then_some(path)
    }

    /// The dim words after the summary: "· interrupted", "· denied".
    pub fn tail(&self) -> Vec<String> {
        let mut tail = Vec::new();
        if self.state == ToolState::Interrupted {
            tail.push(say("meta.interrupted", &[]));
        }
        if self.decision == Some(Decision::Denied) {
            tail.push(say("tool_calls.denied", &[]));
        }
        tail
    }

    pub fn input_word(&self) -> String {
        if self.is_mesh() {
            return self.mesh_toggle();
        }
        input_word(self.base())
    }

    /// Whether it has an Input toggle: not a plain Read's (the header shows its path), a WebSearch's of only its
    /// query, one interrupted before its input came, nor an AskUserQuestion's being asked (its form says it).
    pub fn has_input(&self) -> bool {
        let map = self.input.as_object();
        let redundant = (self.name == "Read"
            && !(self.input["offset"].as_u64().is_some_and(|o| o > 0)
                || self.input["limit"].as_u64().is_some_and(|l| l > 0)
                || self.input["pages"].is_string()))
            || (self.name == "WebSearch"
                && map.is_some_and(|m| !m.is_empty() && m.keys().all(|k| k == "query")));
        !redundant && !(self.state == ToolState::Interrupted && !self.input_whole)
    }

    /// What its Input view holds.
    pub fn input_view(&self) -> Vec<InputPart> {
        input_view(&self.name, &self.input)
    }

    /// Whether the input opens by itself (asked whether to allow it: what it would run, opened; not a question's).
    pub fn opened_to_ask(&self) -> bool {
        self.asking.is_some() && self.has_input() && self.base() != "AskUserQuestion"
    }

    /// The second toggle's word, if it has one: Output, or Error for a failed one; a subagent's View in its place
    /// (Output only as Error on failure).
    pub fn output_word(&self) -> Option<String> {
        if self.is_subagent() && self.state != ToolState::Error {
            return None;
        }
        (!self.outputs.is_empty() || (self.state == ToolState::Error && self.is_subagent())).then(
            || {
                say(
                    if self.state == ToolState::Error {
                        "meta.error"
                    } else {
                        "meta.output"
                    },
                    &[],
                )
            },
        )
    }

    /// A subagent's call: Prompt then View (opening it in the side panel's Subagents page).
    pub fn is_subagent(&self) -> bool {
        matches!(self.base(), "Agent" | "Task")
    }

    /// Whether a Background button is offered (a command or subagent running in a Claude Code chat).
    pub fn offers_background(&self, claude: bool) -> bool {
        claude
            && BACKGROUNDABLE.contains(&self.base())
            && self.state == ToolState::Running
            && self.asking.is_none()
            && !self.moving
    }

    /// Whether it never joins a group (an Inbox ask's call, a mesh chat's card).
    pub fn stands_alone(&self) -> bool {
        ASKS_PERSON.contains(&self.name.as_str()) || super::mesh::is_mesh(&self.name)
    }

    /// Takes in more of its streaming input (input_json_delta).
    pub fn add_partial(&mut self, chunk: &str) {
        self.partial.push_str(chunk);
        if let Ok(input) = serde_json::from_str::<Value>(&self.partial) {
            self.input = input;
        }
    }

    pub fn set_input(&mut self, input: &Value) {
        if input.is_object() {
            self.input = input.clone();
        }
        self.input_whole = true;
    }

    /// Its result (ToolCard.set_result).
    pub fn set_result(&mut self, content: &Value, is_error: bool) {
        self.asking = None;
        let mut texts = Vec::new();
        for part in content
            .as_array()
            .cloned()
            .unwrap_or_else(|| vec![content.clone()])
        {
            match &part {
                Value::Object(_)
                    if part["type"] == "image" && part["source"]["data"].is_string() =>
                {
                    use base64::Engine;
                    match base64::engine::general_purpose::STANDARD
                        .decode(part["source"]["data"].as_str().unwrap_or(""))
                    {
                        Ok(data) => self.pictures.push(Picture {
                            data: data.into(),
                            path: (self.base() == "Read")
                                .then(|| self.input["file_path"].as_str().map(str::to_owned))
                                .flatten(),
                            media_type: part["source"]["media_type"].as_str().map(str::to_owned),
                        }),
                        Err(_) => self.undecoded += 1,
                    }
                }
                Value::Object(_) => texts.push(part["text"].as_str().unwrap_or("").to_owned()),
                Value::String(text) if !text.is_empty() => texts.push(text.clone()),
                Value::Null => {}
                other if !other.is_string() => texts.push(other.to_string()),
                _ => {}
            }
        }
        let text = texts
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        if self.is_mesh() && self.mesh_result(&text, is_error) {
            return;
        }
        if let Some(task) = &mut self.task
            && let Some(caps) = re(r"Output is being written to: (\S+)").captures(&text)
            && task.output_file.is_none()
        {
            task.output_file = Some(caps[1].trim_end_matches('.').to_owned());
        }
        let base = self.base().to_owned();
        if !text.is_empty() && self.is_subagent() && !text.starts_with("Async agent launched") {
            if self.report.as_deref() != Some(text.trim()) {
                self.report = Some(text.trim().to_owned());
                self.outputs.push(Output {
                    text: text.clone(),
                    lang: String::new(),
                    markdown: true,
                });
            }
        } else if self.name == ANSWER_TASK
            && !is_error
            && let Some(got) = answer_result(&text)
        {
            self.answer = Some(got);
        } else if ASKS_PERSON.contains(&self.name.as_str())
            && !is_error
            && let Some(ask) = ask_made(&text)
        {
            self.ask = Some(ask);
        } else if !text.is_empty()
            && !is_error
            && base == "WebSearch"
            && !text.trim_start().starts_with(['{', '['])
        {
            self.outputs.push(Output {
                text: text.clone(),
                lang: String::new(),
                markdown: true,
            });
        } else if !text.is_empty() && !said_nothing(&base, &text, is_error) {
            self.add_output(&text, "");
        }
        self.artifact = (base == "Artifact")
            .then(|| artifact_from_tool(&self.input, &text))
            .flatten();
        let in_background = self.task.as_ref().is_some_and(Task::running);
        self.state = if is_error {
            ToolState::Error
        } else if in_background {
            ToolState::Background
        } else {
            ToolState::Done
        };
    }

    /// A piece of output, cut past 200,000 characters (ToolCard.add_output_text).
    pub fn add_output(&mut self, text: &str, lang: &str) {
        let shown = if text.chars().count() < 200_000 {
            text.to_owned()
        } else {
            let cut: String = text.chars().take(200_000).collect();
            format!(
                "{cut}\n{}",
                say(
                    "tool_calls.cut_chars",
                    &[("n", text.chars().count().into())]
                )
            )
        };
        self.outputs.push(Output {
            text: shown,
            lang: lang.into(),
            markdown: false,
        });
    }

    /// The CLI made it a background task (ToolCard.bind_task).
    pub fn bind_task(&mut self, task: Task) {
        self.task = Some(task);
        if self.state == ToolState::Done {
            self.state = ToolState::Background;
        }
    }

    /// Its background task ended (ToolCard.finish_task): its report or output, and how.
    pub fn finish_task(&mut self, task: Task, tail: Option<String>) {
        let local_bash = task.task_type.as_deref() == Some("local_bash");
        if let Some(summary) = task.summary.as_deref().filter(|s| !s.trim().is_empty())
            && !local_bash
            && self.report.as_deref() != Some(summary.trim())
        {
            self.report = Some(summary.trim().to_owned());
            self.outputs.push(Output {
                text: summary.to_owned(),
                lang: String::new(),
                markdown: true,
            });
        }
        if let Some(out) = tail.filter(|t| !t.is_empty() && local_bash) {
            self.add_output(&out, "output");
        } else if local_bash && let Some(summary) = task.summary.as_deref() {
            self.add_output(summary, &task.status);
        }
        self.state = if task.status == "completed" {
            ToolState::Done
        } else {
            ToolState::Error
        };
        self.task = Some(task);
    }

    /// Its turn ended without its result: interrupted, not spinning for ever.
    pub fn interrupt(&mut self) {
        if self.state == ToolState::Running {
            self.asking = None;
            self.state = ToolState::Interrupted;
        }
    }

    /// Whether it has pictures or an artifact line to show under its line, not behind a toggle.
    pub fn has_media(&self) -> bool {
        !self.pictures.is_empty() || self.undecoded > 0 || self.artifact.is_some()
    }
}

/// The last `limit` bytes of a task's output file, "… " before them when cut (toolcards.read_tail).
pub fn read_tail(path: &str, limit: u64) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return String::new();
    };
    let size = file.seek(SeekFrom::End(0)).unwrap_or(0);
    let _ = file.seek(SeekFrom::Start(size.saturating_sub(limit)));
    let mut data = Vec::new();
    let _ = file.read_to_end(&mut data);
    let text = String::from_utf8_lossy(&data).into_owned();
    if size > limit {
        format!("… {text}")
    } else {
        text
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn mcp_tools_are_named_server_slash_tool() {
        assert_eq!(label("mcp__mesh__tasks"), "Mesh / Tasks");
        assert_eq!(label("mcp__github__create_issue"), "GitHub / Create issue");
        assert_eq!(label("mcp__mesh__call_op"), "Mesh / Call operation");
        assert_eq!(
            label("mcp__claude_ai_Slack__slack_send_message"),
            "Slack / Send message"
        );
        assert_eq!(label("Bash"), "Bash");
        let card = ToolCall {
            name: "ToolSearch".into(),
            input: json!({"query": "select:mcp__mesh__tasks,Read"}),
            ..Default::default()
        };
        assert_eq!(card.summary(), "Mesh / Tasks, Read");
    }

    #[test]
    fn a_result_that_only_says_it_went_through_has_no_output() {
        assert!(said_nothing(
            "Edit",
            "The file /a/b.py has been updated successfully.",
            false
        ));
        assert!(said_nothing(
            "Write",
            "File created successfully at: /a/b.py",
            false
        ));
        assert!(said_nothing("Edit", "The file was edited.", false));
        assert!(said_nothing(
            "Edit",
            "The file /a/b.py has been updated successfully. (file state is current in your context — no need to Read it back)",
            false
        ));
        assert!(said_nothing("Skill", "Launching skill: review", false));
        assert!(!said_nothing(
            "Edit",
            "The file /a/b.py has been updated successfully.",
            true
        ));
        assert!(!said_nothing(
            "Bash",
            "File created successfully at: x",
            false
        ));
        let mut card = ToolCall::new("1", "Edit");
        card.set_input(&json!({"file_path": "/a/b.py", "old_string": "a", "new_string": "b"}));
        card.set_result(
            &json!("The file /a/b.py has been updated successfully."),
            false,
        );
        assert_eq!(card.output_word(), None);
        assert_eq!(card.input_word(), "Diff");
        assert!(matches!(card.input_view()[0], InputPart::Diff { .. }));
    }

    #[test]
    fn commands_without_a_description_say_nothing_on_their_line() {
        assert_eq!(summarize("Bash", &json!({"command": "ls"})), "");
        assert_eq!(
            summarize(
                "Bash",
                &json!({"command": "ls", "description": "List files"})
            ),
            "List files"
        );
        assert_eq!(
            summarize("Read", &json!({"file_path": "/a/b.py"})),
            "/a/b.py"
        );
    }

    #[test]
    fn a_failed_subagent_has_error_and_a_running_one_offers_background() {
        let mut card = ToolCall::new("1", "Agent");
        card.set_input(&json!({"prompt": "go", "description": "Look"}));
        assert!(card.offers_background(true));
        assert!(!card.offers_background(false));
        assert_eq!(card.input_word(), "Prompt");
        card.set_result(&json!("it broke"), true);
        assert_eq!(card.output_word().as_deref(), Some("Error"));
        assert!(card.state.red());
    }

    #[test]
    fn an_artifact_publish_is_read_from_its_result() {
        let got = artifact_from_tool(
            &json!({"file_path": "/x/ops_dashboard.html"}),
            "Published /x/ops_dashboard.html at https://claude.ai/artifact/abc-1 (Version 2) Icon: \"chart\".",
        )
        .unwrap();
        assert_eq!(got.url, "https://claude.ai/artifact/abc-1");
        assert_eq!(got.version, Some(2));
        assert_eq!(got.title, "Ops dashboard");
    }
}
