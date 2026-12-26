//! The Inbox: what a Bot's task, or a chat's model, asks of a person, kept by its host. A chat
//! raises an ask with its own tools (inbox_raise with its session, on its tools' connection: `as`), or its model's
//! AskUserQuestion call puts its questions in one; a task's script raises one with its run's token (the tasks port's).
//! Every head that may manage the asking chat is told it, and told again as it changes (inbox_changed). A person
//! answers by pressing a button (inbox_press), has a model propose an answer (inbox_route model), sends it to a Bot
//! (inbox_route bot), writes back to the asker (inbox_say), or dismisses it. A chat's ask is answered back into that
//! chat as a message from the Inbox once it's idle (deliver), unless its model waits for it (inbox_wait).
//!
//! Kept in the host's state folder, inbox/: asks.json, and pictures/<sha256's first 16 hex>.

use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

use base64::Engine as _;
use baude_wire::{Request, types as wire};
use baude_wire::Outgoing;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Map, Value, json};
use tokio::sync::Notify;

use crate::access::Level;
use crate::{
    asks::{Asks, ById, Published},
    agentmsg::{input::{ToAgent, Wanted}, out::{Decision, Out, RpcId}},
    agent_access::{self, Writer},
    forms,
    given::{self, Scalar},
    outbox::Answerer,
    pictures::{self, Copied},
    server::{Host, Server, denied},
    state::{now, number, truthy},
    wording::{say, say_with},
};

const BODY_MAX: usize = 200_000;
const TITLE_MAX: usize = 200;
const BUTTONS_MAX: usize = 30;
const LABEL_MAX: usize = 200;
pub(crate) const PICTURES_MAX: usize = 24;
const ATTACHMENTS_MOST: usize = 10;
const ATTACHMENT_MAX: usize = 10_000_000;
const FRESH: Duration = Duration::from_secs(120);
const VERSIONS_MAX: usize = 50;
const TEXT_MAX: usize = 20_000;
const REPLY_MAX: usize = 4000;
const TAKEN_MOST: usize = 64;
const WAIT_MAX_S: f64 = 600.0;
const DONE_KEEP_S: f64 = 7.0 * 86400.0;
const DISMISSED_S: f64 = 2.0 * 86400.0;

fn is_false(b: &bool) -> bool {
    !*b
}

/// An ask as its host keeps it (inbox/asks.json): what the wire's InboxAsk says, its pictures with where they're
/// kept, and what's the host's own (its `_` fields: never sent).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptAsk {
    pub id: String,
    pub session: String,
    #[serde(default)]
    pub bot: Option<String>,
    #[serde(default)]
    pub chat: Option<String>,
    #[serde(default)]
    pub task: Option<String>,
    #[serde(default)]
    pub task_name: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    pub at: f64,
    pub status: Status,
    pub versions: Vec<KeptVersion>,
    #[serde(default)]
    pub proposal: Option<wire::InboxProposal>,
    #[serde(default)]
    pub sent_to: Option<String>,
    /// A model's AskUserQuestion's: its request's id.
    #[serde(default)]
    pub question: Option<String>,
    #[serde(default)]
    pub sent_to_name: Option<String>,
    #[serde(default)]
    pub answer: Option<Answer>,
    /// How many of its thread's replies its asker's been told.
    #[serde(default)]
    pub replied: Option<i64>,
    #[serde(default)]
    pub comments: Vec<wire::InboxAskCommentsItem>,
    /// Its box's text not yet sent, as a head left it: this machine's own operator's, and each other's.
    #[serde(rename = "_draft", default)]
    pub draft: Option<wire::ChatDraft>,
    #[serde(rename = "_drafts", default, skip_serializing_if = "BTreeMap::is_empty")]
    pub drafts: BTreeMap<String, wire::ChatDraft>,
    /// Who it's for: whose message began the turn that raised it, else whose chat it is.
    #[serde(default)]
    pub for_operator: Option<String>,
    /// When it was answered or withdrawn.
    #[serde(rename = "_done", default)]
    pub done: Option<f64>,
    /// Empty key for a button or dismissal, otherwise the individual comment id.
    #[serde(rename = "_writers", default, skip_serializing_if = "BTreeMap::is_empty")]
    writers: BTreeMap<String, Writer>,
    /// Its answer's still to be told its chat.
    #[serde(rename = "_tell", default, skip_serializing_if = "is_false")]
    pub tell: bool,
    /// Told now, its chat's turn going on or not (Send to model now).
    #[serde(rename = "_urgent", default, skip_serializing_if = "is_false")]
    pub urgent: bool,
    /// The comment its answer came with (a reply in its thread).
    #[serde(rename = "_comment", default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    /// The version its chat was last told it as.
    #[serde(rename = "_said_version", default, skip_serializing_if = "Option::is_none")]
    pub said_version: Option<i64>,
    /// The host of the Bot it was sent to.
    #[serde(rename = "_sent_to_host", default, skip_serializing_if = "Option::is_none")]
    pub sent_to_host: Option<String>,
    /// A model's AskUserQuestion's questions, to answer the call with.
    #[serde(rename = "_question_input", default, skip_serializing_if = "Option::is_none")]
    pub question_input: Option<QuestionInput>,
    /// The ids of what's been written to it (inbox_say's id; the last TAKEN_MOST): one sent again is taken once.
    #[serde(rename = "_taken", default, skip_serializing_if = "Vec::is_empty")]
    taken: Vec<String>,
}

/// A model's AskUserQuestion input (its agent's tool call), as the Inbox reads it: its questions that ask something.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct QuestionInput {
    #[serde(default, deserialize_with = "read_questions")]
    pub questions: Vec<Question>,
}

/// One of an AskUserQuestion's questions: its text, its short header, its options, whether several can be picked.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Question {
    pub question: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub header: Option<String>,
    #[serde(default)]
    pub options: Vec<QuestionOption>,
    #[serde(rename = "multiSelect", default, skip_serializing_if = "is_false")]
    pub multi_select: bool,
}

/// An option of a question: its label and what it means.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct QuestionOption {
    pub label: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
}

/// The questions an agent sent (any JSON: a model writes them), each read as the Inbox takes it: one with no text
/// left out, its options' falsy ones too, an option that's only a value taken as its label.
fn read_questions<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Vec<Question>, D::Error> {
    let given = Value::deserialize(d)?;
    let str_of = crate::text::str_of;
    Ok(given
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| {
            let question = q["question"].as_str().filter(|t| !str::trim(t).is_empty())?.to_owned();
            let options = q["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|o| truthy(o))
                .map(|o| match o {
                    Value::Object(_) => QuestionOption {
                        label: o.get("label").map(str_of).unwrap_or_default(),
                        description: o.get("description").filter(|d| truthy(d)).map(str_of),
                    },
                    other => QuestionOption { label: str_of(other), description: None },
                })
                .collect();
            Some(Question {
                question,
                header: Some(&q["header"]).filter(|h| truthy(h)).map(str_of),
                options,
                multi_select: truthy(&q["multiSelect"]),
            })
        })
        .collect())
}

pub(crate) type Status = wire::InboxAskStatus;

/// One version of an ask, as it's kept.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptVersion {
    #[serde(default)]
    pub n: i64,
    pub at: f64,
    #[serde(default)]
    pub by: Option<String>,
    #[serde(default)]
    pub title: Option<String>,
    pub body: String,
    #[serde(default)]
    pub pictures: Vec<KeptPicture>,
    #[serde(default)]
    pub buttons: Vec<wire::InboxButton>,
    #[serde(default)]
    pub form: Vec<wire::TaskField>,
}

/// A picture of an ask's, and where it's kept (pictures/<sha>).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct KeptPicture {
    pub name: String,
    pub mime: String,
    pub size: u64,
    #[serde(default)]
    pub width: Option<u64>,
    #[serde(default)]
    pub height: Option<u64>,
    pub sha: String,
}

/// How an ask was answered.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub(crate) struct Answer {
    /// The button pressed (-1: none, as a reply or a dismissal has it).
    pub button: i64,
    pub label: String,
    /// Its form's values, by field.
    #[serde(default)]
    pub values: forms::Values,
    #[serde(default)]
    pub by: Option<String>,
    /// The operator who answered it, if a person did and has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operator: Option<String>,
    pub at: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub dismissed: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub quiet: bool,
}

impl Answer {
    fn shown(&self) -> wire::InboxAnswer {
        wire::InboxAnswer {
            button: self.button.into(),
            label: self.label.clone(),
            values: forms::wire_values(&self.values),
            by: Some(self.by.clone()),
            operator: self.operator.clone().map(Some),
            at: number(self.at),
            text: self.text.clone().map(Some),
            dismissed: self.dismissed.then_some(Some(true)),
            quiet: self.quiet.then_some(Some(true)),
        }
    }
}

impl KeptVersion {
    fn shown(&self) -> wire::InboxVersion {
        wire::InboxVersion {
            n: Some(self.n.into()),
            at: number(self.at),
            by: Some(self.by.clone()),
            title: Some(self.title.clone()),
            body: self.body.clone(),
            pictures: self
                .pictures
                .iter()
                .map(|p| wire::InboxPicture {
                    name: p.name.clone(),
                    mime: p.mime.clone(),
                    size: (p.size as i64).into(),
                    width: Some(p.width.map(|w| (w as i64).into())),
                    height: Some(p.height.map(|h| (h as i64).into())),
                })
                .collect(),
            buttons: self.buttons.clone(),
            form: self.form.clone(),
        }
    }
}

impl KeptAsk {
    /// What a connection's operator has written in its box (None: they may not write back).
    fn draft_for(&self, server: &Server, conn: u64) -> Option<Option<wire::ChatDraft>> {
        let writes = server.allowed(conn, Level::BaudeWrite, server.sessions.get(&self.session));
        writes.then(|| match crate::access::reader(server, conn) {
            Some(who) => self.drafts.get(&who).cloned(),
            None => self.draft.clone(),
        })
    }

    /// As the wire has it: nothing private, and its box's draft (told it) only for one who may write back to it.
    fn shown(&self, draft: Option<Option<wire::ChatDraft>>) -> wire::InboxAsk {
        wire::InboxAsk {
            id: self.id.clone(),
            session: self.session.clone(),
            bot: Some(self.bot.clone()),
            chat: Some(self.chat.clone()),
            task: Some(self.task.clone()),
            task_name: Some(self.task_name.clone()),
            run: Some(self.run.clone()),
            at: number(self.at),
            status: self.status,
            versions: self.versions.iter().map(KeptVersion::shown).collect(),
            proposal: Some(self.proposal.clone()),
            sent_to: Some(self.sent_to.clone()),
            question: Some(self.question.clone()),
            sent_to_name: Some(self.sent_to_name.clone()),
            answer: Some(self.answer.as_ref().map(Answer::shown)),
            replied: Some(self.replied.map(Into::into)),
            comments: Some(self.comments.clone()),
            draft,
            for_operator: Some(self.for_operator.clone()),
        }
    }

    fn last(&self) -> Option<&KeptVersion> {
        self.versions.last()
    }

    fn is_chats(&self) -> bool {
        self.run.as_deref().is_none_or(str::is_empty)
    }

    /// Answered or withdrawn in the last two days: listed, under Dismissed.
    fn dismissed(&self) -> bool {
        matches!(self.status, Status::Answered | Status::Withdrawn)
            && now()
                - self
                    .done
                    .filter(|d| *d != 0.0)
                    .or(self.answer.as_ref().map(|a| a.at))
                    .unwrap_or(0.0)
                < DISMISSED_S
    }

    fn quiet(&self) -> bool {
        self.answer.as_ref().is_some_and(|a| a.quiet)
    }

    /// Its status and answer as its asker's told them (a quiet dismissal: waiting, unanswered).
    fn asker_sees(&self) -> (Status, Option<&Answer>) {
        if self.quiet() { (Status::Waiting, None) } else { (self.status, self.answer.as_ref()) }
    }

    /// The number of its latest version.
    fn version_n(&self) -> i64 {
        self.last().map_or(self.versions.len() as i64, |v| v.n)
    }
}

#[derive(Default)]
pub(crate) struct Inbox {
    folder: PathBuf,
    pub asks: Asks,
    /// Pending answers by destination, so listing one chat never scans the whole Inbox.
    pending: BTreeMap<String, Vec<String>>,
    /// Pictures just kept and not yet in an ask: sha -> when, so save() leaves them.
    fresh: BTreeMap<String, Instant>,
    /// The start_key of a model's session asked to answer an ask -> that ask's id.
    proposing: BTreeMap<String, String>,
    /// A chat's ask's id -> how many of its model's inbox_waits wait on it.
    waiters: BTreeMap<String, usize>,
    /// A chat's id -> how many of its turns have ended (or its agent gone): a wait ends with its turn.
    turns: BTreeMap<String, u64>,
    /// A chat's ask's id -> why it couldn't be sent its answer, as last logged.
    untold: BTreeMap<String, String>,
    /// An ask changed: waits look again.
    changed: Arc<Notify>,
    /// Asks answered to tell their chats: deliver soon.
    pub woken: bool,
}

/// What an ask's called in the list: its title, else its body's first line that says something.
pub(crate) fn title_of(version: &KeptVersion) -> String {
    if let Some(t) = version.title.as_deref().filter(|t| !t.is_empty()) {
        return t.to_owned();
    }
    for line in crate::text::splitlines(&version.body) {
        let line = str::trim(str::trim(line).trim_start_matches('#'));
        if !line.is_empty() && !line.starts_with("![") && !line.starts_with('|') {
            return line.chars().take(TITLE_MAX).collect();
        }
    }
    String::new()
}

/// An ask's title (its latest version's).
fn title(ask: &KeptAsk) -> String {
    ask.last().map(title_of).unwrap_or_default()
}

fn x(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

/// An ask's answer as its asker's told it: one <baude-inbox> block.
fn answer_said(ask: &KeptAsk, whole: bool) -> String {
    let empty = Answer::default();
    let a = ask.answer.as_ref().unwrap_or(&empty);
    let mut attrs = format!(
        "ask=\"{}\" title=\"{}\" version=\"{}\"",
        x(&ask.id),
        x(&title(ask)),
        ask.version_n()
    );
    if !ask.is_chats() {
        attrs += &format!(" task=\"{}\"", x(ask.task_name.as_deref().unwrap_or_default()));
    }
    if let Some(by) = a.by.as_deref().filter(|b| !b.is_empty()) {
        attrs += &format!(" by=\"{}\"", x(by));
    }
    let mut lines = vec![format!("<baude-inbox {attrs}>")];
    if a.button >= 0 && !a.label.is_empty() {
        lines.push(format!("<pressed index=\"{}\">{}</pressed>", a.button, x(&a.label)));
    }
    let labels: BTreeMap<&str, &str> = ask
        .last()
        .into_iter()
        .flat_map(|v| &v.form)
        .filter_map(|f| Some((f.name.as_str(), f.label.as_ref()?.as_deref()?)))
        .collect();
    for (k, val) in &a.values {
        let label = labels
            .get(k.as_str())
            .filter(|l| !l.is_empty())
            .map(|l| format!(" label=\"{}\"", x(l)))
            .unwrap_or_default();
        let said = match val {
            forms::FieldValue::Text(t) => t.clone(),
            forms::FieldValue::Number(n) => n.to_string(),
            forms::FieldValue::Flag(b) => b.to_string(),
        };
        lines.push(format!("<field name=\"{}\"{label}>{}</field>", x(k), x(&said)));
    }
    if let Some(text) = a.text.as_deref().filter(|t| !t.is_empty()) {
        lines.push(format!("<wrote>{}</wrote>", x(text)));
    }
    if a.dismissed {
        lines.push(format!("<dismissed>{}</dismissed>", x(&say("inbox.dismissed_said", &[]))));
    }
    if whole {
        lines.push(format!("<ask>\n{}\n</ask>", x(&said(ask, None))));
    }
    lines.push("</baude-inbox>".into());
    lines.join("\n")
}

/// An ask as a model or a Bot is told it.
fn said(ask: &KeptAsk, version: Option<&KeptVersion>) -> String {
    let empty = KeptVersion::default();
    let v = version.or(ask.last()).unwrap_or(&empty);
    let mut lines = vec![
        format!("## {}", title_of(v)),
        String::new(),
        str::trim(&v.body).to_owned(),
        String::new(),
        say("inbox.buttons_said", &[]),
    ];
    for (i, b) in v.buttons.iter().enumerate() {
        lines.push(format!("- {i}: {}", b.label));
    }
    if !v.form.is_empty() {
        lines.push(String::new());
        lines.push(say("inbox.form_said", &[]));
        lines.extend(v.form.iter().map(forms::field_said));
    }
    lines.join("\n")
}

fn option_line(o: &QuestionOption) -> String {
    match &o.description {
        Some(d) => format!("- **{}**: {d}", o.label),
        None => format!("- **{}**", o.label),
    }
}

/// An AskUserQuestion's questions as an Inbox ask, or None if it has none.
fn question_version(inp: &QuestionInput) -> Option<Given> {
    let qs = &inp.questions;
    if qs.is_empty() {
        return None;
    }
    let label_of = |o: &QuestionOption| o.label.clone();
    if qs.len() == 1 && !qs[0].multi_select {
        let opts: Vec<&QuestionOption> = qs[0].options.iter().filter(|o| !str::trim(&o.label).is_empty()).collect();
        if opts.is_empty() || opts.len() > 30 {
            return None;
        }
        let body = opts.iter().map(|o| option_line(o)).collect::<Vec<_>>().join("\n");
        let buttons = opts
            .iter()
            .map(|o| {
                let l = label_of(o);
                wire::InboxButton { label: if l.is_empty() { "?".to_owned() } else { l }, ..Default::default() }
            })
            .collect();
        return Some(Given {
            title: Some(qs[0].question.clone()),
            body: Some(body),
            buttons: Some(buttons),
            form: Some(vec![]),
            pictures: None,
        });
    }
    let mut form = Vec::new();
    let mut parts = Vec::new();
    let other = say("common.other", &[]);
    for (i, q) in qs.iter().enumerate() {
        let opts = &q.options;
        parts.push(format!(
            "**{}**\n\n{}",
            q.question,
            opts.iter().map(option_line).collect::<Vec<_>>().join("\n")
        ));
        let label = q.header.clone().unwrap_or_else(|| q.question.clone());
        if q.multi_select {
            for (j, o) in opts.iter().enumerate() {
                form.push(wire::TaskField {
                    name: format!("q{i}_{j}"),
                    r#type: wire::TaskFieldType::Bool,
                    label: Some(Some(format!("{label}: {}", label_of(o)))),
                    ..Default::default()
                });
            }
        } else if !opts.is_empty() {
            let choices: Vec<String> = opts
                .iter()
                .map(|o| {
                    let l = label_of(o);
                    if l.is_empty() { "?".to_owned() } else { l }
                })
                .collect();
            form.push(wire::TaskField {
                name: format!("q{i}"),
                r#type: wire::TaskFieldType::Choice,
                label: Some(Some(label.clone())),
                choices: Some(Some(choices)),
                ..Default::default()
            });
        }
        form.push(wire::TaskField {
            name: format!("q{i}_other"),
            r#type: wire::TaskFieldType::Text,
            label: Some(Some(format!("{label}: {other}"))),
            ..Default::default()
        });
    }
    let title = if qs.len() > 1 {
        Some(say_with("asks.has_question", &[("name", "Claude".into())]))
    } else {
        Some(qs[0].question.clone())
    };
    Some(Given {
        title,
        body: Some(parts.join("\n\n")),
        form: Some(form),
        buttons: Some(vec![
            wire::InboxButton {
                label: say("asks.answer", &[]),
                style: Some(wire::InboxButtonStyle::Primary),
                ..Default::default()
            },
            wire::InboxButton { label: say("asks.skip", &[]), ..Default::default() },
        ]),
        pictures: None,
    })
}

/// What an AskUserQuestion's call is given for a press of its ask: {question: answer}, or None for Skip.
fn question_answers(
    inp: &QuestionInput,
    version: &KeptVersion,
    button: usize,
    values: &forms::Values,
) -> Option<BTreeMap<String, String>> {
    let qs = &inp.questions;
    if version.form.is_empty() {
        let mut out = BTreeMap::new();
        if let Some(q) = qs.first()
            && let Some(o) = q.options.get(button)
        {
            out.insert(q.question.clone(), o.label.clone());
        }
        return Some(out);
    }
    if button == 1 {
        return None;
    }
    let text = |v: &forms::FieldValue| crate::text::str_of(&v.to_value());
    let mut out = BTreeMap::new();
    for (i, q) in qs.iter().enumerate() {
        let other = values
            .get(&format!("q{i}_other"))
            .map(|v| str::trim(&text(v)).to_owned())
            .unwrap_or_default();
        let said = if q.multi_select {
            let mut picked: Vec<String> = q
                .options
                .iter()
                .enumerate()
                .filter(|(j, _)| values.get(&format!("q{i}_{j}")).is_some_and(|v| truthy(&v.to_value())))
                .map(|(_, o)| o.label.clone())
                .collect();
            if !other.is_empty() {
                picked.push(other);
            }
            picked.join(", ")
        } else if !other.is_empty() {
            other
        } else {
            values.get(&format!("q{i}")).map(text).unwrap_or_default()
        };
        if !said.is_empty() {
            out.insert(q.question.clone(), said);
        }
    }
    Some(out)
}

/// What a chat's called, as an ask from it says: its Bot's name, else its title.
fn chat_of(server: &Server, sid: &str) -> Option<String> {
    let session = server.sessions.get(sid)?;
    match session.meta.bot_name().filter(|n| !n.is_empty()) {
        Some(name) => Some(name.to_owned()),
        None => session.title(),
    }
}

fn bot_name(server: &Server, sid: &str) -> Option<String> {
    server
        .sessions
        .get(sid)
        .and_then(|s| s.meta.bot_name().filter(|n| !n.is_empty()))
        .map(str::to_owned)
}

fn new_ask_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..16].to_owned()
}

type Result<T> = std::result::Result<T, String>;

impl Inbox {
    /// The asks kept: one waiting as the host stopped is stopped, unless it's a chat's still there (not a
    /// question's); those done with, let go of.
    pub fn load(dir: &Path, server_sessions: &BTreeMap<String, crate::state::Session>) -> Self {
        // (each read alone: one a host wrote that isn't an ask is left out, not the rest with it)
        #[derive(Deserialize)]
        struct Kept {
            #[serde(default, deserialize_with = "crate::given::each")]
            asks: Vec<KeptAsk>,
        }
        let folder = dir.join("inbox");
        let mut asks = Asks::default();
        let kept: Kept = fs::read(folder.join("asks.json"))
            .ok()
            .and_then(|text| serde_json::from_slice(&text).ok())
            .unwrap_or(Kept { asks: vec![] });
        let mut migrated = false;
        for mut a in kept.asks {
            if !crate::state::is_id(&a.id) || a.versions.is_empty() {
                continue;
            }
            let chat = a.is_chats().then(|| server_sessions.get(&a.session)).flatten();
            if matches!(a.status, Status::Answered | Status::Withdrawn)
                && !a.dismissed()
                && !(chat.is_some() && (a.tell || now() - a.done.unwrap_or(0.0) < DONE_KEEP_S))
            {
                continue;
            }
            let archived = chat.is_some_and(|c| c.meta.archived);
            if a.status == Status::Waiting
                && (!a.is_chats() || chat.is_none() || archived || a.question.is_some())
            {
                a.status = Status::Stopped;
            }
            if a.status == Status::Answered && a.tell && chat.is_some() && archived {
                a.tell = false;
                a.status = Status::Stopped;
            }
            if a.proposal.as_ref().is_some_and(|p| p.status == wire::InboxProposalStatus::Answering) {
                a.proposal = None;
            }
            a.sent_to = None;
            a.sent_to_name = None;
            if a.writers.is_empty() && (a.tell || a.comments.iter().any(|c| c.pending)) {
                for comment in a.comments.iter().filter(|c| c.pending) {
                    a.writers.insert(comment.id.clone(), Writer::Host);
                }
                if a.writers.is_empty() || a.answer.as_ref().is_some_and(|answer| answer.button != -1) {
                    a.writers.insert(String::new(), Writer::Host);
                }
                migrated = true;
            }
            asks.insert(a.id.clone(), a);
        }
        let mut inbox = Self { folder, asks, ..Self::default() };
        if migrated {
            inbox.save();
        } else {
            inbox.index_pending();
        }
        inbox
    }

    fn index_pending(&mut self) {
        self.pending.clear();
        for ask in self.asks.values().filter(|a| a.tell) {
            self.pending.entry(ask.session.clone()).or_default().push(ask.id.clone());
        }
    }

    /// Whether an answered ask of the chat sid is still to be told it.
    pub(crate) fn owes(&self, sid: &str) -> bool {
        self.pending.get(sid).is_some_and(|asks| !asks.is_empty())
    }

    pub(crate) fn held_for(&self, server: &Server, session: &crate::state::Session) -> Vec<(&Writer, Level)> {
        let mut held = BTreeMap::new();
        for id in self.pending.get(session.session_id()).into_iter().flatten() {
            let Some(ask) = self.asks.get(id) else { continue };
            for writer in ask.writers.values() {
                let key = match writer {
                    Writer::Member(member) => Some(member.id.as_str()),
                    Writer::Unknown => None,
                    Writer::Host => continue,
                };
                if !held.contains_key(&key) && let Err(cap) = writer.check(server, session, false) {
                    held.insert(key, (writer, cap));
                }
            }
        }
        held.into_values().collect()
    }

    fn save(&mut self) {
        self.index_pending();
        // (before the pictures no ask has any more go)
        self.asks.publish();
        let path = self.folder.join("asks.json");
        let all: Vec<&KeptAsk> = self.asks.values().map(|a| &**a).collect();
        let _ = crate::state::write_json_indented(&path, &json!({"asks": all}));
        self.fresh.retain(|_, t| t.elapsed() < FRESH);
        let mut used: std::collections::BTreeSet<String> = self.fresh.keys().cloned().collect();
        for a in self.asks.values() {
            used.extend(a.versions.iter().flat_map(|v| &v.pictures).map(|p| p.sha.clone()));
            used.extend(a.comments.iter().flat_map(|c| c.attachments.iter().flatten()).map(|x| x.sha.clone()));
        }
        let pictures = self.folder.join("pictures");
        for entry in fs::read_dir(&pictures).into_iter().flatten().flatten() {
            if !used.contains(&*entry.file_name().to_string_lossy()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// data kept under pictures/ by its hash: its sha.
    fn keep(&mut self, data: &[u8]) -> Result<String> {
        let digest = ring::digest::digest(&ring::digest::SHA256, data);
        let sha = hex::encode(digest.as_ref())[..16].to_owned();
        let path = self.folder.join("pictures").join(&sha);
        self.fresh.insert(sha.clone(), Instant::now());
        if !path.exists() {
            let folder = self.folder.join("pictures");
            let _ = crate::platform::mkdir_mode(&folder, true, 0o700);
            crate::state::write_strict(&path, data, None).map_err(|e| e.to_string())?;
        }
        Ok(sha)
    }

    /// A picture given, kept as keep keeps bytes.
    fn picture_kept(&mut self, p: &wire::InboxPictureData, copied: Option<&Copied>) -> Result<KeptPicture> {
        if !valid_name(&p.name) {
            return Err(say_with("inbox.bad_name", &[("name", (&p.name).into())]));
        }
        let given = pictures::Given::of(p, copied)?;
        let about = given.about();
        let sha = about.sha[..16].to_owned();
        self.fresh.insert(sha.clone(), Instant::now());
        let path = self.folder.join("pictures").join(&sha);
        if !path.exists() {
            let _ = crate::platform::mkdir_mode(&self.folder.join("pictures"), true, 0o700);
            given.put(&path).map_err(|e| e.to_string())?;
        }
        Ok(KeptPicture {
            name: p.name.clone(),
            mime: about.mime.to_owned(),
            size: about.size,
            width: about.shape.map(|(w, _)| w as u64),
            height: about.shape.map(|(_, h)| h as u64),
            sha,
        })
    }

    /// An ask's version from what a request gives, each left out taken from last (the version before).
    fn version(&mut self, given: Given, copied: Option<&Copied>, last: Option<&KeptVersion>, by: Option<String>) -> Result<KeptVersion> {
        let empty = KeptVersion::default();
        let last_v = last.unwrap_or(&empty);
        let body = given.body.unwrap_or_else(|| last_v.body.clone());
        if str::trim(&body).is_empty() {
            return Err("an ask needs a body".into());
        }
        let title = given.title.or_else(|| last_v.title.clone());
        let pictures = match given.pictures {
            None => last_v.pictures.clone(),
            Some(given) if given.len() > PICTURES_MAX => {
                return Err(format!("an ask has {PICTURES_MAX} pictures at most"));
            }
            Some(given) => {
                // (one name given twice: the last one, in name order as they're kept)
                let mut by_name = BTreeMap::new();
                for p in &given {
                    let kept = self.picture_kept(p, copied)?;
                    by_name.insert(kept.name.clone(), kept);
                }
                by_name.into_values().collect()
            }
        };
        let buttons = given.buttons.unwrap_or_else(|| last_v.buttons.clone());
        if buttons.is_empty() {
            return Err(say("inbox.no_buttons", &[]));
        }
        if buttons.len() > BUTTONS_MAX {
            return Err(format!("an ask has {BUTTONS_MAX} buttons at most"));
        }
        let mut clean = Vec::new();
        for b in buttons {
            if str::trim(&b.label).is_empty() {
                return Err("a button needs a label".into());
            }
            let label: String = crate::text::words(&b.label).join(" ").chars().take(LABEL_MAX).collect();
            let picture = b.picture.clone().flatten();
            if let Some(p) = &picture
                && !pictures.iter().any(|kept| &kept.name == p)
            {
                return Err(format!("{label}: no picture named {p}"));
            }
            clean.push(wire::InboxButton {
                label,
                style: Some(b.style.unwrap_or(wire::InboxButtonStyle::Secondary)),
                picture: picture.map(Some),
            });
        }
        let form = given.form.unwrap_or_else(|| last_v.form.clone());
        if form.len() > forms::FIELDS_MAX {
            return Err(format!("a form has {} fields at most", forms::FIELDS_MAX));
        }
        let form: Vec<wire::TaskField> = form.iter().map(forms::clean_typed_field).collect::<Result<_>>()?;
        let title = title
            .filter(|t| !str::trim(t).is_empty())
            .map(|t| crate::text::words(&t).join(" ").chars().take(TITLE_MAX).collect());
        Ok(KeptVersion {
            n: last.map_or(1, |l| l.n + 1),
            at: now(),
            by,
            title,
            body: body.chars().take(BODY_MAX).collect(),
            pictures,
            buttons: clean,
            form,
        })
    }

    /// The ids of the asks that are so: found before any's written to, as one written to is copied.
    fn which(&self, so: impl Fn(&KeptAsk) -> bool) -> Vec<String> {
        self.asks.iter().filter(|(_, a)| so(a)).map(|(aid, _)| aid.clone()).collect()
    }

    fn get(&self, aid: &str) -> Option<&KeptAsk> {
        self.asks.get(aid).map(|a| &**a)
    }
}

/// What a request gives of an ask's version (inbox_raise, inbox_revise, a model's questions): each None taken from
/// the version before.
#[derive(Default)]
struct Given {
    title: Option<String>,
    body: Option<String>,
    pictures: Option<Vec<wire::InboxPictureData>>,
    buttons: Option<Vec<wire::InboxButton>>,
    form: Option<Vec<wire::TaskField>>,
}

impl Given {
    fn raised(r: &wire::InboxRaise) -> Self {
        Given {
            title: r.title.clone().flatten(),
            body: Some(r.body.clone()),
            pictures: r.pictures.clone().flatten(),
            buttons: Some(r.buttons.clone()),
            form: r.form.clone().flatten(),
        }
    }

    fn revised(r: &wire::InboxRevise) -> Self {
        Given {
            title: r.title.clone().flatten(),
            body: r.body.clone().flatten(),
            pictures: r.pictures.clone().flatten(),
            buttons: r.buttons.clone().flatten(),
            form: r.form.clone().flatten(),
        }
    }
}

fn valid_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphanumeric() || c == '_')
        && name.len() <= 100
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

/// Every subscribed head that may read the asking chat told the ask as it is (inbox_changed); waits woken.
fn tell(server: &Server, aid: &str, removed: bool) {
    let Some(ask) = server.inbox.get(aid).cloned() else {
        return;
    };
    tell_ask(server, &ask, removed);
}

fn tell_ask(server: &Server, ask: &KeptAsk, removed: bool) {
    server.inbox.changed.notify_waiters();
    let session = server.sessions.get(&ask.session);
    let _telling = server.inbox.asks.telling();
    for (&conn, c) in &server.connections {
        if !c.subscribed || !server.allowed(conn, Level::BaudeRead, session) {
            continue;
        }
        server.send(
            conn,
            wire::InboxChanged { ask: ask.shown(ask.draft_for(server, conn)), removed: removed.then_some(Some(true)), ..Default::default() },
        );
    }
}

fn listing(server: &Server, conn: u64) -> Vec<wire::InboxAsk> {
    listed(&server.inbox.asks, |a| {
        server
            .allowed(conn, Level::BaudeRead, server.sessions.get(&a.session))
            .then(|| a.shown(a.draft_for(server, conn)))
    })
}

/// The asks the Inbox lists, oldest first, as shown has each (None: one that who asks may not see).
fn listed(asks: &ById, shown: impl Fn(&KeptAsk) -> Option<wire::InboxAsk>) -> Vec<wire::InboxAsk> {
    let mut asks: Vec<&KeptAsk> = asks
        .values()
        .map(|a| &**a)
        .filter(|a| matches!(a.status, Status::Waiting | Status::Stopped) || a.dismissed())
        .collect();
    asks.sort_by(|a, b| a.at.total_cmp(&b.at));
    asks.into_iter().filter_map(shown).collect()
}

/// The Inbox's list, for one of this machine's own apps.
pub(crate) fn list(asks: Arc<Published>, to: Answerer, req: Req) {
    tokio::task::spawn_blocking(move || {
        let reply = |asks: &ById| {
            // (its own user's: their draft, KeptAsk.draft_for's None)
            let asks = listed(asks, |a| Some(a.shown(Some(a.draft.clone()))));
            Outgoing::from(wire::InboxReply { req: req.clone(), asks, ..Default::default() }).to_json()
        };
        asks.send(reply, |reply| {
            let _ = to.queue(reply);
        });
    });
}

fn acting(server: &Server, conn: u64) -> Option<&str> {
    server.connections.get(&conn).and_then(|c| c.acting.as_deref())
}

fn has_task(server: &Server, conn: u64) -> bool {
    server.connections.get(&conn).is_some_and(|c| c.task.is_some())
}

/// A connection come through the mesh, not a chat's own tools judged as its starter.
pub(crate) fn tunneled(server: &Server, conn: u64) -> bool {
    server
        .connections
        .get(&conn)
        .is_some_and(|c| c.origin.is_some() && c.acting.is_none())
}

/// Who what a chat asks now is for: whose message its turn is, else whose chat it is.
fn asked_of(session: &crate::state::Session) -> Option<String> {
    session.meta.turn_by.clone().or_else(|| session.meta.operator.clone())
}

fn mut_ask<'a>(server: &'a mut Server, aid: &str) -> &'a mut KeptAsk {
    server.inbox.asks.get_mut(aid).expect("an ask found")
}

/// Keep access failures typed through the Inbox request boundary.
enum ActionError {
    Access(Level),
    Other(String),
}

impl From<String> for ActionError {
    fn from(text: String) -> Self { Self::Other(text) }
}

impl From<&str> for ActionError {
    fn from(text: &str) -> Self { Self::Other(text.into()) }
}

impl ActionError {
    fn reply(self, server: &Server, req: Req) -> Outgoing {
        match self {
            Self::Access(cap) => agent_access::refusal(server, req, cap).into(),
            Self::Other(text) => error_req(req, text),
        }
    }
}

type Action<T> = std::result::Result<T, ActionError>;

/// Check before changing an ask, writing an attachment or interrupting a turn.
fn writer_for(server: &Server, conn: u64, sid: &str) -> Action<Writer> {
    let session = server.sessions.get(sid).ok_or_else(|| say("host_errors.no_task", &[]))?;
    let writer = Writer::from_connection(server, conn);
    writer.check(server, session, false).map_err(ActionError::Access)?;
    Ok(writer)
}

impl KeptAsk {
    fn denied_part(&self, server: &Server, session: &crate::state::Session) -> Option<(&Writer, Level)> {
        self.writers.values().find_map(|writer| {
            writer.check(server, session, false).err().map(|cap| (writer, cap))
        })
    }

    /// Build a delivery copy without changing the saved thread. Filter text
    /// and attachments together, including comments containing only pictures.
    fn authorized(&mut self, server: &Server, specific: Option<&str>) -> Action<()> {
        let Some(session) = server.sessions.get(&self.session) else { return Ok(()) };
        let check = |key: &str| self.writers.get(key).unwrap_or(&Writer::Unknown)
            .check(server, session, false).map_err(ActionError::Access);
        if let Some(key) = specific {
            check(key)?;
        }
        // A revised ask can have both a button answer and pending comments
        // from the previous version. Send the button as its own message.
        let has_answer = self.writers.contains_key("");
        if has_answer && specific.is_none() && check("").is_ok() {
            self.comment = None;
            for comment in &mut self.comments {
                comment.pending = false;
            }
            return Ok(());
        }
        if !self.comments.iter().any(|c| c.pending) {
            return check("");
        }
        let mut held = None;
        for c in self.comments.iter_mut().filter(|c| c.pending) {
            if let Err(issue) = check(&c.id) {
                c.pending = false;
                held = Some(issue);
            }
        }
        self.comment = self.comments.iter().rev().find(|c| c.pending).map(|c| c.id.clone());
        if self.comment.is_none() && let Some(issue) = held {
            return Err(issue);
        }
        // Never repeat a button, form or dismissal in a comment delivery.
        let at = self.comments.iter().rev().find(|c| c.pending).and_then(|c| c.at.as_f64()).unwrap_or_default();
        self.answer = Some(Answer { button: -1, at, ..Default::default() });
        self.join_comments();
        Ok(())
    }

    fn join_comments(&mut self) {
        if let Some(answer) = self.answer.as_mut().filter(|a| a.button == -1) {
            answer.text = Some(self.comments.iter().filter(|c| c.pending && !c.text.is_empty())
                .map(|c| c.text.as_str()).collect::<Vec<_>>().join("\n\n").chars().take(TEXT_MAX).collect());
        }
    }

    /// What was written to it by this id is taken (say_op).
    fn took(&mut self, id: Option<String>) {
        self.taken.extend(id);
        self.taken.drain(..self.taken.len().saturating_sub(TAKEN_MOST));
    }

    /// Answered (answer: how; None for one closed some other way), its proposal and where it was sent let go of.
    fn close(&mut self, status: Status, answer: Option<Answer>, at: f64) {
        if answer.is_some() {
            self.answer = answer;
        }
        self.status = status;
        self.proposal = None;
        self.sent_to = None;
        self.sent_to_name = None;
        self.done = Some(at);
    }

    /// Waiting again (revised, or replied in its thread).
    fn reopen(&mut self) {
        self.status = Status::Waiting;
        self.answer = None;
        self.proposal = None;
        self.tell = false;
        self.writers.remove("");
        if !self.comments.iter().any(|comment| comment.pending) {
            self.writers.clear();
        }
    }
}

/// The chat sid, as its own tools ask of it: Err if conn isn't its tools', may not write to it, or it's gone or
/// archived.
fn own(server: &Server, conn: u64, sid: Option<&str>) -> Result<String> {
    let session = sid.and_then(|sid| server.sessions.get(sid));
    match session {
        Some(session)
            if session.deleting.is_none()
                && acting(server, conn) == sid
                && !has_task(server, conn)
                && server.allowed(conn, Level::BaudeWrite, Some(session)) =>
        {
            if session.meta.archived {
                return Err(say("inbox.chat_archived", &[]));
            }
            Ok(session.session_id().to_owned())
        }
        _ => Err(say("inbox.not_own", &[])),
    }
}

fn no_ask(aid: &str) -> String {
    say_with("inbox.no_ask", &[("ask", aid.into())])
}

/// The ask aid a chat's request (of session sid) names: Err if it isn't that chat's own, or conn isn't its tools'.
fn chat_ask(server: &Server, conn: u64, aid: &str, sid: Option<&str>) -> Result<String> {
    let Some(ask) = server.inbox.get(aid) else {
        return Err(no_ask(aid));
    };
    if !ask.is_chats() || Some(ask.session.as_str()) != sid {
        return Err(say("inbox.not_own", &[]));
    }
    match server.sessions.get(&ask.session) {
        Some(session)
            if acting(server, conn) == Some(session.session_id())
                && !has_task(server, conn)
                && server.allowed(conn, Level::BaudeRead, Some(session)) =>
        {
            Ok(aid.to_owned())
        }
        _ => Err(say("inbox.not_own", &[])),
    }
}

/// The ask aid: Err if there's none, or conn may not manage the asking chat (or the Bot it's sent to, as_ when it
/// acts as that Bot).
fn find(server: &Server, conn: u64, aid: &str, as_: Option<&str>, write: bool) -> Result<String> {
    let Some(ask) = server.inbox.get(aid) else {
        return Err(no_ask(aid));
    };
    let session = server.sessions.get(&ask.session);
    let sent = ask.sent_to.as_deref().and_then(|sid| server.sessions.get(sid));
    let rule = if write { Level::BaudeWrite } else { Level::BaudeRead };
    let origin = server
        .connections
        .get(&conn)
        .and_then(|c| c.origin.as_ref())
        .map(|o| o.member.as_str());
    let forwarded = ask.sent_to.is_some()
        && as_ == ask.sent_to.as_deref()
        && ask.sent_to_host.is_some()
        && origin.is_some_and(|o| ask.sent_to_host.as_deref() == Some(o));
    if !server.allowed(conn, rule, session)
        && !sent.is_some_and(|b| acting(server, conn) == Some(b.session_id()))
        && !forwarded
    {
        return Err(no_ask(aid));
    }
    Ok(aid.to_owned())
}

/// find, to answer it: somebody who sees the ask but may not write to its chat is told so, not that there's none.
fn find_to_answer(server: &Server, conn: u64, aid: &str, as_: Option<&str>) -> Action<String> {
    find(server, conn, aid, as_, true).map_err(|gone| {
        let session = server.inbox.get(aid).and_then(|a| server.sessions.get(&a.session));
        match session.filter(|s| server.allowed(conn, Level::BaudeRead, Some(s))) {
            Some(session) => ActionError::Access(server.lacking(conn, Level::BaudeWrite, session)),
            None => gone.into(),
        }
    })
}

/// A task's run's script, as its requests name it: its run's id and token.
struct Run<'a> {
    run: &'a str,
    token: Option<&'a str>,
}

/// The ask a script's request names, and its run's Bot: Err if the run isn't going with that token, or the ask isn't
/// its own.
fn run_ask(server: &Server, run: &Run, aid: &str) -> Result<(String, String)> {
    let (sid, ..) = crate::tasks::run_held(server, run.run, run.token)
        .ok_or_else(|| say("host_errors.no_run", &[]))?;
    let Some(ask) = server.inbox.get(aid) else {
        return Err(no_ask(aid));
    };
    if ask.run.as_deref() != Some(run.run) {
        return Err(say("inbox.not_yours", &[]));
    }
    Ok((aid.to_owned(), sid))
}

/// A line in the asking run's log, for an ask of a task's run.
fn run_log(server: &Server, ask: &KeptAsk, kind: wire::TaskLogLineKind, said: &str, values: Option<&forms::Values>) {
    if let Some(rid) = ask.run.as_deref().filter(|r| !r.is_empty()) {
        crate::tasks::run_log(server, &ask.session, rid, kind, said, values);
    }
}

/// A run ended: its asks still waiting, stopped; those it's done with (answered, withdrawn), let go of.
pub(crate) fn run_over(server: &mut Server, rid: &str) {
    let mut changed = Vec::new();
    let mut dropped = false;
    for aid in server.inbox.which(|a| a.run.as_deref() == Some(rid)) {
        let a = mut_ask(server, &aid);
        if a.status == Status::Waiting {
            a.status = Status::Stopped;
            a.proposal = None;
            a.sent_to = None;
            a.sent_to_name = None;
            changed.push(aid);
        } else if matches!(a.status, Status::Answered | Status::Withdrawn) && !a.dismissed() {
            server.inbox.asks.remove(&aid);
            dropped = true;
        }
    }
    if !changed.is_empty() || dropped {
        server.inbox.save();
    }
    for aid in changed {
        tell(server, &aid, false);
    }
}

/// The run rid's secrets masked in its asks, once it has some (its versions as its Bot's asks show them).
pub(crate) fn masked(server: &mut Server, sid: &str, rid: &str) {
    let mine: Vec<String> = server
        .inbox
        .asks
        .iter()
        .filter(|(_, a)| a.run.as_deref() == Some(rid))
        .map(|(k, _)| k.clone())
        .collect();
    for aid in &mine {
        let versions: Vec<KeptVersion> = server.inbox.asks[aid]
            .versions
            .iter()
            .map(|v| match crate::tasks::ask_mask(server, sid, rid) {
                Some(m) => KeptVersion {
                    title: v.title.as_deref().map(|t| m.text(t)),
                    body: m.body(&v.body, v.pictures.iter().map(|p| p.name.as_str())),
                    pictures: v.pictures.iter().map(|p| KeptPicture { name: m.name(&p.name), ..p.clone() }).collect(),
                    buttons: v.buttons.iter().map(|b| m.button(b)).collect(),
                    form: m.form(&v.form),
                    ..v.clone()
                },
                None => v.clone(),
            })
            .collect();
        server.inbox.asks.get_mut(aid).unwrap().versions = versions;
    }
    if !mine.is_empty() {
        server.inbox.save();
        for aid in &mine {
            tell(server, aid, false);
        }
    }
}

/// A task's script's ask: raised for its run's Bot.
fn run_raise(server: &mut Server, conn: u64, r: &wire::InboxRaise, run: &Run) -> Result<(String, i64)> {
    let (sid, task, name) = crate::tasks::run_held(server, run.run, run.token)
        .ok_or_else(|| say("host_errors.no_run", &[]))?;
    let masked = match crate::tasks::ask_mask(server, &sid, run.run) {
        Some(m) => {
            let pictures = r.pictures.clone().flatten().unwrap_or_default();
            wire::InboxRaise {
                title: r.title.clone().map(|t| t.map(|t| m.text(&t))),
                body: m.body(&r.body, pictures.iter().map(|p| p.name.as_str())),
                buttons: r.buttons.iter().map(|b| m.button(b)).collect(),
                form: r.form.clone().map(|f| f.map(|f| m.form(&f))),
                pictures: r.pictures.clone().map(|p| {
                    p.map(|p| p.into_iter().map(|p| wire::InboxPictureData { name: m.name(&p.name), ..p }).collect())
                }),
                ..r.clone()
            }
        }
        None => r.clone(),
    };
    let version = server.inbox.version(Given::raised(&masked), server.ahead.copied(conn).as_deref(), None, None)?;
    let aid = new_ask_id();
    let said = title_of(&version);
    let ask = KeptAsk {
        id: aid.clone(),
        session: sid.clone(),
        bot: bot_name(server, &sid),
        task: Some(task),
        task_name: Some(name),
        run: Some(run.run.to_owned()),
        for_operator: server.sessions.get(&sid).and_then(asked_of),
        at: version.at,
        status: Status::Waiting,
        versions: vec![version],
        ..Default::default()
    };
    server.inbox.asks.insert(aid.clone(), ask);
    server.inbox.save();
    crate::tasks::run_log(server, &sid, run.run, wire::TaskLogLineKind::Ask, &said, None);
    tell(server, &aid, false);
    Ok((aid, 1))
}

/// Its status and answer as its asker's told them, for an inbox_answered.
fn answered_reply(req: Req, aid: &str, ask: Option<&KeptAsk>, version: Option<i64>) -> wire::InboxAnswered {
    let (status, answer) = ask.map_or((Status::Stopped, None), KeptAsk::asker_sees);
    let status = match status {
        Status::Waiting => wire::InboxAnsweredStatus::Waiting,
        Status::Answered => wire::InboxAnsweredStatus::Answered,
        Status::Withdrawn => wire::InboxAnsweredStatus::Withdrawn,
        Status::Stopped => wire::InboxAnsweredStatus::Stopped,
    };
    wire::InboxAnswered {
        req,
        ask: aid.to_owned(),
        status,
        answer: Some(answer.map(Answer::shown)),
        version: version.map(|v| Some(v.into())),
        ..Default::default()
    }
}

type Req = Option<Option<baude_wire::Integer>>;

/// inbox_wait of a task's script: the ask as it is once it isn't waiting, or timeout's up (its run waiting for input
/// meanwhile, its clock stopped), or its run's stopped.
fn run_wait(host: &Host, server: &mut Server, conn: u64, w: &wire::InboxWait, run: &Run, req: Req) -> Option<Outgoing> {
    let (aid, _sid) = match run_ask(server, run, &w.ask) {
        Ok(got) => got,
        Err(issue) => return Some(error_req(req, issue)),
    };
    let rid = run.run.to_owned();
    let timeout = w.timeout.clone().flatten().and_then(|t| t.as_f64()).map(|t| t.max(0.0));
    let end = timeout.map(|t| tokio::time::Instant::now() + Duration::from_secs_f64(t));
    let waits = server.inbox.get(&aid).is_some_and(|a| a.status == Status::Waiting)
        && timeout.is_none_or(|t| t > 0.0);
    if waits {
        crate::tasks::run_waiting(server, &rid, true);
    }
    let changed = server.inbox.changed.clone();
    let host = host.clone();
    tokio::spawn(async move {
        loop {
            let notified = changed.notified();
            {
                let server = host.lock().unwrap();
                let waiting = server
                    .inbox
                    .get(&aid)
                    .is_some_and(|a| a.asker_sees().0 == Status::Waiting);
                if !waiting
                    || crate::tasks::run_stopping(&server, &rid)
                    || end.is_some_and(|e| tokio::time::Instant::now() >= e)
                {
                    break;
                }
            }
            let until = end.unwrap_or_else(|| tokio::time::Instant::now() + Duration::from_millis(500));
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep(Duration::from_millis(500)) => {}
                () = tokio::time::sleep_until(until) => {}
            }
        }
        let mut server = host.lock().unwrap();
        if waits {
            crate::tasks::run_waiting(&mut server, &rid, false);
        }
        let answer = answered_reply(req, &aid, server.inbox.get(&aid), None);
        server.send(conn, answer);
    });
    None
}

fn raise(server: &mut Server, conn: u64, r: &wire::InboxRaise) -> Result<(String, i64)> {
    if let Some(run) = r.run.as_deref() {
        return run_raise(server, conn, r, &Run { run, token: r.token.as_deref() });
    }
    let version = server.inbox.version(Given::raised(r), server.ahead.copied(conn).as_deref(), None, None)?;
    let sid = own(server, conn, r.session.as_deref())?;
    let aid = new_ask_id();
    let ask = KeptAsk {
        id: aid.clone(),
        session: sid.clone(),
        bot: bot_name(server, &sid),
        chat: chat_of(server, &sid),
        for_operator: server.sessions.get(&sid).and_then(asked_of),
        at: version.at,
        status: Status::Waiting,
        versions: vec![version],
        ..Default::default()
    };
    server.inbox.asks.insert(aid.clone(), ask);
    server.inbox.save();
    tell(server, &aid, false);
    Ok((aid, 1))
}

fn withdraw(server: &mut Server, conn: u64, w: &wire::InboxWithdraw) -> Result<String> {
    let aid = match w.run.as_deref() {
        None => chat_ask(server, conn, &w.ask, w.session.as_deref())?,
        Some(run) => run_ask(server, &Run { run, token: w.token.as_deref() }, &w.ask)?.0,
    };
    let ask = mut_ask(server, &aid);
    if ask.status == Status::Waiting {
        ask.status = Status::Withdrawn;
        ask.proposal = None;
        ask.done = Some(now());
    }
    server.inbox.save();
    tell(server, &aid, false);
    Ok(aid)
}

/// The button a press picks of an ask's latest version (version: the one it was pressed on, if it says), and its
/// form's values (values: as the press gave them, any JSON in the schema).
fn picked(
    ask: &KeptAsk,
    button: i64,
    values: Option<&BTreeMap<String, Value>>,
    version: Option<i64>,
) -> Result<(KeptVersion, usize, forms::Values)> {
    let v = ask.last().cloned().unwrap_or_default();
    if version.is_some_and(|n| n != ask.version_n()) {
        return Err(say("inbox.changed", &[]));
    }
    if !(0..v.buttons.len() as i64).contains(&button) {
        return Err(say_with("inbox.no_button", &[("n", button.into())]));
    }
    let mut picked_values = forms::Values::new();
    if !v.form.is_empty() {
        let mut given = Map::new();
        for f in &v.form {
            if let Some(d) = &f.default {
                given.insert(f.name.clone(), d.clone());
            }
        }
        for (k, val) in values.into_iter().flatten() {
            given.insert(k.clone(), val.clone());
        }
        picked_values = forms::answered(&Value::Object(given), &v.form)?;
    }
    Ok((v, button as usize, picked_values))
}

fn answer_question(
    server: &mut Server,
    sid: &str,
    rid: &str,
    answers: Option<BTreeMap<String, String>>,
    said: Option<&str>,
) -> Result<()> {
    let Some(session) = server.sessions.get_mut(sid) else {
        return Err(say("inbox.not_waiting", &[]));
    };
    let Some(held) = session.asks.get(rid).cloned() else {
        return Err(say("inbox.not_waiting", &[]));
    };
    let Some(process) = session.process.as_ref() else {
        return Err(say("inbox.not_waiting", &[]));
    };
    // (the agent's own AskUserQuestion input, any JSON it sent: answered with its answers in it)
    let inp = held.input();
    let decision = if let Some(answers) = answers {
        let mut updated = if inp.is_object() { inp } else { json!({}) };
        updated["answers"] = json!(answers);
        Decision::Allow { updated_input: updated }
    } else if let Some(said) = said.filter(|t| !t.is_empty()) {
        Decision::Deny { message: format!("The user didn't pick from your questions; they wrote instead:\n\n{said}") }
    } else {
        Decision::Deny { message: "The user chose not to answer. Carry on without their answers, or ask in your reply.".into() }
    };
    process.send(Out::decided(Some(RpcId::Text(rid.to_owned())), decision).line());
    session.asks.remove(rid);
    session.ask_due.remove(rid);
    server.dirty = true;
    Ok(())
}

fn answer_by_question(server: &mut Server, conn: u64, aid: &str, p: &wire::InboxPress) -> Result<String> {
    let ask = server.inbox.get(aid).cloned().unwrap();
    if ask.status != Status::Waiting {
        return Err(say("inbox.not_waiting", &[]));
    }
    let (v, n, values) = picked(&ask, button_of(p), p.values.clone().flatten().as_ref(), version_of(p))?;
    let answers = question_answers(&ask.question_input.clone().unwrap_or_default(), &v, n, &values);
    answer_question(server, &ask.session, ask.question.as_deref().unwrap_or_default(), answers, None)?;
    let at = now();
    let label = v.buttons[n].label.clone();
    let operator = crate::access::operator_of(server, conn);
    mut_ask(server, aid).close(
        Status::Answered,
        Some(Answer { button: n as i64, label, values, at, operator, ..Default::default() }),
        at,
    );
    server.inbox.save();
    tell(server, aid, false);
    Ok(aid.to_owned())
}

fn button_of(p: &wire::InboxPress) -> i64 {
    p.button.as_i64().unwrap_or(-1)
}

fn version_of(p: &wire::InboxPress) -> Option<i64> {
    p.version.clone().flatten().and_then(|v| v.as_i64())
}

fn press(server: &mut Server, conn: u64, p: &wire::InboxPress) -> Action<String> {
    let as_ = p.r#as.clone().flatten();
    let aid = find_to_answer(server, conn, &p.ask, as_.as_deref())?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let writer = writer_for(server, conn, &ask.session)?;
    if ask.question.is_some() {
        return Ok(answer_by_question(server, conn, &aid, p)?);
    }
    let mut by: Option<String> = None;
    if let Some(as_) = &as_ {
        let acts = acting(server, conn);
        if (Some(as_) != Some(&ask.session) && Some(as_) != ask.sent_to.as_ref())
            || acts.is_some_and(|a| a != as_)
        {
            return Err(no_ask(&ask.id).into());
        }
        by = Some(bot_name(server, as_).unwrap_or_else(|| {
            match (&ask.sent_to, &ask.sent_to_name) {
                (Some(to), Some(name)) if to == as_ && !name.is_empty() => name.clone(),
                _ => "Bot".into(),
            }
        }));
    }
    if ask.status != Status::Waiting {
        return Err(say("inbox.not_waiting", &[]).into());
    }
    let (v, n, values) = picked(&ask, button_of(p), p.values.clone().flatten().as_ref(), version_of(p))?;
    let label = v.buttons[n].label.clone();
    let mut done = false;
    let operator = crate::access::operator_of(server, conn).filter(|_| by.is_none());
    {
        let a = mut_ask(server, &aid);
        if let Some(by) = by.as_ref().filter(|_| as_ != a.sent_to) {
            // (a Bot's own pick on an ask of its chat's: a proposal for the person to take)
            a.proposal = Some(wire::InboxProposal {
                model: by.clone(),
                name: by.clone(),
                status: wire::InboxProposalStatus::Ready,
                button: Some(Some((n as i64).into())),
                values: Some(Some(forms::wire_values(&values))),
                text: Some(None),
            });
        } else {
            let at = now();
            a.answer = Some(Answer { button: n as i64, label: label.clone(), values: values.clone(), by, operator, at, ..Default::default() });
            a.status = Status::Answered;
            a.proposal = None;
            a.sent_to = None;
            a.sent_to_name = None;
            if a.is_chats() {
                a.writers.insert(String::new(), writer);
                a.tell = true;
                a.done = Some(at);
            }
            done = true;
        }
    }
    server.inbox.save();
    if done && ask.is_chats() {
        server.inbox.woken = true;
    }
    if done {
        let said = if values.is_empty() {
            label
        } else {
            format!("{label} {}", crate::text::json_str(&json!(values)))
        };
        run_log(server, &ask, wire::TaskLogLineKind::Answer, &said, Some(&values).filter(|v| !v.is_empty()));
    }
    tell(server, &aid, false);
    Ok(aid)
}

fn revise(server: &mut Server, conn: u64, r: &wire::InboxRevise) -> Result<(String, i64, Option<Answer>)> {
    let run = r.run.clone().flatten();
    let token = r.token.clone().flatten();
    let scripts = run.is_some();
    let (aid, by, given) = if let Some(run) = run.as_deref() {
        let (aid, sid) = run_ask(server, &Run { run, token: token.as_deref() }, &r.ask)?;
        let masked = match crate::tasks::ask_mask(server, &sid, run) {
            Some(m) => {
                let pictures = r.pictures.clone().flatten().unwrap_or_default();
                wire::InboxRevise {
                    title: r.title.clone().map(|t| t.map(|t| m.text(&t))),
                    body: r.body.clone().map(|b| b.map(|b| m.body(&b, pictures.iter().map(|p| p.name.as_str())))),
                    buttons: r.buttons.clone().map(|b| b.map(|b| b.iter().map(|b| m.button(b)).collect())),
                    form: r.form.clone().map(|f| f.map(|f| m.form(&f))),
                    pictures: r.pictures.clone().map(|p| {
                        p.map(|p| p.into_iter().map(|p| wire::InboxPictureData { name: m.name(&p.name), ..p }).collect())
                    }),
                    ..r.clone()
                }
            }
            None => r.clone(),
        };
        (aid, None, Given::revised(&masked))
    } else {
        if server.inbox.get(&r.ask).is_some_and(|a| a.question.is_some()) {
            return Err("a chat's questions are its model's call's: they aren't revised".into());
        }
        let aid = find(server, conn, &r.ask, None, true)?;
        let by = bot_name(server, &server.inbox.get(&aid).unwrap().session.clone());
        (aid, by, Given::revised(r))
    };
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let own = scripts
        || ask.is_chats() && acting(server, conn) == Some(ask.session.as_str()) && !has_task(server, conn);
    let reopens = own && ask.status == Status::Answered;
    let before = if reopens && ask.tell { ask.answer.clone() } else { None };
    if ask.status != Status::Waiting && !reopens {
        return Err(say("inbox.not_waiting", &[]));
    }
    let version = server.inbox.version(given, server.ahead.copied(conn).as_deref(), ask.last(), by)?;
    let a = mut_ask(server, &aid);
    a.versions.push(version);
    if a.versions.len() > VERSIONS_MAX {
        // (its first kept, and the latest)
        let keep = a.versions.split_off(a.versions.len() - (VERSIONS_MAX - 1));
        a.versions.truncate(1);
        a.versions.extend(keep);
    }
    let n = a.versions.len() as i64;
    a.reopen();
    server.inbox.save();
    tell(server, &aid, false);
    Ok((aid, n, before))
}

fn thread_reply(server: &mut Server, conn: u64, t: &wire::InboxThreadReply) -> Result<String> {
    let aid = find(server, conn, &t.ask, None, true)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    if str::trim(&t.text).is_empty() {
        return Err("nothing to reply".into());
    }
    if ask.question.is_some()
        || !ask.is_chats()
        || acting(server, conn) != Some(ask.session.as_str())
        || has_task(server, conn)
    {
        return Err(say("inbox.reply_not_yours", &[]));
    }
    let by = server.sessions.get(&ask.session).and_then(crate::state::Session::name);
    if !matches!(ask.status, Status::Waiting | Status::Answered) || !ask.comments.iter().any(|c| c.by.is_none()) {
        return Err(say("inbox.reply_nothing_written", &[]));
    }
    if ask.comments.iter().any(|c| c.pending)
        || ask.status == Status::Answered && ask.answer.as_ref().map_or(-1, |a| a.button) != -1
    {
        return Err(say("inbox.reply_answered_since", &[]));
    }
    let a = mut_ask(server, &aid);
    a.comments.push(wire::InboxAskCommentsItem {
        id: uuid::Uuid::new_v4().to_string(),
        text: t.text.chars().take(REPLY_MAX).collect(),
        at: number(now()),
        pending: false,
        by: Some(by.filter(|b| !b.is_empty()).unwrap_or_else(|| "?".into())),
        attachments: None,
    });
    a.reopen();
    a.comment = None;
    a.replied = None;
    server.inbox.save();
    tell(server, &aid, false);
    Ok(aid)
}

fn remove(server: &mut Server, conn: u64, aid: &str) -> Result<String> {
    let aid = find(server, conn, aid, None, true)?;
    if server.inbox.get(&aid).unwrap().status != Status::Stopped {
        return Err(say("inbox.not_stopped", &[]));
    }
    let ask = server.inbox.asks.remove(&aid).unwrap();
    server.inbox.save();
    tell_ask(server, &ask, true);
    Ok(aid)
}

/// A content block of an image or a PDF, as an agent's sent one (its bytes base64) and a head attaches one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Block {
    #[serde(rename = "type", default, deserialize_with = "crate::given::string")]
    kind: Option<String>,
    #[serde(default, deserialize_with = "crate::given::lenient")]
    source: Option<Source>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::string")]
    title: Option<String>,
}

/// Where a block's bytes are: base64 in it.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Source {
    #[serde(rename = "type", default, deserialize_with = "crate::given::string")]
    kind: Option<String>,
    #[serde(default, deserialize_with = "crate::given::string")]
    media_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "crate::given::string")]
    data: Option<String>,
}

impl Block {
    /// An attachment as a head sends it (any JSON, in the schema: read here), read as a block.
    fn given(given: &BTreeMap<String, Value>) -> Self {
        crate::given::read_as(&json!(given)).unwrap_or_default()
    }
}

/// An attachment of a reply (a content block, as its agent will be sent it), kept.
fn attachment(server: &mut Server, block: &Block) -> Result<wire::InboxAskCommentsItemAttachmentsItem> {
    let kind = block.kind.as_deref().unwrap_or_default();
    let only = || "only images and PDFs can be attached here".to_owned();
    let Some(src) = block.source.as_ref().filter(|s| s.kind.as_deref() == Some("base64")) else {
        return Err(only());
    };
    if !matches!(kind, "image" | "document") {
        return Err(only());
    }
    let mime = src.media_type.as_deref().unwrap_or_default();
    if kind == "image" && !mime.starts_with("image/") || kind == "document" && mime != "application/pdf" {
        return Err(only());
    }
    let title = block.title.as_deref().filter(|t| !t.is_empty());
    let too_big = || say_with("inbox.too_big", &[("name", (title.unwrap_or(kind)).into()), ("max", ATTACHMENT_MAX.into())]);
    let Some(data) = src.data.as_deref() else {
        return Err(too_big());
    };
    if data.len() > ATTACHMENT_MAX * 4 / 3 + 4 {
        return Err(too_big());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(data)
        .map_err(|_| "an attachment that isn't base64".to_owned())?;
    if bytes.len() > ATTACHMENT_MAX {
        return Err(too_big());
    }
    let sha = server.inbox.keep(&bytes)?;
    Ok(wire::InboxAskCommentsItemAttachmentsItem {
        kind: kind.to_owned(),
        media_type: Some(mime.to_owned()),
        name: Some(title.unwrap_or_default().to_owned()),
        sha,
        size: Some((bytes.len() as i64).into()),
    })
}

fn say_op(server: &mut Server, conn: u64, w: &wire::InboxSay) -> Action<String> {
    let aid = find_to_answer(server, conn, &w.ask, None)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let writer = writer_for(server, conn, &ask.session)?;
    // (sent again, its head never told it was taken: it was, whatever's become of the ask since. BaudeInternal#743)
    let given = w.id.clone().filter(|id| crate::state::is_id(id));
    if given.as_ref().is_some_and(|id| ask.taken.contains(id)) {
        return Ok(aid);
    }
    let written = w.text.as_str();
    if let Some(question) = &ask.question {
        if str::trim(written).is_empty() {
            return Err("nothing to send".into());
        }
        if ask.status != Status::Waiting {
            return Err(say("inbox.not_waiting", &[]).into());
        }
        let cut: String = written.chars().take(TEXT_MAX).collect();
        answer_question(server, &ask.session, question, None, Some(&cut))?;
        let (at, operator) = (now(), crate::access::operator_of(server, conn));
        mut_ask(server, &aid).close(
            Status::Answered,
            Some(Answer { button: -1, text: Some(cut), at, operator, ..Default::default() }),
            at,
        );
        mut_ask(server, &aid).took(given);
        server.inbox.save();
        tell(server, &aid, false);
        return Ok(aid);
    }
    let blocks: Vec<Block> = w.attachments.iter().flatten().take(ATTACHMENTS_MOST).map(Block::given).collect();
    if blocks.iter().any(|b| b.kind.as_deref() == Some("document"))
        && server
            .sessions
            .get(&ask.session)
            .is_some_and(|asking| crate::sessions::program(asking.meta.model.as_deref()) != "claude")
    {
        return Err("this chat's model takes images, not PDFs".into());
    }
    let kept = blocks.iter().map(|b| attachment(server, b)).collect::<Result<Vec<_>>>()?;
    if str::trim(written).is_empty() && kept.is_empty() {
        return Err("nothing to send".into());
    }
    match server.sessions.get(&ask.session) {
        Some(session) if session.deleting.is_none() => {
            if ask.is_chats() && session.meta.archived {
                return Err(say("inbox.chat_archived", &[]).into());
            }
        }
        _ => return Err(say("host_errors.no_task", &[]).into()),
    }
    if !matches!(ask.status, Status::Waiting | Status::Answered) {
        return Err(say("inbox.not_waiting", &[]).into());
    }
    let at = now();
    let cid = uuid::Uuid::new_v4().to_string();
    let n = ask.last().map(|v| v.n);
    let operator = crate::access::operator_of(server, conn);
    let a = mut_ask(server, &aid);
    a.took(given);
    a.comments.push(wire::InboxAskCommentsItem {
        id: cid.clone(),
        text: written.chars().take(TEXT_MAX).collect(),
        at: number(at),
        pending: true,
        by: None,
        attachments: (!kept.is_empty()).then_some(kept),
    });
    a.replied = n;
    a.close(Status::Answered, Some(Answer { button: -1, at, operator, ..Default::default() }), at);
    a.join_comments();
    a.writers.remove("");
    a.writers.insert(cid.clone(), writer);
    a.tell = true;
    a.comment = Some(cid);
    let said: String = written.chars().take(200).collect();
    run_log(server, &ask, wire::TaskLogLineKind::Answer, &said, None);
    server.inbox.save();
    tell(server, &aid, false);
    // (delivered once its chat's idle: the watch, woken)
    server.inbox.woken = true;
    Ok(aid)
}

fn dismiss(server: &mut Server, conn: u64, d: &wire::InboxDismiss) -> Action<String> {
    let aid = find_to_answer(server, conn, &d.ask, None)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let writer = if d.quiet == Some(true) && ask.question.is_none() {
        None
    } else {
        Some(writer_for(server, conn, &ask.session)?)
    };
    let at = now();
    let mut hush = d.quiet == Some(true);
    if let Some(question) = &ask.question {
        if ask.status != Status::Waiting {
            return Err(say("inbox.not_waiting", &[]).into());
        }
        answer_question(server, &ask.session, question, None, None)?;
        hush = true;
    }
    if server.inbox.get(&aid).unwrap().status != Status::Waiting {
        return Err(say("inbox.not_waiting", &[]).into());
    }
    let operator = crate::access::operator_of(server, conn);
    let a = mut_ask(server, &aid);
    a.close(
        Status::Answered,
        Some(Answer { button: -2, dismissed: true, quiet: hush, at, operator, ..Default::default() }),
        at,
    );
    if let Some(writer) = writer {
        a.writers.insert(String::new(), writer);
    }
    a.tell = !hush;
    run_log(server, &ask, wire::TaskLogLineKind::Answer, if hush { "dismissed quietly" } else { "dismissed" }, None);
    server.inbox.save();
    tell(server, &aid, false);
    server.inbox.woken = true;
    Ok(aid)
}

fn send_now(server: &mut Server, conn: u64, n: &wire::InboxSendNow) -> Action<String> {
    let aid = find_to_answer(server, conn, &n.ask, None)?;
    let ask = server.inbox.get(&aid).cloned().unwrap();
    let pending: Vec<&wire::InboxAskCommentsItem> = ask.comments.iter().filter(|c| c.pending).collect();
    if pending.is_empty() || !n.comment.is_empty() && !pending.iter().any(|c| c.id == n.comment) {
        return Err("no pending comment".into());
    }
    if ask.status != Status::Answered || ask.answer.is_none() {
        return Err("the ask isn't answered: it was revised since".into());
    }
    writer_for(server, conn, &ask.session)?;
    let specific = (!n.comment.is_empty()).then_some(n.comment.as_str());
    let sent = deliver_one(server, &aid, true, specific)?;
    server.inbox.save();
    if sent {
        tell(server, &aid, false);
    } else {
        server.inbox.woken = true;
    }
    Ok(aid)
}

fn sent_text(server: &Server, ask: &KeptAsk, note: Option<&str>, host: bool) -> String {
    let mut head = if ask.is_chats() {
        say_with(
            "inbox.chat_sent",
            &[("chat", ask.chat.as_deref().unwrap_or_default().into()), ("ask", (&ask.id).into())],
        )
    } else {
        say_with(
            "inbox.bot_sent",
            &[
                ("task", (&ask.task_name).into()),
                ("ask", (&ask.id).into()),
                ("bot", (ask.bot.as_deref().filter(|b| !b.is_empty()).unwrap_or("Bot")).into()),
            ],
        )
    };
    if host {
        head += " ";
        head += &say_with("inbox.sent_host", &[("host", server.name().into()), ("id", server.id().into())]);
    }
    let mut parts = Vec::new();
    if let Some(note) = note.map(str::trim).filter(|n| !n.is_empty()) {
        parts.push(say_with("inbox.forward_note", &[("note", note.into())]));
    }
    parts.push(head);
    parts.push(said(ask, None));
    parts.join("\n\n")
}

fn route(host: &Host, server: &mut Server, conn: u64, r: &wire::InboxRoute) -> Action<(String, Option<String>)> {
    let aid = find_to_answer(server, conn, &r.ask, None)?;
    if server.inbox.get(&aid).unwrap().status != Status::Waiting {
        return Err(say("inbox.not_waiting", &[]).into());
    }
    let bot = r.bot.clone().flatten().filter(|b| !b.is_empty());
    let note = r.note.as_deref();
    if let Some(bot) = &bot
        && let Some(bot_host) = r.bot_host.as_deref().filter(|h| !h.is_empty() && *h != server.id())
    {
        let a = mut_ask(server, &aid);
        a.sent_to = Some(bot.clone());
        a.sent_to_name = Some(r.bot_name.clone().filter(|n| !n.is_empty()).unwrap_or_else(|| "Bot".into()));
        a.sent_to_host = Some(bot_host.to_owned());
        server.inbox.save();
        tell(server, &aid, false);
        let ask = server.inbox.get(&aid).cloned().unwrap();
        return Ok((aid, Some(sent_text(server, &ask, note, true))));
    }
    if let Some(bot) = &bot {
        return to_bot(server, conn, &aid, bot, note).map(|aid| (aid, None));
    }
    if let Some(model) = r.model.clone().flatten().filter(|m| !m.is_empty()) {
        return Ok((to_model(host, server, &aid, &model, r.effort.clone().flatten())?, None));
    }
    mut_ask(server, &aid).proposal = None;
    server.inbox.save();
    tell(server, &aid, false);
    Ok((aid, None))
}

fn to_bot(server: &mut Server, conn: u64, aid: &str, sid: &str, note: Option<&str>) -> Action<String> {
    let ask = server.inbox.get(aid).cloned().unwrap();
    let name = match server.sessions.get(sid) {
        Some(b) if b.deleting.is_none() && b.meta.bot.is_some() && server.allowed(conn, Level::BaudeWrite, Some(b)) => {
            b.meta.bot_name().filter(|n| !n.is_empty()).unwrap_or("Bot").to_owned()
        }
        _ => return Err(format!("no Bot {sid} here").into()),
    };
    let writer = writer_for(server, conn, sid)?;
    let message = sent_text(server, &ask, note, false);
    let sender = if ask.is_chats() {
        let kind = if ask.bot.is_some() { wire::SenderKind::Bot } else { wire::SenderKind::Chat };
        wire::Sender {
            session: Some(ask.session.clone()),
            ..server.sender(kind, ask.chat.as_deref().unwrap_or_default())
        }
    } else {
        wire::Sender {
            session: Some(ask.session.clone()),
            task: ask.task.clone(),
            run: ask.run.clone(),
            ..server.sender(wire::SenderKind::Host, say_with("tasks.sender", &[("name", (&ask.task_name).into())]))
        }
    };
    crate::sessions::take_or_wait(server, sid, uuid::Uuid::new_v4().to_string(), &message, Some(sender), writer)?;
    let a = mut_ask(server, aid);
    a.sent_to = Some(sid.to_owned());
    a.sent_to_name = Some(name);
    server.inbox.save();
    tell(server, aid, false);
    Ok(aid.to_owned())
}

fn to_model(host: &Host, server: &mut Server, aid: &str, model: &str, effort: Option<String>) -> Result<String> {
    if !crate::sessions::can_run(server, Some(model)) {
        return Err(say_with("host_errors.cant_run", &[("host", server.name().into()), ("model", model.into())]));
    }
    let name = server
        .claude_models()
        .iter()
        .find(|m| m.value == model)
        .and_then(|m| m.display_name.as_deref())
        .unwrap_or(model)
        .to_owned();
    mut_ask(server, aid).proposal = Some(wire::InboxProposal {
        model: model.to_owned(),
        name,
        status: wire::InboxProposalStatus::Answering,
        button: Some(None),
        values: Some(None),
        text: Some(None),
    });
    server.inbox.save();
    tell(server, aid, false);
    let ask = server.inbox.get(aid).cloned().unwrap();
    let prompt = format!("{}\n\n{}", say("inbox.model_prompt", &[]), said(&ask, None));
    let key = uuid::Uuid::new_v4().simple().to_string();
    server.inbox.proposing.insert(key.clone(), aid.to_owned());
    let title: String = title(&ask).chars().take(60).collect();
    let start = wire::Start {
        prompt: Some(prompt),
        model: Some(Some(model.to_owned())),
        effort: Some(effort),
        ephemeral: Some(true),
        mode: Some(Some("default".into())),
        ask_timeout: Some(1.into()),
        ask_default: Some(wire::StartAskDefault::Deny),
        start_key: Some(key.clone()),
        title: Some(Some(title)),
        ..Default::default()
    };
    let host = host.clone();
    let owned = aid.to_owned();
    tokio::spawn(async move {
        let mut server = host.lock().unwrap();
        if let Err(issue) = crate::sessions::start_from_host(&mut server, &start) {
            server.inbox.proposing.remove(&key);
            proposed(&mut server, &owned, None, Some(issue));
        }
    });
    Ok(aid.to_owned())
}

/// What a model asked to answer an ask picked: a button (its label or its place), the form's values, and why.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Picked {
    button: Scalar,
    // (any JSON: the form reads its own fields out of it, forms::answered)
    values: Value,
    #[serde(deserialize_with = "given::string")]
    why: Option<String>,
}

impl Picked {
    /// Read out of what it said: the JSON object in it (none, or not one: nothing picked).
    fn of(said: &str) -> Self {
        let object = said.find('{').zip(said.rfind('}')).filter(|(a, b)| a < b).map(|(a, b)| &said[a..=b]);
        object.and_then(|o| given::parse(o.as_bytes())).unwrap_or_default()
    }
}

/// A model's answer to the ask aid (what it said), or why it failed: its proposal.
fn proposed(server: &mut Server, aid: &str, said_text: Option<&str>, failed: Option<String>) {
    let Some(ask) = server.inbox.get(aid).cloned() else {
        return;
    };
    if ask.proposal.as_ref().is_none_or(|p| p.status != wire::InboxProposalStatus::Answering)
        || ask.status != Status::Waiting
    {
        return;
    }
    let v = ask.last().cloned().unwrap_or_default();
    let said_text = said_text.unwrap_or_default();
    let picked = if failed.is_none() { Picked::of(said_text) } else { Picked::default() };
    let button = match &picked.button {
        Scalar::Text(label) => v.buttons.iter().position(|b| &b.label == label).map(|i| i as i64),
        Scalar::Int(n) => Some(*n),
        _ => None,
    };
    let p = mut_ask(server, aid).proposal.as_mut().unwrap();
    match button.filter(|b| (0..v.buttons.len() as i64).contains(b)) {
        None => {
            let fallback = str::trim(said_text).chars().take(500).collect::<String>();
            let why = failed.unwrap_or(if fallback.is_empty() { "no answer".into() } else { fallback });
            p.status = wire::InboxProposalStatus::Failed;
            p.text = Some(Some(why));
        }
        Some(b) => {
            let values: BTreeMap<String, Value> = if v.form.is_empty() {
                BTreeMap::new()
            } else {
                forms::answered(&picked.values, &v.form).map(|v| forms::wire_values(&v)).unwrap_or_else(|_| {
                    let mut fit = BTreeMap::new();
                    for f in &v.form {
                        let name = f.name.as_str();
                        if let Some(given) = picked.values.get(name)
                            && let Ok(mut one) = forms::answered(&json!({name: given}), std::slice::from_ref(f))
                            && let Some(val) = one.remove(name)
                        {
                            fit.insert(name.to_owned(), val.to_value());
                        }
                    }
                    fit
                })
            };
            let why: String = picked.why.as_deref().unwrap_or_default().trim().chars().take(1000).collect();
            p.status = wire::InboxProposalStatus::Ready;
            p.button = Some(Some(b.into()));
            p.values = Some(Some(values));
            p.text = Some((!why.is_empty()).then_some(why));
        }
    }
    server.inbox.save();
    tell(server, aid, false);
}

/// Deliver one answered ask's reply to its asking chat; force (Send to model now): at once, or Err for a refusal.
fn deliver_one(server: &mut Server, aid: &str, force: bool, specific: Option<&str>) -> Action<bool> {
    let mut ask = server.inbox.get(aid).cloned().unwrap();
    let sid = ask.session.clone();
    let (exists, deleting, archived, busy, model) = match server.sessions.get(&sid) {
        Some(session) => (true, session.deleting.is_some(), session.meta.archived, session.busy, session.meta.model.clone()),
        None => (false, false, false, false, None),
    };
    if exists && !deleting && archived {
        chat_gone(server, &sid, false);
        return if force { Err(say("inbox.chat_archived", &[]).into()) } else { Ok(false) };
    }
    if !exists || deleting {
        if force {
            return Err(say("host_errors.no_task", &[]).into());
        }
        return Ok(std::mem::take(&mut mut_ask(server, aid).tell));
    }
    // Re-check all contributors using current rules, even after restart.
    ask.authorized(server, specific)?;
    // (its subscription out: kept till it's back, as its own queue is; pressed, it goes while it's only used up, whose
    // reset may not be known, as a queued message sent now does)
    let chat = &server.sessions[&sid];
    if force && crate::sessions::subscription_off(&chat.meta) {
        return Err(say("held_send.while_disabled", &[]).into());
    }
    if !force && crate::sessions::queue_paused(&server.dir, chat) {
        return Ok(false);
    }
    if busy {
        if !force {
            return Ok(false);
        }
        if !crate::sessions::steers(model.as_deref()) {
            mut_ask(server, aid).tell = true;
            mut_ask(server, aid).urgent = true;
            if let Some(process) = server.sessions.get(&sid).and_then(|s| s.process.as_ref()) {
                let request_id = format!("inbox_{}", uuid::Uuid::new_v4());
                process.send(ToAgent::ControlRequest { request_id, request: Wanted::Interrupt }.line());
            }
            return Ok(false);
        }
    }
    if ask.answer.is_none() {
        let a = mut_ask(server, aid);
        a.tell = false;
        a.urgent = false;
        return Ok(false);
    }
    let answer = ask.answer.clone().unwrap_or_default();
    let seed = format!("{} {} {}", ask.id, crate::text::str_of(&json!(answer.at)), ask.comment.as_deref().unwrap_or_default());
    let said_id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_OID, seed.as_bytes()).to_string();
    let n = ask.last().map(|v| v.n);
    let whole = !ask.is_chats() && answer.text.as_deref().is_some_and(|t| !t.is_empty()) && ask.said_version != n;
    let words = answer_said(&ask, whole);
    let sent: Vec<&wire::InboxAskCommentsItemAttachmentsItem> =
        ask.comments.iter().filter(|c| c.pending).flat_map(|c| c.attachments.iter().flatten()).collect();
    let content = if sent.is_empty() {
        json!(words)
    } else {
        let mut blocks = vec![json!({"type": "text", "text": words})];
        blocks.extend(sent.into_iter().filter_map(|k| block(&server.inbox.folder, k)).map(|b| json!(b)));
        json!(blocks)
    };
    let sender = wire::Sender { session: Some(sid.clone()), ..server.sender(wire::SenderKind::Host, say("inbox.title", &[])) };
    let given = json!({"type": "user", "uuid": said_id, "message": {"role": "user", "content": content}});
    if let Err(issue) = crate::sessions::take_input(server, &sid, given, Some(sender)) {
        if force {
            return Err(issue.into());
        }
        if server.inbox.untold.get(aid) != Some(&issue) {
            eprintln!("telling {sid} its ask {aid} was answered: {issue}");
            server.inbox.untold.insert(aid.to_owned(), issue);
        }
        return Ok(false);
    }
    server.inbox.untold.remove(aid);
    let a = mut_ask(server, aid);
    if ask.comment.is_none() {
        a.writers.remove("");
    }
    for (saved, delivered) in a.comments.iter_mut().zip(&ask.comments) {
        if delivered.pending {
            saved.pending = false;
            a.writers.remove(&saved.id);
        }
    }
    a.comment = a.comments.iter().rev().find(|c| c.pending).map(|c| c.id.clone());
    a.tell = a.comment.is_some() || a.writers.contains_key("");
    if a.tell {
        a.join_comments();
    }
    a.urgent = false;
    if whole {
        a.said_version = n;
    }
    server.dirty = true;
    Ok(true)
}

/// A kept attachment as its agent's sent it (a content block), None if its bytes are gone.
fn block(folder: &Path, kept: &wire::InboxAskCommentsItemAttachmentsItem) -> Option<Block> {
    let data = fs::read(folder.join("pictures").join(&kept.sha)).ok()?;
    Some(Block {
        kind: Some(kept.kind.clone()),
        source: Some(Source {
            kind: Some("base64".to_owned()),
            media_type: kept.media_type.clone(),
            data: Some(base64::engine::general_purpose::STANDARD.encode(data)),
        }),
        title: kept.name.clone().filter(|n| kept.kind == "document" && !n.is_empty()),
    })
}

/// Whether any ask's answer waits to be told its chat.
pub(crate) fn due(server: &Server) -> bool {
    server.inbox.asks.values().any(|a| a.tell)
}

/// Each chat's asks answered and not yet told it, sent it once it's idle (the watch's).
pub(crate) fn deliver(server: &mut Server) {
    server.inbox.woken = false;
    let mut due: Vec<(bool, f64, String)> = server
        .inbox
        .asks
        .values()
        .filter(|a| a.tell && !server.inbox.waiters.contains_key(&a.id))
        .map(|a| (!a.urgent, a.answer.as_ref().map_or(0.0, |x| x.at), a.id.clone()))
        .collect();
    due.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)));
    let mut changed = Vec::new();
    for (_, _, aid) in due {
        if server.inbox.get(&aid).is_some() && deliver_one(server, &aid, false, None).unwrap_or(false) {
            changed.push(aid);
        }
    }
    if !changed.is_empty() {
        server.dirty = true;
        server.inbox.save();
        for aid in changed {
            tell(server, &aid, false);
        }
    }
}

/// A chat archived or deleted: its asks still waiting, stopped; those it's done with let go of.
pub(crate) fn chat_gone(server: &mut Server, sid: &str, deleted: bool) {
    let mut changed = Vec::new();
    let mut dropped = Vec::new();
    for aid in server.inbox.which(|a| a.session == sid && a.is_chats()) {
        let a = mut_ask(server, &aid);
        if a.status == Status::Waiting || a.status == Status::Answered && a.tell {
            a.tell = false;
            a.status = Status::Stopped;
            a.proposal = None;
            a.sent_to = None;
            a.sent_to_name = None;
            changed.push(aid);
        } else if matches!(a.status, Status::Answered | Status::Withdrawn)
            && (deleted || a.draft.iter().chain(a.drafts.values()).all(|d| str::trim(&d.text).is_empty()))
        {
            dropped.push(server.inbox.asks.remove(&aid).unwrap());
        }
    }
    if !changed.is_empty() || !dropped.is_empty() {
        server.inbox.save();
    }
    for aid in changed {
        tell(server, &aid, false);
    }
    for ask in dropped {
        tell_ask(server, &ask, true);
    }
}

/// A chat's model asked the person questions (its AskUserQuestion call, waiting as permission request rid: inp its
/// input): an ask of the chat's for them. The session is the caller's, out of the map.
pub(crate) fn question(server: &mut Server, session: &crate::state::Session, rid: &str, inp: &QuestionInput) {
    let Some(given) = question_version(inp) else {
        return;
    };
    let version = match server.inbox.version(given, None, None, None) {
        Ok(v) => v,
        Err(issue) => {
            eprintln!("{}: its questions not put in the Inbox: {issue}", session.session_id());
            return;
        }
    };
    let bot = session.meta.bot_name().filter(|n| !n.is_empty()).map(str::to_owned);
    let aid = new_ask_id();
    let ask = KeptAsk {
        id: aid.clone(),
        session: session.session_id().to_owned(),
        chat: bot.clone().or_else(|| session.title()),
        bot,
        for_operator: asked_of(session),
        at: version.at,
        status: Status::Waiting,
        versions: vec![version],
        question: Some(rid.to_owned()),
        question_input: Some(inp.clone()),
        ..Default::default()
    };
    server.inbox.asks.insert(aid, ask.clone());
    server.inbox.save();
    tell_ask(server, &ask, false);
}

/// A chat's questions answered in the chat, or gone unanswered: its ask so too.
pub(crate) fn question_closed(server: &mut Server, sid: &str, rid: &str, answered: bool) {
    let Some(aid) = server
        .inbox
        .asks
        .values()
        .find(|a| a.question.as_deref() == Some(rid) && a.session == sid && a.status == Status::Waiting)
        .map(|a| a.id.clone())
    else {
        return;
    };
    let at = now();
    let answer = answered.then(|| Answer {
        button: -1,
        label: say("asks.answered_in_chat", &[]),
        at,
        ..Default::default()
    });
    mut_ask(server, &aid).close(if answered { Status::Answered } else { Status::Stopped }, answer, at);
    server.inbox.save();
    tell(server, &aid, false);
}

/// Comments taken into the asking chat's turn, as its messages are taken or its turn ends.
pub(crate) fn delivered(server: &mut Server, sid: &str, ids: Option<&[String]>, before: Option<f64>) {
    let taken = |c: &wire::InboxAskCommentsItem| {
        c.pending
            && (ids.is_some_and(|ids| ids.contains(&c.id)) || before.is_some_and(|b| c.at.as_f64().unwrap_or(0.0) < b))
    };
    let changed = server.inbox.which(|ask| ask.session == sid && !ask.tell && ask.comments.iter().any(taken));
    for aid in &changed {
        for c in mut_ask(server, aid).comments.iter_mut().filter(|c| taken(c)) {
            c.pending = false;
        }
    }
    if !changed.is_empty() {
        server.inbox.save();
        for aid in changed {
            tell(server, &aid, false);
        }
    }
}

/// A chat's turn ended (the session out of the map, the caller's): one asked to answer an ask, its answer taken; a
/// chat with an answer to be told, the watch woken. Its model's waits end.
pub(crate) fn turn_over(server: &mut Server, session: &crate::state::Session, said: &crate::agentmsg::Said) -> bool {
    let sid = session.session_id().to_owned();
    *server.inbox.turns.entry(sid.clone()).or_default() += 1;
    server.inbox.changed.notify_waiters();
    let key = session.meta.start_key.as_deref().unwrap_or_default().to_owned();
    let aid = server.inbox.proposing.remove(&key);
    if server.inbox.asks.values().any(|a| a.tell && a.session == sid) {
        server.inbox.woken = true;
    }
    let Some(aid) = aid else { return false };
    // (said: its agent's result message)
    let result = match &said.result {
        crate::given::Scalar::Text(t) => t.clone(),
        crate::given::Scalar::Other(crate::given::Kind::Null) => "null".to_owned(),
        other => other.py_str(),
    };
    let failed = said.is_error.truthy().then(|| if said.result.truthy() { result.clone() } else { "error".into() });
    proposed(server, &aid, Some(&result), failed);
    true
}

/// A session asked to answer an ask ended first: failed; its model's waits on its own asks end.
pub(crate) fn agent_gone(server: &mut Server, session: &crate::state::Session) {
    let sid = session.session_id().to_owned();
    *server.inbox.turns.entry(sid).or_default() += 1;
    server.inbox.changed.notify_waiters();
    if let Some(aid) = server.inbox.proposing.remove(session.meta.start_key.as_deref().unwrap_or_default()) {
        proposed(server, &aid, None, Some(say("tasks.agent_gone", &[])));
    }
}

fn save_draft(server: &mut Server, conn: u64, d: &wire::DraftSave, req: Req) -> Result<Outgoing> {
    let aid = find(server, conn, d.ask.as_deref().unwrap_or_default(), None, true)?;
    let was = server.inbox.get(&aid).unwrap().draft_for(server, conn).flatten();
    let who = crate::access::reader(server, conn);
    match crate::drafts::save(was.as_ref(), d) {
        crate::drafts::SaveOutcome::Invalid => Ok(wire::Error {
            req,
            error: "invalid data type".into(),
            code: Some(wire::ErrorCode::InvalidDataType),
            ..Default::default()
        }
        .into()),
        crate::drafts::SaveOutcome::Stale { draft } => Ok(wire::Error {
            req,
            ask: Some(aid),
            error: "written before the last send".into(),
            code: Some(wire::ErrorCode::StaleDraft),
            draft: Some(draft),
            ..Default::default()
        }
        .into()),
        crate::drafts::SaveOutcome::Saved { draft, keep } => {
            if let Some(kept) = keep {
                let ask = mut_ask(server, &aid);
                match &who {
                    Some(who) => {
                        ask.drafts.insert(who.clone(), kept.clone());
                    }
                    None => ask.draft = Some(kept.clone()),
                }
                server.inbox.save();
                let session = server.sessions.get(&server.inbox.get(&aid).unwrap().session);
                let changed = wire::DraftChanged { ask: Some(aid.clone()), draft: kept, ..Default::default() };
                let _telling = server.inbox.asks.telling();
                for (&other, c) in &server.connections {
                    if other != conn
                        && c.subscribed
                        && crate::access::reader(server, other) == who
                        && server.allowed(other, Level::BaudeWrite, session)
                    {
                        server.send(other, changed.clone());
                    }
                }
            }
            Ok(wire::DraftSaved {
                req,
                ask: Some(aid),
                draft,
                ..Default::default()
            }
            .into())
        }
    }
}

fn picture_op(server: &Server, conn: u64, p: &wire::InboxPictureGet, req: Req) -> Result<()> {
    let aid = find(server, conn, &p.ask, None, false)?;
    picture(server.inbox.get(&aid).unwrap(), &server.inbox.folder, server.connections[&conn].tx.answerer(), p, req)
}

/// A picture of one of ask's versions, read from the Inbox's folder and sent.
fn picture(ask: &KeptAsk, folder: &Path, to: Answerer, p: &wire::InboxPictureGet, req: Req) -> Result<()> {
    let n = p.version.as_i64().filter(|n| (1..=ask.versions.len() as i64).contains(n));
    let Some(n) = n else {
        return Err(format!("no version {}", crate::text::str_of(&json!(p.version))));
    };
    let Some(picture) = ask.versions[n as usize - 1].pictures.iter().find(|x| x.name == p.name) else {
        return Err(format!("no picture {}", p.name));
    };
    // (read off the lock: a video's part, or a picture, from a disk)
    let (path, name, mime) = (folder.join("pictures").join(&picture.sha), picture.name.clone(), picture.mime.clone());
    let count = |n: &Option<baude_wire::Integer>| n.as_ref().and_then(|n| u64::try_from(n.as_i64()?).ok());
    let (offset, limit) = (count(&p.offset).unwrap_or(0), count(&p.limit));
    tokio::task::spawn_blocking(move || {
        let answer = match pictures::part(&path, &name, offset, limit) {
            Ok((data, size)) => wire::InboxPictureReply {
                req,
                mime,
                data: base64::engine::general_purpose::STANDARD.encode(data),
                size: Some((size as i64).into()),
                ..Default::default()
            }
            .into(),
            Err(why) => error_req(req, why),
        };
        let _ = to.send(answer);
    });
    Ok(())
}

/// The same, for one of this machine's own apps. False if it's the host's to answer: an ask or a picture there isn't.
pub(crate) fn picture_read(asks: &Published, dir: &Path, to: &Answerer, p: &wire::InboxPictureGet, req: Req) -> bool {
    asks.load().get(&p.ask).is_some_and(|ask| picture(ask, &dir.join("inbox"), to.clone(), p, req).is_ok())
}

/// A chat's model waiting on its ask (inbox_wait with its session): answered as it isn't waiting, or the time's up,
/// or its turn's over. Done off the lock, on a task of its own.
fn chat_wait(host: &Host, server: &mut Server, conn: u64, w: &wire::InboxWait, req: Req) -> Option<Outgoing> {
    let aid = match chat_ask(server, conn, &w.ask, w.session.as_deref()) {
        Ok(aid) => aid,
        Err(issue) => return Some(error_req(req, issue)),
    };
    let timeout = match w.timeout.clone().flatten() {
        None => WAIT_MAX_S,
        Some(t) => t.as_f64().unwrap_or(0.0),
    }
    .clamp(0.0, WAIT_MAX_S);
    let sid = server.inbox.get(&aid).unwrap().session.clone();
    let began = server.inbox.turns.get(&sid).copied().unwrap_or(0);
    *server.inbox.waiters.entry(aid.clone()).or_default() += 1;
    let changed = server.inbox.changed.clone();
    let host = host.clone();
    tokio::spawn(async move {
        let end = tokio::time::Instant::now() + Duration::from_secs_f64(timeout);
        loop {
            let notified = changed.notified();
            {
                let server = host.lock().unwrap();
                let live = server.connections.contains_key(&conn)
                    && server.inbox.turns.get(&sid).copied().unwrap_or(0) == began;
                let waiting = server.inbox.get(&aid).is_some_and(|a| a.asker_sees().0 == Status::Waiting);
                if !waiting || !live || tokio::time::Instant::now() >= end {
                    break;
                }
            }
            tokio::select! {
                () = notified => {}
                () = tokio::time::sleep(Duration::from_millis(500)) => {}
                () = tokio::time::sleep_until(end) => {}
            }
        }
        let mut server = host.lock().unwrap();
        let live = server.connections.contains_key(&conn) && server.inbox.turns.get(&sid).copied().unwrap_or(0) == began;
        // A live tool wait must not consume a held answer or see its
        // combined text. Normal delivery can still send the permitted part.
        let denied = server.inbox.get(&aid).filter(|a| a.tell)
            .and_then(|a| a.denied_part(&server, server.sessions.get(&sid)?))
            .map(|(_, cap)| cap);
        let mut told = false;
        if live && denied.is_none() && let Some(a) = server.inbox.asks.get_mut(&aid) {
            told = std::mem::take(&mut a.tell);
        }
        let versions = server.inbox.get(&aid).map(|a| a.versions.len() as i64);
        let out: Outgoing = match denied {
            Some(cap) => agent_access::refusal(&server, req, cap).into(),
            None => answered_reply(req, &aid, server.inbox.get(&aid), versions).into(),
        };
        if let Some(n) = server.inbox.waiters.get_mut(&aid) {
            *n -= 1;
            if *n == 0 {
                server.inbox.waiters.remove(&aid);
            }
        }
        if told {
            server.inbox.save();
            tell(&server, &aid, false);
        } else if server.inbox.get(&aid).is_some_and(|a| a.tell) {
            server.inbox.woken = true;
        }
        server.send(conn, out);
    });
    None
}

fn error_req(req: Req, issue: String) -> Outgoing {
    let issue = if issue.is_empty() { "invalid request".to_owned() } else { issue };
    wire::Error { req, error: issue, ..Default::default() }.into()
}

/// Whether a request is one of the Inbox's (draft_save of an ask's box too).
pub(crate) fn takes(request: &Request) -> bool {
    matches!(
        request,
        Request::Inbox(_)
            | Request::InboxPress(_)
            | Request::InboxRoute(_)
            | Request::InboxSay(_)
            | Request::InboxDismiss(_)
            | Request::InboxSendNow(_)
            | Request::InboxRemove(_)
            | Request::InboxPictureGet(_)
            | Request::InboxRevise(_)
            | Request::InboxThreadReply(_)
            | Request::InboxRaise(_)
            | Request::InboxWithdraw(_)
            | Request::InboxWait(_)
    ) || matches!(request, Request::DraftSave(d) if d.ask.is_some())
}

/// One of the Inbox's requests (takes): its reply, or None for one answered later.
pub(crate) fn op(host: &Host, server: &mut Server, conn: u64, request: &Request, req: Req) -> Option<Outgoing> {
    // (a task's script's: on this machine's own socket, never through the mesh)
    let run = match request {
        Request::InboxRaise(r) => r.run.clone(),
        Request::InboxWithdraw(r) => r.run.clone(),
        Request::InboxWait(r) => r.run.clone(),
        Request::InboxRevise(r) => r.run.clone().flatten(),
        _ => None,
    };
    let scripts = matches!(
        request,
        Request::InboxRaise(_) | Request::InboxWithdraw(_) | Request::InboxWait(_) | Request::InboxRevise(_)
    );
    if scripts && run.is_some() && server.connections.get(&conn).is_some_and(|c| c.origin.is_some()) {
        return Some(denied(server, req, Level::HostWrite).into());
    }
    if scripts
        && !matches!(request, Request::InboxRevise(_))
        && run.is_none()
        && tunneled(server, conn)
    {
        return Some(denied(server, req, Level::BaudeWrite).into());
    }
    let done = |server: &Server, got: Action<String>| match got {
        Ok(aid) => wire::InboxDone { req: req.clone(), ask: aid, ..Default::default() }.into(),
        Err(issue) => issue.reply(server, req.clone()),
    };
    Some(match request {
        Request::Inbox(_) => wire::InboxReply { req, asks: listing(server, conn), ..Default::default() }.into(),
        Request::DraftSave(d) => match save_draft(server, conn, d, req.clone()) {
            Ok(out) => out,
            Err(issue) => error_req(req, issue),
        },
        Request::InboxWait(w) => {
            return match w.run.as_deref() {
                Some(run) => run_wait(host, server, conn, w, &Run { run, token: w.token.as_deref() }, req),
                None => chat_wait(host, server, conn, w, req),
            };
        }
        Request::InboxRaise(r) => match raise(server, conn, r) {
            Ok((aid, version)) => {
                wire::InboxRaised { req, ask: aid, version: version.into(), ..Default::default() }.into()
            }
            Err(issue) => error_req(req, issue),
        },
        Request::InboxRevise(r) => match revise(server, conn, r) {
            Ok((aid, version, before)) => wire::InboxRaised {
                req,
                ask: aid,
                version: version.into(),
                answered: before.map(|a| Some(a.shown())),
                ..Default::default()
            }
            .into(),
            Err(issue) => error_req(req, issue),
        },
        Request::InboxThreadReply(t) => {
            let got = thread_reply(server, conn, t).map_err(Into::into);
            done(server, got)
        }
        Request::InboxWithdraw(w) => {
            let got = withdraw(server, conn, w).map_err(Into::into);
            done(server, got)
        }
        Request::InboxPress(p) => {
            let got = press(server, conn, p);
            done(server, got)
        }
        Request::InboxRoute(r) => match route(host, server, conn, r) {
            Ok((aid, deliver)) => wire::InboxDone { req, ask: aid, deliver, ..Default::default() }.into(),
            Err(issue) => issue.reply(server, req),
        },
        Request::InboxSay(s) => {
            let got = say_op(server, conn, s);
            done(server, got)
        }
        Request::InboxDismiss(d) => {
            let got = dismiss(server, conn, d);
            done(server, got)
        }
        Request::InboxSendNow(n) => {
            let got = send_now(server, conn, n);
            done(server, got)
        }
        Request::InboxRemove(r) => {
            let got = remove(server, conn, &r.ask).map_err(Into::into);
            done(server, got)
        }
        Request::InboxPictureGet(p) => match picture_op(server, conn, p, req.clone()) {
            Ok(()) => return None,
            Err(issue) => error_req(req, issue),
        },
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::given::what_it_says as said;

    #[test]
    fn a_models_pick_is_read_out_of_what_it_said() {
        let picked = Picked::of("Sure:\n{\"button\": \"Yes\", \"values\": {\"n\": 1.50}, \"why\": \" ok \"} done");
        assert_eq!((picked.button, picked.values.to_string(), picked.why.as_deref()), (Scalar::Text("Yes".into()), r#"{"n":1.50}"#.into(), Some(" ok ")));
        let picked = Picked::of(r#"{"button": 1, "why": 7}"#);
        assert!(picked.button == Scalar::Int(1) && picked.values.is_null() && picked.why.is_none());
        for nothing in ["", "Yes", "} {", "{button: 1}"] {
            assert_eq!(Picked::of(nothing).button, Scalar::default(), "{nothing}");
        }
    }

    /// An AskUserQuestion's input is read as the Inbox takes it, kept, read back the same, and answered by question.
    #[test]
    fn a_models_questions_are_read_kept_and_answered() {
        let given = json!({"questions": [
            {"question": "Which?", "header": 7, "options": [{"label": "A", "description": "first"}, "B", "", null]},
            {"question": "  "},
            {"question": "More?", "multiSelect": true, "options": [{"label": "x"}, {"label": "y", "description": ""}]},
        ], "answers": {}});
        let inp: QuestionInput = crate::given::read_as(&given).unwrap();
        assert_eq!(inp.questions.len(), 2);
        assert_eq!(inp.questions[0].header.as_deref(), Some("7"));
        assert_eq!(inp.questions[0].options.len(), 2);
        assert_eq!(inp.questions[0].options[1].label, "B");
        assert!(inp.questions[1].multi_select && inp.questions[1].options[1].description.is_none());
        let again: QuestionInput = serde_json::from_value(json!(inp)).unwrap();
        assert_eq!(again, inp);
        let given = question_version(&inp).unwrap();
        let form = given.form.clone().unwrap();
        let version = KeptVersion { form: form.clone(), ..Default::default() };
        let values = forms::answered(&json!({"q0": "B", "q1_1": true, "q1_other": "z"}), &form).unwrap();
        let said = question_answers(&inp, &version, 0, &values).unwrap();
        assert_eq!(said.get("Which?").map(String::as_str), Some("B"));
        assert_eq!(said.get("More?").map(String::as_str), Some("y, z"));
        assert!(question_answers(&inp, &version, 1, &values).is_none());
    }

    /// This machine's host's kept asks load, and saved again say all they said.
    #[test]
    fn kept_asks_load_and_save_all_they_say() {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let path = std::env::var_os("BAUDE_TEST_ASKS").map_or_else(
            || Path::new(&home).join(".local/share/baude/server/inbox/asks.json"),
            PathBuf::from,
        );
        let Ok(text) = fs::read(&path) else {
            return;
        };
        let kept: Value = serde_json::from_slice(&text).unwrap();
        for was in kept["asks"].as_array().into_iter().flatten() {
            let ask: KeptAsk = serde_json::from_value(was.clone())
                .unwrap_or_else(|e| panic!("{}: {e}", was["id"]));
            assert_eq!(said(&json!(ask)), said(was), "{}", was["id"]);
            // (and as the wire sends it, it's an InboxAsk)
            let shown = serde_json::to_value(ask.shown(None)).unwrap();
            serde_json::from_value::<wire::InboxAsk>(shown).unwrap();
        }
    }
}
