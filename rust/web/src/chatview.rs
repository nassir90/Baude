//! The open chat (the GTK frontend's chat pane): its transcript as client-core's blocks (what you
//! said in a bubble, Claude's replies and thinking as markdown, tool calls as cards), kept at the bottom while
//! you're there, and the box to write the next message in.
//!
//! A long chat streams in without being drawn again: blocks that have settled keep their DOM, only the ones
//! still streaming at the end are replaced, and the list is drawn in runs so a change re-diffs one run.

use std::sync::Arc;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    operators::Person,
    resend::SentTo,
    sender::{Look, Sender},
    state::HostItem,
};
use leptos::prelude::*;

use crate::{app::shell, markdownview::Markdown, toolcards::ToolCard};

/// A block drawn, under a key that changes only when the block does; equal by its key alone, so telling what
/// changed costs a number's compare, not the text's.
#[derive(Clone)]
struct Drawn(u64, Arc<ChatBlock>, Option<Arc<From>>);

/// Whose a message is, where it isn't yours: the person, where it's a person's.
struct From {
    person: Option<Person>,
    sender: Sender,
}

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
    /// Whose its messages are, as its host last said.
    look: Look,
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
                let look = chat.as_ref().map(|item| Look::read(app, item)).unwrap_or_default();
                kept.try_update_value(|kept| take_in(kept, chat.as_ref(), transcript, look))
                    .unwrap_or(false)
            });
            if updated {
                blocks.set(kept.with_value(|kept| kept.drawn.clone()));
            }
        });
    }
    // (what's on its way to it, till its transcript shows it)
    let unsent = {
        let (shell, outgoing) = (shell.clone(), crate::outgoing::outgoing());
        Signal::derive(move || {
            blocks.track();
            let Some(chat) = shell.view.with(|v| v.selected_chat.clone()) else { return Vec::new() };
            let mut going = outgoing.to_chat(&chat);
            going.retain(|g| !kept.with_value(|kept| kept.history.shows_turn(&g.message.id)));
            going
        })
    };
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
                        <crate::outgoing::Unsent messages=unsent/>
                    </div>
                </div>
                <ChatComposer/>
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
            <For each=move || part.get() key=|drawn| drawn.0 children=|drawn| draw_block(&drawn.1, drawn.2.as_deref())/>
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
    look: Look,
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
    let told = kept.look != look;
    kept.look = look;
    if !kept.history.update(transcript) && !kept.drawn.is_empty() && !told {
        return false;
    }
    let history = &kept.history;
    // Blocks that had settled keep their keys (and their DOM) unless the transcript was read again from the start.
    // A tool call still waiting on its result isn't settled: its result fills it in later, so it's drawn again then.
    let waiting = kept
        .drawn
        .iter()
        .position(|Drawn(_, block, _)| matches!(block.as_ref(), ChatBlock::Tool(tool) if tool.output.is_none()))
        .unwrap_or(usize::MAX);
    let keep = if history.rebuilds != kept.rebuilds || told {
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
    let mut theirs = client_core::history::theirs(&kept.look, &history.user_uuids(), &history.blocks);
    for (row, block) in history.blocks.iter().enumerate().skip(keep) {
        kept.next_key += 1;
        let from = theirs.remove(&row).map(|sender| Arc::new(From { person: kept.look.person(&sender), sender }));
        kept.drawn.push(Drawn(kept.next_key, Arc::new(block.clone()), from));
    }
    true
}

/// Pictures sent to the chat.
fn sent(pictures: &[client_core::history::ToolImage]) -> Vec<impl IntoView + use<>> {
    pictures
        .iter()
        .map(|p| {
            let src = format!("data:{};base64,{}", p.media_type, STANDARD.encode(&p.data[..]));
            view! { <img src=src alt=""/> }
        })
        .collect()
}

fn draw_block(block: &ChatBlock, from: Option<&From>) -> AnyView {
    match (block, from) {
        (ChatBlock::User(text), Some(from)) => {
            let said = client_core::sender::words(text).trim().to_owned();
            let (line, tint) = match &from.person {
                Some(p) => (say("operators.from", &[("name", p.name.as_str().into())]), format!("background-color:color-mix(in srgb,{} 15%,transparent)", p.color)),
                None => (from.sender.from_line().join(" · "), "background-color:color-mix(in srgb,currentColor 8%,transparent)".to_owned()),
            };
            view! {
                <div class="message user">
                    <div class="user-bubble" style=tint>
                        <div class="dim caption">{line}</div>
                        <Markdown source=said/>
                    </div>
                </div>
            }
            .into_any()
        }
        _ => draw_own(block),
    }
}

fn draw_own(block: &ChatBlock) -> AnyView {
    match block {
        ChatBlock::StartPrompt { text, images } => view! {
            <div class="message start-prompt">
                <div class="dim caption">{say("chat_turns.started_with_prompt", &[])}</div>
                {(!images.is_empty()).then(|| view! { <div class="sent-pictures">{sent(images)}</div> })}
                <Markdown source=text.clone()/>
                <hr/>
            </div>
        }
        .into_any(),
        ChatBlock::User(text) => view! {
            <div class="message user"><Markdown source=client_core::sender::words(text).to_owned() class="user-bubble"/></div>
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
        ChatBlock::TaskNote(note) => {
            let line = format!("{} · {} — {}", note.what, note.desc, note.ending);
            view! { <div class="message sysnote" class:error=note.failed>{line}</div> }.into_any()
        }
        ChatBlock::InboxReply(reply) => {
            let line = reply.pressed.clone().or_else(|| reply.wrote.clone()).map_or_else(|| reply.title.clone(), |said| format!("{} · {said}", reply.title));
            view! { <div class="message user inbox-reply">{line}</div> }.into_any()
        }
        ChatBlock::ApiError(text) => {
            let rest = text.strip_prefix("API Error").map(str::to_owned);
            match rest {
                Some(rest) => view! { <div class="message error api-error"><b>"API Error"</b>{rest}</div> }.into_any(),
                None => view! { <div class="message error api-error">{text.clone()}</div> }.into_any(),
            }
        }
        ChatBlock::Note(note) => {
            let said = note.text.clone();
            match note.artifact_url.clone().filter(|url| crate::markdownview::safe_link(url)) {
                Some(url) => view! {
                    <div class="message sysnote"><a href=url target="_blank" rel="noopener noreferrer">{said}</a></div>
                }
                .into_any(),
                None => view! { <div class="message sysnote">{said}</div> }.into_any(),
            }
        }
        ChatBlock::Pictures(pictures) => view! { <div class="message user sent-pictures">{sent(pictures)}</div> }.into_any(),
        ChatBlock::Interrupted => view! {
            <div class="message sysnote">{client_core::copy::say("chat_notes.interrupted", &[])}</div>
        }
        .into_any(),
        ChatBlock::Tools(tools) => {
            let line = client_core::history::run_line(tools);
            let cards: Vec<_> = tools.calls().map(|t| view! { <ToolCard tool=t.clone()/> }).collect();
            view! { <div class="message tool-group"><details><summary>{line}</summary>{cards}</details></div> }.into_any()
        }
        ChatBlock::Fold { title, text } => view! {
            <div class="message"><details><summary class="sysnote">{title.clone()}</summary><Markdown source=text.clone()/></details></div>
        }
        .into_any(),
        ChatBlock::Compaction(compaction) => {
            let line = compaction.line();
            let tools = compaction.tools.join(", ");
            let summary = compaction.summary.clone().filter(|s| !s.is_empty());
            view! {
                <div class="message compact-mark" title=client_core::copy::say("compaction.tooltip", &[])>
                    {(!line.is_empty()).then(|| view! { <div class="sysnote compact-line">{line}</div> })}
                    {summary.map(|text| view! {
                        <details><summary class="sysnote" title=tools>{client_core::copy::say("compaction.summary", &[])}</summary>
                        <Markdown source=text/></details>
                    })}
                </div>
            }
            .into_any()
        }
    }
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
        let from = crate::boxdraft::Whose { host: chat.host.clone(), field: "session", key: chat.id.clone() };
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
            let whose = chat.get().map(|c| crate::boxdraft::Whose { host: c.host, field: "session", key: c.id });
            view! { <crate::composerview::Composer label=say("composer.label", &[]) send_tip=tip.clone() send=send.clone() draft=whose/> }
        }}
    }
}
