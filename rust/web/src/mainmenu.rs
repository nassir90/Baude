//! The window's ☰ menu: Settings, and, on the web, adding a host to the server this page came
//! from, and signing out of it.

use client_core::copy::say;
use leptos::{prelude::*, task::spawn_local};

use crate::{
    overlay::{Dialog, Item, MenuButton, Section},
    server,
    settings_pages::{Page, settings_pages},
    widgets::Icon,
};

/// Adding a host, asked for from ☰ or the host picker's right-click: the code to pair it with, or why there's none.
#[derive(Clone, Copy)]
pub struct AddHost(RwSignal<Option<Result<String, String>>>);

impl AddHost {
    pub fn new() -> Self {
        Self(RwSignal::new(None))
    }

    pub fn ask(&self) {
        let pairing = self.0;
        pairing.set(Some(Ok(String::new())));
        spawn_local(async move { pairing.set(Some(server::pairing().await)) });
    }
}

#[component]
pub fn MainMenu(on_signed_out: impl Fn() + Clone + Send + Sync + 'static) -> impl IntoView {
    let hosts = expect_context::<AddHost>();
    let settings = settings_pages();
    let sign_out = move || {
        let on_signed_out = on_signed_out.clone();
        spawn_local(async move {
            server::sign_out().await;
            crate::app::forget_view();
            on_signed_out();
        });
    };
    let sections = move || {
        let sign_out = sign_out.clone();
        vec![Section::of([
            Item::new(format!("{}…", say("window.settings_title", &[])), move || settings.open(Page::General)),
            Item::new(say("server.add_host", &[]), move || hosts.ask()),
            Item::new(say("server.sign_out", &[]), sign_out),
        ])]
    };
    view! {
        <MenuButton tip=say("chat_header.menu", &[]) sections=sections class="image-button" end=true bare=true>
            <Icon name="open-menu-symbolic"/>
        </MenuButton>
        <PairDialog pairing=hosts.0/>
    }
}

/// Adding a host: the code to pair it with this account, and the command to run on it.
#[component]
fn PairDialog(pairing: RwSignal<Option<Result<String, String>>>) -> impl IntoView {
    let origin = StoredValue::new(web_sys::window().and_then(|w| w.location().origin().ok()).unwrap_or_default());
    view! {
        <Show when=move || pairing.with(Option::is_some)>
            <Dialog heading=say("server.pair_heading", &[]) on_close=move || pairing.set(None)>
                {
                    move || match pairing.get() {
                        Some(Ok(code)) if !code.is_empty() => view! {
                            <p>{say("server.pair_run", &[])}</p>
                            <pre class="code-block"><code>{format!("baude-server pair {} {code}", origin.get_value())}</code></pre>
                            <p class="dim-label">{say("server.pair_expires", &[])}</p>
                        }.into_any(),
                        Some(Err(why)) => view! { <p class="error" role="alert">{why}</p> }.into_any(),
                        _ => ().into_any(),
                    }
                }
                <div class="dialog-actions">
                    <button type="button" class="pill" autofocus on:click=move |_| pairing.set(None)>
                        {say("common.close", &[])}
                    </button>
                </div>
            </Dialog>
        </Show>
    }
}
