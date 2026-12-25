//! The left bar's two quiet filters under its search: which hosts' chats are listed, and which groups'. The Groups
//! filter's list ends with how the list is grouped (Group by) and New Group…; a group right-clicked is renamed or
//! deleted.

use std::collections::BTreeSet;

use client_core::{
    copy::say,
    desktop,
    host_filter::{Listed, host_list},
    state::SidebarGrouping,
};
use leptos::prelude::*;

use crate::{
    bar::bar,
    hostfilter::{Face, HostFilter, Words},
    rowmenu,
};

#[component]
pub fn Filters() -> impl IntoView {
    let bar = bar();
    let (shell, saved, view) = (bar.shell.clone(), bar.saved, bar.shell.view);
    let hosts = {
        let shell = shell.clone();
        Memo::new(move |_| {
            shell.read(|app| {
                host_list(app, Listed::WithChats)
                    .into_iter()
                    .map(|h| {
                        let icon = h.icon();
                        (h.remote, h.name, Face::Icon(icon))
                    })
                    .collect::<Vec<_>>()
            })
        })
    };
    let groups = Memo::new(move |_| {
        saved.with(|s| shell.read(|app| desktop::filter_groups(app, s)))
            .into_iter()
            .map(|g| (g.clone(), desktop::group_label(&g), Face::Icon("folder-symbolic")))
            .collect::<Vec<_>>()
    });
    let foot = {
        let bar = bar.clone();
        Callback::new(move |open: RwSignal<bool>| {
            let bar = bar.clone();
            let modes = [
                (SidebarGrouping::Folder, "common.folder"),
                (SidebarGrouping::Created, "sidebar.created"),
                (SidebarGrouping::Updated, "sidebar.updated"),
            ]
            .map(|(mode, label)| {
                let picked = move || view.with(|v| v.sidebar_grouping == mode);
                view! {
                    <button type="button" role="radio" class="flat menu-item" aria-checked=move || picked().to_string()
                        on:click=move |_| { saved.change(|s| s.sidebar_group = Some(mode)); open.set(false) }>
                        <span class="row-title">{say(label, &[])}</span>
                    </button>
                }
            });
            view! {
                <div class="menu-rule"></div>
                <div role="radiogroup" aria-label=say("sidebar.group_by", &[]) class="group-by">
                    <span class="menu-heading">{say("sidebar.group_by", &[])}</span>
                    {modes}
                </div>
                <div class="menu-rule"></div>
                <button type="button" class="flat menu-item" on:click=move |_| { open.set(false); bar.new_group(None) }>
                    <span class="row-title">{format!("{}…", say("sidebar.new_group_ellipsis", &[]))}</span>
                </button>
            }
            .into_any()
        })
    };
    let menu = Callback::new(move |group: String| rowmenu::of_group(&bar, &group));
    let pick_groups = move |picked: BTreeSet<String>| {
        saved.change(|s| s.sidebar_groups = (!picked.is_empty()).then_some(picked));
    };
    view! {
        <div class="bar-filters">
            <HostFilter
                items=hosts
                picked=Signal::derive(move || view.with(|v| v.sidebar_hosts.clone()))
                on_pick=move |picked| view.update(|v| v.sidebar_hosts = picked)
                words=Words {
                    tip: say("subscriptions.hosts_tip", &[]),
                    all: say("subscriptions.all_hosts", &[]),
                    none: say("server.no_host", &[]),
                    search: say("subscriptions.search_hosts", &[]),
                }
            />
            <HostFilter
                items=groups
                picked=Signal::derive(move || view.with(|v| v.sidebar_groups.clone()))
                on_pick=pick_groups
                words=Words {
                    tip: say("sidebar.groups_tip", &[]),
                    all: say("sidebar.all_groups", &[]),
                    none: say("sidebar.no_groups", &[]),
                    search: say("sidebar.search_groups", &[]),
                }
                menu=menu
                foot=foot
            />
        </div>
    }
}
