//! A dictation kept over the app's own restart (BaudeInternal#773), with the draft it's written in: the microphone comes
//! back on by itself in the same chat, only where its person left it on and only as they'd see it. That is: after a
//! restart the app did itself (an update, a rebuilt program, ☰ → Restart Baude: what restart_onto keeps; an app quit and
//! opened again keeps nothing), within DictationState::SOON of going down, and in that chat's box, in sight.
use super::*;
use client_core::restart::DictationState;

impl Shell {
    /// As the app goes down: a chat's box dictated into given its last words, and what's to go on there. A dictation
    /// stopped already gives its last words too, and doesn't go on. Meta's box and an Inbox or Feedback one aren't kept
    /// over a restart (outgoing.rs), nor is a chat's own window (its words are its chat's draft): none goes on there.
    pub(in crate::shell) fn keep_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<DictationState> {
        if self.voice.dictating_meta || self.voice.draft_target.is_some() || !self.voice.dictation.as_ref().is_some_and(|d| d.recording()) {
            // (the last restart's, its chat not back yet: the next process's to go on with)
            return self.voice.resuming.take();
        }
        let dictation = self.voice.dictation.take()?;
        let (on, hands_free, paused) = (dictation.listening(), dictation.is_hands_free(), dictation.mic_muted());
        let owner = self.voice.dictation_owner.clone();
        self.float_voice(false, cx);
        self.voice.clear_dictation();
        // (the box looked at since may be another chat's: its words are its own chat's)
        if owner != self.box_key() {
            let words = dictation.rendered().to_owned();
            let words = dictation.finish(&words);
            self.drafts.insert(owner.clone()?, words.into());
            self.carried_children.insert(owner?);
            return None;
        }
        let current = self.composer.read(cx).value();
        let words = dictation.finish(&current);
        if words != current.as_ref() {
            self.composer.update(cx, |input, cx| input.set_transcript(words, window, cx));
            self.draft_typed(None, cx);
        }
        let chat = owner.filter(|_| on && self.active_frame.is_none())?;
        Some(DictationState { chat, hands_free, paused, at: client_core::rt::now() })
    }

    /// A dictation kept: gone on with once its chat's box is back, as kept.
    pub(in crate::shell) fn resume_dictation(&mut self, kept: DictationState, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.resuming = Some(kept);
        cx.spawn_in(window, async move |weak, cx| {
            while weak.update_in(cx, |this, window, cx| this.resume_waits(window, cx)).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
        })
        .detach();
    }

    /// Looked at till it's begun, or isn't to be: whether to look again.
    fn resume_waits(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(kept) = &self.voice.resuming else { return false };
        // (its panes, laid out as they were: the one with the keys has them)
        let laid = self.restoring.as_ref().is_none_or(|r| r.begun());
        let here = self.box_key();
        let left = laid && here.as_ref().is_some_and(|chat| *chat != kept.chat);
        if left || !kept.due(client_core::rt::now()) || self.voice.dictation.is_some() || self.voice.call.is_some() {
            self.voice.resuming = None;
            return false;
        }
        // (its draft in the box first, and the box in sight: its microphone's the sign it's on)
        let ready = laid && here.is_some() && self.current().is_some() && !self.pending
            && self.host_draft_open() && self.draft_put.is_none()
            && self.active_frame.is_none() && self.aside.is_none() && !self.view.inbox_open && self.chat_tab_shown();
        if !ready {
            return true;
        }
        let Some(kept) = self.voice.resuming.take() else { return false };
        self.voice.epoch += 1;
        self.voice.clear_dictation();
        let draft = self.composer.read(cx).value();
        self.voice.dictation = Some(baude_voice::Dictation::resumed(&draft, kept.hands_free, kept.paused));
        self.voice.dictation_owner = Some(kept.chat);
        self.focus_box = true;
        // (its models and microphone looked for there, and said if they can't be had, as for any dictation)
        self.watch_dictation(self.composer.clone(), window, cx);
        cx.notify();
        false
    }
}
