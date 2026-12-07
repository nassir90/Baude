//! A selection across a chat's text (chatfind.ChatSelection): each paragraph, list item, table cell and code block is
//! a piece of its own, and a drag that goes on from the one it began in to another selects across them, in reading
//! order; Copy takes it all, a blank line between paragraphs, a list's items on their lines with their markers, a
//! table's cells apart by tabs and its rows on their lines, a diff's lines as they were. The frontends find the pieces,
//! the pointer and the drawing; what's selected and how it reads is here. Places are in characters.

/// px from the view's top or bottom where a drag scrolls it; how far a drag begun beside the text moves before it's
/// one; the scroll's tick, its px a tick for each px past the edge, and its most.
pub const EDGE: f32 = 28.0;
pub const DRAG_PX: f32 = 8.0;
pub const TICK_MS: u64 = 16;
pub const SPEED: f32 = 0.35;
pub const TOP_SPEED: f32 = 48.0;

/// What a piece is among those around it, for what's put between two of them as they're copied (ChatSelection._between).
#[derive(Clone, Debug, PartialEq)]
pub enum Joint {
    /// A paragraph, heading, quote or code block.
    Para,
    /// A list's item, its marker put before it ("  " a depth, then the marker and a space).
    Item(String),
    /// A table's cell: its table (any id the frontend keeps) and row.
    Cell { table: usize, row: i32 },
    /// A diff's line: its block.
    Diff { block: usize },
}

/// What goes between a and b, b next after a.
pub fn between(a: &Joint, b: &Joint) -> &'static str {
    match (a, b) {
        (Joint::Cell { table, row }, Joint::Cell { table: t, row: r }) if table == t => {
            if row == r {
                "\t"
            } else {
                "\n"
            }
        }
        (Joint::Diff { block }, Joint::Diff { block: b }) if block == b => "\n",
        (Joint::Item(_), Joint::Item(_)) => "\n",
        _ => "\n\n",
    }
}

/// What's selected, as it reads (ChatSelection.text): each piece's part (text, its joint, where its part starts).
pub fn text<'a>(parts: impl IntoIterator<Item = (&'a str, &'a Joint, usize)>) -> String {
    let mut out = String::new();
    let mut before: Option<&Joint> = None;
    for (piece, joint, start) in parts {
        if let Some(b) = before {
            out.push_str(between(b, joint));
        }
        if let (Joint::Item(prefix), 0) = (joint, start) {
            out.push_str(prefix);
        }
        out.push_str(&piece.replace('\u{2063}', ""));
        before = Some(joint);
    }
    out
}

/// What's selected of one piece (key), between the anchor and the pointer's place (ChatSelection._select_to), keys in
/// reading order: its (start, end), if any of it is. anchor_end: the end of the anchor's line when the press was at or
/// left of its text (P642: dragging up from the left edge has that line whole), anchor_len its length; upward: the
/// pointer above where it was pressed.
#[allow(clippy::too_many_arguments)]
pub fn part<K: Ord + Copy>(
    anchor: (K, usize),
    anchor_end: Option<usize>,
    anchor_len: usize,
    hit: (K, usize),
    upward: bool,
    key: K,
    len: usize,
) -> Option<(usize, usize)> {
    let mut from = anchor;
    if let Some(end) = anchor_end
        && (hit < from || (hit == from && upward))
    {
        from.1 = end.min(anchor_len);
    }
    let (lo, hi) = if from <= hit { (from, hit) } else { (hit, from) };
    if key < lo.0 || key > hi.0 {
        return None;
    }
    let start = if key == lo.0 { lo.1 } else { 0 };
    let end = if key == hi.0 { hi.1 } else { len };
    (end > start).then_some((start, end))
}

/// A place in the pieces: which (in reading order), and the character in it.
pub type Place = (usize, usize);

/// What's selected from the anchor to the pointer's place, pieces by index: each one's (index, start, end).
pub fn span(anchor: Place, anchor_end: Option<usize>, hit: Place, upward: bool, lengths: &[usize]) -> Vec<(usize, usize, usize)> {
    if anchor.0 >= lengths.len() || hit.0 >= lengths.len() {
        return Vec::new();
    }
    let (lo, hi) = (anchor.0.min(hit.0), anchor.0.max(hit.0));
    (lo..=hi)
        .filter_map(|i| {
            part(anchor, anchor_end, lengths[anchor.0], hit, upward, i, lengths[i]).map(|(s, e)| (i, s, e))
        })
        .collect()
}

/// Where the pointer is among the pieces off every one (ChatSelection._nearest), by its height in the chat: in the gap
/// above one, its start; level with one, across from the pointer (the frontend finds the character); past them all,
/// the last one's end. tops and bottoms as laid out, bottoms never going back up (a table's cells share a row).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Near {
    Start(usize),
    Across(usize),
    End(usize),
}

pub fn nearest(tops: &[f32], bottoms: &[f32], y: f32) -> Option<Near> {
    if tops.is_empty() {
        return None;
    }
    let i = bottoms.partition_point(|b| *b < y);
    Some(if i >= tops.len() {
        Near::End(tops.len() - 1)
    } else if y < tops[i] {
        Near::Start(i)
    } else {
        Near::Across(i)
    })
}

/// The bottoms nearest reads (each the lowest yet).
pub fn running_bottoms(bottoms: impl IntoIterator<Item = f32>) -> Vec<f32> {
    let mut low = f32::NEG_INFINITY;
    bottoms
        .into_iter()
        .map(|b| {
            low = low.max(b);
            low
        })
        .collect()
}

/// How far a drag across at y in a view this tall scrolls it a tick (ChatSelection._tick): none away from its edges.
pub fn scroll_step(y: f32, height: f32) -> f32 {
    let past = if y < EDGE {
        y - EDGE
    } else if y > height - EDGE {
        y - (height - EDGE)
    } else {
        0.0
    };
    (past * SPEED).clamp(-TOP_SPEED, TOP_SPEED)
}

/// Whether a drag in the piece it began in is still the piece's own (ChatSelection._move): not when it was pressed at
/// the line's left edge (anchor_end) and has gone back before where it was pressed, or up from it a drag's length.
pub fn still_own(anchor_at: usize, anchor_end: Option<usize>, hit_at: usize, upward: bool, moved: f32) -> bool {
    !(anchor_end.is_some() && (hit_at < anchor_at || (hit_at == anchor_at && upward && moved >= DRAG_PX)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_in_reading_order() {
        let (p, i1, i2) = (Joint::Para, Joint::Item("- ".into()), Joint::Item("- ".into()));
        let (c1, c2, c3) =
            (Joint::Cell { table: 1, row: 0 }, Joint::Cell { table: 1, row: 0 }, Joint::Cell { table: 1, row: 1 });
        let got = text([("lo there", &p, 3), ("one", &i1, 0), ("two", &i2, 0), ("a", &c1, 0), ("b", &c2, 0), ("c", &c3, 0)]);
        assert_eq!(got, "lo there\n\n- one\n- two\n\na\tb\nc");
    }

    #[test]
    fn a_span_runs_between_its_ends() {
        let lengths = [10, 5, 8];
        assert_eq!(span((0, 4), None, (2, 3), false, &lengths), vec![(0, 4, 10), (1, 0, 5), (2, 0, 3)]);
        // (dragged up)
        assert_eq!(span((2, 3), None, (0, 4), true, &lengths), vec![(0, 4, 10), (1, 0, 5), (2, 0, 3)]);
        // (dragged up from the left edge of the last piece's line: that line whole, P642)
        assert_eq!(span((2, 0), Some(8), (1, 2), true, &lengths), vec![(1, 2, 5), (2, 0, 8)]);
        // (down from it: from its start)
        assert_eq!(span((2, 0), Some(8), (2, 5), false, &lengths), vec![(2, 0, 5)]);
    }

    #[test]
    fn off_the_text_is_the_nearest_piece() {
        let (tops, bottoms) = ([0., 30., 70.], running_bottoms([20., 60., 90.]));
        assert_eq!(nearest(&tops, &bottoms, 25.), Some(Near::Start(1)));
        assert_eq!(nearest(&tops, &bottoms, 40.), Some(Near::Across(1)));
        assert_eq!(nearest(&tops, &bottoms, 200.), Some(Near::End(2)));
        assert_eq!(scroll_step(400., 500.), 0.);
        assert_eq!(scroll_step(0., 500.), -9.8);
        assert_eq!(scroll_step(900., 500.), TOP_SPEED);
    }
}
