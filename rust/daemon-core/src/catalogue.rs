//! The catalogue op: what @ lists for a session's folder (Signal's
//! glossary of the names it looked up, the repository's files and branches, the Kubernetes objects its manifests and
//! charts define, the kubeconfig's contexts and the clusters their tools made, the workloads running in local
//! clusters, the tables of the databases running here, and its GitHub pull requests and issues). Made on a thread of
//! its own when asked, kept CATALOGUE_TTL, and only ever read: git, kubectl, docker and gh are run, nothing's written.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::{
    given::{Kind, Scalar},
    hostdb,
    lookupgit::{self, DbPlace, Item, ItemEntry, git},
    lookupkube::{self as kube, Chart, Release},
    patterns::re,
    wording::{say, say_with},
};

const CATALOGUE_TTL: f64 = 120.0;
/// (under a client's own 30 s, so its answer's in before it's given up on)
const CATALOGUE_WAIT_S: f64 = 25.0;
const CATALOGUE_LIMIT: usize = 20_000;
const NON_GIT_FILE_LIMIT: usize = 10_000;
const BLOB_LIMIT: usize = 4 * 1024 * 1024;
const NON_GIT_GREP_BYTES: usize = 512_000;
const CATALOGUE_KINDS: &[&str] = &["k8s", "symbol", "branch", "file"];
const SKIP_DIRS: &[&str] = &[
    "node_modules",
    "__pycache__",
    "target",
    "build",
    "dist",
    "venv",
    "vendor",
    "Pods",
];
const HOME_SKIP_DIRS: &[&str] = &[
    "Library",
    "Applications",
    "Movies",
    "Music",
    "Pictures",
    "Public",
    "Trash",
];
const BINARY_EXTS: &[&str] = &[
    ".png", ".jpg", ".jpeg", ".gif", ".webp", ".ico", ".icns", ".pdf", ".zip", ".gz", ".tar",
    ".bz2", ".xz", ".7z", ".dmg", ".pkg", ".sqlite", ".db", ".mp4", ".mov", ".webm", ".mp3",
    ".wav", ".flac", ".o", ".a", ".so", ".dylib", ".dll", ".exe", ".pyc", ".pyo", ".class", ".jar",
    ".apk", ".woff", ".woff2", ".ttf", ".otf", ".rlib", ".rmeta", ".wasm", ".bin",
];
const SCOPE_MARKERS: &[&str] = &[
    "pyproject.toml",
    "setup.py",
    "setup.cfg",
    "package.json",
    "tsconfig.json",
];

fn join(root: &str, rel: &str) -> String {
    if rel.starts_with('/') {
        return rel.to_owned();
    }
    if root.is_empty() {
        return rel.to_owned();
    }
    if root.ends_with('/') {
        format!("{root}{rel}")
    } else {
        format!("{root}/{rel}")
    }
}

fn dirname(p: &str) -> &str {
    p.rfind('/').map_or("", |i| &p[..i])
}

fn basename(p: &str) -> &str {
    p.rfind('/').map_or(p, |i| &p[i + 1..])
}

/// os.path.normpath of a relative or absolute path.
fn normpath(p: &str) -> String {
    let absolute = p.starts_with('/');
    let mut parts: Vec<&str> = Vec::new();
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." if parts.last().is_some_and(|l| *l != "..") => {
                parts.pop();
            }
            ".." if absolute => {}
            _ => parts.push(part),
        }
    }
    let joined = parts.join("/");
    match (absolute, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

/// Whether a name matches a shell pattern (*, ?, [seq], [!seq]), case-sensitive.
fn fnmatch(name: &str, pattern: &str) -> bool {
    // (* and ? match / too, and a leading dot, as fnmatch's do; a pattern glob can't read is taken as itself)
    let options = glob::MatchOptions {
        case_sensitive: true,
        require_literal_separator: false,
        require_literal_leading_dot: false,
    };
    glob::Pattern::new(pattern).map_or(name == pattern, |p| p.matches_with(name, options))
}

// ---- where a folder's names are kept

#[derive(Clone)]
struct Place {
    store: PathBuf,
    checkout: String,
    scope: String,
}

fn signal_place(folder: &str) -> Place {
    static PLACES: OnceLock<Mutex<HashMap<String, Place>>> = OnceLock::new();
    let places = PLACES.get_or_init(Default::default);
    if let Some(p) = places.lock().unwrap().get(folder) {
        return p.clone();
    }
    let f = Path::new(folder);
    let top = git(Some(f), &["rev-parse", "--show-toplevel"], 20)
        .map(|t| t.trim().to_owned())
        .unwrap_or_default();
    let place = if top.is_empty() {
        Place {
            store: f.join(".baude"),
            checkout: String::new(),
            scope: String::new(),
        }
    } else {
        let top = crate::state::real(Path::new(&top)).display().to_string();
        let common = git(Some(f), &["rev-parse", "--git-common-dir"], 20)
            .map(|c| c.trim().to_owned())
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| ".git".into());
        let common = crate::state::real(&f.join(common)).display().to_string();
        let main = if basename(&common) == ".git" {
            dirname(&common).to_owned()
        } else {
            top.clone()
        };
        let (mut scope, mut d) = (String::new(), folder.to_owned());
        while d.starts_with(&format!("{top}/")) {
            if SCOPE_MARKERS.iter().any(|m| Path::new(&d).join(m).exists()) {
                scope = d[top.len() + 1..].to_owned();
                break;
            }
            d = dirname(&d).to_owned();
        }
        Place {
            store: Path::new(&main).join(".baude"),
            checkout: if main == top { String::new() } else { top },
            scope,
        }
    };
    places
        .lock()
        .unwrap()
        .insert(folder.to_owned(), place.clone());
    place
}

// ---- a name Signal looked up

const REF_KIND_KEYS: &[(&str, &str)] = &[
    ("file", "lookup.file"),
    ("commit", "lookup.commit"),
    ("branch", "lookup.branch"),
    ("pr", "lookup.pull_request"),
    ("env", "lookup.env_var"),
    ("constant", "lookup.constant"),
    ("symbol", "lookup.code_symbol"),
    ("config", "lookup.config_key"),
    ("service", "lookup.service"),
    ("k8s", "lookup.kubernetes_object"),
    ("package", "lookup.package"),
    ("cli", "common.command"),
    ("external", "lookup.external_tool"),
    ("tool", "lookup.tool"),
    ("subagent", "lookup.subagent_type"),
    ("skill", "lookup.skill"),
    ("route", "lookup.http_route"),
];

fn ref_kind(kind: &str) -> Option<String> {
    REF_KIND_KEYS
        .iter()
        .find(|(k, _)| *k == kind)
        .map(|(_, key)| say(key, &[]))
}

/// An ISO time as local '17 Oct 2026, 14:03'.
fn ref_date(iso: &Scalar) -> String {
    let Some(iso) = Some(text(iso)).filter(|s| !s.is_empty()) else {
        return String::new();
    };
    let text = iso.replace('Z', "+00:00");
    let parsed = text
        .parse::<jiff::Timestamp>()
        .map(|t| t.to_zoned(jiff::tz::TimeZone::system()))
        .or_else(|_| {
            text.parse::<jiff::civil::DateTime>()
                .and_then(|d| d.to_zoned(jiff::tz::TimeZone::system()))
        });
    match parsed {
        Ok(z) => format!("{} {}", z.day(), z.strftime("%b %Y, %H:%M")),
        Err(_) => iso.to_owned(),
    }
}

struct Ref {
    surface: String,
    kind: String,
    status: String,
    canonical: String,
    reason: String,
    data: RefData,
    locations: Vec<Location>,
}

/// What a glossary's lookup found of a name (its entity's data: each field any JSON the lookup wrote), as far as
/// it's shown here.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct RefData {
    plain: Scalar,
    pick: Scalar,
    date: Scalar,
    added: Scalar,
    removed: Scalar,
    subject: Scalar,
    state: Scalar,
    title: Scalar,
    number: Scalar,
    #[serde(deserialize_with = "crate::given::each")]
    input: Vec<Scalar>,
    tool: Scalar,
    description: Scalar,
    note: Scalar,
    issue: Scalar,
    /// A running database's (truthy), and its engine.
    #[serde(deserialize_with = "live_db")]
    db: Option<LiveDb>,
}

struct LiveDb {
    engine: Option<String>,
}

fn live_db<'de, D: Deserializer<'de>>(d: D) -> Result<Option<LiveDb>, D::Error> {
    let said = Value::deserialize(d)?;
    Ok(crate::state::truthy(&said).then(|| LiveDb { engine: said["engine"].as_str().map(str::to_owned) }))
}

/// A glossary's location of a name (its columns, each any value SQLite keeps), as far as it's shown here.
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct Location {
    #[serde(deserialize_with = "crate::given::string")]
    role: Option<String>,
    #[serde(deserialize_with = "crate::given::string")]
    path: Option<String>,
    line: Scalar,
    note: Scalar,
    rev: Scalar,
}

/// A value's text, if it's one ("" else).
fn text(v: &Scalar) -> &str {
    match v {
        Scalar::Text(t) => t,
        _ => "",
    }
}

/// A value as JSON says it, a text as it is.
fn said(v: &Scalar) -> String {
    match v {
        Scalar::Text(t) => t.clone(),
        Scalar::Int(n) => n.to_string(),
        Scalar::Float(f) => serde_json::Number::from_f64(*f).map_or_else(|| "null".to_owned(), |n| n.to_string()),
        Scalar::Flag(b) => b.to_string(),
        Scalar::Other(Kind::Null) => "null".to_owned(),
        Scalar::Other(Kind::List) => "[]".to_owned(),
        Scalar::Other(Kind::Object) => "{}".to_owned(),
    }
}

impl Ref {
    fn from_row(r: baude_glossary::Row) -> Self {
        let canonical = r
            .canonical
            .filter(|c| !c.is_empty())
            .unwrap_or_else(|| r.surface.clone());
        Ref {
            surface: r.surface,
            kind: r.kind.unwrap_or_default(),
            status: r.status.unwrap_or_else(|| "pending".into()),
            canonical,
            reason: r.reason.unwrap_or_default(),
            data: r.data.as_deref().and_then(|d| crate::given::parse(d.as_bytes())).unwrap_or_default(),
            // (each read alone, as the glossary keeps it)
            locations: r
                .locations
                .into_iter()
                .map(|l| crate::given::read_as(&Value::Object(l)).unwrap_or_default())
                .collect(),
        }
    }

    fn summary(&self) -> String {
        summary(&self.kind, &self.status, &self.canonical, &self.reason, &self.data, &self.locations)
    }

    fn line(&self) -> String {
        let upper_first = |t: &str| {
            let mut c = t.chars();
            c.next()
                .map(|f| f.to_uppercase().to_string() + c.as_str())
                .unwrap_or_default()
        };
        if self.status == "not_found" {
            return upper_first(&self.reason);
        }
        if self.status == "stale" {
            return say("lookup.stale", &[]);
        }
        let plain = self.data.plain.truthy();
        if self.kind == "file" && self.status == "resolved" && !plain {
            return dirname(self.canonical.trim_end_matches('/')).to_owned();
        }
        if self.kind == "env" && self.status == "resolved" && !plain {
            return upper_first(&env_counts(&self.locations));
        }
        self.summary()
    }

    fn icon(&self) -> Option<String> {
        let roles: Vec<&str> = self.locations.iter().filter_map(|l| l.role.as_deref()).collect();
        let d = &self.data;
        if self.kind == "pr" && d.state.truthy() {
            let state = text(&d.state).to_lowercase();
            return Some(lookupgit::github_icon(d.issue.truthy(), &state).to_owned());
        }
        if d.db.is_some() || roles.iter().any(|r| *r == "table" || *r == "column") {
            let arango = d.db.as_ref().is_some_and(|db| db.engine.as_deref() == Some("ArangoDB"));
            return Some(if arango { "arango" } else { "db" }.to_owned());
        }
        if self.kind == "file" {
            return Some(if roles.contains(&"folder") { "folder" } else { "file" }.to_owned());
        }
        let icon = match self.kind.as_str() {
            "commit" | "branch" | "pr" => "git",
            "k8s" => "k8s",
            "symbol" | "constant" => "code",
            "env" => "env",
            "route" => "route",
            "config" => "config",
            "cli" => "cli",
            "package" => "package",
            "service" => "service",
            "tool" | "subagent" | "skill" => "claude",
            "external" => "external",
            _ => return None,
        };
        Some(icon.to_owned())
    }
}

/// How a name's locations count by role (an env var's: where it's set, read, kept secret).
fn env_counts(locations: &[Location]) -> String {
    let mut c: Vec<(String, usize)> = Vec::new();
    for l in locations {
        let role = l.role.clone().unwrap_or_default();
        match c.iter_mut().find(|(r, _)| *r == role) {
            Some((_, n)) => *n += 1,
            None => c.push((role, 1)),
        }
    }
    let said: Vec<String> = ["secret source", "set", "read"]
        .iter()
        .filter_map(|r| {
            c.iter()
                .find(|(k, _)| k == r)
                .map(|(_, n)| format!("{n} {r}"))
        })
        .collect();
    if said.is_empty() {
        say("lookup.env_var_mentioned", &[])
    } else {
        said.join(", ")
    }
}

/// One line on what a name is, of its kind, its lookup's status and data, and its locations:
/// the catalogue's and signal_names' both.
pub(crate) fn summary(
kind: &str,
status: &str,
canonical: &str,
reason: &str,
d: &RefData,
locations: &[Location],
) -> String {
    match status {
        "pending" => return say("lookup.looking_it_up", &[]),
        "not_found" => return format!("Not found: {}", reason),
        "stale" => {
            let t = say("lookup.stale", &[]);
            let mut c = t.chars();
            return format!(
                "Stale: {}{}",
                c.next()
                    .map(|f| f.to_lowercase().to_string())
                    .unwrap_or_default(),
                c.as_str()
            );
        }
        _ => {}
    }
    if d.plain.truthy() {
        return say("lookup.plain", &[]);
    }
    if status == "ambiguous" {
        let n = crate::wording::Arg::from(locations.len());
        if d.pick.truthy() {
            return say_with(
                "lookup.matches_pick",
                &[
                    ("n", n.clone()),
                    ("pick", said(&d.pick).into()),
                    ("why", reason.into()),
                ],
            );
        }
        return say_with("lookup.matches", &[("n", n.clone()), ("why", reason.into())]);
    }
    let num = |v: &Scalar| if *v == Scalar::Other(Kind::Null) { "0".to_owned() } else { said(v) };
    match kind {
        "commit" => {
            return format!(
                "{} ({}, +{} −{})",
                text(&d.subject),
                ref_date(&d.date),
                num(&d.added),
                num(&d.removed)
            );
        }
        "branch" => return format!("{} ({})", text(&d.subject), ref_date(&d.date)),
        "pr" => {
            let state = if d.state.truthy() { said(&d.state) } else { say("lookup.on_github", &[]) };
            let title = if d.title.truthy() { said(&d.title) } else { String::new() };
            return format!("#{} {title} ({state})", said(&d.number))
                .replace("  ", " ");
        }
        "env" => {
            return say_with(
                "lookup.env_var_counts",
                &[("counts", env_counts(locations).into())],
            );
        }
        "tool" => {
            let inputs = d.input.len();
            let name = if d.tool.truthy() {
                said(&d.tool)
            } else {
                canonical.to_owned()
            };
            let mut out = if inputs > 0 {
                say_with(
                    "lookup.tool_inputs",
                    &[("name", name.into()), ("n", inputs.into())],
                )
            } else {
                say_with("lookup.tool_named", &[("name", name.into())])
            };
            if d.description.truthy() {
                out += &format!(" · {}", text(&d.description).chars().take(90).collect::<String>());
            }
            return out;
        }
        "subagent" | "skill" => {
            let mut out = format!(
                "{} {}",
                ref_kind(kind).unwrap_or_default(),
                canonical
            );
            if d.description.truthy() {
                out += &format!(" · {}", text(&d.description).chars().take(90).collect::<String>());
            }
            return out;
        }
        _ => {}
    }
    let has_note = d.note.truthy();
    if matches!(
        kind,
        "service" | "k8s" | "package" | "cli" | "external"
    ) || (has_note && locations.is_empty())
    {
        let where_ = locations.first().map_or(String::new(), |loc| {
            let path = loc.path.as_deref().unwrap_or("");
            let path = if path.starts_with('/') {
                basename(path)
            } else {
                path
            };
            let line = Some(&loc.line).filter(|l| l.truthy()).map_or(String::new(), |l| format!(":{}", said(l)));
            format!(" ({path}{line})")
        });
        let head = if has_note {
            text(&d.note).to_owned()
        } else {
            ref_kind(kind).unwrap_or_else(|| say("common.name", &[]))
        };
        return head + &where_;
    }
    if matches!(
        kind,
        "constant" | "route" | "symbol" | "config"
    ) && let Some(loc) = locations.first()
    {
        let mut where_ = loc.path.clone().unwrap_or_default();
        if loc.line.truthy() {
            where_ += &format!(":{}", said(&loc.line));
        }
        if loc.note.truthy() {
            where_ += &format!(" ({})", said(&loc.note));
        }
        let role = crate::text::capitalize(loc.role.as_deref().unwrap_or(""));
        if loc.rev.truthy() {
            return say_with(
                "lookup.located_on",
                &[("role", role.into()), ("where", where_.into()), ("rev", said(&loc.rev).into())],
            );
        }
        return say_with(
            "lookup.located",
            &[("role", role.into()), ("where", where_.into())],
        );
    }
    canonical.to_owned()
}


// ---- a folder's names

/// A catalogue entry: kind, hint, sources [(what, where)], and db (a running database's), at.
#[derive(Clone)]
struct Entry {
    kind: String,
    hint: Option<String>,
    sources: Vec<(String, String)>,
    db: Vec<DbPlace>,
    at: Option<f64>,
}

#[derive(Default, Clone)]
struct Catalogue {
    order: Vec<String>,
    entries: HashMap<String, Entry>,
}

impl Catalogue {
    fn add(
        &mut self,
        name: &str,
        kind: &str,
        what: &str,
        where_: &str,
        hint: Option<&str>,
        db: Option<DbPlace>,
        at: Option<f64>,
    ) {
        let n = name.chars().count();
        if name.is_empty()
            || n < 2
            || kind != "file" && (n > 120 || name.contains('{') || name.starts_with('_'))
        {
            return;
        }
        if !self.entries.contains_key(name) {
            self.order.push(name.to_owned());
            self.entries.insert(
                name.to_owned(),
                Entry {
                    kind: kind.into(),
                    hint: hint.map(str::to_owned),
                    sources: vec![],
                    db: vec![],
                    at: None,
                },
            );
        }
        let e = self.entries.get_mut(name).unwrap();
        if let Some(db) = db.filter(|_| e.db.len() < 8) {
            e.db.push(db);
        }
        if let Some(at) = at
            && at > e.at.unwrap_or(0.0)
        {
            e.at = Some(at);
        }
        let rank = |k: &str| CATALOGUE_KINDS.iter().position(|x| *x == k).unwrap_or(9);
        if rank(kind) < rank(&e.kind) {
            e.kind = kind.into();
            e.hint = hint.map(str::to_owned);
        } else if kind == e.kind && hint.is_none() {
            e.hint = None;
        }
        let source = (what.to_owned(), where_.to_owned());
        if !e.sources.contains(&source) && e.sources.len() < 8 {
            e.sources.push(source);
        }
    }

    /// The running databases' tables and collections, and the databases themselves.
    fn add_databases(&mut self, places: &[hostdb::Place]) {
        for p in places {
            let (what, where_) = match p.table {
                true => ("Database table", format!("{} ({})", p.database, p.container)),
                false => ("Database", p.container.clone()),
            };
            let info = DbPlace {
                table: p.table.then(|| p.name.clone()),
                database: p.database.clone(),
                container: p.container.clone(),
                engine: p.engine.to_owned(),
            };
            self.add(&p.name, "symbol", what, &where_, None, Some(info), None);
        }
    }

    fn entry_json(e: &Entry) -> ItemEntry {
        ItemEntry {
            kind: e.kind.clone(),
            hint: e.hint.clone(),
            sources: e.sources.clone(),
            db: e.db.clone(),
            at: e.at,
            github: None,
        }
    }
}

struct KubeObject {
    kind: String,
    names: Vec<(String, String)>,
    path: String,
    line: usize,
    overlay: Option<String>,
    resolver: &'static str,
    namespace: Option<String>,
}

impl Clone for KubeObject {
    fn clone(&self) -> Self {
        KubeObject {
            kind: self.kind.clone(),
            names: self.names.clone(),
            path: self.path.clone(),
            line: self.line,
            overlay: self.overlay.clone(),
            resolver: self.resolver,
            namespace: self.namespace.clone(),
        }
    }
}

struct Files {
    files: Vec<String>,
    by_name: Vec<(String, Vec<String>)>,
}

struct Names {
    folder: String,
    top: Option<String>,
    root: String,
    place: Place,
    olds: Vec<PathBuf>,
    cache: HashMap<(String, String), Arc<dyn std::any::Any + Send + Sync>>,
}

impl Names {
    fn new(folder: &str) -> Self {
        let place = signal_place(folder);
        let top = git(
            Some(Path::new(folder)),
            &["rev-parse", "--show-toplevel"],
            20,
        )
        .map(|t| t.trim().to_owned())
        .filter(|t| !t.is_empty());
        Names {
            folder: folder.to_owned(),
            root: top.clone().unwrap_or_else(|| folder.to_owned()),
            top,
            olds: vec![Path::new(folder).join(".baude")],
            place,
            cache: HashMap::new(),
        }
    }

    fn text(&self, path: &str) -> String {
        let Ok(bytes) = std::fs::read(join(&self.root, path)) else {
            return String::new();
        };
        String::from_utf8_lossy(&bytes[..bytes.len().min(BLOB_LIMIT)]).into_owned()
    }

    /// HEAD, every changed file and their times, as one fingerprint.
    fn repo_state(&self) -> String {
        let Some(top) = &self.top else {
            return format!("nogit-{}", (crate::state::now() / 60.0).floor() as i64);
        };
        let tp = Path::new(top);
        let head = git(Some(tp), &["rev-parse", "HEAD"], 20).unwrap_or_default();
        let head = head.trim();
        let raw = git(
            Some(tp),
            &["status", "--porcelain=v1", "-z", "--untracked-files=all"],
            20,
        )
        .unwrap_or_default();
        let parts: Vec<&str> = raw.split('\0').collect();
        let (mut status, mut i) = (Vec::new(), 0);
        while i < parts.len() {
            let entry = parts[i];
            i += 1;
            if entry.chars().count() > 3 {
                status.push(entry.chars().skip(3).collect::<String>());
                if entry.starts_with(['R', 'C']) {
                    i += 1;
                }
            }
        }
        status.sort();
        let mtimes: String = status
            .iter()
            .take(5000)
            .map(|p| match std::fs::metadata(tp.join(p)) {
                Ok(m) => crate::platform::mtime_ns(&m).to_string(),
                Err(_) => "-".into(),
            })
            .collect();
        let mut h = sha1_smol::Sha1::new();
        h.update(format!("{head}{raw}{mtimes}").as_bytes());
        h.digest().to_string()
    }

    fn index<T: Send + Sync + 'static>(
        &mut self,
        name: &str,
        fp: &str,
        build: impl FnOnce(&mut Self) -> T,
    ) -> Arc<T> {
        let key = (name.to_owned(), fp.to_owned());
        if let Some(got) = self.cache.get(&key) {
            return got.clone().downcast::<T>().unwrap();
        }
        self.cache.retain(|k, _| k.1 == fp);
        let built: Arc<T> = Arc::new(build(self));
        self.cache.insert(key, built.clone());
        built
    }

    fn files(&mut self, fp: &str) -> Arc<Files> {
        self.index("files", fp, |me| {
            let files: Vec<String> = if let Some(top) = &me.top {
                git(
                    Some(Path::new(top)),
                    &["ls-files", "-z", "-co", "--exclude-standard"],
                    20,
                )
                .unwrap_or_default()
                .split('\0')
                .filter(|f| !f.is_empty())
                .map(str::to_owned)
                .collect()
            } else {
                let is_home = crate::state::real(Path::new(&me.root))
                    == crate::state::real(&crate::state::home());
                let (mut files, mut queue) = (Vec::new(), VecDeque::from([String::new()]));
                while let Some(rel) = queue.pop_front() {
                    if files.len() >= NON_GIT_FILE_LIMIT {
                        break;
                    }
                    let full = if rel.is_empty() {
                        me.root.clone()
                    } else {
                        join(&me.root, &rel)
                    };
                    let Ok(dir) = std::fs::read_dir(&full) else {
                        continue;
                    };
                    let entries: Vec<_> = dir.filter_map(Result::ok).collect();
                    let mut subdirs = Vec::new();
                    for e in entries {
                        let name = e.file_name().to_string_lossy().into_owned();
                        let Ok(ft) = e.file_type() else { continue };
                        let p = if rel.is_empty() {
                            name.clone()
                        } else {
                            format!("{rel}/{name}")
                        };
                        if ft.is_dir() {
                            let skip = SKIP_DIRS.contains(&name.as_str())
                                || (is_home
                                    && rel.is_empty()
                                    && HOME_SKIP_DIRS.contains(&name.as_str()));
                            if !name.starts_with('.') && !skip {
                                subdirs.push(p);
                            }
                        } else if ft.is_file() {
                            if !rel.is_empty() && name.starts_with('.') {
                                continue;
                            }
                            files.push(p);
                            if files.len() >= NON_GIT_FILE_LIMIT {
                                break;
                            }
                        }
                    }
                    subdirs.sort();
                    queue.extend(subdirs);
                }
                files
            };
            let mut by_name: Vec<(String, Vec<String>)> = Vec::new();
            let mut at: HashMap<String, usize> = HashMap::new();
            for f in &files {
                let base = basename(f).to_owned();
                match at.get(&base) {
                    Some(&i) => by_name[i].1.push(f.clone()),
                    None => {
                        at.insert(base.clone(), by_name.len());
                        by_name.push((base, vec![f.clone()]));
                    }
                }
            }
            Files { files, by_name }
        })
    }

    /// git grep-style args matched over a folder outside git's files.
    fn scan_non_git(
        &mut self,
        args: &[&str],
        paths: &[&str],
        limit: Option<usize>,
        files_only: bool,
        fp: &str,
    ) -> Vec<(String, usize, String)> {
        let (mut fixed, mut word, mut pats, mut i) = (false, false, Vec::new(), 0);
        while i < args.len() {
            match args[i] {
                "-F" => fixed = true,
                "-w" => word = true,
                "-E" => {}
                "-e" if i + 1 < args.len() => {
                    i += 1;
                    pats.push(args[i].to_owned());
                }
                a if !a.starts_with('-') => pats.push(a.to_owned()),
                _ => {}
            }
            i += 1;
        }
        if pats.is_empty() {
            return vec![];
        }
        let raw = fixed && !word;
        let rx = if raw {
            None
        } else {
            let parts: Vec<String> = pats
                .iter()
                .map(|p| {
                    if fixed {
                        regex::escape(p)
                    } else {
                        p.replace("[[:space:]]", r"\s")
                    }
                })
                .collect();
            let mut expr = parts
                .iter()
                .map(|p| format!("(?:{p})"))
                .collect::<Vec<_>>()
                .join("|");
            if word {
                expr = format!(r"(?:^|[^\w])(?:{expr})(?:$|[^\w])");
            }
            match regex::bytes::Regex::new(&format!("(?m){expr}")) {
                Ok(r) => Some(r),
                Err(_) => return vec![],
            }
        };
        let want: Vec<&str> = paths
            .iter()
            .copied()
            .filter(|p| !p.starts_with(":("))
            .collect();
        let files = self.files(fp);
        let mut hits = Vec::new();
        for path in &files.files {
            let base = basename(path);
            let ext = base
                .rfind('.')
                .filter(|i| *i > 0)
                .map_or(String::new(), |i| base[i..].to_lowercase());
            if base.ends_with(".lock")
                || base.ends_with("-lock.json")
                || base.ends_with(".min.js")
                || BINARY_EXTS.contains(&ext.as_str())
            {
                continue;
            }
            if !want.is_empty() && !want.iter().any(|g| fnmatch(base, g) || fnmatch(path, g)) {
                continue;
            }
            let Ok(bytes) = std::fs::read(join(&self.root, path)) else {
                continue;
            };
            if bytes[..bytes.len().min(8192)].contains(&0) {
                continue;
            }
            let data = &bytes[..bytes.len().min(NON_GIT_GREP_BYTES)];
            let matches = |hay: &[u8]| match &rx {
                Some(r) => r.is_match(hay),
                None => pats
                    .iter()
                    .any(|p| hay.windows(p.len()).any(|w| w == p.as_bytes())),
            };
            if !matches(data) {
                continue;
            }
            if files_only {
                hits.push((path.clone(), 0, String::new()));
                continue;
            }
            for (n, line) in data.split(|&b| b == b'\n').enumerate() {
                if matches(line) {
                    hits.push((
                        path.clone(),
                        n + 1,
                        String::from_utf8_lossy(line).into_owned(),
                    ));
                    if limit.is_some_and(|l| hits.len() >= l) {
                        return hits;
                    }
                }
            }
        }
        hits
    }

    fn grep(&mut self, args: &[&str], limit: usize, fp: &str) -> Vec<(String, usize, String)> {
        let Some(top) = self.top.clone() else {
            return self.scan_non_git(args, &[], Some(limit), false, fp);
        };
        let _ = top;
        let mut cmd = vec!["grep", "-n", "-I", "--untracked"];
        cmd.extend(args);
        cmd.extend([
            "--",
            ".",
            ":(exclude)*.lock",
            ":(exclude)*-lock.json",
            ":(exclude)*.min.js",
            ":(exclude).baude",
        ]);
        let out = git_ok(&self.root, &cmd);
        out.lines()
            .take(limit)
            .filter_map(|line| {
                let mut parts = line.splitn(3, ':');
                let (p, n, t) = (parts.next()?, parts.next()?, parts.next()?);
                n.parse::<usize>()
                    .ok()
                    .filter(|_| n.bytes().all(|b| b.is_ascii_digit()))
                    .map(|n| (p.to_owned(), n, t.to_owned()))
            })
            .collect()
    }

    fn grep_files(&mut self, args: &[&str], paths: &[&str], fp: &str) -> Vec<String> {
        if self.top.is_none() {
            let mut out: Vec<String> = self
                .scan_non_git(args, paths, None, true, fp)
                .into_iter()
                .map(|h| h.0)
                .collect();
            out.dedup();
            return out;
        }
        let mut cmd = vec!["grep", "-l", "-I", "--untracked"];
        cmd.extend(args);
        cmd.push("--");
        if paths.is_empty() {
            cmd.push(".")
        } else {
            cmd.extend(paths)
        }
        cmd.push(":(exclude).baude");
        let mut out: Vec<String> = git_ok(&self.root, &cmd)
            .lines()
            .map(str::to_owned)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    /// The Helm releases the repository installs, each added to its chart's releases.
    fn kube_releases(&mut self, charts: &mut Vec<Chart>, fp: &str) {
        if charts.is_empty() {
            return;
        }
        let mut seen: HashSet<(String, String)> = HashSet::new();
        for (path, n, text) in self.grep(
            &["-F", "-e", "helm upgrade", "-e", "helm install"],
            2000,
            fp,
        ) {
            let file = self.text(&path);
            let lines = crate::text::splitlines(&file);
            let Some(at) = text.find("helm ") else {
                continue;
            };
            let mut cmd = text[at..].to_owned();
            let mut j = n;
            while cmd.trim_end().ends_with('\\') && j < lines.len().min(n + 12) {
                let t = cmd.trim_end();
                cmd = format!("{} {}", &t[..t.len() - 1], str::trim(lines[j]));
                j += 1;
            }
            let first = re(r"\s(?:&&|\|\||\||#)\s|[;`]")
                .split(&cmd)
                .next()
                .unwrap_or("")
                .to_owned();
            let words: Vec<String> = first
                .split_whitespace()
                .map(|w| w.trim_matches(|c| c == '"' || c == '\'').to_owned())
                .collect();
            let (opts, pos) = kube::args(&words);
            if pos.len() < 3
                || !(pos[0] == "upgrade" || pos[0] == "install")
                || re(r"[$<{*]").is_match(&(pos[1].clone() + &pos[2]))
                || !kube::is_kube_name(&pos[1])
            {
                continue;
            }
            let release = pos[1].clone();
            let arg = {
                let a = pos[2].trim_end_matches('/');
                if a.is_empty() {
                    ".".to_owned()
                } else {
                    a.to_owned()
                }
            };
            let mut near: Vec<String> = vec![normpath(&join(dirname(&path), &arg)), normpath(&arg)];
            if near.iter().any(|x| x == ".") {
                near.push(String::new());
            }
            let root = charts
                .iter()
                .map(|c| c.root.clone())
                .find(|r| near.contains(r))
                .or_else(|| {
                    let tail = format!("/{}", arg.trim_start_matches(['.', '/']));
                    charts
                        .iter()
                        .map(|c| c.root.clone())
                        .find(|r| !r.is_empty() && r.ends_with(&tail))
                });
            let Some(root) = root else { continue };
            if !seen.insert((release.clone(), root.clone())) {
                continue;
            }
            let ns = opts
                .iter()
                .find(|(f, _)| f == "-n")
                .or_else(|| opts.iter().find(|(f, _)| f == "--namespace"))
                .map(|(_, v)| v.clone())
                .filter(|v| !v.is_empty());
            let r = Release {
                release,
                chart: root.clone(),
                namespace: ns.filter(|n| kube::is_kube_name(n)),
                path: path.clone(),
                line: n,
            };
            if let Some(c) = charts.iter_mut().find(|c| c.root == root) {
                c.releases.push(r);
            }
        }
    }

    /// Every Kubernetes object the repository defines.
    fn kube_objects(&mut self, fp: &str) -> Arc<Vec<KubeObject>> {
        let fp_owned = fp.to_owned();
        self.index("kube", fp, move |me| {
            let fp = fp_owned.as_str();
            let files = me.files(fp);
            let mut charts: Vec<Chart> = Vec::new();
            for f in files
                .by_name
                .iter()
                .find(|(b, _)| b == "Chart.yaml")
                .map(|(_, p)| p.clone())
                .unwrap_or_default()
            {
                let root = dirname(&f).to_owned();
                let text = me.text(&f);
                let name = re(r"(?m)^name:\s*[\x22']?([\w.-]+)")
                    .captures(&text)
                    .map(|m| m[1].to_owned());
                let mut vfiles: Vec<&String> = files
                    .files
                    .iter()
                    .filter(|x| {
                        dirname(x) == root && re(r"^values[\w.-]*\.ya?ml$").is_match(basename(x))
                    })
                    .collect();
                vfiles.sort_by_key(|x| {
                    (
                        !matches!(basename(x), "values.yaml" | "values.yml"),
                        (*x).clone(),
                    )
                });
                let default = vfiles
                    .iter()
                    .find(|x| matches!(basename(x), "values.yaml" | "values.yml"));
                let values = default
                    .map(|d| kube::yaml_scalars(&me.text(d)))
                    .unwrap_or_default();
                let fallback = if basename(&root).is_empty() {
                    "chart".to_owned()
                } else {
                    basename(&root).to_owned()
                };
                charts.push(Chart {
                    root,
                    name: name.unwrap_or(fallback),
                    values,
                    releases: vec![],
                });
            }
            me.kube_releases(&mut charts, fp);
            let mut kz: Vec<(String, kube::Kustomization)> = Vec::new();
            for b in ["kustomization.yaml", "kustomization.yml", "Kustomization"] {
                for f in files
                    .by_name
                    .iter()
                    .find(|(n, _)| n == b)
                    .map(|(_, p)| p.clone())
                    .unwrap_or_default()
                {
                    let d = dirname(&f).to_owned();
                    let k = kube::kustomization(&me.text(&f), &f);
                    match kz.iter_mut().find(|(x, _)| *x == d) {
                        Some((_, v)) => *v = k,
                        None => kz.push((d, k)),
                    }
                }
            }
            let resource = |d: &str, r: &str| {
                if d.is_empty() {
                    normpath(r)
                } else {
                    normpath(&join(d, r))
                }
            };
            let mut objects: Vec<KubeObject> = Vec::new();
            let mut by_file: HashMap<String, Vec<KubeObject>> = HashMap::new();
            let mut manifests = me.grep_files(&["-e", "^kind:"], &["*.yaml", "*.yml"], fp);
            manifests.sort();
            manifests.truncate(5000);
            for path in manifests {
                let chart = charts.iter().find(|c| {
                    path.starts_with(&format!(
                        "{}templates/",
                        if c.root.is_empty() {
                            String::new()
                        } else {
                            format!("{}/", c.root)
                        }
                    ))
                });
                for o in kube::manifest_objects(&me.text(&path)) {
                    let base = KubeObject {
                        kind: o.kind.clone(),
                        names: vec![],
                        path: path.clone(),
                        line: o.line,
                        overlay: None,
                        resolver: "manifest",
                        namespace: o.namespace.clone(),
                    };
                    if !kube::action().is_match(&o.name) {
                        let made = KubeObject {
                            names: vec![(o.name.clone(), String::new())],
                            ..base
                        };
                        by_file.entry(path.clone()).or_default().push(made.clone());
                        objects.push(made);
                    } else if let Some(chart) = chart {
                        for r in &chart.releases {
                            if let Some(n) = kube::render(&o.name, chart, &r.release) {
                                objects.push(KubeObject {
                                    names: vec![(n, format!("release {}", r.release))],
                                    resolver: "helm",
                                    ..base.clone()
                                });
                            }
                        }
                        objects.push(KubeObject {
                            resolver: "helm",
                            ..base
                        });
                    }
                }
            }
            fn emitted(
                d: &str,
                seen: &[String],
                kz: &[(String, kube::Kustomization)],
                by_file: &HashMap<String, Vec<KubeObject>>,
                resource: &dyn Fn(&str, &str) -> String,
            ) -> Vec<KubeObject> {
                let Some((_, k)) = kz.iter().find(|(x, _)| x == d) else {
                    return vec![];
                };
                let mut out = Vec::new();
                for r in &k.resources {
                    let p = resource(d, r);
                    if kz.iter().any(|(x, _)| *x == p) && !seen.contains(&p) && p != d {
                        let mut seen = seen.to_vec();
                        seen.push(d.to_owned());
                        out.extend(emitted(&p, &seen, kz, by_file, resource));
                    } else {
                        out.extend(by_file.get(&p).cloned().unwrap_or_default());
                    }
                }
                for (kind, name, line) in &k.generated {
                    out.push(KubeObject {
                        kind: kind.clone(),
                        names: vec![(name.clone(), format!("generated by {}", k.path))],
                        path: k.path.clone(),
                        line: *line,
                        overlay: None,
                        resolver: "kustomize",
                        namespace: None,
                    });
                }
                for o in &mut out {
                    if !k.prefix.is_empty() || !k.suffix.is_empty() {
                        let how: Vec<String> = [
                            (!k.prefix.is_empty()).then(|| format!("namePrefix {}", k.prefix)),
                            (!k.suffix.is_empty()).then(|| format!("nameSuffix {}", k.suffix)),
                        ]
                        .into_iter()
                        .flatten()
                        .collect();
                        let place = if d.is_empty() { "." } else { d };
                        o.names = o
                            .names
                            .iter()
                            .map(|(n, _)| {
                                (
                                    format!("{}{n}{}", k.prefix, k.suffix),
                                    format!("kustomize overlay {place} ({})", how.join(", ")),
                                )
                            })
                            .collect();
                        o.overlay = Some(place.to_owned());
                    }
                    if k.namespace.is_some() {
                        o.namespace = k.namespace.clone();
                    }
                }
                out
            }
            let mut made: HashSet<(String, String, String, usize)> = HashSet::new();
            let mut dirs: Vec<String> = kz.iter().map(|(d, _)| d.clone()).collect();
            dirs.sort();
            for d in dirs {
                for o in emitted(&d, &[], &kz, &by_file, &resource) {
                    if (o.overlay.is_some() || o.resolver == "kustomize")
                        && let Some((first, _)) = o.names.first()
                        && made.insert((o.kind.clone(), first.clone(), o.path.clone(), o.line))
                    {
                        objects.push(o);
                    }
                }
            }
            objects
        })
    }

    /// The name catalogue as things are now.
    fn make_catalogue(&mut self) -> Catalogue {
        let fp = self.repo_state();
        let mut cat = Catalogue::default();
        let files = self.files(&fp);
        let top = self.top.clone().unwrap_or_else(|| self.root.clone());
        let changed = |p: &str| -> Option<f64> {
            std::fs::metadata(join(&top, p))
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64())
        };
        let file_word = say("lookup.file", &[]);
        for (base, paths) in &files.by_name {
            let named = base.trim_matches('.').contains('.') && paths.len() <= 3;
            let times: Vec<Option<f64>> = paths.iter().map(|p| changed(p)).collect();
            if named {
                let where_ = if paths.len() == 1 {
                    paths[0].clone()
                } else {
                    format!("{} files", paths.len())
                };
                let at = times
                    .iter()
                    .flatten()
                    .copied()
                    .fold(None, |m: Option<f64>, t| Some(m.map_or(t, |m| m.max(t))));
                cat.add(base, "file", &file_word, &where_, None, None, at);
            }
            if !named || paths.len() > 1 {
                for (p, t) in paths.iter().zip(&times) {
                    cat.add(p, "file", &file_word, p, None, None, *t);
                }
            }
        }
        if let Some(top) = &self.top {
            let branch_word = say("lookup.branch", &[]);
            let refs = git(
                Some(Path::new(top)),
                &[
                    "for-each-ref",
                    "--format=%(refname:short) %(committerdate:unix)",
                    "refs/heads",
                    "refs/remotes",
                ],
                20,
            )
            .unwrap_or_default();
            for line in refs.lines() {
                let (b, when) = line.rsplit_once(' ').unwrap_or(("", line));
                if !b.is_empty() && b != "HEAD" && !b.ends_with("/HEAD") {
                    let at = (!when.is_empty() && when.bytes().all(|c| c.is_ascii_digit()))
                        .then(|| when.parse::<f64>().unwrap_or(0.0));
                    cat.add(b, "branch", &branch_word, "", None, None, at);
                }
            }
        }
        for o in self.kube_objects(&fp).iter() {
            for (n, _) in &o.names {
                if kube::is_kube_name(n) {
                    cat.add(n, "k8s", &o.kind, &o.path, None, None, None);
                }
            }
        }
        for c in crate::hostkube::kubeconfig::kube_contexts().iter() {
            let name = c.name.as_str();
            let what = if c.cluster_only {
                say("lookup.kubeconfig_cluster", &[])
            } else {
                say("lookup.kubeconfig_context", &[])
            };
            cat.add(name, "k8s", &what, "", Some("context"), None, None);
            if let Some((tool, made)) = kube::made_as(c) {
                cat.add(
                    &made,
                    "k8s",
                    &say_with("lookup.made_cluster", &[("tool", tool.into())]),
                    name,
                    Some("context"),
                    None,
                    None,
                );
            }
        }
        for r in kube::running() {
            cat.add(
                &r.name,
                "k8s",
                &format!("{} running", r.kind),
                &format!("{} · {}", r.context, r.namespace),
                None,
                None,
                None,
            );
        }
        cat
    }

    fn glossary(&self) -> Vec<Ref> {
        let path = self.place.store.join("signal.db");
        let olds: Vec<PathBuf> = self
            .olds
            .iter()
            .map(|d| d.join("signal.db"))
            .filter(|p| p.exists() && *p != path)
            .collect();
        let mut paths: Vec<&Path> = Vec::new();
        if path.exists() {
            paths.push(&path);
        }
        paths.extend(olds.iter().map(PathBuf::as_path));
        baude_glossary::glossary(&paths, &self.place.checkout, &self.place.scope)
            .into_iter()
            .map(Ref::from_row)
            .collect()
    }
}

/// git's output for a grep (exit 1: nothing found), or "".
fn git_ok(root: &str, args: &[&str]) -> String {
    let mut cmd = std::process::Command::new(lookupgit::git_exe());
    cmd.arg("-C").arg(root).args(args);
    match lookupgit::output(&mut cmd, 60) {
        Some((0 | 1, out, _)) => String::from_utf8_lossy(&out).into_owned(),
        _ => String::new(),
    }
}

// ---- one folder's catalogue, made when asked

#[derive(Default)]
struct Made {
    refs: Vec<Ref>,
    catalogue: Catalogue,
    at: f64,
    busy: bool,
}

struct Folder {
    /// (apart from names, which are held while they're looked up)
    root: String,
    names: Mutex<Names>,
    made: Mutex<Made>,
}

fn folder_for(real: &str) -> Arc<Folder> {
    static FOLDERS: OnceLock<Mutex<HashMap<String, Arc<Folder>>>> = OnceLock::new();
    FOLDERS
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(real.to_owned())
        .or_insert_with(|| {
            let names = Names::new(real);
            Arc::new(Folder {
                root: names.root.clone(),
                names: Mutex::new(names),
                made: Mutex::new(Made::default()),
            })
        })
        .clone()
}

impl Folder {
    fn soon(self: &Arc<Self>) {
        let mut made = self.made.lock().unwrap();
        if !made.busy && crate::state::now() - made.at > CATALOGUE_TTL {
            made.busy = true;
            let me = self.clone();
            let _ = std::thread::Builder::new()
                .name("lookup-catalogue".into())
                .spawn(move || {
                    let (refs, catalogue) = {
                        let mut names = me.names.lock().unwrap();
                        let refs = names.glossary();
                        (refs, names.make_catalogue())
                    };
                    let mut made = me.made.lock().unwrap();
                    made.refs = refs;
                    made.catalogue = catalogue;
                    made.at = crate::state::now();
                    made.busy = false;
                });
        }
    }

    /// What ⌘K (and @) lists of it.
    fn items(&self) -> Vec<Item> {
        let root = &self.root;
        let github = lookupgit::github().listed(root).unwrap_or_default();
        let on_github: HashSet<String> = github.iter().map(|it| it.surface.clone()).collect();
        let made = self.made.lock().unwrap();
        let mut out = Vec::new();
        let mut listed: HashSet<&str> = HashSet::new();
        for r in &made.refs {
            if r.status == "pending" || r.status == "not_found" {
                continue;
            }
            if r.kind == "pr" && on_github.contains(&r.canonical) {
                continue;
            }
            listed.insert(&r.surface);
            let at = r.locations.iter().find(|l| l.path.as_deref().is_some_and(|p| !p.is_empty()));
            out.push(Item {
                surface: r.surface.clone(),
                canonical: r.canonical.clone(),
                faint: false,
                icon: r.icon(),
                what: ref_kind(&r.kind).unwrap_or_else(|| r.kind.clone()),
                summary: r.line(),
                kind: r.kind.clone(),
                path: at.map(|l| join(root, l.path.as_deref().unwrap_or(""))),
                line: at.and_then(|l| match l.line {
                    Scalar::Int(n) => Some(n),
                    _ => None,
                }),
                entry: None,
                label: None,
            });
        }
        // (the databases' as they're known now: a folder's own names don't wait for them)
        let mut catalogue = made.catalogue.clone();
        catalogue.add_databases(&hostdb::names().0);
        for name in &catalogue.order {
            if listed.contains(name.as_str()) {
                continue;
            }
            let e = &catalogue.entries[name];
            let sources = if e.sources.is_empty() {
                vec![(say("common.name", &[]), String::new())]
            } else {
                e.sources.clone()
            };
            let (what, where_) = &sources[0];
            let icon = match e.kind.as_str() {
                "k8s" => "k8s",
                "branch" => "git",
                "file" => "file",
                _ if what.starts_with("Database") => "db",
                _ => "code",
            };
            let more = if sources.len() > 1 {
                say_with("lookup.more", &[("n", (sources.len() - 1).into())])
            } else {
                String::new()
            };
            let path =
                (e.kind == "file" && !where_.is_empty() && !re(r"^\d+ files$").is_match(where_))
                    || (e.kind == "k8s" && where_.contains('/') && !what.ends_with(" running"));
            let place = if path && e.kind == "file" {
                dirname(where_).to_owned()
            } else {
                where_.clone()
            };
            let summary = format!("{place}{more}");
            let summary = summary.strip_prefix(" · ").unwrap_or(&summary).to_owned();
            out.push(Item {
                surface: name.clone(),
                canonical: String::new(),
                faint: false,
                icon: Some(icon.to_owned()),
                what: what.clone(),
                summary,
                kind: e.kind.clone(),
                line: None,
                path: path.then(|| join(root, where_)),
                entry: Some(Catalogue::entry_json(e)),
                label: None,
            });
        }
        out.extend(github);
        out
    }
}

/// Is a catalogue's item of a cluster's (a Kubernetes object, a context, a workload)?
fn catalogued_kube(item: &Item) -> bool {
    item.kind == "k8s" || item.icon.as_deref() == Some("k8s")
}

/// The first time a folder's catalogue was asked for (GitHub's first read of it waited for from then).
fn first_asked(root: &str) -> Instant {
    static ASKED: OnceLock<Mutex<HashMap<String, Instant>>> = OnceLock::new();
    *ASKED
        .get_or_init(Default::default)
        .lock()
        .unwrap()
        .entry(root.to_owned())
        .or_insert_with(Instant::now)
}

/// catalogue's answer, for a folder of one of its sessions' (folders: theirs, real), the items a
/// connection may see (kube: its clusters'; dbs: its databases').
pub(crate) fn answer(
    cwd: Option<&str>,
    wait: bool,
    folders: &[PathBuf],
    kube_ok: bool,
    dbs_ok: bool,
) -> baude_wire::types::CatalogueReply {
    use baude_wire::types as wire;
    let cwd_opt = cwd.map(str::to_owned);
    let path = cwd.map(crate::state::expand);
    let Some(path) = path.filter(|p| p.is_absolute()) else {
        return wire::CatalogueReply {
            cwd: Some(cwd_opt),
            items: Some(Vec::new()),
            error: Some(say("host_errors.not_absolute", &[])),
            ..Default::default()
        };
    };
    let real = crate::state::real(&path);
    let inside = folders.iter().any(|f| real == *f || real.starts_with(f));
    if !inside || !real.is_dir() {
        return wire::CatalogueReply {
            cwd: Some(cwd_opt),
            items: Some(Vec::new()),
            error: Some(say("host_errors.not_session_folder", &[])),
            ..Default::default()
        };
    }
    let real = real.display().to_string();
    let folder = folder_for(&real);
    folder.soon();
    let root = folder.root.clone();
    let first = first_asked(&root);
    lookupgit::github().look(std::slice::from_ref(&root));
    let making = || folder.made.lock().unwrap().busy;
    let busy = || {
        let github = lookupgit::gh_path().is_some()
            && first.elapsed().as_secs_f64() < CATALOGUE_WAIT_S
            && lookupgit::github().coming(&root);
        making() || github
    };
    // (with nothing made yet, its own names waited for, never GitHub: what's known is said, and that more's to come)
    let nothing = folder.made.lock().unwrap().catalogue.order.is_empty();
    let (began, had) = (Instant::now(), hostdb::names().0);
    let until = began + Duration::from_secs_f64(CATALOGUE_WAIT_S);
    // (the databases' for a moment: it's asked again for the rest, which one that doesn't answer has no end to)
    let naming = || {
        let (names, coming) = hostdb::names();
        let most = if Arc::ptr_eq(&names, &had) { 3.0 } else { 1.0 };
        dbs_ok && coming && began.elapsed().as_secs_f64() < most
    };
    while ((wait && (busy() || naming())) || (nothing && making())) && Instant::now() < until {
        std::thread::sleep(Duration::from_millis(100));
    }
    let (mut items, mut files) = (Vec::new(), 0);
    for mut it in folder.items() {
        if it.kind == "file" {
            files += 1;
            if files > CATALOGUE_LIMIT {
                continue;
            }
        }
        // (an entry as it's sent: its first source, not its databases)
        if let Some(e) = &mut it.entry {
            e.sources.truncate(1);
            e.db.clear();
        }
        if (kube_ok || !catalogued_kube(&it))
            && (dbs_ok || it.icon.as_deref() != Some("db"))
            && let Ok(Value::Object(obj)) = serde_json::to_value(&it)
        {
            // (the wire's item: any JSON, in the schema)
            items.push(obj.into_iter().collect());
        }
    }
    wire::CatalogueReply {
        cwd: Some(cwd_opt),
        items: Some(items),
        busy: Some(busy() || (dbs_ok && hostdb::names().1)),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_hosts_at_list_is_only_of_its_chats_folders() {
        // (P188: the @ list for a chat on this host is built here, for a folder one of its chats is in)
        let dir = tempfile::tempdir().unwrap();
        let folder = crate::state::real(dir.path());
        let elsewhere = tempfile::tempdir().unwrap();
        let refused = |cwd: Option<&str>| answer(cwd, false, std::slice::from_ref(&folder), true, true);
        let relative = refused(Some("relative/path"));
        assert!(relative.error.is_some() && relative.items == Some(Vec::new()));
        let outside = refused(elsewhere.path().to_str());
        assert!(outside.error.is_some() && outside.items == Some(Vec::new()), "not a chat's folder");
        assert!(refused(None).error.is_some());
    }

    #[test]
    fn a_glossary_row_reads_as_a_ref() {
        let loc = |pairs: serde_json::Value| pairs.as_object().unwrap().clone();
        let r = Ref::from_row(baude_glossary::Row {
            surface: "MAX_ITEMS".into(),
            kind: Some("constant".into()),
            canonical: None,
            status: Some("resolved".into()),
            reason: None,
            data: Some(r#"{"db": {"engine": "ArangoDB"}, "input": [1, "x", null]}"#.into()),
            locations: vec![loc(serde_json::json!({"role": "defined", "path": "src/main.rs", "line": 2, "note": null, "rev": "abc"}))],
        });
        assert_eq!(r.icon().as_deref(), Some("arango"));
        assert_eq!(r.data.input.len(), 3);
        assert_eq!(r.locations[0].line, Scalar::Int(2));
        assert!(r.summary().contains("src/main.rs:2"));
        assert!(r.summary().contains("abc"));
    }

    #[test]
    fn paths() {
        assert_eq!(normpath("a/./b/../c"), "a/c");
        assert_eq!(normpath("./"), ".");
        assert!(fnmatch("x.yaml", "*.yaml"));
        assert!(!fnmatch("x.yml", "*.yaml"));
    }
}
