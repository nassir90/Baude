//! What Baude takes of its machine's disk (BaudeInternal#620), for telemetry_read: its own folders (its data folder's
//! entries, the host's own folder's entries, its cache, state and settings) and the agents' own transcripts of the
//! host's chats kept outside them (Claude Code's, with the folder of subagents and tool results beside each). Measured
//! off the host's lock, at most once an hour; a read before the first measure waits for it, later ones get the last.

use std::{
    path::{Path, PathBuf},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use baude_wire::types as wire;

use crate::state::TranscriptFinder;

/// How old a measure may be before another's taken.
const FRESH: Duration = Duration::from_secs(3600);

static LAST: Mutex<Option<(Instant, wire::TelemetryDisk)>> = Mutex::new(None);
static MEASURING: AtomicBool = AtomicBool::new(false);

/// What Baude takes of the disk, as last measured: measured now if it never has been, and again in the background
/// once it's an hour old. host_dir: the host's own folder; transcripts: its chats' agent transcripts, to be found.
pub(crate) fn latest(host_dir: PathBuf, transcripts: Vec<TranscriptFinder>) -> Option<wire::TelemetryDisk> {
    let last = LAST.lock().unwrap().clone();
    match last {
        Some((at, disk)) if at.elapsed() < FRESH => Some(disk),
        Some((_, disk)) => {
            if !MEASURING.swap(true, Ordering::SeqCst) {
                std::thread::spawn(move || {
                    // (let go of even if measuring panics: a later read measures again)
                    struct Done;
                    impl Drop for Done {
                        fn drop(&mut self) {
                            MEASURING.store(false, Ordering::SeqCst);
                        }
                    }
                    let _done = Done;
                    keep(measure(&host_dir, transcripts));
                });
            }
            Some(disk)
        }
        None => {
            let disk = measure(&host_dir, transcripts);
            keep(disk.clone());
            Some(disk)
        }
    }
}

fn keep(disk: wire::TelemetryDisk) {
    *LAST.lock().unwrap() = Some((Instant::now(), disk));
}

/// Baude's folders and its chats' transcripts measured, the largest part first.
fn measure(host_dir: &Path, transcripts: Vec<TranscriptFinder>) -> wire::TelemetryDisk {
    let host = crate::state::real(host_dir);
    let mut folders: Vec<PathBuf> = Vec::new();
    let data = crate::state::xdg("XDG_DATA_HOME", ".local/share").join("baude");
    // (the data folder's entries, but one holding the host's own folder (or being it), which is split into its own)
    for entry in entries(&data) {
        if !host.starts_with(crate::state::real(&entry)) {
            folders.push(entry);
        }
    }
    folders.extend(entries(host_dir));
    for (variable, fallback) in [("XDG_CACHE_HOME", ".cache"), ("XDG_STATE_HOME", ".local/state"), ("XDG_CONFIG_HOME", ".config")] {
        folders.push(crate::state::xdg(variable, fallback).join("baude"));
    }
    // (none counted twice: a folder inside another counted, or the same one reached twice, left out)
    let mut reals: Vec<PathBuf> = Vec::new();
    folders.retain(|f| {
        let r = crate::state::real(f);
        let fresh = !reals.iter().any(|seen| r.starts_with(seen) || seen.starts_with(&r));
        if fresh {
            reals.push(r);
        }
        fresh
    });
    let mut parts: Vec<wire::TelemetryDiskPart> = folders
        .iter()
        .filter(|f| f.symlink_metadata().is_ok())
        .map(|f| {
            let (bytes, files) = size(f);
            wire::TelemetryDiskPart {
                what: wire::TelemetryDiskPartWhat::Folder,
                path: Some(Some(shown(f))),
                bytes: (bytes as i64).into(),
                files: (files as i64).into(),
            }
        })
        .collect();
    // (an agent's transcript in one of Baude's folders is counted with it: only ones outside them here, each once,
    // however many chats share it)
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut seen = std::collections::BTreeSet::new();
    for found in transcripts.into_iter().filter_map(TranscriptFinder::find) {
        let r = crate::state::real(&found);
        if reals.iter().any(|f| r.starts_with(f)) || !seen.insert(r) {
            continue;
        }
        let (b, n) = size(&found);
        bytes += b;
        files += n;
        // (its subagents' transcripts and tool results, in the folder named as it is, beside it)
        let beside = found.with_extension("");
        if beside.is_dir() {
            let (b, n) = size(&beside);
            bytes += b;
            files += n;
        }
    }
    if files > 0 {
        parts.push(wire::TelemetryDiskPart {
            what: wire::TelemetryDiskPartWhat::Transcripts,
            path: Some(None),
            bytes: (bytes as i64).into(),
            files: (files as i64).into(),
        });
    }
    parts.sort_by_key(|p| std::cmp::Reverse(p.bytes.as_i64().unwrap_or(0)));
    let total: i64 = parts.iter().filter_map(|p| p.bytes.as_i64()).sum();
    wire::TelemetryDisk { at: crate::state::number(crate::state::now()), total: total.into(), parts }
}

fn entries(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    out.sort();
    out
}

/// A path as it's shown: ~ for the home folder.
fn shown(path: &Path) -> String {
    let home = crate::state::home();
    match path.strip_prefix(&home) {
        Ok(rest) if !home.as_os_str().is_empty() => format!("~/{}", rest.display()),
        _ => path.display().to_string(),
    }
}

/// What a file or folder takes on the disk (its blocks, where the system says them) and how many files it holds.
/// Links aren't followed.
fn size(path: &Path) -> (u64, u64) {
    let (mut bytes, mut files) = (0u64, 0u64);
    let mut stack = vec![path.to_path_buf()];
    while let Some(at) = stack.pop() {
        let Ok(meta) = at.symlink_metadata() else { continue };
        bytes += taken(&meta);
        if meta.is_dir() {
            stack.extend(std::fs::read_dir(&at).into_iter().flatten().flatten().map(|e| e.path()));
        } else {
            files += 1;
        }
    }
    (bytes, files)
}

#[cfg(unix)]
fn taken(meta: &std::fs::Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    meta.blocks() * 512
}

#[cfg(not(unix))]
fn taken(meta: &std::fs::Metadata) -> u64 {
    meta.len()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_folder_is_measured_with_its_files_and_links_not_followed() {
        let dir = std::env::temp_dir().join(format!("baude-diskuse-{}", std::process::id()));
        let inner = dir.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        std::fs::write(dir.join("a"), vec![1u8; 10_000]).unwrap();
        std::fs::write(inner.join("b"), vec![1u8; 20_000]).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink("/usr", dir.join("link")).unwrap();
        let (bytes, files) = super::size(&dir);
        assert_eq!(files, if cfg!(unix) { 3 } else { 2 });
        assert!(bytes >= 30_000 && bytes < 10_000_000, "{bytes}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
