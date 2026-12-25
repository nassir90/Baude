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

use super::pills::{Moves, Pill, PlacedPill, place_pills};

/// A soft wrap has two caret positions. A range ending at the break uses
/// the preceding line end. The first selected glyph belongs to the new line.
pub(super) fn glyph_start(layout: &TextLayout, offset: usize, ch: char) -> Option<Point<Pixels>> {
    glyph_span(layout, offset, ch).map(|(start, _)| start)
}

/// Where the first line drawn ends: at the text's first newline, or where it wraps before that.
fn first_line_end(layout: &TextLayout, text: &str) -> Option<Pixels> {
    let top = layout.position_for_index(0)?.y;
    let line = text.split('\n').next().unwrap_or_default();
    let ends: Vec<usize> = line.char_indices().map(|(i, _)| i).chain([line.len()]).collect();
    let on = ends.partition_point(|&i| layout.position_for_index(i).is_some_and(|at| at.y <= top));
    layout.position_for_index(*ends.get(on.checked_sub(1)?)?).map(|at| at.x)
}

pub(super) fn glyph_span(layout: &TextLayout, offset: usize, ch: char) -> Option<(Point<Pixels>, Option<Point<Pixels>>)> {
    let pos = layout.position_for_index(offset)?;
    let next = layout.position_for_index(offset + ch.len_utf8());
    Some((match next {
        Some(next) if next.y > pos.y && ch != '\n' => point(layout.bounds().left(), next.y),
        _ => pos,
    }, next))
}

pub(super) struct PictureProbe {
    pub range: Range<usize>,
    pub key: u64,
    pub show: Box<dyn FnOnce(crate::thumbnail::Visit, &mut Window, &mut App)>,
}

/// A inline element used to render a inline text and support selectable.
///
/// All text in TextView (including the CodeBlock) used this for text rendering.
pub(super) struct Inline {
    cell: Option<super::CellAt>,
    /// What of its cell's words isn't in its text, in order.
    cuts: Vec<Range<usize>>,
    /// Its links those are of, by what's copied for each.
    copies: Vec<super::pills::Copies>,
    probes: Vec<PictureProbe>,
    id: ElementId,
    text: SharedString,
    links: Rc<Vec<(Range<usize>, LinkMark)>>,
    highlights: Vec<(Range<usize>, HighlightStyle)>,
    /// (Baude) the ranges drawn in the code font: inline `code`.
    mono: Vec<Range<usize>>,
    styled_text: StyledText,
    in_table: bool,
    /// (Baude) its links drawn as pills: as they're given, then as they're laid out.
    pills: Vec<(Range<usize>, Pill)>,
    placed: Vec<PlacedPill>,
    /// Who's told of what's done to its names (LinkMark::named).
    names: Option<super::Names>,
    /// Where its text's places went as they were written into it.
    moves: Option<Rc<Moves>>,
    tips: Vec<gpui::AnyElement>,
    font: Pixels,

    state: Arc<Mutex<InlineState>>,
    /// Its first line's end kept in its state (a code block's, for its corner).
    ends: bool,
}

thread_local! {
    /// The link the pointer was last pressed on, and where.
    static PRESSED: std::cell::RefCell<Option<(Point<Pixels>, SharedString)>> = const { std::cell::RefCell::new(None) };
    /// The name pointed at (its address), as the app's been told, and the text it's in.
    static POINTED: std::cell::RefCell<Option<(SharedString, std::sync::Weak<Mutex<InlineState>>)>> = const { std::cell::RefCell::new(None) };
}

/// The inline text state, used RefCell to keep the selection state.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct InlineState {
    hovered_index: Option<usize>,
    /// The pill last pressed (where it is), until the pointer's off it: its tooltip isn't shown over what it opened.
    pressed_pill: Option<Range<usize>>,
    /// The text that actually rendering, matched with selection.
    pub(super) text: SharedString,
    pub(super) selection: Option<Selection>,
    /// Where its first line ended across the window, as last laid out (a soft wrap ends it too).
    pub(super) first_line_end: Option<Pixels>,
    /// Its pills, and what copying each gives.
    pub(super) pills: Vec<super::pills::Copies>,
}

impl InlineState {
    /// A state of its own with the same text, nothing selected or hovered (a parse taken by another view).
    pub(crate) fn fresh(state: &Arc<Mutex<InlineState>>) -> Arc<Mutex<InlineState>> {
        let text = state.lock().map(|s| s.text.clone()).unwrap_or_default();
        Arc::new(Mutex::new(InlineState { text, ..Default::default() }))
    }

    /// Save actually rendered text for selected text to use.
    pub(crate) fn set_text(&mut self, text: SharedString) {
        self.text = text;
    }

    /// What's selected of it, as it's copied.
    pub(super) fn selected(&self) -> Option<String> {
        let selection = self.selection.as_ref().filter(|s| s.start < s.end)?;
        self.text.get(selection.start..selection.end)?;
        Some(super::pills::copied(&self.text, selection.start..selection.end, &self.pills))
    }
}

pub(crate) struct TableCell {
    pub range: Range<usize>,
    pub text: gpui::SharedString,
    pub layout: TextLayout,
    cuts: Vec<Range<usize>>,
    links: Rc<Vec<(Range<usize>, LinkMark)>>,
}

impl TableCell {
    /// Where a byte of the text drawn is in the cell's words.
    pub(crate) fn written(&self, shown: usize) -> usize {
        self.cuts.iter().fold(shown, |at, cut| if at >= cut.start { at + cut.len() } else { at })
    }

    pub(crate) fn follows(&self, position: Point<Pixels>) -> bool {
        self.layout.bounds().contains(&position)
            && Inline::link_for_position(&self.layout, &self.links, position).is_some()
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
            cell: None,
            cuts: Vec::new(),
            copies: Vec::new(),
            ends: false,
            probes: Vec::new(),
            highlights,
            mono: Vec::new(),
            in_table: false,
            pills: Vec::new(),
            placed: Vec::new(),
            names: None,
            moves: None,
            tips: Vec::new(),
            font: px(0.),
            text: text.clone(),
            styled_text: StyledText::new(text),
            state,
        }
    }

    /// Its first line's end kept in its state as it's laid out.
    pub(super) fn measure_first_line(mut self) -> Self {
        self.ends = true;
        self
    }

    pub(super) fn cell_layout(mut self, cell: Option<super::CellAt>, cuts: Vec<Range<usize>>, copies: Vec<super::pills::Copies>) -> Self {
        (self.cell, self.cuts, self.copies) = (cell, cuts, copies);
        self
    }

    pub(super) fn probes(mut self, probes: Vec<PictureProbe>) -> Self {
        self.probes = probes;
        self
    }

    pub(super) fn table_cell(mut self, in_table: bool) -> Self {
        self.in_table = in_table;
        self
    }

    /// (Baude) These links drawn as pills, in order.
    pub(super) fn pills(mut self, pills: Vec<(Range<usize>, Pill)>) -> Self {
        self.pills = pills;
        self
    }

    /// (Baude) Who's told of what's done to its links that are names.
    pub(super) fn names(mut self, names: Option<super::Names>) -> Self {
        self.names = names;
        self
    }

    /// Its pills written into its text, everything else in it moved with their words.
    fn place(&mut self, style: &gpui::TextStyle, window: &mut Window) {
        if !self.pills.is_empty() {
            let (text, moves, placed) = place_pills(&self.text, std::mem::take(&mut self.pills), style, self.font, window);
            self.text = text.into();
            self.links = Rc::new(self.links.iter().map(|(r, link)| (moves.range(r), link.clone())).collect());
            // (two styles in what's shortened to one number: the first has it)
            let mut to = 0;
            self.highlights = std::mem::take(&mut self.highlights)
                .into_iter()
                .filter_map(|(r, h)| {
                    let r = moves.range(&r);
                    let r = r.start.max(to)..r.end;
                    to = to.max(r.end);
                    (!r.is_empty()).then_some((r, h))
                })
                .collect();
            self.mono.iter_mut().for_each(|r| *r = moves.range(r));
            self.probes.iter_mut().for_each(|p| p.range = moves.range(&p.range));
            self.placed = placed;
            self.moves = Some(Rc::new(moves));
        }
        // (each in its own ink and the text's own letters, whatever its link's in; struck through only where its words are)
        for pill in &self.placed {
            let struck = pill.pill.struck.then_some(gpui::StrikethroughStyle { thickness: px(1.), color: None });
            let (range, words) = (&pill.range, pill.words());
            let mut looks = Vec::with_capacity(self.highlights.len() + 2);
            for (r, h) in self.highlights.drain(..) {
                if r.end <= range.start || range.end <= r.start {
                    looks.push((r, h));
                    continue;
                }
                let mut from = r.start;
                for to in [range.start, words.start, words.end, range.end, r.end] {
                    let to = to.clamp(from, r.end);
                    if to > from {
                        let look = if from < range.start || from >= range.end {
                            h
                        } else if pill.pill.patch.is_none() {
                            // (a plain name: in its own look, what's before and after it in the line's)
                            if words.contains(&from) { h } else {
                                HighlightStyle { color: Some(style.color.opacity(0.6)), background_color: None, underline: None, strikethrough: None, ..h }
                            }
                        } else {
                            let strikethrough = struck.filter(|_| words.contains(&from));
                            HighlightStyle { color: Some(pill.pill.ink), background_color: None, underline: None, strikethrough, ..h }
                        };
                        looks.push((from..to, look));
                        from = to;
                    }
                }
            }
            self.highlights = looks;
            let plain = pill.pill.patch.is_none();
            self.mono = std::mem::take(&mut self.mono).into_iter().flat_map(|r| {
                if r.end <= range.start || range.end <= r.start {
                    return [r, 0..0];
                }
                // (a plain name's words in the letters they were in; nothing else of a pill is code)
                let kept = if plain { r.start.max(words.start)..r.end.min(words.end) } else { 0..0 };
                [kept, 0..0]
            }).filter(|r| !r.is_empty()).collect();
        }
        let mut state = self.state.lock().unwrap();
        state.set_text(self.text.clone());
        state.pills = self.placed.iter().map(PlacedPill::copies).chain(self.copies.iter().cloned()).collect();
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
            let in_lane = |x: Pixels| lane.is_none_or(|(l, r)| x >= l && x < r);
            let line_height = window.line_height();
            // (in a view that scrolls: what's out of sight too)
            if let Some(view) = super::hooks::shared_view(window.window_handle().window_id()) {
                let (laid, shown) = (text_layout.bounds(), window.content_mask().bounds);
                let from_margin = drag.include_margin_line && drag.anchor.y > drag.head.y
                    && in_margin(drag.anchor.x, laid.left(), self.in_table.then(|| text_view_state.bounds.left()));
                // (its column by the box it's in: a wide table's cells go on past it)
                let Some((a, b)) = past_box(a, b, &laid, &shown, view).filter(|_| in_lane(shown.left())) else { return (true, false, None) };
                if laid.bottom() <= a.y || laid.top() > b.y || self.text.is_empty() {
                    return (true, false, None);
                }
                // (gone over from end to end: no letter looked at)
                if a.y < laid.top() && b.y > laid.bottom() {
                    return (true, true, Some((0..self.text.len()).into()));
                }
                let mut selection: Option<Selection> = None;
                for (offset, c) in self.text.char_indices() {
                    let Some((pos, end)) = glyph_span(text_layout, offset, c) else { continue };
                    let width = end.filter(|n| n.y == pos.y).map_or(line_height.half(), |n| n.x - pos.x);
                    if in_flow(pos, width, a, b, line_height, from_margin) {
                        selection.get_or_insert((offset..offset).into()).end = offset + c.len_utf8();
                    }
                }
                return (true, selection.is_some(), selection);
            }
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
                if let Some((pos, end)) = glyph_span(text_layout, offset, c)
                    && pos.y + line_height > shown.top()
                    && pos.y < shown.bottom()
                {
                    let width = end
                        .filter(|n| n.y == pos.y)
                        .map_or(line_height.half(), |n| n.x - pos.x);
                    if in_flow(pos, width, a, b, line_height, from_margin) && in_lane(pos.x) {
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
            let Some((pos, end)) = glyph_span(text_layout, offset, c) else {
                offset += c.len_utf8();
                continue;
            };

            let mut char_width = line_height.half();
            if let Some(next_pos) = end {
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
        &self,
        selection: &Selection,
        text_layout: &TextLayout,
        bounds: &Bounds<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.paint_range(selection.start, selection.end, cx.theme().selection, text_layout, bounds, window);
    }

    /// A stretch of the text (bytes start..end) shaded in colour, line by line as a selection is.
    fn paint_range(
        &self,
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
        let Some(start_position) = self.text.get(start..end).and_then(|s| s.chars().next()).and_then(|ch| glyph_start(text_layout, start, ch)) else {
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

/// The text's runs: its highlights, and what's between them as text_style has it. White space between two is drawn as one
/// of them if that only colours it: nobody sees a space's colour, and a run each time the colour changes is shaped by
/// itself, so highlighted code took about twice the shaping it needed.
fn text_runs(text: &str, highlights: &[(Range<usize>, HighlightStyle)], text_style: &gpui::TextStyle) -> Vec<gpui::TextRun> {
    let only_colours = |h: &HighlightStyle| HighlightStyle { color: None, ..*h } == HighlightStyle::default();
    // (as many as there can be: grown a run at a time, long code's list was copied over and over at every draw)
    let mut ix = 0;
    let gaps = highlights.iter().filter(|(range, _)| std::mem::replace(&mut ix, range.end) < range.start).count();
    let mut runs: Vec<gpui::TextRun> = Vec::with_capacity(highlights.len() + gaps + usize::from(ix < text.len()));
    let mut ix = 0;
    let mut before: Option<&HighlightStyle> = None;
    for (range, highlight) in highlights {
        let mut len = range.len();
        if ix < range.start {
            let gap = &text[ix..range.start];
            let blank = gap.chars().all(char::is_whitespace);
            // (a line's indent with what follows it, a space in a line with what it follows)
            if blank && only_colours(highlight) && (gap.contains('\n') || before.is_none()) {
                len += gap.len();
            } else if blank && before.is_some_and(only_colours) && let Some(last) = runs.last_mut() {
                last.len += gap.len();
            } else {
                runs.push(text_style.to_run(gap.len()));
            }
        }
        runs.push(text_style.clone().highlight(*highlight).to_run(len));
        before = Some(highlight);
        ix = range.end;
    }
    if ix < text.len() {
        runs.push(text_style.to_run(text.len() - ix));
    }
    runs
}

/// Code with no ligature in it shaped without looking for one. macOS sets up a font's every contextual lookup afresh for each
/// run, and a line of highlighted code is a run for each colour: that was most of the time a message with code took to come
/// into sight.
fn plain_shaping(text: &str, runs: &mut [gpui::TextRun]) {
    thread_local! {
        static PLAIN: gpui::FontFeatures = gpui::FontFeatures::disable_ligatures();
    }
    if !runs.iter().any(|run| super::hooks::plain_code_font(&run.font.family)) {
        return;
    }
    let mut at = 0;
    let mut before: Option<gpui::Hsla> = None;
    for i in 0..runs.len() {
        let (end, colour) = (at + runs[i].len, runs[i].color);
        // (beside a run of its own colour, the letter next to it there too: the two are shaped as one)
        let from = if before == Some(colour) { at.saturating_sub(1) } else { at };
        let to = if runs.get(i + 1).is_some_and(|next| next.color == colour) { end + 1 } else { end };
        let run = &mut runs[i];
        if run.font.features == gpui::FontFeatures::default()
            && super::hooks::plain_code_font(&run.font.family)
            && text.get(from..to).is_some_and(super::hooks::without_ligatures)
        {
            run.font.features = PLAIN.with(Clone::clone);
        }
        before = Some(colour);
        at = end;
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
        self.font = text_style.font_size.to_pixels(window.rem_size());
        self.place(&text_style, window);

        let mut runs = text_runs(&self.text, &self.highlights, &text_style);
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

        plain_shaping(&self.text, &mut runs);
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
        if self.ends && let Ok(mut state) = self.state.lock() {
            state.first_line_end = first_line_end(self.styled_text.layout(), &self.text);
        }

        if let Some(cell) = &self.cell {
            cell.cells.borrow_mut().push(TableCell {
                range: cell.range.clone(), text: self.text.clone(), cuts: self.cuts.clone(),
                layout: self.styled_text.layout().clone(), links: self.links.clone(),
            });
        }
        // A paragraph can contain dozens of separate picture lines. Test
        // the shaped position of each alternative, including soft wraps.
        for probe in self.probes.drain(..) {
            let layout = self.styled_text.layout();
            let start = probe.range.start;
            let at = self.text.get(start..).and_then(|tail| tail.chars().next())
                .and_then(|ch| glyph_start(layout, start, ch))
                .or_else(|| layout.position_for_index(start))
                .unwrap_or(bounds.origin);
            // The final caret is on the line containing the last alternative
            // glyph, even when the next character starts a soft wrap.
            let last = layout.position_for_index(probe.range.end).unwrap_or(at);
            let area = Bounds::new(
                point(bounds.left(), at.y),
                gpui::size(bounds.size.width.max(px(1.)), (last.y - at.y).max(px(0.)) + layout.line_height()),
            );
            if let Some(ticket) = crate::thumbnail::visit(probe.key, area, window) {
                (probe.show)(ticket, window, cx);
            }
        }
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let layout = self.styled_text.layout().clone();
        let pressed = self.state.lock().unwrap().pressed_pill.clone();
        let placed = self.placed.iter().enumerate().filter(|(_, p)| Some(&p.range) != pressed.as_ref());
        self.tips = placed.flat_map(|(n, p)| p.tip(n, &self.text, &layout, self.font, window, cx)).collect();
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
        // (what's in sight of it: its lines a box has scrolled past are laid out over what's round the box, and a click
        // there isn't theirs)
        let seen = bounds.intersect(&window.content_mask().bounds);
        let mut state = self.state.lock().unwrap();

        let text_layout = self.styled_text.layout().clone();
        for pill in &self.placed {
            pill.paint(&self.text, &text_layout, self.font, window, cx);
        }
        self.styled_text
            .paint(global_id, None, bounds, &mut (), &mut (), window, cx);

        // layout selections
        let (is_selectable, is_selection, selection) =
            self.layout_selections(&text_layout, window, cx);

        state.selection = selection;
        let mut marked = Vec::new();
        if let Some(view) = GlobalState::global(cx).text_view_state()
            && let Some(reader) = &view.read(cx).reading
        {
            let selected = state.selection.map(|s| s.start..s.end);
            let copied = state.selected();
            reader.line(&self.text, self.moves.as_deref(), &text_layout, &seen, selected.clone().zip(copied), |bytes| {
                marked.push(bytes.clone());
                if Some(&bytes) != selected.as_ref() {
                    self.paint_range(bytes.start, bytes.end, cx.theme().selection, &text_layout, &bounds, window);
                }
            });
        }
        // (a word asked for under a point in it (a double-click): its ends found, the view drawn again to shade it)
        // (only a view under the shared selection: what it finds is what that selection shades)
        if let Some((at, whole)) = GlobalState::global(cx)
            .text_view_state()
            .is_some_and(|s| s.read(cx).is_shared)
            .then(|| super::hooks::word_asked_in(window.window_handle().window_id(), &seen))
            .flatten()
        {
            if let Some(ends) = word_ends(&self.text, &text_layout, at, whole, window.line_height()) {
                super::hooks::word_found(window.window_handle().window_id(), ends);
            }
            cx.notify(current_view);
        }
        // (under a shared selection: what's selected of it kept, for the copy across views)
        if GlobalState::global(cx).text_view_state().is_some_and(|s| s.read(cx).is_shared)
            && let Some(text) = state.selected()
        {
            // (its top as it's seen: a box scrolled shows its lines from its own top, not its text's)
            // (in a view that scrolls, where it is, lines cut off too: two of them that say the same are two)
            let top = if GlobalState::global(cx).text_view_state().is_some_and(|s| s.read(cx).selection_bounds.is_some())
                || super::hooks::shared_view(window.window_handle().window_id()).is_some()
            {
                bounds.top()
            } else {
                bounds.top().max(window.content_mask().bounds.top())
            };
            super::hooks::add_piece(window.window_handle().window_id(), top, text);
        }

        if is_selection || is_selectable {
            window.set_cursor_style(CursorStyle::IBeam, &hitbox);
        }

        // link cursor pointer
        let mouse_position = window.mouse_position();
        if let Some(_) = Self::link_for_position(&text_layout, &self.links, mouse_position) {
            window.set_cursor_style(CursorStyle::PointingHand, &hitbox);
        }

        // (the words looked for (find), each match in found's tint, the current one's stronger: found.rs)
        if let Some(words) = super::found::words() {
            // (looked for in its links' own words, as they're counted, and marked where those are now)
            let looked_in = self.moves.as_ref().map_or(&self.text, |m| m.was());
            for (start, end) in occurrences(looked_in, &words) {
                let Range { start, end } = self.moves.as_ref().map_or(start..end, |m| m.range(&(start..end)));
                let line = text_layout.line_height();
                let top = text_layout.position_for_index(start).unwrap_or(bounds.origin);
                let foot = text_layout.position_for_index(end).unwrap_or(top);
                let at = Bounds::from_corners(top, point(foot.x.max(top.x), foot.y + line));
                let tint = super::found::paint_match(at);
                self.paint_range(start, end, tint, &text_layout, &bounds, window);
            }
        }
        if let Some(selection) = &state.selection {
            self.paint_selection(selection, &text_layout, &bounds, window, cx);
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

        // (a pill pressed: gpui only takes away a tooltip that's shown, not one about to be)
        if !self.placed.is_empty() {
            let pills: Rc<[Range<usize>]> = self.placed.iter().map(|p| p.range.clone()).collect();
            let under = {
                let (hitbox, text_layout) = (hitbox.clone(), text_layout.clone());
                move |at: Point<Pixels>, window: &Window| {
                    let at = hitbox.is_hovered(window).then(|| text_layout.index_for_position(at).ok()).flatten()?;
                    pills.iter().find(|pill| pill.contains(&at)).cloned()
                }
            };
            let (over, state) = (under.clone(), self.state.clone());
            window.on_mouse_event(move |event: &gpui::MouseDownEvent, phase, window, cx| {
                if phase.capture() && let Some(pill) = over(event.position, window) {
                    state.lock().unwrap().pressed_pill = Some(pill);
                    cx.notify(current_view);
                }
            });
            let state = self.state.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() {
                    return;
                }
                let pressed = state.lock().unwrap().pressed_pill.clone();
                if pressed.is_some() && under(event.position, window) != pressed {
                    state.lock().unwrap().pressed_pill = None;
                    cx.notify(current_view);
                }
            });
        }

        // (a name pointed at, and no longer: that of a text since read again, by the next one that has names)
        if let Some(names) = self.names.clone().filter(|_| self.links.iter().any(|(_, link)| link.named)) {
            window.on_mouse_event({
                let (hitbox, links, text_layout, state) = (hitbox.clone(), self.links.clone(), text_layout.clone(), self.state.clone());
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let now = hitbox.is_hovered(window).then(|| Self::link_for_position(&text_layout, &links, event.position)).flatten();
                    let now = now.filter(|link| link.named).map(|link| link.url);
                    let here = Arc::downgrade(&state);
                    let was = POINTED.with_borrow_mut(|pointed| {
                        let ours = |(_, whose): &mut (_, std::sync::Weak<_>)| whose.ptr_eq(&here) || whose.strong_count() == 0;
                        let was = pointed.take_if(ours).map(|(url, _)| url);
                        if let Some(url) = &now {
                            *pointed = Some((url.clone(), here.clone()));
                        }
                        was
                    });
                    if was != now {
                        was.into_iter().for_each(|url| (names.told)(super::NameEvent::Left(&url), window, cx));
                        now.into_iter().for_each(|url| (names.told)(super::NameEvent::Entered(&url), window, cx));
                    }
                }
            });
        }

        // (the link pressed, which is the one a click opens: not one the pointer's only let go of over, nor one under
        // something that's over the text)
        if !self.links.is_empty() {
            let (hitbox, links, text_layout) = (hitbox.clone(), self.links.clone(), text_layout.clone());
            window.on_mouse_event(move |event: &gpui::MouseDownEvent, phase, window, _| {
                if !phase.capture() {
                    return;
                }
                let link = hitbox.is_hovered(window).then(|| Self::link_for_position(&text_layout, &links, event.position)).flatten();
                PRESSED.with_borrow_mut(|pressed| {
                    // (each text hears of each press: another's link pressed is left)
                    pressed.take_if(|(at, _)| *at != event.position);
                    if let Some(link) = link {
                        *pressed = Some((event.position, link.url));
                    }
                });
            });
        }

        // (a link right-clicked: the app's menu for it, if it has one (a file's))
        if !self.links.is_empty() {
            window.on_mouse_event({
                let (links, names) = (self.links.clone(), self.names.clone());
                let (hitbox, text_layout) = (hitbox.clone(), text_layout.clone());
                move |event: &gpui::MouseDownEvent, phase, window, cx| {
                    if event.button != gpui::MouseButton::Right || !hitbox.is_hovered(window) || !seen.contains(&event.position) || !phase.bubble() {
                        return;
                    }
                    let Some(link) = Self::link_for_position(&text_layout, &links, event.position) else { return };
                    if let Some(names) = names.as_ref().filter(|_| link.named) {
                        cx.stop_propagation();
                        (names.told)(super::NameEvent::Asked(&link.url, event.position), window, cx);
                    } else if super::hooks::link_menu(&link.url, event.position, window, cx) {
                        cx.stop_propagation();
                    }
                }
            });
        }

        if !is_selection {
            // click to open link
            window.on_mouse_event({
                let (links, names) = (self.links.clone(), self.names.clone());
                let (hitbox, text_layout) = (hitbox.clone(), text_layout.clone());

                move |event: &MouseUpEvent, phase, window, cx| {
                    if event.button != gpui::MouseButton::Left || !hitbox.is_hovered(window) || !seen.contains(&event.position) || !phase.bubble() {
                        return;
                    }

                    if let Some(link) =
                        Self::link_for_position(&text_layout, &links, event.position)
                            .filter(|link| PRESSED.with_borrow(|pressed| pressed.as_ref().is_some_and(|(_, url)| *url == link.url)))
                    {
                        if (event.modifiers.platform || event.modifiers.control)
                            && text_layout.index_for_position(event.position).is_ok_and(|i| marked.iter().any(|r| r.contains(&i)))
                        {
                            return;
                        }
                        cx.stop_propagation();
                        if let Some(names) = names.as_ref().filter(|_| link.named) {
                            return (names.told)(super::NameEvent::Clicked(&link.url, event.position), window, cx);
                        }
                        // (the app's own links, a file's at its line, opened by it; anything else as an address)
                        if !super::hooks::open_link(&link.url, window, cx) {
                            cx.open_url(&link.url);
                        }
                    }
                }
            });
        }
        drop(state);
        for tip in &mut self.tips {
            tip.paint(window, cx);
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
    let first = glyph_start(layout, start, text[start..].chars().next()?)?;
    let (last_start, last_char) = text[..end].char_indices().next_back()?;
    let last = glyph_start(layout, last_start, last_char)?;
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

/// A selection's ends as a text sees them that may be in a box capped in height: an end past the box is past all the
/// text's lines, those the box has scrolled out of sight too, laid out though they are over what's round the box. None:
/// the selection doesn't reach the box. laid: the text's lines; shown: what's in sight of the box; view: the top and
/// bottom of the view the box is in (an end past those may yet be in the box).
fn past_box(
    mut a: Point<Pixels>,
    mut b: Point<Pixels>,
    laid: &Bounds<Pixels>,
    shown: &Bounds<Pixels>,
    (top, bottom): (Pixels, Pixels),
) -> Option<(Point<Pixels>, Point<Pixels>)> {
    let far = px(f32::MAX);
    let (own_top, own_bottom) = (shown.top() > top, shown.bottom() < bottom);
    if (own_bottom && a.y >= shown.bottom()) || (own_top && b.y <= shown.top()) {
        return None;
    }
    if a.y <= shown.top() && (own_top || a.y < laid.top()) {
        a.y = -far;
    }
    if b.y >= shown.bottom() && (own_bottom || b.y > laid.bottom()) {
        b.y = far;
    }
    Some((a, b))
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

    #[gpui::test]
    fn chat_link_opens_once_on_left_release_only(cx: &mut gpui::TestAppContext) {
        use gpui::{Context, IntoElement, MouseButton, Render, Window};
        struct Reply;
        impl Render for Reply {
            fn render(&mut self, w: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                crate::text::TextView::markdown("reply", "[North trail](https://example.org/map)", w, cx)
                    .selectable(true).shared_selection(true)
            }
        }
        cx.update(crate::init);
        let calls = std::rc::Rc::new(std::cell::Cell::new(0));
        let opened = calls.clone();
        crate::text::set_link_opener(move |url, _, _| {
            assert_eq!(url, "https://example.org/map");
            opened.set(opened.get() + 1);
            true
        });
        let (_, cx) = cx.add_window_view(|_, _| Reply);
        cx.run_until_parked();
        for (button, expected) in [(MouseButton::Left, 1), (MouseButton::Right, 1)] {
            let at = point(px(12.), px(9.));
            cx.simulate_mouse_down(at, button, Default::default());
            cx.simulate_mouse_up(at, button, Default::default());
            cx.run_until_parked();
            assert_eq!(calls.get(), expected);
        }
    }
    #[test]
    fn a_space_between_two_colours_is_no_run_of_its_own() {
        use gpui::{red, blue, FontWeight, HighlightStyle, TextStyle};
        let colour = |c| HighlightStyle { color: Some(c), ..Default::default() };
        let base = TextStyle::default();
        let runs = |text: &str, highlights: &[_]| {
            let runs = super::text_runs(text, highlights, &base);
            assert_eq!(runs.iter().map(|r| r.len).sum::<usize>(), text.len());
            runs.iter().map(|r| (r.len, r.color)).collect::<Vec<_>>()
        };
        // (a space with what it follows, a new line and its indent with what follows it; one beside a sign with that)
        let code = "let x = 1;\n    if y";
        assert_eq!(
            runs(code, &[(0..3, colour(red())), (4..5, colour(blue())), (8..9, colour(red())), (15..17, colour(blue()))]),
            [(4, red()), (1, blue()), (3, base.color), (1, red()), (6, base.color), (2, blue()), (2, base.color)]
        );
        assert_eq!(runs("{\n  if", &[(0..1, colour(red())), (4..6, colour(blue()))]), [(1, red()), (5, blue())]);
        // (seen in a space: a line under it, or shading. Left as it was)
        let code = HighlightStyle { background_color: Some(red()), ..Default::default() };
        let bold = HighlightStyle { font_weight: Some(FontWeight::BOLD), ..Default::default() };
        assert_eq!(runs("a b c", &[(0..1, code), (2..3, bold)]).iter().map(|r| r.0).collect::<Vec<_>>(), [1, 1, 1, 2]);
    }

    #[test]
    fn only_code_without_a_ligature_is_shaped_plainly() {
        crate::text::set_plain_code_fonts(|family| family == "Code");
        let mut style = gpui::TextStyle::default();
        let plain = |style: &gpui::TextStyle, parts: &[(&str, gpui::Hsla)]| {
            let text: String = parts.iter().map(|p| p.0).collect();
            let mut runs: Vec<_> = parts.iter().map(|(t, c)| gpui::TextRun { color: *c, ..style.to_run(t.len()) }).collect();
            super::plain_shaping(&text, &mut runs);
            runs.iter().map(|r| r.font.features != gpui::FontFeatures::default()).collect::<Vec<_>>()
        };
        let (a, b) = (gpui::red(), gpui::blue());
        assert_eq!(plain(&style, &[("let", a)]), [false], "another font");
        style.font_family = "Code".into();
        assert_eq!(plain(&style, &[("let ", a), ("x = ", b), ("a->b", a), ("0x1f", b), ("www", a), ("é", b)]), [true, true, false, false, false, false]);
        // (- and > of one colour are one arrow; of two, each its own)
        assert_eq!(plain(&style, &[("-", a), (">", a)]), [false, false]);
        assert_eq!(plain(&style, &[("-", a), (">", b)]), [true, true]);
    }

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

    /// A 100 px box at 200 in a view from 0 to 600, 300 px of lines in it.
    #[test]
    fn a_selection_past_a_capped_box_takes_the_lines_it_hides() {
        let rect = |top: f32, height: f32| Bounds::new(point(px(0.), px(top)), size(px(400.), px(height)));
        let (view, laid, shown) = ((px(0.), px(600.)), rect(200., 300.), rect(200., 100.));
        let ends = |a: f32, b: f32, laid: &Bounds<gpui::Pixels>, shown: &Bounds<gpui::Pixels>| {
            super::past_box(point(px(10.), px(a)), point(px(20.), px(b)), laid, shown, view).map(|(a, b)| (f32::from(a.y), f32::from(b.y)))
        };
        let far = f32::MAX;
        assert_eq!(ends(100., 350., &laid, &shown), Some((-far, far)), "over all of it");
        assert_eq!(ends(250., 350., &laid, &shown), Some((250., far)), "from in it, out below");
        assert_eq!(ends(100., 250., &laid, &shown), Some((-far, 250.)), "from above, into it");
        assert_eq!(ends(220., 250., &laid, &shown), Some((220., 250.)), "in it");
        assert_eq!(ends(320., 350., &laid, &shown), None, "below it, over lines it hides");
        assert_eq!(ends(100., 150., &laid, &shown), None, "above it");
        // (scrolled 150 down in its box: the lines before those shown too)
        assert_eq!(ends(100., 250., &rect(50., 300.), &shown), Some((-far, 250.)));
        // (no box: text cut by the view's top, an end in the part out of sight where it is)
        assert_eq!(ends(-50., 100., &rect(-80., 300.), &rect(0., 600.)), Some((-50., 100.)));
        assert_eq!(ends(-90., 100., &rect(-80., 300.), &rect(0., 600.)), Some((-far, 100.)));
        // (a box wholly below the view: nothing of it shown, and all of it taken)
        assert_eq!(ends(100., 1.0e7, &rect(620., 300.), &rect(620., 0.)), Some((-far, far)));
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
