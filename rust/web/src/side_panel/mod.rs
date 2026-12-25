//! The side panel (schema/ui/SidePanel.region.json), as the desktop's shell/side_panel: a switcher over one page at a
//! time, beside the chat, its width dragged by its edge. Which pages there are and which show is
//! client_core::side_panel's; each page is drawn by the module named for it here. On a phone its pages are the chat's:
//! a bar along the foot, the chat the first of them.

mod artifacts;
mod lists;
mod processes;
mod rows;
mod stack;
mod subagents;

use std::time::Duration;

use client_core::{
    copy::say,
    side_panel::{self as core, Page, RunningTask, slide, width},
};
use leptos::{ev::KeyboardEvent, html, prelude::*};
use wasm_bindgen::JsCast;
use web_sys::HtmlElement;

use crate::{
    app::Shell,
    settings::Saved,
    split::{Side, Split},
    widgets::{Icon, IconButton},
};
use lists::Lists;

/// The pages the web has so far, of those a chat has (core::pages).
const MADE: [Page; 3] = [Page::Subagents, Page::Processes, Page::Artifacts];

/// The panel's state, for the window: whether it's open, on which page, how wide, and what its pages keep of each chat.
#[derive(Clone, Copy)]
pub struct Panel {
    /// The page last picked; the one shown is `shown`'s to say.
    page: RwSignal<Page>,
    pub open: Memo<bool>,
    /// The pages the open chat has, and which of them shows.
    pages: Memo<Vec<Page>>,
    shown: Memo<Page>,
    /// Its width while open. (What a drag left it is the account's: Settings' panel_width.)
    width: RwSignal<i32>,
    saved: Saved,
    /// What it shares with the chat, as last measured.
    split: RwSignal<i32>,
    /// Dragged shut, the drag not over.
    held_shut: RwSignal<bool>,
    dragging: RwSignal<bool>,
    /// Sliding (open, shut): counts the slides, so one that's over ends only itself.
    sliding: RwSignal<Option<u32>>,
    shell: StoredValue<Shell>,
    pub(super) lists: Lists,
}

/// The window's panel. (Called in a component's body, not in a handler.)
pub fn panel() -> Panel {
    expect_context::<Panel>()
}

/// Whether the system asks for less motion.
fn still() -> bool {
    web_sys::window()
        .and_then(|w| w.match_media("(prefers-reduced-motion: reduce)").ok().flatten())
        .is_some_and(|m| m.matches())
}

impl Panel {
    pub fn new(shell: &Shell, saved: Saved) -> Self {
        let view = shell.view;
        let chat = Memo::new(move |_| view.with(|v| v.selected_chat.clone()).filter(|c| !c.host.is_empty()));
        let page = RwSignal::new(Page::default());
        let pages = {
            let shell = shell.clone();
            Memo::new(move |_| {
                let chat = chat.get();
                shell.read(|app| {
                    let session = chat.as_ref().and_then(|c| app.session(c));
                    core::pages(session).into_iter().filter(|p| MADE.contains(p)).collect::<Vec<_>>()
                })
            })
        };
        let shown = Memo::new(move |_| {
            let page = page.get();
            pages.with(|pages| if pages.contains(&page) { page } else { Page::default() })
        });
        let open = Memo::new(move |_| view.with(|v| v.side_panel_open && v.selected_chat.is_some() && !v.inbox_open));
        let this = Self {
            page,
            open,
            pages,
            shown,
            width: RwSignal::new(width::OPEN_LEAST),
            saved,
            split: RwSignal::new(0),
            held_shut: RwSignal::new(false),
            dragging: RwSignal::new(false),
            sliding: RwSignal::new(None),
            shell: StoredValue::new(shell.clone()),
            lists: Lists::new(shell, chat, open),
        };
        // (slid as it opens and shuts, however it's opened; placed as it first shows)
        Effect::new(move |was: Option<bool>| {
            let open = this.open.get();
            if open && was != Some(true) {
                untrack(|| this.place());
            }
            if was.is_some_and(|was| was != open) {
                this.slide();
            }
            open
        });
        this
    }

    fn set_open(self, open: bool) {
        self.shell.with_value(|s| s.view.update(|v| v.side_panel_open = open));
    }

    /// Opened on a page.
    pub fn show(self, page: Page) {
        self.page.set(page);
        self.set_open(true);
    }

    /// Ctrl+Alt+B: opened on its default page (Subagents while one runs, else Processes), or shut.
    pub fn toggle(self) {
        if self.open.get_untracked() {
            return self.set_open(false);
        }
        let running = untrack(|| self.running().with(|tasks| tasks.iter().any(|t| t.subagent)));
        self.show(core::default_page(running));
    }

    /// A subagent's own page, by its Agent call's id: its list, where it isn't listed yet.
    #[allow(dead_code)] // (its card's View, in the chat)
    pub fn view_agent(self, call: &str) {
        self.lists.change(|chat, listing| {
            let known = chat.work.agent_rows(listing).iter().any(|r| r.id == call);
            chat.agent_shown = known.then(|| call.to_owned());
        });
        self.show(Page::Subagents);
    }

    /// What the open chat's agent runs in the background: as its pages list it, by its names, else as its host does.
    pub fn running(self) -> Signal<Vec<RunningTask>> {
        Signal::derive(move || {
            self.lists.read(|chat, listing| {
                let listed = chat.map(|c| c.work.running_tasks(listing)).unwrap_or_default();
                if listed.is_empty() { listing.map(core::running_tasks).unwrap_or_default() } else { listed }
            })
        })
    }

    fn most(self) -> i32 {
        width::most(self.split.get(), width::CHAT_LEAST, width::LEAST)
    }

    /// The width it shares with the chat measured, and its own kept where the chat has its least.
    fn fit(self) {
        let Some(main) = web_sys::window().and_then(|w| w.document()?.query_selector(".baude-main").ok().flatten()) else { return };
        let panel = main.parent_element().and_then(|b| b.query_selector(".side-panel").ok().flatten());
        let wide = |el: web_sys::Element| el.get_bounding_client_rect().width();
        self.split.set((wide(main) + panel.map_or(0., wide)) as i32);
        let most = untrack(|| self.most());
        if self.width.get_untracked() > most {
            self.width.set(most);
        }
    }

    /// The width it opens at.
    fn place(self) {
        self.fit();
        let most = untrack(|| self.most());
        let remembered = self.saved.with_untracked(|s| s.panel_width).map(|w| w as i32);
        let opens = width::open(self.split.get_untracked(), remembered, width::CHAT_LEAST);
        self.width.set(opens.min(most.max(width::OPEN_LEAST)));
    }

    fn slide(self) {
        if still() {
            return;
        }
        let this = self.sliding.get_untracked().unwrap_or(0).wrapping_add(1);
        self.sliding.set(Some(this));
        set_timeout(
            move || {
                if self.sliding.try_get_untracked() == Some(Some(this)) {
                    self.sliding.set(None);
                }
            },
            Duration::from_millis(slide::MS + 20),
        );
    }

    /// Its edge dragged to leave it `want` wide: it stops at its least and the chat's; dragged on past its least it
    /// slides shut, and out again it slides back.
    fn drag(self, want: i32) {
        if !self.dragging.get_untracked() {
            self.fit();
            self.dragging.set(true);
        }
        match width::dragged(want, self.split.get_untracked(), width::CHAT_LEAST, width::LEAST) {
            None => {
                if !self.held_shut.get_untracked() {
                    self.held_shut.set(true);
                    self.slide();
                }
            }
            Some(to) => {
                if self.held_shut.get_untracked() {
                    self.held_shut.set(false);
                    self.slide();
                }
                self.width.set(to);
            }
        }
    }

    /// The drag's over: shut as it ended, it's closed, to open at the width it had.
    fn dropped(self) {
        self.dragging.set(false);
        if self.held_shut.get_untracked() {
            self.held_shut.set(false);
            self.set_open(false);
        } else {
            let width = self.width.get_untracked();
            self.saved.change(|s| s.panel_width = Some(width.into()));
        }
    }
}

/// Ctrl+Alt+B (⌘+Alt+B). By its place on the keyboard too: with Alt a Mac's B types ∫.
fn is_toggle_key(e: &KeyboardEvent) -> bool {
    (e.ctrl_key() || e.meta_key()) && e.alt_key() && !e.shift_key() && (e.key().eq_ignore_ascii_case("b") || e.code() == "KeyB")
}

/// The header's button for it, pressed while it's open.
#[component]
pub fn PanelButton() -> impl IntoView {
    let panel = panel();
    let view = panel.shell.with_value(|s| s.view);
    let there = move || view.with(|v| v.selected_chat.is_some() && !v.inbox_open);
    view! {
        <Show when=there>
            <span class="panel-toggle" class:open=move || panel.open.get()>
                <IconButton icon="sidebar-show-right-symbolic"
                    tip=format!("{} (Ctrl+Alt+B)", say("side_panel.toggle_tip", &[]))
                    on_click=move || panel.toggle()/>
            </span>
        </Show>
    }
}

#[component]
pub fn SidePanel() -> impl IntoView {
    let panel = panel();
    let keys = window_event_listener(leptos::ev::keydown, move |e| {
        if is_toggle_key(&e) {
            e.prevent_default();
            panel.toggle();
        }
    });
    let resized = window_event_listener(leptos::ev::resize, move |_| if panel.open.get_untracked() { panel.fit() });
    on_cleanup(move || {
        keys.remove();
        resized.remove();
    });
    // (its page drawn till it has slid shut)
    let drawn = Memo::new(move |_| panel.open.get() || panel.sliding.get().is_some());
    let shut = move || !panel.open.get() || panel.held_shut.get();
    view! {
        <aside class="side-panel" class:open=move || panel.open.get()
            class:moves=move || panel.sliding.get().is_some()
            style:width=move || if shut() { "0".to_owned() } else { format!("{}px", panel.width.get()) }
            aria-label=say("side_panel.toggle_tip", &[])>
            <Show when=move || panel.open.get()>
                <Split side=Side::Right label=say("side_panel.toggle_tip", &[]) width=panel.width
                    least=Signal::stored(width::LEAST) most=Signal::derive(move || panel.most())
                    on_drag=move |want| panel.drag(want) on_end=move || panel.dropped()/>
            </Show>
            <div class="side-panel-column" style:width=move || format!("{}px", panel.width.get())>
                <Switcher drawn=drawn/>
                <Show when=move || drawn.get()>
                    <div class="side-panel-page" id="side-panel-page" role="tabpanel"
                        aria-labelledby=move || format!("panel-tab-{}", panel.shown.get().key())>
                        {move || match panel.shown.get() {
                            Page::Subagents => view! { <subagents::Subagents/> }.into_any(),
                            Page::Artifacts => view! { <artifacts::Artifacts/> }.into_any(),
                            _ => view! { <processes::Processes/> }.into_any(),
                        }}
                    </div>
                </Show>
            </div>
        </aside>
    }
}

/// The pages' buttons, each its icon over its name, in a row that scrolls sideways once the panel's narrower than
/// they are; on a phone, with the chat's first, along its foot.
#[component]
fn Switcher(drawn: Memo<bool>) -> impl IntoView {
    let panel = panel();
    let row = NodeRef::<html::Div>::new();
    // (the page shown brought into view, only as far as that takes)
    Effect::new(move |_| {
        let key = panel.shown.get().key();
        panel.width.track();
        if !drawn.get() { return; }
        let Some(row) = row.get() else { return };
        let Ok(Some(tab)) = row.query_selector(&format!("#panel-tab-{key}")) else { return };
        let (view, tab) = (row.get_bounding_client_rect(), tab.get_bounding_client_rect());
        let at = f64::from(row.scroll_left());
        let end = f64::from(row.scroll_width() - row.client_width());
        if let Some(to) = core::page_in_view(at, view.width(), end, tab.left() - view.left() + at, tab.right() - view.left() + at) {
            row.set_scroll_left(to as i32);
        }
    });
    let keys = move |e: KeyboardEvent| {
        let by = match e.key().as_str() {
            "ArrowLeft" => -1,
            "ArrowRight" => 1,
            _ => return,
        };
        let pages = panel.pages.get_untracked();
        let Some(at) = pages.iter().position(|p| *p == panel.shown.get_untracked()) else { return };
        let Some(next) = usize::try_from(at as i32 + by).ok().and_then(|i| pages.get(i)) else { return };
        e.prevent_default();
        panel.show(*next);
        if let Some(tab) = row.get_untracked().and_then(|r| r.query_selector(&format!("#panel-tab-{}", next.key())).ok().flatten()) {
            let _ = tab.unchecked_into::<HtmlElement>().focus();
        }
    };
    let tab = move |page: Page| {
        let on = move || panel.open.get() && panel.shown.get() == page;
        view! {
            <button type="button" role="tab" class="flat panel-tab" id=format!("panel-tab-{}", page.key())
                aria-selected=move || on().to_string() aria-controls="side-panel-page" title=page.title()
                tabindex=move || if panel.shown.get() == page { "0" } else { "-1" }
                on:click=move |_| panel.show(page)>
                <Icon name=page.icon()/>
                <span class="panel-tab-name">{page.title()}</span>
            </button>
        }
    };
    view! {
        <div class="panel-switcher" role="tablist" node_ref=row on:keydown=keys>
            <button type="button" role="tab" class="flat panel-tab chat-tab"
                aria-selected=move || (!panel.open.get()).to_string() on:click=move |_| panel.set_open(false)>
                <Icon name="format-justify-fill-symbolic"/>
                <span class="panel-tab-name">{say("chats.chat", &[])}</span>
            </button>
            <For each=move || panel.pages.get() key=|page| *page children=tab/>
        </div>
    }
}
