//! Record's notebooks as records.json keeps them (recordstore.Store): this machine's, each with its pages, and what
//! the window had open (its chats' tabs, the notes' markup, full width…). Written whole in place of the file (never
//! half-written), the file as it was copied to backups/ first at most every 10 minutes; each page mirrored, read-only,
//! as a file of its own under pages/ for an agent to read. Python's Record reads and writes the same file: what this
//! doesn't know is kept as it was.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use serde_json::{Map, Value, json};

use super::{BACKUP_EVERY_S, BACKUPS, HOME, base_name, data_dir, pages};

/// A notebook: its pages ({name: Markdown}), and what else records.json has for it (its conversation…), kept.
#[derive(Clone, Debug, PartialEq)]
pub struct Notebook {
    pub id: String,
    pub name: String,
    pub pages: BTreeMap<String, String>,
    /// Made with New and nothing done with it since: dropped when left blank.
    pub fresh: bool,
    /// Another host's name, for one of its notebooks.
    pub host: Option<String>,
    pub rest: Map<String, Value>,
}

impl Notebook {
    pub fn new(name: &str) -> Self {
        let mut rest = Map::new();
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs_f64();
        rest.insert("created".into(), json!(now));
        rest.insert("messages".into(), json!([]));
        Self {
            id: uuid::Uuid::new_v4().simple().to_string()[..12].into(),
            name: name.into(),
            pages: [(HOME.to_string(), String::new())].into(),
            fresh: true,
            host: None,
            rest,
        }
    }

    fn from_value(v: &Value) -> Option<Self> {
        let mut rest = v.as_object()?.clone();
        let id = rest
            .remove("id")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let name = rest
            .remove("name")
            .and_then(|v| v.as_str().map(String::from))
            .unwrap_or_default();
        let fresh = rest
            .remove("fresh")
            .is_some_and(|v| v.as_bool() == Some(true));
        let host = rest
            .remove("host")
            .and_then(|v| v.as_str().map(String::from));
        let pages = match rest.remove("pages") {
            Some(Value::Object(p)) => p
                .into_iter()
                .map(|(k, v)| (k, v.as_str().unwrap_or_default().to_string()))
                .collect(),
            // (a glossary from before the diary: its terms, as Home's list)
            _ => [(
                HOME.to_string(),
                glossary_page(rest.remove("glossary").as_ref()),
            )]
            .into(),
        };
        Some(Self {
            id,
            name,
            pages,
            fresh,
            host,
            rest,
        })
    }

    fn to_value(&self) -> Value {
        let mut out = self.rest.clone();
        out.insert("id".into(), json!(self.id));
        out.insert("name".into(), json!(self.name));
        out.insert("pages".into(), json!(self.pages));
        if self.fresh {
            out.insert("fresh".into(), json!(true));
        }
        if let Some(host) = &self.host {
            out.insert("host".into(), json!(host));
        }
        Value::Object(out)
    }

    /// Its name as shown: Untitled when blank.
    pub fn full_name(&self) -> String {
        let name = base_name(&self.name);
        if name.is_empty() {
            "Untitled".into()
        } else {
            name
        }
    }

    /// Made with New and nothing done with it since: not named, nothing written or asked.
    pub fn is_blank(&self) -> bool {
        self.fresh
            && self.pages.values().all(|t| t.trim().is_empty())
            && self
                .rest
                .get("messages")
                .and_then(Value::as_array)
                .is_none_or(|m| m.is_empty())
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
            return Err("Home can't be renamed".into());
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
            return Err(format!("There's a page called “{clash}” already"));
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
pub fn glossary_page(entries: Option<&Value>) -> String {
    let entries: Vec<(String, String)> = entries
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .map(|g| {
            let s = |k: &str| {
                g.get(k)
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim()
                    .to_string()
            };
            (s("term"), s("meaning"))
        })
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
#[derive(Clone, Debug, PartialEq)]
pub struct OpenChat {
    pub path: String,
    pub title: String,
    pub cwd: String,
}

impl OpenChat {
    fn from_value(v: &Value) -> Option<Self> {
        let s = |k: &str| {
            v.get(k)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let path = s("path");
        (!path.is_empty()).then(|| Self {
            path,
            title: s("title"),
            cwd: s("cwd"),
        })
    }
    fn to_value(&self) -> Value {
        json!({"path": self.path, "title": self.title, "cwd": self.cwd})
    }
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
    /// The notebook open, by id (kept in the window state: "open").
    pub full_width: bool,
    pub markup: String,
    pub zoom: f64,
    pub chats: Vec<OpenChat>,
    pub reading: Option<OpenChat>,
    pub pages_folded: bool,
    pub books_folded: bool,
    pub books_tab: String,
    pub books_width: Option<f64>,
    pub backup_all: bool,
    pub spell_check: bool,
    /// Saved since the backup zip was made.
    pub unzipped: bool,
    /// The rest of records.json, kept as it was (Meta's conversation, another host's moves…).
    rest: Map<String, Value>,
    mirrored: BTreeMap<PathBuf, String>,
}

impl Store {
    /// records.json in Record's folder (data_dir).
    pub fn open() -> Self {
        Self::at(data_dir().join("records.json"))
    }

    pub fn at(path: PathBuf) -> Self {
        let bytes = fs::read(&path).ok();
        let saved: Option<Map<String, Value>> = bytes
            .as_ref()
            .and_then(|b| serde_json::from_slice(b).ok())
            .and_then(|v: Value| v.as_object().cloned());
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
        let mut rest = saved.unwrap_or_default();
        let take = |rest: &mut Map<String, Value>, k: &str| rest.remove(k).unwrap_or(Value::Null);
        let notebooks: Vec<Notebook> = take(&mut rest, "records")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Notebook::from_value)
            .collect();
        let reading = OpenChat::from_value(&take(&mut rest, "reading"));
        let mut chats: Vec<OpenChat> = take(&mut rest, "chats")
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(OpenChat::from_value)
            .collect();
        let mut reading = reading;
        // (notebooks from when each had a chat: the first one's the chat read, a tab of its own; a notebook has none)
        let mut notebooks: Vec<Notebook> = notebooks;
        for n in &mut notebooks {
            if let Some(chat) = n.rest.remove("chat")
                && reading.is_none()
            {
                reading = OpenChat::from_value(&chat);
            }
        }
        if chats.is_empty()
            && let Some(r) = &reading
        {
            chats.push(r.clone());
        }
        let markup = take(&mut rest, "markup")
            .as_str()
            .filter(|m| MARKUP_MODES.iter().any(|(k, _)| k == m))
            .unwrap_or("line")
            .into();
        let books_tab = take(&mut rest, "books_tab")
            .as_str()
            .filter(|t| *t == "bots")
            .unwrap_or("notebooks")
            .into();
        let flag =
            |rest: &mut Map<String, Value>, k: &str| take(rest, k).as_bool().unwrap_or(false);
        Self {
            full_width: if new {
                true
            } else {
                flag(&mut rest, "full_width")
            },
            zoom: take(&mut rest, "zoom")
                .as_f64()
                .filter(|z| *z > 0.0)
                .unwrap_or(1.0),
            pages_folded: flag(&mut rest, "pages_folded"),
            books_folded: flag(&mut rest, "books_folded"),
            books_width: take(&mut rest, "books_width").as_f64(),
            backup_all: flag(&mut rest, "backup_all"),
            spell_check: take(&mut rest, "spell_check").as_bool() != Some(false),
            path,
            notebooks,
            markup,
            chats,
            reading,
            books_tab,
            unzipped: true,
            rest,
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

    /// The window's state kept with the notebooks (the open notebook and page, its tabs…), Python's keys untouched.
    pub fn extra(&self, key: &str) -> Option<&Value> {
        self.rest.get(key)
    }

    pub fn set_extra(&mut self, key: &str, value: Value) {
        self.rest.insert(key.into(), value);
    }

    fn to_value(&self) -> Value {
        let mut out = self.rest.clone();
        out.insert(
            "records".into(),
            Value::Array(self.notebooks.iter().map(Notebook::to_value).collect()),
        );
        out.insert("notes".into(), json!("markdown"));
        out.insert("full_width".into(), json!(self.full_width));
        out.insert("zoom".into(), json!(self.zoom));
        out.insert(
            "reading".into(),
            self.reading
                .as_ref()
                .map_or(Value::Null, OpenChat::to_value),
        );
        out.insert(
            "chats".into(),
            Value::Array(self.chats.iter().map(OpenChat::to_value).collect()),
        );
        out.insert("pages_folded".into(), json!(self.pages_folded));
        out.insert("books_folded".into(), json!(self.books_folded));
        out.insert("books_tab".into(), json!(self.books_tab));
        out.insert("markup".into(), json!(self.markup));
        out.insert("books_width".into(), json!(self.books_width));
        out.insert("backup_all".into(), json!(self.backup_all));
        out.insert("spell_check".into(), json!(self.spell_check));
        out.entry("host").or_insert(json!("here"));
        Value::Object(out)
    }

    /// Written now, whole, in place of the file (the file as it was kept in backups/ first: backup); each page's file
    /// written too (mirror_pages).
    /// Another host's changes to these notebooks taken in (baude_notesync's apply: a page changed both here and
    /// there keeps both) and saved: whether they were.
    pub fn take_changes(&mut self, changes: &Value) -> bool {
        let Some(list) = changes.as_array() else {
            return false;
        };
        let mut books: Vec<Value> = self.notebooks.iter().map(Notebook::to_value).collect();
        baude_notesync::apply(&mut books, list);
        // (all of them or none: a notebook that wouldn't read back isn't dropped)
        let Some(taken) = books
            .iter()
            .map(Notebook::from_value)
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        let was = std::mem::replace(&mut self.notebooks, taken);
        if self.save().is_err() {
            self.notebooks = was;
            return false;
        }
        true
    }

    pub fn save(&mut self) -> std::io::Result<()> {
        self.backup(false);
        let text = serde_json::to_vec_pretty(&self.to_value())?;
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
        fs::write(&path, serde_json::to_vec(&store.to_value()).unwrap()).unwrap();
        let back = Store::at(path);
        assert_eq!(back.extra("meta"), Some(&json!({"messages": [1]})));
        assert_eq!(back.notebooks[0].rest["messages"][0]["text"], "q");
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
