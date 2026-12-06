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
    /// Sign-ins running on a connection: (kind, its connection) -> the program.
    pub running: std::collections::BTreeMap<(&'static str, u64), crate::accounts::Running>,
    /// Each chat's sign-in (ChatLogin), by session.
    pub chat_logins: std::collections::BTreeMap<String, crate::accounts::ChatLogin>,
}

/// A connection gone: what it ran here with it.
pub(crate) fn connection_gone(server: &mut Server, conn: u64) {
    crate::accounts::connection_gone(server, conn);
}
