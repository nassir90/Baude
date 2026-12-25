//! Single-chat voice transport. Dropping Call releases the microphone and the
//! subscription process. No Baude session or permission policy lives here.
use anyhow::{Context, Result, bail};
#[cfg(feature = "desktop")]
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use std::collections::VecDeque;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};
use tokio::sync::mpsc::{self, UnboundedReceiver, UnboundedSender};

/// Desktop HTTP enables aws-lc-rs while WebRTC's DTLS enables ring. With
/// both linked, Rustls cannot infer a default for its certificate verifiers.
/// Keep an existing process policy, including one installed concurrently.
pub fn init_tls() {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    }
}

#[cfg(feature = "desktop")]
mod controls;
#[cfg(feature = "desktop")]
mod dictation;
#[cfg(feature = "desktop")]
pub use controls::{Controls, MicPlacement, Preview};
#[cfg(feature = "desktop")]
pub use dictation::{Dictation, Leaving, SendHold, SpaceAction, Speaker};
#[cfg(feature = "desktop")]
pub mod dependencies;
#[cfg(feature = "desktop")]
mod local;
/// Whether dictation's local models (the speech detector, the input's model) are installed: why not (where to install
/// them), if they aren't. Its voice's (output) aren't asked about.
#[cfg(feature = "desktop")]
pub fn models_ready(settings: picker::Settings) -> std::result::Result<(), Missing> {
    local::check_input(settings)
}
/// The same for a call, its voice's too: none for one through Codex.
#[cfg(feature = "desktop")]
pub fn call_ready(settings: picker::Settings) -> std::result::Result<(), Missing> {
    if settings.output == Engine::Codex { Ok(()) } else { local::check(settings) }
}
#[cfg(feature = "desktop")]
pub use local::Missing;
#[cfg(target_os = "macos")]
#[cfg(feature = "desktop")]
mod microphone_macos;
#[cfg(feature = "desktop")]
mod mlx;
#[cfg(feature = "desktop")]
mod narration;
#[cfg(feature = "desktop")]
pub mod picker;
#[cfg(feature = "desktop")]
pub use realtime::account_voices;
pub use realtime::{Connection, forward};
#[cfg(feature = "desktop")]
pub mod provider;
mod realtime;
#[cfg(feature = "desktop")]
mod streaming;
#[cfg(feature = "desktop")]
mod turns;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum Engine {
    #[default]
    Codex,
    Pocket,
    Mlx,
}
impl Engine {
    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex Voice",
            Self::Pocket => "CPU / Pocket TTS",
            Self::Mlx => "MLX / Pocket TTS",
        }
    }
}
#[derive(Debug)]
pub enum Event {
    SpeechStarted,
    /// (dictation's) What's said from here on is another destination's: no phrase begins in this one any more.
    Cut,
    Status(String),
    Said(String),
    /// The peer already heard these words. Display them without sending a chat turn.
    Transcript(String),
    Caption(String),
    Partial(String),
    Failed(String),
}
type Events = UnboundedSender<Event>;
#[cfg(feature = "desktop")]
pub struct Call {
    narration: narration::Narration,
    pub engine: Engine,
    input: picker::Input,
    turns: turns::Turns,
    speak: UnboundedSender<(u64, String)>,
    events: UnboundedReceiver<Event>,
    output: Playback,
}
#[cfg(feature = "desktop")]
impl Call {
    pub fn start(runtime: &tokio::runtime::Handle, settings: picker::Settings) -> Result<Self> {
        Self::start_with_history(runtime, settings, Vec::new, None)
    }
    fn start_with_history(
        runtime: &tokio::runtime::Handle,
        settings: picker::Settings,
        history: impl Fn() -> Vec<(&'static str, String)> + Send + Sync + 'static,
        provider: Option<client_core::connection::Client>,
    ) -> Result<Self> {
        let engine = settings.output;
        let (tx, events) = mpsc::unbounded_channel();
        let (speak, rx) = mpsc::unbounded_channel();
        let (mic, frames) = mpsc::channel(24);
        let output = Playback::default();
        let sink = output.clone();
        let handle = runtime.clone();
        std::thread::Builder::new()
            .name("baude-voice".into())
            .spawn(move || {
                let result = (|| -> Result<()> {
                    call_ready(settings)?;
                    let service =
                        if engine != Engine::Codex && settings.input.mlx() {
                            let _ = tx.send(Event::Status(client_core::copy::say("speech.starting_mlx", &[])));
                            Some(mlx::Service::start(&tx)?)
                        } else {
                            None
                        };
                    if tx.is_closed() {
                        return Ok(());
                    }
                    let audio = devices(mic, sink.clone(), tx.clone())?;
                    handle.block_on(async {
                        let run = async {
                            match engine {
                                Engine::Pocket | Engine::Mlx => {
                                    local::run(
                                        frames,
                                        sink,
                                        rx,
                                        tx.clone(),
                                        settings,
                                        service.as_ref().map(|s| s.endpoint.clone()),
                                    )
                                    .await
                                }
                                Engine::Codex => {
                                    if let Some(client) = provider {
                                        provider::run(
                                            client,
                                            frames,
                                            sink,
                                            rx,
                                            tx.clone(),
                                            history(),
                                        )
                                        .await
                                    } else {
                                        realtime::run(frames, sink, rx, tx.clone(), history).await
                                    }
                                }
                            }
                        };
                        tokio::pin!(run);
                        tokio::select! {
                            result = &mut run => result,
                            _ = tx.closed() => {
                                // The UI removed the mic. Release devices before waiting
                                // for a pending offer, stop acknowledgement or peer close.
                                drop(audio);
                                run.await
                            }
                        }
                    })
                })();
                if let Err(e) = result {
                    let _ = tx.send(Event::Failed(format!("{e:#}")));
                }
            })?;
        Ok(Self {
            narration: Default::default(),
            engine,
            input: settings.input,
            turns: Default::default(),
            speak,
            events,
            output,
        })
    }
    /// Reuse a warm recognizer and synthesizer only after a finalized local
    /// routing command. Never carry a remote conversation or permission over.
    pub fn handoff(
        previous: Option<Self>,
        runtime: &tokio::runtime::Handle,
        settings: picker::Settings,
        history: impl Fn() -> Vec<(&'static str, String)> + Send + Sync + 'static,
        provider: Option<client_core::connection::Client>,
    ) -> Result<Self> {
        if let Some(mut call) = previous
            && call.engine != Engine::Codex
            && call.engine == settings.output
            && call.input == settings.input
            && call.events.is_empty()
            && !call.hearing()
        {
            local::check(settings)?;
            call.cancel();
            call.turns = Default::default();
            *call.output.voice.lock().unwrap() = Some(settings.voice);
            call.resume();
            return Ok(call);
        }
        Self::start_with_history(runtime, settings, history, provider)
    }
    pub fn say(&self, text: String) {
        let ticket = self.output.ticket();
        if !self.output.muted.load(Ordering::SeqCst) {
            let _ = self.speak.send((ticket, text));
        }
    }
    pub fn join_reply(&mut self, text: &str) {
        self.narration.join(text)
    }
    pub fn reply(&mut self, text: &str, settled: bool) {
        if settled && self.turns.journal.already_spoken(text) {
            return;
        }
        if (settled || self.engine != Engine::Codex)
            && let Some(part) = self.narration.next(text, settled, self.output.ticket())
        {
            self.say(part);
        }
    }
    pub fn connection(&self) -> Option<Connection> {
        (self.engine == Engine::Codex).then(|| *self.output.connection.lock().unwrap())
    }
    /// Compact editors have one line for both startup and live speech.
    pub fn caption(&self, preview: &str) -> String {
        self.connection()
            .filter(|state| !state.online() || *state == Connection::NoAudio)
            .map_or_else(|| preview.to_owned(), |s| s.label())
    }
    /// The input device has delivered real samples, even if nobody is speaking yet.
    pub fn receiving(&self) -> bool {
        self.output.received.load(Ordering::Relaxed)
            && self.connection().is_none_or(Connection::online)
    }
    pub fn hearing(&self) -> bool {
        self.output.hearing.load(Ordering::Relaxed)
    }
    pub fn speaking(&self) -> bool {
        if self.engine != Engine::Codex {
            return !self.output.buffer.lock().unwrap().is_empty();
        }
        self.output
            .audible
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() < std::time::Duration::from_millis(350))
    }
    pub fn cancel(&mut self) {
        self.output.interrupt();
    }
    pub fn resume(&mut self) {
        self.output.muted.store(false, Ordering::SeqCst);
        self.narration = Default::default();
    }
    pub fn silence(&self) {
        self.output.clear()
    }
    /// The microphone muted or not (its samples sent as silence meanwhile; the call goes on).
    pub fn set_mic_muted(&self, muted: bool) {
        self.output.mic_muted.store(muted, Ordering::Relaxed);
    }
    pub fn mic_muted(&self) -> bool {
        self.output.mic_muted.load(Ordering::Relaxed)
    }
    /// How loud the microphone is now, 0 to about 1 (none while muted).
    pub fn mic_level(&self) -> f32 {
        f32::from_bits(self.output.mic_level.load(Ordering::Relaxed))
    }
}
#[cfg(feature = "desktop")]
impl Drop for Call {
    fn drop(&mut self) {
        self.silence()
    }
}
/// Samples a second, as they wait to be played.
const RATE: usize = 48000;
/// With this much waiting to be played, the next reply isn't made into speech yet.
#[cfg(any(test, feature = "desktop"))]
const AHEAD: usize = 30 * RATE;
/// The most of a live call's audio that waits: it comes as it's said, so more is a speaker that's stopped taking it.
#[cfg(any(test, feature = "desktop"))]
const LIVE_MOST: usize = 10 * RATE;
#[derive(Default, Clone)]
struct Playback {
    connection: Arc<Mutex<Connection>>,
    relay: Option<mpsc::Sender<Vec<u8>>>,
    #[cfg(feature = "desktop")]
    voice: Arc<Mutex<Option<&'static str>>>,
    #[cfg(feature = "desktop")]
    received: Arc<std::sync::atomic::AtomicBool>,
    hearing: Arc<std::sync::atomic::AtomicBool>,
    buffer: Arc<Mutex<VecDeque<f32>>>,
    epoch: Arc<AtomicU64>,
    muted: Arc<std::sync::atomic::AtomicBool>,
    audible: Arc<Mutex<Option<std::time::Instant>>>,
    /// The microphone muted by the person (its samples sent as silence, the call kept: BaudeInternal#667's widget).
    mic_muted: Arc<std::sync::atomic::AtomicBool>,
    /// How loud the microphone is now (its last buffer's RMS, as f32 bits): the widget's waves.
    mic_level: Arc<std::sync::atomic::AtomicU32>,
}
impl Playback {
    fn realtime_onset(&self) {
        self.clear();
        // A manual stop mutes the current answer, never the next spoken turn.
        self.muted.store(false, Ordering::SeqCst);
    }
    #[cfg(any(test, feature = "desktop"))]
    fn interrupt(&self) {
        self.muted.store(true, Ordering::SeqCst);
        self.clear()
    }
    fn clear(&self) {
        self.epoch.fetch_add(1, Ordering::SeqCst);
        // (its room given back too)
        *self.buffer.lock().unwrap() = VecDeque::new();
        self.audible.lock().unwrap().take();
    }
    fn ticket(&self) -> u64 {
        self.epoch.load(Ordering::SeqCst)
    }
    #[cfg(any(test, feature = "desktop"))]
    fn push(&self, ticket: u64, audio: &[f32], rate: u32) -> bool {
        let mut buf = self.buffer.lock().unwrap();
        if ticket != self.ticket() || self.muted.load(Ordering::SeqCst) {
            return false;
        }
        if rate == 48000 && audio.iter().any(|x| x.abs() > 0.008) {
            *self.audible.lock().unwrap() = Some(std::time::Instant::now());
        }
        let mut phase = 0;
        resample(audio, rate, 48000, &mut phase, |x| buf.push_back(x));
        true
    }
    /// push, for a live call's audio: the oldest let go of past LIVE_MOST, so what's heard next is what's said now.
    #[cfg(any(test, feature = "desktop"))]
    fn push_live(&self, ticket: u64, audio: &[f32]) -> bool {
        let took = self.push(ticket, audio, RATE as u32);
        let mut buf = self.buffer.lock().unwrap();
        let over = buf.len().saturating_sub(LIVE_MOST);
        buf.drain(..over);
        took
    }
    /// Waits, before the next reply of ticket is made into speech, till less than AHEAD is left to play: replies are
    /// made faster than they're heard, and none of what's said is dropped. False: it's not to be said any more
    /// (interrupted, or the call's over).
    #[cfg(any(test, feature = "desktop"))]
    fn wait_for_room(&self, ticket: u64, over: impl Fn() -> bool) -> bool {
        loop {
            if ticket != self.ticket() || over() {
                return false;
            }
            {
                let mut buf = self.buffer.lock().unwrap();
                if buf.len() < AHEAD {
                    // (the room a long reply took given back once it's been heard)
                    if buf.is_empty() && buf.capacity() > AHEAD {
                        *buf = VecDeque::new();
                    }
                    return true;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
    }
}
#[cfg(any(test, feature = "desktop"))]
fn resample(input: &[f32], from: u32, to: u32, phase: &mut u32, mut out: impl FnMut(f32)) {
    for &x in input {
        *phase += to;
        while *phase >= from {
            *phase -= from;
            out(x)
        }
    }
}
#[cfg(feature = "desktop")]
type Frames = mpsc::Receiver<Vec<f32>>;
type Commands = UnboundedReceiver<(u64, String)>;
#[cfg(feature = "desktop")]
fn devices(
    mic: mpsc::Sender<Vec<f32>>,
    output: Playback,
    events: Events,
) -> Result<(cpal::Stream, cpal::Stream)> {
    let capture = microphone(mic, events.clone(), output.received.clone(), output.mic_muted.clone(), output.mic_level.clone())?;
    let speaker = cpal::default_host()
        .default_output_device()
        .with_context(|| client_core::copy::say("speech.no_output_device", &[]))?;
    let oc = speaker.default_output_config()?;
    if oc.sample_format() != cpal::SampleFormat::F32 {
        bail!(client_core::copy::say("speech.output_not_float", &[]))
    }
    let or = oc.sample_rate().0;
    let outch = oc.channels() as usize;
    let err = move |e: cpal::StreamError| {
        let _ = events.send(Event::Failed(e.to_string()));
    };
    let mut read = 0;
    let play = speaker.build_output_stream(
        &oc.config(),
        move |dst: &mut [f32], _| {
            let Ok(mut buf) = output.buffer.try_lock() else {
                dst.fill(0.);
                return;
            };
            for f in dst.chunks_exact_mut(outch) {
                f.fill(buf.front().copied().unwrap_or_default());
                read += 48000;
                while read >= or {
                    buf.pop_front();
                    read -= or;
                }
            }
        },
        err,
        None,
    )?;
    play.play()?;
    Ok((capture, play))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interruption_invalidates_late_audio() {
        let play = Playback::default();
        let old = play.ticket();
        assert!(play.push(old, &[0.2; 120], 24000));
        assert_eq!(play.buffer.lock().unwrap().len(), 240);
        play.clear();
        assert!(!play.push(old, &[0.5], 24000));
        assert!(play.buffer.lock().unwrap().is_empty());
    }
    #[test]
    fn a_live_calls_audio_not_played_is_kept_to_the_newest() {
        let play = Playback::default();
        for second in 0..60 {
            assert!(play.push_live(0, &[second as f32; RATE]));
        }
        let buf = play.buffer.lock().unwrap();
        assert_eq!((buf.len(), buf.front(), buf.back()), (LIVE_MOST, Some(&50.), Some(&59.)));
    }
    #[test]
    fn the_next_reply_waits_till_what_was_said_is_nearly_heard_and_none_is_dropped() {
        let play = Playback::default();
        assert!(play.push(0, &vec![0.2; AHEAD + RATE], RATE as u32));
        let (told, heard) = std::sync::mpsc::channel();
        let waiting = play.clone();
        let next = std::thread::spawn(move || {
            told.send(()).unwrap();
            waiting.wait_for_room(0, || false)
        });
        heard.recv().unwrap();
        std::thread::sleep(std::time::Duration::from_millis(120));
        assert!(!next.is_finished());
        assert_eq!(play.buffer.lock().unwrap().len(), AHEAD + RATE);
        // (all of it heard: the next goes on, and the room it took is given back)
        play.buffer.lock().unwrap().clear();
        assert!(next.join().unwrap());
        assert!(play.buffer.lock().unwrap().capacity() <= AHEAD);
    }
    #[test]
    fn a_reply_waiting_its_turn_goes_when_interrupted_or_the_call_ends() {
        let play = Playback::default();
        assert!(play.push(0, &vec![0.2; AHEAD], RATE as u32));
        assert!(!play.wait_for_room(0, || true));
        let waiting = play.clone();
        let next = std::thread::spawn(move || waiting.wait_for_room(0, || false));
        play.clear();
        assert!(!next.join().unwrap());
    }
}

pub fn decision(text: &str) -> Option<bool> {
    match text
        .trim()
        .trim_end_matches(['.', '!'])
        .to_ascii_lowercase()
        .as_str()
    {
        "approve request" | "approve this request" => Some(true),
        "deny request" | "deny this request" => Some(false),
        _ => None,
    }
}

pub fn prose(text: &str) -> String {
    text.split("```")
        .step_by(2)
        .collect::<Vec<_>>()
        .join(" ")
        .replace(['*', '`', '#'], "")
        .trim()
        .chars()
        .take(1000)
        .collect()
}

#[cfg(feature = "desktop")]
fn microphone(
    mic: mpsc::Sender<Vec<f32>>,
    events: Events,
    received: Arc<std::sync::atomic::AtomicBool>,
    muted: Arc<std::sync::atomic::AtomicBool>,
    level: Arc<std::sync::atomic::AtomicU32>,
) -> Result<cpal::Stream> {
    #[cfg(target_os = "macos")]
    microphone_macos::authorize()?;
    if events.is_closed() {
        bail!("Voice stopped");
    }
    // (weak: a dictation stopped in its first 5 s must not wait on this warning to end)
    let warn = events.downgrade();
    use cpal::SampleFormat;
    let host = cpal::default_host();
    let input = host.default_input_device().context("No microphone")?;
    let ic = input.default_input_config()?;
    if ic.sample_format() != SampleFormat::F32 {
        bail!("Select a floating-point audio device")
    }
    let ir = ic.sample_rate().0;
    let inch = ic.channels() as usize;
    let err = move |e: cpal::StreamError| {
        let _ = events.send(Event::Failed(e.to_string()));
    };
    let heard = received.clone();
    let mut pending = Vec::with_capacity(960);
    let mut phase = 0;
    let capture = input
        .build_input_stream(
            &ic.config(),
            move |data: &[f32], _| {
                if !heard.load(Ordering::Relaxed) && data.iter().any(|v| *v != 0.) {
                    heard.store(true, Ordering::Relaxed);
                }
                // (muted: silence sent in its place, its level none; the stream and the call go on)
                let silent = muted.load(Ordering::Relaxed);
                let rms = if silent || data.is_empty() {
                    0.
                } else {
                    (data.iter().map(|v| v * v).sum::<f32>() / data.len() as f32).sqrt()
                };
                level.store(rms.to_bits(), Ordering::Relaxed);
                for frame in data.chunks_exact(inch) {
                    let first = if silent { [0f32] } else { [frame[0]] };
                    resample(&first, ir, 48000, &mut phase, |x| {
                        pending.push(x);
                        if pending.len() == 960 {
                            let _ = mic
                                .try_send(std::mem::replace(&mut pending, Vec::with_capacity(960)));
                        }
                    });
                }
            },
            err.clone(),
            None,
        )
        .context("Microphone unavailable. Check microphone access for Baude")?;
    capture
        .play()
        .context("Cannot start microphone. Check microphone access for Baude")?;
    let weak = Arc::downgrade(&received);
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(5));
        if weak
            .upgrade()
            .is_some_and(|flag| !flag.load(Ordering::Relaxed))
        {
            let Some(warn) = warn.upgrade() else { return };
            let _ = warn.send(Event::Status(
                "No microphone signal. Check input, mute and microphone permissions.".into(),
            ));
        }
    });
    Ok(capture)
}
