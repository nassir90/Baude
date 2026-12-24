//! What a line of a page draws, against what its source says.
//!
//! A page's box ([`InputState::page_layout`](super::InputState::page_layout)) holds Markdown source, and its caret,
//! selection, clipboard, search and undo are all in the source's bytes. What's drawn may differ, a line at a time:
//!
//! - **hidden** ranges of the source aren't drawn (a heading's `# `, bold's `**`);
//! - **inserts** are drawn and aren't in the source (a proposed replacement after the words it replaces).
//!
//! A [`LineSpans`] says which, for one line, in bytes within that line. The layout gives each line one, afresh at
//! each change of the text; when something else it reads changes (a proposal comes or goes) ask for it again with
//! [`InputState::refresh_page_layout`](super::InputState::refresh_page_layout).
//!
//! ```ignore
//! let mut line = PageLine::default();
//! line.spans.hide(0..2);                          // "# " not drawn
//! line.spans.insert(9, "Wednesday", green);       // drawn after byte 9, in green; never in the text
//! line.spans.remove_inserts();                    // the proposal decided
//! ```
//!
//! [`DisplayMap`] is what the box makes of one: wrapping, shaping, caret, hit testing, selection, search matches and
//! input methods' ranges all go through its two questions, [`DisplayMap::to_drawn`] and [`DisplayMap::to_source`].
//! A line with nothing hidden or put in has no map, so an input without a page layout never makes one.

use std::ops::Range;

use gpui::{HighlightStyle, SharedString};

/// Text drawn in a line that isn't in its source. The caret is never inside one, and copying never takes it.
#[derive(Clone, Debug, PartialEq)]
pub struct Insert {
    /// Drawn before the source byte here (bytes within the line).
    pub at: usize,
    /// A `\n` in it starts a new row of the line.
    pub text: SharedString,
    /// Over the box's own text style.
    pub style: HighlightStyle,
}

/// What a line draws other than its source as it is: see the module.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LineSpans {
    hidden: Vec<Range<usize>>,
    inserts: Vec<Insert>,
    lead: usize,
    step: usize,
}

impl LineSpans {
    /// The line's first bytes are a mark that's drawn some other way (a quote's `> `, as its bar): hidden, and the
    /// caret is never in or before it. Backspace after it takes it from step on (0: all of it).
    pub fn lead(&mut self, len: usize, step: usize) {
        (self.lead, self.step) = (len, step);
        self.hide(0..len);
    }

    pub(super) fn lead_len(&self) -> usize {
        self.lead
    }

    pub(super) fn lead_step(&self) -> usize {
        self.step
    }

    /// Bytes of the line not drawn. Ranges may overlap or touch.
    pub fn hide(&mut self, range: Range<usize>) {
        if !range.is_empty() {
            self.hidden.push(range);
        }
    }

    /// Every hidden range drawn again.
    pub fn show_all(&mut self) {
        self.hidden.clear();
    }

    /// Text drawn at a byte of the line, not in its source. Several at one place are drawn in the order put in.
    pub fn insert(&mut self, at: usize, text: impl Into<SharedString>, style: HighlightStyle) {
        let text = text.into();
        if !text.is_empty() {
            self.inserts.push(Insert { at, text, style });
        }
    }

    pub fn remove_inserts(&mut self) {
        self.inserts.clear();
    }

    pub fn hidden(&self) -> &[Range<usize>] {
        &self.hidden
    }

    pub fn inserts(&self) -> &[Insert] {
        &self.inserts
    }

    /// The line's drawn just as its source is.
    pub fn is_plain(&self) -> bool {
        self.hidden.is_empty() && self.inserts.is_empty()
    }
}

/// Which side of an insert a place in the source is drawn on, for one right where the insert is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    /// Before it: where the caret is, and where a selection ends.
    Before,
    /// After it: where a selection starts.
    After,
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Kind {
    Source,
    Hidden,
    /// Which of the line's inserts.
    Insert(usize),
}

/// A stretch of the line: its bytes in the source (none for an insert), its bytes as drawn (none for a hidden one).
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Piece {
    pub(super) source: Range<usize>,
    pub(super) drawn: Range<usize>,
    pub(super) kind: Kind,
}

/// A line's source bytes against its drawn ones.
#[derive(Clone, Debug, PartialEq)]
pub struct DisplayMap {
    pieces: Vec<Piece>,
    inserts: Vec<Insert>,
    text: String,
}

impl DisplayMap {
    /// None if the line's drawn as it is.
    pub fn new(line: &str, spans: &LineSpans) -> Option<Self> {
        if spans.is_plain() {
            return None;
        }
        // (a range or place that isn't in the line, or isn't at a character's edge, moved to one that is)
        let clip = |at: usize| (0..=at.min(line.len())).rev().find(|i| line.is_char_boundary(*i)).unwrap_or(0);
        let mut hidden: Vec<Range<usize>> =
            spans.hidden.iter().map(|r| clip(r.start)..clip(r.end)).filter(|r| r.start < r.end).collect();
        hidden.sort_by_key(|r| r.start);
        let mut inserts: Vec<Insert> =
            spans.inserts.iter().map(|i| Insert { at: clip(i.at), ..i.clone() }).collect();
        inserts.sort_by_key(|i| i.at);

        let mut cuts: Vec<usize> = [0, line.len()]
            .into_iter()
            .chain(hidden.iter().flat_map(|r| [r.start, r.end]))
            .chain(inserts.iter().map(|i| i.at))
            .collect();
        cuts.sort_unstable();
        cuts.dedup();

        let mut map = Self { pieces: Vec::new(), inserts, text: String::new() };
        let mut next = 0;
        for (n, &from) in cuts.iter().enumerate() {
            while let Some(insert) = map.inserts.get(next).filter(|i| i.at == from) {
                let start = map.text.len();
                map.text.push_str(&insert.text);
                map.pieces.push(Piece { source: from..from, drawn: start..map.text.len(), kind: Kind::Insert(next) });
                next += 1;
            }
            let Some(&to) = cuts.get(n + 1) else { break };
            let start = map.text.len();
            let kind = if hidden.iter().any(|r| r.start <= from && to <= r.end) {
                Kind::Hidden
            } else {
                map.text.push_str(&line[from..to]);
                Kind::Source
            };
            match map.pieces.last_mut() {
                Some(last) if last.kind == kind => {
                    last.source.end = to;
                    last.drawn.end = map.text.len();
                }
                _ => map.pieces.push(Piece { source: from..to, drawn: start..map.text.len(), kind }),
            }
        }
        Some(map)
    }

    /// The line as drawn.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where a byte of the source is in the drawn line. One that's hidden is where the hidden range would have been.
    pub fn to_drawn(&self, source: usize, side: Side) -> usize {
        let mut at = 0;
        for piece in &self.pieces {
            if piece.source.start > source || (piece.source.start == source && side == Side::Before) {
                // (what's before this piece is where it's drawn, unless the line starts with it)
                return if piece.source.start == source { piece.drawn.start } else { at };
            }
            at = match piece.kind {
                Kind::Source => piece.drawn.start + (source - piece.source.start).min(piece.drawn.len()),
                Kind::Hidden | Kind::Insert(_) => piece.drawn.end,
            };
            if piece.kind != Kind::Hidden && source < piece.source.end {
                return at;
            }
        }
        at
    }

    /// The byte of the source a place in the drawn line stands for: for one in an insert, where the insert is. Beside
    /// a hidden range it's the side with the words before it, and past it at the line's start, so a click before a
    /// heading's first letter is there, not before its #s.
    pub fn to_source(&self, drawn: usize) -> usize {
        let holds = |p: &&Piece| p.drawn.start <= drawn && drawn <= p.drawn.end;
        self.pieces
            .iter()
            .filter(|p| p.kind != Kind::Hidden)
            .find(holds)
            .or_else(|| self.pieces.iter().find(holds))
            .map_or(0, |p| match p.kind {
                Kind::Source => p.source.start + (drawn - p.drawn.start),
                // (nothing of the line drawn: its end, so what's typed goes after a quote's >, not before)
                Kind::Hidden => p.source.end,
                Kind::Insert(_) => p.source.start,
            })
    }

    /// The hidden range a byte of the source is inside (not at either end of).
    pub fn hidden_around(&self, source: usize) -> Option<Range<usize>> {
        self.pieces
            .iter()
            .find(|p| p.kind == Kind::Hidden && p.source.start < source && source < p.source.end)
            .map(|p| p.source.clone())
    }

    /// The drawn line's stretches in drawn, in order: each piece it's from, and the part of it that's in there.
    pub(super) fn drawn_in(&self, drawn: &Range<usize>) -> impl Iterator<Item = (&Piece, Range<usize>)> {
        self.pieces.iter().filter_map({
            let drawn = drawn.clone();
            move |p| {
                let part = p.drawn.start.max(drawn.start)..p.drawn.end.min(drawn.end);
                (!part.is_empty()).then_some((p, part))
            }
        })
    }

    pub(super) fn style(&self, insert: usize) -> HighlightStyle {
        self.inserts[insert].style
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn map(line: &str, hide: &[Range<usize>], put: &[(usize, &str)]) -> DisplayMap {
        let mut spans = LineSpans::default();
        for r in hide {
            spans.hide(r.clone());
        }
        for (at, text) in put {
            spans.insert(*at, text.to_string(), HighlightStyle::default());
        }
        DisplayMap::new(line, &spans).expect("a map")
    }

    #[test]
    fn a_plain_line_has_no_map() {
        assert_eq!(DisplayMap::new("as it is", &LineSpans::default()), None);
        let mut spans = LineSpans::default();
        spans.hide(0..2);
        spans.insert(1, "x", HighlightStyle::default());
        spans.hide(3..3);
        spans.insert(1, "", HighlightStyle::default());
        assert_eq!((spans.hidden().len(), spans.inserts().len()), (1, 1));
        spans.show_all();
        spans.remove_inserts();
        assert!(spans.is_plain());
    }

    #[test]
    fn hidden_markup_maps_both_ways() {
        // # A **b** c
        let m = map("# A **b** c", &[0..2, 4..6, 7..9], &[]);
        assert_eq!(m.text(), "A b c");
        let drawn: Vec<_> = (0..=11).map(|i| m.to_drawn(i, Side::Before)).collect();
        assert_eq!(drawn, [0, 0, 0, 1, 2, 2, 2, 3, 3, 3, 4, 5]);
        // Nothing's put in, so both sides are one.
        assert!((0..=11).all(|i| m.to_drawn(i, Side::After) == drawn[i]));
        let source: Vec<_> = (0..=5).map(|i| m.to_source(i)).collect();
        assert_eq!(source, [2, 3, 4, 7, 10, 11]);
        assert_eq!(m.hidden_around(1), Some(0..2));
        assert_eq!(m.hidden_around(2), None);
    }

    #[test]
    fn a_line_all_hidden_is_still_a_place() {
        let m = map("---", &[0..3], &[]);
        assert_eq!(m.text(), "");
        assert_eq!((m.to_source(0), m.to_drawn(3, Side::Before)), (3, 0));
    }

    #[test]
    fn an_insert_has_no_place_in_the_source() {
        let m = map("on Tuesday at noon", &[], &[(10, "Wednesday")]);
        assert_eq!(m.text(), "on TuesdayWednesday at noon");
        assert_eq!(m.to_drawn(10, Side::Before), 10);
        assert_eq!(m.to_drawn(10, Side::After), 19);
        assert_eq!(m.to_drawn(11, Side::Before), 20);
        assert!((10..=19).all(|i| m.to_source(i) == 10));
        assert_eq!(m.to_source(20), 11);
        let parts: Vec<_> = m.drawn_in(&(8..21)).map(|(p, r)| (p.kind.clone(), r)).collect();
        assert_eq!(parts, [(Kind::Source, 8..10), (Kind::Insert(0), 10..19), (Kind::Source, 19..21)]);
    }

    #[test]
    fn inserts_at_the_ends_and_beside_hidden_markup() {
        let m = map("**é** x", &[0..2, 4..6], &[(0, "<"), (6, "1"), (6, "2"), (8, ">")]);
        assert_eq!(m.text(), "<é12 x>");
        assert_eq!(m.to_drawn(0, Side::Before), 0);
        assert_eq!(m.to_drawn(0, Side::After), 1);
        assert_eq!(m.to_drawn(2, Side::Before), 1);
        assert_eq!(m.to_drawn(4, Side::Before), 3);
        assert_eq!(m.to_drawn(6, Side::Before), 3);
        assert_eq!(m.to_drawn(6, Side::After), 5);
        assert_eq!(m.to_drawn(8, Side::Before), 7);
        assert_eq!(m.to_drawn(8, Side::After), 8);
        // Every place it answers is a character's edge in the source.
        assert!((0..=8).filter(|i| m.text().is_char_boundary(*i)).all(|i| "**é** x".is_char_boundary(m.to_source(i))));
    }

    #[test]
    fn ranges_out_of_the_line_or_inside_a_character_are_clipped() {
        let m = map("é", &[1..9], &[(40, "!")]);
        assert_eq!(m.text(), "!");
        assert_eq!(m.to_drawn(2, Side::After), 1);
    }
}
