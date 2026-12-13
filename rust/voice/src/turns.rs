//! A recognizer segment can end in the middle of a sentence. Keep displaying
//! the hypothesis, and submit only after the caller has stopped continuing it.
use super::{Call, Engine, Event};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::error::TryRecvError;

#[derive(Default)]
pub(super) struct Turns {
    text: String,
    deadline: Option<Instant>,
    decoding: usize,
    // Snapshot the pending permission when speech begins. A new request
    // appearing during the merge window cannot inherit an earlier "approve".
    permission: Option<Option<String>>,
}

fn grace(text: &str) -> Duration {
    let last = text
        .split_whitespace()
        .next_back()
        .unwrap_or_default()
        .trim_end_matches(['.', ',', '?', '!'])
        .to_ascii_lowercase();
    // Incomplete phrases get extra thinking time. Complete commands stay fast.
    let unfinished = text.ends_with([',', ':', '-'])
        || matches!(
            last.as_str(),
            "a" | "an"
                | "the"
                | "and"
                | "or"
                | "but"
                | "so"
                | "because"
                | "if"
                | "then"
                | "when"
                | "that"
                | "which"
                | "to"
                | "from"
                | "of"
                | "for"
                | "with"
                | "in"
                | "on"
                | "is"
                | "are"
                | "was"
                | "using"
                | "different"
                | "another"
                | "like"
                | "um"
                | "uh"
        );
    Duration::from_millis(if unfinished { 850 } else { 260 })
}

impl Turns {
    fn start(&mut self, local: bool) {
        // A slow local decoder can still be finishing the preceding segment.
        // Codex can signal the same onset on both the media and control paths.
        if local {
            self.decoding += 1;
        } else if let Some(deadline) = self.deadline.as_mut() {
            // A noisy remote onset may never produce a transcript. Extend the
            // hold until a delta arrives, without blocking the previous text forever.
            *deadline = Instant::now() + Duration::from_millis(1500);
        }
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
        self.deadline = (!self.text.is_empty()).then(|| now + grace(&self.text));
    }
    fn take(&mut self, now: Instant) -> Option<String> {
        if self.decoding > 0 || now < self.deadline? {
            return None;
        }
        self.deadline = None;
        Some(std::mem::take(&mut self.text))
    }
}

impl Call {
    /// Drain all available audio events before checking the merge deadline.
    /// A pending session creation or send must not lose the next utterance.
    pub fn try_event(
        &mut self,
        pending: bool,
        request: Option<&str>,
    ) -> Result<Event, TryRecvError> {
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
                self.turns.start(self.engine != Engine::Codex);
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
        t.start(true);
        t.finish("the voice mode is using a different", now);
        assert!(t.take(now + Duration::from_millis(650)).is_none());
        t.start(true);
        assert!(t.take(now + Duration::from_secs(3)).is_none());
        assert_eq!(
            t.preview(" model"),
            "the voice mode is using a different model"
        );
        t.finish("model", now + Duration::from_secs(3));
        assert_eq!(
            t.take(now + Duration::from_secs(4)).as_deref(),
            Some("the voice mode is using a different model")
        );
        assert!(t.take(now + Duration::from_secs(5)).is_none());
    }
    #[test]
    fn handles_overlapping_decodes_and_empty_segments() {
        let mut t = Turns::default();
        let now = Instant::now();
        t.start(true);
        t.start(true);
        t.finish("first", now);
        assert!(t.take(now + Duration::from_secs(1)).is_none());
        t.finish("", now);
        assert_eq!(
            t.take(now + Duration::from_millis(300)).as_deref(),
            Some("first")
        );
    }
    #[test]
    fn codex_finals_merge_without_repeating_partial_words() {
        let mut t = Turns::default();
        let now = Instant::now();
        t.start(false);
        t.start(false);
        t.finish("please open", now);
        t.finish("the file", now + Duration::from_millis(120));
        assert!(t.take(now + Duration::from_millis(280)).is_none());
        assert_eq!(
            t.take(now + Duration::from_millis(400)).as_deref(),
            Some("please open the file")
        );
    }
}
