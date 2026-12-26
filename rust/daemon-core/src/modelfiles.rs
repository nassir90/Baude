//! A model's files here, served read-only to another host in the mesh:
//! an HTTP-like request on the wire, answered as infer_head, then infer_data chunks, then infer_end.
//!
//! Paths served:
//!   /v2/<namespace>/<model>/manifests/<tag>       an Ollama model's manifest (registry.ollama.ai's)
//!   /v2/<namespace>/<model>/blobs/sha256:<hex>    one of its blobs (a Range of it; first sent on to itself)
//!   /where/ollama/<name>                          where an Ollama model's files are here (JSON)
//!   /where/mlx/<org>/<repo>                       where an MLX model's are (JSON)
//!   /mlx/<org>/<repo>/<file>                      one of an MLX model's files
//! Nothing else.

use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{Outgoing, types as wire};
use regex::Regex;
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::json;

use crate::{
    atomic::dumps,
    given::{self, Lenient, Object},
    models::{hf_hub, hub_snapshot},
    server::Sender,
    state::{expand, os_text, read_kept, xdg},
};

/// Where in its folder Ollama keeps its own registry's manifests (<namespace>/<model>/<tag>): what it writes now, then
/// what it wrote before and still reads.
const MANIFESTS: [&str; 2] = ["manifests-v2/ollama.com", "manifests/registry.ollama.ai"];
const CHUNK: usize = 64 << 10;
const MANIFEST_TYPE: &str = "application/vnd.docker.distribution.manifest.v2+json";
const PART: &str = r"[A-Za-z0-9][A-Za-z0-9._-]{0,79}";

fn re(cell: &'static OnceLock<Regex>, pattern: impl FnOnce() -> String) -> &'static Regex {
    cell.get_or_init(|| Regex::new(&format!("^(?:{})$", pattern())).expect("pattern"))
}
fn part() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, || PART.to_owned())
}
fn name_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, || format!(r"(?:({PART})/)?({PART})(?::({PART}))?"))
}
fn digest_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, || r"sha256[:-]([0-9a-f]{64})".to_owned())
}
fn repo_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, || format!("({PART})/({PART})"))
}
fn file_re() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    re(&R, || {
        r"[A-Za-z0-9_.-][A-Za-z0-9_. -]{0,199}(?:/[A-Za-z0-9_.-][A-Za-z0-9_. -]{0,199}){0,3}"
            .to_owned()
    })
}

/// Why a path wasn't served: a bad one (404) or one that couldn't be read (500).
enum Fault {
    Value(String),
    Os(String),
}

fn os_fault(e: io::Error, path: &Path) -> Fault {
    Fault::Os(os_text(&e, Some(path)))
}

/// What's sent: a file (or a Range of it), JSON, or nothing.
enum Body {
    Nothing,
    Bytes(Vec<u8>),
    File(PathBuf, u64, u64),
}

type Heads = BTreeMap<String, String>;

type Served = (u16, Heads, Body);

fn heads(pairs: &[(&str, String)]) -> Heads {
    pairs.iter().map(|(k, v)| ((*k).to_owned(), v.clone())).collect()
}

/// Where an Ollama model's files are here (/where/ollama/...).
#[derive(Serialize, Deserialize)]
pub(crate) struct OllamaWhere {
    pub name: String,
    pub dir: PathBuf,
    pub manifest: PathBuf,
    pub blobs: Vec<Blob>,
    pub size: u64,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Blob {
    pub digest: String,
    pub path: PathBuf,
    pub size: Option<u64>,
}

/// Where an MLX model's files are here (/where/mlx/...).
#[derive(Serialize, Deserialize)]
pub(crate) struct MlxWhere {
    pub repo: String,
    pub dir: PathBuf,
    pub revision: String,
    pub files: Vec<MlxFile>,
    pub size: u64,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct MlxFile {
    pub name: String,
    pub size: u64,
}

/// Where Ollama may keep its models here: OLLAMA_MODELS, settings.json's ollama_models, then the usual places.
fn ollama_dirs() -> Vec<PathBuf> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(dir) = env::var("OLLAMA_MODELS")
        && !dir.is_empty()
    {
        out.push(dir);
    }
    /// The one of the settings read here.
    #[derive(Deserialize)]
    struct Settings {
        #[serde(default, deserialize_with = "given::text")]
        ollama_models: Option<String>,
    }
    let settings = read_kept::<given::Object<Settings>>(&xdg("XDG_CONFIG_HOME", ".config").join("baude/settings.json"));
    out.extend(settings.and_then(|given::Object(s)| s.ollama_models));
    out.extend(
        [
            "~/.ollama/models",
            "/usr/share/ollama/.ollama/models",
            "/var/lib/ollama/.ollama/models",
            "/var/lib/ollama/models",
        ]
        .map(str::to_owned),
    );
    let mut seen = Vec::new();
    for dir in out {
        let dir = expand(&dir);
        if !seen.contains(&dir) {
            seen.push(dir);
        }
    }
    seen
}

fn parse_name(name: &str) -> Option<(String, String, String)> {
    let m = name_re().captures(name.trim())?;
    Some((
        m.get(1).map_or("library", |x| x.as_str()).to_owned(),
        m[2].to_owned(),
        m.get(3).map_or("latest", |x| x.as_str()).to_owned(),
    ))
}

fn manifest(ns: &str, model: &str, tag: &str) -> Option<(PathBuf, PathBuf)> {
    ollama_dirs().into_iter().find_map(|d| kept(&d, ns, model, tag).map(|path| (d, path)))
}

/// A model's manifest in Ollama's folder d.
fn kept(d: &Path, ns: &str, model: &str, tag: &str) -> Option<PathBuf> {
    MANIFESTS.iter().map(|m| d.join(m).join(ns).join(model).join(tag)).find(|p| p.is_file())
}

fn joined(dirs: &[PathBuf]) -> String {
    dirs.iter()
        .map(|d| d.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// An Ollama model's manifest, as far as it's read here: the files it's made of.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Manifest {
    #[serde(deserialize_with = "given::object")]
    config: Layer,
    #[serde(deserialize_with = "given::each")]
    layers: Vec<Object<Layer>>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Layer {
    #[serde(deserialize_with = "given::string")]
    digest: Option<String>,
}

fn ollama_where(name: &str) -> Result<OllamaWhere, Fault> {
    let parsed = parse_name(name);
    let Some(((ns, model, tag), (d, path))) =
        parsed.and_then(|p| manifest(&p.0, &p.1, &p.2).map(|found| (p, found)))
    else {
        return Err(Fault::Value(format!(
            "no Ollama model {name} here (looked in {})",
            joined(&ollama_dirs())
        )));
    };
    let text = fs::read_to_string(&path).map_err(|e| os_fault(e, &path))?;
    let Lenient(Object(manifest)) =
        serde_json::from_str::<Lenient<Object<Manifest>>>(&text).map_err(|e| Fault::Value(format!("{e}")))?;
    let mut blobs = Vec::new();
    let mut total = 0;
    for layer in std::iter::once(manifest.config).chain(manifest.layers.into_iter().map(|l| l.0)) {
        let digest = layer.digest.unwrap_or_default();
        if let Some(m) = digest_re().captures(&digest) {
            let p = d.join("blobs").join(format!("sha256-{}", &m[1]));
            let size = fs::metadata(&p).ok().map(|m| m.len());
            total += size.unwrap_or(0);
            blobs.push(Blob {
                digest: format!("sha256:{}", &m[1]),
                path: p,
                size,
            });
        }
    }
    let shown = if ns == "library" {
        format!("{model}:{tag}")
    } else {
        format!("{ns}/{model}:{tag}")
    };
    Ok(OllamaWhere {
        name: shown,
        dir: d,
        manifest: path,
        blobs,
        size: total,
    })
}

fn mlx_where(repo: &str) -> Result<MlxWhere, Fault> {
    if !repo_re().is_match(repo) {
        return Err(Fault::Value(format!(
            "{repo:?} isn't a Hugging Face repo (org/name)"
        )));
    }
    let Some(snap) = hub_snapshot(&hf_hub().join(format!("models--{}", repo.replace('/', "--"))))
    else {
        return Err(Fault::Value(format!(
            "no MLX model {repo} in the Hugging Face cache here ({})",
            hf_hub().display()
        )));
    };
    let mut files = Vec::new();
    walk(&snap, &snap, &mut files);
    let total: u64 = files.iter().map(|f| f.size).sum();
    let revision = snap
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(MlxWhere {
        repo: repo.to_owned(),
        dir: snap,
        revision,
        files,
        size: total,
    })
}

/// os.walk's order: a folder's files (sorted), then its folders (sorted, not hidden, links not followed).
fn walk(snap: &Path, dir: &Path, files: &mut Vec<MlxFile>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let (mut dirs, mut names) = (Vec::new(), Vec::new());
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() {
            if !name.starts_with('.') {
                dirs.push((name, entry.file_type().is_ok_and(|t| t.is_symlink())));
            }
        } else {
            names.push(name);
        }
    }
    names.sort();
    for name in names {
        let path = dir.join(&name);
        let rel = path
            .strip_prefix(snap)
            .unwrap_or(&path)
            .to_string_lossy()
            .into_owned();
        if !name.starts_with('.') && file_re().is_match(&rel) && path.is_file() {
            files.push(MlxFile {
                size: fs::metadata(&path).map_or(0, |m| m.len()),
                name: rel,
            });
        }
    }
    dirs.sort();
    for (name, link) in dirs {
        if !link {
            walk(snap, &dir.join(name), files);
        }
    }
}

fn file(path: &Path, range: Option<&str>, kind: &str) -> Result<Served, Fault> {
    let size = fs::metadata(path).map_err(|e| os_fault(e, path))?.len();
    let (mut start, mut end) = (0u64, size as i64 - 1);
    static R: OnceLock<Regex> = OnceLock::new();
    let ranged = re(&R, || r"bytes=(\d+)-(\d*)".to_owned()).captures(range.unwrap_or_default());
    if let Some(m) = &ranged {
        start = m[1].parse().unwrap_or(u64::MAX);
        end = if m[2].is_empty() {
            size as i64 - 1
        } else {
            m[2].parse::<i64>().unwrap_or(i64::MAX).min(size as i64 - 1)
        };
        if start as i64 > end {
            return Ok((
                416,
                heads(&[("Content-Range", format!("bytes */{size}"))]),
                Body::Nothing,
            ));
        }
    }
    let length = (end - start as i64 + 1).max(0) as u64;
    let mut h = heads(&[
        ("Content-Type", kind.to_owned()),
        ("Content-Length", length.to_string()),
        ("Accept-Ranges", "bytes".to_owned()),
    ]);
    if ranged.is_some() {
        h.insert("Content-Range".into(), format!("bytes {start}-{end}/{size}"));
    }
    Ok((
        if ranged.is_some() { 206 } else { 200 },
        h,
        Body::File(path.to_owned(), start, length),
    ))
}

fn json_body(status: u16, value: &impl Serialize) -> Served {
    let body = dumps(value, None);
    let h = heads(&[
        ("Content-Type", "application/json".into()),
        ("Content-Length", body.len().to_string()),
    ]);
    (status, h, Body::Bytes(body))
}

/// What a request it can't serve is answered: Ollama's own registry's shape, and its API's.
#[derive(Serialize)]
struct Refused<'a> {
    errors: [RefusedError<'a>; 1],
    error: &'a str,
}

#[derive(Serialize)]
struct RefusedError<'a> {
    code: &'static str,
    message: &'a str,
}

fn error_body(status: u16, text: &str) -> Served {
    let code = if status == 404 {
        "NOT_FOUND"
    } else {
        "UNSUPPORTED"
    };
    json_body(
        status,
        &Refused { errors: [RefusedError { code, message: text }], error: text },
    )
}

/// Whether a manifest of the model's (any tag) in Ollama's folder d names the blob.
fn named(d: &Path, ns: &str, model: &str, digest: &str) -> bool {
    let tags = MANIFESTS.iter().filter_map(|m| fs::read_dir(d.join(m).join(ns).join(model)).ok()).flatten();
    tags.filter_map(Result::ok).any(|tag| {
        read_kept::<Object<Manifest>>(&tag.path()).is_some_and(|Object(m)| {
            std::iter::once(m.config).chain(m.layers.into_iter().map(|l| l.0)).any(|l| l.digest.as_deref() == Some(digest))
        })
    })
}

fn lookup(path: &str, headers: &Heads) -> Result<Served, Fault> {
    let parts: Vec<&str> = path
        .split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .skip(1)
        .collect();
    let range = headers.get("range").map(String::as_str);
    if parts.first() == Some(&"v2")
        && parts.len() == 5
        && part().is_match(parts[1])
        && part().is_match(parts[2])
    {
        let (ns, model, kind, reference) = (parts[1], parts[2], parts[3], parts[4]);
        if kind == "manifests" && part().is_match(reference) {
            return match manifest(ns, model, reference) {
                Some((_, path)) => file(&path, None, MANIFEST_TYPE),
                None => Ok(error_body(
                    404,
                    &format!("no Ollama model {model}:{reference} here"),
                )),
            };
        }
        if kind == "blobs"
            && let Some(m) = digest_re().captures(reference)
        {
            for d in ollama_dirs() {
                let blob = d.join("blobs").join(format!("sha256-{}", &m[1]));
                if blob.is_file() && named(&d, ns, model, &format!("sha256:{}", &m[1])) {
                    if !path.contains('?') && range.is_none() {
                        let h = heads(&[
                            ("Location", format!("{path}?direct")),
                            ("Content-Length", "0".into()),
                        ]);
                        return Ok((307, h, Body::Nothing));
                    }
                    return file(&blob, range, "application/octet-stream");
                }
            }
            return Ok(error_body(
                404,
                &format!("no blob {reference} of {model} here"),
            ));
        }
    }
    if parts.len() >= 2 && parts[..2] == ["where", "ollama"] && matches!(parts.len(), 3 | 4) {
        return Ok(json_body(200, &ollama_where(&parts[2..].join("/"))?));
    }
    if parts.len() == 4 && parts[..2] == ["where", "mlx"] {
        return Ok(json_body(
            200,
            &mlx_where(&format!("{}/{}", parts[2], parts[3]))?,
        ));
    }
    if parts.first() == Some(&"mlx") && parts.len() >= 4 {
        let found = mlx_where(&format!("{}/{}", parts[1], parts[2]))?;
        let rel = parts[3..].join("/");
        let listed = found.files.iter().any(|f| f.name == rel);
        if file_re().is_match(&rel) && !rel.split('/').any(|p| p == "..") && listed {
            return file(&found.dir.join(&rel), range, "application/octet-stream");
        }
        return Ok(error_body(404, &format!("no file {rel} of {} here", found.repo)));
    }
    Ok(error_body(
        404,
        "not a model's file: /v2/..., /where/..., /mlx/...",
    ))
}

/// files: one of this machine's models' files, or where they are, sent back as it comes (on a thread of its own).
pub(crate) fn serve(name: &str, asked: wire::Files, tx: Sender) {
    let name = name.to_owned();
    tokio::task::spawn_blocking(move || {
        let req = asked.req.clone();
        let send = |m: Outgoing| tx.send(m.to_json()).is_ok();
        let data = |bytes: &[u8]| -> Outgoing {
            wire::InferData { req: req.clone(), data: Some(STANDARD.encode(bytes)), ..Default::default() }.into()
        };
        let path = asked.path.as_deref().unwrap_or_default();
        if !path.starts_with('/') || path.split('/').any(|p| p == "..") || path.contains('\\') {
            send(crate::server::failed(req, "not a model's file").into());
            return;
        }
        let headers: Heads = asked
            .headers
            .iter()
            .flatten()
            .map(|(k, v)| (k.to_lowercase(), v.clone()))
            .collect();
        let (status, h, body) = match lookup(path, &headers) {
            Ok(served) => served,
            Err(Fault::Value(e)) => error_body(404, &e),
            Err(Fault::Os(e)) => error_body(500, &e),
        };
        send(
            wire::InferHead {
                req: req.clone(),
                status: Some(i64::from(status).into()),
                headers: Some(h),
                ..Default::default()
            }
            .into(),
        );
        if asked.method.as_deref() != Some("HEAD") {
            match body {
                Body::Nothing => {}
                Body::Bytes(bytes) => {
                    if !send(data(&bytes)) {
                        return;
                    }
                }
                Body::File(path, start, length) => {
                    let read = || -> io::Result<bool> {
                        let mut f =
                            fs::File::open(&path).map_err(|e| crate::state::os_error(e, &path))?;
                        f.seek(SeekFrom::Start(start))?;
                        let (mut left, mut buf) = (length, vec![0; CHUNK]);
                        while left > 0 {
                            let n = f.read(&mut buf[..CHUNK.min(left as usize)])?;
                            if n == 0 {
                                break;
                            }
                            left -= n as u64;
                            if !send(data(&buf[..n])) {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    };
                    match read() {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(e) => {
                            send(crate::server::failed(req, format!("{name}: {e}")).into());
                            return;
                        }
                    }
                }
            }
        }
        send(wire::InferEnd { req, ..Default::default() }.into());
    });
}
// ---- here and on another host, and copied from one

/// What a model's files are kept by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Kind {
    Ollama,
    Mlx,
}

/// Where a model's files are, on this host or another.
#[derive(Serialize)]
pub(crate) enum Where {
    Ollama(OllamaWhere),
    Mlx(MlxWhere),
}

/// Another host in the mesh that has models.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Member {
    pub id: String,
    pub name: String,
}

/// The other hosts in the mesh that have models, as this host's process keeps them.
pub(crate) fn hosts() -> Vec<Member> {
    let kept = crate::providers::mesh_kept();
    let endpoints = kept.endpoints.into_iter().filter_map(|e| Some((e.host?, e.host_name)));
    let mut out: Vec<Member> = Vec::new();
    for (id, name) in endpoints.chain(kept.agents.into_iter().map(|a| (a.host, a.host_name))) {
        if !id.is_empty() && out.iter().all(|m| m.id != id) {
            let name = name.filter(|n| !n.is_empty()).unwrap_or_else(|| id.chars().take(8).collect());
            out.push(Member { id, name });
        }
    }
    out
}

/// Whether a host's name is this one's: none, "here", or its name or id in the mesh.
pub(crate) fn is_here(host: &str) -> bool {
    let me = crate::providers::mesh_kept().me.unwrap_or_default();
    ["", "here", "this machine"].iter().any(|n| host.eq_ignore_ascii_case(n))
        || [me.name, me.id].iter().any(|n| !n.is_empty() && host.eq_ignore_ascii_case(n))
}

/// A host by its id or its name; an error naming those there are, if it isn't one or two have the name.
pub(crate) fn member_of(host: &str) -> Result<Member, String> {
    pick(hosts(), host)
}

fn pick(all: Vec<Member>, host: &str) -> Result<Member, String> {
    if let Some(m) = all.iter().find(|m| m.id == host) {
        return Ok(m.clone());
    }
    let mut named = all.iter().filter(|m| m.name.eq_ignore_ascii_case(host));
    match (named.next(), named.next()) {
        (Some(m), None) => Ok(m.clone()),
        (Some(a), Some(b)) => Err(format!("two hosts are called {host}: name one by its id, {} or {}", a.id, b.id)),
        _ if all.is_empty() => Err(format!("no host {host:?} with models in the mesh (none is linked)")),
        _ => {
            let names: Vec<&str> = all.iter().map(|m| m.name.as_str()).collect();
            Err(format!("no host {host:?} with models in the mesh: there's {}", names.join(", ")))
        }
    }
}

/// The kinds a model may be looked for as.
fn kinds(kind: Option<Kind>) -> Vec<Kind> {
    kind.map_or_else(|| vec![Kind::Ollama, Kind::Mlx], |k| vec![k])
}

/// Where a model's files are on this host.
pub(crate) fn here(model: &str, kind: Option<Kind>) -> Result<Where, String> {
    first(kind, |k| {
        match k {
            Kind::Ollama => ollama_where(model).map(Where::Ollama),
            Kind::Mlx => mlx_where(model).map(Where::Mlx),
        }
        .map_err(|(Fault::Value(e) | Fault::Os(e))| e)
    })
}

/// Where a model's files are on another host.
pub(crate) fn there(member: &Member, model: &str, kind: Option<Kind>) -> Result<Where, String> {
    let id = &member.id;
    first(kind, |k| match k {
        Kind::Ollama if parse_name(model).is_some() => ask(id, &format!("/where/ollama/{model}")).and_then(|m: OllamaWhere| {
            if parse_name(&m.name) == parse_name(model) { Ok(Where::Ollama(m)) } else { Err(format!("asked for {model}, it answered with {}", m.name)) }
        }),
        Kind::Mlx if repo_re().is_match(model) => ask(id, &format!("/where/mlx/{model}")).and_then(|mut m: MlxWhere| {
            m.size = m.files.iter().map(|f| f.size).sum();
            if m.repo == model { Ok(Where::Mlx(m)) } else { Err(format!("asked for {model}, it answered with {}", m.repo)) }
        }),
        Kind::Ollama => Err(format!("{model} isn't an Ollama model's name")),
        Kind::Mlx => Err(format!("{model} isn't a Hugging Face repo (org/name)")),
    })
    .map_err(|e| format!("{}: {e}", member.name))
}

fn first(kind: Option<Kind>, look: impl Fn(Kind) -> Result<Where, String>) -> Result<Where, String> {
    let mut errors = Vec::new();
    for k in kinds(kind) {
        match look(k) {
            Ok(found) => return Ok(found),
            Err(e) => errors.push(e),
        }
    }
    Err(errors.join("; "))
}

/// The most a host is waited for to say where a model is, and to go quiet for as it sends one.
const ASK_WAIT: Duration = Duration::from_secs(60);
const QUIET: Duration = Duration::from_secs(600);

/// This host's way to the others: its proxy's address (up to /mesh) and key.
fn proxy() -> Result<(String, String), String> {
    let proxy = crate::providers::mesh_kept().proxy.unwrap_or_default();
    match (proxy.url, proxy.key) {
        (Some(url), Some(key)) => Ok((url.trim_end_matches("/mesh").to_owned(), key)),
        _ => Err("this host has no way to the others in the mesh now (none with models is linked)".into()),
    }
}

fn client(global: Option<Duration>) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(global)
        .timeout_recv_response(Some(QUIET))
        .timeout_per_read(Some(QUIET))
        .http_status_as_error(false)
        .proxy(None)
        .build()
        .new_agent()
}

/// A member's answer to a path of its model files, from byte start on.
fn get(member: &str, path: &str, start: u64, wait: Option<Duration>) -> Result<ureq::http::Response<ureq::Body>, String> {
    #[derive(Deserialize)]
    struct Said {
        error: String,
    }
    let (url, key) = proxy()?;
    let path = path.replace(' ', "%20");
    let mut req = client(wait).get(format!("{url}/files/{member}{path}")).header("Authorization", format!("Bearer {key}"));
    if start > 0 {
        req = req.header("Range", format!("bytes={start}-"));
    }
    let mut res = req.call().map_err(|e| crate::providers::reason(&e))?;
    if res.status().as_u16() < 400 {
        return Ok(res);
    }
    let status = res.status().as_u16();
    let body = res.body_mut().read_to_vec().unwrap_or_default();
    #[derive(Deserialize)]
    struct Refused {
        error: Message,
    }
    #[derive(Deserialize)]
    struct Message {
        message: String,
    }
    Err(serde_json::from_slice::<Said>(&body)
        .map(|s| s.error)
        .or_else(|_| serde_json::from_slice::<Refused>(&body).map(|r| r.error.message))
        .unwrap_or_else(|_| format!("HTTP {status}")))
}

fn ask<T: DeserializeOwned>(member: &str, path: &str) -> Result<T, String> {
    let mut res = get(member, path, 0, Some(ASK_WAIT))?;
    let body = res.body_mut().read_to_vec().map_err(|e| crate::providers::reason(&e))?;
    serde_json::from_slice(&body).map_err(|e| e.to_string())
}

/// The model and tag of an Ollama model that can be copied through the mesh: one of its library's.
pub(crate) fn copies(name: &str) -> Result<(String, String), String> {
    let (ns, model, tag) = parse_name(name).ok_or_else(|| format!("{name:?} isn't an Ollama model's name"))?;
    if ns == "library" {
        return Ok((model, tag));
    }
    Err(format!(
        "{name} isn't one of Ollama's library models: only those come through the mesh as yet (model_files says where its files are, to copy by hand)"
    ))
}

/// Another host's Ollama model pulled into this one's Ollama, by that Ollama (from the proxy, as a registry: each
/// blob checked as in any pull), then named as it's named there. Its name here. progress: its bytes so far.
pub(crate) fn ollama_fetch(member: &str, found: &OllamaWhere, progress: &dyn Fn(u64)) -> Result<String, String> {
    #[derive(Serialize)]
    struct Pull<'a> {
        model: &'a str,
        insecure: bool,
        stream: bool,
    }
    #[derive(Serialize)]
    struct Copy<'a> {
        source: &'a str,
        destination: &'a str,
    }
    let (model, tag) = copies(&found.name)?;
    let (proxy, key) = proxy()?;
    let url = crate::providers::ollama_url(&crate::models::settings());
    let here = format!("{model}:{tag}");
    let at = proxy.trim_start_matches("http://");
    let pulled = format!("{at}/{}/{model}:{tag}", crate::meshproxy::namespace(&key, member));
    let mut res = client(None)
        .post(format!("{url}/api/pull"))
        .send_json(Pull { model: &pulled, insecure: true, stream: true })
        .map_err(|e| format!("Ollama {}", crate::providers::unreachable(&url, &crate::providers::Fetch::Os(crate::providers::reason(&e)))))?;
    let ended = follow_pull(io::BufReader::new(res.body_mut().as_reader()), found.size, progress);
    let named = ended.and_then(|()| {
        let copy = Copy { source: &pulled, destination: &here };
        crate::providers::fetch::<crate::providers::Nothing>(&format!("{url}/api/copy"), Some(&copy), ASK_WAIT, None, None)
            .map_err(crate::modelsetup::why)
    });
    // (the name it was pulled by only: the copy keeps its blobs, and a pull cut short keeps what it had for the next)
    let _ = crate::modelsetup::delete(&url, &pulled);
    named.map(|_| here)
}

/// Ollama's pull followed to its end, its blobs' bytes so far said as they come; given up if it's of more than agreed.
fn follow_pull(lines: impl io::BufRead, agreed: u64, progress: &dyn Fn(u64)) -> Result<(), String> {
    let mut blobs: BTreeMap<String, (u64, u64)> = BTreeMap::new();
    let mut last = String::new();
    for line in lines.lines() {
        let line = line.map_err(|e| format!("Ollama's pull was cut short: {e}"))?;
        let Ok(said) = serde_json::from_str::<crate::modelsetup::Pulled>(&line) else { continue };
        if let Some(error) = said.error {
            return Err(format!("Ollama: {error}"));
        }
        if let (Some(digest), Some(total)) = (said.digest, said.total) {
            // (one blob after another, and not always how far a quick one got: one it's gone past is all there)
            for (other, (done, whole)) in &mut blobs {
                if *other != digest {
                    *done = *whole;
                }
            }
            let kept = blobs.entry(digest).or_default();
            *kept = (kept.0.max(said.completed.unwrap_or(0)), total);
            if blobs.values().fold(0u64, |n, (_, whole)| n.saturating_add(*whole)) > agreed {
                return Err("the other host sends more than it said: stopped".into());
            }
            progress(blobs.values().map(|(done, _)| done).sum());
        }
        last = said.status.unwrap_or(last);
    }
    if last == "success" { Ok(()) } else { Err(format!("Ollama's pull ended at {last:?}")) }
}

/// Another host's MLX model copied into this one's Hugging Face cache, file by file: each written aside
/// (<file>.part) and put in place once it's all there; one there already is kept, a part carried on from where it
/// stopped. Its folder here.
pub(crate) fn mlx_fetch(member: &str, found: &MlxWhere, progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
    let from = |name: &str, start: u64| {
        let res = get(member, &format!("/mlx/{}/{name}", found.repo), start, None)?;
        let whole = res.status().as_u16() != 206;
        Ok((whole, Box::new(res.into_body().into_reader()) as Box<dyn Read>))
    };
    mlx_put(&hf_hub(), found, &from, progress)
}

/// A file's bytes from one on, and whether it's the whole file all the same.
type From<'a> = &'a dyn Fn(&str, u64) -> Result<(bool, Box<dyn Read>), String>;

fn mlx_put(hub: &Path, found: &MlxWhere, from: From, progress: &dyn Fn(u64)) -> Result<PathBuf, String> {
    let said = |path: &Path| { let path = path.to_owned(); move |e: io::Error| os_text(&e, Some(&path)) };
    if !repo_re().is_match(&found.repo) || !part().is_match(&found.revision) {
        return Err(format!("{:?} at {:?} isn't a model to write here", found.repo, found.revision));
    }
    let root = hub.join(format!("models--{}", found.repo.replace('/', "--")));
    let snap = root.join("snapshots").join(&found.revision);
    let mut done = 0;
    // (config.json last: without it a folder isn't a model's, so one that's half there is never listed)
    let (last, first): (Vec<_>, Vec<_>) = found.files.iter().partition(|f| f.name == "config.json");
    for file in first.into_iter().chain(last) {
        if !file_re().is_match(&file.name) || file.name.split('/').any(|p| p == ".." || p == ".") {
            return Err(format!("{:?} isn't a file to write here", file.name));
        }
        let to = snap.join(&file.name);
        if fs::metadata(&to).is_ok_and(|m| m.is_file() && m.len() == file.size) {
            done += file.size;
            progress(done);
            continue;
        }
        let folder = to.parent().unwrap_or(&snap);
        fs::create_dir_all(folder).map_err(said(folder))?;
        let aside = PathBuf::from(format!("{}.part", to.display()));
        let had = fs::metadata(&aside).map_or(0, |m| m.len());
        let had = if had < file.size { had } else { 0 };
        let (whole, bytes) = from(&file.name, had)?;
        let mut at = if whole { 0 } else { had };
        // (no more of it than it's said to be, but for the byte that tells)
        let mut bytes = bytes.take(file.size - at + 1);
        let mut out = fs::OpenOptions::new().create(true).truncate(false).write(true).open(&aside).map_err(said(&aside))?;
        out.set_len(at).and_then(|()| out.seek(SeekFrom::Start(at))).map_err(said(&aside))?;
        let mut buf = vec![0; CHUNK];
        loop {
            let n = bytes.read(&mut buf).map_err(|e| format!("{} was cut short: {e}", file.name))?;
            if n == 0 {
                break;
            }
            at += n as u64;
            if at > file.size {
                return Err(format!("{} is more than the {} bytes it was said to be", file.name, file.size));
            }
            out.write_all(&buf[..n]).map_err(said(&aside))?;
            progress(done + at);
        }
        out.sync_all().map_err(said(&aside))?;
        if at != file.size {
            return Err(format!("{} came short ({at} of {} bytes)", file.name, file.size));
        }
        fs::rename(&aside, &to).map_err(said(&to))?;
        done += file.size;
    }
    // (refs/main names it, unless it names another that's here)
    let main = root.join("refs/main");
    if !main.is_file() || hub_snapshot(&root).is_none_or(|s| s == snap) {
        fs::create_dir_all(root.join("refs")).and_then(|()| fs::write(&main, &found.revision)).map_err(said(&main))?;
    }
    Ok(snap)
}

#[cfg(test)]
mod copy_tests {
    use super::*;

    #[test]
    fn a_manifests_files_are_read_whatever_else_it_holds() {
        let digests = |text: &str| -> Vec<Option<String>> {
            let Lenient(Object(m)) = serde_json::from_str::<Lenient<Object<Manifest>>>(text).unwrap();
            std::iter::once(m.config).chain(m.layers.into_iter().map(|l| l.0)).map(|l| l.digest).collect()
        };
        assert_eq!(
            digests(r#"{"schemaVersion":2,"config":{"digest":"a"},"layers":[{"digest":"b","size":1},7,["c"],{"digest":3}]}"#),
            [Some("a".into()), Some("b".into()), None]
        );
        assert_eq!(digests(r#"{"config":[],"layers":"x"}"#), [None]);
        assert_eq!(digests(r#"[{"digest":"a"}]"#), [None]);
    }
    use std::cell::{Cell, RefCell};

    const TINY: &[u8] = b"weights, all of them";

    fn tiny(files: &[(&str, u64)]) -> MlxWhere {
        MlxWhere {
            repo: "org/Tiny".into(),
            dir: "/elsewhere".into(),
            revision: "abc123".into(),
            files: files.iter().map(|(n, size)| MlxFile { name: (*n).into(), size: *size }).collect(),
            size: files.iter().map(|(_, s)| s).sum(),
        }
    }

    /// A host that sends its files, whole or from where it's asked, cut at most bytes.
    fn host(asked: &RefCell<Vec<(String, u64)>>, ranges: bool, most: usize) -> impl Fn(&str, u64) -> Result<(bool, Box<dyn Read>), String> {
        move |name, start| {
            asked.borrow_mut().push((name.to_owned(), start));
            let from = if ranges { start as usize } else { 0 };
            let bytes = TINY[from..].iter().copied().take(most).collect::<Vec<_>>();
            Ok((!ranges || start == 0, Box::new(io::Cursor::new(bytes)) as Box<dyn Read>))
        }
    }

    #[test]
    fn a_copy_cut_short_goes_on_from_where_it_stopped() {
        let hub = tempfile::tempdir().unwrap();
        let all = TINY.len() as u64;
        let model = tiny(&[("config.json", all), ("part/model.safetensors", all)]);
        let (asked, at) = (RefCell::new(vec![]), Cell::new(0));
        let progress = |n: u64| at.set(n);
        let short = mlx_put(hub.path(), &model, &host(&asked, true, 5), &progress).unwrap_err();
        assert!(short.contains("came short (5 of 20 bytes)"), "{short}");
        // (config.json last: what's half there isn't taken for a model)
        assert_eq!(asked.borrow()[..], [("part/model.safetensors".to_owned(), 0)]);
        let root = hub.path().join("models--org--Tiny");
        assert!(!root.join("refs/main").exists() && hub_snapshot(&root).is_none_or(|s| !s.join("config.json").exists()));
        let folder = mlx_put(hub.path(), &model, &host(&asked, true, 99), &progress).unwrap();
        assert_eq!(asked.borrow()[1..], [("part/model.safetensors".to_owned(), 5), ("config.json".to_owned(), 0)]);
        assert_eq!((fs::read(folder.join("config.json")).unwrap(), at.get()), (TINY.to_vec(), all * 2));
        assert_eq!(fs::read(folder.join("part/model.safetensors")).unwrap(), TINY);
        assert_eq!(hub_snapshot(&root).unwrap(), folder);
        // (all there: nothing asked for again)
        asked.borrow_mut().clear();
        mlx_put(hub.path(), &model, &host(&asked, true, 99), &progress).unwrap();
        assert!(asked.borrow().is_empty());
    }

    #[test]
    fn a_host_that_sends_the_whole_file_again_is_written_from_the_start() {
        let hub = tempfile::tempdir().unwrap();
        let model = tiny(&[("config.json", TINY.len() as u64)]);
        let asked = RefCell::new(vec![]);
        mlx_put(hub.path(), &model, &host(&asked, false, 7), &|_| ()).unwrap_err();
        let folder = mlx_put(hub.path(), &model, &host(&asked, false, 99), &|_| ()).unwrap();
        assert_eq!(fs::read(folder.join("config.json")).unwrap(), TINY);
    }

    #[test]
    fn a_file_longer_than_it_was_said_to_be_is_given_up() {
        let hub = tempfile::tempdir().unwrap();
        let model = tiny(&[("model.safetensors", 8)]);
        let asked = RefCell::new(vec![]);
        let long = mlx_put(hub.path(), &model, &host(&asked, true, 99), &|_| ()).unwrap_err();
        assert!(long.contains("more than the 8 bytes"), "{long}");
        let folder = hub.path().join("models--org--Tiny/snapshots/abc123");
        assert!(!folder.join("model.safetensors").exists());
        assert!(fs::metadata(folder.join("model.safetensors.part")).unwrap().len() <= 8);
    }

    #[test]
    fn nothing_is_written_outside_the_models_folder() {
        let hub = tempfile::tempdir().unwrap();
        let asked = RefCell::new(vec![]);
        for name in ["../escape", "a/../../escape", "/etc/escape"] {
            assert!(mlx_put(hub.path(), &tiny(&[(name, 1)]), &host(&asked, true, 99), &|_| ()).is_err(), "{name}");
        }
        for (repo, revision) in [("org/../x", "abc"), ("org/Tiny", "../../x"), ("org/Tiny", "..")] {
            let model = MlxWhere { repo: repo.into(), revision: revision.into(), ..tiny(&[("config.json", 1)]) };
            assert!(mlx_put(hub.path(), &model, &host(&asked, true, 99), &|_| ()).is_err(), "{repo} {revision}");
        }
        assert!(asked.borrow().is_empty() && fs::read_dir(hub.path()).unwrap().next().is_none());
    }

    #[test]
    fn a_model_is_found_in_either_of_ollamas_layouts() {
        let dir = tempfile::tempdir().unwrap();
        let write = |at: &str, digest: &str| {
            let path = dir.path().join(at);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, format!(r#"{{"config": {{}}, "layers": [{{"digest": "{digest}"}}]}}"#)).unwrap();
            path
        };
        let old = write("manifests/registry.ollama.ai/library/tiny/1b", "sha256:aa");
        let new = write("manifests-v2/ollama.com/library/tiny/2b", "sha256:bb");
        let find = |tag: &str| kept(dir.path(), "library", "tiny", tag);
        assert_eq!((find("1b"), find("2b"), find("3b")), (Some(old), Some(new), None));
        assert!(["sha256:aa", "sha256:bb"].iter().all(|d| named(dir.path(), "library", "tiny", d)));
        assert!(!named(dir.path(), "library", "tiny", "sha256:cc") && !named(dir.path(), "library", "other", "sha256:aa"));
        // (in both: what Ollama wrote last)
        let again = write("manifests-v2/ollama.com/library/tiny/1b", "sha256:dd");
        assert_eq!(find("1b"), Some(again));
    }

    #[test]
    fn a_pull_is_followed_to_its_end() {
        let said = RefCell::new(vec![]);
        let follow = |lines: &str| follow_pull(lines.as_bytes(), 1000, &|n| said.borrow_mut().push(n));
        let pull = [
            r#"{"status":"pulling manifest"}"#,
            r#"{"status":"pulling a","digest":"sha256:a","total":100,"completed":40}"#,
            r#"{"status":"pulling b","digest":"sha256:b","total":10}"#,
            r#"{"status":"pulling b","digest":"sha256:b","total":10,"completed":10}"#,
        ]
        .join("\n");
        assert_eq!(follow(&format!("{pull}\n{}", r#"{"status":"success"}"#)), Ok(()));
        assert_eq!(*said.borrow(), [40, 100, 110]);
        assert!(follow(&pull).unwrap_err().contains("ended at"));
        assert!(follow_pull(pull.as_bytes(), 109, &|_| ()).unwrap_err().contains("more than it said"));
        assert_eq!(follow(r#"{"error":"no space left"}"#), Err("Ollama: no space left".into()));
    }

    #[test]
    fn a_host_is_named_as_its_said() {
        let member = |id: &str, name: &str| Member { id: id.into(), name: name.into() };
        let all = || vec![member("m1", "Desk"), member("m2", "Loft"), member("m3", "loft")];
        assert_eq!(pick(all(), "desk"), Ok(member("m1", "Desk")));
        assert_eq!(pick(all(), "m3"), Ok(member("m3", "loft")));
        assert!(pick(all(), "Loft").unwrap_err().contains("m2 or m3"));
        assert!(pick(all(), "Attic").unwrap_err().contains("Desk, Loft"));
        assert!(pick(vec![], "Desk").unwrap_err().contains("none is linked"));
    }
}
