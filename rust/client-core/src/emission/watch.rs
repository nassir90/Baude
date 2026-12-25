//! Streaming frames and state to Baude's Browser panels:
//! each watcher runs in its own Tokio task reading `ack` / `max_w` / `max_h` lines and writing `state` and JPEG
//! `frame` lines asynchronously, with JPEG encoding off the UI thread and no single shared lock.

use std::{
    collections::VecDeque,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use baude_pipe::ServerStream;
use tokio::{io::WriteHalf, sync::mpsc};

use super::{
    control::{Picture, jpeg_of},
    protocol::{WatchClientMsg, WatchMessage, WatchRequest, WatchState},
};
use crate::wire::constants::FRAME_QUALITY;

/// Adaptive frame pacing (milliseconds): fast while the page changes, mid while still for a bit, slow at rest.
pub const FAST_MS: u64 = if cfg!(target_os = "macos") { 16 } else { 33 };
pub const MID_MS: u64 = 100;
pub const SLOW_MS: u64 = 250;
pub const SAME_FOR_MID: u32 = 6;
/// A frame not acked within this window is treated as lost so streaming resumes.
const ACK_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTURE_STUCK: Duration = Duration::from_secs(5);

struct RawFrame {
    pic: Picture,
    view: Option<[u32; 2]>,
    crc: u32,
}

/// The most frames on their way to a watcher at once.
const ROOM: usize = 4;
/// How long a watcher that had a frame held up behind another is sent one at a time.
const HELD_UP: Duration = Duration::from_secs(2);

/// The frames on their way to a watcher, not acked yet, and how many there may be. A watcher far off is sent the next
/// before the last one's acked, or it'd see one a round trip; one whose link is full gets one at a time, or each would
/// wait in line behind the last and be seen that much later. Which it is: whether a frame sent behind another takes
/// longer to be acked than one sent alone.
struct Flight {
    sent: VecDeque<Sent>,
    room: usize,
    /// How long a frame sent alone takes to be acked, about.
    alone: Option<Duration>,
    held_up: Option<Instant>,
}

struct Sent {
    seq: u64,
    at: Instant,
    behind: bool,
}

impl Flight {
    fn new() -> Self {
        Self { sent: VecDeque::new(), room: 1, alone: None, held_up: None }
    }

    fn has_room(&self) -> bool {
        self.sent.len() < self.room
    }

    fn sent(&mut self, seq: u64, at: Instant) {
        self.sent.push_back(Sent { seq, at, behind: !self.sent.is_empty() });
    }

    /// Frame seq is on the watcher's screen (and any before it).
    fn acked(&mut self, seq: u64, now: Instant) {
        let full = !self.has_room();
        let mut last = None;
        while self.sent.front().is_some_and(|f| f.seq <= seq) {
            last = self.sent.pop_front();
        }
        let Some(frame) = last else { return };
        let took = now.saturating_duration_since(frame.at);
        if !frame.behind {
            self.alone = Some(self.alone.map_or(took, |was| (was * 3 + took) / 4));
        } else if self.alone.is_some_and(|alone| took > alone + alone / 4 + Duration::from_millis(10)) {
            self.room = (self.room - 1).max(1);
            self.held_up = Some(now);
            return;
        }
        if full && self.held_up.is_none_or(|at| now.saturating_duration_since(at) > HELD_UP) {
            self.room = (self.room + 1).min(ROOM);
        }
    }

    /// When the oldest is taken for lost, and streaming goes on.
    fn lost_at(&self) -> Option<Instant> {
        self.sent.front().map(|f| f.at + ACK_TIMEOUT)
    }
}

/// The newest frame a watcher hasn't taken yet, the one before it let go of: a frame's a whole window's pixels (18 MB
/// at 2560x1800), and a watcher that stops reading isn't given up on for ten seconds.
#[derive(Default)]
struct Newest {
    frame: Mutex<Option<Arc<RawFrame>>>,
    come: tokio::sync::Notify,
}

impl Newest {
    fn put(&self, frame: Arc<RawFrame>) {
        if let Ok(mut held) = self.frame.lock() {
            *held = Some(frame);
        }
        self.come.notify_one();
    }

    fn is_empty(&self) -> bool {
        self.frame.lock().is_ok_and(|held| held.is_none())
    }

    async fn take(&self) -> Arc<RawFrame> {
        loop {
            if let Some(frame) = self.frame.lock().ok().and_then(|mut held| held.take()) {
                return frame;
            }
            self.come.notified().await;
        }
    }
}

type Update = Result<Arc<WatchState>, String>;

struct WatcherHandle {
    failures: u32,
    failed_since: Option<Instant>,
    tx: mpsc::UnboundedSender<Update>,
    newest: Arc<Newest>,
    bounds: Arc<Mutex<(u32, u32)>>,
    alive: Arc<AtomicBool>,
    /// It has room for a frame.
    ready: Arc<AtomicBool>,
}

/// Manages all active Browser-pane watchers for an Emission window.
pub struct WatchHub {
    watchers: Vec<WatcherHandle>,
    fast_until: Instant,
    same_frames: u32,
    last_crc: Option<u32>,
    capturing: Option<Instant>,
    kicked: Arc<AtomicBool>,
    wake: Arc<tokio::sync::Notify>,
}

impl Default for WatchHub {
    fn default() -> Self {
        Self::new()
    }
}

impl WatchHub {
    pub fn new() -> Self {
        Self {
            watchers: Vec::new(),
            fast_until: Instant::now(),
            same_frames: 0,
            last_crc: None,
            capturing: None,
            kicked: Arc::new(AtomicBool::new(false)),
            wake: Arc::default(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.watchers.is_empty()
    }

    pub fn len(&self) -> usize {
        self.watchers.len()
    }

    /// Add a connected watcher stream; spawns a dedicated per-watcher Tokio task.
    /// leftover: what the watcher said after its request, read before the stream (lines::Asked's).
    pub fn add(&mut self, stream: ServerStream, leftover: Vec<u8>, req: &WatchRequest) {
        let max_w = req.max_w.unwrap_or(1280).clamp(100, 3840);
        let max_h = req.max_h.unwrap_or(900).clamp(100, 2400);
        let (tx, rx) = mpsc::unbounded_channel();
        let bounds = Arc::new(Mutex::new((max_w, max_h)));
        let alive = Arc::new(AtomicBool::new(true));
        let ready = Arc::new(AtomicBool::new(true));
        let kicked = Arc::clone(&self.kicked);
        let newest = Arc::new(Newest::default());
        let handle = WatcherHandle {
            failures: 0,
            failed_since: None,
            tx,
            newest: Arc::clone(&newest),
            bounds: Arc::clone(&bounds),
            alive: Arc::clone(&alive),
            ready: Arc::clone(&ready),
        };
        self.watchers.push(handle);
        self.kick();
        crate::lines::runtime().spawn(run_watcher(stream, leftover, rx, newest, bounds, alive, ready, kicked));
    }

    /// Remove closed watchers. Returns `true` when the last watcher just left.
    pub fn prune(&mut self) -> bool {
        let had = !self.watchers.is_empty();
        self.watchers
            .retain(|w| w.alive.load(Ordering::Relaxed) && !w.tx.is_closed());
        had && self.watchers.is_empty()
    }

    /// Speed up frame pacing for the next 3 seconds (after input or resize).
    pub fn kick(&mut self) {
        self.fast_until = Instant::now() + Duration::from_secs(3);
        self.same_frames = 0;
        self.wake.notify_one();
    }

    /// Told as the next frame's wanted at once, not after what's left of the pace's wait.
    pub fn kicked(&self) -> Arc<tokio::sync::Notify> {
        Arc::clone(&self.wake)
    }

    /// Broadcast the latest `WatchState` to all live watchers (each watcher dedups against its own last sent state).
    pub fn push_state(&mut self, state: WatchState) {
        let state = Arc::new(state);
        for w in &self.watchers {
            let _ = w.tx.send(Ok(Arc::clone(&state)));
        }
    }

    /// If a watcher has room for a frame (none taken that no one could be sent: it'd be old by the time it was) and no
    /// capture is in flight, returns the largest requested `(max_w, max_h)` and marks capture in flight.
    pub fn want_capture(&mut self) -> Option<(u32, u32)> {
        if !self.watchers.iter().any(|w| w.ready.load(Ordering::Relaxed) && w.newest.is_empty()) {
            return None;
        }
        if let Some(at) = self.capturing
            && at.elapsed() < CAPTURE_STUCK
        {
            return None;
        }
        self.capturing = Some(Instant::now());
        let (mut w, mut h) = (100u32, 100u32);
        for watcher in &self.watchers {
            if let Ok(b) = watcher.bounds.lock() {
                w = w.max(b.0);
                h = h.max(b.1);
            }
        }
        Some((w, h))
    }

    /// Deliver a freshly captured frame to all live watchers and update adaptive pacing.
    pub fn push_frame(&mut self, pic: Picture, view: Option<[u32; 2]>) {
        self.capturing = None;
        let crc = crc32fast::hash(&pic.rgba);
        if self.last_crc != Some(crc) {
            self.last_crc = Some(crc);
            self.fast_until = self.fast_until.max(Instant::now() + Duration::from_secs(1));
            self.same_frames = 0;
        } else {
            self.same_frames = self.same_frames.saturating_add(1);
        }
        let frame = Arc::new(RawFrame { pic, view, crc });
        for w in &mut self.watchers {
            w.failures = 0;
            w.failed_since = None;
            w.newest.put(Arc::clone(&frame));
        }
    }

    /// Clients treat an error frame as terminal. Allow transient failures
    /// during resize or tab changes before ending each affected watch.
    pub fn capture_failed(&mut self, reason: String, handing_off: bool) {
        self.failed_at(reason, handing_off, Instant::now());
    }

    fn failed_at(&mut self, reason: String, handing_off: bool, now: Instant) {
        self.capturing = None;
        for watcher in &mut self.watchers {
            // A hidden native view needs its watchers to stay connected until
            // the two-second handoff releases the profile to standalone Emission.
            if handing_off {
                watcher.failures = 0;
                watcher.failed_since = None;
                continue;
            }
            let since = *watcher.failed_since.get_or_insert(now);
            watcher.failures = watcher.failures.saturating_add(1);
            if watcher.failures >= 3 && now.duration_since(since) >= Duration::from_secs(3) {
                let _ = watcher.tx.send(Err(reason.clone()));
                watcher.failed_since = None;
                watcher.failures = 0;
            }
        }
    }

    /// Current adaptive tick interval in milliseconds.
    pub fn pace_ms(&mut self) -> u64 {
        if self.kicked.swap(false, Ordering::Relaxed) {
            self.fast_until = Instant::now() + Duration::from_secs(3);
            self.same_frames = 0;
        }
        if Instant::now() >= self.fast_until {
            SLOW_MS
        } else if self.same_frames >= SAME_FOR_MID {
            MID_MS
        } else {
            FAST_MS
        }
    }

    /// Close all active watcher connections.
    pub fn clear(&mut self) {
        self.watchers.clear();
        self.capturing = None;
    }
}

async fn run_watcher(
    stream: ServerStream,
    leftover: Vec<u8>,
    mut rx: mpsc::UnboundedReceiver<Update>,
    newest: Arc<Newest>,
    bounds: Arc<Mutex<(u32, u32)>>,
    alive: Arc<AtomicBool>,
    ready: Arc<AtomicBool>,
    kicked: Arc<AtomicBool>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let (read, mut write) = tokio::io::split(stream);
    // (what came with the request read first, then the stream)
    let mut reader = BufReader::new(tokio::io::AsyncReadExt::chain(std::io::Cursor::new(leftover), read));
    let mut line = Vec::new();

    let mut seq: u64 = 0;
    let mut flight = Flight::new();
    // (the last sent: its pixels, and the size its page had)
    let mut sent: Option<(u32, Option<[u32; 2]>)> = None;
    let mut sent_state: Option<Arc<WatchState>> = None;
    let (mut max_w, mut max_h) = bounds.lock().map(|b| *b).unwrap_or((1280, 900));

    loop {
        let room = flight.has_room();
        ready.store(room, Ordering::Relaxed);
        let lost_at = flight.lost_at();
        tokio::select! {
            // (what's read of a line kept if another branch comes first: read_until's, not read_line's)
            got = reader.read_until(b'\n', &mut line) => {
                match got {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Ok(msg) = serde_json::from_slice::<WatchClientMsg>(&line) {
                            if let Some(ack) = msg.ack {
                                flight.acked(ack, Instant::now());
                            }
                            if let Some(w) = msg.max_w {
                                max_w = w.clamp(100, 3840);
                                if let Some(h) = msg.max_h {
                                    max_h = h.clamp(100, 2400);
                                }
                                if let Ok(mut b) = bounds.lock() {
                                    *b = (max_w, max_h);
                                }
                                sent = None;
                                kicked.store(true, Ordering::Relaxed);
                            }
                        }
                        line.clear();
                    }
                }
            }
            state = rx.recv() => {
                let state = match state {
                    Some(Ok(state)) => state,
                    Some(Err(error)) => {
                        let _ = write_msg(&mut write, &WatchMessage::Error { error }).await;
                        break;
                    }
                    None => break,
                };
                if sent_state.as_deref() != Some(state.as_ref()) {
                    let msg = WatchMessage::State { state: (*state).clone() };
                    if !write_msg(&mut write, &msg).await {
                        break;
                    }
                    sent_state = Some(state);
                }
            }
            () = async { tokio::time::sleep_until(lost_at.unwrap_or_else(Instant::now).into()).await }, if lost_at.is_some() => {
                flight.sent.clear();
            }
            // (with no room it waits, a newer one taking its place)
            frame = newest.take(), if room => {
                // (one taken as its page was resized may say the size before: the same picture's sent again to put that right)
                if sent == Some((frame.crc, frame.view)) {
                    continue;
                }
                // (said before it's made and written: a picture taken meanwhile for one there's no room for would be
                // old by the time it's sent)
                ready.store(flight.sent.len() + 1 < flight.room, Ordering::Relaxed);
                if !send_frame(&mut write, &frame, max_w, max_h, &mut seq).await {
                    break;
                }
                sent = Some((frame.crc, frame.view));
                flight.sent(seq, Instant::now());
            }
        }
    }
    let _ = write.shutdown().await;
    alive.store(false, Ordering::Relaxed);
}

async fn write_msg(write: &mut WriteHalf<ServerStream>, msg: &WatchMessage) -> bool {
    use tokio::io::AsyncWriteExt;
    let Ok(mut bytes) = serde_json::to_vec(msg) else {
        return true;
    };
    bytes.push(b'\n');
    tokio::time::timeout(Duration::from_secs(10), write.write_all(&bytes))
        .await
        .is_ok_and(|r| r.is_ok())
}

async fn send_frame(
    write: &mut WriteHalf<ServerStream>,
    frame: &Arc<RawFrame>,
    max_w: u32,
    max_h: u32,
    seq: &mut u64,
) -> bool {
    let f = Arc::clone(frame);
    let encoded = tokio::task::spawn_blocking(move || {
        let w = f.pic.width.max(1);
        let h = f.pic.height.max(1);
        let scale = (f64::from(max_w) / f64::from(w))
            .min(f64::from(max_h) / f64::from(h))
            .min(1.0);
        let ow = ((f64::from(w) * scale).round() as u32).max(1);
        let oh = ((f64::from(h) * scale).round() as u32).max(1);
        let jpeg = jpeg_of(
            &f.pic,
            0.0,
            0.0,
            f64::from(w),
            f64::from(h),
            ow,
            oh,
            FRAME_QUALITY as u8,
        )
        .ok()?;
        Some((ow, oh, jpeg, f.view))
    })
    .await
    .ok()
    .flatten();
    let Some((ow, oh, jpeg, view)) = encoded else {
        return true;
    };
    *seq += 1;
    let msg = WatchMessage::Frame {
        frame: *seq,
        w: ow,
        h: oh,
        jpeg,
        view,
    };
    write_msg(write, &msg).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    /// A watcher's end and the hub's, connected as an app's are.
    async fn pair() -> (baude_pipe::ClientStream, ServerStream) {
        #[cfg(unix)]
        return tokio::net::UnixStream::pair().unwrap();
        #[cfg(windows)]
        {
            use std::sync::atomic::AtomicU32;
            static MADE: AtomicU32 = AtomicU32::new(0);
            let name = format!("watch-{}-{}", std::process::id(), MADE.fetch_add(1, Ordering::Relaxed));
            let mut listener = baude_pipe::PipeListener::bind(name.as_ref()).unwrap();
            let (client, server) = tokio::join!(baude_pipe::connect(name.as_ref()), listener.accept());
            (client.unwrap(), server.unwrap())
        }
    }

    #[test]
    fn changing_pages_keep_the_fast_cadence_and_input_wakes_a_still_page() {
        let mut hub = WatchHub::new();
        let fast = if cfg!(target_os = "macos") { 16 } else { 33 };
        let pixel = |r| Picture { width: 1, height: 1, rgba: vec![r, 0, 0, 255] };
        for r in 0..12 {
            hub.push_frame(pixel(r), None);
            assert_eq!(hub.pace_ms(), fast);
        }
        for _ in 0..SAME_FOR_MID {
            hub.push_frame(pixel(11), None);
        }
        assert_eq!(hub.pace_ms(), MID_MS);
        hub.fast_until = Instant::now();
        assert_eq!(hub.pace_ms(), SLOW_MS);
        hub.kick();
        assert_eq!(hub.pace_ms(), fast);
    }

    #[test]
    fn a_watcher_not_reading_holds_only_the_newest_frame() {
        let newest = Newest::default();
        let frame = |crc| Arc::new(RawFrame { pic: Picture { width: 1, height: 1, rgba: vec![0; 4] }, view: None, crc });
        let old = frame(1);
        let gone = Arc::downgrade(&old);
        newest.put(old);
        newest.put(frame(2));
        assert!(gone.upgrade().is_none());
        assert_eq!(crate::lines::runtime().block_on(newest.take()).crc, 2);
        assert!(newest.frame.lock().unwrap().is_none());
    }

    #[test]
    fn a_far_watcher_is_sent_frames_ahead_and_one_on_a_full_link_isnt() {
        let start = Instant::now();
        // (each frame acked rtt after it's got through a link that takes each for so long, one after another; one's
        // sent every 16 ms there's room: how many there may be at once at the end)
        let room = |rtt: u64, each: u64| {
            let (mut flight, mut free, mut acks) = (Flight::new(), 0, VecDeque::new());
            let mut seq = 0;
            for now in 0..6000 {
                let at = start + Duration::from_millis(now);
                while acks.front().is_some_and(|(due, _)| *due <= now) {
                    flight.acked(acks.pop_front().unwrap().1, at);
                }
                if now % 16 == 0 && flight.has_room() {
                    seq += 1;
                    flight.sent(seq, at);
                    free = now.max(free) + each;
                    acks.push_back((free + rtt, seq));
                }
            }
            flight.room
        };
        assert_eq!(room(80, 2), ROOM);
        assert!(room(20, 300) <= 2);
        // (an ack of one not sent, or acked already, says nothing)
        let mut flight = Flight::new();
        flight.acked(3, start);
        assert!(flight.has_room() && flight.alone.is_none());
    }

    #[test]
    fn persistent_capture_failure_reaches_each_watcher_after_recovery() {
        crate::lines::runtime().block_on(async {
            let mut hub = WatchHub::new();
            let mut readers = Vec::new();
            for _ in 0..2 {
                let (client, server) = pair().await;
                hub.add(server, vec![], &WatchRequest {
                    from_pane: false, max_w: None, max_h: None, shm: false,
                });
                readers.push(BufReader::new(client));
            }
            let start = Instant::now();
            for ms in [0, 40, 80] {
                hub.failed_at("resizing".into(), false, start + Duration::from_millis(ms));
            }
            hub.push_frame(Picture { width: 2, height: 2, rgba: vec![255; 16] }, None);
            for reader in &mut readers {
                let mut line = String::new();
                tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await.unwrap().unwrap();
                assert!(matches!(serde_json::from_str::<WatchMessage>(&line).unwrap(), WatchMessage::Frame { .. }));
            }
            for ms in [100, 1100, 4100] {
                hub.failed_at("handoff".into(), true, start + Duration::from_millis(ms));
            }
            for (ms, reason) in [(5000, "first"), (6000, "second"), (7999, "third"), (8001, "surface unavailable")] {
                hub.failed_at(reason.into(), false, start + Duration::from_millis(ms));
            }
            for reader in &mut readers {
                let mut line = String::new();
                tokio::time::timeout(Duration::from_secs(5), reader.read_line(&mut line)).await.unwrap().unwrap();
                assert!(matches!(serde_json::from_str::<WatchMessage>(&line).unwrap(),
                    WatchMessage::Error { error } if error == "surface unavailable"));
            }
        });
    }

    /// A picture taken as its page was resized, said to be of the size before: the next says the size it is, though the
    /// page is still. The same again isn't sent.
    #[test]
    fn a_still_page_says_its_new_size() {
        crate::lines::runtime().block_on(async {
            let (client, server) = pair().await;
            let mut hub = WatchHub::new();
            hub.add(server, vec![], &WatchRequest { from_pane: false, max_w: None, max_h: None, shm: false });
            let (read, mut write) = tokio::io::split(client);
            let mut lines = BufReader::new(read).lines();
            let mut next = async |seq: u64| {
                let line = tokio::time::timeout(Duration::from_secs(5), lines.next_line()).await.unwrap().unwrap().unwrap();
                write.write_all(format!("{{\"ack\":{seq}}}\n").as_bytes()).await.unwrap();
                match serde_json::from_str::<WatchMessage>(&line).unwrap() {
                    WatchMessage::Frame { frame, view, .. } => {
                        assert_eq!(frame, seq);
                        view
                    }
                    other => panic!("expected a frame, got {other:?}"),
                }
            };
            let picture = |shade| Picture { width: 2, height: 2, rgba: vec![shade; 16] };
            hub.push_frame(picture(9), Some([500, 400]));
            assert_eq!(next(1).await, Some([500, 400]));
            hub.push_frame(picture(9), Some([752, 465]));
            assert_eq!(next(2).await, Some([752, 465]));
            hub.push_frame(picture(9), Some([752, 465]));
            tokio::time::sleep(Duration::from_millis(50)).await;
            hub.push_frame(picture(200), Some([752, 465]));
            assert_eq!(next(3).await, Some([752, 465]));
        });
    }

    #[test]
    fn watcher_streams_state_and_flow_controlled_frames() {
        let rt = crate::lines::runtime();
        rt.block_on(async {
            let (client, server) = pair().await;
            let mut hub = WatchHub::new();
            hub.add(
                server,
                b"{\"max_w\":400,\"max_h\":300}\n".to_vec(),
                &WatchRequest {
                    from_pane: false,
                    max_w: Some(400),
                    max_h: Some(300),
                    shm: false,
                },
            );
            assert_eq!(hub.len(), 1);
            hub.push_state(WatchState {
                profile: "Default".into(),
                agent: true,
                view: Some([800, 600]),
                selected: Some("tab1".into()),
                tabs: Vec::new(),
                prompts: Vec::new(),
                downloads: Vec::new(),
                now: None,
                pointer: Vec::new(),
            });
            let (read, mut write) = tokio::io::split(client);
            let mut lines = BufReader::new(read);
            let mut buf = String::new();
            lines.read_line(&mut buf).await.unwrap();
            let v: WatchMessage = serde_json::from_str(&buf).unwrap();
            match v {
                WatchMessage::State { state } => assert_eq!(state.profile, "Default"),
                other => panic!("expected state, got {other:?}"),
            }
            buf.clear();

            assert_eq!(hub.want_capture(), Some((400, 300)));
            let rgba = vec![200u8; 4 * 800 * 600];
            hub.push_frame(
                Picture {
                    width: 800,
                    height: 600,
                    rgba,
                },
                Some([800, 600]),
            );
            lines.read_line(&mut buf).await.unwrap();
            let f: WatchMessage = serde_json::from_str(&buf).unwrap();
            match f {
                WatchMessage::Frame {
                    frame, w, h, jpeg, ..
                } => {
                    assert_eq!(frame, 1);
                    assert_eq!(w, 400);
                    assert_eq!(h, 300);
                    assert!(!jpeg.is_empty());
                }
                other => panic!("expected frame, got {other:?}"),
            }
            buf.clear();

            // Send ack + resize
            write
                .write_all(b"{\"ack\":1,\"max_w\":200,\"max_h\":150}\n")
                .await
                .unwrap();
            tokio::time::sleep(Duration::from_millis(30)).await;
            assert_eq!(hub.want_capture(), Some((200, 150)));
            let rgba2 = vec![100u8; 4 * 800 * 600];
            hub.push_frame(
                Picture {
                    width: 800,
                    height: 600,
                    rgba: rgba2,
                },
                Some([800, 600]),
            );
            lines.read_line(&mut buf).await.unwrap();
            let f2: WatchMessage = serde_json::from_str(&buf).unwrap();
            match f2 {
                WatchMessage::Frame { frame, w, h, .. } => {
                    assert_eq!(frame, 2);
                    assert_eq!(w, 200);
                    assert_eq!(h, 150);
                }
                other => panic!("expected frame 2, got {other:?}"),
            }
        });
    }
}
