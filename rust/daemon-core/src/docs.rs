//! A Bot's docs: a folder of
//! UTF-8 pages under its own folder (docs/), its memory their Home (docs/Home.md), kept in the folder's git history,
//! and what its person's accepted of each (docs.seen.json; memory.seen.md for Home), its changes shown against them.
//! The Shared notebook's laid out and answered the same way (its folder state_dir/shared: bot_dir).

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::Mutex,
};

use baude_wire::types as wire;
use serde_json::json;

use crate::{atomic, state::{bot_dir, number}, wording::say};

/// A Bot's memory: its docs' Home.
pub(crate) const MEMORY: &str = "Home.md";
const OLD_MEMORY: &str = "memory.md";
const MAX_BYTES: usize = 1 << 20;

/// An error's text: its own words, or a system error's errno line.
pub(crate) type Said = String;

/// Bots' docs worked on one at a time (their files and git), never under the host's own lock.
static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// Does one of the docs' requests (memory, bot_docs, a Bot's bookmarks) change them, or anything kept of them?
pub(crate) fn writes(request: &baude_wire::Request) -> bool {
    use baude_wire::Request;
    match request {
        Request::Memory(m) => m.text.is_some() || m.seen.is_some(),
        Request::BotDocs(d) => matches!(d.action, wire::BotDocsAction::Write | wire::BotDocsAction::Review),
        Request::Bookmarks(_) => false,
        _ => true,
    }
}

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

pub(crate) fn text_at(path: &Path) -> Result<Option<String>, Said> {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8(bytes)
            .map(Some)
            .map_err(|e| e.to_string()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(os(&e, path)),
    }
}

fn is_link(path: &Path) -> bool {
    path.symlink_metadata()
        .is_ok_and(|m| m.file_type().is_symlink())
}

/// A page's path in docs, or why it can't be one (empty, `.` or `..` parts, a backslash, leaving docs, a link).
pub(crate) fn doc_path(docs: &Path, name: Option<&str>) -> Result<PathBuf, Said> {
    let Some(name) = name.filter(|n| {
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

fn write_doc(path: &Path, text: Option<&str>) -> Result<(), Said> {
    match text.filter(|t| t.len() <= MAX_BYTES) {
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
    let (t, k) = (str::trim(&text), str::trim(&kept));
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
        && let Some(seen) = read_seen(&snapshot)
        && (seen.contains_key(MEMORY) || seen.contains_key(OLD_MEMORY))
    {
        let kept: Seen = seen.into_iter().filter(|(k, _)| k != MEMORY && k != OLD_MEMORY).collect();
        save_seen(&snapshot, &kept)?;
    }
    Ok(true)
}

/// The pages as they were last accepted (docs.seen.json): each page's text, by its path.
type Seen = BTreeMap<String, String>;

/// docs.seen.json as it's kept, if it's there and an object (a page's text that isn't one as JSON says it).
fn read_seen(snapshot: &Path) -> Option<Seen> {
    let kept = fs::read(snapshot).ok()?;
    // (each page's text: a text, else what it says as JSON (str()), as an older Baude's file may have it)
    let kept: BTreeMap<String, crate::given::Said> = serde_json::from_slice(&kept).ok()?;
    Some(kept.into_iter().map(|(k, v)| (k, v.0)).collect())
}

fn save_seen(snapshot: &Path, seen: &Seen) -> Result<(), Said> {
    let text = serde_json::to_string(seen).unwrap_or_default();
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
            crate::platform::mtime_ns(&st)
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
                crate::platform::mtime_ns(&st)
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
    let at = doc_path(docs, Some(path))?;
    Ok(text_at(&at)?.unwrap_or_default())
}

/// The current pages and their accepted copies. An unambiguous rename keeps its page as one
/// change.
/// A Bot's docs reviewed from as they are now (as a chat's made a Bot: docs.seen.json made
/// if there's none).
pub(crate) fn reviewed_from_now(docs: &Path) -> Result<(), Said> {
    Review::new(docs).map(|_| ())
}

/// A change the person made themselves to a page (a bookmark they added), once it's written: made to what they've
/// accepted of it too (change: the page as accepted, "" if none, to the same with their change), so it isn't put to
/// them as the Bot's. Not if the page was there (existed) and they've accepted none of it: it's the Bot's still to
/// accept, their change in it. (reviewed_from_now first, before the write: what's accepted taken from then.)
pub(crate) fn accepted_too(docs: &Path, name: &str, existed: bool, change: impl FnOnce(&str) -> String) -> Result<(), Said> {
    let mut review = Review::new(docs)?;
    if existed && !review.seen.contains_key(name) {
        return Ok(());
    }
    let seen = change(review.seen.get(name).map_or("", String::as_str));
    review.seen.insert(name.to_owned(), seen);
    review.save()
}

struct Review {
    docs: PathBuf,
    snapshot: PathBuf,
    current: BTreeMap<String, String>,
    skipped: BTreeSet<String>,
    seen: Seen,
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
            seen: Seen::new(),
            moves: BTreeMap::new(),
            moved_from: BTreeSet::new(),
        };
        match fs::metadata(&review.snapshot) {
            Ok(_) => {
                review.seen = read_seen(&review.snapshot).unwrap_or_default();
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                review.seen = review.current.clone();
                review.save()?;
            }
            Err(e) => return Err(os(&e, &review.snapshot)),
        }
        let mut old_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
        let mut new_paths: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for (name, text) in &review.seen {
            if !review.current.contains_key(name) && !review.skipped.contains(name) {
                old_paths
                    .entry(text.clone())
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
        self.seen.get(name).cloned()
    }

    fn changes(&self) -> Result<BTreeMap<String, String>, Said> {
        let mut out = BTreeMap::new();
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
            out.insert(name.clone(), kind.to_owned());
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
            out.insert(MEMORY.into(), "edited".to_owned());
        }
        Ok(out)
    }

    fn read(&self, name: &str, path: &Path) -> Result<wire::BotDocsReply, Said> {
        let source = self.moves.get(name).cloned();
        let text = text_at(path)?;
        let seen = self.seen_of(source.as_deref().unwrap_or(name));
        if self.skipped.contains(name) {
            return Ok(wire::BotDocsReply {
                path: Some(name.to_owned()),
                text: Some(text.unwrap_or_default()),
                ..Default::default()
            });
        }
        let kind = if source.is_some() {
            Some(wire::BotDocsReplyChange::Moved)
        } else if text.is_none() && seen.is_some() {
            Some(wire::BotDocsReplyChange::Removed)
        } else if text.is_some() && seen.is_none() {
            Some(wire::BotDocsReplyChange::Added)
        } else if text != seen {
            Some(wire::BotDocsReplyChange::Edited)
        } else {
            None
        };
        let encoded = crate::text::json_str(&json!([
            name,
            text,
            seen,
            source,
            self.moved_from.contains(name)
        ]));
        let revision =
            hex::encode(ring::digest::digest(&ring::digest::SHA256, encoded.as_bytes()).as_ref());
        Ok(wire::BotDocsReply {
            path: Some(name.to_owned()),
            text: Some(text.unwrap_or_default()),
            seen: Some(seen.unwrap_or_default()),
            change: Some(kind),
            from: Some(source),
            revision: Some(revision),
            ..Default::default()
        })
    }

    fn decide(mut self, asked: &wire::BotDocs, name: &str, path: &Path) -> Result<wire::BotDocsReply, Said> {
        let before = self.read(name, path)?;
        let changed = || say("host_errors.doc_changed", &[]);
        let revision = asked.revision.as_deref().filter(|r| !r.is_empty());
        if revision.is_none() || revision != before.revision.as_deref() || self.moved_from.contains(name) {
            return Err(changed());
        }
        let kind = before.change.flatten();
        let source = before.from.flatten();
        match (asked.decision, kind) {
            (Some(yes), Some(wire::BotDocsReplyChange::Added)) => {
                if yes {
                    self.seen.insert(name.into(), before.text.unwrap_or_default());
                } else {
                    fs::remove_file(path).map_err(|e| os(&e, path))?;
                }
            }
            (Some(yes), Some(wire::BotDocsReplyChange::Removed)) => {
                if yes {
                    self.seen.remove(name);
                } else {
                    write_doc(path, Some(&before.seen.unwrap_or_default()))?;
                }
            }
            (Some(yes), Some(wire::BotDocsReplyChange::Moved)) => {
                let source = source.unwrap_or_default();
                if yes {
                    if let Some(was) = self.seen.remove(&source) {
                        self.seen.insert(name.into(), was);
                    }
                } else {
                    let old_path = doc_path(&self.docs, Some(&source))?;
                    if let Some(parent) = old_path.parent() {
                        fs::create_dir_all(parent).map_err(|e| os(&e, parent))?;
                    }
                    if old_path.symlink_metadata().is_ok() {
                        return Err(changed());
                    }
                    fs::rename(path, &old_path).map_err(|e| os(&e, path))?;
                }
            }
            (_, None | Some(wire::BotDocsReplyChange::Edited)) => {
                let Some(seen) = asked.seen.as_deref().filter(|s| s.len() <= MAX_BYTES) else {
                    return Err("Bot doc text must be at most 1 MiB".into());
                };
                if asked.text.as_deref() != before.text.as_deref() || !path.is_file() {
                    write_doc(path, asked.text.as_deref())?;
                }
                self.seen.insert(name.into(), seen.to_owned());
            }
            _ => return Err(changed()),
        }
        self.save()?;
        Review::new(&self.docs)?.read(name, path)
    }
}

/// bot_docs on a Bot's (or the Shared notebook's) docs: its tree listed, or a page read, written or reviewed.
pub(crate) fn bot_docs(
    dir: &Path,
    meta: &crate::meta::SessionMeta,
    asked: &wire::BotDocs,
) -> Result<wire::BotDocsReply, Said> {
    use wire::BotDocsAction as Action;
    if meta.bot.is_none() {
        return Err(say("host_errors.not_a_bot", &[]));
    }
    let folder = bot_dir(dir, meta);
    let docs = docs_folder(&folder)?;
    let action = asked.action;
    if action == Action::List {
        version(&folder)?;
        let entries: Vec<wire::BotDocsReplyEntriesItem> = walk(&docs, false)
            .into_iter()
            .map(|(path, directory)| wire::BotDocsReplyEntriesItem { path, directory })
            .collect();
        let changes = if asked.review == Some(true) {
            Some(Review::new(&docs)?.changes()?)
        } else {
            None
        };
        return Ok(wire::BotDocsReply {
            entries: Some(entries),
            changes,
            ..Default::default()
        });
    }
    let path = doc_path(&docs, asked.path.as_deref())?;
    let name = asked.path.as_deref().unwrap_or_default();
    if name.ends_with(".md") && name != MEMORY {
        if action == Action::Review {
            let reviewed = Review::new(&docs)?.decide(asked, name, &path)?;
            version(&folder)?;
            return Ok(reviewed);
        }
        if action == Action::Read && asked.review == Some(true) {
            version(&folder)?;
            return Review::new(&docs)?.read(name, &path);
        }
    }
    if action == Action::Review {
        return Err("invalid Bot doc path".into());
    }
    if action == Action::Write {
        let merged;
        let mut text = asked.text.as_deref();
        if let (Some(base), Some(edit)) = (&asked.was, text) {
            let conflict = || say("host_errors.doc_changed", &[]);
            let current = text_at(&path)?;
            if current.is_none() && !base.is_empty() { return Err(conflict()); }
            merged = baude_notesync::clean_merge(base, current.as_deref().unwrap_or_default(), edit)
                .ok_or_else(conflict)?;
            if text_at(&path)? != current { return Err(conflict()); }
            text = Some(&merged);
        }
        write_doc(&path, text)?;
    }
    version(&folder)?;
    let text = match fs::read(&path) {
        Ok(bytes) => String::from_utf8(bytes).map_err(|e| e.to_string())?,
        Err(e) => return Err(os(&e, &path)),
    };
    Ok(wire::BotDocsReply {
        path: Some(name.to_owned()),
        text: Some(text),
        ..Default::default()
    })
}

pub(crate) struct MemoryNow {
    pub text: String,
    pub seen: String,
    pub mtime: Option<serde_json::Number>,
    pub path: String,
}

fn mtime_num(path: &Path) -> Option<serde_json::Number> {
    fs::metadata(path).ok().map(|st| {
        let ns = crate::platform::mtime_ns(&st);
        i64::try_from(ns).map_or_else(|_| number(ns as f64), serde_json::Number::from)
    })
}

/// A Bot's memory as it is: {text, seen, mtime, path}; seen made as the memory is if there's none.
fn memory_now(path: &Path, seen_path: &Path) -> Result<MemoryNow, Said> {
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
    Ok(MemoryNow {
        text,
        seen,
        mtime: mtime_num(path),
        path: path.to_string_lossy().into_owned(),
    })
}

/// A Bot's memory (bot_memory): read, or text written (and seen with it); with base_mtime, only if Home's still that.
/// (its fields, and why it was refused, if it was: the memory as the Bot left it).
pub(crate) fn memory(
    dir: &Path,
    meta: &crate::meta::SessionMeta,
    asked: &wire::Memory,
) -> Result<(MemoryNow, Option<Said>), Said> {
    if meta.bot.is_none() {
        return Err(say("host_errors.not_a_bot", &[]));
    }
    let folder = bot_dir(dir, meta);
    let path = docs_folder(&folder)?.join(MEMORY);
    let seen_path = folder.join("memory.seen.md");
    if let Some(text) = &asked.text {
        if let Some(base) = &asked.base_mtime
            && mtime_num(&path) != *base
        {
            return Ok((
                memory_now(&path, &seen_path)?,
                Some(say("host_errors.memory_changed", &[])),
            ));
        }
        write(&path, text, None)?;
        if let Some(seen) = &asked.seen {
            write(&seen_path, seen, None)?;
        }
    }
    version(&folder)?;
    Ok((memory_now(&path, &seen_path)?, None))
}

#[cfg(test)]
mod plain_write_tests {
    use super::*;

    #[test]
    fn deleted_page_refuses_stale_edit_and_legacy_no_base_still_writes() {
        let temp = tempfile::tempdir().unwrap();
        let meta = crate::shared::owner();
        let path = docs_folder(&bot_dir(temp.path(), &meta)).unwrap().join("Plan.md");
        let mut write = wire::BotDocs {
            action: wire::BotDocsAction::Write, session: meta.id.clone(), path: Some("Plan.md".into()),
            was: Some("original".into()), text: Some("mine".into()), ..Default::default()
        };
        fs::write(&path, "original").unwrap();
        fs::remove_file(&path).unwrap();
        assert!(bot_docs(temp.path(), &meta, &write).is_err());
        assert!(!path.exists());
        fs::write(&path, "host").unwrap();
        write.was = None;
        bot_docs(temp.path(), &meta, &write).unwrap();
        assert_eq!(fs::read_to_string(path).unwrap(), "mine");
    }

    #[test]
    fn plain_writes_merge_independent_lines_and_reject_stale_documents() {
        let temp = tempfile::tempdir().unwrap();
        let meta = crate::shared::owner();
        let docs = docs_folder(&bot_dir(temp.path(), &meta)).unwrap();
        for page in ["Home.md", "Plan.md"] {
            let path = docs.join(page);
            fs::write(&path, "host\ntwo").unwrap();
            let mut write = wire::BotDocs {
                action: wire::BotDocsAction::Write, session: meta.id.clone(), path: Some(page.into()),
                was: Some("one\ntwo".into()), text: Some("mine\ntwo".into()), ..Default::default()
            };
            assert!(bot_docs(temp.path(), &meta, &write).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), "host\ntwo");
            write.text = Some("one\nsecond".into());
            let saved = bot_docs(temp.path(), &meta, &write).unwrap();
            assert_eq!(saved.text.as_deref(), Some("host\nsecond"));
        }
    }
}
