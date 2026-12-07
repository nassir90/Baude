//! A call of the mesh's own tools that starts a session on a host of the mesh, or messages a chat there, as a chat's
//! transcript shows it (windowremote.MeshCard): its title over its host and model (and what's become of it), a mark
//! following the chat's own state as its host lists it, the chat it opens, and what the chat said back. Each frontend
//! draws it. schema/ui MeshCard.element.

use std::collections::BTreeSet;

use baude_wire::types::{Session, SessionState};
use serde_json::Value;

use crate::{
    copy::say,
    history::{ChatBlock, ToolCall},
    inbox::{flat, host_label},
    models::{ModelChoices, display_name},
    state::{AppState, HostItem},
};

/// Its tool's name without the mesh server's prefix, if it's one drawn as a mesh card.
pub fn base(name: &str) -> Option<&str> {
    let base = name.strip_prefix("mcp__mesh__")?;
    matches!(base, "start_session" | "start_subagent" | "message_chat").then_some(base)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Mark {
    Running,
    Done,
    Error,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MeshCard {
    /// start_session's (else message_chat's: drawn as a bubble to that chat).
    pub starts: bool,
    pub title: String,
    /// Under the title: its host, its model, and what's become of it, " · " between (what it is, its icon says).
    pub line: String,
    pub mark: Mark,
    /// The chat it opens, as its host lists it (None: not listed here yet).
    pub chat: Option<HostItem>,
    /// Whether there's a chat to open (listed or not yet).
    pub openable: bool,
    /// What the line says on hover.
    pub tip: Option<String>,
    /// What the chat said back; partial: it hadn't finished ("What it had said so far").
    pub answer: Option<String>,
    pub partial: bool,
    /// message_chat's: what was said, its bubble's header ("to X on host · …"), and why it couldn't be sent.
    pub said: String,
    pub to: String,
    pub failure: Option<String>,
    /// The model's id, as the line's tooltip.
    pub model_id: Option<String>,
}

fn reply_of(call: &ToolCall) -> Option<serde_json::Map<String, Value>> {
    if call.failed {
        return None;
    }
    serde_json::from_str::<Value>(call.output.as_deref()?).ok()?.as_object().cloned()
}

/// What a start_session call titles its session (meshtools: its title, else its prompt's first 60 characters).
fn task_title(input: &Value) -> String {
    input["title"].as_str().filter(|t| !t.is_empty()).map(str::to_owned).unwrap_or_else(|| {
        let words = input["prompt"].as_str().unwrap_or("").split_whitespace().collect::<Vec<_>>().join(" ");
        words.chars().take(60).collect()
    })
}

fn find<'a>(app: &'a AppState, id: &str) -> Option<(&'a crate::hosts::Remote, &'a Session)> {
    app.hosts.remotes.values().find_map(|r| Some((r, r.chats.iter().find(|c| c.id == id)?)))
}

/// Each block's mesh card (None for a block that isn't one), me the chat they're in.
pub fn cards(blocks: &[ChatBlock], me: Option<&HostItem>, app: &AppState) -> Vec<Option<MeshCard>> {
    let mut claimed: BTreeSet<String> = BTreeSet::new();
    blocks
        .iter()
        .map(|block| match block {
            ChatBlock::Tool(call) if base(&call.name).is_some() => Some(card(call, me, app, &mut claimed)),
            _ => None,
        })
        .collect()
}

fn card(call: &ToolCall, me: Option<&HostItem>, app: &AppState, claimed: &mut BTreeSet<String>) -> MeshCard {
    let base = base(&call.name).unwrap_or("");
    let starts = base != "message_chat";
    let input = &call.input;
    let reply = reply_of(call).unwrap_or_default();
    let running = call.output.is_none();
    let text = |k: &str| reply.get(k).and_then(Value::as_str);
    // the chat as its host lists it: by its id (the reply's, or the one messaged); a session being started, by its
    // title among the chats this one started (one no other card's taken)
    let sid = text("session").map(str::to_owned).or_else(|| (!starts).then(|| input["session"].as_str().map(str::to_owned)).flatten());
    let listed = match &sid {
        Some(sid) => find(app, sid),
        None if starts && running => me.and_then(|me| {
            let title = task_title(input);
            let host = input["host"].as_str();
            app.hosts
                .remotes
                .values()
                .flat_map(|r| r.chats.iter().map(move |c| (r, c)))
                .filter(|(r, c)| {
                    flat(&c.spawned_by).is_some_and(|by| *by == me.id)
                        && flat(&c.title).is_some_and(|t| *t == title)
                        && !claimed.contains(&c.id)
                        && host.is_none_or(|h| r.id() == Some(h) || host_label(r) == h || r.key == h)
                })
                .max_by(|a, b| {
                    let at = |c: &Session| flat(&c.created).and_then(|n| n.as_f64()).unwrap_or(0.);
                    at(a.1).total_cmp(&at(b.1))
                })
        }),
        None => None,
    };
    if let Some((_, c)) = listed {
        claimed.insert(c.id.clone());
    }
    let state = listed.and_then(|(_, c)| c.state);
    let failed_reply = ["error", "lost", "interrupted", "expired"].iter().any(|k| reply.get(*k).is_some_and(|v| !v.is_null() && v != &Value::Bool(false)))
        || reply.get("exited").is_some_and(|v| !v.is_null());
    let mark = if running || matches!(state, Some(SessionState::Working | SessionState::Waiting)) {
        Mark::Running
    } else if call.failed || failed_reply {
        Mark::Error
    } else {
        Mark::Done
    };
    let remote = listed.map(|(r, _)| r);
    let host = text("host_name")
        .map(str::to_owned)
        .or_else(|| remote.map(host_label))
        .or_else(|| input["host"].as_str().map(str::to_owned));
    let mut bits: Vec<String> = host.iter().cloned().collect();
    let lead = bits.len();
    let mut model_id = None;
    let title = if starts {
        let model = input["model"].as_str().map(str::to_owned).or_else(|| listed.and_then(|(_, c)| flat(&c.model).cloned()));
        if let Some(model) = model {
            let listed_models: Vec<Value> = remote
                .and_then(|r| r.info.as_ref()?.models.as_ref())
                .map(|m| m.iter().map(|m| Value::Object(m.clone().into_iter().collect())).collect())
                .unwrap_or_default();
            let choices = ModelChoices::new(&listed_models);
            let found = choices.find(Some(&model));
            model_id = Some(found.and_then(|c| c.resolved.clone()).unwrap_or_else(|| model.clone()));
            bits.push(found.map_or_else(|| display_name(&model), |c| c.label.clone()));
        }
        listed
            .and_then(|(_, c)| flat(&c.title).cloned())
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| Some(task_title(input)).filter(|t| !t.is_empty()).unwrap_or_else(|| "Session".into()))
    } else {
        listed
            .and_then(|(_, c)| flat(&c.bot).map(|b| b.name.clone()).or_else(|| flat(&c.title).cloned()))
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| {
                let id: String = input["session"].as_str().unwrap_or("").chars().take(8).collect();
                format!("Chat {id}").trim().to_owned()
            })
    };
    let flag = |k: &str| reply.get(k).is_some_and(|v| v.as_bool() == Some(true) || (!v.is_null() && !v.is_boolean()));
    if flag("interrupted") {
        bits.push("interrupted".into());
    } else if flag("expired") {
        bits.push("the wait ran out".into());
    } else if state == Some(SessionState::Waiting) {
        bits.push("waiting for an answer".into());
    } else if flag("still_working") {
        bits.push(if state == Some(SessionState::Working) { "still working" } else { "stopped waiting for it" }.into());
    } else if flag("sent") {
        // (sent, not waited for: nothing to say)
    } else if let Some(code) = reply.get("exited").filter(|v| !v.is_null()) {
        bits.push(format!("its claude exited ({code})"));
    } else if flag("lost") {
        bits.push("lost the connection to its host before it answered".into());
    }
    let answer = text("answer").or_else(|| text("said_so_far")).filter(|s| !s.is_empty()).map(str::to_owned);
    let partial = answer.is_some() && text("answer").is_none_or(str::is_empty);
    let openable = !starts || sid.is_some() || running;
    let chat = listed.map(|(r, c)| HostItem { host: r.key.clone(), id: c.id.clone() });
    let at = host.as_deref().map(|h| format!(" on {h}")).unwrap_or_default();
    let tip = openable.then(|| {
        if chat.is_some() { format!("Open this chat{at}") } else { format!("This chat{at} isn't listed here yet") }
    });
    let failure = (!starts && (call.failed || text("error").is_some())).then(|| {
        let why = text("error").map(str::to_owned).unwrap_or_else(|| call.output.clone().unwrap_or_default());
        Some(why.split_whitespace().collect::<Vec<_>>().join(" ")).filter(|w| !w.is_empty()).unwrap_or_else(|| say("senders.not_sent", &[]))
    });
    let mut after: Vec<String> = bits[lead..].to_vec();
    if failure.is_some() {
        after.push(say("senders.not_sent", &[]));
    }
    if running && !starts {
        after.push(say(if input["wait"] == Value::Bool(false) { "senders.sending" } else { "senders.waiting_answer" }, &[]));
    }
    let who = say("senders.to_who", &[("who", title.clone().into())]);
    let to = std::iter::once(match &host {
        Some(h) => say("senders.on", &[("who", who.into()), ("where", h.clone().into())]),
        None => who,
    })
    .chain(after)
    .collect::<Vec<_>>()
    .join(" · ");
    MeshCard {
        starts,
        title,
        line: bits.join(" · "),
        mark: if failure.is_some() { Mark::Error } else { mark },
        chat,
        openable,
        tip,
        answer,
        partial,
        said: input["text"].as_str().unwrap_or("").to_owned(),
        to,
        failure,
        model_id: starts.then_some(model_id).flatten(),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn call(name: &str, input: Value, output: Option<&str>) -> ChatBlock {
        ChatBlock::Tool(ToolCall {
            id: "t".into(),
            name: name.into(),
            input,
            description: String::new(),
            body: String::new(),
            output: output.map(str::to_owned),
            failed: false,
        })
    }

    #[test]
    fn started_and_messaged() {
        let app = AppState::default();
        let blocks = [
            call("mcp__mesh__start_session", json!({"title": "Port it", "host": "lab-mac", "model": "claude-opus-4-7"}), None),
            call("mcp__mesh__message_chat", json!({"session": "abcdef123456", "text": "hi"}),
                 Some(r#"{"session": "abcdef123456", "host_name": "lab-mac", "lost": true}"#)),
            call("Bash", json!({"command": "ls"}), Some("a")),
        ];
        let cards = cards(&blocks, None, &app);
        let started = cards[0].as_ref().unwrap();
        assert_eq!((started.title.as_str(), started.line.as_str(), started.mark), ("Port it", "lab-mac · Opus 4.7", Mark::Running));
        assert!(started.openable && started.chat.is_none());
        let messaged = cards[1].as_ref().unwrap();
        assert_eq!(messaged.title, "Chat abcdef12");
        assert_eq!(messaged.line, "lab-mac · lost the connection to its host before it answered");
        assert_eq!(messaged.mark, Mark::Error);
        assert!(cards[2].is_none());
    }
}
