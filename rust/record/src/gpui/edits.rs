//! The notebook host owns pending changes. Only acceptance edits the source.
//! Partial replacements flow beside their passage. Complete lines go beneath it.

use std::time::Duration;

use client_core::{copy::say, markdown_box::with_bullets};
use client_core::{
    host_ask::call,
    record::meta as record_meta,
    wire::types::{Edit, EditReply, EditStatus, Edits, EditsReply},
};
use gpui::{Context, div, prelude::*, px};
use gpui::{Entity, Focusable, Pixels, Window};
use gpui_kit::{ActiveTheme, input::InputState};

#[cfg(feature = "snapshot")]
thread_local! {
    pub(super) static CONTROLS: std::cell::RefCell<std::collections::BTreeMap<String, gpui::Bounds<Pixels>>> = Default::default();
}

#[cfg(feature = "snapshot")]
pub(super) fn measured(el: gpui::Div, key: String) -> gpui::Div {
    el.on_children_prepainted(move |children,_,_| {
        if let Some(bounds) = children.first() {
            CONTROLS.with_borrow_mut(|m| m.insert(key.clone(), *bounds));
        }
    })
}

fn placed(text: &str, edit: &Edit) -> Option<std::ops::Range<usize>> {
    if edit.gone == Some(true) {
        return None;
    }
    record_meta::shown_range(text, &edit.old, record_meta::proposal_offset(edit))
}

use super::{Record, Tab, bots_runtime};

/// How often the open notebook's edits are read again.
const EVERY: Duration = Duration::from_secs(3);

impl Record {
    /// The open notebook's edits read from its host now and every few seconds while the window's open.
    pub(super) fn watch_edits(&mut self, cx: &mut Context<Self>) {
        cx.spawn(async move |weak, cx| {
            loop {
                let asked = weak.update(cx, |this, _| {
                    let id = this.current.clone()?;
                    let client = this.host_link().map(|(c, _)| c)?;
                    Some((id, client, this.store.host.clone(), this.store.edit_moves.get(&this.store.host).cloned()))
                });
                let Ok(asked) = asked else { break };
                if let Some((id, client, host, moves)) = asked {
                    if let Some(moved) = moves {
                        use client_core::wire::types::{Notes, NotesOp, NotesReply};
                        let request = Notes { op: NotesOp::Value, req: None, trace: None,
                            action: Some("write".into()), have: None, changes: Some(vec![]), moved: Some(moved.clone()) };
                        let sender = client.clone();
                        let result = bots_runtime().spawn(async move {
                            call::<_, NotesReply>(Some(sender), &request).await
                        }).await;
                        if matches!(result, Ok(Ok(reply)) if reply.error.is_none()) {
                            let _ = weak.update(cx, |this, _| {
                                this.store.edit_moves_sent(&host, moved);
                                this.save_now();
                            });
                        }
                    }
                    let q = Edits {
                        notebook: Some(id.clone()),
                        ..Default::default()
                    };
                    let got = bots_runtime()
                        .spawn(async move { call::<_, EditsReply>(Some(client), &q).await })
                        .await;
                    if let Ok(Ok(reply)) = got {
                        let _ = weak.update(cx, |this, cx| {
                            // (another notebook opened meanwhile: not its)
                            if this.store.host != host || this.current.as_deref() != Some(id.as_str()) {
                                return;
                            }
                            let waiting: Vec<Edit> = reply
                                .edits
                                .into_iter()
                                .filter(|e| e.status == EditStatus::Pending && e.notebook == id)
                                .collect();
                            // (one decided here that the host still lists: its answer's on its way, not shown again)
                            this.decided.retain(|d| waiting.iter().any(|e| e.id == *d));
                            let mut pending: Vec<Edit> =
                                waiting.into_iter().filter(|e| !this.decided.contains(&e.id)).collect();
                            for edit in &mut pending {
                                if let Some(name) = this.store.edit_moves.get(&host).and_then(|b| b.get(&id)).and_then(|m| m.get(&edit.page)) {
                                    edit.page.clone_from(name);
                                }
                                if let Some(old) = this.edits.iter().find(|old| old.id == edit.id && old.old == edit.old) {
                                    edit.start.clone_from(&old.start);
                                    if old.gone == Some(true) { edit.gone = old.gone; }
                                }
                            }
                            if pending != this.edits {
                                if let Some(Tab::Note(note)) = this.tabs.get(this.selected)
                                    && let Some(edit) = pending.iter().find(|e| e.page == note.page && !this.edits.iter().any(|a| a.id==e.id))
                                    && let Some(at) = placed(&note.text.read(cx).value(),edit)
                                {
                                    note.text.update(cx, |s,c| s.reveal_review(at.end,c));
                                }
                                this.edits = pending;
                                this.mark_edits();
                                cx.notify();
                            }
                        });
                    }
                }
                cx.background_executor().timer(EVERY).await;
            }
        })
        .detach();
    }

    /// Each note open marking what the edits waiting on it would replace.
    pub(super) fn mark_edits(&mut self) {
        let open = self.current.clone();
        for tab in &self.tabs {
            if let Tab::Note(n) = tab {
                *n.marks.borrow_mut() = self
                    .edits
                    .iter()
                    .filter(|e| {
                        Some(&e.notebook) == open.as_ref()
                            && e.page == n.page
                            && !e.old.is_empty()
                            && !record_meta::adds_lines(e)
                            && e.gone != Some(true)
                    })
                    .map(|e| (e.old.clone(), record_meta::proposal_offset(e)))
                    .collect();
            }
        }
    }

    pub(super) fn move_edits(&mut self, moved: &std::collections::BTreeMap<String, String>) {
        if moved.is_empty() {
            return;
        }
        let Some(book) = self.notebook() else { return };
        let id = book.id.clone();
        let names: std::collections::BTreeMap<_, _> = moved
            .iter()
            .filter(|(_, name)| book.pages.contains_key(*name))
            .map(|(old, name)| (old.clone(), name.clone()))
            .collect();
        if names.is_empty() {
            return;
        }
        for edit in &mut self.edits {
            if Some(&edit.notebook) == self.current.as_ref()
                && let Some(name) = names.get(&edit.page)
            {
                edit.page.clone_from(name);
            }
        }
        self.store.queue_edit_moves(id, names);
    }

    pub(super) fn step_edit(&mut self, forward: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(book) = self.notebook() else { return };
        let available: Vec<_> = self
            .edits
            .iter()
            .filter(|e| e.notebook == book.id && book.pages.contains_key(&e.page))
            .collect();
        let count = available.len();
        if count == 0 {
            return;
        }
        let current = available.iter().position(|e| Some(&e.id) == self.review_at.as_ref());
        let index = if forward {
            current.map_or(0, |i| (i + 1) % count)
        } else {
            (current.unwrap_or(0) + count - 1) % count
        };
        let edit = available[index].clone();
        self.visit_edit(&edit, window, cx);
    }

    fn visit_edit(&mut self, edit: &Edit, window: &mut Window, cx: &mut Context<Self>) {
        if !record_meta::current_proposal(self.current.as_deref(), &self.edits, edit)
            || !self.notebook().is_some_and(|n| n.pages.contains_key(&edit.page))
        {
            return;
        }
        self.review_at = Some(edit.id.clone());
        self.open_note(&edit.page, true, window, cx);
        let Some(Tab::Note(note)) = self.tabs.get(self.selected) else {
            return;
        };
        let input = note.text.clone();
        let value = input.read(cx).value();
        let at = placed(&value, edit).map_or(value.len(), |r| r.end);
        input.update(cx, |i, c| {
            i.set_cursor(at, window, c);
            i.focus(window, c);
        });
        // The new tab has no measured rows until its first layout.
        window.on_next_frame(move |w, c| {
            if input.read(c).focus_handle(c).is_focused(w) && input.read(c).cursor() == at {
                input.update(c, |i, c| i.reveal_cursor(c));
            }
        });
    }

    pub(super) fn review_key(&mut self, accept: bool, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.edits.is_empty() || self.at_list.as_ref().is_some_and(|l| !l.shown.is_empty()) {
            return false;
        }
        let Some(Tab::Note(note)) = self.tabs.get(self.selected) else {
            return false;
        };
        let input = note.text.read(cx);
        if !input.focus_handle(cx).is_focused(window) || input.is_composing() {
            return false;
        }
        let value = input.value();
        let Some(edit) = self
            .edits
            .iter()
            .filter(|e| e.page == note.page)
            .filter_map(|e| {
                let r = placed(&value, e)?;
                (r.start..=r.end).contains(&input.cursor()).then_some((r.len(),e))
            })
            .min_by_key(|(len,_)| *len)
            .map(|(_,e)| e)
            .cloned()
        else {
            return false;
        };
        self.decide_edit(&edit, accept, window, cx);
        true
    }

    pub(super) fn decision_buttons(&self, edit: &Edit, site: &str, line: Pixels, cx: &mut Context<Self>) -> gpui::Div {
        let mut pair = div().flex().flex_none().h(line);
        for accept in [true, false] {
            if accept && edit.gone == Some(true) {
                continue;
            }
            let (icon, color, key) = if accept {
                (
                    "adwaita/object-select-symbolic.svg",
                    cx.theme().success,
                    "edit_review.accept_tip",
                )
            } else {
                (
                    "adwaita/window-close-symbolic.svg",
                    cx.theme().danger,
                    "edit_review.reject_tip",
                )
            };
            let tip = match edit.by.as_deref().filter(|by| !by.is_empty() && *by != record_meta::BY) {
                Some(by) => say(&format!("{key}_by"), &[("by", by.into())]),
                None => say(key, &[]),
            };
            let edit = edit.clone();
            let visit = accept && site != "page";
            let button = div();
            #[cfg(feature = "snapshot")]
            let button = measured(button, format!("{}-{}-{accept}",if visit {"card"} else {"page"},edit.id));
            pair = pair.child(
                button
                    .id(gpui::SharedString::from(format!("review-{site}-{}-{accept}", edit.id)))
                    .role(gpui::Role::Button)
                    .aria_label(tip.clone())
                    .size(line)
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(color)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.82))
                    .child(gpui::svg().path(icon).size(line * 0.72).text_color(gpui::white()))
                    .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                    .on_mouse_down(gpui::MouseButton::Left, |_, w, c| {
                        w.prevent_default();
                        c.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, w, c| {
                        if visit {
                            this.visit_edit(&edit, w, c);
                        }
                        this.decide_edit(&edit, accept, w, c);
                    })),
            );
        }
        pair
    }

    pub(super) fn review_rows(
        &self,
        input: &Entity<InputState>,
        page: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        let state = input.read(cx);
        let mut edits = self
            .edits
            .iter()
            .filter(|e| e.page == page && Some(&e.notebook) == self.current.as_ref())
            .peekable();
        if edits.peek().is_none() {
            if state.has_review_space() {
                input.update(cx, |s, c| {
                    s.inline_reviews(&[], &[], px(0.), window, c);
                });
            }
            return vec![];
        }
        let size = px(self.body * self.reading_zoom());
        let Some((width, line)) = state.review_metrics() else {
            return vec![];
        };
        let mut wrapper = cx.text_system().line_wrapper(window.text_style().font(), size);
        let available = (width - line * 2.).max(size);
        let text = state.value();
        let mut inline = vec![];
        let mut below = vec![];
        let mut order: Vec<_> = edits.map(|e| (placed(&text, e), e)).collect();
        order.sort_by_key(|(at, _)| at.as_ref().map_or(text.len(), |r| r.end));
        for (at, edit) in order {
            let end = at.as_ref().map_or(text.len(), |r| r.end);
            let start = at.as_ref().map_or(end, |r| r.start);
            let old = &text[start..end];
            let anchor = start + old.trim_end_matches('\n').len();
            let whole = !old.is_empty() && (old.contains('\n') ||
                (start == 0 || text[..start].ends_with('\n')) &&
                (end == text.len() || text[end..].starts_with('\n')));
            let replacement = if at.is_some() && record_meta::adds_lines(edit) {
                &edit.new[edit.old.len()..]
            } else { &edit.new };
            let replacement = replacement.trim_end_matches('\n');
            let mut shown = edit.clone();
            if at.is_none() { shown.gone = Some(true); }
            let mut pieces = vec![];
            for part in replacement.split('\n') {
                let mut from = 0;
                for stop in wrapper.wrap_line(&[gpui::LineFragment::text(part)], available,
                    gpui::IndentAdjustment::NoIndent) {
                    pieces.push(part[from..stop.ix].to_owned());
                    from = stop.ix;
                }
                pieces.push(part[from..].to_owned());
            }
            if whole || replacement.contains('\n') || at.is_none() {
                use gpui_kit::input::RopeExt as _;
                below.push((state.text().offset_to_point(anchor).row, shown, pieces, anchor));
            } else {
                let last = pieces.len()-1;
                for (i, part) in pieces.into_iter().enumerate() {
                    let width = window.text_system().shape_line(part.clone().into(), size,
                        &[window.text_style().to_run(part.len())], None).width;
                    let controls = (i == last).then(|| shown.clone());
                    let extent = if controls.is_some() { width + line * 2. } else { width };
                    inline.push((end, extent, part, controls));
                }
            }
        }
        let gaps: Vec<_> = inline.iter().map(|(at, width, ..)| (*at,*width)).collect();
        let requests: Vec<_> = below.iter().map(|(row, _, lines, _)| (*row, lines.len())).collect();
        let (points, tops) = input.update(cx, |s,c| s.inline_reviews(&gaps, &requests, line, window, c));
        let bg = cx.theme().background.blend(cx.theme().success.opacity(0.24));
        let mut result = Vec::new();
        let mut piece = |x, y, part: String, edit: Option<&Edit>, at: usize| {
            let target = input.clone();
            let strip = div();
            #[cfg(feature = "snapshot")]
            let strip = if let Some(e) = edit { measured(strip, format!("green-{}", e.id)) } else { strip };
            let strip = strip.absolute().left(x).top(y).flex().h(line).items_center()
                .text_size(size).line_height(line)
                .child(div().bg(bg).h(line).whitespace_nowrap().child(part)
                    .on_mouse_down(gpui::MouseButton::Left, move |_,w,c| {
                        c.stop_propagation();
                        target.update(c, |s,c| {
                            s.set_cursor(at.min(s.text().len()), w, c);
                            s.focus(w,c);
                        });
                    }))
                .children(edit.map(|e| self.decision_buttons(e, "page", line, cx)));
            result.push(strip.into_any_element());
        };
        for ((at, _, part, edit), point) in inline.into_iter().zip(points) {
            piece(point.x, point.y, part, edit.as_ref(), at);
        }
        for ((_, edit, rows, end), top) in below.into_iter().zip(tops) {
            let count = rows.len();
            for (i, row) in rows.into_iter().enumerate() {
                piece(px(0.), top + i * line, row, (i+1 == count).then_some(&edit), end);
            }
        }
        result
    }

    /// An edit accepted (what it puts in made in the page where its passage is now, saved, sent first) or rejected
    /// (the page left as it is); either way it goes from the page and its host is told.
    pub(super) fn decide_edit(&mut self, edit: &Edit, accept: bool, window: &mut gpui::Window, cx: &mut Context<Self>) {
        // An unmatched proposal is displayed with a local gone flag. Reject
        // addresses the id, but Accept must still match the exact revision.
        let current = self.edits.iter().find(|e| e.id == edit.id && e.notebook == edit.notebook);
        if self.current.as_ref() != Some(&edit.notebook) || current.is_none()
            || (accept && !record_meta::current_proposal(self.current.as_deref(), &self.edits, edit))
        {
            return;
        }
        if accept {
            // Never replace a stale focused editor with a different host revision.
            if let Some(Tab::Note(n)) = self
                .tabs
                .iter()
                .find(|t| matches!(t, Tab::Note(n) if n.page == edit.page))
                && self
                    .notebook()
                    .and_then(|b| b.pages.get(&edit.page))
                    .is_none_or(|t| t != &client_core::markdown_box::to_markdown(&n.text.read(cx).value()))
            {
                return self.toast(
                    "What it changes isn't on the page as it was: nothing's changed",
                    window,
                    cx,
                );
            }
            let Some(nb) = self.notebook_mut() else { return };
            let Some(now) = record_meta::accepted_text(nb, edit) else {
                return self.toast(
                    "What it changes isn't on the page as it was: nothing's changed",
                    window,
                    cx,
                );
            };
            let before = nb.pages.insert(edit.page.clone(), now.clone()).unwrap_or_default();
            for other in self.edits.iter_mut().filter(|e| e.page==edit.page && e.id!=edit.id) {
                record_meta::track_edit(other, &before, &now, None);
            }
            for tab in &self.tabs {
                if let Tab::Note(n) = tab
                    && n.page == edit.page
                {
                    let text = n.text.read(cx).value();
                    let next = with_bullets(&now);
                    if let Some(range) = placed(&text, edit) {
                        let head = &text[..range.start];
                        let tail = &text[range.end..];
                        if let Some(insert) = next.strip_prefix(head).and_then(|v| v.strip_suffix(tail)) {
                            n.text
                                .update(cx, |i, c| i.apply_review(range, insert.to_owned(), window, c));
                            continue;
                        }
                    }
                    n.text.update(cx, |i, c| i.apply_review(0..text.len(), next, window, c));
                }
            }
            self.save_now();
        }
        self.edits.retain(|e| e.id != edit.id);
        self.decided.insert(edit.id.clone());
        self.mark_edits();
        cx.notify();
        #[cfg(feature = "snapshot")]
        if std::env::var("RECORD_ACT").as_deref() == Ok("page-decisions") && std::env::var_os("REVIEW_CASE").is_some() {
            return;
        }
        let client = self.host_link().map(|(c, _)| c);
        let q = record_meta::decide(&edit.notebook, &edit.id, accept);
        let task = bots_runtime().spawn(async move { call::<_, EditReply>(client, &q).await });
        let id = edit.id.clone();
        cx.spawn_in(window, async move |weak, cx| {
            if let Ok(Err(why)) = task.await {
                // (not taken: shown again with the next read, to decide again)
                let _ = weak.update_in(cx, |this, window, cx| {
                    this.decided.remove(&id);
                    this.toast(why, window, cx)
                });
            }
        })
        .detach();
        cx.notify();
    }
}
