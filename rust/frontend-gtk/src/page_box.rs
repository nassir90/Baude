//! A page of notes written in one box, its Markdown formatted as it's typed as every message box of Baude's is
//! (markdown_input::dress_page): Record's notes and the side panel's Memory and docs pages. Nothing is swapped or shown
//! as it's clicked, so nothing jumps; its keys are a text box's own (Backspace joining lines, selection across them);
//! Enter on a list item starts the next (client_core::composer::continue_list, as the chat's box); ⌘-click (Ctrl
//! elsewhere) on a link follows it. Lists' bullets are real ones while it's written and "-" again in what it gives.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use client_core::markdown_page::{self as page, LinkTo};
use gtk::{gdk, glib, prelude::*};
use gtk4 as gtk;

/// The page's text this far in from its column's edges.
pub const MARGIN: i32 = 22;

pub struct PageBox {
    pub view: gtk::TextView,
    loading: Cell<bool>,
    typed: RefCell<Option<Box<dyn Fn(String)>>>,
    link: RefCell<Option<Box<dyn Fn(LinkTo)>>>,
}

/// Whether a click with these keys held follows a link: ⌘ on a Mac, Ctrl elsewhere (either, so a habit from the
/// other works).
fn follows(state: gdk::ModifierType) -> bool {
    state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK)
}

impl PageBox {
    pub fn new() -> Rc<Self> {
        let view = gtk::TextView::builder()
            .wrap_mode(gtk::WrapMode::WordChar)
            .left_margin(MARGIN)
            .right_margin(MARGIN)
            .top_margin(7)
            .bottom_margin(40)
            .pixels_above_lines(3)
            .accepts_tab(false)
            .css_classes(["page-box", "zoomable"])
            .build();
        crate::markdown_input::dress_page(&view);
        let me = Rc::new(Self {
            view,
            loading: Cell::new(false),
            typed: RefCell::default(),
            link: RefCell::default(),
        });
        let weak = Rc::downgrade(&me);
        me.view.buffer().connect_changed(move |_| {
            if let Some(me) = weak.upgrade()
                && !me.loading.get()
                && let Some(typed) = me.typed.borrow().as_ref()
            {
                typed(me.text());
            }
        });
        // (⌘-click on a link: what it names opened; a plain click is the text's, placing the caret)
        let click = gtk::GestureClick::builder().button(gdk::BUTTON_PRIMARY).build();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&me);
        click.connect_pressed(move |gesture, n, x, y| {
            let Some(me) = weak.upgrade() else { return };
            if n != 1 || !follows(gesture.current_event_state()) {
                return;
            }
            if let Some(to) = me.link_at(x, y) {
                gesture.set_state(gtk::EventSequenceState::Claimed);
                // (once the click's done with: what it opens may take this page away)
                let weak = Rc::downgrade(&me);
                glib::idle_add_local_once(move || {
                    if let Some(me) = weak.upgrade()
                        && let Some(link) = me.link.borrow().as_ref()
                    {
                        link(to);
                    }
                });
            }
        });
        me.view.add_controller(click);
        // (a hand over a link while ⌘ is held: it can be followed)
        let motion = gtk::EventControllerMotion::new();
        let weak = Rc::downgrade(&me);
        motion.connect_motion(move |m, x, y| {
            let Some(me) = weak.upgrade() else { return };
            let over = follows(m.current_event_state()) && me.link_at(x, y).is_some();
            me.view.set_cursor_from_name(Some(if over { "pointer" } else { "text" }));
        });
        me.view.add_controller(motion);
        me
    }

    /// Told the page's Markdown as it's written.
    pub fn connect_typed(&self, f: impl Fn(String) + 'static) {
        *self.typed.borrow_mut() = Some(Box::new(f));
    }

    /// Told a link ⌘-clicked.
    pub fn connect_link(&self, f: impl Fn(LinkTo) + 'static) {
        *self.link.borrow_mut() = Some(Box::new(f));
    }

    /// The page's Markdown (its bullets "-" again).
    pub fn text(&self) -> String {
        crate::markdown_input::text(&self.view)
    }

    /// The page given its Markdown (opened, or changed elsewhere) unless it says that already: only what differs
    /// taken out and put in (the caret, the scroll and what's to undo kept). Not handed on as typed.
    pub fn set_text(&self, markdown: &str) {
        if self.text() == markdown {
            return;
        }
        let buffer = self.view.buffer();
        let now = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        let shown = client_core::markdown_box::with_bullets(markdown);
        // (the scroller's place as it was: a change above what's shown doesn't move the page)
        let scroll = self.view.vadjustment().map(|a| (a.clone(), a.value()));
        let caret = buffer.cursor_position();
        self.loading.set(true);
        if now.is_empty() {
            // (the page first put in: not something to undo)
            buffer.begin_irreversible_action();
            buffer.set_text(&shown);
            buffer.end_irreversible_action();
        } else {
            crate::markdown_input::replace_changed(&buffer, &now, &shown);
        }
        buffer.place_cursor(&buffer.iter_at_offset(caret.min(buffer.char_count())));
        self.loading.set(false);
        if let Some((adjustment, value)) = scroll {
            adjustment.set_value(value);
            glib::idle_add_local_once(move || adjustment.set_value(value));
        }
    }

    /// The link at a place in the box (its own coordinates), if one's there: a [[page]], [text](target), an address.
    fn link_at(&self, x: f64, y: f64) -> Option<LinkTo> {
        let (bx, by) = self.view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
        let it = self.view.iter_at_location(bx, by)?;
        let mut start = it;
        start.set_line_offset(0);
        let mut end = start;
        if !end.ends_line() {
            end.forward_to_line_end();
        }
        let buffer = self.view.buffer();
        // (not in code: a link's brackets there are only text, as they're drawn)
        let all = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        let looks = client_core::markdown_box::marks(&all, None);
        if looks.get(it.line() as usize).is_some_and(|m| {
            matches!(m.look, Some(client_core::markdown_box::LineLook::Code | client_core::markdown_box::LineLook::Fence))
        }) {
            return None;
        }
        let line = buffer.text(&start, &end, true).to_string();
        let at = line.char_indices().nth(it.line_offset() as usize).map_or(line.len(), |(i, _)| i);
        page::links(&line).into_iter().find(|(r, _)| r.start <= at && at < r.end).map(|(_, to)| to)
    }
}
