//! The Processes page (schema/ui/Processes.panel.json): the open chat's background processes, newest first, as tall
//! and wide as Subagents' rows; each its status, what it is (Claude's words, else its command's first line as code),
//! stop while it runs, and its command and output's tail opening under its line or filling the page (sidepanel's
//! process parts, toolcards.ProcessRow). A finished one greys, then folds into Finished.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    side_panel::{
        rows::{FINISHED, Mark, Row, fold},
        work,
    },
    state::HostItem,
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, code, expand::Expand, lists};
use crate::{app::Shell, chat, widgets::px};

/// A process's row, kept while its process is listed (its revealer's state with it).
struct ProcRow {
    row: gtk::ListBoxRow,
    head: adw::ActionRow,
    status: gtk::Box,
    stop: gtk::Button,
    toggle: gtk::Button,
    full: gtk::Button,
    reveal: gtk::Revealer,
    body: gtk::Box,
    drawn: RefCell<(String, String)>,
}

pub struct View {
    expand: Expand,
    folding: lists::Folding,
    rows: RefCell<HashMap<String, Rc<ProcRow>>>,
    status: gtk::Box,
    title: gtk::Label,
    info: gtk::Label,
    stop: gtk::Button,
    back: gtk::Button,
    holder: gtk::Box,
    page_body: gtk::Box,
    page_drawn: RefCell<(Option<(HostItem, String)>, String, String)>,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
    shell: RefCell<std::rc::Weak<Shell>>,
    polling: Cell<bool>,
}

fn title_label(label: &gtk::Label, text: &str, code: bool) {
    if code {
        label.set_text(text);
        label.set_attributes(Some(&code::shell_attrs(text)));
    } else {
        label.set_attributes(None);
        label.set_text(text);
    }
}

impl View {
    pub fn new() -> Self {
        let folding = lists::Folding::new(&say("side_panel.no_processes", &[]));
        let scroll = lists::scrolled(&folding.root);
        // its page: its row as its header (status, what it is, how it stands, stop while it runs, back where the row's
        // square is), its command and output under it on the panel's own background
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        // (the frame's detail header, as a process's row has it: its title not bold, stop before back, its right
        // edge the list's)
        let header = super::widgets::detail_header(client_core::side_panel::BackTo::Processes);
        let (status, title, info, back) = (
            header.status.clone(),
            header.title.clone(),
            header.info.clone(),
            header.back.clone(),
        );
        lists::set_status(&status, Mark::Running);
        title.remove_css_class("heading");
        back.add_css_class("side-question-full");
        header.root.set_margin_end(15 + px("gap.inside"));
        let stop = gtk::Button::builder()
            .icon_name("media-playback-stop-symbolic")
            .tooltip_text(say("side_panel.stop_process", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        header
            .root
            .insert_child_after(&stop, back.prev_sibling().as_ref());
        let top = header.root;
        detail.append(&top);
        let page_body = body_box();
        let page_scroll = gtk::ScrolledWindow::builder()
            .child(&page_body)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .margin_end(px("gap.inside"))
            .build();
        let holder = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .vexpand(true)
            .margin_top(6)
            .build();
        holder.append(&page_scroll);
        detail.append(&holder);
        Self {
            expand: Expand::new(&scroll, &detail),
            folding,
            rows: RefCell::default(),
            status,
            title,
            info,
            stop,
            back,
            holder,
            page_body,
            page_drawn: RefCell::default(),
            timer: Rc::default(),
            shell: RefCell::default(),
            polling: Cell::new(false),
        }
    }

    /// A process's row, made the first time it's listed.
    fn proc_row(&self, id: &str) -> Rc<ProcRow> {
        if let Some(row) = self.rows.borrow().get(id) {
            return Rc::clone(row);
        }
        let head = adw::ActionRow::builder()
            .title_lines(1)
            .subtitle_lines(1)
            .activatable(false)
            .use_markup(true)
            .build();
        let status = lists::status_box(Mark::Running);
        head.add_prefix(&status);
        let stop = gtk::Button::builder()
            .icon_name("media-playback-stop-symbolic")
            .tooltip_text(say("side_panel.stop_process", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let toggle = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        let full = gtk::Button::builder()
            .icon_name("window-maximize-symbolic")
            .tooltip_text(say("side_panel.open_process", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "side-question-full"])
            .build();
        for w in [&stop, &toggle, &full] {
            head.add_suffix(w);
        }
        let header = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .css_classes(["process-header"])
            .build();
        header.append(&head);
        let rows = gtk::Box::new(gtk::Orientation::Vertical, 0);
        rows.append(&header);
        let body = body_box();
        let reveal = gtk::Revealer::builder()
            .transition_type(gtk::RevealerTransitionType::SlideDown)
            .child(&body)
            .css_classes(["process-body"])
            .build();
        rows.append(&reveal);
        let row = gtk::ListBoxRow::builder()
            .activatable(false)
            .child(&rows)
            .name(id)
            .css_classes(["process-row"])
            .build();
        let made = Rc::new(ProcRow {
            row,
            head,
            status,
            stop,
            toggle,
            full,
            reveal,
            body,
            drawn: RefCell::default(),
        });
        self.hook(id, &made);
        self.rows
            .borrow_mut()
            .insert(id.to_owned(), Rc::clone(&made));
        made
    }

    fn hook(&self, id: &str, row: &Rc<ProcRow>) {
        let shell = self.shell.borrow().clone();
        let id = id.to_owned();
        let toggled = {
            let (shell, id) = (shell.clone(), id.clone());
            move || {
                if let Some(shell) = shell.upgrade() {
                    lists::with(&shell, |chat, _, _| {
                        if !chat.procs_open.remove(&id) {
                            chat.procs_open.insert(id.clone());
                        }
                    });
                    shell.panel.refresh(&shell);
                }
            }
        };
        let toggle = toggled.clone();
        row.toggle.connect_clicked(move |_| toggle());
        // (a click on the line, not its buttons: opened or closed under it)
        let click = gtk::GestureClick::new();
        let head = row.head.clone();
        head.set_cursor_from_name(Some("pointer"));
        click.connect_released(move |_, n, x, y| {
            if n != 1 {
                return;
            }
            let hit = head.pick(x, y, gtk::PickFlags::DEFAULT);
            if hit.is_none_or(|w| {
                !w.is::<gtk::Button>() && w.ancestor(gtk::Button::static_type()).is_none()
            }) {
                toggled();
            }
        });
        row.head.add_controller(click);
        let (s, i) = (shell.clone(), id.clone());
        let expand = self.expand.clone();
        let widget = row.row.clone();
        row.full.connect_clicked(move |_| {
            if let Some(shell) = s.upgrade() {
                expand.from_row(widget.upcast_ref());
                lists::with(&shell, |chat, _, _| chat.proc_shown = Some(i.clone()));
                shell.panel.refresh(&shell);
            }
        });
        let (s, i) = (shell, id);
        row.stop.connect_clicked(move |_| {
            if let Some(shell) = s.upgrade() {
                stop(&shell, &i);
            }
        });
    }

    fn draw_row(&self, row: &Row, open: bool, command: &str, output: &str) -> Rc<ProcRow> {
        let made = self.proc_row(&row.id);
        let title = if row.code {
            format!("<tt>{}</tt>", glib::markup_escape_text(&row.title))
        } else {
            glib::markup_escape_text(&row.title).to_string()
        };
        made.head.set_title(&title);
        made.head.set_subtitle(&glib::markup_escape_text(&row.line));
        if let Some(label) = title_of(&made.head) {
            title_label(&label, &row.title, row.code);
        }
        lists::set_status(&made.status, row.mark);
        made.stop.set_visible(row.mark == Mark::Running);
        made.toggle.set_icon_name(if open {
            "list-remove-symbolic"
        } else {
            "pan-down-symbolic"
        });
        made.toggle.set_tooltip_text(Some(&say(
            if open {
                "side_panel.hide_output"
            } else {
                "side_panel.show_output"
            },
            &[],
        )));
        made.reveal.set_reveal_child(open);
        if row.finished() {
            made.row.add_css_class("finished-row");
        } else {
            made.row.remove_css_class("finished-row");
        }
        let mut drawn = made.drawn.borrow_mut();
        if drawn.0 != command || drawn.1 != output {
            fill_body(&made.body, command, output);
            *drawn = (command.to_owned(), output.to_owned());
        }
        Rc::clone(&made)
    }

    fn fill(&self, list: &gtk::ListBox, rows: &[(Row, bool, String, String)]) {
        let wanted: Vec<Rc<ProcRow>> = rows
            .iter()
            .map(|(row, open, command, output)| self.draw_row(row, *open, command, output))
            .collect();
        // (rows kept, not made again: their revealers keep where they're at)
        let mut i = 0;
        while let Some(child) = list.row_at_index(i) {
            if wanted.iter().any(|w| &w.row == &child) {
                i += 1;
            } else {
                list.remove(&child);
            }
        }
        for (n, made) in wanted.iter().enumerate() {
            if list.row_at_index(n as i32).as_ref() != Some(&made.row) {
                if let Some(parent) = made.row.parent().and_downcast::<gtk::ListBox>() {
                    parent.remove(&made.row);
                }
                list.insert(&made.row, n as i32);
            }
        }
    }

    /// Their output read again each second while it runs and the page is seen (poll_output).
    fn poll(&self, shell: &Rc<Shell>) {
        if self.polling.replace(true) {
            return;
        }
        let weak = Rc::downgrade(shell);
        glib::timeout_add_local(Duration::from_secs(1), move || {
            let Some(shell) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if shell.panel.root.is_visible()
                && shell.panel.page() == client_core::side_panel::Page::Processes
            {
                read_outputs(&shell, false);
            }
            glib::ControlFlow::Continue
        });
    }
}

fn title_of(row: &adw::ActionRow) -> Option<gtk::Label> {
    let mut stack = vec![row.clone().upcast::<gtk::Widget>()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>()
            && label.has_css_class("title")
        {
            return Some(label.clone());
        }
        let mut child = w.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            stack.push(c);
        }
    }
    None
}

fn body_box() -> gtk::Box {
    gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .spacing(8)
        .margin_start(12)
        .margin_end(12)
        .margin_top(12)
        .margin_bottom(12)
        .css_classes(["zoomable"])
        .build()
}

/// Its command (highlighted as the shell's) over its output's tail.
fn fill_body(body: &gtk::Box, command: &str, output: &str) {
    while let Some(child) = body.first_child() {
        body.remove(&child);
    }
    if !command.is_empty() {
        body.append(&chat::code_block("bash", command));
    }
    let text = if output.is_empty() {
        say("side_panel.no_output_yet", &[])
    } else {
        output.to_owned()
    };
    body.append(&chat::code_block("output", &text));
}

/// A process asked to stop (stop_task), said in the chat's note.
fn stop(shell: &Rc<Shell>, task_id: &str) {
    let Some(item) = shell.view.borrow().selected_chat.clone() else {
        return;
    };
    let Some(client) = shell.network.client(&item.host) else {
        return;
    };
    let (id, tid) = (item.id.clone(), task_id.to_owned());
    tokio::spawn(async move { work::stop_task(&client, &id, &tid).await });
}

/// What a chat's agent runs in the background, as its host lists it (its session's commands): the list Rotate Anyway's
/// dialog shows, drawn as this page's rows (running, its command as code, how long ago it started), each with its Stop
/// where the host takes control (client given), gone once clicked (BaudeInternal#616).
pub fn running_rows(
    commands: &[client_core::wire::types::Command],
    session: &str,
    client: Option<client_core::connection::Client>,
) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    for command in commands {
        let what = command.what.clone().unwrap_or_default();
        let row = adw::ActionRow::builder()
            .title(glib::markup_escape_text(&what).as_str())
            .title_lines(1)
            .subtitle_lines(1)
            .activatable(false)
            .build();
        if let Some(since) = command.since.as_ref().and_then(serde_json::Number::as_f64) {
            row.set_subtitle(&glib::markup_escape_text(&client_core::side_panel::signal::ago(since)));
        }
        if let Some(label) = title_of(&row) {
            label.add_css_class("monospace");
            title_label(&label, &what, true);
        }
        row.add_prefix(&lists::status_box(Mark::Running));
        if let Some(client) = client.clone()
            && !command.id.is_empty()
        {
            let stop = gtk::Button::builder()
                .icon_name("media-playback-stop-symbolic")
                .tooltip_text(say("side_panel.stop_process", &[]))
                .valign(gtk::Align::Center)
                .css_classes(["flat"])
                .build();
            let (id, tid) = (session.to_owned(), command.id.clone());
            stop.connect_clicked(move |stop| {
                stop.set_visible(false);
                let (client, id, tid) = (client.clone(), id.clone(), tid.clone());
                tokio::spawn(async move { work::stop_task(&client, &id, &tid).await });
            });
            row.add_suffix(&stop);
        }
        list.append(&row);
    }
    list
}

/// The output of the open chat's processes read again: those running (and every one, all).
fn read_outputs(shell: &Rc<Shell>, all: bool) {
    let Some(asks) = lists::with(shell, |chat, listing, item| {
        let asks: Vec<(String, String)> = chat
            .work
            .tasks
            .iter()
            .filter(|t| !t.is_agent())
            .filter(|t| {
                all || chat.work.status(t, listing) == "running"
                    || !chat.outputs.contains_key(&t.task_id)
            })
            .filter_map(|t| Some((t.task_id.clone(), t.output_file.clone()?)))
            .collect();
        // (asked once: not again till it's answered, however often it's drawn meanwhile)
        for (tid, _) in &asks {
            chat.outputs.entry(tid.clone()).or_default();
        }
        (asks, item.clone())
    }) else {
        return;
    };
    let (asks, item) = asks;
    if asks.is_empty() {
        return;
    }
    let client = shell.network.client(&item.host);
    let session = item.id.clone();
    let task = tokio::spawn(async move {
        let mut out = Vec::new();
        for (tid, path) in asks {
            out.push((
                tid,
                work::output_tail(client.as_ref(), &session, &path).await,
            ));
        }
        out
    });
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let Ok(tails) = task.await else { return };
        let changed = lists::with_chat(&item, |chat| {
            let mut changed = false;
            for (tid, text) in tails {
                if chat.outputs.get(&tid) != Some(&text) {
                    chat.outputs.insert(tid, text);
                    changed = true;
                }
            }
            changed
        });
        if changed == Some(true)
            && let Some(shell) = weak.upgrade()
        {
            shell.panel.refresh(&shell);
        }
    });
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.expand.root()
    }

    fn repaint(&self, shell: &Rc<Shell>) {
        // (the commands' colours light or dark as the theme is now: repaint_commands)
        self.refresh(shell);
    }

    fn connect(&self, shell: &Rc<Shell>) {
        *self.shell.borrow_mut() = Rc::downgrade(shell);
        let weak = Rc::downgrade(shell);
        self.back.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                lists::with(&shell, |chat, _, _| chat.proc_shown = None);
                shell.panel.refresh(&shell);
            }
        });
        let weak = Rc::downgrade(shell);
        self.stop.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade()
                && let Some(Some(id)) = lists::with(&shell, |chat, _, _| chat.proc_shown.clone())
            {
                stop(&shell, &id);
            }
        });
        let weak = Rc::downgrade(shell);
        self.folding.header.arrow.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                lists::with(&shell, |chat, _, _| {
                    chat.procs_finished = !chat.procs_finished
                });
                shell.panel.refresh(&shell);
            }
        });
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        self.poll(shell);
        let now = lists::now();
        let mut unread = false;
        let drawn = lists::with(shell, |chat, listing, item| {
            let rows = chat.work.process_rows(listing);
            chat.procs_clock.see(&rows, now);
            for id in lists::scene_values(shell, "age:") {
                if rows.iter().any(|r| r.id == id)
                    && lists::scene_ask(shell, chat, &format!("age:{id}"))
                {
                    chat.procs_clock.age(id, FINISHED * 2);
                }
            }
            if lists::scene_ask(shell, chat, "finished") {
                chat.procs_finished = true;
            }
            for id in lists::scene_values(shell, "open:") {
                if rows.iter().any(|r| r.id == id)
                    && lists::scene_ask(shell, chat, &format!("open:{id}"))
                {
                    chat.procs_open.insert(id.to_owned());
                }
            }
            for id in lists::scene_values(shell, "full:") {
                if rows.iter().any(|r| r.id == id)
                    && lists::scene_ask(shell, chat, &format!("full:{id}"))
                {
                    chat.proc_shown = Some(id.to_owned());
                }
            }
            unread = rows.iter().any(|r| !chat.outputs.contains_key(&r.id));
            let folded = fold(rows, &chat.procs_clock, now);
            let full = |row: Row| {
                let task = chat.work.task(&row.id).cloned().unwrap_or_default();
                let command = chat.work.command(&task);
                let output = chat.outputs.get(&row.id).cloned().unwrap_or_default();
                let open =
                    chat.procs_open.contains(&row.id) && chat.proc_shown.as_ref() != Some(&row.id);
                (row, open, command, output)
            };
            let shown = chat.proc_shown.clone().and_then(|id| {
                let row = folded
                    .live
                    .iter()
                    .chain(&folded.done)
                    .find(|r| r.id == id)?
                    .clone();
                Some(((item.clone(), id), full(row)))
            });
            let live: Vec<_> = folded.live.into_iter().map(&full).collect();
            let done: Vec<_> = folded.done.into_iter().map(&full).collect();
            (live, done, folded.due, chat.procs_finished, shown)
        });
        let Some((live, done, due, open, shown)) = drawn else {
            self.fill(&self.folding.live, &[]);
            self.fill(&self.folding.done, &[]);
            self.folding.show(0, 0, false);
            self.expand.show_list(false);
            return;
        };
        if unread {
            read_outputs(shell, false);
        }
        lists::refold_at(shell, due, &self.timer);
        self.fill(&self.folding.live, &live);
        self.fill(&self.folding.done, &done);
        self.folding.show(live.len(), done.len(), open);
        match shown {
            Some((key, (row, _, command, output))) => {
                title_label(&self.title, &row.title, row.code);
                self.info.set_text(&row.line);
                self.info.set_visible(!row.line.is_empty());
                lists::set_status(&self.status, row.mark);
                self.stop.set_visible(row.mark == Mark::Running);
                let mut drawn = self.page_drawn.borrow_mut();
                if drawn.0.as_ref() != Some(&key) || drawn.1 != command || drawn.2 != output {
                    fill_body(&self.page_body, &command, &output);
                    *drawn = (Some(key.clone()), command, output);
                }
                self.expand.set_origin(&key.1);
                self.expand.show_page(&self.holder);
            }
            None => self.expand.show_list(true),
        }
    }
}
