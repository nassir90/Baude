//! The open chat (chatview.py, the GTK frontend's chat pane): its transcript as client-core's blocks (what you
//! said in a bubble, Claude's replies and thinking as markdown, tool calls as cards), kept at the bottom while
//! you're there, and the box to write the next message in.
//!
//! A long chat streams in without being drawn again: blocks that have settled keep their DOM, only the ones
//! still streaming at the end are replaced, and the list is drawn in runs so a change re-diffs one run.

use std::sync::Arc;

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    state::HostItem,
};
use leptos::{prelude::*, task::spawn_local};

use crate::{app::shell, markdownview::Markdown, toolcards::ToolCard};

/// A block drawn, under a key that changes only when the block does; equal by its key alone, so telling what
/// changed costs a number's compare, not the text's.
#[derive(Clone)]
struct Drawn(u64, Arc<ChatBlock>);

impl PartialEq for Drawn {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

/// Blocks are drawn in runs of this many: a message streaming in redraws only its run's list, not the chat's.
const RUN: usize = 64;

#[derive(Default)]
struct Kept {
    chat: Option<HostItem>,
    history: ChatHistory,
    rebuilds: u64,
    /// How many of the blocks had settled at the last update: those never change till a rebuild.
    settled: usize,
    drawn: Vec<Drawn>,
    next_key: u64,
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
    let blocks = RwSignal::new(Vec::<Drawn>::new());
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
                blocks.set(kept.with_value(|kept| kept.drawn.clone()));
            }
        });
    }
    let runs = Memo::new(move |_| blocks.with(|blocks| blocks.len().div_ceil(RUN)));
    let title = {
        let shell = shell.clone();
        Signal::derive(move || {
            let chat = shell.view.with(|v| v.selected_chat.clone())?;
            shell.read(|app| app.session(&chat).map(client_core::desktop::chat_title))
        })
    };
    // (the scroller's column runs bottom up, so the browser keeps it at the end as the chat grows, and where
    // you scrolled to when you're further up, with no script reading the layout)
    view! {
        <section class="chat-pane" aria-label=move || title.get().unwrap_or_default()>
            <Show
                when=move || shell.view.with(|v| v.selected_chat.is_some())
                fallback=|| view! { <div class="chat-empty"></div> }
            >
                <div class="chat-scroll" role="log" aria-live="polite">
                    <div class="chat-column">
                        <For
                            each=move || 0..runs.get()
                            key=|run| *run
                            children=move |run| view! { <Run run=run blocks=blocks/> }
                        />
                    </div>
                </div>
                <Composer/>
            </Show>
        </section>
    }
}

/// One run of RUN blocks, redrawn only when a block in it changes.
#[component]
fn Run(run: usize, blocks: RwSignal<Vec<Drawn>>) -> impl IntoView {
    let part = Memo::new(move |_| {
        blocks.with(|blocks| {
            let start = (run * RUN).min(blocks.len());
            blocks[start..(start + RUN).min(blocks.len())].to_vec()
        })
    });
    // (a run of its own box, so the browser lays out and paints only the runs in view)
    view! {
        <div class="run">
            <For each=move || part.get() key=|drawn| drawn.0 children=|drawn| draw_block(&drawn.1)/>
        </div>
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
        let had = !kept.drawn.is_empty();
        *kept = Kept {
            chat: chat.cloned(),
            next_key: kept.next_key,
            ..Kept::default()
        };
        if transcript.is_none() {
            return had;
        }
    }
    let Some(transcript) = transcript else {
        return false;
    };
    if !kept.history.update(transcript) && !kept.drawn.is_empty() {
        return false;
    }
    let history = &kept.history;
    // Blocks that had settled keep their keys (and their DOM) unless the transcript was read again from the start.
    // A tool call still waiting on its result isn't settled: its result fills it in later, so it's drawn again then.
    let waiting = kept
        .drawn
        .iter()
        .position(|Drawn(_, block)| matches!(block.as_ref(), ChatBlock::Tool(tool) if tool.output.is_none()))
        .unwrap_or(usize::MAX);
    let keep = if history.rebuilds != kept.rebuilds {
        0
    } else {
        kept.settled
            .min(history.settled())
            .min(kept.drawn.len())
            .min(waiting)
    };
    kept.rebuilds = history.rebuilds;
    kept.settled = history.settled();
    kept.drawn.truncate(keep);
    for block in &history.blocks[keep..] {
        kept.next_key += 1;
        kept.drawn
            .push(Drawn(kept.next_key, Arc::new(block.clone())));
    }
    true
}

fn draw_block(block: &ChatBlock) -> AnyView {
    match block {
        ChatBlock::User(text) => view! {
            <div class="message user"><Markdown source=text.clone() class="user-bubble"/></div>
        }
        .into_any(),
        ChatBlock::Reply(text) => view! {
            <div class="message reply"><Markdown source=text.clone()/></div>
        }
        .into_any(),
        ChatBlock::Thinking(text) => view! {
            <div class="message"><Markdown source=text.clone() class="thinking"/></div>
        }
        .into_any(),
        ChatBlock::Tool(tool) => {
            view! { <div class="message"><ToolCard tool=tool.clone()/></div> }.into_any()
        }
    }
}

/// The box to write the next message in: Ctrl+Enter (⌘Enter on a Mac) sends, Enter starts a new line, as on
/// the desktop.
#[component]
fn Composer() -> impl IntoView {
    let shell = shell();
    let text = RwSignal::new(String::new());
    let mac = web_sys::window()
        .and_then(|w| w.navigator().platform().ok())
        .is_some_and(|platform| platform.starts_with("Mac"));
    let send_tip = say(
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
    let replying = expect_context::<RwSignal<Option<client_core::inbox::AskRef>>>();
    let note = RwSignal::new(None::<String>);
    let send = {
        let shell = shell.clone();
        move || {
            let message = text.get_untracked();
            if message.trim().is_empty() {
                return;
            }
            if let Some(ask) = replying.get_untracked() {
                let Some(client) = shell.network.client(&ask.host) else {
                    return;
                };
                text.set(String::new());
                replying.set(None);
                note.set(None);
                spawn_local(async move {
                    if let Err(why) = client.inbox_say(&ask.ask.id, &message, &[]).await {
                        if text.get_untracked().is_empty() {
                            text.set(message);
                        }
                        note.set(Some(why.to_string()));
                    }
                });
                return;
            }
            let Some(chat) = shell.view.with_untracked(|v| v.selected_chat.clone()) else {
                return;
            };
            let Some(client) = shell.network.client(&chat.host) else {
                return;
            };
            text.set(String::new());
            spawn_local(async move {
                let _ = client.send_chat(&chat.id, &message).await;
            });
        }
    };
    let on_key = {
        let send = send.clone();
        move |event: leptos::ev::KeyboardEvent| {
            let modifier = if mac {
                event.meta_key()
            } else {
                event.ctrl_key()
            };
            if event.key() == "Enter" && modifier && !event.is_composing() {
                event.prevent_default();
                send();
            }
        }
    };
    view! {
        <div class="reply-bar" hidden=move || replying.with(Option::is_none)>
            <crate::widgets::Icon name="mail-reply-sender-symbolic"/>
            <span class="row-title dim-label">{move || replying.get().map(|a| a.tab_title())}</span>
            <crate::widgets::IconButton icon="window-close-symbolic" tip=say("inbox.reply_off", &[]) on_click=move || replying.set(None)/>
        </div>
        <p class="error composer-note" role="alert" hidden=move || note.with(Option::is_none)>{move || note.get()}</p>
        <form class="composer" on:submit=move |e| { e.prevent_default(); send(); }>
            <textarea
                rows="1"
                aria-label=say("composer.label", &[])
                prop:value=text
                on:input=move |e| text.set(event_target_value(&e))
                on:keydown=on_key
            ></textarea>
            <button type="submit" class="send" title=send_tip.clone() aria-label=send_tip>
                <crate::widgets::Icon name="baude-return-symbolic"/>
            </button>
        </form>
    }
}
