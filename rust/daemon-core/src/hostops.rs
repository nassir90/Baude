//! The host's own ops of BaudeInternal#603's modules (accounts, providers, models, telemetry, themes, deps,
//! updates, trust_folder), routed from server.rs's dispatch. Each op is checked against its access rule first, as
//! Python's access.OPS has it, then answered at once or on a blocking task of its own (where Python's handler takes a
//! thread: a CLI run, the network, a scan), its reply sent on the connection when it's ready.

use serde_json::Value;

use crate::server::{Host, Server, deny};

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
        "themes" | "theme_file" | "theme_save" | "theme_remove"
    )
}

/// msg answered if it's one of these modules' ops: Some(the reply to send now, if any), None if it isn't one.
pub(crate) fn handle(
    _host: &Host,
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
    Some(match op {
        "themes" | "theme_file" | "theme_save" | "theme_remove" => Some(crate::themes::handle(msg)),
        _ => None,
    })
}
