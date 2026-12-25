//! Files of any kind and size sent with a message (BaudeInternal#771): each to the chat's own host, a piece at a time
//! (attach_file), never held whole; then the message says where it is there, for its agent to open. One cut short goes on
//! from what its host has of it.

use std::{
    collections::VecDeque,
    future::Future,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use baude_wire::types::{AttachFile, FileAttached};
use futures_util::{StreamExt, stream::FuturesOrdered};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{
    connection::{Client, Error},
    copy::say,
    network::Network,
    resend::Sent,
    state::HostItem,
};

/// How much of a file one request has.
const PIECE: usize = 256 * 1024;
/// The most pieces on their way at once.
const MOST: usize = 16;
/// How often a host may say it's got to somewhere else than was sent before it's given up on.
const LOST: usize = 20;

/// How many pieces to have on their way at once, by how long one took to be answered and the least one has: more till
/// they wait for one another about half a second, so a connection's kept full however far its host is, and fewer once
/// what else goes by it would wait behind them for seconds.
fn pace(many: usize, took: Duration, least: Duration) -> usize {
    let waited = took.saturating_sub(least);
    if took > Duration::from_secs(3) && waited > least {
        (many / 2).max(1)
    } else if waited < Duration::from_millis(500) {
        (many + 1).min(MOST)
    } else if waited > Duration::from_secs(1) {
        (many - 1).max(3.min(many))
    } else {
        many
    }
}

/// A file picked to go with a message. The same one, sent again, is known by its id.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct GivenFile {
    pub id: String,
    pub name: String,
    pub size: u64,
    /// Where it is on this machine. (A browser's page isn't told: it has the file itself, by the id.)
    pub path: PathBuf,
}

impl GivenFile {
    pub fn new(name: String, size: u64, path: PathBuf) -> Self {
        Self { id: uuid::Uuid::new_v4().to_string(), name, size, path }
    }
}

/// How much of a file its host has, as it's sent.
#[derive(Clone, Debug, Default)]
pub struct Progress(Arc<AtomicU64>);

impl Progress {
    pub fn get(&self) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    fn set(&self, have: u64) {
        self.0.store(have, Ordering::Relaxed);
    }
}

/// "Sending room.mp4: 40 MB of 104 MB".
pub fn progress_said(name: &str, done: u64, size: u64) -> String {
    let of = |n: u64| crate::size::said(Some(n as f64), crate::size::Bytes::Decimal).into();
    say("attachments.sending", &[("name", name.into()), ("done", of(done)), ("size", of(size))])
}

/// A message's words, with what's said of each file its chat's host has now.
fn with_files(text: &str, files: &[String]) -> String {
    let files = files.join("\n");
    [text.trim(), files.as_str()].into_iter().filter(|t| !t.is_empty()).collect::<Vec<_>>().join("\n\n")
}

impl Network {
    /// The files of a message (sent) given to its chat's host, however often the connection goes meanwhile; its words
    /// then, naming them where they are there. (read: a file's bytes from an offset, so many at most)
    pub async fn send_files<R: Future<Output = Result<Vec<u8>, String>>>(
        &self,
        chat: &HostItem,
        sent: Sent<'_>,
        text: &str,
        files: &[(GivenFile, Progress)],
        read: impl Fn(&GivenFile, u64, usize) -> R,
    ) -> Result<String, Error> {
        let mut said = Vec::new();
        for (file, progress) in files {
            let path = self
                .answered(sent, |client, _| {
                    let old = self.read(|app| {
                        let remote = app.hosts.remotes.get(&chat.host)?;
                        let old = remote.info.as_ref()?.takes_files != Some(true);
                        old.then(|| remote.label().unwrap_or(&chat.host).to_owned())
                    });
                    let read = &read;
                    async move {
                        if let Some(host) = old {
                            let why = say("attachments.host_old", &[("host", host.into()), ("name", file.name.as_str().into())]);
                            return Err(Error::Protocol(why));
                        }
                        send(&client, &chat.id, file, progress, |at, most| read(file, at, most)).await
                    }
                })
                .await?;
            let here = self.read(|app| app.hosts.remotes.get(&chat.host).is_some_and(|r| r.is_local()));
            let from = file.path.to_str().filter(|from| here && !from.is_empty());
            let size = crate::size::said(Some(file.size as f64), crate::size::Bytes::Decimal);
            said.push(baude_wire::text::attached_file(&path, &size, from));
        }
        Ok(with_files(text, &said))
    }

    /// One no longer wanted that its chat's host has some of: let go of there. (Its host away, it does so in time.)
    pub async fn drop_file(&self, chat: &HostItem, file: &GivenFile) {
        if let Some(client) = self.client(&chat.host) {
            let _: Result<FileAttached, _> = client.call(&AttachFile { drop: Some(true), ..asked(&chat.id, file) }).await;
        }
    }
}

fn asked(session: &str, file: &GivenFile) -> AttachFile {
    AttachFile {
        session: session.to_owned(),
        id: file.id.clone(),
        name: file.name.clone(),
        size: (file.size as i64).into(),
        ..Default::default()
    }
}

/// The sha256 of what's been read of a file, from its start.
#[derive(Default)]
struct Hashed {
    hash: Sha256,
    to: u64,
}

impl Hashed {
    fn take(&mut self, data: &[u8]) {
        self.hash.update(data);
        self.to += data.len() as u64;
    }

    fn hex(&self) -> String {
        self.hash.clone().finalize().iter().map(|b| format!("{b:02x}")).collect()
    }
}

/// macOS told that something its user asked for is under way, till it's dropped: an app whose windows are covered or
/// hidden is slowed to a crawl otherwise (App Nap), and a computer nobody's at goes to sleep.
struct Awake {
    #[cfg(target_os = "macos")]
    activity: objc2::rc::Retained<objc2::runtime::ProtocolObject<dyn objc2::runtime::NSObjectProtocol>>,
}

// SAFETY: an activity is only ever given back to NSProcessInfo, which any thread may do.
#[cfg(target_os = "macos")]
unsafe impl Send for Awake {}

impl Awake {
    fn new() -> Self {
        Self {
            #[cfg(target_os = "macos")]
            activity: objc2_foundation::NSProcessInfo::processInfo().beginActivityWithOptions_reason(
                objc2_foundation::NSActivityOptions::UserInitiated,
                objc2_foundation::ns_string!("Sending a file"),
            ),
        }
    }
}

#[cfg(target_os = "macos")]
impl Drop for Awake {
    fn drop(&mut self) {
        // SAFETY: the activity beginActivity gave, ended once.
        unsafe { objc2_foundation::NSProcessInfo::processInfo().endActivity(&self.activity) };
    }
}

/// One file sent by a connection, from wherever its host has it to: its path there.
async fn send<R: Future<Output = Result<Vec<u8>, String>>>(
    client: &Client,
    session: &str,
    file: &GivenFile,
    progress: &Progress,
    read: impl Fn(u64, usize) -> R,
) -> Result<String, Error> {
    let have = |answer: &FileAttached| answer.have.as_i64().and_then(|n| u64::try_from(n).ok()).unwrap_or(0).min(file.size);
    // (a file cut shorter since it was picked is said to have changed, by its host: its sha256 isn't what was sent)
    let part = async |at: u64, most: usize| {
        let data = read(at, most.min((file.size - at).min(usize::MAX as u64) as usize)).await.map_err(Error::Protocol)?;
        if data.is_empty() && at < file.size {
            return Err(Error::Protocol(say("attachments.changed", &[("name", file.name.as_str().into())])));
        }
        Ok(data)
    };
    let _awake = Awake::new();
    let first: FileAttached = client.call(&asked(session, file)).await?;
    let mut at = have(&first);
    progress.set(at);
    if let Some(path) = first.path {
        return Ok(path);
    }
    let mut hashed = Hashed::default();
    // (each piece's answer, and where it leaves the file; ended: the last piece is among them)
    let (mut going, mut ends, mut ended) = (FuturesOrdered::new(), VecDeque::new(), false);
    let (mut many, mut lost, mut least) = (1, 0, Duration::MAX);
    loop {
        while going.len() < many && !ended {
            while hashed.to < at {
                let data = part(hashed.to, PIECE.min((at - hashed.to).min(PIECE as u64) as usize)).await?;
                hashed.take(&data);
            }
            let data = part(at, PIECE).await?;
            hashed.take(&data);
            let offset = at;
            at += data.len() as u64;
            ended = at == file.size;
            let piece = AttachFile {
                offset: Some((offset as i64).into()),
                data: Some(STANDARD.encode(&data)),
                sha256: ended.then(|| hashed.hex()),
                ..asked(session, file)
            };
            ends.push_back(at);
            going.push_back(async move {
                let began = crate::rt::Instant::now();
                (client.call::<_, FileAttached>(&piece).await, began.elapsed())
            });
        }
        let Some((answer, took)) = going.next().await else { return Err(Error::Closed) };
        let (answer, end) = (answer?, ends.pop_front());
        progress.set(have(&answer));
        if let Some(path) = answer.path {
            return Ok(path);
        }
        least = least.min(took);
        many = pace(many, took, least);
        // (somewhere else than it was sent: what's on its way is let come, then it's gone on with from there)
        if end != Some(have(&answer)) || ended && going.is_empty() {
            let mut last = have(&answer);
            while let Some((answer, _)) = going.next().await {
                let answer = answer?;
                last = have(&answer);
                if let Some(path) = answer.path {
                    return Ok(path);
                }
            }
            lost += 1;
            if lost > LOST {
                return Err(Error::Protocol(say("attachments.changed", &[("name", file.name.as_str().into())])));
            }
            ends.clear();
            (at, ended) = (last, false);
            if hashed.to > at {
                hashed = Hashed::default();
            }
            progress.set(at);
        }
    }
}

/// A file's bytes on this machine, read off the runtime's own threads.
#[cfg(not(target_arch = "wasm32"))]
pub async fn from_disk(file: &GivenFile, at: u64, most: usize) -> Result<Vec<u8>, String> {
    use std::io::{Read, Seek, SeekFrom};
    let path = file.path.clone();
    let read = move || {
        let mut data = Vec::with_capacity(most);
        let mut file = std::fs::File::open(path)?;
        file.seek(SeekFrom::Start(at))?;
        file.take(most as u64).read_to_end(&mut data)?;
        Ok::<_, std::io::Error>(data)
    };
    let read = tokio::task::spawn_blocking(read).await.unwrap_or_else(|e| Err(std::io::Error::other(e)));
    read.map_err(|e| unread(&file.name, &e))
}

/// Why a file couldn't be read, said.
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn unread(name: &str, e: &std::io::Error) -> String {
    let why = e.to_string();
    // (the system's words, without its number for them)
    let why = why.split(" (os error").next().unwrap_or(&why);
    say("attachments.unread", &[("name", name.into()), ("why", why.into())])
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::Mutex;

    use futures_util::SinkExt;
    use tokio_util::codec::{Framed, LinesCodec};

    use super::*;
    use crate::connection::{Connection, Endpoint, Identity};

    /// What a host has of the one file sent it, and how it was sent.
    #[derive(Default)]
    struct Got {
        data: Vec<u8>,
        whole: bool,
        /// The most of it that came in one request, and all that came, repeated or not.
        largest: usize,
        carried: usize,
    }

    /// A host that takes files as the daemon does, its connection gone once each time `cuts` more bytes have come; one
    /// that forgets (its disk's file gone) has none of it left then.
    async fn host(dir: &std::path::Path, mut cuts: Vec<usize>, forgets: bool) -> Arc<Mutex<Got>> {
        let listener = tokio::net::UnixListener::bind(dir.join("host.sock")).unwrap();
        let got = Arc::<Mutex<Got>>::default();
        let kept = got.clone();
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                let mut lines = Framed::new(socket, LinesCodec::new());
                while let Some(Ok(line)) = lines.next().await {
                    if line.contains(r#""op":"hello""#) {
                        lines.send(r#"{"op":"hello","server":{"id":"studio"}}"#).await.unwrap();
                        continue;
                    }
                    if line.contains(r#""op":"ping""#) {
                        continue;
                    }
                    let asked: AttachFile = serde_json::from_str(&line).unwrap();
                    let (answer, cut) = {
                        let mut got = kept.lock().unwrap();
                        let data = asked.data.map(|d| STANDARD.decode(d).unwrap()).unwrap_or_default();
                        got.largest = got.largest.max(data.len());
                        got.carried += data.len();
                        if !got.whole && asked.offset.and_then(|o| o.as_i64()) == Some(got.data.len() as i64) {
                            got.data.extend(&data);
                        }
                        let whole = got.data.len() as i64 == asked.size.as_i64().unwrap();
                        if let Some(sha) = asked.sha256.filter(|_| whole) {
                            let mut all = Hashed::default();
                            all.take(&got.data);
                            assert_eq!(sha, all.hex());
                            got.whole = true;
                        }
                        let cut = cuts.first().is_some_and(|at| got.data.len() >= *at);
                        if cut {
                            cuts.remove(0);
                            if forgets { got.data.clear(); }
                        }
                        (FileAttached {
                            req: asked.req,
                            session: asked.session,
                            id: asked.id,
                            have: (got.data.len() as i64).into(),
                            path: got.whole.then(|| "/there/room.mp4".into()),
                            ..Default::default()
                        }, cut)
                    };
                    if cut && !forgets { break; }
                    lines.send(serde_json::to_string(&answer).unwrap()).await.unwrap();
                }
            }
        });
        got
    }

    async fn sent(size: usize, cuts: Vec<usize>, forgets: bool) -> (Vec<u8>, Arc<Mutex<Got>>, usize) {
        let dir = tempfile::tempdir_in("/tmp").unwrap();
        let data: Vec<u8> = (0..size).map(|n| (n * 31 % 251) as u8).collect();
        let path = dir.path().join("room.mp4");
        std::fs::write(&path, &data).unwrap();
        let got = host(dir.path(), cuts, forgets).await;
        let (file, progress) = (GivenFile::new("room.mp4".into(), size as u64, path), Progress::default());
        for tries in 1.. {
            let connection = Connection::connect(&Endpoint::Unix(dir.path().join("host.sock")), &Identity::default()).await.unwrap();
            match send(&connection.client, "tea", &file, &progress, |at, most| from_disk(&file, at, most)).await {
                Ok(path) => {
                    assert_eq!((path.as_str(), progress.get()), ("/there/room.mp4", size as u64));
                    return (data, got, tries);
                }
                Err(e) => assert!(e.unanswered() && tries < 9, "{e:?}"),
            }
        }
        unreachable!()
    }

    #[tokio::test]
    async fn a_file_goes_whole_in_small_pieces() {
        for size in [0, 5, PIECE, PIECE * 9 + 17] {
            let (data, got, tries) = sent(size, vec![], false).await;
            let got = got.lock().unwrap();
            assert!(got.whole && got.data == data && got.largest <= PIECE, "{size}");
            assert_eq!((tries, got.carried), (1, size));
        }
    }

    #[tokio::test]
    async fn one_cut_off_goes_on_from_what_its_host_has() {
        let (data, got, tries) = sent(PIECE * 40, vec![PIECE * 10, PIECE * 25, PIECE * 40], false).await;
        let got = got.lock().unwrap();
        assert!(got.whole && got.data == data);
        assert_eq!(tries, 4);
        assert!(got.carried < PIECE * (40 + 3 * MOST), "{} carried", got.carried);
    }

    #[tokio::test]
    async fn one_its_host_has_lost_is_begun_again() {
        let (data, got, _) = sent(PIECE * 12, vec![PIECE * 7], true).await;
        let got = got.lock().unwrap();
        assert!(got.whole && got.data == data);
    }

    /// How many are on their way once it's settled, by a link of this round trip (ms) and speed (bytes a second).
    fn settles(trip: u64, speed: u64) -> (usize, Duration) {
        let (mut many, mut least, mut took) = (1, Duration::MAX, Duration::ZERO);
        for _ in 0..200 {
            took = Duration::from_millis(trip.max(many as u64 * PIECE as u64 * 4 / 3 * 1000 / speed));
            least = least.min(took);
            many = pace(many, took, least);
        }
        (many, took)
    }

    #[test]
    fn a_link_is_kept_full_and_a_slow_one_not_held_for_long() {
        // (far away and fast: as many as there may be, though each takes long)
        assert_eq!(settles(900, 100_000_000).0, MOST);
        // (4 MB a second near by: enough to fill it, waited behind for a second at most)
        let (many, took) = settles(20, 4_000_000);
        assert!(many >= 4 && took <= Duration::from_secs(1), "{many} {took:?}");
        // (100 kB a second)
        let (many, took) = settles(50, 100_000);
        assert!(many <= 2 && took <= Duration::from_secs(8), "{many} {took:?}");
        // (a busy host for a while: it's gone up again after)
        let quick = Duration::from_millis(50);
        assert!((0..20).fold(1, |many, _| pace(many, quick, quick)) == MOST);
    }

    #[test]
    fn its_message_says_where_its_files_are() {
        let file = baude_wire::text::attached_file("/there/room.mp4", "104 MB", None);
        assert_eq!(with_files(" Plan it \n", &[file.clone()]), format!("Plan it\n\n{file}"));
        assert_eq!(with_files("", &[file.clone(), file.clone()]), format!("{file}\n{file}"));
        assert_eq!(progress_said("room.mp4", 40_000_000, 104_000_000), "Sending room.mp4: 40 MB of 104 MB");
    }
}
