//! The Inbox (inboxview.py, schema/ui/Inbox.page.json), drawn from client-core's `inbox`: its search and its
//! Bots and hosts filters at the top left, then each ask a card (its title, who asked, when, its body cut a few
//! lines down with More, its form and buttons always shown), those Queued, Dismissed folded under its days,
//! then Warnings, Pending requests and Running, each a heading that folds.

use client_core::{
    copy::{Arg, say},
    inbox::{self, AskRef, ChatRef, Filters, Warning},
    rt,
    wire::types::{InboxButtonStyle, TaskField, TaskFieldType},
};
use leptos::{prelude::*, task::spawn_local};
use serde_json::{Map, Value};

use crate::{
    app::shell,
    hostfilter::{HostFilter, Words},
    markdownview::Markdown,
    sidebar::open_chat,
    widgets::{Icon, IconButton},
};

#[component]
pub fn InboxPage() -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let inbox = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let view = view.get();
            let filters = Filters {
                query: &view.inbox_query,
                bots: &view.inbox_bots,
                hosts: &view.inbox_hosts,
            };
            shell.read(|app| inbox::inbox(app, &filters, rt::now()))
        })
    };
    let bots = {
        let shell = shell.clone();
        Signal::derive(move || {
            shell.read(|app| {
                inbox::inbox_bots(app)
                    .into_iter()
                    .map(|n| (n.clone(), n))
                    .collect::<Vec<_>>()
            })
        })
    };
    let hosts = {
        let shell = shell.clone();
        Signal::derive(move || {
            shell.read(|app| {
                app.hosts
                    .remotes
                    .iter()
                    .map(|(key, remote)| (key.clone(), remote.label().unwrap_or(key).to_owned()))
                    .collect::<Vec<_>>()
            })
        })
    };
    let dismissed_open = move || view.with(|v| v.dismissed_inbox_open);
    view! {
        <section class="inbox" aria-label=say("inbox.title", &[])>
            <div class="inbox-top">
                <label class="search-entry">
                    <Icon name="system-search-symbolic"/>
                    <input
                        type="search"
                        placeholder=say("inbox.search", &[])
                        aria-label=say("inbox.search", &[])
                        prop:value=move || view.with(|v| v.inbox_query.clone())
                        on:input=move |e| view.update(|v| v.inbox_query = event_target_value(&e))
                    />
                </label>
                <HostFilter
                    items=bots
                    picked=Signal::derive(move || view.with(|v| v.inbox_bots.clone()))
                    on_pick=move |picks| view.update(|v| v.inbox_bots = picks)
                    words=Words {
                        tip: say("inbox.bots_tip", &[]),
                        all: say("inbox.all_bots", &[]),
                        none: say("inbox.no_bots", &[]),
                        search: say("inbox.search_bots", &[]),
                    }
                />
                <HostFilter
                    items=hosts
                    picked=Signal::derive(move || view.with(|v| v.inbox_hosts.clone()))
                    on_pick=move |picks| view.update(|v| v.inbox_hosts = picks)
                    words=Words {
                        tip: say("subscriptions.hosts", &[]),
                        all: say("subscriptions.all_hosts", &[]),
                        none: say("subscriptions.no_hosts", &[]),
                        search: say("subscriptions.search_hosts", &[]),
                    }
                />
            </div>
            <div class="inbox-list">
                <For
                    each=move || inbox.get().asks
                    key=ask_key
                    children=|a| view! { <AskCard ask=a/> }
                />
                <Show when=move || inbox.with(|i| !i.replied.is_empty())>
                    <h2 class="sidebar-folder inbox-heading">{say("inbox.comment_pending", &[])}</h2>
                    <For
                        each=move || inbox.get().replied
                        key=ask_key
                        children=|a| view! { <AskCard ask=a/> }
                    />
                </Show>
                <Show when=move || inbox.with(|i| !i.dismissed.is_empty())>
                    <Heading
                        title=say("inbox.dismissed", &[])
                        folded=Signal::derive(move || !dismissed_open())
                        on_toggle=move || view.update(|v| v.dismissed_inbox_open = !v.dismissed_inbox_open)
                    />
                    <Show when=dismissed_open>
                        <For
                            each=move || inbox.get().dismissed
                            key=|day| (day.key.clone(), day.asks.iter().map(ask_key).collect::<Vec<_>>())
                            children=|day| view! {
                                <h3 class="sidebar-folder inbox-day">{day.label.clone()}</h3>
                                {day.asks.into_iter().map(|a| view! { <AskCard ask=a/> }).collect_view()}
                            }
                        />
                    </Show>
                </Show>
                <Section name="warnings" title=say("usage_alerts.warnings", &[]) shown=Signal::derive(move || inbox.with(|i| !i.warnings.is_empty()))>
                    <For
                        each=move || inbox.get().warnings
                        key=|w| (w.host.clone(), w.alert.key.clone(), w.alert.window.clone(), w.alert.percent.to_string())
                        children=|w| view! { <WarningRow warning=w/> }
                    />
                </Section>
                <Section name="pending" title=say("inbox.pending_requests", &[]) shown=Signal::derive(move || inbox.with(|i| !i.pending.is_empty()))>
                    <ul class="navigation-sidebar">
                        <For
                            each=move || inbox.get().pending
                            key=|c| (c.host.clone(), c.chat.id.clone(), c.dot, c.tag.clone(), c.model.as_ref().map(|m| m.label.clone()), c.runs.clone())
                            children=|c| view! { <ChatRow row=c pending=true/> }
                        />
                    </ul>
                </Section>
                <Section name="running" title=say("signal.running", &[]) shown=Signal::derive(move || inbox.with(|i| !i.running.is_empty()))>
                    <ul class="navigation-sidebar">
                        <For
                            each=move || inbox.get().running
                            key=|c| (c.host.clone(), c.chat.id.clone(), c.dot, c.tag.clone(), c.model.as_ref().map(|m| m.label.clone()), c.runs.clone())
                            children=|c| view! { <ChatRow row=c pending=false/> }
                        />
                    </ul>
                </Section>
                {move || inbox.get().empty.map(|empty| view! { <p class="inbox-empty dim-label">{empty}</p> })}
            </div>
        </section>
    }
}

/// What tells an ask's card from another, and changes when anything it shows does.
fn ask_key(a: &AskRef) -> (String, String, usize, usize, bool, bool, bool) {
    let status = a.stopped() as usize + 2 * a.needs_you() as usize;
    (
        a.host.clone(),
        a.ask.id.clone(),
        a.ask.versions.len(),
        a.ask.comments.as_ref().map_or(0, Vec::len) * 4 + status,
        a.ask.answer.as_ref().is_some_and(Option::is_some),
        a.ask.proposal.as_ref().is_some_and(Option::is_some),
        a.alive,
    )
}

/// A group's heading, its arrow folding what's under it (markdownview.group_header).
#[component]
fn Heading(
    title: String,
    folded: Signal<bool>,
    on_toggle: impl Fn() + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <div class="sidebar-header inbox-heading">
            <h2 class="sidebar-folder">{title}</h2>
            <IconButton
                icon=Signal::derive(move || if folded.get() { "pan-end-symbolic" } else { "pan-down-symbolic" }.to_owned())
                tip=Signal::derive(move || say(if folded.get() { "common.expand" } else { "common.collapse" }, &[]))
                class="folder-arrow"
                on_click=on_toggle
            />
        </div>
    }
}

/// Warnings, Pending or Running: its heading, folded as the person left it (ViewState.inbox_folded), and what's in it.
#[component]
fn Section(
    name: &'static str,
    title: String,
    shown: Signal<bool>,
    children: ChildrenFn,
) -> impl IntoView {
    let children = StoredValue::new(children);
    let view = shell().view;
    let folded = Signal::derive(move || view.with(|v| v.inbox_folded.contains(name)));
    let toggle = move || {
        view.update(|v| {
            if !v.inbox_folded.remove(name) {
                v.inbox_folded.insert(name.to_owned());
            }
        })
    };
    view! {
        <Show when=move || shown.get()>
            <Heading title=title.clone() folded=folded on_toggle=toggle/>
            <Show when=move || !folded.get()>{children.with_value(|c| c())}</Show>
        </Show>
    }
}

/// A usage alert: its sign, its words, and Dismiss, its only button.
#[component]
fn WarningRow(warning: Warning) -> impl IntoView {
    let alert = warning.alert.clone();
    let window = if alert.window == "five_hour" {
        "usage_alerts.five_hour"
    } else {
        "usage_alerts.seven_day"
    };
    let mut words = vec![say(
        window,
        &[
            ("name", alert.name.clone().into()),
            (
                "percent",
                Arg::Number(alert.percent.as_f64().unwrap_or(0.0)),
            ),
        ],
    )];
    if let Some(resets) = alert.resets.as_ref().and_then(|r| r.as_f64()) {
        let now = rt::now();
        words.push(say(
            "usage_alerts.resets",
            &[("time", inbox::clock_when(resets, now).into())],
        ));
    }
    words.push(say(
        "usage_alerts.chats",
        &[("n", Arg::Number(alert.chats.as_i64().unwrap_or(0) as f64))],
    ));
    let line = words.join(" · ");
    let dismiss = move |_| {
        let (host, alert) = (warning.host.clone(), warning.alert.clone());
        if let Some(client) = shell().network.client(&host) {
            spawn_local(async move {
                let _ = client.usage_alert_dismiss(&alert).await;
            });
        }
    };
    view! {
        <div class="usage-alert">
            <Icon name="dialog-warning-symbolic"/>
            <span class="row-title" title=line.clone()>{line.clone()}</span>
            <button type="button" class="flat" title=say("usage_alerts.dismiss_tip", &[]) on:click=dismiss>
                {say("code_apart.dismiss", &[])}
            </button>
        </div>
    }
}

/// A chat in Pending or Running, drawn as the sidebar's rows: its title, what it waits on or runs on, its dot;
/// a permission's Allow and Deny, a cut-short chat's Continue.
#[component]
fn ChatRow(row: ChatRef, pending: bool) -> impl IntoView {
    let item = client_core::state::HostItem {
        host: row.host.clone(),
        id: row.chat.id.clone(),
    };
    let title = client_core::desktop::chat_title(&row.chat);
    let client = move || shell().network.client(&item.host);
    let session = row.chat.id.clone();
    let answers = row.permission.clone().map(|ask| ask.request_id).map(|request| {
        let (allow_client, deny_client) = (client.clone(), client.clone());
        let (s1, s2, r1, r2) = (session.clone(), session.clone(), request.clone(), request);
        view! {
            <button type="button" class="flat" on:click=move |_| answer(allow_client(), s1.clone(), r1.clone(), true)>
                {say("common.allow", &[])}
            </button>
            <button type="button" class="flat" on:click=move |_| answer(deny_client(), s2.clone(), r2.clone(), false)>
                {say("common.deny", &[])}
            </button>
        }
    });
    let cut = (pending && row.permission.is_none() && row.chat.cut.as_ref().is_some_and(Option::is_some)).then(|| {
        let (client, session) = (client.clone(), session.clone());
        view! {
            <button type="button" class="flat" on:click=move |_| {
                if let Some(client) = client() {
                    let session = session.clone();
                    spawn_local(async move { let _ = client.send_chat(&session, &say("cut_short.message", &[])).await; });
                }
            }>{say("common.continue", &[])}</button>
        }
    });
    let model = row.model.clone().map(|m| {
        view! {
            <span class="row-model">
                {m.icon().map(|icon| view! { <Icon name=icon/> })}
                <span class="dim-label">{m.label.clone()}</span>
            </span>
        }
    });
    let open = {
        let item = client_core::state::HostItem {
            host: row.host.clone(),
            id: row.chat.id.clone(),
        };
        move |_| open_chat(item.clone())
    };
    let runs = row.runs.clone();
    view! {
        <li class="chat-row">
            <div class="row-line">
                <button type="button" class="row-button" on:click=open>
                    <span class="row-title">{title}</span>
                    {(!row.tag.is_empty()).then(|| view! { <span class="row-tag">{row.tag.clone()}</span> })}
                    {model}
                    {(!pending).then(|| view! { <span class="row-tag">{row.host_label.clone()}</span> })}
                    <span class=format!("status-dot {}", row.dot.css()) aria-hidden="true"></span>
                </button>
                {answers}
                {cut}
            </div>
        </li>
        {runs.into_iter().map(|(name, asking)| view! {
            <li class="chat-row sub-row">
                <div class="row-button run-row">
                    <span class="row-title">{name}</span>
                    <span class=format!("status-dot {}", if asking { "waiting" } else { "working" }) aria-hidden="true"></span>
                </div>
            </li>
        }).collect_view()}
    }
}

fn answer(
    client: Option<client_core::connection::Client>,
    session: String,
    request: String,
    allow: bool,
) {
    if let Some(client) = client {
        spawn_local(async move {
            let _ = client.answer_permission(&session, &request, allow).await;
        });
    }
}

/// An ask in the list: its title, when (a stopped one: why it wasn't answered), who asked, then its body cut a few
/// lines down, its form and its buttons, and Dismiss (or, stopped, Remove).
#[component]
fn AskCard(ask: AskRef) -> impl IntoView {
    let shell = shell();
    let error = RwSignal::new(None::<String>);
    let values = RwSignal::new(Map::<String, Value>::new());
    let version = ask.latest().cloned();
    let stopped = ask.stopped();
    let title = ask.title();
    let when = ask
        .stopped_reason()
        .unwrap_or_else(|| inbox::clock_when(ask.ask.at.as_f64().unwrap_or(0.0), rt::now()));
    let body = version.as_ref().map(inbox::under_title).unwrap_or_default();
    let fields = version.as_ref().map(|v| v.form.clone()).unwrap_or_default();
    let buttons = version
        .as_ref()
        .map(|v| v.buttons.clone())
        .unwrap_or_default();
    let n = version
        .as_ref()
        .and_then(|v| v.n.as_ref())
        .and_then(|n| n.as_i64());
    let (host, id) = (ask.host.clone(), ask.ask.id.clone());
    let act = {
        let (shell, host) = (shell.clone(), host.clone());
        move |what: Action| {
            let Some(client) = shell.network.client(&host) else {
                return;
            };
            let (id, values) = (id.clone(), values.get_untracked());
            error.set(None);
            spawn_local(async move {
                let done = match what {
                    Action::Press(i) => client.inbox_press(&id, i, values, n).await,
                    Action::Dismiss(quiet) => client.inbox_dismiss(&id, quiet).await,
                    Action::Remove => client.inbox_remove(&id).await,
                };
                if let Err(why) = done {
                    error.set(Some(why.to_string()));
                }
            });
        }
    };
    let more = RwSignal::new(false);
    // (cut only when it's taller than the cut: measured once it's drawn)
    let long = RwSignal::new(false);
    let body_ref = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        if let Some(body) = body_ref.get() {
            request_animation_frame(move || long.set(body.scroll_height() > CUT));
        }
    });
    let buttons_view = buttons
        .into_iter()
        .enumerate()
        .map(|(i, b)| {
            let class = match b.style {
                Some(InboxButtonStyle::Primary) => "suggested-action".to_owned(),
                Some(style) => format!("ask-{}", serde_json::to_value(style).ok().and_then(|v| v.as_str().map(str::to_owned)).unwrap_or_default()),
                None => String::new(),
            };
            let act = act.clone();
            view! {
                <button type="button" class=class disabled=stopped on:click=move |_| act(Action::Press(i))>{b.label.clone()}</button>
            }
        })
        .collect_view();
    let dismiss = {
        let act = act.clone();
        (!stopped).then(move || {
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
        })
    };
    let remove = stopped.then(|| {
        let act = act.clone();
        view! { <button type="button" class="flat" on:click=move |_| act(Action::Remove)>{say("common.remove", &[])}</button> }
    });
    view! {
        <article class="card ask-card" class:stopped=stopped aria-label=title.clone()>
            <header class="ask-head">
                <h2 class="heading ask-title" class:struck=stopped>{title.clone()}</h2>
                <span class="dim-label caption">{when}</span>
                {(!stopped && ask.needs_you()).then(|| view! { <span class="status-dot waiting" aria-hidden="true"></span> })}
            </header>
            <p class="dim-label caption ask-from">{ask.from_line()}</p>
            <div class="ask-body" class:cut=move || long.get() && !more.get() node_ref=body_ref>
                <Markdown source=body.clone()/>
            </div>
            <Show when=move || long.get()>
                <button type="button" class="flat ask-more" aria-expanded=move || more.get().to_string() on:click=move |_| more.update(|m| *m = !*m)>
                    {move || say(if more.get() { "inbox.show_less" } else { "inbox.more" }, &[])}
                </button>
            </Show>
            {(!fields.is_empty()).then(|| view! {
                <div class="boxed-list ask-form">
                    {fields.into_iter().map(|f| view! { <FieldRow field=f values=values disabled=stopped/> }).collect_view()}
                </div>
            })}
            <div class="ask-buttons">{buttons_view}{dismiss}{remove}</div>
            <p class="error" role="alert" hidden=move || error.get().is_none()>{move || error.get()}</p>
        </article>
    }
}

/// How much of an ask's body the list shows before More (inboxview.CUT), in px.
const CUT: i32 = 160;

#[derive(Clone, Copy)]
enum Action {
    Press(usize),
    Dismiss(bool),
    Remove,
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
    if let Some(default) = field.default.clone().filter(|d| !d.is_null()) {
        values.update(|v| {
            v.entry(name.clone()).or_insert(default);
        });
    }
    let current = {
        let name = name.clone();
        move || values.with(|v| v.get(&name).cloned().unwrap_or(Value::Null))
    };
    let set = {
        let name = name.clone();
        move |value: Value| {
            values.update(|v| {
                v.insert(name.clone(), value);
            })
        }
    };
    let input = match field.r#type {
        TaskFieldType::Bool => {
            let (current, set) = (current.clone(), set.clone());
            view! {
                <input type="checkbox" role="switch" disabled=disabled prop:checked=move || current() == Value::Bool(true)
                    on:change=move |e| set(Value::Bool(event_target_checked(&e)))/>
            }
            .into_any()
        }
        TaskFieldType::Choice => {
            let choices = field.choices.clone().flatten().unwrap_or_default();
            let (current, set) = (current.clone(), set.clone());
            view! {
                <select disabled=disabled on:change=move |e| set(Value::String(event_target_value(&e)))>
                    {choices.into_iter().map(|c| {
                        let (c2, value, current) = (c.clone(), c.clone(), current.clone());
                        view! { <option value=value selected=move || current().as_str() == Some(c2.as_str())>{c}</option> }
                    }).collect_view()}
                </select>
            }
            .into_any()
        }
        TaskFieldType::Number => {
            let (current, set) = (current.clone(), set.clone());
            view! {
                <input type="number" disabled=disabled prop:value=move || current().to_string().trim_matches('"').replace("null", "")
                    on:input=move |e| set(event_target_value(&e).parse::<f64>().ok().and_then(serde_json::Number::from_f64).map_or(Value::Null, Value::Number))/>
            }
            .into_any()
        }
        TaskFieldType::Text => {
            let (current, set) = (current.clone(), set.clone());
            view! {
                <input type="text" disabled=disabled prop:value=move || current().as_str().unwrap_or_default().to_owned()
                    on:input=move |e| set(Value::String(event_target_value(&e)))/>
            }
            .into_any()
        }
    };
    view! {
        <label class="entry-row field-row">
            <span>{label}</span>
            {input}
        </label>
    }
}
