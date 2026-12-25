//! The rows Settings' pages are made of: a boxed group under its heading, a row's title with what it holds at its end,
//! a switch, a pick from a list, a size with − and +, a greyed line that says what's wrong, and the pages' Hosts filter.

use std::collections::BTreeSet;

use client_core::{
    copy::say,
    host_filter::{self, HostChoice, HostsKey, Picked},
};
use leptos::{ev::KeyboardEvent, html, prelude::*};
use wasm_bindgen::JsCast;

use crate::{
    app::shell,
    bar::bar,
    hostfilter::{Face, HostFilter, Words},
    overlay::Popover,
    settings::Saved,
    widgets::{Icon, IconButton},
};

/// A boxed group of rows, its heading over it if it has one.
#[component]
pub fn Group(#[prop(optional_no_strip)] heading: Option<String>, children: Children) -> impl IntoView {
    view! {
        <section class="setting-group">
            {heading.map(|h| view! { <h4>{h}</h4> })}
            <div class="boxed-list">{children()}</div>
        </section>
    }
}

/// A row: its title, a dim line under it if there's something to say, what it holds at its end.
#[component]
pub fn Row(title: String, #[prop(optional_no_strip)] under: Option<String>, children: Children) -> impl IntoView {
    view! {
        <div class="setting-row">
            <div class="setting-title">
                <span>{title}</span>
                {under.map(|u| view! { <span class="setting-under">{u}</span> })}
            </div>
            {children()}
        </div>
    }
}

/// What's wrong, in a row's place.
#[component]
pub fn Trouble(why: String) -> impl IntoView {
    view! { <div class="setting-row"><span class="setting-title dim-label">{why}</span></div> }
}

/// On or off, a click anywhere on the row.
#[component]
pub fn SwitchRow(title: String, #[prop(into)] on: Signal<bool>, set: impl Fn(bool) + Send + Sync + 'static) -> impl IntoView {
    view! {
        <label class="setting-row pressed">
            <span class="setting-title">{title}</span>
            <input type="checkbox" role="switch" class="switch" prop:checked=on
                on:change=move |e| {
                    set(event_target_checked(&e));
                    // (one that isn't taken stays as it was)
                    if let Some(input) = e.target().and_then(|t| t.dyn_into::<web_sys::HtmlInputElement>().ok()) {
                        input.set_checked(on.get_untracked());
                    }
                }/>
        </label>
    }
}

/// One of a pick's: what's kept for it, its name, its colour's dot.
#[derive(Clone, PartialEq)]
pub struct Choice {
    pub value: Option<String>,
    pub label: String,
    pub dot: Option<String>,
}

fn dot(colour: Option<String>) -> impl IntoView {
    colour.map(|c| view! { <span class="colour-dot" aria-hidden="true" style:background=c></span> })
}

/// One of a list picked: its button says which, its list opens under it.
#[component]
pub fn PickRow(
    title: String,
    #[prop(into)] choices: Signal<Vec<Choice>>,
    #[prop(into)] picked: Signal<Option<String>>,
    set: impl Fn(Option<String>) + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let button = NodeRef::<html::Button>::new();
    let list = NodeRef::<html::Ul>::new();
    let now = Memo::new(move |_| choices.with(|c| c.iter().find(|c| picked.with(|p| c.value == *p)).cloned()));
    let name = move || now.get().map(|c| c.label).unwrap_or_default();
    let options = move || -> Vec<web_sys::HtmlElement> {
        let Some(list) = list.get_untracked() else { return vec![] };
        let Ok(found) = list.query_selector_all("[role=option]") else { return vec![] };
        (0..found.length()).filter_map(|i| found.item(i)?.dyn_into().ok()).collect()
    };
    let close = move || {
        open.set(false);
        if let Some(b) = button.get_untracked() {
            let _ = b.focus();
        }
    };
    // (the one picked has the keys as it opens)
    Effect::new(move |_| {
        if open.get() {
            request_animation_frame(move || {
                let all = options();
                let on = all.iter().position(|o| o.get_attribute("aria-selected").as_deref() == Some("true"));
                if let Some(o) = all.get(on.unwrap_or(0)) {
                    let _ = o.focus();
                }
            });
        }
    });
    let on_key = move |e: KeyboardEvent| {
        let all = options();
        let on = web_sys::window()
            .and_then(|w| w.document()?.active_element())
            .and_then(|f| all.iter().position(|o| o.is_same_node(Some(&f))));
        let last = all.len().saturating_sub(1);
        let to = match e.key().as_str() {
            "ArrowDown" => on.map_or(0, |i| (i + 1).min(last)),
            "ArrowUp" => on.map_or(last, |i| i.saturating_sub(1)),
            "Home" => 0,
            "End" => last,
            "Enter" | " " => {
                if let Some(o) = on.and_then(|i| all.get(i)) {
                    e.prevent_default();
                    o.click();
                }
                return;
            }
            "Tab" => return close(),
            _ => return,
        };
        e.prevent_default();
        if let Some(o) = all.get(to) {
            let _ = o.focus();
        }
    };
    let called = title.clone();
    let listed = title.clone();
    view! {
        <Row title=title>
            <div class="menu-anchor">
                <button type="button" class="flat pick-button" node_ref=button aria-haspopup="listbox"
                    aria-label=move || format!("{called}: {}", name())
                    aria-expanded=move || open.get().to_string()
                    on:click=move |_| open.update(|o| *o = !*o)>
                    {move || dot(now.get().and_then(|c| c.dot))}
                    <span class="row-title">{name}</span>
                    <Icon name="pan-down-symbolic"/>
                </button>
                <Popover open=open class="pick-list" end=true>
                    <ul role="listbox" aria-label=listed node_ref=list on:keydown=on_key>
                        {move || choices.get().into_iter().map(|c| {
                            let (value, set) = (c.value.clone(), set.clone());
                            let on = move || picked.with(|p| *p == value);
                            let (lit, keep) = (on.clone(), c.value);
                            view! {
                                <li role="option" tabindex="-1" class:picked=on aria-selected=move || lit().to_string()
                                    on:click=move |_| { close(); set(keep.clone()) }>
                                    {dot(c.dot)}
                                    <span class="row-title">{c.label}</span>
                                </li>
                            }
                        }).collect_view()}
                    </ul>
                </Popover>
            </div>
        </Row>
    }
}

/// A size, a step smaller or larger at a press; none past its range.
#[component]
pub fn SizeRow(title: String, #[prop(into)] value: Signal<f64>, range: (f64, f64), step: impl Fn(bool) + Clone + Send + Sync + 'static) -> impl IntoView {
    let (smaller, larger) = (say("phone_settings.smaller", &[]), say("phone_settings.larger", &[]));
    let (down, up) = (format!("{title}: {smaller}"), format!("{title}: {larger}"));
    let more = step.clone();
    view! {
        <Row title=title>
            <span class="size-value" aria-live="polite">{move || format!("{:.2}", value.get())}</span>
            <button type="button" class="flat image-button" title=smaller aria-label=down disabled={move || value.get() <= range.0}
                on:click=move |_| step(false)><Icon name="list-remove-symbolic"/></button>
            <button type="button" class="flat image-button" title=larger aria-label=up disabled={move || value.get() >= range.1}
                on:click=move |_| more(true)><Icon name="list-add-symbolic"/></button>
        </Row>
    }
}

/// A button the width of its group, as a row.
#[component]
pub fn AddRow(label: String, on_click: impl Fn() + 'static) -> impl IntoView {
    view! {
        <button type="button" class="flat setting-row add-row" on:click=move |_| on_click()>
            <Icon name="list-add-symbolic"/>
            <span>{label}</span>
        </button>
    }
}

/// The hosts a page is shown for, as its Hosts filter has them picked.
#[derive(Clone, Copy)]
pub struct Hosts {
    key: HostsKey,
    saved: Saved,
    all: Memo<Vec<HostChoice>>,
    picked: Memo<Picked>,
    pub shown: Memo<Vec<HostChoice>>,
}

impl Hosts {
    pub fn of(key: HostsKey) -> Self {
        let (shell, bar, saved) = (shell(), bar(), expect_context::<Saved>());
        let all = Memo::new(move |_| shell.read(host_filter::hosts_here));
        let picked = Memo::new(move |_| {
            // (none kept yet: the host picked beside New session)
            let first = bar.new_host().map(|(key, _)| key).unwrap_or_default();
            saved.with(|s| host_filter::picked(s, key, &first, false))
        });
        Self { key, saved, all, picked, shown: Memo::new(move |_| all.with(|all| picked.with(|p| host_filter::shown(all, p)))) }
    }

    pub fn many(&self) -> bool {
        self.shown.with(|s| s.len() > 1)
    }
}

/// The Hosts filter at the page's top: a click picks one and closes it, Shift, Ctrl or ⌘ adds or takes out, none is all.
#[component]
pub fn HostsFilter(hosts: Hosts) -> impl IntoView {
    let items = Signal::derive(move || {
        hosts.all.get().into_iter().map(|h| { let icon = h.icon(); (h.key, h.name, Face::Icon(icon)) }).collect::<Vec<_>>()
    });
    let picked = Signal::derive(move || match hosts.picked.get() {
        Picked::All => BTreeSet::new(),
        Picked::Keys(keys) => keys.into_iter().collect(),
    });
    let click = Callback::new(move |(key, additive): (String, bool)| {
        let pick = hosts.all.with_untracked(|all| hosts.picked.with_untracked(|p| host_filter::click(all, p, &key, additive)));
        hosts.saved.change(|s| hosts.key.set(s, pick));
    });
    view! {
        <div class="settings-filter">
            <HostFilter items=items picked=picked on_pick=|_| {} click=click end=true words=Words {
                tip: say("subscriptions.hosts", &[]),
                all: say("subscriptions.all_hosts", &[]),
                none: say("server.no_host", &[]),
                search: say("subscriptions.search_hosts", &[]),
            }/>
        </div>
    }
}

/// An entry's row: what's typed in it under its name.
#[component]
pub fn EntryRow(title: String, value: RwSignal<String>, #[prop(optional)] url: bool) -> impl IntoView {
    view! {
        <label class="entry-row">
            <span>{title}</span>
            <input type="text" autocomplete="off" autocapitalize="off" spellcheck="false" inputmode=url.then_some("url")
                prop:value=value on:input=move |e| value.set(event_target_value(&e))/>
        </label>
    }
}

/// A row's own small button.
#[component]
pub fn RowButton(icon: &'static str, tip: String, on_click: impl Fn() + 'static) -> impl IntoView {
    view! { <IconButton icon=icon tip=tip on_click=on_click/> }
}
