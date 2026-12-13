//! Text to read in ☰ → Docker's and ☰ → Kubernetes' views (codeview.CodeView, as they use it): an object's JSON or
//! YAML, coloured as its language is, or a log as it comes; monospace, selectable, wrapped or not, with a find bar
//! (Ctrl+F in it, or its tab's Find).

use std::{cell::RefCell, rc::Rc};

use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use client_core::copy::say;

/// A link in the text: where it is (its line, column and length, in chars) and what it opens.
pub struct Link<T> {
    pub line: i32,
    pub column: i32,
    pub length: i32,
    pub target: T,
}

type Links = Rc<RefCell<Vec<(i32, i32, Rc<dyn Fn()>)>>>;

pub struct CodeView {
    pub root: gtk::Box,
    /// The links' char ranges and what each opens.
    links: Links,
    pub scroll: gtk::ScrolledWindow,
    pub view: gtk::TextView,
    pub buffer: gtk::TextBuffer,
    search_bar: gtk::SearchBar,
    search: gtk::SearchEntry,
}

impl CodeView {
    pub fn new() -> Self {
        let buffer = gtk::TextBuffer::new(None);
        buffer.create_tag(Some("found"), &[("background", &"rgba(246, 211, 45, 0.45)")]);
        let view = gtk::TextView::builder()
            .buffer(&buffer)
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .left_margin(10)
            .right_margin(10)
            .top_margin(6)
            .bottom_margin(6)
            .css_classes(["resource-code"])
            .build();
        let scroll = gtk::ScrolledWindow::builder().child(&view).vexpand(true).hexpand(true).build();
        let search = gtk::SearchEntry::builder().placeholder_text(say("code_view.find_tip", &[])).width_chars(28).build();
        let search_bar = gtk::SearchBar::builder().child(&search).show_close_button(true).build();
        search_bar.connect_entry(&search);
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).vexpand(true).hexpand(true).build();
        root.append(&search_bar);
        root.append(&scroll);
        buffer.create_tag(Some("link"), &[("underline", &gtk::pango::Underline::Single)]);
        let links: Links = Rc::new(RefCell::new(Vec::new()));
        let click = gtk::GestureClick::new();
        let (l, v) = (Rc::clone(&links), view.clone());
        click.connect_released(move |g, _, x, y| {
            let (bx, by) = v.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let Some(at) = v.iter_at_location(bx, by) else { return };
            // (a drag that selected text isn't a click on a link)
            if v.buffer().has_selection() {
                return;
            }
            let offset = at.offset();
            let hit = l.borrow().iter().find(|(a, z, _)| (*a..*z).contains(&offset)).map(|(_, _, f)| Rc::clone(f));
            if let Some(open) = hit {
                g.set_state(gtk::EventSequenceState::Claimed);
                open();
            }
        });
        view.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let (l, v) = (Rc::clone(&links), view.clone());
        motion.connect_motion(move |_, x, y| {
            let (bx, by) = v.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            let over = v.iter_at_location(bx, by).is_some_and(|at| l.borrow().iter().any(|(a, z, _)| (*a..*z).contains(&at.offset())));
            v.set_cursor_from_name(Some(if over { "pointer" } else { "text" }));
        });
        view.add_controller(motion);
        let code = Self { root, links, scroll, view, buffer, search_bar, search };
        let (buffer, view) = (code.buffer.clone(), code.view.clone());
        code.search.connect_search_changed(move |e| find(&buffer, &view, &e.text(), true));
        let (buffer, view) = (code.buffer.clone(), code.view.clone());
        code.search.connect_activate(move |e| next(&buffer, &view, &e.text()));
        let bar = code.search_bar.clone();
        let keys = gtk::EventControllerKey::new();
        keys.connect_key_pressed(move |_, key, _, state| {
            if key == gdk::Key::f && state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK) {
                bar.set_search_mode(true);
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        code.view.add_controller(keys);
        code
    }

    /// The names in the text that are other objects, underlined; a click on one opens it.
    pub fn set_links<T: Clone + 'static>(&self, links: Vec<Link<T>>, open: Rc<dyn Fn(T)>) {
        let mut ranges = Vec::new();
        for link in links {
            let Some(line) = self.buffer.iter_at_line(link.line) else { continue };
            let start = line.offset() + link.column;
            let end = start + link.length;
            let (a, z) = (self.buffer.iter_at_offset(start), self.buffer.iter_at_offset(end));
            self.buffer.apply_tag_by_name("link", &a, &z);
            let (open, target) = (Rc::clone(&open), link.target);
            ranges.push((start, end, Rc::new(move || open(target.clone())) as Rc<dyn Fn()>));
        }
        *self.links.borrow_mut() = ranges;
    }

    /// text shown, coloured by its file's language (inspect.yaml, object.json; a log's none).
    pub fn load(&self, text: &str, file: &str) {
        self.links.borrow_mut().clear();
        self.buffer.set_text(text);
        let lang = client_core::tool_view::lang_of(file);
        if lang.is_empty() || file.ends_with(".log") {
            return;
        }
        let dark = adw::StyleManager::default().is_dark();
        let table = self.buffer.tag_table();
        // (byte offsets to char offsets in one pass: spans come in order)
        let mut at = (0usize, 0i32);
        let mut char_at = |byte: usize| -> Option<i32> {
            if byte < at.0 {
                at = (0, 0);
            }
            let n = text.get(at.0..byte)?.chars().count() as i32;
            at = (byte, at.1 + n);
            Some(at.1)
        };
        for (start, end, [r, g, b]) in client_core::side_panel::code::spans(text, &lang, dark) {
            let name = format!("fg-{r:02x}{g:02x}{b:02x}");
            if table.lookup(&name).is_none() {
                self.buffer.create_tag(Some(&name), &[("foreground", &format!("#{r:02x}{g:02x}{b:02x}"))]);
            }
            let (Some(from), Some(to)) = (char_at(start), char_at(end)) else { continue };
            let a = self.buffer.iter_at_offset(from);
            let z = self.buffer.iter_at_offset(to);
            self.buffer.apply_tag_by_name(&name, &a, &z);
        }
    }

    /// More of a log: added at its end; the oldest lines go past `keep` (a tenth at a time).
    pub fn append(&self, text: &str, keep: i32) {
        let text = text.replace("\r\n", "\n");
        self.buffer.insert(&mut self.buffer.end_iter(), &text);
        let lines = self.buffer.line_count();
        if lines > keep + keep / 10 {
            let mut start = self.buffer.start_iter();
            if let Some(mut cut) = self.buffer.iter_at_line(lines - keep) {
                self.buffer.delete(&mut start, &mut cut);
            }
            if self.search_bar.is_search_mode() {
                find(&self.buffer, &self.view, &self.search.text(), false);
            }
        }
    }

    pub fn set_wrap(&self, on: bool) {
        self.view.set_wrap_mode(if on { gtk::WrapMode::WordChar } else { gtk::WrapMode::None });
    }

    pub fn open_search(&self) {
        self.search_bar.set_search_mode(true);
        self.search.grab_focus();
    }
}

impl Default for CodeView {
    fn default() -> Self {
        Self::new()
    }
}

/// Every match of q marked; the first after the top shown (scroll).
fn find(buffer: &gtk::TextBuffer, view: &gtk::TextView, q: &str, scroll: bool) {
    let (start, end) = buffer.bounds();
    buffer.remove_tag_by_name("found", &start, &end);
    if q.is_empty() {
        return;
    }
    let mut first = None;
    let mut at = buffer.start_iter();
    while let Some((a, z)) = at.forward_search(q, gtk::TextSearchFlags::CASE_INSENSITIVE, None) {
        buffer.apply_tag_by_name("found", &a, &z);
        first.get_or_insert(a);
        at = z;
    }
    if scroll && let Some(mut a) = first {
        view.scroll_to_iter(&mut a, 0.1, false, 0., 0.);
        buffer.place_cursor(&a);
    }
}

/// The next match after the cursor, round to the first.
fn next(buffer: &gtk::TextBuffer, view: &gtk::TextView, q: &str) {
    if q.is_empty() {
        return;
    }
    let mut from = buffer.iter_at_mark(&buffer.get_insert());
    from.forward_char();
    let hit = from
        .forward_search(q, gtk::TextSearchFlags::CASE_INSENSITIVE, None)
        .or_else(|| buffer.start_iter().forward_search(q, gtk::TextSearchFlags::CASE_INSENSITIVE, None));
    if let Some((mut a, _)) = hit {
        buffer.place_cursor(&a);
        view.scroll_to_iter(&mut a, 0.1, false, 0., 0.);
    }
}
