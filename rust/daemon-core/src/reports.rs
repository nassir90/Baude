//! Messages a chat's host keeps for it from another chat (baudelib/hostreports.py), sent it between its turns: a
//! task's finished run told its Bot, and (meshtools' notify) the answer of a chat it didn't wait on. Kept in its meta
//! (reports) till it's taken, so a restart of the host sends them then; each sent once it's idle, with no permission
//! and no ask of its tasks waiting on it and its subscription not disabled, one at a time, oldest first, as a message from its sender. One it can't
//! take: tried again after AGAIN_S.

use baude_wire::types as wire;
use serde_json::json;

use crate::{
    server::Server,
    sessions,
    meta::Report,
    state::{new_id, now},
};

const AGAIN_S: f64 = 5.0;

/// A sender as it's kept: each of its texts tidied (120 characters at most), a blank one left out.
fn tidied(s: wire::StoredSender) -> wire::StoredSender {
    let tidy = |t: Option<String>| t.filter(|t| !t.trim().is_empty()).map(|t| crate::state::tidy(&t, 120));
    wire::StoredSender {
        name: tidy(s.name),
        host: tidy(s.host),
        host_name: tidy(s.host_name),
        session: tidy(s.session),
        bot: tidy(s.bot),
        task: tidy(s.task),
        task_name: tidy(s.task_name),
        run: tidy(s.run),
        ..s
    }
}

/// text kept for the chat sid, from sender, and sent if it's idle. key: one kept with the same key replaced.
pub(crate) fn add(server: &mut Server, sid: &str, text: &str, sender: wire::StoredSender, key: Option<String>) {
    let dir = server.dir.clone();
    let Some(s) = server.sessions.get_mut(sid) else {
        return;
    };
    let reports = &mut s.meta.reports;
    if let Some(key) = &key {
        reports.retain(|r| r.key.as_ref() != Some(key));
    }
    reports.push(Report {
        id: new_id(),
        text: text.to_owned(),
        sender: Some(tidied(sender)),
        key,
        retry: None,
    });
    let _ = s.save(&dir);
    give(server, sid);
}

/// Each chat's next report sent it, if it can take one now (the watch comes by again for the rest).
pub(crate) fn deliver(server: &mut Server) {
    let sids: Vec<String> = server
        .sessions
        .iter()
        .filter(|(_, s)| !s.meta.reports.is_empty())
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
    let Some(r) = s.meta.reports.first().cloned() else {
        return;
    };
    if server.stopped
        || s.deleting.is_some()
        || s.meta.archived
        || s.busy
        || !s.asks.is_empty()
        || asking
        // (its subscription disabled: kept till it's back, as its own queue is)
        || sessions::subscription_off(&s.meta)
        || r.retry.unwrap_or(0.0) > now()
    {
        return;
    }
    let value =
        json!({"type": "user", "uuid": r.id, "message": {"role": "user", "content": r.text}});
    let sender: Option<wire::Sender> = r.sender.as_ref().map(crate::state::from_json);
    let sent = sessions::take_input(server, sid, value, sender);
    let Some(mut s) = server.sessions.remove(sid) else {
        return;
    };
    match sent {
        Err(e) => {
            if r.retry.is_none() {
                let name = r.sender.as_ref().map_or("someone", |s| s.name.as_deref().unwrap_or("someone"));
                eprintln!("baude-server: {sid}: a message from {name} not taken yet: {e}");
            }
            if let Some(first) = s.meta.reports.first_mut() {
                first.retry = Some(now() + AGAIN_S);
                first.id = new_id();
            }
        }
        Ok(()) => {
            s.meta.reports.retain(|x| x.id != r.id);
            let _ = s.save(&dir);
        }
    }
    server.sessions.insert(sid.to_owned(), s);
}
