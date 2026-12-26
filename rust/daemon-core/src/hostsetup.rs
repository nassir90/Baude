//! The host's own ops of BaudeInternal#603's modules (accounts, providers, models, telemetry, themes, deps,
//! updates, trust_folder), routed from server.rs's dispatch. Each op is checked against its access rule first,
//! then answered at once or on a blocking task of its own
//! (a CLI run, the network, a scan), its reply sent on the connection when it's ready.

use baude_wire::types as wire;
use serde::Deserialize;
use serde_json::Value;

use baude_wire::{Outgoing, Request};

use crate::{given, outbox::Answerer, server::{Host, Req, Sender, Server, denied, failed}, transcriptline::Line};

/// The access rule a request's checked for.
fn rule(request: &Request) -> Option<&'static str> {
    Some(match request {
        Request::TrustFolder(_) => "shell",
        Request::Catalogue(_) => "manage_read",
        Request::Infer(_) => "providers",
        Request::Files(_) => "model_files",
        Request::Agent(_) => "spawn",
        Request::Accounts(a) if matches!(a.what, wire::AccountsWhat::List | wire::AccountsWhat::Usage) => {
            "subscriptions_read"
        }
        Request::Accounts(_) | Request::Login(_) | Request::LoginCode(_) => "subscriptions_write",
        Request::TelemetryRead(_) => "access_read",
        Request::TelemetrySet(_) | Request::ThemeSave(_) | Request::ThemeRemove(_) | Request::UpdateNow(_) => {
            "access_write"
        }
        _ => return None,
    })
}

/// Whether a request is one of these modules'.
fn takes(request: &Request) -> bool {
    matches!(
        request,
        Request::Themes(_)
            | Request::ThemeFile(_)
            | Request::ThemeSave(_)
            | Request::ThemeRemove(_)
            | Request::Deps(_)
            | Request::Accounts(_)
            | Request::Login(_)
            | Request::LoginCode(_)
            | Request::TrustFolder(_)
            | Request::Telemetry(_)
            | Request::Catalogue(_)
            | Request::TelemetrySet(_)
            | Request::TelemetryRead(_)
            | Request::Agent(_)
            | Request::Infer(_)
            | Request::UpdateNow(_)
    )
}

/// A request answered if it's one of these modules': Some(the reply to send now, if any), None if it isn't one.
/// (msg: the request as it came, for an agent run's program, which takes it as it is: agentproxy.rs)
pub(crate) fn handle(
    host: &Host,
    server: &mut Server,
    conn: u64,
    request: &Request,
    msg: &Value,
) -> Option<Option<Outgoing>> {
    let op = request.op();
    // (a head's answer, or close, for one of its chats' app tools, by its relay's number: apptools.rs)
    let relay = match request {
        Request::Mcp(wire::Mcp { conn, .. }) | Request::McpClose(wire::McpClose { conn, .. }) => conn.as_ref(),
        _ => None,
    };
    let relay = relay.and_then(|n| n.as_number().as_u64());
    if relay.is_some() && crate::apptools::owns(server, conn, relay) {
        crate::apptools::take(server, conn, msg);
        return Some(None);
    }
    // (an agent run here for this connection's caller: what it says to its program)
    if matches!(op, "in" | "close" | "kill" | "mcp" | "mcp_close")
        && crate::agentproxy::runs_on(server, conn)
    {
        crate::agentproxy::take(server, conn, msg);
        return Some(None);
    }
    // (a relay of an agent run's program: its line carried to the run's caller; or of a chat's app tools, to its head)
    if let Request::McpLine(line) = request
        && (crate::agentproxy::relay_line(server, conn, line).is_some()
            || crate::apptools::relay_line(server, conn, line).is_some())
    {
        return Some(None);
    }
    if !takes(request) {
        return None;
    }
    let req = Some(request.req().cloned());
    if let Some(cap) = rule(request).filter(|cap| !server.allowed(conn, cap, None)) {
        return Some(Some(denied(req, cap).into()));
    }
    let tx: Sender = server.connections[&conn].tx.clone();
    Some(match request {
        Request::Deps(_) => {
            deps(tx.answerer(), req);
            None
        }
        Request::TrustFolder(asked) => Some(crate::claudetrust::handle(server, asked)),
        Request::Accounts(a) => crate::accounts::accounts(host, server, conn, a),
        Request::Login(asked) => crate::accounts::login(host, server, conn, asked),
        Request::LoginCode(asked) => crate::accounts::login_code(server, conn, asked),
        Request::Themes(_) | Request::ThemeFile(_) | Request::ThemeSave(_) | Request::ThemeRemove(_) => {
            crate::themes::answer(tx.answerer(), request.clone());
            None
        }
        Request::Catalogue(asked) => {
            // (a member's: in the folder of a chat it reads; on a blocking task of its own, as it waits to be made)
            if server.connections[&conn].origin.is_some()
                && !crate::hostops::managed_folder(server, conn, asked.cwd.as_deref())
            {
                return Some(Some(denied(req, "manage_read").into()));
            }
            let cwds = server.sessions.values().map(|s| s.meta.cwd.clone()).collect();
            let (kube, dbs) = (
                server.allowed(conn, "kube_read", None),
                server.allowed(conn, "databases", None),
            );
            catalogue(tx.answerer(), asked.clone(), cwds, (kube, dbs));
            None
        }
        Request::UpdateNow(_) => {
            // (☰ → Mesh's Update: on a thread of its own, as it fetches and builds)
            crate::selfupdate::update(host, server, conn, tx, req);
            None
        }
        Request::Agent(asked) => {
            let socket = server.setup.socket.clone();
            Some(crate::agentproxy::start(host, server, conn, &socket, asked))
        }
        Request::Infer(asked) => {
            crate::infer::infer(tx, server.name().to_owned(), asked.clone());
            None
        }
        Request::Telemetry(told) => {
            // (a head's telemetry kept off the lock (written to its files); the heads told again if that changed what
            // Info says of it)
            let (telemetry, told, host) = (telemetry(server), told.clone(), host.clone());
            tokio::task::spawn_blocking(move || {
                let said: Outgoing = match telemetry.keep(&told) {
                    Ok(changed) => {
                        if changed {
                            host.fixed.info_dirty.set();
                        }
                        wire::TelemetryKept { req: Some(told.req.clone().flatten()), ..Default::default() }.into()
                    }
                    Err(e) => failed(req, crate::state::os_text(&e, None)).into(),
                };
                crate::server::send_on(&tx, said);
            });
            None
        }
        Request::TelemetrySet(set) => {
            // (any head's, from anywhere in the mesh: on a blocking task of its own)
            let (telemetry, set) = (telemetry(server), set.clone());
            later(tx.answerer(), req, move || {
                let state = telemetry.set(&set).map_err(|e| crate::state::os_text(&e, None))?;
                Ok(wire::TelemetrySetReply { req: Some(set.req.clone().flatten()), state, ..Default::default() }.into())
            });
            None
        }
        Request::TelemetryRead(read) => {
            let (telemetry, read) = (telemetry(server), read.clone());
            let host_id = server.id().to_owned();
            let chats = local_chats(server);
            // (the agents' transcripts of its chats outside the host's folder, found off the lock: diskuse)
            let (dir, transcripts) = (
                server.dir.clone(),
                server.sessions.values().filter(|s| !s.keeps_transcript()).map(|s| s.transcript_finder(&server.dir)).collect(),
            );
            later(tx.answerer(), req, move || {
                let reply = telemetry.read(&read, &host_id, || crate::providers::local_models(&chats));
                let disk = crate::diskuse::latest(dir, transcripts);
                Ok(wire::TelemetryReadReply { req: Some(read.req.clone().flatten()), disk: Some(disk), ..reply }.into())
            });
            None
        }
        _ => None,
    })
}

/// deps' answer: made on a blocking task of its own, as Ollama's asked and gh run.
pub(crate) fn deps(to: Answerer, req: Req) {
    later(to, req.clone(), move || {
        Ok(wire::DepsReply { req, deps: Some(crate::deps::report()), ..Default::default() }.into())
    });
}

/// catalogue's answer, for a host whose chats are in the folders cwds; kube and dbs: whether who asks may see its
/// clusters and databases. (Each folder's resolved on disk here, never under the host's lock: a path's every part
/// looked up, for every chat, held it up to 86 ms: BaudeInternal#618)
pub(crate) fn catalogue(to: Answerer, asked: wire::Catalogue, cwds: Vec<String>, (kube, dbs): (bool, bool)) {
    let req = Some(asked.req.clone().flatten());
    later(to, req.clone(), move || {
        let folders: Vec<std::path::PathBuf> =
            cwds.iter().filter(|c| !c.is_empty()).map(|c| crate::state::real(std::path::Path::new(c))).collect();
        let mut got = crate::catalogue::answer(asked.cwd.as_deref(), asked.wait == Some(true), &folders, kube, dbs);
        got.req = req;
        Ok(got.into())
    });
}

/// answer() sent to who asked from a blocking task of its own (Err: what went wrong, as the error to the request req).
pub(crate) fn later(to: Answerer, req: Req, answer: impl FnOnce() -> Result<Outgoing, String> + Send + 'static) {
    tokio::task::spawn_blocking(move || {
        let _ = to.send(answer().unwrap_or_else(|e| failed(req, e).into()));
    });
}

/// BaudeInternal#603's modules' state on the server.
#[derive(Default)]
pub(crate) struct Setup {
    pub claude_lookup: std::sync::Arc<tokio::sync::Notify>,
    /// The host's telemetry (telemetry.rs), made as it starts.
    pub telemetry: Option<std::sync::Arc<crate::telemetry::Telemetry>>,
    /// Sign-ins running on a connection: (kind, its connection) -> the program.
    pub running: std::collections::BTreeMap<(&'static str, u64), crate::accounts::Running>,
    /// Chats whose claude session's been remembered on their account (once each).
    pub remembered: std::collections::BTreeSet<String>,
    /// When the usage limit that last refused a chat's turn resets, by session.
    pub limit_resets: std::collections::BTreeMap<String, f64>,
    /// What's held for chats whose transcript the host keeps (hostkept.rs).
    pub kept: std::collections::BTreeMap<String, crate::hostkept::Kept>,
    /// Each chat's sign-ins, by session.
    pub chat_logins: std::collections::BTreeMap<String, crate::accounts::ChatLogins>,
    /// Agents run here for chats on other hosts (agentproxy.rs).
    pub agents: crate::agentproxy::Runs,
    /// Chats' tools that are a head's own (apptools.rs: start's app_tools, Meta's).
    pub apps: crate::apptools::Apps,
    /// Who's asked for the restart kept ("head", "update"), and the commit an update's onto (selfupdate.rs).
    pub restart_owners: std::collections::BTreeSet<&'static str>,
    pub restart_to: Option<String>,
    /// Since when the updater's own restart has waited (selfupdate::overdue).
    pub update_since: Option<std::time::Instant>,
    /// info's update: what its updater waits to restart onto ({to, waiting}), or None.
    pub update: Option<baude_wire::types::Update>,
    /// The host's socket (what an agent's MCP relays connect to).
    pub socket: std::path::PathBuf,
    /// This machine's providers that run models, as last looked at (the mesh's local).
    pub providers: Vec<wire::Provider>,
}

/// A connection gone: what it ran here with it.
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    crate::accounts::connection_gone(server, conn);
    crate::agentproxy::connection_gone(server, conn);
    crate::apptools::connection_gone(server, conn);
}

/// The host's telemetry, made the first time it's asked.
pub(crate) fn telemetry(server: &mut Server) -> std::sync::Arc<crate::telemetry::Telemetry> {
    if server.setup.telemetry.is_none() {
        let t = crate::telemetry::Telemetry::new(&server.dir, server.commit.as_deref());
        crate::ownwatch::attach(&t);
        server.setup.telemetry = Some(t);
    }
    server.setup.telemetry.clone().unwrap()
}

/// These modules started with the host: telemetry's sampling.
pub(crate) fn start(host: &Host, socket: &std::path::Path) {
    let (telemetry, dir) = {
        let mut server = host.lock().unwrap();
        crate::uiindex::set_checkout(&server.checkout.clone());
        server.setup.socket = socket.to_owned();
        (telemetry(&mut server), server.dir.clone())
    };
    telemetry.start(host);
    // (its own panics, ops, lock times and profile: crate::ownwatch's; a last run that didn't shut down, a crash)
    crate::ownwatch::started(&telemetry, &dir);
    crate::ownwatch::profile(&telemetry);
    // (this machine's providers: looked at now, and again whenever what's found changes)
    // (from the look's own thread, which isn't one of the runtime's)
    let (weak, runtime) = (std::sync::Arc::downgrade(host), tokio::runtime::Handle::current());
    crate::providers::on_change(move || {
        if let Some(host) = weak.upgrade() {
            let _inside = runtime.enter();
            refresh_providers(&host);
        }
    });
    refresh_providers(host);
    crate::claude_models::start(host);
    crate::codex::start(host);
    crate::waits::start(host);
    crate::antigravity::start(host);
    crate::hostresume::watch(host);
}

/// The host's health looked at: usage alerts worked out again with it.
pub(crate) fn health_looked(server: &mut Server) {
    crate::usagealerts::look(server);
}

/// This machine's providers looked at again, off the host's lock: the mesh told, and heads, if they've changed.
fn refresh_providers(host: &Host) {
    let weak = std::sync::Arc::downgrade(host);
    tokio::task::spawn_blocking(move || {
        let found = crate::providers::local_providers();
        let Some(host) = weak.upgrade() else { return };
        let mut server = host.lock().unwrap();
        let published = |ps: &[wire::Provider]| ps.iter().map(published).collect::<Vec<_>>();
        if published(&found) != published(&server.setup.providers) {
            server.setup.providers = found;
            server.info_dirty.set();
            let providers = providers_published(&server);
            server.mesh.state().say(|own| own.providers = providers);
        } else {
            server.setup.providers = found;
        }
    });
}

/// A provider as the mesh is told of it: what it is and its models, no address or key.
pub(crate) fn published(p: &wire::Provider) -> wire::Provider {
    let cut = |s: &str, n: usize| -> String { s.chars().take(n).collect() };
    let models: Vec<wire::ProviderModel> = p
        .models
        .iter()
        .flatten()
        .take(200)
        .map(|m| {
            let display = m
                .display_name
                .as_deref()
                .filter(|s| !s.is_empty())
                .unwrap_or(&m.value);
            wire::ProviderModel {
                value: cut(&m.value, 200),
                display_name: Some(cut(display, 200)),
                id: m.id.as_deref().map(|id| cut(id, 200)),
                tools: m.tools,
                thinking: m.thinking,
                window: m.window.clone(),
                version: m.version.as_deref().map(|v| cut(v, 32)),
                digest: m.digest.as_deref().map(|d| cut(d, 80)),
                input: m.input.as_ref().map(|inp| {
                    inp.iter()
                        .take(8)
                        .map(|x| cut(x, 32))
                        .collect()
                }),
            }
        })
        .collect();
    let kind = p
        .kind
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or("openai");
    let name = p
        .name
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(&p.id);
    let http = p
        .base_url
        .as_ref()
        .and_then(|u| u.as_deref())
        .is_some_and(|s| !s.is_empty());
    wire::Provider {
        id: p.id.clone(),
        kind: Some(cut(kind, 32)),
        name: Some(cut(name, 64)),
        http: Some(http),
        models: Some(models),
        base_url: None,
    }
}

/// This machine's providers for its info: as published, with their base_url.
pub(crate) fn providers_here(server: &Server) -> Vec<wire::Provider> {
    server
        .setup
        .providers
        .iter()
        .map(|p| wire::Provider {
            base_url: p.base_url.clone(),
            ..published(p)
        })
        .collect()
}

/// This machine's providers as the mesh is told of them.
pub(crate) fn providers_published(server: &Server) -> Vec<wire::Provider> {
    server.setup.providers.iter().map(published).collect()
}

/// These modules stopped with the host: telemetry's errors and counts written.
pub(crate) fn stop(host: &Host) {
    let (telemetry, dir) = {
        let mut server = host.lock().unwrap();
        crate::agentproxy::end_all(&mut server);
        (server.setup.telemetry.clone(), server.dir.clone())
    };
    crate::ownwatch::stop_profiling();
    if let Some(t) = telemetry {
        t.stop();
    }
    crate::ownwatch::stopped(&dir);
}

/// Info's telemetry and front: its state, and the chats in front on this machine.
pub(crate) fn info(server: &Server) -> (wire::TelemetryState, Vec<wire::TelemetryFront>) {
    match &server.setup.telemetry {
        Some(t) => (t.state(), t.front()),
        None => {
            let t = crate::telemetry::Telemetry::new(&server.dir, server.commit.as_deref());
            (t.state(), t.front())
        }
    }
}

/// A turn of a session of this host's ended (its result, msg): its tokens kept (telemetry's turn_ended).
pub(crate) fn turn_ended(
    server: &mut Server,
    session: &mut crate::state::Session,
    said: &crate::agentmsg::Said,
    result: &crate::telemetry::TurnResult,
) {
    if let Some(t) = &server.setup.telemetry {
        t.turn(
            server.id(),
            session.session_id(),
            result,
            session.meta.model.as_deref(),
            session.meta.effort.as_deref(),
            None,
        );
    }
    // (its agent's own waits over with its turn: let go of, but those followed or to be sent: waits::drop_waits)
    let sid = session.session_id().to_owned();
    if crate::waits::drop_waits(&sid, &mut session.meta.waits_on) {
        let _ = session.save(&server.dir);
    }
    // (a usage limit stopped it: resumed as it resets, if it's to be; the reset its agent said, this turn's only)
    let reset = server.setup.limit_resets.remove(session.session_id());
    crate::hostresume::turn_over(server, session, reset, said);
}

/// Its sessions running on a local model (MLX's, Ollama's), for telemetry's local_models: [{session, title, model,
/// tokens, pid}].
fn local_chats(server: &Server) -> Vec<crate::localmodels::LocalChat> {
    server
        .sessions
        .values()
        .filter_map(|s| {
            let model = s.meta.model.as_deref()?;
            let proc = s.process.as_ref()?;
            if !(model.starts_with("mlx-") || model.starts_with("ollama/")) {
                return None;
            }
            let used = s.meta.context_usage.as_ref().and_then(|c| c.total_tokens.clone().flatten());
            Some(crate::localmodels::LocalChat {
                session: s.session_id().to_owned(),
                title: s.name(),
                model: model.to_owned(),
                tokens: used.and_then(|u| u.as_i64()),
                pid: proc.os_pid(),
            })
        })
        .collect()
}


/// A connection's latest requests: each one's req, op and trace, the latest 64; and what its
/// hello said it is, for one with no trace of its own.
#[derive(Default)]
pub(crate) struct Asked {
    asked: std::collections::VecDeque<AskedReq>,
    hello: HelloSaid,
}

/// A request as Asked keeps it: its number, its op, and its trace if it sent one.
#[derive(Default, Deserialize)]
#[serde(default)]
struct AskedReq {
    #[serde(deserialize_with = "given::whole")]
    req: Option<i64>,
    #[serde(deserialize_with = "given::string")]
    op: Option<String>,
    #[serde(deserialize_with = "given::object")]
    trace: Option<wire::Trace>,
}

/// What a connection's hello said it is.
#[derive(Default, Deserialize)]
#[serde(default)]
struct HelloSaid {
    #[serde(rename = "client", deserialize_with = "given::string")]
    app: Option<String>,
    #[serde(deserialize_with = "given::string")]
    commit: Option<String>,
    #[serde(deserialize_with = "given::only_true")]
    here: bool,
}

/// An error as it's answered, as far as it's noted here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct ErrorSaid {
    #[serde(deserialize_with = "given::string")]
    op: Option<String>,
    #[serde(deserialize_with = "given::whole")]
    req: Option<i64>,
    #[serde(deserialize_with = "given::text")]
    error: Option<String>,
    #[serde(deserialize_with = "given::text")]
    code: Option<String>,
    #[serde(deserialize_with = "given::text")]
    denied: Option<String>,
}

impl Asked {
    /// A request come: its op and trace kept by its req.
    // (a line as the head sent it, any JSON: read here before it's decoded)
    pub(crate) fn asking(&mut self, msg: &Value) {
        let said: AskedReq = given::read_as(msg).unwrap_or_default();
        if said.op.as_deref() == Some("hello") {
            self.hello = given::read_as(msg).unwrap_or_default();
        }
        self.asked.retain(|a| a.req != said.req);
        self.asked.push_back(said);
        if self.asked.len() > 64 {
            self.asked.pop_front();
        }
    }
}

/// An error answered on a connection, kept as the host's own (telemetry's errors) with the op it answered and its
/// request's trace (who sent it: its trace's from, else the connection's own).
// (msg: the line as it's written to the head, the wire's: its error's fields read)
pub(crate) fn errored(host: &Host, conn: u64, asked: &Asked, msg: &Value) {
    let Some(said) = given::read_as::<ErrorSaid>(msg).ok().filter(|m| m.op.as_deref() == Some("error")) else {
        return;
    };
    let (telemetry, origin, host_id) = {
        let server = host.lock().unwrap();
        let Some(t) = server.setup.telemetry.clone() else {
            return;
        };
        let origin = server
            .connections
            .get(&conn)
            .and_then(|c| c.origin.as_ref())
            .map(|o| o.member.clone());
        (t, origin, server.id().to_owned())
    };
    // (the request's trace as it sent it, if it's one)
    let (op, trace) = match asked.asked.iter().find(|a| a.req == said.req) {
        Some(AskedReq { op, trace: Some(trace), .. }) => (op.clone(), Some(trace.clone())),
        Some(AskedReq { op, .. }) => (op.clone(), Some(untraced(asked, origin, &host_id))),
        None => (None, Some(untraced(asked, origin, &host_id))),
    };
    // (its code, or what it denied)
    let code = said.code.or(said.denied);
    let type_ = op.clone().filter(|o| !o.is_empty()).unwrap_or_else(|| "?".to_owned());
    let raw = said.error.unwrap_or_default();
    let message = errorbook_plain(&raw);
    let key = code.clone().unwrap_or_else(|| errorbook_shape(&raw));
    let mut err = crate::telemetry::own_error(
        wire::TelemetryErrorKind::Wire,
        &type_.chars().take(300).collect::<String>(),
        if message.is_empty() { type_.clone() } else { message },
        format!("wire:{type_}:{key}"),
    );
    err.wire_op = Some(op);
    err.code = Some(code.map(wire::TelemetryErrorCode::String));
    err.trace = Some(trace);
    telemetry.note(err);
}

/// Who sent a request that had no trace of its own: the connection's hello's app and commit, from its member (or this
/// host, if it's here). Its ids aren't any: only who it's from is kept of it.
fn untraced(asked: &Asked, origin: Option<String>, host_id: &str) -> wire::Trace {
    let hello = &asked.hello;
    let app = hello.app.as_deref().filter(|a| !a.is_empty()).unwrap_or("?");
    let here = origin.or_else(|| hello.here.then(|| host_id.to_owned()));
    wire::Trace {
        from: Some(wire::TraceFrom {
            app: app.to_owned(),
            host: Some(here),
            pid: Some(None),
            commit: Some(hello.commit.clone()),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// Text's first line, as an error's message says it.
fn errorbook_plain(text: &str) -> String {
    let text = str::trim(text);
    crate::text::splitlines(text)
        .first()
        .map(|l| l.chars().take(300).collect())
        .unwrap_or_default()
}

/// The first line with numbers, addresses and ids each a #.
fn errorbook_shape(text: &str) -> String {
    static NUMBERS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = NUMBERS.get_or_init(|| {
        regex::Regex::new(r"0x[0-9a-fA-F]+|[0-9a-fA-F]{8}-[0-9a-fA-F-]{27}|\d+").unwrap()
    });
    re.replace_all(&errorbook_plain(text), "#")
        .chars()
        .take(120)
        .collect()
}

/// A chat's agent on a program that isn't claude: Codex's App Server (codex.rs), said to the session as claude's stream-json. Why it can't start, said.
pub(crate) fn spawn_adapter(
    server: &mut Server,
    session: &mut crate::state::Session,
) -> Result<crate::agent::Agent, String> {
    let model = session.meta.model.as_deref().filter(|s| !s.is_empty())
        .unwrap_or_default()
        .to_owned();
    let tools = crate::agenttools::agent_tools(server, session);
    match crate::sessions::program(session.meta.model.as_deref()) {
        "codex" => {
            let profile = crate::accounts::profile(&session.meta);
            let catalog = crate::codex::catalog(Some(&profile));
            let ephemeral = session.meta.ephemeral;
            let cli_id = session.meta.cli_id.as_deref().filter(|s| !s.is_empty()).map(str::to_owned);
            let start = crate::codex::Start {
                fast: session.meta.fast,
                cwd: Some(session.meta.cwd.as_str()).unwrap_or(".").to_owned(),
                effort: crate::codex::effort_of(
                    &catalog,
                    &model,
                    session.meta.effort.as_deref().filter(|s| !s.is_empty()).map(str::to_owned),
                ),
                model,
                resume: cli_id.clone().filter(|_| !ephemeral),
                ephemeral,
                reads: !session.meta.app_tools.is_empty(),
                catalog,
                mode: crate::codex::mode(session.meta.mode.as_deref()).to_owned(),
                recover_empty: cli_id.is_some() && codex_empty_thread(server, session),
                profile,
                // (the host's MCP servers, as claude's; what it tells a chat as it starts: not given claude yet either)
                servers: tools.as_ref().and_then(|t| {
                    crate::codex::servers(
                        &t.servers,
                        session.meta.mode.as_deref().unwrap_or("default"),
                        &crate::agenttools::ASKED,
                    )
                }),
                instructions: {
                    let bot = crate::bot::told(server, session).0;
                    match (bot, session.meta.options.system.as_ref()) {
                        (Some(bot), Some(system)) => Some(format!("{bot}\n\n{system}")),
                        (None, Some(system)) => Some(system.clone()),
                        (bot, None) => bot,
                    }
                },
                // (a Bot's memory's folder its to edit, as the chat's own is, without asking)
                writable: if session.meta.bot.is_some() {
                    vec![
                        crate::state::bot_dir(&server.dir, &session.meta)
                            .join("docs")
                            .display()
                            .to_string(),
                    ]
                } else {
                    vec![]
                },
            };
            let (mut command, wire) = crate::codex::spawn(start, &session.environment)?;
            // (its tools as commands in its shell: shellmcp)
            command.envs(tools.as_ref().map(|t| t.shell_env(&session.environment)).unwrap_or_default());
            crate::agent::Agent::run(
                command,
                Box::new(wire),
                session.session_id().to_owned(),
                server.agents.clone(),
            )
            .map_err(|e| crate::state::os_text(&e, None))
        }
        "antigravity" => {
            let start = crate::antigravity::Start {
                cwd: Some(session.meta.cwd.as_str()).unwrap_or(".").to_owned(),
                model,
                resume: session.meta.cli_id.as_deref().filter(|s| !s.is_empty()).map(str::to_owned),
                mode: crate::antigravity::mode(session.meta.mode.as_deref()).to_owned(),
                instructions: crate::bot::told(server, session).0,
                profile: crate::accounts::profile(&session.meta),
                home: None,
                servers: tools
                    .as_ref()
                    .map(|t| crate::antigravity::mcp_servers(&t.servers))
                    .unwrap_or_default(),
                allowed_tools: tools.as_ref().map(|t| t.rules.clone()).unwrap_or_default(),
            };
            let (mut command, wire) = crate::antigravity::spawn(start, &session.environment)?;
            command.envs(tools.as_ref().map(|t| t.shell_env(&session.environment)).unwrap_or_default());
            crate::agent::Agent::run(
                command,
                Box::new(wire),
                session.session_id().to_owned(),
                server.agents.clone(),
            )
            .map_err(|e| crate::state::os_text(&e, None))
        }
        _ => Err("this model's provider adapter is unavailable".into()),
    }
}

/// Whether a chat's Codex thread id was kept by an older Baude before Codex had a rollout for it.
fn codex_empty_thread(server: &Server, session: &crate::state::Session) -> bool {
    if session.meta.codex_started
        || session.meta.context_usage.is_some()
    {
        return false;
    }
    let Some(path) = session.transcript(&server.dir) else {
        return true;
    };
    no_answer_in(&path)
}

/// Whether a transcript has nothing its agent said (one that can't be read, or has a line that can't: no).
fn no_answer_in(path: &std::path::Path) -> bool {
    let Ok(mut lines) = crate::filelines::FileLines::open(path, 0) else {
        return false;
    };
    while let Some(line) = lines.next() {
        if line.trim_ascii().is_empty() {
            continue;
        }
        if Line::of(line).is_none_or(|l| l.is("assistant")) {
            return false;
        }
    }
    true
}

#[cfg(test)]
mod asked_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_transcript_with_no_answer_is_known() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jsonl");
        let of = |text: &str| {
            std::fs::write(&path, text).unwrap();
            no_answer_in(&path)
        };
        assert!(of("") && of("{\"type\":\"user\"}\n\n") && of("{\"type\":\"user\"}"));
        assert!(!of("{\"type\":\"user\"}\n{\"type\":\"assistant\"}\n") && !of("{\"type\":\"user\"}\n{\"ty"));
        assert!(!no_answer_in(&dir.path().join("none")));
    }

    #[test]
    fn a_connections_requests_and_hello_are_kept_typed() {
        let mut asked = Asked::default();
        asked.asking(&json!({"op": "hello", "req": 1, "client": "baude", "commit": "abc", "here": true}));
        asked.asking(&json!({"op": "attach", "req": 2, "trace": {"from": {"app": "record"}}}));
        asked.asking(&json!({"op": "attach", "req": 2}));
        asked.asking(&json!({"op": "subscribe", "req": "odd"}));
        assert_eq!(asked.asked.len(), 3, "the same req's kept once, its latest");
        let two = asked.asked.iter().find(|a| a.req == Some(2)).unwrap();
        assert_eq!((two.op.as_deref(), two.trace.is_none()), (Some("attach"), true));
        // (a request with no trace of its own: who sent it, from its connection's hello)
        let from = untraced(&asked, None, "me").from.unwrap();
        assert_eq!((from.app.as_str(), from.host, from.commit), ("baude", Some(Some("me".to_owned())), Some(Some("abc".to_owned()))));
        let from = untraced(&asked, Some("member".into()), "me").from.unwrap();
        assert_eq!(from.host, Some(Some("member".to_owned())));
    }
}
