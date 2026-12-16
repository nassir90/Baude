use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    fmt::Write as _,
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicI32, Ordering},
    },
};

use client_core::{
    copy::say,
    history::{ChatBlock, ToolCall, input_word, tool_label},
};
use gtk::{glib, prelude::*};
use gtk4 as gtk;
use libadwaita as adw;

use crate::widgets::*;
use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Expanded tool-card disclosures remembered across a chat's rows being drawn again: `(tool_id, is_output)`.
type Disclosed = Rc<RefCell<HashSet<(String, bool)>>>;

/// A block drawn in the conversation: its widget in a clamp (the chat's column), and what it was drawn from.
struct Row {
    clamp: adw::Clamp,
    slot: gtk::Box,
    block: Arc<ChatBlock>,
    linked: Option<String>,
}

/// How many of the last blocks are drawn as a chat opens (2–3 screenfuls); older ones are drawn as it's scrolled
/// up to them.
const INITIAL_TAIL: usize = 40;
/// How many older blocks are drawn each time the conversation is scrolled near the top of what's drawn.
const PAGE_UP_BATCH: usize = 60;
/// How long older rows are drawn for at a time before the frame's let go.
const STEP_BUDGET: std::time::Duration = std::time::Duration::from_millis(3);

/// The conversation: the last blocks of the open chat, each drawn once into a plain column, older ones drawn above
/// as it's scrolled up to them, the view held where it was while they are (as Python's ChatView did). Not a
/// ListView: one guesses the heights of rows it hasn't laid out, and with messages from a line to several screens
/// tall its guesses swung by thousands of pixels as it scrolled, so the conversation jumped back and forth under
/// the wheel (BaudeInternal#639); and it drew a row's block again each time it came back into sight.
pub struct TranscriptView {
    pub list: gtk::Box,
    /// The open chat's blocks, all of them (parsed off the main thread).
    all_blocks: Rc<RefCell<Vec<Arc<ChatBlock>>>>,
    /// Where in all_blocks what's drawn starts (all_blocks[window_start..]).
    window_start: Rc<Cell<usize>>,
    /// The rows drawn, in order: all_blocks[window_start..]'s.
    rows: Rc<RefCell<Vec<Row>>>,
    /// While older blocks are being drawn above: no more asked for till they are.
    paging: Rc<Cell<bool>>,
    full_width: Rc<Cell<bool>>,
    disclosed: Disclosed,
    /// What find looks for and its current match (block, nth in it), shaded in the rows drawn.
    find: Finding,
    /// Asked for as it's scrolled to its top with every block held drawn: the chat's older page, if it has one.
    on_top: Rc<RefCell<Option<Box<dyn Fn()>>>>,
    /// The rows in sight as last painted, top first, by their block, and where each one's top was in the column (the
    /// scroll anchor: Anchor::hold).
    anchor: Anchor,
    /// The scroller it's in (attach_scroller's).
    scroller: RefCell<Option<gtk::ScrolledWindow>>,
    /// Its chat's folder and asks, what its rows are drawn against.
    pub scope: Scope,
}

/// Scroll anchoring, as browsers have it: what's in sight stays put under the wheel as rows above it are put in,
/// drawn again or settle to their size. Noted after each paint (where everything really is); then whatever changes the
/// column moves the view by how far the first of those rows still drawn moved, at once, before it's laid out again.
#[derive(Clone, Default)]
struct Anchor(Rc<RefCell<Vec<(Arc<ChatBlock>, f64)>>>);

/// The width the column's rows are laid out at (its own, less its padding): what they're measured at here, so the
/// sizes GTK keeps for them are the ones asked for (measured at another width, they pushed GTK's out, and a layout
/// then measured every row's text again: 60 ms frames).
fn row_width(rows: &[Row], list: &gtk::Box) -> i32 {
    rows.iter().map(|r| r.clamp.width()).find(|w| *w > 0).unwrap_or_else(|| list.width()).max(1)
}

impl Anchor {
    /// The rows in sight now, as they're laid out (after a paint).
    fn note(&self, rows: &[Row], list: &gtk::Box, adj: &gtk::Adjustment) {
        let mut seen = Vec::new();
        // (at the end it follows what's added instead: crate::follow)
        if adj.value() < adj.upper() - adj.page_size() - 1.0 {
            let (bottom, width) = (adj.value() + adj.page_size(), row_width(rows, list));
            // (each one's top kept as hold works it out, the heights of the rows above it summed: the column's padding
            // and spacing left out of both, so they agree)
            let mut above = 0.0;
            for row in rows {
                let height = if row.clamp.is_visible() { f64::from(row.clamp.measure(gtk::Orientation::Vertical, width).1) } else { 0.0 };
                if let Some(b) = row.clamp.compute_bounds(list) {
                    let (top, end) = (f64::from(b.y()), f64::from(b.y() + b.height()));
                    if end > adj.value() && top < bottom {
                        seen.push((Arc::clone(&row.block), above));
                    } else if top >= bottom {
                        break;
                    }
                }
                above += height;
            }
        }
        *self.0.borrow_mut() = seen;
    }

    /// The column changed (rows put in or drawn again above, or one settled to its size): the view moved by how far
    /// the first noted row still drawn moved; its content height too, so it isn't cut short before it's laid out.
    /// laid_out: the adjustment's upper is the column's height already (held as it's laid out), not to be grown.
    fn hold(&self, rows: &[Row], list: &gtk::Box, adj: &gtk::Adjustment, laid_out: bool) {
        let mut held = self.0.borrow_mut();
        let Some((at, was)) = held.iter().find_map(|(block, was)| {
            Some((rows.iter().position(|r| Arc::ptr_eq(&r.block, block) || *r.block == **block)?, *was))
        }) else {
            return;
        };
        let width = row_width(rows, list);
        let top: f64 = rows[..at]
            .iter()
            .filter(|r| r.clamp.is_visible())
            .map(|r| f64::from(r.clamp.measure(gtk::Orientation::Vertical, width).1))
            .sum();
        let moved = top - was;
        if moved.abs() < 0.5 {
            return;
        }
        for (_, y) in held.iter_mut() {
            *y += moved;
        }
        drop(held);
        let value = (adj.value() + moved).max(0.0);
        let upper = (adj.upper() + if laid_out { 0.0 } else { moved }).max(value + adj.page_size());
        adj.configure(value, adj.lower(), upper, adj.step_increment(), adj.page_increment(), adj.page_size());
    }
}

/// Find's words and its current match, as the transcript shades them.
type Finding = Rc<RefCell<Option<(String, Option<(usize, usize)>)>>>;

pub(crate) fn clamp_sizes(full: bool) -> (i32, i32) {
    if full {
        (100_000, 100_000)
    } else {
        (px("gap.chat-max"), px("gap.chat-tighten"))
    }
}

/// A block's row (index: its place in the whole chat): its widget in the chat's column, find's words shaded in it.
fn row_of(block: &Arc<ChatBlock>, index: usize, full: bool, disclosed: &Disclosed, find: &Finding, scope: &Scope) -> Row {
    let _drawing = Drawing::of(scope);
    let slot = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_start(px("gap.chat-h"))
        .margin_end(px("gap.chat-h"))
        .margin_top(5)
        .margin_bottom(5)
        .build();
    let (most, tighten) = clamp_sizes(full);
    let clamp = adw::Clamp::builder()
        .child(&slot)
        .maximum_size(most)
        .tightening_threshold(tighten)
        .build();
    let linked_text = linked(block);
    let drawn = render_linked_with(block, linked_text.as_deref(), disclosed);
    let revert = scope.borrow().revert.clone();
    match (block.as_ref(), revert) {
        // (a message of yours (not another's said to this chat): ⟳ beside it, faded in with the pointer on its row)
        (ChatBlock::User(text), Some((revert, can))) if client_core::sender::said_by(text).is_none() => {
            drawn.set_hexpand(false);
            let button = gtk::Button::builder()
                .child(&gtk::Image::builder().icon_name("view-refresh-symbolic").pixel_size(12).build())
                .tooltip_text(say("chat_turns.revert", &[]))
                .css_classes(["flat", "circular", "revert-turn"])
                .build();
            let weak = Arc::downgrade(block);
            button.connect_clicked(move |_| {
                if let Some(block) = weak.upgrade() {
                    revert(&block);
                }
            });
            let buttons = gtk::Box::builder().hexpand(true).halign(gtk::Align::End).valign(gtk::Align::End).build();
            buttons.append(&button);
            let line = gtk::Box::builder().spacing(6).hexpand(true).build();
            line.append(&buttons);
            line.append(&drawn);
            fade_beside(&line, &buttons, &drawn, move || can());
            slot.append(&line);
        }
        _ => slot.append(&drawn),
    }
    if let Some((query, current)) = find.borrow().as_ref() {
        shade(slot.upcast_ref(), query, current.filter(|(b, _)| *b == index).map(|(_, n)| n));
    }
    Row {
        clamp,
        slot,
        block: Arc::clone(block),
        linked: linked_text,
    }
}

impl TranscriptView {
    /// The rows drawn that are in sight in `within` (the chat's scroller): each one's place in the whole chat, its top
    /// and its height there (the scrollprobe scene's waypoints).
    /// (its key: the row's widget, the same pixels till it's drawn again: an index would shift as older blocks come)
    pub fn probe_rows(&self, within: &gtk::Widget) -> Vec<(usize, f32, f32)> {
        use gtk::glib::translate::ToGlibPtr;
        let high = within.height() as f32;
        self.rows
            .borrow()
            .iter()
            .filter_map(|row| {
                let b = row.clamp.compute_bounds(within)?;
                let key: *mut gtk::ffi::GtkWidget = row.clamp.upcast_ref::<gtk::Widget>().to_glib_none().0;
                (b.y() + b.height() > 0.0 && b.y() < high).then(|| (key as usize, b.y(), b.height()))
            })
            .collect()
    }

    /// Where what's drawn starts in the whole chat, and how many blocks it has.
    pub fn probe_window(&self) -> (usize, usize) {
        (self.window_start.get(), self.all_blocks.borrow().len())
    }

    pub fn new() -> Self {
        let list = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .css_classes(["transcript-list", "zoomable"])
            .build();
        Self {
            list,
            all_blocks: Rc::default(),
            window_start: Rc::new(Cell::new(0)),
            rows: Rc::default(),
            paging: Rc::new(Cell::new(false)),
            full_width: Rc::new(Cell::new(false)),
            disclosed: Rc::default(),
            find: Rc::default(),
            on_top: Rc::default(),
            anchor: Anchor::default(),
            scroller: RefCell::default(),
            scope: Scope::default(),
        }
    }

    /// The folder paths in its replies are linked against (its chat's, if it's on this machine).
    pub fn set_link_base(&self, folder: Option<std::path::PathBuf>) {
        self.scope.borrow_mut().link_base = folder;
    }

    /// A chat on another host (its host, id and folder there): its HTML pages linked, opened through it
    /// (BaudeInternal#695); None: a chat here, or none.
    pub fn set_remote(&self, remote: Option<(String, String, Option<std::path::PathBuf>)>) {
        self.scope.borrow_mut().remote = remote;
    }

    /// Its chat's permission asks (as last set).
    pub fn asks(&self) -> Vec<client_core::wire::types::Ask> {
        self.scope.borrow().asks.clone()
    }

    /// ⟳ beside each message of yours: revert (given its block) and whether one can be now (drawn again to show it).
    pub fn set_revert(&self, revert: RevertTurn, can: Rc<dyn Fn() -> bool>) {
        self.scope.borrow_mut().revert = Some((revert, can));
    }

    /// The last message of yours drawn (a scene's revert).
    pub fn last_own(&self) -> Option<Arc<ChatBlock>> {
        self.all_blocks.borrow().iter().rev().find(|b| matches!(b.as_ref(), ChatBlock::User(t) if client_core::sender::said_by(t).is_none())).cloned()
    }

    /// Which of the chat's messages (its User blocks, in order: ChatHistory::user_uuids's) block is.
    pub fn user_ordinal(&self, block: &Arc<ChatBlock>) -> Option<usize> {
        let all = self.all_blocks.borrow();
        // (its row's block may be an older Arc of the same block, kept as the chat was taken in again: its row's place)
        let at = all.iter().position(|b| Arc::ptr_eq(b, block)).or_else(|| {
            let rows = self.rows.borrow();
            rows.iter().position(|r| Arc::ptr_eq(&r.block, block)).map(|i| self.window_start.get() + i)
        })?;
        if !matches!(all.get(at).map(|b| b.as_ref()), Some(ChatBlock::User(_))) {
            return None;
        }
        Some(all[..at].iter().filter(|b| matches!(b.as_ref(), ChatBlock::User(_))).count())
    }

    /// The message from (and every row after it) hidden, for a revert not sent yet; None: all shown again.
    pub fn hide_from(&self, from: Option<Arc<ChatBlock>>) {
        self.scope.borrow_mut().hidden_from = from;
        self.apply_hidden();
    }

    /// hide_from's rows hidden (the rest shown), as they're drawn again.
    fn apply_hidden(&self) {
        let from = self.scope.borrow().hidden_from.clone();
        let rows = self.rows.borrow();
        let cut = from.as_ref().map(|from| {
            // (the very block first: the same words said twice aren't the one reverted)
            rows.iter()
                .position(|r| Arc::ptr_eq(&r.block, from))
                .or_else(|| rows.iter().rposition(|r| *r.block == **from))
                .unwrap_or(rows.len())
        });
        for (i, row) in rows.iter().enumerate() {
            row.clamp.set_visible(cut.is_none_or(|cut| i < cut));
        }
    }

    /// Its chat's permission asks, and what answers one.
    pub fn set_asks(&self, asks: Vec<client_core::wire::types::Ask>, answer: AnswerAsk, circumvent: Option<Rc<Circumvent>>) {
        let mut scope = self.scope.borrow_mut();
        scope.asks = asks;
        scope.answer = Some(answer);
        scope.circumvent = circumvent;
    }

    /// What's done as it's scrolled to its top with every block held drawn (the chat's older page read).
    pub fn set_on_top(&self, on_top: impl Fn() + 'static) {
        *self.on_top.borrow_mut() = Some(Box::new(on_top));
    }

    /// The line of what's selected in the chat drawn, if anything is (find's words as it's opened).
    pub fn selected_line(&self) -> Option<String> {
        let mut stack: Vec<gtk::Widget> = vec![self.list.clone().upcast()];
        while let Some(w) = stack.pop() {
            if let Some(label) = w.downcast_ref::<gtk::Label>()
                && let Some((a, b)) = label.selection_bounds()
                && a != b
            {
                let text: String = label.text().chars().skip(a.min(b) as usize).take((a - b).unsigned_abs() as usize).collect();
                return text.lines().find(|l| !l.trim().is_empty()).map(|l| l.trim().to_owned());
            }
            let mut child = w.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                stack.push(c);
            }
        }
        None
    }

    /// The whole chat's blocks, as find looks in them.
    pub fn blocks(&self) -> Vec<Arc<ChatBlock>> {
        self.all_blocks.borrow().clone()
    }

    /// What find looks for (None: nothing, its shading taken off) and its current match: shaded in every row drawn,
    /// and in each as it's drawn.
    pub fn set_find(&self, found: Option<(String, Option<(usize, usize)>)>) {
        *self.find.borrow_mut() = found.clone();
        let start = self.window_start.get();
        for (at, row) in self.rows.borrow().iter().enumerate() {
            match &found {
                Some((query, current)) => shade(
                    row.slot.upcast_ref(),
                    query,
                    current.filter(|(b, _)| *b == start + at).map(|(_, n)| n),
                ),
                None => shade(row.slot.upcast_ref(), "", None),
            }
        }
    }

    /// Older blocks drawn above as scroller's scrolled near the top of what's drawn, the view held where it was.
    pub fn attach_scroller(&self, scroller: &gtk::ScrolledWindow) {
        // (a press on a paragraph half in view focuses it to select: the chat isn't moved to show it)
        if let Some(view) = scroller.child().and_downcast::<gtk::Viewport>() {
            view.set_scroll_to_focus(false);
            // (what's in it given its natural height, not its least: a viewport's default gives a column taller than
            // the view its minimum, and every code block in a long chat came out its least, 34 px, cut off)
            view.set_vscroll_policy(gtk::ScrollablePolicy::Natural);
        }
        let (all_blocks, window_start, rows, paging) = (
            Rc::clone(&self.all_blocks),
            Rc::clone(&self.window_start),
            Rc::clone(&self.rows),
            Rc::clone(&self.paging),
        );
        let (list, full_width, disclosed, find) =
            (self.list.clone(), Rc::clone(&self.full_width), Rc::clone(&self.disclosed), Rc::clone(&self.find));
        let on_top = Rc::clone(&self.on_top);
        let anchor = self.anchor.clone();
        let scope = Rc::clone(&self.scope);
        // (older blocks wanted whenever the view's within 400 px of the top: as it's scrolled, as what's drawn changes
        // size (a chat whose newest page doesn't fill the window has nothing to scroll, so it's asked again till it's
        // full or there's nothing older), and as it's scrolled up again at the top, where its value doesn't change)
        let check: Rc<dyn Fn(&gtk::Adjustment)> = Rc::new(move |adj: &gtk::Adjustment| {
            let start = window_start.get();
            if paging.get() || adj.value() > 400.0 {
                return;
            }
            if start == 0 {
                if let Some(on_top) = on_top.borrow().as_ref() {
                    on_top();
                }
                return;
            }
            // (the older rows drawn a few at a time, as long as a frame has room for (STEP_BUDGET), each step's put
            // in above and the view moved down by its height, so what's in sight stays: 60 at once held a frame up
            // for 100 ms and more)
            if start > all_blocks.borrow().len() {
                return;
            }
            paging.set(true);
            let mut left = PAGE_UP_BATCH.min(start);
            let (all_blocks, window_start, rows, paging) =
                (Rc::clone(&all_blocks), Rc::clone(&window_start), Rc::clone(&rows), Rc::clone(&paging));
            let (list, full_width, disclosed, find, adj, anchor) =
                (list.clone(), Rc::clone(&full_width), Rc::clone(&disclosed), Rc::clone(&find), adj.clone(), anchor.clone());
            let scope = Rc::clone(&scope);
            glib::idle_add_local(move || {
                let began = std::time::Instant::now();
                while left > 0 && began.elapsed() < STEP_BUDGET {
                    let at = window_start.get();
                    let Some(block) = at.checked_sub(1).and_then(|i| all_blocks.borrow().get(i).cloned()) else {
                        left = 0;
                        break;
                    };
                    let row = row_of(&block, at - 1, full_width.get(), &disclosed, &find, &scope);
                    list.prepend(&row.clamp);
                    rows.borrow_mut().insert(0, row);
                    window_start.set(at - 1);
                    left -= 1;
                }
                // (the view held where it was: the anchor's row moved down by what's put in above)
                anchor.hold(&rows.borrow(), &list, &adj, false);
                if std::env::var_os("BAUDE_TIMING").is_some() {
                    eprintln!("timing page step: {:.1} ms, {} rows left", began.elapsed().as_secs_f64() * 1e3, left);
                }
                if left > 0 {
                    return glib::ControlFlow::Continue;
                }
                paging.set(false);
                glib::ControlFlow::Break
            });
        });
        let adjustment = scroller.vadjustment();
        // (scroll anchoring, as browsers have it: each frame, before it's laid out, the first row in sight and where
        // its top is in the column are noted; whenever the column's height then changes (older rows put in above, a
        // row above redrawn, a picture or a code block above settling to its size) the view's moved, in that same
        // layout and before anything's painted, by how far that row's top moved: what's in sight stays put under the
        // wheel. Not at the end, which follows what's added (crate::follow).)
        *self.scroller.borrow_mut() = Some(scroller.clone());
        // (the anchor noted after each paint, where everything really is)
        {
            let (anchor, rows, list) = (self.anchor.clone(), Rc::clone(&self.rows), self.list.clone());
            let hooked: Rc<RefCell<Option<(gtk::gdk::FrameClock, glib::SignalHandlerId)>>> = Rc::default();
            let h = Rc::clone(&hooked);
            scroller.connect_realize(move |scroller| {
                let Some(clock) = scroller.frame_clock() else { return };
                let (anchor, rows, list, weak) = (anchor.clone(), Rc::clone(&rows), list.clone(), scroller.downgrade());
                let id = clock.connect_after_paint(move |_| {
                    if let (Some(scroller), Ok(rows)) = (weak.upgrade(), rows.try_borrow()) {
                        anchor.note(&rows, &list, &scroller.vadjustment());
                    }
                });
                if let Some((old, old_id)) = h.borrow_mut().replace((clock, id)) {
                    old.disconnect(old_id);
                }
            });
            scroller.connect_unrealize(move |_| {
                if let Some((clock, id)) = hooked.borrow_mut().take() {
                    clock.disconnect(id);
                }
            });
        }
        // (a row above settling to its size by itself (a picture, a code block): held as the column's laid out, which
        // shows a frame late; what this view changes itself is held as it changes it)
        {
            let (anchor, rows, list) = (self.anchor.clone(), Rc::clone(&self.rows), self.list.clone());
            adjustment.connect_changed(move |adj| {
                if let Ok(rows) = rows.try_borrow() {
                    anchor.hold(&rows, &list, adj, true);
                }
            });
        }
        let on_scroll = Rc::clone(&check);
        adjustment.connect_value_changed(move |adj| on_scroll(adj));
        let on_size = Rc::clone(&check);
        adjustment.connect_changed(move |adj| {
            let adj = adj.clone();
            let on_size = Rc::clone(&on_size);
            // (after this layout, not inside it)
            glib::idle_add_local_once(move || on_size(&adj));
        });
        let wheel = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::VERTICAL);
        let (on_wheel, adj) = (Rc::clone(&check), adjustment.clone());
        wheel.connect_scroll(move |_, _, dy| {
            if dy < 0.0 && adj.value() <= 0.0 {
                on_wheel(&adj);
            }
            glib::Propagation::Proceed
        });
        scroller.add_controller(wheel);
    }

    pub fn clear_disclosed(&self) {
        self.disclosed.borrow_mut().clear();
    }

    pub fn set_full_width(&self, full: bool) {
        self.full_width.set(full);
        let (most, tighten) = clamp_sizes(full);
        for row in self.rows.borrow().iter() {
            row.clamp.set_maximum_size(most);
            row.clamp.set_tightening_threshold(tighten);
        }
    }

    /// The chat's blocks drawn: only those changed (by Arc, else by what they are) drawn again; reset (another
    /// chat) from its last INITIAL_TAIL, at its end.
    pub fn sync(
        &self,
        blocks: &[Arc<ChatBlock>],
        reset: bool,
        stick: &Cell<bool>,
        scroller: &gtk::ScrolledWindow,
    ) {
        let timing = std::env::var_os("BAUDE_TIMING").is_some();
        let t0 = std::time::Instant::now();
        // (runs of tool calls folded, as they're drawn: toolcards.ToolGroup)
        // (the runs drawn last kept where they're the same calls: seen unchanged, not drawn again)
        let grouped = client_core::history::grouped(blocks, &self.all_blocks.borrow());
        let blocks = &grouped[..];
        let t_group = t0.elapsed();
        crate::lightbox::set_conversation(&self.list, pictures(blocks));
        let t_pics = t0.elapsed();
        let mut all = self.all_blocks.borrow_mut();
        let old_start = self.window_start.get().min(all.len());
        let mut rows = self.rows.borrow_mut();
        // (an older page come in front, as it's scrolled up: what's drawn is the same blocks, further on; the rows
        // stay, any whose block the older page changed (a call's output that was before it) drawn again in place)
        let shift = blocks.len().saturating_sub(all.len());
        let prepended = !reset
            && shift > 0
            && rows
                .last()
                .is_some_and(|row| blocks.get(old_start + shift + rows.len() - 1).is_some_and(|b| *row.block == **b));
        let new_start = if reset {
            blocks.len().saturating_sub(INITIAL_TAIL)
        } else if prepended {
            old_start + shift
        } else {
            old_start.min(blocks.len())
        };
        if prepended {
            for (i, row) in rows.iter_mut().enumerate() {
                let block = &blocks[new_start + i];
                if *row.block == **block {
                    row.block = Arc::clone(block);
                    continue;
                }
                let new = row_of(block, new_start + i, self.full_width.get(), &self.disclosed, &self.find, &self.scope);
                self.list.insert_child_after(&new.clamp, Some(&row.clamp));
                self.list.remove(&row.clamp);
                *row = new;
            }
        }
        let keep = if reset || (old_start != new_start && !prepended) {
            0
        } else {
            rows.iter()
                .zip(&blocks[new_start..])
                .take_while(|(row, b)| Arc::ptr_eq(&row.block, b) || *row.block == ***b)
                .count()
        };
        if keep == rows.len() && new_start + keep == blocks.len() && all.len() == blocks.len() && !reset {
            return;
        }
        let adjustment = scroller.vadjustment();
        let follow = reset || stick.get();
        for row in rows.drain(keep..) {
            self.list.remove(&row.clamp);
        }
        for (at, block) in blocks.iter().enumerate().skip(new_start + keep) {
            let row = row_of(block, at, self.full_width.get(), &self.disclosed, &self.find, &self.scope);
            self.list.append(&row.clamp);
            rows.push(row);
        }
        self.window_start.set(new_start);
        *all = blocks.to_vec();
        if timing {
            eprintln!("timing sync: group {:.1} ms, pictures {:.1} ms, all {:.1} ms ({} blocks, {} rows)", t_group.as_secs_f64() * 1e3, (t_pics - t_group).as_secs_f64() * 1e3, t0.elapsed().as_secs_f64() * 1e3, blocks.len(), rows.len());
        }
        drop(all);
        // (what's in sight held where it was: older blocks put in front, rows drawn again)
        if !reset && !follow {
            self.anchor.hold(&rows, &self.list, &adjustment, false);
        }
        drop(rows);
        if self.scope.borrow().hidden_from.is_some() {
            self.apply_hidden();
        }
        if prepended && adjustment.value() <= 400.0 {
            // (scrolled up to the top already: the older blocks drawn above at once)
            adjustment.emit_by_name::<()>("value-changed", &[]);
        }
        if follow {
            // (at the end: put there after what's added is laid out, crate::follow)
            stick.set(true);
        }
    }

    /// Only the replies drawn whose Signal links changed drawn again.
    pub fn relink(&self) {
        for row in self.rows.borrow_mut().iter_mut() {
            let Some(now) = linked(&row.block) else {
                continue;
            };
            if row.linked.as_deref() == Some(now.as_str()) {
                continue;
            }
            while let Some(child) = row.slot.first_child() {
                row.slot.remove(&child);
            }
            let _drawing = Drawing::of(&self.scope);
            row.slot.append(&render_linked_with(&row.block, Some(&now), &self.disclosed));
            row.linked = Some(now);
        }
    }

    /// The conversation scrolled to a block (its index in all the chat's), older ones drawn first if it's among
    /// them: false if there's no such block.
    /// The run of calls at index opened, as it's drawn next (jump_to_tool: the call jumped to in sight).
    pub fn open_run(&self, index: usize) {
        let run = self.all_blocks.borrow().get(index).and_then(|b| match b.as_ref() {
            ChatBlock::Tools(tools) => Some(client_core::tool_view::run_key(tools)),
            _ => None,
        });
        if let Some(key) = run {
            self.disclosed.borrow_mut().insert((key, false));
            self.redraw_at(index);
        }
    }

    /// The row of the block at index drawn again in its place, if it's among those drawn.
    fn redraw_at(&self, index: usize) {
        let start = self.window_start.get();
        let all = self.all_blocks.borrow();
        let mut rows = self.rows.borrow_mut();
        let (Some(at), Some(block)) = (index.checked_sub(start), all.get(index)) else { return };
        let Some(row) = rows.get_mut(at) else { return };
        let new = row_of(block, index, self.full_width.get(), &self.disclosed, &self.find, &self.scope);
        self.list.insert_child_after(&new.clamp, Some(&row.clamp));
        self.list.remove(&row.clamp);
        *row = new;
    }

    /// A run opened by its key, as it's drawn next (a scene's).
    pub fn open_run_key(&self, key: &str) {
        self.disclosed.borrow_mut().insert((key.to_owned(), false));
    }

    /// A call's input opened, as it's drawn next (a scene's).
    pub fn open_input(&self, id: &str) {
        self.disclosed.borrow_mut().insert((id.to_owned(), false));
    }

    /// A call's output opened, as it's drawn next.
    pub fn open_output(&self, id: &str) {
        self.disclosed.borrow_mut().insert((id.to_owned(), true));
    }

    /// The drawn rows of calls still running drawn again (their asks changed).
    pub fn redraw_running(&self) {
        let start = self.window_start.get();
        let count = self.rows.borrow().len();
        for index in start..start + count {
            let running = match self.all_blocks.borrow().get(index).map(|b| b.as_ref().clone()) {
                Some(ChatBlock::Tool(t)) => t.output.is_none() && !t.ended,
                Some(ChatBlock::Tools(run)) => run.calls().any(|t| t.output.is_none() && !t.ended),
                _ => false,
            };
            if running {
                self.redraw_at(index);
            }
        }
    }

    /// Every drawn call's output, and every run, opened (the open-outputs scene).
    pub fn open_all_outputs(&self) {
        let start = self.window_start.get();
        let count = self.rows.borrow().len();
        for index in start..start + count {
            let tools: Vec<ToolCall> = match self.all_blocks.borrow().get(index).map(|b| b.as_ref().clone()) {
                Some(ChatBlock::Tool(t)) => vec![t],
                Some(ChatBlock::Tools(run)) => {
                    self.disclosed.borrow_mut().insert((client_core::tool_view::run_key(&run), false));
                    run.to_vec()
                }
                _ => continue,
            };
            for t in tools {
                self.disclosed.borrow_mut().insert((t.id.clone(), true));
            }
            self.redraw_at(index);
        }
    }

    pub fn jump_to(&self, index: usize) -> bool {
        let all = self.all_blocks.borrow();
        if index >= all.len() {
            return false;
        }
        let start = self.window_start.get();
        if index < start {
            let new_start = index.saturating_sub(10);
            let added: Vec<Row> = all[new_start..start]
                .iter()
                .enumerate()
                .map(|(off, block)| row_of(block, new_start + off, self.full_width.get(), &self.disclosed, &self.find, &self.scope))
                .collect();
            for row in added.iter().rev() {
                self.list.prepend(&row.clamp);
            }
            self.rows.borrow_mut().splice(0..0, added);
            self.window_start.set(new_start);
        }
        let target = self.rows.borrow()[index - self.window_start.get()].clamp.clone();
        drop(all);
        // (once it's laid out: its top at the view's)
        let frames = Cell::new(0);
        self.list.add_tick_callback(move |list, _| {
            frames.set(frames.get() + 1);
            let scroller = list.ancestor(gtk::ScrolledWindow::static_type()).and_downcast::<gtk::ScrolledWindow>();
            if let (Some(scroller), Some(at)) = (scroller, target.compute_point(list, &gtk::graphene::Point::zero()))
                && target.height() > 0
            {
                scroller.vadjustment().set_value(f64::from(at.y()));
                return glib::ControlFlow::Break;
            }
            if frames.get() < 10 { glib::ControlFlow::Continue } else { glib::ControlFlow::Break }
        });
        true
    }
}

pub fn render(block: &ChatBlock) -> gtk::Widget {
    render_linked(block, linked(block).as_deref())
}

/// What a reply's drawn from: its text with Signal's links in it (signal::linked). None for any other block, which
/// Signal's links don't change.
pub fn linked(block: &ChatBlock) -> Option<String> {
    match block {
        ChatBlock::Reply(text) => Some(crate::side_panel::signal::linked(text)),
        _ => None,
    }
}

/// A block drawn, a reply from its linked text (linked).
pub fn render_linked(block: &ChatBlock, linked: Option<&str>) -> gtk::Widget {
    let empty: Disclosed = Rc::default();
    render_linked_with(block, linked, &empty)
}

fn render_linked_with(
    block: &ChatBlock,
    linked: Option<&str>,
    disclosed: &Disclosed,
) -> gtk::Widget {
    match block {
        // (what a chat started from outside was first asked: a dim heading, the prompt in a box that scrolls once it's
        // long, a rule under it: composerview.start_prompt_view)
        ChatBlock::StartPrompt(text) => {
            let box_ = column(6);
            box_.add_css_class("start-prompt");
            box_.append(
                &gtk::Label::builder()
                    .label(say("chat_turns.started_with_prompt", &[]))
                    .xalign(0.0)
                    .css_classes(["dim-label", "caption-heading"])
                    .build(),
            );
            let scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Never)
                .max_content_height(260)
                .propagate_natural_height(true)
                .child(&markdown(text.trim()))
                .build();
            box_.append(&scroll);
            box_.append(&gtk::Separator::builder().margin_top(6).margin_bottom(6).build());
            box_.upcast()
        }
        // (a message from another than you, its host's sender tag at its head: grey, who it's from on top, the tag
        // never shown: SenderTurn)
        ChatBlock::User(text) if let Some((sender, said)) = client_core::sender::said_by(text) => {
            let bubble = column(4);
            let from = gtk::Label::builder()
                .label(sender.from_line().join(" · "))
                .xalign(1.0)
                .wrap(true)
                .css_classes(["sender-from"])
                .build();
            // (who it's from, its picture beside: a Bot's, else its initials (AgentBubble's face))
            let head = gtk::Box::builder().spacing(6).halign(gtk::Align::End).build();
            let chat = sender.host.clone().zip(sender.session.clone()).map(|(host, id)| client_core::state::HostItem { host, id });
            if let Some(face) = sender_face(sender.name.as_deref().or(sender.bot.as_deref()), chat.as_ref(), sender.kind == "bot") {
                head.append(&face);
            }
            head.append(&from);
            bubble.append(&head);
            bubble.append(&markdown(said.trim()));
            bubble.set_halign(gtk::Align::End);
            bubble.add_css_class("user-bubble");
            bubble.add_css_class("sender-bubble");
            bubble.upcast()
        }
        ChatBlock::User(text) => {
            let bubble = markdown(text);
            bubble.set_halign(gtk::Align::End);
            bubble.add_css_class("user-bubble");
            bubble.upcast()
        }
        ChatBlock::Pictures(images) => sent_pictures(images).upcast(),
        ChatBlock::Reply(text) => markdown(linked.unwrap_or(text)).upcast(),
        // (Claude's summarized narration between steps, in the conversation, dimmed: toolcards.ThinkingView)
        ChatBlock::Thinking(text) => {
            let view = markdown(text);
            view.add_css_class("thinking");
            view.upcast()
        }
        ChatBlock::Tool(tool) => tool_card(tool, disclosed).upcast(),
        ChatBlock::Tools(tools) => tool_group(tools, disclosed).upcast(),
        ChatBlock::InboxReply(reply) => inbox_reply_card(reply).upcast(),
        ChatBlock::ApiError(text) => {
            let escape = gtk::glib::markup_escape_text;
            let markup = match text.strip_prefix("API Error") {
                Some(rest) => format!("<b>API Error</b>{}", escape(rest)),
                None => escape(text).to_string(),
            };
            let line = sel_label(&markup);
            line.add_css_class("error");
            line.add_css_class("api-error");
            line.upcast()
        }
        ChatBlock::Interrupted => {
            let note = gtk::Label::builder().label(say("chat_notes.interrupted", &[])).xalign(0.0).css_classes(["sysnote"]).build();
            note.upcast()
        }
        ChatBlock::Compaction(compaction) => compact_mark(compaction).upcast(),
        // (a background task's ending: one quiet line, chatparts.task_note_line)
        ChatBlock::TaskNote(note) => {
            let escape = gtk::glib::markup_escape_text;
            let line = sel_label(&format!("<b>{}</b> · {} — {}", escape(&note.what), escape(&note.desc), escape(&note.ending)));
            line.add_css_class("sysnote");
            if note.failed {
                line.add_css_class("error");
            }
            line.upcast()
        }
        // (Claude Code's own event, a commit or push among them: one quiet line, a repository change's "Show in Git"
        // beside it, the Git page at its branch)
        ChatBlock::Note(note) => {
            let line = gtk::Label::builder().label(note.text.as_str()).xalign(0.0).wrap(true).selectable(true).css_classes(["sysnote"]).build();
            // (Claude not trusting the chat's folder: Trust This Folder beside it, which tells Claude to, on the chat's
            // host; said done once it is: windowdrafts' untrusted_note)
            if let Some(ask) = note.trust.clone() {
                let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                row.append(&line);
                let trust = gtk::Button::builder()
                    .label(say("chat_notes.trust", &[]))
                    .css_classes(["flat", "sysnote-action"])
                    .valign(gtk::Align::Center)
                    .build();
                let said = line.downgrade();
                trust.connect_clicked(move |button| {
                    let Some(shell) = crate::app::shell_for(button).or_else(crate::app::active_shell) else { return };
                    let Some(item) = shell.view.borrow().selected_chat.clone() else { return };
                    let Some(client) = shell.network.client(&item.host) else { return };
                    button.set_sensitive(false);
                    let (ask, button, said) = (ask.clone(), button.downgrade(), said.clone());
                    let task = tokio::spawn(async move {
                        Ok(client.trust_folder(&item.id, &ask.folder, &ask.config).await.map_err(|e| e.to_string()))
                    });
                    shell.finish(task, move |shell, done: Result<(), String>| match done {
                        Ok(()) => {
                            if let Some(said) = said.upgrade() {
                                said.set_text(&say("chat_notes.trusted_next", &[]));
                            }
                            if let Some(button) = button.upgrade() {
                                button.set_visible(false);
                            }
                        }
                        Err(why) => {
                            if let Some(button) = button.upgrade() {
                                button.set_sensitive(true);
                            }
                            shell.noted(why);
                        }
                    });
                });
                row.append(&trust);
                return row.upcast();
            }
            let Some(git) = note.git.clone() else { return line.upcast() };
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.append(&line);
            let show = gtk::Button::builder()
                .label(say("signal.show_in_git", &[]))
                .tooltip_text(say("signal.show_in_git_tip", &[]))
                .css_classes(["flat", "sysnote-action"])
                .valign(gtk::Align::Center)
                .build();
            show.connect_clicked(move |_| {
                if let Some(shell) = crate::app::active_shell() {
                    let rev = (!git.branch.is_empty()).then(|| git.branch.clone());
                    crate::side_panel::signal::show_git(&shell, rev, None, git.folder.clone());
                }
            });
            row.append(&show);
            row.upcast()
        }
        // (a CI event: folded under its title, quiet)
        ChatBlock::Fold { title, text } => {
            let fold = gtk::Expander::builder().label(title.as_str()).build();
            fold.add_css_class("sysnote");
            let text = text.clone();
            fold.connect_expanded_notify(move |fold| {
                if fold.is_expanded() && fold.child().is_none() {
                    fold.set_child(Some(&markdown(&text)));
                }
            });
            fold.upcast()
        }
    }
}

/// Where Claude Code compacted the conversation (chatparts.CompactMark): a quiet line between two rules saying what it
/// did (its spinner going while it runs), and the summary it wrote folded under it, its heading's tooltip the tools
/// the conversation had used.
fn compact_mark(compaction: &client_core::history::Compaction) -> gtk::Box {
    use client_core::history::CompactState;
    let mark = column(2);
    mark.add_css_class("compact-mark");
    mark.set_margin_top(6);
    mark.set_margin_bottom(6);
    mark.set_tooltip_text(Some(&say("compaction.tooltip", &[])));
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    let rule = || gtk::Separator::builder().hexpand(true).valign(gtk::Align::Center).build();
    let said = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let label = gtk::Label::builder()
        .label(compaction.line())
        .wrap(true)
        .justify(gtk::Justification::Center)
        .selectable(true)
        .css_classes(["sysnote"])
        .build();
    if matches!(compaction.state, CompactState::Failed(_) | CompactState::Unfinished) {
        label.add_css_class("error");
    }
    said.append(&label);
    if matches!(compaction.state, CompactState::Running(_)) {
        said.append(&gtk::Spinner::builder().spinning(true).width_request(12).height_request(12).build());
    }
    row.append(&rule());
    row.append(&said);
    row.append(&rule());
    mark.append(&row);
    if let Some(summary) = compaction.summary.clone().filter(|s| !s.is_empty()) {
        let head = gtk::Label::builder().label(say("compaction.summary", &[])).css_classes(["sysnote"]).build();
        if !compaction.tools.is_empty() {
            head.set_tooltip_text(Some(&client_core::history::tools_said(&compaction.tools)));
        }
        let fold = gtk::Expander::builder().label_widget(&head).build();
        // (its body made the first time it's opened: a summary runs to many screens)
        fold.connect_expanded_notify(move |fold| {
            if fold.is_expanded() && fold.child().is_none() {
                let body = column(6);
                body.set_margin_start(18);
                body.set_margin_bottom(6);
                body.append(&markdown(&summary));
                fold.set_child(Some(&body));
            }
        });
        mark.append(&fold);
    }
    mark
}

/// What a chat view's rows are drawn against: its chat's folder on this machine (what paths in replies are looked for
/// against, links::find; None: a chat on another host, its files aren't here to link) and its permission asks with
/// what answers one (a running call's card asks in itself; the Inbox answers them too). Each window's view has its own.
#[derive(Default)]
pub struct RenderScope {
    link_base: Option<std::path::PathBuf>,
    /// A chat on another host: its host, its id and its folder there (its HTML pages linked: html_links).
    remote: Option<(String, String, Option<std::path::PathBuf>)>,
    asks: Vec<client_core::wire::types::Ask>,
    answer: Option<AnswerAsk>,
    /// ⟳ beside a message of yours (chatparts.UserTurn): what takes it back (its block), and whether one can be now.
    revert: Option<(RevertTurn, Rc<dyn Fn() -> bool>)>,
    /// The message a revert not sent yet takes back: it and every row after it hidden.
    hidden_from: Option<Arc<ChatBlock>>,
    /// Where its permissions can be handed (Circumvent, BaudeInternal#632): its host's models; None: not offered.
    circumvent: Option<Rc<Circumvent>>,
}

/// What ⟳ on a message of yours does, given its block.
pub type RevertTurn = Rc<dyn Fn(&Arc<ChatBlock>)>;

pub type Scope = Rc<RefCell<RenderScope>>;

/// How a card's ask was answered (windowremote's decide): its request, its tool, and the answer.
pub enum AskAnswer {
    Allow,
    /// Allowed, and the tool allowed whenever this chat's agent asks for it from now on.
    Always,
    Deny,
    /// AskUserQuestion's questions not answered.
    Skip,
    /// AskUserQuestion's questions answered: the call's input with its answers added.
    Answered(serde_json::Value),
    /// Handed to a new chat on this model its host starts under this one, which does it and sends back what came of
    /// it; the host answers the permission no (Circumvent, BaudeInternal#632; any model: #1609).
    Circumvent(String),
}

/// What answers an ask: (request id, tool, answer).
pub type AnswerAsk = Rc<dyn Fn(String, String, AskAnswer)>;

/// An ask no call in the chat waits on (client_core::tool_view::unplaced_asks): a card of its own at the chat's end,
/// amber as an asking call's, its tool and what it would do, Allow, Always allow <tool>, Deny.
pub fn unplaced_ask_card(ask: &client_core::wire::types::Ask, answer: AnswerAsk, circumvent: Option<Rc<Circumvent>>) -> gtk::Box {
    let tool = ask.tool.clone().flatten().unwrap_or_default();
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(6).css_classes(["card", "tool-card", "asking"]).build();
    card.set_margin_start(px("gap.chat-h"));
    card.set_margin_end(px("gap.chat-h"));
    let head = gtk::Label::builder()
        .label(if tool.is_empty() { say("asks.a_tool", &[]) } else { tool_label(&tool) })
        .xalign(0.0)
        .wrap(true)
        .css_classes(["heading"])
        .margin_start(10)
        .margin_end(10)
        .margin_top(8)
        .build();
    card.append(&head);
    // (what it would do: its input's description or title, else its input, shortened)
    let input = ask.input.clone().flatten().unwrap_or_default();
    let what = input
        .get("description")
        .or_else(|| input.get("title"))
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| serde_json::to_string(&input).unwrap_or_default());
    if !what.is_empty() && what != "{}" {
        card.append(&gtk::Label::builder().label(what).xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).lines(6).ellipsize(gtk::pango::EllipsizeMode::End).css_classes(["dim-label"]).margin_start(10).margin_end(10).build());
    }
    let buttons = gtk::Box::builder().spacing(6).margin_start(10).margin_end(10).margin_bottom(8).build();
    let always = say("asks.always_allow", &[("tool", tool_label(&tool).as_str().into())]);
    for (word, how, class) in ask_buttons(always, circumvent.is_some()) {
        let button = gtk::Button::builder().label(word).build();
        if let Some(class) = class {
            button.add_css_class(class);
        }
        let (answer, id, tool, all, to) = (answer.clone(), ask.request_id.clone(), tool.clone(), buttons.downgrade(), circumvent.clone());
        button.connect_clicked(move |button| ask_clicked(button, how, to.clone(), &answer, &id, &tool, &all));
        buttons.append(&button);
    }
    card.append(&buttons);
    card
}

/// Where a chat's permissions can be handed (Circumvent): its host's models (value, name), its own ticked.
pub struct Circumvent {
    pub models: Vec<(String, String)>,
    pub own: Option<String>,
}

/// A permission card's button clicked (its answer's number, ask_buttons'): answered, its buttons greyed meanwhile;
/// Circumvent asks which model first (the model palette over its host's), answered once one's picked.
fn ask_clicked(button: &gtk::Button, how: u8, circumvent: Option<Rc<Circumvent>>, answer: &AnswerAsk, id: &str, tool: &str, all: &glib::WeakRef<gtk::Box>) {
    let grey = {
        let all = all.clone();
        move || {
            if let Some(all) = all.upgrade() {
                all.set_sensitive(false);
            }
        }
    };
    let how = match how {
        0 => AskAnswer::Deny,
        1 => AskAnswer::Always,
        3 => {
            let Some(to) = circumvent else { return };
            let entries: Vec<crate::model_palette::Entry> = to
                .models
                .iter()
                .map(|(value, label)| crate::model_palette::Entry { value: value.clone(), label: label.clone(), not_here: None })
                .collect();
            let (answer, id, tool) = (answer.clone(), id.to_owned(), tool.to_owned());
            let popover = crate::model_palette::palette(
                &entries,
                to.own.as_deref(),
                Rc::new(move |model| {
                    grey();
                    answer(id.clone(), tool.clone(), AskAnswer::Circumvent(model));
                }),
            );
            popover.set_parent(button);
            popover.connect_closed(|p| {
                let p = p.clone();
                glib::idle_add_local_once(move || {
                    if p.parent().is_some() {
                        p.unparent();
                    }
                });
            });
            popover.popup();
            return;
        }
        _ => AskAnswer::Allow,
    };
    grey();
    answer(id.to_owned(), tool.to_owned(), how);
}

/// A permission card's buttons, left to right: Allow, Always allow <tool>, Deny, and Circumvent where it's offered
/// (BaudeInternal#632); each its word, its answer's number (AskAnswer's, as the cards match it) and its style.
fn ask_buttons(always: String, circumvent: bool) -> Vec<(String, u8, Option<&'static str>)> {
    let mut buttons = vec![
        (say("common.allow", &[]), 2, Some("suggested-action")),
        (always, 1, None),
        (say("common.deny", &[]), 0, Some("destructive-action")),
    ];
    if circumvent {
        buttons.push((say("circumvent.button", &[]), 3, None));
    }
    buttons
}

thread_local! {
    /// The view whose rows are being drawn now (Drawing::of), if any.
    static DRAWING: RefCell<Option<Scope>> = const { RefCell::new(None) };
}

/// While it's alive, rows are drawn against scope (their view's), then back.
struct Drawing(Option<Scope>);

impl Drawing {
    fn of(scope: &Scope) -> Self {
        Self(DRAWING.replace(Some(Rc::clone(scope))))
    }
}

impl Drop for Drawing {
    fn drop(&mut self) {
        DRAWING.set(self.0.take());
    }
}

/// What's drawn now is drawn against: its view's, else (a card drawn outside a chat view) the window in use's chat's.
fn with_scope<R>(f: impl FnOnce(&RenderScope) -> R) -> R {
    let scope = DRAWING
        .with_borrow(|d| d.clone())
        .or_else(|| crate::app::active_shell().map(|s| Rc::clone(&s.chat().transcript.scope)));
    match scope {
        Some(scope) => f(&scope.borrow()),
        None => f(&RenderScope::default()),
    }
}

/// The ask a call still running waits on: one of its tool's whose input is its input (an ask names its tool, not its
/// call; its long strings cut short, so a value matches if it starts as the call's does). A question the model asks
/// the person (AskUserQuestion) isn't a permission: no Allow / Deny for it.
fn ask_for(tool: &ToolCall) -> Option<(client_core::wire::types::Ask, AnswerAsk)> {
    // (which ask: client_core::tool_view's, as every head matches them)
    with_scope(|s| {
        let ask = client_core::tool_view::ask_for(tool, &s.asks).or_else(|| client_core::tool_view::question_ask_for(tool, &s.asks))?;
        Some((ask.clone(), s.answer.clone()?))
    })
}

thread_local! {
    /// Calls asked about (by id): whether their input was opened for it (folded again once answered).
    static OPENED_TO_ASK: RefCell<std::collections::HashMap<String, bool>> = RefCell::default();
    /// Drawing what a tool or the web wrote: only web links, no file or app links (untrusted_markdown).
    static UNTRUSTED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Markdown from a tool or the web (a subagent's prompt or report, a search's results): drawn as a reply is, but its
/// links only to the web: no path linked, no [link](…) to a file or one of the app's own (Signal's, a file's).
pub(crate) fn untrusted_markdown(source: &str) -> gtk::Box {
    UNTRUSTED.set(true);
    let view = markdown(source);
    UNTRUSTED.set(false);
    view
}

/// Plain text as markup, its web addresses and the paths in it that exist linked (markdownview.link_paths).
fn linked_text(text: &str) -> String {
    let escape = |t: &str| gtk::glib::markup_escape_text(t).to_string();
    let (found, remote) = with_scope(|s| match (&s.link_base, &s.remote) {
        _ if UNTRUSTED.get() => (client_core::links::find_web(text), None),
        (Some(base), _) => (client_core::links::find(text, base), None),
        // (a chat on another host: its paths aren't this machine's; its web addresses linked, and its HTML pages,
        // opened through it: html_links)
        (None, Some((host, id, folder))) => {
            (client_core::links::find_remote(text, folder.as_deref()), Some((host.clone(), id.clone())))
        }
        (None, None) => (client_core::links::find_web(text), None),
    });
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for f in found {
        out.push_str(&escape(&text[at..f.start]));
        let href = match (&f.target, &remote) {
            (client_core::links::Target::File { path, .. }, Some((host, id))) => client_core::html_links::remote_href(host, id, path),
            (target, _) => target.href(),
        };
        let _ = write!(out, "<a href=\"{}\">{}</a>", escape(&href), escape(&text[f.start..f.end]));
        at = f.end;
    }
    out.push_str(&escape(&text[at..]));
    out
}

/// An Inbox answer in its chat (inboxreply.card), on the right as what you said: its title (a task's name over it),
/// the button pressed (by a Bot, if one did), the form's values as a table, what was written, or that it was
/// dismissed; the ask itself folded under "See original question".
fn inbox_reply_card(reply: &client_core::history::InboxReply) -> gtk::Box {
    let card = column(8);
    card.set_halign(gtk::Align::End);
    card.add_css_class("user-bubble");
    card.add_css_class("inbox-reply");
    if let Some(task) = &reply.task {
        card.append(&gtk::Label::builder().label(say("inbox_reply.task", &[("task", task.as_str().into())])).xalign(0.0).css_classes(["dim-label", "caption"]).build());
    }
    card.append(&gtk::Label::builder().label(reply.title.as_str()).xalign(0.0).wrap(true).css_classes(["heading"]).build());
    if let Some(pressed) = &reply.pressed {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.append(&gtk::Label::builder().label(say("inbox_reply.pressed", &[])).css_classes(["dim-label"]).build());
        row.append(&gtk::Label::builder().label(pressed.as_str()).css_classes(["inbox-reply-button"]).build());
        if let Some(by) = &reply.by {
            row.append(&gtk::Label::builder().label(say("inbox_reply.by", &[("bot", by.as_str().into())])).css_classes(["dim-label"]).build());
        }
        card.append(&row);
    }
    if !reply.fields.is_empty() {
        let grid = gtk::Grid::builder().column_spacing(14).row_spacing(4).build();
        for (i, (name, value)) in reply.fields.iter().enumerate() {
            grid.attach(&gtk::Label::builder().label(name.as_str()).xalign(0.0).css_classes(["dim-label"]).build(), 0, i as i32, 1, 1);
            let v = paragraph(value);
            v.set_xalign(0.0);
            grid.attach(&v, 1, i as i32, 1, 1);
        }
        card.append(&grid);
    }
    if let Some(wrote) = &reply.wrote {
        card.append(&markdown(wrote));
    }
    if reply.dismissed {
        card.append(&gtk::Label::builder().label(say("inbox_reply.dismissed", &[])).xalign(0.0).css_classes(["dim-label"]).build());
    }
    if let Some(ask) = reply.the_ask.clone() {
        let fold = gtk::Expander::builder().label(say("inbox_reply.the_ask", &[])).build();
        fold.connect_expanded_notify(move |fold| {
            if fold.is_expanded() && fold.child().is_none() {
                fold.set_child(Some(&markdown(&ask)));
            }
        });
        card.append(&fold);
    }
    card
}

/// A paragraph's label (markdownview.sel_label): wrapped, selectable, its web links opened.
/// claude's AskUserQuestion (toolcards.QuestionForm): each question, its header dim before it, its options (one picked,
/// or several if it says so) each with its description under it, and Other to type an answer of one's own. Answer
/// sends {question: the label(s) picked, comma-joined} back in the call's input, once every question has one; Skip
/// declines them all.
/// (input: the call's own, whole: the ask's on the wire is cut short)
fn question_form(ask: &client_core::wire::types::Ask, input: &serde_json::Value, answer: AnswerAsk) -> gtk::Box {
    type Picks = Vec<(String, Vec<(String, gtk::CheckButton)>, gtk::CheckButton, gtk::Entry)>;
    let form = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(10).hexpand(true).build();
    let input = input.clone();
    let picks: Rc<RefCell<Picks>> = Rc::default();
    let send = gtk::Button::builder().label(say("asks.answer", &[])).css_classes(["suggested-action"]).build();
    let answers = {
        let picks = Rc::clone(&picks);
        move || -> serde_json::Map<String, serde_json::Value> {
            picks
                .borrow()
                .iter()
                .map(|(question, options, other, entry)| {
                    let mut chosen: Vec<String> = options.iter().filter(|(_, b)| b.is_active()).map(|(l, _)| l.clone()).collect();
                    let own = entry.text().trim().to_owned();
                    if other.is_active() && !own.is_empty() {
                        chosen.push(own);
                    }
                    (question.clone(), serde_json::Value::String(chosen.join(", ")))
                })
                .collect()
        }
    };
    let answers = Rc::new(answers);
    // (Answer only once every question has one)
    let sync: Rc<dyn Fn()> = {
        let (answers, send) = (Rc::clone(&answers), send.downgrade());
        Rc::new(move || {
            if let Some(send) = send.upgrade() {
                let answers = answers();
                send.set_sensitive(!answers.is_empty() && answers.values().all(|v| v.as_str().is_some_and(|s| !s.is_empty())));
            }
        })
    };
    for q in input["questions"].as_array().into_iter().flatten() {
        let Some(question) = q["question"].as_str().filter(|s| !s.is_empty()) else { continue };
        let qbox = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).build();
        let escape = |t: &str| gtk::glib::markup_escape_text(t).to_string();
        let head = q["header"].as_str().filter(|h| !h.is_empty()).map(|h| format!("<span alpha='60%'>{}</span>  ", escape(h))).unwrap_or_default();
        qbox.append(&sel_label(&format!("{head}<b>{}</b>", escape(question))));
        let multi = q["multiSelect"].as_bool().unwrap_or(false);
        let mut group: Option<gtk::CheckButton> = None;
        let mut options = Vec::new();
        for o in q["options"].as_array().into_iter().flatten() {
            let label = o["label"].as_str().map(str::to_owned).unwrap_or_else(|| o.as_str().unwrap_or_default().to_owned());
            let text = gtk::Box::builder().orientation(gtk::Orientation::Vertical).build();
            text.append(&gtk::Label::builder().label(label.as_str()).xalign(0.0).wrap(true).build());
            if let Some(d) = o["description"].as_str().filter(|d| !d.is_empty()) {
                text.append(&gtk::Label::builder().label(d).xalign(0.0).wrap(true).css_classes(["dim-label"]).build());
            }
            let b = gtk::CheckButton::builder().child(&text).build();
            if !multi {
                b.set_group(group.as_ref());
                group.get_or_insert_with(|| b.clone());
            }
            let sync = Rc::clone(&sync);
            b.connect_toggled(move |_| sync());
            qbox.append(&b);
            options.push((label, b));
        }
        let other = gtk::CheckButton::builder().label(say("common.other", &[])).build();
        if !multi {
            other.set_group(group.as_ref());
        }
        let entry = gtk::Entry::builder().placeholder_text(say("asks.own_answer", &[])).hexpand(true).visible(false).build();
        {
            let (entry, sync) = (entry.downgrade(), Rc::clone(&sync));
            other.connect_toggled(move |b| {
                if let Some(entry) = entry.upgrade() {
                    entry.set_visible(b.is_active());
                    if b.is_active() {
                        entry.grab_focus();
                    }
                }
                sync();
            });
        }
        {
            let sync = Rc::clone(&sync);
            entry.connect_changed(move |_| sync());
            let send = send.downgrade();
            entry.connect_activate(move |_| {
                if let Some(send) = send.upgrade().filter(|s| s.is_sensitive()) {
                    send.emit_clicked();
                }
            });
        }
        qbox.append(&other);
        qbox.append(&entry);
        picks.borrow_mut().push((question.to_owned(), options, other, entry));
        form.append(&qbox);
    }
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let skip = gtk::Button::builder().label(say("asks.skip", &[])).build();
    {
        let (answer, id, tool, form_w, input) = (answer.clone(), ask.request_id.clone(), ask.tool.clone().flatten().unwrap_or_else(|| "AskUserQuestion".into()), form.downgrade(), input.clone());
        send.connect_clicked(move |_| {
            if let Some(form) = form_w.upgrade() {
                form.set_sensitive(false);
            }
            let mut updated = input.clone();
            if let Some(map) = updated.as_object_mut() {
                map.insert("answers".into(), serde_json::Value::Object(answers()));
            }
            answer(id.clone(), tool.clone(), AskAnswer::Answered(updated));
        });
    }
    {
        let (id, tool, form_w) = (ask.request_id.clone(), ask.tool.clone().flatten().unwrap_or_else(|| "AskUserQuestion".into()), form.downgrade());
        skip.connect_clicked(move |_| {
            if let Some(form) = form_w.upgrade() {
                form.set_sensitive(false);
            }
            answer(id.clone(), tool.clone(), AskAnswer::Skip);
        });
    }
    row.append(&send);
    row.append(&skip);
    form.append(&row);
    sync();
    form
}

fn sel_label(markup: &str) -> gtk::Label {
    let text = paragraph("");
    text.set_markup(markup);
    text.connect_activate_link(|label, uri| {
        if uri.starts_with("https://") || uri.starts_with("http://") || uri.starts_with("mailto:") {
            return gtk::glib::Propagation::Proceed;
        }
        // (a file's link: an HTML page as a page (this machine's in the browser, another host's in Emission); any
        // other in the side panel's code view, at its line: markdownview.open_code)
        if crate::html_links::activate(label, uri) {
            return gtk::glib::Propagation::Stop;
        }
        crate::side_panel::signal::activate(label, uri);
        gtk::glib::Propagation::Stop
    });
    // (a file link's right-click: Copy Path, Open in Your Browser, Open in Internal Browser)
    crate::html_links::menu_on(&text);
    if markup.contains("baude-ref:") {
        crate::side_panel::signal::follow(&text);
    }
    text
}

/// What a block being read is, till its end (markdownview.markdown_blocks' kinds).
enum Block {
    Para,
    Heading(u8),
    Item { depth: usize, marker: String },
    Quote,
}

/// Markdown drawn as markdownview.MarkdownView draws it: a widget a block (a paragraph, a heading, a list item with
/// its marker, a quote, a rule, a code block, a table), 6px apart.
pub fn markdown(source: &str) -> gtk::Box {
    let container = column(6);
    container.add_css_class("md-root");
    let mut markup = String::new();
    let mut code = None::<String>;
    let mut language = String::new();
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut blocks: Vec<Block> = Vec::new();
    let mut quotes = 0usize;
    let mut table: Option<Vec<Vec<String>>> = None;
    let mut link_ends: Vec<String> = Vec::new();
    // (a picture being read: its address and its alt text, drawn as a block of its own as it ends)
    let mut image: Option<(String, String)> = None;
    // (pictures read, drawn after the block they're in: a flush mid-line would split its markup, an open <b> or <a>)
    let mut pictures: Vec<gtk::Widget> = Vec::new();
    let escape = gtk::glib::markup_escape_text;
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    // (what's been read so far drawn as the block it's in: called as a block ends, or another starts inside it)
    let flush = |container: &gtk::Box, markup: &mut String, block: Option<&Block>, quoted: bool| {
        let text = markup.trim().to_owned();
        markup.clear();
        if text.is_empty() {
            return;
        }
        let widget: gtk::Widget = match block {
            Some(Block::Heading(level)) => {
                let label = sel_label(&format!("<b>{text}</b>"));
                label.add_css_class(&format!("md-h{}", (*level).min(3)));
                crate::side_panel::signal::with_logos(&label)
            }
            Some(Block::Item { depth, marker }) => {
                let row = gtk::Box::builder()
                    .spacing(6)
                    .margin_start(6 + 18 * *depth as i32)
                    .build();
                let mark = gtk::Label::builder()
                    .label(marker.as_str())
                    .yalign(0.0)
                    .xalign(1.0)
                    .width_chars(2)
                    .css_classes(["md-marker"])
                    .build();
                let body = sel_label(&text);
                body.set_hexpand(true);
                row.append(&mark);
                row.append(&crate::side_panel::signal::with_logos(&body));
                row.upcast()
            }
            _ => {
                let label = sel_label(&text);
                if quoted {
                    label.add_css_class("md-quote");
                }
                crate::side_panel::signal::with_logos(&label)
            }
        };
        container.append(&widget);
    };
    for event in pulldown_cmark::TextMergeStream::new(Parser::new_ext(source, options)) {
        // (the block the pictures were in drawn: they go under it)
        if !pictures.is_empty() && markup.is_empty() && image.is_none() {
            for picture in pictures.drain(..) {
                container.append(&picture);
            }
        }
        if let Some((_, alt)) = image.as_mut() {
            match event {
                Event::End(TagEnd::Image) => {
                    let (dest, alt) = image.take().unwrap_or_default();
                    pictures.push(markdown_picture(&dest, &alt));
                }
                Event::Text(text) | Event::Code(text) => alt.push_str(&text),
                _ => {}
            }
            continue;
        }
        if let Event::Start(Tag::Image { dest_url, .. }) = &event
            && table.is_none()
            && code.is_none()
        {
            image = Some((dest_url.to_string(), String::new()));
            continue;
        }
        if let Some(rows) = table.as_mut() {
            match event {
                Event::End(TagEnd::Table) => {
                    container.append(&markdown_table(&table.take().unwrap_or_default()));
                }
                Event::Start(Tag::TableHead | Tag::TableRow) => rows.push(Vec::new()),
                Event::Start(Tag::TableCell) => markup.clear(),
                Event::End(TagEnd::TableCell) => {
                    if let Some(row) = rows.last_mut() {
                        row.push(std::mem::take(&mut markup));
                    }
                }
                Event::Text(text) => markup.push_str(&escape(&text)),
                Event::Code(text) => markup.push_str(&inline_code(&text)),
                Event::Start(Tag::Strong) => markup.push_str("<b>"),
                Event::End(TagEnd::Strong) => markup.push_str("</b>"),
                Event::Start(Tag::Emphasis) => markup.push_str("<i>"),
                Event::End(TagEnd::Emphasis) => markup.push_str("</i>"),
                _ => {}
            }
            continue;
        }
        match event {
            Event::Start(Tag::Table(_)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                table = Some(Vec::new());
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                language = match kind {
                    pulldown_cmark::CodeBlockKind::Fenced(lang) => lang.into_string(),
                    pulldown_cmark::CodeBlockKind::Indented => String::new(),
                };
                code = Some(String::new());
            }
            Event::End(TagEnd::CodeBlock) => {
                if let Some(code) = code.take() {
                    container.append(&code_block(
                        language.split_whitespace().next().unwrap_or(""),
                        &code,
                    ));
                }
            }
            Event::Text(text) if code.is_some() => code.as_mut().unwrap().push_str(&text),
            // (outside a link of its own: its addresses and paths linked)
            Event::Text(text) if link_ends.is_empty() => markup.push_str(&linked_text(&text)),
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                markup.push_str(&escape(&text));
            }
            Event::Code(text) => markup.push_str(&inline_code(&text)),
            Event::Start(Tag::Strong) => markup.push_str("<b>"),
            Event::End(TagEnd::Strong) => markup.push_str("</b>"),
            Event::Start(Tag::Emphasis) => markup.push_str("<i>"),
            Event::End(TagEnd::Emphasis) => markup.push_str("</i>"),
            Event::Start(Tag::Strikethrough) => markup.push_str("<s>"),
            Event::End(TagEnd::Strikethrough) => markup.push_str("</s>"),
            // (from a tool or the web: a link only if it's to the web; else its words, plain)
            Event::Start(Tag::Link { dest_url, .. })
                if UNTRUSTED.get() && !(dest_url.starts_with("https://") || dest_url.starts_with("http://")) =>
            {
                link_ends.push(String::new());
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                match crate::side_panel::signal::link_tags(&dest_url) {
                    Some((open, close)) => {
                        markup.push_str(&open);
                        link_ends.push(close);
                    }
                    None => {
                        // (a [link](path) to a file that exists, relative to the chat's folder: its absolute path)
                        let file = with_scope(|s| client_core::links::resolve_link(&dest_url, s.link_base.as_deref()?));
                        // (or, in a chat on another host, an HTML page there: opened through it, html_links)
                        let remote = with_scope(|s| {
                            let (host, id, folder) = s.remote.as_ref().filter(|_| s.link_base.is_none())?;
                            let path = client_core::links::resolve_remote_link(&dest_url, folder.as_deref())?;
                            Some(client_core::html_links::remote_href(host, id, path))
                        });
                        let href = match (file, remote) {
                            (Some((path, line)), _) => client_core::links::Target::File { path, line }.href(),
                            (None, Some(remote)) => remote,
                            (None, None) => dest_url.to_string(),
                        };
                        let _ = write!(markup, "<a href=\"{}\">", escape(&href));
                        link_ends.push("</a>".into());
                    }
                }
            }
            Event::End(TagEnd::Link) => {
                markup.push_str(&link_ends.pop().unwrap_or_else(|| "</a>".into()))
            }
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                blocks.push(Block::Heading(level as u8));
            }
            Event::Start(Tag::Paragraph) => {
                if !matches!(blocks.last(), Some(Block::Item { .. })) {
                    flush(&container, &mut markup, blocks.last(), quotes > 0);
                    blocks.push(Block::Para);
                }
            }
            Event::End(TagEnd::Paragraph) => {
                if matches!(blocks.last(), Some(Block::Para)) {
                    flush(&container, &mut markup, blocks.last(), quotes > 0);
                    blocks.pop();
                }
            }
            Event::End(TagEnd::Heading(_)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                blocks.pop();
            }
            Event::Start(Tag::List(start)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                let depth = lists.len().saturating_sub(1);
                let marker = match lists.last_mut() {
                    Some(Some(number)) => {
                        *number += 1;
                        format!("{}.", *number - 1)
                    }
                    _ => (if depth % 2 == 0 { "•" } else { "◦" }).to_owned(),
                };
                blocks.push(Block::Item { depth, marker });
            }
            Event::End(TagEnd::Item) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                blocks.pop();
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                quotes += 1;
                blocks.push(Block::Quote);
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&container, &mut markup, blocks.last(), true);
                quotes -= 1;
                blocks.pop();
            }
            // (a line break inside a paragraph kept, as Python's paragraphs joined their lines with one)
            Event::SoftBreak => markup.push('\n'),
            Event::HardBreak => markup.push('\n'),
            Event::Rule => {
                flush(&container, &mut markup, blocks.last(), quotes > 0);
                container.append(
                    &gtk::Separator::builder()
                        .margin_top(4)
                        .margin_bottom(4)
                        .build(),
                );
            }
            Event::TaskListMarker(true) => markup.push_str("☑ "),
            Event::TaskListMarker(false) => markup.push_str("☐ "),
            _ => {}
        }
    }
    flush(&container, &mut markup, blocks.last(), quotes > 0);
    for picture in pictures {
        container.append(&picture);
    }
    container
}

/// Inline code (markdownview._inline): in the code's letters, a little smaller, on a faint grey.
fn inline_code(text: &str) -> String {
    format!(
        "<span font_family=\"monospace\" size=\"90%\" bgcolor=\"#7f7f7f\" bgalpha=\"22%\">{}</span>",
        gtk::glib::markup_escape_text(text)
    )
}

/// A table (markdownview.markdown_table): a grid, its header shaded, its rows ruled; wider than the chat, it scrolls.
/// A Markdown picture: one of the Inbox's kept pictures (inboxask::is_kept_picture: never another file on the
/// machine, whoever's text names it), or one on the web that may be fetched (links::web_image_ok, and where its name
/// leads checked as it's fetched); read and decoded off the main thread, fitted to the column, kept for the next time
/// it's drawn; else, or till it's read, its alt text.
fn markdown_picture(dest: &str, alt: &str) -> gtk::Widget {
    /// The most a file's read for one.
    const FILE_MOST: u64 = 32 * 1024 * 1024;
    /// Decoded no bigger than this (a card's width on a 2x screen, PICTURE_MAX_H tall at 2x).
    const MOST: (u32, u32) = (1800, PICTURE_MAX_H as u32 * 2);
    /// The last pictures drawn, by address: drawn again from here, not fetched again; and those being fetched.
    type Kept = Vec<(String, Option<(gtk::gdk::Texture, Arc<[u8]>)>)>;
    thread_local!(static KEPT: RefCell<Kept> = RefCell::default());
    let slot = gtk::Box::builder().orientation(gtk::Orientation::Vertical).halign(gtk::Align::Start).build();
    let said = gtk::Label::builder().label(alt).xalign(0.0).wrap(true).css_classes(["dim-label"]).visible(!alt.is_empty()).build();
    slot.append(&said);
    // (clicked, the large view, ← and → through the pictures beside it: an Inbox ask's, a reply's)
    let name = if alt.trim().is_empty() {
        dest.rsplit('/').next().unwrap_or(dest).to_owned()
    } else {
        alt.to_owned()
    };
    let path = client_core::links::file_url_path(dest).map(|p| p.display().to_string());
    let show = move |slot: &gtk::Box, texture: &gtk::gdk::Texture, data: &Arc<[u8]>| {
        while let Some(child) = slot.first_child() {
            slot.remove(&child);
        }
        let picture = crate::fit_picture::FitPicture::new(texture, PICTURE_MAX_H);
        let me = crate::lightbox::Shown { data: Arc::clone(data), name: name.clone(), path: path.clone() };
        unsafe { picture.set_data("md-shown", me.clone()) };
        let held = picture.downgrade();
        crate::lightbox::interactive(&picture, Rc::new(move || held.upgrade().map(|p| markdown_pictures_beside(p.upcast_ref())).unwrap_or_default()), me);
        slot.append(&picture);
    };
    let url = dest.to_owned();
    match KEPT.with_borrow(|k| k.iter().find(|(u, _)| *u == url).map(|(_, t)| t.clone())) {
        Some(Some((texture, data))) => {
            show(&slot, &texture, &data);
            return slot.upcast();
        }
        // (being fetched for another drawing of it: this one waits for the next)
        Some(None) => return slot.upcast(),
        None => {}
    }
    enum From {
        File(std::path::PathBuf),
        Web(String),
    }
    let from = match client_core::links::file_url_path(dest) {
        Some(path) => client_core::inboxask::is_kept_picture(&path).then_some(From::File(path)),
        None => client_core::links::web_image_ok(dest).then(|| From::Web(dest.to_owned())),
    };
    let Some(from) = from else { return slot.upcast() };
    KEPT.with_borrow_mut(|k| {
        k.push((url.clone(), None));
        let len = k.len();
        if len > 64 {
            k.drain(..len - 64);
        }
    });
    let weak = slot.downgrade();
    gtk::glib::spawn_future_local(async move {
        let decoded = gtk::gio::spawn_blocking(move || {
            let bytes = match from {
                From::File(path) => {
                    use std::io::Read;
                    let mut bytes = Vec::new();
                    std::fs::File::open(&path).ok()?.take(FILE_MOST).read_to_end(&mut bytes).ok()?;
                    bytes
                }
                From::Web(url) => client_core::links::fetch_web_image(&url).ok()?,
            };
            let fitted = client_core::pictures::decoded_to_fit(&bytes, MOST.0, MOST.1)?;
            Some((fitted, Arc::<[u8]>::from(bytes)))
        })
        .await
        .ok()
        .flatten();
        let got = decoded.map(|((w, h, rgba), data)| -> (gtk::gdk::Texture, Arc<[u8]>) {
            let texture = gtk::gdk::MemoryTexture::new(w as i32, h as i32, gtk::gdk::MemoryFormat::R8g8b8a8, &gtk::glib::Bytes::from_owned(rgba), w as usize * 4).upcast();
            (texture, data)
        });
        KEPT.with_borrow_mut(|k| {
            k.retain(|(u, _)| *u != url);
            // (one that couldn't be had isn't kept: asked again the next time it's drawn)
            if let Some(got) = &got {
                k.push((url.clone(), Some(got.clone())));
            }
            // (their files' bytes (for the large view) kept to BYTES_MOST in all: the oldest let go of first)
            const BYTES_MOST: usize = 256 * 1024 * 1024;
            while k.iter().filter_map(|(_, g)| g.as_ref()).map(|(_, d)| d.len()).sum::<usize>() > BYTES_MOST && k.len() > 1 {
                k.remove(0);
            }
        });
        if let (Some(slot), Some((texture, data))) = (weak.upgrade(), got) {
            show(&slot, &texture, &data);
        }
    });
    slot.upcast()
}

/// The Markdown pictures beside picture, in order: those of the Inbox ask it's in (its card), else of the Markdown
/// it's in (the outermost).
pub(crate) fn markdown_pictures_beside(picture: &gtk::Widget) -> Vec<crate::lightbox::Shown> {
    let mut scope = picture.clone();
    let mut at = picture.parent();
    while let Some(w) = at {
        if w.has_css_class("ask-card") || w.has_css_class("ask-page") {
            scope = w;
            break;
        }
        if w.has_css_class("md-root") {
            scope = w.clone();
        }
        at = w.parent();
    }
    let mut found = Vec::new();
    let mut stack = vec![scope];
    while let Some(w) = stack.pop() {
        if let Some(shown) = unsafe { w.data::<crate::lightbox::Shown>("md-shown") } {
            found.push(unsafe { shown.as_ref() }.clone());
        }
        let mut c = w.last_child();
        while let Some(x) = c {
            c = x.prev_sibling();
            stack.push(x);
        }
    }
    found
}

fn markdown_table(rows: &[Vec<String>]) -> gtk::Overlay {
    let grid = gtk::Grid::builder()
        .hexpand(true)
        .css_classes(["md-table"])
        .build();
    let width = rows.iter().map(Vec::len).max().unwrap_or(0);
    let mut cells = Vec::new();
    for (r, row) in rows.iter().enumerate() {
        for c in 0..width {
            let cell = row.get(c).map(String::as_str).unwrap_or("");
            let label = sel_label(&if r == 0 {
                format!("<b>{cell}</b>")
            } else {
                cell.to_owned()
            });
            label.set_valign(gtk::Align::Fill);
            label.set_yalign(0.0);
            label.set_hexpand(true);
            label.add_css_class(if r == 0 { "md-head" } else { "md-cell" });
            grid.attach(&label, c as i32, r as i32, 1, 1);
            cells.push((label, cell.chars().count()));
        }
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&grid)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        // (External, not Never: never scrolled up and down, and not held to its table's squeezed height (fit, below))
        .vscrollbar_policy(gtk::PolicyType::External)
        .propagate_natural_height(true)
        .css_classes(["md-table-scroll"])
        .build();
    let cells = std::rc::Rc::new(cells);
    let wrapped = std::rc::Rc::new(std::cell::Cell::new(!TABLES_UNWRAPPED.load(Ordering::Relaxed)));
    // (wrapped: each cell at least TABLE_LEAST characters wide (dates and names whole), as wide as its text where
    // there's room, its words wrapping inside its column; the table the chat's width, sideways scrolled only where its
    // columns can't fit. Unwrapped: each cell on one line, the table scrolled sideways)
    // (a cell up to TABLE_LEAST long is never wrapped: a short word or date stays whole)
    let set_cells = |cells: &[(gtk::Label, usize)], on: bool| {
        for (label, n) in cells {
            let wraps = on && *n > TABLE_LEAST;
            label.set_wrap(wraps);
            label.set_wrap_mode(gtk::pango::WrapMode::WordChar);
            label.set_width_chars(if wraps { TABLE_LEAST as i32 } else { -1 });
            label.set_max_width_chars(if wraps { *n as i32 } else { -1 });
        }
    };
    set_cells(&cells, wrapped.get());
    // (a scroller that scrolls sideways asks its table's height as if squeezed to its narrowest, every cell wrapped
    // most: held to the table's height at the width it's given instead, as that changes)
    let fit = {
        let (scroll, grid) = (scroll.downgrade(), grid.downgrade());
        std::rc::Rc::new(move |width: i32| {
            let (Some(scroll), Some(grid)) = (scroll.upgrade(), grid.upgrade()) else { return };
            let (least, _, _, _) = grid.measure(gtk::Orientation::Horizontal, -1);
            let (_, natural, _, _) = grid.measure(gtk::Orientation::Vertical, width.max(least));
            if natural > 0 && scroll.max_content_height() != natural {
                scroll.set_max_content_height(natural);
            }
        })
    };
    let probe = gtk::DrawingArea::builder().can_target(false).build();
    {
        let fit = fit.clone();
        probe.connect_resize(move |_, width, _| {
            let fit = fit.clone();
            glib::idle_add_local_once(move || fit(width));
        });
    }
    let button = gtk::Button::builder()
        .icon_name("baude-wrap-symbolic")
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(5)
        .margin_end(5)
        .css_classes(["circular", "table-wrap"])
        .build();
    let show_button = |button: &gtk::Button, wrapped: bool, hovered: bool| {
        button.set_tooltip_text(Some(&say(if wrapped { "code_view.unwrap_table" } else { "code_view.wrap_table" }, &[])));
        if wrapped {
            button.remove_css_class("unwrapped");
        } else {
            button.add_css_class("unwrapped");
        }
        // (seen with the pointer over the table, and while it's unwrapped; every table's, in the tables-hover scene)
        let hovered = hovered || TABLES_HOVERED.load(Ordering::Relaxed);
        button.set_opacity(if hovered || !wrapped { 1.0 } else { 0.0 });
        button.set_can_target(hovered || !wrapped);
    };
    show_button(&button, wrapped.get(), false);
    let hovered = std::rc::Rc::new(std::cell::Cell::new(false));
    {
        let (cells, wrapped, hovered, fit, probe) = (cells.clone(), wrapped.clone(), hovered.clone(), fit.clone(), probe.downgrade());
        button.connect_clicked(move |button| {
            wrapped.set(!wrapped.get());
            set_cells(&cells, wrapped.get());
            show_button(button, wrapped.get(), hovered.get());
            if let Some(probe) = probe.upgrade() {
                let (fit, width) = (fit.clone(), probe.width());
                glib::idle_add_local_once(move || fit(width));
            }
        });
    }
    let overlay = gtk::Overlay::builder().child(&scroll).build();
    overlay.add_overlay(&probe);
    overlay.set_measure_overlay(&probe, false);
    overlay.add_overlay(&button);
    let motion = gtk::EventControllerMotion::new();
    {
        let (button, wrapped, hovered) = (button.clone(), wrapped.clone(), hovered.clone());
        motion.connect_enter(move |_, _, _| {
            hovered.set(true);
            show_button(&button, wrapped.get(), true);
        });
    }
    {
        let (button, wrapped, hovered) = (button.clone(), wrapped.clone(), hovered.clone());
        motion.connect_leave(move |_| {
            hovered.set(false);
            show_button(&button, wrapped.get(), false);
        });
    }
    overlay.add_controller(motion);
    overlay
}

/// A wrapped table's cells are at least this many characters wide (where the chat's narrower, it scrolls sideways).
const TABLE_LEAST: usize = 20;

/// Tables start unwrapped (the tables-unwrapped scene, for a shot of that and its button).
static TABLES_UNWRAPPED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Every table's wrap button shown as with the pointer over it (the tables-hover scene).
static TABLES_HOVERED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Tables drawn from now show their wrap button as hovered (the tables-hover scene).
pub fn set_tables_hovered(on: bool) {
    TABLES_HOVERED.store(on, Ordering::Relaxed);
}

/// Tables drawn from now start unwrapped (the tables-unwrapped scene).
pub fn set_tables_unwrapped(on: bool) {
    TABLES_UNWRAPPED.store(on, Ordering::Relaxed);
}

/// What a code block's at most (CodeBlock.max_height): 2/3 of the chat's visible height, once that's known. (An
/// atomic, not a thread-local: a crate with thread-locals can't be hot patched.)
static CODE_MAX: AtomicI32 = AtomicI32::new(600);

/// Code blocks at most h tall (at least 160), those drawn already in root too (CodeBlock.set_max_height).
pub fn set_code_max_height(root: &gtk::Widget, h: f64) {
    let h = (h as i32).max(160);
    if CODE_MAX.swap(h, Ordering::Relaxed) == h {
        return;
    }
    fn walk(widget: &gtk::Widget, h: i32) {
        if let Some(scroll) = widget.downcast_ref::<gtk::ScrolledWindow>()
            && scroll.has_css_class("code-scroll")
        {
            scroll.set_max_content_height(h);
            return;
        }
        let mut child = widget.first_child();
        while let Some(widget) = child {
            walk(&widget, h);
            child = widget.next_sibling();
        }
    }
    walk(root, h);
}

/// Each code block's height said against its text's natural height and its cap (the measure-code scene).
pub fn measure_code(root: &gtk::Widget) {
    let mut stack = vec![root.clone()];
    while let Some(w) = stack.pop() {
        if let Some(scroll) = w.downcast_ref::<gtk::ScrolledWindow>()
            && scroll.has_css_class("code-scroll")
        {
            let child = scroll.child();
            let (_, nat, _, _) = child.as_ref().map_or((0, 0, 0, 0), |c| c.measure(gtk::Orientation::Vertical, -1));
            let (_, snat, _, _) = scroll.measure(gtk::Orientation::Vertical, scroll.width());
            eprintln!(
                "code-scroll: allocated {}x{}, child natural {}, scroller natural-for-width {}, max {}, mapped {}",
                scroll.width(), scroll.height(), nat, snat, scroll.max_content_height(), scroll.is_mapped()
            );
            continue;
        }
        let mut c = w.first_child();
        while let Some(x) = c {
            stack.push(x.clone());
            c = x.next_sibling();
        }
    }
}

/// A block of code: its text in a scroller at most 2/3 of the chat tall (set_code_max_height), its language and Copy over its top right corner
/// (markdownview.CodeBlock).
pub fn code_block(language: &str, code: &str) -> gtk::Overlay {
    let code = code.trim_end_matches('\n').to_owned();
    let text = gtk::Label::builder()
        .label(&code)
        .xalign(0.0)
        .yalign(0.0)
        .selectable(true)
        .css_classes(["mono"])
        .build();
    // (coloured as its language's code, its first CODE_COLOURED bytes to a line's end: a huge log isn't held up for)
    const CODE_COLOURED: usize = 100_000;
    if !language.is_empty() {
        let cut = if code.len() <= CODE_COLOURED {
            code.len()
        } else {
            // (back to a character's start before cutting: code isn't all ASCII)
            let mut at = CODE_COLOURED;
            while !code.is_char_boundary(at) {
                at -= 1;
            }
            code[..at].rfind('\n').unwrap_or(0)
        };
        text.set_attributes(Some(&crate::side_panel::code::code_attrs(&code[..cut], language)));
    }
    let scroll = gtk::ScrolledWindow::builder()
        .child(&text)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .propagate_natural_height(true)
        .max_content_height(CODE_MAX.load(Ordering::Relaxed))
        .css_classes(["code-scroll"])
        .build();
    let block = gtk::Overlay::builder()
        .child(&scroll)
        .css_classes(["codeblock"])
        .build();
    let corner = gtk::Box::builder()
        .spacing(4)
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .css_classes(["code-corner"])
        .build();
    if !language.is_empty() {
        corner.append(
            &gtk::Label::builder()
                .label(language)
                .css_classes(["code-lang"])
                .build(),
        );
    }
    let copy = icon_button("edit-copy-symbolic", "Copy");
    copy.add_css_class("code-copy");
    copy.connect_clicked(move |button| button.clipboard().set_text(&code));
    corner.append(&copy);
    block.add_overlay(&corner);
    block
}

/// A tool call as toolcards.ToolCard draws it: one line, its name in bold, the toggles that open what it was given and
/// what came back (Output once there's some, Error for a failed one), a line on what it's for (summarize_tool), and a
/// spinner while it runs; what the toggles open goes under it. A failed one's border is red.
fn tool_card(tool: &ToolCall, disclosed: &Disclosed) -> gtk::Box {
    if let Some(card) = mesh_card(tool, disclosed) {
        return card;
    }
    let (name, failed) = (tool.name.as_str(), tool.failed);
    let card = column(0);
    card.add_css_class("tool-card");
    if failed {
        card.add_css_class("error");
    }
    // (its turn stopped before it gave anything back: marked red, "· interrupted" after its line, toolcards'
    // interrupted state, not left spinning or looking done)
    let interrupted = !failed && tool.output.is_none() && tool.interrupted;
    if interrupted {
        card.add_css_class("interrupted");
    }
    // (everything under its line, below its buttons (what it was given, what it gave back, its pictures, an ask), is
    // card_gap below it: one rule. Not the grid's row spacing: a closed Input's revealer is a row of its own too)
    let grid = gtk::Grid::new();
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let title = gtk::Label::builder().xalign(0.0).build();
    let shown = tool_label(name);
    if shown.chars().count() > 40 {
        title.set_ellipsize(gtk::pango::EllipsizeMode::End);
        title.set_max_width_chars(40);
    }
    title.set_markup(&format!("<b>{}</b>", gtk::glib::markup_escape_text(&shown)));
    let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    let header = gtk::Label::builder()
        .xalign(0.0)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .hexpand(true)
        .selectable(true)
        .can_focus(false)
        .label(tool.description.as_str())
        .build();
    line.append(&title);
    line.append(&toggles);
    line.append(&header);
    grid.attach(&line, 0, 0, 1, 1);
    card.append(&grid);
    let shown = tool.clone();
    // (asked about it: what it would run opened, to judge it; folded again once it's answered, unless you opened it:
    // toolcards' opened_to_ask)
    let key = (tool.id.clone(), false);
    let asking = name != "AskUserQuestion" && !client_core::tool_view::input_redundant(tool) && ask_for(tool).is_some();
    OPENED_TO_ASK.with(|asked| {
        let mut asked = asked.borrow_mut();
        if asking {
            // (opened once, as it's asked: closed again by you, it stays closed)
            if !asked.contains_key(&tool.id) {
                let ours = !disclosed.borrow().contains(&key);
                if ours {
                    disclosed.borrow_mut().insert(key.clone());
                }
                asked.insert(tool.id.clone(), ours);
            }
        } else if let Some(ours) = asked.remove(&tool.id)
            && ours
        {
            disclosed.borrow_mut().remove(&key);
        }
    });
    if !client_core::tool_view::input_redundant(tool) {
        disclosure(
            &toggles,
            &grid,
            1,
            &input_word(name),
            (tool.id.clone(), false),
            disclosed,
            move || input_view(&shown),
        );
    }
    // (a subagent's, its page there in the side panel: View, beside its Prompt where its Output was, opens it there
    // rather than folding open what it said; its Output kept only for an Error: sidepanel.link_card)
    let shell = crate::app::active_shell();
    let agent_call = matches!(name.rsplit("__").next().unwrap_or(name), "Agent" | "Task") && !failed && shell.is_some();
    let subagent = agent_call && shell.as_ref().is_some_and(|s| crate::side_panel::subagents::knows(s, &tool.id));
    if agent_call {
        let view = gtk::Button::builder()
            .label(say("common.view", &[]))
            .tooltip_text(say("tool_calls.view_tip", &[]))
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .css_classes(["tool-toggle"])
            .build();
        let (weak, id) = (shell.as_ref().map(Rc::downgrade), tool.id.clone());
        view.connect_clicked(move |button| {
            if let Some(shell) = crate::app::shell_for(button).or_else(|| weak.as_ref().and_then(std::rc::Weak::upgrade)) {
                crate::side_panel::subagents::view_agent(&shell, &id);
            }
        });
        toggles.append(&view);
    }
    // (a command or subagent running in the foreground, its agent Claude Code's: Background moves it there, as Claude
    // Code's Ctrl+B does; it goes on, and the turn takes in what's sent meanwhile: toolcards.offer_background)
    let claude = shell.as_ref().is_some_and(|s| s.offers_background());
    if claude && tool.backgroundable() && ask_for(tool).is_none() {
        let back = gtk::Button::builder()
            .label(say("tool_calls.to_background", &[]))
            .tooltip_text(say("tool_calls.to_background_tip", &[]))
            .valign(gtk::Align::Center)
            .focus_on_click(false)
            .css_classes(["tool-toggle"])
            .build();
        let (weak, id, what) = (shell.as_ref().map(Rc::downgrade), tool.id.clone(), tool_label(name));
        back.connect_clicked(move |button| {
            let Some(shell) = crate::app::shell_for(button).or_else(|| weak.as_ref().and_then(std::rc::Weak::upgrade)) else { return };
            let Some(item) = shell.view.borrow().selected_chat.clone() else { return };
            let Some(client) = shell.network.client(&item.host) else { return };
            // (asked once: hidden till its result says it's moved, or back if it couldn't be)
            button.set_sensitive(false);
            let (button, window, network, what) = (button.downgrade(), shell.window.clone(), shell.network.clone(), what.clone());
            let id = id.clone();
            glib::spawn_future_local(async move {
                let chat = item.clone();
                let asked = tokio::spawn(async move {
                    client.control(&chat.id, &client_core::chat::ControlRequest::BackgroundTasks { tool_use_id: id }).await.map_err(|e| e.to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                // (its answer read off the chat as it comes, for up to 15 s: no answer leaves it greyed, as it may yet move)
                let outcome = match asked {
                    Err(why) => Err(Some(why)),
                    Ok(request_id) => {
                        let mut got = Ok(());
                        for _ in 0..60 {
                            glib::timeout_future(std::time::Duration::from_millis(250)).await;
                            if let Some(answer) = network.read(|app| client_core::chat::background_outcome(app, &item, &request_id)) {
                                got = answer;
                                break;
                            }
                        }
                        got
                    }
                };
                if let Err(why) = outcome {
                    if let Some(b) = button.upgrade() {
                        b.set_sensitive(true);
                    }
                    let said = match why {
                        Some(why) => say("tool_calls.not_moved_why", &[("why", why.as_str().into())]),
                        None => say("tool_calls.not_moved", &[("what", what.as_str().into())]),
                    };
                    crate::dialogs::toast(&window, &said);
                }
            });
        });
        toggles.append(&back);
    }
    // (a result that only says the edit or write went through: no Output to open, the card says it: said_nothing)
    let output = tool.output.clone().filter(|text| !subagent && !client_core::history::said_nothing(name, text, failed));
    if let Some(text) = output {
        let word = say(if failed { "meta.error" } else { "meta.output" }, &[]);
        disclosure(
            &toggles,
            &grid,
            2,
            &word,
            (tool.id.clone(), true),
            disclosed,
            {
                let tool = tool.clone();
                move || output_view(&tool, &text)
            },
        );
    } else if interrupted {
        line.append(&gtk::Label::builder().label(format!("· {}", say("meta.interrupted", &[]))).css_classes(["interrupted-tag"]).build());
    } else if tool.running() {
        let spinner = gtk::Spinner::builder()
            .spinning(true)
            .width_request(16)
            .height_request(16)
            .valign(gtk::Align::Center)
            .build();
        line.append(&spinner);
    }
    // (waiting on the person's say: asked here, in its own card, amber, Allow / Deny: toolcards' ask)
    if let Some((ask, answer)) = ask_for(tool) {
        card.add_css_class("asking");
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        row.set_margin_top(card_gap());
        if name == "AskUserQuestion" {
            // (claude's questions: answered in a form, sent back as the call's answers: toolcards.QuestionForm)
            row.append(&question_form(&ask, &tool.input, answer));
        } else {
            // (as pre-Sayonara's in-card ask: under what it would run, Allow, Always allow <tool>, Deny, left to right;
            // the card's header names the tool, so no line asks it again: windowremote.permission_card)
            let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let always = say("asks.always_allow", &[("tool", tool_label(name).as_str().into())]);
            let circumvent = with_scope(|s| s.circumvent.clone());
            for (word, how, class) in ask_buttons(always, circumvent.is_some()) {
                let button = gtk::Button::builder().label(word).build();
                if let Some(class) = class {
                    button.add_css_class(class);
                }
                if let Some(label) = button.child().and_downcast::<gtk::Label>() {
                    // (a long tool's name cut, the button no wider)
                    label.set_ellipsize(gtk::pango::EllipsizeMode::End);
                    label.set_max_width_chars(48);
                }
                let (answer, id, tool, all, to) = (answer.clone(), ask.request_id.clone(), ask.tool.clone().flatten().unwrap_or_else(|| name.to_owned()), buttons.downgrade(), circumvent.clone());
                button.connect_clicked(move |button| ask_clicked(button, how, to.clone(), &answer, &id, &tool, &all));
                buttons.append(&button);
            }
            row.append(&buttons);
        }
        grid.attach(&row, 0, 4, 1, 1);
    }
    // (the pictures its result carried, an image the Read tool read: shown under its line, no toggle to open)
    for (n, image) in tool.images.iter().enumerate() {
        // (laid out from its header at once; its pixels as they're decoded)
        // (a header it can't read: GDK's decoder for its size, as before)
        let Some((w, h)) = client_core::pictures::size(&image.data).or_else(|| {
            let t = gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from(&image.data[..])).ok()?;
            Some((t.width() as u32, t.height() as u32))
        }) else {
            continue;
        };
        let picture = tool_picture((w as i32, h as i32));
        let weak = picture.downgrade();
        tool_texture(image, move |texture| {
            if let Some(p) = weak.upgrade() {
                p.set_texture(&texture);
            }
        });
        let held = picture.downgrade();
        crate::lightbox::interactive(&picture, Rc::new(move || held.upgrade().map(|p| crate::lightbox::conversation_of(p.upcast_ref())).unwrap_or_default()), picture_shown(tool, image));
        grid.attach(&picture, 0, 5 + n as i32, 1, 1);
    }
    // (a Meta call that changed things: Keep and Undo for what it changed, on its line: metacards.batch_controls)
    if name.starts_with("mcp__app__")
        && let Some(shell) = shell.as_ref()
        && let Some(controls) = crate::meta_page::call_controls(shell, name, &tool.input)
    {
        line.append(&controls);
    }
    // (Meta's open_form: the form it brought up, in its place here once it's done (pinned over the box till then):
    // metachat.form_slot)
    if name.rsplit("__").next() == Some("open_form")
        && let Some(id) = tool.output.as_deref().and_then(|o| o.strip_prefix("Form ")).and_then(|o| o.split_whitespace().next())
    {
        let holder = column(0);
        grid.attach(&holder, 0, 4095, 1, 1);
        crate::meta_forms::slot(&holder, id);
    }
    // (an ask of the person's (ask_user, revise_ask): the ask it made, as the Inbox shows it, live under its line;
    // once it's answered or gone from the Inbox, Answered in its place: toolcards.show_ask, inboxview.AskInChat)
    // (the open chat read first: its borrow let go before the ask's drawn)
    let open = shell.as_ref().and_then(|s| s.view.borrow().selected_chat.clone());
    if client_core::inboxask::ASKS_PERSON.contains(&name)
        && let Some(id) = tool.output.as_deref().and_then(client_core::inboxask::ask_made)
        && let Some(shell) = shell.as_ref()
        && let Some(item) = open
    {
        let holder = column(0);
        holder.add_css_class("ask-in-chat");
        grid.attach(&holder, 0, 4096, 1, 1);
        asks_in_chat::add(shell, &holder, &line, item.host, id);
    }
    card
}

/// The asks shown in the chat under the calls that made them (inboxview.AskInChat): each drawn as the Inbox has it
/// while it waits on the person, Answered once it doesn't; drawn again as the Inbox changes (refresh).
pub(crate) mod asks_in_chat {
    use super::*;

    struct Shown {
        holder: glib::WeakRef<gtk::Box>,
        /// Its call's line: hidden while the ask's shown in its place (toolcards.show_ask's shown).
        line: glib::WeakRef<gtk::Box>,
        host: String,
        id: String,
        /// What it was last drawn as (its state, versions and replies), to draw it again only when that changes.
        drawn: Option<String>,
    }

    thread_local! {
        static SHOWN: RefCell<Vec<Shown>> = const { RefCell::new(Vec::new()) };
    }

    pub fn add(shell: &Rc<crate::app::Shell>, holder: &gtk::Box, line: &gtk::Box, host: String, id: String) {
        SHOWN.with_borrow_mut(|shown| shown.push(Shown { holder: holder.downgrade(), line: line.downgrade(), host, id, drawn: None }));
        refresh(shell);
    }

    /// Each drawn again at the next refresh, whatever it was (a picture of one fetched since).
    pub fn forget_drawn() {
        SHOWN.with_borrow_mut(|shown| shown.iter_mut().for_each(|s| s.drawn = None));
    }

    /// Each one drawn again if the Inbox has it otherwise now; those whose cards are gone forgotten.
    pub fn refresh(shell: &Rc<crate::app::Shell>) {
        let mut redraw = Vec::new();
        SHOWN.with_borrow_mut(|shown| {
            shown.retain(|s| s.holder.upgrade().is_some());
            if shown.is_empty() {
                return;
            }
            let (asks, listed) = shell.network.read(|app| {
                let listed: Vec<String> = app.hosts.remotes.iter().filter(|(_, r)| r.inbox_listed).map(|(k, _)| k.clone()).collect();
                (client_core::inboxask::live_asks(app), listed)
            });
            for s in shown.iter_mut() {
                // (its host's Inbox not come yet: not known to be answered, the call's own line kept meanwhile)
                if !listed.contains(&s.host) {
                    continue;
                }
                let live = asks.iter().find(|a| a.host == s.host && a.ask.id == s.id).cloned();
                let key = live.as_ref().map_or_else(
                    || "answered".to_owned(),
                    |a| format!("{:?}/{}/{}", a.ask.status, a.ask.versions.len(), a.ask.comments.iter().flatten().count()),
                );
                if s.drawn.as_deref() != Some(key.as_str()) {
                    s.drawn = Some(key);
                    if let Some(holder) = s.holder.upgrade() {
                        redraw.push((holder, s.line.upgrade(), live));
                    }
                }
            }
        });
        // (drawn off the list's borrow: a card's drawing may come back here)
        for (holder, line, live) in redraw {
            while let Some(child) = holder.first_child() {
                holder.remove(&child);
            }
            if let Some(line) = line {
                line.set_visible(live.is_none());
            }
            match live {
                Some(ask) => {
                    // (in its chat a plain card as a message to or from another is (#1458), a skin's Inbox dressing not on it)
                    let card = shell.inbox.ask_card(shell, &ask, false);
                    card.remove_css_class("ask-card");
                    holder.append(&card);
                    // (answered in words from the chat's own box: Reply, the bar over it (BaudeInternal#680))
                    let reply = gtk::Button::builder()
                        .label(say("inbox.reply", &[]))
                        .tooltip_text(say("inbox.reply_tip", &[]))
                        .halign(gtk::Align::Start)
                        .css_classes(["flat"])
                        .margin_top(4)
                        .build();
                    let (weak, ask) = (Rc::downgrade(shell), ask.clone());
                    reply.connect_clicked(move |_| {
                        if let Some(shell) = weak.upgrade() {
                            shell.reply_to(Some(ask.clone()));
                        }
                    });
                    holder.append(&reply);
                }
                None => holder.append(
                    &gtk::Label::builder()
                        .label(say("inbox.answered_in_chat", &[]))
                        .xalign(0.0)
                        .css_classes(["dim-label"])
                        .build(),
                ),
            }
        }
    }
}

/// A tool's picture as the large view shows it: named for the file it read, if it read one.
fn picture_shown(tool: &ToolCall, image: &client_core::history::ToolImage) -> crate::lightbox::Shown {
    // (the tool's input, free form: only its file_path read)
    let path = tool.input.get("file_path").and_then(serde_json::Value::as_str).map(str::to_owned);
    crate::lightbox::Shown {
        data: Arc::clone(&image.data),
        name: path.as_deref().map(|p| p.rsplit('/').next().unwrap_or(p).to_owned()).unwrap_or_else(|| say("images.untitled", &[])),
        path,
    }
}

/// Every picture of what's drawn, in order (the large view steps through them).
fn pictures(blocks: &[Arc<ChatBlock>]) -> Vec<crate::lightbox::Shown> {
    let mut out = Vec::new();
    for block in blocks {
        match block.as_ref() {
            ChatBlock::Tool(tool) => out.extend(tool.images.iter().map(|i| picture_shown(tool, i))),
            ChatBlock::Tools(run) => {
                for tool in run.calls() {
                    out.extend(tool.images.iter().map(|i| picture_shown(tool, i)));
                }
            }
            // (the pictures you sent too, where they are in the chat: ← and → step through them all)
            ChatBlock::Pictures(images) => out.extend(images.iter().map(sent_shown)),
            _ => {}
        }
    }
    out
}

/// A picture you sent, as the large view shows it (no file it came from: pasted or attached).
fn sent_shown(image: &client_core::history::ToolImage) -> crate::lightbox::Shown {
    crate::lightbox::Shown { data: Arc::clone(&image.data), name: say("images.untitled", &[]), path: None }
}

/// The pictures sent with a message, on your side of the chat, each as a tool's is drawn (decoded off the main
/// thread, at most PICTURE_MAX_H tall), a click on one opening it large among the chat's pictures.
fn sent_pictures(images: &[client_core::history::ToolImage]) -> gtk::Box {
    let row = gtk::Box::builder().spacing(8).halign(gtk::Align::End).css_classes(["sent-pictures"]).build();
    for image in images {
        let size = client_core::pictures::size(&image.data).map_or((PICTURE_MAX_H, PICTURE_MAX_H), |(w, h)| (w as i32, h as i32));
        let picture = tool_picture(size);
        picture.set_halign(gtk::Align::End);
        let weak = picture.downgrade();
        tool_texture(image, move |texture| {
            if let Some(picture) = weak.upgrade() {
                picture.set_texture(&texture);
            }
        });
        let held = picture.downgrade();
        crate::lightbox::interactive(&picture, Rc::new(move || held.upgrade().map(|p| crate::lightbox::conversation_of(p.upcast_ref())).unwrap_or_default()), sent_shown(image));
        row.append(&picture);
    }
    row
}

/// A tool's picture decoded off the main thread at the size it's shown at (client_core::pictures), once, not each time
/// its card's built again as the list scrolls: the last few kept, by the bytes they're from (an image is shared, not
/// copied, between a chat's blocks). done(texture) once it's decoded (at once if it's kept).
fn tool_texture(image: &client_core::history::ToolImage, done: impl FnOnce(gtk::gdk::Texture) + 'static) {
    const KEPT: usize = 48;
    // (what a card shows it at, on a 2× screen: PICTURE_MAX_H tall, a wide chat across)
    const MOST: (u32, u32) = (1800, 720);
    type Kept = Vec<(std::sync::Weak<[u8]>, gtk::gdk::Texture)>;
    thread_local!(static DECODED: RefCell<Kept> = RefCell::default());
    let kept = DECODED.with(|decoded| {
        let mut decoded = decoded.borrow_mut();
        let at = decoded.iter().position(|(bytes, _)| bytes.upgrade().is_some_and(|b| Arc::ptr_eq(&b, &image.data)))?;
        let kept = decoded.remove(at);
        let texture = kept.1.clone();
        decoded.push(kept);
        Some(texture)
    });
    if let Some(texture) = kept {
        return done(texture);
    }
    // (one being decoded already, for a card drawn again meanwhile: told too, not decoded twice)
    type Waiting = Vec<(std::sync::Weak<[u8]>, Vec<Box<dyn FnOnce(gtk::gdk::Texture)>>)>;
    thread_local!(static DECODING: RefCell<Waiting> = RefCell::default());
    let mut done = Some(done);
    DECODING.with_borrow_mut(|waiting| {
        waiting.retain(|(bytes, _)| bytes.strong_count() > 0);
        match waiting.iter_mut().find(|(bytes, _)| bytes.upgrade().is_some_and(|b| Arc::ptr_eq(&b, &image.data))) {
            Some((_, those)) => those.push(Box::new(done.take().expect("not taken yet"))),
            None => waiting.push((Arc::downgrade(&image.data), Vec::new())),
        }
    });
    let Some(done) = done else { return };
    let data = Arc::clone(&image.data);
    gtk::glib::spawn_future_local(async move {
        let bytes = Arc::clone(&data);
        let decoded = gtk::gio::spawn_blocking(move || client_core::pictures::decoded_to_fit(&bytes, MOST.0, MOST.1)).await.ok().flatten();
        let texture: Option<gtk::gdk::Texture> = match decoded {
            Some((w, h, rgba)) => Some(
                gtk::gdk::MemoryTexture::new(w as i32, h as i32, gtk::gdk::MemoryFormat::R8g8b8a8, &gtk::glib::Bytes::from_owned(rgba), w as usize * 4)
                    .upcast(),
            ),
            // (a format the decoder here doesn't read, GDK's may: its own, whole)
            None => gtk::gdk::Texture::from_bytes(&gtk::glib::Bytes::from(&data[..])).ok(),
        };
        let others = DECODING.with_borrow_mut(|waiting| {
            let at = waiting.iter().position(|(bytes, _)| bytes.upgrade().is_some_and(|b| Arc::ptr_eq(&b, &data)))?;
            Some(waiting.remove(at).1)
        });
        let Some(texture) = texture else { return };
        DECODED.with(|decoded| {
            let mut decoded = decoded.borrow_mut();
            decoded.retain(|(bytes, _)| bytes.strong_count() > 0);
            if decoded.len() >= KEPT {
                decoded.remove(0);
            }
            decoded.push((Arc::downgrade(&data), texture.clone()));
        });
        for other in others.into_iter().flatten() {
            other(texture.clone());
        }
        done(texture);
    });
}

/// The tallest a picture's drawn in the chat (a tool's, a Markdown one): taller ones fitted to it, their shape kept.
const PICTURE_MAX_H: i32 = 360;

/// A picture in a tool's card: at most as tall as `PICTURE_MAX_H` and as wide as the card, its shape kept (a wide or a
/// long one shrunk to fit, never off the card's side).
fn tool_picture(size: (i32, i32)) -> crate::fit_picture::FitPicture {
    let picture = crate::fit_picture::FitPicture::sized(size, PICTURE_MAX_H);
    picture.add_css_class("tool-picture");
    // (as far from the card's bottom as from its side, the card's padding less tall than wide; card_gap below its line
    // (and below a message, sent)
    let (side, bottom) = (crate::widgets::px("gap.card-h"), crate::widgets::px("gap.card-v"));
    picture.set_margin_top(card_gap());
    picture.set_margin_bottom(side - bottom);
    picture
}

/// How far below a card's line of buttons what's under it starts (what it opens, an ask, its pictures): a card's
/// side's worth, the same for every part.
fn card_gap() -> i32 {
    crate::widgets::px("gap.card-h")
}

/// What a card's button opened, card_gap under its line.
fn under_line(widget: gtk::Widget) -> gtk::Widget {
    widget.set_margin_top(card_gap());
    widget
}

/// What a call was given, as its kind reads best (toolcards.tool_input_view): an edit as its hunk, the lines it took out
/// on red then those it put in on green; several edits a hunk each under their count; a write its line count and what
/// it wrote; a command as it is; anything else its input as JSON.
fn input_view(tool: &ToolCall) -> gtk::Widget {
    use client_core::tool_view::InputView;
    let escape = |t: &str| gtk::glib::markup_escape_text(t).to_string();
    let note = |text: &str| gtk::Label::builder().label(text).xalign(0.0).css_classes(["sysnote"]).build();
    // (what's shown is client_core::tool_view's, as every head shows it; only the drawing's here)
    match client_core::tool_view::input_view(tool) {
        InputView::Diff { note: said, hunks } => {
            let view = column(6);
            if let Some(said) = said {
                view.append(&note(&said));
            }
            for hunk in &hunks {
                view.append(&diff_block(hunk));
            }
            view.upcast()
        }
        InputView::Write { note: said, text, lang } => {
            let view = column(6);
            view.append(&note(&said));
            view.append(&code_block(&lang, &text));
            view.upcast()
        }
        // (its list as a checklist: ☑ done, struck through; ◐ under way; ☐ to do)
        InputView::Todos(todos) => {
            let view = column(2);
            for t in &todos {
                let text = escape(&t.text);
                let done = t.state == client_core::tool_view::TodoState::Done;
                let markup = if done { format!("{}  <s>{text}</s>", t.state.mark()) } else { format!("{}  {text}", t.state.mark()) };
                view.append(&sel_label(&markup));
            }
            view.upcast()
        }
        // (the pattern as it's written, never read as markup or Markdown; the rest under it)
        InputView::Pattern { pattern, rest } => {
            let view = column(6);
            view.append(&code_block("", &pattern));
            if let Some(rest) = kv_grid(&rest) {
                view.append(&rest);
            }
            view.upcast()
        }
        // (a link only to the web: anything else as plain text, never one of the app's own)
        InputView::Fetch { url, web, prompt } => {
            let view = column(6);
            view.append(&sel_label(&if web { format!("<a href=\"{}\">{}</a>", escape(&url), escape(&url)) } else { escape(&url) }));
            if !prompt.is_empty() {
                view.append(&untrusted_markdown(&prompt));
            }
            view.upcast()
        }
        InputView::Prompt { prompt, rest } => {
            let view = column(6);
            view.append(&untrusted_markdown(&prompt));
            if let Some(rest) = kv_grid(&rest) {
                view.append(&rest);
            }
            view.upcast()
        }
        InputView::Questions(questions) => {
            let view = column(2);
            for q in &questions {
                view.append(&sel_label(&format!("<b>{}</b>", escape(&q.question))));
                for (label, desc) in &q.options {
                    let extra = if desc.is_empty() { String::new() } else { format!("  <span alpha='60%'>{}</span>", escape(desc)) };
                    view.append(&sel_label(&format!("  •  {}{extra}", escape(label))));
                }
                if let Some(answer) = &q.answer {
                    view.append(&sel_label(&format!("  →  {}", escape(answer))));
                }
            }
            view.upcast()
        }
        InputView::Shell { command, tools } => {
            let block = code_block("bash", &command);
            if tools.is_empty() {
                return block.upcast();
            }
            // (the MCP tools it runs as commands, BaudeInternal#688: under it, each once, as the chat names a tool)
            let view = column(6);
            view.append(&block);
            let calls = gtk::FlowBox::builder()
                .selection_mode(gtk::SelectionMode::None)
                .column_spacing(4)
                .row_spacing(4)
                .max_children_per_line(64)
                .css_classes(["shell-calls"])
                .build();
            calls.append(&gtk::Label::builder().label(say("tool_calls.shell_calls", &[])).css_classes(["dim-label"]).build());
            for t in &tools {
                let chip = gtk::Label::builder().label(&t.label).tooltip_text(&t.name).css_classes(["shell-call"]).build();
                calls.append(&chip);
            }
            view.append(&calls);
            view.upcast()
        }
        // (anything else, an MCP tool's say: its arguments as a table, names in words, not JSON)
        InputView::Table(rows) => kv_grid(&rows).map_or_else(|| code_block("json", &tool.body).upcast(), |g| g.upcast()),
        InputView::Json(json) => code_block("json", &json).upcast(),
    }
}

/// A call's arguments as a table (toolcards._kv_rows, client_core::tool_view::kv_rows): each name in words, dim, on
/// the left; its value on the right (a block of its own where it's long). None if there's nothing to show.
fn kv_grid(rows: &[client_core::tool_view::KvRow]) -> Option<gtk::Grid> {
    if rows.is_empty() {
        return None;
    }
    let grid = gtk::Grid::builder().column_spacing(12).row_spacing(4).build();
    for (n, row) in rows.iter().enumerate() {
        let key = gtk::Label::builder().label(&row.key).xalign(1.0).yalign(0.0).css_classes(["dim-label"]).build();
        let value: gtk::Widget = if row.block {
            code_block("", &row.value).upcast()
        } else {
            let l = paragraph(&row.value);
            l.set_xalign(0.0);
            if row.mono {
                l.add_css_class("mono");
            }
            l.upcast()
        };
        value.set_hexpand(true);
        grid.attach(&key, 0, n as i32, 1, 1);
        grid.attach(&value, 1, n as i32, 1, 1);
    }
    Some(grid)
}

/// A Read's output coloured as its file's code, its "   12→" line numbers a dim gutter (toolcards' Read output):
/// coloured without them, so a heading, a #! or an indent still starts its line.
fn read_colours(block: &gtk::Overlay, text: &str, lang: &str) {
    let Some(label) = block
        .child()
        .and_downcast::<gtk::ScrolledWindow>()
        .and_then(|s| s.child())
        .and_then(|c| c.clone().downcast::<gtk::Label>().ok().or_else(|| c.first_child().and_downcast::<gtk::Label>()))
    else {
        return;
    };
    let text = label.text().to_string();
    let _ = &text;
    // (each line's number's end in the text, and its code joined without numbers, with where each line's code began)
    let mut gutters = Vec::new();
    let mut code = String::new();
    let mut starts = Vec::new();
    let mut at = 0;
    for line in text.split_inclusive('\n') {
        let cut = line.find('→').map(|i| i + '→'.len_utf8()).filter(|&i| line[..i - '→'.len_utf8()].trim().chars().all(|c| c.is_ascii_digit()));
        let cut = cut.unwrap_or(0);
        gutters.push((at, at + cut));
        starts.push((code.len(), at + cut));
        code.push_str(&line[cut..]);
        at += line.len();
    }
    if text.len() > 100_000 || lang.is_empty() && gutters.iter().all(|(a, b)| a == b) {
        return;
    }
    let attrs = pango::AttrList::new();
    let dim = label.color();
    for (a, b) in &gutters {
        if b > a {
            let mut grey = pango::AttrInt::new_foreground_alpha((0.45 * 65535.0) as u16);
            grey.set_start_index(*a as u32);
            grey.set_end_index(*b as u32);
            attrs.insert(grey);
        }
    }
    let _ = dim;
    if !lang.is_empty() {
        let dark = adw::StyleManager::default().is_dark();
        // (a span of the joined code back to the text: by the line it's in)
        let to_text = |i: usize| {
            let k = starts.partition_point(|(c, _)| *c <= i).saturating_sub(1);
            starts[k].1 + (i - starts[k].0)
        };
        for (start, end, [r, g, bl]) in client_core::side_panel::code::spans(&code, lang, dark) {
            let mut attr = pango::AttrColor::new_foreground(u16::from(r) * 257, u16::from(g) * 257, u16::from(bl) * 257);
            attr.set_start_index(to_text(start) as u32);
            attr.set_end_index(to_text(end.max(start + 1) - 1) as u32 + 1);
            attrs.insert(attr);
        }
    }
    label.set_attributes(Some(&attrs));
}

/// What a call gave back, as its kind reads best (client_core::tool_view::output_view): a Read's file coloured by its
/// name's language; a subagent's report and a web search's prose as Markdown; anything else as it is.
fn output_view(tool: &ToolCall, text: &str) -> gtk::Widget {
    use client_core::tool_view::OutputView;
    match client_core::tool_view::output_view(tool) {
        OutputView::Read { lang } => {
            let block = code_block("", text);
            read_colours(&block, text, &lang);
            block.upcast()
        }
        OutputView::Markdown => untrusted_markdown(text).upcast(),
        OutputView::Plain => code_block("", text).upcast(),
    }
}

/// An edit's hunk (markdownview.diff_block): the lines it replaced on red, then those it put in on green; Copy copies
/// what it put in.
fn diff_block(hunk: &client_core::tool_view::Hunk) -> gtk::Overlay {
    let escape = |t: &str| gtk::glib::markup_escape_text(t).to_string();
    let mut markup = String::new();
    // (the diff.*-line tints, light or dark: .diff-del / .diff-add's, red and green as the theme has them)
    let tint = |path: &str, fallback: [u8; 4]| {
        let [r, g, b, a] = crate::widgets::token_color(path).unwrap_or(fallback);
        (format!("#{r:02x}{g:02x}{b:02x}"), (u32::from(a) * 100 / 255).max(1))
    };
    let (removed, added) = (tint("diff.removed-line", [0xc3, 0, 0, 41]), tint("diff.added-line", [0, 0x7c, 0x3d, 46]));
    let mut line = |sign: char, text: &str, (color, alpha): &(String, u32)| {
        if !markup.is_empty() {
            markup.push('\n');
        }
        let _ = write!(markup, "<span background=\"{color}\" bgalpha=\"{alpha}%\">{sign} {}</span>", escape(text));
    };
    for l in &hunk.old {
        line('−', l, &removed);
    }
    for l in &hunk.new {
        line('+', l, &added);
    }
    if hunk.more > 0 {
        markup.push('\n');
        markup.push_str(&escape(&say("tool_calls.more_lines", &[("n", (hunk.more as i64).into())])));
    }
    let block = code_block("", &hunk.put_in());
    if let Some(label) = block
        .child()
        .and_downcast::<gtk::ScrolledWindow>()
        .and_then(|s| s.child())
        .and_then(|c| c.clone().downcast::<gtk::Label>().ok().or_else(|| c.first_child().and_downcast::<gtk::Label>()))
    {
        label.set_markup(&markup);
    }
    block.add_css_class("diff-block");
    block
}

/// A run of tool calls folded into one line (toolcards.ToolGroup): "› 5 tool calls, 1 failed", a spinner after it
/// while one runs; opened, the calls' cards under it. Open by itself where a call has a picture (the point of it).
fn tool_group(run: &client_core::history::ToolRun, disclosed: &Disclosed) -> gtk::Grid {
    let tools = run.to_vec();
    let tools = &tools[..];
    let group = gtk::Grid::new();
    group.add_css_class("tool-group");
    let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    group.attach(&line, 0, 0, 1, 1);
    let key = (client_core::tool_view::run_key(run), false);
    // (a call in it waiting on the person's say: open, so its ask's in sight)
    if tools.iter().any(|t| ask_for(t).is_some()) {
        disclosed.borrow_mut().insert(key.clone());
    }
    // (opened by itself once, the first time it has a picture: closed after, it stays closed)
    if tools.iter().any(|t| !t.images.is_empty()) && disclosed.borrow_mut().insert((key.0.clone(), true)) {
        disclosed.borrow_mut().insert(key.clone());
    }
    let cards: Vec<ToolCall> = tools.to_vec();
    let held = disclosed.clone();
    group_disclosure(&line, &group, 1, &client_core::history::run_line(run), key, disclosed, move || {
        let items = column(4);
        items.set_margin_top(4);
        for tool in &cards {
            items.append(&tool_card(tool, &held));
        }
        items.upcast()
    });
    if tools.iter().any(|t| t.running()) {
        line.append(&gtk::Spinner::builder().spinning(true).width_request(16).height_request(16).valign(gtk::Align::Center).build());
    }
    group
}

/// A toggle button in a card's line (widgets.Disclosure, button=True) opening child in the grid's row under it. The
/// child's built the first time it's opened, and open state is remembered across `gtk::ListView` recycling.
fn disclosure(
    toggles: &gtk::Box,
    grid: &gtk::Grid,
    row: i32,
    word: &str,
    key: (String, bool),
    disclosed: &Disclosed,
    child: impl FnOnce() -> gtk::Widget + 'static,
) {
    let text = gtk::Label::builder().label(word).xalign(0.5).build();
    let button = gtk::ToggleButton::builder()
        .child(&text)
        .valign(gtk::Align::Center)
        .focus_on_click(false)
        .build();
    button.add_css_class("tool-toggle");
    toggles.append(&button);
    reveals(&button, grid, row, key, disclosed, child);
}

/// A run's line (ToolGroup's Disclosure): its arrow, › closed and ⌄ open, then what it says; the whole line clicks.
fn group_disclosure(
    line: &gtk::Box,
    grid: &gtk::Grid,
    row: i32,
    word: &str,
    key: (String, bool),
    disclosed: &Disclosed,
    child: impl FnOnce() -> gtk::Widget + 'static,
) {
    let inner = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let arrow = gtk::Image::from_icon_name("pan-end-symbolic");
    inner.append(&arrow);
    inner.append(&gtk::Label::builder().label(word).xalign(0.0).build());
    let button = gtk::ToggleButton::builder().child(&inner).focus_on_click(false).css_classes(["flat", "group-toggle"]).build();
    line.append(&button);
    let point = move |button: &gtk::ToggleButton| {
        arrow.set_icon_name(Some(if button.is_active() { "pan-down-symbolic" } else { "pan-end-symbolic" }))
    };
    button.connect_toggled(point.clone());
    reveals(&button, grid, row, key, disclosed, child);
    point(&button);
}

/// button opens child in grid's row under it (built the first time it's opened), its open state kept in disclosed by
/// key across gtk::ListView recycling.
fn reveals(
    button: &gtk::ToggleButton,
    grid: &gtk::Grid,
    row: i32,
    key: (String, bool),
    disclosed: &Disclosed,
    child: impl FnOnce() -> gtk::Widget + 'static,
) {
    let was_open = disclosed.borrow().contains(&key);
    button.set_active(was_open);
    let reveal = gtk::Revealer::builder().reveal_child(was_open).build();
    grid.attach(&reveal, 0, row, 1, 1);
    let child = std::cell::Cell::new(Some(child));
    if was_open && let Some(build) = child.take() {
        reveal.set_child(Some(&under_line(build())));
    }
    let disclosed = Rc::clone(disclosed);
    button.connect_toggled(move |button| {
        let on = button.is_active();
        if on {
            disclosed.borrow_mut().insert(key.clone());
            if let Some(build) = child.take() {
                reveal.set_child(Some(&under_line(build())));
            }
        } else {
            disclosed.borrow_mut().remove(&key);
        }
        reveal.set_reveal_child(on);
    });
}

/// Find's shading in a block's widgets (chatfind.ChatFind.shade): each label's occurrences of query, any case, on a
/// light accent; the current one (current: its nth in the block) stronger. An empty query takes the shading off.
pub(crate) fn shade(widget: &gtk::Widget, query: &str, current: Option<usize>) {
    let mut nth = 0;
    let mut labels = Vec::new();
    let mut stack = vec![widget.clone()];
    while let Some(w) = stack.pop() {
        if let Some(label) = w.downcast_ref::<gtk::Label>() {
            labels.push(label.clone());
        }
        let mut child = w.last_child();
        while let Some(c) = child {
            child = c.prev_sibling();
            stack.push(c);
        }
    }
    for label in labels {
        let found = client_core::find::occurrences(&label.text(), query);
        if found.is_empty() {
            if label.attributes().is_some() && label.widget_name() == "found" {
                label.set_attributes(None);
                label.set_widget_name("");
            }
            continue;
        }
        let attrs = gtk::pango::AttrList::new();
        // (the found.* tints, light or dark: chatfind.find_tints)
        let tint = |path: &str, fallback: [u8; 4]| crate::widgets::token_color(path).unwrap_or(fallback);
        let (lit, current_tint) = (tint("found.match", [0xff, 0xc8, 0x00, 89]), tint("found.current", [0xff, 0x96, 0x00, 179]));
        for (start, end) in found {
            let strong = current == Some(nth);
            nth += 1;
            let [r, g, b, a] = if strong { current_tint } else { lit };
            let mut bg = gtk::pango::AttrColor::new_background(u16::from(r) * 257, u16::from(g) * 257, u16::from(b) * 257);
            bg.set_start_index(start as u32);
            bg.set_end_index(end as u32);
            attrs.insert(bg);
            let mut alpha = gtk::pango::AttrInt::new_background_alpha(u16::from(a) * 257);
            alpha.set_start_index(start as u32);
            alpha.set_end_index(end as u32);
            attrs.insert(alpha);
        }
        label.set_attributes(Some(&attrs));
        label.set_widget_name("found");
    }
}

/// buttons beside bubble in line, faded in (150 ms: UserTurn.FADE_MS) as the pointer comes onto line and out as it
/// leaves, when on() says they may be; level with the bubble's last line, its middle on the line's (the bubble's
/// padding at its foot, half a line up, less half a button), as chatparts.UserTurn and QueuedTurn do, again each time
/// they're shown (the text size may have changed). A sent message's ⟳ and a queued one's ✕ ↑ ⟳ alike.
fn fade_beside(line: &gtk::Box, buttons: &gtk::Box, bubble: &gtk::Widget, on: impl Fn() -> bool + 'static) {
    use adw::prelude::AnimationExt;
    buttons.set_opacity(0.0);
    buttons.set_can_target(false);
    let fade = adw::TimedAnimation::new(buttons, 0.0, 1.0, 150, adw::PropertyAnimationTarget::new(buttons, "opacity"));
    fade.set_easing(adw::Easing::EaseOutQuad);
    let level = {
        let (buttons, bubble) = (buttons.clone(), bubble.clone());
        move || {
            let metrics = bubble.pango_context().metrics(None, None);
            let height = match metrics.height() {
                0 => metrics.ascent() + metrics.descent(),
                h => h,
            };
            let line = f64::from(height) / f64::from(gtk::pango::SCALE);
            const BUTTON: f64 = 24.0; // (.revert-turn's min-height)
            let pad = f64::from(px("gap.bubble-v"));
            buttons.set_margin_bottom((pad + line / 2.0 - BUTTON / 2.0).round().max(0.0) as i32);
        }
    };
    level();
    let show = {
        let buttons = buttons.clone();
        move |shown: bool| {
            let shown = shown && on();
            if shown {
                level();
            }
            buttons.set_can_target(shown);
            fade.set_value_from(buttons.opacity());
            fade.set_value_to(if shown { 1.0 } else { 0.0 });
            fade.play();
        }
    };
    let show = Rc::new(show);
    let hover = gtk::EventControllerMotion::new();
    let enter = Rc::clone(&show);
    hover.connect_enter(move |_, _, _| enter(true));
    hover.connect_leave(move |_| show(false));
    line.add_controller(hover);
}

/// A message queued while the agent's at a turn (chatparts.QueuedTurn): grey, at the right as yours are, in the
/// chat's column under the conversation; with the pointer on it ✕ (dropped), ↑ (sent now: the turn interrupted, it and
/// those before it sent together) and ⟳ (put back in the box to edit) fade in beside it, as a sent message's revert
/// does. full: the chat's column full width.
pub fn queued_turn(
    text: &str,
    full: bool,
    asleep: bool,
    on_drop: impl Fn() + 'static,
    on_send: impl Fn() + 'static,
    on_edit: impl Fn() + 'static,
) -> gtk::Widget {
    let bubble = markdown(text);
    bubble.set_hexpand(false);
    bubble.add_css_class("user-bubble");
    bubble.add_css_class("queued-bubble");
    let buttons = gtk::Box::builder()
        .spacing(2)
        .hexpand(true)
        .halign(gtk::Align::End)
        .valign(gtk::Align::End)
        .build();
    let button = |child: &gtk::Widget, tip: &str, act: Box<dyn Fn()>| {
        let b = gtk::Button::builder()
            .child(child)
            .tooltip_text(tip)
            .css_classes(["flat", "circular", "revert-turn"])
            .build();
        b.connect_clicked(move |_| act());
        buttons.append(&b);
    };
    let icon = |name: &str| gtk::Image::builder().icon_name(name).pixel_size(12).build().upcast::<gtk::Widget>();
    let arrow = gtk::Label::builder().label("↑").css_classes(["queue-arrow"]).build().upcast::<gtk::Widget>();
    button(&icon("window-close-symbolic"), &client_core::copy::say("chat_turns.queued_delete", &[]), Box::new(on_drop));
    button(&arrow, &client_core::copy::say("chat_turns.queued_send_now", &[]), Box::new(on_send));
    button(&icon("view-refresh-symbolic"), &client_core::copy::say("chat_turns.queued_edit", &[]), Box::new(on_edit));
    let line = gtk::Box::builder().spacing(6).hexpand(true).build();
    line.append(&buttons);
    // (held for its subscription, disabled or used up: a muted zzz beside it, as an offline chat's cloud)
    if asleep {
        let zzz = gtk::Image::builder().icon_name("baude-sleeping-symbolic").valign(gtk::Align::End).css_classes(["dim-label"]).build();
        zzz.set_margin_bottom(px("gap.bubble-v"));
        zzz.set_tooltip_text(Some(&client_core::copy::say("chat_turns.queued_asleep", &[])));
        line.append(&zzz);
    }
    line.append(&bubble);
    fade_beside(&line, &buttons, bubble.upcast_ref(), || true);
    let slot = gtk::Box::builder()
        .orientation(gtk::Orientation::Vertical)
        .margin_start(px("gap.chat-h"))
        .margin_end(px("gap.chat-h"))
        .margin_top(5)
        .margin_bottom(5)
        .build();
    slot.append(&line);
    let (most, tighten) = clamp_sizes(full);
    adw::Clamp::builder()
        .child(&slot)
        .maximum_size(most)
        .tightening_threshold(tighten)
        .build()
        .upcast()
}


/// A mesh call's 16px mark (widgets._status_icon): a spinner while it runs, a stop sign dimmed for one cut short,
/// ✗ red for a failed one, ✓ green for one done.
fn mesh_mark(mark: client_core::mesh_card::Mark) -> gtk::Widget {
    use client_core::mesh_card::Mark;
    let icon = |name: &str, class: &str| -> gtk::Widget {
        gtk::Image::builder().icon_name(name).pixel_size(16).valign(gtk::Align::Center).css_classes([class]).build().upcast()
    };
    match mark {
        Mark::Running => gtk::Spinner::builder().spinning(true).width_request(16).height_request(16).valign(gtk::Align::Center).build().upcast(),
        Mark::Interrupted => icon("process-stop-symbolic", "dim-label"),
        Mark::Error => icon("window-close-symbolic", "error"),
        Mark::Done => icon("object-select-symbolic", "success"),
    }
}

/// A call of the mesh's tools that starts a session on a host or messages a chat there (windowremote.MeshCard), else
/// None. A start: a line as a subagent's row is, [mark] its title over its host and model and what became of it, its
/// Prompt toggle, ›, the whole line opening that chat as the sidebar does; under the card, once it's come, what the
/// chat said back. A message: drawn as the chat it went to draws it, the same grey bubble, "to <chat> on <host>" at
/// its top, at the left where this chat's agent's words are.
fn mesh_card(tool: &ToolCall, disclosed: &Disclosed) -> Option<gtk::Box> {
    client_core::mesh_card::kind(&tool.name)?;
    let line = mesh_line(tool)?;
    let card = column(0);
    card.add_css_class("mesh-card");
    fill_mesh_card(&card, tool, disclosed, &line);
    MESH_CARDS.with_borrow_mut(|cards| {
        cards.retain(|(c, ..)| c.upgrade().is_some());
        cards.push((card.downgrade(), tool.clone(), disclosed.clone(), line));
    });
    Some(card)
}

thread_local! {
    /// The mesh calls' cards drawn, what they're of and what they last said: drawn again as the chats they started or
    /// messaged change (their state, title) without their call changing (MeshCard.refresh_header).
    static MESH_CARDS: RefCell<Vec<(gtk::glib::WeakRef<gtk::Box>, ToolCall, Disclosed, client_core::mesh_card::Line)>> = RefCell::default();
}

/// A mesh call's line as things are now (the hosts' listings read).
fn mesh_line(tool: &ToolCall) -> Option<client_core::mesh_card::Line> {
    let shell = crate::app::active_shell();
    let me = shell.as_ref().and_then(|s| s.view.borrow().selected_chat.as_ref().map(|c| c.id.clone()));
    match &shell {
        Some(shell) => shell.network.read(|app| client_core::mesh_card::line(tool, me.as_deref(), app)),
        None => client_core::mesh_card::line(tool, me.as_deref(), &client_core::state::AppState::default()),
    }
}

/// The mesh calls' cards drawn again where what they say has changed (the hosts' listings did): as they change.
pub fn refresh_mesh_cards() {
    let stale: Vec<_> = MESH_CARDS.with_borrow_mut(|cards| {
        cards.retain(|(c, ..)| c.upgrade().is_some());
        cards
            .iter_mut()
            .filter_map(|(card, tool, disclosed, last)| {
                let now = mesh_line(tool)?;
                (now != *last).then(|| {
                    *last = now.clone();
                    (card.upgrade(), tool.clone(), disclosed.clone(), now)
                })
            })
            .collect()
    });
    for (card, tool, disclosed, line) in stale {
        let Some(card) = card else { continue };
        while let Some(child) = card.first_child() {
            card.remove(&child);
        }
        card.remove_css_class("error");
        fill_mesh_card(&card, &tool, &disclosed, &line);
    }
}

/// The picture by a message from or to a Bot (pre-Sayonara's AgentBubble face): an 18 px round one, its picture (its
/// initials till it has one), in the left bar's frame with its inset shade. Only a Bot has one (owner, 2026-12-14:
/// "only Bots get icons"): none for another chat, or without a name. bot: the sender says it's a Bot.
fn sender_face(name: Option<&str>, chat: Option<&client_core::state::HostItem>, bot: bool) -> Option<gtk::Overlay> {
    let name = name.map(str::trim).filter(|n| !n.is_empty())?;
    let listed_bot = chat.is_some_and(|chat| {
        crate::app::active_shell().is_some_and(|shell| {
            shell.network.read(|app| app.session(chat).is_some_and(|s| s.bot.as_ref().is_some_and(Option::is_some)))
        })
    });
    if !bot && !listed_bot {
        return None;
    }
    let face = adw::Avatar::builder().size(18).show_initials(true).text(name).build();
    let frame = gtk::Overlay::builder()
        .child(&face)
        .valign(gtk::Align::Center)
        .overflow(gtk::Overflow::Hidden)
        .css_classes(["picture-frame"])
        .build();
    frame.add_overlay(&gtk::Box::builder().can_target(false).css_classes(["picture-shade"]).build());
    if let (Some(shell), Some(chat)) = (crate::app::active_shell(), chat) {
        let stamp = shell.network.read(|app| {
            app.session(chat).and_then(|s| s.bot.clone().flatten()).and_then(|b| b.picture.flatten()).map(|p| p.to_string())
        });
        if let Some(stamp) = stamp {
            shell.sidebar.load_bot_picture(&shell, &chat.host, &chat.id, &stamp, &face);
        }
    }
    Some(frame)
}

/// What a mesh call's card shows of line, put in card (emptied).
fn fill_mesh_card(card: &gtk::Box, tool: &ToolCall, disclosed: &Disclosed, line: &client_core::mesh_card::Line) {
    use client_core::mesh_card::{Kind, Mark};
    let shell = crate::app::active_shell();
    let line = line.clone();
    let open = {
        let (item, title, host, weak) = (line.open.clone(), line.title.clone(), line.host.clone(), shell.as_ref().map(Rc::downgrade));
        let has_chat = line.tip.is_some();
        Rc::new(move |from: &gtk::Widget| {
            // (the window the card's in, not another)
            let Some(shell) = crate::app::shell_for(from).or_else(|| weak.as_ref().and_then(std::rc::Weak::upgrade)) else { return };
            match &item {
                Some(item) => shell.open(item.clone()),
                None if has_chat => {
                    let tip = match &host {
                        Some(h) => say("mesh_card.not_listed_on", &[("host", h.as_str().into())]),
                        None => say("mesh_card.not_listed", &[]),
                    };
                    crate::dialogs::toast(from, &format!("{title}: {tip}"));
                }
                None => {}
            }
        })
    };
    if line.kind == Kind::Message {
        // (the bubble: who it went to at its top, a link to that chat; its words cut CUT px down, Show more under them)
        const CUT: i32 = 160;
        let bubble = gtk::Box::builder()
            .orientation(gtk::Orientation::Vertical)
            .spacing(6)
            .halign(gtk::Align::Start)
            .css_classes(["user-bubble", "sender-bubble", "agent-bubble"])
            .build();
        let esc = |t: &str| gtk::glib::markup_escape_text(t).to_string();
        let to = say("senders.to_who", &[("who", format!("<a href=\"chat\">{}</a>", esc(&line.title)).into())]);
        let mut who = vec![match &line.host {
            Some(h) => say("senders.on", &[("who", to.into()), ("where", esc(h).into())]),
            None => to,
        }];
        let lead = line.host.iter().count();
        who.extend(line.sub.split(" · ").skip(lead).filter(|b| !b.is_empty()).map(esc));
        if line.failure.is_some() {
            who.push(esc(&say("senders.not_sent", &[])));
        } else if tool.running() {
            // (the message tool's own wait argument: free form, read as a bool)
            let waits = tool.input.get("wait").and_then(serde_json::Value::as_bool) != Some(false);
            who.push(esc(&say(if waits { "senders.waiting_answer" } else { "senders.sending" }, &[])));
        }
        let head = gtk::Label::builder().xalign(0.0).wrap(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["sender-from"]).build();
        head.set_markup(&who.join(" · "));
        let o = open.clone();
        head.connect_activate_link(move |label, _| {
            o(label.upcast_ref());
            gtk::glib::Propagation::Stop
        });
        // (who it went to, its picture before: a Bot's, else its initials)
        let top = gtk::Box::builder().spacing(6).halign(gtk::Align::Start).build();
        if let Some(face) = sender_face(Some(line.title.as_str()), line.open.as_ref(), false) {
            top.append(&face);
        }
        top.append(&head);
        bubble.append(&top);
        let body = markdown(&line.said);
        let clip = gtk::ScrolledWindow::builder()
            .child(&body)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::External)
            .propagate_natural_height(true)
            .propagate_natural_width(true)
            .max_content_height(CUT)
            .build();
        bubble.append(&clip);
        let more = gtk::Button::builder().label(say("git.show_more", &[])).css_classes(["flat"]).halign(gtk::Align::Start).visible(false).build();
        // (Show more only where it's cut: its words taller than CUT, as they're laid out; or opened)
        let (m, c) = (more.downgrade(), clip.downgrade());
        clip.vadjustment().connect_changed(move |adj| {
            if let (Some(m), Some(c)) = (m.upgrade(), c.upgrade()) {
                m.set_visible(adj.upper() > f64::from(CUT) + 1.0 || c.max_content_height() > CUT);
            }
        });
        let c = clip.downgrade();
        more.connect_clicked(move |button| {
            let Some(clip) = c.upgrade() else { return };
            let open = clip.max_content_height() <= CUT;
            clip.set_max_content_height(if open { i32::MAX } else { CUT });
            button.set_label(&say(if open { "inbox.show_less" } else { "git.show_more" }, &[]));
        });
        bubble.append(&more);
        card.append(&bubble);
        if let Some(why) = &line.failure {
            card.append(&gtk::Label::builder().label(why).xalign(0.0).wrap(true).selectable(true).wrap_mode(gtk::pango::WrapMode::WordChar).css_classes(["error", "caption"]).margin_start(4).build());
        }
        mesh_answer(card, &line);
        return;
    }
    if line.mark == Mark::Error {
        card.add_css_class("error");
    }
    let frame = column(0);
    frame.add_css_class("tool-card");
    let head = gtk::Box::builder().spacing(10).css_classes(["mesh-head"]).build();
    head.append(&mesh_mark(line.mark));
    let texts = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).valign(gtk::Align::Center).build();
    let title = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).build();
    title.set_markup(&format!("<b>{}</b>", gtk::glib::markup_escape_text(&line.title)));
    texts.append(&title);
    let sub = gtk::Label::builder().xalign(0.0).ellipsize(gtk::pango::EllipsizeMode::End).label(&line.sub).css_classes(["dim-label", "caption"]).build();
    sub.set_tooltip_text(line.slug.as_deref());
    sub.set_visible(!line.sub.is_empty());
    texts.append(&sub);
    head.append(&texts);
    let toggles = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    toggles.set_valign(gtk::Align::Center);
    head.append(&toggles);
    let chevron = gtk::Image::builder().icon_name("go-next-symbolic").css_classes(["soft-icon"]).visible(line.tip.is_some()).build();
    head.append(&chevron);
    if line.tip.is_some() {
        head.add_css_class("openable");
        head.set_cursor_from_name(Some("pointer"));
        head.set_tooltip_text(line.tip.as_deref());
        let click = gtk::GestureClick::builder().button(gtk::gdk::BUTTON_PRIMARY).build();
        let o = open.clone();
        click.connect_released(move |g, _, x, y| {
            if let Some(w) = g.widget()
                && w.contains(x, y)
            {
                o(&w);
            }
        });
        head.add_controller(click);
    }
    frame.append(&head);
    let grid = gtk::Grid::builder().margin_start(10).margin_end(10).column_homogeneous(true).build();
    frame.append(&grid);
    card.append(&frame);
    let shown = tool.clone();
    disclosure(&toggles, &grid, 1, &say("common.prompt", &[]), (tool.id.clone(), false), disclosed, move || {
        let view = input_view(&shown);
        view.set_margin_bottom(8);
        view
    });
    // (a reply it couldn't read as one, or a refusal: under Output / Error, as the tool said it)
    let read = tool.output.as_deref().is_some_and(|t| !tool.failed && serde_json::from_str::<client_core::mesh_card::Reply>(t).is_ok());
    if let Some(text) = tool.output.clone().filter(|_| !read) {
        let word = say(if tool.failed { "meta.error" } else { "meta.output" }, &[]);
        let tool = tool.clone();
        disclosure(&toggles, &grid, 2, &word, (tool.id.clone(), true), disclosed, move || {
            let view = output_view(&tool, &text);
            view.set_margin_bottom(8);
            view
        });
    }
    mesh_answer(card, &line);
}

/// What the chat said back, under the card, once it's come ("What it had said so far" over a partial one).
fn mesh_answer(card: &gtk::Box, line: &client_core::mesh_card::Line) {
    if let Some((said, whole)) = &line.answer {
        let answer = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).margin_top(6).css_classes(["mesh-answer"]).build();
        if !whole {
            answer.append(&sel_label(&format!("<span alpha='60%'>{}</span>", gtk::glib::markup_escape_text(&say("mesh_card.said_so_far", &[])))));
        }
        answer.append(&untrusted_markdown(said));
        card.append(&answer);
    }
}
