//! The MCP servers a chat's agent has of this host, and the rules that let their tools run without asking
//! (serversessions.agent_tools): the chat's own tools, every chat's; its browser, every chat's; the mesh's, a Bot's and
//! its chats'; a Bot's terminals. Each is this binary, run as that tool server (tools/), on this host's socket.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
};

use serde_json::{Value, json};

use crate::{
    server::Server,
    state::{Session, id, truthy},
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

/// A BotOf ({id, name, host?}) cleaned, its host this one's where it says none (serverstate.clean_bot_of).
fn clean_bot_of(bot: &Value, host: &str) -> Option<Value> {
    let bid = id(&bot["id"])?;
    let name: String = crate::text::words(&if truthy(&bot["name"]) {
        crate::text::str_of(&bot["name"])
    } else {
        "Bot".into()
    })
    .join(" ")
    .chars()
    .take(60)
    .collect();
    let host = bot["host"]
        .as_str()
        .filter(|h| !h.is_empty())
        .unwrap_or(host);
    let mut out = json!({"id": bid, "name": name});
    if !host.is_empty() {
        out["host"] = json!(host);
    }
    Some(out)
}

/// The Bot this chat is of ({id, name, host}), as Session.bot_of finds it.
pub(crate) fn bot_of(server: &Server, session: &Session) -> Option<Value> {
    let meta = &session.meta;
    if meta["ephemeral"] == true {
        return None;
    }
    let me = server.id().to_owned();
    if truthy(&meta["bot"]) {
        let name = if truthy(&meta["bot"]["name"]) {
            meta["bot"]["name"].clone()
        } else {
            json!("Bot")
        };
        return clean_bot_of(&json!({"id": session.session_id(), "name": name}), &me);
    }
    if let Some(got) = clean_bot_of(&meta["bot_of"], &me) {
        return Some(got);
    }
    let mut seen = vec![session.session_id().to_owned()];
    let mut cur = meta.clone();
    loop {
        let pid = cur["spawned_by"].as_str().unwrap_or_default().to_owned();
        if pid.is_empty() || seen.contains(&pid) {
            return None;
        }
        seen.push(pid.clone());
        let parent = server.sessions.get(&pid)?;
        if parent.meta["ephemeral"] == true {
            return None;
        }
        if truthy(&parent.meta["bot"]) {
            return bot_of(server, parent);
        }
        if let Some(got) = clean_bot_of(&parent.meta["bot_of"], &me) {
            return Some(got);
        }
        cur = parent.meta.clone();
    }
}

/// The browser profile its browser tools drive (Session.browser_as).
fn browser_as(server: &Server, session: &Session) -> Value {
    if let Some(named) = session.meta["browser_profile"]
        .as_str()
        .filter(|n| !n.trim().is_empty())
    {
        let named: String = crate::text::words(named)
            .join(" ")
            .chars()
            .take(60)
            .collect();
        return json!({"id": format!("profile:{named}"), "name": named});
    }
    match bot_of(server, session) {
        Some(bot) => json!({"id": bot["id"], "name": bot["name"]}),
        None => json!({"id": "chats", "name": "Chats"}),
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
    let program = crate::sessions::program(&session.meta["model"]);
    if !TOOLED.contains(&program) || session.meta["ephemeral"] == true {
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
    let bot = bot_of(server, session);
    let server_of = |cmd: &str| {
        let mut env = json!({"BAUDE_SESSION": sid, "BAUDE_BROWSER_AS": crate::text::json_str(&browser_as(server, session))});
        if let Some(bot) = &bot {
            env["BAUDE_BOT_OF"] = json!(crate::text::json_str(bot));
        }
        json!({"command": exe, "args": [cmd, "--socket", socket], "env": env})
    };
    servers.insert("emission".into(), server_of("emission-tools"));
    let unattended = truthy(&session.meta["spawned_by"]) || truthy(&session.meta["task_run"]);
    let mesh_tools = truthy(&session.meta["bot"]) || bot.is_some();
    if mesh_tools {
        servers.insert("mesh".into(), server_of("mesh-tools"));
        if truthy(&session.meta["bot"]) {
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
        if truthy(&session.meta["bot"]) {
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
