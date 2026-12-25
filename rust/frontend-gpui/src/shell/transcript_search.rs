//! ⌘⇧F / Ctrl+Shift+F: every chat's words on every host searched as it's typed (client_core::transcript_search, each
//! host's daemon searching its own index, fuzzily), the hits the best first, their matches shaded as every find in the
//! app is (found.match); one picked opens its chat with the words found in it (its find bar). GTK's transcript_search.rs.

use std::{rc::Rc, time::Duration};

use client_core::{copy::say, transcript_search::Found};
use gpui::{
    AnyElement, Context, Entity, FontWeight, HighlightStyle, InteractiveElement, IntoElement, ParentElement,
    ScrollHandle, SharedString, StatefulInteractiveElement, Styled, StyledText, Window, div, prelude::FluentBuilder, px,
};
use gpui_kit::{
    ActiveTheme,
    input::{Enter, Input, InputEvent, InputState, MoveDown, MoveUp},
};

use super::{Shell, area::Overlay, prefs_kit as kit, prefs_kit::Look};

/// How many hits are shown at most.
const LIMIT: usize = 60;
/// How long typing pauses before what's typed is searched.
const PAUSE: Duration = Duration::from_millis(90);

/// ⌘⇧F open: its search, what it's asked and been answered (each search numbered: an older one's answer, come after a
/// newer one began, dropped), what it shows, the one picked.
pub(super) struct TranscriptSearch {
    query: Entity<InputState>,
    /// Each change typed numbered: the search waits for typing to pause (the last one's number still the latest).
    typed: u64,
    asked: u64,
    answered: u64,
    /// What the search asked last was for (its find words come from it).
    asked_for: String,
    shown: Rc<Vec<Found>>,
    /// The search what's shown came from (its quick pass's hits shown before it's answered).
    shown_for: u64,
    pick: usize,
    /// Enter pressed before what's typed has been searched: the first of its hits opened once they come.
    pick_first: bool,
    scroll: ScrollHandle,
    /// What it's narrowed to (its pills, BaudeInternal#629): hosts and Bots only (since set from period as it's
    /// asked), the time period (PERIODS' place).
    filter: client_core::transcript_search::Filters,
    period: usize,
    _changes: gpui::Subscription,
}

impl Shell {
    /// Who wrote a chat's messages, as a result says it: You, or whose chat it is.
    fn said_by(&self, chat: &client_core::state::HostItem) -> String {
        use client_core::operators;
        self.network
            .read(|app| {
                let operator = app.session(chat)?.operator.clone().flatten()?;
                (!operators::mine(app, Some(&operator))).then(|| operators::Roster::read(app).person(&operator).name)
            })
            .unwrap_or_else(|| say("transcript_search.you", &[]))
    }

    /// ⌘⇧F's dialog opened (one at a time: pressed again in it, it's left be), query typed in it (a scene's).
    pub(super) fn open_transcript_search(&mut self, query: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.area.overlays.iter().any(|o| matches!(o, Overlay::TranscriptSearch)) {
            return;
        }
        let input = self.input(&say("transcript_search.placeholder", &[]), query, window, cx);
        input.update(cx, |i, cx| i.focus(window, cx));
        let changes = cx.subscribe_in(&input, window, |this: &mut Shell, _, event, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.ts_typed(cx);
            }
        });
        self.transcript_search = Some(TranscriptSearch {
            query: input,
            typed: 0,
            asked: 0,
            answered: 0,
            asked_for: String::new(),
            shown: Rc::default(),
            shown_for: 0,
            pick: 0,
            pick_first: false,
            scroll: ScrollHandle::new(),
            filter: Default::default(),
            period: 0,
            _changes: changes,
        });
        self.area.overlays.push(Overlay::TranscriptSearch);
        if !query.is_empty() {
            self.ts_typed(cx);
        }
        cx.notify();
    }

    pub(super) fn on_open_transcript_search(
        &mut self,
        _: &super::main_menu::OpenTranscriptSearch,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_transcript_search("", window, cx);
    }

    /// Something typed: searched once typing pauses, not at each letter.
    fn ts_typed(&mut self, cx: &mut Context<Self>) {
        let Some(ts) = self.transcript_search.as_mut() else { return };
        ts.typed += 1;
        let typed = ts.typed;
        cx.spawn(async move |weak, cx| {
            cx.background_executor().timer(PAUSE).await;
            let _ = weak.update(cx, |this, cx| {
                if this.transcript_search.as_ref().is_some_and(|ts| ts.typed == typed) {
                    this.ts_run(cx);
                }
            });
        })
        .detach();
    }

    /// What's typed searched on every host; its answer shown if it's still the latest asked.
    fn ts_run(&mut self, cx: &mut Context<Self>) {
        let Some(ts) = self.transcript_search.as_mut() else { return };
        let query = ts.query.read(cx).value().to_string();
        ts.asked += 1;
        let n = ts.asked;
        ts.asked_for = query.clone();
        if query.trim().is_empty() {
            ts.answered = n;
            ts.shown = Rc::default();
            ts.shown_for = n;
            ts.pick = 0;
            cx.notify();
            return;
        }
        // (the open and lately written chats searched too, quickly: their hits shown at once, still Searching…, till
        // the whole search's come in their place, BaudeInternal#670)
        // (its period from now, as GTK's: the quick pass no further back than RECENT_S)
        use client_core::transcript_search::{Filters, PERIODS, RECENT_S, search_filtered};
        let now = client_core::rt::now();
        let mut picked = Filters { since: PERIODS[ts.period.min(PERIODS.len() - 1)].1.map(|reach| now - reach), ..ts.filter.clone() };
        // (a host picked that's gone since (its pill with it): not searched, so the rest aren't left out)
        let connected = self.network.read(|app| client_core::transcript_search::hosts(app));
        picked.hosts.retain(|h| connected.iter().any(|(k, _)| k == h));
        let quick_filters = Filters { since: Some(picked.since.map_or(now - RECENT_S, |s| s.max(now - RECENT_S))), ..picked.clone() };
        let (network, words) = (self.network.clone(), query.clone());
        let quick = self.runtime.spawn(async move { search_filtered(&network, &words, LIMIT, &quick_filters).await });
        let network = self.network.clone();
        let task = self.runtime.spawn(async move { search_filtered(&network, &query, LIMIT, &picked).await });
        cx.notify();
        cx.spawn(async move |weak, cx| {
            let Ok(found) = quick.await else { return };
            let _ = weak.update(cx, |this, cx| {
                let Some(ts) = this.transcript_search.as_mut() else { return };
                // (the whole search in first, or a newer one asked: the quick one let go)
                if ts.asked != n || ts.answered == n || found.is_empty() {
                    return;
                }
                ts.shown = Rc::new(found);
                ts.shown_for = n;
                ts.pick = 0;
                ts.scroll.scroll_to_item(0);
                cx.notify();
            });
        })
        .detach();
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            let Ok(found) = task.await else { return };
            let _ = handle.update(cx, |_, window, cx| {
                let _ = weak.update(cx, |this, cx| {
                    let Some(ts) = this.transcript_search.as_mut() else { return };
                    if ts.asked != n {
                        return;
                    }
                    ts.answered = n;
                    // (the row picked among the quick pass's hits kept picked, if the whole search found it too)
                    // (only this search's own: an older search's row isn't kept)
                    let picked = (ts.shown_for == n).then(|| ts.shown.get(ts.pick).map(|h| (h.chat.clone(), h.offset))).flatten();
                    let kept = picked.and_then(|p| found.iter().position(|h| (h.chat.clone(), h.offset) == p));
                    ts.shown = Rc::new(found);
                    ts.shown_for = n;
                    ts.pick = kept.unwrap_or(0);
                    ts.scroll.scroll_to_item(ts.pick);
                    let first = std::mem::take(&mut ts.pick_first);
                    if first {
                        let at = this.transcript_search.as_ref().map_or(0, |ts| ts.pick);
                        this.ts_choose(at, window, cx);
                    }
                    cx.notify();
                });
            });
        })
        .detach();
    }

    /// Its filter changed (a pill clicked): searched again at once.
    fn ts_filter(&mut self, change: impl FnOnce(&mut TranscriptSearch), cx: &mut Context<Self>) {
        let Some(ts) = self.transcript_search.as_mut() else { return };
        change(ts);
        ts.typed += 1;
        self.ts_run(cx);
    }

    /// Its pills: each connected host (click: only it, again: all; ⌘/Shift-click: added or taken away, as the Git
    /// branch list picks; none picked: every host), the time period, Bots only.
    fn ts_pills(&self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        use client_core::transcript_search::PERIODS;
        let Some(ts) = self.transcript_search.as_ref() else { return div().into_any_element() };
        let theme = cx.theme().clone();
        let pill = move |id: gpui::ElementId, label: String, on: bool| {
            div()
                .id(id)
                .h(px(24.))
                .px(px(10.))
                .flex()
                .items_center()
                .rounded_full()
                .border_1()
                .text_size(px(12.))
                .cursor_pointer()
                .when(on, |p| p.bg(theme.primary).text_color(theme.primary_foreground).border_color(theme.primary))
                .when(!on, |p| p.border_color(theme.border).text_color(look.dim).hover(|s| s.bg(theme.foreground.opacity(0.06))))
                .child(label)
        };
        let mut hosts = self.network.read(|app| client_core::transcript_search::hosts(app));
        hosts.sort_by_key(|(k, n)| (k != "local", n.to_lowercase()));
        let (filter, period) = (ts.filter.clone(), ts.period);
        let mut row = kit::row().gap(px(6.)).flex_wrap();
        // (only with more than one host to pick from)
        if hosts.len() > 1 {
            for (key, name) in hosts {
                let name = if key == "local" { say("senders.local", &[]) } else { name };
                let on = filter.hosts.contains(&key);
                row = row.child(pill(gpui::ElementId::Name(format!("ts-host-{key}").into()), name, on).on_click(cx.listener(
                    move |this, ev: &gpui::ClickEvent, _, cx| {
                        let m = ev.modifiers();
                        let adding = m.shift || m.control || m.platform;
                        this.ts_filter(|ts| pick_host(&mut ts.filter.hosts, &key, adding), cx);
                    },
                )));
            }
            row = row.child(div().w(px(8.)));
        }
        for (i, (key, _)) in PERIODS.iter().enumerate() {
            row = row.child(pill(("ts-period", i).into(), say(key, &[]), period == i).on_click(
                cx.listener(move |this, _, _, cx| this.ts_filter(|ts| ts.period = i, cx)),
            ));
        }
        row = row.child(div().w(px(8.))).child(
            pill("ts-bots".into(), say("transcript_search.bots", &[]), filter.bots)
                .on_click(cx.listener(|this, _, _, cx| this.ts_filter(|ts| ts.filter.bots = !ts.filter.bots, cx))),
        );
        row.into_any_element()
    }

    fn ts_step(&mut self, step: isize, cx: &mut Context<Self>) {
        if let Some(ts) = self.transcript_search.as_mut()
            && !ts.shown.is_empty()
        {
            ts.pick = (ts.pick as isize + step).clamp(0, ts.shown.len() as isize - 1) as usize;
            ts.scroll.scroll_to_item(ts.pick);
            cx.notify();
        }
    }

    /// Enter: the hit picked opened, or (what's typed not searched yet) its first hit once it is.
    fn ts_enter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ts) = self.transcript_search.as_mut() else { return };
        let typed = ts.query.read(cx).value().to_string();
        // (the quick pass's hits shown for what's typed: the one picked among them opened now)
        let quick_shown = ts.asked_for == typed && ts.shown_for == ts.asked && !ts.shown.is_empty();
        if !quick_shown && (ts.answered != ts.asked || ts.asked_for != typed) {
            ts.pick_first = true;
            // (typing hasn't paused yet: searched now, the wait for the pause let go)
            if ts.asked_for != typed {
                ts.typed += 1;
                self.ts_run(cx);
            }
            return;
        }
        let at = ts.pick;
        self.ts_choose(at, window, cx);
    }

    /// Hit at opened: the dialog closed, its chat opened, and its words found in it once it's open and drawn (looked
    /// for a while): its find bar, its matches shaded.
    fn ts_choose(&mut self, at: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(ts) = self.transcript_search.as_ref() else { return };
        let Some(hit) = ts.shown.get(at).cloned() else { return };
        let words = client_core::transcript_search::find_words(&hit, &ts.asked_for);
        if let Some(i) = self.area.overlays.iter().rposition(|o| matches!(o, Overlay::TranscriptSearch)) {
            self.area.overlays.remove(i);
        }
        self.transcript_search = None;
        self.open_chat(hit.chat.clone(), window, cx);
        let handle = self.window;
        cx.spawn(async move |weak, cx| {
            for tries in 1..=60 {
                cx.background_executor().timer(Duration::from_millis(100)).await;
                let done = handle
                    .update(cx, |_, window, cx| {
                        weak.update(cx, |this, cx| {
                            let open = this.view.selected_chat.as_ref() == Some(&hit.chat);
                            if !open {
                                return tries > 5;
                            }
                            if this.shown.is_empty() && tries < 60 {
                                return false;
                            }
                            this.find_words(&words, window, cx);
                            true
                        })
                        .unwrap_or(true)
                    })
                    .unwrap_or(true);
                if done {
                    break;
                }
            }
        })
        .detach();
        cx.notify();
    }

    /// ⌘⇧F's dialog: its search, its hits (each its chat, host, whose and when, and the text around the match shaded),
    /// how many.
    pub(super) fn transcript_search_view(&mut self, look: Look, cx: &mut Context<Self>) -> AnyElement {
        let pills = self.ts_pills(look, cx);
        let Some(ts) = self.transcript_search.as_ref() else { return div().into_any_element() };
        let theme = cx.theme().clone();
        let shade = frontend_gpui::theme::token_or("found.match", gpui::hsla(0.13, 1., 0.5, 0.3), cx);
        let (shown, pick) = (Rc::clone(&ts.shown), ts.pick);
        let typed = ts.query.read(cx).value().to_string();
        let count = if typed.trim().is_empty() {
            String::new()
        } else if ts.answered != ts.asked || ts.asked_for != typed {
            say("transcript_search.searching", &[])
        } else if shown.is_empty() {
            say("meta.nothing_found", &[])
        } else {
            say("meta.found", &[("n", (shown.len() as i64).into())])
        };
        let rows = shown.iter().enumerate().map(|(i, hit)| {
            let when = if hit.at > 0. { client_core::when::time_ago(hit.at) } else { String::new() };
            // (yours marked You; a reply in the chat is the chat's: its name already says whose)
            let who = if hit.user { self.said_by(&hit.chat) } else { String::new() };
            // (its host as the chat's own pill bottom left draws it, before the rest: BaudeInternal#673)
            let host = if hit.chat.host == "local" { say("senders.local", &[]) } else { hit.host.clone() };
            let head = [hit.title.as_str(), who.as_str(), when.as_str()]
                .into_iter()
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>()
                .join(" · ");
            let text = hit.text.replace(['\n', '\r'], " ");
            // (in order and not overlapping, as a styled text's highlights must be: merged where they touch)
            let mut marks: Vec<(usize, usize)> = client_core::transcript_search::byte_marks(&text, &hit.marks)
                .into_iter()
                .filter(|(a, b)| a < b && *b <= text.len() && text.is_char_boundary(*a) && text.is_char_boundary(*b))
                .collect();
            marks.sort_unstable();
            let mut merged: Vec<(usize, usize)> = Vec::with_capacity(marks.len());
            for (a, b) in marks {
                match merged.last_mut() {
                    Some(last) if a <= last.1 => last.1 = last.1.max(b),
                    _ => merged.push((a, b)),
                }
            }
            let highlights: Vec<_> = merged
                .into_iter()
                .map(|(a, b)| (a..b, HighlightStyle { background_color: Some(shade), ..Default::default() }))
                .collect();
            kit::column()
                .id(("ts-row", i))
                .w_full()
                .gap(px(2.))
                .px(px(8.))
                .py(px(6.))
                .rounded(px(6.))
                .cursor_pointer()
                .when(i == pick, |r| r.bg(theme.foreground.opacity(0.1)))
                .hover(|r| r.bg(theme.foreground.opacity(0.06)))
                .child(
                    kit::row()
                        .gap(px(6.))
                        .min_w_0()
                        .text_size(px(12.))
                        .child(super::view::host_chip(host, 0.85 * 12., &theme).flex_shrink_0().max_w(px(200.)).truncate())
                        .child(div().truncate().text_color(look.dim).child(head)),
                )
                .child(div().line_clamp(3).child(StyledText::new(SharedString::from(text)).with_highlights(highlights)))
                .on_click(cx.listener(move |this, _, window, cx| this.ts_choose(i, window, cx)))
        });
        let body = kit::column()
            .size_full()
            .gap(px(4.))
            .px(px(6.))
            .pt(px(8.))
            .pb(px(6.))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                this.ts_step(-1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                this.ts_step(1, cx);
                cx.stop_propagation();
            }))
            .capture_action(cx.listener(|this, _: &Enter, window, cx| {
                this.ts_enter(window, cx);
                cx.stop_propagation();
            }))
            .child(Input::new(&ts.query))
            .child(pills)
            .child(
                kit::column()
                    .id("ts-hits")
                    .flex_1()
                    .min_h_0()
                    .gap(px(2.))
                    .overflow_y_scroll()
                    .track_scroll(&ts.scroll)
                    .children(rows),
            )
            .child(div().w_full().flex().justify_end().text_size(px(12.)).text_color(look.dim).font_weight(FontWeight::NORMAL).child(count));
        // (shaped as ⌘K's: no title over it, the search its top)
        kit::dialog("transcript-search", 820., Some(560.), div(), body.into_any_element(), look).into_any_element()
    }
}

/// A host picked as the Git branch list picks: alone (alone already: none, so every host), or (adding) added to
/// those picked or taken from them.
fn pick_host(hosts: &mut Vec<String>, key: &str, adding: bool) {
    if adding {
        match hosts.iter().position(|h| h == key) {
            Some(at) => {
                hosts.remove(at);
            }
            None => hosts.push(key.to_owned()),
        }
    } else if hosts.len() == 1 && hosts[0] == key {
        hosts.clear();
    } else {
        *hosts = vec![key.to_owned()];
    }
}
