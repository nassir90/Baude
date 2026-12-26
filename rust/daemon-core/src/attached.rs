//! Files sent to a chat with a message (attach_file, BaudeInternal#771): whatever their kind and size, each kept in the
//! chat's own folder on its host (attachments/CHAT in the host's state), for its agent to open by the path its message
//! names. One comes a piece at a time, in order, into a file of a temporary name; it has its own name only once all of
//! it is here and its sha256 is the one its sender says. A transfer cut short goes on from where it was, and is cleaned
//! up once it's given up or nothing's come of it for STALE.
//!
//! What a sender (a mesh member's head, too) can have done here: a file made in the folder of a chat it may message,
//! readable by this user alone, never one it may run, never in place of one there. The name's the host's to make safe
//! (safe_name); nothing given is used as a path.

use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    time::{Duration, SystemTime},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{Outgoing, types as wire};
use ring::digest;
use serde_json::{Value, json};

use crate::{
    agent_access::{self, Writer},
    server::{Req, Server, failed},
    wording::say_with,
};

/// The free space a file taken leaves on the disk.
pub(crate) const FLOOR: u64 = 1_000_000_000;
/// How long a transfer nothing comes of is kept for its sender to go on with.
const STALE: Duration = Duration::from_secs(3 * 24 * 3600);
/// A name's longest, in bytes (a file system's own is 255, a number put in it and a temporary one's ends with it).
const NAME_MAX: usize = 150;
/// A chat's transfers going on at once (its messages have at most 10 files each).
const TRANSFERS_MAX: usize = 100;

/// Where a chat's are kept: in the host's state, or, for a chat whose agent is contained, in a folder of their own beside
/// it, as that agent may read nothing of the host's state (policy::secret_folders).
pub(crate) fn place(dir: &Path, contained: bool) -> PathBuf {
    if !contained {
        return dir.to_owned();
    }
    let mut name = dir.file_name().unwrap_or_default().to_owned();
    name.push("-files");
    dir.with_file_name(name)
}

/// Both places a chat's may be: what contains it may have changed since.
pub(crate) fn places(dir: &Path) -> [PathBuf; 2] {
    [false, true].map(|contained| place(dir, contained))
}

/// The chats' folders of them.
fn root(dir: &Path) -> PathBuf {
    dir.join("attachments")
}

/// A chat's folder of them.
pub(crate) fn folder(dir: &Path, sid: &str) -> PathBuf {
    root(dir).join(sid)
}

/// A chat's folder made, if it isn't there; an error if something else is there (a link out of it, say).
fn made(dir: &Path, sid: &str) -> io::Result<PathBuf> {
    let folder = folder(dir, sid);
    for at in [dir.to_owned(), root(dir), folder.clone()] {
        match crate::platform::mkdir_mode(&at, false, 0o700) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        if !fs::symlink_metadata(&at)?.is_dir() {
            return Err(io::Error::other(format!("{} isn't a folder", at.display())));
        }
    }
    Ok(folder)
}

/// A file's name as it's kept: its last part only, letters, digits and . _ - + @ (anything else a _), no dot first, not
/// one Windows keeps for a device, NAME_MAX bytes at most (its extension kept).
fn safe_name(given: &str) -> String {
    let last = given.rsplit(['/', '\\']).next().unwrap_or_default();
    // (accents as macOS writes them, apart from their letters, are kept)
    let fine = |c: char| c.is_alphanumeric() || "._-+@".contains(c) || ('\u{300}'..='\u{36f}').contains(&c);
    let name: String = last.chars().map(|c| if fine(c) { c } else { '_' }).collect();
    let name = name.trim_start_matches('.').trim_end_matches('.');
    let (stem, ext) = parts(name);
    let ext: String = ext.chars().take(16).collect();
    let mut stem = stem.to_owned();
    while stem.len() + ext.len() > NAME_MAX {
        stem.pop();
    }
    let device = {
        let s = stem.split('.').next().unwrap_or_default().to_ascii_uppercase();
        matches!(s.as_str(), "CON" | "PRN" | "AUX" | "NUL")
            || s.len() == 4 && (s.starts_with("COM") || s.starts_with("LPT")) && s.as_bytes()[3].is_ascii_digit()
    };
    match (stem.is_empty(), device) {
        (true, _) => format!("file{ext}"),
        (_, true) => format!("_{stem}{ext}"),
        _ => format!("{stem}{ext}"),
    }
}

/// A name's stem, and its extension with the dot.
fn parts(name: &str) -> (&str, &str) {
    name.rfind('.').filter(|at| *at > 0).map_or((name, ""), |at| name.split_at(at))
}

/// A transfer going on: how big its file is, how much of it is in its temporary file, and the sha256 of that. (Nothing's
/// held open between two pieces: a chat deleted, or a transfer left, keeps nothing.)
struct Going {
    size: u64,
    have: u64,
    hash: digest::Context,
}

type Transfers = BTreeMap<PathBuf, Arc<Mutex<Option<Going>>>>;
/// Those since the host started, by their temporary files: one's pieces are taken one at a time, whichever connection
/// each is on.
static GOING: Mutex<Transfers> = Mutex::new(Transfers::new());

fn transfers() -> MutexGuard<'static, Transfers> {
    GOING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// A piece of a file, or none (how much of it is here asked, or it's given up), as it's asked of the host.
pub(crate) struct Piece {
    dir: PathBuf,
    host: String,
    sid: String,
    id: String,
    name: String,
    size: u64,
    offset: u64,
    data: Vec<u8>,
    sha256: Option<String>,
    dropped: bool,
    floor: u64,
    free: fn(&Path) -> Option<u64>,
}

/// What came of it: how much of the file is here, and where it is once it's whole.
#[derive(Debug, PartialEq)]
struct Took {
    have: u64,
    path: Option<PathBuf>,
}

/// attach_file, as far as the host's lock is needed: refused unless its sender may write to the chat, as a message to it
/// is (sessions.rs's input). What's left is a file's work, off the lock (Piece::answer).
pub(crate) fn asked(server: &Server, conn: u64, asked: &wire::AttachFile) -> Result<Piece, Outgoing> {
    let req = asked.req.clone().filter(Option::is_some);
    let no = |why: String| Outgoing::from(failed(req.clone(), why));
    let session = server.sessions.get(&asked.session).ok_or_else(|| no(format!("no session {}", asked.session)))?;
    Writer::from_connection(server, conn).check(server, session, false)
        .map_err(|cap| Outgoing::from(agent_access::refusal(server, req.clone(), cap)))?;
    if session.deleting.is_some() {
        return Err(no(say_with("host_errors.being_deleted", &[("session", asked.session.as_str().into())])));
    }
    let count = |n: Option<&baude_wire::Integer>| n.and_then(baude_wire::Integer::as_i64).and_then(|n| u64::try_from(n).ok());
    if !crate::state::is_id(&asked.id) {
        return Err(no("a file's id is a uuid".into()));
    }
    let data = asked.data.as_deref().map_or(Ok(Vec::new()), |d| STANDARD.decode(d));
    let (Some(size), Ok(data)) = (count(Some(&asked.size)), data) else {
        return Err(no("a file's size is a number, and its data base64".into()));
    };
    Ok(Piece {
        dir: place(&server.dir, crate::policy::contained(server, session)),
        host: server.name().to_owned(),
        sid: asked.session.clone(),
        id: asked.id.clone(),
        name: safe_name(&asked.name),
        size,
        offset: count(asked.offset.as_ref()).unwrap_or(0),
        data,
        sha256: asked.sha256.clone(),
        dropped: asked.drop == Some(true),
        floor: FLOOR,
        free: crate::health::disk_free,
    })
}

impl Piece {
    /// Whether it's only asked how much of the file is here (or it's given up): nothing after it on its connection waits
    /// for that, what's here of a big one being read again first if the host's started since.
    pub(crate) fn asks(&self) -> bool {
        self.data.is_empty() && self.sha256.is_none()
    }

    /// Taken, and what's said back.
    pub(crate) fn answer(self, req: Req) -> Outgoing {
        if self.asks() && !self.dropped {
            sweep(&self.dir, SystemTime::now());
        }
        match self.take() {
            Ok(took) => wire::FileAttached {
                req,
                session: self.sid,
                id: self.id,
                have: (took.have as i64).into(),
                path: took.path.map(|p| p.to_string_lossy().into_owned()),
                ..Default::default()
            }
            .into(),
            Err(why) => failed(req, why).into(),
        }
    }

    fn take(&self) -> Result<Took, String> {
        let folder = made(&self.dir, &self.sid).map_err(|e| self.unkept(&e))?;
        let part = folder.join(format!(".{}.part", self.id));
        loop {
            let held = {
                let mut all = transfers();
                if !all.contains_key(&part) && all.keys().filter(|p| p.starts_with(&folder)).count() >= TRANSFERS_MAX {
                    return Err(format!("{TRANSFERS_MAX} files are on their way to this chat already"));
                }
                all.entry(part.clone()).or_default().clone()
            };
            let mut going = held.lock().unwrap_or_else(PoisonError::into_inner);
            // (ended while it was waited for: what's come of it is looked at anew, not gone on with beside another)
            if !transfers().get(&part).is_some_and(|now| Arc::ptr_eq(now, &held)) {
                continue;
            }
            return self.taken(&folder, &part, &mut going);
        }
    }

    /// (going: held, so one piece of a file's taken at a time, whichever connection each is on)
    fn taken(&self, folder: &Path, part: &Path, going: &mut Option<Going>) -> Result<Took, String> {
        let end = |going: &mut Option<Going>| {
            *going = None;
            let _ = fs::remove_file(part);
            transfers().remove(part);
        };
        let changed = || say_with("attachments.changed", &[("name", self.name.as_str().into())]);
        if let Some((size, path)) = whole(folder, &self.id) {
            end(going);
            return if size == self.size { Ok(Took { have: size, path: Some(path) }) } else { Err(changed()) };
        }
        if self.dropped {
            end(going);
            return Ok(Took { have: 0, path: None });
        }
        if going.as_ref().is_some_and(|g| g.size != self.size) {
            return Err(changed());
        }
        // (its temporary file isn't as it was left: what's in it is read again)
        let there = fs::symlink_metadata(part).ok().filter(fs::Metadata::is_file).map(|m| m.len());
        if going.as_ref().is_some_and(|g| there != Some(g.have)) {
            *going = None;
        }
        if going.is_none() {
            *going = Some(begun(part, self.size).map_err(|e| {
                transfers().remove(part);
                self.unkept(&e)
            })?);
        }
        let now = going.as_mut().expect("begun");
        if let Err(why) = room((self.free)(folder), self.size, now.have, self.floor, &self.name, &self.host) {
            end(going);
            return Err(why);
        }
        // (a piece from another place than where it's got to: its sender told where that is)
        if self.offset != now.have {
            return Ok(Took { have: now.have, path: None });
        }
        if self.data.len() as u64 > self.size - now.have {
            end(going);
            return Err(changed());
        }
        if let Err(e) = opened(part).and_then(|mut file| file.write_all(&self.data)) {
            let why = self.unkept(&e);
            end(going);
            return Err(why);
        }
        now.hash.update(&self.data);
        now.have += self.data.len() as u64;
        let Some(sha256) = self.sha256.as_deref().filter(|_| now.have == self.size) else {
            return Ok(Took { have: now.have, path: None });
        };
        if !hex(now.hash.clone().finish().as_ref()).eq_ignore_ascii_case(sha256) {
            end(going);
            return Err(changed());
        }
        let named = name_it(folder, part, &self.name).and_then(|path| {
            let kept = format!("{} {}", self.size, file_name(&path));
            crate::state::write_strict(&record(folder, &self.id), kept.as_bytes(), Some(0o600)).map(|()| path)
        });
        let kept = named.map_err(|e| self.unkept(&e));
        end(going);
        kept.map(|path| Took { have: self.size, path: Some(path) })
    }

    /// Why the host couldn't keep it.
    fn unkept(&self, e: &io::Error) -> String {
        let (name, host) = (("name", self.name.as_str().into()), ("host", self.host.as_str().into()));
        if matches!(e.kind(), io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded) {
            return say_with("attachments.disk_full", &[name, host]);
        }
        say_with("attachments.not_kept", &[name, host, ("why", crate::state::os_text(e, None).into())])
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Where a whole file's size and name are kept, by its id: asked for again (the answer lost), it's answered as it was.
fn record(folder: &Path, id: &str) -> PathBuf {
    folder.join(format!(".{id}.done"))
}

/// One that's here whole: how big it was, and where it is.
fn whole(folder: &Path, id: &str) -> Option<(u64, PathBuf)> {
    let kept = fs::read_to_string(record(folder, id)).ok()?;
    let (size, name) = kept.split_once(' ')?;
    let path = folder.join(safe_name(name));
    let there = fs::symlink_metadata(&path).is_ok_and(|m| m.is_file());
    there.then_some((size.parse().ok()?, path))
}

/// A transfer's temporary file, to be added to; made if it isn't there, this user's to read alone. Never a link's or a
/// device's: an error.
fn opened(part: &Path) -> io::Result<File> {
    if fs::symlink_metadata(part).is_ok_and(|m| !m.is_file()) {
        return Err(io::Error::other(format!("{} isn't a file", part.display())));
    }
    let mut opts = OpenOptions::new();
    opts.read(true).append(true).create(true);
    // (nor one put there since it was looked at)
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600).custom_flags(libc::O_NOFOLLOW);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.custom_flags(windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT);
    }
    opts.open(part)
}

/// A transfer begun, or gone on with from what's in its temporary file (the host started again since).
fn begun(part: &Path, size: u64) -> io::Result<Going> {
    let mut file = opened(part)?;
    let mut hash = digest::Context::new(&digest::SHA256);
    let mut have = file.metadata()?.len();
    // (longer than the file: not it. One opened to be added to can't be cut short on Windows)
    if have > size {
        drop(file);
        fs::remove_file(part)?;
        file = opened(part)?;
        have = 0;
    }
    let mut buffer = vec![0; if have > 0 { 1 << 20 } else { 0 }];
    let mut read = 0;
    while read < have {
        let n = file.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        read += n as u64;
    }
    Ok(Going { size, have: read, hash })
}

/// The whole file given its name, or, one there already having it, the name with a number: never in its place.
fn name_it(folder: &Path, part: &Path, name: &str) -> io::Result<PathBuf> {
    let (stem, ext) = parts(name);
    for n in 1..10_000 {
        let path = folder.join(if n == 1 { name.to_owned() } else { format!("{stem}-{n}{ext}") });
        // (a link made fails if anything's there, a link itself too: nothing's looked at first and lost to another)
        match fs::hard_link(part, &path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            // (a disk without them: a new, empty file claims the name, and it's put over that)
            Err(_) => match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(_) => return fs::rename(part, &path).inspect_err(|_| drop(fs::remove_file(&path))).map(|()| path),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(e),
            },
        }
    }
    Err(io::Error::from(io::ErrorKind::AlreadyExists))
}

/// The transfers nothing's come of for STALE let go of, in every chat's folder: as the host starts, and as one begins.
pub(crate) fn sweep(dir: &Path, now: SystemTime) {
    for folder in fs::read_dir(root(dir)).into_iter().flatten().flatten() {
        if !folder.file_type().is_ok_and(|t| t.is_dir()) { continue; }
        for file in fs::read_dir(folder.path()).into_iter().flatten().flatten() {
            let name = file.file_name();
            if !name.to_str().is_some_and(|n| n.starts_with('.') && n.ends_with(".part")) { continue; }
            let old = file.metadata().and_then(|m| m.modified()).is_ok_and(|at| now.duration_since(at).is_ok_and(|d| d > STALE));
            if old {
                let _ = fs::remove_file(file.path());
            }
        }
    }
    // (those whose file's gone, a deleted chat's too, but for one a piece is being taken of)
    transfers().retain(|part, held| Arc::strong_count(held) > 1 || part.exists());
}

/// Whether a file can be kept (have of it here already), its disk having `free` left: floor's to stay free on it.
pub(crate) fn room(free: Option<u64>, size: u64, have: u64, floor: u64, name: &str, host: &str) -> Result<(), String> {
    match free {
        Some(free) if free < (size - have).saturating_add(floor) => Err(say_with("attachments.no_room", &[
            ("name", name.into()), ("host", host.into()),
            ("free", size_said(free).into()), ("size", size_said(size).into()), ("floor", size_said(floor).into()),
        ])),
        _ => Ok(()),
    }
}

/// A size as it's said ("1.2 GB").
fn size_said(bytes: u64) -> String {
    if bytes >= 1_000_000_000 {
        say_with("telemetry.size_gb", &[("gb", format!("{:.1}", bytes as f64 / 1e9).into())])
    } else {
        say_with("images.size_mb", &[("mb", format!("{:.1}", bytes as f64 / 1e6).into())])
    }
}

/// Whether an agent's reading a file its user attached: it isn't asked about, as they gave it that.
pub(crate) fn reads(dir: &Path, sid: &str, tool: &str, input: &Value) -> bool {
    // (a path of its own folder's is told by its agent alone: never by where the host runs)
    let Some(path) = input["file_path"].as_str().filter(|_| tool == "Read").map(Path::new).filter(|p| p.is_absolute()) else { return false };
    // (a link in place of the folder, or of the chats' all, leads elsewhere)
    let own = |at: &Path| fs::symlink_metadata(at).is_ok_and(|m| m.is_dir());
    if !own(&root(dir)) || !own(&folder(dir, sid)) {
        return false;
    }
    let (Ok(path), Ok(dir)) = (path.canonicalize(), dir.canonicalize()) else { return false };
    path.starts_with(folder(&dir, sid))
}

/// A PDF in a message to an agent that takes none as such (Codex, Antigravity, pi, Apple's): kept as a file, its place
/// said in its stead. (content: the message's, Claude Code's: any JSON, edited where it is)
pub(crate) fn documents_as_files(dir: &Path, host: &str, sid: &str, content: &mut Value) -> Result<(), String> {
    for block in content.as_array_mut().into_iter().flatten().filter(|b| b["type"] == "document") {
        let Some(data) = block["source"]["data"].as_str().and_then(|d| STANDARD.decode(d).ok()) else { continue };
        let piece = Piece {
            dir: dir.to_owned(),
            host: host.to_owned(),
            sid: sid.to_owned(),
            id: crate::state::new_id(),
            name: safe_name(block["title"].as_str().filter(|t| !t.is_empty()).unwrap_or("document.pdf")),
            size: data.len() as u64,
            offset: 0,
            sha256: Some(hex(digest::digest(&digest::SHA256, &data).as_ref())),
            data,
            dropped: false,
            floor: FLOOR,
            free: crate::health::disk_free,
        };
        let path = piece.take()?.path.unwrap_or_default();
        *block = json!({"type": "text", "text": baude_wire::text::attached_file(&path.to_string_lossy(), &size_said(piece.size), None)});
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ID: &str = "aaaaaaaa-0000-4000-8000-000000000001";
    const OTHER: &str = "aaaaaaaa-0000-4000-8000-000000000002";

    fn sha(data: &[u8]) -> String {
        hex(digest::digest(&digest::SHA256, data).as_ref())
    }

    /// A file's piece for the chat "tea", in dir.
    fn piece(dir: &Path, id: &str, name: &str, size: usize, offset: u64, data: &[u8], sha256: Option<String>) -> Piece {
        Piece {
            dir: dir.to_owned(), host: "desk".into(), sid: "tea".into(), id: id.into(), name: safe_name(name), size: size as u64,
            offset, data: data.to_vec(), sha256, dropped: false, floor: 0, free: |_| None,
        }
    }

    fn sent(dir: &Path, id: &str, name: &str, data: &[u8]) -> Result<PathBuf, String> {
        piece(dir, id, name, data.len(), 0, data, Some(sha(data))).take().map(|t| t.path.expect("whole"))
    }

    fn there(dir: &Path) -> Vec<String> {
        let mut all: Vec<_> = fs::read_dir(folder(dir, "tea")).into_iter().flatten().flatten().map(|e| e.file_name().into_string().unwrap()).collect();
        all.sort();
        all
    }

    #[test]
    fn a_name_is_made_a_safe_file_name() {
        for (given, kept) in [
            ("room.mp4", "room.mp4"),
            ("../../.ssh/authorized_keys", "authorized_keys"),
            ("/etc/passwd", "passwd"),
            ("..\\..\\Windows\\a.exe", "a.exe"),
            ("..", "file"),
            (".", "file"),
            ("", "file"),
            ("a/", "file"),
            (".bashrc", "bashrc"),
            ("...hidden", "hidden"),
            ("My room (1).mp4", "My_room__1_.mp4"),
            ("a\nb\0c\u{202e}4pm.sh", "a_b_c_4pm.sh"),
            ("$(rm -rf ~)`x`;'\".txt", "__rm_-rf____x____.txt"),
            ("NUL.txt", "_NUL.txt"),
            ("com1", "_com1"),
            ("Zürich 部屋.mov", "Zürich_部屋.mov"),
        ] {
            assert_eq!(safe_name(given), kept, "{given:?}");
        }
        let long = safe_name(&format!("{}.mp4", "部".repeat(400)));
        assert!(long.len() <= NAME_MAX && long.ends_with(".mp4"), "{long}");
    }

    #[test]
    fn a_file_comes_in_pieces_and_is_whole_only_at_the_end() {
        let dir = tempfile::tempdir().unwrap();
        let (dir, data) = (dir.path(), b"the whole of the room");
        assert_eq!(piece(dir, ID, "room.mp4", 21, 0, b"", None).take(), Ok(Took { have: 0, path: None }));
        assert_eq!(piece(dir, ID, "room.mp4", 21, 0, &data[..9], None).take(), Ok(Took { have: 9, path: None }));
        assert_eq!(there(dir), [format!(".{ID}.part")]);
        // (said again, its answer lost, or from too far on: where it's got to is said, nothing's written)
        assert_eq!(piece(dir, ID, "room.mp4", 21, 0, &data[..9], None).take(), Ok(Took { have: 9, path: None }));
        assert_eq!(piece(dir, ID, "room.mp4", 21, 15, &data[15..], None).take(), Ok(Took { have: 9, path: None }));
        // (the host started again meanwhile: gone on with)
        GOING.lock().unwrap().remove(&folder(dir, "tea").join(format!(".{ID}.part")));
        let path = folder(dir, "tea").join("room.mp4");
        let last = || piece(dir, ID, "room.mp4", 21, 9, &data[9..], Some(sha(data))).take();
        assert_eq!(last(), Ok(Took { have: 21, path: Some(path.clone()) }));
        assert_eq!(last(), Ok(Took { have: 21, path: Some(path.clone()) }));
        assert_eq!(fs::read(&path).unwrap(), data);
        assert_eq!(there(dir), [format!(".{ID}.done"), "room.mp4".into()]);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn an_empty_file_is_one_too() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(fs::read(sent(dir.path(), ID, "empty.txt", b"").unwrap()).unwrap(), b"");
    }

    #[test]
    fn a_name_there_already_is_never_written_over() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        assert_eq!(file_name(&sent(dir, ID, "room.mp4", b"first").unwrap()), "room.mp4");
        assert_eq!(file_name(&sent(dir, OTHER, "room.mp4", b"second").unwrap()), "room-2.mp4");
        assert_eq!(fs::read(folder(dir, "tea").join("room.mp4")).unwrap(), b"first");
    }

    #[cfg(unix)]
    #[test]
    fn no_link_leads_out_of_the_folder() {
        use std::os::unix::fs::symlink;
        let (dir, out) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let (dir, target) = (dir.path(), out.path().join("target"));
        fs::write(&target, "kept").unwrap();
        // (a link where its name goes: another name; one where its temporary file goes: taken away, not written through)
        let folder = made(dir, "tea").unwrap();
        symlink(&target, folder.join("room.mp4")).unwrap();
        symlink(out.path().join("made"), folder.join("new.mp4")).unwrap();
        assert_eq!(file_name(&sent(dir, ID, "room.mp4", b"new").unwrap()), "room-2.mp4");
        assert_eq!(file_name(&sent(dir, OTHER, "new.mp4", b"new").unwrap()), "new-2.mp4");
        let third = "aaaaaaaa-0000-4000-8000-000000000003";
        symlink(&target, folder.join(format!(".{third}.part"))).unwrap();
        assert!(sent(dir, third, "c.mp4", b"new").is_err());
        // (the chat's folder itself one, or the folder of them all)
        fs::rename(&folder, dir.join("was")).unwrap();
        symlink(out.path(), &folder).unwrap();
        assert!(sent(dir, ID, "d.mp4", b"new").is_err());
        fs::remove_file(&folder).unwrap();
        fs::remove_dir(root(dir)).unwrap();
        symlink(out.path(), root(dir)).unwrap();
        assert!(sent(dir, ID, "e.mp4", b"new").is_err());
        assert_eq!(fs::read_to_string(&target).unwrap(), "kept");
        assert_eq!(fs::read_dir(out.path()).unwrap().count(), 1);
    }

    #[test]
    fn a_disk_keeps_its_floor() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let with = |free: fn(&Path) -> Option<u64>, size: usize| Piece { floor: FLOOR, free, ..piece(dir, ID, "room.mp4", size, 0, b"", None) }.take();
        let why = with(|_| Some(4_000_000_000), 3_100_000_000).unwrap_err();
        for part in ["desk", "4.0 GB", "3.1 GB", "1.0 GB", "room.mp4"] {
            assert!(why.contains(part), "{why}");
        }
        assert_eq!(there(dir), [""; 0]);
        assert_eq!(with(|_| Some(4_000_000_000), 3_000_000_000), Ok(Took { have: 0, path: None }));
    }

    #[test]
    fn one_that_isnt_what_was_sent_is_let_go_of() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let why = piece(dir, ID, "room.mp4", 5, 0, b"wrong", Some(sha(b"right"))).take().unwrap_err();
        assert!(why.contains("room.mp4"), "{why}");
        assert_eq!(there(dir), [""; 0]);
        // (more than was said)
        assert!(piece(dir, ID, "room.mp4", 3, 0, b"wrong", None).take().is_err());
        assert_eq!(there(dir), [""; 0]);
        assert!(sent(dir, ID, "room.mp4", b"right").is_ok());
    }

    #[test]
    fn one_given_up_or_left_is_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let begin = || piece(dir, ID, "room.mp4", 9, 0, b"half", None).take().unwrap();
        begin();
        assert_eq!(Piece { dropped: true, ..piece(dir, ID, "room.mp4", 9, 0, b"", None) }.take(), Ok(Took { have: 0, path: None }));
        assert_eq!(there(dir), [""; 0]);
        begin();
        sweep(dir, SystemTime::now());
        assert_eq!(there(dir).len(), 1);
        sweep(dir, SystemTime::now() + STALE + Duration::from_secs(60));
        assert_eq!(there(dir), [""; 0]);
        assert_eq!(begin(), Took { have: 4, path: None });
    }

    #[test]
    fn one_id_is_one_file() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        piece(dir, ID, "room.mp4", 9, 0, b"half", None).take().unwrap();
        // (a smaller one of its id, while it's going and once it's whole: refused, the first left as it was)
        assert!(piece(dir, ID, "other.mp4", 2, 0, b"no", None).take().is_err());
        assert_eq!(piece(dir, ID, "room.mp4", 9, 4, b" room", Some(sha(b"half room"))).take().unwrap().have, 9);
        assert!(piece(dir, ID, "other.mp4", 2, 0, b"no", None).take().is_err());
        assert_eq!(fs::read(folder(dir, "tea").join("room.mp4")).unwrap(), b"half room");
    }

    #[test]
    fn whats_named_is_whats_in_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        piece(dir, ID, "room.mp4", 9, 0, b"half", None).take().unwrap();
        // (something else wrote to it: told where it is now, and it's not named by what was heard)
        let part = folder(dir, "tea").join(format!(".{ID}.part"));
        fs::write(&part, "halves").unwrap();
        let last = |offset| piece(dir, ID, "room.mp4", 9, offset, &b"half room"[offset as usize..], Some(sha(b"half room"))).take();
        assert_eq!(last(4), Ok(Took { have: 6, path: None }));
        assert!(last(6).is_err());
        assert_eq!(there(dir), [""; 0]);
        // (longer than the file: begun again)
        fs::write(&part, "something else").unwrap();
        assert_eq!(last(4), Ok(Took { have: 0, path: None }));
        assert_eq!(last(0).unwrap().have, 9);
    }

    #[test]
    fn pieces_and_a_drop_at_once_leave_a_whole_file_or_none() {
        let dir = tempfile::tempdir().unwrap();
        let (dir, data) = (dir.path(), (0..=255u8).cycle().take(4096).collect::<Vec<_>>());
        for _ in 0..20 {
            std::thread::scope(|s| {
                for _ in 0..2 {
                    s.spawn(|| {
                        let mut at = 0;
                        for _ in 0..2000 {
                            let to = (at + 256).min(4096);
                            let took = piece(dir, ID, "room.mp4", 4096, at as u64, &data[at..to], (to == 4096).then(|| sha(&data))).take();
                            match took {
                                Ok(Took { path: Some(_), .. }) => break,
                                Ok(took) => at = took.have as usize,
                                Err(_) => at = 0,
                            }
                        }
                    });
                }
                s.spawn(|| Piece { dropped: true, ..piece(dir, ID, "room.mp4", 4096, 0, b"", None) }.take());
            });
            for name in there(dir) {
                let path = folder(dir, "tea").join(&name);
                if name.starts_with("room") { assert_eq!(fs::read(&path).unwrap(), data); }
                fs::remove_file(path).unwrap();
            }
        }
    }

    #[test]
    fn a_chats_transfers_are_so_many_at_most() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let id = |n: usize| format!("aaaaaaaa-0000-4000-8000-{n:012}");
        for n in 0..TRANSFERS_MAX {
            piece(dir, &id(n), "room.mp4", 9, 0, b"half", None).take().unwrap();
        }
        assert!(piece(dir, &id(TRANSFERS_MAX), "room.mp4", 9, 0, b"half", None).take().is_err());
        assert_eq!(there(dir).len(), TRANSFERS_MAX);
        // (its chat deleted: none's kept count of)
        fs::remove_dir_all(folder(dir, "tea")).unwrap();
        sweep(dir, SystemTime::now());
        assert!(!transfers().keys().any(|p| p.starts_with(dir)));
    }

    #[test]
    fn a_pdf_for_an_agent_that_takes_none_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let mut content = json!([
            {"type": "text", "text": "Read this"},
            {"type": "document", "title": "Lease 2027.pdf", "source": {"type": "base64", "media_type": "application/pdf", "data": STANDARD.encode(b"%PDF-1.4")}},
        ]);
        documents_as_files(dir.path(), "desk", "tea", &mut content).unwrap();
        let path = folder(dir.path(), "tea").join("Lease_2027.pdf");
        assert_eq!(content[1]["type"], "text");
        assert!(content[1]["text"].as_str().unwrap().contains(path.to_str().unwrap()), "{content}");
        assert_eq!(fs::read(path).unwrap(), b"%PDF-1.4");
    }

    #[test]
    fn its_agent_reads_what_was_attached_unasked_and_nothing_else() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        let path = sent(dir, ID, "room.txt", b"hello").unwrap();
        fs::write(dir.join("secret"), "no").unwrap();
        let reads = |tool: &str, path: &Path| reads(dir, "tea", tool, &json!({"file_path": path}));
        assert!(reads("Read", &path));
        assert!(!reads("Write", &path));
        assert!(!reads("Read", &dir.join("secret")));
        assert!(!reads("Read", &folder(dir, "tea").join("../../secret")));
        assert!(!reads("Read", Path::new("room.txt")));
        #[cfg(unix)]
        {
            // (its folder put elsewhere by a link)
            let out = tempfile::tempdir().unwrap();
            fs::write(out.path().join("key"), "no").unwrap();
            fs::remove_dir_all(folder(dir, "tea")).unwrap();
            std::os::unix::fs::symlink(out.path(), folder(dir, "tea")).unwrap();
            assert!(!reads("Read", &folder(dir, "tea").join("key")));
        }
    }
}
