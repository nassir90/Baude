//! A chat opened: what's shown at once, and what's asked of its host (a window's, a well's, a call's, whichever head).

use std::sync::Weak;

use crate::{chat::ChatOpenError, connection::Client, mirror, network::Network, state::HostItem};

/// Opens chat for as long as it's shown (lifetime). copied: whether what's held of it is this machine's copy, its host
/// yet to confirm it.
pub async fn open(
    network: &Network,
    client: &Client,
    chat: &HostItem,
    lifetime: &Weak<()>,
    copied: &tokio::sync::Mutex<bool>,
) -> Result<(), ChatOpenError> {
    // (this machine's copy put in place now, or while its host was out of reach: its host's to confirm)
    let restored = {
        let mut copied = copied.lock().await;
        let before = std::mem::take(&mut *copied);
        mirror::restore(network, chat, lifetime).await || before
    };
    if lifetime.upgrade().is_none() {
        return Ok(());
    }
    let from = network.read(|app| {
        if restored
            && let Some(remote) = app.hosts.remotes.get(&chat.host)
            && let Some(held) = remote.transcripts.get(&chat.id).and_then(|t| t.held())
        {
            return mirror::verified_from(held);
        }
        crate::chat::first_read(app, chat)
    });
    client.open_chat_from(&chat.id, false, from).await
}
