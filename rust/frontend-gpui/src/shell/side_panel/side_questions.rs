//! The Side questions page (schema/ui/SideQuestions.panel.json): a box at the top, in its own pill as tall as the
//! other pages' empty lists, asks a new /btw question (Ctrl+Enter / ⌘Enter; nothing while it's empty); under it one
//! row per question, newest first, titled with its question, a spinner while it answers, its thread opening under its
//! line (⌄) or filling the page (⤢) on the inset's background, with its own box (Meta's) for follow-ups. Empty: only
//! the box.

use std::rc::Rc;

use client_core::{
    copy::say,
    history::ChatBlock,
    revert,
    side_panel::{
        Page,
        side_questions::{self as core, SideQuestion},
    },
    state::{HostItem, LiveMessage},
};
use gpui::{
    AnyElement, AppContext, Context, Entity, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
    relative,
};
use frontend_gpui::{message_box, steps};
use gpui_kit::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};

use super::{
    super::{
        Shell,
        skin::Skin,
        view::{Metrics, column, icon, row},
    },
    lists,
};

#[derive(Default)]
pub struct State {}

fn send_tip() -> String {
    say("side_questions.ask_tip", &[("key", message_box::send_key().into())])
}

/// What a side question's session has sent this connection so far (raw agent stream-json frames from `Transcript.live`).
fn live_of(shell: &Shell, q: &SideQuestion) -> Vec<LiveMessage> {
    let Some(session) = &q.session else {
        return Vec::new();
    };
    shell.network.read(|app| {
        app.hosts
            .remotes
            .get(&session.host)
            .and_then(|r| r.transcripts.get(&session.id))
            .map(|t| t.live.clone())
            .unwrap_or_default()
    })
}

/// Whether a side question of any chat's is being answered (ChatQuestions::unfinished).
pub fn unfinished(shell: &Shell) -> bool {
    shell.side.lists.chats.values().any(|chat| chat.questions.unfinished(|q| live_of(shell, q)))
}

/// Every chat's here, as a restart keeps them, but those of a chat its host has no more.
pub fn kept(shell: &Shell) -> Vec<(HostItem, core::KeptQuestions)> {
    let gone = |item: &HostItem| shell.network.read(|app| {
        app.hosts.remotes.get(&item.host).is_some_and(|r| r.chats_listed) && app.session(item).is_none()
    });
    shell.side.lists.chats.iter().filter(|(item, _)| !gone(item)).filter_map(|(item, chat)| Some((item.clone(), chat.questions.kept(|q| live_of(shell, q))?))).collect()
}

/// Put back after it.
pub fn put_back(shell: &mut Shell, kept: Vec<(HostItem, core::KeptQuestions)>) {
    for (item, questions) in kept {
        shell.side.lists.chats.entry(item).or_default().questions = core::ChatQuestions::restored(questions);
    }
}

fn question<'a>(shell: &'a mut Shell, item: &HostItem, key: u64) -> Option<&'a mut SideQuestion> {
    shell.side.lists.chats.get_mut(item)?.questions.get(key)
}

/// The box over the list, made the first time it's drawn.
fn ask_box(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) -> Entity<InputState> {
    if let Some(input) = &shell.side.lists.ask {
        return input.clone();
    }
    let input = cx.new(|cx| message_box::dress(InputState::new(window, cx), 10));
    message_box::follow_bullets(&input, window, cx);
    cx.subscribe_in(
        &input,
        window,
        |this, input, event, _, cx| match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                lists::with(this, cx, |chat, _, _| chat.questions.draft = text);
                cx.notify();
            }
            _ => {}
        },
    )
    .detach();
    shell.side.lists.ask = Some(input.clone());
    input
}

/// A question's own box, made the first time it's drawn.
fn own_box(
    shell: &mut Shell,
    item: &HostItem,
    key: u64,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> Entity<InputState> {
    if let Some(input) = shell
        .side
        .lists
        .chats
        .get(item)
        .and_then(|c| c.inputs.get(&key))
    {
        return input.clone();
    }
    let input = cx.new(|cx| message_box::dress(InputState::new(window, cx), 10));
    message_box::follow_bullets(&input, window, cx);
    let it = item.clone();
    cx.subscribe_in(
        &input,
        window,
        move |this, input, event, _, cx| match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                if let Some(q) = question(this, &it, key) {
                    q.draft = text;
                }
                cx.notify();
            }
            _ => {}
        },
    )
    .detach();
    if let Some(chat) = shell.side.lists.chats.get_mut(item) {
        chat.inputs.insert(key, input.clone());
    }
    input
}

/// question asked on the side of the open chat ("/btw" in its box): a row at the top, open under its line.
pub fn ask(shell: &mut Shell, question: &str, cx: &mut Context<Shell>) {
    let Some((item, key)) = lists::with(shell, cx, |chat, _, item| {
        (item.clone(), chat.questions.add(question))
    }) else {
        return;
    };
    start(shell, item, key, question.to_owned(), false, cx);
}

/// The question typed over the list asked: a row at the top, open under its line; the box emptied (ask_typed).
fn ask_typed(shell: &mut Shell, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(Some((item, text, key))) = lists::with(shell, cx, |chat, _, item| {
        let text = client_core::markdown_box::to_markdown(&chat.questions.draft).trim().to_owned();
        if text.is_empty() {
            return None;
        }
        let key = chat.questions.add(&text);
        chat.questions.draft.clear();
        Some((item.clone(), text, key))
    }) else {
        return;
    };
    if let Some(input) = shell.side.lists.ask.clone() {
        input.update(cx, |input, cx| input.set_value("", window, cx));
    }
    start(shell, item, key, text, true, cx);
}

/// Its session started on the chat's host, and text asked as its first question; if it can't be, said, and the row
/// dropped (from the box: its text back there) or kept with its question in its own box.
fn start(
    shell: &mut Shell,
    item: HostItem,
    key: u64,
    text: String,
    from_box: bool,
    cx: &mut Context<Shell>,
) {
    let Some(client) = shell.network.client(&item.host) else {
        return refused(shell, &item, key, text, from_box, client_core::copy::say("host_status.connection_dropped", &[]));
    };
    if let Some(q) = question(shell, &item, key) {
        q.starting = Some(text.clone());
    }
    let chat = shell.current().cloned();
    let model = chat.as_ref().and_then(|c| c.model.clone().flatten());
    let rewinds = client_core::models::runs_on(model.as_deref().unwrap_or_default()) != "codex";
    let cwd = chat.as_ref().and_then(|c| c.cwd.clone().flatten());
    let id = item.id.clone();
    let task = shell.runtime.spawn(async move {
        core::start(&client, Some(&id), cwd.as_deref(), model.as_deref()).await
    });
    cx.spawn(async move |weak, cx| {
        let result = task.await;
        let _ = weak.update(cx, |this, cx| {
            match result {
                Ok(Ok(session)) => {
                    if let Some(q) = question(this, &item, key) {
                        q.session = Some(HostItem {
                            host: item.host.clone(),
                            id: session,
                        });
                        q.starting = None;
                        q.refused = None;
                        q.rewinds = rewinds;
                    }
                    send(this, &item, key, text, true);
                }
                Ok(Err(e)) => refused(this, &item, key, text, from_box, e.to_string()),
                Err(e) => refused(this, &item, key, text, from_box, e.to_string()),
            }
            cx.notify();
        });
    })
    .detach();
}

fn refused(
    shell: &mut Shell,
    item: &HostItem,
    key: u64,
    text: String,
    from_box: bool,
    why: String,
) {
    if let Some(chat) = shell.side.lists.chats.get_mut(item) {
        if from_box {
            chat.questions.drop(key);
            if chat.questions.draft.is_empty() {
                chat.questions.draft = client_core::markdown_box::with_bullets(&text);
            }
        } else if let Some(q) = chat.questions.get(key) {
            q.starting = None;
            q.refused = Some(why.clone());
            q.draft = client_core::markdown_box::with_bullets(&text);
        }
    }
    shell.failure = Some(core::not_asked(&why));
}

/// text sent to its session, noted where its session's messages are up to.
fn send(shell: &mut Shell, item: &HostItem, key: u64, text: String, first: bool) {
    let Some(q) = question(shell, item, key).cloned() else {
        return;
    };
    let Some(session) = q.session.clone() else {
        return;
    };
    let at = live_of(shell, &q).len();
    let asked = core::Asked::new(text.clone(), at);
    let uuid = asked.uuid.clone();
    let text = if first { q.opening(&text) } else { text };
    if let Some(q) = question(shell, item, key) {
        q.asks.push(asked);
        q.stopped = false;
    }
    let Some(client) = shell.network.client(&session.host) else {
        return;
    };
    shell
        .runtime
        .spawn(async move { core::ask(&client, &session.id, &uuid, &text).await });
}

/// What's in its box asked (nothing while it answers, or its box is empty): a follow-up being reverted taken back
/// first.
pub fn follow_up(shell: &mut Shell, item: &HostItem, key: u64, cx: &mut Context<Shell>) {
    let Some(q) = question(shell, item, key).cloned() else {
        return;
    };
    let text = client_core::markdown_box::to_markdown(&q.draft).trim().to_owned();
    if text.is_empty() || revert::asked(&q.reverting) || q.said(&live_of(shell, &q)).busy {
        return;
    }
    if let (Some(rev), Some(session)) = (&q.reverting, &q.session) {
        return commit_revert(shell, item, key, session.clone(), rev.uuid.clone(), cx);
    }
    // (its box emptied as it's next drawn: it holds the question's draft)
    if let Some(q) = question(shell, item, key) {
        q.draft.clear();
    }
    if q.session.is_none() {
        start(shell, item.clone(), key, text, false, cx);
    } else {
        send(shell, item, key, text, false);
    }
    cx.notify();
}

/// Its agent asked to take a follow-up and what came after it back; then what's in its box is asked. If it won't, that's
/// said, the revert still waiting: Esc puts it back, sending asks again.
fn commit_revert(shell: &mut Shell, item: &HostItem, key: u64, session: HostItem, uuid: String, cx: &mut Context<Shell>) {
    if let Some(rev) = question(shell, item, key).and_then(|q| q.reverting.as_mut()) {
        rev.asked = true;
    }
    let network = shell.network.clone();
    let task = shell.runtime.spawn(async move { revert::rewind(&network, &session, &uuid).await });
    let item = item.clone();
    cx.spawn(async move |weak, cx| {
        let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
        let _ = weak.update(cx, |this, cx| {
            let Some(q) = question(this, &item, key) else { return };
            match done {
                Ok(()) => {
                    q.reverted();
                    follow_up(this, &item, key, cx);
                }
                Err(why) => {
                    if let Some(rev) = q.reverting.as_mut() {
                        rev.asked = false;
                    }
                    this.failure = Some(say("chat_turns.couldnt_revert", &[("why", why.into())]));
                }
            }
            cx.notify();
        });
    })
    .detach();
    cx.notify();
}

/// ⟳ on a follow-up: it and what came after it hidden, what it said in its box, given the keys.
fn start_revert(shell: &mut Shell, item: &HostItem, key: u64, uuid: &str, window: &mut Window, cx: &mut Context<Shell>) {
    let Some(q) = question(shell, item, key).cloned() else { return };
    let busy = q.said(&live_of(shell, &q)).busy;
    if question(shell, item, key).is_some_and(|q| q.can_revert(busy) && q.revert(uuid)) {
        own_box(shell, item, key, window, cx).update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }
}

/// Esc in its thread or its box: its answer stopped, else a follow-up being reverted put back. false: neither.
pub fn escape(shell: &mut Shell, item: &HostItem, key: u64, cx: &mut Context<Shell>) -> bool {
    let Some(q) = question(shell, item, key).cloned() else { return false };
    if q.said(&live_of(shell, &q)).busy {
        stop(shell, item, key);
    } else if !question(shell, item, key).is_some_and(|q| q.cancel_revert()) {
        return false;
    }
    cx.notify();
    true
}

fn stop(shell: &mut Shell, item: &HostItem, key: u64) {
    let Some(q) = question(shell, item, key).cloned() else {
        return;
    };
    let Some(session) = q.session.clone() else {
        return;
    };
    if !q.said(&live_of(shell, &q)).busy {
        return;
    }
    if let Some(q) = question(shell, item, key) {
        q.stopped = true;
    }
    if let Some(client) = shell.network.client(&session.host) {
        shell
            .runtime
            .spawn(async move { core::stop(&client, &session.id).await });
    }
}

fn ask_usage(
    shell: &mut Shell,
    item: &HostItem,
    key: u64,
    session: HostItem,
    answers: usize,
    cx: &mut Context<Shell>,
) {
    if let Some(q) = question(shell, item, key) {
        q.usage_at = answers;
    }
    let Some(client) = shell.network.client(&session.host) else {
        return;
    };
    let task = shell
        .runtime
        .spawn(async move { core::ask_usage(&client, &session.id).await });
    let item = item.clone();
    cx.spawn(async move |weak, cx| {
        if let Ok(Ok(id)) = task.await {
            let _ = weak.update(cx, |this, _| {
                if let Some(q) = question(this, &item, key) {
                    q.usage_asks.push(id);
                }
            });
        }
    })
    .detach();
}

/// A box as Meta's is: its text and its send button (stop while it answers) by its last line.
fn composer(
    id: SharedString,
    input: &Entity<InputState>,
    busy: bool,
    empty: bool,
    pill: bool,
    metrics: Metrics,
    on_send: impl Fn(&mut Shell, &mut Window, &mut Context<Shell>) + 'static,
    cx: &mut Context<Shell>,
) -> gpui::Div {
    let theme = cx.theme().clone();
    let on_send = Rc::new(on_send);
    let on_keys = Rc::clone(&on_send);
    let button = Button::new(id)
        .small()
        .when(!busy, |b| b.outline().tooltip(send_tip()))
        .when(busy, |b| b.danger().tooltip(say("composer.stop", &[])))
        .disabled(!busy && empty)
        .child(
            icon(if busy {
                "adwaita/media-playback-stop-symbolic.svg"
            } else {
                "baude/baude-return-symbolic.svg"
            })
            .text_color(if busy {
                theme.danger_foreground
            } else {
                theme.foreground
            }),
        )
        .on_click(cx.listener(move |this, _, window, cx| on_send(this, window, cx)));
    // (its button by the text's last line, not the box's foot: the line at the top of the box, however tall)
    let line = row()
        .items_end()
        .gap(px(6.))
        .child(
            // (the send keys, never its stop)
            message_box::keys(div().flex_1().min_w_0().pb(px(2.)), input, move |this, window, cx| if !busy { on_keys(this, window, cx) }, cx)
                .child(Input::new(input).appearance(false)),
        )
        .child(button);
    column()
        .pl(px(10.))
        .pr(px(6.))
        .py(px(3.))
        .rounded(px(metrics.composer))
        .border_1()
        // (GTK's .composer-box edge: the rule, as every box's)
        .border_color(frontend_gpui::theme::token_or("baude.rule", theme.border, cx))
        .bg(if pill {
            theme.foreground.opacity(0.06)
        } else {
            theme.list
        })
        .child(line)
}

pub fn render(
    shell: &mut Shell,
    skin: &Rc<Skin>,
    metrics: Metrics,
    window: &mut Window,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let theme = cx.theme().clone();
    let scene = shell.side.scene.clone();
    let ask = ask_box(shell, window, cx);
    // the scenes' asks: questions asked, one typed, rows closed, one on the whole page, a follow-up
    let mut asks = Vec::new();
    let state = lists::with(shell, cx, |chat, _, item| {
        for text in lists::scene_values(&scene, "ask:") {
            if lists::scene_ask(&scene, chat, &format!("ask:{text}")) {
                asks.push((chat.questions.add(text), text.to_owned()));
            }
        }
        if let Some(text) = lists::scene_values(&scene, "type:").first()
            && lists::scene_ask(&scene, chat, &format!("type:{text}"))
        {
            chat.questions.draft = (*text).to_owned();
        }
        (
            item.clone(),
            chat.questions.list.clone(),
            chat.questions.shown,
            chat.questions.draft.clone(),
        )
    });
    let Some((item, questions, shown, draft)) = state else {
        return div().into_any_element();
    };
    for (key, text) in asks {
        start(shell, item.clone(), key, text, true, cx);
    }
    // (the box as this chat has it)
    if shell.side.lists.ask_chat.as_ref() != Some(&item) || ask.read(cx).value() != draft {
        ask.update(cx, |input, cx| input.set_value(draft.clone(), window, cx));
        shell.side.lists.ask_chat = Some(item.clone());
    }
    let saids: Vec<core::Said> = questions
        .iter()
        .map(|q| q.said(&live_of(shell, q)))
        .collect();
    let all_answered = !questions.is_empty()
        && saids.iter().all(|s| !s.busy)
        && questions.iter().all(|q| q.session.is_some());
    if all_answered {
        let mut follow = None;
        let mut changed = false;
        lists::with(shell, cx, |chat, _, _| {
            if lists::scene_ask(&scene, chat, "collapse") {
                changed = true;
                for q in chat.questions.list.iter_mut().skip(1) {
                    q.expanded = false;
                }
            }
            if let Some(n) = lists::scene_values(&scene, "full:")
                .first()
                .and_then(|n| n.parse::<usize>().ok())
                && lists::scene_ask(&scene, chat, &format!("full:{n}"))
            {
                changed = true;
                chat.questions.shown = chat.questions.list.get(n).map(|q| q.key);
            }
            if let Some(text) = lists::scene_values(&scene, "followup:").first()
                && lists::scene_ask(&scene, chat, &format!("followup:{text}"))
                && let Some(q) = chat.questions.list.last_mut()
            {
                q.draft = (*text).to_owned();
                follow = Some(q.key);
            }
        });
        // (revert:N: the N-th question's last follow-up being reverted)
        if let Some(n) = lists::scene_values(&scene, "revert:").first().and_then(|n| n.parse::<usize>().ok())
            && let Some((q, said)) = questions.get(n).zip(saids.get(n))
            && let Some((uuid, _)) = said.follow_ups.last()
            && lists::with(shell, cx, |chat, _, _| chat.scened.insert("revert".into())) == Some(true)
        {
            start_revert(shell, &item, q.key, uuid, window, cx);
        }
        if let Some(key) = follow {
            follow_up(shell, &item, key, cx);
        }
        if changed || follow.is_some() {
            cx.notify();
        }
    }
    for (q, said) in questions.iter().zip(&saids) {
        if let Some(session) = &q.session
            && !said.busy
            && said.answers > q.usage_at
        {
            ask_usage(shell, &item, q.key, session.clone(), said.answers, cx);
        }
    }
    if saids.iter().any(|s| s.busy) {
        window.request_animation_frame();
    }
    let moving = shell.side.lists.progress(Page::SideQuestions, cx.reduce_motion());
    if moving.is_some() {
        window.request_animation_frame();
    }
    // one question's thread and its box on the inset (under its line, or the page's whole)
    let thread =
        |shell: &mut Shell, n: usize, full: bool, window: &mut Window, cx: &mut Context<Shell>| {
            let q = &questions[n];
            let said = &saids[n];
            let input = own_box(shell, &item, q.key, window, cx);
            if input.read(cx).value() != q.draft {
                input.update(cx, |input, cx| input.set_value(q.draft.clone(), window, cx));
            }
            // (the panel's, less its sides and the inset's edges; under its line, the page's, the card's and the inset's
            // margins too)
            let width =
                shell.panel_width_now() - 16. - 6. - 2. - if full { 0. } else { 20. + 2. + 6. };
            let whose = lists::Whose::Question(q.key);
            let mut talk = lists::thread(shell, &item, &whose, cx);
            if let Some((_, words)) = lists::scene_values(&scene, "find:").first().and_then(|v| v.split_once(':')).filter(|(k, _)| *k == n.to_string())
                && all_answered
                && lists::with(shell, cx, |chat, _, _| chat.scened.insert("find".into())) == Some(true)
            {
                let find = lists::find_in(shell, &item, &whose, &talk, window, cx);
                find.update(cx, |find, cx| find.look_for(words, window, cx));
                talk.find = Some(find);
            }
            let blocks = lists::blocks_of(&said.thread);
            let own = {
                let yours = blocks.iter().enumerate().filter(|(_, b)| matches!(b.as_ref(), ChatBlock::User(_)));
                yours.zip(&said.follow_ups).filter(|(_, (uuid, _))| !uuid.is_empty()).map(|((i, _), (uuid, _))| (i, uuid.clone())).collect()
            };
            let revert_in = item.clone();
            let key = q.key;
            let reverts = q.can_revert(said.busy).then(|| lists::Reverts {
                own,
                revert: Rc::new(move |shell, uuid, window, cx| start_revert(shell, &revert_in, key, uuid, window, cx)),
            });
            // (a thread open under its line scrolls with the list)
            let scroll = if full { talk.scroll.clone() } else { shell.side.lists.page.clone() };
            let blocks = lists::transcript_blocks(
                shell,
                &blocks,
                2_000_000 + q.key as usize * 10_000,
                width,
                metrics,
                talk.find.as_ref().map(|find| (find, &scroll)),
                reverts,
                window,
                cx,
            );
            let it = item.clone();
            let busy = said.busy;
            let send = composer(
                SharedString::from(format!("sq-send:{key}")),
                &input,
                busy,
                q.draft.trim().is_empty() || revert::asked(&q.reverting),
                false,
                metrics,
                move |this, _, cx| {
                    if busy {
                        stop(this, &it, key)
                    } else {
                        follow_up(this, &it, key, cx)
                    }
                },
                cx,
            );
            let (count, fill) = said
                .context
                .clone()
                .unwrap_or_else(|| (say("context_usage.nothing", &[]), 0.));
            let foot = row()
                .gap(px(12.))
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(div().when(!said.busy, |el| el.invisible()).child("•••"))
                .child(div().flex_1())
                .child(
                    div()
                        .relative()
                        .w(px(110.))
                        .h(px(15.))
                        .rounded(px(6.))
                        .bg(theme.foreground.opacity(0.1))
                        .overflow_hidden()
                        .child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(relative(fill as f32))
                                .bg(theme.primary),
                        )
                        .child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(px(metrics.caption * 0.85))
                                .child(count),
                        ),
                );
            lists::inside(skin, &theme)
                .when(!full, |el| el.ml(px(6.)))
                .when(full, |el| el.flex_1().min_h_0().mr(px(6.)).mb(px(6.)))
                .track_focus(&talk.focus)
                .children(talk.find)
                .when(!blocks.is_empty() || full, |el| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("sq-thread:{key}")))
                            .when(full, |el| el.flex_1().min_h_0().overflow_y_scroll().track_scroll(&talk.scroll))
                            .pt(px(12.))
                            .children(blocks),
                    )
                })
                .child(
                    column()
                        .gap(px(6.))
                        .px(px(10.))
                        .pt(px(10.))
                        .pb(px(if full { 0. } else { 10. }))
                        .child(send)
                        .when(full, |el| el.child(foot)),
                )
        };
    // the one filling the page
    if let Some(n) = shown.and_then(|key| questions.iter().position(|q| q.key == key)) {
        let q = &questions[n];
        let header = row()
            .h(px(44.))
            .gap(px(12.))
            .pl(px(13.))
            .pr(px(13.))
            .children(saids[n].mark.map(|m| lists::mark(m, &theme)))
            .child(div().flex_1().truncate().child(q.question.clone()))
            .child(
                lists::icon_button(
                    "sq-back",
                    "adwaita/go-previous-symbolic.svg",
                    say("side_questions.all", &[]),
                    &theme,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.side.lists.start_move(Page::SideQuestions, n, false);
                    lists::with(this, cx, |chat, _, _| chat.questions.shown = None);
                    cx.notify();
                })),
            );
        if let Some((m, t)) = moving
            && m.opening
        {
            let rows = questions
                .iter()
                .map(|q| {
                    div()
                        .px(px(12.))
                        .py(px(8.))
                        .child(q.question.clone())
                        .into_any_element()
                })
                .collect();
            return lists::moving(
                rows,
                m.index,
                t,
                header.into_any_element(),
                lists::inside(skin, &theme),
                44.,
                700.,
            );
        }
        let body = thread(shell, n, true, window, cx);
        return column()
            .size_full()
            .child(header)
            .child(column().flex_1().mt(px(6.)).child(body))
            .into_any_element();
    }
    // the list: the box over it, then a row per question
    let empty = draft.trim().is_empty();
    let ask_el = composer(
        "sq-ask".into(),
        &ask,
        false,
        empty,
        true,
        metrics,
        |this, window, cx| ask_typed(this, window, cx),
        cx,
    )
    .min_h(px(66.));
    let mut page = super::widgets::inset(column().gap(px(10.)), cx).child(ask_el);
    if !questions.is_empty() {
        let mut card = super::widgets::boxed_list(skin, metrics, &theme).overflow_hidden();
        for n in 0..questions.len() {
            let q = &questions[n];
            let key = q.key;
            // (its answer, for a run used as it goes)
            let answer = || lists::blocks_of(&saids[n].thread).iter().filter_map(|b| if let ChatBlock::Reply(said) = b.as_ref() { Some(said.clone()) } else { None }).collect::<String>();
            let marked = steps::live().then(|| steps::mark(format!("side:{}", q.question), answer())).flatten();
            let head = row()
                .children(marked)
                .gap(px(12.))
                .pl(px(12.))
                .pr(px(6.))
                .py(px(8.))
                .children(saids[n].mark.map(|m| lists::mark(m, &theme)))
                .child(div().flex_1().min_w_0().child(q.question.clone()))
                .child(
                    lists::icon_button(
                        SharedString::from(format!("sq-toggle:{key}")),
                        if q.expanded {
                            "adwaita/list-remove-symbolic.svg"
                        } else {
                            "adwaita/pan-down-symbolic.svg"
                        },
                        (if q.expanded {
                            say("side_questions.hide", &[])
                        } else {
                            say("side_questions.show", &[])
                        })
                        .into(),
                        &theme,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        lists::with(this, cx, |chat, _, _| {
                            if let Some(q) = chat.questions.get(key) {
                                q.expanded = !q.expanded;
                            }
                        });
                        cx.notify();
                    })),
                )
                .child(
                    lists::icon_button(
                        SharedString::from(format!("sq-full:{key}")),
                        "adwaita/window-maximize-symbolic.svg",
                        say("side_questions.open_whole", &[]),
                        &theme,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.side.lists.start_move(Page::SideQuestions, n, true);
                        lists::with(this, cx, |chat, _, _| chat.questions.shown = Some(key));
                        cx.notify();
                    })),
                );
            let mut item_el = column()
                .when(n > 0, |el| el.border_t_1().border_color(theme.border))
                .child(head);
            if q.expanded {
                item_el = item_el.child(thread(shell, n, false, window, cx));
            }
            card = card.child(item_el);
        }
        page = page.child(card);
    }
    if let Some((m, t)) = moving
        && !m.opening
    {
        let rows = questions
            .iter()
            .map(|q| {
                div()
                    .px(px(12.))
                    .py(px(8.))
                    .child(q.question.clone())
                    .into_any_element()
            })
            .collect();
        return lists::moving(
            rows,
            m.index,
            t,
            div().into_any_element(),
            lists::inside(skin, &theme),
            44.,
            700.,
        );
    }
    div()
        .id("sq-list")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&shell.side.lists.page)
        .child(page)
        .into_any_element()
}
