//! A chat's MCP tools as commands in its agent's shell (BaudeInternal#688): `mcp__mesh__hosts | jq '.[].name'`.
//!
//! Each running agent has a folder of its own in the run folder, `agents/<chat>/`: `bin/`, a link to this binary for
//! each tool the chat has (mcp__<server>__<tool>), first on the agent's PATH; and `tools.sock`, which this host answers
//! for that chat only. A command connects to it, says which tool and its arguments, and the host runs the call itself,
//! outside any sandbox the agent's commands are in (Codex's), as the chat's own MCP server would (the same server, run
//! as a one-off: mcpcall::exchange). Only tools the chat runs without asking run this way: the rest are refused, to be
//! called as the MCP tool, where they're asked about.

use std::{
    collections::{BTreeMap, HashMap},
    path::{Path, PathBuf},
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, Ordering},
    },
};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{codex::McpServerSpec, given};

/// A tool's arguments, by name, in the order given: the tool's own (any JSON).
type Arguments = serde_json::Map<String, Value>;

/// How long a call may take, the server's start included: a task run or a wait for a reply can take minutes.
const WAIT_S: f64 = 600.0;
/// How long a server's tools may take to be listed, for its commands' links.
const LIST_S: f64 = 15.0;
/// The command's prefix: Claude Code's own name for an MCP server's tool.
pub const PREFIX: &str = "mcp__";

/// What a chat's commands may run: its servers, the tools it runs without asking, and the folder its calls run in.
#[derive(Clone, Default)]
struct Spec {
    servers: BTreeMap<String, McpServerSpec>,
    /// Claude Code's rules for them: a tool (mcp__s__t), a whole server's (mcp__s, mcp__s__*).
    allowed: Vec<String>,
    /// The chat's own denied tools (--disallowedTools), refused whatever allows them.
    denied: Vec<String>,
    /// Its agent runs every tool without asking (Bypass permissions).
    all: bool,
    /// Its agent only plans (Plan mode): nothing runs.
    plan: bool,
    cwd: String,
}

/// What a chat's agent is told of them (bot::told).
pub(crate) const TOLD: &str = "Your MCP tools are also commands in your shell, named as the tools are \
     (mcp__<server>__<tool>), so Bash can script and pipe them: `mcp__mesh__hosts | jq '.[].name'`. Give the arguments \
     as one JSON object (`mcp__mesh__read_chat '{\"session\": \"…\"}'`) or as `--name value` flags (a value that reads as \
     JSON is taken as JSON); `<tool> --help` prints its schema, and `ls \"$BAUDE_AGENT_DIR/bin\"` lists them. Text comes \
     out on stdout, an image as the path of a file it was saved to, a failure on stderr with exit code 1. Prefer them for \
     loops, filtering and chaining several calls in one command; a tool that asks for approval in this chat only runs \
     as the MCP tool.";

/// Does a chat's agent run here, where its shell can have them (Unix; not a model of another host's: proxied).
pub(crate) fn here(session: &crate::state::Session) -> bool {
    cfg!(unix) && crate::models::proxied(session.meta.model.as_deref()).is_none()
}

/// A chat's folder: its PATH's bin and its socket.
pub(crate) struct Shell {
    pub dir: PathBuf,
}

impl Shell {
    /// What an agent's started with for it: its bin first on the agent's PATH (environment: the chat's own, whose PATH
    /// it'd have had, else this process's), and BAUDE_AGENT_DIR, for its commands to find the socket by.
    pub fn env(&self, environment: &BTreeMap<String, String>) -> [(String, String); 2] {
        let rest = environment.get("PATH").cloned().or_else(|| std::env::var("PATH").ok()).unwrap_or_default();
        let bin = self.dir.join("bin").to_string_lossy().into_owned();
        let joined = if rest.is_empty() { bin } else { format!("{bin}{}{rest}", if cfg!(windows) { ";" } else { ":" }) };
        [("PATH".to_owned(), joined), ("BAUDE_AGENT_DIR".to_owned(), self.dir.to_string_lossy().into_owned())]
    }
}

/// A chat's listener, while its agent runs.
struct Live {
    dir: PathBuf,
    spec: Arc<Mutex<Spec>>,
    stop: Arc<AtomicBool>,
}

static LIVE: LazyLock<Mutex<HashMap<String, Live>>> = LazyLock::new(Default::default);

/// One request, one line: a tool's call, or its schema (help).
#[derive(Serialize, Deserialize)]
struct Request {
    tool: String,
    #[serde(default)]
    arguments: Option<Arguments>,
    #[serde(default)]
    help: bool,
}

/// The answer, one line: the call's result as its server gave it (any JSON: MCP's CallToolResult), the tool as its
/// server lists it (help), or why not.
#[derive(Default, Serialize, Deserialize)]
struct Reply {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    result: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tool: Option<Tool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

/// A tool as its server lists it, as far as it's read here.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Tool {
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
    #[serde(deserialize_with = "given::string", skip_serializing_if = "Option::is_none")]
    description: Option<String>,
    // (its arguments' JSON schema: any JSON, printed as it is)
    #[serde(rename = "inputSchema")]
    input_schema: Value,
}

/// What a tool's call gave (MCP's CallToolResult).
#[derive(Default, Deserialize)]
#[serde(default)]
struct CallResult {
    // (its items: any JSON, one of a kind not read here printed as it is)
    #[serde(deserialize_with = "given::each")]
    content: Vec<Value>,
    // (any JSON: the tool's own, printed as it is)
    #[serde(rename = "structuredContent")]
    structured_content: Option<Value>,
    #[serde(rename = "isError", deserialize_with = "given::only_true")]
    is_error: bool,
}

/// An item of it.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
enum Item {
    Text {
        #[serde(default, deserialize_with = "given::string")]
        text: Option<String>,
    },
    Image {
        #[serde(default, rename = "mimeType", deserialize_with = "given::string")]
        mime_type: Option<String>,
        #[serde(default, deserialize_with = "given::string")]
        data: Option<String>,
    },
    Resource {
        resource: ResourceText,
    },
}

/// A resource that's text (its bytes: none here).
#[derive(Deserialize)]
struct ResourceText {
    text: String,
}

/// Does a rule (Claude Code's: a tool, mcp__s for a whole server, mcp__s__*) name a tool.
fn names(rule: &str, tool: &str) -> bool {
    let rule = rule.strip_suffix("__*").unwrap_or(rule);
    tool == rule || tool.strip_prefix(rule).is_some_and(|rest| rest.starts_with("__"))
}

/// Is a tool one its chat runs without asking: not denied, not planning, and a rule names it, or its whole server.
fn allowed(spec: &Spec, tool: &str) -> bool {
    !spec.plan
        && !spec.denied.iter().any(|rule| names(rule, tool))
        && (spec.all || spec.allowed.iter().any(|rule| names(rule, tool)))
}

/// A tool's server and its own name: the server named first after mcp__ (the longest, as a server's name may have
/// __ in it).
fn split<'a>(spec: &'a Spec, tool: &str) -> Option<(&'a str, &'a McpServerSpec, String)> {
    let rest = tool.strip_prefix(PREFIX)?;
    spec.servers
        .iter()
        .filter_map(|(name, server)| {
            let own = rest.strip_prefix(name.as_str())?.strip_prefix("__")?;
            (!own.is_empty()).then(|| (name.as_str(), server, own.to_owned()))
        })
        .max_by_key(|(name, _, _)| name.len())
}

fn command_of(server: &McpServerSpec, cwd: &str) -> Option<std::process::Command> {
    let mut command = std::process::Command::new(server.command.as_deref().filter(|c| !c.is_empty())?);
    command.args(server.args.iter().flatten()).envs(server.env.iter().flatten());
    if Path::new(cwd).is_dir() {
        command.current_dir(cwd);
    }
    Some(command)
}

/// A server's tools as it lists them.
fn listed(name: &str, server: &McpServerSpec, cwd: &str, wait: f64) -> Result<Vec<Tool>, String> {
    let command = command_of(server, cwd).ok_or_else(|| format!("{name} is reached by URL, not run as a command"))?;
    let reply = crate::mcpcall::exchange(name, command, wait, None, &Arguments::new()).map_err(|e| e.0)?;
    Ok(reply.tools.flatten().unwrap_or_default().iter().filter_map(|t| given::read_as(t).ok()).collect())
}

/// The names of a server's tools: this binary's own servers' from their lists, any other's as it lists them.
fn names_of(name: &str, server: &McpServerSpec, cwd: &str) -> Vec<String> {
    let own = server.args.as_ref().and_then(|a| a.first()).and_then(|sub| match sub.as_str() {
        "chat-tools" => Some(crate::tools::lists::CHAT),
        "mesh-tools" => Some(crate::tools::lists::MESH),
        "emission-tools" => Some(crate::tools::lists::EMISSION),
        "multiplex-tools" => Some(crate::tools::lists::MULTIPLEX),
        _ => None,
    });
    let tools: Vec<Tool> = match own {
        Some(list) => serde_json::from_str(list).unwrap_or_default(),
        None => listed(name, server, cwd, LIST_S).unwrap_or_default(),
    };
    tools.into_iter().filter_map(|t| t.name).collect()
}

/// A request answered (on a thread of its own: a call can take minutes).
fn answer(spec: &Spec, request: Request) -> Reply {
    let fail = |error: String| Reply { error: Some(error), ..Default::default() };
    let Some((name, server, own)) = split(spec, &request.tool) else {
        return fail(format!("{} isn't one of this chat's tools", request.tool));
    };
    if request.help {
        return match listed(name, server, &spec.cwd, LIST_S) {
            Ok(tools) => match tools.into_iter().find(|t| t.name.as_deref() == Some(&own)) {
                Some(tool) => Reply { tool: Some(tool), ..Default::default() },
                None => fail(format!("{name} doesn't list {own}")),
            },
            Err(e) => fail(e),
        };
    }
    if !allowed(spec, &request.tool) {
        return fail(format!(
            "{} asks for your approval in this chat, so it can't run from the shell: call it as the MCP tool",
            request.tool
        ));
    }
    let Some(command) = command_of(server, &spec.cwd) else {
        return fail(format!("{name} is reached by URL, not run as a command"));
    };
    let arguments = request.arguments.unwrap_or_default();
    match crate::mcpcall::exchange(name, command, WAIT_S, Some(&own), &arguments) {
        Ok(reply) => Reply { result: reply.result, ..Default::default() },
        Err(e) => fail(e.0),
    }
}

#[cfg(unix)]
fn serve_one(stream: std::os::unix::net::UnixStream, spec: Arc<Mutex<Spec>>) {
    use std::io::{BufRead, BufReader, Write};
    let mut line = String::new();
    if BufReader::new(&stream).read_line(&mut line).is_err() {
        return;
    }
    let reply = match serde_json::from_str::<Request>(&line) {
        Ok(request) => {
            let spec = spec.lock().unwrap().clone();
            answer(&spec, request)
        }
        Err(e) => Reply { error: Some(format!("not a request: {e}")), ..Default::default() },
    };
    let mut stream = stream;
    let _ = writeln!(stream, "{}", serde_json::to_string(&reply).unwrap_or_default());
}

/// The folder for a chat: in the run folder, or /tmp/baude-<uid> where that's too long a path for a socket.
#[cfg(unix)]
fn folder(sid: &str, chars: usize) -> Option<PathBuf> {
    let short: String = sid.chars().filter(char::is_ascii_alphanumeric).take(chars).collect();
    [crate::state::runtime_dir(), PathBuf::from(format!("/tmp/baude-{}", crate::state::uid()))]
        .into_iter()
        .map(|run| run.join("agents"))
        .find_map(|agents| {
            let dir = agents.join(&short);
            let fits = dir.join("tools.sock").as_os_str().len() < 100;
            (fits && crate::state::own_dir(&agents).is_ok() && crate::state::own_dir(&dir).is_ok()).then_some(dir)
        })
}

/// A name fit to be a command's: letters, digits, _ and - only (a server's tool named a/../b isn't linked).
fn plain(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// This binary, as links point at it (Linux names a replaced one "… (deleted)": the path it was started from).
#[cfg(unix)]
fn exe() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let text = exe.to_string_lossy();
    Some(text.strip_suffix(" (deleted)").map_or(exe.clone(), PathBuf::from))
}

/// bin/ brought up to date: a link to this binary for each of its servers' tools, the links it no longer has gone, the
/// rest left as they are (a command being run isn't taken away while its server's tools are listed again). On a thread:
/// a server not of this binary's is started to list them. Nothing's made once its chat's agent has gone (release).
#[cfg(unix)]
fn link(sid: String, dir: PathBuf, spec: Spec) {
    std::thread::spawn(move || {
        let Some(exe) = exe() else { return };
        let mut wanted = std::collections::BTreeSet::new();
        for (name, server) in spec.servers.iter().filter(|(name, _)| plain(name)) {
            for tool in names_of(name, server, &spec.cwd).into_iter().filter(|t| plain(t)) {
                wanted.insert(format!("{PREFIX}{name}__{tool}"));
            }
        }
        // (held while the folder's changed: release waits for it, and a released chat's folder isn't made again)
        let live = LIVE.lock().unwrap();
        if live.get(&sid).is_none_or(|l| l.dir != dir) {
            return;
        }
        let bin = dir.join("bin");
        let _ = std::fs::create_dir_all(&bin);
        for entry in std::fs::read_dir(&bin).into_iter().flatten().flatten() {
            if !wanted.contains(&*entry.file_name().to_string_lossy()) {
                let _ = std::fs::remove_file(entry.path());
            }
        }
        for name in &wanted {
            let path = bin.join(name);
            if std::fs::read_link(&path).ok().as_deref() != Some(exe.as_path()) {
                let _ = std::fs::remove_file(&path);
                let _ = std::os::unix::fs::symlink(&exe, &path);
            }
        }
        drop(live);
    });
}

/// A chat's folder made (or kept) for its agent starting now, its socket answered from here on with what it's started
/// with. None where there's none (not Unix, no folder of the user's own to have it in).
pub(crate) fn prepare(
    session: &crate::state::Session,
    servers: &BTreeMap<String, McpServerSpec>,
    rules: &[String],
) -> Option<Shell> {
    #[cfg(unix)]
    {
        let sid = session.session_id().to_owned();
        let spec = Spec {
            servers: servers.clone(),
            allowed: rules.iter().chain(&session.meta.options.allowed_tools).cloned().collect(),
            denied: session.meta.options.disallowed_tools.clone(),
            all: session.meta.mode.as_deref() == Some("bypassPermissions"),
            plan: session.meta.mode.as_deref() == Some("plan"),
            cwd: session.meta.cwd.clone(),
        };
        let mut live = LIVE.lock().unwrap();
        // (the first agent since this host started: what a host before it left, which nothing answers, cleared)
        static SWEPT: std::sync::Once = std::sync::Once::new();
        SWEPT.call_once(sweep);
        if let Some(l) = live.get(&sid).filter(|l| !l.stop.load(Ordering::Relaxed) && l.dir.join("tools.sock").exists()) {
            *l.spec.lock().unwrap() = spec.clone();
            let dir = l.dir.clone();
            link(sid, dir.clone(), spec);
            return Some(Shell { dir });
        }
        if let Some(old) = live.remove(&sid) {
            stop(old);
        }
        // (a folder no other chat's agent has: one whose id starts the same takes a longer name)
        let taken: Vec<PathBuf> = live.values().map(|l| l.dir.clone()).collect();
        let dir = folder(&sid, 12).filter(|d| !taken.contains(d)).or_else(|| folder(&sid, 32))?;
        if taken.contains(&dir) {
            return None;
        }
        let socket = dir.join("tools.sock");
        let _ = std::fs::remove_file(&socket);
        let listener = std::os::unix::net::UnixListener::bind(&socket).ok()?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&socket, std::fs::Permissions::from_mode(0o600));
        }
        let shared = Arc::new(Mutex::new(spec.clone()));
        let halt = Arc::new(AtomicBool::new(false));
        let (theirs, halted) = (shared.clone(), halt.clone());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if halted.load(Ordering::Relaxed) {
                    break;
                }
                if let Ok(stream) = stream {
                    let spec = theirs.clone();
                    std::thread::spawn(move || serve_one(stream, spec));
                }
            }
        });
        live.insert(sid.clone(), Live { dir: dir.clone(), spec: shared, stop: halt });
        link(sid, dir.clone(), spec);
        Some(Shell { dir })
    }
    #[cfg(not(unix))]
    {
        let _ = (session, servers, rules);
        None
    }
}

/// Every chat's folder a host before this one left (it stopped without letting them go), taken away.
#[cfg(unix)]
fn sweep() {
    for run in [crate::state::runtime_dir(), PathBuf::from(format!("/tmp/baude-{}", crate::state::uid()))] {
        for entry in std::fs::read_dir(run.join("agents")).into_iter().flatten().flatten() {
            let dir = entry.path();
            if std::fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir()) {
                stop(Live { dir, spec: Default::default(), stop: Default::default() });
            }
        }
    }
}

#[cfg(unix)]
fn stop(live: Live) {
    live.stop.store(true, Ordering::Relaxed);
    let socket = live.dir.join("tools.sock");
    // (its listener woken to see it's stopped)
    let _ = std::os::unix::net::UnixStream::connect(&socket);
    let _ = std::fs::remove_file(&socket);
    let bin = live.dir.join("bin");
    if let Ok(links) = std::fs::read_dir(&bin) {
        for entry in links.flatten() {
            let _ = std::fs::remove_file(entry.path());
        }
    }
    let _ = std::fs::remove_dir(&bin);
    let out = live.dir.join("out");
    for entry in std::fs::read_dir(&out).into_iter().flatten().flatten() {
        let _ = std::fs::remove_file(entry.path());
    }
    let _ = std::fs::remove_dir(&out);
    let _ = std::fs::remove_dir(&live.dir);
}

/// A chat's agent gone: its folder and socket with it.
pub(crate) fn release(sid: &str) {
    #[cfg(unix)]
    if let Some(live) = LIVE.lock().unwrap().remove(sid) {
        stop(live);
    }
    #[cfg(not(unix))]
    let _ = sid;
}

/// A command's arguments as a tool's: one JSON object, or --name value pairs (--name=value too), each value JSON
/// where it reads as JSON (a number, true, a list) and text where it doesn't.
fn arguments(args: &[String]) -> Result<Arguments, String> {
    if let [only] = args
        && only.trim_start().starts_with('{')
    {
        return serde_json::from_str(only).map_err(|e| format!("the arguments aren't a JSON object: {e}"));
    }
    let mut out = Arguments::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        let Some(key) = arg.strip_prefix("--").filter(|k| !k.is_empty()) else {
            return Err(format!("{arg}: give the arguments as one JSON object, or as --name value"));
        };
        let (key, value) = match key.split_once('=') {
            Some((key, value)) => (key.to_owned(), value.to_owned()),
            None => (key.to_owned(), rest.next().cloned().ok_or_else(|| format!("--{key} has no value"))?),
        };
        let value = serde_json::from_str::<Value>(&value).unwrap_or(Value::String(value));
        out.insert(key.replace('-', "_"), value);
    }
    Ok(out)
}

/// What a call's result says on stdout: its text as it is (a tool's JSON is text, for jq), an image saved and its path,
/// anything else as JSON; true if the tool said it failed.
/// (result: any JSON, the server's own)
fn said(result: &Value, dir: &Path) -> (String, bool) {
    let mut out = Vec::new();
    let result = given::read_as::<CallResult>(result).unwrap_or_default();
    for (n, item) in result.content.iter().enumerate() {
        match given::read_as::<Item>(item) {
            Ok(Item::Text { text }) => out.push(text.unwrap_or_default()),
            Ok(Item::Image { mime_type, data }) => {
                use base64::Engine;
                let ext = mime_type.as_deref().and_then(|m| m.strip_prefix("image/")).unwrap_or("png");
                let bytes = base64::engine::general_purpose::STANDARD
                    .decode(data.unwrap_or_default())
                    .unwrap_or_default();
                let at = dir.join("out");
                let _ = std::fs::create_dir_all(&at);
                let stamp = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_millis());
                let path = at.join(format!("{stamp}-{n}.{ext}"));
                match std::fs::write(&path, bytes) {
                    Ok(()) => out.push(path.display().to_string()),
                    Err(e) => out.push(format!("(an image it couldn't save: {e})")),
                }
            }
            Ok(Item::Resource { resource }) => out.push(resource.text),
            Err(_) => out.push(item.to_string()),
        }
    }
    if out.is_empty()
        && let Some(structured) = result.structured_content
    {
        out.push(structured.to_string());
    }
    (out.join("\n"), result.is_error)
}

/// The command a link to this binary was run as (its name: mcp__server__tool): the call asked of its chat's socket,
/// what it answered printed. Its exit code.
pub fn shim(name: &str, args: &[String]) -> i32 {
    let help = matches!(args, [one] if one == "--help" || one == "-h");
    let arguments = if help {
        None
    } else {
        match arguments(args) {
            Ok(a) => Some(a),
            Err(e) => {
                eprintln!("{name}: {e}");
                return 2;
            }
        }
    };
    let Some(dir) = std::env::var_os("BAUDE_AGENT_DIR").map(PathBuf::from) else {
        eprintln!("{name}: BAUDE_AGENT_DIR isn't set: run it in a shell of a Baude chat's agent");
        return 2;
    };
    match ask(&dir, &Request { tool: name.to_owned(), arguments, help }) {
        Ok(Reply { error: Some(error), .. }) => {
            eprintln!("{name}: {error}");
            1
        }
        Ok(Reply { tool: Some(tool), .. }) => {
            println!("usage: {name} '{{\"name\": value, …}}'  or  {name} --name value …\n");
            if let Some(about) = tool.description {
                println!("{about}\n");
            }
            println!("{}", serde_json::to_string_pretty(&tool.input_schema).unwrap_or_default());
            0
        }
        Ok(Reply { result, .. }) => {
            let (text, failed) = said(&result.unwrap_or_default(), &dir);
            if failed {
                eprintln!("{text}");
                1
            } else {
                if !text.is_empty() {
                    println!("{text}");
                }
                0
            }
        }
        Err(e) => {
            eprintln!("{name}: {e}");
            1
        }
    }
}

#[cfg(unix)]
fn ask(dir: &Path, request: &Request) -> Result<Reply, String> {
    use std::io::{BufRead, BufReader, Write};
    let socket = dir.join("tools.sock");
    let mut stream = std::os::unix::net::UnixStream::connect(&socket).map_err(|e| match e.kind() {
        std::io::ErrorKind::PermissionDenied => format!(
            "the sandbox this command runs in doesn't let it reach {} (Codex's: run the chat in Full access, or call \
             the MCP tool)",
            socket.display()
        ),
        _ => format!("this chat's tools aren't answering at {} ({e}): its agent may have stopped", socket.display()),
    })?;
    writeln!(stream, "{}", serde_json::to_string(request).unwrap_or_default()).map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line).map_err(|e| e.to_string())?;
    serde_json::from_str(&line).map_err(|_| "the host stopped before it answered".to_owned())
}

#[cfg(not(unix))]
fn ask(_dir: &Path, _request: &Request) -> Result<Reply, String> {
    Err("MCP tools as commands work on macOS and Linux only for now".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(allowed: &[&str]) -> Spec {
        Spec {
            servers: ["chat", "mesh", "my__app"]
                .iter()
                .map(|n| (n.to_string(), McpServerSpec::default()))
                .collect(),
            allowed: allowed.iter().map(|s| s.to_string()).collect(),
            denied: Vec::new(),
            all: false,
            plan: false,
            cwd: String::new(),
        }
    }

    #[test]
    fn only_tools_run_unasked_run_from_the_shell() {
        let s = spec(&["mcp__mesh__hosts", "mcp__chat", "mcp__my__app__*"]);
        assert!(allowed(&s, "mcp__mesh__hosts"));
        assert!(!allowed(&s, "mcp__mesh__run_task"));
        assert!(!allowed(&s, "mcp__mesh__hosts_x"));
        assert!(allowed(&s, "mcp__chat__ask_user"));
        assert!(!allowed(&s, "mcp__chatter__x"));
        assert!(allowed(&s, "mcp__my__app__frame"));
        assert!(allowed(&Spec { all: true, ..spec(&[]) }, "mcp__mesh__run_task"));
        assert!(!allowed(&Spec { denied: vec!["mcp__mesh__hosts".into()], ..s.clone() }, "mcp__mesh__hosts"));
        assert!(!allowed(&Spec { denied: vec!["mcp__chat".into()], all: true, ..s.clone() }, "mcp__chat__ask_user"));
        assert!(!allowed(&Spec { plan: true, ..s.clone() }, "mcp__mesh__hosts"));
        assert!(plain("hosts") && !plain("a/../b") && !plain(""));
    }

    #[test]
    fn a_tool_is_split_by_its_longest_server() {
        let s = spec(&[]);
        assert_eq!(split(&s, "mcp__my__app__frame").map(|(n, _, t)| (n, t)), Some(("my__app", "frame".to_owned())));
        assert_eq!(split(&s, "mcp__mesh__hosts").map(|(n, _, t)| (n, t)), Some(("mesh", "hosts".to_owned())));
        assert!(split(&s, "mcp__mesh__").is_none());
        assert!(split(&s, "mcp__nope__x").is_none());
    }

    #[test]
    fn arguments_are_json_or_flags() {
        // (sent in the order given)
        let sent = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            serde_json::to_string(&arguments(&args).unwrap()).unwrap()
        };
        assert_eq!(sent(&[r#"{"z": 1, "a": 2}"#]), r#"{"z":1,"a":2}"#);
        assert_eq!(sent(&["--z", "1", "--a", "2"]), r#"{"z":1,"a":2}"#);
        let a = |v: &[&str]| {
            arguments(&v.iter().map(|s| s.to_string()).collect::<Vec<_>>()).map(|a| serde_json::to_value(a).unwrap())
        };
        assert_eq!(a(&[r#"{"id": "x", "n": 2}"#]).unwrap(), serde_json::json!({"id": "x", "n": 2}));
        assert_eq!(
            a(&["--id", "abc", "--max-chars=20", "--wait", "true", "--names", "[\"a\"]"]).unwrap(),
            serde_json::json!({"id": "abc", "max_chars": 20, "wait": true, "names": ["a"]})
        );
        assert_eq!(a(&[]).unwrap(), serde_json::json!({}));
        assert!(a(&["--id"]).is_err());
        assert!(a(&["bare"]).is_err());
    }

    #[test]
    fn a_result_says_its_text_and_saves_its_images() {
        let dir = std::env::temp_dir().join(format!("baude-shellmcp-{}", std::process::id()));
        let (text, failed) = said(
            &serde_json::json!({"content": [{"type": "text", "text": "[1,2]"}, {"type": "image", "mimeType": "image/png", "data": "aGk="}]}),
            &dir,
        );
        assert!(!failed);
        let mut lines = text.lines();
        assert_eq!(lines.next(), Some("[1,2]"));
        let saved = lines.next().unwrap();
        assert_eq!(std::fs::read(saved).unwrap(), b"hi");
        let (_, failed) = said(&serde_json::json!({"content": [{"type": "text", "text": "no"}], "isError": true}), &dir);
        assert!(failed);
        // (text in a resource; what isn't read here, as it is; and structured content only where there's nothing else)
        let odd = serde_json::json!({"content": [{"type": "resource", "resource": {"text": "in it"}},
            {"type": "resource", "resource": {"uri": "u"}}, {"type": "new", "n": 1}, {"type": "text"}, 5], "structuredContent": {"a": 1}, "isError": "no"});
        let want = "in it\n{\"type\":\"resource\",\"resource\":{\"uri\":\"u\"}}\n{\"type\":\"new\",\"n\":1}\n\n5";
        assert_eq!(said(&odd, &dir), (want.to_owned(), false));
        assert_eq!(said(&serde_json::json!({"content": [], "structuredContent": {"a": 1}}), &dir).0, "{\"a\":1}");
        std::fs::remove_file(saved).unwrap();
        let _ = std::fs::remove_dir(dir.join("out"));
        let _ = std::fs::remove_dir(&dir);
    }

    /// A call through a chat's socket, to a fake server (python3) that adds; and one its chat would be asked about.
    #[cfg(unix)]
    #[test]
    fn a_call_goes_through_the_socket_to_its_server() {
        if std::process::Command::new("python3").arg("-c").arg("pass").status().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("baude-shellmcp-sock-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("fake.py"), FAKE).unwrap();
        let server = McpServerSpec {
            command: Some("python3".into()),
            args: Some(vec!["-u".into(), dir.join("fake.py").display().to_string()]),
            ..Default::default()
        };
        let spec = Spec {
            servers: BTreeMap::from([("fake".to_owned(), server)]),
            allowed: vec!["mcp__fake__add".into()],
            denied: Vec::new(),
            all: false,
            plan: false,
            cwd: dir.display().to_string(),
        };
        let socket = dir.join("tools.sock");
        let listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let shared = Arc::new(Mutex::new(spec));
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let spec = shared.clone();
                std::thread::spawn(move || serve_one(stream, spec));
            }
        });
        let call = |tool: &str| {
            ask(&dir, &Request { tool: tool.into(), arguments: Some(serde_json::from_str(r#"{"a": 2, "b": 3}"#).unwrap()), help: false })
                .unwrap()
        };
        assert_eq!(said(&call("mcp__fake__add").result.unwrap(), &dir).0, "5");
        assert!(call("mcp__fake__secret").error.unwrap().contains("approval"));
        assert!(call("mcp__other__x").error.unwrap().contains("isn't one of"));
        let help = ask(&dir, &Request { tool: "mcp__fake__add".into(), arguments: None, help: true }).unwrap();
        assert_eq!(help.tool.unwrap().name.as_deref(), Some("add"));
        std::fs::remove_file(&socket).unwrap();
        std::fs::remove_file(dir.join("fake.py")).unwrap();
        std::fs::remove_dir(&dir).unwrap();
    }

    #[cfg(unix)]
    const FAKE: &str = r#"
import json, sys
for line in sys.stdin:
    msg = json.loads(line)
    mid, method = msg.get("id"), msg.get("method")
    if mid is None:
        continue
    if method == "initialize":
        res = {"protocolVersion": "2025-06-18", "capabilities": {"tools": {}}, "serverInfo": {"name": "fake", "version": "1"}}
    elif method == "tools/list":
        res = {"tools": [{"name": "add", "inputSchema": {"type": "object"}}, {"name": "secret", "inputSchema": {"type": "object"}}]}
    else:
        p = msg["params"]
        res = {"content": [{"type": "text", "text": str(p["arguments"]["a"] + p["arguments"]["b"])}]}
    print(json.dumps({"jsonrpc": "2.0", "id": mid, "result": res}), flush=True)
"#;
}
