//! Atomic file writes: a temporary file beside the path renamed into place so a reader never sees a half-written file.
//! A full disk doesn't fail a write that isn't strict: the previous file is kept, logged once, and the host carries on
//! in memory.

use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};


/// Paths a full disk kept from being written, said once each till they're written again.
static SAID: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// How a file's written: Python's mode (None: 0o666 less the umask), and whether a full disk is an error.
#[derive(Clone, Copy, Default)]
pub(crate) struct Options {
    pub mode: Option<u32>,
    pub strict: bool,
}

/// bytes written to path whole. Ok(false) if the disk's full and it isn't strict (the file as it was).
pub(crate) fn write(path: &Path, bytes: &[u8], options: Options) -> io::Result<bool> {
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let thread = format!("{:?}", std::thread::current().id());
    let thread: String = thread.chars().filter(char::is_ascii_digit).collect();
    let tmp = folder.join(format!(".{name}.{}.{thread}.tmp", std::process::id()));
    let result = (|| {
        fs::create_dir_all(folder)?;
        let mut opts = OpenOptions::new();
        opts.write(true).create(true).truncate(true);
        crate::platform::open_mode(&mut opts, options.mode.unwrap_or(0o666));
        let mut file = opts.open(&tmp)?;
        file.write_all(bytes)?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    match result {
        Ok(()) => {
            SAID.lock().unwrap().remove(path);
            Ok(true)
        }
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            #[cfg(unix)]
            let full = matches!(error.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT));
            #[cfg(not(unix))]
            let full = error.kind() == io::ErrorKind::StorageFull
                || matches!(error.raw_os_error(), Some(112 | 39));
            if !full || options.strict {
                return Err(error);
            }
            if SAID.lock().unwrap().insert(path.to_owned()) {
                eprintln!(
                    "baude-server: disk full: {} not saved (kept in memory; the one before stays)",
                    path.display()
                );
            }
            Ok(false)
        }
    }
}

/// Serialize value as JSON (pretty-printed when indent is set, compact otherwise).
pub(crate) fn dumps(value: &(impl serde::Serialize + ?Sized), indent: Option<usize>) -> Vec<u8> {
    if indent.is_some() {
        serde_json::to_vec_pretty(value)
    } else {
        serde_json::to_vec(value)
    }
    .expect("the host's own JSON always serializes")
}

/// value written to path as JSON.
pub(crate) fn write_json(
    path: &Path,
    value: &(impl serde::Serialize + ?Sized),
    indent: Option<usize>,
    options: Options,
) -> io::Result<bool> {
    write(path, &dumps(value, indent), options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn json_roundtrips_compact_and_pretty() {
        let value = json!({"a": [1, 2.5, "é😀\x7f"], "b": {}, "c": [], "d": null});
        assert_eq!(
            serde_json::from_slice::<Value>(&dumps(&value, None)).unwrap(),
            value
        );
        let pretty = dumps(&value, Some(1));
        assert!(pretty.contains(&b'\n'));
        assert_eq!(serde_json::from_slice::<Value>(&pretty).unwrap(), value);
    }
}
