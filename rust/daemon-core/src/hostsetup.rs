//! The host's own ops of BaudeInternal#603's modules (accounts, providers, models, telemetry, themes, deps,
//! updates, trust_folder), routed from server.rs's dispatch. Each op is checked against its access rule first, as
//! Python's access.OPS has it, then answered at once or on a blocking task of its own (where Python's handler takes a
//! thread: a CLI run, the network, a scan), its reply sent on the connection when it's ready.

use serde_json::Value;

use crate::server::{Host, Sender, Server, deny, reply};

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
        "telemetry_read" | "usage_alert_dismiss" => "access_read",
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
    )
}

/// msg answered if it's one of these modules' ops: Some(the reply to send now, if any), None if it isn't one.
pub(crate) fn handle(
    host: &Host,
    server: &mut Server,
    conn: u64,
    msg: &Value,
) -> Option<Option<Value>> {
    let op = msg["op"].as_str()?;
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
                Ok(reply(
                    msg,
                    "deps",
                    serde_json::json!({"deps": crate::deps::report()}),
                ))
            });
            None
        }
        "trust_folder" => Some(crate::claudetrust::handle(server, msg)),
        "accounts" => crate::accounts::accounts(host, server, conn, msg),
        "login" => crate::accounts::login(host, server, conn, msg),
        "login_code" => crate::accounts::login_code(server, conn, msg),
        "themes" | "theme_file" | "theme_save" | "theme_remove" => Some(crate::themes::handle(msg)),
        "catalogue" => {
            // (a member's: in the folder of a chat it reads; on a blocking task of its own, as it waits to be made)
            if server.connections[&conn].origin.is_some() && !crate::hostops::managed_folder(server, conn, &msg["cwd"]) {
                return Some(Some(deny(msg, "manage_read")));
            }
            let folders: Vec<std::path::PathBuf> = server
                .sessions
                .values()
                .filter_map(|s| crate::state::text(&s.meta["cwd"]).map(|c| crate::state::real(std::path::Path::new(c))))
                .collect();
            let (kube, dbs) = (server.allowed(conn, "kube_read", None), server.allowed(conn, "databases", None));
            later(tx, msg, move |msg| {
                let got = crate::catalogue::answer(&msg["cwd"], crate::state::truthy(&msg["wait"]), &folders, kube, dbs);
                Ok(reply(msg, "catalogue", Value::Object(got)))
            });
            None
        }
        "telemetry" => {
            let telemetry = telemetry(server);
            Some(match telemetry.keep(msg) {
                Ok(changed) => {
                    server.info_dirty |= changed;
                    reply(msg, "telemetry_kept", serde_json::json!({}))
                }
                Err(e) => crate::server::error(msg, crate::state::os_text(&e, None)),
            })
        }
        "telemetry_set" | "telemetry_read" => {
            // (any head's, from anywhere in the mesh: on a blocking task of its own)
            let telemetry = telemetry(server);
            let host_id = server.id().to_owned();
            let chats = local_chats(server);
            later(tx, msg, move |msg| {
                let failed = |e: std::io::Error| {
                    format!("{}: {}", crate::state::os_error_name(&e), crate::state::os_text(&e, None))
                };
                if msg["op"] == "telemetry_set" {
                    let state = telemetry.set(msg).map_err(failed)?;
                    Ok(reply(msg, "telemetry_set", serde_json::json!({"state": state})))
                } else {
                    let out = telemetry.read(msg, &host_id, || crate::providers::local_models(&chats));
                    Ok(reply(msg, "telemetry_read", Value::Object(out)))
                }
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
    /// Each chat's sign-in (ChatLogin), by session.
    pub chat_logins: std::collections::BTreeMap<String, crate::accounts::ChatLogin>,
}

/// A connection gone: what it ran here with it.
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    crate::accounts::connection_gone(server, conn);
}

/// The host's telemetry, made the first time it's asked.
pub(crate) fn telemetry(server: &mut Server) -> std::sync::Arc<crate::telemetry::Telemetry> {
    if server.setup.telemetry.is_none() {
        server.setup.telemetry = Some(crate::telemetry::Telemetry::new(&server.dir, server.commit.as_deref()));
    }
    server.setup.telemetry.clone().unwrap()
}

/// These modules started with the host: telemetry's sampling.
pub(crate) fn start(host: &Host) {
    let telemetry = {
        let mut server = host.lock().unwrap();
        crate::uiindex::set_checkout(&server.checkout.clone());
        telemetry(&mut server)
    };
    telemetry.start(host);
}

/// These modules stopped with the host: telemetry's errors and counts written.
pub(crate) fn stop(host: &Host) {
    let telemetry = host.lock().unwrap().setup.telemetry.clone();
    if let Some(t) = telemetry {
        t.stop();
    }
}

/// Info's telemetry and front: its state, and the chats in front on this machine.
pub(crate) fn info(server: &Server) -> (Value, Value) {
    match &server.setup.telemetry {
        Some(t) => (t.state(), t.front()),
        None => {
            let t = crate::telemetry::Telemetry::new(&server.dir, server.commit.as_deref());
            (t.state(), t.front())
        }
    }
}

/// A turn of a session of this host's ended (its result, msg): its tokens kept (telemetry's turn_ended).
pub(crate) fn turn_ended(server: &Server, session: &crate::state::Session, msg: &Value) {
    if let Some(t) = &server.setup.telemetry {
        t.turn(server.id(), session.session_id(), msg, &session.meta["model"], &session.meta["effort"], None);
    }
}

/// Its sessions running on a local model (MLX's, Ollama's), for telemetry's local_models: [{session, title, model,
/// tokens, pid}].
fn local_chats(server: &Server) -> Vec<Value> {
    server
        .sessions
        .values()
        .filter_map(|s| {
            let model = s.meta["model"].as_str()?;
            let proc = s.process.as_ref()?;
            if !(model.starts_with("mlx-") || model.starts_with("ollama/")) {
                return None;
            }
            let used = &s.meta["context_usage"]["totalTokens"];
            Some(serde_json::json!({"session": s.session_id(), "title": chat_name(s), "model": model,
                                    "tokens": if used.is_i64() || used.is_u64() { used.clone() } else { Value::Null },
                                    "pid": proc.pid()}))
        })
        .collect()
}

/// What a session's called wherever it's named: a Bot's name alone, else its title (None if it has none).
fn chat_name(s: &crate::state::Session) -> Value {
    if crate::state::truthy(&s.meta["bot"]) {
        return s.meta["bot"]["name"].as_str().filter(|n| !n.is_empty()).map_or(serde_json::json!("Bot"), |n| serde_json::json!(n));
    }
    let prompt = crate::state::tidy(s.meta["prompt"].as_str().unwrap_or_default(), 90);
    match crate::state::text(&s.meta["title"]) {
        Some(t) => serde_json::json!(t),
        None if !prompt.is_empty() => serde_json::json!(prompt),
        None => Value::Null,
    }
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
        let trace = if msg["trace"].is_object() { msg["trace"].clone() } else { Value::Null };
        let req = msg.get("req").cloned().unwrap_or(Value::Null);
        self.asked.retain(|(r, ..)| *r != req);
        self.asked.push_back((req, msg.get("op").cloned().unwrap_or(Value::Null), trace));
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
        let Some(t) = server.setup.telemetry.clone() else { return };
        let origin = server.connections.get(&conn).and_then(|c| c.origin.as_ref()).map(|o| o.member.clone());
        (t, origin, server.id().to_owned())
    };
    let req = msg.get("req").cloned().unwrap_or(Value::Null);
    let (op, trace) = match asked.asked.iter().find(|(r, ..)| *r == req) {
        Some((_, op, trace)) if trace.is_object() => (op.clone(), trace.clone()),
        Some((_, op, _)) => (op.clone(), untraced(asked, origin, &host_id)),
        None => (Value::Null, untraced(asked, origin, &host_id)),
    };
    let code = [&msg["code"], &msg["denied"]].into_iter().find(|c| crate::state::truthy(c)).cloned().unwrap_or(Value::Null);
    let type_ = if crate::state::truthy(&op) { baude_wire::py::py_str(&op) } else { "?".to_owned() };
    let raw = if crate::state::truthy(&msg["error"]) { baude_wire::py::py_str(&msg["error"]) } else { String::new() };
    let message = errorbook_plain(&raw);
    let key = if code.is_null() { errorbook_shape(&raw) } else { baude_wire::py::py_str(&code) };
    let mut err = serde_json::json!({"kind": "wire", "type": type_.chars().take(300).collect::<String>(),
        "message": if message.is_empty() { type_.clone() } else { message },
        "fingerprint": format!("wire:{type_}:{key}"), "stack": [], "wire_op": op, "code": code});
    if trace.is_object() {
        err["trace"] = trace;
    }
    telemetry.note(&err);
}

fn untraced(asked: &Asked, origin: Option<String>, host_id: &str) -> Value {
    let hello = &asked.hello;
    let app = hello["app"].as_str().filter(|a| !a.is_empty()).unwrap_or("?");
    let here = origin.map(Value::from).unwrap_or(if hello["here"] == true { Value::from(host_id) } else { Value::Null });
    serde_json::json!({"from": {"app": app, "pid": null, "commit": hello["commit"], "host": here}})
}

/// errorbook.plain: text's first line, as an error's message says it.
fn errorbook_plain(text: &str) -> String {
    let text = baude_wire::py::strip(text);
    baude_wire::py::splitlines(text).first().map(|l| l.chars().take(300).collect()).unwrap_or_default()
}

/// errorbook.shape: the first line with numbers, addresses and ids each a #.
fn errorbook_shape(text: &str) -> String {
    static NUMBERS: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let re = NUMBERS.get_or_init(|| regex::Regex::new(r"0x[0-9a-fA-F]+|[0-9a-fA-F]{8}-[0-9a-fA-F-]{27}|\d+").unwrap());
    re.replace_all(&errorbook_plain(text), "#").chars().take(120).collect()
}
