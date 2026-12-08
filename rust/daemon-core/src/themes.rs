//! The themes this machine's host keeps (the themes, theme_file, theme_save and theme_remove ops), as Python's
//! baudelib/themes.py: a folder, $XDG_DATA_HOME/baude/themes/<name>/, holding theme.css and tokens.json (a resolver
//! document over schema/tokens' light and dark colours), and maybe a package (package.baudetheme, a zip). What each
//! comes to is worked out here for every app alike: each colour that isn't Baude's own, light and dark, as #rrggbb or
//! #rrggbbaa. A theme kept as a package is brought up to date from the site's index at most hourly, in the background.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{Request, types as wire};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    atomic,
    state::{encode, now, os_text, write_strict, xdg},
};

const GROUPS: [&str; 2] = ["libadwaita", "baude"];
const CONTEXTS: [&str; 2] = ["light", "dark"];
const CSS_FILE: &str = "theme.css";
const TOKENS_FILE: &str = "tokens.json";
const SIZE_MAX: usize = 256 * 1024;
const PACKAGE_FILE: &str = "package.baudetheme";
const PACKAGE_MAX: u64 = 64 * 1024 * 1024;
const PART_MAX: i64 = 1024 * 1024;
const GTK: &str = "dev.baude.gtk";
const SITE_INDEX: &str = "https://mpts.ie/apps/baude/themes.json";
const SITE_EVERY_S: f64 = 3600.0;

static NAME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9 _-]{0,39}$").unwrap());
static ALPHA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^alpha\(\{([\w.-]+)\}, ([\d.]+)\)$").unwrap());
static HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^#[0-9a-fA-F]{6}$").unwrap());
/// path: (mtime ns, size, sha256), so a package is hashed once while it's unchanged.
static SHAS: Mutex<BTreeMap<PathBuf, (i128, u64, String)>> = Mutex::new(BTreeMap::new());
/// When the site was last looked at (0: not yet).
static SITE_AT: Mutex<f64> = Mutex::new(0.0);
/// Baude's own token trees, light and dark, as schema/tokens' resolver merges them.
static TREES: LazyLock<BTreeMap<&'static str, Value>> = LazyLock::new(|| {
    CONTEXTS
        .iter()
        .map(|&context| (context, tree(context)))
        .collect()
});

type Result<T> = std::result::Result<T, String>;

pub(crate) fn folder() -> PathBuf {
    xdg("XDG_DATA_HOME", ".local/share").join("baude/themes")
}

pub(crate) fn check_name(name: &str) -> Result<&str> {
    if NAME.is_match(name) {
        Ok(name)
    } else {
        Err("A theme's name is 1 to 40 letters, digits, spaces, - or _, starting with a letter or digit.".into())
    }
}

/// The themes here, by name, case-insensitively in order.
pub(crate) fn names() -> Vec<String> {
    let Ok(listed) = fs::read_dir(folder()) else {
        return vec![];
    };
    let mut out: Vec<String> = listed
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            NAME.is_match(n)
                && [CSS_FILE, TOKENS_FILE, PACKAGE_FILE]
                    .iter()
                    .any(|f| folder().join(n).join(f).is_file())
        })
        .collect();
    out.sort_by_key(|n| n.to_lowercase());
    out
}

/// A theme's files as written: {"css": text or null, "tokens": data or null}; None if it isn't here.
fn files(name: &str) -> Result<Option<wire::ThemeFiles>> {
    let where_ = folder().join(name);
    if !where_.is_dir() {
        return Ok(None);
    }
    let mut css: Option<String> = None;
    let mut tokens: Option<BTreeMap<String, Value>> = None;
    for (key, file) in [("css", CSS_FILE), ("tokens", TOKENS_FILE)] {
        let path = where_.join(file);
        let text = match fs::File::open(&path) {
            Ok(f) => {
                let mut bytes = Vec::new();
                f.take(SIZE_MAX as u64 * 4 + 4)
                    .read_to_end(&mut bytes)
                    .map_err(|e| os_text(&e, None))?;
                String::from_utf8_lossy(&bytes).into_owned()
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => match from_package(name, file) {
                Some(text) => text,
                None => continue,
            },
            Err(e) => return Err(os_text(&e, Some(&path))),
        };
        if text.chars().count() > SIZE_MAX {
            return Err(format!("{name}'s {file} is over {} KB.", SIZE_MAX / 1024));
        }
        if key == "css" {
            css = Some(text);
        } else {
            let parsed: Value = serde_json::from_str(&text)
                .map_err(|e| format!("{name}'s {file} isn't JSON: {}", json_error(&e)))?;
            let obj = parsed
                .as_object()
                .ok_or_else(|| format!("{name}'s {file} must be a JSON object."))?;
            tokens = Some(obj.iter().map(|(k, v)| (k.clone(), v.clone())).collect());
        }
    }
    Ok(Some(wire::ThemeFiles {
        css: Some(css),
        tokens: Some(tokens),
    }))
}

/// A JSON error as Python's json module words the common ones.
fn json_error(e: &serde_json::Error) -> String {
    format!(
        "Expecting value: line {} column {} (char {})",
        e.line(),
        e.column(),
        e.column().saturating_sub(1)
    )
}

fn from_package(name: &str, file: &str) -> Option<String> {
    let path = package_path(name);
    let mut zip = zip::ZipArchive::new(fs::File::open(path).ok()?).ok()?;
    let mut bytes = Vec::new();
    zip.by_name(file)
        .ok()?
        .take(SIZE_MAX as u64 + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    String::from_utf8(bytes).ok()
}

fn package_path(name: &str) -> PathBuf {
    folder().join(name).join(PACKAGE_FILE)
}

/// name's package as the wire has it (ThemePackage): its size, SHA-256 and version; None with none.
fn package(name: &str) -> Option<wire::ThemePackage> {
    let path = package_path(name);
    let st = fs::metadata(&path).ok()?;
    let stamp = crate::platform::mtime_ns(&st);
    let sha = {
        let mut shas = SHAS.lock().unwrap();
        match shas.get(&path) {
            Some((m, s, sha)) if *m == stamp && *s == st.len() => sha.clone(),
            _ => {
                let data = fs::read(&path).ok()?;
                let sha = hex::encode(ring::digest::digest(&ring::digest::SHA256, &data));
                shas.insert(path.clone(), (stamp, st.len(), sha.clone()));
                sha
            }
        }
    };
    let mut out = wire::ThemePackage {
        size: (st.len() as i64).into(),
        sha256: sha,
        version: None,
        baude: None,
        format: None,
    };
    if let Some(manifest) = fs::File::open(&path)
        .ok()
        .and_then(|f| zip::ZipArchive::new(f).ok())
        .and_then(|mut z| {
            let mut s = String::new();
            z.by_name("manifest.json")
                .ok()?
                .read_to_string(&mut s)
                .ok()?;
            serde_json::from_str::<Value>(&s).ok()
        })
        .filter(Value::is_object)
    {
        if let Some(v) = manifest["version"].as_str().filter(|v| !v.is_empty()) {
            out.version = Some(v.to_owned());
        }
        let wire_min = manifest["baude"]["wire_min"].as_i64().map(Into::into);
        let wire_max = manifest["baude"]["wire_max"].as_i64().map(Into::into);
        if wire_min.is_some() || wire_max.is_some() {
            out.baude = Some(wire::ThemeCompat { wire_min, wire_max });
        }
        if let Some(f) = manifest["format"].as_i64() {
            out.format = Some(f.into());
        }
    }
    Some(out)
}

fn works(c: &Value) -> bool {
    let v = baude_wire::constants::VERSION;
    c["wire_min"].as_i64().unwrap_or(0) <= v && c["wire_max"].as_i64().is_none_or(|max| v <= max)
}

fn version_parts(v: &str) -> Vec<u64> {
    static DIGITS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
    DIGITS
        .find_iter(v)
        .filter_map(|m| m.as_str().parse().ok())
        .collect()
}

fn newer(a: &str, b: &str) -> bool {
    !a.is_empty() && version_parts(a) > version_parts(b)
}

fn fetch(url: &str) -> std::result::Result<Vec<u8>, String> {
    let agent = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(60)))
        .build()
        .new_agent();
    let mut response = agent
        .get(url)
        .header("Cache-Control", "no-cache")
        .header("User-Agent", "baude-host")
        .call()
        .map_err(|e| e.to_string())?;
    response
        .body_mut()
        .with_config()
        .limit(PACKAGE_MAX)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Each theme kept here as a package brought up to date from the site's index. The names updated.
fn site_update() -> std::result::Result<Vec<String>, String> {
    let index: Value = serde_json::from_slice(&fetch(SITE_INDEX)?).map_err(|e| e.to_string())?;
    let offered_all = index["themes"].as_array().cloned().unwrap_or_default();
    let mut updated = vec![];
    for name in names() {
        let Some(here) = package(&name) else { continue };
        let here_version = here.version.as_deref().unwrap_or_default();
        let version = |t: &Value| match &t["version"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => other.to_string(),
        };
        let offered: Vec<&Value> = offered_all
            .iter()
            .filter(|t| {
                t.is_object()
                    && t["name"] == json!(name)
                    && works(&t["baude"])
                    && newer(&version(t), here_version)
            })
            .collect();
        let Some(mut best) = offered.first().copied() else {
            continue;
        };
        for t in &offered[1..] {
            if newer(&version(t), &version(best)) {
                best = t;
            }
        }
        let Some(url) = best["url"].as_str() else {
            continue;
        };
        let url = match url::Url::parse(SITE_INDEX).and_then(|b| b.join(url)) {
            Ok(u) => u.to_string(),
            Err(_) => continue,
        };
        let data = fetch(&url)?;
        let sha = hex::encode(ring::digest::digest(&ring::digest::SHA256, &data));
        if best["size"].as_u64() != Some(data.len() as u64) || best["sha256"].as_str() != Some(&sha)
        {
            continue;
        }
        let tmp = folder().join(&name).join(format!("{PACKAGE_FILE}.site"));
        fs::write(&tmp, &data).map_err(|e| os_text(&e, Some(&tmp)))?;
        let result = install_package(&tmp);
        let _ = fs::remove_file(&tmp);
        result?;
        updated.push(name);
    }
    Ok(updated)
}

/// The site looked at for newer packages in the background, if it wasn't in the last hour.
fn site_soon() {
    if std::env::var("BAUDE_THEME_SITE").as_deref() == Ok("0") {
        return;
    }
    {
        let mut at = SITE_AT.lock().unwrap();
        if now() - *at < SITE_EVERY_S {
            return;
        }
        *at = now();
    }
    let work = || {
        if let Err(e) = site_update() {
            eprintln!("themes: the site: {e}");
        }
    };
    if let Ok(handle) = tokio::runtime::Handle::try_current() {
        handle.spawn_blocking(work);
    } else {
        std::thread::Builder::new()
            .name("themes-site".into())
            .spawn(work)
            .ok();
    }
}

/// A part of name's package (theme_file): {name, offset, size, sha256, data (base64)}.
pub(crate) fn package_part(
    name: &str,
    offset: Option<i64>,
    length: Option<i64>,
) -> Result<wire::ThemeFileReply> {
    let info = package(name).ok_or_else(|| format!("{name} has no package."))?;
    let offset = offset.unwrap_or(0).max(0);
    let length = match length {
        Some(n) if n != 0 => n,
        _ => PART_MAX,
    }
    .clamp(1, PART_MAX);
    let path = package_path(name);
    let mut f = fs::File::open(&path).map_err(|e| os_text(&e, Some(&path)))?;
    f.seek(SeekFrom::Start(offset as u64))
        .map_err(|e| os_text(&e, None))?;
    let mut data = Vec::new();
    f.take(length as u64)
        .read_to_end(&mut data)
        .map_err(|e| os_text(&e, None))?;
    Ok(wire::ThemeFileReply {
        name: Some(name.to_owned()),
        offset: Some(offset.into()),
        size: Some(info.size),
        sha256: Some(info.sha256),
        data: Some(STANDARD.encode(data)),
        ..Default::default()
    })
}

fn read_manifest(path: &Path) -> Result<Value> {
    let size = fs::metadata(path)
        .map_err(|e| os_text(&e, Some(path)))?
        .len();
    if size > PACKAGE_MAX {
        return Err(format!(
            "A theme package is at most {} MB.",
            PACKAGE_MAX / (1024 * 1024)
        ));
    }
    let file = fs::File::open(path).map_err(|e| os_text(&e, Some(path)))?;
    let mut zip =
        zip::ZipArchive::new(file).map_err(|_| "A theme package is a zip file.".to_string())?;
    for i in 0..zip.len() {
        let name = zip.name_for_index(i).unwrap_or_default().to_owned();
        let parts: Vec<&str> = name.split(['/', '\\']).collect();
        if name.starts_with('/') || parts.contains(&"..") {
            return Err(format!("{name}: a package's files stay inside it."));
        }
    }
    let mut text = String::new();
    zip.by_name("manifest.json")
        .map_err(|_| "A theme package has a manifest.json at its top.".to_string())?
        .read_to_string(&mut text)
        .map_err(|e| e.to_string())?;
    let manifest: Value = serde_json::from_str(&text).map_err(|e| json_error(&e))?;
    if !manifest.is_object() {
        return Err("manifest.json is an object.".into());
    }
    check_name(manifest["name"].as_str().unwrap_or_default())?;
    Ok(manifest)
}

/// A .baudetheme put here, as the theme its manifest names: its name.
pub(crate) fn install_package(path: &Path) -> Result<String> {
    let manifest = read_manifest(path)?;
    let name = manifest["name"].as_str().unwrap().to_owned();
    let file = fs::File::open(path).map_err(|e| os_text(&e, Some(path)))?;
    if let Ok(mut zip) = zip::ZipArchive::new(file)
        && let Ok(mut tokens) = zip.by_name("tokens.json")
    {
        let mut text = String::new();
        tokens
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let doc: Value = serde_json::from_str(&text).map_err(|e| json_error(&e))?;
        colours(Some(&doc))?;
    }
    let bytes = fs::read(path).map_err(|e| os_text(&e, Some(path)))?;
    let target = folder().join(&name).join(PACKAGE_FILE);
    write_strict(&target, &bytes, None).map_err(|e| os_text(&e, Some(&target)))?;
    Ok(name)
}

// ---- tokens: schema/tokens' resolver, as baudelib/tokens.py reads it

fn document(name: &str) -> Value {
    baude_wire::tokens::DOCUMENTS
        .iter()
        .find(|(file, _)| *file == name)
        .and_then(|(_, text)| serde_json::from_str(text).ok())
        .unwrap_or(Value::Null)
}

fn merge(into: &mut Value, tokens: &Value) {
    let Some(tokens) = tokens.as_object() else {
        return;
    };
    for (key, v) in tokens {
        let group = |x: &Value| x.is_object() && x.get("$value").is_none();
        if group(v) && into.get(key).is_some_and(group) {
            merge(&mut into[key], v);
        } else {
            into[key] = v.clone();
        }
    }
}

fn tree(theme: &str) -> Value {
    let doc = document("baude.resolver.json");
    let mut merged = json!({});
    for step in doc["resolutionOrder"].as_array().into_iter().flatten() {
        let r = step["$ref"].as_str().unwrap_or_default();
        let parts: Vec<&str> = r.split('/').collect();
        let (kind, name) = (parts[1], parts[2]);
        let part = &doc[kind][name];
        let sources = if kind == "modifiers" {
            &part["contexts"][theme]
        } else {
            &part["sources"]
        };
        for source in sources.as_array().into_iter().flatten() {
            match source["$ref"].as_str() {
                Some(file) => merge(&mut merged, &document(file)),
                None => merge(&mut merged, source),
            }
        }
    }
    merged
}

fn alias(value: &Value) -> Option<&str> {
    value
        .as_str()
        .filter(|v| v.len() >= 2 && v.starts_with('{') && v.ends_with('}'))
        .map(|v| &v[1..v.len() - 1])
}

/// Every token under node by its dotted path: ($value, $type, $extensions).
type Flat = Map<String, Value>;

fn flat(node: &Value) -> Flat {
    let mut into = Map::new();
    flat_into(node, &mut vec![], &Value::Null, &Map::new(), &mut into);
    into
}

fn flat_into(
    node: &Value,
    path: &mut Vec<String>,
    kind: &Value,
    ext: &Map<String, Value>,
    into: &mut Flat,
) {
    let kind = node.get("$type").unwrap_or(kind).clone();
    let mut ext = ext.clone();
    if let Some(own) = node.get("$extensions").and_then(Value::as_object) {
        for (k, v) in own {
            ext.insert(k.clone(), v.clone());
        }
    }
    if let Some(value) = node.get("$value") {
        into.insert(path.join("."), json!([value, kind, ext]));
        return;
    }
    for (k, v) in node.as_object().into_iter().flatten() {
        if !k.starts_with('$') && v.is_object() {
            path.push(k.clone());
            flat_into(v, path, &kind, &ext, into);
            path.pop();
        }
    }
}

fn sources(doc: &Value, context: &str) -> Result<Vec<Value>> {
    if !doc.is_object() {
        return Err("tokens.json is a resolver document: {\"sets\": ..., \"modifiers\": {\"theme\": {\"contexts\": {\"light\": [...], \"dark\": [...]}}}}.".into());
    }
    let order: Vec<Value> = match doc.get("resolutionOrder").filter(|o| truthy(o)) {
        Some(Value::Array(o)) => o.clone(),
        Some(other) => vec![other.clone()],
        None => {
            let keys = |k: &str| -> Vec<String> {
                doc.get(k)
                    .and_then(Value::as_object)
                    .map(|m| m.keys().cloned().collect())
                    .unwrap_or_default()
            };
            keys("sets")
                .into_iter()
                .map(|s| json!({"$ref": format!("#/sets/{s}")}))
                .chain(
                    keys("modifiers")
                        .into_iter()
                        .map(|m| json!({"$ref": format!("#/modifiers/{m}")})),
                )
                .collect()
        }
    };
    let mut out = vec![];
    for step in order {
        let r = step.get("$ref").and_then(Value::as_str).unwrap_or_default();
        let parts: Vec<&str> = r.split('/').collect();
        if parts.len() != 3 || parts[0] != "#" || !["sets", "modifiers"].contains(&parts[1]) {
            return Err(format!(
                "tokens.json: {r:?} isn't a set or a modifier of its own (#/sets/<name>)."
            ));
        }
        let part = doc
            .get(parts[1])
            .and_then(|g| g.get(parts[2]))
            .filter(|p| p.is_object())
            .ok_or_else(|| format!("tokens.json: there's no {r}."))?;
        let list = if parts[1] == "modifiers" {
            let contexts = part.get("contexts").cloned().unwrap_or(json!({}));
            if contexts
                .as_object()
                .is_some_and(|c| c.keys().any(|k| !CONTEXTS.contains(&k.as_str())))
            {
                return Err("tokens.json: a modifier's contexts are light and dark.".into());
            }
            contexts.get(context).cloned().unwrap_or(json!([]))
        } else {
            part.get("sources").cloned().unwrap_or(json!([]))
        };
        for source in list.as_array().into_iter().flatten() {
            if !source.is_object() || source.get("$ref").is_some() {
                return Err(
                    "tokens.json: its sources are written in it (no $ref to other files).".into(),
                );
            }
            out.push(source.clone());
        }
    }
    Ok(out)
}

fn truthy(v: &Value) -> bool {
    crate::state::truthy(v)
}

fn rgba(value: &Value, where_: &str) -> Result<[f64; 4]> {
    let Some(obj) = value.as_object() else {
        return Err(format!(
            "{where_}: a colour is {{\"colorSpace\": \"srgb\", \"components\": [r, g, b], \"alpha\"?: a}} or {{\"hex\": \"#rrggbb\"}}, or an alias ({{libadwaita.view_bg_color}})."
        ));
    };
    let rgb: [f64; 3] = if let Some(c) = obj.get("components") {
        if obj.get("colorSpace").is_some_and(|c| c != "srgb") {
            return Err(format!("{where_}: a theme's colours are sRGB."));
        }
        let nums: Vec<f64> = c
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_f64)
            .filter(|x| (0.0..=1.0).contains(x))
            .collect();
        if c.as_array().map(Vec::len) != Some(3) || nums.len() != 3 {
            return Err(format!(
                "{where_}: components are three numbers from 0 to 1."
            ));
        }
        [nums[0], nums[1], nums[2]]
    } else if let Some(h) = obj
        .get("hex")
        .and_then(Value::as_str)
        .filter(|h| HEX.is_match(h))
    {
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap() as f64 / 255.0;
        [c(1), c(3), c(5)]
    } else {
        return Err(format!(
            "{where_}: a colour needs its components or its hex."
        ));
    };
    let a = match obj.get("alpha") {
        None => 1.0,
        Some(a) => match a.as_f64() {
            Some(a) if (0.0..=1.0).contains(&a) => a,
            _ => return Err(format!("{where_}: alpha is from 0 to 1.")),
        },
    };
    Ok([rgb[0], rgb[1], rgb[2], a])
}

fn kind_name(kind: &Value) -> String {
    match kind {
        Value::String(s) => s.clone(),
        Value::Null => "None".into(),
        other => other.to_string(),
    }
}

fn resolve(flat: &Flat, path: &str, seen: &mut Vec<String>) -> Result<[f64; 4]> {
    if seen.iter().any(|s| s == path) {
        seen.push(path.to_owned());
        return Err(format!(
            "tokens.json: an alias's loop, {}",
            seen.join(" -> ")
        ));
    }
    let entry = flat
        .get(path)
        .ok_or_else(|| format!("tokens.json: there's no token {path}."))?;
    let (value, kind) = (&entry[0], &entry[1]);
    if kind != "color" {
        return Err(format!(
            "{path} is a {}: a theme sets colours.",
            kind_name(kind)
        ));
    }
    if let Some(to) = alias(value) {
        seen.push(path.to_owned());
        return resolve(flat, to, seen);
    }
    rgba(value, path)
}

fn round_byte(x: f64) -> u8 {
    (x * 255.0).round_ties_even().clamp(0.0, 255.0) as u8
}

fn hex_of(c: [f64; 4]) -> String {
    let [r, g, b, a] = c.map(round_byte);
    let mut out = format!("#{r:02x}{g:02x}{b:02x}");
    if a < 255 {
        out.push_str(&format!("{a:02x}"));
    }
    out
}

fn colour(flat: &Flat, path: &str, set: &BTreeSet<String>) -> Result<[f64; 4]> {
    if !set.contains(path) {
        let gtk = flat[path][2]
            .get(GTK)
            .and_then(Value::as_str)
            .unwrap_or_default();
        if let Some(m) = ALPHA.captures(gtk)
            && flat.contains_key(&m[1])
        {
            let [r, g, b, a] = resolve(flat, &m[1], &mut vec![])?;
            let n: f64 = m[2]
                .parse()
                .map_err(|_| format!("invalid float: {:?}", &m[2]))?;
            return Ok([r, g, b, a * n]);
        }
    }
    resolve(flat, path, &mut vec![])
}

/// What a theme's tokens.json comes to: (light, dark) maps of path → hex.
pub(crate) fn colours(doc: Option<&Value>) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    let mut light = BTreeMap::new();
    let mut dark = BTreeMap::new();
    for context in CONTEXTS {
        let base = &TREES[context];
        let own = flat(base);
        let mut merged = base.clone();
        let mut set = BTreeSet::new();
        if let Some(doc) = doc {
            for source in sources(doc, context)? {
                for path in flat(&source).keys() {
                    if !GROUPS.contains(&path.split('.').next().unwrap_or_default()) {
                        return Err(format!(
                            "{path}: a theme sets libadwaita's and baude's colours only."
                        ));
                    }
                    if !own.contains_key(path) {
                        return Err(format!(
                            "tokens.json: there's no token {path} (schema/tokens has those it can set)."
                        ));
                    }
                    set.insert(path.clone());
                }
                merge(&mut merged, &source);
            }
        }
        let flat_merged = flat(&merged);
        let target = if context == "light" { &mut light } else { &mut dark };
        for (path, entry) in &flat_merged {
            if GROUPS.contains(&path.split('.').next().unwrap_or_default()) && entry[1] == "color" {
                let now = hex_of(colour(&flat_merged, path, &set)?);
                if now != hex_of(colour(&own, path, &BTreeSet::new())?) {
                    target.insert(path.clone(), now);
                }
            }
        }
    }
    Ok((light, dark))
}

/// A theme as the wire has it (Theme): its name, CSS and colours, or an error in their place.
pub(crate) fn theme(name: &str) -> wire::Theme {
    let result = (|| -> Result<wire::Theme> {
        let Some(f) = files(name)? else {
            return Ok(wire::Theme {
                name: name.to_owned(),
                error: Some(format!("There's no theme {name}.")),
                ..Default::default()
            });
        };
        let tokens_val = f
            .tokens
            .flatten()
            .map(|m| Value::Object(m.into_iter().collect()));
        let (light, dark) = colours(tokens_val.as_ref())?;
        Ok(wire::Theme {
            name: name.to_owned(),
            css: Some(f.css.flatten().unwrap_or_default()),
            light: Some(light),
            dark: Some(dark),
            package: package(name),
            error: None,
        })
    })();
    result.unwrap_or_else(|e| wire::Theme {
        name: name.to_owned(),
        error: Some(e),
        ..Default::default()
    })
}

pub(crate) fn listing() -> Vec<wire::Theme> {
    let names = names();
    if names.iter().any(|n| package_path(n).is_file()) {
        site_soon();
    }
    names.iter().map(|n| theme(n)).collect()
}

/// A theme written once its tokens are checked: what it had before ({css, tokens}, or None if new).
pub(crate) fn save(
    name: &str,
    css: Option<&str>,
    tokens: Option<&BTreeMap<String, Value>>,
) -> Result<Option<wire::ThemeFiles>> {
    let name = check_name(name)?;
    if let Some(css) = css
        && css.len() > SIZE_MAX
    {
        return Err(format!(
            "A theme's CSS is text, at most {} KB.",
            SIZE_MAX / 1024
        ));
    }
    if css.is_none() && tokens.is_none() {
        return Err("A theme has CSS, tokens or both.".into());
    }
    let tokens_val = tokens.map(|t| Value::Object(t.iter().map(|(k, v)| (k.clone(), v.clone())).collect()));
    if let Some(tokens_val) = &tokens_val {
        colours(Some(tokens_val))?;
        if atomic::dumps(tokens_val, None).len() > SIZE_MAX {
            return Err(format!(
                "A theme's tokens are at most {} KB.",
                SIZE_MAX / 1024
            ));
        }
    }
    let before = files(name)?;
    let where_ = folder().join(name);
    fs::create_dir_all(&where_).map_err(|e| os_text(&e, Some(&where_)))?;
    let tokens_text = tokens_val.as_ref().map(|t| atomic::dumps(t, Some(2)));
    for (file, data) in [
        (CSS_FILE, css.map(|c| c.as_bytes().to_vec())),
        (TOKENS_FILE, tokens_text),
    ] {
        let path = where_.join(file);
        match data {
            None => {
                if path.exists() {
                    fs::remove_file(&path).map_err(|e| os_text(&e, Some(&path)))?;
                }
            }
            Some(data) => write_strict(&path, &data, None).map_err(|e| os_text(&e, Some(&path)))?,
        }
    }
    Ok(before)
}

/// A theme taken away: what it had ({css, tokens}), or None if it wasn't here.
pub(crate) fn remove(name: &str) -> Result<Option<wire::ThemeFiles>> {
    let before = files(name)?;
    if before.is_some() {
        let path = folder().join(name);
        fs::remove_dir_all(&path).map_err(|e| os_text(&e, Some(&path)))?;
    }
    Ok(before)
}

/// The ops: themes, theme_file, theme_save, theme_remove.
pub(crate) fn handle(request: &Request) -> Value {
    let req = Some(request.req().cloned());
    let fail = |e: String| {
        encode(wire::Error {
            req: req.clone(),
            error: e,
            ..Default::default()
        })
    };
    match request {
        Request::Themes(_) => encode(wire::ThemesReply {
            req,
            themes: Some(listing()),
            ..Default::default()
        }),
        Request::ThemeFile(f) => match check_name(&f.name).and_then(|n| {
            package_part(
                n,
                f.offset.as_ref().and_then(|x| x.as_i64()),
                f.length.as_ref().and_then(|x| x.as_i64()),
            )
        }) {
            Ok(mut part) => {
                part.req = req;
                encode(part)
            }
            Err(e) => fail(e),
        },
        Request::ThemeRemove(r) => match check_name(&r.name).and_then(remove) {
            Ok(before) => encode(wire::ThemeRemoved {
                req,
                before: Some(before),
                ..Default::default()
            }),
            Err(e) => fail(e),
        },
        Request::ThemeSave(s) => {
            let css = s.css.as_ref().and_then(|o| o.as_deref());
            let tokens = s.tokens.as_ref().and_then(|o| o.as_ref());
            match save(&s.name, css, tokens) {
                Ok(before) => encode(wire::ThemeSaved {
                    req,
                    theme: Some(theme(&s.name)),
                    before: Some(before),
                    ..Default::default()
                }),
                Err(e) => fail(e),
            }
        }
        _ => fail("unexpected theme request".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn baude_own_colours_come_to_nothing() {
        let (light, dark) = colours(None).unwrap();
        assert!(light.is_empty() && dark.is_empty());
    }

    #[test]
    fn names_are_checked() {
        assert!(check_name("ok name").is_ok());
        assert!(check_name(" bad").is_err());
        assert!(check_name(&"x".repeat(41)).is_err());
    }

    #[test]
    fn hex_rounds_half_to_even() {
        assert_eq!(hex_of([0.5, 0.0, 1.0, 1.0]), "#8000ff");
        assert_eq!(hex_of([0.0, 0.0, 0.0, 0.5]), "#00000080");
    }
}
