//! The folders the Files page shows, watched for what changes in them on this machine.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::Duration,
};

use notify_debouncer_mini::{DebounceEventResult, new_debouncer};

/// Changes said together: a file being written says so this often at most.
const TOGETHER: Duration = Duration::from_millis(500);

/// What changed in a folder shown.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Changed {
    /// The folder, as it was given to show.
    pub folder: String,
    /// The one in it (None: any of them).
    pub path: Option<String>,
}

/// Each folder shown, and where it really is (what the system says changes by).
type Shown = Arc<Mutex<BTreeMap<String, PathBuf>>>;

/// Dropped, it stops.
pub struct FolderWatch {
    shown: BTreeSet<String>,
    next: mpsc::Sender<BTreeSet<String>>,
}

impl FolderWatch {
    /// changed: told, on a thread of its own, what changed in the folders shown.
    pub fn start(changed: impl Fn(BTreeSet<Changed>) + Send + 'static) -> Self {
        let (next, folders) = mpsc::channel();
        // (its own thread: a folder on a drive that's stopped answering holds up nothing else)
        let started = std::thread::Builder::new().name("files-watch".into()).spawn(move || run(&folders, changed));
        if let Err(why) = started {
            eprintln!("files: not watched for changes: {why}");
        }
        Self { shown: BTreeSet::new(), next }
    }

    /// folders are the ones shown from now on: those that weren't, whose changes till now it hasn't seen.
    pub fn show(&mut self, folders: BTreeSet<String>) -> Vec<String> {
        if self.shown == folders {
            return Vec::new();
        }
        let new = folders.difference(&self.shown).cloned().collect();
        let _ = self.next.send(folders.clone());
        self.shown = folders;
        new
    }
}

fn run(folders: &mpsc::Receiver<BTreeSet<String>>, changed: impl Fn(BTreeSet<Changed>) + Send + 'static) {
    let shown = Shown::default();
    let known = shown.clone();
    let watcher = new_debouncer(TOGETHER, move |events: DebounceEventResult| {
        let known = known.lock().unwrap_or_else(PoisonError::into_inner);
        let all: BTreeSet<Changed> = events.into_iter().flatten().flat_map(|e| places(&known, &e.path)).collect();
        drop(known);
        if !all.is_empty() {
            changed(all);
        }
    });
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(why) => return eprintln!("files: not watched for changes: {why}"),
    };
    while let Ok(mut next) = folders.recv() {
        while let Ok(later) = folders.try_recv() {
            next = later;
        }
        let real: BTreeMap<String, PathBuf> = next.into_iter().filter_map(|f| Some((f.clone(), std::fs::canonicalize(&f).ok()?))).collect();
        let was: BTreeSet<PathBuf> = {
            let mut shown = shown.lock().unwrap_or_else(PoisonError::into_inner);
            std::mem::replace(&mut *shown, real.clone()).into_values().collect()
        };
        let now: BTreeSet<PathBuf> = real.into_values().collect();
        for gone in was.difference(&now) {
            let _ = watcher.watcher().unwatch(gone);
        }
        for new in now.difference(&was) {
            // (one that can't be: read again as it's asked to be, as before)
            if let Err(why) = watcher.watcher().watch(new, notify::RecursiveMode::NonRecursive) {
                eprintln!("{}: not watched for changes: {why}", new.display());
            }
        }
    }
}

/// Where a change at path shows.
fn places(shown: &BTreeMap<String, PathBuf>, path: &Path) -> Vec<Changed> {
    let within = |folder: &String, real: &PathBuf| {
        if path == real {
            return Some(Changed { folder: folder.clone(), path: None });
        }
        let name = path.file_name().filter(|_| path.parent() == Some(real))?.to_string_lossy();
        // (git's own work isn't the folder's)
        (name != ".git").then(|| Changed { folder: folder.clone(), path: Some(super::join(folder, &name)) })
    };
    shown.iter().filter_map(|(folder, real)| within(folder, real)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_what_changed_in_the_folders_shown_only() {
        let dir = tempfile::tempdir().unwrap();
        let folder = |name: &str| {
            let path = dir.path().join(name);
            std::fs::create_dir(&path).unwrap();
            path.to_string_lossy().into_owned()
        };
        let (a, b) = (folder("a"), folder("b"));
        let (tx, rx) = mpsc::channel();
        let mut watch = FolderWatch::start(move |all| drop(tx.send(all)));
        let at = |folder: &str| Changed { folder: folder.into(), path: Some(crate::side_panel::files::join(folder, "x.png")) };
        // (written till it's seen: the watching starts on its own thread)
        let seen = |folder: &str| {
            (0..10).any(|n| {
                std::fs::write(format!("{folder}/x.png"), [n]).unwrap();
                wait(&rx, &at(folder))
            })
        };
        assert_eq!(watch.show([a.clone()].into()), [a.clone()]);
        assert!(watch.show([a.clone()].into()).is_empty(), "the same folders: nothing new");
        assert!(seen(&a));
        assert_eq!(watch.show([b.clone()].into()), [b.clone()]);
        assert!(seen(&b));
        while rx.try_recv().is_ok() {}
        std::fs::write(format!("{a}/x.png"), "again").unwrap();
        std::fs::write(format!("{b}/x.png"), "again").unwrap();
        let mut all = BTreeSet::new();
        while let Ok(more) = rx.recv_timeout(Duration::from_secs(3)) {
            all.extend(more);
        }
        assert!(all.iter().any(|c| c.folder == b) && all.iter().all(|c| c.folder != a), "{all:?}");
        drop(watch);
        let ended = std::time::Instant::now();
        while rx.recv_timeout(Duration::from_secs(20)) != Err(mpsc::RecvTimeoutError::Disconnected) {
            assert!(ended.elapsed().as_secs() < 20, "still watching");
        }
    }

    fn wait(rx: &mpsc::Receiver<BTreeSet<Changed>>, for_: &Changed) -> bool {
        std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(2)).ok()).any(|all| all.contains(for_))
    }

    #[test]
    fn a_change_is_said_by_the_folder_as_its_shown() {
        let shown = BTreeMap::from([("/tmp/a".to_owned(), PathBuf::from("/private/tmp/a")), ("/tmp/a/b".to_owned(), PathBuf::from("/private/tmp/a/b"))]);
        let said = |path: &str| places(&shown, Path::new(path));
        assert_eq!(said("/private/tmp/a/c.png"), [Changed { folder: "/tmp/a".into(), path: Some("/tmp/a/c.png".into()) }]);
        assert_eq!(said("/private/tmp/a/b"), [
            Changed { folder: "/tmp/a".into(), path: Some("/tmp/a/b".into()) },
            Changed { folder: "/tmp/a/b".into(), path: None },
        ]);
        assert!(said("/private/tmp/a/.git").is_empty() && said("/private/tmp/a/b/c/d").is_empty());
    }
}
