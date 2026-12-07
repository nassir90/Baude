//! What the Subagents, Processes, Side questions and Artifacts pages share: each chat's background work read from what
//! its host relays (client_core::side_panel::work), kept per chat while another's shown (sidepanel's "state kept per
//! page"), its subagents' files fetched as they change, its processes' output read each second while they run, and
//! the rows' pieces (status mark, tree lines, Finished, a row opening into its page).

use std::{
    collections::{HashMap, HashSet},
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    desktop_gpui::{ChatBlock, ChatHistory},
    side_panel::{
        Page,
        rows::{Clock, Mark, Row, tree_lines},
        side_questions::ChatQuestions,
        work::{self, Subagents, Work},
    },
    state::{HostItem, Transcript},
    wire::types::Session,
};
use gpui::{
    AnyElement, Context, Entity, InteractiveElement, IntoElement, ParentElement, Styled, Window,
    div, prelude::FluentBuilder, px, relative,
};
use gpui_component::{ActiveTheme, Theme, input::InputState, spinner::Spinner};

use super::super::{
    Shell,
    skin::Skin,
    view::{Metrics, column, icon, row},
};

/// One chat's background work and what its pages keep for it.
#[derive(Default)]
pub struct ChatWork {
    pub work: Work,
    pub subagents: Subagents,
    fetching: bool,
    pub agents_clock: Clock,
    pub procs_clock: Clock,
    pub agent_shown: Option<String>,
    pub agents_finished: bool,
    pub procs_finished: bool,
    pub procs_open: HashSet<String>,
    pub proc_shown: Option<String>,
    pub outputs: HashMap<String, String>,
    pub questions: ChatQuestions,
    pub scened: HashSet<String>,
    /// Each side question's own box.
    pub inputs: HashMap<u64, Entity<InputState>>,
}

/// A row opening into its page, or its page closing back into it (panels.ExpandStack): which page, from which row
/// (its place in the list), when it started, and which way.
#[derive(Clone, Copy)]
pub struct Move {
    pub page: Page,
    pub index: usize,
    pub at: Instant,
    pub opening: bool,
}

pub const MOVE: Duration = Duration::from_millis(260);

#[derive(Default)]
pub struct Lists {
    pub chats: HashMap<HostItem, ChatWork>,
    pub moving: Option<Move>,
    /// The box over Side questions' list.
    pub ask: Option<Entity<InputState>>,
    /// The chat whose draft the ask box holds.
    pub ask_chat: Option<HostItem>,
    polling: bool,
    refold: Option<Instant>,
}

impl Lists {
    /// How far a move is (0 to 1, eased), None once it's over.
    pub fn progress(&mut self, page: Page) -> Option<(Move, f32)> {
        let m = self.moving.filter(|m| m.page == page)?;
        let t = m.at.elapsed().as_secs_f32() / MOVE.as_secs_f32();
        if t >= 1. {
            self.moving = None;
            return None;
        }
        let eased = 1. - (1. - t).powi(3);
        Some((m, if m.opening { eased } else { 1. - eased }))
    }

    pub fn start_move(&mut self, page: Page, index: usize, opening: bool) {
        self.moving = Some(Move {
            page,
            index,
            at: Instant::now(),
            opening,
        });
    }
}

/// The open chat (one its host's listed).
pub fn chat_item(shell: &Shell) -> Option<HostItem> {
    shell
        .view
        .selected_chat
        .clone()
        .filter(|item| !item.host.is_empty())
}

/// f given the open chat's work (read up to what's come of it), its listing and its key.
pub fn with<R>(
    shell: &mut Shell,
    cx: &mut Context<Shell>,
    f: impl FnOnce(&mut ChatWork, Option<&Session>, &HostItem) -> R,
) -> Option<R> {
    let item = chat_item(shell)?;
    let listing = shell.current().cloned();
    let network = &shell.network;
    let chat = shell.side.lists.chats.entry(item.clone()).or_default();
    network.read(|app| {
        if let Some(transcript) = app
            .hosts
            .remotes
            .get(&item.host)
            .and_then(|r| r.transcripts.get(&item.id))
        {
            chat.work.update(transcript);
        }
    });
    let stamp = listing
        .as_ref()
        .and_then(|l| l.subagents.as_ref())
        .map(|n| n.to_string());
    if stamp.is_some()
        && stamp.as_deref() != Some("0")
        && stamp != chat.subagents.stamp
        && !chat.fetching
    {
        chat.fetching = true;
        chat.subagents.stamp = stamp;
        let have = chat.subagents.have();
        fetch_subagents(shell, item.clone(), have, cx);
    }
    let chat = shell.side.lists.chats.get_mut(&item)?;
    Some(f(chat, listing.as_ref(), &item))
}

fn fetch_subagents(
    shell: &Shell,
    item: HostItem,
    have: serde_json::Value,
    cx: &mut Context<Shell>,
) {
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    let id = item.id.clone();
    let task = shell
        .runtime
        .spawn(async move { work::fetch_subagents(&client, &id, have).await });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            if let Some(chat) = this.side.lists.chats.get_mut(&item) {
                chat.fetching = false;
                if let Ok(Ok(replies)) = result {
                    for reply in &replies {
                        chat.subagents.take(reply);
                    }
                    let files = std::mem::take(&mut chat.subagents);
                    chat.work.take_subagents(&files);
                    chat.subagents = files;
                }
            }
            cx.notify();
        });
    })
    .detach();
}

/// Their processes' output read again each second while the panel shows Processes (poll_output); started once.
pub fn poll_outputs(shell: &mut Shell, cx: &mut Context<Shell>) {
    if shell.side.lists.polling {
        return;
    }
    shell.side.lists.polling = true;
    cx.spawn(async move |weak, cx| {
        loop {
            cx.background_executor().timer(Duration::from_secs(1)).await;
            let gone = weak
                .update(cx, |this, cx| {
                    if this.view.side_panel_open && this.side.page == Page::Processes {
                        read_outputs(this, cx, false);
                    }
                })
                .is_err();
            if gone {
                break;
            }
        }
    })
    .detach();
}

/// The open chat's processes' output read: those running and those never read (all: every one).
pub fn read_outputs(shell: &mut Shell, cx: &mut Context<Shell>, all: bool) {
    let Some((asks, item)) = with(shell, cx, |chat, listing, item| {
        let asks: Vec<(String, String)> = chat
            .work
            .tasks
            .iter()
            .filter(|t| !t.is_agent())
            .filter(|t| {
                all || chat.work.status(t, listing) == "running"
                    || !chat.outputs.contains_key(&t.task_id)
            })
            .filter_map(|t| Some((t.task_id.clone(), t.output_file.clone()?)))
            .collect();
        // (asked once: not again till it's answered, however often it's drawn meanwhile)
        for (tid, _) in &asks {
            chat.outputs.entry(tid.clone()).or_default();
        }
        (asks, item.clone())
    }) else {
        return;
    };
    if asks.is_empty() {
        return;
    }
    let client = shell.network.client(&item.host);
    let session = item.id.clone();
    let task = shell.runtime.spawn(async move {
        let mut out = Vec::new();
        for (tid, path) in asks {
            out.push((
                tid,
                work::output_tail(client.as_ref(), &session, &path).await,
            ));
        }
        out
    });
    cx.spawn(async move |weak, cx| {
        let Ok(tails) = task.await else { return };
        let _ = weak.update(cx, |this, cx| {
            if let Some(chat) = this.side.lists.chats.get_mut(&item) {
                let mut changed = false;
                for (tid, text) in tails {
                    if chat.outputs.get(&tid) != Some(&text) {
                        chat.outputs.insert(tid, text);
                        changed = true;
                    }
                }
                if changed {
                    cx.notify();
                }
            }
        });
    })
    .detach();
}

/// A redraw when the next row folds into Finished.
pub fn refold_at(shell: &mut Shell, due: Option<Duration>, cx: &mut Context<Shell>) {
    let Some(due) = due else { return };
    let when = Instant::now() + due + Duration::from_secs(1);
    if shell
        .side
        .lists
        .refold
        .is_some_and(|at| at <= when && at > Instant::now())
    {
        return;
    }
    shell.side.lists.refold = Some(when);
    cx.spawn(async move |weak, cx| {
        cx.background_executor()
            .timer(due + Duration::from_secs(1))
            .await;
        let _ = weak.update(cx, |_, cx| cx.notify());
    })
    .detach();
}

/// Whether the scenes asked ask of the pages (--scene) and it's not been acted on in this chat yet: marked done.
pub fn scene_ask(scene: &[String], chat: &mut ChatWork, ask: &str) -> bool {
    scene.iter().any(|s| s == ask) && chat.scened.insert(ask.to_owned())
}

pub fn scene_values<'a>(scene: &'a [String], prefix: &str) -> Vec<&'a str> {
    scene
        .iter()
        .filter_map(|s| s.strip_prefix(prefix))
        .collect()
}

// ------------------------------------------------------------------------------------------------- row pieces --

/// A row's status mark in its 16px slot: a spinner while it runs, ✓, grey ✕ (interrupted) or red ✕.
pub fn mark(mark: Mark, theme: &Theme) -> AnyElement {
    let slot = div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match mark {
        Mark::Running => slot
            .child(Spinner::new().color(theme.muted_foreground))
            .into_any_element(),
        Mark::Done => slot
            .child(icon("adwaita/object-select-symbolic.svg").text_color(theme.success))
            .into_any_element(),
        Mark::Interrupted => slot
            .child(icon("adwaita/process-stop-symbolic.svg").text_color(theme.muted_foreground))
            .into_any_element(),
        Mark::Failed => slot
            .child(icon("adwaita/window-close-symbolic.svg").text_color(theme.danger))
            .into_any_element(),
    }
}

/// How far in a nested row is per level (TreeList.INDENT).
pub const INDENT: f32 = 18.;

/// A nested row's indent with its tree lines (TreeList's: down from under each starter's mark, a corner across to the
/// row); passing: whether a line goes on past this row, at each level.
pub fn tree_indent(depth: usize, passing: &[bool], theme: &Theme) -> AnyElement {
    let color = theme.foreground.opacity(0.3);
    let mut area = div()
        .relative()
        .flex_none()
        .w(px(depth as f32 * INDENT - 6.))
        .h_full();
    for level in 1..=depth {
        let x = (level - 1) as f32 * INDENT + 8.;
        let on = passing.get(level - 1).copied().unwrap_or(false);
        if level < depth {
            if on {
                area = area.child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top_0()
                        .bottom_0()
                        .w(px(1.))
                        .bg(color),
                );
            }
        } else {
            area = area
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .top_0()
                        .w(px(1.))
                        .when(on, |el| el.bottom_0())
                        .when(!on, |el| el.h(relative(0.5)))
                        .bg(color),
                )
                .child(
                    div()
                        .absolute()
                        .left(px(x))
                        .right(px(-8.))
                        .top(relative(0.5))
                        .h(px(1.))
                        .bg(color),
                );
        }
    }
    area.into_any_element()
}

pub fn lines_for(rows: &[Row]) -> Vec<Vec<bool>> {
    tree_lines(rows)
}

/// A list row's height (an Adwaita action row's: its title and one line).
pub const ROW_H: f32 = 58.;

/// A row's body: [prefix] title over its line [suffix], at an action row's padding; greyed once finished.
pub fn list_row(
    title: AnyElement,
    title_font: Option<gpui::SharedString>,
    line: &str,
    prefix: Vec<AnyElement>,
    suffix: Vec<AnyElement>,
    finished: bool,
    first: bool,
    metrics: Metrics,
    theme: &Theme,
) -> gpui::Div {
    row()
        .w_full()
        .min_h(px(ROW_H - 8.))
        .px(px(12.))
        .gap(px(12.))
        .when(!first, |el| el.border_t_1().border_color(theme.border))
        .when(finished, |el| el.opacity(0.55))
        .children(prefix)
        .child(
            column()
                .flex_1()
                .py(px(8.))
                .gap(px(2.))
                .justify_center()
                // (each line a row's flex child: a text cut short measured in a column comes out as nothing but "…")
                .child(
                    row().w_full().child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .when_some(title_font, |el, font| el.font_family(font))
                            .child(title),
                    ),
                )
                .when(!line.is_empty(), |el| {
                    el.child(
                        row().w_full().child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(metrics.caption))
                                .text_color(theme.muted_foreground)
                                .child(line.to_owned()),
                        ),
                    )
                }),
        )
        // (its buttons side by side, as an action row's suffixes: not the row's gap between them)
        .when(!suffix.is_empty(), |el| {
            el.child(row().flex_none().gap(px(2.)).children(suffix))
        })
}

/// Finished's header (markdownview.group_header, as the sidebar's groups and the Inbox's Dismissed): its name, and an
/// arrow just right of it that folds it, shown while the pointer's on it or while it's folded.
pub fn finished_header(id: &'static str, open: bool, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let group: gpui::SharedString = format!("{id}-group").into();
    row()
        .id(id)
        .group(group.clone())
        .gap(px(2.))
        .px(px(2.))
        .cursor_pointer()
        .child(say("meta.finished", &[]))
        .child(
            div()
                .size(px(20.))
                .flex()
                .items_center()
                .justify_center()
                .opacity(if open { 0. } else { 0.75 })
                .group_hover(group, |el| el.opacity(0.75))
                .child(
                    icon(if open {
                        "adwaita/pan-down-symbolic.svg"
                    } else {
                        "adwaita/pan-end-symbolic.svg"
                    })
                    .text_color(theme.foreground),
                ),
        )
}

/// A page's blank line, inside its list (sidepanel._empty).
pub fn empty(text: String, theme: &Theme) -> AnyElement {
    div()
        .py(px(24.))
        .flex()
        .justify_center()
        .text_color(theme.muted_foreground)
        .child(text)
        .into_any_element()
}

/// A flat icon button (a row's suffix, a header's back).
pub fn icon_button(
    id: impl Into<gpui::ElementId>,
    path: &'static str,
    tip: String,
    theme: &Theme,
) -> gpui_component::button::Button {
    use gpui_component::Sizable;
    use gpui_component::button::{Button, ButtonVariants};
    Button::new(id)
        .ghost()
        .small()
        .tooltip(tip)
        .child(icon(path).text_color(theme.foreground))
}

/// The darker inside (a chat's): where a subagent's or side question's thread is set, as the main chat is.
pub fn inside(skin: &Skin, theme: &Theme) -> gpui::Div {
    let pane = skin.look.glass.filter(|_| skin.scened()).map(|g| g.pane);
    column()
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border)
        .overflow_hidden()
        .bg(match pane {
            Some(pane) => theme.list.opacity(pane),
            None => theme.list,
        })
}

/// A transcript's blocks drawn as the main chat draws them (view::transcript_item), from base on in its disclosure
/// keys (so they're its own, not the main chat's).
pub fn transcript(
    shell: &Shell,
    transcript: &Transcript,
    base: usize,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let history = ChatHistory::read(transcript);
    let entity = cx.entity().downgrade();
    let dark = cx.theme().mode.is_dark();
    history
        .blocks
        .iter()
        .enumerate()
        .map(|(i, block): (usize, &ChatBlock)| {
            super::super::view::transcript_item(
                block,
                base + i,
                &shell.disclosed,
                &entity,
                metrics,
                dark,
                window,
                cx,
            )
        })
        .collect()
}

/// The move between a list and a row's page (ExpandStack): rows above pushed up off it, those below down, the row
/// going up to be the header, the square growing under it from the row's foot. rows: the list's, drawn; index: the
/// row's; t: 0 the list, 1 the page.
pub fn moving(
    rows: Vec<AnyElement>,
    index: usize,
    t: f32,
    header: AnyElement,
    square: gpui::Div,
    header_h: f32,
    height: f32,
) -> AnyElement {
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let mut layer = div().relative().size_full().overflow_hidden();
    let row_top = 10. + index as f32 * ROW_H;
    for (i, el) in rows.into_iter().enumerate() {
        let top = 10. + i as f32 * ROW_H;
        let y = if i < index {
            top - t * (row_top + ROW_H)
        } else if i > index {
            top + t * height
        } else {
            lerp(top, 0.)
        };
        let fade = if i == index {
            (1. - t * 1.6).clamp(0., 1.)
        } else {
            1.
        };
        layer = layer.child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(y))
                .h(px(ROW_H))
                .opacity(fade)
                .child(el),
        );
    }
    let sq_top = lerp(row_top + ROW_H, header_h);
    layer = layer
        .child(
            square
                .absolute()
                .left_0()
                .right_0()
                .top(px(sq_top))
                .h(px(lerp(0., height - header_h)))
                .into_any_element(),
        )
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(lerp(row_top + (ROW_H - header_h) / 2., 0.)))
                .h(px(header_h))
                .opacity((t * 1.6 - 0.6).clamp(0., 1.))
                .child(header),
        );
    layer.into_any_element()
}

/// The open chat's subagents and processes running, said as the status bar says them, and the tooltip.
pub fn running_said(shell: &mut Shell, cx: &mut Context<Shell>) -> Option<(String, String)> {
    with(shell, cx, |chat, listing, _| {
        let (agents, procs) = chat.work.running(listing);
        if agents + procs == 0 {
            return None;
        }
        let mut parts = Vec::new();
        if procs > 0 {
            parts.push(say("status_bar.processes", &[("n", (procs as u64).into())]));
        }
        if agents > 0 {
            parts.push(say(
                "status_bar.subagents",
                &[("n", (agents as u64).into())],
            ));
        }
        let said = say("status_bar.running", &[("tasks", parts.join(" · ").into())]);
        let mut tip = vec![said.clone()];
        tip.extend(chat.work.running_names(listing));
        tip.push(say("status_bar.open_panel", &[]));
        Some((said, tip.join("\n")))
    })
    .flatten()
}
