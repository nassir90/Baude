//! The last chat read supplies Record's project, including while a note is visible.
use super::{meta::Passages, store::OpenChat};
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
    waiting: Option<(String, Passages)>,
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
}

/// The host refresh follows the first (local) results. Slow host calls must
/// not delay opening saved names or sending a passage.
pub fn live_names(folder: &str, place: glossary::Place, host: &str, connection: crate::side_panel::signal::live::Host) -> (Vec<RefItem>, crate::side_panel::signal::TableWatch) {
    let signal = crate::side_panel::signal::Signal::for_place(folder, place.clone(), true);
    signal.set_host(Some(connection));
    let watch = signal.watch_tables();
    signal.catalogue();
    (ref_search::palette_names_at(place, host), watch)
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

    /// Never auto-send a changed draft, or one from a different reading chat.
    pub fn defer(&mut self, text: &str, passages: &Passages) -> bool {
        self.waiting = None;
        if self.loading && passages.page.is_none() && !passages.picks.is_empty() {
            self.waiting = Some((text.to_owned(), passages.clone()));
            return true;
        }
        false
    }

    pub fn waiting(&self) -> bool {
        !self.loading && self.waiting.is_some()
    }

    pub fn resume(&mut self, text: &str, passages: &Passages) -> bool {
        !self.loading
            && self
                .waiting
                .take()
                .is_some_and(|(q, p)| q == text && p == *passages)
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;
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
    fn opening_again_refreshes_names_and_waiting_passage() {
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
        let mut p = Passages::default();
        p.pick("Review Lamp", false);
        assert!(r.defer("why", &p));
        assert!(!r.resume("why", &p));
        assert!(r.names.is_empty());
        let (g, result) = reload.run("");
        assert!(r.loaded(g, result));
        let (shown, count) = ref_search::search(&r.names, "Lam", 10, "");
        assert_eq!(count, 1);
        assert_eq!(shown[0].surface, "Lamp");
        assert!(r.resume("why", &p));
        assert!(
            p.message("why", "", false, &r.names)
                .contains("[project names in it]")
        );
        assert!(!r.resume("why", &p));
        let load = r.open().unwrap();
        assert_eq!(r.names[0].surface, "Lamp");
        assert!(r.defer("why", &p));
        let (g, result) = load.run("");
        r.loaded(g, result);
        assert!(!r.resume("changed", &p));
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
