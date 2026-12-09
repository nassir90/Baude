//! The host's reads of this machine for a head anywhere (BaudeInternal#604): its folders (list_dir), git, Signal's
//! names, Kubernetes, Docker and databases, a model's files, and agents' MCP relays. Each op is checked as Python's
//! serverrun checks it (access.OPS' rule, then a member's managed chat or folder), then answered off the runtime's
//! thread (spawn_blocking: kubectl, docker and git take a while), as Python answers each on a thread of its own.

use std::path::Path;

use serde_json::Value;

use crate::{
    server::{Host, Sender, deny, error},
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

/// What went wrong in a host op.
#[derive(Debug)]
pub(crate) struct Failure(pub String);

impl Failure {
    pub fn value(text: impl Into<String>) -> Self {
        Failure(text.into())
    }
}

impl From<std::io::Error> for Failure {
    fn from(error: std::io::Error) -> Self {
        Failure(crate::state::os_text(&error, None))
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
        Some(s.meta.cwd.as_str()).filter(|c| !c.is_empty()).is_some_and(|cwd| {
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
                .or_else(|| {
                    let request = baude_wire::Request::decode(msg).ok()?;
                    crate::sessions::handle(server, conn, &request, msg)
                });
        }
        "kube_follow" | "docker_follow" => {
            let (host, msg, kube) = (host.clone(), msg.clone(), op == "kube_follow");
            let _ = kube;
            match baude_wire::Request::decode(&msg) {
                Ok(baude_wire::Request::DockerFollow(asked)) => {
                    tokio::task::spawn_blocking(move || crate::hostdocker::follow(&host, &asked, &tx));
                }
                Ok(baude_wire::Request::KubeFollow(asked)) => {
                    tokio::task::spawn_blocking(move || crate::hostkube::follow(&host, &asked, &tx));
                }
                Ok(_) => return Some(error(&msg, format!("{op} isn't a follow"))),
                Err(not) => return Some(error(&msg, not.to_string())),
            }
            return None;
        }
        "files" => {
            match baude_wire::Request::decode(msg) {
                Ok(baude_wire::Request::Files(asked)) => crate::modelfiles::serve(server.name(), asked, tx),
                Ok(_) => return Some(error(msg, "files isn't a files request")),
                Err(not) => return Some(error(msg, not.to_string())),
            }
            return None;
        }
        _ => {}
    }
    let (host, msg, op) = (host.clone(), msg.clone(), op.to_owned());
    tokio::task::spawn_blocking(move || {
        use baude_wire::{Request, types as wire};
        use crate::state::encode;
        let op = op.as_str();
        let answered = match (op, Request::decode(&msg)) {
            ("list_dir", Ok(Request::ListDir(asked))) => {
                crate::hostfiles::list_dir(&asked).map(|d| encode(wire::Dir { req: asked.req.clone(), ..d }))
            }
            ("git", Ok(Request::Git(mut asked))) => {
                if member {
                    asked.repo = None; // (a member's git: the repository its folder's, not one named)
                }
                crate::hostfiles::git(&host, &asked).map(|g| encode(wire::GitReply { req: asked.req.clone(), ..g }))
            }
            ("signal_names", Ok(Request::SignalNames(asked))) => crate::hostfiles::signal_names(&host, &asked)
                .map(|s| encode(wire::SignalNamesReply { req: asked.req.clone(), ..s })),
            ("list_dir" | "git" | "signal_names", Err(not)) => Err(Failure(not.to_string())),
            ("kube", Ok(Request::Kube(asked))) => crate::hostkube::answer(&host, &asked)
                .map(|reply| encode(wire::KubeReply { req: Some(asked.req.clone().flatten()), ..reply })),
            ("kube", Err(not)) => Err(Failure(not.to_string())),
            ("docker", Ok(Request::Docker(asked))) => Ok(encode(wire::DockerReply {
                req: Some(asked.req.clone().flatten()),
                ..crate::hostdocker::answer(&host, &asked)
            })),
            ("docker", Err(not)) => Err(Failure(not.to_string())),
            (_, Ok(Request::Databases(asked))) => Ok(encode(wire::DatabasesReply {
                req: Some(asked.req.clone().flatten()),
                ..crate::hostdb::answer(&host, &asked)
            })),
            (_, Ok(_)) => Err(Failure(format!("{op} isn't one of these"))),
            (_, Err(not)) => Err(Failure(not.to_string())),
        };
        let _ = tx.send(match answered {
            Ok(answer) => answer,
            Err(Failure(said)) => error(&msg, said),
        });
    });
    None
}
