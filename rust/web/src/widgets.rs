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

/// Text with every place the search's words are found in it shaded, as the sidebar's search shades them
/// (chatfind.shade_found): case aside, each word on its own.
#[component]
pub fn Shaded(#[prop(into)] text: String, #[prop(into)] query: Signal<String>) -> impl IntoView {
    move || {
        let words: Vec<String> = query
            .get()
            .to_lowercase()
            .split_whitespace()
            .map(str::to_owned)
            .collect();
        let lower = text.to_lowercase();
        // (the spans found, merged where they meet; byte offsets in the lowercase text, which match the text's
        // own only when lowering keeps lengths, so otherwise nothing's shaded)
        let mut found: Vec<(usize, usize)> = Vec::new();
        if lower.len() == text.len() {
            for word in words.iter().filter(|w| !w.is_empty()) {
                let mut from = 0;
                while let Some(at) = lower[from..].find(word.as_str()) {
                    found.push((from + at, from + at + word.len()));
                    from += at + word.len();
                }
            }
        }
        found.sort();
        let mut parts = Vec::new();
        let mut at = 0;
        for (start, end) in found {
            if start < at || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                continue;
            }
            if start > at {
                parts.push(text[at..start].to_owned().into_any());
            }
            parts.push(
                view! { <mark class="find-match">{text[start..end].to_owned()}</mark> }.into_any(),
            );
            at = end;
        }
        parts.push(text[at..].to_owned().into_any());
        parts
    }
}

thread_local! {
    /// (host, session, its picture's stamp): the Bot picture's object URL, or None when it has none.
    static FACES: std::cell::RefCell<std::collections::HashMap<(String, String, String), Option<String>>> =
        Default::default();
}

/// A Bot's picture, round, as Adw.Avatar draws it: its picture from its host once it's come, else its initials on
/// its colour (client-core's avatar_colour). `bot`: (host, session, its picture's stamp) when it has a picture.
#[component]
pub fn Avatar(
    name: String,
    size: u32,
    #[prop(optional)] bot: Option<(String, String, String)>,
) -> impl IntoView {
    let colour = client_core::desktop::avatar_colour(&name);
    let url = RwSignal::new(
        bot.as_ref()
            .and_then(|key| FACES.with(|f| f.borrow().get(key).cloned().flatten())),
    );
    if let Some(key) = bot.filter(|key| FACES.with(|f| !f.borrow().contains_key(key)))
        && let Some(client) = crate::app::shell().network.client(&key.0)
    {
        leptos::task::spawn_local(async move {
            let made = client
                .bot_picture(&key.1)
                .await
                .ok()
                .flatten()
                .and_then(|png| {
                    let array = js_sys::Uint8Array::from(png.as_slice());
                    let options = web_sys::BlobPropertyBag::new();
                    options.set_type("image/png");
                    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(
                        &js_sys::Array::of1(&array),
                        &options,
                    )
                    .ok()?;
                    web_sys::Url::create_object_url_with_blob(&blob).ok()
                });
            FACES.with(|f| f.borrow_mut().insert(key, made.clone()));
            url.set(made);
        });
    }
    let initials = client_core::desktop::initials(&name);
    view! {
        <span class="avatar" aria-hidden="true"
            style:width=format!("{size}px") style:height=format!("{size}px") style:font-size=format!("{}px", size * 2 / 5)
            style:--top=format!("var(--avatar-{colour}-top)") style:--bottom=format!("var(--avatar-{colour}-bottom)")
            style:--initials=format!("var(--avatar-{colour}-initials)")>
            {move || match url.get() {
                Some(src) => view! { <img src=src alt=""/> }.into_any(),
                None => initials.clone().into_any(),
            }}
        </span>
    }
}
