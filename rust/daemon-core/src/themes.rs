//! The themes this machine's host keeps (the themes, theme_file, theme_save and theme_remove ops):
//! each a folder, $XDG_DATA_HOME/baude/themes/<name>/, holding theme.css and tokens.json (a resolver
//! document over schema/tokens' light and dark colours), and maybe a package (package.baudetheme, a zip). What each
//! comes to is worked out here for every app alike: each colour that isn't Baude's own, light and dark, as #rrggbb or
//! #rrggbbaa. A theme kept as a package is brought up to date from the site's index at most hourly, in the background.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{Request, types as wire};
use regex::Regex;
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::{
    atomic,
    given::Scalar,
    state::{now, os_text, write_strict, xdg},
};

const GROUPS: [&str; 2] = ["libadwaita", "baude"];
const CONTEXTS: [&str; 2] = ["light", "dark"];
const CSS_FILE: &str = "theme.css";
const TOKENS_FILE: &str = "tokens.json";
const SIZE_MAX: usize = 256 * 1024;
const PACKAGE_FILE: &str = "package.baudetheme";
const PACKAGE_MAX: u64 = 64 * 1024 * 1024;
const PART_MAX: i64 = 1024 * 1024;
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
static TREES: LazyLock<BTreeMap<&'static str, Group>> = LazyLock::new(|| {
    CONTEXTS
        .iter()
        .map(|&context| (context, tree(context)))
        .collect()
});

type Result<T> = std::result::Result<T, String>;

/// A package's manifest.json, as far as it's read (a theme maker's: each field read as it's written).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    #[serde(deserialize_with = "crate::given::string")]
    name: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    version: Option<String>,
    #[serde(deserialize_with = "crate::given::whole")]
    format: Option<i64>,
    #[serde(deserialize_with = "crate::given::lenient")]
    baude: Compat,
    /// Its options, as given (checked as it's listed: options; not a list, none: the rest still read).
    #[serde(default, deserialize_with = "crate::given::lenient")]
    options: Vec<Value>,
}

/// Which of the wire's versions a package works with.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Compat {
    #[serde(deserialize_with = "crate::given::whole")]
    wire_min: Option<i64>,
    #[serde(deserialize_with = "crate::given::whole")]
    wire_max: Option<i64>,
}

/// The site's index of themes (themes.json).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Index {
    #[serde(deserialize_with = "crate::given::every")]
    themes: Vec<Offer>,
}

/// A package the site offers.
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Offer {
    #[serde(deserialize_with = "crate::given::string")]
    name: Option<String>,
    version: Option<Scalar>,
    #[serde(deserialize_with = "crate::given::lenient")]
    baude: Compat,
    #[serde(deserialize_with = "crate::given::string")]
    url: Option<String>,
    size: Option<u64>,
    #[serde(deserialize_with = "crate::given::string")]
    sha256: Option<String>,
}

impl Offer {
    fn version(&self) -> String {
        match &self.version {
            None | Some(Scalar::Other(crate::given::Kind::Null)) => String::new(),
            Some(Scalar::Text(s)) => s.clone(),
            Some(other) => other.py_str(),
        }
    }
}

/// A tokens.json as the resolver reads it, or what's wrong with it.
/// (DTCG tokens: any JSON in the schema)
fn resolver_of(tokens: &BTreeMap<String, Value>) -> Result<Resolver> {
    serde_json::from_value(Value::Object(tokens.clone().into_iter().collect())).map_err(|e| format!("tokens.json: {e}"))
}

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
    let mut out: Vec<String> = fs::read_dir(folder()).into_iter().flatten()
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| {
            NAME.is_match(n)
                && [CSS_FILE, TOKENS_FILE, PACKAGE_FILE]
                    .iter()
                    .any(|f| folder().join(n).join(f).is_file())
        })
        .collect();
    out.extend(baude_bundled_themes::names().map(str::to_owned));
    out.sort_by_key(|n| n.to_lowercase());
    out.dedup_by(|a, b| a.eq_ignore_ascii_case(b));
    out
}

/// A theme's own files here, never its package's or a bundled one's (undoing a save puts back their absence): None if
/// it has no folder of its own; neither, for a package alone.
fn local_files(name: &str) -> Result<Option<wire::ThemeFiles>> {
    let dir = folder().join(name);
    let [css, tokens, package] = [CSS_FILE, TOKENS_FILE, PACKAGE_FILE].map(|file| dir.join(file).is_file());
    if !(css || tokens || package) {
        return Ok(None);
    }
    let read = if css || tokens { files(name)? } else { None }.unwrap_or_default();
    Ok(Some(wire::ThemeFiles { css: Some(read.css.flatten().filter(|_| css)), tokens: Some(read.tokens.flatten().filter(|_| tokens)) }))
}

/// A theme's files as written: {"css": text or null, "tokens": data or null}; None if it isn't here.
fn files(name: &str) -> Result<Option<wire::ThemeFiles>> {
    let where_ = folder().join(name);
    if !where_.is_dir() && !baude_bundled_themes::names().any(|n| n == name) {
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

/// A JSON error in words, for the common ones.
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
    baude_bundled_themes::package(&folder(), name).unwrap_or_else(|| folder().join(name).join(PACKAGE_FILE))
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
        options: None,
    };
    if let Some((manifest, files)) = fs::File::open(&path)
        .ok()
        .and_then(|f| zip::ZipArchive::new(f).ok())
        .and_then(|mut z| {
            let mut s = String::new();
            z.by_name("manifest.json").ok()?.read_to_string(&mut s).ok()?;
            let files: std::collections::BTreeSet<String> = z.file_names().map(str::to_owned).collect();
            Some((serde_json::from_str::<Manifest>(&s).ok()?, files))
        })
    {
        let options = options(&manifest.options, &files);
        out.options = (!options.is_empty()).then_some(options);
        out.version = manifest.version.filter(|v| !v.is_empty());
        let Compat { wire_min, wire_max } = manifest.baude;
        if wire_min.is_some() || wire_max.is_some() {
            out.baude = Some(wire::ThemeCompat { wire_min: wire_min.map(Into::into), wire_max: wire_max.map(Into::into) });
        }
        out.format = manifest.format.map(Into::into);
    }
    Some(out)
}

/// A package's options as its host lists them (ThemeOption.json), checked: each with an id of the pattern, at least
/// one choice (at most 8), each choice's id of the pattern and its css a file the package has; at most 8 options. One
/// that isn't so left out, as a choice that isn't.
fn options(given: &[Value], files: &std::collections::BTreeSet<String>) -> Vec<wire::ThemeOption> {
    fn is_id(id: &str) -> bool {
        let mut chars = id.chars();
        chars.next().is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && id.len() <= 32
            && chars.all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    }
    given
        .iter()
        .filter_map(|v| serde_json::from_value::<wire::ThemeOption>(v.clone()).ok())
        .filter(|o| is_id(&o.id))
        .filter_map(|mut o| {
            o.choices.retain(|c| is_id(&c.id) && c.css.as_deref().is_none_or(|css| files.contains(css)));
            o.choices.truncate(8);
            (!o.choices.is_empty()).then_some(o)
        })
        .take(8)
        .collect()
}

fn works(c: &Compat) -> bool {
    let v = baude_wire::constants::VERSION;
    c.wire_min.unwrap_or(0) <= v && c.wire_max.is_none_or(|max| v <= max)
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
    let mut response = baude_sitefeed::agent("baude-host")
        .get(url)
        .header("Cache-Control", "no-cache")
        .call()
        .map_err(|e| e.to_string())?;
    response
        .body_mut()
        .with_config()
        .limit(PACKAGE_MAX)
        .read_to_vec()
        .map_err(|e| e.to_string())
}

/// Each theme kept here as a package brought up to date from the site's index, at address. The names updated.
fn site_update(address: &str) -> std::result::Result<Vec<String>, String> {
    let index: Index = serde_json::from_slice(&fetch(address)?).map_err(|e| e.to_string())?;
    let mut updated = vec![];
    for name in names() {
        let Some(here) = package(&name) else { continue };
        let here_version = here.version.as_deref().unwrap_or_default();
        let offered: Vec<&Offer> = index
            .themes
            .iter()
            .filter(|t| t.name.as_deref() == Some(name.as_str()) && works(&t.baude) && newer(&t.version(), here_version))
            .collect();
        let Some(mut best) = offered.first().copied() else {
            continue;
        };
        for t in &offered[1..] {
            if newer(&t.version(), &best.version()) {
                best = t;
            }
        }
        let Some(url) = best.url.as_deref() else {
            continue;
        };
        let url = match url::Url::parse(address).and_then(|b| b.join(url)) {
            Ok(u) => u.to_string(),
            Err(_) => continue,
        };
        let data = fetch(&url)?;
        let sha = hex::encode(ring::digest::digest(&ring::digest::SHA256, &data));
        if best.size != Some(data.len() as u64) || best.sha256.as_deref() != Some(&sha) {
            continue;
        }
        fs::create_dir_all(folder().join(&name)).map_err(|e| os_text(&e, None))?;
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
        if let Err(e) = site_update(SITE_INDEX) {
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

fn read_manifest(path: &Path) -> Result<Manifest> {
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
    let parsed: Value = serde_json::from_str(&text).map_err(|e| json_error(&e))?;
    let manifest: Manifest = match parsed {
        Value::Object(_) => serde_json::from_value(parsed).unwrap_or_default(),
        _ => return Err("manifest.json is an object.".into()),
    };
    check_name(manifest.name.as_deref().unwrap_or_default())?;
    Ok(manifest)
}

/// A .baudetheme put here, as the theme its manifest names: its name.
pub(crate) fn install_package(path: &Path) -> Result<String> {
    let manifest = read_manifest(path)?;
    let name = manifest.name.unwrap_or_default();
    let file = fs::File::open(path).map_err(|e| os_text(&e, Some(path)))?;
    if let Ok(mut zip) = zip::ZipArchive::new(file)
        && let Ok(mut tokens) = zip.by_name("tokens.json")
    {
        let mut text = String::new();
        tokens
            .read_to_string(&mut text)
            .map_err(|e| e.to_string())?;
        let doc: BTreeMap<String, Value> = match serde_json::from_str::<Value>(&text).map_err(|e| json_error(&e))? {
            Value::Object(m) => m.into_iter().collect(),
            _ => return Err(NOT_RESOLVER.into()),
        };
        colours(Some(&resolver_of(&doc)?))?;
    }
    let bytes = fs::read(path).map_err(|e| os_text(&e, Some(path)))?;
    let target = folder().join(&name).join(PACKAGE_FILE);
    write_strict(&target, &bytes, None).map_err(|e| os_text(&e, Some(&target)))?;
    Ok(name)
}

/// What a tokens.json that isn't a resolver document is told.
const NOT_RESOLVER: &str = "tokens.json is a resolver document: {\"sets\": ..., \"modifiers\": {\"theme\": {\"contexts\": {\"light\": [...], \"dark\": [...]}}}}.";

// ---- tokens: schema/tokens' resolver

/// A design token tree's node (DTCG): a token (it has a $value), or a group of them.
#[derive(Clone, Debug)]
enum Node {
    Token(Token),
    Group(Group),
}

/// A token: its value, its type, and what GTK's extension says of it (alpha() of another).
#[derive(Clone, Debug)]
struct Token {
    value: TokenValue,
    kind: Option<String>,
    gtk: Option<String>,
}

/// A group: its tokens and groups by name, and the type and extension its tokens take from it.
#[derive(Clone, Debug, Default)]
struct Group {
    kind: Option<String>,
    gtk: Option<String>,
    children: BTreeMap<String, Node>,
}

/// A token's $value as the tokens read it: an alias ({path}) or other text, a colour, or something else.
#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum TokenValue {
    Text(String),
    Colour(ColourGiven),
    Not(serde::de::IgnoredAny),
}

/// A colour as a token gives it: {colorSpace, components, alpha} or {hex} (each read as given, said if it's wrong).
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
struct ColourGiven {
    #[serde(rename = "colorSpace")]
    color_space: Option<Scalar>,
    components: Option<Components>,
    alpha: Option<Scalar>,
    hex: Option<Scalar>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
enum Components {
    List(Vec<Scalar>),
    Not(serde::de::IgnoredAny),
}

/// $extensions: what of them the tokens read (GTK's, for alpha() of another colour).
#[derive(Default, Deserialize)]
struct Extensions {
    #[serde(default, rename = "dev.baude.gtk", deserialize_with = "crate::given::string")]
    gtk: Option<String>,
}

/// A group's member as written: a node (an object), or something that isn't one (left out).
#[derive(Deserialize)]
#[serde(untagged)]
enum Member {
    Node(Node),
    Not(serde::de::IgnoredAny),
}

impl<'de> Deserialize<'de> for Node {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visit;
        impl<'de> serde::de::Visitor<'de> for Visit {
            type Value = Node;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a token or a group")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<Node, A::Error> {
                let (mut value, mut group) = (None, Group::default());
                while let Some(key) = map.next_key::<String>()? {
                    match key.as_str() {
                        "$value" => value = Some(map.next_value::<TokenValue>()?),
                        "$type" => {
                            group.kind = match map.next_value::<Scalar>()? {
                                Scalar::Text(t) => Some(t),
                                _ => None,
                            }
                        }
                        "$extensions" => group.gtk = map.next_value::<crate::given::Lenient<Extensions>>()?.0.gtk,
                        k if k.starts_with('$') => {
                            map.next_value::<serde::de::IgnoredAny>()?;
                        }
                        _ => {
                            if let Member::Node(n) = map.next_value::<Member>()? {
                                group.children.insert(key, n);
                            }
                        }
                    }
                }
                Ok(match value {
                    Some(value) => Node::Token(Token { value, kind: group.kind, gtk: group.gtk }),
                    None => Node::Group(group),
                })
            }
        }
        d.deserialize_map(Visit)
    }
}

/// A resolver document (DTCG): its sets and modifiers, in the order they're written, and the order they're merged in.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Resolver {
    #[serde(rename = "resolutionOrder")]
    resolution_order: Option<Order>,
    #[serde(deserialize_with = "crate::given::lenient")]
    sets: Option<Ordered<PartGiven>>,
    #[serde(deserialize_with = "crate::given::lenient")]
    modifiers: Option<Ordered<PartGiven>>,
}

/// A set or modifier as written: one, or something that isn't one.
#[derive(Deserialize)]
#[serde(untagged)]
enum PartGiven {
    Part(Part),
    Not(serde::de::IgnoredAny),
}

impl Ordered<PartGiven> {
    fn part(&self, key: &str) -> Option<&Part> {
        match self.get(key)? {
            PartGiven::Part(p) => Some(p),
            PartGiven::Not(_) => None,
        }
    }
}

/// resolutionOrder as written: a list of steps, one step, or something falsy (the sets then the modifiers).
#[derive(Deserialize)]
#[serde(untagged)]
enum Order {
    Many(Vec<Step>),
    One(Step),
    Not(Scalar),
}

#[derive(Clone, Default, Deserialize)]
#[serde(default)]
struct Step {
    #[serde(rename = "$ref", deserialize_with = "crate::given::string")]
    to: Option<String>,
}

/// A set (its sources) or a modifier (its contexts' sources).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Part {
    #[serde(deserialize_with = "sources_given")]
    sources: Vec<Source>,
    #[serde(deserialize_with = "crate::given::lenient")]
    contexts: Option<Ordered<Sources>>,
}

#[derive(Default)]
struct Sources(Vec<Source>);

impl<'de> Deserialize<'de> for Sources {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        sources_given(d).map(Sources)
    }
}

/// A source as written: a reference to another document, a tree of tokens, or something that isn't either.
#[derive(Deserialize)]
#[serde(untagged)]
enum Source {
    Ref(Step),
    Tree(Node),
    Not,
}

/// Sources as written (anything but a list: none).
fn sources_given<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<Source>, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Listed {
        List(Vec<SourceSaid>),
        Not(serde::de::IgnoredAny),
    }
    /// An object with a $ref is a reference; any other object, tokens.
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum SourceSaid {
        Ref(RefOnly),
        Tree(Node),
        Not(serde::de::IgnoredAny),
    }
    #[derive(Deserialize)]
    struct RefOnly {
        #[serde(rename = "$ref")]
        to: Scalar,
    }
    Ok(match Listed::deserialize(d)? {
        Listed::List(items) => items
            .into_iter()
            .map(|s| match s {
                SourceSaid::Ref(r) => Source::Ref(Step {
                    to: match r.to {
                        Scalar::Text(t) => Some(t),
                        _ => None,
                    },
                }),
                SourceSaid::Tree(Node::Group(g)) => Source::Tree(Node::Group(g)),
                SourceSaid::Tree(t) => Source::Tree(t),
                SourceSaid::Not(_) => Source::Not,
            })
            .collect(),
        Listed::Not(_) => Vec::new(),
    })
}

/// An object's members in the order they're written.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Ordered(Vec::new())
    }
}

impl<T> Ordered<T> {
    fn get(&self, key: &str) -> Option<&T> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Visit<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for Visit<T> {
            type Value = Ordered<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(self, mut map: A) -> std::result::Result<Ordered<T>, A::Error> {
                let mut out = Vec::new();
                while let Some((k, v)) = map.next_entry::<String, T>()? {
                    out.push((k, v));
                }
                Ok(Ordered(out))
            }
        }
        d.deserialize_map(Visit(std::marker::PhantomData))
    }
}

/// One of schema/tokens' documents (a tree of tokens), by its file's name; none for one that isn't there.
fn document(name: &str) -> Group {
    baude_wire::tokens::DOCUMENTS
        .iter()
        .find(|(file, _)| *file == name)
        .and_then(|(_, text)| serde_json::from_str::<Node>(text).ok())
        .map_or_else(Group::default, |n| match n {
            Node::Group(g) => g,
            Node::Token(_) => Group::default(),
        })
}

/// from merged into into: a group into a group, anything else in place of what was there.
fn merge(into: &mut Group, from: &Group) {
    if from.kind.is_some() {
        into.kind = from.kind.clone();
    }
    if from.gtk.is_some() {
        into.gtk = from.gtk.clone();
    }
    for (key, v) in &from.children {
        match (into.children.get_mut(key), v) {
            (Some(Node::Group(a)), Node::Group(b)) => merge(a, b),
            _ => {
                into.children.insert(key.clone(), v.clone());
            }
        }
    }
}

/// A source merged into a tree: a group's tokens, or a token in place of the tree.
fn merge_node(into: &mut Group, from: &Node) {
    match from {
        Node::Group(g) => merge(into, g),
        Node::Token(_) => {}
    }
}

/// Baude's own tree of tokens for theme (light or dark), as schema/tokens' resolver merges it.
fn tree(theme: &str) -> Group {
    let doc: Resolver = baude_wire::tokens::DOCUMENTS
        .iter()
        .find(|(file, _)| *file == "baude.resolver.json")
        .and_then(|(_, text)| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let mut merged = Group::default();
    let steps = match &doc.resolution_order {
        Some(Order::Many(steps)) => steps.clone(),
        Some(Order::One(step)) => vec![step.clone()],
        _ => Vec::new(),
    };
    for step in steps {
        let r = step.to.unwrap_or_default();
        let parts: Vec<&str> = r.split('/').collect();
        let (kind, name) = (parts.get(1).copied().unwrap_or_default(), parts.get(2).copied().unwrap_or_default());
        let group = if kind == "modifiers" { &doc.modifiers } else { &doc.sets };
        let Some(part) = group.as_ref().and_then(|g| g.part(name)) else {
            continue;
        };
        let sources: &[Source] = if kind == "modifiers" {
            part.contexts.as_ref().and_then(|c| c.get(theme)).map_or(&[], |s| s.0.as_slice())
        } else {
            &part.sources
        };
        for source in sources {
            match source {
                Source::Ref(Step { to: Some(file) }) => merge(&mut merged, &document(file)),
                Source::Tree(node) => merge_node(&mut merged, node),
                _ => {}
            }
        }
    }
    merged
}

fn alias(value: &TokenValue) -> Option<&str> {
    match value {
        TokenValue::Text(v) if v.len() >= 2 && v.starts_with('{') && v.ends_with('}') => Some(&v[1..v.len() - 1]),
        _ => None,
    }
}

/// Every token under a tree by its dotted path, with the type and GTK extension it takes from its groups.
type Flat = BTreeMap<String, Token>;

fn flat(node: &Group) -> Flat {
    let mut into = Flat::new();
    flat_into(node, &mut vec![], None, None, &mut into);
    into
}

fn flat_into(group: &Group, path: &mut Vec<String>, kind: Option<&str>, gtk: Option<&str>, into: &mut Flat) {
    let kind = group.kind.as_deref().or(kind);
    let gtk = group.gtk.as_deref().or(gtk);
    for (k, v) in &group.children {
        path.push(k.clone());
        match v {
            Node::Token(t) => {
                into.insert(
                    path.join("."),
                    Token {
                        value: t.value.clone(),
                        kind: t.kind.clone().or(kind.map(str::to_owned)),
                        gtk: t.gtk.clone().or(gtk.map(str::to_owned)),
                    },
                );
            }
            Node::Group(g) => flat_into(g, path, kind, gtk, into),
        }
        path.pop();
    }
}

/// A theme's tokens.json, its sources for context (light or dark) in the order they're merged, or what's wrong.
fn sources(doc: &Resolver, context: &str) -> Result<Vec<Node>> {
    let keys = |o: &Option<Ordered<PartGiven>>| -> Vec<String> {
        o.iter().flat_map(|o| o.0.iter().map(|(k, _)| k.clone())).collect()
    };
    let order: Vec<Step> = match &doc.resolution_order {
        Some(Order::Many(o)) if !o.is_empty() => o.clone(),
        Some(Order::One(o)) => vec![o.clone()],
        Some(Order::Not(n)) if n.truthy() => vec![Step::default()],
        _ => keys(&doc.sets)
            .into_iter()
            .map(|s| Step { to: Some(format!("#/sets/{s}")) })
            .chain(keys(&doc.modifiers).into_iter().map(|m| Step { to: Some(format!("#/modifiers/{m}")) }))
            .collect(),
    };
    let mut out = vec![];
    for step in order {
        let r = step.to.unwrap_or_default();
        let parts: Vec<&str> = r.split('/').collect();
        if parts.len() != 3 || parts[0] != "#" || !["sets", "modifiers"].contains(&parts[1]) {
            return Err(format!(
                "tokens.json: {r:?} isn't a set or a modifier of its own (#/sets/<name>)."
            ));
        }
        let group = if parts[1] == "modifiers" { &doc.modifiers } else { &doc.sets };
        let part = group
            .as_ref()
            .and_then(|g| g.part(parts[2]))
            .ok_or_else(|| format!("tokens.json: there's no {r}."))?;
        let list: &[Source] = if parts[1] == "modifiers" {
            let contexts = part.contexts.as_ref();
            if contexts.is_some_and(|c| c.0.iter().any(|(k, _)| !CONTEXTS.contains(&k.as_str()))) {
                return Err("tokens.json: a modifier's contexts are light and dark.".into());
            }
            contexts.and_then(|c| c.get(context)).map_or(&[], |s| s.0.as_slice())
        } else {
            &part.sources
        };
        for source in list {
            match source {
                Source::Tree(node) => out.push(node.clone()),
                _ => {
                    return Err(
                        "tokens.json: its sources are written in it (no $ref to other files).".into(),
                    );
                }
            }
        }
    }
    Ok(out)
}

fn rgba(value: &TokenValue, where_: &str) -> Result<[f64; 4]> {
    let TokenValue::Colour(obj) = value else {
        return Err(format!(
            "{where_}: a colour is {{\"colorSpace\": \"srgb\", \"components\": [r, g, b], \"alpha\"?: a}} or {{\"hex\": \"#rrggbb\"}}, or an alias ({{libadwaita.view_bg_color}})."
        ));
    };
    let number = |s: &Scalar| match s {
        Scalar::Int(n) => Some(*n as f64),
        Scalar::Float(f) => Some(*f),
        _ => None,
    };
    let rgb: [f64; 3] = if let Some(c) = &obj.components {
        if obj.color_space.as_ref().is_some_and(|c| *c != Scalar::Text("srgb".into())) {
            return Err(format!("{where_}: a theme's colours are sRGB."));
        }
        let given: &[Scalar] = match c {
            Components::List(l) => l,
            Components::Not(_) => &[],
        };
        let nums: Vec<f64> = given.iter().filter_map(number).filter(|x| (0.0..=1.0).contains(x)).collect();
        if given.len() != 3 || nums.len() != 3 {
            return Err(format!(
                "{where_}: components are three numbers from 0 to 1."
            ));
        }
        [nums[0], nums[1], nums[2]]
    } else if let Some(Scalar::Text(h)) = obj.hex.as_ref().filter(|h| matches!(h, Scalar::Text(h) if HEX.is_match(h))) {
        let c = |i: usize| u8::from_str_radix(&h[i..i + 2], 16).unwrap() as f64 / 255.0;
        [c(1), c(3), c(5)]
    } else {
        return Err(format!(
            "{where_}: a colour needs its components or its hex."
        ));
    };
    let a = match &obj.alpha {
        None => 1.0,
        Some(a) => match number(a) {
            Some(a) if (0.0..=1.0).contains(&a) => a,
            _ => return Err(format!("{where_}: alpha is from 0 to 1.")),
        },
    };
    Ok([rgb[0], rgb[1], rgb[2], a])
}

fn kind_name(kind: Option<&str>) -> String {
    kind.unwrap_or("None").to_owned()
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
    let (value, kind) = (&entry.value, entry.kind.as_deref());
    if kind != Some("color") {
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
        let gtk = flat[path].gtk.as_deref().unwrap_or_default();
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
pub(crate) fn colours(doc: Option<&Resolver>) -> Result<(BTreeMap<String, String>, BTreeMap<String, String>)> {
    let mut light = BTreeMap::new();
    let mut dark = BTreeMap::new();
    for context in CONTEXTS {
        let base = &TREES[context];
        let own = flat(base);
        let mut merged = base.clone();
        let mut set = BTreeSet::new();
        if let Some(doc) = doc {
            for source in sources(doc, context)? {
                let source_flat = match &source {
                    Node::Group(g) => flat(g),
                    Node::Token(_) => Flat::new(),
                };
                for path in source_flat.keys() {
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
                merge_node(&mut merged, &source);
            }
        }
        let flat_merged = flat(&merged);
        let target = if context == "light" { &mut light } else { &mut dark };
        for (path, entry) in &flat_merged {
            if GROUPS.contains(&path.split('.').next().unwrap_or_default()) && entry.kind.as_deref() == Some("color") {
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
        let resolver = f.tokens.flatten().as_ref().map(resolver_of).transpose()?;
        let (light, dark) = colours(resolver.as_ref())?;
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
/// (DTCG tokens: any JSON in the schema)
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
    // (a package's needs none: those over it taken away)
    if css.is_none() && tokens.is_none() && !folder().join(name).join(PACKAGE_FILE).is_file() {
        return Err("A theme has CSS, tokens or both.".into());
    }
    // (the tokens as given and kept: a theme's tokens.json, the schema's object of any JSON, read here as a resolver)
    let tokens_val = tokens.map(|t| Value::Object(t.iter().map(|(k, v)| (k.clone(), v.clone())).collect()));
    if let (Some(tokens), Some(tokens_val)) = (tokens, &tokens_val) {
        colours(Some(&resolver_of(tokens)?))?;
        if atomic::dumps(tokens_val, None).len() > SIZE_MAX {
            return Err(format!(
                "A theme's tokens are at most {} KB.",
                SIZE_MAX / 1024
            ));
        }
    }
    let before = local_files(name)?;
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
    let before = local_files(name)?;
    if before.is_some() {
        let path = folder().join(name);
        fs::remove_dir_all(&path).map_err(|e| os_text(&e, Some(&path)))?;
    }
    Ok(before)
}

/// An op of these answered on tx from a blocking task, off the host's lock: they read and write files, and none reads
/// the host's state. One at a time, in the order they were asked (called under the host's lock): a listing never
/// reads a theme half saved, and one asked for after a save has it.
pub(crate) fn answer(tx: crate::server::Sender, request: Request) {
    static ASKED: InTurn = InTurn::new();
    let work = move || {
        crate::server::send_on(&tx, handle(&request));
    };
    if ASKED.add(Box::new(work)) {
        tokio::task::spawn_blocking(|| ASKED.work());
    }
}

type Work = Box<dyn FnOnce() + Send>;

/// Work done one at a time, in the order it was added, on one thread however much waits.
struct InTurn(Mutex<Turns>);

struct Turns {
    waiting: VecDeque<Work>,
    /// Whether a thread's at it (work), or about to be.
    working: bool,
}

impl InTurn {
    const fn new() -> Self {
        Self(Mutex::new(Turns { waiting: VecDeque::new(), working: false }))
    }

    /// Whether whoever added it is to have a thread do the work: none's at it.
    #[must_use]
    fn add(&self, work: Work) -> bool {
        let mut turns = self.0.lock().unwrap();
        turns.waiting.push_back(work);
        !std::mem::replace(&mut turns.working, true)
    }

    /// All that waits done, and what's added meanwhile. One that panics stops none after it.
    fn work(&self) {
        while let Some(work) = self.next() {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(work));
        }
    }

    fn next(&self) -> Option<Work> {
        let mut turns = self.0.lock().unwrap();
        let next = turns.waiting.pop_front();
        turns.working = next.is_some();
        next
    }
}

/// The ops: themes, theme_file, theme_save, theme_remove.
fn handle(request: &Request) -> baude_wire::Outgoing {
    let req = Some(request.req().cloned());
    let fail = |e: String| crate::server::failed(req.clone(), e).into();
    match request {
        Request::Themes(_) => wire::ThemesReply { req, themes: Some(listing()), ..Default::default() }.into(),
        Request::ThemeFile(f) => match check_name(&f.name).and_then(|n| {
            package_part(n, f.offset.as_ref().and_then(|x| x.as_i64()), f.length.as_ref().and_then(|x| x.as_i64()))
        }) {
            Ok(part) => wire::ThemeFileReply { req, ..part }.into(),
            Err(e) => fail(e),
        },
        Request::ThemeRemove(r) => match check_name(&r.name).and_then(remove) {
            Ok(before) => wire::ThemeRemoved { req, before: Some(before), ..Default::default() }.into(),
            Err(e) => fail(e),
        },
        Request::ThemeSave(s) => {
            let css = s.css.as_ref().and_then(|o| o.as_deref());
            let tokens = s.tokens.as_ref().and_then(|o| o.as_ref());
            match save(&s.name, css, tokens) {
                Ok(before) => wire::ThemeSaved {
                    req,
                    theme: Some(theme(&s.name)),
                    before: Some(before),
                    ..Default::default()
                }
                .into(),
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
    fn work_is_done_in_the_order_it_was_added_on_one_thread_at_a_time() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
        static TURNS: InTurn = InTurn::new();
        static BUSY: AtomicBool = AtomicBool::new(false);
        static THREADS: AtomicUsize = AtomicUsize::new(0);
        let done = std::sync::Arc::new(Mutex::new(Vec::new()));
        std::thread::scope(|scope| {
            for n in 0..40 {
                let done = done.clone();
                let started = TURNS.add(Box::new(move || {
                    assert!(!BUSY.swap(true, SeqCst), "one while another's done");
                    if n == 0 {
                        // (the rest are added while it's at this one)
                        std::thread::sleep(std::time::Duration::from_millis(100));
                    }
                    done.lock().unwrap().push(n);
                    BUSY.store(false, SeqCst);
                    assert_ne!(n, 5, "one that fails stops none after it");
                }));
                if started {
                    THREADS.fetch_add(1, SeqCst);
                    scope.spawn(|| TURNS.work());
                }
            }
        });
        assert_eq!(*done.lock().unwrap(), (0..40).collect::<Vec<_>>());
        assert_eq!(THREADS.load(SeqCst), 1);
        // (and once all's done, the next has a thread again)
        assert!(TURNS.add(Box::new(|| ())));
    }

    #[test]
    fn bundled_themes_over_wire() {
        // Isolate XDG without modifying the environment of concurrent tests.
        if std::env::var_os("BAUDE_THEME_TEST_CHILD").is_none() {
            let home = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("bundled_themes_over_wire")
                .env("XDG_DATA_HOME", home.path())
                .env("BAUDE_THEME_TEST_CHILD", home.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }
        assert_eq!(folder(), PathBuf::from(std::env::var_os("BAUDE_THEME_TEST_CHILD").unwrap()).join("baude/themes"));
        assert!(!folder().exists());
        assert_eq!(names(), ["Claude", "IceWM", "XP"]);
        for name in names() {
            let entry = theme(&name);
            assert_eq!(entry.error, None);
            assert!(!entry.light.unwrap().is_empty());
            let info = entry.package.unwrap();
            let part = package_part(&name, Some(0), Some(4)).unwrap();
            assert_eq!(part.sha256, Some(info.sha256));
            assert_eq!(part.size, Some(info.size));
            assert_eq!(STANDARD.decode(part.data.unwrap()).unwrap(), b"PK\x03\x04");
            assert!(remove(&name).unwrap().is_none());
            assert!(save(&name, Some("/* mine */"), None).unwrap().is_none());
            assert!(theme(&name).package.is_none());
            assert_eq!(names().len(), 3);
            remove(&name).unwrap();
            assert!(theme(&name).package.is_some());
            let lower = name.to_ascii_lowercase();
            save(&lower, Some("/* mine */"), None).unwrap();
            assert_eq!(names().len(), 3);
            assert!(names().contains(&lower));
            remove(&lower).unwrap();
        }
    }

    /// A site of one theme at three versions, and what a host with the first takes from it.
    #[test]
    fn a_newer_package_that_works_is_taken_from_the_site() {
        use std::io::{BufRead, Write};
        if std::env::var_os("BAUDE_THEME_TEST_CHILD").is_none() {
            let home = tempfile::tempdir().unwrap();
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .arg("a_newer_package_that_works_is_taken_from_the_site")
                .env("XDG_DATA_HOME", home.path())
                .env("BAUDE_THEME_TEST_CHILD", home.path())
                .status().unwrap();
            assert!(status.success());
            return;
        }
        let made = |version: &str, wire_min: i64| {
            let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            zip.start_file("manifest.json", zip::write::SimpleFileOptions::default()).unwrap();
            let manifest = serde_json::json!({"name": "Paper", "version": version, "format": 1, "baude": {"wire_min": wire_min}});
            zip.write_all(manifest.to_string().as_bytes()).unwrap();
            zip.finish().unwrap().into_inner()
        };
        let next = baude_wire::constants::VERSION + 1;
        // (3 works here, 9 is made for a newer Baude, and 4 isn't the file the index says)
        let packages = [("3", 1, made("3", 1)), ("9", next, made("9", next)), ("4", 1, made("4", 1))];
        let offers: Vec<Value> = packages.iter().map(|(version, wire_min, data)| {
            let sha = if *version == "4" { "0".repeat(64) } else { hex::encode(ring::digest::digest(&ring::digest::SHA256, data)) };
            serde_json::json!({"name": "Paper", "version": version, "baude": {"wire_min": wire_min}, "url": format!("themes/{version}"),
                "size": data.len(), "sha256": sha})
        }).collect();
        let site = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = |list: &str| format!("http://{}/{list}.json", site.local_addr().unwrap());
        let (whole, damaged) = (address("whole"), address("damaged"));
        std::thread::spawn(move || {
            for stream in site.incoming() {
                let mut stream = stream.unwrap();
                let mut lines = std::io::BufReader::new(stream.try_clone().unwrap()).lines();
                let asked = lines.next().unwrap().unwrap();
                while !lines.next().unwrap().unwrap().is_empty() {}
                let path = asked.split(' ').nth(1).unwrap();
                let body = match path {
                    "/whole.json" => serde_json::json!({"themes": offers[..2]}).to_string().into_bytes(),
                    "/damaged.json" => serde_json::json!({"themes": offers}).to_string().into_bytes(),
                    _ => packages.iter().find(|p| path.ends_with(p.0)).unwrap().2.clone(),
                };
                write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", body.len()).unwrap();
                stream.write_all(&body).unwrap();
            }
        });
        let first = folder().parent().unwrap().join("first");
        fs::create_dir_all(folder().join("Paper")).unwrap();
        fs::write(&first, made("2", 1)).unwrap();
        install_package(&first).unwrap();
        let version = || package("Paper").unwrap().version;
        assert_eq!(version().as_deref(), Some("2"));
        // (its CSS replaced, and that undone: the package alone again, with no files over it)
        let before = save("Paper", Some("/* mine */"), None).unwrap().unwrap();
        assert_eq!((before.css.clone().flatten(), before.tokens.clone().flatten()), (None, None));
        assert_eq!(local_files("Paper").unwrap().unwrap().css.flatten().as_deref(), Some("/* mine */"));
        save("Paper", None, None).unwrap();
        assert!(!folder().join("Paper").join(CSS_FILE).exists() && version().is_some());
        assert!(save("Other", None, None).is_err());
        assert_eq!(site_update(&whole).unwrap(), ["Paper"]);
        assert_eq!(version().as_deref(), Some("3"));
        // (nothing more on a second look; and one that came damaged isn't kept)
        assert!(site_update(&whole).unwrap().is_empty());
        assert!(site_update(&damaged).unwrap().is_empty());
        assert_eq!(version().as_deref(), Some("3"));
    }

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

#[cfg(test)]
mod option_tests {
    use super::*;

    #[test]
    fn options_listed_checked() {
        let files: std::collections::BTreeSet<String> = ["options/sidebar-pane.css".to_owned()].into();
        let given: Vec<Value> = serde_json::from_str(r#"[
            {"id": "sidebar", "title": "Sidebar", "default": "pane", "choices": [
                {"id": "pane", "title": "Task pane", "css": "options/sidebar-pane.css"},
                {"id": "tree", "title": "Folder list", "css": "options/missing.css"},
                {"id": "Bad Id", "css": "options/sidebar-pane.css"},
                {"id": "plain"}]},
            {"id": "BAD", "choices": [{"id": "a"}]},
            {"id": "empty", "choices": [{"id": "x", "css": "nowhere.css"}]},
            "not an option"
        ]"#).unwrap();
        let listed = options(&given, &files);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "sidebar");
        let ids: Vec<&str> = listed[0].choices.iter().map(|c| c.id.as_str()).collect();
        assert_eq!(ids, ["pane", "plain"]);
    }
}
