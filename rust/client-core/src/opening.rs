//! A chat opened: what's shown at once, and what's asked of its host (a window's, a well's, a call's, whichever head).
//! What this machine has of it is shown while its host is asked for what's newer, however much that is.

use std::{future::Future, sync::Weak, time::Duration};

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
    opened(client.attach_only(&chat.id, false), network, client, chat, lifetime, copied, anew).await
}

/// Opens Meta's conversation as a chat is, its tools answered here and what it asks too. (Nothing else shows it.)
pub async fn open_meta(
    network: &Network,
    client: &Client,
    chat: &HostItem,
    lifetime: &Weak<()>,
    copied: &tokio::sync::Mutex<bool>,
) -> Result<(), Error> {
    opened(client.attach_tools(&chat.id), network, client, chat, lifetime, copied, true).await.map_err(ChatOpenError::error)
}

async fn opened(
    attaching: impl Future<Output = Result<(), Error>>,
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
    let (attached, read) = tokio::join!(attaching, reading);
    ChatOpenError::check(attached, read)
}

/// Opens a subagent's transcript (agent: state::agent_transcript's) as a chat's is, one its host isn't asked to attach,
/// nor lists the size of. anew: its newest first, whatever's held of it; else read on from that. (Only of a host with
/// Info's agent_pages; what's passed over is fill_holes's.)
pub(crate) async fn open_agent(network: &Network, client: &Client, agent: &HostItem, lifetime: &Weak<()>, anew: bool) -> Result<(), Error> {
    if !anew && let Some((_, end)) = of(network, agent, Transcript::held) {
        let (to, _) = client.read_on_from(&agent.id, end).await?;
        landed(network, agent, to).await;
        return Ok(());
    }
    network.at_newest(agent, 0);
    let end = client.read_end(&agent.id, TRANSCRIPT_NEWEST).await?;
    let [from, next, size] = [&end.offset, &end.next, &end.size].map(|n| unsigned(n).unwrap_or(0));
    if next < size {
        // (it was written to meanwhile, or its last line's still being)
        client.read_on_from(&agent.id, next).await?;
    }
    if next > from {
        landed(network, agent, next).await;
    }
    fill(network, client, agent, lifetime, Newest::of(size).rest, unsigned(&end.line)).await
}

async fn read(network: &Network, client: &Client, chat: &HostItem, lifetime: &Weak<()>, copy: bool, anew: bool) -> Result<(), Error> {
    let mut at = match network.read(|app| what_to_read(app, chat, copy, anew)) {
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
    if at.from == 0 {
        // (a short chat; or its host, just started, is yet to list how long it is: all of a long one, read from its start,
        // could be a hundred MB. Its first lines say)
        let start = client.read_transcript(&chat.id, 0, TRANSCRIPT_NEWEST).await?;
        let (next, size) = (unsigned(&start.next).unwrap_or(0), unsigned(&start.size).unwrap_or(0));
        landed(network, chat, next).await;
        at = Newest::of(size);
        if next >= size {
            return Ok(());
        }
        if at.from <= next {
            let (to, _) = client.read_on_from(&chat.id, next).await?;
            landed(network, chat, to).await;
            return Ok(());
        }
    }
    let Newest { from, rest } = at;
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
pub(crate) async fn fill_holes(network: &Network, client: &Client, chat: &HostItem, lifetime: &Weak<()>) {
    let (mut last, mut piece) = (None, TRANSCRIPT_FIRST);
    while let Some((from, to)) = of(network, chat, Transcript::hole).filter(|hole| last != Some(*hole)) {
        last = Some((from, to));
        if lifetime.upgrade().is_none() {
            return;
        }
        match client.read_piece_before(&chat.id, to, (to - from).min(piece)).await {
            Ok(true) => {}
            // (its host sends the line's end with each piece of it: the rest at once)
            Ok(false) => piece = u64::MAX,
            Err(_) => return,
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
    let mut history = ChatHistory::of(&chat.id);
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

    /// A host just started lists its chats before it has looked at how long each is: a long one isn't read from its start.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_long_chat_of_a_size_not_listed_yet_is_read_at_its_end() {
        use baude_wire::types::Transcript as Asked;
        use futures_util::{SinkExt, StreamExt};
        use tokio_util::codec::{Framed, LinesCodec};
        const SIZE: i64 = 30_000_000;
        let dir = tempfile::tempdir().unwrap();
        let socket = dir.path().join("host.sock");
        let listener = tokio::net::UnixListener::bind(&socket).unwrap();
        let host = tokio::spawn(async move {
            let mut channel = Framed::new(listener.accept().await.unwrap().0, LinesCodec::new());
            // (relay, hello)
            channel.next().await.unwrap().unwrap();
            channel.send(r#"{"op":"relayed","req":0}"#).await.unwrap();
            channel.next().await.unwrap().unwrap();
            channel.send(r#"{"op":"hello","server":{"id":"studio"}}"#).await.unwrap();
            let mut read = Vec::new();
            while read.len() < 2 {
                let line = channel.next().await.unwrap().unwrap();
                let Ok(asked) = baude_wire::decode_line::<Asked>(line.as_bytes()) else { continue };
                let offset = asked.offset.unwrap().as_i64().unwrap();
                read.push((offset, asked.limit.unwrap().as_i64().unwrap()));
                let req = asked.req.flatten().unwrap().as_i64().unwrap();
                let answer = serde_json::json!({"op": "transcript", "session": "a", "req": req,
                    "offset": offset, "next": offset + 3, "size": SIZE, "data": "e30K"});
                channel.send(answer.to_string()).await.unwrap();
            }
            // (still there: nothing's failed meanwhile)
            (read, channel)
        });
        let to = crate::connection::Endpoint::Mesh { member: "studio".into(), socket: Some(socket) };
        let connection = crate::connection::Connection::connect(&to, &Default::default()).await.unwrap();
        let network = Network::in_browser(Default::default());
        let chat = HostItem { host: "studio".into(), id: "a".into() };
        let shown = std::sync::Arc::new(());
        let lifetime = std::sync::Arc::downgrade(&shown);
        let copied = Default::default();
        tokio::select! {
            read = host => {
                let page = TRANSCRIPT_NEWEST as i64;
                let (read, _channel) = read.unwrap();
                assert_eq!((read[0], read[1].0), ((0, page), SIZE - page));
            }
            opened = open(&network, &connection.client, &chat, &lifetime, &copied, true) => panic!("read otherwise: {opened:?}"),
        }
    }
}
