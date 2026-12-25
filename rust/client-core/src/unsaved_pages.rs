//! Pages of docs their host doesn't have all of yet, on this computer's disk till it has: whatever becomes of the app
//! meanwhile (quit, crashed, the host out of reach), the next one saves them (docs.rs's resume). Each running app
//! keeps its own file, and holds a lock beside it, so another started meanwhile leaves it be.

use std::collections::BTreeMap;
use std::fs::{File, OpenOptions, TryLockError};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};

use crate::docs::Unsaved;

const NAMED: &str = "unsaved-pages-";

struct Shelf {
    dir: PathBuf,
    own: PathBuf,
    /// Held while the app runs, from the first page kept.
    lock: Option<File>,
    /// Each page view's.
    pages: BTreeMap<u64, Vec<Unsaved>>,
    /// The file has them.
    written: bool,
}

impl Shelf {
    fn new(dir: &Path, name: &str) -> Self {
        Self { dir: dir.to_owned(), own: dir.join(format!("{NAMED}{name}.json")), lock: None, pages: BTreeMap::new(), written: true }
    }

    /// The files other runs left.
    fn others(&self, kind: &str) -> Vec<PathBuf> {
        let own = self.own.with_extension(kind);
        let named = |path: &PathBuf| {
            *path != own
                && path.extension().is_some_and(|e| e == kind)
                && path.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with(NAMED))
        };
        std::fs::read_dir(&self.dir).into_iter().flatten().flatten().map(|f| f.path()).filter(named).collect()
    }

    fn keep(&mut self, by: u64, pages: Vec<Unsaved>) -> io::Result<()> {
        if self.pages.get(&by).map_or(&[][..], Vec::as_slice) == pages && self.written {
            return Ok(());
        }
        self.pages.insert(by, pages);
        self.written = false;
        self.write()?;
        self.written = true;
        Ok(())
    }

    fn write(&mut self) -> io::Result<()> {
        let all: Vec<&Unsaved> = self.pages.values().flatten().collect();
        if all.is_empty() {
            return match std::fs::remove_file(&self.own) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
                _ => Ok(()),
            };
        }
        std::fs::create_dir_all(&self.dir)?;
        if self.lock.is_none() {
            self.lock = lock(&self.own)?;
        }
        // (whole or not at all, and a person's notes: theirs alone to read)
        let new = self.own.with_extension("new");
        let mut open = OpenOptions::new();
        open.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
        let mut file = open.open(&new)?;
        file.write_all(&serde_json::to_vec(&all)?)?;
        std::fs::rename(&new, &self.own)
    }

    /// What runs that are over left, this one's now: theirs gone only once it's in this one's file.
    fn take(&mut self, by: u64) -> io::Result<Vec<Unsaved>> {
        let mut found = Vec::new();
        let mut over = Vec::new();
        for path in self.others("json") {
            // (one still running has its own)
            let Ok(Some(lock)) = lock(&path) else { continue };
            if let Some(pages) = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice::<Vec<Unsaved>>(&b).ok()) {
                found.extend(pages);
                over.push((path, lock));
            }
        }
        if !found.is_empty() {
            let before = self.pages.get(&by).cloned().unwrap_or_default();
            if let Err(why) = self.keep(by, [&before[..], &found].concat()) {
                // (still theirs: found again another time)
                self.pages.insert(by, before);
                return Err(why);
            }
        }
        for (path, _lock) in over {
            let _ = std::fs::remove_file(&path);
            let _ = std::fs::remove_file(path.with_extension("lock"));
        }
        // (locks of runs that saved all they had)
        for path in self.others("lock") {
            if !path.with_extension("json").exists() && let Ok(Some(_lock)) = lock(&path) {
                let _ = std::fs::remove_file(&path);
            }
        }
        Ok(found)
    }
}

/// The lock beside a file, or None: the app it's of is running (or only just isn't: a program it was starting right
/// then has the lock too, till that's started, so None is asked again).
fn lock(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new().write(true).create(true).truncate(false).open(path.with_extension("lock"))?;
    match file.try_lock() {
        Err(TryLockError::WouldBlock) => Ok(None),
        // (or a disk with no locks)
        _ => Ok(Some(file)),
    }
}

static SHELF: LazyLock<Option<Mutex<Shelf>>> = LazyLock::new(|| {
    use etcetera::BaseStrategy;
    let strategy = etcetera::choose_base_strategy().ok()?;
    let dir = strategy.state_dir().unwrap_or_else(|| strategy.data_dir()).join("baude");
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis());
    Some(Mutex::new(Shelf::new(&dir, &format!("{}-{at}", std::process::id()))))
});

/// What a page view (by: its own number) has unsaved now: in this app's file till it says otherwise.
pub fn keep(by: u64, pages: Vec<Unsaved>) {
    if let Some(shelf) = &*SHELF
        && let Err(why) = shelf.lock().unwrap().keep(by, pages)
    {
        eprintln!("baude: unsaved pages: {why}");
    }
}

/// Whether an earlier run left any.
pub fn any() -> bool {
    SHELF.as_ref().is_some_and(|shelf| !shelf.lock().unwrap().others("json").is_empty())
}

/// What earlier runs left, for that page view to save.
pub fn take(by: u64) -> Vec<Unsaved> {
    let taken = SHELF.as_ref().map(|shelf| shelf.lock().unwrap().take(by));
    taken.and_then(|t| t.map_err(|why| eprintln!("baude: unsaved pages: {why}")).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(text: &str) -> Vec<Unsaved> {
        let mut page = Unsaved::default();
        page.text = text.into();
        vec![page]
    }

    /// What a run that's over left. (Its lock may be held a moment more: by any program another test is starting.)
    fn left(shelf: &mut Shelf, by: u64) -> Vec<Unsaved> {
        let over = std::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let pages = shelf.take(by).unwrap();
            if !pages.is_empty() || std::time::Instant::now() > over {
                return pages;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
    }

    /// Pages kept are the next run's, once: not while the app that has them runs, nor lost by either's order.
    #[test]
    fn unsaved_pages_go_from_one_run_to_the_next() {
        let dir = tempfile::tempdir().unwrap();
        let mut first = Shelf::new(dir.path(), "1");
        first.keep(1, page("a")).unwrap();
        first.keep(2, page("b")).unwrap();
        // (another app started while it runs, with a page of its own)
        let mut second = Shelf::new(dir.path(), "2");
        second.keep(1, page("c")).unwrap();
        assert!(second.take(1).unwrap().is_empty());
        // (one of its views' is saved: only the other's is left)
        first.keep(1, Vec::new()).unwrap();
        drop(first);
        assert_eq!(left(&mut second, 1), page("b"));
        assert!(second.take(1).unwrap().is_empty());
        drop(second);
        let mut third = Shelf::new(dir.path(), "3");
        assert_eq!(left(&mut third, 7), [page("c"), page("b")].concat());
        // (and it's over before it's saved them: still there)
        drop(third);
        let mut fourth = Shelf::new(dir.path(), "4");
        assert_eq!(left(&mut fourth, 1).len(), 2);
        fourth.keep(1, Vec::new()).unwrap();
        assert!(!fourth.own.exists());
        drop(fourth);
        let mut fifth = Shelf::new(dir.path(), "5");
        let over = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while std::fs::read_dir(dir.path()).unwrap().count() > 0 {
            assert!(std::time::Instant::now() < over, "nothing left behind");
            assert!(fifth.take(1).unwrap().is_empty());
        }
    }

    /// A file that can't be read is left where it is, and what's written is its owner's alone to read.
    #[test]
    fn a_file_not_understood_is_left() {
        let dir = tempfile::tempdir().unwrap();
        let odd = dir.path().join("unsaved-pages-0.json");
        std::fs::write(&odd, "[{").unwrap();
        let mut shelf = Shelf::new(dir.path(), "1");
        assert!(shelf.take(1).unwrap().is_empty() && odd.exists());
        shelf.keep(1, page("a")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(std::fs::metadata(&shelf.own).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }
}
