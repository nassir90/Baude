//! Desktop notifications (widgets.desktop_notify, windowproc's left_remote and tell_desktop): a chat this window has
//! had open, whose turn ends, or that starts waiting on you, while you aren't looking at it, said by the desktop. Only
//! chats opened here (not every chat on the mesh: other heads' are theirs to tell), as Python watched the ones it left
//! mid-turn. The head posts them and takes one back once its chat's seen.

#[path = "notify_picture.rs"]
mod attachment;
pub use attachment::picture;

use std::collections::HashMap;

use crate::copy::say;
use crate::desktop::Dot;
use crate::state::{AppState, HostItem};

/// The most characters a notification's text has.
const SHOWN: usize = 160;

/// What a notification says for a Markdown text: its words, none of its marks.
pub fn from_markdown(text: &str) -> String {
    baude_plaintext::line(text, SHOWN)
}

/// A plain text as a notification shows it: one line, cut between words where it's too long.
pub fn one_line(text: &str) -> String {
    baude_plaintext::cut(text, SHOWN)
}

/// What's said of a chat.
#[derive(Clone, Debug, PartialEq)]
pub struct Tell {
    pub item: HostItem,
    /// The chat's name.
    pub title: String,
    /// What happened: what it said last, its Markdown read out of it, or that it's finished or waiting for you.
    pub body: String,
    pub waiting: bool,
}

/// The chats watched (opened in this window), each with its dot as last seen.
#[derive(Default)]
pub struct Watch {
    seen: HashMap<HostItem, Dot>,
}

/// Whether a chat is in front on any machine of the mesh, as its hosts say (Info.front: each machine's apps' telemetry).
pub fn in_front(app: &AppState, item: &HostItem) -> bool {
    let Some(id) = app.hosts.remotes.get(&item.host).and_then(|r| r.id()) else { return false };
    app.hosts.remotes.values().filter_map(|r| r.info.as_ref()).any(|info| {
        info.front.iter().flatten().any(|f| f.host == id && f.session == item.id)
    })
}

/// What a chat's dot going from was to now says, if anything: waiting on you, or its turn over.
pub fn change(was: Dot, now: Dot) -> Option<String> {
    if was == now {
        return None;
    }
    match now {
        Dot::Waiting => Some(say("asks.waiting", &[])),
        Dot::Done | Dot::Inactive if matches!(was, Dot::Working | Dot::Waiting) => Some(say("meta.finished", &[])),
        _ => None,
    }
}

impl Watch {
    /// A chat opened in this window: watched from now on, as it is now (nothing said of how it got here).
    pub fn watch(&mut self, app: &AppState, item: &HostItem) {
        if item.host.is_empty() || self.seen.contains_key(item) {
            return;
        }
        // (not known yet, its host's list still coming: watched once it is, not taken for idle and then said to wait)
        let Some(chat) = app.session(item) else { return };
        self.seen.insert(item.clone(), Dot::of(chat, false));
    }

    /// What's happened to the watched chats since they were last looked at.
    pub fn changes(&mut self, app: &AppState) -> Vec<Tell> {
        let mut told = Vec::new();
        for (item, was) in &mut self.seen {
            let Some(chat) = app.session(item) else { continue };
            let now = Dot::of(chat, false);
            if let Some(body) = change(*was, now)
                // (in front of someone on a machine of the mesh: they see it, nothing to tell)
                && !in_front(app, item)
            {
                let body = if now == Dot::Waiting && let Some(ask) = chat.asks.as_ref().and_then(|asks| asks.first()) {
                    if ask.tool.as_ref().and_then(Option::as_deref) == Some("AskUserQuestion") {
                        say("asks.has_question_for_you", &[("name", "Claude".into())])
                    } else {
                        say("asks.waiting_for_tool", &[("tool", from_markdown(&crate::inbox::permission_title(ask)).into())])
                    }
                } else if now != Dot::Waiting
                    && let Some(end) = chat.ended.as_ref().and_then(Option::as_ref)
                    && let Some(host) = app.hosts.remotes.get(&item.host)
                {
                    host.turn_ended.get(&item.id).and_then(|event| event_preview(event, &end.uuid))
                        .or_else(|| reply_preview(host.transcripts.get(&item.id)?, end.size.as_number().as_u64()))
                        .unwrap_or(body)
                } else {
                    body
                };
                told.push(Tell { item: item.clone(), title: crate::desktop::chat_title(chat), waiting: now == Dot::Waiting, body });
            }
            *was = now;
        }
        told
    }

    /// A notification's key: one per chat (a newer one takes the older's place).
    pub fn key(item: &HostItem) -> String {
        format!("chat-{}-{}", item.host, item.id)
    }
}

fn event_preview(event: &baude_wire::types::TurnEnded, uuid: &str) -> Option<String> {
    if event.uuid.as_ref()?.as_deref()? != uuid {
        return None;
    }
    let text = event.result.as_ref()?.as_deref()?;
    Some(from_markdown(text)).filter(|said| !said.is_empty())
}

/// Freedesktop notification bodies accept a subset of markup.
pub fn literal_body(body: &str) -> String {
    body.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// Only use a cached tail that reaches this turn's end. Keep the work
/// bounded even when the window has loaded years of history.
fn reply_preview(transcript: &crate::state::Transcript, end: Option<u64>) -> Option<String> {
    use crate::history::{ChatBlock, ChatHistory};
    let chunk = transcript.chunks.values().next_back()?;
    if Some(chunk.next) != end || chunk.next != transcript.size {
        return None;
    }
    let bytes = &chunk.bytes[chunk.bytes.len().saturating_sub(16384)..];
    let mut tail = crate::state::Transcript::default();
    tail.seed_bytes(chunk.next - bytes.len() as u64, chunk.next, bytes.to_vec());
    let history = ChatHistory::read(&tail);
    match history.blocks.last()? {
        ChatBlock::Reply(text) => Some(from_markdown(text)).filter(|said| !said.is_empty()),
        _ => None,
    }
}

/// The osascript that posts a notification on macOS (widgets.macos_notification): the chat's name its title, what
/// happened its body.
pub fn macos_script(title: &str, body: &str) -> String {
    let quote = |t: &str| format!("\"{}\"", t.replace('\\', "\\\\").replace('"', "\\\""));
    format!("display notification {} with title {}", quote(body), quote(title))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_matching_result_can_be_displayed_and_markup_is_literal() {
        let event = serde_json::from_str(r#"{"op":"turn_ended","session":"c","uuid":"current","result":"<b> & done"}"#).unwrap();
        assert_eq!(event_preview(&event, "old"), None);
        let text = event_preview(&event, "current").unwrap();
        assert_eq!(literal_body(&text), "&lt;b&gt; &amp; done");
    }

    #[test]
    fn only_a_current_reply_can_supply_the_preview() {
        let mut transcript = crate::state::Transcript::default();
        let reply = br#"{"type":"assistant","uuid":"a","message":{"content":[{"type":"text","text":"Work done"}]}}
"#;
        let n = reply.len() as u64;
        transcript.seed_bytes(0, n, reply.to_vec());
        assert_eq!(reply_preview(&transcript, Some(n)).as_deref(), Some("Work done"));
        assert_eq!(reply_preview(&transcript, Some(n + 1)), None);
        let user = br#"{"type":"user","uuid":"b","message":{"content":"Next request"}}
"#;
        let end = n + user.len() as u64;
        transcript.seed_bytes(n, end, user.to_vec());
        assert_eq!(reply_preview(&transcript, Some(end)), None);
    }

    #[test]
    fn a_chat_in_front_on_any_machine_isnt_told() {
        // (P533: the hosts list the chats in front on their machines; a turn's end there is seen, not notified)
        use serde_json::json;
        let mut app = AppState::default();
        let host = |key: &str, id: &str, front: serde_json::Value, state: &str| {
            let mut remote = crate::hosts::Remote::new(0, key.into(), crate::wire::types::Where::default(), crate::hosts::FoundBy::Local);
            remote.info = Some(serde_json::from_value(json!({"id": id, "front": front})).unwrap());
            remote.chats = vec![serde_json::from_value(json!({"id": "c1", "state": state})).unwrap()];
            remote
        };
        app.hosts.remotes.insert("here".into(), host("here", "host-a", json!([]), "working"));
        // (another machine's app has host-a's c1 in front)
        app.hosts.remotes.insert("there".into(), host("there", "host-b", json!([{"host": "host-a", "session": "c1"}]), "idle"));
        let item = HostItem { host: "here".into(), id: "c1".into() };
        assert!(in_front(&app, &item));
        assert!(!in_front(&app, &HostItem { host: "there".into(), id: "c1".into() }), "host-b's c1 isn't");
        let mut watch = Watch::default();
        watch.watch(&app, &item);
        app.hosts.remotes.get_mut("here").unwrap().chats = vec![serde_json::from_value(json!({"id": "c1", "state": "idle"})).unwrap()];
        assert!(watch.changes(&app).is_empty(), "its turn ended in front of someone: not told");
        // (the same with nobody in front of it: told)
        app.hosts.remotes.get_mut("there").unwrap().info = Some(serde_json::from_value(json!({"id": "host-b", "front": []})).unwrap());
        app.hosts.remotes.get_mut("here").unwrap().chats = vec![serde_json::from_value(json!({"id": "c1", "state": "working"})).unwrap()];
        watch.changes(&app);
        app.hosts.remotes.get_mut("here").unwrap().chats = vec![serde_json::from_value(json!({"id": "c1", "state": "idle"})).unwrap()];
        assert_eq!(watch.changes(&app).len(), 1, "not in front: told");
    }

    #[test]
    fn a_turn_ending_or_waiting_is_said_nothing_else() {
        assert_eq!(change(Dot::Working, Dot::Done), Some(say("meta.finished", &[])));
        assert_eq!(change(Dot::Working, Dot::Inactive), Some(say("meta.finished", &[])));
        assert_eq!(change(Dot::Working, Dot::Waiting), Some(say("asks.waiting", &[])));
        assert_eq!(change(Dot::Waiting, Dot::Done), Some(say("meta.finished", &[])));
        assert_eq!(change(Dot::Inactive, Dot::Working), None);
        assert_eq!(change(Dot::Done, Dot::Inactive), None, "seen: not a turn's end");
        assert_eq!(change(Dot::Working, Dot::Working), None);
    }

    #[test]
    fn its_words_fit_and_are_quoted() {
        assert_eq!(one_line("a\n  b"), "a b");
        assert_eq!(one_line(&"x".repeat(200)).chars().count(), 158);
        assert_eq!(macos_script("A \"chat\"", "done\\"), r#"display notification "done\\" with title "A \"chat\"""#);
    }
}
