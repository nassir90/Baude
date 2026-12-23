//! Meta, the helper that operates the app (meta.py, metaagent.py, baudemeta.py; the phone's Meta.kt), for a head
//! that can't run claude itself: its agent runs on a host as a session of its own, kept nowhere (ephemeral),
//! waiting for the head a long while (grace) when it's away, its tools an MCP server the head runs, relayed over the
//! head's connection (start's app_tools; the host's mcp_open, mcp and mcp_close). This is what's the same for every
//! such head: what Meta is told, the tools it has (the desktop's names and words), their JSON-RPC, and the light
//! index of the app it's given with the first message. What its tools do is metatools'.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use crate::{
    copy::say,
    desktop,
    state::{AppState, HostItem},
    wire::types::Session,
};

/// The MCP server's name, as Meta's tools are called (mcp__meta__…).
pub const NAME: &str = "meta";
/// What Meta is called, as it's told and as its session's titled (meta.NAME).
pub const NAME_SAID: &str = "Meta";
/// What the app is, as Meta's told (baudemeta.WHAT).
pub const WHAT: &str = "a client for Claude Code chats, listed in its left bar.";
/// How long Meta's session waits on its host for the head to come back, in seconds.
pub const GRACE_S: u64 = 6 * 3600;
/// Claude Code's own tools that only read, Meta's on its host.
pub const READ_TOOLS: [&str; 3] = ["Read", "Grep", "Glob"];
/// Claude Code's own tools that act: Meta's only while Run commands is on (meta.COMMAND_TOOLS).
pub const COMMAND_TOOLS: [&str; 5] = ["Bash", "Edit", "Write", "WebFetch", "WebSearch"];

/// What Meta is told (metaagent.SYSTEM), for the web: its local models' and themes' tools set up the machine Meta
/// runs on, which a browser's Meta doesn't have (the phone's leaves them out too).
pub fn system(app: &str, what: &str) -> String {
    format!(
        "You are Meta, the helper inside {app}, {what} You operate the app for the user: you read its state, and \
organise and change what's in it, with your tools. Do what's asked; when it's ambiguous which \
things are meant, say which you'd take, or highlight them, before changing anything. You run on one of the hosts, \
where Read, Grep and Glob read its files.

What you know of the app comes with the user's first message: a short index, a line or two per part, with short ids. \
app_index opens a part in full (its rows, a filter to narrow them): look rather than guess, and don't ask the user for \
what the index has.

Be useful: find out what you can with your tools before asking. Take what the user tells you as settled and act on it: \
never ask again for what they've said, or ask them to check what you could. When you don't know a value and the \
likeliest is clear (a file beside one they named, a path in the checkout they gave), use it and say so in a line; ask \
only when you can't narrow it down, and then ask once, for the one thing you need.

Everything you do is recorded as an action, with an id, and can be undone: under your reply the user sees each one \
with undo and redo, and a change to the chats is marked in the left bar (green added, red removed, blue moved) till \
they keep or undo it; all you change of the chats in one turn is one change, undone and done again as one. undo and \
redo take one back or put it again. You're told when the user undoes something. Never do what can't be undone: say \
so plainly, and leave it to the user.

show lists chats under your reply as rows the user can click.

Mesh: your mesh tools (mcp__mesh__*), if you have them, list the mesh's hosts and their models and the chats on \
each, read a chat, message one, and start a session (a chat of its own, in the left bar; not a native subagent) on any \
host with any of its models. What they start or say isn't an action: it has no undo.

{inbox}

Be brief and plain: a sentence or two, no headings. Don't describe what your tools did: the user sees it.",
        inbox = say("inbox.meta_prompt", &[]),
    )
}

/// What Meta is told besides while it runs commands (metaagent.COMMANDS_SYSTEM).
pub const COMMANDS_SYSTEM: &str = "\n\nCommands: you run shell commands (Bash), edit files (Edit, Write) and look things \
up on the web (WebFetch, WebSearch), in Claude Code's Auto mode: what looks risky is put to the user first. Check \
things yourself rather than asking the user to: where a file is, what's installed, what a host has (ssh -o \
BatchMode=yes -o ConnectTimeout=10 <host> '<command>' for one of the app's hosts or one the user names: there's no \
terminal for a password). Read and look as you like. Commands and file edits aren't your actions: they have no undo, \
and what's said above of undo is of the app's tools. So change nothing outside the app that the user didn't ask for, \
install, delete or download nothing unasked, and before a command that changes or removes something, say in a line \
what it will do.";

fn tool(name: &str, description: &str, required: &[&str], properties: Value) -> Value {
    json!({"name": name, "description": description,
           "inputSchema": {"type": "object", "required": required, "properties": properties}})
}

/// Meta's tools here (metaagent.SHARED_TOOLS, baudemeta.BAUDE_TOOLS, by their names, words and what they take): those
/// that act on what this head has. Settings, forms and buttons come with the pages they're on.
pub fn tools() -> Value {
    let strs = json!({"type": "array", "items": {"type": "string"}});
    let s = json!({"type": "string"});
    Value::Array(vec![
        tool(
            "app_index",
            "A part of the app's index in full, a row a line (its parts: the index's last line). \
filter: only rows containing it (any case).",
            &["section"],
            json!({"section": s, "filter": s}),
        ),
        tool(
            "show",
            "Show UI under your reply: chats (rows to click: their ids or names in items).",
            &["what"],
            json!({"what": s, "items": strs}),
        ),
        tool(
            "read_chat",
            "A chat's conversation as text (its end, if it's long).",
            &["chat"],
            json!({"chat": s}),
        ),
        tool(
            "rename_chat",
            "Rename a chat.",
            &["chat", "title"],
            json!({"chat": s, "title": s}),
        ),
        tool(
            "undo",
            "Undo one of your actions: its id, or last. turn: true undoes all of the turn it was made in.",
            &["action"],
            json!({"action": s, "turn": {"type": "boolean"}}),
        ),
        tool(
            "redo",
            "Do again an action of yours that was undone: its id.",
            &["action"],
            json!({"action": s}),
        ),
        tool(
            "highlight_chats",
            "Highlight chats in the left bar, changing nothing, to show the user which you mean \
(till their next message).",
            &["chats"],
            json!({"chats": strs}),
        ),
        tool(
            "move_chats",
            "Put chats in a group (a new name makes it; \"\" for no group).",
            &["chats", "group"],
            json!({"chats": strs, "group": s}),
        ),
        tool(
            "make_group",
            "Make a group, empty till chats are moved to it.",
            &["name"],
            json!({"name": s}),
        ),
        tool(
            "rename_group",
            "Rename a group; to a group there already, its chats join that one.",
            &["group", "name"],
            json!({"group": s, "name": s}),
        ),
        tool(
            "delete_group",
            "Delete a group; its chats are in no group then.",
            &["group"],
            json!({"group": s}),
        ),
        tool(
            "show_groups",
            "Which groups the left bar lists (\"No group\" for chats in none; none given: all).",
            &["groups"],
            json!({"groups": strs}),
        ),
        tool(
            "archive_chats",
            "Archive chats: listed under Archived, out of the way.",
            &["chats"],
            json!({"chats": strs}),
        ),
        tool(
            "unarchive_chats",
            "Bring archived chats back to the list.",
            &["chats"],
            json!({"chats": strs}),
        ),
        tool("read_ask", &say("inbox.read_ask_tool", &[]), &[], json!({})),
        tool(
            "fill_ask",
            &say("inbox.fill_ask_tool", &[]),
            &["values"],
            json!({"values": {"type": "object"}}),
        ),
    ])
}

/// A JSON-RPC line from Meta's claude, as its MCP server takes it.
#[derive(Debug, PartialEq)]
pub enum Rpc {
    /// The handshake, the tools listed, a ping: the line to answer with.
    Answer(String),
    /// A tool called: its request id (as JSON), its name and arguments.
    Call {
        id: Value,
        name: String,
        args: Value,
    },
    /// A notification, or what isn't a request: nothing to answer.
    Nothing,
}

/// What a JSON-RPC line asks (MetaTools.line): initialize, tools/list and ping answered at once, a tools/call to run.
pub fn rpc(line: &str) -> Rpc {
    let Ok(message) = serde_json::from_str::<Value>(line) else {
        return Rpc::Nothing;
    };
    let Some(id) = message.get("id").cloned() else {
        return Rpc::Nothing;
    };
    let answer = |result: Value| {
        Rpc::Answer(json!({"jsonrpc": "2.0", "id": id, "result": result}).to_string())
    };
    match message["method"].as_str() {
        Some("initialize") => answer(json!({
            "protocolVersion": message["params"]["protocolVersion"].as_str().filter(|v| !v.is_empty())
                .unwrap_or("2025-06-18"),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": NAME, "version": "1"},
        })),
        Some("tools/list") => answer(json!({"tools": tools()})),
        Some("ping") => answer(json!({})),
        Some("tools/call") => Rpc::Call {
            id: id.clone(),
            name: message["params"]["name"].as_str().unwrap_or_default().to_owned(),
            args: message["params"]["arguments"].clone(),
        },
        method => Rpc::Answer(
            json!({"jsonrpc": "2.0", "id": id,
                   "error": {"code": -32601, "message": format!("no method {}", method.unwrap_or_default())}})
            .to_string(),
        ),
    }
}

/// A tool call's answer, as a JSON-RPC line: its text, an error's or the result's.
pub fn answered(id: &Value, text: &str, error: bool) -> String {
    json!({"jsonrpc": "2.0", "id": id, "result": {"content": [{"type": "text", "text": text}], "isError": error}})
        .to_string()
}

/// The app's parts app_index opens.
pub const PARTS: [&str; 3] = ["chats", "hosts", "groups"];

pub(crate) fn short(id: &str) -> &str {
    &id[..id.len().min(8)]
}

/// A chat's state as the host says it (working, waiting, done…).
pub fn state_word(chat: &Session) -> String {
    chat.state
        .as_ref()
        .and_then(|state| serde_json::to_value(state).ok())
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// Every chat listed (drafts aren't), with its host's key, newest first on each host.
pub(crate) fn all(app: &AppState) -> impl Iterator<Item = (&String, &Session)> {
    app.hosts.remotes.iter().flat_map(|(key, remote)| {
        remote
            .chats
            .iter()
            .filter(|c| c.draft != Some(true))
            .map(move |c| (key, c))
    })
}

pub(crate) fn host_label<'a>(app: &'a AppState, key: &'a str) -> &'a str {
    app.hosts
        .remotes
        .get(key)
        .and_then(|r| r.label())
        .unwrap_or(key)
}

/// A chat's row in the index: its short id, title, host, folder, state, group, archived, model.
pub(crate) fn chat_row(
    app: &AppState,
    key: &str,
    chat: &Session,
    assigned: &BTreeMap<String, String>,
) -> String {
    let remote = app.hosts.remotes.get(key);
    let home = remote
        .and_then(|r| r.info.as_ref())
        .and_then(|i| i.home.as_deref());
    let host_group = remote
        .and_then(|r| r.info.as_ref())
        .and_then(|i| i.group.as_deref());
    let mut parts = vec![
        format!("\"{}\"", desktop::chat_title(chat)),
        host_label(app, key).to_owned(),
    ];
    if let Some(cwd) = chat.cwd.clone().flatten() {
        parts.push(desktop::pretty_path(&cwd, home));
    }
    parts.push(state_word(chat));
    let group = desktop::chat_group(chat, host_group, assigned);
    if !group.is_empty() {
        parts.push(format!("group {group}"));
    }
    if chat.archived == Some(true) {
        parts.push("archived".into());
    }
    if let Some(model) = chat.model.clone().flatten().filter(|m| !m.is_empty()) {
        parts.push(model);
    }
    parts.retain(|p| !p.is_empty());
    format!("{} {}", short(&chat.id), parts.join(" · "))
}

/// A part of the index, a row a line; None: no such part.
pub fn section(app: &AppState, name: &str) -> Option<Vec<String>> {
    let assigned = app.settings.chat_groups();
    Some(match name {
        "hosts" => app
            .hosts
            .remotes
            .iter()
            .map(|(key, r)| {
                let link = if r.alive() {
                    "connected".to_owned()
                } else {
                    "not connected".to_owned()
                };
                format!("{}: {link}", r.label().unwrap_or(key))
            })
            .collect(),
        "chats" | "sessions" => all(app)
            .map(|(key, chat)| chat_row(app, key, chat, &assigned))
            .collect(),
        "groups" => std::iter::once("No group".to_owned())
            .chain(desktop::group_names(app))
            .collect(),
        _ => return None,
    })
}

/// The light index sent with the first message (meta.light_index, Meta.kt index): what this is, its hosts, the
/// chats on each (up to 40 a host: app_index chats has them all), the chat open, and its parts.
pub fn index(app: &AppState, name: &str, open: Option<&HostItem>) -> String {
    let assigned = app.settings.chat_groups();
    let mut lines = vec![format!("{name}: {} host(s)", app.hosts.remotes.len())];
    for (key, remote) in &app.hosts.remotes {
        let link = if remote.alive() {
            "connected"
        } else {
            "not connected"
        };
        let chats: Vec<&Session> = remote
            .chats
            .iter()
            .filter(|c| c.draft != Some(true))
            .collect();
        lines.push(format!(
            "host {}: {link}, {} chat(s)",
            remote.label().unwrap_or(key),
            chats.len()
        ));
        lines.extend(
            chats
                .iter()
                .take(40)
                .map(|chat| format!("  {}", chat_row(app, key, chat, &assigned))),
        );
    }
    if let Some(open) = open {
        lines.push(format!(
            "open: chat {} on {}",
            short(&open.id),
            host_label(app, &open.host)
        ));
    }
    lines.push(format!("parts (app_index): {}", PARTS.join(", ")));
    lines.join("\n")
}

/// A chat named the ways Meta names one: its short id (or more of it, four characters at least), or its title (any
/// case). (host key, chat id).
pub fn find_chat(app: &AppState, name: &str) -> Option<(String, String)> {
    let wanted = name.trim().trim_matches('"').to_lowercase();
    if wanted.is_empty() {
        return None;
    }
    all(app)
        .find(|(_, c)| wanted.len() >= 4 && c.id.to_lowercase().starts_with(&wanted))
        .or_else(|| all(app).find(|(_, c)| desktop::chat_title(c).to_lowercase() == wanted))
        .map(|(key, c)| (key.clone(), c.id.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The JSON-RPC handshake and listing are answered at once, a call is handed back, a notification isn't answered.
    #[test]
    fn rpc_lines() {
        let listed = rpc(r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#);
        let Rpc::Answer(listed) = listed else {
            panic!("tools/list answered")
        };
        let listed: Value = serde_json::from_str(&listed).unwrap();
        let names: Vec<&str> = listed["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|t| t["name"].as_str())
            .collect();
        assert_eq!(names.len(), tools().as_array().unwrap().len());
        assert!(names.contains(&"move_chats"));
        assert_eq!(
            rpc(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#),
            Rpc::Nothing
        );
        assert_eq!(rpc("not json"), Rpc::Nothing);
        assert!(matches!(
            rpc(r#"{"jsonrpc":"2.0","id":"x","method":"tools/call","params":{"name":"undo","arguments":{"action":"last"}}}"#),
            Rpc::Call { name, .. } if name == "undo"
        ));
    }
}
