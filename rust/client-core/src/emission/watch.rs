//! Streaming frames and state to Baude's Browser panels (emissioncontrol.Watcher + emissionwindow watch loop):
//! each watcher runs in its own Tokio task reading `ack` / `max_w` / `max_h` lines and writing `state` and JPEG
//! `frame` lines asynchronously, with JPEG encoding off the UI thread and no single shared lock.

use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::mpsc;

use super::{
    control::{Picture, jpeg_of},
    protocol::{WatchClientMsg, WatchMessage, WatchRequest, WatchState},
};
use crate::wire::constants::SHOT_QUALITY;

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

    async fn take(&self) -> Arc<RawFrame> {
        loop {
            if let Some(frame) = self.frame.lock().ok().and_then(|mut held| held.take()) {
                return frame;
            }
            self.come.notified().await;
        }
    }
}

struct WatcherHandle {
    tx: mpsc::UnboundedSender<Arc<WatchState>>,
    newest: Arc<Newest>,
    bounds: Arc<Mutex<(u32, u32)>>,
    alive: Arc<AtomicBool>,
}

/// Manages all active Browser-pane watchers for an Emission window.
pub struct WatchHub {
    watchers: Vec<WatcherHandle>,
    fast_until: Instant,
    same_frames: u32,
    last_crc: Option<u32>,
    capturing: Option<Instant>,
    kicked: Arc<AtomicBool>,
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
        }
    }

    pub fn is_empty(&self) -> bool {
        self.watchers.is_empty()
    }

    pub fn len(&self) -> usize {
        self.watchers.len()
    }

    /// Add a connected watcher stream; spawns a dedicated per-watcher Tokio task.
    #[cfg(unix)]
    /// leftover: what the watcher said after its request, read before the stream (lines::Asked's).
    pub fn add(&mut self, stream: tokio::net::UnixStream, leftover: Vec<u8>, req: &WatchRequest) {
        let max_w = req.max_w.unwrap_or(1280).clamp(100, 3840);
        let max_h = req.max_h.unwrap_or(900).clamp(100, 2400);
        let (tx, rx) = mpsc::unbounded_channel();
        let bounds = Arc::new(Mutex::new((max_w, max_h)));
        let alive = Arc::new(AtomicBool::new(true));
        let kicked = Arc::clone(&self.kicked);
        let newest = Arc::new(Newest::default());
        let handle = WatcherHandle {
            tx,
            newest: Arc::clone(&newest),
            bounds: Arc::clone(&bounds),
            alive: Arc::clone(&alive),
        };
        self.watchers.push(handle);
        self.kick();
        crate::lines::runtime().spawn(run_watcher(stream, leftover, rx, newest, bounds, alive, kicked));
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
    }

    /// Broadcast the latest `WatchState` to all live watchers (each watcher dedups against its own last sent state).
    pub fn push_state(&mut self, state: WatchState) {
        let state = Arc::new(state);
        for w in &self.watchers {
            let _ = w.tx.send(Arc::clone(&state));
        }
    }

    /// If live watchers exist and no capture is currently in flight, returns the largest requested `(max_w, max_h)`
    /// and marks capture in flight.
    pub fn want_capture(&mut self) -> Option<(u32, u32)> {
        if self.watchers.is_empty() {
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
        for w in &self.watchers {
            w.newest.put(Arc::clone(&frame));
        }
    }

    pub fn capture_failed(&mut self) {
        self.capturing = None;
    }

    /// Current adaptive tick interval in milliseconds.
    pub fn pace_ms(&mut self) -> u64 {
        if self.kicked.swap(false, Ordering::Relaxed) {
            self.kick();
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

#[cfg(unix)]
async fn run_watcher(
    stream: tokio::net::UnixStream,
    leftover: Vec<u8>,
    mut rx: mpsc::UnboundedReceiver<Arc<WatchState>>,
    newest: Arc<Newest>,
    bounds: Arc<Mutex<(u32, u32)>>,
    alive: Arc<AtomicBool>,
    kicked: Arc<AtomicBool>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

    let (read, mut write) = stream.into_split();
    // (what came with the request read first, then the stream)
    let mut reader = BufReader::new(tokio::io::AsyncReadExt::chain(std::io::Cursor::new(leftover), read));
    let mut line = String::new();

    let mut seq: u64 = 0;
    let mut waiting_since: Option<Instant> = None;
    let mut sent_crc: Option<u32> = None;
    let mut sent_state: Option<Arc<WatchState>> = None;
    let mut pending: Option<Arc<RawFrame>> = None;
    let (mut max_w, mut max_h) = bounds.lock().map(|b| *b).unwrap_or((1280, 900));

    loop {
        tokio::select! {
            got = reader.read_line(&mut line) => {
                match got {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if let Ok(msg) = serde_json::from_str::<WatchClientMsg>(&line) {
                            if msg.ack == Some(seq) && seq > 0 {
                                waiting_since = None;
                                if let Some(frame) = pending.take()
                                    && Some(frame.crc) != sent_crc
                                {
                                    if !send_frame(&mut write, &frame, max_w, max_h, &mut seq).await {
                                        break;
                                    }
                                    sent_crc = Some(frame.crc);
                                    waiting_since = Some(Instant::now());
                                }
                            }
                            if let Some(w) = msg.max_w {
                                max_w = w.clamp(100, 3840);
                                if let Some(h) = msg.max_h {
                                    max_h = h.clamp(100, 2400);
                                }
                                if let Ok(mut b) = bounds.lock() {
                                    *b = (max_w, max_h);
                                }
                                sent_crc = None;
                                kicked.store(true, Ordering::Relaxed);
                            }
                        }
                        line.clear();
                    }
                }
            }
            state = rx.recv() => {
                let Some(state) = state else { break };
                if sent_state.as_deref() != Some(state.as_ref()) {
                    let msg = WatchMessage::State { state: (*state).clone() };
                    if !write_msg(&mut write, &msg).await {
                        break;
                    }
                    sent_state = Some(state);
                }
            }
            frame = newest.take() => {
                if Some(frame.crc) == sent_crc {
                    pending = None;
                    continue;
                }
                if waiting_since.is_some_and(|since| since.elapsed() > ACK_TIMEOUT) {
                    waiting_since = None;
                }
                if waiting_since.is_some() {
                    pending = Some(frame);
                    continue;
                }
                pending = None;
                if !send_frame(&mut write, &frame, max_w, max_h, &mut seq).await {
                    break;
                }
                sent_crc = Some(frame.crc);
                waiting_since = Some(Instant::now());
            }
        }
    }
    let _ = write.shutdown().await;
    alive.store(false, Ordering::Relaxed);
}

#[cfg(unix)]
async fn write_msg(write: &mut tokio::net::unix::OwnedWriteHalf, msg: &WatchMessage) -> bool {
    use tokio::io::AsyncWriteExt;
    let Ok(mut bytes) = serde_json::to_vec(msg) else {
        return true;
    };
    bytes.push(b'\n');
    tokio::time::timeout(Duration::from_secs(10), write.write_all(&bytes))
        .await
        .is_ok_and(|r| r.is_ok())
}

#[cfg(unix)]
async fn send_frame(
    write: &mut tokio::net::unix::OwnedWriteHalf,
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
            SHOT_QUALITY as u8,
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};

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
    fn watcher_streams_state_and_flow_controlled_frames() {
        let rt = crate::lines::runtime();
        rt.block_on(async {
            let (client, server) = tokio::net::UnixStream::pair().unwrap();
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
            let (read, mut write) = client.into_split();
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
