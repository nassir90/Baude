//! schema/ui read as baudelib/uiindex.py reads it, for what the apps tell the host: each part's copy keys, by the
//! entity it's in. Read once, from the checkout the host runs from (as Python reads it from its own).

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::OnceLock,
};

/// A part of schema/ui's entity, as far as it's read here: its name, its copy keys, its own parts.
#[derive(Default, serde::Deserialize)]
#[serde(default)]
struct Part {
    #[serde(deserialize_with = "crate::given::string")]
    name: Option<String>,
    #[serde(deserialize_with = "crate::given::each")]
    copy: Vec<String>,
    #[serde(deserialize_with = "crate::given::each")]
    parts: Vec<Part>,
}

static CHECKOUT: OnceLock<PathBuf> = OnceLock::new();
static COPY: OnceLock<HashMap<String, Vec<(String, String)>>> = OnceLock::new();

/// The checkout schema/ui's read from.
pub(crate) fn set_checkout(checkout: &Path) {
    let _ = CHECKOUT.set(checkout.to_owned());
}

fn parts(entity: &str, items: &[Part], copies: &mut HashMap<String, Vec<(String, String)>>) {
    for p in items {
        let Some(name) = p.name.as_deref() else {
            continue;
        };
        for key in &p.copy {
            copies.entry(key.clone()).or_default().push((entity.to_owned(), name.to_owned()));
        }
        parts(entity, &p.parts, copies);
    }
}

fn copies() -> &'static HashMap<String, Vec<(String, String)>> {
    COPY.get_or_init(|| {
        let mut copies = HashMap::new();
        let Some(dir) = CHECKOUT.get().map(|c| c.join("schema/ui")) else {
            return copies;
        };
        let mut files: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "json"))
            .collect();
        files.sort();
        for path in files {
            let Some(entry) = std::fs::read(&path).ok().and_then(|b| crate::given::parse::<Part>(&b)) else {
                continue;
            };
            let entity = path
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            parts(&entity, &entry.parts, &mut copies);
        }
        copies
    })
}

/// The part of entity whose copy has key, or None.
pub(crate) fn part_by_copy(entity: &str, key: &str) -> Option<String> {
    copies()
        .get(key)?
        .iter()
        .find(|(e, _)| e == entity)
        .map(|(_, p)| p.clone())
}

/// The checkout the host runs from, once it's set.
pub(crate) fn checkout() -> Option<&'static Path> {
    CHECKOUT.get().map(PathBuf::as_path)
}
