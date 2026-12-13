//! Shared choices and preference migration for the two desktop palettes.
use crate::{Engine, local};
use serde_json::json;
use std::{fs, io, path::PathBuf};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Input {
    Streaming,
    Whisper,
    WhisperMlx,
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
    pub group: &'static str,
    pub label: String,
    pub icon: &'static str,
    pub checked: bool,
    pub choice: Option<Choice>,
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
            input,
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
        if self.input == Input::WhisperMlx && !Engine::Mlx.available(false) {
            self.input = Input::Whisper
        }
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
            (Input::Whisper, "CPU / Whisper Base", OPENAI),
            (Input::WhisperMlx, "MLX / Whisper Base", APPLE),
        ] {
            if input != Input::WhisperMlx || Engine::Mlx.available(false) {
                add(
                    "Input Model",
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
                    "Output Model",
                    icon,
                    label,
                    active.output == engine,
                    Some(Choice::Output(engine)),
                )
            }
        }
        if remote {
            add("Input Model", OPENAI, "Codex Realtime", true, None);
            match account {
                Account::Loading => add(
                    "Voice · Codex account",
                    OPENAI,
                    "Loading voices…",
                    false,
                    None,
                ),
                Account::Error(e) => add("Voice · Codex account", OPENAI, e, false, None),
                Account::Ready { selected, voices } => {
                    for (id, name) in voices {
                        add(
                            "Voice · Codex account",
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
                    "Voice",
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
