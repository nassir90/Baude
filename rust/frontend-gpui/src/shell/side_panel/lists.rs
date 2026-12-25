//! What the Subagents, Processes, Side questions and Artifacts pages share: each chat's background work read from what
//! its host relays (client_core::side_panel::work), kept per chat while another's shown ("state kept per
//! page"), its subagents' files fetched as they change, its processes' output read each second while they run, and
//! the rows' pieces (status mark, tree lines, Finished, a row opening into its page).

use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    history::{ChatBlock, ChatHistory},
    side_panel::{
        Page,
        rows::{Clock, Row, tree_lines},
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
use gpui_kit::{ActiveTheme, Theme, input::InputState};

pub use frontend_gpui::ui::{inside, mark};
use frontend_gpui::chat_find::{ChatFind, Scroller};
use super::super::{
    Shell,
    view::{Metrics, column, flat, icon, row},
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
    /// The conversations its pages have shown.
    pub threads: HashMap<Whose, Thread>,
}

/// Whose conversation a page shows: a side question's (its key), or a subagent's.
#[derive(Clone, PartialEq, Eq, Hash)]
pub enum Whose {
    Question(u64),
    Agent(String),
}

/// A conversation shown in the panel: whether it has the keys, its scroll while it fills the page, its find bar while
/// that's open.
#[derive(Clone)]
pub struct Thread {
    pub focus: gpui::FocusHandle,
    pub scroll: gpui::ScrollHandle,
    pub find: Option<Entity<ChatFind>>,
}

/// The open chat's conversation, as its page keeps it.
pub fn thread(shell: &mut Shell, item: &HostItem, whose: &Whose, cx: &mut Context<Shell>) -> Thread {
    let threads = &mut shell.side.lists.chats.entry(item.clone()).or_default().threads;
    threads
        .entry(whose.clone())
        .or_insert_with(|| Thread { focus: cx.focus_handle(), scroll: gpui::ScrollHandle::new(), find: None })
        .clone()
}

/// The open chat's conversation in the panel that has the keys.
fn focused(shell: &Shell, window: &Window, cx: &Context<Shell>) -> Option<(HostItem, Whose, Thread)> {
    let item = chat_item(shell)?;
    let threads = &shell.side.lists.chats.get(&item)?.threads;
    let (whose, thread) = threads.iter().find(|(_, t)| t.focus.contains_focused(window, cx))?;
    Some((item, whose.clone(), thread.clone()))
}

/// ⌘F in one of the panel's conversations: its bar opened. false: none has the keys.
pub fn open_find(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) -> bool {
    let Some((item, whose, thread)) = focused(shell, window, cx) else { return false };
    find_in(shell, &item, &whose, &thread, window, cx);
    true
}

/// A conversation's find bar opened (the scene's too: whether it has the keys or not).
pub fn find_in(
    shell: &mut Shell, item: &HostItem, whose: &Whose, thread: &Thread, window: &mut Window, cx: &mut Context<Shell>,
) -> Entity<ChatFind> {
    let selected = gpui_kit::text::selected_text_view(window.window_handle().window_id(), cx).map(|(_, text)| text);
    let find = ChatFind::open(thread.find.as_ref(), Scroller::Page(thread.scroll.clone()), selected, window, cx, |shell: &mut Shell, gone| {
        for thread in shell.side.lists.chats.values_mut().flat_map(|c| c.threads.values_mut()) {
            thread.find.take_if(|f| f == gone);
        }
    });
    if let Some(kept) = shell.side.lists.chats.get_mut(item).and_then(|c| c.threads.get_mut(whose)) {
        kept.find = Some(find.clone());
    }
    find
}

/// Esc in one of the panel's conversations: its find closed, else what's being reverted put back, else its answer
/// stopped. false: none has the keys, or nothing's left of that to do.
pub fn escape(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) -> bool {
    let Some((item, whose, thread)) = focused(shell, window, cx) else { return false };
    if let Some(find) = thread.find {
        find.update(cx, |find, cx| find.close(window, cx));
        return true;
    }
    match whose {
        Whose::Question(key) => super::side_questions::escape(shell, &item, key, cx),
        Whose::Agent(_) => false,
    }
}

impl ChatWork {
    /// What's read again as its pages are next shown, let go of: its transcript was, this chat left a while ago. What
    /// you did there stays (its side questions and drafts, what's open, when what finished did). Not while its
    /// subagents are being asked for: what comes is only what's new since those held.
    fn let_go(&mut self) {
        if !self.fetching {
            self.work = Work::default();
            self.subagents = Subagents::default();
            self.outputs = HashMap::new();
        }
    }
}

/// A row opening into its page, or its page closing back into it: which page, from which row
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
    /// The side questions' list's scroll (a thread open under its line is in it).
    pub page: gpui::ScrollHandle,
    /// The chat whose draft the ask box holds.
    pub ask_chat: Option<HostItem>,
    polling: bool,
    refold: Option<Instant>,
}

impl Lists {
    /// How far a move is (0 to 1, eased), None once it's over (still, the system set to reduce motion: at once).
    pub fn progress(&mut self, page: Page, still: bool) -> Option<(Move, f32)> {
        let m = self.moving.filter(|m| m.page == page)?;
        let t = m.at.elapsed().as_secs_f32() / MOVE.as_secs_f32();
        if t >= 1. || still {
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
            && chat.work.update(transcript)
        {
            chat.work.take_subagents(&chat.subagents);
        }
    });
    // (the transcript of the one subagent whose page is open: let go as it's shut, or another chat's opened)
    let shown = chat.agent_shown.as_deref();
    let task = shown.and_then(|id| chat.work.agent(id)).map(|t| t.task_id.as_str());
    chat.subagents.show(shown.map(|id| (id, task)));
    network.read(|app| {
        for (other, chat) in shell.side.lists.chats.iter_mut().filter(|(other, _)| **other != item) {
            chat.subagents.show(None);
            let transcript = app.hosts.remotes.get(&other.host).and_then(|r| r.transcripts.get(&other.id));
            if transcript.is_none_or(|t| t.held().is_none()) {
                chat.let_go();
            }
        }
    });
    fetch_subagents(shell, &item, listing.as_ref(), cx);
    let chat = shell.side.lists.chats.get_mut(&item)?;
    Some(f(chat, listing.as_ref(), &item))
}

/// What's new of the chat's subagents' files asked for, if anything is and it's not being asked already (its answer
/// draws the window, which asks for what's next).
fn fetch_subagents(shell: &mut Shell, item: &HostItem, listing: Option<&Session>, cx: &mut Context<Shell>) {
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    let Some(chat) = shell.side.lists.chats.get_mut(item).filter(|chat| !chat.fetching) else {
        return;
    };
    let stamp = listing.and_then(|l| l.subagents.as_ref()).map(|n| n.to_string());
    let Some(ask) = chat.subagents.ask(stamp.as_deref()) else {
        return;
    };
    chat.fetching = true;
    let (item, id) = (item.clone(), item.id.clone());
    let task = shell
        .runtime
        .spawn(async move { work::fetch_subagents(&client, &id, ask).await });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            if let Some(chat) = this.side.lists.chats.get_mut(&item) {
                chat.fetching = false;
                if let Ok(Ok(got)) = result {
                    chat.subagents.take(got);
                    chat.work.take_subagents(&chat.subagents);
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

/// Finished's header (as the sidebar's groups and the Inbox's Dismissed): its name, and an
/// arrow just right of it that folds it, shown while the pointer's on it or while it's folded.
pub fn finished_header(id: &'static str, open: bool, theme: &Theme) -> gpui::Stateful<gpui::Div> {
    let group: gpui::SharedString = format!("{id}-group").into();
    // (the whole row its hitbox, as a run of tool calls' line is, not only its name and arrow)
    row()
        .id(id)
        .w_full()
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

/// A page's blank line, inside its list.
pub fn empty(text: String, theme: &Theme) -> AnyElement {
    div()
        .py(px(24.))
        .w_full()
        .text_center()
        .text_color(theme.muted_foreground)
        .child(frontend_gpui::words::words(gpui::SharedString::from(format!("empty-{text}")), text))
        .into_any_element()
}

/// A flat icon button (a row's suffix, a header's back).
pub fn icon_button(
    id: impl Into<gpui::ElementId>,
    path: &'static str,
    tip: String,
    theme: &Theme,
) -> gpui_kit::button::Button {
    flat(id)
        .tooltip(tip)
        .child(icon(path).text_color(theme.foreground))
}


/// A transcript's blocks, as they're drawn.
pub fn blocks_of(transcript: &Transcript) -> Vec<Arc<ChatBlock>> {
    let blocks: Vec<Arc<ChatBlock>> = ChatHistory::read(transcript).blocks.into_iter().map(Arc::new).collect();
    client_core::history::grouped(&blocks, &[])
}

/// What's done with a message of yours in a conversation: which can be reverted (the block, its uuid), and how.
pub struct Reverts {
    pub own: std::collections::BTreeMap<usize, String>,
    pub revert: std::rc::Rc<dyn Fn(&mut Shell, &str, &mut Window, &mut Context<Shell>)>,
}

/// A conversation's blocks drawn as the main chat draws them (view::transcript_item), from base on in its disclosure
/// keys (so they're its own, not the main chat's), width wide. find: its bar, if it's open, and what scrolls it.
#[allow(clippy::too_many_arguments)]
pub fn transcript_blocks(
    shell: &Shell,
    blocks: &[Arc<ChatBlock>],
    base: usize,
    width: f32,
    metrics: Metrics,
    find: Option<(&Entity<ChatFind>, &gpui::ScrollHandle)>,
    reverts: Option<Reverts>,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Vec<AnyElement> {
    let entity = cx.entity().downgrade();
    let dark = cx.theme().mode.is_dark();
    if let Some((find, scroll)) = find {
        let said = blocks.iter().map(|block| super::super::find::said(block, &shell.disclosed));
        find.update(cx, |find, cx| find.read(Scroller::Page(scroll.clone()), said, false, window, cx));
    }
    blocks
        .iter()
        .enumerate()
        .map(|(i, block)| {
            let draw = |button: Option<AnyElement>, window: &mut Window, cx: &mut gpui::App| {
                super::super::view::transcript_item_beside(
                    &shell.skin, block, base + i, base + i, &shell.disclosed, &Default::default(), &entity, metrics, dark,
                    button, window, cx,
                )
            };
            let item = match reverts.as_ref().and_then(|r| Some((r, r.own.get(&i)?.clone()))) {
                Some((reverts, uuid)) => {
                    let (weak, revert) = (entity.clone(), std::rc::Rc::clone(&reverts.revert));
                    let id = gpui::SharedString::from(format!("side-turn-{uuid}"));
                    let pressed = move |window: &mut Window, cx: &mut gpui::App| {
                        let _ = weak.update(cx, |shell, cx| revert(shell, &uuid, window, cx));
                    };
                    frontend_gpui::own_turn::own_turn(id, metrics.body, pressed, window, cx, |button, window, cx| draw(Some(button), window, cx))
                }
                None => draw(None, window, cx),
            };
            let item = match find {
                Some((find, _)) => find.read(cx).mark(i, item, cx),
                None => item,
            };
            // (each as wide as the box it's in, said outright: its text measured unbounded wouldn't wrap)
            div()
                .w(px(width.max(1.)))
                .child(item)
                .into_any_element()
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

#[cfg(test)]
mod tests {
    use super::*;

    fn worked() -> ChatWork {
        let mut chat = ChatWork::default();
        chat.work.take(
            &serde_json::json!({"type": "system", "subtype": "task_started", "task_id": "b1", "tool_use_id": "t1", "description": "Build"}),
            true,
        );
        chat.outputs.insert("b1".into(), "Compiling".into());
        chat.questions.draft = "and what about".into();
        chat.procs_open.insert("b1".into());
        assert_eq!(chat.work.tasks.len(), 1);
        chat
    }

    #[test]
    fn a_chat_let_go_of_keeps_what_you_did_there() {
        let mut chat = worked();
        chat.let_go();
        assert!(chat.work.tasks.is_empty() && chat.outputs.is_empty());
        assert_eq!(chat.questions.draft, "and what about");
        assert!(chat.procs_open.contains("b1"));
    }

    #[test]
    fn a_chat_whose_subagents_are_being_asked_for_isnt_let_go_of() {
        let mut chat = worked();
        chat.fetching = true;
        chat.let_go();
        assert_eq!(chat.work.tasks.len(), 1);
    }
}
