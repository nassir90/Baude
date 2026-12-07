//! The open chat (chatview.py, the GTK frontend's chat pane): its transcript as client-core's blocks (what you
//! said in a bubble, Claude's replies and thinking as markdown, tool calls as cards), kept at the bottom while
//! you're there, and the box to write the next message in.
//!
//! A long chat streams in without being drawn again: blocks that have settled keep their DOM, and only the ones
//! still streaming at the end are replaced.

use std::sync::Arc;

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    state::HostItem,
};
use leptos::{html, prelude::*, task::spawn_local};

use crate::{app::shell, markdownview::Markdown, toolcards::ToolCard};

/// A block drawn, under a key that changes only when the block does.
type Drawn = (u64, Arc<ChatBlock>);

#[derive(Default)]
struct Kept {
    chat: Option<HostItem>,
    history: ChatHistory,
    rebuilds: u64,
    drawn: Vec<Drawn>,
    next_key: u64,
}

#[component]
pub fn ChatPane() -> impl IntoView {
    let shell = shell();
    let kept = StoredValue::new(Kept::default());
    let blocks = RwSignal::new(Vec::<Drawn>::new());
    let list = NodeRef::<html::Div>::new();
    let at_bottom = StoredValue::new(true);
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
                if at_bottom.get_value()
                    && let Some(list) = list.get_untracked()
                {
                    request_animation_frame(move || list.set_scroll_top(list.scroll_height()));
                }
            }
        });
    }
    let on_scroll = move |_| {
        if let Some(list) = list.get_untracked() {
            at_bottom
                .set_value(list.scroll_height() - list.scroll_top() - list.client_height() < 24);
        }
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
                <div class="chat-scroll" node_ref=list on:scroll=on_scroll role="log" aria-live="polite">
                    <div class="chat-column">
                        <For
                            each=move || blocks.get()
                            key=|(key, _)| *key
                            children=|(_, block)| draw_block(&block)
                        />
                    </div>
                </div>
                <Composer/>
            </Show>
        </section>
    }
}

/// Takes in what came of the open chat's transcript since; true if what's drawn changed.
fn take_in(
    kept: &mut Kept,
    chat: Option<&HostItem>,
    transcript: Option<&client_core::state::Transcript>,
) -> bool {
    if kept.chat.as_ref() != chat || transcript.is_none() {
        let had = !kept.drawn.is_empty();
        kept.chat = chat.cloned();
        kept.history = ChatHistory::default();
        kept.rebuilds = 0;
        kept.drawn.clear();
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
    // Blocks before the stream's keep their keys unless the transcript was read again from the start.
    let keep = if history.rebuilds != kept.rebuilds {
        0
    } else {
        kept.drawn
            .iter()
            .zip(&history.blocks)
            .take(history.settled())
            .take_while(|((_, drawn), block)| drawn.as_ref() == *block)
            .count()
    };
    kept.rebuilds = history.rebuilds;
    kept.drawn.truncate(keep);
    for block in &history.blocks[keep..] {
        kept.next_key += 1;
        kept.drawn.push((kept.next_key, Arc::new(block.clone())));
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
    let send = {
        let shell = shell.clone();
        move || {
            let message = text.get_untracked();
            if message.trim().is_empty() {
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
        <form class="composer" on:submit=move |e| { e.prevent_default(); send(); }>
            <textarea
                rows="1"
                aria-label=say("composer.label", &[])
                prop:value=text
                on:input=move |e| text.set(event_target_value(&e))
                on:keydown=on_key
            ></textarea>
            <button type="submit" class="suggested-action circular send" title=send_tip.clone() aria-label=send_tip>
                <crate::widgets::Icon name="go-up-symbolic"/>
            </button>
        </form>
    }
}
