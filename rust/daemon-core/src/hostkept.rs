//! A chat's transcript kept by the host where its program keeps none (Codex's, agy's, pi's, Apple's), as Claude Code
//! keeps one (serversessions.py's keep, took_queued and tell_said for them): what's listed, mirrored and reverted
//! comes from it. A message sent at a turn is held till its agent takes it in (its next message: a program that
//! steers), else till the turn's over, and kept and told those attached then.

use serde_json::{Value, json};

use crate::{server::Server, state::Session};

/// What's held for a chat: messages sent at its turn (message, uuid, the connection that sent it), the message its
/// agent's writing (its id), and those to tell once what it's just said is sent on.
#[derive(Default)]
pub(crate) struct Kept {
    queued: Vec<(Value, String, u64)>,
    writing: Option<String>,
    pub(crate) told: Vec<(Value, String, u64)>,
}

/// A record kept in a chat's host-kept transcript (kind: user or assistant; said: a message of its user's, its uuid
/// as the head named it).
pub(crate) fn keep(
    server: &Server,
    session: &Session,
    kind: &str,
    message: &Value,
    said: Option<&str>,
) {
    if !session.keeps_transcript() {
        return;
    }
    let path = server
        .dir
        .join("transcripts")
        .join(format!("{}.jsonl", session.session_id()));
    let rec = json!({"parentUuid": null, "isSidechain": false, "type": kind,
        "uuid": said.map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_owned),
        "timestamp": jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S.000Z").to_string(),
        "sessionId": session.session_id(), "cwd": session.meta.get("cwd").cloned().unwrap_or(Value::Null),
        "entrypoint": "baude-server", "message": message});
    let line = baude_wire::py::write(
        &rec,
        baude_wire::py::Style {
            compact: true,
            ascii: false,
            ..Default::default()
        },
    );
    let _ = std::fs::create_dir_all(path.parent().unwrap());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        let _ = std::io::Write::write_all(&mut f, format!("{line}\n").as_bytes());
    }
}

/// A user message given a chat's agent (value; start: its first, start's prompt; at_turn: sent as it was at a turn):
/// kept, or held till it's taken in. Whether it's told those attached now (not if it's held).
pub(crate) fn sent(
    server: &mut Server,
    session: &Session,
    value: &Value,
    conn: u64,
    start: bool,
    at_turn: bool,
) -> bool {
    if !session.keeps_transcript() {
        return true;
    }
    let message = value
        .get("message")
        .filter(|m| crate::state::truthy(m))
        .cloned()
        .unwrap_or(json!({}));
    let uuid = value["uuid"].as_str().unwrap_or_default().to_owned();
    if at_turn && !start {
        server
            .setup
            .kept
            .entry(session.session_id().to_owned())
            .or_default()
            .queued
            .push((message, uuid, conn));
        return false;
    }
    keep(server, session, "user", &message, Some(&uuid));
    true
}

/// What a chat's agent said, as it's heard (before it's sent on): what was sent at its turn kept where the agent
/// takes it in (its next message: a stream's start, or a message other than the one it's writing), its own messages
/// kept, and at its turn's end what's still held kept, to be told once the end's sent on (after).
pub(crate) fn heard(server: &mut Server, session: &Session, msg: &Value) {
    if !session.keeps_transcript() {
        return;
    }
    let sid = session.session_id().to_owned();
    let kind = msg["type"].as_str().unwrap_or_default();
    let top = msg["parent_tool_use_id"].is_null();
    let started = (kind == "stream_event" && msg["event"]["type"] == "message_start")
        .then(|| msg["event"]["message"].clone());
    let entry = server.setup.kept.entry(sid.clone()).or_default();
    let steers = crate::sessions::steers(&session.meta["model"]);
    if !entry.queued.is_empty()
        && top
        && steers
        && (started.is_some()
            || kind == "assistant" && msg["message"]["id"].as_str() != entry.writing.as_deref())
    {
        let taken = std::mem::take(&mut entry.queued);
        for (message, said, conn) in taken {
            keep(server, session, "user", &message, Some(&said));
            tell(server, session, &message, &said, conn);
        }
    }
    let entry = server.setup.kept.entry(sid.clone()).or_default();
    if let Some(started) = started.filter(|_| top) {
        entry.writing = started["id"].as_str().map(str::to_owned);
    }
    if matches!(kind, "assistant" | "user") && top {
        let message = msg
            .get("message")
            .filter(|m| crate::state::truthy(m))
            .cloned()
            .unwrap_or(json!({}));
        keep(server, session, kind, &message, None);
    }
    if kind == "result" {
        let entry = server.setup.kept.entry(sid).or_default();
        let held = std::mem::take(&mut entry.queued);
        for (message, said, _) in &held {
            keep(server, session, "user", message, Some(said));
        }
        server
            .setup
            .kept
            .get_mut(session.session_id())
            .unwrap()
            .told
            .extend(held);
    }
}

/// Once what its agent said is sent on: what its turn's end kept, told those attached; and, a chat not at a turn
/// any more (its agent gone), what's still held kept and told.
pub(crate) fn after(server: &mut Server, session: &Session) {
    let Some(entry) = server.setup.kept.get_mut(session.session_id()) else {
        return;
    };
    let mut told = std::mem::take(&mut entry.told);
    if !session.busy && session.process.is_none() {
        let held = std::mem::take(&mut entry.queued);
        for (message, said, _) in &held {
            keep(server, session, "user", message, Some(said));
        }
        told.extend(held);
    }
    for (message, said, conn) in told {
        tell(server, session, &message, &said, conn);
    }
}

fn tell(server: &Server, session: &Session, message: &Value, said: &str, conn: u64) {
    let sid = session.session_id();
    server.session_event(
        session,
        json!({"op":"claude","session":sid,"msg":{"type":"_said","uuid":said,"message":message}}),
        true,
        Some(conn),
    );
}
