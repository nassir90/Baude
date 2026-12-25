//! The open chat (the GTK frontend's chat pane): its transcript as client-core's blocks (what you
//! said in a bubble, Claude's replies and thinking as markdown, tool calls as cards), kept at the bottom while
//! you're there, and the box to write the next message in.
//!
//! A long chat streams in without being drawn again: blocks that have settled keep their DOM, only the ones
//! still streaming at the end are replaced, and the list is drawn in runs so a change re-diffs one run.

use std::{collections::HashMap, sync::Arc};

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory, Note, ToolCall, grouped},
    operators::Person,
    resend::SentTo,
    sender::{Look, Sender},
    state::HostItem,
};
use leptos::prelude::*;

use crate::{
    app::shell,
    imageviews::Pictures,
    markdownview::{Markdown, safe_link},
    toolcards::{RunCard, ToolCard, cards},
};

/// A block drawn, under a key that changes only when the block does; equal by its key alone, so telling what
/// changed costs a number's compare, not the text's.
#[derive(Clone)]
pub struct Drawn {
    pub key: u64,
    pub block: Arc<ChatBlock>,
    from: Option<Arc<From>>,
}

/// Whose a message is, where it isn't yours: the person, where it's a person's.
#[derive(PartialEq)]
struct From {
    person: Option<Person>,
    sender: Sender,
}

impl PartialEq for Drawn {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Drawn {
    pub fn tool(&self) -> Option<ToolCall> {
        match self.block.as_ref() {
            ChatBlock::Tool(tool) => Some(tool.clone()),
            _ => None,
        }
    }
}

/// What the transcript's column holds: a block, or two or more calls in a row folded into one line, which keeps its
/// DOM (and what's open in it) as calls join it and finish.
#[derive(Clone)]
enum Item {
    One(Drawn),
    Run { key: u64, id: String, calls: ArcRwSignal<Vec<Drawn>> },
}

impl Item {
    fn key(&self) -> u64 {
        match self {
            Self::One(drawn) => drawn.key,
            Self::Run { key, .. } => *key,
        }
    }
}

impl PartialEq for Item {
    fn eq(&self, other: &Self) -> bool {
        self.key() == other.key()
    }
}

/// The column's items are drawn in runs of this many: a message streaming in redraws only its run's list, not the chat's.
const RUN: usize = 64;

#[derive(Default)]
struct Kept {
    chat: Option<HostItem>,
    history: ChatHistory,
    rebuilds: u64,
    /// How many of the blocks had settled at the last update: those never change till a rebuild.
    settled: usize,
    drawn: Vec<Drawn>,
    /// The blocks as they're shown, runs of calls folded (history::grouped), and the column's items for them.
    shown: Vec<Arc<ChatBlock>>,
    items: Vec<Item>,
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
                let look = chat.as_ref().map(|item| Look::read(app, item)).unwrap_or_default();
                kept.try_update_value(|kept| take_in(kept, chat.as_ref(), transcript, look))
                    .unwrap_or(false)
            });
            if updated {
                blocks.set(kept.with_value(|kept| kept.items.clone()));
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
        cards.asks.with(|asks| kept.with_value(|kept| if kept.chat == chat { cards.take_asks(&kept.shown, asks) }));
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
        cards.asks.with(|asks| kept.with_value(|kept| client_core::tool_view::unplaced_asks(&kept.shown, asks).into_iter().cloned().collect::<Vec<_>>()))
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
                <crate::askcards::Unplaced asks=unplaced/>
                <ChatComposer/>
            </Show>
        </section>
    }
}

/// One run of RUN items, redrawn only when an item in it changes.
#[component]
fn Run(run: usize, blocks: RwSignal<Vec<Item>>) -> impl IntoView {
    let part = Memo::new(move |_| {
        blocks.with(|blocks| {
            let start = (run * RUN).min(blocks.len());
            blocks[start..(start + RUN).min(blocks.len())].to_vec()
        })
    });
    // (a run of its own box, so the browser lays out and paints only the runs in view)
    view! {
        <div class="run">
            <For each=move || part.get() key=Item::key children=|item| match item {
                Item::One(drawn) => draw_block(&drawn.block, drawn.from.as_deref()),
                Item::Run { id, calls, .. } => view! { <RunCard id=id calls=calls/> }.into_any(),
            }/>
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
    // A call still waiting on its result, or gone on in the background, isn't settled: what it comes to fills it in
    // later. Those after it that haven't changed keep theirs all the same.
    let waiting = kept
        .drawn
        .iter()
        .position(|d| matches!(d.block.as_ref(), ChatBlock::Tool(tool) if tool.output.is_none() || tool.in_background()))
        .unwrap_or(usize::MAX);
    let keep = if history.rebuilds != kept.rebuilds || told {
        0
    } else {
        kept.settled
            .min(history.settled())
            .min(kept.drawn.len())
            .min(waiting)
            // (one changed where it is: a compaction that's over, a task's result told in full)
            .min(history.touched.first().copied().unwrap_or(usize::MAX))
    };
    kept.rebuilds = history.rebuilds;
    kept.settled = history.settled();
    let before = kept.drawn.split_off(keep);
    let mut theirs = client_core::history::theirs(&kept.look, &history.user_uuids(), &history.blocks);
    for (n, (row, block)) in history.blocks.iter().enumerate().skip(keep).enumerate() {
        let from = theirs.remove(&row).map(|sender| Arc::new(From { person: kept.look.person(&sender), sender }));
        let same = before.get(n).filter(|was| was.block.as_ref() == block && was.from == from).cloned();
        kept.drawn.push(same.unwrap_or_else(|| {
            kept.next_key += 1;
            Drawn { key: kept.next_key, block: Arc::new(block.clone()), from }
        }));
    }
    fold(kept);
    true
}

/// The column's items for the blocks drawn: a run that was there keeps its item, given its calls as they are now.
fn fold(kept: &mut Kept) {
    let blocks: Vec<_> = kept.drawn.iter().map(|d| d.block.clone()).collect();
    kept.shown = grouped(&blocks, &kept.shown);
    let mut runs: HashMap<String, Item> = std::mem::take(&mut kept.items)
        .into_iter()
        .filter_map(|item| match &item {
            Item::Run { id, .. } => Some((id.clone(), item)),
            Item::One(_) => None,
        })
        .collect();
    let mut drawn = kept.drawn.iter().cloned();
    for block in &kept.shown {
        let ChatBlock::Tools(run) = block.as_ref() else {
            kept.items.extend(drawn.next().map(Item::One));
            continue;
        };
        let now: Vec<Drawn> = drawn.by_ref().take(run.0.len()).collect();
        let id = client_core::tool_view::run_key(run);
        let item = match runs.remove(&id) {
            Some(item) => {
                if let Item::Run { calls, .. } = &item
                    && calls.with_untracked(|was| *was != now)
                {
                    calls.set(now);
                }
                item
            }
            None => {
                kept.next_key += 1;
                Item::Run { key: kept.next_key, id, calls: ArcRwSignal::new(now) }
            }
        };
        kept.items.push(item);
    }
}

/// A line of Claude Code's own: a link to what was published, or, Claude not trusting the chat's folder, Trust This
/// Folder beside it, and once it's trusted, that said instead.
#[component]
fn NoteLine(note: Note) -> impl IntoView {
    let (shell, cards) = (shell(), cards());
    let said = note.text.clone();
    if let Some(url) = note.artifact_url.filter(|url| safe_link(url)) {
        return view! {
            <div class="message sysnote"><a href=url target="_blank" rel="noopener noreferrer">{said}</a></div>
        }
        .into_any();
    }
    let Some(ask) = note.trust else {
        return view! { <div class="message sysnote">{said}</div> }.into_any();
    };
    let host = cards.chat.get_untracked().map(|c| c.host).unwrap_or_default();
    let key = (host, ask.folder.clone());
    let about = format!("trust:{}:{}", key.0, key.1);
    let state = {
        let key = key.clone();
        Memo::new(move |_| cards.trusted.with(|t| t.get(&key).copied()))
    };
    let trust = {
        let about = about.clone();
        move |_| {
            let Some(chat) = cards.chat.get_untracked() else { return };
            let Some(client) = shell.network.client(&chat.host) else { return };
            cards.trouble.update(|t| { t.remove(&about); });
            cards.trusted.update(|t| { t.insert(key.clone(), false); });
            let (key, ask, about) = (key.clone(), ask.clone(), about.clone());
            leptos::task::spawn_local(async move {
                match client.trust_folder(&chat.id, &ask.folder, &ask.config).await {
                    Ok(()) => cards.trusted.update(|t| { t.insert(key, true); }),
                    Err(why) => {
                        cards.trusted.update(|t| { t.remove(&key); });
                        cards.tell(about, why.to_string());
                    }
                }
            });
        }
    };
    let trust = StoredValue::new(trust);
    view! {
        <div class="message sysnote">
            <span>{move || if state.get() == Some(true) { say("chat_notes.trusted_next", &[]) } else { said.clone() }}</span>
            <Show when=move || state.get() != Some(true)>
                <button type="button" class="flat note-button" disabled=move || state.get() == Some(false)
                    on:click=move |e| trust.with_value(|t| t(e))>{say("chat_notes.trust", &[])}</button>
            </Show>
            {cards.trouble_line(about)}
        </div>
    }
    .into_any()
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
                {(!images.is_empty()).then(|| view! { <div class="sent-pictures"><Pictures pictures=images.clone() alt=""/></div> })}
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
        ChatBlock::Note(note) => view! { <NoteLine note=note.clone()/> }.into_any(),
        ChatBlock::Pictures(pictures) => view! { <div class="message user sent-pictures"><Pictures pictures=pictures.clone() alt=""/></div> }.into_any(),
        ChatBlock::Interrupted => view! {
            <div class="message sysnote">{client_core::copy::say("chat_notes.interrupted", &[])}</div>
        }
        .into_any(),
        // (folded by the column: RunCard)
        ChatBlock::Tools(_) => ().into_any(),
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
