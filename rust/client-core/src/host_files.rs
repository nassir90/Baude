//! Another host's files as a head here shows them: which paths are there (its folders' listings, list_dir, kept a
//! little), and a file brought here whole (read_file, a part at a time) to be shown as this machine's own are. One
//! brought is kept in the cache under its own name, known by its host, its path and which writing of it (its size and
//! when it was changed): one written again is brought again. MOST bytes of them are kept, the least lately used let go.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, atomic::{AtomicU64, Ordering}},
    time::{Duration, Instant, SystemTime},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{
    Integer,
    types::{Dir, File, ListDir, ListDirOp, ReadFile, ReadFileOp},
};
use sha2::{Digest, Sha256};

use crate::connection::{Client, Error};

/// What's at a path on a host.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub name: String,
    pub dir: bool,
    pub ignored: bool,
    pub size: Option<u64>,
    /// Which writing of it this is.
    pub stamp: String,
}

/// A folder's listing's used for this long before it's asked for again.
const LISTED_FOR: Duration = Duration::from_secs(30);
/// Asked for at a time.
const PART: u64 = 2 * 1024 * 1024;
const MOST: u64 = 512 * 1024 * 1024;
const MOST_PREVIEWS: u64 = 64 * 1024 * 1024;

type Listing = Arc<Vec<Item>>;
static LISTED: LazyLock<Mutex<HashMap<(String, PathBuf), (Instant, Listing)>>> = LazyLock::new(Mutex::default);

/// folder's entries on host, as it lists them (folders first, by name), asked for now.
pub async fn list(host: &str, client: &Client, folder: &Path) -> Result<Listing, String> {
    let ask = ListDir { op: ListDirOp::Value, req: None, trace: None, path: Some(folder.to_string_lossy().into_owned()) };
    let got: Dir = client.call(&ask).await.map_err(|e| e.to_string())?;
    if let Some(why) = got.error {
        return Err(why);
    }
    let items = got.entries.unwrap_or_default().into_iter().filter_map(|e| {
        let size = e.size.as_ref().and_then(Integer::as_i64).and_then(|n| u64::try_from(n).ok());
        Some(Item {
            name: e.name?,
            dir: e.dir == Some(true),
            ignored: e.ignored == Some(true),
            stamp: format!("{}:{}", size.unwrap_or(0), e.modified.map(|m| m.to_string()).unwrap_or_default()),
            size,
        })
    });
    let items: Listing = Arc::new(items.collect());
    let mut listed = LISTED.lock().unwrap_or_else(|e| e.into_inner());
    listed.retain(|_, (when, _)| when.elapsed() < LISTED_FOR);
    listed.insert((host.to_owned(), folder.to_owned()), (Instant::now(), Arc::clone(&items)));
    Ok(items)
}

/// What host last said path is, if its folder's been listed lately.
pub fn known(host: &str, path: &Path) -> Option<Item> {
    let (folder, name) = (path.parent()?.to_owned(), path.file_name()?.to_string_lossy());
    let listed = LISTED.lock().unwrap_or_else(|e| e.into_inner());
    listed.get(&(host.to_owned(), folder))?.1.iter().find(|i| *i.name == *name).cloned()
}

/// Those of paths that are on host, each folder of theirs listed once (if it hasn't been just now).
pub async fn there(host: &str, client: &Client, paths: &[PathBuf]) -> HashMap<PathBuf, Item> {
    let mut out = HashMap::new();
    let mut unread = HashSet::new();
    for path in paths {
        let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else { continue };
        let kept = LISTED.lock().unwrap_or_else(|e| e.into_inner()).get(&(host.to_owned(), folder.to_owned()))
            .filter(|(when, _)| when.elapsed() < LISTED_FOR).map(|(_, l)| Arc::clone(l));
        let listing = match kept {
            Some(l) => l,
            None if unread.contains(folder) => continue,
            None => match list(host, client, folder).await {
                Ok(l) => l,
                Err(_) => {
                    unread.insert(folder.to_owned());
                    continue;
                }
            },
        };
        if let Some(item) = listing.iter().find(|i| *i.name == *name.to_string_lossy()) {
            out.insert(path.clone(), item.clone());
        }
    }
    out
}

/// Part of a file on a host, as it answered.
pub(crate) struct Part {
    pub(crate) bytes: Vec<u8>,
    /// How big the whole file is.
    pub(crate) size: u64,
    /// Whether there's more of it, and where this part starts, as far as it said.
    pub(crate) more: bool,
    pub(crate) offset: Option<u64>,
}

/// Up to limit bytes of a file on a host from offset on; the inner error, why the host won't. session: the chat that
/// links it (what lets one outside the chats' folders be read).
pub(crate) async fn part(client: &Client, session: &str, path: &Path, offset: u64, limit: u64) -> Result<Result<Part, String>, Error> {
    let ask = ReadFile {
        op: ReadFileOp::Value,
        req: None,
        trace: None,
        path: Some(path.to_string_lossy().into_owned()),
        limit: Some(Integer::from(limit as i64)),
        offset: Some(Integer::from(offset as i64)),
        session: (!session.is_empty()).then(|| session.to_owned()),
    };
    let got: File = client.call(&ask).await?;
    if let Some(why) = got.error {
        return Ok(Err(why));
    }
    let number = |n: Option<&Integer>| n.and_then(Integer::as_i64).and_then(|n| u64::try_from(n).ok());
    Ok(STANDARD.decode(got.data.as_deref().unwrap_or_default()).map_err(|e| e.to_string()).map(|bytes| Part {
        bytes,
        size: number(got.size.as_ref()).unwrap_or(0),
        more: got.truncated == Some(true),
        offset: number(got.offset.as_ref()),
    }))
}

/// A file on a host read a part at a time, each given to take; why it can't be. most: larger is refused.
pub(crate) async fn read(client: &Client, session: &str, path: &Path, most: u64, mut take: impl FnMut(&[u8], u64) -> Result<(), String>) -> Result<(), String> {
    let mut done = 0u64;
    loop {
        let got = part(client, session, path, done, PART).await.map_err(|e| e.to_string())??;
        if got.size > most {
            return Err(format!("{} is too big to open here", path.display()));
        }
        let come = got.bytes.len() as u64;
        done += come;
        take(&got.bytes, got.size)?;
        if come == 0 || done >= got.size || !got.more && come < PART {
            return Ok(());
        }
    }
}

fn root() -> PathBuf {
    crate::folders::cache().join("baude").join("linked")
}

/// Where host's path of this writing is kept once it's brought.
fn kept_at(root: &Path, host: &str, path: &Path, stamp: &str) -> PathBuf {
    let digest = Sha256::digest(format!("{host}\0{}\0{stamp}", path.display()));
    let hash: String = digest.iter().take(10).map(|b| format!("{b:02x}")).collect();
    root.join(hash).join(path.file_name().unwrap_or_else(|| "file".as_ref()))
}

/// It, if it's here already.
pub fn here(host: &str, path: &Path, stamp: &str) -> Option<PathBuf> {
    Some(kept_at(&root(), host, path, stamp)).filter(|p| p.is_file())
}

fn previews() -> PathBuf {
    crate::folders::cache().join("baude").join("linked-previews")
}

/// The preview kept of a host's file that isn't here (keep_preview): its picture, and how many milliseconds it lasts.
pub fn preview(host: &str, path: &Path, stamp: &str) -> Option<(Vec<u8>, u64)> {
    preview_in(&previews(), host, path, stamp)
}

fn preview_in(root: &Path, host: &str, path: &Path, stamp: &str) -> Option<(Vec<u8>, u64)> {
    let at = std::fs::read_dir(kept_at(root, host, path, stamp).parent()?).ok()?.flatten().next()?.path();
    let length = at.file_stem()?.to_str()?.parse().ok()?;
    let picture = std::fs::read(&at).ok()?;
    if let Ok(f) = std::fs::File::options().append(true).open(&at) {
        let _ = f.set_modified(SystemTime::now());
    }
    Some((picture, length))
}

/// A host's file's preview kept for the next time it's shown: making it again would ask its host for parts of it.
pub fn keep_preview(host: &str, path: &Path, stamp: &str, picture: &[u8], length: u64) -> std::io::Result<()> {
    keep_preview_in(&previews(), host, path, stamp, picture, length)
}

fn keep_preview_in(root: &Path, host: &str, path: &Path, stamp: &str, picture: &[u8], length: u64) -> std::io::Result<()> {
    let to = kept_at(root, host, path, stamp).with_file_name(format!("{length}.jpg"));
    std::fs::create_dir_all(to.parent().unwrap_or(root))?;
    let mut part = tempfile::NamedTempFile::new_in(root)?;
    std::io::Write::write_all(&mut part, picture)?;
    part.persist(&to)?;
    tidy(root, &to, MOST_PREVIEWS);
    Ok(())
}

/// A host's file brought here (got: how much of it so far): where it's kept.
pub async fn fetch(host: &str, client: &Client, session: &str, path: &Path, stamp: &str, got: &AtomicU64) -> Result<PathBuf, String> {
    let to = kept_at(&root(), host, path, stamp);
    if to.is_file() {
        if let Ok(f) = std::fs::File::options().append(true).open(&to) {
            let _ = f.set_modified(SystemTime::now());
        }
        return Ok(to);
    }
    let folder = to.parent().unwrap_or(Path::new("/"));
    std::fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    // (written whole beside it, then put in place: two fetches of it at once each their own)
    let mut part = tempfile::NamedTempFile::new_in(folder).map_err(|e| e.to_string())?;
    got.store(0, Ordering::Relaxed);
    read(client, session, path, u64::MAX, |bytes, _| {
        got.fetch_add(bytes.len() as u64, Ordering::Relaxed);
        std::io::Write::write_all(&mut part, bytes).map_err(|e| e.to_string())
    })
    .await?;
    part.persist(&to).map_err(|e| e.to_string())?;
    tidy(&root(), &to, MOST);
    Ok(to)
}

/// Those past most let go of, the least lately used first, never but.
fn tidy(root: &Path, but: &Path, most: u64) {
    // (one half written as the app stopped: each file's in a folder of its own once it's whole)
    for left in std::fs::read_dir(root).into_iter().flatten().flatten() {
        let old = |m: std::fs::Metadata| m.is_file() && m.modified().is_ok_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(3600)));
        if left.metadata().is_ok_and(old) {
            let _ = std::fs::remove_file(left.path());
        }
    }
    let mut all: Vec<(SystemTime, u64, PathBuf)> = std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|d| {
            let file = std::fs::read_dir(d.path()).ok()?.flatten().next()?;
            let meta = file.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), file.path()))
        })
        .collect();
    all.sort();
    let mut total: u64 = all.iter().map(|(_, n, _)| n).sum();
    for (_, size, file) in all {
        if total <= most {
            break;
        }
        if file != but && let Some(folder) = file.parent() {
            total -= size;
            let _ = std::fs::remove_dir_all(folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_writing_of_a_file_is_kept_apart_under_its_own_name() {
        let at = |host, stamp| kept_at(Path::new("/c"), host, Path::new("/g/photos/dawn.jpg"), stamp);
        assert_eq!(at("a", "1:2").file_name().unwrap(), "dawn.jpg");
        assert_eq!(at("a", "1:2"), at("a", "1:2"));
        assert_ne!(at("a", "1:2"), at("a", "1:3"));
        assert_ne!(at("a", "1:2"), at("b", "1:2"));
    }

    #[test]
    fn a_preview_is_kept_by_its_writing() {
        let root = tempfile::tempdir().unwrap();
        let film = Path::new("/g/films/dawn.mp4");
        assert_eq!(preview_in(root.path(), "a", film, "1:2"), None);
        keep_preview_in(root.path(), "a", film, "1:2", b"picture", 61_500).unwrap();
        assert_eq!(preview_in(root.path(), "a", film, "1:2"), Some((b"picture".to_vec(), 61_500)));
        assert_eq!(preview_in(root.path(), "a", film, "1:3"), None);
        assert_eq!(preview_in(root.path(), "b", film, "1:2"), None);
        // (one left half written goes, not one being written)
        let (left, now) = (root.path().join(".tmpleft"), root.path().join(".tmpnow"));
        std::fs::write(&now, "x").unwrap();
        std::fs::File::create(&left).unwrap().set_modified(SystemTime::now() - Duration::from_secs(7200)).unwrap();
        keep_preview_in(root.path(), "a", film, "1:4", b"again", 1).unwrap();
        assert!(!left.exists() && now.exists());
    }

    #[test]
    fn the_least_lately_used_go_first() {
        let root = tempfile::tempdir().unwrap();
        let made: Vec<PathBuf> = (0..4u64)
            .map(|n| {
                let folder = root.path().join(n.to_string());
                std::fs::create_dir(&folder).unwrap();
                let file = folder.join("f");
                std::fs::write(&file, [0; 10]).unwrap();
                std::fs::File::options().append(true).open(&file).unwrap().set_modified(SystemTime::UNIX_EPOCH + Duration::from_secs(n)).unwrap();
                file
            })
            .collect();
        tidy(root.path(), &made[0], 20);
        assert_eq!(made.iter().map(|f| f.is_file()).collect::<Vec<_>>(), [true, false, false, true]);
    }
}
