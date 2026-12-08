//! Meta's page in the main area (metachat.py's MetaChat, metacards.py, schema/ui/Meta.panel.json), opened from its
//! row under the Inbox: the conversation (what you asked in a bubble, Meta's replies as markdown, its tool calls as
//! cards; a call that changed chats as a change box, with Keep, Undo and Redo, each chat it changed marked as the
//! left bar marks it; chats it showed as rows to click), the changes bar over the box, the box, and the foot
//! (Rotate, the working dots, the context meter).

use client_core::{
    copy::say,
    history::{ToolCall, summarize_tool, tool_label},
    meta::{Call, Line},
    metaagent,
    metatools::Action,
};
use leptos::prelude::*;

use crate::{
    app::shell,
    markdownview::Markdown,
    meta::meta,
    toolcards::ToolCard,
    widgets::{Icon, IconButton},
};

/// A line drawn, keyed by where it is and what it is now (a call's card is drawn again as its answer comes).
fn key(n: usize, line: &Line) -> (usize, u64) {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    serde_json::to_string(line)
        .unwrap_or_default()
        .hash(&mut hasher);
    (n, hasher.finish())
}

#[component]
pub fn MetaPage() -> impl IntoView {
    let meta = meta();
    let chat = meta.chat;
    let lines =
        Memo::new(move |_| chat.with(|c| c.lines.iter().cloned().enumerate().collect::<Vec<_>>()));
    let send: crate::composerview::OnSend = {
        let meta = meta.clone();
        std::sync::Arc::new(move |words, _files| {
            let sent = meta.send(words);
            Box::pin(async move { sent })
        })
    };
    let model = shell().network.read(|app| {
        app.settings
            .0
            .get("meta_model")
            .and_then(serde_json::Value::as_str)
            .map(str::to_owned)
    });
    let model = model.unwrap_or_else(|| client_core::meta::MODEL.to_owned());
    let mut model_name = model.chars();
    let model_name: String = model_name
        .next()
        .map(|c| c.to_uppercase().chain(model_name).collect())
        .unwrap_or_default();
    let mac = crate::composerview::mac();
    let shortcut = say(
        if mac {
            "composer.send_key_mac"
        } else {
            "composer.send_key"
        },
        &[],
    );
    let tip = say(
        "meta.send_tip",
        &[("model", model_name.into()), ("shortcut", shortcut.into())],
    );
    view! {
        <section class="chat-pane meta-page" aria-label=say("meta_settings.title", &[])>
            <div class="chat-scroll" role="log" aria-live="polite">
                <div class="chat-column meta-column">
                    <For
                        each=move || lines.get()
                        key=|(n, line)| key(*n, line)
                        children=move |(_, line)| view! { <MetaLine line=line/> }
                    />
                </div>
            </div>
            <ChangesBar/>
            <crate::composerview::Composer label=say("meta_settings.title", &[]) send_tip=tip send=send draft=None attach=false/>
            <Foot/>
        </section>
    }
}

#[component]
fn MetaLine(line: Line) -> impl IntoView {
    match line {
        Line::You { text } => view! {
            <div class="message user"><div class="user-bubble"><Markdown source=text/></div></div>
        }
        .into_any(),
        Line::Bot { text } => {
            view! { <div class="message"><Markdown source=text/></div> }.into_any()
        }
        Line::Note { text } => view! { <p class="message dim-label caption">{text}</p> }.into_any(),
        Line::Error { text } => {
            view! { <p class="message error" role="alert">{text}</p> }.into_any()
        }
        Line::Call(call) => view! { <div class="message"><CallCard call=call/></div> }.into_any(),
    }
}

/// A call's name as its card says it: Meta's own tools and the mesh's in words ("Move chats"), Claude Code's as
/// they are.
fn call_label(name: &str) -> String {
    let words = name
        .strip_prefix(&format!("mcp__{}__", metaagent::NAME))
        .or_else(|| name.strip_prefix("mcp__mesh__"));
    match words {
        Some(words) => {
            let words = words.replace('_', " ");
            let mut chars = words.chars();
            chars
                .next()
                .map(|c| c.to_uppercase().chain(chars).collect())
                .unwrap_or_default()
        }
        None => tool_label(name),
    }
}

/// Meta's and the mesh's calls as their card's line sums them up: the arguments' values, joined, 200 characters at
/// most (MetaCards.tool_card).
fn values_said(input: &serde_json::Value) -> String {
    let said: Vec<String> = input
        .as_object()
        .into_iter()
        .flatten()
        .map(|(_, v)| match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Array(all) => all
                .iter()
                .map(|v| v.as_str().map_or_else(|| v.to_string(), str::to_owned))
                .collect::<Vec<_>>()
                .join(", "),
            other => other.to_string(),
        })
        .filter(|s| !s.is_empty())
        .collect();
    said.join(" · ").chars().take(200).collect()
}

/// A tool call: the change box for one that changed chats, else its tool card; the chats it showed under it.
#[component]
fn CallCard(call: Call) -> impl IntoView {
    let called = call.called.clone().unwrap_or_default();
    let shown =
        (!called.chats.is_empty()).then(|| view! { <ShownChats chats=called.chats.clone()/> });
    if !called.actions.is_empty() {
        return view! { <ChangeBox ids=called.actions.clone()/> {shown} }.into_any();
    }
    let tool = ToolCall {
        id: call.id.clone(),
        name: call_label(&call.name),
        description: if call.name.starts_with("mcp__") {
            values_said(&call.input)
        } else {
            summarize_tool(&call.input)
        },
        body: serde_json::to_string_pretty(&call.input).unwrap_or_default(),
        input: call.input.clone(),
        output: call.result.clone(),
        failed: call.failed,
    };
    view! { <ToolCard tool=tool/> {shown} }.into_any()
}

/// The actions of a call, as the journal has them now.
fn actions(ids: &[String]) -> Vec<Action> {
    let meta = meta();
    meta.journal_changed.track();
    let Ok(journal) = meta.journal.lock() else {
        return Vec::new();
    };
    journal
        .actions
        .iter()
        .filter(|a| ids.contains(&a.id))
        .cloned()
        .collect()
}

/// A call that changed chats (MetaCards.change_box): what was done, Keep while it isn't kept, Undo while it's done
/// (Redo once undone), and each chat it changed, marked as the left bar marks it while the change is unkept.
#[component]
fn ChangeBox(ids: Vec<String>) -> impl IntoView {
    let meta = meta();
    let shell = shell();
    let ids_now = ids.clone();
    let now = Memo::new(move |_| actions(&ids_now));
    let undone = move || now.with(|all| !all.is_empty() && all.iter().all(|a| a.undone));
    let unkept = move || now.with(|all| all.iter().any(|a| !a.undone && !a.kept));
    let said = move || {
        let said = now.with(|all| {
            all.iter()
                .map(|a| a.said.clone())
                .collect::<Vec<_>>()
                .join("; ")
        });
        if undone() {
            say("meta_actions.undone", &[("action", said.into())])
        } else {
            said
        }
    };
    let keep = {
        let (meta, ids) = (meta.clone(), ids.clone());
        move || meta.keep(ids.clone())
    };
    let flip = {
        let (meta, ids) = (meta.clone(), ids.clone());
        move || meta.undo(ids.clone(), !undone())
    };
    let rows = move || {
        let marks: Vec<(String, String, String)> = now.with(|all| {
            all.iter()
                .flat_map(|a| {
                    a.marks
                        .iter()
                        .map(move |m| (m.chat.clone(), m.how.clone(), m.note.clone()))
                })
                .collect()
        });
        let lit = unkept();
        marks
            .into_iter()
            .map(|(id, how, note)| {
                let title = shell.read(|app| {
                    app.hosts
                        .remotes
                        .values()
                        .flat_map(|r| r.chats.iter())
                        .find(|c| c.id == id)
                        .map(client_core::desktop::chat_title)
                        .unwrap_or_else(|| id.chars().take(8).collect())
                });
                let class = if lit { format!("meta-mark meta-{how}") } else { "meta-mark".to_owned() };
                view! {
                    <li class="change-row">
                        <span class=class>{title}</span>
                        {(!note.is_empty()).then(|| view! { <span class="dim-label caption">{note}</span> })}
                    </li>
                }
            })
            .collect_view()
    };
    view! {
        <div class="tool-card change-box" class:undone=undone>
            <div class="tool-line">
                <span class="tool-header change-said">{said}</span>
                <Show when=unkept>
                    <IconButton icon="object-select-symbolic" tip=say("meta.keep", &[]) on_click=keep.clone()/>
                </Show>
                <IconButton
                    icon=Signal::derive(move || if undone() { "edit-redo-symbolic" } else { "edit-undo-symbolic" }.to_owned())
                    tip=Signal::derive(move || say(if undone() { "common.redo" } else { "common.undo" }, &[]))
                    on_click=flip
                />
            </div>
            <ul class="change-rows">{rows}</ul>
        </div>
    }
}

/// Chats Meta showed (show chats): rows to click, a chat's title and where it is.
#[component]
fn ShownChats(chats: Vec<(String, String)>) -> impl IntoView {
    let shell = shell();
    let rows = move || {
        chats
            .iter()
            .map(|(host, id)| {
                let (title, sub) = shell.read(|app| {
                    let remote = app.hosts.remotes.get(host);
                    let chat = remote.and_then(|r| r.chats.iter().find(|c| c.id == *id));
                    let home = remote.and_then(|r| r.info.as_ref()).and_then(|i| i.home.as_deref());
                    let title = chat.map(client_core::desktop::chat_title).unwrap_or_else(|| id.chars().take(8).collect());
                    let folder = chat
                        .and_then(|c| c.cwd.clone().flatten())
                        .map(|cwd| client_core::desktop::pretty_path(&cwd, home))
                        .unwrap_or_default();
                    (title, folder)
                });
                let item = client_core::state::HostItem { host: host.clone(), id: id.clone() };
                view! {
                    <li>
                        <button type="button" class="flat shown-row" on:click=move |_| crate::sidebar::open_chat(item.clone())>
                            <Icon name="baude-claude-symbolic"/>
                            <span class="shown-text">
                                <span class="row-title">{title}</span>
                                <span class="dim-label caption">{sub}</span>
                            </span>
                            <Icon name="go-next-symbolic"/>
                        </button>
                    </li>
                }
            })
            .collect_view()
    };
    view! { <ul class="boxed-list shown-chats">{rows}</ul> }
}

/// The changes bar over the box (MetaTools._changes_bar): how many changes in the left bar aren't kept, with Keep
/// and Undo for them all.
#[component]
fn ChangesBar() -> impl IntoView {
    let meta = meta();
    let unkept = {
        let meta = meta.clone();
        Memo::new(move |_| {
            meta.journal_changed.track();
            meta.journal
                .lock()
                .map(|j| j.unkept().iter().map(|a| a.id.clone()).collect::<Vec<_>>())
                .unwrap_or_default()
        })
    };
    let keep = {
        let meta = meta.clone();
        move || meta.keep(unkept.get_untracked())
    };
    let undo = {
        let meta = meta.clone();
        move || meta.undo(unkept.get_untracked(), true)
    };
    view! {
        <div class="changes-bar" hidden=move || unkept.with(Vec::is_empty)>
            <span class="row-title">{move || say("meta.changes", &[("n", unkept.with(Vec::len).to_string().into())])}</span>
            <button type="button" class="flat" on:click=move |_| keep()>{say("meta.keep", &[])}</button>
            <button type="button" class="flat" on:click=move |_| undo()>{say("common.undo", &[])}</button>
        </div>
    }
}

/// Under the box: Rotate, the working dots while a turn runs, and the context meter.
#[component]
fn Foot() -> impl IntoView {
    let meta = meta();
    let chat = meta.chat;
    let thinking = move || chat.with(|c| c.thinking);
    let context = move || chat.with(|c| c.context.clone());
    let rotate = {
        let meta = meta.clone();
        move |_| meta.rotate()
    };
    view! {
        <div class="meta-foot">
            <button type="button" class="flat" title=say("meta.rotate_tip", &[]) on:click=rotate>{say("sidebar.rotate", &[])}</button>
            <span class="working-dots" role="status" title=say("common.working", &[]) hidden=move || !thinking()>
                <span class="visually-hidden">{say("common.working", &[])}</span>
                <span aria-hidden="true">"•••"</span>
            </span>
            <span class="spacer"></span>
            {move || {
                let (said, title, full) = match context() {
                    Some((used, full)) => (
                        used,
                        say("context_usage.usage_percent", &[("percent", format!("{:.0}%", full * 100.0).into()), ("categories", "".into())]),
                        full,
                    ),
                    None => (say("context_usage.nothing", &[]), say("context_usage.tooltip", &[]), 0.0),
                };
                let level = if full > 0.85 { "full" } else if full > 0.6 { "filling" } else { "" };
                view! {
                    <span class=format!("context-meter {level}") title=title.clone() role="meter" aria-label=title
                        aria-valuemin="0" aria-valuemax="100" aria-valuenow=format!("{:.0}", full * 100.0)>
                        <span class="context-fill" style:width=format!("{:.0}%", full * 100.0)></span>
                        <span class="context-text">{said}</span>
                    </span>
                }
            }}
        </div>
    }
}
