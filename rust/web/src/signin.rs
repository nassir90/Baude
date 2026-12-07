//! Signing in to the Baude server: an account's name and password. The one page the desktop has no twin of; it
//! uses the desktop's dialog look (libadwaita's boxed list in a card) and the server's copy.

use client_core::copy::say;
use leptos::{ev::SubmitEvent, prelude::*, task::spawn_local};

use crate::server;

#[component]
pub fn SignIn(
    unreachable: Option<String>,
    on_signed_in: impl Fn() + Clone + 'static,
) -> impl IntoView {
    let name = RwSignal::new(String::new());
    let password = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let error =
        RwSignal::new(unreachable.map(|why| say("server.unreachable", &[("why", why.into())])));
    let submit = move |event: SubmitEvent| {
        event.prevent_default();
        if busy.get_untracked() {
            return;
        }
        busy.set(true);
        error.set(None);
        let on_signed_in = on_signed_in.clone();
        spawn_local(async move {
            match server::sign_in(name.get_untracked(), password.get_untracked()).await {
                Ok(()) => on_signed_in(),
                Err(why) => {
                    error.set(Some(why));
                    busy.set(false);
                }
            }
        });
    };
    view! {
        <main class="sign-in">
            <form class="sign-in-card" on:submit=submit aria-labelledby="sign-in-heading">
                <h1 id="sign-in-heading">{say("sign_in.sign_in", &[])}</h1>
                <div class="boxed-list">
                    <label class="entry-row">
                        <span>{say("common.name", &[])}</span>
                        <input
                            name="username"
                            autocomplete="username"
                            required
                            autofocus
                            prop:value=name
                            on:input=move |e| name.set(event_target_value(&e))
                        />
                    </label>
                    <label class="entry-row">
                        <span>{say("browser.password", &[])}</span>
                        <input
                            type="password"
                            name="password"
                            autocomplete="current-password"
                            required
                            prop:value=password
                            on:input=move |e| password.set(event_target_value(&e))
                        />
                    </label>
                </div>
                <p class="error" role="alert" hidden=move || error.get().is_none()>
                    {move || error.get()}
                </p>
                <button type="submit" class="suggested-action pill" disabled=busy>
                    {move || say(if busy.get() { "server.signing_in" } else { "sign_in.sign_in" }, &[])}
                </button>
            </form>
        </main>
    }
}
