//! A dictation kept over the app's own restart (BaudeInternal#773), with the draft it's written in: the microphone comes
//! back on by itself in the same chat, only where its person left it on and only as they'd see it. That is: after a
//! restart the app did itself (☰ → Restart Baude, Update, or an automatic one, which waits for a pause: dictation_holds;
//! an app quit and opened again keeps nothing), within DictationState::SOON of going down, and in that chat's box, in
//! sight.
use super::*;
use client_core::restart::DictationState;

/// A window's dictation as the app goes down.
#[derive(Default)]
pub(in crate::shell) struct Held {
    /// What the next process goes on with, where it'll have the box.
    pub kept: Option<DictationState>,
    /// What this one goes on with if the restart doesn't go: whatever chat's box it was in.
    here: Option<Going>,
}

struct Going {
    chat: Option<HostItem>,
    hands_free: bool,
    paused: bool,
}

impl Shell {
    /// As the app goes down: a chat's box dictated into given its last words, and what's to go on there. A dictation
    /// stopped already gives its last words too, and doesn't go on. Boxes a restart doesn't bring back don't go on in
    /// the next process: Meta's, an Inbox or Feedback one (outgoing.rs), a chat not started yet, a chat's own window
    /// (its words are its chat's draft).
    pub(in crate::shell) fn hold_dictation(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Held {
        if self.voice.dictating_meta || self.voice.draft_target.is_some() || !self.voice.dictation.as_ref().is_some_and(|d| d.recording()) {
            // (the last restart's, its chat not back yet: the next process's to go on with)
            return Held { kept: self.voice.resuming.take(), here: None };
        }
        let Some(dictation) = self.voice.dictation.take() else { return Held::default() };
        let (on, hands_free, paused) = (dictation.listening(), dictation.is_hands_free(), dictation.mic_muted());
        let chat = self.voice.dictation_owner.clone();
        self.float_voice(false, cx);
        self.voice.clear_dictation();
        // (the box looked at since is another chat's: its words are its own chat's)
        if chat != self.box_key() {
            let words = dictation.rendered().to_owned();
            let words = dictation.finish(&words);
            if let Some(chat) = chat {
                self.drafts.insert(chat.clone(), words.into());
                self.carried_children.insert(chat);
            }
            return Held::default();
        }
        let current = self.composer.read(cx).value();
        let words = dictation.finish(&current);
        if words != current.as_ref() {
            self.composer.update(cx, |input, cx| input.set_transcript(words, window, cx));
            self.draft_typed(None, cx);
        }
        if !on {
            return Held::default();
        }
        let kept = chat.clone().filter(|_| self.active_frame.is_none())
            .map(|chat| DictationState { chat, hands_free, paused, at: client_core::rt::now() });
        Held { kept, here: Some(Going { chat, hands_free, paused }) }
    }

    /// The restart didn't go: what was being dictated goes on.
    pub(in crate::shell) fn dictation_stays(&mut self, held: Held, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(going) = held.here {
            // (the box as it is, its last words in: not its host's draft from before them)
            self.carried_children.extend(going.chat.clone());
            self.dictate_on(going, window, cx);
        } else if let Some(kept) = held.kept {
            self.resume_dictation(kept, window, cx);
        }
    }

    /// A restart's dictation: gone on with once its chat's box is back, as kept.
    pub(in crate::shell) fn resume_dictation(&mut self, kept: DictationState, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.resuming = Some(kept);
        cx.spawn_in(window, async move |weak, cx| {
            while weak.update_in(cx, |this, window, cx| this.resume_waits(window, cx)).unwrap_or(false) {
                cx.background_executor().timer(Duration::from_millis(50)).await;
            }
        })
        .detach();
    }

    /// The open chat's box in this window, with nothing over it: a microphone that comes on by itself is seen there.
    fn box_in_sight(&self) -> bool {
        self.active_frame.is_none() && self.aside.is_none() && !self.view.inbox_open && self.chat_tab_shown()
            && self.area.overlays.is_empty() && self.lightbox.is_none()
    }

    /// Whether a dictation here keeps an automatic restart waiting. One in a chat's box in sight does only while its
    /// person speaks or words are still to come, as it goes on by itself after (a microphone can be left on all day).
    /// One a restart would end does till it's stopped.
    pub(in crate::shell) fn dictation_holds(&self) -> bool {
        /// Nobody speaking for this long: a pause, not a breath, as what's said while the app's down isn't heard.
        const PAUSE: Duration = Duration::from_secs(5);
        let Some(dictation) = &self.voice.dictation else { return false };
        let comes_back = !self.voice.dictating_meta && self.voice.draft_target.is_none()
            && self.voice.dictation_owner.is_some() && self.voice.dictation_owner == self.box_key()
            && !self.pending && self.box_in_sight();
        !(comes_back && dictation.idle(PAUSE))
    }

    /// Looked at till it's begun, or isn't to be: whether to look again.
    fn resume_waits(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(kept) = &self.voice.resuming else { return false };
        let chat = self.box_key();
        let here = chat.as_ref() == Some(&kept.chat);
        // (another chat opened by now; not while its own pane may still come)
        let left = chat.is_some() && !here && self.restoring.is_none();
        if left || !kept.due(client_core::rt::now()) || self.voice.dictation.is_some() || self.voice.call.is_some() {
            self.voice.resuming = None;
            return false;
        }
        // (its panes laid out and its draft in the box first)
        let ready = here && self.restoring.as_ref().is_none_or(|r| r.begun())
            && self.current().is_some() && !self.pending && self.host_draft_open() && self.draft_put.is_none()
            && self.box_in_sight();
        if !ready {
            return true;
        }
        let Some(DictationState { chat, hands_free, paused, .. }) = self.voice.resuming.take() else { return false };
        self.dictate_on(Going { chat: Some(chat), hands_free, paused }, window, cx);
        false
    }

    /// The open chat's box dictated into with no key held, after what's in it. (Its models and microphone are looked
    /// for there, and said if they can't be had, as for any dictation.)
    fn dictate_on(&mut self, going: Going, window: &mut Window, cx: &mut Context<Self>) {
        self.voice.epoch += 1;
        self.voice.clear_dictation();
        let draft = self.composer.read(cx).value();
        self.voice.dictation = Some(baude_voice::Dictation::resumed(&draft, going.hands_free, going.paused));
        self.voice.dictation_owner = going.chat;
        self.focus_box = true;
        self.watch_dictation(self.composer.clone(), window, cx);
        cx.notify();
    }
}
