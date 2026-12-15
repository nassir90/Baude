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

/// The host started: every wait its chats were at as it last stopped followed (they were cut short).
pub(crate) fn start(host: &crate::server::Host) {
    *HOST.lock().unwrap() = Some(std::sync::Arc::downgrade(host));
    let server = host.lock().unwrap();
    for (sid, s) in &server.sessions {
        for w in &s.meta.waits_on {
            follow(sid, w.clone());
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
        // (the host stopping (which ended the turn it followed: kept for its next start), or the chat gone or going)
        if server.stopped || server.sessions.get(sid).is_none_or(|s| s.deleting.is_some()) {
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
