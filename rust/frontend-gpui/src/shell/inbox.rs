//! The Inbox page, as GTK's (frontend-gtk/src/inbox.rs), drawn from client-core's `inbox`: each ask a card (its
//! title, who asked and when, its body, its form and buttons, Dismiss, a box to write under it), those answered and
//! not yet taken, then Warnings, Pending and Running. The Ongoing rows are one place to hover and click each, a run's
//! lines inside it (BaudeInternal#630), with a face slot, a dot slot and an actions slot of one width down the list
//! (BaudeInternal#631).

use std::{collections::BTreeMap, future::Future};

use client_core::{
    connection::{Client, Error},
    copy::say,
    desktop::Dot,
    inbox::{self, AskRef, ChatRef, Filters},
    inboxask,
    side_panel::tasks::{self as forms, Field, FormValue},
    state::HostItem,
    wire::types::{InboxAskStatus, InboxButtonStyle},
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ParentElement,
    StatefulInteractiveElement, Styled, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{Input, InputEvent, InputState},
};

use super::Shell;

const FACE: f32 = 20.;
const DOT: f32 = 12.;
const ACTIONS: f32 = 128.;
/// A row's padding at its sides; what a chat's tree line hangs from is this far in, and deeper by INDENT a level.
const ROW_PAD: f32 = 8.;
/// The page's column at most, unless Full-width text is on (the chat's gap.chat-max).
const INBOX_MAX: f32 = 860.;

/// What's typed into the Inbox's asks: each text field and each box to write under one, by ask; switches and choices.
#[derive(Default)]
pub(super) struct InboxInputs {
    texts: BTreeMap<(String, usize), Entity<InputState>>,
    pub(super) writes: BTreeMap<String, Entity<InputState>>,
    picks: BTreeMap<(String, usize), FormValue>,
}

impl Shell {
    pub(super) fn show_inbox(&mut self, cx: &mut Context<Self>) {
        self.view.inbox_open = true;
        self.aside = None;
        cx.notify();
    }

    /// The Inbox, in the chat's place.
    pub(super) fn inbox_page(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let now = client_core::rt::now();
        let inbox = {
            let view = &self.view;
            let filters = Filters { query: &view.inbox_query, bots: &view.inbox_bots, hosts: &view.inbox_hosts };
            self.network.read(|app| inbox::inbox(app, &filters, now))
        };
        // (the ask-tints scene: one sample ask with a button in every style, in the place of what's asked)
        let inbox = if self.scene_ask_tints { sample_inbox(inbox) } else { inbox };
        let theme = cx.theme().clone();
        // (as wide as the chat's column, or the window's with Settings → Full-width text on, as the chat is)
        let full = self.area.settings.full_width();
        let mut col = div().flex().flex_col().gap(px(12.)).w_full().when(!full, |c| c.max_w(px(INBOX_MAX))).px(px(24.)).py(px(16.));
        for ask in &inbox.asks {
            col = col.child(self.ask_card(ask, window, cx));
        }
        if !inbox.replied.is_empty() {
            col = col.child(heading(say("inbox.comment_pending", &[]), &theme));
            for ask in &inbox.replied {
                col = col.child(self.ask_card(ask, window, cx));
            }
        }
        if !inbox.warnings.is_empty() {
            col = col.child(heading(say("usage_alerts.warnings", &[]), &theme));
            for (i, w) in inbox.warnings.iter().enumerate() {
                let line = inbox::warning_line(&w.alert, now);
                let (host, alert) = (w.host.clone(), w.alert.clone());
                col = col.child(
                    div().flex().items_center().gap(px(8.))
                        .child(div().flex_1().truncate().child(format!("⚠ {line}")))
                        .child(
                            div().id(("warn-dismiss", i)).cursor_pointer().font_weight(FontWeight::BOLD)
                                .child(say("code_apart.dismiss", &[]))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    let alert = alert.clone();
                                    this.inbox_act(&host, move |c| async move { c.usage_alert_dismiss(&alert).await }, cx);
                                })),
                        ),
                );
            }
        }
        for (title, rows, pending) in [
            (say("inbox.pending_requests", &[]), &inbox.pending, true),
            (say("signal.running", &[]), &inbox.running, false),
        ] {
            if rows.is_empty() {
                continue;
            }
            col = col.child(heading(title, &theme));
            // (a chat under the one that started it hangs from it by a line, as the sidebar's tree: no gap between
            // the rows, so the lines meet)
            // (deep only under a row of this section: one whose parent's in the other is at its top)
            let mut depths: Vec<usize> = Vec::with_capacity(rows.len());
            for r in rows.iter() {
                let most = depths.last().map_or(0, |d| d + 1);
                depths.push(r.depth.min(most));
            }
            let mut block = div().flex().flex_col();
            for (i, row) in rows.iter().enumerate() {
                block = block.child(self.chat_row(row, pending, i, &depths, cx));
            }
            col = col.child(block);
        }
        if let Some(empty) = &inbox.empty {
            col = col.child(div().w_full().pt(px(48.)).text_center().text_color(theme.muted_foreground).child(empty.clone()));
        }
        div().id("inbox-page").flex_1().min_h_0().w_full().overflow_y_scroll()
            .child(div().flex().justify_center().w_full().child(col))
            .into_any_element()
    }

    fn ask_card(&mut self, ask: &AskRef, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let id = ask.ask.id.clone();
        let when = ask.stopped_reason().unwrap_or_else(|| inbox::clock_when(ask.ask.at.as_f64().unwrap_or(0.0), client_core::rt::now()));
        let chat = HostItem { host: ask.host.clone(), id: ask.ask.session.clone() };
        let mut card = div().flex().flex_col().gap(px(8.)).p(px(14.)).rounded(px(12.))
            .bg(theme.foreground.opacity(0.05))
            .child(div().flex().gap(px(8.))
                .child(div().flex_1().font_weight(FontWeight::BOLD).when(ask.stopped(), |d| d.text_color(theme.muted_foreground)).child(ask.title()))
                .child(div().text_size(px(12.)).text_color(theme.muted_foreground).child(when)))
            .child(div().id(gpui::SharedString::from(format!("from-{id}"))).cursor_pointer()
                .text_size(px(12.)).text_color(theme.muted_foreground).child(ask.from_line())
                .on_click(cx.listener(move |this, _, window, cx| this.open_chat(chat.clone(), window, cx))));
        let Some(version) = ask.latest().cloned() else { return card.into_any_element() };
        // (its pictures drawn where they stand, fetched from its host by name and kept, as inboxview drew them;
        // their alt text till they're here)
        let number = ask.ask.versions.len().max(1);
        let host = ask.host.clone();
        let (body, missing) = inboxask::with_kept_pictures(&inboxask::body(ask, &version, false), &version, |name| {
            let path = inboxask::kept_picture(&host, &id, number, name);
            path.is_file().then_some(path)
        });
        for name in missing {
            self.fetch_ask_picture(&host, &id, number, name, cx);
        }
        card = card.child(gpui_kit::text::TextView::markdown(gpui::SharedString::from(format!("ask-body-{id}-{number}")), body, window, cx));
        if matches!(ask.ask.status, InboxAskStatus::Answered | InboxAskStatus::Withdrawn) {
            return card.into_any_element();
        }
        let fields: Vec<Field> = version.form.iter().map(Field::from_wire).collect();
        let start = forms::form_start(&fields);
        for (i, field) in fields.iter().enumerate() {
            let key = (id.clone(), i);
            let label = div().text_size(px(12.)).text_color(theme.muted_foreground).child(field.title().to_owned());
            match field.kind.as_str() {
                "bool" | "choice" => {
                    let now = self.inbox_inputs.picks.entry(key.clone()).or_insert_with(|| start[i].clone()).clone();
                    let mut line = div().flex().flex_wrap().gap(px(6.)).items_center().child(label);
                    let choices: Vec<(String, FormValue)> = match (field.kind.as_str(), &now) {
                        ("bool", _) => vec![("✓".into(), FormValue::Bool(true)), ("✗".into(), FormValue::Bool(false))],
                        _ => field.choices.clone().unwrap_or_default().into_iter().map(|c| (c.clone(), FormValue::Choice(c))).collect(),
                    };
                    for (j, (shown, value)) in choices.into_iter().enumerate() {
                        let on = value == now;
                        let k = key.clone();
                        line = line.child(div().id(gpui::SharedString::from(format!("pick-{id}-{i}-{j}"))).cursor_pointer()
                            .px(px(8.)).py(px(2.)).rounded(px(6.))
                            .bg(if on { theme.primary.opacity(0.25) } else { theme.foreground.opacity(0.06) })
                            .child(shown)
                            .on_click(cx.listener(move |this, _, _, cx| { this.inbox_inputs.picks.insert(k.clone(), value.clone()); cx.notify(); })));
                    }
                    card = card.child(line);
                }
                _ => {
                    let input = self.inbox_inputs.texts.entry(key).or_insert_with(|| {
                        let text = match &start[i] { FormValue::Text(t) => t.clone(), _ => String::new() };
                        cx.new(|cx| InputState::new(window, cx).default_value(text))
                    }).clone();
                    card = card.child(div().flex().flex_col().gap(px(4.)).child(label).child(Input::new(&input)));
                }
            }
        }
        let n = version.n.as_ref().and_then(|n| n.as_i64());
        let mut buttons = div().flex().flex_wrap().gap(px(6.));
        for (i, b) in version.buttons.iter().enumerate() {
            let primary = matches!(b.style, Some(InboxButtonStyle::Primary));
            // (one of the accent palette's: its colour (accent.*), white words on it, dark on yellow; as GTK's ask-tint)
            let tint = b
                .style
                .filter(|s| !matches!(s, InboxButtonStyle::Primary | InboxButtonStyle::Secondary))
                .and_then(|s| serde_json::to_value(s).ok())
                .and_then(|v| v.as_str().map(str::to_owned))
                .and_then(|name| {
                    let words = if name == "yellow" { gpui::black().opacity(0.8) } else { gpui::white() };
                    frontend_gpui::theme::token(&format!("accent.{name}"), cx).map(|bg| (bg, words))
                });
            let (host, id2, fields2) = (ask.host.clone(), id.clone(), fields.clone());
            buttons = buttons.child(div().id(gpui::SharedString::from(format!("press-{id}-{i}"))).cursor_pointer()
                .px(px(14.)).py(px(6.)).rounded(px(8.)).font_weight(FontWeight::BOLD)
                .map(|d| match tint {
                    Some((bg, words)) => d
                        .bg(bg)
                        .text_color(words)
                        // (lighter under the pointer, darker pressed: as GTK's image(alpha(currentColor, .1)) and black .12)
                        .hover(move |s| s.bg(bg.blend(words.opacity(0.1))))
                        .active(move |s| s.bg(bg.blend(gpui::black().opacity(0.12)))),
                    None => d
                        .bg(if primary { theme.primary } else { theme.foreground.opacity(0.1) })
                        .when(primary, |d| d.text_color(theme.primary_foreground)),
                })
                .child(b.label.clone())
                .on_click(cx.listener(move |this, _, _, cx| {
                    let values = this.ask_values(&id2, &fields2, cx);
                    let id = id2.clone();
                    this.inbox_act(&host, move |c| async move { c.inbox_press(&id, i, values, n).await }, cx);
                })));
        }
        let (host, id3) = (ask.host.clone(), id.clone());
        buttons = buttons.child(div().id(gpui::SharedString::from(format!("dismiss-{id}"))).cursor_pointer()
            .px(px(14.)).py(px(6.)).font_weight(FontWeight::BOLD).child(say("code_apart.dismiss", &[]))
            .on_click(cx.listener(move |this, _, _, cx| {
                let id = id3.clone();
                this.inbox_act(&host, move |c| async move { c.inbox_dismiss(&id, false).await }, cx);
            })));
        card = card.child(buttons);
        // (words written under it, answering it)
        let write = match self.inbox_inputs.writes.get(&id) {
            Some(w) => w.clone(),
            None => {
                let w = cx.new(|cx| {
                    InputState::new(window, cx)
                        .placeholder(say("inbox.reply_tip", &[]))
                        .styled(super::markdown_input::styler())
                });
                let (host, id4) = (ask.host.clone(), id.clone());
                cx.subscribe_in(&w, window, move |this, input, event, window, cx| {
                    if let InputEvent::PressEnter { .. } = event {
                        let text = input.read(cx).value().trim().to_owned();
                        if text.is_empty() { return; }
                        input.update(cx, |s, cx| s.set_value("", window, cx));
                        let id = id4.clone();
                        this.inbox_act(&host, move |c| async move { c.inbox_say(&id, &text, &[]).await }, cx);
                    }
                }).detach();
                self.inbox_inputs.writes.insert(id.clone(), w.clone());
                w
            }
        };
        card.child(Input::new(&write)).into_any_element()
    }

    /// An ask's form's values as they're sent with a press.
    fn ask_values(&self, id: &str, fields: &[Field], cx: &Context<Self>) -> serde_json::Map<String, serde_json::Value> {
        let start = forms::form_start(fields);
        let values: Vec<FormValue> = (0..fields.len()).map(|i| {
            let key = (id.to_owned(), i);
            if let Some(v) = self.inbox_inputs.picks.get(&key) { return v.clone(); }
            if let Some(input) = self.inbox_inputs.texts.get(&key) { return FormValue::Text(input.read(cx).value().to_string()); }
            start[i].clone()
        }).collect();
        forms::form_inputs(fields, &values).into_iter().filter_map(|(k, v)| Some((k, serde_json::to_value(v).ok()?))).collect()
    }

    /// A chat in Pending or Running: one row to hover and click, its runs' lines inside it; its actions beside it.
    fn chat_row(&mut self, row: &ChatRef, pending: bool, i: usize, depths: &[usize], cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let item = HostItem { host: row.host.clone(), id: row.chat.id.clone() };
        let dot = |d: Dot| {
            let colour = match d {
                Dot::Working => Some(theme.muted_foreground),
                Dot::Waiting => Some(theme.warning),
                Dot::Done => Some(theme.primary),
                Dot::Inactive => None,
            };
            div().w(px(DOT)).flex().justify_end().children(colour.map(|c| div().size(px(8.)).rounded_full().bg(c)))
        };
        let face = div().w(px(FACE)).flex_shrink_0().children(row.chat.bot.clone().flatten().map(|b| {
            super::prefs_kit::avatar(&b.name, FACE)
        }));
        let mut lines = div().flex().flex_col().gap(px(2.)).flex_1().min_w_0().child(
            div().flex().items_center().gap(px(8.))
                .child(face)
                .child(div().flex_1().min_w_0().truncate().child(client_core::desktop::chat_title(&row.chat)))
                .when(!row.tag.is_empty(), |d| d.child(div().text_size(px(11.)).text_color(theme.muted_foreground).child(row.tag.clone())))
                .when_some(row.model.clone(), |d, m| d.child(div().text_size(px(11.)).text_color(theme.muted_foreground).child(m.label)))
                .when(!pending, |d| d.child(div().text_size(px(11.)).text_color(theme.muted_foreground).child(row.host_label.clone())))
                .child(dot(row.dot)),
        );
        for (name, asking) in &row.runs {
            lines = lines.child(div().flex().items_center().gap(px(8.))
                .child(div().w(px(FACE)))
                .child(div().flex_1().min_w_0().truncate().text_size(px(12.)).text_color(theme.muted_foreground).child(name.clone()))
                .child(dot(if *asking { Dot::Waiting } else { Dot::Working })));
        }
        // (its indent kept: a px after it had taken it back)
        let open = div().id(("inbox-row", i + if pending { 0 } else { 10_000 })).flex().flex_1().min_w_0()
            .pl(px(ROW_PAD + depths[i] as f32 * super::sidebar_tree::INDENT)).pr(px(ROW_PAD)).py(px(4.)).rounded(px(6.)).cursor_pointer()
            .hover(|s| s.bg(gpui::black().opacity(0.08)))
            .child(lines)
            .on_click(cx.listener(move |this, _, window, cx| this.open_chat(item.clone(), window, cx)));
        let mut actions = div().w(px(ACTIONS)).flex_shrink_0().flex().justify_end().gap(px(6.));
        if let Some(p) = &row.permission {
            for (label, allow) in [(say("common.allow", &[]), true), (say("common.deny", &[]), false)] {
                let (host, session, request) = (row.host.clone(), row.chat.id.clone(), p.request_id.clone());
                actions = actions.child(div().id(gpui::SharedString::from(format!("perm-{}-{allow}", row.chat.id))).cursor_pointer()
                    .font_weight(FontWeight::BOLD).child(label)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        let (session, request) = (session.clone(), request.clone());
                        this.inbox_act(&host, move |c| async move { c.answer_permission(&session, &request, allow).await }, cx);
                    })));
            }
        } else if pending && row.chat.cut.as_ref().is_some_and(Option::is_some) {
            let (host, session) = (row.host.clone(), row.chat.id.clone());
            actions = actions.child(div().id(gpui::SharedString::from(format!("cont-{}", row.chat.id))).cursor_pointer()
                .font_weight(FontWeight::BOLD).child(say("common.continue", &[]))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let session = session.clone();
                    this.inbox_act(&host, move |c| async move { c.send_chat(&session, &say("cut_short.message", &[])).await.map(|_| ()) }, cx);
                })));
        }
        let line_ink = theme.foreground.opacity(0.35);
        let lines = super::sidebar_tree::Geometry::of_depths(
            depths,
            i,
            |j| ROW_PAD + depths[j] as f32 * super::sidebar_tree::INDENT,
            |_| FACE / 2.,
        )
        .segments_filling(4. + FACE / 2., line_ink);
        // (the lines over the row's hover shade; the row's first line at its top, where the lines meet it)
        div().relative().flex().items_start().gap(px(4.)).child(open).child(actions).children(lines).into_any_element()
    }

    /// An ask's picture fetched from its host and kept (inboxask::kept_picture), the page drawn again once it's here;
    /// each asked once.
    fn fetch_ask_picture(&mut self, host: &str, ask: &str, number: usize, name: String, cx: &mut Context<Self>) {
        let key = (host.to_owned(), ask.to_owned(), number, name.clone());
        // (asked once; one that couldn't be asked or failed asked again 30 s on)
        if self.inbox_fetching.get(&key).is_some_and(|tried| tried.is_none_or(|at| at.elapsed() < std::time::Duration::from_secs(30))) {
            return;
        }
        let Some(client) = self.network.client(host) else { return };
        self.inbox_fetching.insert(key.clone(), None);
        let (host_key, ask) = (host.to_owned(), ask.to_owned());
        // (fetched and kept as client-core keeps them, as GTK's: written whole, then put in place)
        let task = self.runtime.spawn(async move { client.keep_inbox_picture(&host_key, &ask, number, &name).await });
        cx.spawn(async move |weak, cx| {
            let done = matches!(task.await, Ok(Ok(())));
            let _ = weak.update(cx, |this, cx| {
                if !done {
                    this.inbox_fetching.insert(key, Some(std::time::Instant::now()));
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// What's asked of a host done on the runtime, its refusal toasted.
    fn inbox_act<F, Fut>(&mut self, host: &str, f: F, cx: &mut Context<Self>)
    where
        F: FnOnce(Client) -> Fut + Send + 'static,
        Fut: Future<Output = Result<(), Error>> + Send + 'static,
    {
        let client = self.network.client(host);
        let task = self.runtime.spawn(async move {
            match client {
                Some(c) => f(c).await.map_err(|e| e.to_string()),
                None => Err(say("sidebar.no_connection", &[])),
            }
        });
        cx.spawn(async move |weak, cx| {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            if let Err(why) = done {
                let _ = weak.update(cx, |this, cx| this.toast(why, cx));
            }
        })
        .detach();
    }
}

fn heading(title: String, theme: &gpui_kit::Theme) -> impl IntoElement {
    div().pt(px(8.)).text_size(px(12.)).font_weight(FontWeight::BOLD).text_color(theme.muted_foreground).child(title)
}

/// The ask-tints scene's Inbox: one ask, its buttons in every style an ask's button can take (primary, secondary and
/// the accent palette's), none of what's really asked.
fn sample_inbox(mut inbox: client_core::inbox::Inbox) -> client_core::inbox::Inbox {
    let styles = ["primary", "secondary", "blue", "teal", "green", "yellow", "orange", "red", "pink", "purple", "slate"];
    let buttons: Vec<serde_json::Value> =
        styles.iter().map(|s| serde_json::json!({"label": s[..1].to_uppercase() + &s[1..], "style": s})).collect();
    let ask = serde_json::json!({
        "id": "sample-ask", "session": "sample", "at": client_core::rt::now(), "status": "waiting",
        "versions": [{"at": client_core::rt::now(), "title": "Which colour should the build badge be?",
                      "body": "Each button is drawn in its own colour.", "pictures": [], "buttons": buttons, "form": []}]
    });
    if let Ok(ask) = serde_json::from_value(ask) {
        inbox.asks = vec![AskRef {
            host: String::new(),
            ask,
            asker: "Sample".into(),
            host_label: String::new(),
            alive: true,
            bot_face: None,
        }];
    }
    inbox.replied.clear();
    inbox.warnings.clear();
    inbox.dismissed.clear();
    inbox.pending.clear();
    inbox.running.clear();
    inbox.empty = None;
    inbox
}
