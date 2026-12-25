//! Shared choices and preference migration for the two desktop palettes.
use client_core::copy::say;
use crate::{Engine, local};
use serde_json::json;
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    Streaming,
    Whisper,
    WhisperMlx,
    ParakeetV2,
    ParakeetV3,
    ParakeetMlx,
}

impl Input {
    pub(super) fn mlx(self) -> bool {
        matches!(self, Self::WhisperMlx | Self::ParakeetMlx)
    }

    pub(super) fn transducer(self) -> Option<&'static str> {
        match self {
            Self::ParakeetV2 => Some(local::V2),
            Self::ParakeetV3 => Some(local::V3),
            _ => None,
        }
    }

    fn supported(self) -> Self {
        match self {
            Self::ParakeetMlx if !Engine::Mlx.available(false) => Self::ParakeetV3,
            Self::WhisperMlx if !Engine::Mlx.available(false) => Self::Whisper,
            _ => self,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Settings {
    pub output: Engine,
    pub input: Input,
    pub voice: &'static str,
}

pub(super) const VOICES: &[&str] = &[
    "alba", "marius", "anna", "fantine", "javert", "cosette", "jean", "eponine", "azelma",
];
const OPENAI: &str = "baude-model-openai-symbolic";
const APPLE: &str = "baude-model-apple-symbolic";
const MIC: &str = "audio-input-microphone-symbolic";

#[derive(Clone)]
pub enum Choice {
    Provider(String),
    Output(Engine),
    Input(Input),
    Voice(&'static str),
    Account(String),
}

pub struct Row {
    pub group: String,
    pub label: String,
    pub icon: &'static str,
    pub checked: bool,
    pub choice: Option<Choice>,
}

impl Row {
    /// What a search looks in: the vendor and language as well as the short palette label.
    pub fn words(&self) -> String {
        let keywords = match &self.choice {
            Some(Choice::Input(Input::ParakeetV2)) => "nvidia english",
            Some(Choice::Input(Input::ParakeetV3 | Input::ParakeetMlx)) => "nvidia multilingual english",
            _ => "",
        };
        format!("{} {} {keywords}", self.group, self.label)
    }
}

#[derive(Default, Clone)]
pub enum Account {
    #[default]
    Loading,
    Ready {
        selected: String,
        voices: Vec<(String, String)>,
    },
    Error(String),
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            output: Engine::Codex,
            input: Input::Streaming,
            voice: "alba",
        }
    }
}

impl Settings {
    pub fn load(path: io::Result<PathBuf>) -> Self {
        let saved = path.and_then(fs::read_to_string).unwrap_or_default();
        let data = serde_json::from_str::<serde_json::Value>(&saved).unwrap_or_default();
        let output = match data["output"].as_str().unwrap_or(saved.trim()) {
            "pocket" => Engine::Pocket,
            "mlx" => Engine::Mlx,
            _ => Engine::Codex,
        };
        let input = match data["input"].as_str() {
            Some("parakeet-v2") => Input::ParakeetV2,
            Some("parakeet-v3") => Input::ParakeetV3,
            Some("parakeet-v3-mlx") => Input::ParakeetMlx,
            Some("whisper") => Input::Whisper,
            Some("whisper-mlx") => Input::WhisperMlx,
            Some("streaming") => Input::Streaming,
            _ if local::streaming_enabled() => Input::Streaming,
            _ if output == Engine::Mlx => Input::WhisperMlx,
            _ => Input::Whisper,
        };
        let voice = VOICES
            .iter()
            .copied()
            .find(|&v| data["voice"] == v)
            .unwrap_or("alba");
        Self {
            output,
            input: input.supported(),
            voice,
        }
    }
    pub fn save(self, path: io::Result<PathBuf>) -> io::Result<()> {
        let path = path?;
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?
        }
        let output = match self.output {
            Engine::Codex => "codex",
            Engine::Pocket => "pocket",
            Engine::Mlx => "mlx",
        };
        let input = match self.input {
            Input::Streaming => "streaming",
            Input::ParakeetV2 => "parakeet-v2",
            Input::ParakeetV3 => "parakeet-v3",
            Input::ParakeetMlx => "parakeet-v3-mlx",
            Input::Whisper => "whisper",
            Input::WhisperMlx => "whisper-mlx",
        };
        fs::write(
            path,
            json!({"output":output,"input":input,"voice":self.voice}).to_string(),
        )
    }
    pub fn effective(mut self, codex: bool) -> Self {
        self.output = self.output.effective(codex);
        self.input = self.input.supported();
        if self.output == Engine::Mlx && self.voice == "anna" {
            self.voice = "alba"
        }
        self
    }
    pub fn choose(&mut self, choice: Choice, codex: bool) {
        match choice {
            Choice::Output(e) if e.available(codex) => self.output = e,
            Choice::Input(i) => {
                if self.output == Engine::Codex {
                    self.output = Engine::Pocket
                }
                self.input = i;
            }
            Choice::Voice(v) => {
                if self.output == Engine::Codex && !codex {
                    self.output = Engine::Pocket
                }
                self.voice = v;
            }
            _ => return,
        }
        *self = self.effective(codex);
    }
    pub fn input_rows(self) -> Vec<Row> {
        let mut rows = Vec::new();
        let mut add = |group, icon, label: &str, checked, choice| {
            rows.push(Row {
                group,
                icon,
                label: label.to_owned(),
                checked,
                choice,
            })
        };
        for (input, label, icon) in [
            (
                Input::Streaming,
                "CPU / NeMo Streaming",
                "baude-model-nvidia-symbolic",
            ),
            (Input::ParakeetV3, "CPU / Parakeet TDT v3", "baude-model-nvidia-symbolic"),
            (Input::ParakeetV2, "CPU / Parakeet TDT v2", "baude-model-nvidia-symbolic"),
            (Input::Whisper, "CPU / Whisper Base", OPENAI),
            (Input::ParakeetMlx, "MLX / Parakeet TDT v3", APPLE),
            (Input::WhisperMlx, "MLX / Whisper Base", APPLE),
        ] {
            if input.supported() == input {
                add(
                    say("speech.input_model", &[]),
                    icon,
                    label,
                    self.input == input,
                    Some(Choice::Input(input)),
                );
            }
        }
        rows
    }

    pub fn rows(self, codex: bool, account: &Account) -> Vec<Row> {
        let active = self.effective(codex);
        let remote = active.output == Engine::Codex;
        let mut rows = Vec::new();
        let mut add = |group, icon, label: &str, checked, choice| {
            rows.push(Row {
                group,
                icon,
                label: label.to_owned(),
                checked,
                choice,
            })
        };
        for (engine, label, icon) in [
            (Engine::Codex, "Codex Realtime", OPENAI),
            (
                Engine::Pocket,
                "CPU / Pocket TTS",
                "audio-x-generic-symbolic",
            ),
            (Engine::Mlx, "MLX / Pocket TTS", APPLE),
        ] {
            if engine.available(codex) {
                add(
                    say("speech.output_model", &[]),
                    icon,
                    label,
                    active.output == engine,
                    Some(Choice::Output(engine)),
                )
            }
        }
        if remote {
            add(say("speech.input_model", &[]), OPENAI, "Codex Realtime", true, None);
            match account {
                Account::Loading => add(
                    say("speech.codex_voice", &[]),
                    OPENAI,
                    &say("speech.loading_voices", &[]),
                    false,
                    None,
                ),
                Account::Error(e) => add(say("speech.codex_voice", &[]), OPENAI, e, false, None),
                Account::Ready { selected, voices } => {
                    for (id, name) in voices {
                        add(
                            say("speech.codex_voice", &[]),
                            MIC,
                            name,
                            id == selected,
                            Some(Choice::Account(id.clone())),
                        );
                    }
                }
            }
        } else {
            for row in active.input_rows() {
                add(row.group, row.icon, &row.label, row.checked, row.choice);
            }
            for &voice in VOICES {
                if active.output == Engine::Mlx && voice == "anna" {
                    continue;
                }
                let name = format!("{}{}", voice[..1].to_uppercase(), &voice[1..]);
                add(
                    say("deps.voice", &[]),
                    MIC,
                    &name,
                    voice == active.voice,
                    Some(Choice::Voice(voice)),
                );
            }
        }
        rows
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn coupled_codex_and_local_fallback() {
        let mut s = Settings::default();
        let account = Account::Ready {
            selected: "vale".into(),
            voices: vec![("vale".into(), "Vale".into())],
        };
        let remote = s.rows(true, &account);
        assert_eq!(remote.iter().filter(|r| r.checked).count(), 3);
        assert!(remote.iter().any(|r| r.label == "Vale" && r.checked));
        let local = s.rows(false, &account);
        assert!(
            !local
                .iter()
                .any(|r| r.label.contains("Codex") || r.label == "Vale")
        );
        assert_eq!(local.iter().filter(|r| r.checked).count(), 3);
        s.choose(Choice::Input(Input::Whisper), false);
        s.choose(Choice::Voice("marius"), false);
        assert_eq!(
            (s.output, s.input, s.voice),
            (Engine::Pocket, Input::Whisper, "marius")
        );
    }
}

#[test]
#[ignore = "uses the local speech models"]
fn picker_cpu_audio() {
    for &voice in VOICES {
        eprintln!("CPU {voice}");
        let (engine, config) = local::tts(voice).unwrap();
        let reply = engine
            .generate_with_config("Hello there.", &config, None::<fn(&[f32], f32) -> bool>)
            .unwrap();
        assert!(reply.samples().iter().any(|s| s.abs() > 0.01));
    }
}

#[test]
#[ignore = "uses the local MLX runtime"]
fn picker_mlx_audio() {
    let (events, _rx) = tokio::sync::mpsc::unbounded_channel();
    let service = crate::mlx::Service::start(&events).unwrap();
    for &voice in VOICES {
        if voice == "anna" {
            continue;
        }
        eprintln!("MLX {voice}");
        let mut heard = false;
        service
            .endpoint
            .speak(voice, "Hello there.", |pcm| {
                heard |= pcm.iter().any(|s| s.abs() > 0.01);
                true
            })
            .unwrap();
        assert!(heard);
    }
}

#[tokio::test]
#[ignore = "reads the signed-in Codex voice list"]
async fn picker_codex_read() {
    let Account::Ready { selected, voices } = crate::account_voices(None).await.unwrap() else {
        panic!()
    };
    assert!(voices.iter().any(|(id, _)| id == &selected));
    eprintln!("{} Codex voices", voices.len());
}

#[test]
fn parakeet_choices_persist_and_keep_a_single_input_checked() {
    let dir = std::env::temp_dir().join(format!("baude-voice-picker-{}", std::process::id()));
    let file = dir.join("settings.json");
    for input in [Input::ParakeetV2, Input::ParakeetV3, Input::ParakeetMlx] {
        let saved = Settings { output: Engine::Pocket, input, ..Settings::default() };
        saved.save(Ok(file.clone())).unwrap();
        let loaded = Settings::load(Ok(file.clone()));
        assert_eq!(loaded.input, input.supported());
        let rows = loaded.input_rows();
        assert_eq!(rows.iter().filter(|row| row.checked).count(), 1);
        assert_eq!(rows.iter().filter(|row| ["nvidia", "multilingual", "cpu"].iter().all(|w| row.words().to_lowercase().contains(w))).count(), 1);
        assert!(rows.iter().any(|r| r.checked && r.label.contains("Parakeet")));
        assert_eq!(rows.iter().any(|r| r.label == "MLX / Parakeet TDT v3"), Engine::Mlx.available(false));
    }
    fs::remove_file(file).unwrap();
    fs::remove_dir(dir).unwrap();
}
