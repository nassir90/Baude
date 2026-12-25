//! The Artifacts page (schema/ui/Artifacts.panel.json): every artifact published or linked in the open chat, newest
//! first: its icon, its title over its version once there's more than one, Open and Copy link; a click anywhere on it
//! opens it.

use std::time::Duration;

use client_core::{
    copy::say,
    side_panel::{Page, artifacts::Artifact},
};
use leptos::{prelude::*, task::spawn_local};

use super::{panel, rows::Empty};
use crate::widgets::{Icon, IconButton};

/// How long "Link copied" shows.
const TOLD: Duration = Duration::from_secs(2);

#[component]
pub fn Artifacts() -> impl IntoView {
    let lists = panel().lists;
    let all = Memo::new(move |_| lists.read(|chat, _| chat.map(|c| c.work.artifacts.list.clone()).unwrap_or_default()));
    let copied = RwSignal::new(0u32);
    let told = move || {
        copied.update(|n| *n += 1);
        let this = copied.get_untracked();
        set_timeout(move || if copied.try_get_untracked() == Some(this) { copied.set(0) }, TOLD);
    };
    view! {
        <div class="panel-stack">
            <div class="panel-list">
                <Show when=move || !all.with(Vec::is_empty) fallback=|| view! { <Empty text=say("side_panel.no_artifacts", &[])/> }>
                    <ul class="boxed-list panel-rows">
                        <For each=move || all.get() key=Artifact::clone children=move |artifact| view! { <ArtifactRow artifact=artifact on_copied=told/> }/>
                    </ul>
                </Show>
            </div>
            <div class="panel-toast" role="status">{move || (copied.get() > 0).then(|| view! { <span>{say("tabs.link_copied", &[])}</span> })}</div>
        </div>
    }
}

#[component]
fn ArtifactRow(artifact: Artifact, on_copied: impl Fn() + Copy + 'static) -> impl IntoView {
    let url = artifact.url.clone();
    let copy = move || {
        let Some(window) = web_sys::window() else { return };
        let written = window.navigator().clipboard().write_text(&url);
        spawn_local(async move {
            if wasm_bindgen_futures::JsFuture::from(written).await.is_ok() {
                on_copied();
            }
        });
    };
    let line = artifact.line();
    // (its title is its link, pressed anywhere on the row; Open, seen, is the same press)
    view! {
        <li class="panel-row">
            <div class="panel-line" title=artifact.tooltip()>
                <span class="artifact-icon"><Icon name=artifact.icon_name().unwrap_or(Page::Artifacts.icon())/></span>
                <div class="panel-words">
                    <a class="row-press" href=artifact.url.clone() target="_blank" rel="noopener noreferrer">{artifact.title()}</a>
                    {(!line.is_empty()).then(|| view! { <span class="panel-sub">{line}</span> })}
                </div>
                <span class="panel-buttons">
                    <a class="link-pill" href=artifact.url.clone() target="_blank" rel="noopener noreferrer" title=artifact.url.clone() tabindex="-1">{say("common.open", &[])}</a>
                    <IconButton icon="edit-copy-symbolic" tip=say("artifacts.copy_link", &[]) on_click=copy/>
                </span>
            </div>
        </li>
    }
}
