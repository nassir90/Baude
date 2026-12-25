//! The Side questions page (schema/ui/SideQuestions.panel.json): /btw questions asked on
//! the side of a chat, mid-turn, saving nothing. Each is its own session of the chat's host (start's ephemeral),
//! forked from the chat (it sees the whole conversation so far), in plan mode (it can't edit anything), kept nowhere
//! and listed nowhere, gone when it's closed. Any number run at once; follow-ups go to the same one.
//!
//! What its agent says comes back as the chat's own does (op claude, this connection attached to it as it starts): its
//! thread is read from that, as a chat's transcript, and drawn by the frontends' transcript drawing.

use baude_wire::types::{Start, StartOp, Started};
use serde::{Deserialize, Serialize};

use super::rows::Mark;
use crate::{
    connection::{Client, Error},
    copy::say,
    revert::{self, Reverting},
    state::{HostItem, LiveKind, LiveMessage, Transcript},
};

/// What a side question's first message is put after: so it answers from what it knows.
pub const PREFACE: &str = "(This is a side question, asked while you work on the conversation above. Answer it \
briefly from what you already know; don't continue the task or use tools.)\n\n";

/// Something asked of a side question's session.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Asked {
    pub text: String,
    /// The uuid it was sent with: what a revert names.
    pub uuid: String,
    /// How far its session's live messages were as it was asked.
    pub at: usize,
    /// How far they were when what came after it was taken back (a revert): nothing past that is its answer.
    pub end: Option<usize>,
}

impl Asked {
    /// Something asked now, at so many live messages.
    pub fn new(text: String, at: usize) -> Self {
        Self { text, uuid: uuid::Uuid::new_v4().to_string(), at, end: None }
    }
}

/// One side question.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SideQuestion {
    /// Its id on this page (it has no session till its host's started one).
    pub key: u64,
    /// Its question: its row's title.
    pub question: String,
    /// Its thread from before the app restarted: the session that said it went then, so what's asked next starts another.
    pub past: Vec<LiveMessage>,
    /// Its session on the chat's host, once it's started.
    pub session: Option<HostItem>,
    /// What it's to be asked first, while its session is being started.
    pub starting: Option<String>,
    /// What was asked of it (the first is its question, sent after PREFACE; its row's title says it, so its thread
    /// doesn't).
    pub asks: Vec<Asked>,
    /// A follow-up of its being reverted.
    pub reverting: Option<Reverting>,
    /// Its agent's program takes back a message (Codex's has no rewind).
    pub rewinds: bool,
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
    /// The follow-ups its thread shows, each its uuid and what it said, in order (no uuid: one that can't be reverted,
    /// its session gone, or the first of the one after it).
    pub follow_ups: Vec<(String, String)>,
    /// Its meter's count and fill, once its agent's said (get_context_usage).
    pub context: Option<(String, f64)>,
    /// How many answers it's had (its meter's asked again after each).
    pub answers: usize,
}

/// Fields of a raw agent stream-json frame inspected by a side question.
#[derive(Default, Deserialize)]
struct LiveFrame {
    #[serde(rename = "type")]
    kind: Option<String>,
    is_error: Option<bool>,
    parent_tool_use_id: Option<String>,
    result: Option<String>,
    response: Option<ControlResponse>,
}

#[derive(Deserialize)]
struct ControlResponse {
    subtype: Option<String>,
    request_id: Option<String>,
    response: Option<baude_wire::types::ContextUsage>,
}

#[derive(Serialize)]
struct SyntheticUser<'a> {
    #[serde(rename = "type")]
    kind: &'static str,
    message: SyntheticUserMessage<'a>,
}

#[derive(Serialize)]
struct SyntheticUserMessage<'a> {
    role: &'static str,
    content: &'a str,
}

#[derive(Serialize)]
struct SyntheticAssistant {
    #[serde(rename = "type")]
    kind: &'static str,
    message: SyntheticAssistantMessage,
}

#[derive(Serialize)]
struct SyntheticAssistantMessage {
    role: &'static str,
    content: [SyntheticText; 1],
}

#[derive(Serialize)]
struct SyntheticText {
    #[serde(rename = "type")]
    kind: &'static str,
    text: String,
}

impl SideQuestion {
    /// Whether a follow-up of its can be reverted now: its session's there and not answering, its agent's program can,
    /// and one isn't being made.
    pub fn can_revert(&self, busy: bool) -> bool {
        self.session.is_some() && !busy && self.rewinds && !revert::asked(&self.reverting)
    }

    /// A follow-up reverted, tentatively: what it said put in the box. One being reverted already is let go of, the box
    /// from before either kept for Esc.
    pub fn revert(&mut self, uuid: &str) -> bool {
        let Some(asked) = self.asks.iter().skip(1).find(|a| a.uuid == uuid) else { return false };
        let before = std::mem::replace(&mut self.draft, crate::markdown_box::with_bullets(&asked.text));
        revert::begin(&mut self.reverting, uuid, before);
        true
    }

    /// Esc on a revert not made: what it hid shown again, the box as it was. false: there's none.
    pub fn cancel_revert(&mut self) -> bool {
        revert::cancel(&mut self.reverting).map(|draft| self.draft = draft).is_some()
    }

    /// Its agent took it back: the follow-up and what came after it gone.
    pub fn reverted(&mut self) {
        let Some(r) = self.reverting.take() else { return };
        let Some(n) = self.asks.iter().position(|a| a.uuid == r.uuid) else { return };
        let end = self.asks[n].at;
        self.asks.truncate(n);
        if let Some(last) = self.asks.last_mut() {
            last.end = Some(last.end.map_or(end, |was| was.min(end)));
        }
        self.stopped = false;
    }

    /// What its session's said so far (live: raw agent stream-json frames as the host relayed them).
    pub fn said(&self, live: &[LiveMessage]) -> Said {
        let parsed: Vec<LiveFrame> = live
            .iter()
            .map(|f| f.read().unwrap_or_default())
            .collect();
        let results: Vec<(usize, &LiveFrame)> = parsed
            .iter()
            .enumerate()
            .filter(|(_, f)| f.kind.as_deref() == Some("result"))
            .collect();
        let last_ask = self.asks.last().map(|a| a.at);
        let answered = last_ask.is_none_or(|at| results.iter().any(|(i, _)| *i >= at));
        let busy = self.starting.is_some() || self.session.is_some() && !answered;
        // (not the answer to one that's been taken back)
        let cut = self.asks.last().and_then(|a| a.end).unwrap_or(usize::MAX);
        let last = results.iter().rfind(|(i, _)| *i < cut).map(|(_, f)| *f);
        let mark = if busy {
            Some(Mark::Running)
        } else if self.refused.is_some() {
            Some(Mark::Failed)
        } else if self.stopped && last.is_some() {
            Some(Mark::Interrupted)
        } else if last.is_some_and(|f| f.is_error == Some(true)) {
            Some(Mark::Failed)
        } else {
            None
        };
        // (the thread: each follow-up as the chat's user turns are, then what came of it; never its echoed messages)
        let mut thread = self.past.clone();
        let mut follow_ups: Vec<_> = self.past.iter().filter_map(yours).map(|text| (String::new(), text)).collect();
        for (n, Asked { text, uuid, at, end }) in self.asks.iter().enumerate() {
            if self.reverting.as_ref().is_some_and(|r| r.uuid == *uuid) {
                break;
            }
            let end = end.unwrap_or_else(|| self.asks.get(n + 1).map_or(live.len(), |next| next.at));
            // (the first is the row's title, but where that's from before a restart)
            let shown = n > 0 || !self.past.is_empty();
            if shown {
                follow_ups.push((if n > 0 { uuid.clone() } else { String::new() }, text.clone()));
            }
            if shown
                && let Ok(v) = serde_json::to_value(SyntheticUser {
                    kind: "user",
                    message: SyntheticUserMessage {
                        role: "user",
                        content: text,
                    },
                })
            {
                thread.push((&v).into());
            }
            let start = (*at).min(live.len());
            let stop = end.min(live.len());
            let mut said = false;
            for (raw, frame) in live[start..stop].iter().zip(&parsed[start..stop]) {
                if frame.kind.as_deref() == Some("user") || frame.parent_tool_use_id.is_some() {
                    continue;
                }
                if frame.kind.as_deref() == Some("assistant") {
                    said = true;
                }
                if frame.kind.as_deref() == Some("result") && frame.is_error == Some(true) && !said
                {
                    let why = frame
                        .result
                        .as_deref()
                        .filter(|r| !r.is_empty())
                        .map(str::to_owned)
                        .unwrap_or_else(|| say("side_questions.failed", &[]));
                    if let Ok(v) = serde_json::to_value(SyntheticAssistant {
                        kind: "assistant",
                        message: SyntheticAssistantMessage {
                            role: "assistant",
                            content: [SyntheticText {
                                kind: "text",
                                text: format!("*{why}*"),
                            }],
                        },
                    }) {
                        thread.push((&v).into());
                    }
                }
                thread.push(raw.clone());
            }
        }
        let context = parsed.iter().rev().find_map(|f| {
            let response = f.response.as_ref()?;
            (f.kind.as_deref() == Some("control_response")
                && response.subtype.as_deref() == Some("success")
                && self
                    .usage_asks
                    .iter()
                    .any(|id| response.request_id.as_deref() == Some(id)))
            .then(|| {
                response
                    .response
                    .as_ref()
                    .and_then(crate::chat::context_count)
            })
            .flatten()
        });
        Said {
            busy,
            mark,
            context,
            answers: results.len(),
            follow_ups,
            thread: Transcript {
                live: thread,
                ..Transcript::default()
            },
        }
    }
}

/// What a frame says, if it's something of yours.
fn yours(frame: &LiveMessage) -> Option<String> {
    #[derive(Deserialize)]
    struct Yours {
        #[serde(rename = "type")]
        kind: String,
        message: Content,
    }
    #[derive(Deserialize)]
    struct Content {
        content: String,
    }
    frame.read::<Yours>().filter(|f| f.kind == "user").map(|f| f.message.content)
}

/// What a frame says, if it's its agent's: the words of a whole message.
fn theirs(frame: &LiveMessage) -> Option<String> {
    #[derive(Deserialize)]
    struct Theirs {
        #[serde(rename = "type")]
        kind: String,
        message: Content,
    }
    #[derive(Deserialize)]
    struct Content {
        content: Vec<Part>,
    }
    #[derive(Deserialize)]
    struct Part {
        text: Option<String>,
    }
    let said = frame.read::<Theirs>().filter(|f| f.kind == "assistant")?;
    let words: Vec<String> = said.message.content.into_iter().filter_map(|p| p.text).collect();
    (!words.is_empty()).then(|| words.join("\n"))
}

/// A side question as a restart keeps it: its thread's whole messages (their JSON), and what's in its box.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeptQuestion {
    pub question: String,
    pub past: Vec<String>,
    pub draft: String,
    pub expanded: bool,
}

/// A chat's side questions as a restart keeps them, newest first; shown: the place of the one filling the page.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct KeptQuestions {
    pub list: Vec<KeptQuestion>,
    pub shown: Option<usize>,
    pub draft: String,
}

impl SideQuestion {
    /// The first thing asked of a session of its, whole: after PREFACE, and after what was said here before a restart,
    /// which its agent, forked from the chat, hasn't seen.
    pub fn opening(&self, text: &str) -> String {
        if self.past.is_empty() {
            return format!("{PREFACE}{text}");
        }
        let mut before = format!("I asked: {}", self.question);
        for frame in &self.past {
            if let Some(said) = theirs(frame) {
                before.push_str(&format!("\n\nYou answered: {said}"));
            } else if let Some(asked) = yours(frame) {
                before.push_str(&format!("\n\nI asked: {asked}"));
            }
        }
        format!("{PREFACE}What was said on the side so far:\n\n{before}\n\nNow: {text}")
    }

    /// As a restart keeps it (live: what its session's said so far). One whose answer hadn't come has what was asked in
    /// its box, to ask again.
    fn kept(&self, live: &[LiveMessage]) -> KeptQuestion {
        let said = self.said(live);
        let mut past: Vec<_> = said.thread.live.into_iter().filter(|f| f.kind == LiveKind::Other).collect();
        let mut unanswered = self.starting.as_deref();
        if unanswered.is_none() && said.busy {
            // (its turn, and what had come of it, go with it)
            let turn = past.iter().rposition(|f| yours(f).is_some()).unwrap_or(0);
            past.truncate(turn.max(self.past.len()));
            unanswered = Some(self.asks.last().map_or(&self.question, |a| &a.text));
        }
        let unanswered = unanswered.map(crate::markdown_box::with_bullets).unwrap_or_default();
        let draft = revert::joined([&*unanswered, &revert::kept(&self.reverting, &self.draft)]);
        let past = past.iter().map(|f| f.json().to_owned()).collect();
        KeptQuestion { question: self.question.clone(), past, draft, expanded: self.expanded }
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
    /// As a restart keeps them. None: there are none, and nothing's typed.
    pub fn kept(&self, live: impl Fn(&SideQuestion) -> Vec<LiveMessage>) -> Option<KeptQuestions> {
        let shown = self.shown.and_then(|key| self.list.iter().position(|q| q.key == key));
        let kept = KeptQuestions { list: self.list.iter().map(|q| q.kept(&live(q))).collect(), shown, draft: self.draft.clone() };
        (!kept.list.is_empty() || !kept.draft.trim().is_empty()).then_some(kept)
    }

    /// Put back after it.
    pub fn restored(kept: KeptQuestions) -> Self {
        let next = kept.list.len() as u64;
        // (newest first: the highest key)
        let list: Vec<_> = kept.list.into_iter().zip((1..=next).rev()).map(|(q, key)| SideQuestion {
            key,
            question: q.question,
            past: q.past.iter().filter_map(|text| LiveMessage::from_json(text)).collect(),
            draft: q.draft,
            expanded: q.expanded,
            ..SideQuestion::default()
        }).collect();
        Self { shown: kept.shown.and_then(|at| list.get(at)).map(|q| q.key), list, draft: kept.draft, next }
    }

    /// Whether an automatic restart waits for something here: an answer still coming, or a revert not sent (words typed
    /// are kept over it).
    /// live: a question's session's messages, none left once its host's connection is lost: that answer isn't coming
    /// any more.
    pub fn unfinished(&self, live: impl Fn(&SideQuestion) -> Vec<LiveMessage>) -> bool {
        let answering = |q: &SideQuestion| {
            let live = live(q);
            live.iter().any(|f| f.kind != LiveKind::Said && !f.starts_new()) && q.said(&live).busy
        };
        self.list.iter().any(|q| q.starting.is_some() || q.reverting.is_some() || answering(q))
    }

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
    let ask = Start {
        op: StartOp::Value,
        req: None,
        trace: None,
        browser_profile: None,
        prompt: Some(String::new()),
        cwd: chat.is_none().then(|| cwd.unwrap_or("~").to_owned()),
        model: model.map(|m| Some(m.to_owned())),
        fast: None,
        effort: None,
        account: None,
        mode: Some(Some(if codex { "default" } else { "plan" }.into())),
        group: None,
        title: None,
        attach: Some(true),
        answers: None,
        spawned_by: None,
        bot_of: None,
        task_run: None,
        system: None,
        add_dirs: None,
        allowed_tools: None,
        disallowed_tools: None,
        fork_from: chat.map(str::to_owned),
        ask_timeout: None,
        ask_default: None,
        draft: None,
        ephemeral: Some(true),
        adopt: None,
        env: None,
        start_key: None,
        app_tools: None,
        grace: None,
        as_meta: None,
        r#as: None,
        bot: None,
    };
    let reply: Started = client.call(&ask).await?;
    reply
        .session
        .map(|s| s.id)
        .ok_or_else(|| Error::Protocol("host started no session".into()))
}

/// text asked of a side question's session, by uuid (its first: SideQuestion::opening's).
pub async fn ask(client: &Client, session: &str, uuid: &str, text: &str) -> Result<(), Error> {
    client.send_chat_as(session, uuid, text, &[]).await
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

/// What a message typed in the chat's own box asks on the side: "/btw <question>" (even mid-turn,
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
    fn unfinished_while_starting_or_answering() {
        let echo = || LiveMessage::from(&serde_json::json!({"type": "user", "message": {"content": "why?"}}));
        let result = || vec![echo(), LiveMessage::from(&serde_json::json!({"type": "result", "result": "because"}))];
        let mut list = ChatQuestions::default();
        assert!(!list.unfinished(|_| vec![]));
        list.draft = "wh".into();
        assert!(!list.unfinished(|_| vec![]), "kept over a restart");
        let key = list.add("why?");
        list.get(key).unwrap().starting = Some("why?".into());
        assert!(list.unfinished(|_| vec![]));
        assert_eq!(list.kept(|_| vec![]).unwrap().list[0].draft, "why?");
        let q = list.get(key).unwrap();
        q.starting = None;
        q.session = Some(HostItem { host: "h".into(), id: "s".into() });
        q.asks.push(Asked::new("why?".into(), 0));
        assert!(list.unfinished(|_| vec![echo()]));
        assert!(!list.unfinished(|_| result()));
        assert!(!list.unfinished(|_| vec![]), "its host's connection lost");
        list.get(key).unwrap().draft = "and then?".into();
        assert!(!list.unfinished(|_| result()));
        // (what hadn't been answered, then what's typed under it)
        assert_eq!(list.kept(|_| vec![echo()]).unwrap().list[0].draft, "why?\n\nand then?");
        revert::begin(&mut list.get(key).unwrap().reverting, "u", "before".into());
        assert!(list.unfinished(|_| result()));
        assert_eq!(list.kept(|_| result()).unwrap().list[0].draft, "and then?\n\nbefore");
    }

    #[test]
    fn an_answer_that_came_is_there_after_a_restart_and_followed_up_with_it() {
        let frame = |v: serde_json::Value| LiveMessage::from(&v);
        let said = |text: &str| frame(serde_json::json!({"type": "assistant", "message": {"content": [{"type": "text", "text": text}]}}));
        let result = || frame(serde_json::json!({"type": "result", "is_error": false}));
        let session = |id: &str| Some(HostItem { host: "h".into(), id: id.into() });
        let mut list = ChatQuestions::default();
        assert_eq!(list.kept(|_| vec![]), None);
        let (old, new) = (list.add("why?"), list.add("when?"));
        list.shown = Some(old);
        let q = list.get(old).unwrap();
        q.session = session("s");
        q.asks = vec![Asked::new("why?".into(), 0), Asked::new("sure?".into(), 3)];
        let answered = [frame(serde_json::json!({"type": "stream_event"})), said("because"), result(), said("yes"), result()];
        let q = list.get(new).unwrap();
        q.session = session("t");
        q.asks = vec![Asked::new("when?".into(), 0)];
        let kept = list.kept(|q| if q.key == old { answered.to_vec() } else { vec![] }).unwrap();
        let kept = serde_json::from_slice(&serde_json::to_vec(&kept).unwrap()).unwrap();
        let mut back = ChatQuestions::restored(kept);
        assert_eq!((back.list.len(), back.shown), (2, Some(old)));
        // (its answer hadn't come: asked again from its box)
        assert_eq!((back.list[0].question.as_str(), back.list[0].draft.as_str()), ("when?", "when?"));
        let q = back.get(old).unwrap();
        let now = q.said(&[]);
        assert!(!now.busy && now.mark.is_none() && !q.can_revert(false));
        assert_eq!(now.thread.live.iter().filter_map(theirs).collect::<Vec<_>>(), ["because", "yes"]);
        assert_eq!(now.follow_ups, [(String::new(), "sure?".to_owned())]);
        assert!(q.opening("and?").ends_with("I asked: why?\n\nYou answered: because\n\nI asked: sure?\n\nYou answered: yes\n\nNow: and?"));
        // followed up: another session's, after what's there
        q.session = session("u");
        q.asks.push(Asked::new("and?".into(), 0));
        assert!(q.said(&[]).busy);
        let now = q.said(&[said("so"), result()]);
        assert_eq!(now.follow_ups.iter().map(|(_, text)| text.as_str()).collect::<Vec<_>>(), ["sure?", "and?"]);
        assert_eq!(now.thread.live.iter().filter_map(theirs).collect::<Vec<_>>(), ["because", "yes", "so"]);
        // (restarted as one's being answered: what was asked back in the box, not in the thread too)
        q.asks.push(Asked::new("then?".into(), 2));
        let kept = q.kept(&[said("so"), result(), said("wel")]);
        assert_eq!((kept.past.len(), kept.draft.as_str()), (8, "then?"));
        q.asks.pop();
        // (restarted again: all of it kept)
        assert_eq!(q.kept(&[said("so"), result()]).past.len(), 7 + 1);
        assert_eq!(SideQuestion::default().opening("why?"), format!("{PREFACE}why?"));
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
        let asked = |text: &str, at| Asked { text: text.into(), uuid: format!("u{at}"), at, end: None };
        q.asks.push(asked("why?", 0));
        let frame = |s: &str| LiveMessage::from(&serde_json::from_str::<serde_json::Value>(s).unwrap());
        let mut live = vec![frame(r#"{"type": "user", "message": {"content": "echo"}}"#)];
        assert_eq!(q.said(&live).mark, Some(Mark::Running));
        live.push(frame(
            r#"{"type": "assistant", "message": {"content": [{"type": "text", "text": "because"}]}}"#,
        ));
        live.push(frame(r#"{"type": "result", "is_error": false}"#));
        let said = q.said(&live);
        assert!(!said.busy);
        assert_eq!(said.mark, None);
        assert_eq!(said.thread.live.len(), 2);
        q.asks.push(asked("and?", live.len()));
        live.push(frame(
            r#"{"type": "result", "is_error": true, "result": "no"}"#,
        ));
        let said = q.said(&live);
        assert_eq!(said.mark, Some(Mark::Failed));
        assert_eq!(said.thread.live.len(), 5);
        // the follow-up taken back: hidden at once, the box its words; Esc puts both back
        q.rewinds = true;
        assert!(q.can_revert(false) && !q.can_revert(true));
        assert_eq!(said.follow_ups, [("u3".to_owned(), "and?".to_owned())]);
        q.draft = "half written".into();
        assert!(!q.revert("u0"), "its first question isn't a follow-up");
        assert!(q.revert("u3"));
        assert_eq!((q.draft.as_str(), q.said(&live).thread.live.len()), ("and?", 2));
        assert!(q.cancel_revert());
        assert_eq!((q.draft.as_str(), q.said(&live).thread.live.len()), ("half written", 5));
        // made: its failed answer no longer its row's mark, nor in the thread of the one asked in its place
        assert!(q.revert("u3"));
        q.reverted();
        let said = q.said(&live);
        assert_eq!((said.mark, said.busy, said.thread.live.len()), (None, false, 2));
        q.asks.push(asked("or?", live.len()));
        assert!(q.said(&live).busy);
        assert_eq!(q.said(&live).thread.live.len(), 3);
    }
}
