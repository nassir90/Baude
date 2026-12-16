//! The waits of the host's chats on other chats (waits_on), followed by the host itself (serverrun's follow_wait and
//! answer_wait): one a chat didn't wait on (start_session's or message_chat's notify) till that chat's turn is over,
//! its answer then sent the chat as a message from that one (reports); and, as the host starts, every wait its last
//! stop cut short, its answer sent the same way. A permission or question the chat waits on its user for is said once
//! (asked), and followed on to its turn's end. Each followed on a thread of its own, once.

use std::{
    collections::BTreeSet,
    sync::{Mutex, Weak},
};

use baude_wire::types as wire;

use crate::meta::WaitOn;

static HOST: Mutex<Option<Weak<crate::ownwatch::ServerLock>>> = Mutex::new(None);
/// The waits followed now: (the waiting chat, the chat it waits on, its key).
static FOLLOWING: Mutex<BTreeSet<(String, String, Option<String>)>> = Mutex::new(BTreeSet::new());

fn followed(sid: &str, w: &WaitOn) -> (String, String, Option<String>) {
    (sid.to_owned(), w.session.clone(), w.key.clone())
}

fn same(a: &WaitOn, b: &WaitOn) -> bool {
    a.session == b.session && a.key == b.key
}

/// Whether a kept wait should still be followed when the host starts: archived/deleting waiters, already-expired
/// waits, and waits whose local target is gone or archived are dropped instead of spawning startup threads that can
/// only time out or pile reports onto archived chats.
fn should_follow_at_start(
    waiter_archived: bool,
    waiter_deleting: bool,
    target_live: bool,
    until: f64,
    now: f64,
) -> bool {
    if waiter_archived || waiter_deleting || !target_live {
        return false;
    }
    !(until > 0.0 && until <= now)
}

/// The host started: every live wait its chats were at as it last stopped followed (they were cut short), once the
/// listener loop is running; stale waits on archived/gone chats or past their deadline are pruned.
pub(crate) fn start(host: &crate::server::Host) {
    *HOST.lock().unwrap() = Some(std::sync::Arc::downgrade(host));
    let to_follow: Vec<(String, WaitOn)> = {
        let mut server = host.lock().unwrap();
        let host_id = server.id().to_owned();
        let dir = server.dir.clone();
        let now = crate::state::now();
        let live_local: BTreeSet<String> = server
            .sessions
            .iter()
            .filter(|(_, s)| !s.meta.archived && s.deleting.is_none())
            .map(|(sid, _)| sid.clone())
            .collect();
        let mut list = Vec::new();
        for (sid, s) in server.sessions.iter_mut() {
            let waiter_archived = s.meta.archived;
            let waiter_deleting = s.deleting.is_some();
            let before = s.meta.waits_on.len();
            s.meta.waits_on.retain(|w| {
                let is_remote = w.host.as_deref().is_some_and(|h| !h.is_empty() && h != host_id);
                let target_live = is_remote || live_local.contains(&w.session);
                should_follow_at_start(waiter_archived, waiter_deleting, target_live, w.until, now)
            });
            if s.meta.waits_on.len() != before {
                let _ = s.save(&dir);
            }
            for w in &s.meta.waits_on {
                list.push((sid.clone(), w.clone()));
            }
        }
        list
    };
    if let Ok(rt) = tokio::runtime::Handle::try_current() {
        // (yield once so serve's accept loop is polling host.sock before follow threads connect to it)
        rt.spawn(async move {
            tokio::task::yield_now().await;
            for (sid, w) in to_follow {
                follow(&sid, w);
            }
        });
    } else {
        for (sid, w) in to_follow {
            follow(&sid, w);
        }
    }
}

/// A wait of sid's agent followed on a thread of its own, unless it is already.
pub(crate) fn follow(sid: &str, w: WaitOn) {
    if !FOLLOWING.lock().unwrap().insert(followed(sid, &w)) {
        return;
    }
    eprintln!("baude-server: {sid}: following its wait on {}", w.session);
    let sid = sid.to_owned();
    let _ = std::thread::Builder::new().name("wait".into()).spawn(move || answer_wait(&sid, w));
}

fn answer_wait(sid: &str, mut w: WaitOn) {
    let key = followed(sid, &w);
    let done = || {
        FOLLOWING.lock().unwrap().remove(&key);
    };
    let Some(socket) = crate::agenttools::socket() else { return done() };
    loop {
        // (as from the waiting chat: what's asked again is from it)
        let mesh = crate::tools::mesh::Mesh::new(Some(sid.to_owned()), Some(socket.clone()), false, None);
        let got = mesh.follow(&w, w.notify && !w.asked);
        let Some(host) = HOST.lock().unwrap().as_ref().and_then(Weak::upgrade) else { return done() };
        let mut server = host.lock().unwrap();
        // (the host stopping (which ended the turn it followed: kept for its next start), or the chat gone, archived, or going)
        if server.stopped
            || server
                .sessions
                .get(sid)
                .is_none_or(|s| s.deleting.is_some() || s.meta.archived)
        {
            drop(server);
            return done();
        }
        let sender = wire::StoredSender {
            kind: if w.kind == crate::meta::WaitKind::Chat {
                wire::StoredSenderKind::Chat
            } else {
                wire::StoredSenderKind::Subagent
            },
            name: w.title.clone(),
            host: got.host.clone().or_else(|| w.host.clone()).or_else(|| Some(server.id().to_owned())),
            host_name: got.host_name.clone(),
            session: Some(w.session.clone()),
            over: got.over,
            ..Default::default()
        };
        if got.asking {
            // (said once, then followed on to its turn's end)
            w.asked = true;
            let dir = server.dir.clone();
            if let Some(s) = server.sessions.get_mut(sid) {
                let kept = w.clone();
                s.meta.waits_on.retain(|x| !same(x, &kept));
                s.meta.waits_on.push(kept);
                let _ = s.save(&dir);
            }
            crate::reports::add(&mut server, sid, &got.text, sender, None);
            drop(server);
            continue;
        }
        let dir = server.dir.clone();
        let Some(s) = server.sessions.get_mut(sid) else { return done() };
        s.meta.waits_on.retain(|x| !same(x, &w));
        if w.notify {
            let _ = s.save(&dir);
            crate::reports::add(&mut server, sid, &got.text, sender, None);
        } else {
            // (a wait its own call was at, cut short by the host's stop: held for it, what the call would have given,
            // till a head sends it or drops it; its agent isn't woken for it)
            let call = if w.kind == crate::meta::WaitKind::Chat { "message_chat" } else { "start_session" };
            let told = crate::wording::say_with(
                "held_answer.told",
                &[("call", call.into()), ("session", w.session.as_str().into()), ("answer", got.text.as_str().into())],
            );
            // (the same sender, as a held message names it: the wire's Sender, its fields the same)
            let sender: Option<wire::Sender> = serde_json::to_value(&sender).ok().and_then(|v| serde_json::from_value(v).ok());
            s.meta.held.push(wire::HeldMessage {
                id: crate::state::new_id(),
                text: Some(told),
                shown: Some(got.text.clone()),
                sender: Some(sender),
                at: Some(Some(crate::state::number(crate::state::now()))),
            });
            let _ = s.save(&dir);
        }
        server.dirty = true;
        eprintln!("baude-server: {sid}: the answer of {} to be sent it", w.session);
        drop(server);
        return done();
    }
}

/// Whether the host follows this wait of sid's now.
fn is_followed(sid: &str, w: &WaitOn) -> bool {
    FOLLOWING.lock().unwrap().contains(&followed(sid, w))
}

/// A turn of sid's over (or its agent gone otherwise than by the host's stop): its agent's own waits let go of (its
/// calls are over), but those the host follows and those it's to be sent (notify): serverrun's drop_waits.
pub(crate) fn drop_waits(sid: &str, waits: &mut Vec<WaitOn>) -> bool {
    let before = waits.len();
    waits.retain(|w| w.notify || is_followed(sid, w));
    waits.len() != before
}

#[cfg(test)]
mod tests {
    use super::should_follow_at_start;

    #[test]
    fn start_prunes_archived_expired_and_dead_local_waits() {
        let now = 1_000.0;
        assert!(!should_follow_at_start(true, false, true, now + 60.0, now));
        assert!(!should_follow_at_start(false, true, true, now + 60.0, now));
        assert!(!should_follow_at_start(false, false, false, now + 60.0, now));
        assert!(!should_follow_at_start(false, false, true, now - 1.0, now));
        assert!(!should_follow_at_start(false, false, true, now, now));
        assert!(should_follow_at_start(false, false, true, now + 60.0, now));
        assert!(should_follow_at_start(false, false, true, 0.0, now));
    }
}
