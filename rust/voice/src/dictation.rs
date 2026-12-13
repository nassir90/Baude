//! Hold-to-talk uses a short-lived input stream. No reply audio or chat control.
use super::*;
use std::sync::mpsc as channel;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq, Eq)]
pub enum SpaceAction {
    Draft(String),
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

fn tier(elapsed: Duration) -> Tier {
    match elapsed.as_millis() {
        0..=189 => Tier::Tap,
        190..=849 => Tier::Dictate,
        850..=1649 => Tier::Call,
        _ => Tier::Configure,
    }
}

/// Keep capture closed until release so choosing a call or opening settings
/// never starts a competing recognizer. Use the actual key-up time even if
/// the next UI tick is delayed.
pub struct Dictation {
    input: picker::Input,
    release: Option<channel::Sender<()>>,
    released: Option<Tier>,
    events: Option<UnboundedReceiver<Event>>,
    started: Instant,
    pub preview: String,
}
impl Dictation {
    pub fn press(input: picker::Input) -> Self {
        Self {
            input,
            release: None,
            released: None,
            events: None,
            started: Instant::now(),
            preview: String::new(),
        }
    }
    /// Freeze a real held-key hint for desktop screenshot scenes. No audio devices.
    pub fn scene(state: &str) -> Option<Self> {
        let millis = match state {
            "hold-dictate" => 400,
            "hold-call" => 1100,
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
        std::thread::Builder::new()
            .name("baude-dictation".into())
            .spawn(move || {
                if let Err(e) = record(input, end, &tx) {
                    let _ = tx.send(Event::Failed(format!("{e:#}")));
                }
            })?;
        self.events = Some(events);
        self.release = Some(release);
        self.preview = "Starting dictation…".into();
        Ok(())
    }
    pub fn poll(&mut self) -> Option<Result<SpaceAction, String>> {
        let Some(events) = self.events.as_mut() else {
            let level = self
                .released
                .unwrap_or_else(|| tier(self.started.elapsed()));
            if level == Tier::Configure {
                return Some(Ok(SpaceAction::Configure));
            }
            if self.released.is_none() {
                self.preview = match level {
                    Tier::Dictate => "Release to dictate · Keep holding for a call",
                    Tier::Call => "Release to start a call · Keep holding to configure",
                    _ => "",
                }
                .into();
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
                Ok(Event::Partial(s) | Event::Status(s)) => self.preview = s,
                Ok(Event::Said(s)) => return Some(Ok(SpaceAction::Draft(s.trim().to_owned()))),
                Ok(Event::Failed(e)) => return Some(Err(e)),
                Err(mpsc::error::TryRecvError::Disconnected) => {
                    return Some(Err("Dictation stopped".into()));
                }
                Err(_) => return None,
                _ => {}
            }
        }
    }
}

fn record(input: picker::Input, end: channel::Receiver<()>, tx: &Events) -> Result<()> {
    let (mic, frames) = mpsc::channel(64);
    let capture = microphone(mic, tx.clone())?;
    transcribe(input, end, tx, frames, capture)
}

fn transcribe(
    input: picker::Input,
    end: channel::Receiver<()>,
    tx: &Events,
    mut frames: mpsc::Receiver<Vec<f32>>,
    capture: impl Sized,
) -> Result<()> {
    let stream = input == picker::Input::Streaming && streaming::installed();
    let (live, rx) = mpsc::unbounded_channel();
    if stream {
        let sink = tx.clone();
        std::thread::Builder::new()
            .name("dictation-stream".into())
            .spawn(move || {
                if let Err(e) = streaming::listen(rx, &sink) {
                    let _ = sink.send(Event::Failed(e.to_string()));
                }
            })?;
    }
    let _ = tx.send(Event::Status(
        "Dictating · Pause or tap Space to finish".into(),
    ));
    let mut audio = Vec::new();
    let detector = local::vad(false)?;
    let mut pending = Vec::with_capacity(832);
    let mut signal = false;
    let mut speaking = false;
    let start = Instant::now();
    loop {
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
            if stream {
                live.send(streaming::Input::Audio(chunk))
                    .context("Recognition stopped")?;
            } else {
                audio.extend(chunk)
            }
        }
        if stop || !detector.is_empty() {
            break;
        }
    }
    drop(capture);
    if !signal {
        bail!("No speech detected. Check microphone access and input level.")
    }
    let _ = tx.send(Event::Status("Transcribing…".into()));
    if stream {
        live.send(streaming::Input::End)
            .context("Recognition stopped")?;
    } else {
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
        if held < 2000 {
            d.release();
        }
        d.started -= Duration::from_secs(3);
        assert_eq!(d.poll(), Some(Ok(action)));
        assert!(d.events.is_none());
    }
}

#[test]
#[ignore = "uses the installed local voice models"]
fn silence_flushes_one_draft() {
    let wave =
        sherpa_onnx::Wave::read(&local::path(local::ASR, "test_wavs/0.wav").unwrap()).unwrap();
    for input in [
        picker::Input::Streaming,
        picker::Input::Whisper,
        picker::Input::WhisperMlx,
    ] {
        let (mic, frames) = mpsc::channel(2048);
        for chunk in wave.samples().chunks(320) {
            mic.try_send(chunk.iter().flat_map(|&x| [x; 3]).collect())
                .unwrap();
        }
        for _ in 0..65 {
            mic.try_send(vec![0.; 960]).unwrap();
        }
        let (_release, end) = channel::channel();
        let (tx, mut events) = mpsc::unbounded_channel();
        transcribe(input, end, &tx, frames, mic).unwrap();
        drop(tx);
        let mut results = Vec::new();
        while let Some(event) = events.blocking_recv() {
            match event {
                Event::Said(text) => results.push(text),
                Event::Failed(e) => panic!("{e}"),
                _ => {}
            }
        }
        assert_eq!(results.len(), 1, "{input:?}");
        assert!(
            results[0].to_lowercase().contains("early"),
            "{input:?} {results:?}"
        );
    }
}
