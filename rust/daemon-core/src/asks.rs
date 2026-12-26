//! The Inbox's asks as the host keeps them, each shared with who reads them without the host's lock: published as the
//! lock's let go of, if any was written since (as chats.rs has the chats; BaudeInternal#618).

use std::{collections::BTreeMap, ops::Deref, sync::Arc};

use arc_swap::ArcSwap;

use crate::inbox::KeptAsk;

type ById = BTreeMap<String, Arc<KeptAsk>>;

/// The asks by id. Read as the map they are; written only through what's here, which notes it.
#[derive(Default)]
pub(crate) struct Asks {
    by_id: ById,
    written: bool,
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
        self.written = true;
        Some(Arc::make_mut(ask))
    }

    pub(crate) fn insert(&mut self, id: String, ask: KeptAsk) {
        self.written = true;
        self.by_id.insert(id, Arc::new(ask));
    }

    pub(crate) fn remove(&mut self, id: &str) -> Option<KeptAsk> {
        let ask = self.by_id.remove(id)?;
        self.written = true;
        Some(Arc::unwrap_or_clone(ask))
    }
}

/// The asks as they were when the host's lock was last let go of.
#[derive(Default)]
pub(crate) struct Published(ArcSwap<ById>);

impl Published {
    pub(crate) fn load(&self) -> Arc<ById> {
        self.0.load_full()
    }

    /// Called with the host's lock held, as it's let go of.
    pub(crate) fn publish(&self, asks: &mut Asks) {
        if std::mem::take(&mut asks.written) {
            self.0.store(Arc::new(asks.by_id.clone()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whats_written_is_there_once_published_and_the_rest_is_shared() {
        let ask = |id: &str| (id.to_owned(), KeptAsk { id: id.to_owned(), ..Default::default() });
        let (mut asks, published) = (Asks::default(), Published::default());
        for (id, kept) in [ask("a"), ask("b")] {
            asks.insert(id, kept);
        }
        assert!(published.load().is_empty(), "not till it's published");
        published.publish(&mut asks);
        let before = published.load();
        asks.get_mut("a").unwrap().chat = Some("Tea".into());
        assert!(asks.get_mut("none").is_none());
        published.publish(&mut asks);
        let now = published.load();
        // (what a reader has doesn't change)
        assert_eq!((before["a"].chat.as_deref(), now["a"].chat.as_deref()), (None, Some("Tea")));
        assert!(Arc::ptr_eq(&before["b"], &now["b"]), "copied, not shared");
        published.publish(&mut asks);
        assert!(Arc::ptr_eq(&now, &published.load()), "published again though nothing changed");
        assert_eq!(asks.remove("a").unwrap().chat.as_deref(), Some("Tea"));
        published.publish(&mut asks);
        assert_eq!(published.load().keys().collect::<Vec<_>>(), ["b"]);
    }
}
