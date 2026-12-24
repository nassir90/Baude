//! Saved selections in a reader. A range belongs to a message, one of its
//! Markdown views and a run in that view. No screen position survives a draw.
use std::{cell::RefCell, ops::Range, rc::Rc};

use gpui::{Pixels, Point, SharedString, TextLayout};

#[derive(Clone, PartialEq)]
struct Piece {
    run: usize,
    bytes: Range<usize>,
    words: SharedString,
}

#[derive(Clone)]
struct Pick {
    view: String,
    pieces: Vec<Piece>,
}

#[derive(Default)]
struct Marks {
    live: Option<Pick>,
    saved: Vec<Pick>,
    hits: Vec<(usize, TextLayout, Range<usize>)>,
}

#[derive(Clone, Default)]
pub struct PassageMarks(Rc<RefCell<Marks>>);

pub(super) struct Reading {
    marks: PassageMarks,
    view: String,
    run: std::cell::Cell<usize>,
}

impl PassageMarks {
    pub fn begin_frame(&self) {
        let mut state = self.0.borrow_mut();
        state.live = None;
        state.hits.clear();
    }

    pub fn clear(&self) {
        *self.0.borrow_mut() = Marks::default();
    }

    pub fn remove_at(&self, at: Point<Pixels>) -> Option<usize> {
        let mut state = self.0.borrow_mut();
        let index = state.hits.iter().find_map(|(i, layout, range)| {
            let byte = layout.index_for_position(at).ok()?;
            range.contains(&byte).then_some(*i)
        })?;
        state.hits.clear();
        state.saved.remove(index);
        Some(index)
    }

    /// The caller removes these overlapping picks from its numbered list,
    /// then appends the current selection if the character budget permits it.
    pub fn replace_intersections(&self, view: &str, add: bool) -> Option<Vec<usize>> {
        let mut state = self.0.borrow_mut();
        let pick = state.live.clone().filter(|p| p.view == view)?;
        let mut removed = Vec::new();
        for i in (0..state.saved.len()).rev() {
            let old = &state.saved[i];
            if !add || old.view == pick.view && old.pieces.iter().any(|a| pick.pieces.iter().any(|b| {
                a.run == b.run && a.bytes.start < b.bytes.end && b.bytes.start < a.bytes.end
            })) {
                state.saved.remove(i);
                removed.push(i);
            }
        }
        state.hits.clear();
        Some(removed)
    }

    pub fn keep(&self) {
        let mut state = self.0.borrow_mut();
        if let Some(pick) = state.live.take() { state.saved.push(pick); }
    }

    pub(super) fn reading(&self, view: String) -> Reading {
        Reading { marks: self.clone(), view, run: Default::default() }
    }
}

impl Reading {
    pub(super) fn line(&self, text: &str, layout: &TextLayout, selected: Option<Range<usize>>,
        mut shade: impl FnMut(Range<usize>, Option<usize>)) {
        let run = self.run.get();
        self.run.set(run + 1);
        let mut state = self.marks.0.borrow_mut();
        if let Some(bytes) = selected.clone()
            && let Some(words) = text.get(bytes.clone()).filter(|s| !s.is_empty())
        {
            let live = state.live.get_or_insert_with(|| Pick { view: self.view.clone(), pieces: Vec::new() });
            if live.view == self.view {
                live.pieces.push(Piece { run, bytes, words: words.to_owned().into() });
            }
        }
        let Marks { saved, hits, .. } = &mut *state;
        for (index, pick) in saved.iter().enumerate().filter(|(_, p)| p.view == self.view) {
            let Some(piece) = pick.pieces.iter().find(|p| p.run == run) else { continue };
            if text.get(piece.bytes.clone()) != Some(piece.words.as_ref()) { continue; }
            hits.push((index, layout.clone(), piece.bytes.clone()));
            let number = (saved.len() > 1 && pick.pieces.first() == Some(piece)).then_some(index + 1);
            if selected.as_ref() != Some(&piece.bytes) || number.is_some() {
                shade(piece.bytes.clone(), number);
            }
        }
    }
}
