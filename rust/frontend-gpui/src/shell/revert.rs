//! A message of yours taken back (pre-Sayonara's UserTurn revert, windowdrafts.revert_to / commit_revert): ⟳ beside
//! it, shown as the pointer's over it, hides it and all after it and puts what it said in the box; Esc puts them back
//! and the box as it was; sending makes the revert (claude's rewind_conversation, its turn stopped if it's running),
//! then, once the chat's cut back, sends what's in the box.

use std::{collections::HashMap, time::Duration};

use client_core::{copy::say, history::ChatBlock, state::HostItem};
use gpui::{Context, Window};

use super::Shell;

/// A revert not sent yet: from which of the shown blocks it hides, the message's uuid, its chat, and the box's text
/// before it (Esc's).
pub(super) struct Reverting {
    /// The message's uuid: what's hidden is it and all after it, wherever it is now (an older page in front moves it).
    pub uuid: String,
    pub chat: HostItem,
    draft: String,
    /// The well it's in (the rewind's answer looked for there, whichever's active by then).
    well: client_core::wells::WellId,
    /// The rewind asked, its answer not in yet: ⟳ and Enter let be meanwhile.
    pub asked: bool,
}

impl Shell {
    /// Your own messages among the shown blocks (not another chat's, said to this one): each one's place, its uuid, what
    /// it said.
    pub(super) fn own_turns(&self) -> HashMap<usize, (String, String)> {
        let uuids = self.history.user_uuids();
        let mut nth = 0;
        let mut out = HashMap::new();
        for (i, block) in self.shown.iter().enumerate() {
            if let ChatBlock::User(text) = block.as_ref() {
                let uuid = uuids.get(nth).cloned().flatten();
                nth += 1;
                if client_core::sender::said_by(text).is_none()
                    && let Some(uuid) = uuid
                {
                    out.insert(i, (uuid, text.clone()));
                }
            }
        }
        out
    }

    /// ⟳ on the message at from: it and what's after it hidden, what it said in the box (the box's text kept for Esc).
    pub(super) fn start_revert(&mut self, _from: usize, uuid: String, text: String, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.view.selected_chat.clone() else { return };
        if self.reverting.as_ref().is_some_and(|r| r.asked) {
            return;
        }
        let draft = match self.reverting.take() {
            Some(was) => was.draft,
            None => self.composer.read(cx).value().to_string(),
        };
        let well = self.active_well();
        self.reverting = Some(Reverting { uuid, chat, draft, well, asked: false });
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

    /// Sending with a revert waiting: claude asked to take the message and all after it back; once the chat's cut back
    /// (its uuid gone), what's in the box sent; said if it isn't within a while. false: none waiting.
    pub(super) fn commit_revert(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(rev) = self.reverting.as_mut() else { return false };
        if rev.asked {
            return true;
        }
        if self.view.selected_chat.as_ref() != Some(&rev.chat) {
            self.reverting = None;
            return false;
        }
        rev.asked = true;
        let (chat, uuid, well) = (rev.chat.clone(), rev.uuid.clone(), rev.well);
        let Some(client) = self.network.client(&chat.host) else {
            self.failure = Some(say("chat_turns.couldnt_revert", &[("why", say("chat_tile.host_away", &[("host", chat.host.as_str().into())]).into())]));
            cx.notify();
            return true;
        };
        let (id, target) = (chat.id.clone(), uuid.clone());
        let task = self.runtime.spawn(async move {
            client
                .control(&id, &client_core::chat::ControlRequest::RewindConversation { target_message_uuid: target, interrupt_if_running: true })
                .await
                .map_err(|e| e.to_string())
        });
        cx.spawn_in(window, async move |weak, cx| {
            let asked = task.await.unwrap_or_else(|e| Err(e.to_string()));
            // (said, and the revert left waiting: Esc puts it back, sending asks again)
            let refused = |weak: &gpui::WeakEntity<Shell>, cx: &mut gpui::AsyncWindowContext, why: String| {
                let _ = weak.update(cx, |this, cx| {
                    this.with_well(well, |this| {
                        if let Some(r) = this.reverting.as_mut().filter(|r| r.uuid == uuid) {
                            r.asked = false;
                        }
                        this.failure = Some(say("chat_turns.couldnt_revert", &[("why", why.into())]));
                    });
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
                            if this.view.selected_chat.as_ref() != Some(&chat) || this.reverting.as_ref().is_none_or(|r| r.uuid != uuid) {
                                return None;
                            }
                            let gone = !this.history.user_uuids().iter().flatten().any(|u| *u == uuid);
                            Some((gone, this.chat_busy()))
                        })
                        .flatten()
                    })
                    .ok()
                    .flatten();
                let Some((gone, busy)) = state else { return };
                if gone && (!busy || tick > 15) {
                    let _ = weak.update_in(cx, |this, window, cx| {
                        let active = this.active_well();
                        if active != well {
                            this.activate_well(well, false, window, cx);
                        }
                        this.reverting = None;
                        this.list.remeasure();
                        this.send(window, cx);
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
