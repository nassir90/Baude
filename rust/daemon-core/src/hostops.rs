//! The host's reads of this machine for a head anywhere (BaudeInternal#604): its folders (list_dir), git, Signal's
//! names, Kubernetes, Docker and databases, a model's files, and agents' MCP relays. Each op is checked
//! first (its access rule, then a member's managed chat or folder), then answered off the runtime's
//! thread (spawn_blocking: kubectl, docker and git take a while).

use baude_wire::{Outgoing, Request, types as wire};

use crate::access::Level;
use crate::{
    outbox::Answerer,
    server::{Host, Req, Sender, denied, failed},
    state::{expand, real},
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

/// Is a path a request names one conn isn't given files of: a folder with this host's keys in it, for anybody below Host
/// Write (who could become somebody else with them)?
pub(crate) fn kept_from(server: &crate::server::Server, conn: u64, path: Option<&str>) -> bool {
    !server.allowed(conn, Level::HostWrite, None)
        && path.filter(|p| !p.is_empty()).is_some_and(|p| crate::policy::secret(&server.dir, &real(&expand(p))))
}

/// A request of this module's, taken: checked, then answered on a blocking thread (or refused at once).
pub(crate) fn handle(
    host: &Host,
    server: &mut crate::server::Server,
    conn: u64,
    request: &Request,
    req: Req,
) -> Option<Outgoing> {
    // (what a request needs is checked before it comes here: needs.rs)
    let paths = match request {
        Request::Git(g) => vec![g.cwd.as_deref(), g.repo.as_deref()],
        Request::SignalNames(s) => vec![s.cwd.as_deref()],
        Request::ListDir(d) => vec![d.path.as_deref()],
        _ => vec![],
    };
    if paths.into_iter().any(|p| kept_from(server, conn, p)) {
        return Some(denied(server, req, Level::HostWrite).into());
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
    answer(host, tx.answerer(), request.clone(), req);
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

/// One of those (off_lock), let: answered from a blocking thread.
pub(crate) fn answer(host: &Host, to: Answerer, request: Request, req: Req) {
    let host = host.clone();
    tokio::task::spawn_blocking(move || {
        let answered: Result<Outgoing, Failure> = match request {
            Request::ListDir(asked) => {
                crate::hostfiles::list_dir(&asked).map(|d| wire::Dir { req: asked.req.clone(), ..d }.into())
            }
            Request::Git(asked) => {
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
