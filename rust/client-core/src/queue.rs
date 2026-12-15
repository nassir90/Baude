//! A chat's queue (ChatQueue): the messages written while its turn runs, kept by its host so every window that opens
//! the chat shows the same, sent by the host as one message once the turn's over (composer's queue in the Python app,
//! P288-1, P400-1). A window adds to it, drops from it (a message deleted, or taken back into the box to edit), or
//! sends one now: the turn's interrupted, and that message and those before it go as it ends.

use baude_wire::types::{ChatQueue, QueueOp, QueueOpOp, QueueReply, QueuedMessage, QueuedMessageContent};
use uuid::Uuid;

use crate::{
    chat::ControlRequest,
    connection::{Client, Error},
    state::{AppState, HostItem},
};

/// The messages queued in a chat now, oldest first.
pub fn queued(app: &AppState, item: &HostItem) -> Vec<QueuedMessage> {
    app.hosts
        .remotes
        .get(&item.host)
        .and_then(|remote| remote.queues.get(&item.id)?.as_ref())
        .map(|queue| queue.turns.clone())
        .unwrap_or_default()
}

/// A message as it's queued: its id this window's pick, its text as it's shown and sent.
pub fn message(text: &str) -> QueuedMessage {
    QueuedMessage {
        id: Uuid::new_v4().to_string(),
        text: text.to_owned(),
        content: QueuedMessageContent::String(text.to_owned()),
        at: serde_json::Number::from_f64(crate::rt::now()).map(Some),
        sender: None,
    }
}

impl Client {
    async fn queue(
        &self,
        session: &str,
        add: Option<Vec<QueuedMessage>>,
        drop: Option<Vec<String>>,
        upto: Option<String>,
    ) -> Result<ChatQueue, Error> {
        let op = QueueOp {
            op: QueueOpOp::Value,
            req: None,
            trace: None,
            session: session.to_owned(),
            add: add.map(Some),
            drop: drop.map(Some),
            upto: upto.map(Some),
        };
        let reply: QueueReply = self.call(&op).await?;
        Ok(reply.queue)
    }

    /// A message (queue::message) queued at the chat's end: its queue as its host keeps it now. Its id, the
    /// caller's, is what Send now on it takes (queue_send_now).
    pub async fn queue_add(&self, session: &str, queued: QueuedMessage) -> Result<ChatQueue, Error> {
        self.queue(session, Some(vec![queued]), None, None).await
    }

    /// A queued message taken out (deleted, or taken back into the box to edit).
    pub async fn queue_drop(&self, session: &str, id: &str) -> Result<ChatQueue, Error> {
        self.queue(session, None, Some(vec![id.to_owned()]), None).await
    }

    /// A queued message sent now: it and those before it given to the turn going (a program that takes messages
    /// mid-turn), else as the turn, interrupted, ends.
    pub async fn queue_send_now(&self, session: &str, id: &str) -> Result<ChatQueue, Error> {
        let queue = self.queue(session, None, None, Some(id.to_owned())).await?;
        // (its host gave it to the turn going, as a message mid-turn: nothing stopped. Still queued (a program that
        // takes nothing mid-turn, or an older host): the turn interrupted, so it goes as it ends)
        if queue.turns.iter().any(|t| t.id == id) {
            self.control(session, &ControlRequest::Interrupt).await?;
        }
        Ok(queue)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_is_queued_as_its_text() {
        let m = message("look at the logs");
        assert_eq!(m.text, "look at the logs");
        assert_eq!(m.content, QueuedMessageContent::String("look at the logs".into()));
        assert!(uuid::Uuid::parse_str(&m.id).is_ok());
        assert!(m.at.is_some());
    }
}
