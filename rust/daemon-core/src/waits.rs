//! The waits of the host's chats on other chats (waits_on), followed by the host itself (serverrun's follow_wait and
//! answer_wait): one a chat didn't wait on (start_session's or message_chat's notify) till that chat's turn is over,
//! its answer then sent the chat as a message from that one (reports); and, as the host starts, every wait its last
//! stop cut short, its answer sent the same way. A permission or question the chat waits on its user for is said once
//! (asked), and followed on to its turn's end. Each followed on a thread of its own, once.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, Weak},
};

use baude_wire::types as wire;

use crate::{meta::WaitOn, tools::client::Channel};

static HOST: Mutex<Option<Weak<crate::ownwatch::ServerLock>>> = Mutex::new(None);
/// Match the persisted registration, including the target host.
type FollowKey = (String, Option<String>, String, Option<String>);
static FOLLOWING: Mutex<BTreeMap<FollowKey, Arc<Subscription>>> = Mutex::new(BTreeMap::new());

/// One attachment per registration. Closing it wakes a blocked read. A
/// replacement that arrives during connection setup also prevents reattach.
pub(crate) struct Subscription(Mutex<Option<Weak<Channel>>>);

impl Subscription {
    fn new() -> Arc<Self> {
        Arc::new(Self(Mutex::new(Some(Weak::new()))))
    }

    pub(crate) fn attach(&self, channel: &Arc<Channel>) -> bool {
        let mut slot = self.0.lock().unwrap();
        let Some(active) = slot.as_mut() else { return false };
        *active = Arc::downgrade(channel);
        true
    }

    pub(crate) fn cancelled(&self) -> bool {
        self.0.lock().unwrap().is_none()
    }

    fn cancel(&self) {
        if let Some(channel) = self.0.lock().unwrap().take().and_then(|weak| weak.upgrade()) {
            channel.shutdown();
        }
    }
}

/// A cancelled wait or a replacement owned by a synchronous call has
/// no new follower. Wake the old one so it releases its slot.
pub(crate) fn cancel(sid: &str, w: &WaitOn) {
    if let Some(active) = FOLLOWING.lock().unwrap().get(&followed(sid, w)) {
        active.cancel();
    }
}

/// How long a notify wait is kept for (meshtools' NOTIFY_S): when it was made is its until less this.
const NOTIFY_S: f64 = 86400.0;
/// A notify wait made longer ago than this isn't taken up as the host starts: what it waited on is long answered, or
/// its waiter's long moved on (a day of them, replayed at once, woke a Bot fifteen times: 2026-12-17).
const RESUME_MAX_S: f64 = 6.0 * 3600.0;
/// A notify wait a host kept that didn't follow it (followed unset: one made before waits.rs) is taken up only if it
/// was made this recently (one in flight as the host's updated onto this).
const UNFOLLOWED_GRACE_S: f64 = 600.0;

fn followed(sid: &str, w: &WaitOn) -> FollowKey {
    (sid.to_owned(), w.host.clone(), w.session.clone(), w.key.clone())
}

/// The same wait (sessions.rs's too): on the same chat of the same host, by the same key.
fn same(a: &WaitOn, b: &WaitOn) -> bool {
    a.session == b.session && a.host == b.host && a.key == b.key
}

/// When a notify wait was made (its until less NOTIFY_S), if it says.
fn made_at(w: &WaitOn) -> Option<f64> {
    (w.notify && w.until > 0.0).then(|| w.until - NOTIFY_S)
}

/// A waiter's waits as the host starts, kept to be taken up: those keep_at_start keeps (should_follow_at_start's,
/// target_live saying whether each one's chat's there), but of its notify waits none a host before waits.rs kept
/// and never followed, none made more than RESUME_MAX_S ago, and only the latest on each chat (its highest offset).
fn kept_at_start(
    waits: Vec<WaitOn>,
    waiter_archived: bool,
    waiter_deleting: bool,
    target_live: impl Fn(&WaitOn) -> bool,
    now: f64,
) -> Vec<WaitOn> {
    let mut kept: Vec<WaitOn> = waits
        .into_iter()
        .filter(|w| should_follow_at_start(waiter_archived, waiter_deleting, target_live(w), w.until, now))
        .filter(|w| {
            !w.notify
                || made_at(w).is_none_or(|made| {
                    now - made <= RESUME_MAX_S && (w.followed || now - made <= UNFOLLOWED_GRACE_S)
                })
        })
        .collect();
    // (of a waiter's notify waits on one chat, only its latest: never a stack of old turns, each one's answer sent)
    let latest = |w: &WaitOn, all: &[WaitOn]| {
        !all.iter().any(|o| {
            o.notify
                && o.session == w.session
                && o.host == w.host
                && (o.offset, o.until) > (w.offset, w.until)
        })
    };
    let all = kept.clone();
    kept.retain(|w| !w.notify || latest(w, &all));
    kept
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
            let target_live = |w: &WaitOn| {
                let is_remote = w.host.as_deref().is_some_and(|h| !h.is_empty() && h != host_id);
                is_remote || live_local.contains(&w.session)
            };
            let kept = kept_at_start(std::mem::take(&mut s.meta.waits_on), waiter_archived, waiter_deleting, target_live, now);
            s.meta.waits_on = kept;
            // (its reports sent as the host last stopped, before that was kept: never sent again)
            let mut reports_taken = crate::reports::drop_taken(s, &dir);
            // (and those that only say a wait ran out or nothing was said, and copies; an archived chat's none:
            // BaudeInternal, 2026-12-17)
            if s.meta.archived && !s.meta.reports.is_empty() {
                s.meta.reports.clear();
                reports_taken = true;
            }
            reports_taken |= crate::reports::tidy(sid, &mut s.meta.reports);
            if s.meta.waits_on.len() != before || reports_taken {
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
                follow_as(&sid, w, true);
            }
        });
    } else {
        for (sid, w) in to_follow {
            follow_as(&sid, w, true);
        }
    }
}

/// A wait of sid's agent followed on a thread of its own, unless it is already.
pub(crate) fn follow(sid: &str, w: WaitOn) {
    follow_as(sid, w, false);
}

/// follow's; resumed: taken up again as the host started (one whose chat's had a later turn since is dropped).
fn follow_as(sid: &str, w: WaitOn, resumed: bool) {
    let key = followed(sid, &w);
    let watch = Subscription::new();
    let mut following = FOLLOWING.lock().unwrap();
    if let Some(active) = following.get_mut(&key) {
        // A delayed startup scan must never replace a new registration.
        if !resumed {
            std::mem::replace(active, watch).cancel();
        }
        return;
    }
    following.insert(key.clone(), watch.clone());
    eprintln!("baude-server: {sid}: following its wait on {}", w.session);
    let sid = sid.to_owned();
    if std::thread::Builder::new().name("wait".into()).spawn(move || answer_wait(&sid, w, resumed, watch)).is_err() {
        following.remove(&key);
    }
}

fn answer_wait(sid: &str, mut w: WaitOn, mut resumed: bool, mut watch: Arc<Subscription>) {
    let key = followed(sid, &w);
    let done = || {
        FOLLOWING.lock().unwrap().remove(&key);
    };
    let Some(socket) = crate::agenttools::socket() else { return done() };
    let mut replaced = false;
    loop {
        // (as from the waiting chat: what's asked again is from it)
        let mesh = crate::tools::mesh::Mesh::new(Some(sid.to_owned()), Some(socket.clone()), false, None);
        let got = mesh.follow(&w, w.notify && !w.asked, resumed, replaced, watch.clone());
        let Some(host) = HOST.lock().unwrap().as_ref().and_then(Weak::upgrade) else { return done() };
        let mut server = host.lock().unwrap();
        // (the host stopping (which ended the turn it followed: kept for its next start), or the chat gone, archived, or going)
        if server.stopped
            || server
                .sessions
                .get(sid)
                .is_none_or(|s| s.deleting.is_some() || s.meta.archived)
        {
            return done();
        }
        // A result (including expiry) belongs only to its own attachment.
        // Re-read every field and start over on the same thread if replaced.
        let Some(current) = server.sessions[sid].meta.waits_on.iter().find(|other| same(other, &w)) else {
            return done();
        };
        if watch.cancelled() || current != &w {
            if !current.notify {
                return done();
            }
            w = current.clone();
            watch = FOLLOWING.lock().unwrap()[&key].clone();
            resumed = false;
            replaced = true;
            continue;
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
            crate::reports::add_from(&mut server, sid, &got.text, sender, None,
                w.writer.clone().unwrap_or(crate::agent_access::Writer::Unknown));
            drop(server);
            continue;
        }
        let dir = server.dir.clone();
        let Some(s) = server.sessions.get_mut(sid) else { return done() };
        s.meta.waits_on.retain(|x| !same(x, &w));
        if got.superseded {
            // (taken up again as the host started, its chat's had a later turn since: let go of, nothing sent)
            let _ = s.save(&dir);
            eprintln!("baude-server: {sid}: its wait on {} let go of: that chat has moved on since", w.session);
            return done();
        }
        if w.notify && got.quiet {
            // (ran out, or ended saying nothing: nothing told a chat that didn't wait on it)
            let _ = s.save(&dir);
            eprintln!("baude-server: {sid}: its wait on {} over: {}", w.session, got.text);
            return done();
        } else if w.notify {
            let _ = s.save(&dir);
            crate::reports::add_from(&mut server, sid, &got.text, sender, None,
                w.writer.clone().unwrap_or(crate::agent_access::Writer::Unknown));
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
        // Clear the guard before unlocking so a new registration is followed.
        return done();
    }
}

/// Whether the host follows this wait of sid's now.
fn is_followed(sid: &str, w: &WaitOn) -> bool {
    FOLLOWING.lock().unwrap().get(&followed(sid, w)).is_some_and(|watch| !watch.cancelled())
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
    use super::*;

    fn notify(session: &str, offset: i64, made: f64, followed: bool) -> WaitOn {
        WaitOn {
            session: session.into(),
            kind: crate::meta::WaitKind::Chat,
            offset,
            until: made + NOTIFY_S,
            notify: true,
            key: Some(format!("{session}-{offset}")),
            followed,
            ..Default::default()
        }
    }

    fn kept(waits: Vec<WaitOn>, now: f64) -> Vec<(String, i64)> {
        kept_at_start(waits, false, false, |_| true, now).into_iter().map(|w| (w.session, w.offset)).collect()
    }

    /// The replay storm (2026-12-17): a day of notify waits a host before waits.rs kept and never followed, each on
    /// the same chat at an older offset, all taken up as the host was updated, each old answer sent at once.
    #[test]
    fn a_host_updated_never_replays_a_day_of_old_waits() {
        let now = 1_000_000.0;
        let legacy: Vec<WaitOn> = (0..15).map(|i| notify("58bcb1b3", i * 1000, now - 20_000.0 + f64::from(i as i32) * 600.0, false)).collect();
        assert_eq!(kept(legacy, now), vec![], "none of them taken up");
    }

    #[test]
    fn an_unfollowed_wait_made_moments_ago_is_still_taken_up() {
        let now = 1_000_000.0;
        assert_eq!(kept(vec![notify("a", 5, now - 120.0, false)], now), vec![("a".into(), 5)]);
        assert_eq!(kept(vec![notify("a", 5, now - UNFOLLOWED_GRACE_S - 1.0, false)], now), vec![]);
    }

    #[test]
    fn a_followed_wait_is_taken_up_unless_it_was_made_long_ago() {
        let now = 1_000_000.0;
        assert_eq!(kept(vec![notify("a", 5, now - 3600.0, true)], now), vec![("a".into(), 5)]);
        assert_eq!(kept(vec![notify("a", 5, now - RESUME_MAX_S - 1.0, true)], now), vec![]);
    }

    #[test]
    fn of_a_waiters_waits_on_one_chat_only_the_latest_is_taken_up() {
        let now = 1_000_000.0;
        let mut on_b = notify("b", 7, now - 60.0, true);
        on_b.host = Some("other-host".into());
        let got = kept(
            vec![notify("a", 5, now - 300.0, true), notify("a", 900, now - 60.0, true), notify("a", 300, now - 120.0, true), on_b],
            now,
        );
        assert_eq!(got, vec![("a".into(), 900), ("b".into(), 7)]);
    }

    #[test]
    fn its_own_calls_waits_are_kept_as_they_were() {
        let now = 1_000_000.0;
        let own = WaitOn { session: "a".into(), offset: 3, until: now + 60.0, notify: false, ..Default::default() };
        let old_own = WaitOn { session: "a".into(), offset: 2, until: 0.0, notify: false, ..Default::default() };
        assert_eq!(kept(vec![own, old_own], now), vec![("a".into(), 3), ("a".into(), 2)]);
    }

    #[test]
    fn the_same_wait_is_on_the_same_host() {
        let a = notify("a", 1, 0.0, true);
        let mut elsewhere = a.clone();
        elsewhere.host = Some("h2".into());
        assert!(same(&a, &a.clone()));
        assert!(!same(&a, &elsewhere));
    }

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
