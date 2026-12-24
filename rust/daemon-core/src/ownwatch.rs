//! The host's telemetry of itself (BaudeInternal#617), kept in the rows the Telemetry page already reads:
//! - a panic: an error ("exception" on the main thread, "thread" on another), with the stack of this code's frames,
//!   written at once (the process may be about to end);
//! - an exit it didn't shut down for (killed, out of memory, a crash outside Rust): a "crash" error as it next starts;
//! - each wire op's handling: counted and timed (kind "op", as Python's serverrun counts them);
//! - the server's lock: how long each place that takes it waited for it and held it (kind "function");
//! - while line profiling's on (Unix): where this code spends its CPU, sampled, as profile rows every PROFILE_S.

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

/// How often what's sampled is kept as a profile row (telemetry.py's PROFILE_S).
#[cfg(unix)]
const PROFILE_S: u64 = 30;
/// Samples a second while profiling.
#[cfg(unix)]
const PROFILE_HZ: i32 = 99;
const STACK_MAX: usize = 20; // (errorbook.STACK_MAX)
const LINES_MAX: usize = 200; // (lineprofile.LINES_MAX)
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

/// A frame's file as the Telemetry page shows it (relative to the checkout, as lineprofile.shown_path), if it's
/// this code's.
fn ours(file: &Path) -> Option<String> {
    static ROOT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    let root =
        ROOT.get_or_init(|| std::fs::canonicalize(root()).unwrap_or_else(|_| lexical(root())));
    // (its . and .. taken as they read: a crate's ../vendor is the vendored code's, whether it's there or not)
    let file = &lexical(file);
    let rel = file.strip_prefix(root).ok().or_else(|| {
        // (a path the compiler gave relative to the workspace: rust/'s own crates)
        file.is_relative().then_some(file)
    })?;
    let shown = rel.to_string_lossy().replace('\\', "/");
    let shown = if file.is_relative() {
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

/// A function's name without its hash, as backtrace and pprof demangle it.
fn function(name: &str) -> String {
    match name.rfind("::h") {
        Some(i) if name[i + 3..].chars().all(|c| c.is_ascii_hexdigit()) && name.len() - i == 19 => {
            name[..i].to_owned()
        }
        _ => name.to_owned(),
    }
}

/// This code's frames of the current stack, outermost first: (file, line, function).
fn stack() -> Vec<(String, u32, String)> {
    let mut out = Vec::new();
    for frame in backtrace::Backtrace::new().frames() {
        for sym in frame.symbols() {
            let (Some(file), Some(line)) = (sym.filename(), sym.lineno()) else {
                continue;
            };
            if let Some(file) = ours(file) {
                let name = sym
                    .name()
                    .map(|n| function(&format!("{n:#}")))
                    .unwrap_or_default();
                if !name.starts_with("daemon_core::ownwatch::") {
                    out.push((file, line, name));
                }
            }
        }
    }
    out.reverse();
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
    let at = info
        .location()
        .and_then(|l| ours(Path::new(l.file())).map(|f| (f, l.line())))
        .map(|(file, line)| {
            let name = frames
                .iter()
                .rev()
                .find(|(f, _, _)| *f == file)
                .map(|(_, _, n)| n.clone());
            (file, line, name.unwrap_or_default())
        })
        .or_else(|| frames.last().cloned());
    let thread = std::thread::current()
        .name()
        .unwrap_or("unnamed")
        .to_owned();
    let fingerprint = match &at {
        Some((file, _, name)) => format!("{kind_name}:panic@{file}:{name}"),
        None => format!("{kind_name}:panic"),
    };
    let mut err = crate::telemetry::own_error(kind, "panic", format!("{message} (thread {thread})"), fingerprint);
    err.stack = Some(
        frames
            .iter()
            .rev()
            .take(STACK_MAX)
            .rev()
            .map(|(f, l, n)| format!("{f}:{l} {n}"))
            .collect(),
    );
    let (file, line, function) = match at {
        Some((file, line, name)) => (Some(file), Some(i64::from(line).into()), Some(name)),
        None => (None, None, None),
    };
    err.file = Some(file);
    err.line = Some(line);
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

/// A wire op handled, in seconds (ping isn't counted, as Python's isn't).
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
pub(crate) struct ServerLock(Mutex<Server>, Option<Handle>);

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
        Self(Mutex::new(server), Handle::try_current().ok())
    }

    /// The server, as Mutex::lock; its wait and hold kept once it's let go of.
    #[track_caller]
    pub(crate) fn lock(&self) -> LockResult<Held<'_>> {
        let at = Location::caller();
        let began = Instant::now();
        let got = self.0.lock();
        let now = Instant::now();
        let held = |guard| Held {
            guard: ManuallyDrop::new(guard),
            at,
            waited: now - began,
            since: now,
            _runtime: entered(self.1.as_ref()),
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
        let held = self.since.elapsed();
        // SAFETY: the guard is dropped once, here, and never used after.
        unsafe { ManuallyDrop::drop(&mut self.guard) };
        // (kept with the server let go of: nothing added to its hold, nothing waits on LOCK_TIMES under it)
        lock_time(self.at, false, self.waited);
        lock_time(self.at, true, held);
    }
}

// ---- profiling

#[cfg(unix)]
type Profiler = (std::sync::mpsc::Sender<()>, std::thread::JoinHandle<()>);
#[cfg(unix)]
static PROFILER: Mutex<Option<Profiler>> = Mutex::new(None);

/// While telemetry and line profiling are on, this process sampled and kept as a profile row every PROFILE_S; a
/// thread of its own until the host stops (stop_profiling) or its telemetry's gone.
#[cfg(unix)]
pub(crate) fn profile(t: &Arc<Telemetry>) {
    let weak = Arc::downgrade(t);
    let (tx, rx) = std::sync::mpsc::channel::<()>();
    let thread = std::thread::Builder::new()
        .name("telemetry-profile".into())
        .spawn(move || {
            let mut running: Option<(pprof::ProfilerGuard<'static>, f64)> = None;
            loop {
                let Some(t) = weak.upgrade() else { return };
                if !t.profiling_on() {
                    running = None;
                } else {
                    if let Some((guard, from)) = running.take()
                        && let Some(row) = profile_row(&guard, from)
                    {
                        t.keep_profile(row);
                    }
                    running = pprof::ProfilerGuardBuilder::default()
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
                        .map(|g| (g, crate::state::now()));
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

/// The profiler stopped and its SIGPROF timer off, as the host stops: an interval timer outlives the exec a restart
/// or update makes, and SIGPROF's default action would kill the new process.
#[cfg(unix)]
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

#[cfg(not(unix))]
pub(crate) fn profile(_t: &Arc<Telemetry>) {}

#[cfg(not(unix))]
pub(crate) fn stop_profiling() {}

/// The samples since from as a profile row: each line of this code's (once a sample, with what it called), by how
/// many samples it was in (hits) and their CPU time (seconds); the most time first.
#[cfg(unix)]
fn profile_row(guard: &pprof::ProfilerGuard<'_>, from: f64) -> Option<baude_wire::types::TelemetryProfile> {
    let report = guard.report().build().ok()?;
    let per_sample = 1.0 / f64::from(PROFILE_HZ);
    let mut lines: HashMap<(String, u32, String), i64> = HashMap::new();
    for (frames, count) in &report.data {
        let mut seen = std::collections::HashSet::new();
        for sym in frames.frames.iter().flatten() {
            let (Some(file), Some(line)) = (sym.filename.as_deref(), sym.lineno) else {
                continue;
            };
            let Some(file) = ours(file) else { continue };
            let key = (file, line, function(&sym.name()));
            if seen.insert(key.clone()) {
                *lines.entry(key).or_default() += *count as i64;
            }
        }
    }
    if lines.is_empty() {
        return None;
    }
    let mut lines: Vec<_> = lines.into_iter().collect();
    lines.sort_by_key(|l| std::cmp::Reverse(l.1));
    lines.truncate(LINES_MAX);
    use baude_wire::types as wire;
    let number = crate::state::number;
    Some(wire::TelemetryProfile {
        at: number(crate::state::now()),
        from: number(from),
        app: wire::TelemetryProfileApp::Host,
        lines: lines
            .into_iter()
            .map(|((file, line, function), hits)| wire::TelemetryLine {
                file,
                line: i64::from(line).into(),
                function,
                code: Some(None),
                hits: hits.into(),
                seconds: number((hits as f64 * per_sample * 1e6).round() / 1e6),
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
