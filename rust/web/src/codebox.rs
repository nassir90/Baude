//! Code as the chat shows it: a shaded box, coloured by token (client-core's code::tokens, in the page's own
//! `--syntax-*` colours, so light and dark are the stylesheet's), a Read's line numbers dim, an edit's lines on red and
//! green, Copy in its corner. As tall as its text up to a cap, then scrolled.

use std::{cell::RefCell, hash::{DefaultHasher, Hash, Hasher}, ops::Range, time::Duration};

use client_core::{
    copy::say,
    side_panel::code::tokens,
    tool_view::{Hunk, MOST_COLOURED, read_pieces},
};
use leptos::{html::Div, prelude::*};
use send_wrapper::SendWrapper;
use wasm_bindgen::{JsCast, prelude::Closure};

use crate::widgets::IconButton;

/// What a piece of code is: a syntax token's name, or None for a line's number.
type Piece = (Range<usize>, Option<&'static str>);

/// How long a reply's code must have been the same to be coloured, and how many of those last coloured are kept so.
const STILL: Duration = Duration::from_millis(150);
const KEPT: usize = 64;

thread_local! {
    /// A reply's code coloured lately, by its language and text.
    static COLOURED: RefCell<Vec<(u64, Vec<Piece>)>> = const { RefCell::new(Vec::new()) };
}

fn hash(language: &str, text: &str) -> u64 {
    let mut hasher = DefaultHasher::new();
    (language, text).hash(&mut hasher);
    hasher.finish()
}

/// A block of code in a language ("" none), its language named beside Copy where `named`.
pub fn code_box(language: &str, code: String, named: bool) -> impl IntoView + use<> {
    let shown = code.trim_end().to_owned();
    let (text, lang) = (shown.clone(), language.to_owned());
    let pieces = move || {
        if lang.is_empty() || text.len() > MOST_COLOURED {
            return Vec::new();
        }
        tokens(&text, &lang).into_iter().map(|(a, b, token)| (a..b, Some(token))).collect()
    };
    let language_of = language.to_owned();
    let label = (named && !language.is_empty()).then(|| language.to_owned());
    // (what's copied is the code as it was written, its last line's break too)
    framed(label, code, move |seen| {
        // (a reply's is made again with each piece of it that streams in: one coloured already is so at once, and one
        // still growing is left plain till it's still)
        let key = named.then(|| hash(&language_of, &shown));
        let known = key.and_then(|key| COLOURED.with_borrow(|c| c.iter().find(|(k, _)| *k == key).map(|(_, p)| p.clone())));
        let done = RwSignal::new(known);
        if done.with_untracked(Option::is_none) {
            Effect::new(move |_| {
                if !seen.get() || done.with_untracked(Option::is_some) { return; }
                let pieces = pieces.clone();
                let colour = move || {
                    let made = pieces();
                    if let Some(key) = key {
                        COLOURED.with_borrow_mut(|c| { c.truncate(KEPT - 1); c.insert(0, (key, made.clone())); });
                    }
                    let _ = done.try_set(Some(made));
                };
                if key.is_none() { return colour(); }
                if let Ok(wait) = set_timeout_with_handle(colour, STILL) {
                    on_cleanup(move || wait.clear());
                }
            });
        }
        (move || done.with(|p| spans(&shown, p.as_deref().unwrap_or_default()))).into_any()
    })
}

/// A Read's output: its numbers a dim gutter, its code in its file's colours.
pub fn read_box(language: &str, text: String) -> impl IntoView + use<> {
    let (shown, numbers) = read_pieces(&text, "", |_, _| Vec::<(usize, usize, &'static str)>::new());
    let (whole, lang) = (text.clone(), language.to_owned());
    let pieces = move || read_pieces(&whole, &lang, tokens).1;
    framed(None, text, move |seen| {
        // (its numbers are dim before the colours come too)
        (move || if seen.get() { spans(&shown, &pieces()) } else { spans(&shown, &numbers) }).into_any()
    })
}

/// An edit's hunk: the lines it took out on red, then those it put in on green; Copy copies what it put in, whole.
pub fn diff_box(language: &str, hunk: Hunk) -> impl IntoView + use<> {
    let (copied, lang) = (hunk.put_in(), language.to_owned());
    framed(None, copied, move |seen| {
        view! {
            {move || {
                let colours = if seen.get() { hunk.line_tokens(&lang) } else { Vec::new() };
                hunk.rows().enumerate().map(|(n, (mark, line, put_in))| {
                    let pieces: Vec<Piece> = colours.get(n).into_iter().flatten().map(|&(a, b, token)| (a..b, Some(token))).collect();
                    let class = match put_in {
                        Some(true) => "diff-line added",
                        Some(false) => "diff-line removed",
                        None => "diff-line dim-label",
                    };
                    // (its mark isn't part of the code: left out of a selection's copy)
                    view! { <span class=class><span class="diff-mark">{mark}</span>{spans(&line, &pieces)}"\n"</span> }
                }).collect_view()
            }}
        }
        .into_any()
    })
}

/// Code on a line of its own, in its language's colours, with no box.
pub fn coloured(text: &str, language: &str) -> Vec<AnyView> {
    let pieces: Vec<Piece> = tokens(text, language).into_iter().map(|(a, b, token)| (a..b, Some(token))).collect();
    spans(text, &pieces)
}

fn spans(text: &str, pieces: &[Piece]) -> Vec<AnyView> {
    let mut out = Vec::with_capacity(pieces.len() * 2 + 1);
    let mut at = 0;
    for (range, token) in pieces {
        let (Some(before), Some(piece)) = (text.get(at..range.start), text.get(range.clone())) else { continue };
        if !before.is_empty() {
            out.push(before.to_owned().into_any());
        }
        out.push(match token {
            Some(token) => view! { <span class="syntax" style:--token=format!("var(--syntax-{token})")>{piece.to_owned()}</span> }.into_any(),
            None => view! { <span class="line-number">{piece.to_owned()}</span> }.into_any(),
        });
        at = range.end;
    }
    if at < text.len() {
        out.push(text[at..].to_owned().into_any());
    }
    out
}

/// The box code's drawn in, given whether it has been in view yet: Copy (copying `copied`) in its corner, its language
/// before it if it's to be named.
fn framed(language: Option<String>, copied: String, inner: impl FnOnce(Signal<bool>) -> AnyView) -> impl IntoView {
    let wrap = NodeRef::<Div>::new();
    let copy = move || {
        if let Some(window) = web_sys::window() {
            let written = window.navigator().clipboard().write_text(&copied);
            // (refused when the page isn't focused: nothing to say, as on the desktop)
            leptos::task::spawn_local(async move {
                let _ = wasm_bindgen_futures::JsFuture::from(written).await;
            });
        }
    };
    let inner = inner(seen(wrap));
    view! {
        <div class="code-wrap" node_ref=wrap tabindex="0">
            <div class="code-tools">
                {language.map(|language| view! { <span class="code-language" aria-hidden="true">{language}</span> })}
                <IconButton icon="edit-copy-symbolic" tip=say("common.copy", &[]) on_click=copy/>
            </div>
            <pre class="code-block"><code>{inner}</code></pre>
        </div>
    }
}

/// Whether what `node` holds has come near the view yet. A long chat's code is all built as it opens: colouring it
/// waits till it's looked at.
fn seen(node: NodeRef<Div>) -> Signal<bool> {
    let seen = RwSignal::new(false);
    Effect::new(move |_| {
        let Some(element) = node.get().filter(|_| !seen.get_untracked()) else { return };
        let told = Closure::<dyn Fn(js_sys::Array, web_sys::IntersectionObserver)>::new(move |entries: js_sys::Array, observer: web_sys::IntersectionObserver| {
            let near = |entry: wasm_bindgen::JsValue| entry.unchecked_into::<web_sys::IntersectionObserverEntry>().is_intersecting();
            if entries.iter().any(near) {
                // (once: seen again, it isn't coloured again)
                observer.disconnect();
                seen.set(true);
            }
        });
        let options = web_sys::IntersectionObserverInit::new();
        // (a margin counts only round the box it scrolls in)
        options.set_root(element.closest(".chat-scroll, .ask-scroll, .inbox-list").ok().flatten().as_ref());
        options.set_root_margin("400px");
        let Ok(observer) = web_sys::IntersectionObserver::new_with_options(told.as_ref().unchecked_ref(), &options) else {
            seen.set(true);
            return;
        };
        observer.observe(&element);
        // (watched till it's been seen, or it's gone; what's told is kept as long)
        let watching = SendWrapper::new(std::cell::RefCell::new(Some((observer, told))));
        let stop = move || {
            if let Some((observer, told)) = watching.borrow_mut().take() {
                observer.disconnect();
                drop(told);
            }
        };
        on_cleanup(stop);
    });
    seen.into()
}
