//! The tool servers' side of the wire (baudelib/wire.py's client): a channel to a host process on this machine's
//! socket (hello, with `as`: a chat's own tools are judged as the member that started it), or to a member of the mesh
//! through it (relay, then hello through the tunnel), pings while it's kept, lines in and out. Blocking: each tool call
//! runs on a thread of its own, as Python's do.

#[cfg(unix)]
use std::{
    io::{BufRead, BufReader, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use baude_wire::{constants, unnull::unnulled};
use serde_json::{Value, json};

use super::Error;

/// Where a host process is: this machine's (its socket), or a member of the mesh reached through it.
#[derive(Clone, Debug, PartialEq)]
pub(crate) enum Where {
    Local(Option<PathBuf>),
    Mesh(String, Option<PathBuf>),
}

impl Where {
    /// The member's id, for one reached through the mesh.
    pub fn host(&self) -> Option<&str> {
        match self {
            Where::Mesh(host, _) => Some(host),
            Where::Local(_) => None,
        }
    }

    /// Its key, as Python's json.dumps(where, sort_keys=True) tells two apart.
    pub fn key(&self) -> String {
        format!("{self:?}")
    }
}

/// Who what's sent is from: a chat (`as`), a head's Meta (`as_meta`) or an agent outside the apps (`as_agent`).
#[derive(Clone, Default)]
pub(crate) struct From {
    pub me: Option<String>,
    pub meta: bool,
    pub agent: Option<String>,
}

#[cfg(unix)]
pub(crate) struct Channel {
    /// Answers made here, read before what comes: a request the schema doesn't have, refused as it went.
    inbox: Mutex<std::collections::VecDeque<Value>>,
    reader: Mutex<BufReader<UnixStream>>,
    writer: Mutex<UnixStream>,
    stream: UnixStream,
    closed: Arc<AtomicBool>,
}

#[cfg(windows)]
pub(crate) struct Channel {
    /// Answers made here, read before what comes: a request the schema doesn't have, refused as it went.
    inbox: Mutex<std::collections::VecDeque<Value>>,
    lines: Mutex<std::sync::mpsc::Receiver<Option<String>>>,
    out: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>>,
    timeout: Mutex<Option<Duration>>,
    shutdown: Arc<tokio::sync::Notify>,
    closed: Arc<AtomicBool>,
}

/// What Python's str() of an OSError says.
pub(crate) fn os_said(e: &std::io::Error, path: Option<&Path>) -> String {
    if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
        return "timed out".into();
    }
    if e.raw_os_error().is_some() {
        return crate::state::os_text(e, path);
    }
    e.to_string()
}

/// wire.said: an error reply as a person reads it, its error and its detail.
pub(crate) fn said(reply: &Value) -> String {
    ["error", "detail"]
        .iter()
        .filter(|k| crate::state::truthy(&reply[**k]))
        .map(|k| crate::text::str_of(&reply[*k]))
        .collect::<Vec<_>>()
        .join(": ")
}

#[cfg(unix)]
impl Channel {
    fn over(stream: UnixStream) -> std::io::Result<Self> {
        Ok(Channel {
            inbox: Mutex::default(),
            reader: Mutex::new(BufReader::new(stream.try_clone()?)),
            writer: Mutex::new(stream.try_clone()?),
            stream,
            closed: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn set_timeout(&self, timeout: Option<Duration>) {
        let _ = self
            .stream
            .set_read_timeout(timeout.filter(|t| !t.is_zero()));
        let _ = self
            .stream
            .set_write_timeout(timeout.filter(|t| !t.is_zero()));
    }

    /// false once the other end's gone. Fields given as null that can't be are left out.
    pub fn send(&self, msg: &Value) -> bool {
        let msg = unnulled(msg.clone());
        if let Some(bad) = baude_wire::unnull::check(&msg) {
            // (one of this end's own requests the schema hasn't: answered here, as if the other end had)
            let op = msg["op"].as_str().unwrap_or_default();
            if msg.get("req").is_some_and(|r| !r.is_null())
                && (baude_wire::unnull::is_request(op) || !msg["op"].is_string() || !known(op))
            {
                self.inbox.lock().unwrap().push_back(
                    json!({"op": "error", "req": msg["req"], "error": "invalid data type",
                    "code": "invalid_data_type", "detail": bad}),
                );
                return !self.closed.load(Ordering::SeqCst);
            }
        }
        let line = crate::text::json_str(&msg) + "\n";
        let mut writer = self.writer.lock().unwrap();
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        if writer
            .write_all(line.as_bytes())
            .and_then(|_| writer.flush())
            .is_err()
        {
            self.closed.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }

    /// The next message, or None at the end (closed, timed out, or a line that isn't one).
    pub fn read(&self) -> Option<Value> {
        if let Some(msg) = self.inbox.lock().unwrap().pop_front() {
            return Some(msg);
        }
        let mut reader = self.reader.lock().unwrap();
        loop {
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) | Err(_) => return None,
                Ok(_) => {}
            }
            let text = String::from_utf8_lossy(&line);
            let text = text.trim();
            if text.is_empty() {
                continue;
            }
            let msg: Value = serde_json::from_str(text).ok()?;
            return msg.is_object().then_some(msg);
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.stream.shutdown(Shutdown::Both);
    }

    /// Its socket shut, from another thread (a call cancelled): its reader gets its end.
    pub fn shutdown(&self) {
        let _ = self.stream.shutdown(Shutdown::Both);
    }
}

#[cfg(windows)]
impl Channel {
    fn open_pipe(path: &Path, timeout: Duration) -> std::io::Result<Self> {
        use tokio::io::{AsyncBufReadExt, AsyncWriteExt};

        let pipe = crate::platform::pipe_name_for(path);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let stream = rt.block_on(async {
            tokio::time::timeout(timeout, crate::platform::connect_local(&pipe))
                .await
                .map_err(|_| std::io::Error::new(std::io::ErrorKind::TimedOut, "timed out"))?
        })?;
        let (out_tx, mut out_rx) = tokio::sync::mpsc::unbounded_channel::<Vec<u8>>();
        let (in_tx, in_rx) = std::sync::mpsc::channel::<Option<String>>();
        let shutdown = Arc::new(tokio::sync::Notify::new());
        let closed = Arc::new(AtomicBool::new(false));
        let shutdown_bg = shutdown.clone();
        let closed_bg = closed.clone();
        std::thread::Builder::new()
            .name("baude-tool-pipe".into())
            .spawn(move || {
                rt.block_on(async move {
                    let (reader, mut writer) = tokio::io::split(stream);
                    let mut lines = tokio::io::BufReader::new(reader).lines();
                    loop {
                        tokio::select! {
                            _ = shutdown_bg.notified() => break,
                            msg = out_rx.recv() => match msg {
                                Some(bytes) => {
                                    if writer.write_all(&bytes).await.is_err()
                                        || writer.flush().await.is_err()
                                    {
                                        break;
                                    }
                                }
                                None => break,
                            },
                            line = lines.next_line() => match line {
                                Ok(Some(line)) => {
                                    if in_tx.send(Some(line)).is_err() {
                                        break;
                                    }
                                }
                                Ok(None) | Err(_) => break,
                            }
                        }
                    }
                    closed_bg.store(true, Ordering::SeqCst);
                    let _ = in_tx.send(None);
                });
            })?;
        Ok(Channel {
            inbox: Mutex::default(),
            lines: Mutex::new(in_rx),
            out: Mutex::new(Some(out_tx)),
            timeout: Mutex::new(Some(timeout).filter(|t| !t.is_zero())),
            shutdown,
            closed,
        })
    }

    pub fn set_timeout(&self, timeout: Option<Duration>) {
        *self.timeout.lock().unwrap() = timeout.filter(|t| !t.is_zero());
    }

    /// false once the other end's gone. Fields given as null that can't be are left out.
    pub fn send(&self, msg: &Value) -> bool {
        let msg = unnulled(msg.clone());
        if let Some(bad) = baude_wire::unnull::check(&msg) {
            let op = msg["op"].as_str().unwrap_or_default();
            if msg.get("req").is_some_and(|r| !r.is_null())
                && (baude_wire::unnull::is_request(op) || !msg["op"].is_string() || !known(op))
            {
                self.inbox.lock().unwrap().push_back(
                    json!({"op": "error", "req": msg["req"], "error": "invalid data type",
                    "code": "invalid_data_type", "detail": bad}),
                );
                return !self.closed.load(Ordering::SeqCst);
            }
        }
        let line = crate::text::json_str(&msg) + "\n";
        let out = self.out.lock().unwrap();
        if self.closed.load(Ordering::SeqCst) {
            return false;
        }
        let Some(tx) = out.as_ref() else {
            return false;
        };
        if tx.send(line.into_bytes()).is_err() {
            self.closed.store(true, Ordering::SeqCst);
            return false;
        }
        true
    }

    /// The next message, or None at the end (closed, timed out, or a line that isn't one).
    pub fn read(&self) -> Option<Value> {
        if let Some(msg) = self.inbox.lock().unwrap().pop_front() {
            return Some(msg);
        }
        let rx = self.lines.lock().unwrap();
        loop {
            let timeout = *self.timeout.lock().unwrap();
            let line = match timeout {
                Some(t) => rx.recv_timeout(t).ok().flatten()?,
                None => rx.recv().ok().flatten()?,
            };
            let text = line.trim();
            if text.is_empty() {
                continue;
            }
            let msg: Value = serde_json::from_str(text).ok()?;
            return msg.is_object().then_some(msg);
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        self.out.lock().unwrap().take();
        self.shutdown.notify_waiters();
    }

    pub fn shutdown(&self) {
        self.close();
    }
}

impl Channel {
    /// The next message that isn't a ping, or None.
    pub fn reply(&self) -> Option<Value> {
        loop {
            let msg = self.read()?;
            if msg["op"] != "ping" {
                return Some(msg);
            }
        }
    }

    /// A ping every PING_S till it's closed, so the other end doesn't take its silence for gone.
    pub fn keep_alive(self: &Arc<Self>) {
        let channel = Arc::downgrade(self);
        std::thread::spawn(move || {
            loop {
                let Some(ch) = channel.upgrade() else { return };
                if ch.closed.load(Ordering::SeqCst) || !ch.send(&json!({"op": "ping"})) {
                    return;
                }
                drop(ch);
                std::thread::sleep(Duration::from_secs(constants::PING_S as u64));
            }
        });
    }
}

impl Drop for Channel {
    fn drop(&mut self) {
        self.close();
    }
}

/// Is op one of the schema's (any message's)?
fn known(op: &str) -> bool {
    baude_wire::unnull::check(&json!({"op": op})).is_none_or(|bad| !bad.starts_with("no op "))
}

fn socket_path(path: &Option<PathBuf>) -> PathBuf {
    path.clone().unwrap_or_else(crate::platform::default_socket)
}

fn connect(path: &Path, timeout: Duration) -> Result<Channel, Error> {
    crate::state::own_socket(path).map_err(|e| Error::os(e.to_string()))?;
    #[cfg(unix)]
    {
        let stream = UnixStream::connect(path).map_err(|e| Error::os(os_said(&e, None)))?;
        let ch = Channel::over(stream).map_err(|e| Error::os(os_said(&e, None)))?;
        ch.set_timeout(Some(timeout));
        Ok(ch)
    }
    #[cfg(windows)]
    {
        Channel::open_pipe(path, timeout).map_err(|e| Error::os(os_said(&e, None)))
    }
}

/// (channel, the server's info) past hello, or an OSError: what didn't answer.
fn hello(
    ch: Channel,
    timeout: Duration,
    what: &str,
    here: bool,
    as_: Option<&str>,
) -> Result<(Channel, Value), Error> {
    ch.set_timeout(Some(timeout));
    let mut msg = json!({"op": "hello", "client": "tool", "version": constants::VERSION});
    if here {
        msg["here"] = json!(true);
    }
    if let Some(as_) = as_.filter(|a| !a.is_empty()) {
        msg["as"] = json!(as_);
    }
    ch.send(&msg);
    let got = ch.reply();
    let Some(reply) = got.clone().filter(|r| r["op"] == "hello") else {
        ch.close();
        let said = got.map(|r| said(&r)).unwrap_or_default();
        return Err(Error::os(if said.is_empty() {
            format!("{what} isn't a Baude host")
        } else {
            said
        }));
    };
    ch.set_timeout(None);
    let info = if reply["server"].is_object() {
        reply["server"].clone()
    } else {
        json!({})
    };
    Ok((ch, info))
}

/// (channel, info) for a host process wherever it is (wire.reach): as_, meta, agent say who it's from.
pub(crate) fn reach(
    place: &Where,
    timeout: Duration,
    from: &From,
) -> Result<(Channel, Value), Error> {
    match place {
        Where::Local(path) => {
            let path = socket_path(path);
            let ch = connect(&path, timeout)?;
            hello(
                ch,
                timeout,
                &path.to_string_lossy(),
                true,
                from.me.as_deref(),
            )
        }
        Where::Mesh(host, path) => {
            let ch = connect(&socket_path(path), timeout)?;
            ch.set_timeout(Some(
                timeout.max(Duration::from_secs(constants::OPEN_S as u64 + 5)),
            ));
            let mut relay = json!({"op": "relay", "to": host, "req": 0});
            if let Some(me) = from.me.as_deref().filter(|m| !m.is_empty()) {
                relay["as"] = json!(me);
            }
            if from.meta {
                relay["as_meta"] = json!(true);
            }
            if let Some(agent) = from
                .agent
                .as_deref()
                .filter(|_| from.me.is_none() && !from.meta)
            {
                relay["as_agent"] = json!(agent);
            }
            ch.send(&relay);
            let reply = ch.reply();
            let Some(_) = reply.as_ref().filter(|r| r["op"] == "relayed") else {
                ch.close();
                let said = reply.map(|r| said(&r)).unwrap_or_default();
                return Err(Error::os(if said.is_empty() {
                    "the host process here didn't answer".into()
                } else {
                    said
                }));
            };
            hello(ch, timeout.max(Duration::from_secs(10)), host, false, None)
        }
    }
}
