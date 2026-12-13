//! One microphone stream per dictation session. No reply audio or chat control.
use super::*;
use std::sync::mpsc as channel;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum SpaceAction {
    Draft(String),
    Send(String),
    Call,
    Configure,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tier {
    Tap,
    Dictate,
    Call,
    Configure,
}

const DICTATE: u128 = 190;
const CALL: u128 = 850;
const CONFIGURE: u128 = 1650;

fn tier(elapsed: Duration) -> Tier {
    match elapsed.as_millis() {
        CONFIGURE.. => Tier::Configure,
        CALL.. => Tier::Call,
        DICTATE.. => Tier::Dictate,
        _ => Tier::Tap,
    }
}

/// Keep capture closed until release so choosing a call or opening settings
/// never starts a competing recognizer. Use the actual key-up time even if
/// the next UI tick is delayed.
pub struct Dictation {
    input: picker::Input,
    input_only: bool,
    edited_chars: usize,
    received: Arc<std::sync::atomic::AtomicBool>,
    release: Option<channel::Sender<()>>,
    released: Option<Tier>,
    events: Option<UnboundedReceiver<Event>>,
    started: Instant,
    prefix: String,
    rendered: String,
    closing: Option<(Instant, f32)>,
    pub expansion: f32,
    pub preview: Preview,
    pub label: &'static str,
    /// Linear sweep to the next tier, sampled with the hint on each UI tick.
    pub fill: f32,
}
impl Dictation {
    pub fn press(input: picker::Input) -> Self {
        Self {
            input,
            input_only: false,
            edited_chars: 0,
            received: Default::default(),
            release: None,
            released: None,
            events: None,
            started: Instant::now(),
            prefix: String::new(),
            rendered: String::new(),
            closing: None,
            expansion: 0.,
            preview: Preview::default(),
            label: "",
            fill: 0.,
        }
    }
    /// Freeze a real held-key hint for desktop screenshot scenes. No audio devices.
    pub fn scene(state: &str) -> Option<Self> {
        let millis = match state {
            "hold-dictate" => 400,
            "hold-call" => 1100,
            "hold-settings" => 1800,
            _ => return None,
        };
        let mut gesture = Self::press(picker::Input::Streaming);
        gesture.started -= Duration::from_millis(millis);
        let _ = gesture.poll();
        Some(gesture)
    }

    /// A cancelled hold's pending UI timer must never poll a subsequent hold.
    pub fn started(&self) -> Instant {
        self.started
    }

    pub fn visible(&self) -> bool {
        self.events.is_some()
            || self
                .released
                .unwrap_or_else(|| self.level(self.started.elapsed()))
                != Tier::Tap
    }
    pub fn receiving(&self) -> bool {
        self.release.is_some() && self.received.load(Ordering::Relaxed)
    }

    pub fn recording(&self) -> bool {
        self.events.is_some()
    }

    /// Retire taps before the next keydown, even if it arrives before the
    /// next animation frame. The native editor already inserted the space.
    pub fn key_up(slot: &mut Option<Self>) -> bool {
        let Some(d) = slot else {
            return false;
        };
        if !d.recording() {
            d.release();
            if !d.visible() {
                *slot = None;
                return false;
            }
        }
        true
    }

    /// A second Space interrupts dictation. Only a natural endpoint may send.
    pub fn release(&mut self) {
        if let Some(stop) = self.release.take() {
            let _ = stop.send(());
        } else if self.released.is_none() {
            self.released = Some(self.level(self.started.elapsed()));
            self.closing = Some((Instant::now(), self.expansion));
        }
    }
    fn begin(&mut self) -> Result<()> {
        let (release, end) = channel::channel();
        let (tx, events) = mpsc::unbounded_channel();
        let input = self.input;
        let received = self.received.clone();
        std::thread::Builder::new()
            .name("baude-dictation".into())
            .spawn(move || {
                if let Err(e) = record(input, end, &tx, received) {
                    let _ = tx.send(Event::Failed(format!("{e:#}")));
                }
            })?;
        self.events = Some(events);
        self.release = Some(release);
        Ok(())
    }
    pub fn gesture(text: &str) -> Self {
        // Resolve preferences only for a released Dictate hold, never during typing.
        let mut gesture = Self::press(picker::Input::Streaming);
        gesture.prefix = text.to_owned();
        gesture.rendered = text.to_owned();
        gesture
    }

    /// Inbox and Feedback have no spoken output. Pauses commit words to
    /// the editor, leaving submission to the user.
    pub fn input_only(text: &str, click: bool) -> Self {
        let mut d = Self::gesture(text);
        d.input_only = true;
        if click {
            d.released = Some(Tier::Dictate);
        }
        d
    }

    fn level(&self, elapsed: Duration) -> Tier {
        match tier(elapsed) {
            Tier::Call if self.input_only => Tier::Configure,
            level => level,
        }
    }

    pub fn needs_input(&self) -> bool {
        self.released == Some(Tier::Dictate) && !self.recording()
    }

    pub fn set_input(&mut self, input: picker::Input) {
        self.input = input;
    }

    pub fn rendered(&self) -> &str {
        &self.rendered
    }

    fn compose(&self, words: &str) -> String {
        // An edit to the live suffix makes the visible characters the user's.
        // Consume their part of subsequent cumulative ASR updates exactly once.
        if self.edited_chars > 0 {
            let tail = words
                .char_indices()
                .nth(self.edited_chars)
                .map_or("", |(at, _)| &words[at..]);
            return format!("{}{tail}", self.prefix);
        }
        let gap = if self.prefix.is_empty()
            || self.prefix.ends_with(char::is_whitespace)
            || words.is_empty()
        {
            ""
        } else {
            " "
        };
        format!("{}{gap}{words}", self.prefix)
    }

    /// Return a queued message to the editable part of the composer, before
    /// any live caption. Its final transcript will replace just that caption.
    pub fn restore(active: Option<&mut Self>, current: &str, queued: &str) -> String {
        let append = |draft: &str| {
            if draft.trim().is_empty() {
                queued.to_owned()
            } else {
                format!("{draft}\n\n{queued}")
            }
        };
        let Some(d) = active.filter(|d| d.recording() && d.rendered == current) else {
            return append(current);
        };
        d.prefix = append(&d.prefix);
        d.rendered = d.compose(d.preview.text());
        d.rendered.clone()
    }

    /// The composer owns edits (including returning a queued message).
    /// Only replace the suffix produced by this recognizer.
    pub fn poll_editor(&mut self, current: &str) -> Option<Result<SpaceAction, String>> {
        if !self.recording() {
            // Let the editor type a normal space immediately. Only reclaim
            // that space if the user holds the key past the first threshold.
            if current != self.prefix && current.strip_suffix(' ') != Some(self.prefix.as_str()) {
                return Some(Ok(SpaceAction::Draft(String::new())));
            }
            if self.visible() {
                self.rendered.clone_from(&self.prefix);
            } else {
                self.rendered = current.to_owned();
            }
        } else if current != self.rendered {
            self.edited_chars = self.edited_chars.max(self.preview.text().chars().count());
            self.prefix = current.to_owned();
            self.rendered = current.to_owned();
        }
        if let Some((at, initial)) = self.closing {
            let t = (at.elapsed().as_secs_f32() / 0.12).min(1.);
            self.expansion = initial * (1. - t * t * (3. - 2. * t));
            if self.expansion == 0. {
                self.label = "";
                self.closing = None;
            } else if self.released != Some(Tier::Dictate) {
                return None;
            }
        }
        let action = self.poll();
        if action.is_none() && self.recording() {
            if self.preview.text().is_empty() {
                if self.rendered != self.prefix {
                    self.rendered.clone_from(&self.prefix);
                }
            } else {
                self.rendered = self.compose(self.preview.text());
            }
        }
        action
    }

    pub fn poll(&mut self) -> Option<Result<SpaceAction, String>> {
        if self.events.is_none() {
            let elapsed = self.started.elapsed();
            let level = self.released.unwrap_or_else(|| self.level(elapsed));
            self.fill = match (self.released, level) {
                (None, Tier::Dictate) => {
                    (elapsed.as_millis() - DICTATE) as f32 / (CALL - DICTATE) as f32
                }
                (None, Tier::Call) => {
                    (elapsed.as_millis() - CALL) as f32 / (CONFIGURE - CALL) as f32
                }
                _ => 0.,
            };
            if self.released.is_none() {
                let t = ((elapsed.as_millis().saturating_sub(DICTATE)) as f32 / 170.).min(1.);
                self.expansion = t * t * (3. - 2. * t);
                self.label = match level {
                    Tier::Dictate => "Dictate",
                    Tier::Call => "Call",
                    Tier::Configure => "Configure",
                    Tier::Tap => "",
                };
                return None;
            }
            return match level {
                Tier::Tap => Some(Ok(SpaceAction::Draft(String::new()))),
                Tier::Call => Some(Ok(SpaceAction::Call)),
                Tier::Configure => Some(Ok(SpaceAction::Configure)),
                Tier::Dictate => self.begin().err().map(|e| Err(e.to_string())),
            };
        };
        loop {
            match self.events.as_mut().unwrap().try_recv() {
                Ok(Event::Partial(s)) => self.preview.partial(s),
                Ok(Event::Said(s)) => {
                    self.preview.clear();
                    let text = self.compose(s.trim());
                    let edited = std::mem::take(&mut self.edited_chars) > 0;
                    if s.trim().is_empty() || (edited && text == self.prefix) {
                        if self.release.is_none() {
                            return Some(Ok(SpaceAction::Draft(String::new())));
                        }
                        continue;
                    }
                    if self.release.is_none() {
                        return Some(Ok(SpaceAction::Draft(text)));
                    }
                    // Slash commands stay editable and are never auto-run.
                    if self.input_only || text.trim_start().starts_with('/') {
                        self.prefix = text;
                        continue;
                    }
                    self.prefix.clear();
                    self.rendered.clear();
                    return Some(Ok(SpaceAction::Send(text)));
                }
                Ok(Event::Failed(e)) => return Some(Err(e)),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    return Some(if self.release.is_none() {
                        Ok(SpaceAction::Draft(String::new()))
                    } else {
                        Err("Dictation stopped".into())
                    });
                }
                Err(_) => {
                    self.preview.tick();
                    return None;
                }
                _ => {}
            }
        }
    }
}

fn record(
    input: picker::Input,
    end: channel::Receiver<()>,
    tx: &Events,
    received: Arc<std::sync::atomic::AtomicBool>,
) -> Result<()> {
    let (mic, frames) = mpsc::channel(64);
    let capture = microphone(mic, tx.clone(), received)?;
    let result = transcribe(input, end, tx, frames);
    drop(capture);
    result
}

// Capture and VAD never wait for a decoder. A single worker serializes
// partials and finals so a late preview cannot overwrite the next draft.
fn decode(
    input: picker::Input,
    mut frames: UnboundedReceiver<streaming::Input>,
    tx: &Events,
) -> Result<()> {
    use streaming::Input;
    let mut captions = if streaming::installed() {
        match streaming::decoder() {
            Ok(decoder) => Some(decoder),
            Err(e) if input == picker::Input::Streaming => return Err(e),
            Err(_) => None,
        }
    } else {
        None
    };
    let stream = input == picker::Input::Streaming && captions.is_some();
    let mut model = None;
    let mut mlx = None;
    let mut audio = Vec::new();
    let mut preview_at = 0;
    while let Some(frame) = frames.blocking_recv() {
        if tx.is_closed() {
            break;
        }
        let done = matches!(frame, Input::End);
        if !stream && let Input::Audio(chunk) = &frame {
            audio.extend_from_slice(chunk);
        }
        if let Some(decoder) = &mut captions {
            if let Some(event) = decoder(frame)
                && (stream || !done)
            {
                let _ = tx.send(event);
            }
            if stream || !done {
                continue;
            }
        } else if !done {
            if audio.len() < preview_at + 16000 || !frames.is_empty() {
                continue;
            }
            preview_at = audio.len();
        }
        let text = if done && input == picker::Input::WhisperMlx {
            if mlx.is_none() {
                mlx = Some(mlx::Service::start(tx)?);
            }
            mlx.as_ref().unwrap().endpoint.transcribe(&audio)?
        } else {
            if model.is_none() {
                model = Some(local::asr()?);
            }
            let model = model.as_ref().unwrap();
            audio
                .chunks(16000 * 28)
                .map(|s| local::recognize(model, s))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let text = if text.starts_with('[') {
            String::new()
        } else {
            text
        };
        if done {
            audio.clear();
            preview_at = 0;
            let _ = tx.send(Event::Said(text));
        } else if !text.is_empty() {
            let _ = tx.send(Event::Partial(text));
        }
    }
    Ok(())
}

fn transcribe(
    input: picker::Input,
    end: channel::Receiver<()>,
    tx: &Events,
    mut frames: mpsc::Receiver<Vec<f32>>,
) -> Result<()> {
    let (live, rx) = mpsc::unbounded_channel();
    let sink = tx.clone();
    std::thread::Builder::new()
        .name("dictation-decode".into())
        .spawn(move || {
            if let Err(e) = decode(input, rx, &sink) {
                let _ = sink.send(Event::Failed(format!("{e:#}")));
            }
        })?;
    let detector = local::vad(false)?;
    let mut pending = Vec::with_capacity(832);
    let mut preroll = Vec::new();
    let mut speaking = false;
    loop {
        let stop = match end.recv_timeout(Duration::from_millis(10)) {
            Ok(()) => true,
            Err(channel::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(_) => false,
        };
        while let Ok(frame) = frames.try_recv() {
            pending.extend(frame.chunks_exact(3).map(|s| (s[0] + s[1] + s[2]) / 3.));
            while pending.len() >= 512 {
                detector.accept_waveform(&pending[..512]);
                preroll.extend(pending.drain(..512));
                speaking |= detector.detected() || !detector.is_empty();
                if speaking {
                    live.send(streaming::Input::Audio(std::mem::take(&mut preroll)))
                        .context("Recognition stopped")?;
                } else if preroll.len() > 8192 {
                    // Retain about half a second before onset, even after long silences.
                    preroll.drain(..512);
                }
                if !detector.is_empty() {
                    detector.pop();
                    live.send(streaming::Input::End)
                        .context("Recognition stopped")?;
                    speaking = false;
                }
            }
        }
        if stop || frames.is_closed() {
            if speaking {
                live.send(streaming::Input::Audio(pending))
                    .context("Recognition stopped")?;
                live.send(streaming::Input::End)
                    .context("Recognition stopped")?;
            }
            return Ok(());
        }
    }
}
#[test]
fn space_tiers_are_exclusive_and_key_up_latches() {
    for (ms, expected) in [
        (0, Tier::Tap),
        (189, Tier::Tap),
        (190, Tier::Dictate),
        (849, Tier::Dictate),
        (850, Tier::Call),
        (1649, Tier::Call),
        (1650, Tier::Configure),
    ] {
        assert_eq!(tier(Duration::from_millis(ms)), expected);
    }
    for (held, action) in [
        (0, SpaceAction::Draft(String::new())),
        (1000, SpaceAction::Call),
        (2000, SpaceAction::Configure),
    ] {
        let mut d = Dictation::press(picker::Input::Streaming);
        d.started -= Duration::from_millis(held);
        if held == 2000 {
            assert!(d.poll().is_none());
            assert_eq!(d.label, "Configure");
        }
        d.release();
        d.started -= Duration::from_secs(3);
        assert_eq!(d.poll(), Some(Ok(action)));
        assert!(d.events.is_none());
    }
}

#[test]
fn hold_hint_restarts_at_call_and_clears_on_release() {
    let mut d = Dictation::press(picker::Input::Streaming);
    for (ms, hint) in [(520, "Dictate"), (1250, "Call")] {
        d.started = Instant::now() - Duration::from_millis(ms);
        assert!(d.poll().is_none());
        assert_eq!(d.label, hint);
        assert!((d.fill - 0.5).abs() < 0.05);
    }
    d.release();
    assert_eq!(d.poll(), Some(Ok(SpaceAction::Call)));
    assert_eq!(d.fill, 0.);
}

#[test]
fn space_keeps_a_draft_while_silence_sends() {
    for manual in [true, false] {
        let mut d = Dictation::press(picker::Input::Streaming);
        let (stop, _) = channel::channel();
        let (tx, events) = mpsc::unbounded_channel();
        d.release = Some(stop);
        d.events = Some(events);
        d.released = Some(Tier::Dictate);
        assert!(!d.receiving());
        d.received.store(true, Ordering::Relaxed);
        assert!(d.receiving());
        if manual {
            d.release();
            assert!(!d.receiving());
        }
        tx.send(Event::Said("spoken words".into())).unwrap();
        let expected = if manual {
            SpaceAction::Draft("spoken words".into())
        } else {
            SpaceAction::Send("spoken words".into())
        };
        assert_eq!(d.poll(), Some(Ok(expected)));
    }
}

#[test]
fn preview_only_reveals_spoken_words() {
    let mut d = Dictation::press(picker::Input::Streaming);
    let (tx, events) = mpsc::unbounded_channel();
    d.events = Some(events);
    tx.send(Event::Status("Listening".into())).unwrap();
    assert!(d.poll().is_none());
    assert_eq!(d.preview.text(), "");
    tx.send(Event::Partial("hello world".into())).unwrap();
    d.poll();
    assert_eq!(d.preview.text(), "he");
    tx.send(Event::Status("Transcribing".into())).unwrap();
    for _ in 0..15 {
        d.poll();
    }
    assert_eq!(d.preview.text(), "hello world");
}

#[test]
#[ignore = "uses the installed local voice models"]
fn recorded_speech_sends_twice_or_stays_editable() {
    let wave =
        sherpa_onnx::Wave::read(&local::path(local::ASR, "test_wavs/0.wav").unwrap()).unwrap();
    for input in [
        picker::Input::Streaming,
        picker::Input::Whisper,
        picker::Input::WhisperMlx,
    ] {
        for manual in [false, true] {
            let (mic, frames) = mpsc::channel(2048);
            let count = if manual { 1 } else { 2 };
            for _ in 0..count {
                for chunk in wave.samples().chunks(320) {
                    mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect())
                        .unwrap();
                }
                for _ in 0..65 {
                    mic.try_send(vec![0.; 960]).unwrap();
                }
            }
            let (release, end) = channel::channel();
            let (tx, events) = mpsc::unbounded_channel();
            let mut d = Dictation::press(input);
            d.release = Some(release);
            d.events = Some(events);
            d.released = Some(Tier::Dictate);
            if manual {
                d.release();
            }
            drop(mic);
            transcribe(input, end, &tx, frames).unwrap();
            drop(tx);
            for _ in 0..count {
                let action = loop {
                    if let Some(result) = d.poll() {
                        break result.unwrap();
                    }
                    std::thread::sleep(Duration::from_millis(10));
                };
                let text = match action {
                    SpaceAction::Draft(text) if manual => text,
                    SpaceAction::Send(text) if !manual => text,
                    other => panic!("unexpected {other:?} for {input:?}"),
                };
                assert!(text.to_lowercase().contains("early"), "{input:?} {text}");
            }
            while let Some(event) = d.events.as_mut().unwrap().blocking_recv() {
                assert!(!matches!(event, Event::Said(_) | Event::Failed(_)));
            }
        }
    }
}

#[test]
fn restored_message_can_be_extended_across_sends() {
    let mut d = Dictation::gesture("first");
    let (tx, events) = mpsc::unbounded_channel();
    d.events = Some(events);
    d.release = Some(channel::channel().0);
    d.started -= Duration::from_secs(300);
    tx.send(Event::Said("part".into())).unwrap();
    assert_eq!(
        d.poll_editor("first"),
        Some(Ok(SpaceAction::Send("first part".into())))
    );
    assert!(d.recording());
    assert_eq!(d.rendered(), "");
    let restored = Dictation::restore(Some(&mut d), "", "first part");
    assert_eq!(restored, "first part");
    assert!(d.poll_editor(&restored).is_none());
    tx.send(Event::Partial("second".into())).unwrap();
    assert!(d.poll_editor(&restored).is_none());
    assert_eq!(d.rendered(), "first part s");
    tx.send(Event::Said("second part".into())).unwrap();
    assert_eq!(
        d.poll_editor("first part s"),
        Some(Ok(SpaceAction::Send("first part second part".into())))
    );
    tx.send(Event::Said("".into())).unwrap();
    assert!(d.poll_editor("").is_none());
    tx.send(Event::Partial("live".into())).unwrap();
    d.poll_editor("");
    assert_eq!(d.rendered(), "l");
    let restored = Dictation::restore(Some(&mut d), "l", "restored");
    assert_eq!(restored, "restored l");
    d.release();
    tx.send(Event::Said("live".into())).unwrap();
    assert_eq!(
        d.poll_editor(&restored),
        Some(Ok(SpaceAction::Draft("restored live".into())))
    );
}

#[test]
fn tap_keeps_native_space_and_hold_reclaims_only_the_last_space() {
    for draft in ["", " ", "draft", "draft "] {
        let typed = format!("{draft} ");
        let mut tap = Some(Dictation::gesture(draft));
        let d = tap.as_mut().unwrap();
        assert!(d.poll_editor(&typed).is_none());
        assert_eq!(d.rendered(), typed);
        assert!(d.label.is_empty());
        assert!(!Dictation::key_up(&mut tap));
        assert!(tap.is_none());

        let mut held = Some(Dictation::gesture(draft));
        let d = held.as_mut().unwrap();
        d.started -= Duration::from_millis(300);
        assert!(d.poll_editor(&typed).is_none());
        assert_eq!(d.rendered(), draft);
        assert_eq!(d.label, "Dictate");
        assert!(Dictation::key_up(&mut held));
        assert!(held.unwrap().needs_input());
    }
}

#[test]
fn hold_expands_then_contracts() {
    let mut d = Dictation::gesture("draft");
    d.started -= Duration::from_millis(270);
    assert!(d.poll_editor("draft ").is_none());
    assert_eq!(d.rendered(), "draft");
    assert!((0.2..0.8).contains(&d.expansion));
    d.started -= Duration::from_millis(800);
    d.poll_editor("draft");
    assert_eq!(d.expansion, 1.);
    d.release();
    d.closing.as_mut().unwrap().0 -= Duration::from_millis(60);
    assert!(d.poll_editor("draft").is_none());
    assert!((0.2..0.8).contains(&d.expansion));
    d.closing.as_mut().unwrap().0 -= Duration::from_millis(70);
    assert_eq!(d.poll_editor("draft"), Some(Ok(SpaceAction::Call)));
    assert_eq!(d.expansion, 0.);
}

#[test]
fn input_only_stays_editable_and_skips_call() {
    let mut held = Some(Dictation::input_only("", false));
    let d = held.as_mut().unwrap();
    d.started -= Duration::from_millis(400);
    assert!(d.poll_editor(" ").is_none());
    assert_eq!((d.label, d.rendered()), ("Dictate", ""));
    assert!(Dictation::key_up(&mut held));
    assert!(held.unwrap().needs_input());

    let mut config = Dictation::input_only("", false);
    config.started -= Duration::from_millis(1000);
    config.poll_editor(" ");
    assert_eq!(config.label, "Configure");
    config.release();
    assert_eq!(config.poll(), Some(Ok(SpaceAction::Configure)));

    let mut d = Dictation::input_only("Typed", true);
    assert!(d.needs_input());
    let (tx, events) = mpsc::unbounded_channel();
    d.events = Some(events);
    d.release = Some(channel::channel().0);
    tx.send(Event::Said("first".into())).unwrap();
    assert!(d.poll_editor("Typed").is_none());
    assert_eq!(d.rendered(), "Typed first");
    tx.send(Event::Said("second".into())).unwrap();
    assert!(d.poll_editor("Typed first").is_none());
    assert_eq!(d.rendered(), "Typed first second");
    d.release();
    tx.send(Event::Said("last".into())).unwrap();
    assert_eq!(
        d.poll_editor("Typed first second"),
        Some(Ok(SpaceAction::Draft("Typed first second last".into())))
    );
}

#[test]
fn backspace_does_not_duplicate_cumulative_captions() {
    for input_only in [true, false] {
        let mut d = Dictation::gesture("Draft");
        d.input_only = input_only;
        let (tx, events) = mpsc::unbounded_channel();
        d.events = Some(events);
        d.release = Some(channel::channel().0);
        tx.send(Event::Partial("café".into())).unwrap();
        for _ in 0..5 {
            d.poll_editor(&d.rendered.clone());
        }
        assert_eq!(d.rendered(), "Draft café");
        d.poll_editor("Draft caf");
        d.poll_editor("Draft ca");
        tx.send(Event::Partial("café menu".into())).unwrap();
        for _ in 0..10 {
            d.poll_editor(&d.rendered.clone());
        }
        assert_eq!(d.rendered(), "Draft ca menu");
        d.release();
        tx.send(Event::Said("café menu".into())).unwrap();
        assert_eq!(
            d.poll_editor("Draft ca menu"),
            Some(Ok(SpaceAction::Draft("Draft ca menu".into())))
        );
    }
}

#[test]
fn cleared_caption_stays_deleted_across_silence_and_the_next_utterance() {
    for mut d in [Dictation::gesture(""), Dictation::input_only("", true)] {
        let (tx, events) = mpsc::unbounded_channel();
        d.events = Some(events);
        d.release = Some(channel::channel().0);
        tx.send(Event::Partial("old".into())).unwrap();
        for _ in 0..4 {
            d.poll_editor(&d.rendered.clone());
        }
        assert_eq!(d.rendered(), "old");
        tx.send(Event::Said("old".into())).unwrap();
        assert_eq!(d.poll_editor(""), None);
        assert_eq!(d.rendered(), "");
        tx.send(Event::Said("new".into())).unwrap();
        if d.input_only {
            assert_eq!(d.poll_editor(""), None);
            assert_eq!(d.rendered(), "new");
        } else {
            assert_eq!(d.poll_editor(""), Some(Ok(SpaceAction::Send("new".into()))));
        }
    }
}
