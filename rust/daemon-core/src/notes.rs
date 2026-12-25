//! Record's notebooks on this machine, as the host gives them to another's Record (op "notes"):
//! listed from records.json, changed through the Record running here if one is (record.sock), else in the file
//! itself; each Bot's docs (and the Shared notebook, where this host keeps it) listed and written as notebooks too;
//! and the edits proposed to their pages, kept by the host (edits.json: edits.rs). The notes and edit ops run one at
//! a time, in the order asked, off the host's lock.

use std::{
    fs,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use std::collections::BTreeMap;

use baude_notesync::{Book, Change, apply_changes, ok};
use baude_wire::{
    Request,
    types::{self as wire, Edit, EditStatus},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::{
    edits::{Edits, imported},
    server::{Host, Server},
    state::now,
    wording::say,
};

const LIMIT: usize = 8 * 1024 * 1024;
const BACKUP_EVERY: f64 = 600.0;
const BACKUPS: usize = 50;
/// A Bot's docs as one of this host's notebooks: its id, then the Bot's session's.
const BOT_BOOK: &str = "bot:";

/// What info says of them, and the queue their ops wait in.
pub(crate) struct Notes {
    /// (records.json's file_key, Bots' docs_key) as last looked at.
    file: Option<(String, String)>,
    /// info's notes: stamp():docs_key.
    pub seen: String,
    /// info's edits: edits.json as last written (edits_stamp).
    pub edits_seen: String,
    queue: Option<mpsc::UnboundedSender<(u64, Request, crate::server::Req)>>,
}

impl Notes {
    pub fn new() -> Self {
        #[cfg(windows)]
        if let Ok(Some(_place)) = baude_pipe::record_place(&data_dir()) {
            from_before(&before(), &data_dir());
        }
        Self {
            file: None,
            seen: stamp(),
            edits_seen: edits_stamp(),
            queue: None,
        }
    }
}

/// Record's own folder (client_core::record::data_dir).
fn records_dir() -> PathBuf {
    if let Some(dir) = std::env::var_os("RECORD_DATA").filter(|v| !v.is_empty()) {
        return dir.into();
    }
    if cfg!(target_os = "macos") {
        crate::state::home().join("Library/Application Support/Record")
    } else {
        crate::state::apps_data().join("record")
    }
}

fn data_dir() -> PathBuf {
    let d = records_dir();
    let _ = fs::create_dir_all(&d);
    d
}

/// Where the host kept Record's notebooks on Windows once: a folder of its own, where Record never looked.
#[cfg(windows)]
fn before() -> PathBuf {
    crate::state::xdg("XDG_DATA_HOME", ".local/share").join("record")
}

/// What was kept in was put in Record's folder, by who has Record's place: the notebooks Record hasn't, and the edits
/// if it has none. The file they were in stays, by another name.
#[cfg(any(windows, test))]
fn from_before(was: &Path, folder: &Path) {
    let (old, new) = (was.join("records.json"), folder.join("records.json"));
    if was == folder {
        return;
    }
    let moved = (|| {
        if old.exists() {
            let mut saved = read_at(&new)?;
            let count = saved.records.len();
            for book in read_at(&old)?.records {
                if !saved.records.iter().any(|b| b.id == book.id) {
                    saved.records.push(book);
                }
            }
            if saved.records.len() > count {
                save(&mut saved, &new)?;
            }
            fs::rename(&old, was.join("records-moved.json")).map_err(|e| e.to_string())?;
        }
        let (old, new) = (was.join("edits.json"), folder.join("edits.json"));
        if old.exists() && !new.exists() {
            fs::rename(old, new).map_err(|e| e.to_string())?;
        }
        Ok::<_, String>(())
    })();
    if let Err(e) = moved {
        eprintln!("notes: {}: {e}", was.display());
    }
}

fn records_path() -> PathBuf {
    data_dir().join("records.json")
}

fn edits_path() -> PathBuf {
    data_dir().join("edits.json")
}

/// records.json as Record keeps it: its notebooks, and the rest of what Record keeps there (its settings, Meta's
/// conversation…), kept as it is.
#[derive(Default, Serialize, Deserialize)]
struct Saved {
    #[serde(default, deserialize_with = "books_of")]
    records: Vec<Book>,
    /// The rest of records.json: Record's own data, passed through unread.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

/// records.json's notebooks: each that is one (an object), the rest left out.
fn books_of<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Book>, D::Error> {
    let Value::Array(all) = Value::deserialize(d)? else {
        return Ok(Vec::new());
    };
    Ok(all.into_iter().filter(Value::is_object).filter_map(|b| serde_json::from_value(b).ok()).collect())
}

impl Saved {
    /// Its notebooks that have an id.
    fn books(&self) -> impl Iterator<Item = &Book> {
        self.records.iter().filter(|b| !b.id.is_empty())
    }
}

/// What another machine's Record is given of a notebook: its id, name and pages.
fn shared(notebook: &Book) -> wire::Notebook {
    wire::Notebook {
        id: Some(Some(notebook.id.clone())),
        name: Some(notebook.name.clone()),
        pages: Some(notebook.pages().clone()),
    }
}

/// A notebook as shared, in a few characters.
fn digest(book: &wire::Notebook) -> String {
    digest_of(book)
}

fn digest_of(shown: &impl Serialize) -> String {
    let shown = serde_json::to_value(shown).expect("a notebook encodes");
    let text = crate::text::json_spaced_sorted(&shown); // (as Record hashes it: digests are compared)
    let mut sha = sha1_smol::Sha1::new();
    sha.update(text.as_bytes());
    sha.digest().to_string()[..16].to_owned()
}

fn read() -> Result<Saved, String> {
    read_at(&records_path())
}

fn read_at(path: &Path) -> Result<Saved, String> {
    match fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<Value>(&bytes).map_err(|e| format!("records.json: {e}"))? {
            saved @ Value::Object(_) => serde_json::from_value(saved).map_err(|e| format!("records.json: {e}")),
            _ => Ok(Saved::default()),
        },
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Saved::default()),
        Err(e) => Err(format!("records.json: {}", crate::state::os_text(&e, Some(path)))),
    }
}

/// records.json as written last (when, how big); "" with none.
fn file_key() -> String {
    fs::metadata(records_dir().join("records.json"))
        .map(|st| format!("{}:{}", crate::platform::mtime_ns(&st), st.len()))
        .unwrap_or_default()
}

/// The notebooks here as they are, in a word.
fn stamp() -> String {
    #[derive(Serialize)]
    struct Stamped {
        books: Vec<wire::Notebook>,
    }
    let Some(kept) = fs::read(records_dir().join("records.json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
        .filter(Value::is_object)
        .and_then(|kept| serde_json::from_value::<Saved>(kept).ok())
    else {
        return String::new();
    };
    digest_of(&Stamped { books: kept.books().map(shared).collect() })
}

/// edits.json as written last, in a word.
fn edits_stamp() -> String {
    fs::metadata(records_dir().join("edits.json"))
        .map(|st| format!("{}:{}", crate::platform::mtime_ns(&st), st.len()))
        .unwrap_or_default()
}

/// What the host's look at records.json and Bots' docs starts from, taken under the lock: each Bot's docs folder and
/// what was seen last.
pub(crate) struct Asked {
    dirs: Vec<PathBuf>,
    was: Option<(String, String)>,
}

pub(crate) fn asked(server: &Server) -> Asked {
    Asked {
        dirs: crate::bot::docs_dirs(&server.dir, &server.sessions),
        was: server.notes.file.clone(),
    }
}

/// The look itself, off the lock (docs_key's walk): records.json and the Bots' docs as written now,
/// and info's notes as they'd say them if that's changed (each Bot's memory read again too, for its chats' starts:
/// bot::look_memories).
pub(crate) fn looked(asked: Asked) -> Option<((String, String), String)> {
    crate::bot::look_memories(&asked.dirs);
    let written = (file_key(), crate::bot::docs_key(&asked.dirs));
    if asked.was.as_ref() == Some(&written) {
        return None;
    }
    let seen = format!("{}:{}", stamp(), written.1);
    Some((written, seen))
}

/// What looked saw, kept (under the lock): info's notes said anew once they change.
pub(crate) fn seen(server: &mut Server, looked: Option<((String, String), String)>) {
    let Some((written, seen)) = looked else {
        return;
    };
    server.notes.file = Some(written);
    if seen != server.notes.seen {
        server.notes.seen = seen;
        server.info_dirty = true;
    }
}

/// The notebooks here the asker hasn't as they are (have: theirs, by id, as digests), and every one's id.
fn listing(have: &BTreeMap<String, String>) -> Result<(Vec<wire::Notebook>, Vec<String>), String> {
    let saved = read()?;
    let books: Vec<wire::Notebook> = saved.books().map(shared).collect();
    let ids = saved.books().map(|b| b.id.clone()).collect();
    let sent: Vec<wire::Notebook> = books.into_iter().filter(|b| !had(have, b)).collect();
    if serde_json::to_string(&sent).unwrap_or_default().len() > LIMIT {
        return Err(say("host_errors.notebooks_too_big", &[]));
    }
    Ok((sent, ids))
}

/// The asker has it as it is.
fn had(have: &BTreeMap<String, String>, book: &wire::Notebook) -> bool {
    let id = book.id.clone().flatten().unwrap_or_default();
    have.get(&id).is_some_and(|d| *d == digest(book))
}

// ---- writes (apply: baude-notesync's, shared with Record)

/// Pages moved or renamed: {notebook id: {old name: new name}}.
type Moved = BTreeMap<String, BTreeMap<String, String>>;

/// The changes handed to the Record running here: Some(whether it took them), None if none's running.
fn hand_over(changes: &[Change]) -> Option<bool> {
    #[derive(Serialize)]
    struct Handed<'a> {
        notes: &'a [Change],
    }
    let mut line = serde_json::to_vec(&Handed { notes: changes }).ok()?;
    line.push(b'\n');
    let socket = baude_pipe::record_socket(&data_dir());
    match baude_pipe::ask_line(&socket, &line, Duration::from_secs(5)) {
        Ok(said) => Some(said.trim_ascii() == b"notes"),
        // (there's one, that didn't answer: it has its own copy of them, which it'd write over the file)
        Err(_) => baude_pipe::answers(&socket).then_some(false),
    }
}

/// How long a Record that's starting is waited for, to hand it changes.
const STARTING: Duration = Duration::from_secs(5);

/// records.json copied to backups/records-<time>.json first, as Record's Store does.
fn backup(path: &Path) {
    if !path.exists() {
        return;
    }
    let folder = path.parent().unwrap_or(Path::new(".")).join("backups");
    let made = (|| -> std::io::Result<()> {
        fs::create_dir_all(&folder)?;
        let mut kept: Vec<String> = fs::read_dir(&folder)?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.starts_with("records-") && n.ends_with(".json"))
            .collect();
        kept.sort();
        if let Some(last) = kept.last() {
            let age = fs::metadata(folder.join(last))?
                .modified()?
                .elapsed()
                .map_or(0.0, |d| d.as_secs_f64());
            if age < BACKUP_EVERY {
                return Ok(());
            }
        }
        fs::copy(path, folder.join(format!("records-{}.json", local_time())))?;
        for old in &kept[..(kept.len() + 1).saturating_sub(BACKUPS)] {
            fs::remove_file(folder.join(old))?;
        }
        Ok(())
    })();
    if let Err(e) = made {
        eprintln!("notes: no backup of records.json: {e}");
    }
}

/// time.strftime("%Y%m%d-%H%M%S"), in local time.
fn local_time() -> String {
    let z = crate::platform::local_zoned(now() as i64);
    format!(
        "{:04}{:02}{:02}-{:02}{:02}{:02}",
        z.year(),
        z.month(),
        z.day(),
        z.hour(),
        z.minute(),
        z.second()
    )
}

fn save(saved: &mut Saved, path: &Path) -> Result<(), String> {
    backup(path);
    saved.rest.entry("notes").or_insert_with(|| json!("markdown"));
    let saved = serde_json::to_value(&*saved).map_err(|e| format!("records.json: {e}"))?;
    match crate::atomic::write_json(path, &saved, Some(1), crate::atomic::Options::default()) {
        Ok(true) => Ok(()),
        Ok(false) => Err("the disk is full".into()),
        Err(e) => Err(format!("records.json: {}", crate::state::os_text(&e, Some(path)))),
    }
}

/// The changes made: handed to the Record running here, else written to records.json. (the ids done, by whom)
fn write_changes(changes: &[Change]) -> Result<(Vec<String>, Option<&'static str>), String> {
    if changes.is_empty() {
        return Ok((Vec::new(), None));
    }
    let end = Instant::now() + STARTING;
    // (Record's own place held while the file's written: one that starts reads it after)
    let _place = loop {
        if let Some(took) = hand_over(changes) {
            return if took {
                Ok((changes.iter().map(|c| c.id.clone()).collect(), Some("record")))
            } else {
                Err(say("host_errors.changes_not_taken", &[]))
            };
        }
        match baude_pipe::record_place(&data_dir()) {
            Ok(None) if Instant::now() >= end => return Err(say("host_errors.changes_not_taken", &[])),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Ok(place) => break place,
            // (its folder can't be written to: so says the write)
            Err(_) => break None,
        }
    };
    #[cfg(windows)]
    if _place.is_some() {
        from_before(&before(), &data_dir());
    }
    let path = records_path();
    let mut saved = read()?;
    let before = saved.records.clone();
    let done = apply_changes(&mut saved.records, changes);
    if saved.records == before {
        return Ok((done, None));
    }
    save(&mut saved, &path)?;
    Ok((done, Some("file")))
}

#[derive(Default, Serialize, Deserialize)]
struct EditsFile {
    #[serde(default, deserialize_with = "crate::given::each")]
    edits: Vec<Edit>,
}

fn edits_read(saved: &Saved) -> Result<Vec<Edit>, String> {
    match fs::read(edits_path()) {
        Ok(bytes) => Ok(serde_json::from_slice::<EditsFile>(&bytes).map_err(|e| e.to_string())?.edits),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let edits = imported(&saved.records, &saved.rest);
            edits_write(&edits).map_err(|e| e.to_string())?;
            Ok(edits)
        }
        Err(e) => Err(crate::state::os_text(&e, Some(&edits_path()))),
    }
}

fn edits_write(edits: &[Edit]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&EditsFile { edits: edits.to_vec() }).unwrap_or_default();
    crate::atomic::write(&edits_path(), text.as_bytes(), crate::atomic::Options { mode: None, strict: true }).map(|_| ())
}

/// The edits waiting on pages moved, moved with them.
fn edits_moved(moved: &Moved) -> Result<(), String> {
    let saved = read().map_err(|e| format!("Record's store here: {e}"))?;
    let mut edits = edits_read(&saved).map_err(|e| format!("Record's store here: {e}"))?;
    let mut changed = false;
    for e in &mut edits {
        if let Some(to) = moved.get(&e.notebook).and_then(|pages| pages.get(&e.page))
            && e.status == EditStatus::Pending
            && *to != e.page
        {
            e.page = to.clone();
            changed = true;
        }
    }
    if changed {
        edits_write(&edits).map_err(|e| format!("edits.json: {e}"))?;
    }
    Ok(())
}

/// notes write, for Record's own notebooks: (the ids done, by whom).
fn write(changes: &[Change], moved: Option<&Moved>) -> Result<(Vec<String>, Option<&'static str>), String> {
    if !ok(changes) {
        return Err("not changes to notebooks".into());
    }
    let out = write_changes(changes)?;
    if let Some(moved) = moved.filter(|m| !m.is_empty()) {
        edits_moved(moved)?;
    }
    Ok(out)
}

/// An edit op, its answer.
fn edit_op(request: &Request) -> Result<baude_wire::Outgoing, String> {
    let saved = read().map_err(|e| format!("Record's store here: {e}"))?;
    let mut edits = edits_read(&saved).map_err(|e| format!("Record's store here: {e}"))?;
    let mut tools = Edits::new(&mut edits, &saved.records);
    enum Answer {
        Edit(wire::EditReply),
        Edits(wire::EditsReply),
    }
    let answer = match request {
        Request::EditPropose(m) => Answer::Edit(tools.propose(m)?),
        Request::EditRevise(m) => Answer::Edit(tools.revise(m)?),
        Request::EditWithdraw(m) => Answer::Edit(tools.withdraw(m)?),
        Request::EditDecide(m) => Answer::Edit(tools.decide(m)?),
        Request::EditAdopt(m) => Answer::Edits(tools.adopt(m)),
        Request::Edits(m) => Answer::Edits(tools.listed(m)?),
        _ => return Err("not an edit op".into()),
    };
    if tools.changed {
        edits_write(&edits).map_err(|e| format!("edits.json: {e}"))?;
    }
    Ok(match answer {
        Answer::Edit(reply) => wire::EditReply { req: request.req().cloned().map(Some), ..reply }.into(),
        Answer::Edits(reply) => {
            wire::EditsReply { req: request.req().cloned().map(Some), stamp: Some(edits_stamp()), ..reply }.into()
        }
    })
}

// ---- Bots' docs as notebooks

/// Every Bot's docs here as notebooks are (and the Shared notebook, where it's this host's to show): what's to be read,
/// (each Bot's notebook id, name and folder; the Shared notebook's folder, if it's here's), read after
/// (read_bot_notebooks).
struct BotBooks {
    bots: Vec<(String, String, std::path::PathBuf)>,
    shared: Option<std::path::PathBuf>,
}

fn bot_books(fixed: &crate::ownwatch::Fixed) -> BotBooks {
    let chats = fixed.chats.all();
    let mut bots: Vec<&crate::meta::SessionMeta> = chats
        .iter()
        .map(|chat| &**chat)
        .filter(|chat| chat.bot.is_some() && !chat.archived)
        .collect();
    bots.sort_by(|a, b| a.created.total_cmp(&b.created));
    BotBooks {
        bots: bots
            .into_iter()
            .map(|chat| {
                let name = chat.bot_name().filter(|n| !n.is_empty()).unwrap_or("Bot");
                (
                    format!("{BOT_BOOK}{}", chat.id),
                    format!("{name} (Bot)"),
                    crate::state::bot_dir(&fixed.dir, chat),
                )
            })
            .collect(),
        shared: fixed.shared.here(&fixed.id).then(|| fixed.dir.clone()),
    }
}

fn read_bot_notebooks(books: BotBooks) -> Vec<wire::Notebook> {
    let mut out = Vec::new();
    for (id, name, folder) in books.bots {
        let docs = folder.join("docs");
        if docs.is_dir() {
            let _ = crate::docs::docs_folder(&folder);
        }
        let mut pages = BTreeMap::new();
        for path in crate::docs::local_list(&docs) {
            if let Some(page) = path.strip_suffix(".md")
                && let Ok(text) = fs::read_to_string(docs.join(&path))
            {
                pages.insert(page.replace('/', ":"), text);
            }
        }
        out.push(wire::Notebook { id: Some(Some(id)), name: Some(name), pages: Some(pages) });
    }
    out.extend(books.shared.map(|dir| crate::shared::notebook_read(&dir)));
    out
}

fn bot_targets(changes: Vec<Change>, lookup: impl Fn(&str) -> Option<crate::meta::SessionMeta>)
    -> Vec<(Change, crate::meta::SessionMeta)>
{
    changes.into_iter().filter_map(|c| {
        let sid = c.id.strip_prefix(BOT_BOOK)?;
        let meta = if sid == crate::shared::SESSION { crate::shared::owner() } else { lookup(sid)? };
        Some((c, meta))
    }).collect()
}

/// Record's changes to Bots' docs (ids bot:<session>): each page written, or deleted (None). The ids done; whether the
/// Shared notebook's changed. Given each Bot's meta (taken under the host's lock); run off it, one at a time.
type BotWrites = (Vec<String>, bool, BTreeMap<String, String>, BTreeMap<String, Vec<String>>);

fn write_bot_notebooks(
    dir: &std::path::Path,
    changes: &[(Change, crate::meta::SessionMeta)],
) -> Result<BotWrites, String> {
    write_checked(dir, changes, |_| {})
}

fn write_checked(
    dir: &std::path::Path,
    changes: &[(Change, crate::meta::SessionMeta)],
    before_write: impl Fn(&std::path::Path),
) -> Result<BotWrites, String> {
    let mut partial: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut done = Vec::new();
    let mut shared = false;
    let mut conflicts = BTreeMap::new();
    'notebook: for (c, meta) in changes {
        let sid = &c.id[BOT_BOOK.len()..];
        if meta.bot.is_none() {
            continue;
        }
        let folder = crate::state::bot_dir(dir, meta);
        let docs = crate::docs::docs_folder(&folder)?;
        let was = c.was.as_ref().and_then(Option::as_ref);
        // Preflight the entire notebook under the docs lock. A conflict on
        // the final page must not leave the preceding pages half applied.
        let mut writes = Vec::new();
        for (page, text) in c.pages.clone().flatten().unwrap_or_default() {
            let path = format!("{}.md", page.replace(':', "/"));
            let target = crate::docs::doc_path(&docs, Some(&path))?;
            let current = crate::docs::text_at(&target)?;
            if text == current { continue; }
            let base = was.and_then(|pages| pages.get(&page));
            let next = if current.as_ref() == base || (base.is_none() && current.as_deref() == Some("")) {
                text
            } else if let (Some(base), Some(here), Some(edit)) = (base, current.as_ref(), text.as_ref()) {
                let Some(merged) = baude_notesync::clean_merge(base, here, edit) else {
                    conflicts.insert(c.id.clone(), page); continue 'notebook;
                };
                Some(merged)
            } else {
                conflicts.insert(c.id.clone(), page); continue 'notebook;
            };
            if next.is_none() && page == "Home" { conflicts.insert(c.id.clone(), page); continue 'notebook; }
            writes.push((page, path, current, next));
        }
        for (page, path, checked, text) in writes {
            // File tools may run while an earlier page is being versioned.
            let target = crate::docs::doc_path(&docs, Some(&path))?;
            before_write(&target);
            if crate::docs::text_at(&target)? != checked {
                conflicts.insert(c.id.clone(), page);
                continue 'notebook;
            }
            match text {
                None => {
                    if target.symlink_metadata().is_ok_and(|m| m.is_file()) && page != "Home" {
                        fs::remove_file(&target).map_err(|e| crate::state::os_text(&e, Some(&target)))?;
                        crate::docs::version(&folder)?;
                    }
                }
                Some(text) => {
                    let write = baude_wire::types::BotDocs {
                        session: sid.to_owned(),
                        action: baude_wire::types::BotDocsAction::Write,
                        path: Some(path),
                        text: Some(text),
                        ..Default::default()
                    };
                    crate::docs::bot_docs(dir, meta, &write)?;
                }
            }
            shared |= sid == crate::shared::SESSION;
            partial.entry(c.id.clone()).or_default().push(page);
        }
        partial.remove(&c.id);
        done.push(c.id.clone());
    }
    Ok((done, shared, conflicts, partial))
}

/// notes: written (Record's notebooks here, and Bots' docs), or listed.
async fn notes(host: &Host, asked: wire::Notes) -> Result<wire::NotesReply, String> {
    let mut reply = wire::NotesReply { req: asked.req.clone(), ..Default::default() };
    if asked.action.as_deref() == Some("write") {
        let changes = asked.changes.clone().unwrap_or_default();
        let (bots, rest): (Vec<Change>, Vec<Change>) = if ok(&changes) {
            changes.into_iter().partition(|c| c.id.starts_with(BOT_BOOK))
        } else {
            (Vec::new(), changes)
        };
        let moved = asked.moved.clone();
        let wrote = tokio::task::spawn_blocking(move || write(&rest, moved.as_ref()))
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
        let (mut done, by) = match wrote {
            Ok(wrote) => wrote,
            Err(e) => return Ok(wire::NotesReply { error: Some(e), ..reply }),
        };
        if !bots.is_empty() {
            let dir = host.fixed.dir.clone();
            let metas = bot_targets(bots, |sid| host.fixed.chats.get(sid).map(|chat| crate::meta::SessionMeta::clone(&chat)));
            let (kept, me) = (host.fixed.shared.clone(), host.fixed.id.clone());
            let wrote = tokio::task::spawn_blocking(move || {
                // (the Shared docs another host keeps aren't written here: the rest is)
                let mut metas = metas;
                let refused = metas.iter().any(|(_, m)| m.shared).then(|| kept.refused(&dir, &me)).flatten();
                metas.retain(|(_, m)| !m.shared || refused.is_none());
                crate::docs::one_at_a_time(|| write_bot_notebooks(&dir, &metas)).map(|wrote| (wrote, refused))
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            let ((more, shared, conflicts, partial), refused) = wrote?;
            reply.error = refused;
            if !partial.is_empty() { reply.written_pages = Some(partial); }
            if let Some(page) = conflicts.values().next() {
                reply.error = Some(crate::wording::say_with("hosts.page_conflict", &[("page", page.as_str().into())]));
                reply.conflicts = Some(conflicts);
            }
            if shared {
                host.fixed.shared.poke();
            }
            done.extend(more);
        }
        reply.done = Some(done);
        reply.by = by.map(str::to_owned);
        return Ok(reply);
    }
    let have = asked.have.clone().unwrap_or_default();
    let looked = have.clone();
    let listed = tokio::task::spawn_blocking(move || listing(&looked)).await.unwrap_or_else(|e| Err(e.to_string()));
    let (mut sent, mut ids) = match listed {
        Ok(listed) => listed,
        Err(e) => return Ok(wire::NotesReply { notebooks: Some(Vec::new()), error: Some(e), ..reply }),
    };
    let wanted = bot_books(&host.fixed);
    let books = tokio::task::spawn_blocking(move || crate::docs::one_at_a_time(|| read_bot_notebooks(wanted)))
        .await
        .unwrap_or_default();
    ids.extend(books.iter().map(|b| b.id.clone().flatten().unwrap_or_default()));
    sent.extend(books.into_iter().filter(|b| !had(&have, b)));
    reply.notebooks = Some(sent);
    reply.ids = Some(ids);
    Ok(reply)
}

/// One notes or edit op, off the lock but for what's the host's (its Bots' docs): its answer, or why it couldn't be.
async fn run(host: &Host, request: Request) -> Result<baude_wire::Outgoing, String> {
    match request {
        Request::Notes(asked) => notes(host, asked).await.map(Into::into),
        request => tokio::task::spawn_blocking(move || edit_op(&request)).await.unwrap_or_else(|e| Err(e.to_string())),
    }
}

/// Whether a request is one run here (notes and the edit ops).
pub(crate) fn takes(request: &Request) -> bool {
    matches!(
        request,
        Request::Notes(_)
            | Request::EditPropose(_)
            | Request::EditRevise(_)
            | Request::EditWithdraw(_)
            | Request::EditDecide(_)
            | Request::EditAdopt(_)
            | Request::Edits(_)
    )
}

/// A notes or edit op: queued, answered once those before it are.
pub(crate) fn op(host: &Host, server: &mut Server, conn: u64, request: &Request, req: crate::server::Req) {
    if server.notes.queue.is_none() {
        let (tx, mut rx) = mpsc::unbounded_channel::<(u64, Request, crate::server::Req)>();
        server.notes.queue = Some(tx);
        let host = host.clone();
        tokio::spawn(async move {
            while let Some((conn, request, req)) = rx.recv().await {
                let answer = run(&host, request).await.unwrap_or_else(|e| crate::server::failed(req, e).into());
                let mut server = host.lock().unwrap();
                let seen = edits_stamp();
                if seen != server.notes.edits_seen {
                    server.notes.edits_seen = seen;
                    server.info_dirty = true;
                }
                server.send(conn, answer);
            }
        });
    }
    let _ = server.notes.queue.as_ref().unwrap().send((conn, request.clone(), req));
}

#[cfg(test)]
mod hosted_tests {
    use super::*;

    #[test]
    fn what_was_kept_elsewhere_comes_to_records_folder_and_nothing_there_is_replaced() {
        let temp = tempfile::tempdir().unwrap();
        let (was, folder) = (temp.path().join("was"), temp.path().join("record"));
        let book = |id: &str, text: &str| json!({"id": id, "name": id, "pages": {"Home": text}});
        for (dir, books) in [(&was, [book("trip", "old"), book("far", "sent here")].to_vec()), (&folder, [book("trip", "new")].to_vec())] {
            fs::create_dir(dir).unwrap();
            fs::write(dir.join("records.json"), json!({"zoom": 1.5, "records": books}).to_string()).unwrap();
        }
        fs::write(was.join("edits.json"), "edits").unwrap();
        for _ in 0..2 {
            from_before(&was, &folder);
            let now = serde_json::to_value(read_at(&folder.join("records.json")).unwrap()).unwrap();
            assert_eq!(now["zoom"], 1.5);
            assert_eq!(now["records"], json!([book("trip", "new"), book("far", "sent here")]));
        }
        assert_eq!(read_at(&was.join("records-moved.json")).unwrap().records.len(), 2);
        assert!(!was.join("records.json").exists());
        assert_eq!(fs::read_to_string(folder.join("edits.json")).unwrap(), "edits");
    }

    #[test]
    fn stale_document_edits_merge_or_leave_the_whole_notebook_unchanged() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let meta = crate::shared::owner();
        let docs = crate::docs::docs_folder(&crate::state::bot_dir(dir, &meta)).unwrap();
        let path = docs.join("Plan.md");
        let change = |text: &str| Change {
            id: format!("{BOT_BOOK}{}", crate::shared::SESSION),
            was: Some(Some(BTreeMap::from([("Plan".into(), "one\ntwo\nthree".into())]))),
            pages: Some(Some(BTreeMap::from([
                ("Extra".into(), Some("new".into())), ("Plan".into(), Some(text.into()))
            ]))),
            name: None, new: None, drop: None,
        };
        fs::write(&path, "ONE\ntwo\nthree").unwrap();
        let result = write_bot_notebooks(dir, &[(change("other\ntwo\nthree"), meta.clone())]).unwrap();
        assert_eq!(result.2.values().next().map(String::as_str), Some("Plan"));
        assert!(result.0.is_empty());
        assert!(!docs.join("Extra.md").exists());
        assert_eq!(fs::read_to_string(&path).unwrap(), "ONE\ntwo\nthree");
        let result = write_bot_notebooks(dir, &[(change("one\ntwo\nTHREE"), meta)]).unwrap();
        assert!(result.2.is_empty());
        assert_eq!(result.0.len(), 1);
        assert_eq!(fs::read_to_string(path).unwrap(), "ONE\ntwo\nTHREE");
    }

    #[test]
    fn bot_first_write_stale_delete_and_missing_session() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let mut bot = crate::shared::owner();
        bot.shared = false;
        bot.id = "studio".into();
        let page = |id: &str, name: &str, text: Option<&str>| Change {
            id: format!("{BOT_BOOK}{id}"), name: None, new: None, drop: None, was: None,
            pages: Some(Some(BTreeMap::from([(name.into(), text.map(str::to_owned))]))),
        };
        let targets = bot_targets(vec![page("missing", "Home", Some("x")), page("studio", "Home", Some("first"))],
            |sid| (sid == "studio").then(|| bot.clone()));
        let (done, _, conflicts, _) = write_bot_notebooks(dir, &targets).unwrap();
        assert_eq!(done, ["bot:studio"]);
        assert!(conflicts.is_empty());
        let docs = crate::state::bot_dir(dir, &bot).join("docs");
        assert_eq!(fs::read_to_string(docs.join("Home.md")).unwrap(), "first");
        fs::write(docs.join("Plan.md"), "host").unwrap();
        let (done, _, conflicts, _) = write_bot_notebooks(dir, &[
            (page("studio", "Plan", Some("stale")), bot.clone()),
            (page(crate::shared::SESSION, "Home", Some("later")), crate::shared::owner()),
        ]).unwrap();
        assert_eq!(conflicts["bot:studio"], "Plan");
        assert_eq!(done.len(), 1);
        let mut delete = page("studio", "Plan", None);
        delete.was = Some(Some(BTreeMap::from([("Plan".into(), "old".into())])));
        assert!(write_bot_notebooks(dir, &[(delete.clone(), bot.clone())]).unwrap().0.is_empty());
        assert_eq!(fs::read_to_string(docs.join("Plan.md")).unwrap(), "host");
        delete.was = Some(Some(BTreeMap::from([("Plan".into(), "host".into())])));
        assert_eq!(write_bot_notebooks(dir, &[(delete, bot)]).unwrap().0.len(), 1);
        assert!(!docs.join("Plan.md").exists());
    }

    #[test]
    fn external_change_after_preflight_reports_written_shared_pages() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path();
        let meta = crate::shared::owner();
        let id = format!("{BOT_BOOK}{}", crate::shared::SESSION);
        let mut change = Change {
            id: id.clone(), name: None, new: None, was: None, drop: None,
            pages: Some(Some(BTreeMap::from([("A".into(),Some("first".into())),("B".into(),Some("second".into()))]))),
        };
        let (done, shared, conflicts, partial) = write_checked(dir,&[(change.clone(),meta.clone())],|path| {
            if path.ends_with("B.md") { fs::write(path,"external").unwrap(); }
        }).unwrap();
        assert!(done.is_empty());
        assert!(shared);
        assert_eq!(conflicts[&id], "B");
        assert_eq!(partial[&id], ["A"]);
        let docs = crate::state::bot_dir(dir,&meta).join("docs");
        assert_eq!(fs::read_to_string(docs.join("B.md")).unwrap(),"external");
        fs::write(docs.join("B.md"), "  ").unwrap();
        change.pages = Some(Some(BTreeMap::from([("B".into(),Some("new".into()))])));
        assert_eq!(write_bot_notebooks(dir,&[(change,meta)]).unwrap().2[&id],"B");
    }
}
