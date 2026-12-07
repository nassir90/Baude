//! A page of notes in a tab (diaryeditor.DiaryEditor, recordui.NotesView): its title (the page's own name, retyped
//! to rename it; Home's isn't), and its text, Markdown drawn as it reads (client_core::record::markdown), the markup
//! on the caret's line only; bullets, boxes and rules drawn over the characters they stand for; [[links]] opened with
//! a click (a page made if there's none yet). Saved as it's typed.

use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    rc::Rc,
};

use client_core::record::{
    HOME,
    markdown::{self, Drawn, Look, Markup},
    pages::{self, LINK_RE, short_page},
};
use gtk::{gdk, glib, graphene, gsk, pango, prelude::*, subclass::prelude::*};
use gtk4 as gtk;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct NotesView {
        pub marks: RefCell<Vec<(usize, Drawn)>>,
        pub blocks: RefCell<Vec<(usize, usize)>>,
        pub quotes: RefCell<Vec<(usize, usize)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for NotesView {
        const NAME: &'static str = "RecordNotesView";
        type Type = super::NotesView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for NotesView {}
    impl WidgetImpl for NotesView {}

    impl TextViewImpl for NotesView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            let view = self.obj();
            match layer {
                gtk::TextViewLayer::BelowText => view.draw_below(&snapshot),
                gtk::TextViewLayer::AboveText => view.draw_above(&snapshot),
                _ => {}
            }
        }
    }
}

glib::wrapper! {
    pub struct NotesView(ObjectSubclass<imp::NotesView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

impl NotesView {
    fn new() -> Self {
        let view: Self = glib::Object::builder()
            .property("wrap-mode", gtk::WrapMode::WordChar)
            .property("left-margin", markdown::MARGIN as i32)
            .property("right-margin", markdown::MARGIN as i32)
            .property("top-margin", 7)
            .property("bottom-margin", 40)
            .property("pixels-above-lines", 3)
            .property("accepts-tab", false)
            .build();
        view.add_css_class("diary");
        view
    }

    /// A list marker's column: two characters wide, in the view's font as it is.
    pub fn marker_col(&self) -> u32 {
        self.create_pango_layout(Some("00")).pixel_size().0 as u32
    }

    fn width_of(&self, text: &str) -> u32 {
        let layout = self.create_pango_layout(Some(text));
        if text.starts_with(|c: char| c.is_ascii_digit()) {
            let attrs = pango::AttrList::new();
            attrs.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
            layout.set_attributes(Some(&attrs));
        }
        (layout.size().0 as f64 / pango::SCALE as f64).round() as u32
    }

    fn faded(&self, alpha: f32) -> gdk::RGBA {
        let c = self.color();
        gdk::RGBA::new(c.red(), c.green(), c.blue(), c.alpha() * alpha)
    }

    /// A character's box, from the caret's places before and after it (GTK places a character as if nothing hidden
    /// before it on its line were: the caret's place is right).
    fn char_rect(&self, it: &gtk::TextIter) -> gdk::Rectangle {
        let (here, _) = self.cursor_locations(Some(it));
        let mut after = *it;
        let mut width = 0;
        if after.forward_char() {
            let (next, _) = self.cursor_locations(Some(&after));
            if next.y() == here.y() {
                width = (next.x() - here.x()).max(0);
            }
        }
        gdk::Rectangle::new(here.x(), here.y(), width, here.height())
    }

    fn draw_above(&self, snapshot: &gtk::Snapshot) {
        let marks = self.imp().marks.borrow();
        if marks.is_empty() {
            return;
        }
        let buf = self.buffer();
        let visible = self.visible_rect();
        let col = self.marker_col() as f32;
        for (offset, kind) in marks.iter() {
            let it = buf.iter_at_offset(*offset as i32);
            let r = self.char_rect(&it);
            if r.y() + r.height() < visible.y() || r.y() > visible.y() + visible.height() {
                continue;
            }
            if *kind == Drawn::Rule {
                let y = (r.y() + r.height() / 2) as f32;
                let w = (self.width() - self.right_margin() - r.x()).max(0) as f32;
                snapshot.append_color(
                    &self.faded(0.3),
                    &graphene::Rect::new(r.x() as f32, y, w, 1.0),
                );
                continue;
            }
            let bullet = matches!(kind, Drawn::Bullet | Drawn::Hollow);
            let glyph = match kind {
                Drawn::Bullet => "•",
                Drawn::Hollow => "◦",
                Drawn::Box => "☐",
                _ => "☑",
            };
            let layout = self.create_pango_layout(Some(glyph));
            if bullet {
                let attrs = pango::AttrList::new();
                attrs.insert(pango::AttrInt::new_weight(pango::Weight::Bold));
                layout.set_attributes(Some(&attrs));
            }
            let (_, logical) = layout.pixel_extents();
            let color = if bullet {
                self.faded(markdown::MARKER_ALPHA as f32)
            } else {
                gdk::RGBA::parse("#4f8a7c").unwrap()
            };
            let x = if bullet {
                r.x() as f32 + col - logical.width() as f32 - logical.x() as f32
            } else {
                r.x() as f32
            };
            snapshot.save();
            snapshot.translate(&graphene::Point::new(
                x,
                r.y() as f32 + (r.height() - logical.height()) as f32 / 2.0,
            ));
            snapshot.append_layout(&layout, &color);
            snapshot.restore();
        }
    }

    fn draw_below(&self, snapshot: &gtk::Snapshot) {
        let buf = self.buffer();
        let (left, width) = (
            self.left_margin() as f32,
            (self.width() - self.left_margin() - self.right_margin()).max(0) as f32,
        );
        for (first, last) in self.imp().blocks.borrow().iter() {
            let (Some(a), Some(b)) = (
                buf.iter_at_line(*first as i32),
                buf.iter_at_line(*last as i32),
            ) else {
                continue;
            };
            let (top, _) = self.line_yrange(&a);
            let (y, h) = self.line_yrange(&b);
            let card = gsk::RoundedRect::from_rect(
                graphene::Rect::new(left, top as f32, width, (y + h - top) as f32),
                8.0,
            );
            snapshot.push_rounded_clip(&card);
            snapshot.append_color(&self.faded(0.06), card.bounds());
            snapshot.pop();
            let rule = self.faded(0.14);
            snapshot.append_border(&card, &[1.0; 4], &[rule; 4]);
        }
        for (first, last) in self.imp().quotes.borrow().iter() {
            let (Some(a), Some(b)) = (
                buf.iter_at_line(*first as i32),
                buf.iter_at_line(*last as i32),
            ) else {
                continue;
            };
            let (top, _) = self.line_yrange(&a);
            let (y, h) = self.line_yrange(&b);
            snapshot.append_color(
                &self.faded(0.25),
                &graphene::Rect::new(left + 2.0, top as f32 + 3.0, 3.0, (y + h - top - 3) as f32),
            );
        }
    }
}

/// What a page asks of its window.
pub trait Pages {
    /// The open notebook's page names.
    fn page_names(&self) -> Vec<String>;
    /// Whether a page has anything on it.
    fn has_words(&self, page: &str) -> bool;
    /// A page's text changed: kept, saved in a moment.
    fn write(&self, page: &str, text: &str);
    /// A [[link]] followed: the page opened (made if there's none).
    fn follow(&self, page: &str);
    /// The page renamed from its title: the names moved, or why not.
    fn rename(&self, page: &str, to: &str) -> Result<String, String>;
    /// An address followed.
    fn open_uri(&self, uri: &str);
    fn markup(&self) -> Markup;
}

pub struct Editor {
    pub root: gtk::Box,
    pub title: gtk::Entry,
    pub view: NotesView,
    pub clamp: libadwaita::ClampScrollable,
    pub page: RefCell<String>,
    loading: Cell<bool>,
    host: Rc<dyn Pages>,
    tags: RefCell<HashSet<String>>,
    drawn_for: RefCell<Option<(i32, String)>>,
}

const WIDTH: i32 = 820;

impl Editor {
    pub fn new(host: Rc<dyn Pages>, page: &str, text: &str, full_width: bool) -> Rc<Self> {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let head = gtk::Box::builder()
            .spacing(4)
            .margin_start(markdown::MARGIN as i32)
            .margin_end(markdown::MARGIN as i32)
            .margin_top(8)
            .margin_bottom(2)
            .build();
        let title = gtk::Entry::builder()
            .has_frame(false)
            .hexpand(true)
            .css_classes(["diary-title"])
            .build();
        head.append(&title);
        let view = NotesView::new();
        let clamp = libadwaita::ClampScrollable::builder()
            .maximum_size(if full_width { i32::MAX / 2 } else { WIDTH })
            .child(&view)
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
        root.append(&scroll);
        let me = Rc::new(Self {
            root,
            title,
            view,
            clamp,
            page: RefCell::new(page.into()),
            loading: Cell::new(false),
            host,
            tags: RefCell::new(HashSet::new()),
            drawn_for: RefCell::new(None),
        });
        me.make_tags();
        me.load(text);
        let buf = me.view.buffer();
        let weak = Rc::downgrade(&me);
        buf.connect_changed(move |buf| {
            if let Some(me) = weak.upgrade()
                && !me.loading.get()
            {
                let text = buf.text(&buf.start_iter(), &buf.end_iter(), true);
                me.host.write(&me.page.borrow(), &text);
                me.highlight();
            }
        });
        let weak = Rc::downgrade(&me);
        buf.connect_cursor_position_notify(move |_| {
            if let Some(me) = weak.upgrade()
                && !me.loading.get()
            {
                me.caret_moved();
            }
        });
        let weak = Rc::downgrade(&me);
        buf.connect_mark_set(move |_, _, mark| {
            if let Some(me) = weak.upgrade()
                && !me.loading.get()
                && mark.name().as_deref() == Some("selection_bound")
            {
                me.caret_moved();
            }
        });
        // (a click on a link follows it: Ctrl not needed, as Self's editor has it; a drag selects)
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        click.connect_released(move |g, n, x, y| {
            if let Some(me) = weak.upgrade()
                && n == 1
                && g.current_button() == gdk::BUTTON_PRIMARY
                && me.view.buffer().selection_bounds().is_none()
            {
                me.click(x, y);
            }
        });
        me.view.add_controller(click);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        keys.connect_key_pressed(move |_, key, _, state| {
            weak.upgrade()
                .map_or(glib::Propagation::Proceed, |me| me.key(key, state))
        });
        me.view.add_controller(keys);
        // (the title: Enter or leaving it renames; Escape puts the name back)
        let weak = Rc::downgrade(&me);
        me.title.connect_activate(move |_| {
            if let Some(me) = weak.upgrade() {
                me.rename();
                me.view.grab_focus();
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
                me.view.grab_focus();
                return glib::Propagation::Stop;
            }
            if key == gdk::Key::Down {
                me.view.grab_focus();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        });
        me.title.add_controller(title_keys);
        me
    }

    fn make_tags(&self) {
        let buf = self.view.buffer();
        for (level, (weight, scale)) in markdown::HEADING_LOOK.iter().enumerate() {
            let tag = gtk::TextTag::builder()
                .name(format!("h{}", level + 1))
                .weight(*weight as i32)
                .build();
            if (*scale - 1.0).abs() > 0.001 {
                tag.set_scale(*scale);
            }
            buf.tag_table().add(&tag);
            buf.tag_table().add(
                &gtk::TextTag::builder()
                    .name(format!("after-h{}", level + 1))
                    .build(),
            );
        }
        let table = buf.tag_table();
        let add = |tag: gtk::TextTag| {
            table.add(&tag);
        };
        add(gtk::TextTag::builder()
            .name("mark")
            .foreground("#8a8a8a")
            .build());
        add(gtk::TextTag::builder().name("bold").weight(700).build());
        add(gtk::TextTag::builder()
            .name("italic")
            .style(pango::Style::Italic)
            .build());
        add(gtk::TextTag::builder()
            .name("highlight")
            .background_rgba(&gdk::RGBA::new(
                246.0 / 255.0,
                211.0 / 255.0,
                45.0 / 255.0,
                0.35,
            ))
            .build());
        add(gtk::TextTag::builder()
            .name("strike")
            .strikethrough(true)
            .build());
        add(gtk::TextTag::builder()
            .name("verbatim")
            .family("monospace")
            .background_rgba(&gdk::RGBA::new(0.5, 0.5, 0.5, 0.16))
            .build());
        add(gtk::TextTag::builder()
            .name("pre")
            .family("monospace")
            .left_margin(34)
            .right_margin(34)
            .pixels_above_lines(0)
            .build());
        add(gtk::TextTag::builder()
            .name("quote")
            .left_margin(markdown::MARGIN as i32 + 3 + 10)
            .build());
        add(gtk::TextTag::builder()
            .name("link")
            .underline(pango::Underline::Single)
            .build());
        add(gtk::TextTag::builder()
            .name("newlink")
            .foreground("#8a8a8a")
            .underline(pango::Underline::Single)
            .style(pango::Style::Italic)
            .build());
        add(gtk::TextTag::builder()
            .name("hidden")
            .invisible(true)
            .build());
        add(gtk::TextTag::builder()
            .name("drawn")
            .foreground_rgba(&gdk::RGBA::new(0.0, 0.0, 0.0, 0.002))
            .build());
        add(gtk::TextTag::builder()
            .name("ref")
            .foreground("#2f8f72")
            .weight(600)
            .background_rgba(&gdk::RGBA::new(
                79.0 / 255.0,
                138.0 / 255.0,
                124.0 / 255.0,
                0.14,
            ))
            .build());
        add(gtk::TextTag::builder().name("bullet").weight(700).build());
        self.heading_looks();
    }

    /// The headings' space above and below for the text's size now, the deeper ones' grey of its colour now.
    fn heading_looks(&self) {
        let font = self
            .view
            .pango_context()
            .font_description()
            .unwrap_or_default();
        let px = font.size() as f64 / pango::SCALE as f64
            * if font.is_size_absolute() {
                1.0
            } else {
                96.0 / 72.0
            };
        let ink = self.view.color();
        let key = ((px * 100.0) as i32, ink.to_string());
        if self.drawn_for.borrow().as_ref() == Some(&key) {
            return;
        }
        *self.drawn_for.borrow_mut() = Some(key);
        let table = self.view.buffer().tag_table();
        for (n, (above, below)) in markdown::HEADING_SPACE.iter().enumerate() {
            let level = n as u8 + 1;
            if let Some(tag) = table.lookup(&format!("h{level}")) {
                tag.set_pixels_above_lines((*above as f64 / 11.0 * px).round() as i32);
                let grey = markdown::heading_ink(level);
                if grey < 1.0 {
                    tag.set_foreground_rgba(Some(&gdk::RGBA::new(
                        ink.red(),
                        ink.green(),
                        ink.blue(),
                        ink.alpha() * grey as f32,
                    )));
                }
            }
            if let Some(tag) = table.lookup(&format!("after-h{level}")) {
                tag.set_pixels_above_lines(
                    (*below as f64 / 11.0 * px).round() as i32 + self.view.pixels_above_lines(),
                );
            }
        }
        if let Some(link) = table.lookup("link") {
            link.set_foreground_rgba(Some(&self.view.style_context_color_named("accent_color")));
        }
        if let Some(quote) = table.lookup("quote") {
            quote.set_foreground_rgba(Some(&self.view.faded(0.75)));
        }
    }

    fn tag_named(&self, look: Look) -> String {
        let name = match look {
            Look::Heading(n) => format!("h{n}"),
            Look::AfterHeading(n) => format!("after-h{n}"),
            Look::Mark => "mark".into(),
            Look::Hidden => "hidden".into(),
            Look::Bold => "bold".into(),
            Look::Italic => "italic".into(),
            Look::Strike => "strike".into(),
            Look::Highlight => "highlight".into(),
            Look::Verbatim => "verbatim".into(),
            Look::Pre => "pre".into(),
            Look::Quote => "quote".into(),
            Look::Link => "link".into(),
            Look::NewLink => "newlink".into(),
            Look::Drawn => "drawn".into(),
            Look::Number => "bullet".into(),
            Look::Ref => "ref".into(),
            Look::Hung(from, px) => format!("hung{from}-{px}"),
            Look::Hang(px) => format!("hang{px}"),
            Look::Spaced(px) => format!("spaced{px}"),
        };
        if !self.tags.borrow().contains(&name) {
            let table = self.view.buffer().tag_table();
            if table.lookup(&name).is_none() {
                let tag = match look {
                    Look::Hung(from, px) => Some(
                        gtk::TextTag::builder()
                            .name(&name)
                            .left_margin(from as i32)
                            .indent(from as i32 - px as i32)
                            .build(),
                    ),
                    Look::Hang(px) => Some(
                        gtk::TextTag::builder()
                            .name(&name)
                            .left_margin(px as i32)
                            .build(),
                    ),
                    Look::Spaced(px) => Some(
                        gtk::TextTag::builder()
                            .name(&name)
                            .letter_spacing(px as i32 * pango::SCALE)
                            .build(),
                    ),
                    _ => None,
                };
                if let Some(tag) = tag {
                    table.add(&tag);
                }
            }
            self.tags.borrow_mut().insert(name.clone());
        }
        name
    }

    /// Its page's text, drawn, the caret at the start.
    pub fn load(&self, text: &str) {
        self.loading.set(true);
        let buf = self.view.buffer();
        buf.set_text(text);
        buf.place_cursor(&buf.start_iter());
        self.loading.set(false);
        let page = self.page.borrow().clone();
        self.title.set_text(short_page(&page));
        self.title
            .set_tooltip_text(page.contains(':').then_some(page.as_str()));
        self.title.set_editable(page != HOME);
        self.title.set_can_focus(page != HOME);
        self.highlight();
    }

    fn caret_lines(&self) -> (usize, usize) {
        let buf = self.view.buffer();
        let a = buf.iter_at_mark(&buf.get_insert()).line() as usize;
        let b = buf.iter_at_mark(&buf.selection_bound()).line() as usize;
        (a.min(b), a.max(b))
    }

    fn caret_moved(&self) {
        if self.host.markup() == Markup::Line {
            self.highlight();
        }
    }

    /// The page drawn as it reads (markdown::draw), its tags put on afresh.
    pub fn highlight(&self) {
        self.heading_looks();
        let buf = self.view.buffer();
        let (start, end) = buf.bounds();
        buf.remove_all_tags(&start, &end);
        let text = buf.text(&start, &end, true).to_string();
        let page = self.page.borrow().clone();
        let names = self.host.page_names();
        let host = Rc::clone(&self.host);
        let has_words =
            move |target: &str| host.has_words(&pages::page_target(&page, target, &names));
        let view = self.view.clone();
        let width_of = move |s: &str| view.width_of(s);
        let metrics = markdown::Metrics {
            margin: markdown::MARGIN,
            marker_col: self.view.marker_col(),
            width_of: &width_of,
        };
        let drawing = markdown::draw(
            &text,
            self.caret_lines(),
            self.host.markup(),
            &metrics,
            &has_words,
        );
        for (a, b, look) in &drawing.looks {
            let name = self.tag_named(*look);
            buf.apply_tag_by_name(
                &name,
                &buf.iter_at_offset(*a as i32),
                &buf.iter_at_offset(*b as i32),
            );
        }
        let imp = self.view.imp();
        *imp.marks.borrow_mut() = drawing.marks;
        *imp.blocks.borrow_mut() = drawing.blocks;
        *imp.quotes.borrow_mut() = drawing.quotes;
        self.view.queue_draw();
    }

    /// The [[link]], [text](address) or address at a place in the view, if there's one.
    fn link_at(&self, x: f64, y: f64) -> Option<String> {
        let (bx, by) =
            self.view
                .window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let it = self.view.iter_at_location(bx, by)?;
        let buf = self.view.buffer();
        let mut line_start = it;
        line_start.set_line_offset(0);
        let mut line_end = it;
        if !line_end.ends_line() {
            line_end.forward_to_line_end();
        }
        let line = buf.text(&line_start, &line_end, true).to_string();
        let at = line
            .char_indices()
            .nth(it.line_offset() as usize)
            .map_or(line.len(), |(i, _)| i);
        for m in LINK_RE.captures_iter(&line) {
            let whole = m.get(0).unwrap();
            if (whole.start()..whole.end()).contains(&at) && !m[1].trim_start().starts_with('@') {
                return Some(format!("page:{}", m[1].trim()));
            }
        }
        for m in pages::MD_LINK_RE.captures_iter(&line) {
            let whole = m.get(0).unwrap();
            if (whole.start()..whole.end()).contains(&at) {
                return Some(m[2].to_string());
            }
        }
        for m in pages::URL_RE.find_iter(&line) {
            if (m.start()..m.end()).contains(&at) {
                return Some(m.as_str().to_string());
            }
        }
        None
    }

    fn click(&self, x: f64, y: f64) {
        let Some(link) = self.link_at(x, y) else {
            return;
        };
        match link.strip_prefix("page:") {
            Some(target) => {
                let to = pages::page_target(&self.page.borrow(), target, &self.host.page_names());
                self.host.follow(&to);
            }
            None => {
                // ([text](Other.md): a page of this notebook, as the docs' pages link to each other)
                if !link.contains("://") && link.to_lowercase().ends_with(".md") {
                    let folder = self
                        .page
                        .borrow()
                        .rsplit_once(':')
                        .map(|(a, _)| a.replace(':', "/"))
                        .unwrap_or_default();
                    let joined = if folder.is_empty() {
                        link[..link.len() - 3].to_string()
                    } else {
                        format!("{folder}/{}", &link[..link.len() - 3])
                    };
                    self.host
                        .follow(&pages::resolve_page(&joined, &self.host.page_names()));
                } else {
                    self.host.open_uri(&link);
                }
            }
        }
    }

    fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> glib::Propagation {
        let buf = self.view.buffer();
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
            if !self.view.backward_display_line(&mut probe) || probe.offset() == ins.offset() {
                let x = self.view.cursor_locations(Some(&ins)).0.x() as f64;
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
        let buf = self.view.buffer();
        buf.text(&buf.start_iter(), &buf.end_iter(), true)
            .to_string()
    }
}

trait NamedColor {
    fn style_context_color_named(&self, name: &str) -> gdk::RGBA;
}

impl NamedColor for NotesView {
    /// A named colour of the theme (accent_color), else the text's.
    #[allow(deprecated)]
    fn style_context_color_named(&self, name: &str) -> gdk::RGBA {
        self.style_context()
            .lookup_color(name)
            .unwrap_or_else(|| self.color())
    }
}
