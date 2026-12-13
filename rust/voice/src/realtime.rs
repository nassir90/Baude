//! Codex owns subscription authentication and SDP signalling. Media flows
//! through the peer directly; no credentials or recording enter Baude's wire.
use super::*;
use serde_json::{Value, json};
use std::time::Duration;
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

async fn write(pipe: &mut ChildStdin, msg: Value) -> Result<()> {
    pipe.write_all(format!("{msg}\n").as_bytes()).await?;
    Ok(())
}
// If Silero is already installed, cut audio at the microphone without waiting
// for the network. A subscription-only installation still works without it.
#[derive(Default)]
struct LocalOnset {
    samples: Vec<f32>,
    talking: bool,
}
impl LocalOnset {
    fn heard(&mut self, vad: &sherpa_onnx::VoiceActivityDetector, frame: &[f32]) -> bool {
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

fn codex() -> Result<tokio::process::Child> {
    let mut paths =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect::<Vec<_>>();
    paths.extend(["/opt/homebrew/bin".into(), "/usr/local/bin".into()]);
    let child = Command::new("codex")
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
pub async fn account_voices(pick: Option<String>) -> Result<picker::Account> {
    tokio::time::timeout(Duration::from_secs(12),async {
        let mut child=codex()?;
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

pub async fn run(
    mut frames: Frames,
    play: Playback,
    mut commands: Commands,
    events: Events,
) -> Result<()> {
    let _ = events.send(Event::Status("Connecting Codex…".into()));
    let mut engine = MediaEngine::default();
    engine.register_default_codecs()?;
    let api = APIBuilder::new().with_media_engine(engine).build();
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
                    interrupt.interrupt();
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
    // Only relay speech requested by this chat. The realtime peer can
    // otherwise acknowledge a fragment while Baude is still composing it.
    // Speech onset invalidates the ticket before any later RTP can play.
    let requested = Arc::new(AtomicU64::new(u64::MAX));
    let remote_ticket = requested.clone();
    pc.on_track(Box::new(move |remote, _, _| {
        let output = play.clone();
        let remote_ticket = remote_ticket.clone();
        Box::pin(async move {
            let Ok(mut decoder) = opus::Decoder::new(48000, opus::Channels::Mono) else {
                return;
            };
            let mut buf = [0f32; 5760];
            while let Ok((packet, _)) = remote.read_rtp().await {
                if let Ok(n) = decoder.decode_float(&packet.payload, &mut buf, false) {
                    output.push(remote_ticket.load(Ordering::SeqCst), &buf[..n], 48000);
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
        let mut child=codex()?;
        let mut input = child.stdin.take().unwrap();
        let mut lines = BufReader::new(child.stdout.take().unwrap()).lines();
        write(&mut input,json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"baude_voice","version":"0.1.0"},"capabilities":{"experimentalApi":true}}})).await?;
        let mut thread = String::new();
        let mut id = 4;
        let mut encoder = opus::Encoder::new(48000, opus::Channels::Mono, opus::Application::Voip)?;
        let mut ready = false;
        let mut partial = String::new();
        let mut local_onset=LocalOnset::default();
        let detector=if local::root().join("silero_vad.onnx").is_file() {local::vad(true).ok()} else {None};
        let mut pending = VecDeque::new();
        let timeout = tokio::time::sleep(Duration::from_secs(30));
        tokio::pin!(timeout);
        let mut rtcp = [0u8; 1500];
        loop {
            if ready && let Some((ticket,text)) = pending.pop_front() {
                if ticket != playback.ticket() { continue }
                requested.store(ticket, Ordering::SeqCst);
                id += 1;
                write(&mut input,json!({"id":id,"method":"thread/realtime/appendSpeech","params":{"threadId":thread,"text":text}})).await?;
            }
            let line = tokio::select! {
               _ = &mut timeout, if !ready => bail!("Codex voice connection timed out"),
               cmd = commands.recv() => {
                   if let Some(text) = cmd {
                       pending.push_back(text);
                       continue;
                   }
                   if !thread.is_empty() {
                       let stop = json!({"id":id+1,"method":"thread/realtime/stop","params":{"threadId":thread}});
                       let _ = write(&mut input,stop).await;
                   }
                   return Ok(());
               }
               result = sender.read(&mut rtcp), if ready => {
                   result?;
                   continue;
               }
               frame = frames.recv() => {
                   let frame = frame.context("Microphone disconnected")?;
                   if ready {
                       if let Some(vad)=&detector && local_onset.heard(vad,&frame) {
                           playback.interrupt();
                           let _=events.send(Event::SpeechStarted);
                       }
                       if detector.is_some() {playback.hearing.store(local_onset.talking,Ordering::Relaxed);}
                       let mut bytes = [0u8;4000];
                       let n = encoder.encode_float(&frame,&mut bytes)?;
                       track.write_sample(&Sample {
                           data: bytes[..n].to_vec().into(),
                           duration: Duration::from_millis(20),
                           ..Default::default()
                       }).await?;
                   }
                   continue;
               }
               line = lines.next_line() => line,
            };
            let msg: Value = serde_json::from_str(&line?.context("Codex voice disconnected")?)?;
            if let Some(error) = msg["error"]["message"].as_str() {
                bail!("{error}")
            }
            let p = &msg["params"];
            if let Some(method) = msg["method"].as_str() {
                match method {
                    "thread/realtime/sdp" => {
                        let sdp = p["sdp"].as_str().context("Missing SDP answer")?;
                        let answer = RTCSessionDescription::answer(sdp.into())?;
                        pc.set_remote_description(answer).await?;
                        ready = true;
                        let _ = events.send(Event::Status("Listening".into()));
                    }
                    "thread/realtime/error" => bail!("{}", p["message"]),
                    "thread/realtime/closed" => bail!("Codex ended the call: {}", p["reason"]),
                    "thread/realtime/transcript/delta" if p["role"]=="user" => {
                        if let Some(delta)=p["delta"].as_str() {
                            if partial.is_empty() {
                                playback.interrupt();
                                let _=events.send(Event::SpeechStarted);
                            }
                            partial.push_str(delta);
                            let _=events.send(Event::Partial(partial.clone()));
                        }
                    }
                    "thread/realtime/transcript/done" => {
                        if let Some(text) = p["text"].as_str() {
                            let event = if p["role"] == "user" {
                                if partial.is_empty() {playback.interrupt()}
                                playback.hearing.store(false,Ordering::Relaxed);
                                partial.clear();
                                Event::Said(text.trim().into())
                            } else {
                                Event::Caption(text.into())
                            };
                            let _ = events.send(event);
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
                        write(&mut input,json!({"id":3,"method":"thread/start","params":{"ephemeral":true,"sandbox":"read-only","approvalPolicy":"never","developerInstructions":"You are the voice interface for Baude. Never run tools or start tasks. Baude handles the chat and all actions."}})).await?;
                    }
                    Some(3) => {
                        thread = msg["result"]["thread"]["id"]
                            .as_str()
                            .context("Missing Codex thread")?
                            .into();
                        write(&mut input,json!({"id":4,"method":"thread/realtime/start","params":{"threadId":thread,"version":"v3","outputModality":"audio","includeStartupContext":false,"clientManagedHandoffs":true,"prompt":"You are Baude's voice interface. The active chat receives the user's speech automatically and supplies answers. Listen silently until Baude supplies the reply. Never acknowledge or answer transcript fragments. Never execute tasks, never claim approval and never delegate. Speak the provided chat replies naturally.","transport":{"type":"webrtc","sdp":sdp}}})).await?;
                    }
                    _ => {}
                }
            }
        }
    }.await;
    let _ = pc.close().await;
    result
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "uses the signed-in Codex subscription and synthetic speech"]
async fn subscription() {
    let (mic, rx) = mpsc::channel(24);
    let (say, cmd) = mpsc::unbounded_channel();
    let (tx, mut events) = mpsc::unbounded_channel();
    let play = Playback::default();
    let output = play.clone();
    let (tts, config) = super::local::tts("alba").unwrap();
    let wav = tts
        .generate_with_config(
            "Please say hello and nothing else.",
            &config,
            None::<fn(&[f32], f32) -> bool>,
        )
        .unwrap();
    let mut samples = vec![0.; 48000 * 3];
    resample(
        wav.samples(),
        wav.sample_rate() as u32,
        48000,
        &mut 0,
        |x| samples.push(x),
    );
    samples.extend(vec![0.; 48000 * 16]);
    let task = tokio::spawn(run(rx, play, cmd, tx));
    let mut heard = false;
    let mut sent = false;
    let mut after = 0;
    for chunk in samples.chunks_exact(960) {
        if mic.send(chunk.to_vec()).await.is_err() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
        while let Ok(event) = events.try_recv() {
            eprintln!("{event:?}");
            if matches!(event, Event::Said(_)) {
                heard = true;
            }
        }
        if heard && !sent && after > 110 {
            output.clear();
            output.muted.store(false, Ordering::SeqCst);
            let _ = say.send((output.ticket(), "Hello from the active Baude chat.".into()));
            sent = true;
        }
        if heard {
            after += 1;
            if after > 440 {
                break;
            }
        }
    }
    drop(say);
    task.await.unwrap().unwrap();
    assert!(heard);
    assert!(output.buffer.lock().unwrap().iter().any(|x| x.abs() > 0.02))
}
