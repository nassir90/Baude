use std::{fmt::Debug, ops::Range};

use crate::{
    history::{History, HistoryItem},
    input::Selection,
};

#[derive(Debug, PartialEq, Clone)]
pub struct Change {
    pub(crate) old_range: Selection,
    pub(crate) old_text: String,
    pub(crate) new_range: Selection,
    pub(crate) new_text: String,
    version: usize,
}

impl Change {
    pub fn new(
        old_range: impl Into<Selection>,
        old_text: &str,
        new_range: impl Into<Selection>,
        new_text: &str,
    ) -> Self {
        Self {
            old_range: old_range.into(),
            old_text: old_text.to_string(),
            new_range: new_range.into(),
            new_text: new_text.to_string(),
            version: 0,
        }
    }
}

impl HistoryItem for Change {
    fn version(&self) -> usize {
        self.version
    }

    fn set_version(&mut self, version: usize) {
        self.version = version;
    }
}

/// Edits made elsewhere, each a range of the text and what's put there, in order and none over another.
pub(super) type Elsewhere = [(Range<usize>, String)];

/// Where a place in the text is once edits are made. What's put in at it goes before it, but after it if ends says
/// it's where a selection ends, or if it begins with a break: that follows the line the place is on.
pub(super) fn moved(at: usize, ends: bool, edits: &Elsewhere) -> usize {
    let mut by = 0isize;
    for (range, put) in edits {
        if range.start > at || (range.start == at && range.is_empty() && (ends || put.starts_with('\n'))) {
            break;
        }
        if range.end > at {
            // (what it was in is another's now: where that begins)
            return range.start.saturating_add_signed(by);
        }
        by += put.len() as isize - range.len() as isize;
    }
    at.saturating_add_signed(by)
}

/// history, edits having been made elsewhere: each change moved to where its text is now. One they're about can't be
/// undone (or done again) any more, nor can those beyond it.
pub(super) fn rebase(history: &mut History<Change>, edits: &Elsewhere) {
    let (undos, redos) = history.stacks();
    follow(undos, edits, |c| (c.new_range, c.old_range));
    follow(redos, edits, |c| (c.old_range, c.new_range));
}

/// sides: a change's range in the text as it is with those after it on the stack taken, and in the text it's taken to.
fn follow(stack: &mut Vec<Change>, edits: &Elsewhere, sides: fn(&Change) -> (Selection, Selection)) {
    // (each edit's range, and by how much it moves what's after it)
    let mut edits: Vec<(Range<usize>, isize)> =
        edits.iter().map(|(range, put)| (range.clone(), put.len() as isize - range.len() as isize)).collect();
    for n in (0..stack.len()).rev() {
        let (from, to) = sides(&stack[n]);
        let mut by = 0;
        for (range, grown) in &mut edits {
            if range.end <= from.start {
                by += *grown;
            } else if range.start >= from.end {
                let shift = (to.end - to.start) as isize - (from.end - from.start) as isize;
                *range = range.start.saturating_add_signed(shift)..range.end.saturating_add_signed(shift);
            } else {
                stack.drain(..=n);
                return;
            }
        }
        let change = &mut stack[n];
        for side in [&mut change.old_range, &mut change.new_range] {
            *side = (side.start.saturating_add_signed(by)..side.end.saturating_add_signed(by)).into();
        }
    }
}
