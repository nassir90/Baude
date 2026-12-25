//! A selection across the chat's text (GTK's chat_select.rs): a drag from one paragraph into
//! another shades all it passes, in reading order (the first from where it began, those between whole, the last up to
//! the pointer); ⌘C / Ctrl+C copies it, a blank line between paragraphs; ⌘A / Ctrl+A takes the whole chat; a click or
//! Esc lets it go; Shift+click carries it on to there. Its ends are kept as (block, place in it), the block itself
//! (older pages coming in move every block's place in the list), so it stays on the text as the chat scrolls; each frame they're given to gpui-kit's shared selection as window points, and every
//! Markdown view of the chat shades its part of it (text::set_shared_selection).

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use client_core::history::ChatBlock;
use gpui_kit::inner_scroll::Aside;
use gpui::{
    ClipboardItem, Context, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Window, point, px,
};

use super::Shell;

/// Which conversation a selection is in: the chat's, or Meta's (its page shown in the chat's place).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SelPane {
    Chat,
    Meta,
}

/// How far the pointer goes, pressed, before it's a drag (a click's a click: a link opened, the selection let go).
const DRAG: f32 = 3.;
/// A drag this near the chat's top or bottom, or past it, scrolls it (chat_select.rs's EDGE, GTK's), this fast for
/// each pixel past (a tick each 16 ms).
const EDGE: f32 = 28.;
const SPEED: f32 = 0.5;
/// Past any block's end: the last block's last letter taken (⌘A).
const FAR: f32 = 1.0e7;

/// A block of the chat: where it was in the list, and what it says (the history rebuilds its blocks, and older pages
/// coming in move every one's place: it's looked for by what it says, nearest where it was).
type Block = (usize, u64);

/// Whether any of a block is in the chat's view (one below it keeps the bounds it was last measured at).
fn in_sight(block: &gpui::Bounds<Pixels>, view: &gpui::Bounds<Pixels>) -> bool {
    block.bottom() > view.top() && block.top() < view.bottom()
}

/// An end of a selection: its block, its place in that, and what it's moved by since in a box of code scrolled sideways.
#[derive(Clone)]
struct End {
    block: Block,
    place: Point<Pixels>,
    aside: Aside,
}

impl End {
    fn place(&self) -> Point<Pixels> {
        point(self.place.x + self.aside.moved(), self.place.y)
    }
}

/// What a block says, as a number.
fn key(block: &ChatBlock) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    std::mem::discriminant(block).hash(&mut h);
    match block {
        // (its first words: a reply that's still coming keeps them as it grows)
        ChatBlock::User(t) | ChatBlock::Reply(t) | ChatBlock::Thinking(t) | ChatBlock::ApiError(t) => {
            t.chars().take(80).collect::<String>().hash(&mut h)
        }
        ChatBlock::Tool(t) => t.id.hash(&mut h),
        ChatBlock::Tools(run) => run.calls().next().map(|c| c.id.clone()).hash(&mut h),
        ChatBlock::Fold { title, text } => (title, text).hash(&mut h),
        ChatBlock::TaskNote(n) => (&n.what, &n.desc).hash(&mut h),
        ChatBlock::Note(n) => n.text.hash(&mut h),
        // (by their sizes and first bytes: two messages' pictures told apart)
        ChatBlock::Pictures(images) => {
            for image in images {
                (image.data.len(), &image.data[..image.data.len().min(64)]).hash(&mut h);
            }
        }
        _ => {}
    }
    h.finish()
}

/// What an end of the selection took of the block it's in, as last drawn, for the copy once that's out of sight.
struct KeptEnd {
    block: Arc<ChatBlock>,
    part: Part,
    pieces: Vec<(String, bool)>,
}

/// Which of its block an end takes: from its place down (after), or up to it; between the two, if both are in it.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    After(Point<Pixels>),
    Before(Point<Pixels>),
    Between(Point<Pixels>, Point<Pixels>),
}

/// The parts the ends of a selection take, the anchor's and the head's.
fn parts_taken(a: (usize, Point<Pixels>), b: (usize, Point<Pixels>)) -> [Part; 2] {
    match a.0.cmp(&b.0) {
        std::cmp::Ordering::Less => [Part::After(a.1), Part::Before(b.1)],
        std::cmp::Ordering::Greater => [Part::Before(a.1), Part::After(b.1)],
        std::cmp::Ordering::Equal => [Part::Between(a.1, b.1); 2],
    }
}

/// The selection: where it began and where it's carried to, each (block, its place in it); pressed and moved; or
/// the whole chat (⌘A), as long as it grows.
#[derive(Clone)]
pub(super) struct ChatSel {
    pane: SelPane,
    /// The chat it's in (another opened: it's gone).
    chat: Option<client_core::state::HostItem>,
    anchor: End,
    head: End,
    pressed: bool,
    moved: bool,
    all: bool,
    down_at: Point<Pixels>,
    /// Scrolling the chat while it's dragged near or past its edge (edge_scroll's tick).
    ticking: bool,
    /// What its two ends took of their blocks, the anchor's and the head's (keep_sel_ends).
    kept: Rc<RefCell<[Option<KeptEnd>; 2]>>,
}

impl ChatSel {
    /// Dragged, or all of it: not only a press that may yet be one.
    pub(super) fn selects(&self) -> bool {
        self.moved
    }
}

impl Shell {
    /// The conversation shown now: Meta's while its page is in the chat's place, else the chat's.
    pub(super) fn pane(&self) -> SelPane {
        if self.aside == Some(super::Aside::Meta) { SelPane::Meta } else { SelPane::Chat }
    }

    pub(super) fn pane_list(&self) -> &gpui::ListState {
        match self.pane() {
            SelPane::Meta => self.meta.list(),
            SelPane::Chat => &self.list,
        }
    }

    pub(super) fn pane_blocks(&self) -> &[std::sync::Arc<ChatBlock>] {
        match self.pane() {
            SelPane::Meta => &self.meta.blocks,
            SelPane::Chat => &self.shown,
        }
    }

    /// The chat a selection's of: Meta's own, or the open chat (the active well's).
    fn pane_chat(&self) -> Option<client_core::state::HostItem> {
        match self.pane() {
            SelPane::Meta => self.meta.chat(),
            SelPane::Chat => self.view.selected_chat.clone(),
        }
    }

    /// The selection given to the window's text views to shade, kept to its pane's columns (a conversation beside it,
    /// split in, not shaded by it).
    pub(super) fn share_selection(&self, window: &Window) {
        // (a well drawn with its state swapped in: the active one's selection is the window's, left as it is)
        if self.drawing_inactive {
            return;
        }
        let id = window.window_handle().window_id();
        let points = self.chat_sel_points().filter(|_| self.sel_window() == id);
        let view = self.pane_list().viewport_bounds();
        gpui_kit::text::set_shared_lane(id, points.is_some().then(|| (view.left(), view.right())));
        gpui_kit::text::set_shared_view(id, points.is_some().then(|| (view.top(), view.bottom())));
        match self.pane() {
            SelPane::Chat => gpui_kit::text::set_chat_selection(id, points),
            SelPane::Meta => gpui_kit::text::set_shared_selection(id, points),
        }
    }

    /// The window the selection's drawn in: the Baude window (Meta's page is always its), or the one the active chat's in.
    pub(super) fn sel_window(&self) -> gpui::WindowId {
        let frame = self.active_frame.filter(|_| self.pane() == SelPane::Chat);
        frame.map_or(self.window.window_id(), gpui::WindowId::from)
    }

    /// Painted over the conversation: what each end of the selection took of its block kept while the block's in sight.
    /// Once it's scrolled away its views aren't drawn, and where the end was in its text isn't known.
    pub(super) fn keep_sel_ends(&self, window: &Window) -> Option<impl gpui::IntoElement + use<>> {
        let id = window.window_handle().window_id();
        let sel = self.chat_sel.as_ref().filter(|s| !s.all && !self.drawing_inactive && self.sel_window() == id)?;
        let (a, b) = self.sel_span()?;
        let [at_a, at_b] = parts_taken(a, b);
        let ends = [(a.0, at_a), (b.0, at_b)].map(|(ix, part)| Some((ix, part, self.pane_blocks().get(ix)?.clone())));
        let (list, kept) = (self.pane_list().clone(), sel.kept.clone());
        let paint = move |_, (), _: &mut Window, _: &mut gpui::App| {
            let (view, drawn) = (list.viewport_bounds(), gpui_kit::text::shared_block_pieces(id));
            for (kept, end) in kept.borrow_mut().iter_mut().zip(ends) {
                let Some((ix, part, block)) = end else { continue };
                if !list.bounds_for_item(ix).is_some_and(|b| in_sight(&b, &view)) {
                    continue;
                }
                let pieces: Vec<_> = drawn.iter().filter(|p| p.0 == ix).map(|(_, text, line)| (text.clone(), *line)).collect();
                // (only its edge in the view: not drawn yet, or no longer)
                if pieces.is_empty() && kept.as_ref().is_some_and(|k| k.part == part && k.block == block) {
                    continue;
                }
                *kept = Some(KeptEnd { block, part, pieces });
            }
        };
        Some(gpui::Styled::absolute(gpui::canvas(|_, _, _| (), paint)))
    }

    /// The block under pos and where in it, among those drawn; above them the first's start, below the last's end.
    fn block_at(&self, pos: Point<Pixels>) -> Option<(usize, Point<Pixels>)> {
        let first = self.pane_list().logical_scroll_top().item_ix;
        let view = self.pane_list().viewport_bounds();
        let mut last = None;
        for ix in first..self.pane_blocks().len() {
            let Some(b) = self.pane_list().bounds_for_item(ix) else { break };
            if b.top() > view.bottom() {
                break;
            }
            if pos.y < b.top() {
                return Some((ix, point(px(0.), px(0.))));
            }
            if pos.y < b.bottom() {
                return Some((ix, pos - b.origin));
            }
            last = Some((ix, b));
        }
        last.map(|(ix, b)| (ix, point(b.size.width, b.size.height)))
    }

    /// Where a block is in the list now.
    fn index_of(&self, &(was, said): &Block) -> Option<usize> {
        if self.pane_blocks().get(was).is_some_and(|b| key(b) == said) {
            return Some(was);
        }
        // (moved: the one saying it nearest where it was)
        self.pane_blocks().iter().enumerate().filter(|(_, b)| key(b) == said).map(|(i, _)| i).min_by_key(|i| i.abs_diff(was))
    }

    /// The end of a selection at pos, which is at place in block ix.
    fn sel_end(&self, ix: usize, place: Point<Pixels>, pos: Point<Pixels>) -> End {
        End { block: self.block_ptr(ix), place, aside: Aside::at(self.sel_window(), pos) }
    }

    fn block_ptr(&self, ix: usize) -> Block {
        (ix, self.pane_blocks().get(ix).map_or(0, |b| key(b)))
    }

    /// An end as a window point now: on its block if any of that's in sight, else far above or below what is.
    fn sel_point(&self, (ix, at): (usize, Point<Pixels>)) -> Point<Pixels> {
        let view = self.pane_list().viewport_bounds();
        let above = match self.pane_list().bounds_for_item(ix) {
            Some(b) if in_sight(&b, &view) => return b.origin + at,
            Some(b) => b.top() < view.top(),
            None => ix < self.pane_list().logical_scroll_top().item_ix,
        };
        if above { point(view.left(), px(-FAR)) } else { point(view.right(), px(FAR)) }
    }

    /// The selection's ends as window points, for the views to shade, while there's one.
    pub(super) fn chat_sel_points(&self) -> Option<(Point<Pixels>, Point<Pixels>)> {
        let (from, to) = self.sel_span()?;
        Some((self.sel_point(from), self.sel_point(to)))
    }

    /// The selection's ends now, as (index in the list, place in that block): None if there's none, or a block it
    /// ended on is gone.
    pub(super) fn sel_span(&self) -> Option<((usize, Point<Pixels>), (usize, Point<Pixels>))> {
        let sel = self.chat_sel.as_ref().filter(|s| s.moved && s.chat == self.pane_chat() && s.pane == self.pane())?;
        if sel.all {
            let last = self.pane_blocks().len().checked_sub(1)?;
            return Some(((0, point(px(0.), px(0.))), (last, point(px(FAR), px(FAR)))));
        }
        Some(((self.index_of(&sel.anchor.block)?, sel.anchor.place()), (self.index_of(&sel.head.block)?, sel.head.place())))
    }

    pub(super) fn chat_sel_down(&mut self, ev: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if ev.button != MouseButton::Left {
            return;
        }
        let Some((ix, place)) = self.block_at(ev.position) else { return };
        // (a double-click: the word under it, as the view it's in finds it (gpui-kit's take_word, next frame); a triple:
        // its whole paragraph, as GTK's labels select, found the same way)
        if ev.click_count >= 2 {
            gpui_kit::text::ask_word_at(window.window_handle().window_id(), ev.position, ev.click_count >= 3);
            cx.notify();
            return;
        }
        let at = self.sel_end(ix, place, ev.position);
        let (pane, chat) = (self.pane(), self.pane_chat());
        match self.chat_sel.as_mut().filter(|s| ev.modifiers.shift && s.moved && !s.all && s.pane == pane && s.chat == chat) {
            Some(sel) => {
                sel.head = at;
                sel.pressed = true;
            }
            None => {
                self.chat_sel = Some(ChatSel {
                    pane: self.pane(),
                    chat: self.pane_chat(),
                    anchor: at.clone(),
                    head: at,
                    pressed: true,
                    moved: false,
                    all: false,
                    down_at: ev.position,
                    ticking: false,
                    kept: Rc::default(),
                });
            }
        }
        cx.notify();
    }

    pub(super) fn chat_sel_move(&mut self, ev: &MouseMoveEvent, window: &mut Window, cx: &mut Context<Self>) {
        // (the button let go where this didn't hear it (over a link, outside the chat): the drag over)
        if ev.pressed_button != Some(MouseButton::Left)
            && let Some(sel) = self.chat_sel.as_mut()
            && sel.pressed
        {
            sel.pressed = false;
            if !sel.moved {
                self.chat_sel = None;
            }
            cx.notify();
            return;
        }
        let Some((ix, place)) = self.chat_sel.as_ref().filter(|s| s.pressed).and_then(|_| self.block_at(ev.position))
        else {
            return;
        };
        let at = self.sel_end(ix, place, ev.position);
        if let Some(sel) = self.chat_sel.as_mut() {
            sel.head = at;
            let d = ev.position - sel.down_at;
            if !sel.moved && f32::from(d.x).abs() + f32::from(d.y).abs() > DRAG {
                sel.moved = true;
                sel.all = false;
            }
            cx.notify();
        }
        self.edge_scroll(ev.position, window, cx);
    }

    /// How far past the chat's edge (EDGE in from it) a point is: up negative, down positive, 0 inside.
    fn past_edge(&self, at: Point<Pixels>) -> f32 {
        let view = self.pane_list().viewport_bounds();
        let (y, top, bottom) = (f32::from(at.y), f32::from(view.top()), f32::from(view.bottom()));
        if y < top + EDGE {
            y - (top + EDGE)
        } else if y > bottom - EDGE {
            y - (bottom - EDGE)
        } else {
            0.
        }
    }

    /// A selection dragged near or past the chat's top or bottom: the chat scrolled that way while it's held there,
    /// the selection's head what's at the edge (GTK's edge_scroll). The pointer read from the window each tick: out
    /// of the chat, no move of it is heard.
    fn edge_scroll(&mut self, at: Point<Pixels>, window: &Window, cx: &mut Context<Self>) {
        let moving = self.chat_sel.as_ref().is_some_and(|s| s.pressed && s.moved && !s.ticking);
        if !moving || self.past_edge(at) == 0. {
            return;
        }
        if let Some(sel) = self.chat_sel.as_mut() {
            sel.ticking = true;
        }
        // (the window dragged in: a detached chat's own)
        let handle = window.window_handle();
        cx.spawn(async move |weak, cx| {
            loop {
                cx.background_executor().timer(std::time::Duration::from_millis(16)).await;
                let go_on = handle
                    .update(cx, |_, window, cx| {
                        weak.update(cx, |this, cx| {
                            let pointer = window.mouse_position();
                            let by = this.past_edge(pointer);
                            let held = this.chat_sel.as_ref().is_some_and(|s| s.pressed);
                            // (the window left mid-drag (another app in front): its release may never come here, so
                            // the drag's over, not scrolled on by a pointer it no longer hears)
                            let away = !frontend_gpui::snapshot::in_front(window);
                            if !held || by == 0. || away {
                                if let Some(sel) = this.chat_sel.as_mut() {
                                    sel.ticking = false;
                                    if away {
                                        sel.pressed = false;
                                    }
                                }
                                return false;
                            }
                            this.pane_list().scroll_by(px(by * SPEED));
                            // (what's at the edge it's past, scrolled to: the selection's head)
                            let view = this.pane_list().viewport_bounds();
                            let y = pointer.y.clamp(view.top(), view.bottom() - px(1.));
                            if let Some((ix, place)) = this.block_at(point(pointer.x, y)) {
                                let head = this.sel_end(ix, place, point(pointer.x, y));
                                if let Some(sel) = this.chat_sel.as_mut() {
                                    sel.head = head;
                                }
                            }
                            cx.notify();
                            true
                        })
                        .unwrap_or(false)
                    })
                    .unwrap_or(false);
                if !go_on {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn chat_sel_up(&mut self, _: &MouseUpEvent, cx: &mut Context<Self>) {
        let Some(sel) = self.chat_sel.as_mut() else { return };
        sel.pressed = false;
        // (a click: the selection let go, whatever it was)
        if !sel.moved {
            self.chat_sel = None;
        }
        cx.notify();
    }

    /// The drag scene: a selection from one window point to another, as a drag between them makes.
    pub(super) fn chat_select_between(&mut self, from: Point<Pixels>, to: Point<Pixels>, cx: &mut Context<Self>) -> bool {
        let (Some((a, pa)), Some((b, pb))) = (self.block_at(from), self.block_at(to)) else { return false };
        self.chat_sel = Some(ChatSel {
            pane: self.pane(),
            chat: self.pane_chat(),
            anchor: self.sel_end(a, pa, from),
            head: self.sel_end(b, pb, to),
            pressed: false,
            moved: true,
            all: false,
            down_at: from,
            ticking: false,
            kept: Rc::default(),
        });
        cx.notify();
        true
    }

    /// ⌘A / Ctrl+A: the whole chat's text.
    pub(super) fn chat_select_all(&mut self, cx: &mut Context<Self>) {
        if self.pane_blocks().is_empty() {
            return;
        }
        let none = End { block: (0, 0), place: point(px(0.), px(0.)), aside: Aside::default() };
        self.chat_sel =
            Some(ChatSel { pane: self.pane(), chat: self.pane_chat(), anchor: none.clone(), head: none, pressed: false, moved: true, all: true, down_at: point(px(0.), px(0.)), ticking: false, kept: Rc::default() });
        cx.notify();
    }

    pub(super) fn chat_sel_clear(&mut self, cx: &mut Context<Self>) -> bool {
        if self.chat_sel.take().is_some() {
            cx.notify();
            return true;
        }
        false
    }

    /// What's selected, in reading order, a blank line between paragraphs: as the views drawn shaded it, and, of the
    /// blocks scrolled out of sight, their text (copied_text.rs), at its ends what was last seen selected.
    pub(super) fn chat_sel_text(&self, cx: &gpui::App) -> Option<String> {
        let (a, b) = self.sel_span()?;
        let sel = self.chat_sel.as_ref()?;
        let (from, to) = if a.0 <= b.0 { (a.0, b.0) } else { (b.0, a.0) };
        let mut parts = gpui_kit::text::shared_block_pieces(self.sel_window());
        parts.retain(|(ix, ..)| (from..=to).contains(ix));
        let asks = std::cell::LazyCell::new(|| match self.pane() {
            SelPane::Chat => self.chat_asks(),
            SelPane::Meta => self.meta_asks(),
        });
        let place = self.pull_place();
        // (nothing drawn of it that's selected: out of sight, or an end that takes none of its text)
        let (kept, taken) = (sel.kept.borrow(), parts_taken(a, b));
        for ix in from..=to {
            if parts.iter().any(|(i, ..)| *i == ix) {
                continue;
            }
            let Some(block) = self.pane_blocks().get(ix) else { continue };
            // (an end's block: the part of it that was selected, while it says what it did then)
            let end = [a.0, b.0].iter().position(|end| *end == ix).filter(|_| !sel.all);
            let part = end.and_then(|n| kept[n].as_ref().filter(|k| k.part == taken[n] && k.block == *block));
            let pieces = part.map_or_else(|| super::copied_text::of(block, &self.disclosed, &asks, &place, cx), |k| k.pieces.clone());
            parts.extend(pieces.into_iter().map(|(text, line)| (ix, text, line)));
        }
        // (stable: pieces of one block kept in the order they were drawn)
        parts.sort_by_key(|(ix, _, _)| *ix);
        // (paragraphs a blank line apart; a code box's lines (a diff's rows) one line apart, as they're drawn)
        let mut text = String::new();
        let mut last: Option<(usize, bool)> = None;
        for (ix, t, line) in parts {
            if let Some((was, was_line)) = last {
                text.push_str(if was == ix && was_line && line { "\n" } else { "\n\n" });
            }
            text.push_str(&t);
            last = Some((ix, line));
        }
        (!text.trim().is_empty()).then_some(text)
    }

    /// Whether any text's selected: what's out of sight is read only if there's none in view.
    pub(super) fn chat_sel_any(&self, cx: &gpui::App) -> bool {
        let Some((a, b)) = self.sel_span() else { return false };
        let span = a.0.min(b.0)..=a.0.max(b.0);
        gpui_kit::text::shared_block_pieces(self.sel_window()).iter().any(|(ix, text, _)| span.contains(ix) && !text.trim().is_empty())
            || self.chat_sel_text(cx).is_some()
    }

    /// ⌘C / Ctrl+C with the chat's selection: it copied (true), else left to whatever has the focus.
    pub(super) fn chat_sel_copy(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(text) = self.chat_sel_text(cx) else { return false };
        cx.write_to_clipboard(ClipboardItem::new_string(text));
        true
    }
}
