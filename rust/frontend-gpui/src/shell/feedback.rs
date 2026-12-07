//! Ongoing Feedback's page (fixview.FixesPage): schema/ui OngoingFeedback.page. On the left all the feedback (the issues
//! the host's gh reads, and the notes saved here, followed on disk while it's shown); on the right the one selected,
//! what's been said on it and each round of its fix with its images before and after, and a bar for what can be done.
//! What's listed, selected and offered is client_core::feedback's FeedbackPage, as the gtk-rs page has it.

use std::{collections::HashMap, rc::Rc, sync::Arc, time::Duration};

use client_core::{
    copy::say,
    feedback::{self, Entry, Foot, Item, Note, Shot, Status},
    state::MainPage,
    when,
};
use gpui::{
    AnyElement, AppContext, Context, Entity, FontWeight, InteractiveElement, IntoElement, ObjectFit, ParentElement,
    RenderImage, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    prelude::FluentBuilder, px,
};
use gpui_component::{
    ActiveTheme, Disableable, Selectable, Sizable, WindowExt,
    button::{Button, ButtonVariants},
    input::{Input, InputEvent, InputState},
};

use super::{
    Shell,
    skin::Skin,
    view::{Metrics, column, flat as flat_button, markdown_view, row, tinted},
};

/// An image of the page: read, being read, or not to be read.
enum Slot {
    Reading,
    Got(Arc<RenderImage>),
    Unreadable,
}

pub(super) struct FeedbackState {
    page: feedback::FeedbackPage,
    reply: Entity<InputState>,
    shown: bool,
    ticks: u64,
    watch: Option<feedback::NotesWatch>,
    images: HashMap<String, Slot>,
    again: bool,
}

impl FeedbackState {
    pub(super) fn new(window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let page = feedback::FeedbackPage::new();
        let typed = page.reply.clone();
        let reply = cx.new(|cx| {
            let mut s = InputState::new(window, cx).placeholder(say("fixes.ask_for_changes", &[]));
            s.set_value(typed, window, cx);
            s
        });
        cx.subscribe_in(&reply, window, |this, input, event, _, cx| match event {
            InputEvent::Change => {
                let text = input.read(cx).value().to_string();
                if this.feedback.page.reply != text {
                    this.feedback.page.reply = text;
                    this.feedback.page.kept().save();
                }
                cx.notify();
            }
            InputEvent::PressEnter { .. } => this.feedback_send_reply(cx),
            _ => {}
        })
        .detach();
        Self {
            page,
            reply,
            shown: false,
            ticks: 0,
            watch: None,
            images: HashMap::new(),
            again: false,
        }
    }
}

fn status_colours(status: Status, theme: &gpui_component::Theme) -> (gpui::Hsla, gpui::Hsla) {
    let ready = gpui::rgb(0xc88800).into();
    match status {
        Status::Working => (theme.primary.opacity(0.14), theme.primary),
        Status::Ready => (gpui::Hsla::from(gpui::rgb(0xc88800)).opacity(0.16), ready),
        Status::Merged | Status::Resolved => (theme.success.opacity(0.14), theme.success),
        Status::Rejected => (theme.danger.opacity(0.14), theme.danger),
        _ => (theme.foreground.opacity(0.08), theme.foreground.opacity(0.7)),
    }
}

fn pill(status: Status, metrics: Metrics, theme: &gpui_component::Theme) -> impl IntoElement {
    let (bg, fg) = status_colours(status, theme);
    div()
        .flex_shrink_0()
        .px(px(5.))
        .rounded(px(4.))
        .bg(bg)
        .text_color(fg)
        .text_size(px(metrics.body * 0.78))
        .child(status.label())
}

impl Shell {
    /// The page's title in the header: "Feedback", or with how many fixes wait for review.
    pub(super) fn feedback_title(&self) -> String {
        self.feedback.page.title()
    }


    /// Shown: what was read last time at once, the notes followed on disk, read again; every minute (15 s while a
    /// round's running) while it stays shown. Hidden: the notes let go of.
    fn feedback_shown(&mut self, cx: &mut Context<Self>) {
        let shown = self.view.main == MainPage::Feedback;
        if shown == self.feedback.shown {
            return;
        }
        self.feedback.shown = shown;
        if !shown {
            self.feedback.watch = None;
            return;
        }
        self.feedback.page.show_last_read();
        if let Ok((watch, mut changes)) = feedback::NotesWatch::start_counting() {
            self.feedback.watch = Some(watch);
            cx.spawn(async move |weak, cx| {
                while changes.changed().await.is_ok() {
                    let notes = cx.background_executor().spawn(async { feedback::notes() }).await;
                    let gone = weak
                        .update(cx, |this, cx| {
                            this.feedback.page.notes_changed(notes);
                            cx.notify();
                        })
                        .is_err();
                    if gone {
                        break;
                    }
                }
            })
            .detach();
        }
        self.feedback_read(cx);
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(feedback::POLL_WORKING).await;
                let go_on = weak
                    .update(cx, |this, cx| {
                        if !this.feedback.shown {
                            return false;
                        }
                        this.feedback.ticks += 1;
                        let every = feedback::POLL.as_secs() / feedback::POLL_WORKING.as_secs();
                        if this.feedback.page.any_working() || this.feedback.ticks % every == 0 {
                            this.feedback_read(cx);
                        }
                        cx.notify();
                        true
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    /// Read through this machine's host (its gh), off the window's thread.
    fn feedback_read(&mut self, cx: &mut Context<Self>) {
        let Some(client) = feedback::here(&self.network) else { return };
        if self.feedback.page.loading {
            return;
        }
        self.feedback.page.loading = true;
        let task = self.runtime.spawn(async move {
            let read = feedback::list(&client).await;
            let notes = tokio::task::spawn_blocking(feedback::notes).await.unwrap_or_default();
            (read, notes)
        });
        cx.spawn(async move |weak, cx| {
            let got = task.await;
            let _ = weak.update(cx, |this, cx| {
                match got {
                    Ok((read, notes)) => {
                        if let Some(url) = this.feedback.page.was_read(read, notes) {
                            cx.open_url(&url);
                        }
                        this.feedback.page.kept().save();
                    }
                    Err(_) => this.feedback.page.loading = false,
                }
                cx.notify();
            });
        })
        .detach();
    }

    /// Something done on the host (merge, discard, reopen, reply, fix, stop); then read again, and a moment later.
    fn feedback_run(&mut self, what: &'static str, text: Option<String>, cx: &mut Context<Self>) {
        let Some(item) = self.feedback.page.current().cloned() else { return };
        let Some(client) = feedback::here(&self.network) else {
            self.toast(&say("sidebar.no_connection", &[]), cx);
            return;
        };
        self.feedback.page.busy = true;
        let task = self
            .runtime
            .spawn(async move { feedback::act(&client, what, &item, text.as_deref()).await });
        cx.spawn(async move |weak, cx| {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let _ = weak.update(cx, |this, cx| {
                this.feedback.page.busy = false;
                match done {
                    Err(error) => this.toast(&feedback::toast_text(&error), cx),
                    Ok(()) if what == "reply" => this.feedback.page.reply.clear(),
                    Ok(()) => {}
                }
                this.feedback_read(cx);
                if !this.feedback.again {
                    this.feedback.again = true;
                    cx.spawn(async move |weak, cx| {
                        cx.background_executor().timer(feedback::READ_AGAIN).await;
                        let _ = weak.update(cx, |this, cx| {
                            this.feedback.again = false;
                            this.feedback_read(cx);
                        });
                    })
                    .detach();
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn feedback_send_reply(&mut self, cx: &mut Context<Self>) {
        if self.feedback.page.can_reply() {
            let text = self.feedback.page.reply.trim().to_owned();
            self.feedback_run("reply", Some(text), cx);
        }
    }

    fn feedback_confirm(&mut self, merge: bool, window: &mut Window, cx: &mut Context<Self>) {
        let asked = if merge {
            self.feedback.page.merge_question()
        } else {
            self.feedback.page.discard_question()
        };
        let Some((heading, body)) = asked else { return };
        let verb = say(if merge { "fixes.merge" } else { "common.discard" }, &[]);
        let shell = cx.entity().downgrade();
        window.open_dialog(cx, move |dialog, _, _| {
            let shell = shell.clone();
            dialog
                .title(heading.clone())
                .child(body.clone())
                .confirm()
                .button_props(
                    gpui_component::dialog::DialogButtonProps::default()
                        .ok_text(verb.clone())
                        .cancel_text(say("common.cancel", &[]))
                        .ok_variant(if merge {
                            gpui_component::button::ButtonVariant::Primary
                        } else {
                            gpui_component::button::ButtonVariant::Danger
                        }),
                )
                .on_ok(move |_, _, cx| {
                    let _ = shell.update(cx, |this, cx| {
                        this.feedback_run(if merge { "merge" } else { "discard" }, None, cx)
                    });
                    true
                })
        });
    }

    /// An image of the page, read once (a fix's shot through the host; a note's capture from disk).
    fn feedback_image(&mut self, path: &str, here: bool, cx: &mut Context<Self>) -> Option<Option<Arc<RenderImage>>> {
        match self.feedback.images.get(path) {
            Some(Slot::Got(i)) => return Some(Some(i.clone())),
            Some(Slot::Unreadable) => return Some(None),
            Some(Slot::Reading) => return None,
            None => {}
        }
        self.feedback.images.insert(path.to_owned(), Slot::Reading);
        let owned = path.to_owned();
        let client = feedback::here(&self.network);
        let task = self.runtime.spawn(async move {
            if here {
                tokio::task::spawn_blocking(move || feedback::read_file(std::path::Path::new(&owned)))
                    .await
                    .ok()
                    .flatten()
            } else {
                match client {
                    Some(c) => feedback::shot(&c, &owned).await,
                    None => None,
                }
            }
        });
        let key = path.to_owned();
        cx.spawn(async move |weak, cx| {
            let bytes = task.await.ok().flatten();
            let _ = weak.update(cx, |this, cx| {
                let slot = bytes
                    .and_then(|b| super::skin::decode(&b))
                    .map_or(Slot::Unreadable, Slot::Got);
                this.feedback.images.insert(key, slot);
                cx.notify();
            });
        })
        .detach();
        None
    }

    /// Drawn in the main area while it's shown.
    pub(super) fn feedback_view(
        &mut self,
        _skin: &Rc<Skin>,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.feedback_shown(cx);
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        if self.feedback.page.reply.is_empty() && !self.feedback.reply.read(cx).value().is_empty() {
            self.feedback.reply.update(cx, |s, cx| s.set_value("", window, cx));
        }
        let page = &self.feedback.page;
        let show_all = page.show_all;
        let list_w = theme_px("fixes.list-width", 300.);

        // the list
        let head = row()
            .gap(px(6.))
            .px(px(10.))
            .py(px(8.))
            .child(
                row()
                    .flex_1()
                    .child(
                        Button::new("fixes-ongoing")
                            .small()
                            .label(say("fixes.ongoing", &[]))
                            .selected(!show_all)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.feedback.page.set_show_all(false);
                                this.feedback.page.kept().save();
                                cx.notify();
                            })),
                    )
                    .child(
                        Button::new("fixes-all")
                            .small()
                            .label(say("fixes.all", &[]))
                            .selected(show_all)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.feedback.page.set_show_all(true);
                                this.feedback.page.kept().save();
                                cx.notify();
                            })),
                    ),
            )
            .child(
                flat_button("fixes-send")
                    .tooltip(say("fixes.send_feedback", &[]))
                    .child(tinted("adwaita/list-add-symbolic.svg", theme.foreground)),
            )
            .child(
                flat_button("fixes-refresh")
                    .tooltip(say("common.read_again", &[]))
                    .map(|b| {
                        if page.loading {
                            b.child(gpui_component::spinner::Spinner::new().small())
                        } else {
                            b.child(tinted("adwaita/view-refresh-symbolic.svg", theme.foreground))
                        }
                    })
                    .on_click(cx.listener(|this, _, _, cx| this.feedback_read(cx))),
            );
        let listed: Vec<Item> = page.listed().into_iter().cloned().collect();
        let selected = page.selected.clone();
        let mut rows = column().id("fixes-rows").flex_1().min_h_0().overflow_y_scroll().px(px(6.));
        if listed.is_empty() {
            rows = rows.child(div().mt(px(24.)).w_full().text_center().text_color(dim).child(page.placeholder()));
        }
        for item in &listed {
            let key = item.key();
            let lit = selected.as_deref() == Some(key.as_str());
            let (before, after) = item.row_line();
            let after = if after.is_empty() { after } else { format!(" · {after}") };
            let age = format!("{before}{}{after}", when::ago(item.updated()));
            let pick = key.clone();
            rows = rows.child(
                column()
                    .id(SharedString::from(format!("fix-{key}")))
                    .gap(px(4.))
                    .px(px(8.))
                    .py(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(lit, |el| el.bg(theme.foreground.opacity(0.1)))
                    .hover(|s| s.bg(theme.foreground.opacity(0.05)))
                    .child(div().line_clamp(2).whitespace_normal().child(item.title().to_owned()))
                    .child(
                        row()
                            .gap(px(8.))
                            .child(pill(item.status, metrics, &theme))
                            .child(div().flex_1().min_w_0().truncate().text_size(px(metrics.caption)).text_color(dim).child(age)),
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.feedback.page.select(Some(pick.clone()));
                        this.feedback.page.kept().save();
                        cx.notify();
                    })),
            );
        }
        let (foot, foot_tip) = match &page.foot {
            Foot::Nothing => (String::new(), None),
            Foot::ReadAgo { prefix, at } => (format!("{prefix}{}", when::ago(*at)), Some(when::full(*at))),
            Foot::Read(text) => (text.clone(), None),
            Foot::OnlySavedHere => (say("fixes.only_saved_here", &[]), None),
            Foot::Failed { text, tip } => (text.clone(), Some(tip.clone())),
        };
        let list = column()
            .w(px(list_w))
            .flex_shrink_0()
            .border_r_1()
            .border_color(theme.border)
            .child(head)
            .child(rows)
            .when(!foot.is_empty(), |el| {
                el.child(
                    div()
                        .id("fixes-foot")
                        .px(px(12.))
                        .pt(px(6.))
                        .pb(px(8.))
                        .truncate()
                        .text_size(px(metrics.caption))
                        .text_color(dim)
                        .child(foot)
                        .when_some(foot_tip, |el, tip| {
                            el.tooltip(move |window, cx| gpui_component::tooltip::Tooltip::new(tip.clone()).build(window, cx))
                        }),
                )
            });

        // the one selected, or why there's nothing
        let right = match self.feedback.page.status.clone() {
            Some(status) => column()
                .flex_1()
                .items_center()
                .justify_center()
                .gap(px(10.))
                .child(gpui::svg().path("adwaita/mail-send-symbolic.svg").size(px(96.)).text_color(dim))
                .child(div().text_size(px(26.)).font_weight(FontWeight::BOLD).child(status.title))
                .child(div().max_w(px(480.)).text_center().whitespace_normal().child(status.text))
                .into_any_element(),
            None => self.feedback_detail(metrics, window, cx),
        };
        div()
            .flex()
            .flex_row()
            .size_full()
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border)
            .bg(theme.background)
            .overflow_hidden()
            .child(list)
            .child(right)
            .into_any_element()
    }

    fn feedback_detail(&mut self, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        let dark = theme.mode.is_dark();
        let item = self.feedback.page.current().cloned();
        let mut col = column().gap(px(14.)).px(px(18.)).pt(px(14.)).pb(px(18.)).max_w(px(theme_px("fixes.detail-max", 980.)));
        if let Some(item) = &item {
            let key = item.key();
            let line = format!("{}{}", item.detail_line(), when::ago(item.created()));
            let mut meta = row()
                .gap(px(10.))
                .child(pill(item.status, metrics, &theme))
                .child(div().flex_1().min_w_0().truncate().text_size(px(metrics.caption)).text_color(dim).child(line));
            if !item.url().is_empty() {
                let url = item.url().to_owned();
                meta = meta.child(
                    flat_button("fix-issue")
                        .label(say("lookup.issue", &[]))
                        .tooltip(url.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            if let Some(n) = item.pr_number() {
                let url = item.pr_url().to_owned();
                meta = meta.child(
                    flat_button("fix-pr")
                        .label(say("fixes.pr", &[("number", n.into())]))
                        .tooltip(url.clone())
                        .on_click(move |_, _, cx| cx.open_url(&url)),
                );
            }
            col = col
                .child(div().text_size(px(22.)).font_weight(FontWeight::BOLD).whitespace_normal().child(item.title().to_owned()))
                .child(meta);
            if !item.body().is_empty() {
                col = col.child(markdown_view(
                    SharedString::from(format!("fix-body-{key}")),
                    &feedback::said(item.body()),
                    dark,
                    window,
                    cx,
                ));
            }
            for (i, entry) in item.thread.iter().filter(|e| e.drawn()).enumerate() {
                col = col.child(self.feedback_entry(&key, i, entry, metrics, window, cx));
            }
            for (i, note) in item.notes.iter().filter(|n| feedback::note_has_card(n)).enumerate() {
                col = col.child(self.feedback_note(&key, i, note, metrics, window, cx));
            }
        }
        let bar = self.feedback.page.bar();
        let writes = !bar.busy;
        let bar_view = bar.shown.then(|| {
            let reply_on = bar.replies;
            column()
                .gap(px(8.))
                .px(px(14.))
                .pt(px(8.))
                .pb(px(10.))
                .border_t_1()
                .border_color(theme.border)
                .when(!bar.hint.is_empty(), |el| {
                    el.child(div().whitespace_normal().text_size(px(metrics.caption)).text_color(dim).child(bar.hint.clone()))
                })
                .child(
                    row()
                        .gap(px(8.))
                        .when(reply_on, |el| {
                            el.child(div().flex_1().child(Input::new(&self.feedback.reply).disabled(bar.busy))).child(
                                Button::new("fix-send")
                                    .small()
                                    .label(say("common.send", &[]))
                                    .tooltip(say("fixes.send_tip", &[]))
                                    .disabled(!bar.send_enabled)
                                    .on_click(cx.listener(|this, _, _, cx| this.feedback_send_reply(cx))),
                            )
                        })
                        .when(!reply_on, |el| el.child(div().flex_1()))
                        .when(bar.busy, |el| el.child(gpui_component::spinner::Spinner::new().small()))
                        .when(bar.stop, |el| {
                            el.child(
                                Button::new("fix-stop")
                                    .small()
                                    .label(say("common.stop", &[]))
                                    .tooltip(say("fixes.stop_tip", &[]))
                                    .disabled(!writes)
                                    .on_click(cx.listener(|this, _, _, cx| this.feedback_run("stop", None, cx))),
                            )
                        })
                        .when(bar.reopen, |el| {
                            el.child(
                                Button::new("fix-reopen")
                                    .small()
                                    .label(say("fixes.reopen", &[]))
                                    .tooltip(say("fixes.reopen_tip", &[]))
                                    .disabled(!writes)
                                    .on_click(cx.listener(|this, _, _, cx| this.feedback_run("reopen", None, cx))),
                            )
                        })
                        .when(bar.discard, |el| {
                            el.child(
                                Button::new("fix-discard")
                                    .small()
                                    .danger()
                                    .label(say("common.discard", &[]))
                                    .tooltip(say("fixes.discard_tip", &[]))
                                    .disabled(!writes)
                                    .on_click(cx.listener(|this, _, window, cx| this.feedback_confirm(false, window, cx))),
                            )
                        })
                        .when(bar.merge, |el| {
                            el.child(
                                Button::new("fix-merge")
                                    .small()
                                    .primary()
                                    .label(say("fixes.merge", &[]))
                                    .tooltip(bar.merge_tip.clone())
                                    .disabled(!writes)
                                    .on_click(cx.listener(|this, _, window, cx| this.feedback_confirm(true, window, cx))),
                            )
                        })
                        .when(bar.fix, |el| {
                            el.child(
                                Button::new("fix-here")
                                    .small()
                                    .primary()
                                    .label(say("fixes.fix_here", &[]))
                                    .tooltip(bar.fix_tip.clone())
                                    .disabled(!writes)
                                    .on_click(cx.listener(|this, _, _, cx| this.feedback_run("fix", None, cx))),
                            )
                        }),
                )
        });
        column()
            .flex_1()
            .min_w(px(420.))
            .child(
                div()
                    .id("fix-detail")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(row().justify_center().child(col.w_full())),
            )
            .children(bar_view)
            .into_any_element()
    }

    fn feedback_entry(
        &mut self,
        key: &str,
        i: usize,
        entry: &Entry,
        metrics: Metrics,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let round = entry.state.is_some();
        let failed = entry.state.as_deref() == Some("failed");
        let mut col = column()
            .gap(px(8.))
            .when(round, |el| {
                el.px(px(theme_px("fixes.round-pad-h", 14.)))
                    .py(px(theme_px("fixes.round-pad-v", 10.)))
                    .rounded(px(8.))
                    .border_1()
                    .border_color(if failed { theme.danger } else { theme.border })
            })
            .child(
                row()
                    .gap(px(8.))
                    .child(div().truncate().font_weight(FontWeight::BOLD).child(entry.heading()))
                    .child(
                        div()
                            .text_size(px(metrics.caption))
                            .text_color(theme.muted_foreground)
                            .child(format!("{}{}", when::ago(entry.at), entry.place())),
                    ),
            );
        if !entry.text.is_empty() {
            col = col.child(markdown_view(
                SharedString::from(format!("fix-{key}-e{i}")),
                &feedback::said(&entry.text),
                dark,
                window,
                cx,
            ));
        }
        for (j, shot) in entry.shots.iter().enumerate() {
            col = col.child(self.feedback_shot(&format!("{key}-{i}-{j}"), shot, metrics, cx));
        }
        col.into_any_element()
    }

    /// One thing a fix shows, before and after side by side.
    fn feedback_shot(&mut self, id: &str, shot: &Shot, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dim = theme.muted_foreground;
        let mut sides = row().items_start().gap(px(12.));
        for (side, path, missing) in [
            (say("fixes.before", &[]), &shot.before, say("fixes.not_there_before", &[])),
            (say("fixes.after", &[]), &shot.after, say("fixes.none", &[])),
        ] {
            let inside = match path {
                None => div().whitespace_normal().text_size(px(metrics.caption)).text_color(dim).child(missing).into_any_element(),
                Some(path) => self.feedback_slot(path, false, metrics, cx),
            };
            sides = sides.child(
                column()
                    .flex_1()
                    .min_w_0()
                    .gap(px(4.))
                    .child(div().text_size(px(metrics.caption)).text_color(dim).child(side))
                    .child(inside),
            );
        }
        column()
            .id(SharedString::from(format!("shot-{id}")))
            .gap(px(6.))
            .when(!shot.label.is_empty(), |el| el.child(div().whitespace_normal().child(shot.label.clone())))
            .child(sides)
            .into_any_element()
    }

    fn feedback_slot(&mut self, path: &str, here: bool, metrics: Metrics, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        match self.feedback_image(path, here, cx) {
            None => div()
                .h(px(theme_px("fixes.image-slot", 120.)))
                .flex()
                .items_center()
                .justify_center()
                .child(gpui_component::spinner::Spinner::new())
                .into_any_element(),
            Some(None) => div()
                .whitespace_normal()
                .text_size(px(metrics.caption))
                .text_color(theme.muted_foreground)
                .child(say("fixes.image_unreadable", &[]))
                .into_any_element(),
            Some(Some(image)) => {
                let size = image.size(0);
                let shape = size.width.0 as f32 / size.height.0.max(1) as f32;
                div()
                    .w_full()
                    .border_1()
                    .border_color(theme.border)
                    .child(img(image).w_full().h(px(420. / shape.max(0.2))).max_h(px(600.)).object_fit(ObjectFit::Contain))
                    .into_any_element()
            }
        }
    }

    /// A note kept here: how it was resolved, and its captures two to a line.
    fn feedback_note(&mut self, key: &str, i: usize, note: &Note, metrics: Metrics, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = cx.theme().clone();
        let dark = theme.mode.is_dark();
        let mut col = column()
            .gap(px(8.))
            .px(px(theme_px("fixes.round-pad-h", 14.)))
            .py(px(theme_px("fixes.round-pad-v", 10.)))
            .rounded(px(8.))
            .border_1()
            .border_color(theme.border);
        if let Some(resolution) = &note.resolution {
            let text = if resolution.is_empty() { say("fixes.no_note", &[]) } else { resolution.clone() };
            col = col
                .child(div().font_weight(FontWeight::BOLD).child(feedback::resolved_heading(note)))
                .child(markdown_view(
                    SharedString::from(format!("note-{key}-{i}")),
                    &feedback::said(&text),
                    dark,
                    window,
                    cx,
                ));
        }
        let files = note.capture_files();
        for pair in files.chunks(2) {
            let mut line = row().items_start().gap(px(12.));
            for path in pair {
                let p = path.to_string_lossy().into_owned();
                line = line.child(div().flex_1().min_w_0().child(self.feedback_slot(&p, true, metrics, cx)));
            }
            if pair.len() == 1 {
                line = line.child(div().flex_1());
            }
            col = col.child(line);
        }
        col.into_any_element()
    }

    /// One of a scene's --do actions on Ongoing Feedback: all, select:KEY, merge (its question), loading.
    pub(super) fn feedback_act(&mut self, what: &str, window: &mut Window, cx: &mut Context<Self>) {
        if what == "all" {
            self.feedback.page.set_show_all(true);
        } else if let Some(key) = what.strip_prefix("select:") {
            self.feedback.page.select(Some(key.to_owned()));
            self.feedback.page.settle_selection();
        } else if what == "merge" {
            self.feedback_confirm(true, window, cx);
        } else if what == "loading" {
            self.feedback.page.loading = true;
        }
        let _ = Duration::ZERO;
        cx.notify();
    }
}

/// A size from schema/tokens (the Default theme's).
fn theme_px(path: &str, fallback: f32) -> f32 {
    baude_theme::css_template(&format!("{{{path}}}"))
        .ok()
        .and_then(|v| v.trim_end_matches("px").parse().ok())
        .unwrap_or(fallback)
}
