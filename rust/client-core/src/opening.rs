//! A chat opened: what's shown at once, and what's asked of its host (a window's, a well's, a call's, whichever head).
//! What this machine has of it is shown while its host is asked for what's newer, however much that is.

use std::sync::Weak;

use crate::{
    chat::{ChatOpenError, FirstRead, TRANSCRIPT_PAGE, first_read},
    connection::{Client, Error},
    history::ChatHistory,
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
    let read = network.read(|app| what_to_read(app, chat, before || restored, anew && !before));
    let reading = async {
        match read {
            FirstRead::On { from } => client.read_chat_from(&chat.id, from).await,
            FirstRead::Newest { from, rest } => {
                client.read_chat_from(&chat.id, from).await?;
                fill(network, client, chat, lifetime, rest).await
            }
        }
    };
    let (attached, read) = tokio::join!(client.attach_only(&chat.id, false), reading);
    ChatOpenError::check(attached, read)
}

/// What's read of chat's transcript. copy: what's held of it is this machine's copy, so its end is read again.
fn what_to_read(app: &AppState, chat: &HostItem, copy: bool, anew: bool) -> FirstRead {
    match first_read(app, chat, anew) {
        FirstRead::On { from } if copy => {
            let held = app.hosts.remotes.get(&chat.host).and_then(|r| r.transcripts.get(&chat.id)?.held());
            FirstRead::On { from: held.map_or(from, mirror::verified_from) }
        }
        read => read,
    }
}

/// How many pages are read back for something to show.
const LOOKS: usize = 16;

/// The rest of chat's newest page, back to rest, and on back while there's nothing in it to show: a picture an agent
/// read is one line, often longer than the page, and a chat that ended in one opened blank for good.
async fn fill(network: &Network, client: &Client, chat: &HostItem, lifetime: &Weak<()>, rest: u64) -> Result<(), Error> {
    for _ in 0..LOOKS {
        let held = network.read(|app| {
            let transcript = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
            let first = transcript.held()?.0;
            // (what's before rest is only for want of anything to show)
            Some((first, (first <= rest).then(|| ChatHistory::default().snapshot(transcript))))
        });
        let Some((first, page)) = held.filter(|(first, _)| *first > 0) else { return Ok(()) };
        let shows = |page| {
            let mut history = ChatHistory::default();
            history.apply_snapshot(page);
            !history.blocks.is_empty()
        };
        if lifetime.upgrade().is_none() || page.is_some_and(shows) {
            return Ok(());
        }
        let page = if first > rest { first - rest } else { TRANSCRIPT_PAGE };
        client.read_page_before(&chat.id, first, page).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        chat::{TRANSCRIPT_FIRST, TRANSCRIPT_NEWEST},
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
        let on = |from| FirstRead::On { from };
        let (near, chat) = app(HELD + 1000);
        assert_eq!(what_to_read(&near, &chat, false, true), on(HELD));
        // (a copy's end is read again, to be confirmed)
        assert_eq!(what_to_read(&near, &chat, true, true), on(HELD - mirror::VERIFY));
        let size = HELD + 10 * TRANSCRIPT_FIRST;
        let (far, chat) = app(size);
        let newest = FirstRead::Newest { from: size - TRANSCRIPT_NEWEST, rest: size - TRANSCRIPT_FIRST };
        for copy in [false, true] {
            assert_eq!(what_to_read(&far, &chat, copy, true), newest);
        }
        // (attached again under someone reading: all that came between)
        assert_eq!(what_to_read(&far, &chat, false, false), on(HELD));
        assert_eq!(what_to_read(&far, &chat, true, false), on(HELD - mirror::VERIFY));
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
