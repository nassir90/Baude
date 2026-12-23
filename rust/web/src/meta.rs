//! Meta for the web (the phone's Meta.kt): its agent runs on one of the hosts as a session of its own, its tools
//! served here (client-core's metaagent), relayed over that host's connection. This keeps Meta's conversation and
//! journal (in the browser's storage, so a reload keeps them), takes what its session says and what its tools are
//! called with as the host's frames come, and sends what's asked.

use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
    sync::{Arc, Mutex},
};

use client_core::{
    copy::say,
    meta::{Conversation, MODEL, Start},
    metaagent::{self, Rpc},
    metatools::{Head, Journal, Mark, Tools},
    network::Network,
    state::{HostItem, ViewState},
};
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Map, Value, json};

/// The app, as Meta's told it's in.
const APP: &str = "Baude for the Web";
const KEY: &str = "baude.meta";
/// Past conversations, Rotated away: the newest PAST kept (baudemeta.PAST_KEEP).
const PAST_KEY: &str = "baude.meta.past";
const PAST: usize = 20;
/// Messages and actions kept (baudemeta.META_KEEP).
const KEEP: usize = 400;

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// Meta, as the window has it.
#[derive(Clone)]
pub struct MetaRun {
    pub chat: RwSignal<Conversation>,
    pub journal: Arc<Mutex<Journal>>,
    /// Bumped whenever the journal changes (its actions' cards and the left bar's marks are drawn from it).
    pub journal_changed: RwSignal<u64>,
    /// The left bar's marks: each changed or highlighted chat's (by session id), and what did it.
    pub marks: Memo<BTreeMap<String, (Mark, String)>>,
    network: Network,
    view: RwSignal<ViewState>,
    /// (the page has one thread: what's kept here is the window's)
    local: send_wrapper::SendWrapper<Rc<Local>>,
}

#[derive(Default)]
struct Local {
    /// Its tools' MCP connections from its session (mcp_open's conn), and their calls running (conn/id → what).
    relays: RefCell<BTreeSet<i64>>,
    running: RefCell<BTreeMap<String, String>>,
    /// Each ask's form values, by ask, kept while the window is (an ask's page fills its form from them, and
    /// fill_ask fills them).
    asks: RefCell<BTreeMap<HostItem, RwSignal<Map<String, Value>>>>,
    owner: Option<Owner>,
    /// Whether Meta's host was connected at the last change (it's attached again when it's back).
    was_up: std::cell::Cell<bool>,
}

#[derive(serde::Serialize, serde::Deserialize, Default)]
struct Kept {
    chat: Conversation,
    journal: Journal,
}

/// What Meta's tools reach of the window (client-core's Head).
#[derive(Clone)]
struct WebHead(MetaRun);

impl Head for WebHead {
    fn network(&self) -> Network {
        self.0.network.clone()
    }

    fn listed_groups(&self) -> BTreeSet<String> {
        self.0
            .view
            .try_with_untracked(|v| v.sidebar_groups.clone())
            .unwrap_or_default()
    }

    fn list_groups(&self, groups: BTreeSet<String>) {
        self.0.view.try_update(|v| v.sidebar_groups = groups);
    }

    fn picked_ask(&self) -> Option<(String, String, Map<String, Value>)> {
        let item = self
            .0
            .view
            .try_with_untracked(|v| v.selected_ask.clone())
            .flatten()?;
        let values = self
            .0
            .ask_values(&item)
            .try_get_untracked()
            .unwrap_or_default();
        Some((item.host, item.id, values))
    }

    fn fill_ask(&self, values: &Map<String, Value>) -> Vec<String> {
        let Some(item) = self
            .0
            .view
            .try_with_untracked(|v| v.selected_ask.clone())
            .flatten()
        else {
            return vec!["no ask is picked".into()];
        };
        let form = self.0.network.read(|app| {
            let ask = app
                .hosts
                .remotes
                .get(&item.host)?
                .inbox
                .iter()
                .find(|a| a.id == item.id)?;
            let version = serde_json::to_value(ask.versions.last()?).ok()?;
            Some(version["form"].as_array().cloned().unwrap_or_default())
        });
        let Some(form) = form else {
            return vec![say("inbox.not_waiting", &[])];
        };
        let mut wrong = Vec::new();
        let mut fits = Map::new();
        for (name, value) in values {
            let Some(field) = form.iter().find(|f| f["name"] == name.as_str()) else {
                wrong.push(format!("{name}: no such field"));
                continue;
            };
            let choices: Vec<&Value> = field["choices"].as_array().into_iter().flatten().collect();
            if !choices.is_empty() && !choices.contains(&value) {
                wrong.push(format!("{name}: not one of its choices"));
                continue;
            }
            fits.insert(name.clone(), value.clone());
        }
        // (its page shown, so the person sees what was put in)
        self.0.view.try_update(|v| v.open_ask(item.clone()));
        self.0.ask_values(&item).try_update(|v| v.extend(fits));
        wrong
    }
}

impl MetaRun {
    /// Meta for the window: what it had kept, and its host's frames followed as they come.
    pub fn new(network: Network, view: RwSignal<ViewState>, revision: ReadSignal<u64>) -> Self {
        let kept: Kept = storage()
            .and_then(|s| s.get_item(KEY).ok().flatten())
            .and_then(|json| serde_json::from_str(&json).ok())
            .unwrap_or_default();
        let journal = Arc::new(Mutex::new(kept.journal));
        let journal_changed = RwSignal::new(0u64);
        let marks = {
            let journal = journal.clone();
            Memo::new(move |_| {
                journal_changed.track();
                journal.lock().map(|j| j.marks()).unwrap_or_default()
            })
        };
        let run = Self {
            chat: RwSignal::new(kept.chat),
            journal,
            journal_changed,
            marks,
            network,
            view,
            local: send_wrapper::SendWrapper::new(Rc::new(Local {
                owner: Owner::current(),
                ..Local::default()
            })),
        };
        let follow = run.clone();
        Effect::new(move |_| {
            revision.track();
            follow.heard();
        });
        run
    }

    /// An ask's form values, as kept for it.
    pub fn ask_values(&self, item: &HostItem) -> RwSignal<Map<String, Value>> {
        *self
            .local
            .asks
            .borrow_mut()
            .entry(item.clone())
            .or_insert_with(|| match &self.local.owner {
                Some(owner) => owner.with(|| RwSignal::new(Map::new())),
                None => RwSignal::new(Map::new()),
            })
    }

    fn tools(&self) -> Tools<WebHead> {
        Tools::new(WebHead(self.clone()), self.journal.clone())
    }

    /// The conversation and journal kept, as far back as KEEP.
    pub fn save(&self) {
        let chat = self.chat.try_with_untracked(|c| {
            let mut c = c.clone();
            let cut = c.lines.len().saturating_sub(KEEP);
            c.lines.drain(..cut);
            c
        });
        let Some(chat) = chat else { return };
        let journal = {
            let Ok(mut journal) = self.journal.lock() else {
                return;
            };
            let cut = journal.actions.len().saturating_sub(KEEP);
            journal.actions.drain(..cut);
            journal.clone()
        };
        if let (Some(storage), Ok(json)) =
            (storage(), serde_json::to_string(&Kept { chat, journal }))
        {
            let _ = storage.set_item(KEY, &json);
        }
        self.journal_changed.try_update(|n| *n += 1);
    }

    /// The host Meta runs on: its session's, else the first connected.
    fn host(&self) -> Option<String> {
        let had = self.chat.try_with_untracked(|c| c.host.clone()).flatten();
        self.network.read(|app| {
            had.filter(|h| app.hosts.remotes.get(h).is_some_and(|r| r.alive()))
                .or_else(|| {
                    app.hosts
                        .remotes
                        .iter()
                        .find(|(_, r)| r.alive())
                        .map(|(k, _)| k.clone())
                })
        })
    }

    /// What's asked of Meta sent: its session started on its host the first time (with the app's index and what
    /// was said before), else the message sent to it.
    pub fn send(&self, text: String) -> Result<(), String> {
        let Some(host) = self.host() else {
            return Err(say("meta.no_host", &[]));
        };
        let told = self
            .journal
            .lock()
            .map(|mut j| j.turn())
            .unwrap_or_default();
        let open = self
            .view
            .try_with_untracked(|v| v.selected_chat.clone())
            .flatten();
        let model = self
            .network
            .read(|app| {
                app.settings
                    .0
                    .get("meta_model")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            })
            .unwrap_or_else(|| MODEL.to_owned());
        let start = Start {
            index: self
                .network
                .read(|app| metaagent::index(app, APP, open.as_ref())),
            host: host.clone(),
            model,
            effort: None,
            commands: false,
            app: APP.to_owned(),
        };
        let Some(sent) = self
            .chat
            .try_update(|c| (c.send(&text, told, &start), c.starts))
        else {
            return Ok(());
        };
        let (Some(message), start_number) = sent else {
            // (a start's awaited: what's written goes with it once it's started)
            self.save();
            return Ok(());
        };
        if message["op"] == "start" {
            // (a session started for an earlier conversation, or another host, isn't this one's)
            self.local.relays.borrow_mut().clear();
        }
        self.save();
        let run = self.clone();
        let client = self.network.client(&host);
        spawn_local(async move {
            let starting = message["op"] == "start";
            let Some(client) = client else {
                run.chat.try_update(|c| c.failed(say("meta.no_host", &[])));
                run.save();
                return;
            };
            match client.ask_host(message).await {
                Ok(reply) if starting => {
                    let session = reply["session"]["id"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned();
                    let taken = run
                        .chat
                        .try_update(|c| c.started(&host, start_number, session.clone()))
                        .flatten();
                    match taken {
                        Some(inputs) => {
                            for input in inputs {
                                if let Err(why) = client.ask_host(input).await {
                                    let said =
                                        say("meta.send_failed", &[("why", why.to_string().into())]);
                                    run.chat.try_update(|c| c.failed(said));
                                    break;
                                }
                            }
                        }
                        None => {
                            for message in client_core::meta::let_go(&session) {
                                let _ = client.notify(message).await;
                            }
                        }
                    }
                }
                Ok(_) => {}
                Err(why) => {
                    let label = run.network.read(|app| {
                        app.hosts
                            .remotes
                            .get(&host)
                            .and_then(|r| r.label())
                            .unwrap_or(&host)
                            .to_owned()
                    });
                    let said = if starting {
                        say(
                            "meta.start_failed",
                            &[("host", label.into()), ("why", why.to_string().into())],
                        )
                    } else {
                        say("meta.send_failed", &[("why", why.to_string().into())])
                    };
                    run.chat.try_update(|c| c.failed(said));
                }
            }
            run.save();
        });
        Ok(())
    }

    /// A new conversation (Rotate): its session on its host stopped.
    pub fn rotate(&self) {
        // (the conversation that goes is kept, the newest PAST of them, as a Bot's past ones are)
        if let Some(lines) = self.chat.try_with_untracked(|c| c.lines.clone())
            && !lines.is_empty()
            && let Some(storage) = storage()
        {
            let mut past: Vec<Value> = storage
                .get_item(PAST_KEY)
                .ok()
                .flatten()
                .and_then(|json| serde_json::from_str(&json).ok())
                .unwrap_or_default();
            past.push(json!({"lines": lines, "at": client_core::rt::now()}));
            let cut = past.len().saturating_sub(PAST);
            past.drain(..cut);
            let _ = storage.set_item(PAST_KEY, &Value::Array(past).to_string());
        }
        if let Some(Some((host, gone))) = self.chat.try_update(Conversation::rotate)
            && let Some(client) = self.network.client(&host)
        {
            spawn_local(async move {
                for message in gone {
                    let _ = client.notify(message).await;
                }
            });
        }
        self.local.relays.borrow_mut().clear();
        self.save();
    }

    /// Keep these actions (what they marked in the left bar goes).
    pub fn keep(&self, ids: Vec<String>) {
        if let Ok(mut journal) = self.journal.lock() {
            journal.keep(&ids);
        }
        self.save();
    }

    /// Undo (or redo) these actions, as the user: Meta's told with its next message.
    pub fn undo(&self, ids: Vec<String>, undo: bool) {
        let run = self.clone();
        spawn_local(async move {
            let tools = run.tools();
            let failed = if undo {
                tools.undo(&ids, true).await
            } else {
                tools.redo(&ids, true).await
            };
            for said in failed_said(&failed, undo) {
                run.chat
                    .try_update(|c| c.lines.push(client_core::meta::Line::Error { text: said }));
            }
            run.save();
        });
    }

    /// What Meta's host has said since: its session's messages, and its tools' calls relayed.
    fn heard(&self) {
        let Some((host, session)) = self
            .chat
            .try_with_untracked(|c| (c.host.clone(), c.session.clone()))
        else {
            return;
        };
        let Some(host) = host else { return };
        let up = self
            .network
            .read(|app| app.hosts.remotes.get(&host).is_some_and(|r| r.alive()));
        let was = self.local.was_up.replace(up);
        let came_back = up && !was;
        if came_back && let Some(session) = session.clone() {
            self.attach_again(&host, session);
        }
        for frame in self.network.relayed(&host) {
            self.relayed(&host, session.as_deref(), frame);
        }
        let Some(session) = session else { return };
        let (heard, read_cleared) = self
            .chat
            .try_with_untracked(|c| (c.heard, c.heard_cleared))
            .unwrap_or_default();
        let Some((frames, cleared)) = self.network.read(|app| {
            let transcript = app.hosts.remotes.get(&host)?.transcripts.get(&session)?;
            // (emptied since it was read: attached again; what's there now came since)
            let from = if read_cleared == Some(transcript.cleared) {
                heard
            } else {
                0
            };
            Some((
                transcript.live.get(from..).unwrap_or_default().to_vec(),
                transcript.cleared,
            ))
        }) else {
            return;
        };
        let restarted = read_cleared != Some(cleared);
        if frames.is_empty() && !restarted {
            return;
        }
        let mut ended = false;
        self.chat.try_update(|c| {
            if restarted {
                c.heard = 0;
                c.heard_cleared = Some(cleared);
            }
            c.heard += frames.len();
            for frame in &frames {
                ended |= c.heard(frame);
            }
        });
        if ended {
            self.save();
        }
    }

    /// Meta's host back: its session attached again, or, gone meanwhile, said so (the next message starts another).
    fn attach_again(&self, host: &str, session: String) {
        let (run, host) = (self.clone(), host.to_owned());
        let Some(client) = self.network.client(&host) else {
            return;
        };
        // (the host says its relays open again to the connection that attached it)
        self.local.relays.borrow_mut().clear();
        spawn_local(async move {
            if let Ok(attached) = client.attach_with_tools(&session).await {
                let state = attached.session.as_ref().map(metaagent::state_word);
                let at_turn = matches!(state.as_deref(), Some("working" | "waiting"));
                run.chat.try_update(|c| c.attached(at_turn));
            } else {
                let label = run.network.read(|app| {
                    app.hosts
                        .remotes
                        .get(&host)
                        .and_then(|r| r.label())
                        .unwrap_or(&host)
                        .to_owned()
                });
                run.chat
                    .try_update(|c| c.ended(say("meta.session_ended", &[("host", label.into())])));
            }
            run.save();
        });
    }

    /// A frame of Meta's tools' relay: a connection opened or closed, a line to answer, a call answered late.
    fn relayed(&self, host: &str, session: Option<&str>, frame: Value) {
        let conn = frame["conn"].as_i64().unwrap_or_default();
        match frame["op"].as_str() {
            Some("mcp_open") => {
                let ours = frame["session"]
                    .as_str()
                    .is_none_or(|s| session.is_none_or(|mine| mine == s));
                if frame["name"] == metaagent::NAME && ours {
                    self.local.relays.borrow_mut().insert(conn);
                }
            }
            Some("mcp_close") => {
                self.local.relays.borrow_mut().remove(&conn);
            }
            Some("mcp_late") => {
                let line = frame["line"].as_str().unwrap_or_default();
                let id = serde_json::from_str::<Value>(line)
                    .map(|v| v["id"].clone())
                    .unwrap_or_default();
                if let Some(what) = self
                    .local
                    .running
                    .borrow_mut()
                    .remove(&format!("{conn}/{id}"))
                {
                    self.ran_late(what, line);
                }
            }
            Some("mcp") if self.local.relays.borrow().contains(&conn) => {
                let line = frame["line"].as_str().unwrap_or_default();
                match metaagent::rpc(line) {
                    Rpc::Nothing => {}
                    Rpc::Answer(answer) => self.answer(host, conn, answer, None),
                    Rpc::Call { id, name, args } => {
                        let key = format!("{conn}/{id}");
                        self.local
                            .running
                            .borrow_mut()
                            .insert(key.clone(), format!("{name} {args}"));
                        let (run, host) = (self.clone(), host.to_owned());
                        spawn_local(async move {
                            let called = run.tools().call(&name, &args).await;
                            let answer = metaagent::answered(&id, &called.text, called.error);
                            run.chat.try_update(|c| c.called(&name, &args, called));
                            run.save();
                            run.answer(&host, conn, answer, Some(key));
                        });
                    }
                }
            }
            _ => {}
        }
    }

    /// A line sent back to Meta's tools' relay; a call's that can't go (its host gone meanwhile, which failed it
    /// to Meta) is said with the next message.
    fn answer(&self, host: &str, conn: i64, line: String, call: Option<String>) {
        let client = self.network.client(host);
        let run = self.clone();
        spawn_local(async move {
            let sent = match client {
                Some(client) => client
                    .notify(json!({"op": "mcp", "conn": conn, "line": line}))
                    .await
                    .is_ok(),
                None => false,
            };
            if let Some(key) = call
                && let Some(what) = run.local.running.borrow_mut().remove(&key)
                && !sent
            {
                run.ran_late(what, &line);
            }
        });
    }

    fn ran_late(&self, what: String, line: &str) {
        let said = serde_json::from_str::<Value>(line)
            .ok()
            .and_then(|v| {
                v["result"]["content"][0]["text"]
                    .as_str()
                    .map(str::to_owned)
            })
            .unwrap_or_default();
        let said: String = said.chars().take(300).collect();
        self.chat
            .try_update(|c| c.late.push(format!("{what}: {said}")));
        self.save();
    }
}

/// What's said of actions that couldn't be undone (each "action: why") or done again.
fn failed_said(failed: &[String], undo: bool) -> Vec<String> {
    if failed.is_empty() {
        return Vec::new();
    }
    if undo {
        return vec![say(
            "meta_actions.couldnt_undo",
            &[("failed", failed.join("; ").into())],
        )];
    }
    failed
        .iter()
        .map(|f| {
            let (action, why) = f.split_once(": ").unwrap_or((f, ""));
            say(
                "meta_actions.couldnt_redo",
                &[("action", action.into()), ("why", why.into())],
            )
        })
        .collect()
}

/// The window's Meta.
pub fn meta() -> MetaRun {
    expect_context::<MetaRun>()
}
