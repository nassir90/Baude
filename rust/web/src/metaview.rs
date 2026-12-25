//! Meta's page (the desktop's meta_page.rs), in the main area from its row under the Inbox: its conversation drawn as any
//! chat's is, Keep and Undo under a call that changed something, then over its box what a tool showed, what it asks,
//! the changes it made in the left bar and its forms; and under it Rotate, the working dots, its model, cost and context.

use std::sync::Arc;

use client_core::{
    copy::{Arg, say},
    desktop,
    dots::Dots,
    history::ToolCall,
    meta::call_key,
    meta_settings,
    state::HostItem,
};
use leptos::prelude::*;

use crate::{
    app::shell,
    meta::{Shown, meta},
    metaforms::{PinnedForms, done},
    rowmenu,
    toolcards::UnderCall,
    transcript::Blocks,
    widgets::{Icon, IconButton},
};

#[component]
pub fn MetaPage() -> impl IntoView {
    let meta = meta();
    let under: UnderCall = Arc::new(|tool: &ToolCall| {
        let (batch, form) = (batch(tool), done(tool));
        (batch.is_some() || form.is_some()).then(|| view! { {batch} {form} }.into_any())
    });
    Effect::new(|_| focus(BOX));
    view! {
        <section class="chat-pane meta-page" aria-label=say("meta_settings.title", &[])>
            <Blocks blocks=meta.blocks chat=meta.chat under=under/>
            <Going/>
            <div class="meta-over">
                <ShownThere/>
                <Question/>
                <Changes/>
                <p class="error caption" role="alert" hidden=move || meta.note.with(Option::is_none)>{move || meta.note.get()}</p>
                <PinnedForms/>
            </div>
            <MetaBox/>
            <Foot/>
        </section>
    }
}

/// Meta's box on its page.
pub const BOX: &str = ".meta-page .composer textarea";

/// The keys in what selector finds, once it's drawn.
pub fn focus(selector: &'static str) {
    request_animation_frame(move || {
        use wasm_bindgen::JsCast;
        let found = document().query_selector(selector).ok().flatten();
        if let Some(on) = found.and_then(|on| on.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = on.focus();
        }
    });
}

/// What's said to it and not in its conversation yet.
#[component]
fn Going() -> impl IntoView {
    let meta = meta();
    let going = Memo::new(move |_| {
        // (a new conversation's first is shown as said in it)
        let first = meta.saying.with(|s| s.first().cloned()).filter(|s| meta.shows_first(&s.text));
        meta.saying.with(|s| s.iter().filter(|s| first.as_ref() != Some(s)).cloned().collect::<Vec<_>>())
    });
    view! {
        <div class="chat-column meta-going" hidden=move || going.with(Vec::is_empty)>
            <For each=move || going.get() key=|s| s.id.clone() children=|s| view! {
                <div class="message user unsent"><crate::markdownview::Markdown source=s.text class="user-bubble"/></div>
            }/>
        </div>
    }
}

/// Keep and Undo (Redo, once all undone) under a call, for what it changed; none for one that changed nothing.
fn batch(tool: &ToolCall) -> Option<impl IntoView + use<>> {
    if !tool.name.starts_with("mcp__app__") {
        return None;
    }
    let (meta, key) = (meta(), StoredValue::new(call_key(&tool.name, &tool.input)));
    let now = move || meta.journal.with(|j| key.with_value(|key| j.batch(key)));
    let state = Memo::new(move |_| {
        let batch = now();
        let tip = batch.iter().map(|a| a.label.clone()).collect::<Vec<_>>().join("\n");
        (!batch.is_empty()).then(|| (batch.iter().any(|a| !a.undone), batch.iter().any(|a| !a.undone && !a.kept), tip))
    });
    let keep = move || {
        let ids: Vec<String> = untrack(now).into_iter().filter(|a| !a.undone).map(|a| a.id).collect();
        meta.keep(&ids);
    };
    let flip = move || {
        let batch = untrack(now);
        let undo = batch.iter().any(|a| !a.undone);
        meta.undo(batch.into_iter().filter(|a| a.undone != undo).map(|a| a.id).collect(), undo);
    };
    Some(move || {
        state.get().map(|(done, unkept, tip)| {
            let (icon, word) = if done { ("edit-undo-symbolic", say("common.undo", &[])) } else { ("edit-redo-symbolic", say("common.redo", &[])) };
            view! {
                <div class="meta-batch">
                    <span class="row-title dim-label" class:undone=!done>{tip}</span>
                    {unkept.then(|| view! { <IconButton icon="object-select-symbolic" tip=say("meta.keep", &[]) on_click=keep/> })}
                    <IconButton icon=icon tip=word on_click=flip/>
                </div>
            }
        })
    })
}

/// A link's words and the arrow after them.
fn onward(words: String, go: impl Fn() + 'static) -> impl IntoView {
    view! {
        <button type="button" class="flat meta-onward" on:click=move |_| go()>
            <span class="row-title">{words}</span>
            <Icon name="go-next-symbolic"/>
        </button>
    }
}

/// What a tool showed under its reply.
#[component]
fn ShownThere() -> impl IntoView {
    let (meta, shell) = (meta(), shell());
    move || {
        Some(match meta.shown.get()? {
            Shown::Setting(title) => view! { <p class="meta-setting">{title}</p> }.into_any(),
            Shown::Access { capability, hosts } => {
                let names = hosts.iter().map(|h| h.name.clone()).collect::<Vec<_>>().join(", ");
                view! { <p class="meta-setting">{capability}" · "{names}</p> }.into_any()
            }
            Shown::Chats(items) => items.into_iter().map(|item| {
                let title = shell.read(|app| app.session(&item).map(desktop::chat_title)).unwrap_or_default();
                let view = shell.view;
                onward(title, move || view.update(|v| v.open_chat(item.clone())))
            }).collect_view().into_any(),
            // (Open <host>: New session's host is it from then on)
            Shown::Host(key) => {
                let (bar, name) = (meta.bar(), meta.bar().host_name(&key));
                let words = say("meta.open_item", &[("name", name.as_str().into())]);
                view! { <button type="button" class="suggested-action" on:click=move |_| bar.pick_host(key.clone(), name.clone())>{words}</button> }.into_any()
            }
            // (Move to Trash…: asked first, as the row's menu asks)
            Shown::Trash(item) => {
                let title = shell.read(|app| app.session(&item).map(desktop::chat_title)).filter(|t| !t.is_empty());
                let words = format!("{}…", say("trash.move_title", &[("title", title.unwrap_or_else(|| say("common.untitled", &[])).into())]));
                let bar = meta.bar();
                view! {
                    <button type="button" class="destructive-action" on:click=move |_| if let Some(facts) = rowmenu::facts(&bar, &item) { bar.ask_trash(&facts) }>{words}</button>
                }.into_any()
            }
        })
    }
}

/// What it asks before it does what can't be undone: the oldest.
#[component]
fn Question() -> impl IntoView {
    let meta = meta();
    let first = Memo::new(move |_| meta.asks.with(|a| a.first().map(|a| (a.id, a.question.clone(), a.button.clone()))));
    move || {
        first.get().map(|(id, question, button)| view! {
            <div class="tool-card asking">
                <span>{question}</span>
                <div class="ask-buttons">
                    <button type="button" class="suggested-action" on:click=move |_| meta.answer(id, true)>{button}</button>
                    <button type="button" on:click=move |_| meta.answer(id, false)>{say("common.deny", &[])}</button>
                </div>
            </div>
        })
    }
}

/// The changes it made in the left bar in its last turn and not kept: one Keep and one Undo for them.
#[component]
fn Changes() -> impl IntoView {
    let meta = meta();
    let unkept = Memo::new(move |_| {
        meta.journal.with(|j| j.pending_sidebar_turn().into_iter().map(|a| (a.id, a.label)).collect::<Vec<_>>())
    });
    let ids = move || unkept.with_untracked(|u| u.iter().map(|(id, _)| id.clone()).collect::<Vec<_>>());
    let said = move || {
        let labels = unkept.with(|u| u.iter().map(|(_, l)| l.clone()).collect::<Vec<_>>()).join(" · ");
        format!("{} · {labels}", say("meta.changes", &[("n", Arg::Number(1.))]))
    };
    view! {
        <Show when=move || !unkept.with(Vec::is_empty)>
            <div class="changes-bar" role="status">
                <span class="row-title" title=said>{said}</span>
                <button type="button" class="flat" on:click=move |_| meta.keep(&ids())>{say("meta.keep", &[])}</button>
                <button type="button" class="flat" on:click=move |_| meta.undo(ids(), true)>{say("common.undo", &[])}</button>
            </div>
        </Show>
    }
}

/// Its box: the wrench, its words (the page's and the shell's alike), send.
#[component]
pub fn MetaBox() -> impl IntoView {
    let (meta, shell) = (meta(), shell());
    let key = say(if crate::composerview::mac() { "composer.send_key_mac" } else { "composer.send_key" }, &[]);
    let model = shell.network.read(|app| meta.saved.with_untracked(|s| meta_settings::model_name(s, &meta_settings::models(s, app))));
    let tip = say("meta.send_tip", &[("model", model.into()), ("shortcut", key.into())]);
    let send: crate::composerview::OnSend = Arc::new(move |words, _| meta.send(words));
    view! {
        <div class="meta-box">
            <Icon name="baude-meta-symbolic"/>
            <crate::composerview::Composer label=say("meta_settings.title", &[]) send_tip=tip send=send draft=None attach=false shared_text=meta.draft/>
        </div>
    }
}

/// Under its box: Rotate, the working dots, its model, what it's cost and how much of its context it's used.
#[component]
fn Foot() -> impl IntoView {
    let (meta, shell) = (meta(), shell());
    let state = Memo::new(move |_| {
        let chat = meta.chat.get();
        let spent = meta.spent.get();
        shell.read(|app| meta.saved.with(|settings| {
            let session = chat.as_ref().and_then(|c| app.session(c));
            let model = session.and_then(|s| s.model.clone().flatten()).unwrap_or_else(|| meta_settings::model(settings));
            let offered = meta_settings::models(settings, app);
            let named = meta_settings::entry(&model, &offered).map_or_else(|| client_core::models::unlisted_name(&model), |m| m.label.clone());
            let usage = session.and_then(|s| s.context.as_ref().and_then(Option::as_ref));
            let icon = client_core::models::icon(&model, &named);
            (named, icon, client_core::chat::cost_text(spent, Some(&model)), client_core::chat::context_shown(usage, Some(&model)))
        }))
    });
    view! {
        <div class="meta-foot caption dim-label">
            <button type="button" class="flat" title=say("meta.rotate_tip", &[]) on:click=move |_| meta.rotate()>{say("sidebar.rotate", &[])}</button>
            <WorkingDots/>
            <span class="meta-model">
                {move || state.with(|s| s.1.clone()).map(|icon| view! { <Icon name=icon/> })}
                <span class="row-title">{move || state.with(|s| s.0.clone())}</span>
            </span>
            <span title=say("status_bar.cost_tip", &[])>{move || state.with(|s| s.2.clone())}</span>
            {move || {
                let (said, full, tip) = state.with(|s| s.3.clone());
                let level = if full >= 0.85 { "full" } else if full >= 0.6 { "filling" } else { "" };
                let part = (full * 100.).clamp(0., 100.);
                view! {
                    <span class=format!("context-meter {level}") title=tip.clone() role="meter" aria-label=tip
                        aria-valuemin="0" aria-valuemax="100" aria-valuenow=format!("{part:.0}")>
                        <span class="context-fill" style:width=format!("{part:.1}%")></span>
                        <span class="context-text">{said}</span>
                    </span>
                }
            }}
        </div>
    }
}

/// Its dots: moving while its agent's at it, amber while it waits on the person, grey while its turn's open and quiet.
#[component]
fn WorkingDots() -> impl IntoView {
    let meta = meta();
    let tip = move || match meta.dots.get() {
        Dots::None => String::new(),
        Dots::Asking => say("asks.waiting", &[]),
        Dots::Working(_) | Dots::Quiet(_) => say("common.working", &[]),
    };
    let there = Memo::new(move |_| meta.dots.get() != Dots::None);
    view! {
        <Show when=move || there.get()>
            <span class="working-dots" class:asking=move || meta.dots.get() == Dots::Asking
                class:quiet=move || matches!(meta.dots.get(), Dots::Quiet(_)) title=tip role="img" aria-label=tip>
                {(1..=3u8).map(|n| view! {
                    <span class:on=move || match meta.dots.get() { Dots::Working(at) => n <= at, Dots::Asking => n == 1, Dots::Quiet(_) => true, Dots::None => false }></span>
                }).collect_view()}
            </span>
        </Show>
    }
}

/// Meta's row under the Inbox, lit while its page is shown.
#[component]
pub fn MetaRow() -> impl IntoView {
    let view = shell().view;
    let open = move || view.with(|v| v.page == Some(client_core::state::MainPage::Meta));
    view! {
        <button type="button" class="flat sidebar-action" class:selected=open title=say("meta.row_tip", &[])
            aria-current=move || open().then_some("page")
            on:click=move |_| meta().open_page()>
            <Icon name="baude-meta-symbolic"/>
            <span class="row-title">{say("meta_settings.title", &[])}</span>
        </button>
    }
}

/// Whether Meta's pointed item out in the left bar.
pub fn marked(item: HostItem) -> Signal<bool> {
    let marked = meta().marked;
    Signal::derive(move || marked.with(|m| m.contains(&item)))
}
