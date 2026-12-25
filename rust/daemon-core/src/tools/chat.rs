//! A chat's own tools: every chat's agent has them, for what's the chat's alone: Auto-fix for
//! its pull request, the Inbox's asks it raises itself (ask_user, revise_ask, reply_ask, withdraw_ask, read_ask), and
//! the Shared docs. Each call is a request of the chat's host process, which does the work; an ask's pictures given as
//! files are copied by it from where they are, whatever their size. Each is called as mcp__chat__<tool>.

use std::path::PathBuf;

use baude_wire::{Integer, types as wire};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{
    Error, args,
    client::Where,
    mesh::{Mesh, Told, serve_tools, tag},
};
use crate::{state::{expand, number}, wording::say_with};

const NAME: &str = "chat";
pub(crate) const WAIT_MAX_S: i64 = 600;
const TOOLS: &str = super::lists::CHAT;
const SHARED: &str = "shared";

type R<T> = Result<T, Error>;

struct Chat {
    me: Option<String>,
    mesh: Mesh,
}

/// A chat tool's arguments.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Args {
    #[serde(deserialize_with = "args::given")]
    on: Option<bool>,
    #[serde(deserialize_with = "args::text")]
    action: Option<String>,
    #[serde(deserialize_with = "args::truthy_as")]
    path: Option<String>,
    #[serde(deserialize_with = "args::truthy_as")]
    text: Option<String>,
    #[serde(deserialize_with = "args::given")]
    ask: Option<String>,
    /// How long to wait: an integer as int() takes one (0 for anything else).
    #[serde(deserialize_with = "wait_s")]
    wait_s: i64,
    #[serde(deserialize_with = "args::given")]
    title: Option<String>,
    #[serde(deserialize_with = "args::given")]
    body: Option<String>,
    #[serde(deserialize_with = "args::given")]
    buttons: Option<Vec<Button>>,
    #[serde(deserialize_with = "args::given")]
    form: Option<Vec<wire::TaskField>>,
    #[serde(deserialize_with = "pictures")]
    pictures: Option<Vec<PictureArg>>,
}

fn wait_s<'de, D: serde::Deserializer<'de>>(d: D) -> Result<i64, D::Error> {
    Ok(args::loose_int(&Value::deserialize(d)?)
        .unwrap_or(0)
        .clamp(0, WAIT_MAX_S))
}

/// A button as an ask's tools take it: its label, or the button.
#[derive(Deserialize)]
#[serde(untagged)]
enum Button {
    Label(String),
    Button(wire::InboxButton),
}

impl From<Button> for wire::InboxButton {
    fn from(b: Button) -> Self {
        match b {
            Button::Label(label) => wire::InboxButton {
                label,
                ..Default::default()
            },
            Button::Button(b) => b,
        }
    }
}

/// A picture as an ask's tools take it: its path, or {name, path} or {name, data}.
#[derive(Deserialize)]
#[serde(untagged)]
enum PictureArg {
    Path(String),
    Given(PictureGiven),
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct PictureGiven {
    #[serde(deserialize_with = "args::text")]
    name: Option<String>,
    #[serde(deserialize_with = "args::text")]
    path: Option<String>,
    #[serde(deserialize_with = "args::text")]
    data: Option<String>,
}

/// pictures as given (any JSON: one that isn't a list of pictures is said so).
fn pictures<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Vec<PictureArg>>, D::Error> {
    use serde::de::Error as _;
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Array(items) => items
            .into_iter()
            .map(|p| {
                PictureArg::deserialize(p)
                    .map_err(|_| D::Error::custom("a picture is {name, path} or {name, data}"))
            })
            .collect::<Result<_, _>>()
            .map(Some),
        _ => Err(D::Error::custom(
            "pictures is a list: each {name, path} or {name, data}",
        )),
    }
}

/// How long an ask's raising is waited for, in seconds: a file its host copies takes as long as it takes.
fn patience(pictures: Option<&[wire::InboxPictureData]>) -> f64 {
    if pictures.into_iter().flatten().any(|p| p.path.is_some()) { 3600.0 } else { 60.0 }
}

/// An ask's fields as raise and revise send them.
#[derive(Default)]
struct AskFields {
    title: Option<String>,
    body: Option<String>,
    buttons: Option<Vec<wire::InboxButton>>,
    form: Option<Vec<wire::TaskField>>,
    pictures: Option<Vec<wire::InboxPictureData>>,
}

/// An ask as the ask tools give it: where it stands.
#[derive(Serialize)]
struct AskSaid {
    ask: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    version: Option<Option<Integer>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    status: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<Option<wire::InboxAnswer>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answered: Option<wire::InboxAnswer>,
}

impl AskSaid {
    fn of(ask: String) -> Self {
        AskSaid {
            ask,
            version: None,
            status: None,
            answer: None,
            answered: None,
        }
    }
}

#[derive(Serialize)]
struct AutofixSaid {
    autofix: Option<wire::AutofixPull>,
}

#[derive(Serialize)]
struct PagesSaid {
    pages: Vec<String>,
    /// That they're a copy, if they are.
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

#[derive(Serialize)]
struct Proposed {
    path: Option<String>,
    proposed: bool,
}

#[derive(Serialize)]
struct PageSaid {
    path: Option<String>,
    text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

/// Has a Shared notebook anything in it: a page besides Home, or Home with words in it.
fn has_pages(entries: &[wire::BotDocsReplyEntriesItem], home: &str) -> bool {
    entries
        .iter()
        .any(|e| !e.directory && e.path.ends_with(".md") && e.path != "Home.md")
        || !home.trim().is_empty()
}

impl Chat {
    fn mine(&self) -> R<&str> {
        self.me
            .as_deref()
            .filter(|m| !m.is_empty())
            .ok_or_else(|| Error::value("these tools are a chat's (its id wasn't given)"))
    }

    fn autofix(&self, a: &Args) -> R<AutofixSaid> {
        let got: wire::AutofixReply = self.mesh.request_as(
            &self.mesh.local,
            wire::Autofix {
                session: self.mine()?.to_owned(),
                on: a.on,
                ..Default::default()
            },
            90.0,
        )?;
        Ok(AutofixSaid {
            autofix: got.autofix.flatten(),
        })
    }

    /// The Shared notebook's request of action on its page path (text: what's written).
    fn shared(
        action: wire::BotDocsAction,
        path: Option<String>,
        text: Option<String>,
    ) -> wire::BotDocs {
        wire::BotDocs {
            session: SHARED.into(),
            action,
            path,
            text,
            copy: (action != wire::BotDocsAction::Write).then_some(true),
            ..Default::default()
        }
    }

    /// Where the Shared notebook's kept: this host if its own has pages, else the first other that has, else (the host
    /// that keeps it out of reach) the first with a copy of it.
    fn keeper(&self) -> R<Where> {
        let mut copy = None;
        for (_, _, place) in self.mesh.places(None)? {
            let listed = self.mesh.request_as::<_, wire::BotDocsReply>(
                &place,
                Self::shared(wire::BotDocsAction::List, None, None),
                30.0,
            );
            let home = listed.and_then(|l| {
                self.mesh
                    .request_as::<_, wire::BotDocsReply>(
                        &place,
                        Self::shared(wire::BotDocsAction::Read, Some("Home.md".into()), None),
                        30.0,
                    )
                    .map(|h| (l, h))
            });
            let Ok((listed, home)) = home else { continue };
            let listed_copy = listed.copy_of;
            if has_pages(
                &listed.entries.unwrap_or_default(),
                &home.text.unwrap_or_default(),
            ) {
                if listed_copy.is_none() {
                    return Ok(place);
                }
                copy.get_or_insert(place);
            }
        }
        Ok(copy.unwrap_or_else(|| self.mesh.local.clone()))
    }

    fn shared_docs(&self, a: &Args) -> R<Told> {
        let action = match a.action.as_deref() {
            Some("list") => wire::BotDocsAction::List,
            Some("read") => wire::BotDocsAction::Read,
            Some("write") => wire::BotDocsAction::Write,
            _ => return Err(Error::value("action is list, read or write")),
        };
        let mut msg = Self::shared(action, None, None);
        if action != wire::BotDocsAction::List {
            msg.path = Some(
                a.path
                    .clone()
                    .ok_or_else(|| Error::value("which page? (path)"))?,
            );
        }
        if action == wire::BotDocsAction::Write {
            msg.text = Some(a.text.clone().unwrap_or_default());
        }
        let got: wire::BotDocsReply = self.mesh.request_as(&self.keeper()?, msg, 30.0)?;
        let note = got.copy_of.as_deref().map(|host| crate::wording::say_with("host_errors.shared_copy", &[("host", host.into())]));
        Ok(match action {
            wire::BotDocsAction::List => Told::json(&PagesSaid {
                note,
                pages: got
                    .entries
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|e| !e.directory && e.path.ends_with(".md"))
                    .map(|e| e.path)
                    .collect(),
            }),
            wire::BotDocsAction::Write => Told::json(&Proposed {
                path: got.path,
                proposed: true,
            }),
            _ => Told::json(&PageSaid {
                path: got.path,
                text: got.text,
                note,
            }),
        })
    }

    fn wait(&self, ask: String, wait_s: i64) -> R<AskSaid> {
        let got: wire::InboxAnswered = self.mesh.request_as(
            &self.mesh.local,
            wire::InboxWait {
                session: self.me.clone(),
                ask,
                timeout: Some(Some(number(wait_s as f64))),
                ..Default::default()
            },
            wait_s as f64 + 30.0,
        )?;
        Ok(AskSaid {
            version: Some(got.version.flatten()),
            status: Some(tag(&got.status)),
            answer: Some(got.answer.flatten()),
            ..AskSaid::of(got.ask)
        })
    }

    /// This chat's folder on its host, as its host lists it now.
    fn folder(&self) -> Option<String> {
        let me = self.me.as_deref()?;
        self.mesh
            .sessions(&self.mesh.local)
            .ok()?
            .into_iter()
            .find(|s| s.id == me)
            .and_then(|s| s.cwd.flatten())
    }

    fn ask_fields(&self, a: Args) -> R<AskFields> {
        let mut base: Option<String> = None;
        let pictures = a
            .pictures
            .map(|list| {
                list.into_iter()
                    .map(|p| {
                        picture(p, &mut || {
                            base.get_or_insert_with(|| {
                                self.folder().unwrap_or_else(|| {
                                    std::env::current_dir()
                                        .unwrap_or_default()
                                        .to_string_lossy()
                                        .into_owned()
                                })
                            })
                            .clone()
                        })
                    })
                    .collect::<R<Vec<_>>>()
            })
            .transpose()?;
        Ok(AskFields {
            title: a.title,
            body: a.body,
            buttons: a.buttons.map(|b| b.into_iter().map(Into::into).collect()),
            form: a.form,
            pictures,
        })
    }

    fn ask_user(&self, a: Args) -> R<AskSaid> {
        let me = self.mine()?.to_owned();
        let wait_s = a.wait_s;
        let f = self.ask_fields(a)?;
        let patience = patience(f.pictures.as_deref());
        let got: wire::InboxRaised = self.mesh.request_as(
            &self.mesh.local,
            wire::InboxRaise {
                session: Some(me),
                title: f.title.map(Some),
                body: f.body.ok_or_else(|| Error::key("body"))?,
                buttons: f.buttons.ok_or_else(|| Error::key("buttons"))?,
                form: f.form.map(Some),
                pictures: f.pictures.map(Some),
                ..Default::default()
            },
            patience,
        )?;
        let raised = AskSaid {
            version: Some(Some(got.version)),
            status: Some("waiting".into()),
            ..AskSaid::of(got.ask.clone())
        };
        if wait_s > 0 {
            return self.wait(got.ask, wait_s);
        }
        Ok(raised)
    }

    fn revise_ask(&self, a: Args) -> R<AskSaid> {
        self.mine()?;
        let ask = a.ask.clone().ok_or_else(|| Error::key("ask"))?;
        let f = self.ask_fields(a)?;
        let patience = patience(f.pictures.as_deref());
        let got: wire::InboxRaised = self.mesh.request_as(
            &self.mesh.local,
            wire::InboxRevise {
                ask,
                title: f.title.map(Some),
                body: f.body.map(Some),
                buttons: f.buttons.map(Some),
                form: f.form.map(Some),
                pictures: f.pictures.map(Some),
                ..Default::default()
            },
            patience,
        )?;
        Ok(AskSaid {
            version: Some(Some(got.version)),
            answered: got.answered.flatten(),
            ..AskSaid::of(got.ask)
        })
    }

    fn reply_ask(&self, a: Args) -> R<AskSaid> {
        self.mine()?;
        let ask = a.ask.clone().ok_or_else(|| Error::key("ask"))?;
        let got: wire::InboxDone = self.mesh.request_as(
            &self.mesh.local,
            wire::InboxThreadReply {
                ask: ask.clone(),
                text: a.text.clone().unwrap_or_default(),
                ..Default::default()
            },
            30.0,
        )?;
        // (the buttons the reply leaves: the ask's own replaced, a new version of it, as revise_ask's, so its
        // buttons say what's still to decide as the thread goes on: BaudeInternal#657)
        let Some(buttons) = a.buttons.filter(|b| !b.is_empty()) else {
            return Ok(AskSaid {
                status: Some("waiting".into()),
                ..AskSaid::of(got.ask)
            });
        };
        let revised: wire::InboxRaised = self.mesh.request_as(
            &self.mesh.local,
            wire::InboxRevise {
                ask,
                buttons: Some(Some(buttons.into_iter().map(Into::into).collect())),
                ..Default::default()
            },
            60.0,
        )?;
        Ok(AskSaid {
            status: Some("waiting".into()),
            version: Some(Some(revised.version)),
            answered: revised.answered.flatten(),
            ..AskSaid::of(revised.ask)
        })
    }

    fn withdraw_ask(&self, a: &Args) -> R<AskSaid> {
        let got: wire::InboxDone = self.mesh.request_as(
            &self.mesh.local,
            wire::InboxWithdraw {
                session: Some(self.mine()?.to_owned()),
                ask: a.ask.clone().ok_or_else(|| Error::key("ask"))?,
                ..Default::default()
            },
            30.0,
        )?;
        Ok(AskSaid {
            status: Some("withdrawn".into()),
            ..AskSaid::of(got.ask)
        })
    }

    fn read_ask(&self, a: &Args) -> R<AskSaid> {
        self.mine()?;
        self.wait(a.ask.clone().ok_or_else(|| Error::key("ask"))?, a.wait_s)
    }
}

/// A picture as the tools give it ({name, path} or {name, data}) as the host takes it (a path whole).
fn picture(p: PictureArg, base: &mut dyn FnMut() -> String) -> R<wire::InboxPictureData> {
    let p = match p {
        PictureArg::Path(path) => PictureGiven {
            path: Some(path).filter(|p| !p.is_empty()),
            ..Default::default()
        },
        PictureArg::Given(p) => p,
    };
    let path_text = p.path.clone().unwrap_or_default();
    let name = p
        .name
        .clone()
        .unwrap_or_else(|| path_text.rsplit('/').next().unwrap_or_default().to_owned());
    if let Some(data) = p.data.as_deref() {
        let data = if data.starts_with("data:") && data.contains(',') {
            data.split_once(',').unwrap().1
        } else {
            data
        };
        return Ok(wire::InboxPictureData {
            name,
            data: Some(data.split_whitespace().collect()),
            ..Default::default()
        });
    }
    let Some(path) = p.path.as_deref() else {
        let who = if name.is_empty() { "a picture" } else { &name };
        return Err(Error::value(format!("{who}: give its path or its data")));
    };
    let path = expand(path);
    let path = if path.is_absolute() {
        path
    } else {
        PathBuf::from(base()).join(path)
    };
    // (the host copies it: a video's never read here, however big)
    match std::fs::metadata(&path) {
        Ok(there) if there.is_file() => {
            Ok(wire::InboxPictureData { name, path: Some(path.to_string_lossy().into_owned()), ..Default::default() })
        }
        Ok(_) => Err(Error::value(say_with("inbox.not_a_file", &[("name", name.into())]))),
        Err(e) => Err(Error::value(format!("{name}: {}", crate::state::os_text(&e, None)))),
    }
}

pub(crate) fn serve(me: Option<String>, socket: Option<PathBuf>) {
    let chat = Chat {
        me: me.clone(),
        mesh: Mesh::new(me, socket, false, None),
    };
    fn told<T: Serialize>(t: R<T>) -> R<Told> {
        t.map(|t| Told::json(&t))
    }
    serve_tools(NAME, super::mcp::listed(TOOLS, None), move |call| {
        let a: Args = call.read()?;
        match call.tool.as_str() {
            "autofix" => told(chat.autofix(&a)),
            "shared_docs" => chat.shared_docs(&a),
            "ask_user" => told(chat.ask_user(a)),
            "revise_ask" => told(chat.revise_ask(a)),
            "reply_ask" => told(chat.reply_ask(a)),
            "withdraw_ask" => told(chat.withdraw_ask(&a)),
            _ => told(chat.read_ask(&a)),
        }
    });
}
