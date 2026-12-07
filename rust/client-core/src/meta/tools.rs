//! Meta's tools (metaagent's SHARED_TOOLS and SETUP_TOOLS, baudemeta's BAUDE_TOOLS) and what they do
//! (metatools.MetaTools, baudemeta.BaudeMeta): the index it reads the app through, the chats and groups of the left
//! bar, settings, what it shows under a reply, forms, undo and redo; how each action is done again or taken back
//! (apply); and run_python, code mode's one tool.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
};

use serde_json::{Map, Value, json};

use super::{
    core::{Answer, Event, HostAsk, MetaCore},
    forms, settings, setup,
    socket::Call,
    text::{self, attr, say, said_value, trimmed},
};
use crate::{desktop, state::HostItem};

// ---------------------------------------------------------------- the tools' schemas

fn tool(name: &str, description: &str, schema: Value) -> Value {
    json!({"name": name, "description": description, "inputSchema": schema})
}

fn obj(required: &[&str], props: Value) -> Value {
    json!({"type": "object", "required": required, "properties": props})
}

fn strings() -> Value {
    json!({"type": "array", "items": {"type": "string"}})
}

pub fn shared_tools() -> Vec<Value> {
    vec![
        tool("app_index", "A part of the app's index in full, a row a line (its parts: the index's last line). filter: only rows containing it (any case).",
            obj(&["section"], json!({"section": {"type": "string"}, "filter": {"type": "string"}}))),
        tool("set_setting", "Change a setting at once (app_index settings: their names and values). Its row shows under your reply for the user to adjust.",
            obj(&["name", "value"], json!({"name": {"type": "string"}, "value": {"type": ["string", "number", "boolean"]}}))),
        tool("show", "Show UI under your reply: setting:<name> (its row), chats or pages (rows to click: their ids or names in items), changelog, or button:<action> (a control for the user to press, for what you don't do yourself; its actions: app_index buttons).",
            obj(&["what"], json!({"what": {"type": "string"}, "items": strings()}))),
        tool("read_chat", "A chat's conversation as text (its end, if it's long).", obj(&["chat"], json!({"chat": {"type": "string"}}))),
        tool("rename_chat", "Rename a chat.", obj(&["chat", "title"], json!({"chat": {"type": "string"}, "title": {"type": "string"}}))),
        tool("undo", "Undo one of your actions: its id, or last. turn: true undoes all of the turn it was made in.",
            obj(&["action"], json!({"action": {"type": "string"}, "turn": {"type": "boolean"}}))),
        tool("redo", "Do again an action of yours that was undone: its id.", obj(&["action"], json!({"action": {"type": "string"}}))),
        tool("open_form", "Bring up one of the app's forms in your pane (app_index forms: their names), filled with values if you know them ({field: value}), for the user to finish and submit; you never submit one. Returns its id, its fields (with their choices) and what's still wrong.",
            obj(&["form"], json!({"form": {"type": "string"}, "values": {"type": "object"}}))),
        tool("fill_form", "Fill fields of a form you brought up (its id): values {field: value}. Returns what's still wrong, if anything.",
            obj(&["id", "values"], json!({"id": {"type": "string"}, "values": {"type": "object"}}))),
    ]
}

pub fn baude_tools() -> Vec<Value> {
    let chats = || obj(&["chats"], json!({"chats": strings()}));
    vec![
        tool("highlight_chats", "Highlight chats in the left bar, changing nothing, to show the user which you mean (till their next message).", chats()),
        tool("move_chats", "Put chats in a group (a new name makes it; \"\" for no group).",
            obj(&["chats", "group"], json!({"chats": strings(), "group": {"type": "string"}}))),
        tool("make_group", "Make a group, empty till chats are moved to it.", obj(&["name"], json!({"name": {"type": "string"}}))),
        tool("rename_group", "Rename a group; to a group there already, its chats join that one.",
            obj(&["group", "name"], json!({"group": {"type": "string"}, "name": {"type": "string"}}))),
        tool("delete_group", "Delete a group; its chats are in no group then.", obj(&["group"], json!({"group": {"type": "string"}}))),
        tool("show_groups", "Which groups the left bar lists (\"No group\" for chats in none; none given: all).",
            obj(&["groups"], json!({"groups": strings()}))),
        tool("archive_chats", "Archive chats: listed under Archived, out of the way.", chats()),
        tool("unarchive_chats", "Bring archived chats back to the list.", chats()),
        tool("delete_chats", "Delete chats of this machine's own: their transcripts go to Baude's trash, and undo brings them back. Not a host's session, nor the chat open.", chats()),
    ]
}

pub fn all_tools() -> Vec<Value> {
    let mut out = shared_tools();
    out.extend(setup::tools());
    out.extend(baude_tools());
    out
}

pub fn run_python_tool() -> Value {
    tool("run_python", "Run up to 10 lines of Python with app (its functions: your instructions). Returns what's printed and the last expression's value.",
        obj(&["code"], json!({"code": {"type": "string"}})))
}

/// Code mode's: run_python, and the slow tools beside its code.
pub fn code_tools() -> Vec<Value> {
    let mut out = vec![run_python_tool()];
    out.extend(setup::tools());
    out
}

// ---------------------------------------------------------------- its instructions

const SYSTEM: &str = "You are {name}, the helper inside {app}, {what} You operate the app for the user: you read its state, change its settings, and organise and change what's in it, with your tools. Do what's asked; when it's ambiguous which things are meant, say which you'd take, or highlight them, before changing anything.

What you know of the app comes with the user's first message: a short index, a line or two per part, with short ids. app_index opens a part in full (its rows, a filter to narrow them): look rather than guess, and don't ask the user for what the index has.

Be useful: find out what you can with your tools before asking. Take what the user tells you as settled and act on it: never ask again for what they've said, or ask them to check what you could. When you don't know a value and the likeliest is clear (a file beside one they named, a path in the checkout they gave), use it and say so in a line; ask only when you can't narrow it down, and then ask once, for the one thing you need.

Everything you do is recorded as an action, with an id, and can be undone: under your reply the user sees each one with undo and redo, and a change to {listed} is marked in the left bar (green added, red removed, blue moved) till they keep or undo it; all you change of {listed} in one turn is one change, undone and done again as one. undo and redo take one back or put it again. You're told when the user undoes something. Never do what can't be undone: say so plainly, and show its button (show button:<action>) for the user to press themselves.

Forms: asked to help the user add or make something the app has a form for (app_index forms), bring it up with open_form, fill in what you know (fill_form), and leave the rest and the submitting to them.

Settings: set_setting changes one at once, and its row shows under your reply, where the user can go on adjusting it; you're told the value they settle on. Asked about a setting without being asked to change it, show its row (show setting:<name>). show also lists chats as rows the user can click, and shows the changelog.

Models: local_models says what runs models here besides Claude's (Ollama, MLX, Apple's adapter, OpenAI-compatible servers). check_models finds Ollama's unhealthy ones; prune_models removes them (the user's asked first: it can't be undone). add_mlx_model and add_endpoint add one; build_apple_adapter builds Apple's (asked first). fetch_model copies a model another host in the mesh has (asked first); model_files says where a model's files are, here or there, for copying them some other way. Nothing is installed or downloaded that the user didn't ask for: say what they'd run.

Mesh: your mesh tools (mcp__mesh__*), if you have them, list the mesh's hosts and their models and the chats on each, read a chat, message one, and start a session (a chat of its own, in the left bar; not a native subagent) on any host with any of its models. What they start or say isn't an action: it has no undo.

Be brief and plain: a sentence or two, no headings. Don't describe what your tools did: the user sees it.";

const COMMANDS_SYSTEM: &str = "

Commands: you run shell commands (Bash), edit files (Edit, Write) and look things up on the web (WebFetch, WebSearch), in Claude Code's Auto mode: what looks risky is put to the user first. Check things yourself rather than asking the user to: where a file is, what's installed, what a host has (ssh -o BatchMode=yes -o ConnectTimeout=10 <host> '<command>' for one of the app's hosts or one the user names: there's no terminal for a password). Read and look as you like. Commands and file edits aren't your actions: they have no undo, and what's said above of undo is of the app's tools. So change nothing outside the app that the user didn't ask for, install, delete or download nothing unasked, and before a command that changes or removes something, say in a line what it will do.";

const CODE_SYSTEM: &str = "

Code mode: run_python is your one tool for the app. It runs up to {lines} lines of Python with app, whose functions are the app's tools (below), and returns what's printed and the last expression's value. app.app_index gives its rows as dicts; the others give their answer as text, and raise RuntimeError for an error. Look things up and act in one go: filter, then act on what's found. No imports, no names starting with _; plain builtins only. The tools that set models up (local_models, check_models, prune_models, add_mlx_model, add_endpoint, model_files, fetch_model, build_apple_adapter) are yours to call as they are, not through run_python: they take longer than its code has.
{doc}";

const BAUDE_PROMPT: &str = "Chats: each has an id (its first 8 characters will do) and a title, and is in a folder, on a host and in a group. Hosts are the machines chats run on; groups are the user's own division of the chats into whole lists. The left bar lists one host's chats, the one picked beside New session, which is the user's to pick: to show them another's, show button:host (items: its name). ⋮ there picks which groups are listed: show_groups (none given: all of them). move_chats puts chats in a group (made if it's new; \"\" for none, whatever host they're on); make_group, rename_group and delete_group change the groups. highlight_chats highlights chats in the list without changing them: use it to show which you mean before a change the user should check. archive_chats and unarchive_chats; delete_chats moves chats of this machine's own (not a host's sessions) to Baude's trash, where undo finds them; a host's session you don't delete: show button:trash. How the list is grouped (by folder, by the day each chat was made, or by the day it was last used) is the setting group_by.";

/// app's functions, a line each (meta.api_doc).
fn api_doc(tools: &[Value]) -> String {
    tools
        .iter()
        .map(|t| {
            let schema = &t["inputSchema"];
            let need: BTreeSet<&str> = schema["required"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let args: Vec<String> = schema["properties"]
                .as_object()
                .map(|o| o.keys().map(|p| if need.contains(p.as_str()) { p.clone() } else { format!("{p}=None") }).collect())
                .unwrap_or_default();
            let description = t["description"].as_str().unwrap_or("");
            let first = description.split_once(". ").map_or(description, |(f, _)| f);
            let first = if first.ends_with('.') { first.to_owned() } else { format!("{first}.") };
            format!("app.{}({}): {first}", t["name"].as_str().unwrap_or(""), args.join(", "))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Its instructions: Meta's, Baude's, and in code mode app's functions.
pub fn system(core: &MetaCore, tools: &[Value]) -> String {
    let st = core.settings.current();
    let mut out = SYSTEM
        .replace("{name}", super::NAME)
        .replace("{app}", &core.window.app)
        .replace("{what}", "a client for Claude Code chats, listed in its left bar.")
        .replace("{listed}", "the chats");
    out.push_str("\n\n");
    out.push_str(BAUDE_PROMPT);
    if settings::runs_commands(&st) {
        out.push_str(COMMANDS_SYSTEM);
    }
    if settings::code_mode(&st) {
        let setup: BTreeSet<String> = setup::names();
        let app: Vec<Value> = tools.iter().filter(|t| !setup.contains(t["name"].as_str().unwrap_or(""))).cloned().collect();
        out.push_str(&CODE_SYSTEM.replace("{lines}", &super::CODE_LINES.to_string()).replace("{doc}", &api_doc(&app)));
    }
    out
}

// ---------------------------------------------------------------- the chats

/// A chat as Meta knows it: every host's sessions (this machine's own among the local host's).
#[derive(Clone, Debug)]
pub struct ChatInfo {
    pub host: String,
    pub host_name: String,
    pub id: String,
    pub title: String,
    pub folder: String,
    pub home: Option<String>,
    pub transcript: Option<PathBuf>,
    pub archived: bool,
    /// The group it was started in (its session's), unless that's only its host's own.
    pub started_group: String,
    pub state: String,
    pub desktop: bool,
    /// One of this machine's own (listed by the app, not taken up by its host): Baude's trash takes it.
    pub own: bool,
    pub last_used: f64,
    pub account: Option<String>,
}

impl ChatInfo {
    pub fn item(&self) -> HostItem {
        HostItem { host: self.host.clone(), id: self.id.clone() }
    }
}

/// Every chat Baude knows, newest first.
pub fn all_chats(core: &MetaCore) -> Vec<ChatInfo> {
    let Some(network) = core.network.as_ref() else {
        return scene_chats();
    };
    let mut out = network.read(|app| {
        let mut out = Vec::new();
        for (key, remote) in &app.hosts.remotes {
            let info = remote.info.as_ref().and_then(|i| serde_json::to_value(i).ok()).unwrap_or(Value::Null);
            let host_group = info["group"].as_str().unwrap_or("").to_owned();
            let home = info["home"].as_str().map(str::to_owned);
            let name = remote.label().unwrap_or(key).to_owned();
            for chat in &remote.chats {
                if chat.draft == Some(true) {
                    continue;
                }
                let v = serde_json::to_value(chat).unwrap_or(Value::Null);
                let bot = v["bot"]["name"].as_str().map(str::to_owned);
                let title = bot.unwrap_or_else(|| desktop::chat_title(chat));
                let group = v["group"].as_str().unwrap_or("").to_owned();
                out.push(ChatInfo {
                    host: key.clone(),
                    host_name: if remote.is_local() { say("senders.local", &[]) } else { name.clone() },
                    id: chat.id.clone(),
                    title,
                    folder: v["cwd"].as_str().unwrap_or("").to_owned(),
                    home: home.clone(),
                    transcript: v["transcript"].as_str().map(PathBuf::from),
                    archived: v["archived"] == true,
                    started_group: if group == host_group { String::new() } else { group },
                    state: v["state"].as_str().unwrap_or("").to_owned(),
                    desktop: v["desktop"] == true,
                    own: remote.is_local() && v["taken_up"] == false,
                    last_used: desktop::last_used(chat),
                    account: v["account"].as_str().map(str::to_owned),
                });
            }
        }
        out
    });
    out.sort_by(|a, b| b.last_used.total_cmp(&a.last_used));
    out
}

/// Chats a scene gives (BAUDE_META_CHATS: a JSON list), for a window with no network.
fn scene_chats() -> Vec<ChatInfo> {
    let Some(raw) = std::env::var_os("BAUDE_META_CHATS") else {
        return Vec::new();
    };
    let list: Vec<Value> = serde_json::from_str(&raw.to_string_lossy()).unwrap_or_default();
    list.iter()
        .map(|v| ChatInfo {
            host: v["host"].as_str().unwrap_or("local").to_owned(),
            host_name: v["host_name"].as_str().unwrap_or("local").to_owned(),
            id: v["id"].as_str().unwrap_or("").to_owned(),
            title: v["title"].as_str().unwrap_or("").to_owned(),
            folder: v["folder"].as_str().unwrap_or("").to_owned(),
            home: std::env::var("HOME").ok(),
            transcript: None,
            archived: v["archived"] == true,
            started_group: v["group"].as_str().unwrap_or("").to_owned(),
            state: String::new(),
            desktop: false,
            own: false,
            last_used: v["t"].as_f64().unwrap_or(0.0),
            account: None,
        })
        .collect()
}

/// settings.json's chat_groups: {chat id: the group it's been put in, "" for none}.
pub fn chat_groups(st: &crate::state::Settings) -> BTreeMap<String, String> {
    st.0.get("chat_groups")
        .and_then(Value::as_object)
        .map(|o| o.iter().filter_map(|(k, v)| v.as_str().map(|v| (k.clone(), v.to_owned()))).collect())
        .unwrap_or_default()
}

/// settings.json's group_names: the groups made, empty or not.
pub fn made_groups(st: &crate::state::Settings) -> Vec<String> {
    st.0.get("group_names")
        .and_then(Value::as_array)
        .map(|l| l.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()).map(str::to_owned).collect())
        .unwrap_or_default()
}

/// A filter's setting picked: a list, or None for all (none picked, "all": all).
pub fn picked(value: Option<&Value>) -> Option<Vec<String>> {
    let list: Vec<String> = value?.as_array()?.iter().filter_map(Value::as_str).map(str::to_owned).collect();
    if list.is_empty() {
        None
    } else {
        let mut list = list;
        list.sort();
        Some(list)
    }
}

/// A chat's group (sessionlist.chat_group): the one it's been put in, else Claude Desktop's for one of its chats,
/// else the one its session was started in; "" for none. The sidebar groups by it too.
pub fn chat_group(id: &str, desktop: bool, started: &str, assigned: &BTreeMap<String, String>) -> String {
    if let Some(put) = assigned.get(id) {
        return put.clone();
    }
    if desktop {
        return "Claude Desktop".into();
    }
    started.to_owned()
}

fn group_of(c: &ChatInfo, assigned: &BTreeMap<String, String>) -> String {
    chat_group(&c.id, c.desktop, &c.started_group, assigned)
}

/// The groups known: those made, those chats are put in, those sessions were started in; then No group ("").
pub fn known_groups(core: &MetaCore) -> Vec<String> {
    let st = core.settings.current();
    let assigned = chat_groups(&st);
    let mut names: BTreeSet<String> = made_groups(&st).into_iter().collect();
    names.extend(assigned.values().cloned());
    names.extend(all_chats(core).iter().map(|c| group_of(c, &assigned)));
    names.remove("");
    let mut out: Vec<String> = names.into_iter().collect();
    out.sort_by_key(|g| g.to_lowercase());
    out.push(String::new());
    out
}

fn group_label(g: &str) -> String {
    if g.is_empty() { say("sidebar.no_group", &[]) } else { g.to_owned() }
}

pub struct Found {
    pub info: ChatInfo,
}

/// A chat a tool names: its id, its id's start (4 or more), or its name (a Bot's name, else its title).
pub fn find_chat(core: &MetaCore, reference: &str) -> Option<ChatInfo> {
    let r = reference.trim().trim_start_matches("s:");
    if r.is_empty() {
        return None;
    }
    let chats = all_chats(core);
    let tests: [&dyn Fn(&ChatInfo) -> bool; 3] = [
        &|c| c.id == r,
        &|c| r.len() >= 4 && c.id.starts_with(r),
        &|c| c.title.to_lowercase() == r.to_lowercase(),
    ];
    for test in tests {
        let found: Vec<&ChatInfo> = chats.iter().filter(|c| test(c)).collect();
        if found.len() == 1 {
            return Some(found[0].clone());
        }
    }
    None
}

fn chat(core: &MetaCore, reference: &Value) -> Result<ChatInfo, String> {
    let r = match reference {
        Value::String(s) => s.clone(),
        other => other.to_string(),
    };
    find_chat(core, &r).ok_or_else(|| format!("No chat {r:?}: app_index chats lists them, each with its id."))
}

fn infos(core: &MetaCore, refs: &Value) -> Result<Vec<ChatInfo>, String> {
    let list = refs.as_array().cloned().unwrap_or_default();
    if list.is_empty() {
        return Err("Which chats? chats is empty.".into());
    }
    list.iter().map(|r| chat(core, r)).collect()
}

fn said_chats(chats: &[ChatInfo]) -> String {
    if chats.len() == 1 {
        say("senders.chat", &[("name", &chats[0].title)])
    } else {
        text::say_n("meta_chats.chats", chats.len(), &[])
    }
}

fn tidy(value: &Value) -> String {
    value.as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------------------------------------------------------------- the index

fn process_rows() -> Vec<Value> {
    let Ok(out) = std::process::Command::new("ps").args(["-A", "-o", "pid=,ppid=,rss=,pcpu=,etime=,command="]).output() else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut rows: BTreeMap<u32, Value> = BTreeMap::new();
    let mut children: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.split_whitespace().collect();
        if parts.len() < 6 {
            continue;
        }
        let (Ok(pid), Ok(ppid)) = (parts[0].parse::<u32>(), parts[1].parse::<u32>()) else { continue };
        let rss: u64 = parts[2].parse().unwrap_or(0);
        let command: String = parts[5..].join(" ").chars().take(160).collect();
        rows.insert(pid, json!({"pid": pid, "parent": ppid, "memory_mb": (rss + 512) / 1024, "cpu": parts[3], "up": parts[4], "command": command}));
        children.entry(ppid).or_default().push(pid);
    }
    let me = std::process::id();
    let mut found = Vec::new();
    let mut todo = vec![me];
    while let Some(pid) = todo.first().copied() {
        todo.remove(0);
        if let Some(row) = rows.get(&pid) {
            found.push(row.clone());
        }
        todo.extend(children.get(&pid).into_iter().flatten().filter(|c| **c != pid));
    }
    found
}

fn process_said(row: &Value) -> String {
    let cmd = row["command"].as_str().unwrap_or("");
    let words: Vec<&str> = cmd.split_whitespace().collect();
    let base = |w: &str| w.rsplit('/').next().unwrap_or(w).to_owned();
    let mut name = words.first().map_or("?".to_owned(), |w| base(w));
    if name.starts_with("python") && words.len() > 1 {
        name = base(words[1..].iter().find(|w| !w.starts_with('-')).unwrap_or(&words[1]));
    }
    format!("{} {name} · {} MB · {}% · up {}", row["pid"], row["memory_mb"], row["cpu"].as_str().unwrap_or(""), row["up"].as_str().unwrap_or(""))
}

type Rows = Vec<(Value, String)>;

/// The index's parts: their rows, each a dict and its line.
fn section(core: &MetaCore, name: &str) -> Option<Rows> {
    let st = core.settings.current();
    let assigned = chat_groups(&st);
    Some(match name {
        "chats" => all_chats(core)
            .iter()
            .map(|c| {
                let folder = if c.folder.is_empty() { say("chats.no_folder", &[]) } else { desktop::pretty_path(&c.folder, c.home.as_deref()) };
                let group = group_of(c, &assigned);
                let short: String = c.id.chars().take(8).collect();
                let ago = text::time_ago(c.last_used);
                let mut line = format!("{short} {} · {folder} · ", serde_json::to_string(&c.title).unwrap_or_default());
                if !group.is_empty() {
                    line.push_str(&format!("group {group} · "));
                }
                line.push_str(&format!("{} · {ago}", c.host_name));
                if let Some(a) = &c.account {
                    line.push_str(&format!(" · account {a}"));
                }
                if !c.state.is_empty() && c.state != "inactive" {
                    line.push_str(&format!(" · {}", c.state));
                }
                if c.archived {
                    line.push_str(" · archived");
                }
                (json!({"id": short, "title": c.title, "folder": folder, "group": group, "host": c.host_name, "ago": ago,
                    "state": c.state, "archived": c.archived}), line)
            })
            .collect(),
        "groups" => {
            let shown = picked(st.0.get("sidebar_groups"));
            known_groups(core)
                .into_iter()
                .map(|g| {
                    let listed = shown.as_ref().is_none_or(|p| p.contains(&g));
                    let label = group_label(&g);
                    (json!({"name": label, "listed": listed}), format!("{label}{}", if listed { " · listed" } else { "" }))
                })
                .collect()
        }
        "hosts" => hosts(core)
            .into_iter()
            .map(|(_, name, note)| {
                let line = if note.is_empty() { name.clone() } else { format!("{name} ({note})") };
                (json!({"name": name, "note": note}), line)
            })
            .collect(),
        "settings" => settings::all(&st, &core.window)
            .into_iter()
            .map(|s| {
                let value = settings::value(&st, s.name, &core.window).unwrap_or(Value::Null);
                let line = format!("{} = {} ({}) · {}{}", s.name, said_value(&value), s.takes_said(), s.title,
                    if s.note.is_empty() { String::new() } else { format!(" · {}", s.note) });
                (json!({"name": s.name, "value": value, "takes": s.takes_said(), "title": s.title, "note": s.note}), line)
            })
            .collect(),
        "runtime" => {
            let mut rows: Rows = process_rows().into_iter().map(|r| {
                let line = process_said(&r);
                let mut r = r;
                r["what"] = json!("process");
                (r, line)
            }).collect();
            rows.extend(running_lines(core).into_iter().map(|l| (json!({"what": "running", "said": l}), l)));
            rows
        }
        "changelog" => changelog(60)
            .into_iter()
            .map(|(commit, when, subject)| (json!({"commit": commit, "when": when, "subject": subject}), format!("{commit} {when} · {subject}")))
            .collect(),
        "buttons" => buttons()
            .into_iter()
            .map(|(k, v)| (json!({"action": k, "does": v}), format!("button:{k} · {v}")))
            .collect(),
        "forms" => forms::forms()
            .into_iter()
            .map(|(k, v)| (json!({"form": k, "for": v}), format!("{k} · {v}")))
            .collect(),
        _ => return None,
    })
}

const SECTIONS: [&str; 8] = ["chats", "groups", "hosts", "settings", "runtime", "changelog", "buttons", "forms"];

/// The hosts New session offers: (key, name, note).
pub fn hosts(core: &MetaCore) -> Vec<(String, String, String)> {
    let Some(network) = core.network.as_ref() else {
        return vec![("local".into(), say("senders.local", &[]), String::new())];
    };
    network.read(|app| {
        app.hosts
            .remotes
            .iter()
            .map(|(key, r)| {
                let name = if r.is_local() { say("senders.local", &[]) } else { r.label().unwrap_or(key).to_owned() };
                let note = if r.alive() { String::new() } else if r.deactivated { "deactivated".into() } else { "not connected".into() };
                (key.clone(), name, note)
            })
            .collect()
    })
}

fn running_lines(core: &MetaCore) -> Vec<String> {
    let mut out = Vec::new();
    let busy: Vec<ChatInfo> = all_chats(core).into_iter().filter(|c| c.state == "working" || c.state == "waiting").collect();
    if !busy.is_empty() {
        out.push(format!(
            "{} host session{} at a turn: {}",
            busy.len(),
            if busy.len() == 1 { "" } else { "s" },
            busy.iter().take(8).map(|c| format!("{} {}", &c.id.chars().take(8).collect::<String>(), c.state)).collect::<Vec<_>>().join(", ")
        ));
    }
    if let Some(a) = core.agent.as_ref().filter(|a| !a.closed) {
        out.push(format!(
            "{}'s {} (pid {}, {}{})",
            super::NAME,
            a.runs,
            a.pid.unwrap_or(0),
            a.model,
            a.effort.as_ref().map(|e| format!(", {e} effort")).unwrap_or_default()
        ));
    }
    out
}

/// The changelog: (short commit, when, subject), the newest first (git log of the checkout).
pub fn changelog(most: usize) -> Vec<(String, String, String)> {
    let Some(repo) = super::agent::repo() else { return Vec::new() };
    let Ok(out) = std::process::Command::new("git")
        .args(["-C", &repo.to_string_lossy(), "log", &format!("-{most}"), "--no-merges", "--format=%h%x1f%cr%x1f%s"])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| {
            let mut p = l.split('\u{1f}');
            Some((p.next()?.to_owned(), p.next()?.to_owned(), p.next()?.to_owned()))
        })
        .collect()
}

/// The light index: what's running and how big, the settings, Baude's own lines, and its parts to open.
pub fn index_text(core: &MetaCore) -> String {
    let st = core.settings.current();
    let rows = process_rows();
    let commit = changelog(1).first().map(|c| c.0.clone()).unwrap_or_else(|| "?".into());
    let mut head = format!("{} {commit} · pid {}", core.window.app, std::process::id());
    if let Some(me) = rows.first() {
        head.push_str(&format!(" · {} MB · up {}", me["memory_mb"], me["up"].as_str().unwrap_or("")));
        head.push_str(&format!(" · {} child processes", rows.len() - 1));
    }
    let sets: Vec<String> = settings::all(&st, &core.window)
        .iter()
        .filter(|s| !s.name.starts_with("access_"))
        .map(|s| format!("{}={}", s.name, settings::said(&st, &core.window, s.name)))
        .collect();
    let mut lines = vec![head, format!("settings: {}", sets.join(" "))];
    if let Some(open) = core.window.open_chat.as_ref().and_then(|o| find_chat(core, &o.id)) {
        lines.push(format!(
            "chat open: {} {} · {}",
            open.id.chars().take(8).collect::<String>(),
            serde_json::to_string(&open.title).unwrap_or_default(),
            desktop::pretty_path(&open.folder, open.home.as_deref())
        ));
    }
    let chats = all_chats(core);
    let assigned = chat_groups(&st);
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for c in &chats {
        *counts.entry(group_of(c, &assigned)).or_default() += 1;
    }
    lines.push(format!("hosts: {}", hosts(core).iter().map(|(_, n, note)| if note.is_empty() { n.clone() } else { format!("{n} ({note})") }).collect::<Vec<_>>().join(", ")));
    let shown = picked(st.0.get("sidebar_groups"));
    lines.push(format!(
        "groups: {} · listed: {}",
        known_groups(core).iter().map(|g| format!("{} {}", group_label(g), counts.get(g).copied().unwrap_or(0))).collect::<Vec<_>>().join(", "),
        match &shown {
            None => "all".to_owned(),
            Some(p) => p.iter().map(|g| group_label(g)).collect::<Vec<_>>().join(", "),
        }
    ));
    lines.push(format!(
        "chats: {}, {} archived; grouped by {} (app_index chats, filter by a word, a folder or a group)",
        chats.len(),
        chats.iter().filter(|c| c.archived).count(),
        settings::said(&st, &core.window, "group_by")
    ));
    let running = running_lines(core);
    if !running.is_empty() {
        lines.push(format!("running: {}", running.join(" · ")));
    }
    lines.push(format!("parts (app_index): {}", SECTIONS.join(", ")));
    lines.join("\n")
}

// ---------------------------------------------------------------- @ references

/// Something @ lists: a chat, or a name in the window's folder.
#[derive(Clone, Debug)]
pub struct RefItem {
    pub surface: String,
    pub what: String,
    pub summary: String,
    pub icon: Option<String>,
    pub path: Option<PathBuf>,
    pub chat: Option<HostItem>,
}

/// What @ lists: every host's chats by name, then the names in the window's folder.
pub fn ref_items(core: &MetaCore) -> Vec<RefItem> {
    let mut out: Vec<RefItem> = Vec::new();
    let mut seen = BTreeSet::new();
    for c in all_chats(core) {
        if c.title.is_empty() || !seen.insert(c.title.clone()) {
            continue;
        }
        out.push(RefItem {
            surface: c.title.clone(),
            what: "chat".into(),
            summary: [desktop::pretty_path(&c.folder, c.home.as_deref()), c.host_name.clone()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · "),
            icon: Some("baude-claude-symbolic".into()),
            path: c.transcript.clone().filter(|p| p.exists()),
            chat: Some(c.item()),
        });
    }
    if let Some(cwd) = core.window.cwd.as_ref() {
        for path in folder_names(cwd, 400) {
            let surface = path.strip_prefix(cwd).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
            if surface.is_empty() || !seen.insert(surface.clone()) {
                continue;
            }
            let dir = path.is_dir();
            out.push(RefItem {
                surface,
                what: if dir { "folder".into() } else { "file".into() },
                summary: desktop::pretty_path(&path.to_string_lossy(), std::env::var("HOME").ok().as_deref()),
                icon: Some(if dir { "folder-symbolic".into() } else { "text-x-generic-symbolic".into() }),
                path: Some(path),
                chat: None,
            });
        }
    }
    out
}

/// The names in a folder and its folders (not hidden ones, nor build output), breadth first, at most `most`.
fn folder_names(root: &Path, most: usize) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut todo = vec![root.to_path_buf()];
    while let Some(dir) = (!todo.is_empty()).then(|| todo.remove(0)) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(&dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            if name.starts_with('.') || matches!(name.as_str(), "target" | "node_modules" | "__pycache__" | "build" | "dist") {
                continue;
            }
            if p.is_dir() {
                todo.push(p.clone());
            }
            out.push(p);
            if out.len() >= most {
                return out;
            }
        }
    }
    out
}

/// The @ list's rows for what's typed after @ (spaces allowed): the best first, at most `most`.
pub fn search_refs(core: &MetaCore, query: &str, most: usize) -> Vec<RefItem> {
    let q = query.trim().to_lowercase();
    let mut found: Vec<(u8, RefItem)> = ref_items(core)
        .into_iter()
        .filter_map(|it| {
            let name = it.surface.to_lowercase();
            let rank = if q.is_empty() || name.starts_with(&q) {
                0
            } else if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(&q)) {
                1
            } else if name.contains(&q) {
                2
            } else {
                return None;
            };
            Some((rank, it))
        })
        .collect();
    found.sort_by_key(|(r, _)| *r);
    found.into_iter().take(most).map(|(_, it)| it).collect()
}

/// The things a message @-references that the app knows, each once, in order.
pub fn referenced(core: &MetaCore, message: &str) -> Vec<RefItem> {
    let names: Vec<String> = text::refs_in(message).into_iter().map(|r| r.0).collect();
    if names.is_empty() {
        return Vec::new();
    }
    let items = ref_items(core);
    let mut out: Vec<RefItem> = Vec::new();
    for name in names {
        if let Some(it) = items.iter().find(|it| it.surface == name)
            && !out.iter().any(|o| o.surface == it.surface)
        {
            out.push(it.clone());
        }
    }
    out
}

/// What's @-referenced, put with a message: a chat's conversation, a file's text, or what it is.
pub fn context(core: &mut MetaCore, message: &str) -> Vec<String> {
    let mut said = Vec::new();
    for it in referenced(core, message) {
        match (&it.chat, &it.path) {
            (Some(chat), Some(path)) => {
                said.push(format!(
                    "<chat title=\"{}\" id=\"{}\">\n{}\n</chat>",
                    attr(&it.surface),
                    chat.id.chars().take(8).collect::<String>(),
                    text::transcript_text(path, 12_000)
                ));
                if let Some(a) = core.agent.as_mut() {
                    a.allow(&path.to_string_lossy());
                }
            }
            (None, Some(path)) if path.is_file() => {
                let body = std::fs::read(path)
                    .map(|b| String::from_utf8_lossy(&b[..b.len().min(super::REF_LIMIT + 1)]).into_owned())
                    .unwrap_or_else(|_| "(not read)".into());
                said.push(format!(
                    "<file name=\"{}\" path=\"{}\">\n{}\n</file>",
                    attr(&it.surface),
                    attr(&path.to_string_lossy()),
                    trimmed(&body, super::REF_LIMIT, Some(&path.to_string_lossy()))
                ));
                if let Some(a) = core.agent.as_mut() {
                    a.allow(&path.to_string_lossy());
                }
            }
            _ => said.push(format!("<ref name=\"{}\">{}, {}</ref>", attr(&it.surface), attr(&it.what), attr(&it.summary))),
        }
    }
    if said.is_empty() { Vec::new() } else { vec![format!("<referenced>\n{}\n</referenced>", said.join("\n"))] }
}

// ---------------------------------------------------------------- buttons

pub fn buttons() -> Vec<(&'static str, &'static str)> {
    vec![
        ("trash", "Move to Trash… a chat (items: its id), to the system's trash or its host's; asks first, and can't be undone here"),
        ("host", "Open a host (items: its name): the left bar lists its chats, and New session's on it"),
    ]
}

/// A button show puts under a reply: what it says, its look, what it does.
#[derive(Clone, Debug)]
pub struct ButtonView {
    pub label: String,
    pub destructive: bool,
    pub press: Press,
}

#[derive(Clone, Debug)]
pub enum Press {
    PickHost(String),
    Trash(HostItem),
}

pub fn button(core: &MetaCore, action: &str, items: &[String]) -> Result<ButtonView, String> {
    match (action, items.first()) {
        ("host", Some(name)) => {
            let all = hosts(core);
            let found = all.iter().find(|(_, n, _)| n.to_lowercase() == name.trim().to_lowercase());
            let Some((key, name, _)) = found else {
                return Err(format!("No host {name:?}: they're {}.", all.iter().map(|h| h.1.clone()).collect::<Vec<_>>().join(", ")));
            };
            Ok(ButtonView { label: say("meta.open_item", &[("name", name)]), destructive: false, press: Press::PickHost(key.clone()) })
        }
        ("trash", Some(r)) => {
            let c = chat(core, &json!(r))?;
            Ok(ButtonView { label: say("trash.move_title", &[("title", &c.title)]), destructive: true, press: Press::Trash(c.item()) })
        }
        _ => Err(format!("There's no button {action}{}: app_index buttons.", if items.is_empty() { " without items" } else { "" })),
    }
}

/// Rows of chats to click (show chats): icon, title, subtitle, what's opened.
#[derive(Clone, Debug)]
pub struct RowView {
    pub icon: String,
    pub title: String,
    pub subtitle: String,
    pub open: HostItem,
}

pub fn chats_rows(core: &MetaCore, refs: &[String]) -> Result<Vec<RowView>, String> {
    let st = core.settings.current();
    let assigned = chat_groups(&st);
    refs.iter()
        .map(|r| {
            let c = chat(core, &json!(r))?;
            let group = group_of(&c, &assigned);
            let subtitle = [
                desktop::pretty_path(&c.folder, c.home.as_deref()),
                text::time_ago(c.last_used),
                if group.is_empty() { String::new() } else { say("meta_chats.group_named", &[("name", &group)]) },
            ]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            Ok(RowView { icon: "baude-claude-symbolic".into(), title: c.title.clone(), subtitle, open: c.item() })
        })
        .collect()
}

// ---------------------------------------------------------------- what the tools do

pub fn handle(core: &mut MetaCore, tool: &str, args: &Value) -> Result<Answer, String> {
    Ok(match tool {
        "app_index" => {
            let name = args["section"].as_str().unwrap_or("").trim().to_owned();
            let rows = section(core, &name).ok_or_else(|| format!("No part {name:?}: its parts are {}.", SECTIONS.join(", ")))?;
            let f = args["filter"].as_str().unwrap_or("").trim().to_lowercase();
            let rows: Rows = rows.into_iter().filter(|(_, l)| f.is_empty() || l.to_lowercase().contains(&f)).collect();
            let text = rows.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>().join("\n");
            let text = if text.is_empty() { "(none)".into() } else { text };
            Answer::Now(json!({"text": trimmed(&text, 12_000, None), "data": rows.into_iter().map(|(r, _)| r).collect::<Vec<_>>()}))
        }
        "set_setting" => return set_setting(core, args),
        "show" => {
            let what = args["what"].as_str().unwrap_or("").trim().to_owned();
            let items: Vec<String> = args["items"].as_array().into_iter().flatten().map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned)).collect();
            let (kind, rest) = what.split_once(':').map_or((what.as_str(), ""), |(k, r)| (k, r));
            let st = core.settings.current();
            let spec = match kind {
                "setting" => {
                    if settings::find(&st, &core.window, rest).is_none() {
                        return Err(format!("No setting {rest:?}: they're {}.", setting_names(core)));
                    }
                    json!({"kind": "setting", "name": rest})
                }
                "chats" => {
                    chats_rows(core, &items)?;
                    json!({"kind": "chats", "items": items})
                }
                "pages" => return Err("There are no pages here.".into()),
                "changelog" => json!({"kind": "changelog"}),
                "button" => {
                    button(core, rest, &items)?;
                    json!({"kind": "button", "action": rest, "items": items})
                }
                _ => return Err("show takes setting:<name>, chats, pages, changelog or button:<action>.".into()),
            };
            core.show(spec);
            Answer::text("Shown under your reply.")
        }
        "read_chat" => {
            let c = chat(core, &args["chat"])?;
            let body = match c.transcript.as_ref().filter(|p| p.exists()) {
                Some(p) => text::transcript_text(p, super::REF_LIMIT),
                None => "(its transcript isn't here)".into(),
            };
            Answer::text(format!("<chat title=\"{}\">\n{body}\n</chat>", attr(&c.title)))
        }
        "rename_chat" => {
            let c = chat(core, &args["chat"])?;
            let title = tidy(&args["title"]);
            if title.is_empty() {
                return Err("A title is needed.".into());
            }
            if title == c.title {
                return Ok(Answer::text("It's called that already."));
            }
            rename_on_host(core, &c.item(), &title)?;
            let id = core.act(
                &say("meta_actions.renamed", &[("before", &c.title), ("after", &title)]),
                "rename_chat",
                json!({"chat": c.id, "host": c.host, "title": c.title}),
                json!({"chat": c.id, "host": c.host, "title": title}),
                vec![json!(["chat", c.id, "moved", say("meta_actions.renamed_note", &[])])],
            );
            Answer::text(format!("Renamed (action {id})."))
        }
        "undo" => {
            let a = find_action(core, &args["action"]).ok_or("No such action of yours: its id is in your replies.")?;
            let mut ids = vec![a.clone()];
            if args["turn"] == true {
                let mut turns: Vec<Vec<String>> = core.store.messages.iter().map(|m| ids_of(&m["actions"])).collect();
                if let Some(t) = core.turn.as_ref() {
                    turns.push(t.actions.clone());
                }
                if let Some(found) = turns.into_iter().find(|t| t.contains(&a)) {
                    ids = found;
                }
            }
            if ids.iter().all(|i| core.store.action(i).is_none_or(|x| x["state"] != "done")) {
                return Ok(Answer::text("That's undone already."));
            }
            let failed = core.undo_many(&ids, false);
            let undone: Vec<String> = ids
                .iter()
                .filter_map(|i| core.store.action(i))
                .filter(|x| x["state"] == "undone")
                .filter_map(|x| x["label"].as_str().map(str::to_owned))
                .collect();
            Answer::text(format!("Undone: {}.{}", undone.join(", "), if failed.is_empty() { String::new() } else { format!(" Not undone: {}.", failed.join("; ")) }))
        }
        "redo" => {
            let a = find_action(core, &args["action"]).filter(|a| core.store.action(a).is_some_and(|x| x["state"] == "undone"));
            let a = a.ok_or("No action of yours with that id is undone.")?;
            let failed = core.redo_many(std::slice::from_ref(&a), false);
            match failed.first() {
                Some(e) => Answer::Now(json!({"error": e})),
                None => Answer::text(format!("Done again: {}.", core.store.action(&a).and_then(|x| x["label"].as_str()).unwrap_or(""))),
            }
        }
        "open_form" => return forms::open_form(core, args),
        "fill_form" => return forms::fill_form(core, args),
        "highlight_chats" => {
            let found = infos(core, &args["chats"])?;
            core.lit = found.iter().map(|c| c.id.clone()).collect();
            core.push_effect(super::core::Effect::MarksChanged);
            Answer::text(format!("Highlighted {} in the left bar.", said_chats(&found)))
        }
        "move_chats" => {
            let found = infos(core, &args["chats"])?;
            let group = tidy(&args["group"]);
            let st = core.settings.current();
            let made = !group.is_empty() && !known_groups(core).contains(&group);
            let ids: Vec<String> = found.iter().map(|c| c.id.clone()).collect();
            let assigned = chat_groups(&st);
            let before: Map<String, Value> = ids.iter().map(|i| (i.clone(), assigned.get(i).map_or(Value::Null, |g| json!(g)))).collect();
            apply(core, "move_chats", &json!({"ids": ids, "group": group, "made": made}))?;
            let place = if group.is_empty() { say("meta_chats.no_group", &[]) } else { say("meta_chats.group_named", &[("name", &group)]) };
            let note_group = if group.is_empty() { say("meta_chats.no_group", &[]) } else { group.clone() };
            let id = core.act(
                &say("meta_chats.moved", &[("chats", &said_chats(&found)), ("where", &place)]),
                "move_chats",
                json!({"before": before, "group": group, "made": made}),
                json!({"ids": ids, "group": group, "made": made}),
                ids.iter().map(|i| json!(["chat", i, "moved", say("meta_chats.moved_note", &[("group", &note_group)])])).collect(),
            );
            Answer::text(format!("Moved to {place} (action {id})."))
        }
        "make_group" => {
            let name = tidy(&args["name"]);
            if name.is_empty() {
                return Err("A group's name is needed.".into());
            }
            if known_groups(core).contains(&name) {
                return Ok(Answer::text(format!("There's a group {name} already.")));
            }
            apply(core, "groups", &json!({"op": "make", "name": name}))?;
            let id = core.act(&say("meta_chats.made_group", &[("name", &name)]), "groups", json!({"op": "unmake", "name": name}), json!({"op": "make", "name": name}), vec![]);
            Answer::text(format!("Made {name} (action {id})."))
        }
        "rename_group" => {
            let old = known_group(core, &args["group"])?;
            let new = tidy(&args["name"]);
            if new.is_empty() || new == old {
                return Err("A new name is needed.".into());
            }
            let st = core.settings.current();
            let ids = group_members(core, &old);
            let assigned = chat_groups(&st);
            let names = made_groups(&st);
            let shown = picked(st.0.get("sidebar_groups"));
            let entries: Map<String, Value> = ids.iter().map(|i| (i.clone(), assigned.get(i).map_or(Value::Null, |g| json!(g)))).collect();
            let undo = json!({"op": "unrename", "old": old, "new": new, "entries": entries, "made": names.contains(&old),
                "new_made": names.contains(&new), "picked": shown.as_ref().is_some_and(|p| p.contains(&old)),
                "new_picked": shown.as_ref().is_some_and(|p| p.contains(&new))});
            apply(core, "groups", &json!({"op": "rename", "old": old, "new": new}))?;
            let id = core.act(&say("meta_chats.renamed_group", &[("old", &old), ("new", &new)]), "groups", undo, json!({"op": "rename", "old": old, "new": new}), vec![]);
            Answer::text(format!("Renamed (action {id})."))
        }
        "delete_group" => {
            let name = known_group(core, &args["group"])?;
            let st = core.settings.current();
            let ids = group_members(core, &name);
            let assigned = chat_groups(&st);
            let entries: Map<String, Value> = ids.iter().map(|i| (i.clone(), assigned.get(i).map_or(Value::Null, |g| json!(g)))).collect();
            let undo = json!({"op": "undelete", "name": name, "entries": entries, "made": made_groups(&st).contains(&name),
                "picked": picked(st.0.get("sidebar_groups")).is_some_and(|p| p.contains(&name))});
            apply(core, "groups", &json!({"op": "delete", "name": name}))?;
            let id = core.act(&say("meta_chats.deleted_group", &[("name", &name)]), "groups", undo, json!({"op": "delete", "name": name}), vec![]);
            Answer::text(format!("Deleted {name}; its chats are in no group (action {id})."))
        }
        "show_groups" => {
            let known = known_groups(core);
            let mut keys = Vec::new();
            let names: Vec<String> = args["groups"].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect();
            for n in &names {
                let n2 = n.trim().to_lowercase();
                let found = known.iter().find(|g| group_label(g).to_lowercase() == n2);
                match found {
                    Some(g) => keys.push(g.clone()),
                    None => return Err(format!("No group {n:?}: they're {}.", known.iter().map(|g| group_label(g)).collect::<Vec<_>>().join(", "))),
                }
            }
            keys.sort();
            keys.dedup();
            let st = core.settings.current();
            let before = picked(st.0.get("sidebar_groups"));
            let now = if keys.is_empty() { None } else { Some(keys.clone()) };
            if now == before {
                return Ok(Answer::text("That's what's listed already."));
            }
            apply(core, "filter", &json!({"key": "sidebar_groups", "value": now, "expect": before}))?;
            let label = if keys.is_empty() { say("meta_chats.listed_every", &[("what", "group")]) } else { say("meta_chats.listed", &[("names", &names.join(", "))]) };
            let id = core.act(&label, "filter", json!({"key": "sidebar_groups", "value": before, "expect": now}), json!({"key": "sidebar_groups", "value": now, "expect": before}), vec![]);
            Answer::text(format!("Listed (action {id})."))
        }
        "archive_chats" | "unarchive_chats" => {
            let archive = tool == "archive_chats";
            let found: Vec<ChatInfo> = infos(core, &args["chats"])?.into_iter().filter(|c| c.archived != archive).collect();
            if found.is_empty() {
                return Ok(Answer::text(format!("They're {} already.", if archive { "archived" } else { "listed" })));
            }
            let busy: Vec<ChatInfo> = found.iter().filter(|c| c.state == "working" || c.state == "waiting").cloned().collect();
            if archive && !busy.is_empty() {
                return Err(format!("{} {} at a turn: archiving would stop it, which can't be undone. Say so to the user.",
                    said_chats(&busy), if busy.len() == 1 { "is" } else { "are" }));
            }
            let chats: Vec<Value> = found.iter().map(|c| json!({"id": c.id, "host": c.host})).collect();
            apply(core, "archive", &json!({"chats": chats, "archived": archive, "expect": !archive}))?;
            let label = if archive { say("meta_chats.archived", &[("chats", &said_chats(&found))]) } else { say("meta_chats.unarchived", &[("chats", &said_chats(&found))]) };
            let note = if archive { say("meta_chats.archived_note", &[]) } else { say("meta_chats.back_note", &[]) };
            let id = core.act(&label, "archive",
                json!({"chats": chats, "archived": !archive, "expect": archive}),
                json!({"chats": chats, "archived": archive, "expect": !archive}),
                found.iter().map(|c| json!(["chat", c.id, if archive { "archived" } else { "added" }, note])).collect());
            Answer::text(format!("{} (action {id}).", if archive { "Archived" } else { "Unarchived" }))
        }
        "delete_chats" => return delete_chats(core, args),
        name if setup::names().contains(name) => return setup::handle(core, name, args),
        other => return Err(format!("There's no tool {other}.")),
    })
}

fn ids_of(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_owned).collect()
}

fn setting_names(core: &MetaCore) -> String {
    settings::all(&core.settings.current(), &core.window).iter().map(|s| s.name).collect::<Vec<_>>().join(", ")
}

fn find_action(core: &MetaCore, reference: &Value) -> Option<String> {
    let r = reference.as_str().unwrap_or("").trim();
    if r.is_empty() || r == "last" {
        return core.store.actions.iter().rev().find(|a| a["state"] == "done").and_then(|a| a["id"].as_str().map(str::to_owned));
    }
    core.store.action(r).and_then(|a| a["id"].as_str().map(str::to_owned))
}

fn known_group(core: &MetaCore, name: &Value) -> Result<String, String> {
    let name = tidy(name);
    if name.to_lowercase() == "no group" {
        return Err("No group isn't a group: it's the chats in none.".into());
    }
    if !known_groups(core).contains(&name) || name.is_empty() {
        return Err(format!("No group {name:?}: app_index groups lists them."));
    }
    Ok(name)
}

/// The ids of the chats in a group: those put in it, and sessions started in it and put in none.
fn group_members(core: &MetaCore, group: &str) -> Vec<String> {
    let st = core.settings.current();
    let assigned = chat_groups(&st);
    let mut out: Vec<String> = assigned.iter().filter(|(_, g)| *g == group).map(|(i, _)| i.clone()).collect();
    out.extend(all_chats(core).into_iter().filter(|c| !assigned.contains_key(&c.id) && group_of(c, &assigned) == group).map(|c| c.id));
    out
}

fn set_setting(core: &mut MetaCore, args: &Value) -> Result<Answer, String> {
    let name = args["name"].as_str().unwrap_or("").trim().to_owned();
    let st = core.settings.current();
    let s = settings::find(&st, &core.window, &name).ok_or_else(|| format!("No setting {name:?}: they're {}.", setting_names(core)))?;
    if !s.meta_sets {
        return Err(format!("{name} is the user's to change: show setting:{name} for them to."));
    }
    if let Some(cap) = name.strip_prefix("access_") {
        return access_set(core, cap.to_owned(), args["value"].clone());
    }
    let before = settings::value(&st, &name, &core.window).unwrap_or(Value::Null);
    let now = s.coerce(&args["value"])?;
    if name == "auto_update" && super::agent::repo().is_none() {
        return Err("Not a git checkout following a branch: there's nothing to update from.".into());
    }
    settings::put(&core.settings, &name, &now)?;
    core.push_effect(super::core::Effect::SettingChanged(name.clone()));
    core.show(json!({"kind": "setting", "name": name, "set": now}));
    if settings::same(&now, &before) {
        return Ok(Answer::text(format!("{name} is {} already. Its row is under your reply.", said_value(&now))));
    }
    let id = core.act(
        &say("meta_actions.setting_changed", &[("setting", &s.title), ("before", &said_value(&before)), ("after", &said_value(&now))]),
        "setting",
        json!({"name": name, "value": before}),
        json!({"name": name, "value": now}),
        vec![],
    );
    Ok(Answer::text(format!(
        "{name} is {} now (action {id}){}. Its row is under your reply.",
        said_value(&now),
        if s.note.is_empty() { String::new() } else { format!("; {}", s.note) }
    )))
}

/// A setting a row under a reply put (the user's own change): kept, and told to Meta with the next message.
pub fn row_set(core: &mut MetaCore, name: &str, value: &Value) {
    let st = core.settings.current();
    let Some(s) = settings::find(&st, &core.window, name) else { return };
    let Ok(v) = s.coerce(value) else { return };
    if settings::put(&core.settings, name, &v).is_ok() {
        core.push_effect(super::core::Effect::SettingChanged(name.to_owned()));
    }
}

fn host_client(core: &MetaCore, host: &str) -> Option<crate::connection::Client> {
    core.network.as_ref()?.client(host)
}

/// A chat renamed on its host (its host renames it, and lists it so).
fn rename_on_host(core: &MetaCore, item: &HostItem, title: &str) -> Result<(), String> {
    let client = host_client(core, &item.host).ok_or("its host isn't connected")?;
    let events = core.events.clone();
    let request = json!({"op": "rename", "session": item.id, "title": title});
    let host = item.host.clone();
    tokio_spawn(async move {
        let reply = ask_host(&client, request, "renamed").await.map_err(|e| e.to_string());
        let _ = events.send(Event::Host { what: HostAsk::Done { said: format!("rename on {host}") }, reply });
    });
    Ok(())
}

/// One request to a host and its reply, which must be `expected` (else what it said, as the error).
pub async fn ask_host(client: &crate::connection::Client, request: Value, expected: &str) -> Result<Value, String> {
    let work = async {
        let mut replies = client.request(request).await.map_err(|e| e.to_string())?;
        let reply = replies.recv().await.map_err(|e| e.to_string())?;
        if reply["op"] == expected {
            Ok(reply)
        } else {
            Err(reply["error"].as_str().or(reply["message"].as_str()).map_or_else(|| format!("it answered {}", reply["op"]), str::to_owned))
        }
    };
    tokio::time::timeout(std::time::Duration::from_secs(30), work).await.unwrap_or_else(|_| Err("it didn't answer".into()))
}

fn tokio_spawn<F: std::future::Future<Output = ()> + Send + 'static>(f: F) {
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn(f);
    } else if let Some(handle) = RUNTIME.get() {
        handle.spawn(f);
    }
}

/// The runtime a window's Meta asks hosts on, where its own thread has none (GTK's main thread).
pub static RUNTIME: OnceLock<tokio::runtime::Handle> = OnceLock::new();

/// A host answered: a refusal said.
pub fn host_answered(core: &mut MetaCore, what: HostAsk, reply: Result<Value, String>) {
    match what {
        HostAsk::Done { said } => {
            if let Err(why) = reply {
                core.toast(format!("The host didn't {said}: {why}"));
            }
        }
        HostAsk::Started { .. } => forms::started(core, what, reply),
        HostAsk::Access { host } => {
            if let Ok(r) = reply
                && r["state"].is_object()
            {
                access_known().lock().unwrap().insert(host, r["state"].clone());
                core.push_effect(super::core::Effect::RedrawLive);
            }
        }
    }
}

fn delete_chats(core: &mut MetaCore, args: &Value) -> Result<Answer, String> {
    let found = infos(core, &args["chats"])?;
    let hosted: Vec<ChatInfo> = found.iter().filter(|c| !c.own).cloned().collect();
    if !hosted.is_empty() {
        return Err(format!("{}: a host's session, whose deleting can't be undone here. Show button:trash for the user instead.", said_chats(&hosted)));
    }
    let desk: Vec<ChatInfo> = found.iter().filter(|c| c.desktop).cloned().collect();
    if !desk.is_empty() {
        return Err(format!("{}: Claude Desktop's, which keeps its own record of it. Show button:trash for the user instead.", said_chats(&desk)));
    }
    if found.iter().any(|c| core.window.open_chat.as_ref().is_some_and(|o| o.id == c.id)) {
        return Err("One of them is the chat open: the user switches to another first.".into());
    }
    let now = std::time::SystemTime::now();
    let recent: Vec<ChatInfo> = found
        .iter()
        .filter(|c| {
            c.transcript.as_ref().and_then(|p| p.metadata().ok()).and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|d| d.as_secs_f64() < super::DELETE_QUIET)
        })
        .cloned()
        .collect();
    if !recent.is_empty() {
        return Err(format!("{}: used in the last {} minutes, perhaps open elsewhere (another window, a terminal), which would write it again. Say so to the user.",
            said_chats(&recent), super::DELETE_QUIET as u64 / 60));
    }
    let trash = super::store::default_path().map_err(|e| e.to_string())?.with_file_name("trash");
    let folder = trash.join(format!("meta-{}", &uuid::Uuid::new_v4().simple().to_string()[..10]));
    let moved: Vec<Value> = found
        .iter()
        .filter_map(|c| {
            let src = c.transcript.clone().filter(|p| p.exists())?;
            let dst = folder.join(&c.id).join(src.file_name()?);
            Some(json!([src, dst]))
        })
        .collect();
    apply(core, "delete_chats", &json!({"moved": moved}))?;
    let back: Vec<Value> = moved.iter().map(|m| json!([m[1], m[0]])).collect();
    let infos_kept: Vec<Value> = found.iter().map(|c| json!({"id": c.id, "title": c.title, "cwd": c.folder})).collect();
    let id = core.act(&say("meta_app.deleted", &[("what", &said_chats(&found))]), "delete_chats",
        json!({"moved": back}), json!({"moved": moved, "infos": infos_kept}),
        found.iter().map(|c| json!(["chat", c.id, "removed", "deleted"])).collect());
    Ok(Answer::text(format!("Deleted: in Baude's trash; undo brings {} back (action {id}).", if found.len() == 1 { "it" } else { "them" })))
}

fn put_settings(core: &MetaCore, changes: Vec<(&str, Value)>) -> Result<(), String> {
    let mut map = Map::new();
    for (k, v) in changes {
        map.insert(k.into(), v);
    }
    core.settings.update(map).map_err(|e| e.to_string())
}

fn as_map(v: BTreeMap<String, String>) -> Value {
    if v.is_empty() { Value::Null } else { json!(v) }
}

fn as_list(v: Vec<String>) -> Value {
    if v.is_empty() { Value::Null } else { json!(v) }
}

/// Chats' chat_groups entries put back (entries: {id: entry, null: none}), each only while it's still in `now`.
fn entries_back(core: &MetaCore, entries: &Value, now: &str) -> Result<BTreeMap<String, String>, String> {
    let st = core.settings.current();
    let mut assigned = chat_groups(&st);
    let chats = all_chats(core);
    let entries = entries.as_object().cloned().unwrap_or_default();
    let moved = entries
        .keys()
        .filter(|i| {
            let c = chats.iter().find(|c| &c.id == *i);
            let g = match c {
                Some(c) => group_of(c, &assigned),
                None => assigned.get(*i).cloned().unwrap_or_default(),
            };
            g != now
        })
        .count();
    if moved > 0 {
        return Err(format!("{moved} of its chats moved since"));
    }
    for (i, e) in entries {
        match e.as_str() {
            Some(g) => {
                assigned.insert(i, g.to_owned());
            }
            None => {
                assigned.remove(&i);
            }
        }
    }
    Ok(assigned)
}

/// One of Meta's actions done or taken back (data: its redo's or undo's).
pub fn apply(core: &mut MetaCore, kind: &str, data: &Value) -> Result<(), String> {
    let st = core.settings.current();
    let mut names = made_groups(&st);
    let shown = picked(st.0.get("sidebar_groups"));
    match kind {
        "setting" => {
            let name = data["name"].as_str().unwrap_or("");
            settings::put(&core.settings, name, &data["value"])?;
            core.push_effect(super::core::Effect::SettingChanged(name.to_owned()));
        }
        "rename_chat" => {
            let id = data["chat"].as_str().unwrap_or("");
            let c = find_chat(core, id).ok_or("That chat isn't here any more.")?;
            rename_on_host(core, &c.item(), data["title"].as_str().unwrap_or(""))?;
        }
        "move_chats" => {
            if let Some(before) = data.get("before") {
                let group = data["group"].as_str().unwrap_or("");
                let assigned = entries_back(core, before, group)?;
                if data["made"] == true && !assigned.values().any(|g| g == group) {
                    names.retain(|g| g != group);
                }
                put_settings(core, vec![("chat_groups", as_map(assigned)), ("group_names", as_list(names))])?;
            } else {
                let group = data["group"].as_str().unwrap_or("").to_owned();
                let mut assigned = chat_groups(&st);
                for i in ids_of(&data["ids"]) {
                    assigned.insert(i, group.clone());
                }
                if !group.is_empty() && data["made"] == true && !names.contains(&group) {
                    names.push(group);
                }
                put_settings(core, vec![("chat_groups", as_map(assigned)), ("group_names", as_list(names))])?;
            }
            core.push_effect(super::core::Effect::MarksChanged);
        }
        "groups" => {
            let op = data["op"].as_str().unwrap_or("");
            match op {
                "make" => {
                    let n = data["name"].as_str().unwrap_or("").to_owned();
                    if !names.contains(&n) {
                        names.push(n);
                    }
                    put_settings(core, vec![("group_names", as_list(names))])?;
                }
                "unmake" => {
                    names.retain(|g| g != data["name"].as_str().unwrap_or(""));
                    put_settings(core, vec![("group_names", as_list(names))])?;
                }
                "rename" => {
                    let (old, new) = (data["old"].as_str().unwrap_or(""), data["new"].as_str().unwrap_or(""));
                    let ids = group_members(core, old);
                    let mut assigned = chat_groups(&st);
                    for i in ids {
                        assigned.insert(i, new.to_owned());
                    }
                    let mut renamed: Vec<String> = Vec::new();
                    for g in names {
                        let g = if g == old { new.to_owned() } else { g };
                        if !renamed.contains(&g) {
                            renamed.push(g);
                        }
                    }
                    let picked_now = shown.map(|p| {
                        let mut p: BTreeSet<String> = p.into_iter().collect();
                        if p.remove(old) {
                            p.insert(new.to_owned());
                        }
                        p.into_iter().collect::<Vec<_>>()
                    });
                    put_settings(core, vec![("chat_groups", as_map(assigned)), ("group_names", as_list(renamed)), ("sidebar_groups", json!(picked_now))])?;
                }
                "delete" => {
                    let name = data["name"].as_str().unwrap_or("");
                    let ids = group_members(core, name);
                    let mut assigned = chat_groups(&st);
                    for i in ids {
                        assigned.insert(i, String::new());
                    }
                    names.retain(|g| g != name);
                    let picked_now = shown.and_then(|p| {
                        let p: Vec<String> = p.into_iter().filter(|g| g != name).collect();
                        (!p.is_empty()).then_some(p)
                    });
                    put_settings(core, vec![("chat_groups", as_map(assigned)), ("group_names", as_list(names)), ("sidebar_groups", json!(picked_now))])?;
                }
                "unrename" => {
                    let (old, new) = (data["old"].as_str().unwrap_or(""), data["new"].as_str().unwrap_or(""));
                    let assigned = entries_back(core, &data["entries"], new)?;
                    names.retain(|g| g != new || data["new_made"] == true);
                    if data["made"] == true && !names.iter().any(|g| g == old) {
                        names.push(old.to_owned());
                    }
                    let picked_now = shown.map(|p| {
                        let mut p: BTreeSet<String> = p.into_iter().collect();
                        if data["picked"] == true {
                            p.insert(old.to_owned());
                            if data["new_picked"] != true {
                                p.remove(new);
                            }
                        }
                        p.into_iter().collect::<Vec<_>>()
                    });
                    put_settings(core, vec![("chat_groups", as_map(assigned)), ("group_names", as_list(names)), ("sidebar_groups", json!(picked_now))])?;
                }
                "undelete" => {
                    let name = data["name"].as_str().unwrap_or("");
                    let assigned = entries_back(core, &data["entries"], "")?;
                    if data["made"] == true && !names.iter().any(|g| g == name) {
                        names.push(name.to_owned());
                    }
                    let picked_now = shown.map(|mut p| {
                        if data["picked"] == true && !p.iter().any(|g| g == name) {
                            p.push(name.to_owned());
                            p.sort();
                        }
                        p
                    });
                    put_settings(core, vec![("chat_groups", as_map(assigned)), ("group_names", as_list(names)), ("sidebar_groups", json!(picked_now))])?;
                }
                other => return Err(format!("No such action: groups {other}")),
            }
            core.push_effect(super::core::Effect::MarksChanged);
        }
        "filter" => {
            if data["key"] != "sidebar_groups" {
                return Err("hosts aren't picked in ⋮ any more: the one listed is New session's".into());
            }
            let expect = picked(data.get("expect"));
            if shown != expect {
                return Err("what's listed changed since".into());
            }
            put_settings(core, vec![("sidebar_groups", data["value"].clone())])?;
            core.push_effect(super::core::Effect::MarksChanged);
        }
        "archive" => {
            let archive = data["archived"] == true;
            let chats = data["chats"].as_array().cloned().unwrap_or_default();
            for c in &chats {
                let id = c["id"].as_str().unwrap_or("");
                let info = find_chat(core, id).ok_or("that chat isn't here any more")?;
                if info.archived != (data["expect"] == true) {
                    return Err("archived or unarchived since".into());
                }
            }
            for c in chats {
                let host = c["host"].as_str().unwrap_or("").to_owned();
                let id = c["id"].as_str().unwrap_or("").to_owned();
                let client = host_client(core, &host).ok_or("its host isn't connected")?;
                let events = core.events.clone();
                let op = if archive { "archive" } else { "unarchive" };
                tokio_spawn(async move {
                    let expected = if op == "archive" { "archived" } else { "unarchived" };
                    let reply = ask_host(&client, json!({"op": op, "session": id}), expected).await.map_err(|e| e.to_string());
                    let _ = events.send(Event::Host { what: HostAsk::Done { said: op.to_owned() }, reply });
                });
            }
        }
        "delete_chats" => {
            let moved = data["moved"].as_array().cloned().unwrap_or_default();
            let pairs: Vec<(PathBuf, PathBuf)> = moved
                .iter()
                .map(|m| (PathBuf::from(m[0].as_str().unwrap_or("")), PathBuf::from(m[1].as_str().unwrap_or(""))))
                .collect();
            if let Some((src, dst)) = pairs.iter().find(|(_, d)| d.exists()) {
                return Err(format!("{} is there again (the chat was written to since); what was deleted is still at {}", dst.display(), src.display()));
            }
            let mut done: Vec<(PathBuf, PathBuf)> = Vec::new();
            for (src, dst) in &pairs {
                let moved = dst.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|_| std::fs::rename(src, dst));
                if let Err(e) = moved {
                    for (s, d) in done.iter().rev() {
                        let _ = std::fs::rename(d, s);
                    }
                    return Err(format!("couldn't move {}: {e}", src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()));
                }
                done.push((src.clone(), dst.clone()));
            }
            if let Ok(trash) = super::store::default_path().map(|p| p.with_file_name("trash")) {
                for (src, _) in &pairs {
                    if src.starts_with(&trash) {
                        for dir in src.ancestors().skip(1).take(2) {
                            let _ = std::fs::remove_dir(dir);
                        }
                    }
                }
            }
            core.push_effect(super::core::Effect::MarksChanged);
        }
        "models" => setup::apply_models(core, data)?,
        other => return Err(format!("No such action: {other}")),
    }
    Ok(())
}

// ---------------------------------------------------------------- access rules (access_<rule>)

pub const RULES: [&str; 17] = [
    "shell", "browser_read", "browser_write", "providers", "model_files", "spawn", "manage_read", "manage_write",
    "kube_read", "kube_write", "docker_read", "docker_write", "databases", "subscriptions_read", "subscriptions_write",
    "access_read", "access_write",
];
pub const WHO: [&str; 3] = ["everybody", "nobody", "chosen"];

fn capability(rule: &str) -> &str {
    rule.strip_suffix("_read").or_else(|| rule.strip_suffix("_write")).unwrap_or(rule)
}

/// A rule as every app names it (access.named).
pub fn rule_named(rule: &str) -> String {
    let cap = capability(rule);
    let key = match cap {
        "shell" => "kube.shell".to_owned(),
        "providers" => "deps.providers".to_owned(),
        "kube" => "window.kubernetes".to_owned(),
        "docker" => "window.docker".to_owned(),
        "databases" => "window.database_schemas".to_owned(),
        "subscriptions" => "subscriptions.title".to_owned(),
        other => format!("access.{other}"),
    };
    let said = if crate::copy::has(&key) { say(&key, &[]) } else { cap.to_owned() };
    if cap == rule {
        return said;
    }
    let side = if rule.ends_with("_read") { say("access.read", &[]) } else { say("access.write", &[]) };
    say("access.side", &[("capability", &said), ("side", &side)])
}

/// The hosts' access states as last looked (host key: state).
pub fn access_known() -> &'static Mutex<BTreeMap<String, Value>> {
    static KNOWN: OnceLock<Mutex<BTreeMap<String, Value>>> = OnceLock::new();
    KNOWN.get_or_init(|| Mutex::new(BTreeMap::new()))
}

/// The hosts' rules asked for again (each connected host's access state), never waited for.
pub fn access_look(core: &MetaCore) {
    let Some(network) = core.network.as_ref() else { return };
    let keys: Vec<String> = network.read(|app| app.hosts.remotes.iter().filter(|(_, r)| r.alive()).map(|(k, _)| k.clone()).collect());
    for key in keys {
        let Some(client) = network.client(&key) else { continue };
        let events = core.events.clone();
        tokio_spawn(async move {
            let reply = ask_host(&client, json!({"op": "access"}), "access").await.map_err(|e| e.to_string());
            let _ = events.send(Event::Host { what: HostAsk::Access { host: key }, reply });
        });
    }
}

fn rule_said(state: &Value, rule: &str) -> String {
    let r = &state["rules"][rule];
    if r.is_null() {
        return "unknown".into();
    }
    let who = r["who"].as_str().unwrap_or("unknown");
    if who != "chosen" {
        return who.to_owned();
    }
    let names: BTreeMap<String, String> = state["members"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| (m["id"].as_str().unwrap_or("").to_owned(), m["name"].as_str().unwrap_or("").to_owned()))
        .collect();
    let chosen: Vec<String> = r["members"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|m| names.get(m).cloned().unwrap_or_else(|| m.chars().take(8).collect()))
        .collect();
    format!("chosen: {}", chosen.join(", "))
}

/// A rule on each host, as last looked: "<host>: <rule>; …", or unknown.
pub fn access_said(rule: &str) -> String {
    let known = access_known().lock().unwrap();
    let said: Vec<String> = known
        .values()
        .map(|st| format!("{}: {}", st["host"].as_str().unwrap_or("?"), rule_said(st, rule)))
        .collect();
    if said.is_empty() { "unknown".into() } else { said.join("; ") }
}

pub fn access_settings() -> Vec<settings::Setting> {
    RULES
        .iter()
        .map(|rule| settings::Setting {
            name: rule_static(rule),
            title: rule_named(rule),
            takes: settings::Takes::Choice(WHO.iter().map(|w| (*w).to_owned()).collect()),
            note: format!(
                "who may use it on each host of the mesh, as [<host>:] everybody, nobody or chosen: <members>; you may narrow a rule, the user widens one on its row{}",
                if capability(rule) != *rule { "; who may write may read too" } else { "" }
            ),
            meta_sets: true,
            labels: Vec::new(),
        })
        .collect()
}

fn rule_static(rule: &str) -> &'static str {
    static NAMES: OnceLock<Vec<&'static str>> = OnceLock::new();
    let names = NAMES.get_or_init(|| RULES.iter().map(|r| &*Box::leak(format!("access_{r}").into_boxed_str())).collect());
    names[RULES.iter().position(|r| *r == rule).unwrap_or(0)]
}

fn order(who: &str) -> i32 {
    match who {
        "nobody" => 0,
        "chosen" => 1,
        _ => 2,
    }
}

/// Narrowed (off the main loop) on the host the value names, as access.narrow: only ever narrower.
fn access_set(core: &mut MetaCore, rule: String, value: Value) -> Result<Answer, String> {
    let value = value.as_str().map_or_else(|| value.to_string(), str::to_owned);
    let mut parts: Vec<String> = value.split(':').map(|p| p.trim().to_owned()).collect();
    let all = hosts(core);
    let known = access_known().lock().unwrap().clone();
    let mut host_key: Option<String> = None;
    if let Some(first) = parts.first()
        && !WHO.contains(&first.to_lowercase().as_str())
        && first.to_lowercase() != "unknown"
    {
        let found = all.iter().find(|(k, n, _)| n.to_lowercase() == first.to_lowercase() || k == first);
        let Some((k, _, _)) = found else {
            return Err(format!("No host {first:?}: they're {}.", all.iter().map(|h| h.1.clone()).collect::<Vec<_>>().join(", ")));
        };
        host_key = Some(k.clone());
        parts.remove(0);
    }
    let host_key = match host_key {
        Some(k) => k,
        None => core
            .network
            .as_ref()
            .and_then(|n| n.read(|app| app.hosts.remotes.iter().find(|(_, r)| r.is_local()).map(|(k, _)| k.clone())))
            .ok_or("this machine's host isn't connected")?,
    };
    let who = parts.first().map(|w| w.to_lowercase()).unwrap_or_default();
    if !WHO.contains(&who.as_str()) {
        return Err(format!("access_{rule} is [<host>:] everybody, nobody, or chosen: <members>."));
    }
    let mut new_rule = json!({"who": who});
    if who == "chosen" {
        let state = known.get(&host_key).cloned().unwrap_or_else(|| json!({"members": []}));
        let ids: BTreeMap<String, String> = state["members"].as_array().into_iter().flatten()
            .map(|m| (m["name"].as_str().unwrap_or("").to_lowercase(), m["id"].as_str().unwrap_or("").to_owned())).collect();
        let names: Vec<String> = parts[1..].join(":").split(',').map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()).collect();
        if names.iter().any(|n| !ids.contains_key(&n.to_lowercase())) {
            return Err(format!("Members are named as {}.", ids.keys().cloned().collect::<Vec<_>>().join(", ")));
        }
        new_rule["members"] = json!(names.iter().map(|n| ids[&n.to_lowercase()].clone()).collect::<Vec<_>>());
    }
    let client = host_client(core, &host_key).ok_or("that host isn't connected")?;
    let handle = RUNTIME.get().cloned().or_else(|| tokio::runtime::Handle::try_current().ok()).ok_or("no runtime")?;
    let shown_host = host_key.clone();
    let rule2 = rule.clone();
    let work = Box::new(move |_: &super::core::Confirmer| {
        handle.block_on(async move {
            let state = match ask_host(&client, json!({"op": "access"}), "access").await {
                Ok(r) => r["state"].clone(),
                Err(e) => return json!({"error": e.to_string()}),
            };
            let old = state["rules"][&rule2].clone();
            if old.is_null() {
                return json!({"now": format!("{}: unknown", state["host"].as_str().unwrap_or("?"))});
            }
            let (o, n) = (old["who"].as_str().unwrap_or(""), new_rule["who"].as_str().unwrap_or(""));
            let narrower = if order(o) != order(n) {
                order(n) < order(o)
            } else {
                n != "chosen" || {
                    let had: BTreeSet<&str> = old["members"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
                    new_rule["members"].as_array().into_iter().flatten().filter_map(Value::as_str).all(|m| had.contains(m))
                }
            };
            if !narrower {
                return json!({"error": format!("Only the user widens a rule: show setting:access_{rule2} for them to.")});
            }
            match ask_host(&client, json!({"op": "access_set", "capability": rule2, "rule": new_rule}), "access").await {
                Ok(r) => json!({"now": format!("{}: {}", r["state"]["host"].as_str().unwrap_or("?"), rule_said(&r["state"], &rule2)), "state": r["state"]}),
                Err(e) => json!({"error": e.to_string()}),
            }
        })
    });
    let done = Box::new(move |core: &mut MetaCore, out: Value| {
        if out["state"].is_object() {
            access_known().lock().unwrap().insert(shown_host.clone(), out["state"].clone());
        }
        core.show(json!({"kind": "setting", "name": format!("access_{rule}"), "where": shown_host}));
        json!({"text": format!("access_{rule} is {} now. Its row is under your reply.", out["now"].as_str().unwrap_or(""))})
    });
    Ok(Answer::Later { work, done: Some(done) })
}

/// The rows an access setting's card shows: (host key, host name, the rule's value there).
pub fn access_rows(core: &MetaCore, rule: &str, only: Option<&str>) -> Vec<(String, String, String)> {
    let known = access_known().lock().unwrap().clone();
    hosts(core)
        .into_iter()
        .filter(|(k, _, _)| only.is_none_or(|o| o == k))
        .map(|(k, n, _)| {
            let said = known.get(&k).map(|st| rule_said(st, rule)).unwrap_or_else(|| "unknown".into());
            let name = known.get(&k).and_then(|st| st["host"].as_str().map(str::to_owned)).unwrap_or(n);
            (k, name, said)
        })
        .collect()
}

/// A rule set from its row (the user's own: wider too).
pub fn access_row_set(core: &MetaCore, rule: &str, host: &str, who: &str) {
    let Some(client) = host_client(core, host) else { return };
    let events = core.events.clone();
    let request = json!({"op": "access_set", "capability": rule, "rule": {"who": who}});
    let host = host.to_owned();
    tokio_spawn(async move {
        let reply = ask_host(&client, request, "access").await.map_err(|e| e.to_string());
        let _ = events.send(Event::Host { what: HostAsk::Access { host }, reply });
    });
}

// ---------------------------------------------------------------- code mode: run_python

/// What runs run_python's code (meta.PYTHON_RUNNER, with check_code before it): in a Python of its own, its limits
/// set, app made of the tools it's given (a call each on the app's socket).
const PYTHON_RUNNER: &str = r#"import ast, builtins, json, socket, sys
sock, token, spec = sys.argv[1], sys.argv[2], json.loads(sys.argv[3])
code = sys.stdin.read()
LINES, SAFE = int(sys.argv[5]), set(spec["safe"])
BANNED = set(spec["banned"])
lines = [l for l in code.splitlines() if l.strip()]
def refuse(why):
    sys.stdout.write("\x00" + why)
    sys.exit(0)
if len(lines) > LINES:
    refuse(f"That's {len(lines)} lines: run_python runs at most {LINES}.")
try:
    tree = ast.parse(code, "<meta>", "exec")
except SyntaxError as e:
    refuse(f"SyntaxError: {e.msg} (line {e.lineno})")
n = sum(isinstance(x, ast.stmt) for x in ast.walk(tree))
if n > LINES:
    refuse(f"That's {n} statements: run_python runs at most {LINES}.")
for node in ast.walk(tree):
    if isinstance(node, (ast.Import, ast.ImportFrom, ast.Global, ast.Nonlocal, ast.ClassDef, ast.AsyncFunctionDef, ast.Await, ast.AsyncFor, ast.AsyncWith, ast.Yield, ast.YieldFrom)):
        refuse(f"{type(node).__name__} isn't allowed: only app's functions and plain Python.")
    if isinstance(node, ast.Name) and (node.id.startswith("_") or node.id in BANNED):
        refuse(f"{node.id} isn't allowed.")
    if isinstance(node, ast.Attribute):
        on_app = isinstance(node.value, ast.Name) and node.value.id == "app"
        if on_app and node.attr not in spec["tools"] or not on_app and node.attr not in SAFE:
            refuse(f".{node.attr} isn't allowed: app's tools and strings', lists', dicts' and sets' plain methods are.")
try:
    import resource
    for limit, value in ((resource.RLIMIT_CPU, int(sys.argv[4])), (resource.RLIMIT_FSIZE, 0), (resource.RLIMIT_AS, 2 << 30)):
        try:
            resource.setrlimit(limit, (value, value))
        except (ValueError, OSError):
            pass
except ImportError:
    pass
def call(tool, args):
    s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    s.connect(sock)
    s.sendall((json.dumps({"tool": tool, "args": args, "agent": token, "nested": True}) + "\n").encode())
    data = b""
    while not data.endswith(b"\n"):
        chunk = s.recv(1 << 16)
        if not chunk:
            break
        data += chunk
    s.close()
    return json.loads(data or b"{}")
class App:
    pass
app = App()
for name, props in spec["tools"].items():
    def fn(*args, _name=name, _props=props, **kw):
        if len(args) > len(_props):
            raise TypeError(f"{_name} takes at most {len(_props)} arguments")
        res = call(_name, {**dict(zip(_props, args)), **kw})
        if res.get("error"):
            raise RuntimeError(res["error"])
        return res["data"] if "data" in res else res.get("text")
    setattr(app, name, fn)
printed = []
def say(*args, sep=" ", end="\n"):
    printed.append(sep.join(map(str, args)) + end)
env = {"__builtins__": {**{n: getattr(builtins, n) for n in spec["builtins"]}, "print": say}, "app": app}
last = tree.body.pop() if tree.body and isinstance(tree.body[-1], ast.Expr) else None
value = None
try:
    exec(compile(tree, "<meta>", "exec"), env)
    if last is not None:
        value = eval(compile(ast.Expression(last.value), "<meta>", "eval"), env)
except Exception as e:
    printed.append(f"{type(e).__name__}: {e}\n")
out = "".join(printed)
if value is not None:
    out += value if isinstance(value, str) else json.dumps(value, ensure_ascii=False, default=str, indent=1)
sys.stdout.write(out.strip() or "(nothing printed)")
"#;

const CODE_BUILTINS: [&str; 28] = ["abs", "all", "any", "bool", "dict", "enumerate", "filter", "float", "int", "isinstance", "len",
    "list", "map", "max", "min", "range", "reversed", "round", "set", "sorted", "str", "sum", "tuple", "zip", "Exception",
    "ValueError", "KeyError", "RuntimeError"];
const SAFE_ATTRS: [&str; 52] = ["get", "items", "keys", "values", "append", "extend", "insert", "pop", "remove", "sort", "index",
    "count", "copy", "update", "setdefault", "add", "discard", "union", "intersection", "difference", "issubset", "issuperset",
    "lower", "upper", "strip", "lstrip", "rstrip", "split", "rsplit", "splitlines", "join", "replace", "startswith", "endswith",
    "find", "rfind", "title", "capitalize", "casefold", "isdigit", "isalpha", "isalnum", "isspace", "partition", "rpartition",
    "zfill", "center", "ljust", "rjust", "removeprefix", "removesuffix", "format"];
const CODE_BANNED: [&str; 22] = ["exec", "eval", "open", "compile", "globals", "locals", "vars", "getattr", "setattr", "delattr",
    "input", "breakpoint", "help", "type", "object", "super", "memoryview", "classmethod", "staticmethod", "property", "dir", "id"];
const CODE_SECONDS: u64 = 10;

/// run_python (on its own thread): its card found, its code run in a Python of its own whose calls of app's tools
/// come back on the socket (nested), what it printed kept with its card.
pub fn run_python(core: &mut MetaCore, call: Call) {
    let code = call.args["code"].as_str().unwrap_or("").to_owned();
    let setup = setup::names();
    let tools: Map<String, Value> = all_tools()
        .into_iter()
        .filter(|t| !setup.contains(t["name"].as_str().unwrap_or("")))
        .map(|t| {
            let props: Vec<Value> = t["inputSchema"]["properties"].as_object().map(|o| o.keys().map(|k| json!(k)).collect()).unwrap_or_default();
            (t["name"].as_str().unwrap_or("").to_owned(), Value::Array(props))
        })
        .collect();
    let at = {
        let turn = core.turn.as_mut().unwrap();
        turn.nested = None;
        turn.at = None;
        let _ = turn;
        let answer_at = core.run_tool_card("run_python", &json!({"code": code}));
        let turn = core.turn.as_mut().unwrap();
        turn.nested = answer_at;
        turn.at = answer_at;
        answer_at
    };
    let socket = core.socket_path();
    let token = core.agent.as_ref().map(|a| a.token.clone()).unwrap_or_default();
    let spec = json!({"tools": tools, "builtins": CODE_BUILTINS.to_vec(), "safe": SAFE_ATTRS.to_vec(), "banned": CODE_BANNED.to_vec()});
    let code2 = code.clone();
    let work = Box::new(move |_: &super::core::Confirmer| {
        let python = std::env::var("BAUDE_PYTHON").unwrap_or_else(|_| "python3".into());
        let mut argv: Vec<String> = vec![python, "-I".into(), "-c".into(), PYTHON_RUNNER.into(), socket, token, spec.to_string(),
            CODE_SECONDS.to_string(), super::CODE_LINES.to_string()];
        let sandbox = "/usr/bin/sandbox-exec";
        if cfg!(target_os = "macos") && Path::new(sandbox).exists() {
            let mut boxed = vec![sandbox.to_owned(), "-p".into(), "(version 1)(allow default)(deny file-write* (subpath \"/Users\") (subpath \"/private\") (subpath \"/tmp\") (subpath \"/Volumes\") (subpath \"/Library\") (subpath \"/Applications\"))(deny process-fork)(deny network-outbound (remote ip))(deny network-inbound)".into()];
            boxed.append(&mut argv);
            argv = boxed;
        }
        let child = std::process::Command::new(&argv[0])
            .args(&argv[1..])
            .current_dir(std::env::temp_dir())
            .env_clear()
            .env("PATH", "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin")
            .env("LANG", "C.UTF-8")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => return json!({"text": format!("OSError: {e}")}),
        };
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(code2.as_bytes());
        }
        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if start.elapsed().as_secs() > CODE_SECONDS + 2 => {
                    let _ = child.kill();
                    return json!({"text": format!("TimeoutError: stopped after {CODE_SECONDS} s")});
                }
                Ok(None) => std::thread::sleep(std::time::Duration::from_millis(30)),
                Err(e) => return json!({"text": format!("OSError: {e}")}),
            }
        }
        let out = child.wait_with_output().map(|o| (String::from_utf8_lossy(&o.stdout).trim().to_owned(), String::from_utf8_lossy(&o.stderr).trim().to_owned(), o.status.code()));
        match out {
            Ok((out, _, _)) if out.starts_with('\0') => json!({"error": out[1..].to_owned()}),
            Ok((out, err, code)) => {
                let out = if out.is_empty() {
                    match code {
                        None => format!("Stopped: it ran past {CODE_SECONDS} s, or used too much memory."),
                        Some(0) => "(nothing printed)".into(),
                        Some(c) => err.lines().last().map_or(format!("Its Python ended with {c}."), str::to_owned),
                    }
                } else {
                    out
                };
                json!({"text": trimmed(&out, 6000, None)})
            }
            Err(e) => json!({"text": format!("OSError: {e}")}),
        }
    });
    let done = Box::new(move |core: &mut MetaCore, out: Value| {
        if let Some(turn) = core.turn.as_mut() {
            turn.nested = None;
            turn.code.push(json!({"code": code, "output": out["text"]}));
        }
        let _ = at;
        out
    });
    let finish_error = |core: &mut MetaCore| {
        if let Some(turn) = core.turn.as_mut() {
            turn.nested = None;
        }
    };
    let _ = finish_error;
    core.answer_with(Answer::Later { work, done: Some(done) }, call.reply);
}

impl MetaCore {
    /// The card a call's on (for run_python's own card).
    pub fn run_tool_card(&mut self, tool: &str, args: &Value) -> Option<usize> {
        let turn = self.turn.as_mut()?;
        let base = |n: &str| n.strip_prefix("mcp__meta__").unwrap_or(n).to_owned();
        let found = turn.items.iter().position(|it| it["kind"] == "tool" && it["ran"] != true && base(it["name"].as_str().unwrap_or("")) == tool && it["state"] == "running");
        let at = match found {
            Some(at) => at,
            None => {
                turn.items.push(json!({"kind": "tool", "id": null, "name": tool, "input": args, "state": "running", "actions": [], "shown": []}));
                turn.items.len() - 1
            }
        };
        turn.items[at]["ran"] = json!(true);
        Some(at)
    }
}
