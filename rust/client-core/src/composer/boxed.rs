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
    /// What space was made from: the host's catalogue reply, its host, and how many chats were known (names_from).
    pub catalogue: Option<(serde_json::Value, Option<String>, usize)>,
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
    /// The @ list's names made from the box's host's catalogue reply: every host's chats, then the folder's names
    /// (MetaNames); kept, so they're made again as the chats known change (names_again). Busy: still finding.
    /// disk: this machine's chats on disk, for a frontend that lists them (glossary::chats).
    pub fn names_from(
        &mut self,
        app: &crate::state::AppState,
        disk: &[baude_wire::types::Session],
        reply: serde_json::Value,
        host: Option<String>,
    ) -> bool {
        let (items, busy) = super::mentions::box_names(app, disk, &reply, now());
        self.space = Some(Space::new(items, host.clone(), busy));
        self.catalogue = Some((reply, host, chats_known(app, disk)));
        busy
    }

    /// The names made again if the chats known have changed since (a catalogue that came before the hosts' listings
    /// had none of their chats). True if they were.
    pub fn names_again(&mut self, app: &crate::state::AppState, disk: &[baude_wire::types::Session]) -> bool {
        let Some((reply, host, seen)) = &self.catalogue else { return false };
        if *seen == chats_known(app, disk) {
            return false;
        }
        let (reply, host) = (reply.clone(), host.clone());
        self.names_from(app, disk, reply, host);
        true
    }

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

/// A row of the / or @ list.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListRow {
    /// A link's logo (schema/icons/links' name), else a themed icon's name.
    pub icon: Option<String>,
    pub name: String,
    /// Its dim line.
    pub about: String,
    pub tip: Option<String>,
    pub faint: bool,
    /// The words typed, lit where they're found.
    pub words: Vec<String>,
    /// The chat this row refers to (host, session id), when it's a chat or Bot (P841).
    pub chat: Option<(String, String)>,
    /// Whether this row is a Bot (its picture shown in place of its icon: P841).
    pub bot: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    Slash,
    Ref,
}

/// The list the box shows as its text and caret are (chatinput's completers).
#[derive(Clone, Debug, PartialEq)]
pub struct Completion {
    pub kind: ListKind,
    /// Where its word starts (chars): the list hangs over it.
    pub start: usize,
    pub rows: Vec<ListRow>,
    /// The row picked at first.
    pub first: Option<usize>,
    /// The line under the rows: how many found, how many more.
    pub note: String,
    /// Its catalogue still being found (a spinner).
    pub busy: bool,
}

impl BoxState {
    /// Text typed at `at` (chars), before it's in content: a / or an @ that opens its list noted.
    pub fn inserted(&mut self, inserted: &str, at: usize, content: &str) {
        if let Some(slash_at) = super::slash::typed_slash(inserted, at) {
            self.slash_typed = Some(slash_at);
        }
        if inserted == "@" && super::mentions::starts_search(content, at) {
            self.ref_at = Some(at);
            self.ref_moved = false;
        }
    }

    /// The open list closed by Escape: it opens again only on a / or @ typed.
    pub fn close_lists(&mut self) {
        self.slash_typed = None;
        self.ref_at = None;
    }

    /// Whether Enter picks from the list of this kind (the @ list: on an exact match, or once moved in).
    pub fn enter_picks(&self, kind: ListKind) -> bool {
        kind == ListKind::Slash
            || super::mentions::enter_picks(
                self.ref_word.as_ref().map_or("", |(_, q)| q.as_str()),
                self.ref_moved,
            )
    }

    /// The list for the text and caret (chars) as they are now; None: no list.
    pub fn complete(&mut self, content: &str, caret: usize, now: f64) -> Option<Completion> {
        use super::{mentions, slash};
        if let Some((start, q)) = slash::word(content, caret, self.slash_typed) {
            let found = slash::matches(&self.commands, &q);
            let rows: Vec<ListRow> = found
                .iter()
                .map(|c| ListRow {
                    // (Claude Code's own: its logo; else a command line's: links' cli)
                    icon: Some(if c.builtin { "claude" } else { "cli" }.to_owned()),
                    name: format!("/{}", c.name),
                    about: slash::about(c),
                    tip: None,
                    faint: false,
                    words: vec![q.clone()],
                    chat: None,
                    bot: false,
                })
                .collect();
            self.slash_word = Some((start, q));
            self.ref_word = None;
            if rows.is_empty() {
                return None;
            }
            let note = slash::found(rows.len());
            return Some(Completion {
                kind: ListKind::Slash,
                start,
                rows,
                first: Some(0),
                note,
                busy: false,
            });
        }
        self.slash_word = None;
        let at = self.ref_at;
        match at.and_then(|at| mentions::word(content, at, caret, false)) {
            Some((start, q)) => {
                self.ref_word = Some((start, q.clone()));
                let Some(space) = &self.space else {
                    return Some(Completion {
                        kind: ListKind::Ref,
                        start,
                        rows: vec![],
                        first: None,
                        note: String::new(),
                        busy: true,
                    });
                };
                let (items, total) = space.search(&q, mentions::LIMIT, now);
                let rows: Vec<ListRow> = items
                    .iter()
                    .map(|item| ListRow {
                        icon: Some(item.icon.clone()).filter(|i| !i.is_empty()),
                        name: item.name().to_owned(),
                        about: item.summary.clone(),
                        tip: item.tip.clone(),
                        faint: item.faint,
                        words: q.split_whitespace().map(str::to_owned).collect(),
                        chat: item.chat.clone(),
                        bot: item.bot,
                    })
                    .collect();
                // (an @ and words that name nothing: just words, no list)
                if rows.is_empty() && q.contains(' ') {
                    return None;
                }
                // (how many found, as RefCompleter says it)
                let note = if total > 0 {
                    crate::copy::say("meta.found", &[("n", total.into())])
                } else {
                    crate::copy::say("meta.nothing_found", &[])
                };
                Some(Completion {
                    kind: ListKind::Ref,
                    start,
                    first: (!rows.is_empty()).then_some(0),
                    rows,
                    note,
                    busy: space.busy,
                })
            }
            None => {
                self.ref_word = None;
                if at.is_some_and(|at| caret <= at) {
                    self.ref_at = None;
                }
                None
            }
        }
    }

    /// Row i of the open list picked: what it puts in for its word (SlashCompleter.pick: "/name "; RefCompleter.pick:
    /// its canonical @name and a space), the list's state let go.
    pub fn pick(
        &mut self,
        kind: ListKind,
        i: usize,
        content: &str,
        caret: usize,
        now: f64,
    ) -> Option<super::text::Change> {
        use super::{mentions, slash};
        match kind {
            ListKind::Slash => {
                let (start, q) = self.slash_word.clone()?;
                let found = slash::matches(&self.commands, &q);
                let command = found.get(i)?;
                let change = slash::replace(content, start, caret, &format!("/{} ", command.name));
                self.slash_typed = None;
                Some(change)
            }
            ListKind::Ref => {
                let (start, q) = self.ref_word.clone()?;
                let space = self.space.as_ref()?;
                let (items, _) = space.search(&q, mentions::LIMIT, now);
                let name = items.get(i)?.canonical.clone();
                let insert = format!("@{} ", name.trim_start_matches('@'));
                self.ref_at = None;
                self.ref_word = None;
                Some(slash::replace(content, start, caret, &insert))
            }
        }
    }
}

/// Now, in seconds since the epoch (the @ list's "how long ago").
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// How many chats the hosts have listed (what the @ list's chats are made from).
fn chats_known(app: &crate::state::AppState, disk: &[baude_wire::types::Session]) -> usize {
    app.hosts.remotes.values().map(|r| r.chats.len()).sum::<usize>() + disk.len()
}
