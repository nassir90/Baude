//! A quiet filter menu (hostfilter.HostsFilter): its button says what's picked ("All hosts" till one is), its
//! list has a search over it, and works as the Git branch list does: a click picks one, Shift, Ctrl or ⌘ adds,
//! none picked means all, with no "All" row and no check boxes.

use std::collections::BTreeSet;

use client_core::desktop::pick_filter;
use leptos::{ev::MouseEvent, prelude::*};

use crate::widgets::Icon;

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
    /// The things to pick: (key, name).
    #[prop(into)]
    items: Signal<Vec<(String, String)>>,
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
                .filter(|(key, _)| picked.contains(key))
                .map(|(_, name)| name)
                .collect();
            if names.is_empty() {
                all.clone()
            } else {
                names.join(", ")
            }
        }
    };
    let shown = move || {
        let q = query.get().to_lowercase();
        items
            .get()
            .into_iter()
            .filter(|(_, name)| q.is_empty() || name.to_lowercase().contains(&q))
            .collect::<Vec<_>>()
    };
    let none = words.none.clone();
    view! {
        <div class="menu-anchor filter" on:keydown=move |e| if e.key() == "Escape" { open.set(false) }>
            <button
                type="button"
                class="flat filter-button"
                title=words.tip.clone()
                aria-haspopup="listbox"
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
                <ul role="listbox" aria-multiselectable="true" aria-label=words.tip.clone()>
                    <For
                        each=shown
                        key=|(key, name)| (key.clone(), name.clone())
                        children={
                            let on_pick = on_pick.clone();
                            move |(key, name)| {
                                let on_pick = on_pick.clone();
                                let k = key.clone();
                                let lit = Signal::derive(move || picked.with(|p| p.contains(&k)));
                                let pick = move |e: MouseEvent| {
                                    let mut picks = picked.get_untracked();
                                    pick_filter(&mut picks, &key, e.shift_key() || e.ctrl_key() || e.meta_key());
                                    on_pick(picks);
                                };
                                view! {
                                    <li role="option" aria-selected=move || lit.get().to_string()>
                                        <button type="button" class="flat row-button" class:picked=lit on:click=pick>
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
