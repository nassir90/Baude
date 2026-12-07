//! A selection across a chat's text (chatfind.ChatSelection). Each paragraph, list item and code block is a label of
//! its own, and GTK's selection stops at the end of the one it began in. A drag that stays in its label is GTK's as
//! ever (a double click's word, a link's click); one that goes on to another label is this one's from there: what's
//! passed of each label is shaded over the chat, the view scrolls at its edges, and Copy takes it all, in reading
//! order. Shift and a click extends it; Ctrl+A or ⌘A takes the whole chat; a right click on it offers Copy.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use gtk::{gdk, glib, graphene, pango, prelude::*};
use gtk4 as gtk;

const EDGE: f64 = 28.0;
const DRAG_PX: f64 = 8.0;
const SPEED: f64 = 0.35;
const TOP_SPEED: f64 = 48.0;

#[derive(Default)]
struct State {
    /// (label, character) the selection began at.
    anchor: Option<(gtk::Label, i32)>,
    pressed: Option<gtk::Label>,
    pressed_at: (f64, f64),
    pointer: (f64, f64),
    dragging: bool,
    across: bool,
    /// What's selected, in order: (label, start, end) in characters.
    shown: Vec<(gtk::Label, i32, i32)>,
    labels: Vec<gtk::Label>,
    ticking: Option<glib::SourceId>,
}

pub struct ChatSelection {
    root: gtk::Widget,
    area: gtk::ScrolledWindow,
    marks: gtk::DrawingArea,
    state: RefCell<State>,
    copying: Cell<bool>,
}

fn walk(w: &gtk::Widget, out: &mut Vec<gtk::Label>) {
    if let Some(l) = w.downcast_ref::<gtk::Label>()
        && l.is_selectable()
        && l.is_mapped()
    {
        out.push(l.clone());
    }
    let mut c = w.first_child();
    while let Some(x) = c {
        walk(&x, out);
        c = x.next_sibling();
    }
}

/// Where a label's text is drawn in it (GTK 4 doesn't say): by its alignment.
fn origin(label: &gtk::Label) -> (f64, f64) {
    let layout = label.layout();
    let (_, logical) = layout.pixel_extents();
    let x = (label.xalign() as f64 * (label.width() - logical.width()) as f64 - logical.x() as f64).floor();
    let y = ((label.height() - logical.height()) as f64 * label.yalign() as f64).floor();
    (x, y)
}

fn char_at(label: &gtk::Label, x: f64, y: f64) -> i32 {
    let (ox, oy) = origin(label);
    let layout = label.layout();
    let (_, index, trailing) = layout.xy_to_index(((x - ox) * pango::SCALE as f64) as i32, ((y - oy) * pango::SCALE as f64) as i32);
    let text = layout.text();
    let index = (index.max(0) as usize).min(text.len());
    text[..index].chars().count() as i32 + trailing
}

fn byte_of(text: &str, chars: i32) -> usize {
    text.char_indices().nth(chars.max(0) as usize).map_or(text.len(), |(i, _)| i)
}

/// Where characters start..end of a label's text are, a rectangle a line, in target's coordinates.
fn rects(label: &gtk::Label, start: i32, end: i32, target: &impl IsA<gtk::Widget>) -> Vec<graphene::Rect> {
    let layout = label.layout();
    let text = layout.text();
    let (sb, eb) = (byte_of(&text, start) as i32, byte_of(&text, end) as i32);
    let (ox, oy) = origin(label);
    let Some(o) = label.compute_point(target, &graphene::Point::new(ox as f32, oy as f32)) else { return vec![] };
    let mut out = Vec::new();
    let mut it = layout.iter();
    loop {
        if let Some(line) = it.line_readonly() {
            let (a, b) = (line.start_index(), line.start_index() + line.length());
            if a < eb && b > sb {
                let (s, e) = (sb.max(a), eb.min(b));
                let x0 = layout.index_to_pos(s).x();
                let x1 = if e < b {
                    layout.index_to_pos(e).x()
                } else {
                    let (_, r) = it.line_extents();
                    r.x() + r.width()
                };
                let (y0, y1) = it.line_yrange();
                if x1 > x0 {
                    let s = pango::SCALE as f32;
                    out.push(graphene::Rect::new(o.x() + x0 as f32 / s, o.y() + y0 as f32 / s, (x1 - x0) as f32 / s, (y1 - y0) as f32 / s));
                }
            }
        }
        if !it.next_line() {
            return out;
        }
    }
}

impl ChatSelection {
    /// root: what holds the labels; area: its scroller (what's heard); over: an overlay with area as its child, the
    /// shading put in it.
    pub fn install(root: &impl IsA<gtk::Widget>, area: &gtk::ScrolledWindow, over: &gtk::Overlay) -> Rc<Self> {
        let marks = gtk::DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
        over.add_overlay(&marks);
        let this = Rc::new(Self {
            root: root.clone().upcast(),
            area: area.clone(),
            marks: marks.clone(),
            state: RefCell::default(),
            copying: Cell::new(false),
        });
        let weak = Rc::downgrade(&this);
        marks.set_draw_func(move |area, cr, _, _| {
            let Some(this) = weak.upgrade() else { return };
            let st = this.state.borrow();
            let _ = area;
            let fill = libadwaita::StyleManager::default().accent_color_rgba();
            cr.set_source_rgba(fill.red() as f64, fill.green() as f64, fill.blue() as f64, 0.3);
            for (label, s, e) in &st.shown {
                if !label.is_ancestor(&this.root) {
                    continue;
                }
                for r in rects(label, *s, *e, area) {
                    cr.rectangle(r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
                }
            }
            let _ = cr.fill();
        });
        let weak = Rc::downgrade(&this);
        area.vadjustment().connect_value_changed(move |_| {
            if let Some(this) = weak.upgrade()
                && !this.state.borrow().shown.is_empty()
            {
                this.marks.queue_draw();
            }
        });
        let legacy = gtk::EventControllerLegacy::new();
        legacy.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&this);
        legacy.connect_event(move |_, event| {
            let Some(this) = weak.upgrade() else { return glib::Propagation::Proceed };
            if this.event(event) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        area.add_controller(legacy);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&this);
        keys.connect_key_pressed(move |_, key, _, state| {
            let Some(this) = weak.upgrade() else { return glib::Propagation::Proceed };
            if this.key(key, state) { glib::Propagation::Stop } else { glib::Propagation::Proceed }
        });
        area.add_controller(keys);
        this
    }

    /// The chat drawn again: what was selected is gone with its labels.
    pub fn forget(&self) {
        let mut st = self.state.borrow_mut();
        st.labels.clear();
        if !st.shown.is_empty() {
            st.shown.clear();
            self.marks.queue_draw();
        }
    }

    /// What's selected across labels, as it reads: a blank line between paragraphs, in order.
    pub fn text(&self) -> String {
        let st = self.state.borrow();
        let parts: Vec<String> = st
            .shown
            .iter()
            .filter(|(l, _, _)| l.is_ancestor(&self.root))
            .map(|(l, s, e)| {
                let t = l.text();
                t[byte_of(&t, *s)..byte_of(&t, *e)].to_owned()
            })
            .collect();
        parts.join("\n\n")
    }

    fn copy(&self) {
        self.root.clipboard().set_text(&self.text());
    }

    fn collect(&self) {
        let mut out = Vec::new();
        walk(&self.root, &mut out);
        self.state.borrow_mut().labels = out;
    }

    pub fn select_all(&self) {
        self.collect();
        let mut st = self.state.borrow_mut();
        st.shown = st.labels.iter().map(|l| (l.clone(), 0, l.text().chars().count() as i32)).collect();
        if let Some(first) = st.labels.first().cloned() {
            st.anchor = Some((first, 0));
        }
        drop(st);
        self.marks.queue_draw();
    }

    fn pointer_in(&self, w: &impl IsA<gtk::Widget>) -> (f64, f64) {
        let Some(native) = self.root.native() else { return (0.0, 0.0) };
        let p = self.state.borrow().pointer;
        native
            .compute_point(w, &graphene::Point::new(p.0 as f32, p.1 as f32))
            .map_or((0.0, 0.0), |p| (p.x() as f64, p.y() as f64))
    }

    /// (label, character) under the pointer, else the nearest; not dragging, None on what isn't text (a button, an
    /// entry, the scrollbar): a press there is its own.
    fn hit(&self, dragging: bool) -> Option<(gtk::Label, i32)> {
        let (x, y) = self.pointer_in(&self.area);
        let mut w = self.area.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(x) = w {
            if x == *self.area.upcast_ref::<gtk::Widget>() {
                break;
            }
            if let Some(l) = x.downcast_ref::<gtk::Label>()
                && l.is_selectable()
                && l.is_ancestor(&self.root)
            {
                let (lx, ly) = self.pointer_in(l);
                return Some((l.clone(), char_at(l, lx, ly)));
            }
            if !dragging
                && (x.is::<gtk::Button>() || x.is::<gtk::Scrollbar>() || x.is::<gtk::Text>() || x.is::<gtk::TextView>() || x.is::<gtk::ListBoxRow>())
            {
                return None;
            }
            w = x.parent();
        }
        self.nearest()
    }

    fn nearest(&self) -> Option<(gtk::Label, i32)> {
        self.collect();
        let st = self.state.borrow();
        let y = self.pointer_in(&self.root).1;
        let mut low = f64::NEG_INFINITY;
        for l in &st.labels {
            let Some(b) = l.compute_bounds(&self.root) else { continue };
            let (top, bottom) = (b.y() as f64, (b.y() + b.height()) as f64);
            low = low.max(bottom);
            if y < top {
                return Some((l.clone(), 0));
            }
            if y <= low {
                let (lx, ly) = self.pointer_in(l);
                return Some((l.clone(), char_at(l, lx, ly)));
            }
        }
        st.labels.last().map(|l| (l.clone(), l.text().chars().count() as i32))
    }

    fn event(self: &Rc<Self>, event: &gdk::Event) -> bool {
        let kind = event.event_type();
        if !matches!(kind, gdk::EventType::ButtonPress | gdk::EventType::ButtonRelease | gdk::EventType::MotionNotify) {
            return false;
        }
        let Some(native) = self.root.native() else { return false };
        let (tx, ty) = native.surface_transform();
        let Some((x, y)) = event.position() else { return false };
        self.state.borrow_mut().pointer = (x - tx, y - ty);
        let state = event.modifier_state();
        match kind {
            gdk::EventType::ButtonRelease => self.release(),
            gdk::EventType::ButtonPress => {
                let button = event.downcast_ref::<gdk::ButtonEvent>().map_or(1, |b| b.button());
                if button == gdk::BUTTON_SECONDARY {
                    return self.context_menu();
                }
                if button != gdk::BUTTON_PRIMARY
                    || state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK)
                {
                    self.state.borrow_mut().dragging = false;
                    return false;
                }
                self.press(state.contains(gdk::ModifierType::SHIFT_MASK))
            }
            _ => {
                if !self.state.borrow().dragging {
                    return false;
                }
                if !state.contains(gdk::ModifierType::BUTTON1_MASK) {
                    return self.release();
                }
                self.motion()
            }
        }
    }

    fn press(self: &Rc<Self>, shift: bool) -> bool {
        let Some(hit) = self.hit(false) else {
            self.state.borrow_mut().dragging = false;
            return false;
        };
        let has_anchor = self.state.borrow().anchor.as_ref().is_some_and(|(l, _)| l.is_ancestor(&self.root));
        if shift && has_anchor {
            self.state.borrow_mut().dragging = true;
            self.begin_across();
            self.select_to(hit);
            return true;
        }
        self.clear();
        let (x, y) = self.pointer_in(&self.area);
        let picked = self.area.pick(x, y, gtk::PickFlags::DEFAULT);
        let mut st = self.state.borrow_mut();
        st.across = false;
        st.dragging = true;
        st.pressed_at = st.pointer;
        st.pressed = picked.filter(|w| w == hit.0.upcast_ref::<gtk::Widget>() || w.is_ancestor(&hit.0)).map(|_| hit.0.clone());
        st.anchor = Some(hit);
        false
    }

    fn clear(&self) {
        let pressed = self.state.borrow().pressed.clone();
        if let Some(l) = pressed
            && l.selection_bounds().is_some()
        {
            l.select_region(0, 0);
        }
        self.forget();
    }

    fn motion(self: &Rc<Self>) -> bool {
        let Some(hit) = self.hit(true) else { return false };
        let (across, pressed, moved) = {
            let st = self.state.borrow();
            let d = ((st.pointer.0 - st.pressed_at.0).powi(2) + (st.pointer.1 - st.pressed_at.1).powi(2)).sqrt();
            (st.across, st.pressed.clone(), d)
        };
        if !across {
            if pressed.as_ref() == Some(&hit.0) {
                return false;
            }
            if pressed.is_none() && moved < DRAG_PX {
                return false;
            }
            self.begin_across();
        }
        self.select_to(hit);
        true
    }

    fn release(&self) -> bool {
        let mut st = self.state.borrow_mut();
        st.dragging = false;
        if let Some(id) = st.ticking.take() {
            id.remove();
        }
        if st.across
            && let Some(l) = st.pressed.clone()
        {
            drop(st);
            glib::idle_add_local_once(move || {
                if l.selection_bounds().is_some() {
                    l.select_region(0, 0);
                }
            });
        }
        false
    }

    /// From here it's this one's: GTK's selection in the label it began in gone, the focus in the chat so Copy reaches
    /// it, and the view scrolled while the pointer's at its edges.
    fn begin_across(self: &Rc<Self>) {
        let pressed = {
            let mut st = self.state.borrow_mut();
            st.across = true;
            st.pressed.clone()
        };
        if let Some(l) = pressed
            && l.selection_bounds().is_some()
        {
            l.select_region(0, 0);
        }
        self.root.set_focusable(true);
        self.root.grab_focus();
        if self.state.borrow().ticking.is_none() {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local(Duration::from_millis(16), move || {
                let Some(this) = weak.upgrade() else { return glib::ControlFlow::Break };
                this.tick();
                glib::ControlFlow::Continue
            });
            self.state.borrow_mut().ticking = Some(id);
        }
    }

    fn tick(&self) {
        let y = self.pointer_in(&self.area).1;
        let h = self.area.height() as f64;
        let past = if y < EDGE { y - EDGE } else if y > h - EDGE { y - (h - EDGE) } else { 0.0 };
        if past != 0.0 {
            let adj = self.area.vadjustment();
            let before = adj.value();
            adj.set_value(before + (past * SPEED).clamp(-TOP_SPEED, TOP_SPEED));
            if adj.value() != before
                && let Some(hit) = self.hit(true)
            {
                self.select_to(hit);
            }
        }
    }

    fn select_to(&self, hit: (gtk::Label, i32)) {
        self.collect();
        let mut st = self.state.borrow_mut();
        let Some((a, at)) = st.anchor.clone() else { return };
        let (Some(first), Some(last)) = (st.labels.iter().position(|l| *l == a), st.labels.iter().position(|l| *l == hit.0)) else { return };
        let (mut first, mut last, mut at, mut to) = (first, last, at, hit.1);
        if (first, at) > (last, to) {
            std::mem::swap(&mut first, &mut last);
            std::mem::swap(&mut at, &mut to);
        }
        let shown: Vec<_> = (first..=last)
            .filter_map(|i| {
                let l = &st.labels[i];
                let len = l.text().chars().count() as i32;
                let (s, e) = (if i == first { at } else { 0 }, if i == last { to } else { len });
                (e > s).then(|| (l.clone(), s, e))
            })
            .collect();
        st.shown = shown;
        drop(st);
        self.marks.queue_draw();
    }

    fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        if !state.intersects(gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK) || state.contains(gdk::ModifierType::SHIFT_MASK) {
            return false;
        }
        let focus = self.root.root().and_then(|r| gtk::prelude::RootExt::focus(&r));
        if focus.as_ref().is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>()) {
            return false;
        }
        match key {
            gdk::Key::a | gdk::Key::A => {
                self.select_all();
                true
            }
            gdk::Key::c | gdk::Key::C if !self.state.borrow().shown.is_empty() => {
                self.copying.set(true);
                self.copy();
                true
            }
            _ => false,
        }
    }

    /// A right click on what's selected across labels: Copy.
    fn context_menu(self: &Rc<Self>) -> bool {
        let Some((label, _)) = self.hit(true) else { return false };
        if !self.state.borrow().shown.iter().any(|(l, _, _)| *l == label) {
            return false;
        }
        let pop = gtk::Popover::builder().has_arrow(false).build();
        let btn = gtk::Button::builder().label(client_core::copy::say("common.copy", &[])).css_classes(["flat"]).build();
        let (p, weak) = (pop.clone(), Rc::downgrade(self));
        btn.connect_clicked(move |_| {
            p.popdown();
            if let Some(this) = weak.upgrade() {
                this.copy();
            }
        });
        pop.set_child(Some(&btn));
        pop.set_parent(&self.root);
        let (x, y) = self.pointer_in(&self.root);
        pop.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        pop.connect_closed(|p| {
            let p = p.clone();
            glib::idle_add_local_once(move || p.unparent());
        });
        pop.popup();
        true
    }
}
