//! The Processes page (schema/ui/Processes.panel.json): the open chat's background processes, newest first; each its
//! status, what it is (Claude's words, else its command's first line as code), Stop while it runs, and its command and
//! the end of its output opening under its line, or filling the page.

use std::time::Duration;

use client_core::{
    copy::say,
    rt,
    side_panel::{BackTo, rows::{Mark, Row}},
};
use leptos::{prelude::*, task::spawn_local};

use super::{
    panel,
    rows::{FoldedList, StatusMark, row_of},
    stack::Stack,
};
use crate::{
    codebox::{code_box, coloured},
    widgets::IconButton,
};

/// How often what runs has its output read again.
const POLL: Duration = Duration::from_secs(1);

#[component]
pub fn Processes() -> impl IntoView {
    let lists = panel().lists;
    let polling = rt::spawn(async move {
        loop {
            lists.read_outputs().await;
            rt::sleep(POLL).await;
        }
    });
    on_cleanup(move || drop(polling));
    let rows = lists.processes();
    let open = Memo::new(move |_| lists.read(|chat, _| chat.and_then(|c| c.proc_shown.clone())));
    let finished = Memo::new(move |_| lists.read(|chat, _| chat.is_some_and(|c| c.procs_finished)));
    view! {
        <Stack open=open page=move |id| view! { <ProcessPage id=id.clone() row=row_of(rows, &id)/> }.into_any()>
            <FoldedList rows=rows empty=say("side_panel.no_processes", &[]) finished_open=finished
                on_finished=move || lists.change(|chat, _| chat.procs_finished = !chat.procs_finished)
                row=move |id| view! { <Process id=id.clone() row=row_of(rows, &id)/> }.into_any()/>
        </Stack>
    }
}

/// What it is: Claude's words, or its command's first line as code.
fn title(row: Memo<Option<Row>>) -> impl IntoView {
    let said = Memo::new(move |_| row.with(|r| r.as_ref().map(|r| (r.title.clone(), r.code)).unwrap_or_default()));
    move || match said.get() {
        (title, true) => view! { <code>{coloured(&title, "bash")}</code> }.into_any(),
        (title, false) => title.into_any(),
    }
}

fn line(row: Memo<Option<Row>>) -> Memo<String> {
    Memo::new(move |_| row.with(|r| r.as_ref().map(|r| r.line.clone()).unwrap_or_default()))
}

fn mark(row: Memo<Option<Row>>) -> Memo<Mark> {
    Memo::new(move |_| row.with(|r| r.as_ref().map_or(Mark::Interrupted, |r| r.mark)))
}

/// Stop, while it runs.
#[component]
fn Stop(id: String, mark: Memo<Mark>) -> impl IntoView {
    let lists = panel().lists;
    let id = StoredValue::new(id);
    view! {
        <Show when=move || mark.get() == Mark::Running>
            <IconButton icon="media-playback-stop-symbolic" tip=say("side_panel.stop_process", &[]) on_click=move || lists.stop(id.get_value())/>
        </Show>
    }
}

#[component]
fn Process(id: String, row: Memo<Option<Row>>) -> impl IntoView {
    let lists = panel().lists;
    let is_open = {
        let id = id.clone();
        Memo::new(move |_| lists.read(|chat, _| chat.is_some_and(|c| c.procs_open.contains(&id))))
    };
    let (line, mark) = (line(row), mark(row));
    let kept = StoredValue::new(id.clone());
    let toggle = move || lists.change(|chat, _| kept.with_value(|id| chat.toggle_process(id)));
    let fill = move || lists.change(|chat, _| chat.proc_shown = Some(kept.get_value()));
    view! {
        <li class="panel-row" data-row=id class:finished=move || mark.get() != Mark::Running>
            <div class="panel-line">
                <StatusMark mark=mark/>
                <div class="panel-words">
                    <button type="button" class="row-press" aria-expanded=move || is_open.get().to_string() on:click=move |_| toggle()>{title(row)}</button>
                    <Show when=move || !line.with(String::is_empty)><span class="panel-sub">{move || line.get()}</span></Show>
                </div>
                <span class="panel-buttons">
                    <Stop id=kept.get_value() mark=mark/>
                    <IconButton icon=Signal::derive(move || if is_open.get() { "list-remove-symbolic" } else { "pan-down-symbolic" }.to_owned())
                        tip=Signal::derive(move || say(if is_open.get() { "side_panel.hide_output" } else { "side_panel.show_output" }, &[]))
                        on_click=toggle/>
                    <IconButton icon="window-maximize-symbolic" tip=say("side_panel.open_process", &[]) on_click=fill/>
                </span>
            </div>
            <Show when=move || is_open.get()><Wrote id=kept.get_value()/></Show>
        </li>
    }
}

/// Its command, whole, over the end of what it wrote.
#[component]
fn Wrote(id: String) -> impl IntoView {
    let lists = panel().lists;
    // (one just listed is read at once, not at the next poll)
    spawn_local(lists.read_outputs());
    let said = Memo::new(move |_| {
        lists.read(|chat, _| {
            let command = chat.and_then(|c| Some(c.work.command(c.work.task(&id)?))).unwrap_or_default();
            let output = chat.and_then(|c| c.outputs.get(&id).cloned()).filter(|o| !o.is_empty());
            (command, output.unwrap_or_else(|| say("side_panel.no_output_yet", &[])))
        })
    });
    let command = Memo::new(move |_| said.with(|s| s.0.clone()));
    let output = Memo::new(move |_| said.with(|s| s.1.clone()));
    view! {
        <div class="process-body">
            {move || Some(command.get()).filter(|c| !c.is_empty()).map(|c| code_box("bash", c, false))}
            {move || code_box("", output.get(), false)}
        </div>
    }
}

#[component]
fn ProcessPage(id: String, row: Memo<Option<Row>>) -> impl IntoView {
    let lists = panel().lists;
    let (line, mark) = (line(row), mark(row));
    view! {
        <header class="page-head">
            <StatusMark mark=mark/>
            <div class="panel-words">
                <h2 class="page-title">{title(row)}</h2>
                <Show when=move || !line.with(String::is_empty)><span class="panel-sub">{move || line.get()}</span></Show>
            </div>
            <Stop id=id.clone() mark=mark/>
            <span class="page-back"><IconButton icon="go-previous-symbolic" tip=BackTo::Processes.tip() on_click=move || lists.change(|chat, _| chat.proc_shown = None)/></span>
        </header>
        <div class="page-body"><Wrote id=id/></div>
    }
}
