//! Saved selections in a reader. A range belongs to a message, one of its
//! Markdown views and a run in that view. No screen position survives a draw.
use std::{cell::RefCell, ops::Range, rc::Rc};

use crate::ActiveTheme;
use gpui::{App, Half, Pixels, Point, SharedString, TextLayout, Window, point, px};

#[derive(Clone, PartialEq)]
struct Piece {
    run: usize,
    bytes: Range<usize>,
    words: SharedString,
    /// What copying it gives, where that isn't its words (a link drawn as a pill).
    copied: Option<SharedString>,
}

#[derive(Clone)]
struct Pick {
    view: String,
    pieces: Vec<Piece>,
}

#[derive(Default)]
struct Marks {
    live: Option<Pick>,
    labels: Vec<(Pixels, usize)>,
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
        state.labels.clear();
        state.live = None;
        state.hits.clear();
    }

    /// Called by the message gutter after all its text views have painted.
    /// The chat clip still applies, but no item clip can move a label into text.
    pub fn paint_labels(&self, gutter: gpui::Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mut state = self.0.borrow_mut();
        let labels = &mut state.labels;
        labels.sort_unstable();
        for row in labels.chunk_by(|a, b| a.0 == b.0) {
            let count = row.len() as f32;
            let digits = row.iter().map(|(_, n)| n.ilog10()).max().unwrap_or(0) as f32;
            let width = (gutter.size.width / count).min(px(11. + 5. * digits));
            let h = px(11.).min(width);
            let gap = ((gutter.size.width - width * count) / (count - 1.).max(1.)).min(px(2.));
            let mut x = gutter.right() - width * count - gap * (count - 1.);
            for (middle, number) in row {
                let label = number.to_string();
                let mut run = window.text_style().to_run(label.len());
                run.color = cx.theme().primary_foreground;
                run.font.weight = gpui::FontWeight::BOLD;
                let font = (width / (1.2 + 0.65 * digits)).min(px(9.));
                let line = window.text_system().shape_line(label.into(), font, &[run], None);
                let pos = point(x, *middle - h.half());
                window.paint_quad(gpui::fill(gpui::Bounds::new(pos, gpui::size(width, h)), cx.theme().primary).corner_radii(h.half()));
                let _ = line.paint(point(x + (width - line.width).half(), pos.y), h, gpui::TextAlign::Left, None, window, cx);
                x += width + gap;
            }
        }
        labels.clear();
    }

    pub fn count(&self) -> usize {
        self.0.borrow().saved.len()
    }

    pub fn clear(&self) {
        *self.0.borrow_mut() = Marks::default();
    }

    #[cfg(test)]
    pub(super) fn marked_at(&self, at: Point<Pixels>) -> bool {
        self.0.borrow().hits.iter().any(|(_, layout, range)| layout.index_for_position(at).is_ok_and(|byte| range.contains(&byte)))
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

    pub fn keep(&self, sent: &str) {
        let mut state = self.0.borrow_mut();
        let Some(mut pick) = state.live.take() else { return };
        if let Some(first) = pick.pieces.first_mut() {
            let trimmed = first.words.trim_start();
            first.bytes.start += first.words.len() - trimmed.len();
            first.words = trimmed.to_owned().into();
        }
        let mut rest = sent;
        pick.pieces.retain_mut(|piece| {
            if rest.is_empty() { return false; }
            if let Some(copied) = &piece.copied {
                let copied = copied.trim();
                if let Some(start) = rest.find(copied) {
                    rest = &rest[start + copied.len()..];
                    return true;
                }
                // (cut short in it: marked whole)
                let prefix = rest.trim_start_matches('\n');
                rest = "";
                return !prefix.is_empty() && copied.starts_with(prefix);
            }
            if let Some(start) = rest.find(piece.words.as_ref()) {
                rest = &rest[start + piece.words.len()..];
                return true;
            }
            // The final run may end partway through a character-limited quote.
            let prefix = rest.trim_start_matches('\n');
            rest = "";
            if prefix.is_empty() || !piece.words.starts_with(prefix) { return false; }
            piece.bytes.end = piece.bytes.start + prefix.len();
            piece.words = prefix.to_owned().into();
            true
        });
        state.saved.push(pick);
    }

    pub(super) fn reading(&self, view: String) -> Reading {
        Reading { marks: self.clone(), view, run: Default::default() }
    }
}

impl Reading {
    /// A line's text as it's drawn (moves: its links' own words written over, kept by those: a pill comes and goes).
    /// seen: what's in sight of it, a passage out of it having no number beside it.
    pub(super) fn line(&self, text: &str, moves: Option<&super::pills::Moves>, layout: &TextLayout, seen: &gpui::Bounds<Pixels>, selected: Option<(Range<usize>, String)>,
        mut shade: impl FnMut(Range<usize>)) {
        let run = self.run.get();
        self.run.set(run + 1);
        let mut state = self.marks.0.borrow_mut();
        let kept = moves.map_or(text, |m| m.was().as_ref());
        if let Some((bytes, copied)) = selected
            && let bytes = moves.map_or(bytes.clone(), |m| m.back(&bytes))
            && let Some(words) = kept.get(bytes.clone()).filter(|s| !s.is_empty())
        {
            let live = state.live.get_or_insert_with(|| Pick { view: self.view.clone(), pieces: Vec::new() });
            if live.view == self.view {
                live.pieces.push(Piece { run, bytes, copied: (copied != words).then(|| copied.into()), words: words.to_owned().into() });
            }
        }
        let Marks { saved, hits, labels, .. } = &mut *state;
        for (index, pick) in saved.iter().enumerate().filter(|(_, p)| p.view == self.view) {
            let Some(piece) = pick.pieces.iter().find(|p| p.run == run) else { continue };
            if kept.get(piece.bytes.clone()) != Some(piece.words.as_ref()) { continue; }
            let shown = moves.map_or(piece.bytes.clone(), |m| m.range(&piece.bytes));
            hits.push((index, layout.clone(), shown.clone()));
            if saved.len() > 1 && pick.pieces.first() == Some(piece)
                && let Some(ch) = text.get(shown.clone()).and_then(|s| s.chars().next())
                && let Some(at) = super::inline::glyph_start(layout, shown.start, ch)
            {
                let middle = at.y + layout.line_height().half();
                if (seen.top()..=seen.bottom()).contains(&middle) {
                    labels.push((middle, index + 1));
                }
            }
            shade(shown);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlap_replaces_only_the_intersecting_message_range() {
        let marks = PassageMarks::default();
        for (view, bytes) in [("a", 0..5), ("b", 0..5), ("a", 7..10), ("a", 4..7)] {
            marks.begin_frame();
            marks.0.borrow_mut().live = Some(Pick {
                view: view.into(),
                pieces: vec![Piece { run: 0, bytes, words: "sample".into(), copied: None }],
            });
            let removed = marks.replace_intersections(view, true).unwrap();
            if !removed.is_empty() { assert_eq!(removed, [0]); }
            marks.keep("sample");
        }
        let state = marks.0.borrow();
        assert_eq!(state.saved.len(), 3);
        assert_eq!(state.saved[0].view, "b");
        assert_eq!(state.saved[1].pieces[0].bytes, 7..10);
        assert_eq!(state.saved[2].pieces[0].bytes, 4..7);
    }
}
