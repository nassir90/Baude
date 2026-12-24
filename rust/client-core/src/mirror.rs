//! A chat's transcript kept on this machine, its end as it was last read (client.py's mirror, P644): a chat opened
//! again after the app's started anew shows what it had at once, from here, and only what's newer is fetched from its
//! host (chat::first_read reads on from where what's held ends). Kept by its host's own id and the chat's, with when
//! it was last rotated: a Bot rotated since (a new conversation) or a transcript shorter than what's kept (another
//! one) lets it go. Only its last KEEP bytes: what a chat opens on (chat::TRANSCRIPT_FIRST) and a little more; older
//! pages are read from the host as they're scrolled to. (A transcript is only ever added to, its conversation begun anew
//! only by rotating a Bot; what the host sends that disagrees with what's held throws what's held away: Transcript.)

use std::fs;
use std::io;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::state::Transcript;

/// How much of a transcript's end is kept.
pub const KEEP: u64 = 256 * 1024;

/// How much of what's kept is read again from its host as it's opened: what the host sends there and what's kept
/// compared (Transcript's insert throws what's held away where they differ), so a copy of a conversation since rewound
/// or reverted, and grown past where it was, isn't trusted on its length alone.
pub const VERIFY: u64 = 16 * 1024;

/// Where a chat restored from what's kept is read from as it's attached: VERIFY before the end of what's held (not
/// before its start), so its host's bytes overlap it and confirm it, or replace it.
pub fn verified_from(held: (u64, u64)) -> u64 {
    held.1.saturating_sub(VERIFY).max(held.0)
}

#[derive(Serialize, Deserialize, Debug, PartialEq)]
struct Kept {
    /// Where in the transcript what's kept starts.
    offset: u64,
    /// When the chat was last rotated as it was kept (a Bot's), its bits; none if it never had been.
    rotated: Option<u64>,
}

fn root() -> PathBuf {
    crate::folders::data().join("baude/mirrors")
}

/// A host's id as a folder's name: only what's safe in one (ids are UUIDs; anything else isn't kept).
fn safe(part: &str) -> Option<&str> {
    (!part.is_empty() && part.len() <= 128 && part.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
        .then_some(part)
}

fn path(root: &std::path::Path, host_id: &str, session: &str) -> Option<PathBuf> {
    Some(root.join(safe(host_id)?).join(format!("{}.jsonl", safe(session)?)))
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
    let Some(path) = path(root, host_id, session) else { return Ok(()) };
    let Some((offset, bytes)) = tail(transcript) else { return Ok(()) };
    fs::create_dir_all(path.parent().expect("in its host's folder"))?;
    // (one file: a line saying where it starts and when the chat was rotated, then the bytes; written aside under a
    // name of its own and moved into place, so a quit or another save mid-write never leaves half of one or a pair
    // that don't match)
    let kept = Kept { offset, rotated: rotated.map(f64::to_bits) };
    let mut data = serde_json::to_vec(&kept).map_err(io::Error::other)?;
    data.push(b'\n');
    data.extend_from_slice(&bytes);
    static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let part = path.with_extension(format!("{}.{n}.part", std::process::id()));
    fs::write(&part, &data)?;
    fs::rename(&part, &path).inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// What's kept of a chat's transcript, if it's still the one its host has: (where it starts, its bytes). size: the
/// transcript's size as its host lists it now; rotated: when the chat was last rotated, as listed. One no longer good
/// (rotated since, or longer than the transcript is now) is let go.
pub fn load(host_id: &str, session: &str, rotated: Option<f64>, size: u64) -> Option<(u64, Vec<u8>)> {
    load_in(&root(), host_id, session, rotated, size)
}

fn load_in(root: &std::path::Path, host_id: &str, session: &str, rotated: Option<f64>, size: u64) -> Option<(u64, Vec<u8>)> {
    let path = path(root, host_id, session)?;
    let data = fs::read(&path).ok()?;
    let split = data.iter().position(|b| *b == b'\n')?;
    let kept: Kept = serde_json::from_slice(&data[..split]).ok()?;
    let bytes = data[split + 1..].to_vec();
    let end = kept.offset + bytes.len() as u64;
    if kept.rotated != rotated.map(f64::to_bits) || end > size || bytes.is_empty() {
        let _ = fs::remove_file(&path);
        return None;
    }
    // (grown far past it since: what's newest read as a chat with nothing kept is (its last TRANSCRIPT_FIRST), not
    // all that came between)
    if size - end > crate::chat::TRANSCRIPT_FIRST {
        return None;
    }
    Some((kept.offset, bytes))
}

/// A chat's kept transcript let go of.
pub fn forget(host_id: &str, session: &str) {
    if let Some(path) = path(&root(), host_id, session) {
        let _ = fs::remove_file(path);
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

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, PartialEq)]
pub(crate) struct Source {
    slot: u64,
    host: String,
    rotated: Option<f64>,
    pub(crate) size: u64,
}

#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn source(app: &crate::state::AppState, item: &crate::state::HostItem) -> Option<Source> {
    let remote = app.hosts.remotes.get(&item.host)?;
    if remote.transcripts.get(&item.id).is_some_and(|t| t.held().is_some()) {
        return None;
    }
    let host = remote.info.as_ref().map(|i| i.id.clone()).filter(|id| !id.is_empty())?;
    let chat = remote.chats.iter().find(|c| c.id == item.id)?;
    let size = chat.size.as_ref().and_then(crate::wire::Integer::as_i64)?.max(0) as u64;
    let rotated = chat.rotated.clone().flatten().and_then(|n| n.as_f64());
    Some(Source { slot: remote.slot, host, rotated, size })
}

/// Only cold opens need disk. Check the original pane lifetime again when
/// installing bytes, since both the host and the selection can change meanwhile.
#[cfg(not(target_arch = "wasm32"))]
pub async fn restore(
    network: &crate::network::Network,
    item: &crate::state::HostItem,
    lifetime: &std::sync::Weak<()>,
) -> bool {
    let Some(wanted) = network.read(|app| source(app, item)) else { return false };
    let id = item.id.clone();
    let result = tokio::task::spawn_blocking(move || {
        let (offset, bytes) = load(&wanted.host, &id, wanted.rotated, wanted.size)?;
        Some((wanted, offset, bytes))
    }).await;
    let Ok(Some((wanted, offset, bytes))) = result else { return false };
    network.seed_transcript(item, &wanted, lifetime, offset, bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    fn slow_mirror_yields_to_host_bytes_or_changed_session() {
        use crate::hosts::{FoundBy, Remote};
        let item = crate::state::HostItem { host: "here".into(), id: "session".into() };
        let mut app = crate::state::AppState::default();
        let mut remote = Remote::new(1, item.host.clone(), Default::default(), FoundBy::Local);
        remote.info = Some(serde_json::from_str(r#"{"id":"host"}"#).unwrap());
        remote.chats.push(serde_json::from_str(r#"{"id":"session","size":8}"#).unwrap());
        app.hosts.remotes.insert(item.host.clone(), remote);
        let wanted = source(&app, &item).unwrap();
        app.hosts.remotes.get_mut(&item.host).unwrap().chats[0] =
            serde_json::from_str(r#"{"id":"session","size":8,"rotated":1.0}"#).unwrap();
        assert_ne!(source(&app, &item).as_ref(), Some(&wanted));
        let remote = app.hosts.remotes.get_mut(&item.host).unwrap();
        remote.chats[0].rotated = None;
        remote.transcripts.entry(item.id.clone()).or_default().seed_bytes(0, 8, b"fromhost".to_vec());
        assert!(source(&app, &item).is_none());
    }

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
        // (grown far past it: not put in place (its newest read as usual), but kept)
        assert!(load(host, "chat-1", None, file.len() as u64 + crate::chat::TRANSCRIPT_FIRST + 1).is_none());
        assert!(load(host, "chat-1", None, file.len() as u64).is_some());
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
    fn a_kept_copy_of_a_chat_since_reverted_and_grown_is_replaced_by_its_hosts_bytes() {
        // (kept: the conversation as it was; on its host since: rewound part way and grown past where it was)
        let line = |tag: &str, n: usize| format!("{{\"{tag}\":{n:06}}}\n").into_bytes();
        let old: Vec<u8> = (0..3000).flat_map(|n| line("old", n)).collect();
        let mut new: Vec<u8> = old[..old.len() / 2].to_vec();
        new.extend((0..3000).flat_map(|n| line("new", n)));
        assert!(new.len() > old.len(), "grown past the kept copy's length");
        let (mut t, kept_end) = (transcript(&old, 0), old.len() as u64);
        // (opened: read from VERIFY before the kept copy's end, the host's bytes from there on)
        let from = verified_from(t.held().unwrap());
        assert_eq!(from, kept_end - VERIFY);
        t.seed_bytes(from, new.len() as u64, new[from as usize..].to_vec());
        let held: Vec<u8> = t.chunks.values().flat_map(|c| c.bytes.iter().copied()).collect();
        assert!(new.ends_with(&held), "only the host's bytes held");
        assert!(t.held().unwrap().0 > 0, "the stale copy let go");
        // (unchanged on its host, only grown: the overlap agrees, the kept copy stays)
        let mut grown = old.clone();
        grown.extend(line("more", 1));
        let mut t = transcript(&old, 0);
        t.seed_bytes(verified_from(t.held().unwrap()), grown.len() as u64, grown[(kept_end - VERIFY) as usize..].to_vec());
        assert_eq!(t.held(), Some((0, grown.len() as u64)));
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
