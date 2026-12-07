//! A box's draft kept by its host (boxdraft.BoxDraft): a chat's box (draft_save's session) or an Inbox ask's (its
//! ask), the same on every head that shows it, on any machine. Without I/O: each call says what to do (`Do`): a save
//! to send, text to put in the box, a timer to set; the frontend does it and calls back (`saved`, `fire`).
//!
//! What's written here and its host hasn't taken yet is dirty: typed, pasted or put back by hand, till its host answers
//! a save of that very text. Saved SAVE_MS after typing stops (`typed`), at once as the box is emptied and as it's left
//! (`flush`); another head's save comes as draft_changed (`came`). The last write wins: one that comes while this box
//! is dirty or has a save on its way is held, and put in once it's neither. Typing its host never took is never
//! replaced by another's write: a save refused as too long (DRAFT_CHARS_MAX) stays this box's and isn't made again;
//! one that couldn't be given is made again 1 s later, twice as long each time, three times. Each send that empties
//! the box is one of its own (its id): its save empties its host's draft and starts the next epoch; nothing written
//! before a send comes back (stale_draft), and typing from before another head's send keeps only what was typed here.

use serde_json::{Value, json};

use super::text::moved_offset;

pub const SAVE_MS: u64 = 400;
pub const RETRY_MS: u64 = 1000;
pub const RETRIES: u32 = 3;
const STALE: &str = "stale_draft";
const INVALID: &str = "invalid_data_type";

/// What the box is, as the draft reads and writes it.
pub trait DraftBox {
    /// What's written, as markdown (its bullets back to -).
    fn read(&self) -> String;
    /// What's written as it is in the box.
    fn text(&self) -> String;
    /// The caret and the selection's other end.
    fn caret(&self) -> (usize, usize);
    /// text put in the box, not counted as typed; the caret where given.
    fn put(&mut self, text: &str, caret: Option<(usize, usize)>);
    /// Typing that isn't the box's own (a chat's revert pending).
    fn paused(&self) -> bool {
        false
    }
}

/// What the frontend does for the draft.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    /// draft_save sent to the box's host; its reply given to `saved` with the ticket.
    Save { message: Value, ticket: Ticket },
    /// `fire(id)` called after ms.
    Timer { id: u64, ms: u64 },
}

/// What a save was, for its reply.
#[derive(Clone, Debug, PartialEq)]
pub struct Ticket {
    open: u64,
    key: String,
    text: String,
    sent: Option<(String, i64)>,
}

impl Ticket {
    /// The key the save was for (a chat left meanwhile: its kept draft clean once taken).
    pub fn key(&self) -> &str {
        &self.key
    }

    pub fn text(&self) -> &str {
        &self.text
    }
}

#[derive(Clone, Debug, Default)]
struct Hd {
    key: Option<String>,
    rev: i64,
    text: Option<String>,
    flight: u32,
    held: Option<Value>,
    dirty: bool,
    failed: bool,
    tries: u32,
    epoch: i64,
    base: String,
    typed_in: i64,
    sent: Option<(String, i64)>,
}

/// One box's draft as its host keeps it.
pub struct BoxDraft {
    field: &'static str,
    head: String,
    hd: Hd,
    /// Which opening of the box hd is (a save's reply after it's been left is told apart).
    open: u64,
    timer: Option<u64>,
    retry: Option<(u64, String)>,
    ids: u64,
    /// The box's host takes saves now (a host's chat, listed, there, this head let write it).
    hosted: bool,
}

/// What `saved` found of a save made after the box was left: its key's kept draft is clean if it was this text.
pub type Left = Option<(String, String)>;

fn int(value: &Value) -> i64 {
    value.as_i64().unwrap_or(0)
}

/// (the box written in from base, its host's draft then, as typed; emptied by a send since, now what it has) What it
/// keeps: now, and what was typed into base, not base's own text (boxdraft.after_send).
pub fn after_send(base: &str, typed: &str, now: &str) -> String {
    let (b, t): (Vec<char>, Vec<char>) = (base.chars().collect(), typed.chars().collect());
    let most = b.len().min(t.len());
    let mut start = 0;
    while start < most && b[start] == t[start] {
        start += 1;
    }
    let mut end = 0;
    while end < most - start && b[b.len() - 1 - end] == t[t.len() - 1 - end] {
        end += 1;
    }
    let mine: String = if base.is_empty() {
        typed.to_owned()
    } else {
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

impl BoxDraft {
    /// field: what its draft_save names it by ("session", "ask").
    pub fn new(field: &'static str) -> Self {
        Self {
            field,
            head: uuid::Uuid::new_v4().to_string(),
            hd: Hd::default(),
            open: 0,
            timer: None,
            retry: None,
            ids: 0,
            hosted: false,
        }
    }

    /// This box, as its saves say it (draft_save's head).
    pub fn head(&self) -> &str {
        &self.head
    }

    /// The key the box is open for.
    pub fn key(&self) -> Option<&str> {
        self.hd.key.as_deref()
    }

    /// Whether what's in the box was typed here and its host hasn't taken it.
    pub fn dirty(&self) -> bool {
        self.hd.dirty
    }

    /// The epoch the box's text was written in, and what its host had as its typing began (kept with a left draft).
    pub fn typed_from(&self) -> (i64, String) {
        (self.hd.typed_in, self.hd.base.clone())
    }

    fn id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    fn stop(&mut self) {
        self.timer = None;
        self.retry = None;
    }

    /// The save waiting for typing to stop, and one to be made again, not made.
    pub fn stop_all(&mut self) {
        self.stop();
    }

    /// The box just shown for key (None: no host keeps it, a new chat), d its host's draft (ChatDraft) or null; dirty:
    /// what's in it was typed here in epoch, from base, and its host hasn't taken it. Its host's draft in the box,
    /// unless what's here is dirty: that's saved instead (boxdraft.BoxDraft.open).
    pub fn open(
        &mut self,
        key: Option<&str>,
        hosted: bool,
        d: Option<&Value>,
        dirty: bool,
        epoch: i64,
        base: &str,
        boxed: &mut dyn DraftBox,
    ) -> Vec<Do> {
        self.stop();
        self.open += 1;
        self.hosted = hosted && key.is_some();
        self.hd = Hd {
            key: key.map(str::to_owned),
            dirty,
            ..Hd::default()
        };
        if !self.hosted {
            return vec![];
        }
        let Some(d) = d.filter(|d| d.is_object()) else {
            if !boxed.read().trim().is_empty() {
                self.hd.dirty = true;
                return self.save(boxed);
            }
            return vec![];
        };
        let now = int(&d["epoch"]);
        let text = d["text"].as_str().unwrap_or("").to_owned();
        self.hd.rev = int(&d["rev"]);
        self.hd.text = Some(text.clone());
        self.hd.epoch = now;
        self.hd.base = text.clone();
        self.hd.typed_in = now;
        if dirty && epoch < now {
            let keep = after_send(base, &boxed.read(), &text);
            boxed.put(&keep, None);
        }
        if dirty && boxed.read() != text {
            return self.save(boxed);
        }
        self.hd.dirty = false;
        self.put_text(&text, boxed);
        vec![]
    }

    /// The box's host gone (or back: hosted): saves stop going, or what's been typed since it last took one is saved,
    /// else d, what it has, put in if it's had a write since (reattached).
    pub fn reattached(
        &mut self,
        hosted: bool,
        d: Option<&Value>,
        boxed: &mut dyn DraftBox,
    ) -> Vec<Do> {
        self.hosted = hosted && self.hd.key.is_some();
        if !self.hosted {
            return vec![];
        }
        if self.hd.dirty {
            return self.save(boxed);
        }
        d.map(|d| self.came(d, boxed)).unwrap_or_default()
    }

    /// text in the box, the caret carried over the change, unless that's what's there.
    fn put_text(&mut self, text: &str, boxed: &mut dyn DraftBox) {
        self.hd.text = Some(text.to_owned());
        if boxed.read() != text {
            let old = boxed.text();
            let (a, b) = boxed.caret();
            boxed.put(
                text,
                Some((moved_offset(&old, text, a), moved_offset(&old, text, b))),
            );
        }
    }

    /// The box's text changed by hand (send: the id of the send that emptied it, if one did): dirty, saved SAVE_MS
    /// after typing stops, at once as it's emptied; clean if it's back to what its host has.
    pub fn typed(&mut self, send: Option<&str>, boxed: &mut dyn DraftBox) -> Vec<Do> {
        self.stop();
        if boxed.paused() || self.hd.key.is_none() {
            return vec![];
        }
        let text = boxed.read();
        let hd = &mut self.hd;
        hd.failed = false;
        hd.tries = 0;
        if !text.trim().is_empty() {
            hd.sent = None;
            hd.typed_in = hd.epoch;
        } else if let Some(send) = send.filter(|s| hd.sent.as_ref().is_none_or(|(id, _)| id != s)) {
            hd.sent = Some((send.to_owned(), hd.epoch));
            hd.epoch += 1;
            hd.base.clear();
            hd.typed_in = hd.epoch;
        } else {
            hd.typed_in = hd.epoch;
        }
        if hd.text.as_deref() == Some(text.as_str()) && hd.sent.is_none() {
            hd.dirty = false;
            return self.release_held(boxed);
        }
        self.hd.dirty = true;
        if !self.hosted {
            return vec![];
        }
        let id = self.id();
        self.timer = Some(id);
        vec![Do::Timer {
            id,
            ms: if text.trim().is_empty() { 0 } else { SAVE_MS },
        }]
    }

    /// A timer set by a Do::Timer gone off.
    pub fn fire(&mut self, id: u64, boxed: &mut dyn DraftBox) -> Vec<Do> {
        if self.timer == Some(id) {
            self.timer = None;
            return self.save(boxed);
        }
        if let Some((_, text)) = self.retry.take_if(|(r, _)| *r == id) {
            let hd = &self.hd;
            if hd.failed && hd.flight == 0 && self.timer.is_none() && boxed.read() == text {
                return self.save(boxed);
            }
        }
        vec![]
    }

    /// The box being left (or the app quitting): dirty typing saved now. Whether it's still dirty, and the save.
    pub fn flush(&mut self, boxed: &mut dyn DraftBox) -> (bool, Vec<Do>) {
        self.stop();
        if self.hd.key.is_none() || boxed.paused() {
            return (false, vec![]);
        }
        let saves = if self.hd.dirty && self.hosted {
            self.save(boxed)
        } else {
            vec![]
        };
        (self.hd.dirty, saves)
    }

    /// The box's text saved to its host (draft_save).
    pub fn save(&mut self, boxed: &mut dyn DraftBox) -> Vec<Do> {
        self.stop();
        let Some(key) = self.hd.key.clone().filter(|_| self.hosted) else {
            return vec![];
        };
        let text = boxed.read();
        let hd = &mut self.hd;
        hd.text = Some(text.clone());
        hd.failed = false;
        hd.flight += 1;
        let sent = if text.trim().is_empty() {
            hd.sent.clone()
        } else {
            None
        };
        let mut message = json!({
            "op": "draft_save", self.field: key, "text": text, "head": self.head,
            "epoch": sent.as_ref().map_or(hd.typed_in, |s| s.1),
        });
        if let Some((id, _)) = &sent {
            message["sent"] = json!(id);
        }
        vec![Do::Save {
            message,
            ticket: Ticket {
                open: self.open,
                key,
                text,
                sent,
            },
        }]
    }

    /// A save's reply (draft_saved, or an error; a dropped connection: Value::Null). Left: the box was left since, and
    /// its host took the save: (key, text) to mark clean.
    pub fn saved(
        &mut self,
        ticket: Ticket,
        reply: &Value,
        boxed: &mut dyn DraftBox,
    ) -> (Left, Vec<Do>) {
        let mine = ticket.open == self.open;
        let took = reply["op"] == "draft_saved";
        let stale = reply["code"] == STALE && reply["draft"].is_object();
        let again =
            took && ticket.sent.is_some() && reply["draft"]["head"].as_str() != Some(&self.head);
        if !mine {
            return (took.then(|| (ticket.key, ticket.text)), vec![]);
        }
        let hd = &mut self.hd;
        hd.flight = hd.flight.saturating_sub(1);
        if took && !again {
            let d = &reply["draft"];
            hd.rev = hd.rev.max(int(&d["rev"]));
            if int(&d["epoch"]) >= hd.epoch {
                hd.epoch = int(&d["epoch"]);
                hd.base = d["text"].as_str().unwrap_or("").to_owned();
            }
        }
        if (took || stale) && ticket.sent.is_some() && hd.sent == ticket.sent {
            hd.sent = None;
        }
        if again {
            if hd.flight == 0 && self.timer.is_none() && boxed.read() == ticket.text {
                self.hd.dirty = false;
            }
            let d = reply["draft"].clone();
            return (None, self.came(&d, boxed));
        }
        if stale {
            let d = &reply["draft"];
            if int(&d["epoch"]) >= hd.epoch && int(&d["rev"]) >= hd.rev {
                let d = d.clone();
                return (None, self.rebase(&d, boxed));
            }
            return (None, vec![]);
        }
        if !took {
            hd.text = None;
            if hd.flight == 0
                && self.timer.is_none()
                && boxed.read() == ticket.text
                && reply["code"] != INVALID
            {
                hd.failed = true;
                return (None, self.retry_save(ticket.text));
            }
            return (None, vec![]);
        }
        hd.tries = 0;
        if hd.flight == 0 && self.timer.is_none() && boxed.read() == ticket.text {
            hd.dirty = false;
            return (None, self.release_held(boxed));
        }
        (None, vec![])
    }

    fn retry_save(&mut self, text: String) -> Vec<Do> {
        if self.hd.tries >= RETRIES || self.retry.is_some() {
            return vec![];
        }
        let id = self.id();
        self.retry = Some((id, text));
        let ms = RETRY_MS << self.hd.tries;
        self.hd.tries += 1;
        vec![Do::Timer { id, ms }]
    }

    /// Another head's write held while this box was dirty or saving, put in now it's neither.
    pub fn release_held(&mut self, boxed: &mut dyn DraftBox) -> Vec<Do> {
        let hd = &self.hd;
        if hd.held.is_some() && hd.flight == 0 && !hd.dirty && self.timer.is_none() {
            let held = self.hd.held.take().unwrap();
            return self.came(&held, boxed);
        }
        vec![]
    }

    /// Its host's draft (another head's write, draft_changed, or as it's attached again) in the box, unless it's from
    /// before a send this box knows of; one of a later epoch than this box's typing keeps only its typing (rebase);
    /// else held while this box is dirty or saving.
    pub fn came(&mut self, d: &Value, boxed: &mut dyn DraftBox) -> Vec<Do> {
        if !d.is_object() || self.hd.key.is_none() || int(&d["epoch"]) < self.hd.epoch {
            return vec![];
        }
        if int(&d["rev"]) <= self.hd.rev {
            return vec![];
        }
        let epoch = int(&d["epoch"]);
        if d["head"].as_str() == Some(&self.head) {
            self.hd.rev = int(&d["rev"]);
            self.hd.epoch = epoch;
            return vec![];
        }
        let busy = self.hd.dirty || self.timer.is_some();
        if epoch > self.hd.typed_in && busy && !boxed.paused() {
            return self.rebase(d, boxed);
        }
        if self.hd.flight > 0 || busy || boxed.paused() {
            if self
                .hd
                .held
                .as_ref()
                .is_none_or(|h| int(&d["rev"]) > int(&h["rev"]))
            {
                self.hd.held = Some(d.clone());
            }
            return vec![];
        }
        let text = d["text"].as_str().unwrap_or("").to_owned();
        self.hd.rev = self.hd.rev.max(int(&d["rev"]));
        self.hd.epoch = epoch;
        self.hd.base = text.clone();
        self.hd.typed_in = epoch;
        self.put_text(&text, boxed);
        vec![]
    }

    /// (d: of an epoch after this box's typing: a send emptied it since) The box: d's text and what was typed here;
    /// saved a moment later if that's more than d's.
    pub fn rebase(&mut self, d: &Value, boxed: &mut dyn DraftBox) -> Vec<Do> {
        let text = d["text"].as_str().unwrap_or("").to_owned();
        let keep = after_send(&self.hd.base, &boxed.read(), &text);
        self.stop();
        let epoch = int(&d["epoch"]);
        let hd = &mut self.hd;
        hd.rev = hd.rev.max(int(&d["rev"]));
        hd.epoch = epoch;
        hd.base = text.clone();
        hd.typed_in = epoch;
        hd.text = Some(text.clone());
        hd.held = None;
        hd.failed = false;
        hd.tries = 0;
        if boxed.read() != keep {
            let at = super::text::chars(&keep);
            boxed.put(&keep, Some((at, at)));
        }
        self.hd.dirty = keep != text;
        if self.hd.dirty && self.hosted {
            let id = self.id();
            self.timer = Some(id);
            return vec![Do::Timer { id, ms: SAVE_MS }];
        }
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Default)]
    struct Box1 {
        text: String,
    }

    impl DraftBox for Box1 {
        fn read(&self) -> String {
            self.text.clone()
        }
        fn text(&self) -> String {
            self.text.clone()
        }
        fn caret(&self) -> (usize, usize) {
            (0, 0)
        }
        fn put(&mut self, text: &str, _: Option<(usize, usize)>) {
            self.text = text.to_owned();
        }
    }

    fn draft(text: &str, rev: i64, epoch: i64, head: &str) -> Value {
        json!({"text": text, "rev": rev, "epoch": epoch, "head": head})
    }

    fn save_of(dos: Vec<Do>) -> (Value, Ticket) {
        match dos.into_iter().next() {
            Some(Do::Save { message, ticket }) => (message, ticket),
            other => panic!("no save: {other:?}"),
        }
    }

    #[test]
    fn opens_with_its_hosts_draft_and_saves_typing() {
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        assert!(
            d.open(
                Some("s"),
                true,
                Some(&draft("hello", 3, 0, "x")),
                false,
                0,
                "",
                &mut b
            )
            .is_empty()
        );
        assert_eq!(b.text, "hello");
        b.text = "hello there".into();
        let dos = d.typed(None, &mut b);
        let Do::Timer { id, ms } = dos[0] else {
            panic!()
        };
        assert_eq!(ms, SAVE_MS);
        let (message, ticket) = save_of(d.fire(id, &mut b));
        assert_eq!(message["text"], "hello there");
        assert_eq!(message["head"], d.head());
        let reply = json!({"op": "draft_saved", "draft": draft("hello there", 4, 0, d.head())});
        d.saved(ticket, &reply, &mut b);
        assert!(!d.dirty());
    }

    #[test]
    fn anothers_edit_held_while_dirty_then_put_in() {
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        d.open(
            Some("s"),
            true,
            Some(&draft("a", 1, 0, "x")),
            false,
            0,
            "",
            &mut b,
        );
        b.text = "ab".into();
        let Do::Timer { id, .. } = d.typed(None, &mut b)[0] else {
            panic!()
        };
        d.came(&draft("other", 2, 0, "y"), &mut b);
        assert_eq!(b.text, "ab"); // (held: this box's typing isn't taken yet)
        let (_, ticket) = save_of(d.fire(id, &mut b));
        let reply = json!({"op": "draft_saved", "draft": draft("ab", 3, 0, d.head())});
        d.saved(ticket, &reply, &mut b);
        // (its own save came after the held one: the held one's older, dropped)
        assert_eq!(b.text, "ab");
        d.came(&draft("newer", 4, 0, "y"), &mut b);
        assert_eq!(b.text, "newer");
    }

    #[test]
    fn a_lost_save_retried_1_2_4_seconds_and_never_replaced() {
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        d.open(
            Some("s"),
            true,
            Some(&draft("", 1, 0, "x")),
            false,
            0,
            "",
            &mut b,
        );
        b.text = "mine".into();
        let Do::Timer { id, .. } = d.typed(None, &mut b)[0] else {
            panic!()
        };
        let (_, ticket) = save_of(d.fire(id, &mut b));
        let mut waits = vec![];
        let mut ticket = ticket;
        for _ in 0..3 {
            let dos = d.saved(ticket, &Value::Null, &mut b).1;
            let Do::Timer { id, ms } = dos[0] else {
                panic!()
            };
            waits.push(ms);
            d.came(&draft("theirs", 9, 0, "y"), &mut b);
            assert_eq!(b.text, "mine");
            ticket = save_of(d.fire(id, &mut b)).1;
        }
        assert_eq!(waits, [1000, 2000, 4000]);
        assert!(d.saved(ticket, &Value::Null, &mut b).1.is_empty());
        assert!(d.dirty());
    }

    #[test]
    fn too_long_stays_this_heads_and_is_not_saved_again() {
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        d.open(Some("s"), true, None, false, 0, "", &mut b);
        b.text = "x".repeat(10);
        let Do::Timer { id, .. } = d.typed(None, &mut b)[0] else {
            panic!()
        };
        let (_, ticket) = save_of(d.fire(id, &mut b));
        let refused = json!({"op": "error", "code": INVALID});
        assert!(d.saved(ticket, &refused, &mut b).1.is_empty());
        d.came(&draft("theirs", 9, 0, "y"), &mut b);
        assert_eq!(b.text, "x".repeat(10));
    }

    #[test]
    fn a_send_empties_it_once_and_what_was_sent_never_comes_back() {
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        d.open(
            Some("s"),
            true,
            Some(&draft("hi", 1, 0, "x")),
            false,
            0,
            "",
            &mut b,
        );
        b.text.clear();
        let Do::Timer { id, ms } = d.typed(Some("send-1"), &mut b)[0] else {
            panic!()
        };
        assert_eq!(ms, 0);
        let (message, ticket) = save_of(d.fire(id, &mut b));
        assert_eq!(message["sent"], "send-1");
        assert_eq!(message["epoch"], 0);
        d.saved(
            ticket,
            &json!({"op": "draft_saved", "draft": draft("", 2, 1, d.head())}),
            &mut b,
        );
        // (another head's write from before the send: dropped)
        d.came(&draft("hi", 3, 0, "y"), &mut b);
        assert_eq!(b.text, "");
    }

    #[test]
    fn typing_from_before_anothers_send_keeps_only_its_own() {
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        d.open(
            Some("s"),
            true,
            Some(&draft("sent text", 1, 0, "x")),
            false,
            0,
            "",
            &mut b,
        );
        b.text = "sent text more".into();
        d.typed(None, &mut b);
        d.came(&draft("", 2, 1, "y"), &mut b);
        assert_eq!(b.text, "more");
    }

    #[test]
    fn a_dirty_copy_reopened_is_saved_over_its_hosts() {
        let mut b = Box1 {
            text: "kept".into(),
        };
        let mut d = BoxDraft::new("session");
        let dos = d.open(
            Some("s"),
            true,
            Some(&draft("old", 1, 0, "x")),
            true,
            0,
            "old",
            &mut b,
        );
        assert_eq!(save_of(dos).0["text"], "kept");
        // (clean: its host's in the box at once, as after a restart)
        let mut b = Box1::default();
        let mut d = BoxDraft::new("session");
        d.open(
            Some("s"),
            true,
            Some(&draft("host's", 1, 0, "x")),
            false,
            0,
            "",
            &mut b,
        );
        assert_eq!(b.text, "host's");
    }
}
