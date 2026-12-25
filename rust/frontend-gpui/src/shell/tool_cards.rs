//! A tool call's card and a run of calls folded into a line:
//! what each kind of input and output reads as is client_core::tool_view's; this draws it.

use std::{cell::RefCell, collections::BTreeSet, sync::Arc};

use client_core::{
    copy::say,
    history::{self, ToolCall, ToolImage, ToolRun},
    restart::{QuestionKept, QuestionsKept},
    side_panel::code,
    state::HostItem,
    tool_view::{self, InputView, KvRow, OutputView, TodoState},
};
use gpui::{
    AnyElement, App, ElementId, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement,
    SharedString, StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px, rgb,
};
use frontend_gpui::link_menu::LinkMenu as _;
use gpui_kit::{ActiveTheme, Sizable};

use super::{
    Shell,
    skin::Skin,
    view::{FRAME, INSIDE, Metrics, column, icon, row},
};
use baude_theme::stylesheet::Node;

/// Draws Markdown (the chat's own: selectable, its code coloured) under an element id.
pub(super) type Markdown<'a> = dyn Fn(ElementId, &str, &mut Window, &mut App) -> AnyElement + 'a;

/// What a card needs from where it's drawn.
/// The open chat's permission asks (Session.asks), and those answered here and not yet gone from it.
#[derive(Default)]
pub(super) struct Asks {
    pub publications: history::Publications,
    /// The chat they're of: an answer goes to it, whichever's open by then.
    pub chat: Option<client_core::state::HostItem>,
    pub list: Vec<client_core::wire::types::Ask>,
    pub answered: BTreeSet<String>,
    /// The subagents the side panel's Subagents page lists, by their call's id: their card's View opens their page.
    pub agents: BTreeSet<String>,
    /// The calls whose background task ended with its agent, never told of (Shell::cut_tasks).
    pub cut: BTreeSet<String>,
    /// What ended background commands wrote, by chat and call (Shell::read_task_outputs).
    pub written: std::rc::Rc<std::collections::BTreeMap<(client_core::state::HostItem, String), String>>,
    /// The mesh calls' lines (start_session, message_chat) by their call's id, as the hosts' listings read now: their
    /// cards' (mesh_card).
    pub mesh: std::rc::Rc<std::collections::HashMap<String, client_core::mesh_card::Line>>,
    /// Claude's questions' forms (AskUserQuestion), by their ask's request: what's picked, and Other's boxes.
    pub questions: std::collections::HashMap<String, std::rc::Rc<QuestionForm>>,
    /// Folders asked to be trusted from a note's Trust This Folder, by trust_key: true once they are (Shell::trust_folder).
    pub trusted: std::collections::BTreeMap<String, bool>,
    /// The chat's agent moves a running command or subagent to the background when asked (Claude Code's only), and
    /// the calls asked to be moved and not answered yet (their Background greyed).
    pub background: bool,
    pub moving: BTreeSet<String>,
    /// The Inbox's asks waiting on the person, the hosts whose Inbox has come, and the asks' views kept: an
    /// ask_user call's ask shown under it.
    pub inbox: std::rc::Rc<InChat>,
    /// A permission can be handed to a Codex chat (Circumvent, BaudeInternal#632): the chat's host takes circumvent
    /// and lists Codex models, and the chat isn't on Codex itself.
    pub circumvent: bool,
}

/// What an ask_user or revise_ask call's card draws its ask from (Shell::chat_asks).
#[derive(Default)]
pub(super) struct InChat {
    pub live: Vec<client_core::inbox::AskRef>,
    pub listed: BTreeSet<String>,
    /// Ask ID by the latest call that created or revised it.
    pub by_call: std::collections::HashMap<String, String>,
    pub views: std::rc::Rc<std::cell::RefCell<std::collections::HashMap<(String, String), gpui::Entity<super::inbox::AskInChat>>>>,
}

/// A folder on a host, as the trusted ones are kept.
pub(super) fn trust_key(host: &str, folder: &str) -> String {
    format!("{host}\n{folder}")
}

/// How a card's ask is answered.
#[derive(Clone)]
pub(super) enum AskHow {
    Allow,
    /// Allowed, and its tool allowed whenever this chat's agent asks for it from now on.
    Always(String),
    Deny,
    /// AskUserQuestion's questions not answered.
    Skip,
    /// AskUserQuestion's questions answered: the call's input with its answers added.
    Answered(serde_json::Value),
    /// Circumvent (BaudeInternal#632): handed to a Codex chat on its host, which does it; the permission answered no.
    Circumvent,
}

/// An AskUserQuestion's form as it's being filled: each question's picks (its options' places)
/// and whether Other's picked, and Other's box for one's own answer.
pub(super) struct QuestionForm {
    /// The questions, and the chat that asks them (None: a scene's).
    pub asked: Vec<String>,
    pub chat: Option<HostItem>,
    pub picks: RefCell<Vec<(BTreeSet<usize>, bool)>>,
    pub own: Vec<gpui::Entity<gpui_kit::input::InputState>>,
}

impl QuestionForm {
    /// What's picked and written in it, for a restart (request: the one that asks). None: nothing yet.
    pub fn kept(&self, request: &str, cx: &App) -> Option<QuestionsKept> {
        let picks = self.picks.borrow();
        let answers: Vec<_> = self.asked.iter().enumerate().map(|(i, question)| {
            let (picked, other) = picks.get(i).cloned().unwrap_or_default();
            let own = self.own.get(i).map(|o| o.read(cx).value().to_string()).unwrap_or_default();
            QuestionKept { question: question.clone(), picked, other, own }
        }).collect();
        let begun = answers.iter().any(|a| !a.picked.is_empty() || a.other || !a.own.is_empty());
        Some(QuestionsKept { chat: self.chat.clone().filter(|_| begun)?, request: request.to_owned(), answers })
    }

    /// Each question's answer as it's sent: the labels picked and Other's words, comma-joined.
    pub fn answers(&self, input: &serde_json::Value, cx: &App) -> serde_json::Map<String, serde_json::Value> {
        let picks = self.picks.borrow();
        questions(input)
            .enumerate()
            .map(|(qi, (question, _, options, _))| {
                let (chosen, other) = picks.get(qi).cloned().unwrap_or_default();
                let mut said: Vec<String> = options.iter().enumerate().filter(|(i, _)| chosen.contains(i)).map(|(_, (l, _))| l.clone()).collect();
                let own = self.own.get(qi).map(|o| o.read(cx).value().trim().to_owned()).unwrap_or_default();
                if other && !own.is_empty() {
                    said.push(own);
                }
                (question, serde_json::Value::String(said.join(", ")))
            })
            .collect()
    }
}

/// An AskUserQuestion's questions from the call's own input (whole: the ask's on the wire is cut short): each one's
/// question, header, options (label, description) and whether several may be picked.
pub(super) fn questions(input: &serde_json::Value) -> impl Iterator<Item = (String, String, Vec<(String, String)>, bool)> + '_ {
    input["questions"].as_array().into_iter().flatten().filter_map(|q| {
        let question = q["question"].as_str().filter(|s| !s.is_empty())?.to_owned();
        let header = q["header"].as_str().unwrap_or_default().to_owned();
        let options = q["options"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|o| {
                let label = o["label"].as_str().map(str::to_owned).unwrap_or_else(|| o.as_str().unwrap_or_default().to_owned());
                (label, o["description"].as_str().unwrap_or_default().to_owned())
            })
            .collect();
        Some((question, header, options, q["multiSelect"].as_bool().unwrap_or(false)))
    })
}

pub(super) struct Ctx<'a> {
    pub skin: &'a Skin,
    pub disclosed: &'a BTreeSet<(String, bool)>,
    pub asks: &'a Asks,
    pub shell: &'a gpui::WeakEntity<Shell>,
    /// The list item it's in (measured again as a card opens or closes).
    pub index: usize,
    /// What its views are kept by (the block's key: Shell::rekey).
    pub key: usize,
    pub metrics: Metrics,
    pub markdown: &'a Markdown<'a>,
}

/// A picture in a card: at most this tall, and as wide as the card.
const PICTURE_MAX_H: f32 = 360.;
/// A card's padding: top and bottom, and sides (gap.card-v, gap.card-h).
const CARD_V: f32 = 6.;
const CARD_H: f32 = 10.;
/// How far below a card's line of buttons what's under it starts (what it was given, what it gave back, an ask, its
/// pictures): a card's side's worth, one rule for every part.
const UNDER_LINE: f32 = CARD_H;

/// The pill on a call's line that opens what went in (out false) or came out (true) under it: word, pressed while open.
/// Its own click: not the line's under it.
fn disclosure_pill(word: String, out: bool, open: bool, tool: &ToolCall, c: &Ctx, theme: &gpui_kit::Theme) -> gpui::Stateful<gpui::Div> {
    let ink = theme.foreground;
    let (shell, index, key) = (c.shell.clone(), c.index, (tool.id.clone(), out));
    div()
        .id(SharedString::from(format!("toggle:{}:{out}", tool.id)))
        .flex_shrink_0()
        .px(px(7.))
        .py(px(1.))
        .rounded(px(4.).min(theme.radius))
        .text_size(px(c.metrics.body * 0.85))
        .font_weight(FontWeight::BOLD)
        .cursor_pointer()
        .bg(ink.opacity(if open { 0.18 } else { 0.1 }))
        .hover(|s| s.bg(ink.opacity(0.15)))
        .child(word)
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            toggle(&shell, key.clone(), index, cx)
        })
}

/// Keep the same action order in a call and in a standalone prompt, wrapping
/// whole buttons first and shortening a label only when it cannot fit alone.
pub(super) fn ask_actions() -> gpui::Div {
    row().w_full().flex_wrap().gap(px(6.))
}

/// A permission ask's button: look Some(true) the one suggested, Some(false) the one that refuses, None a plain one;
/// faint and still once the ask's answered.
pub(super) fn ask_button(
    id: String,
    word: String,
    look: Option<bool>,
    answered: bool,
    destructive: gpui::Hsla,
    theme: &gpui_kit::Theme,
    answer: impl Fn(&mut App) + 'static,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(SharedString::from(id))
        .h(px(28.))
        .px(px(12.))
        .flex()
        .items_center()
        .min_w_0()
        .max_w(px(320.))
        // (square in a theme whose controls are)
        .rounded(px(6.).min(theme.radius))
        .map(|el| match look {
            Some(true) => el.bg(theme.primary).text_color(theme.primary_foreground).font_weight(FontWeight::BOLD),
            // (Adwaita's destructive-action: its red filled, white words; the theme's danger is the paler text red)
            Some(false) => el.bg(destructive).text_color(gpui::white()).font_weight(FontWeight::BOLD),
            None => el.bg(theme.foreground.opacity(0.08)).when(!answered, |el| el.hover(|s| s.bg(theme.foreground.opacity(0.14)))),
        })
        .when(answered, |el| el.opacity(0.5))
        .when(!answered, |el| el.cursor_pointer().on_click(move |_, _, cx| answer(cx)))
        .child(div().truncate().child(word))
}

/// key's open state flipped in the window, its list item measured again.
pub(super) fn toggle(shell: &gpui::WeakEntity<Shell>, key: (String, bool), index: usize, cx: &mut App) {
    let _ = shell.update(cx, |this, cx| {
        let opening = !this.disclosed.remove(&key);
        // (its growth isn't new text, to be followed)
        if let Some(held) = &mut this.collapse_room {
            held.settled = false;
        }
        if opening {
            this.disclosed.insert(key);
            // (what couldn't be read before asked for again)
            std::rc::Rc::make_mut(&mut this.task_outputs).retain(|_, text| !text.is_empty());
            this.read_task_outputs(cx);
        }
        // (the list it's in: Meta's while its page is shown, else the chat's; a side panel transcript's cards are drawn
        // again with the window)
        let list = if this.aside == Some(super::Aside::Meta) { this.meta.list().clone() } else { this.list.clone() };
        if index < list.item_count() {
            // Keep the clicked row in place as its contents grow. GPUI resumes
            // tail following when the reader scrolls back to the bottom.
            if opening && this.aside != Some(super::Aside::Meta) {
                list.pause_following_tail();
            }
            // Reserve at most the old row height until the shorter row has
            // been measured. Without it GPUI backfills from above immediately.
            if !opening && this.aside != Some(super::Aside::Meta)
                && let Some(bounds) = list.bounds_for_item(index)
            {
                let offset = -f32::from(list.scroll_px_offset_for_scrollbar().y);
                let needed = f32::from(bounds.size.height);
                if offset > 0. && needed > 0. {
                    list.pause_following_tail();
                    // (one closed after another: a reader scrolled up since the first still has)
                    let (previous, from) = this.collapse_room.map_or((0., offset), |held| (held.room, held.from.max(offset)));
                    this.collapse_room = Some(super::wells::CollapseRoom { room: previous + needed, from, anchor: offset, settled: false });
                }
            }
            list.remeasure_items(index..index + 1);
        }
        cx.notify();
    });
}

/// The header of anything folded in the chat: its arrow (› closed, ⌄ open), then its words, a click opening or closing
/// it. The one piece open and closed alike: only the arrow's picture differs, so it can't move as it's pressed.
pub(super) fn disclosure_head(
    id: String,
    key: &str,
    open: bool,
    arrow: gpui::Hsla,
    words: gpui::Div,
    shell: &gpui::WeakEntity<Shell>,
    index: usize,
) -> gpui::Stateful<gpui::Div> {
    let (shell, toggle_key) = (shell.clone(), (key.to_owned(), false));
    let head = row();
    #[cfg(any(test, feature = "snapshot"))]
    let head = {
        let key = key.to_owned();
        head.on_children_prepainted(move |parts, _, _| super::disclosure_probe::laid_out(&key, parts))
    };
    frontend_gpui::chat_marks::disclosure(head, SharedString::from(id), open, arrow, words).on_click(move |_, _, cx| toggle(&shell, toggle_key.clone(), index, cx))
}

/// A run of calls folded into one line: "› 5 tool calls, 1 failed", a spinner after it while one
/// runs; opened (⌄), the calls' cards under it. No shading, open or pointed at: an arrow and its words.
pub(super) fn run_view(run: &ToolRun, c: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    let key = tool_view::run_key(run);
    // (opened by itself when a call in it asks the person, and left open after: Shell::open_asked_runs)
    let open = c.disclosed.contains(&(key.clone(), false));
    let running = run.calls().any(|call| call.running() && !c.asks.cut.contains(&call.id));
    // (what it read, small at the line's end: opened, its calls' cards show them, the line as tall as with them and its
    // words on one line either way, so the arrow stays under the pointer)
    let thumbs = super::linked_media::run_thumbs(run, &key, &c.shell, cx);
    let line = row()
        .w_full()
        .when(thumbs.is_some(), |el| el.min_h(super::linked_media::run_side()))
        .child(
            disclosure_head(
                format!("run-line:{key}"), &key, open, theme.foreground.opacity(0.6),
                div().min_w_0().truncate().opacity(0.8).child(history::run_line(run)), c.shell, c.index,
            )
            .pl(px(4.))
            .pr(px(6.))
            .py(px(2.)),
        )
        .when(running, |el| el.child(gpui_kit::spinner::Spinner::new().small().color(theme.muted_foreground)))
        .when(!open, |el| el.child(div().flex_1()).children(thumbs));
    column()
        .w_full()
        .py(px(2.))
        .child(line)
        .when(open, |el| {
            el.child(column().w_full().gap(px(4.)).pt(px(4.)).children(run.calls().map(|t| tool_card(t, c, window, cx))))
        })
        .into_any_element()
}

pub(super) fn published(text: String, url: String, c: &Ctx) -> gpui::Div {
    div().text_size(px(c.metrics.body * 0.85)).child(
        div().id(("publication", c.key)).opacity(0.6).cursor_pointer()
            .hover(|s| s.opacity(1.)).child(text)
            .link_menu(url.as_str())
            .on_click(move |_, _, cx| cx.open_url(&url)),
    )
}

/// What a call published, shown in place of its card.
pub(super) fn publication<'a>(tool: &ToolCall, asks: &'a Asks) -> Option<&'a client_core::side_panel::artifacts::Artifact> {
    if tool.failed || !client_core::side_panel::artifacts::publishes(&tool.name) {
        return None;
    }
    asks.publications.values().rev().find(|(id, _)| id.as_ref() == Some(&tool.id)).map(|(_, info)| info)
}

/// A call's card: its name in bold, its Input and Output toggles, the line on what it's for; a
/// spinner while it runs, "· interrupted" if its turn was stopped before it gave anything back; the pictures its result
/// carried under it, no toggle to open.
pub(super) fn tool_card(tool: &ToolCall, c: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    if let Some(info) = publication(tool, c.asks) {
        let text = say("artifacts.published", &[("title", info.title().into())]);
        return published(text, info.url.clone(), c).into_any_element();
    }
    if let Some(card) = mesh_card(tool, c, window, cx) {
        return card;
    }
    let theme = cx.theme().clone();
    let m = c.metrics;
    // (an ask of the person's (ask_user, revise_ask): the ask it made, as the Inbox shows it, live in place of its line;
    // once it's answered or gone from the Inbox, Answered under its line; till its host's Inbox has come, its line
    // alone)
    let made = c.asks.inbox.by_call.get(&tool.id)
        .filter(|_| client_core::inboxask::ASKS_PERSON.contains(&tool.name.as_str()))
        .cloned()
        .and_then(|id| {
            let chat = c.asks.chat.as_ref()?;
            c.asks.inbox.listed.contains(&chat.host).then(|| (chat.host.clone(), id))
        });
    let live = made.as_ref().and_then(|(host, id)| c.asks.inbox.live.iter().find(|a| &a.host == host && &a.ask.id == id).cloned());
    let ask_view = live.map(|ask| {
        let key = (ask.host.clone(), ask.ask.id.clone());
        let view = c
            .asks
            .inbox
            .views
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| gpui::AppContext::new(cx, |_| super::inbox::AskInChat::new(c.shell.clone(), ask.clone())))
            .clone();
        // (drawn as it is now: its view's drawn with the window, no notify of its own)
        view.update(cx, |v, _| v.ask = ask);
        view
    });
    let answered_in_inbox = made.is_some() && ask_view.is_none();
    let cut = c.asks.cut.contains(&tool.id);
    let interrupted = tool_view::interrupted(tool) || cut;
    let (show_view, output) = tool_view::card_actions(tool, c.asks.agents.contains(&tool.id));
    let written = c.asks.chat.as_ref().and_then(|chat| c.asks.written.get(&(chat.clone(), tool.id.clone())));
    let output = output.map(|said| written.map(String::as_str).filter(|w| !w.trim().is_empty()).unwrap_or(said));
    let has_input = !tool_view::input_redundant(tool);
    let input_open = has_input && c.disclosed.contains(&(tool.id.clone(), false));
    let output_open = output.is_some() && c.disclosed.contains(&(tool.id.clone(), true));
    let pill = |word: String, out: bool, open: bool| disclosure_pill(word, out, open, tool, c, &theme);
    let label = history::tool_label(&tool.name);
    let line = row()
        .gap(px(8.))
        .min_w_0()
        .child(div().flex_shrink_0().max_w(px(m.body * 22.)).truncate().font_weight(FontWeight::BOLD).child(label))
        .when(has_input, |el| el.child(pill(history::input_word(&tool.name), false, input_open)))
        // (a command or subagent running in the foreground, its agent Claude Code's: Background moves it there, as
        // Claude Code's Ctrl+B; it goes on, and the turn takes in what's sent meanwhile)
        .when(c.asks.background && tool.backgroundable() && tool_view::ask_for(tool, &c.asks.list).is_none(), |el| {
            let moving = c.asks.moving.contains(&tool.id);
            let (shell, id, what) = (c.shell.clone(), tool.id.clone(), history::tool_label(&tool.name));
            el.child(
                div()
                    .id(SharedString::from(format!("background:{}", tool.id)))
                    .flex_shrink_0()
                    .px(px(7.))
                    .py(px(1.))
                    .rounded(px(4.).min(theme.radius))
                    .text_size(px(m.body * 0.85))
                    .font_weight(FontWeight::BOLD)
                    .bg(theme.foreground.opacity(0.1))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("tool_calls.to_background_tip", &[])).build(window, cx))
                    .child(say("tool_calls.to_background", &[]))
                    .map(|el| {
                        if moving {
                            el.opacity(0.5)
                        } else {
                            el.cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.15))).on_click(move |_, _, cx| {
                                let _ = shell.update(cx, |this, cx| this.to_background(id.clone(), what.clone(), cx));
                            })
                        }
                    }),
            )
        })
        .when(show_view, |el| {
            let (shell, id) = (c.shell.clone(), tool.id.clone());
            el.child(
                div()
                    .id(SharedString::from(format!("view:{}", tool.id)))
                    .flex_shrink_0()
                    .px(px(7.))
                    .py(px(1.))
                    .rounded(px(4.).min(theme.radius))
                    .text_size(px(m.body * 0.85))
                    .font_weight(FontWeight::BOLD)
                    .cursor_pointer()
                    .bg(theme.foreground.opacity(0.1))
                    .hover(|s| s.bg(theme.foreground.opacity(0.15)))
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("tool_calls.view_tip", &[])).build(window, cx))
                    .child(say("common.view", &[]))
                    .on_click(move |_, _, cx| {
                        let _ = shell.update(cx, |this, cx| this.view_agent(&id, cx));
                    }),
            )
        })
        .when(output.is_some(), |el| {
            el.child(pill(say(if tool.failed { "meta.error" } else { "meta.output" }, &[]), true, output_open))
        })
        .when(!tool.description.is_empty(), |el| {
            // (a picture's Read: its path the link that opens it, with the picture's own menu)
            let read = tool.images.first().filter(|_| tool.name == "Read").map(|image| super::lightbox::shown_of(tool, image));
            match read.filter(|s| s.path.is_some()) {
                Some(shown) => {
                    let (opened, shell) = (shown.clone(), c.shell.clone());
                    let id = SharedString::from(format!("read-path:{}", tool.id));
                    let line = frontend_gpui::picture_links::line(id, &tool.description, say("images.open_with_default_app", &[]), cx)
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            super::lightbox::open_outside(&opened, &shell, cx);
                        });
                    el.child(div().flex_1().min_w_0().child(super::lightbox::with_menu(line, shown, None, None, c.shell.clone())))
                }
                None => el.child(div().flex_1().min_w_0().truncate().child(tool.description.clone())),
            }
        })
        .when((output.is_none() || cut) && interrupted, |el| {
            el.child(
                div()
                    .flex_shrink_0()
                    .text_color(frontend_gpui::theme::token_or("libadwaita.error_color", theme.danger, cx).opacity(0.85))
                    .child(format!("· {}", say("meta.interrupted", &[]))),
            )
        })
        .when((output.is_none() || tool.in_background()) && !interrupted && tool.running(), |el| {
            el.child(div().flex_1()).child(gpui_kit::spinner::Spinner::new().small().color(theme.muted_foreground))
        })
        // (a Meta call that changed things: Keep and Undo for what it changed, on its line)
        .children(super::meta_page::batch_slot(tool, c.shell, cx));
    // (a permission it waits on, or claude's questions (AskUserQuestion): answered in its card)
    let ask = tool_view::ask_for(tool, &c.asks.list).or_else(|| tool_view::question_ask_for(tool, &c.asks.list));
    // (GTK's .tool-card.error is Adwaita's .error too: its edge and its words in the theme's error colour)
    let error = frontend_gpui::theme::token_or("libadwaita.error_color", theme.danger, cx);
    let border = if tool.failed {
        error
    } else if interrupted {
        error.opacity(0.7)
    } else if ask.is_some() {
        // (waiting on the person's say: the approval's colour)
        theme.warning
    } else {
        theme.border
    };
    // (holding an Inbox ask: a plain card, as a message to or from another is: the sender bubble's fill and radius, no
    // hairline round it (GTK's .ask-in-chat > .card, C-571))
    let plain = ask_view.is_some();
    column()
        .w_full()
        .min_w_0()
        .px(px(CARD_H))
        .py(px(CARD_V))
        .when(!plain, |el| el.border_1().border_color(border).rounded(px(m.card)))
        .when(plain, |el| el.rounded(px(m.bubble)).bg(theme.foreground.opacity(0.08)))
        .map(|el| c.skin.dress(el, &c.skin.css(&[FRAME, INSIDE, Node::new("box", &["tool-card"])])))
        .when(tool.failed, |el| el.text_color(error))
        .map(|el| match ask_view {
            Some(view) => el.child(view),
            None => el.child(line),
        })
        // (Meta's open_form: the form it brought up, in its place here once it's done (pinned over Meta's box till
        // then))
        .children(super::meta_forms::slot(tool, c.shell, cx))
        .when(answered_in_inbox, |el| {
            el.child(div().pt(px(UNDER_LINE)).text_color(theme.muted_foreground).child(say("inbox.answered_in_chat", &[])))
        })
        .when(input_open, |el| el.child(div().pt(px(UNDER_LINE)).child(input_view(tool, c, window, cx))))
        .when_some(output.filter(|_| output_open), |el, text| {
            el.child(div().pt(px(UNDER_LINE)).child(output_view(tool, text, c, window, cx)))
        })
        .children(ask.map(|ask| ask_row(tool, ask, c, window, cx)))
        .children(tool.images.iter().enumerate().map(|(n, image)| picture(tool, image, n, c, cx)))
        .into_any_element()
}

/// A permission asked in the call's own card: "Allow: Bash?", Deny and Allow; answered once, both
/// A permission asked in the call's own card: "Allow: Bash?", Deny, Always allow Bash and Allow; a
/// question claude asks (AskUserQuestion), its form. Answered once, each let go of as one's pressed, till the ask's
/// gone from the chat.
fn ask_row(tool: &ToolCall, ask: &client_core::wire::types::Ask, c: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    if tool.name == "AskUserQuestion" {
        return question_form(tool, ask, c, window, cx);
    }
    let theme = cx.theme().clone();
    let answered = c.asks.answered.contains(&ask.request_id);
    let label = history::tool_label(&tool.name);
    let asked_tool = ask.tool.clone().flatten().unwrap_or_else(|| tool.name.clone());
    let destructive = frontend_gpui::theme::token("accent.red", cx).unwrap_or(theme.danger);
    // (Allow suggested, Deny destructive, Always plain)
    let button = |id: &str, word: String, how: fn(String) -> AskHow, look: Option<bool>| {
        let (shell, request, chat, asked_tool) = (c.shell.clone(), ask.request_id.clone(), c.asks.chat.clone(), asked_tool.clone());
        ask_button(format!("ask-{id}:{}", ask.request_id), word, look, answered, destructive, &theme, move |cx| {
            if let Some(chat) = chat.clone() {
                let _ = shell.update(cx, |this, cx| this.answer_ask(chat, request.clone(), how(asked_tool.clone()), cx));
            }
        })
    };
    // (the ask in its card: under what it would run, Allow, Always allow <tool>, Deny, left to right; the
    // card's header names the tool, so no line asks it again)
    ask_actions()
        .pt(px(8.))
        .child(button("allow", say("common.allow", &[]), |_| AskHow::Allow, Some(true)))
        // (allowed now, and whenever this chat's agent asks for it again)
        .child(button("always", say("asks.always_allow", &[("tool", label.as_str().into())]), AskHow::Always, None))
        .child(button("deny", say("common.deny", &[]), |_| AskHow::Deny, Some(false)))
        // (handed to a Codex chat instead, where the host can: BaudeInternal#632)
        .when(c.asks.circumvent, |el| el.child(button("circumvent", say("circumvent.button", &[]), |_| AskHow::Circumvent, None)))
        .into_any_element()
}

/// claude's AskUserQuestion, drawn from the call's own input: each question, its header dim
/// before it, its options (one picked, or several if it says so) each with its description under it, and Other with a
/// box for one's own answer. Answer sends {question: the labels picked, comma-joined} back in the call's input once
/// every question has one; Skip declines them all.
fn question_form(tool: &ToolCall, ask: &client_core::wire::types::Ask, c: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    let _ = window;
    let theme = cx.theme().clone();
    let Some(form) = c.asks.questions.get(&ask.request_id).cloned() else { return div().into_any_element() };
    let answered = c.asks.answered.contains(&ask.request_id);
    let answers = form.answers(&tool.input, cx);
    let complete = !answers.is_empty() && answers.values().all(|v| v.as_str().is_some_and(|s| !s.is_empty()));
    let picks = form.picks.borrow().clone();
    let mut col = column().gap(px(10.)).pt(px(8.)).w_full();
    for (qi, (question, header, options, multi)) in questions(&tool.input).enumerate() {
        let (chosen, other) = picks.get(qi).cloned().unwrap_or_default();
        let mut q = column().gap(px(4.)).child(
            // (a long question wraps in the card, never past it: its text takes the row's room and no more)
            row()
                .items_start()
                .gap(px(8.))
                .min_w_0()
                .when(!header.is_empty(), |el| el.child(div().flex_shrink_0().text_color(theme.muted_foreground).child(header.clone())))
                .child(div().flex_1().min_w_0().font_weight(FontWeight::BOLD).child(question.clone())),
        );
        // (a pick: one of the question's (replacing what was picked, unless several may be), or Other)
        let pick = |at: Option<usize>| {
            let (form, shell) = (std::rc::Rc::clone(&form), c.shell.clone());
            move |_: &gpui::ClickEvent, _: &mut Window, cx: &mut App| {
                {
                    let mut picks = form.picks.borrow_mut();
                    if picks.len() <= qi {
                        picks.resize(qi + 1, Default::default());
                    }
                    let (chosen, other) = &mut picks[qi];
                    match at {
                        Some(i) if multi => {
                            if !chosen.remove(&i) {
                                chosen.insert(i);
                            }
                        }
                        Some(i) => {
                            chosen.clear();
                            chosen.insert(i);
                            *other = false;
                        }
                        None if multi => *other = !*other,
                        None => {
                            chosen.clear();
                            *other = true;
                        }
                    }
                }
                let _ = shell.update(cx, |_, cx| cx.notify());
            }
        };
        // (a radio's ring and dot for one pick, a check box's tick for several, as GTK's check buttons)
        let mark = |on: bool| {
            let ring = div()
                .mt(px(2.))
                .size(px(16.))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .border_1()
                .border_color(if on { theme.primary } else { theme.muted_foreground })
                .when(on, |el| el.bg(theme.primary));
            if multi {
                ring.rounded(px(4.).min(theme.radius)).when(on, |el| {
                    el.child(icon("adwaita/object-select-symbolic.svg").size(px(12.)).text_color(theme.primary_foreground))
                })
            } else {
                ring.rounded_full().when(on, |el| el.child(div().size(px(6.)).rounded_full().bg(theme.primary_foreground)))
            }
        };
        for (i, (label, description)) in options.iter().enumerate() {
            let on = chosen.contains(&i);
            q = q.child(
                row()
                    .id(SharedString::from(format!("q:{}:{qi}:{i}", ask.request_id)))
                    .items_start()
                    .gap(px(8.))
                    .px(px(6.))
                    .py(px(4.))
                    .rounded(px(6.).min(theme.radius))
                    .when(!answered, |el| el.cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.05))).on_click(pick(Some(i))))
                    .child(mark(on))
                    .child(
                        column()
                            .flex_1()
                            .min_w_0()
                            .child(label.clone())
                            .when(!description.is_empty(), |el| el.child(div().text_color(theme.muted_foreground).child(description.clone()))),
                    ),
            );
        }
        q = q.child(
            row()
                .id(SharedString::from(format!("q:{}:{qi}:other", ask.request_id)))
                .items_start()
                .gap(px(8.))
                .px(px(6.))
                .py(px(4.))
                .rounded(px(6.).min(theme.radius))
                .when(!answered, |el| el.cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.05))).on_click(pick(None)))
                .child(mark(other))
                .child(say("common.other", &[])),
        );
        if other && let Some(own) = form.own.get(qi) {
            q = q.child(div().pl(px(30.)).child(gpui_kit::input::Input::new(own).disabled(answered)));
        }
        col = col.child(q);
    }
    let (shell, chat, request, input) = (c.shell.clone(), c.asks.chat.clone(), ask.request_id.clone(), tool.input.clone());
    let (shell2, chat2, request2) = (c.shell.clone(), c.asks.chat.clone(), ask.request_id.clone());
    let can_answer = complete && !answered;
    col.child(
        row()
            .gap(px(6.))
            .child(
                div()
                    .id(SharedString::from(format!("q-answer:{}", ask.request_id)))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(6.).min(theme.radius))
                    .bg(theme.primary)
                    .text_color(theme.primary_foreground)
                    .font_weight(FontWeight::BOLD)
                    .when(!can_answer, |el| el.opacity(0.5))
                    .when(can_answer, |el| {
                        let form = std::rc::Rc::clone(&form);
                        el.cursor_pointer().on_click(move |_, _, cx| {
                            let Some(chat) = chat.clone() else { return };
                            let mut updated = input.clone();
                            let answers = form.answers(&input, cx);
                            if let Some(map) = updated.as_object_mut() {
                                map.insert("answers".into(), serde_json::Value::Object(answers));
                            }
                            let _ = shell.update(cx, |this, cx| this.answer_ask(chat, request.clone(), AskHow::Answered(updated), cx));
                        })
                    })
                    .child(say("asks.answer", &[])),
            )
            .child(
                div()
                    .id(SharedString::from(format!("q-skip:{}", ask.request_id)))
                    .h(px(28.))
                    .px(px(12.))
                    .flex()
                    .items_center()
                    .rounded(px(6.).min(theme.radius))
                    .when(answered, |el| el.opacity(0.5))
                    .when(!answered, |el| {
                        el.cursor_pointer().hover(|s| s.bg(theme.foreground.opacity(0.08))).on_click(move |_, _, cx| {
                            if let Some(chat) = chat2.clone() {
                                let _ = shell2.update(cx, |this, cx| this.answer_ask(chat, request2.clone(), AskHow::Skip, cx));
                            }
                        })
                    })
                    .child(say("asks.skip", &[])),
            ),
    )
    .into_any_element()
}

/// What a call was given, as its kind reads best (tool_view::input_view).
fn input_view(tool: &ToolCall, c: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    let m = c.metrics;
    let note = |text: String| div().text_size(px(m.caption)).text_color(theme.muted_foreground).child(text);
    let id = |part: &str| ElementId::from(SharedString::from(format!("{}:{}:{part}", c.index, tool.id)));
    match tool_view::input_view(tool) {
        InputView::Diff { note: said, hunks } => {
            let lang = tool_view::diff_language(tool, &hunks);
            column()
                .gap(px(6.))
                .children(said.map(note))
                .children(hunks.iter().enumerate().map(|(n, h)| diff_box(h, &lang, &format!("{}:in:{n}", tool.id), m, cx.theme().list, window, cx)))
                .into_any_element()
        }
        InputView::Write { note: said, text, lang } => column()
            .gap(px(6.))
            .child(note(said))
            .child(code_box(&format!("{}:in", tool.id), &text, &lang, m, cx.theme().list, window, cx))
            .into_any_element(),
        InputView::Todos(todos) => column()
            .gap(px(2.))
            .children(todos.into_iter().map(|t| {
                row()
                    .gap(px(8.))
                    .items_start()
                    .child(div().flex_shrink_0().child(t.state.mark()))
                    .child(div().flex_1().min_w_0().when(t.state == TodoState::Done, |el| el.line_through()).child(t.text))
            }))
            .into_any_element(),
        InputView::Pattern { pattern, rest } => column()
            .gap(px(6.))
            .child(code_box(&format!("{}:in", tool.id), &pattern, "", m, cx.theme().list, window, cx))
            .children((!rest.is_empty()).then(|| kv_table(&tool.id, &rest, m, window, cx)))
            .into_any_element(),
        InputView::Fetch { url, web, prompt } => column()
            .gap(px(6.))
            .child(if web {
                let to = url.clone();
                div()
                    .id(id("url"))
                    .text_color(theme.link)
                    .cursor_pointer()
                    .child(url)
                    .link_menu(to.as_str())
                    .on_click(move |_, _, cx| cx.open_url(&to))
                    .into_any_element()
            } else {
                div().child(url).into_any_element()
            })
            .when(!prompt.is_empty(), |el| el.child((c.markdown)(id("prompt"), &prompt, window, cx)))
            .into_any_element(),
        InputView::Prompt { prompt, rest } => column()
            .gap(px(6.))
            .child((c.markdown)(id("prompt"), &prompt, window, cx))
            .children((!rest.is_empty()).then(|| kv_table(&tool.id, &rest, m, window, cx)))
            .into_any_element(),
        InputView::Selection { labels, rest } => column()
            .gap(px(4.))
            .children(labels.into_iter().map(|label| div().child(label)))
            .children((!rest.is_empty()).then(|| kv_table(&tool.id, &rest, m, window, cx)))
            .into_any_element(),
        InputView::Questions(questions) => column()
            .gap(px(2.))
            .children(questions.into_iter().map(|q| {
                column()
                    .gap(px(2.))
                    .child(div().font_weight(FontWeight::BOLD).child(q.question))
                    .children(q.options.into_iter().map(|(label, desc)| {
                        row()
                            .gap(px(8.))
                            .pl(px(8.))
                            .child(format!("•  {label}"))
                            .when(!desc.is_empty(), |el| el.child(div().opacity(0.6).child(desc)))
                    }))
                    .children(q.answer.map(|a| div().pl(px(8.)).child(format!("→  {a}"))))
            }))
            .into_any_element(),
        InputView::Shell { command, tools } if tools.is_empty() => code_box(&format!("{}:in", tool.id), &command, "bash", m, cx.theme().list, window, cx),
        // (the MCP tools it runs as commands, BaudeInternal#688: under it, each once, as the chat names a tool)
        InputView::Shell { command, tools } => {
            let theme = cx.theme().clone();
            column()
                .gap(px(6.))
                .child(code_box(&format!("{}:in", tool.id), &command, "bash", m, cx.theme().list, window, cx))
                .child(
                    row()
                        .flex_wrap()
                        .gap(px(4.))
                        .items_center()
                        .child(div().text_color(theme.muted_foreground).child(say("tool_calls.shell_calls", &[])))
                        .children(tools.into_iter().map(|t| {
                            div()
                                .px(px(6.))
                                .py(px(1.))
                                .rounded(px(6.).min(theme.radius))
                                .text_size(px(m.body * 0.9))
                                .bg(theme.foreground.opacity(0.08))
                                .child(t.label)
                        })),
                )
                .into_any_element()
        }
        InputView::Table(rows) => kv_table(&tool.id, &rows, m, window, cx),
        InputView::Json(json) => code_box(&format!("{}:in", tool.id), &json, "json", m, cx.theme().list, window, cx),
    }
}

/// A call's arguments as a table: each name in words, dim, at the right of its column; its value
/// at the left of the other, monospaced if it wasn't text, a block of its own if it's long.
fn kv_table(id: &str, rows: &[KvRow], m: Metrics, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    // (the names' column as wide as its widest: measured by eye, a character's width each)
    let widest = rows.iter().map(|r| r.key.chars().count()).max().unwrap_or(0) as f32;
    let key_w = (widest * m.body * 0.62).clamp(40., 200.);
    column()
        .gap(px(4.))
        .children(rows.iter().enumerate().map(|(n, r)| {
            row()
                .gap(px(12.))
                .items_start()
                // (a name's never broken over two lines: "promp / t")
                .child(div().flex_shrink_0().w(px(key_w)).truncate().text_right().text_color(theme.muted_foreground).child(r.key.clone()))
                .child(div().flex_1().min_w_0().child(if r.block {
                    code_box(&format!("{id}:arg:{n}"), &r.value, "", m, cx.theme().list, window, cx)
                } else if r.mono {
                    div().font_family(theme.mono_font_family.clone()).text_size(px(m.mono)).child(r.value.clone()).into_any_element()
                } else {
                    div().child(r.value.clone()).into_any_element()
                }))
        }))
        .into_any_element()
}

/// What a call gave back, as its kind reads best (tool_view::output_view): a Read's file numbered and coloured, a
/// subagent's report or a search's prose as Markdown, anything else as it is.
fn output_view(tool: &ToolCall, text: &str, c: &Ctx, window: &mut Window, cx: &mut App) -> AnyElement {
    match tool_view::output_view(tool) {
        OutputView::Read { lang } => read_box(&format!("{}:out", tool.id), text, &lang, c.metrics, cx.theme().list, window, cx),
        OutputView::Markdown => {
            (c.markdown)(SharedString::from(format!("{}:{}:out", c.key, tool.id)).into(), text, window, cx)
        }
        OutputView::Plain => code_box(&format!("{}:out", tool.id), text, "", c.metrics, cx.theme().list, window, cx),
    }
}

fn colour([r, g, b]: [u8; 3]) -> gpui::Hsla {
    rgb((u32::from(r) << 16) | (u32::from(g) << 8) | u32::from(b)).into()
}

/// A box of code (an output, a command, what was written): monospaced, coloured as lang if it's given, as tall as its
/// text up to a cap and scrolled past it; Copy in its corner, filled to match what the box is on.
pub(super) fn code_box(key: &str, text: &str, lang: &str, m: Metrics, on: gpui::Hsla, window: &mut Window, cx: &mut App) -> AnyElement {
    let dark = cx.theme().mode.is_dark();
    let text = text.trim_end();
    let highlights = if lang.is_empty() || text.len() > 100_000 {
        Vec::new()
    } else {
        code::spans(text, lang, dark)
            .into_iter()
            .map(|(a, b, rgb)| (a..b, HighlightStyle { color: Some(colour(rgb)), ..Default::default() }))
            .collect()
    };
    styled_box(key, text.to_owned(), highlights, text.to_owned(), m, on, window, cx)
}

/// A Read's output: its "   12→" numbers a dim gutter, its code coloured as its file's language, coloured without the
/// numbers so a heading, a #! or an indent still starts its line.
fn read_box(key: &str, text: &str, lang: &str, m: Metrics, on: gpui::Hsla, window: &mut Window, cx: &mut App) -> AnyElement {
    let dark = cx.theme().mode.is_dark();
    // (opaque: a see-through colour in a highlight was drawn as the text's own)
    let theme = cx.theme();
    let dim = {
        let (f, b) = (theme.foreground.to_rgb(), theme.background.to_rgb());
        let mix = |f: f32, b: f32| b + (f - b) * 0.45;
        gpui::Hsla::from(gpui::Rgba { r: mix(f.r, b.r), g: mix(f.g, b.g), b: mix(f.b, b.b), a: 1. })
    };
    let (shown, runs) = read_runs(text, lang, dark);
    let highlights = runs
        .into_iter()
        .map(|(range, rgb)| (range, HighlightStyle { color: Some(rgb.map_or(dim, colour)), ..Default::default() }))
        .collect();
    styled_box(key, shown, highlights, text.to_owned(), m, on, window, cx)
}

/// A Read's output as drawn, and its coloured runs (byte ranges, sorted, apart): a gutter's (None: dim) and the code's.
fn read_runs(text: &str, lang: &str, dark: bool) -> (String, Vec<(std::ops::Range<usize>, Option<[u8; 3]>)>) {
    let lines = tool_view::read_lines(text.trim_end());
    let (mut shown, mut code, mut runs, mut starts) = (String::new(), String::new(), Vec::new(), Vec::new());
    for (n, (gutter, line)) in lines.iter().enumerate() {
        if n > 0 {
            shown.push('\n');
            code.push('\n');
        }
        if !gutter.is_empty() {
            runs.push((shown.len()..shown.len() + gutter.len(), None));
        }
        shown.push_str(gutter);
        starts.push((code.len(), shown.len()));
        code.push_str(line);
        shown.push_str(line);
    }
    if !lang.is_empty() && code.len() <= 100_000 {
        // (a span of the joined code back to the shown text: by the line it's in)
        let to_shown = |i: usize| {
            let k = starts.partition_point(|(c, _)| *c <= i).saturating_sub(1);
            starts[k].1 + (i - starts[k].0)
        };
        for (a, b, rgb) in code::spans(&code, lang, dark) {
            if b > a {
                runs.push((to_shown(a)..to_shown(b - 1) + 1, Some(rgb)));
            }
        }
        runs.sort_by_key(|(r, _)| r.start);
    }
    (shown, runs)
}

/// An edit's hunk as its rows: each one's mark, its line, and whether it's one put in (None: how many more there are).
pub(super) fn diff_rows(hunk: &tool_view::Hunk) -> impl Iterator<Item = (&'static str, std::borrow::Cow<'_, str>, Option<bool>)> {
    let removed = hunk.old.iter().map(|line| ("− ", line.as_str().into(), Some(false)));
    let added = hunk.new.iter().map(|line| ("+ ", line.as_str().into(), Some(true)));
    let more = (hunk.more > 0).then(|| ("", say("tool_calls.more_lines", &[("n", (hunk.more as i64).into())]).into(), None));
    removed.chain(added).chain(more)
}

/// An edit's hunk: the lines it replaced on red, then those it put in on green; Copy copies
/// what it put in.
fn diff_box(hunk: &tool_view::Hunk, lang: &str, key: &str, m: Metrics, on: gpui::Hsla, window: &mut Window, cx: &mut App) -> AnyElement {
    // (the theme's red and green at the diff.*-line alphas, light or dark, each line's the box's width: as GTK's
    // .diff-del / .diff-add rows)
    let red = frontend_gpui::theme::token_or("diff.removed-line", colour([0xe5, 0x53, 0x4b]).opacity(0.22), cx);
    let green = frontend_gpui::theme::token_or("diff.added-line", colour([0x57, 0xab, 0x5a]).opacity(0.22), cx);
    let theme = cx.theme().clone();
    let mut lines = column();
    let colours = hunk.line_colours(lang, theme.mode.is_dark());
    for (n, (prefix, line, put_in)) in diff_rows(hunk).enumerate() {
        let bg = put_in.map(|put_in| if put_in { green } else { red });
        let highlights = colours.get(n).into_iter().flatten().map(|&(a, b, rgb)| {
            (a + prefix.len()..b + prefix.len(), HighlightStyle { color: Some(colour(rgb)), ..Default::default() })
        }).collect();
        let words = gpui_kit::text::SharedText::new(
            SharedString::from(format!("diff-text:{key}:{n}")), format!("{prefix}{line}"), highlights, window, cx,
        );
        lines = lines.child(
            div().w_full().px(px(8.)).when_some(bg, |d, bg| d.bg(bg)).when(bg.is_none(), |d| d.text_color(theme.muted_foreground)).child(words),
        );
    }
    code_frame(key, lines.into_any_element(), hunk.put_in(), 0., m, on, window, cx)
}

/// The box code's drawn in: its text with its highlights, Copy (copying `copied`) in its corner.
fn styled_box(
    key: &str,
    text: String,
    highlights: Vec<(std::ops::Range<usize>, HighlightStyle)>,
    copied: String,
    m: Metrics,
    on: gpui::Hsla,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    // (selectable by the chat's own selection, as the Markdown around it: a part of an output copied as it's dragged
    // over, not only all of it by Copy)
    let inner = gpui_kit::text::SharedText::new(SharedString::from(format!("code-text:{key}")), text, highlights, window, cx);
    code_frame(key, inner.into_any_element(), copied, 8., m, on, window, cx)
}

/// The box code's drawn in, around inner (pad: its sides' room; a diff's rows run to its edges), Copy (copying
/// `copied`) in its corner.
fn code_frame(key: &str, inner: AnyElement, copied: String, pad: f32, m: Metrics, on: gpui::Hsla, window: &mut Window, cx: &mut App) -> AnyElement {
    let theme = cx.theme().clone();
    // (by where it is, its call's and its part's, not its text: two boxes with the same text are two boxes)
    let key = frontend_gpui::ui::hash(key);
    let dim = theme.muted_foreground;
    let id = SharedString::from(format!("code:{key:x}"));
    let handle = window.use_keyed_state(gpui::ElementId::from((gpui::ElementId::from(id.clone()), "scroll")), cx, |_, _| gpui::ScrollHandle::new()).read(cx).clone();
    let on_box = div()
        .id(id)
        .max_h(px(m.code_max))
        .overflow_y_scroll()
        .rounded(px(m.code))
        .bg(gpui_kit::text::code_shade(cx))
        .py(px(8.))
        .px(px(pad))
        .font_family(theme.mono_font_family.clone())
        .text_size(px(m.mono));
    gpui_kit::inner_scroll::code_scroll(on_box, &handle, inner, window, cx)
        .w_full()
        .child(
            gpui_kit::text::CodeCorner::new(
                on,
                px(m.code),
                div()
                    .id(SharedString::from(format!("copy-code:{key:x}")))
                    .pt(px(6.))
                    .pr(px(8.))
                    .pl(px(4.))
                    .pb(px(3.))
                    .cursor_pointer()
                    .tooltip(|window, cx| gpui_kit::tooltip::Tooltip::new(say("common.copy", &[])).build(window, cx))
                    .child(icon("adwaita/edit-copy-symbolic.svg").text_color(dim))
                    .on_click(move |_, _, cx| cx.write_to_clipboard(gpui::ClipboardItem::new_string(copied.clone()))),
            ),
        )
        .into_any_element()
}

/// A picture in a tool's card: at most `PICTURE_MAX_H` tall and as wide as the card, its shape kept (a wide or a long
/// one shrunk to fit, never off the card's side); as far from the card's bottom as from its side.
fn picture(tool: &ToolCall, image: &ToolImage, n: usize, c: &Ctx, cx: &mut App) -> AnyElement {
    let m = c.metrics;
    let Some((w, h)) = frontend_gpui::picture::size(&image.data) else { return div().into_any_element() };
    let room = (m.chat_max - 2. * CARD_H - 2.).max(40.);
    let (w, h) = (w.max(1) as f32, h.max(1) as f32);
    let scale = (room / w).min(PICTURE_MAX_H / h).min(1.);
    let theme = cx.theme().clone();
    let key = format!("picture:{}:{n}", tool.id);
    let el = div()
        .id(SharedString::from(key.clone()))
        .mt(px(UNDER_LINE))
        .mb(px(CARD_H - CARD_V))
        .rounded(px(4.))
        .border_1()
        .border_color(theme.border.opacity(0.5))
        .w(px(w * scale))
        .max_w_full()
        .child(shaped(image, w / h, PICTURE_MAX_H));
    // (a click opens it large, flown out of here; right-click, its menu: lightbox.rs)
    super::lightbox::interactive(el, key, super::lightbox::shown_of(tool, image), c.shell.clone())
}

/// A picture as wide as what it's in, and as tall as its shape makes that (a narrow chat's smaller, never cut off).
fn shaped(image: &ToolImage, shape: f32, tall: f32) -> impl IntoElement + use<> {
    div().relative().w_full().child(div().w_full().aspect_ratio(shape))
        .child(frontend_gpui::picture::thumbnail(&image.data, px(tall)).absolute().inset_0().size_full())
}

/// The pictures sent with a message: each as a tool's picture is drawn (at most PICTURE_MAX_H tall, the chat's width),
/// in a row on your side. (Drawn simply for now; no large view on a click yet.)
pub(super) fn sent_pictures(images: &[ToolImage], c: &Ctx, cx: &mut App) -> AnyElement {
    let room = (c.metrics.chat_max * 0.86).max(40.);
    div().flex().flex_wrap().justify_end().gap(px(8.)).children(sent_each(images, room, PICTURE_MAX_H, c, cx)).into_any_element()
}

/// Pictures sent to the chat, each at most wide × tall, viewed large by a click.
pub(super) fn sent_each(images: &[ToolImage], wide: f32, tall: f32, c: &Ctx, cx: &App) -> Vec<AnyElement> {
    let edge = cx.theme().border.opacity(0.5);
    images
        .iter()
        .enumerate()
        .filter_map(|(n, image)| {
            let (w, h) = frontend_gpui::picture::size(&image.data)?;
            let (w, h) = (w.max(1) as f32, h.max(1) as f32);
            let scale = (wide / w).min(tall / h).min(1.);
            // (a click opens it large, among the chat's pictures in their order: lightbox.rs)
            let key = format!("sent:{:p}:{n}", std::sync::Arc::as_ptr(&image.data));
            let el = div()
                    .id(SharedString::from(key.clone()))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(edge)
                    .w(px(w * scale))
                    .max_w_full()
                    .child(shaped(image, w / h, tall));
            Some(super::lightbox::interactive(el, key, super::lightbox::shown_sent(image), c.shell.clone()))
        })
        .collect()
}

impl Shell {
    /// A chat's list with an open summary's heading pinned over its top as it's read (chat_marks::pinned). well: the
    /// chat's; none: Meta's conversation.
    pub(super) fn with_pinned(&self, list: AnyElement, well: Option<client_core::wells::WellId>, body: f32, cx: &gpui::Context<Self>) -> gpui::Div {
        let shell = cx.entity().downgrade();
        frontend_gpui::chat_marks::pinned(list, cx.theme().list, body, move |open, window, cx| {
            let _ = shell.update(cx, |this, cx| {
                // (a click in a tile makes it the active one: the heading's over the chat, which didn't hear it)
                if let Some(well) = well {
                    this.activate_well(well, true, window, cx);
                }
                match well {
                    Some(well) => drop(this.with_well(well, |this| {
                        this.collapse_room = None;
                        let list = this.list.clone();
                        this.fold_to_mark(open, &list);
                    })),
                    None => {
                        let list = this.meta.list().clone();
                        this.fold_to_mark(open, &list);
                    }
                }
                cx.notify();
            });
        })
        .flex_1()
        .min_h_0()
        .w_full()
    }

    /// The `summary:PX` scene: the chat's compaction's summary opened once it's read, the chat scrolled PX past its mark.
    #[cfg(feature = "snapshot")]
    pub(super) fn summary_scene(past: f32, cx: &mut gpui::Context<Self>) {
        cx.spawn(async move |weak, cx| {
            let mut found = None;
            for _ in 0..100 {
                cx.background_executor().timer(std::time::Duration::from_millis(100)).await;
                found = weak.update(cx, |this, cx| {
                    let (index, key) = this.shown.iter().enumerate().find_map(|(i, b)| match b.as_ref() {
                        client_core::history::ChatBlock::Compaction(c) => c.summary.is_some().then(|| (i, super::copied_text::compaction_key(c))),
                        _ => None,
                    })?;
                    this.disclosed.insert((key, false));
                    this.list.remeasure_items(index..index + 1);
                    cx.notify();
                    Some(index)
                }).ok().flatten();
                if found.is_some() {
                    break;
                }
            }
            let Some(index) = found else { return };
            // (laid out open first)
            cx.background_executor().timer(std::time::Duration::from_millis(500)).await;
            let _ = weak.update(cx, |this, cx| {
                this.list.pause_following_tail();
                this.list.scroll_to(gpui::ListOffset { item_ix: index, offset_in_item: px(past) });
                cx.notify();
            });
        })
        .detach();
    }

    /// A summary folded from its pinned heading: its mark at the top of the chat.
    fn fold_to_mark(&mut self, open: &frontend_gpui::chat_marks::Open, list: &gpui::ListState) {
        self.disclosed.remove(&(open.key.clone(), false));
        if open.index < list.item_count() {
            list.pause_following_tail();
            list.remeasure_items(open.index..open.index + 1);
            list.scroll_to(gpui::ListOffset { item_ix: open.index, offset_in_item: px(0.) });
        }
    }
}

/// The `tools` scene: a call of each kind its card draws differently, their parts opened, for a shot of them all
/// (GTK's tool-output scenes: edit, todo, mcp, read, interrupted, in-run). The blocks, and the keys to open.
pub(super) fn scene_blocks() -> (Vec<Arc<history::ChatBlock>>, Vec<(String, bool)>) {
    use history::ChatBlock;
    let call = |id: &str, name: &str, input: serde_json::Value, output: Option<&str>| ToolCall {
        id: id.into(),
        name: name.into(),
        description: client_core::history::summarize_tool(name, &input),
        body: input
            .get("command")
            .and_then(serde_json::Value::as_str)
            .map_or_else(|| serde_json::to_string_pretty(&input).unwrap_or_default(), str::to_owned),
        input,
        output: output.map(str::to_owned),
        images: Vec::new(),
        failed: false,
        ended: true,
        interrupted: false,
        background: None,
    };
    let edit = call(
        "scene-edit",
        "Edit",
        serde_json::json!({"file_path": "/tmp/x.rs", "old_string": "fn one() {}\nfn two() {}", "new_string": "fn one() -> u8 { 1 }\nfn two() {}\n/// Three, whose line is longer than the card is wide: it wraps there or scrolls sideways, as Wrap long lines says, its colour under all of it.\nfn three() {}"}),
        Some("The file /tmp/x.rs has been updated successfully."),
    );
    let todo = call(
        "scene-todo",
        "TodoWrite",
        serde_json::json!({"todos": [
            {"content": "Read the code", "status": "completed"},
            {"content": "Write the fix", "status": "in_progress"},
            {"content": "Ship it", "status": "pending"}]}),
        None,
    );
    let mcp = call(
        "scene-mcp",
        "mcp__mesh__start_session",
        serde_json::json!({"host": "a-host", "model": "opus", "waitForReply": false, "prompt": "Do the thing.\nThen the other.", "cwd": ""}),
        Some("Started."),
    );
    let read = call(
        "scene-read",
        "Read",
        serde_json::json!({"file_path": "/tmp/x.py"}),
        Some("     1→#!/usr/bin/env python3\n     2→# a comment\n     3→def f(x):\n     4→    return x + 1  # one more\n"),
    );
    // (a subagent's call: View beside its Prompt)
    let agent = call(
        "scene-agent",
        "Agent",
        serde_json::json!({"description": "Find the flaky test", "prompt": "Run the suite three times and say which test fails."}),
        Some("The flaky one is `history::paging` (fails 1 run in 3)."),
    );
    let mut stopped = call("scene-stopped", "Bash", serde_json::json!({"command": "cargo build --release", "description": "Build it"}), None);
    stopped.interrupted = true;
    let mut asking = call("scene-asking", "Bash", serde_json::json!({"command": "rm -rf build", "description": "Clean the build"}), None);
    asking.ended = false;
    let mut failed = call("scene-failed", "Bash", serde_json::json!({"command": "false", "description": "Fail"}), Some("exit status 1"));
    failed.failed = true;
    // (a command that runs MCP tools as commands: what it calls under it, BaudeInternal#688)
    let shell_mcp = call(
        "scene-shell-mcp",
        "Bash",
        serde_json::json!({"command": "for id in $(mcp__mesh__chats --host cache | jq -r '.[].id'); do\n  mcp__mesh__read_chat --session \"$id\" --last 1 | jq -r '.messages[-1].text' | tr '\\n' ' ' | sed 's/  */ /g' | cut -c1-200 >> /tmp/last-messages.txt\ndone | mcp__chat__ask_user --text \"$(cat)\"", "description": "Read each chat's last message"}),
        Some("asked"),
    );
    let first = call("scene-run-0", "Grep", serde_json::json!({"pattern": "fn main", "path": "src"}), Some("src/main.rs"));
    let second = call("scene-run-1", "Glob", serde_json::json!({"pattern": "**/*.rs"}), Some("src/main.rs\nsrc/lib.rs"));
    let run = history::ToolRun(vec![Arc::new(ChatBlock::Tool(first)), Arc::new(ChatBlock::Tool(second))]);
    let open = vec![
        ("scene-search".into(), false),
        ("scene-edit".into(), false),
        ("scene-todo".into(), false),
        ("scene-mcp".into(), false),
        ("scene-shell-mcp".into(), false),
        ("scene-read".into(), true),
        ("scene-failed".into(), true),
        (tool_view::run_key(&run), false),
        ("scene-run-0".into(), false),
    ];
    let blocks = [
        ChatBlock::Tool(agent),
        ChatBlock::Tool(todo),
        ChatBlock::Tool(mcp),
        ChatBlock::Tool(read),
        ChatBlock::Tool(stopped),
        ChatBlock::Tool(asking),
        ChatBlock::Tool(failed),
        ChatBlock::Tools(run),
        ChatBlock::Tool(edit),
        ChatBlock::Tool(shell_mcp),
        ChatBlock::Tool(call("scene-search", "ToolSearch", serde_json::json!({
            "query": "select:mcp__mesh__call_op,mcp__chat__ask_user,Read",
            "max_results": 3
        }), Some("3"))),
    ]
    .into_iter()
    .map(Arc::new)
    .collect();
    (blocks, open)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folded run on its own in a window, closed or open.
    struct OneRun {
        run: ToolRun,
        open: bool,
        zoom: f32,
        skin: Skin,
        metrics: Metrics,
    }

    impl gpui::Render for OneRun {
        fn render(&mut self, window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let metrics = self.metrics.zoomed(self.zoom);
            let disclosed = self.open.then(|| (tool_view::run_key(&self.run), false)).into_iter().collect();
            let (asks, shell) = (Asks::default(), gpui::WeakEntity::new_invalid());
            let markdown = |_: ElementId, text: &str, _: &mut Window, _: &mut App| div().child(text.to_owned()).into_any_element();
            let c = Ctx { skin: &self.skin, disclosed: &disclosed, asks: &asks, shell: &shell, index: 0, key: 0, metrics, markdown: &markdown };
            // (a part of a px down, as a scrolled chat's rows are)
            div().size_full().pt(px(20.3)).text_size(px(metrics.body)).child(run_view(&self.run, &c, window, cx))
        }
    }

    #[gpui::test]
    fn a_runs_header_stays_put_as_it_opens(cx: &mut gpui::TestAppContext) {
        use super::super::disclosure_probe;
        cx.update(gpui_kit::init);
        let theme = frontend_gpui::theme::load(None).unwrap();
        // (its calls; whether one read a picture; whether they've ended)
        for (calls, picture, ended) in [(3, false, true), (3, true, true), (2, false, false), (2, true, false), (12, true, true)] {
            let run = disclosure_probe::run("case", calls, picture, ended);
            let key = tool_view::run_key(&run);
            let (view, cx) = cx.add_window_view(|_, _| OneRun {
                run, open: false, zoom: 1., skin: Skin::new(&theme, &[]), metrics: Metrics::of(&theme),
            });
            // (110 wide: its words cut short beside the pictures)
            for (width, zoom, scale) in [(900., 1., 1.), (900., 1., 2.), (900., 0.8, 2.), (900., 1.3, 2.), (900., 2., 1.5), (110., 1., 2.)] {
                cx.simulate_resize(gpui::size(px(width), px(900.)));
                cx.simulate_scale_factor_change(scale);
                let mut at = |open: bool| {
                    view.update(cx, |v, cx| {
                        (v.open, v.zoom) = (open, zoom);
                        cx.notify();
                    });
                    cx.run_until_parked();
                    let parts = disclosure_probe::take(&key).expect("the header drawn");
                    parts.iter().map(|b| (b.top(), b.bottom(), b.left())).collect::<Vec<_>>()
                };
                let closed = at(false);
                assert_eq!(closed, at(true), "opened: {calls} calls, picture {picture}, ended {ended}, {width} wide, zoom {zoom}, scale {scale}");
                assert_eq!(closed, at(false), "closed again");
            }
        }
    }

    #[test]
    fn a_reads_numbers_are_a_dim_gutter_apart_from_its_code() {
        let (shown, runs) = super::read_runs("     1→#!/usr/bin/env python3\n     2→def f(x):\n", "py", true);
        eprintln!("{shown:?}\n{runs:?}");
        assert!(runs.iter().any(|(r, c)| c.is_none() && &shown[r.clone()] == "     1→"));
        for pair in runs.windows(2) {
            assert!(pair[0].0.end <= pair[1].0.start, "{runs:?}");
        }
    }
}

/// The `quiet` scene: one of each of the chat's quiet blocks (a compaction, its summary opened; task notes, one failed;
/// a fold; an Inbox answer, its ask opened; Claude Code's notes, a commit's with Show in Git; an API error; an
/// interruption), for a shot of them all.
pub(super) fn quiet_blocks() -> (Vec<Arc<history::ChatBlock>>, Vec<(String, bool)>) {
    use history::{ChatBlock, CompactMeta, Compaction, InboxReply, TaskNote};
    let summary = "The person asked for the **sidebar** to match GTK's.\n\n- Rows indented\n- Tree lines drawn";
    let ask = "Which theme should the window open with?";
    let compaction = Compaction {
        meta: CompactMeta { trigger: Some("auto".into()), pre_tokens: Some(184_000), post_tokens: Some(12_000), duration_ms: Some(41_000.) },
        summary: Some(summary.into()),
        tools: vec!["Bash".into(), "Read".into()],
        ..Default::default()
    };
    let blocks = vec![
        ChatBlock::Compaction(compaction),
        ChatBlock::TaskNote(TaskNote { what: "Build".into(), desc: "cargo build --release".into(), ending: "finished".into(), failed: false }),
        ChatBlock::TaskNote(TaskNote { what: "Tests".into(), desc: "cargo test".into(), ending: "failed (exit 101)".into(), failed: true }),
        ChatBlock::Fold { title: "CI: checks passed on #1146".into(), text: "All 14 checks passed.".into() },
        ChatBlock::InboxReply(InboxReply {
            title: "Pick a theme".into(),
            task: Some("Morning brief".into()),
            by: None,
            pressed: Some("Christmas".into()),
            fields: vec![("Size".into(), "1250×900".into())],
            wrote: Some("Use the *snow* one.".into()),
            dismissed: false,
            the_ask: Some(ask.into()),
        }),
        // (Claude Code's own events: a commit with Show in Git, a warning: C-84)
        ChatBlock::Note(history::Note {
            text: "Committed on gpui/note-scene".into(),
            git: Some(history::GitAt { branch: "gpui/note-scene".into(), folder: None }),
            artifact_url: None, trust: None,
        }),
        ChatBlock::Note(history::Note { text: "Background agents stopped".into(), git: None, artifact_url: None, trust: None }),
        // (Claude not trusting the chat's folder: Trust This Folder beside it, C-96)
        ChatBlock::Note(history::Note {
            text: say("chat_notes.untrusted", &[("n", 2.into()), ("folder", "/tmp/demo".into())]),
            git: None,
            artifact_url: None, trust: Some(history::TrustAsk { folder: "/tmp/demo".into(), config: "/tmp/demo/.claude.json".into() }),
        }),
        ChatBlock::ApiError("API Error: 529 Overloaded. The service is busy; try again.".into()),
        ChatBlock::Interrupted,
    ]
    .into_iter()
    .map(Arc::new)
    .collect();
    let open = vec![(format!("compaction:{:x}", frontend_gpui::ui::hash(summary)), false), (format!("the-ask:{:x}", frontend_gpui::ui::hash(ask)), false)];
    (blocks, open)
}

/// What a call of the mesh's tools has on its card, else None: as the window last read the hosts' listings
/// (Shell::chat_asks); a card drawn elsewhere reads it without them.
pub(super) fn mesh_line(tool: &ToolCall, asks: &Asks) -> Option<client_core::mesh_card::Line> {
    client_core::mesh_card::kind(&tool.name)?;
    asks.mesh.get(&tool.id).cloned().or_else(|| client_core::mesh_card::line(tool, None, &client_core::state::AppState::default()))
}

/// A reply it couldn't read as one, or a refusal: under Output / Error, as the tool said it.
pub(super) fn mesh_unread(tool: &ToolCall) -> Option<&str> {
    tool.output.as_deref().filter(|t| tool.failed || serde_json::from_str::<client_core::mesh_card::Reply>(t).is_err())
}

/// A call of the mesh's tools that starts a session on a host or messages a chat there (GTK's
/// mesh_card), else None. A start: a line as a subagent's row is, [mark] its title in bold over its host and model and
/// what became of it, its Prompt toggle, ›, the whole line opening that chat as the sidebar does; a message: a grey
/// bubble at the left, "to <chat> on <host>" at its top (the chat a link to it), its words cut at MESSAGE_CUT with Show
/// more. Under either, once it's come, what the chat said back in a raised box. What's on it is
/// client_core::mesh_card::line's.
fn mesh_card(tool: &ToolCall, c: &Ctx, window: &mut Window, cx: &mut App) -> Option<AnyElement> {
    use client_core::mesh_card::{Kind, Mark};
    let line = mesh_line(tool, c.asks)?;
    let theme = cx.theme().clone();
    let m = c.metrics;
    // (a click on its line or its link: the chat opened as the sidebar does; one not listed here says so)
    let open = {
        let (shell, item, title, host, has_chat) =
            (c.shell.clone(), line.open.clone(), line.title.clone(), line.host.clone(), line.tip.is_some());
        move |window: &mut Window, cx: &mut App| {
            let _ = shell.update(cx, |this, cx| match &item {
                Some(item) => this.open_chat(item.clone(), window, cx),
                None if has_chat => {
                    let tip = match &host {
                        Some(h) => say("mesh_card.not_listed_on", &[("host", h.as_str().into())]),
                        None => say("mesh_card.not_listed", &[]),
                    };
                    this.toast(format!("{title}: {tip}"), cx);
                }
                None => {}
            });
        }
    };
    let answer = line.answer.as_ref().map(|(said, whole)| {
        column()
            .gap(px(4.))
            .mt(px(6.))
            .px(px(12.))
            .py(px(8.))
            .rounded(px(m.bubble))
            .bg(theme.foreground.opacity(0.06))
            .when(!whole, |el| {
                el.child(div().text_color(theme.foreground.opacity(0.6)).child(say("mesh_card.said_so_far", &[])))
            })
            .child((c.markdown)(SharedString::from(format!("{}:{}:mesh-answer", c.key, tool.id)).into(), said, window, cx))
    });
    if line.kind == Kind::Message {
        let lead = line.host.iter().count();
        let mut after: Vec<String> = line.sub.split(" · ").skip(lead).filter(|b| !b.is_empty()).map(str::to_owned).collect();
        if line.failure.is_some() {
            after.push(say("senders.not_sent", &[]));
        } else if tool.running() {
            // (the message tool's own wait argument: free form, read as a bool)
            let waits = tool.input.get("wait").and_then(serde_json::Value::as_bool) != Some(false);
            after.push(say(if waits { "senders.waiting_answer" } else { "senders.sending" }, &[]));
        }
        // ("to <chat> on <host>", the chat's name a link: the words around it as the copy puts them)
        let to = say("senders.to_who", &[("who", "\u{1}".into())]);
        let to = match &line.host {
            Some(h) => say("senders.on", &[("who", to.into()), ("where", h.as_str().into())]),
            None => to,
        };
        let (before, rest) = to.split_once('\u{1}').unwrap_or((to.as_str(), ""));
        let mut rest = rest.to_owned();
        for bit in &after {
            rest.push_str(" · ");
            rest.push_str(bit);
        }
        let open_link = open.clone();
        let head = div()
            .flex()
            .flex_wrap()
            .text_size(px(m.caption))
            .text_color(theme.muted_foreground)
            .child(before.to_owned())
            .child(
                div()
                    .id(SharedString::from(format!("mesh-to:{}", tool.id)))
                    .text_color(theme.link)
                    .cursor_pointer()
                    .hover(|s| s.underline())
                    .when_some(line.tip.clone(), |el, tip| {
                        el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    })
                    .child(line.title.clone())
                    .on_click(move |_, window, cx| open_link(window, cx)),
            )
            .child(rest);
        let bubble = column()
            .max_w(gpui::relative(0.86))
            .gap(px(6.))
            .rounded(px(m.bubble))
            .bg(theme.foreground.opacity(0.08))
            .px(px(12.))
            .py(px(8.))
            // (who it went to, its picture before: a Bot's, else its initials)
            .child(
                gpui::div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .children(super::view::sender_face(c.shell, Some(line.title.as_str()), line.open.as_ref(), false, cx))
                    .child(head),
            );
        let bubble = message_body(bubble, &tool.id, &line.said, c, window, cx);
        return Some(
            column()
                .w_full()
                .items_start()
                .child(bubble)
                .when_some(line.failure.clone(), |el, why| {
                    el.child(div().pl(px(4.)).text_size(px(m.caption)).text_color(theme.danger).child(why))
                })
                .children(answer)
                .into_any_element(),
        );
    }
    let mark = match line.mark {
        Mark::Running => gpui_kit::spinner::Spinner::new().small().color(theme.muted_foreground).into_any_element(),
        Mark::Interrupted => icon("adwaita/process-stop-symbolic.svg").text_color(theme.muted_foreground).into_any_element(),
        Mark::Error => icon("adwaita/window-close-symbolic.svg").text_color(theme.danger).into_any_element(),
        Mark::Done => icon("adwaita/object-select-symbolic.svg").text_color(theme.success).into_any_element(),
        Mark::Asleep => icon("baude/baude-sleeping-symbolic.svg").text_color(theme.muted_foreground).into_any_element(),
    };
    let prompt_open = c.disclosed.contains(&(tool.id.clone(), false));
    let unread = mesh_unread(tool);
    let output_open = unread.is_some() && c.disclosed.contains(&(tool.id.clone(), true));
    let pill = |word: String, out: bool, open: bool| disclosure_pill(word, out, open, tool, c, &theme);
    let openable = line.tip.is_some();
    let head = row()
        .id(SharedString::from(format!("mesh-head:{}", tool.id)))
        .gap(px(10.))
        .px(px(CARD_H))
        .py(px(7.))
        .rounded(px(7.))
        .child(div().flex_shrink_0().size(px(16.)).flex().items_center().justify_center().child(mark))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(div().truncate().font_weight(FontWeight::BOLD).child(line.title.clone()))
                .when(!line.sub.is_empty(), |el| {
                    el.child(
                        div()
                            .id(SharedString::from(format!("mesh-sub:{}", tool.id)))
                            .truncate()
                            .text_size(px(m.caption))
                            .text_color(theme.muted_foreground)
                            .when_some(line.slug.clone(), |el, slug| {
                                el.tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(slug.clone()).build(window, cx))
                            })
                            .child(line.sub.clone()),
                    )
                }),
        )
        .child(pill(say("common.prompt", &[]), false, prompt_open))
        .when_some(unread.as_ref(), |el, _| {
            el.child(pill(say(if tool.failed { "meta.error" } else { "meta.output" }, &[]), true, output_open))
        })
        .when(openable, |el| {
            let tip = line.tip.clone().unwrap_or_default();
            el.child(icon("adwaita/go-next-symbolic.svg").text_color(theme.foreground.opacity(0.55)))
                .cursor_pointer()
                .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                .on_click(move |_, window, cx| open(window, cx))
        });
    let border = if line.mark == Mark::Error { frontend_gpui::theme::token_or("libadwaita.error_color", theme.danger, cx) } else { theme.border };
    Some(
        column()
            .w_full()
            .min_w_0()
            .child(
                column()
                    .w_full()
                    .min_w_0()
                    .border_1()
                    .border_color(border)
                    .rounded(px(m.card))
                    .map(|el| c.skin.dress(el, &c.skin.css(&[FRAME, INSIDE, Node::new("box", &["tool-card"])])))
                    .child(head)
                    .when(prompt_open, |el| el.child(div().px(px(CARD_H)).pb(px(8.)).child(input_view(tool, c, window, cx))))
                    .when_some(unread.filter(|_| output_open), |el, text| {
                        el.child(div().px(px(CARD_H)).pb(px(8.)).child(output_view(tool, text, c, window, cx)))
                    }),
            )
            .children(answer)
            .into_any_element(),
    )
}

/// A message's words, at most this tall till Show more (GTK's CUT).
const MESSAGE_CUT: f32 = 160.;

/// Keep the same measured height and expansion control at both ends of a message.
pub(super) fn message_body(
    bubble: gpui::Div,
    id: &str,
    text: &str,
    c: &Ctx,
    window: &mut Window,
    cx: &mut App,
) -> gpui::Div {
    let theme = cx.theme().clone();
    // (its words cut MESSAGE_CUT down, Show more under them where they're long)
    let more_key = (format!("{}:more", id), false);
    let more = c.disclosed.contains(&more_key);
    // (long: its words laid out taller than the cut, as last drawn (GTK's vadjustment.upper > CUT); measured again
    // as it's drawn, its item measured again where that's changed)
    let tall_key = id.to_owned();
    let long = MESSAGE_TALL.with_borrow(|t| t.get(&tall_key).copied().unwrap_or(false));
    let (shell, index) = (c.shell.clone(), c.index);
    let (measure_shell, measure_index) = (c.shell.clone(), c.index);
    bubble
        .child(
            div()
                .when(!more, |el| el.max_h(px(MESSAGE_CUT)).overflow_hidden())
                .on_children_prepainted(move |bounds, _, cx| {
                    let Some(words) = bounds.first() else { return };
                    let tall = f32::from(words.size.height) > MESSAGE_CUT + 1.;
                    let was = MESSAGE_TALL.with_borrow_mut(|t| t.insert(tall_key.clone(), tall));
                    if was.unwrap_or(false) != tall {
                        let shell = measure_shell.clone();
                        cx.defer(move |cx| {
                            let _ = shell.update(cx, |this, cx| {
                                // (its Show more isn't new text, to be followed)
                                if let Some(held) = &mut this.collapse_room {
                                    held.settled = false;
                                }
                                if measure_index < this.list.item_count() {
                                    this.list.remeasure_items(measure_index..measure_index + 1);
                                }
                                cx.notify();
                            });
                        });
                    }
                })
                .child((c.markdown)(SharedString::from(format!("{}:{}:mesh-said", c.key, id)).into(), text, window, cx)),
        )
        .when(long, |el| {
            el.child(
                div()
                    .id(SharedString::from(format!("mesh-more:{}", id)))
                    .text_color(theme.link)
                    .cursor_pointer()
                    .child(say(if more { "inbox.show_less" } else { "git.show_more" }, &[]))
                    .on_click(move |_, _, cx| toggle(&shell, more_key.clone(), index, cx)),
            )
        })
}

thread_local! {
    /// The messages' words laid out taller than MESSAGE_CUT, by their call's id, as last drawn: their Show more's.
    static MESSAGE_TALL: RefCell<std::collections::HashMap<String, bool>> = RefCell::default();
}

/// The `mesh` scene: the mesh's calls as their cards draw them (GTK's tool-output:x mcp and message): a start done with
/// its answer, one still going, one whose host was lost (what it had said so far), its Prompt opened; a message
/// waiting for its answer, one answered (long: Show more), one that couldn't be sent.
pub(super) fn mesh_blocks() -> (Vec<Arc<history::ChatBlock>>, Vec<(String, bool)>) {
    use history::ChatBlock;
    let call = |id: &str, name: &str, input: serde_json::Value, output: Option<&str>| ToolCall {
        id: id.into(),
        name: format!("mcp__mesh__{name}"),
        description: String::new(),
        body: serde_json::to_string_pretty(&input).unwrap_or_default(),
        input,
        output: output.map(str::to_owned),
        images: Vec::new(),
        failed: false,
        ended: output.is_some(),
        interrupted: false,
        background: None,
    };
    let done = call(
        "mesh-done",
        "start_session",
        serde_json::json!({"title": "Fix the flaky paging test", "host": "build-box", "model": "opus", "prompt": "Run the paging tests three times and fix the one that fails."}),
        Some(r#"{"session":"scene-s1","host_name":"build-box","answer":"Fixed: `history::paging` raced the page fetch. It passes 20 runs in a row now."}"#),
    );
    let going = call(
        "mesh-going",
        "start_session",
        serde_json::json!({"title": "Render the Settings pages", "host": "build-box", "model": "sonnet", "prompt": "Render every Settings page."}),
        None,
    );
    let lost = call(
        "mesh-lost",
        "start_session",
        serde_json::json!({"prompt": "Measure  the scroll\nframe times on a long chat", "host": "laptop"}),
        Some(r#"{"session":"scene-s2","host_name":"laptop","lost":true,"said_so_far":"Wheel scrolling holds 60 fps; flinging dips to"}"#),
    );
    let waiting = call(
        "mesh-waiting",
        "message_chat",
        serde_json::json!({"session": "scene-c1", "host": "build-box", "text": "Can you rebase onto main and push?"}),
        None,
    );
    let long = "Here's what changed since yesterday:\n\n- the sidebar rows are taller\n- the popover tails end on the border\n- ⌘K lost its Glossary header\n- the model palette is shared\n- scrolling holds 60 fps\n- the pending row is grey\n- pictures you send show on your side\n- the mesh cards are drawn\n\nTell me if anything looks off.";
    let answered = call(
        "mesh-answered",
        "message_chat",
        serde_json::json!({"session": "scene-c2", "host": "laptop", "text": long}),
        Some(r#"{"session":"scene-c2","host_name":"laptop","answer":"Thanks, all of it's in."}"#),
    );
    let mut refused = call(
        "mesh-refused",
        "message_chat",
        serde_json::json!({"session": "scene-c3", "host": "laptop", "text": "Stop the build."}),
        Some("That chat is archived: unarchive it first."),
    );
    refused.failed = true;
    let blocks = [going, lost, waiting, answered, refused, done].into_iter().map(|t| Arc::new(ChatBlock::Tool(t))).collect();
    (blocks, vec![("mesh-going".into(), false)])
}

/// The `ask-user:ID` scene's call: an ask_user whose result made the ask ID, which is shown under it while it waits.
pub(super) fn ask_user_block(id: &str) -> history::ChatBlock {
    history::ChatBlock::Tool(ToolCall {
        id: "scene-ask-user".into(),
        name: "mcp__chat__ask_user".into(),
        description: String::new(),
        body: String::new(),
        input: serde_json::json!({"title": "An ask", "body": "", "buttons": ["OK"]}),
        output: Some(serde_json::json!({"ask": id, "status": "waiting"}).to_string()),
        images: Vec::new(),
        failed: false,
        ended: true,
        interrupted: false,
        background: None,
    })
}

/// The ask-question scene's call: claude's AskUserQuestion still running, its questions whole (GTK's scene's).
pub(super) fn question_block() -> history::ChatBlock {
    let input = serde_json::json!({"questions": [
        {"header": "Storage", "question": "Where should drafts be kept while you're writing them, given that some of them run long, may be picked up again on another machine later in the day, and shouldn't be lost if the app is closed or the machine restarts before they're sent?", "multiSelect": false, "options": [
            {"label": "On the host", "description": "The same on every device"},
            {"label": "On this Mac", "description": "Only this window sees it"}]},
        {"header": "Platforms", "question": "Which builds should run?", "multiSelect": true, "options": [
            {"label": "macOS"}, {"label": "Linux"}, {"label": "Windows"}]}]});
    history::ChatBlock::Tool(ToolCall {
        id: "scene-question".into(),
        name: "AskUserQuestion".into(),
        description: String::new(),
        body: serde_json::to_string_pretty(&input).unwrap_or_default(),
        input,
        output: None,
        images: Vec::new(),
        failed: false,
        ended: false,
        interrupted: false,
        background: None,
    })
}

impl Shell {
    /// The asks no call shown waits on (client_core::tool_view::unplaced_asks), each a card of its own at the chat's end
    /// (GTK's unplaced_ask_card): its tool, what it would do (its input's description or title, else its input,
    /// shortened), Allow, Always allow <tool> and Deny, answered as an ask in a call's card is.
    pub(super) fn unplaced_ask_cards(&self, asks: &Asks, shown: &[Arc<history::ChatBlock>], metrics: super::view::Metrics, cx: &mut gpui::Context<Self>) -> Vec<AnyElement> {
        let Some(chat) = asks.chat.clone() else { return Vec::new() };
        let theme = cx.theme().clone();
        let destructive = frontend_gpui::theme::token_or("libadwaita.destructive_bg_color", theme.danger, cx);
        client_core::tool_view::unplaced_asks(shown, &asks.list)
            .into_iter()
            .map(|ask| {
                let tool = ask.tool.clone().flatten().unwrap_or_default();
                let label = if tool.is_empty() { say("asks.a_tool", &[]) } else { history::tool_label(&tool) };
                let input = ask.input.clone().flatten().unwrap_or_default();
                let what = input
                    .get("description")
                    .or_else(|| input.get("title"))
                    .and_then(serde_json::Value::as_str)
                    .map(str::to_owned)
                    .unwrap_or_else(|| serde_json::to_string(&input).unwrap_or_default());
                let answered = asks.answered.contains(&ask.request_id);
                let button = |id: &str, word: String, how: AskHow, look: Option<bool>| {
                    let (shell, chat, request) = (cx.entity().downgrade(), chat.clone(), ask.request_id.clone());
                    ask_button(format!("unplaced-{id}:{}", ask.request_id), word, look, answered, destructive, &theme, move |cx| {
                        let _ = shell.update(cx, |this, cx| this.answer_ask(chat.clone(), request.clone(), how.clone(), cx));
                    })
                };
                let always = say("asks.always_allow", &[("tool", label.as_str().into())]);
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .px(px(metrics.chat_h))
                    .pb(px(8.))
                    .child(
                        column()
                            .w_full()
                            .max_w(px(metrics.chat_max))
                            .gap(px(6.))
                            .p(px(10.))
                            .rounded(px(metrics.card))
                            .border_1()
                            .border_color(theme.warning)
                            .bg(theme.list)
                            .child(div().font_weight(FontWeight::BOLD).child(label))
                            .when(!what.is_empty() && what != "{}", |el| {
                                el.child(div().text_color(theme.muted_foreground).line_clamp(6).child(what))
                            })
                            .child(
                                ask_actions()
                                    .child(button("allow", say("common.allow", &[]), AskHow::Allow, Some(true)))
                                    // (no tool named: nothing to allow always)
                                    .when(!tool.is_empty(), |el| el.child(button("always", always, AskHow::Always(tool.clone()), None)))
                                    .child(button("deny", say("common.deny", &[]), AskHow::Deny, Some(false)))
                                    .when(asks.circumvent && tool != "AskUserQuestion", |el| el.child(button("circumvent", say("circumvent.button", &[]), AskHow::Circumvent, None))),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    }
}
