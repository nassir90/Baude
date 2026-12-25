//! The notebook host owns pending changes. Only acceptance edits the source.
//! Partial replacements flow beside their passage. Complete lines go beneath it.

use std::time::Duration;

use client_core::{copy::say, markdown_box::with_bullets};
use client_core::{
    host_ask::call,
    record::meta as record_meta,
    wire::types::{Edit, EditReply, EditStatus, Edits, EditsReply},
};
use gpui::{Context, div, prelude::*};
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

/// What the id of an edit of conflict_edits starts with: no host has it.
const CONFLICT: &str = "conflict:";

fn is_conflict(edit: &Edit) -> bool {
    edit.id.starts_with(CONFLICT)
}

fn placed(text: &str, edit: &Edit) -> Option<std::ops::Range<usize>> {
    if edit.gone == Some(true) {
        return None;
    }
    record_meta::shown_range(text, &boxed(&edit.old), record_meta::proposal_offset(edit))
}

/// A page's text with its lines' ends as its box has them.
fn boxed(text: &str) -> String {
    text.replace("\r\n", "\n")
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
                            pending.extend(this.conflict_edits());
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
                    .map(|e| (boxed(&e.old), record_meta::proposal_offset(e)))
                    .collect();
            }
        }
    }

    /// The host's changes to pages of the open notebook changed here too, on the same lines (hosted.conflict), shown and
    /// decided as edits proposed to the page are.
    pub(super) fn show_conflicts(&mut self) {
        self.edits.retain(|e| !is_conflict(e));
        self.edits.extend(self.conflict_edits());
        self.mark_edits();
    }

    fn conflict_edits(&self) -> Vec<Edit> {
        let Some(book) = self.current.as_ref().and_then(|id| self.hosted.find(id)) else { return vec![] };
        let of = |page: String| {
            let text = &book.pages[&page];
            let edits = self.hosted.conflict(&book.id, &page).into_iter().enumerate().map(|(n, change)| Edit {
                id: format!("{CONFLICT}{page}:{n}"),
                notebook: book.id.clone(),
                page: page.clone(),
                start: Some((text[..change.start].chars().count() as i64).into()),
                old: change.old,
                new: change.new,
                status: EditStatus::Pending,
                ..Default::default()
            });
            edits.collect::<Vec<_>>()
        };
        self.hosted.conflicts(&book.id).into_iter().flat_map(of).collect()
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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<gpui::AnyElement> {
        use gpui_kit::input::{Insert, RopeExt as _};
        let state = input.read(cx);
        let edits = self.edits.iter().filter(|e| e.page == page && Some(&e.notebook) == self.current.as_ref());
        if self.edits.is_empty() && !state.has_review_space() { return vec![]; }
        let text = state.value();
        let mut spans = Vec::new();
        let mut controls = Vec::new();
        let added = frontend_gpui::page_editor::added(cx);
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
            let replacement = boxed(replacement);
            let replacement = replacement.trim_end_matches('\n');
            let mut shown = edit.clone();
            if at.is_none() { shown.gone = Some(true); }
            let pos = state.text().offset_to_point(anchor);
            let below = whole || replacement.contains('\n') || at.is_none();
            // The break belongs to the preceding row. Keep its trailing space clear.
            if below {
                spans.push((pos.row, Insert { at: pos.column, text: "\n".into(), style: Default::default() }));
            }
            let first = spans.len();
            if !replacement.is_empty() {
                spans.push((pos.row, Insert { at: pos.column, text: replacement.to_owned().into(),
                    style: added }));
            }
            // Non-breaking spaces reserve room for the controls in the same shaped line.
            let slot = spans.len();
            let count = if shown.gone == Some(true) { 1 } else { 2 };
            spans.push((pos.row, Insert { at: pos.column, text: "\u{2007}".repeat(count*3).into(), style: Default::default() }));
            controls.push((first, slot, shown));
        }
        if spans.is_empty() && !state.has_review_space() { return vec![]; }
        input.update(cx, |s,c| s.set_page_inserts(spans, c));
        let mut result = Vec::new();
        for (_first, slot, edit) in controls {
            let Some(rect) = input.read(cx).insert_bounds(slot).last().copied() else { continue };
            #[cfg(feature = "snapshot")]
            if let Some(first) = input.read(cx).insert_bounds(_first).first() {
                let bounds = *first;
                let key = format!("green-{}", edit.id);
                result.push(div().absolute().left(bounds.left()).top(bounds.top()).w(bounds.size.width).h(bounds.size.height)
                    .on_children_prepainted(move |items,_,_| {
                        if let Some(b) = items.first() { CONTROLS.with_borrow_mut(|m| m.insert(key.clone(),*b)); }
                    }).child(div().size_full()).into_any_element());
            }
            let count = if edit.gone == Some(true) { 1. } else { 2. };
            let line = rect.size.height.min(rect.size.width / count);
            result.push(self.decision_buttons(&edit, "page", line, cx)
                .absolute().left(rect.left()).top(rect.top()).into_any_element());
        }
        result
    }

    /// The edits with these ids, still waiting, rejected: the message they were proposed after was taken back. One in a
    /// notebook that isn't open too, on whichever host has it.
    pub(super) fn take_back_edits(&mut self, ids: std::collections::BTreeSet<String>, window: &mut Window, cx: &mut Context<Self>) {
        let (open, elsewhere): (Vec<_>, Vec<_>) = ids.into_iter().partition(|id| self.edits.iter().any(|e| e.id == *id));
        for edit in self.edits.iter().filter(|e| open.contains(&e.id)).cloned().collect::<Vec<_>>() {
            self.decide_edit(&edit, false, window, cx);
        }
        if elsewhere.is_empty() {
            return;
        }
        let clients: Vec<_> = self.network.read(|app| app.hosts.remotes.values().filter_map(|r| r.client.clone()).collect());
        for client in clients {
            let ids = elsewhere.clone();
            bots_runtime().spawn(async move {
                let Ok(all) = call::<_, EditsReply>(Some(client.clone()), &Edits::default()).await else { return };
                for edit in all.edits.iter().filter(|e| e.status == EditStatus::Pending && ids.contains(&e.id)) {
                    let _ = call::<_, EditReply>(Some(client.clone()), &record_meta::decide(&edit.notebook, &edit.id, false)).await;
                }
            });
        }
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
                    .is_none_or(|t| *t != n.given)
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
            for tab in &mut self.tabs {
                if let Tab::Note(n) = tab
                    && n.page == edit.page
                {
                    n.given.clone_from(&now);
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
        if is_conflict(edit) {
            let shown = self.conflict_edits().into_iter().filter(|e| e.page == edit.page);
            if !accept && let Some((change, _)) =
                self.hosted.conflict(&edit.notebook, &edit.page).into_iter().zip(shown).find(|(_, shown)| (&shown.old, &shown.new, &shown.start) == (&edit.old, &edit.new, &edit.start))
            {
                self.hosted.keep_ours(&edit.notebook, &edit.page, &change);
                self.save_now();
            }
            self.show_conflicts();
            return cx.notify();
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The box's lines end with a line feed alone, whatever the page's do.
    #[test]
    fn a_change_over_lines_ended_as_windows_does_is_found_in_the_box() {
        let edit = |old: &str| Edit { old: old.into(), ..Default::default() };
        let text = "one\nThurs\nday\nlast";
        assert_eq!(placed(text, &edit("Thurs\r\nday\r\n")), Some(4..14));
        assert_eq!(placed(text, &edit("Thurs\nday\n")), Some(4..14));
        assert_eq!(placed(text, &edit("Friday\r\n")), None);
    }
}
