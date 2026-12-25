//! The tunnels over this host's links to other members, and where what comes on each goes: to its end here, or on to
//! another member. Their state is their own, under a lock held only for a moment: what's carried between members never
//! waits for the host's (BaudeInternal#618). A link's added and let go of by the mesh, under the host's lock.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex, MutexGuard},
};

use baude_wire::types as wire;
use serde::Serialize;
use serde_json::Value;
use tokio::sync::{Notify, mpsc};

use crate::meshlink::{Goes, LinkOut, PASSED_MAX};

/// How a message goes among its tunnel's: a host's listing of its chats, sent as they change, in place of one before it
/// (each says all there is), and a part of one after what's been asked for. (Not a subscribe's answer, which has its
/// req, nor the host's Info alone. Nor the first part: a change passing it would come before there's a list, and the
/// host's Info in it take the place of a newer one.)
pub(crate) fn goes(msg: &Msg) -> Goes {
    if msg.get("op").is_none_or(|op| op != "sessions") || !msg.get("req").is_none_or(Value::is_null) {
        return Goes::Next;
    }
    match (msg.get("sessions"), msg.get("more")) {
        (_, Some(Value::Bool(_))) if !msg.contains_key("server") => Goes::Later,
        (Some(Value::Array(_)), _) => Goes::Listing,
        _ => Goes::Next,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Tunnel {
    outgoing: bool,
    serial: u64,
}

impl Tunnel {
    /// None that's ever opened (they're numbered from 1).
    pub(crate) const NOWHERE: Tunnel = Tunnel { outgoing: true, serial: 0 };

    /// t and r as a frame of this tunnel carries them: t for one opened from the other end, r for one from here.
    pub(crate) fn ends(self) -> (Option<baude_wire::Integer>, Option<baude_wire::Integer>) {
        let serial = Some(baude_wire::Integer::from(self.serial as i64));
        if self.outgoing { (serial, None) } else { (None, serial) }
    }

    /// Its queue's, among its link's (LinkOut).
    pub(crate) fn queue(self) -> u64 {
        self.serial * 2 + u64::from(self.outgoing)
    }

    pub(crate) fn of(t: Option<&baude_wire::Integer>, r: Option<&baude_wire::Integer>) -> Option<Self> {
        let serial = |n: &baude_wire::Integer| n.as_i64().and_then(|n| u64::try_from(n).ok());
        match (t.and_then(serial), r.and_then(serial)) {
            (Some(serial), _) => Some(Self { outgoing: false, serial }),
            (None, Some(serial)) => Some(Self { outgoing: true, serial }),
            _ => None,
        }
    }
}

/// A frame on a link between members: the mesh's records, a ping, or a tunnel's open, opened, data or close.
#[derive(Clone, Debug, Serialize)]
#[serde(untagged)]
pub(crate) enum Frame {
    Mesh(wire::MeshFrame),
    Open(wire::Open),
    Opened(wire::Opened),
    Data(wire::Data),
    Close(wire::Close),
}

impl Frame {
    /// The frame as one of tunnel's: its t or r set.
    pub(crate) fn of(self, tunnel: Tunnel) -> Frame {
        let (t, r) = tunnel.ends();
        match self {
            Frame::Open(f) => Frame::Open(wire::Open { t, ..f }),
            Frame::Opened(f) => Frame::Opened(wire::Opened { t, r, ..f }),
            Frame::Data(f) => Frame::Data(wire::Data { t, r, ..f }),
            Frame::Close(f) => Frame::Close(wire::Close { t, r, ..f }),
            other => other,
        }
    }

    /// Its line, as it's written. (fields given as null that the schema doesn't let be null left out)
    pub(crate) fn line(&self) -> String {
        baude_wire::unnull::unnulled(serde_json::to_value(self).unwrap_or_default()).to_string()
    }

    pub(crate) fn opened() -> Frame {
        Frame::Opened(wire::Opened::default())
    }

    pub(crate) fn data(msg: Msg) -> Frame {
        Frame::Data(wire::Data { msg: Some(msg), ..Default::default() })
    }

    pub(crate) fn close(error: Option<String>) -> Frame {
        Frame::Close(wire::Close { error, ..Default::default() })
    }
}

/// A message a tunnel carries: one of the wire's (any of them: passed on to the host at its other end unread).
pub(crate) type Msg = BTreeMap<String, Value>;

/// What a tunnel's end here is told: it's opened, a message, it's closed (why).
#[derive(Debug)]
pub(crate) enum Told {
    Opened,
    Data(Msg),
    Close(Option<String>),
}

/// Where what comes on a tunnel goes: to its end here (what's told of it, the member at the other end), or on, over
/// another link's tunnel.
pub(crate) enum End {
    Here(mpsc::UnboundedSender<Told>, String),
    Passed(u64, Tunnel),
}

/// A link's tunnels, and what's sent over it.
struct Carrier {
    out: Arc<LinkOut>,
    /// The last tunnel opened from here.
    seq: u64,
    tunnels: BTreeMap<Tunnel, End>,
}

#[derive(Default)]
struct Carriers(BTreeMap<u64, Carrier>);

#[derive(Default)]
pub(crate) struct Tunnels {
    /// By their links' tokens (Mesh.links).
    carriers: Mutex<Carriers>,
    /// Told as links and records change: a way to a member may be there now.
    pub moved: Notify,
}

impl Tunnels {
    fn held(&self) -> MutexGuard<'_, Carriers> {
        self.carriers.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// A link made: tunnels go over it from here on.
    pub(crate) fn link(&self, link: u64, out: Arc<LinkOut>) {
        self.held().0.insert(link, Carrier { out, seq: 0, tunnels: BTreeMap::new() });
    }

    /// A link gone: each of its tunnels ended, with why.
    pub(crate) fn unlink(&self, link: u64, why: &str) {
        let mut held = self.held();
        let ends = held.0.remove(&link).map(|carrier| carrier.tunnels).unwrap_or_default();
        for end in ends.into_values() {
            held.end(end, Some(why));
        }
    }

    pub(crate) fn out(&self, link: u64) -> Option<Arc<LinkOut>> {
        self.held().0.get(&link).map(|carrier| carrier.out.clone())
    }

    /// A tunnel opened from here over link, numbered.
    pub(crate) fn open(&self, link: u64, end: End) -> Option<Tunnel> {
        let mut held = self.held();
        let carrier = held.0.get_mut(&link)?;
        carrier.seq += 1;
        let tunnel = Tunnel { outgoing: true, serial: carrier.seq };
        carrier.tunnels.insert(tunnel, end);
        Some(tunnel)
    }

    /// A tunnel opened from link's other end.
    pub(crate) fn opened(&self, link: u64, tunnel: Tunnel, end: End) {
        if let Some(carrier) = self.held().0.get_mut(&link) {
            carrier.tunnels.insert(tunnel, end);
        }
    }

    pub(crate) fn say(&self, link: u64, tunnel: Tunnel, frame: Frame) {
        // (its line made with nothing held: one can be megabytes)
        if let Some(out) = self.out(link) {
            say(&out, tunnel, frame);
        }
    }

    /// What came over link for one of its tunnels, taken where it goes.
    pub(crate) fn carry(&self, link: u64, tunnel: Tunnel, told: Told) {
        let mut held = self.held();
        if let Told::Close(error) = &told {
            held.close(link, tunnel, error.as_deref());
            return;
        }
        let (other, id) = match held.0.get(&link).and_then(|carrier| carrier.tunnels.get(&tunnel)) {
            Some(End::Here(tx, _)) => {
                let _ = tx.send(told);
                return;
            }
            Some(End::Passed(other, id)) => (*other, *id),
            None => {
                // (one there's nothing of here any more: its other end told, not left waiting on it)
                held.say(link, tunnel, Frame::close(Some("the tunnel was closed".into())));
                return;
            }
        };
        let Told::Data(msg) = told else {
            held.say(other, id, Frame::opened());
            return;
        };
        let Some(out) = held.0.get(&other).map(|carrier| carrier.out.clone()) else {
            return;
        };
        // (written out with nothing held: a listing of megabytes takes a while)
        drop(held);
        let goes = goes(&msg);
        if out.push(id.queue(), Frame::data(msg).of(id).line(), goes) > PASSED_MAX {
            let why = "its connection couldn't keep up";
            out.forget(id.queue());
            self.close(link, tunnel, why);
        }
    }

    /// A tunnel closed from here, both its ends told why.
    fn close(&self, link: u64, tunnel: Tunnel, why: &str) {
        let mut held = self.held();
        // (said last: closing it here drops what it has waiting, its own close too were it said first)
        held.close(link, tunnel, Some(why));
        held.say(link, tunnel, Frame::close(Some(why.into())));
    }

    /// Every tunnel whose end here is one of members' closed.
    pub(crate) fn close_with(&self, members: &std::collections::BTreeSet<String>, why: &str) {
        let with: Vec<(u64, Tunnel)> = self
            .held()
            .0
            .iter()
            .flat_map(|(&link, carrier)| carrier.tunnels.iter().map(move |(&tunnel, end)| (link, tunnel, end)))
            .filter(|(_, _, end)| matches!(end, End::Here(_, member) if members.contains(member)))
            .map(|(link, tunnel, _)| (link, tunnel))
            .collect();
        for (link, tunnel) in with {
            self.close(link, tunnel, why);
        }
    }

    /// A tunnel its end here is done with.
    pub(crate) fn done(&self, link: u64, tunnel: Tunnel) {
        let mut held = self.held();
        if held.0.get_mut(&link).and_then(|carrier| carrier.tunnels.remove(&tunnel)).is_some() {
            held.say(link, tunnel, Frame::close(None));
        }
    }
}

impl Carriers {
    fn say(&self, link: u64, tunnel: Tunnel, frame: Frame) {
        if let Some(carrier) = self.0.get(&link) {
            say(&carrier.out, tunnel, frame);
        }
    }

    /// The other end closed it: this one's told.
    fn close(&mut self, link: u64, tunnel: Tunnel, error: Option<&str>) {
        let end = self.0.get_mut(&link).and_then(|carrier| {
            carrier.out.forget(tunnel.queue());
            carrier.tunnels.remove(&tunnel)
        });
        if let Some(end) = end {
            self.end(end, error);
        }
    }

    fn end(&mut self, end: End, error: Option<&str>) {
        let error = error.map(str::to_owned);
        match end {
            End::Here(tx, _) => {
                let _ = tx.send(Told::Close(error));
            }
            End::Passed(link, tunnel) => {
                self.say(link, tunnel, Frame::close(error));
                if let Some(carrier) = self.0.get_mut(&link) {
                    carrier.tunnels.remove(&tunnel);
                }
            }
        }
    }
}

fn say(out: &LinkOut, tunnel: Tunnel, frame: Frame) {
    let frame = frame.of(tunnel);
    let line = frame.line();
    match frame {
        // (after what the tunnel has waiting: its last words)
        Frame::Close(_) => {
            out.push(tunnel.queue(), line, Goes::Last);
        }
        Frame::Data(_) => {
            out.push(tunnel.queue(), line, Goes::Next);
        }
        _ => out.first(line),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_listings_first_part_keeps_its_place_and_the_others_can_wait() {
        let goes = |msg: Value| goes(&serde_json::from_value(msg).unwrap());
        assert_eq!(goes(serde_json::json!({"op": "sessions", "more": true, "changed": [], "server": {"id": "h"}})), Goes::Next);
        assert_eq!(goes(serde_json::json!({"op": "sessions", "more": false, "changed": []})), Goes::Later);
        assert_eq!(goes(serde_json::json!({"op": "sessions", "changed": []})), Goes::Next);
        assert_eq!(goes(serde_json::json!({"op": "sessions", "sessions": []})), Goes::Listing);
        assert_eq!(goes(serde_json::json!({"op": "sessions", "req": 1, "sessions": []})), Goes::Next);
    }

    #[test]
    fn whats_carried_goes_on_or_to_its_end_here_and_a_link_gone_ends_its_tunnels() {
        let tunnels = Tunnels::default();
        for link in [1, 2] {
            tunnels.link(link, LinkOut::new(false));
        }
        let msg = || Told::Data(Msg::from([("op".into(), "ping".into())]));
        // (one passed on, from link 1 to link 2)
        let from = Tunnel { outgoing: false, serial: 1 };
        let on = tunnels.open(2, End::Passed(1, from)).unwrap();
        tunnels.opened(1, from, End::Passed(2, on));
        // (and one whose end's here)
        let (tx, mut rx) = mpsc::unbounded_channel();
        let here = tunnels.open(2, End::Here(tx, "member".into())).unwrap();
        assert_ne!(on, here);
        tunnels.carry(1, from, msg());
        assert!(rx.try_recv().is_err(), "another tunnel's");
        tunnels.carry(2, here, msg());
        assert!(matches!(rx.try_recv(), Ok(Told::Data(_))));
        tunnels.unlink(2, "it dropped");
        assert!(matches!(rx.try_recv(), Ok(Told::Close(Some(why))) if why == "it dropped"));
        let held = tunnels.held();
        assert!(held.0[&1].tunnels.is_empty() && !held.0.contains_key(&2));
    }

    #[tokio::test]
    async fn a_tunnel_closed_from_here_tells_the_other_end_why() {
        use tokio::io::AsyncBufReadExt;
        let tunnels = Tunnels::default();
        let out = LinkOut::new(false);
        tunnels.link(1, out.clone());
        let (tx, mut rx) = mpsc::unbounded_channel();
        tunnels.opened(1, Tunnel { outgoing: false, serial: 7 }, End::Here(tx, "member".into()));
        tunnels.close_with(&["member".to_owned()].into(), "deactivated on Attic");
        assert!(matches!(rx.try_recv(), Ok(Told::Close(Some(_)))));
        let (mut from, to) = tokio::io::duplex(4096);
        let mut lines = tokio::io::BufReader::new(to).lines();
        let line = tokio::select! {
            line = lines.next_line() => line.unwrap().unwrap(),
            () = out.write(&mut from) => panic!("the link ended"),
            () = tokio::time::sleep(std::time::Duration::from_secs(5)) => panic!("nothing said"),
        };
        let said: Value = serde_json::from_str(&line).unwrap();
        assert_eq!((&said["op"], &said["error"]), (&"close".into(), &"deactivated on Attic".into()), "{said}");
    }
}
