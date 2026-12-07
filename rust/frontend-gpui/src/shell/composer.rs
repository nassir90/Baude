//! The composer for GPUI (composerview.Composer, windowproc's keys and sending, windowdrafts): the box (editor.rs),
//! its / and @ lists, what's attached, the queue under the conversation, each chat's draft (kept here and on its
//! host), and Enter's send by client-core's route. What it does is client-core's composer; this wires and draws it.

use std::{collections::HashMap, path::PathBuf, time::Duration};

use client_core::{
    chat::{ChatAsked, ChatSetting},
    composer::{
        Drafts, Route, Situation,
        attach::{self, Attachment, Kind},
        boxed::{self, BoxState, Completion, QueueAct},
        draft::{BoxDraft, Do, DraftBox},
        queue,
        route, slash,
        text,
    },
    copy::say,
    header::{self, Header, Pick},
    state::HostItem,
    status::{self, Status},
    wire::types::SessionState,
};
use gpui::{App, AppContext, Context, Entity, ExternalPaths, Focusable, KeyDownEvent, PathPromptOptions, Window};
use serde_json::{Value, json};

use super::{
    Shell,
    editor::{Editor, EditorEvent},
};

/// The composer's state, kept by the window.
pub(super) struct Composer {
    pub editor: Entity<Editor>,
    pub state: BoxState,
    pub draft: BoxDraft,
    pub drafts: Drafts,
    /// The open / or @ list, and its picked row.
    pub list: Option<(Completion, Option<usize>)>,
    /// What the chat's agent was asked (initialize, settings, usage), by chat.
    pub asked: HashMap<HostItem, ChatAsked>,
    /// A model picked mid-turn, asked for as the turn ends.
    pub pending_model: Option<String>,
    /// The mode last picked, till its agent answers (mode_answered).
    pub mode_ask: Option<client_core::model_menus::ModeAsk>,
    /// The @ list's catalogue asked of the box's host (none yet: asked once it's reachable, refresh_box).
    pub catalogue_asked: bool,
    pub windows: HashMap<String, u64>,
    /// The transcript's length when last heard from, and when.
    heard: (usize, std::time::Instant),
    pub status: Status,
    pub header: Header,
    busy: bool,
    /// What refresh_box last saw (the chat and its host alive; its draft; its queue).
    seen_alive: Option<(HostItem, bool)>,
    seen_draft: Option<String>,
    seen_queue: Option<String>,
    /// The side questions asked with /btw, for the side panel's page.
    dots_timer: bool,
}

impl Composer {
    pub fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        // (no placeholder: Python's box has none)
        let editor = cx.new(Editor::new);
        cx.subscribe_in(&editor, window, |this, _, event, window, cx| {
            this.on_editor(event, window, cx);
        })
        .detach();
        Self {
            editor,
            state: BoxState::default(),
            draft: BoxDraft::new("session"),
            drafts: Drafts::load(Drafts::default_path()),
            list: None,
            asked: HashMap::new(),
            pending_model: None,
            mode_ask: None,
            catalogue_asked: false,
            windows: HashMap::new(),
            heard: (0, std::time::Instant::now()),
            status: Status::empty(),
            header: Header::default(),
            busy: false,
            seen_alive: None,
            seen_draft: None,
            seen_queue: None,
            dots_timer: false,
        }
    }
}

/// The box as the draft machine reads and writes it.
struct GBox<'a> {
    editor: &'a Entity<Editor>,
    cx: &'a mut App,
}

impl DraftBox for GBox<'_> {
    fn read(&self) -> String {
        text::to_markdown(&self.editor.read(self.cx).content)
    }
    fn text(&self) -> String {
        self.editor.read(self.cx).content.clone()
    }
    fn caret(&self) -> (usize, usize) {
        self.editor.read(self.cx).selection()
    }
    fn put(&mut self, value: &str, caret: Option<(usize, usize)>) {
        self.editor.update(self.cx, |e, cx| e.put(value, caret, cx));
    }
}

fn uuid() -> String {
    client_core::composer::new_id()
}

impl Shell {
    /// What's in the box, as it's shown.
    pub(super) fn box_text(&self, cx: &App) -> String {
        self.composer.editor.read(cx).content.clone()
    }

    /// What's in the box as markdown (its bullets back to -).
    fn box_markdown(&self, cx: &App) -> String {
        text::to_markdown(&self.box_text(cx))
    }

    /// Text put in the box by the app, not typed.
    pub(super) fn put_box(&mut self, value: &str, caret: Option<(usize, usize)>, cx: &mut Context<Self>) {
        self.composer.editor.update(cx, |e, cx| e.put(value, caret, cx));
    }

    pub(super) fn focus_box(&self, window: &mut Window, cx: &mut Context<Self>) {
        let focus = self.composer.editor.read(cx).focus_handle(cx);
        window.focus(&focus);
    }

    fn on_editor(&mut self, event: &EditorEvent, _window: &mut Window, cx: &mut Context<Self>) {
        match event {
            EditorEvent::Inserted(inserted, at) => {
                let content = self.box_text(cx);
                self.composer.state.inserted(inserted, *at, &content);
            }
            EditorEvent::Typed => {
                let send = self.composer.state.send_id.take();
                let dos = self.composer.draft.typed(
                    send.as_deref(),
                    &mut GBox {
                        editor: &self.composer.editor,
                        cx,
                    },
                );
                self.run_box(dos, cx);
                self.complete(cx);
                if self.view.selected_chat.is_none() {
                    self.refresh(cx);
                }
            }
            EditorEvent::Moved => self.complete(cx),
            EditorEvent::PastedImage(bytes, _) => match Attachment::pasted(bytes) {
                Ok(att) => {
                    self.composer.state.atts.push(att);
                    if self.view.selected_chat.is_none() {
                        self.refresh(cx);
                    }
                }
                Err(error) => self.failure = Some(error),
            },
        }
        cx.notify();
    }

    /// What the draft machine asked for, done: saves sent, timers set.
    fn run_box(&mut self, dos: Vec<Do>, cx: &mut Context<Self>) {
        for action in dos {
            match action {
                Do::Timer { id, ms } => {
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(Duration::from_millis(ms)).await;
                        let _ = weak.update(cx, |this, cx| {
                            let dos = this.composer.draft.fire(
                                id,
                                &mut GBox {
                                    editor: &this.composer.editor,
                                    cx,
                                },
                            );
                            this.run_box(dos, cx);
                        });
                    })
                    .detach();
                }
                Do::Save { message, ticket } => {
                    let Some(client) = self.box_client() else { continue };
                    let task = self.runtime.spawn(async move { client.reply(message).await });
                    cx.spawn(async move |weak, cx| {
                        let reply = match task.await {
                            Ok(Ok(reply)) => reply,
                            _ => Value::Null,
                        };
                        let _ = weak.update(cx, |this, cx| {
                            let (_left, dos) = this.composer.draft.saved(
                                ticket,
                                &reply,
                                &mut GBox {
                                    editor: &this.composer.editor,
                                    cx,
                                },
                            );
                            this.run_box(dos, cx);
                        });
                    })
                    .detach();
                }
            }
        }
    }

    /// The open chat's host (where its draft's saved, its queue kept), else the host a new chat goes to.
    fn box_client(&self) -> Option<client_core::connection::Client> {
        let host = self
            .view
            .selected_chat
            .as_ref()
            .map(|c| c.host.clone())
            .filter(|h| !h.is_empty())
            .or_else(|| self.host_for_new())?;
        self.network.client(&host)
    }

    /// The / and @ lists as the text and caret now are.
    fn complete(&mut self, cx: &mut Context<Self>) {
        let editor = self.composer.editor.read(cx);
        let (content, caret) = (editor.content.clone(), editor.caret());
        let found = self.composer.state.complete(&content, caret, boxed::now());
        self.composer.list = found.map(|c| {
            let first = c.first;
            (c, first)
        });
    }

    /// Row i of the open list picked: what it puts in for its word.
    pub(super) fn pick_from_list(&mut self, i: usize, cx: &mut Context<Self>) {
        let Some((completion, _)) = self.composer.list.take() else { return };
        let editor = self.composer.editor.read(cx);
        let (content, caret) = (editor.content.clone(), editor.caret());
        if let Some(change) = self
            .composer
            .state
            .pick(completion.kind, i, &content, caret, boxed::now())
        {
            self.composer.editor.update(cx, |e, cx| e.apply(&change, cx));
        }
        cx.notify();
    }

    /// A key in the box, before the box has it (windowproc.on_key): the open list's ↑↓ Tab Enter Esc,
    /// Ctrl/⌘+Enter's send, Escape's revert called off or turn stopped.
    pub(super) fn box_key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let k = &event.keystroke;
        let m = &k.modifiers;
        let taken = 'key: {
            if let Some((completion, picked)) = &mut self.composer.list {
                let n = completion.rows.len();
                match k.key.as_str() {
                    "up" | "down" if n > 0 => {
                        let step: isize = if k.key == "up" { -1 } else { 1 };
                        let at = picked.map_or(0, |p| (p as isize + step).rem_euclid(n as isize) as usize);
                        *picked = Some(at);
                        self.composer.state.ref_moved = true;
                        break 'key true;
                    }
                    "escape" => {
                        self.composer.list = None;
                        self.composer.state.close_lists();
                        break 'key true;
                    }
                    "tab" => {
                        if let Some(i) = *picked {
                            self.pick_from_list(i, cx);
                        }
                        break 'key true;
                    }
                    "enter" if !m.control && !m.platform => {
                        let kind = completion.kind;
                        if let Some(i) = *picked
                            && self.composer.state.enter_picks(kind)
                        {
                            self.pick_from_list(i, cx);
                            break 'key true;
                        }
                    }
                    _ => {}
                }
            }
            match k.key.as_str() {
                "enter" if client_core::composer::sends(m.control, m.platform) => {
                    self.send_now(window, cx);
                    true
                }
                "escape" => {
                    if self.cancel_revert(window, cx) {
                        true
                    } else if self.composer.busy {
                        self.setting(ChatSetting::Interrupt, cx);
                        true
                    } else {
                        false
                    }
                }
                _ => false,
            }
        };
        if taken {
            cx.stop_propagation();
            cx.notify();
        }
    }

    /// Enter's send (on_send): a send id for the emptying, so the host's draft empties with it.
    pub(super) fn send_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.composer.list = None;
        self.composer.state.send_id = Some(uuid());
        self.send(window, cx);
        self.composer.state.send_id = None;
    }

    /// The box emptied after a send: its text, what's attached.
    fn empty_box(&mut self, cx: &mut Context<Self>) {
        self.put_box("", None, cx);
        self.composer.state.atts.clear();
        // (told as typed: the draft machine's save empties its host's)
        let send = self.composer.state.send_id.take();
        let dos = self.composer.draft.typed(
            send.as_deref(),
            &mut GBox {
                editor: &self.composer.editor,
                cx,
            },
        );
        self.run_box(dos, cx);
    }

    /// What's written, done by client-core's route (on_send): sent, queued, a new chat, a side question, sign in or
    /// out, or the turn stopped.
    pub(super) fn send(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.pending {
            return;
        }
        let typed = self.box_markdown(cx);
        // (replying to an ask in the chat: what's written goes to it, the Inbox's way)
        if self.send_reply(&typed, cx) {
            return;
        }
        let source = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        let attached = !self.composer.state.atts.is_empty();
        // (a send that makes the tentative revert: the chat rewound first, then what's in the box sent; another's
        // message reverted with the box empty sends nothing)
        let sends = !typed.trim().is_empty() || attached;
        if self.commit_revert(&typed, attached, cx, move |this, cx| {
            if sends {
                this.send_after_revert(cx);
            }
        }) {
            return;
        }
        let out = self.current().is_some_and(|c| {
            c.account_disabled == Some(true) || c.account_exhausted == Some(true)
        });
        let situation = Situation {
            busy: self.composer.busy,
            gated: !self.composer.state.gates.is_empty(),
            subscription_out: out,
            attached,
        };
        self.route_send_now(route(&typed, situation), typed, source, cx);
    }

    /// The send a revert waited on, once the chat's rewound.
    fn send_after_revert(&mut self, cx: &mut Context<Self>) {
        let typed = self.box_markdown(cx);
        let source = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        if let Some(item) = source {
            let atts = std::mem::take(&mut self.composer.state.atts);
            self.empty_box(cx);
            self.send_to(item, typed, atts, uuid(), cx);
        }
    }

    fn route_send_now(
        &mut self,
        route: Route,
        typed: String,
        source: Option<HostItem>,
        cx: &mut Context<Self>,
    ) {
        match route {
            Route::Nothing => {}
            Route::Interrupt => self.setting(ChatSetting::Interrupt, cx),
            Route::New => {
                self.empty_box(cx);
                self.start(self.cwd.clone(), String::new(), Vec::new(), cx);
            }
            Route::Cd(path) => {
                self.empty_box(cx);
                let home = self.home.clone().unwrap_or_default();
                let folder = match path.strip_prefix('~') {
                    Some(rest) => format!("{home}{rest}"),
                    None => path,
                };
                self.start(Some(folder), String::new(), Vec::new(), cx);
            }
            Route::Btw(question) => {
                // (a side question: asked in the side panel's Side questions page, the chat's turn left alone)
                self.empty_box(cx);
                if super::side_panel::lists::chat_item(self).is_some() {
                    super::side_panel::side_questions::ask(self, &question, cx);
                    self.show_page(client_core::side_panel::Page::SideQuestions, cx);
                }
            }
            Route::Login(args) => {
                // (claude auth login on the chat's host, for the chat: its card drawn from what its host says)
                self.empty_box(cx);
                if let Some(client) = self.box_client() {
                    let mut message = json!({"op": "login", "args": args});
                    if let Some(item) = &source {
                        message["session"] = item.id.clone().into();
                    }
                    self.runtime.spawn(async move {
                        let _ = client.request(message).await;
                    });
                }
            }
            Route::Logout => {
                self.empty_box(cx);
                let host = source.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
                let elsewhere = host.as_ref().is_some_and(|h| self.frame.local.as_ref() != Some(h));
                if elsewhere {
                    let name = host
                        .and_then(|h| self.frame.hosts.iter().find(|r| r.key == h).map(|r| r.label.clone()))
                        .unwrap_or_default();
                    self.app_note(say("sign_in.signs_out_there", &[("host", name.into())]), cx);
                } else {
                    self.app_note(say("chat_notes.signing_out", &[]), cx);
                    let task = self.runtime.spawn(client_core::composer::sign_out());
                    cx.spawn(async move |weak, cx| {
                        if let Ok(said) = task.await {
                            let _ = weak.update(cx, |this, cx| this.app_note(said, cx));
                        }
                    })
                    .detach();
                }
            }
            Route::Queue => {
                let atts = std::mem::take(&mut self.composer.state.atts);
                let op = self.composer.state.queue.add(&typed, atts, source.is_some());
                self.empty_box(cx);
                if let (Some(item), Some(op), Some(client)) = (source, op, self.box_client()) {
                    let id = op["add"]["id"].as_str().unwrap_or_default().to_owned();
                    let task = self.runtime.spawn(async move { client.queue_op(&item.id, op).await });
                    cx.spawn(async move |weak, cx| {
                        let reply = task.await.ok().and_then(Result::ok).unwrap_or(Value::Null);
                        let _ = weak.update(cx, |this, cx| {
                            if reply["op"] == "queue" {
                                this.composer.state.queue.added(&id, &reply["queue"]);
                            } else {
                                this.composer.state.queue.add_refused(&id);
                            }
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            Route::Send(message) => {
                self.telemetry_turn_sent(cx);
                let atts = std::mem::take(&mut self.composer.state.atts);
                match source {
                    Some(item) => {
                        // (the first message to a chat only viewed: "— Resumed —" in it, windowremote.begin_resume)
                        let running = self
                            .current()
                            .is_some_and(|c| c.state.is_some_and(|s| s != SessionState::Stopped));
                        let shown = !self.history.items.is_empty();
                        if let Some(note) = client_core::transcript::resume_note(None, shown, running) {
                            self.app_note(note, cx);
                        }
                        self.empty_box(cx);
                        self.send_to(item, message, atts, uuid(), cx);
                    }
                    None => {
                        self.empty_box(cx);
                        self.start(self.cwd.clone(), message, atts, cx);
                    }
                }
            }
        }
        cx.notify();
    }

    /// A message sent to a chat (its attachments as content blocks, said: its uuid); put back in the box if its host
    /// won't take it.
    pub(super) fn send_to(
        &mut self,
        item: HostItem,
        message: String,
        atts: Vec<Attachment>,
        said: String,
        cx: &mut Context<Self>,
    ) {
        let Some(client) = self.network.client(&item.host) else {
            return;
        };
        let (id, t, a) = (item.id.clone(), message.clone(), atts.clone());
        let task = self
            .runtime
            .spawn(async move { client.send_message(&id, &t, &a, &said).await });
        cx.spawn(async move |weak, cx| {
            let reply = task.await;
            let _ = weak.update(cx, |this, cx| {
                let refused = !matches!(&reply, Ok(Ok(r)) if r["op"] != "error");
                if refused && this.view.selected_chat.as_ref() == Some(&item) {
                    if this.box_text(cx).trim().is_empty() {
                        this.put_box(&message, None, cx);
                    }
                    this.composer.state.atts.extend(atts);
                    if let Ok(Ok(r)) = &reply {
                        this.failure = r["error"].as_str().map(str::to_owned);
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// A new chat on the host picked beside New session, in cwd (None: the host's home), started with message (none:
    /// a draft) and attached as it starts; what was attached goes as its next message.
    pub(super) fn start(
        &mut self,
        cwd: Option<String>,
        message: String,
        atts: Vec<Attachment>,
        cx: &mut Context<Self>,
    ) {
        if self.pending {
            return;
        }
        let Some(host) = self.host_for_new() else {
            return;
        };
        let Some(client) = self.network.client(&host) else {
            return;
        };
        // (this machine's own host process: the agent gets this window's environment)
        let mine = self
            .network
            .read(|app| app.hosts.remotes.get(&host).is_some_and(|r| r.mine()));
        self.pending = true;
        self.failure = None;
        let draft = self.agent_draft.clone();
        let cwd = draft
            .as_ref()
            .and_then(|d| d.cwd.clone())
            .or(cwd);
        if let Some(cwd) = &cwd {
            self.cwd = Some(cwd.clone());
        }
        let mut options = self.draft_options.clone();
        if let Some(d) = &draft {
            options.spawned_by = Some(d.parent.clone());
            options.bot_of = d.bot_of.clone();
            options.group = d.group.clone();
        }
        // (keep first message visible in transcript while new session opens: P582)
        if !message.trim().is_empty() && self.view.selected_chat.is_none() {
            let mut h = client_core::transcript::History::default();
            h.items.push(client_core::transcript::Item::User(
                client_core::transcript::Turn {
                    text: message.clone(),
                    attachments: Vec::new(),
                    uuid: None,
                    sender: None,
                    outgoing: false,
                    not_sent: None,
                },
            ));
            self.history = std::rc::Rc::new(h);
            self.rows = std::rc::Rc::new(self.history.rows());
            self.drawn_rows.clear();
            self.list.reset(self.rows.len());
            cx.notify();
        }
        let task = self.runtime.spawn(async move {
            let session = client
                .start_chat(cwd.as_deref(), &options, &message, Some(true), mine)
                .await?;
            client.read_chat(&session.id).await?;
            let asked = ChatAsked::ask(&client, &session.id).await?;
            Ok::<_, client_core::connection::Error>((session, asked))
        });
        cx.spawn(async move |weak, cx| {
            let result = task.await;
            let _ = weak.update(cx, |this, cx| {
                this.pending = false;
                this.agent_draft = None;
                match result {
                    Ok(Ok((session, asked))) => {
                        this.composer.drafts.forget("");
                        let _ = this.composer.drafts.save();
                        let chat = HostItem { host, id: session.id };
                        this.composer.asked.insert(chat.clone(), asked);
                        this.attached = Some(chat.clone());
                        let still_here = this.view.selected_chat.is_none();
                        if still_here {
                            let newer = this.box_text(cx);
                            this.show_chat(chat.clone(), cx);
                            this.put_box(&newer, None, cx);
                            if !atts.is_empty() {
                                this.send_to(chat, String::new(), atts, uuid(), cx);
                            }
                        }
                    }
                    Ok(Err(error)) => this.failure = Some(error.to_string()),
                    Err(error) => this.failure = Some(error.to_string()),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// The open chat's draft kept as it's left (WindowDrafts.keep_draft): its text, caret, attachments, queue.
    pub(super) fn save_draft(&mut self, cx: &mut Context<Self>) {
        let item = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        let editor = self.composer.editor.read(cx);
        let (content, caret) = (editor.content.clone(), editor.selection());
        let kept = self.composer.state.keep(&mut self.composer.draft, content, caret);
        let key = boxed::draft_key(item.as_ref().map(|i| (i.host.as_str(), i.id.as_str())));
        self.composer.drafts.forget(&key);
        self.composer.drafts.keep(&key, kept, item.is_some());
        let _ = self.composer.drafts.save();
        self.composer.list = None;
    }

    /// A chat's kept draft put in the box as it's shown, then its host's (open_host_draft); its queue, its @ list's
    /// catalogue, its / commands.
    pub(super) fn load_draft(&mut self, cx: &mut Context<Self>) {
        self.composer.catalogue_asked = false;
        let item = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        let key = boxed::draft_key(item.as_ref().map(|i| (i.host.as_str(), i.id.as_str())));
        let kept = self.composer.drafts.get(&key).cloned().unwrap_or_default();
        self.put_box(&kept.text, kept.caret, cx);
        self.composer.state.load(&kept);
        let (alive, d, q, commands) = self.network.read(|app| {
            let Some(item) = &item else {
                return (false, None, None, Vec::new());
            };
            let remote = app.hosts.remotes.get(&item.host);
            (
                remote.is_some_and(|r| r.alive()),
                remote
                    .and_then(|r| r.chat_drafts.get(&item.id).cloned().flatten())
                    .and_then(|d| serde_json::to_value(d).ok()),
                remote
                    .and_then(|r| r.queues.get(&item.id).cloned().flatten())
                    .and_then(|q| serde_json::to_value(q).ok()),
                app.session(item)
                    .and_then(|c| serde_json::to_value(c).ok())
                    .and_then(|v| v["slash_commands"].as_array().cloned())
                    .unwrap_or_default(),
            )
        });
        let dos = self.composer.draft.open(
            item.as_ref().map(|i| i.id.as_str()),
            alive,
            d.as_ref(),
            kept.dirty,
            kept.epoch,
            &kept.base,
            &mut GBox {
                editor: &self.composer.editor,
                cx,
            },
        );
        self.run_box(dos, cx);
        if let Some(q) = &q {
            self.composer.state.queue.host_in(q);
        }
        if !kept.dirty {
            self.composer.drafts.forget(&key);
        }
        self.composer.state.commands = slash::commands(&commands);
        self.composer.seen_alive = item.clone().map(|i| (i, alive));
        self.composer.seen_draft = d.map(|d| d.to_string());
        self.composer.seen_queue = q.map(|q| q.to_string());
        self.fetch_catalogue(cx);
    }

    /// The @ list's catalogue for the chat's folder fetched from its host (catalogue): asked again while it's busy
    /// finding, so the list fills in.
    fn fetch_catalogue(&mut self, cx: &mut Context<Self>) {
        let Some(client) = self.box_client() else { return };
        self.composer.catalogue_asked = true;
        let cwd = self
            .current()
            .and_then(|c| c.cwd.clone().flatten())
            .or(self.cwd.clone())
            .unwrap_or_default();
        let host = self
            .view
            .selected_chat
            .as_ref()
            .map(|c| c.host.clone())
            .or_else(|| self.host_for_new());
        let task = self.runtime.spawn(async move { client.catalogue(&cwd, false).await });
        cx.spawn(async move |weak, cx| {
            // (a host that didn't answer: its chats still listed)
            let reply = match task.await {
                Ok(Ok(reply)) => reply,
                _ => serde_json::Value::Null,
            };
            let busy = reply["busy"] == true;
            let again = weak
                .update(cx, |this, cx| {
                    // (every host's chats, then the folder's names: MetaNames)
                    let state = &mut this.composer.state;
                    let disk = std::rc::Rc::clone(&this.disk);
                    this.network.read(|app| state.names_from(app, &disk, reply, host));
                    this.complete(cx);
                    cx.notify();
                })
                .is_ok();
            if busy && again {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = weak.update(cx, |this, cx| this.fetch_catalogue(cx));
            }
        })
        .detach();
    }

    /// The box kept with its chat's host as the network changes (windowdrafts): reattached as its host comes back,
    /// another head's draft and queue taken in, a turn's end sending what's queued here.
    pub(super) fn refresh_box(&mut self, cx: &mut Context<Self>) {
        // (the @ list's catalogue, if its host wasn't reachable yet when the chat was opened)
        if !self.composer.catalogue_asked {
            self.fetch_catalogue(cx);
        }
        // (the @ list's chats made again once the hosts have listed theirs)
        let state = &mut self.composer.state;
        let disk = std::rc::Rc::clone(&self.disk);
        if self.network.read(|app| state.names_again(app, &disk)) {
            self.complete(cx);
        }
        let Some(item) = self.view.selected_chat.clone().filter(|c| !c.host.is_empty()) else {
            return;
        };
        let (alive, d, q) = self.network.read(|app| {
            let remote = app.hosts.remotes.get(&item.host);
            (
                remote.is_some_and(|r| r.alive()),
                remote
                    .and_then(|r| r.chat_drafts.get(&item.id).cloned().flatten())
                    .and_then(|d| serde_json::to_value(d).ok()),
                remote
                    .and_then(|r| r.queues.get(&item.id).cloned().flatten())
                    .and_then(|q| serde_json::to_value(q).ok()),
            )
        });
        if self.composer.seen_alive != Some((item.clone(), alive)) {
            self.composer.seen_alive = Some((item.clone(), alive));
            let dos = self.composer.draft.reattached(
                alive,
                d.as_ref(),
                &mut GBox {
                    editor: &self.composer.editor,
                    cx,
                },
            );
            self.run_box(dos, cx);
            self.composer.state.gate("host", !alive);
        }
        if let Some(d) = &d
            && self.composer.seen_draft.as_deref() != Some(&d.to_string())
        {
            self.composer.seen_draft = Some(d.to_string());
            let dos = self.composer.draft.came(
                d,
                &mut GBox {
                    editor: &self.composer.editor,
                    cx,
                },
            );
            self.run_box(dos, cx);
        }
        if let Some(q) = &q
            && self.composer.seen_queue.as_deref() != Some(&q.to_string())
        {
            self.composer.seen_queue = Some(q.to_string());
            self.composer.state.queue.host_in(q);
        }
        // (the turn's over and messages are queued here that its host doesn't keep: sent as one, take_due)
        if !self.composer.busy && !self.pending {
            let due = self.composer.state.queue.take_due();
            if !due.is_empty() {
                let (message, atts, said) = queue::joined(&due);
                self.send_to(item, message, atts, said, cx);
            }
        }
    }

    /// A queued message's button (QueuedTurn's ✕ ↑ ↺).
    pub(super) fn queue_act(&mut self, id: &str, act: QueueAct, cx: &mut Context<Self>) {
        let item = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        let content = self.box_text(cx);
        let did = self.composer.state.queue_act(id, act, &content, item.is_some());
        if let (Some(op), Some(item), Some(client)) = (did.op, &item, self.box_client()) {
            let id = item.id.clone();
            self.runtime.spawn(async move {
                let _ = client.queue_op(&id, op).await;
            });
        }
        if let Some((value, caret, atts)) = did.put {
            self.put_box(&value, Some((caret, caret)), cx);
            self.composer.state.atts.extend(atts);
            let dos = self.composer.draft.typed(
                None,
                &mut GBox {
                    editor: &self.composer.editor,
                    cx,
                },
            );
            self.run_box(dos, cx);
        }
        if did.interrupt {
            self.setting(ChatSetting::Interrupt, cx);
        }
        if let (Some((message, atts, said)), Some(item)) = (did.send, item) {
            self.send_to(item, message, atts, said, cx);
        }
        cx.notify();
    }

    /// The attach button's file dialog (AttachTray.pick).
    pub(super) fn attach_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let paths = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: Some(say("attachments.attach_tip", &[]).into()),
        });
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Ok(Some(paths))) = paths.await {
                let _ = weak.update(cx, |this, cx| this.attach_paths(paths, cx));
            }
        })
        .detach();
    }

    /// Files dropped on the window (on_drop): attached.
    pub(super) fn dropped(&mut self, paths: &ExternalPaths, cx: &mut Context<Self>) {
        self.attach_paths(paths.paths().to_vec(), cx);
    }

    fn attach_paths(&mut self, paths: Vec<PathBuf>, cx: &mut Context<Self>) {
        for path in paths {
            self.composer.state.atts.push(Attachment::from_path(&path));
        }
        cx.notify();
    }

    pub(super) fn drop_attachment(&mut self, i: usize, cx: &mut Context<Self>) {
        if i < self.composer.state.atts.len() {
            self.composer.state.atts.remove(i);
        }
        cx.notify();
    }

    /// A quiet line the app adds to the open chat (a model, effort or mode taken; a resume), kept in its history.
    pub(super) fn app_note(&mut self, note: String, cx: &mut Context<Self>) {
        std::rc::Rc::make_mut(&mut self.history).app_note(note);
        self.retake_rows();
        cx.notify();
    }

    /// The header's pickers and the status bar read again (update_status, the header's sync).
    pub(super) fn refresh_composer(&mut self, cx: &mut Context<Self>) {
        let item = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
        let host = item.as_ref().map(|c| c.host.clone()).or_else(|| self.host_for_new());
        let asked = item.as_ref().and_then(|i| self.composer.asked.get(i).cloned());
        if self.composer.heard.0 != self.history.items.len() {
            self.composer.heard = (self.history.items.len(), std::time::Instant::now());
        }
        let since = self.composer.heard.1.elapsed().as_secs_f64();
        let cwd = self.cwd.clone().unwrap_or_default();
        let options = self.draft_options.clone();
        let pending = self.composer.pending_model.clone();
        let history = std::rc::Rc::clone(&self.history);
        let windows = &mut self.composer.windows;
        let (status, busy, header) = self.network.read(|app| {
            let said = asked
                .zip(item.as_ref())
                .map(|(asked, item)| asked.read(app, item))
                .unwrap_or_default();
            let header = header::read(app, item.as_ref(), host.as_deref(), &said, &options, pending.as_deref());
            let (status, busy) = status::read(
                app,
                status::Facts {
                    item: item.as_ref(),
                    host: host.as_deref(),
                    usage: said.usage.clone(),
                    history: &history,
                    windows,
                    since,
                    cwd: &cwd,
                },
            );
            let commands = header::chat_commands(app, host.as_deref(), &said);
            if !commands.is_empty() {
                let commands = slash::commands(&commands);
                if self.composer.state.commands != commands {
                    self.composer.state.commands = commands;
                }
            }
            (status, busy, header)
        });
        let ended = std::mem::replace(&mut self.composer.busy, busy) && !busy;
        self.composer.state.busy = busy;
        // (past the window, and no turn: Context Exhausted over the box, sending gated)
        self.composer.state.gate("context", status.meter.over && !busy);
        self.composer.state.gate("pending", self.pending || host.is_none());
        self.composer.status = status;
        self.composer.header = header;
        if self.composer.mode_ask.is_some() && self.mode_answered(cx) {
            return self.refresh_composer(cx);
        }
        if ended {
            self.ask_usage(cx);
            if let Some(value) = self.composer.pending_model.take() {
                self.setting(ChatSetting::Model(value), cx);
            }
        }
        if busy && self.composer.status.dots != client_core::model_menus::Dots::None && !self.composer.dots_timer {
            // (looked at again each second while there's a turn: sync_dots)
            self.composer.dots_timer = true;
            cx.spawn(async move |weak, cx| {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let _ = weak.update(cx, |this, cx| {
                    this.composer.dots_timer = false;
                    this.refresh_composer(cx);
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// The agent's answer to the mode last picked, once given (true): its note, and on a refusal the picker back on the
    /// mode it's still in, unless another's been picked since (windowdrafts.mode_taken / mode_refused).
    fn mode_answered(&mut self, cx: &mut Context<Self>) -> bool {
        use client_core::model_menus::ModeAnswer;
        let Some(ask) = self.composer.mode_ask.clone() else { return false };
        let modes = &self.composer.header.modes;
        let Some(answer) = self.network.read(|app| ask.answer(app, modes)) else { return false };
        self.composer.mode_ask = None;
        let note = match answer {
            ModeAnswer::Taken(note) => note,
            ModeAnswer::Refused { note, back } => {
                if let Some(back) = back.filter(|_| self.draft_options.mode.as_deref() == Some(&ask.value)) {
                    self.draft_options.apply(ChatSetting::Mode(back));
                }
                note
            }
        };
        self.app_note(note, cx);
        true
    }

    /// What the chat's context holds now, asked of its agent after a turn (windowproc.refresh_context).
    fn ask_usage(&mut self, cx: &mut Context<Self>) {
        let Some(item) = self.view.selected_chat.clone() else { return };
        let Some(client) = self.network.client(&item.host) else { return };
        let id = item.id.clone();
        let task = self
            .runtime
            .spawn(async move { client.control(&id, json!({"subtype": "get_context_usage"})).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Ok(request)) = task.await {
                let _ = weak.update(cx, |this, _| {
                    if let Some(asked) = this.composer.asked.get_mut(&item) {
                        asked.usage = request;
                    }
                });
            }
        })
        .detach();
    }

    /// What the chat's agent is asked once it's attached: its models, settings, context (ChatAsked).
    /// reads_only: its attach said this head may only read it.
    pub(super) fn ask_chat(&mut self, chat: HostItem, reads_only: bool, cx: &mut Context<Self>) {
        if self.composer.asked.contains_key(&chat) {
            return;
        }
        let Some(client) = self.network.client(&chat.host) else { return };
        let id = chat.id.clone();
        let task = self.runtime.spawn(async move { ChatAsked::ask(&client, &id).await });
        cx.spawn(async move |weak, cx| {
            if let Ok(Ok(asked)) = task.await {
                let _ = weak.update(cx, |this, cx| {
                    this.composer.asked.insert(chat, ChatAsked { reads_only, ..asked });
                    this.refresh_composer(cx);
                    cx.notify();
                });
            }
        })
        .detach();
    }

    /// A header picker's pick, done (client_core::header::pick).
    pub(super) fn pick(&mut self, pick: Pick, cx: &mut Context<Self>) {
        self.menu = None;
        let was = self
            .current()
            .and_then(|c| c.model.clone().flatten())
            .or(self.draft_options.model.clone());
        let listed = self.listed_models(cx);
        let picked = header::pick(pick, was.as_deref(), self.composer.busy, &listed);
        if let Some(value) = picked.after_turn {
            self.composer.pending_model = Some(value);
        }
        if let Some(setting) = picked.setting {
            self.setting(setting, cx);
        }
        if let Some(note) = picked.note {
            self.app_note(note, cx);
        }
        self.refresh_composer(cx);
        cx.notify();
    }

    fn listed_models(&self, _cx: &App) -> Vec<Value> {
        let Some(item) = self.view.selected_chat.clone() else { return Vec::new() };
        let Some(asked) = self.composer.asked.get(&item).cloned() else { return Vec::new() };
        self.network.read(|app| asked.read(app, &item).models)
    }

    /// The composer's scenes for the shots (tests/rust_shots_composer.py: the same text and files).
    pub(super) fn composer_scene(&mut self, name: &str, cx: &mut Context<Self>) {
        use client_core::composer::scenes;
        let window = self.window;
        let focus = self.composer.editor.read(cx).focus_handle(cx);
        let _ = window.update(cx, |_, window, _| window.focus(&focus));
        match name {
            "typed" => self.put_box(scenes::TYPED, None, cx),
            "slash" | "mention" => {
                let typed = if name == "slash" { "/" } else { "@" };
                self.composer.state.inserted(typed, 0, "");
                self.put_box(typed, None, cx);
                self.complete(cx);
                eprintln!(
                    "scene {name}: {} commands, names {}, list {:?}, catalogue {:?}",
                    self.composer.state.commands.len(),
                    self.composer.state.space.as_ref().map_or(0, |s| s.items().len()),
                    self.composer.list.as_ref().map(|(c, _)| c.rows.len()),
                    self.composer.state.catalogue.as_ref().map(|(r, h, n)| (r.to_string().chars().take(200).collect::<String>(), h.clone(), *n)),
                );
            }
            "attached" => {
                let cwd = PathBuf::from(self.cwd.clone().unwrap_or_default());
                self.attach_paths(scenes::FILES.iter().map(|f| cwd.join(f)).collect(), cx);
            }
            "queued" => {
                let source = self.view.selected_chat.clone().filter(|c| !c.host.is_empty());
                self.put_box(scenes::QUEUED, None, cx);
                let typed = self.box_markdown(cx);
                self.route_send_now(Route::Queue, typed, source, cx);
            }
            "model" => self.menu = Some(super::Menu::Model),
            "effort" => self.menu = Some(super::Menu::Effort),
            "mode" => self.menu = Some(super::Menu::Mode),
            _ => {}
        }
        cx.notify();
    }
}

/// An attachment's chip as the strip shows it: a picture's thumbnail, else its file kind's icon and short name.
pub(super) fn chip_icon(att: &Attachment) -> &'static str {
    match att.kind {
        Kind::Pdf => "adwaita/x-office-document-symbolic.svg",
        _ => "adwaita/text-x-generic-symbolic.svg",
    }
}

pub(super) fn thumbnail(att: &Attachment) -> Option<std::sync::Arc<gpui::RenderImage>> {
    if att.kind != Kind::Image {
        return None;
    }
    let thumb = attach::thumbnail(att.data.as_deref()?, 56)?;
    Some(super::skin::render_image(thumb))
}
