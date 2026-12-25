//! A chat opened: what's shown at once, and what's asked of its host (a window's, a well's, a call's, whichever head).
//! What this machine has of it is shown while its host is asked for what's newer, however much that is.

use std::sync::Weak;

use crate::{
    chat::{ChatOpenError, first_read},
    connection::Client,
    mirror,
    network::Network,
    state::{AppState, HostItem},
};

/// Opens chat for as long as it's shown (lifetime). copied: whether what's held of it is this machine's copy, its host
/// yet to confirm it. anew: it's just come in sight, nowhere else (not attached again under someone reading it).
pub async fn open(
    network: &Network,
    client: &Client,
    chat: &HostItem,
    lifetime: &Weak<()>,
    copied: &tokio::sync::Mutex<bool>,
    anew: bool,
) -> Result<(), ChatOpenError> {
    // (this machine's copy put in place now, or while its host was out of reach: its host's to confirm)
    let (before, restored) = {
        let mut copied = copied.lock().await;
        (std::mem::take(&mut *copied), mirror::restore(network, chat, lifetime).await)
    };
    if lifetime.upgrade().is_none() {
        return Ok(());
    }
    // (a copy shown while its host was away has been there to read, and to scroll)
    let from = network.read(|app| read_from(app, chat, before || restored, anew && !before));
    client.open_chat_from(&chat.id, false, from).await
}

/// Where chat's transcript is read from. copy: what's held of it is this machine's copy, so its end is read again.
fn read_from(app: &AppState, chat: &HostItem, copy: bool, anew: bool) -> u64 {
    let newer = first_read(app, chat, anew);
    let held = app.hosts.remotes.get(&chat.host).and_then(|r| r.transcripts.get(&chat.id)?.held());
    match held {
        Some(held) if copy && newer == held.1 => mirror::verified_from(held),
        _ => newer,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chat::TRANSCRIPT_FIRST,
        hosts::{FoundBy, Remote},
        state::Transcript,
    };

    const HELD: u64 = 40_000;

    /// A chat of which its first HELD bytes are held, its host's list saying it's size long.
    fn app(size: u64) -> (AppState, HostItem) {
        let chat = HostItem { host: "studio".into(), id: "a".into() };
        let mut remote = Remote::new(1, "studio".into(), Default::default(), FoundBy::Local);
        remote.chats.push(serde_json::from_str(&format!(r#"{{"id":"a","size":{size}}}"#)).unwrap());
        remote.transcripts.entry("a".into()).or_default().seed_bytes(0, HELD, vec![b'\n'; HELD as usize]);
        let mut app = AppState::default();
        app.hosts.remotes.insert("studio".into(), remote);
        (app, chat)
    }

    #[test]
    fn a_chat_is_read_from_what_is_held_or_its_newest_page() {
        let (near, chat) = app(HELD + 1000);
        assert_eq!(read_from(&near, &chat, false, true), HELD);
        // (a copy's end is read again, to be confirmed)
        assert_eq!(read_from(&near, &chat, true, true), HELD - mirror::VERIFY);
        let size = HELD + 10 * TRANSCRIPT_FIRST;
        let (far, chat) = app(size);
        for copy in [false, true] {
            assert_eq!(read_from(&far, &chat, copy, true), size - TRANSCRIPT_FIRST);
        }
        // (attached again under someone reading: all that came between)
        assert_eq!(read_from(&far, &chat, false, false), HELD);
        assert_eq!(read_from(&far, &chat, true, false), HELD - mirror::VERIFY);
    }

    #[test]
    fn a_newest_page_past_what_is_held_replaces_it() {
        let mut t = Transcript::default();
        t.seed_bytes(0, 8, b"{\"a\":1}\n".to_vec());
        let was = t.revision.clone();
        t.seed_bytes(90, 100, b"x\n{\"b\":2}\n".to_vec());
        assert_eq!(t.held(), Some((92, 100)));
        assert!(!std::sync::Arc::ptr_eq(&was, &t.revision), "read anew by those who show it");
        // (what follows on, and a page before, are added)
        t.seed_bytes(100, 108, b"{\"c\":3}\n".to_vec());
        t.seed_bytes(84, 108, b"{\"d\":0}\n".to_vec());
        assert_eq!(t.held(), Some((84, 108)));
    }
}
