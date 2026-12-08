//! The Side questions page (schema/ui/SideQuestions.panel.json, sidequestion.SideQuestion): /btw questions asked on
//! the side of a chat, mid-turn, saving nothing. Each is its own session of the chat's host (start's ephemeral),
//! forked from the chat (it sees the whole conversation so far), in plan mode (it can't edit anything), kept nowhere
//! and listed nowhere, gone when it's closed. Any number run at once; follow-ups go to the same one.
//!
//! What its agent says comes back as the chat's own does (op claude, this connection attached to it as it starts): its
//! thread is read from that, as a chat's transcript, and drawn by the frontends' transcript drawing.

use baude_wire::types::Started;
use serde_json::{Value, json};

use super::rows::Mark;
use crate::{
    connection::{Client, Error},
    copy::say,
    state::{HostItem, Transcript},
};

/// What a side question's first message is put after (sidequestion.PREFACE): so it answers from what it knows.
pub const PREFACE: &str = "(This is a side question, asked while you work on the conversation above. Answer it \
briefly from what you already know; don't continue the task or use tools.)\n\n";

/// One side question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SideQuestion {
    /// Its id on this page (it has no session till its host's started one).
    pub key: u64,
    /// Its question: its row's title.
    pub question: String,
    /// Its session on the chat's host, once it's started.
    pub session: Option<HostItem>,
    /// What was asked of it, and how far its session's live messages were at each ask (the first is its question,
    /// sent after PREFACE; its row's title says it, so its thread doesn't).
    pub asks: Vec<(String, usize)>,
    /// Stopped by hand (Esc, the box's stop): marked stopped, not failed, as its answer ends.
    pub stopped: bool,
    /// Its thread open under its line.
    pub expanded: bool,
    /// What's typed in its own box.
    pub draft: String,
    /// Why it couldn't be asked, if it couldn't (its question kept in its box, to send again).
    pub refused: Option<String>,
    /// Its get_context_usage requests (its meter's), latest last; and how many results it had at the last.
    pub usage_asks: Vec<String>,
    pub usage_at: usize,
}

/// What a side question's session has said, read from its live messages.
#[derive(Default)]
pub struct Said {
    /// Answering now.
    pub busy: bool,
    /// Its row's mark: None while answered (no mark), a spinner while it answers, ✕ failed, grey ✕ stopped.
    pub mark: Option<Mark>,
    /// Its thread, for the transcript drawing.
    pub thread: Transcript,
    /// Its meter's count and fill, once its agent's said (get_context_usage).
    pub context: Option<(String, f64)>,
    /// How many answers it's had (its meter's asked again after each).
    pub answers: usize,
}

impl SideQuestion {
    /// What its session's said so far (live: its session's live messages, as the host relayed them).
    pub fn said(&self, live: &[Value]) -> Said {
        let results: Vec<(usize, &Value)> = live
            .iter()
            .enumerate()
            .filter(|(_, f)| f["type"] == "result")
            .collect();
        let last_ask = self.asks.last().map(|(_, at)| *at);
        let answered = last_ask.is_none_or(|at| results.iter().any(|(i, _)| *i >= at));
        let busy = self.session.is_some() && !answered;
        let last = results.last().map(|(_, f)| *f);
        let mark = if busy {
            Some(Mark::Running)
        } else if self.refused.is_some() {
            Some(Mark::Failed)
        } else if self.stopped && last.is_some() {
            Some(Mark::Interrupted)
        } else if last.is_some_and(|f| f["is_error"] == true) {
            Some(Mark::Failed)
        } else {
            None
        };
        // (the thread: each follow-up as the chat's user turns are, then what came of it; never its echoed messages)
        let mut thread = Vec::new();
        for (n, (text, at)) in self.asks.iter().enumerate() {
            let end = self.asks.get(n + 1).map_or(live.len(), |(_, next)| *next);
            if n > 0 {
                thread.push(json!({"type": "user", "message": {"role": "user", "content": text}}));
            }
            let frames = &live[(*at).min(live.len())..end.min(live.len())];
            let mut said = false;
            for frame in frames {
                if frame["type"] == "user" || frame["parent_tool_use_id"].is_string() {
                    continue;
                }
                if frame["type"] == "assistant" {
                    said = true;
                }
                if frame["type"] == "result" && frame["is_error"] == true && !said {
                    let why = frame["result"]
                        .as_str()
                        .filter(|r| !r.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| say("side_questions.failed", &[]));
                    thread.push(json!({"type": "assistant", "message": {"role": "assistant",
                                       "content": [{"type": "text", "text": format!("*{why}*")}]}}));
                }
                thread.push(frame.clone());
            }
        }
        let context = live.iter().rev().find_map(|f| {
            let response = &f["response"];
            (f["type"] == "control_response"
                && response["subtype"] == "success"
                && self
                    .usage_asks
                    .iter()
                    .any(|id| response["request_id"].as_str() == Some(id)))
            .then(|| {
                serde_json::from_value::<baude_wire::types::ContextUsage>(
                    response["response"].clone(),
                )
                .ok()
                .and_then(|u| crate::chat::context_count(&u))
            })
            .flatten()
        });
        Said {
            busy,
            mark,
            context,
            answers: results.len(),
            thread: Transcript {
                live: thread,
                ..Transcript::default()
            },
        }
    }
}

/// A chat's side questions, newest first, and the one filling the page (if one is).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChatQuestions {
    pub list: Vec<SideQuestion>,
    /// The key of the one shown on the whole page.
    pub shown: Option<u64>,
    /// What's typed in the box over the list.
    pub draft: String,
    next: u64,
}

impl ChatQuestions {
    /// A new one at the top, open under its line (add_side_question); its key.
    pub fn add(&mut self, question: &str) -> u64 {
        self.next += 1;
        self.shown = None;
        self.list.insert(
            0,
            SideQuestion {
                key: self.next,
                question: question.to_owned(),
                expanded: true,
                ..SideQuestion::default()
            },
        );
        self.next
    }

    pub fn get(&mut self, key: u64) -> Option<&mut SideQuestion> {
        self.list.iter_mut().find(|q| q.key == key)
    }

    /// One gone (couldn't be asked, or closed).
    pub fn drop(&mut self, key: u64) {
        self.list.retain(|q| q.key != key);
        if self.shown == Some(key) {
            self.shown = None;
        }
    }
}

/// A side question's session started on the chat's host: forked from chat (a fresh one if it has nothing written
/// yet: the host says, started's forked), plan mode (default for Codex's models, which have no plan mode), this
/// connection attached to it. Its id.
pub async fn start(
    client: &Client,
    chat: Option<&str>,
    cwd: Option<&str>,
    model: Option<&str>,
) -> Result<String, Error> {
    let codex = model.is_some_and(|m| m.contains("codex") || m.starts_with("gpt"));
    let mut request = json!({"op": "start", "ephemeral": true, "prompt": "", "attach": true,
                             "mode": if codex { "default" } else { "plan" }});
    let fields = request.as_object_mut().unwrap();
    if let Some(model) = model {
        fields.insert("model".into(), json!(model));
    }
    match chat {
        Some(chat) => fields.insert("fork_from".into(), json!(chat)),
        None => fields.insert("cwd".into(), json!(cwd.unwrap_or("~"))),
    };
    let ask: baude_wire::types::Start = serde_json::from_value(request)?;
    let reply: Started = client.call(&ask).await?;
    reply
        .session
        .map(|s| s.id)
        .ok_or_else(|| Error::Protocol("host started no session".into()))
}

/// text asked of a side question's session (first: its first question, after PREFACE).
pub async fn ask(client: &Client, session: &str, text: &str, first: bool) -> Result<(), Error> {
    let text = if first {
        format!("{PREFACE}{text}")
    } else {
        text.to_owned()
    };
    client.send_chat(session, &text).await
}

/// Its answer stopped.
pub async fn stop(client: &Client, session: &str) -> Result<(), Error> {
    client
        .control(session, &crate::chat::ControlRequest::Interrupt)
        .await
        .map(|_| ())
}

/// Its meter asked again (get_context_usage): the request's id.
pub async fn ask_usage(client: &Client, session: &str) -> Result<String, Error> {
    client
        .control(session, &crate::chat::ControlRequest::GetContextUsage)
        .await
}

/// Let go of: its session goes once nobody's attached.
pub async fn close(client: &Client, session: &str) -> Result<(), Error> {
    client.detach_chat(session).await
}

/// What a message typed in the chat's own box asks on the side: "/btw <question>" (windowproc's send: even mid-turn,
/// saving nothing). Some(None): "/btw" alone, taken and nothing asked; None: not one.
pub fn btw(typed: &str) -> Option<Option<String>> {
    let typed = typed.trim();
    let rest = if typed == "/btw" {
        ""
    } else {
        typed.strip_prefix("/btw ")?
    };
    let question = rest.trim();
    Some((!question.is_empty()).then(|| question.to_owned()))
}

/// The window's note when one couldn't be asked.
pub fn not_asked(why: &str) -> String {
    say(
        "side_questions.not_asked",
        &[("why", why.to_owned().into())],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn btw_is_asked_on_the_side() {
        assert_eq!(btw("/btw why?"), Some(Some("why?".into())));
        assert_eq!(btw("/btw"), Some(None));
        assert_eq!(btw("/btwx"), None);
        assert_eq!(btw("hello"), None);
    }

    #[test]
    fn busy_till_its_result_then_marked_by_how_it_ended() {
        let mut list = ChatQuestions::default();
        let key = list.add("why?");
        let q = list.get(key).unwrap();
        q.session = Some(HostItem {
            host: "h".into(),
            id: "s".into(),
        });
        q.asks.push(("why?".into(), 0));
        let mut live = vec![json!({"type": "user", "message": {"content": "echo"}})];
        assert_eq!(q.said(&live).mark, Some(Mark::Running));
        live.push(json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "because"}]}}));
        live.push(json!({"type": "result", "is_error": false}));
        let said = q.said(&live);
        assert!(!said.busy);
        assert_eq!(said.mark, None);
        assert_eq!(said.thread.live.len(), 2);
        q.asks.push(("and?".into(), live.len()));
        live.push(json!({"type": "result", "is_error": true, "result": "no"}));
        let said = q.said(&live);
        assert_eq!(said.mark, Some(Mark::Failed));
        assert_eq!(said.thread.live.len(), 5);
    }
}
