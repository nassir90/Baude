//! Meta's conversation as its page shows it, in Baude and in Record: its transcript taken in only as it grows, what's
//! been read of it before staying the very same, so a new message costs what it adds however long the conversation is.

use std::{collections::BTreeMap, sync::Arc};

use crate::{
    history::{self, ChatBlock, ChatHistory},
    network::Network,
    revert::Gone,
    state::HostItem,
};

/// What's been read of the chat Meta's in.
#[derive(Default)]
pub struct Conversation {
    chat: Option<HostItem>,
    history: ChatHistory,
    blocks: Vec<Arc<ChatBlock>>,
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
        let update = network.read(|app| Some(self.history.snapshot(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?)));
        update.map(|update| self.take(update, said_of)).is_some()
    }

    fn take(&mut self, update: history::HistoryUpdate, said_of: impl Fn(&str) -> String) {
        let (settled, rebuilds) = (self.history.settled(), self.history.rebuilds);
        if self.history.apply_snapshot(update) {
            let keep = (self.history.rebuilds == rebuilds).then_some(settled);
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
        let update = talk.history.snapshot(transcript);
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

    #[test]
    fn a_start_is_shown_as_said_till_the_transcript_has_it() {
        let (mut talk, mut transcript) = (Conversation::default(), Transcript::default());
        let mut first = Some("question 0".to_owned());
        let shown = talk.shown(&mut first, &mut None, &[], true);
        assert_eq!(shown.blocks.len(), 1);
        assert!(first.is_some() && shown.own.is_empty());
        turn(&mut transcript, 0);
        read(&mut talk, &transcript);
        let shown = talk.shown(&mut first, &mut None, &shown.blocks, true);
        assert!(first.is_none());
        assert_eq!(shown.blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::User(_))).count(), 1);
    }
}
