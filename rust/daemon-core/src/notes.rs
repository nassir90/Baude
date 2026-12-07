//! Record's notebooks on this machine, as the host gives them to another's Record (Python's notes.py, op "notes"):
//! listed from records.json, changed through the Record running here if one is (record.sock), else in the file
//! itself; each Bot's docs (and the Shared notebook, where this host keeps it) listed and written as notebooks too;
//! and the edits proposed to their pages, kept by the host (edits.json: edits.rs). The notes and edit ops run one at
//! a time, in the order asked, off the host's lock (Python's _notes thread).

use std::{
    fs,
    path::{Path, PathBuf},
};
#[cfg(unix)]
use std::{
    io::{Read, Write},
    os::unix::net::UnixStream,
    time::Duration,
};

use serde_json::{Map, Value, json};
use tokio::sync::mpsc;

use crate::{
    edits::{Edits, imported},
    server::{Host, Server, error, reply},
    state::{now, truthy},
    wording::say,
};

const LIMIT: usize = 8 * 1024 * 1024;
const BACKUP_EVERY: f64 = 600.0;
const BACKUPS: usize = 50;
/// A Bot's docs as one of this host's notebooks: its id, then the Bot's session's.
const BOT_BOOK: &str = "bot:";
/// The ops run here.
pub(crate) const OPS: &[&str] = &[
    "notes",
    "edit_propose",
    "edit_revise",
    "edit_withdraw",
    "edit_decide",
    "edit_adopt",
    "edits",
];

/// What info says of them, and the queue their ops wait in.
pub(crate) struct Notes {
    /// (records.json's file_key, Bots' docs_key) as last looked at.
    file: Option<(String, String)>,
    /// info's notes: stamp():docs_key.
    pub seen: String,
    /// info's edits: edits.json as last written (edits_stamp).
    pub edits_seen: String,
    queue: Option<mpsc::UnboundedSender<(u64, Value)>>,
}

impl Notes {
    pub fn new() -> Self {
        Self {
            file: None,
            seen: stamp(),
            edits_seen: edits_stamp(),
            queue: None,
        }
    }
}

fn own_data_dir(app: &str) -> PathBuf {
    if cfg!(target_os = "macos") {
        crate::state::home()
            .join("Library/Application Support")
            .join(app)
    } else {
        crate::state::xdg("XDG_DATA_HOME", ".local/share").join(app.to_lowercase())
    }
}

fn records_dir() -> PathBuf {
    std::env::var_os("RECORD_DATA").map_or_else(|| own_data_dir("Record"), PathBuf::from)
}

fn data_dir() -> PathBuf {
    let d = records_dir();
    let _ = fs::create_dir_all(&d);
    d
}

fn records_path() -> PathBuf {
    data_dir().join("records.json")
}

fn edits_path() -> PathBuf {
    data_dir().join("edits.json")
}

/// What another machine's Record is given of a notebook: its id, name and pages.
fn shared(notebook: &Value) -> Value {
    let pages: Map<String, Value> = notebook["pages"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), json!(crate::text::str_of(v))))
        .collect();
    let name = if truthy(&notebook["name"]) {
        notebook["name"].clone()
    } else {
        json!("")
    };
    json!({"id": notebook["id"], "name": name, "pages": pages})
}

/// A notebook as shared, in a few characters.
pub(crate) fn digest(book: &Value) -> String {
    let text = crate::text::json_spaced_sorted(book); // (as Python Record hashes it: digests are compared)
    let mut sha = sha1_smol::Sha1::new();
    sha.update(text.as_bytes());
    sha.digest().to_string()[..16].to_owned()
}

fn read() -> Result<Value, String> {
    match fs::read(records_path()) {
        Ok(bytes) => {
            let saved: Value =
                serde_json::from_slice(&bytes).map_err(|e| format!("records.json: {e}"))?;
            Ok(if saved.is_object() { saved } else { json!({}) })
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(e) => Err(format!(
            "records.json: {}",
            crate::state::os_text(&e, Some(&records_path()))
        )),
    }
}

fn books(saved: &Value) -> Vec<Value> {
    saved["records"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|t| t.is_object() && truthy(&t["id"]))
        .cloned()
        .collect()
}

/// records.json as written last (when, how big); "" with none.
fn file_key() -> String {
    fs::metadata(records_dir().join("records.json"))
        .map(|st| format!("{}:{}", crate::platform::mtime_ns(&st), st.len()))
        .unwrap_or_default()
}

/// The notebooks here as they are, in a word.
fn stamp() -> String {
    let Some(kept) =
        crate::state::read_json(&records_dir().join("records.json")).filter(Value::is_object)
    else {
        return String::new();
    };
    let books: Vec<Value> = books(&kept).iter().map(shared).collect();
    digest(&json!({"books": books}))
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

/// The look itself, off the lock (Python's _look, docs_key's walk): records.json and the Bots' docs as written now,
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

fn listing(have: &Value) -> Value {
    let saved = match read() {
        Ok(saved) => saved,
        Err(e) => return json!({"notebooks": [], "error": e}),
    };
    let books: Vec<Value> = books(&saved).iter().map(shared).collect();
    let sent: Vec<Value> = books
        .iter()
        .filter(|b| have.get(s(&b["id"])) != Some(&json!(digest(b))))
        .cloned()
        .collect();
    if serde_json::to_string(&sent).unwrap_or_default().len() > LIMIT {
        return json!({"notebooks": [], "error": say("host_errors.notebooks_too_big", &[])});
    }
    let ids: Vec<Value> = books.iter().map(|b| b["id"].clone()).collect();
    json!({"notebooks": sent, "ids": ids})
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

// ---- writes (merge3, changes_ok and apply: baude-notesync's, shared with Record)

use baude_notesync::{apply, changes_ok};

fn moved_ok(moved: &Value) -> bool {
    moved.is_null()
        || moved.as_object().is_some_and(|m| {
            m.values().all(|v| {
                v.as_object()
                    .is_some_and(|names| names.values().all(Value::is_string))
            })
        })
}

/// The changes handed to the Record running here: Some(whether it took them), None if none's running.
#[cfg(unix)]
fn hand_over(changes: &Value) -> Option<bool> {
    let mut c = UnixStream::connect(data_dir().join("record.sock")).ok()?;
    let _ = c.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = c.set_write_timeout(Some(Duration::from_secs(5)));
    c.write_all(
        format!(
            "{}\n",
            serde_json::to_string(&json!({"notes": changes})).unwrap_or_default()
        )
        .as_bytes(),
    )
    .ok()?;
    let mut said = [0u8; 64];
    let n = c.read(&mut said).ok()?;
    Some(str::trim(&String::from_utf8_lossy(&said[..n])) == "notes")
}

#[cfg(not(unix))]
fn hand_over(_changes: &Value) -> Option<bool> {
    // Record's live handover socket (record.sock) isn't on Windows yet: write records.json directly.
    None
}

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

fn save(saved: &mut Value, path: &Path) -> Option<String> {
    backup(path);
    if saved.get("notes").is_none() {
        saved["notes"] = json!("markdown");
    }
    match crate::atomic::write_json(path, saved, Some(1), crate::atomic::Options::default()) {
        Ok(true) => None,
        Ok(false) => Some("the disk is full".into()),
        Err(e) => Some(format!(
            "records.json: {}",
            crate::state::os_text(&e, Some(path))
        )),
    }
}

fn write_changes(changes: &[Value]) -> Value {
    if changes.is_empty() {
        return json!({"done": []});
    }
    if let Some(took) = hand_over(&json!(changes)) {
        return if took {
            json!({"done": changes.iter().map(|c| c["id"].clone()).collect::<Vec<_>>(), "by": "record"})
        } else {
            json!({"error": say("host_errors.changes_not_taken", &[])})
        };
    }
    let path = records_path();
    let mut saved = match read() {
        Ok(saved) => saved,
        Err(e) => return json!({"error": e}),
    };
    if !saved["records"].is_array() {
        saved["records"] = json!([]);
    }
    let before = saved["records"].clone();
    let mut books = saved["records"].as_array().cloned().unwrap_or_default();
    let done = apply(&mut books, changes);
    saved["records"] = json!(books);
    if saved["records"] == before {
        return json!({"done": done});
    }
    if let Some(e) = save(&mut saved, &path) {
        return json!({"error": e});
    }
    json!({"done": done, "by": "file"})
}

fn edits_read(saved: &Value) -> Result<Vec<Value>, String> {
    match fs::read(edits_path()) {
        Ok(bytes) => {
            let got: Value = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
            Ok(got["edits"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|e| e.is_object())
                .cloned()
                .collect())
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let edits = imported(saved);
            edits_write(&edits).map_err(|e| e.to_string())?;
            Ok(edits)
        }
        Err(e) => Err(crate::state::os_text(&e, Some(&edits_path()))),
    }
}

fn edits_write(edits: &[Value]) -> std::io::Result<()> {
    let text = serde_json::to_string_pretty(&json!({"edits": edits})).unwrap_or_default();
    crate::atomic::write(
        &edits_path(),
        text.as_bytes(),
        crate::atomic::Options {
            mode: None,
            strict: true,
        },
    )
    .map(|_| ())
}

fn edits_moved(moved: &Value) -> Option<String> {
    let saved = match read() {
        Ok(saved) => saved,
        Err(e) => return Some(format!("Record's store here: {e}")),
    };
    let mut edits = match edits_read(&saved) {
        Ok(edits) => edits,
        Err(e) => return Some(format!("Record's store here: {e}")),
    };
    let mut changed = false;
    for e in &mut edits {
        let to = &moved[s(&e["notebook"])][s(&e["page"])];
        if e["status"] == "pending" && to.is_string() && *to != e["page"] {
            e["page"] = to.clone();
            changed = true;
        }
    }
    if changed && let Err(err) = edits_write(&edits) {
        return Some(format!("edits.json: {err}"));
    }
    None
}

fn write(changes: &Value, moved: &Value) -> Value {
    if !changes_ok(changes) || !moved_ok(moved) {
        return json!({"error": "not changes to notebooks"});
    }
    let out = write_changes(changes.as_array().unwrap());
    if truthy(moved)
        && out.get("error").is_none()
        && let Some(e) = edits_moved(moved)
    {
        return json!({"error": e});
    }
    out
}

fn edit_op(msg: &Value) -> (&'static str, Value) {
    let (saved, mut edits) = match read().and_then(|saved| edits_read(&saved).map(|e| (saved, e))) {
        Ok(got) => got,
        Err(e) => {
            return (
                "error",
                json!({"error": format!("Record's store here: {e}")}),
            );
        }
    };
    let books = books(&saved);
    let op = s(&msg["op"]);
    let mut tools = Edits::new(&mut edits, &books);
    let out = match op {
        "edit_propose" => tools.propose(msg),
        "edit_revise" => tools.revise(msg),
        "edit_withdraw" => tools.withdraw(msg),
        "edit_decide" => tools.decide(msg),
        "edit_adopt" => tools.adopt(msg),
        _ => tools.listed(msg),
    };
    let changed = tools.changed;
    let mut out = match out {
        Ok(out) => out,
        Err(e) => return ("error", json!({"error": e})),
    };
    if changed && let Err(e) = edits_write(&edits) {
        return ("error", json!({"error": format!("edits.json: {e}")}));
    }
    if matches!(op, "edits" | "edit_adopt") {
        out["stamp"] = json!(edits_stamp());
        ("edits", out)
    } else {
        ("edit", out)
    }
}

// ---- Bots' docs as notebooks

/// Every Bot's docs here as notebooks are (and the Shared notebook, where it's this host's to show): what's to be read,
/// taken under the host's lock (each Bot's notebook id, name and folder; the Shared notebook's folder, if it's
/// here's), read off it (read_bot_notebooks).
struct BotBooks {
    bots: Vec<(String, String, std::path::PathBuf)>,
    shared: Option<std::path::PathBuf>,
}

fn bot_books(server: &Server) -> BotBooks {
    let mut bots: Vec<&crate::state::Session> = server
        .sessions
        .values()
        .filter(|s| s.meta["bot"].is_object() && !truthy(&s.meta["archived"]))
        .collect();
    bots.sort_by(|a, b| {
        a.meta["created"]
            .as_f64()
            .unwrap_or(0.0)
            .total_cmp(&b.meta["created"].as_f64().unwrap_or(0.0))
    });
    BotBooks {
        bots: bots
            .into_iter()
            .map(|session| {
                let name = crate::state::text(&session.meta["bot"]["name"]).unwrap_or("Bot");
                (
                    format!("{BOT_BOOK}{}", session.session_id()),
                    format!("{name} (Bot)"),
                    crate::state::bot_dir(&server.dir, &session.meta),
                )
            })
            .collect(),
        shared: crate::shared::here(server).then(|| server.dir.clone()),
    }
}

fn read_bot_notebooks(books: BotBooks) -> Vec<Value> {
    let mut out = Vec::new();
    for (id, name, folder) in books.bots {
        let docs = folder.join("docs");
        if docs.is_dir() {
            let _ = crate::docs::docs_folder(&folder);
        }
        let mut pages = Map::new();
        for path in crate::docs::local_list(&docs) {
            if let Some(page) = path.strip_suffix(".md")
                && let Ok(text) = fs::read_to_string(docs.join(&path))
            {
                pages.insert(page.replace('/', ":"), json!(text));
            }
        }
        out.push(json!({"id": id, "name": name, "pages": pages}));
    }
    out.extend(books.shared.map(|dir| crate::shared::notebook_read(&dir)));
    out
}

/// Record's changes to Bots' docs (ids bot:<session>): each page written, or deleted (None). The ids done; whether the
/// Shared notebook's changed. Given each Bot's meta (taken under the host's lock); run off it, one at a time.
fn write_bot_notebooks(
    dir: &std::path::Path,
    changes: &[(Value, Value)],
) -> Result<(Vec<Value>, bool), String> {
    let mut done = Vec::new();
    let mut shared = false;
    for (c, meta) in changes {
        let sid = &s(&c["id"])[BOT_BOOK.len()..];
        if !meta["bot"].is_object() {
            continue;
        }
        for (page, text) in c["pages"].as_object().into_iter().flatten() {
            let path = format!("{}.md", page.replace(':', "/"));
            if text.is_null() {
                let folder = crate::state::bot_dir(dir, meta);
                let docs = crate::docs::docs_folder(&folder)?;
                let target = docs.join(&path);
                if target.symlink_metadata().is_ok_and(|m| m.is_file()) && page != "Home" {
                    fs::remove_file(&target)
                        .map_err(|e| crate::state::os_text(&e, Some(&target)))?;
                    crate::docs::version(&folder)?;
                }
            } else {
                crate::docs::bot_docs(
                    dir,
                    meta,
                    &json!({"action": "write", "path": path, "text": text}),
                )?;
            }
        }
        shared |= sid == crate::shared::SESSION;
        done.push(c["id"].clone());
    }
    Ok((done, shared))
}

/// One notes op, off the lock but for what's the host's (its Bots' docs): (its answer's op, its fields).
async fn run(host: &Host, msg: Value) -> (&'static str, Value) {
    let op = s(&msg["op"]).to_owned();
    if op != "notes" {
        return tokio::task::spawn_blocking(move || edit_op(&msg))
            .await
            .unwrap_or(("error", json!({"error": "notes"})));
    }
    if msg["action"] == "write" {
        let changes = msg["changes"].clone();
        let bots: Vec<Value> = if changes_ok(&changes) {
            changes
                .as_array()
                .unwrap()
                .iter()
                .filter(|c| s(&c["id"]).starts_with(BOT_BOOK))
                .cloned()
                .collect()
        } else {
            Vec::new()
        };
        let rest = if bots.is_empty() {
            changes
        } else {
            json!(
                changes
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter(|c| !bots.contains(c))
                    .cloned()
                    .collect::<Vec<_>>()
            )
        };
        let moved = msg["moved"].clone();
        let mut out = tokio::task::spawn_blocking(move || write(&rest, &moved))
            .await
            .unwrap_or(Value::Null);
        if !bots.is_empty() && out.get("error").is_none() {
            // (each Bot's meta taken under the host's lock; its docs written, and kept in git, off it)
            let (dir, metas) = {
                let server = host.lock().unwrap();
                let metas: Vec<(Value, Value)> = bots
                    .iter()
                    .filter_map(|c| {
                        let sid = &s(&c["id"])[BOT_BOOK.len()..];
                        let meta = if sid == crate::shared::SESSION {
                            Some(crate::shared::owner())
                        } else {
                            server.sessions.get(sid).map(|session| session.meta.clone())
                        };
                        meta.map(|m| (c.clone(), m))
                    })
                    .collect();
                (server.dir.clone(), metas)
            };
            let wrote = tokio::task::spawn_blocking(move || {
                crate::docs::one_at_a_time(|| write_bot_notebooks(&dir, &metas))
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()));
            match wrote {
                Ok((more, shared)) => {
                    if shared {
                        host.lock().unwrap().shared.poke();
                    }
                    let mut done = out["done"].as_array().cloned().unwrap_or_default();
                    done.extend(more);
                    out["done"] = json!(done);
                }
                Err(e) => return ("error", json!({"error": e})),
            }
        }
        return ("notes", out);
    }
    let have = if msg["have"].is_object() {
        msg["have"].clone()
    } else {
        json!({})
    };
    let looked = have.clone();
    let mut out = tokio::task::spawn_blocking(move || listing(&looked))
        .await
        .unwrap_or(Value::Null);
    if out.get("error").is_none() {
        let wanted = bot_books(&host.lock().unwrap());
        let books = tokio::task::spawn_blocking(move || {
            crate::docs::one_at_a_time(|| read_bot_notebooks(wanted))
        })
        .await
        .unwrap_or_default();
        let mut sent = out["notebooks"].as_array().cloned().unwrap_or_default();
        sent.extend(
            books
                .iter()
                .filter(|b| have.get(s(&b["id"])) != Some(&json!(digest(b))))
                .cloned(),
        );
        let mut ids = out["ids"].as_array().cloned().unwrap_or_default();
        ids.extend(books.iter().map(|b| b["id"].clone()));
        out["notebooks"] = json!(sent);
        out["ids"] = json!(ids);
    }
    ("notes", out)
}

/// A notes or edit op: queued, answered once those before it are.
pub(crate) fn op(host: &Host, server: &mut Server, conn: u64, msg: &Value) {
    if server.notes.queue.is_none() {
        let (tx, mut rx) = mpsc::unbounded_channel::<(u64, Value)>();
        server.notes.queue = Some(tx);
        let host = host.clone();
        tokio::spawn(async move {
            while let Some((conn, msg)) = rx.recv().await {
                let (kind, fields) = run(&host, msg.clone()).await;
                let mut server = host.lock().unwrap();
                let seen = edits_stamp();
                if seen != server.notes.edits_seen {
                    server.notes.edits_seen = seen;
                    server.info_dirty = true;
                }
                let answer = if kind == "error" {
                    error(&msg, fields["error"].as_str().unwrap_or_default())
                } else {
                    reply(&msg, kind, fields)
                };
                server.send(conn, answer);
            }
        });
    }
    let _ = server
        .notes
        .queue
        .as_ref()
        .unwrap()
        .send((conn, msg.clone()));
}
