//! A transcript drawn: client-core's blocks (what you said in a bubble, the agent's replies and thinking as Markdown,
//! its tool calls as cards, runs of them folded), kept at the end while you're there. The open chat's (chatview), or
//! any other's (Blocks): a subagent's on its page, Meta's.

use std::{borrow::Borrow, collections::HashMap, sync::Arc};

use client_core::{
    copy::say,
    history::{ChatBlock, Note, ToolCall, grouped},
    state::HostItem,
    tool_view,
};
use leptos::{context::Provider, prelude::*};

use crate::{
    app::{Shell, shell},
    imageviews::Pictures,
    markdownview::{Markdown, safe_link},
    toolcards::{Cards, RunCard, ToolCard, UnderCall, cards},
};

/// A block drawn, under a key that changes only when the block does; equal by its key alone, so telling what
/// changed costs a number's compare, not the text's.
#[derive(Clone)]
pub struct Drawn {
    pub key: u64,
    pub block: Arc<ChatBlock>,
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
pub enum Item {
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

/// The blocks a column has drawn, each keeping its DOM till it changes.
#[derive(Default)]
pub struct Column {
    drawn: Vec<Drawn>,
    /// The blocks as they're shown, runs of calls folded (history::grouped), and the column's items for them.
    shown: Vec<Arc<ChatBlock>>,
    items: Vec<Item>,
    next_key: u64,
}

impl Column {
    pub fn drawn(&self) -> &[Drawn] {
        &self.drawn
    }

    pub fn shown(&self) -> &[Arc<ChatBlock>] {
        &self.shown
    }

    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// With nothing drawn, for another transcript: its keys are none of this one's.
    pub fn emptied(self) -> Self {
        Self { next_key: self.next_key, ..Self::default() }
    }

    /// Takes in a transcript's blocks, none folded: the first `keep` are known to be as they were, and of the rest
    /// those that haven't changed keep their keys all the same.
    pub fn take<B: Borrow<ChatBlock>>(&mut self, keep: usize, blocks: &[B], made: impl Fn(&B) -> Arc<ChatBlock>) {
        let before = self.drawn.split_off(keep);
        for (n, block) in blocks[keep..].iter().enumerate() {
            let same = before.get(n).filter(|was| was.block.as_ref() == block.borrow()).cloned();
            self.drawn.push(same.unwrap_or_else(|| {
                self.next_key += 1;
                Drawn { key: self.next_key, block: made(block) }
            }));
        }
        self.fold();
    }

    /// The column's items for the blocks drawn: a run that was there keeps its item, given its calls as they are now.
    fn fold(&mut self) {
        let blocks: Vec<_> = self.drawn.iter().map(|d| d.block.clone()).collect();
        self.shown = grouped(&blocks, &self.shown);
        let mut runs: HashMap<String, Item> = std::mem::take(&mut self.items)
            .into_iter()
            .filter_map(|item| match &item {
                Item::Run { id, .. } => Some((id.clone(), item)),
                Item::One(_) => None,
            })
            .collect();
        let mut drawn = self.drawn.iter().cloned();
        for block in &self.shown {
            let ChatBlock::Tools(run) = block.as_ref() else {
                self.items.extend(drawn.next().map(Item::One));
                continue;
            };
            let now: Vec<Drawn> = drawn.by_ref().take(run.0.len()).collect();
            let id = tool_view::run_key(run);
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
                    self.next_key += 1;
                    Item::Run { key: self.next_key, id, calls: ArcRwSignal::new(now) }
                }
            };
            self.items.push(item);
        }
    }
}

/// The column on the page, `children` after its last block. The scroller runs bottom up, so the browser keeps it at
/// the end as it grows, and where you scrolled to when you're further up, with no script reading the layout.
#[component]
pub fn Transcript(#[prop(into)] items: Signal<Vec<Item>>, #[prop(optional)] children: Option<Children>) -> impl IntoView {
    let runs = Memo::new(move |_| items.with(|items| items.len().div_ceil(RUN)));
    view! {
        <div class="chat-scroll" role="log" aria-live="polite">
            <div class="chat-column">
                <For each=move || 0..runs.get() key=|run| *run children=move |run| view! { <Run run=run blocks=items/> }/>
                {children.map(|children| children())}
            </div>
        </div>
    }
}

/// Whether a chat's transcript is here to its end: till it is, the call an ask is about may be in what's still to come.
pub fn read_to_end(shell: &Shell, chat: Memo<Option<HostItem>>) -> Memo<bool> {
    let shell = shell.clone();
    Memo::new(move |_| {
        let Some(chat) = chat.get() else { return false };
        shell.read(|app| {
            let Some(t) = app.hosts.remotes.get(&chat.host).and_then(|r| r.transcripts.get(&chat.id)) else { return false };
            t.held().map_or(t.size == 0 && !t.live.is_empty(), |(_, end)| end >= t.size)
        })
    })
}

/// A transcript that isn't the open chat's own, by its blocks as client-core has them (folded or not). With no chat
/// given it's another of the open chat's, a subagent's (side_panel::work::Subagents::blocks): what's open in its cards
/// is the window's, as the desktop's is, and nothing's asked in them. With one, it's that chat's own (Meta's), and its
/// cards read and answer that chat, whichever is open.
#[component]
pub fn Blocks(
    #[prop(into)] blocks: Signal<Vec<Arc<ChatBlock>>>,
    #[prop(optional, into)] chat: Option<Signal<Option<HostItem>>>,
    /// What goes under a call's card.
    #[prop(optional)] under: Option<UnderCall>,
) -> impl IntoView {
    let shell = shell();
    let own = chat.map(|chat| Cards::of(&shell, Memo::new(move |_| chat.get())));
    let column = StoredValue::new(Column::default());
    let of = StoredValue::new(None::<HostItem>);
    let items = Memo::new(move |_| {
        let mut flat = Vec::new();
        blocks.with(|blocks| {
            for block in blocks {
                match block.as_ref() {
                    ChatBlock::Tools(run) => flat.extend(run.0.iter().cloned()),
                    _ => flat.push(block.clone()),
                }
            }
        });
        // (another chat's: none of the last one's cards are its)
        let now = own.and_then(|cards| cards.chat.get());
        let another = of.with_value(|of| *of != now);
        of.set_value(now);
        column.try_update_value(|column| {
            if another {
                *column = std::mem::take(column).emptied();
            }
            column.take(0, &flat, Arc::clone);
            column.items().to_vec()
        }).unwrap_or_default()
    });
    let unplaced = own.map(|cards| {
        Effect::new(move |_| {
            items.track();
            cards.asks.with(|asks| column.with_value(|column| cards.take_asks(column.shown(), asks)));
        });
        let read = read_to_end(&shell, cards.chat);
        Memo::new(move |_| {
            items.track();
            if !read.get() { return Vec::new(); }
            cards.asks.with(|asks| column.with_value(|column| tool_view::unplaced_asks(column.shown(), asks).into_iter().cloned().collect::<Vec<_>>()))
        })
    });
    // (given to what's drawn here and not to what's beside it)
    let drawn = move || view! {
        <Transcript items=items/>
        {unplaced.map(|asks| view! { <crate::askcards::Unplaced asks=asks/> })}
    };
    view! {
        <Provider value=own.unwrap_or_else(|| cards().unasked())>
            {match under {
                Some(under) => view! { <Provider value=under>{drawn()}</Provider> }.into_any(),
                None => drawn().into_any(),
            }}
        </Provider>
    }
}

/// One run of RUN items, redrawn only when an item in it changes.
#[component]
fn Run(run: usize, blocks: Signal<Vec<Item>>) -> impl IntoView {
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
                Item::One(drawn) => draw_block(&drawn.block),
                Item::Run { id, calls, .. } => view! { <RunCard id=id calls=calls/> }.into_any(),
            }/>
        </div>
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

fn draw_block(block: &ChatBlock) -> AnyView {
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

