//! A call in a chat of the mesh's tools that starts a session on a host (start_session, start_subagent before) or
//! messages a chat there (message_chat), as every head draws it: a line as a subagent's row
//! is, [mark] its title over its host and model and what became of it, ›, the whole line opening that chat; under it,
//! once it's come, what the chat said back. This is what's on it; a head draws it.
use serde::Deserialize;

use crate::{copy::say, history::ToolCall, models::ModelChoices, state::{AppState, HostItem}};

/// Its tools' names, without the mcp__mesh__ before them.
const STARTS_SESSION: [&str; 2] = ["start_session", "start_subagent"];

/// Which of the mesh's calls it is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Start,
    Message,
}

/// A tool's call, if it's one of these: by its name (the mesh server's, mcp__mesh__…).
pub fn kind(name: &str) -> Option<Kind> {
    let base = name.strip_prefix("mcp__mesh__")?;
    if STARTS_SESSION.contains(&base) {
        Some(Kind::Start)
    } else if base == "message_chat" {
        Some(Kind::Message)
    } else {
        None
    }
}

/// What a start or a message answered (daemon-core tools::mesh's reply), the fields a card reads.
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Reply {
    #[serde(default)]
    pub session: Option<String>,
    #[serde(default)]
    pub host_name: Option<String>,
    #[serde(default)]
    pub answer: Option<String>,
    #[serde(default)]
    pub said_so_far: Option<String>,
    /// The turn ended in an error (true), or what kept the answer from being read.
    #[serde(default)]
    pub error: Option<Failed>,
    #[serde(default)]
    pub lost: Option<bool>,
    #[serde(default)]
    pub exited: Option<Option<i64>>,
    #[serde(default)]
    pub interrupted: Option<String>,
    #[serde(default)]
    pub expired: Option<bool>,
    #[serde(default)]
    pub still_working: Option<bool>,
    /// Its subscription's out: its message in its queue, and why.
    #[serde(default)]
    pub waiting: Option<String>,
    #[serde(default)]
    pub sent: Option<bool>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(untagged)]
pub enum Failed {
    Ended(bool),
    Why(String),
}

/// What a call was given (the mesh tools' own arguments): the ones a card reads.
#[derive(Clone, Debug, Default, Deserialize)]
struct Given {
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    prompt: Option<String>,
    #[serde(default)]
    host: Option<String>,
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    session: Option<String>,
    #[serde(default)]
    text: Option<String>,
}

/// The mark at its start: the chat's own state while it works (or waits on a question), else the call's.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Running,
    Done,
    Error,
    Interrupted,
    /// Its subscription's out: nothing's begun (a zzz, as its row in the sidebar has).
    Asleep,
}

/// What a head draws of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub kind: Kind,
    pub mark: Mark,
    /// Bold: the chat's title as its host lists it, else the title it was given, else its prompt's start.
    pub title: String,
    /// Dim under it: its host, its model (a start's), what became of it, joined by " · ".
    pub sub: String,
    /// Over the sub line: the model's id (a start's).
    pub slug: Option<String>,
    /// The chat it opens, if it's listed here.
    pub open: Option<HostItem>,
    /// Over the line: what a click does (None: nothing to open).
    pub tip: Option<String>,
    /// What the chat said back, and whether that's all of it (false: what it had said so far).
    pub answer: Option<(String, bool)>,
    /// A message's words (message_chat's text).
    pub said: String,
    /// The host it's on, as named.
    pub host: Option<String>,
    /// A message that couldn't be sent: why, as the tool said it (its error, or its whole failed output).
    pub failure: Option<String>,
}

/// Its title in a list, as the mesh's tools give it one: given, or its prompt's start.
fn task_title(given: &Given) -> String {
    given
        .title
        .clone()
        .filter(|t| !t.trim().is_empty())
        .unwrap_or_else(|| given.prompt.as_deref().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ").chars().take(60).collect())
}

/// The card's line: call, the chat it's in (me: whose started chats a running start's is found among), app: the hosts
/// and what they list.
pub fn line(call: &ToolCall, me: Option<&str>, app: &AppState) -> Option<Line> {
    let kind = kind(&call.name)?;
    // (the mesh tools' arguments: free form JSON, these fields read)
    let given: Given = serde_json::from_value(call.input.clone()).unwrap_or_default();
    let reply: Reply = call
        .output
        .as_deref()
        .filter(|_| !call.failed)
        .and_then(|text| serde_json::from_str(text).ok())
        .unwrap_or_default();
    let running = call.running();
    // (the chat as its host lists it: by its id from the reply (or what was messaged); a start's while it runs, the
    // newest chat this one started with its title, on its host)
    let sid = reply.session.clone().or_else(|| (kind == Kind::Message).then(|| given.session.clone()).flatten());
    let title_given = task_title(&given);
    let listed = app.hosts.remotes.iter().find_map(|(key, remote)| {
        let chat = match &sid {
            Some(id) => remote.chats.iter().find(|c| &c.id == id),
            None if kind == Kind::Start && running && me.is_some() => {
                let host_ok = given.host.as_deref().is_none_or(|h| h == key || remote.label() == Some(h));
                remote
                    .chats
                    .iter()
                    .filter(|c| host_ok && c.spawned_by.clone().flatten().as_deref() == me && c.title.clone().flatten().as_deref() == Some(title_given.as_str()))
                    .max_by(|a, b| {
                        let at = |c: &crate::wire::types::Session| c.created.clone().flatten().and_then(|n| n.as_f64()).unwrap_or(0.0);
                        at(a).partial_cmp(&at(b)).unwrap_or(std::cmp::Ordering::Equal)
                    })
            }
            None => None,
        }?;
        Some((key.clone(), remote, chat))
    });
    use crate::wire::types::SessionState;
    let chat_state = listed.as_ref().and_then(|(_, _, c)| c.state);
    let lost_answer = reply.lost == Some(true) && reply.sent != Some(true);
    let failed = matches!(reply.error, Some(Failed::Why(_)) | Some(Failed::Ended(true)))
        || reply.exited.is_some()
        || reply.lost == Some(true)
        || reply.interrupted.is_some()
        || reply.expired == Some(true);
    // (a message that couldn't be sent: the tool's error, as it said it; set_result's failure)
    // A reply lost after delivery is not a failure to send the message.
    let failure = (kind == Kind::Message && reply.lost != Some(true))
        .then(|| match (&reply.error, call.failed) {
            (Some(Failed::Why(why)), _) => Some(why.clone()),
            (_, true) => call.output.clone(),
            _ => None,
        })
        .flatten()
        .map(|why| why.split_whitespace().collect::<Vec<_>>().join(" "));
    // (sent since, its subscription back: nothing to say)
    let asleep = reply.waiting.is_some() && listed.as_ref().is_none_or(|(_, _, c)| crate::chat::subscription_out(c).is_some());
    let mark = if call.failed || failure.is_some() || lost_answer {
        Mark::Error
    } else if call.interrupted && call.output.is_none() {
        Mark::Interrupted
    } else if running || matches!(chat_state, Some(SessionState::Working | SessionState::Waiting)) {
        Mark::Running
    } else if failed {
        Mark::Error
    } else if asleep {
        Mark::Asleep
    } else {
        Mark::Done
    };
    let host = reply
        .host_name
        .clone()
        .or_else(|| listed.as_ref().map(|(key, r, _)| r.label().map(str::to_owned).unwrap_or_else(|| key.clone())))
        .or_else(|| given.host.clone())
        .filter(|h| !h.is_empty());
    let mut bits: Vec<String> = host.iter().cloned().collect();
    let lead = bits.len();
    let (title, slug) = match kind {
        Kind::Start => {
            let title = listed
                .as_ref()
                .and_then(|(_, _, c)| c.title.clone().flatten())
                .filter(|t| !t.is_empty())
                .or_else(|| Some(title_given.clone()).filter(|t| !t.is_empty()))
                .unwrap_or_else(|| say("report.session", &[]));
            let model = given.model.clone().or_else(|| listed.as_ref().and_then(|(_, _, c)| c.model.clone().flatten()));
            if let Some(model) = &model {
                let choices = ModelChoices::offered(app, listed.as_ref().map(|(k, _, _)| k.as_str()));
                bits.push(choices.name(model));
            }
            (title, model)
        }
        Kind::Message => {
            let title = listed
                .as_ref()
                .map(|(_, _, c)| crate::desktop::chat_title(c))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| say("mesh_card.chat", &[("id", given.session.as_deref().unwrap_or("").chars().take(8).collect::<String>().into())]).trim().to_owned());
            (title, None)
        }
    };
    let _ = lead;
    // (what became of it, if anything did: sent and not waited for says nothing)
    if call.interrupted && call.output.is_none() || reply.interrupted.is_some() {
        bits.push(say("meta.interrupted", &[]));
    } else if reply.expired == Some(true) {
        bits.push(say("mesh_card.expired", &[]));
    } else if lost_answer {
        bits.push(say("mesh_card.lost", &[]));
    } else if chat_state == Some(SessionState::Waiting) {
        bits.push(say("mesh_card.waiting", &[]));
    } else if asleep {
        bits.push(say("mesh_card.subscription", &[]));
    } else if reply.still_working == Some(true) {
        bits.push(say(if chat_state == Some(SessionState::Working) { "mesh_card.still_working" } else { "mesh_card.stopped_waiting" }, &[]));
    } else if reply.sent == Some(true) {
    } else if let Some(code) = reply.exited {
        bits.push(say("mesh_card.exited", &[("code", code.map_or_else(String::new, |c| c.to_string()).into())]));
    }
    let open = listed.as_ref().map(|(key, _, c)| HostItem { host: key.clone(), id: c.id.clone() });
    let has_chat = kind == Kind::Message || sid.is_some() || running;
    let tip = has_chat.then(|| match (&open, &host) {
        (Some(_), Some(h)) => say("mesh_card.open_on", &[("host", h.as_str().into())]),
        (Some(_), None) => say("mesh_card.open", &[]),
        (None, Some(h)) => say("mesh_card.not_listed_on", &[("host", h.as_str().into())]),
        (None, None) => say("mesh_card.not_listed", &[]),
    });
    let answer = match (&reply.answer, &reply.said_so_far) {
        (Some(a), _) if !a.is_empty() => Some((a.clone(), true)),
        (_, Some(s)) if !s.is_empty() => Some((s.clone(), false)),
        _ => None,
    };
    Some(Line {
        kind,
        mark,
        title,
        sub: bits.join(" · "),
        slug,
        open,
        tip,
        answer,
        said: given.text.unwrap_or_default(),
        host,
        failure,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, input: serde_json::Value, output: Option<&str>) -> ToolCall {
        ToolCall {
            id: "t".into(),
            name: name.into(),
            input,
            description: String::new(),
            body: String::new(),
            output: output.map(str::to_owned),
            images: Vec::new(),
            failed: false,
            ended: output.is_some(),
            interrupted: false,
            background: None,
        }
    }

    #[test]
    fn a_start_reads_as_its_title_host_and_model() {
        let app = AppState::default();
        let c = call(
            "mcp__mesh__start_session",
            serde_json::json!({"title": "Fix the build", "host": "cache", "model": "opus", "prompt": "Do it"}),
            Some(r#"{"session":"s1","host_name":"cache","answer":"Done."}"#),
        );
        let l = line(&c, Some("me"), &app).unwrap();
        assert_eq!(l.kind, Kind::Start);
        assert_eq!(l.mark, Mark::Done);
        assert_eq!(l.title, "Fix the build");
        assert_eq!(l.sub, "cache · Opus");
        assert_eq!(l.answer, Some(("Done.".into(), true)));
        assert_eq!(l.tip.as_deref(), Some("This chat on cache isn't listed here yet"));
    }

    #[test]
    fn a_lost_start_says_so_and_is_marked_failed() {
        let app = AppState::default();
        let c = call("mcp__mesh__start_session", serde_json::json!({"prompt": "Look  at\nthis"}), Some(r#"{"session":"s","answer":null,"lost":true,"said_so_far":"half","error":"gone"}"#));
        let l = line(&c, None, &app).unwrap();
        assert_eq!(l.mark, Mark::Error);
        assert_eq!(l.title, "Look at this");
        assert_eq!(l.sub, "lost the connection to its host before it answered");
        assert_eq!(l.answer, Some(("half".into(), false)));
    }

    #[test]
    fn a_start_whose_subscription_is_out_says_it_waits_until_its_back() {
        let mut app = AppState::default();
        let c = call(
            "mcp__mesh__start_session",
            serde_json::json!({"title": "Count the jars", "prompt": "Count them"}),
            Some(r#"{"session":"s","host_name":"studio","waiting":"It hasn't been sent yet","notify":true}"#),
        );
        let l = line(&c, None, &app).unwrap();
        assert_eq!((l.mark, l.sub.as_str(), l.answer), (Mark::Asleep, "studio · waiting for its subscription", None));
        let mut host = crate::hosts::Remote::new(0, "test".into(), Default::default(), crate::hosts::FoundBy::Local);
        let mut listed = |chat: &str| {
            host.chats = serde_json::from_str(chat).unwrap();
            app.hosts.remotes.insert("test".into(), host.clone());
            line(&c, None, &app).unwrap()
        };
        assert_eq!(listed(r#"[{"id":"s","state":"idle","account_disabled":true}]"#).mark, Mark::Asleep);
        assert_eq!(listed(r#"[{"id":"s","state":"working"}]"#).mark, Mark::Running);
        let sent = listed(r#"[{"id":"s","state":"idle"}]"#);
        assert_eq!((sent.mark, sent.sub.as_str()), (Mark::Done, "studio"));
    }

    #[test]
    fn lost_reply_is_not_a_send_failure_even_with_stale_waiting_state() {
        let mut app = AppState::default();
        let mut host = crate::hosts::Remote::new(0, "test".into(), Default::default(), crate::hosts::FoundBy::Local);
        host.chats = serde_json::from_str(r#"[{"id":"s","state":"waiting"}]"#).unwrap();
        app.hosts.remotes.insert("test".into(), host);
        let c = call("mcp__mesh__message_chat", serde_json::json!({"session":"s","text":"Check"}),
            Some(r#"{"session":"s","lost":true,"said_so_far":"Started","error":"disconnected"}"#));
        let l = line(&c, None, &app).unwrap();
        assert_eq!(l.mark, Mark::Error);
        assert!(l.sub.ends_with("lost the connection to its host before it answered"));
        assert!(l.failure.is_none());
        assert_eq!(l.answer, Some(("Started".into(), false)));
        let sent = call("mcp__mesh__message_chat", serde_json::json!({"session":"other","text":"Check","wait":false}),
            Some(r#"{"session":"other","sent":true,"lost":true}"#));
        let sent = line(&sent, None, &app).unwrap();
        assert!(!sent.sub.contains("before it answered"));
        assert!(sent.failure.is_none());
        let refused = call("mcp__mesh__message_chat", serde_json::json!({"session":"s","text":"Check"}),
            Some(r#"{"error":"Access denied"}"#));
        assert_eq!(line(&refused, None, &app).unwrap().failure.as_deref(), Some("Access denied"));
    }

    #[test]
    fn other_tools_arent_these() {
        assert_eq!(kind("mcp__mesh__read_chat"), None);
        assert_eq!(kind("mcp__mesh__message_chat"), Some(Kind::Message));
        assert_eq!(kind("start_session"), None);
    }
}
