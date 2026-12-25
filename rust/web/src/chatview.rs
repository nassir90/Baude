//! The open chat (the GTK frontend's chat pane): its transcript as client-core's blocks (what you
//! said in a bubble, Claude's replies and thinking as markdown, tool calls as cards), kept at the bottom while
//! you're there, and the box to write the next message in.
//!
//! A long chat streams in without being drawn again: blocks that have settled keep their DOM, only the ones
//! still streaming at the end are replaced, and the list is drawn in runs so a change re-diffs one run.

use std::sync::Arc;

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    resend::SentTo,
    state::HostItem,
};
use leptos::prelude::*;

use crate::{app::shell, toolcards::cards, transcript::{Column, Item, Transcript}};

#[derive(Default)]
struct Kept {
    chat: Option<HostItem>,
    history: ChatHistory,
    rebuilds: u64,
    /// How many of the blocks had settled at the last update: those never change till a rebuild.
    settled: usize,
    column: Column,
}

#[component]
pub fn ChatPane() -> impl IntoView {
    let shell = shell();
    // (an ask of this chat's being replied to from its box: what's sent goes to it, not the chat)
    let replying = RwSignal::new(None::<client_core::inbox::AskRef>);
    provide_context(replying);
    Effect::new(move |previous: Option<Option<HostItem>>| {
        let chat = shell_view_chat();
        if previous.is_some_and(|p| p != chat) {
            replying.set(None);
        }
        chat
    });
    let kept = StoredValue::new(Kept::default());
    let blocks = RwSignal::new(Vec::<Item>::new());
    let cards = cards();
    {
        let shell = shell.clone();
        Effect::new(move |_| {
            let chat = shell.view.with(|v| v.selected_chat.clone());
            let updated = shell.read(|app| {
                let transcript = chat
                    .as_ref()
                    .and_then(|item| app.hosts.remotes.get(&item.host)?.transcripts.get(&item.id));
                kept.try_update_value(|kept| take_in(kept, chat.as_ref(), transcript))
                    .unwrap_or(false)
            });
            if updated {
                blocks.set(kept.with_value(|kept| kept.column.items().to_vec()));
                cards.published.set(kept.with_value(|kept| {
                    let of = |(id, info): &(Option<String>, client_core::side_panel::artifacts::Artifact)| Some((id.clone()?, (info.title(), info.url.clone())));
                    kept.history.publications.values().filter_map(of).collect()
                }));
            }
        });
    }
    // (what its agent asks, opened where it's asked, and the asks no call shown waits on)
    Effect::new(move |_| {
        blocks.track();
        let chat = cards.chat.get();
        cards.asks.with(|asks| kept.with_value(|kept| if kept.chat == chat { cards.take_asks(kept.column.shown(), asks) }));
    });
    // (none till its transcript's here to its end: the call it's about may be in what's still to come)
    let read = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let Some(chat) = cards.chat.get() else { return false };
            shell.read(|app| {
                let Some(t) = app.hosts.remotes.get(&chat.host).and_then(|r| r.transcripts.get(&chat.id)) else { return false };
                t.held().map_or(t.size == 0 && !t.live.is_empty(), |(_, end)| end >= t.size)
            })
        })
    };
    let unplaced = Memo::new(move |_| {
        blocks.track();
        if !read.get() || kept.with_value(|kept| kept.chat != cards.chat.get()) {
            return Vec::new();
        }
        cards.asks.with(|asks| kept.with_value(|kept| client_core::tool_view::unplaced_asks(kept.column.shown(), asks).into_iter().cloned().collect::<Vec<_>>()))
    });
    {
        let shell = shell.clone();
        Effect::new(move |_| {
            blocks.track();
            let cut = cards.chat.get().and_then(|c| shell.read(|app| {
                let session = app.session(&c)?;
                Some(kept.with_value(|kept| kept.history.cut_tasks(session)))
            })).unwrap_or_default();
            if cards.cut.with_untracked(|was| *was != cut) {
                cards.cut.set(cut);
            }
        });
    }
    // (what's on its way to it, till its transcript shows it: said, and to be queued)
    let going = {
        let (shell, outgoing) = (shell.clone(), crate::outgoing::outgoing());
        Signal::derive(move || {
            blocks.track();
            let Some(chat) = shell.view.with(|v| v.selected_chat.clone()) else { return Default::default() };
            let (mut said, mut waiting) = shell.read(|app| outgoing.shown_in(app, &chat));
            kept.with_value(|kept| {
                said.retain(|g| !kept.history.shows_turn(&g.message.id));
                waiting.retain(|t| !kept.history.shows_turn(&t.id));
            });
            (said, waiting)
        })
    };
    let unsent = Signal::derive(move || going.get().0);
    let waiting = Signal::derive(move || going.get().1);
    let shows = Callback::new(move |id: String| {
        blocks.track();
        kept.with_value(|kept| kept.history.shows_turn(&id))
    });
    let moving = {
        let shell = shell.clone();
        Callback::new(move |()| {
            let Some(chat) = cards.chat.get_untracked() else { return Vec::new() };
            let moves = shell.network.read(|app| app.session(&chat).is_some_and(client_core::chat::moves_to_background));
            let ours = kept.with_value(|kept| kept.chat.as_ref() == Some(&chat));
            if !moves || !ours { return Vec::new(); }
            cards.asks.with_untracked(|asks| kept.with_value(|kept| kept.history.backgroundable(asks)))
        })
    };
    let title = {
        let shell = shell.clone();
        Signal::derive(move || {
            let chat = shell.view.with(|v| v.selected_chat.clone())?;
            shell.read(|app| app.session(&chat).map(client_core::desktop::chat_title))
        })
    };
    view! {
        <section class="chat-pane" aria-label=move || title.get().unwrap_or_default()>
            <Show
                when=move || shell.view.with(|v| v.selected_chat.is_some())
                fallback=|| view! { <div class="chat-empty"></div> }
            >
                <Transcript items=blocks>
                    <crate::outgoing::Unsent messages=unsent/>
                    {move || cards.chat.get().map(|chat| view! { <crate::queue::Queue chat=chat waiting=waiting shown=shows moving=moving/> })}
                </Transcript>
                <crate::askcards::Unplaced asks=unplaced/>
                <ChatComposer/>
            </Show>
        </section>
    }
}

fn shell_view_chat() -> Option<HostItem> {
    shell().view.with(|v| v.selected_chat.clone())
}

/// Takes in what came of the open chat's transcript since; true if what's drawn changed.
fn take_in(
    kept: &mut Kept,
    chat: Option<&HostItem>,
    transcript: Option<&client_core::state::Transcript>,
) -> bool {
    if kept.chat.as_ref() != chat || transcript.is_none() {
        let had = !kept.column.drawn().is_empty();
        *kept = Kept { chat: chat.cloned(), column: std::mem::take(&mut kept.column).emptied(), ..Kept::default() };
        if transcript.is_none() {
            return had;
        }
    }
    let Some(transcript) = transcript else {
        return false;
    };
    if !kept.history.update(transcript) && !kept.column.drawn().is_empty() {
        return false;
    }
    let history = &kept.history;
    // Blocks that had settled keep their keys (and their DOM) unless the transcript was read again from the start.
    // A call still waiting on its result, or gone on in the background, isn't settled: what it comes to fills it in
    // later. Those after it that haven't changed keep theirs all the same.
    let waiting = kept
        .column
        .drawn()
        .iter()
        .position(|d| matches!(d.block.as_ref(), ChatBlock::Tool(tool) if tool.output.is_none() || tool.in_background()))
        .unwrap_or(usize::MAX);
    let keep = if history.rebuilds != kept.rebuilds {
        0
    } else {
        kept.settled
            .min(history.settled())
            .min(kept.column.drawn().len())
            .min(waiting)
            // (one changed where it is: a compaction that's over, a task's result told in full)
            .min(history.touched.first().copied().unwrap_or(usize::MAX))
    };
    kept.rebuilds = history.rebuilds;
    kept.settled = history.settled();
    kept.column.take(keep, &history.blocks, |block| Arc::new(block.clone()));
    true
}

/// The chat's box: what's sent goes to the chat, or, while an ask of the chat's is being
/// replied to, to that ask in words, its line over the box saying so.
#[component]
fn ChatComposer() -> impl IntoView {
    let shell = shell();
    let chat = Memo::new(move |_| shell_view_chat());
    let replying = expect_context::<RwSignal<Option<client_core::inbox::AskRef>>>();
    let mac = web_sys::window()
        .and_then(|w| w.navigator().platform().ok())
        .is_some_and(|platform| platform.starts_with("Mac"));
    let tip = say(
        "composer.send",
        &[(
            "key",
            say(
                if mac {
                    "composer.send_key_mac"
                } else {
                    "composer.send_key"
                },
                &[],
            )
            .into(),
        )],
    );
    let outgoing = crate::outgoing::outgoing();
    let send: crate::composerview::OnSend = std::sync::Arc::new(move |words, files| {
        let Some(chat) = shell.view.with_untracked(|v| v.selected_chat.clone()) else { return };
        let from = crate::boxdraft::Whose::chat(&chat);
        let (to, home) = match replying.get_untracked() {
            Some(ask) => {
                replying.set(None);
                (SentTo::Ask(ask.item()), Some(chat))
            }
            None => (SentTo::Chat(chat), None),
        };
        outgoing.send(&shell, to, home, from, words, files, None);
    });
    view! {
        <div class="reply-bar" hidden=move || replying.with(Option::is_none)>
            <crate::widgets::Icon name="mail-reply-sender-symbolic"/>
            <span class="row-title dim-label">{move || replying.get().map(|a| a.tab_title())}</span>
            <crate::widgets::IconButton icon="window-close-symbolic" tip=say("inbox.reply_off", &[]) on_click=move || replying.set(None)/>
        </div>
        {move || {
            // (the chat's draft, kept by its host: a box of its own for each chat, made again only as the chat changes)
            let whose = chat.get().as_ref().map(crate::boxdraft::Whose::chat);
            view! { <crate::composerview::Composer label=say("composer.label", &[]) send_tip=tip.clone() send=send.clone() draft=whose/> }
        }}
    }
}
