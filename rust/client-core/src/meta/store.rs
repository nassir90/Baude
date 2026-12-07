//! Baude's conversation with Meta (baudemeta.meta_store): its messages, its actions (the journal undo works from),
//! the conversations rotated away (past) and what Meta's to be told with the next message (told), one for the app,
//! kept in Baude's data folder's meta.json. Kept as JSON values, so what the Python app writes (and reads) round-trips
//! whole.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::SystemTime,
};

use etcetera::BaseStrategy;
use serde_json::{Map, Value, json};

use super::{KEEP, PAST_KEEP};

#[derive(Default)]
pub struct Store {
    pub messages: Vec<Value>,
    pub actions: Vec<Value>,
    pub past: Vec<Value>,
    pub told: Vec<String>,
    /// What else the file holds, kept as it was.
    rest: Map<String, Value>,
    path: Option<PathBuf>,
    /// The file's time when it was last read or written here: another app's write is taken up (reload).
    seen: Option<SystemTime>,
}

/// meta.json's place: Baude's data folder's (paths.data_dir("baude", "meta.json")).
pub fn default_path() -> io::Result<PathBuf> {
    let strategy = etcetera::choose_base_strategy().map_err(io::Error::other)?;
    Ok(strategy.data_dir().join("baude").join("meta.json"))
}

fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).and_then(|m| m.modified()).ok()
}

impl Store {
    /// One kept nowhere (a scene's, a test's).
    pub fn in_memory() -> Self {
        Self::default()
    }

    pub fn open(path: PathBuf) -> Self {
        let mut store = Self {
            path: Some(path),
            ..Self::default()
        };
        store.read();
        store
    }

    pub fn path(&self) -> Option<&Path> {
        self.path.as_deref()
    }

    fn read(&mut self) {
        let Some(path) = self.path.clone() else {
            return;
        };
        let kept: Value = fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_else(|| json!({}));
        let Value::Object(mut kept) = kept else {
            return;
        };
        let mut list = |key: &str| match kept.remove(key) {
            Some(Value::Array(items)) => items,
            _ => Vec::new(),
        };
        self.messages = list("messages")
            .into_iter()
            .filter(Value::is_object)
            .collect();
        self.actions = list("actions").into_iter().filter(Value::is_object).collect();
        self.past = list("past");
        self.told = list("told")
            .into_iter()
            .filter_map(|t| t.as_str().map(str::to_owned))
            .collect();
        self.rest = kept;
        self.seen = modified(&path);
    }

    /// Whether another app (another window's process, the Python app) wrote the file since: read again if so.
    pub fn reload(&mut self) -> bool {
        let Some(path) = self.path.clone() else {
            return false;
        };
        let now = modified(&path);
        if now.is_none() || now == self.seen {
            return false;
        }
        self.read();
        true
    }

    /// Kept: the newest KEEP messages and actions, PAST_KEEP past conversations.
    pub fn save(&mut self) -> io::Result<()> {
        for list in [&mut self.messages, &mut self.actions] {
            if list.len() > KEEP {
                list.drain(..list.len() - KEEP);
            }
        }
        if self.past.len() > PAST_KEEP {
            self.past.drain(..self.past.len() - PAST_KEEP);
        }
        let Some(path) = self.path.clone() else {
            return Ok(());
        };
        let mut out = self.rest.clone();
        out.insert("messages".into(), Value::Array(self.messages.clone()));
        out.insert("actions".into(), Value::Array(self.actions.clone()));
        out.insert("past".into(), Value::Array(self.past.clone()));
        out.insert(
            "told".into(),
            Value::Array(self.told.iter().cloned().map(Value::String).collect()),
        );
        let bytes = serde_json::to_vec(&Value::Object(out)).map_err(io::Error::other)?;
        crate::files::write_atomic(&path, &bytes)?;
        self.seen = modified(&path);
        Ok(())
    }

    /// A conversation rotated away (Rotate): kept, as a Bot's past ones are.
    pub fn keep_past(&mut self, messages: Vec<Value>, at: f64) {
        self.past.push(json!({"at": at, "messages": messages}));
    }

    pub fn action(&self, id: &str) -> Option<&Value> {
        self.actions.iter().find(|a| a["id"] == id)
    }

    pub fn action_mut(&mut self, id: &str) -> Option<&mut Value> {
        self.actions.iter_mut().find(|a| a["id"] == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_what_it_does_not_know() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("meta.json");
        fs::write(
            &path,
            r#"{"messages":[{"role":"user","text":"hi","t":1}],"actions":[],"other":{"x":1}}"#,
        )
        .unwrap();
        let mut store = Store::open(path.clone());
        assert_eq!(store.messages.len(), 1);
        store.told.push("(said)".into());
        store.save().unwrap();
        let back: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(back["other"]["x"], 1);
        assert_eq!(back["told"][0], "(said)");
    }
}
