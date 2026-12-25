//! The left lists' measures (schema/tokens rows.*, gap.avatar…) and their trees' lines: one joined L per parent, down
//! from under its picture or name to its last child's middle, then a corner across to it. In pieces, each row the part
//! that crosses it; a head draws them.

use crate::desktop::SidebarRow;

/// A chat's row, inside its padding (rows.row 26, rows.pad 1 above and below).
pub const ROW: f32 = 28.;
/// A Bot's: twice a chat's (rows.bot).
pub const BOT_ROW: f32 = 52.;
/// Between one row and the next (rows.space), and a row's sides in from the list's (rows.margin).
pub const SPACE: f32 = 1.;
pub const MARGIN: f32 = 6.;
/// A row's padding at the sides (rows.pad-h).
pub const PAD_H: f32 = 8.;
pub const HEADER_START: f32 = 4.;
pub const HEADER_TOP: f32 = 6.;
pub const HEADER_INSET: f32 = MARGIN + PAD_H + HEADER_START;
/// Its line in from the padding, and from its end (rows.start, rows.end); between its name and what's after it.
pub const START: f32 = 6.;
pub const END: f32 = 4.;
pub const GAP: f32 = 6.;
/// A level further in (rows.indent).
pub const INDENT: f32 = 18.;
/// A Bot's picture in from the padding (rows.bot-start), its size and the gap after it (gap.avatar, gap.avatar-gap).
pub const BOT_START: f32 = 4.;
pub const AVATAR: f32 = 32.;
pub const AVATAR_GAP: f32 = 8.;
/// A sub-Bot's picture (gap.sub-avatar).
pub const SUB_AVATAR: f32 = 18.;
/// A tree's line: this far into what it hangs from.
pub const LINE_X: f32 = 5.;
/// Half a name's line, for where a line leaves from under it.
pub const HALF_TEXT: f32 = 9.;

/// Start of a compact line inside its horizontal padding.
pub fn start(depth: usize) -> f32 {
    START + depth as f32 * INDENT
}

pub fn anchor_x(depth: usize) -> f32 {
    MARGIN + PAD_H + start(depth)
}

/// Where a row's tree lines go.
#[derive(Clone, Debug, PartialEq)]
pub struct Geometry {
    /// The lines down through it: (x, full height, or only to its middle with a corner to it).
    pub downs: Vec<(f32, Down)>,
    /// A line leaving from under its own picture or name, for its children: from that far down.
    pub stem: Option<(f32, f32)>,
    /// Where its corner ends: just short of its line's start.
    pub corner_end: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Down {
    Through,
    ToMiddle,
}

/// Where a row's picture or name starts in its line, past the list's margin and the row's padding.
fn anchor(rows: &[SidebarRow], at: usize, bots: bool) -> (f32, bool) {
    let row = &rows[at];
    let base = MARGIN + PAD_H;
    if (bots && row.depth == 0) || row.bot_row() {
        return (base + BOT_START, true);
    }
    (anchor_x(row.depth), false)
}

/// Half the height of what a row's children hang from: a Bot's picture, a sub-Bot's small one, else its name's line.
fn half_anchor(rows: &[SidebarRow], at: usize, bots: bool) -> f32 {
    let row = &rows[at];
    if (bots && row.depth == 0) || row.bot_row() {
        AVATAR / 2.
    } else if row.chat.bot.as_ref().is_some_and(Option::is_some) {
        SUB_AVATAR / 2.
    } else {
        HALF_TEXT
    }
}

impl Geometry {
    pub fn of(rows: &[SidebarRow], at: usize, bots: bool) -> Self {
        // (only its own tree's rows, from its top-level chat to the next, say anything about its lines)
        let first = rows[..at].iter().rposition(|r| r.depth == 0).filter(|_| rows[at].depth > 0);
        let first = first.unwrap_or(if rows[at].depth > 0 { 0 } else { at });
        let last = rows[at + 1..].iter().position(|r| r.depth == 0).map_or(rows.len(), |n| at + 1 + n);
        let (rows, at) = (&rows[first..last], at - first);
        let depths: Vec<usize> = rows.iter().map(|r| r.depth).collect();
        Self::of_depths(&depths, at, |i| anchor(rows, i, bots).0, |i| half_anchor(rows, i, bots))
    }

    /// A tree's lines for row `at` of rows this deep: anchor, where a row's picture or name starts; half, half the
    /// height of what its children hang from (the Inbox's Running rows use it too).
    pub fn of_depths(depths: &[usize], at: usize, anchor: impl Fn(usize) -> f32, half: impl Fn(usize) -> f32) -> Self {
        let depth = depths[at];
        let mut downs = Vec::new();
        for level in 1..=depth {
            // (the ancestor at level-1 this line hangs from: the nearest row above at that depth)
            let Some(parent) = (0..at).rev().find(|&i| depths[i] == level - 1) else { continue };
            let continuing = depths[at + 1..].iter().take_while(|&&d| d >= level).any(|&d| d == level);
            let x = anchor(parent) + LINE_X;
            if continuing {
                downs.push((x, Down::Through));
            } else if level == depth {
                downs.push((x, Down::ToMiddle));
            }
        }
        let own = anchor(at);
        let stem = depths.get(at + 1).filter(|&&next| next == depth + 1).map(|_| (own + LINE_X, half(at) + 1.));
        Self { downs, stem, corner_end: own - 4. }
    }

    pub fn pages(depths: &[usize], i: usize) -> Self {
        Self::of_depths(depths, i, |j| anchor_x(depths[j]), |_| HALF_TEXT)
    }

    /// Files already supplies each ancestor's sibling flag. Avoid scanning all
    /// preceding rows again for every entry in a large open folder.
    pub fn branch(passing: &[bool], last: bool, children: bool, half: f32) -> Self {
        let depth = passing.len();
        let mut downs = Vec::new();
        for level in 0..depth {
            let x = anchor_x(level) + LINE_X;
            if passing.get(level + 1).copied().unwrap_or(!last) {
                downs.push((x, Down::Through));
            } else if level + 1 == depth {
                downs.push((x, Down::ToMiddle));
            }
        }
        let own = anchor_x(depth);
        Self { downs, stem: children.then_some((own + LINE_X, half + 1.)), corner_end: own - 4. }
    }

    /// The pieces of line crossing a row this tall (its space above it included), from that space's top.
    pub fn segments(&self, height: f32) -> Vec<Piece> {
        let total = SPACE + height;
        let middle = SPACE + height / 2.;
        let mut out = Vec::new();
        for (x, down) in &self.downs {
            match down {
                Down::Through => out.push(Piece { x: *x, y: 0., w: 1., h: total }),
                Down::ToMiddle => {
                    out.push(Piece { x: *x, y: 0., w: 1., h: middle + 1. });
                    out.push(Piece { x: x + 1., y: middle, w: (self.corner_end - x - 1.).max(2.), h: 1. });
                }
            }
        }
        if let Some((x, below)) = self.stem {
            let top = middle + below;
            out.push(Piece { x, y: top, w: 1., h: (total - top).max(0.) });
        }
        out
    }
}

/// A piece of a tree's line: where it is in its row, and its size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Piece {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(depths: &[usize]) -> Vec<SidebarRow> {
        depths
            .iter()
            .map(|&depth| SidebarRow {
                host: String::new(),
                chat: Default::default(),
                depth,
                dot: crate::desktop::Dot::Inactive,
                dead: false,
                unsaved: false,
                asleep: false,
            })
            .collect()
    }

    #[test]
    fn sidebar_measures_match_the_shared_tokens() {
        let tokens: serde_json::Value = serde_json::from_str(include_str!("../../../schema/tokens/base.tokens.json")).unwrap();
        let value = |name: &str| tokens["rows"][name]["$value"]["value"].as_f64().unwrap() as f32;
        assert_eq!(ROW, value("row") + 2. * value("pad"));
        for (name, actual) in [
            ("space", SPACE), ("margin", MARGIN), ("pad-h", PAD_H), ("start", START), ("end", END),
            ("gap", GAP), ("indent", INDENT), ("bot", BOT_ROW), ("bot-start", BOT_START),
            ("header-start", HEADER_START), ("header-top", HEADER_TOP),
        ] {
            assert_eq!(actual, value(name), "{name}");
        }
    }

    #[test]
    fn file_and_page_guides_match_across_nested_siblings() {
        let depths = [0, 1, 2, 1, 2, 0];
        let flags: &[&[bool]] = &[&[], &[true], &[true, true], &[true], &[true, false], &[]];
        for (i, passing) in flags.iter().enumerate() {
            let file = Geometry::branch(passing, i != 1 && i != 0, matches!(i, 0 | 1 | 3), HALF_TEXT);
            let page = Geometry::pages(&depths, i);
            assert!(file.downs == page.downs, "row {i}");
            assert_eq!(file.stem, page.stem);
            assert_eq!(file.corner_end, page.corner_end);
        }
    }

    #[test]
    fn only_a_parents_last_child_gets_the_corner() {
        let list = rows(&[0, 1, 1, 2, 1]);
        // (the Bot: a stem from under its picture)
        assert!(Geometry::of(&list, 0, true).stem.is_some());
        // (a middle child: the line goes through it)
        assert!(Geometry::of(&list, 1, true).downs == vec![(MARGIN + PAD_H + BOT_START + LINE_X, Down::Through)]);
        // (a grandchild, last of its parent, under a child with a sibling after: through for the outer, corner inner)
        let g = Geometry::of(&list, 3, true);
        assert_eq!(g.downs.len(), 2);
        assert!(g.downs[0].1 == Down::Through && g.downs[1].1 == Down::ToMiddle);
        // (the last child: its corner)
        assert!(Geometry::of(&list, 4, true).downs[0].1 == Down::ToMiddle);
    }
}
