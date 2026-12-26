//! A chat's held answers: what its host kept for it rather than send (a
//! subagent's or chat's answer that came after the chat's host restarted, which doesn't start its agent), listed on
//! its session, there till one's sent (held {send: true}: given its agent as its user's input would be) or dropped
//! (P314-1). What a person's shown of each is its `shown` (the answer itself, or one line on how its wait ended), else
//! its text, without the note and the sender tag meant for the agent (P333-1).

use baude_wire::types::{HeldMessage, HeldOp, HeldOpOp, Sender as WireSender};

use crate::{
    sender::{self, Sender},
    state::{AppState, HostItem},
};

/// One held answer as a window shows it: its id (what held takes), who it's from, what it says.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    pub id: String,
    pub sender: Sender,
    pub said: String,
}

/// A wire sender as the chat draws it (sender::Sender, the tag's).
pub fn sender_of(w: &WireSender) -> Sender {
    let word = |v: serde_json::Value| v.as_str().map(str::to_owned);
    Sender {
        kind: serde_json::to_value(&w.kind).ok().and_then(word).unwrap_or_else(|| "host".into()),
        name: w.name.clone(),
        host: w.host.clone(),
        host_name: w.host_name.clone(),
        session: w.session.clone(),
        bot: w.bot.clone(),
        task: w.task.clone(),
        task_name: w.task_name.clone(),
        run: w.run.clone(),
        over: w.over.as_ref().and_then(|o| serde_json::to_value(o).ok()).and_then(word),
        operator: w.operator.clone().flatten(),
    }
}

/// One held message as shown: its shown, else its text, the sender tag at its head left out (its sender read from the
/// tag where the host didn't give one); a host's where nothing says whose. None: nothing to show.
pub fn shown(h: &HeldMessage) -> Option<Held> {
    let text = h.shown.as_deref().or(h.text.as_deref())?;
    let (tagged, said) = match sender::said_by(text) {
        Some((s, said)) => (Some(s), said),
        None => (None, text),
    };
    let sender = h
        .sender
        .clone()
        .flatten()
        .map(|w| sender_of(&w))
        .or(tagged)
        .unwrap_or(Sender { kind: "host".into(), ..Sender::default() });
    Some(Held { id: h.id.clone(), sender, said: said.trim().to_owned() })
}

/// The answers held for a chat now, oldest first, as its host lists them.
pub fn held(app: &AppState, item: &HostItem) -> Vec<Held> {
    let Some(remote) = app.hosts.remotes.get(&item.host) else { return Vec::new() };
    remote
        .chats
        .iter()
        .find(|c| c.id == item.id)
        .and_then(|c| c.held.as_ref())
        .map(|held| held.iter().filter_map(shown).collect())
        .unwrap_or_default()
}

/// Whether a chat's row has answers held for it (its "held" tag in the list).
pub fn has_held(session: &baude_wire::types::Session) -> bool {
    session.held.as_ref().is_some_and(|h| !h.is_empty())
}

/// The held op: a held message sent (given its agent, and no longer held) or dropped.
pub fn held_msg(session: &str, id: &str, send: bool) -> HeldOp {
    HeldOp { op: HeldOpOp::Value, req: None, trace: None, session: session.to_owned(), id: id.to_owned(), send: Some(send) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(text: Option<&str>, shown: Option<&str>) -> HeldMessage {
        HeldMessage { id: "h1".into(), text: text.map(str::to_owned), shown: shown.map(str::to_owned), sender: None, at: None }
    }

    #[test]
    fn a_held_answer_shows_what_a_person_should_see_not_the_agents_note() {
        // (shown over text: the answer itself, not the note and JSON meant for the agent)
        let h = shown(&message(Some("(Your mcp__mesh__wait call…)\n\n{\"answer\": 1}"), Some("The build passed."))).unwrap();
        assert_eq!(h.said, "The build passed.");
        assert_eq!(h.sender.kind, "host");
        // (no shown: its text, the sender tag left out and read)
        let tagged = "<baude-sender kind=\"subagent\" name=\"Linter\">A message from subagent “Linter”</baude-sender>\n\nAll clean.";
        let h = shown(&message(Some(tagged), None)).unwrap();
        assert_eq!(h.said, "All clean.");
        assert_eq!(h.sender.kind, "subagent");
        assert_eq!(h.sender.name.as_deref(), Some("Linter"));
        assert!(shown(&message(None, None)).is_none());
    }

    #[test]
    fn the_held_op_sends_or_drops() {
        let sent = serde_json::to_value(held_msg("s", "h1", true)).unwrap();
        assert_eq!(sent["op"], "held");
        assert_eq!(sent["send"], true);
        assert_eq!(serde_json::to_value(held_msg("s", "h1", false)).unwrap()["send"], false);
    }
}
