//! The Subagents page (schema/ui/Subagents.panel.json): the open chat's subagents, newest first, each under the one
//! that started it; a finished one greyed, then folded into Finished; a row opening into its page (its header), its
//! own transcript in the same inset cutout as the main chat (sidepanel's agent parts).

use std::rc::Rc;

use client_core::{
    copy::say,
    side_panel::{
        Page,
        rows::{FINISHED, Mark, Row, fold},
        work::describe,
    },
};
use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, Window, div, px,
};
use gpui_kit::ActiveTheme;

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, column, icon},
    },
    lists, widgets,
};

/// What the page keeps while another is shown (each chat's is in Side.lists).
#[derive(Default)]
pub struct State {}

/// The rows drawn as a list's, clickable (opening each one's page) unless they're moving.
fn rows_of(rows: &[Row], live: bool, metrics: Metrics, cx: &mut Context<Shell>) -> Vec<AnyElement> {
    let theme = cx.theme().clone();
    let lines = lists::lines_for(rows);
    rows.iter()
        .zip(lines)
        .enumerate()
        .map(|(i, (r, passing))| {
            let mut prefix = vec![];
            if r.depth > 0 {
                prefix.push(lists::tree_indent(r.depth, &passing, &theme));
            }
            prefix.insert(0, lists::mark(r.mark, &theme));
            // (the indent before the mark)
            if r.depth > 0 {
                prefix.swap(0, 1);
            }
            let body = lists::list_row(
                r.title.clone().into_any_element(),
                None,
                &r.line,
                prefix,
                vec![
                    icon("adwaita/go-next-symbolic.svg")
                        .text_color(theme.muted_foreground)
                        .into_any_element(),
                ],
                r.finished(),
                i == 0,
                metrics,
                &theme,
            );
            if !live {
                return body.into_any_element();
            }
            let id = r.id.clone();
            body.id(SharedString::from(format!("agent:{id}")))
                .cursor_pointer()
                .hover(|el| el.bg(theme.foreground.opacity(0.04)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let index = this
                        .side
                        .lists
                        .chats
                        .values()
                        .next()
                        .map(|_| i)
                        .unwrap_or(0);
                    this.side.lists.start_move(Page::Subagents, index, true);
                    lists::with(this, cx, |chat, _, _| chat.agent_shown = Some(id.clone()));
                    cx.notify();
                }))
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
    let now = std::time::Instant::now();
    let scene = shell.side.scene.clone();
    let drawn = lists::with(shell, cx, |chat, listing, _| {
        let rows = chat.work.agent_rows(listing);
        chat.agents_clock.see(&rows, now);
        for id in lists::scene_values(&scene, "age:") {
            if lists::scene_ask(&scene, chat, &format!("age:{id}")) {
                chat.agents_clock.age(id, FINISHED * 2);
            }
        }
        if lists::scene_ask(&scene, chat, "finished") {
            chat.agents_finished = true;
        }
        for id in lists::scene_values(&scene, "open:") {
            if rows.iter().any(|r| r.id == id)
                && lists::scene_ask(&scene, chat, &format!("open:{id}"))
            {
                chat.agent_shown = Some(id.to_owned());
            }
        }
        let folded = fold(rows, &chat.agents_clock, now);
        let detail = chat.agent_shown.clone().map(|id| {
            let mut task = chat.work.agent(&id).cloned().unwrap_or_default();
            // (its numbers, where its stream and notes didn't give them: from its own transcript)
            if !task.told_usage {
                task.usage = chat.subagents.usage();
            }
            let status = chat.work.status(&task, listing).to_owned();
            let index = folded.live.iter().position(|r| r.id == id).unwrap_or(0);
            (
                task.description
                    .clone()
                    .filter(|d| !d.is_empty())
                    .unwrap_or_else(|| say("side_panel.subagent", &[])),
                describe(&task, &status),
                Mark::of(&status),
                chat.subagents.blocks().to_vec(),
                index,
                id,
            )
        });
        (folded, chat.agents_finished, detail)
    });
    let Some((folded, open, detail)) = drawn else {
        return widgets::inset(column(), cx)
            .child(widgets::boxed_list(skin, metrics, &theme).child(lists::empty(say("side_panel.no_subagents", &[]), &theme)))
            .into_any_element();
    };
    lists::refold_at(shell, folded.due, cx);
    let moving = shell.side.lists.progress(Page::Subagents, cx.reduce_motion());
    if moving.is_some() {
        window.request_animation_frame();
    }
    // the list: live rows, then Finished (its header, its rows while it's open)
    let list = |cx: &mut Context<Shell>, live: bool| {
        let mut card = widgets::boxed_list(skin, metrics, &theme);
        if folded.live.is_empty() && folded.done.is_empty() {
            card = card.child(lists::empty(say("side_panel.no_subagents", &[]), &theme));
        }
        let mut page = widgets::inset(column().gap(px(8.)), cx);
        if !folded.live.is_empty() || folded.done.is_empty() {
            page = page.child(card.children(rows_of(&folded.live, live, metrics, cx)));
        }
        if !folded.done.is_empty() {
            page = page.child(
                lists::finished_header("agents-finished", open, &theme).cursor_pointer().on_click(cx.listener(
                    |this, _, _, cx| {
                        lists::with(this, cx, |chat, _, _| {
                            chat.agents_finished = !chat.agents_finished
                        });
                        cx.notify();
                    },
                )),
            );
            if open {
                page = page.child(
                    widgets::boxed_list(skin, metrics, &theme)
                        .children(rows_of(&folded.done, live, metrics, cx)),
                );
            }
        }
        page
    };
    let Some((title, info, mark, transcript, index, id)) = detail else {
        if let Some((m, t)) = moving
            && !m.opening
        {
            let rows = rows_of(&folded.live, false, metrics, cx);
            return lists::moving(
                rows,
                m.index,
                t,
                div().into_any_element(),
                lists::inside(skin, &theme),
                52.,
                700.,
            );
        }
        return div()
            .id("agents-list")
            .size_full()
            .overflow_y_scroll()
            .child(list(cx, true))
            .into_any_element();
    };
    // its page: its row as its header, its chat in the inset
    let item = lists::chat_item(shell);
    let to_pane = item.clone().map(|chat| {
        let call = id.clone();
        let task = shell.side.lists.chats.get(&chat).and_then(|c| Some(c.work.agent(&id)?.task_id.clone())).filter(|t| !t.is_empty());
        lists::icon_button("agent-pane", "adwaita/view-grid-symbolic.svg", say("side_panel.open_in_pane", &[]), &theme)
            .on_click(cx.listener(move |this, _, window, cx| this.agent_to_pane(chat.clone(), call.clone(), task.clone(), window, cx)))
            .into_any_element()
    });
    let header = widgets::detail_header_with(
        "agent-back",
        client_core::side_panel::BackTo::Subagents,
        Some(lists::mark(mark, &theme)),
        title,
        (!info.is_empty()).then_some(info),
        to_pane,
        metrics,
        &theme,
        cx.listener(move |this, _, _, cx| {
            this.side.lists.start_move(Page::Subagents, index, false);
            lists::with(this, cx, |chat, _, _| chat.agent_shown = None);
            cx.notify();
        }),
    )
    .min_h(px(52.));
    if let Some((m, t)) = moving
        && m.opening
    {
        let rows = rows_of(&folded.live, false, metrics, cx);
        return lists::moving(
            rows,
            m.index,
            t,
            header.into_any_element(),
            lists::inside(skin, &theme),
            52.,
            700.,
        );
    }
    let Some(item) = item else {
        return div().into_any_element();
    };
    let whose = lists::Whose::Agent(id);
    let mut talk = lists::thread(shell, &item, &whose, cx);
    if let Some(words) = lists::scene_values(&scene, "find:").first()
        && !transcript.is_empty()
        && lists::with(shell, cx, |chat, _, _| chat.scened.insert("find".into())) == Some(true)
    {
        let find = lists::find_in(shell, &item, &whose, &talk, window, cx);
        find.update(cx, |find, cx| find.look_for(words, window, cx));
        talk.find = Some(find);
    }
    let blocks = lists::transcript_blocks(
        shell,
        &transcript,
        1_000_000,
        // (the panel's, less its sides, the inset's right gap and its edges)
        shell.panel_width_now() - 16. - 6. - 2.,
        metrics,
        talk.find.as_ref().map(|find| (find, &talk.scroll)),
        None,
        window,
        cx,
    );
    column()
        .size_full()
        .child(header)
        .child(
            lists::inside(skin, &theme)
                .flex_1()
                .mt(px(6.))
                .mr(px(6.))
                .min_h_0()
                .track_focus(&talk.focus)
                .children(talk.find)
                .child(
                    div()
                        .id("agent-transcript")
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .overflow_y_scroll()
                        .track_scroll(&talk.scroll)
                        .py(px(12.))
                        .children(blocks),
                ),
        )
        .into_any_element()
}

/// Whether a subagent of the open chat is running (the panel opens on Subagents then).
pub fn running(shell: &Shell) -> bool {
    let Some(item) = lists::chat_item(shell) else {
        return false;
    };
    let listing = shell.current();
    shell
        .side
        .lists
        .chats
        .get(&item)
        .is_some_and(|chat| chat.work.running(listing).0 > 0)
}

impl Shell {
    /// A subagent's card's View: the side panel opened on Subagents, on that subagent's page;
    /// one the panel doesn't list (yet), its list.
    pub(in crate::shell) fn view_agent(&mut self, tool_use_id: &str, cx: &mut Context<Shell>) {
        lists::with(self, cx, |chat, listing, _| {
            let known = chat.work.agent_rows(listing).iter().any(|r| r.id == tool_use_id);
            chat.agent_shown = known.then(|| tool_use_id.to_owned());
        });
        self.show_page(Page::Subagents, cx);
    }
}
