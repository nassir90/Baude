//! A local socket of JSON lines, as Multiplex's link and each Emission profile's socket are (on Windows a named pipe:
//! baude_pipe): a request a line, an answer a line (maybe later: a screenshot, a script), served on Tokio and handed to
//! the app's thread. Dropped, the socket goes and the listener stops.

use std::{
    path::{Path, PathBuf},
    sync::OnceLock,
    time::Duration,
};

use baude_pipe::ServerStream;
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

#[derive(Deserialize)]
struct JsonObject(#[allow(dead_code)] std::collections::HashMap<String, serde::de::IgnoredAny>);

/// A request: its raw JSON line, answered once (dropped unanswered: the asker sees the socket close).
pub struct Asked {
    pub raw: String,
    stream: Option<ServerStream>,
    /// What came after the first line in the same read (a watch's next lines), not to be lost.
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
        if let Some(stream) = self.stream.take() {
            let Ok(mut bytes) = serde_json::to_vec(reply) else {
                return;
            };
            bytes.push(b'\n');
            Self::write(stream, bytes, urgent);
        }
    }

    /// Answered with a line that isn't JSON (Record's "ok <pid>").
    pub fn answer_line(mut self, line: &str) {
        if let Some(stream) = self.stream.take() {
            Self::write(stream, format!("{line}\n").into_bytes(), false);
        }
    }

    fn write(mut stream: ServerStream, bytes: Vec<u8>, urgent: bool) {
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

    pub fn fail(self, why: impl Into<String>) {
        self.answer_typed(&ErrorLine { error: why.into() });
    }

    /// The connection kept (a watch: frames go on it, acks come back) with what came after the first line already (a
    /// watch's next lines: read those first), not answered.
    pub fn keep_async_with_leftover(mut self) -> Option<(ServerStream, Vec<u8>)> {
        let leftover = std::mem::take(&mut self.leftover);
        self.stream.take().map(|s| (s, leftover))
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
            // (a pipe's name is free, and no one else connects to it, once the task that listens has gone: at once, as
            // a socket's file goes)
            #[cfg(windows)]
            for _ in 0..200 {
                if task.is_finished() {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
        }
        #[cfg(unix)]
        if self.in_place() {
            let _ = std::fs::remove_file(&self.path);
        }
    }
}

/// The longest request read (a page's cookies, a file's text, a notebook's pages): past it, the request's dropped.
const MOST: u64 = 1 << 24;

impl Server {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Whether the socket at its path is still this one's (another process may have put its own there; never in place of
    /// a pipe).
    pub fn in_place(&self) -> bool {
        #[cfg(unix)]
        return socket_id(&self.path).ok() == Some(self.identity);
        #[cfg(windows)]
        true
    }

    /// path served (a socket left there by a process that's gone replaced), each request sent to asked.
    pub fn listen(
        path: PathBuf,
        _name: &str,
        asked: UnboundedSender<Asked>,
    ) -> std::io::Result<Self> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader as AsyncBufReader};
        let rt = runtime();
        let _guard = rt.enter();
        #[cfg(unix)]
        let (listener, identity) = {
            let _ = std::fs::remove_file(&path);
            (tokio::net::UnixListener::bind(&path)?, socket_id(&path)?)
        };
        #[cfg(windows)]
        let mut listener = baude_pipe::PipeListener::bind_beside(&path)?;
        let task = rt.spawn(async move {
            loop {
                #[cfg(unix)]
                let accepted = listener.accept().await.map(|(stream, _)| stream);
                #[cfg(windows)]
                let accepted = listener.accept().await;
                let Ok(stream) = accepted else {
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
            #[cfg(unix)]
            identity,
            task: Some(task),
        })
    }
}

/// Typed request asked of the socket at path: its typed answer (timeout: for the whole of it).
pub fn ask_typed<Req: Serialize, Res: DeserializeOwned>(
    path: &Path,
    msg: &Req,
    timeout: Duration,
) -> std::io::Result<Res> {
    let mut bytes = serde_json::to_vec(msg)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, e))?;
    bytes.push(b'\n');
    let line = baude_pipe::ask_line(path, &bytes, timeout)?;
    if line.is_empty() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::UnexpectedEof,
            "closed before answering",
        ));
    }
    serde_json::from_slice(&line).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(test)]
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
        assert!(baude_pipe::answers(&path));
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
        assert!(!baude_pipe::answers(&path) && !path.exists());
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

    /// More than a pipe or a socket holds at once: all of it comes, though its end's let go of as soon as it's written.
    #[test]
    fn a_long_answer_comes_whole() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _server = Server::listen(path.clone(), "test", tx).unwrap();
        let asker = std::thread::spawn(move || {
            ask_typed::<_, Ping>(&path, &Ping { op: "x".repeat(3 << 20) }, Duration::from_secs(20)).unwrap()
        });
        let asked = rx.blocking_recv().unwrap();
        let mut got: Ping = asked.parse().unwrap();
        assert_eq!(got.op.len(), 3 << 20);
        got.op.push('y');
        asked.answer_typed(&got);
        assert_eq!(asker.join().unwrap(), got);
    }

    #[test]
    fn no_one_listening_is_not_found_and_one_that_never_answers_is_given_up_on() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let ask = |ms| ask_typed::<_, Pong>(&path, &Ping { op: "info".into() }, Duration::from_millis(ms)).unwrap_err();
        assert_eq!(ask(5000).kind(), std::io::ErrorKind::NotFound);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _server = Server::listen(path.clone(), "test", tx).unwrap();
        assert!(matches!(ask(200).kind(), std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock));
        // (dropped unanswered: the asker sees its end)
        let dropping = std::thread::spawn(move || while rx.blocking_recv().is_some() {});
        assert_eq!(ask(5000).kind(), std::io::ErrorKind::UnexpectedEof);
        drop(_server);
        dropping.join().unwrap();
    }
}
