//! What the page's boxes send, on its way (BaudeInternal#754): out of its box and shown as said from the moment it's
//! sent, and sent till its host answers, by the id it has (client-core's resend), so one its host took is taken once.
//! Each chat's, and each ask's, go one at a time and in order. Kept in the browser till they're answered for, so a
//! page loaded again goes on with them. Only one its host refuses, or that's cancelled, comes back to its box.

use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use client_core::{
    connection::Error,
    copy::say,
    inboxask::Attachment,
    resend::{Sent, SentTo, Unanswered},
    rt,
    state::HostItem,
};
use leptos::prelude::*;

use crate::{app::Shell, boxdraft::Whose};

/// What to do once its host has it.
type Done = Arc<dyn Fn() + Send + Sync>;

#[derive(Clone)]
pub struct Going {
    pub message: Unanswered,
    /// The box it was written in.
    from: Whose,
    /// Its host's name, for till the page has heard from it.
    name: String,
    /// Sent before the page was loaded.
    again: bool,
    done: Option<Done>,
}

/// One come back: its words and files, for its box, and why (none: cancelled).
#[derive(Clone)]
pub struct Back {
    id: String,
    pub to: Whose,
    pub words: String,
    pub files: Vec<Attachment>,
    pub why: Option<String>,
}

#[derive(Clone, Copy)]
pub struct Outgoing {
    going: RwSignal<Vec<Going>>,
    back: RwSignal<Vec<Back>>,
    /// Each line's message being sent, by where it goes: let go of, it's no longer sent.
    sending: StoredValue<Vec<(SentTo, rt::Task)>, LocalStorage>,
    /// Whose sign-in it is: another's messages aren't sent as theirs.
    account: StoredValue<String>,
}

const KEY: &str = "baude.unsent.";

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

impl Outgoing {
    /// The page's, with what was on its way as it was last left.
    pub fn new(account: String, shell: &Shell) -> Self {
        let this = Self {
            going: RwSignal::new(Vec::new()),
            back: RwSignal::new(Vec::new()),
            sending: StoredValue::new_local(Vec::new()),
            account: StoredValue::new(account),
        };
        for (name, message) in this.kept() {
            let from = match (&message.to, &message.chat) {
                (SentTo::Chat(chat), _) | (SentTo::Ask(_), Some(chat)) => Whose { host: chat.host.clone(), field: "session", key: chat.id.clone() },
                (SentTo::Ask(ask), None) => Whose { host: ask.host.clone(), field: "ask", key: ask.id.clone() },
            };
            let to = message.to.clone();
            this.going.update(|g| g.push(Going { message, from, name, again: true, done: None }));
            this.pump(shell, &to);
        }
        this
    }

    /// Words, with what's attached, on their way from a box. chat: a reply's, written in that chat's box.
    pub fn send(&self, shell: &Shell, to: SentTo, chat: Option<HostItem>, from: Whose, words: String, files: Vec<Attachment>, done: Option<Done>) {
        let message = Unanswered {
            id: client_core::queue::message(&words).id,
            to: to.clone(),
            text: words,
            queued: false,
            chat,
            files: files.into_iter().map(Into::into).collect(),
        };
        let name = shell.network.read(|app| label(app, host(&to))).unwrap_or_else(|| host(&to).to_owned());
        self.keep(&name, &message);
        self.going.update(|g| g.push(Going { message, from, name, again: false, done }));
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
        let Some(next) = self.going.with_untracked(|g| g.iter().find(|g| g.message.to == *to).cloned()) else { return };
        let (this, shell, line) = (*self, shell.clone(), to.clone());
        let task = rt::spawn(async move {
            let files: Vec<_> = next.message.files.iter().cloned().filter_map(client_core::resend::KeptFile::attachment).collect();
            let given = Arc::new((next.message.clone(), files));
            let sent = Sent {
                host: host(&next.message.to),
                id: &next.message.id,
                again: next.again,
                needs_once: matches!(next.message.to, SentTo::Ask(_)),
            };
            let there = shell.network.client(sent.host).is_some();
            let answer = shell.network.answered(sent, |client, once| {
                let given = given.clone();
                async move {
                    let (m, files) = &*given;
                    match &m.to {
                        SentTo::Chat(chat) => client.send_chat_as(&chat.id, &m.id, &m.text, files).await,
                        SentTo::Ask(ask) => client.inbox_say_as(&ask.id, once.then_some(&m.id), &m.text, files).await,
                    }
                }
            }).await;
            this.answered(&shell, next, given.1.clone(), answer, there);
        });
        self.sending.update_value(|s| s.push((line, task)));
    }

    fn answered(&self, shell: &Shell, sent: Going, files: Vec<Attachment>, answer: Result<(), Error>, there: bool) {
        let m = &sent.message;
        match answer {
            Ok(()) => {
                // (its host tells only the chat's other windows: shown here at once, till its transcript has it. One
                // its host holds for its subscription is listed in its queue, not shown as said)
                if let SentTo::Chat(chat) = &m.to {
                    let held = shell.network.read(|app| app.session(chat).is_some_and(|c| client_core::account_picker::asleep(c, None)));
                    if !held {
                        shell.network.said_with(&chat.host, &chat.id, &m.id, &m.text, &files);
                    }
                }
                self.gone(&m.id);
                if let Some(done) = &sent.done {
                    done();
                }
            }
            Err(why) => {
                // (still kept in the browser: its box may not be on the page)
                self.going.update(|g| g.retain(|g| g.message.id != m.id));
                let why = if there || sent.again { why.to_string() } else { say("server.host_offline", &[]) };
                self.back.update(|b| b.push(Back { id: m.id.clone(), to: sent.from.clone(), words: m.text.clone(), files, why: Some(why) }));
            }
        }
        self.next(shell, &m.to);
    }

    /// No longer on its way: neither shown nor kept.
    fn gone(&self, id: &str) {
        self.going.update(|g| g.retain(|g| g.message.id != id));
        if let Some(storage) = crate::app::storage() {
            let _ = storage.remove_item(&self.key(id));
        }
    }

    /// The line's message is done with: the one after it.
    fn next(&self, shell: &Shell, to: &SentTo) {
        self.sending.update_value(|s| s.retain(|(line, _)| line != to));
        self.pump(shell, to);
    }

    /// Cancel, under one not confirmed: no longer sent, and back in its box.
    pub fn cancel(&self, shell: &Shell, id: &str) {
        let Some(sent) = self.going.with_untracked(|g| g.iter().find(|g| g.message.id == id).cloned()) else { return };
        self.gone(id);
        let files = sent.message.files.into_iter().filter_map(client_core::resend::KeptFile::attachment).collect();
        self.back.update(|b| b.push(Back { id: id.to_owned(), to: sent.from, words: sent.message.text, files, why: None }));
        self.next(shell, &sent.message.to);
    }

    /// What's come back to a box, taken by it.
    pub fn taken(&self, whose: &Whose) -> Vec<Back> {
        if !self.back.with(|b| b.iter().any(|b| b.to == *whose)) { return Vec::new(); }
        let taken: Vec<_> = self.back.try_update(|b| b.extract_if(.., |b| b.to == *whose).collect()).unwrap_or_default();
        taken.iter().for_each(|b| self.gone(&b.id));
        taken
    }

    fn key(&self, id: &str) -> String {
        self.account.with_value(|account| format!("{KEY}{account}.{id}"))
    }

    /// Kept in the browser, its place in line with it (more than it has room for: sent all the same).
    fn keep(&self, name: &str, message: &Unanswered) {
        if let (Some(storage), Ok(json)) = (crate::app::storage(), serde_json::to_string(&(rt::now(), name, message))) {
            let _ = storage.set_item(&self.key(&message.id), &json);
        }
    }

    fn kept(&self) -> Vec<(String, Unanswered)> {
        let Some(storage) = crate::app::storage() else { return Vec::new() };
        let ours = self.key("");
        let mut kept: Vec<(f64, String, Unanswered)> = keys(&storage).filter(|k| k.starts_with(&ours))
            .filter_map(|k| serde_json::from_str(&storage.get_item(&k).ok()??).ok()).collect();
        kept.sort_by(|a, b| a.0.total_cmp(&b.0));
        kept.into_iter().map(|(_, name, m)| (name, m)).collect()
    }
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

/// Messages on their way, each as the chat shows what you say, and under one its host hasn't confirmed it has, that and
/// Cancel.
#[component]
pub fn Unsent(#[prop(into)] messages: Signal<Vec<Going>>) -> impl IntoView {
    let shell = crate::app::shell();
    let outgoing = outgoing();
    view! {
        <For each=move || messages.get() key=|g| g.message.id.clone() children=move |g| {
            let (id, on) = (g.message.id.clone(), host(&g.message.to).to_owned());
            let under = {
                let (shell, id, kept) = (shell.clone(), id.clone(), g.name.clone());
                Memo::new(move |_| shell.read(|app| {
                    if !app.unanswered.contains(&id) { return None; }
                    let name = label(app, &on).unwrap_or_else(|| kept.clone());
                    let there = app.hosts.remotes.get(&on).is_some_and(|r| r.client.is_some());
                    Some((say(if there { "unanswered.slow" } else { "unanswered.lost" }, &[("host", name.into())]), !there))
                }))
            };
            let pictures = g.message.files.iter().cloned().filter_map(client_core::resend::KeptFile::attachment)
                .filter(|a| a.media_type.starts_with("image/"))
                .map(|a| view! { <img src=format!("data:{};base64,{}", a.media_type, STANDARD.encode(&a.data)) alt=""/> }).collect::<Vec<_>>();
            let words = g.message.text.clone();
            let shell = shell.clone();
            view! {
                <div class="message unsent">
                    {(!pictures.is_empty()).then(|| view! { <div class="message user sent-pictures">{pictures}</div> })}
                    {(!words.trim().is_empty()).then(|| view! {
                        <div class="message user"><crate::markdownview::Markdown source=words class="user-bubble"/></div>
                    })}
                    {move || under.get().map(|(why, cancels)| {
                        let (shell, id) = (shell.clone(), id.clone());
                        view! {
                            <div class="unconfirmed dim-label caption" role="status">{why}
                                {cancels.then(|| view! {
                                    <button type="button" class="link-button" title=say("unanswered.cancel_tip", &[])
                                        on:click=move |_| outgoing.cancel(&shell, &id)>{say("common.cancel", &[])}</button>
                                })}
                            </div>
                        }
                    })}
                </div>
            }
        }/>
    }
}
