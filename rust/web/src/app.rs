//! The page: the server's sign-in until an account is signed in, then the window: the sessions sidebar on the
//! left and the open chat (baudewindow.py's layout, the GTK frontend's Shell).

use std::rc::Rc;

use client_core::{
    connection::Identity,
    network::Network,
    rt,
    state::{AppState, ViewState},
};
use leptos::{prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;

use client_core::copy::say;

use crate::{
    chatview::ChatPane, inboxview::InboxPage, mainmenu::MainMenu, server, sidebar::Sidebar,
    signin::SignIn, style, widgets::IconButton,
};

#[derive(Clone)]
enum Account {
    Checking,
    SignedOut,
    SignedIn,
    /// The server couldn't be asked.
    Unreachable(String),
}

#[component]
pub fn App() -> impl IntoView {
    style::install();
    let account = RwSignal::new(Account::Checking);
    let check = move || {
        spawn_local(async move {
            account.set(match server::me().await {
                Ok(Some(_)) => Account::SignedIn,
                Ok(None) => Account::SignedOut,
                Err(why) => Account::Unreachable(why),
            });
        })
    };
    check();
    move || match account.get() {
        Account::Checking => ().into_any(),
        Account::SignedOut | Account::Unreachable(_) => {
            let unreachable = match account.get_untracked() {
                Account::Unreachable(why) => Some(why),
                _ => None,
            };
            view! { <SignIn unreachable=unreachable on_signed_in=move || check()/> }.into_any()
        }
        Account::SignedIn => {
            view! { <Window on_signed_out=move || account.set(Account::SignedOut)/> }.into_any()
        }
    }
}

/// What every part of the window shares: the network (client-core's hosts and their state) and the window's
/// own view state. `revision` changes whenever the network does, so what reads the network through `read`
/// is drawn again then.
#[derive(Clone)]
pub struct Shell {
    pub network: Network,
    pub revision: ReadSignal<u64>,
    pub view: RwSignal<ViewState>,
}

impl Shell {
    /// Reads the network's state, and is read again when it changes.
    pub fn read<R>(&self, read: impl FnOnce(&AppState) -> R) -> R {
        self.revision.track();
        self.network.read(read)
    }
}

#[component]
fn Window(on_signed_out: impl Fn() + Clone + 'static) -> impl IntoView {
    let network = Network::in_browser(Identity::default());
    let (revision, set_revision) = signal(0u64);
    // (a burst of host frames is drawn once, at the next frame: one revision per animation frame at most)
    // (both stop with the window: signed out, nothing of this one's network is left reaching hosts)
    let mut changes = network.changes();
    let redraw = rt::spawn(async move {
        while changes.changed().await.is_ok() {
            next_frame().await;
            let now = *changes.borrow_and_update();
            set_revision.set(now);
        }
    });
    let signed_out = Rc::new(on_signed_out.clone());
    let follow = network.clone();
    let hosts = rt::spawn(async move {
        server::follow_hosts(follow, move || signed_out()).await;
    });
    on_cleanup(move || drop((redraw, hosts)));
    let shell = Shell {
        network,
        revision,
        view: RwSignal::new(saved_view()),
    };
    let view = shell.view;
    // (the settings are this browser's: kept in its storage, as the desktop keeps settings.json)
    if let Some(settings) = storage()
        .and_then(|s| s.get_item(SETTINGS_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
    {
        shell.network.set_settings(|s| *s = settings);
    }
    {
        let network = shell.network.clone();
        Effect::new(move |kept: Option<String>| {
            revision.track();
            let now = network.read(|app| serde_json::to_string(&app.settings).unwrap_or_default());
            if kept.as_ref().is_some_and(|k| *k != now)
                && let Some(storage) = storage()
            {
                let _ = storage.set_item(SETTINGS_KEY, &now);
            }
            now
        });
    }
    provide_context(crate::meta::MetaRun::new(
        shell.network.clone(),
        view,
        revision,
    ));
    // (Ctrl+M, Control on a Mac too: Meta shown, its box focused; again, back where you were: the page and the focus)
    let before = StoredValue::new_local(None::<(bool, Option<web_sys::HtmlElement>)>);
    let keys = window_event_listener(leptos::ev::keydown, move |e| {
        if !(e.ctrl_key() && !e.meta_key() && !e.alt_key() && e.key().eq_ignore_ascii_case("m")) {
            return;
        }
        e.prevent_default();
        if view.with_untracked(|v| v.meta_open) {
            let was = before.try_update_value(Option::take).flatten();
            let inbox = was.as_ref().is_some_and(|(inbox, _)| *inbox);
            view.update(|v| {
                v.meta_open = false;
                v.inbox_open = inbox;
            });
            if let Some((_, Some(focus))) = was {
                request_animation_frame(move || {
                    let _ = focus.focus();
                });
            }
            return;
        }
        let focus = document()
            .active_element()
            .and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok());
        before.set_value(Some((view.with_untracked(|v| v.inbox_open), focus)));
        view.update(|v| v.show_meta());
        request_animation_frame(|| {
            if let Some(area) = document()
                .query_selector(".meta-page textarea")
                .ok()
                .flatten()
            {
                let _ = area.unchecked_into::<web_sys::HtmlElement>().focus();
            }
        });
    });
    on_cleanup(move || keys.remove());
    // (kept as it changes, so a reload puts the window back as it was: the Inbox, its tabs, the chat open)
    Effect::new(move |_| {
        let json = view.with(|v| serde_json::to_string(v).unwrap_or_default());
        if let Some(storage) = storage() {
            let _ = storage.set_item(VIEW_KEY, &json);
        }
    });
    let title = {
        let shell = shell.clone();
        move || {
            if view.with(|v| v.inbox_open) {
                return Some(say("inbox.title", &[]));
            }
            if view.with(|v| v.meta_open) {
                return Some(say("meta_settings.title", &[]));
            }
            let chat = view.with(|v| v.selected_chat.clone())?;
            shell.read(|app| app.session(&chat).map(client_core::desktop::chat_title))
        }
    };
    provide_context(shell);
    let chat_open = move || view.with(|v| v.selected_chat.is_some() || v.inbox_open || v.meta_open);
    // (which page the main area shows, so it's made again only when that changes, not on every change of the view)
    let page = Memo::new(move |_| {
        view.with(|v| {
            if v.meta_open {
                Page::Meta
            } else if v.inbox_open {
                Page::Inbox
            } else {
                Page::Chat
            }
        })
    });
    view! {
        <div class="baude-window" class:chat-open=chat_open>
            <header class="headerbar baude-frame">
                <div class="start">
                    <Show when=chat_open>
                        <span class="phone-only">
                            <IconButton
                                icon="go-previous-symbolic"
                                tip=say("browser.back", &[])
                                on_click=move || view.update(|v| {
                                    if v.meta_open { v.meta_open = false } else if v.inbox_open { v.inbox_open = false } else { v.selected_chat = None }
                                })
                            />
                        </span>
                    </Show>
                </div>
                <div class="title">
                    {move || match title() {
                        Some(title) => view! { <h1>{title}</h1> }.into_any(),
                        None => view! { <h1 class="visually-hidden">"Baude"</h1> }.into_any(),
                    }}
                </div>
                <div class="end">
                    <MainMenu on_signed_out=on_signed_out/>
                </div>
            </header>
            <main class="window-body">
                <Sidebar/>
                <div class="baude-main baude-inside">
                    {move || match page.get() {
                        Page::Meta => view! { <crate::metaview::MetaPage/> }.into_any(),
                        Page::Inbox => view! { <InboxPage/> }.into_any(),
                        Page::Chat => view! { <ChatPane/> }.into_any(),
                    }}
                </div>
            </main>
        </div>
    }
}

/// What the main area shows.
#[derive(Clone, Copy, PartialEq)]
enum Page {
    Chat,
    Inbox,
    Meta,
}

const VIEW_KEY: &str = "baude.view";
const SETTINGS_KEY: &str = "baude.settings";

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// The window's view forgotten: signed out, the next account starts afresh.
pub fn forget_view() {
    if let Some(storage) = storage() {
        for key in [VIEW_KEY, SETTINGS_KEY, "baude.meta", "baude.meta.past"] {
            let _ = storage.remove_item(key);
        }
    }
}

/// The window's view as it was left (its search typed, not kept).
fn saved_view() -> ViewState {
    let mut view: ViewState = storage()
        .and_then(|s| s.get_item(VIEW_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    view.sidebar_query.clear();
    view
}

/// Resolves at the browser's next animation frame.
async fn next_frame() {
    let (tx, rx) = futures_channel::oneshot::channel::<()>();
    request_animation_frame(move || {
        let _ = tx.send(());
    });
    let _ = rx.await;
}

pub fn shell() -> Shell {
    expect_context::<Shell>()
}
