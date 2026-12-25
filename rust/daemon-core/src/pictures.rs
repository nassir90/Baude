//! The pictures and videos asks and tasks' output show, taken as they're given (BaudeInternal#771): by their bytes, or
//! as a file on this host, copied whatever its size, a part at a time, off the host's lock and before the request that
//! names it is taken (copied). Only a program on the host itself may name one: it could read the file anyway, but for an
//! agent's in a sandbox (kept); another host's couldn't. And sent a part at a time (part).

use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    path::{Path, PathBuf},
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::{Request, types as wire};
use ring::digest;

use crate::{imagehead, server::Host, wording::say_with};

/// The most of one sent in an answer.
const PART: u64 = 4 << 20;
/// The most of one sent to a head that doesn't ask for it in parts (as one before BaudeInternal#771).
const WHOLE: u64 = 20_000_000;

/// The files a request's pictures are, copied for it, by the path it gives each: or why one couldn't be.
pub(crate) type Copied = BTreeMap<String, Result<Copy, String>>;

/// A copy of a picture's file in the host's own folder, gone once it's let go of: what keeps it has it by a name of its own.
#[derive(Debug)]
pub(crate) struct Copy {
    at: PathBuf,
    about: About,
}

impl Drop for Copy {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.at);
    }
}

/// What a picture is: its kind, its bytes, its width and height if they could be read, its bytes' sha256.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct About {
    pub mime: &'static str,
    pub size: u64,
    pub shape: Option<(u32, u32)>,
    pub sha: String,
}

/// A picture as it's given, to be kept.
pub(crate) enum Given<'a> {
    Bytes(Vec<u8>, About),
    Copied(&'a Copy),
}

impl<'a> Given<'a> {
    /// A request's picture (its name checked by its caller), or why it can't be shown.
    pub(crate) fn of(p: &wire::InboxPictureData, copied: Option<&'a Copied>) -> Result<Self, String> {
        if let Some(path) = &p.path {
            return match copied.and_then(|c| c.get(path)) {
                Some(Ok(copy)) => Ok(Self::Copied(copy)),
                Some(Err(why)) => Err(why.clone()),
                None => Err(say_with("inbox.picture_elsewhere", &[("name", p.name.as_str().into())])),
            };
        }
        let bad = || say_with("inbox.bad_picture", &[("name", p.name.as_str().into())]);
        let data = STANDARD.decode(p.data.as_deref().unwrap_or_default()).map_err(|_| bad())?;
        let about = about(&mut io::Cursor::new(&data)).ok().flatten().ok_or_else(bad)?;
        Ok(Self::Bytes(data, about))
    }

    pub(crate) fn about(&self) -> &About {
        match self {
            Self::Bytes(_, about) => about,
            Self::Copied(copy) => &copy.about,
        }
    }

    /// Kept at path, where there's none yet.
    pub(crate) fn put(&self, path: &Path) -> io::Result<()> {
        match self {
            Self::Bytes(data, _) => crate::state::write_strict(path, data, None),
            Self::Copied(copy) => fs::hard_link(&copy.at, path).or_else(|e| {
                // (a disk with no hard links: the copy itself, in the same folder of the host's; not over one there already)
                if path.exists() { return Err(e); }
                fs::rename(&copy.at, path)
            }),
        }
    }
}

/// The files a request's pictures are given as, copied off the lock before it's taken (Server.copied): none of another
/// host's request.
pub(crate) async fn copied(host: &Host, conn: u64, request: &Request) {
    let (pictures, most) = match request {
        Request::InboxRaise(r) => (r.pictures.as_ref().and_then(Option::as_ref), crate::inbox::PICTURES_MAX),
        Request::InboxRevise(r) => (r.pictures.as_ref().and_then(Option::as_ref), crate::inbox::PICTURES_MAX),
        Request::TaskReport(r) => (r.pictures.as_ref(), crate::tasks::PICTURES_KEPT),
        _ => return,
    };
    let given: Vec<(String, String)> = pictures.into_iter().flatten().filter_map(|p| Some((p.path.clone()?, p.name.clone()))).collect();
    // (more than are taken: refused as it's looked at, none copied for that)
    if given.is_empty() || pictures.is_some_and(|p| p.len() > most) {
        return;
    }
    let (dir, name, kept) = {
        let server = host.lock().unwrap();
        // (a chat's own tools are on this host, whoever started the chat)
        if !server.connections.contains_key(&conn) || crate::inbox::tunneled(&server, conn) {
            return;
        }
        (server.dir.clone(), server.name().to_owned(), kept(&server, conn))
    };
    let copies = tokio::task::spawn_blocking(move || {
        let into = folder(&dir);
        given.into_iter().map(|(path, called)| {
            // (where it is, not a link to it: what's looked at is what's copied)
            let at = crate::state::real(Path::new(&path));
            let copy = match &kept {
                Some(kept) if crate::policy::secret(&dir, &at) && !kept.own.as_ref().is_some_and(|own| at.starts_with(own)) => {
                    Err(format!("{called}: {}", kept.why))
                }
                Some(_) if Path::new(&path).is_absolute() => copy(&at, &called, &into, &name, crate::health::disk_free),
                _ => copy(Path::new(&path), &called, &into, &name, crate::health::disk_free),
            };
            (path, copy)
        }).collect::<Copied>()
    });
    if let Ok(copies) = copies.await {
        host.lock().unwrap().copied.insert(conn, copies);
    }
}

/// What a connection below Host Write isn't given of this host's files: its private folders (policy::secret), which an
/// agent's sandbox keeps from it too.
struct Kept {
    /// The one in them it may read: a Bot's own docs.
    own: Option<PathBuf>,
    why: String,
}

fn kept(server: &crate::server::Server, conn: u64) -> Option<Kept> {
    let needs = crate::access::Level::HostWrite;
    if server.allowed(conn, needs, None) {
        return None;
    }
    let acting = server.connections[&conn].acting.as_ref().and_then(|id| server.sessions.get(id));
    let own = acting.filter(|s| s.meta.bot.is_some()).map(|s| crate::state::real(&crate::state::bot_dir(&server.dir, &s.meta).join("docs")));
    Some(Kept { own, why: crate::access::denied(server, None, needs).detail.unwrap_or_default() })
}

/// Where they're copied to, till what's asked is done.
fn folder(dir: &Path) -> PathBuf {
    dir.join("incoming")
}

/// Those a host that stopped amid one left, removed as it starts.
pub(crate) fn clear(dir: &Path) {
    let _ = fs::remove_dir_all(folder(dir));
}

/// path's file copied into a folder of the host's own, and what it is.
fn copy(path: &Path, name: &str, into: &Path, host: &str, free: fn(&Path) -> Option<u64>) -> Result<Copy, String> {
    let unread = |e: io::Error| format!("{name}: {}", crate::state::os_text(&e, None));
    let there = fs::metadata(path).map_err(unread)?;
    if !path.is_absolute() || !there.is_file() {
        return Err(say_with("inbox.not_a_file", &[("name", name.into())]));
    }
    crate::platform::mkdir_mode(into, true, 0o700).map_err(unread)?;
    crate::attached::room(free(into), there.len(), 0, crate::attached::FLOOR, name, host)?;
    let at = into.join(crate::state::new_id());
    // (removed however this goes on, its Drop's)
    let mut copy = Copy { at, about: About { mime: "", size: 0, shape: None, sha: String::new() } };
    // (a clone, on a disk that can: no bytes copied)
    fs::copy(path, &copy.at).map_err(unread)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&copy.at, fs::Permissions::from_mode(0o600)).map_err(unread)?;
    }
    let read = File::open(&copy.at).and_then(|mut f| about(&mut f)).map_err(unread)?;
    copy.about = read.ok_or_else(|| say_with("inbox.bad_picture", &[("name", name.into())]))?;
    Ok(copy)
}

/// What's in a picture's file, read a part at a time; None if it's no picture or video that's shown.
fn about(file: &mut (impl Read + Seek)) -> io::Result<Option<About>> {
    let mut head = Vec::new();
    file.by_ref().take(1 << 20).read_to_end(&mut head)?;
    let Some(mime) = imagehead::mime_of(&head) else { return Ok(None) };
    let size = file.seek(SeekFrom::End(0))?;
    let shape = if mime == "video/mp4" { imagehead::mp4_shape(file, size)? } else { imagehead::size_of(&head, mime) };
    file.seek(SeekFrom::Start(0))?;
    let (mut hash, mut buffer) = (digest::Context::new(&digest::SHA256), vec![0; 1 << 20]);
    loop {
        match file.read(&mut buffer)? {
            0 => break,
            n => hash.update(&buffer[..n]),
        }
    }
    Ok(Some(About { mime, size, shape, sha: hex::encode(hash.finish().as_ref()) }))
}

/// Part of a kept picture, as a head asks for it: its bytes, and how many all of it is.
pub(crate) fn part(path: &Path, name: &str, offset: u64, limit: Option<u64>) -> Result<(Vec<u8>, u64), String> {
    let read = || -> io::Result<Option<(Vec<u8>, u64)>> {
        let mut file = File::open(path)?;
        let size = file.metadata()?.len();
        if limit.is_none() && size > WHOLE {
            return Ok(None);
        }
        file.seek(SeekFrom::Start(offset.min(size)))?;
        let mut data = Vec::new();
        file.take(limit.map_or(WHOLE, |n| n.clamp(1, PART))).read_to_end(&mut data)?;
        Ok(Some((data, size)))
    };
    read().map_err(|e| crate::state::os_text(&e, None))?.ok_or_else(|| say_with("inbox.update_to_see", &[("name", name.into())]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A video's file: what's in it (junk of n bytes), then its index at its end, as a phone writes one.
    fn clip(n: usize) -> Vec<u8> {
        let mut tkhd = vec![0; 84];
        tkhd[41] = 1; // (its matrix: not turned)
        tkhd[76..80].copy_from_slice(&(1280u32 << 16).to_be_bytes());
        tkhd[80..84].copy_from_slice(&(720u32 << 16).to_be_bytes());
        let framed = |kind: &[u8; 4], inside: Vec<u8>| [&(inside.len() as u32 + 8).to_be_bytes()[..], kind, &inside].concat();
        let index = framed(b"moov", framed(b"trak", framed(b"tkhd", tkhd)));
        [framed(b"ftyp", b"mp42\0\0\0\0".to_vec()), framed(b"mdat", vec![7; n]), index].concat()
    }

    fn roomy(_: &Path) -> Option<u64> {
        Some(u64::MAX / 2)
    }

    fn given(path: Option<&str>, data: Option<&[u8]>) -> wire::InboxPictureData {
        wire::InboxPictureData { name: "room.mp4".into(), path: path.map(str::to_owned), data: data.map(|d| STANDARD.encode(d)), ..Default::default() }
    }

    #[test]
    fn a_files_the_same_picture_as_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let clip = clip(3 << 20);
        let file = dir.path().join("room.mp4");
        fs::write(&file, &clip).unwrap();
        let path = file.to_str().unwrap();
        let copied = Copied::from([(path.to_owned(), copy(&file, "room.mp4", &folder(dir.path()), "desk", roomy))]);
        let (file, bytes) = (given(Some(path), None), given(None, Some(&clip)));
        let (file, bytes) = (Given::of(&file, Some(&copied)).unwrap(), Given::of(&bytes, None).unwrap());
        assert_eq!(file.about(), bytes.about());
        assert_eq!((file.about().mime, file.about().size, file.about().shape), ("video/mp4", clip.len() as u64, Some((1280, 720))));
        for (picture, name) in [(&file, "a"), (&bytes, "b")] {
            picture.put(&dir.path().join(name)).unwrap();
            assert!(fs::read(dir.path().join(name)).unwrap() == clip);
        }
        // (its copy gone once it's done with, what was kept of it not)
        drop(copied);
        assert_eq!(fs::read_dir(folder(dir.path())).unwrap().count(), 0);
        assert!(dir.path().join("a").is_file());
    }

    #[test]
    fn one_named_by_another_host_isnt_read() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("room.mp4");
        fs::write(&file, clip(9)).unwrap();
        let why = Given::of(&given(file.to_str(), None), None).err().unwrap();
        assert!(why.contains("room.mp4"), "{why}");
    }

    #[test]
    fn whats_no_picture_or_has_no_room_isnt_kept() {
        let dir = tempfile::tempdir().unwrap();
        let (into, file) = (folder(dir.path()), dir.path().join("room.mp4"));
        let copy = |path: &Path, free: fn(&Path) -> Option<u64>| copy(path, "room.mp4", &into, "desk", free).err().unwrap();
        assert!(copy(&file, roomy).contains("room.mp4"));
        assert!(copy(dir.path(), roomy).contains("room.mp4"));
        fs::write(&file, "words").unwrap();
        assert!(copy(&file, roomy).contains("room.mp4"));
        fs::write(&file, clip(9)).unwrap();
        assert!(copy(&file, |_| Some(crate::attached::FLOOR)).contains("desk"));
        assert_eq!(fs::read_dir(&into).unwrap().count(), 0);
        #[cfg(unix)]
        {
            let pipe = dir.path().join("pipe");
            let name = std::ffi::CString::new(pipe.to_str().unwrap()).unwrap();
            // SAFETY: name is NUL-terminated.
            assert_eq!(unsafe { libc::mkfifo(name.as_ptr(), 0o600) }, 0);
            // (nobody writes to it: not waited on)
            assert!(copy(&pipe, roomy).contains("room.mp4"));
        }
    }

    #[test]
    fn its_sent_in_parts_and_whole_only_if_small() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a");
        let clip = clip(5 << 20);
        fs::write(&file, &clip).unwrap();
        let mut got = Vec::new();
        while got.len() < clip.len() {
            let (data, size) = part(&file, "room.mp4", got.len() as u64, Some(u64::MAX)).unwrap();
            assert!(data.len() as u64 <= PART && size == clip.len() as u64);
            got.extend(data);
        }
        assert!(got == clip);
        assert_eq!(part(&file, "room.mp4", u64::MAX, Some(9)).unwrap().0, b"");
        assert!(part(&file, "room.mp4", 0, None).unwrap().0 == clip);
        File::options().write(true).open(&file).unwrap().set_len(WHOLE + 1).unwrap();
        assert!(part(&file, "room.mp4", 0, None).unwrap_err().contains("room.mp4"));
    }
}
