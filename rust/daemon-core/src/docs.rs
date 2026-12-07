//! A Bot's docs (Python's serverrun bot_docs, bot_memory, docs_folder and version_docs, and docsreview): a folder of
//! UTF-8 pages under its own folder (docs/), its memory their Home (docs/Home.md), kept in the folder's git history,
//! and what its person's accepted of each (docs.seen.json; memory.seen.md for Home), its changes shown against them.
//! The Shared notebook's laid out and answered the same way (its folder state_dir/shared: bot_dir).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

use serde_json::{Map, Value, json};

use crate::{atomic, state::bot_dir, wording::say};

/// A Bot's memory: its docs' Home.
pub(crate) const MEMORY: &str = "Home.md";
const OLD_MEMORY: &str = "memory.md";
const MAX_BYTES: usize = 1 << 20;

/// An error as Python's str(e) of it says it: a ValueError's words, an OSError's errno line.
pub(crate) type Said = String;

/// Bots' docs worked on one at a time (their files and git), as Python's host lock had them; never the host's own.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(crate) fn one_at_a_time<T>(work: impl FnOnce() -> T) -> T {
    let _held = ONE_AT_A_TIME
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    work()
}

fn os(e: &io::Error, path: &Path) -> Said {
    crate::state::os_text(e, Some(path))
}

fn write(path: &Path, text: &str, mode: Option<u32>) -> Result<(), Said> {
    atomic::write(
        path,
        text.as_bytes(),
        atomic::Options {
            mode,
            strict: true,
            ..atomic::Options::default()
        },
    )
    .map(|_| ())
    .map_err(|e| os(&e, path))
}

fn text_at(path: &Path) -> Result<Option<String>, Said> {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| undecoded(&e)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(os(&e, path)),
    }
}

/// What Python's generic handler answers for one of these raised (memory on a chat lets them through to it, as
/// `{type}: {text}`): its OSError subclass by errno, UnicodeDecodeError, ValueError for the docs' own refusals, and
/// OSError for git's failures (version_docs raises its stderr as one).
pub(crate) fn raised(said: &str) -> String {
    const VALUE_ERRORS: &[&str] = &[
        "Bot docs cannot be a link",
        "invalid Bot doc path",
        "Bot doc path leaves docs",
        "Bot doc cannot be a link",
        "Bot doc text must be at most 1 MiB",
    ];
    let kind = if let Some(code) = said
        .strip_prefix("[Errno ")
        .and_then(|r| r.split(']').next()?.parse::<i32>().ok())
    {
        crate::state::os_error_name(&io::Error::from_raw_os_error(code))
    } else if said.starts_with("'utf-8' codec can't decode") {
        "UnicodeDecodeError"
    } else if VALUE_ERRORS.contains(&said)
        || said == crate::wording::say("host_errors.not_a_bot", &[])
    {
        "ValueError"
    } else {
        "OSError"
    };
    format!("{kind}: {said}")
}

/// What Python's UnicodeDecodeError says of a page that isn't UTF-8.
fn undecoded(e: &std::string::FromUtf8Error) -> Said {
    let at = e.utf8_error().valid_up_to();
    let byte = e.as_bytes().get(at).copied().unwrap_or_default();
    format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: invalid start byte")
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
}

/// A page's path in docs, or why it can't be one (empty, `.` or `..` parts, a backslash, leaving docs, a link).
pub(crate) fn doc_path(docs: &Path, name: &Value) -> Result<PathBuf, Said> {
    let Some(name) = name.as_str().filter(|n| {
        !n.is_empty() && !n.contains('\\') && !n.split('/').any(|p| matches!(p, "" | "." | ".."))
    }) else {
        return Err("invalid Bot doc path".into());
    };
    let path = docs.join(name);
    if !resolve(&path).starts_with(resolve(docs)) {
        return Err("Bot doc path leaves docs".into());
    }
    if is_link(&path) {
        return Err("Bot doc cannot be a link".into());
    }
    Ok(path)
}

/// Path.resolve() (not strict): as much of it as is there with its links followed, the rest as it's written.
fn resolve(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut at = path.to_path_buf();
    loop {
        if let Ok(real) = fs::canonicalize(&at) {
            return rest.into_iter().rev().fold(real, |p, part| p.join(part));
        }
        match (at.file_name().map(ToOwned::to_owned), at.parent()) {
            (Some(name), Some(parent)) => {
                rest.push(name);
                at = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn write_doc(path: &Path, text: &Value) -> Result<(), Said> {
    match text.as_str().filter(|t| t.len() <= MAX_BYTES) {
        Some(text) => write(path, text, Some(0o600)),
        None => Err("Bot doc text must be at most 1 MiB".into()),
    }
}

/// A memory where it was (old) folded into Home and taken away; whether it was.
fn fold_memory(old: &Path, home: &Path) -> Result<bool, Said> {
    if !old.symlink_metadata().is_ok_and(|m| m.is_file()) || is_link(home) {
        return Ok(false);
    }
    let text = text_at(old)?.unwrap_or_default();
    let kept = text_at(home)?.unwrap_or_default();
    let (t, k) = (baude_wire::py::strip(&text), baude_wire::py::strip(&kept));
    if !k.is_empty() && !t.is_empty() && k != t {
        write(
            home,
            &format!("{}\n\n{kept}", text.trim_end_matches('\n')),
            Some(0o600),
        )?;
    } else if k.is_empty() {
        write(home, &text, Some(0o600))?;
    }
    fs::remove_file(old).map_err(|e| os(&e, old))?;
    let snapshot = home
        .parent()
        .and_then(Path::parent)
        .map(|f| f.join("docs.seen.json"));
    if let Some(snapshot) = snapshot
        && !is_link(&snapshot)
        && let Some(Value::Object(seen)) = crate::state::read_json(&snapshot)
        && (seen.contains_key(MEMORY) || seen.contains_key(OLD_MEMORY))
    {
        let kept: Map<String, Value> = seen
            .into_iter()
            .filter(|(k, _)| k != MEMORY && k != OLD_MEMORY)
            .collect();
        save_seen(&snapshot, &kept)?;
    }
    Ok(true)
}

fn save_seen(snapshot: &Path, seen: &Map<String, Value>) -> Result<(), Said> {
    let text = baude_wire::py::dumps_unicode(&Value::Object(seen.clone()));
    write(snapshot, &text, Some(0o600))
}

/// A Bot's docs folder, made if it isn't there, a memory left where it was folded into Home.
pub(crate) fn docs_folder(folder: &Path) -> Result<PathBuf, Said> {
    let docs = folder.join("docs");
    if is_link(&docs) {
        return Err("Bot docs cannot be a link".into());
    }
    crate::state::mkdir(&docs).map_err(|e| os(&e, &docs))?;
    let home = docs.join(MEMORY);
    let folded = [
        fold_memory(&docs.join(OLD_MEMORY), &home)?,
        fold_memory(&folder.join(OLD_MEMORY), &home)?,
    ];
    if home.symlink_metadata().is_err() {
        let _ = atomic::write(&home, b"", atomic::Options::default());
    }
    if folded.contains(&true) {
        version(folder)?;
    }
    Ok(docs)
}

static VERSIONED: Mutex<Option<HashMap<PathBuf, Vec<String>>>> = Mutex::new(None);

/// What a Bot folder's docs are now, cheaply (each file's and folder's path, size and mtime); None if they can't be
/// walked.
fn stamp(folder: &Path) -> Option<Vec<String>> {
    fn walk(root: &Path, out: &mut Vec<String>) -> io::Result<()> {
        let st = fs::symlink_metadata(root)?;
        out.push(format!(
            "{}\0\0{}\0{}",
            root.display(),
            st.len(),
            st.mtime() as i128 * 1_000_000_000 + st.mtime_nsec() as i128
        ));
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            if entry.file_type()?.is_dir() {
                dirs.push(entry.path());
            } else {
                files.push(entry.path());
            }
        }
        files.sort();
        for f in files {
            let st = fs::symlink_metadata(&f)?;
            out.push(format!(
                "{}\0{}\0{}",
                f.display(),
                st.len(),
                st.mtime() as i128 * 1_000_000_000 + st.mtime_nsec() as i128
            ));
        }
        dirs.sort();
        for d in dirs {
            walk(&d, out)?;
        }
        Ok(())
    }
    let docs = folder.join("docs");
    if !docs.is_dir() {
        return None;
    }
    let mut out = Vec::new();
    walk(&docs, &mut out).ok()?;
    Some(out)
}

/// Docs kept in the Bot folder's git history; git run only when they aren't as they were when last kept.
pub(crate) fn version(folder: &Path) -> Result<(), Said> {
    let has_git = folder.join(".git").is_dir();
    let mut now_stamp = if has_git { stamp(folder) } else { None };
    if let Some(s) = &now_stamp
        && VERSIONED
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|v| v.get(folder))
            == Some(s)
    {
        return Ok(());
    }
    let git = |args: &[&str]| {
        Command::new("git")
            .arg("-C")
            .arg(folder)
            .args(args)
            .output()
    };
    let fail = |out: std::process::Output| String::from_utf8_lossy(&out.stderr).into_owned();
    let check = |args: &[&str]| -> Result<(), Said> {
        let out = git(args).map_err(|e| os(&e, Path::new("git")))?;
        if out.status.success() {
            Ok(())
        } else {
            Err(fail(out))
        }
    };
    if !has_git {
        check(&["init", "-q"])?;
        now_stamp = stamp(folder);
    }
    check(&["add", "-A", "--", "docs"])?;
    let changed = git(&["diff", "--cached", "--quiet", "--", "docs"])
        .map_err(|e| os(&e, Path::new("git")))?;
    match changed.status.code() {
        Some(0) => {}
        Some(1) => check(&[
            "-c",
            "user.name=Baude",
            "-c",
            "user.email=baude@localhost",
            "commit",
            "-q",
            "-m",
            "Update Bot docs",
            "--only",
            "--",
            "docs",
        ])?,
        _ => return Err(fail(changed)),
    }
    if let Some(s) = now_stamp {
        VERSIONED
            .lock()
            .unwrap()
            .get_or_insert_with(HashMap::new)
            .insert(folder.to_path_buf(), s);
    }
    Ok(())
}

/// The pages under docs, as a walk top-down has them (each folder's folders sorted, then its files sorted, then
/// each folder's own): (path from docs with /, is it a folder). Links left out.
fn walk(docs: &Path, files_only: bool) -> Vec<(String, bool)> {
    fn go(docs: &Path, root: &Path, files_only: bool, out: &mut Vec<(String, bool)>) {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for entry in fs::read_dir(root).into_iter().flatten().flatten() {
            let path = entry.path();
            if is_link(&path) {
                continue;
            }
            if path.is_dir() {
                dirs.push(path);
            } else {
                files.push(path);
            }
        }
        dirs.sort();
        files.sort();
        let rel = |p: &Path| {
            p.strip_prefix(docs)
                .unwrap_or(p)
                .to_string_lossy()
                .into_owned()
        };
        if !files_only {
            out.extend(dirs.iter().map(|d| (rel(d), true)));
        }
        out.extend(files.iter().map(|f| (rel(f), false)));
        for d in &dirs {
            go(docs, d, files_only, out);
        }
    }
    let mut out = Vec::new();
    go(docs, docs, files_only, &mut out);
    out
}

/// The Shared notebook's pages as Shared._local lists them: files only, not hidden.
pub(crate) fn local_list(docs: &Path) -> Vec<String> {
    walk(docs, true)
        .into_iter()
        .map(|(p, _)| p)
        .filter(|p| !p.rsplit('/').next().unwrap_or(p).starts_with('.'))
        .collect()
}

/// A page's text as Shared._local reads it ("" if it isn't there).
pub(crate) fn local_read(docs: &Path, path: &str) -> Result<String, Said> {
    let at = doc_path(docs, &json!(path))?;
    Ok(text_at(&at)?.unwrap_or_default())
}

/// The current pages and their accepted copies (docsreview.Review). An unambiguous rename keeps its page as one
/// change.
/// A Bot's docs reviewed from as they are now (docsreview.Review(docs), as a chat's made a Bot: docs.seen.json made
/// if there's none).
pub(crate) fn reviewed_from_now(docs: &Path) -> Result<(), Said> {
    Review::new(docs).map(|_| ())
}

struct Review {
    docs: PathBuf,
    snapshot: PathBuf,
    current: BTreeMap<String, String>,
    skipped: BTreeSet<String>,
    seen: Map<String, Value>,
    moves: BTreeMap<String, String>,
    moved_from: BTreeSet<String>,
}

impl Review {
    fn new(docs: &Path) -> Result<Self, Said> {
        let mut current = BTreeMap::new();
        let mut skipped = BTreeSet::new();
        for (name, _) in walk(docs, true) {
            let path = docs.join(&name);
            if name == MEMORY || name == OLD_MEMORY || !name.ends_with(".md") || !path.is_file() {
                continue;
            }
            match fs::metadata(&path) {
                Ok(st) if st.len() as usize > MAX_BYTES => {
                    skipped.insert(name);
                }
                Ok(_) => match fs::read(&path).map(String::from_utf8) {
                    Ok(Ok(text)) => {
                        current.insert(name, text);
                    }
                    Ok(Err(_)) => {
                        skipped.insert(name);
                    }
                    Err(_) => {}
                },
                Err(_) => {}
            }
        }
        let snapshot = docs.parent().unwrap_or(docs).join("docs.seen.json");
        if is_link(&snapshot) {
            return Err("Bot docs snapshot cannot be a link".into());
        }
        let mut review = Self {
            docs: docs.to_path_buf(),
            snapshot,
            current,
            skipped,
            seen: Map::new(),
            moves: BTreeMap::new(),
            moved_from: BTreeSet::new(),
        };
        match fs::read(&review.snapshot) {
            Ok(bytes) => {
                review.seen = serde_json::from_slice::<Value>(&bytes)
                    .ok()
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                review.seen = review
                    .current
                    .iter()
                    .map(|(k, v)| (k.clone(), json!(v)))
                    .collect();
                review.save()?;
            }
            Err(e) => return Err(os(&e, &review.snapshot)),
        }
        let mut old_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut new_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, text) in &review.seen {
            if !review.current.contains_key(name) && !review.skipped.contains(name) {
                old_paths
                    .entry(baude_wire::py::py_str(text))
                    .or_default()
                    .push(name.clone());
            }
        }
        for (name, text) in &review.current {
            if !review.seen.contains_key(name) {
                new_paths
                    .entry(text.clone())
                    .or_default()
                    .push(name.clone());
            }
        }
        for (text, paths) in &new_paths {
            if let Some(olds) = old_paths.get(text)
                && paths.len() == 1
                && olds.len() == 1
            {
                review.moves.insert(paths[0].clone(), olds[0].clone());
            }
        }
        review.moved_from = review.moves.values().cloned().collect();
        Ok(review)
    }

    fn save(&self) -> Result<(), Said> {
        save_seen(&self.snapshot, &self.seen)
    }

    fn seen_of(&self, name: &str) -> Option<String> {
        self.seen.get(name).map(baude_wire::py::py_str)
    }

    fn changes(&self) -> Result<Value, Said> {
        let mut out = Map::new();
        let names: BTreeSet<&String> = self.current.keys().chain(self.seen.keys()).collect();
        for name in names {
            if self.moved_from.contains(name) || self.skipped.contains(name) {
                continue;
            }
            let kind = if self.moves.contains_key(name) {
                "moved"
            } else if !self.seen.contains_key(name) {
                "added"
            } else if !self.current.contains_key(name) {
                "removed"
            } else if Some(&self.current[name]) != self.seen_of(name).as_ref() {
                "edited"
            } else {
                continue;
            };
            out.insert(name.clone(), json!(kind));
        }
        let memory = text_at(&self.docs.join(MEMORY))?;
        let seen = text_at(
            &self
                .docs
                .parent()
                .unwrap_or(&self.docs)
                .join("memory.seen.md"),
        )?;
        if seen.is_some() && memory != seen {
            out.insert(MEMORY.into(), json!("edited"));
        }
        Ok(Value::Object(out))
    }

    fn read(&self, name: &str, path: &Path) -> Result<Value, Said> {
        let source = self.moves.get(name).cloned();
        let text = text_at(path)?;
        let seen = self.seen_of(source.as_deref().unwrap_or(name));
        if self.skipped.contains(name) {
            return Ok(json!({"path": name, "text": text.unwrap_or_default()}));
        }
        let kind = if source.is_some() {
            json!("moved")
        } else if text.is_none() && seen.is_some() {
            json!("removed")
        } else if text.is_some() && seen.is_none() {
            json!("added")
        } else if text != seen {
            json!("edited")
        } else {
            Value::Null
        };
        let encoded = baude_wire::py::dumps(&json!([
            name,
            text,
            seen,
            source,
            self.moved_from.contains(name)
        ]));
        let revision =
            hex::encode(ring::digest::digest(&ring::digest::SHA256, encoded.as_bytes()).as_ref());
        Ok(
            json!({"path": name, "text": text.unwrap_or_default(), "seen": seen.unwrap_or_default(),
                  "change": kind, "from": source, "revision": revision}),
        )
    }

    fn decide(mut self, msg: &Value, name: &str, path: &Path) -> Result<Value, Said> {
        let before = self.read(name, path)?;
        let changed = || say("host_errors.doc_changed", &[]);
        if !crate::state::truthy(&msg["revision"])
            || msg["revision"] != before["revision"]
            || self.moved_from.contains(name)
        {
            return Err(changed());
        }
        let kind = before["change"].as_str().map(str::to_owned);
        let decision = &msg["decision"];
        let source = before["from"].as_str().map(str::to_owned);
        match (decision.as_bool(), kind.as_deref()) {
            (Some(yes), Some("added")) => {
                if yes {
                    self.seen.insert(name.into(), before["text"].clone());
                } else {
                    fs::remove_file(path).map_err(|e| os(&e, path))?;
                }
            }
            (Some(yes), Some("removed")) => {
                if yes {
                    self.seen.shift_remove(name);
                } else {
                    write_doc(path, &before["seen"])?;
                }
            }
            (Some(yes), Some("moved")) => {
                let source = source.unwrap_or_default();
                if yes {
                    let was = self.seen.shift_remove(&source).unwrap_or(Value::Null);
                    self.seen.insert(name.into(), was);
                } else {
                    let old_path = doc_path(&self.docs, &json!(source))?;
                    if let Some(parent) = old_path.parent() {
                        fs::create_dir_all(parent).map_err(|e| os(&e, parent))?;
                    }
                    if old_path.symlink_metadata().is_ok() {
                        return Err(changed());
                    }
                    fs::rename(path, &old_path).map_err(|e| os(&e, path))?;
                }
            }
            (_, None | Some("edited")) => {
                let Some(seen) = msg["seen"].as_str().filter(|s| s.len() <= MAX_BYTES) else {
                    return Err("Bot doc text must be at most 1 MiB".into());
                };
                if msg["text"] != before["text"] || !path.is_file() {
                    write_doc(path, &msg["text"])?;
                }
                self.seen.insert(name.into(), json!(seen));
            }
            _ => return Err(changed()),
        }
        self.save()?;
        Review::new(&self.docs)?.read(name, path)
    }
}

/// bot_docs on a Bot's (or the Shared notebook's) docs: its tree listed, or a page read, written or reviewed.
pub(crate) fn bot_docs(dir: &Path, meta: &Value, msg: &Value) -> Result<Value, Said> {
    if !meta["bot"].is_object() {
        return Err(say("host_errors.not_a_bot", &[]));
    }
    let folder = bot_dir(dir, meta);
    let docs = docs_folder(&folder)?;
    let action = msg["action"].as_str().unwrap_or_default();
    if action == "list" {
        version(&folder)?;
        let entries: Vec<Value> = walk(&docs, false)
            .into_iter()
            .map(|(path, directory)| json!({"path": path, "directory": directory}))
            .collect();
        let mut out = json!({"entries": entries});
        if crate::state::truthy(&msg["review"]) {
            out["changes"] = Review::new(&docs)?.changes()?;
        }
        return Ok(out);
    }
    if !matches!(action, "read" | "write" | "review") {
        return Err("unknown Bot docs action".into());
    }
    let path = doc_path(&docs, &msg["path"])?;
    let name = msg["path"].as_str().unwrap_or_default();
    if name.ends_with(".md") && name != MEMORY {
        if action == "review" {
            let reviewed = Review::new(&docs)?.decide(msg, name, &path)?;
            version(&folder)?;
            return Ok(reviewed);
        }
        if action == "read" && crate::state::truthy(&msg["review"]) {
            version(&folder)?;
            return Review::new(&docs)?.read(name, &path);
        }
    }
    if action == "review" {
        return Err("invalid Bot doc path".into());
    }
    if action == "write" {
        write_doc(&path, &msg["text"])?;
    }
    version(&folder)?;
    let text = match fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|e| undecoded(&e))?,
        Err(e) => return Err(os(&e, &path)),
    };
    Ok(json!({"path": name, "text": text}))
}

fn mtime(path: &Path) -> Value {
    fs::metadata(path).ok().map_or(Value::Null, |st| {
        json!(st.mtime() as i128 * 1_000_000_000 + st.mtime_nsec() as i128)
    })
}

/// A Bot's memory as it is: {text, seen, mtime, path}; seen made as the memory is if there's none.
fn memory_now(path: &Path, seen_path: &Path) -> Result<Value, Said> {
    let text = text_at(path)?.unwrap_or_default();
    let seen = match text_at(seen_path)? {
        Some(seen) => seen,
        None => {
            if seen_path.parent().is_some_and(Path::is_dir) {
                write(seen_path, &text, None)?;
            }
            text.clone()
        }
    };
    Ok(json!({"text": text, "seen": seen, "mtime": mtime(path), "path": path}))
}

/// A Bot's memory (bot_memory): read, or text written (and seen with it); with base_mtime, only if Home's still that.
/// (its fields, and why it was refused, if it was: the memory as the Bot left it).
pub(crate) fn memory(dir: &Path, meta: &Value, msg: &Value) -> Result<(Value, Option<Said>), Said> {
    if !meta["bot"].is_object() {
        return Err(say("host_errors.not_a_bot", &[]));
    }
    let folder = bot_dir(dir, meta);
    let path = docs_folder(&folder)?.join(MEMORY);
    let seen_path = folder.join("memory.seen.md");
    if !msg["text"].is_null() {
        if let Some(base) = msg.get("base_mtime")
            && mtime(&path) != *base
        {
            return Ok((
                memory_now(&path, &seen_path)?,
                Some(say("host_errors.memory_changed", &[])),
            ));
        }
        write(&path, &baude_wire::py::py_str(&msg["text"]), None)?;
        if !msg["seen"].is_null() {
            write(&seen_path, &baude_wire::py::py_str(&msg["seen"]), None)?;
        }
    }
    version(&folder)?;
    Ok((memory_now(&path, &seen_path)?, None))
}
