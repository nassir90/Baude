//! A quiet filter menu (hostfilter.HostsFilter): its button says what's picked ("All hosts" till one is), its
//! list has a search over it, and works as the Git branch list does: a click picks one, Shift, Ctrl or ⌘ adds,
//! none picked means all, with no "All" row and no check boxes.

use std::collections::BTreeSet;

use client_core::desktop::pick_filter;
use leptos::{ev::MouseEvent, prelude::*};

use crate::widgets::{Avatar, Icon};

/// What's drawn at an item's left: a host's icon, or a Bot's picture ((host, session, stamp) once it has one).
#[derive(Clone, PartialEq)]
pub enum Face {
    Icon(&'static str),
    Bot(Option<(String, String, String)>),
}

/// What a filter says of its things: its button's tooltip, "All …", "No …" (none to pick), its search's hint.
#[derive(Clone)]
pub struct Words {
    pub tip: String,
    pub all: String,
    pub none: String,
    pub search: String,
}

#[component]
pub fn HostFilter(
    /// The things to pick: (key, name, face).
    #[prop(into)]
    items: Signal<Vec<(String, String, Face)>>,
    picked: Signal<BTreeSet<String>>,
    on_pick: impl Fn(BTreeSet<String>) + Clone + Send + Sync + 'static,
    words: Words,
) -> impl IntoView {
    let open = RwSignal::new(false);
    let query = RwSignal::new(String::new());
    let label = {
        let all = words.all.clone();
        move || {
            let picked = picked.get();
            if picked.is_empty() {
                return all.clone();
            }
            let names: Vec<String> = items
                .get()
                .into_iter()
                .filter(|(key, _, _)| picked.contains(key))
                .map(|(_, name, _)| name)
                .collect();
            if names.is_empty() {
                all.clone()
            } else {
                names.join(", ")
            }
        }
    };
    // (as the model picker lists them: those picked first, a rule, then the rest; each word searched for matched)
    let shown = move || {
        let words: Vec<String> = query
            .get()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let picks = picked.get();
        let (mut first, rest): (Vec<_>, Vec<_>) = items
            .get()
            .into_iter()
            .filter(|(_, name, _)| {
                words
                    .iter()
                    .all(|w| name.to_lowercase().contains(w.as_str()))
            })
            .partition(|(key, _, _)| picks.contains(key));
        let ruled = !first.is_empty() && !rest.is_empty();
        let count = first.len();
        first.extend(rest);
        first
            .into_iter()
            .enumerate()
            .map(move |(i, item)| (item, ruled && i == count))
            .collect::<Vec<_>>()
    };
    let none = words.none.clone();
    view! {
        <div class="menu-anchor filter" on:keydown=move |e| if e.key() == "Escape" { open.set(false) }>
            <button
                type="button"
                class="flat filter-button"
                title=words.tip.clone()
                aria-haspopup="true"
                aria-expanded=move || open.get().to_string()
                on:click=move |_| open.update(|o| *o = !*o)
            >
                <span class="filter-label">{label}</span>
                <Icon name="pan-down-symbolic"/>
            </button>
            <div class="popover filter-menu" hidden=move || !open.get()>
                <label class="search-entry">
                    <Icon name="system-search-symbolic"/>
                    <input
                        type="search"
                        placeholder=words.search.clone()
                        aria-label=words.search.clone()
                        prop:value=query
                        on:input=move |e| query.set(event_target_value(&e))
                    />
                </label>
                <ul aria-label=words.tip.clone()>
                    <For
                        each=shown
                        key=|((key, name, _), rule)| (key.clone(), name.clone(), *rule)
                        children={
                            let on_pick = on_pick.clone();
                            move |((key, name, face), rule)| {
                                let on_pick = on_pick.clone();
                                let k = key.clone();
                                let lit = Signal::derive(move || picked.with(|p| p.contains(&k)));
                                let pick = move |e: MouseEvent| {
                                    let mut picks = picked.get_untracked();
                                    pick_filter(&mut picks, &key, e.shift_key() || e.ctrl_key() || e.meta_key());
                                    on_pick(picks);
                                };
                                let face = match face {
                                    Face::Icon(icon) => view! { <Icon name=icon/> }.into_any(),
                                    Face::Bot(Some(bot)) => view! { <Avatar name=name.clone() size=20 bot=bot/> }.into_any(),
                                    Face::Bot(None) => view! { <Avatar name=name.clone() size=20/> }.into_any(),
                                };
                                view! {
                                    <li class:ruled=rule>
                                        <button type="button" class="flat row-button" class:picked=lit aria-pressed=move || lit.get().to_string() on:click=pick>
                                            {face}
                                            <span class="row-title">{name}</span>
                                        </button>
                                    </li>
                                }
                            }
                        }
                    />
                </ul>
                <p class="dim-label filter-none" hidden=move || !items.with(Vec::is_empty)>{none.clone()}</p>
            </div>
        </div>
    }
}
