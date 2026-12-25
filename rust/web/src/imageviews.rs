//! Pictures: an ask's pictures fetched from its host once and kept as
//! the browser's object URLs, drawn at their shape before they come, rounded, and opened large on a click.

use std::{cell::RefCell, collections::HashMap};

use client_core::{copy::say, history::ToolImage, wire::types::InboxPicture};
use leptos::{portal::Portal, prelude::*, task::spawn_local};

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

/// One of an ask's pictures (or videos) fetched from its host once, as an object URL: (its URL once it's come, it
/// couldn't be fetched).
fn media(source: &PictureSource, name: &str) -> (RwSignal<Option<String>>, RwSignal<bool>) {
    let key = (
        source.host.clone(),
        source.ask.clone(),
        source.version,
        name.to_owned(),
    );
    let mime = source
        .meta(name)
        .map(|p| p.mime.clone())
        .unwrap_or_else(|| "image/png".into());
    let url = RwSignal::new(URLS.with(|urls| urls.borrow().get(&key).cloned()));
    let failed = RwSignal::new(false);
    if url.get_untracked().is_none()
        && let Some(client) = shell().network.client(&source.host)
    {
        spawn_local(async move {
            match client.inbox_picture(&key.1, key.2 as usize, &key.3).await {
                Ok(parts) => match object_url(&mime, parts) {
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
    (url, failed)
}

fn is_video(source: &PictureSource, name: &str) -> bool {
    source
        .meta(name)
        .is_some_and(|p| p.mime.starts_with("video/"))
}

/// A picture (or a video, muted and looping) of an ask, at its shape while it comes; a click opens the large view.
#[component]
pub fn AskPicture(source: PictureSource, name: String, alt: String) -> impl IntoView {
    let (url, failed) = media(&source, &name);
    let video = is_video(&source, &name);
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
    let count = source.pictures.len();
    let start = source
        .pictures
        .iter()
        .position(|p| p.name == name)
        .unwrap_or(0);
    view! {
        <span class="ask-picture" style:aspect-ratio=shape>
            {move || match (url.get(), failed.get()) {
                (Some(src), _) => {
                    let (alt, label) = (alt.clone(), label.clone());
                    let shown = if video {
                        view! { <video src=src muted=true r#loop=true autoplay=true playsinline=true aria-label=alt></video> }.into_any()
                    } else {
                        view! { <img src=src alt=alt/> }.into_any()
                    };
                    view! {
                        <button type="button" class="picture-button" title=label.clone() aria-label=label on:click=move |_| large.set(true)>
                            {shown}
                        </button>
                    }
                    .into_any()
                }
                (None, true) => view! { <span class="dim-label">{say("inbox.no_picture", &[])}</span> }.into_any(),
                (None, false) => ().into_any(),
            }}
        </span>
        <Show when=move || large.get()>
            {
                let source = source.clone();
                let at = move |n: usize| {
                    let p = source.pictures.get(n)?.clone();
                    let (url, _) = media(&source, &p.name);
                    Some(Large { url: url.into(), video: p.mime.starts_with("video/"), alt: p.name })
                };
                view! { <Lightbox count=count at=at start=start on_close=move || large.set(false)/> }
            }
        </Show>
    }
}

/// One picture or video in the large view: its URL once it's come.
struct Large {
    url: Signal<Option<String>>,
    video: bool,
    alt: String,
}

/// The large view: one of `count` pictures or videos at a time (`at`), ← and → (or its arrows) stepping through them,
/// Escape or a click away closing it.
#[component]
fn Lightbox(
    count: usize,
    at: impl Fn(usize) -> Option<Large> + Send + Sync + 'static,
    start: usize,
    on_close: impl Fn() + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let count = count.max(1);
    let showing = RwSignal::new(start);
    // (stored, so everything here is Copy: the page's portal may draw its children again)
    let (at, on_close) = (StoredValue::new(at), StoredValue::new(on_close));
    let close = move || on_close.get_value()();
    let step =
        move |by: isize| showing.update(|a| *a = (*a as isize + by).rem_euclid(count as isize) as usize);
    let shown = move || {
        let Large { url, video, alt } = at.with_value(|at| at(showing.get()))?;
        Some(move || {
            let src = url.get().unwrap_or_default();
            if video {
                view! { <video src=src controls=true autoplay=true r#loop=true playsinline=true on:click=|e| e.stop_propagation()></video> }.into_any()
            } else {
                view! { <img src=src alt=alt.clone() on:click=|e| e.stop_propagation()/> }
                    .into_any()
            }
        })
    };
    let dialog = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        if let Some(d) = dialog.get() {
            let _ = d.focus();
        }
    });
    view! {
        // (on the page itself: in the chat it would be held inside its run's box, content-visibility's)
        <Portal>
        <div class="lightbox" role="dialog" aria-modal="true" tabindex="-1" node_ref=dialog
            aria-label=say("inbox.picture", &[])
            on:click=move |_| close()
            on:keydown=move |e| match e.key().as_str() {
                "Escape" => close(),
                "ArrowRight" => step(1),
                "ArrowLeft" => step(-1),
                _ => {}
            }>
            {shown}
            {(count > 1).then(|| view! {
                <span class="lightbox-step prev" on:click=|e| e.stop_propagation()>
                    <IconButton icon="go-previous-symbolic" tip=say("browser.back", &[]) on_click=move || step(-1)/>
                </span>
                <span class="lightbox-step next" on:click=|e| e.stop_propagation()>
                    <IconButton icon="go-next-symbolic" tip=say("browser.forward", &[]) on_click=move || step(1)/>
                </span>
            })}
            <IconButton icon="window-close-symbolic" tip=say("common.close", &[]) class="lightbox-close" on_click=close/>
        </div>
        </Portal>
    }
}

/// The pictures a transcript carries (a tool's result's, or sent with a message), each opened large by a click among
/// them; `alt` names them.
#[component]
pub fn Pictures(pictures: Vec<ToolImage>, #[prop(into)] alt: String) -> impl IntoView {
    // (their URLs let go of with them: a long chat's pictures aren't held for the page's life)
    // (only kinds that are nothing but a picture: an SVG opened on its own would be a page of ours)
    let plain = |p: &&ToolImage| matches!(p.media_type.as_str(), "image/png" | "image/jpeg" | "image/gif" | "image/webp");
    let urls: Vec<Option<String>> = pictures.iter().filter(plain).map(|p| object_url(&p.media_type, [&p.data[..]])).collect();
    let made = urls.clone();
    on_cleanup(move || {
        for url in made.iter().flatten() {
            let _ = web_sys::Url::revoke_object_url(url);
        }
    });
    let large = RwSignal::new(None::<usize>);
    let label = if alt.is_empty() { say("inbox.picture", &[]) } else { alt };
    let buttons = urls.iter().enumerate().filter_map(|(n, url)| {
        let (src, label) = (url.clone()?, label.clone());
        Some(view! {
            <button type="button" class="picture-button" title=label.clone() aria-label=label on:click=move |_| large.set(Some(n))>
                <img src=src alt=""/>
            </button>
        })
    }).collect_view();
    view! {
        {buttons}
        {move || large.get().map(|start| {
            let (urls, label) = (urls.clone(), label.clone());
            let count = urls.len();
            let at = move |n: usize| Some(Large { url: Signal::stored(urls.get(n)?.clone()), video: false, alt: label.clone() });
            view! { <Lightbox count=count at=at start=start on_close=move || large.set(None)/> }
        })}
    }
}

/// A picture's bytes as an object URL the page can show.
fn object_url(mime: &str, bytes: impl IntoIterator<Item: AsRef<[u8]>>) -> Option<String> {
    let parts: js_sys::Array = bytes.into_iter().map(|part| js_sys::Uint8Array::from(part.as_ref())).collect();
    let options = web_sys::BlobPropertyBag::new();
    options.set_type(mime);
    let blob = web_sys::Blob::new_with_u8_array_sequence_and_options(&parts, &options).ok()?;
    web_sys::Url::create_object_url_with_blob(&blob).ok()
}
