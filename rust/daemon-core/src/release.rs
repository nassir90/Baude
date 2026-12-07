//! Updates from releases, for a daemon installed to follow them (install.rs: follows "release"): the newest
//! `rust-v0.1.N` release of nassir90/Baude (BAUDE_RELEASES: another releases API address, a test's) with a daemon
//! tarball for this target, downloaded, checked against its SHA-256 (the asset's digest GitHub reports, else the
//! release's `<tarball>.sha256`), unpacked, tried (it must run `--version`, then `serve` in a sandbox till it listens),
//! then put in place of the installed binary for the restart to start, the one it replaces kept beside it
//! (baude-daemon.previous) to roll back to. A release that won't run, or doesn't match its checksum, is never tried
//! again.
//!
//! An update stays pending in install.json ({"release", "started"}) till the new binary has served for CONFIRM_S. If
//! it's started again while still pending (it crashed, or quit, before that), the binary it replaced is put back and
//! started instead, and that release is never installed again (install.json's "rolled_back").

use std::{
    collections::BTreeSet,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Mutex,
    time::Duration,
};

use serde_json::Value;

use crate::install;

const RELEASES: &str = "https://api.github.com/repos/nassir90/Baude/releases?per_page=30";
/// How often releases are looked at (GitHub's API allows 60 an hour without a token).
pub(crate) const CHECK_S: u64 = 30 * 60;

static BROKEN: Mutex<BTreeSet<String>> = Mutex::new(BTreeSet::new());
/// Held for a whole check: a head's update and the updater's never overlap (each would download into the same
/// folder, and the second could keep the first's new binary as the one to roll back to).
static CHECKING: Mutex<()> = Mutex::new(());
/// Downloads of each release that didn't match its checksum: a cut-off download is tried again, MISMATCHES times.
static MISMATCHED: Mutex<std::collections::BTreeMap<String, u32>> =
    Mutex::new(std::collections::BTreeMap::new());
const MISMATCHES: u32 = 3;

/// "0.1.12" as (0, 1, 12), for ordering; None if it isn't one.
fn version(v: &str) -> Option<(u64, u64, u64)> {
    let mut parts = v.split('.').map(|p| p.parse::<u64>().ok());
    let out = (parts.next()??, parts.next()??, parts.next()??);
    parts.next().is_none().then_some(out)
}

/// The release installed now (install.json's, else this binary's own).
pub(crate) fn installed() -> Option<String> {
    install::installed()
        .and_then(|i| i["release"].as_str().map(str::to_owned))
        .or(install::RELEASE.map(str::to_owned))
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(300)))
        .user_agent("baude-daemon")
        .build()
        .new_agent()
}

/// A release's daemon for this target: its version, its tarball's address, the SHA-256 it should have (hex) if the
/// release says, else where its `.sha256` is.
struct Found {
    version: String,
    url: String,
    sha256: Option<String>,
    sha256_url: Option<String>,
}

/// The newest release with a daemon for this target.
fn newest() -> Option<Found> {
    let url = std::env::var("BAUDE_RELEASES")
        .ok()
        .filter(|u| !u.is_empty())
        .unwrap_or_else(|| RELEASES.into());
    let list: Value = agent().get(&url).call().ok()?.body_mut().read_json().ok()?;
    list.as_array()?
        .iter()
        .filter(|r| r["draft"] != true)
        .filter_map(|r| {
            let v = r["tag_name"].as_str()?.strip_prefix("rust-v")?.to_owned();
            let name = format!("baude-daemon-{v}-{}.tar.gz", install::TARGET);
            let asset = r["assets"]
                .as_array()?
                .iter()
                .find(|a| a["name"] == name.as_str())?;
            let sha256 = asset["digest"]
                .as_str()
                .and_then(|d| d.strip_prefix("sha256:"))
                .map(str::to_ascii_lowercase);
            let sha256_url = r["assets"]
                .as_array()?
                .iter()
                .find(|a| a["name"] == format!("{name}.sha256").as_str())
                .and_then(|a| a["browser_download_url"].as_str().map(str::to_owned));
            Some((
                version(&v)?,
                Found {
                    version: v,
                    url: asset["browser_download_url"].as_str()?.to_owned(),
                    sha256,
                    sha256_url,
                },
            ))
        })
        .max_by_key(|(n, _)| *n)
        .map(|(_, found)| found)
}

/// The SHA-256 a release says its tarball has: the asset's digest, else the first word of its `.sha256`.
fn expected_sha256(found: &Found) -> Option<String> {
    if let Some(sum) = &found.sha256 {
        return Some(sum.clone());
    }
    let text = agent()
        .get(found.sha256_url.as_deref()?)
        .call()
        .ok()?
        .body_mut()
        .read_to_string()
        .ok()?;
    let sum = text.split_whitespace().next()?.to_ascii_lowercase();
    (sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then_some(sum)
}

fn sha256_of(path: &Path) -> std::io::Result<String> {
    use std::io::Read;
    let mut file = std::fs::File::open(path)?;
    let mut context = ring::digest::Context::new(&ring::digest::SHA256);
    let mut buf = vec![0; 1 << 16];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        context.update(&buf[..n]);
    }
    Ok(hex::encode(context.finish()))
}

/// What became of a release fetched: its binary, in folder/new-<version>/, if it's what the release says and runs.
enum Fetched {
    Ready(PathBuf),
    /// Not what the release says, or it won't run: never tried again.
    Broken,
    /// Couldn't be downloaded now (or has no checksum yet): tried again at the next look.
    NotNow,
}

/// Download, check, unpack and try it.
fn fetch(found: &Found, folder: &Path) -> Fetched {
    let version = &found.version;
    let dir = folder.join(format!("new-{version}"));
    let _ = std::fs::remove_dir_all(&dir);
    if std::fs::create_dir_all(&dir).is_err() {
        return Fetched::NotNow;
    }
    let Some(want) = expected_sha256(found) else {
        return Fetched::NotNow;
    };
    let tarball = dir.join("daemon.tar.gz");
    let downloaded = (|| {
        let mut body = agent().get(&found.url).call().ok()?.into_body();
        let mut file = std::fs::File::create(&tarball).ok()?;
        std::io::copy(&mut body.as_reader(), &mut file).ok()?;
        file.sync_all().ok()
    })();
    if downloaded.is_none() {
        return Fetched::NotNow;
    }
    if sha256_of(&tarball).ok().as_deref() != Some(want.as_str()) {
        // (a download cut short reads as one: tried again at the next looks, then taken as not the release's)
        let mut mismatched = MISMATCHED.lock().unwrap();
        let n = mismatched.entry(version.clone()).or_default();
        *n += 1;
        return if *n >= MISMATCHES {
            Fetched::Broken
        } else {
            Fetched::NotNow
        };
    }
    let unpacked = Command::new("tar")
        .arg("-xzf")
        .arg(&tarball)
        .arg("-C")
        .arg(&dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    let exe = dir
        .join(format!("baude-daemon-{version}-{}", install::TARGET))
        .join("baude-daemon");
    if unpacked && exe.is_file() && runs(&exe) && serves(&exe) {
        Fetched::Ready(exe)
    } else {
        Fetched::Broken
    }
}

/// Does it serve: `serve` in a sandbox (its own HOME, XDG folders, state and socket in a short folder of its own in
/// /tmp, no ssh) listening on its socket within 20 s? Stopped either way, with its process group (what it started).
fn serves(exe: &Path) -> bool {
    use std::os::unix::{fs::DirBuilderExt, process::CommandExt};
    let stamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    // (short: a socket's path is at most 104 bytes on macOS)
    let sandbox = PathBuf::from(format!("/tmp/bd-try-{}-{stamp}", std::process::id()));
    if std::fs::DirBuilder::new()
        .mode(0o700)
        .create(&sandbox)
        .is_err()
    {
        return false;
    }
    let socket = sandbox.join("s");
    let ok = (|| {
        let mut child = Command::new(exe)
            .arg("serve")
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
            .process_group(0)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .ok()?;
        let group = child.id() as i32;
        let mut ok = false;
        let mut exited = false;
        for _ in 0..200 {
            if std::os::unix::net::UnixStream::connect(&socket).is_ok() {
                ok = true;
                break;
            }
            if !matches!(child.try_wait(), Ok(None)) {
                exited = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        // SAFETY: the trial's own process group. While its leader's unreaped the group's number can't be another's;
        // once it has exited, what it started keeps the group (and its number) till they've gone too.
        unsafe { libc::killpg(group, if exited { libc::SIGKILL } else { libc::SIGTERM }) };
        if !exited {
            for _ in 0..30 {
                if !matches!(child.try_wait(), Ok(None)) {
                    exited = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            // SAFETY: as above.
            unsafe { libc::killpg(group, libc::SIGKILL) };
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

/// The update rolled back: the binary it replaced put back in place (and install.json's release with it), if it was
/// kept: what to start instead. Its release is never installed again; pending's cleared either way.
pub fn roll_back() -> Option<PathBuf> {
    let to = install::folder().join("baude-daemon");
    let restored = install::put(&previous(), &to).is_ok();
    if let Some(mut info) = install::installed() {
        let pending = info["pending"]["release"].take();
        if let Some(map) = info.as_object_mut() {
            map.remove("pending");
        }
        if restored {
            info["rolled_back"] = if pending.is_null() {
                info["release"].clone()
            } else {
                pending
            };
            if info["previous_release"].is_string() {
                info["release"] = info["previous_release"].take();
            }
        }
        let _ = install::write_info(&info);
    }
    restored.then_some(to)
}

/// Is this process the installed release binary, with an update pending? install.json if so.
fn pending_here(exe: &Path) -> Option<Value> {
    if !install::follows_release() {
        return None;
    }
    let info = install::installed().filter(|i| i["pending"].is_object())?;
    let exe = exe.canonicalize().ok()?;
    (exe == install::folder().join("baude-daemon").canonicalize().ok()?).then_some(info)
}

fn this_exe() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// At a start (serve, or connect, which starts one): an update that's pending and was started before without being
/// kept (confirm) rolled back, returning the binary to start instead; else, when serving, marked started.
pub fn at_start(serving: bool) -> Option<PathBuf> {
    started_as(&this_exe(), serving)
}

fn started_as(exe: &Path, serving: bool) -> Option<PathBuf> {
    let mut info = pending_here(exe)?;
    if info["pending"]["started"] == true {
        let release = info["pending"]["release"]
            .as_str()
            .unwrap_or("?")
            .to_owned();
        let back = roll_back();
        eprintln!(
            "baude-daemon: release {release} was started before and didn't stay up for {CONFIRM_S} s: {}",
            if back.is_some() {
                "put back the binary it replaced"
            } else {
                "there's no binary it replaced to put back"
            }
        );
        return back;
    }
    if serving {
        info["pending"]["started"] = Value::Bool(true);
        let _ = install::write_info(&info);
    }
    None
}

/// The update this binary is kept: it's served CONFIRM_S (install.json's pending cleared).
pub fn confirm() {
    confirmed_as(&this_exe());
}

fn confirmed_as(exe: &Path) {
    if let Some(mut info) = pending_here(exe) {
        if let Some(map) = info.as_object_mut() {
            map.remove("pending");
        }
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

/// One look: (the release to restart onto, its binary put in place), or (None, why) as selfupdate::check says it:
/// "broken" if the newest won't run, (None, None) if there's nothing newer (or releases can't be read now).
pub(crate) fn check() -> (Option<String>, Option<&'static str>) {
    let _one = CHECKING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let Some(found) = newest() else {
        return (None, None);
    };
    let newest = found.version.clone();
    let have = installed();
    if have.as_deref().and_then(version) >= version(&newest) {
        return (None, None);
    }
    if BROKEN.lock().unwrap().contains(&newest)
        || install::installed().is_some_and(|i| i["rolled_back"] == newest.as_str())
    {
        return (None, Some("broken"));
    }
    let folder = install::folder();
    let exe = match fetch(&found, &folder) {
        Fetched::Ready(exe) => exe,
        Fetched::Broken => {
            let _ = std::fs::remove_dir_all(folder.join(format!("new-{newest}")));
            BROKEN.lock().unwrap().insert(newest);
            return (None, Some("broken"));
        }
        Fetched::NotNow => {
            let _ = std::fs::remove_dir_all(folder.join(format!("new-{newest}")));
            return (None, None);
        }
    };
    let to = folder.join("baude-daemon");
    // (the one it replaces kept, to roll back to)
    if to.is_file() && install::put(&to, &previous()).is_err() {
        return (None, None);
    }
    if install::put(&exe, &to).is_err() {
        return (None, None);
    }
    let _ = std::fs::remove_dir_all(folder.join(format!("new-{newest}")));
    if let Some(mut info) = install::installed() {
        info["previous_release"] = info["release"].take();
        info["release"] = Value::String(newest.clone());
        info["pending"] = serde_json::json!({"release": newest, "started": false});
        let _ = install::write_info(&info);
    }
    crate::selfupdate::set_restart_exe(to);
    (Some(format!("rust-v{newest}")), None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        os::unix::fs::PermissionsExt,
    };

    /// A releases API and its assets, served from 127.0.0.1 (path -> body) till the test ends.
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

    /// A release's tarball of a stand-in daemon: `--version` exits 0; `serve` listens on its --socket if `serves`.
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

    fn release(at: &str, version: &str, digest: Option<String>) -> Value {
        let name = format!("baude-daemon-{version}-{}.tar.gz", install::TARGET);
        serde_json::json!({"tag_name": format!("rust-v{version}"), "draft": false, "assets": [
            {"name": name, "browser_download_url": format!("{at}/{name}"), "digest": digest}
        ]})
    }

    /// An update's tarball checked against its release's SHA-256 and tried with `serve` before it replaces the
    /// installed binary; the one it replaced kept and put back by roll_back. One test: it sets XDG_DATA_HOME and
    /// BAUDE_RELEASES for the process.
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
        install::write_info(&serde_json::json!({"follows": "release", "release": "0.1.1"}))
            .unwrap();

        let good = tarball(tmp.path(), "0.1.4", true);
        let tampered = tarball(tmp.path(), "0.1.3", true);
        let dead = tarball(tmp.path(), "0.1.2", false);
        let sha = |b: &[u8]| hex::encode(ring::digest::digest(&ring::digest::SHA256, b));
        let mut files = std::collections::HashMap::new();
        let name = |v: &str| format!("/baude-daemon-{v}-{}.tar.gz", install::TARGET);
        files.insert(name("0.1.2"), dead.clone());
        files.insert(name("0.1.3"), tampered.clone());
        files.insert(name("0.1.4"), good.clone());
        files.insert(
            format!("{}.sha256", name("0.1.4")),
            format!("{}  x\n", sha(&good)).into_bytes(),
        );
        let at = serve_files(files.clone());
        let list = |releases: Vec<Value>| serde_json::to_vec(&releases).unwrap();

        // (a release that won't serve: broken, nothing replaced)
        let mut files2 = files.clone();
        files2.insert(
            "/r".into(),
            list(vec![release(
                &at,
                "0.1.2",
                Some(format!("sha256:{}", sha(&dead))),
            )]),
        );
        let at2 = serve_files(files2);
        unsafe { std::env::set_var("BAUDE_RELEASES", format!("{at2}/r")) };
        assert_eq!(check(), (None, Some("broken")));
        assert_eq!(std::fs::read(folder.join("baude-daemon")).unwrap(), b"old");

        // (one whose tarball isn't what its digest says: tried again (a download cut short), then broken)
        let mut files3 = files.clone();
        files3.insert(
            "/r".into(),
            list(vec![release(
                &at,
                "0.1.3",
                Some(format!("sha256:{}", sha(&good))),
            )]),
        );
        let at3 = serve_files(files3);
        unsafe { std::env::set_var("BAUDE_RELEASES", format!("{at3}/r")) };
        for _ in 1..MISMATCHES {
            assert_eq!(check(), (None, None));
        }
        assert_eq!(check(), (None, Some("broken")));
        assert_eq!(std::fs::read(folder.join("baude-daemon")).unwrap(), b"old");

        // (a good one, its checksum in its .sha256: put in place, the old one kept, then rolled back to)
        let mut good_release = release(&at, "0.1.4", None);
        good_release["assets"]
            .as_array_mut()
            .unwrap()
            .push(serde_json::json!({
                "name": format!("baude-daemon-0.1.4-{}.tar.gz.sha256", install::TARGET),
                "browser_download_url": format!("{at}{}.sha256", name("0.1.4")),
            }));
        let mut files4 = files.clone();
        files4.insert("/r".into(), list(vec![good_release]));
        let at4 = serve_files(files4);
        unsafe { std::env::set_var("BAUDE_RELEASES", format!("{at4}/r")) };
        assert_eq!(check(), (Some("rust-v0.1.4".into()), None));
        assert_ne!(std::fs::read(folder.join("baude-daemon")).unwrap(), b"old");
        assert_eq!(std::fs::read(previous()).unwrap(), b"old");
        let info = install::installed().unwrap();
        assert_eq!(
            (&info["release"], &info["previous_release"]),
            (&serde_json::json!("0.1.4"), &serde_json::json!("0.1.1"))
        );
        let to = folder.join("baude-daemon");
        assert_eq!(install::installed().unwrap()["pending"]["started"], false);
        // (started, kept once it's served a while: nothing rolled back)
        assert_eq!(started_as(&to, true), None);
        confirmed_as(&to);
        assert!(install::installed().unwrap().get("pending").is_none());
        assert_eq!(started_as(&to, true), None);
        // (pending again, started, then started again without being kept: rolled back)
        let mut info = install::installed().unwrap();
        info["pending"] = serde_json::json!({"release": "0.1.4", "started": false});
        install::write_info(&info).unwrap();
        assert_eq!(started_as(&to, true), None);
        assert_eq!(started_as(&to, false), Some(to.clone()));
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        let info = install::installed().unwrap();
        assert_eq!(
            (&info["release"], &info["rolled_back"]),
            (&serde_json::json!("0.1.1"), &serde_json::json!("0.1.4"))
        );
        assert!(info.get("pending").is_none());
        // (and that release isn't installed again)
        assert_eq!(check(), (None, Some("broken")));
        assert_eq!(std::fs::read(&to).unwrap(), b"old");
        unsafe {
            std::env::remove_var("BAUDE_RELEASES");
            std::env::remove_var("XDG_DATA_HOME");
        }
    }

    #[test]
    fn versions_order_by_number() {
        assert!(version("0.1.10") > version("0.1.9"));
        assert_eq!(version("0.1.2-dev"), None);
        assert_eq!(version("0.1"), None);
    }
}
