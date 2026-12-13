//! A selection across the chat's text (chatfind.ChatSelection). Each paragraph, list item, cell and code block is a
//! label of its own and GTK's selection stops at the end of the one it began in. A drag that stays in its label is
//! GTK's as ever (a double click's word, a link's click); one that goes on into another label is this one's from there:
//! what it passes of each label is shaded here, in reading order, and ⌘C / Ctrl+C copies it all, a blank line between
//! paragraphs. ⌘A / Ctrl+A takes the whole chat; a click, or Esc, lets it go.

use std::{cell::RefCell, rc::Rc};

use gtk::{gdk, glib, graphene, pango};
use gtk4 as gtk;
use libadwaita::prelude::*;

/// What's selected: from (label, byte) to (label, byte), the anchor where the drag began.
struct State {
    /// What holds the chat's labels (the conversation) and where the shading's drawn over it.
    root: gtk::Widget,
    marks: gtk::DrawingArea,
    anchor: Option<(gtk::Label, usize)>,
    head: Option<(gtk::Label, usize)>,
    /// Gone on into another label: this selection's, not GTK's.
    across: bool,
    pressed: bool,
    /// Where the pointer is in the chat's scroller, while a drag's going on.
    pointer: (f64, f64),
    /// The drag near the scroller's top or bottom scrolling it (chatfind.ChatSelection's edge ticks).
    ticking: Option<glib::SourceId>,
}

/// Made over root, its shading in marks (an overlay over root, of its size), heard on area (the chat's scroller).
pub fn attach(area: &gtk::ScrolledWindow, root: &gtk::Widget, marks: &gtk::DrawingArea) {
    let state = Rc::new(RefCell::new(State {
        root: root.clone(),
        marks: marks.clone(),
        anchor: None,
        head: None,
        across: false,
        pressed: false,
        pointer: (0., 0.),
        ticking: None,
    }));
    marks.set_can_target(false);
    MAIN.with_borrow_mut(|m| {
        m.retain(|s| s.upgrade().is_some());
        m.push(Rc::downgrade(&state));
    });
    let held = Rc::downgrade(&state);
    marks.set_draw_func(move |_, cr, _, _| {
        if let Some(state) = held.upgrade() {
            draw(&state.borrow(), cr);
        }
    });
    let legacy = gtk::EventControllerLegacy::new();
    legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
    // (the selection held by what hears the chat: it lasts as long as the chat's pane; the rest hold it weakly)
    let owned = Rc::clone(&state);
    let area_w = area.downgrade();
    legacy.connect_event(move |_, event| {
        let Some(area) = area_w.upgrade() else { return glib::Propagation::Proceed };
        event_heard(&owned, area.upcast_ref(), event)
    });
    area.add_controller(legacy);
    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    let held = Rc::downgrade(&state);
    keys.connect_key_pressed(move |keys, key, _, mods| {
        let Some(state) = held.upgrade() else { return glib::Propagation::Proceed };
        // (⌘ on macOS, Ctrl elsewhere, alone: not in a text field of the chat's, which has its own)
        let primary_mask = if cfg!(target_os = "macos") { gdk::ModifierType::META_MASK } else { gdk::ModifierType::CONTROL_MASK };
        let others = gdk::ModifierType::SHIFT_MASK | gdk::ModifierType::ALT_MASK;
        let primary = mods.contains(primary_mask) && !mods.intersects(others);
        let editing = keys
            .widget()
            .and_then(|w| w.root())
            .and_then(|r| gtk::prelude::RootExt::focus(&r))
            .is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>() || f.is::<gtk::Entry>());
        if !primary && key != gdk::Key::Escape || editing {
            return glib::Propagation::Proceed;
        }
        match key {
            gdk::Key::c | gdk::Key::C if state.borrow().across => {
                let text = selected_text(&state.borrow());
                // (nothing there now, the chat drawn again since: the label's own copy, as ever)
                if text.is_empty() {
                    clear(&state);
                    return glib::Propagation::Proceed;
                }
                state.borrow().root.clipboard().set_text(&text);
                glib::Propagation::Stop
            }
            gdk::Key::a | gdk::Key::A if primary => {
                select_all(&state);
                glib::Propagation::Stop
            }
            gdk::Key::Escape if state.borrow().across => {
                clear(&state);
                glib::Propagation::Stop
            }
            _ => glib::Propagation::Proceed,
        }
    });
    area.add_controller(keys);
    // (the chat redrawn or scrolled: the shading where its text is now)
    let held = Rc::downgrade(&state);
    area.vadjustment().connect_value_changed(move |_| {
        if let Some(state) = held.upgrade() {
            state.borrow().marks.queue_draw();
        }
    });
}

// (each window's chat's: the one in the window being used is what ⌘A and ⌘C take)
thread_local!(static MAIN: RefCell<Vec<std::rc::Weak<RefCell<State>>>> = const { RefCell::new(Vec::new()) });

/// The main chat's selection in the window being used (else the last one made).
fn main_state() -> Option<Rc<RefCell<State>>> {
    MAIN.with_borrow(|states| {
        let live: Vec<Rc<RefCell<State>>> = states.iter().filter_map(std::rc::Weak::upgrade).collect();
        live.iter()
            .find(|s| s.borrow().root.root().and_downcast::<gtk::Window>().is_some_and(|w| w.is_active()))
            .or_else(|| live.last())
            .cloned()
    })
}

/// The whole chat selected, as ⌘A does (the select-all scene).
pub fn select_all_main() {
    if let Some(state) = main_state() {
        select_all(&state);
    }
}

/// What ⌘C would copy now (the select-all scene says it on stderr).
pub fn main_text() -> String {
    main_state().map(|s| selected_text(&s.borrow())).unwrap_or_default()
}

/// The label under (x, y) of area, and the byte in its text there.
fn label_at(area: &gtk::Widget, root: &gtk::Widget, x: f64, y: f64) -> Option<(gtk::Label, usize)> {
    let mut widget = area.pick(x, y, gtk::PickFlags::DEFAULT)?;
    let label = loop {
        if let Some(label) = widget.downcast_ref::<gtk::Label>() {
            break label.clone();
        }
        widget = widget.parent()?;
    };
    if !label.is_selectable() || !label.is_ancestor(root) || inside_control(&label) {
        return None;
    }
    let at = area.compute_point(&label, &graphene::Point::new(x as f32, y as f32))?;
    Some((label.clone(), byte_at(&label, f64::from(at.x()), f64::from(at.y()))))
}

/// A label in a button, an entry or a picture's caption isn't the chat's text.
fn inside_control(label: &gtk::Label) -> bool {
    let mut w = label.parent();
    while let Some(p) = w {
        if p.is::<gtk::Button>() || p.is::<gtk::Expander>() || p.is::<gtk::Editable>() {
            return true;
        }
        w = p.parent();
    }
    false
}

/// The byte of label's text at (x, y) in it.
fn byte_at(label: &gtk::Label, x: f64, y: f64) -> usize {
    let layout = label.layout();
    let (ox, oy) = label.layout_offsets();
    let s = f64::from(pango::SCALE);
    let (_, index, trailing) = layout.xy_to_index(((x - f64::from(ox)) * s) as i32, ((y - f64::from(oy)) * s) as i32);
    let text = label.text();
    let mut at = index.max(0) as usize;
    for _ in 0..trailing {
        at += text[at.min(text.len())..].chars().next().map_or(0, char::len_utf8);
    }
    at.min(text.len())
}

/// Where an event of the window is in area.
fn point_in(area: &gtk::Widget, event: &gdk::Event) -> Option<(f64, f64)> {
    let (x, y) = event.position()?;
    let native = area.native()?;
    let (tx, ty) = native.surface_transform();
    let p = native.upcast_ref::<gtk::Widget>().compute_point(area, &graphene::Point::new((x - tx) as f32, (y - ty) as f32))?;
    Some((f64::from(p.x()), f64::from(p.y())))
}

fn event_heard(state: &Rc<RefCell<State>>, area: &gtk::Widget, event: &gdk::Event) -> glib::Propagation {
    let root = state.borrow().root.clone();
    match event.event_type() {
        gdk::EventType::ButtonPress => {
            let primary = event.downcast_ref::<gdk::ButtonEvent>().is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY);
            if !primary {
                return glib::Propagation::Proceed;
            }
            let shift = event.modifier_state().contains(gdk::ModifierType::SHIFT_MASK);
            let hit = point_in(area, event).and_then(|(x, y)| label_at(area, &root, x, y));
            let mut s = state.borrow_mut();
            // (Shift and a click: the selection made reach here)
            if shift && s.anchor.is_some() && hit.is_some() {
                s.head = hit;
                s.across = s.anchor.as_ref().map(|a| &a.0) != s.head.as_ref().map(|h| &h.0);
                if s.across
                    && let Some((label, _)) = &s.anchor
                {
                    label.select_region(0, 0);
                }
                s.pressed = true;
                s.marks.queue_draw();
                return if s.across { glib::Propagation::Stop } else { glib::Propagation::Proceed };
            }
            let was = s.across;
            s.anchor = hit.clone();
            s.head = hit;
            s.across = false;
            s.pressed = true;
            if was {
                s.marks.queue_draw();
            }
            glib::Propagation::Proceed
        }
        // (only while the button's down: a release lost outside the window doesn't leave hovering extending it)
        gdk::EventType::MotionNotify
            if state.borrow().pressed && event.modifier_state().contains(gdk::ModifierType::BUTTON1_MASK) =>
        {
            let Some((x, y)) = point_in(area, event) else { return glib::Propagation::Proceed };
            state.borrow_mut().pointer = (x, y);
            edge_scroll(state, area);
            let Some(hit) = label_at(area, &root, x, y) else {
                return if state.borrow().across { glib::Propagation::Stop } else { glib::Propagation::Proceed };
            };
            let mut s = state.borrow_mut();
            let Some(anchor) = s.anchor.clone() else { return glib::Propagation::Proceed };
            if !s.across && hit.0 == anchor.0 {
                return glib::Propagation::Proceed;
            }
            // (on into another label: this selection's from here; the label it began in lets its own go)
            if !s.across {
                anchor.0.select_region(0, 0);
            }
            s.across = true;
            s.head = Some(hit);
            s.marks.queue_draw();
            glib::Propagation::Stop
        }
        gdk::EventType::ButtonRelease => {
            let primary = event.downcast_ref::<gdk::ButtonEvent>().is_some_and(|b| b.button() == gdk::BUTTON_PRIMARY);
            let mut s = state.borrow_mut();
            // (only this selection's own press's release kept from the labels)
            let ours = primary && s.pressed && s.across;
            if primary {
                s.pressed = false;
                if let Some(tick) = s.ticking.take() {
                    tick.remove();
                }
            }
            if ours { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        }
        _ => glib::Propagation::Proceed,
    }
}

/// How near the scroller's top or bottom a drag scrolls it, and how fast: SPEED px a tick for each px past EDGE.
const EDGE: f64 = 28.;
const SPEED: f64 = 0.35;

/// A drag near the scroller's top or bottom: the chat scrolled on while it's there and the button's down, the
/// selection reaching what comes under the pointer (chatfind.ChatSelection's ticks).
fn edge_scroll(state: &Rc<RefCell<State>>, area: &gtk::Widget) {
    let past = |area: &gtk::Widget, y: f64| {
        let h = f64::from(area.height());
        if y < EDGE { y - EDGE } else if y > h - EDGE { y - (h - EDGE) } else { 0. }
    };
    if state.borrow().ticking.is_some() || past(area, state.borrow().pointer.1) == 0. {
        return;
    }
    let (held, area_w) = (Rc::downgrade(state), area.downgrade());
    let tick = glib::timeout_add_local(std::time::Duration::from_millis(16), move || {
        let (Some(state), Some(area)) = (held.upgrade(), area_w.upgrade()) else { return glib::ControlFlow::Break };
        let (x, y) = state.borrow().pointer;
        let by = past(&area, y);
        // (the button let go, a release this never heard too: stopped)
        let held_down = area.display().default_seat().and_then(|seat| seat.pointer()).is_none_or(|pointer| {
            area.native().and_then(|n| n.surface()).is_none_or(|surface| {
                surface.device_position(&pointer).is_none_or(|(_, _, mods)| mods.contains(gdk::ModifierType::BUTTON1_MASK))
            })
        });
        if !state.borrow().pressed || by == 0. || !held_down {
            state.borrow_mut().ticking = None;
            return glib::ControlFlow::Break;
        }
        if let Some(scroller) = area.downcast_ref::<gtk::ScrolledWindow>() {
            let adj = scroller.vadjustment();
            adj.set_value((adj.value() + by * SPEED).clamp(adj.lower(), (adj.upper() - adj.page_size()).max(adj.lower())));
        }
        // (what's under the pointer now, scrolled to: the selection's head)
        let root = state.borrow().root.clone();
        // (the pointer past the edge, out of the chat: what's at the edge it's past)
        let y = y.clamp(0., (f64::from(area.height()) - 1.).max(0.));
        if let Some(hit) = label_at(&area, &root, x, y) {
            let mut s = state.borrow_mut();
            if let Some(anchor) = s.anchor.clone()
                && (s.across || hit.0 != anchor.0)
            {
                if !s.across {
                    anchor.0.select_region(0, 0);
                }
                s.across = true;
                s.head = Some(hit);
                s.marks.queue_draw();
            }
        }
        glib::ControlFlow::Continue
    });
    state.borrow_mut().ticking = Some(tick);
}

fn clear(state: &Rc<RefCell<State>>) {
    let mut s = state.borrow_mut();
    s.across = false;
    s.anchor = None;
    s.head = None;
    s.marks.queue_draw();
}

/// Every label of the chat's text, in reading order.
fn labels(root: &gtk::Widget) -> Vec<gtk::Label> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>() {
            // (mapped: shown, not in a closed fold; a paragraph scrolled out of view is mapped still)
            if label.is_selectable() && label.is_mapped() && !inside_control(label) {
                out.push(label.clone());
            }
            continue;
        }
        let mut kids = Vec::new();
        let mut c = w.first_child();
        while let Some(k) = c {
            c = k.next_sibling();
            kids.push(k);
        }
        stack.extend(kids.into_iter().rev());
    }
    out
}

fn select_all(state: &Rc<RefCell<State>>) {
    let root = state.borrow().root.clone();
    let all = labels(&root);
    let (Some(first), Some(last)) = (all.first(), all.last()) else { return };
    first.select_region(0, 0);
    let mut s = state.borrow_mut();
    s.anchor = Some((first.clone(), 0));
    s.head = Some((last.clone(), last.text().len()));
    s.across = true;
    s.marks.queue_draw();
}

/// What's selected: (label, start byte, end byte), in reading order.
fn parts(s: &State) -> Vec<(gtk::Label, usize, usize)> {
    let (Some(a), Some(h)) = (&s.anchor, &s.head) else { return Vec::new() };
    if !s.across {
        return Vec::new();
    }
    let all = labels(&s.root);
    let (Some(ia), Some(ih)) = (all.iter().position(|l| *l == a.0), all.iter().position(|l| *l == h.0)) else {
        return Vec::new();
    };
    let ((i0, b0), (i1, b1)) = if (ia, a.1) <= (ih, h.1) { ((ia, a.1), (ih, h.1)) } else { ((ih, h.1), (ia, a.1)) };
    (i0..=i1)
        .map(|i| {
            let label = &all[i];
            let len = label.text().len();
            let start = if i == i0 { b0.min(len) } else { 0 };
            let end = if i == i1 { b1.min(len) } else { len };
            (label.clone(), start, end)
        })
        .filter(|(_, s, e)| e > s)
        .collect()
}

fn selected_text(s: &State) -> String {
    let mut out = String::new();
    let mut last_item = false;
    for (i, (label, start, end)) in parts(s).into_iter().enumerate() {
        let text = label.text();
        let (start, end) = (floor(&text, start), floor(&text, end));
        // (a list's item with its marker, indented as deep as it is, its items a line apart: chatfind's text)
        let item = list_marker(&label).filter(|_| start == 0);
        if i > 0 {
            out.push_str(if last_item && item.is_some() { "\n" } else { "\n\n" });
        }
        if let Some((depth, marker)) = &item {
            out.push_str(&"  ".repeat(*depth));
            out.push_str(&if marker.starts_with(['•', '◦']) { "-".to_owned() } else { marker.clone() });
            out.push(' ');
        }
        last_item = item.is_some();
        out.push_str(&text[start..end]);
    }
    out
}

/// A list item's body's marker ("•", "◦", "3.") and how deep its list is, if label is one (chat.rs's Block::Item row:
/// its marker beside it, the row indented 18 px a level).
fn list_marker(label: &gtk::Label) -> Option<(usize, String)> {
    // (the body may be wrapped (its logos drawn over it): the marker's beside what wraps it)
    let mut w: gtk::Widget = label.clone().upcast();
    let mark = (0..3).find_map(|_| {
        let found = w.prev_sibling().and_downcast::<gtk::Label>().filter(|m| m.has_css_class("md-marker"));
        if found.is_none() {
            w = w.parent()?;
        }
        found
    })?;
    let row = mark.parent()?;
    let depth = usize::try_from((row.margin_start() - 6) / 18).unwrap_or(0);
    Some((depth, mark.text().to_string()))
}

fn floor(text: &str, mut at: usize) -> usize {
    at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The shading: each selected run of each line of each label, on the accent, light.
fn draw(s: &State, cr: &gtk::cairo::Context) {
    let accent = crate::widgets::accent_rgba(&s.marks);
    cr.set_source_rgba(f64::from(accent.red()), f64::from(accent.green()), f64::from(accent.blue()), 0.3);
    let scale = f64::from(pango::SCALE);
    for (label, start, end) in parts(s) {
        let layout = label.layout();
        let (ox, oy) = label.layout_offsets();
        let mut iter = layout.iter();
        loop {
            if let Some(line) = iter.line_readonly() {
                let (top, bottom) = iter.line_yrange();
                let ranges = line.x_ranges(start as i32, end as i32);
                for pair in ranges.chunks(2) {
                    let [x0, x1] = [pair[0], pair.get(1).copied().unwrap_or(pair[0])];
                    if x1 <= x0 {
                        continue;
                    }
                    let a = graphene::Point::new(ox as f32 + (f64::from(x0) / scale) as f32, oy as f32 + (f64::from(top) / scale) as f32);
                    if let Some(p) = label.compute_point(&s.marks, &a) {
                        cr.rectangle(
                            f64::from(p.x()),
                            f64::from(p.y()),
                            f64::from(x1 - x0) / scale,
                            f64::from(bottom - top) / scale,
                        );
                    }
                }
            }
            if !iter.next_line() {
                break;
            }
        }
    }
    let _ = cr.fill();
}

