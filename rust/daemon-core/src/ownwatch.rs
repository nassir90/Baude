//! The host's telemetry of itself (BaudeInternal#617), kept in the rows the Telemetry page already reads:
//! - a panic: an error ("exception" on the main thread, "thread" on another), with the stack of this code's frames,
//!   written at once (the process may be about to end);
//! - an exit it didn't shut down for (killed, out of memory, a crash outside Rust): a "crash" error as it next starts;
//! - each wire op's handling: counted and timed (kind "op");
//! - the server's lock: how long each place that takes it waited for it and held it (kind "function");
//! - while line profiling's on: where this code spends its CPU, sampled, as profile rows every PROFILE_S.
//!
//! A released build carries no line tables (macOS leaves them in the build's object files, Linux's are stripped), but
//! its symbol table names every function: a frame there is its function alone (BaudeInternal#821).

use std::{
    collections::HashMap,
    mem::ManuallyDrop,
    ops::{Deref, DerefMut},
    panic::Location,
    path::{Path, PathBuf},
    sync::{Arc, LockResult, Mutex, MutexGuard, Once, PoisonError, Weak},
    time::{Duration, Instant},
};

use baude_wire::types as wire;
use tokio::runtime::{EnterGuard, Handle};

use crate::{server::Server, telemetry::Telemetry};

/// How often what's sampled is kept as a profile row.
const PROFILE_S: u64 = 30;
/// Samples a second while profiling.
const PROFILE_HZ: i32 = 99;
const STACK_MAX: usize = 20;
const LINES_MAX: usize = 200;
/// How long a panic waits for its error to be written before it carries on unwinding.
const PANIC_WRITE_S: u64 = 2;

static TELEMETRY: Mutex<Weak<Telemetry>> = Mutex::new(Weak::new());

/// The host's telemetry, told of the panics, ops and lock times from here on.
pub(crate) fn attach(t: &Arc<Telemetry>) {
    *TELEMETRY.lock().unwrap_or_else(PoisonError::into_inner) = Arc::downgrade(t);
    install_panic_hook();
}

fn telemetry() -> Option<Arc<Telemetry>> {
    TELEMETRY.lock().ok()?.upgrade()
}

// ---- where code is

/// The repository's root (rust/'s folder), as this build saw it: frames in files under it, not in rust/vendor, are
/// this code's.
fn root() -> &'static Path {
    Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
}

/// A frame's file as the Telemetry page shows it (relative to the checkout), if it's
/// this code's.
fn ours(file: &Path) -> Option<String> {
    // (as the build named it, and through its symlinks: on Windows only the first, the other starting with \\?\)
    static ROOTS: std::sync::OnceLock<Vec<PathBuf>> = std::sync::OnceLock::new();
    let roots = ROOTS.get_or_init(|| std::iter::once(lexical(root())).chain(std::fs::canonicalize(root())).collect());
    // (its . and .. taken as they read: a crate's ../vendor is the vendored code's, whether it's there or not)
    let file = &lexical(file);
    let rel = roots.iter().find_map(|root| file.strip_prefix(root).ok()).or_else(|| {
        // (a path the compiler gave relative to the workspace: rust/'s own crates)
        // (on Windows one with a root and no drive, std's /rustc/…, isn't absolute)
        (!file.has_root()).then_some(file)
    })?;
    let shown = rel.to_string_lossy().replace('\\', "/");
    let shown = if !file.has_root() {
        format!("rust/{shown}")
    } else {
        shown
    };
    (shown.starts_with("rust/") && !shown.starts_with("rust/vendor/")).then_some(shown)
}

/// A path with its . and .. parts taken as they read (not through the filesystem: it needn't be there).
fn lexical(path: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// A function's name without its hash (as backtrace and pprof demangle it) or what it was made with: `f::<A>` and
/// `f::<B>` are one function, and so are `f<A>` and `f<B>`, as Windows' debug information writes them.
fn function(name: &str) -> String {
    let name = match name.rfind("::h") {
        Some(i) if name[i + 3..].chars().all(|c| c.is_ascii_hexdigit()) && name.len() - i == 19 => &name[..i],
        _ => name,
    };
    let mut out = String::new();
    let mut rest = name;
    while let Some(i) = rest.find("::<") {
        out.push_str(&rest[..i]);
        rest = &rest[i + 2 + bracketed(&rest[i + 2..])..];
    }
    out.push_str(rest);
    // (a <> it starts with is what it's a function of: kept)
    let own = if out.starts_with('<') { bracketed(&out) } else { 0 };
    while let Some(i) = out[own..].find('<').map(|i| own + i) {
        out.replace_range(i..i + bracketed(&out[i..]), "");
    }
    out
}

/// How long the <> that text starts with is, what's in it and all (all of the text, if it isn't closed).
fn bracketed(text: &str) -> usize {
    let mut depth = 0;
    for (i, c) in text.char_indices() {
        match c {
            '<' => depth += 1,
            '>' if !text[..i].ends_with('-') => depth -= 1, // (not a -> of a fn type)
            _ => {}
        }
        if depth == 0 {
            return i + c.len_utf8();
        }
    }
    text.len()
}

/// Whether a function is this code's, by its name alone: its crate is one of rust/'s (its own, its type's or its
/// trait's: `<daemon_core::server::Server>::op`, `<alloc::vec::Vec<u8> as baude_wire::Told>::tell`).
fn our_function(name: &str) -> bool {
    let crate_is_ours = |path: &str| {
        let path = path.trim_start_matches(['<', '&', '*', '(', '[']);
        let path = ["mut ", "const ", "dyn "].iter().fold(path, |p, word| p.strip_prefix(word).unwrap_or(p));
        path.split_once("::").is_some_and(|(krate, _)| krate == "daemon_core" || krate.starts_with("baude_"))
    };
    crate_is_ours(name) || of_trait(name).is_some_and(crate_is_ours)
}

/// The trait of `<type as trait>::function`, its name on: the ` as ` that's in no type's own <>.
fn of_trait(name: &str) -> Option<&str> {
    let whole = name.strip_prefix('<').map(|_| &name[1..bracketed(name)])?;
    let mut at = 0;
    while let Some(i) = whole[at..].find(['<', ' ']).map(|i| at + i) {
        if let Some(of) = whole[i..].strip_prefix(" as ") {
            return Some(of);
        }
        at = i + if whole[i..].starts_with('<') { bracketed(&whole[i..]) } else { 1 };
    }
    None
}

/// A frame of this code's: its file and line where the build says them, and its function.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct Frame {
    at: Option<(String, u32)>,
    function: String,
}

/// Whether a name with no line, found for the code at an address, is that function's own (named: where what it names
/// starts). A released Windows build's names are its public ones: one that isn't there gets the name before it.
fn is_its_name(at: usize, named: Option<*mut std::ffi::c_void>) -> bool {
    #[cfg(all(windows, target_arch = "x86_64"))]
    return named.is_some_and(|named| match crate::winsample::function_start(at) {
        Some(start) => named as usize == start,
        // (one the table hasn't got: at least not the name of one it has)
        None => crate::winsample::function_start(named as usize).is_none(),
    });
    #[cfg(not(all(windows, target_arch = "x86_64")))]
    {
        let _ = (at, named);
        true
    }
}

impl Frame {
    /// None: not this code's. One with no file or line is by its function's name.
    fn of(file: Option<&Path>, line: Option<u32>, name: &str) -> Option<Self> {
        let function = function(name);
        match (file, line) {
            (Some(file), Some(line)) => Some(Self { at: Some((ours(file)?, line)), function }),
            _ => our_function(&function).then_some(Self { at: None, function }),
        }
    }
}

/// As an error's stack has it: "file:line function", or the function alone.
impl std::fmt::Display for Frame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some((file, line)) = &self.at {
            write!(f, "{file}:{line} ")?;
        }
        f.write_str(&self.function)
    }
}

/// This code's frames of the current stack, outermost first.
fn stack() -> Vec<Frame> {
    let mut out = Vec::new();
    for frame in backtrace::Backtrace::new_unresolved().frames() {
        out.extend(frames_at(frame.ip()).into_iter().filter(|f| !f.function.starts_with("daemon_core::ownwatch::")));
    }
    out.reverse();
    out
}

/// This code's frames at a return address, the innermost first (more than one where functions are inlined).
fn frames_at(at: *mut std::ffi::c_void) -> Vec<Frame> {
    let mut out = vec![];
    backtrace::resolve(at, |sym| {
        // (on Windows it looks two bytes before a return address, for the call before it)
        if sym.lineno().is_none() && !is_its_name((at as usize).saturating_sub(2), sym.addr()) {
            return;
        }
        let name = sym.name().map(|n| format!("{n:#}")).unwrap_or_default();
        #[cfg(all(windows, target_arch = "x86_64"))]
        let name = match (sym.name(), sym.lineno(), sym.addr()) {
            // SAFETY: this is backtrace::resolve's callback.
            (Some(cut), None, Some(start)) if cut.as_bytes().len() >= 256 => unsafe { crate::winsample::whole_name(start as usize) }
                .map_or(name, |whole| format!("{:#}", backtrace::SymbolName::new(whole.as_bytes()))),
            _ => name,
        };
        out.extend(Frame::of(sym.filename(), sym.lineno(), &name));
    });
    out
}

// ---- panics

fn install_panic_hook() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            before(info);
            if std::thread::current().name() == Some("telemetry-panic") {
                return; // (writing one failed: not written again, or each would start another)
            }
            let err = panic_error(info);
            // (written from another thread, waited for a while: one that holds telemetry's locks can't block here)
            let (tx, rx) = std::sync::mpsc::channel();
            let wrote = std::thread::Builder::new()
                .name("telemetry-panic".into())
                .spawn(move || {
                    if let Some(t) = telemetry() {
                        t.note(err);
                        t.flush_errors();
                    }
                    let _ = tx.send(());
                });
            if wrote.is_ok() {
                let _ = rx.recv_timeout(Duration::from_secs(PANIC_WRITE_S));
            }
        }));
    });
}

fn panic_error(info: &std::panic::PanicHookInfo<'_>) -> wire::TelemetryError {
    let payload = info.payload();
    let message = payload
        .downcast_ref::<&str>()
        .map(|s| (*s).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "panic".to_owned());
    let (kind, kind_name) = if std::thread::current().name() == Some("main") {
        (wire::TelemetryErrorKind::Exception, "exception")
    } else {
        (wire::TelemetryErrorKind::Thread, "thread")
    };
    let frames = stack();
    // (where it panicked: the place it names if that's this code's, else the innermost of this code's frames)
    let place = info.location().and_then(|l| ours(Path::new(l.file())).map(|f| (f, l.line())));
    let at = match place {
        Some((file, line)) => {
            // (its function: the innermost in that file, or the innermost at all in a build that doesn't say files)
            let function = frames
                .iter()
                .rev()
                .find(|f| f.at.as_ref().is_none_or(|(of, _)| *of == file))
                .map(|f| f.function.clone())
                .unwrap_or_default();
            Some(Frame { at: Some((file, line)), function })
        }
        None => frames.last().cloned(),
    };
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_owned();
    let fingerprint = match &at {
        Some(Frame { at: Some((file, _)), function }) => format!("{kind_name}:panic@{file}:{function}"),
        Some(Frame { at: None, function }) => format!("{kind_name}:panic@{function}"),
        None => format!("{kind_name}:panic"),
    };
    let mut err = crate::telemetry::own_error(kind, "panic", format!("{message} (thread {thread})"), fingerprint);
    err.stack = Some(
        frames
            .iter()
            .rev()
            .take(STACK_MAX)
            .rev()
            .map(Frame::to_string)
            .collect(),
    );
    let (place, function) = at.map_or((None, None), |f| (f.at, Some(f.function)));
    let (file, line) = place.unzip();
    err.file = Some(file);
    err.line = Some(line.map(|l| i64::from(l).into()));
    err.function = Some(function);
    err
}

// ---- an exit it didn't shut down for

fn running_file(state_dir: &Path) -> PathBuf {
    state_dir.join("telemetry").join("running.json")
}

/// running.json: the host that's running (its pid) and since when.
#[derive(serde::Serialize, serde::Deserialize)]
struct Running {
    #[serde(default)]
    pid: u64,
    #[serde(default)]
    at: Option<f64>,
}

fn running(file: &Path) -> Option<Running> {
    serde_json::from_slice(&std::fs::read(file).ok()?).ok()
}

/// The host started: a crash kept if the last one here didn't shut down; this one marked running.
pub(crate) fn started(t: &Telemetry, state_dir: &Path) {
    let file = running_file(state_dir);
    // (any marker left is a last run's: a restart execs with the same pid, but its stop took the marker away)
    if let Some(was) = running(&file) {
        let pid = was.pid;
        let since = was.at.map_or_else(String::new, |at| {
            jiff::Timestamp::from_millisecond((at * 1000.0) as i64)
                .map(|t| format!(", running since {t}"))
                .unwrap_or_default()
        });
        t.note(crate::telemetry::own_error(
            wire::TelemetryErrorKind::Crash,
            "exit",
            format!("the host (pid {pid}{since}) stopped without shutting down: killed, out of memory, or a crash outside its own code"),
            "crash:exit".into(),
        ));
    }
    let body = Running { pid: u64::from(std::process::id()), at: Some(crate::state::now()) };
    let _ = crate::state::mkdir(&file.with_file_name("")).and_then(|()| {
        crate::state::write_atomic(&file, &serde_json::to_vec(&body).map_err(std::io::Error::other)?)
    });
}

/// The host shut down as it should: nothing to keep as a crash next time.
pub(crate) fn stopped(state_dir: &Path) {
    let file = running_file(state_dir);
    if running(&file).is_some_and(|w| w.pid == u64::from(std::process::id())) {
        let _ = std::fs::remove_file(file);
    }
}

// ---- ops

/// A wire op handled, in seconds (ping isn't counted).
pub(crate) fn op(name: &str, seconds: f64) {
    if name != "ping"
        && let Some(t) = telemetry()
    {
        let name: String = name.chars().take(64).collect();
        t.count(wire::TelemetryCountKind::Op, &name, seconds);
    }
}

// ---- the server's lock

/// The server's state behind its lock, timed: how long each place that takes it waits and holds it.
/// It's held with the host's runtime entered: what's done to the server starts agents and tasks, which need one, and
/// threads of no runtime's take it too (a wait's: waits.rs, a sign-in's: accounts.rs).
pub(crate) struct ServerLock {
    server: Mutex<Server>,
    runtime: Option<Handle>,
    /// What never changes while the host runs, and what's published for readers: read without the lock.
    pub fixed: Fixed,
}

/// What's settled as the host starts and never put in another's place: the Server's own fields of the same names, for
/// what needs only these. (An area with state of its own changes within it.)
pub(crate) struct Fixed {
    pub id: String,
    pub name: String,
    pub dir: PathBuf,
    pub checkout: PathBuf,
    pub deciders: Arc<crate::deciders::Deciders>,
    /// (its own state in it, kept apart from the lock's)
    pub shared: Arc<crate::shared::Shared>,
    /// (their own state in it, kept apart from the lock's)
    pub terminals: Arc<crate::terminal::Terminals>,
    /// (its own state in it, kept apart from the lock's: as those below)
    pub mesh: Arc<crate::mesh::Meshed>,
    pub tunnels: Arc<crate::tunnels::Tunnels>,
    pub phones: Arc<crate::phones::Phones>,
    pub panes: Arc<crate::emission::Watches>,
    /// What anything may say or read of the host at any time: Info to be made again, the host going.
    pub info_dirty: Arc<crate::flag::Flag>,
    pub stopped: Arc<crate::flag::Flag>,
    pub claude_lookup: Arc<tokio::sync::Notify>,
    pub deleting: Arc<crate::server::Deleting>,
    /// (its own state in it, kept apart from the lock's)
    pub ahead: Arc<crate::server::Ahead>,
    /// peek's, by chat: shared by every head that asks within PEEK_FRESH, one fetch at a time (sessions::peek_cached).
    pub peeked: Mutex<HashMap<String, crate::sessions::Peeked>>,
    /// The chats, as they were when the lock was last let go of.
    pub chats: crate::chats::Chats,
    /// The Inbox's asks, as they were then or when a change to one was last told.
    pub asks: Arc<crate::asks::Published>,
    /// The Bots' tasks and their runs, as they were when the lock was last let go of: those opened since the host started.
    pub tasks: Arc<crate::tasks::Published>,
}

/// The host's runtime entered, on a thread that's in none (its own threads are in it already).
fn entered(runtime: Option<&Handle>) -> Option<EnterGuard<'_>> {
    runtime.filter(|_| Handle::try_current().is_err()).map(Handle::enter)
}

/// Per place and wait (false) or hold (true): count, seconds, longest.
type LockTimes = HashMap<(&'static Location<'static>, bool), (i64, f64, f64)>;
static LOCK_TIMES: Mutex<Option<LockTimes>> = Mutex::new(None);

fn lock_time(at: &'static Location<'static>, held: bool, d: Duration) {
    let s = d.as_secs_f64();
    let mut times = LOCK_TIMES.lock().unwrap_or_else(PoisonError::into_inner);
    let got = times
        .get_or_insert_with(HashMap::new)
        .entry((at, held))
        .or_insert((0, 0.0, 0.0));
    got.0 += 1;
    got.1 += s;
    got.2 = got.2.max(s);
}

/// The lock times since last taken, as counts: (kind, name, (count, seconds, longest)); two places on one line
/// (columns apart) added up.
pub(crate) fn take_lock_times() -> Vec<(wire::TelemetryCountKind, String, (i64, f64, f64))> {
    let times = LOCK_TIMES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .unwrap_or_default();
    let mut by_name: Vec<(wire::TelemetryCountKind, String, (i64, f64, f64))> = Vec::new();
    for ((at, held), (c, s, m)) in times {
        let what = if held { "held" } else { "waited for" };
        let file = ours(Path::new(at.file())).unwrap_or_else(|| at.file().to_owned());
        let name = format!("server lock {what} at {file}:{}", at.line());
        match by_name.iter_mut().find(|(_, n, _)| *n == name) {
            Some((_, _, got)) => *got = (got.0 + c, got.1 + s, got.2.max(m)),
            None => by_name.push((wire::TelemetryCountKind::Function, name, (c, s, m))),
        }
    }
    by_name
}

impl ServerLock {
    /// Made on the host's runtime, the one entered as it's held.
    pub(crate) fn new(server: Server) -> Self {
        let fixed = Fixed {
            id: server.id().to_owned(),
            name: server.name().to_owned(),
            dir: server.dir.clone(),
            checkout: server.checkout.clone(),
            deciders: server.deciders.clone(),
            shared: server.shared.clone(),
            terminals: server.terminals.clone(),
            mesh: server.mesh.clone(),
            tunnels: server.mesh.state().tunnels.clone(),
            phones: server.phones.clone(),
            panes: server.panes.clone(),
            info_dirty: server.info_dirty.clone(),
            stopped: server.stopped.clone(),
            claude_lookup: server.setup.claude_lookup.clone(),
            deleting: server.deleting.clone(),
            ahead: server.ahead.clone(),
            peeked: Mutex::default(),
            chats: Default::default(),
            asks: server.inbox.asks.published.clone(),
            tasks: server.tasks.published.clone(),
        };
        fixed.chats.publish(&server.sessions);
        server.inbox.asks.publish();
        Self { server: Mutex::new(server), runtime: Handle::try_current().ok(), fixed }
    }

    /// The server, as Mutex::lock; its wait and hold kept once it's let go of.
    #[track_caller]
    pub(crate) fn lock(&self) -> LockResult<Held<'_>> {
        let at = Location::caller();
        let began = Instant::now();
        let got = self.server.lock();
        let now = Instant::now();
        let held = |guard| Held {
            guard: ManuallyDrop::new(guard),
            chats: &self.fixed.chats,
            at,
            waited: now - began,
            since: now,
            _runtime: entered(self.runtime.as_ref()),
        };
        match got {
            Ok(g) => Ok(held(g)),
            Err(p) => Err(PoisonError::new(held(p.into_inner()))),
        }
    }
}

/// The server, held; its wait and hold kept as it's let go of.
pub(crate) struct Held<'a> {
    guard: ManuallyDrop<MutexGuard<'a, Server>>,
    chats: &'a crate::chats::Chats,
    at: &'static Location<'static>,
    waited: Duration,
    since: Instant,
    _runtime: Option<EnterGuard<'a>>,
}

impl Deref for Held<'_> {
    type Target = Server;
    fn deref(&self) -> &Server {
        &self.guard
    }
}

impl DerefMut for Held<'_> {
    fn deref_mut(&mut self) -> &mut Server {
        &mut self.guard
    }
}

impl Drop for Held<'_> {
    fn drop(&mut self) {
        // (while it's held: whoever holds it next publishes over this, never the other way round)
        self.chats.publish(&self.guard.sessions);
        self.guard.inbox.asks.publish();
        crate::tasks::publish_stores(&self.guard.tasks);
        let held = self.since.elapsed();
        // SAFETY: the guard is dropped once, here, and never used after.
        unsafe { ManuallyDrop::drop(&mut self.guard) };
        // (kept with the server let go of: nothing added to its hold, nothing waits on LOCK_TIMES under it)
        lock_time(self.at, false, self.waited);
        lock_time(self.at, true, held);
    }
}

// ---- profiling

/// This process being sampled, until it's dropped: pprof on Unix (its timer's SIGPROF), winsample on Windows.
#[cfg(unix)]
struct Sampling(pprof::ProfilerGuard<'static>);
#[cfg(all(windows, target_arch = "x86_64"))]
struct Sampling(crate::winsample::Sampler);
#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
struct Sampling;

#[cfg(unix)]
impl Sampling {
    fn start() -> Option<Self> {
        pprof::ProfilerGuardBuilder::default()
            .frequency(PROFILE_HZ)
            .blocklist(&[
                // (not sampled inside the allocator, loader or threads: Linux's, then macOS's)
                "libc",
                "libgcc",
                "pthread",
                "vdso",
                "libsystem_malloc",
                "libsystem_pthread",
                "libsystem_kernel",
                "libdyld",
                "dyld",
            ])
            .build()
            .ok()
            .map(Self)
    }

    /// The samples so far: each its frames of this code's, and how many were the same.
    fn samples(&self) -> Vec<(Vec<Frame>, i64)> {
        let Ok(report) = self.0.report().build() else { return vec![] };
        let ours = |frames: &pprof::Frames| {
            let symbols = frames.frames.iter().flatten();
            symbols.filter_map(|sym| Frame::of(sym.filename.as_deref(), sym.lineno, &sym.name())).collect()
        };
        report.data.iter().map(|(frames, count)| (ours(frames), *count as i64)).collect()
    }
}

#[cfg(all(windows, target_arch = "x86_64"))]
impl Sampling {
    fn start() -> Option<Self> {
        crate::winsample::Sampler::start(PROFILE_HZ).map(Self)
    }

    /// The samples so far: each its frames of this code's, and how many were the same.
    fn samples(&self) -> Vec<(Vec<Frame>, i64)> {
        // (each address looked up once: most stacks share most of theirs)
        let mut known: HashMap<usize, Vec<Frame>> = HashMap::new();
        let mut ours = |at: usize| known.entry(at).or_insert_with(|| frames_at(at as *mut std::ffi::c_void)).clone();
        self.0.samples().into_iter().map(|(stack, n)| (stack.into_iter().flat_map(&mut ours).collect(), n)).collect()
    }
}

#[cfg(not(any(unix, all(windows, target_arch = "x86_64"))))]
impl Sampling {
    fn start() -> Option<Self> {
        None
    }

    fn samples(&self) -> Vec<(Vec<Frame>, i64)> {
        vec![]
    }
}

type Profiler = (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>);
static PROFILER: Mutex<Option<Profiler>> = Mutex::new(None);

/// While telemetry and line profiling are on, this process sampled and kept as a profile row every PROFILE_S; a
/// thread of its own until the host stops (stop_profiling) or its telemetry's gone.
pub(crate) fn profile(t: &Arc<Telemetry>) {
    let weak = Arc::downgrade(t);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("telemetry-profile".into())
        .spawn(move || {
            let mut running: Option<(Sampling, f64)> = None;
            loop {
                let Some(t) = weak.upgrade() else { return };
                if !t.profiling_on() {
                    running = None;
                } else {
                    if let Some((sampling, from)) = running.take()
                        && let Some(row) = profile_row(sampling.samples(), from)
                    {
                        t.keep_profile(row);
                    }
                    running = Sampling::start().map(|s| (s, crate::state::now()));
                }
                drop(t);
                // (told to stop, or no one left to: the guard dropped with the thread, its timer off)
                if !matches!(
                    rx.recv_timeout(Duration::from_secs(PROFILE_S)),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
            }
        });
    if let Ok(thread) = thread {
        let was = PROFILER
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .replace((tx, thread));
        if let Some((tx, thread)) = was {
            let _ = tx.send(());
            let _ = thread.join();
        }
    }
}

/// The profiler stopped and, on Unix, its SIGPROF timer off, as the host stops: an interval timer outlives the exec
/// a restart or update makes, and SIGPROF's default action would kill the new process.
pub(crate) fn stop_profiling() {
    let got = PROFILER
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take();
    if let Some((tx, thread)) = got {
        let _ = tx.send(());
        let _ = thread.join();
    }
}

/// Samples (each its frames of this code's, and how many were the same) as a profile row: each line, or each function
/// where the build says no lines, once a sample, with what it called; by how many samples it was in (hits) and their
/// CPU time (seconds), the most time first.
fn profile_row(samples: Vec<(Vec<Frame>, i64)>, from: f64) -> Option<wire::TelemetryProfile> {
    let per_sample = 1.0 / f64::from(PROFILE_HZ);
    let mut lines: HashMap<Frame, i64> = HashMap::new();
    for (frames, count) in samples {
        for frame in frames.into_iter().collect::<std::collections::HashSet<_>>() {
            *lines.entry(frame).or_default() += count;
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut lines: Vec<_> = lines.into_iter().collect();
    lines.sort_by_key(|l| std::cmp::Reverse(l.1));
    lines.truncate(LINES_MAX);
    let number = crate::state::number;
    Some(wire::TelemetryProfile {
        at: number(crate::state::now()),
        from: number(from),
        app: wire::TelemetryProfileApp::Host,
        lines: lines
            .into_iter()
            .map(|(Frame { at, function }, hits)| {
                let (file, line) = at.unwrap_or_default(); // (none: "" and 0, as TelemetryLine says)
                wire::TelemetryLine {
                    file,
                    line: i64::from(line).into(),
                    function,
                    code: Some(None),
                    hits: hits.into(),
                    seconds: number((hits as f64 * per_sample * 1e6).round() / 1e6),
                }
            })
            .collect(),
        picked: Some(vec![]),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_come_off_function_names() {
        assert_eq!(
            function("daemon_core::server::dispatch::h0123456789abcdef"),
            "daemon_core::server::dispatch"
        );
        assert_eq!(
            function("daemon_core::server::dispatch"),
            "daemon_core::server::dispatch"
        );
    }

    #[test]
    fn what_a_function_was_made_with_comes_off_its_name() {
        for (made, name) in [
            ("daemon_core::server::send::<tokio::io::WriteHalf<u8>>::{closure#0}", "daemon_core::server::send::{closure#0}"),
            ("<daemon_core::telemetry::Telemetry>::rows::<baude_wire::Row>", "<daemon_core::telemetry::Telemetry>::rows"),
            ("<alloc::vec::Vec<u8> as baude_wire::Told>::tell", "<alloc::vec::Vec<u8> as baude_wire::Told>::tell"),
            ("daemon_core::each::<fn(u8) -> alloc::vec::Vec<u8>>", "daemon_core::each"),
            ("daemon_core::cut::<unclosed", "daemon_core::cut"),
            // (as Windows' debug information has them)
            ("daemon_core::telemetry::Telemetry::rows<baude_wire::types::TelemetryEvent>", "daemon_core::telemetry::Telemetry::rows"),
            ("daemon_core::server::send<tokio::io::WriteHalf<u8> >::closure$0", "daemon_core::server::send::closure$0"),
        ] {
            assert_eq!(function(made), name);
        }
    }

    #[test]
    fn only_this_codes_files_are_ours() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/server.rs");
        assert_eq!(
            ours(&here).as_deref(),
            Some("rust/daemon-core/src/server.rs")
        );
        assert_eq!(
            ours(Path::new("/rustc/abc/library/std/src/panicking.rs")),
            None
        );
        let vendored =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../vendor/xattr-0.2.3/src/lib.rs");
        assert_eq!(ours(&vendored), None);
        assert_eq!(
            ours(&std::fs::canonicalize(&vendored).unwrap_or(vendored)),
            None
        );
        assert_eq!(ours(Path::new("daemon-core/src/../src/server.rs")).as_deref(), Some("rust/daemon-core/src/server.rs"));
    }

    #[test]
    fn this_codes_functions_are_known_by_name() {
        for ours in [
            "daemon_core::server::dispatch",
            "baude_daemon::main::{closure#0}",
            "<daemon_core::server::Server>::dispatch",
            "<&mut daemon_core::pipe::Reader as std::io::Read>::read",
            "<alloc::vec::Vec<u8> as baude_wire::Told>::tell",
            "<fn(u8) -> alloc::vec::Vec<u8> as baude_wire::Told>::tell",
        ] {
            assert!(our_function(ours), "{ours}");
        }
        for others in [
            "",
            "main",
            "_pthread_start",
            "core::ptr::drop_in_place::<daemon_core::server::Server>",
            "<alloc::vec::Vec<baude_wire::types::Chat> as core::clone::Clone>::clone",
            "<tokio::runtime::Runtime>::block_on::<daemon_core::run::{closure#0}>",
            "<core::option::Option<<baude_wire::A as serde::B>::C> as serde::D>::e",
        ] {
            assert!(!our_function(others), "{others}");
        }
    }

    /// The daemon's crates are the ones our_function knows (its names are the workspace's to change).
    #[test]
    fn the_workspaces_crates_are_named_as_our_function_has_it() {
        let toml = std::fs::read_to_string(root().join("rust/daemon-core/Cargo.toml")).unwrap();
        let ours: Vec<_> = toml
            .lines()
            .filter(|l| l.contains("workspace = true"))
            .filter_map(|l| l.split(['.', ' ', '=']).next())
            .collect();
        let workspace = std::fs::read_to_string(root().join("rust/Cargo.toml")).unwrap();
        for name in ours.iter().filter(|n| workspace.contains(&format!("\n{n} = {{ path = "))) {
            assert!(our_function(&format!("{}::f", name.replace('-', "_"))), "{name}");
        }
    }

    /// BaudeInternal#821: a released build says no files or lines.
    #[test]
    fn a_frame_without_a_line_is_its_function() {
        let frame = Frame::of(None, None, "daemon_core::git::status").unwrap();
        assert_eq!(frame.to_string(), "daemon_core::git::status");
        assert_eq!(Frame::of(None, None, "tokio::runtime::park"), None);
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/git.rs");
        let lined = Frame::of(Some(&here), Some(7), "daemon_core::git::status").unwrap();
        assert_eq!(lined.to_string(), "rust/daemon-core/src/git.rs:7 daemon_core::git::status");
    }

    #[test]
    fn samples_without_lines_are_kept_by_function() {
        let f = |name: &str| Frame::of(None, None, name).unwrap();
        let (run, git, usage) = (f("daemon_core::run"), f("daemon_core::git::status"), f("daemon_core::usage::read"));
        // (one that calls itself is in its sample once)
        let samples = vec![(vec![git.clone(), git, run.clone()], 6), (vec![usage, run], 3)];
        let row = profile_row(samples, 1.0).unwrap();
        let got: Vec<_> = row.lines.iter().map(|l| (l.file.as_str(), l.function.as_str(), l.hits.as_i64().unwrap())).collect();
        assert_eq!(got, [("", "daemon_core::run", 9), ("", "daemon_core::git::status", 6), ("", "daemon_core::usage::read", 3)]);
        assert!(row.lines.iter().all(|l| l.line.as_i64() == Some(0)));
        assert!(profile_row(vec![], 1.0).is_none());
    }

    /// This process sampled as it works: its function's in the row, with its line if this build says lines, else by
    /// name. By itself (--ignored): the timer's signal is the whole process's, other tests' too.
    #[test]
    #[ignore = "run alone: it samples the whole process"]
    fn a_busy_function_is_in_the_profile() {
        #[inline(never)]
        fn busy_for_the_profile(until: Instant) -> u64 {
            let mut n = 0u64;
            // (few looks at the clock: that's the vdso's on Linux, where it isn't sampled)
            while Instant::now() < until {
                for _ in 0..100_000 {
                    n = std::hint::black_box(n.wrapping_mul(31).wrapping_add(7));
                }
            }
            n
        }
        let sampling = Sampling::start().unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        // (99 a second, if it had a processor to itself: longer on a busy machine)
        let (row, hits) = loop {
            std::hint::black_box(busy_for_the_profile(Instant::now() + Duration::from_secs(1)));
            let row = profile_row(sampling.samples(), 1.0).unwrap_or_default();
            let busy = row.lines.iter().filter(|l| l.function.ends_with("busy_for_the_profile"));
            let hits: i64 = busy.map(|l| l.hits.as_i64().unwrap()).sum();
            if hits > 60 || Instant::now() > end {
                break (row, hits);
            }
        };
        let busy: Vec<_> = row.lines.iter().filter(|l| l.function.ends_with("busy_for_the_profile")).collect();
        for l in &busy {
            println!("{}:{} {} {} hits", l.file, l.line.as_i64().unwrap(), l.function, l.hits.as_i64().unwrap());
        }
        assert!(hits > 60, "{:?}", row.lines);
        assert!(busy.iter().all(|l| l.file.is_empty() == (l.line.as_i64() == Some(0))));
        assert!(row.lines.iter().all(|l| l.file.is_empty() || l.file.starts_with("rust/")));
    }

    /// One that works 2 ms and waits 8 has its time where it works, not where it waits; its name's a long one.
    #[test]
    #[ignore = "run alone: it samples the whole process"]
    fn a_busy_function_that_mostly_waits_is_in_the_profile() {
        struct ATypeOfANameSoLongThatTheFunctionMadeWithItHasAMangledNameOfMoreThanTwoHundredAndFiftySixBytesWhichIsWhereTheLookupOfNamesOnWindowsCutsItOffSoThatItCannotBeDemangledUnlessItIsLookedUpAgainWithRoomForAllOfItAsTheProfilerDoes;
        #[inline(never)]
        fn busy_for_a_moment<T>() {
            let until = Instant::now() + Duration::from_millis(2);
            while Instant::now() < until {
                for _ in 0..1000 {
                    std::hint::black_box(size_of::<T>());
                }
            }
        }
        #[inline(never)]
        fn works_and_waits(until: Instant) {
            while Instant::now() < until {
                busy_for_a_moment::<ATypeOfANameSoLongThatTheFunctionMadeWithItHasAMangledNameOfMoreThanTwoHundredAndFiftySixBytesWhichIsWhereTheLookupOfNamesOnWindowsCutsItOffSoThatItCannotBeDemangledUnlessItIsLookedUpAgainWithRoomForAllOfItAsTheProfilerDoes>();
                std::thread::sleep(Duration::from_millis(8));
            }
        }
        let sampling = Sampling::start().unwrap();
        let end = Instant::now() + Duration::from_secs(60);
        let (all, busy) = loop {
            works_and_waits(Instant::now() + Duration::from_secs(1));
            let row = profile_row(sampling.samples(), 1.0).unwrap_or_default();
            // (a function has a row for each of its lines: at most as many hits as they add up to)
            let hits = |name: &str| -> i64 {
                row.lines.iter().filter(|l| l.function.ends_with(name)).map(|l| l.hits.as_i64().unwrap()).sum()
            };
            let (all, busy) = (hits("works_and_waits"), hits("busy_for_a_moment"));
            if all > 40 || Instant::now() > end {
                break (all, busy);
            }
        };
        println!("{busy} of {all} hits where it works");
        assert!(all > 40 && busy * 10 > all * 7, "{busy} of {all}");
    }

    /// The panic hook is global: the tests that set it or need it, one at a time.
    static HOOK: Mutex<()> = Mutex::new(());

    #[test]
    fn a_panic_is_an_error_with_where_it_was() {
        let _one = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let got = std::panic::catch_unwind(|| {
            let hook = std::panic::take_hook();
            let (tx, rx) = std::sync::mpsc::channel();
            // (this test's own panic: another test's, failing meanwhile, comes to the same hook)
            let own = std::thread::current().id();
            std::panic::set_hook(Box::new(move |info| {
                if std::thread::current().id() == own {
                    let _ = tx.send(panic_error(info));
                }
            }));
            let _ = std::panic::catch_unwind(|| panic!("boom 42"));
            std::panic::set_hook(hook);
            rx.recv().unwrap()
        })
        .unwrap();
        assert_eq!(got.r#type, "panic");
        assert!(got.message.starts_with("boom 42"));
        assert_eq!(got.file, Some(Some("rust/daemon-core/src/ownwatch.rs".into())));
        assert!(got.fingerprint.contains(":panic@rust/daemon-core/src/ownwatch.rs:"));
    }

    #[test]
    fn a_thread_that_panics_is_kept_in_errors_json_at_once() {
        let _one = HOOK.lock().unwrap_or_else(PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        let t = Telemetry::new(dir.path(), None);
        attach(&t);
        let _ = std::thread::Builder::new()
            .name("doomed".into())
            .spawn(|| panic!("worker gave up"))
            .unwrap()
            .join();
        let kept = crate::state::read_json(&dir.path().join("telemetry/errors.json")).unwrap();
        let got = kept["errors"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| {
                e["message"]
                    .as_str()
                    .is_some_and(|m| m.starts_with("worker gave up"))
            })
            .cloned()
            .unwrap();
        assert_eq!(got["kind"], "thread");
        assert_eq!(got["app"], "host");
        assert_eq!(got["type"], "panic");
        assert!(got["message"].as_str().unwrap().contains("(thread doomed)"));
        assert!(
            got["fingerprint"]
                .as_str()
                .unwrap()
                .starts_with("thread:panic@rust/daemon-core/src/ownwatch.rs:")
        );
    }

    #[test]
    fn an_exit_without_shutting_down_is_a_crash_next_start() {
        let dir = tempfile::tempdir().unwrap();
        let t = Telemetry::new(dir.path(), None);
        std::fs::create_dir_all(dir.path().join("telemetry")).unwrap();
        std::fs::write(
            running_file(dir.path()),
            r#"{"pid": 1, "at": 1796678849.0}"#,
        )
        .unwrap();
        started(&t, dir.path());
        t.flush_errors();
        let kept = crate::state::read_json(&dir.path().join("telemetry/errors.json")).unwrap();
        assert!(
            kept["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["kind"] == "crash" && e["fingerprint"] == "crash:exit")
        );
        stopped(dir.path());
        assert!(!running_file(dir.path()).exists());
    }

    /// A chat's agent started by a thread of no runtime's (a followed wait's answer sent it) once panicked there, the
    /// server's lock held: poisoned, and the host with it.
    #[cfg(unix)]
    #[test]
    fn a_thread_of_no_runtimes_starts_processes_on_the_hosts() {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let handle = rt.handle().clone();
        let ended = rt.block_on(async {
            assert!(entered(Some(&handle)).is_none()); // (in it already)
            let (tx, rx) = tokio::sync::oneshot::channel();
            let on = handle.clone();
            std::thread::spawn(move || {
                assert!(Handle::try_current().is_err());
                {
                    let _in = entered(Some(&on));
                    let mut child = tokio::process::Command::new("true").spawn().unwrap();
                    tokio::spawn(async move {
                        let _ = tx.send(child.wait().await.unwrap().success());
                    });
                }
                assert!(Handle::try_current().is_err());
            })
            .join()
            .unwrap();
            tokio::time::timeout(Duration::from_secs(10), rx).await
        });
        assert!(ended.unwrap().unwrap());
    }

    #[test]
    fn lock_times_are_counted_by_place() {
        let m = Mutex::new(());
        let at = Location::caller();
        drop(m.lock());
        lock_time(at, false, Duration::from_millis(3));
        lock_time(at, true, Duration::from_millis(5));
        let got = take_lock_times();
        assert!(got.iter().any(|(k, n, (c, _, _))| *k == wire::TelemetryCountKind::Function
            && n.starts_with("server lock held at ")
            && *c >= 1));
        assert!(
            got.iter()
                .any(|(_, n, _)| n.starts_with("server lock waited for at "))
        );
    }
}
