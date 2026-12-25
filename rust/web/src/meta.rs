//! Meta for the web, as the window has it (the desktop's meta_page.rs): its conversation is an ordinary chat one of the
//! account's hosts runs (client-core's meta), its tools relayed to this page and answered here, what they change kept
//! in a journal to be kept or undone. Its page (metaview) and the one-line shell (metashell) are two views of it.

use std::{collections::BTreeMap, future::Future, pin::Pin, rc::Rc, sync::Arc, time::Duration};

use client_core::{
    access_rules::State as RuleState,
    chat::ChatSetting,
    copy::say,
    dots::{Dots, DotsClock},
    history::{ChatBlock, ChatHistory},
    host_filter::HostChoice,
    meta::{self, Journal, Link, LinkOut, PendingPrompt},
    meta_forms::Values,
    meta_settings, rt,
    state::{HostItem, Settings},
    wire::types::SessionState,
};
use futures_channel::oneshot;
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Value, json};

use crate::{app::Shell, bar::Bar, metaforms::MetaForm, settings::Saved};

/// What's in Meta's box, kept in the browser till it's sent.
const DRAFT: &str = "baude.view.meta";
/// Meta's tools the web hasn't got: it has no panes to lay out, no frames and no calls.
const DESKTOPS: [&str; 4] = ["layout", "set_layout", "frame", "voice"];

/// What a tool showed under Meta's reply (Env::show), till the next message.
#[derive(Clone, PartialEq)]
pub enum Shown {
    /// A setting's row, by its title.
    Setting(String),
    /// A capability's access rules, a row a host.
    Access { capability: String, hosts: Vec<HostChoice> },
    /// Chats to open, as rows.
    Chats(Vec<HostItem>),
    /// A button for the person to press, for what Meta doesn't do itself: open a host (its key), or move a chat to the
    /// trash (asked first).
    Host(String),
    Trash(HostItem),
}

/// A question Meta's put to the person before it acts, and who waits for the answer.
pub struct Asked {
    pub id: u64,
    pub question: String,
    /// What the button that says yes reads.
    pub button: String,
    answer: oneshot::Sender<bool>,
}

/// Something said to Meta that isn't there yet.
#[derive(Clone, PartialEq)]
pub struct Saying {
    pub id: String,
    pub text: String,
}

/// What isn't drawn: whose tools are answered, what's read of its transcript.
#[derive(Default)]
struct Kept {
    link: Link,
    history: ChatHistory,
    /// Its blocks as they were last given out, those unchanged the same ones.
    blocks: Vec<Arc<ChatBlock>>,
    dots: DotsClock,
    /// The connection its tools are answered on (its host's number for it).
    bound: Option<(HostItem, u64)>,
    /// Rotated: a new conversation begun with the next message, the last one kept (not taken up again).
    fresh: bool,
    /// The last conversation being taken up again: no second one meanwhile.
    resuming: bool,
    asked: u64,
}

#[derive(Clone, Copy)]
pub struct Meta {
    pub shell: StoredValue<Shell>,
    pub saved: Saved,
    bar: StoredValue<Bar>,
    kept: StoredValue<Kept, LocalStorage>,
    pub chat: RwSignal<Option<HostItem>>,
    /// What its tools did (told of each change: signalled as it's read again).
    pub journal: RwSignal<Rc<Journal>, LocalStorage>,
    pub blocks: RwSignal<Vec<Arc<ChatBlock>>>,
    /// What it's cost, as its transcript last said.
    pub spent: RwSignal<Option<f64>>,
    /// What's in its box, its page's and the shell's.
    pub draft: RwSignal<String>,
    pub forms: RwSignal<Vec<MetaForm>>,
    pub shown: RwSignal<Option<Shown>>,
    /// What it's asking, oldest first.
    pub asks: RwSignal<Vec<Asked>, LocalStorage>,
    /// What went wrong last, under the conversation.
    pub note: RwSignal<Option<String>>,
    /// Said to it and not there yet, oldest first; the first of them is on its way while `going`.
    pub saying: RwSignal<Vec<Saying>>,
    going: RwSignal<bool>,
    /// What a new conversation was started with: shown as said till its transcript has it.
    first: RwSignal<Option<String>>,
    pub pending: RwSignal<PendingPrompt>,
    /// The chats it pointed out in the left bar (highlight_chats), till the next.
    pub marked: RwSignal<Vec<HostItem>>,
    pub dots: RwSignal<Dots>,
}

pub fn meta() -> Meta {
    expect_context::<Meta>()
}

/// What Meta's tools do to the window.
struct WebEnv(Meta);

impl meta::Env for WebEnv {
    fn update_settings(&self, change: &mut dyn FnMut(&mut Settings)) -> Result<(), String> {
        if !self.0.saved.known_now() {
            return Err(say("meta_prompt.host_away", &[("host", "Baude".into())]));
        }
        self.0.saved.change(change);
        Ok(())
    }

    fn highlight(&self, chats: &[HostItem]) {
        self.0.marked.set(chats.to_vec());
    }

    fn show(&self, what: &str, items: &[HostItem]) {
        self.0.shown.set(if let Some(name) = what.strip_prefix("setting:") {
            Some(Shown::Setting(meta::setting_title(name).unwrap_or_else(|| name.to_owned())))
        } else if let Some(key) = what.strip_prefix("button:host:") {
            Some(Shown::Host(key.to_owned()))
        } else if what == "button:trash" {
            items.first().cloned().map(Shown::Trash)
        } else {
            (!items.is_empty()).then(|| Shown::Chats(items.to_vec()))
        });
    }

    fn show_access(&self, capability: &str, hosts: &[HostChoice], _now: Option<RuleState>) {
        self.0.shown.set(Some(Shown::Access { capability: capability.to_owned(), hosts: hosts.to_vec() }));
    }

    fn open_form(&self, id: &str, name: &str, values: &Values) -> Result<(), String> {
        self.0.form_open(id, name, values)
    }

    fn fill_form(&self, id: &str, values: &Values) -> Result<(String, Values), String> {
        self.0.form_fill(id, values)
    }

    fn confirm<'a>(&'a self, question: &str, button: &str) -> Pin<Box<dyn Future<Output = Option<bool>> + 'a>> {
        let (answer, answered) = oneshot::channel();
        let id = self.0.kept.try_update_value(|k| { k.asked += 1; k.asked }).unwrap_or_default();
        let ask = Asked { id, question: question.to_owned(), button: button.to_owned(), answer };
        self.0.asks.update(|asks| asks.push(ask));
        Box::pin(async move { answered.await.ok() })
    }

    fn unasked(&self) {
        self.0.asks.update(|asks| asks.retain(|ask| !ask.answer.is_canceled()));
    }

    fn stopped(&self) -> bool {
        self.0.chat.get_untracked().is_some() && !self.0.at_a_turn()
    }

    fn watch(&self, job: client_core::meta_models::Job) {
        // (this conversation's: another may be open when it's over)
        let (journal, network) = (self.0.journal.get_untracked(), self.0.shell().network);
        spawn_local(async move { journal.tell(client_core::meta_models::over(&network, &job).await) });
    }
}

impl Meta {
    pub fn new(shell: &Shell, saved: Saved, bar: &Bar) -> Self {
        let storage = crate::app::storage();
        let draft = storage.as_ref().and_then(|s| s.get_item(DRAFT).ok().flatten()).unwrap_or_default();
        let tools = meta::tools().into_iter().filter(|t| !DESKTOPS.contains(&t.name.as_str())).collect();
        let this = Self {
            shell: StoredValue::new(shell.clone()),
            saved,
            bar: StoredValue::new(bar.clone()),
            kept: StoredValue::new_local(Kept { link: Link::of_tools(tools, "Baude"), ..Default::default() }),
            chat: RwSignal::new(None),
            journal: RwSignal::new_local(Rc::default()),
            blocks: RwSignal::default(),
            spent: RwSignal::new(None),
            draft: RwSignal::new(draft),
            forms: RwSignal::default(),
            shown: RwSignal::new(None),
            asks: RwSignal::new_local(Vec::new()),
            note: RwSignal::new(None),
            saying: RwSignal::default(),
            going: RwSignal::new(false),
            first: RwSignal::new(None),
            pending: RwSignal::new(PendingPrompt::default()),
            marked: RwSignal::default(),
            dots: RwSignal::new(Dots::None),
        };
        this.answer_tools();
        this.follow();
        this
    }

    pub fn shell(&self) -> Shell {
        self.shell.get_value()
    }

    pub fn bar(&self) -> Bar {
        self.bar.get_value()
    }

    pub fn settings(&self) -> Settings {
        self.saved.with_untracked(Settings::clone)
    }

    /// The journal's told of a change in it.
    fn journalled(&self) {
        self.journal.try_update(|_| ());
    }

    /// Its tools, called by its agent, answered as its host relays them.
    fn answer_tools(&self) {
        let (this, mut lines) = (*self, self.shell().network.app_tools());
        let task = rt::spawn(async move {
            loop {
                let (host, event) = match lines.recv().await {
                    Ok(got) => got,
                    // (fallen behind: what was missed is gone; its calls fail at Meta's end as they time out)
                    Err(_) if !lines.is_closed() => continue,
                    Err(_) => break,
                };
                let network = this.shell().network;
                let outs = this.kept.try_with_value(|k| network.read(|app| k.link.take(app, &host, &event)));
                for out in outs.unwrap_or_default() {
                    this.run(out);
                }
            }
        });
        on_cleanup(move || drop(task));
    }

    fn run(&self, out: LinkOut) {
        let (this, network) = (*self, self.shell().network);
        spawn_local(async move {
            let (host, conn, line) = match out {
                LinkOut::Send { host, conn, line } => (host, conn, line),
                LinkOut::Call { host, conn, id, tool, args } => {
                    let result = this.tool(&tool, args).await;
                    (host, conn, meta::result_line(&id, &result))
                }
            };
            let _ = meta::send_line(&network, &host, conn, &line).await;
        });
    }

    async fn tool(&self, tool: &str, args: Value) -> baude_mcp::model::ToolResult {
        let (journal, settings, network) = (self.journal.get_untracked(), self.settings(), self.shell().network);
        let result = meta::call(&journal, &WebEnv(*self), &network, &settings, tool, args).await;
        self.journalled();
        result
    }

    /// What's kept up as its host says more: the last conversation taken up once Meta's looked at, its tools this
    /// page's again on a new connection, its transcript read, what's said to it sent in its turn.
    fn follow(&self) {
        let this = *self;
        let shell = self.shell();
        let connection = {
            let shell = shell.clone();
            Memo::new(move |_| {
                let chat = this.chat.get()?;
                let now = shell.read(|app| app.hosts.remotes.get(&chat.host).filter(|r| r.client.is_some()).map(|r| r.connection))?;
                Some((chat, now))
            })
        };
        Effect::new(move |_| {
            let Some(now) = connection.get() else { return };
            if this.kept.with_value(|k| k.bound.as_ref() == Some(&now)) {
                return;
            }
            this.kept.update_value(|k| k.bound = Some(now.clone()));
            let Some(client) = this.shell().network.client(&now.0.host) else { return };
            spawn_local(async move {
                for wait in [1, 2, 5, 10] {
                    if client.attach_app_tools(&now.0.id).await.is_ok() {
                        return;
                    }
                    rt::sleep(Duration::from_secs(wait)).await;
                    if connection.try_get_untracked().flatten().as_ref() != Some(&now) {
                        return;
                    }
                }
            });
        });
        let looked_at = shell.clone();
        Effect::new(move |_| {
            looked_at.revision.track();
            if looked_at.view.with(|v| v.meta_open || v.meta_shell) {
                this.resume();
            }
        });
        let read = shell.clone();
        Effect::new(move |_| {
            read.revision.track();
            this.chat.track();
            this.first.track();
            this.read_on();
        });
        Effect::new(move |_| {
            let draft = this.draft.get();
            if let Some(storage) = crate::app::storage() {
                let _ = if draft.is_empty() { storage.remove_item(DRAFT) } else { storage.set_item(DRAFT, &draft) };
            }
        });
        // (the working dots step while they move)
        Effect::new(move |_| {
            if this.dots.get().moving() {
                set_timeout(move || { let _ = this.dots.is_disposed() || { this.tick(); true }; }, client_core::dots::STEP);
            }
        });
    }

    fn tick(&self) {
        let shell = self.shell();
        let chat = self.chat.get_untracked();
        let now = self.kept.try_update_value(|k| {
            let running = k.history.has_unanswered_call();
            shell.network.read(|app| k.dots.read(app, chat.as_ref(), running))
        });
        // (set though the same: another step's still to come)
        self.dots.set(now.unwrap_or(Dots::None));
    }

    /// Its agent's at a turn.
    pub fn at_a_turn(&self) -> bool {
        let Some(chat) = self.chat.get() else { return false };
        self.shell().read(|app| app.session(&chat).is_some_and(|s| matches!(s.state, Some(SessionState::Working | SessionState::Waiting))))
    }

    /// What's been said to it and isn't done with: on its way, or being answered.
    pub fn asked_now(&self) -> Option<String> {
        self.saying
            .with(|s| s.first().map(|s| s.text.clone()))
            .or_else(|| self.pending.with(|p| Some(p.text().to_owned())))
            .filter(|t| !t.trim().is_empty())
    }

    /// The last conversation taken up again, once, by the host that has it.
    fn resume(&self) {
        let shell = self.shell();
        if self.chat.get_untracked().is_some() || self.going.get_untracked() || self.kept.with_value(|k| k.fresh || k.resuming) {
            return;
        }
        let Some(last) = self.last() else { return };
        let Some(host) = shell.network.read(|app| {
            let has = |r: &&client_core::state::RemoteHost| r.client.is_some() && r.chats.iter().any(|c| c.id == last);
            app.hosts.remotes.values().find(has).map(|r| r.key.clone())
        }) else {
            return;
        };
        let Some((client, connection)) = shell.network.client(&host).zip(shell.network.read(|app| app.hosts.remotes.get(&host).map(|r| r.connection))) else { return };
        self.kept.update_value(|k| k.resuming = true);
        let (this, item) = (*self, HostItem { host, id: last.clone() });
        spawn_local(async move {
            let attached = client.attach_app_tools(&item.id).await;
            let none_since = this.kept.try_update_value(|k| { k.resuming = false; !k.fresh });
            if none_since.is_none() {
                return;
            }
            match attached {
                Ok(()) if none_since == Some(true) && this.chat.get_untracked().is_none() => this.taken_up(item, Some(connection)),
                Ok(()) => {}
                // (gone: let go of, so the next message starts a new conversation)
                Err(_) => this.saved.change(|s| s.meta_chats.get_or_insert_with(Vec::new).retain(|c| *c != last)),
            }
            this.pump();
        });
    }

    fn last(&self) -> Option<String> {
        self.saved.with_untracked(|s| s.meta_chats.as_ref().and_then(|c| c.last().cloned()))
    }

    /// chat is the conversation from now, its tools answered on connection.
    fn taken_up(&self, chat: HostItem, connection: Option<u64>) {
        self.kept.update_value(|k| {
            *k.link.chat.borrow_mut() = Some(chat.clone());
            k.bound = connection.map(|c| (chat.clone(), c));
            k.fresh = false;
            (k.history, k.blocks) = (ChatHistory::default(), Vec::new());
        });
        self.chat.set(Some(chat));
    }

    /// Its conversation read on, as far as its transcript goes.
    fn read_on(&self) {
        let shell = self.shell();
        let Some(chat) = self.chat.get_untracked() else {
            let first = self.first.get_untracked().map(|t| Arc::new(ChatBlock::User(t)));
            let blocks: Vec<_> = first.into_iter().collect();
            if self.blocks.with_untracked(|b| *b != blocks) {
                self.blocks.set(blocks);
            }
            self.dots.set(Dots::None);
            return;
        };
        // (stopped with a question up: it goes, unanswered)
        if !self.asks.with_untracked(Vec::is_empty) && !untrack(|| self.at_a_turn()) {
            self.asks.update(Vec::clear);
        }
        let read = self.kept.try_update_value(|k| {
            let grew = shell.network.read(|app| {
                let transcript = app.hosts.remotes.get(&chat.host).and_then(|r| r.transcripts.get(&chat.id));
                transcript.is_some_and(|t| k.history.update(t))
            });
            if grew {
                // (the app's index Meta's first message carries isn't the person's to see: what they said, before it)
                let now = k.history.blocks.iter().map(|b| match b {
                    ChatBlock::User(t) => ChatBlock::User(meta::said_of(t)),
                    other => other.clone(),
                });
                let had = std::mem::take(&mut k.blocks);
                k.blocks = now.enumerate().map(|(n, b)| match had.get(n) {
                    Some(same) if **same == b => same.clone(),
                    _ => Arc::new(b),
                }).collect();
            }
            (k.blocks.clone(), k.history.cost)
        });
        let Some((mut blocks, cost)) = read else { return };
        // (its first message shown as said till the transcript has it: its host doesn't echo a start's prompt)
        if let Some(first) = self.first.get_untracked() {
            if blocks.iter().any(|b| matches!(b.as_ref(), ChatBlock::User(t) if t.trim_start().starts_with(first.trim()))) {
                self.first.set(None);
            } else {
                blocks.insert(0, Arc::new(ChatBlock::User(first)));
            }
        }
        if self.spent.get_untracked() != cost {
            self.spent.set(cost);
        }
        let state = shell.network.read(|app| app.session(&chat).and_then(|s| s.state));
        let replies = replies(&blocks);
        if self.pending.with_untracked(|p| !p.text().is_empty()) {
            self.pending.update(|p| p.update(state, replies));
        }
        if self.blocks.with_untracked(|b| *b != blocks) {
            self.blocks.set(blocks);
        }
        self.tick();
    }

    /// What's in the box said to Meta, after what's on its way already.
    pub fn send(&self, text: String) {
        if text.trim().is_empty() {
            return;
        }
        // (typed, as its Rotate button)
        if matches!(text.trim().to_lowercase().as_str(), "clear" | "/clear") {
            return self.rotate();
        }
        self.note.set(None);
        self.saying.update(|s| s.push(Saying { id: meta::new_id(), text }));
        self.pump();
    }

    /// The next thing said to it sent, unless one's on its way.
    fn pump(&self) {
        if self.going.get_untracked() || self.kept.with_value(|k| k.resuming) {
            return;
        }
        if let Some(next) = self.saying.with_untracked(|s| s.first().cloned()) {
            self.say_to(next);
        }
    }

    /// What couldn't be said back in the box, before what's written since, and why.
    fn not_said(&self, saying: &Saying, why: String) {
        self.note.set(Some(meta::start_error(why)));
        self.saying.update(|s| s.retain(|s| s.id != saying.id));
        self.draft.update(|d| *d = if d.trim().is_empty() { saying.text.clone() } else { format!("{}\n\n{d}", saying.text) });
        self.pump();
    }

    fn say_to(&self, saying: Saying) {
        let (shell, settings) = (self.shell(), self.settings());
        let network = shell.network.clone();
        self.journal.with_untracked(|j| j.next_turn());
        self.shown.set(None);
        let chat = self.chat.get_untracked().filter(|c| network.read(|app| meta_settings::compatible(&settings, &c.id, app.session(c))));
        let Some((host, named)) = chat.as_ref().map(|c| (c.host.clone(), self.bar().host_name(&c.host))).or_else(|| untrack(|| self.bar().new_host())) else {
            return self.not_said(&saying, say("server.no_host", &[]));
        };
        if network.client(&host).is_none() {
            return self.not_said(&saying, say("meta_prompt.host_away", &[("host", named.into())]));
        }
        let start = if chat.is_none() {
            let started = network.read(|app| {
                let home = app.hosts.remotes.get(&host).and_then(|r| r.info.as_ref()?.home.clone());
                meta::start(&settings, app, &home.unwrap_or_default(), &saying.text)
            });
            match started {
                Ok(start) => Some(start),
                Err(why) => return self.not_said(&saying, why),
            }
        } else {
            None
        };
        let fresh = start.is_some();
        let before = self.blocks.with_untracked(|b| replies(b));
        let sequence = self.pending.try_update(|p| p.begin(&saying.text, before)).unwrap_or_default();
        self.going.set(true);
        if fresh {
            self.first.set(Some(saying.text.clone()));
        }
        // (what the person did since its last turn; a new conversation knows nothing of the last one's)
        let journal = self.journal.get_untracked();
        let told = if fresh { vec![] } else { journal.take_told() };
        let text = meta::with_told(&saying.text, &told);
        let connection = network.read(|app| app.hosts.remotes.get(&host).map(|r| r.connection));
        let this = *self;
        spawn_local(async move {
            // (another page of the account's may have had its tools since: they act on the one it's asked from)
            if let (Some(chat), Some(client)) = (&chat, network.client(&host)) {
                let _ = client.take_app_tools(&chat.id).await;
            }
            let done = meta::say_to(network, host.clone(), Some(saying.id.clone()), start, chat, text).await;
            if this.going.is_disposed() {
                return;
            }
            this.going.set(false);
            match done {
                Ok(began) => {
                    this.saying.update(|s| s.retain(|s| s.id != saying.id));
                    if let Some(id) = began {
                        let commands = meta_settings::runs_commands(&settings);
                        this.saved.change(|s| meta_settings::began(s, &id, commands));
                        // (its changes and the forms left open were the last conversation's, as Rotate has it)
                        if this.chat.get_untracked().is_some() {
                            this.journal.set(Rc::default());
                            this.forms.update(|f| f.retain(|f| f.over.is_some()));
                        }
                        this.taken_up(HostItem { host, id }, connection);
                    }
                    this.pump();
                }
                Err(why) => {
                    this.pending.update(|p| p.failed(sequence));
                    journal.untold(told);
                    if fresh {
                        this.first.set(None);
                    }
                    this.not_said(&saying, why);
                }
            }
        });
        // (an agent that never starts: looked at again once it's been given up on)
        let this = *self;
        set_timeout(move || if !this.going.is_disposed() { this.read_on() }, Duration::from_secs(PendingPrompt::STALL_S + 1));
    }

    /// Rotate: a new conversation begun with the next message; this one kept, what's shown for it let go of.
    pub fn rotate(&self) {
        if self.going.get_untracked() {
            return;
        }
        if let Some(chat) = self.chat.get_untracked() {
            self.shell().network.read(|app| meta::remember_limit(app, &chat));
        }
        self.kept.update_value(|k| {
            k.link.chat.borrow_mut().take();
            k.fresh = true;
            (k.history, k.blocks, k.bound) = (ChatHistory::default(), Vec::new(), None);
        });
        self.first.set(None);
        self.spent.set(None);
        self.shown.set(None);
        self.note.set(None);
        self.saying.update(Vec::clear);
        self.pending.set(PendingPrompt::default());
        self.asks.update(Vec::clear);
        self.journal.set(Rc::default());
        self.forms.update(|f| f.retain(|f| f.over.is_some()));
        self.chat.set(None);
    }

    /// Its turn stopped.
    pub fn stop(&self) {
        let Some(chat) = self.chat.get_untracked() else { return };
        let Some(client) = self.shell().network.client(&chat.host) else { return };
        let over = self.bar().over;
        spawn_local(async move {
            if let Err(why) = client.control_chat(&chat.id, &ChatSetting::Interrupt).await {
                over.say(why.to_string());
            }
        });
    }

    /// One of its questions answered: the next shown.
    pub fn answer(&self, id: u64, yes: bool) {
        self.asks.update(|asks| {
            if let Some(at) = asks.iter().position(|ask| ask.id == id) {
                let _ = asks.remove(at).answer.send(yes);
            }
        });
    }

    pub fn keep(&self, ids: &[String]) {
        self.journal.with_untracked(|j| j.keep(ids));
        self.journalled();
    }

    /// Those actions undone (or done again), newest first (done again, oldest first).
    pub fn undo(&self, ids: Vec<String>, undo: bool) {
        let this = *self;
        spawn_local(async move {
            let order: Vec<String> = if undo { ids.into_iter().rev().collect() } else { ids };
            for id in order {
                let result = this.tool(if undo { "undo" } else { "redo" }, json!({"action": &id})).await;
                if this.note.is_disposed() {
                    return;
                }
                if result.is_error {
                    this.note.set(Some(result.content.iter().filter_map(|c| c.as_text()).collect::<Vec<_>>().join(" ")));
                    break;
                }
                this.journal.with_untracked(|j| j.tell_undone(&id, undo));
            }
        });
    }
}

fn replies(blocks: &[Arc<ChatBlock>]) -> usize {
    blocks.iter().filter(|b| matches!(b.as_ref(), ChatBlock::Reply(_))).count()
}

/// Signed out: what was being written to it isn't left in the browser.
pub fn forget(storage: &web_sys::Storage) {
    let _ = storage.remove_item(DRAFT);
}

/// A form's values, by its field.
pub fn one(field: &str, value: String) -> Values {
    BTreeMap::from([(field.to_owned(), value)])
}
