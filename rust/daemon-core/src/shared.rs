//! Shared (BaudeInternal#448): the docs and skills every agent on every host is told of. A
//! notebook of its own, no chat's or Bot's: a folder on the host that keeps it (state_dir/shared, laid out as a
//! Bot's docs are, answered by bot_docs and memory with session SESSION), edited by the person, an agent's writes
//! being changes for them to accept. The host that keeps it is the one whose notebook has pages: this one if its own
//! has, else the nearest that has; with none anywhere, the first written to. Each host keeps a copy of its pages
//! (read again every REFRESH, and as they're written here), tells every chat it starts what pages there are (told),
//! and writes each skill page out for Claude and Codex (export).
//!
//! While the host that keeps it can't be reached, the copy here stands for it, for as long as that lasts and over
//! restarts (shared-copy.json): chats are told of it as before, an app that asks for a copy (copy) is given it to read,
//! and nothing's written here in its place.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
    time::Duration,
};

use arc_swap::ArcSwap;
use baude_wire::types as wire;
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use crate::access::Level;
use crate::{
    docs,
    mesh::Mesh,
    server::{Host, Server},
    state::{bot_dir, read_json},
};

/// What bot_docs and memory are asked for it by, in place of a Bot's session.
pub(crate) const SESSION: &str = "shared";
/// Its name, as Record and Baude list it.
pub(crate) const NOTEBOOK: &str = "Shared";
const REFRESH: Duration = Duration::from_secs(300);
const AGAIN_S: u64 = 20;
const LOOK_EVERY: u64 = 6;
const MARK: &str = ".baude-shared";
const PAGES_MAX: usize = 400;
const TOLD_MAX: usize = 60;

/// Its owner's meta, as a Bot's session's is: its folder state_dir/shared (bot_dir).
pub(crate) fn owner() -> crate::meta::SessionMeta {
    crate::meta::SessionMeta {
        id: SESSION.into(),
        shared: true,
        bot: Some(crate::meta::BotMeta { name: NOTEBOOK.into(), since: None }),
        ..Default::default()
    }
}

/// Shared as this host has it, apart from the rest of its state and read with no lock: what's kept is taken as it
/// is, and only the refresh (one at a time: start's loop) puts another in its place.
#[derive(Default)]
pub(crate) struct Shared {
    kept: ArcSwap<Kept>,
    /// How many refreshes in a row reached too little.
    misses: AtomicU32,
    wake: Notify,
}

/// What the last refresh found.
#[derive(Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Kept {
    /// {path: text} of its pages, as last read.
    pages: BTreeMap<String, String>,
    /// The host that keeps it (with SESSION), None if none's known.
    at: Option<String>,
    /// That host's name.
    #[serde(default)]
    name: String,
    /// Every member answered and none has pages: this host's may start it.
    #[serde(skip)]
    none_anywhere: bool,
}

/// The host that keeps it.
#[derive(Clone)]
struct Keeper {
    id: String,
    name: String,
}

/// The Shared notebook's own folder here.
pub(crate) fn folder(dir: &Path) -> PathBuf {
    bot_dir(dir, &owner()).join("docs")
}

fn has_pages(entries: &[String], home: &str) -> bool {
    entries.iter().any(|e| e != "Home.md" && e.ends_with(".md")) || !str::trim(home).is_empty()
}

/// Is an error answer to bot_docs on SESSION a host's that has no Shared notebook at all?
fn old_host(error: &str) -> bool {
    error.starts_with("no session")
}

fn local_list(dir: &Path) -> Vec<String> {
    docs::local_list(&folder(dir))
}

fn local_read(dir: &Path, path: &str) -> String {
    docs::local_read(&folder(dir), path).unwrap_or_default()
}

/// (fields, the rest) of a page opening with a --- header of "key: value" lines.
fn header(text: &str) -> (BTreeMap<String, String>, &str) {
    let Some(inner) = text.strip_prefix("---\n") else {
        return (BTreeMap::new(), text);
    };
    let Some(end) = inner.find("\n---") else {
        return (BTreeMap::new(), text);
    };
    let mut fields = BTreeMap::new();
    for line in crate::text::splitlines(&inner[..end]) {
        if let Some((key, value)) = line.split_once(':') {
            let key = str::trim(key);
            if !key.is_empty() {
                let value = str::trim(value).trim_matches('"').trim_matches('\'');
                fields.insert(key.to_lowercase(), value.to_owned());
            }
        }
    }
    (fields, inner[end + 4..].trim_start_matches('\n'))
}

fn skill_name(path: &str) -> String {
    let base = path.rsplit('/').next().unwrap_or(path);
    let stem = base.strip_suffix(".md").unwrap_or(base).to_lowercase();
    let mut out = String::new();
    let mut gap = false;
    for c in stem.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !out.is_empty() {
                out.push('-');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out.chars().take(64).collect()
}

/// {name: {file: text}} of the pages that are skills.
fn skills(pages: &BTreeMap<String, String>) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for (path, text) in pages {
        let (fields, body) = header(text);
        let name = skill_name(path);
        let Some(description) = fields.get("description").filter(|d| !d.is_empty()) else {
            continue;
        };
        if name.is_empty() || out.contains_key(&name) {
            continue;
        }
        let mut files = BTreeMap::new();
        files.insert(
            "SKILL.md".to_owned(),
            format!("---\nname: {name}\ndescription: {description}\n---\n\n{body}"),
        );
        let under = format!("{}/", &path[..path.len() - 3]);
        for (sub, subtext) in pages {
            if let Some(rel) = sub.strip_prefix(&under).filter(|r| *r != "SKILL.md") {
                files.insert(rel.to_owned(), subtext.clone());
            }
        }
        out.insert(name, files);
    }
    out
}

fn unchanged(at: &Path, files: &BTreeMap<String, String>) -> bool {
    fn walk(root: &Path, base: &Path, out: &mut Vec<String>) -> std::io::Result<()> {
        for entry in fs::read_dir(root)? {
            let entry = entry?;
            let path = entry.path();
            if path.is_dir() && !entry.file_type()?.is_symlink() {
                walk(&path, base, out)?;
            } else {
                out.push(
                    path.strip_prefix(base)
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            }
        }
        Ok(())
    }
    let mut there = Vec::new();
    if walk(at, at, &mut there).is_err() {
        return false;
    }
    there.retain(|p| p != MARK);
    there.sort();
    there == files.keys().cloned().collect::<Vec<_>>()
        && files
            .iter()
            .all(|(rel, text)| fs::read_to_string(at.join(rel)).is_ok_and(|t| &t == text))
}

/// The skills folders written to: Claude Code's and Codex's.
fn targets() -> Vec<PathBuf> {
    let home = crate::state::home();
    let codex = std::env::var_os("CODEX_HOME").map_or_else(|| home.join(".codex"), PathBuf::from);
    vec![home.join(".claude").join("skills"), codex.join("skills")]
}

/// wanted's skills written into each folder, those written before (the manifest's) that aren't wanted taken away.
fn export(
    wanted: &BTreeMap<String, BTreeMap<String, String>>,
    folders: &[PathBuf],
    manifest: &Path,
) {
    let before = read_json(manifest).unwrap_or(Value::Null);
    let mut after = Map::new();
    for folder in folders {
        let key = folder.to_string_lossy().into_owned();
        let had: Vec<String> = before[&key]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|n| n.as_str().map(str::to_owned))
            .collect();
        let mut written = Vec::new();
        for name in &had {
            let at = folder.join(name);
            if !wanted.contains_key(name) && at.join(MARK).is_file() {
                let _ = fs::remove_dir_all(&at);
            }
        }
        for (name, files) in wanted {
            let at = folder.join(name);
            let ours = had.contains(name) || at.join(MARK).is_file();
            if at.symlink_metadata().is_ok() && !ours {
                eprintln!(
                    "shared: {} is there already and isn't Shared's: left as it is",
                    at.display()
                );
                continue;
            }
            if unchanged(&at, files) {
                written.push(name.clone());
                continue;
            }
            let wrote = (|| -> std::io::Result<()> {
                if at.is_dir() {
                    fs::remove_dir_all(&at)?;
                }
                fs::create_dir_all(&at)?;
                fs::write(
                    at.join(MARK),
                    "Written by Baude from the Shared notebook: edit the page there, not this.\n",
                )?;
                for (rel, text) in files {
                    let path = at.join(rel);
                    if rel.split('/').any(|p| p == ".." || p.is_empty()) || !path.starts_with(&at) {
                        continue;
                    }
                    if let Some(parent) = path.parent() {
                        fs::create_dir_all(parent)?;
                    }
                    fs::write(path, text)?;
                }
                Ok(())
            })();
            match wrote {
                Ok(()) => written.push(name.clone()),
                Err(e) => {
                    eprintln!("shared: couldn't write {}: {e}", at.display());
                    if at.join(MARK).is_file() {
                        written.push(name.clone());
                    }
                }
            }
        }
        after.insert(key, json!(written));
    }
    let _ = crate::atomic::write_json(
        manifest,
        &Value::Object(after),
        None,
        crate::atomic::Options::default(),
    );
}

impl Kept {
    /// bot_docs (list, read) answered from the pages kept.
    fn docs(&self, asked: &wire::BotDocs) -> Result<wire::BotDocsReply, docs::Said> {
        let copy_of = Some(self.name.clone());
        if asked.action == wire::BotDocsAction::List {
            let folders: std::collections::BTreeSet<&str> = self.pages.keys()
                .flat_map(|p| p.match_indices('/').map(|(n, _)| &p[..n]))
                .collect();
            let entries = folders.into_iter().map(|path| (path, true))
                .chain(self.pages.keys().map(|path| (path.as_str(), false)))
                .map(|(path, directory)| wire::BotDocsReplyEntriesItem { path: path.to_owned(), directory })
                .collect();
            return Ok(wire::BotDocsReply { entries: Some(entries), copy_of, ..Default::default() });
        }
        let path = asked.path.clone().unwrap_or_default();
        let Some(text) = self.pages.get(&path).cloned() else {
            return Err(format!("{path}: not found"));
        };
        Ok(wire::BotDocsReply { path: Some(path), text: Some(text), copy_of, ..Default::default() })
    }
}

impl Shared {
    /// As this host had it before it stopped, if another host keeps it.
    pub(crate) fn load(dir: &Path) -> Self {
        let copy = fs::read(copy_path(dir)).ok().and_then(|b| serde_json::from_slice::<Kept>(&b).ok());
        Self { kept: ArcSwap::from_pointee(copy.unwrap_or_default()), ..Default::default() }
    }

    /// The pages kept, and where (None: every member answered, and none has any); what to write out of them
    /// (written_out). me: this host's id.
    fn keep(&self, dir: &Path, me: &str, pages: BTreeMap<String, String>, at: Option<Keeper>) -> Exported {
        self.misses.store(0, SeqCst);
        let (at, name) = at.map_or((None, String::new()), |k| (Some(k.id), k.name));
        let now = Arc::new(Kept { none_anywhere: at.is_none(), pages, at, name });
        let before = self.kept.swap(now.clone());
        Exported {
            skills: skills(&now.pages),
            manifest: dir.join("shared-skills.json"),
            copy_at: copy_path(dir),
            copy: if now.at.as_deref().is_none_or(|at| at == me) {
                Copy::None
            } else {
                Copy::Kept { same: *before == *now, kept: now }
            },
        }
    }

    /// The copy here of what another host keeps, if there's one and no page is written here itself (looked at on disk:
    /// not on the daemon's own thread).
    fn copy(&self, dir: &Path, me: &str) -> Option<Arc<Kept>> {
        let kept = self.kept.load_full();
        let home = kept.pages.get("Home.md").map_or("", String::as_str);
        let elsewhere = kept.at.as_deref().is_some_and(|at| at != me);
        let paths: Vec<String> = kept.pages.keys().cloned().collect();
        (elsewhere && has_pages(&paths, home) && !has_pages(&local_list(dir), &local_read(dir, "Home.md"))).then_some(kept)
    }

    /// Why nothing's written in this host's own Shared notebook, if another host keeps it (copy's note holds).
    pub(crate) fn refused(&self, dir: &Path, me: &str) -> Option<String> {
        Some(crate::wording::say_with("host_errors.shared_copy", &[("host", self.copy(dir, me)?.name.as_str().into())]))
    }

    /// When to read again sooner than REFRESH: AGAIN_S, then twice as long each time in a row it reaches too
    /// little; None for REFRESH's own.
    fn soon(&self) -> Option<Duration> {
        let wait = (AGAIN_S << self.misses.fetch_add(1, SeqCst).min(8)).min(REFRESH.as_secs());
        (wait < REFRESH.as_secs()).then(|| Duration::from_secs(wait))
    }

    /// Is this host's own (id's) the Shared notebook to show and write in: it keeps it, or it's sure none has pages.
    pub(crate) fn here(&self, id: &str) -> bool {
        let kept = self.kept.load();
        kept.at.as_deref() == Some(id) || kept.at.is_none() && kept.none_anywhere
    }

    /// Read again soon (the notebook here was written).
    pub fn poke(&self) {
        self.misses.store(0, SeqCst);
        self.wake.notify_one();
    }
}

fn copy_path(dir: &Path) -> PathBuf {
    dir.join("shared-copy.json")
}

/// What to write out of the pages kept (keep's): the skills, and the copy the next start goes by.
struct Exported {
    skills: BTreeMap<String, BTreeMap<String, String>>,
    manifest: PathBuf,
    copy_at: PathBuf,
    copy: Copy,
}

enum Copy {
    /// Another host's; whether it's the same as last time.
    Kept { kept: Arc<Kept>, same: bool },
    /// This host's own notebook, or none: no copy.
    None,
}

/// The skills and the copy written out, on a blocking thread.
async fn written_out(exported: Exported) {
    let _ = tokio::task::spawn_blocking(move || {
        let wrote = match &exported.copy {
            Copy::Kept { same: true, .. } if exported.copy_at.exists() => Ok(()),
            Copy::Kept { kept, .. } => {
                crate::atomic::write_json(&exported.copy_at, &**kept, None, crate::atomic::Options::default()).map(|_| ())
            }
            Copy::None => match fs::remove_file(&exported.copy_at) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            },
        };
        if let Err(e) = wrote {
            eprintln!("shared: couldn't keep the copy in {}: {e}", exported.copy_at.display());
        }
        export(&exported.skills, &targets(), &exported.manifest)
    })
    .await;
}

/// What every chat is told as it starts: that there are Shared docs, their pages, how to read them; None while there
/// are none.
pub(crate) fn told(server: &Server) -> Option<String> {
    let kept = server.shared.kept.load();
    let paths: Vec<&String> = kept.pages.keys().collect();
    if paths.is_empty() {
        return None;
    }
    let named: Vec<&str> = paths
        .iter()
        .take(TOLD_MAX)
        .map(|p| &p[..p.len().saturating_sub(3)])
        .collect();
    let more = if paths.len() > TOLD_MAX {
        format!(" (and {} more)", paths.len() - TOLD_MAX)
    } else {
        String::new()
    };
    Some(format!(
        "There are Shared docs, for every agent on every host. Their pages: {}{more}. Read the ones your work touches \
         with mcp__chat__shared_docs (action read, path e.g. \"{}\"); list them with action list. Pages with a \
         description in their header are also your skills. To change one, write it with action write: it's proposed \
         to the person, who accepts or rejects it.",
        named.join(", "),
        paths[0]
    ))
}

/// The Shared notebook as one of Record's notebooks, read from the docs folder off the lock: {id: bot:shared, name, pages}.
pub(crate) fn notebook_read(dir: &Path) -> baude_wire::types::Notebook {
    let mut local = BTreeMap::new();
    local.insert("Home.md".to_owned(), local_read(dir, "Home.md"));
    for path in local_list(dir) {
        let text = local_read(dir, &path);
        local.insert(path, text);
    }
    let pages = local
        .into_iter()
        .filter(|(p, _)| p.ends_with(".md"))
        .map(|(p, t)| (p[..p.len() - 3].replace('/', ":"), t))
        .collect();
    baude_wire::types::Notebook {
        id: Some(Some(format!("bot:{SESSION}"))),
        name: Some(NOTEBOOK.to_owned()),
        pages: Some(pages),
    }
}

/// (the host that keeps it, whether that's sure). known: the one that did when last asked. While that can't be asked,
/// it isn't sure that none does.
async fn find(host: &Host, known: Option<&str>) -> (Option<Keeper>, bool) {
    let (dir, me) = (host.fixed.dir.clone(), host.fixed.id.clone());
    // (this host's own pages looked at off the host's lock)
    if tokio::task::spawn_blocking(move || {
        has_pages(&local_list(&dir), &local_read(&dir, "Home.md"))
    })
    .await
    .unwrap_or(false)
    {
        return (Some(Keeper { id: me, name: host.fixed.name.clone() }), true);
    }
    let (me, members, sure) = {
        let server = host.lock().unwrap();
        let near = server.mesh.nearest(server.id());
        let sure = !near.is_empty() || !server.mesh.has_outs();
        let members: Vec<Keeper> = near.into_iter()
            .filter(|id| server.trusts(id))
            .map(|id| Keeper { name: server.mesh.name(server.id(), server.name(), &id), id })
            .collect();
        let sure = sure && known.is_none_or(|k| k == server.id() || members.iter().any(|m| m.id == k));
        (server.id().to_owned(), members, sure)
    };
    let mut sure = sure;
    for member in members.into_iter().filter(|m| m.id != me) {
        let asked = [docs_ask(wire::BotDocsAction::List, None), docs_ask(wire::BotDocsAction::Read, Some("Home.md"))];
        let Ok(got) = Mesh::ask_all(host, &member.id, &asked, Duration::from_secs(10)).await else {
            sure = false;
            continue;
        };
        let listed = match &got[0] {
            Ok(listed) => listed,
            Err(e) => {
                if !old_host(e) {
                    sure = false;
                }
                continue;
            }
        };
        let entries = pages_of(listed);
        let home = got[1]
            .as_ref()
            .ok()
            .and_then(|h| h.as_::<wire::BotDocsReply>().ok())
            .and_then(|h| h.text)
            .unwrap_or_default();
        if has_pages(&entries, &home) {
            return (Some(member), true);
        }
    }
    (None, sure)
}

/// The pages listed on the host that keeps it: their paths, or None if it couldn't be asked.
async fn listed(host: &Host, at: &str) -> Option<Vec<String>> {
    let here = (host.fixed.id == at).then(|| host.fixed.dir.clone());
    if let Some(dir) = here {
        // (its pages listed off the host's lock)
        return tokio::task::spawn_blocking(move || local_list(&dir))
            .await
            .ok();
    }
    let asked = [docs_ask(wire::BotDocsAction::List, None)];
    let got = Mesh::ask_all(host, at, &asked, Duration::from_secs(10))
        .await
        .ok()?;
    let listed = got.into_iter().next()?.ok()?;
    Some(pages_of(&listed))
}

/// The Shared notebook's request of another host's: its pages listed, or one read.
fn docs_ask(action: wire::BotDocsAction, path: Option<&str>) -> wire::BotDocs {
    wire::BotDocs { session: SESSION.into(), action, path: path.map(str::to_owned), ..Default::default() }
}

/// The pages (not folders) a bot_docs list answer lists.
fn pages_of(listed: &crate::mesh::Answer) -> Vec<String> {
    listed
        .as_::<wire::BotDocsReply>()
        .ok()
        .and_then(|l| l.entries)
        .unwrap_or_default()
        .into_iter()
        .filter(|e| !e.directory)
        .map(|e| e.path)
        .collect()
}

/// One refresh: the host that keeps it found, its pages read, its skills written out; when to look again sooner than
/// REFRESH, if it reached too little. look: the host that keeps it looked for again, though one's known.
async fn refresh(host: &Host, look: bool) -> Option<Duration> {
    let crate::ownwatch::Fixed { id: me, dir, shared, .. } = &host.fixed;
    let known = {
        let kept = shared.kept.load();
        kept.at.clone().map(|id| Keeper { id, name: kept.name.clone() })
    };
    // (one that's no longer trusted with everything here isn't read from, nor its copy kept)
    let known = known.filter(|k| host.lock().unwrap().trusts(&k.id));
    let mut found = known.clone().filter(|_| !look);
    let mut entries = None;
    if let Some(at) = &found {
        entries = listed(host, &at.id).await;
        if entries.is_none() {
            found = None;
        }
    }
    if found.is_none() {
        let (at, sure) = find(host, known.as_ref().map(|k| k.id.as_str())).await;
        let Some(at) = at else {
            if !sure {
                return shared.soon();
            }
            written_out(shared.keep(dir, me, BTreeMap::new(), None)).await;
            return None;
        };
        entries = listed(host, &at.id).await;
        if entries.is_none() {
            return shared.soon();
        }
        found = Some(at);
    }
    let at = found.unwrap();
    let paths: Vec<String> = entries
        .unwrap()
        .into_iter()
        .filter(|p| p.ends_with(".md"))
        .take(PAGES_MAX)
        .collect();
    let read: Vec<(String, Result<String, String>)> = if at.id == *me {
        let docs = folder(dir);
        let asked = paths.clone();
        tokio::task::spawn_blocking(move || {
            asked
                .iter()
                .map(|p| (p.clone(), docs::local_read(&docs, p)))
                .collect()
        })
        .await
        .unwrap_or_default()
    } else {
        let asked: Vec<wire::BotDocs> = paths.iter().map(|p| docs_ask(wire::BotDocsAction::Read, Some(p))).collect();
        match Mesh::ask_all(host, &at.id, &asked, Duration::from_secs(10)).await {
            Ok(got) => paths
                .iter()
                .cloned()
                .zip(
                    got.into_iter()
                        .map(|g| g.map(|v| v.as_::<wire::BotDocsReply>().ok().and_then(|r| r.text).unwrap_or_default())),
                )
                .collect(),
            Err(_) => return shared.soon(),
        }
    };
    let before = shared.kept.load_full();
    let mut pages = BTreeMap::new();
    for (path, text) in read {
        let text = match text {
            Ok(text) => text,
            Err(_) => match before.pages.get(&path).filter(|_| before.at.as_ref() == Some(&at.id)) {
                Some(kept) => kept.clone(),
                None => return shared.soon(),
            },
        };
        pages.insert(path, text);
    }
    written_out(shared.keep(dir, me, pages, Some(at))).await;
    None
}

/// The host's Shared loop: a refresh as it starts, then every REFRESH, sooner when poked or when one reached too
/// little.
pub(crate) fn start(host: &Host) {
    let host = host.clone();
    tokio::spawn(async move {
        for n in 1u64.. {
            if host.lock().unwrap().stopped {
                return;
            }
            let notified = host.fixed.shared.wake.notified();
            let soon = refresh(&host, n % LOOK_EVERY == 0).await;
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep(soon.unwrap_or(REFRESH)) => {}
            }
        }
    });
}

/// bot_docs and memory on this host's Shared notebook (session SESSION), answered as a Bot's docs are.
pub(crate) fn op(server: &mut Server, conn: u64, request: &baude_wire::Request) -> Option<baude_wire::Outgoing> {
    use baude_wire::{Request, types::BotDocsAction};
    let (write, req) = match request {
        Request::Memory(m) => (m.text.is_some() || m.seen.is_some(), m.req.clone()),
        Request::BotDocs(d) => (matches!(d.action, BotDocsAction::Write | BotDocsAction::Review), d.req.clone()),
        _ => return None,
    };
    // (every agent on every host is told what's in them: writing there steers agents with more than the writer)
    let level = if write { Level::HostWrite } else { Level::BaudeRead };
    if !server.allowed(conn, level, None) {
        return Some(crate::server::denied(server, req, level).into());
    }
    let (meta, dir) = (owner(), server.dir.clone());
    let (shared, me) = (server.shared.clone(), server.id().to_owned());
    if let Request::BotDocs(asked) = request {
        let changed = matches!(asked.action, BotDocsAction::Write | BotDocsAction::Review);
        let asked = asked.clone();
        return crate::sessions::docs_off_lock(
            server,
            conn,
            move || {
                if changed && let Some(no) = shared.refused(&dir, &me) {
                    return crate::server::failed(asked.req.clone(), no).into();
                }
                let copy = (asked.copy == Some(true) && !changed).then(|| shared.copy(&dir, &me)).flatten();
                match copy.map_or_else(|| docs::bot_docs(&dir, &meta, &asked), |kept| kept.docs(&asked)) {
                    Ok(mut out) => {
                        out.req = asked.req.clone();
                        out.session = SESSION.to_owned();
                        out.into()
                    }
                    Err(issue) => crate::server::failed(asked.req.clone(), issue).into(),
                }
            },
            move |server, answer| {
                if changed && answer.op() == "bot_docs" {
                    server.shared.poke();
                    server.info_dirty = true;
                }
            },
        );
    }
    let Request::Memory(asked) = request else { return None };
    let (asked, written) = (asked.clone(), asked.text.is_some());
    crate::sessions::docs_off_lock(
        server,
        conn,
        move || {
            if write && let Some(no) = shared.refused(&dir, &me) {
                return crate::server::failed(asked.req.clone(), no).into();
            }
            match (asked.copy == Some(true) && !write).then(|| shared.copy(&dir, &me)).flatten() {
                Some(kept) => wire::MemoryReply {
                    req: asked.req.clone(),
                    session: SESSION.to_owned(),
                    text: Some(kept.pages.get("Home.md").cloned().unwrap_or_default()),
                    copy_of: Some(kept.name.clone()),
                    ..Default::default()
                }
                .into(),
                None => crate::sessions::memory_reply(&dir, &asked, &meta),
            }
        },
        move |server, _| {
            if written {
                server.shared.poke();
                server.info_dirty = true;
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pages(of: &[&str]) -> BTreeMap<String, String> {
        of.iter().map(|p| ((*p).to_owned(), "text".to_owned())).collect()
    }

    fn other() -> Option<Keeper> {
        Some(Keeper { id: "b".into(), name: "Attic".into() })
    }

    #[test]
    fn whats_kept_is_all_of_one_refresh() {
        let shared = Shared::default();
        let dir = Path::new("/nowhere");
        assert!(!shared.kept.load().none_anywhere, "not known before the first refresh");
        shared.keep(dir, "a", BTreeMap::new(), None);
        assert!(shared.kept.load().none_anywhere);
        let before = shared.kept.load_full();
        shared.keep(dir, "a", pages(&["Home.md"]), other());
        // (one reading as it's replaced goes on with what it has)
        assert!(before.pages.is_empty() && before.none_anywhere);
        let now = shared.kept.load();
        assert_eq!((now.at.as_deref(), now.pages.len(), now.none_anywhere), (Some("b"), 1, false));
    }

    #[test]
    fn another_hosts_pages_are_a_copy_to_read_and_none_is_written_beside_them() {
        let dir = tempfile::tempdir().unwrap();
        let shared = Shared::default();
        assert!(shared.copy(dir.path(), "a").is_none() && shared.refused(dir.path(), "a").is_none());
        shared.keep(dir.path(), "a", pages(&["Home.md", "Work/Plans.md"]), other());
        let kept = shared.copy(dir.path(), "a").unwrap();
        let listed = kept.docs(&docs_ask(wire::BotDocsAction::List, None)).unwrap();
        let entries: Vec<_> = listed.entries.unwrap().into_iter().map(|e| (e.path, e.directory)).collect();
        assert_eq!(entries, [("Work".into(), true), ("Home.md".into(), false), ("Work/Plans.md".into(), false)]);
        assert_eq!(listed.copy_of.as_deref(), Some("Attic"));
        let read = kept.docs(&docs_ask(wire::BotDocsAction::Read, Some("Work/Plans.md"))).unwrap();
        assert_eq!((read.text.as_deref(), read.copy_of.as_deref()), (Some("text"), Some("Attic")));
        assert!(kept.docs(&docs_ask(wire::BotDocsAction::Read, Some("Gone.md"))).unwrap_err().contains("not found"));
        assert!(shared.refused(dir.path(), "a").unwrap().contains("Attic"));
        // (this host keeps them, or has pages of its own: no copy)
        assert!(shared.copy(dir.path(), "b").is_none());
        let own = folder(dir.path());
        fs::create_dir_all(&own).unwrap();
        fs::write(own.join("Mine.md"), "mine").unwrap();
        assert!(shared.copy(dir.path(), "a").is_none() && shared.refused(dir.path(), "a").is_none());
    }

    #[test]
    fn the_copy_is_there_after_a_restart_till_this_host_keeps_them_or_none_does() {
        let dir = tempfile::tempdir().unwrap();
        let write = |e: Exported| if let Copy::Kept { kept, same: false } = &e.copy {
            crate::atomic::write_json(&e.copy_at, &**kept, None, crate::atomic::Options::default()).unwrap();
        };
        let shared = Shared::load(dir.path());
        write(shared.keep(dir.path(), "a", pages(&["Home.md"]), other()));
        assert!(matches!(shared.keep(dir.path(), "a", pages(&["Home.md"]), other()).copy, Copy::Kept { same: true, .. }));
        let next = Shared::load(dir.path());
        assert!(next.copy(dir.path(), "a").is_some_and(|kept| kept.name == "Attic" && !kept.none_anywhere));
        assert!(matches!(next.keep(dir.path(), "a", BTreeMap::new(), None).copy, Copy::None));
    }

    #[test]
    fn it_looks_again_less_often_each_time_it_reaches_too_little_until_poked() {
        let shared = Shared::default();
        let waits: Vec<Option<u64>> = (0..5).map(|_| shared.soon().map(|d| d.as_secs())).collect();
        assert_eq!(waits, [Some(20), Some(40), Some(80), Some(160), None]);
        shared.poke();
        assert_eq!(shared.soon().map(|d| d.as_secs()), Some(20));
    }
}
