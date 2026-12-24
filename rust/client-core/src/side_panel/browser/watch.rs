//! A Bot's Emission watched and driven through its host process (browserpane.Stream, Asks): the watch on a
//! connection of its own (a host takes one emission_watch a connection, and lets go of it as the connection
//! closes), its frames (JPEG) and state as they come; what's done on the page sent to it one call after another, in
//! the order it's done, each answered before the next goes.

use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use base64::{Engine, engine::general_purpose::STANDARD};
use baude_wire::{
    Integer,
    types::{
        BotRef, Emission, EmissionFrame, EmissionOp, EmissionReply, EmissionWatch,
        EmissionWatchEnd, EmissionWatchOp, EmissionWatchSay, EmissionWatchSayOp, WatchSay,
        WatchState,
    },
};
use serde::Deserialize;
// BrowserCall schema-open `call` and `result` JSON maps.
use serde_json::Value;
use tokio::{
    runtime::Handle,
    sync::{mpsc, oneshot},
    time::{Duration, timeout},
};

use super::input::PaneCall;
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
    /// As the wire types identify a browser: `(Some(BotRef), None)` or `(None, Some(true))`.
    pub fn wire_target(&self) -> (Option<BotRef>, Option<bool>) {
        if self.default {
            (None, Some(true))
        } else {
            (
                Some(BotRef {
                    id: self.id.clone(),
                    name: Some(Some(self.name.clone())),
                }),
                None,
            )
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
    Capture(String),
    /// Not watched, as lazy asked: it'd be a blank page (#484).
    Idle,
    /// It stopped; why, where it said.
    Stopped(Option<String>),
}

/// What a watch says, as it comes.
#[derive(Clone, Debug)]
pub enum Said {
    Frame(Frame),
    State(Box<WatchState>),
    Ended(Ended),
}

/// A watch of a Bot's Emission, running till dropped. What it says goes to the channel given; ack and resize go back.
pub struct Watch {
    says: mpsc::UnboundedSender<WatchSay>,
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
        let _ = self.says.send(WatchSay {
            ack: Some(Integer::from(seq)),
            max_w: None,
            max_h: None,
        });
    }

    /// Frames asked for at size from now.
    pub fn resize(&mut self, size: (u32, u32)) {
        self.size = size;
        let _ = self.says.send(WatchSay {
            ack: None,
            max_w: Some(Integer::from(size.0 as i64)),
            max_h: Some(Integer::from(size.1 as i64)),
        });
    }
}

async fn run<T: Clone + Send + Sync>(
    endpoint: Endpoint,
    whose: Whose,
    size: (u32, u32),
    mut lazy: bool,
    tag: &T,
    out: &mpsc::UnboundedSender<(T, Said)>,
    mut says: mpsc::UnboundedReceiver<WatchSay>,
) -> Ended {
    let mut connection = match Connection::connect(&endpoint, &Identity::default()).await {
        Ok(connection) => connection,
        Err(error) => return Ended::Stopped(Some(error.to_string())),
    };
    let client = connection.client.clone();
    let ask = |lazy: bool| {
        let (bot, default) = whose.wire_target();
        EmissionWatch {
            op: EmissionWatchOp::Value,
            req: None,
            trace: None,
            bot,
            default,
            max_w: Some(Integer::from(size.0 as i64)),
            max_h: Some(Integer::from(size.1 as i64)),
            lazy: (lazy && !whose.default).then_some(true),
        }
    };
    let mut replies = match client.stream(&ask(lazy)).await {
        Ok(replies) => replies,
        Err(error) => return Ended::Stopped(Some(error.to_string())),
    };
    loop {
        tokio::select! {
            said = says.recv() => {
                let Some(line) = said else { return Ended::Stopped(None) };
                let _ = client.send(&EmissionWatchSay {
                    op: EmissionWatchSayOp::Value,
                    req: None,
                    trace: None,
                    line: Some(line),
                }).await;
            }
            // (nothing unasked comes on this connection; what does is let be)
            _ = connection.updates.recv() => {}
            reply = replies.recv() => {
                let msg = match reply {
                    Ok(msg) => msg,
                    Err(error) => return Ended::Stopped(Some(error.to_string())),
                };
                match msg.op.as_str() {
                    "error" => {
                        let why = msg.decode_error().map(|e| e.error);
                        if lazy && why.as_deref().is_some_and(|w| w.contains("lazy")) {
                            // (a host from before lazy: watched as it was)
                            lazy = false;
                            replies = match client.stream(&ask(false)).await {
                                Ok(replies) => replies,
                                Err(error) => return Ended::Stopped(Some(error.to_string())),
                            };
                            continue;
                        }
                        return Ended::Stopped(Some(
                            why.unwrap_or_else(|| say("bot_browser.host_said_no", &[])),
                        ));
                    }
                    "emission_watch_end" => {
                        let end = msg.decode::<EmissionWatchEnd>().ok();
                        return if end.and_then(|e| e.idle) == Some(true) {
                            Ended::Idle
                        } else {
                            Ended::Stopped(None)
                        };
                    }
                    "emission_frame" => {
                        let Ok(ef) = msg.decode::<EmissionFrame>() else { continue };
                        if let Some(why) = ef.error {
                            return Ended::Capture(why);
                        }
                        if let Some(state) = ef.state {
                            let _ = out.send((tag.clone(), Said::State(Box::new(state))));
                            continue;
                        }
                        let (Some(seq), Some(jpeg)) = (ef.frame.as_ref().and_then(|n| n.as_i64()), ef.jpeg) else {
                            continue;
                        };
                        let Ok(jpeg) = STANDARD.decode(&jpeg) else { continue };
                        let view = ef.view.flatten().and_then(|v| {
                            Some((
                                v.first()?.as_i64()?.max(0) as u32,
                                v.get(1)?.as_i64()?.max(0) as u32,
                            ))
                        });
                        let frame = Frame {
                            seq,
                            w: ef.w.as_ref().and_then(|n| n.as_i64()).unwrap_or(0).max(0) as u32,
                            h: ef.h.as_ref().and_then(|n| n.as_i64()).unwrap_or(0).max(0) as u32,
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

/// Typed fields the Browser pane reads from an `EmissionReply.result`.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct CallResult {
    pub exit_nodes: Option<Vec<(String,String)>>,
    pub exit_node: Option<String>,
    pub error: Option<String>,
    pub text: Option<String>,
    pub handled: Option<bool>,
    /// A save_pdf's PDF, base64 (data: true).
    pub data: Option<String>,
}

type Asked = (Client, Whose, PaneCall, oneshot::Sender<Result<CallResult, String>>);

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
                let got = call_emission(&client, &whose, &call).await;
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
        call: PaneCall,
    ) -> oneshot::Receiver<Result<CallResult, String>> {
        let (tx, rx) = oneshot::channel();
        self.pending.fetch_add(1, Ordering::Relaxed);
        if self.queue.send((client, whose, call, tx)).is_err() {
            self.pending.fetch_sub(1, Ordering::Relaxed);
        }
        rx
    }
}

/// One call to whose Emission (the emission op): what it answered, or why not (its error, or Emission's).
pub async fn call_emission(
    client: &Client,
    whose: &Whose,
    call: &PaneCall,
) -> Result<CallResult, String> {
    // Wire schema `Emission.call` is an open JSON object (`BTreeMap<String, Value>`).
    let mut call_map: BTreeMap<String, Value> = match serde_json::to_value(call) {
        Ok(Value::Object(map)) => map.into_iter().collect(),
        _ => BTreeMap::new(),
    };
    call_map.insert("from_pane".into(), Value::Bool(true));
    let (bot, default) = whose.wire_target();
    let msg = Emission {
        op: EmissionOp::Value,
        req: None,
        trace: None,
        bot,
        default,
        call: Some(call_map),
    };
    let got = timeout(
        Duration::from_secs(120),
        client.call_or_error::<Emission, EmissionReply>(&msg),
    )
    .await
    .map_err(|_| "the server didn't answer".to_owned())?
    .map_err(|e| e.to_string())?;
    match got {
        Ok(reply) => {
            // Wire schema `EmissionReply.result` is an open JSON object (`BTreeMap<String, Value>`).
            let raw = Value::Object(
                reply
                    .result
                    .unwrap_or_default()
                    .into_iter()
                    .collect(),
            );
            let parsed: CallResult = serde_json::from_value(raw).unwrap_or_default();
            if let Some(why) = parsed.error {
                return Err(why);
            }
            Ok(parsed)
        }
        Err(err) => Err(if err.error.is_empty() {
            say("agent_proxy.no_answer", &[])
        } else {
            err.error
        }),
    }
}

/// A task on the runtime, stopped when this is dropped (the watch's and the ask queue's).
struct AbortOnDrop(tokio::task::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}
