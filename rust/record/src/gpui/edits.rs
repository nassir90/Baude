//! The edits waiting on a page (a change proposed to its text by Meta, a Bot or an agent: the notebook's host keeps
//! them, its edit ops), shown on it as DiaryEditor's proposals were: what each would replace struck through in red on
//! the page, and a card over its text saying what it'd put there, by whom, with Accept (the change made in the page,
//! where its passage is now) and Reject (the page left as it is). Read again from the host every few seconds.

use std::time::Duration;

use client_core::{
    host_ask::call,
    record::meta as record_meta,
    wire::types::{Edit, EditDecide, EditReply, EditStatus, Edits, EditsReply},
};
use gpui::{Context, div, prelude::*, px};
use gpui_kit::{
    ActiveTheme, Disableable, Sizable,
    button::{Button, ButtonVariants},
};

use super::{Record, Tab, bots_runtime, page_editor};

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
                    Some((id, client))
                });
                let Ok(asked) = asked else { break };
                if let Some((id, client)) = asked {
                    let q = Edits { notebook: Some(id.clone()), ..Default::default() };
                    let got = bots_runtime().spawn(async move { call::<_, EditsReply>(Some(client), &q).await }).await;
                    if let Ok(Ok(reply)) = got {
                        let _ = weak.update(cx, |this, cx| {
                            // (another notebook opened meanwhile: not its)
                            if this.current.as_deref() != Some(id.as_str()) {
                                return;
                            }
                            let waiting: Vec<Edit> =
                                reply.edits.into_iter().filter(|e| e.status == EditStatus::Pending && e.notebook == id).collect();
                            // (one decided here that the host still lists: its answer's on its way, not shown again)
                            this.decided.retain(|d| waiting.iter().any(|e| e.id == *d));
                            let pending: Vec<Edit> = waiting.into_iter().filter(|e| !this.decided.contains(&e.id)).collect();
                            if pending != this.edits {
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
                    .filter(|e| Some(&e.notebook) == open.as_ref() && e.page == n.page && !e.old.is_empty() && e.gone != Some(true))
                    .map(|e| e.old.trim().to_owned())
                    .collect();
            }
        }
    }

    /// The cards of the edits waiting on page: by whom, what it'd put in, Accept and Reject.
    pub(super) fn edit_cards(&self, page: &str, cx: &mut Context<Self>) -> Vec<gpui::AnyElement> {
        let theme = cx.theme().clone();
        let open = self.current.clone();
        self.edits
            .iter()
            .filter(|e| e.page == page && Some(&e.notebook) == open.as_ref())
            .map(|e| {
                let by = e.by.clone().unwrap_or_else(|| record_meta::BY.to_owned());
                let what = if e.old.is_empty() { format!("{by} would add at the end:") } else { format!("{by} would change:") };
                let (accept, reject) = (e.clone(), e.clone());
                div()
                    .id(gpui::ElementId::Name(format!("edit-{}", e.id).into()))
                    .px(px(12.))
                    .py(px(8.))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(theme.border)
                    .bg(theme.foreground.opacity(0.03))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(div().text_sm().text_color(theme.muted_foreground).child(what))
                    .when(!e.old.is_empty(), |el| {
                        el.child(div().text_color(theme.danger).line_through().child(e.old.clone()))
                    })
                    .child(div().text_color(theme.success).child(e.new.clone()))
                    .when(e.gone == Some(true), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(theme.muted_foreground)
                                .child("What it replaces isn't on the page as it was any more."),
                        )
                    })
                    .child(
                        div()
                            .flex()
                            .gap(px(6.))
                            .child(
                                Button::new(gpui::ElementId::Name(format!("accept-{}", e.id).into()))
                                    .primary()
                                    .small()
                                    .label("Accept")
                                    .disabled(e.gone == Some(true))
                                    .on_click(cx.listener(move |this, _, window, cx| this.decide_edit(&accept, true, window, cx))),
                            )
                            .child(
                                Button::new(gpui::ElementId::Name(format!("reject-{}", e.id).into()))
                                    .ghost()
                                    .small()
                                    .label("Reject")
                                    .on_click(cx.listener(move |this, _, window, cx| this.decide_edit(&reject, false, window, cx))),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    }

    /// An edit accepted (what it puts in made in the page where its passage is now, saved, sent first) or rejected
    /// (the page left as it is); either way it goes from the page and its host is told.
    pub(super) fn decide_edit(&mut self, edit: &Edit, accept: bool, window: &mut gpui::Window, cx: &mut Context<Self>) {
        if self.current.as_deref() != Some(edit.notebook.as_str()) {
            return;
        }
        if accept {
            let Some(nb) = self.notebook_mut() else { return };
            let text = nb.pages.get(&edit.page).cloned().unwrap_or_default();
            let (at, found) = match record_meta::place(&text, &edit.old) {
                Ok(placed) => placed,
                Err(_) => return self.toast("What it changes isn't on the page as it was: nothing's changed", window, cx),
            };
            let now = format!("{}{}{}", &text[..at], edit.new, &text[at + found.len()..]);
            nb.pages.insert(edit.page.clone(), now.clone());
            for tab in &self.tabs {
                if let Tab::Note(n) = tab
                    && n.page == edit.page
                {
                    page_editor::set_text(&n.text, &now, window, cx);
                }
            }
            self.save_now();
        }
        self.edits.retain(|e| e.id != edit.id);
        self.decided.insert(edit.id.clone());
        self.mark_edits();
        let client = self.host_link().map(|(c, _)| c);
        let q = EditDecide { notebook: edit.notebook.clone(), id: edit.id.clone(), accept, ..Default::default() };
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
