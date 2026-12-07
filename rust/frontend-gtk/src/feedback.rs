//! Ongoing Feedback's page (fixview.FixesPage): schema/ui OngoingFeedback.page. On the left all the feedback (the issues
//! the host's gh reads, and the notes saved here, followed on disk while it's shown); on the right the one selected,
//! what's been said on it and each round of its fix with its images before and after, and a bar for what can be done.
//! What's listed, selected and offered is client_core::feedback's FeedbackPage, as the GPUI page has it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
};

use client_core::{
    copy::say,
    feedback::{self, Bar, Entry, Foot, Item, Note, Shot, Status},
    when,
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita::{self as adw, prelude::*};

use crate::{app::Shell, media::Media, widgets::px};

pub struct FeedbackPage {
    pub root: gtk::Box,
    state: RefCell<feedback::FeedbackPage>,
    ongoing_btn: gtk::ToggleButton,
    all_btn: gtk::ToggleButton,
    send_btn: gtk::Button,
    refresh_btn: gtk::Button,
    refresh_turn: gtk::Stack,
    rows: gtk::ListBox,
    empty_note: gtk::Label,
    foot: gtk::Label,
    stack: gtk::Stack,
    status: adw::StatusPage,
    clamp: adw::Clamp,
    bar: gtk::Box,
    bar_rule: gtk::Separator,
    hint: gtk::Label,
    reply_entry: gtk::Entry,
    reply_btn: gtk::Button,
    gap: gtk::Box,
    spinner: adw::Spinner,
    stop_btn: gtk::Button,
    reopen_btn: gtk::Button,
    discard_btn: gtk::Button,
    merge_btn: gtk::Button,
    fix_btn: gtk::Button,
    /// What the list and the detail were last drawn from (left alone if the same: where they're scrolled to stays).
    rows_drawn: RefCell<String>,
    detail_drawn: RefCell<String>,
    /// Labels saying how long ago, moved on as time goes (retime): the label, its time, what's before and after.
    ages: RefCell<Vec<(glib::WeakRef<gtk::Label>, f64, String, String)>>,
    /// Being drawn by the page itself: a row selected as it's drawn isn't a click.
    filling: Cell<bool>,
    shown: Cell<bool>,
    /// The notes on disk followed while it's shown (dropped when it's hidden: P105).
    watch: RefCell<Option<feedback::NotesWatch>>,
    poll: RefCell<Option<glib::SourceId>>,
    again: RefCell<Option<glib::SourceId>>,
}

fn dim(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text)
        .xalign(0.0)
        .css_classes(["dim-label", "caption"])
        .build()
}

fn pill(status: Status) -> gtk::Label {
    gtk::Label::builder()
        .label(status.label())
        .valign(gtk::Align::Center)
        .css_classes(["fix-status", status.name()])
        .build()
}

fn button(label: &str, tip: &str, class: Option<&str>) -> gtk::Button {
    let b = gtk::Button::builder().label(label).tooltip_text(tip).build();
    if let Some(class) = class {
        b.add_css_class(class);
    }
    b
}

impl FeedbackPage {
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.set_hexpand(true);
        root.set_vexpand(true);

        // the list
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .width_request(240)
            .build();
        let head = gtk::Box::builder()
            .spacing(6)
            .margin_start(10)
            .margin_end(8)
            .margin_top(8)
            .margin_bottom(8)
            .build();
        let ongoing_btn = gtk::ToggleButton::builder()
            .label(say("fixes.ongoing", &[]))
            .active(true)
            .build();
        let all_btn = gtk::ToggleButton::builder()
            .label(say("fixes.all", &[]))
            .group(&ongoing_btn)
            .build();
        let switch = gtk::Box::builder()
            .css_classes(["linked"])
            .hexpand(true)
            .halign(gtk::Align::Start)
            .build();
        switch.append(&ongoing_btn);
        switch.append(&all_btn);
        head.append(&switch);
        let send_btn = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(say("fixes.send_feedback", &[]))
            .css_classes(["flat"])
            .build();
        head.append(&send_btn);
        let refresh_turn = gtk::Stack::new();
        refresh_turn.add_named(&gtk::Image::from_icon_name("view-refresh-symbolic"), Some("still"));
        refresh_turn.add_named(&adw::Spinner::new(), Some("turning"));
        let refresh_btn = gtk::Button::builder()
            .child(&refresh_turn)
            .tooltip_text(say("common.read_again", &[]))
            .css_classes(["flat"])
            .build();
        head.append(&refresh_btn);
        list.append(&head);
        let rows = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        let empty_note = gtk::Label::builder()
            .label(say("fixes.loading", &[]))
            .margin_top(24)
            .css_classes(["dim-label"])
            .build();
        rows.set_placeholder(Some(&empty_note));
        list.append(
            &gtk::ScrolledWindow::builder()
                .child(&rows)
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
        );
        let foot = dim("");
        foot.set_margin_start(12);
        foot.set_margin_end(12);
        foot.set_margin_top(6);
        foot.set_margin_bottom(8);
        foot.set_ellipsize(gtk::pango::EllipsizeMode::End);
        list.append(&foot);

        // the one selected
        let detail = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .width_request(420)
            .hexpand(true)
            .build();
        let clamp = adw::Clamp::builder()
            .maximum_size(px("fixes.detail-max"))
            .tightening_threshold(900)
            .css_classes(["image-group"])
            .build();
        detail.append(
            &gtk::ScrolledWindow::builder()
                .child(&clamp)
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Never)
                .build(),
        );
        let bar = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(14)
            .margin_end(14)
            .margin_top(8)
            .margin_bottom(10)
            .css_classes(["fix-bar"])
            .build();
        let hint = dim("");
        hint.set_wrap(true);
        bar.append(&hint);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let reply_entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text(say("fixes.ask_for_changes", &[]))
            .build();
        let reply_btn = button(&say("common.send", &[]), &say("fixes.send_tip", &[]), None);
        let gap = gtk::Box::builder().hexpand(true).build();
        let spinner = adw::Spinner::builder().visible(false).build();
        let stop_btn = button(&say("common.stop", &[]), &say("fixes.stop_tip", &[]), None);
        let reopen_btn = button(&say("fixes.reopen", &[]), &say("fixes.reopen_tip", &[]), None);
        let discard_btn = button(
            &say("common.discard", &[]),
            &say("fixes.discard_tip", &[]),
            Some("destructive-action"),
        );
        let merge_btn = button(&say("fixes.merge", &[]), "", Some("suggested-action"));
        let fix_btn = button(&say("fixes.fix_here", &[]), "", Some("suggested-action"));
        for w in [
            reply_entry.upcast_ref::<gtk::Widget>(),
            reply_btn.upcast_ref(),
            gap.upcast_ref(),
            spinner.upcast_ref(),
            stop_btn.upcast_ref(),
            reopen_btn.upcast_ref(),
            discard_btn.upcast_ref(),
            merge_btn.upcast_ref(),
            fix_btn.upcast_ref(),
        ] {
            line.append(w);
        }
        bar.append(&line);
        let bar_rule = gtk::Separator::new(gtk::Orientation::Horizontal);
        detail.append(&bar_rule);
        detail.append(&bar);

        let stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        stack.add_named(&detail, Some("main"));
        let status = adw::StatusPage::builder().icon_name("mail-send-symbolic").build();
        stack.add_named(&status, Some("status"));

        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .position(px("fixes.list-width"))
            .shrink_start_child(false)
            .shrink_end_child(false)
            .resize_start_child(false)
            .resize_end_child(true)
            .start_child(&list)
            .end_child(&stack)
            .vexpand(true)
            .build();
        root.append(&split);

        Self {
            root,
            state: RefCell::new(feedback::FeedbackPage::new()),
            ongoing_btn,
            all_btn,
            send_btn,
            refresh_btn,
            refresh_turn,
            rows,
            empty_note,
            foot,
            stack,
            status,
            clamp,
            bar,
            bar_rule,
            hint,
            reply_entry,
            reply_btn,
            gap,
            spinner,
            stop_btn,
            reopen_btn,
            discard_btn,
            merge_btn,
            fix_btn,
            rows_drawn: RefCell::default(),
            detail_drawn: RefCell::default(),
            ages: RefCell::default(),
            filling: Cell::new(false),
            shown: Cell::new(false),
            watch: RefCell::default(),
            poll: RefCell::default(),
            again: RefCell::default(),
        }
    }

    /// Its signals, once the window's made.
    pub fn connect(&self, shell: &Rc<Shell>) {
        {
            let state = self.state.borrow();
            self.all_btn.set_active(state.show_all);
            self.reply_entry.set_text(&state.reply);
        }
        let weak = Rc::downgrade(shell);
        let with = move |f: &dyn Fn(&Rc<Shell>)| {
            if let Some(shell) = weak.upgrade() {
                f(&shell);
            }
        };
        let w = with.clone();
        self.ongoing_btn.connect_toggled(move |b| {
            let on = !b.is_active();
            w(&|shell| {
                let page = &shell.feedback;
                page.state.borrow_mut().set_show_all(on);
                page.keep();
                page.draw(shell);
            })
        });
        let w = with.clone();
        self.rows.connect_row_selected(move |_, row| {
            let Some(key) = row.map(|r| r.widget_name().to_string()) else {
                return;
            };
            w(&|shell| {
                let page = &shell.feedback;
                if page.filling.get() {
                    return;
                }
                page.state.borrow_mut().select(Some(key.clone()));
                page.keep();
                page.draw(shell);
            })
        });
        let w = with.clone();
        self.refresh_btn.connect_clicked(move |_| w(&|shell| FeedbackPage::read(shell)));
        let w = with.clone();
        self.send_btn
            .connect_clicked(move |_| w(&|shell| shell.toast(&say("fixes.send_feedback", &[]))));
        let w = with.clone();
        self.reply_entry.connect_changed(move |e| {
            let text = e.text().to_string();
            w(&|shell| {
                let page = &shell.feedback;
                if page.state.borrow().reply == text {
                    return;
                }
                page.state.borrow_mut().reply = text.clone();
                page.keep();
                page.sync_bar();
            })
        });
        let w = with.clone();
        self.reply_entry.connect_activate(move |_| w(&|shell| FeedbackPage::send_reply(shell)));
        let w = with.clone();
        self.reply_btn.connect_clicked(move |_| w(&|shell| FeedbackPage::send_reply(shell)));
        let w = with.clone();
        self.fix_btn.connect_clicked(move |_| w(&|shell| FeedbackPage::run(shell, "fix", None)));
        let w = with.clone();
        self.stop_btn.connect_clicked(move |_| w(&|shell| FeedbackPage::run(shell, "stop", None)));
        let w = with.clone();
        self.reopen_btn.connect_clicked(move |_| w(&|shell| FeedbackPage::run(shell, "reopen", None)));
        let w = with.clone();
        self.merge_btn.connect_clicked(move |_| {
            w(&|shell| {
                let asked = shell.feedback.state.borrow().merge_question();
                if let Some((heading, body)) = asked {
                    FeedbackPage::confirm(shell, &heading, &body, &say("fixes.merge", &[]), false, "merge");
                }
            })
        });
        let w = with.clone();
        self.discard_btn.connect_clicked(move |_| {
            w(&|shell| {
                let asked = shell.feedback.state.borrow().discard_question();
                if let Some((heading, body)) = asked {
                    FeedbackPage::confirm(shell, &heading, &body, &say("common.discard", &[]), true, "discard");
                }
            })
        });
        let w = with.clone();
        self.root.connect_map(move |_| w(&|shell| FeedbackPage::shown(shell)));
        let w = with;
        self.root.connect_unmap(move |_| w(&|shell| shell.feedback.hidden()));
        self.sync_bar();
    }

    /// Drawn again from the hosts' state; called on every change while the window's up. The host whose gh reads the
    /// feedback may have come since it was shown: read then.
    pub fn refresh(&self, shell: &Rc<Shell>) {
        if self.shown.get() && !self.state.borrow().read && !self.state.borrow().loading {
            Self::read(shell);
        }
    }

    // ---- shown and hidden

    fn shown(shell: &Rc<Shell>) {
        let page = &shell.feedback;
        if page.shown.replace(true) {
            return;
        }
        page.state.borrow_mut().show_last_read();
        page.draw(shell);
        Self::watch_notes(shell);
        Self::read(shell);
        let weak = Rc::downgrade(shell);
        let tick = glib::timeout_add_seconds_local(feedback::POLL_WORKING.as_secs() as u32, move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            let page = &shell.feedback;
            page.retime();
            // (every minute; while a round's running, every 15 s)
            let due = page.state.borrow().any_working() || {
                let n = page.ticks();
                n % (feedback::POLL.as_secs() / feedback::POLL_WORKING.as_secs()) == 0
            };
            if due {
                FeedbackPage::read(&shell);
            }
            glib::ControlFlow::Continue
        });
        page.poll.replace(Some(tick));
    }

    fn ticks(&self) -> u64 {
        thread_local!(static N: Cell<u64> = const { Cell::new(0) });
        N.with(|n| {
            n.set(n.get() + 1);
            n.get()
        })
    }

    fn hidden(&self) {
        self.shown.set(false);
        self.watch.take();
        if let Some(id) = self.poll.take() {
            id.remove();
        }
    }

    /// The notes on disk followed: a burst of writes is one read, ~150 ms after the last (feedback::NotesWatch).
    fn watch_notes(shell: &Rc<Shell>) {
        let Ok((watch, mut changes)) = feedback::NotesWatch::start_counting() else {
            return;
        };
        shell.feedback.watch.replace(Some(watch));
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            while changes.changed().await.is_ok() {
                let Some(shell) = weak.upgrade() else {
                    return;
                };
                if !shell.feedback.shown.get() {
                    return;
                }
                let notes = tokio::task::spawn_blocking(feedback::notes).await.unwrap_or_default();
                shell.feedback.state.borrow_mut().notes_changed(notes);
                shell.feedback.draw(&shell);
            }
        });
    }

    /// Read through this machine's host (its gh), off the window's thread; then drawn.
    fn read(shell: &Rc<Shell>) {
        let page = &shell.feedback;
        let Some(client) = feedback::here(&shell.network) else {
            return;
        };
        if page.state.borrow().loading {
            return;
        }
        page.state.borrow_mut().loading = true;
        page.refresh_turn.set_visible_child_name("turning");
        let task = tokio::spawn(async move {
            let read = feedback::list(&client).await;
            let notes = tokio::task::spawn_blocking(feedback::notes).await.unwrap_or_default();
            (read, notes)
        });
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let got = task.await;
            let Some(shell) = weak.upgrade() else {
                return;
            };
            let page = &shell.feedback;
            page.refresh_turn.set_visible_child_name("still");
            let Ok((read, notes)) = got else {
                page.state.borrow_mut().loading = false;
                return;
            };
            let web = page.state.borrow_mut().was_read(read, notes);
            if let Some(url) = web {
                gtk::UriLauncher::new(&url).launch(Some(&shell.window), gtk::gio::Cancellable::NONE, |_| {});
            }
            page.keep();
            page.draw(&shell);
        });
    }

    fn keep(&self) {
        self.state.borrow().kept().save();
    }

    // ---- drawn

    fn draw(&self, shell: &Rc<Shell>) {
        let state = self.state.borrow();
        self.empty_note.set_label(&state.placeholder());
        match &state.foot {
            Foot::Nothing => {
                self.foot.set_visible(false);
            }
            Foot::ReadAgo { prefix, at } => {
                self.foot.set_visible(true);
                self.foot.set_label(&format!("{prefix}{}", when::ago(*at)));
                self.foot.set_tooltip_text(Some(&when::full(*at)));
                self.ages
                    .borrow_mut()
                    .push((self.foot.downgrade(), *at, prefix.clone(), String::new()));
            }
            Foot::Read(text) => {
                self.foot.set_visible(true);
                self.foot.set_label(text);
                self.foot.set_tooltip_text(None);
            }
            Foot::OnlySavedHere => {
                self.foot.set_visible(true);
                self.foot.set_label(&say("fixes.only_saved_here", &[]));
                self.foot.set_tooltip_text(None);
            }
            Foot::Failed { text, tip } => {
                self.foot.set_visible(true);
                self.foot.set_label(text);
                self.foot.set_tooltip_text(Some(tip));
            }
        }
        if let Some(status) = &state.status {
            self.status.set_title(&status.title);
            self.status.set_description(Some(&status.text));
            self.stack.set_visible_child_name("status");
        } else {
            self.stack.set_visible_child_name("main");
        }
        drop(state);
        self.fill_list();
        self.draw_detail(shell);
        self.sync_bar();
    }

    fn fill_list(&self) {
        let state = self.state.borrow();
        let listed = state.listed();
        let looks = serde_json::to_string(
            &listed
                .iter()
                .map(|i| (i.key(), i.title(), i.status.name(), i.updated(), i.location(), i.captures()))
                .collect::<Vec<_>>(),
        )
        .unwrap_or_default();
        self.filling.set(true);
        if *self.rows_drawn.borrow() != looks {
            self.rows_drawn.replace(looks);
            while let Some(row) = self.rows.row_at_index(0) {
                self.rows.remove(&row);
            }
            for item in &listed {
                self.rows.append(&self.row(item));
            }
        }
        let at = listed
            .iter()
            .position(|i| Some(i.key()) == state.selected)
            .unwrap_or(0);
        self.rows.select_row(self.rows.row_at_index(at as i32).as_ref());
        self.filling.set(false);
    }

    fn row(&self, item: &Item) -> gtk::ListBoxRow {
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(4)
            .margin_top(4)
            .margin_bottom(4)
            .build();
        col.append(
            &gtk::Label::builder()
                .label(item.title())
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(gtk::pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .max_width_chars(1)
                .hexpand(true)
                .build(),
        );
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        meta.append(&pill(item.status));
        let (before, after) = item.row_line();
        let age = dim("");
        age.set_ellipsize(gtk::pango::EllipsizeMode::End);
        age.set_hexpand(true);
        self.age(&age, item.updated(), before, after);
        meta.append(&age);
        col.append(&meta);
        let row = gtk::ListBoxRow::builder().child(&col).build();
        row.set_widget_name(&item.key());
        row
    }

    /// A label saying how long ago, with the clock time in its tooltip, moved on as time goes.
    fn age(&self, label: &gtk::Label, at: f64, before: String, after: String) {
        let after = if after.is_empty() { after } else { format!(" · {after}") };
        label.set_label(&format!("{before}{}{after}", when::ago(at)));
        label.set_tooltip_text(Some(&when::full(at)));
        self.ages.borrow_mut().push((label.downgrade(), at, before, after));
    }

    fn retime(&self) {
        self.ages.borrow_mut().retain(|(label, at, before, after)| {
            let Some(label) = label.upgrade() else {
                return false;
            };
            label.set_label(&format!("{before}{}{after}", when::ago(*at)));
            true
        });
    }

    fn draw_detail(&self, shell: &Rc<Shell>) {
        let state = self.state.borrow();
        let item = state.current().cloned();
        drop(state);
        let drawn = item
            .as_ref()
            .map(|i| format!("{}{:?}", i.raw, i.notes))
            .unwrap_or_default();
        if *self.detail_drawn.borrow() == drawn {
            return;
        }
        self.detail_drawn.replace(drawn);
        self.clamp.set_child(item.map(|i| self.detail(shell, &i)).as_ref());
    }

    fn detail(&self, shell: &Rc<Shell>, item: &Item) -> gtk::Box {
        let col = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(14)
            .margin_start(18)
            .margin_end(18)
            .margin_top(14)
            .margin_bottom(18)
            .build();
        col.append(
            &gtk::Label::builder()
                .label(item.title())
                .xalign(0.0)
                .wrap(true)
                .selectable(true)
                .css_classes(["title-2"])
                .build(),
        );
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        meta.append(&pill(item.status));
        let line = dim("");
        line.set_ellipsize(gtk::pango::EllipsizeMode::End);
        line.set_hexpand(true);
        self.age(&line, item.created(), item.detail_line(), String::new());
        meta.append(&line);
        if !item.url().is_empty() {
            meta.append(&link(shell, &say("lookup.issue", &[]), item.url()));
        }
        if let Some(n) = item.pr_number() {
            meta.append(&link(shell, &say("fixes.pr", &[("number", n.into())]), item.pr_url()));
        }
        col.append(&meta);
        if !item.body().is_empty() {
            col.append(&crate::chat::markdown(&feedback::said(item.body())));
        }
        for entry in item.thread.iter().filter(|e| e.drawn()) {
            col.append(&self.entry(shell, entry));
        }
        for note in item.notes.iter().filter(|n| feedback::note_has_card(n)) {
            col.append(&note_card(note));
        }
        col
    }

    /// A round of the fix, or something someone said.
    fn entry(&self, shell: &Rc<Shell>, entry: &Entry) -> gtk::Box {
        let col = gtk::Box::new(gtk::Orientation::Vertical, 8);
        if let Some(state) = &entry.state {
            col.add_css_class("fix-round");
            col.add_css_class(state);
        }
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        head.append(
            &gtk::Label::builder()
                .label(entry.heading())
                .xalign(0.0)
                .css_classes(["heading"])
                .ellipsize(gtk::pango::EllipsizeMode::End)
                .build(),
        );
        let at = dim("");
        self.age(&at, entry.at, String::new(), String::new());
        if !entry.place().is_empty() {
            // (" · machine" after the age, not a " · " the age adds)
            let place = entry.place();
            at.set_label(&format!("{}{place}", when::ago(entry.at)));
            self.ages.borrow_mut().pop();
            self.ages
                .borrow_mut()
                .push((at.downgrade(), entry.at, String::new(), place));
        }
        head.append(&at);
        col.append(&head);
        if !entry.text.is_empty() {
            col.append(&crate::chat::markdown(&feedback::said(&entry.text)));
        }
        for shot in &entry.shots {
            col.append(&shot_view(shell, shot));
        }
        col
    }

    // ---- what can be done with it

    fn sync_bar(&self) {
        let bar: Bar = self.state.borrow().bar();
        let writes = !bar.busy && (bar.fix || bar.merge || bar.discard || bar.reopen || bar.stop || bar.replies);
        self.spinner.set_visible(bar.busy);
        self.reply_entry.set_visible(bar.replies);
        self.reply_btn.set_visible(bar.replies);
        self.gap.set_visible(!bar.replies);
        self.reply_entry.set_sensitive(!bar.busy);
        self.reply_btn.set_sensitive(bar.send_enabled);
        self.fix_btn.set_visible(bar.fix);
        self.merge_btn.set_visible(bar.merge);
        self.discard_btn.set_visible(bar.discard);
        self.reopen_btn.set_visible(bar.reopen);
        self.stop_btn.set_visible(bar.stop);
        for b in [&self.fix_btn, &self.merge_btn, &self.discard_btn, &self.reopen_btn, &self.stop_btn] {
            b.set_sensitive(writes);
        }
        self.merge_btn.set_tooltip_text(Some(&bar.merge_tip));
        self.fix_btn.set_tooltip_text(Some(&bar.fix_tip));
        self.hint.set_label(&bar.hint);
        self.hint.set_visible(!bar.hint.is_empty());
        self.bar.set_visible(bar.shown);
        self.bar_rule.set_visible(bar.shown);
    }

    fn send_reply(shell: &Rc<Shell>) {
        let (can, text) = {
            let state = shell.feedback.state.borrow();
            (state.can_reply(), state.reply.trim().to_owned())
        };
        if can {
            Self::run(shell, "reply", Some(text));
        }
    }

    fn confirm(shell: &Rc<Shell>, heading: &str, body: &str, verb: &str, destructive: bool, what: &'static str) {
        let dialog = adw::AlertDialog::builder()
            .heading(heading)
            .body(body)
            .default_response("cancel")
            .close_response("cancel")
            .build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("go", verb);
        dialog.set_response_appearance(
            "go",
            if destructive {
                adw::ResponseAppearance::Destructive
            } else {
                adw::ResponseAppearance::Suggested
            },
        );
        let weak = Rc::downgrade(shell);
        dialog.connect_response(None, move |_, response| {
            if let (Some(shell), "go") = (weak.upgrade(), response) {
                FeedbackPage::run(&shell, what, None);
            }
        });
        dialog.present(Some(&shell.window));
    }

    /// Something done on the host (merge, discard, reopen, reply, fix, stop); then read again, and a moment later too
    /// (a round's first comment takes a few seconds).
    fn run(shell: &Rc<Shell>, what: &'static str, text: Option<String>) {
        let page = &shell.feedback;
        let Some(item) = page.state.borrow().current().cloned() else {
            return;
        };
        let Some(client) = feedback::here(&shell.network) else {
            shell.toast(&say("sidebar.no_connection", &[]));
            return;
        };
        page.state.borrow_mut().busy = true;
        page.sync_bar();
        let task = tokio::spawn(async move { feedback::act(&client, what, &item, text.as_deref()).await });
        let weak = Rc::downgrade(shell);
        glib::spawn_future_local(async move {
            let done = task.await.unwrap_or_else(|e| Err(e.to_string()));
            let Some(shell) = weak.upgrade() else {
                return;
            };
            let page = &shell.feedback;
            page.state.borrow_mut().busy = false;
            match done {
                Err(error) => shell.toast(&feedback::toast_text(&error)),
                Ok(()) if what == "reply" => {
                    page.reply_entry.set_text("");
                }
                Ok(()) => {}
            }
            page.sync_bar();
            FeedbackPage::read(&shell);
            if page.again.borrow().is_none() {
                let weak = Rc::downgrade(&shell);
                let id = glib::timeout_add_local_once(feedback::READ_AGAIN, move || {
                    if let Some(shell) = weak.upgrade() {
                        shell.feedback.again.take();
                        FeedbackPage::read(&shell);
                    }
                });
                page.again.replace(Some(id));
            }
        });
    }

    /// An issue named elsewhere (the @ list, the glossary) selected as soon as it's read; its page on GitHub if it
    /// isn't here.
    pub fn show_issue(shell: &Rc<Shell>, key: String, url: String) {
        let here = shell.feedback.state.borrow_mut().show_issue(key, url);
        if here {
            shell.feedback.draw(shell);
        } else {
            Self::read(shell);
        }
    }

    /// A scene's --do: all (All of it), select:KEY, merge (its question), loading (the refresh icon turning).
    pub fn act(shell: &Rc<Shell>, what: &str) {
        let page = &shell.feedback;
        if what == "all" {
            page.all_btn.set_active(true);
        } else if let Some(key) = what.strip_prefix("select:") {
            page.state.borrow_mut().select(Some(key.to_owned()));
            page.state.borrow_mut().settle_selection();
            page.draw(shell);
        } else if what == "merge" {
            page.merge_btn.emit_clicked();
        } else if what == "loading" {
            page.refresh_turn.set_visible_child_name("turning");
        }
    }

    pub fn title(&self) -> String {
        self.state.borrow().title()
    }
}

fn link(shell: &Rc<Shell>, label: &str, url: &str) -> gtk::Button {
    let b = gtk::Button::builder()
        .label(label)
        .tooltip_text(url)
        .css_classes(["flat"])
        .valign(gtk::Align::Center)
        .cursor(&gtk::gdk::Cursor::from_name("pointer", None).expect("a pointer cursor"))
        .build();
    let url = url.to_owned();
    let weak = Rc::downgrade(shell);
    b.connect_clicked(move |_| {
        if let Some(shell) = weak.upgrade() {
            gtk::UriLauncher::new(&url).launch(Some(&shell.window), gtk::gio::Cancellable::NONE, |_| {});
        }
    });
    b
}

/// A place for an image, a spinner in it till it's read.
fn image_slot() -> gtk::Box {
    let slot = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .height_request(px("fixes.image-slot"))
        .build();
    slot.append(
        &adw::Spinner::builder()
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .vexpand(true)
            .build(),
    );
    slot
}

/// The image read put in its slot (or why it can't be shown); click it to see it large.
fn show_in(slot: &gtk::Box, path: &str, bytes: Option<Vec<u8>>) {
    if slot.root().is_none() {
        return; // (redrawn or closed since)
    }
    while let Some(c) = slot.first_child() {
        slot.remove(&c);
    }
    slot.set_size_request(-1, -1);
    match bytes.filter(|b| crate::media::size_of(b).is_some()) {
        Some(bytes) => {
            let pic = gtk::Picture::builder()
                .can_shrink(true)
                .content_fit(gtk::ContentFit::Contain)
                .css_classes(["fix-shot"])
                .build();
            crate::media::show(
                &pic,
                Media {
                    bytes: Arc::new(bytes),
                    mime: "image/png".into(),
                    alt: path.rsplit('/').next().unwrap_or(path).to_owned(),
                    key: path.to_owned(),
                },
            );
            slot.append(&pic);
        }
        None => {
            let why = dim(&say("fixes.image_unreadable", &[]));
            why.set_wrap(true);
            slot.append(&why);
        }
    }
}

/// One thing a fix shows, before and after side by side, each read through the host.
fn shot_view(shell: &Rc<Shell>, shot: &Shot) -> gtk::Box {
    let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
    if !shot.label.is_empty() {
        col.append(
            &gtk::Label::builder()
                .label(&shot.label)
                .xalign(0.0)
                .wrap(true)
                .build(),
        );
    }
    let sides = gtk::Box::builder().spacing(12).homogeneous(true).build();
    for (side, path, missing) in [
        (say("fixes.before", &[]), &shot.before, say("fixes.not_there_before", &[])),
        (say("fixes.after", &[]), &shot.after, say("fixes.none", &[])),
    ] {
        let column = gtk::Box::new(gtk::Orientation::Vertical, 4);
        column.append(&dim(&side));
        match path {
            None => {
                let m = dim(&missing);
                m.set_wrap(true);
                column.append(&m);
            }
            Some(path) => {
                let slot = image_slot();
                column.append(&slot);
                let client = feedback::here(&shell.network);
                let asked = path.clone();
                let task = tokio::spawn(async move {
                    match client {
                        Some(client) => feedback::shot(&client, &asked).await,
                        None => None,
                    }
                });
                let path = path.clone();
                glib::spawn_future_local(async move {
                    let bytes = task.await.ok().flatten();
                    show_in(&slot, &path, bytes);
                });
            }
        }
        sides.append(&column);
    }
    col.append(&sides);
    col
}

/// A note kept on this machine: how it was resolved, and its captures two to a line (only here: GitHub can't hold
/// them).
fn note_card(note: &Note) -> gtk::Box {
    let col = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .css_classes(["fix-round"])
        .build();
    if let Some(resolution) = &note.resolution {
        col.append(
            &gtk::Label::builder()
                .label(feedback::resolved_heading(note))
                .xalign(0.0)
                .css_classes(["heading"])
                .build(),
        );
        let text = if resolution.is_empty() {
            say("fixes.no_note", &[])
        } else {
            resolution.clone()
        };
        col.append(&crate::chat::markdown(&feedback::said(&text)));
    }
    let files = note.capture_files();
    for pair in files.chunks(2) {
        let line = gtk::Box::builder().spacing(12).homogeneous(true).build();
        for path in pair {
            let slot = image_slot();
            line.append(&slot);
            let read = path.clone();
            let shown = path.to_string_lossy().into_owned();
            glib::spawn_future_local(async move {
                let bytes = tokio::task::spawn_blocking(move || feedback::read_file(&read))
                    .await
                    .ok()
                    .flatten();
                show_in(&slot, &shown, bytes);
            });
        }
        if pair.len() == 1 {
            line.append(&gtk::Box::new(gtk::Orientation::Horizontal, 0));
        }
        col.append(&line);
    }
    col
}
