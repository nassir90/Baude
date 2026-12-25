//! Meta's conversation as its page shows it, in Baude and in Record: its transcript taken in only as it grows, what's
//! been read of it before staying the very same, so a new message costs what it adds however long the conversation is.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    history::{self, ChatBlock, ChatHistory, HistoryUpdate},
    network::Network,
    revert::Gone,
    state::{HostItem, Transcript},
};

/// What's been read of the chat Meta's in.
#[derive(Default)]
pub struct Conversation {
    chat: Option<HostItem>,
    history: ChatHistory,
    blocks: Vec<Arc<ChatBlock>>,
}

/// What came of it. whole: read from its start again.
struct Update {
    whole: bool,
    update: HistoryUpdate,
}

/// What the page shows of it: its blocks, and your messages among them that can be reverted (the block, its uuid).
pub struct Shown {
    pub blocks: Vec<Arc<ChatBlock>>,
    pub own: BTreeMap<usize, String>,
}

impl Conversation {
    /// What came of the chat's transcript since it was last read (all of it, another chat's than before). said_of: what
    /// its user said, of a message as it was sent. false: none of the chat's held here.
    pub fn read(&mut self, network: &Network, chat: &HostItem, said_of: impl Fn(&str) -> String) -> bool {
        if self.chat.as_ref() != Some(chat) {
            *self = Self { chat: Some(chat.clone()), ..Self::default() };
        }
        let update = network.read(|app| Some(self.update(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?)));
        update.map(|update| self.take(update, said_of)).is_some()
    }

    /// What's new of the transcript; all of it, in its order, when a page of it has come after what was said live.
    fn update(&self, transcript: &Transcript) -> Update {
        let whole = self.history.page_after_live(transcript);
        let update = if whole { ChatHistory::default().snapshot(transcript) } else { self.history.snapshot(transcript) };
        Update { whole, update }
    }

    fn take(&mut self, Update { whole, update }: Update, said_of: impl Fn(&str) -> String) {
        if whole {
            self.history = ChatHistory::default();
        }
        let (settled, rebuilds) = (self.history.settled(), self.history.rebuilds);
        if self.history.apply_snapshot(update) {
            let keep = (!whole && self.history.rebuilds == rebuilds).then_some(settled);
            history::share(&mut self.blocks, &self.history, keep, |block| match block {
                ChatBlock::User(text) => Some(said_of(text)).filter(|said| said != text).map(ChatBlock::User),
                _ => None,
            });
        }
    }

    pub fn history(&self) -> &ChatHistory {
        &self.history
    }

    /// As it's shown. first_said: what it was started with, shown before the rest till the transcript has it (then none).
    /// gone: what was taken back, left out while it's still in what's read (then none). before: what was shown last.
    /// folded: calls in a row as one block.
    pub fn shown(&self, first_said: &mut Option<String>, gone: &mut Option<Gone>, before: &[Arc<ChatBlock>], folded: bool) -> Shown {
        let mut blocks = self.blocks.clone();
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
            None => self.history.revert_targets(&blocks),
            Some(_) => BTreeMap::new(),
        };
        gone.take_if(|gone| !gone.leave_out(&mut blocks, &mut own));
        Shown { blocks, own }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::network::said_frame;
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
        let update = talk.update(transcript);
        talk.take(update, said_of);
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
