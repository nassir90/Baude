//! The host's own ops of BaudeInternal#603's modules (accounts, providers, models, telemetry, themes, deps,
//! updates, trust_folder), routed from server.rs's dispatch. Each op is checked against its access rule first, as
//! Python's access.OPS has it, then answered at once or on a blocking task of its own (where Python's handler takes a
//! thread: a CLI run, the network, a scan), its reply sent on the connection when it's ready.

use baude_wire::types as wire;
use serde_json::Value;

use crate::{
    server::{Host, Sender, Server, deny, req_of},
    state::encode,
};

/// The access rule op is checked for, as Python's access.OPS has it for these modules' ops.
fn rule(msg: &Value) -> Option<&'static str> {
    let what = msg["what"].as_str();
    Some(match msg["op"].as_str()? {
        "trust_folder" => "shell",
        "catalogue" => "manage_read",
        "infer" => "providers",
        "files" => "model_files",
        "agent" => "spawn",
        "accounts" if matches!(what, Some("list" | "usage")) => "subscriptions_read",
        "accounts" | "login" | "login_code" => "subscriptions_write",
        "telemetry_read" => "access_read",
        "telemetry_set" | "theme_save" | "theme_remove" | "update" => "access_write",
        "deciders" if matches!(what, Some("add" | "remove" | "test")) => "access_write",
        _ => return None,
    })
}

/// Whether op is one of these modules'.
fn takes(op: &str) -> bool {
    matches!(
        op,
        "themes"
            | "theme_file"
            | "theme_save"
            | "theme_remove"
            | "deps"
            | "accounts"
            | "login"
            | "login_code"
            | "trust_folder"
            | "telemetry"
            | "catalogue"
            | "telemetry_set"
            | "telemetry_read"
            | "agent"
            | "infer"
            | "update"
    )
}

/// msg answered if it's one of these modules' ops: Some(the reply to send now, if any), None if it isn't one.
pub(crate) fn handle(
    host: &Host,
    server: &mut Server,
    conn: u64,
    request: &baude_wire::Request,
    msg: &Value,
) -> Option<Option<Value>> {
    let op = msg["op"].as_str()?;
    // (an agent run here for this connection's caller: what it says to its program)
    if matches!(op, "in" | "close" | "kill" | "mcp" | "mcp_close")
        && crate::agentproxy::runs_on(server, conn)
    {
        crate::agentproxy::take(server, conn, msg);
        return Some(None);
    }
    // (a relay of an agent run's program: its line carried to the run's caller)
    if op == "mcp_line" && crate::agentproxy::relay_line(server, conn, msg).is_some() {
        return Some(None);
    }
    if !takes(op) {
        return None;
    }
    if let Some(cap) = rule(msg).filter(|cap| !server.allowed(conn, cap, None)) {
        return Some(Some(deny(msg, cap)));
    }
    let tx: Sender = server.connections[&conn].tx.clone();
    Some(match op {
        "deps" => {
            // (on a blocking task of its own, as Ollama's asked and gh run)
            later(tx, msg, |msg| {
                Ok(crate::state::encode(baude_wire::types::DepsReply {
                    req: serde_json::from_value(msg["req"].clone()).ok(),
                    deps: Some(crate::deps::report()),
                    ..Default::default()
                }))
            });
            None
        }
        "trust_folder" => match request {
            baude_wire::Request::TrustFolder(asked) => Some(crate::claudetrust::handle(server, asked).to_json()),
            _ => None,
        },
        "accounts" => match request {
            baude_wire::Request::Accounts(a) => crate::accounts::accounts(host, server, conn, a).map(|o| o.to_json()),
            _ => None,
        },
        "login" => match request {
            baude_wire::Request::Login(asked) => crate::accounts::login(host, server, conn, asked).map(|o| o.to_json()),
            _ => None,
        },
        "login_code" => match request {
            baude_wire::Request::LoginCode(asked) => crate::accounts::login_code(server, conn, asked).map(|o| o.to_json()),
            _ => None,
        },
        "themes" | "theme_file" | "theme_save" | "theme_remove" => Some(crate::themes::handle(request).to_json()),
        "catalogue" => {
            // (a member's: in the folder of a chat it reads; on a blocking task of its own, as it waits to be made)
            if server.connections[&conn].origin.is_some()
                && !crate::hostops::managed_folder(server, conn, msg["cwd"].as_str())
            {
                return Some(Some(deny(msg, "manage_read")));
            }
            let folders: Vec<std::path::PathBuf> = server
                .sessions
                .values()
                .filter_map(|s| {
                    Some(s.meta.cwd.as_str()).filter(|c| !c.is_empty())
                        .map(|c| crate::state::real(std::path::Path::new(c)))
                })
                .collect();
            let (kube, dbs) = (
                server.allowed(conn, "kube_read", None),
                server.allowed(conn, "databases", None),
            );
            later(tx, msg, move |msg| {
                let mut got = crate::catalogue::answer(
                    msg["cwd"].as_str(),
                    crate::state::truthy(&msg["wait"]),
                    &folders,
                    kube,
                    dbs,
                );
                got.req = req_of(msg);
                Ok(encode(got))
            });
            None
        }
        "update" => {
            // (☰ → Mesh's Update: on a thread of its own, as it fetches and builds)
            crate::selfupdate::update(host, server, tx, req_of(msg));
            None
        }
        "agent" => {
            let socket = server.setup.socket.clone();
            Some(crate::agentproxy::start(host, server, conn, &socket, msg))
        }
        "infer" => {
            if let baude_wire::Request::Infer(asked) = request {
                crate::infer::infer(tx, server.name().to_owned(), asked.clone());
            }
            None
        }
        "telemetry" => {
            let telemetry = telemetry(server);
            let baude_wire::Request::Telemetry(told) = request else {
                return Some(None);
            };
            Some(match telemetry.keep(told) {
                Ok(changed) => {
                    server.info_dirty |= changed;
                    crate::state::encode(baude_wire::types::TelemetryKept {
                        req: Some(told.req.clone().flatten()),
                        ..Default::default()
                    })
                }
                Err(e) => crate::server::error(msg, crate::state::os_text(&e, None)),
            })
        }
        "telemetry_set" => {
            // (any head's, from anywhere in the mesh: on a blocking task of its own)
            let baude_wire::Request::TelemetrySet(set) = request else {
                return Some(None);
            };
            let (telemetry, set) = (telemetry(server), set.clone());
            later(tx, msg, move |_| {
                let state = telemetry.set(&set).map_err(|e| crate::state::os_text(&e, None))?;
                Ok(encode(wire::TelemetrySetReply {
                    req: Some(set.req.clone().flatten()),
                    state,
                    ..Default::default()
                }))
            });
            None
        }
        "telemetry_read" => {
            let baude_wire::Request::TelemetryRead(read) = request else {
                return Some(None);
            };
            let (telemetry, read) = (telemetry(server), read.clone());
            let host_id = server.id().to_owned();
            let chats = local_chats(server);
            later(tx, msg, move |_| {
                let reply = telemetry.read(&read, &host_id, || crate::providers::local_models(&chats));
                Ok(encode(wire::TelemetryReadReply {
                    req: Some(read.req.clone().flatten()),
                    ..reply
                }))
            });
            None
        }
        _ => None,
    })
}

/// answer(msg) sent on tx from a blocking task of its own, as Python answers on a thread; an error as Python's
/// `except Exception` says it ("<its type>: <what>"), Err's text being that whole line.
pub(crate) fn later(
    tx: Sender,
    msg: &Value,
    answer: impl FnOnce(&Value) -> Result<Value, String> + Send + 'static,
) {
    let msg = msg.clone();
    tokio::task::spawn_blocking(move || {
        let said = answer(&msg).unwrap_or_else(|e| crate::server::error(&msg, e));
        let _ = tx.send(said);
    });
}

/// BaudeInternal#603's modules' state on the server.
#[derive(Default)]
pub(crate) struct Setup {
    /// The host's telemetry (telemetry.rs), made as it starts.
    pub telemetry: Option<std::sync::Arc<crate::telemetry::Telemetry>>,
    /// Sign-ins running on a connection: (kind, its connection) -> the program.
    pub running: std::collections::BTreeMap<(&'static str, u64), crate::accounts::Running>,
    /// Chats whose claude session's been remembered on their account (claude.py's remember_profile, once each).
    pub remembered: std::collections::BTreeSet<String>,
    /// When the usage limit that last refused a chat's turn resets (claude.py's limit_reset), by session.
    pub limit_resets: std::collections::BTreeMap<String, f64>,
    /// What's held for chats whose transcript the host keeps (hostkept.rs).
    pub kept: std::collections::BTreeMap<String, crate::hostkept::Kept>,
    /// Each chat's sign-in (ChatLogin), by session.
    pub chat_logins: std::collections::BTreeMap<String, crate::accounts::ChatLogin>,
    /// Agents run here for chats on other hosts (agentproxy.rs).
    pub agents: crate::agentproxy::Runs,
    /// Who's asked for the restart kept ("head", "update"), and the commit an update's onto (selfupdate.rs).
    pub restart_owners: std::collections::BTreeSet<&'static str>,
    pub restart_to: Option<String>,
    /// info's update: what its updater waits to restart onto ({to, waiting}), or None.
    pub update: Option<baude_wire::types::Update>,
    /// The host's socket (what an agent's MCP relays connect to).
    pub socket: std::path::PathBuf,
    /// This machine's providers that run models, as last looked at (providers.local_providers: the mesh's local).
    pub providers: Vec<wire::Provider>,
}

/// A connection gone: what it ran here with it.
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    crate::accounts::connection_gone(server, conn);
    crate::agentproxy::connection_gone(server, conn);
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
    let weak = std::sync::Arc::downgrade(host);
    crate::providers::on_change(move || {
        if let Some(host) = weak.upgrade() {
            refresh_providers(&host);
        }
    });
    refresh_providers(host);
    crate::codex::start(host);
    crate::antigravity::start(host);
    crate::hostresume::watch(host);
}

/// The host's health looked at: usage alerts worked out again with it (Python's health.watch).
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
            server.info_dirty = true;
            crate::mesh::Mesh::publish(&mut server);
        } else {
            server.setup.providers = found;
        }
    });
}

/// A provider as the mesh is told of it (mesh.py's published): what it is and its models, no address or key.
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

/// This machine's providers for its info (mesh.providers_here): as published, with their base_url.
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
    crate::agentproxy::end_all(&mut host.lock().unwrap());
    let (telemetry, dir) = {
        let server = host.lock().unwrap();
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
pub(crate) fn turn_ended(server: &mut Server, session: &mut crate::state::Session, msg: &Value) {
    if let Some(t) = &server.setup.telemetry {
        // (the agent's result: what it says of the turn's tokens and models)
        let result: crate::telemetry::TurnResult = serde_json::from_value(msg.clone()).unwrap_or_default();
        t.turn(
            server.id(),
            session.session_id(),
            &result,
            session.meta.model.as_deref(),
            session.meta.effort.as_deref(),
            None,
        );
    }
    // (a usage limit stopped it: resumed as it resets, if it's to be; the reset its agent said, this turn's only)
    let reset = server.setup.limit_resets.remove(session.session_id());
    crate::hostresume::turn_over(server, session, reset, msg);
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


/// A connection's latest requests (Python's Conn.asked): each one's req, op and trace, the latest 64; and what its
/// hello said it is, for one with no trace of its own.
#[derive(Default)]
pub(crate) struct Asked {
    asked: std::collections::VecDeque<(Value, Value, Value)>,
    hello: Value,
}

impl Asked {
    /// A request come: its op and trace kept by its req.
    pub(crate) fn asking(&mut self, msg: &Value) {
        if msg["op"] == "hello" {
            self.hello = serde_json::json!({"app": msg["client"], "commit": msg["commit"], "here": msg["here"] == true});
        }
        let trace = if msg["trace"].is_object() {
            msg["trace"].clone()
        } else {
            Value::Null
        };
        let req = msg.get("req").cloned().unwrap_or(Value::Null);
        self.asked.retain(|(r, ..)| *r != req);
        self.asked
            .push_back((req, msg.get("op").cloned().unwrap_or(Value::Null), trace));
        if self.asked.len() > 64 {
            self.asked.pop_front();
        }
    }
}

/// An error answered on a connection, kept as the host's own (telemetry's errors) with the op it answered and its
/// request's trace (who sent it: its trace's from, else the connection's own), as Python's wire_errored keeps it.
pub(crate) fn errored(host: &Host, conn: u64, asked: &Asked, msg: &Value) {
    if msg["op"] != "error" {
        return;
    }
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
    let req = msg.get("req").cloned().unwrap_or(Value::Null);
    // (the request's trace as it sent it, if it's one)
    let (op, trace) = match asked.asked.iter().find(|(r, ..)| *r == req) {
        Some((_, op, trace)) if trace.is_object() => (op.clone(), serde_json::from_value(trace.clone()).ok()),
        Some((_, op, _)) => (op.clone(), Some(untraced(asked, origin, &host_id))),
        None => (Value::Null, Some(untraced(asked, origin, &host_id))),
    };
    let code = [&msg["code"], &msg["denied"]]
        .into_iter()
        .find(|c| crate::state::truthy(c))
        .cloned()
        .unwrap_or(Value::Null);
    let type_ = if crate::state::truthy(&op) {
        crate::text::str_of(&op)
    } else {
        "?".to_owned()
    };
    let raw = if crate::state::truthy(&msg["error"]) {
        crate::text::str_of(&msg["error"])
    } else {
        String::new()
    };
    let message = errorbook_plain(&raw);
    let key = if code.is_null() {
        errorbook_shape(&raw)
    } else {
        crate::text::str_of(&code)
    };
    let mut err = crate::telemetry::own_error(
        wire::TelemetryErrorKind::Wire,
        &type_.chars().take(300).collect::<String>(),
        if message.is_empty() { type_.clone() } else { message },
        format!("wire:{type_}:{key}"),
    );
    err.wire_op = Some(op.as_str().map(str::to_owned));
    // (an error's code, or what it denied: a string or a number)
    err.code = Some(serde_json::from_value(code).ok());
    err.trace = Some(trace);
    telemetry.note(err);
}

/// Who sent a request that had no trace of its own: the connection's hello's app and commit, from its member (or this
/// host, if it's here). Its ids aren't any: only who it's from is kept of it.
fn untraced(asked: &Asked, origin: Option<String>, host_id: &str) -> wire::Trace {
    let hello = &asked.hello;
    let app = hello["app"].as_str().filter(|a| !a.is_empty()).unwrap_or("?");
    let here = origin.or_else(|| (hello["here"] == true).then(|| host_id.to_owned()));
    wire::Trace {
        from: Some(wire::TraceFrom {
            app: app.to_owned(),
            host: Some(here),
            pid: Some(None),
            commit: Some(hello["commit"].as_str().map(str::to_owned)),
            ..Default::default()
        }),
        ..Default::default()
    }
}

/// errorbook.plain: text's first line, as an error's message says it.
fn errorbook_plain(text: &str) -> String {
    let text = str::trim(text);
    crate::text::splitlines(text)
        .first()
        .map(|l| l.chars().take(300).collect())
        .unwrap_or_default()
}

/// errorbook.shape: the first line with numbers, addresses and ids each a #.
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

/// A chat's agent on a program that isn't claude (serversessions.py's ensure_proc for them): Codex's App Server
/// (codex.rs), said to the session as claude's stream-json. Why it can't start, said.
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
                cwd: Some(session.meta.cwd.as_str()).unwrap_or(".").to_owned(),
                effort: crate::codex::effort_of(
                    &catalog,
                    &model,
                    session.meta.effort.as_deref().filter(|s| !s.is_empty()).map(str::to_owned),
                ),
                model,
                resume: cli_id.clone().filter(|_| !ephemeral),
                ephemeral,
                catalog,
                mode: crate::codex::mode(session.meta.mode.as_deref()).to_owned(),
                recover_empty: cli_id.is_some() && codex_empty_thread(server, session),
                profile,
                // (the host's MCP servers, as claude's; what it tells a chat as it starts: not given claude yet either)
                servers: tools.as_ref().and_then(|t| {
                    crate::codex::servers(
                        &crate::codex::server_specs(&t.config["mcpServers"]),
                        session.meta.mode.as_deref().unwrap_or("default"),
                        &crate::agenttools::ASKED,
                    )
                }),
                instructions: crate::bot::told(server, session).0,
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
            let (command, wire) = crate::codex::spawn(start, &session.environment)?;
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
                    .map(|t| crate::antigravity::mcp_servers(&crate::codex::server_specs(&t.config["mcpServers"])))
                    .unwrap_or_default(),
                allowed_tools: tools.map(|t| t.rules).unwrap_or_default(),
            };
            let (command, wire) = crate::antigravity::spawn(start, &session.environment)?;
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
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let mut lines = vec![];
    for line in text.lines().filter(|l| !l.trim().is_empty()) {
        match serde_json::from_str::<Value>(line) {
            Ok(v) => lines.push(v),
            Err(_) => return false,
        }
    }
    !lines.iter().any(|v| v["type"] == "assistant")
}
