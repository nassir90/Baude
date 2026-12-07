//! The window's ☰ menu (baudewindow.py's main menu): on the web, adding a host to the server this page came
//! from, and signing out of it.

use client_core::copy::say;
use leptos::{prelude::*, task::spawn_local};

use crate::{server, widgets::IconButton};

#[component]
pub fn MainMenu(on_signed_out: impl Fn() + Clone + 'static) -> impl IntoView {
    let open = RwSignal::new(false);
    let pairing = RwSignal::new(None::<Result<String, String>>);
    let add_host = move || {
        open.set(false);
        pairing.set(Some(Ok(String::new())));
        spawn_local(async move { pairing.set(Some(server::pairing().await)) });
    };
    let sign_out = move || {
        let on_signed_out = on_signed_out.clone();
        spawn_local(async move {
            server::sign_out().await;
            crate::app::forget_view();
            on_signed_out();
        });
    };
    view! {
        <div class="menu-anchor" on:keydown=move |e| if e.key() == "Escape" { open.set(false) }>
            <IconButton
                icon="open-menu-symbolic"
                tip=say("chat_header.menu", &[])
                on_click=move || open.update(|o| *o = !*o)
            />
            <div class="popover menu" role="menu" hidden=move || !open.get()>
                <button type="button" role="menuitem" class="flat" on:click=move |_| add_host()>
                    {say("server.add_host", &[])}
                </button>
                <button type="button" role="menuitem" class="flat" on:click=move |_| sign_out()>
                    {say("server.sign_out", &[])}
                </button>
            </div>
            <PairDialog pairing=pairing/>
        </div>
    }
}

/// Adding a host: the code to pair it with this account, and the command to run on it.
#[component]
fn PairDialog(pairing: RwSignal<Option<Result<String, String>>>) -> impl IntoView {
    let origin = web_sys::window()
        .and_then(|w| w.location().origin().ok())
        .unwrap_or_default();
    view! {
        <Show when=move || pairing.with(Option::is_some)>
            <div class="dialog-backdrop" on:click=move |_| pairing.set(None)>
                <div
                    class="dialog"
                    role="dialog"
                    aria-modal="true"
                    aria-labelledby="pair-heading"
                    on:click=|e| e.stop_propagation()
                >
                    <h2 id="pair-heading">{say("server.pair_heading", &[])}</h2>
                    {
                        let origin = origin.clone();
                        move || match pairing.get() {
                            Some(Ok(code)) if !code.is_empty() => view! {
                                <p>{say("server.pair_run", &[])}</p>
                                <pre class="code-block"><code>{format!("baude-server pair {origin} {code}")}</code></pre>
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
                </div>
            </div>
        </Show>
    }
}
