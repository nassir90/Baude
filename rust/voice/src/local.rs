use client_core::copy::say;
use super::*;
use sherpa_onnx::*;
use std::path::PathBuf;
pub(super) const V2: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v2-int8";
pub(super) const V3: &str = "sherpa-onnx-nemo-parakeet-tdt-0.6b-v3-int8";
pub(super) const TTS: &str = "sherpa-onnx-pocket-tts-int8-2026-01-26";
pub(super) const ASR: &str = "sherpa-onnx-whisper-base.en";
pub(super) fn root() -> PathBuf {
    std::env::var_os("BAUDE_VOICE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::home_dir()
                .unwrap_or_default()
                .join(".cache/baude-voice")
        })
}
/// Whether what hearing needs is installed: the speech detector and the input's model.
pub fn check_input(settings: picker::Settings) -> std::result::Result<(), Missing> {
    dependencies::hearing(&root(), &dependencies::hub(), settings.input).map_or(Ok(()), Err)
}
pub fn check(settings: picker::Settings) -> std::result::Result<(), Missing> {
    check_input(settings)?;
    dependencies::speaking(&root(), &dependencies::hub(), settings.output, settings.voice).map_or(Ok(()), Err)
}

/// Something voice needs whose files were looked for and aren't here, by the name Settings → Dependencies lists it
/// under. Only ever made from that look: any other failure says what it was.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Missing {
    pub name: &'static str,
    /// It's the model the voice settings pick (else what every one of them needs: the speech detector).
    pub picked: bool,
}
impl std::fmt::Display for Missing {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str(&say("speech.model_missing", &[("model", self.name.into())]))
    }
}
impl std::error::Error for Missing {}
pub(super) fn path(folder: &str, name: &str) -> Option<String> {
    Some(
        root()
            .join(folder)
            .join(name)
            .to_string_lossy()
            .into_owned(),
    )
}
pub(super) struct Offline {
    decoder: OfflineRecognizer,
    whisper: bool,
}

/// Reuse one CPU Parakeet between nearby mic holds. Expire the idle
/// reference to avoid retaining hundreds of MB for the lifetime of the app.
fn parakeet(model: &str) -> Result<Arc<Offline>> {
    use std::time::{Duration, Instant};
    struct Cached {
        path: PathBuf,
        decoder: Arc<Offline>,
        used: Instant,
    }
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    let path_key = root().join(model);
    if let Some(missing) = dependencies::offline(&root(), model) {
        bail!(missing);
    }
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(old) = cache.as_mut().filter(|c| c.path == path_key) {
        old.used = Instant::now();
        return Ok(old.decoder.clone());
    }
    let mut cfg = OfflineRecognizerConfig::default();
    let m = &mut cfg.model_config;
    m.transducer = OfflineTransducerModelConfig {
        encoder: path(model, "encoder.int8.onnx"),
        decoder: path(model, "decoder.int8.onnx"),
        joiner: path(model, "joiner.int8.onnx"),
    };
    m.model_type = Some("nemo_transducer".into());
    m.tokens = path(model, "tokens.txt");
    m.num_threads = 4;
    let decoder = Arc::new(Offline {
        decoder: OfflineRecognizer::create(&cfg).with_context(|| say("speech.parakeet_unread", &[]))?,
        whisper: false,
    });
    if cache.is_none() {
        std::thread::Builder::new().name("parakeet-idle".into()).spawn(|| loop {
            let wait = {
                let mut slot = CACHE.lock().unwrap_or_else(|e| e.into_inner());
                let Some(item) = slot.as_ref() else { return };
                let wait = Duration::from_secs(90).saturating_sub(item.used.elapsed());
                if wait.is_zero() {
                    *slot = None;
                    return;
                }
                wait
            };
            std::thread::sleep(wait);
        })?;
    }
    *cache = Some(Cached { path: path_key, decoder: decoder.clone(), used: Instant::now() });
    Ok(decoder)
}

pub(super) fn asr(input: picker::Input) -> Result<Arc<Offline>> {
    if let Some(model) = input.transducer() {
        return parakeet(model);
    }
    if let Some(missing) = dependencies::offline(&root(), ASR) {
        bail!(missing);
    }
    let mut cfg = OfflineRecognizerConfig::default();
    let m = &mut cfg.model_config;
    m.whisper.encoder = path(ASR, "base.en-encoder.int8.onnx");
    m.whisper.decoder = path(ASR, "base.en-decoder.int8.onnx");
    m.whisper.language = Some("en".into());
    m.whisper.task = Some("transcribe".into());
    m.tokens = path(ASR, "base.en-tokens.txt");
    m.num_threads = 4;
    Ok(Arc::new(Offline {
        decoder: OfflineRecognizer::create(&cfg).with_context(|| say("speech.whisper_unread", &[]))?,
        whisper: true,
    }))
}
/// Silence that ends a phrase: a call on the streaming recognizer answers sooner; dictation, and calls on
/// Whisper, wait dictation.pause.
pub(super) fn pause(fast: bool) -> std::time::Duration {
    if fast { std::time::Duration::from_millis(420) } else { dictation::pause() }
}

pub(super) fn vad(fast: bool) -> Result<VoiceActivityDetector> {
    // (said plainly, not as sherpa's "Errors in config" printed to the terminal: dictation and calls say where to go)
    if let Some(missing) = dependencies::detector(&root()) {
        bail!(missing);
    }
    let cfg = VadModelConfig {
        silero_vad: SileroVadModelConfig {
            model: path("", "silero_vad.onnx"),
            window_size: 512,
            threshold: 0.6,
            min_speech_duration: 0.085,
            min_silence_duration: pause(fast).as_secs_f32(),
            max_speech_duration: 26.0,
        },
        sample_rate: 16000,
        num_threads: 1,
        ..Default::default()
    };
    VoiceActivityDetector::create(&cfg, 32.).with_context(|| say("speech.silero_unread", &[]))
}
pub(super) fn tts(voice: &str) -> Result<(OfflineTts, GenerationConfig)> {
    let mut cfg = OfflineTtsConfig::default();
    cfg.model.num_threads = 3;
    cfg.model.pocket = OfflineTtsPocketModelConfig {
        lm_flow: path(TTS, "lm_flow.int8.onnx"),
        lm_main: path(TTS, "lm_main.int8.onnx"),
        encoder: path(TTS, "encoder.onnx"),
        decoder: path(TTS, "decoder.int8.onnx"),
        text_conditioner: path(TTS, "text_conditioner.onnx"),
        vocab_json: path(TTS, "vocab.json"),
        token_scores_json: path(TTS, "token_scores.json"),
        voice_embedding_cache_capacity: 4,
    };
    Ok((
        OfflineTts::create(&cfg).with_context(|| say("speech.pocket_unread", &[]))?,
        voice_prompt(voice)?,
    ))
}
fn voice_prompt(voice: &str) -> Result<GenerationConfig> {
    let sample = path("", &format!("{voice}.wav")).unwrap();
    if !std::path::Path::new(&sample).is_file() {
        bail!(dependencies::POCKET);
    }
    let wave = Wave::read(&sample).with_context(|| say("speech.sample_unread", &[("sample", sample.as_str().into())]))?;
    let prompt = GenerationConfig {
        speed: 1.,
        reference_audio: Some(wave.samples().to_vec()),
        reference_sample_rate: wave.sample_rate(),
        ..Default::default()
    };
    Ok(prompt)
}
pub(super) fn recognize(model: &Offline, samples: &[f32]) -> String {
    if samples.is_empty() {
        return String::new();
    }
    let stream = model.decoder.create_stream();
    if model.whisper {
        stream.set_option("max_tokens_per_second", "12");
        // Whisper needs context before a tightly cropped initial consonant.
        let mut padded = vec![0.; 4000];
        padded.extend_from_slice(samples);
        stream.accept_waveform(16000, &padded);
    } else {
        stream.accept_waveform(16000, samples);
    }
    model.decoder.decode(&stream);
    stream
        .get_result()
        .map(|r| r.text.trim().to_owned())
        .unwrap_or_default()
}
pub fn streaming_enabled() -> bool {
    streaming::installed() && std::env::var_os("BAUDE_VOICE_WHISPER").is_none()
}
pub async fn run(
    mut frames: Frames,
    play: Playback,
    mut commands: Commands,
    events: Events,
    settings: picker::Settings,
    mlx: Option<super::mlx::Endpoint>,
) -> Result<()> {
    let _ = events.send(Event::Status(say("speech.loading_pocket", &[])));
    let fast = settings.input == picker::Input::Streaming;
    let detector = vad(fast || settings.input.transducer().is_some() || settings.input == picker::Input::ParakeetMlx)?;
    let (live, live_rx) = mpsc::unbounded_channel();
    // Give each fresh encoder a little quiet context, even when a command
    // starts immediately on mic activation or after a short phrase boundary.
    const PRE_ROLL: usize = 16 * 512;
    let mut preroll = VecDeque::from(vec![0.; PRE_ROLL]);
    let (speech, mut speech_rx) = mpsc::unbounded_channel::<(u64, String)>();
    let (words, mut word_rx) = mpsc::unbounded_channel::<Vec<f32>>();
    let speaker = play.clone();
    let errors = events.clone();
    let tts_mlx = if settings.output == Engine::Mlx {
        mlx.clone()
    } else {
        None
    };
    std::thread::Builder::new()
        .name("pocket".into())
        .spawn(move || {
            // Start the optional synthesizer concurrently. The mic and streaming
            // recognizer need never wait for the MLX runtime or GPU warmup.
            let service = if settings.output == Engine::Mlx && tts_mlx.is_none() {
                match super::mlx::Service::start(&errors) {
                    Ok(service) => Some(service),
                    Err(e) => {
                        let _ = errors.send(Event::Failed(format!("{e:#}")));
                        return;
                    }
                }
            } else {
                None
            };
            if let Some(engine) = service.as_ref().map(|s| &s.endpoint).or(tts_mlx.as_ref()) {
                if errors.is_closed() {
                    return;
                }
                if speech_rx.is_empty() {
                    let _ = engine.speak(settings.voice, "Hi.", |_| !errors.is_closed());
                }
                while let Some((id, text)) = speech_rx.blocking_recv() {
                    if !speaker.wait_for_room(id, || errors.is_closed()) {
                        continue;
                    }
                    let voice = speaker.voice.lock().unwrap().unwrap_or(settings.voice);
                    if let Err(e) =
                        engine.speak(voice, &text, |chunk| speaker.push(id, chunk, 24000))
                    {
                        let _ = errors.send(Event::Failed(format!("MLX speech: {e:#}")));
                        break;
                    }
                }
                return;
            }
            let mut voice = settings.voice;
            let (model, mut config) = match tts(settings.voice) {
                Ok(v) => v,
                Err(e) => {
                    let _ = errors.send(Event::Failed(format!("{e:#}")));
                    return;
                }
            };
            let rate = model.sample_rate() as u32;
            while let Some((id, text)) = speech_rx.blocking_recv() {
                if !speaker.wait_for_room(id, || errors.is_closed()) {
                    continue;
                }
                let next = speaker.voice.lock().unwrap().unwrap_or(settings.voice);
                if voice != next {
                    match voice_prompt(next) {
                        Ok(prompt) => {
                            config = prompt;
                            voice = next;
                        }
                        Err(e) => {
                            let _ = errors.send(Event::Failed(format!("{e:#}")));
                            return;
                        }
                    }
                }
                let sink = speaker.clone();
                let _ = model.generate_with_config(
                    &text.replace('\0', ""),
                    &config,
                    Some(move |samples: &[f32], _: f32| sink.push(id, samples, rate)),
                );
            }
        })?;
    let out = events.clone();
    std::thread::Builder::new()
        .name("recognition".into())
        .spawn(move || {
            if fast {
                if let Err(e) = streaming::listen(live_rx, &out) {
                    let _ = out.send(Event::Failed(format!("{e:#}")));
                }
                return;
            }
            let model = match mlx.as_ref().map_or_else(|| asr(settings.input).map(Some), |_| Ok(None)) {
                Ok(m) => m,
                Err(e) => {
                    let _ = out.send(Event::Failed(format!("{e:#}")));
                    return;
                }
            };
            let _ = out.send(Event::Status(say("voice.widget_listening", &[])));
            while let Some(samples) = word_rx.blocking_recv() {
                if out.is_closed() {
                    return;
                }
                let text = if let Some(engine) = &mlx {
                    match engine.transcribe(settings.input, &samples) {
                        Ok(text) => text,
                        Err(e) => {
                            let _ = out.send(Event::Failed(format!("MLX recognition: {e:#}")));
                            break;
                        }
                    }
                } else {
                    recognize(model.as_ref().unwrap(), &samples)
                };
                let text = if text.starts_with('[') {
                    String::new()
                } else {
                    text
                };
                let _ = out.send(Event::Said(text));
                let _ = out.send(Event::Status(say("voice.widget_listening", &[])));
            }
        })?;
    let mut samples = Vec::new();
    let mut talking = false;
    loop {
        let input = tokio::select! {
            cmd = commands.recv() => {
                let Some(text) = cmd else { return Ok(()) };
                speech.send(text).with_context(|| say("speech.speech_stopped", &[]))?;
                continue;
            }
            input = frames.recv() => input.with_context(|| say("speech.microphone_gone", &[]))?,
        };
        samples.extend(input.chunks_exact(3).map(|s| (s[0] + s[1] + s[2]) / 3.));
        while samples.len() >= 512 {
            detector.accept_waveform(&samples[..512]);
            if fast {
                // Preserve the onset while Silero confirms speech.
                if talking {
                    live.send(streaming::Input::Audio(samples[..512].to_vec()))
                        .with_context(|| say("speech.recognition_stopped", &[]))?;
                } else {
                    if preroll.len() >= PRE_ROLL {
                        preroll.drain(..512);
                    }
                    preroll.extend(samples[..512].iter().copied());
                    if detector.detected() {
                        live.send(streaming::Input::Audio(preroll.drain(..).collect()))
                            .with_context(|| say("speech.recognition_stopped", &[]))?;
                    }
                }
            }
            samples.drain(..512);
            if detector.detected() && !talking {
                play.interrupt();
                let _ = events.send(Event::SpeechStarted);
            }
            talking = detector.detected();
            play.hearing.store(talking, Ordering::Relaxed);
            while !detector.is_empty() {
                if fast {
                    live.send(streaming::Input::End)
                        .with_context(|| say("speech.recognition_stopped", &[]))?;
                    preroll.resize(PRE_ROLL, 0.);
                    talking = false;
                } else if let Some(segment) = detector.front() {
                    words
                        .send(segment.samples().to_vec())
                        .with_context(|| say("speech.recognition_worker_stopped", &[]))?;
                }
                detector.pop();
            }
        }
    }
}
#[test]
#[ignore = "run voice/models.sh first"]
fn roundtrip() {
    check(picker::Settings {
        output: Engine::Pocket,
        ..Default::default()
    })
    .unwrap();
    let (tts, config) = tts("alba").unwrap();
    let playback = Playback::default();
    let sink = playback.clone();
    let voice = tts
        .generate_with_config(
            "Hello, welcome to Baude. Let's build something together.",
            &config,
            Some(move |samples: &[f32], _: f32| sink.push(0, samples, 24000)),
        )
        .unwrap();
    assert!(!playback.buffer.lock().unwrap().is_empty());
    let mut pcm = Vec::new();
    resample(
        voice.samples(),
        voice.sample_rate() as u32,
        16000,
        &mut 0,
        |x| pcm.push(x),
    );
    let detector = vad(false).unwrap();
    for f in pcm.chunks_exact(512) {
        detector.accept_waveform(f)
    }
    detector.flush();
    assert!(!detector.is_empty());
    let text = recognize(&asr(picker::Input::Whisper).unwrap(), &pcm);
    println!("{text}");
    assert!(text.to_lowercase().contains("hello"));
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires installed Pocket models"]
async fn endpoint_latency() {
    measure_endpoint(false).await
}
#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires installed MLX and streaming models"]
async fn mlx_live_latency() {
    measure_endpoint(true).await
}
#[cfg(test)]
async fn measure_endpoint(use_mlx: bool) {
    use std::time::{Duration, Instant};
    let (mic, rx) = mpsc::channel(24);
    let (say, commands) = mpsc::unbounded_channel();
    let (events, mut results) = mpsc::unbounded_channel();
    let play = Playback::default();
    let task = tokio::spawn(run(
        rx,
        play.clone(),
        commands,
        events,
        picker::Settings {
            output: if use_mlx { Engine::Mlx } else { Engine::Pocket },
            input: if streaming_enabled() {
                picker::Input::Streaming
            } else {
                picker::Input::Whisper
            },
            ..Default::default()
        },
        None,
    ));
    let launch = Instant::now();
    loop {
        match results.recv().await.unwrap() {
            Event::Status(s) if s == "Listening" => break,
            Event::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
    eprintln!("ready {:?}", launch.elapsed());
    let fast = streaming::installed() && std::env::var_os("BAUDE_VOICE_WHISPER").is_none();
    for (name, first, last) in [
        ("test_wavs/0.wav", "after early", "brothels"),
        ("test_wavs/1.wav", "god as", "heaven"),
        ("test_wavs/0.wav", "after early", "brothels"),
    ] {
        let wave = Wave::read(&path(ASR, name).unwrap()).unwrap();
        assert_eq!(wave.sample_rate(), 16000);
        let end = wave.samples().iter().rposition(|v| v.abs() > 0.02).unwrap() + 1;
        let mut audio = wave.samples()[..end].to_vec();
        audio.resize(end + 16000 * 6, 0.);
        let start = Instant::now();
        let mut heard = false;
        let mut partial = false;
        for (i, frame) in audio.chunks_exact(320).enumerate() {
            tokio::time::sleep_until((start + Duration::from_millis(i as u64 * 20)).into()).await;
            mic.send(frame.iter().flat_map(|&x| [x; 3]).collect())
                .await
                .unwrap();
            while let Ok(event) = results.try_recv() {
                if matches!(&event, Event::Partial(t) if !t.is_empty()) && i * 320 < end {
                    partial = true;
                }
                if let Event::Said(text) = event {
                    assert!(i * 320 >= end, "premature turn");
                    assert!(!heard, "duplicate turn");
                    assert!(!fast || partial, "no live caption");
                    let words = text.to_ascii_lowercase();
                    assert!(
                        words.starts_with(first) && words.trim_end_matches('.').ends_with(last),
                        "{text}"
                    );
                    eprintln!(
                        "{} ms from last sound: {}",
                        start.elapsed().as_millis() as i64 - (end / 16) as i64,
                        text
                    );
                    heard = true;
                }
            }
            if heard {
                break;
            }
        }
        assert!(heard);
    }
    for _ in 0..2 {
        let start = Instant::now();
        play.muted.store(false, Ordering::SeqCst);
        say.send((
            play.ticket(),
            "Hello there, how can I help you today?".into(),
        ))
        .unwrap();
        while play.buffer.lock().unwrap().is_empty() {
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "missing playback"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        eprintln!("first audio {:?}", start.elapsed());
        play.clear();
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    drop(say);
    task.await.unwrap().unwrap();
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires installed Pocket and streaming models"]
async fn speak_over_reply_and_continue() {
    use std::time::{Duration, Instant};
    assert!(streaming_enabled());
    let mut audio = Vec::new();
    let (tts, config) = tts("alba").unwrap();
    for phrase in [
        "The voice mode is using a different",
        "model for speech recognition.",
    ] {
        let wav = tts
            .generate_with_config(phrase, &config, None::<fn(&[f32], f32) -> bool>)
            .unwrap();
        let data = wav.samples();
        let begin = data
            .iter()
            .position(|v| v.abs() > 0.012)
            .unwrap()
            .saturating_sub(480);
        let end = data.iter().rposition(|v| v.abs() > 0.012).unwrap() + 1;
        resample(
            &data[begin..end],
            wav.sample_rate() as u32,
            48000,
            &mut 0,
            |x| audio.push(x),
        );
        audio.resize(audio.len() + 48000 * 650 / 1000, 0.);
    }
    drop(tts);
    audio.resize(audio.len() + 48000 * 2, 0.);
    let (mic, rx) = mpsc::channel(24);
    let (speak, commands) = mpsc::unbounded_channel();
    let (tx, events) = mpsc::unbounded_channel();
    let output = Playback::default();
    let mut call = Call {
        input: picker::Input::Streaming,
        engine: Engine::Pocket,
        output: output.clone(),
        speak,
        events,
        narration: Default::default(),
        turns: Default::default(),
    };
    let worker = tokio::spawn(run(
        rx,
        output.clone(),
        commands,
        tx,
        picker::Settings {
            output: Engine::Pocket,
            ..Default::default()
        },
        None,
    ));
    loop {
        match call.events.recv().await.unwrap() {
            Event::Status(s) if s == "Listening" => break,
            Event::Failed(e) => panic!("{e}"),
            _ => {}
        }
    }
    let old = output.ticket();
    assert!(output.push(old, &[0.2; 4800], 48000));
    let now = Instant::now();
    let mut starts = 0;
    let mut messages = vec![];
    for (i, frame) in audio.chunks_exact(960).enumerate() {
        tokio::time::sleep_until((now + Duration::from_millis(i as u64 * 20)).into()).await;
        mic.send(frame.to_vec()).await.unwrap();
        while let Ok(event) = call.try_event(false, None) {
            match event {
                Event::SpeechStarted => {
                    starts += 1;
                    eprintln!("speech onset {:?}, buffered audio cleared", now.elapsed());
                    assert!(!call.speaking());
                    assert!(!output.push(old, &[0.2; 960], 48000));
                }
                Event::Said(text) => messages.push(text),
                Event::Failed(e) => panic!("{e}"),
                _ => {}
            }
        }
    }
    eprintln!("{messages:?}");
    assert!(starts >= 2);
    assert_eq!(messages.len(), 1);
    assert!(messages[0].contains("voice") && messages[0].contains("speech"));
    call.reply("The old response must stay silent.", true);
    assert!(!output.push(output.ticket(), &[0.2; 960], 48000));
    call.user_turn();
    assert!(output.push(output.ticket(), &[0.2; 960], 48000));
    drop(call);
    worker.await.unwrap().unwrap();
}

#[cfg(test)]
pub(super) fn parakeet_sample() -> Vec<f32> {
    let wave = Wave::read(&path(V3, "test_wavs/en.wav").unwrap()).unwrap();
    let mut pcm = Vec::new();
    resample(wave.samples(), wave.sample_rate() as u32, 16000, &mut 0, |x| pcm.push(x));
    pcm
}

#[cfg(test)]
pub(super) fn check_parakeet_text(text: &str) {
    let words = text.to_lowercase().chars().filter(|c| c.is_alphabetic()).collect::<String>();
    assert_eq!(words, "asknotwhatyourcountrycandoforyouaskwhatyoucandoforyourcountry");
}

#[test]
#[ignore = "requires downloaded Parakeet TDT test audio"]
fn parakeet_audio() {
    use std::time::Instant;
    let wave = parakeet_sample();
    let secs = wave.len() as f64 / 16000.;
    for input in [picker::Input::ParakeetV3, picker::Input::ParakeetV2] {
        let start = Instant::now();
        let model = asr(input).unwrap();
        eprintln!("{input:?} load {:?}", start.elapsed());
        for _ in 0..3 {
            let start = Instant::now();
            let text = recognize(&model, &wave);
            eprintln!("{input:?} {secs:.3}s audio in {:?}: {text}", start.elapsed());
            check_parakeet_text(&text);
            assert!(Arc::ptr_eq(&model, &asr(input).unwrap()));
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires Parakeet v3, Silero and Pocket TTS"]
async fn parakeet_call_audio() {
    use std::time::{Duration, Instant};
    let wave = parakeet_sample();
    let (mic, frames) = mpsc::channel(24);
    let (send, commands) = mpsc::unbounded_channel();
    let (events, mut results) = mpsc::unbounded_channel();
    let settings = picker::Settings {
        input: picker::Input::ParakeetV3,
        output: Engine::Pocket,
        ..Default::default()
    };
    let task = tokio::spawn(run(frames, Playback::default(), commands, events, settings, None));
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            match results.recv().await.unwrap() {
                Event::Status(s) if s == "Listening" => break,
                Event::Failed(error) => panic!("{error}"),
                _ => {}
            }
        }
        let end = wave.iter().rposition(|v| v.abs() > 0.02).unwrap() + 1;
        let mut audio = wave[..end].to_vec();
        audio.resize(end + 32000, 0.);
        let start = Instant::now();
        let mut finals = 0;
        for (i, chunk) in audio.chunks(320).enumerate() {
            tokio::time::sleep_until((start + Duration::from_millis(i as u64 * 20)).into()).await;
            mic.send(chunk.iter().flat_map(|&x| [x; 3]).collect()).await.unwrap();
            while let Ok(event) = results.try_recv() {
                match event {
                    Event::Said(text) => {
                        eprintln!("call {} ms from last sound: {text}", start.elapsed().as_millis() as i64 - (end / 16) as i64);
                        assert!(i * 320 >= end);
                        check_parakeet_text(&text);
                        finals += 1;
                    }
                    Event::Failed(error) => panic!("{error}"),
                    _ => {}
                }
            }
        }
        assert_eq!(finals, 1);
    }).await.unwrap();
    drop(send);
    task.await.unwrap().unwrap();
}
