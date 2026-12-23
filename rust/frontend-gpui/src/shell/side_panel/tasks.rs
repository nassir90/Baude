//! The Tasks page (schema/ui/Tasks.panel.json, taskspage.TasksPage): the open Bot's tasks and the scripts it ran once,
//! a task's page, a run's, and their dialogs (drawn over the window as an Adw.AlertDialog is). What it reads, sends
//! and says is client_core::side_panel::tasks's.

use std::{collections::BTreeMap, rc::Rc, time::Duration};

use client_core::{
    copy::say,
    desktop::{Dot, chat_title},
    side_panel::{
        memory::working,
        tasks::{
            self as core, Ask, Binding, FormValue, NewTrigger, Run, Shown, Task, TaskChange,
            TasksView,
        },
    },
    state::HostItem,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, Task as GTask, Window,
    anchored, deferred, div, point, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme, Selectable, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{Input, InputEvent, InputState},
    switch::Switch,
    text::TextView,
};

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, column, flat, icon, row},
    },
    lists, widgets,
};

/// A dialog open over the window.
enum Dialog {
    Change(Task, Entity<InputState>),
    Delete(Task),
    Run(Task, Vec<FormValue>, Vec<Option<Entity<InputState>>>),
    Trigger(Box<TriggerForm>),
    Inputs(Task, Vec<InputRow>),
    Bind(Box<BindForm>),
}

struct TriggerForm {
    task: Task,
    push: bool,
    at_time: bool,
    amount: Entity<InputState>,
    hours: bool,
    at: Entity<InputState>,
    days: [bool; 7],
    repo: Entity<InputState>,
    branch: Entity<InputState>,
    /// Each input's payload key (0: nothing).
    fills: Vec<usize>,
}

struct InputRow {
    name: Entity<InputState>,
    kind: usize,
    choices: Entity<InputState>,
    default: Entity<InputState>,
}

struct BindForm {
    task: Task,
    var: core::Variable,
    entry: Entity<InputState>,
    picked: Option<Binding>,
    efforts: Vec<String>,
    effort: usize,
}

/// What the page keeps while another is shown.
#[derive(Default)]
pub struct State {
    view: TasksView,
    busy: bool,
    wrap: Option<bool>,
    dialog: Option<Dialog>,
    /// A drop-down open in the dialog: its key.
    menu: Option<String>,
    ticker: Option<GTask<()>>,
    scene: Option<Vec<String>>,
    /// Finished folded (its header clicked).
    finished_folded: bool,
}

fn send(shell: &mut Shell, asks: Vec<Ask>, cx: &mut Context<Shell>) {
    for ask in asks {
        let client = shell.network.client(&ask.host);
        let request = ask.request;
        let token = ask.token;
        let task = shell.runtime.spawn(async move {
            let Some(client) = client else {
                return core::TaskReply::Error("the server isn't there".into());
            };
            tokio::time::timeout(Duration::from_secs(60), request.send(&client))
                .await
                .unwrap_or_else(|_| core::TaskReply::Error("the server didn't answer".into()))
        });
        cx.spawn(async move |this, cx| {
            let reply = task
                .await
                .unwrap_or_else(|e| core::TaskReply::Error(e.to_string()));
            let _ = this.update(cx, |shell, cx| {
                let asks = shell.side.tasks.view.took(token, reply);
                send(shell, asks, cx);
                cx.notify();
            });
        })
        .detach();
    }
}

fn status_icon(status: Option<&str>, theme: &gpui_kit::Theme) -> AnyElement {
    let Some(status) = status else {
        return div().w(px(16.)).into_any_element();
    };
    match core::status_icon(status) {
        None => gpui_kit::spinner::Spinner::new()
            .small()
            .into_any_element(),
        Some((name, class)) => {
            let color = match class {
                Some("success") => theme.success,
                Some("error") => theme.danger,
                Some("warning") => theme.warning,
                _ => theme.foreground,
            };
            let path: &'static str = Box::leak(
                if name.starts_with("baude-") {
                    format!("baude/{name}.svg")
                } else {
                    format!("adwaita/{name}.svg")
                }
                .into_boxed_str(),
            );
            let said = core::status_said(status);
            div()
                .id(SharedString::from(format!("status:{status}")))
                .tooltip(move |window, cx| {
                    gpui_kit::tooltip::Tooltip::new(said.clone()).build(window, cx)
                })
                .child(icon(path).text_color(color))
                .into_any_element()
        }
    }
}

fn kind_icon_path(kind: &str) -> Option<&'static str> {
    match core::kind_icon(kind)? {
        "alarm-symbolic" => Some("adwaita/alarm-symbolic.svg"),
        _ if crate::assets::icon("adwaita/vcs-branch-symbolic.svg").is_some() => {
            Some("adwaita/vcs-branch-symbolic.svg")
        }
        _ => Some("adwaita/media-playlist-shuffle-symbolic.svg"),
    }
}

/// A row of a boxed list: a navigation row's height in a task's groups (36px: P500), a list row's elsewhere.
fn list_row(id: SharedString, dense: bool) -> gpui::Stateful<gpui::Div> {
    row()
        .id(id)
        .min_h(px(if dense { 36. } else { 50. }))
        .px(px(12.))
        .gap(px(8.))
}

fn sep(theme: &gpui_kit::Theme) -> impl IntoElement {
    div().h(px(1.)).bg(theme.border)
}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    // (what's open, read: the list once the chat's a Bot's, again as its turn ends)
    let item = shell.view.selected_chat.clone();
    let chat = shell.current().cloned();
    let bot = chat
        .as_ref()
        .and_then(|c| c.bot.clone().flatten())
        .map(|b| b.name);
    let target = match (&item, bot.is_some()) {
        (Some(item), true) => Some((item.host.clone(), item.id.clone())),
        _ => None,
    };
    let busy = chat.as_ref().is_some_and(working);
    if shell.side.tasks.wrap.is_none() {
        shell.side.tasks.wrap = Some(
            shell
                .side
                .frame
                .settings
                .as_ref()
                .and_then(|s| s.current().task_log_wrap)
                != Some(false),
        );
    }
    if shell.side.tasks.scene.is_none() {
        shell.side.tasks.scene = Some(
            shell
                .side
                .scene
                .iter()
                .filter(|a| {
                    ["task:", "run:", "bind:", "dialog:", "open-started:"]
                        .iter()
                        .any(|p| a.starts_with(p))
                })
                .cloned()
                .collect(),
        );
    }
    // (the tasks-sample scene: a Bot's Tasks page with scripts run once, finished and going, each its line and the chat
    // that ran it (C-706), none of what's really run; nothing asked of a host)
    let sample = shell.side.scene.iter().any(|s| s == "tasks-sample");
    if sample && shell.side.tasks.view.inline.is_empty() {
        shell.side.tasks.view.inline = sample_runs(item.as_ref().map(|i| i.id.clone()));
    }
    let state = &mut shell.side.tasks;
    let asks = if sample {
        Vec::new()
    } else if state.view.target() != target.as_ref() {
        state.view.show(target, bot)
    } else if state.busy && !busy {
        state.view.refresh()
    } else {
        Vec::new()
    };
    state.busy = busy;
    if state.ticker.is_none() {
        state.ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let gone = this
                    .update(cx, |shell, cx| {
                        if shell.view.side_panel_open
                            && shell.side.page == client_core::side_panel::Page::Tasks
                        {
                            let now = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0., |d| d.as_secs_f64());
                            let asks = shell.side.tasks.view.tick(now);
                            send(shell, asks, cx);
                        }
                    })
                    .is_err();
                if gone {
                    break;
                }
            }
        }));
    }
    send(shell, asks, cx);
    act_scene(shell, window, cx);
    let body = match shell.side.tasks.view.shown {
        Shown::List => list(shell, skin, metrics, cx),
        Shown::Task => task_page(shell, skin, metrics, cx),
        Shown::Run => run_page(shell, skin, metrics, window, cx),
    };
    // (what couldn't be done, plainly; what the host said, raw, in its tooltip)
    let said = shell.side.tasks.view.said.clone().map(|(line, why)| {
        div()
            .id("tasks-said")
            .px(px(10.))
            .py(px(6.))
            .text_color(theme.muted_foreground)
            .child(line)
            .when_some(why, |el, why| el.tooltip(move |w, cx| gpui_kit::tooltip::Tooltip::new(why.clone()).build(w, cx)))
    });
    let dialog = dialog(shell, window, cx);
    column()
        .size_full()
        .child(column().flex_1().min_h_0().child(body))
        .children(said)
        .children(dialog)
        .into_any_element()
}

/// What the scenes ask, once the data it needs is in.
fn act_scene(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(ask) = shell
        .side
        .tasks
        .scene
        .as_ref()
        .and_then(|s| s.first().cloned())
    else {
        return;
    };
    if let Some(n) = ask.strip_prefix("open-started:") {
        // (the run's Nth Started row clicked, once it lists the chats it started: that chat opened)
        let listed: Vec<String> = shell
            .side
            .tasks
            .view
            .run
            .clone()
            .and_then(|r| r.chats)
            .unwrap_or_default()
            .into_iter()
            .filter(|c| chat_of(shell, c).is_some())
            .collect();
        let host = shell.side.tasks.view.target().map(|t| t.0.clone());
        if let (Some(id), Some(host)) = (listed.get(n.parse::<usize>().unwrap_or(0)).cloned(), host)
        {
            shell.side.tasks.scene.as_mut().unwrap().remove(0);
            shell.open_chat(HostItem { host, id }, window, cx);
        }
        return;
    }
    let v = &mut shell.side.tasks.view;
    let (ok, asks) = if let Some(name) = ask.strip_prefix("task:") {
        match v
            .tasks
            .iter()
            .find(|t| t.name == name)
            .map(|t| t.id.clone())
        {
            Some(id) => (true, v.open_task(&id)),
            None => (false, Vec::new()),
        }
    } else if let Some(name) = ask.strip_prefix("run:") {
        let run = v
            .tasks
            .iter()
            .find(|t| t.name == name)
            .and_then(|t| t.last.clone())
            .or_else(|| {
                v.inline
                    .iter()
                    .find(|r| r.name.as_deref() == Some(name))
                    .cloned()
            });
        match run {
            Some(run) => (true, v.open_run(run)),
            None => (false, Vec::new()),
        }
    } else {
        (
            v.task.is_some() && (!v.runs.is_empty() || ask.starts_with("dialog:run")),
            Vec::new(),
        )
    };
    if !ok {
        return;
    }
    shell.side.tasks.scene.as_mut().unwrap().remove(0);
    send(shell, asks, cx);
    let task = shell.side.tasks.view.task.clone();
    if let (Some(name), Some(task)) = (ask.strip_prefix("bind:"), task.clone()) {
        if let Some(var) = task.variables().iter().find(|v| v.name == name).cloned() {
            open_bind(shell, task, var, window, cx);
        }
    } else if let (Some(kind), Some(task)) = (ask.strip_prefix("dialog:"), task) {
        open_dialog(shell, kind, task, window, cx);
    }
}

fn open_dialog(
    shell: &mut Shell,
    kind: &str,
    task: Task,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let input = |text: &str, placeholder: String, window: &mut Window, cx: &mut Context<Shell>| {
        let text = text.to_owned();
        cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(placeholder);
            s.set_value(text, window, cx);
            s
        })
    };
    let dialog = match kind {
        "change" => {
            let name = input(&task.name, say("common.name", &[]), window, cx);
            Dialog::Change(task, name)
        }
        "delete" => Dialog::Delete(task),
        "run" => {
            let values = core::form_start(task.form());
            let inputs = task
                .form()
                .iter()
                .map(|f| {
                    matches!(f.kind.as_str(), "text" | "number" | "")
                        .then(|| input(&core::default_text(f), String::new(), window, cx))
                })
                .collect::<Vec<_>>();
            for i in inputs.iter().flatten() {
                cx.subscribe_in(i, window, |_, _, e: &InputEvent, _, cx| {
                    if matches!(e, InputEvent::Change) {
                        cx.notify();
                    }
                })
                .detach();
            }
            Dialog::Run(task, values, inputs)
        }
        "trigger" => {
            let fills = task
                .form()
                .iter()
                .map(|f| {
                    core::payload("schedule")
                        .iter()
                        .position(|k| *k == f.name)
                        .map_or(0, |i| i + 1)
                })
                .collect();
            Dialog::Trigger(Box::new(TriggerForm {
                amount: input("1", String::new(), window, cx),
                at: input("09:00", "HH:MM".into(), window, cx),
                repo: input("", say("tasks.repo", &[]), window, cx),
                branch: input("main", say("lookup.branch", &[]), window, cx),
                task,
                push: false,
                at_time: false,
                hours: true,
                days: [true, true, true, true, true, false, false],
                fills,
            }))
        }
        "inputs" => {
            let rows = task
                .form()
                .iter()
                .map(|f| input_row(Some(f), window, cx))
                .collect();
            Dialog::Inputs(task, rows)
        }
        _ => return,
    };
    shell.side.tasks.dialog = Some(dialog);
    shell.side.tasks.menu = None;
    cx.notify();
}

fn input_row(f: Option<&core::Field>, window: &mut Window, cx: &mut Context<Shell>) -> InputRow {
    let make = |text: String, placeholder: String, window: &mut Window, cx: &mut Context<Shell>| {
        cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(placeholder);
            s.set_value(text, window, cx);
            s
        })
    };
    InputRow {
        name: make(
            f.map(|f| f.name.clone()).unwrap_or_default(),
            say("common.name", &[]),
            window,
            cx,
        ),
        kind: core::field_types()
            .iter()
            .position(|(k, _)| Some(*k) == f.map(|f| f.kind.as_str()))
            .unwrap_or(0),
        choices: make(
            f.and_then(|f| f.choices.clone())
                .unwrap_or_default()
                .join(", "),
            say("tasks.choices", &[]),
            window,
            cx,
        ),
        default: make(
            f.map(core::default_text).unwrap_or_default(),
            say("meta_settings.effort_default", &[]),
            window,
            cx,
        ),
    }
}

fn open_bind(
    shell: &mut Shell,
    task: Task,
    var: core::Variable,
    window: &mut Window,
    cx: &mut Context<Shell>,
) {
    let bound = task.binding(&var.name).cloned();
    let shown = bound.as_ref().map(core::bound_label).unwrap_or_default();
    let entry = cx.new(|cx| {
        let mut s = InputState::new(window, cx).placeholder(core::variable_type(&var.kind));
        s.set_value(shown, window, cx);
        s
    });
    cx.subscribe_in(
        &entry,
        window,
        |shell, input, e: &InputEvent, window, cx| match e {
            InputEvent::Change => {
                if let Some(Dialog::Bind(form)) = &mut shell.side.tasks.dialog {
                    let text = input.read(cx).value().to_string();
                    if form
                        .picked
                        .as_ref()
                        .is_some_and(|p| core::bound_label(p) != text)
                    {
                        form.picked = None;
                    }
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => respond(shell, "save", window, cx),
            _ => {}
        },
    )
    .detach();
    let effort = bound.as_ref().and_then(|b| b.effort.clone());
    let asks = shell.side.tasks.view.choices_for(&var.kind);
    shell.side.tasks.dialog = Some(Dialog::Bind(Box::new(BindForm {
        task,
        var,
        entry,
        picked: bound,
        efforts: effort.iter().cloned().collect(),
        effort: usize::from(effort.is_some()),
    })));
    send(shell, asks, cx);
    cx.notify();
}

fn list(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let v = &shell.side.tasks.view;
    let mut card = widgets::boxed_list(skin, metrics, &theme);
    if v.tasks.is_empty() && v.inline_going().next().is_none() {
        card = card.child(widgets::empty(say("tasks.no_tasks", &[]), &theme));
    }
    let weak = cx.entity().downgrade();
    let mut first = true;
    for t in &v.tasks {
        if !first {
            card = card.child(sep(&theme));
        }
        first = false;
        let (id, task, task2, task3) = (t.id.clone(), t.clone(), t.clone(), t.clone());
        let w = weak.clone();
        let w2 = weak.clone();
        card = card.child(
            list_row(SharedString::from(format!("task:{}", t.id)), false)
                .cursor_pointer()
                .child(status_icon(
                    t.last.as_ref().map(|r| r.status.as_str()),
                    &theme,
                ))
                .child(div().flex_1().min_w_0().truncate().child(t.title()))
                .children(t.warnings_said().map(|tip| {
                    div()
                        .id(SharedString::from(format!("warn:{}", t.id)))
                        .tooltip(move |window, cx| {
                            gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx)
                        })
                        .child(
                            icon("adwaita/dialog-warning-symbolic.svg").text_color(theme.warning),
                        )
                }))
                .child(
                    Switch::new(SharedString::from(format!("on:{}", t.id)))
                        .checked(!t.paused.unwrap_or(false))
                        .tooltip(say("tasks.turn_off", &[]))
                        .on_click(move |on, _, cx| {
                            let _ = w.update(cx, |shell, cx| {
                                let asks = shell
                                    .side
                                    .tasks
                                    .view
                                    .save(&task, TaskChange::Paused(!*on));
                                send(shell, asks, cx);
                            });
                        }),
                )
                .child(
                    flat(SharedString::from(format!("run:{}", t.id)))
                        .tooltip(say("tasks.run", &[]))
                        .child(
                            icon("adwaita/media-playback-start-symbolic.svg")
                                .text_color(theme.foreground),
                        )
                        .on_click(move |_, window, cx| {
                            let _ =
                                w2.update(cx, |shell, cx| start(shell, task2.clone(), window, cx));
                        }),
                )
                .on_click(cx.listener(move |shell, _, _, cx| {
                    let _ = &task3;
                    let asks = shell.side.tasks.view.open_task(&id);
                    send(shell, asks, cx);
                    cx.notify();
                })),
        );
    }
    // (the scripts run once still running, with the tasks; those over under Finished, BaudeInternal#654)
    for r in v.inline_going() {
        if !first {
            card = card.child(sep(&theme));
        }
        first = false;
        card = card.child(run_row(r, core::run_title(r, None), "inline", v.clock.as_ref(), &theme, cx));
    }
    let finished = v.finished();
    let open = !shell.side.tasks.finished_folded;
    // (10 px under its last card too, scrolled to its end, as the side panel's other lists keep (widgets::inset):
    // BaudeInternal#458)
    let mut page = div().pt(px(10.)).pb(px(10.)).pr(px(6.)).flex().flex_col().gap(px(8.)).child(card);
    if !finished.is_empty() {
        page = page.child(lists::finished_header("tasks-finished", open, &theme).cursor_pointer().on_click(cx.listener(
            |shell, _, _, cx| {
                shell.side.tasks.finished_folded = !shell.side.tasks.finished_folded;
                cx.notify();
            },
        )));
        if open {
            let mut done = widgets::boxed_list(skin, metrics, &theme);
            for (i, (line, r)) in finished.iter().enumerate() {
                if i > 0 {
                    done = done.child(sep(&theme));
                }
                done = done.child(run_row(r, line.clone(), "finished", v.clock.as_ref(), &theme, cx));
            }
            page = page.child(done);
        }
    }
    div().id("tasks-list").size_full().overflow_y_scroll().child(page).into_any_element()
}

/// A run's row (a script run once, or a finished run of either kind): how it ended, its line (what it does), when, and
/// (asked for by a chat) a button back to that chat; a click opens the run.
fn run_row(r: &core::Run, line: String, kind: &str, clock: Option<&core::Clock>, theme: &gpui_kit::Theme, cx: &mut Context<Shell>) -> gpui::Stateful<gpui::Div> {
    let run = r.clone();
    let from = r.from.clone().filter(|f| !f.is_empty());
    let mut row = list_row(SharedString::from(format!("{kind}:{}", r.id)), false)
        .cursor_pointer()
        .child(status_icon(Some(&r.status), theme))
        .child(div().flex_1().min_w_0().truncate().child(line))
        .child(div().text_color(theme.muted_foreground).child(if core::going(&r.status) { core::ran_at(r, clock, true) } else { core::ended_at(r, clock) }));
    if let Some(id) = from {
        let tip = say("tasks.open_from", &[]);
        row = row.child(
            flat(SharedString::from(format!("from:{kind}:{}", r.id)))
                .tooltip(tip)
                .child(icon("adwaita/mail-reply-sender-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(move |shell, _, window, cx| {
                    cx.stop_propagation();
                    let Some(host) = shell.side.tasks.view.target().map(|t| t.0.clone()) else { return };
                    shell.open_chat(HostItem { host, id: id.clone() }, window, cx);
                })),
        );
    }
    row.on_click(cx.listener(move |shell, _, _, cx| {
        let asks = shell.side.tasks.view.open_run(run.clone());
        send(shell, asks, cx);
        cx.notify();
    }))
}

fn start(shell: &mut Shell, task: Task, window: &mut Window, cx: &mut Context<Shell>) {
    let (form, asks) = shell.side.tasks.view.start(&task);
    if form {
        open_dialog(shell, "run", task, window, cx);
    }
    send(shell, asks, cx);
}

/// A detail page's header: back, its title, its buttons.
fn header(
    title: String,
    back_tip: String,
    buttons: Vec<AnyElement>,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    row()
        .gap(px(4.))
        .px(px(6.))
        .pt(px(6.))
        .pb(px(4.))
        .child(
            flat("tasks-back")
                .tooltip(back_tip)
                .child(icon("adwaita/go-previous-symbolic.svg").text_color(theme.foreground))
                .on_click(cx.listener(|shell, _, _, cx| {
                    let asks = shell.side.tasks.view.back();
                    send(shell, asks, cx);
                    cx.notify();
                })),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .truncate()
                .font_weight(FontWeight::BOLD)
                .child(title),
        )
        .children(buttons)
        .into_any_element()
}

fn group(title: String, suffix: Option<AnyElement>, body: AnyElement) -> AnyElement {
    column()
        .gap(px(6.))
        .child(
            row()
                .gap(px(6.))
                .min_h(px(24.))
                .child(div().flex_1().font_weight(FontWeight::BOLD).child(title))
                .children(suffix),
        )
        .child(body)
        .into_any_element()
}

fn icon_button(
    id: impl Into<SharedString>,
    path: &'static str,
    tip: String,
    theme: &gpui_kit::Theme,
) -> Button {
    flat(gpui::ElementId::Name(id.into()))
        .tooltip(tip)
        .child(icon(path).text_color(theme.foreground))
}

fn task_page(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let v = &shell.side.tasks.view;
    let Some(t) = v.task.clone() else {
        return header(String::new(), say("tasks.title", &[]), Vec::new(), cx);
    };
    let weak = cx.entity().downgrade();
    let action = |id: &'static str, path: &'static str, tip: String, kind: &'static str| {
        let (w, task) = (weak.clone(), t.clone());
        icon_button(id, path, tip, &theme)
            .on_click(move |_, window, cx| {
                let _ = w.update(cx, |shell, cx| {
                    if kind == "run" {
                        start(shell, task.clone(), window, cx)
                    } else {
                        open_dialog(shell, kind, task.clone(), window, cx)
                    }
                });
            })
            .into_any_element()
    };
    let buttons = vec![
        action(
            "task-run",
            "adwaita/media-playback-start-symbolic.svg",
            say("tasks.run", &[]),
            "run",
        ),
        action(
            "task-change",
            "adwaita/document-edit-symbolic.svg",
            say("tasks.change", &[]),
            "change",
        ),
        action(
            "task-delete",
            "adwaita/user-trash-symbolic.svg",
            say("common.delete", &[]),
            "delete",
        ),
    ];
    let mut body = column()
        .gap(px(14.))
        .px(px(10.))
        .pb(px(12.))
        .text_size(px(14.67))
        .line_height(gpui::relative(1.25));
    if t.runtime != "bot" {
        let mut card = widgets::boxed_list(skin, metrics, &theme).mt(px(2.));
        for (n, (key, title, active)) in [
            (
                "notify_failure",
                say("tasks.notify_failure", &[]),
                t.notify_failure.unwrap_or(true),
            ),
            (
                "notify_exit",
                say("tasks.notify_exit", &[]),
                t.notify_exit.unwrap_or(false),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            if n > 0 {
                card = card.child(sep(&theme));
            }
            let (w, task) = (weak.clone(), t.clone());
            card = card.child(
                list_row(SharedString::from(key), true)
                    .child(div().flex_1().child(title))
                    .child(
                        Switch::new(SharedString::from(format!("sw:{key}")))
                            .checked(active)
                            .on_click(move |on, _, cx| {
                                let _ = w.update(cx, |shell, cx| {
                                    let change = if key == "notify_exit" {
                                        TaskChange::NotifyExit(*on)
                                    } else {
                                        TaskChange::NotifyFailure(*on)
                                    };
                                    let asks = shell.side.tasks.view.save(&task, change);
                                    send(shell, asks, cx);
                                });
                            }),
                    ),
            );
        }
        body = body.child(card);
    }
    let dense = |rows: Vec<AnyElement>, theme: &gpui_kit::Theme| {
        let mut card = widgets::boxed_list(skin, metrics, theme);
        for (i, r) in rows.into_iter().enumerate() {
            if i > 0 {
                card = card.child(sep(theme));
            }
            card = card.child(r);
        }
        card.into_any_element()
    };
    let dim = |text: String| {
        div()
            .text_color(theme.muted_foreground)
            .child(text)
            .into_any_element()
    };
    // triggers
    let home = shell.network.read(|app| {
        app.hosts
            .remotes
            .get(&v.target()?.0)?
            .info
            .as_ref()?
            .home
            .clone()
    });
    let triggers = if t.triggers().is_empty() {
        dim(say("tasks.by_hand", &[]))
    } else {
        let rows = t
            .triggers()
            .iter()
            .map(|tr| {
                let (w, task, id) = (weak.clone(), t.clone(), tr.id.clone());
                list_row(SharedString::from(format!("trigger:{}", tr.id)), true)
                    .children(
                        kind_icon_path(&tr.kind).map(|p| icon(p).text_color(theme.foreground)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(core::trigger_said(tr, home.as_deref())),
                    )
                    .children(tr.error.clone().map(|e| {
                        div()
                            .id(SharedString::from(format!("tw:{}", tr.id)))
                            .tooltip(move |window, cx| {
                                gpui_kit::tooltip::Tooltip::new(e.clone()).build(window, cx)
                            })
                            .child(
                                icon("adwaita/dialog-warning-symbolic.svg")
                                    .text_color(theme.warning),
                            )
                    }))
                    .child(
                        icon_button(
                            format!("rm:{}", tr.id),
                            "adwaita/list-remove-symbolic.svg",
                            say("tasks.remove_trigger", &[]),
                            &theme,
                        )
                        .on_click(move |_, _, cx| {
                            let _ = w.update(cx, |shell, cx| {
                                let left: Vec<core::Trigger> = task
                                    .triggers()
                                    .iter()
                                    .filter(|x| x.id != id)
                                    .cloned()
                                    .collect();
                                let asks = shell
                                    .side
                                    .tasks
                                    .view
                                    .save(&task, TaskChange::Triggers(left));
                                send(shell, asks, cx);
                            });
                        }),
                    )
                    .into_any_element()
            })
            .collect();
        dense(rows, &theme)
    };
    let (w, task) = (weak.clone(), t.clone());
    body = body.child(group(
        say("tasks.triggers", &[]),
        Some(
            icon_button(
                "add-trigger",
                "adwaita/list-add-symbolic.svg",
                say("tasks.add_trigger", &[]),
                &theme,
            )
            .on_click(move |_, window, cx| {
                let _ = w.update(cx, |shell, cx| {
                    open_dialog(shell, "trigger", task.clone(), window, cx)
                });
            })
            .into_any_element(),
        ),
        triggers,
    ));
    // inputs
    let inputs = if t.form().is_empty() {
        dim(say("signal_card.no_inputs", &[]))
    } else {
        let rows = t
            .form()
            .iter()
            .map(|f| {
                list_row(SharedString::from(format!("input:{}", f.name)), true)
                    .child(div().flex_1().min_w_0().child(f.title().to_owned()))
                    .child(
                        div()
                            .text_color(theme.muted_foreground)
                            .child(core::field_type(&f.kind)),
                    )
                    .into_any_element()
            })
            .collect();
        dense(rows, &theme)
    };
    let (w, task) = (weak.clone(), t.clone());
    body = body.child(group(
        say("signal_card.inputs", &[]),
        Some(
            icon_button(
                "edit-inputs",
                "adwaita/document-edit-symbolic.svg",
                say("tasks.change", &[]),
                &theme,
            )
            .on_click(move |_, window, cx| {
                let _ = w.update(cx, |shell, cx| {
                    open_dialog(shell, "inputs", task.clone(), window, cx)
                });
            })
            .into_any_element(),
        ),
        inputs,
    ));
    // variables
    if !t.variables().is_empty() {
        let rows = t
            .variables()
            .iter()
            .map(|var| {
                let b = t.binding(&var.name);
                let (w, task, var2) = (weak.clone(), t.clone(), var.clone());
                list_row(SharedString::from(format!("var:{}", var.name)), true)
                    .cursor_pointer()
                    .child(div().flex_1().min_w_0().truncate().child(var.name.clone()))
                    .children(t.warning(&var.name).filter(|_| b.is_some()).map(|warning| {
                        let warning = warning.to_owned();
                        div()
                            .id(SharedString::from(format!("vw:{}", var.name)))
                            .tooltip(move |window, cx| {
                                gpui_kit::tooltip::Tooltip::new(warning.clone())
                                    .build(window, cx)
                            })
                            .child(
                                icon("adwaita/dialog-warning-symbolic.svg")
                                    .text_color(theme.warning),
                            )
                    }))
                    .child(
                        div()
                            .max_w(px(220.))
                            .truncate()
                            .text_color(theme.muted_foreground)
                            .child(core::bound_text(b)),
                    )
                    .on_click(move |_, window, cx| {
                        let _ = w.update(cx, |shell, cx| {
                            open_bind(shell, task.clone(), var2.clone(), window, cx)
                        });
                    })
                    .into_any_element()
            })
            .collect();
        body = body.child(group(
            say("tasks.variables", &[]),
            None,
            dense(rows, &theme),
        ));
    }
    // runs
    let runs = if v.runs.is_empty() {
        dim(say("tasks.no_runs", &[]))
    } else {
        let rows = v
            .runs
            .iter()
            .map(|r| {
                let run = r.clone();
                list_row(SharedString::from(format!("taskrun:{}", r.id)), true)
                    .cursor_pointer()
                    .child(status_icon(Some(&r.status), &theme))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(core::ran_at(r, v.clock.as_ref(), true)),
                    )
                    .children(kind_icon_path(&r.kind).map(|p| icon(p).text_color(theme.foreground)))
                    .child(
                        div()
                            .font_family(theme.mono_font_family.clone())
                            .text_color(theme.muted_foreground)
                            .child(r.version.clone().unwrap_or_default()),
                    )
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        let asks = shell.side.tasks.view.open_run(run.clone());
                        send(shell, asks, cx);
                        cx.notify();
                    }))
                    .into_any_element()
            })
            .collect();
        dense(rows, &theme)
    };
    body = body.child(group(say("tasks.runs", &[]), None, runs));
    column()
        .size_full()
        .child(header(t.title(), say("tasks.title", &[]), buttons, cx))
        .child(
            div()
                .id("task-page")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}

fn chat_of(shell: &Shell, id: &str) -> Option<(String, Dot)> {
    let host = shell.side.tasks.view.target()?.0.clone();
    shell.network.read(|app| {
        let chat = app
            .hosts
            .remotes
            .get(&host)?
            .chats
            .iter()
            .find(|c| c.id == id)?;
        let dot = match Dot::of(chat, false) {
            Dot::Working => Dot::Working,
            Dot::Waiting => Dot::Waiting,
            _ => Dot::Done,
        };
        Some((chat_title(chat), dot))
    })
}

fn run_page(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let Some(r): Option<Run> = shell.side.tasks.view.run.clone() else {
        return header(String::new(), String::new(), Vec::new(), cx);
    };
    let v = &shell.side.tasks.view;
    let name = r
        .name
        .clone()
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| say("tasks.task", &[]));
    let wrap = shell.side.tasks.wrap.unwrap_or(true);
    let mut buttons = vec![
        Button::new("wrap")
            .ghost()
            .small()
            .selected(wrap)
            .tooltip(say("code_view.wrap", &[]))
            .child(icon("baude/baude-wrap-symbolic.svg").text_color(theme.foreground))
            .on_click(cx.listener(move |shell, _, _, cx| {
                let on = !shell.side.tasks.wrap.unwrap_or(true);
                shell.side.tasks.wrap = Some(on);
                if let Some(s) = &shell.side.frame.settings {
                    let _ = s.update(|s| s.task_log_wrap = Some(on));
                }
                cx.notify();
            }))
            .into_any_element(),
    ];
    if core::going(&r.status) {
        let run = r.clone();
        buttons.push(
            icon_button(
                "run-stop",
                "adwaita/media-playback-stop-symbolic.svg",
                say("common.stop", &[]),
                &theme,
            )
            .on_click(cx.listener(move |shell, _, _, cx| {
                let asks = shell.side.tasks.view.stop(&run);
                send(shell, asks, cx);
            }))
            .into_any_element(),
        );
    }
    let title = format!("{name} · {}", core::ran_at(&r, v.clock.as_ref(), false));
    let mut body = column()
        .gap(px(14.))
        .px(px(10.))
        .pb(px(12.))
        .text_size(px(14.67))
        .line_height(gpui::relative(1.25));
    let version = r.version.clone().unwrap_or_default();
    body = body.child(
        row()
            .id("run-facts")
            .gap(px(6.))
            .items_start()
            .when(!version.is_empty(), |el| {
                el.tooltip(move |window, cx| {
                    gpui_kit::tooltip::Tooltip::new(version.clone()).build(window, cx)
                })
            })
            .child(status_icon(Some(&r.status), &theme))
            .child(
                div()
                    .flex_1()
                    .text_color(theme.muted_foreground)
                    .child(core::run_facts(&r)),
            ),
    );
    let chats: Vec<(String, String, Dot)> = r
        .chats
        .clone()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|c| {
            let (t, d) = chat_of(shell, &c)?;
            Some((c, t, d))
        })
        .collect();
    if !chats.is_empty() {
        let mut card = widgets::boxed_list(skin, metrics, &theme);
        for (i, (id, title, dot)) in chats.into_iter().enumerate() {
            if i > 0 {
                card = card.child(sep(&theme));
            }
            let color = match dot {
                Dot::Working => theme.muted_foreground,
                Dot::Waiting => theme.warning,
                _ => theme.primary,
            };
            let host = shell
                .side
                .tasks
                .view
                .target()
                .map(|t| t.0.clone())
                .unwrap_or_default();
            card = card.child(
                list_row(SharedString::from(format!("started:{id}")), true)
                    .cursor_pointer()
                    .child(div().size(px(8.)).rounded_full().bg(color))
                    .child(div().flex_1().min_w_0().truncate().child(title))
                    .child(icon("adwaita/go-next-symbolic.svg").text_color(theme.foreground))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        shell.open_chat(
                            HostItem {
                                host: host.clone(),
                                id: id.clone(),
                            },
                            window,
                            cx,
                        );
                    })),
            );
        }
        body = body.child(group(
            say("tasks.started_chats", &[]),
            None,
            card.into_any_element(),
        ));
    }
    let names = |id: &str| chat_of(shell, id).map(|(t, _)| t);
    let (parts, output) = core::log_parts(&v.log, v.bot.as_deref(), &names);
    let spoke = parts.iter().any(|p| matches!(p, core::Part::Said(_)));
    for (i, part) in parts.into_iter().enumerate() {
        let el = match part {
            core::Part::Said(text) => TextView::markdown(("said", i), text, window, cx)
                .selectable(true)
                .into_any_element(),
            core::Part::Warning(text) => row()
                .gap(px(6.))
                .items_start()
                .child(icon("adwaita/dialog-warning-symbolic.svg").text_color(theme.warning))
                .child(div().flex_1().child(text))
                .into_any_element(),
            core::Part::Card { head, text } => column()
                .gap(px(4.))
                .px(px(10.))
                .py(px(8.))
                .rounded(px(metrics.card))
                .border_1()
                .border_color(theme.border)
                .bg(theme.list)
                .child(div().font_weight(FontWeight::BOLD).child(head))
                .child(div().child(text))
                .into_any_element(),
            core::Part::Line(text) => div().child(text).into_any_element(),
        };
        body = body.child(el);
    }
    if output.lines > 0 {
        let by_hand = v
            .output_set
            .as_ref()
            .filter(|(id, _)| *id == r.id)
            .map(|(_, o)| *o);
        let open = core::output_open(&r, spoke, by_hand);
        let id = r.id.clone();
        let mut fold = column().gap(px(6.)).child(
            row()
                .id("output-fold")
                .gap(px(4.))
                .cursor_pointer()
                .child(
                    icon(if open {
                        "adwaita/pan-down-symbolic.svg"
                    } else {
                        "adwaita/pan-end-symbolic.svg"
                    })
                    .text_color(theme.foreground),
                )
                .child(output.label())
                .on_click(cx.listener(move |shell, _, _, cx| {
                    shell.side.tasks.view.output_set = Some((id.clone(), !open));
                    cx.notify();
                })),
        );
        if open {
            for (err, text) in &output.blocks {
                fold = fold.child(
                    div()
                        .p(px(8.))
                        .rounded(px(metrics.code))
                        .bg(theme.foreground.opacity(0.06))
                        .font_family(theme.mono_font_family.clone())
                        .text_size(px(metrics.mono))
                        .when(*err, |el| el.text_color(theme.danger))
                        .when(!wrap, |el| el.whitespace_nowrap().overflow_hidden())
                        .child(text.clone()),
                );
            }
        }
        body = body.child(fold);
    }
    column()
        .size_full()
        .child(header(title, name, buttons, cx))
        .child(
            div()
                .id("run-page")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .child(body),
        )
        .into_any_element()
}

// ---- dialogs ----------------------------------------------------------------------------------------------------------

/// Add Trigger's − and +: its amount one less or more, within what the host takes (5 minutes to a month).
fn step_button(
    id: &'static str,
    path: &'static str,
    delta: i64,
    theme: &gpui_kit::Theme,
    cx: &mut Context<Shell>,
) -> AnyElement {
    icon_button(id, path, String::new(), theme)
        .on_click(cx.listener(move |shell, _, window, cx| {
            if let Some(Dialog::Trigger(f)) = &mut shell.side.tasks.dialog {
                let (least, most) = if f.hours {
                    (1, core::MAX_EVERY / 60)
                } else {
                    (core::MIN_EVERY, core::MAX_EVERY)
                };
                let n: i64 = f.amount.read(cx).value().trim().parse().unwrap_or(1);
                let n = (n + delta).clamp(least, most).to_string();
                f.amount.update(cx, |s, cx| s.set_value(n, window, cx));
            }
            cx.notify();
        }))
        .into_any_element()
}

/// A drop-down in a dialog: its value shown, its choices listed under it while it's open.
fn dropdown(
    key: String,
    choices: Vec<String>,
    picked: usize,
    open: bool,
    theme: &gpui_kit::Theme,
    cx: &mut Context<Shell>,
    pick: impl Fn(&mut Shell, usize) + 'static,
) -> AnyElement {
    let pick = Rc::new(pick);
    let k = key.clone();
    let wide = matches!(key.as_str(), "kind" | "how");
    let flat_row = key.starts_with("choice:");
    let mut el = div()
        .id(SharedString::from(format!("dd:{key}")))
        .relative()
        .when(wide, |el| el.w_full())
        .child(
            row()
                .gap(px(6.))
                .px(px(10.))
                .h(px(34.))
                .rounded(px(6.))
                .when(!flat_row, |el| {
                    el.bg(theme.foreground.opacity(0.08))
                        .font_weight(FontWeight::BOLD)
                })
                .when(wide, |el| el.justify_between())
                .cursor_pointer()
                .child(div().child(choices.get(picked).cloned().unwrap_or_default()))
                .child(icon("adwaita/pan-down-symbolic.svg").text_color(theme.foreground)),
        )
        .on_click(cx.listener(move |shell, _, _, cx| {
            shell.side.tasks.menu = if shell.side.tasks.menu.as_deref() == Some(k.as_str()) {
                None
            } else {
                Some(k.clone())
            };
            cx.notify();
        }));
    if open {
        let mut menu = column()
            .p(px(6.))
            .rounded(px(10.))
            .bg(theme.popover)
            .shadow_lg();
        for (i, c) in choices.into_iter().enumerate() {
            let pick = pick.clone();
            menu = menu.child(
                div()
                    .id(SharedString::from(format!("ddc:{key}:{i}")))
                    .px(px(10.))
                    .py(px(6.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|el| el.bg(theme.foreground.opacity(0.08)))
                    .child(c)
                    .on_click(cx.listener(move |shell, _, _, cx| {
                        shell.side.tasks.menu = None;
                        pick(shell, i);
                        cx.notify();
                    })),
            );
        }
        el = el.child(deferred(
            anchored().offset(point(px(0.), px(36.))).child(menu),
        ));
    }
    el.into_any_element()
}

fn dialog(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let menu = shell.side.tasks.menu.clone();
    let choices = shell.side.tasks.view.choices.clone();
    let clock_zone = shell
        .side
        .tasks
        .view
        .clock
        .as_ref()
        .and_then(|c| c.zone.clone());
    let d = shell.side.tasks.dialog.as_ref()?;
    let field = |input: &Entity<InputState>| Input::new(input).into_any_element();
    let label = |text: String| div().child(text).into_any_element();
    let (heading, content, responses): (
        String,
        Vec<AnyElement>,
        Vec<(&'static str, String, bool, bool)>,
    ) = match d {
        Dialog::Change(_, name) => (
            say("tasks.change_heading", &[]),
            vec![field(name)],
            vec![
                ("cancel", say("common.cancel", &[]), false, true),
                ("save", say("common.save", &[]), true, true),
            ],
        ),
        Dialog::Delete(t) => (
            say("tasks.delete_heading", &[("name", t.title().into())]),
            Vec::new(),
            vec![
                ("cancel", say("common.cancel", &[]), false, true),
                ("delete", say("common.delete", &[]), false, true),
            ],
        ),
        Dialog::Run(t, values, inputs) => {
            let mut card = column()
                .rounded(px(12.))
                .border_1()
                .border_color(theme.border)
                .bg(theme.list);
            let mut now = values.clone();
            for (i, _) in t.form().iter().enumerate() {
                if let Some(Some(input)) = inputs.get(i) {
                    now[i] = FormValue::Text(input.read(cx).value().to_string());
                }
            }
            for (i, f) in t.form().iter().enumerate() {
                if i > 0 {
                    card = card.child(sep(&theme));
                }
                let row_el = match f.kind.as_str() {
                    "bool" => {
                        let on = matches!(now[i], FormValue::Bool(true));
                        row()
                            .min_h(px(50.))
                            .px(px(12.))
                            .gap(px(10.))
                            .child(
                                Checkbox::new(SharedString::from(format!("chk:{i}")))
                                    .checked(on)
                                    .on_click({
                                        let w = cx.entity().downgrade();
                                        move |on, _, cx| {
                                            let _ = w.update(cx, |shell, cx| {
                                                if let Some(Dialog::Run(_, values, _)) =
                                                    &mut shell.side.tasks.dialog
                                                {
                                                    values[i] = FormValue::Bool(*on);
                                                }
                                                cx.notify();
                                            });
                                        }
                                    }),
                            )
                            .child(div().flex_1().child(f.title().to_owned()))
                            .into_any_element()
                    }
                    "choice" => {
                        let list = f.choices.clone().unwrap_or_default();
                        let at = match &now[i] {
                            FormValue::Choice(c) => list.iter().position(|x| x == c).unwrap_or(0),
                            _ => 0,
                        };
                        let key = format!("choice:{i}");
                        let open = menu.as_deref() == Some(key.as_str());
                        let l2 = list.clone();
                        row()
                            .min_h(px(50.))
                            .px(px(12.))
                            .gap(px(10.))
                            .child(div().flex_1().child(f.title().to_owned()))
                            .child(dropdown(
                                key,
                                list,
                                at,
                                open,
                                &theme,
                                cx,
                                move |shell, pick| {
                                    if let Some(Dialog::Run(_, values, _)) =
                                        &mut shell.side.tasks.dialog
                                    {
                                        values[i] = FormValue::Choice(
                                            l2.get(pick).cloned().unwrap_or_default(),
                                        );
                                    }
                                },
                            ))
                            .into_any_element()
                    }
                    _ => {
                        let input = inputs[i].clone().unwrap();
                        let bad = f.kind == "number"
                            && !matches!(&now[i], FormValue::Text(t) if core::number_valid(f, t));
                        row()
                            .min_h(px(50.))
                            .px(px(12.))
                            .gap(px(10.))
                            .child(div().flex_1().child(f.title().to_owned()))
                            .child(
                                div()
                                    .w(px(150.))
                                    .when(bad, |el| el.text_color(theme.danger))
                                    .child(Input::new(&input)),
                            )
                            .into_any_element()
                    }
                };
                card = card.child(row_el);
            }
            let ok = core::form_valid(t.form(), &now);
            (
                say("tasks.run_heading", &[("name", t.name.as_str().into())]),
                vec![card.into_any_element()],
                vec![
                    ("cancel", say("common.cancel", &[]), false, true),
                    ("run", say("tasks.run", &[]), true, ok),
                ],
            )
        }
        Dialog::Trigger(form) => {
            let mut c = Vec::new();
            let kinds = vec![say("tasks.schedule", &[]), say("tasks.git_push", &[])];
            c.push(dropdown(
                "kind".into(),
                kinds,
                usize::from(form.push),
                menu.as_deref() == Some("kind"),
                &theme,
                cx,
                |shell, i| {
                    if let Some(Dialog::Trigger(f)) = &mut shell.side.tasks.dialog {
                        f.push = i == 1;
                        let keys = core::payload(if f.push { "git_push" } else { "schedule" });
                        f.fills = f
                            .task
                            .form()
                            .iter()
                            .map(|x| keys.iter().position(|k| *k == x.name).map_or(0, |i| i + 1))
                            .collect();
                    }
                },
            ));
            if !form.push {
                let hows = vec![say("tasks.every", &[]), say("tasks.at_a_time", &[])];
                c.push(dropdown(
                    "how".into(),
                    hows,
                    usize::from(form.at_time),
                    menu.as_deref() == Some("how"),
                    &theme,
                    cx,
                    |shell, i| {
                        if let Some(Dialog::Trigger(f)) = &mut shell.side.tasks.dialog {
                            f.at_time = i == 1;
                        }
                    },
                ));
                if !form.at_time {
                    let units = vec![say("tasks.minutes", &[]), say("tasks.hours", &[])];
                    c.push(
                        row()
                            .gap(px(6.))
                            .child(div().w(px(56.)).child(Input::new(&form.amount)))
                            .child(step_button(
                                "amount-down",
                                "adwaita/list-remove-symbolic.svg",
                                -1,
                                &theme,
                                cx,
                            ))
                            .child(step_button(
                                "amount-up",
                                "adwaita/list-add-symbolic.svg",
                                1,
                                &theme,
                                cx,
                            ))
                            .child(dropdown(
                                "unit".into(),
                                units,
                                usize::from(form.hours),
                                menu.as_deref() == Some("unit"),
                                &theme,
                                cx,
                                |shell, i| {
                                    if let Some(Dialog::Trigger(f)) = &mut shell.side.tasks.dialog {
                                        f.hours = i == 1;
                                    }
                                },
                            ))
                            .into_any_element(),
                    );
                } else {
                    c.push(label(match &clock_zone {
                        Some(z) => say("tasks.times_in", &[("zone", z.as_str().into())]),
                        None => say("tasks.host_clock", &[]),
                    }));
                    c.push(
                        div()
                            .w(px(90.))
                            .child(Input::new(&form.at))
                            .into_any_element(),
                    );
                    let mut days = row().gap(px(2.));
                    for (i, d) in core::day_names().into_iter().enumerate() {
                        days = days.child(
                            Button::new(SharedString::from(format!("day:{i}")))
                                .small()
                                .selected(form.days[i])
                                .label(d)
                                .on_click(cx.listener(move |shell, _, _, cx| {
                                    if let Some(Dialog::Trigger(f)) = &mut shell.side.tasks.dialog {
                                        f.days[i] = !f.days[i];
                                    }
                                    cx.notify();
                                })),
                        );
                    }
                    c.push(days.into_any_element());
                }
            } else {
                c.push(label(say("tasks.repo", &[])));
                c.push(field(&form.repo));
                c.push(label(say("lookup.branch", &[])));
                c.push(field(&form.branch));
            }
            if !form.task.form().is_empty() {
                c.push(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .child(say("tasks.fills", &[]))
                        .into_any_element(),
                );
                let keys = core::payload(if form.push { "git_push" } else { "schedule" });
                for (i, f) in form.task.form().iter().enumerate() {
                    let mut names = vec![say("tasks.nothing", &[])];
                    names.extend(keys.iter().map(|k| k.to_string()));
                    let key = format!("fill:{i}");
                    let open = menu.as_deref() == Some(key.as_str());
                    c.push(
                        row()
                            .gap(px(8.))
                            .child(
                                div().flex_1().child(say(
                                    "tasks.fills_field",
                                    &[("field", f.title().into())],
                                )),
                            )
                            .child(dropdown(
                                key,
                                names,
                                form.fills.get(i).copied().unwrap_or(0),
                                open,
                                &theme,
                                cx,
                                move |shell, pick| {
                                    if let Some(Dialog::Trigger(f)) = &mut shell.side.tasks.dialog
                                        && let Some(x) = f.fills.get_mut(i)
                                    {
                                        *x = pick;
                                    }
                                },
                            ))
                            .into_any_element(),
                    );
                }
            }
            (
                say("tasks.trigger_heading", &[]),
                c,
                vec![
                    ("cancel", say("common.cancel", &[]), false, true),
                    ("save", say("common.save", &[]), true, true),
                ],
            )
        }
        Dialog::Inputs(_, rows) => {
            let mut c = Vec::new();
            let types = core::field_types();
            let names: Vec<String> = types.iter().map(|(_, s)| s.clone()).collect();
            for (i, r) in rows.iter().enumerate() {
                let key = format!("type:{i}");
                let open = menu.as_deref() == Some(key.as_str());
                let mut card = column().gap(px(4.)).child(
                    row()
                        .gap(px(6.))
                        .child(div().flex_1().child(Input::new(&r.name)))
                        .child(dropdown(
                            key,
                            names.clone(),
                            r.kind,
                            open,
                            &theme,
                            cx,
                            move |shell, pick| {
                                if let Some(Dialog::Inputs(_, rows)) = &mut shell.side.tasks.dialog
                                    && let Some(r) = rows.get_mut(i)
                                {
                                    r.kind = pick;
                                }
                            },
                        ))
                        .child(
                            icon_button(
                                format!("rmin:{i}"),
                                "adwaita/list-remove-symbolic.svg",
                                say("tasks.remove_input", &[]),
                                &theme,
                            )
                            .on_click(cx.listener(
                                move |shell, _, _, cx| {
                                    if let Some(Dialog::Inputs(_, rows)) =
                                        &mut shell.side.tasks.dialog
                                        && i < rows.len()
                                    {
                                        rows.remove(i);
                                    }
                                    cx.notify();
                                },
                            )),
                        ),
                );
                if r.kind == 3 {
                    card = card.child(Input::new(&r.choices));
                }
                card = card.child(Input::new(&r.default));
                c.push(card.into_any_element());
            }
            c.push(
                row()
                    .child(
                        Button::new("add-input")
                            .label(say("tasks.add_input", &[]))
                            .on_click(cx.listener(|shell, _, window, cx| {
                                let row = input_row(None, window, cx);
                                if let Some(Dialog::Inputs(_, rows)) = &mut shell.side.tasks.dialog
                                {
                                    rows.push(row);
                                }
                                cx.notify();
                            })),
                    )
                    .into_any_element(),
            );
            (
                say("tasks.inputs_heading", &[]),
                c,
                vec![
                    ("cancel", say("common.cancel", &[]), false, true),
                    ("save", say("common.save", &[]), true, true),
                ],
            )
        }
        Dialog::Bind(form) => {
            let mut c = vec![field(&form.entry)];
            let text = form.entry.read(cx).value().to_string();
            let mut words: Vec<String> = text
                .to_lowercase()
                .split_whitespace()
                .map(str::to_owned)
                .collect();
            if form
                .picked
                .as_ref()
                .is_some_and(|p| core::bound_label(p) == text)
            {
                words.clear();
            }
            let hits: Vec<core::Choice> = choices
                .as_ref()
                .filter(|(k, _)| *k == form.var.kind)
                .map(|(_, c)| {
                    c.iter()
                        .filter(|c| core::matches(c, &words))
                        .take(100)
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            if !hits.is_empty() {
                let mut card = column()
                    .rounded(px(12.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.list);
                for (i, h) in hits.into_iter().enumerate() {
                    if i > 0 {
                        card = card.child(sep(&theme));
                    }
                    let on = form
                        .picked
                        .as_ref()
                        .is_some_and(|p| p.value == h.binding.value);
                    let h2 = h.clone();
                    card = card.child(
                        list_row(SharedString::from(format!("choice:{i}")), true)
                            .cursor_pointer()
                            .child(div().flex_1().min_w_0().truncate().child(h.shown()))
                            .when(on, |el| {
                                el.child(
                                    icon("adwaita/object-select-symbolic.svg")
                                        .text_color(theme.foreground),
                                )
                            })
                            .children(h.detail.clone().map(|d| {
                                div()
                                    .max_w(px(180.))
                                    .truncate()
                                    .text_color(theme.muted_foreground)
                                    .child(d)
                            }))
                            .on_click(cx.listener(move |shell, _, window, cx| {
                                if let Some(Dialog::Bind(f)) = &mut shell.side.tasks.dialog {
                                    f.picked = Some(h2.binding.clone());
                                    f.efforts = h2.efforts.clone().unwrap_or_default();
                                    f.effort = 0;
                                    let shown = h2.shown();
                                    f.entry.update(cx, |s, cx| s.set_value(shown, window, cx));
                                }
                                cx.notify();
                            })),
                    );
                }
                c.push(
                    div()
                        .id("bind-choices")
                        .max_h(px(260.))
                        .overflow_y_scroll()
                        .child(card)
                        .into_any_element(),
                );
            }
            if form.var.kind == "model" {
                let mut names = vec![say("meta_settings.effort_default", &[])];
                names.extend(form.efforts.iter().cloned());
                let open = menu.as_deref() == Some("effort");
                c.push(
                    row()
                        .gap(px(8.))
                        .child(div().flex_1().child(say("meta_settings.effort", &[])))
                        .child(dropdown(
                            "effort".into(),
                            names,
                            form.effort,
                            open,
                            &theme,
                            cx,
                            |shell, i| {
                                if let Some(Dialog::Bind(f)) = &mut shell.side.tasks.dialog {
                                    f.effort = i;
                                }
                            },
                        ))
                        .into_any_element(),
                );
            }
            let mut responses = vec![("cancel", say("common.cancel", &[]), false, true)];
            if form.task.binding(&form.var.name).is_some() {
                responses.push(("clear", say("common.clear", &[]), false, true));
            }
            responses.push(("save", say("common.save", &[]), true, true));
            (
                say(
                    "tasks.bind_heading",
                    &[("name", form.var.name.as_str().into())],
                ),
                c,
                responses,
            )
        }
    };
    let destructive = matches!(d, Dialog::Delete(_));
    let wide = matches!(d, Dialog::Run(..) | Dialog::Bind(_));
    let viewport = window.viewport_size();
    let mut buttons = row().gap(px(12.)).mt(px(12.));
    for (id, text, suggested, enabled) in responses {
        let (bg, ink) = if suggested {
            (theme.primary, theme.primary_foreground)
        } else if destructive && id == "delete" {
            (theme.danger.opacity(0.15), theme.danger)
        } else {
            (theme.foreground.opacity(0.08), theme.foreground)
        };
        buttons = buttons.child(
            div()
                .id(id)
                .flex_1()
                .h(px(44.))
                .rounded(px(12.))
                .flex()
                .items_center()
                .justify_center()
                .bg(bg)
                .text_color(ink)
                .font_weight(FontWeight::BOLD)
                .when(!enabled, |el| el.opacity(0.5))
                .when(enabled, |el| el.cursor_pointer())
                .child(text)
                .on_click(cx.listener(move |shell, _, window, cx| {
                    if enabled {
                        respond(shell, id, window, cx)
                    }
                })),
        );
    }
    let card = column()
        .w(px(if wide { 420. } else { 300. }))
        .max_h(px(viewport.height.into_f32_lossy() - 80.))
        .p(px(24.))
        .gap(px(10.))
        .rounded(px(14.))
        .bg(theme.list)
        .border_1()
        .border_color(theme.border)
        .shadow_lg()
        .child(
            div()
                .text_size(px(18.))
                .font_weight(FontWeight::BOLD)
                .text_center()
                .child(heading),
        )
        .child(
            div()
                .id("dialog-body")
                .flex()
                .flex_col()
                .gap(px(8.))
                .overflow_y_scroll()
                .children(content),
        )
        .child(buttons);
    Some(
        deferred(
            anchored().position(point(px(0.), px(0.))).child(
                div()
                    .id("dialog-backdrop")
                    .occlude()
                    .w(viewport.width)
                    .h(viewport.height)
                    .bg(gpui::hsla(0., 0., 0., 0.3))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(card),
            ),
        )
        .with_priority(2)
        .into_any_element(),
    )
}

trait Lossy {
    fn into_f32_lossy(self) -> f32;
}

impl Lossy for gpui::Pixels {
    fn into_f32_lossy(self) -> f32 {
        f32::from(self)
    }
}

/// A dialog's button pressed: what it sends sent, the dialog closed.
fn respond(shell: &mut Shell, id: &str, _window: &mut Window, cx: &mut Context<Shell>) {
    let Some(d) = shell.side.tasks.dialog.take() else {
        return;
    };
    shell.side.tasks.menu = None;
    cx.notify();
    if id == "cancel" {
        return;
    }
    let v = &mut shell.side.tasks.view;
    let asks = match d {
        Dialog::Change(t, name) => {
            let name = name.read(cx).value().to_string();
            v.save(&t, TaskChange::Name(name))
        }
        Dialog::Delete(t) => v.delete(&t),
        Dialog::Run(t, mut values, inputs) => {
            for (i, input) in inputs.iter().enumerate() {
                if let Some(input) = input {
                    values[i] = FormValue::Text(input.read(cx).value().to_string());
                }
            }
            if !core::form_valid(t.form(), &values) {
                shell.side.tasks.dialog = Some(Dialog::Run(t, values, inputs));
                return;
            }
            let inputs = core::form_inputs(t.form(), &values);
            v.run_with(&t, inputs)
        }
        Dialog::Trigger(f) => {
            let new = if f.push {
                NewTrigger::Push {
                    repo: f.repo.read(cx).value().to_string(),
                    branch: f.branch.read(cx).value().to_string(),
                }
            } else if !f.at_time {
                let n: i64 = f.amount.read(cx).value().trim().parse().unwrap_or(1);
                let m = if f.hours { n * 60 } else { n };
                NewTrigger::Every(m.clamp(core::MIN_EVERY, core::MAX_EVERY))
            } else {
                NewTrigger::At {
                    at: f.at.read(cx).value().to_string(),
                    days: (0..7).filter(|i| f.days[*i as usize]).collect(),
                }
            };
            let keys = core::payload(if f.push { "git_push" } else { "schedule" });
            let fills: BTreeMap<String, String> = f
                .task
                .form()
                .iter()
                .zip(&f.fills)
                .filter(|(_, k)| **k > 0)
                .map(|(field, k)| (field.name.clone(), keys[*k - 1].to_owned()))
                .collect();
            let mut all: Vec<core::Trigger> = f.task.triggers().to_vec();
            all.push(core::Trigger::from_new(&new, &fills));
            v.save(&f.task, TaskChange::Triggers(all))
        }
        Dialog::Inputs(t, rows) => {
            let types = core::field_types();
            let given: Vec<(String, String, String, String)> = rows
                .iter()
                .map(|r| {
                    (
                        r.name.read(cx).value().to_string(),
                        types[r.kind].0.to_owned(),
                        r.choices.read(cx).value().to_string(),
                        r.default.read(cx).value().to_string(),
                    )
                })
                .collect();
            v.save(&t, TaskChange::Form(core::form_fields(&given)))
        }
        Dialog::Bind(f) => {
            let binding = if id == "clear" {
                None
            } else {
                let choices = v
                    .choices
                    .as_ref()
                    .map(|(_, c)| c.clone())
                    .unwrap_or_default();
                let level = (f.effort > 0)
                    .then(|| f.efforts.get(f.effort - 1).cloned())
                    .flatten();
                let typed = f.entry.read(cx).value().to_string();
                core::binding_for(
                    &typed,
                    f.picked.as_ref(),
                    &choices,
                    level.as_deref(),
                    f.var.kind == "model",
                )
            };
            v.bind(&f.task, &f.var.name, binding)
        }
    };
    send(shell, asks, cx);
}

/// The tasks-sample scene's runs: scripts run once, three over (one done with its line, one failed with its line, one
/// with none) and one going, each run from the open chat.
fn sample_runs(from: Option<String>) -> Vec<core::Run> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0., |d| d.as_secs_f64());
    let run = |id: &str, status: &str, ago: f64, took: Option<f64>, description: Option<&str>| core::Run {
        id: id.into(),
        kind: "manual".into(),
        status: status.into(),
        started: now - ago,
        ended: took.map(|t| now - ago + t),
        description: description.map(str::to_owned),
        from: from.clone(),
        ..Default::default()
    };
    vec![
        run("s4", "running", 40., None, Some("Watch the nightly build and say when it's green")),
        run("s1", "done", 600., Some(12.), Some("Collect last night's crash reports onto the Bookmarks page")),
        run("s2", "failed", 2400., Some(3.), Some("Check the release feed has 0.1.57's checksums")),
        run("s3", "done", 7200., Some(1.), None),
    ]
}
