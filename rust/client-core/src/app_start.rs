//! A new version's first start, watched by the version it takes over from, as the daemon's updates are (daemon-core
//! release.rs): one that crashes before it's been up for CONFIRM_S is put back to the one before, which starts again
//! with every window and draft it had, and isn't gone for again unless someone asks (BaudeInternal#720). Until it's
//! confirmed the commands in ~/.local/bin, and so the launchers, go on running the version that works.
//!
//! On Unix a restart replaces the process (exec), so its watcher is a child it starts just before (the outgoing
//! version's own program, with WATCH); elsewhere the new version is a process of its own: the outgoing one waits for
//! it to come up before it goes, and leaves the same watcher behind.

use std::{
    ffi::OsString,
    io,
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    time::Duration,
};

use serde::{Deserialize, Serialize};

use crate::app_update::{self as update, App, Installed};

/// How long a new version is up before it's kept.
pub const CONFIRM_S: u64 = 10;
/// How long its window's been open, its loop still answering, when it's said to have come up.
pub const UP_MS: u64 = 1000;
/// How long the outgoing version waits for it to come up, where they're two processes; still not up, it's ended.
#[cfg(not(unix))]
const UP_WITHIN: Duration = Duration::from_secs(30);
/// How long another program started in this one's place is looked at for ending at once, where they're two processes.
#[cfg(not(unix))]
const STAYS: Duration = Duration::from_secs(2);
/// Starts of a version that ended with nobody told how (the machine went down, its watcher with it), before it's left.
const TRIES: u32 = 2;
/// A start this recent may be going on still.
const RECENT_S: i64 = 60;

/// The watcher's first argument: then the version's code, the process it's in, and the app's own arguments.
const WATCH: &str = "--watch-update";
/// Told to a new version and its watcher: which of the starts written down is theirs (the outgoing process's id), as
/// several of the app can be going at once.
const START: &str = "BAUDE_NEW_VERSION_START";

/// How new versions' starts have gone here (starts.json, beside installed.json).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
struct Starts {
    /// The last version that was up for CONFIRM_S: what a crashed one is put back to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    good: Option<Installed>,
    /// The versions being started, each till it's confirmed or put back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    trying: Vec<Trying>,
    /// Those that didn't come up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    failed: Vec<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
struct Trying {
    code: u64,
    /// The process that started it (START).
    by: u32,
    /// When it was last started (seconds since 1970), and how many times it has been.
    at: i64,
    tries: u32,
    /// Its window opened and its loop answering.
    #[serde(default)]
    up: bool,
}

fn starts_file(app: App) -> PathBuf {
    app.folder().join("starts.json")
}

fn read(app: App) -> Starts {
    std::fs::read(starts_file(app)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Changed, one process at a time.
fn change<T>(app: App, change: impl FnOnce(&mut Starts) -> T) -> io::Result<T> {
    std::fs::create_dir_all(app.folder())?;
    let lock = std::fs::File::create(app.folder().join("starts.lock"))?;
    lock.lock()?;
    let was = read(app);
    let mut starts = was.clone();
    let out = change(&mut starts);
    if starts != was {
        crate::files::write_atomic(&starts_file(app), &serde_json::to_vec_pretty(&starts)?).map_err(io::Error::other)?;
    }
    Ok(out)
}

impl Starts {
    fn start(&mut self, code: u64, by: u32) -> Option<&mut Trying> {
        self.trying.iter_mut().find(|t| t.code == code && t.by == by)
    }

    /// That start over: whether it was going on.
    fn over(&mut self, code: u64, by: u32) -> bool {
        let n = self.trying.len();
        self.trying.retain(|t| t.code != code || t.by != by);
        self.trying.len() < n
    }
}

/// Which start this process is, if it's a new version's (or its watcher).
fn this_start() -> u32 {
    std::env::var(START).ok().and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// Whether that version didn't come up here.
pub fn failed(app: App, code: u64) -> bool {
    read(app).failed.contains(&code)
}

/// The last version that was up long enough to keep, which no update lets go of.
pub fn good(app: App) -> Option<u64> {
    read(app).good.map(|g| g.version_code)
}

/// Whether this process is a new version not confirmed yet.
pub fn unconfirmed(app: App) -> bool {
    let running = update::running_code(app);
    running > 0 && read(app).start(running, this_start()).is_some()
}

/// This process's window is open and its loop answers.
pub fn up(app: App) {
    up_as(app, update::running_code(app), this_start());
}

fn up_as(app: App, running: u64, by: u32) {
    let _ = change(app, |starts| {
        if let Some(trying) = starts.start(running, by) {
            trying.up = true;
        }
    });
}

/// This process has been up for CONFIRM_S, or ends because it was asked to: the version to keep. The commands run it
/// from here on, if it's a new one.
pub fn confirm(app: App) {
    if confirm_as(app, update::running_code(app), this_start())
        && let Err(e) = crate::app_list::refresh_bins()
    {
        eprintln!("baude: the commands in ~/.local/bin weren't written: {e}");
    }
}

fn confirm_as(app: App, running: u64, by: u32) -> bool {
    if running == 0 {
        return false;
    }
    let this = installed_as(app, running);
    let new = change(app, |starts| {
        // (another process still on an older one doesn't make that the last good)
        if starts.good.as_ref().is_none_or(|g| g.version_code < running || !update::has(app, g.version_code)) {
            starts.good = Some(this.clone());
        }
        let new = starts.over(running, by);
        if new {
            starts.failed.retain(|code| *code != running);
        }
        new
    })
    .unwrap_or(false);
    // (put back meanwhile, as it crashed in another process: it works after all)
    if new && update::installed(app).is_none_or(|i| i.version_code < running) {
        let _ = update::write_installed(app, &this);
    }
    new
}

/// What's known of an installed version by its code.
fn installed_as(app: App, code: u64) -> Installed {
    update::installed(app)
        .filter(|i| i.version_code == code)
        .unwrap_or_else(|| Installed { version_code: code, version_name: update::release_name(code), ..Default::default() })
}

/// A version is about to be started for the first time.
fn begin(app: App, code: u64, by: u32) -> io::Result<()> {
    let now = update::now_s();
    change(app, |starts| {
        let tries = starts.cut_off(code, now) + 1;
        starts.trying.retain(|t| recent(t, now) && t.by != by);
        starts.trying.push(Trying { code, by, at: now, tries, up: false });
    })
}

/// Whether a start may be going on still.
fn recent(t: &Trying, now: i64) -> bool {
    (0..RECENT_S).contains(&(now - t.at))
}

impl Starts {
    /// How many starts of a version were cut off, nobody told how they went.
    fn cut_off(&self, code: u64, now: i64) -> u32 {
        self.trying.iter().filter(|t| t.code == code && !recent(t, now)).map(|t| t.tries).max().unwrap_or(0)
    }
}

/// It was never started after all.
fn never_began(app: App, code: u64, by: u32) {
    let _ = change(app, |starts| starts.over(code, by));
}

/// A version that didn't come up: not gone for again, and the one before (the last confirmed, else running, the one
/// watching it) named the installed one again.
fn put_back(app: App, code: u64, by: u32, running: u64) -> io::Result<()> {
    let good = change(app, |starts| {
        starts.over(code, by);
        if !starts.failed.contains(&code) {
            starts.failed.push(code);
        }
        starts.good.clone()
    })?;
    let back = good
        .filter(|g| g.version_code != code && update::has(app, g.version_code))
        .or_else(|| (running > 0 && running != code).then(|| installed_as(app, running)));
    // (the restart never got onto it: nothing to check when the one before is up)
    update::forget_update_intent(app);
    match (update::installed(app), back) {
        // (another put in place since: left)
        (Some(now), _) if now.version_code != code => Ok(()),
        (_, Some(back)) => update::write_installed(app, &back),
        (_, None) => update::forget_installed(app),
    }
}

/// Where a version's start has got to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Start {
    Going,
    Up,
    /// Confirmed, or no longer being tried.
    Over,
}

fn start_of(app: App, code: u64, by: u32) -> Start {
    match read(app).start(code, by) {
        Some(t) if t.up => Start::Up,
        Some(_) => Start::Going,
        None => Start::Over,
    }
}

/// Watched till it's kept (false) or its process is gone before that (true).
fn went(app: App, code: u64, by: u32, alive: impl Fn() -> bool, every: Duration) -> bool {
    loop {
        let alive = alive();
        // (looked at after: a confirmation written just before it ended counts)
        if start_of(app, code, by) == Start::Over {
            return false;
        }
        if !alive {
            return true;
        }
        std::thread::sleep(every);
    }
}

/// A new process waited for till done says so (true) or that long's gone by, it going still (false); its end said.
#[cfg(any(not(unix), test))]
fn comes_up(child: &mut Child, done: impl Fn() -> bool, within: Duration) -> io::Result<bool> {
    let until = std::time::Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(crate::copy::say("update_bar.new_ended", &[("status", status.to_string().into())])));
        }
        if done() {
            return Ok(true);
        }
        if std::time::Instant::now() >= until {
            return Ok(false);
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// The watcher of a version's start, in process pid.
fn watcher(code: u64, pid: u32, args: &[OsString]) -> io::Result<Child> {
    let exe = crate::restart::program_path().ok_or_else(|| io::Error::other("no executable"))?;
    let mut command = Command::new(exe);
    command.arg(WATCH).args([code.to_string(), pid.to_string()]).args(args).env(START, std::process::id().to_string()).stdin(Stdio::null());
    crate::dock::hand_on(&mut command);
    command.spawn()
}

/// This process replaced by program with args. A version of the site's that isn't this one is watched as it starts;
/// back here, it didn't go.
pub fn replace_with(program: &Path, args: &[OsString]) -> io::Error {
    let app = update::this_app();
    let by = std::process::id();
    let code = Some(update::code_of(app, program)).filter(|c| *c > 0 && *c != update::running_code(app));
    let mut command = Command::new(program);
    command.args(args).env(START, by.to_string());
    let Some(code) = code.filter(|c| begin(app, *c, by).is_ok()) else {
        return crate::restart::exec_command(&mut command);
    };
    let kept = crate::restart::keep_copy();
    let error = start_watched(app, code, &mut command, args);
    if let Some(kept) = kept {
        let _ = std::fs::remove_file(kept);
    }
    error
}

#[cfg(unix)]
fn start_watched(app: App, code: u64, command: &mut Command, args: &[OsString]) -> io::Error {
    let watching = watcher(code, std::process::id(), args);
    let error = crate::restart::exec_command(command);
    never_began(app, code, std::process::id());
    if let Ok(mut watching) = watching {
        let _ = watching.kill();
        baude_children::leave(watching);
    }
    error
}

#[cfg(not(unix))]
fn start_watched(app: App, code: u64, command: &mut Command, args: &[OsString]) -> io::Error {
    let by = std::process::id();
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            never_began(app, code, by);
            return error;
        }
    };
    let error = match comes_up(&mut child, || start_of(app, code, by) != Start::Going, UP_WITHIN) {
        Ok(true) => {
            let _ = watcher(code, child.id(), args);
            std::process::exit(0)
        }
        // (no window of its in all that time: hung)
        Ok(false) => {
            let _ = child.kill();
            let _ = child.wait();
            io::Error::other(crate::copy::say("update_bar.new_silent", &[("seconds", (UP_WITHIN.as_secs() as i64).into())]))
        }
        Err(error) => error,
    };
    let _ = put_back(app, code, by, update::running_code(app));
    error
}

/// A program started in this one's place where that's a new process: this one goes once it has stayed up.
#[cfg(not(unix))]
pub(crate) fn hand_over(command: &mut Command) -> io::Error {
    match command.spawn().and_then(|mut child| comes_up(&mut child, || false, STAYS)) {
        Ok(_) => std::process::exit(0),
        Err(error) => error,
    }
}

/// Whether process pid, the one that started this on Unix, is there.
fn there(pid: u32) -> bool {
    // (a process that's ended stays in the table till it's waited for, its children given to another at once)
    #[cfg(unix)]
    return std::os::unix::process::parent_id() == pid;
    #[cfg(not(unix))]
    baude_pipe::pid_alive(pid)
}

/// The start of the app's program, before anything else: the watcher, if that's what it was started as. It ends once
/// the version it watches is kept; if that one goes first, this becomes the app again, on the version before.
pub fn watch() {
    let mut args = std::env::args_os().skip(1);
    if args.next().is_none_or(|a| a != WATCH) {
        return;
    }
    let mut number = || args.next()?.to_str()?.parse::<u64>().ok();
    let (Some(code), Some(pid)) = (number(), number()) else { std::process::exit(2) };
    let args: Vec<OsString> = args.collect();
    let app = update::this_app();
    let by = this_start();
    if !went(app, code, by, || there(pid as u32), Duration::from_millis(500)) {
        crate::restart::drop_copy();
        std::process::exit(0);
    }
    eprintln!("baude: version {code} ended before it had been up for {CONFIRM_S} s: back to the one before");
    if let Err(e) = put_back(app, code, by, update::running_code(app)) {
        eprintln!("baude: putting back the version before: {e}");
    }
    crate::restart::use_copy();
    let Some(program) = crate::restart::program_path() else { std::process::exit(1) };
    let error = crate::restart::exec_command(Command::new(program).args(args));
    eprintln!("baude: starting the version before: {error}");
    std::process::exit(1)
}

/// At the start of an installed version opened by hand: a newer one put in place since is started instead, as the
/// commands run it only once it's been confirmed. Comes back if there's none, or it couldn't be.
pub fn onto_newer() {
    let app = update::this_app();
    // (a restart's own start: on the version it was asked to be)
    if crate::restart::restarting() {
        return;
    }
    let Some(ready) = update::suite_restart("baude").filter(|r| r.sha256.is_some()) else { return };
    match next(&read(app), ready.code, update::now_s()) {
        Next::Leave => {}
        Next::PutBack => {
            let _ = put_back(app, ready.code, 0, update::running_code(app));
        }
        Next::Start => {
            let args: Vec<OsString> = std::env::args_os().skip(1).collect();
            let error = replace_with(&ready.program, &args);
            eprintln!("baude: starting version {}: {error}", ready.code);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Next {
    Start,
    /// Being started now by another.
    Leave,
    PutBack,
}

fn next(starts: &Starts, code: u64, now: i64) -> Next {
    if starts.failed.contains(&code) {
        return Next::Leave;
    }
    if starts.trying.iter().any(|t| t.code == code && recent(t, now)) {
        return Next::Leave;
    }
    if starts.cut_off(code, now) >= TRIES { Next::PutBack } else { Next::Start }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: App = App::Gpui;

    /// An apps folder of its own with these versions' programs in it, the last named the installed one.
    fn apps(codes: &[u64], test: impl FnOnce(&Path)) {
        let _one = crate::app_list::ENV.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let dir = tempfile::tempdir().unwrap();
        // SAFETY: (ENV held: no other test reads it meanwhile)
        unsafe { std::env::set_var("BAUDE_APPS_DIR", dir.path()) };
        for code in codes {
            let folder = APP.folder().join(code.to_string());
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join(format!("frontend-gpui{}", std::env::consts::EXE_SUFFIX)), code.to_string()).unwrap();
            install(*code);
        }
        test(dir.path());
        unsafe { std::env::remove_var("BAUDE_APPS_DIR") };
    }

    fn install(code: u64) {
        update::write_installed(APP, &Installed { version_code: code, version_name: update::release_name(code), ..Default::default() }).unwrap();
    }

    fn installed() -> Option<u64> {
        update::installed(APP).map(|i| i.version_code)
    }

    #[test]
    fn a_version_that_crashes_is_put_back_to_the_last_that_worked_and_not_gone_for_again() {
        apps(&[1001, 1002, 1003], |_| {
            assert!(!confirm_as(APP, 1002, 0), "running already: not a new one's first start");
            begin(APP, 1003, 7).unwrap();
            assert_eq!(start_of(APP, 1003, 7), Start::Going);
            up_as(APP, 1003, 7);
            assert_eq!(start_of(APP, 1003, 7), Start::Up);
            // (its window came, and it crashed before it was kept)
            assert!(went(APP, 1003, 7, || false, Duration::ZERO));
            put_back(APP, 1003, 7, 1002).unwrap();
            assert_eq!((installed(), failed(APP, 1003), start_of(APP, 1003, 7)), (Some(1002), true, Start::Over));
            assert_eq!(next(&read(APP), 1003, update::now_s()), Next::Leave, "opened by hand: not tried again");
            // (asked for again: tried, and this time it works)
            install(1003);
            begin(APP, 1003, 7).unwrap();
            assert!(failed(APP, 1003), "till it's come up");
            assert!(confirm_as(APP, 1003, 7), "its first start");
            assert!(!went(APP, 1003, 7, || false, Duration::ZERO), "kept, then quit");
            assert_eq!((installed(), good(APP), failed(APP, 1003)), (Some(1003), Some(1003), false));
            // (1002 still open in another process, quit now: 1003 is still what's gone back to)
            assert!(!confirm_as(APP, 1002, 0));
            assert_eq!(good(APP), Some(1003));
        });
    }

    #[test]
    fn two_of_the_app_going_onto_it_at_once_are_each_their_own_start() {
        apps(&[1002, 1003], |_| {
            confirm_as(APP, 1002, 0);
            begin(APP, 1003, 7).unwrap();
            begin(APP, 1003, 8).unwrap();
            up_as(APP, 1003, 7);
            assert_eq!((start_of(APP, 1003, 7), start_of(APP, 1003, 8)), (Start::Up, Start::Going));
            // (the first crashes: the second's still watched, and put back too if it does)
            put_back(APP, 1003, 7, 1002).unwrap();
            assert_eq!(installed(), Some(1002));
            assert!(went(APP, 1003, 8, || false, Duration::ZERO));
            // (or kept: it's the installed one after all)
            assert!(confirm_as(APP, 1003, 8));
            assert_eq!((installed(), good(APP), failed(APP, 1003)), (Some(1003), Some(1003), false));
        });
    }

    #[test]
    fn whats_put_back_is_a_version_thats_there() {
        // (the last good one's folder gone: the one running)
        apps(&[1001, 1002, 1003], |_| {
            confirm_as(APP, 1001, 0);
            std::fs::remove_dir_all(APP.folder().join("1001")).unwrap();
            begin(APP, 1003, 7).unwrap();
            put_back(APP, 1003, 7, 1002).unwrap();
            assert_eq!(installed(), Some(1002));
        });
        // (a build run from elsewhere, none kept before: none named, so it isn't offered the one that crashed)
        apps(&[1003], |_| {
            begin(APP, 1003, 7).unwrap();
            put_back(APP, 1003, 7, 0).unwrap();
            assert_eq!(installed(), None);
        });
        // (another put in place while it was starting: that one stays)
        apps(&[1002, 1003, 1004], |_| {
            confirm_as(APP, 1002, 0);
            begin(APP, 1003, 7).unwrap();
            put_back(APP, 1003, 7, 1002).unwrap();
            assert_eq!((installed(), failed(APP, 1003), failed(APP, 1004)), (Some(1004), true, false));
        });
    }

    #[test]
    fn a_start_cut_off_is_tried_once_more_then_left() {
        apps(&[1001, 1002], |_| {
            let now = update::now_s();
            let old = || change(APP, |s| s.trying.iter_mut().for_each(|t| t.at -= RECENT_S + 5)).unwrap();
            assert_eq!(next(&read(APP), 1002, now), Next::Start);
            begin(APP, 1002, 7).unwrap();
            assert_eq!(next(&read(APP), 1002, now), Next::Leave, "starting now, in another process");
            old();
            assert_eq!(next(&read(APP), 1002, now), Next::Start, "the machine went down");
            begin(APP, 1002, 8).unwrap();
            old();
            assert_eq!(next(&read(APP), 1002, now), Next::PutBack);
            never_began(APP, 1002, 8);
            assert_eq!(read(APP).trying, []);
        });
    }

    /// Where a restart is two processes (Windows): the new one waited for, with real ones.
    #[cfg(unix)]
    #[test]
    fn the_one_before_goes_only_once_the_new_one_is_up() {
        let run = |script: &str| Command::new("/bin/sh").args(["-c", script]).stdin(Stdio::null()).spawn().unwrap();
        let long = Duration::from_secs(30);
        let mut crashed = run("exit 3");
        let said = comes_up(&mut crashed, || false, long).unwrap_err().to_string();
        assert!(said.contains('3'), "{said}");
        for (within, up) in [(long, true), (Duration::from_millis(100), false)] {
            let mut there = run("exec sleep 60");
            assert_eq!(comes_up(&mut there, || up, within).unwrap(), up, "up, or hung");
            there.kill().unwrap();
            there.wait().unwrap();
        }
    }
}
