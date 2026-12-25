//! Emission's profiles: each its own cookies and logins, kept by an id so a renamed one keeps
//! them; "Default" first; a Bot's own named after it. profiles.json is
//! changed by one process at a time. Also: a profile's lock (one Emission a profile), the tabs it reopens,
//! what the Bot's to be told, and the socket the Emission that has it takes requests on.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

#[cfg(unix)]
use serde::Deserialize;
use serde::{Serialize, de::DeserializeOwned};
use sha1::{Digest, Sha1};
use tokio::sync::mpsc::UnboundedSender;
use uuid::Uuid;

pub use super::protocol::Profile;
use crate::lines::{Asked, Server};
// (a profile's socket's replies: Unix's only)
#[cfg(unix)]
use super::protocol::{ErrorReply, OkReply, OpenRequest};
use super::protocol::{
    OpenPagesData, OpenPagesFile, ProfileEntry, ProfilesFileRead,
    ProfilesFileWrite, TrackingFile,
};

pub const DEFAULT: &str = "Default";
const PROFILE_SPACE: Uuid = Uuid::from_u128(0x6b1f0d3e_3c4e_4f51_9b0e_7a1e5e6d2c11);

pub fn data_home() -> PathBuf {
    crate::folders::data().join("baude/emission")
}

fn named_id(name: &str) -> String {
    Uuid::new_v5(&PROFILE_SPACE, name.as_bytes()).to_string()
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

fn write_json<T: Serialize>(path: &Path, value: &T) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut bytes = serde_json::to_vec_pretty(value)?;
    bytes.push(b'\n');
    crate::files::write_atomic(path, &bytes)
}

fn read_profiles() -> Vec<Profile> {
    let kept: ProfilesFileRead = read_json(&data_home().join("profiles.json")).unwrap_or_default();
    let mut out = Vec::new();
    for entry in kept.profiles {
        let (name, id, bot) = match entry {
            ProfileEntry::Legacy(name) => {
                let id = named_id(&name);
                (name, id, None)
            }
            ProfileEntry::Object(raw) => (raw.name, raw.id.unwrap_or_default(), raw.bot),
        };
        if name.trim().is_empty() || name == DEFAULT {
            continue;
        }
        let Ok(id) = Uuid::parse_str(&id) else {
            continue;
        };
        out.push(Profile {
            name: name.trim().to_string(),
            id: id.to_string(),
            bot,
        });
    }
    out
}

fn write_profiles(items: &[Profile]) -> std::io::Result<()> {
    write_json(
        &data_home().join("profiles.json"),
        &ProfilesFileWrite { profiles: items },
    )
}

/// profiles.json changed by one process at a time (a read, then a write).
fn changing<T>(f: impl FnOnce() -> T) -> T {
    let _ = fs::create_dir_all(data_home());
    #[cfg(unix)]
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(data_home().join("profiles.lock"));
    #[cfg(unix)]
    if let Ok(file) = &lock {
        let _ = rustix::fs::flock(file, rustix::fs::FlockOperation::LockExclusive);
    }
    f()
}

pub fn profiles() -> Vec<Profile> {
    let mut out = vec![Profile {
        name: DEFAULT.into(),
        id: named_id(DEFAULT),
        bot: None,
    }];
    out.extend(read_profiles());
    out
}

pub fn profile_id(name: &str) -> Option<String> {
    profiles()
        .into_iter()
        .find(|p| p.name == name)
        .map(|p| p.id)
}

pub fn add_profile(name: &str) -> String {
    changing(|| {
        if profile_id(name).is_none() {
            let mut items = read_profiles();
            items.push(Profile {
                name: name.into(),
                id: Uuid::new_v4().to_string(),
                bot: None,
            });
            let _ = write_profiles(&items);
        }
        profile_id(name).unwrap_or_default()
    })
}

/// A browser pane's profile, by its number.
fn pane_name(n: u32) -> String {
    format!("Browser pane {n}")
}

/// Where a pane's profile named by its window's number inside the program goes among them: "Frame 4294967297 · 1", and
/// after all of those "Frame 4294967297 · 1 · 2" (a second Baude's, open beside the first). (Those numbers are all over 32 bits: a person's own "Frame 2 · 1"
/// isn't one.)
fn old_pane(name: &str) -> Option<(u32, u64, u32)> {
    let mut parts = name.strip_prefix("Frame ")?.split(" · ");
    let window = parts.next()?.parse().ok().filter(|w| *w > u64::from(u32::MAX))?;
    let slot = parts.next()?.parse().ok()?;
    let more = parts.next().map_or(Some(1), |m| m.parse().ok())?;
    parts.next().is_none().then_some((more, window, slot))
}

/// The panes' profiles named by a window's number given names a person can read, in the same order; each keeps its id,
/// so its cookies and logins.
fn name_old_panes() {
    if !read_profiles().iter().any(|p| old_pane(&p.name).is_some()) {
        return;
    }
    changing(|| {
        let mut items = read_profiles();
        let mut old: Vec<_> = items.iter().enumerate().filter_map(|(i, p)| Some((old_pane(&p.name)?, i))).collect();
        old.sort_unstable();
        for (_, i) in old {
            let name = (1..).map(pane_name).find(|n| items.iter().all(|p| p.name != *n));
            items[i].name = name.unwrap_or_default();
        }
        let _ = write_profiles(&items);
    });
}

/// The profile a browser pane of a Baude window opens with, its lock taken: name and id. The lowest numbered no other
/// pane has, in this process or another, so a pane finds the sign-ins it had. None: none can be locked.
pub fn pane_profile() -> Option<(String, String)> {
    name_old_panes();
    let mut refused = 0;
    for name in (1..).map(pane_name) {
        let had = profile_id(&name);
        let new = had.is_none();
        let id = had.unwrap_or_else(|| add_profile(&name));
        let taken = HELD.lock().expect("locks").as_ref().is_some_and(|h| h.contains_key(&id));
        if !taken && lock_profile(&id) {
            return Some((name, id));
        }
        // (one just made: another Baude was that quick, or no lock can be made here at all)
        refused += u32::from(new);
        if refused == 3 {
            break;
        }
    }
    None
}

pub fn bot_profile_id(bot_id: &str) -> String {
    named_id(&format!("bot:{bot_id}"))
}

pub fn rename_profile(old: &str, new: &str) {
    changing(|| {
        let items: Vec<Profile> = read_profiles()
            .into_iter()
            .map(|p| {
                if p.name == old {
                    Profile {
                        name: new.into(),
                        ..p
                    }
                } else {
                    p
                }
            })
            .collect();
        let _ = write_profiles(&items);
    })
}

pub fn forget_profile(name: &str) {
    changing(|| {
        let items: Vec<Profile> = read_profiles()
            .into_iter()
            .filter(|p| p.name != name)
            .collect();
        let _ = write_profiles(&items);
    })
}

fn tracking_blocked() -> Vec<String> {
    read_json::<TrackingFile>(&data_home().join("tracking.json"))
        .map(|k| k.blocked)
        .unwrap_or_default()
}

/// Whether the profile blocks cross-site cookies and storage as Safari does. Off unless turned on.
pub fn blocks_tracking(pid: &str) -> bool {
    tracking_blocked().iter().any(|i| i == pid)
}

pub fn set_blocks_tracking(pid: &str, on: bool) {
    changing(|| {
        let mut blocked: Vec<String> = tracking_blocked()
            .into_iter()
            .filter(|i| i != pid)
            .collect();
        if on {
            blocked.push(pid.into());
        }
        let _ = write_json(
            &data_home().join("tracking.json"),
            &TrackingFile { blocked },
        );
    })
}

static HELD: Mutex<Option<HashMap<String, fs::File>>> = Mutex::new(None);

/// True if this process has the profile's lock (now, or already), false if another Emission has it.
pub fn lock_profile(pid: &str) -> bool {
    let mut held = HELD.lock().expect("locks");
    let held = held.get_or_insert_with(HashMap::new);
    if held.contains_key(pid) {
        return true;
    }
    let folder = data_home().join("profiles");
    let _ = fs::create_dir_all(&folder);
    let Some(file) = locked(&folder.join(format!("{pid}.lock"))) else { return false };
    held.insert(pid.into(), file);
    true
}

/// The file, locked for as long as it's open; None: it's locked already, or can't be made.
fn locked(path: &Path) -> Option<fs::File> {
    let file = fs::OpenOptions::new().read(true).write(true).create(true).truncate(false).open(path).ok()?;
    #[cfg(unix)]
    rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive).ok()?;
    Some(file)
}

/// The home socket (what a host asks to show a Bot's browser in Baude), served by one live Baude of those it could be
/// asked of: its place is held, by a lock beside it, till this is dropped or its process goes.
pub struct AtHome {
    // (let go of first: whoever has the place next finds no socket there)
    socket: Server,
    _place: fs::File,
}

impl AtHome {
    /// Served at path, unless another live Baude has it (Ok(None)). One from before its place was held has no lock: its
    /// socket's answered to.
    fn take(path: &Path, asked: &UnboundedSender<Asked>) -> std::io::Result<Option<Self>> {
        let Some(place) = locked(&path.with_extension("lock")) else { return Ok(None) };
        #[cfg(unix)]
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            return Ok(None);
        }
        let socket = Server::listen(path.to_owned(), "baude-home", asked.clone())?;
        Ok(Some(Self { socket, _place: place }))
    }

    /// Served here from now on if it can be: called again every so often, as another Baude's may go, or one from before
    /// its place was held may have put its own socket over this one.
    pub fn keep(this: &mut Option<Self>, path: &Path, asked: &UnboundedSender<Asked>) -> std::io::Result<()> {
        if this.as_ref().is_none_or(|home| !home.socket.in_place()) {
            *this = None;
            *this = Self::take(path, asked)?;
        }
        Ok(())
    }
}

pub fn unlock_profile(pid: &str) {
    if let Some(held) = HELD.lock().expect("locks").as_mut() {
        held.remove(pid);
    }
}

/// The tabs a profile's browser had (urls, the one in front, why it closed: "idle", "moved", "window_closed"), written as they
/// change so the next browser on the profile opens them again.
pub fn open_pages(pid: &str) -> (Vec<String>, usize, Option<String>) {
    let path = data_home().join("profiles").join(format!("{pid}.open"));
    let data = match read_json::<OpenPagesFile>(&path) {
        Some(OpenPagesFile::Legacy(urls)) => OpenPagesData {
            urls,
            selected: 0,
            why: None,
        },
        Some(OpenPagesFile::Full(d)) => d,
        None => OpenPagesData::default(),
    };
    let at = if data.selected < data.urls.len() {
        data.selected
    } else {
        0
    };
    (data.urls, at, data.why)
}

pub fn keep_pages(pid: &str, urls: &[String], selected: usize, why: Option<&str>) {
    let path = data_home().join("profiles").join(format!("{pid}.open"));
    if urls.is_empty() {
        let _ = fs::remove_file(path);
    } else {
        let _ = write_json(
            &path,
            &OpenPagesData {
                urls: urls.to_vec(),
                selected,
                why: why.map(str::to_owned),
            },
        );
    }
}

/// Shell windows in opening order. The first eligible window hosts each Bot. What serves them lives until the last
/// shell closes, independently of other app windows.
pub struct HostWindows<W, S> {
    shells: Vec<W>,
    service: Option<S>,
}

impl<W, S> HostWindows<W, S> {
    pub const fn new() -> Self {
        Self { shells: Vec::new(), service: None }
    }

    pub fn eligible(&self, accepts: impl Fn(&W) -> bool) -> Option<&W> {
        self.shells.iter().find(|w| accepts(w))
    }

    pub fn register(&mut self, window: W, serve: impl FnOnce() -> S) {
        self.service.get_or_insert_with(serve);
        self.shells.push(window);
    }

    pub fn service(&mut self) -> Option<&mut S> {
        self.service.as_mut()
    }

    /// True when the native views must be released, including on a handoff.
    pub fn close(&mut self, closed: impl Fn(&W) -> bool) -> bool {
        let Some(i) = self.shells.iter().position(closed) else { return false };
        self.shells.remove(i);
        if self.shells.is_empty() {
            self.service = None;
        }
        true
    }
}

/// A native host can take over only an idle, unwatched agent browser.
pub fn can_host(info: &super::protocol::InfoReply) -> Result<(), &'static str> {
    if !info.agent {
        return Err("someone's own Emission has the Bot's profile");
    }
    if info.hosted {
        return Err("another app hosts the Bot's browser");
    }
    if info.watchers > 0 {
        return Err("someone's watching the Bot's browser");
    }
    if !info.idle_s.is_finite() || info.idle_s < 5.0 {
        return Err("the Bot's browser is busy");
    }
    Ok(())
}

/// What a Bot's told of its browser opened again (its tabs restored from their addresses), by why its last one went
/// (keep_pages' why: "idle", "moved", "window_closed", else a restart); None if it had no pages or its owner closed it.
pub fn reopened_note(urls: &[String], why: Option<&str>) -> Option<String> {
    (!urls.is_empty() && why != Some("owner")).then(|| {
        let first: Vec<&str> = urls.iter().take(10).map(String::as_str).collect();
        format!(
            "{}: its pages were opened again from their addresses, in new tabs (what was typed in them, and their \
             history, is gone): {}",
            match why {
                Some("idle") => "This browser was closed after going unused for a while",
                Some("window_closed") => "The Baude window hosting this browser closed",
                Some("moved") => "This browser moved into Baude",
                _ => "This browser was restarted (Baude or its host restarted)",
            },
            first.join(", ")
        )
    })
}

/// What the Bot's to be told about its browser, kept till it is: Some("") once it's told; None, read.
pub fn pending_note(pid: &str, note: Option<&str>, slot: &str) -> Option<String> {
    let path = data_home().join("profiles").join(format!("{pid}.{slot}"));
    match note {
        None => fs::read_to_string(&path)
            .ok()
            .map(|t| t.trim().to_string())
            .filter(|t| !t.is_empty()),
        Some("") => {
            let _ = fs::remove_file(&path);
            None
        }
        Some(note) => {
            let _ = fs::create_dir_all(path.parent().expect("a folder"));
            let _ = fs::write(&path, note);
            None
        }
    }
}

/// A phone's word on pid's browser (the daemon's phone_note) put in its pending note, in place of what a phone said
/// last (kept in <pid>.phone, as the daemon keeps it when no Emission's running), or ("") taken out: the note now.
pub fn phone_note(pid: &str, note: &str) -> Option<String> {
    let path = data_home().join("profiles").join(format!("{pid}.phone"));
    let last = fs::read_to_string(&path).unwrap_or_default();
    let before = pending_note(pid, None, "note").unwrap_or_default();
    let now = if !last.is_empty() && before.contains(&last) {
        before.replace(&last, note)
    } else {
        [before.as_str(), note]
            .into_iter()
            .filter(|n| !n.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let now = now.split_whitespace().collect::<Vec<_>>().join(" ");
    pending_note(pid, Some(&now), "note");
    if note.is_empty() {
        let _ = fs::remove_file(&path);
    } else {
        let _ = fs::create_dir_all(path.parent().expect("a folder"));
        let _ = fs::write(&path, note);
    }
    (!now.is_empty()).then_some(now)
}

/// Where the Emission that has pid's profile takes requests.
pub fn profile_socket(pid: &str) -> std::io::Result<PathBuf> {
    let mut sha = Sha1::new();
    sha.update(format!("{}\0{pid}", data_home().display()).as_bytes());
    let hex: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
    let name = format!("{}.sock", &hex[..20]);
    let runtime = crate::connection::runtime_dir()?;
    let base = std::path::absolute(runtime.join("emission")).unwrap_or(runtime.join("emission"));
    let base = if base.join(&name).as_os_str().len() > 100 {
        #[cfg(unix)]
        let uid = rustix::process::getuid().as_raw();
        #[cfg(not(unix))]
        let uid = 0;
        PathBuf::from("/tmp").join(format!("emission-{uid}"))
    } else {
        base
    };
    fs::create_dir_all(&base)?;
    #[cfg(unix)]
    {
        // (a folder in /tmp another user could have made first: this user's own and closed to others, or none)
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let meta = fs::symlink_metadata(&base)?;
        if !meta.is_dir() || meta.uid() != rustix::process::getuid().as_raw() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                format!("{} isn't this user's own folder", base.display()),
            ));
        }
        fs::set_permissions(&base, fs::Permissions::from_mode(0o700))?;
    }
    Ok(base.join(name))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Tried again till it's so, as a window tries for the home socket: a program another test is starting holds a place
    /// let go of here a moment longer.
    #[cfg(unix)]
    fn in_time(mut ok: impl FnMut() -> bool) -> bool {
        (0..500).any(|_| ok() || { std::thread::sleep(std::time::Duration::from_millis(10)); false })
    }

    /// Run again as a second process by the test below: it serves the home socket if it can, says whether it does, and
    /// does till its input ends.
    #[cfg(unix)]
    #[test]
    fn a_second_process_at_home() {
        let Some(at) = std::env::var_os("BAUDE_TEST_HOME") else { return };
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let home = AtHome::take(&std::path::PathBuf::from(at).join("home.sock"), &tx).unwrap();
        println!("\nhas it: {}", home.is_some());
        let _ = std::io::stdin().read_line(&mut String::new());
    }

    /// Run again as a process with a data folder of its own by the test below.
    #[test]
    fn panes_in_a_data_folder_of_its_own() {
        if std::env::var_os("BAUDE_TEST_PANES").is_none() {
            return;
        }
        // (two panes' as they were called, a second Baude's, out of order, and a person's own profile)
        let ids: Vec<_> = ["Frame 4294967297 · 1 · 2", "Frame 4294967297 · 2", "Frame 2 · 1", "Frame 4294967297 · 1"].map(add_profile).into();
        let first = pane_profile().unwrap();
        assert_eq!(first, ("Browser pane 1".into(), ids[3].clone()), "the first pane has the sign-ins it had");
        assert_eq!(pane_profile().unwrap(), ("Browser pane 2".into(), ids[1].clone()));
        assert_eq!(profile_id("Browser pane 3"), Some(ids[0].clone()));
        assert_eq!(profile_id("Frame 2 · 1"), Some(ids[2].clone()), "a name a person gave is theirs");
        unlock_profile(&first.1);
        assert_eq!(pane_profile(), Some(first), "closed and opened again, it's the same one");
        // (the third is another Baude's)
        let _other = locked(&data_home().join("profiles").join(format!("{}.lock", ids[0]))).unwrap();
        #[cfg(unix)]
        assert_eq!(pane_profile().unwrap().0, "Browser pane 4");
        println!("\nchecked");
    }

    /// Given browser panes' profiles named by their windows' numbers, when panes are opened, then they're "Browser pane
    /// 1", 2… with the sign-ins they had, and never one another pane or Baude has open (BaudeInternal#827).
    #[test]
    fn a_browser_pane_has_a_readable_profile_and_keeps_its_sign_ins() {
        let temp = tempfile::tempdir().unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["panes_in_a_data_folder_of_its_own", "--nocapture"])
            .env("BAUDE_TEST_PANES", "1")
            .env("XDG_DATA_HOME", temp.path())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&out.stdout);
        assert!(out.status.success() && said.contains("checked"), "{said}{}", String::from_utf8_lossy(&out.stderr));
    }

    #[cfg(unix)]
    #[test]
    fn a_live_processs_home_socket_isnt_taken_and_is_once_its_gone() {
        use std::{io::{BufRead, BufReader}, process::{Child, Command, Stdio}};
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("home.sock");
        let start = || -> (Child, bool) {
            let mut child = Command::new(std::env::current_exe().unwrap())
                .args(["a_second_process_at_home", "--nocapture"])
                .env("BAUDE_TEST_HOME", temp.path())
                .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
            let said = BufReader::new(child.stdout.as_mut().unwrap()).lines().map_while(Result::ok).find_map(|l| l.strip_prefix("has it: ").map(|l| l == "true"));
            (child, said.unwrap())
        };
        let end = |mut child: Child| {
            drop(child.stdin.take());
            child.wait().unwrap();
        };
        let reached = || std::os::unix::net::UnixStream::connect(&path).is_ok();
        let (mut first, has) = start();
        assert!(has && reached());
        let (second, has) = start();
        assert!(!has, "the first's alive");
        end(second);
        assert!(reached(), "the first is still where it's looked for");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let mut ours = None;
        AtHome::keep(&mut ours, &path, &tx).unwrap();
        assert!(ours.is_none());
        // (killed, not closed: its socket file stays, its place doesn't. Its input's held till it's gone: wait closes
        // it, and a kill that hasn't landed yet would find it closing as it does at its input's end)
        let input = first.stdin.take();
        first.kill().unwrap();
        first.wait().unwrap();
        drop(input);
        assert!(!reached(), "it's gone");
        assert!(path.exists(), "its socket file stays");
        AtHome::keep(&mut ours, &path, &tx).unwrap();
        assert!(ours.is_some() && reached(), "taken the next time it's looked");
        let (third, has) = start();
        assert!(!has);
        end(third);
        drop(ours);
        assert!(!path.exists());
        let mut fourth = None;
        assert!(in_time(|| {
            let (child, has) = start();
            if has { fourth = Some(child) } else { end(child) }
            has
        }) && reached());
        end(fourth.unwrap());
    }

    #[cfg(unix)]
    #[test]
    fn a_baude_from_before_the_place_was_held_is_left_its_socket_and_followed() {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("home.sock");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let older = || crate::lines::Server::listen(path.clone(), "home", tx.clone()).unwrap();
        let reached = || std::os::unix::net::UnixStream::connect(&path).is_ok();
        let (mut ours, keep) = (None, |ours: &mut Option<AtHome>| AtHome::keep(ours, &path, &tx).unwrap());
        let taken = |ours: &mut Option<AtHome>| in_time(|| {
            keep(ours);
            ours.is_some()
        });
        let first = older();
        keep(&mut ours);
        assert!(ours.is_none() && reached(), "it was there before");
        drop(first);
        assert!(taken(&mut ours));
        // (it puts its own over ours, and takes that away as it goes)
        let second = older();
        keep(&mut ours);
        assert!(ours.is_none() && reached());
        drop(second);
        assert!(!reached());
        assert!(taken(&mut ours) && reached());
    }

    #[cfg(unix)]
    #[test]
    fn a_window_shows_a_bots_browser_with_or_without_the_home_socket() {
        let temp = tempfile::tempdir().unwrap();
        let folder = temp.path().join("missing");
        let path = folder.join("home.sock");
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let serve = || {
            let mut home = None;
            (AtHome::keep(&mut home, &path, &tx).is_ok(), home)
        };
        let mut hosts = HostWindows::new();
        hosts.register(1, serve);
        assert!(hosts.service().unwrap().1.is_none());
        assert_eq!(hosts.eligible(|_| true), Some(&1));
        std::fs::create_dir(&folder).unwrap();
        AtHome::keep(&mut hosts.service().unwrap().1, &path, &tx).unwrap();
        assert!(std::os::unix::net::UnixStream::connect(&path).is_ok());
        assert!(hosts.close(|_| true));
        assert!(!path.exists() && hosts.service().is_none(), "the last window closed");
    }

    #[test]
    fn native_host_hands_off_and_releases_the_last_listener() {
        let listener = std::rc::Rc::new(());
        let mut hosts = HostWindows::new();
        assert_eq!(hosts.eligible(|_| true), None);
        hosts.register(1, || listener.clone());
        hosts.register(2, || panic!("duplicate listener"));
        assert_eq!(hosts.eligible(|_| true), Some(&1));
        assert!(hosts.close(|w| *w == 1));
        assert_eq!(hosts.eligible(|_| true), Some(&2));
        hosts.register(3, || panic!("duplicate listener"));
        hosts.register(4, || panic!("duplicate listener"));
        assert_eq!(hosts.eligible(|w| *w > 2), Some(&3));
        assert!(hosts.close(|w| *w == 4));
        assert!(hosts.close(|w| *w == 2));
        assert_eq!(hosts.eligible(|_| true), Some(&3));
        assert_eq!(std::rc::Rc::strong_count(&listener), 2);
        assert!(hosts.close(|w| *w == 3));
        assert_eq!(std::rc::Rc::strong_count(&listener), 1);
        hosts.register(5, || listener.clone());
        assert!(!hosts.close(|w| *w == 2));
        assert_eq!(hosts.eligible(|_| true), Some(&5));
    }

    #[test]
    fn native_hosting_respects_active_browsers_and_reports_window_loss() {
        let mut info = super::super::protocol::InfoReply {
            agent: true, hosted: false, profile: "Example".into(), pid: 1,
            tabs: 2, idle_s: 5., watchers: 0, commit: None,
        };
        assert!(can_host(&info).is_ok());
        info.watchers = 1;
        assert!(can_host(&info).is_err());
        info.watchers = 0;
        info.idle_s = 4.9;
        assert!(can_host(&info).is_err());
        info.idle_s = 60.;
        info.hosted = true;
        assert!(can_host(&info).is_err());
        info.hosted = false;
        info.agent = false;
        assert!(can_host(&info).is_err());
        let urls = ["https://example.invalid/".to_owned()];
        let note = reopened_note(&urls, Some("window_closed")).unwrap();
        assert!(note.contains("window") && note.contains(&urls[0]));
        assert_ne!(Some(note), reopened_note(&urls, Some("idle")));
        assert!(reopened_note(&urls, Some("owner")).is_none());
    }

    #[test]
    fn ids_as_python_makes_them() {
        // (uuid5 of the profile space and "Default")
        assert_eq!(
            named_id(DEFAULT),
            Uuid::new_v5(&PROFILE_SPACE, b"Default").to_string()
        );
        assert_eq!(named_id(DEFAULT), "d2fc1f17-830c-5be0-87f4-f503058a443b");
        assert_eq!(
            bot_profile_id("abc"),
            Uuid::new_v5(&PROFILE_SPACE, b"bot:abc").to_string()
        );
    }
}

/// The id of a Bot's own profile on this host (made if it has none; named after the Bot, again if it's renamed;
/// name None: as it's named now).
pub fn bot_profile(bot_id: &str, name: Option<&str>) -> String {
    let pid = bot_profile_id(bot_id);
    changing(|| {
        let items = read_profiles();
        let mine = items.iter().find(|p| p.id == pid).cloned();
        if name.is_none() && mine.is_some() {
            return;
        }
        let label: String = name
            .unwrap_or("Bot")
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(60)
            .collect();
        let mut taken: std::collections::HashSet<String> = items
            .iter()
            .filter(|p| p.id != pid)
            .map(|p| p.name.clone())
            .collect();
        taken.insert(DEFAULT.into());
        if let Some(mine) = &mine {
            let numbered = mine
                .name
                .strip_prefix(&format!("{label} "))
                .is_some_and(|n| !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()));
            if mine.name == label
                || (taken.contains(&label) && numbered && !taken.contains(&mine.name))
            {
                return;
            }
        }
        let (mut last, mut n) = (label.clone(), 2);
        while taken.contains(&last) {
            last = format!("{label} {n}");
            n += 1;
        }
        let mut items: Vec<Profile> = items.into_iter().filter(|p| p.id != pid).collect();
        items.push(Profile {
            name: last,
            id: pid.clone(),
            bot: Some(bot_id.to_string()),
        });
        let _ = write_profiles(&items);
        if mine.is_none() && leftovers().contains(&pid) {
            note_leftover(&pid, false);
        }
    });
    pid
}

/// Removed profiles whose folders may still be written to by pages that were closing: deleted again later.
pub fn leftovers() -> Vec<String> {
    read_json::<Vec<String>>(&data_home().join("removed.json"))
        .map(|a| {
            a.iter()
                .filter_map(|s| Uuid::parse_str(s).ok().map(|u| u.to_string()))
                .collect()
        })
        .unwrap_or_default()
}

pub fn note_leftover(pid: &str, add: bool) {
    let mut left: Vec<String> = leftovers().into_iter().filter(|i| i != pid).collect();
    if add {
        left.push(pid.into());
    }
    let _ = write_json(&data_home().join("removed.json"), &left);
}

/// Removed profiles' folders deleted again (none of their pages open now: each one's lock had first).
pub fn clear_leftovers() {
    for pid in leftovers() {
        let mine = HELD
            .lock()
            .expect("locks")
            .as_ref()
            .is_some_and(|h| h.contains_key(&pid));
        if mine || !lock_profile(&pid) {
            continue;
        }
        let folder = data_home().join("profiles").join(&pid);
        let _ = fs::remove_dir_all(&folder);
        if !folder.exists() {
            note_leftover(&pid, false);
        }
        let _ = fs::remove_file(data_home().join("profiles").join(format!("{pid}.lock")));
        unlock_profile(&pid);
    }
}

#[cfg(unix)]
#[derive(Deserialize)]
#[serde(untagged)]
enum ProfileCallReply<Res> {
    Error(ErrorReply),
    Ok(Res),
}

/// msg to the Emission that has pid's profile: its answer, or why there's none (it said what went wrong, or none's
/// there).
#[cfg(unix)]
pub fn call<Req: Serialize, Res: DeserializeOwned>(
    pid: &str,
    msg: &Req,
    timeout: std::time::Duration,
) -> Result<Res, String> {
    let got: ProfileCallReply<Res> = crate::lines::ask_typed(
        &profile_socket(pid).map_err(|e| e.to_string())?,
        msg,
        timeout,
    )
    .map_err(|e| match e.kind() {
        std::io::ErrorKind::InvalidData | std::io::ErrorKind::UnexpectedEof => {
            "lost the connection to the browser before it answered".to_string()
        }
        _ => e.to_string(),
    })?;
    match got {
        ProfileCallReply::Error(e) => Err(e.error),
        ProfileCallReply::Ok(v) => Ok(v),
    }
}

/// (Off Unix, no profile has a socket (lines::Server listens on Unix sockets): none answers, as none's there.)
#[cfg(not(unix))]
pub fn call<Req: Serialize, Res: DeserializeOwned>(
    _pid: &str,
    _msg: &Req,
    _timeout: std::time::Duration,
) -> Result<Res, String> {
    Err("no browser answers here: its socket is Unix's".to_string())
}

/// (Off Unix: never taken, as no Emission listens for it.)
#[cfg(not(unix))]
pub fn hand_over(_pid: &str, _urls: &[String]) -> bool {
    false
}

/// urls opened in the Emission that has pid's profile: whether it took them.
#[cfg(unix)]
pub fn hand_over(pid: &str, urls: &[String]) -> bool {
    if crate::links::kept_in().is_some() {
        return false;
    }
    call::<_, OkReply>(
        pid,
        &OpenRequest {
            op: "open".into(),
            urls: urls.to_vec(),
        },
        std::time::Duration::from_secs(10),
    )
    .is_ok_and(|got| got.ok)
}
