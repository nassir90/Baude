//! What the box holds besides its text, and what its window does with it as chats are opened and left
//! (windowdrafts.keep_draft / open_host_draft) and as a queued message's buttons are pressed (QueuedTurn's ✕ ↑ ↺):
//! the same for every frontend, which puts the text in and sends.

use std::collections::BTreeSet;

use serde_json::{Value, json};

use super::{
    Kept,
    attach::Attachment,
    draft::BoxDraft,
    mentions::Space,
    queue::{self, Hosted, Queue},
    slash::Command,
};

/// What the box holds besides its text.
#[derive(Default)]
pub struct BoxState {
    pub atts: Vec<Attachment>,
    pub queue: Queue,
    pub commands: Vec<Command>,
    /// The @ list's catalogue for the chat's folder, as its host gave it.
    pub space: Option<Space>,
    /// Where a / was just typed (the / list opens only on one typed, not one moved onto).
    pub slash_typed: Option<usize>,
    /// The / or @ word the caret's in, as the open list has it: (its start, its query).
    pub slash_word: Option<(usize, String)>,
    pub ref_word: Option<(usize, String)>,
    /// Where an @ that starts a search was typed.
    pub ref_at: Option<usize>,
    /// The @ list's selection moved by hand (Enter picks then, not just on an exact match).
    pub ref_moved: bool,
    /// What wrap_selection just formatted (Left/Right leave its marks).
    pub wrapped: Option<(usize, usize)>,
    pub busy: bool,
    /// What keeps what's written from being sent (Composer.gate).
    pub gates: BTreeSet<&'static str>,
    /// The send that just emptied the box (enter_id): its draft's save empties its host's.
    pub send_id: Option<String>,
    pub caret_was: Option<usize>,
    pub cursor_line: Option<usize>,
}

/// What a queued message's buttons do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueueAct {
    Drop,
    SendNow,
    Edit,
}

/// What the window does for a queued message's button.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct QueueDid {
    /// A queue change for the chat's host.
    pub op: Option<Value>,
    /// The box's text and caret (chars) put back, with what was attached to it.
    pub put: Option<(String, usize, Vec<Attachment>)>,
    /// The turn interrupted.
    pub interrupt: bool,
    /// Sent now as one message: its text, attachments and uuid.
    pub send: Option<(String, Vec<Attachment>, String)>,
}

/// The key a chat's draft is kept under: "host/id", or "" for the new chat's.
pub fn draft_key(chat: Option<(&str, &str)>) -> String {
    chat.map_or_else(String::new, |(host, id)| format!("{host}/{id}"))
}

impl BoxState {
    /// A reason what's written can't be sent now, on or off (Composer.gate).
    pub fn gate(&mut self, name: &'static str, on: bool) {
        if on {
            self.gates.insert(name);
        } else {
            self.gates.remove(name);
        }
    }

    /// Whether the send button can be pressed: to stop a turn, or with nothing gating a send.
    pub fn can_press(&self) -> bool {
        self.busy || self.gates.is_empty()
    }

    /// The box as it's left (keep_draft): its text and caret, what's attached, its queue, its draft's state; the box
    /// emptied of all but its text, its draft's timers stopped.
    pub fn keep(&mut self, draft: &mut BoxDraft, text: String, caret: (usize, usize)) -> Kept {
        let (epoch, base) = draft.typed_from();
        let dirty = draft.dirty();
        draft.stop_all();
        let q = std::mem::take(&mut self.queue);
        Kept {
            text,
            caret: Some(caret),
            atts: std::mem::take(&mut self.atts),
            dirty,
            epoch,
            base,
            queue: q.turns,
            upto: q.upto,
        }
    }

    /// A kept draft's attachments and queue taken back (its text the frontend puts in).
    pub fn load(&mut self, kept: &Kept) {
        self.atts = kept.atts.clone();
        self.queue.turns = kept.queue.clone();
        self.queue.upto = kept.upto.clone();
    }

    /// A queued message's button pressed (QueuedTurn); text: what's in the box. With no chat (hosted false) a drop is
    /// all it can be.
    pub fn queue_act(&mut self, id: &str, act: QueueAct, text: &str, hosted: bool) -> QueueDid {
        let mut did = QueueDid::default();
        if !hosted {
            let _ = self.queue.drop(&[id.to_owned()]);
            return did;
        }
        match act {
            QueueAct::Drop => did.op = self.queue.drop(&[id.to_owned()]),
            QueueAct::Edit => {
                if let Some(turn) = self.queue.take(id) {
                    if turn.hosted != Hosted::No {
                        did.op = Some(json!({"drop": [turn.id]}));
                    }
                    let (text, caret) = queue::put_ahead(&turn.text, text);
                    did.put = Some((text, caret, turn.atts));
                }
            }
            QueueAct::SendNow => {
                // (this one and those ahead of it sent now: the turn interrupted, they go as one message)
                let turns = self.queue.take_through(id);
                let ids: Vec<String> = turns
                    .iter()
                    .filter(|t| t.hosted != Hosted::No)
                    .map(|t| t.id.clone())
                    .collect();
                if !ids.is_empty() {
                    did.op = Some(json!({"drop": ids}));
                }
                did.interrupt = true;
                did.send = Some(queue::joined(&turns));
            }
        }
        did
    }
}
