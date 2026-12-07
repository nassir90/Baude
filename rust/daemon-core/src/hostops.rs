//! The host's reads of this machine for a head anywhere (BaudeInternal#604): its folders (list_dir), git, Signal's
//! names, Kubernetes, Docker and databases, a model's files, and agents' MCP relays. Each op is checked as Python's
//! serverrun checks it (access.OPS' rule, then a member's managed chat or folder), then answered off the runtime's
//! thread (spawn_blocking: kubectl, docker and git take a while), as Python answers each on a thread of its own.

use std::path::Path;

use serde_json::Value;

use crate::{
    server::{Host, Sender, deny, error, reply},
    state::{expand, real, text},
};

/// The ops answered here; the rest go on to sessions.
pub(crate) fn handles(op: &str) -> bool {
    matches!(
        op,
        "list_dir"
            | "git"
            | "signal_names"
            | "kube"
            | "docker"
            | "databases"
            | "kube_follow"
            | "docker_follow"
            | "files"
            | "mcp_relay"
            | "mcp"
            | "mcp_close"
            | "mcp_line"
    )
}

/// What went wrong in a read, as Python's handlers say it: an exception's type's name and its text ("KeyError",
/// "'x'"). kube, docker and databases say both; the folder reads say a ValueError's or OSError's text alone.
#[derive(Debug)]
pub(crate) enum Failure {
    Typed(&'static str, String),
}

impl Failure {
    pub fn value(text: impl Into<String>) -> Self {
        Failure::Typed("ValueError", text.into())
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure::Typed(
            crate::state::os_error_name(&error),
            crate::state::os_text(&error, None),
        )
    }
}

pub(crate) type Answer = Result<Value, Failure>;

/// The rule an op's checked for (access.OPS: _kube, _docker and the plain ones).
fn rule(msg: &Value) -> Option<&'static str> {
    let what = msg["what"].as_str().unwrap_or_default();
    Some(match msg["op"].as_str()? {
        "kube" if what == "exec" => "shell",
        "kube" if matches!(what, "delete" | "apply") => "kube_write",
        "kube" | "kube_follow" => "kube_read",
        "docker" if what == "exec" => "shell",
        "docker" if matches!(what, "start" | "stop" | "restart" | "remove") => "docker_write",
        "docker" | "docker_follow" => "docker_read",
        "databases" => "databases",
        "files" => "model_files",
        "list_dir" | "git" | "signal_names" => "manage_read",
        _ => return None,
    })
}

/// Is path (absolute) in the folder of a chat here conn may manage? (serverrun.managed_folder)
pub(crate) fn managed_folder(server: &crate::server::Server, conn: u64, path: &Value) -> bool {
    let Some(path) = text(path).map(expand).filter(|p| p.is_absolute()) else {
        return false;
    };
    let resolved = real(&path);
    let own = server.sessions.values().any(|s| {
        text(&s.meta["cwd"]).is_some_and(|cwd| {
            let folder = real(Path::new(cwd));
            resolved.starts_with(&folder)
        }) && server.allowed(conn, "manage_read", Some(s))
    });
    // (Claude Desktop's chats listed here too: judged by the host's own rule, as a chat with none of its own)
    own || server.allowed(conn, "manage_read", None)
        && crate::desktopchats::folders(|cli| server.sessions.contains_key(cli))
            .iter()
            .any(|cwd| resolved.starts_with(real(Path::new(cwd))))
}

/// An op of this module's, taken: checked, then answered on a blocking thread (or refused at once).
pub(crate) fn handle(
    host: &Host,
    server: &mut crate::server::Server,
    conn: u64,
    msg: &Value,
) -> Option<Value> {
    let op = msg["op"].as_str().unwrap_or_default().to_owned();
    let op = op.as_str();
    if let Some(cap) = rule(msg)
        && !server.allowed(conn, cap, None)
    {
        return Some(deny(msg, cap));
    }
    let member = server.connections[&conn].origin.is_some();
    if matches!(op, "git" | "signal_names") && member {
        if let Some(sid) = text(&msg["session"]).filter(|s| !s.is_empty())
            && !server.allowed(conn, "manage_read", server.sessions.get(sid))
        {
            return Some(deny(msg, "manage_read"));
        }
        if !managed_folder(server, conn, &msg["cwd"]) {
            return Some(deny(msg, "manage_read"));
        }
    }
    let tx: Sender = server.connections[&conn].tx.clone();
    match op {
        "mcp_relay" => return Some(crate::mcprelay::relay(server, conn, msg)),
        "mcp" | "mcp_close" | "mcp_line" => {
            // (a connection relaying nothing: on to the chats' path, which says "no session None")
            return crate::mcprelay::line(server, conn, msg)
                .or_else(|| crate::sessions::handle(server, conn, msg));
        }
        "kube_follow" | "docker_follow" => {
            let (host, msg, kube) = (host.clone(), msg.clone(), op == "kube_follow");
            tokio::task::spawn_blocking(move || {
                if kube {
                    crate::hostkube::follow(&host, &msg, &tx)
                } else {
                    crate::hostdocker::follow(&host, &msg, &tx)
                }
            });
            return None;
        }
        "files" => {
            crate::modelfiles::serve(server.name(), msg, tx);
            return None;
        }
        _ => {}
    }
    let (host, mut msg, op) = (host.clone(), msg.clone(), op.to_owned());
    if op == "git"
        && member
        && let Some(map) = msg.as_object_mut()
    {
        map.shift_remove("repo"); // (a member's git: the repository its folder's, not one named)
    }
    tokio::task::spawn_blocking(move || {
        let op = op.as_str();
        let answered = match op {
            "list_dir" => crate::hostfiles::list_dir(&host, &msg).map(|v| ("dir", v)),
            "git" => crate::hostfiles::git(&host, &msg).map(|v| ("git", v)),
            "signal_names" => {
                crate::hostfiles::signal_names(&host, &msg).map(|v| ("signal_names", v))
            }
            "kube" => crate::hostkube::answer(&host, &msg).map(|v| ("kube", v)),
            "docker" => crate::hostdocker::answer(&host, &msg).map(|v| ("docker", v)),
            _ => crate::hostdb::answer(&host, &msg).map(|v| ("databases", v)),
        };
        // (kube, docker, databases: anything gone wrong said with its type, as Python's `except Exception`; the
        // folder reads: a ValueError's or OSError's as it is)
        let typed_always = matches!(op, "kube" | "docker" | "databases");
        let _ = tx.send(match answered {
            Ok((name, fields)) => reply(&msg, name, fields),
            Err(Failure::Typed(kind, said)) if !typed_always && is_os_or_value(kind) => {
                error(&msg, said)
            }
            Err(Failure::Typed(kind, said)) => error(&msg, format!("{kind}: {said}")),
        });
    });
    None
}

/// Is it a ValueError or an OSError (or one of OSError's own kinds), which the folder reads say as they are?
fn is_os_or_value(kind: &str) -> bool {
    matches!(
        kind,
        "ValueError"
            | "OSError"
            | "FileNotFoundError"
            | "FileExistsError"
            | "PermissionError"
            | "IsADirectoryError"
            | "NotADirectoryError"
            | "ConnectionRefusedError"
            | "ConnectionResetError"
            | "BrokenPipeError"
            | "TimeoutError"
            | "ChildProcessError"
            | "InterruptedError"
            | "UnicodeDecodeError"
    )
}
