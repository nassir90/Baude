//! A Unix socket of JSON lines, as Multiplex's link and each Emission profile's socket are: a request a line, an
//! answer a line (maybe later: a screenshot, a script), served on threads of its own and handed to the app's thread.
//! Dropped, the socket file goes.

use std::{
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use serde_json::{Map, Value, json};
use tokio::sync::mpsc::UnboundedSender;

/// A request: its JSON object, answered once (dropped unanswered: the asker sees the socket close).
pub struct Asked {
    pub msg: Map<String, Value>,
    #[cfg(unix)]
    stream: Option<std::os::unix::net::UnixStream>,
}

impl Asked {
    pub fn answer(mut self, reply: Value) {
        #[cfg(unix)]
        if let Some(mut stream) = self.stream.take() {
            stream.set_write_timeout(Some(Duration::from_secs(30))).ok();
            let _ = stream.write_all(format!("{reply}\n").as_bytes());
        }
    }

    pub fn fail(self, why: impl Into<String>) {
        self.answer(json!({"error": why.into()}));
    }

    /// The connection kept (a watch: frames go on it, acks come back), not answered.
    #[cfg(unix)]
    pub fn keep(mut self) -> Option<std::os::unix::net::UnixStream> {
        self.stream.take()
    }
}

pub struct Server {
    path: PathBuf,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// The longest request read (a page's cookies, a file's text): past it, the request's dropped.
const MOST: u64 = 1 << 22;

impl Server {
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// path served (a socket left there by a process that's gone replaced), each request sent to asked.
    #[cfg(unix)]
    pub fn listen(path: PathBuf, name: &str, asked: UnboundedSender<Asked>) -> std::io::Result<Self> {
        use std::{io::Read, os::unix::net::UnixListener};
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path)?;
        std::thread::Builder::new().name(name.into()).spawn(move || {
            for stream in listener.incoming() {
                let Ok(stream) = stream else { continue };
                let asked = asked.clone();
                std::thread::spawn(move || {
                    stream.set_read_timeout(Some(Duration::from_secs(10))).ok();
                    let mut line = String::new();
                    let Ok(clone) = stream.try_clone() else { return };
                    if BufReader::new(clone.take(MOST)).read_line(&mut line).is_err() {
                        return;
                    }
                    let msg = match serde_json::from_str::<Value>(if line.trim().is_empty() { "{}" } else { &line }) {
                        Ok(Value::Object(msg)) => msg,
                        _ => return,
                    };
                    let _ = asked.send(Asked { msg, stream: Some(stream) });
                });
            }
        })?;
        Ok(Self { path })
    }

    #[cfg(not(unix))]
    pub fn listen(path: PathBuf, _name: &str, _asked: UnboundedSender<Asked>) -> std::io::Result<Self> {
        let _ = path;
        Err(std::io::Error::new(std::io::ErrorKind::Unsupported, "no Unix sockets here"))
    }
}

/// msg asked of the socket at path: its answer (timeout: for the whole of it).
#[cfg(unix)]
pub fn ask(path: &Path, msg: &Value, timeout: Duration) -> std::io::Result<Value> {
    use std::os::unix::net::UnixStream;
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(timeout))?;
    stream.set_write_timeout(Some(timeout))?;
    stream.write_all(format!("{msg}\n").as_bytes())?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line)?;
    serde_json::from_str(&line).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_request_and_its_answer() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.sock");
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let _server = Server::listen(path.clone(), "test", tx).unwrap();
        let asker = std::thread::spawn({
            let path = path.clone();
            move || ask(&path, &json!({"op": "info"}), Duration::from_secs(5)).unwrap()
        });
        let asked = rx.blocking_recv().unwrap();
        assert_eq!(asked.msg["op"], "info");
        asked.answer(json!({"ok": true}));
        assert_eq!(asker.join().unwrap(), json!({"ok": true}));
    }
}
