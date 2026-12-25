//! The Subagents page (schema/ui/Subagents.panel.json): the open chat's subagents, newest first, each under the one
//! that started it; a row opens into its page, its own transcript in the same inset as the main chat's.

use client_core::{
    copy::say,
    side_panel::{
        BackTo,
        kept::AgentHead,
        rows::{Folded, Mark, Row, tree_lines},
    },
};
use leptos::{html, prelude::*};
use web_sys::Element;

use super::{
    panel,
    rows::{FoldedList, PageHead, StatusMark, row_of},
    stack::Stack,
};
use crate::{transcript::Blocks, widgets::Icon};

/// How near its start the transcript is scrolled for the page before to be read.
const NEAR: i32 = 800;

#[component]
pub fn Subagents() -> impl IntoView {
    let lists = panel().lists;
    let rows = lists.subagents();
    let open = Memo::new(move |_| lists.read(|chat, _| chat.and_then(|c| c.agent_shown.clone())));
    let finished = Memo::new(move |_| lists.read(|chat, _| chat.is_some_and(|c| c.agents_finished)));
    view! {
        <Stack open=open page=move |id| view! { <AgentTalk id=id/> }.into_any()>
            <FoldedList rows=rows empty=say("side_panel.no_subagents", &[]) finished_open=finished
                on_finished=move || lists.change(|chat, _| chat.agents_finished = !chat.agents_finished)
                row=move |id| view! { <Agent id=id.clone() row=row_of(rows, &id) rows=rows/> }.into_any()/>
        </Stack>
    }
}

/// Which of the lines from a nested row's starters go on down past it, a level each.
fn lines_past(rows: &Folded, id: &str) -> Vec<bool> {
    [&rows.live, &rows.done]
        .into_iter()
        .find_map(|list: &Vec<Row>| Some(tree_lines(list).swap_remove(list.iter().position(|r| r.id == id)?)))
        .unwrap_or_default()
}

#[component]
fn Agent(id: String, row: Memo<Option<Row>>, rows: Memo<Folded>) -> impl IntoView {
    let lists = panel().lists;
    let said = move |of: fn(&Row) -> String| Memo::new(move |_| row.with(|r| r.as_ref().map(of).unwrap_or_default()));
    let (title, line) = (said(|r| r.title.clone()), said(|r| r.line.clone()));
    let mark = Memo::new(move |_| row.with(|r| r.as_ref().map_or(Mark::Interrupted, |r| r.mark)));
    let past = {
        let id = id.clone();
        Memo::new(move |_| rows.with(|rows| lines_past(rows, &id)))
    };
    let kept = StoredValue::new(id.clone());
    view! {
        <li class="panel-row" data-row=id class:finished=move || mark.get() != Mark::Running>
            <div class="panel-line">
                {move || past.with(|past| (!past.is_empty()).then(|| {
                    let last = past.len() - 1;
                    view! {
                        <span class="tree-lines" aria-hidden="true">
                            {past.iter().enumerate().map(|(level, on)| view! { <i class:on=*on class:to=level == last></i> }).collect_view()}
                        </span>
                    }
                }))}
                <StatusMark mark=mark/>
                <div class="panel-words">
                    <button type="button" class="row-press" on:click=move |_| lists.change(|chat, _| chat.agent_shown = Some(kept.get_value()))>
                        {move || title.get()}
                    </button>
                    <Show when=move || !line.with(String::is_empty)><span class="panel-sub">{move || line.get()}</span></Show>
                </div>
                <span class="row-goes"><Icon name="go-next-symbolic"/></span>
            </div>
        </li>
    }
}

/// Its page: its row as its header, over what it's said and done.
#[component]
fn AgentTalk(id: String) -> impl IntoView {
    let lists = panel().lists;
    let now = lists.agent_head();
    // (as it was, while the page closes)
    let head = Memo::new(move |was: Option<&AgentHead>| {
        now.get().filter(|head| head.id == id).or_else(|| was.cloned()).unwrap_or_else(|| AgentHead {
            id: id.clone(),
            title: String::new(),
            info: String::new(),
            mark: Mark::Running,
        })
    });
    let inside = NodeRef::<html::Div>::new();
    let blocks = lists.talk();
    let look = move || {
        let scroller = inside.try_get_untracked().flatten().and_then(|el| el.query_selector(".chat-scroll").ok().flatten());
        if scroller.is_some_and(|el: Element| el.scroll_height() + el.scroll_top() - el.client_height() < NEAR) {
            lists.earlier();
        }
    };
    // (one page may not fill it)
    Effect::new(move |_| {
        if blocks.with(|b| !b.is_empty()) {
            request_animation_frame(look);
        }
    });
    view! {
        <PageHead mark=Signal::derive(move || head.with(|h| h.mark)) title=move || head.with(|h| h.title.clone())
            line=Signal::derive(move || head.with(|h| h.info.clone()))
            back=BackTo::Subagents on_back=move || lists.change(|chat, _| chat.agent_shown = None)/>
        <div class="page-body baude-inside agent-talk" node_ref=inside on:scroll:capture=move |_| look()>
            <Blocks blocks=blocks/>
        </div>
    }
}
