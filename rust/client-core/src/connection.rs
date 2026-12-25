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
    reach::{self, Channel, Diagnostics, Heard},
    rt::{self, Instant, Interval, Task},
    state::DesktopUpdate,
};

pub(crate) const HELLO_TIMEOUT: Duration = Duration::from_secs(5);
/// A host's on another machine: its hello says all its models (half a megabyte of them), over whatever way there is.
const FAR_HELLO_TIMEOUT: Duration = Duration::from_secs(30);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const QUEUE_SIZE: usize = 256;
/// How long a host's own way is given before the mesh is tried too.
const OWN_FIRST: Duration = Duration::from_secs(3);
/// A host pings every PING_S, a little late while it's busy: one in doubt (this machine's host process lost it) that's
/// missed one, and hasn't answered what it's asked then within ANSWERS, is gone.
const DOUBTED: Duration = Duration::from_secs(constants::PING_S as u64 + 2);
const ANSWERS: Duration = Duration::from_secs(3);
/// The most a move back to a host's own way waits for what's been asked by the mesh to be answered.
const MOVE_WAITS: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, PartialEq, Eq)]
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
    heard: Arc<Heard>,
    _worker: Task,
}

impl Connection {
    fn ended(&self) -> bool {
        self.disconnected.borrow().is_some()
    }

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
        let listened = heard.clone();
        let worker = rt::spawn(async move {
            let _keep = keep;
            let error = run(channel, &listened, writes, &update_tx, &worker_pending.0).await;
            let _ = status.send(Some(with_diagnostics(error, &diagnostics).to_string()));
            drop(worker_pending);
        });
        let client = Client {
            outgoing,
            pending,
            sequence: Arc::new(AtomicI64::new(1)),
            trace_from: trace_from(&server, identity),
            lists_changes: server.lists_changes == Some(true),
<<<<<<< HEAD
            far: !local,
=======
            agent_pages: server.agent_pages == Some(true),
>>>>>>> origin/main
            wait: REQUEST_TIMEOUT,
        };
        Ok(Self {
            server,
            client,
            updates,
            disconnected,
            heard,
            _worker: worker,
        })
    }
}

/// An automatically reconnecting desktop subscription for one configured endpoint, by its own way or, while that's down,
/// through the mesh: one connection either way, so there's one answer to whether its host can be reached.
/// Each connection supplies its own Client; requests are never replayed after losing a socket.
pub struct DesktopSubscription {
    pub events: mpsc::Receiver<DesktopEvent>,
    /// Told when there's news of its host. Not connected, it's tried at once, not at its next retry (a try under way
    /// goes on, and one more is made at once if it fails); connected, it's let go of unless it's heard from.
    pub news: Arc<Notify>,
    /// The way there through this machine's host process, while its mesh has it.
    pub by_mesh: watch::Sender<Option<Endpoint>>,
    _worker: Task,
}

pub enum DesktopEvent {
    Connected {
        server: Box<Info>,
        client: Client,
        /// Through the mesh, its own way being down.
        by_mesh: bool,
    },
    Update(DesktopUpdate),
    Disconnected {
        host: Option<String>,
        reason: String,
    },
}

/// A host's own way, tried till it's there: each failure said, and waited after.
struct OwnWay {
    endpoint: Endpoint,
    identity: Identity,
    news: Arc<Notify>,
    failed: mpsc::UnboundedSender<String>,
}

impl OwnWay {
    async fn connect(&self, mut delay: Option<Duration>) -> Connection {
        let mut delays = self.endpoint.reconnect_delays();
        loop {
            if let Some(delay) = delay {
                tokio::select! {
                    () = rt::sleep(delay) => {}
                    () = self.news.notified() => delays = self.endpoint.reconnect_delays(),
                }
            }
            match Connection::connect(&self.endpoint, &self.identity).await {
                Ok(connection) => return connection,
                Err(error) => {
                    let _ = self.failed.send(error.to_string());
                    if matches!(error, Error::Timeout) {
                        reach::retire(&self.endpoint).await;
                    }
                }
            }
            delay = delays.next();
        }
    }
}

/// The way through the mesh, for as long as there is one: tried till it's there.
async fn through(by_mesh: &mut watch::Receiver<Option<Endpoint>>, identity: &Identity, mut delay: Option<Duration>) -> Connection {
    let mut delays = None;
    loop {
        let Some(endpoint) = by_mesh.borrow_and_update().clone() else {
            if by_mesh.changed().await.is_err() {
                std::future::pending::<()>().await;
            }
            continue;
        };
        let wait = delay.take().unwrap_or_default();
        let made = async {
            rt::sleep(wait).await;
            Connection::connect(&endpoint, identity).await
        };
        tokio::select! {
            made = made => if let Ok(connection) = made {
                return connection;
            },
            Ok(()) = by_mesh.changed() => continue,
        }
        delay = delays.get_or_insert_with(|| endpoint.reconnect_delays()).next();
    }
}

impl DesktopSubscription {
    pub fn spawn(endpoint: Endpoint, identity: Identity) -> Self {
        let (events_tx, events) = mpsc::channel(QUEUE_SIZE);
        let news = Arc::<Notify>::default();
        let (by_mesh, ways) = watch::channel(None);
        let worker = rt::spawn(keep(endpoint, identity, events_tx, news.clone(), ways));
        Self {
            events,
            news,
            by_mesh,
            _worker: worker,
        }
    }
}

/// Keeps a host connected till nobody listens.
async fn keep(
    endpoint: Endpoint,
    identity: Identity,
    events: mpsc::Sender<DesktopEvent>,
    news: Arc<Notify>,
    mut ways: watch::Receiver<Option<Endpoint>>,
) {
    let (failed, mut failures) = mpsc::unbounded_channel();
    let way = OwnWay { endpoint, identity: identity.clone(), news: news.clone(), failed };
    // (after a connection that ended soon, longer each time)
    let mut delays = way.endpoint.reconnect_delays();
    let mut mesh_delays = way.endpoint.reconnect_delays();
    let mut mesh_delay = None;
    let mut host = None;
    let mut own = Box::pin(way.connect(None));
    let mut grace = OWN_FIRST;
    let mut back = None;
    loop {
        let (mut connection, by_mesh) = if let Some(back) = back.take() {
            (back, false)
        } else {
            let missed = Notify::new();
            let meshed = async {
                tokio::select! {
                    () = rt::sleep(grace) => {}
                    () = missed.notified() => {}
                }
                through(&mut ways, &identity, mesh_delay.take()).await
            };
            tokio::pin!(meshed);
            loop {
                tokio::select! {
                    biased;
                    connection = &mut own => break (connection, false),
                    Some(reason) = failures.recv() => {
                        missed.notify_one();
                        if events.send(DesktopEvent::Disconnected { host: host.clone(), reason }).await.is_err() {
                            return;
                        }
                    }
                    connection = &mut meshed => break (connection, true),
                }
            }
        };
        let began = Instant::now();
        host = Some(connection.server.id.clone());
        let connected = DesktopEvent::Connected {
            server: Box::new(connection.server.clone()),
            client: connection.client.clone(),
            by_mesh,
        };
        if events.send(connected).await.is_err() {
            return;
        }
        let asked = connection.client.pending.clone();
        // (its own way back while the mesh has it, and how long it waits at most)
        let mut ready: Option<(Connection, Instant)> = None;
        let ended = {
            let served = serve(&mut connection, &events, (!by_mesh).then_some(&*news));
            tokio::pin!(served);
            loop {
                tokio::select! {
                    reason = &mut served => match reason {
                        Some(reason) => break Some(reason),
                        None => return,
                    },
                    own = &mut own, if by_mesh && ready.is_none() => ready = Some((own, Instant::now() + MOVE_WAITS)),
                    () = rt::sleep(Duration::from_millis(250)), if ready.is_some() => {
                        if ready.as_ref().is_some_and(|(own, _)| own.ended()) {
                            ready = None;
                            own = Box::pin(way.connect(delays.next()));
                        } else if asked.lock().unwrap().is_empty()
                            || ready.as_ref().is_some_and(|(_, until)| Instant::now() >= *until)
                        {
                            break None;
                        }
                    }
                }
            }
        };
        if by_mesh && let Some((ready, _)) = ready {
            if !ready.ended() {
                back = Some(ready);
                continue;
            }
            own = Box::pin(way.connect(delays.next()));
        }
        // (none: it was moved from, and what it was moved to has just gone)
        let reason = ended.unwrap_or_else(|| Error::Closed.to_string());
        // (its own way's failures while the mesh had it: old news)
        while failures.try_recv().is_ok() {}
        if events.send(DesktopEvent::Disconnected { host: host.clone(), reason }).await.is_err() {
            return;
        }
        let held = began.elapsed() >= Duration::from_secs(constants::SILENT_S as u64);
        if by_mesh {
            grace = Duration::ZERO;
            if held {
                mesh_delays = way.endpoint.reconnect_delays();
            } else {
                mesh_delay = mesh_delays.next();
            }
        } else {
            grace = OWN_FIRST;
            if held {
                delays = way.endpoint.reconnect_delays();
            }
            if connection.heard.quiet() >= DOUBTED {
                reach::retire(&way.endpoint).await;
            }
            own = Box::pin(way.connect(delays.next()));
        }
    }
}

/// A connection's updates passed on till it ends: why it did, or None once nobody listens. News of its host, with it
/// connected, has it asked something, and let go of if a ping's been missed and there's no answer.
async fn serve(connection: &mut Connection, events: &mpsc::Sender<DesktopEvent>, news: Option<&Notify>) -> Option<String> {
    // The ordered update queue includes the Inbox snapshot.
    if let Err(error) = connection.client.subscribe_desktop().await {
        return Some(error.to_string());
    }
    let mut doubted: Option<Instant> = None;
    loop {
        let left = doubted.map_or(DOUBTED, |asked| {
            DOUBTED.saturating_sub(connection.heard.quiet()).max(ANSWERS.saturating_sub(asked.elapsed()))
        });
        tokio::select! {
            update = connection.updates.recv() => {
                let Some(update) = update else {
                    let reason = connection.disconnected.borrow().clone();
                    return Some(reason.unwrap_or_else(|| Error::Closed.to_string()));
                };
                if events.send(DesktopEvent::Update(update)).await.is_err() {
                    return None;
                }
            }
            () = async { news.unwrap().notified().await }, if news.is_some() => {
                doubted = Some(Instant::now());
                connection.client.ask();
            }
            () = rt::sleep(left), if doubted.is_some() => {
                if connection.heard.quiet() >= DOUBTED {
                    return Some(Error::Timeout.to_string());
                }
                doubted = None;
            }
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
    heard: &Heard,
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
                    Err(_) if heard.quiet() >= Duration::from_secs(constants::SILENT_S as u64) => break Err(Error::Timeout),
                    Err(_) => {}
                }
            };
            let frame = match frame {
                Ok(frame) => frame,
                Err(error) => return error,
            };
            heard.hear();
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
    /// Its host can say only what's changed in its list of chats (Info's lists_changes).
    lists_changes: bool,
<<<<<<< HEAD
    /// Its host's on another machine: its list of chats comes in parts.
    far: bool,
=======
    /// Its host reads a page of a subagent's transcript, from its end too (Info's agent_pages).
    pub(crate) agent_pages: bool,
>>>>>>> origin/main
    /// How long a call's answer is waited for.
    wait: Duration,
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
    /// This client, its calls' answers waited for this long.
    pub(crate) fn answered_within(self, wait: Duration) -> Self {
        Self { wait, ..self }
    }

    /// One to a host that never answers.
    #[cfg(test)]
    pub(crate) fn to_nobody() -> Self {
<<<<<<< HEAD
        Self { outgoing: mpsc::channel(1).0, pending: Pending::default(), sequence: Arc::default(), trace_from: None, lists_changes: false, far: false, wait: Duration::ZERO }
=======
        Self { outgoing: mpsc::channel(1).0, pending: Pending::default(), sequence: Arc::default(), trace_from: None, lists_changes: false, agent_pages: false, wait: Duration::ZERO }
>>>>>>> origin/main
    }

    pub(crate) fn waits(&self) -> Duration {
        self.wait
    }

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
        rt::timeout(self.wait, async {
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
        rt::timeout(self.wait, async {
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
    /// Only what's changed of the listing, from a host that can say it: whole, it's a megabyte for a thousand chats,
    /// said again each second an agent's at work in any of them, and on a slow way a chat's page waited behind it
    /// (BaudeInternal#767).
    pub async fn subscribe_desktop(&self) -> Result<FrameReplies, Error> {
        self.send(&Subscribe {
            op: SubscribeOp::Value,
            req: None,
            trace: None,
            archived: Some(true),
            changes: self.lists_changes.then_some(true),
            parts: (self.lists_changes && self.far).then_some(true),
            shows_chats: Some(true),
        })
        .await?;
        self.stream(&Inbox {
            op: InboxOp::Value,
            req: None,
            trace: None,
        })
        .await
    }

    /// Has the host say something, if it's there: its Inbox, as it's asked for when it's connected to. (Not waited for:
    /// one that's gone takes nothing more.)
    fn ask(&self) {
        let id = self.sequence.fetch_add(1, Ordering::Relaxed);
        if let Ok(line) = encode_with_req(id, &Inbox { op: InboxOp::Value, req: None, trace: None }) {
            let _ = self.outgoing.try_send(line);
        }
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
        sub.news.notify_one();
        assert!(matches!(sub.events.recv().await, Some(DesktopEvent::Disconnected { .. })));
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
    }

    fn host(home: &std::path::Path, ping: Option<Duration>) -> tokio::task::JoinHandle<()> {
        host_that(home, ping, false)
    }

    /// A host at home's socket: takes connections, says hello, and pings every `ping` till dropped. answers: what it's
    /// asked after its first few seconds, not only hello.
    fn host_that(home: &std::path::Path, ping: Option<Duration>, answers: bool) -> tokio::task::JoinHandle<()> {
        use tokio_util::codec::{Framed, LinesCodec};
        let _ = std::fs::remove_file(home.join("host.sock"));
        let listener = tokio::net::UnixListener::bind(home.join("host.sock")).unwrap();
        tokio::spawn(async move {
            let mut open = tokio::task::JoinSet::new();
            loop {
                let (socket, _) = listener.accept().await.unwrap();
                open.spawn(async move {
                    let mut lines = Framed::new(socket, LinesCodec::new());
                    let mut pings = tokio::time::interval(ping.unwrap_or(Duration::from_secs(3600)));
                    loop {
                        let answer = tokio::select! {
                            _ = pings.tick() => r#"{"op":"ping"}"#,
                            line = lines.next() => match line {
                                Some(Ok(line)) if line.contains(r#""op":"relay""#) => r#"{"op":"relayed","req":0}"#,
                                Some(Ok(line)) if line.contains(r#""op":"hello""#) => {
                                    r#"{"op":"hello","server":{"id":"22222222-2222-4222-8222-222222222222"}}"#
                                }
                                Some(Ok(line)) if answers && line.contains(r#""op":"inbox""#) => r#"{"op":"ping"}"#,
                                Some(Ok(_)) => continue,
                                _ => return,
                            },
                        };
                        if lines.send(answer).await.is_err() {
                            return;
                        }
                    }
                });
            }
        })
    }

    fn mesh(home: &std::path::Path) -> Option<Endpoint> {
        Some(Endpoint::Mesh {
            member: "22222222-2222-4222-8222-222222222222".into(),
            socket: Some(home.join("host.sock")),
        })
    }

    /// The next connection made: through the mesh? None: it's lost instead.
    async fn next(sub: &mut DesktopSubscription) -> Option<(bool, Client)> {
        loop {
            match sub.events.recv().await.unwrap() {
                DesktopEvent::Connected { by_mesh, client, .. } => return Some((by_mesh, client)),
                DesktopEvent::Disconnected { .. } => return None,
                DesktopEvent::Update(_) => {}
            }
        }
    }

    /// A host whose own way's down is reached through the mesh once that has it, not said lost meanwhile, and gone back
    /// to by its own way once that's there: after what's been asked by the mesh is answered.
    #[tokio::test]
    async fn a_host_is_reached_by_whichever_way_works() {
        let (own, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _here = host(here.path(), None);
        let mut sub = DesktopSubscription::spawn(Endpoint::Unix(own.path().join("host.sock")), Identity::default());
        assert!(next(&mut sub).await.is_none(), "neither way");
        let began = Instant::now();
        sub.by_mesh.send_replace(mesh(here.path()));
        let (by_mesh, client) = loop {
            if let Some(made) = next(&mut sub).await {
                break made;
            }
        };
        assert!(by_mesh && began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        let asked = client.stream(&Inbox { op: InboxOp::Value, req: None, trace: None }).await.unwrap();
        let _own = host(own.path(), None);
        sub.news.notify_one();
        let early = rt::timeout(Duration::from_secs(2), next(&mut sub)).await;
        assert!(early.is_err(), "moved with a request unanswered, or said lost");
        drop(asked);
        let moved = rt::timeout(Duration::from_secs(2), next(&mut sub)).await.ok().expect("not moved");
        assert!(matches!(moved, Some((false, _))), "said lost, or by the mesh again");
        // (and its own way lost again: by the mesh)
        _own.abort();
        std::fs::remove_file(own.path().join("host.sock")).unwrap();
        let began = Instant::now();
        assert!(rt::timeout(Duration::from_secs(5), next(&mut sub)).await.ok().expect("not said lost").is_none());
        let by_mesh = loop {
            if let Some((by_mesh, _)) = next(&mut sub).await {
                break by_mesh;
            }
        };
        assert!(by_mesh && began.elapsed() < Duration::from_secs(6), "{:?}", began.elapsed());
    }

    /// The way through the mesh lost with its own way back and waiting for what's been asked: its own way's gone to.
    #[tokio::test]
    async fn the_mesh_lost_as_its_own_way_waits_is_a_move() {
        let (own, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let by = host(here.path(), None);
        let mut sub = DesktopSubscription::spawn(Endpoint::Unix(own.path().join("host.sock")), Identity::default());
        sub.by_mesh.send_replace(mesh(here.path()));
        let client = loop {
            if let Some((by_mesh, client)) = next(&mut sub).await {
                assert!(by_mesh);
                break client;
            }
        };
        let _asked = client.stream(&Inbox { op: InboxOp::Value, req: None, trace: None }).await.unwrap();
        let _own = host(own.path(), None);
        sub.news.notify_one();
        assert!(rt::timeout(Duration::from_secs(1), next(&mut sub)).await.is_err(), "it waits");
        by.abort();
        let moved = rt::timeout(Duration::from_secs(1), next(&mut sub)).await.ok().expect("not moved");
        assert!(matches!(moved, Some((false, _))), "said lost, or by the mesh");
    }

    /// Its own way back and gone again while it waits: the mesh's is kept, and its own tried once more.
    #[tokio::test]
    async fn its_own_way_gone_as_it_waits_leaves_the_mesh() {
        let (own, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _here = host(here.path(), None);
        let mut sub = DesktopSubscription::spawn(Endpoint::Unix(own.path().join("host.sock")), Identity::default());
        sub.by_mesh.send_replace(mesh(here.path()));
        let client = loop {
            if let Some((_, client)) = next(&mut sub).await {
                break client;
            }
        };
        let asked = client.stream(&Inbox { op: InboxOp::Value, req: None, trace: None }).await.unwrap();
        let brief = host(own.path(), None);
        sub.news.notify_one();
        assert!(rt::timeout(Duration::from_secs(1), next(&mut sub)).await.is_err());
        brief.abort();
        assert!(rt::timeout(Duration::from_secs(1), next(&mut sub)).await.is_err(), "the mesh's was let go of");
        drop(asked);
        let _own = host(own.path(), None);
        let moved = rt::timeout(Duration::from_secs(6), next(&mut sub)).await.ok().expect("not moved");
        assert!(matches!(moved, Some((false, _))));
    }

    /// Its own way slow to fail: the mesh isn't kept waiting for it.
    #[tokio::test]
    async fn a_way_that_hangs_doesnt_hold_up_the_mesh() {
        let (own, here) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        let _hangs = tokio::net::UnixListener::bind(own.path().join("host.sock")).unwrap();
        let _here = host(here.path(), None);
        let began = Instant::now();
        let mut sub = DesktopSubscription::spawn(Endpoint::Unix(own.path().join("host.sock")), Identity::default());
        sub.by_mesh.send_replace(mesh(here.path()));
        assert!(matches!(next(&mut sub).await, Some((true, _))));
        assert!(began.elapsed() < Duration::from_secs(4), "{:?}", began.elapsed());
    }

    /// News of a host that's connected: let go of soon if it's silent, kept if it pings or answers what it's asked.
    #[tokio::test]
    async fn a_connection_in_doubt_is_kept_only_if_its_heard_from() {
        let [silent, there, late] = [(); 3].map(|()| tempfile::tempdir().unwrap());
        let _silent = host(silent.path(), None);
        let _there = host(there.path(), Some(Duration::from_secs(5)));
        // (too busy to ping, and it answers)
        let _late = host_that(late.path(), None, true);
        let sub = |home: &tempfile::TempDir| {
            DesktopSubscription::spawn(Endpoint::Unix(home.path().join("host.sock")), Identity::default())
        };
        let (mut silent, mut there, mut late) = (sub(&silent), sub(&there), sub(&late));
        assert!(next(&mut silent).await.is_some() && next(&mut there).await.is_some() && next(&mut late).await.is_some());
        rt::sleep(Duration::from_secs(5)).await;
        let began = Instant::now();
        silent.news.notify_one();
        there.news.notify_one();
        late.news.notify_one();
        assert!(next(&mut silent).await.is_none());
        println!("a silent connection in doubt let go of in {:?}", began.elapsed());
        assert!(began.elapsed() < ANSWERS + Duration::from_secs(1), "{:?}", began.elapsed());
        assert!(rt::timeout(Duration::from_secs(3), next(&mut there)).await.is_err(), "one that's there was let go of");
        assert!(rt::timeout(Duration::from_millis(100), next(&mut late)).await.is_err(), "one that answers was let go of");
    }
}
