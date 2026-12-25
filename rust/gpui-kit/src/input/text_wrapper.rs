use std::{cell::RefCell, collections::BTreeSet, ops::Range, rc::Rc};

use gpui::{App, Bounds, Font, FontWeight, LineFragment, Pixels, Point, ShapedLine, SharedString, Size, Window, point, px, size};
use ropey::Rope;
use smallvec::SmallVec;

use crate::input::{DisplayMap, PageLayout, PageLine, RopeExt, Side};

/// A line with soft wrapped lines info.
#[derive(Debug, Clone)]
pub(super) struct LineItem {
    pub(super) preview: Option<Pixels>,
    /// The original line text, without end `\n`.
    line: Rope,
    /// The soft wrapped lines relative byte range (0..line.len) of this line (Include first line).
    ///
    /// Not contains the line end `\n`.
    pub(super) wrapped_lines: Vec<Range<usize>>,
    /// A page's line that isn't a plain one: how it's drawn.
    pub(super) page: Option<Box<PageItem>>,
}

/// A page's line as it's laid out.
#[derive(Debug, Clone)]
pub(super) struct PageItem {
    /// Its rows' height against the box's line height.
    scale: f32,
    above: Pixels,
    below: Pixels,
    room: Pixels,
    /// What it draws other than its source, and each row's bytes of that (wrapped_lines are their source's).
    pub(super) map: Option<(Rc<DisplayMap>, Vec<Range<usize>>)>,
}

impl LineItem {
    /// Get the bytes length of this line.
    #[inline]
    pub(super) fn len(&self) -> usize {
        self.line.len()
    }

    /// Get number of soft wrapped lines of this line (include the first line).
    #[inline]
    pub(super) fn lines_len(&self) -> usize {
        self.wrapped_lines.len()
    }

    /// Get the height of this line item with given line height.
    pub(super) fn height(&self, line_height: Pixels) -> Pixels {
        let words = self.preview.unwrap_or_else(|| {
            let rows = self.lines_len() as f32 * line_height;
            self.page.as_ref().map_or(rows, |p| rows * p.scale + p.above + p.below)
        });
        words + self.room()
    }

    /// A row of its words.
    pub(super) fn row_height(&self, line_height: Pixels) -> Pixels {
        self.page.as_ref().map_or(line_height, |p| line_height * p.scale)
    }

    /// The top of the row a byte of it is in, from its own.
    pub(super) fn top_of(&self, at: usize, line_height: Pixels) -> Pixels {
        let row = self.wrapped_lines.iter().rposition(|r| r.start <= at).unwrap_or(0);
        self.page.as_ref().map_or(px(0.), |p| p.above) + row as f32 * self.row_height(line_height)
    }

    /// The space under its words kept clear (PageLine::room).
    pub(super) fn room(&self) -> Pixels {
        self.page.as_ref().map_or(px(0.), |p| p.room)
    }

    fn map(&self) -> Option<&(Rc<DisplayMap>, Vec<Range<usize>>)> {
        self.page.as_ref()?.map.as_ref()
    }
}

#[derive(Debug, Default)]
pub(super) struct LongestRow {
    /// The 0-based row index.
    pub row: usize,
    /// The bytes length of the longest line.
    pub len: usize,
}

/// A page's line's font, where it isn't the box's.
#[derive(Clone, Debug, Default, PartialEq)]
struct Face {
    family: Option<SharedString>,
    weight: Option<FontWeight>,
    /// Stretches of what's being wrapped now that are in a font of their own.
    other: Vec<Stretch>,
}

/// Bytes of a line, and the family or weight they're in where it isn't the line's.
type Stretch = (Range<usize>, Option<SharedString>, Option<FontWeight>);

/// Letters' widths in a font, at the box's size, once measured.
type Widths = std::collections::HashMap<(gpui::FontId, char), Pixels>;

/// What a line with code or bold words in it is wrapped as: its text as it is, so it breaks where text does, and before
/// each of their letters what its own font has it wider by than the line's (`more`, of which of other it's in), with no
/// length of its own.
fn mixed_fragments<'a>(line: &'a str, other: &[Stretch], mut more: impl FnMut(usize, char) -> Pixels) -> Vec<LineFragment<'a>> {
    let mut out = Vec::new();
    let mut at = 0;
    for (n, (range, ..)) in other.iter().enumerate() {
        out.push(LineFragment::text(&line[at..range.start]));
        for (ix, c) in line[range.clone()].char_indices() {
            let from = range.start + ix;
            out.push(LineFragment::element(more(n, c), 0));
            out.push(LineFragment::text(&line[from..from + c.len_utf8()]));
        }
        at = range.end;
    }
    out.push(LineFragment::text(&line[at..]));
    out
}

/// Used to prepare the text with soft wrap to be get lines to displayed in the Editor.
///
/// After use lines to calculate the scroll size of the Editor.
pub(super) struct TextWrapper {
    pub(super) page_layout: Option<PageLayout>,
    /// The lines whose markup shows: the caret's.
    pub(super) revealed: BTreeSet<usize>,
    pub(super) blocks: Vec<PageLine>,
    pub(super) tables: Vec<super::page_tables::Preview>,
    text: Rope,
    /// Total wrapped lines (Inlucde the first line), value is start and end index of the line.
    soft_lines: usize,
    font: Font,
    font_size: Pixels,
    /// If is none, it means the text is not wrapped
    wrap_width: Option<Pixels>,
    /// The longest (row, bytes len) in characters, used to calculate the horizontal scroll width.
    pub(super) longest_row: LongestRow,
    /// The lines by split \n
    pub(super) lines: Vec<LineItem>,

    // Controls in the corner: their width, and the most rows shown. They split
    // the last visual line; joined again before an edit moves it up the page.
    corner: Option<(Pixels, usize)>,
    split_tail: bool,
    pub(super) footer: bool,
    /// The font of the line being wrapped (update_wrapped's wrapper reads it).
    face: Rc<RefCell<Face>>,
    /// Its tables are left as they're written (a message box's).
    pub(super) plain_tables: bool,
    widths: Rc<RefCell<Widths>>,
    /// hiding's, and the text it's of.
    unshown: Option<(Rope, Vec<PageLine>)>,
    _initialized: bool,
}

#[allow(unused)]
impl TextWrapper {
    pub(super) fn new(font: Font, font_size: Pixels, wrap_width: Option<Pixels>) -> Self {
        Self {
            page_layout: None,
            revealed: BTreeSet::new(),
            blocks: Vec::new(),
            tables: Vec::new(),
            text: Rope::new(),
            font,
            font_size,
            wrap_width,
            soft_lines: 0,
            longest_row: LongestRow::default(),
            lines: Vec::new(),
            corner: None,
            split_tail: false,
            footer: false,
            face: Rc::default(),
            plain_tables: false,
            widths: Rc::default(),
            unshown: None,
            _initialized: false,
        }
    }

    #[inline]
    pub(super) fn set_default_text(&mut self, text: &Rope) {
        self.text = text.clone();
    }

    /// Get the total number of lines including wrapped lines.
    #[inline]
    pub(super) fn len(&self) -> usize {
        self.soft_lines
    }

    /// Get the line item by row index.
    #[inline]
    pub(super) fn line(&self, row: usize) -> Option<&LineItem> {
        self.lines.iter().skip(row).next()
    }

    pub(super) fn set_corner(&mut self, corner: Option<(Pixels, usize)>, cx: &mut App) -> bool {
        if self.corner == corner {
            return false;
        }
        self.corner = corner;
        self.update_all(&self.text.clone(), cx);
        true
    }

    pub(super) fn table_space(&mut self) {
        for row in &mut self.lines { row.preview = None; }
        for table in &self.tables {
            if !table.shown || table.height <= px(0.) { continue; }
            let Some(rows) = self.lines.get_mut(table.rows.clone()) else { continue };
            // Source wrapping is independent of the width of the rendered cells.
            let height = table.height / rows.len() as f32;
            for row in rows { row.preview = Some(height); }
        }
    }

    /// How tall its first rows are, `most` at most, each as tall as it's drawn.
    pub(super) fn page_height(&self, line: Pixels, most: usize) -> Pixels {
        let (mut height, mut left) = (px(0.), most);
        for item in &self.lines {
            let rows = item.lines_len();
            if rows > left {
                let shown = item.page.as_ref().filter(|_| left > 0);
                return height + shown.map_or(px(0.), |p| p.above) + left as f32 * item.row_height(line);
            }
            height += item.height(line);
            left -= rows;
        }
        height
    }

    fn restore_tail(&mut self) {
        if !std::mem::take(&mut self.split_tail) {
            return;
        }
        let Some(item) = self.lines.last_mut() else { return };
        let join = |ranges: &mut Vec<Range<usize>>| {
            if let Some(split) = ranges.pop()
                && let Some(tail) = ranges.last_mut()
            {
                tail.end = split.end;
            }
        };
        join(&mut item.wrapped_lines);
        if let Some((_, rows)) = item.page.as_mut().and_then(|p| p.map.as_mut()) {
            join(rows);
        }
        self.soft_lines -= 1;
    }

    /// Wrap the last visual line round the controls in the corner. Every line above it has the full width: what doesn't
    /// fit beside the controls goes down a line, as little of it as can. Shaping, hit testing, selection and caret
    /// movement stay on one set of byte ranges.
    ///
    /// Once the text fills the box it can scroll, and any row can be at the bottom, so the controls get their own space
    /// below it. That's told from the lines before the split, so controls growing never bring it on, but in a box so
    /// narrow that no text fits beside them.
    fn wrap_corner<F>(&mut self, wrap: &mut F)
    where
        F: FnMut(&str, Pixels) -> Vec<gpui::Boundary>,
    {
        self.footer = false;
        let (Some((width, max)), Some(full)) = (self.corner, self.wrap_width) else {
            return;
        };
        // (a page's last line: between its insets, in its own font and size, by what it draws)
        let style = self.blocks.get(self.lines.len().saturating_sub(1)).cloned().unwrap_or_default();
        let across = |width: Pixels| (width - style.inset - style.right) / style.scale;
        let (narrow, full) = (across(full - width), across(full));
        if self.rows_tall() >= max as f32 || narrow < self.font_size * 3. {
            self.footer = true;
            return;
        }
        let face = self.face.clone();
        let Some(item) = self.lines.last_mut() else { return };
        let map = item.map().map(|(map, _)| map.clone());
        let first = item.wrapped_lines.len() == 1;
        let tail = match item.map() {
            Some((_, rows)) => rows.last().cloned(),
            None => item.wrapped_lines.last().cloned(),
        };
        let Some(mut tail) = tail else { return };
        let whole = tail.clone();
        if first {
            // (what hangs before the words takes none of their width)
            let hang = style.hang.min(item.line.len());
            tail.start = map.as_ref().map_or(hang, |m| m.to_drawn(hang, Side::Before)).min(tail.end);
        }
        let text = match &map {
            Some(map) => map.text()[tail.clone()].to_owned(),
            None => item.line.slice(tail.clone()).to_string(),
        };
        // (each measure of what's from a byte of it on, its code told by where that starts)
        let mut wrap = |from: usize, words: &str, width: Pixels| {
            let part = tail.start + from..tail.start + from + words.len();
            *face.borrow_mut() =
                Face { family: style.family.clone(), weight: style.weight, other: stretches_in(&style, map.as_deref(), part) };
            let breaks = wrap(words, width);
            *face.borrow_mut() = Face::default();
            breaks
        };
        // (a space just typed at its end takes no room: it would send its word down before the next one's begun)
        let words = text.strip_suffix(' ').unwrap_or(&text);
        let mut last_break = |width| wrap(0, words, width).last().map(|b| b.ix);
        let Some(mut at) = last_break(narrow) else { return };
        // The last place it can break is where it does in the widest box it doesn't fit, by the wrapper's own rules (a
        // script without spaces too). What's after a break has to fit beside the controls: else the last that does.
        let (mut breaks, mut fits) = (narrow, full);
        while fits - breaks > px(0.5) {
            let width = (breaks + fits) / 2.;
            match wrap(0, words, width).last().map(|b| b.ix) {
                Some(ix) => {
                    breaks = width;
                    if wrap(ix, &words[ix..], narrow).is_empty() {
                        at = at.max(ix);
                    }
                }
                None => fits = width,
            }
        }
        if at == 0 || at >= text.len() {
            return;
        }
        let split = tail.start + at;
        let cut = |ranges: &mut Vec<Range<usize>>, at: usize| {
            if let Some(tail) = ranges.last_mut() {
                let end = std::mem::replace(&mut tail.end, at);
                ranges.push(at..end);
            }
        };
        debug_assert!(whole.start <= split && split <= whole.end);
        cut(&mut item.wrapped_lines, map.as_ref().map_or(split, |m| m.to_source(split)));
        if let Some((_, rows)) = item.page.as_mut().and_then(|p| p.map.as_mut()) {
            cut(rows, split);
        }
        self.split_tail = true;
        self.soft_lines += 1;
        // (no room for one more row: the buttons are under it all, as where the box is full)
        if self.rows_tall() > max as f32 {
            self.restore_tail();
            self.footer = true;
        }
    }

    /// How many of the box's rows its text is as tall as.
    fn rows_tall(&self) -> f32 {
        let line = self.font_size * 1.35;
        let tall = |l: &LineItem| match &l.page {
            Some(p) => l.lines_len() as f32 * p.scale + (p.above + p.below + p.room) / line,
            None => l.lines_len() as f32,
        };
        self.lines.iter().map(tall).sum()
    }

    pub(super) fn set_wrap_width(&mut self, wrap_width: Option<Pixels>, cx: &mut App) {
        if wrap_width == self.wrap_width {
            return;
        }

        self.wrap_width = wrap_width;
        self.update_all(&self.text.clone(), cx);
    }

    pub(super) fn set_font(&mut self, font: Font, font_size: Pixels, cx: &mut App) {
        if self.font.eq(&font) && self.font_size == font_size {
            return;
        }

        self.font = font;
        self.font_size = font_size;
        self.widths.borrow_mut().clear();
        self.update_all(&self.text.clone(), cx);
    }

    pub(super) fn prepare_if_need(&mut self, text: &Rope, cx: &mut App) {
        if self._initialized {
            return;
        }
        self._initialized = true;
        self.update_all(text, cx);
    }

    /// Update the text wrapper and recalculate the wrapped lines.
    ///
    /// If the `text` is the same as the current text, do nothing.
    ///
    /// - `changed_text`: The text [`Rope`] that has changed.
    /// - `range`: The `selected_range` before change.
    /// - `new_text`: The inserted text.
    /// - `force`: Whether to force the update, if false, the update will be skipped if the text is the same.
    /// - `cx`: The application context.
    pub(super) fn update(
        &mut self,
        changed_text: &Rope,
        range: &Range<usize>,
        new_text: &Rope,
        cx: &mut App,
    ) {
        if let Some(layout) = self.page_layout.clone() {
            let raw = changed_text.to_string();
            self.restore_tail();
            // Reflowing an unchanged page does not need another Markdown parse.
            if !self.plain_tables && (self.blocks.is_empty() || &self.text != changed_text) {
                self.tables = super::page_tables::reparse(&raw, &self.tables);
            }
            let blocks = layout(&raw, &self.revealed, cx);
            // A changed fence may restyle lines beyond the edited range.
            let old_end = self.text.offset_to_point(range.end.min(self.text.len())).row + 1;
            let new_end = changed_text.offset_to_point(range.start + new_text.len()).row + 1;
            let first = self.text.offset_to_point(range.start.min(self.text.len())).row;
            let unchanged = self.blocks.get(..first) == blocks.get(..first)
                && self.blocks.get(old_end..).zip(blocks.get(new_end..)).is_some_and(|(a, b)| a == b);
            self.blocks = blocks;
            if !unchanged && (range.start > 0 || range.end < self.text.len()) {
                let whole = 0..self.text.len();
                return self.update_wrapped(changed_text, &whole, changed_text, cx);
            }
        }
        self.update_wrapped(changed_text, range, new_text, cx);
    }

    /// The page laid out again with its text as it was: other lines' markup shown, or what its layout reads changed.
    /// Only the lines that come out otherwise are wrapped again.
    pub(super) fn relayout(&mut self, cx: &mut App) {
        let Some(layout) = self.page_layout.clone().filter(|_| self._initialized) else { return };
        let text = self.text.clone();
        let blocks = layout(&text.to_string(), &self.revealed, cx);
        if blocks.len() != self.blocks.len() || blocks.len() != self.lines.len() {
            return self.update_all(&text, cx);
        }
        let changed: Vec<usize> = (0..blocks.len()).filter(|n| blocks[*n] != self.blocks[*n]).collect();
        self.blocks = blocks;
        if changed.len() > 8 {
            return self.update_wrapped(&text, &(0..text.len()), &text, cx);
        }
        for row in changed {
            let range = text.line_start_offset(row)..text.line_end_offset(row);
            let line = Rope::from(text.slice(range.clone()));
            self.update_wrapped(&text, &range, &line, cx);
        }
    }

    /// What each line hides with no line's markup shown, kept until the text changes.
    pub(super) fn hiding(&mut self, cx: &App) -> &[PageLine] {
        if let Some(layout) = &self.page_layout
            && self.unshown.as_ref().is_none_or(|(of, _)| *of != self.text)
        {
            self.unshown = Some((self.text.clone(), layout(&self.text.to_string(), &BTreeSet::new(), cx)));
        }
        self.unshown.as_ref().map_or(&[], |(_, lines)| lines)
    }

    fn update_wrapped(&mut self, changed_text: &Rope, range: &Range<usize>, new_text: &Rope, cx: &mut App) {
        let text_system = cx.text_system().clone();
        let mut line_wrapper = text_system.line_wrapper(self.font.clone(), self.font_size);
        // (a heading's words and a code block's measured in the font they're drawn in, the last one kept)
        let (face, widths) = (self.face.clone(), self.widths.clone());
        let (font, font_size) = (self.font.clone(), self.font_size);
        let mut other: Option<(Face, gpui::LineWrapperHandle)> = None;
        self._update(
            changed_text,
            range,
            new_text,
            &mut |line_str, wrap_width| {
                let face = face.borrow();
                let mut line_font = font.clone();
                if let Some(weight) = face.weight {
                    line_font.weight = weight;
                }
                let line_wrapper = if face.family.is_none() && face.weight.is_none() {
                    &mut line_wrapper
                } else {
                    if let Some(family) = &face.family {
                        line_font.family = family.clone();
                    }
                    if other.as_ref().is_none_or(|(of, _)| of.family != face.family || of.weight != face.weight) {
                        other = Some((face.clone(), text_system.line_wrapper(line_font.clone(), font_size)));
                    }
                    &mut other.as_mut().unwrap().1
                };
                let fragments = if face.other.is_empty() {
                    vec![LineFragment::text(line_str)]
                } else {
                    let text = text_system.resolve_font(&line_font);
                    let fonts = face.other.iter().map(|(_, family, weight)| {
                        text_system.resolve_font(&Font {
                            family: family.clone().unwrap_or_else(|| line_font.family.clone()),
                            weight: weight.unwrap_or(line_font.weight),
                            ..line_font.clone()
                        })
                    });
                    let fonts: Vec<_> = fonts.collect();
                    let mut widths = widths.borrow_mut();
                    let mut wide =
                        |font, c| *widths.entry((font, c)).or_insert_with(|| text_system.layout_width(font, font_size, c));
                    mixed_fragments(line_str, &face.other, |n, c| wide(fonts[n], c) - wide(text, c))
                };
                line_wrapper
                    .wrap_line(&fragments, wrap_width, gpui::IndentAdjustment::NoIndent)
                    .collect()
            },
        );
    }

    fn _update<F>(
        &mut self,
        changed_text: &Rope,
        range: &Range<usize>,
        new_text: &Rope,
        wrap_line: &mut F,
    ) where
        F: FnMut(&str, Pixels) -> Vec<gpui::Boundary>,
    {
        self.restore_tail();
        // Remove the old changed lines.
        let start_row = self.text.offset_to_point(range.start).row;
        let start_row = start_row.min(self.lines.len().saturating_sub(1));
        let end_row = self.text.offset_to_point(range.end).row;
        let end_row = end_row.min(self.lines.len().saturating_sub(1));
        let rows_range = start_row..=end_row;

        if rows_range.contains(&self.longest_row.row) {
            self.longest_row = LongestRow::default();
        }

        let mut longest_row_ix = self.longest_row.row;
        let mut longest_row_len = self.longest_row.len;

        // To add the new lines.
        let new_start_row = changed_text.offset_to_point(range.start).row;
        let new_start_offset = changed_text.line_start_offset(new_start_row);
        let new_end_row = changed_text
            .offset_to_point(range.start + new_text.len())
            .row;
        let new_end_offset = changed_text.line_end_offset(new_end_row);
        let new_range = new_start_offset..new_end_offset;

        let mut new_lines = vec![];
        let wrap_width = self.wrap_width;

        // line not contains `\n`.
        for (ix, line) in Rope::from(changed_text.slice(new_range))
            .iter_lines()
            .enumerate()
        {
            let line_str = line.to_string();
            let mut wrapped_lines = vec![];
            let mut prev_boundary_ix = 0;

            if line_str.len() > longest_row_len {
                longest_row_ix = new_start_row + ix;
                longest_row_len = line_str.len();
            }

            let style = self.blocks.get(new_start_row + ix).filter(|b| **b != PageLine::default()).cloned();
            if let Some(style) = style {
                *self.face.borrow_mut() = Face { family: style.family.clone(), weight: style.weight, other: Vec::new() };
                new_lines.push(page_item(Rope::from(line), &line_str, &style, self.font_size, wrap_width, &self.face, wrap_line));
                *self.face.borrow_mut() = Face::default();
                continue;
            }

            // If wrap_width is Pixels::MAX, skip wrapping to disable word wrap
            if let Some(wrap_width) = wrap_width {
                // Here only have wrapped line, if there is no wrap meet, the `line_wraps` result will empty.
                for boundary in wrap_line(&line_str, wrap_width) {
                    wrapped_lines.push(prev_boundary_ix..boundary.ix);
                    prev_boundary_ix = boundary.ix;
                }
            }

            // Reset of the line
            if !line_str[prev_boundary_ix..].is_empty() || prev_boundary_ix == 0 {
                wrapped_lines.push(prev_boundary_ix..line.len());
            }

            new_lines.push(LineItem {
                preview: None,
                line: Rope::from(line),
                wrapped_lines,
                page: None,
            });
        }

        if self.lines.len() == 0 {
            self.lines = new_lines;
        } else {
            self.lines.splice(rows_range, new_lines);
        }

        self.text = changed_text.clone();
        self.soft_lines = self.lines.iter().map(|l| l.lines_len()).sum();
        self.wrap_corner(wrap_line);
        if self.page_layout.is_some() { self.table_space(); }
        self.longest_row = LongestRow {
            row: longest_row_ix,
            len: longest_row_len,
        }
    }

    /// Update the text wrapper and recalculate the wrapped lines.
    ///
    /// If the `text` is the same as the current text, do nothing.
    fn update_all(&mut self, text: &Rope, cx: &mut App) {
        self.update(text, &(0..text.len()), &text, cx);
    }

    /// Return display point (with soft wrap) from the given byte offset in the text.
    ///
    /// Panics if the `offset` is out of bounds.
    pub(crate) fn offset_to_display_point(&self, offset: usize) -> DisplayPoint {
        let row = self.text.offset_to_point(offset).row;
        let start = self.text.line_start_offset(row);
        let line = &self.lines[row];

        let mut wrapped_row = self
            .lines
            .iter()
            .take(row)
            .map(|l| l.lines_len())
            .sum::<usize>();

        let local_offset = offset.saturating_sub(start);
        // (by what's drawn: a row may be all insert, with no byte of the source its own)
        if let Some((map, rows)) = line.map() {
            let drawn = map.to_drawn(local_offset, Side::Before);
            let ix = row_of(rows, drawn);
            return DisplayPoint::new(wrapped_row + ix, ix, drawn - rows[ix].start);
        }
        for (ix, range) in line.wrapped_lines.iter().enumerate() {
            if range.contains(&local_offset) {
                return DisplayPoint::new(
                    wrapped_row + ix,
                    ix,
                    local_offset.saturating_sub(range.start),
                );
            }
        }

        // Otherwise return the eof of the line.
        let last_range = line.wrapped_lines.last().unwrap_or(&(0..0));
        let ix = line.lines_len().saturating_sub(1);
        return DisplayPoint::new(wrapped_row + ix, ix, last_range.len());
    }

    /// Return byte offset in the text from the given display point (with soft wrap).
    ///
    /// Panics if the `point.row` is out of bounds.
    pub(crate) fn display_point_to_offset(&self, point: DisplayPoint) -> usize {
        let mut wrapped_row = 0;
        for (row, line) in self.lines.iter().enumerate() {
            if wrapped_row + line.lines_len() > point.row {
                let line_start = self.text.line_start_offset(row);
                let local_row = point.row.saturating_sub(wrapped_row);
                if let Some((map, rows)) = line.map() {
                    let row = &rows[local_row];
                    return line_start + map.to_source((row.start + point.column).min(row.end));
                }
                if let Some(range) = line.wrapped_lines.get(local_row) {
                    return line_start + (range.start + point.column).min(range.end);
                } else {
                    // If not found, return the end of the line.
                    return line_start + line.len();
                }
            }

            wrapped_row += line.lines_len();
        }

        return self.text.len();
    }

    /// The line a row is of, and which of its rows it is.
    pub(super) fn line_at_row(&self, row: usize) -> (usize, usize) {
        let mut left = row;
        for (n, line) in self.lines.iter().enumerate() {
            if left < line.lines_len() {
                return (n, left);
            }
            left -= line.lines_len();
        }
        let last = self.lines.len().saturating_sub(1);
        (last, self.lines.last().map_or(0, |l| l.lines_len().saturating_sub(1)))
    }

    /// The first row from this one on, that way, the caret can be on: not one that's all words put in.
    pub(super) fn caret_row(&self, row: usize, way: isize) -> Option<usize> {
        let mut row = row.min(self.soft_lines.saturating_sub(1));
        loop {
            let at = self.display_point_to_offset(DisplayPoint::new(row, 0, 0));
            // (its first or its last place, whichever's on it)
            let end = self.display_point_to_offset(DisplayPoint::new(row, 0, usize::MAX / 2));
            if [at, end].iter().any(|at| self.offset_to_display_point(*at).row == row) {
                return Some(row);
            }
            row = row.checked_add_signed(way).filter(|r| *r < self.soft_lines && way != 0)?;
        }
    }

    /// Where the line an offset's on starts, and how long the mark it starts with is (LineSpans::lead).
    pub(super) fn lead(&self, offset: usize) -> (usize, usize) {
        if self.blocks.is_empty() {
            return (0, 0);
        }
        let row = self.text.offset_to_point(offset).row;
        (self.text.line_start_offset(row), self.blocks.get(row).map_or(0, |b| b.spans.lead_len()))
    }

    pub(super) fn lead_step(&self, offset: usize) -> usize {
        self.blocks.get(self.text.offset_to_point(offset).row).map_or(0, |b| b.spans.lead_step())
    }

    /// The hidden stretch of the page an offset is inside.
    pub(super) fn hidden_around(&self, offset: usize) -> Option<Range<usize>> {
        self.page_layout.as_ref()?;
        let row = self.text.offset_to_point(offset).row;
        let start = self.text.line_start_offset(row);
        let (map, _) = self.lines.get(row)?.map()?;
        map.hidden_around(offset - start).map(|r| start + r.start..start + r.end)
    }

    pub(crate) fn display_point_to_point(&self, point: DisplayPoint) -> tree_sitter::Point {
        let offset = self.display_point_to_offset(point);
        self.text.offset_to_point(offset)
    }

    pub(crate) fn point_to_display_point(&self, point: tree_sitter::Point) -> DisplayPoint {
        let offset = self.text.point_to_offset(point);
        self.offset_to_display_point(offset)
    }
}

/// Which of a line's rows (their bytes of what's drawn, end to end) a place in what's drawn is on: at a wrap, the
/// later one.
fn row_of(rows: &[Range<usize>], drawn: usize) -> usize {
    rows.iter().rposition(|r| r.start <= drawn).unwrap_or(0)
}

/// The code and the bold words in part of what a page's line draws, in that part's bytes, in order.
fn stretches_in(style: &PageLine, map: Option<&DisplayMap>, part: Range<usize>) -> Vec<Stretch> {
    let drawn = |r: &Range<usize>| {
        let r = map.map_or(r.clone(), |m| m.to_drawn(r.start, Side::After)..m.to_drawn(r.end, Side::Before));
        let r = r.start.max(part.start)..r.end.min(part.end);
        (r.start < r.end).then(|| r.start - part.start..r.end - part.start)
    };
    let mut out: Vec<Stretch> = Vec::new();
    if let Some((family, code)) = &style.code {
        out.extend(code.iter().filter_map(|r| Some((drawn(r)?, Some(family.clone()), None))));
    }
    // (code in bold words is as wide as code is: what's left of them either side)
    for (range, weight) in &style.bold {
        let Some(mut range) = drawn(range) else { continue };
        let mut taken: Vec<Range<usize>> = out.iter().map(|(r, ..)| r.clone()).collect();
        taken.sort_by_key(|r| r.start);
        for r in taken {
            if r.end <= range.start || r.start >= range.end {
                continue;
            }
            if r.start > range.start {
                out.push((range.start..r.start, None, Some(*weight)));
            }
            range.start = r.end.min(range.end);
        }
        if !range.is_empty() {
            out.push((range, None, Some(*weight)));
        }
    }
    out.sort_by_key(|(r, ..)| r.start);
    out
}

/// A page's line wrapped: by what it draws, in its own font, between its insets.
fn page_item<F>(
    line: Rope,
    text: &str,
    style: &PageLine,
    font_size: Pixels,
    wrap_width: Option<Pixels>,
    face: &RefCell<Face>,
    wrap: &mut F,
) -> LineItem
where
    F: FnMut(&str, Pixels) -> Vec<gpui::Boundary>,
{
    let map = DisplayMap::new(text, &style.spans).map(Rc::new);
    let drawn = map.as_ref().map_or(text, |m| m.text());
    let to_drawn = |at: usize| map.as_ref().map_or(at, |m| m.to_drawn(at, Side::Before));
    let mut rows = Vec::new();
    let mut start = 0;
    if let Some(wrap_width) = wrap_width {
        let width = ((wrap_width - style.inset - style.right) / style.scale).max(px(1.));
        // (what hangs in the margin before the words takes none of the first row's width)
        let hang = to_drawn(style.hang.min(text.len()));
        let mut from = hang;
        // (a line break in an insert ends its row)
        for part in drawn[hang..].split_inclusive('\n') {
            face.borrow_mut().other = stretches_in(style, map.as_deref(), from..from + part.trim_end_matches('\n').len());
            for boundary in wrap(part.trim_end_matches('\n'), width) {
                rows.push(start..from + boundary.ix);
                start = from + boundary.ix;
            }
            from += part.len();
            if part.ends_with('\n') {
                rows.push(start..from);
                start = from;
            }
        }
    }
    if start < drawn.len() || rows.is_empty() || drawn.ends_with('\n') {
        rows.push(start..drawn.len());
    }
    let (wrapped_lines, map) = match map {
        None => (rows, None),
        Some(map) => {
            let mut starts: Vec<usize> = rows.iter().map(|r| map.to_source(r.start)).collect();
            starts[0] = 0;
            starts.push(text.len());
            (starts.windows(2).map(|w| w[0]..w[1]).collect(), Some((map, rows)))
        }
    };
    LineItem {
        preview: None,
        line,
        wrapped_lines,
        page: Some(Box::new(PageItem { scale: style.scale, above: font_size * style.above, below: font_size * style.below, room: style.room, map })),
    }
}

/// The actually display point in the text.
///
/// This is usually used to describe the
/// position in the text with `soft-wrap` mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayPoint {
    /// The 0-based soft wrapped row index in the text.
    pub row: usize,
    /// The 0-based row index in local line (include first line).
    ///
    /// This value only valid when return from [`TextWrapper::offset_to_display_point`], otherwise it will be ignored.
    pub local_row: usize,
    /// The 0-based column byte index in the display line (with soft wrap).
    pub column: usize,
}

impl DisplayPoint {
    pub fn new(row: usize, local_row: usize, column: usize) -> Self {
        Self {
            row,
            local_row,
            column,
        }
    }
}

/// The layout info of a line with soft wrapped lines.
pub(crate) struct LineLayout {
    pub(super) preview: Option<Pixels>,
    /// How far in its rows start, and how much of the first hangs in the margin before that (a bullet).
    pub(super) inset: Pixels,
    pub(super) hang: Pixels,
    page: Option<Box<PageItem>>,
    /// Total bytes length of this line.
    len: usize,
    /// The soft wrapped lines of this line (Include the first line).
    pub(crate) wrapped_lines: SmallVec<[ShapedLine; 1]>,
    pub(crate) longest_width: Pixels,
}

impl LineLayout {
    pub(crate) fn new() -> Self {
        Self {
            inset: px(0.),
            hang: px(0.),
            page: None,
            preview: None,
            len: 0,
            longest_width: px(0.),
            wrapped_lines: SmallVec::new(),
        }
    }

    /// A page's line, as its item says it's laid out.
    pub(super) fn of(item: &LineItem) -> Self {
        Self { preview: item.preview, page: item.page.clone(), ..Self::new() }
    }

    pub(crate) fn lines(mut self, wrapped_lines: SmallVec<[ShapedLine; 1]>) -> Self {
        self.set_wrapped_lines(wrapped_lines);
        self
    }

    pub(crate) fn set_wrapped_lines(&mut self, wrapped_lines: SmallVec<[ShapedLine; 1]>) {
        self.len = wrapped_lines.iter().map(|l| l.len).sum();
        let width = wrapped_lines
            .iter()
            .map(|l| l.width)
            .max()
            .unwrap_or_default();
        self.longest_width = width;
        self.wrapped_lines = wrapped_lines;
    }

    /// Its length in the source, where that isn't what's drawn.
    pub(super) fn set_len(&mut self, len: usize) {
        self.len = len;
    }

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn map(&self) -> Option<&(Rc<DisplayMap>, Vec<Range<usize>>)> {
        self.page.as_ref()?.map.as_ref()
    }

    pub(super) fn is_page(&self) -> bool {
        self.page.is_some()
    }

    pub(super) fn left(&self, row: usize) -> Pixels {
        // (a number wider than its margin starts at the edge and its words go along, into the box's right margin)
        if row == 0 { (self.inset - self.hang).max(px(0.)) } else { self.inset }
    }

    fn row_height(&self, line_height: Pixels) -> Pixels {
        self.page.as_ref().map_or(line_height, |p| line_height * p.scale)
    }

    /// The top of a row, from the line's.
    pub(super) fn row_top(&self, row: usize, line_height: Pixels) -> Pixels {
        self.page.as_ref().map_or(px(0.), |p| p.above) + row as f32 * self.row_height(line_height)
    }

    /// The row and the x in it of a byte of the source.
    fn place(&self, offset: usize, side: Side) -> Option<(usize, Pixels)> {
        if offset > self.len {
            return None;
        }
        if let Some((map, rows)) = self.map() {
            let drawn = map.to_drawn(offset, side);
            let row = row_of(rows, drawn);
            return Some((row, self.wrapped_lines.get(row)?.x_for_index(drawn - rows[row].start)));
        }
        let mut acc_len = 0;
        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let is_last = i + 1 == self.wrapped_lines.len();
            let line_len = if is_last { line.len + 1 } else { line.len };
            if (acc_len..acc_len + line_len).contains(&offset) {
                return Some((i, line.x_for_index(offset - acc_len)));
            }
            acc_len += line_len;
        }
        None
    }

    /// The byte of the source at a byte of what's drawn on a row.
    fn source_at(&self, row: usize, ix: usize) -> usize {
        match self.map() {
            Some((map, rows)) => map.to_source(rows[row].start + ix),
            None => self.wrapped_lines[..row].iter().map(|l| l.len).sum::<usize>() + ix,
        }
    }

    /// Get the position (x, y) for the given index in this line layout.
    ///
    /// - The `offset` is a local byte index in this line layout.
    /// - The return value is relative to the top-left corner of this line layout, start from (0, 0)
    pub(crate) fn position_for_index(
        &self,
        offset: usize,
        line_height: Pixels,
    ) -> Option<Point<Pixels>> {
        let (row, x) = self.place(offset, Side::Before)?;
        // (a taller row's words are in its middle: the caret, a line height tall, is put there)
        let middle = (self.row_height(line_height) - line_height) * 0.5;
        Some(point(self.left(row) + x, self.row_top(row, line_height) + middle))
    }

    /// Get the closest index for the given x in this line layout.
    pub(super) fn closest_index_for_x(&self, x: Pixels) -> usize {
        let mut acc_len = 0;
        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let is_last = i + 1 == self.wrapped_lines.len();
            if x <= line.width {
                let mut ix = line.closest_index_for_x(x);
                if !is_last && ix == line.text.len() {
                    // For soft wrap line, we can't put the cursor at the end of the line.
                    let c_len = line.text.chars().last().map(|c| c.len_utf8()).unwrap_or(0);
                    ix = ix.saturating_sub(c_len);
                }

                return acc_len + ix;
            }
            acc_len += line.text.len();
        }

        acc_len
    }

    /// The row a y is on, None above or below the line. A page's line's spacing is its nearest row's.
    fn row_at(&self, y: Pixels, line_height: Pixels) -> Option<usize> {
        let rows = self.wrapped_lines.len();
        let high = if self.page.is_some() { self.size(line_height).height } else { rows as f32 * line_height };
        if y < px(0.) || y >= high || rows == 0 {
            return None;
        }
        let row = ((y - self.row_top(0, line_height)) / self.row_height(line_height)).floor().max(0.);
        Some((row as usize).min(rows - 1))
    }

    /// Get the index for the given position (x, y) in this line layout.
    ///
    /// The `pos` is relative to the top-left corner of this line layout, start from (0, 0)
    /// The return value is a local byte index in this line layout, start from 0.
    pub(super) fn closest_index_for_position(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
    ) -> Option<usize> {
        let row = self.row_at(pos.y, line_height)?;
        let line = &self.wrapped_lines[row];
        let x = pos.x - self.left(row);
        // (past a line's last word is its end, past any markup hidden there: a [[link]]'s ]] stays the link's)
        if row + 1 == self.wrapped_lines.len() && x >= line.width && self.map().is_some() {
            return Some(self.len);
        }
        let mut ix = line.closest_index_for_x(x);
        if row + 1 < self.wrapped_lines.len() && ix == line.text.len() {
            // For soft wrap line, we can't put the cursor at the end of the line.
            let c_len = line.text.chars().last().map(|c| c.len_utf8()).unwrap_or(0);
            ix = ix.saturating_sub(c_len);
        }
        Some(self.source_at(row, ix))
    }

    pub(super) fn index_for_position(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
    ) -> Option<usize> {
        let row = self.row_at(pos.y, line_height)?;
        let ix = self.wrapped_lines[row].index_for_x(pos.x - self.left(row))?;
        Some(self.source_at(row, ix))
    }

    /// The stretch of each row a range of the source is drawn on, from the line's top left; newline: the line's end
    /// is in the range too, a little drawn past its last word for it. high: how tall each is, of the row's font size.
    pub(super) fn ink(&self, range: &Range<usize>, newline: bool, line_height: Pixels) -> Vec<Bounds<Pixels>> {
        let (Some((first, x0)), Some((last, x1))) = (
            self.place(range.start, Side::After),
            self.place(range.end.min(self.len), Side::Before),
        ) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for row in first..=last {
            let line = &self.wrapped_lines[row];
            let from = if row == first { x0 } else { px(0.) };
            let mut to = if row == last { x1 } else { line.x_for_index(line.len) };
            let tall = (line.font_size * 1.15).min(line_height * self.page.as_ref().map_or(1., |p| p.scale));
            if newline && row == last {
                to += tall * 0.35;
            }
            if to > from {
                let top = self.row_top(row, line_height) + (self.row_height(line_height) - tall) * 0.5;
                out.push(Bounds::new(point(self.left(row) + from, top), size(to - from, tall)));
            }
        }
        out
    }

    pub(super) fn size(&self, line_height: Pixels) -> Size<Pixels> {
        let rows = self.wrapped_lines.len() as f32 * line_height;
        let height = self.page.as_ref().map_or(rows, |p| rows * p.scale + p.above + p.below);
        let room = self.page.as_ref().map_or(px(0.), |p| p.room);
        size(self.longest_width, self.preview.unwrap_or(height) + room)
    }

    /// size's height, less the room kept clear under its words.
    pub(super) fn words_height(&self, line_height: Pixels) -> Pixels {
        self.size(line_height).height - self.page.as_ref().map_or(px(0.), |p| p.room)
    }

    pub(super) fn paint(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        let row_height = self.row_height(line_height);
        for (ix, line) in self.wrapped_lines.iter().enumerate() {
            let at = pos + point(self.left(ix), self.row_top(ix, line_height));
            // (its runs' backgrounds first: a styled input's shaded code)
            _ = line.paint_background(at, row_height, gpui::TextAlign::Left, None, window, cx);
            _ = line.paint(at, row_height, gpui::TextAlign::Left, None, window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Boundary, FontFeatures, FontStyle, FontWeight, px};

    /// Ten pixels a character, broken after the last space that fits, or inside a word longer than the line.
    fn wrap_tens(text: &str, width: Pixels) -> Vec<Boundary> {
        let count = (f32::from(width) / 10.) as usize;
        let (mut out, mut start, mut word) = (Vec::new(), 0, 0);
        let chars: Vec<(usize, char)> = text.char_indices().collect();
        for i in 0..chars.len() {
            if i > 0 && chars[i - 1].1 == ' ' && chars[i].1 != ' ' { word = i; }
            if i - start >= count {
                start = if word > start { word } else { i };
                out.push(Boundary { ix: chars[start].0, next_indent: 0 });
            }
        }
        out
    }

    fn cornered(text: &Rope, corner: Pixels, max: usize) -> TextWrapper {
        let mut wrapper = TextWrapper::new(gpui::font("Arial"), px(12.), Some(px(200.)));
        wrapper.corner = Some((corner, max));
        wrapper._update(text, &(0..0), text, &mut wrap_tens);
        wrapper
    }

    #[test]
    fn controls_growing_move_only_the_words_they_cover() {
        // (three full lines, a short one, and a last that ends at 90 of 200)
        let text = Rope::from("aaaa bbbb cccc dddd eeee ffff gggg hhhh iiii jjjj\nshort\nlast line");
        let full = vec![0..20, 20..40, 40..49];
        for corner in [px(0.), px(40.), px(100.)] {
            let wrapper = cornered(&text, corner, 10);
            assert_eq!(wrapper.lines[0].wrapped_lines, full);
            assert_eq!(wrapper.lines[2].wrapped_lines, vec![0..9]);
            assert_eq!(wrapper.len(), 5);
        }
        // A last line that runs under them gives up its last word, and no more.
        let text = Rope::from("aaaa bbbb cccc dddd eeee ffff gggg");
        assert_eq!(cornered(&text, px(40.), 10).lines[0].wrapped_lines, vec![0..20, 20..34]);
        assert_eq!(cornered(&text, px(100.), 10).lines[0].wrapped_lines, vec![0..20, 20..30, 30..34]);
        // One with nowhere to break is broken as a full line of it would be, on a character.
        let text = Rope::from("ééééééééééééééé");
        assert_eq!(cornered(&text, px(100.), 10).lines[0].wrapped_lines, vec![0..28, 28..30]);
        // A word too long to go beside them whole starts on the line above.
        let text = Rope::from("aaaa bbbbbbbbbbbb");
        assert_eq!(cornered(&text, px(100.), 10).lines[0].wrapped_lines.last(), Some(&(15..17)));
        // A space typed after a word that just fits doesn't send it down.
        let text = Rope::from("aaaa bbbbb ");
        assert_eq!(cornered(&text, px(100.), 10).lines[0].wrapped_lines, vec![0..11]);
    }

    #[test]
    fn controls_growing_never_move_them_under_the_text() {
        let nine = Rope::from("a\nb\nc\nd\ne\nf\ng\nh\naaaa bbbb cccc dddd");
        let ten = Rope::from(format!("{nine}\nmore"));
        for corner in [px(0.), px(40.), px(100.)] {
            assert!(!cornered(&nine, corner, 10).footer);
            assert!(cornered(&ten, corner, 10).footer);
            assert_eq!(cornered(&ten, corner, 10).len(), 10);
        }
        assert_eq!(cornered(&nine, px(100.), 10).len(), 10);
    }

    #[test]
    fn an_edit_joins_the_split_line_again_first() {
        let mut text = Rope::from("first\naaaa bbbb cccc dddd");
        let mut wrapper = cornered(&text, px(100.), 10);
        assert_eq!(wrapper.lines[1].wrapped_lines, vec![0..15, 15..19]);
        // (typing after it, a new line under it, an edit above it, and the new line gone)
        for (range, new, wants) in [
            (25..25, " ee", vec![0..20, 20..22]),
            (28..28, "\nend", vec![0..20, 20..22]),
            (0..5, "f", vec![0..20, 20..22]),
            (21..28, "", vec![0..15, 15..19]),
        ] {
            let changed = format!("{}{new}{}", text.slice(..range.start), text.slice(range.end..));
            let changed = Rope::from(changed);
            wrapper._update(&changed, &range, &Rope::from(new), &mut wrap_tens);
            text = changed;
            assert_eq!(wrapper.lines[1].wrapped_lines, wants, "{text}");
            assert_eq!(wrapper.len(), wrapper.lines.iter().map(|l| l.lines_len()).sum::<usize>());
        }
    }

    #[test]
    fn inline_controls_follow_the_tail_and_clear_the_scrolling_viewport() {
        let mut wrapper = TextWrapper::new(gpui::font("Arial"), px(12.), Some(px(100.)));
        wrapper.corner = Some((px(40.), 5));
        let mut wrap = |text: &str, width: Pixels| {
            let count = (f32::from(width) / 10.) as usize;
            text.char_indices().enumerate()
                .filter(|(i, _)| *i > 0 && *i % count == 0)
                .map(|(_, (ix, _))| Boundary { ix, next_indent: 0 })
                .collect::<Vec<_>>()
        };
        let mut text = Rope::from("first line\n0123456789abcdeféghi");
        wrapper._update(&text, &(0..0), &text, &mut wrap);
        assert_eq!(wrapper.lines[0].wrapped_lines, vec![0..10]);
        assert_eq!(wrapper.lines[1].wrapped_lines, vec![0..10, 10..20, 20..21]);
        assert_eq!(wrapper.len(), 4);
        assert!(!wrapper.footer);

        // A short final line frees all of the width immediately above it.
        for extra in ["\nnew", "\nabcdefgh"] {
            let at = text.len();
            text = Rope::from(format!("{text}{extra}"));
            wrapper._update(&text, &(at..at), &Rope::from(extra), &mut wrap);
            assert_eq!(wrapper.lines[1].wrapped_lines, vec![0..10, 10..21]);
            if extra == "\nnew" {
                assert_eq!(wrapper.len(), 4);
                assert!(!wrapper.footer);
            }
        }
        // Splitting the last line would overflow the five-line viewport.
        assert!(wrapper.footer);
        assert_eq!(wrapper.len(), 5);
        assert_eq!(wrapper.lines[3].wrapped_lines, vec![0..8]);

        // Editing earlier lines must restore and reapply the split just once.
        let shorter = Rope::from(text.slice(11..));
        wrapper._update(&shorter, &(0..11), &Rope::new(), &mut wrap);
        assert!(!wrapper.footer);
        assert_eq!(wrapper.len(), 5);
        assert_eq!(wrapper.lines[2].wrapped_lines, vec![0..7, 7..8]);
        wrapper._update(&text, &(0..0), &Rope::from("first line\n"), &mut wrap);
        assert!(wrapper.footer);
        assert_eq!(wrapper.len(), 5);
        assert_eq!(wrapper.lines[3].wrapped_lines, vec![0..8]);
    }

    /// Code is as wide as its own font has it, and breaks where any text does.
    #[gpui::test]
    fn code_in_a_line_is_wrapped_by_its_own_widths(cx: &mut gpui::TestAppContext) {
        cx.update(|cx| {
            let mut wrapper = cx.text_system().line_wrapper(gpui::font("Arial"), px(10.));
            let mut wrap = |line: &str, code: &[Range<usize>], more: f32, width: f32| -> Vec<usize> {
                let code: Vec<Stretch> = code.iter().map(|r| (r.clone(), None, None)).collect();
                let fragments = mixed_fragments(line, &code, |_, _| px(more));
                wrapper.wrap_line(&fragments, px(width), gpui::IndentAdjustment::NoIndent).map(|b| b.ix).collect()
            };
            let line = "see rust/gpui-kit/src now";
            let plain = wrap(line, &[], 0., 80.);
            assert_eq!(wrap(line, &[4..21], 0., 80.), plain, "no wider: as text is");
            let wider = wrap(line, &[4..21], 6., 80.);
            assert!(wider.len() > plain.len(), "{wider:?} {plain:?}");
            assert!(wider.iter().all(|ix| line[..*ix].ends_with(['/', '-', ' '])), "after a / or -: {wider:?}");
            // (a family of four, one letter to the eye, is never cut)
            let family = "a 👨‍👩‍👧‍👦👨‍👩‍👧‍👦 b";
            let one = "👨‍👩‍👧‍👦".len();
            assert!(wrap(family, &[2..2 + 2 * one], 4., 30.).iter().all(|ix| *ix <= 2 || (ix - 2) % one == 0 || *ix > 2 + 2 * one));
        });
    }

    /// Bold words with code in them: each stretch once, in order, the code's its own; hidden markup counted out.
    #[test]
    fn bold_words_are_measured_round_the_code_in_them() {
        let text = "**ab `cd` ef** @g";
        let mut style = PageLine { code: Some(("Mono".into(), vec![6..8])), ..Default::default() };
        style.bold = vec![(2..12, FontWeight::BOLD), (15..17, FontWeight::SEMIBOLD)];
        for hidden in [0..2, 5..6, 8..9, 12..14] {
            style.spans.hide(hidden);
        }
        let map = DisplayMap::new(text, &style.spans).unwrap();
        let drawn = map.text().to_owned();
        assert_eq!(drawn, "ab cd ef @g");
        let of = |part: Range<usize>| -> Vec<(String, bool, Option<FontWeight>)> {
            let from = part.start;
            let all = stretches_in(&style, Some(&map), part);
            all.into_iter().map(|(r, family, weight)| (drawn[from + r.start..from + r.end].to_owned(), family.is_some(), weight)).collect()
        };
        let bold = |s: &str| (s.to_owned(), false, Some(FontWeight::BOLD));
        let semibold = ("@g".to_owned(), false, Some(FontWeight::SEMIBOLD));
        assert_eq!(of(0..11), [bold("ab "), ("cd".into(), true, None), bold(" ef"), semibold.clone()]);
        assert_eq!(of(4..11), [("d".into(), true, None), bold(" ef"), semibold]);
    }

    #[test]
    fn test_update() {
        let font = gpui::Font {
            family: "Arial".into(),
            weight: FontWeight::default(),
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        };

        let mut wrapper = TextWrapper::new(font, px(14.), None);
        let mut text = Rope::from(
            "Hello, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。",
        );

        fn fake_wrap_line(_line: &str, _wrap_width: Pixels) -> Vec<Boundary> {
            vec![]
        }

        #[track_caller]
        fn assert_wrapper_lines(text: &Rope, wrapper: &TextWrapper, expected_lines: &[&[&str]]) {
            let mut actual_lines = vec![];
            let mut offset = 0;
            for line in wrapper.lines.iter() {
                actual_lines.push(
                    line.wrapped_lines
                        .iter()
                        .map(|range| text.slice(offset + range.start..offset + range.end))
                        .collect::<Vec<_>>(),
                );
                // +1 \n
                offset += line.len() + 1;
            }
            assert_eq!(actual_lines, expected_lines);
        }

        wrapper._update(&text, &(0..text.len()), &text, &mut fake_wrap_line);
        assert_eq!(wrapper.lines.len(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["Hello, 世界!\r"],
                &["This is second line."],
                &["This is third line."],
                &["这里是第 4 行。"],
            ],
        );

        // Add a new text to end
        let range = text.len()..text.len();
        let new_text = "New text";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "Hello, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines.len(), 4);
        assert_eq!(wrapper.lines.len(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["Hello, 世界!\r"],
                &["This is second line."],
                &["This is third line."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Replace first line `Hello` to `AAA`
        let range = 0..5;
        let new_text = "AAA";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "AAA, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines.len(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["AAA, 世界!\r"],
                &["This is second line."],
                &["This is third line."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Remove the second line
        let start_offset = text.line_start_offset(1);
        let end_offset = text.line_end_offset(1);
        let range = start_offset..end_offset + 1;
        text.replace(range.clone(), "");
        wrapper._update(&text, &range, &Rope::from(""), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "AAA, 世界!\r\nThis is third line.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines.len(), 3);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["AAA, 世界!\r"],
                &["This is third line."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Replace the first 2 lines to "This is a new line."
        let range = text.line_start_offset(0)..text.line_end_offset(1) + 1;
        let new_text = "This is a new line.\nThis is new line 2.\n";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a new line.\nThis is new line 2.\n这里是第 4 行。New text"
        );
        assert_eq!(wrapper.lines.len(), 3);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["This is a new line."],
                &["This is new line 2."],
                &["这里是第 4 行。New text"],
            ],
        );

        // Add a new line at the end
        let range = text.len()..text.len();
        let new_text = "\nThis is a new line at the end.";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a new line.\nThis is new line 2.\n这里是第 4 行。New text\nThis is a new line at the end."
        );
        assert_eq!(wrapper.lines.len(), 4);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["This is a new line."],
                &["This is new line 2."],
                &["这里是第 4 行。New text"],
                &["This is a new line at the end."],
            ],
        );

        // Add a new line at the beginning
        let range = 0..0;
        let new_text = "This is a new line at the beginning.\n";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a new line at the beginning.\nThis is a new line.\nThis is new line 2.\n这里是第 4 行。New text\nThis is a new line at the end."
        );
        assert_eq!(wrapper.lines.len(), 5);
        assert_wrapper_lines(
            &text,
            &wrapper,
            &[
                &["This is a new line at the beginning."],
                &["This is a new line."],
                &["This is new line 2."],
                &["这里是第 4 行。New text"],
                &["This is a new line at the end."],
            ],
        );

        // Remove all to at least one line in `lines`.
        let range = 0..text.len();
        let new_text = "";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &Rope::from(new_text), &mut fake_wrap_line);
        assert_eq!(text.to_string(), "");
        assert_eq!(wrapper.lines.len(), 1);
        assert_eq!(wrapper.lines[0].wrapped_lines, vec![0..0]);

        // Test update_all
        let range = 0..text.len();
        let new_text = "This is a full text.\nThis is a second line.";
        text.replace(range.clone(), new_text);
        wrapper._update(&text, &range, &text, &mut fake_wrap_line);
        assert_eq!(
            text.to_string(),
            "This is a full text.\nThis is a second line."
        );
        assert_eq!(wrapper.lines.len(), 2);
    }

    #[test]
    fn test_line_layout() {
        let mut line_layout = LineLayout::new();

        let line1 = ShapedLine::default().with_len(100);
        let line2 = ShapedLine::default().with_len(50);
        let wrapped_lines = smallvec::smallvec![line1, line2];
        line_layout.set_wrapped_lines(wrapped_lines);
        assert_eq!(line_layout.len(), 150);
        assert_eq!(line_layout.wrapped_lines.len(), 2);
    }

    #[test]
    fn test_offset_to_display_point() {
        let font = gpui::Font {
            family: "Arial".into(),
            weight: FontWeight::default(),
            style: FontStyle::Normal,
            features: FontFeatures::default(),
            fallbacks: None,
        };

        let mut wrapper = TextWrapper::new(font, px(14.), None);
        wrapper.text = Rope::from(
            "Hello, 世界!\r\nThis is second line.\nThis is third line.\n这里是第 4 行。",
        );
        wrapper.lines = vec![
            // range: 0..15
            LineItem {
                page: None,
                preview: None,
                line: Rope::from("Hello, 世界!\r"),
                wrapped_lines: vec![0..15],
            },
            // range: 16..36
            LineItem {
                page: None,
                preview: None,
                line: Rope::from("This is second line."),
                wrapped_lines: vec![0..10, 10..20],
            },
            // range: 37..56
            LineItem {
                page: None,
                preview: None,
                line: Rope::from("This is third line."),
                wrapped_lines: vec![0..9, 9..15, 15..20],
            },
            // range: 57..79
            LineItem {
                page: None,
                preview: None,
                line: Rope::from("这里是第 4 行。"),
                wrapped_lines: vec![0..22],
            },
        ];

        assert_eq!(
            wrapper.offset_to_display_point(12),
            DisplayPoint::new(0, 0, 12)
        );
        assert_eq!(
            wrapper.offset_to_display_point(15),
            DisplayPoint::new(0, 0, 15)
        );

        assert_eq!(
            wrapper.offset_to_display_point(16),
            DisplayPoint::new(1, 0, 0)
        );
        assert_eq!(
            wrapper.offset_to_display_point(21),
            DisplayPoint::new(1, 0, 5)
        );
        assert_eq!(
            wrapper.offset_to_display_point(27),
            DisplayPoint::new(2, 1, 1)
        );
        assert_eq!(
            wrapper.offset_to_display_point(37),
            DisplayPoint::new(3, 0, 0)
        );
        assert_eq!(
            wrapper.offset_to_display_point(54),
            DisplayPoint::new(5, 2, 2)
        );
        assert_eq!(
            wrapper.offset_to_display_point(59),
            DisplayPoint::new(6, 0, 2)
        );

        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(6, 0, 2)),
            59
        );
        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(5, 2, 2)),
            54
        );
        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(3, 0, 0)),
            37
        );
        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(2, 1, 1)),
            27
        );
        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(1, 0, 5)),
            21
        );
        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(1, 0, 0)),
            16
        );
        assert_eq!(
            wrapper.display_point_to_offset(DisplayPoint::new(0, 0, 15)),
            15
        );
    }
}
