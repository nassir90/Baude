//! Being the Record that's running here: record.sock in Record's folder. Two requests come on it, a line each:
//! - a later start's (Baude's Open in Record, `record --chat`, a Bot's docs): {chat?, host?, notebook?}, answered
//!   "ok <pid>" and handed to the window;
//! - the host process's change to this machine's notebooks from another host's Record: {"notes": changes},
//!   answered "notes" once the window's taken them in (they're in records.json then), else "no".
//!
//! Two Records would each save records.json over the other's, so a later start hands its request to this one.

use std::{io, path::PathBuf, time::Duration};

use serde::Deserialize;
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    sync::{mpsc::UnboundedSender, oneshot},
};

/// How long the window has to take changes in before they're answered no (within the host process's own wait).
const TAKE_IN: Duration = Duration::from_secs(4);

/// What to open, as a later start asks it.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Open {
    #[serde(default)]
    pub chat: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub notebook: Option<String>,
}

/// A request for the window.
pub enum Request {
    Open(Open),
    /// Changes to take in (baude_notesync's), and where to say whether they were.
    Notes {
        changes: Vec<baude_notesync::Change>,
        taken: oneshot::Sender<bool>,
    },
}

#[derive(Deserialize)]
struct Line {
    #[serde(default)]
    notes: Option<Vec<baude_notesync::Change>>,
    #[serde(flatten)]
    open: Open,
}

/// record.sock listened on; dropped, the socket goes.
pub struct Listener {
    path: PathBuf,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Listener {
    fn drop(&mut self) {
        self.task.abort();
        let _ = std::fs::remove_file(&self.path);
    }
}

pub fn socket_path() -> PathBuf {
    super::data_dir().join("record.sock")
}

/// record.sock listened on, each request sent to the window (on its own thread, by asked).
#[cfg(unix)]
pub fn listen(asked: UnboundedSender<Request>) -> io::Result<Listener> {
    let path = socket_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // (one answering there is another Record, started at the same moment: not taken from it; one that doesn't,
    // left by a Record that's gone)
    if std::os::unix::net::UnixStream::connect(&path).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "another Record is running here",
        ));
    }
    let _ = std::fs::remove_file(&path);
    let rt = crate::lines::runtime();
    let listener = {
        let _guard = rt.enter();
        tokio::net::UnixListener::bind(&path)?
    };
    let task = rt.spawn(async move {
        while let Ok((stream, _)) = listener.accept().await {
            let asked = asked.clone();
            tokio::spawn(async move {
                let (read, mut write) = stream.into_split();
                let mut line = String::new();
                let mut reader = BufReader::new(read);
                let read_one = reader.read_line(&mut line);
                if tokio::time::timeout(Duration::from_secs(5), read_one)
                    .await
                    .ok()
                    .and_then(Result::ok)
                    .is_none()
                {
                    return;
                }
                let Ok(req) = serde_json::from_str::<Line>(line.trim()) else {
                    return;
                };
                if let Some(changes) = req.notes {
                    let (tx, rx) = oneshot::channel();
                    let taken = baude_notesync::ok(&changes)
                        && asked.send(Request::Notes { changes, taken: tx }).is_ok()
                        && tokio::time::timeout(TAKE_IN, rx)
                            .await
                            .ok()
                            .and_then(Result::ok)
                            .unwrap_or(false);
                    let _ = write
                        .write_all(if taken { b"notes\n" } else { b"no\n" })
                        .await;
                    return;
                }
                let _ = write
                    .write_all(format!("ok {}\n", std::process::id()).as_bytes())
                    .await;
                let _ = asked.send(Request::Open(req.open));
            });
        }
    });
    Ok(Listener { path, task })
}

#[cfg(not(unix))]
pub fn listen(_asked: UnboundedSender<Request>) -> io::Result<Listener> {
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "record.sock is Unix's",
    ))
}
