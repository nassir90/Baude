//! A Unix socket of JSON lines, as Multiplex's link and each Emission profile's socket are: a request a line, an
//! answer a line (maybe later: a screenshot, a script), served on Tokio and handed to the app's thread. Dropped, the
//! socket file goes and the listener stops.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::sync::mpsc::UnboundedSender;

/// Shared multi-threaded Tokio runtime for companion apps' local sockets and background tasks (one concurrency model:
/// Tokio, no per-connection OS threads).
pub fn runtime() -> &'static tokio::runtime::Handle {
    static RT: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RT.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .thread_name("baude-io")
            .enable_all()
            .build()
            .expect("build baude-io tokio runtime")
    })
    .handle()
}

#[derive(Serialize)]
struct ErrorLine {
    error: String,
}

#[cfg(unix)]
#[derive(Deserialize)]
struct JsonObject(#[allow(dead_code)] std::collections::HashMap<String, serde::de::IgnoredAny>);

/// A request: its raw JSON line, answered once (dropped unanswered: the asker sees the socket close).
pub struct Asked {
    pub raw: String,
    #[cfg(unix)]
    stream: Option<tokio::net::UnixStream>,
    /// What came after the first line in the same read (a watch's next lines), not to be lost.
    #[cfg(unix)]
    leftover: Vec<u8>,
}

impl Asked {
    /// At shutdown the executor may not poll another task. Try a nonblocking
    /// write inline, handing only an unwritten suffix back to Tokio.
    pub fn interrupt(mut self, error: String) {
        self.send(&ErrorLine { error }, true);
    }

    /// Parse the incoming request line into a typed serde struct.
    pub fn parse<T: DeserializeOwned>(&self) -> Result<T, serde_json::Error> {
        let trimmed = self.raw.trim();
        serde_json::from_str(if trimmed.is_empty() { "{}" } else { trimmed })
    }

    /// Answer with a typed serde value (written asynchronously on Tokio).
    pub fn answer_typed<T: Serialize>(mut self, reply: &T) {
        self.send(reply, false);
    }

    fn send<T: Serialize>(&mut self, reply: &T, urgent: bool) {
        #[cfg(unix)]
        if let Some(mut stream) = self.stream.take() {
            let Ok(mut bytes) = serde_json::to_vec(reply) else {
                return;
            };
            bytes.push(b'\n');
            let sent = if urgent { stream.try_write(&bytes).unwrap_or(0) } else { 0 };
            if sent == bytes.len() { return; }
            runtime().spawn(async move {
                use tokio::io::AsyncWriteExt;
                let _ = tokio::time::timeout(Duration::from_secs(30), async {
                    let _ = stream.write_all(&bytes[sent..]).await;
                    let _ = stream.shutdown().await;
                })
                .await;
            });
        }
        #[cfg(not(unix))]
        let _ = (reply, urgent);
    }

    pub fn fail(self, why: impl Into<String>) {
        self.answer_typed(&ErrorLine { error: why.into() });
    }

    /// The connection kept as a Tokio UnixStream (a watch: frames go on it, acks come back), not answered.
    #[cfg(unix)]
    pub fn keep_async(mut self) -> Option<tokio::net::UnixStream> {
        self.stream.take()
    }

    /// The connection kept as a Tokio UnixStream with what came after the first line already (a watch's next
    /// lines: read those first), not answered.
    #[cfg(unix)]
    pub fn keep_async_with_leftover(mut self) -> Option<(tokio::net::UnixStream, Vec<u8>)> {
        let leftover = std::mem::take(&mut self.leftover);
        self.stream.take().map(|s| (s, leftover))
    }

    /// The connection kept as a std UnixStream, not answered.
    #[cfg(unix)]
    pub fn keep(mut self) -> Option<std::os::unix::net::UnixStream> {
        self.stream.take().and_then(|s| s.into_std().ok())
    }
}

#[cfg(unix)]
fn socket_id(path: &Path) -> std::io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let meta = std::fs::symlink_metadata(path)?;
    Ok((meta.dev(), meta.ino()))
}

pub struct Server {
    #[cfg(unix)]
    identity: (u64, u64),
    path: PathBuf,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for Server {
    fn drop(&mut self) {
        if let Some(task) = self.task.take() {
            task.abort();
        }
        #[cfg(unix)]
        if self.in_place() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The longest request read (a page's cookies, a file's text): past it, the request's dropped.
const MOST: u64 = 1 << 22;

impl Server {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the socket at its path is still this one's (another process may have put its own there).
    pub fn in_place(&self) -> bool {
        #[cfg(unix)]
        return socket_id(&self.path).ok() == Some(self.identity);
        #[cfg(not(unix))]
        true
    }

    /// path served (a socket left there by a process that's gone replaced), each request sent to asked.
    #[cfg(unix)]
    pub fn listen(
        path: PathBuf,
        _name: &str,
        asked: UnboundedSender<Asked>,
    ) -> std::io::Result<Self> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader as AsyncBufReader};
        let _ = std::fs::remove_file(&path);
        let rt = runtime();
        let _guard = rt.enter();
        let listener = tokio::net::UnixListener::bind(&path)?;
        let identity = socket_id(&path)?;
        let task = rt.spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    // (out of files, say: tried again in a moment, not spun on)
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    continue;
                };
                let asked = asked.clone();
                tokio::spawn(async move {
                    let mut reader = AsyncBufReader::new(stream);
                    let mut line = String::new();
                    let read = tokio::time::timeout(Duration::from_secs(10), async {
                        let mut limited = (&mut reader).take(MOST);
                        limited.read_line(&mut line).await
                    })
                    .await;
                    if !matches!(read, Ok(Ok(n)) if n > 0) {
                        return;
                    }
                    let check = if line.trim().is_empty() { "{}" } else { &line };
                    if serde_json::from_str::<JsonObject>(check).is_err() {
                        return;
                    }
                    let leftover = reader.buffer().to_vec();
                    let stream = reader.into_inner();
                    let _ = asked.send(Asked {
                        raw: line,
                        stream: Some(stream),
                        leftover,
                    });
                });
            }
        });
        Ok(Self {
            path,
            identity,
            task: Some(task),
        })
    }

    #[cfg(not(unix))]
    pub fn listen(
        path: PathBuf,
        _name: &str,
        _asked: UnboundedSender<Asked>,
    ) -> std::io::Result<Self> {
        let _ = path;
        Err(std::io::Error::new(
            std::io::ErrorKind::Unsupported,
            "no Unix sockets here",
        ))
    }
}

/// Typed request asked of the socket at path: its typed answer (timeout: for the whole of it).
#[cfg(unix)]
pub fn ask_typed<Req: Serialize, Res: DeserializeOwned>(
    path: &Path,
    msg: &Req,
    timeout: Duration,
) -> std::io::Result<Res> {
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    let mut bytes = serde_json::to_vec(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    bytes.push(b'\n');
    stream.write_all(&bytes)?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    if line.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "closed before answering",
        ));
    }
    serde_json::from_str(&line).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Ping {
        op: String,
    }

    #[derive(Serialize, Deserialize, Debug, PartialEq)]
    struct Pong {
        ok: bool,
    }

    #[test]
    fn replacement_listener_survives_and_cancelled_call_gets_an_error() {
        #[derive(Deserialize)]
        struct Failure { error: String }
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let old = Server::listen(path.clone(), "old", tx.clone()).unwrap();
        let current = Server::listen(path.clone(), "new", tx).unwrap();
        drop(old);
        assert!(path.exists());
        let target = path.clone();
        let caller = std::thread::spawn(move || {
            ask_typed::<_, Failure>(&target, &Ping { op: "info".into() }, Duration::from_secs(5)).unwrap()
        });
        let call = runtime().block_on(async {
            tokio::time::timeout(Duration::from_secs(5), rx.recv()).await.unwrap().unwrap()
        });
        drop(current);
        call.interrupt("closed".into());
        assert_eq!(caller.join().unwrap().error, "closed");
        assert!(!path.exists());
    }

    #[test]
    fn a_request_and_its_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _server = Server::listen(path.clone(), "test", tx).unwrap();
        let asker = std::thread::spawn({
            let path = path.clone();
            move || {
                ask_typed::<_, Pong>(
                    &path,
                    &Ping { op: "info".into() },
                    Duration::from_secs(5),
                )
                .unwrap()
            }
        });
        let asked = rx.blocking_recv().unwrap();
        let got: Ping = asked.parse().unwrap();
        assert_eq!(got.op, "info");
        asked.answer_typed(&Pong { ok: true });
        assert_eq!(asker.join().unwrap(), Pong { ok: true });
    }
}
