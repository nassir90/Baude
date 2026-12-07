//! A mesh chat call's card (windowremote.MeshCard): a call of the mesh's tools that starts a chat on a host of the
//! mesh (start_session) or messages one (message_chat). A line as a subagent's row in the side panel is: its mark,
//! its title over a dim line (its host, its model, how the call went), Prompt (Message), ›; the whole line opens that
//! chat. Under it, once it's come, what the chat said back. A message is drawn as the chat it went to draws it: the
//! same bubble, "to" it at its top.

use serde_json::Value;

use super::tool::{ToolCall, ToolState, base};
use crate::copy::say;

/// start_session, and start_subagent: its name before, in older chats' calls.
pub const STARTS_SESSION: [&str; 2] = ["start_session", "start_subagent"];

/// Whether a tool's calls are drawn as mesh chat cards (MESH_CHAT_TOOLS).
pub fn is_mesh(name: &str) -> bool {
    name.starts_with("mcp__mesh__")
        && (STARTS_SESSION.contains(&base(name)) || base(name) == "message_chat")
}

/// The chat a mesh call started or messaged, as its host lists it (Network.sessions').
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    pub title: Option<String>,
    /// working, waiting, idle, stopped…
    pub state: Option<String>,
    pub model: Option<String>,
    /// Its Bot's name, if it's a Bot's.
    pub bot: Option<String>,
    /// Its host's name.
    pub host_name: Option<String>,
}

/// What a mesh card's line shows (refresh_header).
#[derive(Clone, Debug, PartialEq)]
pub struct Head {
    /// The mark's state: the chat's own while it works or waits, else the call's.
    pub mark: ToolState,
    pub title: String,
    /// The dim line: its host, its model (a start's), how it went, joined with " · ".
    pub sub: String,
    /// How it went alone (what's after the host in sub): a message's bubble says these after "to <title>".
    pub how: Vec<String>,
    pub host: Option<String>,
    /// There's a chat to open (›, the hand pointer).
    pub opens: bool,
    /// The line's tip: opening the chat, or that it isn't listed here yet.
    pub tip: Option<String>,
}

impl ToolCall {
    /// Whether it's a mesh chat call's card.
    pub fn is_mesh(&self) -> bool {
        is_mesh(&self.name)
    }

    /// Whether it starts a chat (Prompt), not messages one (Message).
    pub fn mesh_starts(&self) -> bool {
        STARTS_SESSION.contains(&self.base())
    }

    /// Its input's toggle: Prompt for a start, Message for a message.
    pub fn mesh_toggle(&self) -> String {
        say(
            if self.mesh_starts() {
                "common.prompt"
            } else {
                "mesh_cards.message"
            },
            &[],
        )
    }

    /// The chat it started or messaged: by the reply's id, or the one messaged.
    pub fn mesh_session(&self) -> Option<String> {
        self.mesh
            .as_ref()
            .and_then(|r| r["session"].as_str())
            .map(str::to_owned)
            .or_else(|| {
                (self.base() == "message_chat")
                    .then(|| self.input["session"].as_str().map(str::to_owned))
                    .flatten()
            })
    }

    /// Its title in the list, as meshtools gives it one (task_title): its title, else its prompt's first 60.
    pub fn mesh_task_title(&self) -> String {
        if let Some(title) = self.input["title"].as_str().filter(|t| !t.is_empty()) {
            return title.to_owned();
        }
        let prompt = self.input["prompt"].as_str().unwrap_or("");
        prompt
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(60)
            .collect()
    }

    /// Whether there's a chat to open: the one messaged, or the one started (or being started).
    pub fn mesh_has_chat(&self) -> bool {
        self.base() == "message_chat"
            || self.mesh.as_ref().is_some_and(|r| r["session"].is_string())
            || self.state == ToolState::Running
    }

    /// The mark's state (shown_state): the chat's own while it works (or waits on a question), else the call's.
    fn mesh_mark(&self, listed: Option<&Listed>) -> ToolState {
        if matches!(
            self.state,
            ToolState::Running | ToolState::Error | ToolState::Interrupted
        ) {
            return self.state;
        }
        if listed.is_some_and(|l| matches!(l.state.as_deref(), Some("working" | "waiting"))) {
            return ToolState::Running;
        }
        let r = self.mesh.as_ref();
        let failed = r.is_some_and(|r| {
            !r["error"].is_null()
                || !r["exited"].is_null()
                || truthy(&r["lost"])
                || truthy(&r["interrupted"])
                || truthy(&r["expired"])
        });
        if failed {
            ToolState::Error
        } else {
            ToolState::Done
        }
    }

    /// Its line as refresh_header draws it, the chat as its host lists it if that's known here.
    pub fn mesh_head(&self, listed: Option<&Listed>) -> Head {
        let empty = Value::Null;
        let r = self.mesh.as_ref().unwrap_or(&empty);
        let host = r["host_name"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| listed.and_then(|l| l.host_name.clone()))
            .or_else(|| self.input["host"].as_str().map(str::to_owned))
            .filter(|h| !h.is_empty());
        let mut bits: Vec<String> = host.iter().cloned().collect();
        let lead = bits.len();
        let title = if self.mesh_starts() {
            let model = self.input["model"]
                .as_str()
                .map(str::to_owned)
                .or_else(|| listed.and_then(|l| l.model.clone()))
                .map(|m| crate::models::display_name(&m, None));
            bits.extend(model);
            listed
                .and_then(|l| l.title.clone())
                .filter(|t| !t.is_empty())
                .or_else(|| Some(self.mesh_task_title()).filter(|t| !t.is_empty()))
                .unwrap_or_else(|| say("report.session", &[]))
        } else {
            let id: String = self.input["session"]
                .as_str()
                .unwrap_or("")
                .chars()
                .take(8)
                .collect();
            listed
                .and_then(|l| l.bot.clone().or_else(|| l.title.clone()))
                .filter(|t| !t.is_empty())
                .unwrap_or_else(|| {
                    say("mesh_cards.chat", &[("id", id.into())])
                        .trim()
                        .to_owned()
                })
        };
        let listed_state = listed.and_then(|l| l.state.as_deref());
        if self.state == ToolState::Interrupted || truthy(&r["interrupted"]) {
            bits.push(say("meta.interrupted", &[]));
        } else if truthy(&r["expired"]) {
            bits.push(say("mesh_cards.expired", &[]));
        } else if self.decision == Some(super::tool::Decision::Denied) {
            bits.push(say("tool_calls.denied", &[]));
        } else if listed_state == Some("waiting") {
            bits.push(say("mesh_cards.waiting", &[]));
        } else if truthy(&r["still_working"]) {
            bits.push(say(
                if listed_state != Some("working") {
                    "mesh_cards.stopped_waiting"
                } else {
                    "mesh_cards.still_working"
                },
                &[],
            ));
        } else if truthy(&r["sent"]) {
            // (sent, not waited for: nothing to say)
        } else if !r["exited"].is_null() {
            let code = match &r["exited"] {
                Value::String(s) => s.clone(),
                other => other.to_string(),
            };
            bits.push(say("mesh_cards.exited", &[("code", code.into())]));
        } else if truthy(&r["lost"]) {
            bits.push(say("mesh_cards.lost", &[]));
        }
        let opens = self.mesh_has_chat();
        let tip = opens.then(|| match (listed.is_some(), &host) {
            (true, Some(h)) => say("mesh_cards.open_on", &[("host", h.as_str().into())]),
            (true, None) => say("mesh_cards.open", &[]),
            (false, Some(h)) => say("mesh_cards.not_listed_on", &[("host", h.as_str().into())]),
            (false, None) => say("mesh_cards.not_listed", &[]),
        });
        Head {
            mark: if self.asking.is_some() {
                ToolState::Done
            } else {
                self.mesh_mark(listed)
            },
            title,
            sub: bits.join(" · "),
            how: bits[lead..].to_vec(),
            host,
            opens,
            tip,
        }
    }

    /// What the chat said back: its answer (true), or what it had said so far when the wait ran out (false).
    pub fn mesh_answer(&self) -> Option<(String, bool)> {
        let r = self.mesh.as_ref()?;
        if let Some(answer) = r["answer"].as_str().filter(|a| !a.is_empty()) {
            return Some((answer.to_owned(), true));
        }
        r["said_so_far"]
            .as_str()
            .filter(|a| !a.is_empty())
            .map(|a| (a.to_owned(), false))
    }

    /// What a message said (message_chat's text): drawn in its bubble.
    pub fn mesh_said(&self) -> String {
        self.input["text"].as_str().unwrap_or("").to_owned()
    }

    /// Its result taken in (MeshCard.set_result): the tool's JSON reply kept; a message that couldn't be sent is an
    /// error with why under its bubble. False: not a reply of its own (refused, or failed as the tool said it):
    /// taken as any call's result is.
    pub(super) fn mesh_result(&mut self, text: &str, is_error: bool) -> bool {
        let reply = if is_error {
            None
        } else {
            serde_json::from_str::<Value>(text).ok()
        };
        let failed = is_error || reply.as_ref().is_some_and(|r| r["error"].is_string());
        if failed && self.base() == "message_chat" {
            let why = reply
                .as_ref()
                .and_then(|r| r["error"].as_str())
                .unwrap_or(text);
            let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
            self.failure = Some(if why.is_empty() {
                say("senders.not_sent", &[])
            } else {
                why
            });
            self.state = ToolState::Error;
            return true;
        }
        match reply {
            Some(reply) if reply.is_object() => {
                self.mesh = Some(reply);
                self.state = ToolState::Done;
                true
            }
            _ => false,
        }
    }
}

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null | Value::Bool(false) => false,
        Value::String(s) => !s.is_empty(),
        Value::Number(n) => n.as_f64() != Some(0.0),
        _ => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn call(name: &str, input: Value) -> ToolCall {
        let mut c = ToolCall::new("t", name);
        c.input = input;
        c
    }

    #[test]
    fn a_start_reads_as_its_chat() {
        let mut c = call(
            "mcp__mesh__start_session",
            json!({"title": "Fix the loader", "host": "studio", "model": "claude-opus-5-5", "prompt": "x"}),
        );
        assert!(c.is_mesh() && c.mesh_starts());
        assert_eq!(c.mesh_toggle(), "Prompt");
        let head = c.mesh_head(None);
        assert_eq!(head.title, "Fix the loader");
        assert_eq!(head.sub, "studio · Opus 5.5");
        assert_eq!(head.mark, ToolState::Running);
        assert_eq!(
            head.tip.as_deref(),
            Some("This chat on studio isn't listed here yet")
        );
        assert!(c.mesh_result(
            r#"{"session": "s1", "host_name": "studio", "answer": "Done."}"#,
            false
        ));
        let listed = Listed {
            title: Some("Loader fix".into()),
            state: Some("idle".into()),
            ..Default::default()
        };
        let head = c.mesh_head(Some(&listed));
        assert_eq!(
            (head.title.as_str(), head.mark),
            ("Loader fix", ToolState::Done)
        );
        assert_eq!(head.tip.as_deref(), Some("Open this chat on studio"));
        assert_eq!(c.mesh_answer(), Some(("Done.".into(), true)));
        assert_eq!(c.mesh_session().as_deref(), Some("s1"));
    }

    #[test]
    fn a_message_says_how_it_went() {
        let mut c = call(
            "mcp__mesh__message_chat",
            json!({"session": "abcdef123456", "text": "Hello"}),
        );
        assert_eq!(c.mesh_toggle(), "Message");
        assert!(c.mesh_result(r#"{"still_working": true, "said_so_far": "Half"}"#, false));
        let head = c.mesh_head(None);
        assert_eq!(head.title, "Chat abcdef12");
        assert_eq!(head.how, ["stopped waiting for it"]);
        assert_eq!(c.mesh_answer(), Some(("Half".into(), false)));
        let mut c = call("mcp__mesh__message_chat", json!({"session": "x"}));
        assert!(c.mesh_result(r#"{"error": "no such   chat"}"#, false));
        assert_eq!(
            (c.failure.as_deref(), c.state),
            (Some("no such chat"), ToolState::Error)
        );
    }
}

/// The chat a mesh call started or messaged, as the hosts here list it (MeshCard.listing): by its id (the reply's,
/// or the one messaged); a start's still being made, by its title, the newest of those chat me started on its host
/// that no other card has (taken: the ids other cards found).
pub fn listing(
    app: &crate::state::AppState,
    call: &ToolCall,
    me: Option<&str>,
    taken: &[String],
) -> Option<(crate::state::HostItem, Listed)> {
    let of = |remote: &crate::hosts::Remote, s: &baude_wire::types::Session| Listed {
        title: s.title.clone().flatten(),
        state: s
            .state
            .and_then(|st| serde_json::to_value(st).ok())
            .and_then(|v| v.as_str().map(str::to_owned)),
        model: s.model.clone().flatten(),
        bot: s.bot.clone().flatten().map(|b| b.name),
        host_name: remote.label().map(str::to_owned),
    };
    if let Some(id) = call.mesh_session() {
        return app.hosts.remotes.values().find_map(|remote| {
            let s = remote.chats.iter().find(|s| s.id == id)?;
            Some((
                crate::state::HostItem {
                    host: remote.key.clone(),
                    id: id.clone(),
                },
                of(remote, s),
            ))
        });
    }
    let me = me?;
    if !call.mesh_starts() || call.state != ToolState::Running || !call.input_whole {
        return None;
    }
    let (title, host) = (call.mesh_task_title(), call.input["host"].as_str());
    app.hosts
        .remotes
        .values()
        .filter(|remote| {
            host.is_none_or(|h| {
                remote.label() == Some(h) || remote.info.as_ref().is_some_and(|i| i.id == h)
            })
        })
        .flat_map(|remote| remote.chats.iter().map(move |s| (remote, s)))
        .filter(|(_, s)| {
            s.spawned_by.clone().flatten().as_deref() == Some(me)
                && s.title.clone().flatten().as_deref() == Some(title.as_str())
                && !taken.contains(&s.id)
        })
        .max_by(|a, b| {
            let created = |s: &baude_wire::types::Session| {
                s.created
                    .clone()
                    .flatten()
                    .and_then(|n| n.as_f64())
                    .unwrap_or(0.0)
            };
            created(a.1).total_cmp(&created(b.1))
        })
        .map(|(remote, s)| {
            (
                crate::state::HostItem {
                    host: remote.key.clone(),
                    id: s.id.clone(),
                },
                of(remote, s),
            )
        })
}
