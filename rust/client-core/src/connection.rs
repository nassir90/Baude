//! One Baude connection, with correlated replies and ordered desktop updates.

use baude_wire::text::is_id;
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
use tokio::sync::{Notify, mpsc, watch};

#[cfg(not(target_arch = "wasm32"))]
pub use crate::reach::{runtime_dir, socket_path};
use crate::{
    reach::{self, Channel, Diagnostics},
    rt::{self, Instant, Interval, Task},
    state::DesktopUpdate,
};

pub(crate) const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// A host's on another machine: its hello says all its models (half a megabyte of them), over whatever way there is.
const FAR_HELLO_TIMEOUT: Duration = Duration::from_secs(30);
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
                    .filter(|id| is_id(id))
                    .ok_or_else(|| missing("a valid host id"))?,
                socket: address.path.map(PathBuf::from),
            },
            WhereVia::Server => Self::Server {
                url: address.url.unwrap_or_default(),
                host: address
                    .host
                    .filter(|id| is_id(id))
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
    /// The host refused it: what it said, its code (background_running, say) and detail, for one who acts on them.
    #[error("{error}")]
    Refused { error: String, code: Option<baude_wire::types::ErrorCode>, detail: Option<String> },
}

impl Error {
    /// The host's code for a refusal, if it was one and gave one.
    pub fn code(&self) -> Option<&baude_wire::types::ErrorCode> {
        match self {
            Self::Refused { code, .. } => code.as_ref(),
            _ => None,
        }
    }

    /// The host's detail for a refusal (what it's running, say).
    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::Refused { detail, .. } => detail.as_deref(),
            _ => None,
        }
    }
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
            return Error::Refused {
                error: err.error,
                code: err.code,
                detail: err.detail,
            };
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
            heard,
            keep,
        } = reach::open(endpoint).await?;
        if let Endpoint::Mesh { member, .. } = endpoint {
            if !is_id(member) {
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
        let reply: HelloReply = match exchange(&mut channel, &hello, if local { HELLO_TIMEOUT } else { FAR_HELLO_TIMEOUT }).await {
            Ok(reply) => reply,
            Err(error) => return Err(with_diagnostics(error, &diagnostics)),
        };
        let server = reply
            .server
            .ok_or_else(|| Error::Protocol("host hello has no server info".into()))?;
        if !is_id(&server.id) {
            return Err(Error::Protocol("host hello has no valid host id".into()));
        }

        let (outgoing, writes) = mpsc::channel(QUEUE_SIZE);
        let (update_tx, updates) = mpsc::channel(QUEUE_SIZE);
        let (status, disconnected) = watch::channel(None);
        let pending = Pending::default();
        let worker_pending = ClearPending(Arc::clone(&pending));
        let worker = rt::spawn(async move {
            let _keep = keep;
            let error = run(channel, &heard, writes, &update_tx, &worker_pending.0).await;
            let _ = status.send(Some(with_diagnostics(error, &diagnostics).to_string()));
            drop(worker_pending);
        });
        let client = Client {
            outgoing,
            pending,
            sequence: Arc::new(AtomicI64::new(1)),
            trace_from: trace_from(&server, identity),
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
    /// Told when its host may be there again: it's tried at once, not at its next retry. (A try under way goes on, and
    /// one more is made at once if it fails.)
    pub retry: Arc<Notify>,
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
        let retry = Arc::<Notify>::default();
        let hurried = retry.clone();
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
                    tokio::select! {
                        () = rt::sleep(delay) => {}
                        () = hurried.notified() => delays = endpoint.reconnect_delays(),
                    }
                }
            }
        });
        Self {
            events,
            retry,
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

/// A request's line with a trace of its own (Trace: a new trace's id and span, from this app) if its host takes them
/// (Info's traces) and it's one that takes one (TRACED), so the errors it's answered with name who sent it (P720).
fn encode_traced<Q: Message>(id: i64, message: &Q, from: Option<&serde_json::Value>) -> Result<String, Error> {
    let Some(from) = from.filter(|_| baude_wire::TRACED.contains(&Q::OP)) else {
        return encode_with_req(id, message);
    };
    let mut line = serde_json::to_value(WithReq { req: id, body: message }).map_err(Error::Json)?;
    if let Some(fields) = line.as_object_mut()
        && !fields.contains_key("trace")
    {
        let hex = || uuid::Uuid::new_v4().simple().to_string();
        fields.insert(
            "trace".into(),
            serde_json::json!({"id": hex(), "span": hex()[..16], "parent": null, "from": from}),
        );
    }
    serde_json::to_string(&line).map_err(Error::Json)
}

/// Who this app's requests are from, as a trace says (TraceFrom), for a host that takes traces; None for one that
/// doesn't (it'd refuse a request with one).
fn trace_from(server: &Info, identity: &Identity) -> Option<serde_json::Value> {
    // (a web page has no process id to give: asking for one panics there)
    let pid = (!cfg!(target_arch = "wasm32")).then(std::process::id);
    (server.traces == Some(true)).then(|| {
        serde_json::json!({"app": identity.client, "pid": pid, "commit": identity.commit})
    })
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
            // (a line that isn't a wire frame at all: something else listens there, said so, not in serde's
            // words: BaudeInternal#650)
            let reply = read(channel).await.map_err(|error| match error {
                Error::Json(_) => Error::Protocol(crate::copy::say("hosts.not_a_host", &[])),
                error => error,
            })?;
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
    heard: &std::sync::atomic::AtomicU64,
    mut writes: mpsc::Receiver<String>,
    updates: &mpsc::Sender<DesktopUpdate>,
    pending: &Pending,
) -> Error {
    let (writer, reader) = channel.split();
    let mut reader = reader;
    // Keep write and read futures separate so a blocked socket write cannot stall reads.
    let read_frames = async {
        loop {
            // (gone once nothing at all has come for SILENT_S, not while a long line still is)
            let frame = loop {
                let had = heard.load(Ordering::Relaxed);
                let next = rt::timeout(Duration::from_secs(constants::SILENT_S as u64), async {
                    loop {
                        let line = reader.next().await.ok_or(Error::Closed)??;
                        if !line.trim().is_empty() {
                            return parse(line);
                        }
                    }
                })
                .await;
                match next {
                    Ok(frame) => break frame,
                    Err(_) if heard.load(Ordering::Relaxed) == had => break Err(Error::Timeout),
                    Err(_) => {}
                }
            };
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
    /// Who its requests are from, put in each one's trace (None: its host takes no traces).
    trace_from: Option<serde_json::Value>,
}

// Reserve capacity before journaling. A closed queue must not create an attempt,
// and the network writer must never see a line while its journal is still pending.
async fn queue_after<F: std::future::Future<Output = bool>>(
    outgoing: &mpsc::Sender<String>, line: String, ready: impl FnOnce() -> F,
) -> Result<(), Error> {
    let permit = outgoing.reserve().await.map_err(|_| Error::Closed)?;
    if !ready().await { return Err(Error::Closed); }
    permit.send(line);
    Ok(())
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[tokio::test]
async fn queue_waits_for_durability_and_skips_closed_channels() {
    let (tx, mut rx) = mpsc::channel(1);
    let (ack, wait) = tokio::sync::oneshot::channel();
    let mut queued = Box::pin(queue_after(&tx, "edit".into(), || async { wait.await.unwrap() }));
    assert!(futures_util::poll!(&mut queued).is_pending());
    assert!(rx.try_recv().is_err());
    ack.send(true).unwrap();
    queued.await.unwrap();
    assert_eq!(rx.recv().await.as_deref(), Some("edit"));
    assert!(queue_after(&tx, "bad".into(), || async { false }).await.is_err());
    assert!(rx.try_recv().is_err());
    drop(rx);
    assert!(queue_after(&tx, "gone".into(), || async { panic!("journaled without a slot") }).await.is_err());
}

impl Client {
    /// Send a typed protocol message that needs no correlated reply (e.g. subscribe, detach).
    pub async fn send<Q: Message>(&self, message: &Q) -> Result<(), Error> {
        self.send_line(encode_message(message)?).await
    }

    /// Send a typed request with a correlated `req` id and receive its stream of reply frames.
    pub async fn stream<Q: Message>(&self, request: &Q) -> Result<FrameReplies, Error> {
        self.stream_after(request, || std::future::ready(true)).await
    }

    async fn stream_after<Q: Message, F: std::future::Future<Output = bool>>(
        &self, request: &Q, ready: impl FnOnce() -> F,
    ) -> Result<FrameReplies, Error> {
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
        let line = encode_traced(id, request, self.trace_from.as_ref())?;
        queue_after(&self.outgoing, line, ready).await?;
        Ok(replies)
    }

    /// A single request/reply pair, checked against the generated protocol types.
    pub async fn call<Q: Message, R: Message>(&self, request: &Q) -> Result<R, Error> {
        self.call_after(request, || std::future::ready(true)).await
    }

    pub(crate) async fn call_after<Q: Message, R: Message, F: std::future::Future<Output = bool>>(
        &self, request: &Q, ready: impl FnOnce() -> F,
    ) -> Result<R, Error> {
        if Q::KIND != Kind::Request || R::KIND != Kind::Reply {
            return Err(Error::Protocol(
                "call expects a request type and a reply type".into(),
            ));
        }
        rt::timeout(REQUEST_TIMEOUT, async {
            let mut replies = self.stream_after(request, ready).await?;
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
            changes: None,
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

#[cfg(test)]
mod traces {
    use super::*;

    /// P720: a request that takes a trace goes with one (a new trace's 32-digit id, a 16-digit span, from this app) to
    /// a host that takes them; to one that doesn't, or with one that doesn't take one (hello), it goes as it was.
    #[test]
    fn requests_carry_a_trace_only_where_its_taken() {
        let attach = baude_wire::types::Attach { session: "s1".into(), ..Default::default() };
        let from = serde_json::json!({"app": "baude-gpui", "pid": 7, "commit": "abc"});
        let line: serde_json::Value = serde_json::from_str(&encode_traced(4, &attach, Some(&from)).unwrap()).unwrap();
        let trace = &line["trace"];
        assert_eq!((line["req"].as_i64(), line["op"].as_str()), (Some(4), Some("attach")));
        assert_eq!(trace["id"].as_str().map(str::len), Some(32));
        assert_eq!(trace["span"].as_str().map(str::len), Some(16));
        assert_eq!(trace["from"], from);
        assert!(trace["parent"].is_null());
        let again: serde_json::Value = serde_json::from_str(&encode_traced(5, &attach, Some(&from)).unwrap()).unwrap();
        assert_ne!(again["trace"]["id"], trace["id"], "each its own trace");
        let plain: serde_json::Value = serde_json::from_str(&encode_traced(4, &attach, None).unwrap()).unwrap();
        assert!(plain.get("trace").is_none(), "a host that takes none");
        let hello = baude_wire::types::Hello::default();
        let hello: serde_json::Value = serde_json::from_str(&encode_traced(1, &hello, Some(&from)).unwrap()).unwrap();
        assert!(hello.get("trace").is_none(), "hello takes none");
        // (the host reads it as the request's own)
        assert!(matches!(baude_wire::Request::decode(&line), Ok(baude_wire::Request::Attach(a)) if a.trace.is_some()));
        assert!(baude_wire::TRACED.contains(&"attach") && !baude_wire::TRACED.contains(&"hello"));
    }
}

#[cfg(all(test, unix))]
mod retries {
    use super::*;

    /// A host that's down, and may be back: tried at once when told so, not at its next retry.
    #[tokio::test]
    async fn a_host_that_may_be_back_is_tried_at_once() {
        let home = tempfile::tempdir().unwrap();
        let mut sub = DesktopSubscription::spawn(Endpoint::Unix(home.path().join("none.sock")), Identity::default());
        // (the third failure: the next try's 4 s off)
        for _ in 0..3 {
            assert!(matches!(sub.events.recv().await, Some(DesktopEvent::Disconnected { .. })));
        }
        let began = std::time::Instant::now();
        sub.retry.notify_one();
        assert!(matches!(sub.events.recv().await, Some(DesktopEvent::Disconnected { .. })));
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
    }
}
