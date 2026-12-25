//! What a transcript tells of a chat's background tasks: that a call started one, that one ended and how; and whether
//! its host still lists one as running. Read by the chat itself (history, the web's too) and the side panel's pages
//! (work).

use baude_wire::types::{Session, SessionState};
use regex::Regex;

fn backgrounded() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"^\s*Command (?:running in background|was manually backgrounded by user) with ID: (\S+?)\.?\s+Output is being written to: (\S+)",
        )
        .unwrap()
    })
}

/// What a call's result says it started in the background: the task's id, and the file a command writes to (none for a
/// subagent). None if it didn't.
pub fn started(result: &str) -> Option<(String, Option<String>)> {
    if let Some(m) = backgrounded().captures(result) {
        return Some((m[1].to_owned(), Some(m[2].trim_end_matches('.').to_owned())));
    }
    let agent = result.trim_start().starts_with("Async agent launched").then(|| agent_id().captures(result)).flatten()?;
    Some((agent[1].to_owned(), None))
}

fn agent_id() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"agentId: (\w+)").unwrap())
}

/// Whether a chat's listing says its agent still runs a background task.
pub fn runs(task: &str, agent: bool, listing: &Session) -> bool {
    if listing.state == Some(SessionState::Stopped) {
        return false;
    }
    match &listing.running_tasks {
        Some(running) => running.iter().any(|id| id == task),
        // (an older host, without running_tasks: at least a command missing from commands has ended)
        None => agent || listing.commands.iter().flatten().any(|c| c.id == task),
    }
}

/// Tags parsed from a `<task-notification>` block.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TaskNotification {
    pub status: String,
    pub summary: String,
    pub task_id: String,
    pub tool_use_id: String,
    pub output_file: String,
    pub result: String,
    pub usage: String,
}

/// What a <task-notification> says: its tags, or None for other text.
pub fn task_notification(text: &str) -> Option<TaskNotification> {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?s)^\s*<task-notification>(.*?)(?:</task-notification>|\z)").unwrap()
    });
    let body = re.captures(text)?.get(1)?.as_str().to_owned();
    let tag = |name: &str| {
        Regex::new(&format!(r"(?s)<{name}>(.*?)</{name}>"))
            .ok()
            .and_then(|re| re.captures(&body))
            .map(|c| c[1].trim().to_owned())
            .unwrap_or_default()
    };
    Some(TaskNotification {
        status: tag("status"),
        summary: tag("summary"),
        task_id: tag("task-id"),
        tool_use_id: tag("tool-use-id"),
        output_file: tag("output-file"),
        result: tag("result"),
        usage: tag("usage"),
    })
}
