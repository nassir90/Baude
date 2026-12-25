//! A link between two members, as bytes go over it: what waits to be sent (LinkOut), written a piece at a time while
//! what comes is read, and when its other end's taken for gone.
//!
//! - Reading never waits for writing. Both ends write to each other at once, and an end that reads only between its
//!   writes stops the other's: two long lines crossing held each other up till both gave up on the link.
//! - An end's there for as long as its bytes come, whole lines or not, and a write's alive for as long as its bytes go.
//! - Each tunnel has a queue of its own and they take turns, a piece (PIECE) each; pings, records and tunnels' opens go
//!   before them all. A long line goes in parts, to a member that takes them: a chat listing of megabytes on one
//!   tunnel doesn't hold up a request on another, or the pings.
//! - What comes from here waits while its tunnel's queue is full (LinkOut::room); a tunnel passed on for another member,
//!   whose sender can't be told to wait, is let go of past PASSED_MAX.
//! - Of a tunnel's listings of a host's chats (each says all there is) only the newest waits, as a connection's own do
//!   (outbox.rs): on a slow link dozens of megabytes each piled up.

use std::{
    collections::{BTreeMap, VecDeque},
    io,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use baude_wire::{LineReader, constants, types as wire};
use serde_json::Value;
use tokio::{
    io::{AsyncBufRead, AsyncWrite, AsyncWriteExt},
    sync::Notify,
    time::timeout,
};

use crate::{server::PING, state::encode};

pub(crate) const SILENT: Duration = Duration::from_secs(constants::SILENT_S as u64);
/// The most of one tunnel's sent before the next one's turn.
const PIECE: usize = 32 * 1024;
/// What a tunnel opened here has waiting before what fills it waits too.
const FULL: usize = 1024 * 1024;
/// What a tunnel passed on from another link may have waiting before it's let go of.
pub(crate) const PASSED_MAX: usize = 64 * 1024 * 1024;
/// The most kept of frames come in part (a link sending more isn't one of ours).
const PARTS_MAX: usize = 512 * 1024 * 1024;

/// The next object off input, for as long as bytes keep coming: None once it's closed, or nothing at all has come for
/// quiet. (Not a wait for a whole line: one of a few megabytes takes longer than that over a slow link.)
/// (a line as another program sent it, any JSON: read by its op)
pub(crate) async fn read_within<R: AsyncBufRead + Unpin>(
    input: &mut LineReader<R>,
    quiet: Duration,
) -> io::Result<Option<Value>> {
    loop {
        let was = input.progress();
        match timeout(quiet, input.read()).await {
            Ok(got) => return got,
            Err(_) if input.progress() == was => return Ok(None),
            Err(_) => {}
        }
    }
}

/// bytes written whole, for as long as some of them go within SILENT. Were they?
pub(crate) async fn write_moving<W: AsyncWrite + Unpin>(output: &mut W, mut bytes: &[u8]) -> bool {
    while !bytes.is_empty() {
        match timeout(SILENT, output.write(bytes)).await {
            Ok(Ok(count)) if count > 0 => bytes = &bytes[count..],
            _ => return false,
        }
    }
    matches!(timeout(SILENT, output.flush()).await, Ok(Ok(())))
}

/// How a frame goes among those its tunnel has waiting.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Goes {
    /// After those before it, but ahead of what can wait.
    Next,
    /// So, in place of a listing of all the chats not begun yet.
    Listing,
    /// What can wait: a part of the listing (Sessions' more).
    Later,
    /// After everything: the tunnel's close.
    Last,
}

/// A frame's line on its way: its bytes, how many have gone, and its number if it's going in parts.
struct Going {
    line: String,
    sent: usize,
    part: Option<i64>,
    goes: Goes,
}

#[derive(Default)]
struct Queues {
    /// Sent before any tunnel's: records, tunnels' opens and their answers.
    first: VecDeque<String>,
    /// What each tunnel has waiting, in order.
    tunnels: BTreeMap<u64, VecDeque<Going>>,
    sizes: BTreeMap<u64, usize>,
    /// Whose turn it is: the tunnels with something waiting.
    turns: VecDeque<u64>,
    parts: i64,
}

/// What's waiting to be sent on a link.
pub(crate) struct LinkOut {
    queues: Mutex<Queues>,
    /// Its other end takes long frames in parts.
    parts: bool,
    ready: Notify,
    drained: Notify,
    /// When the other end was last heard from (milliseconds from born).
    heard: AtomicU64,
    born: Instant,
}

impl LinkOut {
    pub fn new(parts: bool) -> Arc<Self> {
        Arc::new(Self {
            queues: Mutex::default(),
            parts,
            ready: Notify::new(),
            drained: Notify::new(),
            heard: AtomicU64::new(0),
            born: Instant::now(),
        })
    }

    /// A frame that goes before the tunnels'.
    pub fn first(&self, line: String) {
        self.queues.lock().unwrap().first.push_back(line);
        self.ready.notify_one();
    }

    /// A tunnel's frame, put where it goes: how much the tunnel has waiting now.
    pub fn push(&self, tunnel: u64, line: String, goes: Goes) -> usize {
        let mut q = self.queues.lock().unwrap();
        let queue = q.tunnels.entry(tunnel).or_default();
        let idle = queue.is_empty();
        let more = line.len();
        let old = (goes == Goes::Listing)
            .then(|| queue.iter().position(|g| g.goes == Goes::Listing && g.sent == 0))
            .flatten()
            .and_then(|at| queue.remove(at));
        let less = old.map_or(0, |old| old.line.len());
        let ahead = matches!(goes, Goes::Next | Goes::Listing);
        let at = queue.iter().position(|g| ahead && g.goes == Goes::Later && g.sent == 0).unwrap_or(queue.len());
        queue.insert(at, Going { line, sent: 0, part: None, goes });
        let size = q.sizes.entry(tunnel).or_default();
        *size = (*size + more).saturating_sub(less);
        let size = *size;
        if idle {
            q.turns.push_back(tunnel);
        }
        drop(q);
        self.ready.notify_one();
        size
    }

    /// A tunnel's let go of: what it has waiting isn't sent (but a frame partly gone is finished, so the other end
    /// doesn't keep half of one).
    pub fn forget(&self, tunnel: u64) {
        let mut q = self.queues.lock().unwrap();
        let left = q.tunnels.get_mut(&tunnel).map(|queue| {
            queue.retain(|g| g.sent > 0);
            queue.iter().map(|g| g.line.len() - g.sent).sum::<usize>()
        });
        match left {
            Some(left) if left > 0 => {
                q.sizes.insert(tunnel, left);
            }
            Some(_) => q.done(tunnel),
            None => {}
        }
        drop(q);
        self.drained.notify_waiters();
    }

    /// Waits till tunnel has room for more. (The parts of a listing not begun take none: what's behind them where they
    /// come from is to go ahead of them.)
    pub async fn room(&self, tunnel: u64) {
        loop {
            let drained = self.drained.notified();
            tokio::pin!(drained);
            drained.as_mut().enable();
            {
                let q = self.queues.lock().unwrap();
                let waits = |g: &&Going| g.goes == Goes::Later && g.sent == 0;
                let later: usize = q.tunnels.get(&tunnel).into_iter().flatten().filter(waits).map(|g| g.line.len()).sum();
                if q.sizes.get(&tunnel).is_none_or(|size| size.saturating_sub(later) < FULL) {
                    return;
                }
            }
            drained.await;
        }
    }

    /// The next piece to write, if anything's waiting.
    fn piece(&self) -> Option<Vec<u8>> {
        let mut q = self.queues.lock().unwrap();
        if let Some(line) = q.first.pop_front() {
            return Some(ended(line));
        }
        let tunnel = q.turns.pop_front()?;
        let Queues { tunnels, sizes, parts, .. } = &mut *q;
        let queue = tunnels.get_mut(&tunnel)?;
        let mut out = Vec::new();
        let mut gone = 0;
        // (short frames together, up to a piece; a long one a part at a time)
        while let Some(going) = queue.front_mut() {
            if self.parts && going.line.len() > PIECE {
                if !out.is_empty() {
                    break;
                }
                let n = *going.part.get_or_insert_with(|| {
                    *parts += 1;
                    *parts
                });
                let mut end = (going.sent + PIECE).min(going.line.len());
                while !going.line.is_char_boundary(end) {
                    end -= 1;
                }
                let more = end < going.line.len();
                let part = wire::Part {
                    n: n.into(),
                    data: going.line[going.sent..end].to_owned(),
                    more: Some(more),
                    ..Default::default()
                };
                gone = end - going.sent;
                going.sent = end;
                out = ended(encode(part).to_string());
                if !more {
                    queue.pop_front();
                }
                break;
            }
            if !out.is_empty() && out.len() + going.line.len() > PIECE {
                break;
            }
            let going = queue.pop_front()?;
            gone += going.line.len();
            out.extend(ended(going.line));
        }
        if queue.is_empty() {
            q.done(tunnel);
        } else {
            if let Some(size) = sizes.get_mut(&tunnel) {
                *size = size.saturating_sub(gone);
            }
            q.turns.push_back(tunnel);
        }
        drop(q);
        self.drained.notify_waiters();
        Some(out)
    }

    /// How long since the other end was heard from.
    pub fn quiet(&self) -> Duration {
        self.born.elapsed().saturating_sub(Duration::from_millis(self.heard.load(Ordering::Relaxed)))
    }

    /// Writes what's waiting, and a ping every PING, till it can't.
    pub async fn write<W: AsyncWrite + Unpin>(&self, mut writer: W) {
        let mut ping = tokio::time::interval(PING);
        ping.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let said = ended(encode(wire::Ping::default()).to_string());
        loop {
            let next = tokio::select! {
                biased;
                _ = ping.tick() => Some(said.clone()),
                () = self.ready.notified() => None,
            };
            if let Some(line) = next
                && !write_moving(&mut writer, &line).await
            {
                return;
            }
            while let Some(piece) = self.piece() {
                if !write_moving(&mut writer, &piece).await {
                    return;
                }
                // (a ping due goes between two pieces)
                if std::future::poll_fn(|cx| std::task::Poll::Ready(ping.poll_tick(cx).is_ready())).await
                    && !write_moving(&mut writer, &said).await
                {
                    return;
                }
            }
        }
    }

    /// Reads frames, those in parts put together, each given to take, till it's closed or silent.
    /// (a line as another host sent it, any JSON: read by take)
    pub async fn read<R: AsyncBufRead + Unpin>(&self, input: &mut LineReader<R>, mut take: impl FnMut(Value)) {
        let mut parts = Parts::default();
        loop {
            let was = input.progress();
            let got = match timeout(Duration::from_secs(1), input.read()).await {
                Ok(got) => got,
                Err(_) => {
                    if input.progress() != was {
                        self.hear();
                    } else if self.quiet() > SILENT {
                        return;
                    }
                    continue;
                }
            };
            let Ok(Some(line)) = got else { return };
            self.hear();
            match parts.take(line) {
                Ok(Some(line)) => take(line),
                Ok(None) => {}
                Err(()) => return,
            }
        }
    }

    fn hear(&self) {
        self.heard.store(self.born.elapsed().as_millis() as u64, Ordering::Relaxed);
    }
}

impl Queues {
    fn done(&mut self, tunnel: u64) {
        self.tunnels.remove(&tunnel);
        self.sizes.remove(&tunnel);
        self.turns.retain(|t| *t != tunnel);
    }
}

/// Frames come in part, by their numbers.
#[derive(Default)]
struct Parts {
    texts: BTreeMap<i64, String>,
    size: usize,
}

impl Parts {
    /// A line, or the frame it was the last part of; None if there's more to come. Err: more than a link of ours sends.
    /// (a line as another host sent it, any JSON: read by its op)
    fn take(&mut self, line: Value) -> Result<Option<Value>, ()> {
        if line["op"] != "part" {
            return Ok(Some(line));
        }
        let Ok(part) = serde_json::from_value::<wire::Part>(line) else {
            return Ok(None);
        };
        let Some(n) = part.n.as_i64() else {
            return Ok(None);
        };
        self.size += part.data.len();
        if self.size > PARTS_MAX {
            return Err(());
        }
        let text = self.texts.entry(n).or_default();
        text.push_str(&part.data);
        if part.more == Some(true) {
            return Ok(None);
        }
        let text = self.texts.remove(&n).unwrap_or_default();
        self.size -= text.len();
        Ok(serde_json::from_str::<Value>(&text).ok().filter(Value::is_object))
    }
}

fn ended(line: String) -> Vec<u8> {
    let mut bytes = line.into_bytes();
    bytes.push(b'\n');
    bytes
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::BufReader;

    #[test]
    fn whats_asked_for_goes_before_the_parts_of_a_listing_still_waiting() {
        let out = LinkOut::new(true);
        let line = |name: &str| format!("{name}{}", "-".repeat(PIECE - 10));
        for (name, goes) in [("part1", Goes::Later), ("part2", Goes::Later)] {
            out.push(1, line(name), goes);
        }
        let mut went = Vec::new();
        let mut next = || went.push(String::from_utf8(out.piece().unwrap()).unwrap()[..5].to_owned());
        next();
        out.push(1, line("page1"), Goes::Next);
        out.push(1, line("page2"), Goes::Next);
        out.push(1, line("part3"), Goes::Later);
        out.push(1, line("close"), Goes::Last);
        (0..5).for_each(|_| next());
        assert_eq!(went, ["part1", "page1", "page2", "part2", "part3", "close"]);
    }

    fn frame(tunnel: u64, size: usize) -> String {
        json!({"op": "data", "t": tunnel, "msg": {"op": "x", "text": "é\"".repeat(size / 3)}}).to_string()
    }

    /// A listing of megabytes on one tunnel: another's short request goes after a piece of it, not after it all; and
    /// it comes out whole at the other end.
    #[tokio::test]
    async fn a_long_frame_goes_in_parts_and_others_go_between_them() {
        let out = LinkOut::new(true);
        let long = frame(1, 3_000_000);
        out.push(1, long.clone(), Goes::Next);
        assert!(out.piece().is_some());
        out.push(2, frame(2, 30), Goes::Next);
        out.first(json!({"op": "mesh"}).to_string());
        let mut parts = Parts::default();
        let mut took = |bytes: Vec<u8>| -> Vec<Value> {
            String::from_utf8(bytes)
                .unwrap()
                .lines()
                .filter_map(|l| parts.take(serde_json::from_str(l).unwrap()).unwrap())
                .collect()
        };
        assert_eq!(took(out.piece().unwrap())[0]["op"], "mesh", "records before any tunnel");
        let next: Vec<Value> = (0..2).flat_map(|_| took(out.piece().unwrap())).collect();
        assert_eq!(next.len(), 1);
        assert_eq!(next[0]["t"], 2, "the short one, between two parts of the long one");
        assert!(out.queues.lock().unwrap().tunnels.contains_key(&1));
    }

    /// Only each tunnel's newest listing waits, in the newest's place; one partly gone is finished.
    #[tokio::test]
    async fn a_slow_link_holds_each_tunnels_newest_listing_only() {
        let out = LinkOut::new(true);
        for (tunnel, line, listing) in
            [(1, "old", true), (1, "turn_ended", false), (2, "two's", true), (1, "new", true), (1, "answer", false)]
        {
            out.push(tunnel, line.into(), if listing { Goes::Listing } else { Goes::Next });
        }
        let said: String = std::iter::from_fn(|| out.piece()).map(|p| String::from_utf8(p).unwrap()).collect();
        assert_eq!(said, "turn_ended\nnew\nanswer\ntwo's\n");
        let long = "l".repeat(PIECE + 1);
        assert_eq!(out.push(1, long.clone(), Goes::Listing), long.len());
        assert!(out.piece().is_some());
        for _ in 0..50 {
            assert_eq!(out.push(1, long.clone(), Goes::Listing), 1 + long.len(), "what's left of the one begun, and the newest");
        }
    }

    #[tokio::test]
    async fn an_end_that_takes_no_parts_gets_whole_lines() {
        let out = LinkOut::new(false);
        let long = frame(1, 200_000);
        out.push(1, long.clone(), Goes::Next);
        assert_eq!(out.piece().unwrap(), ended(long));
        assert!(out.piece().is_none());
    }

    /// Both ends send more than the pipe between them holds, at once: neither waits for the other to stop writing.
    #[tokio::test]
    async fn long_frames_crossing_both_arrive() {
        let (a, b) = tokio::io::duplex(1024);
        let got = std::cell::Cell::new(0);
        let end = async |stream| {
            let (r, w) = tokio::io::split(stream);
            let out = LinkOut::new(true);
            for tunnel in 0..4 {
                out.push(tunnel, frame(tunnel, 400_000), Goes::Next);
            }
            let mut input = LineReader::new(BufReader::new(r));
            let read = out.read(&mut input, |line| {
                if line["op"] != "ping" {
                    assert_eq!(line["msg"]["text"].as_str().unwrap().len(), 400_000 / 3 * 3);
                    got.set(got.get() + 1);
                }
            });
            tokio::select! { () = out.write(w) => {}, () = read => {} }
        };
        let all = async {
            while got.get() < 8 {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::select! {
            () = end(a) => panic!("the link was let go of"),
            () = end(b) => panic!("the link was let go of"),
            got = timeout(Duration::from_secs(20), all) => got.expect("both ends' frames, all of them"),
        }
    }

    /// A line that takes far longer than an end's silence is waited for; an end that sends nothing at all isn't.
    #[tokio::test]
    async fn a_slow_line_is_waited_for_and_a_silent_end_is_not() {
        const QUIET: Duration = Duration::from_millis(400);
        let (a, mut b) = tokio::io::duplex(1024);
        let mut input = LineReader::new(BufReader::new(a));
        let slow = tokio::spawn(async move {
            for piece in ["{", "\"op\"", ":\"x\",", "\"y\"", ":", "1}\n"] {
                tokio::time::sleep(QUIET / 3).await;
                b.write_all(piece.as_bytes()).await.unwrap();
            }
            b
        });
        assert_eq!(read_within(&mut input, QUIET).await.unwrap().unwrap()["y"], 1);
        let _still_open = slow.await.unwrap();
        assert!(read_within(&mut input, QUIET).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn a_full_tunnel_waits_and_one_let_go_of_does_not() {
        let out = LinkOut::new(true);
        out.push(1, "x".repeat(FULL + 1), Goes::Next);
        assert!(timeout(Duration::from_millis(50), out.room(1)).await.is_err());
        out.room(2).await;
        // (the parts of a listing can all wait here: what's asked for is to pass them)
        out.push(3, "x".repeat(FULL + 1), Goes::Later);
        out.room(3).await;
        out.forget(3);
        let waiting = out.clone();
        let waiter = tokio::spawn(async move { waiting.room(1).await });
        tokio::task::yield_now().await;
        out.forget(1);
        timeout(Duration::from_secs(1), waiter).await.unwrap().unwrap();
        assert!(out.piece().is_none());
    }
}
