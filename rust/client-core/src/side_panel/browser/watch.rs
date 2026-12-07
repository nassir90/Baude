//! A Bot's Emission watched and driven through its host process (browserpane.Stream, Asks): the watch on a
//! connection of its own (a host takes one emission_watch a connection, and lets go of it as the connection
//! closes), its frames (JPEG) and state as they come; what's done on the page sent to it one call after another, in
//! the order it's done, each answered before the next goes.

use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot},
    time::{Duration, timeout},
};

use crate::{
    connection::{Client, Connection, Endpoint, Identity},
    copy::say,
};

/// Whose browser: a Bot's ({id, name}), or (default) Emission's own window there on its Default profile.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Whose {
    pub id: String,
    pub name: String,
    pub default: bool,
}

impl Whose {
    /// As a host's asked about it: {"bot": {id, name}} or {"default": true}.
    pub fn fields(&self) -> Value {
        if self.default {
            json!({"default": true})
        } else {
            json!({"bot": {"id": self.id, "name": self.name}})
        }
    }
}

/// A frame of the page in front.
#[derive(Clone, Debug)]
pub struct Frame {
    pub seq: i64,
    pub w: u32,
    pub h: u32,
    /// The JPEG.
    pub jpeg: Arc<Vec<u8>>,
    /// The page's size, CSS pixels.
    pub view: Option<(u32, u32)>,
}

/// How a watch ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ended {
    /// Not watched, as lazy asked: it'd be a blank page (#484).
    Idle,
    /// It stopped; why, where it said.
    Stopped(Option<String>),
}

/// What a watch says, as it comes.
#[derive(Clone, Debug)]
pub enum Said {
    Frame(Frame),
    State(Value),
    Ended(Ended),
}

/// A watch of a Bot's Emission, running till dropped. What it says goes to the channel given; ack and resize go back.
pub struct Watch {
    says: mpsc::UnboundedSender<Value>,
    pub size: (u32, u32),
    _task: AbortOnDrop,
}

impl Watch {
    /// A watch of whose on the host at endpoint, frames asked for at size; lazy: not started if it'd be a blank page.
    /// tag is sent back with each Said so a stale watch's words can be told apart.
    pub fn start<T: Clone + Send + Sync + 'static>(
        runtime: &Handle,
        endpoint: Endpoint,
        whose: Whose,
        size: (u32, u32),
        lazy: bool,
        tag: T,
        out: mpsc::UnboundedSender<(T, Said)>,
    ) -> Self {
        let (says, said_rx) = mpsc::unbounded_channel();
        let task = runtime.spawn(async move {
            let why = run(endpoint, whose, size, lazy, &tag, &out, said_rx).await;
            let _ = out.send((tag, Said::Ended(why)));
        });
        Self {
            says,
            size,
            _task: AbortOnDrop(task),
        }
    }

    /// The frame seq is on screen: the next may come.
    pub fn ack(&self, seq: i64) {
        let _ = self.says.send(json!({"ack": seq}));
    }

    /// Frames asked for at size from now.
    pub fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        let _ = self.says.send(json!({"max_w": size.0, "max_h": size.1}));
    }
}

async fn run<T: Clone + Send + Sync>(
    endpoint: Endpoint,
    whose: Whose,
    size: (u32, u32),
    mut lazy: bool,
    tag: &T,
    out: &mpsc::UnboundedSender<(T, Said)>,
    mut says: mpsc::UnboundedReceiver<Value>,
) -> Ended {
    let mut connection = match Connection::connect(&endpoint, &Identity::default()).await {
        Ok(connection) => connection,
        Err(error) => return Ended::Stopped(Some(error.to_string())),
    };
    let client = connection.client.clone();
    let ask = |lazy: bool| {
        let mut msg = json!({"op": "emission_watch", "max_w": size.0, "max_h": size.1});
        if let Value::Object(fields) = whose.fields() {
            msg.as_object_mut().unwrap().extend(fields);
        }
        if lazy && !whose.default {
            msg["lazy"] = json!(true);
        }
        msg
    };
    let mut replies = match client.request(ask(lazy)).await {
        Ok(replies) => replies,
        Err(error) => return Ended::Stopped(Some(error.to_string())),
    };
    loop {
        tokio::select! {
            said = says.recv() => {
                let Some(line) = said else { return Ended::Stopped(None) };
                let _ = client.notify(json!({"op": "emission_watch_say", "line": line})).await;
            }
            // (nothing unasked comes on this connection; what does is let be)
            _ = connection.updates.recv() => {}
            reply = replies.recv() => {
                let msg = match reply {
                    Ok(msg) => msg,
                    Err(error) => return Ended::Stopped(Some(error.to_string())),
                };
                match msg["op"].as_str() {
                    Some("error") => {
                        let why = msg["error"].as_str().map(str::to_owned);
                        if lazy && why.as_deref().is_some_and(|w| w.contains("lazy")) {
                            // (a host from before lazy: watched as it was)
                            lazy = false;
                            replies = match client.request(ask(false)).await {
                                Ok(replies) => replies,
                                Err(error) => return Ended::Stopped(Some(error.to_string())),
                            };
                            continue;
                        }
                        return Ended::Stopped(Some(
                            why.unwrap_or_else(|| say("bot_browser.host_said_no", &[])),
                        ));
                    }
                    Some("emission_watch_end") => {
                        return if msg["idle"].as_bool() == Some(true) {
                            Ended::Idle
                        } else {
                            Ended::Stopped(None)
                        };
                    }
                    Some("emission_frame") => {
                        if let Some(why) = msg["error"].as_str() {
                            return Ended::Stopped(Some(why.to_owned()));
                        }
                        if let Some(state) = msg.get("state").filter(|s| !s.is_null()) {
                            let _ = out.send((tag.clone(), Said::State(state.clone())));
                            continue;
                        }
                        let (Some(seq), Some(jpeg)) = (msg["frame"].as_i64(), msg["jpeg"].as_str()) else {
                            continue;
                        };
                        let Ok(jpeg) = STANDARD.decode(jpeg) else { continue };
                        let view = msg["view"].as_array().and_then(|v| {
                            Some((v.first()?.as_u64()? as u32, v.get(1)?.as_u64()? as u32))
                        });
                        let frame = Frame {
                            seq,
                            w: msg["w"].as_u64().unwrap_or(0) as u32,
                            h: msg["h"].as_u64().unwrap_or(0) as u32,
                            jpeg: Arc::new(jpeg),
                            view,
                        };
                        let _ = out.send((tag.clone(), Said::Frame(frame)));
                    }
                    _ => {}
                }
            }
        }
    }
}

/// The errors a request gives when its host wasn't reached, or went before it answered (client.UNREACHED).
pub fn unreached(why: &str) -> bool {
    matches!(
        why,
        "the server isn't there"
            | "the server didn't answer"
            | "the server's gone"
            | "the host did not answer in time"
            | "the host connection closed"
    ) || why.starts_with("can't reach")
}

type Asked = (Client, Whose, Value, oneshot::Sender<Result<Value, String>>);

/// What's done in the page, sent to the Bot's Emission one after another, in the order it's done (each answered
/// before the next goes).
#[derive(Clone)]
pub struct Asks {
    queue: mpsc::UnboundedSender<Asked>,
    pending: Arc<AtomicUsize>,
    _task: Arc<AbortOnDrop>,
}

impl Asks {
    pub fn new(runtime: &Handle) -> Self {
        let (queue, mut rx) = mpsc::unbounded_channel::<Asked>();
        let pending = Arc::new(AtomicUsize::new(0));
        let count = Arc::clone(&pending);
        let task = runtime.spawn(async move {
            while let Some((client, whose, call, answered)) = rx.recv().await {
                let got = call_emission(&client, &whose, call).await;
                count.fetch_sub(1, Ordering::Relaxed);
                let _ = answered.send(got);
            }
        });
        Self {
            queue,
            pending,
            _task: Arc::new(AbortOnDrop(task)),
        }
    }

    /// Asked and not answered yet.
    pub fn pending(&self) -> usize {
        self.pending.load(Ordering::Relaxed)
    }

    /// call to whose browser through client, after what was asked before it: its result, or why not.
    pub fn put(
        &self,
        client: Client,
        whose: Whose,
        call: Value,
    ) -> oneshot::Receiver<Result<Value, String>> {
        let (tx, rx) = oneshot::channel();
        self.pending.fetch_add(1, Ordering::Relaxed);
        if self.queue.send((client, whose, call, tx)).is_err() {
            self.pending.fetch_sub(1, Ordering::Relaxed);
        }
        rx
    }
}

/// One call to whose Emission (the emission op): what it answered, or why not (its error, or Emission's).
pub async fn call_emission(client: &Client, whose: &Whose, call: Value) -> Result<Value, String> {
    let mut msg = json!({"op": "emission", "call": call});
    if let Value::Object(fields) = whose.fields() {
        msg.as_object_mut().unwrap().extend(fields);
    }
    let got = timeout(Duration::from_secs(120), async {
        let mut replies = client.request(msg).await.map_err(|e| e.to_string())?;
        replies.recv().await.map_err(|e| e.to_string())
    })
    .await
    .map_err(|_| "the server didn't answer".to_owned())??;
    if got["op"] == "emission" {
        let result = got["result"].clone();
        if let Some(why) = result["error"].as_str() {
            return Err(why.to_owned());
        }
        Ok(result)
    } else {
        Err(got["error"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| say("agent_proxy.no_answer", &[])))
    }
}

/// A task on the runtime, stopped when this is dropped (the watch's and the ask queue's).
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
