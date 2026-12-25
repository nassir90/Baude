//! Messages on their way out of a box, whichever way they were sent (typed, dictated, spoken in a call): out of the box
//! and shown as said from the moment they're sent. Each place they go to has a line of its own, one message at a time
//! and in order, so one whose last words are still being recognised holds back what's written after it. Each is given
//! to be sent once (Outbox::next); only a refused one comes back, to its box.

use std::time::{Duration, Instant};

use uuid::Uuid;

use crate::state::HostItem;

/// Where a message goes.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum To {
    Chat(HostItem),
    /// The chat being started with it: Outbox::started says which it became.
    New,
    Meta,
    /// An ask in the Inbox (its host, its id): a reply.
    Ask(HostItem),
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Stage {
    /// Its last words still being recognised.
    Hearing,
    /// Whole, waiting its turn.
    Ready,
    /// Given to its host, not answered yet.
    Going,
    /// Its host has it: shown till the chat's own transcript does.
    Gone(Instant),
}

/// How long one its host has is shown for want of its chat's transcript having it.
const SHOWN: Duration = Duration::from_secs(30);

/// with: what the head keeps with it (its attachments, the box it's from).
pub struct Message<T> {
    /// The id it's sent with, its own from the start: what its transcript, or its chat's queue, has it by.
    pub id: String,
    pub to: To,
    pub text: String,
    /// The queue jumped, if its chat's at a turn.
    pub now: bool,
    /// Sent while another was on its way to the same place: queued behind the turn that one begins.
    pub behind: bool,
    /// Given to its host by this app before it restarted, and not answered for (Outbox::again).
    pub again: bool,
    /// Given to its host for its chat's queue: sent again there, not as an ordinary one.
    pub queued: bool,
    /// How long its chat's transcript was as it was first given to its host (Network::length).
    pub after: Option<u64>,
    pub at: Instant,
    stage: Stage,
    pub with: T,
}

impl<T> Message<T> {
    pub fn hearing(&self) -> bool {
        self.stage == Stage::Hearing
    }

    /// Taken back while its last words were still coming, now they're in.
    pub fn settled(self, text: String) -> Self {
        Self { text, stage: Stage::Ready, ..self }
    }

    /// Its host has said it has it.
    pub fn arrived(&self) -> bool {
        matches!(self.stage, Stage::Gone(_))
    }

    /// Given to its host, which hasn't said whether it has it.
    pub fn going(&self) -> bool {
        self.stage == Stage::Going
    }

    /// Not given to its host yet: it can still be taken back.
    pub fn waiting(&self) -> bool {
        matches!(self.stage, Stage::Hearing | Stage::Ready)
    }
}

pub struct Outbox<T>(Vec<Message<T>>);

impl<T> Default for Outbox<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<T> Outbox<T> {
    /// A message sent: its id. hearing: its last words are still coming (heard, settle).
    pub fn add(&mut self, to: To, text: String, hearing: bool, now: bool, with: T) -> String {
        let id = Uuid::new_v4().to_string();
        let behind = self.busy(&to);
        let stage = if hearing { Stage::Hearing } else { Stage::Ready };
        self.0.push(Message { id: id.clone(), to, text, now, behind, again: false, queued: false, after: None, at: Instant::now(), stage, with });
        id
    }

    /// One given to its host before the app restarted, which hadn't said whether it has it: sent again, by the id it
    /// was sent with, so it's taken once (crate::resend).
    pub fn again(&mut self, id: String, to: To, text: String, queued: bool, after: Option<u64>, with: T) {
        let behind = self.busy(&to);
        self.0.push(Message { id, to, text, now: false, behind, again: true, queued, after, at: Instant::now(), stage: Stage::Ready, with });
    }

    pub fn get(&self, id: &str) -> Option<&Message<T>> {
        self.0.iter().find(|m| m.id == id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Message<T>> {
        self.0.iter_mut().find(|m| m.id == id)
    }

    /// Where each goes, and what's kept with it, to be put right (its chat's host known by another id).
    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut Message<T>> {
        self.0.iter_mut()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Message<T>> {
        self.0.iter()
    }

    /// Whether anything's still on its way there.
    pub fn busy(&self, to: &To) -> bool {
        self.0.iter().any(|m| m.to == *to && !matches!(m.stage, Stage::Gone(_)))
    }

    /// Its words so far, or (settle) all of them: nothing once they're settled, or it's been taken back.
    pub fn heard(&mut self, id: &str, text: String) {
        if let Some(m) = self.get_mut(id).filter(|m| m.hearing()) {
            m.text = text;
        }
    }

    pub fn settle(&mut self, id: &str, text: String) {
        if let Some(m) = self.get_mut(id).filter(|m| m.hearing()) {
            m.text = text;
            m.stage = Stage::Ready;
        }
    }

    /// The next message to send there, now its host's to answer for: none while one before it is still going, or
    /// still being recognised.
    pub fn next(&mut self, to: &To) -> Option<&Message<T>> {
        let m = self.0.iter_mut().find(|m| m.to == *to && !matches!(m.stage, Stage::Gone(_)))?;
        if m.stage != Stage::Ready {
            return None;
        }
        m.stage = Stage::Going;
        Some(m)
    }

    /// Its host has it.
    pub fn gone(&mut self, id: &str) {
        if let Some(m) = self.get_mut(id) {
            m.stage = Stage::Gone(Instant::now());
        }
    }

    /// Taken out: refused, taken back to be edited, or shown some other way from here.
    pub fn take(&mut self, id: &str) -> Option<Message<T>> {
        let at = self.0.iter().position(|m| m.id == id)?;
        Some(self.0.remove(at))
    }

    /// Everything its host hasn't said it has, the outbox let go of.
    pub fn into_unsent(self) -> impl Iterator<Item = Message<T>> {
        self.0.into_iter().filter(|m| !m.arrived())
    }

    /// A new chat's there: what was written for it (`its`) goes to it. One given to start it (Outbox::next) is its
    /// first message, still to be sent.
    pub fn started(&mut self, chat: &HostItem, its: impl Fn(&T) -> bool) {
        for m in self.0.iter_mut().filter(|m| m.to == To::New && its(&m.with)) {
            m.to = To::Chat(chat.clone());
            if m.stage == Stage::Going {
                m.stage = Stage::Ready;
            }
        }
    }

    /// A new chat couldn't be started: everything written for it, to be given back.
    pub fn not_started(&mut self, its: impl Fn(&T) -> bool) -> Vec<Message<T>> {
        self.0.extract_if(.., |m| m.to == To::New && its(&m.with)).collect()
    }

    /// Those its host has and its chat shows by itself (`shows`) let go of.
    pub fn shown(&mut self, shows: impl Fn(&Message<T>) -> bool) {
        self.0.retain(|m| match m.stage {
            Stage::Gone(at) => at.elapsed() < SHOWN && !shows(m),
            _ => true,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chat(id: &str) -> To {
        To::Chat(HostItem { host: "studio".into(), id: id.into() })
    }

    fn given(outbox: &mut Outbox<()>, to: &To) -> Option<String> {
        outbox.next(to).map(|m| m.text.clone())
    }

    #[test]
    fn a_message_still_being_heard_holds_its_line_and_no_other() {
        let mut outbox = Outbox::default();
        let first = outbox.add(chat("a"), "Fix the".into(), true, false, ());
        let second = outbox.add(chat("a"), "Then ship it.".into(), false, false, ());
        outbox.add(chat("b"), "Elsewhere.".into(), false, false, ());
        assert!(!outbox.get(&first).unwrap().behind && outbox.get(&second).unwrap().behind);
        assert_eq!(given(&mut outbox, &chat("a")), None);
        assert_eq!(given(&mut outbox, &chat("b")).as_deref(), Some("Elsewhere."));
        outbox.heard(&first, "Fix the build".into());
        assert_eq!(given(&mut outbox, &chat("a")), None);
        outbox.settle(&first, "Fix the build.".into());
        assert_eq!(given(&mut outbox, &chat("a")).as_deref(), Some("Fix the build."));
        // (given once; words that come after it's settled change nothing)
        outbox.settle(&first, "Fix the build. Again.".into());
        assert_eq!(given(&mut outbox, &chat("a")), None);
        outbox.gone(&first);
        assert_eq!(outbox.get(&first).unwrap().text, "Fix the build.");
        assert_eq!(given(&mut outbox, &chat("a")).as_deref(), Some("Then ship it."));
        assert_eq!(given(&mut outbox, &chat("a")), None);
    }

    #[test]
    fn a_refused_or_taken_back_message_lets_the_next_go() {
        let mut outbox = Outbox::default();
        let first = outbox.add(chat("a"), "one".into(), false, false, ());
        let second = outbox.add(chat("a"), "two".into(), true, false, ());
        outbox.add(chat("a"), "three".into(), false, false, ());
        assert!(given(&mut outbox, &chat("a")).is_some());
        assert_eq!(outbox.take(&first).unwrap().text, "one");
        assert_eq!(outbox.take(&second).unwrap().text, "two");
        // (its last words come too late: it was taken back)
        outbox.settle(&second, "two too".into());
        assert_eq!(given(&mut outbox, &chat("a")).as_deref(), Some("three"));
    }

    #[test]
    fn a_new_chat_takes_what_was_written_while_it_started() {
        let mut outbox = Outbox::default();
        outbox.add(To::New, "first".into(), false, false, ());
        assert_eq!(given(&mut outbox, &To::New).as_deref(), Some("first"));
        outbox.add(To::New, "second".into(), false, false, ());
        assert_eq!(given(&mut outbox, &To::New), None);
        let To::Chat(made) = chat("made") else { panic!() };
        outbox.started(&made, |_| true);
        assert_eq!(given(&mut outbox, &chat("made")).as_deref(), Some("first"));
        assert_eq!(given(&mut outbox, &chat("made")), None);
        // (refused: both given back, in order)
        outbox.add(To::New, "third".into(), true, false, ());
        assert_eq!(outbox.not_started(|_| true).iter().map(|m| m.text.as_str()).collect::<Vec<_>>(), ["third"]);
        assert!(outbox.busy(&chat("made")) && !outbox.busy(&To::New));
    }

    #[test]
    fn a_new_chat_takes_no_message_written_for_another() {
        let mut outbox = Outbox::default();
        outbox.add(To::New, "left".into(), false, false, 1);
        outbox.add(To::New, "right".into(), false, false, 2);
        let To::Chat(made) = chat("made") else { panic!() };
        outbox.started(&made, |page| *page == 2);
        assert_eq!(outbox.next(&chat("made")).unwrap().text, "right");
        assert_eq!(outbox.next(&To::New).unwrap().text, "left");
        assert!(outbox.not_started(|page| *page == 2).is_empty());
        // (as the app quits: all but what its host has)
        let id = outbox.iter().find(|m| m.text == "right").unwrap().id.clone();
        outbox.gone(&id);
        assert_eq!(outbox.into_unsent().map(|m| m.text).collect::<Vec<_>>(), ["left"]);
    }

    #[test]
    fn one_its_host_has_is_shown_till_its_chat_shows_it() {
        let mut outbox = Outbox::default();
        let id = outbox.add(chat("a"), "said".into(), false, false, ());
        outbox.shown(|_| true);
        assert!(given(&mut outbox, &chat("a")).is_some());
        outbox.shown(|_| true);
        outbox.gone(&id);
        assert!(!outbox.busy(&chat("a")));
        outbox.shown(|_| false);
        assert_eq!(outbox.iter().count(), 1);
        outbox.shown(|m| m.id == id);
        assert_eq!(outbox.iter().count(), 0);
    }
}
