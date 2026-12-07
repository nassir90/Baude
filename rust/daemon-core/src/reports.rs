//! Messages a chat's host keeps for it from another chat (baudelib/hostreports.py), sent it between its turns: a
//! task's finished run told its Bot, and (meshtools' notify) the answer of a chat it didn't wait on. Kept in its meta
//! (reports) till it's taken, so a restart of the host sends them then; each sent once it's idle, with no permission
//! and no ask of its tasks waiting on it, one at a time, oldest first, as a message from its sender. One it can't
//! take: tried again after AGAIN_S.

use serde_json::{Value, json};

use crate::{
    mesh::clean_sender,
    server::Server,
    sessions,
    state::{new_id, now, text},
};

const AGAIN_S: f64 = 5.0;

/// text kept for the chat sid, from sender, and sent if it's idle. key: one kept with the same key replaced.
pub(crate) fn add(server: &mut Server, sid: &str, text: &str, sender: Value, key: Option<String>) {
    let dir = server.dir.clone();
    let Some(s) = server.sessions.get_mut(sid) else {
        return;
    };
    let mut reports: Vec<Value> = s.meta["reports"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|r| key.as_deref().is_none_or(|k| r["key"] != k))
        .cloned()
        .collect();
    let mut report = json!({"id": new_id(), "text": text, "sender": clean_sender(&sender)});
    if let Some(key) = key {
        report["key"] = json!(key);
    }
    reports.push(report);
    s.meta["reports"] = json!(reports);
    let _ = s.save(&dir);
    give(server, sid);
}

/// Each chat's next report sent it, if it can take one now (the watch comes by again for the rest).
pub(crate) fn deliver(server: &mut Server) {
    let sids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| s.meta["reports"].as_array().is_some_and(|r| !r.is_empty()))
        .map(|(sid, _)| sid.clone())
        .collect();
    for sid in sids {
        give(server, &sid);
    }
}

/// The chat sid's oldest report sent it, if it's idle and nothing waits on it.
fn give(server: &mut Server, sid: &str) {
    let asking = crate::tasks::asking(server, sid);
    let dir = server.dir.clone();
    let Some(s) = server.sessions.get(sid) else {
        return;
    };
    let Some(r) = s.meta["reports"]
        .as_array()
        .and_then(|r| r.first())
        .cloned()
    else {
        return;
    };
    if server.stopped
        || s.deleting.is_some()
        || s.meta["archived"] == true
        || s.busy
        || !s.asks.is_empty()
        || asking
        || r["retry"].as_f64().unwrap_or(0.0) > now()
    {
        return;
    }
    let value =
        json!({"type": "user", "uuid": r["id"], "message": {"role": "user", "content": r["text"]}});
    let sent = sessions::take_input(server, sid, value, r["sender"].clone());
    let Some(mut s) = server.sessions.remove(sid) else {
        return;
    };
    match sent {
        Err(e) => {
            if r["retry"].is_null() {
                let name = text(&r["sender"]["name"]).unwrap_or("someone");
                eprintln!("baude-server: {sid}: a message from {name} not taken yet: {e}");
            }
            if let Some(first) = s.meta["reports"].as_array_mut().and_then(|r| r.first_mut()) {
                first["retry"] = json!(now() + AGAIN_S);
                first["id"] = json!(new_id());
            }
        }
        Ok(()) => {
            let rest: Vec<Value> = s.meta["reports"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|x| x["id"] != r["id"])
                .cloned()
                .collect();
            s.meta["reports"] = if rest.is_empty() {
                Value::Null
            } else {
                json!(rest)
            };
            let _ = s.save(&dir);
        }
    }
    server.sessions.insert(sid.to_owned(), s);
}
