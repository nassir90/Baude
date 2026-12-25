//! The folders the Files page shows, watched for what changes in them on this machine.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError, mpsc},
    time::Duration,
};

use notify::{RecommendedWatcher, RecursiveMode};
use notify_debouncer_mini::{DebounceEventResult, DebouncedEventBatch, Debouncer, new_debouncer};

/// Changes said together: a file being written says so this often at most.
const TOGETHER: Duration = Duration::from_millis(500);
/// A folder that can't be watched (it isn't there) is tried again this often.
const AGAIN: Duration = Duration::from_secs(5);

/// What changed in a folder shown.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Changed {
    /// The folder, as it was given to show.
    pub folder: String,
    /// The one in it (None: any of them).
    pub path: Option<String>,
}

/// Each folder watched, and where it really is (what the system says changes by).
type Watched = Arc<Mutex<BTreeMap<String, PathBuf>>>;

enum Next {
    Show(BTreeSet<String>),
    /// A folder watched was itself moved, removed or made anew.
    Moved(PathBuf),
    Stop,
}

/// Dropped, it stops.
pub struct FolderWatch {
    shown: BTreeSet<String>,
    next: mpsc::Sender<Next>,
}

impl FolderWatch {
    /// changed: told, on a thread of its own, what changed in the folders shown; and of each folder as it starts being
    /// watched, for what changed in it before.
    pub fn start(changed: impl Fn(BTreeSet<Changed>) + Send + Sync + 'static) -> Self {
        let (next, asked) = mpsc::channel();
        let moved = next.clone();
        // (its own thread: a folder on a drive that's stopped answering holds up nothing else)
        let started = std::thread::Builder::new().name("files-watch".into()).spawn(move || run(&asked, moved, Arc::new(changed)));
        if let Err(why) = started {
            eprintln!("files: not watched for changes: {why}");
        }
        Self { shown: BTreeSet::new(), next }
    }

    /// folders are the ones shown from now on.
    pub fn show(&mut self, folders: BTreeSet<String>) {
        if self.shown != folders {
            let _ = self.next.send(Next::Show(folders.clone()));
            self.shown = folders;
        }
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        let _ = self.next.send(Next::Stop);
    }
}

fn run(asked: &mpsc::Receiver<Next>, moved: mpsc::Sender<Next>, changed: Arc<impl Fn(BTreeSet<Changed>) + Send + Sync + 'static>) {
    let watched = Watched::default();
    let (known, tell) = (watched.clone(), changed.clone());
    let watcher = new_debouncer(TOGETHER, move |events: DebounceEventResult| {
        let known = known.lock().unwrap_or_else(PoisonError::into_inner).clone();
        let all: BTreeSet<Changed> = match events {
            Ok(DebouncedEventBatch::Events(events)) => {
                for event in events.iter().filter(|e| known.values().any(|real| *real == e.path)) {
                    let _ = moved.send(Next::Moved(event.path.clone()));
                }
                events.iter().flat_map(|e| places(&known, &e.path)).collect()
            }
            // (too much at once to say what, or some of it lost)
            _ => known.into_keys().map(|folder| Changed { folder, path: None }).collect(),
        };
        if !all.is_empty() {
            tell(all);
        }
    });
    let mut watcher = match watcher {
        Ok(watcher) => watcher,
        Err(why) => return eprintln!("files: not watched for changes: {why}"),
    };
    let mut shown = BTreeSet::new();
    loop {
        let all = watched.lock().unwrap_or_else(PoisonError::into_inner).len() == shown.len();
        let next = if all { asked.recv().ok() } else {
            match asked.recv_timeout(AGAIN) {
                Err(mpsc::RecvTimeoutError::Timeout) => Some(Next::Show(shown.clone())),
                next => next.ok(),
            }
        };
        match next {
            Some(Next::Show(folders)) => shown = folders,
            Some(Next::Moved(real)) => {
                let _ = watcher.watcher().unwatch(&real);
                watched.lock().unwrap_or_else(PoisonError::into_inner).retain(|_, r| *r != real);
            }
            Some(Next::Stop) | None => return,
        }
        let new = follow(&mut watcher, &watched, &shown);
        if !new.is_empty() {
            changed(new);
        }
    }
}

/// watched made to be shown. Those that weren't.
fn follow(watcher: &mut Debouncer<RecommendedWatcher>, watched: &Watched, shown: &BTreeSet<String>) -> BTreeSet<Changed> {
    let was = watched.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let real = |folder: &String| was.get(folder).cloned().or_else(|| std::fs::canonicalize(folder).ok());
    let mut now: BTreeMap<String, PathBuf> = shown.iter().filter_map(|f| Some((f.clone(), real(f)?))).collect();
    let before: BTreeSet<&PathBuf> = was.values().collect();
    let wanted: BTreeSet<PathBuf> = now.values().cloned().collect();
    for gone in before.iter().filter(|real| !wanted.contains(**real)) {
        let _ = watcher.watcher().unwatch(gone);
    }
    for new in wanted.iter().filter(|real| !before.contains(real)) {
        // (one that can't be is tried again, AGAIN later)
        if watcher.watcher().watch(new, RecursiveMode::NonRecursive).is_err() {
            now.retain(|_, real| real != new);
        }
    }
    let new = now.keys().filter(|f| !was.contains_key(*f)).map(|f| Changed { folder: f.clone(), path: None }).collect();
    *watched.lock().unwrap_or_else(PoisonError::into_inner) = now;
    new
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

    fn folder(dir: &tempfile::TempDir, name: &str) -> String {
        let path = dir.path().join(name);
        std::fs::create_dir(&path).unwrap();
        path.to_string_lossy().into_owned()
    }

    fn any(folder: &str) -> Changed {
        Changed { folder: folder.into(), path: None }
    }

    fn picture(folder: &str) -> Changed {
        Changed { folder: folder.into(), path: Some(crate::side_panel::files::join(folder, "x.png")) }
    }

    /// Waits till it's said.
    fn told(rx: &mpsc::Receiver<BTreeSet<Changed>>, what: &Changed) {
        while !rx.recv_timeout(Duration::from_secs(60)).unwrap_or_else(|_| panic!("{what:?} never said")).contains(what) {}
    }

    #[test]
    fn says_what_changed_in_the_folders_shown_only() {
        let dir = tempfile::tempdir().unwrap();
        let (a, b) = (folder(&dir, "a"), folder(&dir, "b"));
        let (tx, rx) = mpsc::channel();
        let mut watch = FolderWatch::start(move |all| drop(tx.send(all)));
        watch.show([a.clone()].into());
        told(&rx, &any(&a));
        std::fs::write(format!("{a}/x.png"), "one").unwrap();
        told(&rx, &picture(&a));
        watch.show([b.clone()].into());
        told(&rx, &any(&b));
        while rx.try_recv().is_ok() {}
        std::fs::write(format!("{a}/x.png"), "again").unwrap();
        std::fs::write(format!("{b}/x.png"), "again").unwrap();
        let mut all = BTreeSet::new();
        while !all.contains(&picture(&b)) {
            all.extend(rx.recv_timeout(Duration::from_secs(60)).unwrap());
        }
        assert!(all.iter().all(|c| c.folder != a), "{all:?}");
        drop(watch);
        while rx.recv_timeout(Duration::from_secs(60)) != Err(mpsc::RecvTimeoutError::Disconnected) {}
    }

    #[test]
    fn a_folder_removed_and_made_again_is_still_watched() {
        let dir = tempfile::tempdir().unwrap();
        let a = folder(&dir, "a");
        let (tx, rx) = mpsc::channel();
        let mut watch = FolderWatch::start(move |all| drop(tx.send(all)));
        watch.show([a.clone()].into());
        told(&rx, &any(&a));
        std::fs::remove_dir(&a).unwrap();
        told(&rx, &any(&a));
        std::fs::create_dir(&a).unwrap();
        // (written till it's seen: when it's watched again isn't known)
        let seen = (0..60).any(|n| {
            std::fs::write(format!("{a}/x.png"), [n]).unwrap();
            std::iter::from_fn(|| rx.recv_timeout(Duration::from_secs(1)).ok()).any(|all| all.contains(&picture(&a)))
        });
        assert!(seen);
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
