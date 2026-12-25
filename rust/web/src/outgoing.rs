//! What the page's boxes send, on its way (BaudeInternal#754): out of its box and shown as said from the moment it's
//! sent, and sent till its host answers, by the id it has (client-core's resend), so one its host took is taken once.
//! Each chat's, and each ask's, go one at a time and in order. Kept in the browser till they're answered for, so a
//! page loaded again goes on with them. Only one its host refuses, or that's cancelled, comes back to its box.

use std::{cell::Cell, rc::Rc, sync::Arc};

use base64::{Engine as _, engine::general_purpose::STANDARD};
use client_core::{
    connection::Error,
    copy::say,
    queue::Taken,
    filesend::{GivenFile, Progress, progress_said},
    inboxask::Attachment,
    resend::{Attached, KeptFile, Sent, SentTo, Unanswered},
    rt,
    state::{AppState, HostItem},
    wire::types::QueuedMessage,
};
use futures_channel::oneshot;
use leptos::prelude::*;
use wasm_bindgen::prelude::*;

use crate::{app::Shell, boxdraft::Whose, widgets::Icon};

/// What to do once its host has it.
type Done = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Going {
    pub message: Unanswered,
    /// The box it was written in.
    from: Whose,
    /// An ask's: the chat it's from (its session).
    asked_by: Option<String>,
    /// Sent before the page was loaded.
    again: bool,
    /// Written while another was on its way to the same chat: queued behind the turn that one begins.
    behind: bool,
    /// Given to its host (or its files are); till then it's here to change.
    out: bool,
    /// Sent now once it's queued: its ↑ pressed before its host had it.
    now: bool,
    done: Option<Done>,
}

/// One come back: its words and files, for its box, and why (none: cancelled, or to be edited). id: as it's kept in
/// the browser still ("": it isn't).
#[derive(Clone)]
pub struct Back {
    id: String,
    pub to: Whose,
    pub words: String,
    pub files: Vec<Attached>,
    pub why: Option<String>,
    /// Put after what's written in the box since (a queued message's Edit), not before it.
    pub after: bool,
}

#[derive(Clone, Copy)]
pub struct Outgoing {
    going: RwSignal<Vec<Going>>,
    back: RwSignal<Vec<Back>>,
    /// The boxes on the page.
    boxes: StoredValue<Vec<Whose>>,
    /// Each line's message being sent, by where it goes: let go of, it's no longer sent.
    sending: StoredValue<Vec<(SentTo, rt::Task)>, LocalStorage>,
    /// The messages that are this tab's to see to, each till it's let go of (claim).
    claimed: StoredValue<Vec<(String, oneshot::Sender<()>)>>,
    /// The files on their way to a host with the messages being sent: each message's id, the file, how much is there.
    files: RwSignal<Vec<(String, GivenFile, u64)>>,
    /// Whose sign-in it is: another's messages aren't sent as theirs.
    account: StoredValue<String>,
}

const KEY: &str = "baude.unsent.";
/// How long what another tab did with a message may take to be heard of here, once it's let go of it.
const HEARD: std::time::Duration = std::time::Duration::from_millis(500);

#[wasm_bindgen]
extern "C" {
    /// The browser's locks, which every tab of the page shares (navigator.locks; web-sys has it as unstable only).
    type Locks;
    #[wasm_bindgen(method, catch)]
    fn request(this: &Locks, name: &str, held: &JsValue) -> Result<js_sys::Promise, JsValue>;
}

pub fn outgoing() -> Outgoing {
    expect_context::<Outgoing>()
}

fn host(to: &SentTo) -> &str {
    let (SentTo::Chat(item) | SentTo::Ask(item)) = to;
    &item.host
}

/// A host's name, once the page has heard from it.
fn label(app: &client_core::state::AppState, host: &str) -> Option<String> {
    app.hosts.remotes.get(host).and_then(|r| r.label()).map(str::to_owned)
}

impl Going {
    /// Whether it's queued by its chat's host, not sent at once: what's attached can't wait there.
    fn queues(&self, app: &AppState) -> bool {
        let SentTo::Chat(chat) = &self.message.to else { return false };
        self.message.files.is_empty()
            && (self.behind || app.session(chat).is_some_and(|c| client_core::queue::waits(c, None)))
    }

    fn turn(&self) -> QueuedMessage {
        client_core::queue::message_as(self.message.id.clone(), self.message.text.trim())
    }
}

impl Outgoing {
    /// The page's, with what was on its way as it was last left.
    pub fn new(account: String, shell: &Shell) -> Self {
        let this = Self {
            going: RwSignal::new(Vec::new()),
            back: RwSignal::new(Vec::new()),
            boxes: StoredValue::new(Vec::new()),
            sending: StoredValue::new_local(Vec::new()),
            claimed: StoredValue::new(Vec::new()),
            files: RwSignal::new(Vec::new()),
            account: StoredValue::new(account),
        };
        for (message, asked_by) in this.kept() {
            // (deleted, its host not heard to agree by the time the page was left)
            if message.cancelled {
                if let SentTo::Chat(chat) = &message.to { this.unqueue(shell, chat.clone(), message.id.clone()); }
                continue;
            }
            let from = match (&message.to, &message.chat) {
                (SentTo::Chat(chat), _) | (SentTo::Ask(_), Some(chat)) => Whose::chat(chat),
                (SentTo::Ask(ask), None) => Whose { host: ask.host.clone(), field: "ask", key: ask.id.clone() },
            };
            let to = message.to.clone();
            this.going.update(|g| g.push(Going { message, from, asked_by, again: true, behind: false, out: false, now: false, done: None }));
            this.pump(shell, &to);
        }
        let shell = shell.clone();
        let elsewhere = window_event_listener(leptos::ev::storage, move |event| {
            // (none: all of it cleared)
            let ours = this.key("");
            if event.key().is_none_or(|key| key.starts_with(&ours)) && event.new_value().is_none() {
                this.elsewhere(&shell, event.key().map(|key| key[ours.len()..].to_owned()));
            }
        });
        on_cleanup(move || elsewhere.remove());
        this
    }

    /// Another tab's done with one kept here too (its host has it, it's cancelled there, or it's signed out; none: with
    /// all of them): not this tab's to send either.
    fn elsewhere(&self, shell: &Shell, id: Option<String>) {
        let is = |other: &str| id.as_deref().is_none_or(|id| id == other);
        let done = |m: &Unanswered| is(&m.id);
        // (come back here too, to a box not on the page: it's in the other tab's)
        if self.back.with_untracked(|b| b.iter().any(|b| is(&b.id))) { self.back.update(|b| b.retain(|b| !is(&b.id))); }
        self.claimed.update_value(|c| c.retain(|(id, _)| !is(id)));
        let gone: Vec<_> = self.going.with_untracked(|g| {
            let first = |m: &Unanswered| g.iter().find(|g| g.message.to == m.to).is_some_and(|g| g.message.id == m.id);
            g.iter().map(|g| &g.message).filter(|m| done(m)).map(|m| (m.to.clone(), first(m))).collect()
        });
        if gone.is_empty() { return; }
        self.going.update(|g| g.retain(|g| !done(&g.message)));
        for (to, sending) in gone {
            if sending { self.next(shell, &to); }
        }
    }

    /// Words, with what's attached, on their way from a box. chat: a reply's, written in that chat's box.
    pub fn send(&self, shell: &Shell, to: SentTo, chat: Option<HostItem>, from: Whose, words: String, files: Vec<Attached>, done: Option<Done>) {
        let named = shell.network.read(|app| label(app, host(&to))).unwrap_or_default();
        let message = Unanswered {
            id: client_core::queue::message(&words).id,
            to: to.clone(),
            text: words,
            queued: false,
            chat,
            files: files.into_iter().map(Into::into).collect(),
            named,
            cancelled: false,
            after: match &to {
                SentTo::Chat(chat) => Some(shell.network.length(&chat.host, &chat.id)),
                SentTo::Ask(_) => None,
            },
        };
        let asked_by = shell.network.read(|app| match &to {
            SentTo::Ask(ask) => app.hosts.remotes.get(&ask.host)?.inbox.iter().find(|a| a.id == ask.id).map(|a| a.session.clone()),
            SentTo::Chat(_) => None,
        });
        drop(self.claim(&message.id));
        self.keep(&message, asked_by.as_deref());
        let behind = self.going.with_untracked(|g| g.iter().any(|g| g.message.to == to));
        self.going.update(|g| g.push(Going { message, from, asked_by, again: false, behind, out: false, now: false, done }));
        self.pump(shell, &to);
    }

    /// Those on their way to a chat, or to an ask of its from its box.
    pub fn to_chat(&self, chat: &HostItem) -> Vec<Going> {
        self.going.with(|g| g.iter().filter(|g| g.message.chat.as_ref() == Some(chat) || matches!(&g.message.to, SentTo::Chat(c) if c == chat)).cloned().collect())
    }

    /// Those on their way to an ask.
    pub fn to_ask(&self, ask: &HostItem) -> Vec<Going> {
        self.going.with(|g| g.iter().filter(|g| matches!(&g.message.to, SentTo::Ask(a) if a == ask)).cloned().collect())
    }

    /// The next of a line sent, unless one is.
    fn pump(&self, shell: &Shell, to: &SentTo) {
        if self.sending.with_value(|s| s.iter().any(|(line, _)| line == to)) {
            return;
        }
        let Some(mut next) = self.going.with_untracked(|g| g.iter().find(|g| g.message.to == *to).cloned()) else { return };
        // (one sent again: the way it went the first time)
        let queued = if next.again { next.message.queued } else { shell.network.read(|app| next.queues(app)) };
        (next.message.queued, next.out) = (queued, true);
        if queued { self.keep(&next.message, None); }
        self.change(&next.message.id, |g| (g.message.queued, g.out) = (queued, true));
        let (this, shell, line) = (*self, shell.clone(), to.clone());
        if let (true, SentTo::Chat(chat)) = (queued, to) {
            let (chat, turn) = (chat.clone(), next.turn());
            shell.network.queue_adding(&chat.host, &chat.id, &turn);
            let task = rt::spawn(async move {
                let there = shell.network.client(&chat.host).is_some();
                let answer = if there || next.again { shell.network.queue_message(&chat, &turn, next.again).await } else {
                    shell.network.queue_added(&chat.host, &chat.id, &turn.id);
                    Err(Error::Closed)
                };
                this.queued(&shell, next, chat, answer, there);
            });
            self.sending.update_value(|s| s.push((line, task)));
            return;
        }
        let task = rt::spawn(async move {
            let attached: Vec<_> = next.message.files.iter().cloned().filter_map(KeptFile::attached).collect();
            let sent = Sent {
                host: host(&next.message.to),
                id: &next.message.id,
                again: next.again,
                needs_once: matches!(next.message.to, SentTo::Ask(_)),
            };
            let there = shell.network.client(sent.host).is_some();
            let (text, answer) = match this.files_first(&shell, &next, &attached, sent).await {
                Err(why) => (String::new(), Err(why)),
                Ok(text) => {
                    // (its host's from here: no longer one that can be cancelled as if it had never been given it)
                    this.files.update(|f| f.retain(|(id, ..)| *id != next.message.id));
                    let inline: Vec<Attachment> = attached.iter().filter_map(inline).collect();
                    let given = Arc::new((next.message.to.clone(), next.message.id.clone(), text.clone(), inline));
                    // (its files there: it waits for its host if the connection's gone since)
                    let again = sent.again || attached.iter().any(|a| matches!(a, Attached::File(_))) && shell.network.client(sent.host).is_none();
                    let answer = shell.network.answered(Sent { again, ..sent }, |client, once| {
                        let given = given.clone();
                        async move {
                            let (to, id, text, files) = &*given;
                            match to {
                                SentTo::Chat(chat) => client.send_chat_as(&chat.id, id, text, files).await,
                                SentTo::Ask(ask) => client.inbox_say_as(&ask.id, once.then_some(id), text, files).await,
                            }
                        }
                    }).await;
                    (text, answer)
                }
            };
            this.files.update(|f| f.retain(|(id, ..)| *id != next.message.id));
            // (a host too old to be sent it again: another tab may be sending it still, and is heard from first)
            if next.again && matches!(&answer, Err(why) if why.unanswered()) {
                let _ = this.claim(&next.message.id).await;
                rt::sleep(HEARD).await;
            }
            this.answered(&shell, next, attached, &text, answer, there);
        });
        self.sending.update_value(|s| s.push((line, task)));
    }

    /// A message's files given to its chat's host (an ask's: the chat that asked), how much is there shown as it goes:
    /// its words then.
    async fn files_first(&self, shell: &Shell, going: &Going, attached: &[Attached], sent: Sent<'_>) -> Result<String, Error> {
        let m = &going.message;
        let files: Vec<_> = attached.iter().filter_map(|a| if let Attached::File(f) = a { Some((f.clone(), Progress::default())) } else { None }).collect();
        let Some((first, _)) = files.first() else { return Ok(m.text.clone()) };
        let chat = match (&m.to, &going.asked_by) {
            (SentTo::Chat(chat), _) => chat.clone(),
            (SentTo::Ask(ask), Some(chat)) => HostItem { host: ask.host.clone(), id: chat.clone() },
            (SentTo::Ask(_), None) => return Err(Error::Protocol(say("attachments.asker_gone", &[("name", first.name.as_str().into())]))),
        };
        self.files.update(|f| f.extend(files.iter().map(|(file, _)| (m.id.clone(), file.clone(), 0))));
        shell.network.send_files(&chat, sent, &m.text, &files, |file, at, most| {
            // (as each piece is read: what its host has by then)
            self.files.update(|all| for (_, f, done) in all.iter_mut() {
                if let Some((_, there)) = files.iter().find(|(given, _)| given.id == f.id) { *done = there.get(); }
            });
            crate::picked::read(file.clone(), at, most)
        }).await
    }

    /// Its host's answer to one queued.
    fn queued(&self, shell: &Shell, sent: Going, chat: HostItem, answer: Result<Taken, Error>, there: bool) {
        let id = sent.message.id.clone();
        let now = self.going.with_untracked(|g| g.iter().any(|g| g.message.id == id && g.now));
        match answer {
            Ok(Taken { kept, resent }) => {
                // (its host's queue has it from here, or its agent at once: shown as said till its chat has it)
                if !kept && !resent {
                    let after = sent.message.after.unwrap_or_else(|| shell.network.length(&chat.host, &chat.id));
                    shell.network.said_with(&chat.host, &chat.id, &id, &sent.message.text, &[], after);
                }
                shell.catch_up();
                self.gone(&id);
                if now && kept { self.send_now(shell, &chat, &id, Vec::new()); }
                self.next(shell, &sent.message.to);
            }
            Err(why) => self.answered(shell, sent, Vec::new(), "", Err(why), there),
        }
    }

    fn change(&self, id: &str, change: impl FnOnce(&mut Going)) {
        self.going.update(|g| if let Some(g) = g.iter_mut().find(|g| g.message.id == id) { change(g) });
    }

    /// Of those on their way to a chat (to_chat), what the chat shows: those said, and those that wait for its queue.
    pub fn shown_in(&self, app: &AppState, chat: &HostItem) -> (Vec<Going>, Vec<QueuedMessage>) {
        let queue = client_core::queue::queued(app, chat);
        let (waiting, said): (Vec<_>, Vec<_>) = self.to_chat(chat).into_iter()
            .filter(|g| !queue.iter().any(|t| t.id == g.message.id))
            .partition(|g| if g.out { g.message.queued } else { g.queues(app) });
        (said, waiting.iter().map(Going::turn).collect())
    }

    /// A queued message taken out: one its host's still being given is no longer sent, its host told to drop it.
    /// false: its host's to do.
    fn withdraw(&self, shell: &Shell, chat: &HostItem, id: &str) -> bool {
        let Some(sent) = self.going.with_untracked(|g| g.iter().find(|g| g.message.id == id).cloned()) else { return false };
        self.gone(id);
        if sent.out {
            self.keep(&Unanswered { cancelled: true, ..sent.message.clone() }, None);
            self.unqueue(shell, chat.clone(), id.to_owned());
            self.next(shell, &sent.message.to);
        }
        true
    }

    /// One stopped on its way to a chat's queue taken out of it, however long its host takes to hear so: kept till it
    /// has, for the page as it's next loaded.
    fn unqueue(&self, shell: &Shell, chat: HostItem, id: String) {
        let (this, network) = (*self, shell.network.clone());
        network.queue_added(&chat.host, &chat.id, &id);
        rt::detach(async move {
            if network.queue_dropped(&chat, &id, true).await.is_ok() { this.gone(&id); }
        });
    }

    /// A queued message's ✕.
    pub fn delete(&self, shell: &Shell, chat: &HostItem, id: &str) {
        if self.withdraw(shell, chat, id) { return; }
        let (this, shell, chat, id) = (*self, shell.clone(), chat.clone(), id.to_owned());
        rt::detach(async move {
            if let Err(why) = shell.network.queue_dropped(&chat, &id, false).await { this.said_why(&chat, why.to_string()); }
        });
    }

    /// A queued message's ⟳: back in the box, after what's written there, and out of the queue.
    pub fn edit(&self, shell: &Shell, chat: &HostItem, id: &str, words: String) {
        self.back.update(|b| b.push(Back { id: String::new(), to: Whose::chat(chat), words, files: Vec::new(), why: None, after: true }));
        self.delete(shell, chat, id);
    }

    /// A queued message's ↑: it and those before it, now. moving: what's running in the chat, moved to the background
    /// first.
    pub fn send_now(&self, shell: &Shell, chat: &HostItem, id: &str, moving: Vec<String>) {
        if self.going.with_untracked(|g| g.iter().any(|g| g.message.id == id)) {
            return self.change(id, |g| g.now = true);
        }
        let (this, shell, chat, id) = (*self, shell.clone(), chat.clone(), id.to_owned());
        rt::detach(async move {
            if let Err(why) = shell.network.queue_send(&chat, &id, moving).await { this.said_why(&chat, why.to_string()); }
        });
    }

    /// What went wrong with a chat's queue, said over its box.
    pub fn said_why(&self, chat: &HostItem, why: String) {
        self.back.update(|b| b.push(Back { id: String::new(), to: Whose::chat(chat), words: String::new(), files: Vec::new(), why: Some(why), after: false }));
    }

    fn answered(&self, shell: &Shell, sent: Going, mut files: Vec<Attached>, text: &str, answer: Result<(), Error>, there: bool) {
        let m = &sent.message;
        match answer {
            Ok(()) => {
                // (its host tells only the chat's other windows: shown here at once, till its transcript has it. One
                // its host holds for its subscription is listed in its queue, not shown as said)
                if let SentTo::Chat(chat) = &m.to {
                    let held = shell.network.read(|app| app.session(chat).is_some_and(|c| client_core::account_picker::asleep(c, None)));
                    if !held {
                        let inline: Vec<_> = files.iter().filter_map(inline).collect();
                        let after = m.after.unwrap_or_else(|| shell.network.length(&chat.host, &chat.id));
                        shell.network.said_with(&chat.host, &chat.id, &m.id, text, &inline, after);
                        // (in the chat as it stops being on its way: never a frame of neither)
                        shell.catch_up();
                    }
                }
                files.iter().for_each(crate::picked::let_go);
                self.gone(&m.id);
                if let Some(done) = &sent.done {
                    done();
                }
            }
            Err(why) => {
                // (still kept in the browser: its box may not be on the page)
                self.let_go(&m.id);
                let to = self.home(shell, &sent);
                // (one this page no longer has isn't put back as if it could be sent)
                files.retain(crate::picked::here);
                let why = if there || sent.again { why.to_string() } else { say("server.host_offline", &[]) };
                self.back.update(|b| b.push(Back { id: m.id.clone(), to, words: m.text.clone(), files, why: Some(why), after: false }));
            }
        }
        self.next(shell, &m.to);
    }

    /// The box one that's refused goes back to: the one it's from, or, its ask gone and its box with it, the box of the
    /// chat that asked.
    fn home(&self, shell: &Shell, sent: &Going) -> Whose {
        let SentTo::Ask(ask) = &sent.message.to else { return sent.from.clone() };
        let there = sent.from.field != "ask" || self.boxes.with_value(|b| b.contains(&sent.from))
            || shell.network.read(|app| app.hosts.remotes.get(&ask.host).is_some_and(|r| r.inbox.iter().any(|a| a.id == ask.id)));
        match &sent.asked_by {
            Some(chat) if !there => Whose { host: ask.host.clone(), field: "session", key: chat.clone() },
            _ => sent.from.clone(),
        }
    }

    /// No longer on its way: neither shown nor kept.
    fn gone(&self, id: &str) {
        if let Some(storage) = crate::app::storage() {
            let _ = storage.remove_item(&self.key(id));
        }
        self.let_go(id);
    }

    /// No longer on its way, nor this tab's to see to.
    fn let_go(&self, id: &str) {
        self.going.update(|g| g.retain(|g| g.message.id != id));
        self.claimed.update_value(|c| c.retain(|(claimed, _)| claimed != id));
    }

    /// A message made this tab's to see to, till it's let go of or the tab's gone: told once no other's seeing to it (at
    /// once where the browser has no locks: a page not over https).
    fn claim(&self, id: &str) -> oneshot::Receiver<()> {
        let (ours, granted) = oneshot::channel();
        let (held, let_go) = oneshot::channel::<()>();
        let locks = js_sys::Reflect::get(&window().navigator(), &"locks".into()).ok().filter(|l| l.is_object());
        if let Some(locks) = locks {
            let ours = Rc::new(Cell::new(Some(ours)));
            let refused = ours.clone();
            // (the browser holds it till the promise it's given is done)
            let hold = Closure::once_into_js(move |_: JsValue| {
                if let Some(ours) = ours.take() { let _ = ours.send(()); }
                wasm_bindgen_futures::future_to_promise(async move {
                    let _ = let_go.await;
                    Ok(JsValue::UNDEFINED)
                })
            });
            let asked = locks.unchecked_into::<Locks>().request(&self.key(id), &hold);
            // (a lock the browser won't give isn't waited for)
            rt::detach(async move {
                let given = match asked {
                    Ok(asked) => wasm_bindgen_futures::JsFuture::from(asked).await.is_ok(),
                    Err(_) => false,
                };
                if !given { refused.take(); }
            });
            self.claimed.update_value(|c| c.push((id.to_owned(), held)));
        }
        granted
    }

    /// The line's message is done with: the one after it.
    fn next(&self, shell: &Shell, to: &SentTo) {
        self.sending.update_value(|s| s.retain(|(line, _)| line != to));
        self.pump(shell, to);
    }

    /// Cancel, under one not confirmed: no longer sent, and back in its box; those written behind it too with its host
    /// away, in the order they were written (the next would only be refused).
    pub fn cancel(&self, shell: &Shell, id: &str) {
        let Some(to) = self.going.with_untracked(|g| g.iter().find(|g| g.message.id == id).map(|g| g.message.to.clone())) else { return };
        let away = shell.network.client(host(&to)).is_none();
        let mut line: Vec<_> = self.going.with_untracked(|g| g.iter().filter(|g| g.message.to == to).skip_while(|g| g.message.id != id).cloned().collect());
        if !away { line.truncate(1); }
        for m in &line {
            self.gone(&m.message.id);
            if let (true, true, SentTo::Chat(chat)) = (m.out, m.message.queued, &to) {
                self.keep(&Unanswered { cancelled: true, ..m.message.clone() }, None);
                self.unqueue(shell, chat.clone(), m.message.id.clone());
            }
        }
        self.files.update(|f| f.retain(|(id, ..)| !line.iter().any(|m| m.message.id == *id)));
        self.back.update(|b| b.extend(line.into_iter().map(|sent| Back {
            id: String::new(),
            to: sent.from,
            words: sent.message.text,
            files: sent.message.files.into_iter().filter_map(KeptFile::attached).filter(crate::picked::here).collect(),
            why: None,
            after: false,
        })));
        self.next(shell, &to);
    }

    /// A box on the page, or gone from it.
    pub fn shown(&self, whose: &Whose, there: bool) {
        self.boxes.update_value(|b| match b.iter().position(|b| b == whose) {
            None if there => b.push(whose.clone()),
            Some(at) if !there => { b.swap_remove(at); }
            _ => {}
        });
    }

    /// What's come back to a box, taken by it.
    pub fn taken(&self, whose: &Whose) -> Vec<Back> {
        if !self.back.with(|b| b.iter().any(|b| b.to == *whose)) { return Vec::new(); }
        let taken: Vec<_> = self.back.try_update(|b| b.extract_if(.., |b| b.to == *whose).collect()).unwrap_or_default();
        taken.iter().filter(|b| !b.id.is_empty()).for_each(|b| self.gone(&b.id));
        taken
    }

    fn key(&self, id: &str) -> String {
        self.account.with_value(|account| format!("{KEY}{account}.{id}"))
    }

    /// Kept in the browser, its place in line with it (more than it has room for: sent all the same).
    fn keep(&self, message: &Unanswered, asked_by: Option<&str>) {
        if let (Some(storage), Ok(json)) = (crate::app::storage(), serde_json::to_string(&(rt::now(), message, asked_by))) {
            let _ = storage.set_item(&self.key(&message.id), &json);
        }
    }

    fn kept(&self) -> Vec<(Unanswered, Option<String>)> {
        let Some(storage) = crate::app::storage() else { return Vec::new() };
        let ours = self.key("");
        let mut kept: Vec<(f64, Unanswered, Option<String>)> = keys(&storage).filter(|k| k.starts_with(&ours))
            .filter_map(|k| serde_json::from_str(&storage.get_item(&k).ok()??).ok()).collect();
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
        kept.into_iter().map(|(_, m, by)| (m, by)).collect()
    }
}

fn inline(attached: &Attached) -> Option<Attachment> {
    if let Attached::Inline(a) = attached { Some(a.clone()) } else { None }
}

fn keys(storage: &web_sys::Storage) -> impl Iterator<Item = String> + use<> {
    let keys: Vec<_> = (0..storage.length().unwrap_or(0)).filter_map(|n| storage.key(n).ok().flatten()).collect();
    keys.into_iter()
}

/// Signed out: nothing written here left in the browser.
pub fn forget(storage: &web_sys::Storage) {
    for key in keys(storage).filter(|k| k.starts_with(KEY)) {
        let _ = storage.remove_item(&key);
    }
}

/// What's said under a message its host hasn't confirmed it has, and whether it can be cancelled: going, its files are
/// still on their way.
pub fn unconfirmed(shell: &Shell, on: String, id: String, named: String, going: Signal<bool>) -> Memo<Option<(String, bool)>> {
    let shell = shell.clone();
    Memo::new(move |_| shell.read(|app| {
        // (its files still going: it's not been given to its host at all)
        let going = going.get();
        client_core::resend::unconfirmed(app, &on, &id, &named).map(|(why, there)| (why, !there || going))
            .or(going.then(|| (String::new(), true)))
    }))
}

/// unconfirmed, drawn, with Cancel.
#[component]
pub fn Under(id: String, said: Memo<Option<(String, bool)>>) -> impl IntoView {
    let (shell, outgoing) = (crate::app::shell(), outgoing());
    move || said.get().map(|(why, cancels)| {
        let (shell, id) = (shell.clone(), id.clone());
        view! {
            <div class="unconfirmed dim-label caption" role="status">{why}
                {cancels.then(|| view! {
                    <button type="button" class="link-button" title=say("unanswered.cancel_tip", &[])
                        on:click=move |_| outgoing.cancel(&shell, &id)>{say("common.cancel", &[])}</button>
                })}
            </div>
        }
    })
}

/// Messages on their way, each as the chat shows what you say, and under one its host hasn't confirmed it has, that and
/// Cancel.
#[component]
pub fn Unsent(#[prop(into)] messages: Signal<Vec<Going>>) -> impl IntoView {
    let shell = crate::app::shell();
    let outgoing = outgoing();
    view! {
        <For each=move || messages.get() key=|g| g.message.id.clone() children=move |g| {
            let (id, on) = (g.message.id.clone(), host(&g.message.to).to_owned());
            let files = {
                let id = id.clone();
                Memo::new(move |_| outgoing.files.with(|f| f.iter().filter(|(m, ..)| *m == id).map(|(_, f, done)| (f.clone(), *done)).collect::<Vec<_>>()))
            };
            let under = unconfirmed(&shell, on, id.clone(), g.message.named.clone(), Signal::derive(move || files.with(|f| !f.is_empty())));
            let pictures = g.message.files.iter().cloned().filter_map(KeptFile::attached).filter_map(|a| inline(&a))
                .filter(|a| a.media_type.starts_with("image/"))
                .map(|a| view! { <img src=format!("data:{};base64,{}", a.media_type, STANDARD.encode(&a.data)) alt=""/> }).collect::<Vec<_>>();
            let words = g.message.text.clone();
            view! {
                <div class="message unsent">
                    {(!pictures.is_empty()).then(|| view! { <div class="message user sent-pictures">{pictures}</div> })}
                    {(!words.trim().is_empty()).then(|| view! {
                        <div class="message user"><crate::markdownview::Markdown source=words class="user-bubble"/></div>
                    })}
                    {move || files.get().into_iter().map(|(f, done)| {
                        let part = if f.size == 0 { 100. } else { done as f64 * 100. / f.size as f64 };
                        view! {
                            <div class="message user"><div class="attachment-chip going" role="status">
                                <Icon name="x-office-document-symbolic"/>
                                <span>{progress_said(&f.name, done, f.size)}</span>
                                <div class="going-part" style=format!("width: {part:.1}%")></div>
                            </div></div>
                        }
                    }).collect::<Vec<_>>()}
                    <Under id=id said=under/>
                </div>
            }
        }/>
    }
}
