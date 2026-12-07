//! The Subagents page (schema/ui/Subagents.panel.json): the open chat's subagents, newest first, each under the one
//! that started it; a finished one greyed, then folded into Finished; a row opening into its page, its own transcript
//! in the same inset cutout as the main chat (sidepanel's agent parts).

use std::{cell::RefCell, rc::Rc};

use adw::prelude::*;
use client_core::{
    copy::say,
    desktop::{ChatPart, ChatTranscript},
    side_panel::{
        rows::{Mark, Row, fold},
        work::describe,
    },
    state::HostItem,
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use super::{PanelPage, expand::Expand, lists};
use crate::{app::Shell, chat};

pub struct View {
    expand: Expand,
    folding: lists::Folding,
    scroll: gtk::ScrolledWindow,
    status: gtk::Box,
    title: gtk::Label,
    info: gtk::Label,
    back: gtk::Button,
    inside: gtk::Widget,
    transcript: gtk::Box,
    drawn: RefCell<(Option<(HostItem, String)>, Vec<ChatPart>)>,
    timer: Rc<RefCell<Option<glib::SourceId>>>,
}

impl View {
    pub fn new() -> Self {
        let folding = lists::Folding::new(&say("side_panel.no_subagents", &[]));
        let scroll = lists::scrolled(&folding.root);
        // its page: its row as its header (status, title, what it's done, back where the row's › is), its chat set
        // into the panel as the main chat is into the window
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let top = gtk::Box::builder()
            .spacing(6)
            .margin_start(15)
            .margin_end(12)
            .margin_top(6)
            .margin_bottom(6)
            .build();
        let status = lists::status_box(Mark::Running);
        let titles = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(2)
            .hexpand(true)
            .valign(gtk::Align::Center)
            .margin_start(6)
            .build();
        let title = gtk::Label::builder()
            .xalign(0.)
            .ellipsize(gtk::pango::EllipsizeMode::End)
            .css_classes(["heading"])
            .build();
        let info = gtk::Label::builder()
            .xalign(0.)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .css_classes(["dim-label", "caption"])
            .build();
        titles.append(&title);
        titles.append(&info);
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text(say("side_panel.all_subagents", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        top.append(&status);
        top.append(&titles);
        top.append(&back);
        detail.append(&top);
        let transcript = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(8)
            .margin_start(12)
            .margin_end(12)
            .margin_top(12)
            .margin_bottom(12)
            .css_classes(["zoomable"])
            .build();
        let holder = gtk::ScrolledWindow::builder()
            .child(
                &gtk::Viewport::builder()
                    .child(&transcript)
                    .vscroll_policy(gtk::ScrollablePolicy::Natural)
                    .build(),
            )
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .build();
        // (no gap of its own on the main chat's side: the main chat's is the one between them)
        let inside = crate::app::inside(&holder, false);
        inside.set_margin_start(0);
        inside.set_margin_top(6);
        detail.append(&inside);
        let expand = Expand::new(&scroll, &detail);
        Self {
            expand,
            folding,
            scroll,
            status,
            title,
            info,
            back,
            inside,
            transcript,
            drawn: RefCell::default(),
            timer: Rc::default(),
        }
    }

    /// Whether a subagent of the open chat is running.
    pub fn running(&self, shell: &Rc<Shell>) -> bool {
        lists::with(shell, |chat, listing, _| chat.work.running(listing).0 > 0).unwrap_or(false)
    }

    fn row(&self, row: &Row, passing: Vec<bool>) -> adw::ActionRow {
        let widget = adw::ActionRow::builder()
            .title(&row.title)
            .subtitle(&row.line)
            .use_markup(false)
            .activatable(true)
            .title_lines(1)
            .subtitle_lines(1)
            .name(&row.id)
            .build();
        widget.add_prefix(&lists::status_box(row.mark));
        if row.depth > 0 {
            widget.add_prefix(&lists::tree_indent(row.depth, passing));
            widget.add_css_class("nested-agent");
        }
        widget.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
        if row.finished() {
            widget.add_css_class("finished-row");
        }
        widget
    }

    fn fill(&self, list: &gtk::ListBox, rows: &[Row]) {
        lists::clear(list);
        let lines = lists::lines_for(rows);
        for (row, passing) in rows.iter().zip(lines) {
            list.append(&self.row(row, passing));
        }
    }
}

/// The subagent shown, for its chat (None: the list).
fn show(shell: &Rc<Shell>, id: Option<String>) {
    lists::with(shell, |chat, _, _| chat.agent_shown = id);
    shell.panel.refresh(shell);
}

impl PanelPage for View {
    fn root(&self) -> gtk::Widget {
        self.expand.root()
    }

    fn connect(&self, shell: &Rc<Shell>) {
        for list in [&self.folding.live, &self.folding.done] {
            let weak = Rc::downgrade(shell);
            let expand = self.expand.clone();
            list.connect_row_activated(move |_, row| {
                if let Some(shell) = weak.upgrade() {
                    expand.from_row(row.upcast_ref());
                    show(&shell, Some(row.widget_name().to_string()));
                }
            });
        }
        let weak = Rc::downgrade(shell);
        self.back.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                show(&shell, None);
            }
        });
        let weak = Rc::downgrade(shell);
        self.folding.header.arrow.connect_clicked(move |_| {
            if let Some(shell) = weak.upgrade() {
                lists::with(&shell, |chat, _, _| {
                    chat.agents_finished = !chat.agents_finished
                });
                shell.panel.refresh(&shell);
            }
        });
    }

    fn refresh(&self, shell: &Rc<Shell>) {
        let now = lists::now();
        let drawn = lists::with(shell, |chat, listing, item| {
            let rows = chat.work.agent_rows(listing);
            chat.agents_clock.see(&rows, now);
            for id in lists::scene_values(shell, "age:") {
                if lists::scene_ask(shell, chat, &format!("age:{id}")) {
                    chat.agents_clock
                        .age(id, client_core::side_panel::rows::FINISHED * 2);
                }
            }
            if lists::scene_ask(shell, chat, "finished") {
                chat.agents_finished = true;
            }
            for id in lists::scene_values(shell, "open:") {
                if rows.iter().any(|r| r.id == id)
                    && lists::scene_ask(shell, chat, &format!("open:{id}"))
                {
                    chat.agent_shown = Some(id.to_owned());
                }
            }
            let folded = fold(rows, &chat.agents_clock, now);
            let detail = chat.agent_shown.clone().map(|id| {
                let task = chat.work.agent(&id).cloned().unwrap_or_default();
                let status = chat.work.status(&task, listing).to_owned();
                let transcript = chat.subagents.transcript(&id, Some(&task.task_id));
                (
                    (item.clone(), id),
                    task.description
                        .clone()
                        .filter(|d| !d.is_empty())
                        .unwrap_or_else(|| say("side_panel.subagent", &[])),
                    describe(&task, &status),
                    Mark::of(&status),
                    ChatTranscript::read(&transcript).parts,
                )
            });
            (folded, chat.agents_finished, detail)
        });
        let Some((folded, open, detail)) = drawn else {
            self.fill(&self.folding.live, &[]);
            self.fill(&self.folding.done, &[]);
            self.folding.show(0, 0, false);
            self.expand.show_list(false);
            return;
        };
        lists::refold_at(shell, folded.due, &self.timer);
        if shell.changed("agents", (&folded.live, &folded.done, open)) {
            self.fill(&self.folding.live, &folded.live);
            self.fill(&self.folding.done, &folded.done);
            self.folding
                .show(folded.live.len(), folded.done.len(), open);
        }
        match detail {
            Some((key, title, info, mark, parts)) => {
                let key_name = key.1.clone();
                self.title.set_text(&title);
                self.info.set_text(&info);
                self.info.set_visible(!info.is_empty());
                lists::set_status(&self.status, mark);
                let mut drawn = self.drawn.borrow_mut();
                let same = drawn.0.as_ref() == Some(&key);
                let keep = if same {
                    drawn
                        .1
                        .iter()
                        .zip(&parts)
                        .take_while(|(a, b)| a == b)
                        .count()
                } else {
                    0
                };
                if !same || keep != drawn.1.len() || keep != parts.len() {
                    let mut child = self.transcript.first_child();
                    let mut n = 0;
                    while let Some(widget) = child {
                        child = widget.next_sibling();
                        if n >= keep {
                            self.transcript.remove(&widget);
                        }
                        n += 1;
                    }
                    for part in &parts[keep..] {
                        self.transcript.append(&chat::render(part));
                    }
                    *drawn = (Some(key), parts);
                }
                self.expand.set_origin(&key_name);
                self.expand.show_page(&self.inside);
            }
            None => {
                self.expand.show_list(true);
                *self.drawn.borrow_mut() = (None, Vec::new());
            }
        }
        let _ = &self.scroll;
    }
}
