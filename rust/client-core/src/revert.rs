//! A message of yours reverted: tentatively, it and all after it hidden and what it said in the box, till it's sent
//! (its agent asked to take them back, then what's in the box said) or Esc puts them back and the box as it was.

use std::{borrow::Borrow, collections::BTreeMap};

use serde::Deserialize;

use crate::{
    chat::ControlRequest,
    copy::say,
    history::ChatBlock,
    network::Network,
    state::{HostItem, LiveKind, LiveMessage},
};

/// A revert not made yet, in a conversation's box.
#[derive(Clone, Debug, PartialEq)]
pub struct Reverting {
    /// The message's uuid.
    pub uuid: String,
    /// The box as it was before.
    pub draft: String,
    /// Its agent's been asked to take it back, and hasn't answered.
    pub asked: bool,
}

/// The message with this uuid reverted, the box holding draft: one being reverted already is let go of, the box from
/// before either kept.
pub fn begin(slot: &mut Option<Reverting>, uuid: &str, draft: String) {
    let draft = slot.take().map_or(draft, |was| was.draft);
    *slot = Some(Reverting { uuid: uuid.to_owned(), draft, asked: false });
}

/// Esc on a revert that hasn't been asked for: the box as it was (None: there's none).
pub fn cancel(slot: &mut Option<Reverting>) -> Option<String> {
    slot.take_if(|r| !r.asked).map(|r| r.draft)
}

/// What's kept of a box across a restart, which lets go of a revert: its text, then what it held before the revert.
pub fn kept(slot: &Option<Reverting>, text: &str) -> String {
    joined([text, slot.as_ref().map_or("", |r| &r.draft)])
}

/// Texts for one box, those with something in them, a blank line between.
pub fn joined<'a>(texts: impl IntoIterator<Item = &'a str>) -> String {
    texts.into_iter().filter(|text| !text.trim().is_empty()).collect::<Vec<_>>().join("\n\n")
}

/// Whether one's been asked for, and not answered.
pub fn asked(slot: &Option<Reverting>) -> bool {
    slot.as_ref().is_some_and(|r| r.asked)
}

/// A message taken back with all after it, till what's read of its transcript hasn't them either: they're left out of
/// it meanwhile, and what's said since isn't.
#[derive(Clone, Debug, PartialEq)]
pub struct Gone {
    pub uuid: String,
    /// How many messages of yours went with it, itself among them.
    pub yours: usize,
}

impl Gone {
    /// The message at `from` of blocks, and all after it, taken back.
    pub fn of<B: Borrow<ChatBlock>>(uuid: String, blocks: &[B], from: usize) -> Self {
        Self { uuid, yours: blocks.iter().skip(from).filter(|b| matches!((*b).borrow(), ChatBlock::User(_))).count().max(1) }
    }

    /// What went left out of blocks as they're read, and of own (your messages in them: the block, its uuid). false:
    /// they aren't there any more.
    pub fn leave_out<B: Borrow<ChatBlock>>(&self, blocks: &mut Vec<B>, own: &mut BTreeMap<usize, String>) -> bool {
        let Some(from) = own.iter().find(|(_, uuid)| **uuid == self.uuid).map(|(at, _)| *at) else { return false };
        let mut yours = blocks.iter().enumerate().skip(from).filter(|(_, b)| matches!((*b).borrow(), ChatBlock::User(_)));
        let to = yours.nth(self.yours).map_or(blocks.len(), |(at, _)| at);
        blocks.drain(from..to);
        *own = std::mem::take(own)
            .into_iter()
            .filter(|(at, _)| !(from..to).contains(at))
            .map(|(at, uuid)| (if at < from { at } else { at - (to - from) }, uuid))
            .collect();
        true
    }
}

/// A message of yours and everything after it taken back in a chat (by its uuid), its turn stopped if it's at one: done
/// once its agent's said so. Err: why not.
pub async fn rewind(network: &Network, chat: &HostItem, uuid: &str) -> Result<(), String> {
    let client = network
        .client(&chat.host)
        .ok_or_else(|| say("chat_tile.host_away", &[("host", chat.host.as_str().into())]))?;
    let request = ControlRequest::RewindConversation { target_message_uuid: uuid.to_owned(), interrupt_if_running: true };
    let asked = client.control(&chat.id, &request).await.map_err(|e| e.to_string())?;
    for _ in 0..200 {
        crate::rt::sleep(std::time::Duration::from_millis(100)).await;
        let live = network.read(|app| {
            app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?.live.iter().rev().find_map(|m| rewound(m, &asked))
        });
        if let Some(answer) = live {
            if answer.is_ok() {
                read_on(network, chat, "\"rewound\"").await;
            }
            return answer;
        }
    }
    Err(say("host_status.no_answer", &[]))
}

/// What a chat's transcript has gained since it was read, read too, till that says what (a few tries: it's written
/// about when its agent says so): a window attached to the chat is told its live messages, not their records.
pub async fn read_on(network: &Network, chat: &HostItem, what: &str) {
    let Some(client) = network.client(&chat.host) else { return };
    let held = || network.read(|app| Some(app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?.held()?.1)).unwrap_or(0);
    let from = held();
    for _ in 0..5 {
        // (one that fails is tried again, as one that hasn't it yet is)
        let _ = client.read_chat_from(&chat.id, held()).await;
        let said = network.read(|app| {
            let chunks = &app.hosts.remotes.get(&chat.host)?.transcripts.get(&chat.id)?.chunks;
            Some(chunks.range(from..).any(|(_, c)| String::from_utf8_lossy(&c.bytes).contains(what)))
        });
        if said == Some(true) {
            return;
        }
        crate::rt::sleep(std::time::Duration::from_millis(200)).await;
    }
}

/// Whether a message is the answer to a rewind (its request's id), and what it says: done, or why not.
fn rewound(message: &LiveMessage, asked: &str) -> Option<Result<(), String>> {
    #[derive(Deserialize)]
    struct Envelope {
        response: Answer,
    }
    #[derive(Deserialize)]
    struct Answer {
        request_id: String,
        subtype: String,
        error: Option<String>,
        response: Option<Rewound>,
    }
    #[derive(Default, Deserialize)]
    struct Rewound {
        rewound: Option<bool>,
        error: Option<String>,
        reason: Option<String>,
        message: Option<String>,
    }
    if message.kind != LiveKind::Answer {
        return None;
    }
    let Envelope { response: answer } = message.read()?;
    if answer.request_id != asked {
        return None;
    }
    let said = answer.response.unwrap_or_default();
    if answer.subtype == "success" && said.rewound == Some(true) {
        return Some(Ok(()));
    }
    let why = [answer.error, said.error, said.reason, said.message].into_iter().flatten().find(|why| !why.trim().is_empty());
    Some(Err(why.unwrap_or_else(|| say("host_status.no_answer", &[]))))
}

#[test]
fn a_rewinds_answer_is_done_or_says_why_not() {
    let answer = |response: serde_json::Value| {
        LiveMessage::from(&serde_json::json!({"type": "control_response", "response": response}))
    };
    let done = answer(serde_json::json!({"request_id": "r", "subtype": "success", "response": {"rewound": true}}));
    assert_eq!(rewound(&done, "r"), Some(Ok(())));
    assert_eq!(rewound(&done, "another"), None);
    let no = answer(serde_json::json!({"request_id": "r", "subtype": "success", "response": {"rewound": false, "error": "not found"}}));
    assert_eq!(rewound(&no, "r"), Some(Err("not found".into())));
    let refused = answer(serde_json::json!({"request_id": "r", "subtype": "error", "error": "unsupported"}));
    assert_eq!(rewound(&refused, "r"), Some(Err("unsupported".into())));
}

#[test]
fn what_was_said_since_a_revert_is_shown_though_its_transcript_hasnt_the_revert() {
    let you = |t: &str| ChatBlock::User(t.into());
    let reply = |t: &str| ChatBlock::Reply(t.into());
    let was = vec![you("one"), reply("1"), you("two"), reply("2"), you("three"), reply("3")];
    let gone = Gone::of("u2".into(), &was, 2);
    assert_eq!(gone.yours, 2);
    let own = |at: &[(usize, &str)]| at.iter().map(|(i, u)| (*i, (*u).to_owned())).collect::<BTreeMap<_, _>>();
    let (mut blocks, mut yours) = (was.clone(), own(&[(0, "u1"), (2, "u2"), (4, "u3")]));
    assert!(gone.leave_out(&mut blocks, &mut yours));
    assert_eq!((blocks, yours), (was[..2].to_vec(), own(&[(0, "u1")])));
    let now = [was.clone(), vec![you("instead"), reply("4")]].concat();
    let (mut blocks, mut yours) = (now, own(&[(0, "u1"), (2, "u2"), (4, "u3"), (6, "u4")]));
    assert!(gone.leave_out(&mut blocks, &mut yours));
    assert_eq!(blocks, vec![you("one"), reply("1"), you("instead"), reply("4")]);
    assert_eq!(yours, own(&[(0, "u1"), (2, "u4")]));
    // (cut in what's read of it too: nothing to leave out)
    assert!(!gone.leave_out(&mut blocks, &mut yours));
}

#[test]
fn escape_puts_back_the_box_from_before_the_first() {
    let mut slot = None;
    begin(&mut slot, "u2", "half written".into());
    begin(&mut slot, "u1", "what u2 said".into());
    assert_eq!(slot.as_ref().map(|r| r.uuid.as_str()), Some("u1"));
    assert_eq!(cancel(&mut slot).as_deref(), Some("half written"));
    begin(&mut slot, "u1", String::new());
    slot.as_mut().unwrap().asked = true;
    assert_eq!(cancel(&mut slot), None);
    assert!(asked(&slot));
}
