use std::{
    ops::Range,
    rc::Rc,
    sync::{Arc, Mutex},
};

use gpui::{
    point, px, quad, App, BorderStyle, Bounds, CursorStyle, Edges, Element, ElementId,
    GlobalElementId, Half, HighlightStyle, Hitbox, HitboxBehavior, InspectorElementId,
    LayoutId, MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, StyledText, TextLayout,
    Window,
};

use crate::{global_state::GlobalState, input::Selection, text::node::LinkMark, ActiveTheme};

/// A inline element used to render a inline text and support selectable.
///
/// All text in TextView (including the CodeBlock) used this for text rendering.
pub(super) struct Inline {
    id: ElementId,
    text: SharedString,
    links: Rc<Vec<(Range<usize>, LinkMark)>>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    /// (Baude) the ranges drawn in the code font: inline `code`.
    mono: Vec<Range<usize>>,
    styled_text: StyledText,
    in_table: bool,

    state: Arc<Mutex<InlineState>>,
}

/// The inline text state, used RefCell to keep the selection state.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct InlineState {
    hovered_index: Option<usize>,
    /// The text that actually rendering, matched with selection.
    pub(super) text: SharedString,
    pub(super) selection: Option<Selection>,
}

impl InlineState {
    /// A state of its own with the same text, nothing selected or hovered (a parse taken by another view).
    pub(crate) fn fresh(state: &Arc<Mutex<InlineState>>) -> Arc<Mutex<InlineState>> {
        let text = state.lock().map(|s| s.text.clone()).unwrap_or_default();
        Arc::new(Mutex::new(InlineState { hovered_index: None, text, selection: None }))
    }

    /// Save actually rendered text for selected text to use.
    pub(crate) fn set_text(&mut self, text: SharedString) {
        self.text = text;
    }
}

impl Inline {
    pub(super) fn new(
        id: impl Into<ElementId>,
        state: Arc<Mutex<InlineState>>,
        links: Vec<(Range<usize>, LinkMark)>,
        highlights: Vec<(Range<usize>, HighlightStyle)>,
    ) -> Self {
        let text = state.lock().unwrap().text.clone();
        Self {
            id: id.into(),
            links: Rc::new(links),
            highlights,
            mono: Vec::new(),
            in_table: false,
            text: text.clone(),
            styled_text: StyledText::new(text),
            state,
        }
    }

    pub(super) fn table_cell(mut self, in_table: bool) -> Self {
        self.in_table = in_table;
        self
    }

    /// (Baude) These ranges drawn in the code font (inline `code`: a highlight can't change the font).
    pub(super) fn mono(mut self, ranges: Vec<Range<usize>>) -> Self {
        self.mono = ranges;
        self
    }

    /// Get link at given mouse position.
    fn link_for_position(
        layout: &TextLayout,
        links: &Vec<(Range<usize>, LinkMark)>,
        position: Point<Pixels>,
    ) -> Option<LinkMark> {
        let offset = layout.index_for_position(position).ok()?;
        for (range, link) in links.iter() {
            if range.contains(&offset) {
                return Some(link.clone());
            }
        }

        None
    }

    /// Paint selected bounds for debug.
    #[allow(unused)]
    fn paint_selected_bounds(&self, bounds: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        window.paint_quad(gpui::PaintQuad {
            bounds,
            background: cx.theme().blue.alpha(0.01).into(),
            corner_radii: gpui::Corners::default(),
            border_color: gpui::transparent_black(),
            border_style: BorderStyle::default(),
            border_widths: gpui::Edges::all(px(0.)),
        });
    }

    fn layout_selections(
        &self,
        text_layout: &TextLayout,
        window: &mut Window,
        cx: &mut App,
    ) -> (bool, bool, Option<Selection>) {
        let Some(text_view_state) = GlobalState::global(cx).text_view_state() else {
            return (false, false, None);
        };

        let text_view_state = text_view_state.read(cx);
        // (under a selection shared across views: from its start to its end in reading order, whatever view each is in)
        if text_view_state.is_shared {
            let Some(drag) = super::hooks::shared_selection(window.window_handle().window_id()) else { return (true, false, None) };
            let (a, b) = (drag.anchor, drag.head);
            let (a, b) = if (a.y, a.x) <= (b.y, b.x) { (a, b) } else { (b, a) };
            // (kept to its pane's columns: a conversation beside it not shaded)
            let lane = super::hooks::shared_lane(window.window_handle().window_id());
            let line_height = window.line_height();
            // (what's in sight only: a box scrolled past its cap has lines laid out but clipped. All of it out of
            // sight, or none of its lines among the drag's: nothing of it, not a letter looked at)
            let shown = text_view_state.selection_bounds.unwrap_or_else(|| window.content_mask().bounds);
            let laid = text_layout.bounds();
            let from_margin = drag.include_margin_line && drag.anchor.y > drag.head.y
                && in_margin(drag.anchor.x, laid.left(), self.in_table.then(|| text_view_state.bounds.left()));
            if laid.bottom() <= shown.top() || laid.top() >= shown.bottom() || laid.bottom() <= a.y || laid.top() > b.y {
                return (true, false, None);
            }
            let mut selection: Option<Selection> = None;
            let mut offset = 0;
            for c in self.text.chars() {
                let next = offset + c.len_utf8();
                if let Some(pos) = text_layout.position_for_index(offset)
                    && pos.y + line_height > shown.top()
                    && pos.y < shown.bottom()
                {
                    let width = text_layout
                        .position_for_index(next)
                        .filter(|n| n.y == pos.y)
                        .map_or(line_height.half(), |n| n.x - pos.x);
                    if in_flow(pos, width, a, b, line_height, from_margin) && lane.is_none_or(|(l, r)| pos.x >= l && pos.x < r) {
                        selection.get_or_insert((offset..offset).into()).end = next;
                    }
                }
                offset = next;
            }
            return (true, selection.is_some(), selection);
        }
        let is_selectable = text_view_state.is_selectable();
        if !text_view_state.has_selection() {
            return (is_selectable, false, None);
        }

        let line_height = window.line_height();
        let selection_bounds = text_view_state.selection_bounds();

        // Use for debug selection bounds
        // self.paint_selected_bounds(selection_bounds, window, cx);

        let mut selection: Option<Selection> = None;
        let mut offset = 0;
        let mut chars = self.text.chars().peekable();
        while let Some(c) = chars.next() {
            let Some(pos) = text_layout.position_for_index(offset) else {
                offset += c.len_utf8();
                continue;
            };

            let mut char_width = line_height.half();
            if let Some(next_pos) = text_layout.position_for_index(offset + 1) {
                if next_pos.y == pos.y {
                    char_width = next_pos.x - pos.x;
                }
            }

            if point_in_text_selection(pos, char_width, &selection_bounds, line_height) {
                if selection.is_none() {
                    selection = Some((offset..offset).into());
                }

                let next_offset = offset + c.len_utf8();
                selection.as_mut().unwrap().end = next_offset;
            }

            offset += c.len_utf8();
        }

        (true, true, selection)
    }

    /// Paint the selection background.
    fn paint_selection(
        selection: &Selection,
        text_layout: &TextLayout,
        bounds: &Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        Self::paint_range(selection.start, selection.end, cx.theme().selection, text_layout, bounds, window);
    }

    /// A stretch of the text (bytes start..end) shaded in colour, line by line as a selection is.
    fn paint_range(
        start: usize,
        end: usize,
        colour: gpui::Hsla,
        text_layout: &TextLayout,
        bounds: &Bounds<Pixels>,
        window: &mut Window,
    ) {
        let mut start = start;
        let mut end = end;
        if end < start {
            std::mem::swap(&mut start, &mut end);
        }
        let Some(start_position) = text_layout.position_for_index(start) else {
            return;
        };
        let Some(end_position) = text_layout.position_for_index(end) else {
            return;
        };

        let line_height = text_layout.line_height();
        if start_position.y == end_position.y {
            window.paint_quad(quad(
                Bounds::from_corners(
                    start_position,
                    point(end_position.x, end_position.y + line_height),
                ),
                px(0.),
                colour,
                Edges::default(),
                gpui::transparent_black(),
                BorderStyle::default(),
            ));
        } else {
            window.paint_quad(quad(
                Bounds::from_corners(
                    start_position,
                    point(bounds.right(), start_position.y + line_height),
                ),
                px(0.),
                colour,
                Edges::default(),
                gpui::transparent_black(),
                BorderStyle::default(),
            ));

            if end_position.y > start_position.y + line_height {
                window.paint_quad(quad(
                    Bounds::from_corners(
                        point(bounds.left(), start_position.y + line_height),
                        point(bounds.right(), end_position.y),
                    ),
                    px(0.),
                    colour,
                    Edges::default(),
                    gpui::transparent_black(),
                    BorderStyle::default(),
                ));
            }

            window.paint_quad(quad(
                Bounds::from_corners(
                    point(bounds.left(), end_position.y),
                    point(end_position.x, end_position.y + line_height),
                ),
                px(0.),
                colour,
                Edges::default(),
                gpui::transparent_black(),
                BorderStyle::default(),
            ));
        }
    }
}

impl Element for Inline {
    type RequestLayoutState = ();
    type PrepaintState = Hitbox;

    fn id(&self) -> Option<ElementId> {
        Some(self.id.clone())
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        global_element_id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let text_style = window.text_style();

        let mut runs = Vec::new();
        let mut ix = 0;
        for (range, highlight) in self.highlights.iter() {
            if ix < range.start {
                runs.push(text_style.clone().to_run(range.start - ix));
            }
            runs.push(text_style.clone().highlight(*highlight).to_run(range.len()));
            ix = range.end;
        }
        if ix < self.text.len() {
            runs.push(text_style.to_run(self.text.len() - ix));
        }
        // (inline code in the code font: its runs split where a code range starts or ends, those inside it given it)
        if !self.mono.is_empty() {
            let family = cx.theme().mono_font_family.clone();
            let mut split = Vec::with_capacity(runs.len() + 2 * self.mono.len());
            let mut at = 0;
            for run in runs {
                let end = at + run.len;
                let mut cuts: Vec<usize> = self
                    .mono
                    .iter()
                    .flat_map(|r| [r.start, r.end])
                    .filter(|&c| c > at && c < end)
                    .collect();
                cuts.sort_unstable();
                cuts.dedup();
                let mut from = at;
                for to in cuts.into_iter().chain(std::iter::once(end)) {
                    let mut piece = run.clone();
                    piece.len = to - from;
                    if self.mono.iter().any(|r| r.start <= from && to <= r.end) {
                        piece.font.family = family.clone();
                    }
                    split.push(piece);
                    from = to;
                }
                at = end;
            }
            runs = split;
        }

        self.styled_text = StyledText::new(self.text.clone()).with_runs(runs);
        let (layout_id, _) =
            self.styled_text
                .request_layout(global_element_id, inspector_id, window, cx);

        (layout_id, ())
    }

    fn prepaint(
        &mut self,
        id: Option<&GlobalElementId>,
        inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        self.styled_text
            .prepaint(id, inspector_id, bounds, &mut (), window, cx);

        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        hitbox
    }

    fn paint(
        &mut self,
        global_id: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        let current_view = window.current_view();
        let hitbox = prepaint;
        let mut state = self.state.lock().unwrap();

        let text_layout = self.styled_text.layout().clone();
        self.styled_text
            .paint(global_id, None, bounds, &mut (), &mut (), window, cx);

        // layout selections
        let (is_selectable, is_selection, selection) =
            self.layout_selections(&text_layout, window, cx);

        state.selection = selection;
        // (a word asked for under a point in it (a double-click): its ends found, the view drawn again to shade it)
        // (only a view under the shared selection: what it finds is what that selection shades)
        if let Some((at, whole)) = GlobalState::global(cx)
            .text_view_state()
            .is_some_and(|s| s.read(cx).is_shared)
            .then(|| super::hooks::word_asked_in(window.window_handle().window_id(), &bounds))
            .flatten()
        {
            if let Some(ends) = word_ends(&self.text, &text_layout, at, whole, window.line_height()) {
                super::hooks::word_found(window.window_handle().window_id(), ends);
            }
            cx.notify(current_view);
        }
        // (under a shared selection: what's selected of it kept, for the copy across views)
        if let Some(sel) = &state.selection
            && sel.start < sel.end
            && GlobalState::global(cx).text_view_state().is_some_and(|s| s.read(cx).is_shared)
            && let Some(text) = self.text.get(sel.start..sel.end)
        {
            // (its top as it's seen: a box scrolled shows its lines from its own top, not its text's)
            let top = if GlobalState::global(cx).text_view_state().is_some_and(|s| s.read(cx).selection_bounds.is_some()) {
                bounds.top()
            } else {
                bounds.top().max(window.content_mask().bounds.top())
            };
            super::hooks::add_piece(window.window_handle().window_id(), top, text.to_owned());
        }

        if is_selection || is_selectable {
            window.set_cursor_style(CursorStyle::IBeam, &hitbox);
        }

        // link cursor pointer
        let mouse_position = window.mouse_position();
        if let Some(_) = Self::link_for_position(&text_layout, &self.links, mouse_position) {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        }

        // (the words looked for (find), each match in found's tint, the current one's stronger: hooks::set_find)
        if let Some(marks) = super::hooks::find_marks(window.window_handle().window_id()) {
            let current_here = marks.current_in.is_some_and(|b| b.contains(&bounds.origin) || b.contains(&point(bounds.left(), bounds.bottom() - px(1.))));
            for (start, end) in occurrences(&self.text, &marks.words) {
                let current = current_here && super::hooks::next_in_current(window.window_handle().window_id()) == marks.current_n;
                Self::paint_range(start, end, if current { marks.current } else { marks.found }, &text_layout, &bounds, window);
            }
        }
        if let Some(selection) = &state.selection {
            Self::paint_selection(selection, &text_layout, &bounds, window, cx);
        }

        // mouse move, update hovered link (only where there are links: a code box's every move would draw the chat again)
        if !self.links.is_empty() { window.on_mouse_event({
            let hitbox = hitbox.clone();
            let text_layout = text_layout.clone();
            let mut hovered_index = state.hovered_index;
            move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() || !hitbox.is_hovered(window) {
                    return;
                }

                let current = hovered_index;
                let updated = text_layout.index_for_position(event.position).ok();
                //  notify update when hovering over different links
                if current != updated {
                    hovered_index = updated;
                    cx.notify(current_view);
                }
            }
        });
        }

        // (a link right-clicked: the app's menu for it, if it has one (a file's))
        if !self.links.is_empty() {
            window.on_mouse_event({
                let links = self.links.clone();
                let text_layout = text_layout.clone();
                move |event: &gpui::MouseDownEvent, phase, window, cx| {
                    if event.button != gpui::MouseButton::Right || !bounds.contains(&event.position) || !phase.bubble() {
                        return;
                    }
                    if let Some(link) = Self::link_for_position(&text_layout, &links, event.position)
                        && super::hooks::link_menu(&link.url, event.position, window, cx)
                    {
                        cx.stop_propagation();
                    }
                }
            });
        }

        if !is_selection {
            // click to open link
            window.on_mouse_event({
                let links = self.links.clone();
                let text_layout = text_layout.clone();

                move |event: &MouseUpEvent, phase, window, cx| {
                    if !bounds.contains(&event.position) || !phase.bubble() {
                        return;
                    }

                    if let Some(link) =
                        Self::link_for_position(&text_layout, &links, event.position)
                    {
                        cx.stop_propagation();
                        // (the app's own links, a file's at its line, opened by it; anything else as an address)
                        if !super::hooks::open_link(&link.url, window, cx) {
                            cx.open_url(&link.url);
                        }
                    }
                }
            });
        }
    }
}

/// The word in text under a window point (whole: the whole paragraph, all of text), as its ends' window points
/// (in_flow's: its first letter's middle after the first, its last's before the second); a space or a mark under it
/// is a word of its own.
fn word_ends(
    text: &str,
    layout: &TextLayout,
    at: Point<Pixels>,
    whole: bool,
    line_height: Pixels,
) -> Option<(Point<Pixels>, Point<Pixels>)> {
    let index = match layout.index_for_position(at) {
        Ok(i) | Err(i) => i.min(text.len()),
    };
    let wordy = |c: char| c.is_alphanumeric() || c == '_';
    // (the letter under it: the one starting at index, else the one before the end)
    let (start_of, under) = text[..].char_indices().take_while(|(i, _)| *i <= index).last().or_else(|| text.char_indices().next())?;
    let mut start = start_of;
    let mut end = start_of + under.len_utf8();
    if whole {
        start = 0;
        end = text.len();
    } else if wordy(under) {
        start = text[..start].char_indices().rev().take_while(|(_, c)| wordy(*c)).last().map_or(start, |(i, _)| i);
        end += text[end..].char_indices().take_while(|(_, c)| wordy(*c)).map(|(_, c)| c.len_utf8()).sum::<usize>();
    }
    let first = layout.position_for_index(start)?;
    let last_start = text[..end].char_indices().last().map_or(start, |(i, _)| i);
    let last = layout.position_for_index(last_start)?;
    let last_w = layout.position_for_index(end).filter(|n| n.y == last.y).map_or(line_height.half(), |n| n.x - last.x);
    let half = line_height.half();
    Some((Point::new(first.x + px(1.), first.y + half), Point::new(last.x + last_w - px(1.), last.y + half)))
}

/// Where words are in text (bytes), any case, as a chat's find counts them (client_core::find::occurrences).
fn occurrences(text: &str, words: &str) -> Vec<(usize, usize)> {
    let words = words.trim();
    if words.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    let needle = words.to_lowercase();
    let (hay, needle) = if lower.len() == text.len() { (lower.as_str(), needle) } else { (text, words.to_owned()) };
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = hay[from..].find(&needle) {
        let start = from + at;
        out.push((start, start + needle.len()));
        from = start + needle.len().max(1);
    }
    out
}

/// A press in one column is not a margin press beside every following cell.
fn in_margin(x: Pixels, left: Pixels, table_left: Option<Pixels>) -> bool {
    x <= table_left.unwrap_or(left)
}

/// Whether a character drawn at pos (this wide, its line this tall) is between a and b in reading order: on a's line
/// from a on, on b's line up to b, every line between whole.
fn in_flow(pos: Point<Pixels>, width: Pixels, a: Point<Pixels>, b: Point<Pixels>, line_height: Pixels, from_margin: bool) -> bool {
    let middle = pos.x + width.half();
    let bottom = pos.y + line_height;
    if bottom <= a.y || pos.y > b.y {
        return false;
    }
    let on_a = pos.y <= a.y && a.y < bottom;
    let on_b = pos.y <= b.y && b.y < bottom;
    // (both on this line: between them, whichever way the drag went along it)
    if on_a && on_b {
        return middle >= a.x.min(b.x) && middle <= a.x.max(b.x);
    }
    (!on_a || middle >= a.x) && (!on_b || from_margin || middle <= b.x)
}

/// Check if a `pos` is within a `bounds`, considering multi-line selections.
fn point_in_text_selection(
    pos: Point<Pixels>,
    char_width: Pixels,
    bounds: &Bounds<Pixels>,
    line_height: Pixels,
) -> bool {
    let top = bounds.top();
    let bottom = bounds.bottom();
    let left = bounds.left();
    let right = bounds.right();

    // Out of the vertical bounds
    if pos.y + line_height < top || pos.y >= bottom {
        return false;
    }

    let single_line = (bottom - top) <= line_height;
    if single_line {
        // If it's a single line selection, just check horizontal bounds
        return pos.x + char_width.half() >= left && pos.x + char_width.half() <= right;
    }

    let is_above = pos.y <= top;
    let is_below = pos.y + line_height >= bottom;

    if is_above {
        return pos.x + char_width.half() >= left;
    } else if is_below {
        return pos.x + char_width.half() <= right;
    } else {
        return true;
    }
}

#[cfg(test)]
mod tests {
    use super::point_in_text_selection;
    use gpui::{point, px, size, Bounds};

    #[test]
    fn pressing_in_the_first_column_is_not_a_margin_press_in_the_second() {
        for left in [px(20.), px(140.)] {
            assert!(!super::in_margin(px(60.), left, Some(px(10.))));
            assert!(super::in_margin(px(5.), left, Some(px(10.))));
        }
        assert!(super::in_margin(px(60.), px(80.), None));
    }

    #[test]
    fn upward_margin_selection_includes_the_anchor_line_only() {
        let start = point(px(4.), px(5.));
        let end = point(px(4.), px(45.));
        let hit = |y, margin| super::in_flow(point(px(80.), px(y)), px(8.), start, end, px(20.), margin);
        assert!(hit(0., true));
        assert!(hit(20., true));
        assert!(hit(40., true));
        assert!(!hit(60., true));
        assert!(!hit(40., false));
        // A small vertical movement on the same display line keeps horizontal selection.
        assert!(!super::in_flow(point(px(80.), px(40.)), px(8.), point(px(35.), px(42.)), end, px(20.), true));
    }

    #[test]
    fn test_point_in_text_selection() {
        let line_height = px(20.);
        let char_width = px(10.);
        let bounds = Bounds {
            origin: point(px(50.), px(50.)),
            size: size(px(100.), px(100.)),
        };

        // First line but haft line height, true
        // | p --------|
        // | selection |
        // |-----------|
        assert!(point_in_text_selection(
            point(px(50.), px(40.)),
            char_width,
            &bounds,
            line_height
        ));

        // First line in selection, true
        // | p --------|
        // | selection |
        // |-----------|
        assert!(point_in_text_selection(
            point(px(50.), px(50.)),
            char_width,
            &bounds,
            line_height
        ));
        // First line, but left out of selection, false
        // p |-----------|
        //   | selection |
        //   |-----------|
        assert!(!point_in_text_selection(
            point(px(40.), px(50.)),
            char_width,
            &bounds,
            line_height
        ));
        // First line but right out of selection, true
        // |-----------| p
        // | selection |
        // |-----------|
        assert!(point_in_text_selection(
            point(px(160.), px(50.)),
            char_width,
            &bounds,
            line_height
        ));

        // Middle line in selection, true
        // |-----------|
        // |     p     |
        // |-----------|
        assert!(point_in_text_selection(
            point(px(100.), px(70.)),
            char_width,
            &bounds,
            line_height
        ));
        // Middle line, but left out of selection, true
        //   |-----------|
        // p | selection |
        //   |-----------|
        assert!(point_in_text_selection(
            point(px(40.), px(70.)),
            char_width,
            &bounds,
            line_height
        ));
        // Middle line, but right out of selection, true
        // |-----------|
        // | selection | p
        // |-----------|
        assert!(point_in_text_selection(
            point(px(160.), px(70.)),
            char_width,
            &bounds,
            line_height
        ));

        // Last line in selection, true
        // |-----------|
        // | selection |
        // |------- p -|
        assert!(point_in_text_selection(
            point(px(100.), px(140.)),
            char_width,
            &bounds,
            line_height
        ));
        // Last line, but left out of selection, true
        //
        //   |-----------|
        //   | selection |
        // p |-----------|
        assert!(point_in_text_selection(
            point(px(40.), px(140.)),
            char_width,
            &bounds,
            line_height
        ));
        // Last line, but right out of selection, false
        // |-----------|
        // | selection |
        // |-----------| p
        assert!(!point_in_text_selection(
            point(px(160.), px(140.)),
            char_width,
            &bounds,
            line_height
        ));

        // Out of vertical bounds (top), false
        //       p
        // |-----------|
        // | selection |
        // |-----------|
        assert!(!point_in_text_selection(
            point(px(100.), px(20.)),
            char_width,
            &bounds,
            line_height
        ));
        // Out of vertical bounds (bottom), false
        // |-----------|
        // | selection |
        // |-----------|
        //       p
        assert!(!point_in_text_selection(
            point(px(100.), px(160.)),
            char_width,
            &bounds,
            line_height
        ));
    }
}
