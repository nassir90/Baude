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

/// A tool's arguments as its agent gave them (any JSON object), read into a struct of the fields that tool takes.
/// The readers here take what the agent gives as leniently as the tools always have: an empty string or a null as
/// nothing given, an integer as its text too, a flag by its truthiness.
pub(crate) mod args {
    use serde::{Deserialize, Deserializer, de::DeserializeOwned};
    use serde_json::Value;

    use super::Error;

    /// a (a tool's free-form input) read as T; Err says which field wasn't as the tool takes it.
    pub(crate) fn read<T: DeserializeOwned>(a: &Value) -> Result<T, Error> {
        T::deserialize(a).map_err(|e| Error::value(e.to_string()))
    }

    /// Any JSON value, the reader's own input.
    fn any<'de, D: Deserializer<'de>>(d: D) -> Result<Value, D::Error> {
        Value::deserialize(d)
    }

    /// A string given that isn't empty (anything else: none).
    pub(crate) fn text<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        Ok(match any(d)? {
            Value::String(s) if !s.is_empty() => Some(s),
            _ => None,
        })
    }

    /// Whatever was given, by its truthiness (an empty string or list, 0 and null are false).
    pub(crate) fn truthy<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
        Ok(crate::state::truthy(&any(d)?))
    }

    /// true unless it's given as false.
    pub(crate) fn unless_false<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
        Ok(any(d)? != Value::Bool(false))
    }

    /// Only true given as true.
    pub(crate) fn only_true<'de, D: Deserializer<'de>>(d: D) -> Result<bool, D::Error> {
        Ok(any(d)? == Value::Bool(true))
    }

    /// An integer as int() takes one (a number, truncated; its text; a flag), none if nothing (falsy) was given.
    pub(crate) fn int<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        let v = any(d)?;
        if !crate::state::truthy(&v) {
            return Ok(None);
        }
        loose_int(&v)
            .map(Some)
            .ok_or_else(|| serde::de::Error::custom(format!("invalid integer: {v}")))
    }

    /// A whole JSON number given (not a flag, not text), else none.
    pub(crate) fn whole<'de, D: Deserializer<'de>>(d: D) -> Result<Option<i64>, D::Error> {
        Ok(any(d)?.as_i64())
    }

    /// A JSON number given (not a flag, not text), else none.
    pub(crate) fn number<'de, D: Deserializer<'de>>(d: D) -> Result<Option<f64>, D::Error> {
        Ok(any(d)?.as_f64())
    }

    /// An integer as int() takes one, or none.
    pub(crate) fn loose_int(v: &Value) -> Option<i64> {
        match v {
            Value::Number(n) => n.as_i64().or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
            Value::String(s) => crate::text::parse_int(s),
            Value::Bool(b) => Some(*b as i64),
            _ => None,
        }
    }

    /// The value given, none for null or nothing; a field of T's type (a wire field the tool passes on as it is).
    pub(crate) fn given<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        d: D,
    ) -> Result<Option<T>, D::Error> {
        match any(d)? {
            Value::Null => Ok(None),
            v => T::deserialize(v)
                .map(Some)
                .map_err(serde::de::Error::custom),
        }
    }

    /// Any value given, as text: a string as it is, anything else as JSON says it.
    pub(crate) fn said<'de, D: Deserializer<'de>>(d: D) -> Result<String, D::Error> {
        Ok(crate::text::str_of(&any(d)?))
    }

    /// said, none for null.
    pub(crate) fn said_opt<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        Ok(match any(d)? {
            Value::Null => None,
            v => Some(crate::text::str_of(&v)),
        })
    }

    /// A string given, empty or not (anything else: none).
    pub(crate) fn string<'de, D: Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
        Ok(match any(d)? {
            Value::String(s) => Some(s),
            _ => None,
        })
    }

    /// A flag given: true only as true (null or anything else false); none if it isn't given at all.
    pub(crate) fn flag<'de, D: Deserializer<'de>>(d: D) -> Result<Option<bool>, D::Error> {
        Ok(Some(any(d)? == Value::Bool(true)))
    }

    /// A field given, null too (Some(None)), as a nullable field of the wire's: none if it isn't given at all.
    pub(crate) fn present<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        d: D,
    ) -> Result<Option<Option<T>>, D::Error> {
        match any(d)? {
            Value::Null => Ok(Some(None)),
            v => T::deserialize(v)
                .map(|t| Some(Some(t)))
                .map_err(serde::de::Error::custom),
        }
    }

    /// What was given as T, or T's default if it isn't one (another version's, or an agent's own record).
    pub(crate) fn lenient<'de, D: Deserializer<'de>, T: DeserializeOwned + Default>(
        d: D,
    ) -> Result<T, D::Error> {
        Ok(T::deserialize(any(d)?).unwrap_or_default())
    }

    /// A list, those of its items that are Ts (null or not a list: none).
    pub(crate) fn each<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        d: D,
    ) -> Result<Vec<T>, D::Error> {
        Ok(match any(d)? {
            Value::Array(items) => items
                .into_iter()
                .filter_map(|x| T::deserialize(x).ok())
                .collect(),
            _ => Vec::new(),
        })
    }

    /// The value given if it's truthy, as T; none for a falsy one.
    pub(crate) fn truthy_as<'de, D: Deserializer<'de>, T: DeserializeOwned>(
        d: D,
    ) -> Result<Option<T>, D::Error> {
        match any(d)? {
            v if !crate::state::truthy(&v) => Ok(None),
            v => T::deserialize(v)
                .map(Some)
                .map_err(serde::de::Error::custom),
        }
    }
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
