//! Record's page editor (diaryeditor.DiaryEditor) as the Rust app draws one: a page of Markdown drawn as it reads
//! while it's written in (headings, lists, quotes, code, **bold**, links: client_core::markdown_page's looks), the
//! markup shown only on the caret's line, and an agent's changes shown as tracked changes in the page's own lines
//! (what it takes away struck through on red, what it puts in on green after it, none of that green to be written in),
//! decided from a review bar (review_bar.rs). A Bot's Memory and docs use it. While no agent's changes wait, the page
//! is one box formatted as it's typed instead, as Record's notes are (page_box.rs): nothing moves as it's clicked.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use client_core::markdown_page::{self as page, LineKind, LinkTo, Look, Tracked};
use gtk::{gdk, glib, graphene, pango, subclass::prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

/// The page's column, unless the text is full width.
pub const WIDTH: i32 = 820;
/// The page's text this far in.
const MARGIN: i32 = 22;
/// A list item's text in from the margin: LIST_PAD, then INDENT a level (markdownview.INDENT_STEP).
const LIST_PAD: i32 = 6;
const INDENT: i32 = 18;
const MARKER_COL: i32 = 20;
/// Headings' space above and below, at an 11px text (scaled to the text's size), and the deeper ones' grey.
const HEADING_SPACE: [(i32, i32); 6] = [(20, 6), (18, 6), (16, 4), (14, 4), (12, 4), (12, 4)];
const HEADING_INK: [f32; 6] = [1., 1., 0.82, 0.7, 0.7, 0.6];

const CSS: &str = "
textview.diary { font-size: 1.05em; background: transparent; }
textview.diary > text { background: transparent; }
";

mod imp {
    use super::*;

    /// The text view with what's drawn over its unseen markers: a list's bullets, a rule (recordui.NotesView).
    #[derive(Default)]
    pub struct NotesView {
        /// (offset, kind, list level): "bullet", "hollow", "rule", "quote".
        pub marks: RefCell<Vec<(i32, &'static str, i32)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NotesView {
        const NAME: &'static str = "BaudeRsNotesView";
        type Type = super::NotesView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for NotesView {}
    impl WidgetImpl for NotesView {}

    impl TextViewImpl for NotesView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            self.parent_snapshot_layer(layer, snapshot.clone());
            if layer != gtk::TextViewLayer::AboveText {
                return;
            }
            let view = self.obj();
            let buffer = view.buffer();
            let color = view.color();
            for (offset, kind, _level) in self.marks.borrow().iter() {
                let it = buffer.iter_at_offset(*offset);
                let (here, _) = view.cursor_locations(Some(&it));
                if *kind == "quote" {
                    // (its whole line, wrapped or not, at the page's margin: the bar at markdown.quote-rule-opacity)
                    let mut end = it;
                    if !end.ends_line() {
                        end.forward_to_line_end();
                    }
                    let (last, _) = view.cursor_locations(Some(&end));
                    let mut bar = color;
                    bar.set_alpha(color.alpha() * client_core::prefs::token_number("markdown.quote-rule-opacity") as f32);
                    let top = here.y() as f32;
                    let bottom = (last.y() + last.height()) as f32;
                    snapshot.append_color(&bar, &graphene::Rect::new(MARGIN as f32, top, crate::widgets::px("markdown.quote-rule") as f32, bottom - top));
                    continue;
                }
                if *kind == "rule" {
                    let mut faint = color;
                    faint.set_alpha(color.alpha() * 0.3);
                    let y = here.y() as f32 + here.height() as f32 / 2.;
                    let w = (view.width() - view.right_margin() - here.x()).max(0) as f32;
                    snapshot.append_color(&faint, &graphene::Rect::new(here.x() as f32, y, w, 1.));
                    continue;
                }
                let glyph = if *kind == "hollow" { "◦" } else { "•" };
                let layout = view.create_pango_layout(Some(glyph));
                let attrs = pango::AttrList::new();
                attrs.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
                layout.set_attributes(Some(&attrs));
                let (_, logical) = layout.pixel_extents();
                let mut ink = color;
                ink.set_alpha(color.alpha() * 0.7);
                let x = here.x() as f32 + MARKER_COL as f32
                    - logical.width() as f32
                    - logical.x() as f32;
                let y = here.y() as f32 + (here.height() - logical.height()) as f32 / 2.;
                snapshot.save();
                snapshot.translate(&graphene::Point::new(x, y));
                snapshot.append_layout(&layout, &ink);
                snapshot.restore();
            }
        }
    }
}

glib::wrapper! {
    pub struct NotesView(ObjectSubclass<imp::NotesView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

/// A change shown on the page: its passage's marks (struck through, unless it only adds) and its green's.
struct Shown {
    a: gtk::TextMark,
    b: gtk::TextMark,
    g0: gtk::TextMark,
    g1: gtk::TextMark,
    adds: bool,
}

pub struct PageEditor {
    /// The review view's scroller, or the one box's, whichever's shown.
    pub root: gtk::Stack,
    view: NotesView,
    clamp: adw::ClampScrollable,
    /// The page written in one box (no changes waiting), and its column.
    page_box: Rc<crate::page_box::PageBox>,
    box_clamp: adw::ClampScrollable,
    /// Whether the one box is what's shown.
    boxed: Cell<bool>,
    buffer: gtk::TextBuffer,
    shown: RefCell<Vec<Shown>>,
    current: Cell<Option<usize>>,
    loading: Cell<bool>,
    /// Told what's accepted of the page as it's written in.
    typed: RefCell<Option<Box<dyn Fn(String)>>>,
    /// Told a link clicked.
    link: RefCell<Option<Box<dyn Fn(LinkTo)>>>,
    /// Whether a [[page]] has anything written in it (else drawn as a new one).
    written: RefCell<Box<dyn Fn(&str) -> bool>>,
    caret_lines: Cell<(i32, i32)>,
}

fn css() {
    thread_local!(static DONE: Cell<bool> = const { Cell::new(false) });
    if DONE.get() {
        return;
    }
    DONE.set(true);
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
}

/// A diff colour as Record draws a change (diaryeditor.diff_bg): the light theme's, at its text alpha.
fn diff_bg(kind: &str) -> gdk::RGBA {
    let ([r, g, b], a) = diff_token(kind, Some(&format!("diff.{kind}-text-alpha")));
    gdk::RGBA::new(r as f32 / 255., g as f32 / 255., b as f32 / 255., a)
}

impl PageEditor {
    pub fn new() -> Rc<Self> {
        css();
        let view: NotesView = glib::Object::builder()
            .property("wrap-mode", gtk::WrapMode::WordChar)
            .property("left-margin", MARGIN)
            .property("right-margin", MARGIN)
            .property("top-margin", 7)
            .property("bottom-margin", 40)
            .property("pixels-above-lines", 3)
            .property("accepts-tab", false)
            .build();
        view.add_css_class("diary");
        let buffer = view.buffer();
        let tag = |name: &str| gtk::TextTag::builder().name(name).build();
        let table = buffer.tag_table();
        for (n, (weight, scale)) in [
            (800, 1.4),
            (700, 1.22),
            (600, 1.1),
            (500, 1.),
            (500, 0.9),
            (500, 0.85),
        ]
        .into_iter()
        .enumerate()
        {
            let t = tag(&format!("h{}", n + 1));
            t.set_weight(weight);
            t.set_scale(scale);
            t.set_pixels_above_lines(HEADING_SPACE[n].0 * 15 / 11);
            table.add(&t);
            let after = tag(&format!("after-h{}", n + 1));
            after.set_pixels_above_lines(HEADING_SPACE[n].1 * 15 / 11 + 3);
            table.add(&after);
        }
        let add = |t: gtk::TextTag| {
            table.add(&t);
        };
        let t = tag("mark");
        t.set_foreground(Some("#8a8a8a"));
        add(t);
        let t = tag("hidden");
        t.set_invisible(true);
        add(t);
        let t = tag("bold");
        t.set_weight(700);
        add(t);
        let t = tag("italic");
        t.set_style(pango::Style::Italic);
        add(t);
        let t = tag("strike");
        t.set_strikethrough(true);
        add(t);
        let t = tag("highlight");
        t.set_background(Some("rgba(246,211,45,0.35)"));
        add(t);
        let t = tag("verbatim");
        t.set_family(Some("monospace"));
        t.set_background(Some("rgba(128,128,128,0.16)"));
        t.set_scale(0.9);
        add(t);
        let t = tag("pre");
        t.set_family(Some("monospace"));
        t.set_left_margin(34); // (a ``` block: in from the page's text, as diaryeditor's pre (a tag's margin is the line's whole margin))
        t.set_right_margin(34);
        t.set_scale(0.9);
        t.set_paragraph_background(Some("rgba(128,128,128,0.10)"));
        add(t);
        // (in from the page's margin by its bar and the bar's gap: diaryeditor's MARGIN + QUOTE_RULE + QUOTE_PAD; a tag's
        // margin is the line's whole margin, not added to the view's)
        let t = tag("quote");
        t.set_left_margin(MARGIN + crate::widgets::px("markdown.quote-rule") + crate::widgets::px("markdown.quote-pad"));
        add(t);
        let t = tag("link");
        t.set_underline(pango::Underline::Single);
        add(t);
        let t = tag("newlink");
        t.set_foreground(Some("#8a8a8a"));
        t.set_underline(pango::Underline::Single);
        t.set_style(pango::Style::Italic);
        add(t);
        let t = tag("ref");
        t.set_foreground(Some("#2f8f72"));
        t.set_weight(600);
        t.set_background(Some("rgba(79,138,124,0.14)"));
        add(t);
        let t = tag("drawn");
        // (unseen, not gone: GTK drops a foreground with no alpha at all, recordui.UNSEEN)
        t.set_foreground(Some("rgba(0,0,0,0.002)"));
        add(t);
        let t = tag("spaced");
        t.set_letter_spacing(16 * pango::SCALE);
        add(t);
        let t = tag("number");
        t.set_weight(700);
        t.set_foreground(Some("rgba(128,128,128,1)"));
        add(t);
        let t = tag("proposal-old");
        t.set_background_rgba(Some(&diff_bg("removed")));
        t.set_strikethrough(true);
        add(t);
        let t = tag("proposal-new");
        t.set_background_rgba(Some(&diff_bg("added")));
        add(t);
        let t = tag("proposal-lock");
        t.set_editable(false);
        add(t);
        let t = tag("proposal-current");
        add(t);
        for level in 0..=8 {
            let t = tag(&format!("item{level}"));
            // (past the view's own margin, which GTK adds to a tag's)
            let base = LIST_PAD + INDENT * level;
            // (its marker at the margin, its text MARKER_COL + 6 in, a long one wrapping under its text)
            t.set_left_margin(base + MARKER_COL + 6);
            t.set_indent(-(MARKER_COL + 6));
            add(t);
            let t = tag(&format!("inum{level}"));
            t.set_left_margin(base);
            add(t);
        }
        let clamp = adw::ClampScrollable::builder()
            .maximum_size(WIDTH)
            .child(&view)
            .build();
        let review = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&clamp)
            .build();
        let page_box = crate::page_box::PageBox::new();
        let box_clamp = adw::ClampScrollable::builder()
            .maximum_size(WIDTH)
            .child(&page_box.view)
            .build();
        let boxed_scroll = gtk::ScrolledWindow::builder()
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&box_clamp)
            .build();
        let root = gtk::Stack::builder().vexpand(true).build();
        // (⌘F in the page: its find bar over it)
        let boxed = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        boxed.append(&page_box.find_bar());
        boxed.append(&boxed_scroll);
        root.add_named(&boxed, Some("box"));
        root.add_named(&review, Some("review"));
        root.set_visible_child_name("box");
        let editor = Rc::new(Self {
            root,
            view: view.clone(),
            clamp,
            page_box,
            box_clamp,
            boxed: Cell::new(true),
            buffer: buffer.clone(),
            shown: RefCell::default(),
            current: Cell::new(None),
            loading: Cell::new(false),
            typed: RefCell::default(),
            link: RefCell::default(),
            written: RefCell::new(Box::new(|_| true)),
            caret_lines: Cell::new((-1, -1)),
        });
        // (its colours (headings, quotes, links) follow the theme: drawn again as it's shown, as light or dark changes
        // and as the accent does, as the message box's are)
        let weak = Rc::downgrade(&editor);
        view.connect_map(move |_| {
            if let Some(editor) = weak.upgrade() {
                editor.highlight();
            }
        });
        let manager = adw::StyleManager::default();
        let handlers: Vec<glib::SignalHandlerId> = ["notify::dark", "notify::accent-color"]
            .into_iter()
            .map(|signal| {
                let weak = Rc::downgrade(&editor);
                manager.connect_local(signal, false, move |_| {
                    if let Some(editor) = weak.upgrade() {
                        editor.highlight();
                    }
                    None
                })
            })
            .collect();
        let held = RefCell::new(handlers);
        view.connect_destroy(move |_| {
            for handler in held.take() {
                adw::StyleManager::default().disconnect(handler);
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.page_box.connect_typed(move |text| {
            if let Some(editor) = weak.upgrade()
                && !editor.loading.get()
                && editor.boxed.get()
                && let Some(typed) = editor.typed.borrow().as_ref()
            {
                typed(text);
            }
        });
        let weak = Rc::downgrade(&editor);
        editor.page_box.connect_link(move |to| {
            if let Some(editor) = weak.upgrade()
                && let Some(link) = editor.link.borrow().as_ref()
            {
                link(to);
            }
        });
        let weak = Rc::downgrade(&editor);
        buffer.connect_changed(move |_| {
            if let Some(editor) = weak.upgrade()
                && !editor.loading.get()
            {
                editor.highlight();
                let kept = editor.kept();
                if let Some(typed) = editor.typed.borrow().as_ref() {
                    typed(kept);
                }
            }
        });
        let weak = Rc::downgrade(&editor);
        buffer.connect_cursor_position_notify(move |_| {
            if let Some(editor) = weak.upgrade()
                && !editor.loading.get()
            {
                let lines = editor.lines_of_caret();
                if lines != editor.caret_lines.get() {
                    editor.highlight();
                }
            }
        });
        // (a click on a link, not a drag: what it names opened)
        let click = gtk::GestureClick::builder().button(1).build();
        let weak = Rc::downgrade(&editor);
        click.connect_released(move |gesture, n, x, y| {
            let Some(editor) = weak.upgrade() else { return };
            if n != 1 || editor.buffer.has_selection() {
                return;
            }
            let _ = gesture;
            let (bx, by) = editor.view.window_to_buffer_coords(
                gtk::TextWindowType::Widget,
                x as i32,
                y as i32,
            );
            let Some(it) = editor.view.iter_at_location(bx, by) else {
                return;
            };
            if let Some(to) = editor.link_at(&it)
                && let Some(link) = editor.link.borrow().as_ref()
            {
                link(to);
            }
        });
        view.add_controller(click);
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&editor);
        motion.connect_motion(move |_, x, y| {
            let Some(editor) = weak.upgrade() else { return };
            let (bx, by) = editor.view.window_to_buffer_coords(
                gtk::TextWindowType::Widget,
                x as i32,
                y as i32,
            );
            let over = editor
                .view
                .iter_at_location(bx, by)
                .is_some_and(|it| editor.link_at(&it).is_some());
            editor
                .view
                .set_cursor_from_name(Some(if over { "pointer" } else { "text" }));
        });
        view.add_controller(motion);
        editor
    }

    pub fn connect_typed(&self, f: impl Fn(String) + 'static) {
        *self.typed.borrow_mut() = Some(Box::new(f));
    }

    pub fn connect_link(&self, f: impl Fn(LinkTo) + 'static) {
        *self.link.borrow_mut() = Some(Box::new(f));
    }

    pub fn set_written(&self, f: impl Fn(&str) -> bool + 'static) {
        *self.written.borrow_mut() = Box::new(f);
    }

    /// The text as wide as Baude's Full-width text has it (Record's page's column otherwise).
    pub fn set_full_width(&self, full: bool) {
        for clamp in [&self.clamp, &self.box_clamp] {
            clamp.set_maximum_size(if full { 100_000 } else { WIDTH });
            clamp.set_tightening_threshold(if full { 100_000 } else { 400 });
        }
    }

    /// The text view shown: the one box, or the review's.
    pub fn text_view(&self) -> gtk::TextView {
        if self.boxed.get() { self.page_box.view.clone() } else { self.view.clone().upcast() }
    }

    /// Whether the page can be written in (both views).
    pub fn set_editable(&self, on: bool) {
        self.view.set_editable(on);
        self.page_box.view.set_editable(on);
    }

    /// The link at a place in the page, if one's there (a [[page]], [text](url), a URL, an @name).
    fn link_at(&self, it: &gtk::TextIter) -> Option<LinkTo> {
        let mut start = it.clone();
        start.set_line_offset(0);
        let mut end = start.clone();
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let line = self.buffer.text(&start, &end, true).to_string();
        let at = line
            .char_indices()
            .nth(it.line_offset() as usize)
            .map_or(line.len(), |(i, _)| i);
        page::links(&line)
            .into_iter()
            .find(|(r, _)| r.start <= at && at < r.end)
            .map(|(_, to)| to)
    }

    /// The page drawn afresh: what's accepted of it, each change's green just after its passage (the caret kept
    /// where it was, as near as it can be).
    pub fn load(&self, tracked: &Tracked, current: Option<usize>) {
        // (no changes waiting: the page in one box, put in only if it doesn't show it already (not reset as it's typed))
        if tracked.proposals.is_empty() {
            let was_review = !self.boxed.replace(true);
            self.loading.set(true);
            self.page_box.set_text(&tracked.kept);
            self.loading.set(false);
            self.root.set_visible_child_name("box");
            if was_review && self.view.has_focus() {
                self.page_box.view.grab_focus();
            }
            return;
        }
        let was_box = self.boxed.replace(false);
        self.root.set_visible_child_name("review");
        if was_box && self.page_box.view.has_focus() {
            self.view.grab_focus();
        }
        self.loading.set(true);
        let caret = self.buffer.cursor_position();
        for s in self.shown.borrow_mut().drain(..) {
            for m in [s.a, s.b, s.g0, s.g1] {
                self.buffer.delete_mark(&m);
            }
        }
        self.buffer.set_text(&tracked.kept);
        let mut placed: Vec<(usize, usize)> = (0..tracked.proposals.len())
            .map(|i| (tracked.placed(i).unwrap_or(usize::MAX), i))
            .collect();
        placed.sort();
        let mut shown = Vec::new();
        for (at, i) in placed.into_iter().rev() {
            let p = &tracked.proposals[i];
            let gone = at == usize::MAX;
            let (start, end) = if gone {
                (tracked.kept.len(), tracked.kept.len())
            } else {
                (at, at + p.old.len())
            };
            let chars = |bytes: usize| tracked.kept[..bytes].chars().count() as i32;
            let a = self
                .buffer
                .create_mark(None, &self.buffer.iter_at_offset(chars(start)), false);
            let b = self
                .buffer
                .create_mark(None, &self.buffer.iter_at_offset(chars(end)), true);
            let adds = p.adds() && !gone;
            let mut green = if adds { p.green() } else { p.new.as_str() }.to_owned();
            let mut it = self.buffer.iter_at_mark(&b);
            // (lines replaced: the green on lines of its own, under them)
            if !p.old.is_empty() && !p.old.ends_with('\n') && !it.starts_line() {
                green.insert(0, '\n');
            }
            if gone && !it.starts_line() && !tracked.kept.is_empty() {
                green.insert(0, '\n');
            }
            // (its marks made once it's in: what's typed just before it stays out of it, as what's typed after)
            let from = it.offset();
            self.buffer.insert(&mut it, &green);
            let g1 = self.buffer.create_mark(None, &it, true);
            let g0 = self
                .buffer
                .create_mark(None, &self.buffer.iter_at_offset(from), false);
            shown.push((i, Shown { a, b, g0, g1, adds }));
        }
        shown.sort_by_key(|(i, _)| *i);
        *self.shown.borrow_mut() = shown.into_iter().map(|(_, s)| s).collect();
        self.current.set(current);
        self.buffer.place_cursor(
            &self
                .buffer
                .iter_at_offset(caret.min(self.buffer.char_count())),
        );
        self.loading.set(false);
        self.highlight();
    }

    /// The change highlighted (the review bar's), brought into view.
    pub fn select(&self, current: Option<usize>, scroll: bool) {
        self.current.set(current);
        self.highlight();
        if scroll
            && let Some(s) = current.and_then(|i| self.shown.borrow().get(i).map(|s| s.a.clone()))
        {
            // (once it's laid out, and only as far as brings it into view: scrolled before that, the view lost its
            // place and showed nothing)
            let view = self.view.clone();
            glib::idle_add_local_once(move || view.scroll_mark_onscreen(&s));
        }
    }

    /// What's accepted of the page as it's written now: its text without the changes' greens.
    pub fn kept(&self) -> String {
        if self.boxed.get() {
            return self.page_box.text();
        }
        let mut cuts: Vec<(i32, i32)> = self
            .shown
            .borrow()
            .iter()
            .map(|s| {
                (
                    self.buffer.iter_at_mark(&s.g0).offset(),
                    self.buffer.iter_at_mark(&s.g1).offset(),
                )
            })
            .collect();
        cuts.sort();
        let mut out = String::new();
        let mut at = self.buffer.start_iter();
        for (g0, g1) in cuts {
            let start = self.buffer.iter_at_offset(g0);
            if start.offset() > at.offset() {
                out.push_str(&self.buffer.text(&at, &start, true));
            }
            let next = self.buffer.iter_at_offset(g1);
            if next.offset() > at.offset() {
                at = next;
            }
        }
        out.push_str(&self.buffer.text(&at, &self.buffer.end_iter(), true));
        out
    }

    fn lines_of_caret(&self) -> (i32, i32) {
        let (a, b) = self.buffer.selection_bounds().unwrap_or_else(|| {
            let it = self.buffer.iter_at_mark(&self.buffer.get_insert());
            (it.clone(), it)
        });
        (a.line(), b.line())
    }

    /// The page drawn as it reads (DiaryEditor._highlight): every line's looks, the markup only on the caret's lines,
    /// and each change's red, green and lock.
    pub fn highlight(&self) {
        let buffer = &self.buffer;
        let (start, end) = buffer.bounds();
        buffer.remove_all_tags(&start, &end);
        let text = buffer.text(&start, &end, true).to_string();
        let ink = self.view.color();
        // (a quote's text the page's at markdown.quote-opacity, a link in the accent's shade for text, as Baude's links
        // are: diaryeditor's quote_colors and accent_changed)
        if let Some(tag) = buffer.tag_table().lookup("quote") {
            let mut quote = ink;
            quote.set_alpha(ink.alpha() * client_core::prefs::token_number("markdown.quote-opacity") as f32);
            tag.set_foreground_rgba(Some(&quote));
        }
        #[allow(deprecated)]
        let link = self.view.style_context().lookup_color("accent_color").unwrap_or_else(|| crate::widgets::accent_rgba(&self.view));
        if let Some(tag) = buffer.tag_table().lookup("link") {
            tag.set_foreground_rgba(Some(&link));
        }
        for (n, share) in HEADING_INK.iter().enumerate() {
            if *share < 1.
                && let Some(tag) = buffer.tag_table().lookup(&format!("h{}", n + 1))
            {
                let mut grey = ink;
                grey.set_alpha(ink.alpha() * share);
                tag.set_foreground_rgba(Some(&grey));
            }
        }
        let caret = self.lines_of_caret();
        self.caret_lines.set(caret);
        let written = self.written.borrow();
        let looks = page::line_looks(&text, &|p| written(p));
        let mut marks = Vec::new();
        let mut line_start = 0i32;
        let mut below: Option<String> = None;
        let tag_chars = |name: &str, line: &str, from: usize, to: usize, line_start: i32| {
            if to <= from {
                return;
            }
            let a = line_start + line[..from].chars().count() as i32;
            let b = line_start + line[..to].chars().count() as i32;
            buffer.apply_tag_by_name(name, &buffer.iter_at_offset(a), &buffer.iter_at_offset(b));
        };
        for (n, (line, look)) in text.split('\n').zip(looks.iter()).enumerate() {
            let n = n as i32;
            let len = line.chars().count() as i32;
            let here = caret.0 <= n && n <= caret.1;
            let whole = |name: &str| {
                buffer.apply_tag_by_name(
                    name,
                    &buffer.iter_at_offset(line_start),
                    &buffer.iter_at_offset(line_start + len + 1),
                )
            };
            if let Some(after) = below.take()
                && !matches!(look.kind, LineKind::Heading(_))
            {
                whole(&after);
            }
            match look.kind {
                LineKind::Heading(level) => {
                    whole(&format!("h{level}"));
                    below = Some(format!("after-h{level}"));
                }
                LineKind::Item { level, bullet } if bullet => {
                    whole(&format!("item{level}"));
                    // (its spaces before it unseen; its marker kept, unseen, the bullet drawn over it; the space after
                    // it spaced out to the text's column)
                    let at = line.len() - line.trim_start().len();
                    tag_chars("hidden", line, 0, at, line_start);
                    tag_chars("drawn", line, at, at + 1, line_start);
                    tag_chars("spaced", line, at + 1, (at + 2).min(line.len()), line_start);
                    marks.push((
                        line_start + line[..at].chars().count() as i32,
                        if level % 2 == 1 { "hollow" } else { "bullet" },
                        level as i32,
                    ));
                }
                LineKind::Item { level, .. } => whole(&format!("inum{level}")),
                LineKind::ItemMore => whole("item0"),
                LineKind::Quote => {
                    whole("quote");
                    // (its bar drawn down its side, as Baude's quotes have: composerview.draw_quote_rules)
                    marks.push((line_start, "quote", 0));
                }
                LineKind::Code { .. } => whole("pre"),
                LineKind::Rule if !here => marks.push((line_start, "rule", 0)),
                _ => {}
            }
            for (range, kind) in &look.spans {
                // (a bulleted item's own marker and spaces: done above; a link's brackets in it, as anywhere)
                if *kind == Look::Hidden
                    && matches!(look.kind, LineKind::Item { bullet: true, .. })
                    && range.start <= line.len() - line.trim_start().len()
                {
                    continue;
                }
                let name = match kind {
                    Look::Markup if matches!(look.kind, LineKind::Rule) && !here => "drawn",
                    Look::Markup if here => "mark",
                    Look::Markup => "hidden",
                    Look::Hidden => "hidden",
                    Look::Bold => "bold",
                    Look::Italic => "italic",
                    Look::Strike => "strike",
                    Look::Highlight => "highlight",
                    Look::Code => "verbatim",
                    Look::Link => "link",
                    Look::NewLink => "newlink",
                    Look::Ref => "ref",
                    Look::Number => "number",
                };
                tag_chars(name, line, range.start, range.end, line_start);
            }
            line_start += len + 1;
        }
        *self.view.imp().marks.borrow_mut() = marks;
        // (each change: its passage struck on red, unless it only adds; its green, locked)
        let hidden = buffer.tag_table().lookup("hidden").unwrap();
        for (i, s) in self.shown.borrow().iter().enumerate() {
            let (a, b) = (buffer.iter_at_mark(&s.a), buffer.iter_at_mark(&s.b));
            let (g0, g1) = (buffer.iter_at_mark(&s.g0), buffer.iter_at_mark(&s.g1));
            if !s.adds {
                buffer.apply_tag_by_name("proposal-old", &a, &b);
                buffer.remove_tag(&hidden, &a, &b);
            }
            buffer.apply_tag_by_name("proposal-new", &g0, &g1);
            buffer.apply_tag_by_name("proposal-lock", &g0, &g1);
            if self.current.get() == Some(i) {
                let tag = buffer.tag_table().lookup("proposal-current").unwrap();
                let mut accent = crate::widgets::accent_rgba(&self.view);
                accent.set_alpha(0.1);
                tag.set_paragraph_background_rgba(Some(&accent));
                let from = if s.adds { g0.clone() } else { a.clone() };
                buffer.apply_tag(&tag, &from, &g1);
            }
        }
        self.view.queue_draw();
    }
}

/// A diff colour from the tokens (client_core::review's one diff palette) and the alpha a token gives, if it names one.
pub fn diff_token(kind: &str, alpha: Option<&str>) -> ([u8; 3], f32) {
    let a = alpha
        .and_then(|path| client_core::review::diff_number(path.trim_start_matches("diff.")))
        .unwrap_or(1.) as f32;
    (client_core::review::diff_color(kind), a)
}
