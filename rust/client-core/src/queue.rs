//! A chat's queue (ChatQueue): the messages written while its turn runs, kept by its host so every window that opens
//! the chat shows the same, sent by the host as one message once the turn's over
//! (P288-1, P400-1). A window adds to it, drops from it (a message deleted, or taken back into the box to edit), or
//! sends one now: the turn's interrupted, and that message and those before it go as it ends.

use baude_wire::types::{AccountsReply, ChatQueue, QueueOp, QueueOpOp, QueueReply, QueuedMessage, QueuedMessageContent, Session, SessionState};
use uuid::Uuid;

use crate::{
    chat::ControlRequest,
    connection::{Client, Error},
    network::Network,
    resend::Sent,
    state::{AppState, HostItem},
};

/// Whether a chat's agent is at a turn, or waiting on the person in one.
pub fn busy(chat: &Session) -> bool {
    matches!(chat.state, Some(SessionState::Working | SessionState::Waiting))
}

/// Whether a message to a chat is queued, not sent at once: its agent's at a turn (its host sends it as the turn ends:
/// P288-1), or its subscription's disabled or used up (held by its host till it's back).
pub fn waits(chat: &Session, accounts: Option<&AccountsReply>) -> bool {
    busy(chat) || crate::account_picker::asleep(chat, accounts)
}

/// A message its host has taken into a chat's queue (Network::queue_message).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Taken {
    /// It's in the queue still: else its agent has it already.
    pub kept: bool,
    /// Sent more than once: it may have gone meanwhile, joined with others by an id of its own.
    pub resent: bool,
}

/// The messages queued in a chat now, oldest first: its host's queue, then those this window's queued that its host
/// hasn't answered for yet (shown from the moment they're sent, BaudeInternal#694).
pub fn queued(app: &AppState, item: &HostItem) -> Vec<QueuedMessage> {
    let Some(remote) = app.hosts.remotes.get(&item.host) else { return Vec::new() };
    let mut turns = remote.queues.get(&item.id).and_then(Option::as_ref).map(|queue| queue.turns.clone()).unwrap_or_default();
    for adding in remote.queue_adding.get(&item.id).into_iter().flatten() {
        if !turns.iter().any(|t| t.id == adding.id) {
            turns.push(adding.clone());
        }
    }
    turns
}

/// Only singleton runs retain a known UUID. Joined runs get a new ID
/// and possibly sender markup. The host broadcasts their actual _said to
/// all live viewers including the sender (send_queue calls input as conn 0).
pub fn sent_now(before: &[QueuedMessage], upto: &str, after: &ChatQueue) -> Vec<(String, String)> {
    let Some(at) = before.iter().position(|t| t.id == upto) else { return Vec::new() };
    let going = &before[..=at];
    // (still queued: not sent (an older host, or a program that takes nothing mid-turn: it goes as the turn ends))
    if going.iter().any(|t| after.turns.iter().any(|a| a.id == t.id)) {
        return Vec::new();
    }
    going
        .chunk_by(|a, b| a.sender.as_ref().and_then(Option::as_ref) == b.sender.as_ref().and_then(Option::as_ref))
        .filter(|run| run.len() == 1)
        .map(|run| (run[0].id.clone(), run[0].text.clone()))
        .collect()
}

/// A message as it's queued: its id this window's pick, its text as it's shown and sent.
pub fn message(text: &str) -> QueuedMessage {
    message_as(Uuid::new_v4().to_string(), text)
}

/// message, with the id it already has (outbox).
pub fn message_as(id: String, text: &str) -> QueuedMessage {
    QueuedMessage {
        id,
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

impl Network {
    /// A message queued in a chat, sent by its id till its host says it has it. Told of first (queue_adding), so it's
    /// shown queued from the moment it's sent; its host's queue is kept before that's let go: no frame without it.
    pub async fn queue_message(&self, chat: &HostItem, queued: &QueuedMessage, again: bool) -> Result<Taken, Error> {
        let tries = std::sync::atomic::AtomicUsize::new(0);
        let sent = Sent { host: &chat.host, id: &queued.id, again, needs_once: true };
        let answer = self.answered(sent, |client, _| {
            tries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            async move { client.queue_add(&chat.id, queued.clone()).await }
        }).await;
        let taken = answer.map(|queue| {
            let kept = queue.turns.iter().any(|m| m.id == queued.id);
            self.queue_now(&chat.host, &chat.id, queue);
            Taken { kept, resent: again || tries.into_inner() > 1 }
        });
        self.queue_added(&chat.host, &chat.id, &queued.id);
        taken
    }

    /// A queued message taken out of its chat's queue, told till its host answers: one out already is no different
    /// taken out again.
    pub async fn queue_dropped(&self, chat: &HostItem, id: &str, again: bool) -> Result<(), Error> {
        let sent = Sent { host: &chat.host, id: &format!("drop {id}"), again, needs_once: false };
        let queue = self.answered(sent, |client, _| async move { client.queue_drop(&chat.id, id).await }).await?;
        self.queue_now(&chat.host, &chat.id, queue);
        Ok(())
    }

    /// A queued message sent now, and those before it: shown said as they leave the queue, as its host may tell them
    /// only once its agent takes them in (BaudeInternal#694). moving: the commands and subagents running in the
    /// foreground (ChatHistory::backgroundable), moved to the background first, so the turn takes in what's sent now
    /// (this may stop the turn, and a command stopped can't go on in the background).
    pub async fn queue_send(&self, chat: &HostItem, id: &str, moving: Vec<String>) -> Result<(), Error> {
        let client = self.client(&chat.host).ok_or(Error::Closed)?;
        let before = self.read(|app| queued(app, chat));
        for tool_use_id in moving {
            let _ = client.control(&chat.id, &ControlRequest::BackgroundTasks { tool_use_id }).await;
        }
        let queue = client.queue_send_now(&chat.id, id).await?;
        self.said_now(&chat.host, &chat.id, &sent_now(&before, id, &queue));
        self.queue_now(&chat.host, &chat.id, queue);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pending_messages_follow_the_destination_chat_and_host_once() {
        use crate::hosts::{FoundBy, Remote};
        let mut app = AppState::default();
        for host in ["one", "two"] {
            let remote = Remote::new(0, host.into(), Default::default(), FoundBy::Local);
            app.hosts.remotes.insert(host.into(), remote);
        }
        let item = |host: &str, id: &str| HostItem { host: host.into(), id: id.into() };
        let old = item("one", "old");
        let next = item("one", "new");
        let copy = item("two", "new");
        let pending = message("queued after switching");
        let remote = app.hosts.remotes.get_mut("one").unwrap();
        remote.queue_adding.insert(next.id.clone(), vec![pending.clone()]);
        assert!(queued(&app, &old).is_empty());
        assert!(queued(&app, &copy).is_empty());
        assert_eq!(queued(&app, &next), [pending.clone()]);
        // The host can echo the queue before the add request completes.
        app.hosts.remotes.get_mut("one").unwrap().queues.insert(next.id.clone(), Some(ChatQueue {
            turns: vec![pending.clone()], ..Default::default()
        }));
        assert_eq!(queued(&app, &next), [pending]);
    }

    #[test]
    fn drained_queue_stays_empty_through_late_broadcast_and_reattach() {
        use crate::state::{DesktopUpdate, HostState};
        use crate::wire::types::{Attached, QueueChanged};
        let mut host = HostState::default();
        let pending = message("first");
        let later = message("next");
        let session = "chat";
        host.queue_adding.insert(session.into(), vec![pending.clone(), later.clone()]);
        let saved = ChatQueue { turns: vec![pending.clone()], rev: 4.into(), ..Default::default() };
        let broadcast = || DesktopUpdate::QueueChanged(Box::new(QueueChanged {
            session: session.into(), queue: saved.clone(), ..Default::default()
        }));
        host.apply(broadcast(), false).unwrap();
        assert_eq!(host.queue_adding[session], [later]);
        assert!(host.accept_queue(session, ChatQueue { rev: 5.into(), ..Default::default() }));
        host.transcripts.entry(session.into()).or_default().push_live(
            serde_json::json!({"type":"_said", "uuid":pending.id})
        );
        host.apply(broadcast(), false).unwrap();
        let mut attach = Attached::default();
        attach.session = Some(serde_json::from_str(r#"{"id":"chat"}"#).unwrap());
        attach.queue = Some(Some(saved.clone()));
        host.apply(DesktopUpdate::Attached(Box::new(attach)), false).unwrap();
        assert!(!host.accept_queue(session, saved));
        assert!(host.queues[session].as_ref().unwrap().turns.is_empty());
        assert_eq!(host.transcripts[session].live.len(), 1);
    }

    #[test]
    fn send_now_only_echoes_runs_with_a_known_host_id() {
        // (BaudeInternal#694: what a Send now gave the agent, to show as said; none while it's still queued)
        let (a, b, c) = (message("first"), message("second"), message("third"));
        let before = vec![a.clone(), b.clone(), c.clone()];
        let left = |turns: Vec<QueuedMessage>| ChatQueue { turns, ..Default::default() };
        assert_eq!(sent_now(&before, &a.id, &left(vec![b.clone(), c.clone()])), [(a.id.clone(), "first".to_owned())]);
        assert!(sent_now(&before, &b.id, &left(vec![c.clone()])).is_empty());
        assert!(sent_now(&before, &b.id, &left(before.clone())).is_empty());
        assert!(sent_now(&before, "gone", &left(vec![])).is_empty());
        let mut nullable = before;
        nullable[1].sender = Some(None);
        assert!(sent_now(&nullable, &b.id, &left(vec![c])).is_empty());
    }

    #[test]
    fn a_message_is_queued_as_its_text() {
        let m = message("look at the logs");
        assert_eq!(m.text, "look at the logs");
        assert_eq!(m.content, QueuedMessageContent::String("look at the logs".into()));
        assert!(uuid::Uuid::parse_str(&m.id).is_ok());
        assert!(m.at.is_some());
    }
}
