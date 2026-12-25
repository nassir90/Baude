//! Updates from the Baude site, for a daemon installed to follow it (install.rs: follows "site"), the way the
//! Android app updates itself (android/.../Update.kt): the site's baude-daemon.json (site/build_shots.ts's
//! publishDaemon; BAUDE_DAEMON_FEED: another feed's address, a test's) lists a daemon tarball per target, with its
//! versionCode (counting rust-next's commits, as the APK's does), versionName (its commit), file (beside the feed),
//! size and sha256. One for this target with a higher versionCode than install.json's is downloaded, checked to be
//! that size and sha256, unpacked, tried (it must run `--version`, then `serve` in a sandbox till it listens), then put
//! in place of the installed binary for the restart to start, the one it replaces kept beside it
//! (baude-daemon.previous) to roll back to. One that won't run, or isn't the size and sha256 the feed says, is never
//! tried again. Looked at as the daemon starts and every 5 minutes (selfupdate.rs's updater, while Settings → Auto restart
//! on update is on), and when a head's Update asks. The restart waits till nothing's running here, which can be hours
//! on a busy host: the feed's looked at all the same, and a newer version takes the waiting one's place, so the
//! restart lands on the newest (BaudeInternal#752).
//!
//! An update stays pending in install.json ({"version_code", "started"}) till the new binary has served for
//! CONFIRM_S. If the host's started again while still pending because it crashed or was killed before that, the binary
//! it replaced is put back and started instead, and that version is never installed again (install.json's
//! "rolled_back"). One that stopped because it was asked to (Force Restart, Quit, a newer update's restart, SIGTERM or
//! SIGINT) has done as it's told, so it's only started again, its CONFIRM_S from the beginning (BaudeInternal#769).
//! Nor does a head's `connect`, or a host on another state folder, started meanwhile count.

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use serde_json::Value;

use crate::install;

const FEED: &str = "https://mpts.ie/apps/baude/baude-daemon.json";
/// How often the feed is looked at (a few KB: a fix was waiting up to an hour here after it was out).
const CHECK_S: u64 = 5 * 60;

/// CHECK_S, or a test's own (BAUDE_DAEMON_LOOK_S, as BAUDE_DAEMON_FEED's its feed).
pub(crate) fn look_s() -> u64 {
    std::env::var("BAUDE_DAEMON_LOOK_S").ok().and_then(|s| s.parse().ok()).unwrap_or(CHECK_S)
}

/// Is a look nobody asked for left for now (the last updates downloaded couldn't be used)?
pub(crate) fn resting() -> bool {
    baude_sitefeed::resting(Duration::from_secs(look_s()))
}

static BROKEN: Mutex<BTreeSet<u64>> = Mutex::new(BTreeSet::new());
/// Held for a whole check: a head's update and the updater's never overlap (each would download into the same
/// folder, and the second could keep the first's new binary as the one to roll back to).
static CHECKING: Mutex<()> = Mutex::new(());
/// Downloads of each version that weren't the size and sha256 the feed says: a cut-off download is tried again,
/// MISMATCHES times.
static MISMATCHED: Mutex<std::collections::BTreeMap<u64, u32>> =
    Mutex::new(std::collections::BTreeMap::new());
const MISMATCHES: u32 = 3;
/// Held while install.json is read, changed and written (the binaries it names put in place with it): a version kept
/// (confirm) as a look puts another in place would else write back what it read before.
static INFO: Mutex<()> = Mutex::new(());
/// An update's being downloaded, tried and put in place: no restart meanwhile (replacing).
static REPLACING: AtomicBool = AtomicBool::new(false);

/// Is an update being put in place now? A restart waits for it: the process gone partway would leave what it was
/// trying running, and might start a version install.json doesn't say yet.
pub(crate) fn replacing() -> bool {
    REPLACING.load(Ordering::Acquire)
}

/// replacing, till it's dropped.
struct Replacing;

impl Replacing {
    fn start() -> Self {
        REPLACING.store(true, Ordering::Release);
        Replacing
    }
}

impl Drop for Replacing {
    fn drop(&mut self) {
        REPLACING.store(false, Ordering::Release);
    }
}

/// The version code installed now (install.json's; 0 if it says none, so the feed's is taken).
fn installed() -> u64 {
    install::installed().map_or(0, |i| i.version_code)
}

fn agent() -> ureq::Agent {
    baude_sitefeed::agent("baude-daemon")
}

/// The feed's daemon for this target: its version code and name, its tarball's address, size and SHA-256 (hex).
type Found = baude_sitefeed::Package;

/// The feed's daemon for this target (the highest version code, if it lists more than one).
fn newest() -> Option<Found> {
    let feed = std::env::var("BAUDE_DAEMON_FEED")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| FEED.into());
    let list = baude_sitefeed::read(&agent(), &feed)?;
    baude_sitefeed::newest(&list, &feed, "daemons", |_| true)
}

/// What became of a version fetched: its binary, in folder/new-<code>/, if it's what the feed says and runs.
enum Fetched {
    Ready(PathBuf),
    /// Not what the feed says, or it won't run: never tried again.
    Broken,
    /// Couldn't be downloaded now: tried again at the next look.
    NotNow,
}

/// Download, check, unpack and try it.
fn fetch(found: &Found, folder: &Path) -> Fetched {
    let dir = folder.join(format!("new-{}", found.code));
    match baude_sitefeed::download(&agent(), found, &dir) {
        baude_sitefeed::Got::Unpacked => {}
        baude_sitefeed::Got::NotNow => return Fetched::NotNow,
        baude_sitefeed::Got::Unreadable => return Fetched::Broken,
        baude_sitefeed::Got::Mismatched => {
            // (a download cut short reads as one: tried again at the next looks, then taken as not the feed's)
            let mut mismatched = MISMATCHED.lock().unwrap();
            let n = mismatched.entry(found.code).or_default();
            *n += 1;
            return if *n >= MISMATCHES { Fetched::Broken } else { Fetched::NotNow };
        }
    }
    let bin = format!("baude-daemon{}", std::env::consts::EXE_SUFFIX);
    let Some(exe) = baude_sitefeed::find(&dir, &bin) else { return Fetched::Broken };
    // (first: on a busy Mac this can take longer than it's given to run, and a good version was taken for a broken one)
    if let Ok(false) = baude_children::checked_while(&exe, || !STOPPING.load(Ordering::Relaxed)) {
        return Fetched::NotNow;
    }
    if runs(&exe) && serves(&exe) { Fetched::Ready(exe) } else { Fetched::Broken }
}

/// Does it serve: `serve` in a sandbox (its own HOME, XDG folders, state and socket/pipe, no ssh) listening
/// within 20 s? Stopped either way, with its process group (what it started).
fn serves(exe: &Path) -> bool {
    let stamp = crate::state::timestamp();
    #[cfg(unix)]
    // (short: a socket's path is at most 104 bytes on macOS)
    let sandbox = PathBuf::from(format!("/tmp/bd-try-{}-{stamp}", std::process::id()));
    #[cfg(not(unix))]
    let sandbox = std::env::temp_dir().join(format!("bd-try-{}-{stamp}", std::process::id()));
    if crate::platform::mkdir_mode(&sandbox, false, 0o700).is_err() {
        return false;
    }
    #[cfg(unix)]
    let socket = sandbox.join("s");
    #[cfg(windows)]
    let socket = PathBuf::from(format!(
        r"\\.\pipe\baude-try-{}-{stamp}",
        std::process::id()
    ));
    let ok = (|| {
        let mut cmd = Command::new(exe);
        cmd.arg("serve")
            .arg("--state")
            .arg(sandbox.join("state"))
            .arg("--socket")
            .arg(&socket)
            .args(["--idle-minutes", "1", "--no-advertise"])
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &sandbox)
            .env("XDG_CONFIG_HOME", sandbox.join("config"))
            .env("XDG_DATA_HOME", sandbox.join("data"))
            .env("XDG_STATE_HOME", sandbox.join("state-home"))
            .env("XDG_RUNTIME_DIR", sandbox.join("run"))
            .env("BAUDE_SSH", "false")
            .current_dir(&sandbox)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            for k in [
                "SYSTEMROOT",
                "COMSPEC",
                "USERNAME",
                "USERPROFILE",
                "LOCALAPPDATA",
                "APPDATA",
                "TEMP",
                "TMP",
            ] {
                if let Some(v) = std::env::var_os(k) {
                    cmd.env(k, v);
                }
            }
        }
        crate::platform::detach_std(&mut cmd);
        let mut child = cmd.spawn().ok()?;
        let group = child.id();
        let mut ok = false;
        let mut exited = false;
        for _ in 0..200 {
            #[cfg(unix)]
            let connected = std::os::unix::net::UnixStream::connect(&socket).is_ok();
            #[cfg(windows)]
            let connected = std::fs::OpenOptions::new()
                .read(true)
                .write(true)
                .open(&socket)
                .is_ok();
            if connected {
                ok = true;
                break;
            }
            if !matches!(child.try_wait(), Ok(None)) {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        if exited {
            crate::platform::kill_group(group);
        } else {
            crate::platform::terminate_group(group);
        }
        if !exited {
            for _ in 0..30 {
                if !matches!(child.try_wait(), Ok(None)) {
                    exited = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            crate::platform::kill_group(group);
            let _ = child.kill();
            if !exited {
                let _ = child.wait();
            }
        }
        Some(ok)
    })()
    .unwrap_or(false);
    let _ = std::fs::remove_dir_all(&sandbox);
    ok
}

/// The binary an update replaced, kept to roll back to.
pub fn previous() -> PathBuf {
    install::folder().join("baude-daemon.previous")
}

/// How long an update's binary serves before it's kept (install.json's pending cleared).
pub const CONFIRM_S: u64 = 60;

/// The update rolled back: the binary it replaced put back in place (and install.json's version with it), if it was
/// kept: what to start instead. Its version is never installed again; pending's cleared either way.
pub fn roll_back() -> Option<PathBuf> {
    let to = install::folder().join("baude-daemon");
    // (moved: checked as it was kept, so it's started at once)
    let restored = install::place(&previous(), &to).is_ok();
    if let Some(mut info) = install::installed() {
        let pending = info.pending.take().and_then(|p| p.version_code);
        if restored {
            info.rolled_back = Some(pending.unwrap_or(info.version_code));
            if let Some(previous) = info.previous.take() {
                info.version_code = previous.version_code;
                info.version_name = previous.version_name;
            }
        }
        let _ = install::write_info(&info);
    }
    restored.then_some(to)
}

/// Is this process the installed release binary, with an update pending? install.json if so.
fn pending_here(exe: &Path) -> Option<install::Installed> {
    if !install::follows_site() {
        return None;
    }
    let info = install::installed().filter(|i| i.pending.is_some())?;
    let exe = exe.canonicalize().ok()?;
    (exe == install::folder().join("baude-daemon").canonicalize().ok()?).then_some(info)
}

fn this_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// At the start of the host on that state folder, once it holds the host's lock (server.rs serve; never a head's
/// `connect`: each ssh link starts one, all of them as the host restarts, and they rolled every update back): an update
/// that's pending, and was started by that host before without being kept (confirm) or asked to stop (stopping), rolled
/// back, returning the binary to start instead; else marked started.
pub fn at_start(state: &Path) -> Option<PathBuf> {
    started_as(&this_exe(), state)
}

fn started_as(exe: &Path, state: &Path) -> Option<PathBuf> {
    let _info = INFO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let mut info = pending_here(exe)?;
    let pending = info.pending.as_mut()?;
    if pending.started && pending.state.as_deref().is_none_or(|s| s == state) {
        let code = pending.version_code.map_or_else(|| "null".to_owned(), |c| c.to_string());
        let back = roll_back();
        eprintln!(
            "baude-daemon: version code {code} was started before and didn't stay up for {CONFIRM_S} s: {}",
            if back.is_some() {
                "put back the binary it replaced"
            } else {
                "there's no binary it replaced to put back"
            }
        );
        return back;
    }
    pending.started = true;
    pending.state = Some(state.to_owned());
    let _ = install::write_info(&info);
    None
}

/// The host on that state folder is stopping because it was asked to: its next start isn't this update failing, but its
/// first start again. No update's put in place from here on: the binary's about to be started again.
pub fn stopping(state: &Path) {
    STOPPING.store(true, Ordering::Relaxed);
    stopping_as(&this_exe(), state);
}

static STOPPING: AtomicBool = AtomicBool::new(false);

fn stopping_as(exe: &Path, state: &Path) {
    let _info = INFO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(mut info) = pending_here(exe)
        && let Some(pending) = info.pending.as_mut().filter(|p| p.started && p.state.as_deref() == Some(state))
    {
        pending.started = false;
        let _ = install::write_info(&info);
    }
}

/// The update this binary is kept: it's served CONFIRM_S (install.json's pending cleared).
pub fn confirm() {
    confirmed_as(&this_exe());
}

fn confirmed_as(exe: &Path) {
    let _info = INFO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // (one not started isn't this process's: an update put in place since it started, waiting for its restart)
    if let Some(mut info) = pending_here(exe).filter(|i| i.pending.as_ref().is_some_and(|p| p.started)) {
        info.pending = None;
        let _ = install::write_info(&info);
    }
}

/// Does it run (`--version`, in 10 s)?
fn runs(exe: &Path) -> bool {
    let Ok(mut child) = Command::new(exe)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return false;
    };
    for _ in 0..100 {
        match child.try_wait() {
            Ok(Some(s)) => return s.success(),
            Ok(None) => std::thread::sleep(Duration::from_millis(100)),
            Err(_) => return false,
        }
    }
    let _ = child.kill();
    let _ = child.wait();
    false
}

/// A version as it's said: its name (the commit), else its code.
fn label(name: Option<&str>, code: u64) -> String {
    name.filter(|n| !n.is_empty()).map_or_else(|| format!("version code {code}"), str::to_owned)
}

/// The version this process put in place and hasn't restarted onto yet, if there's one.
fn waiting() -> Option<String> {
    crate::selfupdate::restart_exe()?;
    let info = install::installed()?;
    info.pending.as_ref().filter(|p| !p.started)?;
    Some(label(info.version_name.as_deref(), info.version_code))
}

/// One look: (the version to restart onto (its name, the commit), its binary put in place), or (None, why) as
/// selfupdate::check says it: "broken" if the feed's won't run, (None, None) if there's nothing newer (or the feed
/// can't be read now). One already in place and waiting for its restart is what's to restart onto till a newer one
/// takes its place.
pub(crate) fn check() -> (Option<String>, Option<&'static str>) {
    let _one = CHECKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match look() {
        (None, why) => waiting().map_or((None, why), |w| (Some(w), None)),
        newer => newer,
    }
}

fn look() -> (Option<String>, Option<&'static str>) {
    let Some(found) = newest() else {
        return (None, None);
    };
    let code = found.code;
    if code <= installed() {
        return (None, None);
    }
    if BROKEN.lock().unwrap().contains(&code)
        || install::installed().is_some_and(|i| i.rolled_back == Some(code))
    {
        return (None, Some("broken"));
    }
    let _replacing = Replacing::start();
    let folder = install::folder();
    let new = folder.join(format!("new-{code}"));
    let exe = match fetch(&found, &folder) {
        Fetched::Ready(exe) => exe,
        Fetched::Broken => {
            let _ = std::fs::remove_dir_all(&new);
            BROKEN.lock().unwrap().insert(code);
            return (None, Some("broken"));
        }
        Fetched::NotNow => {
            let _ = std::fs::remove_dir_all(&new);
            return (None, None);
        }
    };
    let to = folder.join("baude-daemon");
    let held = INFO.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // (stopping: a binary half put in place would be the one started next)
    if STOPPING.load(Ordering::Relaxed) {
        let _ = std::fs::remove_dir_all(&new);
        return (None, None);
    }
    // (the one it replaces kept, to roll back to; one still pending, waiting for its restart or not up for CONFIRM_S
    // yet, isn't: the one kept when it was put in place is still the last known to stay up)
    let unproven = install::installed().is_some_and(|i| i.pending.is_some());
    if !unproven
        && to.is_file() && install::put(&to, &previous()).is_err() {
        baude_sitefeed::note(false);
        return (None, None);
    }
    if install::place(&exe, &to).is_err() {
        baude_sitefeed::note(false);
        return (None, None);
    }
    let _ = std::fs::remove_dir_all(&new);
    if let Some(mut info) = install::installed() {
        if !unproven {
            info.previous =
                Some(install::Version { version_code: info.version_code, version_name: info.version_name.take() });
        }
        info.version_code = code;
        info.version_name = Some(found.name.clone());
        info.pending = Some(install::Pending { version_code: Some(code), started: false, state: None });
        let _ = install::write_info(&info);
    }
    crate::selfupdate::set_restart_exe(to);
    drop(held);
    if !unproven {
        // (a copy, so not checked with the one it's of)
        let _ = baude_children::checked_while(&previous(), || !STOPPING.load(Ordering::Relaxed));
    }
    (Some(label(Some(&found.name), code)), None)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        os::unix::fs::PermissionsExt,
    };

    /// A feed and its tarballs, served from 127.0.0.1 (path -> body) till the test ends.
    fn serve_files(files: std::collections::HashMap<String, Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let at = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut line = String::new();
                let _ = reader.read_line(&mut line);
                let path = line.split_whitespace().nth(1).unwrap_or("/").to_owned();
                loop {
                    let mut header = String::new();
                    if reader.read_line(&mut header).unwrap_or(0) <= 2 {
                        break;
                    }
                }
                let (status, body) = match files.get(&path) {
                    Some(b) => ("200 OK", b.clone()),
                    None => ("404 Not Found", vec![]),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(&body);
            }
        });
        at
    }

    /// A tarball of a stand-in daemon: `--version` exits 0; `serve` listens on its --socket if `serves`.
    fn tarball(dir: &Path, version: &str, serves: bool) -> Vec<u8> {
        let name = format!("baude-daemon-{version}-{}", install::TARGET);
        let inner = dir.join(version).join(&name);
        std::fs::create_dir_all(&inner).unwrap();
        let listen = if serves {
            "python3 -c 'import socket,sys,time; s=socket.socket(socket.AF_UNIX); s.bind(sys.argv[1]); s.listen(); time.sleep(30)' \"$sock\""
        } else {
            "exit 3"
        };
        let script = format!(
            "#!/bin/sh\n[ \"$1\" = --version ] && {{ echo {version}; exit 0; }}\n\
             while [ $# -gt 0 ]; do [ \"$1\" = --socket ] && sock=$2; shift; done\n{listen}\n"
        );
        let exe = inner.join("baude-daemon");
        std::fs::write(&exe, script).unwrap();
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
        let out = dir.join(format!("{version}.tar.gz"));
        assert!(
            Command::new("tar")
                .arg("-czf")
                .arg(&out)
                .arg("-C")
                .arg(dir.join(version))
                .arg(&name)
                .status()
                .unwrap()
                .success()
        );
        std::fs::read(out).unwrap()
    }

    fn sha(b: &[u8]) -> String {
        hex::encode(ring::digest::digest(&ring::digest::SHA256, b))
    }

    /// A feed listing one daemon for this target (and one for another target, higher, never taken).
    fn feed(code: u64, file: &str, size: usize, sha256: &str) -> Vec<u8> {
        serde_json::to_vec(&serde_json::json!({"daemons": [
            {"target": "riscv64-unknown-none", "versionCode": code + 100, "versionName": "other",
             "file": "x.tar.gz", "size": 1, "sha256": "0".repeat(64)},
            {"target": install::TARGET, "versionCode": code, "versionName": format!("c{code}"),
             "file": file, "size": size, "sha256": sha256},
        ]}))
        .unwrap()
    }

    /// An update from the site's feed: taken only for a higher version code, only if it's the size and sha256 the feed
    /// says and serves, the one it replaced kept and put back by roll_back. One test: it sets XDG_DATA_HOME and
    /// BAUDE_DAEMON_FEED for the process.
    #[test]
    fn updates_are_checked_tried_and_rolled_back() {
        let tmp = tempfile::Builder::new()
            .prefix("rel")
            .tempdir_in("/tmp")
            .unwrap();
        let data = tmp.path().join("d");
        // SAFETY: only this test reads these two variables.
        unsafe {
            std::env::set_var("XDG_DATA_HOME", &data);
        }
        let folder = install::folder();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("baude-daemon"), "old").unwrap();
        // (as an older daemon wrote it, with a "python" nothing reads now)
        std::fs::write(
            folder.join("install.json"),
            r#"{"follows": "site", "python": "/usr/bin/python3", "version_code": 10, "version_name": "c10", "later": 1}"#,
        )
        .unwrap();

        let good = tarball(tmp.path(), "0.1.4", true);
        let dead = tarball(tmp.path(), "0.1.2", false);
        let mut files = std::collections::HashMap::new();
        files.insert("/apps/good.tar.gz".to_owned(), good.clone());
        files.insert("/apps/dead.tar.gz".to_owned(), dead.clone());
        let with_feed = |body: Vec<u8>| {
            let mut f = files.clone();
            f.insert("/apps/baude-daemon.json".into(), body);
            let at = serve_files(f);
            // SAFETY: as above.
            unsafe {
                std::env::set_var("BAUDE_DAEMON_FEED", format!("{at}/apps/baude-daemon.json"))
            };
        };
        let old = || std::fs::read(folder.join("baude-daemon")).unwrap();

        // (nothing newer: a lower version code, and the same one, left be)
        with_feed(feed(9, "good.tar.gz", good.len(), &sha(&good)));
        assert_eq!(check(), (None, None));
        with_feed(feed(10, "good.tar.gz", good.len(), &sha(&good)));
        assert_eq!(check(), (None, None));
        assert_eq!(old(), b"old");

        // (one that won't serve: broken, nothing replaced)
        with_feed(feed(11, "dead.tar.gz", dead.len(), &sha(&dead)));
        assert_eq!(check(), (None, Some("broken")));
        assert_eq!(old(), b"old");

        // (one that isn't the sha256 the feed says, or the size: tried again (a download cut short), then broken)
        with_feed(feed(12, "good.tar.gz", good.len(), &sha(&dead)));
        for _ in 1..MISMATCHES {
            assert_eq!(check(), (None, None));
        }
        assert_eq!(check(), (None, Some("broken")));
        with_feed(feed(13, "good.tar.gz", good.len() - 1, &sha(&good)));
        for _ in 1..MISMATCHES {
            assert_eq!(check(), (None, None));
        }
        assert_eq!(check(), (None, Some("broken")));
        assert_eq!(old(), b"old");

        // (a good one: put in place, the old one kept, then rolled back to)
        with_feed(feed(14, "good.tar.gz", good.len(), &sha(&good)));
        assert_eq!(check(), (Some("c14".into()), None));
        assert_ne!(old(), b"old");
        assert_eq!(std::fs::read(previous()).unwrap(), b"old");
        let text = std::fs::read_to_string(folder.join("install.json")).unwrap();
        assert!(!text.contains("python") && text.contains("later"));
        let info = install::installed().unwrap();
        assert_eq!((info.version_code, info.previous.as_ref().map(|p| p.version_code)), (14, Some(10)));
        let to = folder.join("baude-daemon");
        assert_eq!(install::installed().unwrap().pending.map(|p| p.started), Some(false));
        // (still waiting for its restart: what there is to restart onto, whether the feed has nothing newer, a newer
        // one that won't serve, or a newer one, which takes its place; the one kept to roll back to is the last that ran)
        assert_eq!(check(), (Some("c14".into()), None));
        let waiting = old();
        with_feed(feed(15, "dead.tar.gz", dead.len(), &sha(&dead)));
        assert_eq!(check(), (Some("c14".into()), None));
        assert_eq!(old(), waiting);
        with_feed(feed(16, "good.tar.gz", good.len(), &sha(&good)));
        assert_eq!(check(), (Some("c16".into()), None));
        assert_eq!(std::fs::read(previous()).unwrap(), b"old");
        let info = install::installed().unwrap();
        assert_eq!((info.version_code, info.previous.map(|p| p.version_code)), (16, Some(10)));
        // (kept by the version running, up for a while: not the one waiting, which keeps its guard)
        confirmed_as(&to);
        assert_eq!(install::installed().unwrap().pending.map(|p| p.started), Some(false));
        // (one started and not up for a while yet, then a newer one: what's rolled back to is the last that stayed up)
        let state = Path::new("/state");
        assert_eq!(started_as(&to, state), None);
        with_feed(feed(17, "good.tar.gz", good.len(), &sha(&good)));
        assert_eq!(check(), (Some("c17".into()), None));
        assert_eq!(std::fs::read(previous()).unwrap(), b"old");
        assert_eq!(install::installed().unwrap().previous.map(|p| p.version_code), Some(10));
        // (started, kept once it's served a while: nothing rolled back)
        assert_eq!(started_as(&to, state), None);
        confirmed_as(&to);
        assert!(install::installed().unwrap().pending.is_none());
        assert_eq!(started_as(&to, state), None);
        // (pending again, started, then started again without being kept: rolled back)
        let mut info = install::installed().unwrap();
        info.pending = Some(install::Pending { version_code: Some(17), started: false, state: None });
        install::write_info(&info).unwrap();
        assert_eq!(started_as(&to, state), None);
        // (the host asked to restart, however often, isn't the update failing; nor is one on another state folder
        // started meanwhile, whose stopping says nothing of this one)
        for _ in 0..2 {
            stopping_as(&to, state);
            assert_eq!(started_as(&to, state), None);
        }
        stopping_as(&to, Path::new("/another"));
        assert_eq!(install::installed().unwrap().pending.map(|p| p.started), Some(true));
        assert_eq!(started_as(&to, Path::new("/another")), None);
        assert_eq!(started_as(&to, state), None);
        assert_eq!(started_as(&to, state), Some(to.clone()));
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        let info = install::installed().unwrap();
        assert_eq!((info.version_code, info.version_name.as_deref(), info.rolled_back), (10, Some("c10"), Some(17)));
        assert!(info.pending.is_none());
        // (and that version isn't installed again)
        assert_eq!(check(), (None, Some("broken")));
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        unsafe {
            std::env::remove_var("BAUDE_DAEMON_FEED");
            std::env::remove_var("XDG_DATA_HOME");
        }
    }
}
