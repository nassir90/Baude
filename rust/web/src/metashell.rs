//! The Meta shell (Ctrl+/): Meta's box along the window's foot, over whatever's shown, to ask it something from there. It's
//! the conversation Meta's page has: while it works, what was asked in grey with a thin bar over it; then its forms, or
//! its last reply.

use client_core::{copy::say, history::ChatBlock, state::MainPage};
use leptos::{ev, prelude::*};

use crate::{
    app::shell,
    markdownview::Markdown,
    meta::{Meta, meta},
    metaforms::PinnedForms,
    metaview::{BOX, MetaBox, focus},
    widgets::IconButton,
};

const SHELL_BOX: &str = ".meta-shell .composer textarea";

impl Meta {
    pub fn open_page(&self) {
        let view = self.shell().view;
        if view.with_untracked(|v| v.page != Some(MainPage::Meta)) {
            self.back.set_value(document().active_element());
            view.update(|v| v.page = Some(MainPage::Meta));
        }
        focus(BOX);
    }

    /// Its page closed: what was there before it, the keys, if they were in Meta, back where they were.
    pub fn close_page(&self) {
        use wasm_bindgen::JsCast;
        let within = document().active_element().is_some_and(|on| on.closest(".meta-page").ok().flatten().is_some());
        self.shell().view.update(|v| v.page = None);
        let back = self.back.try_update_value(Option::take).flatten().and_then(|on| on.dyn_into::<web_sys::HtmlElement>().ok());
        if within {
            // (what had them drawn again since: the chat's box)
            match back.filter(|on| on.is_connected()) {
                Some(on) => drop(on.focus()),
                None => focus(".chat-pane .composer textarea"),
            }
        }
    }

    /// Ctrl+/: the shell brought up, or put away.
    pub fn toggle_shell(&self) {
        if self.shell().view.with_untracked(|v| v.page == Some(MainPage::Meta)) {
            return focus(BOX);
        }
        let open = !self.shell_open.get_untracked();
        self.shell_open.set(open);
        focus(if open { SHELL_BOX } else { ".chat-pane .composer textarea" });
    }
}

/// Ctrl+M and Ctrl+/ (⌘ too for the shell, as on the desktop; ⌘M is the Mac's own) from anywhere in the window.
pub fn keys(meta: Meta) {
    let heard = window_event_listener(ev::keydown, move |e| {
        if e.default_prevented() || e.is_composing() || e.alt_key() {
            return;
        }
        // (a dialog has the keys while it's up)
        if document().query_selector("dialog[open]").ok().flatten().is_some() {
            return;
        }
        let (ctrl, command) = (e.ctrl_key(), e.meta_key());
        match e.key().as_str() {
            "m" | "M" if ctrl && !command && !e.shift_key() => {
                e.prevent_default();
                if e.repeat() {
                } else if meta.shell().view.with_untracked(|v| v.page == Some(MainPage::Meta)) {
                    meta.close_page();
                } else {
                    meta.open_page();
                }
            }
            "/" if ctrl || command => {
                e.prevent_default();
                if !e.repeat() {
                    meta.toggle_shell();
                }
            }
            "Escape" if meta.shell_open.get_untracked() => {
                e.prevent_default();
                meta.toggle_shell();
            }
            _ => {}
        }
    });
    on_cleanup(move || heard.remove());
}

#[component]
pub fn MetaShell() -> impl IntoView {
    let (meta, view) = (meta(), shell().view);
    let shown = Memo::new(move |_| meta.shell_open.get() && view.with(|v| v.page != Some(MainPage::Meta)));
    view! {
        <Show when=move || shown.get()>
            <Line/>
        </Show>
    }
}

#[component]
fn Line() -> impl IntoView {
    let meta = meta();
    let asked = Memo::new(move |_| meta.asked_now());
    let working = Memo::new(move |_| asked.with(Option::is_some));
    let forms = Memo::new(move |_| meta.forms.with(|f| f.iter().any(|f| f.over.is_none())));
    let reply = Memo::new(move |_| meta.blocks.with(|b| b.iter().rev().find_map(|b| match b.as_ref() {
        ChatBlock::Reply(text) => Some(text.clone()),
        _ => None,
    })));
    let more = RwSignal::new(false);
    // (a new reply three lines again)
    Effect::new(move |_| { reply.track(); more.set(false) });
    // (its turn over: the box is back, and the keys in it, unless they've gone elsewhere since)
    Effect::new(move |was: Option<bool>| {
        let now = working.get();
        let nowhere = document().active_element().is_none_or(|on| on.tag_name() == "BODY");
        if was == Some(true) && !now && nowhere {
            focus(SHELL_BOX);
        }
        now
    });
    let echo = move || reply.get().filter(|_| !working.get() && !forms.get()).map(|text| {
        let long = text.lines().count() > 3 || text.chars().count() > 280;
        view! {
            <div class="shell-echo">
                <div class="shell-reply" class:whole=more role="status"><Markdown source=text/></div>
                {long.then(|| view! {
                    <button type="button" class="link-button dim-label caption" aria-expanded=move || more.get().to_string() on:click=move |_| more.update(|m| *m = !*m)>
                        {move || say(if more.get() { "inbox.show_less" } else { "git.show_more" }, &[])}
                    </button>
                })}
            </div>
        }
    });
    let asks = move || meta.chat.get().map(|_| view! { <crate::transcript::Asks chat=meta.chat/> });
    view! {
        <section class="meta-shell" aria-label=say("meta_settings.title", &[]) aria-busy=move || working.get().to_string()>
            <Show when=move || working.get()><div class="shell-progress" role="progressbar" aria-label=say("common.working", &[])></div></Show>
            <div class="shell-forms">
                {asks}
                <PinnedForms/>
            </div>
            {echo}
            <p class="error caption" role="alert" hidden=move || meta.note.with(Option::is_none)>{move || meta.note.get()}</p>
            <Show when=move || working.get() fallback=|| view! { <MetaBox/> }>
                <div class="shell-asked">
                    <span class="shell-name">{say("meta_settings.title", &[])}</span>
                    <span class="row-title dim-label">{move || asked.get()}</span>
                    <IconButton icon="media-playback-stop-symbolic" tip=say("composer.stop", &[]) class="shell-stop" on_click=move || meta.stop()/>
                </div>
            </Show>
        </section>
    }
}
