//! Meta's conversation, for a head whose Meta runs on one of its hosts (the phone's Meta.kt; the desktop's meta.py
//! runs claude itself): what's said each way, its tool calls with what they came to, the turn going, and what the
//! host's session is sent: the first message with the app's index and what was said before, then each message with
//! what the user did to Meta's actions since. Kept by the head with Meta's journal, so it outlives a reload.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{chat::context_count, metaagent, metatools::Called};

/// What was said before, at most, sent to a session started again (meta.EARLIER_LIMIT).
pub const EARLIER_LIMIT: usize = 16_000;
/// A tool's answer as its card keeps it, at most.
const RESULT_KEEP: usize = 4_000;
/// Meta's model unless one's picked (meta.MODEL).
pub const MODEL: &str = "haiku";

/// A tool call of Meta's, as its card shows it: the call, its answer, and what it showed and did here.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Call {
    /// Claude's id for it (tool_use's).
    pub id: String,
    pub name: String,
    pub input: Value,
    pub result: Option<String>,
    pub failed: bool,
    /// What its tool came to here (Meta's own tools): the chats shown, the actions taken.
    pub called: Option<Called>,
}

/// A line of the conversation.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Line {
    You {
        text: String,
    },
    Bot {
        text: String,
    },
    /// Said by the app: the session ended, a reply missed.
    Note {
        text: String,
    },
    Error {
        text: String,
    },
    Call(Call),
}

/// Meta's conversation and its session on a host.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub lines: Vec<Line>,
    /// The host its session's on, and the session (None till it's started, and once it's ended).
    pub host: Option<String>,
    pub session: Option<String>,
    /// The model, effort and Run commands it was started with: another, and the next message starts it again.
    pub started_with: String,
    /// A turn going: Meta's working.
    pub thinking: bool,
    /// Its context in use, as the foot's meter says it ("12k", and how full).
    pub context: Option<(String, f64)>,
    /// Calls of Meta's that ran here after its host had told Meta they failed: said with the next message.
    pub late: Vec<String>,
    /// How many of its session's live frames have been read (they're read again from the start after a reload).
    #[serde(skip)]
    pub heard: usize,
    /// The starts sent so far (a start's answer is taken only if it's the last's), and whether one's awaited.
    #[serde(skip)]
    pub starts: u64,
    #[serde(skip)]
    pub starting: bool,
    /// What was written while a start was awaited: sent to the session once it's started.
    #[serde(skip)]
    pub held: Vec<String>,
    /// Its session's live frames' clear count when they were read (Transcript::cleared).
    #[serde(skip)]
    pub heard_cleared: Option<u64>,
}

fn trimmed(text: &str, most: usize) -> String {
    if text.len() <= most {
        return text.to_owned();
    }
    let mut cut = most;
    while !text.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}…", &text[..cut])
}

impl Conversation {
    /// What was said before this session (meta.earlier_said), the newest as far back as EARLIER_LIMIT.
    pub fn earlier(&self) -> String {
        let mut lines = Vec::new();
        let mut size = 0;
        for line in self.lines.iter().rev() {
            let (who, text) = match line {
                Line::You { text } => ("User", text),
                Line::Bot { text } => (metaagent::NAME_SAID, text),
                _ => continue,
            };
            size += text.len();
            if size > EARLIER_LIMIT && !lines.is_empty() {
                break;
            }
            lines.push(format!("{who}: {text}"));
        }
        if lines.is_empty() {
            return String::new();
        }
        lines.reverse();
        format!(
            "<earlier_conversation>\n{}\n</earlier_conversation>\n\n",
            lines.join("\n\n")
        )
    }

    /// What goes with the user's next message: what they did to Meta's actions (told), and calls that ran late.
    fn since(&mut self, told: String) -> String {
        let mut parts = Vec::new();
        if !told.is_empty() {
            parts.push(told);
        }
        if !self.late.is_empty() {
            let late: Vec<String> = self.late.drain(..).map(|l| format!("- {l}")).collect();
            parts.push(format!(
                "(While the app was away, these calls of yours did run after all, though you were told they failed; \
                 they're done, so don't do them again:\n{})",
                late.join("\n")
            ));
        }
        parts.iter().map(|p| format!("{p}\n\n")).collect()
    }

    /// The user's message put in the conversation; what's sent with it: a new session's start (with how it's
    /// started: started_with) if there's none on host, else the input for the session there. told: what the user
    /// did to Meta's actions since its last message (Journal::turn).
    /// None: a start's awaited; what's written goes to the session once it's started (Conversation::started).
    pub fn send(&mut self, text: &str, told: String, start: &Start) -> Option<Value> {
        let since = self.since(told);
        self.lines.push(Line::You {
            text: text.to_owned(),
        });
        self.thinking = true;
        let same =
            self.host.as_deref() == Some(start.host.as_str()) && self.started_with == start.with();
        if same && self.starting && self.session.is_none() {
            self.held.push(format!("{since}{text}"));
            return None;
        }
        Some(match self.session.clone().filter(|_| same) {
            Some(session) => input(&session, &format!("{since}{text}")),
            None => {
                let earlier = self.earlier_before_last();
                self.host = Some(start.host.clone());
                self.session = None;
                self.heard = 0;
                self.heard_cleared = None;
                self.started_with = start.with();
                self.starts += 1;
                self.starting = true;
                self.held.clear();
                start.request(&format!("{}\n\n{earlier}{since}{text}", start.index))
            }
        })
    }

    /// What was said before the message just put in (that one's the prompt itself).
    fn earlier_before_last(&self) -> String {
        let mut without = self.clone();
        without.lines.pop();
        without.earlier()
    }

    /// A host started a session for it, for start number start (Conversation::starts once it was sent): taken if
    /// it's the last start sent, on this conversation's host (one answered after a new conversation, another start,
    /// or another host's isn't). Some: taken, with the inputs for what was written meanwhile; None: to be stopped.
    pub fn started(&mut self, host: &str, start: u64, session: String) -> Option<Vec<Value>> {
        if self.host.as_deref() != Some(host) || self.session.is_some() || start != self.starts {
            return None;
        }
        self.starting = false;
        let held = std::mem::take(&mut self.held);
        let inputs = held.iter().map(|text| input(&session, text)).collect();
        self.session = Some(session);
        self.heard = 0;
        self.heard_cleared = None;
        Some(inputs)
    }

    /// The host said where its session stands as it's attached again: not at a turn, none's going.
    pub fn attached(&mut self, at_turn: bool) {
        if !at_turn {
            self.thinking = false;
        }
    }

    /// Its session couldn't be started or sent to, or ended: said, and the next message starts one again.
    pub fn failed(&mut self, why: String) {
        self.thinking = false;
        self.starting = false;
        self.held.clear();
        self.session = None;
        self.lines.push(Line::Error { text: why });
    }

    /// Its session ended on its host (gone after its grace, or stopped): the next message starts another.
    pub fn ended(&mut self, note: String) {
        if self.session.take().is_some() {
            self.thinking = false;
            self.lines.push(Line::Note { text: note });
        }
    }

    /// A new conversation (Rotate): what its host's to be sent to let its session go, if it had one.
    pub fn rotate(&mut self) -> Option<(String, [Value; 2])> {
        let gone = self
            .host
            .clone()
            .zip(self.session.clone())
            .map(|(host, session)| (host, let_go(&session)));
        *self = Self::default();
        gone
    }

    /// A message of its session's agent heard (a claude frame's msg): its text, tool calls and their answers, its
    /// context, and the turn's end. True when the turn ended.
    pub fn heard(&mut self, msg: &Value) -> bool {
        let top = msg.get("parent_tool_use_id").is_none_or(Value::is_null);
        match msg["type"].as_str() {
            Some("assistant") if top => {
                for block in msg["message"]["content"].as_array().into_iter().flatten() {
                    match block["type"].as_str() {
                        Some("text") => {
                            let text = block["text"].as_str().unwrap_or_default().trim();
                            if !text.is_empty() {
                                self.lines.push(Line::Bot {
                                    text: text.to_owned(),
                                });
                            }
                        }
                        Some("tool_use") => {
                            let id = block["id"].as_str().unwrap_or_default().to_owned();
                            if !self
                                .lines
                                .iter()
                                .any(|l| matches!(l, Line::Call(c) if c.id == id))
                            {
                                self.lines.push(Line::Call(Call {
                                    id,
                                    name: block["name"].as_str().unwrap_or_default().to_owned(),
                                    input: block["input"].clone(),
                                    ..Call::default()
                                }));
                            }
                        }
                        _ => {}
                    }
                }
                if let Some(context) = context_count(&msg["message"]["usage"]) {
                    self.context = Some(context);
                }
            }
            Some("user") if top => {
                for block in msg["message"]["content"].as_array().into_iter().flatten() {
                    if block["type"] != "tool_result" {
                        continue;
                    }
                    let content = &block["content"];
                    let said = match content.as_array() {
                        Some(parts) => parts
                            .iter()
                            .filter_map(|p| p["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n"),
                        None => content.as_str().unwrap_or_default().to_owned(),
                    };
                    let id = block["tool_use_id"].as_str().unwrap_or_default();
                    if let Some(call) = self.call_mut(|c| c.id == id) {
                        call.result = Some(trimmed(&said, RESULT_KEEP));
                        call.failed = block["is_error"] == true;
                    }
                }
            }
            Some("result") => {
                self.thinking = false;
                if msg["is_error"] == true {
                    let text = msg["result"]
                        .as_str()
                        .filter(|r| !r.trim().is_empty())
                        .map(str::to_owned);
                    self.lines.push(Line::Error {
                        text: text.unwrap_or_else(|| crate::copy::say("meta.claude_error", &[])),
                    });
                }
                return true;
            }
            _ => {}
        }
        false
    }

    fn call_mut(&mut self, matches: impl Fn(&Call) -> bool) -> Option<&mut Call> {
        self.lines.iter_mut().rev().find_map(|line| match line {
            Line::Call(call) if matches(call) => Some(call),
            _ => None,
        })
    }

    /// What one of Meta's own tools came to, on its card (the newest call of it with those arguments not yet given
    /// one; claude's tool_use comes before the call reaches the head).
    pub fn called(&mut self, name: &str, args: &Value, called: Called) {
        let full = format!("mcp__{}__{name}", metaagent::NAME);
        if let Some(call) =
            self.call_mut(|c| c.name == full && c.input == *args && c.called.is_none())
        {
            call.called = Some(called);
        }
    }
}

/// A session of Meta's let go: its turn stopped, and, detached by its head, dropped at once rather than kept for its
/// grace (Meta.kt does the same).
pub fn let_go(session: &str) -> [Value; 2] {
    [
        json!({"op": "stop", "session": session}),
        json!({"op": "detach", "session": session}),
    ]
}

/// A message for a session.
fn input(session: &str, text: &str) -> Value {
    json!({"op": "input", "session": session,
           "msg": {"type": "user", "message": {"role": "user", "content": text}}})
}

/// How Meta's session is started on a host (Meta.kt send): its model, effort, whether it runs commands, and the
/// app's index for its first message.
pub struct Start {
    pub host: String,
    pub model: String,
    pub effort: Option<String>,
    pub commands: bool,
    pub index: String,
    /// The app, as Meta's told it's in: "Baude for the Web".
    pub app: String,
}

impl Start {
    fn with(&self) -> String {
        format!(
            "{}|{}|{}",
            self.model,
            self.effort.as_deref().unwrap_or_default(),
            self.commands
        )
    }

    /// The host's start: a session kept nowhere (ephemeral) that waits for the head a while (grace), titled Meta,
    /// attached, Meta's tools relayed back to the head (app_tools); Claude Code's own that act only with Run commands.
    pub fn request(&self, prompt: &str) -> Value {
        let mut system = metaagent::system(&self.app, metaagent::WHAT);
        if self.commands {
            system += metaagent::COMMANDS_SYSTEM;
        }
        let mut start = json!({
            "op": "start", "prompt": prompt, "cwd": "~", "model": self.model,
            "mode": if self.commands { "auto" } else { "default" },
            "ephemeral": true, "grace": metaagent::GRACE_S, "title": metaagent::NAME_SAID, "system": system,
            "allowed_tools": metaagent::READ_TOOLS, "attach": true, "answers": false,
            // (no page answers its permission asks yet: one is told no at once rather than left waiting)
            "ask_timeout": 1, "ask_default": "deny",
            "app_tools": [metaagent::NAME],
        });
        if !self.commands {
            start["disallowed_tools"] = json!(metaagent::COMMAND_TOOLS);
        }
        if let Some(effort) = &self.effort {
            start["effort"] = json!(effort);
        }
        start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn start() -> Start {
        Start {
            host: "h".into(),
            model: MODEL.into(),
            effort: None,
            commands: false,
            index: "index".into(),
            app: "Baude for the Web".into(),
        }
    }

    /// A conversation taken through starts, inputs, frames and ends in any order keeps its invariants: a session
    /// only on the host it was started on, every tool answer on its own call, and a restart told what was said.
    #[test]
    fn any_order_of_events() {
        let mut seed: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for _ in 0..200 {
            let mut c = Conversation::default();
            let mut ids = 0;
            for _ in 0..40 {
                match next(7) {
                    0 | 1 => {
                        let was_starting = c.starting && c.session.is_none();
                        let Some(sent) =
                            c.send(&format!("m{}", next(100)), String::new(), &start())
                        else {
                            assert!(was_starting && !c.held.is_empty());
                            continue;
                        };
                        if c.session.is_none() {
                            assert_eq!(sent["op"], "start");
                            assert_eq!(sent["ephemeral"], true);
                            assert_eq!(sent["app_tools"], json!(["meta"]));
                            let said = c
                                .lines
                                .iter()
                                .filter(|l| matches!(l, Line::You { .. }))
                                .count();
                            if said > 1 {
                                assert!(
                                    sent["prompt"]
                                        .as_str()
                                        .unwrap()
                                        .contains("<earlier_conversation>")
                                );
                            }
                        } else {
                            assert_eq!(sent["op"], "input");
                        }
                    }
                    2 => {
                        let host = if next(4) == 0 { "other" } else { "h" };
                        let start = c.starts.saturating_sub(next(2));
                        let fresh = c.session.is_none()
                            && start == c.starts
                            && host == "h"
                            && c.host.is_some();
                        let held = c.held.len();
                        match c.started(host, start, format!("s{}", next(5))) {
                            Some(inputs) => {
                                assert!(fresh);
                                assert_eq!(inputs.len(), held);
                                assert!(c.held.is_empty() && !c.starting);
                            }
                            None => assert!(!fresh),
                        }
                    }
                    3 => {
                        ids += 1;
                        c.heard(&json!({"type": "assistant", "message": {"content": [
                            {"type": "text", "text": "ok"},
                            {"type": "tool_use", "id": format!("t{ids}"), "name": "mcp__meta__undo", "input": {"action": "last"}}]}}));
                    }
                    4 => {
                        let id = format!("t{}", next(ids + 1));
                        c.heard(&json!({"type": "user", "message": {"content": [
                            {"type": "tool_result", "tool_use_id": id, "content": "done", "is_error": next(2) == 0}]}}));
                        for line in &c.lines {
                            if let Line::Call(call) = line {
                                assert!(call.result.is_none() || call.id.starts_with('t'));
                            }
                        }
                    }
                    5 => c.ended("ended".into()),
                    _ => {
                        assert!(c.heard(&json!({"type": "result", "is_error": false})));
                        assert!(!c.thinking);
                    }
                }
                if c.session.is_some() {
                    assert_eq!(c.host.as_deref(), Some("h"));
                }
            }
        }
    }

    /// Another model starts the session again, told what was said; the same one sends to it.
    #[test]
    fn another_model_starts_again() {
        let mut c = Conversation::default();
        c.send("one", String::new(), &start());
        // (written while the start's awaited: sent once it's started)
        assert!(c.send("one more", String::new(), &start()).is_none());
        assert_eq!(
            c.started("h", c.starts, "s".into()).map(|i| i.len()),
            Some(1)
        );
        c.heard(&json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "two"}]}}));
        assert_eq!(
            c.send("three", String::new(), &start()).unwrap()["op"],
            "input"
        );
        let other = Start {
            model: "sonnet".into(),
            ..start()
        };
        let sent = c
            .send("four", "(The user undid your action a1: x.)".into(), &other)
            .unwrap();
        assert_eq!(sent["op"], "start");
        let prompt = sent["prompt"].as_str().unwrap();
        for said in [
            "User: one",
            "two",
            "User: three",
            "undid your action a1",
            "four",
        ] {
            assert!(prompt.contains(said), "{said} in {prompt}");
        }
        assert!(!prompt.contains("User: four"));
    }
}
