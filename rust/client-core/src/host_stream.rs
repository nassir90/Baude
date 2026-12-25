//! Another host's file played as it comes (BaudeInternal#761): read by its player as a file here is (Reader), the parts
//! it reads fetched as they're needed (read_file's ranges), those after them fetched ahead of it (AHEAD), what's far
//! behind let go of (MOST held at a time); one only looked into (peek), hardly any ahead. A part a reader waits for goes before any fetched ahead, so moving about in
//! it, or an MP4's index at its end, costs that part and not all before it. While its host's away the parts are asked
//! for again and again, its host tried meanwhile, its readers waiting: when that's gone on too long is for what plays it to say (lost, close).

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
/// And of one that's read only up to a point (open_start): enough to keep a far host's link full.
const LITTLE: u64 = 2 * 1024 * 1024;
/// Held at a time.
const MOST: u64 = 64 * 1024 * 1024;
/// A look at it (peek) takes this much at most: past that, what's looked for isn't to be had for little.
const LOOK: u64 = 24 * 1024 * 1024;
/// No part of it come for this long, its host's taken for lost.
const PATIENCE: Duration = Duration::from_secs(30);
/// None of it come for this long, its host was away.
const GAP: Duration = Duration::from_secs(5);
/// A part's asked for again this long after its host couldn't be reached.
const AGAIN: Duration = Duration::from_millis(500);
/// And as it stays away, after this share of how long it's been: one that's left stopped doesn't keep trying its host.
const SHARE: u32 = 8;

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

pub type Coming = Pin<Box<dyn Future<Output = Result<Part, Trouble>> + Send>>;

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
    /// Fetched ahead of where it's read.
    ahead: u64,
    /// Fetched so far, those let go of too, and how much may be.
    fetched: u64,
    budget: u64,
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
    /// When a part last came, or was asked for with no other on its way.
    last: Instant,
    /// The same, whether or not it's been wanted once more since (Stream::again); and when it came again after a GAP.
    quiet: Instant,
    back: Option<Instant>,
}

struct Shared {
    host: String,
    state: Mutex<State>,
    /// A part came, or none will.
    came: Condvar,
    /// A reader waits, or has moved on.
    wanted: Notify,
    /// It's asked for once more (Stream::again).
    again: Notify,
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
        self.places().any(|at| (at / PART..=(at + self.ahead) / PART).contains(&n))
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
            (first..=(at + self.ahead) / PART).find(missing).map(|n| (n - first, n))
        }).min().map(|(_, n)| n)
    }

    fn keep(&mut self, n: u64, bytes: Vec<u8>) {
        if self.quiet.elapsed() > GAP {
            self.back = Some(Instant::now());
        }
        (self.last, self.quiet) = (Instant::now(), Instant::now());
        self.fetched += bytes.len() as u64;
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
    /// source's file (path) opened: its first part fetched, a host that's away waited for (PATIENCE). host: its host's
    /// name, as it's said. On a tokio runtime.
    pub async fn open(source: impl Source, path: &Path, host: &str) -> Result<Self, Trouble> {
        Self::open_within(PATIENCE, AHEAD, u64::MAX, source, path, host).await
    }

    /// open, for one read only up to a point (the start of a video, made into a looping picture): little's fetched past it.
    pub async fn open_start(source: impl Source, path: &Path, host: &str) -> Result<Self, Trouble> {
        Self::open_within(PATIENCE, LITTLE, u64::MAX, source, path, host).await
    }

    /// open, for a look at a little of it (a video's first frame): only the parts read are fetched, and the one after;
    /// a host that's away isn't waited for,
    /// and past LOOK of it no more comes.
    pub async fn peek(source: impl Source, path: &Path, host: &str) -> Result<Self, Trouble> {
        Self::open_within(Duration::ZERO, PART, LOOK, source, path, host).await
    }

    async fn open_within(patience: Duration, ahead: u64, budget: u64, source: impl Source, path: &Path, host: &str) -> Result<Self, Trouble> {
        let since = Instant::now();
        let first = loop {
            match source.part(0, PART).await {
                Err(Trouble::Away) if since.elapsed() < patience => tokio::time::sleep(AGAIN).await,
                got => break got?,
            }
        };
        let mut state = State {
            size: first.size,
            ahead,
            fetched: 0,
            budget,
            parts: BTreeMap::new(),
            coming: HashSet::new(),
            heads: BTreeMap::new(),
            left: 0,
            count: 0,
            failed: None,
            closed: false,
            last: Instant::now(),
            quiet: Instant::now(),
            back: None,
        };
        if first.bytes.len() as u64 != PART.min(first.size) {
            return Err(Trouble::Whole);
        }
        state.keep(0, first.bytes);
        let shared = Arc::new(Shared { host: host.to_owned(), state: Mutex::new(state), came: Condvar::new(), wanted: Notify::new(), again: Notify::new() });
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
        let state = self.shared.state();
        (!state.coming.is_empty() && state.last.elapsed() > PATIENCE).then(|| self.shared.lost())
    }

    /// Whether its host's been away (a GAP) while some of it was wanted, back since or not.
    pub fn was_away(&self) -> bool {
        let state = self.shared.state();
        state.back.is_some() || !state.coming.is_empty() && state.quiet.elapsed() > GAP
    }

    /// When it last came again, after a stretch (GAP) of being asked for with none of it coming.
    pub fn came_back(&self) -> Option<Instant> {
        self.shared.state().back
    }

    /// Wanted once more after it was lost: its host tried now, and given as long as at first.
    pub fn again(&self) {
        self.shared.state().last = Instant::now();
        self.shared.again.notify_waiters();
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

/// source's part n, asked for again (after again) for as long as its host's away.
async fn come<W: Future<Output = ()>>(source: &dyn Source, n: u64, again: impl Fn() -> W) -> Result<Part, Trouble> {
    loop {
        match source.part(n * PART, PART).await {
            Err(Trouble::Away) => again().await,
            got => return got,
        }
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
                if next.is_some() && state.coming.is_empty() {
                    (state.last, state.quiet) = (Instant::now(), Instant::now());
                }
                state.coming.extend(next);
                next
            };
            let Some(n) = next else { break };
            let source = Arc::clone(&source);
            let shared = Arc::clone(&shared);
            let again = move || {
                let shared = Arc::clone(&shared);
                async move {
                    let again = shared.again.notified();
                    let wait = (shared.state().last.elapsed() / SHARE).max(AGAIN);
                    let _ = tokio::time::timeout(wait, again).await;
                }
            };
            coming.spawn(async move { (n, come(&*source, n, again).await) });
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
                        let spent = state.fetched > state.budget;
                        drop(state);
                        if spent {
                            return shared.fail("nothing to show in what a look at it takes".into());
                        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A host's file made up, what's asked of it kept in order; its parts given as fast as they're asked for, or
    /// (held) none but as many as are let through.
    struct Made {
        size: u64,
        asked: Arc<Mutex<Vec<u64>>>,
        let_go: Option<Arc<tokio::sync::Semaphore>>,
        away: Arc<AtomicBool>,
    }

    fn byte(at: u64) -> u8 {
        (at / 7 + at / PART) as u8
    }

    impl Made {
        fn new(size: u64) -> Self {
            Self { size, asked: Arc::default(), let_go: None, away: Arc::default() }
        }
    }

    impl Source for Made {
        fn part(&self, offset: u64, most: u64) -> Coming {
            self.asked.lock().unwrap().push(offset / PART);
            let (size, let_go, away) = (self.size, self.let_go.clone(), Arc::clone(&self.away));
            Box::pin(async move {
                if away.load(Ordering::Relaxed) {
                    return Err(Trouble::Away);
                }
                if let Some(let_go) = let_go.filter(|_| offset > 0) {
                    let_go.acquire().await.unwrap().forget();
                }
                Ok(Part { bytes: (offset..(offset + most).min(size)).map(byte).collect(), size })
            })
        }
    }

    async fn soon(mut ok: impl FnMut() -> bool) {
        for _ in 0..500 {
            if ok() {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("never came");
    }

    fn read(reader: &mut Reader, at: u64, len: usize) -> io::Result<Vec<u8>> {
        reader.seek(SeekFrom::Start(at))?;
        let mut out = vec![0; len];
        reader.read_exact(&mut out).map(|()| out)
    }

    fn told(at: u64, len: usize) -> Vec<u8> {
        (at..at + len as u64).map(byte).collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn it_starts_with_its_first_part_and_reads_ahead_only_so_far() {
        let made = Made::new(500 * 1024 * 1024);
        let asked = Arc::clone(&made.asked);
        let stream = Stream::open(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        assert_eq!(read(&mut reader, 10, 100).unwrap(), told(10, 100));
        let window = AHEAD / PART + 1;
        soon(|| stream.here() == [0..window * PART]).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert_eq!(asked.lock().unwrap().len() as u64, window);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_looked_into_is_fetched_only_where_its_read() {
        let made = Made::new(500 * 1024 * 1024);
        let asked = Arc::clone(&made.asked);
        let stream = Stream::peek(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        assert_eq!(read(&mut reader, 10, 100).unwrap(), told(10, 100));
        soon(|| asked.lock().unwrap().contains(&1)).await;
        assert_eq!(read(&mut reader, 1900 * PART, 100).unwrap(), told(1900 * PART, 100));
        soon(|| asked.lock().unwrap().contains(&1901)).await;
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut parts = asked.lock().unwrap().clone();
        parts.sort_unstable();
        assert_eq!(parts, [0, 1, 1900, 1901]);
        assert!(!stream.was_away());
        // (one read on and on is stopped: a decoder that finds nothing it can read in it)
        let all = Made::new(500 * 1024 * 1024);
        let asked = Arc::clone(&all.asked);
        let stream = Stream::peek(all, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        let read = tokio::task::spawn_blocking(move || io::copy(&mut reader, &mut io::sink())).await.unwrap();
        assert!(read.is_err() && stream.failure().is_some());
        assert!(asked.lock().unwrap().len() as u64 <= LOOK / PART + AT_ONCE as u64);
        let gone = Made::new(PART);
        gone.away.store(true, Ordering::Relaxed);
        let since = Instant::now();
        assert_eq!(Stream::peek(gone, Path::new("/a/film.mp4"), "Desk").await.err(), Some(Trouble::Away));
        assert!(since.elapsed() < PATIENCE / 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_that_was_lost_is_gone_on_with_as_its_wanted_again() {
        let made = Made::new(200 * PART);
        let (away, asked) = (Arc::clone(&made.away), Arc::clone(&made.asked));
        let stream = Stream::open(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        away.store(true, Ordering::Relaxed);
        asked.lock().unwrap().clear();
        let mut reader = stream.reader();
        let far = tokio::task::spawn_blocking(move || read(&mut reader, 180 * PART, 5));
        // (none still on its way from before it went, to come once it's been quiet: each one's asked for again)
        soon(|| {
            let (state, asked) = (stream.shared.state(), asked.lock().unwrap());
            state.heads.values().any(|h| h.waits) && !state.coming.is_empty() && state.coming.iter().all(|n| asked.contains(n))
        }).await;
        let here = stream.here();
        let ago = Instant::now().checked_sub(2 * PATIENCE).unwrap();
        (stream.shared.state().last, stream.shared.state().quiet) = (ago, ago);
        assert!(stream.lost().is_some() && stream.came_back().is_none() && stream.was_away());
        // (tried seldom now: as long after as it's been away)
        tokio::time::sleep(2 * AGAIN).await;
        away.store(false, Ordering::Relaxed);
        let since = Instant::now();
        stream.again();
        assert_eq!(stream.lost(), None);
        assert_eq!(far.await.unwrap().unwrap(), told(180 * PART, 5));
        assert!(since.elapsed() < 2 * PATIENCE / SHARE / 2);
        assert!(stream.came_back().is_some_and(|at| at >= since));
        assert!(here[0].end <= stream.here()[0].end, "what was here still is");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn one_whose_host_is_away_opens_once_its_back() {
        let made = Made::new(10 * PART);
        let (away, asked) = (Arc::clone(&made.away), Arc::clone(&made.asked));
        away.store(true, Ordering::Relaxed);
        let opening = tokio::spawn(async move { Stream::open(made, Path::new("/a/film.mp4"), "Desk").await });
        soon(|| asked.lock().unwrap().len() > 1).await;
        assert!(!opening.is_finished());
        away.store(false, Ordering::Relaxed);
        let stream = opening.await.unwrap().unwrap();
        assert_eq!(read(&mut stream.reader(), 3, 10).unwrap(), told(3, 10));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn moved_to_what_isnt_here_that_is_fetched_first_and_nothing_between() {
        let mut made = Made::new(500 * 1024 * 1024);
        let let_go = Arc::new(tokio::sync::Semaphore::new(0));
        made.let_go = Some(Arc::clone(&let_go));
        let asked = Arc::clone(&made.asked);
        let stream = Stream::open(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        soon(|| asked.lock().unwrap().len() == 1 + AT_ONCE).await;
        let far = 400 * 1024 * 1024 + 5;
        let moved = tokio::task::spawn_blocking(move || (read(&mut reader, far, 1000).unwrap(), reader));
        soon(|| stream.shared.state().heads.values().any(|h| h.waits)).await;
        // (all of them: those asked for along with it may be let through before it)
        let_go.add_permits(1000);
        assert_eq!(moved.await.unwrap().0, told(far, 1000));
        // (those under way as it moved, then the one it's at, among those asked for along with it: each is its own task)
        assert!(asked.lock().unwrap()[1 + AT_ONCE..].iter().take(AT_ONCE).any(|n| *n == far / PART));
        assert!(asked.lock().unwrap().iter().all(|n| *n <= AT_ONCE as u64 || *n >= far / PART));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_index_at_the_end_costs_the_end_alone() {
        let size = 300 * 1024 * 1024 + 77;
        let made = Made::new(size);
        let asked = Arc::clone(&made.asked);
        let stream = Stream::open(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        let end = tokio::task::spawn_blocking(move || {
            let end = read(&mut reader, size - 600, 600).unwrap();
            assert_eq!(reader.read(&mut [0; 9]).unwrap(), 0);
            (end, reader)
        });
        assert_eq!(end.await.unwrap().0, told(size - 600, 600));
        let window = AHEAD / PART + 1;
        assert!(asked.lock().unwrap().iter().all(|n| *n <= window || *n >= (size - 600) / PART));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_is_far_behind_is_let_go_of_and_fetched_again() {
        let size = 200 * 1024 * 1024;
        let stream = Stream::open(Made::new(size), Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        let most = tokio::task::spawn_blocking({
            let stream = stream.clone();
            move || {
                let mut most = 0;
                for n in 0..size / PART {
                    assert_eq!(read(&mut reader, n * PART, 10).unwrap(), told(n * PART, 10));
                    most = most.max(stream.here().iter().map(|r| r.end - r.start).sum());
                }
                assert!(stream.here()[0].start > 0);
                assert_eq!(read(&mut reader, 3, 10).unwrap(), told(3, 10));
                most
            }
        });
        assert!(most.await.unwrap() <= MOST);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_that_comes_back_goes_on_and_a_closed_ones_readers_stop() {
        let made = Made::new(10 * PART);
        let away = Arc::clone(&made.away);
        let stream = Stream::open(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        away.store(true, Ordering::Relaxed);
        // (what was under way before it went, come)
        tokio::time::sleep(Duration::from_millis(50)).await;
        let mut reader = stream.reader();
        let last = tokio::task::spawn_blocking(move || read(&mut reader, 9 * PART, 5));
        tokio::time::sleep(Duration::from_millis(50)).await;
        away.store(false, Ordering::Relaxed);
        assert_eq!(last.await.unwrap().unwrap(), told(9 * PART, 5));
        assert_eq!((stream.failure(), stream.lost()), (None, None));
        // (nothing more of it wanted since long ago: not lost)
        soon(|| stream.shared.state().coming.is_empty()).await;
        stream.shared.state().last = Instant::now().checked_sub(2 * PATIENCE).unwrap();
        assert_eq!(stream.lost(), None);

        let mut made = Made::new(10 * PART);
        made.let_go = Some(Arc::new(tokio::sync::Semaphore::new(0)));
        let stream = Stream::open(made, Path::new("/a/film.mp4"), "Desk").await.unwrap();
        let mut reader = stream.reader();
        let waits = tokio::task::spawn_blocking(move || read(&mut reader, 5 * PART, 5));
        soon(|| stream.shared.state().heads.values().any(|h| h.waits)).await;
        drop(stream);
        assert!(waits.await.unwrap().is_err());
    }

    /// A host that answers read_file: with where the part starts, as one that knows of ranges does, or (old) without.
    #[cfg(unix)]
    async fn asked_of(old: bool) -> Result<Vec<u8>, Trouble> {
        use futures_util::{SinkExt as _, StreamExt as _};
        use tokio_util::codec::{Framed, LinesCodec};
        let home = tempfile::tempdir().unwrap();
        let at = home.path().join("host.sock");
        let listener = tokio::net::UnixListener::bind(&at).unwrap();
        tokio::spawn(async move {
            let mut lines = Framed::new(listener.accept().await.unwrap().0, LinesCodec::new());
            while let Some(Ok(line)) = lines.next().await {
                let asked: serde_json::Value = serde_json::from_str(&line).unwrap();
                let mut answer = match asked["op"].as_str() {
                    Some("hello") => serde_json::json!({"op": "hello", "server": {"id": "22222222-2222-4222-8222-222222222222"}}),
                    Some("read_file") => {
                        assert_eq!((&asked["path"], &asked["session"]), (&"/a/film.mp4".into(), &"chat".into()));
                        let mut answer = serde_json::json!({"op": "file", "size": 5, "truncated": false, "data": "aGVsbG8="});
                        if !old {
                            answer["offset"] = asked["offset"].clone();
                        }
                        answer
                    }
                    _ => continue,
                };
                answer["req"] = asked["req"].clone();
                lines.send(answer.to_string()).await.unwrap();
            }
        });
        let link = crate::connection::Connection::connect(&crate::connection::Endpoint::Unix(at), &crate::connection::Identity::default()).await.unwrap();
        let client = link.client.clone();
        let source = OnHost { client: move || Some(client.clone()), session: "chat".into(), path: "/a/film.mp4".into() };
        let stream = Stream::open(source, Path::new("/a/film.mp4"), "Desk").await?;
        let mut out = Vec::new();
        stream.reader().read_to_end(&mut out).unwrap();
        Ok(out)
    }

    #[cfg(unix)]
    #[tokio::test(flavor = "multi_thread")]
    async fn a_host_too_old_for_ranges_is_said_to_be() {
        assert_eq!(asked_of(false).await, Ok(b"hello".to_vec()));
        assert_eq!(asked_of(true).await, Err(Trouble::Whole));
    }

    #[tokio::test]
    async fn a_host_that_stays_gone_is_nothing_to_open() {
        let source = OnHost { client: || None, session: String::new(), path: "/a/film.mp4".into() };
        let opened = Stream::open_within(AGAIN * 2, AHEAD, u64::MAX, source, Path::new("/a/film.mp4"), "Desk").await;
        assert_eq!(opened.err(), Some(Trouble::Away));
    }
}
