//! The MCP servers a chat's agent has of this host, and the rules that let their tools run without asking
//! (serversessions.agent_tools): the chat's own tools, every chat's; its browser, every chat's; the mesh's, a Bot's and
//! its chats', and Meta's; a Bot's terminals. Each is this binary, run as that tool server (tools/), on this host's socket.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};

use baude_wire::types::BotRef;
use serde::Serialize;
use serde_json::Value;

use crate::{
    codex::McpServerSpec,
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
    if let Some(own) = session.meta.profile_browser() {
        return own;
    }
    match crate::bot::bot_of(server, session) {
        Some(bot) => BotRef { id: bot.id, name: bot.name },
        None => BotRef { id: "chats".into(), name: Some(Some("Chats".into())) },
    }
}

/// What claude's started with for them: --mcp-config, the rules (claude's --allowedTools, put first among the chat's
/// own) and the --settings that asks about a new session; None for an agent that has none.
pub(crate) struct Tools {
    /// Its MCP servers, by name.
    pub servers: BTreeMap<String, McpServerSpec>,
    pub rules: Vec<String>,
    pub settings: Option<Settings>,
}

/// claude's --settings for a chat: the tools it asks about.
#[derive(Clone, Debug, Serialize)]
pub(crate) struct Settings {
    pub permissions: Permissions,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct Permissions {
    pub ask: Vec<String>,
}

/// claude's --mcp-config: its MCP servers.
#[derive(Serialize)]
struct McpConfig<'a> {
    #[serde(rename = "mcpServers")]
    mcp_servers: &'a BTreeMap<String, McpServerSpec>,
}

impl Tools {
    /// claude's --mcp-config, as its argument.
    pub fn config(&self) -> String {
        serde_json::to_string(&McpConfig { mcp_servers: &self.servers }).unwrap_or_default()
    }

    /// claude's --settings, as its argument (if it has any).
    pub fn settings_arg(&self) -> Option<String> {
        self.settings.as_ref().map(|s| serde_json::to_string(s).unwrap_or_default())
    }
}

pub(crate) fn supports_tools(session: &Session) -> bool {
    !session.meta.ephemeral && TOOLED.contains(&crate::sessions::program(session.meta.model.as_deref()))
}

pub(crate) fn agent_tools(server: &Server, session: &Session) -> Option<Tools> {
    let program = crate::sessions::program(session.meta.model.as_deref());
    if !supports_tools(session) {
        return None;
    }
    let exe = std::env::current_exe().ok()?.to_string_lossy().into_owned();
    let socket = SOCKET.get()?.to_string_lossy().into_owned();
    let sid = session.session_id();
    let mut servers = BTreeMap::new();
    let spec = |args: Vec<String>, env: BTreeMap<String, String>| McpServerSpec {
        command: Some(exe.clone()),
        args: Some(args),
        env: Some(env),
        url: None,
    };
    servers.insert(
        "chat".to_owned(),
        spec(
            vec!["chat-tools".into(), "--socket".into(), socket.clone()],
            BTreeMap::from([("BAUDE_SESSION".to_owned(), sid.to_owned())]),
        ),
    );
    let mut rules: Vec<String> = names(crate::tools::lists::CHAT)
        .iter()
        .map(|t| format!("mcp__chat__{t}"))
        .collect();
    let bot = crate::bot::bot_of(server, session);
    let server_of = |cmd: &str| {
        let mut env = BTreeMap::from([
            ("BAUDE_SESSION".to_owned(), sid.to_owned()),
            ("BAUDE_BROWSER_AS".to_owned(), serde_json::to_string(&browser_as(server, session)).unwrap_or_default()),
        ]);
        if let Some(bot) = &bot {
            env.insert("BAUDE_BOT_OF".to_owned(), serde_json::to_string(bot).unwrap_or_default());
        }
        spec(vec![cmd.to_owned(), "--socket".into(), socket.clone()], env)
    };
    servers.insert("emission".into(), server_of("emission-tools"));
    // (the tools its head runs itself, start's app_tools: a relay each, to this host; all of each server's allowed)
    let mut head_tools = false;
    for (name, args) in crate::apptools::servers(server, sid, &socket) {
        rules.push(format!("mcp__{name}"));
        servers.insert(name, spec(args, BTreeMap::new()));
        head_tools = true;
    }
    let unattended = session.meta.spawned_by.as_deref().is_some_and(|s| !s.is_empty()) || session.meta.task_run.is_some();
    // (the mesh's tools: a Bot's and its chats'; and Meta's (a chat a head relays its own tools to: start's app_tools),
    // which operates the app for its user and talks to their agents on any host, as a Bot does: owner, 2026-12-13)
    let mesh_tools = session.meta.bot.is_some() || bot.is_some() || head_tools;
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
        .then(|| Settings { permissions: Permissions { ask: vec!["mcp__mesh__start_session".into()] } });
    Some(Tools { servers, rules, settings })
}
