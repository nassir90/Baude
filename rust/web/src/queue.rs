//! What waits under a chat's conversation, grey, at the right as what you say is: the answers its host holds for it,
//! then the messages queued while its agent works, sent as its turn ends. Each has its buttons beside it with the
//! pointer on it (always, on a touch screen).

use std::collections::BTreeSet;

use client_core::{
    copy::say,
    held::{Held, held, held_msg, sender_of},
    state::HostItem,
    wire::types::{HeldReply, QueuedMessage},
};
use leptos::prelude::*;

use crate::{
    app::shell,
    markdownview::Markdown,
    outgoing::{Under, outgoing, unconfirmed},
    widgets::{Icon, IconButton},
};

/// One grey message: who it's from, if not you, over its words, and its buttons beside it.
#[component]
fn Waiting(from: Option<String>, words: String, children: Children) -> impl IntoView {
    view! {
        <div class="message user waiting">
            {children()}
            <div class="user-bubble">
                {from.map(|from| view! { <div class="caption dim-label waiting-from">{from}</div> })}
                <Markdown source=words/>
            </div>
        </div>
    }
}

/// `waiting`: those not in its host's queue yet. `moving`: the calls running in the chat that Send now moves to the
/// background first.
#[component]
pub fn Queue(
    chat: HostItem,
    #[prop(into)] waiting: Signal<Vec<QueuedMessage>>,
    /// Whether the chat shows a message said already.
    shown: Callback<String, bool>,
    moving: Callback<(), Vec<String>>,
) -> impl IntoView {
    let (shell, outgoing) = (shell(), outgoing());
    let chat = StoredValue::new(chat);
    let queued = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let mut queued = shell.read(|app| client_core::queue::queued(app, &chat.get_value()));
            // (sent before its queue's heard to be without it: the conversation has it)
            queued.retain(|turn| !shown.run(turn.id.clone()));
            queued.extend(waiting.get());
            queued
        })
    };
    // (its subscription disabled or used up: its host holds them till it's back)
    let asleep = {
        let shell = shell.clone();
        Memo::new(move |_| shell.read(|app| app.session(&chat.get_value()).is_some_and(|c| client_core::account_picker::asleep(c, None))))
    };
    view! {
        <HeldFor chat=chat/>
        <For each=move || queued.get() key=|turn| (turn.id.clone(), turn.text.clone()) children=move |turn| {
            let (id, words) = (StoredValue::new(turn.id.clone()), StoredValue::new(turn.text.clone()));
            let on = chat.with_value(|c| c.host.clone());
            let named = shell.read(|app| app.hosts.remotes.get(&on).and_then(|r| r.label()).map(str::to_owned)).unwrap_or_default();
            let under = unconfirmed(&shell, on, turn.id.clone(), named, Signal::stored(false));
            let from = turn.sender.flatten().map(|from| sender_of(&from).from_line().join(" · "));
            let shell = StoredValue::new(shell.clone());
            // (changed by its id: what it says, by what's there now)
            let change = move |act: fn(&crate::outgoing::Outgoing, &crate::app::Shell, &HostItem, String, String, Callback<(), Vec<String>>)| {
                act(&outgoing, &shell.get_value(), &chat.get_value(), id.get_value(), words.get_value(), moving)
            };
            view! {
                <Waiting from=from words=turn.text>
                    // (none on one its host hasn't confirmed: it's still being sent)
                    <Show when=move || under.with(Option::is_none)>
                        <div class="waiting-buttons">
                            <IconButton icon="window-close-symbolic" tip=say("chat_turns.queued_delete", &[])
                                on_click=move || change(|out, shell, chat, id, _, _| out.delete(shell, chat, &id))/>
                            <IconButton icon="arrow-up" tip=say("chat_turns.queued_send_now", &[])
                                on_click=move || change(|out, shell, chat, id, _, moving| out.send_now(shell, chat, &id, moving.run(())))/>
                            <IconButton icon="view-refresh-symbolic" tip=say("chat_turns.queued_edit", &[])
                                on_click=move || change(|out, shell, chat, id, words, _| out.edit(shell, chat, &id, words))/>
                        </div>
                    </Show>
                    <Show when=move || asleep.get()>
                        <span class="waiting-asleep" role="img" title=say("chat_turns.queued_asleep", &[]) aria-label=say("chat_turns.queued_asleep", &[])>
                            <Icon name="baude-sleeping-symbolic"/>
                        </span>
                    </Show>
                </Waiting>
                <Under id=turn.id said=under/>
            }
        }/>
    }
}

/// The answers a chat's host holds for it: sent to its agent, or dropped.
#[component]
fn HeldFor(chat: StoredValue<HostItem>) -> impl IntoView {
    let (shell, outgoing) = (shell(), outgoing());
    // (sent or dropped: out of sight, its host's list a moment behind)
    let going = RwSignal::new(BTreeSet::<String>::new());
    let shown = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let mut all = shell.read(|app| held(app, &chat.get_value()));
            going.with(|going| all.retain(|h| !going.contains(&h.id)));
            all
        })
    };
    let shell = StoredValue::new(shell);
    let change = move |id: String, send: bool| {
        if !going.try_update(|g| g.insert(id.clone())).unwrap_or(false) { return; }
        let (shell, chat) = (shell.get_value(), chat.get_value());
        client_core::rt::detach(async move {
            let answer = match shell.network.client(&chat.host) {
                Some(client) => client.call::<_, HeldReply>(&held_msg(&chat.id, &id, send)).await.map(drop).map_err(|e| e.to_string()),
                None => Err(say("sidebar.no_connection", &[])),
            };
            if let Err(why) = answer {
                going.try_update(|g| g.remove(&id));
                outgoing.said_why(&chat, say(if send { "held_send.not_sent" } else { "held_send.not_deleted" }, &[("why", why.into())]));
            }
        });
    };
    view! {
        <For each=move || shown.get() key=|h| (h.id.clone(), h.said.clone()) children=move |h: Held| {
            let id = StoredValue::new(h.id);
            view! {
                <Waiting from=Some(h.sender.from_line().join(" · ")) words=h.said>
                    <div class="waiting-buttons">
                        <IconButton icon="window-close-symbolic" tip=say("held.delete", &[]) on_click=move || change(id.get_value(), false)/>
                        <IconButton icon="arrow-up" tip=say("held.send", &[]) on_click=move || change(id.get_value(), true)/>
                    </div>
                </Waiting>
            }
        }/>
    }
}
