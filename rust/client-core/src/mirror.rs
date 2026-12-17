//! A chat's transcript kept on this machine, its end as it was last read (client.py's mirror, P644): a chat opened
//! again after the app's started anew shows what it had at once, from here, and only what's newer is fetched from its
//! host (chat::first_read reads on from where what's held ends). Kept by its host's own id and the chat's, with when
//! it was last rotated: a Bot rotated since (a new conversation) or a transcript shorter than what's kept (another
//! one) lets it go. Only its last KEEP bytes: what a chat opens on (chat::TRANSCRIPT_FIRST) and a little more; older
//! pages are read from the host as they're scrolled to.

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::state::Transcript;

/// How much of a transcript's end is kept.
pub const KEEP: u64 = 256 * 1024;

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Kept {
    /// Where in the transcript what's kept starts.
    offset: u64,
    /// When the chat was last rotated as it was kept (a Bot's), its bits; none if it never had been.
    rotated: Option<u64>,
}

fn root() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .filter(|d| !d.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(std::env::temp_dir)
        .join("baude/mirrors")
}

/// A host's id as a folder's name: only what's safe in one (ids are UUIDs; anything else isn't kept).
fn safe(part: &str) -> Option<&str> {
    (!part.is_empty() && part.len() <= 128 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .then_some(part)
}

fn paths(root: &std::path::Path, host_id: &str, session: &str) -> Option<(PathBuf, PathBuf)> {
    let dir = root.join(safe(host_id)?);
    let session = safe(session)?;
    Some((dir.join(format!("{session}.jsonl")), dir.join(format!("{session}.json"))))
}

/// The end of what's held of transcript, KEEP long at most, contiguous: (where it starts, its bytes).
fn tail(transcript: &Transcript) -> Option<(u64, Vec<u8>)> {
    let mut chunks = transcript.chunks.values().rev();
    let last = chunks.next()?;
    let end = last.next;
    let mut start = last.offset;
    let mut pieces = vec![last];
    for chunk in chunks {
        if chunk.next != start || end - start >= KEEP {
            break;
        }
        start = chunk.offset;
        pieces.push(chunk);
    }
    let from = start.max(end.saturating_sub(KEEP));
    let mut bytes = Vec::with_capacity((end - from) as usize);
    for chunk in pieces.iter().rev() {
        let skip = from.saturating_sub(chunk.offset).min(chunk.bytes.len() as u64) as usize;
        bytes.extend_from_slice(&chunk.bytes[skip..]);
    }
    (!bytes.is_empty()).then_some((from, bytes))
}

/// What's held of a chat's transcript kept (its end), as it's left or the app quits.
pub fn save(host_id: &str, session: &str, rotated: Option<f64>, transcript: &Transcript) -> io::Result<()> {
    save_in(&root(), host_id, session, rotated, transcript)
}

fn save_in(root: &std::path::Path, host_id: &str, session: &str, rotated: Option<f64>, transcript: &Transcript) -> io::Result<()> {
    let Some((bytes_path, kept_path)) = paths(root, host_id, session) else { return Ok(()) };
    let Some((offset, bytes)) = tail(transcript) else { return Ok(()) };
    fs::create_dir_all(bytes_path.parent().expect("in its host's folder"))?;
    let kept = Kept { offset, rotated: rotated.map(f64::to_bits) };
    // (written aside and moved into place: a quit mid-write never leaves half of one)
    let write = |path: &PathBuf, data: &[u8]| -> io::Result<()> {
        let part = path.with_extension("part");
        fs::write(&part, data)?;
        fs::rename(&part, path)
    };
    write(&bytes_path, &bytes)?;
    write(&kept_path, &serde_json::to_vec(&kept).map_err(io::Error::other)?)
}

/// What's kept of a chat's transcript, if it's still the one its host has: (where it starts, its bytes). size: the
/// transcript's size as its host lists it now; rotated: when the chat was last rotated, as listed. One no longer good
/// (rotated since, or longer than the transcript is now) is let go.
pub fn load(host_id: &str, session: &str, rotated: Option<f64>, size: u64) -> Option<(u64, Vec<u8>)> {
    load_in(&root(), host_id, session, rotated, size)
}

fn load_in(root: &std::path::Path, host_id: &str, session: &str, rotated: Option<f64>, size: u64) -> Option<(u64, Vec<u8>)> {
    let (bytes_path, kept_path) = paths(root, host_id, session)?;
    let kept: Kept = serde_json::from_slice(&fs::read(&kept_path).ok()?).ok()?;
    let bytes = fs::read(&bytes_path).ok()?;
    if kept.rotated != rotated.map(f64::to_bits) || kept.offset + bytes.len() as u64 > size || bytes.is_empty() {
        let _ = fs::remove_file(bytes_path);
        let _ = fs::remove_file(kept_path);
        return None;
    }
    Some((kept.offset, bytes))
}

/// A chat's kept transcript let go of.
pub fn forget(host_id: &str, session: &str) {
    if let Some((bytes_path, kept_path)) = paths(&root(), host_id, session) {
        let _ = fs::remove_file(bytes_path);
        let _ = fs::remove_file(kept_path);
    }
}

/// The chat at item as its host lists it, for keeping: its host's own id, when it was last rotated, what's held.
fn of(network: &crate::network::Network, item: &crate::state::HostItem) -> Option<(String, Option<f64>, Transcript)> {
    network.read(|app| {
        let remote = app.hosts.remotes.get(&item.host)?;
        let host_id = remote.info.as_ref().map(|i| i.id.clone()).filter(|id| !id.is_empty())?;
        let chat = remote.chats.iter().find(|c| c.id == item.id)?;
        let rotated = chat.rotated.clone().flatten().and_then(|n| n.as_f64());
        Some((host_id, rotated, remote.transcripts.get(&item.id)?.clone()))
    })
}

/// The chat at item's transcript kept as it's left (another opened), written off the thread that asked.
pub fn keep(network: &crate::network::Network, item: &crate::state::HostItem) {
    if let Some((host_id, rotated, transcript)) = of(network, item) {
        let session = item.id.clone();
        std::thread::spawn(move || {
            let _ = save(&host_id, &session, rotated, &transcript);
        });
    }
}

/// The same, written now (the app quitting).
pub fn keep_now(network: &crate::network::Network, item: &crate::state::HostItem) {
    if let Some((host_id, rotated, transcript)) = of(network, item) {
        let _ = save(&host_id, &item.id, rotated, &transcript);
    }
}

/// The chat at item, as it's opened with none of its transcript held yet: what's kept of it put in place, so it shows
/// at once and only what's newer is read from its host. Whether there was.
pub fn restore(network: &crate::network::Network, item: &crate::state::HostItem) -> bool {
    let wanted = network.read(|app| {
        let remote = app.hosts.remotes.get(&item.host)?;
        if remote.transcripts.get(&item.id).is_some_and(|t| t.held().is_some()) {
            return None;
        }
        let host_id = remote.info.as_ref().map(|i| i.id.clone()).filter(|id| !id.is_empty())?;
        let chat = remote.chats.iter().find(|c| c.id == item.id)?;
        let size = chat.size.as_ref().and_then(crate::wire::Integer::as_i64)?.max(0) as u64;
        Some((host_id, chat.rotated.clone().flatten().and_then(|n| n.as_f64()), size))
    });
    let Some((host_id, rotated, size)) = wanted else { return false };
    let Some((offset, bytes)) = load(&host_id, &item.id, rotated, size) else { return false };
    network.seed_transcript(&item.host, &item.id, offset, size, bytes);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transcript(file: &[u8], from: u64) -> Transcript {
        let mut t = Transcript::default();
        t.seed_bytes(from, file.len() as u64, file[from as usize..].to_vec());
        t
    }

    #[test]
    fn a_chats_end_is_kept_and_read_back_while_its_host_has_it() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path();
        let save = |h: &str, s: &str, r: Option<f64>, t: &Transcript| save_in(root, h, s, r, t);
        let load = |h: &str, s: &str, r: Option<f64>, n: u64| load_in(root, h, s, r, n);
        let file = b"{\"a\":1}\n{\"b\":2}\n{\"c\":3}\n";
        let host = "11111111-2222-3333-4444-555555555555";
        save(host, "chat-1", None, &transcript(file, 0)).unwrap();
        let (offset, bytes) = load(host, "chat-1", None, file.len() as u64).unwrap();
        assert_eq!((offset, &bytes[..]), (0, &file[..]));
        // (the transcript grown since: still good, what's newer fetched)
        assert!(load(host, "chat-1", None, file.len() as u64 + 100).is_some());
        // (rotated since: a new conversation, let go)
        assert!(load(host, "chat-1", Some(1.0), file.len() as u64).is_none());
        assert!(load(host, "chat-1", None, file.len() as u64).is_none(), "gone once let go");
        // (shorter than what's kept: another transcript)
        save(host, "chat-2", Some(5.0), &transcript(file, 0)).unwrap();
        assert!(load(host, "chat-2", Some(5.0), 4).is_none());
        // (ids that aren't safe as names aren't kept)
        save("../x", "chat-3", None, &transcript(file, 0)).unwrap();
        assert!(load("../x", "chat-3", None, 100).is_none());
        assert!(!root.join("x").exists());
    }

    #[test]
    fn only_the_contiguous_end_is_kept_and_at_most_keep_bytes() {
        let mut t = Transcript::default();
        let line = |n: usize| format!("{{\"n\":{n:06}}}\n").into_bytes();
        let big: Vec<u8> = (0..40000).flat_map(line).collect();
        let size = big.len() as u64;
        t.seed_bytes(0, size, big[..1000].to_vec());
        t.seed_bytes(size - 300_000, size, big[(size - 300_000) as usize..].to_vec());
        let (from, bytes) = tail(&t).unwrap();
        assert_eq!(from, size - KEEP);
        assert_eq!(bytes.len() as u64, KEEP);
        assert_eq!(&bytes[..], &big[(size - KEEP) as usize..]);
    }
}
