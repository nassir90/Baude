//! A recognizer segment can end in the middle of a sentence. Keep displaying
//! the hypothesis, and submit only after the caller has stopped continuing it.
use super::{Call, Engine, Event};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::error::TryRecvError;

#[derive(Default)]
pub(super) struct Turns {
    pub(super) journal: Journal,
    delegated: std::collections::VecDeque<String>,
    text: String,
    deadline: Option<Instant>,
    decoding: usize,
    // Snapshot the pending permission when speech begins. A new request
    // appearing during the merge window cannot inherit an earlier "approve".
    permission: Option<Option<String>>,
    /// Call (Space held, no →): a turn goes only when Space or Enter sends it (send_turn), never on a pause; you say
    /// all of it, then hear the reply. Call → (Shift+Space, and the mic button): sent after a pause, by the same rule
    /// as Dictate → (dictation::send_after).
    manual: bool,
    /// The recognizer's own pause, already waited out when a phrase arrives (local::pause).
    pause: Duration,
    /// Space or Enter pressed for this turn: it goes once its last words are in.
    sending: bool,
    /// That send at once (Space held): Call::take_now tells the head.
    now: bool,
    /// Space down in a Call (Space held, no →): a tap sends the turn, held sends it now.
    key: super::dictation::SendKey,
}

// A handoff already enters the chat through normal submission. Either it
// or the final transcript may arrive first. Hold only the transcript copy,
// never the audio, and drain it when the user ends a call.
#[derive(Default)]
pub(super) struct Journal {
    sink: Option<tokio::sync::mpsc::UnboundedSender<(&'static str, String)>>,
    pending: Option<(Instant, String)>,
    delegated: Option<String>,
    spoken: std::collections::VecDeque<String>,
}

impl Journal {
    fn flush(&mut self) {
        if let Some((_, text)) = self.pending.take()
            && let Some(sink) = &self.sink
        {
            let _ = sink.send(("user", text));
        }
    }

    fn observe(&mut self, event: &Event) {
        if self.sink.is_none() {
            return;
        }
        let key = |s: &str| {
            s.chars()
                .filter(|c| c.is_alphanumeric())
                .flat_map(char::to_lowercase)
                .collect::<String>()
        };
        match event {
            Event::Said(text) => {
                if self
                    .pending
                    .as_ref()
                    .is_some_and(|(_, t)| key(t) == key(text))
                {
                    self.pending = None;
                } else {
                    self.delegated = Some(key(text));
                }
            }
            Event::Transcript(text) if !text.trim().is_empty() => {
                self.flush();
                if self.delegated.take() != Some(key(text)) {
                    self.pending = Some((Instant::now(), text.clone()));
                }
            }
            Event::Caption(text) if !text.trim().is_empty() => {
                self.flush();
                self.delegated = None;
                let text = text.trim().to_owned();
                self.spoken.push_back(text.clone());
                if self.spoken.len() > 32 {
                    self.spoken.pop_front();
                }
                let _ = self.sink.as_ref().unwrap().send(("assistant", text));
            }
            _ => {}
        }
    }

    pub(super) fn already_spoken(&mut self, text: &str) -> bool {
        if let Some(i) = self.spoken.iter().position(|t| t == text.trim()) {
            self.spoken.remove(i);
            return true;
        }
        false
    }
}

impl Drop for Journal {
    fn drop(&mut self) {
        self.flush();
    }
}


impl Turns {
    fn start(&mut self) {
        // A slow local decoder can still be finishing the preceding segment.
        self.decoding += 1;
    }
    fn preview(&self, piece: &str) -> String {
        match (self.text.is_empty(), piece.trim()) {
            (_, "") => self.text.clone(),
            (true, piece) => piece.to_owned(),
            (false, piece) => format!("{} {piece}", self.text),
        }
    }
    fn finish(&mut self, piece: &str, now: Instant) {
        self.decoding = self.decoding.saturating_sub(1);
        self.text = self.preview(piece);
        self.deadline = if self.text.is_empty() {
            // (Space pressed over a phrase that came out as nothing (noise): no send left waiting for the next one)
            if self.decoding == 0 {
                self.sending = false;
            }
            None
        } else if self.manual {
            self.sending.then_some(now)
        } else {
            Some(now + super::dictation::send_after(&self.text, self.pause))
        };
    }
    /// Space or Enter: this turn sent once its last words are in (`now`: at once, Space held).
    fn send(&mut self, now: bool) {
        if self.text.is_empty() && self.decoding == 0 {
            return;
        }
        self.sending = true;
        self.now = now;
        if !self.text.is_empty() {
            self.deadline = Some(Instant::now());
        }
    }
    fn take(&mut self, now: Instant) -> Option<String> {
        if self.decoding > 0 || now < self.deadline? {
            return None;
        }
        self.deadline = None;
        self.sending = false;
        Some(std::mem::take(&mut self.text))
    }
}

impl Call {
    /// Call (Space held, no →): turns sent by Space or Enter only. Call → (the default): after a pause. Realtime
    /// calls take turns themselves either way.
    pub fn set_manual(&mut self, manual: bool) {
        self.turns.manual = manual;
        self.turns.pause = super::local::pause(self.input == super::picker::Input::Streaming);
    }

    /// Whether Space and Enter send this call's turns (Call, not Call →, and not realtime).
    pub fn manual(&self) -> bool {
        self.turns.manual && self.engine != Engine::Codex
    }

    /// Enter: the turn sent once its last words are in.
    pub fn send_turn(&mut self) {
        self.turns.send(false);
    }

    /// Space down (`now`: Shift+Space): what letting it go does is release_send's.
    pub fn press_send(&mut self, now: bool) {
        self.turns.key.press(now);
    }

    /// Space let go, if it was down for this call: held past dictation.hold.send, the turn sent (queued if the
    /// chat's at a turn); Shift+Space, sent now; let go before, nothing.
    pub fn release_send(&mut self) -> Option<super::SendHold> {
        let hold = self.turns.key.release()?;
        match hold {
            super::SendHold::Queue => self.turns.send(false),
            super::SendHold::Now => self.turns.send(true),
            super::SendHold::Nothing => {}
        }
        Some(hold)
    }

    /// The chip while Space is held in a Call (as dictation's): its label, sweep, and how far it's grown out.
    pub fn send_hint(&self) -> Option<(&'static str, f32, f32)> {
        self.turns.key.hint()
    }

    /// Whether the turn just given (Event::Said) goes at once: Space held. Sent by the queued message's own Send
    /// now, as dictation's is.
    pub fn take_now(&mut self) -> bool {
        std::mem::take(&mut self.turns.now)
    }

    pub fn record_to(&mut self, sink: tokio::sync::mpsc::UnboundedSender<(&'static str, String)>) {
        if self.engine == Engine::Codex {
            self.turns.journal.sink = Some(sink);
        }
    }

    /// Drain all available audio events before checking the merge deadline.
    /// A pending session creation or send must not lose the next utterance.
    pub fn try_event(
        &mut self,
        pending: bool,
        request: Option<&str>,
    ) -> Result<Event, TryRecvError> {
        // V3 owns endpointing. Its captions must not enter the local
        // recognizer's merge queue or hold up a native handoff.
        if self.engine == Engine::Codex {
            if !pending && let Some(text) = self.turns.delegated.pop_front() {
                return Ok(Event::Said(text));
            }
            let journal = &mut self.turns.journal;
            if journal
                .pending
                .as_ref()
                .is_some_and(|(at, _)| at.elapsed() >= Duration::from_millis(400))
            {
                journal.flush();
            }
            let event = self.events.try_recv()?;
            journal.observe(&event);
            return match event {
                event @ (Event::SpeechStarted | Event::Partial(_)) => {
                    self.turns
                        .permission
                        .get_or_insert_with(|| request.map(str::to_owned));
                    Ok(event)
                }
                Event::Transcript(text) => {
                    let original = self.turns.permission.take().flatten();
                    if super::decision(&text).is_some()
                        && original.is_some()
                        && original.as_deref() == request
                        && !pending
                    {
                        Ok(Event::Said(text))
                    } else {
                        Ok(Event::Transcript(text))
                    }
                }
                Event::Said(text) if pending => {
                    self.turns.delegated.push_back(text);
                    Err(TryRecvError::Empty)
                }
                other => Ok(other),
            };
        }
        let event = self.events.try_recv();
        if matches!(
            &event,
            Ok(Event::SpeechStarted | Event::Partial(_) | Event::Said(_))
        ) {
            self.turns
                .permission
                .get_or_insert_with(|| request.map(str::to_owned));
        }
        match event {
            Ok(Event::SpeechStarted) => {
                self.turns.start();
                Ok(Event::SpeechStarted)
            }
            Ok(Event::Partial(text)) => {
                self.turns.decoding = self.turns.decoding.max(1);
                Ok(Event::Partial(self.turns.preview(&text)))
            }
            Ok(Event::Said(text)) => {
                self.turns.finish(&text, Instant::now());
                if self.turns.text.is_empty() && self.turns.decoding == 0 {
                    self.turns.permission = None;
                }
                Ok(Event::Partial(self.turns.text.clone()))
            }
            Err(TryRecvError::Empty) if !pending => {
                let text = self.turns.take(Instant::now()).ok_or(TryRecvError::Empty)?;
                let permission = self.turns.permission.take().flatten();
                if super::decision(&text).is_some() && permission.as_deref() != request {
                    return Ok(Event::Partial(String::new()));
                }
                Ok(Event::Said(text))
            }
            other => other,
        }
    }

    /// The host has begun a new user turn, including a previously queued one.
    pub fn user_turn(&mut self) {
        if self.turns.decoding == 0 && self.turns.text.is_empty() {
            self.resume()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn journal_records_dialogue_once_and_does_not_replay_audio() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let mut journal = Journal::default();
        journal.sink = Some(tx);
        journal.observe(&Event::Partial("Hi".into()));
        assert!(rx.try_recv().is_err());
        journal.observe(&Event::Transcript("Hello".into()));
        journal.observe(&Event::Caption(" Hi there!".into()));
        assert_eq!(rx.try_recv().unwrap(), ("user", "Hello".into()));
        assert_eq!(rx.try_recv().unwrap(), ("assistant", "Hi there!".into()));
        assert!(journal.already_spoken("Hi there!"));
        assert!(!journal.already_spoken("Hi there!"));
        for native_first in [true, false] {
            let mut events = [
                Event::Said("Switch please".into()),
                Event::Transcript("Switch, please.".into()),
            ];
            if !native_first {
                events.reverse();
            }
            for event in events {
                journal.observe(&event);
            }
            journal.flush();
            assert!(rx.try_recv().is_err());
        }
        journal.observe(&Event::Transcript("Last words".into()));
        drop(journal);
        assert_eq!(rx.try_recv().unwrap(), ("user", "Last words".into()));
    }

    #[test]
    fn pending_sends_hold_the_next_turn_and_permissions_never_transfer() {
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let (speak, _) = tokio::sync::mpsc::unbounded_channel();
        let mut call = Call {
            engine: Engine::Pocket,
            input: super::super::picker::Input::Streaming,
            speak,
            events,
            output: Default::default(),
            turns: Default::default(),
            narration: Default::default(),
        };
        for (text, request) in [("continue", None), ("approve request", Some("old"))] {
            tx.send(Event::SpeechStarted).unwrap();
            tx.send(Event::Said(text.into())).unwrap();
            assert!(matches!(
                call.try_event(true, request),
                Ok(Event::SpeechStarted)
            ));
            assert!(matches!(
                call.try_event(true, request),
                Ok(Event::Partial(_))
            ));
            call.turns.deadline = Some(Instant::now());
            assert!(matches!(
                call.try_event(true, request),
                Err(TryRecvError::Empty)
            ));
            let event = call.try_event(false, Some("new")).unwrap();
            if request.is_none() {
                assert!(matches!(event,Event::Said(t) if t==text))
            } else {
                assert!(matches!(event,Event::Partial(t) if t.is_empty()))
            }
            assert!(matches!(
                call.try_event(false, None),
                Err(TryRecvError::Empty)
            ));
        }
    }

    #[test]
    fn joins_continuations_even_when_decoding_exceeds_grace() {
        let now = Instant::now();
        let mut t = Turns::default();
        t.start();
        t.finish("the voice mode is using a different", now);
        assert!(t.take(now + Duration::from_millis(650)).is_none());
        t.start();
        assert!(t.take(now + Duration::from_secs(3)).is_none());
        assert_eq!(
            t.preview(" model"),
            "the voice mode is using a different model"
        );
        t.finish("model", now + Duration::from_secs(3));
        let wait = super::super::dictation::send_after("model", Duration::ZERO);
        assert!(t.take(now + Duration::from_secs(3) + wait / 2).is_none());
        assert_eq!(
            t.take(now + Duration::from_secs(3) + wait).as_deref(),
            Some("the voice mode is using a different model")
        );
        assert!(t.take(now + Duration::from_secs(30)).is_none());
    }
    #[test]
    fn handles_overlapping_decodes_and_empty_segments() {
        let mut t = Turns::default();
        let now = Instant::now();
        t.start();
        t.start();
        t.finish("first", now);
        assert!(t.take(now + Duration::from_secs(1)).is_none());
        t.finish("", now);
        assert_eq!(
            t.take(now + Duration::from_secs(9)).as_deref(),
            Some("first")
        );
    }
    #[test]
    fn a_manual_turn_goes_only_when_sent() {
        let now = Instant::now();
        let mut t = Turns { manual: true, ..Default::default() };
        t.start();
        t.finish("I think we should", now);
        // (however long the pause, nothing goes)
        assert!(t.take(now + Duration::from_secs(60)).is_none());
        t.start();
        t.finish("rewrite the parser.", now + Duration::from_secs(61));
        assert!(t.take(now + Duration::from_secs(120)).is_none());
        // Space or Enter: it goes, all of it.
        t.send(false);
        assert_eq!(t.take(Instant::now()).as_deref(), Some("I think we should rewrite the parser."));
        assert!(!t.now);
        // Sent while its last words are still being decoded: it goes once they're in.
        t.start();
        t.send(true);
        assert!(t.take(Instant::now()).is_none());
        let later = Instant::now();
        t.finish("ship it", later);
        assert_eq!(t.take(later).as_deref(), Some("ship it"));
        assert!(t.now);
        // Space over a phrase that comes out as nothing (noise): the next one still waits to be sent.
        t.start();
        t.send(false);
        t.finish("", later);
        t.start();
        t.finish("later words", later);
        assert!(t.take(later + Duration::from_secs(60)).is_none());
        t.text.clear();
        // Nothing said: Space sends nothing, and the next phrase waits to be sent.
        t.now = false;
        t.send(false);
        t.start();
        t.finish("next", later);
        assert!(t.take(later + Duration::from_secs(60)).is_none());
    }

    #[test]
    fn call_arrow_waits_as_dictate_arrow_does() {
        let now = Instant::now();
        let mut t = Turns::default();
        for (text, ending) in [("send it.", "finished"), ("fix the", "unfinished")] {
            t.start();
            t.finish(text, now);
            let wait = super::super::dictation::send_after(text, Duration::ZERO);
            assert!(t.take(now + wait - Duration::from_millis(1)).is_none(), "{ending}");
            assert_eq!(t.take(now + wait).as_deref(), Some(text));
        }
    }

    #[test]
    fn realtime_captions_never_become_chat_sends() {
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let (speak, _) = tokio::sync::mpsc::unbounded_channel();
        let mut call = Call {
            engine: Engine::Codex,
            input: super::super::picker::Input::Streaming,
            speak,
            events,
            output: Default::default(),
            turns: Default::default(),
            narration: Default::default(),
        };
        tx.send(Event::Partial("How".into())).unwrap();
        tx.send(Event::Transcript("How are you?".into())).unwrap();
        assert!(matches!(call.try_event(false, None), Ok(Event::Partial(_))));
        assert!(matches!(
            call.try_event(false, None),
            Ok(Event::Transcript(_))
        ));
        assert!(call.turns.deadline.is_none());
        assert_eq!(call.turns.decoding, 0);
        tx.send(Event::Said("check the branch".into())).unwrap();
        assert!(matches!(
            call.try_event(true, None),
            Err(TryRecvError::Empty)
        ));
        assert!(
            matches!(call.try_event(false, None), Ok(Event::Said(t)) if t == "check the branch")
        );
        assert!(matches!(
            call.try_event(false, None),
            Err(TryRecvError::Empty)
        ));
        for current in [Some("new"), Some("old")] {
            tx.send(Event::SpeechStarted).unwrap();
            tx.send(Event::Transcript("approve request".into()))
                .unwrap();
            call.try_event(false, Some("old")).unwrap();
            assert_eq!(
                matches!(call.try_event(false, current), Ok(Event::Said(_))),
                current == Some("old")
            );
        }
    }
}
