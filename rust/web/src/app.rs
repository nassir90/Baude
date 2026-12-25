//! The page: the server's sign-in until an account is signed in, then the window: the sessions sidebar on the
//! left and the open chat (the GTK frontend's Shell).

use std::rc::Rc;

use client_core::{
    connection::Identity,
    network::Network,
    rt,
    state::{AppState, ViewState},
};
use leptos::{prelude::*, task::spawn_local};

use client_core::copy::say;

use crate::{
    chatview::ChatPane, inboxview::InboxPage, mainmenu::MainMenu, server, sidebar::Sidebar,
    signin::SignIn, style, widgets::IconButton,
};

#[derive(Clone)]
enum Account {
    Checking,
    SignedOut,
    /// As whom.
    SignedIn(String),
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
                Ok(Some(name)) => Account::SignedIn(name),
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
        Account::SignedIn(name) => {
            view! { <Window account=name on_signed_out=move || account.set(Account::SignedOut)/> }.into_any()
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
    set_revision: WriteSignal<u64>,
    pub view: RwSignal<ViewState>,
}

impl Shell {
    /// Reads the network's state, and is read again when it changes.
    pub fn read<R>(&self, read: impl FnOnce(&AppState) -> R) -> R {
        self.revision.track();
        self.network.read(read)
    }

    /// What the network has now drawn with what's changed on the page in the same go, not at the next frame.
    pub fn catch_up(&self) {
        self.set_revision.set(*self.network.changes().borrow());
    }
}

#[component]
fn Window(account: String, on_signed_out: impl Fn() + Clone + Send + Sync + 'static) -> impl IntoView {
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
    let over = crate::overlay::Over::new();
    let saved = crate::settings::Saved::new(over);
    let signed_out = Rc::new(on_signed_out.clone());
    let follow = network.clone();
    let hosts = rt::spawn(async move {
        server::follow_hosts(follow, saved, move || signed_out()).await;
    });
    on_cleanup(move || drop((redraw, hosts)));
    let shell = Shell {
        network,
        revision,
        set_revision,
        view: RwSignal::new(saved_view()),
    };
    let view = shell.view;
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
            let chat = view.with(|v| v.selected_chat.clone())?;
            shell.read(|app| app.session(&chat).map(client_core::desktop::chat_title))
        }
    };
    provide_context(crate::outgoing::Outgoing::new(account, &shell));
    // (the window's, not the chat pane's: what's picked in a form is there after a look at the Inbox)
    provide_context(crate::toolcards::Cards::new(&shell));
    crate::sidebar::attach_open(&shell);
    provide_context(over);
    provide_context(saved);
    provide_context(crate::bar::Bar::new(&shell, over, saved));
    provide_context(crate::side_panel::Panel::new(&shell, saved));
    provide_context(shell);
    provide_context(crate::mainmenu::AddHost::new());
    let chat_open = move || view.with(|v| v.selected_chat.is_some() || v.inbox_open);
    view! {
        <div class="baude-window" class:chat-open=chat_open class:has-pages=move || view.with(|v| v.selected_chat.is_some() && !v.inbox_open)>
            <header class="headerbar baude-frame">
                <div class="start">
                    <Show when=chat_open>
                        <span class="phone-only">
                            <IconButton
                                icon="go-previous-symbolic"
                                tip=say("browser.back", &[])
                                on_click=move || view.update(|v| {
                                    if v.inbox_open { v.inbox_open = false } else { v.selected_chat = None }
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
                    <crate::side_panel::PanelButton/>
                    <MainMenu on_signed_out=on_signed_out/>
                </div>
            </header>
            <main class="window-body">
                <Sidebar/>
                <div class="baude-main baude-inside">
                    <Show when=move || view.with(|v| v.inbox_open) fallback=|| view! { <ChatPane/> }>
                        <InboxPage/>
                    </Show>
                </div>
                <crate::side_panel::SidePanel/>
            </main>
            <crate::bardialogs::BarDialogs/>
            <crate::overlay::Overlays/>
        </div>
    }
}

const VIEW_KEY: &str = "baude.view";

pub fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

/// The window's view, and what's still to be sent, forgotten: signed out, the next account starts afresh.
pub fn forget_view() {
    if let Some(storage) = storage() {
        let _ = storage.remove_item(VIEW_KEY);
        crate::outgoing::forget(&storage);
    }
}

/// The window's view as it was left (its search typed, not kept).
fn saved_view() -> ViewState {
    let mut view: ViewState = storage()
        .and_then(|s| s.get_item(VIEW_KEY).ok().flatten())
        .and_then(|json| serde_json::from_str(&json).ok())
        // (Archived folded till it's opened, as on the desktop)
        .unwrap_or_else(|| ViewState { folded_groups: ["archived".to_owned()].into(), ..Default::default() });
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
