//! A message of yours taken back (pre-Sayonara's UserTurn revert, windowdrafts.revert_to / commit_revert): ⟳ beside
//! it, shown as the pointer's over it, hides it and all after it and puts what it said in the box; Esc puts them back
//! and the box as it was; sending makes the revert (claude's rewind_conversation, its turn stopped if it's running),
//! what's sent waiting in the outbox (outgoing.rs) till the chat's cut back.

use std::{rc::Rc, time::{Duration, Instant}};

use client_core::{copy::say, state::HostItem};
use gpui::{Context, Window};

use super::Shell;

/// Keep the current opacity when the pointer reverses direction. GPUI
/// owns this state only while the corresponding message row is rendered.
#[derive(Default)]
pub(super) struct HoverFade {
    pub over: bool,
    from: f32,
    start: Option<Instant>,
}

impl HoverFade {
    const DURATION: Duration = Duration::from_millis(150);

    pub fn sample(&self, now: Instant, reduced: bool) -> (f32, bool) {
        let target = if self.over { 1. } else { 0. };
        if !reduced && let Some(start) = self.start {
            let elapsed = now.saturating_duration_since(start);
            if elapsed < Self::DURATION && self.from != target {
                let left = 1. - elapsed.as_secs_f32() / Self::DURATION.as_secs_f32();
                return (target + (self.from - target) * left * left, true);
            }
        }
        (target, false)
    }

    pub fn set(&mut self, over: bool, now: Instant, reduced: bool) {
        if self.over != over {
            self.from = self.sample(now, reduced).0;
            self.start = (!reduced).then_some(now);
            self.over = over;
        }
    }
}

#[test]
fn revert_hover_eases_reverses_and_stops() {
    let start = Instant::now();
    let mut fade = HoverFade::default();
    assert_eq!(fade.sample(start, false), (0., false));
    fade.set(true, start, false);
    let half = start + Duration::from_millis(75);
    assert_eq!(fade.sample(half, false), (0.75, true));
    assert_eq!(fade.sample(start + HoverFade::DURATION, false), (1., false));
    fade.set(false, half, false);
    assert_eq!(fade.sample(half, false), (0.75, true));
    assert_eq!(fade.sample(half + Duration::from_millis(75), false), (0.1875, true));
    assert_eq!(fade.sample(half + HoverFade::DURATION, false), (0., false));
    fade.set(true, half, true);
    assert_eq!(fade.sample(half, true), (1., false));
}

/// A revert not sent yet: from which of the shown blocks it hides, the message's uuid, its chat, and the box's text
/// before it (Esc's).
pub(super) struct Reverting {
    /// The message's uuid: what's hidden is it and all after it, wherever it is now (an older page in front moves it).
    pub uuid: Rc<str>,
    pub chat: HostItem,
    draft: String,
    /// The well it's in (the rewind's answer looked for there, whichever's active by then).
    well: client_core::wells::WellId,
    /// The rewind asked, its answer not in yet: ⟳ and Enter let be meanwhile.
    pub asked: bool,
}

impl Shell {
    pub(super) fn can_revert(&self) -> bool {
        !client_core::main_menu::active_elsewhere(self.current())
            && !self.reverting.as_ref().is_some_and(|r| r.asked)
    }

    /// ⟳ on the message at from: it and what's after it hidden, what it said in the box (the box's text kept for Esc).
    pub(super) fn start_revert(&mut self, uuid: String, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.view.selected_chat.clone() else { return };
        if !self.can_revert() {
            return;
        }
        let draft = match self.reverting.take() {
            Some(was) => was.draft,
            None => self.composer.read(cx).value().to_string(),
        };
        let well = self.active_well();
        self.reverting = Some(Reverting { uuid: uuid.into(), chat, draft, well, asked: false });
        let composer = self.composer.clone();
        composer.update(cx, |input, cx| {
            input.set_value(text, window, cx);
            input.focus(window, cx);
        });
        self.list.remeasure();
        cx.notify();
    }

    /// Esc on a revert not sent: what it hid shown again, the box as it was. false: none.
    pub(super) fn cancel_revert(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        // (its own chat's only, and not while the rewind's asked)
        if self.reverting.as_ref().is_none_or(|r| r.asked || self.view.selected_chat.as_ref() != Some(&r.chat)) {
            return false;
        }
        let Some(was) = self.reverting.take() else { return false };
        let composer = self.composer.clone();
        composer.update(cx, |input, cx| input.set_value(was.draft, window, cx));
        self.list.remeasure();
        cx.notify();
        true
    }

    /// Sending with a revert waiting: claude asked to take the message and all after it back; what's sent goes once the
    /// chat's cut back (its uuid gone), and back in the box, and why said, if it isn't within a while. false: it
    /// couldn't be asked.
    pub(super) fn commit_revert(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(rev) = self.reverting.as_mut() else { return true };
        if rev.asked {
            return true;
        }
        if self.view.selected_chat.as_ref() != Some(&rev.chat) {
            self.reverting = None;
            return true;
        }
        let (chat, uuid, well) = (rev.chat.clone(), rev.uuid.clone(), rev.well);
        let Some(client) = self.network.client(&chat.host) else {
            self.failure = Some(say("chat_turns.couldnt_revert", &[("why", say("chat_tile.host_away", &[("host", chat.host.as_str().into())]).into())]));
            cx.notify();
            return false;
        };
        // Offline attempts must leave Escape and retry available. Each new
        // preview owns a distinct Rc, even when revisiting the same message.
        rev.asked = true;
        let (id, target) = (chat.id.clone(), uuid.to_string());
        let task = self.runtime.spawn(async move {
            client
                .control(&id, &client_core::chat::ControlRequest::RewindConversation { target_message_uuid: target, interrupt_if_running: true })
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn(async move |weak, cx| {
            let asked = task.await.unwrap_or_else(|e| Err(e.to_string()));
            // (said, and the revert left waiting: Esc puts it back, sending asks again)
            let refused = |weak: &gpui::WeakEntity<Shell>, cx: &mut gpui::AsyncApp, why: String| {
                let _ = weak.update(cx, |this, cx| {
                    this.with_well(well, |this| {
                        let Some(r) = this.reverting.as_mut().filter(|r| Rc::ptr_eq(&r.uuid, &uuid)) else { return };
                        if this.view.selected_chat.as_ref() != Some(&chat) { return; }
                        r.asked = false;
                        this.failure = Some(say("chat_turns.couldnt_revert", &[("why", why.into())]));
                    });
                    this.give_back_waiting(&chat, cx);
                    cx.notify();
                });
            };
            if let Err(why) = asked {
                return refused(&weak, cx, why);
            }
            // (cut back once its history's dropped it (the well that asked, whichever's active now); a turn it stopped
            // given a moment to end, then what's in its box sent)
            for tick in 0..100 {
                cx.background_executor().timer(Duration::from_millis(200)).await;
                let state = weak
                    .update(cx, |this, _| {
                        this.with_well(well, |this| {
                            if this.view.selected_chat.as_ref() != Some(&chat) || this.reverting.as_ref().is_none_or(|r| !Rc::ptr_eq(&r.uuid, &uuid)) {
                                return None;
                            }
                            let gone = !this.history.has_user_turn(&uuid);
                            Some((gone, this.chat_busy()))
                        })
                        .flatten()
                    })
                    .ok()
                    .flatten();
                let Some((gone, busy)) = state else {
                    // (another chat's open there: let go of, what was sent with it kept as its chat's draft)
                    let _ = weak.update(cx, |this, cx| {
                        this.with_well(well, |this| {
                            if this.reverting.as_ref().is_some_and(|r| Rc::ptr_eq(&r.uuid, &uuid)) { this.reverting = None; }
                        });
                        this.give_back_waiting(&chat, cx);
                    });
                    return;
                };
                if gone && (!busy || tick > 15) {
                    let _ = weak.update(cx, |this, cx| {
                        this.with_well(well, |this| {
                            this.reverting = None;
                            this.list.remeasure();
                        });
                        this.pump(&client_core::outbox::To::Chat(chat.clone()), cx);
                        cx.notify();
                    });
                    return;
                }
            }
            refused(&weak, cx, say("host_status.no_answer", &[]));
        })
        .detach();
        true
    }
}
