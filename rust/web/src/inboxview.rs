//! The Inbox (inboxview.py, schema/ui/Inbox.page.json), drawn from client-core's `inbox`: its search and its
//! Bots and hosts filters at the top left, then each ask a card (its title, who asked, when, its body cut a few
//! lines down with More, its form and buttons always shown), those Queued, Dismissed folded under its days,
//! then Warnings, Pending requests and Running, each a heading that folds.

use client_core::{
    copy::{Arg, say},
    inbox::{self, AskRef, ChatRef, Filters, Warning},
    rt,
    wire::types::InboxAskStatus,
};
use leptos::{prelude::*, task::spawn_local};

use crate::{
    app::shell,
    hostfilter::{Face, HostFilter, Words},
    inboxask::{AskPage, AskView},
    sidebar::open_chat,
    widgets::{Avatar, Icon, IconButton, Shaded},
};

/// The Inbox in the main area: its tabs (its list first, pinned, then each ask opened), and the one picked.
#[component]
pub fn InboxPage() -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let tabs = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let items = view.with(|v| v.inbox_tabs.clone());
            if items.is_empty() {
                return Vec::new();
            }
            shell.read(|app| {
                let none = Default::default();
                let all = inbox::inbox(
                    app,
                    &Filters {
                        query: "",
                        bots: &none,
                        hosts: &none,
                    },
                    rt::now(),
                );
                // (a tab stays while its ask is listed: answered elsewhere, it says so; closed by hand, or once
                // something's sent from it)
                let every: Vec<&AskRef> = all
                    .asks
                    .iter()
                    .chain(&all.replied)
                    .chain(all.dismissed.iter().flat_map(|d| &d.asks))
                    .collect();
                items
                    .into_iter()
                    .filter_map(|item| {
                        every
                            .iter()
                            .find(|a| a.item() == item)
                            .map(|a| (*a).clone())
                    })
                    .collect::<Vec<AskRef>>()
            })
        })
    };
    // (a memo: the page under the tabs is drawn again only when the tab shown, or its ask, changes, not on every
    // change to the window's view, such as a letter typed in the search)
    // (by the ask alone: its page is made once and kept up as the ask changes, its box and form keeping what's in them)
    let picked = Memo::new(move |_| {
        let item = view.with(|v| v.selected_ask.clone())?;
        tabs.with(|tabs| tabs.iter().any(|a| a.item() == item))
            .then_some(item)
    });
    let picked = move || picked.get();
    view! {
        <div class="inbox-page">
            <nav class="tab-bar" aria-label=say("inbox.title", &[])>
                <button type="button" class="tab pinned" class:selected=move || picked().is_none()
                    aria-current=move || picked().is_none().then_some("page")
                    title=say("inbox.title", &[]) aria-label=say("inbox.title", &[])
                    on:click=move |_| view.update(|v| v.selected_ask = None)>
                    <Icon name="mail-unread-symbolic"/>
                </button>
                <For
                    each=move || tabs.get()
                    key=|a| (a.item(), a.tab_title())
                    children=move |a| {
                        let item = a.item();
                        let (open, close) = (item.clone(), item.clone());
                        let lit = Signal::derive(move || view.with(|v| v.selected_ask.as_ref() == Some(&item)));
                        view! {
                            <div class="tab" class:selected=lit>
                                <button type="button" class="flat tab-title" aria-current=move || lit.get().then_some("page") on:click=move |_| view.update(|v| v.selected_ask = Some(open.clone()))>
                                    <Icon name="alarm-symbolic"/>
                                    <span>{a.tab_title()}</span>
                                </button>
                                <IconButton icon="window-close-symbolic" tip=say("common.close", &[]) class="tab-close"
                                    on_click=move || view.update(|v| {
                                        v.inbox_tabs.retain(|t| t != &close);
                                        if v.selected_ask.as_ref() == Some(&close) { v.selected_ask = None; }
                                    })/>
                            </div>
                        }
                    }
                />
            </nav>
            {move || match picked() {
                Some(item) => view! { <AskPage item=item/> }.into_any(),
                None => view! { <InboxList/> }.into_any(),
            }}
        </div>
    }
}

/// The Inbox's list: its search and filters, then every ask and group.
#[component]
fn InboxList() -> impl IntoView {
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
                    .map(|name| {
                        // (its picture, where a listed Bot of that name has one)
                        let face = app.hosts.remotes.iter().find_map(|(key, remote)| {
                            remote.chats.iter().find_map(|c| {
                                let bot = c.bot.clone().flatten().filter(|b| b.name == name)?;
                                Some((
                                    key.clone(),
                                    c.id.clone(),
                                    bot.picture.flatten()?.to_string(),
                                ))
                            })
                        });
                        (name.clone(), name, Face::Bot(face))
                    })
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
                    .map(|(key, remote)| {
                        let icon = if remote.phone() {
                            "phone-symbolic"
                        } else {
                            "network-server-symbolic"
                        };
                        (
                            key.clone(),
                            remote.label().unwrap_or(key).to_owned(),
                            Face::Icon(icon),
                        )
                    })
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
                <div class="linked inbox-views" role="group">
                    <button type="button" aria-pressed=move || (!view.with(|v| v.inbox_pictures)).to_string()
                        on:click=move |_| view.update(|v| v.inbox_pictures = false)>{say("inbox.view_asks", &[])}</button>
                    <button type="button" aria-pressed=move || view.with(|v| v.inbox_pictures).to_string()
                        on:click=move |_| view.update(|v| v.inbox_pictures = true)>{say("inbox.view_pictures", &[])}</button>
                </div>
            </div>
            <Show when=move || view.with(|v| v.inbox_pictures)>
                <Gallery inbox=inbox/>
            </Show>
            <div class="inbox-list" class:hidden=move || view.with(|v| v.inbox_pictures)>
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
                            key=|c| (c.host.clone(), c.chat.id.clone(), c.dot, c.tag.clone(), c.model.as_ref().map(|m| m.label.clone()), c.runs.clone(), c.depth, c.permission.as_ref().map(|p| p.request_id.clone()), c.dead, client_core::desktop::chat_title(&c.chat))
                            children=|c| view! { <ChatRow row=c pending=true/> }
                        />
                    </ul>
                </Section>
                <Section name="running" title=say("signal.running", &[]) shown=Signal::derive(move || inbox.with(|i| !i.running.is_empty()))>
                    <ul class="navigation-sidebar">
                        <For
                            each=move || inbox.get().running
                            key=|c| (c.host.clone(), c.chat.id.clone(), c.dot, c.tag.clone(), c.model.as_ref().map(|m| m.label.clone()), c.runs.clone(), c.depth, c.permission.as_ref().map(|p| p.request_id.clone()), c.dead, client_core::desktop::chat_title(&c.chat))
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
    let network = shell().network;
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
        if let Some(client) = network.client(&host) {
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
    let network = shell().network;
    let view = shell().view;
    let note = RwSignal::new(None::<String>);
    let client = move || network.client(&item.host);
    let session = row.chat.id.clone();
    let answers = row.permission.clone().map(|ask| ask.request_id).map(|request| {
        let (allow_client, deny_client) = (client.clone(), client.clone());
        let (s1, s2, r1, r2) = (session.clone(), session.clone(), request.clone(), request);
        view! {
            <button type="button" class="flat" on:click=move |_| answer(allow_client(), s1.clone(), r1.clone(), true, note)>
                {say("common.allow", &[])}
            </button>
            <button type="button" class="flat" on:click=move |_| answer(deny_client(), s2.clone(), r2.clone(), false, note)>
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
                    spawn_local(async move {
                        if client.send_chat(&session, &say("cut_short.message", &[])).await.is_err() {
                            note.set(Some(say("inbox.not_waiting", &[])));
                        }
                    });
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
    // (a Bot: its picture, small, before its name)
    let face = row.chat.bot.clone().flatten().map(|b| {
        let name = b.name.clone();
        match b.picture.clone().flatten().map(|p| p.to_string()) {
            Some(stamp) => view! { <Avatar name=name size=20 bot=(row.host.clone(), row.chat.id.clone(), stamp)/> }.into_any(),
            None => view! { <Avatar name=name size=20/> }.into_any(),
        }
    });
    view! {
        <li class="chat-row" class:sub-row={row.depth > 0} style:--depth=row.depth.to_string()>
            <div class="row-line">
                <button type="button" class="row-button" on:click=open>
                    {face}
                    <span class="row-title">
                        <Shaded text=title query=Signal::derive(move || view.with(|v| v.inbox_query.clone()))/>
                    </span>
                    {(!row.tag.is_empty()).then(|| view! { <span class="row-tag">{row.tag.clone()}</span> })}
                    {model}
                    {(!pending).then(|| view! { <span class="row-tag">{row.host_label.clone()}</span> })}
                    <span class=format!("status-dot {}", row.dot.css()) aria-hidden="true"></span>
                </button>
                {answers}
                {cut}
                {row.dead.then(|| view! {
                    <span class="dim-label" title=say("sidebar.no_connection", &[])>
                        <Icon name="baude-no-connection-symbolic"/>
                        <span class="visually-hidden">{say("sidebar.no_connection", &[])}</span>
                    </span>
                })}
                <span class="error caption" role="alert" hidden=move || note.with(Option::is_none)>{move || note.get()}</span>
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

/// A permission answered; refused (it's no longer waiting), said on its row.
fn answer(
    client: Option<client_core::connection::Client>,
    session: String,
    request: String,
    allow: bool,
    note: RwSignal<Option<String>>,
) {
    if let Some(client) = client {
        spawn_local(async move {
            if client
                .answer_permission(&session, &request, allow)
                .await
                .is_err()
            {
                note.set(Some(say("inbox.not_waiting", &[])));
            }
        });
    }
}

/// An ask in the list: its title (which opens it in a tab of its own), when (a stopped one: why it wasn't
/// answered) and its dot, then the ask itself, cut a few lines down.
#[component]
fn AskCard(ask: AskRef) -> impl IntoView {
    let view = shell().view;
    let version = RwSignal::new(None::<usize>);
    let stopped = ask.stopped();
    let title = ask.title();
    let when = ask
        .stopped_reason()
        .unwrap_or_else(|| inbox::clock_when(ask.ask.at.as_f64().unwrap_or(0.0), rt::now()));
    let item = ask.item();
    view! {
        <article class="card ask-card" class:stopped=stopped aria-label=title.clone()>
            <header class="ask-head">
                <h2 class="heading ask-title" class:struck=stopped>
                    <button type="button" class="link-button" on:click=move |_| view.update(|v| v.open_ask(item.clone()))>
                        <Shaded text=title.clone() query=Signal::derive(move || view.with(|v| v.inbox_query.clone()))/>
                    </button>
                </h2>
                <span class="dim-label caption">{when}</span>
            </header>
            <div class="dim-label caption ask-from">
                {crate::inboxask::ask_face(&ask)}
                <button type="button" class="link-button" on:click={
                    let chat = client_core::state::HostItem { host: ask.host.clone(), id: ask.ask.session.clone() };
                    move |_| crate::sidebar::open_chat(chat.clone())
                }>{ask.from_line()}</button>
                <crate::inboxask::AskMenu ask=ask.clone() version=version/>
            </div>
            {match ask.ask.status {
                InboxAskStatus::Answered | InboxAskStatus::Withdrawn => view! { <Said ask=ask/> }.into_any(),
                _ => {
                    let latest = ask.ask.versions.len().saturating_sub(1);
                    view! { {move || view! { <AskView ask=ask.clone() cut=true version=version.get().unwrap_or(latest)/> }} }.into_any()
                }
            }}
        </article>
    }
}

/// The Inbox's Pictures (inboxview.Gallery): every picture of the asks the search and filters leave, newest
/// first, under each day's heading; each cropped to 16:10, its ask's title under it, then who asked and when.
/// The picture opens large; the words open the ask.
#[component]
fn Gallery(inbox: Memo<inbox::Inbox>) -> impl IntoView {
    use crate::imageviews::{AskPicture, PictureSource};
    let view = shell().view;
    let days = Memo::new(move |_| {
        let now = rt::now();
        let mut days: Vec<(
            String,
            String,
            Vec<(AskRef, client_core::inboxask::Preview)>,
        )> = Vec::new();
        inbox.with(|i| {
            let mut asks: Vec<&AskRef> = i
                .asks
                .iter()
                .chain(&i.replied)
                .chain(i.dismissed.iter().flat_map(|d| &d.asks))
                .collect();
            asks.sort_by(|a, b| {
                b.ask
                    .at
                    .as_f64()
                    .unwrap_or(0.0)
                    .total_cmp(&a.ask.at.as_f64().unwrap_or(0.0))
            });
            for a in asks {
                let Some(latest) = a.latest() else { continue };
                let (key, label) = inbox::date_group(a.ask.at.as_f64().unwrap_or(0.0), now);
                for p in client_core::inboxask::gallery_pictures(latest) {
                    match days.last_mut().filter(|d| d.0 == key) {
                        Some(day) => day.2.push((a.clone(), p)),
                        None => days.push((key.clone(), label.clone(), vec![(a.clone(), p)])),
                    }
                }
            }
        });
        days
    });
    let searched = move || {
        view.with(|v| {
            !v.inbox_query.trim().is_empty()
                || !v.inbox_bots.is_empty()
                || !v.inbox_hosts.is_empty()
        })
    };
    view! {
        <div class="inbox-list gallery">
            {move || days.with(Vec::is_empty).then(|| view! {
                <p class="inbox-empty dim-label">{say(if searched() { "find.no_matches" } else { "inbox.no_pictures" }, &[])}</p>
            })}
            <For
                each=move || days.get()
                key=|(key, _, tiles)| (key.clone(), tiles.iter().map(|(a, p)| (a.ask.id.clone(), p.name.clone())).collect::<Vec<_>>())
                children=move |(_, label, tiles)| view! {
                    <h2 class="sidebar-folder inbox-day">{label}</h2>
                    <div class="gallery-grid">
                        {tiles.into_iter().map(|(a, p)| {
                            let n = a.latest().and_then(|v| v.n.as_ref()).and_then(|n| n.as_i64()).unwrap_or(a.ask.versions.len() as i64);
                            let source = PictureSource {
                                host: a.host.clone(),
                                ask: a.ask.id.clone(),
                                version: n,
                                pictures: a.latest().map(|v| v.pictures.clone()).unwrap_or_default(),
                            };
                            let item = a.item();
                            let when = inbox::clock_when(a.ask.at.as_f64().unwrap_or(0.0), rt::now());
                            view! {
                                <figure class="gallery-tile">
                                    <AskPicture source=source name=p.name.clone() alt=p.alt.clone()/>
                                    <figcaption>
                                        <button type="button" class="link-button" on:click=move |_| view.update(|v| v.open_ask(item.clone()))>
                                            <strong>{a.title()}</strong>
                                        </button>
                                        <span class="dim-label caption">{format!("{} · {when}", a.asker)}</span>
                                    </figcaption>
                                </figure>
                            }
                        }).collect_view()}
                    </div>
                }
            />
        </div>
    }
}

/// An answered ask's last word, in place of the ask (AskCard.done_summary): what was said (written, or the button
/// pressed) as a bubble, Queued with Send now while its asker has yet to take it; else Dismissed (without telling)
/// or Withdrawn.
#[component]
fn Said(ask: AskRef) -> impl IntoView {
    let network = shell().network;
    let answer = ask.ask.answer.clone().flatten();
    let queued = ask
        .ask
        .comments
        .iter()
        .flatten()
        .rev()
        .find(|c| c.pending)
        .cloned();
    let pressed = answer
        .as_ref()
        .filter(|a| a.button.as_i64().is_some_and(|b| b >= 0))
        .map(|a| a.label.clone());
    let said = queued
        .as_ref()
        .map(|c| c.text.clone())
        .or_else(|| answer.as_ref().and_then(|a| a.text.clone().flatten()))
        .or(pressed)
        .filter(|s| !s.is_empty());
    let withdrawn = ask.ask.status == InboxAskStatus::Withdrawn;
    match (said, withdrawn) {
        (Some(said), false) => {
            let send_now = queued.map(|c| {
                let (host, id) = (ask.host.clone(), ask.ask.id.clone());
                view! {
                    <span class="dim-label caption">{say("inbox.comment_pending", &[])}</span>
                    <button type="button" class="flat" on:click=move |_| {
                        let (id, comment) = (id.clone(), c.id.clone());
                        if let Some(client) = network.client(&host) {
                            spawn_local(async move { let _ = client.inbox_send_now(&id, &comment).await; });
                        }
                    }>{say("inbox.send_comment_now", &[])}</button>
                }
            });
            view! {
                <div class="message user">
                    <crate::markdownview::Markdown source=said class="user-bubble ask-comment"/>
                </div>
                <div class="ask-buttons">{send_now}</div>
            }
            .into_any()
        }
        _ => {
            let quiet = answer
                .as_ref()
                .and_then(|a| a.quiet.flatten())
                .unwrap_or(false);
            let key = if withdrawn {
                "inbox.withdrawn"
            } else if quiet {
                "inbox.dismissed_quietly"
            } else {
                "inbox.dismissed"
            };
            view! { <p class="dim-label">{say(key, &[])}</p> }.into_any()
        }
    }
}
