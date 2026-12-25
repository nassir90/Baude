//! Meta's conversation as its page shows it, in Baude and in Record: opened at its newest, its transcript taken in only as
//! it grows, what's been read of it before staying the very same, so neither opening it nor a new message costs more
//! however long the conversation is.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    history::{self, ChatBlock, ChatHistory},
    network::Network,
    reader::{Came, Earlier, Reader, Reading},
    revert::Gone,
    state::HostItem,
};

/// What's been read of the chat Meta's in.
#[derive(Default)]
pub struct Conversation {
    reader: Option<Reader>,
}

/// What the page shows of it: its blocks, and your messages among them that can be reverted (the block, its uuid).
pub struct Shown {
    pub blocks: Vec<Arc<ChatBlock>>,
    pub own: BTreeMap<usize, String>,
}

/// How many rows, and replies among them, have come in front of what was shown.
#[derive(Debug, Default, PartialEq)]
pub struct InFront {
    pub rows: usize,
    pub replies: usize,
}

impl Shown {
    /// before: what was shown, and your messages in it, of which the first held then says where it is now; with none,
    /// the first row that's still there. Nothing was shown: all of it.
    pub fn in_front_of(&self, before: &[Arc<ChatBlock>], own: &BTreeMap<usize, String>) -> InFront {
        let now = own.iter().next().and_then(|(was, uuid)| Some((*was, *self.own.iter().find(|(_, now)| *now == uuid)?.0)));
        let now = now.or_else(|| if before.is_empty() { Some((0, self.blocks.len())) } else { history::still_there(before, &self.blocks, 0) });
        let Some((was, now)) = now else { return InFront::default() };
        let replies = |blocks: &[Arc<ChatBlock>]| blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::Reply(_))).count();
        InFront { rows: now.saturating_sub(was), replies: replies(&self.blocks[..now]).saturating_sub(replies(&before[..was.min(before.len())])) }
    }
}

impl Conversation {
    /// What came of the chat's transcript since it was last read taken in (all of it, another chat's than before), or to
    /// be read apart from the window first, and given back (come). said_of: what its user said, of a message as it was
    /// sent.
    pub fn read(&mut self, network: &Network, chat: &HostItem, said_of: fn(&str) -> String) -> Option<Reading> {
        if self.reader.as_ref().map(Reader::item) != Some(chat) {
            let mut reader = Reader::new(chat.clone(), Some(said_of));
            // (what was shown of another let go of)
            reader.again(false);
            self.reader = Some(reader);
        }
        match self.reader.as_mut()?.read(network) {
            Came::Apart(reading) => Some(reading),
            _ => None,
        }
    }

    pub fn come(&mut self, read: Reading) {
        if let Some(reader) = &mut self.reader {
            reader.come(read);
        }
    }

    /// Whether what's shown is to be made again: Some(true), an earlier page may have come in front.
    pub fn changed(&mut self) -> Option<bool> {
        self.reader.as_mut()?.changed()
    }

    /// What's shown to be made again, what's shown beside the transcript having changed.
    pub fn again(&mut self) {
        if let Some(reader) = &mut self.reader {
            reader.again(false);
        }
    }

    pub fn history(&self) -> Option<&ChatHistory> {
        self.reader.as_ref().map(Reader::history)
    }

    /// Whether what it opens with is still being read: what's shown then isn't what was said last.
    pub fn opening(&self) -> bool {
        self.reader.as_ref().is_some_and(Reader::opening)
    }

    /// Whether there's more of it before what's held.
    pub fn has_earlier(&self) -> bool {
        self.reader.as_ref().is_some_and(Reader::has_earlier)
    }

    /// The page before what's held, to be asked for (Reader::earlier).
    pub fn earlier(&mut self, network: &Network) -> Earlier {
        self.reader.as_mut().map_or(Earlier::Nothing, |reader| reader.earlier(network))
    }

    pub fn earlier_came(&mut self, item: &HostItem, came: bool) {
        if let Some(reader) = &mut self.reader {
            reader.earlier_came(item, came);
        }
    }

    /// Whether that message of yours is the first of the conversation. own: yours among what's shown.
    pub fn is_first(&self, own: &BTreeMap<usize, String>, uuid: &str) -> bool {
        !self.has_earlier() && own.values().next().is_some_and(|first| first == uuid)
    }

    /// As it's shown. first_said: what it was started with, shown before the rest till the transcript has it (then none).
    /// gone: what was taken back, left out while it's still in what's read (then none). before: what was shown last.
    /// folded: calls in a row as one block.
    pub fn shown(&self, first_said: &mut Option<String>, gone: &mut Option<Gone>, before: &[Arc<ChatBlock>], folded: bool) -> Shown {
        let mut blocks = self.reader.as_ref().map(|reader| reader.blocks().to_vec()).unwrap_or_default();
        // (that one itself: the next may be there before it)
        first_said.take_if(|first| blocks.iter().any(|b| matches!(b.as_ref(), ChatBlock::User(t) if t.trim_start().starts_with(first.trim()))));
        if let Some(first) = first_said.as_ref() {
            let same = before.first().filter(|b| matches!(b.as_ref(), ChatBlock::User(t) if t == first)).cloned();
            blocks.insert(0, same.unwrap_or_else(|| Arc::new(ChatBlock::User(first.clone()))));
        }
        if folded {
            blocks = history::grouped(&blocks, before);
        }
        // (none while the first's shown as said only: the transcript hasn't it, so they don't line up)
        let mut own = match first_said {
            None => self.history().map(|history| history.revert_targets(&BTreeMap::new(), &blocks)).unwrap_or_default(),
            Some(_) => BTreeMap::new(),
        };
        gone.take_if(|gone| !gone.leave_out(&mut blocks, &mut own));
        Shown { blocks, own }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{network::said_frame, state::Transcript};
    use serde_json::json;

    fn turn(transcript: &mut Transcript, n: usize) {
        transcript.push_live(said_frame(&format!("u{n}"), &format!("told: question {n}"), &[]));
        for k in 0..2 {
            transcript.push_live(json!({"type": "assistant", "uuid": format!("c{n}{k}"), "message": {"id": format!("c{n}{k}"), "role": "assistant",
                "content": [{"type": "tool_use", "id": format!("t{n}{k}"), "name": "Bash", "input": {"command": "ls"}}]}}));
            transcript.push_live(json!({"type": "user", "uuid": format!("r{n}{k}"), "message": {"role": "user",
                "content": [{"type": "tool_result", "tool_use_id": format!("t{n}{k}"), "content": "beds.md"}]}}));
        }
        transcript.push_live(json!({"type": "assistant", "uuid": format!("a{n}"), "message": {"id": format!("a{n}"), "role": "assistant",
            "content": [{"type": "text", "text": format!("answer {n}")}]}}));
        transcript.push_live(json!({"type": "result", "subtype": "success", "uuid": format!("e{n}"), "is_error": false}));
    }

    fn said_of(text: &str) -> String {
        text.trim_start_matches("told: ").to_owned()
    }

    fn read(talk: &mut Conversation, transcript: &Transcript) {
        let chat = HostItem { host: "studio".into(), id: "meta".into() };
        talk.reader.get_or_insert_with(|| Reader::new(chat, Some(said_of))).read_all(transcript);
    }

    #[test]
    fn a_new_message_leaves_what_was_there_the_very_same() {
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        (0..50).for_each(|n| turn(&mut transcript, n));
        read(&mut talk, &transcript);
        let mut before = talk.shown(&mut None, &mut None, &[], true).blocks;
        for n in 50..60 {
            turn(&mut transcript, n);
            read(&mut talk, &transcript);
            let now = talk.shown(&mut None, &mut None, &before, true).blocks;
            assert!(before.iter().zip(&now).all(|(a, b)| Arc::ptr_eq(a, b)), "turn {n}");
            assert_eq!(now.len(), before.len() + 3);
            before = now;
        }
        // (and it's what reading it all again gives)
        let mut whole = Conversation::default();
        read(&mut whole, &transcript);
        assert_eq!(before, whole.shown(&mut None, &mut None, &[], true).blocks);
        assert_eq!(*before[0], ChatBlock::User("question 0".into()));
    }

    #[test]
    fn read_again_from_its_start_what_says_the_same_stays_the_same() {
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        (0..5).for_each(|n| turn(&mut transcript, n));
        read(&mut talk, &transcript);
        let before = talk.shown(&mut None, &mut None, &[], true).blocks;
        transcript.revision = Default::default();
        turn(&mut transcript, 5);
        read(&mut talk, &transcript);
        let now = talk.shown(&mut None, &mut None, &before, true).blocks;
        assert_eq!(now.len(), before.len() + 3);
        assert!(before.iter().zip(&now).all(|(a, b)| Arc::ptr_eq(a, b)));
    }

    /// A turn as its host's transcript has it, one record a line.
    fn page(records: &[serde_json::Value]) -> Vec<u8> {
        records.iter().flat_map(|r| format!("{r}\n").into_bytes()).collect()
    }

    fn asked(id: &str, text: &str) -> serde_json::Value {
        json!({"type": "user", "uuid": id, "message": {"role": "user", "content": text}})
    }

    fn answered(id: &str, text: &str) -> serde_json::Value {
        json!({"type": "assistant", "uuid": id, "message": {"id": id, "role": "assistant", "content": [{"type": "text", "text": text}]}})
    }

    fn words(blocks: &[Arc<ChatBlock>]) -> Vec<String> {
        blocks.iter().map(|b| match b.as_ref() {
            ChatBlock::User(t) | ChatBlock::Reply(t) => t.clone(),
            other => format!("{other:?}"),
        }).collect()
    }

    #[test]
    fn a_start_is_over_its_answer_once_its_transcript_comes() {
        // (a start's message is told to no window: its host's transcript, read once it's answered, has it first)
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        let mut first = Some("question".to_owned());
        transcript.push_live(answered("a1", "answer"));
        transcript.push_live(json!({"type": "result", "subtype": "success", "uuid": "e1", "is_error": false}));
        read(&mut talk, &transcript);
        let before = talk.shown(&mut first, &mut None, &[], true);
        assert_eq!(words(&before.blocks), ["question", "answer"]);
        assert!(first.is_some() && before.own.is_empty());
        let bytes = page(&[asked("u1", "told: question"), answered("a1", "answer")]);
        transcript.seed_bytes(0, bytes.len() as u64, bytes);
        read(&mut talk, &transcript);
        let now = talk.shown(&mut first, &mut None, &before.blocks, true);
        assert_eq!(words(&now.blocks), ["question", "answer"]);
        assert!(first.is_none() && Arc::ptr_eq(&before.blocks[1], &now.blocks[1]));
        assert_eq!(now.own.get(&0).map(String::as_str), Some("u1"));
        // (and what's said after is after it)
        turn(&mut transcript, 7);
        read(&mut talk, &transcript);
        assert_eq!(words(&talk.shown(&mut first, &mut None, &now.blocks, true).blocks)[..3], ["question", "answer", "question 7"]);
    }

    #[test]
    fn opened_at_its_newest_what_is_before_comes_in_front_of_what_is_shown() {
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        let lines = [asked("u1", "told: one"), answered("a1", "1"), asked("u2", "told: two"), answered("a2", "2")];
        let (first, whole) = (page(&lines[..2]), page(&lines));
        let (cut, end) = (first.len() as u64, whole.len() as u64);
        // (from the end of the line before: that one's left out)
        transcript.seed_bytes(cut - 1, end, whole[cut as usize - 1..].to_vec());
        read(&mut talk, &transcript);
        assert_eq!(talk.changed(), Some(true));
        let before = talk.shown(&mut None, &mut None, &[], true);
        assert_eq!(words(&before.blocks), ["two", "2"]);
        // (your second message is the first held, not the conversation's first)
        assert!(talk.has_earlier() && !talk.is_first(&before.own, "u2"));
        transcript.push_live(said_frame("u3", "told: three", &[]));
        read(&mut talk, &transcript);
        assert_eq!(talk.changed(), Some(false));
        transcript.seed_bytes(0, end, first);
        read(&mut talk, &transcript);
        assert_eq!((talk.changed(), talk.changed()), (Some(true), None));
        let now = talk.shown(&mut None, &mut None, &before.blocks, true);
        assert_eq!(words(&now.blocks), ["one", "1", "two", "2", "three"]);
        assert_eq!(now.in_front_of(&before.blocks, &before.own), InFront { rows: 2, replies: 1 });
        assert!(before.blocks.iter().zip(&now.blocks[2..]).all(|(a, b)| Arc::ptr_eq(a, b)));
        // (none of yours among what was shown; nothing shown at all)
        assert_eq!(now.in_front_of(&before.blocks[1..], &BTreeMap::new()), InFront { rows: 3, replies: 1 });
        assert_eq!(now.in_front_of(&[], &BTreeMap::new()), InFront { rows: 5, replies: 2 });
        assert!(!talk.has_earlier() && talk.is_first(&now.own, "u1") && !talk.is_first(&now.own, "u2"));
    }

    #[test]
    fn what_was_said_since_a_revert_stays_when_its_record_is_read_late() {
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        let was = page(&[asked("u1", "one"), answered("a1", "1"), asked("u2", "two"), answered("a2", "2")]);
        let end = was.len() as u64;
        transcript.seed_bytes(0, end, was);
        read(&mut talk, &transcript);
        let shown = talk.shown(&mut None, &mut None, &[], true);
        assert_eq!(words(&shown.blocks), ["one", "1", "two", "2"]);
        let mut gone = Some(Gone::of("u2".into(), &shown.blocks, 2));
        transcript.push_live(said_frame("u3", "instead", &[]));
        transcript.push_live(answered("a3", "3"));
        read(&mut talk, &transcript);
        assert_eq!(words(&talk.shown(&mut None, &mut gone, &shown.blocks, true).blocks), ["one", "1", "instead", "3"]);
        let since = page(&[json!({"type": "last-prompt", "rewound": true, "leafUuid": "a1"})]);
        transcript.seed_bytes(end, end + since.len() as u64, since);
        read(&mut talk, &transcript);
        assert_eq!(words(&talk.shown(&mut None, &mut gone, &shown.blocks, true).blocks), ["one", "1", "instead", "3"]);
        assert!(gone.is_none());
    }

    #[test]
    fn what_a_reply_and_a_late_result_change_is_as_reading_it_all_again() {
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        let mut whole = Transcript::default();
        (0..3).for_each(|n| turn(&mut whole, n));
        let mut before = Vec::new();
        // (read after every message, not only after whole turns)
        for frame in whole.live {
            transcript.live.push(frame);
            read(&mut talk, &transcript);
            let mut again = Conversation::default();
            read(&mut again, &transcript);
            for folded in [true, false] {
                let (now, all) = (talk.shown(&mut None, &mut None, &before, folded), again.shown(&mut None, &mut None, &[], folded));
                assert_eq!((&now.blocks, &now.own), (&all.blocks, &all.own));
            }
            before = talk.shown(&mut None, &mut None, &before, true).blocks;
        }
    }
}
