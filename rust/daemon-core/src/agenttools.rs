//! The MCP servers a chat's agent has of this host, and the rules that let their tools run without asking:
//! the chat's own tools, every chat's; its browser, every chat's; the mesh's, a Bot's and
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
/// The mesh's tools that run code here, asked about rather than allowed (start_session isn't: a new session is
/// started without a permission card, as a regular tool call: BaudeInternal#622).
pub(crate) const ASKED: [&str; 4] = [
    "set_task",
    "run_task",
    "inline_task",
    "call_op",
];

static SOCKET: OnceLock<PathBuf> = OnceLock::new();

/// The host's socket, as its serve was given it (None before it's set).
pub(crate) fn socket() -> Option<PathBuf> {
    SOCKET.get().cloned()
}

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

/// What claude's started with for them: --mcp-config and the rules (claude's --allowedTools, put first among the
/// chat's own); None for an agent that has none.
pub(crate) struct Tools {
    /// Its MCP servers, by name.
    pub servers: BTreeMap<String, McpServerSpec>,
    pub rules: Vec<String>,
    /// Its tools as commands in its agent's shell (shellmcp): None where there's no folder for them.
    pub shell: Option<crate::shellmcp::Shell>,
}

impl Tools {
    /// What an agent's command is started with for its shell's tools (shellmcp::Shell::env), if it has them.
    pub fn shell_env(&self, environment: &BTreeMap<String, String>) -> Vec<(String, String)> {
        self.shell.as_ref().map(|s| s.env(environment).to_vec()).unwrap_or_default()
    }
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
}

pub(crate) fn supports_tools(session: &Session) -> bool {
    !session.meta.ephemeral
        && (TOOLED.contains(&crate::sessions::program(session.meta.model.as_deref())) || session.meta.local_meta())
}

/// The built-in tools Meta on a local model has beside its own: it only reads.
pub(crate) const READS: [&str; 3] = ["Read", "Glob", "Grep"];

/// Whether Meta on a local model runs a tool without asking: its head's and the mesh's (as their rules say), and a
/// look in its own folder, where it has one (not the user's home, which holds everything). The programs these
/// models run in ask about every call.
/// (input: the tool's own, any JSON)
pub(crate) fn runs_unasked(meta: &crate::meta::SessionMeta, tool: &str, input: &Value) -> bool {
    if !meta.local_meta() {
        return false;
    }
    if let Some((server, name)) = tool.strip_prefix("mcp__").and_then(|t| t.split_once("__")) {
        return meta.app_tools.iter().any(|own| own == server)
            || server == "mesh" && !ASKED.contains(&name) && names(crate::tools::lists::MESH).iter().any(|t| t == name);
    }
    let said = |key: &str| input[key].as_str().filter(|s| !s.is_empty());
    let within = |path: &str| {
        let (folder, path) = (Path::new(&meta.cwd), crate::state::expand(path));
        match (folder.canonicalize(), folder.join(path).canonicalize()) {
            (Ok(folder), Ok(path)) => path.starts_with(folder),
            _ => false,
        }
    };
    let home = crate::state::home();
    if home.canonicalize().unwrap_or(home).starts_with(Path::new(&meta.cwd).canonicalize().unwrap_or_default()) {
        return false;
    }
    match tool {
        "Read" => said("file_path").or_else(|| said("path")).is_some_and(within),
        "Grep" => said("path").is_none_or(within),
        // (its pattern may name another folder itself)
        "Glob" => {
            said("path").is_none_or(within)
                && said("pattern").is_some_and(|p| !p.starts_with(['/', '~']) && !p.split('/').any(|part| part == ".."))
        }
        _ => false,
    }
}

pub(crate) fn agent_tools(server: &Server, session: &Session) -> Option<Tools> {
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
    // (Meta on a local model: its head's tools and the mesh's alone, for its small window. Apple's, the smallest,
    // which the mesh's would fill, its head's)
    let local_meta = session.meta.local_meta();
    if !local_meta {
        servers.insert(
        "chat".to_owned(),
        spec(
            vec!["chat-tools".into(), "--socket".into(), socket.clone()],
            BTreeMap::from([("BAUDE_SESSION".to_owned(), sid.to_owned())]),
        ),
        );
    }
    let mut rules: Vec<String> = if local_meta { Vec::new() } else { names(crate::tools::lists::CHAT) }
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
    if !local_meta {
        servers.insert("emission".into(), server_of("emission-tools"));
    }
    // (the tools its head runs itself, start's app_tools: a relay each, to this host; all of each server's allowed)
    let mut head_tools = false;
    for (name, args) in crate::apptools::servers(server, sid, &socket) {
        rules.push(format!("mcp__{name}"));
        servers.insert(name, spec(args, BTreeMap::new()));
        head_tools = true;
    }
    // (the mesh's tools: a Bot's and its chats'; and Meta's (a chat a head relays its own tools to: start's app_tools),
    // which operates the app for its user and talks to their agents on any host, as a Bot does: owner, 2026-12-13)
    let small = local_meta && crate::sessions::program(session.meta.model.as_deref()) == "apple";
    let mesh_tools = (session.meta.bot.is_some() || bot.is_some() || head_tools) && !small;
    if mesh_tools {
        servers.insert("mesh".into(), server_of("mesh-tools"));
        if session.meta.bot.is_some() {
            servers.insert("multiplex".into(), server_of("multiplex-tools"));
        }
        rules.extend(
            names(crate::tools::lists::MESH)
                .iter()
                .filter(|t| !ASKED.contains(&t.as_str()))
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
    // (its tools as commands in its shell, where its agent runs here: not a model of another host's, proxied)
    let shell = (!local_meta && crate::shellmcp::here(session)).then(|| crate::shellmcp::prepare(session, &servers, &rules)).flatten();
    Some(Tools { servers, rules, shell })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn meta_on_a_local_model_asks_only_past_its_own_tools_and_folder() {
        let folder = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        for f in [&folder, &other] {
            std::fs::write(f.path().join("a.md"), "a").unwrap();
        }
        let meta = |model: &str, app_tools: &[&str]| crate::meta::SessionMeta {
            model: Some(model.into()),
            cwd: folder.path().to_string_lossy().into_owned(),
            app_tools: app_tools.iter().map(|t| (*t).to_owned()).collect(),
            ..Default::default()
        };
        let its = meta("ollama/qwen3:4b", &["app"]);
        let runs = |tool: &str, input: Value| runs_unasked(&its, tool, &input);
        assert!(runs("mcp__app__set_setting", json!({})));
        assert!(runs("mcp__mesh__hosts", json!({})));
        for asked in ASKED {
            assert!(!runs(&format!("mcp__mesh__{asked}"), json!({})), "{asked}");
        }
        assert!(!runs("mcp__mesh__no_such", json!({})) && !runs("mcp__application__x", json!({})));
        assert!(!runs("Bash", json!({"command": "ls"})) && !runs("Write", json!({"file_path": "a.md"})));
        let outside = other.path().join("a.md");
        assert!(runs("Read", json!({"file_path": "a.md"})) && runs("Read", json!({"file_path": folder.path().join("a.md")})));
        assert!(!runs("Read", json!({"file_path": outside})) && !runs("Read", json!({"file_path": "../"})) && !runs("Read", json!({})));
        assert!(runs("Grep", json!({"pattern": "a"})) && !runs("Grep", json!({"pattern": "a", "path": other.path()})));
        assert!(runs("Glob", json!({"pattern": "**/*.md"})));
        for pattern in ["/etc/*", "~/*", "../*", "x/../../*"] {
            assert!(!runs("Glob", json!({"pattern": pattern})), "{pattern}");
        }
        // (begun in the user's home, or above it: nothing there is its own)
        for at in [crate::state::home(), "/".into()] {
            let there = crate::meta::SessionMeta { cwd: at.to_string_lossy().into_owned(), ..its.clone() };
            assert!(runs_unasked(&there, "mcp__app__x", &json!({})));
            assert!(!runs_unasked(&there, "Grep", &json!({"pattern": "a"})) && !runs_unasked(&there, "Read", &json!({"file_path": ".ssh/id"})));
        }
        // (a chat that isn't Meta, and Meta on a program that asks by its own rules: as they were)
        assert!(!runs_unasked(&meta("ollama/qwen3:4b", &[]), "mcp__app__x", &json!({})));
        assert!(!runs_unasked(&meta("opus", &["app"]), "mcp__app__x", &json!({})));
    }
}
