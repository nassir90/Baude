//! Embeds schema/copy (Baude's copy, as baudelib/wording.py reads it) and schema/deps (baudelib/deps.py's table).
use std::{env, fs, path::Path};

fn main() {
    // (what a release binary says of itself: install.rs's RELEASE, COMMIT and TARGET)
    println!(
        "cargo:rustc-env=BAUDE_TARGET={}",
        env::var("TARGET").unwrap()
    );
    println!("cargo:rerun-if-env-changed=BAUDE_RELEASE");
    println!("cargo:rerun-if-env-changed=BAUDE_COMMIT");
    // (when that commit was made, for a release whose host has no checkout holding it: install.rs's COMMIT_MADE)
    if let Ok(commit) = env::var("BAUDE_COMMIT")
        && let Ok(out) = std::process::Command::new("git")
            .args(["-C", env!("CARGO_MANIFEST_DIR"), "show", "-s", "--format=%ct", &commit])
            .output()
        && out.status.success()
        && let Ok(made) = String::from_utf8_lossy(&out.stdout).trim().parse::<i64>()
    {
        println!("cargo:rustc-env=BAUDE_COMMIT_MADE={made}");
    }
    let out = embed("copy", "COPY") + &embed("deps", "DEPS");
    fs::write(
        Path::new(&env::var("OUT_DIR").unwrap()).join("schema_files.rs"),
        out,
    )
    .unwrap();
}

/// A const of (name, its JSON) for each file of schema/<folder>.
fn embed(folder: &str, name: &str) -> String {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../schema")
        .join(folder);
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = fs::read_dir(&dir)
        .expect("schema/copy")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|f| !f.starts_with('.') && f.ends_with(".json"))
        .collect();
    files.sort();
    let mut out = format!("#[allow(dead_code)]\npub(crate) const {name}: &[(&str, &str)] = &[\n");
    for f in files {
        let path = dir.join(&f).canonicalize().unwrap();
        println!("cargo:rerun-if-changed={}", path.display());
        out += &format!(
            "    ({:?}, include_str!({:?})),\n",
            &f[..f.len() - 5],
            path.display().to_string()
        );
    }
    out += "];\n";
    out
}
