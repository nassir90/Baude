//! MLX Audio is an optional inference runtime on the same Mac. Own its
//! lifetime, do not forward via proxies, and never follow a redirect with audio.
use super::*;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub(super) const PARAKEET: &str = "parakeet-tdt-0.6b-v3";

pub struct Service {
    child: Child,
    pub endpoint: Endpoint,
}
impl Drop for Service {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
#[derive(Clone)]
pub struct Endpoint {
    base: String,
    agent: ureq::Agent,
}
impl Service {
    pub fn start(events: &Events) -> Result<Self> {
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let program = local::root().join("mlx/bin/mlx_audio.server");
        drop(listener);
        let child = Command::new(program)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &addr.port().to_string(),
                "--allowed-origins",
                "http://127.0.0.1.invalid",
            ])
            .current_dir(local::root())
            .env("HF_HUB_OFFLINE", "1")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .context("Install MLX Audio in Settings → Dependencies → Voice")?;
        let mut service = Self {
            child,
            endpoint: Endpoint::new(addr.port()),
        };
        for _ in 0..600 {
            if events.is_closed() {
                bail!("Call ended")
            }
            if service.child.try_wait()?.is_some() {
                bail!("MLX Audio could not start")
            }
            if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
                return Ok(service);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!("Timed out starting MLX Audio")
    }
}
impl Endpoint {
    fn new(port: u16) -> Self {
        Self {
            base: format!("http://127.0.0.1:{port}/v1/audio"),
            agent: ureq::Agent::config_builder()
                .proxy(None)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(90)))
                .build()
                .into(),
        }
    }
    pub fn speak(
        &self,
        voice: &str,
        text: &str,
        mut play: impl FnMut(&[f32]) -> bool,
    ) -> Result<()> {
        let req = serde_json::json!({"model":"mlx-community/pocket-tts-8bit","input":text,"voice":voice,"response_format":"pcm","stream":true,"streaming_interval":0.08});
        let mut response = self
            .agent
            .post(format!("{}/speech", self.base))
            .header("Content-Type", "application/json")
            .send(req.to_string().as_bytes())?;
        let mut reader = response.body_mut().as_reader();
        let mut buf = [0u8; 8192];
        let mut carry = 0;
        let mut any = false;
        loop {
            let n = reader.read(&mut buf[carry..])?;
            if n == 0 {
                break;
            }
            let end = carry + n;
            let pcm: Vec<_> = buf[..end]
                .chunks_exact(2)
                .map(|p| i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.)
                .collect();
            any |= !pcm.is_empty();
            if !play(&pcm) {
                return Ok(());
            }
            carry = end % 2;
            buf[0] = buf[end - 1];
        }
        if !any || carry != 0 {
            bail!("Invalid MLX audio stream")
        }
        Ok(())
    }
    pub fn transcribe(&self, input: picker::Input, samples: &[f32]) -> Result<String> {
        let model = match input {
            picker::Input::ParakeetMlx => PARAKEET,
            picker::Input::WhisperMlx => "whisper-base.en-asr-8bit",
            _ => bail!("Expected an MLX input model"),
        };
        let mut body = format!("--BaudeVoiceBoundary\r\nContent-Disposition: form-data; name=\"model\"\r\n\r\nmlx-community/{model}\r\n--BaudeVoiceBoundary\r\nContent-Disposition: form-data; name=\"response_format\"\r\n\r\njson\r\n").into_bytes();
        if input == picker::Input::WhisperMlx {
            body.extend_from_slice(b"--BaudeVoiceBoundary\r\nContent-Disposition: form-data; name=\"language\"\r\n\r\nen\r\n");
        }
        body.extend_from_slice(b"--BaudeVoiceBoundary\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\nRIFF");
        let bytes = (samples.len() * 2) as u32;
        body.extend((bytes + 36).to_le_bytes());
        body.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        body.extend(16000u32.to_le_bytes());
        body.extend(32000u32.to_le_bytes());
        body.extend(b"\x02\0\x10\0data");
        body.extend(bytes.to_le_bytes());
        for &x in samples {
            body.extend(((x * 32767.) as i16).to_le_bytes())
        }
        body.extend(b"\r\n--BaudeVoiceBoundary--\r\n");
        let response = self
            .agent
            .post(format!("{}/transcriptions", self.base))
            .header(
                "Content-Type",
                "multipart/form-data; boundary=BaudeVoiceBoundary",
            )
            .send(&body[..])?
            .body_mut()
            .read_to_string()?;
        let result: serde_json::Value = serde_json::from_str(&response)?;
        Ok(result["text"]
            .as_str()
            .context("Missing MLX transcription")?
            .trim()
            .to_owned())
    }
}
#[test]
#[ignore = "requires Apple Silicon and models.sh --mlx"]
fn mlx_roundtrip() {
    let (events, _rx) = mpsc::unbounded_channel();
    let service = Service::start(&events).unwrap();
    let mut pcm = Vec::new();
    service
        .endpoint
        .speak(
            "alba",
            "Hello, welcome back. Are you ready to start?",
            |samples| {
                pcm.extend_from_slice(samples);
                true
            },
        )
        .unwrap();
    let mut input = Vec::new();
    resample(&pcm, 24000, 16000, &mut 0, |x| input.push(x));
    let text = service.endpoint.transcribe(picker::Input::WhisperMlx, &input).unwrap();
    println!("{text}");
    assert!(text.to_lowercase().contains("hello"));
}

#[test]
#[ignore = "requires MLX Parakeet v3 and the CPU v3 reference audio"]
fn parakeet_mlx_audio() {
    let (events, _rx) = mpsc::unbounded_channel();
    let service = Service::start(&events).unwrap();
    let wave = sherpa_onnx::Wave::read(&local::path(local::V3, "test_wavs/en.wav").unwrap()).unwrap();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let text = service.endpoint.transcribe(picker::Input::ParakeetMlx, wave.samples()).unwrap();
        eprintln!("MLX Parakeet {:?}: {text}", start.elapsed());
        assert!(text.split_whitespace().count() > 3);
    }
}
