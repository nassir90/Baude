//! MLX Audio is an optional inference runtime on the same Mac. Own its
//! lifetime, do not forward via proxies, and never follow a redirect with audio.
use client_core::copy::say;
use super::*;
use std::io::Read;
use std::net::{TcpListener, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

pub(super) const PARAKEET: &str = "parakeet-tdt-0.6b-v3";
pub(super) const WHISPER: &str = "whisper-base.en-asr-8bit";

/// Runs the server named after it, until its input ends. Only the app holds the other end, so it stops with the app
/// however that goes: quit in the middle of a dictation (nothing is dropped then), replaced by an update, or crashed.
const WITH_THE_APP: &str = "
import os, runpy, sys, threading
def watch():
    while os.read(0, 1):
        pass
    os._exit(0)
threading.Thread(target=watch, daemon=True).start()
del sys.argv[0]
runpy.run_path(sys.argv[0], run_name='__main__')
";

pub struct Service {
    child: Child,
    /// The last line it wrote of what went wrong.
    said: Arc<Mutex<String>>,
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
        Self::start_in(&local::root(), events)
    }
    fn start_in(dir: &std::path::Path, events: &Events) -> Result<Self> {
        // (looked for, never taken from a failure to run it: BaudeInternal#764)
        if let Some(missing) = dependencies::mlx(dir) {
            bail!(missing);
        }
        let listener = TcpListener::bind("127.0.0.1:0")?;
        let addr = listener.local_addr()?;
        let (python, program) = (dir.join("mlx/bin/python"), dir.join("mlx/bin/mlx_audio.server"));
        drop(listener);
        let child = Command::new(&python)
            .args(["-c", WITH_THE_APP])
            .arg(&program)
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                &addr.port().to_string(),
                "--allowed-origins",
                "http://127.0.0.1.invalid",
            ])
            .current_dir(dir)
            .env("HF_HUB_OFFLINE", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .with_context(|| say("speech.mlx_not_run", &[("program", python.display().to_string().into())]))?;
        let mut service = Self {
            child,
            said: Default::default(),
            endpoint: Endpoint::new(addr.port()),
        };
        // (read for as long as it runs: a full pipe would stop it)
        let (errors, said) = (service.child.stderr.take().context("No error output")?, service.said.clone());
        std::thread::Builder::new().name("mlx-errors".into()).spawn(move || {
            let mut lines = std::io::BufReader::new(errors);
            let mut line = Vec::new();
            while std::io::BufRead::read_until(&mut lines, b'\n', &mut line).is_ok_and(|n| n > 0) {
                let text = String::from_utf8_lossy(&line).trim().to_owned();
                if !text.is_empty() {
                    *said.lock().unwrap_or_else(|e| e.into_inner()) = text;
                }
                line.clear();
            }
        })?;
        for _ in 0..600 {
            if events.is_closed() {
                bail!(say("speech.mlx_ended", &[]))
            }
            if let Some(why) = service.stopped() {
                bail!(say("speech.mlx_not_started", &[("why", why.to_string().into())]))
            }
            if TcpStream::connect_timeout(&addr, Duration::from_millis(100)).is_ok() {
                return Ok(service);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        bail!(say("speech.mlx_timed_out", &[]))
    }
    /// Why it's not running any more, if it isn't: its last words, else how it ended.
    fn stopped(&mut self) -> Option<String> {
        let status = self.child.try_wait().ok()??;
        // (its last words may still be on their way from the pipe)
        // (its reader lets go of them at the pipe's end; not waited on for ever, a child of its own may hold that open)
        for _ in 0..100 {
            if Arc::strong_count(&self.said) == 1 {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let said = self.said.lock().unwrap_or_else(|e| e.into_inner()).clone();
        // (one that was killed left no reason: its last line's of something else)
        Some(if said.is_empty() || status.code().is_none() { status.to_string() } else { said })
    }
    pub fn transcribe(&mut self, input: picker::Input, samples: &[f32]) -> Result<String> {
        self.endpoint.transcribe(input, samples).map_err(|e| match self.stopped() {
            Some(why) => anyhow::anyhow!(say("speech.mlx_stopped", &[("why", why.to_string().into())])),
            None => e.context(say("speech.mlx_phrase", &[])),
        })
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
            picker::Input::WhisperMlx => WHISPER,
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
    let mut service = Service::start(&events).unwrap();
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
    let text = service.transcribe(picker::Input::WhisperMlx, &input).unwrap();
    println!("{text}");
    assert!(text.to_lowercase().contains("hello"));
}

#[test]
#[ignore = "requires MLX Parakeet v3 and the CPU v3 reference audio"]
fn parakeet_mlx_audio() {
    let (events, _rx) = mpsc::unbounded_channel();
    let mut service = Service::start(&events).unwrap();
    let wave = local::parakeet_sample();
    for _ in 0..3 {
        let start = std::time::Instant::now();
        let text = service.transcribe(picker::Input::ParakeetMlx, &wave).unwrap();
        eprintln!("MLX Parakeet {:?}: {text}", start.elapsed());
        local::check_parakeet_text(&text);
    }
}

/// Only the look for its files says it isn't installed; each other failure is told as what it was.
#[cfg(all(test, unix))]
mod starting {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// A folder with MLX Audio in it: `python`, what runs it, and `server`, its program.
    fn installed(python: &str, server: Option<&str>) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("mlx/bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("python"), python).unwrap();
        std::fs::set_permissions(bin.join("python"), PermissionsExt::from_mode(0o755)).unwrap();
        if let Some(text) = server {
            std::fs::write(bin.join("mlx_audio.server"), text).unwrap();
        }
        dir
    }

    fn failure(python: &str, server: Option<&str>) -> (String, bool) {
        let dir = installed(python, server);
        let (events, _kept) = mpsc::unbounded_channel();
        let why = Service::start_in(dir.path(), &events).err().expect("it can't start");
        (format!("{why:#}"), why.is::<Missing>())
    }

    #[test]
    fn missing_only_when_its_files_are() {
        assert_eq!(failure("data", None), ("MLX Audio isn't installed. Install it in Settings → Dependencies → Voice".into(), true));
        // (there, and still "No such file or directory": the program it's a script for isn't)
        let (why, missing) = failure("#!/nowhere/python\n", Some("data"));
        assert!(!missing && !why.contains("nstall"), "{why}");
        assert!(why.starts_with("Could not start MLX Audio (") && why.contains("mlx/bin/python"), "{why}");
        assert!(why.ends_with("No such file or directory (os error 2)"), "{why}");
        let (why, missing) = failure("#!/bin/sh\necho 'No module named mlx' >&2\nexit 1\n", Some("data"));
        assert_eq!((why.as_str(), missing), ("MLX Audio could not start: No module named mlx", false));
        let (why, _) = failure("#!/bin/sh\nexit 3\n", Some("data"));
        assert_eq!(why, "MLX Audio could not start: exit status: 3");
    }

    /// The app gone with nothing dropped (quit in the middle of a dictation) left it running for good.
    #[test]
    fn stops_when_the_app_is_gone() {
        let server = "import socket, sys, time
assert sys.argv[1:3] == ['--host', '127.0.0.1'], sys.argv
held = socket.create_server((sys.argv[2], int(sys.argv[4])))
time.sleep(600)
";
        let dir = installed("#!/bin/sh\nexec python3 \"$@\"\n", Some(server));
        let (events, _kept) = mpsc::unbounded_channel();
        let mut service = Service::start_in(dir.path(), &events).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        assert!(service.child.try_wait().unwrap().is_none(), "it runs while the app does");
        // (what the system does with an app's end of it, however the app went)
        drop(service.child.stdin.take());
        for _ in 0..100 {
            if service.child.try_wait().unwrap().is_some() {
                return;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        panic!("still running 10 s after the app went");
    }
}
