//! The last chat read supplies Record's project, including while a note is visible.
use super::store::OpenChat;
use crate::{
    ref_search::{self, RefItem},
    side_panel::signal::{glossary, resolve},
};

#[derive(Default)]
pub struct Reading {
    pub generation: u64,
    pub selection: u64,
    pub folder: Option<String>,
    pub names: Vec<RefItem>,
    pub place: Option<glossary::Place>,
    pub github: Option<String>,
    pub loading: bool,
    pub pending: Option<String>,
    chat: Option<OpenChat>,
}

pub struct Load {
    generation: u64,
    chat: OpenChat,
}

#[derive(Default)]
pub struct Loaded {
    folder: Option<String>,
    place: Option<glossary::Place>,
    github: Option<String>,
    names: Vec<RefItem>,
}

impl Load {
    pub fn run(self, host: &str) -> (u64, Loaded) {
        let mut result = Loaded {
            folder: self.chat.folder(),
            ..Default::default()
        };
        if let Some(folder) = &result.folder {
            let place = glossary::place(folder);
            result.names = ref_search::palette_names_at(place.clone(), host);
            result.github = place.top.as_deref().and_then(resolve::github_repo);
            result.place = Some(place);
        }
        (self.generation, result)
    }

    /// Only the names, for a message quoting this chat.
    pub fn names(self, host: &str) -> Vec<RefItem> {
        self.run(host).1.names
    }
}

impl Reading {
    pub fn existing_tab<'a>(
        mut tabs: impl Iterator<Item = Option<&'a OpenChat>>,
        path: &str,
    ) -> Option<usize> {
        tabs.position(|chat| chat.is_some_and(|c| c.path == path))
    }

    /// The same list remains open as the query grows.
    pub fn at_open(
        &mut self,
        before: Option<(char, usize)>,
        now: Option<(char, usize)>,
    ) -> Option<Load> {
        if before != now && matches!(now, Some(('@', _))) {
            self.open()
        } else {
            None
        }
    }

    pub fn select(&mut self, visible: Option<&OpenChat>, last: &mut Option<OpenChat>) -> bool {
        if let Some(chat) = visible {
            *last = Some(chat.clone());
        }
        if self.chat == *last {
            return false;
        }
        *self = Self {
            chat: last.clone(),
            generation: self.generation + 1,
            selection: self.selection + 1,
            ..Default::default()
        };
        true
    }

    /// Keep the previous rows visible until the latest open's result arrives.
    pub fn open(&mut self) -> Option<Load> {
        let chat = self.chat.clone()?;
        self.generation += 1;
        self.loading = true;
        Some(Load {
            generation: self.generation,
            chat,
        })
    }

    pub fn loaded(&mut self, generation: u64, result: Loaded) -> bool {
        if generation != self.generation || !self.loading {
            return false;
        }
        self.folder = result.folder;
        self.place = result.place;
        self.github = result.github;
        self.names = result.names;
        self.loading = false;
        true
    }

    /// The names a message quoting `chat` is sent with: the ones here if it's the chat being read and they're in, else
    /// a load of the message's own, which another chat being picked meanwhile neither stops nor changes.
    pub fn names_of(&self, chat: &OpenChat) -> Result<Vec<RefItem>, Load> {
        if !self.loading && self.chat.as_ref().is_some_and(|c| c.path == chat.path) {
            return Ok(self.names.clone());
        }
        Err(Load {
            generation: self.generation,
            chat: chat.clone(),
        })
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
    use crate::record::meta::Passages;
    fn chat(path: &std::path::Path) -> OpenChat {
        OpenChat {
            cwd: path.to_string_lossy().into_owned(),
            ..Default::default()
        }
    }
    fn save(dir: &std::path::Path) {
        let dir = dir.join(".baude");
        std::fs::create_dir_all(&dir).unwrap();
        let db = rusqlite::Connection::open(dir.join("signal.db")).unwrap();
        db.execute_batch(glossary::SCHEMA).unwrap();
        db.execute_batch(
            "INSERT INTO entity (id,kind,canonical,status) VALUES (1,'file','Lamp.md','resolved');
        INSERT INTO alias (surface,entity_id) VALUES ('Lamp',1);
        INSERT INTO location (entity_id,role,path,line) VALUES (1,'definition','Lamp.md',1);",
        )
        .unwrap();
    }
    #[test]
    fn opening_again_refreshes_names() {
        let dir = tempfile::tempdir().unwrap();
        let mut r = Reading::default();
        r.select(Some(&chat(dir.path())), &mut None);
        let (g, result) = r.open().unwrap().run("");
        assert!(r.loaded(g, result));
        assert!(r.names.is_empty());
        save(dir.path());
        let at = Some(('@', 0));
        let reload = r.at_open(None, at).unwrap();
        for _ in "Light".chars() {
            assert!(r.at_open(at, at).is_none());
        }
        assert!(r.names.is_empty());
        let (g, result) = reload.run("");
        assert!(r.loaded(g, result));
        let (shown, count) = ref_search::search(&r.names, "Lam", 10, "");
        assert_eq!(count, 1);
        assert_eq!(shown[0].surface, "Lamp");
        let _load = r.open().unwrap();
        assert_eq!(r.names[0].surface, "Lamp");
    }
    #[test]
    fn a_message_has_the_names_of_the_chat_it_quotes() {
        let dir = tempfile::tempdir().unwrap();
        save(dir.path());
        let mut quoted = chat(dir.path());
        quoted.path = "quoted".into();
        let mut other = chat(&dir.path().join("missing"));
        other.path = "other".into();
        let mut p = Passages::default();
        p.pick("Review Lamp", false);
        let says = |names: &[RefItem]| {
            p.message("why", "", false, names)
                .contains("[project names in it]\n- Lamp:")
        };
        let (mut r, mut last) = (Reading::default(), None);
        r.select(Some(&quoted), &mut last);
        let reading = r.open().unwrap();
        // (sent before the names are in, and another chat picked before they are)
        let sent = r.names_of(&quoted).err().expect("still loading");
        r.select(Some(&other), &mut last);
        let elsewhere = r.open().unwrap();
        assert!(says(&sent.names("")));
        // (it took nothing of the chat now read, whose own load goes on)
        let (g, result) = reading.run("");
        assert!(!r.loaded(g, result));
        let (g, result) = elsewhere.run("");
        assert!(r.loaded(g, result));
        // (sent with the other chat read, and in: the quoted chat's names still)
        assert!(r.names.is_empty());
        assert!(says(&r.names_of(&quoted).err().expect("another chat's").names("")));
        // (back on it with its names in: at once)
        r.select(Some(&quoted), &mut last);
        let (g, result) = r.open().unwrap().run("");
        assert!(r.loaded(g, result));
        assert!(says(&r.names_of(&quoted).ok().expect("here already")));
    }
    #[test]
    fn existing_chat_then_note_rejects_late_project_and_older_open() {
        let dir = tempfile::tempdir().unwrap();
        let mut a = chat(dir.path());
        a.path = "A".into();
        let b = chat(&dir.path().join("missing"));
        let mut r = Reading::default();
        let mut last = None;
        for c in [&a, &b] {
            assert!(r.select(Some(c), &mut last));
        }
        let stale = r.open().unwrap();
        let tabs = [None, Some(&a), Some(&b)];
        let existing = Reading::existing_tab(tabs.into_iter(), "A").unwrap();
        assert_eq!(existing, 1);
        assert!(r.select(tabs[existing], &mut last));
        assert!(!r.select(None, &mut last));
        assert_eq!(last, Some(a));
        let earlier = r.open().unwrap();
        let (g, result) = r.open().unwrap().run("");
        for load in [stale, earlier] {
            let (old, value) = load.run("");
            assert!(!r.loaded(old, value));
            assert!(r.loading);
        }
        assert!(r.loaded(g, result));
        assert_eq!(r.folder, last.unwrap().folder());
    }
    #[test]
    fn folder_created_and_removed_between_opens() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("later");
        let mut r = Reading::default();
        r.select(Some(&chat(&path)), &mut None);
        for exists in [false, true, false] {
            if exists {
                std::fs::create_dir(&path).unwrap()
            } else if path.exists() {
                std::fs::remove_dir(&path).unwrap()
            }
            let (g, result) = r.open().unwrap().run("");
            assert!(r.loaded(g, result));
            assert_eq!(r.folder.is_some(), exists);
        }
    }
}
