//! The pictures and videos asks and tasks' output show, taken as they're given (BaudeInternal#771): by their bytes, or
//! as a file on this host, copied whatever its size, a part at a time, off the host's lock and before the request that
//! names it is taken (copied). Only a program on the host itself may name one: it could read the file anyway; another
//! host's couldn't. And sent a part at a time (part).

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
                // (a disk with no hard links; not one there already)
                if path.exists() { return Err(e); }
                fs::copy(&copy.at, path).map(drop).inspect_err(|_| drop(fs::remove_file(path)))
            }),
        }
    }
}

/// The files a request's pictures are given as, copied off the lock before it's taken (Server.copied): none of another
/// host's request.
pub(crate) async fn copied(host: &Host, conn: u64, request: &Request) {
    let pictures = match request {
        Request::InboxRaise(r) => r.pictures.as_ref().and_then(Option::as_ref),
        Request::InboxRevise(r) => r.pictures.as_ref().and_then(Option::as_ref),
        Request::TaskReport(r) => r.pictures.as_ref(),
        _ => None,
    };
    let given: Vec<(String, String)> = pictures.into_iter().flatten().filter_map(|p| Some((p.path.clone()?, p.name.clone()))).collect();
    if given.is_empty() {
        return;
    }
    let (into, name) = {
        let server = host.lock().unwrap();
        if server.connections.get(&conn).is_none_or(|c| c.origin.is_some()) {
            return;
        }
        (folder(&server.dir), server.name().to_owned())
    };
    let copies = tokio::task::spawn_blocking(move || {
        given.into_iter().map(|(path, called)| {
            let copy = copy(Path::new(&path), &called, &into, &name, crate::health::disk_free);
            (path, copy)
        }).collect::<Copied>()
    });
    if let Ok(copies) = copies.await {
        host.lock().unwrap().copied.insert(conn, copies);
    }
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
