//! The Inbox's asks as the host keeps them, each shared with who reads them without the host's lock (as chats.rs has the
//! chats; BaudeInternal#618): published before a change to one is told, and as the lock's let go of, if any was written.

use std::{
    collections::BTreeMap,
    ops::Deref,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use arc_swap::ArcSwap;

use crate::{flag::Flag, inbox::KeptAsk};

pub(crate) type ById = BTreeMap<String, Arc<KeptAsk>>;

/// The asks by id. Read as the map they are; written only through what's here, which notes it.
#[derive(Default)]
pub(crate) struct Asks {
    by_id: ById,
    written: Flag,
    pub published: Arc<Published>,
}

impl Deref for Asks {
    type Target = ById;
    fn deref(&self) -> &ById {
        &self.by_id
    }
}

impl Asks {
    /// An ask to write to (copied first, if a reader has it).
    pub(crate) fn get_mut(&mut self, id: &str) -> Option<&mut KeptAsk> {
        let ask = self.by_id.get_mut(id)?;
        self.written.set();
        Some(Arc::make_mut(ask))
    }

    pub(crate) fn insert(&mut self, id: String, ask: KeptAsk) {
        self.written.set();
        self.by_id.insert(id, Arc::new(ask));
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<KeptAsk> {
        let ask = self.by_id.remove(id)?;
        self.written.set();
        Some(Arc::unwrap_or_clone(ask))
    }

    /// Those who read from now on have the asks as they are.
    pub(crate) fn publish(&self) {
        if self.written.take() {
            self.published.asks.store(Arc::new(self.by_id.clone()));
        }
    }

    /// Published, and held while the connections are told what changed, so that no listing made before it is sent
    /// after it (an app has what it's sent last).
    #[must_use]
    pub(crate) fn telling(&self) -> MutexGuard<'_, ()> {
        let telling = self.published.telling();
        self.publish();
        telling
    }
}

/// The asks as they were last published, for who has no lock on the host.
#[derive(Default)]
pub(crate) struct Published {
    asks: ArcSwap<ById>,
    /// How many of a chat's turns are over, counted as they end: a tool of the chat's that waits only does for its own.
    turns: Mutex<BTreeMap<String, u64>>,
    telling: Mutex<()>,
}

impl Published {
    pub(crate) fn load(&self) -> Arc<ById> {
        self.asks.load_full()
    }

    pub(crate) fn turns(&self, sid: &str) -> u64 {
        self.turns.lock().unwrap_or_else(PoisonError::into_inner).get(sid).copied().unwrap_or(0)
    }

    pub(crate) fn turn_over(&self, sid: &str) {
        *self.turns.lock().unwrap_or_else(PoisonError::into_inner).entry(sid.to_owned()).or_default() += 1;
    }

    /// Is an ask waiting still, as its asker sees it?
    pub(crate) fn waiting(&self, id: &str) -> bool {
        self.asks.load().get(id).is_some_and(|ask| ask.waiting())
    }

    /// What's made of the asks, sent in its place among what's told of them: made again if they changed meanwhile.
    pub(crate) fn send<T>(&self, make: impl Fn(&ById) -> T, send: impl FnOnce(T)) {
        for _ in 0..3 {
            let asks = self.load();
            let made = make(&asks);
            let _telling = self.telling();
            if Arc::ptr_eq(&asks, &self.load()) {
                return send(made);
            }
        }
        // (they change faster than it's made: this once they wait for it)
        let _telling = self.telling();
        send(make(&self.load()));
    }

    fn telling(&self) -> MutexGuard<'_, ()> {
        self.telling.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kept(id: &str) -> KeptAsk {
        let mut ask = KeptAsk::default();
        ask.id = id.to_owned();
        ask
    }

    #[test]
    fn whats_written_is_there_once_published_and_the_rest_is_shared() {
                let mut asks = Asks::default();
        let published = asks.published.clone();
        for id in ["a", "b"] {
            asks.insert(id.into(), kept(id));
        }
        assert!(published.load().is_empty(), "not till it's published");
        asks.publish();
        let before = published.load();
        asks.get_mut("a").unwrap().chat = Some("Tea".into());
        assert!(asks.get_mut("none").is_none());
        asks.publish();
        let now = published.load();
        // (what a reader has doesn't change)
        assert_eq!((before["a"].chat.as_deref(), now["a"].chat.as_deref()), (None, Some("Tea")));
        assert!(Arc::ptr_eq(&before["b"], &now["b"]), "copied, not shared");
        asks.publish();
        assert!(Arc::ptr_eq(&now, &published.load()), "published again though nothing changed");
        assert_eq!(asks.remove("a").unwrap().chat.as_deref(), Some("Tea"));
        asks.publish();
        assert_eq!(published.load().keys().collect::<Vec<_>>(), ["b"]);
    }
    #[test]
    fn a_listing_made_before_a_change_is_told_is_made_again() {
        let mut asks = Asks::default();
        asks.insert("a".into(), kept("a"));
        asks.publish();
        let published = asks.published.clone();
        // (b's told of while the listing's being made)
        let told = std::cell::RefCell::new(Some(asks));
        let mut sent = None;
        published.send(
            |asks| {
                let ids: Vec<String> = asks.keys().cloned().collect();
                if let Some(mut asks) = told.take() {
                    asks.insert("b".into(), kept("b"));
                    drop(asks.telling());
                }
                ids
            },
            |ids| sent = Some(ids),
        );
        assert_eq!(sent.unwrap(), ["a", "b"]);
    }
}
