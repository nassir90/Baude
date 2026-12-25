//! Settings → Access: who in the mesh may use each of a host's capabilities, a section for each host picked, and its
//! Host Groups. The rules, their fields' pills and what's sent are client-core's access_rules; a field is the one a
//! chat's own Access has (bardialogs).

use std::collections::BTreeMap;

use client_core::{
    access_rules as ar,
    copy::say,
    host_ask,
    host_filter::{HostChoice, HostsKey},
    wire::types::{AccessReply, AccessSet, AccessSetReply},
};
use leptos::{html, prelude::*, task::spawn_local};

use super::rows::{AddRow, Group, Hosts, HostsFilter, Trouble};
use crate::{app::shell, bardialogs::AccessField, overlay::{Dialog, over}, widgets::Icon};

#[component]
pub fn Access() -> impl IntoView {
    let hosts = Hosts::of(HostsKey::Access);
    view! {
        <HostsFilter hosts=hosts/>
        <For each=move || hosts.shown.get() key=|h| h.clone() children=move |host| view! { <HostAccess host=host hosts=hosts/> }/>
    }
}

#[component]
fn HostAccess(host: HostChoice, hosts: Hosts) -> impl IntoView {
    let over = over();
    let client = shell().network.client(&host.remote);
    let state = RwSignal::new(None::<ar::State>);
    let error = RwSignal::new(None::<String>);
    // (each rule's pills as they were changed here, till the last change is answered)
    let drawn = RwSignal::new(BTreeMap::<String, Vec<String>>::new());
    let waiting = StoredValue::new(0u32);
    {
        let client = client.clone();
        spawn_local(async move {
            let answer: Result<AccessReply, String> = host_ask::call(client, &ar::access_msg()).await;
            // (a change answered first is newer than this)
            if state.try_with_untracked(Option::is_some) != Some(false) {
                return;
            }
            match answer {
                Ok(reply) => state.set(Some(ar::state_from_access(&reply))),
                Err(why) => error.set(Some(why)),
            }
        });
    }
    let send = Callback::new(move |msg: AccessSet| {
        let client = client.clone();
        waiting.update_value(|w| *w += 1);
        spawn_local(async move {
            let answer: Result<AccessSetReply, String> = host_ask::call(client, &msg).await;
            let Some(left) = waiting.try_update_value(|w| { *w -= 1; *w }) else {
                return;
            };
            match answer {
                Ok(reply) => state.set(Some(ar::state_from_set(&reply))),
                Err(why) => over.say(ar::failed(&why)),
            }
            if left == 0 {
                drawn.update(BTreeMap::clear);
            }
        });
    });
    let change = Callback::new(move |(rule, keys): (String, Vec<String>)| {
        let msg = ar::set_msg(&rule, ar::rule_of(&keys));
        drawn.update(|d| { d.insert(rule, keys); });
        send.run(msg);
    });
    let caps = Memo::new(move |_| state.with(|s| s.iter().flat_map(|s| ar::capabilities().into_iter().filter(|c| s.has(c))).collect::<Vec<_>>()));
    let editable = Memo::new(move |_| state.with(|s| s.as_ref().is_some_and(|s| s.editable)));
    let groups = Memo::new(move |_| {
        state.with(|s| s.as_ref().map(|s| s.groups.keys().map(|n| (n.clone(), s.group_line(n))).collect::<Vec<_>>()))
    });
    // (the group being edited: None a new one)
    let editing = RwSignal::new(None::<Option<String>>);
    let (name, place) = (host.name, StoredValue::new(host.key));
    view! {
        <Show when=move || hosts.many()><h3 class="host-heading">{name.clone()}</h3></Show>
        {move || error.get().map(|why| view! { <Group><Trouble why=why/></Group> })}
        <Show when=move || caps.with(|c| !c.is_empty())>
            <Group>
                <For each=move || caps.get() key=|c| *c children=move |cap| view! {
                    <div class="setting-row access-row">
                        <span class="access-name">{ar::named(cap)}</span>
                        <div class="access-rules">
                            {ar::rules_of(cap).into_iter().map(|rule| {
                                let of = rule.clone();
                                let keys = Signal::derive(move || drawn.with(|d| d.get(&of).cloned())
                                    .unwrap_or_else(|| state.with(|s| s.as_ref().map(|s| s.keys(&of, false)).unwrap_or_default())));
                                let side = ar::side(&rule);
                                let called = match side.as_str() {
                                    "" => ar::named(cap),
                                    side => say("access.side", &[("capability", ar::named(cap).into()), ("side", side.into())]),
                                };
                                view! { <AccessField rule=rule called=called place=place.get_value() keys=keys chat=false state=state change=change/> }
                            }).collect_view()}
                        </div>
                    </div>
                }/>
            </Group>
        </Show>
        {move || groups.get().map(|groups| view! {
            <Group heading=Some(say("access.groups", &[]))>
                {groups.into_iter().map(|(name, line)| {
                    let edit = name.clone();
                    view! {
                        <button type="button" class="flat setting-row group-row" disabled=move || !editable.get() on:click=move |_| editing.set(Some(Some(edit.clone())))>
                            <span class="setting-title"><span>{name}</span><span class="setting-under">{line}</span></span>
                            <Icon name="go-next-symbolic"/>
                        </button>
                    }
                }).collect_view()}
                {move || editable.get().then(|| view! { <AddRow label=say("access.new_group", &[]) on_click=move || editing.set(Some(None))/> })}
            </Group>
        })}
        {move || editing.get().map(|old| view! { <GroupEditor old=old state=state send=send editing=editing/> })}
    }
}

/// A host group's name and which of the hosts are in it. Cancel, Remove (one there was), Save.
#[component]
fn GroupEditor(old: Option<String>, state: RwSignal<Option<ar::State>>, send: Callback<AccessSet>, editing: RwSignal<Option<Option<String>>>) -> impl IntoView {
    let close = move || editing.set(None);
    let (all, hosts) = state.with_untracked(|s| s.as_ref().map(|s| (s.groups.clone(), s.hosts.clone())).unwrap_or_default());
    let inside = RwSignal::new(old.as_ref().and_then(|n| all.get(n)).cloned().unwrap_or_default());
    let name = RwSignal::new(old.clone().unwrap_or_default());
    let field = NodeRef::<html::Input>::new();
    let was = StoredValue::new(old.clone());
    // (as the groups are now: another page may have changed them)
    let save = move |keep: Option<(String, Vec<String>)>| {
        let groups = state.with_untracked(|s| s.as_ref().map(|s| s.groups.clone()).unwrap_or_default());
        let kept = keep.as_ref().map(|(n, h)| (n.as_str(), h.clone()));
        let msg = was.with_value(|old| ar::groups_msg(ar::edited_groups(&groups, old.as_deref(), kept)));
        close();
        send.run(msg);
    };
    let named = move || name.with(|n| !n.trim().is_empty());
    view! {
        <Dialog heading=say(if old.is_some() { "access.groups" } else { "access.new_group" }, &[]) on_close=close class="group-editor">
            <form on:submit=move |e| { e.prevent_default(); if untrack(named) { save(Some((name.get_untracked().trim().to_owned(), inside.get_untracked()))) } }>
                <input type="text" class="dialog-field" autofocus node_ref=field aria-label=say("access.group_name", &[]) placeholder=say("access.group_name", &[])
                    prop:value=name on:input=move |e| name.set(event_target_value(&e))/>
                <div class="group-hosts">
                    {hosts.is_empty().then(|| view! { <p class="dim-label">{say("access.no_members", &[])}</p> })}
                    {hosts.into_iter().map(|(id, host)| {
                        let of = id.clone();
                        view! {
                            <label class="choice">
                                <input type="checkbox" prop:checked=move || inside.with(|i| i.contains(&of))
                                    on:change=move |_| inside.update(|i| match i.iter().position(|h| *h == id) {
                                        Some(at) => drop(i.remove(at)),
                                        None => i.push(id.clone()),
                                    })/>
                                <span class="choice-words">{host}</span>
                            </label>
                        }
                    }).collect_view()}
                </div>
                <div class="dialog-actions">
                    <button type="button" class="pill" on:click=move |_| close()>{say("common.cancel", &[])}</button>
                    {old.is_some().then(|| view! { <button type="button" class="pill destructive-action" on:click=move |_| save(None)>{say("common.remove", &[])}</button> })}
                    <button type="submit" class="pill suggested-action" disabled=move || !named()>{say("common.save", &[])}</button>
                </div>
            </form>
        </Dialog>
    }
}
