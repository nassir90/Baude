//! Messages written while the agent works (chatparts.QueuedTurn, windowproc's queue, windowdrafts' host queue): grey
//! bubbles under the conversation, each with ✕, ↑ and revert. A host's chat's queue is kept on its host (ChatQueue),
//! the same on every head; its host leads it, sending it all as one message as the turn ends. What's queued here is
//! added there (queue op add), what's sent, edited or deleted here dropped there, and its changes come back as
//! queue_changed. One the host won't take (QUEUE_CHARS_MAX), or one queued before the chat's connection is up, stays
//! this head's, kept beside its draft and sent as the turn ends.

use serde_json::{Value, json};

use super::attach::{self, Attachment};

#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Hosted {
    /// This head's own (its host can't keep it, or wouldn't).
    No,
    /// Asked of its host, its answer not come.
    Adding,
    /// Its host's.
    Yes,
}

#[derive(Clone, Debug, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Queued {
    /// Its id (a uuid): the uuid it's sent by when it goes alone, so its host takes it once.
    pub id: String,
    pub text: String,
    pub atts: Vec<Attachment>,
    pub hosted: Hosted,
}

/// One chat's queue as the open chat shows it.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Queue {
    pub turns: Vec<Queued>,
    /// The one whose send-now stops the turn: it and those before it go as it ends.
    pub upto: Option<String>,
    /// The host's revision last taken (one older is dropped).
    #[serde(skip)]
    rev: i64,
}

impl Queue {
    pub fn is_empty(&self) -> bool {
        self.turns.is_empty()
    }

    /// A message queued (WindowProc.queue_message); hosted: its host keeps the chat's queue, and the message is asked
    /// of it (the op returned).
    pub fn add(&mut self, text: &str, atts: Vec<Attachment>, hosted: bool) -> Option<Value> {
        let turn = Queued {
            id: uuid::Uuid::new_v4().to_string(),
            text: text.to_owned(),
            atts,
            hosted: if hosted { Hosted::Adding } else { Hosted::No },
        };
        let op = hosted.then(|| add_op(&turn));
        self.turns.push(turn);
        op
    }

    /// Its host's answer to an add: refused (or the link went), the message stays this head's.
    pub fn add_refused(&mut self, id: &str) {
        if let Some(t) = self
            .turns
            .iter_mut()
            .find(|t| t.id == id && t.hosted == Hosted::Adding)
        {
            t.hosted = Hosted::No;
        }
    }

    /// The ids (its host's) of those dropped here, for the queue op's drop.
    pub fn drop(&mut self, ids: &[String]) -> Option<Value> {
        let hosted: Vec<String> = self
            .turns
            .iter()
            .filter(|t| ids.contains(&t.id) && t.hosted != Hosted::No)
            .map(|t| t.id.clone())
            .collect();
        self.turns.retain(|t| !ids.contains(&t.id));
        if self.upto.as_ref().is_some_and(|u| ids.contains(u)) {
            self.upto = None;
        }
        (!hosted.is_empty()).then(|| json!({"drop": hosted}))
    }

    /// The queue as its host has it now (host_queue_in): what's gone from it gone here, what's new drawn in its
    /// place, what's being added here and what its host wouldn't take left. Whether anything changed.
    pub fn host_in(&mut self, q: &Value) -> bool {
        let rev = q["rev"].as_i64().unwrap_or(0);
        if !q.is_object() || rev < self.rev {
            return false;
        }
        self.rev = rev;
        let theirs: Vec<&Value> = q["turns"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|t| t["id"].is_string())
            .collect();
        let ids: Vec<&str> = theirs.iter().filter_map(|t| t["id"].as_str()).collect();
        let before = self.turns.clone();
        self.turns
            .retain(|t| t.hosted != Hosted::Yes || ids.contains(&t.id.as_str()));
        let mut prev: Option<usize> = None;
        for t in theirs {
            let id = t["id"].as_str().unwrap();
            let at = match self.turns.iter().position(|q| q.id == id) {
                Some(at) => at,
                None => {
                    let at = prev.map_or(0, |p| p + 1);
                    self.turns.insert(
                        at,
                        Queued {
                            id: id.to_owned(),
                            text: t["text"].as_str().unwrap_or("").to_owned(),
                            atts: attach::from_content(&t["content"]),
                            hosted: Hosted::Yes,
                        },
                    );
                    at
                }
            };
            self.turns[at].hosted = Hosted::Yes;
            prev = Some(at);
        }
        // (one added here its host's list has no row for: sent at once, as no turn was going)
        self.upto = q["upto"].as_str().map(str::to_owned).or(self.upto.take());
        before != self.turns
    }

    /// Its host's answer to an add that left no row for it: sent at once, as no turn was going.
    pub fn added(&mut self, id: &str, q: &Value) {
        self.host_in(q);
        if !q["turns"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|t| t["id"] == id)
        {
            self.turns
                .retain(|t| !(t.id == id && t.hosted == Hosted::Adding));
        }
    }

    /// ↑ on id: it and every one before it, taken out to send together (WindowProc.queue_send, send_at_turn).
    pub fn take_through(&mut self, id: &str) -> Vec<Queued> {
        match self.turns.iter().position(|t| t.id == id) {
            Some(at) => self.turns.drain(..=at).collect(),
            None => vec![],
        }
    }

    /// Revert on id: taken out, to put back in the box (queue_edit).
    pub fn take(&mut self, id: &str) -> Option<Queued> {
        let at = self.turns.iter().position(|t| t.id == id)?;
        Some(self.turns.remove(at))
    }

    /// The turn over (by itself, or stopped): what this head sends (flush_queue): up to the one whose ↑ stopped it,
    /// else all of this head's own (its host sends its own).
    pub fn take_due(&mut self) -> Vec<Queued> {
        if let Some(upto) = self.upto.take()
            && let Some(at) = self.turns.iter().position(|t| t.id == upto)
        {
            if self.turns[..=at].iter().all(|t| t.hosted == Hosted::No) {
                return self.turns.drain(..=at).collect();
            }
        }
        let (mine, kept): (Vec<_>, Vec<_>) =
            self.turns.drain(..).partition(|t| t.hosted == Hosted::No);
        self.turns = kept;
        mine
    }

    /// Those its host has never had (queued before the chat's connection was up), to add now it is.
    pub fn unhosted(&mut self) -> Vec<Value> {
        self.turns
            .iter_mut()
            .filter(|t| t.hosted == Hosted::No)
            .map(|t| {
                t.hosted = Hosted::Adding;
                add_op(t)
            })
            .collect()
    }
}

/// The queue op adding a message.
pub fn add_op(turn: &Queued) -> Value {
    json!({"add": [{"id": turn.id, "text": turn.text,
        "content": attach::user_content(&turn.text, &turn.atts)}]})
}

/// Several queued messages as the one message they go as (texts joined by a blank line, attachments together), and the
/// uuid it's sent by: one message alone keeps its own.
pub fn joined(turns: &[Queued]) -> (String, Vec<Attachment>, String) {
    let text = turns
        .iter()
        .map(|t| t.text.as_str())
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let atts = turns.iter().flat_map(|t| t.atts.clone()).collect();
    let said = match turns {
        [one] => one.id.clone(),
        _ => uuid::Uuid::new_v4().to_string(),
    };
    (text, atts, said)
}

/// A queued message's text put back in the box ahead of what's there, a blank line between, the caret after it
/// (queue_edit, put_ahead).
pub fn put_ahead(ahead: &str, draft: &str) -> (String, usize) {
    let draft = draft.trim();
    let text = [ahead, draft]
        .into_iter()
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    (text, super::text::chars(ahead))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosted_queue_follows_its_host() {
        let mut q = Queue::default();
        let op = q.add("one", vec![], true).unwrap();
        let id = q.turns[0].id.clone();
        assert_eq!(op["add"][0]["id"], id);
        // (its host took it; another head added one)
        let host = json!({"rev": 2, "turns": [{"id": id, "text": "one", "content": "one"},
            {"id": "x", "text": "two", "content": "two"}]});
        assert!(q.host_in(&host));
        assert_eq!(q.turns.len(), 2);
        assert!(q.turns.iter().all(|t| t.hosted == Hosted::Yes));
        // (an older revision: dropped)
        assert!(!q.host_in(&json!({"rev": 1, "turns": []})));
        // (sent by its host: gone)
        assert!(q.host_in(&json!({"rev": 3, "turns": []})));
        assert!(q.is_empty());
    }

    #[test]
    fn send_now_and_turn_end_take_whats_due() {
        let mut q = Queue::default();
        q.add("a", vec![], false);
        q.add("b", vec![], false);
        q.add("c", vec![], false);
        let b = q.turns[1].id.clone();
        let sent = q.take_through(&b);
        let (text, _, said) = joined(&sent);
        assert_eq!(text, "a\n\nb");
        assert_ne!(said, sent[0].id);
        let rest = q.take_due();
        assert_eq!(joined(&rest).2, rest[0].id);
        assert!(q.is_empty());
        assert_eq!(
            put_ahead("queued", " typed "),
            ("queued\n\ntyped".into(), 6)
        );
    }

    #[test]
    fn refused_adds_stay_this_heads() {
        let mut q = Queue::default();
        q.add("big", vec![], true);
        let id = q.turns[0].id.clone();
        q.add_refused(&id);
        assert_eq!(q.turns[0].hosted, Hosted::No);
        assert_eq!(q.drop(&[id]), None);
    }
}
