//! A chat's transcript kept by the host where its program keeps none (Codex's, agy's, pi's, Apple's), as Claude Code
//! keeps one (took_queued and tell_said for them): what's listed, mirrored and reverted
//! comes from it. A message sent at a turn is told those attached at once (`_said`: heads drop the copy kept later by
//! its uuid), and held till its agent takes it in (its next message: a program that steers), else till the turn's
//! over, to be kept where it was taken in (BaudeInternal#694: told only then, it went from every other window till
//! then).

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{agentmsg::Said, given, server::Server, state::Session};

/// What's held for a chat: messages sent at its turn (message, uuid), to be kept where its agent takes them in, and
/// the message its agent's writing (its id).
#[derive(Default)]
pub(crate) struct Kept {
    // (each message as Claude Code's stream-json has a user message: the agent's own protocol, kept as it was sent)
    queued: Vec<(Value, String)>,
    writing: Option<String>,
    /// Messages were still held at its turn's end (sent at it, never taken in): they follow it (bot::child_finished).
    pub(crate) followed: bool,
}

/// A line of a transcript, as Claude Code's own has one.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Record<'a> {
    /// (null: none is said)
    parent_uuid: (),
    is_sidechain: bool,
    #[serde(rename = "type")]
    kind: &'a str,
    uuid: String,
    timestamp: String,
    session_id: &'a str,
    cwd: &'a str,
    entrypoint: &'static str,
    // (a message in Claude Code's own stream-json, any JSON, kept as it was said)
    message: &'a Value,
}

/// A user message as a head sent it: what's kept of it.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Sent {
    // (Claude Code's own stream-json, any JSON, kept as it was sent)
    message: Value,
    #[serde(deserialize_with = "given::string")]
    uuid: Option<String>,
}

/// A message to keep: {} for none.
// (any JSON: Claude Code's own stream-json, kept as it was said)
fn or_empty(message: Value) -> Value {
    if crate::state::truthy(&message) { message } else { Value::Object(Default::default()) }
}

/// A record kept in a chat's host-kept transcript (kind: user or assistant; said: a message of its user's, its uuid
/// as the head named it).
// (message: a message in Claude Code's own stream-json, any JSON, kept as the agent's transcript keeps it)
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
    let rec = Record {
        parent_uuid: (),
        is_sidechain: false,
        kind,
        uuid: said.map_or_else(|| uuid::Uuid::new_v4().to_string(), str::to_owned),
        timestamp: jiff::Timestamp::now().strftime("%Y-%m-%dT%H:%M:%S.000Z").to_string(),
        session_id: session.session_id(),
        cwd: &session.meta.cwd,
        entrypoint: "baude-server",
        message,
    };
    let line = serde_json::to_string(&rec).unwrap_or_default();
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
/// kept, or held to be kept where it's taken in. Told those attached now either way (the caller's `_said`).
// (value: a user message in Claude Code's stream-json, as a head sent it)
pub(crate) fn sent(server: &mut Server, session: &Session, value: &Value, start: bool, at_turn: bool) {
    if !session.keeps_transcript() {
        return;
    }
    let Sent { message, uuid } = given::read_as(value).unwrap_or_default();
    let (message, uuid) = (or_empty(message), uuid.unwrap_or_default());
    if at_turn && !start {
        server
            .setup
            .kept
            .entry(session.session_id().to_owned())
            .or_default()
            .queued
            .push((message, uuid));
        return;
    }
    keep(server, session, "user", &message, Some(&uuid));
}

/// What a chat's agent said, as it's heard (before it's sent on): what was sent at its turn kept where the agent
/// takes it in (its next message: a stream's start, or a message other than the one it's writing), its own messages
/// kept, and at its turn's end what's still held kept, to be told once the end's sent on (after).
// (line: said as it came, any JSON: its message is kept as the agent said it)
pub(crate) fn heard(server: &mut Server, session: &Session, said: &Said, line: &Value) {
    if !session.keeps_transcript() {
        return;
    }
    let sid = session.session_id().to_owned();
    let kind = said.kind.as_deref().unwrap_or_default();
    let top = said.top();
    let id = |message: &Option<crate::agentmsg::Message>| message.as_ref().and_then(|m| m.id.clone());
    // (a stream's start: Some(the id of the message it starts))
    let started = said
        .event
        .as_ref()
        .filter(|e| kind == "stream_event" && e.kind.as_deref() == Some("message_start"))
        .map(|e| id(&e.message));
    let entry = server.setup.kept.entry(sid.clone()).or_default();
    let steers = crate::sessions::steers(session.meta.model.as_deref());
    if !entry.queued.is_empty()
        && top
        && steers
        && (started.is_some()
            || kind == "assistant" && id(&said.message) != entry.writing)
    {
        let taken = std::mem::take(&mut entry.queued);
        for (message, said) in taken {
            keep(server, session, "user", &message, Some(&said));
        }
    }
    let entry = server.setup.kept.entry(sid.clone()).or_default();
    if let Some(started) = started.filter(|_| top) {
        entry.writing = started;
    }
    if matches!(kind, "assistant" | "user") && top {
        let message = or_empty(line.get("message").cloned().unwrap_or_default());
        keep(server, session, kind, &message, None);
    }
    if kind == "result" {
        let entry = server.setup.kept.entry(sid).or_default();
        entry.followed = !entry.queued.is_empty();
        for (message, said) in std::mem::take(&mut entry.queued) {
            keep(server, session, "user", &message, Some(&said));
        }
    }
}

/// A chat not at a turn any more (its agent gone): what's still held kept.
pub(crate) fn after(server: &mut Server, session: &Session) {
    if session.busy || session.process.is_some() {
        return;
    }
    let Some(entry) = server.setup.kept.get_mut(session.session_id()) else {
        return;
    };
    for (message, said) in std::mem::take(&mut entry.queued) {
        keep(server, session, "user", &message, Some(&said));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_line_is_as_claude_codes() {
        let message = serde_json::json!({"role": "user", "content": "hi", "n": 1.5});
        let record = Record {
            parent_uuid: (),
            is_sidechain: false,
            kind: "user",
            uuid: "u1".into(),
            timestamp: "2026-12-25T10:00:00.000Z".into(),
            session_id: "s1",
            cwd: "/w",
            entrypoint: "baude-server",
            message: &message,
        };
        assert_eq!(
            serde_json::to_string(&record).unwrap(),
            r#"{"parentUuid":null,"isSidechain":false,"type":"user","uuid":"u1","timestamp":"2026-12-25T10:00:00.000Z","sessionId":"s1","cwd":"/w","entrypoint":"baude-server","message":{"role":"user","content":"hi","n":1.5}}"#
        );
        assert_eq!(or_empty(Value::Null), serde_json::json!({}));
    }
}
