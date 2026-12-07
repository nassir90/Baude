//! One request to a host and its one answer, as Settings' pages ask them (depsview.ask, subscriptionpage.Ask): the
//! answer of the request's own op, or `{"error": why}` (refused, unreachable, dropped, timed out). Pages draw an
//! error's text in place of what they'd show.

use std::time::Duration;

use serde_json::{Value, json};
use tokio::time;

use crate::{connection::Client, copy::say};

/// How long a page's request waits for its answer (wire.SILENT_S's role).
pub const ASK_TIMEOUT: Duration = Duration::from_secs(30);

/// msg's answer (the reply whose op is msg's op), else `{"error": …}`. `client` None: the host isn't reached.
pub async fn ask(client: Option<Client>, msg: Value) -> Value {
    let Some(client) = client else {
        return error(say("host_status.no_answer", &[]));
    };
    let op = msg["op"].as_str().unwrap_or_default().to_owned();
    let answer = time::timeout(ASK_TIMEOUT, async {
        let mut replies = client.request(msg).await.ok()?;
        loop {
            let reply = replies.recv().await.ok()?;
            // (a sign-in's lines and states come first on the same request: callers that want them use stream)
            let progress = reply.get("line").is_some() || reply.get("login").is_some();
            if reply["op"] == op.as_str() && progress && reply.get("accounts").is_none() {
                continue;
            }
            return Some(reply);
        }
    })
    .await;
    match answer {
        Ok(Some(reply)) if reply["op"] == op.as_str() => reply,
        Ok(Some(reply)) => error(said(&reply)),
        Ok(None) => error(say("host_status.connection_dropped", &[])),
        Err(_) => error(say("host_status.no_answer", &[])),
    }
}

/// Settings → Theme's ask: the themes the host has (themes.list).
pub fn themes_msg() -> Value {
    json!({"op": "themes"})
}

/// ☰ → Browser's ask on this machine: Emission's window brought to the front, else started (menufamily.open_browser).
pub fn browser_open_msg() -> Value {
    json!({"op": "browser_open"})
}

/// What a refusal says (wire.said): its error, else its message, else its op.
pub fn said(reply: &Value) -> String {
    for key in ["error", "message", "reason"] {
        if let Some(text) = reply[key].as_str().filter(|t| !t.is_empty()) {
            return text.to_owned();
        }
    }
    reply["op"]
        .as_str()
        .unwrap_or("unexpected host reply")
        .to_owned()
}

pub fn error(why: String) -> Value {
    json!({ "error": why })
}

/// An answer's error, if it is one.
pub fn failed(reply: &Value) -> Option<&str> {
    reply["error"].as_str()
}
