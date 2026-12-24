//! `voice:lost-answer:CASE` (#743): a message its host took whose answer was lost on the way (scenes/lossy.sh drops it,
//! and the connection, and stays away a while), typed and sent as a person does. chat: to the open chat; queued: while
//! its agent's at a turn; ask: a reply from an ask's own box. Shown sent the whole time, said to be unconfirmed while
//! its host's away, never back in the box, and there once after. Each says what it saw on stderr, "lost-answer CASE
//! passed" last; the window while the host's away is drawn beside the snapshot (its name and -away).

use std::time::{Duration, Instant};

use gpui::{Context, Window};

use super::Shell;

const WORDS: &str = "Buy oat milk";

impl Shell {
    pub(super) fn scene_lost_answer(&mut self, case: String, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |owner, cx| {
            let wait = |cx: &gpui::AsyncWindowContext, ms| cx.background_executor().timer(Duration::from_millis(ms));
            let busy = case == "queued";
            let mut calm = 0;
            while calm < 5 {
                wait(cx, 100).await;
                let ready = owner.update(cx, |s, _| s.history_key.is_some() && !s.shown.is_empty() && s.chat_busy() == busy).unwrap_or(false);
                calm = if ready { calm + 1 } else { 0 };
            }
            let ask = (case == "ask").then(|| {
                owner.update(cx, |s, _| s.inbox_inputs.open.clone()).unwrap().expect("an ask open in the Inbox")
            });
            let _ = owner.update_in(cx, |s, window, cx| match &ask {
                Some(ask) => {
                    let input = s.inbox_inputs.writes.get(ask).cloned().expect("its box");
                    input.update(cx, |i, cx| i.set_value(WORDS, window, cx));
                    s.send_reply(&input, ask.clone(), window, cx);
                }
                None => {
                    s.composer.update(cx, |i, cx| i.set_value(WORDS, window, cx));
                    s.send(window, cx);
                }
            });
            let sent = Instant::now();
            // (what the person sees: how often it's shown, what's in the box, and whether it's said to be unconfirmed)
            let look = |s: &mut Shell, cx: &mut Context<Shell>| {
                let (boxed, shown, said) = match &ask {
                    Some(ask) => {
                        let boxed = s.inbox_inputs.writes.get(ask).map(|i| i.read(cx).value().to_string()).unwrap_or_default();
                        let going = s.unanswered_replies(ask);
                        let kept = s.network.read(|app| app.hosts.remotes.get(&ask.host).into_iter().flat_map(|r| &r.inbox)
                            .filter(|a| a.id == ask.id).flat_map(|a| a.comments.iter().flatten()).filter(|c| c.text == WORDS).count());
                        (boxed, going.len() + kept, going.first().map(|(_, why)| why.clone()))
                    }
                    None => {
                        let shown = s.scene_drawn(cx).iter().filter(|t| *t == WORDS).count();
                        (s.composer.read(cx).value().to_string(), shown, s.scene_unanswered(cx))
                    }
                };
                (boxed, shown, said)
            };
            let (mut last, mut away, mut confirmed) = (None, false, None);
            while sent.elapsed() < Duration::from_secs(12) {
                let now = owner.update(cx, look).unwrap();
                if last.as_ref() != Some(&now) {
                    eprintln!("lost-answer {case}: {} ms: box {:?}, shown {} times, {:?}", sent.elapsed().as_millis(), now.0, now.1, now.2);
                    assert_eq!(now.0, "", "back in the box");
                    last = Some(now.clone());
                }
                if now.2.is_some() && !away {
                    away = true;
                    assert_eq!(now.1, 1);
                    wait(cx, 300).await;
                    let _ = cx.update(|window, cx| {
                        window.draw(cx).clear(cx);
                        let to = std::env::args().skip_while(|a| a != "--snapshot").nth(1);
                        if let (Some(to), Ok(image)) = (to, super::snapshot_image(window)) {
                            let _ = image.save(to.replace(".png", "-away.png"));
                        }
                    });
                }
                if away && now.2.is_none() { confirmed.get_or_insert(sent.elapsed().as_millis()); }
                wait(cx, 50).await;
            }
            let (_, shown, said) = last.unwrap();
            assert!(away, "its answer wasn't lost");
            assert_eq!((shown, said), (1, None));
            assert_eq!(owner.update(cx, |s, _| s.outbox.iter().filter(|m| !m.arrived()).count()).unwrap(), 0);
            eprintln!("lost-answer {case} passed: confirmed {} ms after it was sent", confirmed.unwrap_or_default());
        }).detach();
    }

    /// What's said under a message shown in the open chat, if one's unconfirmed.
    fn scene_unanswered(&mut self, cx: &mut Context<Self>) -> Option<String> {
        self.outgoing_shown(&[], cx).0.into_iter().find_map(|m| m.unanswered)
    }
}
