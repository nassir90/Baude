//! Voice runs in the desktop app. Probe its own cache once per local Dependencies
//! reply, even when the daemon has a different environment or an older version.
use crate::{local, picker, streaming};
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

fn hub() -> PathBuf {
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

pub(super) fn mlx_parakeet(dir: &Path) -> Option<PathBuf> {
    if !files(dir, &["mlx/bin/mlx_audio.server", "mlx/bin/python"]) {
        return None;
    }
    weights(&hub(), crate::mlx::PARAKEET).filter(|p| files(p, &["tokenizer.model", "tokenizer.vocab", "vocab.txt"]))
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
    add(
        "silero-vad",
        "Silero VAD",
        "cpu",
        files(&dir, &["silero_vad.onnx"]).then(|| dir.join("silero_vad.onnx")),
    );
    add(
        "nemo-streaming",
        "CPU / NeMo Streaming",
        "cpu",
        nemo(&dir).then(|| dir.join(streaming::MODEL)),
    );
    for (id, label, model) in [
        ("parakeet-v3", "CPU / Parakeet TDT v3", local::V3),
        ("parakeet-v2", "CPU / Parakeet TDT v2", local::V2),
    ] {
        add(id, label, id, transducer(&dir, model).then(|| dir.join(model)));
    }
    add(
        "whisper-base",
        "CPU / Whisper Base",
        "cpu",
        whisper(&dir).then(|| dir.join(local::ASR)),
    );
    let samples = picker::VOICES
        .iter()
        .all(|v| files(&dir, &[&format!("{v}.wav")]));
    add(
        "pocket-tts",
        "CPU / Pocket TTS",
        "cpu",
        (samples && pocket(&dir)).then(|| dir.join(local::TTS)),
    );
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        add("parakeet-mlx", "MLX / Parakeet TDT v3", "parakeet-mlx", mlx_parakeet(&dir));
        let hub = hub();
        add(
            "mlx-audio",
            "MLX Audio",
            "mlx",
            files(&dir, &["mlx/bin/mlx_audio.server", "mlx/bin/python"])
                .then(|| dir.join("mlx/bin/mlx_audio.server")),
        );
        add(
            "mlx-whisper-base",
            "MLX / Whisper Base",
            "mlx",
            weights(&hub, "whisper-base.en-asr-8bit").filter(|p| files(p, &["tokenizer.json"])),
        );
        let embeddings=hub.join("models--kyutai--pocket-tts-without-voice-cloning/snapshots/d4fdd22ae8c8e1cb3634e150ebeff1dab2d16df3/embeddings");
        add(
            "mlx-pocket-tts",
            "MLX / Pocket TTS",
            "mlx",
            weights(&hub, "pocket-tts-8bit").filter(|_| {
                picker::VOICES
                    .iter()
                    .filter(|v| **v != "anna")
                    .all(|v| files(&embeddings, &[&format!("{v}.safetensors")]))
            }),
        );
    }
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
