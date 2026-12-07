//! A selection across the chat's text in GPUI (chatfind.ChatSelection, from client-core's transcript::selection), as
//! GTK's chat_select.rs has it: each paragraph, list item, table cell, code block and diff line is a SelText of its own,
//! keyed by its row and its place among the row's as they're painted; a press in one anchors the selection, a drag
//! takes it on across the others (off them, to the nearest), each painting its share; Shift and a click extends it,
//! Ctrl+A or ⌘A takes the whole chat, a press at a line's left edge dragged up has that line whole (P642), and Copy
//! takes it in reading order, each piece's text kept as it was last painted (a row scrolled away still copied).

use std::{
    cell::{Cell, RefCell},
    collections::{BTreeMap, HashMap},
    ops::Range,
};

use client_core::transcript::selection::{self as sel, Joint, Near};
use gpui::{Bounds, ElementId, Pixels, Point, SharedString, TextLayout, point, px};

/// A piece's place in reading order: its row, then its place among the row's.
pub type Key = (usize, usize);

/// The code tab's lines' rows (each line a row of its own), after any chat's.
pub const CODE_ROWS: usize = 1 << 40;

#[derive(Clone)]
struct Piece {
    key: Key,
    bounds: Bounds<Pixels>,
    layout: TextLayout,
    len: usize,
}

#[derive(Clone)]
struct Across {
    anchor: (Key, usize),
    focus: (Key, usize),
    anchor_end: Option<usize>,
    dragging: bool,
    pressed_at: Point<Pixels>,
    /// The pointer above where it was pressed.
    upward: bool,
}

thread_local! {
    static ACROSS: RefCell<Option<Across>> = const { RefCell::new(None) };
    /// Each piece's text and joint, as last painted.
    static TEXTS: RefCell<BTreeMap<Key, (SharedString, Joint, Vec<(Range<usize>, String)>)>> =
        const { RefCell::new(BTreeMap::new()) };
    static FRAME: Cell<u64> = const { Cell::new(0) };
    /// Each row's pieces' ids in the order they were painted, and the frame that was in.
    static ROWS: RefCell<HashMap<usize, (u64, Vec<ElementId>)>> = RefCell::new(HashMap::new());
    /// This frame's pieces, in the order they were painted, and the frame.
    static PIECES: RefCell<(u64, Vec<Piece>)> = const { RefCell::new((0, Vec::new())) };
    /// The chat's list, scrolled at its edges under a drag.
    static LIST: RefCell<Option<gpui::ListState>> = const { RefCell::new(None) };
    /// The frame the drag's listeners were last put in.
    static HEARD: Cell<u64> = const { Cell::new(u64::MAX) };
}

/// A frame of the chat begun (its pieces painted again), its list (scrolled at its edges under a drag).
pub fn begin_frame(list: &gpui::ListState) {
    FRAME.set(FRAME.get() + 1);
    LIST.with_borrow_mut(|l| {
        if l.is_none() {
            *l = Some(list.clone());
        }
    });
}

/// While a drag across is at the chat's top or bottom, or past it: the chat scrolled a frame's worth, faster the
/// further (ChatSelection._tick), and the selection taken on. Whether it scrolled (another frame's wanted).
pub fn edge_scroll(pointer: Point<Pixels>) -> bool {
    let dragging = ACROSS.with_borrow(|a| a.as_ref().is_some_and(|a| a.dragging && a.focus.0 != a.anchor.0 && a.anchor.0.0 < CODE_ROWS));
    if !dragging {
        return false;
    }
    let Some(list) = LIST.with_borrow(Clone::clone) else { return false };
    let view = list.viewport_bounds();
    let step = sel::scroll_step(f32::from(pointer.y - view.top()), f32::from(view.size.height));
    if step == 0.0 {
        return false;
    }
    let before = list.logical_scroll_top();
    list.scroll_by(px(step));
    let after = list.logical_scroll_top();
    let moved = before.item_ix != after.item_ix || before.offset_in_item != after.offset_in_item;
    if moved {
        drag_to(pointer);
    }
    moved
}

/// Another chat: nothing selected, nothing kept.
pub fn forget() {
    ACROSS.replace(None);
    TEXTS.with_borrow_mut(BTreeMap::clear);
    ROWS.with_borrow_mut(HashMap::clear);
}

/// A piece painted: its key (its row's, then its place among the row's this frame).
pub fn painted(
    row: usize,
    id: &ElementId,
    text: &SharedString,
    joint: &Joint,
    subst: Vec<(Range<usize>, String)>,
    bounds: Bounds<Pixels>,
    layout: &TextLayout,
) -> Key {
    let frame = FRAME.get();
    let idx = ROWS.with_borrow_mut(|rows| {
        let entry = rows.entry(row).or_insert_with(|| (frame, Vec::new()));
        if entry.0 != frame {
            *entry = (frame, Vec::new());
        }
        entry.1.iter().position(|i| i == id).unwrap_or_else(|| {
            entry.1.push(id.clone());
            entry.1.len() - 1
        })
    });
    let key = (row, idx);
    TEXTS.with_borrow_mut(|t| {
        if t.get(&key).is_none_or(|(old, j, sub)| old != text || j != joint || *sub != subst) {
            t.insert(key, (text.clone(), joint.clone(), subst));
        }
    });
    PIECES.with_borrow_mut(|p| {
        if p.0 != frame {
            *p = (frame, Vec::new());
        }
        p.1.push(Piece { key, bounds, layout: layout.clone(), len: text.len() });
    });
    key
}

/// Whether the drag's listeners are still to be put in this frame (once a frame).
pub fn first_this_frame() -> bool {
    let frame = FRAME.get();
    HEARD.replace(frame) != frame
}

fn len_of(key: Key) -> usize {
    TEXTS.with_borrow(|t| t.get(&key).map_or(0, |(s, _, _)| s.len()))
}

fn part_of(a: &Across, key: Key, len: usize) -> Option<Range<usize>> {
    sel::part(a.anchor, a.anchor_end, len_of(a.anchor.0), a.focus, a.upward, key, len).map(|(s, e)| s..e)
}

/// What's selected of a piece.
pub fn range_of(key: Key, len: usize) -> Option<Range<usize>> {
    ACROSS.with_borrow(|a| a.as_ref().and_then(|a| part_of(a, key, len)))
}

/// What's selected, as it reads; none if nothing is (PR pills copied as their URL: P763).
pub fn text() -> Option<String> {
    let a = ACROSS.with_borrow(Clone::clone)?;
    let (lo, hi) = if a.anchor.0 <= a.focus.0 { (a.anchor.0, a.focus.0) } else { (a.focus.0, a.anchor.0) };
    let parts: Vec<(String, Joint, usize)> = TEXTS.with_borrow(|t| {
        t.range(lo..=hi)
            .filter_map(|(key, (s, j, subst))| {
                let r = part_of(&a, *key, s.len())?;
                let slice = if subst.is_empty() {
                    s.get(r.clone())?.to_owned()
                } else {
                    let mut out = String::new();
                    let mut at = r.start;
                    for (sr, url) in subst {
                        if sr.end <= r.start || sr.start >= r.end {
                            continue;
                        }
                        let a = sr.start.max(r.start);
                        let b = sr.end.min(r.end);
                        if a > at {
                            out.push_str(s.get(at..a).unwrap_or(""));
                        }
                        if sr.start >= r.start && sr.end <= r.end {
                            out.push_str(url);
                        } else {
                            out.push_str(s.get(a..b).unwrap_or(""));
                        }
                        at = b;
                    }
                    if at < r.end {
                        out.push_str(s.get(at..r.end).unwrap_or(""));
                    }
                    out
                };
                Some((slice, j.clone(), r.start))
            })
            .collect()
    });
    let out = sel::text(parts.iter().map(|(t, j, s)| (t.as_str(), j, *s)));
    (!out.is_empty()).then_some(out)
}

/// The piece under a point, else the nearest (off them all, past the last: its end).
fn hit(at: Point<Pixels>) -> Option<(Key, usize)> {
    PIECES.with_borrow(|(frame, pieces)| {
        if *frame != FRAME.get() && pieces.is_empty() {
            return None;
        }
        let index = |p: &Piece, at: Point<Pixels>| p.layout.index_for_position(at).unwrap_or_else(|i| i).min(p.len);
        if let Some(p) = pieces.iter().find(|p| p.bounds.contains(&at)) {
            return Some((p.key, index(p, at)));
        }
        let tops: Vec<f32> = pieces.iter().map(|p| f32::from(p.bounds.top())).collect();
        let bottoms = sel::running_bottoms(pieces.iter().map(|p| f32::from(p.bounds.bottom())));
        Some(match sel::nearest(&tops, &bottoms, f32::from(at.y))? {
            Near::Start(i) => (pieces[i].key, 0),
            Near::End(i) => (pieces[i].key, pieces[i].len),
            Near::Across(i) => {
                let p = &pieces[i];
                let x = at.x.clamp(p.bounds.left(), p.bounds.right() - px(1.));
                (p.key, index(p, point(x, at.y)))
            }
        })
    })
}

/// A left press in a piece: shift, the selection taken on to here; a double click, its word; else anchored here (at
/// the line's left edge, that line's end kept for a drag up).
pub fn press(key: Key, at: usize, word: Option<Range<usize>>, shift: bool, left_edge_end: Option<usize>, pos: Point<Pixels>) {
    ACROSS.with_borrow_mut(|a| {
        if shift && let Some(a) = a {
            a.focus = (key, at);
            a.dragging = true;
            return;
        }
        *a = Some(match word {
            Some(w) => Across {
                anchor: (key, w.start),
                focus: (key, w.end),
                anchor_end: None,
                dragging: false,
                pressed_at: pos,
                upward: false,
            },
            None => Across {
                anchor: (key, at),
                focus: (key, at),
                anchor_end: left_edge_end.filter(|e| *e > at),
                dragging: true,
                pressed_at: pos,
                upward: false,
            },
        });
    });
}

/// The pointer moved with the button down: the selection taken on to where it is. Whether anything changed.
pub fn drag_to(pos: Point<Pixels>) -> bool {
    let dragging = ACROSS.with_borrow(|a| a.as_ref().is_some_and(|a| a.dragging));
    if !dragging {
        return false;
    }
    let Some(h) = hit(pos) else { return false };
    ACROSS.with_borrow_mut(|a| match a {
        Some(a) => {
            let upward = pos.y < a.pressed_at.y;
            let changed = a.focus != h || a.upward != upward;
            (a.focus, a.upward) = (h, upward);
            changed
        }
        None => false,
    })
}

/// The button let go: whether a drag had been going on.
pub fn release() -> bool {
    ACROSS.with_borrow_mut(|a| a.as_mut().is_some_and(|a| std::mem::take(&mut a.dragging)))
}

/// Whether anything's selected.
pub fn any() -> bool {
    ACROSS.with_borrow(|a| a.as_ref().is_some_and(|a| a.anchor != a.focus))
}

/// The whole chat selected (its pieces as last painted).
pub fn select_all() {
    let ends = TEXTS.with_borrow(|t| {
        let first = t.keys().find(|k| k.0 < CODE_ROWS).copied()?;
        let (last, (s, _, _)) = t.range(..(CODE_ROWS, 0)).next_back()?;
        Some((first, (*last, s.len())))
    });
    if let Some((first, last)) = ends {
        ACROSS.replace(Some(Across {
            anchor: (first, 0),
            focus: last,
            anchor_end: None,
            dragging: false,
            pressed_at: Point::default(),
            upward: false,
        }));
    }
}
