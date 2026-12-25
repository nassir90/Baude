//! The tool servers' side of the wire: a channel to a host process on this machine's
//! socket (hello, with `as`: a chat's own tools are judged as the member that started it), or to a member of the mesh
//! through it (relay, then hello through the tunnel), pings while it's kept, lines in and out. Blocking: each tool call
//! runs on a thread of its own.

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

use baude_wire::{constants, types as wire, unnull::unnulled};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::Value;

use super::{Error, args};
use crate::state::encode;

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

    /// Its key, telling two apart (its Debug text).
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
    inbox: Mutex<std::collections::VecDeque<Line>>,
    reader: Mutex<BufReader<UnixStream>>,
    writer: Mutex<UnixStream>,
    stream: UnixStream,
    closed: Arc<AtomicBool>,
}

#[cfg(windows)]
pub(crate) struct Channel {
    /// Answers made here, read before what comes: a request the schema doesn't have, refused as it went.
    inbox: Mutex<std::collections::VecDeque<Line>>,
    lines: Mutex<std::sync::mpsc::Receiver<Option<String>>>,
    out: Mutex<Option<tokio::sync::mpsc::UnboundedSender<Vec<u8>>>>,
    timeout: Mutex<Option<Duration>>,
    shutdown: Arc<tokio::sync::Notify>,
    closed: Arc<AtomicBool>,
}

/// A system error's text, with its errno.
pub(crate) fn os_said(e: &std::io::Error, path: Option<&Path>) -> String {
    if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
        return "timed out".into();
    }
    if e.raw_os_error().is_some() {
        return crate::state::os_text(e, path);
    }
    e.to_string()
}

/// A line read off the wire: its head read, the whole kept to be read as the message its op says it is.
pub(crate) struct Line {
    pub head: Head,
    /// The message as it came: any of the wire's messages, read by its op with as_.
    /// (a line of the host's, any op: any JSON, read by its op)
    raw: Value,
}

/// What every message read says of itself: its op, the request it answers, the chat it's of.
#[derive(Debug, Default, Deserialize)]
pub(crate) struct Head {
    #[serde(default, deserialize_with = "args::text")]
    pub op: Option<String>,
    #[serde(default, deserialize_with = "args::whole")]
    pub req: Option<i64>,
    #[serde(default, deserialize_with = "args::text")]
    pub session: Option<String>,
}

/// An error reply's words, of one with a field this version doesn't know the value of (a newer host's code).
#[derive(Default, Deserialize)]
#[serde(default)]
struct Refusal {
    #[serde(deserialize_with = "args::text")]
    error: Option<String>,
    #[serde(deserialize_with = "args::text")]
    detail: Option<String>,
}

impl Line {
    /// (a line of the host's, any op: any JSON, read by its op)
    pub fn of(raw: Value) -> Option<Line> {
        let head = Head::deserialize(&raw).ok()?;
        Some(Line { head, raw })
    }

    pub fn is(&self, op: &str) -> bool {
        self.head.op.as_deref() == Some(op)
    }

    /// The message as T (the type its op says it is).
    pub fn as_<T: DeserializeOwned>(&self) -> Result<T, Error> {
        T::deserialize(&self.raw)
            .map_err(|e| Error::value(format!("the host's answer wasn't as expected: {e}")))
    }

    /// The message as M, if that's what its op says it is (and its fields are M's).
    pub fn msg<M: baude_wire::Message>(&self) -> Option<M> {
        if self.is(M::OP) { M::deserialize(&self.raw).ok() } else { None }
    }

    /// The error it says, if it's an error reply.
    pub fn error(&self) -> Option<wire::Error> {
        self.is("error").then(|| {
            self.as_::<wire::Error>().unwrap_or_else(|_| {
                let said = Refusal::deserialize(&self.raw).unwrap_or_default();
                wire::Error { error: said.error.unwrap_or_default(), detail: said.detail, ..Default::default() }
            })
        })
    }

    /// What an error reply says, as a person reads it (nothing for any other message).
    pub fn said(&self) -> String {
        self.error().map(|e| said_of(&e)).unwrap_or_default()
    }

    /// The message as it came, for a request whose answer is any JSON (call_op's).
    pub fn into_raw(self) -> Value {
        self.raw
    }
}

/// An error reply as a person reads it: its error and its detail.
pub(crate) fn said_of(e: &wire::Error) -> String {
    [Some(e.error.as_str()), e.detail.as_deref()]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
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

    /// false once the other end's gone. Fields given as null that can't be are left out. msg is any message, as
    /// call_op's are made from what its agent gives; send_msg sends one of the wire's own.
    /// (a line of the host's, any op: any JSON, read by its op)
    pub fn send(&self, msg: &Value) -> bool {
        let msg = unnulled(msg.clone());
        if let Some(bad) = baude_wire::unnull::check(&msg) {
            // (one of this end's own requests the schema hasn't: answered here, as if the other end had)
            if asks_unknown(&msg) {
                self.inbox.lock().unwrap().push_back(refused(&msg, bad));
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
    pub fn read(&self) -> Option<Line> {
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
            // (a line: any of the wire's messages, read by its head)
            let msg: Value = serde_json::from_str(text).ok()?;
            return if msg.is_object() { Line::of(msg) } else { None };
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

    /// false once the other end's gone. Fields given as null that can't be are left out. msg is any message, as
    /// call_op's are made from what its agent gives; send_msg sends one of the wire's own.
    /// (a line of the host's, any op: any JSON, read by its op)
    pub fn send(&self, msg: &Value) -> bool {
        let msg = unnulled(msg.clone());
        if let Some(bad) = baude_wire::unnull::check(&msg) {
            if asks_unknown(&msg) {
                self.inbox.lock().unwrap().push_back(refused(&msg, bad));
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
    pub fn read(&self) -> Option<Line> {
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
            // (a line: any of the wire's messages, read by its head)
            let msg: Value = serde_json::from_str(text).ok()?;
            return if msg.is_object() { Line::of(msg) } else { None };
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
    /// Sends one of the wire's messages: false once the other end's gone.
    pub fn send_msg(&self, msg: impl baude_wire::Message) -> bool {
        self.send(&encode(msg))
    }

    /// The next message that isn't a ping, or None.
    pub fn reply(&self) -> Option<Line> {
        loop {
            let msg = self.read()?;
            if !msg.is("ping") {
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
                if ch.closed.load(Ordering::SeqCst) || !ch.send_msg(wire::Ping::default()) {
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

/// Is a message the schema refused one of this end's requests to answer here: a request (it has a req) whose op is
/// one of the schema's requests, or no op the schema has. msg: any message, as send takes it.
fn asks_unknown(msg: &Value) -> bool {
    let asked = msg.get("req").is_some_and(|r| !r.is_null());
    let op = msg.get("op").and_then(Value::as_str);
    asked && op.is_none_or(|op| baude_wire::unnull::is_request(op) || !known(op))
}

/// The answer to a request the schema refused as it went: an error reply, as the other end would have made it.
fn refused(msg: &Value, bad: String) -> Line {
    let req = msg
        .get("req")
        .and_then(|r| Option::<baude_wire::Integer>::deserialize(r).ok());
    let raw = encode(wire::Error {
        req,
        error: "invalid data type".into(),
        code: Some(wire::ErrorCode::InvalidDataType),
        detail: Some(bad),
        ..Default::default()
    });
    Line::of(raw).expect("an error reply has a head")
}

/// Is op one of the schema's (any message's)?
fn known(op: &str) -> bool {
    #[derive(serde::Serialize)]
    struct OpOnly<'a> {
        op: &'a str,
    }
    let only = serde_json::to_value(OpOnly { op }).unwrap_or_default();
    baude_wire::unnull::check(&only).is_none_or(|bad| !bad.starts_with("no op "))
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

/// The host's Info as its hello gave it. A host a version apart may say what this one can't read: then only its
/// id and name are taken, which is all a tool needs of it to reach it.
fn info_of(hello: &Line) -> wire::Info {
    if let Ok(reply) = hello.as_::<wire::HelloReply>() {
        return reply.server.unwrap_or_default();
    }
    #[derive(Default, Deserialize)]
    struct Named {
        #[serde(default, deserialize_with = "args::text")]
        id: Option<String>,
        #[serde(default, deserialize_with = "args::text")]
        name: Option<String>,
    }
    #[derive(Default, Deserialize)]
    struct Hello {
        #[serde(default)]
        server: Option<Named>,
    }
    let named = hello
        .as_::<Hello>()
        .unwrap_or_default()
        .server
        .unwrap_or_default();
    wire::Info {
        id: named.id.unwrap_or_default(),
        name: named.name,
        ..Default::default()
    }
}

/// (channel, the server's info) past hello, or an OSError: what didn't answer.
fn hello(
    ch: Channel,
    timeout: Duration,
    what: &str,
    here: bool,
    as_: Option<&str>,
) -> Result<(Channel, wire::Info), Error> {
    ch.set_timeout(Some(timeout));
    ch.send_msg(wire::Hello {
        client: Some("tool".into()),
        version: Some(constants::VERSION.into()),
        here: here.then_some(true),
        r#as: as_.filter(|a| !a.is_empty()).map(str::to_owned),
        ..Default::default()
    });
    let got = ch.reply();
    let Some(reply) = got.as_ref().filter(|r| r.is("hello")) else {
        ch.close();
        let silent = got.is_none();
        let said = got.map(|r| r.said()).unwrap_or_default();
        return Err(Error::os(if silent {
            format!("{what} didn't answer")
        } else if said.is_empty() {
            format!("{what} isn't a Baude host")
        } else {
            said
        }));
    };
    ch.set_timeout(None);
    Ok((ch, info_of(reply)))
}

/// A member's hello has this long: it says all its models (half a megabyte of them), over whatever way there is.
pub(crate) const HELLO: Duration = Duration::from_secs(30);

/// (channel, info) for a host process wherever it is: as_, meta, agent say who it's from.
pub(crate) fn reach(
    place: &Where,
    timeout: Duration,
    from: &From,
) -> Result<(Channel, wire::Info), Error> {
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
            let me = from.me.as_deref().filter(|m| !m.is_empty());
            ch.send_msg(wire::Relay {
                to: Some(host.clone()),
                req: Some(Some(0.into())),
                r#as: me.map(str::to_owned),
                as_meta: from.meta.then_some(true),
                as_agent: from
                    .agent
                    .clone()
                    .filter(|_| from.me.is_none() && !from.meta),
                ..Default::default()
            });
            let reply = ch.reply();
            let Some(_) = reply.as_ref().filter(|r| r.is("relayed")) else {
                ch.close();
                let said = reply.map(|r| r.said()).unwrap_or_default();
                return Err(Error::os(if said.is_empty() {
                    "the host process here didn't answer".into()
                } else {
                    said
                }));
            };
            hello(ch, timeout.max(HELLO), host, false, None)
        }
    }
}
