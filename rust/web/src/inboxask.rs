//! An ask (inboxview.py's AskView and AskPage, schema/ui/InboxAsk.page.json): drawn in the Inbox's list as a
//! card, cut a few lines down, or opened in a tab of its own with who it's from and ⋯ (History, and Remove on a
//! stopped one), the thread written under it, and a box that writes to whoever asked.

use client_core::{
    copy::say,
    inbox::{self, AskRef},
    rt,
    wire::types::{
        InboxAskStatus, InboxButtonStyle, InboxProposalStatus, TaskField, TaskFieldType,
    },
};
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Map, Value};
use wasm_bindgen::JsCast;

use crate::{
    app::shell,
    imageviews::{AskPicture, PictureSource},
    markdownview::Markdown,
    widgets::{Icon, IconButton},
};

/// How much of an ask's body the list shows before More (inboxview.CUT), in px.
const CUT: i32 = 160;

#[derive(Clone, Copy)]
enum Action {
    Press(usize),
    Dismiss(bool),
    Remove,
    PutAway,
}

/// The ask's host asked to do something, its refusal said under the buttons.
fn act(
    ask: &AskRef,
    error: RwSignal<Option<String>>,
    values: RwSignal<Map<String, Value>>,
    n: Option<i64>,
) -> impl Fn(Action) + Clone + use<> {
    let (host, id) = (ask.host.clone(), ask.ask.id.clone());
    // (the network taken now: a click's handler, or a future, may run where the page's context isn't)
    let network = shell().network;
    move |what| {
        let Some(client) = network.client(&host) else {
            return;
        };
        let (id, values) = (id.clone(), values.get_untracked());
        error.set(None);
        spawn_local(async move {
            let done = match what {
                Action::Press(i) => client.inbox_press(&id, i, values, n).await,
                Action::Dismiss(quiet) => client.inbox_dismiss(&id, quiet).await,
                Action::Remove => client.inbox_remove(&id).await,
                Action::PutAway => client.inbox_route_off(&id).await,
            };
            if let Err(why) = done {
                error.set(Some(why.to_string()));
            }
        });
    }
}

/// The ask itself: its body (cut in the list), a model's proposed answer, its form, its buttons and Dismiss
/// (Remove on a stopped one). `version`: which of its versions is shown (None: the latest, the one answered).
#[component]
pub fn AskView(
    ask: AskRef,
    cut: bool,
    #[prop(optional)] version: Option<usize>,
    /// The form's values, kept by whoever shows it, so they outlast the ask being drawn again as it changes.
    #[prop(optional)]
    values: Option<RwSignal<Map<String, Value>>>,
    /// Answered elsewhere: shown as it was, its buttons off.
    #[prop(optional)]
    gone: bool,
) -> impl IntoView {
    let error = RwSignal::new(None::<String>);
    let values = values.unwrap_or_else(|| RwSignal::new(Map::<String, Value>::new()));
    let latest = version.is_none_or(|v| v + 1 == ask.ask.versions.len());
    let shown = version
        .and_then(|v| ask.ask.versions.get(v))
        .or(ask.latest())
        .cloned();
    let stopped = ask.stopped();
    let off = stopped || !latest || gone;
    // (a card leaves out a first heading saying its title again; a stopped ask's first heading is struck through)
    let body = shown
        .as_ref()
        .map(|v| client_core::inboxask::body(&ask, v, cut))
        .unwrap_or_default();
    let fields = shown.as_ref().map(|v| v.form.clone()).unwrap_or_default();
    let buttons = shown
        .as_ref()
        .map(|v| v.buttons.clone())
        .unwrap_or_default();
    let n = shown
        .as_ref()
        .and_then(|v| v.n.as_ref())
        .and_then(|n| n.as_i64());
    let act = act(&ask, error, values, n);
    let source = PictureSource {
        host: ask.host.clone(),
        ask: ask.ask.id.clone(),
        version: n.unwrap_or(ask.ask.versions.len() as i64),
        pictures: shown
            .as_ref()
            .map(|v| v.pictures.clone())
            .unwrap_or_default(),
    };
    provide_context(source.clone());
    let more = RwSignal::new(!cut);
    // (an ask with pictures is always cut in the list: its pictures are previewed till it's opened)
    let previews = shown
        .as_ref()
        .map(client_core::inboxask::previewed)
        .unwrap_or_default();
    let long = RwSignal::new(cut && !previews.is_empty());
    let body_ref = NodeRef::<leptos::html::Div>::new();
    if cut {
        // (cut only when it's taller than the cut: measured once it's drawn)
        Effect::new(move |_| {
            if let Some(body) = body_ref.get() {
                request_animation_frame(move || {
                    long.update(|l| *l = *l || body.scroll_height() > CUT)
                });
            }
        });
    }
    // (what the person wrote to its latest version, as bubbles; Queued, with Send now, while its asker's yet to take it)
    let comments = {
        let network = shell().network;
        client_core::inboxask::comments_now(&ask)
            .into_iter()
            .filter(|c| c.by.is_none())
            .map(|c| {
                let send_now = c.pending.then(|| {
                    let (host, id, comment, network) = (ask.host.clone(), ask.ask.id.clone(), c.id.clone(), network.clone());
                    view! {
                        <span class="dim-label caption">{say("inbox.comment_pending", &[])}</span>
                        <button type="button" class="flat" on:click=move |_| {
                            if let Some(client) = network.client(&host) {
                                let (id, comment) = (id.clone(), comment.clone());
                                spawn_local(async move { let _ = client.inbox_send_now(&id, &comment).await; });
                            }
                        }>{say("inbox.send_comment_now", &[])}</button>
                    }
                });
                view! {
                    <div class="message user thread-comment">
                        <Markdown source=c.text.clone() class="user-bubble ask-comment"/>
                        <span class="ask-buttons">{send_now}</span>
                    </div>
                }
            })
            .collect_view()
    };
    let proposal = ask.ask.proposal.clone().flatten();
    let proposed = proposal
        .as_ref()
        .filter(|p| p.status == InboxProposalStatus::Ready)
        .and_then(|p| {
            p.button
                .as_ref()
                .and_then(Option::as_ref)
                .and_then(|b| b.as_i64())
        })
        .map(|b| b as usize);
    let proposal_view = proposal.map(|p| {
        let name = p.name.clone();
        let put_away = act.clone();
        match p.status {
            InboxProposalStatus::Answering => view! {
                <div class="ask-proposal">
                    <span class="spinner" aria-hidden="true"></span>
                    <span>{say("inbox.model_answering", &[("model", name.into())])}</span>
                </div>
            }
            .into_any(),
            InboxProposalStatus::Failed => view! {
                <div class="ask-proposal">
                    <span class="row-title">
                        {say("inbox.model_failed", &[("model", name.into()), ("why", p.text.clone().flatten().unwrap_or_default().into())])}
                    </span>
                    <button type="button" class="flat" on:click=move |_| put_away(Action::PutAway)>{say("code_apart.dismiss", &[])}</button>
                </div>
            }
            .into_any(),
            InboxProposalStatus::Ready => {
                let button = proposed
                    .and_then(|b| buttons.get(b))
                    .map(|b| b.label.clone())
                    .unwrap_or_default();
                view! {
                    <div class="ask-proposal">
                        <div class="row-title">
                            <strong>{say("inbox.model_would_press", &[("model", name.into()), ("button", button.into())])}</strong>
                            {p.text.clone().flatten().map(|why| view! { <p class="dim-label">{why}</p> })}
                        </div>
                        <button type="button" class="flat" on:click=move |_| put_away(Action::PutAway)>{say("code_apart.dismiss", &[])}</button>
                    </div>
                }
                .into_any()
            }
        }
    });
    let tasting = Signal::derive(move || cut && long.get() && !more.get());
    let plain_body = shown
        .as_ref()
        .map(|v| client_core::inboxask::without_pictures(&body, v))
        .unwrap_or_else(|| body.clone());
    // (while it's cut: a row of small previews by More, a picture button's numbered as its plain twin is)
    let preview_row = (!previews.is_empty()).then(|| {
        let all_portrait = previews.iter().all(|p| matches!((p.width, p.height), (Some(w), Some(h)) if h > w));
        let most = if all_portrait { 4 } else { 3 };
        let source = source.clone();
        view! {
            <div class="ask-previews">
                {previews.iter().take(most).map(|p| {
                    let shape = match (p.width, p.height) {
                        (Some(w), Some(h)) if h > 0 => (w as f64 / h as f64).clamp(0.6, 1.6),
                        _ => 1.6,
                    };
                    view! {
                        <span class="ask-preview" style:width=format!("{}px", (88.0 * shape).round())>
                            <AskPicture source=source.clone() name=p.name.clone() alt=p.alt.clone()/>
                            {p.number.map(|n| view! { <span class="ask-number" aria-hidden="true">{n}</span> })}
                        </span>
                    }
                }).collect_view()}
            </div>
        }
    });
    let numbers = shown
        .as_ref()
        .map(client_core::inboxask::numbered)
        .unwrap_or_default();
    let twins = buttons
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let name = b
                .picture
                .clone()
                .flatten()
                .filter(|name| source.meta(name).is_some())?;
            let n = numbers.iter().find(|(p, _)| *p == name).map(|(_, n)| *n);
            let (act, label) = (act.clone(), b.label.clone());
            Some(view! {
                <button type="button" disabled=off on:click=move |_| act(Action::Press(i))>
                    {n.map(|n| view! { <span class="ask-number" aria-hidden="true">{n}</span> })}
                    {label}
                </button>
            })
        })
        .collect_view();
    // (picture buttons first, each its picture large enough to judge, over a button with its label)
    let picture_buttons = buttons
        .iter()
        .enumerate()
        .filter_map(|(i, b)| {
            let name = b.picture.clone().flatten().filter(|name| source.meta(name).is_some())?;
            let (act, label, source) = (act.clone(), b.label.clone(), source.clone());
            Some(view! {
                <div class="picture-unit">
                    <AskPicture source=source name=name alt=label.clone()/>
                    <button type="button" disabled=off on:click=move |_| act(Action::Press(i))>{label.clone()}</button>
                </div>
            })
        })
        .collect::<Vec<_>>();
    let buttons_view = buttons
        .clone()
        .into_iter()
        .enumerate()
        .filter(|(_, b)| b.picture.clone().flatten().is_none_or(|name| source.meta(&name).is_none()))
        .map(|(i, b)| {
            let class = match b.style {
                Some(InboxButtonStyle::Primary) => "suggested-action".to_owned(),
                _ if proposed == Some(i) => "suggested-action".to_owned(),
                Some(style) => format!(
                    "ask-{}",
                    serde_json::to_value(style).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()
                ),
                None => String::new(),
            };
            let act = act.clone();
            view! { <button type="button" class=class disabled=off on:click=move |_| act(Action::Press(i))>{b.label.clone()}</button> }
        })
        .collect_view();
    let dismiss = (!stopped).then(|| {
        let (a, b) = (act.clone(), act.clone());
        let menu = RwSignal::new(false);
        // (a split button, as the desktop's: Dismiss, and beside it Dismiss Without Telling)
        view! {
            <div class="split-button menu-anchor" on:keydown=move |e| if e.key() == "Escape" { menu.set(false) }>
                <button type="button" class="flat" title=say("inbox.dismiss_tip", &[]) on:click=move |_| a(Action::Dismiss(false))>
                    {say("code_apart.dismiss", &[])}
                </button>
                <IconButton icon="pan-down-symbolic" tip=say("inbox.dismiss_quietly", &[]) on_click=move || menu.update(|m| *m = !*m)/>
                <div class="popover menu" role="menu" hidden=move || !menu.get()>
                    <button type="button" role="menuitem" class="flat" on:click=move |_| { menu.set(false); b(Action::Dismiss(true)) }>
                        {say("inbox.dismiss_quietly", &[])}
                    </button>
                </div>
            </div>
        }
    });
    let remove = stopped.then(|| {
        let act = act.clone();
        view! { <button type="button" class="flat" on:click=move |_| act(Action::Remove)>{say("common.remove", &[])}</button> }
    });
    view! {
        <div class="ask-body" class:cut=move || tasting.get() node_ref=body_ref>
            <Show when=move || tasting.get() fallback={let body = body.clone(); move || view! { <Markdown source=body.clone()/> }}>
                <Markdown source=plain_body.clone()/>
            </Show>
        </div>
        <div class="ask-more-row" class:hidden=move || !(cut && long.get())>
                <button type="button" class="flat ask-more" aria-expanded=move || more.get().to_string() on:click=move |_| more.update(|m| *m = !*m)>
                    {move || say(if more.get() { "inbox.show_less" } else { "inbox.more" }, &[])}
                </button>
                <span class="twins" class:hidden=move || !tasting.get()>{preview_row}</span>
        </div>
        {comments}
        {proposal_view}
        // (the form and buttons: in a footer below the scrolling body where the ask has a tab of its own)
        <div class="ask-footer">
        {(!fields.is_empty()).then(|| view! {
            <div class="boxed-list ask-form">
                {fields.into_iter().map(|f| view! { <FieldRow field=f values=values disabled=off/> }).collect_view()}
            </div>
        })}
        {(!picture_buttons.is_empty()).then(|| view! { <div class="picture-grid" class:hidden=move || tasting.get()>{picture_buttons}</div> })}
        <div class="ask-buttons">
            <span class="twins" class:hidden=move || !tasting.get()>{twins}</span>
            {buttons_view}{dismiss}{remove}
            {(!stopped).then(|| view! { <Forward ask=ask.clone() error=error/> })}
        </div>
        <p class="error" role="alert" hidden=move || error.get().is_none()>{move || error.get()}</p>
        </div>
    }
}

/// A form's field as a setting row (widgets.field_row): text, a number, a switch, or one of its choices.
#[component]
fn FieldRow(
    field: TaskField,
    values: RwSignal<Map<String, Value>>,
    disabled: bool,
) -> impl IntoView {
    let name = field.name.clone();
    let label = field
        .label
        .clone()
        .flatten()
        .unwrap_or_else(|| field.name.clone());
    // (every field has a value from the start, as the desktop's rows each say one: its default, else a choice's
    // first, off, or nothing typed)
    let start = field
        .default
        .clone()
        .filter(|d| !d.is_null())
        .unwrap_or_else(|| match field.r#type {
            TaskFieldType::Choice => field
                .choices
                .clone()
                .flatten()
                .and_then(|c| c.into_iter().next())
                .map_or(Value::Null, Value::String),
            TaskFieldType::Bool => Value::Bool(false),
            TaskFieldType::Text => Value::String(String::new()),
            TaskFieldType::Number => Value::Null,
        });
    values.update(|v| {
        v.entry(name.clone()).or_insert(start);
    });
    let current = {
        let name = name.clone();
        move || values.with(|v| v.get(&name).cloned().unwrap_or(Value::Null))
    };
    let set = move |value: Value| {
        values.update(|v| {
            v.insert(name.clone(), value);
        })
    };
    let input = match field.r#type {
        TaskFieldType::Bool => view! {
            <input type="checkbox" disabled=disabled prop:checked={let c = current.clone(); move || c() == Value::Bool(true)}
                on:change={let s = set.clone(); move |e| s(Value::Bool(event_target_checked(&e)))}/>
        }
        .into_any(),
        TaskFieldType::Choice => {
            let choices = field.choices.clone().flatten().unwrap_or_default();
            view! {
                <select disabled=disabled on:change={let s = set.clone(); move |e| s(Value::String(event_target_value(&e)))}>
                    {choices.into_iter().map(|c| {
                        let (c2, value, current) = (c.clone(), c.clone(), current.clone());
                        view! { <option value=value selected=move || current().as_str() == Some(c2.as_str())>{c}</option> }
                    }).collect_view()}
                </select>
            }
            .into_any()
        }
        TaskFieldType::Number => view! {
            <input type="number" disabled=disabled
                prop:value={let c = current.clone(); move || c().as_f64().map(|n| n.to_string()).unwrap_or_default()}
                on:input={let s = set.clone(); move |e| s(event_target_value(&e).parse::<f64>().ok().and_then(serde_json::Number::from_f64).map_or(Value::Null, Value::Number))}/>
        }
        .into_any(),
        TaskFieldType::Text => view! {
            <input type="text" disabled=disabled
                prop:value={let c = current.clone(); move || c().as_str().unwrap_or_default().to_owned()}
                on:input={let s = set.clone(); move |e| s(Value::String(event_target_value(&e)))}/>
        }
        .into_any(),
    };
    // (on/off: a check box before its label, the row toggling it; the rest: the label, then what's entered)
    match field.r#type {
        TaskFieldType::Bool => view! { <label class="entry-row field-row check-row">{input}<span>{label}</span></label> }.into_any(),
        _ => view! { <label class="entry-row field-row"><span>{label}</span>{input}</label> }.into_any(),
    }
}

/// An ask opened in its tab: who it's from and ⋯ (History: its versions; Remove on a stopped one), the ask (the
/// version picked), the thread written under it, and the box that writes to whoever asked.
#[component]
pub fn AskPage(item: client_core::state::HostItem) -> impl IntoView {
    let shell = shell();
    // (the ask as its host says it now; the last it said while it waited, once it's answered elsewhere)
    let found = {
        let (shell, item) = (shell.clone(), item.clone());
        Memo::new(move |_| {
            shell.read(|app| {
                let none = Default::default();
                let all = inbox::inbox(
                    app,
                    &inbox::Filters {
                        query: "",
                        bots: &none,
                        hosts: &none,
                    },
                    rt::now(),
                );
                all.asks
                    .into_iter()
                    .chain(all.replied)
                    .chain(all.dismissed.into_iter().flat_map(|d| d.asks))
                    .find(|a| a.item() == item)
            })
        })
    };
    let Some(first) = found.get_untracked() else {
        return ().into_any();
    };
    let gone = Memo::new(move |_| {
        found.with(|a| {
            a.as_ref().is_none_or(|a| {
                !matches!(
                    a.ask.status,
                    InboxAskStatus::Waiting | InboxAskStatus::Stopped
                )
            })
        })
    });
    let version = RwSignal::new(None::<usize>);
    // (kept by the window, so they outlast the tab, and Meta's fill_ask fills them)
    let values = crate::meta::meta().ask_values(&item);
    let writes = first.writes_to();
    let to = first
        .ask
        .bot
        .clone()
        .flatten()
        .or(first.ask.chat.clone().flatten())
        .unwrap_or_else(|| first.asker.clone());
    let view = shell.view;
    let close = {
        let item = item.clone();
        move || {
            view.update(|v| {
                v.inbox_tabs.retain(|t| t != &item);
                if v.selected_ask.as_ref() == Some(&item) {
                    v.selected_ask = None;
                }
            })
        }
    };
    let title = first.tab_title();
    let body = move || {
        let a = found.get()?;
        let count = a.ask.versions.len();
        let note = if gone.get() {
            Some(say("inbox.gone", &[]))
        } else {
            a.stopped_reason().or_else(|| {
                a.ask
                    .sent_to_name
                    .clone()
                    .flatten()
                    .map(|bot| say("inbox.sent_to", &[("bot", bot.into())]))
            })
        };
        let open_chat = {
            let item = client_core::state::HostItem {
                host: a.host.clone(),
                id: a.ask.session.clone(),
            };
            move |_| crate::sidebar::open_chat(item.clone())
        };
        Some(view! {
            <div class="ask-from-line">
                {ask_face(&a)}
                <button type="button" class="link-button dim-label caption row-title" on:click=open_chat>{a.from_line()}</button>
                {note.map(|note| view! { <span class="dim-label caption">{note}</span> })}
                <AskMenu ask=a.clone() version=version/>
            </div>
            <h2 class="heading ask-page-title">{a.title()}</h2>
            {let shown = a.clone(); move || view! { <AskView ask=shown.clone() cut=false version=version.get().unwrap_or(count.saturating_sub(1)) values=values gone=gone.get()/> }}
            <Thread ask=a.clone()/>
        })
    };
    view! {
        <section class="ask-page" aria-label=title>
            <div class="ask-scroll">
                <div class="chat-column">{body}</div>
            </div>
            {writes.then(|| view! { <AskBox ask=first.clone() to=to.clone() sent=close.clone()/> })}
        </section>
    }
    .into_any()
}

/// The box at an ask's foot (composerview's Composer): what's written goes to whoever asked (inbox_say), with
/// what's attached; its send button's tooltip says to whom.
#[component]
fn AskBox(
    ask: AskRef,
    to: String,
    sent: impl Fn() + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let tip = say("inbox.send_to", &[("bot", to.into())]);
    let (host_of, key_of) = (ask.host.clone(), ask.ask.id.clone());
    let network = shell().network;
    let send: crate::composerview::OnSend = std::sync::Arc::new(move |words, files| {
        let (host, id, network, sent) = (
            ask.host.clone(),
            ask.ask.id.clone(),
            network.clone(),
            sent.clone(),
        );
        Box::pin(async move {
            let client = network
                .client(&host)
                .ok_or_else(|| say("server.host_offline", &[]))?;
            client
                .inbox_say(&id, &words, &files)
                .await
                .map_err(|e| e.to_string())?;
            // (written back to it: its tab closes, as the desktop's does)
            sent();
            Ok(())
        })
    });
    let whose = crate::boxdraft::Whose {
        host: host_of.clone(),
        field: "ask",
        key: key_of.clone(),
    };
    view! { <crate::composerview::Composer label=tip.clone() send_tip=tip send=send draft=Some(whose)/> }
}

/// Forward… (inboxview.forward_popover): every Bot in the mesh, narrowed by a search over their names and hosts
/// (every word matched), the first lit as it opens and moved with ↑ ↓, a message to go with it, and Forward (or
/// Enter on the lit Bot).
#[component]
fn Forward(ask: AskRef, error: RwSignal<Option<String>>) -> impl IntoView {
    let shell = shell();
    let open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let note = RwSignal::new(String::new());
    let lit = RwSignal::new(0usize);
    let search = NodeRef::<leptos::html::Input>::new();
    let bots = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let words: Vec<String> = query
                .get()
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            shell.read(|app| {
                client_core::inboxask::forward_bots(app)
                    .into_iter()
                    .filter(|bot| {
                        let said = bot.words();
                        words.iter().all(|w| said.contains(w.as_str()))
                    })
                    .collect::<Vec<_>>()
            })
        })
    };
    let forward = {
        let (shell, host, id) = (shell.clone(), ask.host.clone(), ask.ask.id.clone());
        move |bot: client_core::inboxask::ForwardBot| {
            let Some(client) = shell.network.client(&host) else {
                return;
            };
            // (a Bot on another host is told by this app, through that host's connection)
            let to = (bot.host != host)
                .then(|| shell.network.client(&bot.host))
                .flatten();
            let (id, words) = (id.clone(), note.get_untracked());
            open.set(false);
            error.set(None);
            spawn_local(async move {
                if let Err(why) = client.inbox_forward(&id, &bot, &words, to.as_ref()).await {
                    error.set(Some(say(
                        "inbox.forward_failed",
                        &[
                            ("bot", bot.name.clone().into()),
                            ("host", bot.host_label.clone().into()),
                            ("why", why.to_string().into()),
                        ],
                    )));
                }
            });
        }
    };
    let on_key = {
        let forward = forward.clone();
        move |e: leptos::ev::KeyboardEvent| match e.key().as_str() {
            "ArrowDown" => {
                e.prevent_default();
                lit.update(|l| *l = (*l + 1).min(bots.with(|b| b.len().saturating_sub(1))));
            }
            "ArrowUp" => {
                e.prevent_default();
                lit.update(|l| *l = l.saturating_sub(1));
            }
            // (Enter forwards to the lit Bot only from the search: on a Bot's own button it's that button's click)
            "Enter"
                if e.target().is_some_and(|t| {
                    t.dyn_ref::<web_sys::HtmlInputElement>()
                        .is_some_and(|i| i.type_() == "search")
                }) =>
            {
                e.prevent_default();
                if let Some(bot) = bots.with(|b| b.get(lit.get_untracked()).cloned()) {
                    forward(bot);
                }
            }
            "Escape" => open.set(false),
            _ => {}
        }
    };
    view! {
        <div class="menu-anchor">
            <button type="button" class="flat" title=say("inbox.forward_tip", &[]) aria-expanded=move || open.get().to_string()
                on:click=move |_| {
                    lit.set(0);
                    open.update(|o| *o = !*o);
                    // (its search takes the keys as it opens: ↑ ↓ move the light, Enter forwards)
                    request_animation_frame(move || if let Some(s) = search.get_untracked() { let _ = s.focus(); });
                }>
                {say("inbox.forward_menu", &[])}
                <Icon name="pan-down-symbolic"/>
            </button>
            <div class="popover forward-menu" hidden=move || !open.get() on:keydown=on_key>
                <label class="search-entry">
                    <Icon name="system-search-symbolic"/>
                    <input type="search" node_ref=search placeholder=say("inbox.search_bots", &[]) aria-label=say("inbox.search_bots", &[])
                        prop:value=query on:input=move |e| { query.set(event_target_value(&e)); lit.set(0) }/>
                </label>
                <ul aria-label=say("inbox.forward_menu", &[])>
                    <For
                        each=move || bots.get().into_iter().enumerate()
                        key=|(i, bot)| (*i, bot.host.clone(), bot.session.clone())
                        children={
                            let forward = forward.clone();
                            move |(i, bot)| {
                                let forward = forward.clone();
                                let here = Signal::derive(move || lit.get() == i);
                                let label = bot.name.clone();
                                let host = bot.host_label.clone();
                                view! {
                                    <li>
                                        <button type="button" class="flat row-button" class:picked=here aria-current=move || here.get().then_some("true")
                                            on:click=move |_| forward(bot.clone())>
                                            <span class="row-title">{label}</span>
                                            <span class="row-tag">{host}</span>
                                        </button>
                                    </li>
                                }
                            }
                        }
                    />
                </ul>
                <input type="text" class="forward-note" placeholder=say("inbox.forward_note_hint", &[])
                    aria-label=say("inbox.forward_note_hint", &[]) prop:value=note on:input=move |e| note.set(event_target_value(&e))/>
                <button type="button" class="suggested-action" disabled=move || bots.with(Vec::is_empty)
                    on:click={
                        let forward = forward.clone();
                        move |_| if let Some(bot) = bots.with(|b| b.get(lit.get_untracked()).cloned()) { forward(bot) }
                    }>
                    {say("browser.forward", &[])}
                </button>
            </div>
        </div>
    }
}

/// An ask's thread (AskPage.draw_thread), folded under Show Thread History at its foot: each earlier version
/// (what it changed from the one before, as Record draws a change, or the whole of it: Changes | Whole once there
/// are two or more) and what was written back between them, oldest first. Not shown with neither.
#[component]
fn Thread(ask: AskRef) -> impl IntoView {
    use client_core::{
        botmemory::{Piece, review},
        inboxask::{ThreadItem, thread},
    };
    let items = thread(&ask);
    if items.is_empty() {
        return ().into_any();
    }
    let open = RwSignal::new(false);
    let whole = RwSignal::new(false);
    let toggles = (ask.ask.versions.len() > 2).then(|| view! {
        <div class="linked" role="group">
            <button type="button" aria-pressed=move || (!whole.get()).to_string() on:click=move |_| whole.set(false)>
                {say("meta.tool_changes", &[])}
            </button>
            <button type="button" aria-pressed=move || whole.get().to_string() on:click=move |_| whole.set(true)>
                {say("inbox.whole", &[])}
            </button>
        </div>
    });
    let now = rt::now();
    let versions = ask.ask.versions.clone();
    let drawn = items
        .into_iter()
        .map(|item| match item {
            ThreadItem::Comment(c) => {
                let when = inbox::clock_when(c.at.as_f64().unwrap_or(0.0), now);
                match c.by.clone() {
                    None => view! {
                        <div class="message user thread-comment">
                            <Markdown source=c.text.clone() class="user-bubble ask-comment"/>
                            <span class="dim-label caption">{when}</span>
                        </div>
                    }
                    .into_any(),
                    Some(by) => view! {
                        <div class="message ask-reply"><strong>{by}</strong><Markdown source=c.text.clone()/>
                            <span class="dim-label caption">{when}</span></div>
                    }
                    .into_any(),
                }
            }
            ThreadItem::Version(n) => {
                let v = versions[n - 1].clone();
                let before = (n > 1).then(|| versions[n - 2].body.clone());
                let when = inbox::clock_when(v.at.as_f64().unwrap_or(0.0), now);
                let body = v.body.clone();
                view! {
                    <div class="ask-thread-item">
                        <div class="ask-head">
                            <strong>{say("inbox.version_n", &[("n", n.to_string().into())])}</strong>
                            <span class="dim-label caption">{when}</span>
                        </div>
                        {move || match (&before, whole.get()) {
                            (Some(old), false) => view! {
                                <div class="changes">
                                    {review(old, &body).into_iter().map(|piece| match piece {
                                        Piece::Same(text) => view! { <span class="same">{text}</span> }.into_any(),
                                        Piece::Changed { old, new } => view! {
                                            <del>{old}</del><ins>{new}</ins>
                                        }.into_any(),
                                    }).collect_view()}
                                </div>
                            }.into_any(),
                            _ => view! { <Markdown source=body.clone()/> }.into_any(),
                        }}
                    </div>
                }
                .into_any()
            }
        })
        .collect_view();
    view! {
        <div class="ask-thread">
            <button type="button" class="flat ask-more" aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|o| *o = !*o)>
                <Icon name=Signal::derive(move || if open.get() { "pan-down-symbolic" } else { "pan-end-symbolic" }.to_owned())/>
                {say("inbox.thread_history", &[])}
            </button>
            <div class="thread-items" class:hidden=move || !open.get()>
                {toggles}
                {drawn}
            </div>
        </div>
    }
    .into_any()
}

/// The asking Bot's picture before an ask's from line (none for a chat that isn't a Bot), and a gone host's mark.
pub fn ask_face(ask: &AskRef) -> impl IntoView + use<> {
    let face = ask.bot_face.clone().map(|(name, stamp)| match stamp {
        Some(stamp) => view! { <crate::widgets::Avatar name=name size=20 bot=(ask.host.clone(), ask.ask.session.clone(), stamp)/> }.into_any(),
        None => view! { <crate::widgets::Avatar name=name size=20/> }.into_any(),
    });
    let gone = (!ask.alive).then(|| {
        view! {
            <span class="dim-label" title=say("sidebar.no_connection", &[])>
                <Icon name="baude-no-connection-symbolic"/>
                <span class="visually-hidden">{say("sidebar.no_connection", &[])}</span>
            </span>
        }
    });
    view! { {face}{gone} }
}

/// An ask's ⋯ (AskView.menu): History, every version with when it came, the one shown ticked (picking one shows it;
/// its buttons work only on the latest), and Remove on a stopped ask.
#[component]
pub fn AskMenu(ask: AskRef, version: RwSignal<Option<usize>>) -> impl IntoView {
    let menu = RwSignal::new(false);
    let count = ask.ask.versions.len();
    let history = ask
        .ask
        .versions
        .iter()
        .enumerate()
        .map(|(i, v)| {
            let label = say(
                "inbox.version_at",
                &[("n", (i + 1).to_string().into()), ("when", inbox::clock_when(v.at.as_f64().unwrap_or(0.0), rt::now()).into())],
            );
            let ticked = move || version.get().unwrap_or(count.saturating_sub(1)) == i;
            view! {
                <button type="button" role="menuitemradio" class="flat" aria-checked=move || ticked().to_string()
                    on:click=move |_| { version.set(Some(i)); menu.set(false); }>
                    {label}
                </button>
            }
        })
        .collect_view();
    let remove = ask.stopped().then(|| {
        let act = act(&ask, RwSignal::new(None), RwSignal::new(Map::new()), None);
        view! { <button type="button" role="menuitem" class="flat" on:click=move |_| act(Action::Remove)>{say("common.remove", &[])}</button> }
    });
    view! {
        <div class="menu-anchor ask-menu" on:keydown=move |e| if e.key() == "Escape" { menu.set(false) }>
            <IconButton icon="view-more-symbolic" tip=say("inbox.more", &[]) on_click=move || menu.update(|m| *m = !*m)/>
            <div class="popover menu" role="menu" hidden=move || !menu.get()>
                <span class="menu-heading">{say("inbox.history", &[])}</span>
                {history}
                {remove}
            </div>
        </div>
    }
}
