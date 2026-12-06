//! A model's files here, served read-only to another host in the mesh (mesh.Mesh.files with baudelib/modelfiles.py's
//! serve): an HTTP-like request on the wire, answered as infer_head, then infer_data chunks, then infer_end.
//!
//! Paths served:
//!   /v2/<namespace>/<model>/manifests/<tag>       an Ollama model's manifest (registry.ollama.ai's)
//!   /v2/<namespace>/<model>/blobs/sha256:<hex>    one of its blobs (a Range of it; first sent on to itself)
//!   /where/ollama/<name>                          where an Ollama model's files are here (JSON)
//!   /where/mlx/<org>/<repo>                       where an MLX model's are (JSON)
//!   /mlx/<org>/<repo>/<file>                      one of an MLX model's files
//! Nothing else.

use std::{
    env, fs,
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::OnceLock,
};

use base64::{Engine, engine::general_purpose::STANDARD};
use regex::Regex;
use serde_json::{Map, Value, json};

use crate::{
    atomic::dumps,
    server::Sender,
    state::{expand, os_text, read_json, xdg},
};

const REGISTRY: &str = "registry.ollama.ai";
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

/// Why a path wasn't served: ValueError (404) or OSError (500), as modelfiles.serve's excepts.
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

type Served = (u16, Map<String, Value>, Body);

fn heads(pairs: &[(&str, String)]) -> Map<String, Value> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_owned(), json!(v)))
        .collect()
}

/// Where Ollama may keep its models here: OLLAMA_MODELS, settings.json's ollama_models, then the usual places.
fn ollama_dirs() -> Vec<PathBuf> {
    let mut out: Vec<String> = Vec::new();
    if let Ok(dir) = env::var("OLLAMA_MODELS")
        && !dir.is_empty()
    {
        out.push(dir);
    }
    let settings = read_json(&xdg("XDG_CONFIG_HOME", ".config").join("baude/settings.json"));
    if let Some(dir) = settings
        .as_ref()
        .and_then(|s| s["ollama_models"].as_str())
        .filter(|d| !d.is_empty())
    {
        out.push(dir.to_owned());
    }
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
    ollama_dirs().into_iter().find_map(|d| {
        let path = d
            .join("manifests")
            .join(REGISTRY)
            .join(ns)
            .join(model)
            .join(tag);
        path.is_file().then_some((d, path))
    })
}

fn joined(dirs: &[PathBuf]) -> String {
    dirs.iter()
        .map(|d| d.display().to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

fn ollama_where(name: &str) -> Result<Value, Fault> {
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
    let manifest: Value = serde_json::from_str(&text).map_err(|e| Fault::Value(format!("{e}")))?;
    let mut blobs = Vec::new();
    let layers = std::iter::once(manifest.get("config").cloned().unwrap_or(json!({})))
        .chain(manifest["layers"].as_array().cloned().unwrap_or_default());
    let mut total = 0;
    for layer in layers {
        let digest = match &layer["digest"] {
            Value::String(s) => s.clone(),
            Value::Null => String::new(),
            other => crate::wording::plain(other),
        };
        if let Some(m) = digest_re().captures(&digest) {
            let p = d.join("blobs").join(format!("sha256-{}", &m[1]));
            let size = fs::metadata(&p).ok().map(|m| m.len());
            total += size.unwrap_or(0);
            blobs.push(json!({"digest": format!("sha256:{}", &m[1]), "path": p, "size": size}));
        }
    }
    let shown = if ns == "library" {
        format!("{model}:{tag}")
    } else {
        format!("{ns}/{model}:{tag}")
    };
    Ok(json!({"name": shown, "dir": d, "manifest": path, "blobs": blobs, "size": total}))
}

fn hf_hub() -> PathBuf {
    if let Ok(dir) = env::var("HF_HUB_CACHE")
        && !dir.is_empty()
    {
        return PathBuf::from(dir);
    }
    match env::var("HF_HOME") {
        Ok(home) if !home.is_empty() => PathBuf::from(home),
        _ => xdg("XDG_CACHE_HOME", ".cache").join("huggingface"),
    }
    .join("hub")
}

/// The snapshot refs/main names, else the newest; None if none (models.hub_snapshot).
fn hub_snapshot(path: &Path) -> Option<PathBuf> {
    let snap = match fs::read_to_string(path.join("refs/main")) {
        Ok(rev) => Some(path.join("snapshots").join(rev.trim())),
        Err(_) => fs::read_dir(path.join("snapshots"))
            .ok()?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| {
                !p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .starts_with('.')
                    && p.is_dir()
            })
            .max_by_key(|p| fs::metadata(p).and_then(|m| m.modified()).ok()),
    };
    snap.filter(|s| s.is_dir())
}

fn mlx_where(repo: &str) -> Result<Value, Fault> {
    if !repo_re().is_match(repo) {
        return Err(Fault::Value(format!(
            "{} isn't a Hugging Face repo (org/name)",
            crate::procs::py_repr(repo)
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
    let total: u64 = files
        .iter()
        .map(|f: &Value| f["size"].as_u64().unwrap_or(0))
        .sum();
    let revision = snap
        .file_name()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    Ok(json!({"repo": repo, "dir": snap, "revision": revision, "files": files, "size": total}))
}

/// os.walk's order: a folder's files (sorted), then its folders (sorted, not hidden, links not followed).
fn walk(snap: &Path, dir: &Path, files: &mut Vec<Value>) {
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
            files.push(json!({"name": rel, "size": fs::metadata(&path).map_or(0, |m| m.len())}));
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
        h.insert(
            "Content-Range".into(),
            json!(format!("bytes {start}-{end}/{size}")),
        );
    }
    Ok((
        if ranged.is_some() { 206 } else { 200 },
        h,
        Body::File(path.to_owned(), start, length),
    ))
}

fn json_body(status: u16, value: &Value) -> Served {
    let body = dumps(value, None);
    let h = heads(&[
        ("Content-Type", "application/json".into()),
        ("Content-Length", body.len().to_string()),
    ]);
    (status, h, Body::Bytes(body))
}

fn error_body(status: u16, text: &str) -> Served {
    let code = if status == 404 {
        "NOT_FOUND"
    } else {
        "UNSUPPORTED"
    };
    json_body(
        status,
        &json!({"errors": [{"code": code, "message": text}], "error": text}),
    )
}

/// Whether a manifest of the model's (any tag) in Ollama's folder d names the blob.
fn named(d: &Path, ns: &str, model: &str, digest: &str) -> bool {
    let root = d.join("manifests").join(REGISTRY).join(ns).join(model);
    let Ok(tags) = fs::read_dir(&root) else {
        return false;
    };
    tags.filter_map(Result::ok).any(|tag| {
        read_json(&tag.path()).is_some_and(|m| {
            std::iter::once(m.get("config").cloned().unwrap_or(json!({})))
                .chain(m["layers"].as_array().cloned().unwrap_or_default())
                .any(|x| x["digest"] == digest)
        })
    })
}

fn lookup(path: &str, headers: &Map<String, Value>) -> Result<Served, Fault> {
    let parts: Vec<&str> = path
        .split('?')
        .next()
        .unwrap_or_default()
        .split('/')
        .skip(1)
        .collect();
    let range = headers.get("range").and_then(Value::as_str);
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
        let listed = found["files"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|f| f["name"] == rel.as_str());
        if file_re().is_match(&rel) && !rel.split('/').any(|p| p == "..") && listed {
            let dir = PathBuf::from(found["dir"].as_str().unwrap_or_default());
            return file(&dir.join(&rel), range, "application/octet-stream");
        }
        let repo = found["repo"].as_str().unwrap_or_default();
        return Ok(error_body(404, &format!("no file {rel} of {repo} here")));
    }
    Ok(error_body(
        404,
        "not a model's file: /v2/..., /where/..., /mlx/...",
    ))
}

/// A wire message as Python's {"op", "req", **fields} orders it.
fn message(op: &str, req: &Value, fields: Value) -> Value {
    let mut out = Map::new();
    out.insert("op".into(), json!(op));
    out.insert("req".into(), req.clone());
    if let Value::Object(fields) = fields {
        out.extend(fields);
    }
    Value::Object(out)
}

/// files: one of this machine's models' files, or where they are, sent back as it comes (on a thread of its own).
pub(crate) fn serve(name: &str, msg: &Value, tx: Sender) {
    let (msg, name) = (msg.clone(), name.to_owned());
    tokio::task::spawn_blocking(move || {
        let req = msg["req"].clone();
        let send = |op: &str, fields: Value| tx.send(message(op, &req, fields)).is_ok();
        let path = msg["path"].as_str().unwrap_or_default();
        if !msg["path"].is_string()
            || !path.starts_with('/')
            || path.split('/').any(|p| p == "..")
            || path.contains('\\')
        {
            send("error", json!({"error": "not a model's file"}));
            return;
        }
        let headers: Map<String, Value> = msg["headers"]
            .as_object()
            .into_iter()
            .flatten()
            .map(|(k, v)| (k.to_lowercase(), json!(crate::wording::plain(v))))
            .collect();
        let (status, h, body) = match lookup(path, &headers) {
            Ok(served) => served,
            Err(Fault::Value(e)) => error_body(404, &e),
            Err(Fault::Os(e)) => error_body(500, &e),
        };
        send("infer_head", json!({"status": status, "headers": h}));
        if msg["method"] != "HEAD" {
            match body {
                Body::Nothing => {}
                Body::Bytes(bytes) => {
                    if !send("infer_data", json!({"data": STANDARD.encode(bytes)})) {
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
                            if !send("infer_data", json!({"data": STANDARD.encode(&buf[..n])})) {
                                return Ok(false);
                            }
                        }
                        Ok(true)
                    };
                    match read() {
                        Ok(true) => {}
                        Ok(false) => return,
                        Err(e) => {
                            send("error", json!({"error": format!("{name}: {e}")}));
                            return;
                        }
                    }
                }
            }
        }
        send("infer_end", json!({}));
    });
}
