//! A file read as code in a tab beside the chat (CodeView.page; codeview.CodePage, CodeView, FindInText,
//! pickers.LineGutter): the bar on the frame's grey (its folder, find, wrap, Download for a host's, Show in Files,
//! Open in your editor), Python's crumbs and class card, a note for a version or a host's file, then the code
//! highlighted with line numbers, the wanted line marked and its class shaded, and its find bar. What it shows is
//! client-core's code_view.

use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::{Rc, Weak},
};

use adw::prelude::*;
use client_core::{
    code_view::{self, Fetched, Find, Page, Read, Remote},
    copy::say,
    shortcuts::{Shortcut, Zoom},
    transcript::highlight::Tok,
};
use gtk::{gdk, gio, glib, pango, subclass::prelude::ObjectSubclassIsExt};
use gtk4 as gtk;
use libadwaita as adw;

use crate::app::Shell;

/// Spans tagged a step (CodeView.CHUNK).
const CHUNK: usize = 3000;

mod imp {
    use std::cell::{Cell, RefCell};

    use gtk::{glib, graphene, prelude::*, subclass::prelude::*};
    use gtk4 as gtk;

    /// Line numbers beside a text view (its left gutter), the marked line's in bold (pickers.LineGutter).
    #[derive(Default)]
    pub struct Gutter {
        pub view: RefCell<Option<gtk::TextView>>,
        pub marked: Cell<Option<usize>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Gutter {
        const NAME: &'static str = "BaudeLineGutter";
        type Type = super::Gutter;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Gutter {
        fn constructed(&self) {
            self.parent_constructed();
            self.obj().add_css_class("code-gutter");
        }
    }

    impl WidgetImpl for Gutter {
        fn measure(&self, orientation: gtk::Orientation, _for_size: i32) -> (i32, i32, i32, i32) {
            if orientation == gtk::Orientation::Vertical {
                return (0, 0, -1, -1);
            }
            let lines = self.view.borrow().as_ref().map_or(1, |v| v.buffer().line_count().max(1));
            let digits = lines.to_string().len();
            let w = self.obj().create_pango_layout(Some(&"0".repeat(digits + 2))).pixel_size().0;
            (w, w, -1, -1)
        }

        fn snapshot(&self, snap: &gtk::Snapshot) {
            let Some(view) = self.view.borrow().clone() else { return };
            let widget = self.obj();
            let width = widget.width() as f32;
            let rect = view.visible_rect();
            let (mut it, _) = view.line_at_y(rect.y());
            let color = widget.color();
            let dim = gtk::gdk::RGBA::new(color.red(), color.green(), color.blue(), color.alpha() * 0.45);
            let layout = widget.create_pango_layout(None);
            loop {
                let (y, h) = view.line_yrange(&it);
                if y > rect.y() + rect.height() {
                    break;
                }
                let n = it.line() as usize + 1;
                let (_, wy) = view.buffer_to_window_coords(gtk::TextWindowType::Left, 0, y);
                if self.marked.get() == Some(n) {
                    layout.set_markup(&format!("<b>{n}</b>"));
                } else {
                    layout.set_text(&n.to_string());
                }
                let (w, lh) = layout.pixel_size();
                let first = match view.iter_location(&it).height() {
                    0 => h,
                    f => f,
                };
                snap.save();
                snap.translate(&graphene::Point::new(width - w as f32 - 8.0, wy as f32 + ((h.min(first) - lh).max(0) as f32) / 2.0));
                snap.append_layout(&layout, if self.marked.get() == Some(n) { &color } else { &dim });
                snap.restore();
                if !it.forward_line() {
                    break;
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct Gutter(ObjectSubclass<imp::Gutter>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Gutter {
    fn new(view: &gtk::TextView) -> Self {
        let g: Self = glib::Object::new();
        g.imp().view.replace(Some(view.clone()));
        g
    }

    fn mark(&self, line: Option<usize>) {
        self.imp().marked.set(line);
        self.queue_draw();
    }
}

/// One code tab's widgets and what it shows.
pub struct CodePage {
    pub root: gtk::Box,
    folder: gtk::Label,
    wrap: gtk::ToggleButton,
    download: gtk::Button,
    files: gtk::Button,
    editor: gtk::Button,
    crumbs: gtk::Label,
    note: gtk::Label,
    class: gtk::Expander,
    class_doc: gtk::Label,
    members: gtk::FlowBox,
    view: gtk::TextView,
    scroll: gtk::ScrolledWindow,
    gutter: Gutter,
    bar: gtk::SearchBar,
    entry: gtk::SearchEntry,
    count: gtk::Label,
    line_tag: gtk::TextTag,
    range_tag: gtk::TextTag,
    match_tag: gtk::TextTag,
    current_tag: gtk::TextTag,
    tokens: RefCell<HashMap<Tok, gtk::TextTag>>,
    page: RefCell<Option<Page>>,
    find: RefCell<Find>,
    generation: Cell<u64>,
    shell: Weak<Shell>,
}

thread_local! {
    /// The open code tabs' pages, by their tabs' keys.
    static PAGES: RefCell<HashMap<String, Rc<CodePage>>> = RefCell::new(HashMap::new());
    /// Every code tab's text size (CodeView.zoom, "code_zoom"), and the CSS that sets it.
    static ZOOM: RefCell<Option<(Zoom, gtk::CssProvider)>> = const { RefCell::new(None) };
    /// The found colours (find_tints): light's and dark's.
    static TINTS: RefCell<Option<[(gdk::RGBA, gdk::RGBA); 2]>> = const { RefCell::new(None) };
}

fn rgba(c: baude_theme::Color) -> gdk::RGBA {
    let [r, g, b, a] = c.0;
    gdk::RGBA::new(r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, a as f32 / 255.0)
}

/// A match's colour and the current one's (the tokens' found.*), as the theme is light or dark.
fn tints(dark: bool) -> (gdk::RGBA, gdk::RGBA) {
    TINTS.with_borrow_mut(|t| {
        let t = t.get_or_insert_with(|| {
            let theme = baude_theme::Theme::from_files("Default", None, None).ok();
            let get = |mode, name: &str| {
                theme
                    .as_ref()
                    .and_then(|th| th.color(mode, &format!("found.{name}")))
                    .map_or(gdk::RGBA::new(1.0, 0.78, 0.0, 0.35), rgba)
            };
            [
                (get(baude_theme::Mode::Light, "match"), get(baude_theme::Mode::Light, "current")),
                (get(baude_theme::Mode::Dark, "match"), get(baude_theme::Mode::Dark, "current")),
            ]
        });
        t[dark as usize]
    })
}

fn dark() -> bool {
    adw::StyleManager::default().is_dark()
}

fn flat(icon: &str, tip: &str) -> gtk::Button {
    gtk::Button::builder().icon_name(icon).tooltip_text(tip).css_classes(["flat"]).build()
}

/// The code's size applied to every code tab, saved if asked (CodeView.set_zoom).
fn apply_zoom(shell: &Shell, save: bool) {
    ZOOM.with_borrow_mut(|z| {
        let (zoom, css) = z.get_or_insert_with(|| {
            let css = gtk::CssProvider::new();
            if let Some(display) = gdk::Display::default() {
                gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1);
            }
            (Zoom::code(&shell.settings().current()), css)
        });
        css.load_from_string(&format!(".code-view-scroll {{ font-size: {:.2}em; }}", zoom.zoom));
        if save {
            let _ = shell.settings().update(zoom.saved());
        }
    });
    PAGES.with_borrow(|pages| {
        for p in pages.values() {
            p.scroll.remove_css_class("code-view-scroll");
            p.scroll.add_css_class("code-view-scroll");
            p.gutter.queue_resize();
        }
    });
}

impl CodePage {
    fn new(shell: &Rc<Shell>) -> Rc<Self> {
        let settings = shell.settings().current();
        let head = gtk::Box::builder().spacing(6).css_classes(["code-bar"]).build();
        let folder = gtk::Label::builder()
            .xalign(0.0)
            .ellipsize(pango::EllipsizeMode::Start)
            .hexpand(true)
            .selectable(true)
            .css_classes(["dim-label", "caption"])
            .build();
        let find_btn = flat("edit-find-symbolic", &say("code_view.find_tip", &[]));
        let wrap = gtk::ToggleButton::builder()
            .icon_name("baude-wrap-symbolic")
            .tooltip_text(say("code_view.wrap", &[]))
            .active(code_view::wrap_on(&settings))
            .css_classes(["flat"])
            .build();
        let download = flat("go-bottom-symbolic", &say("file_view.download", &[]));
        download.set_visible(false);
        let files = flat("folder-symbolic", &say("code_view.show_in_files", &[]));
        let editor = flat("document-edit-symbolic", &say("code_view.open_in_editor", &[]));
        for w in [folder.upcast_ref::<gtk::Widget>(), find_btn.upcast_ref(), wrap.upcast_ref(), download.upcast_ref(), files.upcast_ref(), editor.upcast_ref()] {
            head.append(w);
        }
        let crumbs = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(pango::WrapMode::WordChar)
            .margin_start(10)
            .margin_end(10)
            .margin_top(6)
            .css_classes(["caption"])
            .build();
        let note = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .margin_start(10)
            .margin_end(10)
            .visible(false)
            .css_classes(["caption", "warning"])
            .build();
        let class = gtk::Expander::builder()
            .expanded(true)
            .margin_start(10)
            .margin_end(10)
            .margin_top(4)
            .visible(false)
            .css_classes(["code-class"])
            .build();
        let class_box = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(4).build();
        let class_doc = gtk::Label::builder()
            .xalign(0.0)
            .wrap(true)
            .max_width_chars(80)
            .wrap_mode(pango::WrapMode::WordChar)
            .css_classes(["caption"])
            .build();
        let members = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .halign(gtk::Align::Start)
            .max_children_per_line(12)
            .column_spacing(2)
            .row_spacing(2)
            .build();
        class_box.append(&class_doc);
        class_box.append(&members);
        class.set_child(Some(&class_box));
        let view = gtk::TextView::builder()
            .editable(false)
            .cursor_visible(false)
            .monospace(true)
            .wrap_mode(if wrap.is_active() { gtk::WrapMode::WordChar } else { gtk::WrapMode::None })
            .left_margin(10)
            .right_margin(10)
            .top_margin(6)
            .bottom_margin(24)
            .css_classes(["code-view"])
            .build();
        let gutter = Gutter::new(&view);
        view.set_gutter(gtk::TextWindowType::Left, Some(&gutter));
        let scroll = gtk::ScrolledWindow::builder()
            .child(&view)
            .vexpand(true)
            .hexpand(true)
            .css_classes(["code-view-scroll"])
            .build();
        {
            let gutter = gutter.clone();
            scroll.vadjustment().connect_value_changed(move |_| gutter.queue_draw());
        }
        let buffer = view.buffer();
        let range_tag = buffer.create_tag(Some("marked-range"), &[]).unwrap();
        let line_tag = buffer.create_tag(Some("marked-line"), &[]).unwrap();
        let match_tag = buffer.create_tag(Some("search-match"), &[]).unwrap();
        let current_tag = buffer.create_tag(Some("search-current"), &[]).unwrap();
        // (the find bar)
        let entry = gtk::SearchEntry::builder().placeholder_text(say("code_view.find", &[])).hexpand(true).build();
        let count = gtk::Label::builder().width_chars(9).xalign(1.0).css_classes(["dim-label", "caption"]).build();
        let find_row = gtk::Box::builder().spacing(4).build();
        find_row.append(&entry);
        find_row.append(&count);
        let prev = flat("go-up-symbolic", &say("find.previous", &[]));
        let next = flat("go-down-symbolic", &say("find.next", &[]));
        find_row.append(&prev);
        find_row.append(&next);
        let bar = gtk::SearchBar::builder().child(&find_row).show_close_button(true).build();
        bar.connect_entry(&entry);
        let root = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
        root.append(&head);
        root.append(&crumbs);
        root.append(&note);
        root.append(&class);
        let code = gtk::Box::builder().orientation(gtk::Orientation::Vertical).margin_top(6).vexpand(true).build();
        code.append(&bar);
        code.append(&scroll);
        root.append(&code);
        let me = Rc::new(Self {
            root,
            folder,
            wrap,
            download,
            files,
            editor,
            crumbs,
            note,
            class,
            class_doc,
            members,
            view,
            scroll,
            gutter,
            bar,
            entry,
            count,
            line_tag,
            range_tag,
            match_tag,
            current_tag,
            tokens: RefCell::new(HashMap::new()),
            page: RefCell::new(None),
            find: RefCell::new(Find::default()),
            generation: Cell::new(0),
            shell: Rc::downgrade(shell),
        });
        me.restyle();
        me.connect(find_btn, prev, next);
        me
    }

    fn connect(self: &Rc<Self>, find_btn: gtk::Button, prev: gtk::Button, next: gtk::Button) {
        let weak = Rc::downgrade(self);
        let with = move |f: &dyn Fn(&Rc<CodePage>)| {
            if let Some(me) = weak.upgrade() {
                f(&me);
            }
        };
        {
            let with = with.clone();
            find_btn.connect_clicked(move |_| with(&|me| me.open_search()));
        }
        {
            let with = with.clone();
            prev.connect_clicked(move |_| with(&|me| me.find_step(-1)));
        }
        {
            let with = with.clone();
            next.connect_clicked(move |_| with(&|me| me.find_step(1)));
        }
        {
            let with = with.clone();
            self.entry.connect_search_changed(move |e| {
                let q = e.text().to_string();
                with(&|me| me.search(&q, true));
            });
        }
        {
            let with = with.clone();
            self.entry.connect_activate(move |_| with(&|me| me.find_step(1)));
        }
        {
            let with = with.clone();
            self.entry.connect_next_match(move |_| with(&|me| me.find_step(1)));
        }
        {
            let with = with.clone();
            self.entry.connect_previous_match(move |_| with(&|me| me.find_step(-1)));
        }
        {
            let with = with.clone();
            self.entry.connect_stop_search(move |_| with(&|me| me.close_search()));
        }
        {
            let with = with.clone();
            self.bar.connect_search_mode_enabled_notify(move |bar| {
                if !bar.is_search_mode() {
                    with(&|me| me.clear_matches());
                }
            });
        }
        // (Shift+Enter: the match before)
        let keys = gtk::EventControllerKey::new();
        {
            let with = with.clone();
            keys.connect_key_pressed(move |_, key, _, state| {
                if matches!(key, gdk::Key::Return | gdk::Key::KP_Enter) && state.contains(gdk::ModifierType::SHIFT_MASK) {
                    with(&|me| me.find_step(-1));
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        self.entry.add_controller(keys);
        // (a click in the text with the bar open: the bar gone at once, the page back by as much, what's under the
        // pointer staying there)
        let click = gtk::GestureClick::builder().propagation_phase(gtk::PropagationPhase::Capture).build();
        {
            let with = with.clone();
            click.connect_pressed(move |_, _, _, _| {
                with(&|me| {
                    if me.bar.is_search_mode() {
                        let me = Rc::clone(me);
                        glib::idle_add_local_full(glib::Priority::HIGH, move || {
                            let adj = me.scroll.vadjustment();
                            let height = me.bar.height() as f64;
                            me.bar.set_search_mode(false);
                            adj.set_value(adj.value() - height);
                            glib::ControlFlow::Break
                        });
                    }
                })
            });
        }
        self.view.add_controller(click);
        {
            let with = with.clone();
            self.wrap.connect_toggled(move |b| {
                let on = b.is_active();
                with(&|me| {
                    me.view.set_wrap_mode(if on { gtk::WrapMode::WordChar } else { gtk::WrapMode::None });
                    me.gutter.queue_draw();
                    if let Some(shell) = me.shell.upgrade() {
                        let mut change = serde_json::Map::new();
                        change.insert("code_wrap".into(), on.into());
                        let _ = shell.settings().update(change);
                    }
                });
            });
        }
        {
            let with = with.clone();
            self.crumbs.connect_activate_link(move |_, uri| {
                if let Some(n) = uri.strip_prefix("line:").and_then(|n| n.parse().ok()) {
                    with(&|me| me.go(n));
                }
                glib::Propagation::Stop
            });
        }
        {
            let with = with.clone();
            self.editor.connect_clicked(move |_| with(&|me| me.open_in_editor()));
        }
        {
            let with = with.clone();
            self.files.connect_clicked(move |_| with(&|me| me.show_in_files()));
        }
        {
            let with = with.clone();
            self.download.connect_clicked(move |_| with(&|me| me.save_remote()));
        }
        // (Ctrl+scroll over the code: its size, every code tab's)
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let weak = self.shell.clone();
            scroll.connect_scroll(move |ctl, _, dy| {
                let primary = gdk::ModifierType::CONTROL_MASK
                    | if cfg!(target_os = "macos") { gdk::ModifierType::META_MASK } else { gdk::ModifierType::empty() };
                if !ctl.current_event_state().intersects(primary) || dy == 0.0 {
                    return glib::Propagation::Proceed;
                }
                let Some(shell) = weak.upgrade() else { return glib::Propagation::Proceed };
                let wheel = ctl.unit() == gdk::ScrollUnit::Wheel;
                let changed = ZOOM.with_borrow_mut(|z| z.as_mut().is_some_and(|(zoom, _)| zoom.scroll(dy, wheel)));
                if changed {
                    apply_zoom(&shell, true);
                }
                glib::Propagation::Stop
            });
        }
        self.scroll.add_controller(scroll);
        let style = adw::StyleManager::default();
        let weak = Rc::downgrade(self);
        style.connect_dark_notify(move |_| {
            if let Some(me) = weak.upgrade() {
                me.restyle();
            }
        });
    }

    /// Colours for the light or dark theme: the marks, the finds, every token tag made so far (CodeView.restyle).
    fn restyle(&self) {
        let dark = dark();
        let (line, range) = if dark {
            (gdk::RGBA::new(1.0, 214.0 / 255.0, 102.0 / 255.0, 0.20), gdk::RGBA::new(120.0 / 255.0, 160.0 / 255.0, 1.0, 0.08))
        } else {
            (gdk::RGBA::new(1.0, 200.0 / 255.0, 0.0, 0.22), gdk::RGBA::new(53.0 / 255.0, 132.0 / 255.0, 228.0 / 255.0, 0.06))
        };
        self.line_tag.set_paragraph_background_rgba(Some(&line));
        self.range_tag.set_paragraph_background_rgba(Some(&range));
        let (m, c) = tints(dark);
        self.match_tag.set_background_rgba(Some(&m));
        self.current_tag.set_background_rgba(Some(&c));
        for (tok, tag) in self.tokens.borrow().iter() {
            style_tag(tag, *tok, dark);
        }
    }

    fn tag_for(&self, tok: Tok) -> gtk::TextTag {
        self.tokens
            .borrow_mut()
            .entry(tok)
            .or_insert_with(|| {
                let tag = self.view.buffer().create_tag(None, &[]).unwrap();
                style_tag(&tag, tok, dark());
                tag.set_priority(0);
                tag
            })
            .clone()
    }

    /// A file's text shown (CodePage.show): its bar, crumbs, note and class card, then the code at its line.
    fn show(self: &Rc<Self>, page: Page) {
        let remote = page.remote.is_some();
        self.download.set_visible(remote);
        self.files.set_visible(!remote);
        self.editor.set_visible(!remote);
        self.folder.set_label(&page.folder);
        self.note.set_label(page.note.as_deref().unwrap_or_default());
        self.note.set_visible(page.note.is_some());
        let mut parts = vec![glib::markup_escape_text(&page.crumb_head()).to_string()];
        parts.extend(page.crumbs.iter().map(|c| {
            format!("<a href=\"line:{}\">{} {}</a>", c.line, c.kind, glib::markup_escape_text(&c.name))
        }));
        self.crumbs.set_markup(&parts.join(" › "));
        self.crumbs.set_visible(!page.crumbs.is_empty());
        while let Some(c) = self.members.first_child() {
            self.members.remove(&c);
        }
        self.class.set_visible(page.class.is_some());
        if let (Some(class), Some((what, deco, name, bases, lines))) = (&page.class, page.class_heading()) {
            let e = |s: &str| glib::markup_escape_text(s).to_string();
            let label = gtk::Label::builder().xalign(0.0).ellipsize(pango::EllipsizeMode::End).build();
            label.set_markup(&format!(
                "{}: <tt>{}<b>{}</b>{}</tt>  <span alpha=\"60%\">{}</span>",
                e(&what),
                e(&deco),
                e(&name),
                e(&bases),
                e(&lines)
            ));
            self.class.set_label_widget(Some(&label));
            self.class_doc.set_label(&class.doc);
            self.class_doc.set_visible(!class.doc.is_empty());
            for b in page.buttons() {
                let btn = gtk::Button::builder().label(&b.name).tooltip_text(&b.tip).css_classes(["flat", "code-member"]).build();
                if b.current {
                    btn.add_css_class("current");
                }
                let (weak, line) = (Rc::downgrade(self), b.line);
                btn.connect_clicked(move |_| {
                    if let Some(me) = weak.upgrade() {
                        me.go(line);
                    }
                });
                self.members.append(&btn);
            }
        }
        // (the code: its text, its marks, its find again; coloured off the main thread, the line's part first)
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        self.tokens.borrow_mut().clear();
        let buffer = self.view.buffer();
        let table = buffer.tag_table();
        let stale: Vec<gtk::TextTag> = {
            let mut v = Vec::new();
            table.foreach(|t| {
                if t.name().is_none() {
                    v.push(t.clone());
                }
            });
            v
        };
        for t in stale {
            table.remove(&t);
        }
        buffer.set_text(&page.text);
        self.gutter.queue_resize();
        let (line, shade) = (page.line, page.shade());
        let text = page.clone();
        *self.page.borrow_mut() = Some(page);
        self.mark(line, shade);
        if self.bar.is_search_mode() {
            let q = self.entry.text().to_string();
            self.search(&q, false);
        }
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Ok(placed) = gio::spawn_blocking(move || {
                let spans = text.spans();
                let offsets: Vec<usize> = spans.iter().flat_map(|(r, _)| [r.start, r.end]).collect();
                let places = text.places(&offsets);
                spans.into_iter().enumerate().map(|(i, (_, tok))| (places[2 * i], places[2 * i + 1], tok)).collect::<Vec<_>>()
            })
            .await
            else {
                return;
            };
            let mut from = 0;
            while from < placed.len() {
                let Some(me) = weak.upgrade() else { return };
                if me.generation.get() != generation {
                    return;
                }
                let buffer = me.view.buffer();
                for &((l0, i0), (l1, i1), tok) in &placed[from..(from + CHUNK).min(placed.len())] {
                    if let (Some(a), Some(z)) = (buffer.iter_at_line_index(l0 as i32, i0 as i32), buffer.iter_at_line_index(l1 as i32, i1 as i32)) {
                        buffer.apply_tag(&me.tag_for(tok), &a, &z);
                    }
                }
                from += CHUNK;
                drop(me);
                glib::timeout_future(std::time::Duration::ZERO).await;
            }
        });
    }

    /// A line marked and the class shaded, the line a third of the way down (CodeView.mark).
    fn mark(&self, line: Option<usize>, shade: Option<(usize, usize)>) {
        let buffer = self.view.buffer();
        let (start, end) = buffer.bounds();
        buffer.remove_tag(&self.line_tag, &start, &end);
        buffer.remove_tag(&self.range_tag, &start, &end);
        if let Some((a, z)) = shade {
            let s = buffer.iter_at_line(a as i32 - 1).unwrap_or(start);
            let e = if z as i32 >= buffer.line_count() { buffer.end_iter() } else { buffer.iter_at_line(z as i32).unwrap_or(end) };
            buffer.apply_tag(&self.range_tag, &s, &e);
        }
        self.gutter.mark(line);
        let Some(line) = line else { return };
        let Some(it) = buffer.iter_at_line(line as i32 - 1) else { return };
        let mut e = it;
        e.forward_line();
        buffer.apply_tag(&self.line_tag, &it, &e);
        buffer.place_cursor(&it);
        let mark = buffer.mark("jump").unwrap_or_else(|| buffer.create_mark(Some("jump"), &it, true));
        buffer.move_mark(&mark, &it);
        let view = self.view.clone();
        glib::idle_add_local_once(move || {
            view.scroll_to_mark(&mark, 0.0, true, 0.0, 0.3);
        });
    }

    /// A member's or crumb's line gone to (CodePage.go).
    fn go(&self, line: usize) {
        let shade = {
            let mut page = self.page.borrow_mut();
            let Some(page) = page.as_mut() else { return };
            page.go(line);
            page.shade()
        };
        self.mark(Some(line), shade);
    }

    // ---- find

    fn open_search(&self) {
        let buffer = self.view.buffer();
        if let Some((a, z)) = buffer.selection_bounds() {
            let picked = buffer.text(&a, &z, false);
            if !picked.is_empty() && !picked.contains('\n') {
                self.entry.set_text(&picked);
            }
        }
        self.bar.set_search_mode(true);
        self.entry.grab_focus();
        self.entry.select_region(0, -1);
        if !self.entry.text().is_empty() && self.find.borrow().matches.is_empty() {
            let q = self.entry.text().to_string();
            self.search(&q, true);
        }
    }

    fn close_search(&self) {
        self.bar.set_search_mode(false);
        self.view.grab_focus();
    }

    fn clear_matches(&self) {
        let buffer = self.view.buffer();
        let (a, z) = buffer.bounds();
        buffer.remove_tag(&self.match_tag, &a, &z);
        buffer.remove_tag(&self.current_tag, &a, &z);
        self.find.borrow_mut().close();
        self.count.set_label("");
    }

    /// Every match shaded, the first at or after the top of what's shown current.
    fn search(&self, query: &str, scroll: bool) {
        self.clear_matches();
        let held = self.page.borrow();
        let Some(page) = held.as_ref() else { return };
        let buffer = self.view.buffer();
        let rect = self.view.visible_rect();
        let (top_it, _) = self.view.line_at_y(rect.y());
        let top = page.offset_of_line(top_it.line() as usize + 1);
        let mut find = self.find.borrow_mut();
        find.open = true;
        find.search(&page.text, query, top);
        let offsets: Vec<usize> = find.matches.iter().flat_map(|m| [m.start, m.end]).collect();
        let places = page.places(&offsets);
        for pair in places.chunks(2) {
            if let (Some(a), Some(z)) = (
                buffer.iter_at_line_index(pair[0].0 as i32, pair[0].1 as i32),
                buffer.iter_at_line_index(pair[1].0 as i32, pair[1].1 as i32),
            ) {
                buffer.apply_tag(&self.match_tag, &a, &z);
            }
        }
        drop(find);
        drop(held);
        self.show_match(scroll);
    }

    fn find_step(&self, by: isize) {
        let text = self.page.borrow().as_ref().map(|p| p.text.clone()).unwrap_or_default();
        let had = !self.find.borrow().matches.is_empty();
        if !had {
            let q = self.entry.text().to_string();
            if !q.is_empty() {
                self.search(&q, true);
            }
            return;
        }
        self.find.borrow_mut().step(&text, by);
        self.show_match(true);
    }

    /// The current match shaded more, the count said, scrolled to.
    fn show_match(&self, scroll: bool) {
        let buffer = self.view.buffer();
        let (a, z) = buffer.bounds();
        buffer.remove_tag(&self.current_tag, &a, &z);
        let find = self.find.borrow();
        self.count.set_label(&find.count());
        let Some(m) = find.current_match() else { return };
        let page = self.page.borrow();
        let Some(page) = page.as_ref() else { return };
        let p = page.places(&[m.start, m.end]);
        let (Some(s), Some(e)) = (buffer.iter_at_line_index(p[0].0 as i32, p[0].1 as i32), buffer.iter_at_line_index(p[1].0 as i32, p[1].1 as i32)) else {
            return;
        };
        buffer.apply_tag(&self.current_tag, &s, &e);
        let mark = buffer.mark("found").unwrap_or_else(|| buffer.create_mark(Some("found"), &s, true));
        buffer.move_mark(&mark, &s);
        if scroll {
            self.view.scroll_to_mark(&mark, 0.1, false, 0.0, 0.0);
        }
    }

    // ---- the bar's buttons

    fn open_in_editor(&self) {
        let Some(shell) = self.shell.upgrade() else { return };
        let Some((path, line)) = self.page.borrow().as_ref().map(|p| (p.path.clone(), p.line)) else { return };
        let on_path = |name: &str| glib::find_program_in_path(name).is_some();
        let cmd = code_view::editor_command(&shell.settings().current(), &path, line, on_path);
        let launched = cmd.is_some_and(|cmd| {
            std::process::Command::new(&cmd[0])
                .args(&cmd[1..])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .is_ok()
        });
        if !launched {
            gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).launch(Some(&shell.window), gio::Cancellable::NONE, |_| {});
        }
    }

    /// Show in Files: the file in its folder (the side panel's Files page isn't in this app yet: the file manager's,
    /// as Python does outside a Baude window).
    fn show_in_files(&self) {
        let Some(shell) = self.shell.upgrade() else { return };
        let Some(path) = self.page.borrow().as_ref().map(|p| p.path.clone()) else { return };
        if std::path::Path::new(&path).exists() {
            gtk::FileLauncher::new(Some(&gio::File::for_path(&path))).open_containing_folder(
                Some(&shell.window),
                gio::Cancellable::NONE,
                |_| {},
            );
        }
    }

    /// Download: a host's file saved here (download_remote_file).
    fn save_remote(&self) {
        let Some(shell) = self.shell.upgrade() else { return };
        let Some((path, Some(remote))) = self.page.borrow().as_ref().map(|p| (p.path.clone(), p.remote.clone())) else {
            return;
        };
        save_remote(&shell, path, remote, Vec::new(), None);
    }

    /// The code tab's keys (with the code shown): find, its zoom. Whether it took it.
    fn key(&self, shell: &Shell, shortcut: Shortcut) -> bool {
        match shortcut {
            Shortcut::Find => {
                self.open_search();
                true
            }
            Shortcut::ZoomIn | Shortcut::ZoomOut | Shortcut::ZoomReset => {
                let focused = gtk::prelude::GtkWindowExt::focus(&shell.window)
                    .is_some_and(|f| f.is_ancestor(&self.scroll) || f == self.view.clone().upcast::<gtk::Widget>());
                if !focused {
                    return false;
                }
                let changed = ZOOM.with_borrow_mut(|z| z.as_mut().is_some_and(|(zoom, _)| zoom.key(shortcut)));
                if changed {
                    apply_zoom(shell, true);
                }
                true
            }
            _ => false,
        }
    }
}

fn style_tag(tag: &gtk::TextTag, tok: Tok, dark: bool) {
    let look = tok.look(dark);
    match look.rgb {
        Some(rgb) => tag.set_foreground_rgba(Some(&gdk::RGBA::new(
            ((rgb >> 16) & 0xff) as f32 / 255.0,
            ((rgb >> 8) & 0xff) as f32 / 255.0,
            (rgb & 0xff) as f32 / 255.0,
            look.alpha,
        ))),
        None => tag.set_property("foreground-set", false),
    }
    tag.set_weight(if look.bold { 700 } else { 400 });
    tag.set_style(if look.italic { pango::Style::Italic } else { pango::Style::Normal });
}

/// A page shown in its tab (show_code): opened, or its open tab shown at the new line.
pub fn show(shell: &Rc<Shell>, page: Page) {
    apply_zoom(shell, false);
    let tab = page.tab();
    let key = tab.key.clone();
    let line = page.line;
    let existing = PAGES.with_borrow(|p| p.get(&key).cloned());
    let code = existing.unwrap_or_else(|| {
        let code = CodePage::new(shell);
        PAGES.with_borrow_mut(|p| p.insert(key.clone(), Rc::clone(&code)));
        code
    });
    let widget = code.root.clone().upcast::<gtk::Widget>();
    crate::chat_chrome::open_tab(shell, tab, move || widget);
    code.show(page);
    // (shown at another line: a step back and forward go through it)
    shell.chrome.tabs.borrow_mut().show(&key, line.map(|l| l as u32));
}

/// Its tab closed: its page let go.
pub fn closed(key: &str) {
    PAGES.with_borrow_mut(|p| p.remove(key));
}

/// Back or forward went to a code tab's place: its line marked again.
pub fn went(key: &str, line: Option<u32>) {
    if let (Some(code), Some(line)) = (PAGES.with_borrow(|p| p.get(key).cloned()), line) {
        code.go(line as usize);
    }
}

/// The code tab shown, if one is, taking a key (⌘F, the code's zoom). Whether it did.
pub fn key(shell: &Rc<Shell>, shortcut: Shortcut) -> bool {
    let selected = shell.chrome.tabs.borrow().selected.clone();
    let Some(code) = PAGES.with_borrow(|p| p.get(&selected).cloned()) else { return false };
    code.key(shell, shortcut)
}

/// A file link opened as code (markdownview.open_code): this machine's read here, a host's chat's fetched from its host
/// ("on <host>"); false if it isn't to read here (the viewer off, a folder, a binary or huge file): its app opens it.
pub fn open_file(shell: &Rc<Shell>, path: &str, line: Option<u32>) -> bool {
    if !code_view::viewer_on(&shell.settings().current()) {
        return false;
    }
    let item = shell.view.borrow().selected_chat.clone();
    let (mine, home, root, host_name) = shell.network.read(|app| {
        let remote = item.as_ref().and_then(|i| app.hosts.remotes.get(&i.host));
        let chat = item.as_ref().and_then(|i| app.session(i));
        (
            remote.is_none_or(|r| r.mine()),
            remote.and_then(|r| r.info.as_ref()?.home.clone()),
            chat.and_then(|c| c.cwd.clone().flatten()),
            remote.and_then(|r| r.label().map(str::to_owned)).unwrap_or_default(),
        )
    });
    let root = root.or_else(|| Some(shell.cwd.borrow().to_string_lossy().into_owned()));
    let line = line.map(|l| l as usize);
    if mine {
        let home = std::env::var("HOME").ok();
        return match code_view::read_local(path) {
            Read::Text(text) => {
                show(shell, Page::new(path, text, line, None, None, root.as_deref(), home.as_deref()));
                true
            }
            Read::Elsewhere => false,
        };
    }
    let Some(item) = item else { return false };
    let Some(client) = shell.network.client(&item.host) else { return false };
    let remote = Remote { host: item.host.clone(), session: Some(item.id.clone()), host_name };
    let (p, r) = (path.to_owned(), remote.clone());
    let task = tokio::spawn(async move { code_view::fetch(&client, &p, &r).await });
    let weak = Rc::downgrade(shell);
    let path = path.to_owned();
    glib::spawn_future_local(async move {
        let Ok(fetched) = task.await else { return };
        let Some(shell) = weak.upgrade() else { return };
        match fetched {
            Fetched::Text(text) => {
                let note = code_view::on_host(&remote.host_name);
                show(&shell, Page::new(&path, text, line, Some(note), Some(remote), root.as_deref(), home.as_deref()));
            }
            Fetched::Download { first, size } => save_remote(&shell, path, remote, first, size),
            Fetched::Unreadable(said) => shell.chrome.toast(&said),
        }
    });
    true
}

/// A host's file saved here, asked where (download_remote_file): "Downloading <name>…", then "Saved <name>" or why it
/// couldn't.
fn save_remote(shell: &Rc<Shell>, path: String, remote: Remote, first: Vec<u8>, size: Option<u64>) {
    let name = path.rsplit('/').next().unwrap_or(&path).to_owned();
    let dialog = gtk::FileDialog::builder().title(say("file_view.save_as", &[("name", name.as_str().into())])).initial_name(&name).build();
    let weak = Rc::downgrade(shell);
    dialog.save(Some(&shell.window), gio::Cancellable::NONE, move |chosen| {
        let (Some(shell), Ok(file)) = (weak.upgrade(), chosen) else { return };
        let Some(dest) = file.path() else { return };
        let Some(client) = shell.network.client(&remote.host) else { return };
        shell.chrome.toast(&say("file_view.downloading", &[("name", name.as_str().into())]));
        let task = tokio::spawn(async move { code_view::download(&client, &path, &remote, &dest, first, size).await });
        glib::spawn_future_local(async move {
            let said = match task.await {
                Ok(Ok(())) => say("file_view.saved", &[("name", name.as_str().into())]),
                Ok(Err(why)) => say("file_view.download_failed", &[("name", name.as_str().into()), ("why", why.into())]),
                Err(e) => say("file_view.download_failed", &[("name", name.as_str().into()), ("why", e.to_string().into())]),
            };
            if let Some(shell) = weak.upgrade() {
                shell.chrome.toast(&said);
            }
        });
    });
}
