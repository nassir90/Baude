//! A chat opened: what's shown at once, and what's asked of its host (a window's, a well's, a call's, whichever head).
//! What this machine has of it is shown while its host is asked for what's newer, however much that is.

use std::{sync::Weak, time::Duration};

use crate::{
    chat::{ChatOpenError, FirstRead, Newest, TRANSCRIPT_FIRST, TRANSCRIPT_NEWEST, TRANSCRIPT_PAGE, first_read, newest, unsigned},
    connection::{Client, Error},
    history::ChatHistory,
    mirror,
    network::Network,
    state::{AppState, HostItem, Transcript},
};

/// Opens chat for as long as it's shown (lifetime). copied: whether what's held of it is this machine's copy, its host
/// yet to confirm it; locked while it's read, so another pane it's opened in reads on from what this one got. anew: no
/// one's reading further up in it, so its newest can take the place of what's held.
pub async fn open(
    network: &Network,
    client: &Client,
    chat: &HostItem,
    lifetime: &Weak<()>,
    copied: &tokio::sync::Mutex<bool>,
    anew: bool,
) -> Result<(), ChatOpenError> {
    let reading = async {
        // (this machine's copy put in place now, or while its host was out of reach: its host's to confirm)
        let mut copied = copied.lock().await;
        *copied |= mirror::restore(network, chat, lifetime).await;
        if lifetime.upgrade().is_none() {
            return Ok(());
        }
        read(network, client, chat, lifetime, *copied, anew).await?;
        *copied = false;
        Ok(())
    };
    let (attached, read) = tokio::join!(client.attach_only(&chat.id, false), reading);
    ChatOpenError::check(attached, read)
}

async fn read(network: &Network, client: &Client, chat: &HostItem, lifetime: &Weak<()>, copy: bool, anew: bool) -> Result<(), Error> {
    let Newest { from, rest } = match network.read(|app| what_to_read(app, chat, copy, anew)) {
        FirstRead::On { from } => {
            let (to, _) = client.read_on_from(&chat.id, from).await?;
            landed(network, chat, to).await;
            if shows(network, chat) {
                fill_holes(network, client, chat, lifetime).await;
                return Ok(());
            }
            // (what's held is the middle of a long line: an opening that was cut short, or a copy of a picture's end)
            network.read(|app| newest(app, chat))
        }
        FirstRead::Newest(newest) => newest,
    };
    network.at_newest(chat, 0);
    let (to, line) = client.read_on_from(&chat.id, from).await?;
    if to > from {
        landed(network, chat, to).await;
    }
    fill(network, client, chat, lifetime, rest, line).await?;
    fill_holes(network, client, chat, lifetime).await;
    Ok(())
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

/// How many times what's further back is read for something to show.
const LOOKS: usize = 16;

/// The rest of chat's newest page, back to rest. One with nothing in it to show (a picture an agent read is one line,
/// often longer than the page) is read on back from, a little at a time, till there's something. line: where the line
/// the page starts part way through begins, as its host says.
async fn fill(
    network: &Network,
    client: &Client,
    chat: &HostItem,
    lifetime: &Weak<()>,
    rest: u64,
    mut line: Option<u64>,
) -> Result<(), Error> {
    let mut further = false;
    let mut page = TRANSCRIPT_PAGE;
    for _ in 0..LOOKS {
        // (nothing held: its last line's still being written, and nothing before it was in the page)
        let first = of(network, chat, Transcript::held).map_or(0, |(first, _)| first);
        if lifetime.upgrade().is_none() {
            return Ok(());
        }
        if shows(network, chat) {
            if first > rest && !further {
                client.read_page_before(&chat.id, first, first - rest).await?;
            }
            return Ok(());
        }
        match line {
            Some(0) => return Ok(()),
            // (past the line without reading it)
            Some(at) => {
                let from = at.saturating_sub(TRANSCRIPT_NEWEST);
                network.at_newest(chat, at);
                let page = client.read_transcript(&chat.id, from, at - from).await?;
                landed(network, chat, at).await;
                line = unsigned(&page.line).or(Some(from));
                further = true;
            }
            // (its host is from before it said so, or the page starts where a line does)
            None if first == 0 => return Ok(()),
            None => {
                client.read_page_before(&chat.id, first, if first > rest { first - rest } else { page }).await?;
                landed(network, chat, first).await;
                // (it sends the line on from there each time: fewer, longer looks)
                page *= 2;
            }
        }
    }
    Ok(())
}

/// What was passed over of chat's transcript, the newest first, a small piece at a time: what's asked for meanwhile (the
/// next chat clicked) comes after the piece on its way, not after a whole picture. (One that doesn't come is read as it's scrolled up to:
/// the chat's open without it.)
async fn fill_holes(network: &Network, client: &Client, chat: &HostItem, lifetime: &Weak<()>) {
    let mut last = None;
    while let Some((from, to)) = of(network, chat, Transcript::hole).filter(|hole| last != Some(*hole)) {
        last = Some((from, to));
        if lifetime.upgrade().is_none() || client.read_page_before(&chat.id, to, (to - from).min(TRANSCRIPT_FIRST)).await.is_err() {
            return;
        }
        landed(network, chat, to).await;
    }
}

/// Waits till a page read up to to is in what's held of chat: its answer's told to who asked and to the network's state
/// apart, and the state can be the later of the two. (Not for long: one that's another conversation's now never is.)
async fn landed(network: &Network, chat: &HostItem, to: u64) {
    let mut changes = network.changes();
    let there = || {
        network.read(|app| {
            let transcript = app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?;
            Some(transcript.chunks.values().any(|page| page.offset < to && to <= page.next))
        })
    };
    let _ = crate::rt::timeout(Duration::from_secs(5), async {
        while to > 0 && there() != Some(true) && changes.changed().await.is_ok() {}
    })
    .await;
}

fn of(network: &Network, chat: &HostItem, ask: fn(&Transcript) -> Option<(u64, u64)>) -> Option<(u64, u64)> {
    network.read(|app| ask(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?))
}

/// Whether what's held of chat has anything in it to show. (A lot of it has, and isn't read to see.)
fn shows(network: &Network, chat: &HostItem) -> bool {
    if of(network, chat, Transcript::held).is_some_and(|(first, end)| first == 0 || end - first > 4 * TRANSCRIPT_PAGE) {
        return true;
    }
    let mut history = ChatHistory::default();
    let page = network.read(|app| {
        Some(history.snapshot(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?))
    });
    page.is_some_and(|page| history.apply_snapshot(page)) && !history.blocks.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hosts::{FoundBy, Remote};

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
        let newest = FirstRead::Newest(Newest { from: size - TRANSCRIPT_NEWEST, rest: size - TRANSCRIPT_FIRST });
        for copy in [false, true] {
            assert_eq!(what_to_read(&far, &chat, copy, true), newest);
        }
        // (attached again under someone reading: all that came between)
        assert_eq!(what_to_read(&far, &chat, false, false), on(HELD));
        assert_eq!(what_to_read(&far, &chat, true, false), on(HELD - mirror::VERIFY));
    }

    #[test]
    fn a_page_asked_for_before_the_newest_came_is_let_go_of() {
        let row = b"{\"a\":1}\n".to_vec();
        let mut t = Transcript::default();
        t.seed_bytes(100, 108, row.clone());
        // (nothing new yet: what's held stays)
        t.seed_bytes(500, 508, Vec::new());
        assert_eq!(t.held(), Some((100, 108)));
        t.at_newest = Some(0);
        t.seed_bytes(900, 908, row.clone());
        // (scrolled up to in what was held then, or the next of all that came between)
        t.seed_bytes(92, 908, row.clone());
        t.seed_bytes(108, 908, row.clone());
        assert_eq!((t.held(), t.hole()), (Some((900, 908)), None));
        t.seed_bytes(892, 908, row.clone());
        assert_eq!(t.held(), Some((892, 908)));
        // (a line passed over)
        t.at_newest = Some(608);
        t.seed_bytes(600, 908, row);
        assert_eq!((t.held(), t.hole()), (Some((892, 908)), Some((608, 892))));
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
        assert_eq!((t.held(), t.hole()), (Some((84, 108)), None));
        // (one further back, what's between still to be read: not held as far as that)
        t.seed_bytes(0, 108, b"{\"a\":1}\n".to_vec());
        assert_eq!((t.held(), t.hole()), (Some((84, 108)), Some((8, 84))));
    }
}
