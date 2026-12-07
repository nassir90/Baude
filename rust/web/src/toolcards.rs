//! A tool call as toolcards.ToolCard draws it: one line, its name in bold, the toggles that open what it was
//! given and what came back (Output once there's some, Error for a failed one), a line on what it's for, and a
//! spinner while it runs; what the toggles open goes under it. A failed one's border is red.

use client_core::{
    copy::say,
    history::{ToolCall, input_word, tool_label},
};
use leptos::prelude::*;

use crate::markdownview::code_block;

#[component]
pub fn ToolCard(tool: ToolCall) -> impl IntoView {
    // (a call that asked the person: the ask in its place while it waits, as the Inbox shows it)
    if client_core::inboxask::ASKS_PERSON.contains(&tool.name.as_str())
        && let Some(id) = tool
            .output
            .as_deref()
            .and_then(client_core::inboxask::ask_made)
    {
        return view! { <AskInChat id=id tool=tool.clone()/> }.into_any();
    }
    view! { <Call tool=tool/> }.into_any()
}

/// An ask a chat's model made, shown under its call as the Inbox shows it (inboxview.AskInChat): its title and a
/// quiet Reply, then the ask cut a few lines down, live; once it's answered or gone, the call's own card and
/// "Answered in the Inbox".
#[component]
fn AskInChat(id: String, tool: ToolCall) -> impl IntoView {
    let shell = crate::app::shell();
    let ask = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let host = shell
                .view
                .with(|v| v.selected_chat.as_ref().map(|c| c.host.clone()))?;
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

#[component]
fn Call(tool: ToolCall) -> impl IntoView {
    let input_open = RwSignal::new(false);
    let output_open = RwSignal::new(false);
    let language = if tool.is_shell() { "bash" } else { "json" };
    let output = tool.output.clone().map(|text| {
        let word = say(
            if tool.failed {
                "meta.error"
            } else {
                "meta.output"
            },
            &[],
        );
        (word, text)
    });
    let output_toggle = output.as_ref().map(|(word, _)| {
        let word = word.clone();
        view! {
            <button
                type="button"
                class="tool-toggle"
                aria-expanded=move || output_open.get().to_string()
                on:click=move |_| output_open.update(|open| *open = !*open)
            >
                {word}
            </button>
        }
    });
    view! {
        <div class="tool-card" class:error=tool.failed>
            <div class="tool-line">
                <strong class="tool-name">{tool_label(&tool.name)}</strong>
                <span class="tool-toggles">
                    <button
                        type="button"
                        class="tool-toggle"
                        aria-expanded=move || input_open.get().to_string()
                        on:click=move |_| input_open.update(|open| *open = !*open)
                    >
                        {input_word(&tool.name)}
                    </button>
                    {output_toggle}
                </span>
                <span class="tool-header">{tool.description.clone()}</span>
                {tool.output.is_none().then(|| view! {
                    <span class="spinner" role="status" aria-label=say("common.working", &[])></span>
                })}
            </div>
            <Show when=move || input_open.get()>{code_block(language, tool.body.clone())}</Show>
            {output.map(|(_, text)| view! { <Show when=move || output_open.get()>{code_block("", text.clone())}</Show> })}
        </div>
    }
}
