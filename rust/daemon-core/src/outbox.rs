//! What's waiting to be written to a connection. Its listings of the host's chats (Sessions, sent each second something
//! changes, whole each time) are kept apart: a head on a slow link had dozens of them waiting, each hundreds of chats
//! as parsed JSON (6 MB), hundreds of MB in all. One's written out once, the same bytes for every head that sees the
//! same chats, and only the newest waits: each says all there is, so one not sent yet is let go for the next. One that
//! says just what the last did isn't sent (6 in 10 did, 1.5 MB each, twice a second to every head).

use std::{
    hash::{Hash, Hasher},
    sync::{Arc, Mutex},
};

use serde_json::Value;
use tokio::sync::mpsc;

/// What's queued, in the order it's sent.
enum Queued {
    Message(Value),
    /// The listing numbered so, if no newer one has taken its place.
    Listing(u64),
}

/// The newest listing not sent yet, and how many there have been.
#[derive(Default)]
struct Newest {
    count: u64,
    line: Option<Arc<[u8]>>,
    /// The last listing queued (its hash and length), while nothing since has said otherwise of the chats or the host.
    said: Option<(u64, usize)>,
}

/// Where a connection's messages are sent from (any number of these).
#[derive(Clone)]
pub(crate) struct Sender {
    tx: mpsc::UnboundedSender<Queued>,
    newest: Arc<Mutex<Newest>>,
}

/// Where they're taken from, to be written.
pub(crate) struct Outbox {
    rx: mpsc::UnboundedReceiver<Queued>,
    newest: Arc<Mutex<Newest>>,
}

/// The connection's gone: nothing's written to it any more.
#[derive(Debug)]
pub(crate) struct Gone;

/// A message to write: any JSON the host says, or a listing as its line's bytes.
#[derive(Debug, PartialEq)]
pub(crate) enum Line {
    Message(Value),
    Listing(Arc<[u8]>),
}

pub(crate) fn channel() -> (Sender, Outbox) {
    let (tx, rx) = mpsc::unbounded_channel();
    let newest = Arc::<Mutex<Newest>>::default();
    (Sender { tx, newest: newest.clone() }, Outbox { rx, newest })
}

impl Sender {
    pub fn send(&self, message: Value) -> Result<(), Gone> {
        // (a subscribe's answer, or the host's Info alone: the head no longer has just what the last listing said)
        if message["op"] == "sessions" {
            self.newest.lock().unwrap_or_else(|e| e.into_inner()).said = None;
        }
        self.tx.send(Queued::Message(message)).map_err(|_| Gone)
    }

    /// A listing sent after all that's queued, in place of any not sent yet; not one the same as the last.
    pub fn send_listing(&self, line: Arc<[u8]>) -> Result<(), Gone> {
        let mut hasher = std::hash::DefaultHasher::new();
        line.hash(&mut hasher);
        let said = Some((hasher.finish(), line.len()));
        let mut newest = self.newest.lock().unwrap_or_else(|e| e.into_inner());
        if newest.said == said {
            return if self.tx.is_closed() { Err(Gone) } else { Ok(()) };
        }
        newest.said = said;
        newest.count += 1;
        newest.line = Some(line);
        // (queued under the lock, so two sent at once are queued as they're numbered)
        self.tx.send(Queued::Listing(newest.count)).map_err(|_| Gone)
    }

    pub fn is_closed(&self) -> bool {
        self.tx.is_closed()
    }

    pub async fn closed(&self) {
        self.tx.closed().await;
    }

    pub fn same_channel(&self, other: &Self) -> bool {
        self.tx.same_channel(&other.tx)
    }
}

impl Outbox {
    /// What a queued one is to write: None for a listing a newer one's taken the place of.
    fn line(&self, queued: Queued) -> Option<Line> {
        match queued {
            Queued::Message(message) => Some(Line::Message(message)),
            Queued::Listing(n) => {
                let mut newest = self.newest.lock().unwrap_or_else(|e| e.into_inner());
                if newest.count != n {
                    return None;
                }
                newest.line.take().map(Line::Listing)
            }
        }
    }

    /// The next to write; None once every Sender's gone. (Nothing's lost if it's let go of while it waits.)
    pub async fn recv(&mut self) -> Option<Line> {
        loop {
            let queued = self.rx.recv().await?;
            if let Some(line) = self.line(queued) {
                return Some(line);
            }
        }
    }

    /// The next to write, if there's one already.
    pub fn try_recv(&mut self) -> Option<Line> {
        loop {
            let queued = self.rx.try_recv().ok()?;
            if let Some(line) = self.line(queued) {
                return Some(line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn listing(text: &str) -> Arc<[u8]> {
        text.as_bytes().into()
    }

    #[test]
    fn only_the_newest_listing_waits_and_the_rest_keep_their_order() {
        let (tx, mut outbox) = channel();
        let old = listing("old");
        tx.send_listing(old.clone()).unwrap();
        tx.send(json!(1)).unwrap();
        tx.clone().send_listing(listing("new")).unwrap();
        // (the old one's let go at once, not once it's its turn)
        assert_eq!(Arc::strong_count(&old), 1);
        tx.send(json!(2)).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Message(json!(1))));
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("new"))));
        assert_eq!(outbox.try_recv(), Some(Line::Message(json!(2))));
        assert_eq!(outbox.try_recv(), None);
        // (one after it's been sent is sent too)
        tx.send_listing(listing("newer")).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("newer"))));
    }

    #[test]
    fn a_listing_the_same_as_the_last_isnt_sent_unless_something_else_was_said_since() {
        let (tx, mut outbox) = channel();
        tx.send_listing(listing("a")).unwrap();
        assert!(outbox.try_recv().is_some());
        tx.send_listing(listing("a")).unwrap();
        assert_eq!(outbox.try_recv(), None);
        // (other messages say nothing of the listing)
        tx.send(json!({"op": "ping"})).unwrap();
        tx.send_listing(listing("a")).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Message(json!({"op": "ping"}))));
        assert_eq!(outbox.try_recv(), None);
        // (a subscribe's answer or a changed Info came between: it's sent again)
        tx.send(json!({"op": "sessions"})).unwrap();
        tx.send_listing(listing("a")).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Message(json!({"op": "sessions"}))));
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("a"))));
        // (changed and changed back before it's read: the last said is what's sent)
        tx.send_listing(listing("b")).unwrap();
        tx.send_listing(listing("a")).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("a"))));
        assert_eq!(outbox.try_recv(), None);
    }

    /// (by hand: BAUDE_LISTING, a Sessions line of a real host's, sent 25 times as it changes to 3 heads reading none:
    /// what waits as it did before, a parsed copy each, and now)
    #[test]
    #[ignore]
    fn what_a_slow_heads_listings_take() {
        let Ok(path) = std::env::var("BAUDE_LISTING") else { return };
        let mut said: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let footprint = || crate::machine::own_memory().iter().find(|(n, _)| *n == "footprint").unwrap().1 as f64 / 1048576.0;
        let heads: Vec<_> = (0..3).map(|_| channel()).collect();
        let start = footprint();
        for n in 0..25 {
            said["sessions"][0]["updated"] = json!(n);
            let line: Arc<[u8]> = said.to_string().into_bytes().into();
            heads.iter().for_each(|(tx, _)| tx.send_listing(line.clone()).unwrap());
        }
        let now = footprint() - start;
        let start = footprint();
        for n in 0..25 {
            said["sessions"][0]["updated"] = json!(n);
            heads.iter().for_each(|(tx, _)| tx.send(said.clone()).unwrap());
        }
        eprintln!("25 listings for 3 heads: {:.1} MB before, {now:.1} MB now", footprint() - start);
    }

    #[tokio::test]
    async fn whats_queued_is_written_before_the_end() {
        let (tx, mut outbox) = channel();
        tx.send_listing(listing("a")).unwrap();
        tx.send_listing(listing("b")).unwrap();
        drop(tx);
        assert_eq!(outbox.recv().await, Some(Line::Listing(listing("b"))));
        assert_eq!(outbox.recv().await, None);
        let (tx, outbox) = channel();
        drop(outbox);
        assert!(tx.is_closed() && tx.send(json!(1)).is_err() && tx.send_listing(listing("a")).is_err());
    }
}
