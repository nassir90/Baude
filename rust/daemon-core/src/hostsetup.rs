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
