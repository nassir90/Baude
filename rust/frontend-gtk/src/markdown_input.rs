//! A message box's Markdown styled as it's typed (composerview.ComposerMarkdown), for every box a message is written
//! in: the chat's (Meta's too), an Inbox ask's reply, a side question's, the feedback note. client_core::markdown_box
//! reads the text; here its looks are put on as tags, on the lines that changed only (and the lines the caret left
//! and came to, whose markup shows or hides). Headings at the chat's sizes, bold, italic, `code` and code blocks in
//! the code font on a shade, quotes indented and faded, list items hanging, links and @names in the accent colour,
//! markup dim on the caret's line and hidden elsewhere; "- " a real bullet while it's written, "-" again in what's
//! sent (text).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::markdown_box::{self as md, LineLook, LineMarks, Mark};

use crate::widgets::px;
use gtk::{gdk, glib, pango, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

/// A list level's indent, and a bullet's hang (markdownview.INDENT_STEP).
const INDENT: i32 = 18;
/// A heading's size (composerview.HEADING_SCALE): h3 and deeper bold at the body's.
const HEADING_SCALE: [f64; 2] = [1.44, 1.2];
/// Code's size beside the text's.
const CODE_SCALE: f64 = 0.9;
/// A quote's indent (its rule's width and pad, .md-quote's).
const QUOTE_INDENT: i32 = 14;
const TAGS: [&str; 20] = [
    "code", "fence", "quote", "inline", "bold", "italic", "h1", "h2", "h3", "marker", "syntax", "hidden", "link",
    "mention", "item0", "item1", "item2", "item3", "item4", "item5",
];

struct Dressed {
    /// (weakly: the buffer's handlers hold this, and the view holds the buffer)
    view: gtk::glib::WeakRef<gtk::TextView>,
    /// The text and marks the tags were last put on for, and the caret's line then.
    was: RefCell<(String, Vec<LineMarks>)>,
    caret: Cell<i32>,
    styling: Cell<bool>,
    /// While GTK puts an undo or redo back: what it restores is already right (bullets not made again).
    undoing: Cell<bool>,
    /// The colours the tags were given for (the view's text colour, the accent).
    inked: RefCell<Option<(gdk::RGBA, gdk::RGBA)>>,
    /// A page's box (dress_page): its markup faint on every line, never hidden, so nothing moves as the caret does;
    /// its [[links]] to other pages in the accent, their brackets faint.
    page: bool,
}

/// view's text styled as it's typed, from now on.
pub fn dress(view: &gtk::TextView) {
    dress_as(view, false);
}

/// A page of notes' box styled as a message box is (Record's notes, a Bot's Memory and docs): the same looks, but its
/// markup faint on every line rather than hidden off the caret's (a click never reflows the page), and its [[links]]
/// drawn as links.
pub fn dress_page(view: &gtk::TextView) {
    dress_as(view, true);
}

fn dress_as(view: &gtk::TextView, page: bool) {
    let buffer = view.buffer();
    let left = view.left_margin();
    let table = buffer.tag_table();
    let add = |tag: gtk::TextTag| {
        if let Some(name) = tag.name()
            && table.lookup(&name).is_none()
        {
            table.add(&tag);
        }
    };
    let tag = |name: &str| gtk::TextTag::builder().name(name);
    add(tag("code").family("monospace").scale(CODE_SCALE).left_margin(left + 8).build());
    add(tag("fence").family("monospace").scale(CODE_SCALE).left_margin(left + 8).build());
    add(tag("quote").left_margin(left + QUOTE_INDENT).build());
    add(tag("inline").family("monospace").scale(CODE_SCALE).build());
    add(tag("bold").weight(700).build());
    add(tag("italic").style(pango::Style::Italic).build());
    add(tag("h1").weight(700).scale(HEADING_SCALE[0]).build());
    add(tag("h2").weight(700).scale(HEADING_SCALE[1]).build());
    add(tag("h3").weight(700).build());
    add(tag("marker").weight(700).build());
    add(tag("syntax").build());
    add(tag("hidden").invisible(true).build());
    add(tag("link").underline(pango::Underline::Single).build());
    add(tag("mention").weight(600).build());
    for depth in 0..6 {
        // (a hanging indent: a wrapped line goes on under the item's text, not its bullet)
        add(tag(&format!("item{depth}")).left_margin(left + 6 + INDENT * depth + INDENT).indent(-INDENT).build());
    }
    let me = Rc::new(Dressed {
        view: view.downgrade(),
        was: RefCell::default(),
        caret: Cell::new(-1),
        styling: Cell::new(false),
        undoing: Cell::new(false),
        inked: RefCell::default(),
        page,
    });
    let held = Rc::clone(&me);
    // (bullets made once what was typed is in, not while GTK's still putting it in: an edit inside its insert left the
    // iterators its own handlers go on with stale, "Invalid text buffer iterator" and
    // "gtk_accessible_text_get_contents: assertion 'end >= start' failed")
    buffer.connect_changed(move |_| {
        held.restyle();
        let weak = Rc::downgrade(&held);
        glib::idle_add_local_once(move || {
            if let Some(me) = weak.upgrade() {
                me.bullets();
            }
        });
    });
    let held = Rc::clone(&me);
    buffer.connect_notify_local(Some("cursor-position"), move |buffer, _| {
        if buffer.iter_at_mark(&buffer.get_insert()).line() != held.caret.get() {
            held.restyle();
        }
    });
    for (step, after) in [("undo", false), ("undo", true), ("redo", false), ("redo", true)] {
        let held = Rc::clone(&me);
        buffer.connect_local(step, after, move |_| {
            if after {
                // (cleared after the bullets queued by the undo's own change have been skipped: idles run in turn)
                let held = Rc::clone(&held);
                glib::idle_add_local_once(move || held.undoing.set(false));
            } else {
                held.undoing.set(true);
            }
            None
        });
    }
    // (the colours follow the theme's: light, dark, a theme package's; looked at as it's drawn again)
    let held = Rc::clone(&me);
    view.connect_map(move |_| held.restyle());
    let weak = Rc::downgrade(&me);
    let manager = adw::StyleManager::default();
    let handler = manager.connect_dark_notify(move |_| {
        if let Some(me) = weak.upgrade() {
            me.restyle();
        }
    });
    let held = std::cell::Cell::new(Some(handler));
    view.connect_destroy(move |_| {
        if let Some(handler) = held.take() {
            adw::StyleManager::default().disconnect(handler);
        }
    });
    // (Enter on a list item starts the next one, or ends the list on an empty one; Tab and Shift+Tab move list items
    // and a code block's lines in or out: client_core::composer)
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    keys.connect_key_pressed(|keys, key, _, state| {
        let Some(view) = keys.widget().and_downcast::<gtk::TextView>() else {
            return glib::Propagation::Proceed;
        };
        let held = gdk::ModifierType::CONTROL_MASK
            | gdk::ModifierType::META_MASK
            | gdk::ModifierType::ALT_MASK
            | gdk::ModifierType::SUPER_MASK;
        if state.intersects(held) {
            return glib::Propagation::Proceed;
        }
        let buffer = view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        let caret = buffer.iter_at_mark(&buffer.get_insert());
        let changed = match key {
            gdk::Key::Return | gdk::Key::KP_Enter if !state.contains(gdk::ModifierType::SHIFT_MASK) => {
                if buffer.has_selection() {
                    None
                } else {
                    client_core::composer::continue_list(&text, caret.offset() as usize)
                }
            }
            gdk::Key::Tab | gdk::Key::ISO_Left_Tab => {
                let (a, b) = buffer.selection_bounds().unwrap_or((caret, caret));
                let mut last = b.line() as usize;
                if b.line() > a.line() && b.starts_line() {
                    last -= 1;
                }
                let step = if key == gdk::Key::ISO_Left_Tab || state.contains(gdk::ModifierType::SHIFT_MASK) { -1 } else { 1 };
                client_core::composer::indent(&text, a.line() as usize, last, step).map(|new| {
                    // (the caret kept on its line, as far from its end)
                    let line = caret.line() as usize;
                    let old_len = text.split('\n').nth(line).map_or(0, |l| l.chars().count());
                    let from_end = old_len.saturating_sub(caret.line_offset() as usize);
                    let lines: Vec<&str> = new.split('\n').collect();
                    let new_len = lines.get(line).map_or(0, |l| l.chars().count());
                    let before: usize = lines.iter().take(line).map(|l| l.chars().count() + 1).sum();
                    let at = before + new_len.saturating_sub(from_end);
                    (new, at)
                })
            }
            _ => None,
        };
        let Some((new, at)) = changed else {
            return glib::Propagation::Proceed;
        };
        replace_changed(&buffer, &text, &new);
        buffer.place_cursor(&buffer.iter_at_offset(at as i32));
        view.scroll_mark_onscreen(&buffer.get_insert());
        glib::Propagation::Stop
    });
    view.add_controller(keys);
    // (what's in it already, a draft put back, given its bullets and looks)
    me.bullets();
    me.restyle();
}

/// buffer's text made new, from old, by taking out and putting in only what differs (one user action: one undo).
pub(crate) fn replace_changed(buffer: &gtk::TextBuffer, old: &str, new: &str) {
    let (a, b): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let start = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let room = a.len().min(b.len()) - start;
    let end = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    buffer.begin_user_action();
    let mut from = buffer.iter_at_offset(start as i32);
    let mut to = buffer.iter_at_offset((a.len() - end) as i32);
    buffer.delete(&mut from, &mut to);
    let put: String = b[start..b.len() - end].iter().collect();
    buffer.insert(&mut from, &put);
    buffer.end_user_action();
}

/// view's text as Markdown to send: its bullets "-" again.
pub fn text(view: &gtk::TextView) -> String {
    let buffer = view.buffer();
    md::to_markdown(&buffer.text(&buffer.start_iter(), &buffer.end_iter(), true))
}

impl Dressed {
    fn caret_line(&self) -> i32 {
        let Some(view) = self.view.upgrade() else { return -1 };
        let buffer = view.buffer();
        buffer.iter_at_mark(&buffer.get_insert()).line()
    }

    /// "- " made a real bullet as it's written (markdown_box::bullets_to_make): a character for a character, once what
    /// made it is in (its own undo step).
    fn bullets(&self) {
        if self.undoing.get() || self.styling.get() {
            return;
        }
        let Some(view) = self.view.upgrade() else { return };
        let buffer = view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        let caret = self.caret_line().max(0) as usize;
        let mut edits = md::bullets_to_make(&text, Some(caret));
        // (a page's: on the line being typed only, the rest of the page staying as it's written (a "* " item kept))
        if self.page {
            edits.retain(|(n, ..)| *n == caret);
        }
        if edits.is_empty() {
            return;
        }
        self.styling.set(true);
        buffer.begin_user_action();
        for (line, byte, glyph) in edits {
            let Some(mut start) = buffer.iter_at_line_index(line as i32, byte as i32) else { continue };
            let mut end = start;
            end.forward_char();
            buffer.delete(&mut start, &mut end);
            buffer.insert(&mut start, &glyph.to_string());
        }
        buffer.end_user_action();
        self.styling.set(false);
        // (its looks again, which the edits' own changes skipped while styling)
        self.restyle();
    }

    /// The tags' colours, from the view's text colour now and the accent.
    fn ink(&self, view: &gtk::TextView) {
        let fg = view.color();
        let accent = crate::widgets::accent_rgba(view);
        if self.inked.borrow().as_ref() == Some(&(fg, accent)) {
            return;
        }
        *self.inked.borrow_mut() = Some((fg, accent));
        let tone = |alpha: f32| gdk::RGBA::new(fg.red(), fg.green(), fg.blue(), fg.alpha() * alpha);
        let table = view.buffer().tag_table();
        let set = |name: &str, f: &dyn Fn(&gtk::TextTag)| {
            if let Some(tag) = table.lookup(name) {
                f(&tag);
            }
        };
        set("code", &|t| t.set_paragraph_background_rgba(Some(&tone(0.07))));
        set("fence", &|t| {
            t.set_paragraph_background_rgba(Some(&tone(0.07)));
            t.set_foreground_rgba(Some(&tone(0.45)));
        });
        set("quote", &|t| t.set_foreground_rgba(Some(&tone(client_core::prefs::token_number("markdown.quote-opacity") as f32))));
        set("inline", &|t| t.set_background_rgba(Some(&tone(0.10))));
        set("marker", &|t| t.set_foreground_rgba(Some(&tone(0.7))));
        set("syntax", &|t| t.set_foreground_rgba(Some(&tone(0.4))));
        set("link", &|t| t.set_foreground_rgba(Some(&accent)));
        set("mention", &|t| t.set_foreground_rgba(Some(&accent)));
    }

    /// The looks put on again where they changed: the lines markdown_box says differ, and the lines the caret left and
    /// came to.
    fn restyle(&self) {
        if self.styling.get() {
            return;
        }
        let Some(view) = self.view.upgrade() else { return };
        self.styling.set(true);
        self.ink(&view);
        let buffer = view.buffer();
        let text = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        let caret = self.caret_line();
        let marks = md::marks(&text, Some(caret.max(0) as usize));
        let mut lines: Vec<usize> = {
            let was = self.was.borrow();
            md::changed_lines((&was.0, &was.1), (&text, &marks)).collect()
        };
        for line in [self.caret.get(), caret] {
            if line >= 0 && (line as usize) < marks.len() && !lines.contains(&(line as usize)) {
                lines.push(line as usize);
            }
        }
        let texts: Vec<&str> = text.split('\n').collect();
        for n in lines {
            self.tag_line(&buffer, n, texts[n], &marks[n], n as i32 == caret);
        }
        *self.was.borrow_mut() = (text, marks);
        self.caret.set(caret);
        self.styling.set(false);
    }

    /// One line's tags taken off and put on again.
    fn tag_line(&self, buffer: &gtk::TextBuffer, n: usize, line: &str, marks: &LineMarks, caret: bool) {
        let Some(start) = buffer.iter_at_line(n as i32) else { return };
        // (its line break too: a line's paragraph looks, margins and shade, come from its first character, which for an
        // empty line is the break)
        let mut end = start;
        if !end.forward_line() {
            end = buffer.end_iter();
        }
        let table = buffer.tag_table();
        for name in TAGS {
            if let Some(tag) = table.lookup(name) {
                buffer.remove_tag(&tag, &start, &end);
            }
        }
        let whole = match marks.look {
            Some(LineLook::Code) => Some("code".to_owned()),
            Some(LineLook::Fence) => Some("fence".to_owned()),
            Some(LineLook::Quote) => Some("quote".to_owned()),
            Some(LineLook::Heading(level)) => Some(format!("h{}", level.min(3))),
            Some(LineLook::Item(depth)) => Some(format!("item{}", depth.min(5))),
            None => None,
        };
        if let Some(name) = whole {
            buffer.apply_tag_by_name(&name, &start, &end);
        }
        for (range, mark) in &marks.marks {
            let name = match mark {
                Mark::Inline => "inline",
                Mark::Bold => "bold",
                Mark::Italic => "italic",
                Mark::Link => "link",
                Mark::Mention => "mention",
                Mark::Marker => "marker",
                Mark::Markup | Mark::QuoteMarker if self.page => "syntax",
                Mark::Markup if caret => "syntax",
                Mark::Markup | Mark::QuoteMarker => "hidden",
            };
            let (Some(a), Some(b)) = (
                buffer.iter_at_line_index(n as i32, range.start.min(line.len()) as i32),
                buffer.iter_at_line_index(n as i32, range.end.min(line.len()) as i32),
            ) else {
                continue;
            };
            buffer.apply_tag_by_name(name, &a, &b);
        }
        // (a page's [[links]] to its other pages: their words a link's, their brackets faint)
        if self.page && marks.look != Some(LineLook::Code) && marks.look != Some(LineLook::Fence) {
            for (range, to) in client_core::markdown_page::links(line) {
                if !matches!(to, client_core::markdown_page::LinkTo::Page(_)) || !line[range.clone()].starts_with("[[") {
                    continue;
                }
                let at = |byte: usize| buffer.iter_at_line_index(n as i32, byte.min(line.len()) as i32);
                let (s, e) = (range.start, range.end);
                for (a, b, name) in [(s, s + 2, "syntax"), (s + 2, e.saturating_sub(2).max(s + 2), "link"), (e.saturating_sub(2), e, "syntax")] {
                    if let (Some(a), Some(b)) = (at(a), at(b)) {
                        buffer.apply_tag_by_name(name, &a, &b);
                    }
                }
            }
        }
    }
}

const COMPOSER_PAD: i32 = 10;

/// A message box (composerview.Composer): its text, styled as it's typed (dress), and its send button by the text's
/// last line. A side question's, and an Inbox ask's reply.
pub struct MessageBox {
    pub overlay: gtk::Overlay,
    pub actions: gtk::Box,
    pub root: gtk::Box,
    pub input: gtk::TextView,
    pub send: gtk::Button,
}

pub fn message_box(tip: &str) -> MessageBox {
    let (button, inset) = (px("composer.button"), px("composer.inset"));
    let input = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(COMPOSER_PAD)
        .bottom_margin(COMPOSER_PAD)
        .left_margin(COMPOSER_PAD)
        .right_margin(inset + button + COMPOSER_PAD)
        .accepts_tab(false)
        .vexpand(true)
        .css_classes(["zoomable"])
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .min_content_height(button + 2 * inset)
        .max_content_height(220)
        .propagate_natural_height(true)
        .hexpand(true)
        .vexpand(true)
        .child(&input)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::External)
        .build();
    // (its button by the text's last line, not the box's foot: over the text alone, the box under it as tall as
    // it's made)
    scroll.set_vexpand(false);
    let text = gtk::Overlay::builder()
        .child(&scroll)
        .hexpand(true)
        .valign(gtk::Align::Start)
        .build();
    let send = gtk::Button::builder()
        .icon_name("baude-return-symbolic")
        .tooltip_text(tip)
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .margin_end(inset)
        .margin_bottom(inset)
        .css_classes(["composer-send"])
        .build();
    let actions = gtk::Box::builder()
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .css_classes(["composer-actions"])
        .build();
    actions.append(&send);
    text.add_overlay(&actions);
    let root = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .hexpand(true)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["card", "composer-box"])
        .build();
    root.append(&text);
    root.set_cursor_from_name(Some("text"));
    // (a click anywhere in it is in the text)
    let click = gtk::GestureClick::new();
    let focus = input.clone();
    click.connect_pressed(move |_, _, _, _| {
        focus.grab_focus();
    });
    root.add_controller(click);
    dress(&input);
    MessageBox { root, input, send, overlay:text,actions }
}
