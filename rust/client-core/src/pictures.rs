//! Pictures fetched from hosts once and kept, for whoever draws them (sessionlist.bot_picture, inboxview.picture): a
//! Bot's picture (op bot_picture), an ask's pictures (op inbox_picture). Each is asked for once while it's coming;
//! [`Pictures::changes`] ticks as one comes, so a frontend draws again. The least lately fetched go past a limit.

use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::{network::Network, state::HostItem};

/// Ask pictures kept at most (inboxview.PICTURES_KEPT is 64; stills are small once decoded by the frontends).
const KEPT: usize = 256;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum PictureKey {
    /// A Bot's picture: its chat, and its picture's stamp as its host lists it (a new picture, a new key).
    Bot { chat: HostItem, stamp: String },
    /// One of an ask's pictures: its version and name.
    Ask {
        ask: HostItem,
        version: usize,
        name: String,
    },
}

enum Slot {
    Fetching,
    Got(Arc<Vec<u8>>),
    /// None to be had (no picture, or it couldn't be got: asked again after a change).
    Missing,
}

#[derive(Clone)]
pub struct Pictures {
    inner: Arc<Mutex<(HashMap<PictureKey, Slot>, VecDeque<PictureKey>)>>,
    tick: Arc<watch::Sender<u64>>,
}

impl Default for Pictures {
    fn default() -> Self {
        Self {
            inner: Arc::default(),
            tick: Arc::new(watch::channel(0).0),
        }
    }
}

impl Pictures {
    /// Ticks each time a picture comes (or turns out to be missing).
    pub fn changes(&self) -> watch::Receiver<u64> {
        self.tick.subscribe()
    }

    /// The picture's bytes if they're here; else asked for (once) on its host, through runtime, and None for now.
    pub fn get(
        &self,
        key: &PictureKey,
        network: &Network,
        runtime: &tokio::runtime::Handle,
    ) -> Option<Arc<Vec<u8>>> {
        {
            let mut inner = self.inner.lock().unwrap();
            match inner.0.get(key) {
                Some(Slot::Got(bytes)) => return Some(Arc::clone(bytes)),
                Some(Slot::Fetching | Slot::Missing) => return None,
                None => {
                    inner.0.insert(key.clone(), Slot::Fetching);
                }
            }
        }
        let (host, request) = match key {
            PictureKey::Bot { chat, .. } => (
                chat.host.clone(),
                json!({"op": "bot_picture", "session": chat.id}),
            ),
            PictureKey::Ask { ask, version, name } => (
                ask.host.clone(),
                json!({"op": "inbox_picture", "ask": ask.id, "version": version, "name": name}),
            ),
        };
        let Some(client) = network.client(&host) else {
            self.inner.lock().unwrap().0.remove(key);
            return None;
        };
        let (key, this) = (key.clone(), self.clone());
        runtime.spawn(async move {
            let reply = async {
                let mut replies = client.request(request).await.ok()?;
                tokio::time::timeout(std::time::Duration::from_secs(60), replies.recv())
                    .await
                    .ok()?
                    .ok()
            }
            .await;
            let bytes = reply.as_ref().and_then(decode);
            this.put(key, bytes);
        });
        None
    }

    fn put(&self, key: PictureKey, bytes: Option<Vec<u8>>) {
        let mut inner = self.inner.lock().unwrap();
        let (map, order) = &mut *inner;
        match bytes {
            Some(bytes) => {
                map.insert(key.clone(), Slot::Got(Arc::new(bytes)));
                order.push_back(key);
                while order.len() > KEPT {
                    if let Some(old) = order.pop_front() {
                        map.remove(&old);
                    }
                }
            }
            None => {
                map.insert(key, Slot::Missing);
            }
        }
        drop(inner);
        self.tick.send_modify(|n| *n += 1);
    }

    /// How many are being fetched now (a screenshot waits for them).
    pub fn fetching(&self) -> usize {
        self.inner
            .lock()
            .unwrap()
            .0
            .values()
            .filter(|slot| matches!(slot, Slot::Fetching))
            .count()
    }

    /// Forget the missing ones (a host back: asked again).
    pub fn retry_missing(&self) {
        self.inner
            .lock()
            .unwrap()
            .0
            .retain(|_, slot| !matches!(slot, Slot::Missing));
    }
}

/// A picture's bytes out of bot_picture's or inbox_picture's reply.
fn decode(reply: &Value) -> Option<Vec<u8>> {
    let data = match reply["op"].as_str()? {
        "bot_picture" => reply["picture"].as_str()?,
        "inbox_picture_data" => reply["data"].as_str()?,
        _ => return None,
    };
    STANDARD.decode(data).ok().filter(|b| !b.is_empty())
}

/// A Bot's picture's key, if its chat's host lists it with one.
pub fn bot_key(chat: &HostItem, listed: &baude_wire::types::Session) -> Option<PictureKey> {
    let stamp = listed.bot.as_ref()?.as_ref()?.picture.as_ref()?.as_ref()?;
    Some(PictureKey::Bot {
        chat: chat.clone(),
        stamp: stamp.to_string(),
    })
}
