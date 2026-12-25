//! The sessions sidebar: New session and the host it starts on, Open folder, the Inbox, a search over every chat and
//! the Hosts and Groups filters, then client-core's groups (Bots, each folder or day, Archived), each chat a row
//! with its marks and its place in its tree. A click opens the chat; a right-click (or a finger held) its menu; Ctrl/⌘
//! or Shift and a click pick several; rows are dragged under a chat, or into a group.

use std::collections::{HashMap, HashSet};

use client_core::{
    copy::say,
    desktop::{self, Dot, SidebarGroup, SidebarRow},
    state::HostItem,
    tree_lines::{Down, Geometry, MARGIN},
};
use leptos::{
    ev::{DragEvent, KeyboardEvent, MouseEvent},
    prelude::*,
    task::spawn_local,
};
use wasm_bindgen::JsCast;

use crate::{
    app::shell,
    bar::bar,
    barfilters::Filters,
    bartop::BarTop,
    overlay::{Hold, StatusLine, over},
    rowmenu,
    widgets::{Avatar, Icon, IconButton, Shaded},
};

/// A row as it's drawn: the chat, its place in its tree, what it's under, and what greys it.
#[derive(Clone, PartialEq)]
struct Look {
    row: SidebarRow,
    tree: Geometry,
    parents: Vec<HostItem>,
    bots: bool,
    /// Its host is deactivated: greyed, with no crossed-out cloud, as it's not a lost connection.
    off: bool,
    grey: bool,
}

#[component]
pub fn Sidebar() -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let bar = bar();
    let groups = bar.groups;
    let dropping = bar.clone();
    view! {
        <nav class="session-sidebar baude-sidebar baude-frame" aria-label=say("sidebar.sessions", &[])>
            <div class="sidebar-top">
                <BarTop/>
                <InboxRow/>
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
                <Filters/>
                <HostNote/>
            </div>
            <div class="sidebar-list">
                <For
                    each=move || groups.get()
                    key=|group| (group.key.clone(), group.title.clone(), group.current)
                    children=move |group| view! { <Group group=group/> }
                />
            </div>
            // (groups to drop on, while rows are dragged: the list's headings are folders or days, not groups)
            <Show when=move || !bar.dragged.with(Vec::is_empty)>
                <ul class="group-drops" aria-label=say("sidebar.groups", &[])>
                    {
                        let bar = dropping.clone();
                        rowmenu::drop_groups(&bar).into_iter().map(move |(label, group)| {
                            let bar = bar.clone();
                            let over = RwSignal::new(false);
                            view! {
                                <li class="group-drop" class:drop-here=over
                                    on:dragover=move |e: DragEvent| { e.prevent_default(); over.set(true) }
                                    on:dragleave=move |_| over.set(false)
                                    on:drop=move |e: DragEvent| { e.prevent_default(); bar.drop_in(&group) }>
                                    <Icon name="folder-symbolic"/>
                                    <span class="row-title">{label}</span>
                                </li>
                            }
                        }).collect_view()
                    }
                </ul>
            </Show>
            <StatusLine/>
        </nav>
    }
}

/// The host picked beside New session isn't there, or is deactivated: said over the chats, quietly.
#[component]
fn HostNote() -> impl IntoView {
    let bar = bar();
    move || {
        let (key, name) = bar.new_host()?;
        let said = bar.in_the_way(&key, &name)?;
        Some(view! { <p class="host-note dim-label">{said}</p> })
    }
}

#[component]
fn Group(group: SidebarGroup) -> impl IntoView {
    let shell = shell();
    let view = shell.view;
    let bar = bar();
    let (key, bots) = (group.key.clone(), group.bots);
    // (a search looks in folded groups too; the Bots, with no heading of their own, don't fold)
    let folded = {
        let key = key.clone();
        Signal::derive(move || !bots && view.with(|v| v.sidebar_query.trim().is_empty() && v.folded_groups.contains(&key)))
    };
    let archived = key == "archived";
    let looks = {
        let (key, groups, shell) = (key.clone(), bar.groups, shell.clone());
        Memo::new(move |_| {
            let off: HashSet<String> =
                shell.read(|app| app.hosts.remotes.values().filter(|r| r.deactivated).map(|r| r.key.clone()).collect());
            groups.with(|groups| {
                let Some(group) = groups.iter().find(|group| group.key == key) else { return vec![] };
                let mut above: Vec<HostItem> = Vec::new();
                group
                    .rows
                    .iter()
                    .enumerate()
                    .map(|(at, row)| {
                        above.truncate(row.depth);
                        let parents = above.clone();
                        above.push(row.item());
                        let off = off.contains(&row.host);
                        let grey = row.dead
                            || off
                            || row.chat.bot_child_archive_at.as_ref().is_some_and(Option::is_some)
                            || (row.chat.archived == Some(true) && !archived);
                        Look { tree: Geometry::of(&group.rows, at, group.bots), row: row.clone(), parents, bots: group.bots, off, grey }
                    })
                    .collect::<Vec<_>>()
            })
        })
    };
    let by_item = Memo::new(move |_| looks.with(|l| l.iter().map(|l| (l.row.item(), l.clone())).collect::<HashMap<_, _>>()));
    let items = Memo::new(move |_| looks.with(|l| l.iter().map(|l| l.row.item()).collect::<Vec<_>>()));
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
    let heading = (!bots).then(|| {
        let tooltip = if group.tooltip.is_empty() { group.title.clone() } else { group.tooltip.clone() };
        let plus = {
            let (key, bar, tooltip) = (key.clone(), bar.clone(), tooltip.clone());
            move || {
                let start = bar.groups.with(|g| g.iter().find(|g| g.key == key).and_then(|g| g.start_in.clone()));
                start.map(|(host, folder)| {
                    let name = bar.host_name(&host);
                    let tip = say("sidebar.new_session_in_on", &[("folder", tooltip.as_str().into()), ("host", name.into())]);
                    let bar = bar.clone();
                    view! {
                        <IconButton icon="list-add-symbolic" tip=tip class="folder-plus"
                            on_click=move || bar.session_in(host.clone(), folder.clone())/>
                    }
                })
            }
        };
        view! {
            <div class="sidebar-header">
                <h2 class="sidebar-folder" class:current=group.current title=tooltip>{group.title.clone()}</h2>
                <IconButton
                    icon=Signal::derive(move || {
                        if folded.get() { "pan-end-symbolic" } else { "pan-down-symbolic" }.to_owned()
                    })
                    tip=Signal::derive(move || {
                        say(if folded.get() { "common.expand" } else { "common.collapse" }, &[])
                    })
                    class="folder-arrow"
                    on_click=toggle
                />
                <span class="sidebar-gap"></span>
                {plus}
            </div>
        }
    });
    view! {
        <section class="sidebar-group" class:bots=bots class:folded=folded>
            {heading}
            <ul class="navigation-sidebar" hidden=folded>
                <For
                    each=move || items.get()
                    key=HostItem::clone
                    children=move |item| {
                        let i = item.clone();
                        let look = Memo::new(move |_| by_item.with(|l| l.get(&i).cloned()));
                        view! { <ChatRow item=item look=look/> }
                    }
                />
            </ul>
        </section>
    }
}

/// A row's lines of its tree, its middle and its foot wherever its height puts them.
fn lines(tree: &Geometry) -> impl IntoView + use<> {
    let line = |style: String| view! { <span class="tree-line" aria-hidden="true" style=style></span> };
    // (Geometry counts from the list's edge, a row starts its margin in)
    let mut out = Vec::new();
    for (x, down) in &tree.downs {
        let x = x - MARGIN;
        match down {
            Down::Through => out.push(line(format!("left:{x}px;top:-1px;bottom:0;width:1px"))),
            Down::ToMiddle => {
                out.push(line(format!("left:{x}px;top:-1px;bottom:50%;width:1px")));
                out.push(line(format!("left:{x}px;top:50%;height:1px;width:{}px", (tree.corner_end - MARGIN - x).max(3.))));
            }
        }
    }
    if let Some((x, below)) = tree.stem {
        out.push(line(format!("left:{x}px;top:calc(50% + {below}px);bottom:0;width:1px", x = x - MARGIN)));
    }
    out.collect_view()
}

#[component]
fn ChatRow(item: HostItem, look: Memo<Option<Look>>) -> impl IntoView {
    let shell = shell();
    let (view, bar, over) = (shell.view, bar(), over());
    let selected = {
        let item = item.clone();
        Signal::derive(move || view.with(|v| !v.inbox_open && v.selected_chat.as_ref() == Some(&item)))
    };
    // (one begun and not sent yet: grey where it'll be, nothing to open or right-click)
    let pending = Signal::derive(move || look.with(|l| l.as_ref().is_some_and(|l| l.row.unsaved || l.row.chat.id.is_empty())));
    let (picked, cut) = {
        let (a, b, picks) = (item.clone(), item.clone(), bar.picks);
        (Signal::derive(move || picks.with(|p| p.picked.contains(&a))), Signal::derive(move || picks.with(|p| p.cut.contains(&b))))
    };
    let is_bot = Signal::derive(move || look.with(|l| l.as_ref().is_some_and(|l| (l.bots && l.row.depth == 0) || l.row.bot_row())));
    let depth = move || look.with_untracked(|l| l.as_ref().map_or(0, |l| l.row.depth));
    let menu = {
        let (bar, item) = (bar.clone(), item.clone());
        move || rowmenu::of(&bar, &item, depth()).filter(|_| !pending.get_untracked())
    };
    let hold = {
        let menu = menu.clone();
        Hold::new(move |x, y| if let Some((name, sections)) = menu() { over.menu_held(x, y, name, sections) })
    };
    let right = {
        let (bar, item) = (bar.clone(), item.clone());
        move |e: MouseEvent| {
            if hold.took() {
                return e.prevent_default();
            }
            // (a Mac's Ctrl-click comes as a right-click: it picks, as Ctrl does elsewhere)
            if e.ctrl_key() && e.button() == 0 {
                e.prevent_default();
                rowmenu::click(&bar, &item, true, e.shift_key());
            } else if let Some((name, sections)) = menu() {
                over.menu_at(&e, name, sections);
            }
        }
    };
    let click = {
        let (bar, item) = (bar.clone(), item.clone());
        move |e: MouseEvent| {
            if hold.took() || pending.get_untracked() {
                return;
            }
            if !rowmenu::click(&bar, &item, e.ctrl_key() || e.meta_key(), e.shift_key()) {
                view.update(|v| v.open_chat(item.clone()));
            }
        }
    };
    let key = {
        let (bar, item) = (bar.clone(), item.clone());
        move |e: KeyboardEvent| match e.key().as_str() {
            "F2" => {
                e.prevent_default();
                rowmenu::rename(&bar, &item);
            }
            "Escape" => bar.picks.update(|p| { p.clear(); }),
            _ => {}
        }
    };
    // (worked out as it's pointed at: every row's, each time anything changes, is work nobody sees)
    let tip = {
        let shell = shell.clone();
        move |e: web_sys::PointerEvent| {
            let said = look.with_untracked(|l| {
                let row = &l.as_ref()?.row;
                view.with_untracked(|v| Some(shell.network.read(|app| desktop::row_tip(app, v, row))))
            });
            if let (Some(said), Some(on)) = (said, e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok())) {
                let _ = on.set_attribute("title", &said);
            }
        }
    };
    let over_me = RwSignal::new(false);
    let (dragged, start) = (bar.dragged, {
        let (bar, item) = (bar.clone(), item.clone());
        move |e: DragEvent| {
            if pending.get_untracked() {
                return e.prevent_default();
            }
            let rows = bar.picks.with_untracked(|p| client_core::row_menu::dragged(&item, &p.picked).to_vec());
            if let Some(data) = e.data_transfer() {
                data.set_effect_allowed("move");
                let words = match rows.len() {
                    1 => look.with_untracked(|l| l.as_ref().map(|l| desktop::chat_title(&l.row.chat))).unwrap_or_default(),
                    n => say("meta_chats.chats", &[("n", (n as i64).into())]),
                };
                let _ = data.set_data("text/plain", &words);
            }
            // (the groups drawn at the foot once the drag's begun: the page changed under it as it begins ends it)
            let dragged = bar.dragged;
            request_animation_frame(move || dragged.set(rows));
        }
    });
    let takes = {
        let item = item.clone();
        move |e: &DragEvent| {
            let may = look.with_untracked(|l| {
                l.as_ref().is_some_and(|l| !l.row.dead && dragged.with_untracked(|d| !d.is_empty() && client_core::row_menu::can_nest(d, &item, &l.parents)))
            });
            if may {
                e.prevent_default();
            }
            may
        }
    };
    let drop_here = {
        let (bar, item) = (bar.clone(), item.clone());
        move |e: DragEvent| {
            e.prevent_default();
            over_me.set(false);
            let (name, parents) = look.with_untracked(|l| {
                l.as_ref().map(|l| (desktop::chat_title(&l.row.chat), l.parents.clone())).unwrap_or_default()
            });
            bar.drop_on(&item, &name, &parents);
        }
    };
    view! {
        <li class="chat-row" class:sub-row=move || look.with(|l| l.as_ref().is_some_and(|l| l.row.depth > 0))
            class:selected=selected class:bot-row=is_bot class:picked=picked class:cut=cut class:pending=pending class:drop-here=over_me>
            {move || look.with(|l| l.as_ref().map(|l| lines(&l.tree)))}
            <button
                type="button"
                class="row-button"
                draggable=if web_sys::window().and_then(|w| w.match_media("(hover: hover)").ok().flatten()).is_some_and(|m| m.matches()) { "true" } else { "false" }
                aria-current=move || selected.get().then_some("page")
                aria-disabled=move || pending.get().then_some("true")
                on:click=click
                on:contextmenu=right
                on:keydown=key
                on:pointerenter=tip
                on:pointerdown=move |e| hold.down(&e)
                on:pointermove=move |e| hold.moved(&e)
                on:pointerup=move |_| hold.up()
                on:pointercancel=move |_| hold.up()
                on:dragstart=start
                on:dragend=move |_| request_animation_frame(move || dragged.set(vec![]))
                on:dragover=move |e: DragEvent| over_me.set(takes(&e))
                on:dragleave=move |_| over_me.set(false)
                on:drop=drop_here
            >
                {move || look.get().map(|look| view! { <RowLine look=look is_bot=is_bot.get_untracked()/> })}
            </button>
        </li>
    }
}

/// What's on a row: a Bot's picture, its name, then its marks: no connection, held, asleep, its dot.
#[component]
fn RowLine(look: Look, is_bot: bool) -> impl IntoView {
    let view = shell().view;
    let row = look.row;
    let title = desktop::chat_title(&row.chat);
    let (host, id, depth, name) = (row.host.clone(), row.chat.id.clone(), row.depth, title.clone());
    let face = row.chat.bot.clone().flatten().filter(|_| is_bot || depth > 0).map(|b| {
        let size = if is_bot { 32 } else { 18 };
        match b.picture.flatten().map(|p| p.to_string()) {
            Some(stamp) => view! { <Avatar name=name size=size bot=(host, id, stamp)/> }.into_any(),
            None => view! { <Avatar name=name size=size/> }.into_any(),
        }
    });
    let mark = |icon: &'static str, tip: &str| {
        let tip = say(tip, &[]);
        view! {
            <span class="row-mark dim-label" title=tip.clone()>
                <Icon name=icon/>
                <span class="visually-hidden">{tip.clone()}</span>
            </span>
        }
    };
    let start = if is_bot { "calc(var(--rows-pad-h) + var(--rows-bot-start))".to_owned() } else {
        format!("calc(var(--rows-pad-h) + var(--rows-start) + {depth} * var(--rows-indent))")
    };
    view! {
        <span class="row-line-in" class:asleep=row.asleep style:padding-left=start>
            {face}
            <span class="row-title" class:fork-title={depth > 0} class:dim-label={look.grey}>
                <Shaded text=title query=Signal::derive(move || view.with(|v| v.sidebar_query.clone()))/>
            </span>
            {(row.dead && !look.off).then(|| mark("baude-no-connection-symbolic", "sidebar.no_connection"))}
            {client_core::held::has_held(&row.chat).then(|| view! { <span class="held-tag">{say("sidebar.held", &[])}</span> })}
            {row.asleep.then(|| mark("baude-sleeping-symbolic", "sidebar.subscription_disabled"))}
            <StatusDot dot=row.dot/>
        </span>
    }
}

/// A chat's dot: working, waiting, done; none while it's inactive.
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

/// Opens a chat in the window: the window attaches to it (attach_open).
pub fn open_chat(item: HostItem) {
    shell().view.update(|v| v.open_chat(item));
}

/// Keeps the window attached to its open chat, so its transcript comes and this window answers what it asks: as it's
/// opened, or put back by a reload, and again whenever its host is reached anew (an attach was the old connection's).
pub fn attach_open(shell: &crate::app::Shell) {
    let shell = shell.clone();
    let open = {
        let shell = shell.clone();
        Memo::new(move |_| {
            let chat = shell.view.with(|v| v.selected_chat.clone())?;
            let connection = shell.read(|app| app.hosts.remotes.get(&chat.host).filter(|r| r.client.is_some()).map(|r| r.connection))?;
            Some((chat, connection))
        })
    };
    Effect::new(move |_| {
        let Some((chat, connection)) = open.get() else { return };
        let Some(client) = shell.network.client(&chat.host) else { return };
        spawn_local(async move {
            // (not taken: tried again while it's the chat open on this connection)
            for wait in [1, 2, 5, 10] {
                if client.attach_chat(&chat.id, true).await.is_ok() { return; }
                client_core::rt::sleep(std::time::Duration::from_secs(wait)).await;
                if open.try_get_untracked().flatten().is_none_or(|now| now != (chat.clone(), connection)) { return; }
            }
        });
    });
}

/// The Inbox's row over Search sessions: its icon, its name, and how many things wait on you.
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
            on:click=move |_| view.update(|v| v.inbox_open = true)
        >
            <Icon name="mail-unread-symbolic"/>
            <span class="row-title">{say("inbox.title", &[])}</span>
            <span class="dim-label" hidden=move || count.get() == 0>{move || count.get().to_string()}</span>
            <span class="inbox-waiting" aria-hidden="true" hidden=move || count.get() == 0></span>
        </button>
    }
}
