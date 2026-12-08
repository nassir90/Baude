//! The MCP servers a chat's agent has of this host, and the rules that let their tools run without asking
//! (serversessions.agent_tools): the chat's own tools, every chat's; its browser, every chat's; the mesh's, a Bot's and
//! its chats'; a Bot's terminals. Each is this binary, run as that tool server (tools/), on this host's socket.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use baude_wire::types::BotRef;
use serde_json::{Value, json};

use crate::{
    server::Server,
    state::Session,
};

const TOOLED: [&str; 4] = ["claude", "pi", "codex", "antigravity"];
pub(crate) const ASKED: [&str; 5] = [
    "set_task",
    "run_task",
    "inline_task",
    "call_op",
    "start_session",
];

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// The host's socket, as its serve was given it (what the tool servers connect to).
pub(crate) fn set_socket(path: &Path) {
    let path = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let _ = SOCKET.set(path);
}

fn names(list: &str) -> Vec<String> {
    let tools: Vec<Value> = serde_json::from_str(list).expect("tools list");
    tools
        .iter()
        .filter_map(|t| t["name"].as_str().map(str::to_owned))
        .collect()
}

/// The browser profile its browser tools drive (Session.browser_as).
pub(crate) fn browser_as(server: &Server, session: &Session) -> BotRef {
    if let Some(named) = session.meta.browser_profile.as_deref().filter(|n| !n.trim().is_empty())
    {
        let named: String = crate::text::words(named)
            .join(" ")
            .chars()
            .take(60)
            .collect();
        return BotRef { id: format!("profile:{named}"), name: Some(Some(named)) };
    }
    match crate::bot::bot_of(server, session) {
        Some(bot) => BotRef { id: bot.id, name: bot.name },
        None => BotRef { id: "chats".into(), name: Some(Some("Chats".into())) },
    }
}

/// What claude's started with for them: --mcp-config, the rules (claude's --allowedTools, put first among the chat's
/// own) and the --settings that asks about a new session; None for an agent that has none.
pub(crate) struct Tools {
    pub config: Value,
    pub rules: Vec<String>,
    pub settings: Option<Value>,
}

pub(crate) fn agent_tools(server: &Server, session: &Session) -> Option<Tools> {
    let program = crate::sessions::program(session.meta.model.as_deref());
    if !TOOLED.contains(&program) || session.meta.ephemeral {
        return None;
    }
    let exe = std::env::current_exe().ok()?.to_string_lossy().into_owned();
    let socket = SOCKET.get()?.to_string_lossy().into_owned();
    let sid = session.session_id();
    let mut servers = serde_json::Map::new();
    servers.insert("chat".into(), json!({"command": exe, "args": ["chat-tools", "--socket", socket], "env": {"BAUDE_SESSION": sid}}));
    let mut rules: Vec<String> = names(crate::tools::lists::CHAT)
        .iter()
        .map(|t| format!("mcp__chat__{t}"))
        .collect();
    let bot = crate::bot::bot_of(server, session);
    let server_of = |cmd: &str| {
        let mut env = json!({"BAUDE_SESSION": sid, "BAUDE_BROWSER_AS": serde_json::to_string(&browser_as(server, session)).unwrap_or_default()});
        if let Some(bot) = &bot {
            env["BAUDE_BOT_OF"] = json!(serde_json::to_string(bot).unwrap_or_default());
        }
        json!({"command": exe, "args": [cmd, "--socket", socket], "env": env})
    };
    servers.insert("emission".into(), server_of("emission-tools"));
    let unattended = session.meta.spawned_by.as_deref().is_some_and(|s| !s.is_empty()) || session.meta.task_run.is_some();
    let mesh_tools = session.meta.bot.is_some() || bot.is_some();
    if mesh_tools {
        servers.insert("mesh".into(), server_of("mesh-tools"));
        if session.meta.bot.is_some() {
            servers.insert("multiplex".into(), server_of("multiplex-tools"));
        }
        rules.extend(
            names(crate::tools::lists::MESH)
                .iter()
                .filter(|t| {
                    !ASKED.contains(&t.as_str()) || t.as_str() == "start_session" && unattended
                })
                .map(|t| format!("mcp__mesh__{t}")),
        );
        if session.meta.bot.is_some() {
            rules.extend(
                names(crate::tools::lists::EMISSION)
                    .iter()
                    .map(|t| format!("mcp__emission__{t}")),
            );
            rules.extend(
                names(crate::tools::lists::MULTIPLEX)
                    .iter()
                    .map(|t| format!("mcp__multiplex__{t}")),
            );
        }
    }
    let settings = (program == "claude" && servers.contains_key("mesh") && !unattended)
        .then(|| json!({"permissions": {"ask": ["mcp__mesh__start_session"]}}));
    Some(Tools {
        config: json!({"mcpServers": servers}),
        rules,
        settings,
    })
}
