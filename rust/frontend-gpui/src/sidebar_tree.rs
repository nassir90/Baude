//! The sessions list's measures (schema/tokens rows.*, gap.avatar…, as GTK's .session-sidebar rows) and its tree's
//! lines: one joined L per parent, down from under its picture or name to its last child's middle,
//! then a corner across to it. Drawn in pieces, each row the part that crosses it.

use client_core::desktop::SidebarRow;
use gpui::{InteractiveElement, StatefulInteractiveElement, AnyElement, IntoElement, ParentElement, Div, Hsla, Styled, div, px};

pub const FOLD_SIZE: f32 = 20.;

/// Shared disclosure button for Baude’s group headings and Record’s drawer.
/// GPUI activates focused click handlers with Space or Enter.
pub fn fold_button(id: impl Into<gpui::ElementId>, folded: bool, ink: Hsla) -> gpui::Stateful<Div> {
    let action = client_core::copy::say(if folded { "common.expand" } else { "common.collapse" }, &[]);
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(action.clone())
        .tab_index(0)
        .size(px(FOLD_SIZE))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .cursor_pointer()
        .hover(move |s| s.bg(ink.opacity(0.08)))
        .focus_visible(move |s| s.opacity(1.).bg(ink.opacity(0.14)))
        .child(crate::ui::tinted(
            if folded { "adwaita/pan-end-symbolic.svg" } else { "adwaita/pan-down-symbolic.svg" }, ink,
        ))
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(action.clone()).build(window, cx))
}

/// A muted warning sign at a row's end; said: its tip, and what a screen reader says.
pub fn warning_mark(id: impl Into<gpui::ElementId>, said: String, color: Hsla) -> gpui::Stateful<Div> {
    div().id(id).role(gpui::Role::Image).aria_label(said.clone())
        .tooltip(move |window, cx| gpui_kit::tooltip::Tooltip::new(said.clone()).build(window, cx))
        .child(gpui_kit::Icon::empty().path("adwaita/dialog-warning-symbolic.svg")
            .size(gpui_kit::icon_pixels(14.)).text_color(color))
}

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
const LINE_X: f32 = 5.;
/// Half a name's line, for where a line leaves from under it.
pub const HALF_TEXT: f32 = 9.;

/// Start of a compact line inside its horizontal padding.
pub fn start(depth: usize) -> f32 {
    START + depth as f32 * INDENT
}

pub fn anchor_x(depth: usize) -> f32 {
    MARGIN + PAD_H + start(depth)
}

/// Keep the inter-row gap inside the lines, outside the highlight.
pub fn wrap(inner: AnyElement, segments: Vec<Div>) -> AnyElement {
    div().relative().pt(px(SPACE)).px(px(MARGIN)).child(inner).children(segments).into_any_element()
}

/// Single-line content. The caller owns selection and input handlers.
pub fn line(depth: usize) -> Div {
    div().flex().items_center().min_w_0().h(px(ROW)).pl(px(PAD_H + start(depth))).pr(px(PAD_H + END)).gap(px(GAP))
}

/// Where a row's tree lines go.
pub struct Geometry {
    /// The lines down through it: (x, full height, or only to its middle with a corner to it).
    downs: Vec<(f32, Down)>,
    /// A line leaving from under its own picture or name, for its children: from that far down.
    stem: Option<(f32, f32)>,
    /// Where its corner ends: just short of its line's start.
    corner_end: f32,
}

#[derive(PartialEq)]
enum Down {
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

    /// The pieces of line crossing a row of no set height, its own middle (its first line's) `middle` down: the
    /// lines through it to its foot whatever its height.
    pub fn segments_filling(&self, middle: f32, colour: Hsla) -> Vec<Div> {
        let bar = |x: f32| div().absolute().left(px(x)).w(px(1.)).bg(colour);
        let mut out = Vec::new();
        for (x, down) in &self.downs {
            match down {
                Down::Through => out.push(bar(*x).top_0().bottom_0()),
                Down::ToMiddle => {
                    out.push(bar(*x).top_0().h(px(middle + 1.)));
                    out.push(
                        div().absolute().left(px(x + 1.)).top(px(middle)).h(px(1.))
                            .w(px((self.corner_end - x - 1.).max(2.))).bg(colour),
                    );
                }
            }
        }
        if let Some((x, below)) = self.stem {
            out.push(bar(x).top(px(middle + below)).bottom_0());
        }
        out
    }

    /// The pieces of line crossing a row this tall (its space above it included), in colour.
    pub fn segments(&self, height: f32, colour: Hsla) -> Vec<Div> {
        let total = SPACE + height;
        let middle = SPACE + height / 2.;
        let bar = |x: f32, y: f32, w: f32, h: f32| {
            div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h)).bg(colour)
        };
        let mut out = Vec::new();
        for (x, down) in &self.downs {
            match down {
                Down::Through => out.push(bar(*x, 0., 1., total)),
                Down::ToMiddle => {
                    out.push(bar(*x, 0., 1., middle + 1.));
                    out.push(bar(x + 1., middle, (self.corner_end - x - 1.).max(2.), 1.));
                }
            }
        }
        if let Some((x, below)) = self.stem {
            let top = middle + below;
            out.push(bar(x, top, 1., (total - top).max(0.)));
        }
        out
    }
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
                dot: client_core::desktop::Dot::Inactive,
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

    /// A screen reader is told what the sign is about, as its tip says.
    #[gpui::test]
    fn a_warning_mark_says_its_tip(cx: &mut gpui::TestAppContext) {
        struct Row;
        impl gpui::Render for Row {
            fn render(&mut self, _: &mut gpui::Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
                div().child(super::warning_mark("mark", "Unsent changes to Plan.".into(), gpui::black()))
            }
        }
        cx.update(gpui_kit::init);
        let (_, cx) = cx.add_window_view(|_, _| Row);
        cx.simulate_accessibility_activation();
        let tree = cx.update(|window, _| window.debug_a11y_tree_json()).expect("a tree");
        assert!(tree.contains("Unsent changes to Plan."), "{tree}");
        assert!(tree.to_lowercase().contains("image"), "{tree}");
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
