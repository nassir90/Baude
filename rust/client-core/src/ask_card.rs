//! An Inbox ask drawn as a card (inboxview.AskCard and AskView): its title, when, its body cut a few lines down with
//! Show more, the person's words under it, its form, a model's answer, its buttons, Dismiss and Forward…; once answered,
//! what was said instead. Built once here for every app; a chat shows its own asks with it (inboxview.AskInChat: an
//! ask_user call's ask in the call's place, an AskUserQuestion's in its form's, BaudeInternal#477), and the Inbox's page
//! can show its list with it too. Reply (in a chat: what's written in its box goes to the ask, BaudeInternal#499) is
//! `Replying`.

use std::collections::BTreeMap;

use baude_wire::types::{
    InboxAsk, InboxAskStatus, InboxButtonStyle, InboxProposalStatus, InboxVersion, TaskFieldType,
};
use serde_json::Value;

use crate::{copy::say, state::AppState};

/// How far down an ask's body is shown before Show more (inboxview.CUT), in px.
pub const CUT: f32 = 160.0;
/// An ask's title, at most this many characters of its body's line (baudelib.inbox.TITLE_MAX).
pub const TITLE_MAX: usize = 200;

/// An ask's title: its own, else its body's first line that says something (baudelib.inbox.title_of).
pub fn title_of(version: &InboxVersion) -> String {
    if let Some(Some(title)) = &version.title
        && !title.is_empty()
    {
        return title.clone();
    }
    for line in version.body.lines() {
        let line = line.trim().trim_start_matches('#').trim();
        if !line.is_empty() && !line.starts_with("![") && !line.starts_with('|') {
            return line.chars().take(TITLE_MAX).collect();
        }
    }
    String::new()
}

/// Its body as a card shows it under its title: its first heading left out where it says the title again
/// (baudelib.inbox.under_title).
pub fn under_title(version: &InboxVersion) -> String {
    let body = &version.body;
    let re = regex::Regex::new(r"^\s*#{1,6}[ \t]+(.+?)[ \t#]*(?:\n|$)\s*").expect("regex");
    match re.captures(body) {
        Some(m) if m[1].trim() == title_of(version).trim() => {
            body[m.get(0).unwrap().end()..].to_owned()
        }
        _ => body.clone(),
    }
}

/// An ask as a chat or the Inbox shows it: the ask as its host says it now, and of its host and asker what it needs.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// Its host's key (network::Network::client's).
    pub host: String,
    /// Its host as it's named (the from line's "on <host>").
    pub host_name: String,
    /// Its host is reached: it can be answered.
    pub alive: bool,
    /// The asking chat's name as its host lists it now (its Bot's, else its title), if it's listed.
    pub asker: Option<String>,
    pub ask: InboxAsk,
}

/// A part of an ask's body: Markdown, or one of its pictures (or silent looping videos) between paragraphs.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Text(String),
    Picture(Media),
}

/// One of an ask's pictures: its name, what it's called, its shape (known before its bytes come), what it is, and the
/// version it's of (its bytes fetched by those: inbox_picture).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Media {
    pub name: String,
    pub alt: String,
    pub width: i64,
    pub height: i64,
    pub mime: String,
    pub version: i64,
}

impl Media {
    pub fn video(&self) -> bool {
        self.mime == "video/mp4"
    }

    pub fn gif(&self) -> bool {
        self.mime == "image/gif"
    }
}

/// px a picture between paragraphs is at most: TALLEST of its window's height, TALLEST_LEAST at least (WidePicture).
pub const TALLEST: f32 = 0.55;
pub const TALLEST_LEAST: f32 = 280.0;
/// A picture button's picture, at most this many times as tall as it's wide (PICTURE_TALL).
pub const PICTURE_TALL: f32 = 1.25;
/// Picture buttons in a grid over the buttons: as many to a row as fit PICTURE_BUTTON px wide at least, PICTURE_ROW
/// at most, PICTURE_GAP apart, each as wide as the row shares out (PictureGrid).
pub const PICTURE_BUTTON: f32 = 240.0;
pub const PICTURE_ROW: usize = 3;
pub const PICTURE_GAP: f32 = 12.0;

/// A picture grid's columns at this width, and each one's width (PictureGrid.cells).
pub fn grid_cells(width: f32, least: f32, most: usize, gap: f32) -> (usize, f32) {
    let n = (((width + gap) / (least + gap)).floor() as usize).clamp(1, most.max(1));
    (n, ((width - gap * (n as f32 - 1.)) / n as f32).floor().max(1.))
}

/// Pictures' bytes kept (PICTURES_KEPT).
pub const PICTURES_KEPT: usize = 64;

/// A cut ask's taste of its pictures (Previews): this tall, this many at most (four where they're all portrait), each as
/// wide as its shape has it, cropped to these widths to height.
pub const PREVIEW_TALL: f32 = 88.0;
pub const PREVIEWS: usize = 3;
pub const PREVIEWS_PORTRAIT: usize = 4;
pub const PREVIEW_SHAPES: (f32, f32) = (0.6, 1.6);

/// The previews shown and each one's width, and how many more there are ("+n" on the last).
pub fn preview_strip(pictures: &[Media]) -> (Vec<(Media, f32)>, usize) {
    let portrait = pictures.len() >= PREVIEWS_PORTRAIT
        && pictures[..PREVIEWS_PORTRAIT].iter().all(|m| m.height > m.width);
    let n = pictures.len().min(if portrait { PREVIEWS_PORTRAIT } else { PREVIEWS });
    let (least, most) = PREVIEW_SHAPES;
    let shown = pictures[..n]
        .iter()
        .map(|m| (m.clone(), (PREVIEW_TALL * (m.width as f32 / m.height.max(1) as f32).clamp(least, most)).round()))
        .collect();
    (shown, pictures.len() - n)
}

/// One of an ask's pictures' bytes from its host (inbox_picture): none if it can't be had.
pub async fn picture(client: &crate::connection::Client, ask: &str, media: &Media) -> Option<Vec<u8>> {
    use base64::Engine;
    let mut replies = client
        .request(serde_json::json!({"op": "inbox_picture", "ask": ask, "version": media.version, "name": media.name}))
        .await
        .ok()?;
    let r = replies.recv().await.ok()?;
    if r["op"] != "inbox_picture_data" {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(r["data"].as_str().unwrap_or_default()).ok()
}

/// A button of an ask: its label, its look and its picture (a picture button), if any.
#[derive(Clone, Debug, PartialEq)]
pub struct Button {
    pub label: String,
    pub look: Look,
    pub picture: Option<String>,
}

/// A button's look: plain, the accent's (primary), or one of the accent palette's colours (schema/tokens accent.*).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    Plain,
    Primary,
    Colour(&'static str),
}

impl Look {
    /// The token of its colour (accent.<colour>), and whether its text is dark on it (yellow's).
    pub fn colour(self) -> Option<(String, bool)> {
        match self {
            Self::Colour(c) => Some((format!("accent.{c}"), c == "yellow")),
            _ => None,
        }
    }
}

/// A field of an ask's form (widgets.field_row's): its name, its title, what it takes.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub name: String,
    pub title: String,
    pub kind: FieldKind,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FieldKind {
    /// A box (a row the whole width, its title in it).
    Text { default: String },
    /// A box at the row's end, marked while it isn't a number (or is empty, when it's required).
    Number { default: String, required: bool },
    /// A check box before its title.
    Bool { default: bool },
    /// A drop-down of its choices.
    Choice {
        choices: Vec<String>,
        default: usize,
    },
}

/// What's been put in a field: a box's text, a check box's state, a drop-down's choice.
#[derive(Clone, Debug, PartialEq)]
pub enum Typed {
    Text(String),
    Bool(bool),
    Choice(usize),
}

impl Field {
    /// What it holds before anything's put in it.
    pub fn default_typed(&self) -> Typed {
        match &self.kind {
            FieldKind::Text { default } | FieldKind::Number { default, .. } => {
                Typed::Text(default.clone())
            }
            FieldKind::Bool { default } => Typed::Bool(*default),
            FieldKind::Choice { default, .. } => Typed::Choice(*default),
        }
    }

    /// What's put in it, as its host takes it (a number when it is one; its raw text while it isn't).
    pub fn value(&self, typed: &Typed) -> Value {
        match (&self.kind, typed) {
            (FieldKind::Number { .. }, Typed::Text(t)) => match number_of(t) {
                Ok(Some(n)) => n,
                Ok(None) => Value::Null,
                Err(()) => Value::String(t.clone()),
            },
            (FieldKind::Choice { choices, .. }, Typed::Choice(i)) => {
                Value::String(choices.get(*i).cloned().unwrap_or_default())
            }
            (_, Typed::Text(t)) => Value::String(t.clone()),
            (_, Typed::Bool(b)) => Value::Bool(*b),
            (_, Typed::Choice(i)) => Value::from(*i),
        }
    }

    /// Is what's put in it fine (a number field's a number, or empty while it isn't required)?
    pub fn valid(&self, typed: &Typed) -> bool {
        match (&self.kind, typed) {
            (FieldKind::Number { required, .. }, Typed::Text(t)) => match number_of(t) {
                Ok(Some(_)) => true,
                Ok(None) => !required,
                Err(()) => false,
            },
            _ => true,
        }
    }

    /// A value given for it (a model's answer) as it's put in it, if it fits (AskView.fill).
    pub fn typed_of(&self, value: &Value) -> Option<Typed> {
        Some(match &self.kind {
            FieldKind::Bool { .. } => Typed::Bool(match value {
                Value::Bool(b) => *b,
                Value::Null => false,
                Value::Number(n) => n.as_f64() != Some(0.0),
                Value::String(s) => !s.is_empty(),
                _ => true,
            }),
            FieldKind::Choice { choices, .. } => Typed::Choice(
                choices
                    .iter()
                    .position(|c| Some(c.as_str()) == value.as_str())?,
            ),
            _ => Typed::Text(match value {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                other => other.to_string(),
            }),
        })
    }
}

/// text as a number, an integer when it's whole: None when it's empty; Err when it isn't a finite number in plain
/// digits (baudelib.tasks.number_of).
pub fn number_of(text: &str) -> Result<Option<Value>, ()> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let re = regex::Regex::new(r"^[+-]?(\d+(\.\d*)?|\.\d+)$").expect("regex");
    if !re.is_match(text) {
        return Err(());
    }
    let n: f64 = text.parse().map_err(|_| ())?;
    if !n.is_finite() {
        return Err(());
    }
    Ok(Some(if n.fract() == 0.0 && n.abs() < 9.0e15 {
        Value::from(n as i64)
    } else {
        Value::from(n)
    }))
}

/// A model's answer to an ask, waiting to be confirmed (AskView.draw_proposal).
#[derive(Clone, Debug, PartialEq)]
pub enum Proposal {
    /// "<model> is answering…", with a spinner.
    Answering(String),
    /// "<model> couldn't answer: <why>".
    Failed(String),
    /// "<model> would press “<button>”" (bold), its words under it; the button it would press marked.
    Ready {
        head: String,
        text: Option<String>,
        button: Option<usize>,
    },
}

/// One of the person's words under the ask (or the asking chat's reply, `by` it, as a thread's message): Queued with
/// Send to model now while its asker's yet to take it.
#[derive(Clone, Debug, PartialEq)]
pub struct Comment {
    pub text: String,
    pub by: Option<String>,
    /// Its id, while it's queued (inbox_send_now's).
    pub pending: Option<String>,
}

/// An answered ask's last word, in the ask's place (AskCard.done_summary).
#[derive(Clone, Debug, PartialEq)]
pub enum Summary {
    /// What was said (written, or the button pressed) as a bubble; Queued with Send now while it's waiting.
    Said {
        text: String,
        pending: Option<String>,
    },
    /// Withdrawn by its asker, or Dismissed (without telling), dim.
    Line(String),
}

fn opt<T: Clone>(v: &Option<Option<T>>) -> Option<T> {
    v.clone().flatten()
}

impl Shown {
    pub fn latest(&self) -> &InboxVersion {
        self.ask.versions.last().expect("an ask has a version")
    }

    /// Who it's from, as its from line and tab name it: a task's, its task's name; a chat's own, the chat's
    /// (inboxview.asker).
    pub fn asker(&self) -> String {
        if opt(&self.ask.run).is_some() {
            return opt(&self.ask.task_name).unwrap_or_default();
        }
        self.asker
            .clone()
            .or_else(|| opt(&self.ask.chat))
            .or_else(|| opt(&self.ask.bot))
            .unwrap_or_default()
    }

    /// Its title (title_of its latest version, else who asked).
    pub fn title(&self) -> String {
        let title = title_of(self.latest());
        if title.is_empty() {
            self.asker()
        } else {
            title
        }
    }

    /// Its from line: "Task “<task>” on <host>", or "<chat> on <host>" (inboxview.from_line).
    pub fn from_line(&self) -> String {
        let who = if opt(&self.ask.run).is_some() {
            say(
                "inbox_reply.task",
                &[("task", opt(&self.ask.task_name).unwrap_or_default().into())],
            )
        } else {
            self.asker()
        };
        say(
            "senders.on",
            &[
                ("who", who.into()),
                ("where", self.host_name.clone().into()),
            ],
        )
    }

    /// When it was asked, by the clock.
    pub fn at(&self) -> String {
        crate::format::clock_when(self.ask.at.as_f64().unwrap_or(0.0))
    }

    /// Its task stopped, or its chat archived or deleted, unanswered: struck through, dim.
    pub fn gone(&self) -> bool {
        self.ask.status == InboxAskStatus::Stopped
    }

    /// Answered, or withdrawn: what was said shown in its place.
    pub fn done(&self) -> bool {
        matches!(
            self.ask.status,
            InboxAskStatus::Answered | InboxAskStatus::Withdrawn
        )
    }

    /// Can it be answered here now: waiting, its host there (AskView.live).
    pub fn live(&self) -> bool {
        self.ask.status == InboxAskStatus::Waiting && self.alive
    }

    /// What's said of it beside its from line: Not answered — the task stopped (the chat was archived or deleted), or
    /// Sent to <Bot>.
    pub fn state_line(&self) -> Option<String> {
        if self.gone() {
            return Some(say(
                if opt(&self.ask.run).is_some() {
                    "inbox.not_answered"
                } else {
                    "inbox.chat_stopped"
                },
                &[],
            ));
        }
        opt(&self.ask.sent_to_name).map(|bot| say("inbox.sent_to", &[("bot", bot.into())]))
    }

    /// Its body's Markdown as a card shows it: its title not said again, its first heading struck through once it's
    /// gone (AskView.draw_body); its pictures (listed ones) left out, said by `pictures`.
    pub fn body(&self) -> String {
        let v = self.latest();
        let mut text = under_title(v);
        if self.gone() && text == v.body {
            let re = regex::RegexBuilder::new(r"^(#{1,6})\s+(.+)$")
                .multi_line(true)
                .build()
                .expect("regex");
            text = re
                .replacen(&text, 1, |m: &regex::Captures| {
                    format!("{} ~~{}~~", &m[1], m[2].trim())
                })
                .into_owned();
        }
        let listed: Vec<&str> = v.pictures.iter().map(|p| p.name.as_str()).collect();
        let image = regex::Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)\)").expect("regex");
        image
            .replace_all(&text, |m: &regex::Captures| {
                if listed.contains(&&m[2]) {
                    String::new()
                } else {
                    m[0].to_owned()
                }
            })
            .into_owned()
    }

    /// Its pictures, as a cut ask previews them: (name, alt, width, height) of each in its body, then its picture
    /// buttons', each once (inboxview.previewed).
    pub fn pictures(&self) -> Vec<(String, String, i64, i64)> {
        let v = self.latest();
        let image = regex::Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)\)").expect("regex");
        let mut named: Vec<(String, String)> = image
            .captures_iter(&v.body)
            .map(|m| (m[1].to_owned(), m[2].to_owned()))
            .collect();
        named.extend(
            v.buttons
                .iter()
                .filter_map(|b| Some((b.label.clone(), opt(&b.picture)?))),
        );
        let mut out: Vec<(String, String, i64, i64)> = Vec::new();
        for (alt, name) in named {
            if let Some(p) = v.pictures.iter().find(|p| p.name == name)
                && !out.iter().any(|o| o.0 == name)
            {
                let alt = if alt.is_empty() { name.clone() } else { alt };
                out.push((
                    name,
                    alt,
                    opt(&p.width).and_then(|n| n.as_i64()).unwrap_or(4),
                    opt(&p.height).and_then(|n| n.as_i64()).unwrap_or(3),
                ));
            }
        }
        out
    }

    /// Its body as its parts are drawn, its pictures where they are (AskMarkdown's): with_pictures false (cut, with a
    /// taste of them under it) the text alone, as `body` says it.
    pub fn body_parts(&self, with_pictures: bool) -> Vec<Part> {
        if !with_pictures {
            return vec![Part::Text(self.body())];
        }
        let v = self.latest();
        let mut text = under_title(v);
        if self.gone() && text == v.body {
            let re = regex::RegexBuilder::new(r"^(#{1,6})\s+(.+)$").multi_line(true).build().expect("regex");
            text = re.replacen(&text, 1, |m: &regex::Captures| format!("{} ~~{}~~", &m[1], m[2].trim())).into_owned();
        }
        let image = regex::Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)\)").expect("regex");
        let mut out = Vec::new();
        let mut at = 0;
        for m in image.captures_iter(&text) {
            let whole = m.get(0).expect("match");
            let Some(media) = self.media(&m[2], &m[1]) else { continue };
            let before = text[at..whole.start()].trim_matches('\n');
            if !before.trim().is_empty() {
                out.push(Part::Text(before.to_owned()));
            }
            out.push(Part::Picture(media));
            at = whole.end();
        }
        let rest = text[at..].trim_matches('\n');
        if !rest.trim().is_empty() || out.is_empty() {
            out.push(Part::Text(rest.to_owned()));
        }
        out
    }

    /// One of its latest version's pictures, by its name, alt: what it's called in the body (else its name).
    pub fn media(&self, name: &str, alt: &str) -> Option<Media> {
        let v = self.latest();
        let p = v.pictures.iter().find(|p| p.name == name)?;
        let video = p.mime == "video/mp4";
        let (width, height) = match (
            opt(&p.width).and_then(|n| n.as_i64()),
            opt(&p.height).and_then(|n| n.as_i64()),
        ) {
            (Some(w), Some(h)) if w > 0 && h > 0 => (w, h),
            // (a video whose host didn't say its size: 16:9 till its bytes do, inboxview.media)
            _ if video => (16, 9),
            _ => (4, 3),
        };
        Some(Media {
            name: name.to_owned(),
            alt: if alt.is_empty() { name.to_owned() } else { alt.to_owned() },
            width,
            height,
            mime: p.mime.clone(),
            version: v.n.as_ref().and_then(|n| n.as_i64()).unwrap_or(self.ask.versions.len() as i64),
        })
    }

    /// A picture button's picture (Button.picture), named by its label.
    pub fn button_media(&self, button: &Button) -> Option<Media> {
        self.media(button.picture.as_deref()?, &button.label)
    }

    /// The pictures a cut ask tastes (previewed), as media.
    pub fn previews(&self) -> Vec<Media> {
        self.pictures().into_iter().filter_map(|(name, alt, _, _)| self.media(&name, &alt)).collect()
    }

    /// Each picture button's picture's number, 1, 2, 3 as they come (numbered): what ties a preview to its button.
    pub fn numbers(&self) -> BTreeMap<String, usize> {
        self.latest()
            .buttons
            .iter()
            .filter_map(|b| opt(&b.picture))
            .enumerate()
            .map(|(i, name)| (name, i + 1))
            .collect()
    }

    /// Every picture it shows, in order, once (what the large view steps through: Lightbox.open).
    pub fn all_media(&self) -> Vec<Media> {
        let mut out = self.previews();
        for m in self.body_parts(true).into_iter().filter_map(|p| match p {
            Part::Picture(m) => Some(m),
            Part::Text(_) => None,
        }) {
            if !out.iter().any(|o| o.name == m.name) {
                out.push(m);
            }
        }
        out
    }

    /// Its latest version's number (inbox_press's version).
    pub fn version(&self) -> Option<i64> {
        self.latest().n.as_ref().and_then(|n| n.as_i64())
    }

    pub fn fields(&self) -> Vec<Field> {
        self.latest()
            .form
            .iter()
            .map(|f| {
                let default = f.default.clone().unwrap_or(Value::Null);
                let text = match &default {
                    Value::Null => String::new(),
                    Value::String(s) => s.clone(),
                    other => other.to_string(),
                };
                let kind = match f.r#type {
                    TaskFieldType::Bool => FieldKind::Bool {
                        default: default.as_bool().unwrap_or(false),
                    },
                    TaskFieldType::Choice => {
                        let mut choices = opt(&f.choices).unwrap_or_default();
                        if choices.is_empty() {
                            choices.push(String::new());
                        }
                        let default = choices
                            .iter()
                            .position(|c| Some(c.as_str()) == default.as_str())
                            .unwrap_or(0);
                        FieldKind::Choice { choices, default }
                    }
                    TaskFieldType::Number => FieldKind::Number {
                        default: text,
                        required: opt(&f.required).unwrap_or(false),
                    },
                    TaskFieldType::Text => FieldKind::Text { default: text },
                };
                Field {
                    name: f.name.clone(),
                    title: opt(&f.label).unwrap_or_else(|| f.name.clone()),
                    kind,
                }
            })
            .collect()
    }

    pub fn buttons(&self) -> Vec<Button> {
        self.latest()
            .buttons
            .iter()
            .map(|b| Button {
                label: b.label.clone(),
                picture: opt(&b.picture),
                look: match b.style {
                    Some(InboxButtonStyle::Primary) => Look::Primary,
                    None | Some(InboxButtonStyle::Secondary) => Look::Plain,
                    Some(InboxButtonStyle::Blue) => Look::Colour("blue"),
                    Some(InboxButtonStyle::Teal) => Look::Colour("teal"),
                    Some(InboxButtonStyle::Green) => Look::Colour("green"),
                    Some(InboxButtonStyle::Yellow) => Look::Colour("yellow"),
                    Some(InboxButtonStyle::Orange) => Look::Colour("orange"),
                    Some(InboxButtonStyle::Red) => Look::Colour("red"),
                    Some(InboxButtonStyle::Pink) => Look::Colour("pink"),
                    Some(InboxButtonStyle::Purple) => Look::Colour("purple"),
                    Some(InboxButtonStyle::Slate) => Look::Colour("slate"),
                },
            })
            .collect()
    }

    /// A model's answer, while it's live.
    pub fn proposal(&self) -> Option<Proposal> {
        let p = opt(&self.ask.proposal)?;
        if !self.live() {
            return None;
        }
        let name = if p.name.is_empty() {
            p.model.clone()
        } else {
            p.name.clone()
        };
        Some(match p.status {
            InboxProposalStatus::Answering => {
                Proposal::Answering(say("inbox.model_answering", &[("model", name.into())]))
            }
            InboxProposalStatus::Failed => Proposal::Failed(say(
                "inbox.model_failed",
                &[
                    ("model", name.into()),
                    ("why", opt(&p.text).unwrap_or_default().into()),
                ],
            )),
            InboxProposalStatus::Ready => {
                let labels: Vec<String> = self
                    .latest()
                    .buttons
                    .iter()
                    .map(|b| b.label.clone())
                    .collect();
                let button = opt(&p.button)
                    .and_then(|b| b.as_i64())
                    .and_then(|b| usize::try_from(b).ok())
                    .filter(|b| *b < labels.len());
                Proposal::Ready {
                    head: say(
                        "inbox.model_would_press",
                        &[
                            ("model", name.into()),
                            (
                                "button",
                                button.map(|b| labels[b].clone()).unwrap_or_default().into(),
                            ),
                        ],
                    ),
                    text: opt(&p.text).filter(|t| !t.is_empty()),
                    button,
                }
            }
        })
    }

    /// A ready model's answer's values, to fill the form with once, and what they're keyed by (filled again only when
    /// that changes: what's typed after it kept).
    pub fn proposal_values(&self) -> Option<(String, BTreeMap<String, Value>)> {
        let p = opt(&self.ask.proposal)?;
        if p.status != InboxProposalStatus::Ready || !self.live() {
            return None;
        }
        let values = opt(&p.values).unwrap_or_default();
        Some((
            format!("{}|{:?}|{:?}", p.model, opt(&p.button), values),
            values,
        ))
    }

    /// The person's words to this version (the rest are in its thread).
    pub fn comments(&self) -> Vec<Comment> {
        let since = self.latest().at.as_f64().unwrap_or(0.0);
        self.ask
            .comments
            .iter()
            .flatten()
            .filter(|c| c.at.as_f64().unwrap_or(0.0) >= since)
            .map(|c| self.comment(c))
            .collect()
    }

    fn comment(&self, c: &baude_wire::types::InboxAskCommentsItem) -> Comment {
        let v = serde_json::to_value(c).unwrap_or_default();
        let by = v["by"]
            .as_str()
            .filter(|b| !b.is_empty())
            .map(str::to_owned);
        Comment {
            text: v["text"].as_str().unwrap_or_default().to_owned(),
            pending: (v["pending"].as_bool() == Some(true) && by.is_none())
                .then(|| v["id"].as_str().unwrap_or_default().to_owned()),
            by,
        }
    }

    /// Once answered (or withdrawn): what was said (AskCard.said).
    pub fn summary(&self) -> Option<Summary> {
        if !self.done() {
            return None;
        }
        let comments: Vec<Value> = self
            .ask
            .comments
            .iter()
            .flatten()
            .filter_map(|c| serde_json::to_value(c).ok())
            .collect();
        let queued = comments
            .iter()
            .rev()
            .find(|c| c["pending"].as_bool() == Some(true));
        let answer = opt(&self.ask.answer);
        let said = queued
            .and_then(|c| {
                c["text"]
                    .as_str()
                    .filter(|t| !t.is_empty())
                    .map(str::to_owned)
            })
            .or_else(|| {
                answer
                    .as_ref()
                    .and_then(|a| opt(&a.text))
                    .filter(|t| !t.is_empty())
            })
            .or_else(|| {
                answer
                    .as_ref()
                    .filter(|a| a.button.as_i64().is_some_and(|b| b >= 0))
                    .map(|a| a.label.clone())
                    .filter(|l| !l.is_empty())
            });
        match said {
            Some(text) if self.ask.status != InboxAskStatus::Withdrawn => Some(Summary::Said {
                text,
                pending: queued.and_then(|c| c["id"].as_str().map(str::to_owned)),
            }),
            _ => Some(Summary::Line(say(
                if self.ask.status == InboxAskStatus::Withdrawn {
                    "inbox.withdrawn"
                } else if answer.as_ref().and_then(|a| opt(&a.quiet)) == Some(true) {
                    "inbox.dismissed_quietly"
                } else {
                    "inbox.dismissed"
                },
                &[],
            ))),
        }
    }
}

/// An ask of a host's Inbox as it's shown (with its host's name and whether it's reached, its asker as listed).
pub fn shown(app: &AppState, host: &str, ask: &InboxAsk) -> Option<Shown> {
    let remote = app.hosts.remotes.values().find(|r| r.key == host)?;
    let asker = remote
        .chats
        .iter()
        .find(|s| s.id == ask.session)
        .and_then(chat_name);
    Some(Shown {
        host: host.to_owned(),
        host_name: remote.label().unwrap_or_default().to_owned(),
        alive: remote.alive(),
        asker,
        ask: ask.clone(),
    })
}

/// A chat as it's named: its Bot's name, else its title (sessionlist.chat_name).
pub fn chat_name(s: &baude_wire::types::Session) -> Option<String> {
    opt(&s.bot)
        .map(|b| b.name)
        .filter(|n| !n.is_empty())
        .or_else(|| opt(&s.title).filter(|t| !t.is_empty()))
}

/// The ask an ask_user or revise_ask call made, by its id, while it waits on the person, or stopped
/// (AskInChat.find): answered, it isn't (the call's own card, and Answered in the Inbox).
pub fn made(app: &AppState, host: &str, id: &str) -> Option<Shown> {
    let remote = app.hosts.remotes.values().find(|r| r.key == host)?;
    let ask = remote.inbox.iter().find(|a| {
        a.id == id && matches!(a.status, InboxAskStatus::Waiting | InboxAskStatus::Stopped)
    })?;
    shown(app, host, ask)
}

/// The ask a chat's host made of its model's AskUserQuestion call (the request id it waits on), while it waits
/// (BaudeInternal#477).
pub fn question(app: &AppState, host: &str, session: &str, request: &str) -> Option<Shown> {
    let remote = app.hosts.remotes.values().find(|r| r.key == host)?;
    let ask = remote.inbox.iter().find(|a| {
        opt(&a.question).as_deref() == Some(request)
            && a.session == session
            && a.status == InboxAskStatus::Waiting
    })?;
    shown(app, host, ask)
}

/// A Bot an ask can be forwarded to (forward_popover's): where it is, its name, its host's name, what a search
/// matches.
#[derive(Clone, Debug, PartialEq)]
pub struct Bot {
    pub host: String,
    pub id: String,
    pub name: String,
    pub host_name: String,
    /// Its host's id (inbox_route's bot_host, for another host's Bot).
    pub host_id: String,
}

impl Bot {
    /// Does a search match it (its name and its host's)?
    pub fn matches(&self, search: &str) -> bool {
        let words = format!("{} {}", self.name, self.host_name).to_lowercase();
        search
            .split_whitespace()
            .all(|w| words.contains(&w.to_lowercase()))
    }
}

/// Every Bot in the mesh, not archived, by name.
pub fn bots(app: &AppState) -> Vec<Bot> {
    let mut out: Vec<Bot> = app
        .hosts
        .remotes
        .values()
        .flat_map(|r| {
            r.chats
                .iter()
                .filter(|s| opt(&s.bot).is_some() && s.archived != Some(true))
                .map(move |s| Bot {
                    host: r.key.clone(),
                    id: s.id.clone(),
                    name: chat_name(s).unwrap_or_else(|| say("sidebar.bot", &[])),
                    host_name: r.label().unwrap_or_default().to_owned(),
                    host_id: r
                        .info
                        .as_ref()
                        .map(|i| i.id.clone())
                        .unwrap_or_else(|| r.key.clone()),
                })
        })
        .collect();
    out.sort_by_key(|b| b.name.to_lowercase());
    out
}

/// What's written in a chat's box answering one of its asks (AskCard's Reply; inboxview.ReplyBar): the ask, and its
/// subject, shown over the box with ×.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Replying {
    pub host: String,
    pub ask: String,
    pub subject: String,
}

impl Replying {
    pub fn to(shown: &Shown) -> Self {
        Self {
            host: shown.host.clone(),
            ask: shown.ask.id.clone(),
            subject: shown.title(),
        }
    }

    /// Still one to reply to (it's waiting in its host's Inbox): else let go of (answered elsewhere meanwhile).
    pub fn still(&self, app: &AppState) -> bool {
        made(app, &self.host, &self.ask).is_some_and(|s| s.ask.status == InboxAskStatus::Waiting)
            || app.hosts.remotes.values().any(|r| {
                r.key == self.host
                    && r.inbox
                        .iter()
                        .any(|a| a.id == self.ask && a.status == InboxAskStatus::Waiting)
            })
    }

    /// Is what's written to go to the ask: something written, not one of Baude's own /commands (still the chat's).
    pub fn takes(typed: &str, attachments: usize) -> bool {
        (!typed.trim().is_empty() || attachments > 0) && !typed.trim_start().starts_with('/')
    }
}

/// What's done to an ask from its card, on its host (`run`).
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// A button pressed, with the form's values (Forms::values).
    Press { button: usize, values: BTreeMap<String, Value>, version: Option<i64> },
    /// Dismiss (Dismiss Without Telling: quiet).
    Dismiss { quiet: bool },
    /// A model's answer dismissed.
    Unroute,
    /// A queued comment sent to its model now.
    SendNow { comment: String },
    /// Forwarded to a Bot, with a message.
    Forward { bot: Bot, note: String },
}

/// An act done on the ask (of `host`, by id): Err, its host's words to say (a toast).
pub async fn run(network: &crate::network::Network, host: &str, ask: &str, act: Act) -> Result<(), String> {
    let client = network.client(host).ok_or_else(|| crate::connection::Error::Closed.to_string())?;
    let said = |r: Result<(), crate::connection::Error>| r.map_err(|e| e.to_string());
    match act {
        Act::Press { button, values, version } => said(act::press(&client, ask, button, values, version).await),
        Act::Dismiss { quiet } => said(act::dismiss(&client, ask, quiet).await),
        Act::Unroute => said(act::unroute(&client, ask).await),
        Act::SendNow { comment } => said(act::send_now(&client, ask, &comment).await),
        Act::Forward { bot, note } => {
            let bot_client = network.client(&bot.host);
            act::forward(&client, host, ask, &bot, bot_client.as_ref(), &note).await
        }
    }
}

/// What's been put in asks' forms, by ask, kept as their cards are drawn again (AskView.values/fill): and which model's
/// answer each was last filled from, and which are opened (Show more).
#[derive(Clone, Debug, Default)]
pub struct Forms {
    typed: std::collections::HashMap<String, BTreeMap<String, Typed>>,
    filled: std::collections::HashMap<String, String>,
    opened: std::collections::HashSet<String>,
}

impl Forms {
    /// A field's content: what's been put in it, else its default.
    pub fn typed(&self, ask: &str, field: &Field) -> Typed {
        self.typed.get(ask).and_then(|f| f.get(&field.name)).cloned().unwrap_or_else(|| field.default_typed())
    }

    pub fn put(&mut self, ask: &str, field: &str, typed: Typed) {
        self.typed.entry(ask.to_owned()).or_default().insert(field.to_owned(), typed);
    }

    /// A ready model's answer's values put in the form, once (what's typed after it kept). Whether they were.
    pub fn fill(&mut self, shown: &Shown) -> bool {
        let Some((key, values)) = shown.proposal_values() else { return false };
        if self.filled.get(&shown.ask.id) == Some(&key) {
            return false;
        }
        self.filled.insert(shown.ask.id.clone(), key);
        for f in shown.fields() {
            if let Some(typed) = values.get(&f.name).and_then(|v| f.typed_of(v)) {
                self.put(&shown.ask.id, &f.name, typed);
            }
        }
        true
    }

    /// The form's values, as a press sends them.
    pub fn values(&self, shown: &Shown) -> BTreeMap<String, Value> {
        shown.fields().iter().map(|f| (f.name.clone(), f.value(&self.typed(&shown.ask.id, f)))).collect()
    }

    pub fn opened(&self, ask: &str) -> bool {
        self.opened.contains(ask)
    }

    pub fn set_opened(&mut self, ask: &str, on: bool) {
        if on {
            self.opened.insert(ask.to_owned());
        } else {
            self.opened.remove(ask);
        }
    }
}

/// The ops an ask is answered with; each said back as inbox_done (or an error, its words to show).
pub mod act {
    use std::collections::BTreeMap;

    use baude_wire::types::{
        InboxDismiss, InboxDone, InboxPress, InboxRoute, InboxSay, InboxSendNow,
    };
    use serde_json::{Value, json};

    use super::Bot;
    use crate::connection::{Client, Error};

    async fn done<Q: baude_wire::Message>(client: &Client, request: Q) -> Result<InboxDone, Error> {
        client.call::<Q, InboxDone>(&request).await
    }

    /// A button pressed, with the form's values.
    pub async fn press(
        client: &Client,
        ask: &str,
        button: usize,
        values: BTreeMap<String, Value>,
        version: Option<i64>,
    ) -> Result<(), Error> {
        let mut msg = json!({"op": "inbox_press", "ask": ask, "button": button, "values": values});
        if let Some(v) = version {
            msg["version"] = v.into();
        }
        done(client, serde_json::from_value::<InboxPress>(msg)?)
            .await
            .map(drop)
    }

    /// Closed unanswered: its asker told (or not, quietly).
    pub async fn dismiss(client: &Client, ask: &str, quiet: bool) -> Result<(), Error> {
        let mut msg = json!({"op": "inbox_dismiss", "ask": ask});
        if quiet {
            msg["quiet"] = true.into();
        }
        done(client, serde_json::from_value::<InboxDismiss>(msg)?)
            .await
            .map(drop)
    }

    /// A model's answer dismissed (inbox_route with no Bot).
    pub async fn unroute(client: &Client, ask: &str) -> Result<(), Error> {
        done(
            client,
            serde_json::from_value::<InboxRoute>(json!({"op": "inbox_route", "ask": ask}))?,
        )
        .await
        .map(drop)
    }

    /// Answered in words (a chat's box, replying to it), its images and PDFs with it.
    pub async fn say(
        client: &Client,
        ask: &str,
        text: &str,
        attachments: Vec<Value>,
    ) -> Result<(), Error> {
        let mut msg = json!({"op": "inbox_say", "ask": ask, "text": text});
        if !attachments.is_empty() {
            msg["attachments"] = attachments.into();
        }
        done(client, serde_json::from_value::<InboxSay>(msg)?)
            .await
            .map(drop)
    }

    /// A queued comment sent to its model now.
    pub async fn send_now(client: &Client, ask: &str, comment: &str) -> Result<(), Error> {
        done(
            client,
            serde_json::from_value::<InboxSendNow>(
                json!({"op": "inbox_send_now", "ask": ask, "comment": comment}),
            )?,
        )
        .await
        .map(drop)
    }

    /// Forwarded to a Bot (forward_popover's forward): its ask's host told; a Bot on another host is then told by this
    /// head (what its host said to deliver, as its chat's input). Err: what to say (a toast).
    pub async fn forward(
        ask_client: &Client,
        ask_host: &str,
        ask: &str,
        bot: &Bot,
        bot_client: Option<&Client>,
        note: &str,
    ) -> Result<(), String> {
        let mut msg = json!({"op": "inbox_route", "ask": ask, "bot": bot.id});
        if !note.trim().is_empty() {
            msg["note"] = note.trim().into();
        }
        if bot.host != ask_host {
            msg["bot_host"] = bot.host_id.clone().into();
            msg["bot_name"] = bot.name.clone().into();
        }
        let request = serde_json::from_value::<InboxRoute>(msg).map_err(|e| e.to_string())?;
        let reply = ask_client
            .call::<InboxRoute, InboxDone>(&request)
            .await
            .map_err(|e| e.to_string())?;
        let Some(deliver) = reply.deliver.filter(|d| !d.is_empty()) else {
            return Ok(());
        };
        let failed = |why: String| {
            crate::copy::say(
                "inbox.forward_failed",
                &[
                    ("bot", bot.name.clone().into()),
                    ("host", bot.host_name.clone().into()),
                    ("why", why.into()),
                ],
            )
        };
        let Some(client) = bot_client else {
            return Err(failed(Error::Closed.to_string()));
        };
        let input = json!({"op": "input", "session": bot.id, "msg": {
            "type": "user", "uuid": uuid::Uuid::new_v4().to_string(),
            "message": {"role": "user", "content": deliver}}});
        match client.request(input).await {
            Ok(mut replies) => match replies.recv().await {
                Ok(r) if r["op"] == "error" => {
                    Err(failed(r["error"].as_str().unwrap_or_default().to_owned()))
                }
                Ok(_) => Ok(()),
                Err(e) => Err(failed(e.to_string())),
            },
            Err(e) => Err(failed(e.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn ask(v: Value) -> Shown {
        let mut base = json!({"id": "a1", "session": "s1", "at": 1765000000.0, "status": "waiting",
            "versions": [{"n": 1, "at": 1765000000.0, "title": null, "body": "# Pick one\nWhich?", "pictures": [],
                          "buttons": [{"label": "Yes", "style": "primary"}, {"label": "No", "style": "red"}],
                          "form": [{"name": "n", "type": "number", "required": true}]}]});
        if let (Some(b), Some(v)) = (base.as_object_mut(), v.as_object()) {
            for (k, x) in v {
                b.insert(k.clone(), x.clone());
            }
        }
        Shown {
            host: "h".into(),
            host_name: "fixture-host".into(),
            alive: true,
            asker: Some("Planner".into()),
            ask: serde_json::from_value(base).unwrap(),
        }
    }

    #[test]
    fn its_pictures_sit_between_its_paragraphs_and_cut_it_tastes_them() {
        let s = ask(json!({"versions": [{"n": 2, "at": 1.0, "title": null, "form": [],
            "body": "# Pick one\nThe old one:\n\n![before](a.png)\n\nand ![clip](b.mp4) or ![x](c.png)",
            "pictures": [{"name": "a.png", "mime": "image/png", "size": 9, "width": 800, "height": 600},
                         {"name": "b.mp4", "mime": "video/mp4", "size": 9},
                         {"name": "d.png", "mime": "image/png", "size": 9, "width": 10, "height": 20}],
            "buttons": [{"label": "Dee", "style": "primary", "picture": "d.png"}]}]}));
        let parts = s.body_parts(true);
        assert_eq!(parts.len(), 5);
        assert_eq!(parts[0], Part::Text("The old one:".into()));
        assert!(matches!(&parts[1], Part::Picture(m) if m.name == "a.png" && m.alt == "before" && m.version == 2));
        assert!(matches!(&parts[3], Part::Picture(m) if m.video() && (m.width, m.height) == (16, 9)));
        // (an unlisted picture stays as the Markdown said it)
        assert_eq!(parts[4], Part::Text(" or ![x](c.png)".into()));
        assert_eq!(s.body_parts(false), vec![Part::Text(s.body())]);
        assert_eq!(s.previews().iter().map(|m| m.name.as_str()).collect::<Vec<_>>(), ["a.png", "b.mp4", "d.png"]);
        assert_eq!(s.numbers().get("d.png"), Some(&1));
    }

    #[test]
    fn a_card_says_its_title_once_and_its_buttons_looks() {
        let s = ask(json!({}));
        assert_eq!(s.title(), "Pick one");
        assert_eq!(s.body(), "Which?");
        assert_eq!(s.from_line(), "Planner on fixture-host");
        let b = s.buttons();
        assert_eq!(b[0].look, Look::Primary);
        assert_eq!(b[1].look, Look::Colour("red"));
        assert!(s.live() && s.state_line().is_none() && s.summary().is_none());
    }

    #[test]
    fn a_number_field_takes_numbers_only() {
        let f = &ask(json!({})).fields()[0];
        assert!(!f.valid(&Typed::Text(String::new())));
        assert!(!f.valid(&Typed::Text("1e9".into())));
        assert_eq!(f.value(&Typed::Text(" 3 ".into())), json!(3));
        assert_eq!(f.value(&Typed::Text("2.5".into())), json!(2.5));
        assert_eq!(f.value(&Typed::Text("x".into())), json!("x"));
    }

    #[test]
    fn gone_asks_are_struck_and_answered_ones_say_what_was_said() {
        let gone = ask(json!({"status": "stopped",
            "versions": [{"at": 1.0, "body": "# Old\nbody", "pictures": [], "buttons": [], "form": [], "title": "Other"}]}));
        assert!(gone.body().starts_with("# ~~Old~~"));
        assert_eq!(gone.state_line().unwrap(), say("inbox.chat_stopped", &[]));
        let pressed = ask(
            json!({"status": "answered", "answer": {"at": 2.0, "button": 1, "label": "No", "values": {}}}),
        );
        assert_eq!(
            pressed.summary(),
            Some(Summary::Said {
                text: "No".into(),
                pending: None
            })
        );
        let hushed = ask(json!({"status": "answered",
            "answer": {"at": 2.0, "button": -2, "label": "", "values": {}, "dismissed": true, "quiet": true}}));
        assert_eq!(
            hushed.summary(),
            Some(Summary::Line(say("inbox.dismissed_quietly", &[])))
        );
    }

    #[test]
    fn replies_go_to_the_ask_but_commands_dont() {
        assert!(Replying::takes("yes", 0));
        assert!(Replying::takes("", 1));
        assert!(!Replying::takes("/clear", 0));
        assert!(!Replying::takes("  ", 0));
    }

    #[test]
    fn a_picture_grid_shares_its_width() {
        // (as many 240 px buttons as fit, three at most, 12 apart)
        assert_eq!(grid_cells(600., PICTURE_BUTTON, PICTURE_ROW, PICTURE_GAP), (2, 294.));
        assert_eq!(grid_cells(200., PICTURE_BUTTON, PICTURE_ROW, PICTURE_GAP), (1, 200.));
        assert_eq!(grid_cells(2000., PICTURE_BUTTON, PICTURE_ROW, PICTURE_GAP), (3, 658.));
    }

}
