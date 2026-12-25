//! A message to a chat from another than its user (a Bot, another chat, a subagent, a host): the line its host puts
//! at the message's head for the agent (`<baude-sender …>…</baude-sender>`), read back so the chat
//! draws it so (grey, "from <who>" at its top) and never shows the raw tag (BaudeInternal#639). With several people
//! in a chat, whose each message is comes from its tag, else its host's record of it by its uuid (the senders op,
//! `Book`), else it's the chat's own operator's: never taken for mine because nothing says otherwise.

use std::collections::BTreeMap;

use baude_wire::{
    text::unescape,
    types::{Session, StoredSender},
};

use crate::{
    copy::say,
    operators::{Person, Roster},
    state::{AppState, HostItem},
};

/// Who a message is from, as the tag's attributes say.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Sender {
    /// bot, chat, subagent, host or operator (another kind: a newer host's, said by its name).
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
    /// The operator whose words they are (kind operator), or whose chat, Bot or machine sent it.
    pub operator: Option<String>,
}

fn tag() -> &'static regex::Regex {
    static RE: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(r#"\A<baude-sender((?: [a-z_]+="[^"<>]*")*)>[^<]*</baude-sender>(?:\n\n|\n|\z)"#)
            .expect("a valid pattern")
    })
}

/// A message's sender and its words without the tag, if its host put one at its head.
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
            "operator" => sender.operator = value,
            _ => {}
        }
    }
    Some((sender, &text[found.get(0).map_or(0, |m| m.end())..]))
}

/// A text without its sender's tag.
pub fn words(text: &str) -> &str {
    said_by(text).map_or(text, |(_, said)| said)
}

impl From<&StoredSender> for Sender {
    fn from(s: &StoredSender) -> Self {
        let word = |v: serde_json::Value| v.as_str().map(str::to_owned);
        Self {
            kind: serde_json::to_value(s.kind).ok().and_then(word).unwrap_or_else(|| "host".into()),
            name: s.name.clone(),
            host: s.host.clone(),
            host_name: s.host_name.clone(),
            session: s.session.clone(),
            bot: s.bot.clone(),
            task: s.task.clone(),
            task_name: s.task_name.clone(),
            run: s.run.clone(),
            over: s.over.as_ref().and_then(|o| serde_json::to_value(o).ok()).and_then(word),
            operator: s.operator.clone().flatten(),
        }
    }
}

/// A chat's record of whose its messages are, as its host last gave it (the senders op), by the messages' uuids.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Book {
    /// Which of the host's this is (Session.senders), and the one asked for last.
    pub rev: i64,
    pub asked: i64,
    pub by: BTreeMap<String, Sender>,
    /// Sent from this window: mine, before the host's record has them.
    pub sent: std::collections::BTreeSet<String>,
}

/// Whose a chat's messages are, as whoever's at this app sees them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    book: Book,
    /// The operator who started the chat: whose a message is that nothing's recorded of.
    owner: Option<String>,
    roster: Roster,
}

impl Look {
    pub fn read(app: &AppState, item: &HostItem) -> Self {
        let remote = app.hosts.remotes.get(&item.host);
        let owner = app.session(item).and_then(|s: &Session| s.operator.clone().flatten());
        Self { book: remote.and_then(|r| r.senders.get(&item.id).cloned()).unwrap_or_default(), owner, roster: Roster::read(app) }
    }

    fn mine(&self, operator: &str) -> bool {
        self.roster.me() == Some(operator)
    }

    /// Who a message is from, where it isn't mine: its tag's word, then the host's record of it, then the chat's
    /// operator. None: mine (or, with nobody known at all, as it always was: the person's).
    pub fn theirs(&self, uuid: Option<&str>, text: &str) -> Option<Sender> {
        let said = said_by(text).map(|(s, _)| s).or_else(|| self.book.by.get(uuid?).cloned());
        if let Some(sender) = said {
            return match (sender.kind.as_str(), sender.operator.as_deref()) {
                ("operator", Some(id)) if self.mine(id) => None,
                _ => Some(sender),
            };
        }
        if uuid.is_some_and(|u| self.book.sent.contains(u)) {
            return None;
        }
        let owner = self.owner.as_deref().filter(|o| !self.mine(o))?;
        Some(Sender { kind: "operator".into(), operator: Some(owner.to_owned()), ..Sender::default() })
    }

    /// Whose words a message's are, to draw: an operator's.
    pub fn person(&self, sender: &Sender) -> Option<Person> {
        sender.person(&self.roster)
    }
}

impl Sender {
    pub fn person(&self, roster: &Roster) -> Option<Person> {
        let id = self.operator.as_deref().filter(|_| self.kind == "operator")?;
        Some(roster.person_named(id, self.name.as_deref()))
    }

    /// A session id alone is ambiguous across hosts. Never infer a host from the visible chat.
    pub fn chat(&self) -> Option<HostItem> {
        Some(HostItem { host: self.host.clone()?, id: self.session.clone()? })
    }

    /// Who it is, as a message from it's headed: "Ada, a Bot on lab-mac", "subagent “List”".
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
            "operator" if name.is_empty() => say("operators.unknown_operator", &[]),
            // (a person is who they are wherever they write from)
            "operator" => return name.to_owned(),
            _ if name.is_empty() => say("senders.another", &[]),
            _ => name.to_owned(),
        };
        match self.host_name.as_deref() {
            Some(place) if self.kind != "host" => say("senders.on", &[("who", who.into()), ("where", place.into())]),
            _ => who,
        }
    }

    /// Its from line: "from <who>", then a task's run's " · <task> run" and how its turn ended when that wasn't
    /// simply finishing, each a part (the first opens its chat, the second its run).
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

    fn look(book: serde_json::Value) -> Look {
        let app = crate::operators::tests::app();
        let by = serde_json::from_value::<BTreeMap<String, StoredSender>>(book).unwrap();
        Look {
            book: Book { by: by.iter().map(|(k, s)| (k.clone(), Sender::from(s))).collect(), sent: ["now".to_owned()].into(), ..Book::default() },
            owner: Some("sam".into()),
            roster: Roster::read(&app),
        }
    }

    #[test]
    fn given_sams_chat_when_a_message_has_no_record_then_its_sams_and_never_mine() {
        let look = look(serde_json::json!({"a": {"kind": "operator", "operator": "ada", "name": "Ada"}, "b": {"kind": "bot", "name": "Lint", "operator": "ada"}}));
        let who = |uuid: Option<&str>, text: &str| look.theirs(uuid, text).map(|s| look.person(&s).map_or(s.kind, |p| p.name));
        assert_eq!(who(Some("z"), "hello").as_deref(), Some("Sam"));
        assert_eq!(who(None, "hello").as_deref(), Some("Sam"));
        assert_eq!(who(Some("a"), "hello"), None, "recorded as mine");
        assert_eq!(who(Some("now"), "hello"), None, "just sent from here");
        assert_eq!(who(Some("b"), "hello").as_deref(), Some("bot"), "my Bot's words aren't mine");
        let tagged = |id: &str| format!("<baude-sender kind=\"operator\" operator=\"{id}\" name=\"Somebody\">x</baude-sender>\n\nhello");
        assert_eq!(who(Some("a"), &tagged("mina")).as_deref(), Some("Mina"), "its tag goes before the record");
        assert_eq!(who(Some("z"), &tagged("ada")), None);
        assert_eq!(words(&tagged("ada")), "hello");
    }

    #[test]
    fn given_nobody_known_when_a_message_has_no_record_then_its_mine_as_it_was() {
        assert_eq!(Look::default().theirs(Some("z"), "hello"), None);
    }
}
