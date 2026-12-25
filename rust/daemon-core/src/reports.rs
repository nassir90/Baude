//! Messages a chat's host keeps for it from another chat, sent it between its turns: a
//! task's finished run told its Bot, and the answer of a chat it didn't wait on. Kept in its meta
//! (reports) till it's taken, so a restart of the host sends them then; each sent once it's idle, with no permission
//! and no ask of its tasks waiting on it and its subscription neither disabled nor used up, one at a time, oldest
//! first, as a message from its sender. One it can't take: tried again after AGAIN_S.

use baude_wire::types as wire;
use serde_json::json;

use crate::{
    agent_access::Writer,
    server::Server,
    sessions,
    meta::Report,
    state::{new_id, now},
};

const AGAIN_S: f64 = 5.0;
/// A report its chat's refused this long (each try failed since it was kept) is let go of, not tried for ever.
const STUCK_S: f64 = 3600.0;
/// How much of a chat's transcript's end is looked through for reports it's taken already, as the host starts.
const TAKEN_TAIL: u64 = 4 << 20;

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
    add_from(server, sid, text, sender, key, Writer::Host);
}

impl Report {
    pub(crate) fn access(&self, server: &Server, session: &crate::state::Session) -> Result<(), crate::access::Level> {
        self.writer.as_ref().unwrap_or(&Writer::Unknown).check(server, session, false)
    }
}

/// A followed wait keeps the requesting writer through restarts and later delivery.
pub(crate) fn add_from(
    server: &mut Server, sid: &str, text: &str, sender: wire::StoredSender, key: Option<String>, writer: Writer,
) {
    let dir = server.dir.clone();
    let Some(s) = server.sessions.get_mut(sid) else {
        return;
    };
    // (a chat put away is told nothing: what's kept for it would wait there for good)
    if s.meta.archived {
        return;
    }
    let reports = &mut s.meta.reports;
    if let Some(key) = &key {
        reports.retain(|r| r.key.as_ref() != Some(key));
    }
    let sender = tidied(sender);
    // (the same words from the same chat kept already: not kept twice)
    if reports.iter().any(|r| r.writer.as_ref() == Some(&writer) && r.text == text && same_sender(r.sender.as_ref(), Some(&sender))) {
        let _ = s.save(&dir);
        return give(server, sid);
    }
    reports.push(Report {
        writer: Some(writer),
        id: new_id(),
        text: text.to_owned(),
        sender: Some(sender),
        key,
        retry: None,
        at: now(),
    });
    let _ = s.save(&dir);
    server.dirty = true;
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
    // A held report must neither expire as a failed send nor stall later work.
    let Some(r) = s.meta.reports.iter().find(|r| r.access(server, s).is_ok()).cloned() else {
        return;
    };
    // (its subscription out: kept till it's back, as its own queue is; the hour a refused one has begins again then)
    if sessions::queue_paused(&dir, s) {
        if r.retry.is_some()
            && let Some(s) = server.sessions.get_mut(sid)
        {
            s.meta.reports.iter_mut().for_each(|x| x.retry = None);
            let _ = s.save(&dir);
        }
        return;
    }
    if stuck(&r, now()) {
        // (refused for an hour on end: let go of, the next one tried)
        let name = r.sender.as_ref().and_then(|s| s.name.clone()).unwrap_or_else(|| "someone".into());
        eprintln!("baude-server: {sid}: a message from {name} let go of: refused for an hour");
        if let Some(s) = server.sessions.get_mut(sid) {
            s.meta.reports.retain(|x| x.id != r.id);
            let _ = s.save(&dir);
        }
        return give(server, sid);
    }
    if server.stopped.is_set()
        || s.deleting.is_some()
        || s.meta.archived
        || s.busy
        || !s.asks.is_empty()
        || asking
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
            if let Some(first) = s.meta.reports.iter_mut().find(|item| item.id == r.id) {
                if first.retry.is_none() {
                    // From its first refusal on: one that waited its turn an hour isn't let go of on one refusal.
                    first.at = now();
                }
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

/// Whether two senders are the same chat (its session; one with none, the same sender as kept).
fn same_sender(a: Option<&wire::StoredSender>, b: Option<&wire::StoredSender>) -> bool {
    match (a.and_then(|s| s.session.as_deref()), b.and_then(|s| s.session.as_deref())) {
        (Some(x), Some(y)) => x == y,
        _ => a == b,
    }
}

/// Whether a report only says a wait ran out or its chat said nothing: one a host before kept for a notify wait
/// (waits::answer_wait keeps none now).
fn quiet(r: &Report) -> bool {
    [crate::wording::say("held_answer.expired", &[]), crate::wording::say("held_answer.nothing", &[])].contains(&r.text)
}

/// As the host starts: a chat's reports that only say a wait ran out or nothing was said let go of, and each copy of
/// one (its words, from the same chat) after the first; whether any were.
pub(crate) fn tidy(sid: &str, reports: &mut Vec<Report>) -> bool {
    let before = reports.len();
    let mut kept: Vec<Report> = Vec::with_capacity(before);
    for r in reports.drain(..) {
        if quiet(&r) || kept.iter().any(|k| k.writer == r.writer && k.text == r.text && same_sender(k.sender.as_ref(), r.sender.as_ref())) {
            continue;
        }
        kept.push(r);
    }
    *reports = kept;
    let gone = before - reports.len();
    if gone > 0 {
        eprintln!("baude-server: {sid}: {gone} kept message(s) let go of: a wait's running out, or copies");
    }
    gone > 0
}

/// Whether a report's been refused for STUCK_S on end (`at` is its first refusal once it has one).
fn stuck(r: &Report, now: f64) -> bool {
    r.retry.is_some() && r.at > 0.0 && now - r.at > STUCK_S
}

/// As the host starts: a chat's reports it's taken already (in its transcript by id: sent as the host last stopped,
/// before that was kept) let go of, never sent again. Whether any were.
pub(crate) fn drop_taken(s: &mut crate::state::Session, dir: &std::path::Path) -> bool {
    if s.meta.reports.is_empty() {
        return false;
    }
    let Some(tail) = s.transcript(dir).and_then(|p| transcript_tail(&p)) else {
        return false;
    };
    let before = s.meta.reports.len();
    s.meta.reports.retain(|r| !taken(&tail, &r.id));
    s.meta.reports.len() != before
}

/// The last TAKEN_TAIL bytes of a transcript, as text.
fn transcript_tail(path: &std::path::Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut f = std::fs::File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    f.seek(SeekFrom::Start(len.saturating_sub(TAKEN_TAIL))).ok()?;
    let mut bytes = Vec::new();
    f.read_to_end(&mut bytes).ok()?;
    Some(String::from_utf8_lossy(&bytes).into_owned())
}

/// Whether a transcript's text has a message of this id (its "uuid").
fn taken(transcript: &str, id: &str) -> bool {
    !id.is_empty() && (transcript.contains(&format!("\"uuid\":\"{id}\"")) || transcript.contains(&format!("\"uuid\": \"{id}\"")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn report(id: &str, retry: Option<f64>, at: f64) -> Report {
        Report { id: id.into(), text: "t".into(), retry, at, ..Default::default() }
    }

    #[test]
    fn a_report_refused_for_an_hour_is_let_go_of() {
        let now = 10_000.0;
        assert!(stuck(&report("a", Some(now + 5.0), now - STUCK_S - 1.0), now));
        assert!(!stuck(&report("a", Some(now + 5.0), now - 60.0), now), "refused a minute: tried again");
        assert!(!stuck(&report("a", None, now - STUCK_S - 1.0), now), "never refused (its chat busy): kept");
        assert!(!stuck(&report("a", Some(now + 5.0), 0.0), now), "kept before at was: not judged by it");
    }

    #[test]
    fn reports_saying_only_a_wait_ran_out_and_copies_are_let_go_of() {
        let from = |session: &str| Some(wire::StoredSender { name: Some("Baude".into()), session: Some(session.into()), ..Default::default() });
        let r = |id: &str, text: &str, sender: &str| Report { id: id.into(), text: text.into(), sender: from(sender), at: 0.0, ..Default::default() };
        let expired = crate::wording::say("held_answer.expired", &[]);
        let nothing = crate::wording::say("held_answer.nothing", &[]);
        let mut reports = vec![
            r("ran-out", &expired, "bot"),
            r("answer", "Merged #1724.", "bot"),
            r("copy", "Merged #1724.", "bot"),
            r("other-chat", "Merged #1724.", "worker"),
            r("said-nothing", &nothing, "worker"),
            r("old-but-real", "A real answer kept before reports had a time.", "bot"),
        ];
        assert!(tidy("s", &mut reports));
        let ids: Vec<_> = reports.iter().map(|r| r.id.as_str()).collect();
        assert_eq!(ids, ["answer", "other-chat", "old-but-real"], "a real answer kept however old; another chat's the same words kept");
        assert!(!tidy("s", &mut reports), "nothing more");
        // (the orchestrator's 108: 93 of them running out)
        let mut many: Vec<Report> = (0..93).map(|i| r(&format!("x{i}"), &expired, "bot")).collect();
        many.extend((0..8).map(|i| r(&format!("y{i}"), "stale wait replay, ignored", "bot")));
        tidy("s", &mut many);
        assert_eq!(many.len(), 1);
    }

    #[test]
    fn a_report_already_in_the_transcript_is_taken() {
        let t = r#"{"type":"user","uuid":"r1","message":{}}
{"type":"assistant","uuid":"x"}"#;
        assert!(taken(t, "r1"));
        assert!(!taken(t, "r2"));
        assert!(!taken(t, ""));
        assert!(taken(r#"{"uuid": "r3"}"#, "r3"));
    }
}
