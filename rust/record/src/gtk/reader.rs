//! A chat read in a tab (recordreader.Reader): its prose only (no tool calls), what you typed in a bubble at the
//! right, Claude's replies as Baude's chat draws Markdown, a background task's ending as one quiet line, where it was
//! compacted; followed live as it's written. A passage selected, Ctrl+Shift+C copies a citation link to it.

use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Duration,
};

use client_core::record::{
    store::OpenChat,
    transcripts::{Reader as Records, Said, citation_link},
};
use gtk::{gdk, gio, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

pub const WIDTH: i32 = 760;

pub struct Reader {
    pub root: gtk::Box,
    pub chat: RefCell<OpenChat>,
    column: gtk::Box,
    clamp: adw::Clamp,
    scroll: gtk::ScrolledWindow,
    records: RefCell<Records>,
    shown: Cell<usize>,
    /// The chat's messages' ids, by row, for a citation's link.
    ids: RefCell<Vec<(gtk::Widget, Option<String>, String)>>,
    at_end: Cell<bool>,
    pub copied: RefCell<Option<Box<dyn Fn(&str)>>>,
    /// A passage picked to bookmark (its right-click's Bookmark…: frontend_gtk::bookmarks), handed on with it.
    pub bookmark: RefCell<Option<Box<dyn Fn(&str)>>>,
    /// Its replies' names linked as Signal links them: only the chat shown's (Signal's the window's, one chat's at a
    /// time).
    pub linking: Cell<bool>,
}

impl Reader {
    pub fn new(chat: OpenChat, full_width: bool) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let column = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["zoomable"])
            .spacing(14)
            .margin_top(16)
            .margin_bottom(32)
            .margin_start(20)
            .margin_end(20)
            .build();
        let clamp = adw::Clamp::builder()
            .maximum_size(if full_width { i32::MAX / 2 } else { WIDTH })
            .child(&column)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();
        root.append(&scroll);
        let me = Rc::new(Self {
            root,
            chat: RefCell::new(chat),
            column,
            clamp,
            scroll,
            records: RefCell::new(Records::default()),
            shown: Cell::new(0),
            ids: RefCell::new(Vec::new()),
            at_end: Cell::new(true),
            copied: RefCell::new(None),
            bookmark: RefCell::new(None),
            linking: Cell::new(false),
        });
        me.read_on();
        let weak = Rc::downgrade(&me);
        me.scroll.vadjustment().connect_value_changed(move |adj| {
            if let Some(me) = weak.upgrade() {
                me.at_end
                    .set(adj.value() + adj.page_size() >= adj.upper() - 4.0);
            }
        });
        let weak = Rc::downgrade(&me);
        me.scroll.vadjustment().connect_upper_notify(move |adj| {
            if let Some(me) = weak.upgrade()
                && me.at_end.get()
            {
                adj.set_value(adj.upper() - adj.page_size());
            }
        });
        // (followed as it's written: its file read on from where it was, every second while the tab's there)
        let weak = Rc::downgrade(&me);
        glib::timeout_add_local(Duration::from_secs(1), move || match weak.upgrade() {
            Some(me) => {
                me.read_on();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, state| {
            let primary =
                state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
            if primary
                && state.contains(gdk::ModifierType::SHIFT_MASK)
                && (key == gdk::Key::C || key == gdk::Key::c)
                && let Some(me) = weak.upgrade()
            {
                me.copy_citation();
                return glib::Propagation::Stop;
            }
            // (⌘D / Ctrl+D: the passage selected bookmarked, as its right-click's Bookmark…, record-gpui's too)
            if primary
                && !state.contains(gdk::ModifierType::SHIFT_MASK)
                && (key == gdk::Key::d || key == gdk::Key::D)
                && let Some(me) = weak.upgrade()
                && let Some(passage) = me.selected()
            {
                if let Some(hand) = &*me.bookmark.borrow() {
                    hand(&passage);
                }
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        me.root.add_controller(keys);
        // (Bookmark… on a selected passage's right-click: kept on the open notebook's Bookmarks page)
        let actions = gio::SimpleActionGroup::new();
        let bookmark = gio::SimpleAction::new("bookmark", None);
        let weak = Rc::downgrade(&me);
        bookmark.connect_activate(move |_, _| {
            let Some(me) = weak.upgrade() else { return };
            match frontend_gtk::bookmarks::picked().or_else(|| me.selected()) {
                Some(passage) => {
                    if let Some(hand) = &*me.bookmark.borrow() {
                        hand(&passage);
                    }
                }
                None => {
                    if let Some(said) = &*me.copied.borrow() {
                        said(&client_core::copy::say("bookmarks.nothing_selected", &[]));
                    }
                }
            }
        });
        actions.add_action(&bookmark);
        me.root.insert_action_group("reader", Some(&actions));
        frontend_gtk::bookmarks::offer(&me.root, "reader.bookmark", || {});
        me
    }

    /// The passage selected in one of its messages, if there is one.
    fn selected(&self) -> Option<String> {
        let mut stack: Vec<gtk::Widget> = vec![self.column.clone().upcast()];
        while let Some(w) = stack.pop() {
            if let Some(label) = w.downcast_ref::<gtk::Label>()
                && let Some(passage) = frontend_gtk::bookmarks::label_selection(label)
            {
                return Some(passage);
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                stack.push(c);
            }
        }
        None
    }

    /// Every message drawn again (Signal's names linked as they're known now).
    pub fn redraw(&self) {
        let items = self.records.borrow().items.clone();
        // (nothing said yet: its status page left as it is)
        if items.is_empty() {
            return;
        }
        // (where it's scrolled to kept: drawn again in place, not sent back to its top)
        let adj = self.scroll.vadjustment();
        let (at, at_end) = (adj.value(), self.at_end.get());
        while let Some(c) = self.column.first_child() {
            self.column.remove(&c);
        }
        self.ids.borrow_mut().clear();
        for it in &items {
            self.add(it);
        }
        self.shown.set(items.len());
        if !at_end {
            self.at_end.set(false);
            glib::idle_add_local_once(move || adj.set_value(at));
        }
    }

    /// The chat's session (its transcript's name).
    pub fn session(&self) -> String {
        self.path().file_stem().and_then(|s| s.to_str()).unwrap_or_default().to_owned()
    }

    /// The message with this id scrolled to the top of the view (a citation followed), once it's laid out; none such:
    /// left where it is.
    pub fn show_message(self: &Rc<Self>, message: &str) {
        let weak = Rc::downgrade(self);
        let message = message.to_owned();
        let tries = Cell::new(0);
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(me) = weak.upgrade() else { return glib::ControlFlow::Break };
            tries.set(tries.get() + 1);
            let row = me.ids.borrow().iter().find(|(_, id, _)| id.as_deref() == Some(message.as_str())).map(|(w, ..)| w.clone());
            if let Some(row) = row
                && let Some(at) = row.compute_point(&me.clamp, &gtk::graphene::Point::zero())
                && row.height() > 0
            {
                me.at_end.set(false);
                me.scroll.vadjustment().set_value(f64::from(at.y()));
                return glib::ControlFlow::Break;
            }
            if tries.get() < 30 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
    }

    pub fn path(&self) -> PathBuf {
        PathBuf::from(&self.chat.borrow().path)
    }

    /// What's been written since: added.
    pub fn read_on(&self) {
        let path = self.path();
        let changed = self.records.borrow_mut().read_on(&path);
        if !changed {
            return;
        }
        let items = self.records.borrow().items.clone();
        // (a revert took back what was shown, or a message grew: drawn again from there)
        let mut keep = self.shown.get().min(items.len());
        if keep > 0 {
            keep -= 1; // (the last one may have grown)
        }
        let rows: Vec<gtk::Widget> = {
            let mut v = Vec::new();
            let mut child = self.column.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                v.push(c);
            }
            v
        };
        for row in rows.iter().skip(keep) {
            self.column.remove(row);
        }
        self.ids.borrow_mut().truncate(keep);
        for it in &items[keep..] {
            self.add(it);
        }
        self.shown.set(items.len());
        if items.is_empty() && self.column.first_child().is_none() {
            let empty = adw::StatusPage::builder().title("Nothing said yet").build();
            self.column.append(&empty);
        }
    }

    fn add(&self, it: &Said) {
        let row = gtk::Box::new(gtk::Orientation::Vertical, 4);
        match it {
            Said::Note { text, failed, .. } => {
                let line = gtk::Label::builder()
                    .label(text)
                    .xalign(0.0)
                    .wrap(true)
                    .selectable(true)
                    .build();
                line.add_css_class(if *failed { "error" } else { "dim-label" });
                row.add_css_class("reader-note");
                row.append(&line);
            }
            Said::Compact { text, summary, .. } => {
                let line = gtk::Label::builder()
                    .label(text)
                    .xalign(0.5)
                    .wrap(true)
                    .css_classes(["dim-label", "caption"])
                    .build();
                row.append(&line);
                if let Some(summary) = summary.as_deref().filter(|s| !s.is_empty()) {
                    let more = gtk::Expander::builder()
                        .label("Summary of the earlier conversation")
                        .child(&frontend_gtk::chat::markdown(summary))
                        .build();
                    row.append(&more);
                }
            }
            Said::Start { text, .. } => {
                row.add_css_class("reader-start");
                row.append(
                    &gtk::Label::builder()
                        .label("Started with")
                        .xalign(0.0)
                        .css_classes(["dim-label", "caption"])
                        .build(),
                );
                row.append(&frontend_gtk::chat::markdown(text));
            }
            Said::User { text, .. } => {
                let shown = if text.chars().count() < 1200 {
                    text.clone()
                } else {
                    text.chars().take(1200).collect::<String>() + "…"
                };
                let prose = frontend_gtk::chat::markdown(&shown);
                prose.add_css_class("prose");
                row.add_css_class("reader-user");
                row.set_halign(gtk::Align::End);
                row.append(&prose);
            }
            Said::Assistant { text, .. } => {
                // (its names linked as Signal links them, as Baude's chat does: B-48)
                let drawn = if self.linking.get() { frontend_gtk::side_panel::signal::linked(text) } else { text.clone() };
                let prose = frontend_gtk::chat::markdown(&drawn);
                prose.add_css_class("prose");
                row.add_css_class("reader-assistant");
                row.append(&prose);
            }
        }
        self.ids.borrow_mut().push((
            row.clone().upcast(),
            it.id().map(String::from),
            it.text().to_string(),
        ));
        self.column.append(&row);
    }

    /// A scene's citation (RECORD_POPUP=cite): the first reply's opening words selected, then cited as Ctrl+Shift+C
    /// does.
    pub fn scene_cite(&self) {
        let mut stack: Vec<gtk::Widget> = vec![self.column.clone().upcast()];
        let mut found = None;
        while let Some(w) = stack.pop() {
            if let Some(label) = w.downcast_ref::<gtk::Label>()
                && label.is_selectable()
                && label.text().chars().count() > 60
                && w.ancestor(gtk::Box::static_type()).is_some_and(|b| b.has_css_class("reader-assistant") || b.ancestor(gtk::Box::static_type()).is_some())
            {
                found = Some(label.clone());
                break;
            }
            let mut kids = Vec::new();
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                kids.push(c);
            }
            stack.extend(kids.into_iter().rev());
        }
        if let Some(label) = found {
            label.select_region(4, 40);
            self.copy_citation();
        }
    }

    /// The passage selected in a message, as a citation link on the clipboard.
    fn copy_citation(&self) {
        let ids = self.ids.borrow();
        for (row, id, text) in ids.iter() {
            let mut stack = vec![row.clone()];
            while let Some(w) = stack.pop() {
                if let Some(label) = w.downcast_ref::<gtk::Label>()
                    && let Some((a, b)) = label.selection_bounds()
                    && b > a
                {
                    let shown = label.text().to_string();
                    let chars: Vec<char> = shown.chars().collect();
                    let passage: String = chars[a as usize..b as usize].iter().collect();
                    let before_label: String = chars[..a as usize].iter().collect();
                    let before = text
                        .find(passage.trim())
                        .map(|at| text[..at].to_string())
                        .unwrap_or(before_label);
                    let session = self
                        .path()
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or_default()
                        .to_string();
                    let link = citation_link(
                        &session,
                        id.as_deref().unwrap_or(""),
                        &before,
                        passage.trim(),
                    );
                    self.root.clipboard().set_text(&link);
                    if let Some(said) = &*self.copied.borrow() {
                        said("Citation link copied");
                    }
                    return;
                }
                let mut child = w.first_child();
                while let Some(c) = child {
                    child = c.next_sibling();
                    stack.push(c);
                }
            }
        }
        if let Some(said) = &*self.copied.borrow() {
            said("Select a passage to cite first");
        }
    }

    pub fn set_full_width(&self, on: bool) {
        self.clamp
            .set_maximum_size(if on { i32::MAX / 2 } else { WIDTH });
    }
}
