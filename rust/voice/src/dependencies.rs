//! Voice runs in the desktop app. Probe its own cache once per local Dependencies
//! reply, even when the daemon has a different environment or an older version.
use crate::{Engine, Missing, local, picker, streaming};
use baude_wire::types::{Dep, DepWhere, DepsReply};
use std::{
    env, fs,
    path::{Path, PathBuf},
    process::Command,
};

const INSTALL: &str = "--install-voice-models";

/// Run the packaged, checksum-verifying installer only when explicitly requested.
pub fn install_command() -> Option<i32> {
    let mut args = env::args_os().skip(1);
    if args.next()?.to_str()? != INSTALL {
        return None;
    }
    let mut cmd = Command::new("bash");
    cmd.env("BAUDE_VOICE_REPAIR", "1")
        .args(["-c", include_str!("../models.sh"), "models.sh"]);
    match args.next().as_deref().and_then(|a| a.to_str()) {
        Some("cpu") => (),
        Some("parakeet-v2") => { cmd.arg("--parakeet-v2"); }
        Some("parakeet-v3") => { cmd.arg("--parakeet-v3"); }
        Some("parakeet-mlx") if cfg!(all(target_os = "macos", target_arch = "aarch64")) => {
            cmd.arg("--parakeet-mlx");
        }
        Some("mlx") if cfg!(all(target_os = "macos", target_arch = "aarch64")) => {
            cmd.arg("--mlx");
        }
        _ => {
            eprintln!("Expected {INSTALL} cpu, mlx, parakeet-v2, parakeet-v3 or parakeet-mlx");
            return Some(2);
        }
    }
    Some(match cmd.status() {
        Ok(s) => s.code().unwrap_or(1),
        Err(e) => {
            eprintln!("Cannot start voice installer: {e}");
            1
        }
    })
}

fn files(dir: &Path, names: &[&str]) -> bool {
    names.iter().all(|n| {
        dir.join(n)
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() > 0)
    })
}

pub(super) fn whisper(dir: &Path) -> bool {
    files(
        &dir.join(local::ASR),
        &[
            "base.en-encoder.int8.onnx",
            "base.en-decoder.int8.onnx",
            "base.en-tokens.txt",
        ],
    )
}
pub(super) fn pocket(dir: &Path) -> bool {
    files(
        &dir.join(local::TTS),
        &[
            "lm_flow.int8.onnx",
            "lm_main.int8.onnx",
            "encoder.onnx",
            "decoder.int8.onnx",
            "text_conditioner.onnx",
            "vocab.json",
            "token_scores.json",
        ],
    )
}
pub(super) fn nemo(dir: &Path) -> bool {
    transducer(dir, streaming::MODEL)
}

pub(super) fn transducer(dir: &Path, model: &str) -> bool {
    files(
        &dir.join(model),
        &[
            "encoder.int8.onnx",
            "decoder.int8.onnx",
            "joiner.int8.onnx",
            "tokens.txt",
        ],
    )
}

pub(super) fn hub() -> PathBuf {
    let var = |name| env::var_os(name).map(PathBuf::from);
    var("HF_HUB_CACHE")
        .or_else(|| var("HUGGINGFACE_HUB_CACHE"))
        .unwrap_or_else(|| {
            var("HF_HOME")
                .unwrap_or_else(|| {
                    var("XDG_CACHE_HOME")
                        .unwrap_or_else(|| env::home_dir().unwrap_or_default().join(".cache"))
                        .join("huggingface")
                })
                .join("hub")
        })
}

fn weights(hub: &Path, name: &str) -> Option<PathBuf> {
    let repo = hub.join(format!("models--mlx-community--{name}"));
    let rev = fs::read_to_string(repo.join("refs/main")).ok()?;
    let snapshot = repo.join("snapshots").join(rev.trim());
    files(&snapshot, &["config.json", "model.safetensors"]).then_some(snapshot)
}

const fn picked(name: &'static str) -> Missing {
    Missing { name, picked: true }
}
/// Each part by the name its row here has: what's said when it's missed names the row to look for.
const DETECTOR: Missing = Missing { name: "Silero VAD", picked: false };
const STREAMING: Missing = picked("CPU / NeMo Streaming");
const PARAKEET_V3: Missing = picked("CPU / Parakeet TDT v3");
const PARAKEET_V2: Missing = picked("CPU / Parakeet TDT v2");
const WHISPER: Missing = picked("CPU / Whisper Base");
pub(super) const POCKET: Missing = picked("CPU / Pocket TTS");
const MLX: Missing = picked("MLX Audio");
const MLX_PARAKEET: Missing = picked("MLX / Parakeet TDT v3");
const MLX_WHISPER: Missing = picked("MLX / Whisper Base");
const MLX_POCKET: Missing = picked("MLX / Pocket TTS");

pub(super) fn detector(dir: &Path) -> Option<Missing> {
    (!files(dir, &["silero_vad.onnx"])).then_some(DETECTOR)
}

/// The model in `dir`'s folder `model` that a recogniser in the app itself loads, if it isn't there.
pub(super) fn offline(dir: &Path, model: &str) -> Option<Missing> {
    match model {
        local::ASR => (!whisper(dir)).then_some(WHISPER),
        local::V2 => (!transducer(dir, model)).then_some(PARAKEET_V2),
        _ => (!transducer(dir, model)).then_some(PARAKEET_V3),
    }
}

/// MLX Audio itself: the server run, and the Python it runs on (a link: one leading nowhere is as good as none).
pub(super) fn mlx(dir: &Path) -> Option<Missing> {
    (!files(dir, &["mlx/bin/mlx_audio.server", "mlx/bin/python"])).then_some(MLX)
}

fn mlx_parakeet(hub: &Path) -> Option<PathBuf> {
    weights(hub, crate::mlx::PARAKEET).filter(|p| files(p, &["tokenizer.model", "tokenizer.vocab", "vocab.txt"]))
}

fn mlx_whisper(hub: &Path) -> Option<PathBuf> {
    weights(hub, crate::mlx::WHISPER).filter(|p| files(p, &["tokenizer.json"]))
}

fn mlx_pocket(hub: &Path) -> Option<PathBuf> {
    let embeddings=hub.join("models--kyutai--pocket-tts-without-voice-cloning/snapshots/d4fdd22ae8c8e1cb3634e150ebeff1dab2d16df3/embeddings");
    weights(hub, "pocket-tts-8bit").filter(|_| {
        picker::VOICES
            .iter()
            .filter(|v| **v != "anna")
            .all(|v| files(&embeddings, &[&format!("{v}.safetensors")]))
    })
}

/// The first thing hearing with `input` needs that isn't installed, the model itself (what the settings name) before
/// what runs it. Every input has its own arm: one with no look here
/// is recorded with a model that isn't there, and fails as its first phrase ends (BaudeInternal#764).
pub(super) fn hearing(dir: &Path, hub: &Path, input: picker::Input) -> Option<Missing> {
    use picker::Input;
    detector(dir).or_else(|| match input {
        Input::Streaming => (!nemo(dir)).then_some(STREAMING),
        Input::Whisper => offline(dir, local::ASR),
        Input::ParakeetV2 => offline(dir, local::V2),
        Input::ParakeetV3 => offline(dir, local::V3),
        Input::ParakeetMlx => mlx_parakeet(hub).is_none().then_some(MLX_PARAKEET).or_else(|| mlx(dir)),
        Input::WhisperMlx => mlx_whisper(hub).is_none().then_some(MLX_WHISPER).or_else(|| mlx(dir)),
    })
}

/// The first thing speaking with `output` needs that isn't installed.
pub(super) fn speaking(dir: &Path, hub: &Path, output: Engine, voice: &str) -> Option<Missing> {
    match output {
        Engine::Codex => None,
        Engine::Pocket => (!pocket(dir) || !files(dir, &[&format!("{voice}.wav")])).then_some(POCKET),
        Engine::Mlx => mlx_pocket(hub).is_none().then_some(MLX_POCKET).or_else(|| mlx(dir)),
    }
}

pub fn append(reply: &mut DepsReply) {
    let deps = reply.deps.get_or_insert_default();
    let exe = env::current_exe()
        .ok()
        .and_then(|p| p.into_os_string().into_string().ok());
    let mut add = |id: &str, name: &str, kind: &str, path: Option<PathBuf>| {
        let fix = exe
            .as_ref()
            .map(|p| format!("'{}' {INSTALL} {kind}", p.replace('\'', "'\"'\"'")));
        deps.push(Dep {
            dep: id.into(),
            name: name.into(),
            r#where: Some(DepWhere::App),
            present: path.is_some(),
            path: Some(path.map(|p| p.display().to_string())),
            group: Some(Some("deps.voice".into())),
            fix: Some(fix),
            ready: None,
            link: None,
            check: None,
        });
    };
    let dir = local::root();
    add("silero-vad", DETECTOR.name, "cpu", detector(&dir).is_none().then(|| dir.join("silero_vad.onnx")));
    add("nemo-streaming", STREAMING.name, "cpu", nemo(&dir).then(|| dir.join(streaming::MODEL)));
    for (id, model, missing) in [("parakeet-v3", local::V3, PARAKEET_V3), ("parakeet-v2", local::V2, PARAKEET_V2)] {
        add(id, missing.name, id, transducer(&dir, model).then(|| dir.join(model)));
    }
    add("whisper-base", WHISPER.name, "cpu", whisper(&dir).then(|| dir.join(local::ASR)));
    let samples = picker::VOICES
        .iter()
        .all(|v| files(&dir, &[&format!("{v}.wav")]));
    add("pocket-tts", POCKET.name, "cpu", (samples && pocket(&dir)).then(|| dir.join(local::TTS)));
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        let hub = hub();
        let runtime = mlx(&dir).is_none();
        add("parakeet-mlx", MLX_PARAKEET.name, "parakeet-mlx", mlx_parakeet(&hub).filter(|_| runtime));
        add("mlx-audio", MLX.name, "mlx", runtime.then(|| dir.join("mlx/bin/mlx_audio.server")));
        add("mlx-whisper-base", MLX_WHISPER.name, "mlx", mlx_whisper(&hub));
        add("mlx-pocket-tts", MLX_POCKET.name, "mlx", mlx_pocket(&hub));
    }
}

/// Linux often has no shasum: the installer's files are checked with sha256sum there.
#[cfg(target_os = "linux")]
#[test]
fn the_installer_checks_files_without_shasum() {
    let root = env::temp_dir().join(format!("baude-voice-sums-{}", std::process::id()));
    fs::create_dir_all(&root).unwrap();
    std::os::unix::fs::symlink("/usr/bin/sha256sum", root.join("sha256sum")).unwrap();
    fs::write(root.join("model"), "words").unwrap();
    let sums = include_str!("../models.sh").lines().find(|l| l.starts_with("sums()")).unwrap();
    let checked = |hash: &str| {
        let script = format!("{sums}\necho '{hash}  model' | sums");
        Command::new("/usr/bin/env").args(["-i", &format!("PATH={}", root.display()), "/bin/bash", "-c", &script]).current_dir(&root).output().unwrap().status.success()
    };
    assert!(checked("dba36bffa5cab0f922d087a3aeb179f9d4e745df40b323e1b1471402848c8a3e"));
    assert!(!checked(&"0".repeat(64)));
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn desktop_dependency_rows() {
    let mut reply = DepsReply::default();
    append(&mut reply);
    let deps = reply.deps.unwrap();
    assert!(deps.len() >= 4);
    for d in deps {
        println!("{} installed={}", d.name, d.present);
        assert_eq!(d.r#where, Some(DepWhere::App));
        assert!(d.fix.flatten().unwrap().contains(INSTALL));
        assert_eq!(d.present, d.path.flatten().is_some());
    }
}

#[test]
fn parakeet_needs_every_nonempty_transducer_file() {
    let root = env::temp_dir().join(format!("baude-voice-deps-{}", std::process::id()));
    let dir = root.join(local::V3);
    fs::create_dir_all(&dir).unwrap();
    for file in ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"] {
        fs::write(dir.join(file), "").unwrap();
        assert!(!transducer(&root, local::V3));
        fs::write(dir.join(file), "data").unwrap();
    }
    assert!(transducer(&root, local::V3));
    assert!(!transducer(&root, local::V2));
    fs::remove_dir_all(root).unwrap();
}

/// Every input and output, with each thing it needs away in turn: that one named, and nothing named with all there.
#[test]
fn what_is_missing_is_named_for_every_model() {
    use picker::Input::*;
    let root = tempfile::tempdir().unwrap();
    let (dir, hub) = (root.path().join("voice"), root.path().join("hub"));
    let put = |path: PathBuf| {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "data").unwrap();
    };
    let transducers = |model: &str| ["encoder.int8.onnx", "decoder.int8.onnx", "joiner.int8.onnx", "tokens.txt"].map(|f| dir.join(model).join(f)).to_vec();
    let weights = |name: &str, more: &[&str]| {
        let repo = hub.join(format!("models--mlx-community--{name}"));
        let snapshot = repo.join("snapshots/data");
        ["config.json", "model.safetensors"].iter().chain(more).map(|f| snapshot.join(f)).chain([repo.join("refs/main")]).collect::<Vec<_>>()
    };
    let whisper = ["base.en-encoder.int8.onnx", "base.en-decoder.int8.onnx", "base.en-tokens.txt"].map(|f| dir.join(local::ASR).join(f)).to_vec();
    let runtime = vec![dir.join("mlx/bin/mlx_audio.server"), dir.join("mlx/bin/python")];
    let detector = vec![dir.join("silero_vad.onnx")];
    for (input, needs) in [
        (Streaming, vec![(STREAMING, transducers(streaming::MODEL))]),
        (Whisper, vec![(WHISPER, whisper)]),
        (ParakeetV2, vec![(PARAKEET_V2, transducers(local::V2))]),
        (ParakeetV3, vec![(PARAKEET_V3, transducers(local::V3))]),
        (WhisperMlx, vec![(MLX, runtime.clone()), (MLX_WHISPER, weights(crate::mlx::WHISPER, &["tokenizer.json"]))]),
        (ParakeetMlx, vec![(MLX, runtime.clone()), (MLX_PARAKEET, weights(crate::mlx::PARAKEET, &["tokenizer.model", "tokenizer.vocab", "vocab.txt"]))]),
    ] {
        let needs: Vec<_> = [(DETECTOR, detector.clone())].into_iter().chain(needs).collect();
        needs.iter().flat_map(|(_, f)| f).for_each(|f| put(f.clone()));
        assert_eq!(hearing(&dir, &hub, input), None, "{input:?}");
        for (missing, files) in &needs {
            for file in files {
                fs::remove_file(file).unwrap();
                assert_eq!(hearing(&dir, &hub, input), Some(*missing), "{input:?} without {}", file.display());
                put(file.clone());
            }
        }
        fs::remove_dir_all(root.path().join("voice")).unwrap();
        let _ = fs::remove_dir_all(&hub);
    }
    assert_eq!(speaking(&dir, &hub, Engine::Codex, "alba"), None);
    assert_eq!(speaking(&dir, &hub, Engine::Pocket, "alba"), Some(POCKET));
    assert_eq!(speaking(&dir, &hub, Engine::Mlx, "alba"), Some(MLX_POCKET));
    // (neither there: the model picked is what's named)
    detector.into_iter().for_each(put);
    assert_eq!(hearing(&dir, &hub, WhisperMlx), Some(MLX_WHISPER));
}
