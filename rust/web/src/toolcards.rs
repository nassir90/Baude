//! A tool call's card, as the desktop's (frontend-gpui's tool_cards.rs): one line, its name in bold, the toggles that
//! open what it was given and what came back, a line on what it's for, and a spinner while it runs; what the toggles
//! open goes under it, each kind drawn as it reads best (client-core's tool_view). What it asks the person is answered
//! in it (askcards.rs). Two or more in a row fold into one line.

use std::{collections::{BTreeMap, BTreeSet, HashMap}, sync::Arc};

use client_core::{
    copy::say,
    history::{ToolCall, ToolRun, input_word, run_line, tool_label},
    state::HostItem,
    tool_view::{self, Disclosed, InputView, KvRow, OutputView, TodoState},
    wire::types::Ask,
};
use leptos::{prelude::*, task::spawn_local};

use crate::{
    app::{Shell, shell},
    askcards::{AskRow, Form},
    codebox::{code_box, diff_box, read_box},
    imageviews::Pictures,
    markdownview::{Markdown, safe_link},
    transcript::Drawn,
};

/// What the open chat's cards share: which are open, what waits on the person, and what was said of each here. By a
/// call's id or an ask's, so a card drawn again as its call goes on is as it was left.
#[derive(Clone, Copy)]
pub struct Cards {
    pub chat: Memo<Option<HostItem>>,
    /// What the chat's agent is asking.
    pub asks: Memo<Vec<Ask>>,
    /// Whether its host has said what it's asking (a listing from the cache doesn't).
    told: Memo<bool>,
    pub disclosed: RwSignal<Disclosed>,
    /// The calls opened as they asked (tool_view::open_asked).
    opened: StoredValue<HashMap<String, bool>>,
    /// The asks answered here, their hosts not heard to agree yet, each by its chat too (Cards::here).
    pub answered: RwSignal<BTreeSet<String>>,
    /// What the cards make that outlives a card drawn again is this one's (the chat pane's).
    pub owner: StoredValue<Owner>,
    /// The questions being answered, by ask.
    pub forms: StoredValue<HashMap<String, RwSignal<Form>>>,
    /// What went wrong, by the ask or the call it was about: said in its card.
    pub trouble: RwSignal<BTreeMap<String, String>>,
    /// The calls whose background task is gone, its end never told (ChatHistory::cut_tasks).
    pub cut: RwSignal<BTreeSet<String>>,
    /// What each call published, by the call: its title and where.
    pub published: RwSignal<BTreeMap<String, (String, String)>>,
    /// Whether the chat's agent moves what it runs to the background when asked, and the calls being moved.
    background: Memo<bool>,
    moving: RwSignal<BTreeSet<String>>,
    /// What a background command wrote, by call ("" asked for, or nothing left of it).
    written: RwSignal<BTreeMap<String, String>>,
    /// The folders trusted here, by host and folder: false while it's asked.
    pub trusted: RwSignal<BTreeMap<(String, String), bool>>,
}

impl Cards {
    /// The open chat's.
    pub fn new(shell: &Shell) -> Self {
        let view = shell.view;
        Self::of(shell, Memo::new(move |_| view.with(|v| v.selected_chat.clone())))
    }

    /// A chat's, open or not.
    pub fn of(shell: &Shell, chat: Memo<Option<HostItem>>) -> Self {
        let (asking, shell) = (shell.clone(), shell.clone());
        Self {
            chat,
            told: {
                let shell = shell.clone();
                Memo::new(move |_| chat.get().is_some_and(|c| shell.read(|app| app.session(&c).is_some_and(|s| s.asks.is_some()))))
            },
            asks: Memo::new(move |_| {
                chat.get().and_then(|c| asking.read(|app| app.session(&c)?.asks.clone())).unwrap_or_default()
            }),
            disclosed: RwSignal::default(),
            opened: StoredValue::default(),
            answered: RwSignal::default(),
            owner: StoredValue::new(Owner::current().unwrap_or_default()),
            forms: StoredValue::default(),
            trouble: RwSignal::default(),
            cut: RwSignal::default(),
            published: RwSignal::default(),
            background: Memo::new(move |_| {
                chat.get().is_some_and(|c| {
                    shell.read(|app| app.session(&c).is_some_and(client_core::chat::moves_to_background))
                })
            }),
            moving: RwSignal::default(),
            written: RwSignal::default(),
            trusted: RwSignal::default(),
        }
    }

    /// These, with nothing asked in them: another transcript of the chat's (a subagent's), asked of you in the chat.
    pub fn unasked(self) -> Self {
        Self { asks: Memo::new(|_| Vec::new()), ..self }
    }

    /// What's asked, opened where it's asked; an answer given here kept only while its ask's still there.
    pub fn take_asks(&self, shown: &[Arc<client_core::history::ChatBlock>], asks: &[Ask]) {
        let mut disclosed = self.disclosed.get_untracked();
        let changed = self.opened.try_update_value(|opened| tool_view::open_asked(shown, asks, &mut disclosed, opened));
        if changed.is_some_and(|rows| !rows.is_empty()) {
            self.disclosed.set(disclosed);
        }
        if self.chat.with_untracked(Option::is_none) || !self.told.get_untracked() {
            return;
        }
        // (another chat's are left as they are: its asks aren't these)
        let here = self.here("");
        let waiting = |id: &String| id.strip_prefix(&here).is_none_or(|id| asks.iter().any(|a| a.request_id == id));
        if self.answered.with_untracked(|a| !a.iter().all(waiting)) {
            self.answered.update(|a| a.retain(waiting));
        }
        self.forms.update_value(|forms| forms.retain(|id, _| waiting(id)));
    }

    /// An ask of the open chat's, by its chat and its id: two chats' agents may give theirs the same id.
    pub fn here(&self, request: &str) -> String {
        self.chat.with_untracked(|c| c.as_ref().map_or_else(String::new, |c| format!("{}/{}/{request}", c.host, c.id)))
    }

    /// Whether key's open, and what flips it.
    pub fn open(self, id: String, output: bool) -> (Memo<bool>, impl Fn() + Clone + Send + Sync + 'static) {
        let key = (id, output);
        let toggled = key.clone();
        let flip = move || {
            self.disclosed.update(|d| {
                if !d.remove(&toggled) {
                    d.insert(toggled.clone());
                }
            })
        };
        (Memo::new(move |_| self.disclosed.with(|d| d.contains(&key))), flip)
    }

    pub fn tell(self, about: String, why: String) {
        self.trouble.update(|t| { t.insert(about, why); });
    }

    /// What went wrong with an ask or a call, in its card.
    pub fn trouble_line(self, about: String) -> impl IntoView {
        move || {
            self.trouble.with(|t| t.get(&about).cloned()).map(|why| view! { <p class="error card-trouble" role="alert">{why}</p> })
        }
    }
}

pub fn cards() -> Cards {
    expect_context::<Cards>()
}

/// A run of calls folded into one line: "› 5 tool calls, 1 failed", a spinner after it while one runs; opened, their
/// cards under it.
#[component]
pub fn RunCard(id: String, calls: ArcRwSignal<Vec<Drawn>>) -> impl IntoView {
    let cards = cards();
    // (opened by itself when a call in it asks the person, and left open after)
    let (open, flip) = cards.open(id, false);
    let run = {
        let calls = calls.clone();
        Memo::new(move |_| ToolRun(calls.with(|c| c.iter().map(|d| d.block.clone()).collect())))
    };
    let line = move || run.with(run_line);
    let running = move || run.with(|r| cards.cut.with(|cut| r.calls().any(|t| t.running() && !cut.contains(&t.id))));
    view! {
        <div class="message tool-run">
            <div class="run-line">
                <button type="button" class="flat run-head" aria-expanded=move || open.get().to_string() on:click=move |_| flip()>
                    <span class="run-arrow" class:open=move || open.get()><crate::widgets::Icon name="go-next-symbolic"/></span>
                    <span class="run-words">{line}</span>
                </button>
                {move || running().then(spinner)}
            </div>
            <Show when=move || open.get()>
                <div class="run-calls">
                    <For each={let calls = calls.clone(); move || calls.get()} key=|d| d.key
                        children=|d| d.tool().map(|tool| view! { <ToolCard tool=tool/> })/>
                </div>
            </Show>
        </div>
    }
}

fn spinner() -> impl IntoView {
    view! { <span class="spinner" role="status" aria-label=say("common.working", &[])></span> }
}

/// What's drawn under a call's card, for a transcript whose calls have more to say than their cards do (Blocks).
pub type UnderCall = Arc<dyn Fn(&ToolCall) -> Option<AnyView> + Send + Sync>;

#[component]
pub fn ToolCard(tool: ToolCall) -> impl IntoView {
    let under = use_context::<UnderCall>().and_then(|under| under(&tool));
    view! { {card(tool)} {under} }
}

fn card(tool: ToolCall) -> AnyView {
    // (a call that asked the person: the ask in its place while it waits, as the Inbox shows it)
    if client_core::inboxask::ASKS_PERSON.contains(&tool.name.as_str())
        && let Some(id) = tool
            .output
            .as_deref()
            .and_then(client_core::inboxask::ask_made)
    {
        return view! { <AskInChat id=id tool=tool.clone()/> }.into_any();
    }
    // (what a call published, in place of its card)
    if !tool.failed && tool.name.rsplit("__").next() == Some("Artifact") {
        let (cards, id) = (cards(), tool.id.clone());
        let published = Memo::new(move |_| cards.published.with(|p| p.get(&id).cloned()));
        return (move || match published.get().filter(|(_, url)| safe_link(url)) {
            Some((title, url)) => {
                let said = say("artifacts.published", &[("title", title.as_str().into())]);
                view! { <div class="sysnote"><a href=url target="_blank" rel="noopener noreferrer">{said}</a></div> }.into_any()
            }
            None => view! { <Call tool=tool.clone()/> }.into_any(),
        })
        .into_any();
    }
    view! { <Call tool=tool/> }.into_any()
}

/// An ask a chat's model made, shown under its call as the Inbox shows it: its title and a
/// quiet Reply, then the ask cut a few lines down, live; once it's answered or gone, the call's own card and
/// "Answered in the Inbox".
#[component]
fn AskInChat(id: String, tool: ToolCall) -> impl IntoView {
    let (cards, shell) = (cards(), shell());
    let ask = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let host = cards.chat.with(|c| c.as_ref().map(|c| c.host.clone()))?;
            shell.read(|app| client_core::inboxask::live_ask(app, &host, &id))
        })
    };
    let replying = use_context::<RwSignal<Option<client_core::inbox::AskRef>>>();
    // (kept as the ask is drawn again when its host says something new of it)
    let values = RwSignal::new(serde_json::Map::new());
    move || match ask.get() {
        Some(a) => {
            let title = a.title();
            let reply = a.clone();
            view! {
                <article class="card ask-card ask-in-chat" aria-label=title.clone()>
                    <header class="ask-head">
                        <h2 class="heading ask-title">{title.clone()}</h2>
                        {replying.map(|replying| view! {
                            <button type="button" class="flat ask-reply" title=say("inbox.reply_tip", &[])
                                on:click=move |_| replying.set(Some(reply.clone()))>
                                <crate::widgets::Icon name="mail-reply-sender-symbolic"/>
                                {say("inbox.reply", &[])}
                            </button>
                        })}
                    </header>
                    <crate::inboxask::AskView ask=a cut=true values=values/>
                </article>
            }
            .into_any()
        }
        None => view! {
            <Call tool=tool.clone()/>
            <p class="dim-label caption">{say("inbox.answered_in_chat", &[])}</p>
        }
        .into_any(),
    }
}

/// A pill on a call's line that opens what went in or came out under it, pressed while it's open.
fn pill(word: String, open: Memo<bool>, flip: impl Fn() + 'static) -> impl IntoView {
    view! {
        <button type="button" class="tool-toggle" aria-expanded=move || open.get().to_string() on:click=move |_| flip()>
            {word}
        </button>
    }
}

#[component]
fn Call(tool: ToolCall) -> impl IntoView {
    let (cards, shell) = (cards(), shell());
    let tool = StoredValue::new(tool);
    let get = move || tool.read_value();
    let id = get().id.clone();
    let cut = {
        let id = id.clone();
        Memo::new(move |_| cards.cut.with(|c| c.contains(&id)))
    };
    let interrupted = move || tool_view::interrupted(&get()) || cut.get();
    // (the permission or the questions it waits on: its own chat's, not those of one gone to while it's still here)
    let mine = cards.chat.get_untracked();
    let ask = Memo::new(move |_| {
        if cards.chat.with(|c| *c != mine) { return None; }
        let tool = get();
        cards.asks.with(|asks| tool_view::ask_for(&tool, asks).or_else(|| tool_view::question_ask_for(&tool, asks)).cloned())
    });
    let (input_open, flip_input) = cards.open(id.clone(), false);
    let (output_open, flip_output) = cards.open(id.clone(), true);
    let output = tool_view::card_actions(&get(), false).1.map(str::to_owned);
    // (a background command that's over: what it wrote, read as its Output's opened; its summary till then)
    if let Some(path) = get().background.as_ref().filter(|b| b.over).and_then(|b| b.output_file.clone()) {
        read_written(cards, &shell, id.clone(), path, output_open);
    }
    let written = {
        let id = id.clone();
        Memo::new(move |_| cards.written.with(|w| w.get(&id).cloned()).filter(|w| !w.trim().is_empty()))
    };
    let input_pill = (!tool_view::input_redundant(&get())).then(|| pill(input_word(&get().name), input_open, flip_input));
    let output_pill = output.is_some().then(|| {
        pill(say(if get().failed { "meta.error" } else { "meta.output" }, &[]), output_open, flip_output)
    });
    // (a command or subagent running in the foreground, its agent Claude Code's: moved to the background, it goes on,
    // and the turn takes in what's sent meanwhile)
    let to_background = get().backgroundable().then(|| {
        let id = id.clone();
        let moving = {
            let id = id.clone();
            Memo::new(move |_| cards.moving.with(|m| m.contains(&id)))
        };
        view! {
            <Show when=move || cards.background.get() && ask.with(Option::is_none)>
                <button type="button" class="tool-toggle" title=say("tool_calls.to_background_tip", &[])
                    disabled=move || moving.get()
                    on:click={let (shell, id) = (shell.clone(), id.clone()); move |_| move_to_background(cards, &shell, id.clone(), tool_label(&get().name))}>
                    {say("tool_calls.to_background", &[])}
                </button>
            </Show>
        }
    });
    let failed = get().failed;
    view! {
        <div class="tool-card" class:error=failed
            class:interrupted=move || !failed && interrupted()
            class:asking=move || !failed && !interrupted() && ask.with(Option::is_some)>
            <div class="tool-line">
                <strong class="tool-name">{tool_label(&get().name)}</strong>
                {input_pill}
                {to_background}
                {output_pill}
                <span class="tool-header" title=get().description.clone()>{get().description.clone()}</span>
                {move || {
                    let tool = get();
                    if interrupted() {
                        (tool.output.is_none() || cut.get())
                            .then(|| view! { <span class="tool-cut">{format!("· {}", say("meta.interrupted", &[]))}</span> }.into_any())
                    } else {
                        tool.running().then(|| spinner().into_any())
                    }
                }}
            </div>
            <Show when=move || input_open.get() && !tool_view::input_redundant(&get())>{move || input(&get())}</Show>
            {output.map(|text| view! {
                <Show when=move || output_open.get()>
                    {let text = text.clone(); move || output_of(&get(), written.get().unwrap_or_else(|| text.clone()))}
                </Show>
            })}
            {move || ask.get().map(|ask| view! { <AskRow ask=ask name=get().name.clone() input=get().input.clone()/> })}
            {cards.trouble_line(id)}
            {(!get().images.is_empty()).then(|| view! {
                <div class="tool-pictures">
                    <Pictures pictures=get().images.clone() alt=tool_view::read_path(&get()).unwrap_or_default()/>
                </div>
            })}
        </div>
    }
}

/// What a background command wrote, read from its host once its Output's open.
fn read_written(cards: Cards, shell: &Shell, id: String, path: String, open: Memo<bool>) {
    let shell = shell.clone();
    Effect::new(move |_| {
        if !open.get() || cards.written.with_untracked(|w| w.contains_key(&id)) {
            return;
        }
        let Some(chat) = cards.chat.get_untracked() else { return };
        let Some(client) = shell.network.client(&chat.host) else { return };
        cards.written.update(|w| { w.insert(id.clone(), String::new()); });
        let (id, path) = (id.clone(), path.clone());
        spawn_local(async move {
            match client_core::side_panel::told::output_tail(&client, &chat.id, &path).await {
                Some(text) => cards.written.update(|w| { w.insert(id, text); }),
                // (not read: asked for again the next time it's opened)
                None => cards.written.update(|w| { w.remove(&id); }),
            }
        });
    });
}

fn move_to_background(cards: Cards, shell: &Shell, id: String, what: String) {
    use client_core::chat::ToBackground;
    let Some(chat) = cards.chat.get_untracked() else { return };
    cards.trouble.update(|t| { t.remove(&id); });
    cards.moving.update(|m| { m.insert(id.clone()); });
    let network = shell.network.clone();
    spawn_local(async move {
        // (moved: its card goes on as its call does; not moved, or no answer: its button back)
        let outcome = network.to_background(&chat, &id, &what).await;
        if outcome != ToBackground::Moved {
            cards.moving.update(|m| { m.remove(&id); });
        }
        if let ToBackground::Not(why) = outcome {
            cards.tell(id, why);
        }
    });
}

/// What a call was given, as its kind reads best (tool_view::input_view).
fn input(tool: &ToolCall) -> AnyView {
    let note = |text: String| view! { <div class="caption dim-label">{text}</div> };
    let code = |text: String, lang: &str| code_box(lang, text, false);
    match tool_view::input_view(tool) {
        InputView::Diff { note: said, hunks } => {
            let lang = tool_view::diff_language(tool, &hunks);
            view! {
                <div class="tool-part">
                    {said.map(note)}
                    {hunks.into_iter().map(|h| diff_box(&lang, h)).collect_view()}
                </div>
            }
            .into_any()
        }
        InputView::Write { note: said, text, lang } => {
            view! { <div class="tool-part">{note(said)}{code(text, &lang)}</div> }.into_any()
        }
        InputView::Todos(todos) => view! {
            <ul class="tool-part todos">
                {todos.into_iter().map(|t| view! {
                    <li class:done=t.state == TodoState::Done><span>{t.state.mark()}</span><span class="todo-text">{t.text}</span></li>
                }).collect_view()}
            </ul>
        }
        .into_any(),
        InputView::Pattern { pattern, rest } => {
            view! { <div class="tool-part">{code(pattern, "")}{table(rest)}</div> }.into_any()
        }
        InputView::Fetch { url, web, prompt } => view! {
            <div class="tool-part">
                {if web {
                    view! { <a class="tool-url" href=url.clone() target="_blank" rel="noopener noreferrer">{url.clone()}</a> }.into_any()
                } else {
                    view! { <span class="tool-url">{url}</span> }.into_any()
                }}
                {(!prompt.is_empty()).then(|| view! { <Markdown source=prompt/> })}
            </div>
        }
        .into_any(),
        InputView::Prompt { prompt, rest } => {
            view! { <div class="tool-part"><Markdown source=prompt/>{table(rest)}</div> }.into_any()
        }
        InputView::Selection { labels, rest } => view! {
            <div class="tool-part">{labels.into_iter().map(|l| view! { <div>{l}</div> }).collect_view()}{table(rest)}</div>
        }
        .into_any(),
        InputView::Questions(questions) => view! {
            <div class="tool-part">
                {questions.into_iter().map(|q| view! {
                    <div class="asked">
                        <strong>{q.question}</strong>
                        <ul>{q.options.into_iter().map(|(label, about)| view! {
                            <li>{label}" "<span class="dim-label">{about}</span></li>
                        }).collect_view()}</ul>
                        {q.answer.map(|a| view! { <div class="asked-answer">{format!("→  {a}")}</div> })}
                    </div>
                }).collect_view()}
            </div>
        }
        .into_any(),
        // (the MCP tools it runs as commands under it, each once, as the chat names a tool)
        InputView::Shell { command, tools } => view! {
            <div class="tool-part">
                {code(command, "bash")}
                {(!tools.is_empty()).then(|| view! {
                    <div class="shell-tools">
                        <span class="dim-label">{say("tool_calls.shell_calls", &[])}</span>
                        {tools.into_iter().map(|t| view! { <span class="shell-tool">{t.label}</span> }).collect_view()}
                    </div>
                })}
            </div>
        }
        .into_any(),
        InputView::Table(rows) => view! { <div class="tool-part">{table(rows)}</div> }.into_any(),
        InputView::Json(json) => view! { <div class="tool-part">{code(json, "json")}</div> }.into_any(),
    }
}

/// A call's arguments: each name in words, dim, at the right of its column; its value beside it, monospaced if it
/// wasn't text, a box of its own if it's long.
fn table(rows: Vec<KvRow>) -> Option<impl IntoView> {
    (!rows.is_empty()).then(|| view! {
        <dl class="tool-table">
            {rows.into_iter().map(|r| view! {
                <dt class="dim-label">{r.key}</dt>
                <dd>{if r.block {
                    code_box("", r.value, false).into_any()
                } else if r.mono {
                    view! { <code>{r.value}</code> }.into_any()
                } else {
                    r.value.into_any()
                }}</dd>
            }).collect_view()}
        </dl>
    })
}

/// What a call gave back, as its kind reads best (tool_view::output_view).
fn output_of(tool: &ToolCall, text: String) -> AnyView {
    match tool_view::output_view(tool) {
        OutputView::Read { lang } => read_box(&lang, text).into_any(),
        OutputView::Markdown => view! { <Markdown source=text/> }.into_any(),
        OutputView::Plain => code_box("", text, false).into_any(),
    }
}
