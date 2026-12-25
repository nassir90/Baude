//! Settings → Dependencies: what each host picked has and needs, by what needs it, then the first one's Deciders, asked
//! again each time the page is shown. What a row says is client-core's deps_page.

use client_core::{
    copy::say,
    deps_page::{self, DepEnd},
    host_ask,
    host_filter::{HostChoice, HostsKey},
    wire::types::{Deciders, DecidersReply, DecidersReplyWhat, Dep, DepsReply},
};
use leptos::{prelude::*, task::spawn_local};

use super::rows::{AddRow, EntryRow, Group, Hosts, HostsFilter, Row, RowButton, Trouble};
use crate::{app::shell, overlay::over};

#[component]
pub fn Dependencies() -> impl IntoView {
    let hosts = Hosts::of(HostsKey::Deps);
    let first = Memo::new(move |_| hosts.shown.with(|h| h.first().cloned()));
    view! {
        <HostsFilter hosts=hosts/>
        <For each=move || hosts.shown.get() key=|h| h.clone() children=move |host| view! { <HostDeps host=host hosts=hosts/> }/>
        {move || first.get().map(|host| view! { <DecidersGroup host=host/> })}
    }
}

#[component]
fn HostDeps(host: HostChoice, hosts: Hosts) -> impl IntoView {
    let reply = RwSignal::new(None::<Result<DepsReply, String>>);
    let client = shell().network.client(&host.remote);
    spawn_local(async move {
        let answer = host_ask::call(client, &deps_page::deps_msg()).await;
        reply.try_set(Some(answer));
    });
    let local = host.local();
    let name = host.name;
    view! {
        <Show when=move || hosts.many()><h3 class="host-heading">{name.clone()}</h3></Show>
        {move || reply.get().map(|reply| match reply {
            Err(why) => view! { <Group><Trouble why=why/></Group> }.into_any(),
            Ok(reply) => deps_page::grouped(&reply, local).into_iter().map(|(title, deps)| view! {
                <Group heading=Some(title)>{deps.into_iter().map(|dep| view! { <DepRow dep=dep/> }).collect_view()}</Group>
            }).collect_view().into_any(),
        })}
    }
}

#[component]
fn DepRow(dep: Dep) -> impl IntoView {
    let over = over();
    let end = match deps_page::dep_end(&dep) {
        DepEnd::Said(said) => view! { <span class="dim-label setting-said">{said}</span> }.into_any(),
        DepEnd::Fix(fix) => {
            let (copied, text) = (deps_page::copied(&dep), fix.clone());
            let copy = move || {
                let Some(window) = web_sys::window() else { return };
                let (written, copied) = (window.navigator().clipboard().write_text(&text), copied.clone());
                spawn_local(async move {
                    if wasm_bindgen_futures::JsFuture::from(written).await.is_ok() {
                        over.say(copied);
                    }
                });
            };
            view! {
                <code class="setting-fix">{fix}</code>
                <RowButton icon="edit-copy-symbolic" tip=format!("{} {}", say("common.copy", &[]), dep.name) on_click=copy/>
            }.into_any()
        }
        DepEnd::Link(link) => view! { <a class="setting-link" href=link target="_blank" rel="noopener noreferrer">{say("deps.install_page", &[])}</a> }.into_any(),
        DepEnd::Nothing => ().into_any(),
    };
    view! { <Row title=dep.name.clone() under=deps_page::dep_path(&dep)>{end}</Row> }
}

#[component]
fn DecidersGroup(host: HostChoice) -> impl IntoView {
    let over = over();
    let client = shell().network.client(&host.remote);
    let list = RwSignal::new(None::<Result<DecidersReply, String>>);
    let (name, url) = (RwSignal::new(String::new()), RwSignal::new(deps_page::DECIDER_URL.to_owned()));
    let ask = move |msg: Deciders| {
        let (client, listing) = (client.clone(), msg.what.is_none());
        spawn_local(async move {
            let answer: Result<DecidersReply, String> = host_ask::call(client, &msg).await;
            let Some(loaded) = list.try_with_untracked(|l| matches!(l, Some(Ok(_)))) else { return };
            if !listing {
                match &answer {
                    // (the list there is stays)
                    Err(why) if loaded => return over.say(why.clone()),
                    Ok(DecidersReply { error: Some(why), .. }) => over.say(why.clone()),
                    Ok(reply) if reply.what == Some(DecidersReplyWhat::Add) => name.set(String::new()),
                    _ => {}
                }
            }
            list.set(Some(answer));
        });
    };
    ask(deps_page::deciders_msg());
    let asking = ask.clone();
    let rows = move || list.get().map(|reply| match reply {
        Err(why) => view! { <Trouble why=why/> }.into_any(),
        Ok(reply) => deps_page::deciders(&reply).into_iter().map(|d| {
            let (test, remove, tested, removed) = (asking.clone(), asking.clone(), d.id.clone(), d.id.clone());
            let called = d.name.clone().unwrap_or_else(|| d.id.clone());
            view! {
                <Row title=called.clone()>
                    <span class="dim-label setting-said">{deps_page::decider_status(&d)}</span>
                    <RowButton icon="view-refresh-symbolic" tip=format!("{} {called}", say("deciders.test", &[])) on_click=move || test(deps_page::decider_test(&tested))/>
                    <RowButton icon="user-trash-symbolic" tip=format!("{} {called}", say("common.remove", &[])) on_click=move || remove(deps_page::decider_remove(&removed))/>
                </Row>
            }
        }).collect_view().into_any(),
    });
    let add = move || ask(deps_page::decider_add(name.get_untracked().trim(), url.get_untracked().trim()));
    let entered = add.clone();
    view! {
        <Group heading=Some(say("deciders.title", &[]))>
            {rows}
            <form on:submit=move |e| { e.prevent_default(); entered() }>
                <EntryRow title=say("common.name", &[]) value=name/>
                <EntryRow title=say("deciders.url", &[]) value=url url=true/>
                // (Enter in either box adds it)
                <button type="submit" hidden></button>
            </form>
            <AddRow label=say("deciders.add", &[]) on_click=add/>
        </Group>
    }
}
