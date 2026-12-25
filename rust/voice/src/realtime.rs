//! Codex owns subscription authentication and SDP signalling. Media flows
//! through the peer directly; no credentials or recording enter Baude's wire.
use super::*;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use webrtc::dtls_transport::dtls_transport_state::RTCDtlsTransportState as Dtls;
use webrtc::ice_transport::ice_connection_state::RTCIceConnectionState as Ice;

use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    process::{ChildStdin, Command},
};
use webrtc::{
    api::{
        APIBuilder,
        media_engine::{MIME_TYPE_OPUS, MediaEngine},
    },
    media::Sample,
    peer_connection::sdp::session_description::RTCSessionDescription,
    rtp_transceiver::rtp_codec::RTCRtpCodecCapability,
    track::track_local::track_local_static_sample::TrackLocalStaticSample,
};

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    #[default]
    Microphone,
    SigningIn,
    Starting,
    Connecting,
    Connected,
    Reconnecting,
    WaitingForAudio,
    RetryingAudio,
    NoAudio,
}

impl Connection {
    /// Desktop preview scenes without opening a device or connecting to Codex.
    pub fn scene(state: &str) -> Option<Self> {
        match state {
            "rtc-connecting" => Some(Self::Connecting),
            "rtc-connected" => Some(Self::Connected),
            "rtc-no-audio" => Some(Self::NoAudio),
            _ => None,
        }
    }

    /// What it's called on screen. The daemon, which only passes a call on, says its code (it carries no copy).
    #[cfg(feature = "desktop")]
    pub fn label(self) -> String {
        let key = match self {
            Self::Microphone => "speech.line_microphone",
            Self::SigningIn => "speech.line_signing_in",
            Self::Starting => "speech.line_starting",
            Self::Connecting => "speech.line_connecting",
            Self::Connected => "speech.line_connected",
            Self::Reconnecting => "speech.line_reconnecting",
            Self::WaitingForAudio => "speech.line_waiting",
            Self::RetryingAudio => "speech.line_retrying",
            Self::NoAudio => "speech.line_no_audio",
        };
        client_core::copy::say(key, &[])
    }
    #[cfg(not(feature = "desktop"))]
    pub fn label(self) -> String {
        self.code().to_owned()
    }

    /// Forward stable identifiers. The receiving desktop owns user-visible copy.
    pub fn code(self) -> &'static str {
        match self {
            Self::Microphone => "microphone",
            Self::SigningIn => "signing_in",
            Self::Starting => "starting",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Reconnecting => "reconnecting",
            Self::WaitingForAudio => "waiting_for_audio",
            Self::RetryingAudio => "retrying_audio",
            Self::NoAudio => "no_audio",
        }
    }

    fn status(self, relay: bool) -> Event {
        Event::Status(if relay { self.code().to_owned() } else { self.label() })
    }

    pub fn online(self) -> bool {
        matches!(
            self,
            Self::Connected | Self::WaitingForAudio | Self::RetryingAudio | Self::NoAudio
        )
    }
}

// RTP uses ICE and DTLS. The optional events channel accelerates barge-in,
// but Codex delivers transcripts and speech commands over the CLI.
fn media_ready(ice: Ice, dtls: Dtls) -> Result<bool> {
    if matches!(ice, Ice::Failed | Ice::Closed) || matches!(dtls, Dtls::Failed | Dtls::Closed) {
        bail!("WebRTC audio disconnected. Restart voice.")
    }
    Ok(matches!(ice, Ice::Connected | Ice::Completed) && dtls == Dtls::Connected)
}

#[derive(Debug, PartialEq)]
enum Exit {
    TransportClosed,
    Stopped,
    Retry,
}

// Realtime owns the conversation. A native handoff or an explicit
// request for Codex can send work. Never use the assistant's caption.
#[derive(Default)]
struct Conversation {
    partial: String,
    delegated: std::collections::HashSet<String>,
    // Either notification may arrive first. Match punctuation changes
    // without suppressing a deliberate repeat in a later utterance.
    dispatched: Option<String>,
}

impl Conversation {
    fn delta(&mut self, delta: &str) {
        if self.partial.is_empty() {
            self.dispatched = None;
        }
        self.partial.push_str(delta);
    }

    fn dispatch(&mut self, text: &str, native: bool) -> Option<String> {
        let words = text
            .split_whitespace()
            .map(|w| {
                w.trim_matches(|c: char| c.is_ascii_punctuation())
                    .to_ascii_lowercase()
            })
            .collect::<Vec<_>>()
            .join(" ");
        let command = words.strip_prefix("please ").unwrap_or(&words);
        if !native && !command.starts_with("ask codex to ") {
            return None;
        }
        if self.dispatched.as_ref() == Some(&words) {
            return None;
        }
        self.dispatched = Some(words);
        Some(text.to_owned())
    }

    fn handoff(&mut self, item: &Value) -> Option<String> {
        if item["type"] != "handoff_request" {
            return None;
        }
        let id = item["handoff_id"].as_str()?;
        let text = item["input_transcript"].as_str()?.trim();
        if id.is_empty()
            || text.is_empty()
            || decision(text).is_some()
            || !self.delegated.insert(id.to_owned())
        {
            return None;
        }
        self.dispatch(text, true)
    }
}

// A short rising, softly decaying cue goes straight to the speaker. It
// never counts as a model response or enters the microphone transport.
pub(super) fn connected_chime(output: &Playback) {
    let mut buffer = output.buffer.lock().unwrap();
    for i in 0..8640 {
        let t = i as f32 / 48000.;
        let note = |offset: f32, hz: f32| {
            let time = (t - offset).max(0.);
            let fade = (time * 200.).min(1.) * (-30. * time).exp() * ((0.18 - t) * 100.).min(1.);
            (std::f32::consts::TAU * hz * time).sin() * fade
        };
        buffer.push_back(0.085 * (note(0., 660.) + note(0.047, 990.)));
    }
}

async fn write(pipe: &mut ChildStdin, msg: Value) -> Result<()> {
    pipe.write_all(format!("{msg}\n").as_bytes()).await?;
    Ok(())
}
async fn append_speech(pipe: &mut ChildStdin, id: u64, thread: &str, text: &str) -> Result<()> {
    write(pipe, json!({"id":id,"method":"thread/realtime/appendSpeech","params":{"threadId":thread,"text":text}})).await
}

// If Silero is already installed, cut audio at the microphone without waiting
// for the network. A subscription-only installation still works without it.
#[cfg(feature = "desktop")]
#[derive(Default)]
pub(super) struct LocalOnset {
    samples: Vec<f32>,
    pub(super) talking: bool,
}
#[cfg(feature = "desktop")]
impl LocalOnset {
    pub(super) fn heard(
        &mut self,
        vad: &sherpa_onnx::VoiceActivityDetector,
        frame: &[f32],
    ) -> bool {
        self.samples
            .extend(frame.chunks_exact(3).map(|s| (s[0] + s[1] + s[2]) / 3.));
        if self.samples.len() < 512 {
            return false;
        }
        vad.accept_waveform(&self.samples[..512]);
        self.samples.drain(..512);
        while !vad.is_empty() {
            vad.pop()
        }
        let started = vad.detected() && !self.talking;
        self.talking = vad.detected();
        started
    }
}

fn codex(exe: Option<&std::path::Path>) -> Result<tokio::process::Child> {
    let mut paths =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    paths.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
    let child = Command::new(exe.unwrap_or_else(|| std::path::Path::new("codex")))
        .env("PATH", std::env::join_paths(paths)?)
        .arg("app-server")
        .env_remove("OPENAI_API_KEY")
        .env_remove("CODEX_API_KEY")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .context("Start Codex CLI (codex login with ChatGPT)")?;

    Ok(child)
}

/// Read on opening the Codex palette. Only an explicit account voice pick writes.
#[cfg(feature = "desktop")]
pub async fn account_voices(pick: Option<String>) -> Result<picker::Account> {
    tokio::time::timeout(Duration::from_secs(12),async {
        let mut child=codex(None)?;
        let mut input=child.stdin.take().unwrap();
        let mut lines=BufReader::new(child.stdout.take().unwrap()).lines();
        write(&mut input,json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"baude_voice","version":"0.1.0"},"capabilities":{"experimentalApi":true}}})).await?;
        while let Some(line)=lines.next_line().await? {
            let msg:Value=serde_json::from_str(&line)?;
            if let Some(error)=msg["error"]["message"].as_str(){bail!("{error}")}
            match msg["id"].as_u64() {
                Some(1)=>{
                    write(&mut input,json!({"method":"initialized"})).await?;
                    if let Some(voice)=&pick {
                        write(&mut input,json!({"id":2,"method":"account/voiceSettings/write","params":{"voice":voice}})).await?;
                        continue;
                    }
                }
                Some(2)=>{}
                Some(3)=>{
                    let result=&msg["result"];
                    let selected=result["selected"].as_str().context("Missing Codex voice")?.to_owned();
                    let voices=result["voices"].as_array().context("Missing Codex voices")?.iter().filter_map(|v|Some((v["voice"].as_str()?.to_owned(),v["name"].as_str()?.to_owned()))).collect();
                    return Ok(picker::Account::Ready{selected,voices});
                }
                _=>continue,
            }
            write(&mut input,json!({"id":3,"method":"account/voiceSettings/read","params":{}})).await?;
        }
        bail!("Codex voice settings unavailable")
    }).await?
}

const CALL_INSTRUCTIONS: &str = concat!(
    "You are speaking in Baude. ",
    "You must use your native delegation to Codex for every request to switch, transfer, connect or hand over to Meta Shell, a bot or a chat. ",
    "These are software operations, never a request to disconnect this audio transport. ",
    "Send the original request to Codex as a task immediately. ",
    "Never answer a transfer request yourself. ",
    "Never say you are switching, never end the session to perform a transfer. ",
    "For example, when asked to hand over to Meta Shell, delegate a task to Codex to invoke the Baude voice tool with action meta. ",
    "The active chat or Meta has a voice tool to hand the call to any chat or bot by its name or title in one step (switch), back to whoever handed it over (back), to the Meta shell (meta), or end the call. ",
    "Bots and Meta can also control Baude windows and panes with the frame tool. ",
    "Delegate requests for these actions to the active agent immediately, even when phrased indirectly. ",
    "Do not claim an action happened before its result. ",
    "Answer ordinary conversation directly. ",
    "Prior messages are chat history for context. ",
    "Do not speak or act on them until the user speaks. ",
);

enum Source {
    #[cfg(feature = "desktop")]
    Microphone(Frames),
    Relay(mpsc::Receiver<Vec<u8>>),
}

enum Audio {
    #[cfg(feature = "desktop")]
    Samples(Vec<f32>),
    Opus(Vec<u8>),
}

impl Source {
    async fn recv(&mut self) -> Option<Audio> {
        match self {
            #[cfg(feature = "desktop")]
            Self::Microphone(rx) => rx.recv().await.map(Audio::Samples),
            Self::Relay(rx) => rx.recv().await.map(Audio::Opus),
        }
    }
}

/// The provider hosts the Codex process and WebRTC. Do not open a sound
/// device, load recognition models, or decode the caller's Opus packets.
pub async fn forward(
    exe: &std::path::Path,
    frames: mpsc::Receiver<Vec<u8>>,
    output: mpsc::Sender<Vec<u8>>,
    commands: Commands,
    events: Events,
    history: Vec<(&'static str, String)>,
) -> Result<()> {
    let play = Playback {
        relay: Some(output),
        ..Default::default()
    };
    run_media(
        Source::Relay(frames),
        play,
        commands,
        events,
        move || history.clone(),
        Some(exe),
    )
    .await
}

#[cfg(feature = "desktop")]
pub async fn run(
    frames: Frames,
    play: Playback,
    commands: Commands,
    events: Events,
    history: impl Fn() -> Vec<(&'static str, String)> + Send + Sync,
) -> Result<()> {
    run_media(
        Source::Microphone(frames),
        play,
        commands,
        events,
        history,
        None,
    )
    .await
}

async fn run_media(
    mut frames: Source,
    play: Playback,
    mut commands: Commands,
    events: Events,
    history: impl Fn() -> Vec<(&'static str, String)> + Send + Sync,
    exe: Option<&std::path::Path>,
) -> Result<()> {
    let mut last_reconnect = None;
    // The standalone voice harness also enters here without a desktop main.
    init_tls();
    // A stalled negotiation needs new ICE credentials, sockets and a new
    // Codex offer. Keep the mic and command receiver across the single retry.
    let mut deadline = tokio::time::Instant::now() + Duration::from_secs(30);
    let mut retry = false;
    loop {
        if events.is_closed() {
            return Ok(());
        }
        match attempt(
            &mut frames,
            play.clone(),
            &mut commands,
            events.clone(),
            retry,
            deadline,
            &history,
            exe,
        )
        .await?
        {
            Exit::Stopped => return Ok(()),
            Exit::TransportClosed => {
                // A tool may still be running in the owning chat. Keep its
                // lease alive and let a transfer cancel the reconnect.
                if events.is_closed() {
                    return Ok(());
                }
                let now = tokio::time::Instant::now();
                if last_reconnect
                    .is_some_and(|last| now.duration_since(last) < Duration::from_secs(30))
                {
                    bail!("Codex voice lost its connection again. Please reconnect.");
                }
                last_reconnect = Some(now);
                play.clear();
                play.hearing.store(false, Ordering::Relaxed);
                *play.connection.lock().unwrap() = Connection::Reconnecting;
                let _ = events.send(Connection::Reconnecting.status(play.relay.is_some()));
                tokio::select! {
                    _ = events.closed() => return Ok(()),
                    _ = tokio::time::sleep(Duration::from_millis(450)) => {}
                }
                deadline = tokio::time::Instant::now() + Duration::from_secs(30);
                retry = true;
            }
            Exit::Retry if !retry && tokio::time::Instant::now() < deadline => retry = true,
            Exit::Retry => bail!("WebRTC could not connect. Check your network and try again."),
        }
    }
}

async fn attempt(
    frames: &mut Source,
    play: Playback,
    commands: &mut Commands,
    events: Events,
    retry: bool,
    deadline: tokio::time::Instant,
    history: &(impl Fn() -> Vec<(&'static str, String)> + Send + Sync),
    exe: Option<&std::path::Path>,
) -> Result<Exit> {
    let started = Instant::now();
    let debug = std::env::var_os("BAUDE_VOICE_DEBUG").is_some();
    let trace = |stage: &str| {
        if debug {
            eprintln!(
                "Baude Realtime +{}ms {stage}",
                started.elapsed().as_millis()
            );
        }
    };
    let connection = play.connection.clone();
    let relay = play.relay.is_some();
    let phase = |next: Connection| {
        let mut current = connection.lock().unwrap();
        if *current != next {
            *current = next;
            trace(next.code());
            let _ = events.send(next.status(relay));
        }
    };
    phase(if retry {
        Connection::Reconnecting
    } else {
        Connection::SigningIn
    });
    let mut engine = MediaEngine::default();
    engine.register_default_codecs()?;
    let registry = webrtc::api::interceptor_registry::register_default_interceptors(
        webrtc::interceptor::registry::Registry::new(),
        &mut engine,
    )?;
    let mut settings = webrtc::api::setting_engine::SettingEngine::default();
    // webrtc-ice 0.14 suppresses binding requests when both directions
    // have recent media. With continuous 20 ms Opus packets its default
    // idle threshold can starve ICE consent checks for the entire call.
    settings.set_ice_timeouts(None, None, Some(Duration::from_millis(20)));
    // macOS link-local IPv6 addresses cannot bind without an interface scope.
    settings.set_ip_filter(Box::new(
        |ip| !matches!(ip, std::net::IpAddr::V6(v6) if v6.is_unicast_link_local()),
    ));
    let api = APIBuilder::new()
        .with_media_engine(engine)
        .with_setting_engine(settings)
        .with_interceptor_registry(registry)
        .build();
    let pc = api.new_peer_connection(Default::default()).await?;
    let track = Arc::new(TrackLocalStaticSample::new(
        RTCRtpCodecCapability {
            mime_type: MIME_TYPE_OPUS.into(),
            clock_rate: 48000,
            channels: 2,
            ..Default::default()
        },
        "audio".into(),
        "baude".into(),
    ));
    let sender = pc.add_track(track.clone()).await?;
    let data = pc.create_data_channel("oai-events", None).await?;
    let interrupt = play.clone();
    let onset = events.clone();
    data.on_message(Box::new(move |message| {
        if let Ok(value) = serde_json::from_slice::<Value>(&message.data) {
            match value["type"].as_str() {
                Some("input_audio_buffer.speech_started") => {
                    interrupt.hearing.store(true, Ordering::Relaxed);
                    interrupt.realtime_onset();
                    let _ = onset.send(Event::SpeechStarted);
                }
                Some("input_audio_buffer.speech_stopped") => {
                    interrupt.hearing.store(false, Ordering::Relaxed)
                }
                _ => {}
            }
        }
        Box::pin(async {})
    }));
    let playback = play.clone();
    // V3 streams its own replies before the final transcript. Do not
    // gate inbound media on an appendSpeech request from the chat.
    pc.on_track(Box::new(move |remote, _, _| {
        let output = play.clone();
        Box::pin(async move {
            if let Some(relay) = &output.relay {
                while let Ok((packet, _)) = remote.read_rtp().await {
                    *output.audible.lock().unwrap() = Some(Instant::now());
                    if relay.try_send(packet.payload.to_vec()).is_err() && relay.is_closed() {
                        break;
                    }
                }
                return;
            }
            #[cfg(feature = "desktop")]
            {
                let Ok(mut decoder) = opus::Decoder::new(48000, opus::Channels::Mono) else {
                    return;
                };
                let mut buf = [0f32; 5760];
                while let Ok((packet, _)) = remote.read_rtp().await {
                    if let Ok(n) = decoder.decode_float(&packet.payload, &mut buf, false) {
                        output.push_live(output.ticket(), &buf[..n]);
                    }
                }
            }
        })
    }));
    let result = async {
        let offer = pc.create_offer(None).await?;
        let mut gathering = pc.gathering_complete_promise().await;
        pc.set_local_description(offer).await?;
        let _ = tokio::time::timeout(Duration::from_secs(3), gathering.recv()).await;
        let sdp = pc
            .local_description()
            .await
            .context("Missing audio offer")?
            .sdp;
        let mut child = codex(exe)?;
        let mut input = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        write(&mut input,json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"baude_voice","version":"0.1.0"},"capabilities":{"experimentalApi":true}}})).await?;
        let mut thread = String::new();
        let mut id = 4_u64;
        #[cfg(feature="desktop")]
        let mut encoder = opus::Encoder::new(48000, opus::Channels::Mono, opus::Application::Voip)?;
        let mut ready = false;
        let mut conversation = Conversation::default();
        let mut interrupted = std::collections::HashSet::new();
        let mut monitor = tokio::time::interval(Duration::from_millis(50));
        monitor.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut waiting: Option<(u64, Instant, Option<String>)> = None;

        #[cfg(feature="desktop")]
        let mut local_onset=LocalOnset::default();
        #[cfg(feature="desktop")]
        let detector=if playback.relay.is_none() && local::root().join("silero_vad.onnx").is_file() {local::vad(true).ok()} else {None};
        #[cfg(feature="desktop")]
        let detect_remote = detector.is_none();
        #[cfg(not(feature="desktop"))]
        let detect_remote = true;
        let mut negotiating = false;
        let mut last_state = None;
        let mut can_retry = !retry;
        let transport = pc.dtls_transport();
        let timeout = tokio::time::sleep_until(deadline);
        tokio::pin!(timeout);
        let mut rtcp = [0u8; 1500];
        loop {
            let line = tokio::select! {
               _ = events.closed() => break,
               _ = &mut timeout, if !ready => {
                   if negotiating {
                       trace(&format!("audio timeout (ICE {}, DTLS {}, data {})", pc.ice_connection_state(), transport.state(), data.ready_state()));
                       if can_retry { return Ok(Exit::Retry); }
                       if !matches!(pc.ice_connection_state(), Ice::Connected | Ice::Completed) {
                           bail!("WebRTC could not reach the audio server. Check your network and try again.")
                       }
                       bail!("WebRTC could not establish secure audio. Try again.")
                   }
                   if *connection.lock().unwrap() == Connection::SigningIn {
                       bail!("Codex sign-in timed out. Check your Codex login and try again.")
                   }
                   bail!("Codex did not start WebRTC in time. Try again.")
               }
               _ = monitor.tick() => {
                   let state = (pc.ice_connection_state(), transport.state(), data.ready_state());
                   if debug && last_state != Some(state) {
                       trace(&format!("ICE {}, DTLS {}, data {}", state.0, state.1, state.2));
                       last_state = Some(state);
                   }
                   if !negotiating { continue; }
                   let online = match media_ready(state.0, state.1) {
                       Err(_) if can_retry => return Ok(Exit::Retry),
                       result => result?,
                   };
                   if ready != online {
                       ready = online;
                       if ready {
                           // A connected call has its own recovery policy.
                           can_retry = false;
                           if playback.relay.is_none() { connected_chime(&playback); }
                           phase(Connection::Connected);
                       } else {
                           phase(Connection::Reconnecting);
                           timeout.as_mut().reset(tokio::time::Instant::now() + Duration::from_secs(12));
                       }
                   }
                   if ready {
                       if let Some((ticket, since, retry)) = &mut waiting {
                           if *ticket != playback.ticket() || playback.audible.lock().unwrap().is_some_and(|t| t >= *since) {
                               phase(Connection::Connected);
                               waiting = None;
                           } else if since.elapsed() >= Duration::from_secs(5) {
                               // The server can acknowledge appendSpeech without returning media.
                               // Retry only the speech request, never the chat turn.
                               if let Some(text) = retry.take() {
                                   phase(Connection::RetryingAudio);
                                   *since = Instant::now();
                                   id += 1;
                                   append_speech(&mut input, id, &thread, &text).await?;
                               } else {
                                   phase(Connection::NoAudio);
                               }
                           }
                       }
                   }
                   continue;
               }
               cmd = commands.recv(), if ready => {
                   if let Some((ticket, text)) = cmd {
                       let ticket = if playback.relay.is_some() {playback.ticket()} else {ticket};
                       if ticket != playback.ticket() { continue; }
                       phase(Connection::WaitingForAudio);
                       id += 1;
                       append_speech(&mut input, id, &thread, &text).await?;
                       waiting = Some((ticket, Instant::now(), Some(text)));
                       continue;
                   }
                   break;
               }
               result = sender.read(&mut rtcp), if ready => {
                   result?;
                   continue;
               }
               frame = frames.recv() => {
                   let frame = frame.context("Microphone disconnected")?;
                   if ready {
                       let data = match frame {
                           Audio::Opus(packet) => packet.into(),
                           #[cfg(feature="desktop")]
                           Audio::Samples(frame) => {
                               if let Some(vad) = &detector && local_onset.heard(vad, &frame) {
                                   playback.realtime_onset();
                                   let _ = events.send(Event::SpeechStarted);
                               }
                               if detector.is_some() {
                                   playback.hearing.store(local_onset.talking, Ordering::Relaxed);
                               }
                               let mut bytes = [0u8;4000];
                               let n = encoder.encode_float(&frame, &mut bytes)?;
                               bytes[..n].to_vec().into()
                           }
                       };
                       track.write_sample(&Sample {
                           data,
                           duration: Duration::from_millis(20),
                           ..Default::default()
                       }).await?;
                   }
                   continue;
               }
               line = lines.next_line() => line,
            };
            let line = line?.context("Codex disconnected. Restart voice.")?;
            let msg: Value = serde_json::from_str(&line).context("Invalid response from Codex CLI")?;
            // The temporary signalling thread can finish before its interrupt arrives.
            if msg.get("method").is_none() && msg["id"].as_u64().is_some_and(|id| interrupted.remove(&id)) {
                continue;
            }
            if let Some(error) = msg["error"]["message"].as_str() {
                let operation = match msg["id"].as_u64() {
                    Some(1) => "initializing the CLI",
                    Some(2) => "checking sign-in",
                    Some(3) => "creating the voice thread",
                    Some(4) => "starting WebRTC",
                    _ => "requesting reply audio",
                };
                bail!("Codex failed while {operation}: {error}")
            }
            let p = &msg["params"];
            if let Some(method) = msg["method"].as_str() {
                match method {
                    "thread/realtime/sdp" => {
                        let sdp = p["sdp"].as_str().context("Missing SDP answer")?;
                        let answer = RTCSessionDescription::answer(sdp.into())?;
                        pc.set_remote_description(answer).await?;
                        negotiating = true;
                        if !retry { phase(Connection::Connecting); }
                        let seconds = if retry { 12 } else { 7 };
                        timeout.as_mut().reset(deadline.min(tokio::time::Instant::now() + Duration::from_secs(seconds)));
                    }
                    "thread/realtime/closed" if p["reason"] == "transport_closed" => return Ok(Exit::TransportClosed),
                    "thread/realtime/error" if p["message"] == "transport_closed" => return Ok(Exit::TransportClosed),
                    "thread/realtime/error" => bail!("Codex Realtime: {}", p["message"].as_str().unwrap_or("unknown error")),
                    "thread/realtime/closed" => bail!("Codex ended the call: {}", p["reason"]),
                    "thread/realtime/transcript/delta" if p["role"]=="user" => {
                        if let Some(delta) = p["delta"].as_str() {
                            if conversation.partial.is_empty() {
                                trace("first transcript delta");
                                if detect_remote || playback.muted.load(Ordering::SeqCst) {
                                    playback.realtime_onset();
                                    let _ = events.send(Event::SpeechStarted);
                                }
                            }
                            conversation.delta(delta);
                            let _ = events.send(Event::Partial(conversation.partial.clone()));
                        }
                    }
                    "thread/realtime/transcript/done" => {
                        if let Some(text) = p["text"].as_str() {
                            let event = if p["role"] == "user" {
                                trace("final transcript received");
                                conversation.partial.clear();
                                let text = text.trim();
                                let _ = events.send(Event::Transcript(text.to_owned()));
                                if let Some(request) = conversation.dispatch(text, false) {
                                    trace("explicit request delegated to Baude");
                                    let _ = events.send(Event::Said(request));
                                }
                                continue;
                            } else {
                                Event::Caption(text.into())
                            };
                            let _ = events.send(event);
                        }
                    }
                    "thread/realtime/itemAdded" => {
                        if let Some(text) = conversation.handoff(&p["item"]) {
                            trace("work delegated to Baude");
                            let _ = events.send(Event::Said(text));
                        }
                    }
                    // clientManagedHandoffs controls forwarding, but the CLI
                    // also starts a backing turn. Only Baude's selected agent
                    // should do the work. This thread is ephemeral and read-only.
                    "turn/started" if p["threadId"] == thread => {
                        if let Some(turn) = p["turn"]["id"].as_str() {
                            id += 1;
                            interrupted.insert(id);
                            write(&mut input, json!({"id":id,"method":"turn/interrupt",
                                "params":{"threadId":thread,"turnId":turn}})).await?;
                        }
                    }
                    _ if msg.get("id").is_some() => {
                        let error = json!({"code":-32601,"message":"Use the Baude chat for actions"});
                        write(&mut input, json!({"id":msg["id"],"error":error})).await?;
                    }
                    _ => {}
                }
            } else {
                match msg["id"].as_u64() {
                    Some(1) => {
                        write(&mut input, json!({"method":"initialized"})).await?;
                        write(
                            &mut input,
                            json!({"id":2,"method":"account/read","params":{}}),
                        )
                        .await?;
                    }
                    Some(2) => {
                        if msg["result"]["account"]["type"] != "chatgpt" {
                            bail!("Sign into Codex using ChatGPT first")
                        }
                        if !retry { phase(Connection::Starting); }
                        write(&mut input,json!({"id":3,"method":"thread/start","params":{"ephemeral":true,"sandbox":"read-only","approvalPolicy":"never","developerInstructions":"You are the voice interface for Baude. Never run tools or start tasks. Baude handles the chat and all actions."}})).await?;
                    }
                    Some(3) => {
                        thread = msg["result"]["thread"]["id"]
                            .as_str()
                            .context("Missing Codex thread")?
                            .into();
                        let mut items = vec![json!({"role":"developer","text":CALL_INSTRUCTIONS})];
                        for (role, text) in history() {
                            if matches!(role, "user" | "assistant") {
                                items.push(json!({"role":role, "text":text}));
                            }
                        }
                        write(&mut input, json!({
                            "id":4, "method":"thread/realtime/start",
                            "params":{
                                "threadId":thread, "version":"v3", "outputModality":"audio",
                                "includeStartupContext":false, "clientManagedHandoffs":true,
                                "initialItems":items,
                                "transport":{"type":"webrtc","sdp":sdp}
                            }
                        })).await?;
                    }
                    _ => {}
                }
            }
        }
        if !thread.is_empty() {
            let stop = json!({"id":id+1,"method":"thread/realtime/stop","params":{"threadId":thread}});
            let _ = tokio::time::timeout(Duration::from_millis(250), write(&mut input,stop)).await;
        }
        Ok(Exit::Stopped)
    }.await;
    let result = if events.is_closed() {
        Ok(Exit::Stopped)
    } else {
        result
    };
    trace(match &result {
        Ok(Exit::Stopped) => "closed",
        Ok(Exit::TransportClosed) => "realtime transport closed",
        Ok(Exit::Retry) => "retrying with a fresh peer",
        Err(_) => "failed",
    });
    let _ = tokio::time::timeout(Duration::from_secs(1), pc.close()).await;
    result
}
#[test]
fn desktop_dtls_verifier_has_a_provider() {
    // The voice crate links the same two providers as both desktop apps.
    init_tls();
    let installed = rustls::crypto::CryptoProvider::get_default().unwrap();
    init_tls();
    assert!(Arc::ptr_eq(
        installed,
        rustls::crypto::CryptoProvider::get_default().unwrap()
    ));
    // Exercise the same builder as the WebRTC DTLS worker.
    let _ = rustls::client::WebPkiServerVerifier::builder(Arc::new(rustls::RootCertStore::empty()));
}

#[test]
fn only_secure_media_is_required_for_audio() {
    assert!(!media_ready(Ice::Checking, Dtls::New).unwrap());
    assert!(!media_ready(Ice::Connected, Dtls::Connecting).unwrap());
    assert!(media_ready(Ice::Connected, Dtls::Connected).unwrap());
    assert!(media_ready(Ice::Completed, Dtls::Connected).unwrap());
    assert!(!media_ready(Ice::Disconnected, Dtls::Connected).unwrap());
    assert!(media_ready(Ice::Failed, Dtls::Connected).is_err());
    assert!(media_ready(Ice::Connected, Dtls::Closed).is_err());
}

#[cfg(feature = "desktop")]
#[tokio::test]
async fn cancelled_start_never_opens_codex() {
    let (_mic, frames) = mpsc::channel(1);
    let (_speak, commands) = mpsc::unbounded_channel();
    let (events, receiver) = mpsc::unbounded_channel();
    drop(receiver);
    let playback = Playback::default();
    run(frames, playback.clone(), commands, events, Vec::new)
        .await
        .unwrap();
    assert_eq!(*playback.connection.lock().unwrap(), Connection::Microphone);
}

#[test]
fn explicit_request_and_native_handoff_send_only_once() {
    let request = "Please ask Codex to check the branch";
    let item = json!({"type":"handoff_request","handoff_id":"a","input_transcript":request});
    for native_first in [true, false] {
        let mut c = Conversation::default();
        c.delta(request);
        assert!(c.dispatch("What is two plus two?", false).is_none());
        assert!(
            c.dispatch("Don't ask Codex to check the branch", false)
                .is_none()
        );
        let final_text = "Please, ask Codex to check the branch.";
        if native_first {
            assert!(c.handoff(&item).is_some());
        }
        c.partial.clear();
        assert_eq!(c.dispatch(final_text, false).is_some(), !native_first);
        assert!(c.handoff(&item).is_none());
        c.delta(request);
        assert!(c.dispatch(final_text, false).is_some());
    }
}

#[test]
fn native_handoffs_send_work_once() {
    let mut c = Conversation::default();
    let mut item =
        json!({"type":"handoff_request","handoff_id":"a","input_transcript":"check the branch"});
    assert_eq!(c.handoff(&item).as_deref(), Some("check the branch"));
    assert_eq!(c.handoff(&item), None);
    item["handoff_id"] = json!("b");
    item["input_transcript"] = json!("approve request");
    assert_eq!(c.handoff(&item), None);
    assert_eq!(
        c.handoff(&json!({"type":"transcriptSegment","text":"hello"})),
        None
    );
}

#[test]
fn cue_is_not_reply_audio_and_barge_in_allows_the_next_answer() {
    let output = Playback::default();
    connected_chime(&output);
    assert!(output.buffer.lock().unwrap().iter().any(|x| x.abs() > 0.02));
    assert!(output.audible.lock().unwrap().is_none());
    let old = output.ticket();
    output.interrupt();
    assert!(!output.push(output.ticket(), &[0.2; 960], 48000));
    output.realtime_onset();
    assert!(!output.push(old, &[0.2; 960], 48000));
    assert!(output.push(output.ticket(), &[0.2; 960], 48000));
}

#[cfg(feature = "desktop")]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "uses the signed-in Codex subscription and synthetic speech"]
async fn subscription() {
    synthetic_call(None).await;
}

#[cfg(all(unix, feature = "desktop"))]
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires an isolated provider daemon and its signed-in Codex subscription"]
async fn forwarded_subscription() {
    use client_core::connection::{Connection, Endpoint, Identity};
    let path = std::env::var_os("BAUDE_VOICE_TEST_SOCKET").unwrap();
    let conn = Connection::connect(&Endpoint::Unix(path.into()), &Identity::default())
        .await
        .unwrap();
    let list: baude_wire::types::VoiceChoices = conn
        .client
        .call(&baude_wire::types::VoiceSettings::default())
        .await
        .unwrap();
    assert!(list.voices.contains(&list.selected));
    synthetic_call(Some(conn.client.clone())).await;
}

#[cfg(all(test, feature = "desktop"))]
async fn synthetic_call(client: Option<client_core::connection::Client>) {
    let (mic, rx) = mpsc::channel(24);
    let (say, cmd) = mpsc::unbounded_channel();
    let (tx, events) = mpsc::unbounded_channel();
    let play = Playback::default();
    let output = play.clone();
    let (tts, config) = super::local::tts("alba").unwrap();
    let history = || {
        vec![
            ("user", "My project is called Emerald Harbor.".into()),
            ("assistant", "I will remember the project name.".into()),
        ]
    };
    let task = if let Some(client) = client {
        tokio::spawn(super::provider::run(client, rx, play, cmd, tx, history()))
    } else {
        tokio::spawn(run(rx, play, cmd, tx, history))
    };
    let mut call = Call {
        engine: Engine::Codex,
        input: picker::Input::Streaming,
        speak: say,
        events,
        output: output.clone(),
        turns: Default::default(),
        narration: Default::default(),
    };
    tokio::time::timeout(Duration::from_secs(36), async {
        while !call.connection().unwrap().online() {
            if task.is_finished() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap();
    if task.is_finished() {
        task.await.unwrap().unwrap();
        panic!("call ended before connecting");
    }
    for (prompt, delegated, expected, number) in [
        (
            "What is the name of my project?",
            false,
            "emerald",
            "harbor",
        ),
        ("What is two plus two?", false, "four", "4"),
        ("And if you add three to that?", false, "seven", "7"),
        (
            "Please ask Codex to look up the name of the current Git branch.",
            true,
            "purple",
            "purple",
        ),
        ("Hand over to the Meta Shell.", true, "meta", "shell"),
    ] {
        if expected == "meta" {
            // Exercise consent refresh through two 30-second windows.
            let mut cadence = tokio::time::interval(Duration::from_millis(20));
            for _ in 0..2300 {
                cadence.tick().await;
                assert!(call.connection().unwrap().online(), "lost live transport");
                mic.send(vec![0.; 960]).await.unwrap();
            }
        }
        let wav = tts
            .generate_with_config(prompt, &config, None::<fn(&[f32], f32) -> bool>)
            .unwrap();
        let mut samples = vec![0.; 960 * 16];
        resample(
            wav.samples(),
            wav.sample_rate() as u32,
            48000,
            &mut 0,
            |x| samples.push(x),
        );
        let end = samples.len() / 960;
        samples.extend(vec![0.; 48000 * 16]);
        output.buffer.lock().unwrap().clear();
        let mut transcript = false;
        let mut answer = String::new();
        let mut handoff = false;
        let mut audible = false;
        let start = tokio::time::Instant::now();
        for (i, chunk) in samples.chunks_exact(960).enumerate() {
            tokio::time::sleep_until(start + Duration::from_millis(i as u64 * 20)).await;
            if mic.send(chunk.to_vec()).await.is_err() {
                break;
            }
            while let Ok(event) = call.try_event(false, None) {
                match event {
                    Event::Transcript(text) => {
                        eprintln!("user caption {text:?}");
                        transcript |= !text.is_empty();
                    }
                    Event::Said(text) => {
                        assert!(delegated && !handoff, "unexpected chat submission {text}");
                        if expected == "meta" {
                            assert!(text.to_lowercase().contains("meta"), "{text}");
                            // A desktop transfer retires the outgoing call immediately.
                            drop(call);
                            task.await.unwrap().unwrap();
                            return;
                        }
                        assert!(text.to_lowercase().contains("branch"), "{text}");
                        handoff = true;
                        call.resume();
                        call.reply("The active branch is purple lighthouse.", true);
                    }
                    Event::Caption(text) => {
                        eprintln!("assistant caption {text:?}");
                        answer.push_str(&text.to_lowercase());
                    }
                    Event::Failed(e) => panic!("{e}"),
                    _ => {}
                }
            }
            // Consume a speaker frame every 20ms instead of testing whether
            // any samples happened to accumulate over the whole call.
            let mut queue = output.buffer.lock().unwrap();
            let n = queue.len().min(960);
            let peak = queue.drain(..n).map(f32::abs).fold(0., f32::max);
            drop(queue);
            if !audible && peak > 0.02 {
                eprintln!(
                    "first audio {}ms from end of synthetic speech",
                    (i as i64 - end as i64) * 20
                );
                audible = true;
            }
            if audible && transcript && (answer.contains(expected) || answer.contains(number)) {
                break;
            }
        }
        if task.is_finished() {
            task.await.unwrap().unwrap();
            panic!("call ended prematurely");
        }
        assert!(transcript && audible, "no live audio or user transcript");
        assert_eq!(handoff, delegated);
        assert!(
            answer.contains(expected) || answer.contains(number),
            "{answer}"
        );
    }
    drop(call);
    task.await.unwrap().unwrap();
}
