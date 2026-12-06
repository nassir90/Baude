//! Embeds schema/copy (every app's UI words) as one JSON object: file stem -> its messages.

use std::{env, fs, path::Path};

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/copy");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut all = serde_json::Map::new();
    let mut entries: Vec<_> = fs::read_dir(&dir)
        .expect("schema/copy")
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for path in entries {
        if path.extension().and_then(|e| e.to_str()) != Some("json") {
            continue;
        }
        println!("cargo:rerun-if-changed={}", path.display());
        let doc: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        let stem = path.file_stem().unwrap().to_string_lossy().into_owned();
        all.insert(stem, doc["messages"].clone());
    }
    let out = Path::new(&env::var("OUT_DIR").unwrap()).join("copy.json");
    fs::write(out, serde_json::to_vec(&all).unwrap()).unwrap();
}
