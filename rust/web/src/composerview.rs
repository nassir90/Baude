//! The box a message is written in, one for every box: a chat's, an Inbox ask's, and a
//! chat's reply to its own ask. Ctrl+Enter (⌘Enter on a Mac) sends and Enter starts a new line, a list's next item;
//! Tab and Shift+Tab move list items and code lines in or out (client-core's composer); images and PDFs are attached
//! with + or pasted, each a chip in a tray over the box, and go with what's sent.

use client_core::{composer, copy::say, inboxask::Attachment};
use leptos::{html, prelude::*, task::spawn_local};
use wasm_bindgen::JsCast;

use crate::widgets::{Icon, IconButton};

/// What a box sends: its words and what's attached, its own to see through (outgoing).
pub type OnSend = std::sync::Arc<dyn Fn(String, Vec<Attachment>) + Send + Sync>;

fn mac() -> bool {
    web_sys::window()
        .and_then(|w| w.navigator().platform().ok())
        .is_some_and(|platform| platform.starts_with("Mac"))
}

/// The text's character position for a UTF-16 one (what a textarea's selection counts in).
fn to_chars(text: &str, utf16: u32) -> usize {
    let mut units = 0;
    for (n, c) in text.chars().enumerate() {
        if units >= utf16 as usize {
            return n;
        }
        units += c.len_utf16();
    }
    text.chars().count()
}

fn to_utf16(text: &str, chars: usize) -> u32 {
    text.chars().take(chars).map(char::len_utf16).sum::<usize>() as u32
}

#[component]
pub fn Composer(
    /// Its name for screen readers.
    label: String,
    /// The send button's tooltip.
    send_tip: String,
    send: OnSend,
    /// Whose draft it is, kept by its host (a chat's, an ask's); none: the box's own.
    draft: Option<crate::boxdraft::Whose>,
) -> impl IntoView {
    let text = RwSignal::new(String::new());
    let kept = StoredValue::new_local(crate::boxdraft::HostDraft::open(draft.clone(), text));
    let attached = RwSignal::new(Vec::<Attachment>::new());
    let note = RwSignal::new(None::<String>);
    let area = NodeRef::<html::Textarea>::new();
    let picker = NodeRef::<html::Input>::new();
    let mac = mac();
    let go = {
        let send = send.clone();
        move || {
            let words = text.get_untracked();
            let files = attached.get_untracked();
            if words.trim().is_empty() && files.is_empty() {
                return;
            }
            text.set(String::new());
            kept.with_value(|k| k.typed(Some(&words)));
            attached.set(Vec::new());
            note.set(None);
            send(words, files);
        }
    };
    // (refused, or cancelled: back here, before what's written since)
    if let Some(whose) = draft {
        let outgoing = crate::outgoing::outgoing();
        outgoing.shown(&whose, true);
        let left = whose.clone();
        on_cleanup(move || outgoing.shown(&left, false));
        Effect::new(move |_| {
            let back = outgoing.taken(&whose);
            if back.is_empty() { return; }
            let why = back.iter().rev().find_map(|b| b.why.clone());
            let (mut words, files): (Vec<_>, Vec<_>) = back.into_iter().map(|b| (b.words, b.files)).unzip();
            words.push(text.get_untracked());
            words.retain(|t| !t.trim().is_empty());
            text.set(words.join("\n\n"));
            kept.with_value(|k| k.typed(None));
            attached.update(|a| { a.splice(0..0, files.into_iter().flatten()); });
            note.set(why);
        });
    }
    // (a box edit put in: the text, and the caret where it goes)
    let put = move |new: String, caret: usize| {
        text.set(new.clone());
        kept.with_value(|k| k.typed(None));
        if let Some(area) = area.get_untracked() {
            area.set_value(&new);
            let at = to_utf16(&new, caret);
            let _ = area.set_selection_range(at, at);
        }
    };
    let on_key = {
        let go = go.clone();
        move |event: leptos::ev::KeyboardEvent| {
            if event.is_composing() {
                return;
            }
            let Some(area) = area.get_untracked() else {
                return;
            };
            let value = area.value();
            let start = to_chars(&value, area.selection_start().ok().flatten().unwrap_or(0));
            let end = to_chars(&value, area.selection_end().ok().flatten().unwrap_or(0));
            match event.key().as_str() {
                "Enter"
                    if if mac {
                        event.meta_key()
                    } else {
                        event.ctrl_key()
                    } =>
                {
                    event.prevent_default();
                    go();
                }
                "Enter" if !event.shift_key() && start == end => {
                    if let Some((new, caret)) = composer::continue_list(&value, start) {
                        event.prevent_default();
                        put(new, caret);
                    }
                }
                "Tab" => {
                    let (first, last) = (
                        composer::line_of(&value, start),
                        composer::line_of(&value, end),
                    );
                    if let Some(new) = composer::indent(
                        &value,
                        first,
                        last,
                        if event.shift_key() { -1 } else { 1 },
                    ) {
                        event.prevent_default();
                        // (the caret stays on its line, at its end of what moved)
                        let line_end = new
                            .split('\n')
                            .take(last + 1)
                            .map(|l| l.chars().count() + 1)
                            .sum::<usize>()
                            - 1;
                        put(new, line_end);
                    }
                }
                _ => {}
            }
        }
    };
    let take = move |files: web_sys::FileList| {
        for i in 0..files.length() {
            let Some(file) = files.get(i) else { continue };
            let (name, kind) = (file.name(), file.type_());
            if !Attachment::taken(&kind) {
                note.set(Some(say(
                    "inbox.bad_picture",
                    &[("name", name.clone().into())],
                )));
                continue;
            }
            if file.size() as usize > Attachment::BYTES {
                note.set(Some(say(
                    "inbox.too_big",
                    &[
                        ("name", name.clone().into()),
                        ("max", Attachment::BYTES.to_string().into()),
                    ],
                )));
                continue;
            }
            spawn_local(async move {
                let Ok(buffer) = wasm_bindgen_futures::JsFuture::from(file.array_buffer()).await
                else {
                    return;
                };
                let data = js_sys::Uint8Array::new(&buffer).to_vec();
                attached.update(|a| {
                    if a.len() < Attachment::MOST {
                        a.push(Attachment {
                            name,
                            media_type: kind,
                            data,
                        });
                    }
                });
            });
        }
    };
    let on_paste = move |event: leptos::ev::ClipboardEvent| {
        if let Some(files) = event
            .clipboard_data()
            .and_then(|d| d.files())
            .filter(|f| f.length() > 0)
        {
            event.prevent_default();
            take(files);
        }
    };
    let on_pick = move |event: leptos::ev::Event| {
        let input: web_sys::HtmlInputElement = event.target().expect("the picker").unchecked_into();
        if let Some(files) = input.files() {
            take(files);
        }
        input.set_value("");
    };
    view! {
        <p class="error composer-note" role="alert" hidden=move || note.with(Option::is_none)>{move || note.get()}</p>
        <div class="attachment-tray" hidden=move || attached.with(Vec::is_empty)>
            <For
                each=move || attached.get().into_iter().enumerate()
                key=|(i, a)| (*i, a.name.clone(), a.data.len())
                children=move |(i, a)| view! {
                    <span class="attachment-chip">
                        <Icon name=if a.media_type == "application/pdf" { "x-office-document-symbolic" } else { "image-x-generic-symbolic" }/>
                        <span class="row-title">{a.name.clone()}</span>
                        <IconButton icon="window-close-symbolic" tip=say("common.remove", &[])
                            on_click=move || attached.update(|all| { if i < all.len() { all.remove(i); } })/>
                    </span>
                }
            />
        </div>
        <form class="composer" on:submit={let go = go.clone(); move |e| { e.prevent_default(); go(); }}>
            <textarea rows="1" node_ref=area aria-label=label prop:value=text
                on:input=move |e| { text.set(event_target_value(&e)); kept.with_value(|k| k.typed(None)); } on:keydown=on_key on:paste=on_paste></textarea>
            <input type="file" node_ref=picker hidden multiple accept="image/png,image/jpeg,image/gif,image/webp,application/pdf"
                on:change=on_pick/>
            <IconButton icon="list-add-symbolic" tip=say("attachments.attach_tip", &[]) class="attach"
                on_click=move || { if let Some(p) = picker.get_untracked() { p.click(); } }/>
            <button type="submit" class="send" title=send_tip.clone() aria-label=send_tip>
                <Icon name="baude-return-symbolic"/>
            </button>
        </form>
    }
}
