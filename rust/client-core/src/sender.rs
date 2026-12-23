//! A message to a chat from another than its user (a Bot, another chat, a subagent, a host): the line its host puts
//! at the message's head for the agent (wire.said_by's `<baude-sender …>…</baude-sender>`), read back so the chat
//! draws it as SenderTurn does (grey, "from <who>" at its top) and never shows the raw tag (BaudeInternal#639).

use crate::copy::say;

/// Who a message is from, as the tag's attributes say (wire.clean_sender's fields).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sender {
    /// bot, chat, subagent or host (another kind: a newer host's, said by its name).
    pub kind: String,
    pub name: Option<String>,
    pub host: Option<String>,
    pub host_name: Option<String>,
    /// The chat it's from, if it names one.
    pub session: Option<String>,
    pub bot: Option<String>,
    pub task: Option<String>,
    pub task_name: Option<String>,
    pub run: Option<String>,
    /// How the turn of a chat a task's run started ended: finished, stopped or failed.
    pub over: Option<String>,
}

fn tag() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"\A<baude-sender((?: [a-z_]+="[^"<>]*")*)>[^<]*</baude-sender>(?:\n\n|\n|\z)"#)
            .expect("a valid pattern")
    })
}

/// The HTML escapes said_by's html.escape makes, undone.
fn unescape(text: &str) -> String {
    text.replace("&quot;", "\"")
        .replace("&#x27;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

/// A message's sender and its words without the tag, if its host put one at its head (wire.unsaid).
pub fn said_by(text: &str) -> Option<(Sender, &str)> {
    let found = tag().captures(text)?;
    let mut sender = Sender { kind: "host".into(), ..Sender::default() };
    static ATTR: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    let attr = ATTR.get_or_init(|| regex::Regex::new(r#" ([a-z_]+)="([^"<>]*)""#).expect("a valid pattern"));
    for one in attr.captures_iter(&found[1]) {
        let value = Some(unescape(&one[2])).filter(|v| !v.trim().is_empty());
        match &one[1] {
            "kind" => sender.kind = value.unwrap_or_else(|| "host".into()),
            "name" => sender.name = value,
            "host" => sender.host = value,
            "host_name" => sender.host_name = value,
            "session" => sender.session = value,
            "bot" => sender.bot = value,
            "task" => sender.task = value,
            "task_name" => sender.task_name = value,
            "run" => sender.run = value,
            "over" => sender.over = value,
            _ => {}
        }
    }
    Some((sender, &text[found.get(0).map_or(0, |m| m.end())..]))
}

impl Sender {
    /// A session id alone is ambiguous across hosts. Never infer a host from the visible chat.
    pub fn chat(&self) -> Option<crate::state::HostItem> {
        Some(crate::state::HostItem { host: self.host.clone()?, id: self.session.clone()? })
    }

    /// Who it is, as a message from it's headed: "Ada, a Bot on lab-mac", "subagent “List”" (wire.sender_name).
    pub fn name(&self) -> String {
        let name = self.name.as_deref().unwrap_or("");
        let named = |key: &str, unnamed: &str| {
            if name.is_empty() {
                say(unnamed, &[])
            } else {
                say(key, &[("name", name.into())])
            }
        };
        let who = match self.kind.as_str() {
            "bot" => named("senders.bot", "senders.bot_unnamed"),
            "chat" => named("senders.chat", "senders.chat_unnamed"),
            "subagent" => named("senders.subagent", "senders.subagent_unnamed"),
            "host" if name.is_empty() => say("senders.host_unnamed", &[]),
            _ if name.is_empty() => say("senders.another", &[]),
            _ => name.to_owned(),
        };
        match self.host_name.as_deref() {
            Some(place) if self.kind != "host" => say("senders.on", &[("who", who.into()), ("where", place.into())]),
            _ => who,
        }
    }

    /// Its from line: "from <who>", then a task's run's " · <task> run" and how its turn ended when that wasn't
    /// simply finishing (wire.sender_about), each a part (the first opens its chat, the second its run).
    pub fn from_line(&self) -> Vec<String> {
        let mut parts = vec![say("common.from_who", &[("author", self.name().into())])];
        if let (Some(task), Some(_)) = (&self.task_name, &self.run) {
            parts.push(say("senders.task_run", &[("task", task.as_str().into())]));
        }
        if let Some(over @ ("stopped" | "failed")) = self.over.as_deref() {
            parts.push(say(&format!("task_notes.{over}"), &[]));
        }
        parts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_senders_tag_is_read_and_left_out_of_its_words() {
        let text = "<baude-sender name=\"Baude\" host=\"6a78\" host_name=\"Mac\" session=\"78a4\" kind=\"bot\">A message \
                    from Baude, a Bot on Mac, not from your user</baude-sender>\n\nYour limit has reset.";
        let (sender, said) = said_by(text).expect("a sender");
        assert_eq!(said, "Your limit has reset.");
        assert_eq!(sender.kind, "bot");
        assert_eq!(sender.chat(), Some(crate::state::HostItem { host: "6a78".into(), id: "78a4".into() }));
        assert!(Sender { host: None, ..sender.clone() }.chat().is_none());
        assert!(Sender { session: None, ..sender.clone() }.chat().is_none());
        assert_eq!(sender.session.as_deref(), Some("78a4"));
        assert_eq!(sender.from_line(), vec!["from Baude, a Bot on Mac"]);
        assert!(said_by("plain words <baude-sender kind=\"bot\">x</baude-sender>").is_none());
        let (run, _) = said_by(
            "<baude-sender kind=\"subagent\" name=\"Why\" task_name=\"Deploy\" run=\"r1\" over=\"failed\">…</baude-sender>",
        )
        .expect("a sender");
        assert_eq!(run.from_line(), vec!["from subagent “Why”", "Deploy run", "failed"]);
    }
}
