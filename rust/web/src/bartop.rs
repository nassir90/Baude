//! The left bar's first rows: New session, with the host it starts on beside it (its list on a click, its own menu on
//! a right-click or a finger held), and Open folder.

use client_core::{
    copy::say,
    host_filter::{Listed, host_list},
};
use leptos::{ev::MouseEvent, html, prelude::*};

use crate::{
    bar::{Opened, bar},
    mainmenu::AddHost,
    overlay::{Hold, Item, Popover, Section, over},
    widgets::Icon,
};

#[component]
pub fn BarTop() -> impl IntoView {
    let bar = bar();
    let (start, folder) = (bar.clone(), bar.clone());
    let open_folder = move |_| {
        let Some((host, name)) = untrack(|| folder.new_host()) else {
            return folder.over.say(say("server.no_host", &[]));
        };
        match untrack(|| folder.in_the_way(&host, &name)) {
            Some(why) => folder.over.say(why),
            None => folder.opened.set(Some(Opened::Folder(host, name))),
        }
    };
    view! {
        <div class="new-session">
            <button type="button" class="flat sidebar-action" on:click=move |_| start.new_session()>
                <Icon name="document-new-symbolic"/>
                <span class="row-title">{say("sidebar.new_session", &[])}</span>
            </button>
            <NewHost/>
        </div>
        <button type="button" class="flat sidebar-action" title=say("sidebar.open_folder_tip", &[]) on:click=open_folder>
            <Icon name="folder-open-symbolic"/>
            <span class="row-title">{say("feedback.open_folder", &[])}</span>
        </button>
    }
}

/// The host new sessions start on: those there are to pick on a click, the picked one's own actions on a right-click.
#[component]
fn NewHost() -> impl IntoView {
    let (bar, over) = (bar(), over());
    let adding = expect_context::<AddHost>();
    let open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let button = NodeRef::<html::Button>::new();
    let shell = bar.shell.clone();
    let hosts = Memo::new(move |_| shell.read(|app| host_list(app, Listed::Reached)));
    let now = {
        let bar = bar.clone();
        Memo::new(move |_| bar.new_host())
    };
    let name = move || now.get().map(|(_, name)| name).unwrap_or_else(|| say("server.no_host", &[]));
    let actions = {
        let bar = bar.clone();
        move || {
            let mut sections = vec![];
            if let Some((key, name)) = now.get_untracked() {
                let off = bar.shell.network.read(|app| app.hosts.known(&key).map(|r| r.deactivated));
                if let Some(off) = off {
                    let bar = bar.clone();
                    let label = say(if off { "hosts.activate" } else { "hosts.deactivate" }, &[]);
                    sections.push(Section::of([Item::new(label, move || bar.deactivate(&key, &name, !off))]));
                }
            }
            sections.push(Section::of([Item::new(format!("{}…", say("sidebar.add_host", &[])), move || adding.ask())]));
            sections
        }
    };
    let hold = {
        let actions = actions.clone();
        Hold::new(move |x, y| {
            open.set(false);
            over.menu_held(x, y, untrack(name), actions())
        })
    };
    let right = move |e: MouseEvent| {
        e.prevent_default();
        if !hold.took() && !open.get_untracked() {
            over.menu_at(&e, untrack(name), actions());
        }
    };
    let shown = move || {
        let words: Vec<String> = query.get().to_lowercase().split_whitespace().map(str::to_owned).collect();
        hosts.get().into_iter().filter(|h| words.iter().all(|w| h.name.to_lowercase().contains(w))).collect::<Vec<_>>()
    };
    view! {
        <div class="menu-anchor new-host">
            <button type="button" class="flat" node_ref=button title=say("sidebar.new_session_host_tip", &[]) aria-haspopup="true"
                aria-expanded=move || open.get().to_string()
                on:pointerdown=move |e| hold.down(&e)
                on:pointermove=move |e| hold.moved(&e)
                on:pointerup=move |_| hold.up()
                on:pointercancel=move |_| hold.up()
                on:contextmenu=right
                on:click=move |_| if !hold.took() { query.set(String::new()); open.update(|o| *o = !*o) }>
                <span class="new-host-name">{name}</span>
                <Icon name="pan-down-symbolic"/>
            </button>
            <Popover open=open class="filter-menu" end=true>
                // (a search once there are more than fit at a glance)
                <label class="search-entry" hidden=move || hosts.with(|h| h.len() < 8)>
                    <Icon name="system-search-symbolic"/>
                    <input type="search" placeholder=say("subscriptions.search_hosts", &[]) aria-label=say("subscriptions.search_hosts", &[])
                        prop:value=query on:input=move |e| query.set(event_target_value(&e))/>
                </label>
                <ul aria-label=say("sidebar.new_session_host_tip", &[])>
                    <For each=shown key=|h| (h.remote.clone(), h.name.clone()) children={
                        let bar = bar.clone();
                        move |host| {
                            let (bar, key, icon, label) = (bar.clone(), host.remote.clone(), host.icon(), host.name.clone());
                            let lit = Signal::derive(move || now.with(|n| n.as_ref().is_some_and(|(k, _)| *k == key)));
                            view! {
                                <li>
                                    <button type="button" class="flat row-button" class:picked=lit aria-pressed=move || lit.get().to_string()
                                        on:click=move |_| {
                                            open.set(false);
                                            bar.pick_host(host.remote.clone(), host.name.clone());
                                            if let Some(b) = button.get_untracked() { let _ = b.focus(); }
                                        }>
                                        <Icon name=icon/>
                                        <span class="row-title">{label}</span>
                                    </button>
                                </li>
                            }
                        }
                    }/>
                </ul>
                <p class="dim-label filter-none" hidden=move || hosts.with(|h| !h.is_empty())>{say("server.no_host", &[])}</p>
            </Popover>
        </div>
    }
}
