//! The host's reads of this machine for a head anywhere (BaudeInternal#604): its folders (list_dir), git, Signal's
//! names, Kubernetes, Docker and databases, a model's files, and agents' MCP relays. Each op is checked
//! first (its access rule, then a member's managed chat or folder), then answered off the runtime's
//! thread (spawn_blocking: kubectl, docker and git take a while).

use std::path::Path;

use baude_wire::{Outgoing, Request, types as wire};

use crate::{
    outbox::Answerer,
    server::{Host, Req, Sender, denied, failed},
    state::{expand, real, tag},
};

/// The requests answered here; the rest go on to sessions.
pub(crate) fn handles(request: &Request) -> bool {
    matches!(
        request,
        Request::ListDir(_)
            | Request::Git(_)
            | Request::SignalNames(_)
            | Request::Kube(_)
            | Request::Docker(_)
            | Request::Databases(_)
            | Request::KubeFollow(_)
            | Request::DockerFollow(_)
            | Request::Files(_)
            | Request::McpRelay(_)
            | Request::VoiceSettings(_)
            | Request::VoiceCall(_)
            | Request::VoiceSpeak(_)
            | Request::EndpointAdd(_)
            | Request::EndpointRemove(_)
            | Request::ModelSetup(_)
            | Request::McpServers(_)
            | Request::McpCall(_)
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


/// The rule a request's checked for.
fn rule(request: &Request) -> Option<&'static str> {
    Some(match request {
        Request::Kube(k) => match k.what.as_ref().map(tag).as_deref() {
            Some("exec") => "shell",
            Some("delete" | "apply") => "kube_write",
            _ => "kube_read",
        },
        Request::KubeFollow(_) => "kube_read",
        Request::Docker(d) => match d.what.as_ref().map(tag).as_deref() {
            Some("exec") => "shell",
            Some("start" | "stop" | "restart" | "remove") => "docker_write",
            _ => "docker_read",
        },
        Request::DockerFollow(_) => "docker_read",
        Request::Databases(_) => "databases",
        Request::Files(_) => "model_files",
        Request::ListDir(_) | Request::Git(_) | Request::SignalNames(_) => "manage_read",
        // (a voice call spends this host's Codex sign-in: its models, used through the mesh)
        Request::VoiceSettings(s) if s.voice.is_some() => "subscriptions_write",
        Request::VoiceSettings(_) => "subscriptions_read",
        Request::VoiceCall(_) | Request::VoiceSpeak(_) => "providers",
        // (shell, not providers: a key may name any of the host's environment variables ($NAME), sent to the URL
        // given as the models are listed, and the URL may be any service the host reaches)
        Request::EndpointAdd(_) | Request::EndpointRemove(_) => "shell",
        // (a server added may be sent a key as an endpoint is, a build runs swift, and a model removed is gone)
        Request::ModelSetup(_) => "shell",
        // (the host's MCP servers are commands run here, and what they reach is its user's: BaudeInternal#577)
        Request::McpServers(_) | Request::McpCall(_) => "shell",
        _ => return None,
    })
}

/// Is path (absolute) in the folder of a chat here conn may manage?
pub(crate) fn managed_folder(server: &crate::server::Server, conn: u64, path: Option<&str>) -> bool {
    let Some(path) = path.filter(|p| !p.is_empty()).map(expand).filter(|p| p.is_absolute()) else {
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

/// A request of this module's, taken: checked, then answered on a blocking thread (or refused at once).
pub(crate) fn handle(
    host: &Host,
    server: &mut crate::server::Server,
    conn: u64,
    request: &Request,
    req: Req,
) -> Option<Outgoing> {
    if let Some(cap) = rule(request)
        && !server.allowed(conn, cap, None)
    {
        return Some(denied(req, cap).into());
    }
    let member = server.connections[&conn].origin.is_some();
    let (session, cwd) = match request {
        Request::Git(g) => (g.session.as_deref(), g.cwd.as_deref()),
        Request::SignalNames(s) => (s.session.as_deref(), s.cwd.as_deref()),
        _ => (None, None),
    };
    if member && matches!(request, Request::Git(_) | Request::SignalNames(_)) {
        if let Some(sid) = session.filter(|s| !s.is_empty())
            && !server.allowed(conn, "manage_read", server.sessions.get(sid))
        {
            return Some(denied(req, "manage_read").into());
        }
        if !managed_folder(server, conn, cwd) {
            return Some(denied(req, "manage_read").into());
        }
    }
    // (a member's list_dir: in the folder of a chat here it may manage, or anywhere if it may start chats here, as
    // its New session's folder is picked by browsing this host (host_folder); not the whole disk to any manage_read)
    if member
        && let Request::ListDir(asked) = request
        && !managed_folder(server, conn, asked.path.as_deref())
        && !server.allowed(conn, "spawn", None)
    {
        return Some(denied(req, "manage_read").into());
    }
    let tx: Sender = server.connections[&conn].tx.clone();
    match request {
        Request::McpRelay(asked) => return Some(crate::mcprelay::relay(server, conn, asked)),
        Request::DockerFollow(asked) => {
            let (host, asked) = (host.clone(), asked.clone());
            tokio::task::spawn_blocking(move || crate::hostdocker::follow(&host, &asked, &tx));
            return None;
        }
        Request::KubeFollow(asked) => {
            let (host, asked) = (host.clone(), asked.clone());
            tokio::task::spawn_blocking(move || crate::hostkube::follow(&host, &asked, &tx));
            return None;
        }
        Request::Files(asked) => {
            crate::modelfiles::serve(server.name(), asked.clone(), tx);
            return None;
        }
        Request::VoiceSettings(asked) => {
            let voice = asked.voice.clone();
            tokio::spawn(async move {
                match crate::voicecall::settings(req.clone(), voice).await {
                    Ok(reply) => { crate::server::send_on(&tx, reply); }
                    Err(e) => { crate::server::send_on(&tx, failed(req, e)); }
                }
            });
            return None;
        }
        Request::VoiceCall(asked) => {
            crate::voicecall::call(asked, &tx);
            return None;
        }
        Request::VoiceSpeak(asked) => {
            return Some(match crate::voicecall::speak(asked, &tx) {
                Ok(_) if asked.opus.is_some() && asked.req.is_none() => return None,
                Ok(spoken) => spoken.into(),
                Err(said) => failed(req, said).into(),
            });
        }
        _ => {}
    }
    answer(host, tx.answerer(), member, request.clone(), req);
    None
}

/// Is a request one of those answered here with nothing the host's lock is over?
pub(crate) fn off_lock(request: &Request) -> bool {
    matches!(
        request,
        Request::ListDir(_)
            | Request::Git(_)
            | Request::SignalNames(_)
            | Request::Kube(_)
            | Request::Docker(_)
            | Request::Databases(_)
            | Request::McpServers(_)
            | Request::McpCall(_)
            | Request::EndpointAdd(_)
            | Request::EndpointRemove(_)
            | Request::ModelSetup(_)
    )
}

/// One of those (off_lock), let: answered from a blocking thread. member: it came from another machine.
pub(crate) fn answer(host: &Host, to: Answerer, member: bool, request: Request, req: Req) {
    let host = host.clone();
    tokio::task::spawn_blocking(move || {
        let answered: Result<Outgoing, Failure> = match request {
            Request::ListDir(asked) => {
                crate::hostfiles::list_dir(&asked).map(|d| wire::Dir { req: asked.req.clone(), ..d }.into())
            }
            Request::Git(mut asked) => {
                if member {
                    asked.repo = None; // (a member's git: the repository its folder's, not one named)
                }
                crate::hostfiles::git(&host, &asked).map(|g| wire::GitReply { req: asked.req.clone(), ..g }.into())
            }
            Request::SignalNames(asked) => crate::hostfiles::signal_names(&host, &asked)
                .map(|s| wire::SignalNamesReply { req: asked.req.clone(), ..s }.into()),
            Request::Kube(asked) => crate::hostkube::answer(&host, &asked)
                .map(|reply| wire::KubeReply { req: Some(asked.req.clone().flatten()), ..reply }.into()),
            Request::Docker(asked) => Ok(wire::DockerReply {
                req: Some(asked.req.clone().flatten()),
                ..crate::hostdocker::answer(&host, &asked)
            }
            .into()),
            Request::Databases(asked) => Ok(wire::DatabasesReply {
                req: Some(asked.req.clone().flatten()),
                ..crate::hostdb::answer(&host, &asked)
            }
            .into()),
            Request::McpServers(asked) => {
                crate::mcpcall::servers().map(|r| wire::McpServersReply { req: asked.req.clone(), ..r }.into())
            }
            Request::McpCall(asked) => {
                crate::mcpcall::call(&asked).map(|r| wire::McpCallReply { req: asked.req.clone(), ..r }.into())
            }
            Request::EndpointAdd(asked) => {
                crate::endpoints::add(&asked).map(|r| wire::EndpointsReply { req: asked.req.clone(), ..r }.into())
            }
            Request::EndpointRemove(asked) => {
                crate::endpoints::remove(&asked).map(|r| wire::EndpointsReply { req: asked.req.clone(), ..r }.into())
            }
            Request::ModelSetup(asked) => {
                crate::modelsetup::answer(&asked).map(|r| wire::ModelSetupReply { req: asked.req.clone(), ..r }.into())
            }
            other => Err(Failure(format!("{} isn't one of these", other.op()))),
        };
        let _ = to.send(answered.unwrap_or_else(|Failure(said)| failed(req, said).into()));
    });
}

#[cfg(test)]
mod voice_access_tests {
    #[test]
    fn changing_an_account_voice_requires_write_access() {
        for (voice, rule) in [(None, "subscriptions_read"), (Some("test"), "subscriptions_write")] {
            let req = super::Request::VoiceSettings(super::wire::VoiceSettings {
                op: super::wire::VoiceSettingsOp::Value, req: None, trace: None, voice: voice.map(str::to_owned),
            });
            assert!(super::handles(&req));
            assert_eq!(super::rule(&req), Some(rule));
        }
    }
}
