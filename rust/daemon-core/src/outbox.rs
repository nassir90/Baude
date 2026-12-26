//! What's waiting to be written to a connection. Its listings of the host's chats (Sessions, sent each second something
//! changes, whole each time) are kept apart: a head on a slow link had dozens of them waiting, each hundreds of chats
//! as parsed JSON (6 MB), hundreds of MB in all. One's written out once, the same bytes for every head that sees the
//! same chats, and only the newest waits: each says all there is, so one not sent yet is let go for the next. One that
//! says just what the last did isn't sent (6 in 10 did, 1.5 MB each, twice a second to every head). A head that asks for
//! it (subscribe's changes: a phone) is sent only what it hasn't been told, worked out as it's its turn to be written.

use std::{
    borrow::Cow,
    collections::HashMap,
    hash::{Hash, Hasher},
    sync::{Arc, Mutex, MutexGuard},
};

use baude_wire::{Outgoing, types as wire};
use serde_json::Value;
use tokio::sync::mpsc;

/// What a head's shown: this host, and those of its chats the head may see (newest first).
#[derive(Clone)]
pub(crate) struct Shown {
    pub info: Arc<wire::Info>,
    pub chats: Arc<Vec<wire::Session>>,
    pub archived: bool,
    /// The chats it may see by id, and each as it is for them (a member's head's); None: every one, as it's listed.
    pub visible: Option<HashMap<String, View>>,
}

/// What of a chat's listing is its reader's own: what they may do with it, and what they've seen of it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct View {
    pub can: wire::SessionCan,
    pub seen: Option<wire::TurnEnd>,
}

impl Shown {
    fn seen(&self) -> impl Iterator<Item = Cow<'_, wire::Session>> {
        self.chats.iter().filter(|s| self.archived || s.archived != Some(true)).filter_map(|s| {
            let Some(visible) = &self.visible else { return Some(Cow::Borrowed(s)) };
            let view = visible.get(&s.id)?;
            Some(Cow::Owned(wire::Session { can: Some(view.can), seen: Some(view.seen.clone()), ..s.clone() }))
        })
    }

    /// All of it.
    pub fn whole(&self) -> wire::Sessions {
        wire::Sessions {
            sessions: Some(self.seen().map(Cow::into_owned).collect()),
            server: Some(wire::Info::clone(&self.info)),
            ..Default::default()
        }
    }

    /// What of it one told was hasn't been: None if there's nothing.
    fn since(&self, was: &Self) -> Option<wire::Sessions> {
        let mut had: HashMap<String, Cow<wire::Session>> = was.seen().map(|s| (s.id.clone(), s)).collect();
        let changed: Vec<wire::Session> =
            self.seen().filter(|s| had.remove(&s.id).as_ref() != Some(s)).map(Cow::into_owned).collect();
        let gone: Vec<String> = had.into_keys().collect();
        let server = (self.info != was.info).then(|| wire::Info::clone(&self.info));
        (!changed.is_empty() || !gone.is_empty() || server.is_some()).then(|| wire::Sessions {
            changed: (!changed.is_empty()).then_some(changed),
            gone: (!gone.is_empty()).then_some(gone),
            server,
            ..Default::default()
        })
    }
}

/// How many chats a part of a listing has: about as much as goes on a mesh link at a time.
const PART: usize = 32;

/// A subscribe's answer, all its chats, as its parts: the first with its req and what the host is.
pub(crate) fn in_parts(whole: wire::Sessions) -> Vec<wire::Sessions> {
    let mut left = whole.sessions.unwrap_or_default();
    let mut first = Some((whole.req, whole.server));
    let mut parts = Vec::new();
    while first.is_some() || !left.is_empty() {
        let rest = left.split_off(PART.min(left.len()));
        let (req, server) = first.take().unwrap_or_default();
        parts.push(wire::Sessions { req, server, more: Some(!rest.is_empty()), changed: Some(left), ..Default::default() });
        left = rest;
    }
    parts
}

/// What's queued, in the order it's sent.
enum Queued {
    Message(Value),
    /// A subscribe's answer (or a part of it), its line made already: a big one, off the thread every connection's
    /// written on. With what it shows, to a head that takes changes: what's changed is since that.
    Whole(Arc<[u8]>, Option<Box<Shown>>),
    /// The listing numbered so, if no newer one has taken its place.
    Listing(u64),
}

/// A listing not sent yet: its line, or what a head that takes changes is to be shown.
enum Waiting {
    Line(Arc<[u8]>),
    Changes(Shown),
}

/// The newest listing not sent yet, and how many there have been.
#[derive(Default)]
struct Newest {
    count: u64,
    waiting: Option<Waiting>,
    /// The last listing queued (its hash and length), while nothing since has said otherwise of the chats or the host.
    said: Option<(u64, usize)>,
}

/// Where a connection's messages are sent from (any number of these).
#[derive(Clone)]
pub(crate) struct Sender {
    tx: mpsc::UnboundedSender<Queued>,
    newest: Arc<Mutex<Newest>>,
}

/// Where the answer to a connection's request is sent once it's made, the host's lock not needed for it. It keeps no
/// connection open: one the host has let go of ends, however long what's still being made for it takes.
#[derive(Clone)]
pub(crate) struct Answerer {
    tx: mpsc::WeakUnboundedSender<Queued>,
    newest: Arc<Mutex<Newest>>,
}

impl Answerer {
    pub fn send(&self, answer: impl Into<Outgoing>) -> Result<(), Gone> {
        self.queue(answer.into().to_json())
    }

    /// Is its connection there still?
    pub fn open(&self) -> bool {
        self.tx.upgrade().is_some_and(|tx| !tx.is_closed())
    }

    /// The same as send for one whose JSON's made already.
    pub fn queue(&self, answer: Value) -> Result<(), Gone> {
        let tx = self.tx.upgrade().filter(|tx| !tx.is_closed()).ok_or(Gone)?;
        Sender { tx, newest: self.newest.clone() }.send(answer)
    }
}

/// Where they're taken from, to be written.
pub(crate) struct Outbox {
    rx: mpsc::UnboundedReceiver<Queued>,
    newest: Arc<Mutex<Newest>>,
    /// What a head that takes changes was last told.
    told: Option<Shown>,
}

/// The connection's gone: nothing's written to it any more.
#[derive(Debug)]
pub(crate) struct Gone;

/// A message to write: any JSON the host says, or a listing (or a subscribe's answer) as its line's bytes.
#[derive(Debug, PartialEq)]
pub(crate) enum Line {
    Message(Value),
    Listing(Arc<[u8]>),
}

pub(crate) fn channel() -> (Sender, Outbox) {
    let (tx, rx) = mpsc::unbounded_channel();
    let newest = Arc::<Mutex<Newest>>::default();
    (Sender { tx, newest: newest.clone() }, Outbox { rx, newest, told: None })
}

impl Sender {
    pub fn answerer(&self) -> Answerer {
        Answerer { tx: self.tx.downgrade(), newest: self.newest.clone() }
    }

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
        self.queue(newest, Waiting::Line(line))
    }

    /// A subscribe's answer, or a part of it, as its line; shown: what it says all there is of, to a head that takes
    /// changes.
    pub fn send_whole(&self, answer: Arc<[u8]>, shown: Option<Shown>) -> Result<(), Gone> {
        // (the head no longer has just what the last listing said)
        self.newest.lock().unwrap_or_else(|e| e.into_inner()).said = None;
        self.tx.send(Queued::Whole(answer, shown.map(Box::new))).map_err(|_| Gone)
    }

    /// What such a head's to be shown now: what of it it hasn't been told is sent, after all that's queued.
    pub fn send_changes(&self, shown: Shown) -> Result<(), Gone> {
        self.queue(self.newest.lock().unwrap_or_else(|e| e.into_inner()), Waiting::Changes(shown))
    }

    /// (queued under the lock, so two sent at once are queued as they're numbered)
    fn queue(&self, mut newest: MutexGuard<Newest>, waiting: Waiting) -> Result<(), Gone> {
        newest.count += 1;
        newest.waiting = Some(waiting);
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
    /// What a queued one is to write: None for a listing a newer one's taken the place of, or one that says nothing new.
    fn line(&mut self, queued: Queued) -> Option<Line> {
        match queued {
            Queued::Message(message) => Some(Line::Message(message)),
            Queued::Whole(answer, shown) => {
                if let Some(shown) = shown {
                    self.told = Some(*shown);
                }
                Some(Line::Listing(answer))
            }
            Queued::Listing(n) => {
                let waiting = {
                    let mut newest = self.newest.lock().unwrap_or_else(|e| e.into_inner());
                    if newest.count != n {
                        return None;
                    }
                    newest.waiting.take()?
                };
                match waiting {
                    Waiting::Line(line) => Some(Line::Listing(line)),
                    Waiting::Changes(shown) => {
                        // (its subscribe not answered yet: the answer, to come, says all there is)
                        let said = shown.since(self.told.as_ref()?)?;
                        self.told = Some(shown);
                        Some(Line::Message(Outgoing::from(said).to_json()))
                    }
                }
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

    #[tokio::test]
    async fn an_answer_still_being_made_keeps_no_connection_open() {
        let (tx, mut outbox) = channel();
        let answerer = tx.answerer();
        assert!(answerer.send(wire::Quitting::default()).is_ok());
        assert!(matches!(outbox.recv().await, Some(Line::Message(said)) if said["op"] == "quitting"));
        // (the host lets go of the connection: it ends, and what's made for it later goes nowhere)
        drop(tx);
        let end = tokio::time::timeout(std::time::Duration::from_secs(5), outbox.recv()).await;
        assert_eq!(end.expect("ended"), None);
        assert!(answerer.send(wire::Quitting::default()).is_err());
        // (one its app closed: gone though the host hasn't let go of it yet)
        let (tx, outbox) = channel();
        drop(outbox);
        assert!(tx.answerer().send(wire::Quitting::default()).is_err());
    }

    fn listing(text: &str) -> Arc<[u8]> {
        text.as_bytes().into()
    }

    #[test]
    fn a_whole_listing_in_parts_says_it_all_once_and_which_is_the_last() {
        let whole = |n: usize| -> wire::Sessions {
            let chats: Vec<_> = (0..n).map(|i| json!({"id": i.to_string()})).collect();
            serde_json::from_value(json!({"op": "sessions", "req": 7, "server": {"id": "h"}, "sessions": chats})).unwrap()
        };
        for n in [0, 1, PART, PART + 1, 3 * PART] {
            let parts = in_parts(whole(n));
            let ids: Vec<_> = parts.iter().flat_map(|p| p.changed.iter().flatten()).map(|s| s.id.clone()).collect();
            assert_eq!(ids, (0..n).map(|i| i.to_string()).collect::<Vec<_>>());
            let (last, others) = parts.split_last().unwrap();
            assert!(last.more == Some(false) && others.iter().all(|p| p.more == Some(true)));
            let firsts: Vec<_> = parts.iter().map(|p| p.req.is_some() && p.server.is_some()).collect();
            assert!(firsts[0] && !firsts[1..].contains(&true));
        }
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
        tx.send_whole(listing("all"), None).unwrap();
        tx.send_listing(listing("a")).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("all"))));
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("a"))));
        // (changed and changed back before it's read: the last said is what's sent)
        tx.send_listing(listing("b")).unwrap();
        tx.send_listing(listing("a")).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("a"))));
        assert_eq!(outbox.try_recv(), None);
    }

    fn shown(name: &str, chats: &[(&str, &str)]) -> Shown {
        let chat = |(id, title): &(&str, &str)| serde_json::from_value(json!({"id": id, "title": title})).unwrap();
        Shown {
            info: Arc::new(wire::Info { id: "h".into(), name: Some(name.into()), ..Default::default() }),
            chats: Arc::new(chats.iter().map(chat).collect()),
            archived: true,
            visible: None,
        }
    }

    fn said(outbox: &mut Outbox) -> Option<Value> {
        outbox.try_recv().map(|line| match line {
            Line::Message(message) => baude_wire::unnull::unnulled(message),
            Line::Listing(_) => panic!("a whole listing"),
        })
    }

    #[test]
    fn a_head_that_takes_changes_is_told_only_whats_changed() {
        let (tx, mut outbox) = channel();
        // (one published before its subscribe's answered: the answer says it all)
        tx.send_changes(shown("shop", &[("a", "One")])).unwrap();
        assert_eq!(said(&mut outbox), None);
        let whole = shown("shop", &[("a", "One"), ("b", "Two")]);
        tx.send_whole(listing("all"), Some(whole)).unwrap();
        // (its next part, with nothing of its own to be told against)
        tx.send_whole(listing("more"), None).unwrap();
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("all"))));
        assert_eq!(outbox.try_recv(), Some(Line::Listing(listing("more"))));
        tx.send_changes(shown("shop", &[("a", "One"), ("b", "Two")])).unwrap();
        assert_eq!(said(&mut outbox), None);
        // (two before it's read: what's changed since it was last told, once)
        tx.send_changes(shown("shop", &[("c", "New"), ("a", "One"), ("b", "Two")])).unwrap();
        tx.send_changes(shown("shop", &[("c", "Newer"), ("a", "One")])).unwrap();
        let told = said(&mut outbox).unwrap();
        assert_eq!((told["changed"].as_array().unwrap().len(), &told["changed"][0]["title"]), (1, &json!("Newer")));
        assert_eq!(told["gone"], json!(["b"]));
        assert!(told.get("sessions").is_none() && told.get("server").is_none());
        assert_eq!(said(&mut outbox), None);
        tx.send_changes(shown("barn", &[("c", "Newer"), ("a", "One")])).unwrap();
        let told = said(&mut outbox).unwrap();
        assert_eq!(told["server"]["name"], "barn");
        assert!(told.get("changed").is_none() && told.get("gone").is_none());
        // (one it may no longer see is gone to it, and what it may do with another is told)
        let may = |can| {
            let view = View { can, seen: None };
            Shown { visible: Some([("a".to_owned(), view)].into()), ..shown("barn", &[("c", "Newer"), ("a", "One")]) }
        };
        tx.send_changes(may(wire::SessionCan::Read)).unwrap();
        let told = said(&mut outbox).unwrap();
        assert_eq!((&told["gone"], &told["changed"][0]["can"]), (&json!(["c"]), &json!("read")));
        tx.send_changes(may(wire::SessionCan::Read)).unwrap();
        assert_eq!(said(&mut outbox), None);
        tx.send_changes(may(wire::SessionCan::Ask)).unwrap();
        assert_eq!(said(&mut outbox).unwrap()["changed"][0]["can"], "ask");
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
