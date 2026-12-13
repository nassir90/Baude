//! Hold-to-talk uses a short-lived input stream. No reply audio or chat control.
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
    received: Arc<std::sync::atomic::AtomicBool>,
    release: Option<channel::Sender<()>>,
    released: Option<Tier>,
    events: Option<UnboundedReceiver<Event>>,
    started: Instant,
    pub preview: Preview,
    pub label: &'static str,
    /// Linear sweep to the next tier, sampled with the hint on each UI tick.
    pub fill: f32,
}
impl Dictation {
    pub fn press(input: picker::Input) -> Self {
        Self {
            input,
            received: Default::default(),
            release: None,
            released: None,
            events: None,
            started: Instant::now(),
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
                .unwrap_or_else(|| tier(self.started.elapsed()))
                != Tier::Tap
    }
    pub fn receiving(&self) -> bool {
        self.release.is_some() && self.received.load(Ordering::Relaxed)
    }

    pub fn recording(&self) -> bool {
        self.events.is_some()
    }

    /// A second Space interrupts dictation. Only a natural endpoint may send.
    pub fn release(&mut self) {
        if let Some(stop) = self.release.take() {
            let _ = stop.send(());
        } else if self.released.is_none() {
            self.released = Some(tier(self.started.elapsed()));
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
        self.label = "";
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Result<SpaceAction, String>> {
        let Some(events) = self.events.as_mut() else {
            let elapsed = self.started.elapsed();
            let level = self.released.unwrap_or_else(|| tier(elapsed));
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
        if self.started.elapsed() > Duration::from_secs(90) {
            return Some(Err("Dictation timed out".into()));
        }
        loop {
            match events.try_recv() {
                Ok(Event::Partial(s)) => self.preview.partial(s),
                Ok(Event::Said(s)) => {
                    let text = s.trim().to_owned();
                    let action = if self.release.is_some() && !text.starts_with('/') {
                        SpaceAction::Send(text)
                    } else {
                        SpaceAction::Draft(text)
                    };
                    return Some(Ok(action));
                }
                Ok(Event::Failed(e)) => return Some(Err(e)),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    return Some(Err("Dictation stopped".into()));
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
    transcribe(input, end, tx, frames, capture)
}

fn transcribe(
    input: picker::Input,
    end: channel::Receiver<()>,
    tx: &Events,
    mut frames: mpsc::Receiver<Vec<f32>>,
    capture: impl Sized,
) -> Result<()> {
    // NeMo can supply live captions while Whisper remains the final decoder.
    let captions = streaming::installed();
    let stream = input == picker::Input::Streaming && captions;
    let (live, rx) = mpsc::unbounded_channel();
    if captions {
        let sink = tx.clone();
        std::thread::Builder::new()
            .name("dictation-stream".into())
            .spawn(move || {
                if let Err(e) = streaming::listen(rx, &sink)
                    && stream
                {
                    let _ = sink.send(Event::Failed(e.to_string()));
                }
            })?;
    }
    let mut preview_at = 0;
    let (preview, samples) = channel::sync_channel::<Vec<f32>>(1);
    if !captions {
        let sink = tx.clone();
        std::thread::Builder::new()
            .name("dictation-preview".into())
            .spawn(move || {
                // Keep at most one pending window. Never block capture on recognition.
                let Ok(model) = local::asr() else {
                    return;
                };
                while let Ok(audio) = samples.recv() {
                    if sink.is_closed() {
                        break;
                    }
                    let text = local::recognize(&model, &audio);
                    if !text.is_empty() && !text.starts_with('[') {
                        let _ = sink.send(Event::Partial(text));
                    }
                }
            })?;
    }
    let mut audio = Vec::new();
    let detector = local::vad(false)?;
    let mut pending = Vec::with_capacity(832);
    let mut signal = false;
    let mut speaking = false;
    let start = Instant::now();
    let stopped = loop {
        let stop = match end.recv_timeout(Duration::from_millis(10)) {
            Ok(()) => true,
            Err(channel::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(_) => false,
        };
        if start.elapsed() > Duration::from_secs(60) {
            bail!("Dictation stopped after one minute")
        }
        if !speaking && start.elapsed() > Duration::from_secs(8) {
            bail!("No speech detected. Hold Space to try again.")
        }
        while let Ok(frame) = frames.try_recv() {
            let chunk: Vec<f32> = frame
                .chunks_exact(3)
                .map(|s| (s[0] + s[1] + s[2]) / 3.)
                .collect();
            signal |= chunk.iter().any(|x| x.abs() > 0.002);
            pending.extend_from_slice(&chunk);
            while pending.len() >= 512 {
                detector.accept_waveform(&pending[..512]);
                pending.drain(..512);
                speaking |= detector.detected();
            }
            if !stream {
                audio.extend_from_slice(&chunk);
                if !captions && speaking && audio.len() >= preview_at + 16000 {
                    preview_at = audio.len();
                    let _ =
                        preview.try_send(audio[audio.len().saturating_sub(28 * 16000)..].to_vec());
                }
            }
            if captions && live.send(streaming::Input::Audio(chunk)).is_err() && stream {
                bail!("Recognition stopped")
            }
        }
        if stop || !detector.is_empty() {
            break stop;
        }
    };
    drop(capture);
    if !signal && stopped {
        let _ = tx.send(Event::Said(String::new()));
        return Ok(());
    }
    if !signal {
        bail!("No speech detected. Check microphone access and input level.")
    }
    drop(preview);
    if stream {
        live.send(streaming::Input::End)
            .context("Recognition stopped")?;
    } else {
        drop(live);
        let text = if input == picker::Input::WhisperMlx {
            mlx::Service::start(tx)?.endpoint.transcribe(&audio)?
        } else {
            let model = local::asr()?;
            audio
                .chunks(16000 * 28)
                .map(|s| local::recognize(&model, s))
                .collect::<Vec<_>>()
                .join(" ")
        };
        let _ = tx.send(Event::Said(if text.starts_with('[') {
            String::new()
        } else {
            text
        }));
    }
    Ok(())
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
fn recorded_speech_sends_once_or_stays_editable() {
    let wave =
        sherpa_onnx::Wave::read(&local::path(local::ASR, "test_wavs/0.wav").unwrap()).unwrap();
    for input in [
        picker::Input::Streaming,
        picker::Input::Whisper,
        picker::Input::WhisperMlx,
    ] {
        for manual in [false, true] {
            let (mic, frames) = mpsc::channel(2048);
            for chunk in wave.samples().chunks(320) {
                mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect())
                    .unwrap();
            }
            for _ in 0..65 {
                mic.try_send(vec![0.; 960]).unwrap();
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
            transcribe(input, end, &tx, frames, mic).unwrap();
            drop(tx);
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
            while let Some(event) = d.events.as_mut().unwrap().blocking_recv() {
                assert!(!matches!(event, Event::Said(_) | Event::Failed(_)));
            }
        }
    }
}
