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
