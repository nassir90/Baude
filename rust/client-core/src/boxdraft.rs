//! A text box's draft kept by its host (the phone's HostDraft): a chat's box (draft_save's
//! session) or an Inbox ask's (its ask), the same on every head that shows it, on any machine.
//!
//! What's written here and its host hasn't taken yet is dirty: typed, pasted or put back in the box by hand, till
//! its host answers a save of that very text. Saved SAVE_MS after typing stops (typed), at once as the box is
//! emptied (a message sent) and as the box is left (flush); another head's save comes as draft_changed (came). The
//! last write wins: one that comes while this box is dirty or has a save on its way is held, and put in once it's
//! neither. Typing its host never took is never replaced by another's write: a save refused as invalid (too long)
//! stays this box's, not saved again; one it couldn't be given is saved again RETRY_MS later, twice as long each
//! time, RETRIES times. Each send that empties the box is one of its own (typed's sent): its save empties its
//! host's draft and starts the draft's next epoch. Nothing written before a send comes back: its host refuses a
//! save of an earlier epoch (stale_draft), and every box drops a write of one; typing here from before another
//! head's send keeps only what was typed here (rebase).
//!
//! It does no input or output itself: the head gives it the box and its host as an `Io`, runs its timers, and
//! hands each save's answer back to `done`.

use baude_wire::types::{
    ChatDraft, DraftSave, DraftSaveOp, DraftSaved, Error as WireError, ErrorCode,
};

pub const SAVE_MS: u32 = 400;
pub const RETRY_MS: u32 = 1000;
pub const RETRIES: u32 = 3;

/// A draft as its host keeps it (ChatDraft): only what this needs of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Draft {
    pub text: String,
    pub rev: i64,
    pub epoch: i64,
    pub head: Option<String>,
}

impl Draft {
    /// Convert from the wire's `ChatDraft`.
    pub fn from_wire(draft: &ChatDraft) -> Self {
        Self {
            text: draft.text.clone(),
            rev: draft.rev.as_i64().unwrap_or(0),
            epoch: draft
                .epoch
                .as_ref()
                .and_then(baude_wire::Integer::as_i64)
                .unwrap_or(0),
            head: draft.head.clone().flatten(),
        }
    }
}

impl From<&ChatDraft> for Draft {
    fn from(draft: &ChatDraft) -> Self {
        Self::from_wire(draft)
    }
}

/// The host's typed answer to a `DraftSave` request: `Ok(DraftSaved)` or `Err(WireError)`.
pub type SaveReply = Result<DraftSaved, Box<WireError>>;

/// What the box and its host are to a BoxDraft.
pub trait Io {
    /// The box's text (its Markdown).
    fn read(&self) -> String;
    /// Its caret and selection: [start, end], in chars.
    fn caret(&self) -> [usize; 2];
    /// Text in the box, not counted as typed; caret: where to put the caret (None: its end).
    fn put(&mut self, text: &str, caret: Option<[usize; 2]>);
    /// Can its host keep it now (there, and keeping this box's draft)?
    fn hosted(&self) -> bool;
    /// A typed `DraftSave` sent to its host; its answer handed to `BoxDraft::done` with the Flight.
    fn save(&mut self, message: DraftSave, flight: Flight);
    /// The save after typing stops: due in ms (then `BoxDraft::due`), or None, cancelled.
    fn timer(&mut self, ms: Option<u32>);
    /// A save to be made again: in ms (then `BoxDraft::retry_due`), or None, cancelled.
    fn retry(&mut self, ms: Option<u32>);
    /// Typing that's not the box's own (a chat's revert).
    fn paused(&self) -> bool {
        false
    }
}

/// A save on its way: what `done` needs to know of it when its answer comes.
#[derive(Clone, Debug)]
pub struct Flight {
    generation: u64,
    text: String,
    sent: Option<(String, i64)>,
}

#[derive(Clone, Debug, Default)]
struct State {
    rev: i64,
    /// The text its host has, as this box knows (None: not known).
    text: Option<String>,
    flight: u32,
    held: Option<Draft>,
    dirty: bool,
    failed: bool,
    tries: u32,
    epoch: i64,
    base: String,
    typed_in: i64,
    sent: Option<(String, i64)>,
    /// The text a save to be made again is of.
    retrying: Option<String>,
}

/// One box's draft, as its host keeps it. field: what its draft_save names it by ("session", "ask"); key: the
/// chat's or ask's id.
pub struct BoxDraft {
    field: &'static str,
    key: String,
    head: String,
    generation: u64,
    open: bool,
    hd: State,
    timer: bool,
    retry: bool,
}

impl BoxDraft {
    pub fn new(field: &'static str, key: impl Into<String>) -> Self {
        Self {
            field,
            key: key.into(),
            head: uuid::Uuid::new_v4().to_string(),
            generation: 0,
            open: false,
            hd: State::default(),
            timer: false,
            retry: false,
        }
    }

    /// What's in the box was typed here and its host hasn't taken it.
    pub fn dirty(&self) -> bool {
        self.hd.dirty
    }

    /// The epoch and original text needed to rebase unsaved edits if
    /// another window sends while this process is restarting.
    pub fn pending_restart(&self) -> Option<(i64, String)> {
        self.hd.dirty.then(|| (self.hd.typed_in, self.hd.base.clone()))
    }

    /// (the box just shown; draft: its host's, or None; dirty: what's in it was typed here, in epoch, from base,
    /// and its host hasn't taken it) Its host's draft in the box, unless what's here is dirty: that's saved to it
    /// instead. Its host with none, what's here is saved to it.
    pub fn open(
        &mut self,
        io: &mut impl Io,
        draft: Option<Draft>,
        dirty: bool,
        epoch: i64,
        base: &str,
    ) {
        self.stop(io);
        self.generation += 1;
        self.open = true;
        self.hd = State {
            dirty,
            ..State::default()
        };
        if !io.hosted() {
            return;
        }
        let Some(draft) = draft else {
            if !io.read().trim().is_empty() {
                self.hd.dirty = true;
                self.save(io);
            }
            return;
        };
        let now = draft.epoch;
        self.hd.rev = draft.rev;
        self.hd.text = Some(draft.text.clone());
        self.hd.epoch = now;
        self.hd.base = draft.text.clone();
        self.hd.typed_in = now;
        if dirty && epoch < now {
            let kept = after_send(base, &io.read(), &draft.text);
            io.put(&kept, None);
        }
        if dirty && io.read() != draft.text {
            return self.save(io);
        }
        self.hd.dirty = false;
        self.put_text(io, &draft.text);
    }

    /// (its host back) What's been typed since its host last took it saved to it; else its draft, if it's had a
    /// write since.
    pub fn reattached(&mut self, io: &mut impl Io, draft: Option<Draft>) {
        if !self.open || !io.hosted() {
            return;
        }
        if self.hd.dirty {
            return self.save(io);
        }
        self.came(io, draft);
    }

    fn put_text(&mut self, io: &mut impl Io, text: &str) {
        self.hd.text = Some(text.to_owned());
        if io.read() != text {
            let old = io.read();
            let caret = io.caret().map(|c| moved_offset(&old, text, c));
            io.put(text, Some(caret));
        }
    }

    /// The save after typing stops, and one to be made again, not made (also as the box is closed).
    pub fn stop(&mut self, io: &mut impl Io) {
        if self.timer {
            io.timer(None);
            self.timer = false;
        }
        self.stop_retry(io);
    }

    fn stop_retry(&mut self, io: &mut impl Io) {
        if self.retry {
            io.retry(None);
            self.retry = false;
        }
    }

    /// (the box's text changed by hand; sent: the send that emptied it, if one did, an id picked for each) Dirty,
    /// and saved to its host SAVE_MS after typing stops, at once as it's emptied; written back to what its host
    /// has, clean.
    pub fn typed(&mut self, io: &mut impl Io, sent: Option<&str>) {
        self.stop(io);
        if io.paused() || !self.open {
            return;
        }
        let text = io.read();
        let hd = &mut self.hd;
        hd.failed = false;
        hd.tries = 0;
        if !text.trim().is_empty() {
            hd.sent = None;
            hd.typed_in = hd.epoch;
        } else if let Some(id) = sent.filter(|id| hd.sent.as_ref().is_none_or(|(s, _)| s != id)) {
            // (emptied by a send: the next epoch's, and nothing from before it written back)
            hd.sent = Some((id.to_owned(), hd.epoch));
            hd.epoch += 1;
            hd.base.clear();
            hd.typed_in = hd.epoch;
        } else {
            hd.typed_in = hd.epoch;
        }
        if hd.text.as_deref() == Some(text.as_str()) && hd.sent.is_none() {
            hd.dirty = false;
            return self.release_held(io);
        }
        hd.dirty = true;
        if !io.hosted() {
            return;
        }
        // (emptied: on the next turn, so text put in its place at once goes instead)
        self.timer = true;
        io.timer(Some(if text.trim().is_empty() { 0 } else { SAVE_MS }));
    }

    /// The save after typing stopped, due.
    pub fn due(&mut self, io: &mut impl Io) {
        self.timer = false;
        self.save(io);
    }

    /// (the box being left) Dirty typing saved to its host now; whether it's still dirty.
    pub fn flush(&mut self, io: &mut impl Io) -> bool {
        self.stop(io);
        if !self.open || io.paused() {
            return false;
        }
        if self.hd.dirty && io.hosted() {
            self.save(io);
        }
        self.hd.dirty
    }

    /// The box closed: its saves' answers no longer change it.
    pub fn close(&mut self, io: &mut impl Io) {
        self.stop(io);
        self.open = false;
        self.generation += 1;
    }

    fn save(&mut self, io: &mut impl Io) {
        self.stop(io);
        if !io.hosted() {
            return;
        }
        let text = io.read();
        let hd = &mut self.hd;
        hd.text = Some(text.clone());
        hd.failed = false;
        hd.flight += 1;
        let sent = if text.trim().is_empty() {
            hd.sent.clone()
        } else {
            None
        };
        let (session, ask) = if self.field == "ask" {
            (None, Some(self.key.clone()))
        } else {
            (Some(self.key.clone()), None)
        };
        let message = DraftSave {
            op: DraftSaveOp::Value,
            req: None,
            trace: None,
            session,
            ask,
            text: text.clone(),
            epoch: sent.as_ref().map_or(hd.typed_in, |(_, epoch)| *epoch).into(),
            sent: sent.as_ref().map(|(id, _)| Some(id.clone())),
            head: Some(Some(self.head.clone())),
        };
        let flight = Flight {
            generation: self.generation,
            text,
            sent,
        };
        io.save(message, flight);
    }

    /// A save's answer: `Ok(DraftSaved)`, or `Err(WireError)` (a refusal), or `None` (not given to its host).
    pub fn done(&mut self, io: &mut impl Io, flight: Flight, reply: Option<&SaveReply>) {
        if flight.generation != self.generation {
            return;
        }
        let hd = &mut self.hd;
        hd.flight = hd.flight.saturating_sub(1);
        let took = matches!(reply, Some(Ok(_)));
        let draft = match reply {
            Some(Ok(saved)) => Some(Draft::from_wire(&saved.draft)),
            Some(Err(err)) => err.draft.as_ref().map(Draft::from_wire),
            None => None,
        };
        let stale = matches!(reply, Some(Err(err)) if err.code == Some(ErrorCode::StaleDraft))
            && draft.is_some();
        let again = took
            && flight.sent.is_some()
            && draft
                .as_ref()
                .is_some_and(|d| d.head.as_deref() != Some(self.head.as_str()));
        if took && !again {
            if let Some(d) = &draft {
                hd.rev = hd.rev.max(d.rev);
                if d.epoch >= hd.epoch {
                    hd.epoch = d.epoch;
                    hd.base = d.text.clone();
                }
            }
        }
        if (took || stale) && flight.sent.is_some() && hd.sent == flight.sent {
            hd.sent = None;
        }
        let same = io.read() == flight.text;
        let settled = |hd: &State, timer: bool| hd.flight == 0 && !timer && same;
        if again {
            if settled(hd, self.timer) {
                hd.dirty = false;
            }
            return self.came(io, draft);
        }
        if stale {
            let d = draft.expect("a stale save's draft");
            if d.epoch >= hd.epoch && d.rev >= hd.rev {
                self.rebase(io, d);
            }
            return;
        }
        if !took {
            // (not kept there: still dirty, this box's, and held against others'; invalid (too long) stays so)
            hd.text = None;
            let invalid =
                matches!(reply, Some(Err(err)) if err.code == Some(ErrorCode::InvalidDataType));
            if settled(hd, self.timer) && !invalid {
                hd.failed = true;
                self.retry_save(io, flight.text);
            }
            return;
        }
        hd.tries = 0;
        if settled(hd, self.timer) {
            hd.dirty = false;
            self.release_held(io);
        }
    }

    fn retry_save(&mut self, io: &mut impl Io, text: String) {
        if self.hd.tries >= RETRIES || self.retry {
            return;
        }
        self.retry = true;
        self.hd.retrying = Some(text);
        io.retry(Some(RETRY_MS << self.hd.tries));
        self.hd.tries += 1;
    }

    /// A save made again, due (unless the box changed, another's write came or the box was left meanwhile).
    pub fn retry_due(&mut self, io: &mut impl Io) {
        self.retry = false;
        let hd = &mut self.hd;
        let same = hd.retrying.take().is_some_and(|text| io.read() == text);
        if self.open && hd.failed && hd.flight == 0 && !self.timer && same {
            self.save(io);
        }
    }

    fn release_held(&mut self, io: &mut impl Io) {
        let hd = &mut self.hd;
        if hd.held.is_some() && hd.flight == 0 && !hd.dirty && !self.timer {
            let held = hd.held.take();
            self.came(io, held);
        }
    }

    /// Its host's draft (another head's write, or as it's attached again) in the box, unless it's from before a
    /// send this box knows of. One of a later epoch than this box's typing: its own typing kept, and only that
    /// (rebase); else held while this box is dirty or saving.
    pub fn came(&mut self, io: &mut impl Io, draft: Option<Draft>) {
        let Some(d) = draft else { return };
        let hd = &mut self.hd;
        if !self.open || d.epoch < hd.epoch || d.rev <= hd.rev {
            return;
        }
        if d.head.as_deref() == Some(self.head.as_str()) {
            hd.rev = d.rev;
            hd.epoch = d.epoch;
            return;
        }
        let busy = hd.dirty || self.timer;
        if d.epoch > hd.typed_in && busy && !io.paused() {
            return self.rebase(io, d);
        }
        if hd.flight > 0 || busy || io.paused() {
            if hd.held.as_ref().is_none_or(|h| d.rev > h.rev) {
                hd.held = Some(d);
            }
            return;
        }
        hd.rev = hd.rev.max(d.rev);
        hd.epoch = d.epoch;
        hd.base = d.text.clone();
        hd.typed_in = d.epoch;
        self.put_text(io, &d.text);
    }

    fn rebase(&mut self, io: &mut impl Io, d: Draft) {
        let keep = after_send(&self.hd.base, &io.read(), &d.text);
        self.stop(io);
        let hd = &mut self.hd;
        hd.rev = hd.rev.max(d.rev);
        hd.epoch = d.epoch;
        hd.base = d.text.clone();
        hd.typed_in = d.epoch;
        hd.text = Some(d.text.clone());
        hd.held = None;
        hd.failed = false;
        hd.tries = 0;
        if io.read() != keep {
            let end = keep.chars().count();
            io.put(&keep, Some([end, end]));
        }
        hd.dirty = keep != d.text;
        if hd.dirty && io.hosted() {
            self.timer = true;
            io.timer(Some(SAVE_MS));
        }
    }
}

/// Where offset `at` (in chars) in old is in new, the change between them the part neither's start nor end shares.
pub fn moved_offset(old: &str, new: &str, at: usize) -> usize {
    let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let (start, end) = shared(&old, &new);
    if at <= start {
        at
    } else if at >= old.len() - end {
        (at + new.len()).saturating_sub(old.len())
    } else {
        new.len() - end
    }
}

/// (the box written in from base, its host's draft then, as typed; its draft emptied by a send since, now what it
/// has) What the box keeps: now, and what was typed here into base, not base's own text, sent.
pub fn after_send(base: &str, typed: &str, now: &str) -> String {
    let mine = if base.is_empty() {
        typed.to_owned()
    } else {
        let (b, t): (Vec<char>, Vec<char>) = (base.chars().collect(), typed.chars().collect());
        let (start, end) = shared(&b, &t);
        t[start..t.len() - end]
            .iter()
            .collect::<String>()
            .trim()
            .to_owned()
    };
    [now, mine.as_str()]
        .into_iter()
        .filter(|p| !p.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n\n")
}

/// How many chars a and b share at their start, and then at their end.
fn shared(a: &[char], b: &[char]) -> (usize, usize) {
    let most = a.len().min(b.len());
    let start = (0..most).take_while(|&i| a[i] == b[i]).count();
    let end = (0..most - start)
        .take_while(|&i| a[a.len() - 1 - i] == b[b.len() - 1 - i])
        .count();
    (start, end)
}

/// Text put in a chat's box from outside it (what was written in a chat this one takes the place of), as typed there.
pub fn put_msg(session: &str, text: &str) -> DraftSave {
    DraftSave {
        op: DraftSaveOp::Value,
        req: None,
        trace: None,
        session: Some(session.to_owned()),
        ask: None,
        text: text.to_owned(),
        epoch: 0.into(),
        sent: None,
        head: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Editor {
        text: String,
        flight: Option<Flight>,
        retry_ms: Option<u32>,
    }

    impl Io for Editor {
        fn read(&self) -> String { self.text.clone() }
        fn caret(&self) -> [usize; 2] { [self.text.chars().count(); 2] }
        fn put(&mut self, text: &str, _: Option<[usize; 2]>) { self.text = text.to_owned(); }
        fn hosted(&self) -> bool { true }
        fn save(&mut self, message: DraftSave, flight: Flight) {
            assert_eq!(message.session.as_deref(), Some("chat"));
            assert_eq!(flight.text, self.text);
            assert_eq!(message.text, self.text);
            assert!(self.flight.replace(flight).is_none());
        }
        fn timer(&mut self, _: Option<u32>) {}
        fn retry(&mut self, ms: Option<u32>) { self.retry_ms = ms; }
    }

    fn writing(text: String) -> (BoxDraft, Editor) {
        let mut draft = BoxDraft::new("session", "chat");
        let mut editor = Editor::default();
        draft.open(&mut editor, None, false, 0, "");
        editor.text = text;
        draft.typed(&mut editor, None);
        draft.due(&mut editor);
        (draft, editor)
    }

    fn remote() -> Option<Draft> {
        Some(Draft { rev: 1, text: "elsewhere".into(), ..Draft::default() })
    }

    #[test]
    fn unsaved_restart_edits_survive_an_old_host_copy_including_a_clear() {
        for text in ["updated", ""] {
            let mut editor = Editor::default();
            let mut old = BoxDraft::new("session", "chat");
            old.open(&mut editor, remote(), false, 0, "");
            editor.text = text.to_string();
            old.typed(&mut editor, None);
            let (epoch, base) = old.pending_restart().unwrap();
            let mut new = BoxDraft::new("session", "chat");
            new.open(&mut editor, remote(), true, epoch, &base);
            assert_eq!(editor.text, text);
            assert_eq!(editor.flight.unwrap().text, text);
        }
    }

    #[test]
    fn lost_saves_retry_three_times_without_overwriting_local_typing() {
        let (mut draft, mut editor) = writing("local".into());
        for delay in [1000, 2000, 4000] {
            let flight = editor.flight.take().unwrap();
            draft.done(&mut editor, flight, None);
            draft.came(&mut editor, remote());
            assert!(draft.dirty());
            assert_eq!(editor.text, "local");
            assert_eq!(editor.retry_ms.take(), Some(delay));
            draft.retry_due(&mut editor);
        }
        let flight = editor.flight.take().unwrap();
        draft.done(&mut editor, flight, None);
        assert!(editor.retry_ms.is_none());
        assert!(draft.dirty());
        assert_eq!(editor.text, "local");
    }

    #[test]
    fn rejected_oversized_typing_stays_local_until_edited() {
        let text = "é".repeat(200_001);
        let (mut draft, mut editor) = writing(text.clone());
        let flight = editor.flight.take().unwrap();
        let reply = Err(serde_json::from_value(serde_json::json!({
            "op":"error", "error":"too long", "code":ErrorCode::InvalidDataType
        })).unwrap());
        draft.done(&mut editor, flight, Some(&reply));
        draft.came(&mut editor, remote());
        assert_eq!(editor.text, text);
        assert!(draft.dirty());
        assert!(editor.retry_ms.is_none());
        editor.text = "short".into();
        draft.typed(&mut editor, None);
        draft.due(&mut editor);
        assert_eq!(editor.flight.unwrap().text, "short");
    }
}
