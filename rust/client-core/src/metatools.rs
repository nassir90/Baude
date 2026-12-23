//! Meta's tools as they act on the app (metatools.py's MetaTools, baudemeta.py's tools; the phone's MetaTools.kt):
//! each call run against the head it's in, what it changed kept in the journal, to be undone, done again and kept,
//! and marked in the left bar till it's kept.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex},
};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::{
    copy::say,
    desktop,
    history::{ChatBlock, ChatHistory, tool_label},
    metaagent::{PARTS, all, find_chat, host_label, section, short, state_word},
    network::Network,
    state::{AppState, Transcript, TranscriptChunk},
    wire::types::{InboxAsk, Session, TranscriptReply},
};

/// How a change marks a left-bar row till it's kept: added, removed, moved, archived, edited.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    /// The chat's session id.
    pub chat: String,
    pub how: String,
    pub note: String,
}

/// A part of an action: what it did, its kind and its data (an action that gathers a turn's changes to the chats has
/// several).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub said: String,
    pub kind: String,
    pub data: Value,
}

/// One of Meta's changes, as the desktop's journal keeps them: its id, what it did, the turn it was made in, and its
/// parts, from which it's undone and done again. A change to what the left bar lists is marked there till it's kept.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Action {
    pub id: String,
    pub said: String,
    pub parts: Vec<Part>,
    pub turn: u64,
    pub undone: bool,
    pub kept: bool,
    pub marks: Vec<Mark>,
}

/// Which mark a row twice marked keeps (the second over the first; None: no mark, the two undo each other), else the
/// stronger (MetaTools' MARK_AFTER and MARK_STRENGTH).
fn mark_after(first: &str, second: &str) -> Option<String> {
    let strength = |how: &str| {
        ["edited", "moved", "added", "archived"]
            .iter()
            .position(|h| *h == how)
    };
    match (first, second) {
        ("added", "removed") | ("added", "archived") | ("archived", "added") => None,
        ("removed", "added") => Some("edited".into()),
        ("moved" | "edited", "removed") => Some("removed".into()),
        _ if strength(first) > strength(second) => Some(first.into()),
        _ => Some(second.into()),
    }
}

/// Meta's journal and what it's showing: its actions, the turn (the user's messages so far), the action this turn's
/// changes to the chats join, what the user did to its actions (said with the next message), and the chats it's
/// highlighted.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Journal {
    pub actions: Vec<Action>,
    pub next: u64,
    pub turn: u64,
    pub bundle: Option<String>,
    pub told: Vec<String>,
    #[serde(skip)]
    pub highlight: BTreeSet<String>,
}

impl Journal {
    /// A new turn: the user's message, its changes one action, the highlight gone; what they did to the actions since
    /// the last, taken to say with it.
    pub fn turn(&mut self) -> String {
        self.turn += 1;
        self.bundle = None;
        self.highlight.clear();
        std::mem::take(&mut self.told).join("\n")
    }

    /// An action Meta's taken, done already. A change to what the left bar lists joins the turn's, if it's made one:
    /// a turn's changes to it are one action.
    pub fn act(&mut self, said: String, kind: &str, data: Value, marks: Vec<Mark>) -> String {
        let part = Part {
            said,
            kind: kind.into(),
            data,
        };
        let joined = (!marks.is_empty())
            .then(|| self.bundle.clone())
            .flatten()
            .and_then(|id| {
                self.actions
                    .iter()
                    .position(|a| a.id == id && !a.undone && !a.kept)
            });
        if let Some(at) = joined {
            let mut action = self.actions.remove(at);
            action.parts.push(part);
            for mark in marks {
                match action.marks.iter().position(|m| m.chat == mark.chat) {
                    Some(old) => match mark_after(&action.marks[old].how, &mark.how) {
                        None => {
                            action.marks.remove(old);
                        }
                        Some(how) => {
                            let mut notes = vec![action.marks[old].note.clone()];
                            if !notes.contains(&mark.note) {
                                notes.push(mark.note);
                            }
                            notes.retain(|n| !n.is_empty());
                            action.marks[old] = Mark {
                                chat: mark.chat,
                                how,
                                note: notes.join(", "),
                            };
                        }
                    },
                    None => action.marks.push(mark),
                }
            }
            let mut said: Vec<&str> = Vec::new();
            for p in &action.parts {
                if !said.contains(&p.said.as_str()) {
                    said.push(&p.said);
                }
            }
            action.said = said.join("; ");
            let id = action.id.clone();
            self.actions.push(action);
            return id;
        }
        self.next += 1;
        let id = format!("a{}", self.next);
        if !marks.is_empty() {
            self.bundle = Some(id.clone());
        }
        self.actions.push(Action {
            id: id.clone(),
            said: part.said.clone(),
            parts: vec![part],
            turn: self.turn,
            undone: false,
            kept: marks.is_empty(),
            marks,
        });
        id
    }

    /// The actions done, not undone and not kept: the left bar marks what they changed.
    pub fn unkept(&self) -> Vec<&Action> {
        self.actions
            .iter()
            .filter(|a| !a.undone && !a.kept)
            .collect()
    }

    /// How each chat's row is marked, and what did it (as its tooltip says it): the change not kept yet (its
    /// newest), else a highlight.
    pub fn marks(&self) -> BTreeMap<String, (Mark, String)> {
        let mut marks: BTreeMap<String, (Mark, String)> = self
            .highlight
            .iter()
            .map(|chat| {
                let mark = Mark {
                    chat: chat.clone(),
                    how: "highlighted".into(),
                    note: String::new(),
                };
                (chat.clone(), (mark, say("meta_actions.highlighted", &[])))
            })
            .collect();
        for action in self.unkept() {
            for mark in &action.marks {
                marks.insert(mark.chat.clone(), (mark.clone(), action.said.clone()));
            }
        }
        marks
    }

    /// Actions kept: what they marked in the left bar goes; they can still be undone.
    pub fn keep(&mut self, ids: &[String]) {
        for action in self.actions.iter_mut().filter(|a| ids.contains(&a.id)) {
            action.kept = true;
        }
    }
}

/// What Meta's tools reach of the head they run in: its hosts, the groups its left bar lists, and the ask picked in
/// its Inbox.
pub trait Head {
    fn network(&self) -> Network;
    /// The groups the left bar lists (none: all; "" for chats in none).
    fn listed_groups(&self) -> BTreeSet<String>;
    fn list_groups(&self, groups: BTreeSet<String>);
    /// The ask picked in the Inbox (its tab, or the one last touched in the list): (host key, ask id), and the
    /// values its form has now.
    fn picked_ask(&self) -> Option<(String, String, Map<String, Value>)>;
    /// Values put in the picked ask's form for the person to check: what didn't fit.
    fn fill_ask(&self, values: &Map<String, Value>) -> Vec<String>;
}

/// What a tool call came to: its answer (an error's or not), what it shows under Meta's reply (chats, by (host key,
/// session id)), and the actions it took.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Called {
    pub text: String,
    pub error: bool,
    pub chats: Vec<(String, String)>,
    pub actions: Vec<String>,
}

impl Called {
    fn ok(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            ..Self::default()
        }
    }

    fn no(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            error: true,
            ..Self::default()
        }
    }

    fn acted(text: impl Into<String>, action: String) -> Self {
        Self {
            text: text.into(),
            actions: vec![action],
            ..Self::default()
        }
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|all| {
            all.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// A name as given, its spaces run together.
fn words(value: &Value) -> String {
    value
        .as_str()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

fn not_found(missing: &[String]) -> String {
    let named: Vec<String> = missing.iter().map(|m| format!("'{m}'")).collect();
    format!(
        "No chat {}: app_index chats lists them, each with its id.",
        named.join(", ")
    )
}

/// The chats named, each once, and the names that aren't any.
fn chats_named(app: &AppState, names: &[String]) -> (Vec<(String, String)>, Vec<String>) {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut missing = Vec::new();
    for name in names {
        match find_chat(app, name) {
            Some(chat) if !found.contains(&chat) => found.push(chat),
            Some(_) => {}
            None => missing.push(name.clone()),
        }
    }
    (found, missing)
}

fn session<'a>(app: &'a AppState, (key, id): &(String, String)) -> Option<&'a Session> {
    app.hosts
        .remotes
        .get(key)?
        .chats
        .iter()
        .find(|c| c.id == *id)
}

fn title_of(app: &AppState, chat: &(String, String)) -> String {
    session(app, chat).map_or_else(|| short(&chat.1).to_owned(), desktop::chat_title)
}

/// "“a chat”" or "n chats", as an action's line names them.
fn chats_said(app: &AppState, chats: &[(String, String)]) -> String {
    match chats {
        [one] => say("senders.chat", &[("name", title_of(app, one).into())]),
        _ => say("meta_chats.chats", &[("n", chats.len().to_string().into())]),
    }
}

/// Meta's tools, run against the head they're in, keeping its journal.
pub struct Tools<H: Head> {
    pub head: H,
    pub journal: Arc<Mutex<Journal>>,
}

impl<H: Head> Tools<H> {
    pub fn new(head: H, journal: Arc<Mutex<Journal>>) -> Self {
        Self { head, journal }
    }

    fn journal(&self) -> std::sync::MutexGuard<'_, Journal> {
        self.journal
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }

    fn read<R>(&self, read: impl FnOnce(&AppState) -> R) -> R {
        self.head.network().read(read)
    }

    /// A chat's group, as the left bar has it now.
    fn group_of(&self, app: &AppState, chat: &(String, String)) -> String {
        let host_group = app
            .hosts
            .remotes
            .get(&chat.0)
            .and_then(|r| r.info.as_ref())
            .and_then(|i| i.group.as_deref())
            .map(str::to_owned);
        session(app, chat)
            .map(|s| desktop::chat_group(s, host_group.as_deref(), &app.settings.chat_groups()))
            .unwrap_or_default()
    }

    /// A tool called: what it says back.
    pub async fn call(&self, name: &str, args: &Value) -> Called {
        let text = |key: &str| args[key].as_str().unwrap_or_default().trim().to_owned();
        match name {
            "app_index" => {
                let filter = text("filter").to_lowercase();
                let part = text("section");
                match self.read(|app| section(app, &part)) {
                    None => Called::no(format!("No part '{part}': they're {}.", PARTS.join(", "))),
                    Some(rows) => {
                        let rows: Vec<String> = rows
                            .into_iter()
                            .filter(|r| r.to_lowercase().contains(&filter))
                            .collect();
                        Called::ok(if rows.is_empty() {
                            "(none)".to_owned()
                        } else {
                            rows.join("\n")
                        })
                    }
                }
            }
            "show" => {
                if text("what") != "chats" {
                    return Called::no("show takes chats.");
                }
                let (found, missing) = self.read(|app| chats_named(app, &strings(&args["items"])));
                if !missing.is_empty() {
                    return Called::no(not_found(&missing));
                }
                Called {
                    chats: found,
                    ..Called::ok("Shown under your reply.")
                }
            }
            "read_chat" => match self.read(|app| find_chat(app, &text("chat"))) {
                None => Called::no(not_found(&[text("chat")])),
                Some(chat) => match self.read_chat(&chat).await {
                    Ok(said) => Called::ok(said),
                    Err(why) => Called::no(why),
                },
            },
            "rename_chat" => self.rename_chat(&text("chat"), &args["title"]).await,
            "undo" => {
                self.undo_tool(&text("action"), args["turn"].as_bool() == Some(true))
                    .await
            }
            "redo" => {
                let id = text("action");
                if !self
                    .journal()
                    .actions
                    .iter()
                    .any(|a| a.id == id && a.undone)
                {
                    return Called::no("No action of yours with that id is undone.");
                }
                match self.redo(std::slice::from_ref(&id), false).await.first() {
                    Some(failed) => Called::no(failed.clone()),
                    None => {
                        let said = self
                            .journal()
                            .actions
                            .iter()
                            .find(|a| a.id == id)
                            .map(|a| a.said.clone());
                        Called::ok(format!("Done again: {}.", said.unwrap_or_default()))
                    }
                }
            }
            "highlight_chats" => {
                let (found, missing) = self.read(|app| chats_named(app, &strings(&args["chats"])));
                if !missing.is_empty() {
                    return Called::no(not_found(&missing));
                }
                let said = self.read(|app| chats_said(app, &found));
                self.journal().highlight = found.into_iter().map(|(_, id)| id).collect();
                Called::ok(format!("Highlighted {said} in the left bar."))
            }
            "move_chats" => {
                self.move_chats(&strings(&args["chats"]), &words(&args["group"]))
                    .await
            }
            "make_group" => {
                let group = words(&args["name"]);
                if group.is_empty() {
                    return Called::no("A group's name is needed.");
                }
                if self.read(desktop::group_names).contains(&group) {
                    return Called::ok(format!("There's a group {group} already."));
                }
                let said = say("meta_chats.made_group", &[("name", group.clone().into())]);
                self.made(
                    said,
                    "make_group",
                    json!({"name": group}),
                    Vec::new(),
                    &|id| format!("Made {group} (action {id})."),
                )
                .await
            }
            "rename_group" | "delete_group" => {
                self.regroup(name, &words(&args["group"]), &words(&args["name"]))
                    .await
            }
            "show_groups" => {
                let given: Vec<String> = strings(&args["groups"])
                    .into_iter()
                    .map(|g| if g == "No group" { String::new() } else { g })
                    .collect();
                let names = self.read(desktop::group_names);
                let unknown: Vec<String> = given
                    .iter()
                    .filter(|g| !g.is_empty() && !names.contains(g))
                    .map(|g| format!("'{g}'"))
                    .collect();
                if !unknown.is_empty() {
                    return Called::no(format!(
                        "No group {}: app_index groups lists them.",
                        unknown.join(", ")
                    ));
                }
                let said = if given.is_empty() {
                    say("meta_chats.listed_every", &[("what", "group".into())])
                } else {
                    let named: Vec<&str> = given
                        .iter()
                        .map(|g| if g.is_empty() { "No group" } else { g.as_str() })
                        .collect();
                    say("meta_chats.listed", &[("names", named.join(", ").into())])
                };
                let from: Vec<String> = self.head.listed_groups().into_iter().collect();
                let mut to = given.clone();
                to.sort();
                to.dedup();
                if from == to {
                    return Called::ok("That's what's listed already.");
                }
                self.made(
                    said,
                    "show_groups",
                    json!({"from": from, "to": to}),
                    Vec::new(),
                    &|id| format!("Listed (action {id})."),
                )
                .await
            }
            "archive_chats" | "unarchive_chats" => {
                self.archive_tool(&strings(&args["chats"]), name == "archive_chats")
                    .await
            }
            "read_ask" => self.read_ask().await,
            "fill_ask" => {
                if self.head.picked_ask().is_none() {
                    return Called::no("No ask has been opened in the Inbox.");
                }
                let values = args["values"].as_object().cloned().unwrap_or_default();
                let wrong = self.head.fill_ask(&values);
                Called::ok(if wrong.is_empty() {
                    "Filled, for the person to check and press a button.".to_owned()
                } else {
                    format!("Filled what fit. Didn't fit: {}.", wrong.join("; "))
                })
            }
            _ => Called::no(format!("No tool '{name}'.")),
        }
    }

    /// An action taken, its part done now: what's said, else why it couldn't be.
    async fn made(
        &self,
        said: String,
        kind: &str,
        data: Value,
        marks: Vec<Mark>,
        done: &dyn Fn(&str) -> String,
    ) -> Called {
        let part = Part {
            said: said.clone(),
            kind: kind.into(),
            data: data.clone(),
        };
        if let Err(why) = self.apply_part(&part, false).await {
            return Called::no(why);
        }
        let id = self.journal().act(said, kind, data, marks);
        Called::acted(done(&id), id)
    }

    async fn rename_chat(&self, name: &str, title: &Value) -> Called {
        let Some(chat) = self.read(|app| find_chat(app, name)) else {
            return Called::no(not_found(&[name.to_owned()]));
        };
        let to = title
            .as_str()
            .unwrap_or_default()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        if to.is_empty() {
            return Called::no("A title is needed.");
        }
        // (as the chat's named where it's listed: a host takes no empty title, so an untitled chat is undone to it)
        let before = self
            .read(|app| session(app, &chat).map(desktop::chat_title))
            .unwrap_or_default();
        if to == before {
            return Called::ok("It's called that already.");
        }
        let said = say(
            "meta_actions.renamed",
            &[
                ("before", before.clone().into()),
                ("after", to.clone().into()),
            ],
        );
        let data = json!({"host": chat.0, "sid": chat.1, "from": before, "to": to});
        let mark = Mark {
            chat: chat.1.clone(),
            how: "moved".into(),
            note: say("meta_actions.renamed_note", &[]),
        };
        self.made(said, "rename", data, vec![mark], &|id| {
            format!("Renamed (action {id}).")
        })
        .await
    }

    async fn move_chats(&self, names: &[String], to: &str) -> Called {
        let (found, missing) = self.read(|app| chats_named(app, names));
        if !missing.is_empty() {
            return Called::no(not_found(&missing));
        }
        let (moving, assigned, made) = self.read(|app| {
            let moving: Vec<(String, String)> = found
                .iter()
                .filter(|c| self.group_of(app, c) != to)
                .cloned()
                .collect();
            (
                moving,
                app.settings.chat_groups(),
                !to.is_empty() && !desktop::group_names(app).iter().any(|g| g == to),
            )
        });
        if moving.is_empty() {
            let group = if to.is_empty() {
                "no group".to_owned()
            } else {
                to.to_owned()
            };
            return Called::ok(format!("They're in {group} already."));
        }
        let keys: Map<String, Value> = moving
            .iter()
            .map(|(_, id)| {
                (
                    id.clone(),
                    assigned.get(id).map_or(Value::Null, |g| json!(g)),
                )
            })
            .collect();
        let place = if to.is_empty() {
            say("meta_chats.no_group", &[])
        } else {
            to.to_owned()
        };
        let place_said = if to.is_empty() {
            place.clone()
        } else {
            say("meta_chats.group_named", &[("name", to.into())])
        };
        let said = say(
            "meta_chats.moved",
            &[
                ("chats", self.read(|app| chats_said(app, &moving)).into()),
                ("where", place_said.clone().into()),
            ],
        );
        let note = say("meta_chats.moved_note", &[("group", place.into())]);
        let marks = moving
            .iter()
            .map(|(_, id)| Mark {
                chat: id.clone(),
                how: "moved".into(),
                note: note.clone(),
            })
            .collect();
        self.made(
            said,
            "move",
            json!({"keys": keys, "to": to, "made": made}),
            marks,
            &|id| format!("Moved to {place_said} (action {id})."),
        )
        .await
    }

    async fn regroup(&self, tool: &str, group: &str, name: &str) -> Called {
        let (names, made_groups, assigned) = self.read(|app| {
            (
                desktop::group_names(app),
                app.settings.made_groups(),
                app.settings.chat_groups(),
            )
        });
        if group.eq_ignore_ascii_case("no group") {
            return Called::no("No group isn't a group: it's the chats in none.");
        }
        if !names.iter().any(|g| g == group) {
            return Called::no(format!("No group '{group}': app_index groups lists them."));
        }
        let to = if tool == "rename_group" { name } else { "" };
        if tool == "rename_group" && (to.is_empty() || to == group) {
            return Called::no("A new name is needed.");
        }
        let keys: Map<String, Value> = self.read(|app| {
            all(app)
                .map(|(key, chat)| (key.clone(), chat.id.clone()))
                .filter(|chat| self.group_of(app, chat) == group)
                .map(|(_, id)| {
                    let was = assigned.get(&id).map_or(Value::Null, |g| json!(g));
                    (id, was)
                })
                .collect()
        });
        let said = if to.is_empty() {
            say("meta_chats.deleted_group", &[("name", group.into())])
        } else {
            say(
                "meta_chats.renamed_group",
                &[("old", group.into()), ("new", to.into())],
            )
        };
        let picked = self.head.listed_groups().contains(group);
        let data = json!({"keys": keys, "from": group, "to": to, "picked": picked,
                          "from_made": made_groups.iter().any(|g| g == group),
                          "to_made": !to.is_empty() && made_groups.iter().any(|g| g == to)});
        self.made(said, "group", data, Vec::new(), &|id| {
            if to.is_empty() {
                format!("Deleted {group}; its chats are in no group (action {id}).")
            } else {
                format!("Renamed (action {id}).")
            }
        })
        .await
    }

    async fn archive_tool(&self, names: &[String], archive: bool) -> Called {
        let op = if archive { "archive" } else { "unarchive" };
        let (found, missing) = self.read(|app| chats_named(app, names));
        if !missing.is_empty() {
            return Called::no(not_found(&missing));
        }
        let change: Vec<(String, String)> = self.read(|app| {
            found
                .into_iter()
                .filter(|c| session(app, c).is_some_and(|s| (s.archived == Some(true)) != archive))
                .collect()
        });
        if change.is_empty() {
            let state = if archive { "archived" } else { "listed" };
            return Called::ok(format!("They're {state} already."));
        }
        // (archiving a chat at a turn stops it, which can't be undone)
        let busy: Vec<(String, String)> = self.read(|app| {
            change
                .iter()
                .filter(|c| {
                    session(app, c)
                        .is_some_and(|s| matches!(state_word(s).as_str(), "working" | "waiting"))
                })
                .cloned()
                .collect()
        });
        if archive && !busy.is_empty() {
            let said = self.read(|app| chats_said(app, &busy));
            let is = if busy.len() == 1 { "is" } else { "are" };
            return Called::no(format!(
                "{said} {is} at a turn: archiving would stop it, which can't be undone. Say so to the user."
            ));
        }
        let failed = self.archive(&change, archive).await;
        let went: Vec<(String, String)> = change
            .iter()
            .filter(|c| !failed.iter().any(|(f, _)| f == *c))
            .cloned()
            .collect();
        let failed: Vec<String> = failed.into_iter().map(|(_, why)| why).collect();
        if went.is_empty() {
            return Called::no(format!("Couldn't: {}", failed.join("; ")));
        }
        let chats = self.read(|app| chats_said(app, &went));
        let said = say(
            if archive {
                "meta_chats.archived"
            } else {
                "meta_chats.unarchived"
            },
            &[("chats", chats.into())],
        );
        let note = say(
            if archive {
                "meta_chats.archived_note"
            } else {
                "meta_chats.back_note"
            },
            &[],
        );
        let how = if archive { "archived" } else { "added" };
        let marks = went
            .iter()
            .map(|(_, id)| Mark {
                chat: id.clone(),
                how: how.into(),
                note: note.clone(),
            })
            .collect();
        let pairs: Vec<Value> = went.iter().map(|(h, id)| json!([h, id])).collect();
        let id = self
            .journal()
            .act(said, "archive", json!({"op": op, "chats": pairs}), marks);
        let mut text = format!(
            "{}d (action {id}).",
            if archive { "Archive" } else { "Unarchive" }
        );
        if !failed.is_empty() {
            text += &format!(" Not {op}d: {}.", failed.join("; "));
        }
        Called::acted(text, id)
    }

    async fn undo_tool(&self, wanted: &str, turn: bool) -> Called {
        let ids: Vec<String> = {
            let journal = self.journal();
            let found = if wanted.is_empty() || wanted == "last" {
                journal.actions.iter().rev().find(|a| !a.undone)
            } else {
                journal.actions.iter().find(|a| a.id == wanted)
            };
            let Some(found) = found else {
                return Called::no("No such action of yours: its id is in your replies.");
            };
            journal
                .actions
                .iter()
                .filter(|a| {
                    if turn {
                        a.turn == found.turn
                    } else {
                        a.id == found.id
                    }
                })
                .filter(|a| !a.undone)
                .map(|a| a.id.clone())
                .collect()
        };
        if ids.is_empty() {
            return Called::ok("That's undone already.");
        }
        let failed = self.undo(&ids, false).await;
        let undone: Vec<String> = self
            .journal()
            .actions
            .iter()
            .filter(|a| ids.contains(&a.id) && a.undone)
            .map(|a| a.said.clone())
            .collect();
        let mut text = format!("Undone: {}.", undone.join(", "));
        if !failed.is_empty() {
            text += &format!(" Not undone: {}.", failed.join("; "));
        }
        Called::ok(text)
    }

    /// Actions undone, newest first (by_user: Meta's told, with its next message): what failed.
    pub async fn undo(&self, ids: &[String], by_user: bool) -> Vec<String> {
        let mut failed = Vec::new();
        for id in ids.iter().rev() {
            if let Err(why) = self.apply(id, true).await {
                failed.push(why);
            } else if by_user {
                let said = self.said(id);
                self.journal()
                    .told
                    .push(format!("(The user undid your action {id}: {said}.)"));
            }
        }
        failed
    }

    /// Actions done again, in order; what they marked is marked again (by_user: Meta's told): what failed.
    pub async fn redo(&self, ids: &[String], by_user: bool) -> Vec<String> {
        let mut failed = Vec::new();
        for id in ids {
            if let Err(why) = self.apply(id, false).await {
                failed.push(why);
                continue;
            }
            let said = self.said(id);
            let mut journal = self.journal();
            if let Some(action) = journal.actions.iter_mut().find(|a| a.id == *id) {
                action.kept = action.marks.is_empty();
            }
            if by_user {
                journal
                    .told
                    .push(format!("(The user redid your action {id}: {said}.)"));
            }
        }
        failed
    }

    fn said(&self, id: &str) -> String {
        self.journal()
            .actions
            .iter()
            .find(|a| a.id == id)
            .map(|a| a.said.clone())
            .unwrap_or_default()
    }

    /// An action undone (or done again), all its parts or none: a part that fails puts back those done.
    async fn apply(&self, id: &str, undo: bool) -> Result<(), String> {
        let Some(action) = self
            .journal()
            .actions
            .iter()
            .find(|a| a.id == id && a.undone != undo)
            .cloned()
        else {
            return Ok(());
        };
        let mut parts = action.parts.clone();
        if undo {
            parts.reverse();
        }
        for (n, part) in parts.iter().enumerate() {
            if let Err(why) = self.apply_part(part, undo).await {
                for back in parts[..n].iter().rev() {
                    let _ = self.apply_part(back, !undo).await;
                }
                return Err(format!("{}: {why}", action.said));
            }
        }
        if let Some(action) = self.journal().actions.iter_mut().find(|a| a.id == id) {
            action.undone = undo;
        }
        Ok(())
    }

    /// The chats' groups put as keys says ({session id: group, null for none}), the groups made changed.
    fn set_groups(
        &self,
        keys: &Map<String, Value>,
        to: impl Fn(&str) -> Option<String>,
        made: &[(&str, bool)],
    ) {
        self.head.network().set_settings(|settings| {
            let mut assigned = settings.chat_groups();
            for id in keys.keys() {
                match to(id) {
                    Some(group) => assigned.insert(id.clone(), group),
                    None => assigned.remove(id),
                };
            }
            let mut names = settings.made_groups();
            for (name, keep) in made {
                names.retain(|n| n != name);
                if *keep && !name.is_empty() {
                    names.push((*name).to_owned());
                }
            }
            settings.0.insert("chat_groups".into(), json!(assigned));
            settings.0.insert("group_names".into(), json!(names));
        });
    }

    async fn apply_part(&self, part: &Part, undo: bool) -> Result<(), String> {
        let data = &part.data;
        let text = |key: &str| data[key].as_str().unwrap_or_default().to_owned();
        let keys = data["keys"].as_object().cloned().unwrap_or_default();
        let was = |id: &str| keys.get(id).and_then(Value::as_str).map(str::to_owned);
        let flag = |key: &str| data[key].as_bool() == Some(true);
        match part.kind.as_str() {
            "rename" => {
                let title = text(if undo { "from" } else { "to" });
                let message = json!({"op": "rename", "session": text("sid"), "title": title});
                self.ask(&text("host"), message, "renamed").await
            }
            "move" => {
                let to = text("to");
                // (a group the move made goes with its undoing; one there already stays as it was)
                let made: &[(&str, bool)] = if flag("made") { &[(&to, !undo)] } else { &[] };
                if undo {
                    self.set_groups(&keys, was, made);
                } else {
                    self.set_groups(&keys, |_| Some(to.clone()), made);
                }
                Ok(())
            }
            "make_group" => {
                self.set_groups(&Map::new(), |_| None, &[(&text("name"), !undo)]);
                Ok(())
            }
            "group" => {
                let (from, to) = (text("from"), text("to"));
                // (the left bar listing the group by its old name lists it by its new one, or, deleted, its chats
                // with no group's)
                if flag("picked") {
                    let (gone, put) = if undo { (&to, &from) } else { (&from, &to) };
                    let mut listed = self.head.listed_groups();
                    listed.remove(gone.as_str());
                    listed.insert(put.clone());
                    self.head.list_groups(listed);
                }
                if undo {
                    self.set_groups(
                        &keys,
                        was,
                        &[(&to, flag("to_made")), (&from, flag("from_made"))],
                    );
                } else {
                    self.set_groups(
                        &keys,
                        |_| Some(to.clone()),
                        &[(&from, false), (&to, !to.is_empty())],
                    );
                }
                Ok(())
            }
            "show_groups" => {
                self.head.list_groups(
                    strings(&data[if undo { "from" } else { "to" }])
                        .into_iter()
                        .collect(),
                );
                Ok(())
            }
            "archive" => {
                let archive = (text("op") == "archive") != undo;
                let chats: Vec<(String, String)> = data["chats"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|p| Some((p[0].as_str()?.to_owned(), p[1].as_str()?.to_owned())))
                    .collect();
                let failed = self.archive(&chats, archive).await;
                if failed.is_empty() {
                    Ok(())
                } else {
                    Err(failed
                        .into_iter()
                        .map(|(_, why)| why)
                        .collect::<Vec<_>>()
                        .join("; "))
                }
            }
            kind => Err(format!("not an action of this app's: {kind}")),
        }
    }

    /// A request to a host and its answer of op, else why not.
    async fn ask(&self, host: &str, message: Value, op: &str) -> Result<(), String> {
        let Some(client) = self.head.network().client(host) else {
            return Err(say("host_status.no_answer", &[]));
        };
        match client.ask_host(message).await {
            Ok(reply) if reply["op"] == op => Ok(()),
            Ok(reply) => Err(reply["error"].as_str().unwrap_or("it said no").to_owned()),
            Err(why) => Err(why.to_string()),
        }
    }

    /// Each chat archived or unarchived, its host's answer checked: those that didn't go, and why.
    async fn archive(
        &self,
        chats: &[(String, String)],
        archive: bool,
    ) -> Vec<((String, String), String)> {
        let op = if archive { "archive" } else { "unarchive" };
        let mut failed = Vec::new();
        for chat in chats {
            if let Err(why) = self
                .ask(
                    &chat.0,
                    json!({"op": op, "session": chat.1}),
                    &format!("{op}d"),
                )
                .await
            {
                failed.push((
                    chat.clone(),
                    format!("{}: {why}", self.read(|app| title_of(app, chat))),
                ));
            }
        }
        failed
    }

    /// A chat's conversation as Meta reads it (read_chat): its end, if it's long; or why it couldn't be read.
    pub async fn read_chat(&self, chat: &(String, String)) -> Result<String, String> {
        const TAIL: u64 = 60_000;
        let (size, title) = self.read(|app| {
            let s = session(app, chat);
            (
                s.and_then(|s| s.size.as_ref())
                    .and_then(crate::wire::Integer::as_i64)
                    .unwrap_or(0)
                    .max(0) as u64,
                title_of(app, chat),
            )
        });
        let Some(client) = self.head.network().client(&chat.0) else {
            return Err(say("host_status.no_answer", &[]));
        };
        let offset = size.saturating_sub(TAIL);
        let reply = client
            .ask_host(json!({"op": "transcript", "session": chat.1, "offset": offset, "limit": TAIL + 4096}))
            .await
            .map_err(|why| why.to_string())?;
        let frame: TranscriptReply =
            serde_json::from_value(reply).map_err(|why| why.to_string())?;
        let chunk = TranscriptChunk::try_from(&frame).map_err(|why| why.to_string())?;
        let transcript = Transcript {
            size: chunk.size,
            chunks: [(chunk.offset, chunk)].into(),
            ..Transcript::default()
        };
        let lines: Vec<String> = ChatHistory::read(&transcript)
            .blocks
            .iter()
            .filter_map(|block| match block {
                ChatBlock::User(text) => Some(format!("[you] {text}")),
                ChatBlock::Reply(text) => Some(format!("[bot] {text}")),
                ChatBlock::Tool(call) => Some(format!(
                    "[tool] {} {}",
                    tool_label(&call.name),
                    call.description
                )),
                ChatBlock::Thinking(_) => None,
            })
            .collect();
        let said = lines.join("\n");
        let said = tail(&said, 20_000);
        let said = if said.is_empty() {
            "(nothing said yet)"
        } else {
            said
        };
        Ok(format!(
            "<chat title=\"{}\">\n{said}\n</chat>",
            title.replace('"', "&quot;")
        ))
    }

    /// The ask picked in the Inbox, as read_ask reads it: the ask, its task's run log and its Bot's chat, or the
    /// asking chat's.
    async fn read_ask(&self) -> Called {
        let Some((host, id, values)) = self.head.picked_ask() else {
            return Called::no("No ask has been opened in the Inbox.");
        };
        let Some(ask) = self.read(|app| {
            app.hosts
                .remotes
                .get(&host)?
                .inbox
                .iter()
                .find(|a| a.id == id)
                .cloned()
        }) else {
            return Called::no(say("inbox.not_waiting", &[]));
        };
        let about = described(
            &ask,
            self.read(|app| host_label(app, &host).to_owned()),
            &values,
        );
        let chat = Some((host.clone(), ask.session.clone()));
        let said = |chat: Option<Result<String, String>>, what: &str| match chat {
            Some(Ok(said)) => said,
            Some(Err(why)) => format!("({what} couldn't be read: {why})"),
            None => format!("({what} isn't listed here)"),
        };
        let listed = |chat: &Option<(String, String)>| {
            chat.as_ref()
                .filter(|c| self.read(|app| session(app, c).is_some()))
                .cloned()
        };
        let Some(run) = ask.run.clone().flatten().filter(|r| !r.is_empty()) else {
            let chat = match listed(&chat) {
                Some(c) => Some(self.read_chat(&c).await),
                None => None,
            };
            return Called::ok(format!("{about}\n{}", said(chat, "the asking chat")));
        };
        let log = match self.head.network().client(&host).map(|c| {
            (
                c,
                json!({"op": "task_run_get", "session": ask.session.clone(), "run": run}),
            )
        }) {
            Some((client, message)) => match client.ask_host(message).await {
                Ok(reply) => {
                    let lines: Vec<String> = reply["log"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|l| l["text"].as_str().map(str::to_owned))
                        .collect();
                    let lines = &lines[lines.len().saturating_sub(200)..];
                    if lines.is_empty() {
                        "(empty)".to_owned()
                    } else {
                        lines.join("\n")
                    }
                }
                Err(why) => format!("(its run's log couldn't be read: {why})"),
            },
            None => format!(
                "(its run's log couldn't be read: {})",
                say("host_status.no_answer", &[])
            ),
        };
        let chat = match listed(&chat) {
            Some(c) => Some(self.read_chat(&c).await),
            None => None,
        };
        Called::ok(format!(
            "{about}\n<run_log>\n{log}\n</run_log>\n{}",
            said(chat, "its Bot's chat")
        ))
    }
}

/// An ask as read_ask gives it (Inbox.kt described): who asks, its version's title, body, buttons by index, form
/// fields with the values in them now, a model's proposed answer, and whom it was sent to.
pub fn described(ask: &InboxAsk, host: String, values: &Map<String, Value>) -> String {
    let a = serde_json::to_value(ask).unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_owned();
    let Some(v) = a["versions"].as_array().and_then(|all| all.last()) else {
        return "(it has no version)".into();
    };
    let mut out = if a["run"].as_str().is_none_or(str::is_empty) {
        format!(
            "<ask id=\"{}\" status=\"{}\" session=\"{}\" ",
            text(&a["id"]),
            text(&a["status"]),
            text(&a["session"])
        )
    } else {
        format!(
            "<ask id=\"{}\" status=\"{}\" task=\"{}\" task_id=\"{}\" run=\"{}\" ",
            text(&a["id"]),
            text(&a["status"]),
            text(&a["task_name"]),
            text(&a["task"]),
            text(&a["run"])
        )
    };
    let versions = a["versions"].as_array().map_or(0, Vec::len);
    out += &format!(
        "bot=\"{}\" host=\"{host}\" version=\"{versions}\">\n",
        text(&a["bot"])
    );
    if let Some(title) = v["title"].as_str() {
        out += &format!("Title: {title}\n");
    }
    out += &format!(
        "{}\n\n{}\n",
        text(&v["body"]).trim(),
        say("inbox.buttons_said", &[])
    );
    for (i, button) in v["buttons"].as_array().into_iter().flatten().enumerate() {
        out += &format!("{i}. {}\n", text(&button["label"]));
    }
    if let Some(form) = v["form"].as_array().filter(|f| !f.is_empty()) {
        out += &format!("{}\n", say("inbox.form_said", &[]));
        for field in form {
            let name = text(&field["name"]);
            let choices = field["choices"]
                .as_array()
                .map(|c| {
                    format!(
                        ": {}",
                        c.iter()
                            .map(|c| c.as_str().map_or_else(|| c.to_string(), str::to_owned))
                            .collect::<Vec<_>>()
                            .join(", ")
                    )
                })
                .unwrap_or_default();
            let label = field["label"]
                .as_str()
                .map(|l| format!(" \"{l}\""))
                .unwrap_or_default();
            let value = values
                .get(&name)
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned));
            out += &format!(
                "- {name} ({}{choices}){label} = {}\n",
                text(&field["type"]),
                value.unwrap_or_default()
            );
        }
    }
    let p = &a["proposal"];
    if p.is_object() {
        out += &format!(
            "A model's answer ({}, {}): button {}, {}\n",
            text(&p["name"]),
            text(&p["status"]),
            p["button"],
            text(&p["text"])
        );
    }
    if let Some(bot) = a["sent_to_name"].as_str() {
        out += &format!("{}\n", say("inbox.sent_to", &[("bot", bot.into())]));
    }
    out + "</ask>"
}

/// text's last most bytes, cut at a character.
fn tail(text: &str, most: usize) -> &str {
    let mut from = text.len().saturating_sub(most);
    while !text.is_char_boundary(from) {
        from += 1;
    }
    &text[from..]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Meta's journal taken through actions, keeps and turns in any order: a turn's changes to the chats are one
    /// action, each chat marked once in it as mark_after says for the marks it was given; kept or undone, its marks
    /// go; a highlight lasts till the next turn.
    #[test]
    fn any_order_of_actions() {
        let mut seed: u64 = 0x2545_f491_4f6c_dd1d;
        let mut next = move |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        let hows = ["added", "removed", "moved", "archived", "edited"];
        // (MetaTools' MARK_AFTER and MARK_STRENGTH, written out: a row marked twice keeps this)
        let after = |first: &str, second: &str| -> Option<String> {
            let strength = |how: &str| match how {
                "archived" => 4,
                "added" => 3,
                "moved" => 2,
                "edited" => 1,
                _ => 0,
            };
            match (first, second) {
                ("added", "removed") | ("added", "archived") | ("archived", "added") => None,
                ("removed", "added") => Some("edited".into()),
                ("moved", "removed") | ("edited", "removed") => Some("removed".into()),
                _ if strength(first) > strength(second) => Some(first.into()),
                _ => Some(second.into()),
            }
        };
        for _ in 0..300 {
            let mut journal = Journal::default();
            // (each chat's marks given in this turn, in order: what its mark should be)
            let mut given: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for _ in 0..30 {
                match next(6) {
                    0 => {
                        journal.turn();
                        given.clear();
                        assert!(journal.highlight.is_empty());
                    }
                    1 => {
                        let chat = format!("c{}", next(4));
                        journal.highlight.insert(chat.clone());
                    }
                    2 | 3 => {
                        let chat = format!("c{}", next(4));
                        let how = hows[next(5) as usize].to_owned();
                        let id = journal.act(
                            "said".into(),
                            "move",
                            json!({}),
                            vec![Mark {
                                chat: chat.clone(),
                                how: how.clone(),
                                note: String::new(),
                            }],
                        );
                        given.entry(chat).or_default().push(how);
                        let unkept = journal.unkept();
                        assert!(unkept.iter().any(|a| a.id == id));
                        // (one unkept action a turn: the bundle)
                        let this_turn = unkept.iter().filter(|a| a.turn == journal.turn).count();
                        assert_eq!(this_turn, 1);
                        let bundle = unkept.iter().find(|a| a.id == id).unwrap();
                        for (chat, hows) in &given {
                            let mut want: Option<String> = None;
                            for how in hows {
                                want = match want {
                                    None => Some(how.clone()),
                                    Some(first) => after(&first, how),
                                };
                            }
                            let got = bundle
                                .marks
                                .iter()
                                .filter(|m| &m.chat == chat)
                                .collect::<Vec<_>>();
                            assert!(got.len() <= 1);
                            assert_eq!(
                                got.first().map(|m| m.how.clone()),
                                want,
                                "{chat}: {hows:?}"
                            );
                        }
                    }
                    4 => {
                        let ids: Vec<String> =
                            journal.unkept().iter().map(|a| a.id.clone()).collect();
                        journal.keep(&ids);
                        given.clear();
                        assert!(journal.unkept().is_empty());
                        assert!(
                            journal
                                .marks()
                                .values()
                                .all(|(m, _)| m.how == "highlighted")
                        );
                    }
                    _ => {
                        // (a change that marks nothing: kept as it's made, never the bundle)
                        let id = journal.act("set".into(), "show_groups", json!({}), Vec::new());
                        assert!(journal.actions.iter().any(|a| a.id == id && a.kept));
                    }
                }
            }
        }
    }
}
