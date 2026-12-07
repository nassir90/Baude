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
    types::{Info, Where},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::{Value, json};
use tokio::sync::{mpsc, watch};

#[cfg(not(target_arch = "wasm32"))]
pub use crate::reach::{runtime_dir, socket_path};
use crate::{
    reach::{self, Channel, Diagnostics},
    rt::{self, Instant, Interval, Task},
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

type Pending = Arc<Mutex<HashMap<i64, mpsc::Sender<Value>>>>;

/// Maintains the connection until dropped. Dropping it closes only this connection.
pub struct Connection {
    pub server: Info,
    pub client: Client,
    /// An ordered copy of unsolicited frames and replies that update desktop state.
    pub updates: mpsc::Receiver<Value>,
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
            let mut relay = json!({"op": "relay", "to": member, "req": 0});
            if let Some(chat) = &identity.as_chat {
                relay["as"] = json!(chat);
            }
            if identity.as_meta {
                relay["as_meta"] = json!(true);
            }
            if let Some(agent) = identity
                .as_agent
                .as_ref()
                .filter(|_| identity.as_chat.is_none() && !identity.as_meta)
            {
                relay["as_agent"] = json!(agent);
            }
            exchange(
                &mut channel,
                relay,
                "relayed",
                Duration::from_secs(constants::OPEN_S as u64 + 5),
            )
            .await?;
        }
        let mut hello =
            json!({"op": "hello", "client": identity.client, "version": constants::VERSION});
        if let Some(commit) = &identity.commit {
            hello["commit"] = json!(commit);
        }
        if matches!(endpoint, Endpoint::Local | Endpoint::Unix(_)) {
            hello["here"] = json!(true);
            if let Some(chat) = &identity.as_chat {
                hello["as"] = json!(chat);
            }
        }
        let handshake = exchange(&mut channel, hello, "hello", HELLO_TIMEOUT).await;
        let reply = match handshake {
            Ok(reply) => reply,
            Err(error) => return Err(with_diagnostics(error, &diagnostics)),
        };
        let reply: baude_wire::types::HelloReply = serde_json::from_value(reply)?;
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
    Update(Value),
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
                                while let Some(packet) = connection.updates.recv().await {
                                    if events_tx.send(DesktopEvent::Update(packet)).await.is_err() {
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

async fn exchange(
    channel: &mut Channel,
    message: Value,
    expected: &str,
    wait: Duration,
) -> Result<Value, Error> {
    rt::timeout(wait, async {
        channel.send(message.to_string()).await?;
        loop {
            let reply = read(channel).await?;
            match reply["op"].as_str() {
                Some("ping") => continue,
                Some(op) if op == expected => return Ok(reply),
                _ => return Err(refusal(&reply)),
            }
        }
    })
    .await
    .map_err(|_| Error::Timeout)?
}

async fn read(channel: &mut Channel) -> Result<Value, Error> {
    loop {
        let line = channel.next().await.ok_or(Error::Closed)??;
        if line.trim().is_empty() {
            continue;
        }
        return parse(&line);
    }
}

async fn run(
    channel: Channel,
    mut writes: mpsc::Receiver<String>,
    updates: &mpsc::Sender<Value>,
    pending: &Pending,
) -> Error {
    let (writer, reader) = channel.split();
    let mut reader = reader;
    // Keep write and read futures separate so a blocked socket write cannot stall reads.
    let read_frames = async {
        loop {
            let packet = rt::timeout(Duration::from_secs(constants::SILENT_S as u64), async {
                loop {
                    let line = reader.next().await.ok_or(Error::Closed)??;
                    if !line.trim().is_empty() {
                        return parse(&line);
                    }
                }
            })
            .await
            .unwrap_or(Err(Error::Timeout));
            let packet = match packet {
                Ok(packet) => packet,
                Err(error) => return error,
            };
            let op = packet["op"].as_str().unwrap();
            if op == "ping" {
                continue;
            }
            let request = packet["req"].as_i64();
            let reply = request.and_then(|id| pending.lock().unwrap().get(&id).cloned());
            // These replies and the events surrounding them must reach the reducer in wire order.
            if request.is_none()
                || matches!(
                    op,
                    "sessions"
                        | "inbox_reply"
                        | "tasks"
                        | "transcript"
                        | "attached"
                        | "task_run"
                        | "draft_changed"
                        | "inbox_changed"
                        | "queue_changed"
                        | "turn_ended"
                        | "stopping"
                        | "apps_update"
                )
            {
                if updates.try_send(packet.clone()).is_err() {
                    return Error::Protocol(
                        "desktop updates could not keep up with the host".into(),
                    );
                }
            }
            if let Some(reply) = reply {
                if let Err(mpsc::error::TrySendError::Full(_)) = reply.try_send(packet) {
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
        loop {
            let line = tokio::select! {
                _ = ping.tick() => r#"{"op":"ping"}"#.into(),
                next = writes.recv() => match next { Some(line) => line, None => return Error::Closed },
            };
            if let Err(error) = writer.send(line).await {
                return error;
            }
        }
    };
    tokio::select! { error = read_frames => error, error = write_frames => error }
}

fn parse(line: &str) -> Result<Value, Error> {
    let value: Value = serde_json::from_str(line)?;
    if value["op"].as_str().is_none() {
        return Err(Error::Protocol("wire frame needs an operation".into()));
    }
    Ok(value)
}

fn refusal(reply: &Value) -> Error {
    Error::Protocol(
        reply["error"]
            .as_str()
            .unwrap_or("unexpected host reply")
            .into(),
    )
}

#[derive(Clone)]
pub struct Client {
    outgoing: mpsc::Sender<String>,
    pending: Pending,
    sequence: Arc<AtomicI64>,
}

impl Client {
    /// Send an operation that needs no correlated response, such as subscribe.
    pub async fn notify(&self, message: Value) -> Result<(), Error> {
        self.send(message).await
    }

    /// One request, and its first answer within 30 s; a refusal ("error") as the Err it says.
    pub async fn ask_host(&self, message: serde_json::Value) -> Result<serde_json::Value, Error> {
        let mut replies = self.request(message).await?;
        let reply = crate::rt::timeout(std::time::Duration::from_secs(30), replies.recv())
            .await
            .map_err(|_| Error::Timeout)??;
        if reply["op"] == "error" {
            return Err(Error::Protocol(
                reply["error"].as_str().unwrap_or("refused").to_owned(),
            ));
        }
        Ok(reply)
    }

    /// Register for every reply carrying this request's id, including streamed replies.
    pub async fn request(&self, mut message: Value) -> Result<Replies, Error> {
        if !message.is_object() {
            return Err(Error::Protocol("a request must be a JSON object".into()));
        }
        let id = self.sequence.fetch_add(1, Ordering::Relaxed);
        message["req"] = json!(id);
        let (tx, rx) = mpsc::channel(QUEUE_SIZE);
        self.pending.lock().unwrap().insert(id, tx);
        let replies = Replies {
            id,
            pending: Arc::clone(&self.pending),
            rx,
        };
        self.send(message).await?;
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
            let mut replies = self.request(serde_json::to_value(request)?).await?;
            let reply = replies.recv().await?;
            if reply["op"] != R::OP {
                return Err(refusal(&reply));
            }
            Ok(serde_json::from_value(reply)?)
        })
        .await
        .map_err(|_| Error::Timeout)?
    }

    /// Begin the desktop listing and request its Inbox snapshot on the same connection.
    pub async fn subscribe_desktop(&self) -> Result<Replies, Error> {
        self.notify(json!({"op": "subscribe", "archived": true}))
            .await?;
        self.request(json!({"op": "inbox"})).await
    }

    async fn send(&self, message: Value) -> Result<(), Error> {
        if message["op"].as_str().is_none() {
            return Err(Error::Protocol("a request needs an operation".into()));
        }
        self.outgoing
            .send(message.to_string())
            .await
            .map_err(|_| Error::Closed)
    }
}

/// Drop this when the last expected reply arrives or the caller cancels.
pub struct Replies {
    id: i64,
    pending: Pending,
    rx: mpsc::Receiver<Value>,
}

impl Replies {
    /// The request's number, which its answers carry back (another message on the same request sends it too).
    pub fn id(&self) -> i64 {
        self.id
    }

    pub async fn recv(&mut self) -> Result<Value, Error> {
        self.rx.recv().await.ok_or(Error::Closed)
    }
}

impl Drop for Replies {
    fn drop(&mut self) {
        self.pending.lock().unwrap().remove(&self.id);
    }
}
