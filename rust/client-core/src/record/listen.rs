//! Being the Record that's running here: record.sock in Record's folder. Two requests come on it, a line each:
//! - a later start's (Baude's Open in Record, `record --chat`, a Bot's docs): {chat?, host?, notebook?}, answered
//!   "ok <pid>" and handed to the window;
//! - the host process's change to this machine's notebooks from another host's Record: {"notes": changes},
//!   answered "notes" once the window's taken them in (they're in records.json then), else "no".
//!
//! Two Records would each save records.json over the other's, so there's one: it holds its place (a lock) from before it
//! reads them till it goes, and a later start hands its request to it.

use std::{fs::File, io, path::PathBuf, sync::Mutex, time::Duration};

use serde::Deserialize;
use tokio::sync::{
    mpsc::{UnboundedSender, unbounded_channel},
    oneshot,
};

use crate::lines::{self, Server};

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

pub fn socket_path() -> PathBuf {
    baude_pipe::record_socket(&super::data_dir())
}

static PLACE: Mutex<Option<File>> = Mutex::new(None);

/// The place of the one Record here taken, for as long as this process runs (or till leave_place): whether it's this
/// one's, now or already.
pub fn take_place() -> io::Result<bool> {
    let mut place = PLACE.lock().expect("Record's place");
    if place.is_none() {
        *place = baude_pipe::record_place(&super::data_dir())?;
    }
    Ok(place.is_some())
}

/// Its place let go of, for the Record started in place of this one.
pub fn leave_place() {
    *PLACE.lock().expect("Record's place") = None;
}

/// record.sock listened on, each request sent to the window (on its own thread, by asked). Dropped, it's gone.
pub fn listen(asked: UnboundedSender<Request>) -> io::Result<Server> {
    let path = socket_path();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    // (one answering there is a Record from before there was a place to hold: not taken from it; one that doesn't, left
    // by a Record that's gone)
    #[cfg(unix)]
    if baude_pipe::answers(&path) {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "another Record is running here",
        ));
    }
    let (tx, mut rx) = unbounded_channel::<lines::Asked>();
    let server = Server::listen(path, "record", tx)?;
    lines::runtime().spawn(async move {
        while let Some(req) = rx.recv().await {
            tokio::spawn(answer(req, asked.clone()));
        }
    });
    Ok(server)
}

async fn answer(req: lines::Asked, asked: UnboundedSender<Request>) {
    let Ok(line) = req.parse::<Line>() else {
        return;
    };
    let Some(changes) = line.notes else {
        req.answer_line(&format!("ok {}", std::process::id()));
        let _ = asked.send(Request::Open(line.open));
        return;
    };
    let (tx, rx) = oneshot::channel();
    let taken = baude_notesync::ok(&changes)
        && asked.send(Request::Notes { changes, taken: tx }).is_ok()
        && matches!(tokio::time::timeout(TAKE_IN, rx).await, Ok(Ok(true)));
    req.answer_line(if taken { "notes" } else { "no" });
}
