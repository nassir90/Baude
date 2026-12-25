//! Record's notebooks as records.json keeps them: this machine's, each with its pages, and what
//! the window had open (its chats' tabs, the notes' markup, full width…). Written whole in place of the file (never
//! half-written), the file as it was copied to backups/ first at most every 10 minutes; each page mirrored, read-only,
//! as a file of its own under pages/ for an agent to read. What this
//! doesn't know is kept as it was.

use crate::copy::say;
use std::{
    collections::{BTreeMap, HashMap},
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use baude_notesync::{Book, Change};
use serde::{Deserialize, Serialize};
// Extra unknown fields on records.json / baude_notesync::Book preserved verbatim.
use serde_json::{Map, Value};

use super::{BACKUP_EVERY_S, BACKUPS, HOME, base_name, data_dir, pages};

fn is_false(b: &bool) -> bool {
    !*b
}

/// One message in a notebook's conversation with Record.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct ConversationMessage {
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    /// Unknown legacy fields in a `records.json` conversation message, preserved verbatim.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// One entry of a pre-diary glossary notebook (`[{term, meaning}]`).
#[derive(Clone, Debug, Default, Deserialize)]
pub struct GlossaryEntry {
    #[serde(default)]
    pub term: String,
    #[serde(default)]
    pub meaning: String,
}

/// A notebook: its pages ({name: Markdown}), and what else records.json has for it (its conversation…), kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Notebook {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub pages: BTreeMap<String, String>,
    /// Made with New and nothing done with it since: dropped when left blank.
    #[serde(default, skip_serializing_if = "is_false")]
    pub fresh: bool,
    /// Another host's name, for one of its notebooks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    /// The page tab shown in the window for this notebook.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page: Option<String>,
    /// The page tabs open in the window for this notebook.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<f64>,
    #[serde(default)]
    pub messages: Vec<ConversationMessage>,
    /// Unknown fields in a `records.json` notebook entry, preserved verbatim for cross-version compatibility.
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

#[derive(Default, Deserialize)]
struct RawNotebook {
    #[serde(default)]
    id: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    pages: Option<BTreeMap<String, Option<String>>>,
    #[serde(default)]
    glossary: Option<Vec<GlossaryEntry>>,
    #[serde(default)]
    chat: Option<OpenChat>,
    #[serde(default)]
    fresh: bool,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    page: Option<String>,
    #[serde(default)]
    open: Vec<String>,
    #[serde(default)]
    created: Option<f64>,
    #[serde(default)]
    messages: Vec<ConversationMessage>,
    /// Unknown fields in a `records.json` notebook entry, preserved verbatim.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

impl RawNotebook {
    fn into_notebook(self) -> (Notebook, Option<OpenChat>) {
        let pages = match self.pages {
            Some(p) => p
                .into_iter()
                .map(|(k, v)| (k, v.unwrap_or_default()))
                .collect(),
            // (a glossary from before the diary: its terms, as Home's list)
            None => [(
                HOME.to_string(),
                glossary_page(self.glossary.as_deref().unwrap_or(&[])),
            )]
            .into(),
        };
        let chat = self.chat.filter(|c| !c.path.is_empty());
        (
            Notebook {
                id: self.id,
                name: self.name,
                pages,
                fresh: self.fresh,
                host: self.host,
                page: self.page,
                open: self.open,
                created: self.created,
                messages: self.messages,
                rest: self.rest,
            },
            chat,
        )
    }
}

struct NotebookMeta {
    fresh: bool,
    host: Option<String>,
    page: Option<String>,
    open: Vec<String>,
    created: Option<f64>,
    messages: Vec<ConversationMessage>,
}

impl Notebook {
    pub fn new(name: &str) -> Self {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        Self {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].into(),
            name: name.into(),
            pages: [(HOME.to_string(), String::new())].into(),
            fresh: true,
            host: None,
            page: None,
            open: Vec::new(),
            created: Some(now),
            messages: Vec::new(),
            rest: Map::new(),
        }
    }

    fn to_book(&self) -> (Book, NotebookMeta) {
        (
            Book {
                id: self.id.clone(),
                name: self.name.clone(),
                pages: Some(self.pages.clone()),
                rest: self.rest.clone(),
            },
            NotebookMeta {
                fresh: self.fresh,
                host: self.host.clone(),
                page: self.page.clone(),
                open: self.open.clone(),
                created: self.created,
                messages: self.messages.clone(),
            },
        )
    }

    fn from_book(mut book: Book, meta: Option<NotebookMeta>) -> Self {
        let pages = book.pages.unwrap_or_default();
        match meta {
            Some(m) => Self {
                id: book.id,
                name: book.name,
                pages,
                fresh: m.fresh,
                host: m.host,
                page: m.page,
                open: m.open,
                created: m.created,
                messages: m.messages,
                rest: book.rest,
            },
            None => {
                let created = book.rest.remove("created").and_then(|v| v.as_f64());
                let messages = book
                    .rest
                    .remove("messages")
                    .and_then(|v| serde_json::from_value::<Vec<ConversationMessage>>(v).ok())
                    .unwrap_or_default();
                Self {
                    id: book.id,
                    name: book.name,
                    pages,
                    fresh: false,
                    host: None,
                    page: None,
                    open: Vec::new(),
                    created,
                    messages,
                    rest: book.rest,
                }
            }
        }
    }

    /// Its name as shown: Untitled when blank.
    pub fn full_name(&self) -> String {
        let name = base_name(&self.name);
        if name.is_empty() {
            say("record.untitled", &[])
        } else {
            name
        }
    }

    /// Made with New and nothing done with it since: not named, nothing written or asked.
    pub fn is_blank(&self) -> bool {
        self.fresh && self.pages.values().all(|t| t.trim().is_empty()) && self.messages.is_empty()
    }

    pub fn page_names(&self) -> Vec<String> {
        self.pages.keys().cloned().collect()
    }

    /// Its pages in the order the left bar lists them: Home first, then each page with its sub-pages under it.
    pub fn ordered_pages(&self) -> Vec<String> {
        let mut names: Vec<String> = self.pages.keys().filter(|n| *n != HOME).cloned().collect();
        names.sort_by_key(|n| n.split(':').map(str::to_lowercase).collect::<Vec<_>>());
        let mut out = vec![HOME.to_string()];
        out.extend(names);
        out
    }

    /// A page renamed (with its sub-pages) and every link to it following: the names moved ({old: new}), or why not.
    pub fn rename_page(
        &mut self,
        old: &str,
        new: &str,
    ) -> Result<BTreeMap<String, String>, String> {
        let new = new.trim().replace('/', ":");
        let new = new.trim_matches(':').to_string();
        if old == HOME {
            return Err(say("record.home_kept", &[]));
        }
        if new.is_empty() || new == old {
            return Ok(BTreeMap::new());
        }
        let prefix = format!("{old}:");
        let moved: BTreeMap<String, String> = self
            .pages
            .keys()
            .filter(|n| *n == old || n.starts_with(&prefix))
            .map(|n| (n.clone(), format!("{new}{}", &n[old.len()..])))
            .collect();
        if let Some(clash) = moved
            .values()
            .find(|n| self.pages.contains_key(*n) && !moved.contains_key(*n))
        {
            return Err(say("record.page_taken", &[("clash", clash.to_string().into())]));
        }
        self.pages = pages::relinked_pages(&self.pages, &moved);
        Ok(moved)
    }

    /// A page gone (links to it stay, and make it again when followed; its sub-pages stay, listed under its name).
    pub fn delete_page(&mut self, name: &str) {
        if name != HOME {
            self.pages.remove(name);
        }
    }
}

impl pages::Paged for Notebook {
    fn id(&self) -> &str {
        &self.id
    }
    fn name(&self) -> &str {
        &self.name
    }
    fn host(&self) -> Option<&str> {
        self.host.as_deref()
    }
    fn page_names(&self) -> Vec<&String> {
        self.pages.keys().collect()
    }
}

/// The terms of an old glossary ([{term, meaning}]) as a page: a list, those not understood yet under To learn.
pub fn glossary_page(entries: &[GlossaryEntry]) -> String {
    let entries: Vec<(&str, &str)> = entries
        .iter()
        .map(|g| (g.term.trim(), g.meaning.trim()))
        .filter(|(t, _)| !t.is_empty())
        .collect();
    let known: Vec<String> = entries
        .iter()
        .filter(|(_, m)| !m.is_empty())
        .map(|(t, m)| format!("- **{t}**: {m}"))
        .collect();
    let vague: Vec<String> = entries
        .iter()
        .filter(|(_, m)| m.is_empty())
        .map(|(t, _)| format!("- {t}"))
        .collect();
    let mut text = known.join("\n");
    if !vague.is_empty() {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        text.push_str(&format!("## {}\n{}", super::TO_LEARN, vague.join("\n")));
    }
    text
}

/// A chat open in a tab: its transcript, title and folder.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct OpenChat {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub cwd: String,
}

impl OpenChat {
    /// Record references and viewers share the chat's real folder, if still available.
    pub fn folder(&self) -> Option<String> {
        if self.cwd.is_empty() || !std::path::Path::new(&self.cwd).is_dir() {
            return None;
        }
        Some(std::fs::canonicalize(&self.cwd)
            .map_or_else(|_| self.cwd.clone(), |p| p.to_string_lossy().into_owned()))
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn record_chat_folder_tracks_the_chat_and_disappears_with_the_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mut chat = OpenChat::default();
    assert_eq!(chat.folder(), None);
    for name in ["first", "second"] {
        let path = dir.path().join(name);
        std::fs::create_dir(&path).unwrap();
        chat.cwd = path.join("..").join(name).to_string_lossy().into_owned();
        assert_eq!(chat.folder().unwrap(), path.canonicalize().unwrap().to_string_lossy());
    }
    drop(dir);
    assert_eq!(chat.folder(), None);
}

pub type EditMoves = BTreeMap<String, BTreeMap<String, String>>;

#[derive(Default, Deserialize)]
struct RawStoreFile {
    #[serde(default)]
    records: Vec<RawNotebook>,
    #[serde(default)]
    open: Option<String>,
    #[serde(default)]
    full_width: Option<bool>,
    #[serde(default)]
    zoom: Option<f64>,
    #[serde(default)]
    zoom_explicit: bool,
    #[serde(default)]
    reading: Option<OpenChat>,
    #[serde(default)]
    chats: Vec<OpenChat>,
    #[serde(default)]
    pages_folded: bool,
    #[serde(default)]
    books_folded: bool,
    #[serde(default)]
    books_tab: Option<String>,
    #[serde(default)]
    markup: Option<String>,
    #[serde(default)]
    books_width: Option<f64>,
    #[serde(default)]
    backup_all: bool,
    #[serde(default)]
    spell_check: Option<bool>,
    #[serde(default)]
    edit_moves: BTreeMap<String, EditMoves>,
    #[serde(default)]
    host: Option<String>,
    /// Unknown top-level fields in `records.json` (Meta's conversation, other hosts' moves…), preserved verbatim.
    #[serde(flatten)]
    rest: Map<String, Value>,
}

#[derive(Serialize)]
struct StoreFileWrite<'a> {
    records: &'a [Notebook],
    notes: &'static str,
    full_width: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    zoom: Option<f64>,
    zoom_explicit: bool,
    reading: &'a Option<OpenChat>,
    chats: &'a [OpenChat],
    pages_folded: bool,
    books_folded: bool,
    books_tab: &'a str,
    markup: &'a str,
    books_width: Option<f64>,
    backup_all: bool,
    spell_check: bool,
    edit_moves: &'a BTreeMap<String, EditMoves>,
    host: &'a str,
    open: &'a Option<String>,
    /// Unknown top-level fields in `records.json`, written back verbatim.
    #[serde(flatten)]
    rest: &'a Map<String, Value>,
}

/// The notes' formatting shown: the caret's line's, none, or all but links'.
pub const MARKUP_MODES: [(&str, &str); 3] = [
    ("line", "Show formatting on current line"),
    ("none", "Don't show formatting"),
    ("all", "Show all formatting (Except Links)"),
];

pub struct Store {
    pub path: PathBuf,
    pub notebooks: Vec<Notebook>,
    /// The notebook open in the window, by id.
    pub open: Option<String>,
    pub full_width: bool,
    pub markup: String,
    zoom: Option<f64>,
    pub chats: Vec<OpenChat>,
    pub reading: Option<OpenChat>,
    pub pages_folded: bool,
    pub books_folded: bool,
    pub books_tab: String,
    pub books_width: Option<f64>,
    pub backup_all: bool,
    pub spell_check: bool,
    pub edit_moves: BTreeMap<String, EditMoves>,
    pub host: String,
    /// Saved since the backup zip was made.
    pub unzipped: bool,
    /// Unknown top-level fields in `records.json` (Meta's conversation, another host's moves…), preserved verbatim.
    rest: Map<String, Value>,
    mirrored: BTreeMap<PathBuf, String>,
}

impl Store {
    /// Record follows Global Scale unless the reader has chosen a separate size.
    pub fn reading_zoom(&self, global: f64) -> f64 {
        self.zoom.unwrap_or(global)
    }

    pub fn zoom_by(&mut self, step: Option<f64>, global: f64) {
        if let Some((_, kept)) = crate::prefs::zoom_step(self.reading_zoom(global), global, step) {
            self.zoom = kept;
        }
    }


    /// An absent Bots tab is temporary while the selected host answers.
    pub fn showing_bots(&self, has_bots: bool) -> bool {
        has_bots && self.books_tab == "bots"
    }

    /// Before the first listing the temporary Notebooks view can still
    /// be replaced by Bots. Do not rely on a mark that may disappear.
    pub fn drawer_mark_visible(&self, listed: bool, bot: bool) -> bool {
        !self.books_folded && (listed || self.books_tab != "bots") && (self.books_tab == "bots") == bot
    }

    pub fn select_books_tab(&mut self, bots: bool) {
        self.books_tab = if bots { "bots" } else { "notebooks" }.into();
        self.books_folded = false;
    }

    pub fn toggle_books(&mut self) {
        self.books_folded = !self.books_folded;
    }

    /// records.json in Record's folder (data_dir).
    pub fn open() -> Self {
        Self::at(data_dir().join("records.json"))
    }

    pub fn at(path: PathBuf) -> Self {
        let bytes = fs::read(&path).ok();
        let saved: Option<RawStoreFile> = bytes
            .as_ref()
            .and_then(|b| serde_json::from_slice(b).ok());
        if bytes.is_some() && saved.is_none() {
            // (there but unreadable: kept aside, never saved over)
            let aside = path.with_extension(format!(
                "unreadable-{}.json",
                jiff::Timestamp::now().as_second()
            ));
            let _ = fs::rename(&path, &aside);
            eprintln!(
                "Record: {} couldn't be read: kept as {}",
                path.display(),
                aside.display()
            );
        }
        let new = saved.is_none();
        let mut raw = saved.unwrap_or_default();
        raw.rest.remove("notes");
        let mut reading = raw.reading.filter(|c| !c.path.is_empty());
        let mut chats: Vec<OpenChat> = raw
            .chats
            .into_iter()
            .filter(|c| !c.path.is_empty())
            .collect();
        let mut notebooks = Vec::with_capacity(raw.records.len());
        // (notebooks from when each had a chat: the first one's the chat read, a tab of its own; a notebook has none)
        for rec in raw.records {
            let (notebook, legacy_chat) = rec.into_notebook();
            if reading.is_none()
                && let Some(chat) = legacy_chat
            {
                reading = Some(chat);
            }
            notebooks.push(notebook);
        }
        if chats.is_empty()
            && let Some(r) = &reading
        {
            chats.push(r.clone());
        }
        let markup = raw
            .markup
            .as_deref()
            .filter(|m| MARKUP_MODES.iter().any(|(k, _)| k == m))
            .unwrap_or("line")
            .into();
        let books_tab = raw
            .books_tab
            .as_deref()
            .filter(|t| *t == "bots")
            .unwrap_or("notebooks")
            .into();
        Self {
            open: raw.open,
            full_width: if new {
                true
            } else {
                raw.full_width.unwrap_or(false)
            },
            // Older GPUI builds always wrote 1 even when displaying Global Scale.
            zoom: raw.zoom.filter(|z| *z > 0.0 && (*z != 1.0 || raw.zoom_explicit))
                .map(|z| crate::prefs::scale_value(crate::prefs::Scale::Zoom, z)),
            pages_folded: raw.pages_folded,
            books_folded: raw.books_folded,
            books_width: raw.books_width,
            backup_all: raw.backup_all,
            spell_check: raw.spell_check != Some(false),
            edit_moves: raw.edit_moves,
            host: raw.host.unwrap_or_else(|| "here".into()),
            path,
            notebooks,
            markup,
            chats,
            reading,
            books_tab,
            unzipped: true,
            rest: raw.rest,
            mirrored: BTreeMap::new(),
        }
    }

    pub fn find(&self, id: &str) -> Option<&Notebook> {
        self.notebooks.iter().find(|n| n.id == id)
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Notebook> {
        self.notebooks.iter_mut().find(|n| n.id == id)
    }

    /// A new notebook, first in the list, "fresh" until it's named or written in.
    pub fn add(&mut self, name: &str) -> String {
        let n = Notebook::new(name);
        let id = n.id.clone();
        self.notebooks.insert(0, n);
        id
    }

    pub fn delete(&mut self, id: &str) {
        self.notebooks.retain(|n| n.id != id);
    }

    /// Unknown top-level fields kept in records.json (Meta's conversation, other hosts' moves…).
    pub fn extra(&self, key: &str) -> Option<&Value> {
        self.rest.get(key)
    }

    fn serialize_bytes(&self) -> std::io::Result<Vec<u8>> {
        serde_json::to_vec_pretty(&StoreFileWrite {
            records: &self.notebooks,
            notes: "markdown",
            full_width: self.full_width,
            zoom: self.zoom,
            zoom_explicit: self.zoom.is_some(),
            reading: &self.reading,
            chats: &self.chats,
            pages_folded: self.pages_folded,
            books_folded: self.books_folded,
            books_tab: &self.books_tab,
            markup: &self.markup,
            books_width: self.books_width,
            backup_all: self.backup_all,
            spell_check: self.spell_check,
            edit_moves: &self.edit_moves,
            host: &self.host,
            open: &self.open,
            rest: &self.rest,
        })
        .map_err(std::io::Error::other)
    }

    /// A page typed in: text now, made from given. If it's been changed meanwhile and its box hadn't got that yet, both
    /// are kept.
    pub fn typed(&mut self, id: &str, page: &str, given: &str, text: String) {
        let Some(n) = self.find_mut(id) else { return };
        let here = n.pages.entry(page.to_owned()).or_default();
        *here = if here == given { text } else { baude_notesync::merge3(given, here, &text) };
    }

    /// Another host's changes to these notebooks taken in (baude_notesync's apply_changes: a page changed both here and
    /// there keeps both) and saved: whether they were.
    pub fn take_changes(&mut self, changes: &[Change]) -> bool {
        let mut meta_by_id: HashMap<String, NotebookMeta> = HashMap::new();
        let mut books: Vec<Book> = Vec::with_capacity(self.notebooks.len());
        for n in &self.notebooks {
            let (book, meta) = n.to_book();
            meta_by_id.insert(book.id.clone(), meta);
            books.push(book);
        }
        // The handover socket answers for the whole batch. Never acknowledge
        // a skipped notebook, and leave the live store untouched on refusal.
        if baude_notesync::apply_changes(&mut books, changes).len() != changes.len() {
            return false;
        }
        let taken: Vec<Notebook> = books
            .into_iter()
            .map(|b| {
                let meta = meta_by_id.remove(&b.id);
                Notebook::from_book(b, meta)
            })
            .collect();
        let was = std::mem::replace(&mut self.notebooks, taken);
        if self.save().is_err() {
            self.notebooks = was;
            return false;
        }
        true
    }

    /// Collapse successive renames while offline. Retain the host's original source name.
    pub fn queue_edit_moves(&mut self, book: String, names: BTreeMap<String, String>) {
        let books = self.edit_moves.entry(self.host.clone()).or_default();
        let pending = books.entry(book).or_default();
        let targets: std::collections::BTreeSet<_> = pending.values().cloned().collect();
        for name in pending.values_mut() {
            if let Some(new) = names.get(name) { name.clone_from(new); }
        }
        for (old,new) in names {
            if !targets.contains(&old) { pending.entry(old).or_insert(new); }
        }
        pending.retain(|old,new| old != new);
        books.retain(|_,moves| !moves.is_empty());
        if books.is_empty() { self.edit_moves.remove(&self.host); }
    }

    /// A rename can itself be renamed before its acknowledgement arrives.
    pub fn edit_moves_sent(&mut self, host: &str, sent: EditMoves) {
        let books = self.edit_moves.entry(host.to_owned()).or_default();
        for (id,moves) in sent {
            let pending = books.entry(id).or_default();
            let rest: Vec<_> = moves.into_iter().map(|(old, sent)| {
                let latest = pending.remove(&old).unwrap_or(old);
                (sent,latest)
            }).collect();
            pending.extend(rest.into_iter().filter(|(a,b)| a!=b));
        }
        books.retain(|_,moves| !moves.is_empty());
        if books.is_empty() { self.edit_moves.remove(host); }
    }

    /// Written now, whole, in place of the file (the file as it was kept in backups/ first: backup); each page's file
    /// written too (mirror_pages).
    pub fn save(&mut self) -> std::io::Result<()> {
        self.backup(false);
        let text = self.serialize_bytes()?;
        write_whole(&self.path, &text, None)?;
        self.unzipped = true;
        self.mirror_pages();
        Ok(())
    }

    /// records.json copied to backups/records-<time>.json unless the newest copy is younger than 10 minutes (force:
    /// whatever its age); the oldest past 50 go.
    pub fn backup(&self, force: bool) {
        if !self.path.exists() {
            return;
        }
        let folder = self.path.with_file_name("backups");
        let _ = fs::create_dir_all(&folder);
        let mut kept: Vec<String> = fs::read_dir(&folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| n.starts_with("records-") && n.ends_with(".json"))
            .collect();
        kept.sort();
        if !force
            && let Some(last) = kept.last()
            && let Ok(age) = fs::metadata(folder.join(last))
                .and_then(|m| m.modified())
                .map(|t| t.elapsed().unwrap_or_default())
            && age < Duration::from_secs(BACKUP_EVERY_S)
        {
            return;
        }
        let stamp = jiff::Zoned::now().strftime("%Y%m%d-%H%M%S").to_string();
        if fs::copy(&self.path, folder.join(format!("records-{stamp}.json"))).is_ok() {
            let over = (kept.len() + 1).saturating_sub(BACKUPS);
            for old in &kept[..over] {
                let _ = fs::remove_file(folder.join(old));
            }
        }
    }

    /// Where a page's file is (written as the page is now), if it could be.
    pub fn page_file(&mut self, notebook: &str, page: &str) -> Option<PathBuf> {
        let _ = self.save();
        let rel =
            pages::page_paths(&self.notebooks).remove(&(notebook.to_string(), page.to_string()))?;
        let path = data_dir().join("pages").join(rel);
        let text = self.find(notebook)?.pages.get(page)?;
        (self.mirrored.get(&path) == Some(text)).then_some(path)
    }

    /// Every page as a read-only file of its own, pages/<notebook>/<page>.md: written as it changes, gone as it goes.
    /// Nothing's removed but what was written here.
    pub fn mirror_pages(&mut self) {
        let root = data_dir().join("pages");
        let mut wanted = BTreeMap::new();
        for ((book, name), rel) in pages::page_paths(&self.notebooks) {
            if let Some(text) = self.find(&book).and_then(|n| n.pages.get(&name)) {
                wanted.insert(root.join(rel), text.clone());
            }
        }
        let gone: Vec<PathBuf> = self
            .mirrored
            .keys()
            .filter(|p| !wanted.contains_key(*p))
            .cloned()
            .collect();
        for path in &gone {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => continue,
            }
            self.mirrored.remove(path);
            let mut dir = path.parent();
            while let Some(d) = dir.filter(|d| *d != root) {
                if fs::remove_dir(d).is_err() {
                    break;
                }
                dir = d.parent();
            }
        }
        for (path, text) in wanted {
            if self.mirrored.get(&path) != Some(&text) {
                self.mirrored.remove(&path);
                if write_whole(&path, text.as_bytes(), Some(0o444)).is_ok() {
                    self.mirrored.insert(path, text);
                }
            }
        }
    }
}

/// Bytes put in place of path whole (a temporary file beside it, synced, renamed over it): mode, its permissions.
pub fn write_whole(path: &Path, bytes: &[u8], mode: Option<u32>) -> std::io::Result<()> {
    use std::io::Write;
    let dir = path.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    #[cfg(unix)]
    if let Some(mode) = mode {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(tmp.path(), fs::Permissions::from_mode(mode))?;
    }
    #[cfg(not(unix))]
    let _ = mode;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn reading_zoom_survives_relaunch_and_reset_follows_global_scale() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.json");
        let mut store = Store::at(path.clone());
        assert_eq!(store.reading_zoom(1.2), 1.2);
        store.zoom_by(Some(crate::prefs::ZOOM_STEP), 1.2);
        store.save().unwrap();
        let mut store = Store::at(path.clone());
        assert_eq!(store.reading_zoom(1.1), 1.3);
        store.zoom_by(None, 1.1);
        store.save().unwrap();
        assert_eq!(Store::at(path.clone()).reading_zoom(1.4), 1.4);
        std::fs::write(&path, r#"{"zoom":1.0}"#).unwrap();
        let mut old = Store::at(path.clone());
        assert_eq!(old.reading_zoom(1.1), 1.1);
        old.zoom_by(Some(-crate::prefs::ZOOM_STEP), 1.1);
        old.save().unwrap();
        assert_eq!(Store::at(path).reading_zoom(1.1), 1.0);
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn startup_does_not_hide_a_refusal_behind_the_temporary_notebooks_tab() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::at(dir.path().join("records.json"));
        store.select_books_tab(true);
        assert!(!store.drawer_mark_visible(false, false));
        assert!(!store.drawer_mark_visible(false, true));
        assert!(!store.drawer_mark_visible(true, false));
        assert!(store.drawer_mark_visible(true, true));
        store.select_books_tab(false);
        assert!(store.drawer_mark_visible(false, false));
        store.toggle_books();
        assert!(!store.drawer_mark_visible(true, false));
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn drawer_remembers_the_tab_and_fold_across_hosts_and_relaunch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.json");
        let mut store = Store::at(path.clone());
        store.select_books_tab(true);
        store.toggle_books();
        store.save().unwrap();
        let mut restored = Store::at(path);
        assert!(restored.books_folded);
        assert!(!restored.showing_bots(false));
        assert!(restored.showing_bots(true));
        restored.select_books_tab(false);
        assert!(!restored.books_folded);
        assert!(!restored.showing_bots(true));
    }

    #[test]
    fn incomplete_handover_keeps_the_original_notebook() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = Store::at(dir.path().join("records.json"));
        let id = store.add("Studio");
        let before = store.notebooks.clone();
        let edit = |id| crate::record::hosted::pages_change(id, BTreeMap::from([("Home".into(),Some("new".into()))]), BTreeMap::new());
        assert!(!store.take_changes(&[edit(id),edit("missing".into())]));
        assert_eq!(store.notebooks,before);
    }

    #[test]
    fn unsent_proposal_moves_survive_reopening_and_acknowledgement() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.json");
        let mut store = Store::at(path.clone());
        let host = store.host.clone();
        let rename = |a: &str,b: &str| BTreeMap::from([(a.to_owned(),b.to_owned())]);
        store.queue_edit_moves("book".into(), rename("A","B"));
        let sent = store.edit_moves[&host].clone();
        fs::write(&path,store.serialize_bytes().unwrap()).unwrap();
        let mut store = Store::at(path);
        assert_eq!(store.edit_moves[&host],sent);
        store.queue_edit_moves("book".into(),rename("B","C"));
        assert_eq!(store.edit_moves[&host]["book"],rename("A","C"));
        store.edit_moves_sent(&host,sent);
        assert_eq!(store.edit_moves[&host]["book"],rename("B","C"));
        let sent = store.edit_moves[&host].clone();
        store.edit_moves_sent(&host,sent);
        assert!(store.edit_moves.is_empty());
    }

    #[test]
    fn first_launch_width_respects_saved_record_preferences() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.json");
        let store = Store::at(path.clone());
        assert!(store.full_width);
        fs::write(&path, store.serialize_bytes().unwrap()).unwrap();
        let mut saved = Store::at(path.clone());
        assert!(saved.full_width);
        saved.full_width = false;
        fs::write(&path, saved.serialize_bytes().unwrap()).unwrap();
        assert!(!Store::at(path.clone()).full_width);
        fs::write(&path, r#"{"records":[]}"#).unwrap();
        assert!(!Store::at(path).full_width);
    }

    #[test]
    fn keeps_what_it_doesnt_know() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("records.json");
        fs::write(
            &path,
            r#"{"records": [{"id": "a1", "name": "Plans", "pages": {"Home": "hi [[Ideas]]", "Ideas": "x"},
               "messages": [{"role": "user", "text": "q"}]}], "meta": {"messages": [1]}, "markup": "all",
               "chats": [{"path": "/t/a.jsonl", "title": "A", "cwd": "/w"}]}"#,
        )
        .unwrap();
        let mut store = Store::at(path.clone());
        assert_eq!(store.markup, "all");
        assert_eq!(store.chats[0].title, "A");
        let n = store.find_mut("a1").unwrap();
        assert_eq!(n.rename_page("Ideas", "Plans:Ideas").unwrap().len(), 1);
        assert_eq!(n.pages["Home"], "hi [[Plans:Ideas]]");
        n.write_page_check();
        store.backup(true);
        fs::write(&path, store.serialize_bytes().unwrap()).unwrap();
        let back = Store::at(path);
        assert_eq!(
            back.extra("meta").map(ToString::to_string).as_deref(),
            Some(r#"{"messages":[1]}"#)
        );
        assert_eq!(back.notebooks[0].messages[0].text, "q");
        fs::write(dir.path().join("old.json"), r#"{"records": [{"id": "a", "name": "S", "chat": {"path": "/c.jsonl", "title": "J", "cwd": "/r"},
            "glossary": [{"term": "function", "meaning": "a recipe"}, {"term": "JSON", "meaning": ""}]}]}"#).unwrap();
        let old = Store::at(dir.path().join("old.json"));
        assert_eq!(
            old.notebooks[0].pages[HOME],
            "- **function**: a recipe\n\n## To learn\n- JSON"
        );
        assert_eq!(old.chats[0].path, "/c.jsonl");
        assert!(dir.path().join("backups").read_dir().unwrap().count() == 1);
    }

    impl Notebook {
        fn write_page_check(&mut self) {
            assert!(self.rename_page(HOME, "Other").is_err());
            self.pages.insert("Gone".into(), String::new());
            self.delete_page("Gone");
            assert_eq!(self.ordered_pages(), ["Home", "Plans:Ideas"]);
        }
    }
}
