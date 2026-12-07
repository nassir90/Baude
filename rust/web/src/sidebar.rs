//! The sessions sidebar (sessionsidebar.py, the GTK frontend's sidebar.rs): a search over every chat, then
//! client-core's groups (Bots, each folder, Archived), each chat a row with its status dot. A click opens the
//! chat.

use client_core::{
    copy::say,
    desktop::{self, Dot, SidebarGroup, SidebarRow},
    state::HostItem,
};
use leptos::{prelude::*, task::spawn_local};

use crate::{
    app::shell,
    widgets::{Avatar, Icon, IconButton, Shaded},
};

#[component]
pub fn Sidebar() -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    // (worked out once per change, and drawn again only where it differs)
    let groups = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let view = view.get();
            shell.read(|app| desktop::sidebar_groups(app, &view, None, &[]))
        })
    };
    provide_context(groups);
    view! {
        <nav class="session-sidebar baude-sidebar baude-frame" aria-label=say("sidebar.sessions", &[])>
            <div class="sidebar-top">
                <InboxRow/>
                <MetaRow/>
                <label class="search-entry">
                    <Icon name="system-search-symbolic"/>
                    <input
                        type="search"
                        placeholder=say("sidebar.search", &[])
                        aria-label=say("sidebar.search", &[])
                        prop:value=move || view.with(|v| v.sidebar_query.clone())
                        on:input=move |e| view.update(|v| v.sidebar_query = event_target_value(&e))
                    />
                </label>
            </div>
            <div class="sidebar-list">
                <For
                    each=move || groups.get()
                    key=|group| (group.key.clone(), group.title.clone(), group.current)
                    children=move |group| view! { <Group group=group/> }
                />
            </div>
        </nav>
    }
}

#[component]
fn Group(group: SidebarGroup) -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let key = group.key.clone();
    let folded = {
        let key = key.clone();
        move || view.with(|v| v.folded_groups.contains(&key))
    };
    let groups = expect_context::<Memo<Vec<SidebarGroup>>>();
    let rows = {
        let key = key.clone();
        Memo::new(move |_| {
            groups.with(|groups| {
                groups
                    .iter()
                    .find(|group| group.key == key)
                    .map(|group| group.rows.clone())
                    .unwrap_or_default()
            })
        })
    };
    let toggle = {
        let key = key.clone();
        move || {
            view.update(|v| {
                if !v.folded_groups.remove(&key) {
                    v.folded_groups.insert(key.clone());
                }
            })
        }
    };
    let heading = (!group.bots).then(|| {
        let tooltip = if group.tooltip.is_empty() { group.title.clone() } else { group.tooltip.clone() };
        let folded_icon = folded.clone();
        let folded_tip = folded.clone();
        view! {
            <div class="sidebar-header">
                <h2 class="sidebar-folder" class:current=group.current title=tooltip>{group.title.clone()}</h2>
                <IconButton
                    icon=Signal::derive(move || {
                        if folded_icon() { "pan-end-symbolic" } else { "pan-down-symbolic" }.to_owned()
                    })
                    tip=Signal::derive(move || {
                        say(if folded_tip() { "common.expand" } else { "common.collapse" }, &[])
                    })
                    class="folder-arrow"
                    on_click=toggle
                />
            </div>
        }
    });
    view! {
        <section class="sidebar-group" class:bots=group.bots>
            {heading}
            <ul class="navigation-sidebar" hidden=folded>
                <For
                    each=move || rows.get()
                    key=|row| (row.item(), desktop::chat_title(&row.chat), row.depth, row.dot, row.dead)
                    children=move |row| view! { <ChatRow row=row/> }
                />
            </ul>
        </section>
    }
}

#[component]
fn ChatRow(row: SidebarRow) -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let item = row.item();
    let selected = {
        let item = item.clone();
        Signal::derive(move || shell.view.with(|v| v.selected_chat.as_ref() == Some(&item)))
    };
    let open = {
        let item = item.clone();
        move |_| open_chat(item.clone())
    };
    let title = desktop::chat_title(&row.chat);
    let title_for_face = title.clone();
    // (what Meta changed and isn't kept, or points at: marked behind the name, said in its tooltip)
    let marks = crate::meta::meta().marks;
    let id = row.chat.id.clone();
    let mark = Memo::new(move |_| marks.with(|m| m.get(&id).cloned()));
    let mark_class = move || {
        mark.with(|m| {
            m.as_ref()
                .map(|(m, _)| format!("meta-mark meta-{}", m.how))
                .unwrap_or_default()
        })
    };
    let mark_tip = move || {
        mark.with(|m| {
            m.as_ref().map(|(m, said)| {
                if m.note.is_empty() {
                    say("meta_actions.by_meta", &[("action", said.clone().into())])
                } else {
                    say(
                        "meta_actions.by_meta_note",
                        &[
                            ("action", said.clone().into()),
                            ("note", m.note.clone().into()),
                        ],
                    )
                }
            })
        })
    };
    // (a Bot: its picture beside its name, the row twice a chat's height)
    let bot = row.chat.bot.clone().flatten().map(|b| {
        let stamp = b.picture.clone().flatten().map(|p| p.to_string());
        stamp.map(|stamp| (row.host.clone(), row.chat.id.clone(), stamp))
    });
    view! {
        <li class="chat-row" class:sub-row={row.depth > 0} class:selected=selected class:bot-row=bot.is_some()>
            <button
                type="button"
                class="row-button"
                aria-current=move || selected.get().then_some("page")
                style:padding-left=format!("calc(var(--rows-start) + {}px)", row.depth * 18)
                on:click=open
            >
                {bot.clone().map(|key| match key {
                    Some(key) => view! { <Avatar name=title_for_face.clone() size=32 bot=key/> }.into_any(),
                    None => view! { <Avatar name=title_for_face.clone() size=32/> }.into_any(),
                })}
                <span class="row-title" class:fork-title={row.depth > 0}>
                    <span class=mark_class title=mark_tip>
                        <Shaded text=title query=Signal::derive(move || view.with(|v| v.sidebar_query.clone()))/>
                    </span>
                </span>
                {move || mark.with(|m| m.as_ref().filter(|(m, _)| !m.note.is_empty()).map(|(m, _)| m.note.clone()))
                    .map(|note| view! { <span class="dim-label caption meta-note">{note}</span> })}
                {row.dead.then(|| view! {
                    <span class="dim-label" title=say("sidebar.no_connection", &[])>
                        <Icon name="baude-no-connection-symbolic"/>
                        <span class="visually-hidden">{say("sidebar.no_connection", &[])}</span>
                    </span>
                })}
                <StatusDot dot=row.dot/>
            </button>
        </li>
    }
}

/// A chat's dot: working, waiting, done; none while it's inactive (sessionsidebar.StatusDot).
#[component]
fn StatusDot(dot: Dot) -> impl IntoView {
    let tip = match dot {
        Dot::Working => say("common.working", &[]),
        Dot::Waiting => say("asks.waiting", &[]),
        Dot::Done => say("sidebar.finished", &[]),
        Dot::Inactive => String::new(),
    };
    (dot != Dot::Inactive).then(|| {
        view! {
            <span class=format!("status-dot {}", dot.css()) role="img" aria-label=tip.clone() title=tip></span>
        }
    })
}

/// Opens a chat in the window and attaches to it, so its transcript comes and this window answers what it asks.
pub fn open_chat(item: HostItem) {
    let shell = shell();
    shell.view.update(|v| v.open_chat(item.clone()));
    if let Some(client) = shell.network.client(&item.host) {
        spawn_local(async move {
            let _ = client.attach_chat(&item.id, true).await;
        });
    }
}

/// The Inbox's row over Search sessions (inboxview.InboxRow): its icon, its name, and how many things wait on you.
#[component]
fn InboxRow() -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let count = Memo::new(move |_| shell.read(client_core::inbox::waiting_count));
    let open = move || view.with(|v| v.inbox_open);
    view! {
        <button
            type="button"
            class="flat sidebar-action"
            class:selected=open
            title=say("inbox.tip", &[])
            aria-current=move || open().then_some("page")
            on:click=move |_| view.update(|v| v.show_inbox())
        >
            <Icon name="mail-unread-symbolic"/>
            <span class="row-title">{say("inbox.title", &[])}</span>
            <span class="dim-label" hidden=move || count.get() == 0>{move || count.get().to_string()}</span>
            <span class="inbox-waiting" aria-hidden="true" hidden=move || count.get() == 0></span>
        </button>
    }
}

/// Meta's row under the Inbox (sessionsidebar's meta_row): its icon and name; Meta's page shown in the main area.
#[component]
fn MetaRow() -> impl IntoView {
    let view = shell().view;
    let open = move || view.with(|v| v.meta_open);
    view! {
        <button
            type="button"
            class="flat sidebar-action"
            class:selected=open
            title=say("meta.row_tip", &[])
            aria-current=move || open().then_some("page")
            on:click=move |_| view.update(|v| v.show_meta())
        >
            <Icon name="baude-meta-symbolic"/>
            <span class="row-title">{say("meta_settings.title", &[])}</span>
        </button>
    }
}
