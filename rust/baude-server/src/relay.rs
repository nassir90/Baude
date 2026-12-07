//! Hosts dialled in, and connections spliced through to them.
//!
//! A host keeps one control WebSocket open to the server. When an app asks for a connection to it, the server
//! makes a stream id and tells the host over that control socket (`{"op":"open","stream":…}`); the host opens a
//! connection to its own host process and a second WebSocket to the server for that stream, and the server
//! splices the two together. Each text message is one line of Baude's newline-delimited JSON protocol, which the
//! server passes on as it is, without reading it.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::extract::ws::{CloseFrame, Message, Utf8Bytes, WebSocket};
use baude_wire::{
    constants,
    types::{ServerHost, ServerHosts},
};
use futures_util::{SinkExt, StreamExt};
use serde_json::json;
use tokio::sync::{mpsc, oneshot, watch};

use crate::{
    copy, secret,
    store::{Host, Store, now},
};

/// The close code for a connection the server won't or can't make (WebSocket's 4000–4999 are free to use).
pub const REFUSED: u16 = 4000;

struct Dialled {
    control: mpsc::Sender<String>,
    since: f64,
    /// Tells this control socket from the one that replaced it.
    serial: u64,
}

struct Waiting {
    host: String,
    socket: oneshot::Sender<WebSocket>,
}

#[derive(Default)]
struct Inner {
    dialled: HashMap<String, Dialled>,
    /// Set when a host is unpaired: every connection spliced to it ends, whichever control socket it came through.
    cuts: HashMap<String, watch::Sender<bool>>,
    waiting: HashMap<String, Waiting>,
    serial: u64,
}

pub struct Relay {
    pub store: Arc<Store>,
    inner: Mutex<Inner>,
    /// Bumped whenever a host dials in, drops out, is paired or is removed.
    changes: watch::Sender<u64>,
}

impl Relay {
    pub fn new(store: Arc<Store>) -> Self {
        Self {
            store,
            inner: Mutex::default(),
            changes: watch::channel(0).0,
        }
    }

    pub fn changed(&self) {
        self.changes.send_modify(|n| *n += 1);
    }

    pub fn changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    /// The account's hosts, as its apps are told them.
    pub fn listing(&self, account: &str) -> ServerHosts {
        let inner = self.inner.lock().unwrap();
        let hosts = self
            .store
            .hosts(account)
            .into_iter()
            .map(|host| {
                let dialled = inner.dialled.get(&host.id);
                ServerHost {
                    online: dialled.is_some(),
                    seen: dialled
                        .map(|dialled| dialled.since)
                        .or(host.seen)
                        .and_then(serde_json::Number::from_f64),
                    id: host.id,
                    name: host.name,
                }
            })
            .collect();
        ServerHosts {
            op: Default::default(),
            hosts,
        }
    }

    /// A host's control socket, until it closes or the host dials in again.
    pub async fn control(self: Arc<Self>, host: Host, socket: WebSocket) {
        let (control, mut opens) = mpsc::channel(64);
        let serial = {
            let mut inner = self.inner.lock().unwrap();
            inner.serial += 1;
            let serial = inner.serial;
            inner.dialled.insert(
                host.id.clone(),
                Dialled {
                    control,
                    since: now(),
                    serial,
                },
            );
            serial
        };
        self.changed();
        let (mut tx, mut rx) = socket.split();
        let mut ping = tokio::time::interval(Duration::from_secs(constants::PING_S as u64));
        let silent = Duration::from_secs(constants::SILENT_S as u64);
        let mut heard = tokio::time::Instant::now();
        let reason = loop {
            tokio::select! {
                _ = ping.tick() => {
                    if heard.elapsed() > silent {
                        break None;
                    }
                    if tx.send(Message::Ping(Default::default())).await.is_err() {
                        break None;
                    }
                }
                open = opens.recv() => match open {
                    Some(line) => if tx.send(Message::Text(line.into())).await.is_err() { break None; },
                    // Replaced by a newer control socket from the same host.
                    None => break Some(copy::say("server.replaced")),
                },
                message = rx.next() => match message {
                    Some(Ok(_)) => heard = tokio::time::Instant::now(),
                    _ => break None,
                },
            }
        };
        if let Some(reason) = reason {
            let _ = tx.send(close(&reason)).await;
        }
        let mut inner = self.inner.lock().unwrap();
        if inner
            .dialled
            .get(&host.id)
            .is_some_and(|d| d.serial == serial)
        {
            inner.dialled.remove(&host.id);
            drop(inner);
            self.store.seen(&host.id);
            self.changed();
        }
    }

    /// An app's connection to one of its account's hosts, spliced to a fresh stream from the host, for as long
    /// as its sign-in (token) lasts.
    pub async fn connect(
        self: Arc<Self>,
        account: String,
        token: String,
        host: String,
        mut socket: WebSocket,
    ) {
        let Some(host) = self.store.host(&account, &host) else {
            let _ = socket.send(close(&copy::say("server.host_unknown"))).await;
            return;
        };
        let stream = secret::token();
        let (tx, rx) = oneshot::channel();
        let dialled = {
            let mut inner = self.inner.lock().unwrap();
            let cut = inner
                .cuts
                .entry(host.id.clone())
                .or_insert_with(|| watch::channel(false).0)
                .subscribe();
            let control = inner
                .dialled
                .get(&host.id)
                .map(|d| (d.control.clone(), cut));
            if control.is_some() {
                inner.waiting.insert(
                    stream.clone(),
                    Waiting {
                        host: host.id.clone(),
                        socket: tx,
                    },
                );
            }
            control
        };
        let Some((control, cut)) = dialled else {
            let _ = socket.send(close(&copy::say("server.host_offline"))).await;
            return;
        };
        let open = json!({"op": "open", "stream": stream}).to_string();
        let opened = control.send(open).await.is_ok();
        let wait = Duration::from_secs(constants::OPEN_S as u64);
        let other = match opened {
            true => tokio::time::timeout(wait, rx)
                .await
                .ok()
                .and_then(Result::ok),
            false => None,
        };
        self.inner.lock().unwrap().waiting.remove(&stream);
        match other {
            Some(other) => {
                let store = Arc::clone(&self.store);
                splice(socket, other, cut, move || {
                    store.signed_in(&token).is_some()
                })
                .await
            }
            None => {
                let _ = socket.send(close(&copy::say("server.host_slow"))).await;
            }
        }
    }

    /// The host's side of a stream it was asked to open.
    pub fn arrived(&self, host: &Host, stream: &str, socket: WebSocket) {
        let mut inner = self.inner.lock().unwrap();
        if inner.waiting.get(stream).is_some_and(|w| w.host == host.id)
            && let Some(waiting) = inner.waiting.remove(stream)
        {
            let _ = waiting.socket.send(socket);
        }
    }

    /// The host gone from the relay at once, its control socket closed.
    pub fn drop_host(&self, id: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.dialled.remove(id);
        if let Some(cut) = inner.cuts.remove(id) {
            cut.send_replace(true);
        }
        drop(inner);
        self.changed();
    }
}

/// A close frame saying why, cut to the 123 bytes a close reason may have.
pub fn close(reason: &str) -> Message {
    let mut end = reason.len().min(123);
    while !reason.is_char_boundary(end) {
        end -= 1;
    }
    Message::Close(Some(CloseFrame {
        code: REFUSED,
        reason: Utf8Bytes::from(&reason[..end]),
    }))
}

/// Text passed both ways until either end closes, the host is unpaired (cut), or the sign-in it was opened under
/// ends (signed_in, asked every PING_S: signed out, expired, its password changed, its account removed); the close,
/// with its reason, is passed on too.
async fn splice(
    a: WebSocket,
    b: WebSocket,
    mut cut: watch::Receiver<bool>,
    signed_in: impl Fn() -> bool,
) {
    let mut check = tokio::time::interval(Duration::from_secs(constants::PING_S as u64));
    let (mut a_tx, mut a_rx) = a.split();
    let (mut b_tx, mut b_rx) = b.split();
    let forward = |message: Message| match message {
        Message::Text(_) | Message::Binary(_) | Message::Close(_) => Some(message),
        Message::Ping(_) | Message::Pong(_) => None,
    };
    loop {
        tokio::select! {
            _ = check.tick() => {
                if !signed_in() {
                    let _ = a_tx.send(close(&copy::say("server.signed_out"))).await;
                    let _ = b_tx.send(Message::Close(None)).await;
                    break;
                }
            }
            Ok(()) = cut.changed() => {
                if !*cut.borrow_and_update() {
                    continue;
                }
                let reason = copy::say("server.host_unknown");
                let _ = a_tx.send(close(&reason)).await;
                let _ = b_tx.send(Message::Close(None)).await;
                break;
            }
            message = a_rx.next() => match message.and_then(Result::ok) {
                Some(message) => {
                    let closing = matches!(message, Message::Close(_));
                    if let Some(message) = forward(message)
                        && (b_tx.send(message).await.is_err() || closing)
                    {
                        break;
                    }
                }
                None => {
                    let _ = b_tx.send(Message::Close(None)).await;
                    break;
                }
            },
            message = b_rx.next() => match message.and_then(Result::ok) {
                Some(message) => {
                    let closing = matches!(message, Message::Close(_));
                    if let Some(message) = forward(message)
                        && (a_tx.send(message).await.is_err() || closing)
                    {
                        break;
                    }
                }
                None => {
                    let _ = a_tx.send(Message::Close(None)).await;
                    break;
                }
            },
        }
    }
}
