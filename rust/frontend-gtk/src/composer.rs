//! The composer (composerview.Composer, ComposerMarkdown, windowproc's keys, chatinput's completers and attachments):
//! the box a message is written in, its markdown shown as it's typed, its / and @ lists, what's attached, the messages
//! queued under the conversation; its header's pickers (`menus`) and the status bar under it (`status`). What each
//! does is client-core's composer and model_menus; this draws it and wires it to the window.

mod keys;
mod menus;
pub(crate) mod pick;
mod status;
mod wire;

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::{
    composer::{
        PAD,
        attach::{self, Attachment, Kind},
        draft::{BoxDraft, DraftBox},
        mentions,
        queue::Queued,
        text::{self, Change, LineKind, Tag},
    },
    copy::say,
};
use gtk::{gdk, glib, graphene, gsk, pango, subclass::prelude::*};
use gtk4 as gtk;
use libadwaita::prelude::*;

pub use menus::Menus;
pub use pick::PickList;
pub use status::StatusBar;

use crate::widgets::px;

/// A quote's bar's width, and its text's room past it (markdown.quote-rule, quote-pad).
fn quote_rule() -> i32 {
    px("markdown.quote-rule")
}

/// What code is drawn at beside the prose (widgets.matched_code_scale), measured once: the code font's lowercase as
/// tall as the prose's and its letters as wide as the prose's on average, met between (a geometric mean weighing the
/// height twice the width), kept within 0.6 to 1.2.
pub fn code_scale() -> f64 {
    thread_local! {
        static SCALE: std::cell::OnceCell<f64> = const { std::cell::OnceCell::new() };
    }
    SCALE.with(|scale| {
        *scale.get_or_init(|| {
            const SAMPLE: &str =
                "The table's built in price_table and cached; check it with the tests, then push the branch.";
            const HEIGHT_WEIGHT: f64 = 2.0 / 3.0;
            let ctx = gtk::Label::new(None).pango_context();
            let measure = |desc: &pango::FontDescription| {
                let mut desc = desc.clone();
                desc.set_size(100 * pango::SCALE);
                let layout = pango::Layout::new(&ctx);
                layout.set_font_description(Some(&desc));
                layout.set_text("x");
                let x = f64::from(layout.extents().0.height());
                layout.set_text(SAMPLE);
                let w = f64::from(layout.extents().1.width()) / SAMPLE.chars().count() as f64;
                (x, w)
            };
            let prose = ctx.font_description().unwrap_or_default();
            let ((px, pw), (mx, mw)) = (
                measure(&prose),
                measure(&pango::FontDescription::from_string("monospace")),
            );
            if !(px > 0.0 && pw > 0.0 && mx > 0.0 && mw > 0.0) {
                return 1.0;
            }
            let s = (px / mx).powf(HEIGHT_WEIGHT) * (pw / mw).powf(1.0 - HEIGHT_WEIGHT);
            (s.clamp(0.6, 1.2) * 1000.0).round() / 1000.0
        })
    })
}

mod imp {
    use super::*;

    /// The box's TextView, its code blocks' one rounded shade and its quotes' bars drawn behind the text
    /// (ComposerView): GTK paints no paragraph background on an empty line.
    #[derive(Default)]
    pub struct ComposerView {
        pub code_blocks: RefCell<Vec<(usize, usize)>>,
        pub quotes: RefCell<Vec<(usize, usize)>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for ComposerView {
        const NAME: &'static str = "BaudeComposerView";
        type Type = super::ComposerView;
        type ParentType = gtk::TextView;
    }

    impl ObjectImpl for ComposerView {}
    impl WidgetImpl for ComposerView {}

    impl TextViewImpl for ComposerView {
        fn snapshot_layer(&self, layer: gtk::TextViewLayer, snapshot: gtk::Snapshot) {
            if layer != gtk::TextViewLayer::BelowText {
                return;
            }
            let view = self.obj();
            let buffer = view.buffer();
            let fg = view.color();
            let tone =
                |alpha: f32| gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), fg.alpha() * alpha);
            let span = |first: usize, last: usize| {
                let a = buffer.iter_at_line(first as i32)?;
                let b = buffer.iter_at_line(last as i32)?;
                let (y0, _) = view.line_yrange(&a);
                let (y1, h1) = view.line_yrange(&b);
                Some((y0 as f32, (y1 + h1 - y0) as f32))
            };
            let left = view.left_margin() as f32;
            for &(first, last) in self.quotes.borrow().iter() {
                if let Some((y, h)) = span(first, last) {
                    snapshot.append_color(
                        &tone(0.25),
                        &graphene::Rect::new(left, y, quote_rule() as f32, h),
                    );
                }
            }
            let visible = view.visible_rect();
            let x = left + 2.0;
            let width = (visible.x() + visible.width() - view.right_margin() + 8) as f32 - x;
            for &(first, last) in self.code_blocks.borrow().iter() {
                if let Some((y, h)) = span(first, last) {
                    let rect = graphene::Rect::new(x, y, width.max(0.0), h);
                    snapshot.push_rounded_clip(&gsk::RoundedRect::from_rect(rect, 6.0));
                    snapshot.append_color(&tone(0.07), &rect);
                    snapshot.pop();
                }
            }
        }
    }
}

glib::wrapper! {
    pub struct ComposerView(ObjectSubclass<imp::ComposerView>)
        @extends gtk::TextView, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Scrollable;
}

pub use client_core::composer::boxed::{BoxState, QueueAct};

/// The box, its strip of attachments over its text, its buttons; the queue under the conversation; the line saying
/// the context's full.
pub struct Composer {
    /// The box's column: the exhausted line, the box.
    pub root: gtk::Box,
    /// The queued messages, under the conversation (in its column, after the transcript).
    pub queue_box: gtk::Box,
    pub card: gtk::Overlay,
    pub view: ComposerView,
    pub buffer: gtk::TextBuffer,
    pub scroll: gtk::ScrolledWindow,
    pub head: gtk::Box,
    /// What's attached, in a row over the box (AttachTray's strip), scrolled sideways past its width.
    pub strip: gtk::Box,
    pub strip_scroll: gtk::ScrolledWindow,
    pub actions: gtk::Box,
    pub attach: gtk::Button,
    pub send: gtk::Button,
    pub exhausted: gtk::Label,
    pub slash: PickList,
    pub refs: PickList,
    pub state: RefCell<BoxState>,
    pub draft: RefCell<BoxDraft>,
    /// Text being put in by the app (a draft, a send's emptying), not typed.
    putting: Cell<bool>,
    /// GTK putting back an undo or redo, or the box's own bullets going in: no bullets made.
    undoing: Cell<bool>,
    styling: Cell<bool>,
    /// The chat's host, where the draft's saved and the queue kept.
    client: RefCell<Option<client_core::connection::Client>>,
    /// Enter's send, and Escape (true: taken), as the window does them.
    pub on_send: RefCell<Option<Rc<dyn Fn()>>>,
    pub on_escape: RefCell<Option<Rc<dyn Fn() -> bool>>>,
}

impl Composer {
    pub fn new() -> Rc<Self> {
        let (button, inset) = (px("composer.button"), px("composer.inset"));
        let view: ComposerView = glib::Object::builder()
            .property("wrap-mode", gtk::WrapMode::WordChar)
            .property("top-margin", PAD)
            .property("bottom-margin", PAD)
            .property("left-margin", PAD)
            .property("right-margin", inset + (button + 4) * 2 - 4 + PAD)
            .property("accepts-tab", false)
            .build();
        view.add_css_class("zoomable");
        let buffer = view.buffer();
        buffer.set_enable_undo(true);
        tags(&buffer, PAD);
        // (no scrollbar till the text's past the box's most: a shown one's least length kept it two lines tall)
        let scroll = gtk::ScrolledWindow::builder()
            .min_content_height(button + 2 * inset)
            .max_content_height(client_core::composer::MOST_HEIGHT)
            .propagate_natural_height(true)
            .hexpand(true)
            .child(&view)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .build();
        let head = gtk::Box::new(gtk::Orientation::Vertical, 0);
        head.add_css_class("composer-head");
        let strip = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        let strip_scroll = gtk::ScrolledWindow::builder()
            .child(&strip)
            .visible(false)
            .vexpand(false)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .build();
        let click = gtk::GestureClick::new();
        let focus = view.downgrade();
        click.connect_released(move |_, _, _, _| {
            if let Some(view) = focus.upgrade() {
                view.grab_focus();
            }
        });
        head.add_controller(click);
        let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
        body.append(&head);
        body.append(&scroll);
        let card = gtk::Overlay::builder()
            .child(&body)
            .hexpand(true)
            .overflow(gtk::Overflow::Hidden)
            .css_classes(["card", "composer-box"])
            .build();
        let actions = gtk::Box::builder()
            .spacing(4)
            .halign(gtk::Align::End)
            .valign(gtk::Align::End)
            .margin_end(inset)
            .margin_bottom(inset)
            .css_classes(["composer-actions"])
            .build();
        let attach = gtk::Button::builder()
            .icon_name("list-add-symbolic")
            .tooltip_text(say("attachments.attach_tip", &[]))
            .css_classes(["flat"])
            .build();
        let send = gtk::Button::builder()
            .css_classes(["composer-send"])
            .build();
        actions.append(&attach);
        actions.append(&send);
        card.add_overlay(&actions);
        let exhausted = gtk::Label::builder()
            .label(say("context_usage.exhausted", &[]))
            .xalign(0.0)
            .wrap(true)
            .visible(false)
            .css_classes(["dim-label", "context-exhausted"])
            .build();
        let root = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .margin_start(12)
            .margin_end(12)
            .margin_bottom(6)
            .build();
        root.append(&exhausted);
        root.append(&strip_scroll);
        root.append(&card);
        let queue_box = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(10)
            .margin_start(px("gap.chat-h"))
            .margin_end(px("gap.chat-h"))
            .visible(false)
            .build();
        let composer = Rc::new(Self {
            slash: PickList::new(card.upcast_ref(), true),
            refs: PickList::new(card.upcast_ref(), false),
            root,
            queue_box,
            card,
            view,
            buffer,
            scroll,
            head,
            strip,
            strip_scroll,
            actions,
            attach,
            send,
            exhausted,
            state: RefCell::default(),
            draft: RefCell::new(BoxDraft::new("session")),
            putting: Cell::new(false),
            undoing: Cell::new(false),
            styling: Cell::new(false),
            client: RefCell::default(),
            on_send: RefCell::default(),
            on_escape: RefCell::default(),
        });
        composer.set_busy(false);
        composer.connect_markdown();
        composer.place_actions();
        composer.connect_keys();
        composer
    }

    /// Text being put in by the app, not typed.
    pub fn is_putting(&self) -> bool {
        self.putting.get()
    }

    /// The text as it is in the box.
    pub fn text(&self) -> String {
        self.buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), true)
            .to_string()
    }

    /// What's written, as markdown to send (its bullets back to -).
    pub fn markdown(&self) -> String {
        text::to_markdown(&self.text())
    }

    pub fn caret(&self) -> usize {
        self.buffer.iter_at_mark(&self.buffer.get_insert()).offset() as usize
    }

    pub fn selection(&self) -> (usize, usize) {
        let anchor = self
            .buffer
            .iter_at_mark(&self.buffer.selection_bound())
            .offset() as usize;
        (anchor, self.caret())
    }

    /// text put in the box by the app, not typed; the caret where given, else at its end.
    pub fn put(&self, text: &str, caret: Option<(usize, usize)>) {
        // ("- " drawn as a bullet in what's put in too, as ComposerMarkdown does on any change)
        let bullets = Change {
            edits: text::make_bullets(text),
            select: None,
        };
        let shown = bullets.apply(text);
        let caret = caret.map(|(a, b)| (bullets.map(a), bullets.map(b)));
        let text = shown.as_str();
        self.putting.set(true);
        self.undoing.set(true);
        // (styled once, with the caret where it's going: styled as it went in, at the caret's old line, a heading's
        // line was laid out with its "# " and left a row of those glyphs above it)
        self.styling.set(true);
        self.buffer.begin_irreversible_action();
        self.buffer.set_text(text);
        self.buffer.end_irreversible_action();
        self.undoing.set(false);
        let n = text::chars(text);
        let (a, b) = caret.unwrap_or((n, n));
        self.select(a.min(n), b.min(n));
        self.styling.set(false);
        self.putting.set(false);
        self.restyle();
        // (drawn again once it's laid out: a heading's line first drawn with its "# " left a row of its old glyphs
        // above it; a redraw alone draws the same cached layout: the hidden tag set again remakes it)
        let card = self.card.downgrade();
        let buffer = self.buffer.downgrade();
        glib::idle_add_local_once(move || {
            if let Some(hidden) = buffer.upgrade().and_then(|b| b.tag_table().lookup("hidden")) {
                hidden.set_invisible(false);
                hidden.set_invisible(true);
            }
            if let Some(card) = card.upgrade() {
                card.queue_draw();
            }
        });
    }

    pub fn select(&self, anchor: usize, caret: usize) {
        let a = self.buffer.iter_at_offset(anchor as i32);
        let b = self.buffer.iter_at_offset(caret as i32);
        self.buffer.select_range(&b, &a);
    }

    /// A key's change made as one undo step, the selection it sets after it.
    pub fn apply(&self, change: &Change) {
        self.buffer.begin_user_action();
        for edit in &change.edits {
            let mut a = self.buffer.iter_at_offset(edit.start as i32);
            let mut b = self.buffer.iter_at_offset(edit.end as i32);
            self.buffer.delete(&mut a, &mut b);
            let mut at = self.buffer.iter_at_offset(edit.start as i32);
            self.buffer.insert(&mut at, &edit.insert);
        }
        if let Some((a, b)) = change.select {
            self.select(a, b);
        }
        self.buffer.end_user_action();
    }

    /// The send button: Send, or Stop while a turn runs (Composer.set_busy).
    pub fn set_busy(&self, busy: bool) {
        self.state.borrow_mut().busy = busy;
        let gated = !self.state.borrow().gates.is_empty();
        self.send.set_sensitive(busy || !gated);
        if busy {
            self.send.set_icon_name("media-playback-stop-symbolic");
            self.send.set_tooltip_text(Some(&say("composer.stop", &[])));
            self.send.add_css_class("destructive-action");
        } else {
            self.send.set_icon_name("baude-return-symbolic");
            self.send
                .set_tooltip_text(Some(&client_core::composer::send_tip()));
            self.send.remove_css_class("destructive-action");
        }
    }

    /// A reason what's written can't be sent now, on or off (Composer.gate).
    pub fn gate(&self, name: &'static str, on: bool) {
        self.state.borrow_mut().gate(name, on);
        self.send.set_sensitive(self.state.borrow().can_press());
    }

    /// The markdown drawn as typed (ComposerMarkdown): styled on every change and as the caret changes lines, its
    /// bullets made in the same undo step as what made them.
    fn connect_markdown(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.buffer.connect_changed(move |_| {
            let Some(me) = weak.upgrade() else { return };
            if !me.undoing.get() && !me.putting.get() {
                let edits = text::make_bullets(&me.text());
                if !edits.is_empty() {
                    me.undoing.set(true);
                    let caret = me.selection();
                    me.apply(&Change {
                        edits,
                        select: None,
                    });
                    let _ = caret;
                    me.undoing.set(false);
                }
            }
            me.restyle();
        });
        for (step, on) in [("undo", true), ("redo", true)] {
            let weak = Rc::downgrade(self);
            self.buffer.connect_local(step, false, move |_| {
                if let Some(me) = weak.upgrade() {
                    me.undoing.set(on);
                }
                None
            });
            let weak = Rc::downgrade(self);
            self.buffer.connect_local(step, true, move |_| {
                if let Some(me) = weak.upgrade() {
                    me.undoing.set(false);
                }
                None
            });
        }
        let weak = Rc::downgrade(self);
        self.buffer.connect_cursor_position_notify(move |_| {
            let Some(me) = weak.upgrade() else { return };
            let caret = me.caret();
            let text = me.text();
            // (a quote's hidden "> ": the caret never in it)
            let was = me.state.borrow().caret_was;
            if me.selection().0 == caret
                && let Some(to) = text::quote_caret(&text, caret, was)
            {
                me.select(to, to);
                return;
            }
            me.state.borrow_mut().caret_was = Some(caret);
            let line = text::line_of(&text, caret).0;
            if me.state.borrow().cursor_line != Some(line) {
                me.restyle();
            }
        });
    }

    /// The tags put on again from client-core's reading of the text (ComposerMarkdown.restyle_tags).
    pub fn restyle(&self) {
        if self.styling.replace(true) {
            return;
        }
        let text = self.text();
        let caret = self.caret();
        let styled = text::style(&text, caret);
        let buffer = &self.buffer;
        let (start, end) = buffer.bounds();
        for name in TAG_NAMES {
            buffer.remove_tag_by_name(name, &start, &end);
        }
        for depth in 0..6 {
            buffer.remove_tag_by_name(&format!("item{depth}"), &start, &end);
        }
        for (line, kind) in styled.lines.iter().enumerate() {
            let name = match kind {
                LineKind::Plain => continue,
                LineKind::Heading(level) => format!("h{}", level.min(&3)),
                LineKind::Quote => "quote".into(),
                LineKind::Item(depth) => format!("item{}", depth.min(&5)),
                LineKind::Code => "code".into(),
                LineKind::Fence => "fence".into(),
            };
            // (the whole line, its break too: a paragraph's look is its first character's, an empty line's its break)
            if let Some(a) = buffer.iter_at_line(line as i32) {
                let mut b = a;
                b.forward_line();
                buffer.apply_tag_by_name(&name, &a, &b);
            }
        }
        for span in &styled.spans {
            let name = match span.tag {
                Tag::Bold => "bold",
                Tag::Italic => "italic",
                Tag::Inline => "inline",
                Tag::Syntax => "syntax",
                Tag::Hidden => "hidden",
                Tag::Marker => "marker",
                Tag::Ref => "ref",
            };
            let a = buffer.iter_at_offset(span.start as i32);
            let b = buffer.iter_at_offset(span.end as i32);
            buffer.apply_tag_by_name(name, &a, &b);
        }
        // (the @names the catalogue knows, and the @search being typed)
        if let Some(space) = &self.state.borrow().space {
            let search = self.state.borrow().ref_word.clone();
            for (a, b) in
                mentions::marks(&text, space, search.as_ref().map(|(s, q)| (*s, q.as_str())))
            {
                buffer.apply_tag_by_name(
                    "ref",
                    &buffer.iter_at_offset(a as i32),
                    &buffer.iter_at_offset(b as i32),
                );
            }
        }
        self.state.borrow_mut().cursor_line = Some(text::line_of(&text, caret).0);
        let imp = self.view.imp();
        *imp.code_blocks.borrow_mut() = styled.code_blocks;
        *imp.quotes.borrow_mut() = styled.quotes;
        self.colours();
        self.view.queue_draw();
        self.styling.set(false);
    }

    /// The tags' colours from the view's text colour, so they suit light and dark (ComposerMarkdown.colours).
    fn colours(&self) {
        let fg = self.view.color();
        let tone = |alpha: f32| gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), fg.alpha() * alpha);
        let table = self.buffer.tag_table();
        let set = |name: &str, property: &str, rgba: gdk::RGBA| {
            if let Some(tag) = table.lookup(name) {
                tag.set_property(property, rgba);
            }
        };
        set("quote", "foreground-rgba", tone(0.85));
        set("fence", "foreground-rgba", tone(0.45));
        set("inline", "background-rgba", tone(0.10));
        set("marker", "foreground-rgba", tone(0.7));
        set("syntax", "foreground-rgba", tone(0.4));
        let accent = self
            .view
            .style_context()
            .lookup_color("accent_color")
            .unwrap_or(tone(1.0));
        set("ref", "foreground-rgba", accent);
    }

    /// The buttons in the bottom right, no lower than centred on the text's last line (Composer._place_actions).
    fn place_actions(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.card.connect_get_child_position(move |card, child| {
            let me = weak.upgrade()?;
            if child != me.actions.upcast_ref::<gtk::Widget>() {
                return None;
            }
            let (_, nat) = child.preferred_size();
            let (w, h) = (nat.width(), nat.height());
            let mut y = card.height() - h;
            let end = me.buffer.end_iter();
            let line = me.view.iter_location(&end);
            let (_, wy) = me.view.buffer_to_window_coords(
                gtk::TextWindowType::Widget,
                0,
                line.y() + line.height() / 2,
            );
            if let Some(at) = me
                .view
                .compute_point(card, &graphene::Point::new(0.0, wy as f32))
            {
                let buttons = h - child.margin_top() - child.margin_bottom();
                y = (child.margin_end() - child.margin_top())
                    .max(y.min((at.y() - buttons as f32 / 2.0) as i32 - child.margin_top()));
            }
            Some(gdk::Rectangle::new(card.width() - w, y, w, h))
        });
        let weak = Rc::downgrade(self);
        self.buffer.connect_changed(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                if let Some(me) = weak.upgrade() {
                    me.card.queue_allocate();
                }
                glib::ControlFlow::Break
            });
        });
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_value_changed(move |_| {
            if let Some(me) = weak.upgrade() {
                me.card.queue_allocate();
                // (all of it drawn again: a scroll of a pixel or two left a row of the text where it was)
                me.card.queue_draw();
            }
        });
        // (the scrollbar shown once the text's past the box's most, hidden under it: after this layout)
        let weak = Rc::downgrade(self);
        self.scroll.vadjustment().connect_changed(move |adj| {
            let over = adj.upper() - adj.page_size() > 0.5;
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(me) = weak.upgrade() {
                    let want = if over {
                        gtk::PolicyType::Automatic
                    } else {
                        gtk::PolicyType::External
                    };
                    if me.scroll.policy().1 != want {
                        me.scroll.set_policy(gtk::PolicyType::Never, want);
                    }
                }
            });
        });
    }

    /// The strip of what's attached, over the text (AttachTray): an image's thumbnail, a file's chip, each with ✕.
    pub fn draw_attachments(self: &Rc<Self>) {
        while let Some(child) = self.strip.first_child() {
            self.strip.remove(&child);
        }
        let atts = self.state.borrow().atts.clone();
        self.strip_scroll.set_visible(!atts.is_empty());
        for (i, att) in atts.iter().enumerate() {
            let chip = gtk::Box::builder()
                .spacing(4)
                .valign(gtk::Align::Center)
                .css_classes(["attach-chip"])
                .tooltip_text(att.tip())
                .build();
            match (
                &att.kind,
                att.data.as_deref().and_then(|d| attach::thumbnail(d, 48)),
            ) {
                (Kind::Image, Some(thumb)) => {
                    let (w, h) = thumb.dimensions();
                    let bytes = glib::Bytes::from_owned(thumb.into_raw());
                    let texture = gdk::MemoryTexture::new(
                        w as i32,
                        h as i32,
                        gdk::MemoryFormat::R8g8b8a8,
                        &bytes,
                        w as usize * 4,
                    );
                    // (its size at once, 48px square, as attachment_widget's FixedPicture)
                    let picture = gtk::Picture::builder()
                        .paintable(&texture)
                        .can_shrink(true)
                        .width_request(48)
                        .height_request(48)
                        .css_classes(["attach-thumb"])
                        .build();
                    chip.append(&picture);
                }
                _ => {
                    chip.append(&gtk::Image::from_icon_name(match att.kind {
                        Kind::Pdf => "x-office-document-symbolic",
                        _ => "text-x-generic-symbolic",
                    }));
                    chip.append(
                        &gtk::Label::builder()
                            .label(att.short_name())
                            .ellipsize(pango::EllipsizeMode::Middle)
                            .max_width_chars(22)
                            .build(),
                    );
                }
            }
            // (its ✕ beside it, an image's too: attachment_widget)
            chip.append(&self.drop_button(i));
            self.strip.append(&chip);
        }
    }

    fn drop_button(self: &Rc<Self>, i: usize) -> gtk::Button {
        let close = gtk::Button::builder()
            .icon_name("window-close-symbolic")
            .tooltip_text(say("common.remove", &[]))
            .valign(gtk::Align::Center)
            .css_classes(["flat", "circular"])
            .build();
        let weak = Rc::downgrade(self);
        close.connect_clicked(move |_| {
            if let Some(me) = weak.upgrade() {
                {
                    let mut st = me.state.borrow_mut();
                    if i < st.atts.len() {
                        st.atts.remove(i);
                    }
                }
                me.draw_attachments();
            }
        });
        close
    }

    /// Attachments taken in (pasted, dropped, picked).
    pub fn add_attachments(self: &Rc<Self>, atts: Vec<Attachment>) {
        if atts.is_empty() {
            return;
        }
        self.state.borrow_mut().atts.extend(atts);
        self.draw_attachments();
        self.view.grab_focus();
    }

    /// The queued messages drawn under the conversation (QueuedTurn): grey bubbles, ✕ ↑ and revert fading in on hover.
    pub fn draw_queue(
        self: &Rc<Self>,
        ctx: &crate::transcript::Ctx,
        on: impl Fn(&str, QueueAct) + Clone + 'static,
    ) {
        while let Some(child) = self.queue_box.first_child() {
            self.queue_box.remove(&child);
        }
        let turns = self.state.borrow().queue.turns.clone();
        self.queue_box.set_visible(!turns.is_empty());
        for turn in turns {
            self.queue_box.append(&queued_turn(&turn, ctx, on.clone()));
        }
    }
}

/// One queued message's row (chatparts.QueuedTurn).
fn queued_turn(
    turn: &Queued,
    ctx: &crate::transcript::Ctx,
    on: impl Fn(&str, QueueAct) + Clone + 'static,
) -> gtk::Box {
    let row = gtk::Box::builder().spacing(6).hexpand(true).build();
    let bubble = crate::transcript::markdown(&turn.text, ctx);
    bubble.set_halign(gtk::Align::End);
    bubble.set_hexpand(false);
    bubble.add_css_class("user-bubble");
    bubble.add_css_class("queued-bubble");
    if !turn.atts.is_empty() {
        let names: Vec<String> = turn.atts.iter().map(Attachment::short_name).collect();
        let line = gtk::Label::builder()
            .label(names.join(", "))
            .xalign(0.0)
            .css_classes(["dim-label", "caption"])
            .build();
        bubble.prepend(&line);
    }
    let buttons = gtk::Box::builder()
        .spacing(2)
        .hexpand(true)
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .opacity(0.0)
        .can_target(false)
        .build();
    for (icon, tip, act) in [
        (
            "window-close-symbolic",
            "chat_turns.queued_delete",
            QueueAct::Drop,
        ),
        ("↑", "chat_turns.queued_send_now", QueueAct::SendNow),
        (
            "view-refresh-symbolic",
            "chat_turns.queued_edit",
            QueueAct::Edit,
        ),
    ] {
        let child: gtk::Widget = if icon == "↑" {
            gtk::Label::builder()
                .label("↑")
                .css_classes(["queue-arrow"])
                .build()
                .upcast()
        } else {
            gtk::Image::builder()
                .icon_name(icon)
                .pixel_size(12)
                .build()
                .upcast()
        };
        let button = gtk::Button::builder()
            .child(&child)
            .tooltip_text(say(tip, &[]))
            .css_classes(["flat", "circular", "revert-turn"])
            .build();
        let (on, id) = (on.clone(), turn.id.clone());
        button.connect_clicked(move |_| on(&id, act));
        buttons.append(&button);
    }
    row.append(&buttons);
    row.append(&bubble);
    let hover = gtk::EventControllerMotion::new();
    let fade = |buttons: &gtk::Box, on: bool| {
        buttons.set_can_target(on);
        let target = libadwaita::PropertyAnimationTarget::new(buttons, "opacity");
        let animation = libadwaita::TimedAnimation::new(
            buttons,
            buttons.opacity(),
            if on { 1.0 } else { 0.0 },
            150,
            target,
        );
        animation.set_easing(libadwaita::Easing::EaseOutQuad);
        animation.play();
    };
    let shown = buttons.clone();
    hover.connect_enter(move |_, _, _| fade(&shown, true));
    let hidden = buttons.clone();
    hover.connect_leave(move |_| fade(&hidden, false));
    row.add_controller(hover);
    row
}

const TAG_NAMES: [&str; 13] = [
    "code", "fence", "quote", "inline", "bold", "italic", "h1", "h2", "h3", "marker", "syntax",
    "hidden", "ref",
];

/// The box's tags (ComposerMarkdown.__init__).
fn tags(buffer: &gtk::TextBuffer, left: i32) {
    let mono = "monospace";
    buffer.create_tag(
        Some("code"),
        &[
            ("family", &mono),
            ("scale", &code_scale()),
            ("left-margin", &(left + 8)),
        ],
    );
    buffer.create_tag(
        Some("fence"),
        &[
            ("family", &mono),
            ("scale", &code_scale()),
            ("left-margin", &(left + 8)),
        ],
    );
    buffer.create_tag(
        Some("quote"),
        &[(
            "left-margin",
            &(left + quote_rule() + px("markdown.quote-pad")),
        )],
    );
    buffer.create_tag(Some("inline"), &[("family", &mono), ("scale", &code_scale())]);
    buffer.create_tag(
        Some("bold"),
        &[("weight", &(pango::Weight::Bold.into_glib()))],
    );
    buffer.create_tag(Some("italic"), &[("style", &pango::Style::Italic)]);
    for (level, scale) in text::HEADING_SCALE.iter().enumerate() {
        buffer.create_tag(
            Some(&format!("h{}", level + 1)),
            &[
                ("weight", &(pango::Weight::Bold.into_glib())),
                ("scale", scale),
            ],
        );
    }
    buffer.create_tag(
        Some("marker"),
        &[("weight", &(pango::Weight::Bold.into_glib()))],
    );
    buffer.create_tag(Some("syntax"), &[]);
    buffer.create_tag(Some("hidden"), &[("invisible", &true)]);
    buffer.create_tag(Some("ref"), &[]);
    for depth in 0..6 {
        // (a hanging indent: a wrapped item's lines under its text)
        buffer.create_tag(
            Some(&format!("item{depth}")),
            &[
                ("left-margin", &(left + 6 + text::INDENT_STEP * depth + 18)),
                ("indent", &-18i32),
            ],
        );
    }
}

/// The box as its host's draft reads and writes it.
pub struct Boxed<'a>(pub &'a Composer);

impl DraftBox for Boxed<'_> {
    fn read(&self) -> String {
        self.0.markdown()
    }

    fn text(&self) -> String {
        self.0.text()
    }

    fn caret(&self) -> (usize, usize) {
        let (a, b) = self.0.selection();
        (b, a)
    }

    fn put(&mut self, text: &str, caret: Option<(usize, usize)>) {
        self.0.put(text, caret.map(|(c, a)| (a, c)));
    }
}

use glib::translate::IntoGlib;
