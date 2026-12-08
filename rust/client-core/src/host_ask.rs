//! One request to a host and its one answer, as Settings' pages and dialogs ask them: typed wire requests returning
//! typed replies or the host's error text (`say("host_status.no_answer")` / `connection_dropped`).

use std::time::Duration;

use baude_wire::{
    Message,
    types::{BrowserOpen, BrowserOpenOp, Error as WireError, Themes, ThemesOp},
};
use serde_json::{Value, json};
use tokio::time;

use crate::{
    connection::{Client, Error as ConnError},
    copy::say,
};

/// How long a page's request waits for its answer (wire.SILENT_S's role).
pub const ASK_TIMEOUT: Duration = Duration::from_secs(30);

/// Map a connection error to the host-status copy shown on pages.
pub fn conn_error(error: ConnError) -> String {
    match error {
        ConnError::Timeout => say("host_status.no_answer", &[]),
        ConnError::Closed => say("host_status.connection_dropped", &[]),
        ConnError::Protocol(why) => why,
        other => other.to_string(),
    }
}

/// Send a typed wire request and decode its expected reply type, returning user-facing error text on failure.
pub async fn call<Q: Message + Sync, R: Message>(
    client: Option<Client>,
    request: &Q,
) -> Result<R, String> {
    let Some(client) = client else {
        return Err(say("host_status.no_answer", &[]));
    };
    match time::timeout(ASK_TIMEOUT, client.call::<Q, R>(request)).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(conn_error(error)),
        Err(_) => Err(say("host_status.no_answer", &[])),
    }
}

/// Send a typed wire request and return either its reply or its typed `WireError` (or transport error text).
pub async fn call_or_error<Q: Message + Sync, R: Message>(
    client: Option<Client>,
    request: &Q,
) -> Result<Result<R, Box<WireError>>, String> {
    let Some(client) = client else {
        return Err(say("host_status.no_answer", &[]));
    };
    match time::timeout(ASK_TIMEOUT, client.call_or_error::<Q, R>(request)).await {
        Ok(Ok(reply)) => Ok(reply),
        Ok(Err(error)) => Err(conn_error(error)),
        Err(_) => Err(say("host_status.no_answer", &[])),
    }
}

/// Settings → Theme's ask: the themes the host has (themes.list).
pub fn themes_msg() -> Themes {
    Themes {
        op: ThemesOp::Value,
        req: None,
        trace: None,
    }
}

/// ☰ → Browser's ask on this machine: Emission's window brought to the front, else started (menufamily.open_browser).
pub fn browser_open_msg() -> BrowserOpen {
    BrowserOpen {
        op: BrowserOpenOp::Value,
        req: None,
        trace: None,
    }
}

// Transitional untyped helpers kept only while Area 4 settings pages migrate; deleted once unused.
pub async fn ask(client: Option<Client>, msg: Value) -> Value {
    let Some(client) = client else {
        return error(say("host_status.no_answer", &[]));
    };
    let op = msg.get("op").and_then(Value::as_str).unwrap_or_default().to_owned();
    let answer = time::timeout(ASK_TIMEOUT, async {
        let mut replies = client.request(msg).await.ok()?;
        loop {
            let reply = replies.recv().await.ok()?;
            // (a sign-in's lines and states come first on the same request: callers that want them use stream)
            let progress = reply.get("line").is_some() || reply.get("login").is_some();
            if reply.get("op").and_then(Value::as_str) == Some(op.as_str())
                && progress
                && reply.get("accounts").is_none()
            {
                continue;
            }
            return Some(reply);
        }
    })
    .await;
    match answer {
        Ok(Some(reply)) if reply.get("op").and_then(Value::as_str) == Some(op.as_str()) => reply,
        Ok(Some(reply)) => error(said(&reply)),
        Ok(None) => error(say("host_status.connection_dropped", &[])),
        Err(_) => error(say("host_status.no_answer", &[])),
    }
}

/// What a refusal says (wire.said): its error, else its message, else its op.
pub fn said(reply: &Value) -> String {
    for key in ["error", "message", "reason"] {
        if let Some(text) = reply
            .get(key)
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
        {
            return text.to_owned();
        }
    }
    reply
        .get("op")
        .and_then(Value::as_str)
        .unwrap_or("unexpected host reply")
        .to_owned()
}

pub fn error(why: String) -> Value {
    json!({ "error": why })
}

/// An answer's error, if it is one.
pub fn failed(reply: &Value) -> Option<&str> {
    reply.get("error").and_then(Value::as_str)
}
