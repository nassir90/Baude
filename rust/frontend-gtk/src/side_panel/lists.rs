//! What the Subagents, Processes, Side questions and Artifacts pages share: each chat's background work read from what
//! its host relays (client_core::side_panel::work), kept per chat while another's shown (sidepanel's "state kept per
//! page"), its subagents' files fetched as they change, and the rows' pieces (status mark, tree lines, Finished).

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    rc::Rc,
    time::Instant,
};

use adw::prelude::*;
use client_core::{
    copy::say,
    side_panel::{
        rows::{Clock, Mark, Row, tree_lines},
        side_questions::ChatQuestions,
        work::{self, Subagents, Work},
    },
    state::HostItem,
    wire::types::Session,
};
use gtk::glib;
use gtk4 as gtk;
use libadwaita as adw;

use crate::{app::Shell, widgets::px};

/// One chat's background work and what its pages keep for it.
#[derive(Default)]
pub struct ChatWork {
    pub work: Work,
    pub subagents: Subagents,
    fetching: bool,
    pub agents_clock: Clock,
    pub procs_clock: Clock,
    /// The subagent shown on its page (its Agent call's id).
    pub agent_shown: Option<String>,
    pub agents_finished: bool,
    pub procs_finished: bool,
    /// The processes open under their lines, and the one filling the page.
    pub procs_open: HashSet<String>,
    pub proc_shown: Option<String>,
    /// Each process's output's tail, as last read.
    pub outputs: HashMap<String, String>,
    pub questions: ChatQuestions,
    /// The scenes' asks acted on already.
    pub scened: HashSet<String>,
}

thread_local! {
    static CHATS: RefCell<HashMap<HostItem, ChatWork>> = RefCell::default();
}

/// f given the open chat's work (read up to what's come of it), its listing and its key; None with no chat open.
pub fn with<R>(
    shell: &Rc<Shell>,
    f: impl FnOnce(&mut ChatWork, Option<&Session>, &HostItem) -> R,
) -> Option<R> {
    let item = shell.view.borrow().selected_chat.clone()?;
    let listing = shell.current_chat();
    let fetch = CHATS.with(|chats| {
        let mut chats = chats.borrow_mut();
        let chat = chats.entry(item.clone()).or_default();
        shell.network.read(|app| {
            if let Some(transcript) = app
                .hosts
                .remotes
                .get(&item.host)
                .and_then(|r| r.transcripts.get(&item.id))
            {
                chat.work.update(transcript);
            }
        });
        // (its subagents' files fetched again as the newest of them changes)
        let stamp = listing
            .as_ref()
            .and_then(|l| l.subagents.as_ref())
            .map(|n| n.to_string());
        let fetch = stamp.is_some()
            && stamp.as_deref() != Some("0")
            && stamp != chat.subagents.stamp
            && !chat.fetching;
        if fetch {
            chat.fetching = true;
            chat.subagents.stamp = stamp;
        }
        fetch.then(|| chat.subagents.have())
    });
    if let Some(have) = fetch {
        fetch_subagents(shell, item.clone(), have);
    }
    CHATS.with(|chats| {
        let mut chats = chats.borrow_mut();
        let chat = chats.get_mut(&item)?;
        Some(f(chat, listing.as_ref(), &item))
    })
}

/// f given chat's work, if it's kept.
pub fn with_chat<R>(item: &HostItem, f: impl FnOnce(&mut ChatWork) -> R) -> Option<R> {
    CHATS.with(|chats| chats.borrow_mut().get_mut(item).map(f))
}

fn fetch_subagents(shell: &Rc<Shell>, item: HostItem, have: serde_json::Value) {
    let Some(client) = shell.network.client(&item.host) else {
        with_chat(&item, |chat| chat.fetching = false);
        return;
    };
    let id = item.id.clone();
    let task = tokio::spawn(async move { work::fetch_subagents(&client, &id, have).await });
    let weak = Rc::downgrade(shell);
    glib::spawn_future_local(async move {
        let result = task.await;
        with_chat(&item, |chat| {
            chat.fetching = false;
            if let Ok(Ok(replies)) = result {
                for reply in &replies {
                    chat.subagents.take(reply);
                }
                let files = std::mem::take(&mut chat.subagents);
                chat.work.take_subagents(&files);
                chat.subagents = files;
            }
        });
        if let Some(shell) = weak.upgrade() {
            shell.panel.refresh(&shell);
        }
    });
}

/// Whether the scenes asked ask of the pages (--scene) and it's not been acted on in this chat yet: marked done.
pub fn scene_ask(shell: &Shell, chat: &mut ChatWork, ask: &str) -> bool {
    shell.scene.iter().any(|s| s == ask) && chat.scened.insert(ask.to_owned())
}

/// The values of the scenes' asks that start with prefix (open:, age:…).
pub fn scene_values<'a>(shell: &'a Shell, prefix: &str) -> Vec<&'a str> {
    shell
        .scene
        .iter()
        .filter_map(|s| s.strip_prefix(prefix))
        .collect()
}

// ------------------------------------------------------------------------------------------------- row pieces --

/// A row's status mark in its fixed 16px slot (toolcards.StatusSlot): a spinner while it runs, ✓, grey ✕ or red ✕.
pub fn status_slot(mark: Mark) -> gtk::Widget {
    let slot = match mark.icon() {
        None => adw::Spinner::new().upcast::<gtk::Widget>(),
        Some(name) => {
            let image = gtk::Image::from_icon_name(name);
            image.add_css_class(mark.css());
            image.upcast()
        }
    };
    slot.set_size_request(16, 16);
    slot.set_halign(gtk::Align::Center);
    slot.set_valign(gtk::Align::Center);
    slot
}

/// A box the slot's put in (a row keeps it, its mark swapped: StatusSlot.set_state).
pub fn status_box(mark: Mark) -> gtk::Box {
    let holder = gtk::Box::builder().valign(gtk::Align::Center).build();
    holder.append(&status_slot(mark));
    holder
}

pub fn set_status(holder: &gtk::Box, mark: Mark) {
    while let Some(child) = holder.first_child() {
        holder.remove(&child);
    }
    holder.append(&status_slot(mark));
}

/// How far in a nested row is per level (TreeList.INDENT).
pub fn indent() -> i32 {
    let n = px("rows.indent");
    if n > 0 { n } else { 18 }
}

/// A nested row's indent, its tree lines drawn in it (TreeList's lines: down from under each starter's mark, a corner
/// across to the row): passing: whether a line goes on past this row, at each level.
pub fn tree_indent(depth: usize, passing: Vec<bool>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder()
        .width_request(depth as i32 * indent() - 6)
        .valign(gtk::Align::Fill)
        .can_target(false)
        .build();
    area.set_draw_func(move |area, cr, width, height| {
        let color = area.color();
        cr.set_source_rgba(
            color.red() as f64,
            color.green() as f64,
            color.blue() as f64,
            color.alpha() as f64 * 0.3,
        );
        cr.set_line_width(1.);
        let step = indent() as f64;
        let mid = height as f64 / 2.;
        for level in 1..=depth {
            let x = (level - 1) as f64 * step + 8.5;
            let on = passing.get(level - 1).copied().unwrap_or(false);
            if level < depth {
                if on {
                    cr.move_to(x, 0.);
                    cr.line_to(x, height as f64);
                }
            } else {
                cr.move_to(x, 0.);
                cr.line_to(x, if on { height as f64 } else { mid });
                cr.move_to(x, mid + 0.5);
                cr.line_to(width as f64 + 8., mid + 0.5);
            }
        }
        let _ = cr.stroke();
    });
    area
}

/// The tree lines for rows, each row's.
pub fn lines_for(rows: &[Row]) -> Vec<Vec<bool>> {
    tree_lines(rows)
}

/// A list of rows (boxed, as the side panel's are), with its empty line, edge to edge with an opened page's square
/// (none at its start, INSIDE_GAP at its end).
pub fn list(placeholder: Option<&str>) -> gtk::ListBox {
    let list = gtk::ListBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .css_classes(["boxed-list"])
        .build();
    if let Some(text) = placeholder {
        list.set_placeholder(Some(&super::widgets::empty(text)));
    }
    list
}

/// Finished's header (markdownview.group_header, as the sidebar's groups and the Inbox's Dismissed): its name, and an
/// arrow just right of it that folds it, shown while the pointer's near or while it's folded.
pub struct FinishedHeader {
    pub root: gtk::Box,
    pub arrow: gtk::Button,
}

impl FinishedHeader {
    fn new() -> Self {
        let root = gtk::Box::builder()
            .spacing(2)
            .css_classes(["sidebar-header"])
            .build();
        let name = gtk::Label::builder()
            .label(say("meta.finished", &[]))
            .xalign(0.)
            .css_classes(["sidebar-folder"])
            .build();
        let arrow = gtk::Button::builder()
            .valign(gtk::Align::Center)
            .css_classes(["flat", "folder-arrow"])
            .build();
        root.append(&name);
        root.append(&arrow);
        root.append(&gtk::Box::builder().hexpand(true).build());
        let near = gtk::EventControllerMotion::new();
        let (a, b) = (root.clone(), root.clone());
        near.connect_enter(move |_, _, _| a.add_css_class("hover"));
        near.connect_leave(move |_| b.remove_css_class("hover"));
        root.add_controller(near);
        let header = Self { root, arrow };
        header.set_collapsed(true);
        header
    }

    fn set_collapsed(&self, on: bool) {
        self.arrow.set_icon_name(if on {
            "pan-end-symbolic"
        } else {
            "pan-down-symbolic"
        });
        self.arrow.set_tooltip_text(Some(&say(
            if on {
                "common.expand"
            } else {
                "common.collapse"
            },
            &[],
        )));
        if on {
            self.arrow.add_css_class("collapsed");
        } else {
            self.arrow.remove_css_class("collapsed");
        }
    }
}

/// The page's lists: live, then Finished's header and its list (shown once it has rows; its list while it's open).
pub struct Folding {
    pub root: gtk::Box,
    pub live: gtk::ListBox,
    pub header: FinishedHeader,
    pub done: gtk::ListBox,
}

impl Folding {
    pub fn new(placeholder: &str) -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
        let live = list(Some(placeholder));
        let header = FinishedHeader::new();
        let done = list(None);
        for list in [&live, &done] {
            list.set_margin_end(px("gap.inside"));
        }
        root.append(&live);
        root.append(&header.root);
        root.append(&done);
        Self {
            root,
            live,
            header,
            done,
        }
    }

    /// Shown as it is: n_live and n_done rows, Finished open or not.
    pub fn show(&self, n_live: usize, n_done: usize, open: bool) {
        self.header.root.set_visible(n_done > 0);
        self.header.set_collapsed(!open);
        self.done.set_visible(n_done > 0 && open);
        self.live.set_visible(n_live > 0 || n_done == 0);
    }
}

/// A page's scroller (sidepanel._scrolled): child 10px in, at its natural height.
pub fn scrolled(child: &impl IsA<gtk::Widget>) -> gtk::ScrolledWindow {
    super::widgets::scrolled(child)
}

/// Every row taken out of list.
pub fn clear(list: &gtk::ListBox) {
    super::widgets::clear(list)
}

/// When the next row folds into Finished, a redraw then.
pub fn refold_at(
    shell: &Rc<Shell>,
    due: Option<std::time::Duration>,
    armed: &Rc<RefCell<Option<glib::SourceId>>>,
) {
    if let Some(source) = armed.borrow_mut().take() {
        source.remove();
    }
    let Some(due) = due else { return };
    let weak = Rc::downgrade(shell);
    let slot = Rc::clone(armed);
    let id = glib::timeout_add_local_once(due + std::time::Duration::from_secs(1), move || {
        slot.borrow_mut().take();
        if let Some(shell) = weak.upgrade() {
            shell.panel.refresh(&shell);
        }
    });
    *armed.borrow_mut() = Some(id);
}

/// Now, for the rows' clocks.
pub fn now() -> Instant {
    Instant::now()
}

/// The open chat's subagents and processes running, said as the status bar says them ("Running: 1 process ·
/// 1 subagent", update_tasks_indicator), and its tooltip; None while none is.
pub fn running_said(shell: &Rc<Shell>) -> Option<(String, String)> {
    with(shell, |chat, listing, _| {
        let (agents, procs) = chat.work.running(listing);
        if agents + procs == 0 {
            return None;
        }
        let mut parts = Vec::new();
        if procs > 0 {
            parts.push(say("status_bar.processes", &[("n", (procs as u64).into())]));
        }
        if agents > 0 {
            parts.push(say(
                "status_bar.subagents",
                &[("n", (agents as u64).into())],
            ));
        }
        let said = say("status_bar.running", &[("tasks", parts.join(" · ").into())]);
        let mut tip = vec![said.clone()];
        tip.extend(chat.work.running_names(listing));
        tip.push(say("status_bar.open_panel", &[]));
        Some((said, tip.join("\n")))
    })
    .flatten()
}
