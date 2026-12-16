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
use gtk::{gdk, gio, glib, prelude::*};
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

    /// Alt and an arrow as Org mode's on a heading or a list item (client_core::record::pages::org_key, both heads'):
    /// true if it was one of those where it applies (done, or nothing to do), else the box's own as ever. One step to
    /// undo.
    pub fn org_key(&self, key: client_core::record::pages::OrgKey, shift: bool) -> bool {
        let buffer = self.view.buffer();
        let value = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
        // (the buffer counts characters, the page's text bytes)
        let byte = |iter: &gtk::TextIter| value.char_indices().nth(iter.offset() as usize).map_or(value.len(), |(b, _)| b);
        let cursor = byte(&buffer.iter_at_mark(&buffer.get_insert()));
        let picked = buffer.selection_bounds().map(|(a, b)| byte(&a)..byte(&b));
        match client_core::record::pages::org_key(&value, cursor, picked, key, shift) {
            None => false,
            Some(None) => true,
            Some(Some(edit)) => {
                let chars = |text: &str, byte: usize| text[..byte].chars().count() as i32;
                let (from, to) = (chars(&value, edit.head), chars(&value, value.len() - edit.tail));
                buffer.begin_user_action();
                let (mut start, mut end) = (buffer.iter_at_offset(from), buffer.iter_at_offset(to));
                buffer.delete(&mut start, &mut end);
                let mut at = buffer.iter_at_offset(from);
                buffer.insert(&mut at, &edit.put);
                buffer.end_user_action();
                let now = buffer.text(&buffer.start_iter(), &buffer.end_iter(), true).to_string();
                buffer.place_cursor(&buffer.iter_at_offset(chars(&now, edit.caret.min(now.len()))));
                self.view.scroll_mark_onscreen(&buffer.get_insert());
                true
            }
        }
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

    /// ⌘F (Ctrl+F) in the page: a find bar, for its caller to put over it (BaudeInternal#674, C-661). Every match
    /// shaded as every find in the app is (found.match), the current one more strongly; Enter or ↓ the next, Shift+Enter
    /// or ↑ the one before; Esc closes it, the page's caret where the match was.
    pub fn find_bar(self: &Rc<Self>) -> gtk::SearchBar {
        let buffer = self.view.buffer();
        let [r, g, b, a] = crate::widgets::token_color("found.match").unwrap_or([0xff, 0xc8, 0x00, 89]);
        let shade = |alpha: f64| gdk::RGBA::new(f32::from(r) / 255., f32::from(g) / 255., f32::from(b) / 255., (f64::from(a) / 255. * alpha) as f32);
        // (its tags once, whatever asks again)
        let table = buffer.tag_table();
        if table.lookup("find-match").is_none() {
            table.add(&gtk::TextTag::builder().name("find-match").background_rgba(&shade(1.)).build());
            table.add(&gtk::TextTag::builder().name("find-current").background_rgba(&shade(2.2)).build());
        }
        let entry = gtk::SearchEntry::builder().hexpand(true).build();
        let count = gtk::Label::builder().css_classes(["dim-label", "caption"]).build();
        let row = gtk::Box::builder().spacing(8).build();
        row.append(&entry);
        row.append(&count);
        let bar = gtk::SearchBar::builder().child(&row).show_close_button(true).build();
        bar.connect_entry(&entry);
        // (the matches' places, and which is current)
        let found: Rc<RefCell<Vec<(i32, i32)>>> = Rc::default();
        let at = Rc::new(Cell::new(0usize));
        let show = {
            let (view, found, at, count) = (self.view.clone(), Rc::clone(&found), Rc::clone(&at), count.downgrade());
            Rc::new(move || {
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                buffer.remove_tag_by_name("find-current", &start, &end);
                let found = found.borrow();
                if let Some(c) = count.upgrade() {
                    c.set_label(&if found.is_empty() { String::new() } else { format!("{}/{}", at.get() + 1, found.len()) });
                }
                if let Some(&(a, b)) = found.get(at.get()) {
                    let (mut s, e) = (buffer.iter_at_offset(a), buffer.iter_at_offset(b));
                    buffer.apply_tag_by_name("find-current", &s, &e);
                    view.scroll_to_iter(&mut s, 0.2, false, 0., 0.5);
                }
            })
        };
        let research: Rc<dyn Fn()> = {
            let (view, found, at, show, entry) = (self.view.clone(), Rc::clone(&found), Rc::clone(&at), Rc::clone(&show), entry.downgrade());
            Rc::new(move || {
                let Some(e) = entry.upgrade() else { return };
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                buffer.remove_tag_by_name("find-match", &start, &end);
                let query = e.text().to_string();
                let mut hits = Vec::new();
                if !query.is_empty() {
                    let mut from = start;
                    while let Some((s, e)) = from.forward_search(&query, gtk::TextSearchFlags::CASE_INSENSITIVE, None) {
                        buffer.apply_tag_by_name("find-match", &s, &e);
                        hits.push((s.offset(), e.offset()));
                        from = e;
                        if hits.len() >= 2000 {
                            break;
                        }
                    }
                }
                *found.borrow_mut() = hits;
                let n = found.borrow().len();
                at.set(at.get().min(n.saturating_sub(1)));
                show();
            })
        };
        {
            let (research, at) = (Rc::clone(&research), Rc::clone(&at));
            entry.connect_search_changed(move |_| {
                at.set(0);
                research();
            });
        }
        // (the page changed while it's open (typed in, or written elsewhere): its matches found again)
        {
            let (research, bar) = (Rc::clone(&research), bar.downgrade());
            buffer.connect_changed(move |_| {
                if bar.upgrade().is_some_and(|b| b.is_search_mode()) {
                    research();
                }
            });
        }
        let step = {
            let (found, at, show) = (Rc::clone(&found), Rc::clone(&at), Rc::clone(&show));
            Rc::new(move |by: isize| {
                let n = found.borrow().len();
                if n == 0 {
                    return;
                }
                at.set(((at.get() as isize + by).rem_euclid(n as isize)) as usize);
                show();
            })
        };
        {
            let step = Rc::clone(&step);
            entry.connect_activate(move |_| step(1));
        }
        {
            let step = Rc::clone(&step);
            entry.connect_next_match(move |_| step(1));
        }
        {
            let step = Rc::clone(&step);
            entry.connect_previous_match(move |_| step(-1));
        }
        let keys = gtk::EventControllerKey::new();
        {
            let step = Rc::clone(&step);
            keys.connect_key_pressed(move |_, key, _, state| match key {
                gdk::Key::Return | gdk::Key::KP_Enter if state.contains(gdk::ModifierType::SHIFT_MASK) => {
                    step(-1);
                    glib::Propagation::Stop
                }
                gdk::Key::Down => {
                    step(1);
                    glib::Propagation::Stop
                }
                gdk::Key::Up => {
                    step(-1);
                    glib::Propagation::Stop
                }
                _ => glib::Propagation::Proceed,
            });
        }
        entry.add_controller(keys);
        // (closed: the shading gone, the caret on the match it was at, the keys the page's again)
        {
            let (view, found, at) = (self.view.clone(), Rc::clone(&found), Rc::clone(&at));
            bar.connect_search_mode_enabled_notify(move |b| {
                if b.is_search_mode() {
                    return;
                }
                let buffer = view.buffer();
                let (start, end) = buffer.bounds();
                buffer.remove_tag_by_name("find-match", &start, &end);
                buffer.remove_tag_by_name("find-current", &start, &end);
                if let Some(&(a, _)) = found.borrow().get(at.get()) {
                    buffer.place_cursor(&buffer.iter_at_offset(a));
                }
                view.grab_focus();
            });
        }
        // (⌘F / Ctrl+F in the page opens it, its words what's selected if anything is)
        let open = gtk::EventControllerKey::new();
        open.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let (bar, entry, view) = (bar.downgrade(), entry.downgrade(), self.view.downgrade());
            open.connect_key_pressed(move |_, key, _, state| {
                let primary = state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK);
                // (⌘⇧F is every chat's search, not this page's)
                if !(primary && !state.contains(gdk::ModifierType::SHIFT_MASK) && matches!(key, gdk::Key::f | gdk::Key::F)) {
                    return glib::Propagation::Proceed;
                }
                let (Some(bar), Some(entry), Some(view)) = (bar.upgrade(), entry.upgrade(), view.upgrade()) else {
                    return glib::Propagation::Proceed;
                };
                if let Some((s, e)) = view.buffer().selection_bounds() {
                    entry.set_text(&view.buffer().text(&s, &e, false));
                }
                bar.set_search_mode(true);
                entry.grab_focus();
                glib::Propagation::Stop
            });
        }
        self.view.add_controller(open);
        // (page.find: what the window's own ⌘F asks of the page that has the keys)
        let actions = gio::SimpleActionGroup::new();
        let act = gio::SimpleAction::new("find", None);
        {
            let (bar, entry) = (bar.downgrade(), entry.downgrade());
            act.connect_activate(move |_, _| {
                if let (Some(bar), Some(entry)) = (bar.upgrade(), entry.upgrade()) {
                    bar.set_search_mode(true);
                    entry.grab_focus();
                }
            });
        }
        actions.add_action(&act);
        self.view.insert_action_group("page", Some(&actions));
        bar
    }
}
