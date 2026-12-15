//! A page of notes in a tab (diaryeditor.DiaryEditor): its title (the page's own name, retyped to rename it; Home's
//! isn't), and its text, one box formatted as it's typed as Baude's message boxes are (frontend_gtk::page_box): nothing
//! moves as it's clicked; [[links]] opened with ⌘-click (a page made if there's none yet). Saved as it's typed.

use std::{cell::RefCell, rc::Rc};

use client_core::{
    markdown_page::LinkTo,
    record::{
        HOME,
        pages::{self, short_page},
    },
};
use frontend_gtk::page_box::{MARGIN, PageBox};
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
}

pub struct Editor {
    pub root: gtk::Box,
    pub title: gtk::Entry,
    pub page_box: Rc<PageBox>,
    pub clamp: libadwaita::ClampScrollable,
    pub page: RefCell<String>,
    host: Rc<dyn Pages>,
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
        // (⌘F in the page: its find bar over the text)
        root.append(&page_box.find_bar());
        root.append(&scroll);
        let me = Rc::new(Self {
            root,
            title,
            page_box,
            clamp,
            page: RefCell::new(page.into()),
            host,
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
        // (Alt+Up / Alt+Down on a heading: it and all under it swapped with its sibling, as Org's M-up and M-down)
        if (key == gdk::Key::Up || key == gdk::Key::Down)
            && state.contains(gdk::ModifierType::ALT_MASK)
        {
            let text = buf
                .text(&buf.start_iter(), &buf.end_iter(), true)
                .to_string();
            let lines: Vec<&str> = text.split('\n').collect();
            let at = buf.iter_at_mark(&buf.get_insert()).line() as usize;
            if pages::heading_levels(&lines).get(at).copied().unwrap_or(0) > 0
                && let Some((new, from, to, moved)) =
                    pages::swap_with_sibling(&lines, at, if key == gdk::Key::Up { -1 } else { 1 })
            {
                let mut out: Vec<String> = lines[..from].iter().map(|s| s.to_string()).collect();
                out.extend(new);
                out.extend(lines[to..].iter().map(|s| s.to_string()));
                buf.set_text(&out.join("\n"));
                if let Some(it) = buf.iter_at_line(moved as i32) {
                    buf.place_cursor(&it);
                }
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
        self.clamp
            .set_maximum_size(if on { i32::MAX / 2 } else { WIDTH });
        if let Some(column) = self.root.first_child().and_downcast::<libadwaita::Clamp>() {
            column.set_maximum_size(if on { i32::MAX / 2 } else { WIDTH });
        }
    }

    pub fn text(&self) -> String {
        let buf = self.page_box.view.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), true)
            .to_string()
    }
}

