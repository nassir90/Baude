//! One Baude connection, with correlated replies and ordered desktop updates.

use std::{
    collections::HashMap,
    io,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicI64, Ordering},
    },
    time::Duration,
};

use backon::{BackoffBuilder, ExponentialBuilder};
use baude_wire::{
    Kind, Message, constants,
    types::{
        Error as WireError, Hello, HelloOp, HelloReply, Inbox, InboxOp, Info, Ping, PingOp, Relay,
        RelayOp, Relayed, Subscribe, SubscribeOp, Where,
    },
};
use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

#[cfg(not(target_arch = "wasm32"))]
pub use crate::reach::{runtime_dir, socket_path};
use crate::{
    reach::{self, Channel, Diagnostics},
    rt::{self, Instant, Interval, Task},
    state::DesktopUpdate,
};

pub(crate) const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const QUEUE_SIZE: usize = 256;

#[derive(Clone, Debug)]
pub enum Endpoint {
    Local,
    Unix(PathBuf),
    Ssh {
        destination: String,
        strict: bool,
    },
    Mesh {
        member: String,
        socket: Option<PathBuf>,
    },
    /// A host that dials out to a Baude server, reached through it. `url` is the server's address; empty in
    /// the browser, for the server the page came from.
    Server {
        url: String,
        host: String,
    },
}

impl Endpoint {
    /// Delays for reconnecting after failure. Start a new iterator after a healthy connection.
    pub fn reconnect_delays(&self) -> impl Iterator<Item = Duration> + use<> {
        let minimum = if matches!(self, Self::Ssh { .. } | Self::Server { .. }) {
            3
        } else {
            1
        };
        ExponentialBuilder::default()
            .with_min_delay(Duration::from_secs(minimum))
            .with_max_delay(Duration::from_secs(30))
            .without_max_times()
            .build()
    }
}

impl TryFrom<Where> for Endpoint {
    type Error = Error;

    fn try_from(address: Where) -> Result<Self, Error> {
        use baude_wire::types::WhereVia;
        let missing = |field| Error::Protocol(format!("host address is missing {field}"));
        Ok(match address.via {
            WhereVia::Local => Self::Local,
            WhereVia::Unix => Self::Unix(address.path.ok_or_else(|| missing("path"))?.into()),
            WhereVia::Ssh => Self::Ssh {
                destination: address.dest.ok_or_else(|| missing("dest"))?,
                strict: address.strict.unwrap_or(false),
            },
            WhereVia::Mesh => Self::Mesh {
                member: address
                    .host
                    .filter(|id| valid_id(id))
                    .ok_or_else(|| missing("a valid host id"))?,
                socket: address.path.map(PathBuf::from),
            },
            WhereVia::Server => Self::Server {
                url: address.url.unwrap_or_default(),
                host: address
                    .host
                    .filter(|id| valid_id(id))
                    .ok_or_else(|| missing("a valid host id"))?,
            },
        })
    }
}

#[derive(Clone, Debug)]
pub struct Identity {
    pub client: String,
    pub commit: Option<String>,
    /// Act as this chat: hello's `as` on this machine, the relay's `as` through the mesh.
    pub as_chat: Option<String>,
    /// Act for the meta agent through the mesh (the relay's `as_meta`).
    pub as_meta: bool,
    /// Act for this agent through the mesh (the relay's `as_agent`), unless `as_chat` or `as_meta` is set.
    pub as_agent: Option<String>,
}

impl Default for Identity {
    fn default() -> Self {
        Self {
            client: "baude".into(),
            // (the commit this app's code is, as every head tells its host: ☰ → Mesh shows it)
            #[cfg(not(target_arch = "wasm32"))]
            commit: crate::prefs::started(),
            #[cfg(target_arch = "wasm32")]
            commit: None,
            as_chat: None,
            as_meta: false,
            as_agent: None,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error("invalid wire frame: {0}")]
    Frame(String),
    #[error("the host did not answer in time")]
    Timeout,
    #[error("the host connection closed")]
    Closed,
    #[error("{0}")]
    Protocol(String),
}

/// One wire frame received from a host, with its header (`op`, `req`) already validated.
#[derive(Clone, Debug)]
pub struct Frame {
    pub op: String,
    pub req: Option<i64>,
    raw: Arc<str>,
}

impl Frame {
    /// Decode this frame into a generated wire message type, checking that its `op` matches.
    pub fn decode<T: Message>(&self) -> Result<T, Error> {
        if self.op != T::OP {
            return Err(self.into_error());
        }
        baude_wire::decode_line(self.raw.as_bytes()).map_err(Error::Json)
    }

    /// Decode this frame into a caller-defined tagged enum (e.g. `#[serde(tag = "op")]`) or struct.
    pub fn decode_as<T: DeserializeOwned>(&self) -> Result<T, Error> {
        serde_json::from_str(&self.raw).map_err(Error::Json)
    }

    /// If this frame is a wire `error` reply, decode it as `baude_wire::types::Error`.
    pub fn decode_error(&self) -> Option<WireError> {
        (self.op == WireError::OP)
            .then(|| baude_wire::decode_line(self.raw.as_bytes()).ok())
            .flatten()
    }

    /// Turn an unexpected or error frame into a protocol `Error`.
    pub fn into_error(&self) -> Error {
        if let Some(err) = self.decode_error() {
            return Error::Protocol(err.error);
        }
        #[derive(Deserialize)]
        struct Fallback {
            error: Option<String>,
        }
        let text = serde_json::from_str::<Fallback>(&self.raw)
            .ok()
            .and_then(|f| f.error)
            .unwrap_or_else(|| "unexpected host reply".into());
        Error::Protocol(text)
    }

    /// Raw JSON line text as received on the wire.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    // Transitional bridge for callers still migrating from untyped Replies; deleted once none remain.
    pub(crate) fn into_value(self) -> Result<Value, Error> {
        serde_json::from_str(&self.raw).map_err(Error::Json)
    }
}

type Pending = Arc<Mutex<HashMap<i64, mpsc::Sender<Frame>>>>;

/// Maintains the connection until dropped. Dropping it closes only this connection.
pub struct Connection {
    pub server: Info,
    pub client: Client,
    /// An ordered stream of typed unsolicited events and state-updating replies.
    pub updates: mpsc::Receiver<DesktopUpdate>,
    /// Becomes Some when the connection ends. Cached state can remain visible.
    pub disconnected: watch::Receiver<Option<String>>,
    _worker: Task,
}

impl Connection {
    pub async fn connect(endpoint: &Endpoint, identity: &Identity) -> Result<Self, Error> {
        let reach::Opened {
            mut channel,
            diagnostics,
            keep,
        } = reach::open(endpoint).await?;
        if let Endpoint::Mesh { member, .. } = endpoint {
            if !valid_id(member) {
                return Err(Error::Protocol("invalid mesh member id".into()));
            }
            let relay = Relay {
                op: RelayOp::Value,
                req: Some(Some(0.into())),
                trace: None,
                to: Some(member.clone()),
                as_agent: identity
                    .as_agent
                    .as_ref()
                    .filter(|_| identity.as_chat.is_none() && !identity.as_meta)
                    .cloned(),
                as_meta: identity.as_meta.then_some(true),
                r#as: identity.as_chat.clone(),
            };
            let _: Relayed = exchange(
                &mut channel,
                &relay,
                Duration::from_secs(constants::OPEN_S as u64 + 5),
            )
            .await?;
        }
        let local = matches!(endpoint, Endpoint::Local | Endpoint::Unix(_));
        let hello = Hello {
            op: HelloOp::Value,
            req: None,
            client: Some(identity.client.clone()),
            version: Some(constants::VERSION.into()),
            commit: identity.commit.clone(),
            here: local.then_some(true),
            r#as: local.then(|| identity.as_chat.clone()).flatten(),
            task: None,
        };
        let reply: HelloReply = match exchange(&mut channel, &hello, HELLO_TIMEOUT).await {
            Ok(reply) => reply,
            Err(error) => return Err(with_diagnostics(error, &diagnostics)),
        };
        let server = reply
            .server
            .ok_or_else(|| Error::Protocol("host hello has no server info".into()))?;
        if !valid_id(&server.id) {
            return Err(Error::Protocol("host hello has no valid host id".into()));
        }

        let (outgoing, writes) = mpsc::channel(QUEUE_SIZE);
        let (update_tx, updates) = mpsc::channel(QUEUE_SIZE);
        let (status, disconnected) = watch::channel(None);
        let pending = Pending::default();
        let worker_pending = ClearPending(Arc::clone(&pending));
        let worker = rt::spawn(async move {
            let _keep = keep;
            let error = run(channel, writes, &update_tx, &worker_pending.0).await;
            let _ = status.send(Some(with_diagnostics(error, &diagnostics).to_string()));
            drop(worker_pending);
        });
        let client = Client {
            outgoing,
            pending,
            sequence: Arc::new(AtomicI64::new(1)),
        };
        Ok(Self {
            server,
            client,
            updates,
            disconnected,
            _worker: worker,
        })
    }
}

/// An automatically reconnecting desktop subscription for one configured endpoint.
/// Each connection supplies its own Client; requests are never replayed after losing a socket.
pub struct DesktopSubscription {
    pub events: mpsc::Receiver<DesktopEvent>,
    _worker: Task,
}

pub enum DesktopEvent {
    Connected {
        server: Box<Info>,
        client: Client,
    },
    Update(DesktopUpdate),
    Disconnected {
        host: Option<String>,
        reason: String,
    },
}

impl DesktopSubscription {
    pub fn spawn(endpoint: Endpoint, identity: Identity) -> Self {
        let (events_tx, events) = mpsc::channel(QUEUE_SIZE);
        let worker = rt::spawn(async move {
            let mut delays = endpoint.reconnect_delays();
            let mut host = None;
            loop {
                let since = Instant::now();
                let reason = match Connection::connect(&endpoint, &identity).await {
                    Ok(mut connection) => {
                        host = Some(connection.server.id.clone());
                        let server = Box::new(connection.server.clone());
                        let client = connection.client.clone();
                        if events_tx
                            .send(DesktopEvent::Connected { server, client })
                            .await
                            .is_err()
                        {
                            return;
                        }
                        match connection.client.subscribe_desktop().await {
                            Ok(_inbox) => {
                                // The ordered update queue includes the Inbox snapshot.
                                while let Some(update) = connection.updates.recv().await {
                                    if events_tx.send(DesktopEvent::Update(update)).await.is_err() {
                                        return;
                                    }
                                }
                                connection
                                    .disconnected
                                    .borrow()
                                    .clone()
                                    .unwrap_or_else(|| Error::Closed.to_string())
                            }
                            Err(error) => error.to_string(),
                        }
                    }
                    Err(error) => error.to_string(),
                };
                if events_tx
                    .send(DesktopEvent::Disconnected {
                        host: host.clone(),
                        reason,
                    })
                    .await
                    .is_err()
                {
                    return;
                }
                if since.elapsed() >= Duration::from_secs(constants::SILENT_S as u64) {
                    delays = endpoint.reconnect_delays();
                }
                if let Some(delay) = delays.next() {
                    rt::sleep(delay).await;
                }
            }
        });
        Self {
            events,
            _worker: worker,
        }
    }
}

struct ClearPending(Pending);
impl Drop for ClearPending {
    fn drop(&mut self) {
        self.0.lock().unwrap().clear();
    }
}

fn with_diagnostics(error: Error, diagnostics: &Diagnostics) -> Error {
    let tail = diagnostics.lock().unwrap();
    let text = String::from_utf8_lossy(&tail);
    if text.trim().is_empty() {
        error
    } else {
        Error::Protocol(format!("{error}: {}", text.trim()))
    }
}

/// Can this be given to ssh as where to go: a name, user@host or an address, not an option?
pub(crate) fn valid_destination(destination: &str) -> bool {
    !destination.is_empty()
        && !destination.starts_with('-')
        && destination
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.@%:[]+-".contains(&c))
}

pub(crate) fn valid_id(id: &str) -> bool {
    id.len() <= 64
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

fn encode_message<Q: Message>(message: &Q) -> Result<String, Error> {
    let mut bytes = baude_wire::encode_line(message)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    String::from_utf8(bytes).map_err(|error| Error::Frame(error.to_string()))
}

#[derive(Serialize)]
struct WithReq<'a, Q: Serialize> {
    req: i64,
    #[serde(flatten)]
    body: &'a Q,
}

fn encode_with_req<Q: Message>(id: i64, message: &Q) -> Result<String, Error> {
    serde_json::to_string(&WithReq {
        req: id,
        body: message,
    })
    .map_err(Error::Json)
}

async fn exchange<Q: Message, R: Message>(
    channel: &mut Channel,
    message: &Q,
    wait: Duration,
) -> Result<R, Error> {
    let line = encode_message(message)?;
    rt::timeout(wait, async {
        channel.send(line).await?;
        loop {
            let reply = read(channel).await?;
            if reply.op == Ping::OP {
                continue;
            }
            if reply.op == R::OP {
                return reply.decode::<R>();
            }
            return Err(reply.into_error());
        }
    })
    .await
    .map_err(|_| Error::Timeout)?
}

async fn read(channel: &mut Channel) -> Result<Frame, Error> {
    loop {
        let line = channel.next().await.ok_or(Error::Closed)??;
        if line.trim().is_empty() {
            continue;
        }
        return parse(line);
    }
}

async fn run(
    channel: Channel,
    mut writes: mpsc::Receiver<String>,
    updates: &mpsc::Sender<DesktopUpdate>,
    pending: &Pending,
) -> Error {
    let (writer, reader) = channel.split();
    let mut reader = reader;
    // Keep write and read futures separate so a blocked socket write cannot stall reads.
    let read_frames = async {
        loop {
            let frame = rt::timeout(Duration::from_secs(constants::SILENT_S as u64), async {
                loop {
                    let line = reader.next().await.ok_or(Error::Closed)??;
                    if !line.trim().is_empty() {
                        return parse(line);
                    }
                }
            })
            .await
            .unwrap_or(Err(Error::Timeout));
            let frame = match frame {
                Ok(frame) => frame,
                Err(error) => return error,
            };
            if frame.op == Ping::OP {
                continue;
            }
            let reply = frame
                .req
                .and_then(|id| pending.lock().unwrap().get(&id).cloned());
            // These replies and the events surrounding them must reach the reducer in wire order.
            if frame.req.is_none() || DesktopUpdate::handles(&frame.op) {
                if let Ok(Some(update)) = DesktopUpdate::from_frame(&frame) {
                    if updates.try_send(update).is_err() {
                        return Error::Protocol(
                            "desktop updates could not keep up with the host".into(),
                        );
                    }
                }
            }
            if let Some(reply) = reply {
                if let Err(mpsc::error::TrySendError::Full(_)) = reply.try_send(frame) {
                    return Error::Protocol(
                        "request replies could not keep up with the host".into(),
                    );
                }
            }
        }
    };
    let write_frames = async {
        let mut writer = writer;
        let mut ping = Interval::new(Duration::from_secs(constants::PING_S as u64));
        let ping_line = encode_message(&Ping { op: PingOp::Value }).expect("ping encodes");
        loop {
            let line = tokio::select! {
                _ = ping.tick() => ping_line.clone(),
                next = writes.recv() => match next { Some(line) => line, None => return Error::Closed },
            };
            if let Err(error) = writer.send(line).await {
                return error;
            }
        }
    };
    tokio::select! { error = read_frames => error, error = write_frames => error }
}

fn parse(line: String) -> Result<Frame, Error> {
    #[derive(Deserialize)]
    struct Header {
        op: Option<String>,
        #[serde(default)]
        req: Option<i64>,
    }
    let header: Header = serde_json::from_str(&line)?;
    let Some(op) = header.op else {
        return Err(Error::Protocol("wire frame needs an operation".into()));
    };
    Ok(Frame {
        op,
        req: header.req,
        raw: Arc::from(line),
    })
}

#[derive(Clone)]
pub struct Client {
    outgoing: mpsc::Sender<String>,
    pending: Pending,
    sequence: Arc<AtomicI64>,
}

impl Client {
    /// Send a typed protocol message that needs no correlated reply (e.g. subscribe, detach).
    pub async fn send<Q: Message>(&self, message: &Q) -> Result<(), Error> {
        self.send_line(encode_message(message)?).await
    }

    /// Send a typed request with a correlated `req` id and receive its stream of reply frames.
    pub async fn stream<Q: Message>(&self, request: &Q) -> Result<FrameReplies, Error> {
        if Q::KIND != Kind::Request {
            return Err(Error::Protocol("stream expects a request type".into()));
        }
        let id = self.sequence.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(QUEUE_SIZE);
        self.pending.lock().unwrap().insert(id, tx);
        let replies = FrameReplies {
            id,
            pending: Arc::clone(&self.pending),
            rx,
        };
        self.send_line(encode_with_req(id, request)?).await?;
        Ok(replies)
    }

    /// A single request/reply pair, checked against the generated protocol types.
    pub async fn call<Q: Message, R: Message>(&self, request: &Q) -> Result<R, Error> {
        if Q::KIND != Kind::Request || R::KIND != Kind::Reply {
            return Err(Error::Protocol(
                "call expects a request type and a reply type".into(),
            ));
        }
        rt::timeout(REQUEST_TIMEOUT, async {
            let mut replies = self.stream(request).await?;
            let reply = replies.recv().await?;
            reply.decode::<R>()
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    /// A single request/reply pair returning either the expected reply or the host's typed `Error` reply.
    pub async fn call_or_error<Q: Message, R: Message>(
        &self,
        request: &Q,
    ) -> Result<Result<R, Box<WireError>>, Error> {
        if Q::KIND != Kind::Request || R::KIND != Kind::Reply {
            return Err(Error::Protocol(
                "call_or_error expects a request type and a reply type".into(),
            ));
        }
        rt::timeout(REQUEST_TIMEOUT, async {
            let mut replies = self.stream(request).await?;
            let reply = replies.recv().await?;
            if reply.op == R::OP {
                Ok(Ok(reply.decode::<R>()?))
            } else if let Some(err) = reply.decode_error() {
                Ok(Err(Box::new(err)))
            } else {
                Err(reply.into_error())
            }
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    /// Begin the desktop listing and request its Inbox snapshot on the same connection.
    pub async fn subscribe_desktop(&self) -> Result<FrameReplies, Error> {
        self.send(&Subscribe {
            op: SubscribeOp::Value,
            req: None,
            trace: None,
            archived: Some(true),
        })
        .await?;
        self.stream(&Inbox {
            op: InboxOp::Value,
            req: None,
            trace: None,
        })
        .await
    }

    async fn send_line(&self, line: String) -> Result<(), Error> {
        self.outgoing.send(line).await.map_err(|_| Error::Closed)
    }

    // Transitional untyped helpers kept only while remaining callers migrate; deleted once unused.
    pub async fn notify(&self, message: Value) -> Result<(), Error> {
        if message.get("op").and_then(Value::as_str).is_none() {
            return Err(Error::Protocol("a request needs an operation".into()));
        }
        self.send_line(message.to_string()).await
    }

    pub async fn request(&self, mut message: Value) -> Result<Replies, Error> {
        let Some(obj) = message.as_object_mut() else {
            return Err(Error::Protocol("a request must be a JSON object".into()));
        };
        if obj.get("op").and_then(Value::as_str).is_none() {
            return Err(Error::Protocol("a request needs an operation".into()));
        }
        let id = self.sequence.fetch_add(1, Ordering::Relaxed);
        obj.insert("req".into(), json!(id));
        let (tx, rx) = mpsc::channel(QUEUE_SIZE);
        self.pending.lock().unwrap().insert(id, tx);
        let replies = Replies {
            inner: FrameReplies {
                id,
                pending: Arc::clone(&self.pending),
                rx,
            },
        };
        self.send_line(message.to_string()).await?;
        Ok(replies)
    }
}

/// Drop this when the last expected reply arrives or the caller cancels.
pub struct FrameReplies {
    id: i64,
    pending: Pending,
    rx: mpsc::Receiver<Frame>,
}

impl FrameReplies {
    /// The request's number, which its answers carry back (another message on the same request sends it too).
    pub fn id(&self) -> i64 {
        self.id
    }

    pub async fn recv(&mut self) -> Result<Frame, Error> {
        self.rx.recv().await.ok_or(Error::Closed)
    }

    /// Receive the next frame and decode it into a typed `#[serde(tag = "op")]` enum or struct.
    pub async fn recv_as<T: DeserializeOwned>(&mut self) -> Result<T, Error> {
        self.recv().await?.decode_as()
    }
}

impl Drop for FrameReplies {
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.id);
    }
}

/// Transitional untyped reply stream; deleted once every caller uses `FrameReplies` / `call`.
pub struct Replies {
    inner: FrameReplies,
}

impl Replies {
    pub fn id(&self) -> i64 {
        self.inner.id()
    }

    pub async fn recv(&mut self) -> Result<Value, Error> {
        self.inner.recv().await?.into_value()
    }
}
