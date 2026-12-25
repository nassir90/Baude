//! `voice:lost-answer:CASE` (#743): a message its host took whose answer was lost on the way (scenes/lossy.sh drops it,
//! and the connection, and stays away a while), typed and sent as a person does. chat: to the open chat; queued: while
//! its agent's at a turn; ask: a reply from an ask's own box; meta: Meta's first message, its chat started with it;
//! restart: to the open chat, the app restarted while its host's away (what it keeps, taken up again); joined: queued
//! behind another, both given to its agent as one while the host's away (FAKE_STEP_S: its turn over by then); deleted:
//! queued, and deleted before its answer's known to be lost; closed (no lossy.sh): a reply taken up after a restart, its ask
//! gone, its words then in its chat's box; quit: a second one written behind it, and the app quit while its host's away;
//! cancel (LOSS=lost), cancel-queued: cancelled while its host's away, then back in the box and nowhere else;
//! cancel-quit: cancel-queued, and the app quit at once (then AGAIN's again-cancelled: out of its host's queue all the
//! same); again: the app started after quit (AGAIN), both sent. Shown sent the whole time, said to be unconfirmed while
//! its host's away, never back in the box, and there once after. Each says what it saw on stderr, "lost-answer CASE
//! passed" last; the window while the host's away is drawn beside the snapshot (its name and -away).

use std::time::{Duration, Instant};

use gpui::{AsyncWindowContext, Context, WeakEntity, Window};

use client_core::history::ChatBlock;

use super::Shell;

const WORDS: &str = "Buy oat milk";
const BEHIND: &str = "And bread";
/// What a slow machine may take over what a step usually does.
const MORE: Duration = Duration::from_secs(30);

/// How long it's to stay so, for what comes after it (sent again, shown twice) to be seen.
const HELD: Duration = Duration::from_secs(3);

/// At least this long let go by, then on till it's been ok for HELD (or MORE): what's so then is the caller's to check.
async fn till(owner: &WeakEntity<Shell>, cx: &mut AsyncWindowContext, least: u64, mut ok: impl FnMut(&mut Shell, &mut Context<Shell>) -> bool) {
    let (from, least) = (Instant::now(), Duration::from_millis(least));
    let mut since = None;
    loop {
        cx.background_executor().timer(Duration::from_millis(50)).await;
        let past = from.elapsed();
        since = owner.update(cx, &mut ok).unwrap_or(true).then(|| since.unwrap_or(past));
        if past >= least + MORE || past >= least && since.is_some_and(|since| past - since >= HELD) {
            return;
        }
    }
}

impl Shell {
    pub(super) fn scene_lost_answer(&mut self, case: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let _undone = frontend_gpui::snapshot::Undone::new();
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            if case == "again-cancelled" {
                let look = |s: &mut Shell, cx: &mut Context<Shell>| {
                    (s.view.selected_chat.as_ref().is_some_and(|c| s.network.client(&c.host).is_some()), s.scene_drawn(cx))
                };
                till(&owner, cx, 14000, |s, cx| { let (there, drawn) = look(s, cx); there && !drawn.is_empty() }).await;
                let (there, drawn) = owner.update(cx, look).unwrap();
                assert!(there, "its host's back");
                assert!(!drawn.is_empty() && !drawn.iter().any(|t| t.contains(WORDS)), "{drawn:?}");
                return eprintln!("lost-answer again-cancelled passed: {drawn:?}");
            }
            if case == "again" {
                let (from, mut last) = (Instant::now(), None);
                let want = (String::new(), 1, 1, None);
                let (least, mut changed) = (Duration::from_secs(16), from);
                while from.elapsed() < least || (last.as_ref() != Some(&want) || changed.elapsed() < HELD) && from.elapsed() < least + MORE {
                    let now = owner.update(cx, |s, cx| {
                        let drawn = s.scene_drawn(cx);
                        // (after what was there before, once that's come)
                        assert!(drawn.len() <= 2 || drawn[0] != WORDS, "{drawn:?}");
                        // (its host named, though it hasn't been heard from since the app started)
                        if let Some(said) = s.scene_unanswered() { assert!(said.contains("studio"), "{said}"); }
                        let times = |words: &str| drawn.iter().filter(|t| *t == words).count();
                        (s.composer.read(cx).value().to_string(), times(WORDS), times(BEHIND), s.scene_unanswered())
                    }).unwrap();
                    if last.as_ref() != Some(&now) {
                        eprintln!("lost-answer again: {} ms: box {:?}, shown {} and {} times, {:?}", from.elapsed().as_millis(), now.0, now.1, now.2, now.3);
                        (last, changed) = (Some(now), Instant::now());
                    }
                    wait(cx, 50).await;
                }
                assert_eq!(last.unwrap(), want);
                return eprintln!("lost-answer again passed");
            }
            if case == "removed" {
                use client_core::{resend::{SentTo, Unanswered}, state::HostItem};
                let files = || {
                    let folder = std::path::PathBuf::from(std::env::var_os("XDG_STATE_HOME").expect("scenes.sh's")).join("baude/unsent");
                    std::fs::read_dir(folder).into_iter().flatten().count()
                };
                let away = |s: &mut Shell, name: &str, cx: &mut Context<Shell>| {
                    let path = Some(format!("/tmp/baude-scene-no-{name}.sock"));
                    let nowhere = client_core::wire::types::Where { via: client_core::wire::types::WhereVia::Unix, path, ..Default::default() };
                    let _inside = s.runtime.enter();
                    let host = s.network.add(nowhere, true).expect("listed");
                    let to = |chat: &str| SentTo::Chat(HostItem { host: host.clone(), id: chat.into() });
                    let kept = |id: &str, text: &str, cancelled| Unanswered { id: id.into(), to: to("chat"), text: text.into(), queued: cancelled, chat: None, files: Vec::new(), named: "den".into(), cancelled, after: None };
                    s.resume_unanswered(vec![kept("m1", WORDS, false), kept("m2", BEHIND, false), kept("m3", "", true)], cx);
                    host
                };
                // (a window closed on them first, the app going on: BaudeInternal#762's review)
                let closed = owner.update(cx, |s, cx| { let host = away(s, "closed", cx); s.send_unsent(); host }).unwrap();
                till(&owner, cx, 500, |_, _| files() == 3).await;
                let kept = files();
                let _ = owner.update(cx, |s, _| s.network.remove(&closed));
                till(&owner, cx, 500, |_, _| files() == 0).await;
                eprintln!("lost-answer removed: a window closed first: {kept} files, and {} once its host's removed", files());
                assert_eq!((kept, files()), (3, 0));
                let host = owner.update(cx, |s, cx| away(s, "host", cx)).unwrap();
                let look = |s: &mut Shell, _: &mut Context<Shell>| (s.outbox.iter().count(), s.network.read(|app| app.unanswered.len()));
                till(&owner, cx, 500, |s, cx| (look(s, cx), files()) == ((2, 2), 1)).await;
                let before = owner.update(cx, look).unwrap();
                eprintln!("lost-answer removed: {} on their way, {} unconfirmed, {} files", before.0, before.1, files());
                assert_eq!((before, files()), ((2, 2), 1));
                let _ = owner.update(cx, |s, cx| {
                    s.area.overlays.push(super::area::Overlay::Alert { id: "mesh-remove", heading: String::new(), body: None, choices: vec![], action: super::area::AlertAction::RemoveHost { key: host } });
                    let at = s.area.overlays.len() - 1;
                    s.alert_answered(at, "remove", cx);
                });
                till(&owner, cx, 1000, |s, cx| (look(s, cx), files()) == ((0, 0), 0)).await;
                let after = owner.update(cx, look).unwrap();
                let left = files();
                // (as the app quits)
                let _ = owner.update(cx, |s, _| s.send_unsent());
                wait(cx, 500).await;
                eprintln!("lost-answer removed: its host removed: {} on their way, {} unconfirmed, {left} files, and {} once it's quit", after.0, after.1, files());
                assert_eq!((after, left, files()), ((0, 0), 0, 0));
                return eprintln!("lost-answer removed passed");
            }
            let busy = matches!(case.as_str(), "queued" | "joined" | "deleted" | "cancel-queued" | "cancel-quit");
            let mut calm = 0;
            while calm < 5 {
                wait(cx, 100).await;
                let ready = owner.update(cx, |s, _| if case == "ask" {
                    s.inbox_inputs.open.as_ref().is_some_and(|a| s.inbox_inputs.writes.contains_key(a))
                } else if case == "meta" {
                    s.frame.local.as_ref().is_some_and(|h| s.network.client(h).is_some())
                } else { s.history_key.is_some() && !s.shown.is_empty() && s.chat_busy() == busy }).unwrap_or(false);
                calm = if ready { calm + 1 } else { 0 };
            }
            if case == "closed" {
                let _ = owner.update(cx, |s, cx| {
                    let chat = s.view.selected_chat.clone().unwrap();
                    let to = client_core::restart::SentTo::Ask(client_core::state::HostItem { host: chat.host.clone(), id: "gone".into() });
                    let kept = client_core::restart::Unanswered { id: "aaaaaaaa-0000-4000-8000-000000000009".into(), to, text: WORDS.into(), queued: false, chat: Some(chat), files: Vec::new(), named: String::new(), cancelled: false, after: None };
                    s.resume_unanswered(vec![kept], cx);
                });
                till(&owner, cx, 3000, |s, cx| s.composer.read(cx).value().as_ref() == WORDS).await;
                let boxed = owner.update(cx, |s, cx| s.composer.read(cx).value().to_string()).unwrap();
                assert_eq!(boxed, WORDS);
                return eprintln!("lost-answer closed passed: its words are in the chat's box");
            }
            let meta = case == "meta";
            let ask = (case == "ask").then(|| {
                owner.update(cx, |s, _| s.inbox_inputs.open.clone()).unwrap().expect("an ask open in the Inbox")
            });
            if case == "joined" {
                let _ = owner.update_in(cx, |s, window, cx| {
                    s.composer.update(cx, |i, cx| i.set_value("And bread", window, cx));
                    s.send(window, cx);
                });
                wait(cx, 700).await;
            }
            let _ = owner.update_in(cx, |s, window, cx| match &ask {
                Some(ask) => {
                    let input = s.inbox_inputs.writes.get(ask).cloned().expect("its box");
                    input.update(cx, |i, cx| i.set_value(WORDS, window, cx));
                    s.send_reply(&input, ask.clone(), window, cx);
                }
                None if meta => {
                    s.voice.drawer = true;
                    s.meta.input.update(cx, |i, cx| i.set_value(WORDS, window, cx));
                    s.meta_send(window, cx);
                }
                None => {
                    s.composer.update(cx, |i, cx| i.set_value(WORDS, window, cx));
                    s.send(window, cx);
                }
            });
            let sent = Instant::now();
            if case == "quit" {
                // (before the connection's known to be lost: with its host away nothing's sent)
                wait(cx, 50).await;
                let _ = owner.update_in(cx, |s, window, cx| {
                    s.composer.update(cx, |i, cx| i.set_value(BEHIND, window, cx));
                    s.send(window, cx);
                    assert_eq!(s.outbox.iter().count(), 2);
                });
            }
            if case == "deleted" {
                wait(cx, 100).await;
                let _ = owner.update(cx, |s, cx| {
                    let (chat, m) = (s.view.selected_chat.clone().unwrap(), s.outbox.iter().next().expect("on its way"));
                    assert!(m.going());
                    let id = m.id.clone();
                    s.queue_change(chat, super::QueueChange::Drop(id), cx);
                });
            }
            // (what the person sees: how often it's shown, what's in the box, and whether it's said to be unconfirmed)
            let look = |s: &mut Shell, cx: &mut Context<Shell>| {
                let (boxed, shown, said) = match &ask {
                    Some(ask) => {
                        let boxed = s.inbox_inputs.writes.get(ask).map(|i| i.read(cx).value().to_string()).unwrap_or_default();
                        let going = s.unanswered_replies(ask);
                        let kept = s.network.read(|app| app.hosts.remotes.get(&ask.host).into_iter().flat_map(|r| &r.inbox)
                            .filter(|a| a.id == ask.id).flat_map(|a| a.comments.iter().flatten()).filter(|c| c.text == WORDS).count());
                        (boxed, going.len() + kept, going.first().map(|(_, _, said)| said.why.clone()))
                    }
                    None if meta => {
                        let said = s.meta.blocks.iter().chain(&s.outgoing_meta_blocks()).filter(|b| matches!(b.as_ref(), ChatBlock::User(t) if *t == WORDS)).count();
                        // (one that starts its chat: shown by the page itself till the chat's there)
                        let first = usize::from(s.meta.starting && said == 0 && s.outgoing_meta() == Some(WORDS));
                        let going = s.network.read(|app| !app.unanswered.is_empty()).then(|| "unanswered".to_owned());
                        (s.meta.input.read(cx).value().to_string(), said + first, going)
                    }
                    None => {
                        let shown = s.scene_drawn(cx).iter().filter(|t| t.contains(WORDS)).count();
                        (s.composer.read(cx).value().to_string(), shown, s.scene_unanswered())
                    }
                };
                (boxed, shown, said)
            };
            let (mut last, mut away, mut confirmed) = (None, false, None);
            let least = Duration::from_secs(if case == "joined" { 26 } else { 12 });
            let deleted = case == "deleted";
            let unsent = |s: &mut Shell, _: &mut Context<Shell>| s.outbox.iter().filter(|m| !m.arrived()).count();
            let mut changed = sent;
            loop {
                // (over once it's confirmed, and stays so; on a slow machine that may be after least)
                let over = away != deleted
                    && last.as_ref().is_some_and(|(_, shown, said): &(String, usize, Option<String>)| *shown == usize::from(!deleted) && said.is_none())
                    && owner.update(cx, unsent).unwrap() == 0;
                if sent.elapsed() >= least + MORE || over && sent.elapsed() >= least && changed.elapsed() >= HELD {
                    break;
                }
                let now = owner.update(cx, look).unwrap();
                if last.as_ref() != Some(&now) {
                    eprintln!("lost-answer {case}: {} ms: box {:?}, shown {} times, {:?}", sent.elapsed().as_millis(), now.0, now.1, now.2);
                    assert_eq!(now.0, "", "back in the box");
                    (last, changed) = (Some(now.clone()), Instant::now());
                }
                if now.2.is_some() && !away {
                    away = true;
                    assert_eq!(now.1, 1);
                    wait(cx, 300).await;
                    let _ = cx.update(|window, cx| {
                        window.draw(cx).clear(cx);
                        let to = std::env::args().skip_while(|a| a != "--snapshot").nth(1);
                        if let (Some(to), Ok(image)) = (to, frontend_gpui::snapshot::image(window)) {
                            let _ = image.save(to.replace(".png", "-away.png"));
                        }
                    });
                    if case.starts_with("cancel") {
                        let _ = owner.update(cx, |s, cx| {
                            let id = s.outbox.iter().find_map(|m| s.unanswered(m)?.cancel).expect("Cancel under it");
                            s.cancel_unanswered(&id, cx);
                        });
                        if case == "cancel-quit" {
                            eprintln!("lost-answer cancel-quit passed: quit as it's cancelled");
                            let _ = cx.update(|_, cx| cx.quit());
                            return;
                        }
                        wait(cx, 300).await;
                        let now = owner.update(cx, look).unwrap();
                        eprintln!("lost-answer {case}: cancelled: box {:?}, shown {} times", now.0, now.1);
                        till(&owner, cx, 9000, |s, _| s.view.selected_chat.as_ref().is_some_and(|c| s.network.client(&c.host).is_some())).await;
                        let now = owner.update(cx, look).unwrap();
                        let queued = owner.update(cx, |s, _| s.network.read(|app| client_core::queue::queued(app, s.view.selected_chat.as_ref().unwrap()))).unwrap();
                        assert!(owner.update(cx, |s, _| s.view.selected_chat.as_ref().is_some_and(|c| s.network.client(&c.host).is_some())).unwrap(), "its host's back");
                        assert_eq!((now.0.as_str(), now.1, now.2), (WORDS, 0, None));
                        assert!(!queued.iter().any(|m| m.text == WORDS), "{queued:?}");
                        return eprintln!("lost-answer {case} passed");
                    }
                    if case == "quit" {
                        wait(cx, 300).await;
                        eprintln!("lost-answer quit passed: quit {} ms after it was sent", sent.elapsed().as_millis());
                        let _ = cx.update(|_, cx| cx.quit());
                        return;
                    }
                    if case == "restart" {
                        let _ = owner.update(cx, |s, cx| {
                            let mut kept = client_core::restart::RestartDrafts::default();
                            s.keep_unsent(&mut kept);
                            let kept = kept.finish(Vec::new());
                            assert!(kept.drafts.is_empty() && kept.unanswered.len() == 1, "{kept:?}");
                            s.outbox = Default::default();
                            s.resume_unanswered(kept.unanswered, cx);
                        });
                    }
                }
                if away && now.2.is_none() { confirmed.get_or_insert(sent.elapsed().as_millis()); }
                wait(cx, 50).await;
            }
            let (_, shown, said) = last.unwrap();
            assert!(away != deleted, "its answer wasn't lost");
            assert_eq!((shown, said), (usize::from(!deleted), None));
            assert_eq!(owner.update(cx, unsent).unwrap(), 0);
            eprintln!("lost-answer {case} passed: confirmed {} ms after it was sent", confirmed.unwrap_or_default());
        }).detach();
    }

    /// What's said under a message shown in the open chat, if one's unconfirmed.
    fn scene_unanswered(&self) -> Option<String> {
        self.outbox.iter().find_map(|m| self.unanswered(m)).map(|u| u.why)
    }
}
