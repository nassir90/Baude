//! A page of notes in a tab (diaryeditor.DiaryEditor): its title (the page's own name, retyped to rename it; Home's
//! isn't), and its text, one box formatted as it's typed as Baude's message boxes are (frontend_gtk::page_box): nothing
//! moves as it's clicked; [[links]] opened with ⌘-click (a page made if there's none yet). Saved as it's typed.
//! While edits wait on the page (Meta's, kept by the notebook's host), it's shown as Baude's page editor shows an
//! agent's changes (frontend_gtk::page_editor's review, its review bar's Accept and Reject) till they're decided.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::{
    markdown_page::{LinkTo, Tracked},
    ref_search::RefItem,
    record::{
        HOME,
        pages::{self, short_page},
    },
    review::Bar,
    wire::types as wire,
};
use frontend_gtk::{
    page_box::{MARGIN, PageBox},
    page_editor::PageEditor,
    review_bar::ReviewBar,
};
use gtk::{gdk, glib, pango, prelude::*};
use gtk4 as gtk;

/// What a page asks of its window.
pub trait Pages {
    /// The open notebook's page names.
    fn page_names(&self) -> Vec<String>;
    /// A page's text changed: kept, saved in a moment.
    fn write(&self, page: &str, text: &str);
    /// A [[link]] followed: the page opened (made if there's none).
    fn follow(&self, page: &str);
    /// The page renamed from its title: the names moved, or why not.
    fn rename(&self, page: &str, to: &str) -> Result<String, String>;
    /// An address followed.
    fn open_uri(&self, uri: &str);
    /// A citation link followed (⌘⇧C's baude-chat:): its chat opened at the message it cites.
    fn open_citation(&self, url: &str);
    /// Edits waiting on the page decided (accepted: their new text written in the page already, before: its text as
    /// it was): told its host once what's written has reached it.
    fn decide(&self, page: &str, ids: Vec<String>, accept: bool, before: &str);
    /// What @ lists on a page (B-52): every host's chats and the names the chat read's folder has; the host first.
    fn at_space(&self) -> (Vec<RefItem>, String) {
        Default::default()
    }
    /// The open notebook's pages and what's on them (+'s list: P277-1).
    fn page_texts(&self) -> std::collections::BTreeMap<String, String> {
        Default::default()
    }
    /// #'s list: the chat read's folder's GitHub issues and pull requests for what's typed after the #; None while
    /// they're being asked for (then: called once they're in).
    fn issues(&self, _query: &str, _then: Rc<dyn Fn()>) -> Option<Vec<RefItem>> {
        Some(Vec::new())
    }
}

/// A page as the names' lists' host (frontend_gtk::palette, Baude's chat box's own): @ names, + the notebook's
/// pages (links from this page), # the folder's GitHub issues and pull requests.
struct PageAt(std::rc::Weak<Editor>);

impl frontend_gtk::palette::AtHost for PageAt {
    fn space(&self) -> (Vec<RefItem>, String) {
        self.0.upgrade().map(|e| e.host.at_space()).unwrap_or_default()
    }
    fn marks(&self) -> &'static str {
        "@+#"
    }
    fn pages(&self, query: &str) -> Vec<RefItem> {
        let Some(e) = self.0.upgrade() else { return Vec::new() };
        let page = e.page.borrow().clone();
        client_core::ref_search::page_items(&e.host.page_texts(), &page, query)
    }
    fn issues(&self, query: &str, then: Rc<dyn Fn()>) -> Option<Vec<RefItem>> {
        self.0.upgrade()?.host.issues(query, then)
    }
}

pub struct Editor {
    pub root: gtk::Box,
    pub title: gtk::Entry,
    pub page_box: Rc<PageBox>,
    pub clamp: libadwaita::ClampScrollable,
    pub page: RefCell<String>,
    host: Rc<dyn Pages>,
    /// The one box ("box"), or the edits waiting on the page to decide ("review").
    body: gtk::Stack,
    review: Rc<PageEditor>,
    bar: RefCell<Option<Rc<ReviewBar>>>,
    /// The host's edits waiting on the notebook's pages; this page's as tracked changes, their ids, the one shown.
    edits: RefCell<Vec<wire::Edit>>,
    tracked: RefCell<Tracked>,
    ids: RefCell<Vec<String>>,
    current: Cell<usize>,
    /// Those whose passage isn't on the page any more: said over it, to reject.
    gone: RefCell<Vec<String>>,
    gone_row: gtk::Box,
    gone_label: gtk::Label,
    /// A name's card shown at a point of the page, as the pointer there shows it (RECORD_CARD's scene).
    card_at: RefCell<Option<Rc<dyn Fn(&str, f64, f64) -> bool>>>,
}

const WIDTH: i32 = 820;

impl Editor {
    pub fn new(host: Rc<dyn Pages>, page: &str, text: &str, full_width: bool) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let head = gtk::Box::builder()
            .spacing(4)
            .margin_start(MARGIN)
            .margin_end(MARGIN)
            .margin_top(8)
            .margin_bottom(2)
            .build();
        let title = gtk::Entry::builder()
            .has_frame(false)
            .hexpand(true)
            .css_classes(["diary-title"])
            .build();
        head.append(&title);
        let page_box = PageBox::new();
        let clamp = libadwaita::ClampScrollable::builder()
            .maximum_size(if full_width { i32::MAX / 2 } else { WIDTH })
            .child(&page_box.view)
            .build();
        let scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();
        // (the title over the text, both in the column)
        let column = libadwaita::Clamp::builder()
            .maximum_size(if full_width { i32::MAX / 2 } else { WIDTH })
            .child(&head)
            .build();
        root.append(&column);
        let gone_row = gtk::Box::builder()
            .spacing(8)
            .margin_start(MARGIN)
            .margin_end(MARGIN)
            .margin_bottom(4)
            .visible(false)
            .build();
        let gone_label = gtk::Label::builder().xalign(0.).hexpand(true).wrap(true).css_classes(["caption", "dim-label"]).build();
        let reject_gone = gtk::Button::builder()
            .label(client_core::copy::say("bot_memory.reject", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat"])
            .build();
        gone_row.append(&gone_label);
        gone_row.append(&reject_gone);
        root.append(&gone_row);
        let body = gtk::Stack::builder().vexpand(true).build();
        // (⌘F in the page: its find bar over the text)
        let boxed = gtk::Box::new(gtk::Orientation::Vertical, 0);
        boxed.append(&page_box.find_bar());
        boxed.append(&scroll);
        body.add_named(&boxed, Some("box"));
        let review = PageEditor::new();
        review.set_full_width(full_width);
        let reviewing = gtk::Box::new(gtk::Orientation::Vertical, 0);
        review.root.set_vexpand(true);
        reviewing.append(&review.root);
        body.add_named(&reviewing, Some("review"));
        body.set_visible_child_name("box");
        root.append(&body);
        let me = Rc::new(Self {
            root,
            title,
            page_box,
            clamp,
            page: RefCell::new(page.into()),
            host,
            body,
            review: Rc::clone(&review),
            bar: RefCell::default(),
            edits: RefCell::default(),
            tracked: RefCell::default(),
            ids: RefCell::default(),
            current: Cell::new(0),
            gone: RefCell::default(),
            gone_row,
            gone_label,
            card_at: RefCell::default(),
        });
        let weak = Rc::downgrade(&me);
        reject_gone.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                let ids = std::mem::take(&mut *me.gone.borrow_mut());
                me.edits.borrow_mut().retain(|e| !ids.contains(&e.id));
                me.gone_row.set_visible(false);
                let page = me.page.borrow().clone();
                let text = me.text();
                me.host.decide(&page, ids, false, &text);
            }
        });
        // (the review's bar: ↑ ↓ through the edits, Accept and Reject (held: all of them))
        let (step, decide) = (Rc::downgrade(&me), Rc::downgrade(&me));
        let bar = ReviewBar::new(
            move |delta| {
                if let Some(me) = step.upgrade() {
                    me.step(delta);
                }
            },
            move |accept, all| {
                if let Some(me) = decide.upgrade() {
                    me.decide(accept, all);
                }
            },
        );
        reviewing.append(&bar.root);
        *me.bar.borrow_mut() = Some(bar);
        let weak = Rc::downgrade(&me);
        review.connect_typed(move |kept| {
            if let Some(me) = weak.upgrade() {
                client_core::docs::set_kept(&mut me.tracked.borrow_mut(), &kept);
                me.host.write(&me.page.borrow(), &kept);
            }
        });
        let weak = Rc::downgrade(&me);
        review.connect_link(move |to| {
            if let Some(me) = weak.upgrade() {
                me.follow(to);
            }
        });
        me.load(text);
        let weak = Rc::downgrade(&me);
        me.page_box.connect_typed(move |text| {
            if let Some(me) = weak.upgrade() {
                me.host.write(&me.page.borrow(), &text);
            }
        });
        let weak = Rc::downgrade(&me);
        me.page_box.connect_link(move |to| {
            if let Some(me) = weak.upgrade() {
                me.follow(to);
            }
        });
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, state| {
            weak.upgrade()
                .map_or(glib::Propagation::Proceed, |me| me.key(key, state))
        });
        me.page_box.view.add_controller(keys);
        // (the title: Enter or leaving it renames; Escape puts the name back)
        let weak = Rc::downgrade(&me);
        me.title.connect_activate(move |_| {
            if let Some(me) = weak.upgrade() {
                me.rename();
                me.page_box.view.grab_focus();
            }
        });
        let leave = gtk::EventControllerFocus::new();
        let weak = Rc::downgrade(&me);
        leave.connect_leave(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(me) = weak.upgrade() {
                    me.rename();
                }
            });
        });
        me.title.add_controller(leave);
        let title_keys = gtk::EventControllerKey::new();
        title_keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        title_keys.connect_key_pressed(move |_, key, _, state| {
            let Some(me) = weak.upgrade() else {
                return glib::Propagation::Proceed;
            };
            if key == gdk::Key::Escape
                && !state.intersects(
                    gdk::ModifierType::CONTROL_MASK
                        | gdk::ModifierType::SHIFT_MASK
                        | gdk::ModifierType::ALT_MASK,
                )
            {
                me.title.set_text(short_page(&me.page.borrow()));
                me.page_box.view.grab_focus();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Down {
                me.page_box.view.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        me.title.add_controller(title_keys);
        // (@, + and # lists over the page, and a name's card under the pointer: Baude's own (B-52, P277-1))
        let at: Rc<dyn frontend_gtk::palette::AtHost> = Rc::new(PageAt(Rc::downgrade(&me)));
        frontend_gtk::palette::attach_list(&me.page_box.view, Rc::clone(&at));
        *me.card_at.borrow_mut() = Some(frontend_gtk::palette::attach_name_cards(&me.page_box.view, at));
        me
    }

    /// Its page's text, the caret at the start.
    pub fn load(&self, text: &str) {
        self.page_box.set_text(text);
        let buf = self.page_box.view.buffer();
        buf.place_cursor(&buf.start_iter());
        let page = self.page.borrow().clone();
        self.title.set_text(short_page(&page));
        self.title
            .set_tooltip_text(page.contains(':').then_some(page.as_str()));
        self.title.set_editable(page != HOME);
        self.title.set_can_focus(page != HOME);
    }

    /// Its page's text changed elsewhere (a link renamed, a Bot's write): put in, the caret kept.
    pub fn reload(&self, text: &str) {
        self.page_box.set_text(text);
        if self.reviewing() && self.tracked.borrow().kept != text {
            self.draw_edits(text, true);
        }
    }

    /// Whether edits waiting on the page are what's shown.
    fn reviewing(&self) -> bool {
        self.body.visible_child_name().as_deref() == Some("review")
    }

    /// The host's edits waiting on the notebook's pages: this page's shown as tracked changes to decide (drawn again
    /// only if they or the page's text changed), or the one box again once there are none.
    pub fn show_edits(&self, edits: &[wire::Edit]) {
        *self.edits.borrow_mut() = edits.to_vec();
        let text = self.text();
        self.draw_edits(&text, false);
    }

    fn draw_edits(&self, text: &str, force: bool) {
        let page = self.page.borrow().clone();
        let client_core::record::meta::PageEdits { tracked, ids, gone } =
            client_core::record::meta::page_edits(text, &page, &self.edits.borrow());
        self.gone_label.set_label(&client_core::copy::say("record_meta.edits_gone", &[("count", gone.len().to_string().into())]));
        self.gone_row.set_visible(!gone.is_empty());
        *self.gone.borrow_mut() = gone;
        if !force && self.reviewing() == !ids.is_empty() && *self.ids.borrow() == ids && *self.tracked.borrow() == tracked {
            return;
        }
        if ids.is_empty() {
            let was = self.reviewing();
            *self.tracked.borrow_mut() = tracked;
            self.ids.borrow_mut().clear();
            if was {
                self.page_box.set_text(text);
                self.body.set_visible_child_name("box");
            }
            return;
        }
        let n = ids.len();
        self.current.set(self.current.get().min(n - 1));
        self.review.load(&tracked, Some(self.current.get()));
        *self.tracked.borrow_mut() = tracked;
        *self.ids.borrow_mut() = ids;
        self.body.set_visible_child_name("review");
        self.draw_bar();
    }

    fn draw_bar(&self) {
        let n = self.ids.borrow().len();
        if let Some(bar) = self.bar.borrow().as_ref() {
            bar.update(Bar::new(n, self.current.get(), None, true));
        }
    }

    /// ↑ or ↓: the edit before or after the one highlighted.
    fn step(&self, delta: i32) {
        let n = self.ids.borrow().len();
        let mut bar = Bar::new(n, self.current.get(), None, true);
        bar.step(delta);
        self.current.set(bar.index);
        self.review.select(Some(bar.index), true);
        self.draw_bar();
    }

    /// Accept or Reject: the edit highlighted (all: every one on the page) decided; accepted, its new text written in
    /// the page; then its host told.
    fn decide(&self, accept: bool, all: bool) {
        let n = self.ids.borrow().len();
        if n == 0 {
            return;
        }
        let picked: Vec<usize> = if all { (0..n).collect() } else { vec![self.current.get().min(n - 1)] };
        let mut decided = Vec::new();
        let before = self.tracked.borrow().kept.clone();
        {
            let mut tracked = self.tracked.borrow_mut();
            let mut ids = self.ids.borrow_mut();
            for i in picked.into_iter().rev() {
                tracked.decide(i, accept);
                decided.push(ids.remove(i));
            }
            for (n, p) in tracked.proposals.iter_mut().enumerate() {
                p.id = n as u64;
            }
        }
        self.edits.borrow_mut().retain(|e| !decided.contains(&e.id));
        let page = self.page.borrow().clone();
        let kept = self.tracked.borrow().kept.clone();
        if accept {
            self.host.write(&page, &kept);
        }
        self.host.decide(&page, decided, accept, &before);
        self.draw_edits(&kept, true);
    }

    /// A link ⌘-clicked: a [[page]] of this notebook opened (made if there's none); [text](Other.md) the page it names;
    /// an address in the browser.
    fn follow(&self, to: LinkTo) {
        match to {
            LinkTo::Page(target) => {
                let to = pages::page_target(&self.page.borrow(), &target, &self.host.page_names());
                self.host.follow(&to);
            }
            LinkTo::Uri(link) if !link.contains("://") && link.to_lowercase().ends_with(".md") => {
                // (a page of this notebook, as the docs' pages link to each other)
                let folder = self
                    .page
                    .borrow()
                    .rsplit_once(':')
                    .map(|(a, _)| a.replace(':', "/"))
                    .unwrap_or_default();
                let name = link[..link.len() - 3].replace("%20", " ");
                let joined = if folder.is_empty() { name } else { format!("{folder}/{name}") };
                self.host.follow(&pages::resolve_page(&joined, &self.host.page_names()));
            }
            // (a citation: its chat opened at the passage (recordwindow.open_citation), never a page of its name)
            LinkTo::Uri(uri) if uri.starts_with(client_core::record::transcripts::CITE_SCHEME) => self.host.open_citation(&uri),
            LinkTo::Uri(uri) => self.host.open_uri(&uri),
            LinkTo::Ref(_) => {}
        }
    }

    fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let buf = self.page_box.view.buffer();
        let plain = !state.intersects(
            gdk::ModifierType::SHIFT_MASK
                | gdk::ModifierType::CONTROL_MASK
                | gdk::ModifierType::ALT_MASK
                | gdk::ModifierType::META_MASK,
        );
        // (Alt and an arrow, Shift too: Org mode's heading and list keys (B-45), as Record GPUI's)
        let alt_only = state.contains(gdk::ModifierType::ALT_MASK)
            && !state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
        if alt_only {
            use client_core::record::pages::OrgKey;
            let org = match key {
                gdk::Key::Up => Some(OrgKey::Up),
                gdk::Key::Down => Some(OrgKey::Down),
                gdk::Key::Left => Some(OrgKey::Left),
                gdk::Key::Right => Some(OrgKey::Right),
                _ => None,
            };
            if let Some(org) = org
                && self.page_box.org_key(org, state.contains(gdk::ModifierType::SHIFT_MASK))
            {
                return glib::Propagation::Stop;
            }
        }
        // (Up on the first line: into the title, at the letter nearest straight above the caret)
        if key == gdk::Key::Up && plain && self.title.is_editable() {
            let ins = buf.iter_at_mark(&buf.get_insert());
            let mut probe = ins;
            if !self.page_box.view.backward_display_line(&mut probe) || probe.offset() == ins.offset() {
                let x = self.page_box.view.cursor_locations(Some(&ins)).0.x() as f64;
                self.title.grab_focus();
                let at = self.title_offset_at(x);
                self.title.set_position(at);
                return glib::Propagation::Stop;
            }
        }
        glib::Propagation::Proceed
    }

    /// The title's character nearest x (the view's coordinates).
    fn title_offset_at(&self, x: f64) -> i32 {
        let Some(point) = self
            .page_box
            .view
            .compute_point(&self.title, &gtk::graphene::Point::new(x as f32, 0.0))
        else {
            return -1;
        };
        let tx = point.x() as f64;
        let layout = self.title.create_pango_layout(Some(&self.title.text()));
        let (inside, index, trailing) = layout.xy_to_index((tx * pango::SCALE as f64) as i32, 0);
        let text = self.title.text();
        if !inside && tx > layout.pixel_size().0 as f64 {
            return -1;
        }
        let chars = text[..(index as usize).min(text.len())].chars().count() as i32;
        chars + trailing
    }

    /// The title retyped: the page renamed (its name back if it can't be).
    fn rename(&self) {
        let page = self.page.borrow().clone();
        if page == HOME {
            return;
        }
        let typed = self.title.text().trim().to_string();
        let own = short_page(&page);
        if typed.is_empty() || typed == own {
            self.title.set_text(own);
            return;
        }
        let to = match page.rsplit_once(':') {
            Some((parent, _)) => format!("{parent}:{typed}"),
            None => typed,
        };
        match self.host.rename(&page, &to) {
            Ok(new) => {
                *self.page.borrow_mut() = new.clone();
                self.title.set_text(short_page(&new));
            }
            Err(_) => self.title.set_text(own),
        }
    }

    /// The title selected, to retype it (a page's Rename…).
    pub fn retitle(&self) {
        self.title.grab_focus();
        self.title.select_region(0, -1);
    }

    pub fn set_full_width(&self, on: bool) {
        self.review.set_full_width(on);
        self.clamp
            .set_maximum_size(if on { i32::MAX / 2 } else { WIDTH });
        if let Some(column) = self.root.first_child().and_downcast::<libadwaita::Clamp>() {
            column.set_maximum_size(if on { i32::MAX / 2 } else { WIDTH });
        }
    }

    /// written at the page's end, on a line of its own, the caret after it and the page's box focused (To notes:
    /// B-100); saved as typing is.
    /// Typed at the page's end, a character at a time as the keyboard types (RECORD_TYPE's scene: the lists come up
    /// as they do for a hand).
    pub fn type_at_end(&self, typed: &str) {
        let buffer = self.page_box.view.buffer();
        buffer.place_cursor(&buffer.end_iter());
        self.page_box.view.grab_focus();
        for c in typed.chars() {
            buffer.insert_interactive_at_cursor(&c.to_string(), true);
        }
    }

    /// The card of a name, where the pointer over its first @name in the page would show it (RECORD_CARD's scene).
    pub fn show_card(&self, name: &str) -> bool {
        let view = &self.page_box.view;
        let buffer = view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        let Some(byte) = text.find(&client_core::ref_search::mention_text(name)) else { return false };
        let rect = view.iter_location(&buffer.iter_at_offset(text[..byte].chars().count() as i32 + 2));
        let (x, y) = view.buffer_to_window_coords(gtk::TextWindowType::Widget, rect.x(), rect.y() + rect.height() / 2);
        self.card_at.borrow().as_ref().is_some_and(|show| show(name, x as f64, y as f64))
    }

    pub fn write_at_end(&self, written: &str) -> bool {
        // (not while edits wait on the page: its box isn't what's shown, nor what's kept)
        if self.reviewing() {
            return false;
        }
        let buffer = self.page_box.view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true);
        let line = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        let mut end = buffer.end_iter();
        buffer.begin_user_action();
        buffer.insert(&mut end, &format!("{line}{written}"));
        buffer.end_user_action();
        buffer.place_cursor(&buffer.end_iter());
        self.page_box.view.grab_focus();
        self.page_box.view.scroll_mark_onscreen(&buffer.get_insert());
        true
    }

    pub fn text(&self) -> String {
        if self.reviewing() {
            return self.tracked.borrow().kept.clone();
        }
        let buf = self.page_box.view.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), true)
            .to_string()
    }
}

