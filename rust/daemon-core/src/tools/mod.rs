//! The tools a chat's agent has of its host (BaudeInternal#604), each an MCP server on stdin and stdout that Claude
//! Code starts from the chat's --mcp-config: `baude-daemon chat-tools|mesh-tools|emission-tools|multiplex-tools
//! --socket <the host's socket>`. Each is a client of the host process's socket, as Python's were (the same wire
//! requests, the same hello `as`, the same relays through the mesh), in a process of this binary's a few MB big, not
//! a Python interpreter each.

pub(crate) mod chat;
pub(crate) mod client;
pub(crate) mod emission;
pub(crate) mod host;
pub(crate) mod mcp;
pub(crate) mod mesh;
pub(crate) mod multiplex;
pub(crate) mod notebooks;

/// Each server's tools/list, as Python's servers list them (tools/*.json, written by tools/generate.py).
pub(crate) mod lists {
    pub(crate) const CHAT: &str = include_str!("../../tools/chat.json");
    pub(crate) const MESH: &str = include_str!("../../tools/mesh.json");
    pub(crate) const EMISSION: &str = include_str!("../../tools/emission.json");
    pub(crate) const MULTIPLEX: &str = include_str!("../../tools/multiplex.json");
    pub(crate) const NOTEBOOKS: &str = include_str!("../../tools/notebooks.json");
}

use std::path::PathBuf;

use serde_json::Value;

/// Why a tool call failed.
#[derive(Debug, Clone)]
pub(crate) struct Error {
    pub text: String,
}

impl Error {
    pub fn value(text: impl Into<String>) -> Self {
        Error { text: text.into() }
    }
    pub fn os(text: impl Into<String>) -> Self {
        Error { text: text.into() }
    }
    pub fn key(key: &str) -> Self {
        Error {
            text: format!("missing field {key:?}"),
        }
    }
    pub fn said(&self) -> String {
        self.text.clone()
    }
}

/// Read a required field from a reply object.
pub(crate) fn field(d: &Value, key: &str) -> Result<Value, Error> {
    d.get(key).cloned().ok_or_else(|| Error::key(key))
}

/// The tools servers' own subcommands, run in place of the daemon: Some(exit code) if args name one.
pub fn run(args: &[String]) -> Option<i32> {
    if args.first().is_some_and(|a| a == "tools") {
        // (an agent's on another host: its tools here, in the chat's folder, hosttools')
        let (mut cwd, mut only) = (None, None);
        let mut rest = args[1..].iter();
        while let Some(arg) = rest.next() {
            match arg.as_str() {
                "--cwd" => cwd = rest.next().cloned(),
                "--only" => {
                    only = rest
                        .next()
                        .map(|o| o.split(',').map(str::to_owned).collect())
                }
                _ => {
                    eprintln!("baude-headless tools: unrecognized argument: {arg}");
                    return Some(2);
                }
            }
        }
        let Some(cwd) = cwd else {
            eprintln!("baude-headless tools: the following arguments are required: --cwd");
            return Some(2);
        };
        host::serve(&cwd, only);
        return Some(0);
    }
    if args.first().is_some_and(|a| a == "mcp") {
        // (baude-mcp: the mesh's tools and Record's notebooks for any agent, outside the apps)
        let (mut socket, mut by) = (None, None);
        let mut rest = args[1..].iter();
        while let Some(arg) = rest.next() {
            match arg.as_str() {
                "--socket" => socket = rest.next().map(PathBuf::from),
                "--name" => by = rest.next().cloned(),
                _ => {
                    eprintln!("baude-mcp: unrecognized argument: {arg}");
                    return Some(2);
                }
            }
        }
        mesh::serve_outside(socket, by.unwrap_or_else(|| "baude-mcp".into()));
        return Some(0);
    }
    let name = match args.first().map(String::as_str)? {
        "chat-tools" => "chat",
        "mesh-tools" => "mesh",
        "emission-tools" => "emission",
        "multiplex-tools" => "multiplex",
        _ => return None,
    };
    let (mut socket, mut meta, mut only) = (None, false, None);
    let mut rest = args[1..].iter();
    while let Some(arg) = rest.next() {
        let (flag, inline) = arg
            .split_once('=')
            .map_or((arg.as_str(), None), |(a, b)| (a, Some(b.to_owned())));
        match flag {
            "--socket" => socket = inline.or_else(|| rest.next().cloned()).map(PathBuf::from),
            "--as-meta" => meta = true,
            "--only" => only = inline.or_else(|| rest.next().cloned()),
            _ => {
                eprintln!("baude-headless {}: unrecognized argument: {arg}", args[0]);
                return Some(2);
            }
        }
    }
    let me = std::env::var("BAUDE_SESSION")
        .ok()
        .filter(|s| !s.is_empty());
    let only: Option<Vec<String>> = only.map(|o| o.split(',').map(str::to_owned).collect());
    match name {
        "chat" => chat::serve(me, socket),
        "mesh" => mesh::serve(me, socket, meta, only),
        "emission" => emission::serve(me, socket),
        _ => multiplex::serve(me, socket),
    }
    Some(0)
}
