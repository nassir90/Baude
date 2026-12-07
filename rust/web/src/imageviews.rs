//! Pictures (imageviews.py, inboxview's picture parts): an ask's pictures fetched from its host once and kept as
//! the browser's object URLs, drawn at their shape before they come, rounded, and opened large on a click.

use std::{cell::RefCell, collections::HashMap};

use client_core::{copy::say, wire::types::InboxPicture};
use leptos::{prelude::*, task::spawn_local};

use crate::{app::shell, widgets::IconButton};

/// Where an ask's pictures come from: its host, the ask, the version shown, and the pictures it says it has
/// (only those are drawn; any other image in its body stays its words, never a file path).
#[derive(Clone)]
pub struct PictureSource {
    pub host: String,
    pub ask: String,
    pub version: i64,
    pub pictures: Vec<InboxPicture>,
}

impl PictureSource {
    pub fn meta(&self, name: &str) -> Option<&InboxPicture> {
        self.pictures.iter().find(|p| p.name == name)
    }
}

thread_local! {
    /// (host, ask, version, name): its object URL, fetched once for the page's life.
    static URLS: RefCell<HashMap<(String, String, i64, String), String>> = RefCell::default();
}

/// A picture of an ask, at its shape while it comes; a click opens it large.
#[component]
pub fn AskPicture(source: PictureSource, name: String, alt: String) -> impl IntoView {
    let key = (
        source.host.clone(),
        source.ask.clone(),
        source.version,
        name.clone(),
    );
    let mime = source
        .meta(&name)
        .map(|p| p.mime.clone())
        .unwrap_or_else(|| "image/png".into());
    let url = RwSignal::new(URLS.with(|urls| urls.borrow().get(&key).cloned()));
    let failed = RwSignal::new(false);
    if url.get_untracked().is_none()
        && let Some(client) = shell().network.client(&source.host)
    {
        let (key, mime) = (key.clone(), mime.clone());
        spawn_local(async move {
            match client.inbox_picture(&key.1, key.2 as usize, &key.3).await {
                Ok(bytes) => match object_url(&mime, &bytes) {
                    Some(made) => {
                        URLS.with(|urls| urls.borrow_mut().insert(key, made.clone()));
                        url.set(Some(made));
                    }
                    None => failed.set(true),
                },
                Err(_) => failed.set(true),
            }
        });
    }
    let shape = source
        .meta(&name)
        .and_then(|p| {
            Some((
                p.width.as_ref()?.as_ref()?.as_i64()?,
                p.height.as_ref()?.as_ref()?.as_i64()?,
            ))
        })
        .map(|(w, h)| format!("{w} / {h}"))
        .unwrap_or_else(|| "16 / 10".into());
    let large = RwSignal::new(false);
    let label = alt.clone();
    view! {
        <span class="ask-picture" style:aspect-ratio=shape>
            {move || match (url.get(), failed.get()) {
                (Some(src), _) => {
                    let (alt, label) = (alt.clone(), label.clone());
                    view! {
                        <button type="button" class="picture-button" title=label.clone() aria-label=label on:click=move |_| large.set(true)>
                            <img src=src alt=alt/>
                        </button>
                    }
                    .into_any()
                }
                (None, true) => view! { <span class="dim-label">{say("inbox.no_picture", &[])}</span> }.into_any(),
                (None, false) => ().into_any(),
            }}
        </span>
        <Show when=move || large.get()>
            <div class="lightbox" role="dialog" aria-modal="true" aria-label=alt_or(&name)
                on:click=move |_| large.set(false) on:keydown=move |e| if e.key() == "Escape" { large.set(false) }>
                <img src=move || url.get().unwrap_or_default() alt=""/>
                <IconButton icon="window-close-symbolic" tip=say("common.close", &[]) class="lightbox-close" on_click=move || large.set(false)/>
            </div>
        </Show>
    }
}

fn alt_or(name: &str) -> String {
    name.to_owned()
}

/// A picture's bytes as an object URL the page can show.
fn object_url(mime: &str, bytes: &[u8]) -> Option<String> {
    let array = js_sys::Uint8Array::from(bytes);
    let parts = js_sys::Array::of1(&array);
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()?;
    web_sys::Url::create_object_url_with_blob(&blob).ok()
}
