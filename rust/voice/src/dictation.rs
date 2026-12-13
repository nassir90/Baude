//! Hold-to-talk uses a short-lived input stream. No reply audio or chat control.
use super::*;
use std::sync::mpsc as channel;
use std::time::{Duration, Instant};
pub struct Dictation {
    release: Option<channel::Sender<()>>,
    events: UnboundedReceiver<Event>,
    started: Instant,
    pub preview: String,
}
impl Dictation {
    pub fn press(input: picker::Input) -> Result<Self> {
        let (release, end) = channel::channel();
        let (tx, events) = mpsc::unbounded_channel();
        std::thread::Builder::new()
            .name("baude-dictation".into())
            .spawn(move || {
                if let Err(e) = record(input, end, &tx) {
                    let _ = tx.send(Event::Failed(format!("{e:#}")));
                }
            })?;
        Ok(Self {
            release: Some(release),
            events,
            started: Instant::now(),
            preview: String::new(),
        })
    }
    pub fn release(&mut self) {
        if let Some(stop) = self.release.take() {
            let _ = stop.send(());
        }
    }
    pub fn poll(&mut self) -> Option<Result<String, String>> {
        if self.started.elapsed() > Duration::from_secs(90) {
            return Some(Err("Dictation timed out".into()));
        }
        loop {
            match self.events.try_recv() {
                Ok(Event::Partial(s) | Event::Status(s)) => self.preview = s,
                Ok(Event::Said(s)) => return Some(Ok(s.trim().to_owned())),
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
    // A quick tap never opens the mic.
    if !matches!(
        end.recv_timeout(Duration::from_millis(190)),
        Err(channel::RecvTimeoutError::Timeout)
    ) {
        let _ = tx.send(Event::Said(String::new()));
        return Ok(());
    }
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
    let _ = tx.send(Event::Status("Listening…".into()));
    let mut audio = Vec::new();
    let mut signal = false;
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
        while let Ok(frame) = frames.try_recv() {
            let chunk: Vec<f32> = frame
                .chunks_exact(3)
                .map(|s| (s[0] + s[1] + s[2]) / 3.)
                .collect();
            signal |= chunk.iter().any(|x| x.abs() > 0.002);
            if stream {
                live.send(streaming::Input::Audio(chunk))
                    .context("Recognition stopped")?;
            } else {
                audio.extend(chunk)
            }
        }
        if stop {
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
fn tap_does_not_open_mic() {
    let (release, end) = channel::channel();
    release.send(()).unwrap();
    let (tx, mut rx) = mpsc::unbounded_channel();
    record(picker::Input::Streaming, end, &tx).unwrap();
    assert!(matches!(rx.try_recv(),Ok(Event::Said(s)) if s.is_empty()));
}

#[test]
#[ignore = "uses the installed local voice models"]
fn release_flushes_one_draft() {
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
        let (release, end) = channel::channel();
        release.send(()).unwrap();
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
