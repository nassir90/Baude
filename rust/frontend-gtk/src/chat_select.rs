//! A selection across the chat's text (chatfind.ChatSelection, from client-core's transcript::selection). Each
//! paragraph, list item, table cell and code line is a label of its own, and GTK's selection stops at the end of the
//! one it began in. A drag that stays in its label is GTK's as ever (a double click's word, a triple click's line, a
//! link's click); one that goes on to another label is this one's from there: what's passed of each label is shaded
//! over the chat (GTK lets one label hold a selection at a time), the view scrolls at its edges, and Copy takes it all
//! in reading order. Shift and a click extends it; Ctrl+A or ⌘A takes the whole chat; a press at a line's left edge
//! dragged up has that line whole (P642).

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::Duration,
};

use client_core::{
    copy::say,
    transcript::{
        Link,
        selection::{self as sel, Joint, Near},
    },
};
use gtk::{gdk, glib, graphene, pango, prelude::*};
use gtk4 as gtk;

/// The data key a list item's label keeps its marker under ("  " a depth, the marker, a space).
pub const LIST_PREFIX: &str = "baude-list-prefix";
/// The data key a label keeps its links under (its markup's <a href="L<n>">).
pub const LINKS: &str = "baude-links";

/// A list item's label (its first selectable label) told its marker, so it's copied with it.
pub fn mark_item(widget: &gtk::Widget, depth: usize, marker: &str) {
    if let Some(label) = walk(widget).into_iter().find_map(|w| w.downcast::<gtk::Label>().ok()) {
        // SAFETY: only ever set and read as a String under this key.
        unsafe { label.set_data(LIST_PREFIX, format!("{}{marker} ", "  ".repeat(depth))) };
    }
}

/// A label told its links (sel_label's), so a contracted one's copied as where it goes.
pub fn keep_links(label: &gtk::Label, links: Rc<Vec<Link>>) {
    // SAFETY: only ever set and read as an Rc<Vec<Link>> under this key.
    unsafe { label.set_data(LINKS, links) };
}

fn list_prefix(label: &gtk::Label) -> Option<String> {
    // SAFETY: set as a String under this key (mark_item).
    unsafe { label.data::<String>(LIST_PREFIX).map(|p| p.as_ref().clone()) }
}

fn walk(root: &gtk::Widget) -> Vec<gtk::Widget> {
    let mut out = Vec::new();
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        let mut kids = Vec::new();
        let mut c = w.first_child();
        while let Some(k) = c {
            c = k.next_sibling();
            kids.push(k);
        }
        out.push(w);
        stack.extend(kids.into_iter().rev());
    }
    out
}

fn chars(s: &str) -> usize {
    s.chars().count()
}

fn byte_of(s: &str, ch: usize) -> usize {
    s.char_indices().nth(ch).map_or(s.len(), |(b, _)| b)
}

/// Where a label's text is drawn in it.
fn origin(label: &gtk::Label) -> (f64, f64) {
    let (x, y) = label.layout_offsets();
    (x as f64, y as f64)
}

/// The character of a label's text at (x, y) in its coordinates: the nearest, off its text.
fn char_at(label: &gtk::Label, x: f64, y: f64) -> usize {
    let (ox, oy) = origin(label);
    let layout = label.layout();
    let (_, index, trailing) =
        layout.xy_to_index(((x - ox) * pango::SCALE as f64) as i32, ((y - oy) * pango::SCALE as f64) as i32);
    let text = layout.text();
    let index = (index.max(0) as usize).min(text.len());
    chars(text.get(..index).unwrap_or(&text)) + trailing.max(0) as usize
}

/// The character past the end of the line of a label's text at y.
fn line_end_at(label: &gtk::Label, y: f64) -> usize {
    let (_, oy) = origin(label);
    let layout = label.layout();
    let text = layout.text();
    let py = ((y - oy) * pango::SCALE as f64) as i32;
    let mut it = layout.iter();
    loop {
        let (_, y1) = it.line_yrange();
        let Some(line) = it.line_readonly() else { return chars(&text) };
        let end = ((line.start_index() + line.length()).max(0) as usize).min(text.len());
        if py < y1 || !it.next_line() {
            return chars(&text[..end]);
        }
    }
}

/// Where characters start to end of a label's text are, a rectangle a line, in target's coordinates.
fn passage_rects(label: &gtk::Label, start: usize, end: usize, target: &gtk::Widget) -> Vec<graphene::Rect> {
    let layout = label.layout();
    let text = layout.text();
    let (sb, eb) = (byte_of(&text, start) as i32, byte_of(&text, end) as i32);
    let (ox, oy) = origin(label);
    let Some(o) = label.compute_point(target, &graphene::Point::new(ox as f32, oy as f32)) else { return Vec::new() };
    if eb <= sb {
        return Vec::new();
    }
    let mut rects = Vec::new();
    let mut it = layout.iter();
    loop {
        let Some(line) = it.line_readonly() else { return rects };
        let (a, b) = (line.start_index(), line.start_index() + line.length());
        if a < eb && b > sb {
            let (s, e) = (sb.max(a), eb.min(b));
            let x0 = layout.index_to_pos(s).x();
            let x1 = if e < b {
                layout.index_to_pos(e).x()
            } else {
                let (_, logical) = it.line_extents();
                logical.x() + logical.width()
            };
            let (y0, y1) = it.line_yrange();
            if x1 > x0 {
                let k = pango::SCALE as f32;
                rects.push(graphene::Rect::new(
                    o.x() + x0 as f32 / k,
                    o.y() + y0 as f32 / k,
                    (x1 - x0) as f32 / k,
                    (y1 - y0) as f32 / k,
                ));
            }
        }
        if !it.next_line() {
            return rects;
        }
    }
}

/// A label's links, by the characters of its text they cover, and their index in its links (its markup's L<n>).
fn link_ranges(label: &gtk::Label) -> Vec<(usize, usize, usize)> {
    let markup = label.label();
    let mut out = Vec::new();
    let (mut at, mut opened): (usize, Option<(usize, usize)>) = (0, None);
    let mut rest = markup.as_str();
    while !rest.is_empty() {
        if let Some(end) = rest.strip_prefix('<').and_then(|r| r.find('>')) {
            let tag = &rest[1..end + 1];
            if let Some(href) = tag.strip_prefix("a href=\"L") {
                opened = href.split('"').next().and_then(|n| n.parse().ok()).map(|n| (at, n));
            } else if tag == "/a"
                && let Some((start, n)) = opened.take()
            {
                out.push((start, at, n));
            }
            rest = &rest[end + 2..];
            continue;
        }
        let len = if rest.starts_with('&') { rest.find(';').map_or(1, |e| e + 1) } else { rest.chars().next().map_or(1, char::len_utf8) };
        at += 1;
        rest = &rest[len..];
    }
    out
}

/// A label's text from start to end as it's copied: a contracted link wholly in it as where it goes (link_copied).
fn copied(label: &gtk::Label, start: usize, end: usize) -> String {
    let text: Vec<char> = label.text().chars().collect();
    let end = end.min(text.len());
    let start = start.min(end);
    // SAFETY: set as an Rc<Vec<Link>> under this key (keep_links).
    let links: Option<Rc<Vec<Link>>> = unsafe { label.data::<Rc<Vec<Link>>>(LINKS).map(|l| Rc::clone(l.as_ref())) };
    let mut out = String::new();
    let mut at = start;
    if let Some(links) = links {
        for (a, b, n) in link_ranges(label) {
            if let Some(link) = links.get(n)
                && link.contracted()
                && start <= a
                && b <= end
            {
                out.extend(&text[at..a]);
                out.push_str(&link.copied());
                at = b;
            }
        }
    }
    out.extend(&text[at..end]);
    out
}

/// What's put between it and the next as it's copied.
fn joint(label: &gtk::Label) -> Joint {
    if let Some(prefix) = list_prefix(label) {
        return Joint::Item(prefix);
    }
    let parent = label.parent();
    if let Some(grid) = parent.as_ref().and_then(|p| p.downcast_ref::<gtk::Grid>()) {
        let (_, row, _, _) = grid.query_child(label);
        return Joint::Cell { table: grid.as_ptr() as usize, row };
    }
    if ["diff-add", "diff-del", "diff-ctx"].iter().any(|c| label.has_css_class(c))
        && let Some(p) = parent
    {
        return Joint::Diff { block: p.as_ptr() as usize };
    }
    Joint::Para
}

/// Is w wholly outside what something between it and root clips to (a card cut a few lines down)?
fn clipped_away(w: &gtk::Widget, root: &gtk::Widget) -> bool {
    let mut p = w.parent();
    while let Some(q) = p {
        if &q == root {
            break;
        }
        if q.overflow() == gtk::Overflow::Hidden
            && let Some(b) = w.compute_bounds(&q)
            && (b.y() >= q.height() as f32 || b.y() + b.height() <= 0.0)
        {
            return true;
        }
        p = q.parent();
    }
    false
}

#[derive(Default)]
struct State {
    anchor: Option<(gtk::Label, usize)>,
    anchor_end: Option<usize>,
    pressed_label: Option<gtk::Label>,
    dragging: bool,
    across: bool,
    /// What's selected, in order: each label's (start, end, its text as it was).
    shown: Vec<(gtk::Label, usize, usize, String)>,
    labels: Vec<gtk::Label>,
    lengths: Vec<usize>,
    tops: Vec<f32>,
    bottoms: Vec<f32>,
    size: Option<(i32, i32)>,
    pointer: (f64, f64),
    pressed_at: (f64, f64),
    ticking: Option<glib::SourceId>,
}

pub struct ChatSelection {
    root: gtk::Widget,
    area: gtk::ScrolledWindow,
    marks: gtk::DrawingArea,
    state: RefCell<State>,
    settling: Cell<bool>,
}

/// What isn't text: a press on it is its own.
fn not_text(w: &gtk::Widget) -> bool {
    w.is::<gtk::Button>()
        || w.is::<gtk::Scrollbar>()
        || w.is::<gtk::Picture>()
        || w.is::<gtk::Text>()
        || w.is::<gtk::TextView>()
        || w.is::<gtk::Expander>()
        || w.is::<gtk::ListBoxRow>()
}

impl ChatSelection {
    /// root: what holds the labels; area: its scroller, whose parent overlay the shading's put in.
    pub fn new(root: &gtk::Widget, area: &gtk::ScrolledWindow) -> Rc<Self> {
        let marks = gtk::DrawingArea::builder().can_target(false).hexpand(true).vexpand(true).build();
        if let Some(over) = area.parent().and_downcast::<gtk::Overlay>() {
            over.add_overlay(&marks);
        }
        if let Some(view) = area.child().and_downcast::<gtk::Viewport>() {
            view.set_scroll_to_focus(false);
        }
        let this = Rc::new(Self {
            root: root.clone(),
            area: area.clone(),
            marks: marks.clone(),
            state: RefCell::default(),
            settling: Cell::new(false),
        });
        let weak = Rc::downgrade(&this);
        marks.set_draw_func(move |m, cr, _, _| {
            if let Some(this) = weak.upgrade() {
                this.draw(m, cr);
            }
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
        legacy.connect_event(move |_, event| match weak.upgrade() {
            Some(this) if this.event(event) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        area.add_controller(legacy);
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = Rc::downgrade(&this);
        keys.connect_key_pressed(move |_, key, _, state| match weak.upgrade() {
            Some(this) if this.key(key, state) => glib::Propagation::Stop,
            _ => glib::Propagation::Proceed,
        });
        area.add_controller(keys);
        this
    }

    /// What's selected across labels, in order, each still as it was.
    fn parts(&self) -> Vec<(gtk::Label, usize, usize)> {
        self.state
            .borrow()
            .shown
            .iter()
            .filter(|(l, _, _, text)| l.is_ancestor(&self.root) && l.text().as_str() == text)
            .map(|(l, s, e, _)| (l.clone(), *s, *e))
            .collect()
    }

    /// What's selected across labels, as it reads.
    pub fn text(&self) -> String {
        let parts: Vec<(String, Joint, usize)> =
            self.parts().iter().map(|(l, s, e)| (copied(l, *s, *e), joint(l), *s)).collect();
        sel::text(parts.iter().map(|(t, j, s)| (t.as_str(), j, *s)))
    }

    fn copy(&self) {
        self.root.clipboard().set_text(&self.text());
    }

    /// Nothing selected (the chat drawn again: its labels read again for the next one).
    pub fn clear(&self) {
        self.own_selection_gone();
        let mut st = self.state.borrow_mut();
        st.labels.clear();
        st.size = None;
        if !st.shown.is_empty() {
            st.shown.clear();
            drop(st);
            self.marks.queue_draw();
        }
    }

    /// The chat's labels read again before they're next needed (more of it drawn).
    pub fn forget_labels(&self) {
        self.state.borrow_mut().size = None;
    }

    fn own_selection_gone(&self) {
        let label = self.state.borrow().pressed_label.clone();
        if let Some(label) = label
            && label.is_ancestor(&self.root)
            && label.selection_bounds().is_some()
        {
            label.select_region(0, 0);
        }
    }

    fn select_all(&self) {
        self.collect();
        let (first, last) = {
            let st = self.state.borrow();
            match (st.labels.first(), st.labels.last()) {
                (Some(f), Some(l)) => (f.clone(), (l.clone(), *st.lengths.last().unwrap_or(&0))),
                _ => return,
            }
        };
        self.own_selection_gone();
        {
            let mut st = self.state.borrow_mut();
            st.anchor = Some((first, 0));
            st.anchor_end = None;
        }
        self.select_to(last);
    }

    fn draw(&self, marks: &gtk::DrawingArea, cr: &gtk::cairo::Context) {
        if self.state.borrow().shown.is_empty() {
            return;
        }
        self.collect();
        let accent = adw_accent();
        cr.set_source_rgba(accent.red() as f64, accent.green() as f64, accent.blue() as f64, 0.3);
        let target = marks.upcast_ref::<gtk::Widget>();
        let height = marks.height() as f32;
        for (label, start, end) in self.parts() {
            let Some(b) = label.compute_bounds(target) else { continue };
            if b.y() + b.height() < 0.0 || b.y() > height {
                continue; // (off the view: a selection can be the whole chat)
            }
            let rects = passage_rects(&label, start, end, target);
            if rects.is_empty() {
                continue;
            }
            // (no further than the scroller it's seen through, a code block's or a table's)
            let clip = label
                .ancestor(gtk::ScrolledWindow::static_type())
                .filter(|s| s != self.area.upcast_ref::<gtk::Widget>() && s.is_ancestor(&self.root))
                .and_then(|s| s.compute_bounds(target));
            cr.save().ok();
            if let Some(c) = clip {
                cr.rectangle(c.x() as f64, c.y() as f64, c.width() as f64, c.height() as f64);
                cr.clip();
            }
            for r in rects {
                cr.rectangle(r.x() as f64, r.y() as f64, r.width() as f64, r.height() as f64);
            }
            cr.fill().ok();
            cr.restore().ok();
        }
    }

    fn event(self: &Rc<Self>, event: &gdk::Event) -> bool {
        use gdk::EventType as E;
        let kind = event.event_type();
        if !matches!(kind, E::ButtonPress | E::ButtonRelease | E::MotionNotify) {
            return false;
        }
        let Some(native) = self.root.native() else { return false };
        let (tx, ty) = native.surface_transform();
        let Some((x, y)) = event.position() else { return false };
        self.state.borrow_mut().pointer = (x - tx, y - ty);
        let mods = event.modifier_state();
        let others = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK;
        match kind {
            E::ButtonRelease => self.release(),
            E::ButtonPress => {
                let button = event.downcast_ref::<gdk::ButtonEvent>().map_or(0, |b| b.button());
                if button == gdk::BUTTON_SECONDARY {
                    return self.context_menu();
                }
                if button != gdk::BUTTON_PRIMARY || mods.intersects(others) {
                    self.state.borrow_mut().dragging = false;
                    return false;
                }
                self.press(mods.contains(gdk::ModifierType::SHIFT_MASK))
            }
            _ => {
                if !self.state.borrow().dragging {
                    return false;
                }
                if !mods.contains(gdk::ModifierType::BUTTON1_MASK) {
                    return self.release();
                }
                self.motion()
            }
        }
    }

    /// The pointer in a widget's coordinates.
    fn pointer_in(&self, w: &impl IsA<gtk::Widget>) -> (f64, f64) {
        let Some(native) = self.root.native() else { return (0.0, 0.0) };
        let (x, y) = self.state.borrow().pointer;
        native
            .upcast_ref::<gtk::Widget>()
            .compute_point(w, &graphene::Point::new(x as f32, y as f32))
            .map_or((0.0, 0.0), |p| (p.x() as f64, p.y() as f64))
    }

    /// (label, character) under the pointer, else the nearest there is; not dragging, None on what isn't text.
    fn hit(&self, dragging: bool) -> Option<(gtk::Label, usize)> {
        let (x, y) = self.pointer_in(&self.area);
        let mut w = self.area.pick(x, y, gtk::PickFlags::DEFAULT);
        while let Some(widget) = w {
            if &widget == self.area.upcast_ref::<gtk::Widget>() {
                break;
            }
            if let Some(label) = widget.downcast_ref::<gtk::Label>()
                && label.is_selectable()
                && label.is_ancestor(&self.root)
            {
                let (lx, ly) = self.pointer_in(label);
                return Some((label.clone(), char_at(label, lx, ly)));
            }
            if !dragging && not_text(&widget) {
                return None;
            }
            w = widget.parent();
        }
        self.nearest()
    }

    /// The chat's labels in order, with where each is: read again once the chat's another size.
    fn collect(&self) {
        let size = (self.root.width(), self.root.height());
        {
            let st = self.state.borrow();
            if st.size == Some(size) && !st.labels.is_empty() {
                return;
            }
        }
        let labels: Vec<gtk::Label> = walk(&self.root)
            .into_iter()
            .filter_map(|w| w.downcast::<gtk::Label>().ok())
            .filter(|l| l.is_selectable() && l.is_mapped() && !clipped_away(l.upcast_ref(), &self.root))
            .collect();
        let (mut tops, mut bottoms) = (Vec::new(), Vec::new());
        let mut low = f32::NEG_INFINITY;
        for l in &labels {
            let (top, bottom) = l.compute_bounds(&self.root).map_or((low, low), |b| (b.y(), b.y() + b.height()));
            low = low.max(bottom);
            tops.push(top);
            bottoms.push(low);
        }
        let mut st = self.state.borrow_mut();
        st.lengths = labels.iter().map(|l| chars(&l.text())).collect();
        st.labels = labels;
        st.tops = tops;
        st.bottoms = bottoms;
        st.size = Some(size);
    }

    fn index(&self, label: &gtk::Label) -> Option<usize> {
        self.state.borrow().labels.iter().position(|l| l == label)
    }

    fn nearest(&self) -> Option<(gtk::Label, usize)> {
        self.collect();
        let y = self.pointer_in(&self.root).1 as f32;
        let st = self.state.borrow();
        Some(match sel::nearest(&st.tops, &st.bottoms, y)? {
            Near::End(i) => (st.labels[i].clone(), st.lengths[i]),
            Near::Start(i) => (st.labels[i].clone(), 0),
            Near::Across(i) => {
                let label = st.labels[i].clone();
                drop(st);
                let (lx, ly) = self.pointer_in(&label);
                let at = char_at(&label, lx, ly);
                (label, at)
            }
        })
    }

    /// End of hit's line when the pointer is at or left of the text, level with hit's label (P642).
    fn left_line_end(&self, hit: &(gtk::Label, usize)) -> Option<usize> {
        self.collect();
        let i = self.index(&hit.0)?;
        let y = self.pointer_in(&self.root).1 as f32;
        {
            let st = self.state.borrow();
            if y < st.tops[i] || y > st.bottoms[i] {
                return None;
            }
        }
        let (lx, ly) = self.pointer_in(&hit.0);
        if lx > origin(&hit.0).0 {
            return None;
        }
        let end = line_end_at(&hit.0, ly);
        (end > hit.1).then_some(end)
    }

    fn press(self: &Rc<Self>, shift: bool) -> bool {
        let Some(hit) = self.hit(false) else {
            self.state.borrow_mut().dragging = false;
            return false;
        };
        let anchored = self.state.borrow().anchor.as_ref().is_some_and(|(l, _)| l.is_ancestor(&self.root));
        if shift && anchored {
            self.state.borrow_mut().dragging = true;
            self.begin_across();
            self.select_to(hit);
            return true; // (the label would begin a selection of its own)
        }
        self.clear();
        let end = self.left_line_end(&hit);
        let (x, y) = self.pointer_in(&self.area);
        let picked = self.area.pick(x, y, gtk::PickFlags::DEFAULT);
        let mut st = self.state.borrow_mut();
        st.across = false;
        st.pressed_label = picked
            .filter(|w| w == hit.0.upcast_ref::<gtk::Widget>() || w.is_ancestor(&hit.0))
            .map(|_| hit.0.clone());
        st.anchor_end = end;
        st.anchor = Some(hit);
        st.dragging = true;
        st.pressed_at = st.pointer;
        false
    }

    fn motion(self: &Rc<Self>) -> bool {
        let Some(hit) = self.hit(true) else { return false };
        let (across, pressed, anchor, anchor_end, pointer, pressed_at) = {
            let st = self.state.borrow();
            (st.across, st.pressed_label.clone(), st.anchor.clone(), st.anchor_end, st.pointer, st.pressed_at)
        };
        if !across {
            let moved = ((pointer.0 - pressed_at.0).powi(2) + (pointer.1 - pressed_at.1).powi(2)).sqrt() as f32;
            let upward = pointer.1 < pressed_at.1;
            if pressed.as_ref() == Some(&hit.0)
                && sel::still_own(anchor.as_ref().map_or(0, |a| a.1), anchor_end, hit.1, upward, moved)
            {
                return false; // (in the label it began in: GTK's)
            }
            if pressed.is_none() && moved < sel::DRAG_PX {
                return false; // (a click beside the text that moved a little)
            }
            self.begin_across();
        }
        self.select_to(hit);
        true
    }

    fn release(self: &Rc<Self>) -> bool {
        let was = {
            let mut st = self.state.borrow_mut();
            let was = st.dragging;
            st.dragging = false;
            if let Some(id) = st.ticking.take() {
                id.remove();
            }
            was
        };
        if was && !self.settling.replace(true) {
            // (the release has to reach the label first, for its gestures to end)
            let weak = Rc::downgrade(self);
            glib::idle_add_local_full(glib::Priority::HIGH_IDLE, move || {
                if let Some(this) = weak.upgrade() {
                    this.settling.set(false);
                    if this.state.borrow().across {
                        this.own_selection_gone();
                    }
                }
                glib::ControlFlow::Break
            });
        }
        false
    }

    /// From here it's this one's: GTK's selection in the label it began in gone, the focus in the chat so Copy reaches it.
    fn begin_across(self: &Rc<Self>) {
        {
            let mut st = self.state.borrow_mut();
            st.across = true;
            st.size = None;
        }
        self.own_selection_gone();
        let focus = self.root.root().and_then(|r| r.focus());
        if !focus.is_some_and(|f| f == self.root || f.is_ancestor(&self.root)) {
            self.root.set_focusable(true);
            self.root.grab_focus();
        }
        if self.state.borrow().ticking.is_none() {
            let weak = Rc::downgrade(self);
            let id = glib::timeout_add_local(Duration::from_millis(sel::TICK_MS), move || match weak.upgrade() {
                Some(this) => this.tick(),
                None => glib::ControlFlow::Break,
            });
            self.state.borrow_mut().ticking = Some(id);
        }
    }

    fn select_to(&self, hit: (gtk::Label, usize)) {
        self.collect();
        let (anchor, anchor_end, upward) = {
            let st = self.state.borrow();
            (st.anchor.clone(), st.anchor_end, st.pointer.1 < st.pressed_at.1)
        };
        let Some((a, at)) = anchor else { return };
        let (Some(first), Some(last)) = (self.index(&a), self.index(&hit.0)) else { return };
        let want: Vec<(gtk::Label, usize, usize, String)> = {
            let st = self.state.borrow();
            sel::span((first, at), anchor_end, (last, hit.1), upward, &st.lengths)
                .into_iter()
                .map(|(i, s, e)| (st.labels[i].clone(), s, e, st.labels[i].text().to_string()))
                .collect()
        };
        let changed = self.state.borrow().shown != want;
        if changed {
            self.state.borrow_mut().shown = want;
            self.marks.queue_draw();
        }
    }

    /// While a drag across is at the view's top or bottom, or past it: the view scrolled, faster the further.
    fn tick(&self) -> glib::ControlFlow {
        if self.root.native().is_none() {
            let mut st = self.state.borrow_mut();
            st.ticking = None;
            st.dragging = false;
            return glib::ControlFlow::Break;
        }
        let y = self.pointer_in(&self.area).1 as f32;
        let step = sel::scroll_step(y, self.area.height() as f32);
        if step != 0.0 {
            let adj = self.area.vadjustment();
            let before = adj.value();
            adj.set_value(before + step as f64);
            if adj.value() != before
                && let Some(hit) = self.hit(true)
            {
                self.select_to(hit);
            }
        }
        glib::ControlFlow::Continue
    }

    fn key(&self, key: gdk::Key, state: gdk::ModifierType) -> bool {
        let others = gdk::ModifierType::CONTROL_MASK | gdk::ModifierType::META_MASK | gdk::ModifierType::SUPER_MASK;
        if !state.intersects(others) || state.contains(gdk::ModifierType::SHIFT_MASK) {
            return false;
        }
        let (all, copy) = (matches!(key, gdk::Key::a | gdk::Key::A), matches!(key, gdk::Key::c | gdk::Key::C));
        if !all && !copy {
            return false;
        }
        let focus = self.root.root().and_then(|r| r.focus());
        if focus.as_ref().is_some_and(|f| f.is::<gtk::Text>() || f.is::<gtk::TextView>()) {
            return false; // (a box in the chat: its own)
        }
        if all {
            self.select_all();
            return true;
        }
        if !self.parts().is_empty() {
            self.copy();
            return true;
        }
        false
    }

    /// A right click on what's selected across labels: Copy (a label's own has no selection to copy).
    fn context_menu(&self) -> bool {
        let Some((label, _)) = self.hit(true) else { return false };
        if !self.state.borrow().shown.iter().any(|(l, ..)| l == &label) {
            return false;
        }
        let menu = gtk::Popover::builder().has_arrow(false).build();
        let button = gtk::Button::builder().label(say("common.copy", &[])).css_classes(["flat"]).build();
        let text = self.text();
        let m = menu.clone();
        button.connect_clicked(move |b| {
            b.clipboard().set_text(&text);
            m.popdown();
        });
        menu.set_child(Some(&button));
        menu.set_parent(&self.root);
        let (x, y) = self.pointer_in(&self.root);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.connect_closed(|m| {
            let m = m.clone();
            glib::idle_add_local_once(move || m.unparent());
        });
        menu.popup();
        true
    }
}

/// The accent colour (a selection's shading: 0.3 of it).
fn adw_accent() -> gdk::RGBA {
    libadwaita::StyleManager::default().accent_color_rgba()
}
