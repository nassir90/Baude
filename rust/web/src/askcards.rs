//! What a chat's agent asks the person, answered in the chat: a permission's Allow, Always allow and Deny, the
//! questions of an AskUserQuestion as a form (client-core's tool_view::asked), and, over the box, any ask no call shown
//! waits on. Answered once, its buttons are still till its host says it's gone; refused, they're back, why under them.

use client_core::{
    copy::say,
    history::tool_label,
    inbox::PermissionAnswer,
    tool_view::{self, Asked, Picked},
    wire::types::Ask,
};
use leptos::{prelude::*, task::spawn_local};

use crate::{app::{Shell, shell}, toolcards::{Cards, cards}};

/// What's picked under an AskUserQuestion's questions, and Other's words, one each.
#[derive(Clone, Default)]
pub struct Form {
    picked: Vec<Picked>,
    own: Vec<String>,
}

#[derive(Clone)]
enum How {
    Allow,
    /// Allowed now, and whenever the chat's agent asks for this tool again.
    Always(String),
    Deny,
    Skip,
    /// The call's input with its answers.
    // (the tool's own, free form, given back)
    Answered(serde_json::Value),
}

fn answer(cards: Cards, shell: &Shell, request: String, how: How) {
    let Some(chat) = cards.chat.get_untracked() else { return };
    let Some(client) = shell.network.client(&chat.host) else { return };
    let about = cards.here(&request);
    cards.trouble.update(|t| { t.remove(&about); });
    cards.answered.update(|a| { a.insert(about.clone()); });
    let (answer, always) = match how {
        How::Allow => (PermissionAnswer::Allow, None),
        How::Always(tool) => (PermissionAnswer::Allow, Some(tool)),
        How::Deny => (PermissionAnswer::Deny, None),
        How::Skip => (PermissionAnswer::Skip, None),
        How::Answered(input) => (PermissionAnswer::Answered(input), None),
    };
    // (refused, this call's allowed all the same: said on its own)
    if let Some(tool) = always {
        let (client, session) = (client.clone(), chat.id.clone());
        let about = about.clone();
        spawn_local(async move {
            if let Err(why) = client.always_allow(&session, &tool).await {
                let why = why.to_string();
                cards.tell(about, say("asks.not_always_allowed", &[("tool", tool_label(&tool).into()), ("why", why.as_str().into())]));
            }
        });
    }
    spawn_local(async move {
        if let Err(why) = client.answer_permission_as(&chat.id, &request, answer).await {
            cards.answered.update(|a| { a.remove(&about); });
            cards.tell(about, why.to_string());
        }
    });
}

/// Allow, Always allow (a tool named) and Deny.
#[component]
fn Buttons(request: String, tool: String, label: String) -> impl IntoView {
    let (cards, shell) = (cards(), shell());
    let answered = {
        let about = cards.here(&request);
        Memo::new(move |_| cards.answered.with(|a| a.contains(&about)))
    };
    let button = |class: &'static str, word: String, how: How| {
        let (shell, request) = (shell.clone(), request.clone());
        view! {
            <button type="button" class=class disabled=move || answered.get()
                on:click=move |_| answer(cards, &shell, request.clone(), how.clone())>{word}</button>
        }
    };
    let always = (!tool.is_empty())
        .then(|| button("", say("asks.always_allow", &[("tool", label.as_str().into())]), How::Always(tool)));
    view! {
        <div class="ask-buttons">
            {button("suggested-action", say("common.allow", &[]), How::Allow)}
            {always}
            {button("destructive-action", say("common.deny", &[]), How::Deny)}
        </div>
        {cards.trouble_line(cards.here(&request))}
    }
}

/// What a call waits on, under what it would run: a permission, or an AskUserQuestion's questions.
// (input: the call's own, free form)
#[component]
pub fn AskRow(ask: Ask, name: String, input: serde_json::Value) -> impl IntoView {
    if name == "AskUserQuestion" {
        return view! { <Questions request=ask.request_id input=input/> }.into_any();
    }
    let tool = ask.tool.flatten().unwrap_or_else(|| name.clone());
    view! { <Buttons request=ask.request_id tool=tool label=tool_label(&name)/> }.into_any()
}

/// An AskUserQuestion's form: each question, its header dim before it, its options (one picked, or several where it
/// says so) with their descriptions, and Other with a box for one's own words. Answer sends them once every question
/// has one; Skip declines them all.
#[component]
fn Questions(request: String, input: serde_json::Value) -> impl IntoView {
    let (cards, shell) = (cards(), shell());
    let asked = tool_view::asked(&input);
    // (kept by its ask, so the card drawn again keeps what's picked; not the card's to let go of)
    let form = cards.forms.try_update_value(|forms| {
        *forms.entry(cards.here(&request)).or_insert_with(|| {
            let form = Form { picked: vec![Picked::default(); asked.len()], own: vec![String::new(); asked.len()] };
            cards.owner.with_value(|owner| owner.with(|| RwSignal::new(form)))
        })
    });
    let Some(form) = form else { return ().into_any() };
    if form.with_untracked(|f| f.picked.len() != asked.len()) {
        form.set(Form { picked: vec![Picked::default(); asked.len()], own: vec![String::new(); asked.len()] });
    }
    let answered = {
        let about = cards.here(&request);
        Memo::new(move |_| cards.answered.with(|a| a.contains(&about)))
    };
    let input = StoredValue::new(input);
    let ready = move || form.with(|f| input.with_value(|i| tool_view::answered_input(i, &f.picked, &f.own)));
    let questions = asked
        .into_iter()
        .enumerate()
        .map(|(n, q)| question(n, q, format!("{request}:{n}"), form, answered))
        .collect_view();
    let send = {
        let (shell, request) = (shell.clone(), request.clone());
        move |_| {
            if let Some(input) = untrack(ready) {
                answer(cards, &shell, request.clone(), How::Answered(input));
            }
        }
    };
    let skip = {
        let request = request.clone();
        move |_| answer(cards, &shell, request.clone(), How::Skip)
    };
    view! {
        <div class="questions">
            {questions}
            <div class="ask-buttons">
                <button type="button" class="suggested-action" disabled=move || answered.get() || ready().is_none() on:click=send>
                    {say("asks.answer", &[])}
                </button>
                <button type="button" class="flat" disabled=move || answered.get() on:click=skip>{say("asks.skip", &[])}</button>
            </div>
            {cards.trouble_line(cards.here(&request))}
        </div>
    }
    .into_any()
}

fn question(n: usize, q: Asked, group: String, form: RwSignal<Form>, answered: Memo<bool>) -> impl IntoView {
    let several = q.several;
    let choice = move |at: Option<usize>, label: String, about: String| {
        let on = move || form.with(|f| f.picked.get(n).is_some_and(|p| at.map_or(p.other, |i| p.chosen.contains(&i))));
        view! {
            <label class="choice">
                <input type=if several { "checkbox" } else { "radio" } name=group.clone() prop:checked=on
                    disabled=move || answered.get()
                    on:change=move |_| form.update(|f| if let Some(p) = f.picked.get_mut(n) { p.pick(at, several) })/>
                <span class="choice-words">
                    <span>{label}</span>
                    {(!about.is_empty()).then(|| view! { <span class="dim-label">{about}</span> })}
                </span>
            </label>
        }
    };
    let options = q.options.into_iter().enumerate().map(|(i, (label, about))| choice(Some(i), label, about)).collect_view();
    let other = choice(None, say("common.other", &[]), String::new());
    view! {
        <fieldset class="question">
            <legend>
                {(!q.header.is_empty()).then(|| view! { <span class="dim-label question-header">{q.header}</span> })}
                <strong>{q.question}</strong>
            </legend>
            {options}
            {other}
            <Show when=move || form.with(|f| f.picked.get(n).is_some_and(|p| p.other))>
                <input type="text" class="own-answer" placeholder=say("asks.own_answer", &[]) aria-label=say("asks.own_answer", &[])
                    disabled=move || answered.get()
                    prop:value=move || form.with(|f| f.own.get(n).cloned().unwrap_or_default())
                    on:input=move |e| form.update(|f| if let Some(own) = f.own.get_mut(n) { *own = event_target_value(&e) })/>
            </Show>
        </fieldset>
    }
}

/// The asks no call shown waits on (tool_view::unplaced_asks), each a card of its own over the box.
#[component]
pub fn Unplaced(asks: Memo<Vec<Ask>>) -> impl IntoView {
    let cards = cards();
    view! {
        <For each=move || asks.get() key=move |ask| cards.here(&ask.request_id) children=|ask| {
            let tool = ask.tool.clone().flatten().unwrap_or_default();
            let label = if tool.is_empty() { say("asks.a_tool", &[]) } else { tool_label(&tool) };
            let what = tool_view::ask_line(&ask);
            view! {
                <div class="tool-card asking unplaced-ask">
                    <strong>{label.clone()}</strong>
                    {(!what.is_empty()).then(|| view! { <div class="dim-label unplaced-what">{what}</div> })}
                    <Buttons request=ask.request_id tool=tool label=label/>
                </div>
            }
        }/>
    }
}
