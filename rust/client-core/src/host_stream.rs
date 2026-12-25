//! Another host's file played as it comes (BaudeInternal#761): read by its player as a file here is (Reader), the parts
//! it reads fetched as they're needed (read_file's ranges), those after them fetched ahead of it (AHEAD), what's far
//! behind let go of (MOST held at a time). A part a reader waits for goes before any fetched ahead, so moving about in
//! it, or an MP4's index at its end, costs that part and not all before it. While its host's away the parts are asked
//! for again and again, its readers waiting: when that's gone on too long is for what plays it to say (lost, close).

use std::{
    collections::{BTreeMap, HashSet},
    io::{self, Read, Seek, SeekFrom},
    ops::Range,
    path::{Path, PathBuf},
    pin::Pin,
    sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError, atomic::{AtomicBool, Ordering}},
    time::{Duration, Instant},
};

use tokio::{sync::Notify, task::JoinSet};

use crate::{connection::{Client, Error}, copy::say, host_files};

/// Fetched at a time: small enough that a slow link's first frame doesn't wait for much it isn't of.
const PART: u64 = 256 * 1024;
/// Parts asked for at once: a far host's answers fill the link.
const AT_ONCE: usize = 4;
/// Fetched ahead of where it's read.
const AHEAD: u64 = 32 * 1024 * 1024;
/// Held at a time.
const MOST: u64 = 64 * 1024 * 1024;
/// No part of it come for this long, its host's taken for lost.
const PATIENCE: Duration = Duration::from_secs(30);
/// A part's asked for again this long after its host couldn't be reached.
const AGAIN: Duration = Duration::from_millis(500);

/// Part of a file, and how big all of it is.
pub struct Part {
    pub bytes: Vec<u8>,
    pub size: u64,
}

/// Why a part didn't come.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// The host can't send part of a file: it's to be fetched whole.
    Whole,
    /// It can't be reached now.
    Away,
    /// It won't, and why.
    Refused(String),
}

type Coming = Pin<Box<dyn Future<Output = Result<Part, Trouble>> + Send>>;

/// What gives a file's parts.
pub trait Source: Send + Sync + 'static {
    fn part(&self, offset: u64, most: u64) -> Coming;
}

/// A file on a host: client gives the connection to it there is at the time, session is the chat that links it.
pub struct OnHost<C> {
    pub client: C,
    pub session: String,
    pub path: PathBuf,
}

impl<C: Fn() -> Option<Client> + Send + Sync + 'static> Source for OnHost<C> {
    fn part(&self, offset: u64, most: u64) -> Coming {
        let (client, session, path) = ((self.client)(), self.session.clone(), self.path.clone());
        Box::pin(async move {
            let client = client.ok_or(Trouble::Away)?;
            let got = host_files::part(&client, &session, &path, offset, most).await.map_err(|e| match e {
                Error::Refused { error, .. } => Trouble::Refused(error),
                _ => Trouble::Away,
            })?;
            let got = got.map_err(Trouble::Refused)?;
            // (one that knows of ranges says where the part it gives starts)
            if got.offset != Some(offset) {
                return Err(Trouble::Whole);
            }
            Ok(Part { bytes: got.bytes, size: got.size })
        })
    }
}

/// Where a reader is, and whether it waits for what's there.
struct Head {
    at: u64,
    waits: bool,
}

struct State {
    size: u64,
    /// The parts here, by their place in it, each with when it was last read.
    parts: BTreeMap<u64, (Arc<[u8]>, u64)>,
    coming: HashSet<u64>,
    heads: BTreeMap<u64, Head>,
    /// Where the last reader to go was.
    left: u64,
    /// Counts what's read, and the readers made.
    count: u64,
    failed: Option<String>,
    closed: bool,
    /// When a part last came.
    last: Instant,
}

struct Shared {
    host: String,
    state: Mutex<State>,
    /// A part came, or none will.
    came: Condvar,
    /// A reader waits, or has moved on.
    wanted: Notify,
}

impl Shared {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn close(&self) {
        self.state().closed = true;
        self.came.notify_all();
        self.wanted.notify_one();
    }

    fn lost(&self) -> String {
        say("linked_media.lost", &[("host", self.host.as_str().into())])
    }

    fn fail(&self, why: String) {
        self.state().failed.get_or_insert(why);
        self.came.notify_all();
    }
}

impl State {
    fn count(&self) -> u64 {
        self.size.div_ceil(PART)
    }

    /// Whether part n is one a reader's about to read, so kept.
    fn near(&self, n: u64) -> bool {
        self.places().any(|at| (at / PART..=(at + AHEAD) / PART).contains(&n))
    }

    /// Where it's read: its readers' places, or where the last was.
    fn places(&self) -> impl Iterator<Item = u64> + '_ {
        self.heads.values().map(|h| h.at).chain(self.heads.is_empty().then_some(self.left))
    }

    /// The part to ask for next: one that's waited for, else the nearest missing one ahead of where it's read.
    fn next(&self) -> Option<u64> {
        let missing = |n: &u64| *n < self.count() && !self.parts.contains_key(n) && !self.coming.contains(n);
        if self.closed || self.failed.is_some() {
            return None;
        }
        if let Some(n) = self.heads.values().filter(|h| h.waits).map(|h| h.at / PART).find(missing) {
            return Some(n);
        }
        let held = (self.parts.len() + self.coming.len()) as u64 * PART;
        if held >= MOST && self.parts.keys().all(|n| self.near(*n)) {
            return None;
        }
        self.places().filter_map(|at| {
            let first = at / PART;
            (first..=(at + AHEAD) / PART).find(missing).map(|n| (n - first, n))
        }).min().map(|(_, n)| n)
    }

    fn keep(&mut self, n: u64, bytes: Vec<u8>) {
        self.last = Instant::now();
        self.count += 1;
        self.parts.insert(n, (Arc::from(bytes), self.count));
        while self.parts.len() as u64 * PART > MOST {
            let far = self.parts.iter().filter(|(n, _)| !self.near(**n)).min_by_key(|(_, (_, used))| *used).map(|(n, _)| *n);
            let Some(far) = far else { break };
            self.parts.remove(&far);
        }
    }

    /// How far on from at it's here without a gap.
    fn here_to(&self, at: u64) -> u64 {
        let mut n = at / PART;
        while self.parts.contains_key(&n) {
            n += 1;
        }
        (n * PART).min(self.size).max(at)
    }
}

/// Closes it as the last of its Streams goes: its readers stop, nothing more's fetched.
struct Open(Arc<Shared>);

impl Drop for Open {
    fn drop(&mut self) {
        self.0.close();
    }
}

/// A file on another host being read as it comes.
#[derive(Clone)]
pub struct Stream {
    path: Arc<Path>,
    shared: Arc<Shared>,
    _open: Arc<Open>,
}

impl Stream {
    /// source's file (path) opened: its first part fetched. host: its host's name, as it's said. On a tokio runtime.
    pub async fn open(source: impl Source, path: &Path, host: &str) -> Result<Self, Trouble> {
        let first = source.part(0, PART).await?;
        let mut state = State {
            size: first.size,
            parts: BTreeMap::new(),
            coming: HashSet::new(),
            heads: BTreeMap::new(),
            left: 0,
            count: 0,
            failed: None,
            closed: false,
            last: Instant::now(),
        };
        if first.bytes.len() as u64 != PART.min(first.size) {
            return Err(Trouble::Whole);
        }
        state.keep(0, first.bytes);
        let shared = Arc::new(Shared { host: host.to_owned(), state: Mutex::new(state), came: Condvar::new(), wanted: Notify::new() });
        tokio::spawn(bring(Arc::clone(&shared), Arc::new(source)));
        Ok(Self { path: Arc::from(path), _open: Arc::new(Open(Arc::clone(&shared))), shared })
    }

    /// Where it is on its host.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn size(&self) -> u64 {
        self.shared.state().size
    }

    /// It read from its start.
    pub fn reader(&self) -> Reader {
        let mut state = self.shared.state();
        state.count += 1;
        let id = state.count;
        state.heads.insert(id, Head { at: 0, waits: false });
        Reader { shared: Arc::clone(&self.shared), id, at: 0, size: state.size, stop: Arc::default() }
    }

    /// Why no more of it comes, if none will.
    pub fn failure(&self) -> Option<String> {
        self.shared.state().failed.clone()
    }

    /// That its host's lost, said, if nothing's come of it for long. For who waits for some.
    pub fn lost(&self) -> Option<String> {
        (self.shared.state().last.elapsed() > PATIENCE).then(|| self.shared.lost())
    }

    /// No more of it wanted: its readers stop, whoever still has it.
    pub fn close(&self) {
        self.shared.close();
    }

    /// What of it is here, in order, those that touch as one.
    pub fn here(&self) -> Vec<Range<u64>> {
        let state = self.shared.state();
        let mut out: Vec<Range<u64>> = Vec::new();
        for n in state.parts.keys() {
            let part = n * PART..((n + 1) * PART).min(state.size);
            match out.last_mut() {
                Some(last) if last.end == part.start => last.end = part.end,
                _ => out.push(part),
            }
        }
        out
    }

    /// Whether each of its readers has at least most bytes here to go on with, or all that's left.
    pub fn ahead(&self, most: u64) -> bool {
        let state = self.shared.state();
        state.heads.values().all(|h| {
            let to = state.here_to(h.at);
            to >= state.size || to - h.at >= most
        })
    }
}

/// Its parts fetched, those waited for first, till it's closed.
async fn bring(shared: Arc<Shared>, source: Arc<dyn Source>) {
    let mut coming = JoinSet::new();
    loop {
        loop {
            let next = {
                let mut state = shared.state();
                if state.closed {
                    return;
                }
                let next = if coming.len() < AT_ONCE { state.next() } else { None };
                state.coming.extend(next);
                next
            };
            let Some(n) = next else { break };
            let source = Arc::clone(&source);
            coming.spawn(async move {
                loop {
                    match source.part(n * PART, PART).await {
                        Err(Trouble::Away) => tokio::time::sleep(AGAIN).await,
                        got => return (n, got),
                    }
                }
            });
        }
        tokio::select! {
            Some(done) = coming.join_next() => {
                let Ok((n, got)) = done else { return shared.fail(shared.lost()) };
                let mut state = shared.state();
                state.coming.remove(&n);
                let whole = (n * PART..state.size).end.saturating_sub(n * PART).min(PART);
                match got {
                    Ok(part) if part.size == state.size && part.bytes.len() as u64 == whole => {
                        state.keep(n, part.bytes);
                        drop(state);
                        shared.came.notify_all();
                    }
                    got => {
                        drop(state);
                        shared.fail(match got {
                            Err(Trouble::Refused(why)) => why,
                            _ => say("linked_media.changed", &[("host", shared.host.as_str().into())]),
                        });
                    }
                }
            }
            () = shared.wanted.notified() => {}
        }
    }
}

/// A place in a Stream it's read from, as a file is: waits for what isn't here yet.
pub struct Reader {
    shared: Arc<Shared>,
    id: u64,
    at: u64,
    size: u64,
    stop: Arc<AtomicBool>,
}

/// Stops a Reader from another thread: what it waits for isn't wanted any more.
#[derive(Clone)]
pub struct Stop(Arc<Shared>, Arc<AtomicBool>);

impl Stop {
    pub fn stop(&self) {
        // (under its lock: one about to wait hears it)
        let state = self.0.state();
        self.1.store(true, Ordering::Relaxed);
        drop(state);
        self.0.came.notify_all();
    }
}

impl Reader {
    pub fn stopper(&self) -> Stop {
        Stop(Arc::clone(&self.shared), Arc::clone(&self.stop))
    }
}

impl Read for Reader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.at >= self.size || buf.is_empty() {
            return Ok(0);
        }
        let n = self.at / PART;
        let mut state = self.shared.state();
        loop {
            if state.closed || self.stop.load(Ordering::Relaxed) {
                return Err(io::Error::other("closed"));
            }
            state.count += 1;
            let count = state.count;
            if let Some((bytes, used)) = state.parts.get_mut(&n) {
                *used = count;
                let bytes = Arc::clone(bytes);
                let from = &bytes[(self.at - n * PART) as usize..];
                let len = from.len().min(buf.len());
                buf[..len].copy_from_slice(&from[..len]);
                self.at += len as u64;
                if let Some(head) = state.heads.get_mut(&self.id) {
                    *head = Head { at: self.at, waits: false };
                }
                drop(state);
                self.shared.wanted.notify_one();
                return Ok(len);
            }
            if let Some(why) = &state.failed {
                return Err(io::Error::other(why.clone()));
            }
            let at = self.at;
            if let Some(head) = state.heads.get_mut(&self.id) {
                *head = Head { at, waits: true };
            }
            self.shared.wanted.notify_one();
            state = self.shared.came.wait(state).unwrap_or_else(PoisonError::into_inner);
        }
    }
}

impl Seek for Reader {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let to = match to {
            SeekFrom::Start(to) => Some(to),
            SeekFrom::End(by) => self.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.at.checked_add_signed(by),
        };
        self.at = to.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        Ok(self.at)
    }
}

impl Drop for Reader {
    fn drop(&mut self) {
        let mut state = self.shared.state();
        state.heads.remove(&self.id);
        state.left = self.at;
    }
}
