//! The chat a window (a well, a call) shows, or a subagent's transcript a pane or the side panel does (agent_talk), its host in reach or not: its transcript's held while anyone shows it, and
//! only for a while once no one does (Network::chat_left). Apart from the chat being attached at its host (held_attach),
//! which ends as its host goes out of reach, the chat still on screen.

use std::{cell::RefCell, collections::BTreeMap, sync::Arc};

use client_core::{mirror, network::Network, state::HostItem};

/// A chat shown.
#[derive(Clone, Default)]
struct Shown {
    /// How many windows, wells and calls show it.
    count: usize,
    /// Gone once none does.
    lifetime: Arc<()>,
    /// Whether what's held of it is this machine's copy, its host yet to confirm it. Locked while the copy's read.
    copied: Arc<tokio::sync::Mutex<bool>>,
}

thread_local! {
    static SHOWN: RefCell<BTreeMap<HostItem, Shown>> = RefCell::default();
}

fn count(chat: &HostItem, change: impl FnOnce(usize) -> usize) -> Shown {
    SHOWN.with_borrow_mut(|all| {
        let shown = all.entry(chat.clone()).or_default();
        shown.count = change(shown.count);
        let now = shown.clone();
        if now.count == 0 {
            all.remove(chat);
        }
        now
    })
}

/// One hold on a chat shown, let go of as it's dropped.
pub(super) struct Showing {
    pub chat: HostItem,
    network: Network,
    shown: Shown,
    asked: bool,
    /// Dropping this pane cancels its callback even if another pane keeps
    /// the same chat attached. The network request has its own shared hold.
    pub attaching: Option<gpui::Task<()>>,
    /// Which of its host's connections (Remote's connections) it's attached to.
    pub connection: u64,
    pub open_error: Option<client_core::chat::ChatOpenError>,
    /// Since when its host's been there without listing it.
    unlisted: Option<std::time::Instant>,
    /// Whether its host listed it as it was last asked for.
    pub asked_listed: bool,
    /// The chat as its host last had it, for it to be put back as it was should the host lose it (chat_line.rs).
    pub was: Option<client_core::wire::types::Session>,
    /// It was put back once: a host that loses it again isn't asked over and over.
    pub retaken: bool,
    /// Why its host wouldn't take it up again.
    pub not_taken: Option<String>,
}

impl Showing {
    pub fn new(chat: HostItem, network: &Network) -> Self {
        let shown = count(&chat, |n| n + 1);
        network.chat_opened(&chat);
        Self { chat, network: network.clone(), shown, asked: false, attaching: None, connection: 0, open_error: None, unlisted: None, asked_listed: false, was: None, retaken: false, not_taken: None }
    }

    /// The same chat, its host known by another id: attached there anew, put back as it was if it's lost.
    pub fn renamed(&self, new: HostItem) -> Self {
        let mut showing = Self::new(new, &self.network);
        (showing.was, showing.retaken) = (self.was.clone(), self.retaken);
        showing
    }

    /// Its host out of reach and none of it held (let go of since it was left, or not opened since the app started):
    /// its end shown from this machine's copy. Asked for once.
    pub fn from_copy(&mut self, runtime: &tokio::runtime::Handle) {
        if std::mem::replace(&mut self.asked, true) {
            return;
        }
        let (network, chat, copied) = (self.network.clone(), self.chat.clone(), Arc::clone(&self.shown.copied));
        let lifetime = self.lifetime();
        runtime.spawn(async move {
            let mut copied = copied.lock().await;
            *copied |= mirror::restore(&network, &chat, &lifetime).await;
        });
    }

    pub fn listed(&mut self) {
        self.unlisted = None;
    }

    /// Whether its host's been there without listing it for so long. Not yet: wait is how long's left.
    pub fn unlisted_for(&mut self, long: std::time::Duration) -> Result<(), std::time::Duration> {
        let since = self.unlisted.get_or_insert_with(std::time::Instant::now).elapsed();
        if since >= long { Ok(()) } else { Err(long - since) }
    }

    /// Gone once no one shows it.
    pub fn lifetime(&self) -> std::sync::Weak<()> {
        Arc::downgrade(&self.shown.lifetime)
    }

    /// For its attach to know whether what's held is this machine's copy, for its host to confirm.
    pub fn copied(&self) -> Arc<tokio::sync::Mutex<bool>> {
        Arc::clone(&self.shown.copied)
    }
}

impl Drop for Showing {
    fn drop(&mut self) {
        if count(&self.chat, |n| n.saturating_sub(1)).count == 0 {
            self.network.chat_left(&self.chat);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chat_two_wells_show_is_left_with_the_last() {
        let chat = HostItem { host: "studio".into(), id: "a".into() };
        let first = count(&chat, |n| n + 1);
        let other = count(&chat, |n| n + 1);
        assert_eq!((first.count, other.count), (1, 2));
        assert!(Arc::ptr_eq(&first.copied, &other.copied));
        assert_eq!(count(&chat, |n| n - 1).count, 1);
        assert_eq!(count(&chat, |n| n - 1).count, 0);
        SHOWN.with_borrow(|all| assert!(all.is_empty()));
    }
}
