//! The Processes page (schema/ui/Processes.panel.json): the open chat's background processes, newest first, as tall
//! and wide as Subagents' rows; each its status, what it is (Claude's words, else its command's first line as code,
//! coloured), stop while it runs, and its command and output's tail opening under its line (⌄) or filling the page
//! (⤢) (sidepanel's process parts, toolcards.ProcessRow). A finished one greys, then folds into Finished.

use std::rc::Rc;

use client_core::{
    copy::say,
    side_panel::{
        Page, code,
        rows::{FINISHED, Mark, Row, fold},
        work,
    },
};
use gpui::{
    AnyElement, Context, HighlightStyle, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, StyledText, Window, div,
    prelude::FluentBuilder, px, rgb,
};
use gpui_kit::{ActiveTheme, Theme};

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, column, icon, row},
    },
    lists, widgets,
};

#[derive(Default)]
pub struct State {}

/// What's drawn of one process.
struct Shown {
    row: Row,
    open: bool,
    command: String,
    output: String,
}

/// A title's text alone (its row cuts it short), coloured as the shell's code if it's a command.
fn title_text(text: &str, is_code: bool, theme: &Theme) -> AnyElement {
    if !is_code {
        return text.to_owned().into_any_element();
    }
    let highlights = code::spans(text, "bash", theme.mode.is_dark())
        .into_iter()
        .map(|(a, b, [r, g, bl])| {
            let color = rgb(((r as u32) << 16) | ((g as u32) << 8) | bl as u32).into();
            (
                a..b,
                HighlightStyle {
                    color: Some(color),
                    ..Default::default()
                },
            )
        })
        .collect::<Vec<_>>();
    StyledText::new(text.to_owned())
        .with_highlights(highlights)
        .into_any_element()
}

/// A block of code (its command, its output), as the chat's code boxes are.
fn code_box(text: &str, lang: &str, metrics: Metrics, theme: &Theme) -> AnyElement {
    let code = text.trim_end().to_owned();
    let copied = code.clone();
    // (its text, then in its corner its language and Copy, as the chat's code blocks have them)
    row()
        .items_start()
        .rounded(px(metrics.code))
        .bg(theme.foreground.opacity(0.06))
        .p(px(8.))
        .gap(px(6.))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(metrics.mono))
        .child(
            div()
                .id(SharedString::from(format!("code:{lang}:{}", code.len())))
                .flex_1()
                .min_w_0()
                .overflow_x_scroll()
                .whitespace_nowrap()
                .child(code),
        )
        .child(
            row()
                .flex_none()
                .gap(px(4.))
                .text_size(px(11.))
                .text_color(theme.muted_foreground)
                .child(lang.to_owned())
                .child(
                    div()
                        .id(SharedString::from(format!("copy:{lang}:{}", copied.len())))
                        .cursor_pointer()
                        .child(
                            icon("adwaita/edit-copy-symbolic.svg")
                                .text_color(theme.muted_foreground),
                        )
                        .on_click(move |_, _, cx| {
                            cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()))
                        }),
                ),
        )
        .into_any_element()
}

/// Its command over its output's tail.
fn body(command: &str, output: &str, metrics: Metrics, theme: &Theme) -> gpui::Div {
    let output = if output.is_empty() {
        say("side_panel.no_output_yet", &[])
    } else {
        output.to_owned()
    };
    column()
        .gap(px(8.))
        .p(px(12.))
        .when(!command.is_empty(), |el| {
            el.child(code_box(command, "bash", metrics, theme))
        })
        .child(code_box(&output, "output", metrics, theme))
}

fn stop(shell: &Shell, task_id: String) {
    let Some(item) = lists::chat_item(shell) else {
        return;
    };
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    shell
        .runtime
        .spawn(async move { work::stop_task(&client, &item.id, &task_id).await });
}

fn rows_of(
    rows: &[Shown],
    live: bool,
    metrics: Metrics,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let theme = cx.theme().clone();
    rows.iter()
        .enumerate()
        .map(|(i, s)| {
            let id = s.row.id.clone();
            let mut suffix = Vec::new();
            if s.row.mark == Mark::Running {
                let tid = id.clone();
                suffix.push(
                    lists::icon_button(
                        SharedString::from(format!("stop:{id}")),
                        "adwaita/media-playback-stop-symbolic.svg",
                        say("side_panel.stop_process", &[]),
                        &theme,
                    )
                    .on_click(cx.listener(move |this, _, _, _| stop(this, tid.clone())))
                    .into_any_element(),
                );
            }
            let tid = id.clone();
            suffix.push(
                lists::icon_button(
                    SharedString::from(format!("toggle:{id}")),
                    if s.open {
                        "adwaita/list-remove-symbolic.svg"
                    } else {
                        "adwaita/pan-down-symbolic.svg"
                    },
                    say(
                        if s.open {
                            "side_panel.hide_output"
                        } else {
                            "side_panel.show_output"
                        },
                        &[],
                    ),
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    lists::with(this, cx, |chat, _, _| {
                        if !chat.procs_open.remove(&tid) {
                            chat.procs_open.insert(tid.clone());
                        }
                    });
                    cx.notify();
                }))
                .into_any_element(),
            );
            let tid = id.clone();
            suffix.push(
                lists::icon_button(
                    SharedString::from(format!("full:{id}")),
                    "adwaita/window-maximize-symbolic.svg",
                    say("side_panel.open_process", &[]),
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.side.lists.start_move(Page::Processes, i, true);
                    lists::with(this, cx, |chat, _, _| chat.proc_shown = Some(tid.clone()));
                    cx.notify();
                }))
                .into_any_element(),
            );
            let line = lists::list_row(
                title_text(&s.row.title, s.row.code, &theme),
                s.row.code.then(|| theme.mono_font_family.clone()),
                &s.row.line,
                vec![lists::mark(s.row.mark, &theme)],
                if live { suffix } else { Vec::new() },
                false,
                true,
                metrics,
                &theme,
            );
            let tid = id.clone();
            let line = line
                .id(SharedString::from(format!("proc:{id}")))
                .when(live, |el| {
                    el.cursor_pointer().on_click(cx.listener(move |this, _, _, cx| {
                        lists::with(this, cx, |chat, _, _| {
                            if !chat.procs_open.remove(&tid) {
                                chat.procs_open.insert(tid.clone());
                            }
                        });
                        cx.notify();
                    }))
                });
            column()
                .when(i > 0, |el| el.border_t_1().border_color(theme.border))
                .when(s.row.finished(), |el| el.opacity(0.55))
                .child(line)
                .when(s.open, |el| {
                    el.child(
                        body(&s.command, &s.output, metrics, &theme)
                            .border_t_1()
                            .border_color(theme.border)
                            .bg(theme.foreground.opacity(0.025)),
                    )
                })
                .into_any_element()
        })
        .collect()
}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    lists::poll_outputs(shell, cx);
    let now = std::time::Instant::now();
    let scene = shell.side.scene.clone();
    let mut unread = false;
    let drawn = lists::with(shell, cx, |chat, listing, _| {
        let rows = chat.work.process_rows(listing);
        chat.procs_clock.see(&rows, now);
        for id in lists::scene_values(&scene, "age:") {
            if rows.iter().any(|r| r.id == id)
                && lists::scene_ask(&scene, chat, &format!("age:{id}"))
            {
                chat.procs_clock.age(id, FINISHED * 2);
            }
        }
        if lists::scene_ask(&scene, chat, "finished") {
            chat.procs_finished = true;
        }
        for id in lists::scene_values(&scene, "open:") {
            if rows.iter().any(|r| r.id == id)
                && lists::scene_ask(&scene, chat, &format!("open:{id}"))
            {
                chat.procs_open.insert(id.to_owned());
            }
        }
        for id in lists::scene_values(&scene, "full:") {
            if rows.iter().any(|r| r.id == id)
                && lists::scene_ask(&scene, chat, &format!("full:{id}"))
            {
                chat.proc_shown = Some(id.to_owned());
            }
        }
        unread = rows.iter().any(|r| !chat.outputs.contains_key(&r.id));
        let folded = fold(rows, &chat.procs_clock, now);
        let shown = |row: Row| {
            let task = chat.work.task(&row.id).cloned().unwrap_or_default();
            Shown {
                open: chat.procs_open.contains(&row.id),
                command: chat.work.command(&task),
                output: chat.outputs.get(&row.id).cloned().unwrap_or_default(),
                row,
            }
        };
        let full = chat.proc_shown.clone().and_then(|id| {
            let index = folded.live.iter().position(|r| r.id == id).unwrap_or(0);
            let row = folded
                .live
                .iter()
                .chain(&folded.done)
                .find(|r| r.id == id)?
                .clone();
            Some((shown(row), index))
        });
        let live: Vec<Shown> = folded.live.into_iter().map(&shown).collect();
        let done: Vec<Shown> = folded.done.into_iter().map(&shown).collect();
        (live, done, folded.due, chat.procs_finished, full)
    });
    let Some((live, done, due, open, full)) = drawn else {
        return widgets::inset(column(), cx)
            .child(widgets::boxed_list(skin, metrics, &theme).child(lists::empty(say("side_panel.no_processes", &[]), &theme)))
            .into_any_element();
    };
    if unread {
        lists::read_outputs(shell, cx, false);
    }
    lists::refold_at(shell, due, cx);
    let moving = shell.side.lists.progress(Page::Processes);
    if moving.is_some() {
        window.request_animation_frame();
    }
    let card = |rows: Vec<AnyElement>, empty: bool| {
        widgets::boxed_list(skin, metrics, &theme)
            .overflow_hidden()
            .when(empty, |el| {
                el.child(lists::empty(say("side_panel.no_processes", &[]), &theme))
            })
            .children(rows)
    };
    let Some((s, index)) = full else {
        if let Some((m, t)) = moving
            && !m.opening
        {
            let rows = rows_of(&live, false, metrics, cx);
            return lists::moving(
                rows,
                m.index,
                t,
                div().into_any_element(),
                div().bg(theme.background),
                52.,
                700.,
            );
        }
        let mut page = widgets::inset(column().gap(px(8.)), cx);
        if !live.is_empty() || done.is_empty() {
            let rows = rows_of(&live, true, metrics, cx);
            page = page.child(card(rows, live.is_empty() && done.is_empty()));
        }
        if !done.is_empty() {
            page = page.child(
                lists::finished_header("procs-finished", open, &theme).cursor_pointer().on_click(cx.listener(
                    |this, _, _, cx| {
                        lists::with(this, cx, |chat, _, _| {
                            chat.procs_finished = !chat.procs_finished
                        });
                        cx.notify();
                    },
                )),
            );
            if open {
                let rows = rows_of(&done, true, metrics, cx);
                page = page.child(card(rows, false));
            }
        }
        return div()
            .id("procs-list")
            .size_full()
            .overflow_y_scroll()
            .child(page)
            .into_any_element();
    };
    // its page: its row as its header (status, what it is, how it stands, stop, back), its command and output under
    let tid = s.row.id.clone();
    let header = row()
        .h(px(52.))
        .gap(px(6.))
        .pl(px(15.))
        .pr(px(21.))
        .child(lists::mark(s.row.mark, &theme))
        .child(
            column()
                .flex_1()
                .ml(px(6.))
                .gap(px(2.))
                .child(
                    row().w_full().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when(s.row.code, |el| {
                                el.font_family(theme.mono_font_family.clone())
                            })
                            .child(title_text(&s.row.title, s.row.code, &theme)),
                    ),
                )
                .when(!s.row.line.is_empty(), |el| {
                    el.child(
                        div()
                            .text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground)
                            .child(s.row.line.clone()),
                    )
                }),
        )
        .when(s.row.mark == Mark::Running, |el| {
            el.child(
                lists::icon_button(
                    "proc-stop",
                    "adwaita/media-playback-stop-symbolic.svg",
                    say("side_panel.stop_process", &[]),
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, _| stop(this, tid.clone()))),
            )
        })
        .child(
            lists::icon_button(
                "proc-back",
                "adwaita/go-previous-symbolic.svg",
                say("side_panel.all_processes", &[]),
                &theme,
            )
            .on_click(cx.listener(move |this, _, _, cx| {
                this.side.lists.start_move(Page::Processes, index, false);
                lists::with(this, cx, |chat, _, _| chat.proc_shown = None);
                cx.notify();
            })),
        );
    if let Some((m, t)) = moving
        && m.opening
    {
        let rows = rows_of(&live, false, metrics, cx);
        return lists::moving(
            rows,
            m.index,
            t,
            header.into_any_element(),
            div(),
            52.,
            700.,
        );
    }
    column()
        .size_full()
        .child(header)
        .child(
            div()
                .id("proc-page")
                .flex_1()
                .mt(px(6.))
                .mr(px(6.))
                .overflow_y_scroll()
                .child(body(&s.command, &s.output, metrics, &theme)),
        )
        .into_any_element()
}

/// What a Bot's agent runs in the background, as its host lists it (its session's commands): Rotate Anyway's list
/// (BaudeInternal#616), drawn as this page's rows (a spinner, its command coloured as code, how long ago it started),
/// each with its Stop where the host takes control, gone once clicked (asked). None where the host lists none.
pub fn running_rows(
    shell: &Shell,
    item: &client_core::state::HostItem,
    asked: &std::collections::BTreeSet<String>,
    alert: usize,
    cx: &mut Context<Shell>,
) -> Option<AnyElement> {
    let (commands, control) = shell.network.read(|app| {
        let commands: Vec<_> = app
            .session(item)
            .and_then(|s| s.commands.clone())
            .unwrap_or_default()
            .into_iter()
            .filter(|c| c.background == Some(true))
            .collect();
        let control = app
            .hosts
            .remotes
            .get(&item.host)
            .and_then(|r| r.info.as_ref().and_then(|i| i.ops.clone()))
            .is_none_or(|ops| ops.iter().any(|o| o == "control"));
        (commands, control)
    });
    if commands.is_empty() {
        return None;
    }
    let theme = cx.theme().clone();
    let metrics = Metrics::of(&shell.package);
    let rows = commands.into_iter().enumerate().map(|(i, c)| {
        let id = c.id.clone();
        let mut suffix = Vec::new();
        if control && !id.is_empty() && !asked.contains(&id) {
            let (tid, item) = (id.clone(), item.clone());
            suffix.push(
                lists::icon_button(
                    SharedString::from(format!("rotate-stop:{id}")),
                    "adwaita/media-playback-stop-symbolic.svg",
                    say("side_panel.stop_process", &[]),
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Some(super::super::area::Overlay::Alert {
                        action: super::super::area::AlertAction::RotateAnyway { asked, .. },
                        ..
                    }) = this.area.overlays.get_mut(alert)
                    {
                        asked.insert(tid.clone());
                    }
                    if let Some(client) = this.network.client(&item.host) {
                        let (sid, tid) = (item.id.clone(), tid.clone());
                        this.runtime
                            .spawn(async move { work::stop_task(&client, &sid, &tid).await });
                    }
                    cx.notify();
                }))
                .into_any_element(),
            );
        }
        let what = c.what.clone().unwrap_or_default();
        let line = c
            .since
            .as_ref()
            .and_then(serde_json::Number::as_f64)
            .map(client_core::side_panel::signal::ago)
            .unwrap_or_default();
        lists::list_row(
            title_text(&what, true, &theme),
            Some(theme.mono_font_family.clone()),
            &line,
            vec![lists::mark(Mark::Running, &theme)],
            suffix,
            false,
            i == 0,
            metrics,
            &theme,
        )
        .into_any_element()
    });
    Some(
        column()
            .w_full()
            .rounded(px(metrics.code))
            .border_1()
            .border_color(theme.border)
            .children(rows)
            .into_any_element(),
    )
}
