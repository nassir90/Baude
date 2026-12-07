//! Small parts every page uses (widgets.py, the GTK frontend's widgets.rs): a symbolic icon from schema/icons,
//! drawn in the text's colour, and a button that is only an icon, named for screen readers by its tooltip.

use leptos::prelude::*;

/// A symbolic icon by its GTK name (`folder-open-symbolic`), decorative: what it's on says what it's for.
#[component]
pub fn Icon(#[prop(into)] name: Signal<String>) -> impl IntoView {
    view! {
        <span
            class="icon"
            aria-hidden="true"
            style:--icon=move || format!("url(icons/{}.svg)", name.get())
        ></span>
    }
}

/// A flat button showing only an icon; its tooltip is its accessible name.
#[component]
pub fn IconButton(
    #[prop(into)] icon: Signal<String>,
    #[prop(into)] tip: Signal<String>,
    #[prop(optional, into)] class: String,
    on_click: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class=format!("flat image-button {class}")
            title=move || tip.get()
            aria-label=move || tip.get()
            on:click=move |_| on_click()
        >
            <Icon name=icon/>
        </button>
    }
}
