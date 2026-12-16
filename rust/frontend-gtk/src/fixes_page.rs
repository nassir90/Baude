//! ☰ → Ongoing Feedback, a page of the main area (fixview.FixesPage): the feedback and where each stands on the left
//! (Ongoing or All, + to send more, read again), the one selected on the right (its note, what's been said on it, each
//! round of its fix with its images before and after), and under it what can be done: Fix here, Merge, Discard, Reopen,
//! Stop, or ask for changes. Read from this machine's host (client_core::fixes_page) while it's shown, every minute,
//! every 15 seconds while a round runs; this machine's saved notes with it.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use client_core::{
    copy::say,
    fixes_page::{self as fp, FixItem},
};
use adw::prelude::*;
use gtk::{gdk, glib};
use gtk4 as gtk;
use libadwaita as adw;

use crate::dialogs::FeedbackHost;

#[derive(Default)]
struct State {
    repo: Option<String>,
    issues: Vec<FixItem>,
    items: Vec<FixItem>,
    can_write: bool,
    locations: Vec<String>,
    selected: Option<String>,
    show_all: bool,
    loading: bool,
    busy: bool,
    read_at: Option<Instant>,
    /// What the list and the detail were last drawn from: left alone while it's the same (where it's scrolled stays).
    rows_drawn: Vec<(String, String, String, i64, String, usize)>,
    detail_drawn: Option<String>,
}

pub struct FixesPage {
    pub root: gtk::Box,
    /// The app it's in (its host's client, its window, its toasts, Send Feedback): Record's, set; else the Baude window
    /// it's shown in.
    host: RefCell<Option<Rc<dyn FeedbackHost>>>,
    state: RefCell<State>,
    rows: gtk::ListBox,
    empty: gtk::Label,
    note: gtk::Label,
    ongoing: gtk::ToggleButton,
    stack: gtk::Stack,
    status: adw::StatusPage,
    clamp: adw::Clamp,
    bar: gtk::Box,
    rule: gtk::Separator,
    hint: gtk::Label,
    reply: gtk::Entry,
    reply_btn: gtk::Button,
    gap: gtk::Box,
    spinner: adw::Spinner,
    stop: gtk::Button,
    reopen: gtk::Button,
    discard: gtk::Button,
    merge: gtk::Button,
    fix: gtk::Button,
    refresh_btn: gtk::Button,
    poll: RefCell<Option<glib::SourceId>>,
    again: RefCell<Option<glib::SourceId>>,
    filling: Cell<bool>,
}

fn dim(text: &str) -> gtk::Label {
    gtk::Label::builder().label(text).xalign(0.0).css_classes(["dim-label", "caption"]).build()
}

fn pill(status: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(fp::status_word(status))
        .valign(gtk::Align::Center)
        .css_classes(["fix-status", status])
        .build()
}

/// What someone wrote, as Markdown, its images as links: an issue's writer doesn't get a picture fetched or a file of
/// this machine's drawn on their word.
fn said(text: &str) -> gtk::Box {
    crate::chat::untrusted_markdown(&fp::unpictured(text))
}

fn ago_line(at: f64, before: &str, after: &str) -> gtk::Label {
    let label = dim(&format!("{before}{}{after}", client_core::when::time_ago(at)));
    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
    label.set_hexpand(true);
    label
}

impl FixesPage {
    pub fn new() -> Rc<Self> {
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).vexpand(true).build();
        // ---- the list
        let list_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(240).build();
        let head = gtk::Box::builder().spacing(6).margin_start(10).margin_end(8).margin_top(8).margin_bottom(8).build();
        let ongoing = gtk::ToggleButton::builder().label(say("fixes.ongoing", &[])).active(true).build();
        let all = gtk::ToggleButton::builder().label(say("fixes.all", &[])).group(&ongoing).build();
        let switch = gtk::Box::builder().css_classes(["linked"]).hexpand(true).halign(gtk::Align::Start).build();
        switch.append(&ongoing);
        switch.append(&all);
        head.append(&switch);
        let send = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text(say("fixes.send_feedback", &[])).css_classes(["flat"]).build();
        head.append(&send);
        let refresh_btn = gtk::Button::builder().icon_name("view-refresh-symbolic").tooltip_text(say("common.read_again", &[])).css_classes(["flat"]).build();
        head.append(&refresh_btn);
        list_box.append(&head);
        let rows = gtk::ListBox::builder().selection_mode(gtk::SelectionMode::Single).css_classes(["navigation-sidebar"]).build();
        let empty = gtk::Label::builder().label(say("fixes.loading", &[])).margin_top(24).css_classes(["dim-label"]).build();
        rows.set_placeholder(Some(&empty));
        list_box.append(&gtk::ScrolledWindow::builder().child(&rows).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build());
        let note = dim("");
        note.set_margin_start(12);
        note.set_margin_end(12);
        note.set_margin_top(6);
        note.set_margin_bottom(8);
        note.set_ellipsize(gtk::pango::EllipsizeMode::End);
        list_box.append(&note);
        // ---- the one selected
        let detail = gtk::Box::builder().orientation(gtk::Orientation::Vertical).width_request(420).hexpand(true).build();
        let clamp = adw::Clamp::builder().maximum_size(crate::widgets::px("fixes.detail-max")).tightening_threshold(900).build();
        detail.append(&gtk::ScrolledWindow::builder().child(&clamp).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build());
        let bar = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).margin_start(14).margin_end(14).margin_top(8).margin_bottom(10).css_classes(["fix-bar"]).build();
        let hint = dim("");
        hint.set_wrap(true);
        bar.append(&hint);
        let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let reply = gtk::Entry::builder().hexpand(true).placeholder_text(say("fixes.ask_for_changes", &[])).build();
        let reply_btn = gtk::Button::builder().label(say("common.send", &[])).tooltip_text(say("fixes.send_tip", &[])).build();
        let gap = gtk::Box::builder().hexpand(true).build();
        let spinner = adw::Spinner::builder().visible(false).build();
        let stop = gtk::Button::builder().label(say("common.stop", &[])).tooltip_text(say("fixes.stop_tip", &[])).build();
        let reopen = gtk::Button::builder().label(say("fixes.reopen", &[])).tooltip_text(say("fixes.reopen_tip", &[])).build();
        let discard = gtk::Button::builder().label(say("common.discard", &[])).css_classes(["destructive-action"]).tooltip_text(say("fixes.discard_tip", &[])).build();
        let merge = gtk::Button::builder().label(say("fixes.merge", &[])).css_classes(["suggested-action"]).build();
        let fix = gtk::Button::builder().label(say("fixes.fix_here", &[])).css_classes(["suggested-action"]).build();
        for w in [reply.upcast_ref::<gtk::Widget>(), reply_btn.upcast_ref(), gap.upcast_ref(), spinner.upcast_ref(), stop.upcast_ref(), reopen.upcast_ref(), discard.upcast_ref(), merge.upcast_ref(), fix.upcast_ref()] {
            line.append(w);
        }
        bar.append(&line);
        let rule = gtk::Separator::new(gtk::Orientation::Horizontal);
        detail.append(&rule);
        detail.append(&bar);
        let stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        stack.add_named(&detail, Some("main"));
        let status = adw::StatusPage::builder().icon_name("mail-send-symbolic").build();
        stack.add_named(&status, Some("status"));
        let split = gtk::Paned::builder()
            .orientation(gtk::Orientation::Horizontal)
            .position(crate::widgets::px("fixes.list-width"))
            .shrink_start_child(false)
            .shrink_end_child(false)
            .resize_start_child(false)
            .build();
        split.set_start_child(Some(&list_box));
        split.set_end_child(Some(&stack));
        root.append(&split);
        let page = Rc::new(Self {
            root,
            host: RefCell::default(),
            state: RefCell::default(),
            rows,
            empty,
            note,
            ongoing,
            stack,
            status,
            clamp,
            bar,
            rule,
            hint,
            reply,
            reply_btn,
            gap,
            spinner,
            stop,
            reopen,
            discard,
            merge,
            fix,
            refresh_btn,
            poll: RefCell::default(),
            again: RefCell::default(),
            filling: Cell::new(false),
        });
        page.wire(&send);
        // (nothing selected yet: no bar)
        page.sync_bar();
        page
    }

    /// The app it's in, for one that isn't Baude's window (Record: B-70).
    pub fn set_host(&self, host: Rc<dyn FeedbackHost>) {
        *self.host.borrow_mut() = Some(host);
    }

    /// The app it's in: the one set, else the Baude window it's shown in.
    fn host(&self) -> Option<Rc<dyn FeedbackHost>> {
        if let Some(host) = self.host.borrow().clone() {
            return Some(host);
        }
        crate::app::shell_for(&self.root).map(|shell| crate::dialogs::shell_feedback(&shell))
    }

    fn wire(self: &Rc<Self>, send: &gtk::Button) {
        let me = Rc::downgrade(self);
        self.ongoing.connect_toggled(move |b| {
            let Some(me) = me.upgrade() else { return };
            me.state.borrow_mut().show_all = !b.is_active();
            // (asked for: what's finished goes)
            let finished = me.current().is_some_and(|i| !i.ongoing());
            if b.is_active() && finished {
                me.state.borrow_mut().selected = None;
            }
            me.fill_list();
        });
        let me = Rc::downgrade(self);
        self.rows.connect_row_selected(move |_, row| {
            let (Some(me), Some(row)) = (me.upgrade(), row) else { return };
            if me.filling.get() {
                return;
            }
            me.select(Some(row.widget_name().to_string()));
        });
        let me = Rc::downgrade(self);
        send.connect_clicked(move |_| {
            if let Some(host) = me.upgrade().and_then(|me| me.host()) {
                crate::dialogs::open_feedback_on(host);
            }
        });
        let me = Rc::downgrade(self);
        self.refresh_btn.connect_clicked(move |_| {
            if let Some(me) = me.upgrade() {
                me.refresh();
            }
        });
        let me = Rc::downgrade(self);
        self.reply.connect_changed(move |_| {
            if let Some(me) = me.upgrade() {
                me.sync_bar();
            }
        });
        for (button, what) in [(&self.reply_btn, "reply"), (&self.stop, "stop"), (&self.reopen, "reopen"), (&self.fix, "fix")] {
            let me = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.act(what);
                }
            });
        }
        let me = Rc::downgrade(self);
        self.reply.connect_activate(move |_| {
            if let Some(me) = me.upgrade() {
                me.act("reply");
            }
        });
        for (button, what) in [(&self.merge, "merge"), (&self.discard, "discard")] {
            let me = Rc::downgrade(self);
            button.connect_clicked(move |_| {
                if let Some(me) = me.upgrade() {
                    me.confirm(what);
                }
            });
        }
        // (read while it's shown: at once, then every 15 seconds while a round runs, every minute otherwise)
        let me = Rc::downgrade(self);
        self.root.connect_map(move |_| {
            let Some(me) = me.upgrade() else { return };
            me.refresh();
            let weak = Rc::downgrade(&me);
            let tick = glib::timeout_add_seconds_local(fp::POLL_WORKING_S as u32, move || {
                let Some(me) = weak.upgrade() else { return glib::ControlFlow::Break };
                let working = me.state.borrow().items.iter().any(|i| i.status == fp::WORKING);
                let stale = me.state.borrow().read_at.is_none_or(|at| at.elapsed() >= Duration::from_secs(fp::POLL_S));
                if working || stale {
                    me.refresh();
                }
                glib::ControlFlow::Continue
            });
            if let Some(old) = me.poll.replace(Some(tick)) {
                old.remove();
            }
        });
        let me = Rc::downgrade(self);
        self.root.connect_unmap(move |_| {
            let Some(me) = me.upgrade() else { return };
            for slot in [&me.poll, &me.again] {
                if let Some(source) = slot.take() {
                    source.remove();
                }
            }
        });
    }

    fn current(&self) -> Option<FixItem> {
        let state = self.state.borrow();
        state.items.iter().find(|i| Some(&i.key) == state.selected.as_ref()).cloned()
    }

    /// What's on this machine's host read again, the notes saved here with it.
    pub fn refresh(self: &Rc<Self>) {
        if self.state.borrow().loading {
            return;
        }
        let client = self.host().and_then(|host| host.client());
        self.state.borrow_mut().loading = true;
        self.refresh_btn.set_sensitive(false);
        let task = tokio::spawn(async move {
            let listed = match client {
                Some(client) => client.fixes_list().await,
                None => Err(say("fixes.not_connected_body", &[])),
            };
            let notes = tokio::task::spawn_blocking(fp::local_notes).await.unwrap_or_default();
            Ok::<_, client_core::connection::Error>((listed, notes))
        });
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            // (a read that failed said as one that answered with an error is: loading over, Read Again again)
            let (listed, notes) = match task.await {
                Ok(Ok(read)) => read,
                Ok(Err(e)) => (Err(e.to_string()), vec![]),
                Err(e) => (Err(e.to_string()), vec![]),
            };
            if let Some(me) = me.upgrade() {
                me.was_read(listed, notes);
            }
        });
    }

    fn was_read(self: &Rc<Self>, listed: Result<fp::Listed, String>, notes: Vec<fp::LocalNote>) {
        self.refresh_btn.set_sensitive(true);
        self.empty.set_label(&say("fixes.nothing_ongoing", &[]));
        let (error, have) = {
            let mut s = self.state.borrow_mut();
            s.loading = false;
            s.read_at = Some(Instant::now());
            let error = match listed {
                Ok(listed) => {
                    s.repo = listed.repo;
                    s.issues = listed.items;
                    s.can_write = listed.can_write;
                    s.locations = listed.locations;
                    None
                }
                Err(why) => Some(why),
            };
            s.items = fp::with_notes(&s.issues, &notes, s.repo.as_deref());
            (error, !s.items.is_empty())
        };
        let repo = self.state.borrow().repo.clone();
        if !have && (error.is_some() || repo.is_none()) {
            let not_connected = repo.is_none() && error.is_none();
            self.status.set_title(&say(if not_connected { "fixes.not_connected" } else { "fixes.unreadable" }, &[]));
            self.status.set_description(Some(&if not_connected { say("fixes.not_connected_body", &[]) } else { error.clone().unwrap_or_default() }));
            self.stack.set_visible_child_name("status");
            self.note.set_label("");
            self.fill_list();
            self.sync_bar();
            return;
        }
        let locations = self.state.borrow().locations.clone();
        self.note.set_label(&match (&repo, &error) {
            (None, _) => say("fixes.only_saved_here", &[]),
            (_, Some(why)) => say("fixes.read_failed", &[("why", why.lines().next().unwrap_or_default().into())]),
            (Some(repo), None) => say(
                "fixes.read_from_at",
                &[("where", fp::read_from(&locations, Some(repo)).into()), ("time", fp::clock_now().into())],
            ),
        });
        self.note.set_tooltip_text(error.as_deref());
        self.stack.set_visible_child_name("main");
        self.fill_list();
        self.draw_detail();
        self.sync_bar();
    }

    /// The list as it is now (left alone if it looks the same), what's selected kept; nothing selected, the first.
    fn fill_list(self: &Rc<Self>) {
        let (listed, looks, selected) = {
            let s = self.state.borrow();
            let listed: Vec<FixItem> = fp::listed(&s.items, s.show_all, s.selected.as_deref()).into_iter().cloned().collect();
            let looks: Vec<_> = listed
                .iter()
                .map(|i| (i.key.clone(), i.title.clone(), i.status.clone(), i.updated as i64, i.github_location(), i.captures()))
                .collect();
            (listed, looks, s.selected.clone())
        };
        self.filling.set(true);
        if looks != self.state.borrow().rows_drawn {
            while let Some(row) = self.rows.row_at_index(0) {
                self.rows.remove(&row);
            }
            for item in &listed {
                self.rows.append(&row(item));
            }
            self.state.borrow_mut().rows_drawn = looks;
        }
        let at = listed.iter().position(|i| Some(&i.key) == selected.as_ref()).unwrap_or(0);
        let keep = self.rows.row_at_index(at as i32);
        self.rows.select_row(keep.as_ref());
        self.filling.set(false);
        self.select(keep.map(|r| r.widget_name().to_string()));
    }

    fn select(self: &Rc<Self>, key: Option<String>) {
        if key != self.state.borrow().selected {
            // (what was typed was about the other one)
            self.reply.set_text("");
        }
        self.state.borrow_mut().selected = key;
        self.draw_detail();
        self.sync_bar();
    }

    /// The one selected drawn, if it's changed since it was.
    fn draw_detail(self: &Rc<Self>) {
        let item = self.current();
        let drawn = item.as_ref().map(|i| format!("{i:?}"));
        if drawn == self.state.borrow().detail_drawn {
            return;
        }
        self.state.borrow_mut().detail_drawn = drawn;
        self.clamp.set_child(item.map(|i| self.detail(&i)).as_ref());
    }

    fn detail(self: &Rc<Self>, item: &FixItem) -> gtk::Box {
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(14).margin_start(18).margin_end(18).margin_top(14).margin_bottom(18).build();
        page.append(&gtk::Label::builder().label(item.title.as_str()).xalign(0.0).wrap(true).selectable(true).css_classes(["title-2"]).build());
        let meta = gtk::Box::new(gtk::Orientation::Horizontal, 10);
        meta.append(&pill(&item.status));
        let mut before: Vec<String> = [item.github_location()].into_iter().filter(|w| !w.is_empty()).collect();
        if !item.author.is_empty() {
            before.push(say("common.from_who", &[("author", item.author.as_str().into())]));
        }
        let before: String = before.iter().map(|w| format!("{w} · ")).collect();
        meta.append(&ago_line(item.created, &before, ""));
        if !item.url.is_empty() {
            meta.append(&link(&say("lookup.issue", &[]), &item.url));
        }
        if let Some(pr) = &item.pr {
            meta.append(&link(&say("fixes.pr", &[("number", (pr.number as i64).into())]), &pr.url));
        }
        page.append(&meta);
        if !item.body.is_empty() {
            page.append(&said(&item.body));
        }
        for entry in &item.thread {
            // (a round running is said by the bar, and only while it is)
            if entry.mark.as_ref().is_some_and(|m| m.state == "working") || (entry.mark.is_none() && entry.text.is_empty()) {
                continue;
            }
            page.append(&self.entry(entry));
        }
        for note in &item.notes {
            if note.resolution.is_some() || note.captures > 0 {
                page.append(&note_card(note));
            }
        }
        page
    }

    /// A round of the fix, or something someone said.
    fn entry(self: &Rc<Self>, entry: &fp::Entry) -> gtk::Box {
        let box_ = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).build();
        if let Some(mark) = &entry.mark {
            box_.add_css_class("fix-round");
            box_.add_css_class(&mark.state);
        }
        let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        let title = entry.mark.as_ref().map_or_else(|| entry.author.clone(), |m| fp::round_word(&m.state));
        head.append(&gtk::Label::builder().label(title.as_str()).xalign(0.0).css_classes(["heading"]).ellipsize(gtk::pango::EllipsizeMode::End).build());
        let place = entry.mark.as_ref().and_then(|m| m.machine.as_ref()).map(|m| format!(" · {m}")).unwrap_or_default();
        head.append(&ago_line(entry.at, "", &place));
        box_.append(&head);
        if !entry.text.is_empty() {
            box_.append(&said(&entry.text));
        }
        for shot in entry.mark.iter().flat_map(|m| &m.shots) {
            box_.append(&self.shot(shot));
        }
        box_
    }

    /// One thing shown, before and after, side by side, each read from the host as it's drawn.
    fn shot(self: &Rc<Self>, shot: &fp::Shot) -> gtk::Box {
        let box_ = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).build();
        if !shot.label.is_empty() {
            box_.append(&gtk::Label::builder().label(shot.label.as_str()).xalign(0.0).wrap(true).build());
        }
        let sides = gtk::Box::builder().spacing(12).homogeneous(true).build();
        for (side, path, missing) in [
            (say("fixes.before", &[]), &shot.before, say("fixes.not_there_before", &[])),
            (say("fixes.after", &[]), &shot.after, say("fixes.none", &[])),
        ] {
            let column = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
            column.append(&dim(&side));
            match path {
                None => {
                    let l = dim(&missing);
                    l.set_wrap(true);
                    column.append(&l);
                }
                Some(path) => column.append(&host_image(self.host().and_then(|h| h.client()), path)),
            }
            sides.append(&column);
        }
        box_.append(&sides);
        box_
    }

    /// What can be done with the one selected, by where it stands.
    fn sync_bar(&self) {
        let item = self.current();
        let s = self.state.borrow();
        let status = item.as_ref().map(|i| i.status.as_str());
        let writes = s.can_write && !s.busy;
        self.spinner.set_visible(s.busy);
        let replies = status == Some(fp::READY) && s.can_write && item.as_ref().is_some_and(FixItem::ours);
        self.reply.set_visible(replies);
        self.reply_btn.set_visible(replies);
        self.gap.set_visible(!replies);
        self.reply.set_sensitive(writes);
        self.reply_btn.set_sensitive(writes && !self.reply.text().trim().is_empty());
        // (each by where it stands; the bar shown if any is: their own visibility, not GTK's, which counts the bar's)
        let wants = [
            (&self.fix, s.can_write && status == Some(fp::OPEN)),
            (&self.merge, s.can_write && status == Some(fp::READY)),
            (&self.discard, s.can_write && status == Some(fp::READY)),
            (&self.reopen, s.can_write && status == Some(fp::REJECTED)),
            (&self.stop, s.can_write && status == Some(fp::WORKING) && item.as_ref().is_some_and(|i| i.here)),
        ];
        for (button, want) in &wants {
            button.set_visible(*want);
        }
        let any_button = wants.iter().any(|(_, want)| *want);
        for b in [&self.fix, &self.merge, &self.discard, &self.reopen, &self.stop] {
            b.set_sensitive(writes);
        }
        if let Some(item) = &item {
            match status {
                Some(fp::READY) => self.merge.set_tooltip_text(Some(&say("fixes.merge_tip", &[("number", (item.pr.as_ref().map_or(0, |p| p.number) as i64).into())]))),
                Some(fp::OPEN) => self.fix.set_tooltip_text(Some(&say("fixes.fix_tip", &[("key", item.key.as_str().into())]))),
                _ => {}
            }
        }
        let hint = item.as_ref().map(|i| fp::hint_for(i, s.can_write, s.repo.as_deref())).unwrap_or_default();
        self.hint.set_label(&hint);
        self.hint.set_visible(!hint.is_empty());
        // (nothing to say or do, as on a merged one: no empty bar)
        let shown = !hint.is_empty() || s.busy || replies || any_button;
        self.bar.set_visible(shown);
        self.rule.set_visible(shown);
    }

    fn confirm(self: &Rc<Self>, what: &'static str) {
        let Some(host) = self.host() else { return };
        let Some(item) = self.current() else { return };
        let number = (item.pr.as_ref().map_or(0, |p| p.number) as i64).into();
        let (heading, body, verb, destructive) = if what == "merge" {
            (say("fixes.merge_heading", &[("issue", item.github_location().into())]), say("fixes.merge_body", &[("number", number)]), say("fixes.merge", &[]), false)
        } else {
            (say("fixes.discard_heading", &[("issue", item.github_location().into())]), say("fixes.discard_body", &[("number", number)]), say("common.discard", &[]), true)
        };
        let dialog = adw::AlertDialog::builder().heading(heading).body(body).default_response("cancel").close_response("cancel").build();
        dialog.add_response("cancel", &say("common.cancel", &[]));
        dialog.add_response("go", &verb);
        dialog.set_response_appearance("go", if destructive { adw::ResponseAppearance::Destructive } else { adw::ResponseAppearance::Suggested });
        let me = Rc::downgrade(self);
        dialog.connect_response(None, move |_, response| {
            if response == "go"
                && let Some(me) = me.upgrade()
            {
                me.act(what);
            }
        });
        dialog.present(host.window().as_ref());
    }

    /// Something done to the one selected, on the host; then read again, and a moment later too (a round's first
    /// comment takes a few seconds).
    fn act(self: &Rc<Self>, what: &'static str) {
        let Some(item) = self.current() else { return };
        let text = (what == "reply").then(|| self.reply.text().trim().to_owned());
        if self.state.borrow().busy || text.as_deref() == Some("") || what == "reply" && !(item.status == fp::READY && item.ours()) {
            return;
        }
        let Some(host) = self.host() else { return };
        let Some(client) = host.client() else { return };
        self.state.borrow_mut().busy = true;
        self.sync_bar();
        let task = tokio::spawn(async move { Ok::<_, client_core::connection::Error>(client.fixes_do(what, &item, text.as_deref()).await) });
        let me = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let done: Result<(), String> = match task.await {
                Ok(Ok(done)) => done,
                Ok(Err(e)) => Err(e.to_string()),
                Err(e) => Err(e.to_string()),
            };
            let Some(me) = me.upgrade() else { return };
            me.state.borrow_mut().busy = false;
            match done {
                Err(why) => host.toast(adw::Toast::builder().title(glib::markup_escape_text(why.lines().next().unwrap_or_default())).timeout(10).build()),
                Ok(()) if what == "reply" => me.reply.set_text(""),
                Ok(()) => {}
            }
            me.sync_bar();
            me.refresh();
            if me.again.borrow().is_none() {
                let weak = Rc::downgrade(&me);
                let source = glib::timeout_add_seconds_local_once(6, move || {
                    if let Some(me) = weak.upgrade() {
                        me.again.take();
                        me.refresh();
                    }
                });
                me.again.replace(Some(source));
            }
        });
    }

    /// How many are waiting for you (ready for review), for its title.
    pub fn waiting(&self) -> usize {
        fp::waiting(&self.state.borrow().items)
    }
}

fn row(item: &FixItem) -> gtk::ListBoxRow {
    let box_ = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(4).margin_bottom(4).build();
    box_.append(
        &gtk::Label::builder()
            .label(item.title.as_str())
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
    meta.append(&pill(&item.status));
    let location = item.github_location();
    let before = if location.is_empty() { String::new() } else { format!("{location} · ") };
    let captures = item.captures();
    let after = if captures > 0 { say("fixes.captures", &[("n", (captures as i64).into())]) } else { String::new() };
    meta.append(&ago_line(item.updated, &before, &after));
    box_.append(&meta);
    let row = gtk::ListBoxRow::builder().child(&box_).build();
    // (what it goes by: issues on two repositories share numbers)
    row.set_widget_name(&item.key);
    row
}

fn link(label: &str, url: &str) -> gtk::Button {
    let button = gtk::Button::builder().label(label).tooltip_text(url).css_classes(["flat"]).valign(gtk::Align::Center).build();
    button.set_cursor_from_name(Some("pointer"));
    let url = url.to_owned();
    button.connect_clicked(move |b| {
        let window = b.root().and_downcast::<gtk::Window>();
        gtk::UriLauncher::new(&url).launch(window.as_ref(), gtk::gio::Cancellable::NONE, |_| {});
    });
    button
}

/// A place for an image, shown once read (a round's from the host; a note's capture from this machine).
fn image_slot(read: impl std::future::Future<Output = Option<Vec<u8>>> + Send + 'static, name: String, path: Option<String>) -> gtk::Box {
    let slot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).height_request(crate::widgets::px("fixes.image-slot")).build();
    slot.append(&adw::Spinner::builder().halign(gtk::Align::Center).valign(gtk::Align::Center).vexpand(true).build());
    let task = tokio::spawn(read);
    let weak = slot.downgrade();
    glib::spawn_future_local(async move {
        let data = task.await.ok().flatten();
        let Some(slot) = weak.upgrade() else { return };
        while let Some(child) = slot.first_child() {
            slot.remove(&child);
        }
        slot.set_size_request(-1, -1);
        let texture = data.as_ref().and_then(|d| gdk::Texture::from_bytes(&glib::Bytes::from(&d[..])).ok());
        match (texture, data) {
            (Some(texture), Some(data)) => {
                let picture = gtk::Picture::builder().paintable(&texture).can_shrink(true).content_fit(gtk::ContentFit::Contain).css_classes(["fix-shot"]).build();
                let shown = crate::lightbox::Shown { data: Arc::from(data), name, path };
                crate::lightbox::interactive(&picture, Rc::new(Vec::new), shown);
                slot.append(&picture);
            }
            _ => {
                let l = dim(&say("fixes.image_unreadable", &[]));
                l.set_wrap(true);
                slot.append(&l);
            }
        }
    });
    slot
}

/// A round's image, read from the host as its shot names it.
fn host_image(client: Option<client_core::connection::Client>, path: &str) -> gtk::Box {
    let at = path.to_owned();
    image_slot(async move { client?.fixes_shot(&at).await.ok() }, path.to_owned(), None)
}

/// A note kept on this machine: how it was resolved and its captures (gh can't upload them: they're only here).
fn note_card(note: &fp::LocalNote) -> gtk::Box {
    let box_ = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(8).css_classes(["fix-round"]).build();
    if let Some(resolution) = &note.resolution {
        let when = note.resolved_at.map(fp::day_and_time).unwrap_or_default();
        box_.append(&gtk::Label::builder().label(say("fixes.resolved_at", &[("when", when.into())])).xalign(0.0).css_classes(["heading"]).build());
        box_.append(&said(if resolution.is_empty() { "" } else { resolution }));
        if resolution.is_empty() {
            box_.append(&dim(&say("fixes.no_note", &[])));
        }
    }
    // (a capture with its marks drawn, if it has them: looked for as it's read, off the main loop)
    let names: Vec<std::path::PathBuf> = (1..=note.captures).map(|n| note.folder.join(format!("capture-{n}.png"))).collect();
    // (two to a line, as a fix's before and after are)
    for pair in names.chunks(2) {
        let line = gtk::Box::builder().spacing(12).homogeneous(true).build();
        for path in pair {
            let (at, shown) = (path.clone(), path.to_string_lossy().into_owned());
            let marked = at.with_file_name(at.file_stem().map(|s| format!("{}-marked.png", s.to_string_lossy())).unwrap_or_default());
            line.append(&image_slot(
                async move {
                    match tokio::fs::read(&marked).await {
                        Ok(data) => Some(data),
                        Err(_) => tokio::fs::read(at).await.ok(),
                    }
                },
                shown.clone(),
                Some(shown),
            ));
        }
        if pair.len() == 1 {
            line.append(&gtk::Box::new(gtk::Orientation::Horizontal, 0));
        }
        box_.append(&line);
    }
    box_
}
