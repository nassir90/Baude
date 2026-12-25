//! A picture's file as it came, its bytes for whoever draws it, opens it large or copies it. A chat read back can have
//! hundreds of them: each of any size is put in a file of its own as it's read, and looked at through the system, which
//! has it in memory only while someone reads it. The file has no name and goes with the last that has the picture.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;
#[cfg(not(target_arch = "wasm32"))]
use std::sync::{Mutex, Weak};
use std::sync::Arc;

/// One picture's. Each place it's in has an Arc of its own, so a click tells which of two that are alike it was on.
#[derive(Clone)]
pub struct Encoded(Bytes);

#[derive(Clone)]
enum Bytes {
    Memory(Arc<[u8]>),
    #[cfg(not(target_arch = "wasm32"))]
    File(Arc<OnDisk>),
}

#[cfg(not(target_arch = "wasm32"))]
struct OnDisk {
    map: memmap2::Mmap,
    /// (Windows deletes it as it's closed. Elsewhere what's looked at stays without it, and a chat's hundreds would be
    /// more than an app may have open.)
    #[cfg(windows)]
    _file: std::fs::File,
}

/// A smaller one isn't worth a file.
#[cfg(not(target_arch = "wasm32"))]
const LEAST: usize = 64 * 1024;

/// Those in files now, by what's in them: a chat read again from its start, as each older page comes, has its pictures
/// afresh each time.
#[cfg(not(target_arch = "wasm32"))]
static AWAY: Mutex<Vec<(u64, Weak<OnDisk>)>> = Mutex::new(Vec::new());

impl Encoded {
    /// data put in a file, if it's of any size. (Blocking: a chat's, as it's read. With nowhere to put it, it stays in
    /// memory.)
    pub fn away(data: Vec<u8>) -> Arc<Self> {
        #[cfg(not(target_arch = "wasm32"))]
        if data.len() >= LEAST
            && let Some(file) = on_disk(&data)
        {
            return Arc::new(Self(Bytes::File(file)));
        }
        Arc::new(data.into())
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn on_disk(data: &[u8]) -> Option<Arc<OnDisk>> {
    let mut hasher = std::hash::DefaultHasher::new();
    data.hash(&mut hasher);
    let digest = hasher.finish();
    let here = |all: &[(u64, Weak<OnDisk>)]| {
        all.iter().filter(|(d, _)| *d == digest).filter_map(|(_, file)| file.upgrade()).find(|file| &file.map[..] == data)
    };
    if let Some(file) = here(&AWAY.lock().ok()?) {
        return Some(file);
    }
    let file = Arc::new(written(data).ok()?);
    let mut all = AWAY.lock().ok()?;
    // (another chat's reader put the same one away meanwhile)
    if let Some(file) = here(&all) {
        return Some(file);
    }
    all.retain(|(_, file)| file.strong_count() > 0);
    all.push((digest, Arc::downgrade(&file)));
    Some(file)
}

#[cfg(not(target_arch = "wasm32"))]
fn written(data: &[u8]) -> std::io::Result<OnDisk> {
    use std::io::Write as _;
    // (Linux's /tmp is often memory itself)
    let dir = if cfg!(target_os = "linux") { "/var/tmp".into() } else { std::env::temp_dir() };
    let mut file = tempfile::tempfile_in(dir)?;
    file.write_all(data)?;
    // SAFETY: the file has no name (on Windows it's this app's alone), so no one else writes to it or cuts it short, and
    // nothing here does once it's written.
    let map = unsafe { memmap2::Mmap::map(&file)? };
    Ok(OnDisk {
        map,
        #[cfg(windows)]
        _file: file,
    })
}

impl Deref for Encoded {
    type Target = [u8];

    fn deref(&self) -> &[u8] {
        match &self.0 {
            Bytes::Memory(data) => data,
            #[cfg(not(target_arch = "wasm32"))]
            Bytes::File(file) => &file.map,
        }
    }
}

/// In memory, as one that's just been attached is.
impl From<Vec<u8>> for Encoded {
    fn from(data: Vec<u8>) -> Self {
        Self(Bytes::Memory(data.into()))
    }
}

impl Default for Encoded {
    fn default() -> Self {
        Vec::new().into()
    }
}

impl PartialEq for Encoded {
    fn eq(&self, other: &Self) -> bool {
        self[..] == other[..]
    }
}

impl Eq for Encoded {}

impl Hash for Encoded {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self[..].hash(state);
    }
}

impl fmt::Debug for Encoded {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Encoded({} bytes)", self.len())
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::*;

    fn data(seed: u8) -> Vec<u8> {
        (0..LEAST * 2).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
    }

    fn file(picture: &Encoded) -> Option<&Arc<OnDisk>> {
        match &picture.0 {
            Bytes::File(file) => Some(file),
            Bytes::Memory(_) => None,
        }
    }

    #[test]
    fn a_picture_put_away_reads_as_it_was_and_a_small_one_stays() {
        let picture = Encoded::away(data(1));
        assert_eq!(picture[..], data(1));
        assert!(file(&picture).is_some());
        let small = Encoded::away(vec![1, 2, 3]);
        assert_eq!((small[..].to_vec(), file(&small).is_none()), (vec![1, 2, 3], true));
    }

    #[test]
    fn one_read_again_has_the_same_file_and_it_goes_with_the_last() {
        let first = Encoded::away(data(2));
        let again = Encoded::away(data(2));
        assert!(Arc::ptr_eq(file(&first).unwrap(), file(&again).unwrap()));
        assert!(!Arc::ptr_eq(&first, &again), "each place it's in is its own");
        assert_ne!(first, Encoded::away(data(3)));
        let left = Arc::downgrade(file(&first).unwrap());
        drop(first);
        assert!(left.upgrade().is_some());
        drop(again);
        assert!(left.upgrade().is_none());
    }
}
