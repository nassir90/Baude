//! The pieces the panel's lists share, as the desktop's side_panel/lists.rs: a row (its status mark, its title over
//! its line, its buttons), Finished, and a page's one empty line.

use client_core::{
    copy::say,
    side_panel::rows::{Folded, Mark, Row},
};
use leptos::prelude::*;

use crate::widgets::Icon;

/// A row's status: a spinner while it runs, ✓ once done, a grey stop once interrupted, a red ✕ failed or killed.
#[component]
pub fn StatusMark(#[prop(into)] mark: Signal<Mark>) -> impl IntoView {
    move || match mark.get() {
        Mark::Running => view! { <span class="spinner" role="img" aria-label=say("signal.running", &[])></span> }.into_any(),
        Mark::Done => view! { <span class="row-mark done" role="img" aria-label=say("common.done", &[])><Icon name="object-select-symbolic"/></span> }.into_any(),
        Mark::Interrupted => view! { <span class="row-mark" role="img" aria-label=say("chat_notes.interrupted", &[])><Icon name="process-stop-symbolic"/></span> }.into_any(),
        Mark::Failed => view! { <span class="row-mark failed" role="img" aria-label=say("fixes.round_failed", &[])><Icon name="window-close-symbolic"/></span> }.into_any(),
    }
}

/// The row whose id is `id`, as it is now, wherever it is in its page (gone: as it last was).
pub fn row_of(rows: Memo<Folded>, id: &str) -> Memo<Option<Row>> {
    let id = id.to_owned();
    Memo::new(move |was: Option<&Option<Row>>| {
        rows.with(|f| f.live.iter().chain(&f.done).find(|r| r.id == id).cloned())
            .or_else(|| was.cloned().flatten())
    })
}

/// A list's rows in its card, then Finished, folded, with those finished a while ago; `empty` where there are none.
#[component]
pub fn FoldedList(
    rows: Memo<Folded>,
    empty: String,
    #[prop(into)] finished_open: Signal<bool>,
    on_finished: impl Fn() + Clone + Send + Sync + 'static,
    row: impl Fn(String) -> AnyView + Clone + Send + Sync + 'static,
) -> impl IntoView {
    let ids = move |of: fn(&Folded) -> &Vec<Row>| Memo::new(move |_| rows.with(|f| of(f).iter().map(|r| r.id.clone()).collect::<Vec<_>>()));
    let (live, done) = (ids(|f| &f.live), ids(|f| &f.done));
    let card = move |ids: Memo<Vec<String>>| {
        let row = row.clone();
        view! { <ul class="boxed-list panel-rows"><For each=move || ids.get() key=String::clone children=move |id| row(id)/></ul> }
    };
    let (live_card, done_card) = (card.clone(), card);
    view! {
        <Show when=move || live.with(Vec::is_empty) && done.with(Vec::is_empty)>
            <Empty text=empty.clone()/>
        </Show>
        <Show when=move || !live.with(Vec::is_empty)>{live_card(live)}</Show>
        <Show when=move || !done.with(Vec::is_empty)>
            <button type="button" class="flat finished-head" aria-expanded=move || finished_open.get().to_string()
                on:click={ let on_finished = on_finished.clone(); move |_| on_finished() }>
                {say("meta.finished", &[])}
                <span class="finished-arrow" class:open=move || finished_open.get()><Icon name="pan-end-symbolic"/></span>
            </button>
            <Show when=move || finished_open.get()>{done_card(done)}</Show>
        </Show>
    }
}

/// A page with nothing in it: its one line, in its list's card.
#[component]
pub fn Empty(text: String) -> impl IntoView {
    view! { <div class="boxed-list panel-empty">{text}</div> }
}
