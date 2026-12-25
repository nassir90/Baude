//! Settings: its pages in one dialog, switched along its top (on a phone, along its foot, the page filling the screen).
//! Opened on a page from anywhere with settings_pages().open(Page::…); ☰ → Settings… and Ctrl+, (⌘,) open the first,
//! and Ctrl+, again leaves it.

mod access;
mod dependencies;
mod general;
mod rows;

pub use client_core::settings_page::Page;
use client_core::copy::say;
use leptos::{ev::KeyboardEvent, prelude::*};
use wasm_bindgen::JsCast;

use crate::{overlay::{Dialog, StatusLine}, widgets::{Icon, IconButton}};

/// The pages there are on the web so far, in their order.
const PAGES: [Page; 3] = [Page::General, Page::Dependencies, Page::Access];

/// The page Settings is open on, if it is.
#[derive(Clone, Copy)]
pub struct SettingsPages(RwSignal<Option<Page>>);

impl SettingsPages {
    pub fn new() -> Self {
        Self(RwSignal::new(None))
    }

    pub fn open(&self, page: Page) {
        self.0.set(Some(page));
    }

    pub fn close(&self) {
        self.0.set(None);
    }
}

pub fn settings_pages() -> SettingsPages {
    expect_context::<SettingsPages>()
}

/// Where Settings is drawn: once, in the window.
#[component]
pub fn SettingsDialog() -> impl IntoView {
    let pages = settings_pages();
    let keys = window_event_listener(leptos::ev::keydown, move |e| {
        if e.key() == "," && (e.ctrl_key() || e.meta_key()) && !e.shift_key() && !e.alt_key() {
            e.prevent_default();
            if pages.0.with_untracked(Option::is_some) {
                pages.close();
            } else {
                pages.open(Page::General);
            }
        }
    });
    on_cleanup(move || keys.remove());
    let shown = Memo::new(move |_| pages.0.with(Option::is_some));
    view! {
        <Show when=move || shown.get()>
            <Dialog heading=say("window.settings_title", &[]) on_close=move || pages.close() class="settings">
                <IconButton icon="window-close-symbolic" tip=say("common.close", &[]) class="settings-close" on_click=move || pages.close()/>
                <Switcher pages=pages/>
                <Body pages=pages/>
                <StatusLine/>
            </Dialog>
        </Show>
    }
}

fn tab_id(page: Page) -> String {
    format!("settings-tab-{page:?}")
}

#[component]
fn Switcher(pages: SettingsPages) -> impl IntoView {
    // (← → through the pages, as a tab strip's keys)
    let on_key = move |e: KeyboardEvent| {
        let at = pages.0.get_untracked().and_then(|p| PAGES.iter().position(|q| *q == p)).unwrap_or(0);
        let to = match e.key().as_str() {
            "ArrowRight" => (at + 1).min(PAGES.len() - 1),
            "ArrowLeft" => at.saturating_sub(1),
            "Home" => 0,
            "End" => PAGES.len() - 1,
            _ => return,
        };
        e.prevent_default();
        pages.open(PAGES[to]);
        let tab = web_sys::window().and_then(|w| w.document()?.get_element_by_id(&tab_id(PAGES[to])));
        if let Some(tab) = tab.and_then(|t| t.dyn_into::<web_sys::HtmlElement>().ok()) {
            let _ = tab.focus();
        }
    };
    view! {
        <div class="settings-tabs" role="tablist" aria-label=say("window.settings_title", &[]) on:keydown=on_key>
            {PAGES.map(|page| {
                let on = move || pages.0.get() == Some(page);
                view! {
                    <button type="button" role="tab" id=tab_id(page) class="flat settings-tab" aria-controls="settings-page"
                        aria-selected=move || on().to_string() tabindex=move || if on() { "0" } else { "-1" }
                        on:click=move |_| pages.open(page)>
                        <Icon name=page.icon()/>
                        <span>{page.title()}</span>
                    </button>
                }
            }).collect_view()}
        </div>
    }
}

/// The page shown: made afresh each time, so what it asks its hosts is asked again.
#[component]
fn Body(pages: SettingsPages) -> impl IntoView {
    let page = Memo::new(move |_| pages.0.get());
    view! {
        {move || page.get().map(|page| view! {
            <div class="settings-page" id="settings-page" role="tabpanel" tabindex="-1" aria-labelledby=tab_id(page)>
                {match page {
                    Page::Dependencies => view! { <dependencies::Dependencies/> }.into_any(),
                    Page::Access => view! { <access::Access/> }.into_any(),
                    _ => view! { <general::General/> }.into_any(),
                }}
            </div>
        })}
    }
}
