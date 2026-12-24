use std::ops::Range;

use gpui::{App, Font, LineFragment, Pixels, Point, ShapedLine, Size, Window, point, px, size};
use ropey::Rope;
use smallvec::SmallVec;

use crate::input::{PageLine, RopeExt};

/// A line with soft wrapped lines info.
#[derive(Debug, Clone)]
pub(super) struct LineItem {
    pub(super) preview: Option<Pixels>,
    /// The original line text, without end `\n`.
    line: Rope,
    pub(super) review_rows: usize,
    /// The soft wrapped lines relative byte range (0..line.len) of this line (Include first line).
    ///
    /// Not contains the line end `\n`.
    pub(super) wrapped_lines: Vec<Range<usize>>,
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
        self.wrapped_lines.len() + self.review_rows
    }

    /// Get the height of this line item with given line height.
    pub(super) fn height(&self, line_height: Pixels) -> Pixels {
        self.preview.unwrap_or_else(|| self.wrapped_lines.len() * line_height) + self.review_rows * line_height
    }
}

#[derive(Debug, Default)]
pub(super) struct LongestRow {
    /// The 0-based row index.
    pub row: usize,
    /// The bytes length of the longest line.
    pub len: usize,
}

/// Used to prepare the text with soft wrap to be get lines to displayed in the Editor.
///
/// After use lines to calculate the scroll size of the Editor.
pub(super) struct TextWrapper {
    pub(super) page_layout: Option<fn(&str, &App) -> Vec<PageLine>>,
    pub(super) blocks: Vec<PageLine>,
    pub(super) tables: Vec<super::page_tables::Preview>,
    text: Rope,
    /// Total wrapped lines (Inlucde the first line), value is start and end index of the line.
    soft_lines: usize,
    pub(super) reviewing: bool,
    // Source row, soft row, byte within the soft row, width of the inline controls.
    pub(super) gaps: Vec<(usize, usize, usize, Pixels)>,
    font: Font,
    font_size: Pixels,
    /// If is none, it means the text is not wrapped
    wrap_width: Option<Pixels>,
    /// The longest (row, bytes len) in characters, used to calculate the horizontal scroll width.
    pub(super) longest_row: LongestRow,
    /// The lines by split \n
    pub(super) lines: Vec<LineItem>,

    // Inline controls only affect the last visual rows. Restore their normal
    // ranges before an incremental edit moves them up the page.
    corner: Option<(Pixels, usize, usize)>,
    full_rows: Vec<(usize, Vec<Range<usize>>)>,
    pub(super) footer: bool,
    _initialized: bool,
}

#[allow(unused)]
impl TextWrapper {
    pub(super) fn new(font: Font, font_size: Pixels, wrap_width: Option<Pixels>) -> Self {
        Self {
            page_layout: None,
            blocks: Vec::new(),
            tables: Vec::new(),
            text: Rope::new(),
            font,
            font_size,
            wrap_width,
            soft_lines: 0,
            reviewing: false,
            gaps: Vec::new(),
            longest_row: LongestRow::default(),
            lines: Vec::new(),
            corner: None,
            full_rows: Vec::new(),
            footer: false,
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

    /// Rewrap the affected source lines with one virtual element per piece of
    /// proposed text. Only the wrapper sees the virtual indices.
    pub(super) fn insertions(&mut self, requests: &[(usize, Pixels)], window: &Window, cx: &mut App) -> Vec<(usize, usize, Pixels)> {
        self.restore_rows();
        let mut positions = Vec::new();
        let mut next = 0;
        while next < requests.len() {
            let row = self.text.offset_to_point(requests[next].0).row;
            let start = self.text.line_start_offset(row);
            let line = &mut self.lines[row];
            let text = line.line.to_string();
            let block = self.blocks[row];
            let inset = block.inset();
            let marker = if inset > px(0.) && text.starts_with("> ") { 2 } else { 0 };
            let mut last = marker;
            let mut fragments = Vec::new();
            let first = next;
            while let Some(&(offset, width)) = requests.get(next) {
                if offset > start + text.len() { break; }
                let at = (offset - start).max(last);
                fragments.push(LineFragment::text(&text[last..at]));
                fragments.push(LineFragment::element(width, 1));
                next += 1;
                last = at;
            }
            fragments.push(LineFragment::text(&text[last..]));
            let size = self.font_size * block.scale();
            let mut wrapper = cx.text_system().line_wrapper(self.font.clone(), size);
            let width = (self.wrap_width.unwrap_or(Pixels::MAX) - inset).max(px(1.));
            let breaks = wrapper.wrap_line(&fragments, width, gpui::IndentAdjustment::NoIndent);
            self.full_rows.push((row, std::mem::take(&mut line.wrapped_lines)));
            let mut cursor = first;
            let mut from = 0;
            for boundary in breaks.into_iter().map(|b| b.ix + marker)
                .chain(std::iter::once(text.len() + next - first)) {
                let mut shift = px(0.);
                let soft = line.wrapped_lines.len();
                while cursor < next {
                    let (at, w) = requests[cursor];
                    let local = (at - start).max(marker);
                    if local + cursor - first >= boundary { break; }
                    let prefix = &text[from.max(marker)..local];
                    let run = gpui::TextRun { len: prefix.len(), font: self.font.clone(), color: gpui::black(),
                        background_color: None, underline: None, strikethrough: None };
                    let x = window.text_system().shape_line(prefix.to_owned().into(), size, &[run], None).width;
                    positions.push((row, soft, inset + x + shift));
                    self.gaps.push((row, soft, local - from, w));
                    shift += w;
                    cursor += 1;
                }
                let end = boundary - (cursor - first);
                line.wrapped_lines.push(from..end);
                from = end;
            }
        }
        self.soft_lines = self.lines.iter().map(LineItem::lines_len).sum();
        positions
    }

    /// Skip display-only lines in either direction, including continuation
    /// lines occupied entirely by a long inline replacement.
    pub(super) fn source_row(&self, desired: usize, down: bool) -> usize {
        if !self.reviewing { return desired; }
        let mut n = 0;
        let mut previous = 0;
        for line in &self.lines {
            for (ix, range) in line.wrapped_lines.iter().enumerate() {
                if !range.is_empty() || ix + 1 == line.wrapped_lines.len() {
                    if n == desired { return n; }
                    if n > desired { return if down { n } else { previous }; }
                    previous = n;
                }
                n += 1;
            }
            n += line.review_rows;
        }
        previous
    }

    /// Reserve display rows below a source line. These have no byte ranges,
    /// so the caret, clipboard, search and undo only ever see the real text.
    pub(super) fn review_space(&mut self, requests: &[(usize, usize)], height: Pixels) -> Vec<Pixels> {
        self.reviewing = !requests.is_empty();
        let mut tops = vec![px(0.); requests.len()];
        let mut top = px(0.);
        let mut jobs = requests.iter().enumerate().peekable();
        for (row, line) in self.lines.iter_mut().enumerate() {
            self.soft_lines -= line.review_rows;
            line.review_rows = 0;
            top += line.height(height);
            while jobs.peek().is_some_and(|(_, (r, _))| *r == row) {
                let (index, (_, count)) = jobs.next().unwrap();
                tops[index] = top;
                line.review_rows += count;
                top += *count * height;
            }
            self.soft_lines += line.review_rows;
        }
        tops
    }

    /// Get the line item by row index.
    #[inline]
    pub(super) fn line(&self, row: usize) -> Option<&LineItem> {
        self.lines.iter().skip(row).next()
    }

    pub(super) fn set_corner(&mut self, corner: Option<(Pixels, usize, usize)>, cx: &mut App) -> bool {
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

    pub(super) fn page_height(&self, line: Pixels) -> Pixels {
        self.lines.iter().fold(px(0.), |h, row| h + row.height(line))
    }

    fn restore_rows(&mut self) {
        self.gaps.clear();
        for (row, ranges) in self.full_rows.drain(..) {
            self.lines[row].wrapped_lines = ranges;
        }
    }

    /// Keep shaping, hit testing, selection and caret movement on one set of
    /// byte ranges. Once scrolling is necessary, any row can be at the bottom,
    /// so the controls get their own space below the full-width viewport.
    fn wrap_corner<F>(&mut self, wrap: &mut F)
    where
        F: FnMut(&str, Pixels) -> Vec<gpui::Boundary>,
    {
        self.footer = false;
        let (Some((width, mut rows, max)), Some(full)) = (self.corner, self.wrap_width) else {
            return;
        };
        let narrow = full - width;
        let count = self.soft_lines;
        if count <= max && narrow >= self.font_size * 3. {
            for (row, item) in self.lines.iter_mut().enumerate().rev() {
                if rows == 0 { break; }
                let lines = &mut item.wrapped_lines;
                let start = lines.len().saturating_sub(rows);
                let Some(tail) = lines.get(start) else { continue };
                let offset = tail.start;
                let text = item.line.slice(offset..).to_string();
                let breaks = wrap(&text, narrow);
                if !breaks.is_empty() {
                    self.full_rows.push((row, lines.clone()));
                    self.soft_lines -= lines.len() - start;
                    lines.truncate(start);
                    let mut from = offset;
                    for boundary in breaks {
                        let to = offset + boundary.ix;
                        if to > from && to < item.line.len() {
                            lines.push(from..to);
                            from = to;
                        }
                    }
                    lines.push(from..item.line.len());
                    self.soft_lines += lines.len() - start;
                }
                rows = rows.saturating_sub(lines.len());
            }
            if self.soft_lines <= max { return; }
        }
        self.restore_rows();
        self.soft_lines = count;
        self.footer = true;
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
        if let Some(layout) = self.page_layout {
            let raw = changed_text.to_string();
            self.restore_rows();
            // Reflowing an unchanged page does not need another Markdown parse.
            if self.blocks.is_empty() || &self.text != changed_text {
                self.tables = super::page_tables::reparse(&raw, &self.tables);
            }
            let blocks = layout(&raw, cx);
            // A changed fence may restyle lines beyond the edited range.
            let old_end = self.text.offset_to_point(range.end.min(self.text.len())).row + 1;
            let new_end = changed_text.offset_to_point(range.start + new_text.len()).row + 1;
            let first = self.text.offset_to_point(range.start.min(self.text.len())).row;
            let unchanged = self.blocks.get(..first) == blocks.get(..first)
                && self.blocks.get(old_end..).zip(blocks.get(new_end..)).is_some_and(|(a, b)| {
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| a.scale() == b.scale() && a.inset() == b.inset())
            });
            self.blocks = blocks;
            if !unchanged && (range.start > 0 || range.end < self.text.len()) {
                let whole = 0..self.text.len();
                return self.update_wrapped(changed_text, &whole, changed_text, cx);
            }
        }
        self.update_wrapped(changed_text, range, new_text, cx);
    }

    fn update_wrapped(&mut self, changed_text: &Rope, range: &Range<usize>, new_text: &Rope, cx: &mut App) {
        let mut line_wrapper = cx
            .text_system()
            .line_wrapper(self.font.clone(), self.font_size);
        self._update(
            changed_text,
            range,
            new_text,
            &mut |line_str, wrap_width| {
                line_wrapper
                    .wrap_line(&[LineFragment::text(line_str)], wrap_width, gpui::IndentAdjustment::NoIndent)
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
        self.restore_rows();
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

            // If wrap_width is Pixels::MAX, skip wrapping to disable word wrap
            if let Some(wrap_width) = wrap_width {
                // Here only have wrapped line, if there is no wrap meet, the `line_wraps` result will empty.
                let style = self.blocks.get(new_start_row + ix).copied().unwrap_or_default();
                let width = ((wrap_width - style.inset()) / style.scale()).max(px(1.));
                let marker = if style.inset() > px(0.) && line_str.starts_with('>') {
                    if line_str.starts_with("> ") { 2 } else { 1 }
                } else { 0 };
                for boundary in wrap_line(&line_str[marker..], width) {
                    let end = marker + boundary.ix;
                    wrapped_lines.push(prev_boundary_ix..end);
                    prev_boundary_ix = end;
                }
            }

            // Reset of the line
            if !line_str[prev_boundary_ix..].is_empty() || prev_boundary_ix == 0 {
                wrapped_lines.push(prev_boundary_ix..line.len());
            }

            new_lines.push(LineItem {
                preview: None,
                line: Rope::from(line),
                review_rows: 0,
                wrapped_lines,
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
        let ix = line.wrapped_lines.len().saturating_sub(1);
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

    pub(crate) fn display_point_to_point(&self, point: DisplayPoint) -> tree_sitter::Point {
        let offset = self.display_point_to_offset(point);
        self.text.offset_to_point(offset)
    }

    pub(crate) fn point_to_display_point(&self, point: tree_sitter::Point) -> DisplayPoint {
        let offset = self.text.point_to_offset(point);
        self.offset_to_display_point(offset)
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
    pub(super) marker: Pixels,
    pub(super) inset: Pixels,
    /// Total bytes length of this line.
    len: usize,
    /// The soft wrapped lines of this line (Include the first line).
    pub(crate) wrapped_lines: SmallVec<[ShapedLine; 1]>,
    pub(crate) longest_width: Pixels,
    pub(super) review_rows: usize,
}

impl LineLayout {
    pub(crate) fn new() -> Self {
        Self {
            inset: px(0.),
            marker: px(0.),
            preview: None,
            len: 0,
            longest_width: px(0.),
            review_rows: 0,
            wrapped_lines: SmallVec::new(),
        }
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

    #[inline]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    pub(super) fn left(&self, row: usize) -> Pixels {
        if row == 0 { self.inset - self.marker } else { self.inset }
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
        let mut acc_len = 0;
        let mut offset_y = px(0.);

        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let is_last = i + 1 == self.wrapped_lines.len();
            let line_len = if is_last { line.len + 1 } else { line.len };

            let range = acc_len..(acc_len + line_len);
            if range.contains(&offset) {
                let x = line.x_for_index(offset.saturating_sub(acc_len));
                return Some(point((self.left(i) + x).max(self.inset), offset_y));
            }
            acc_len += line_len;
            offset_y += line_height;
        }

        None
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

    /// Get the index for the given position (x, y) in this line layout.
    ///
    /// The `pos` is relative to the top-left corner of this line layout, start from (0, 0)
    /// The return value is a local byte index in this line layout, start from 0.
    pub(super) fn closest_index_for_position(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
    ) -> Option<usize> {
        let mut offset = 0;
        let mut line_top = px(0.);
        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let is_last = i + 1 == self.wrapped_lines.len();
            let line_bottom = line_top + line_height;
            if pos.y >= line_top && pos.y < line_bottom {
                let mut ix = line.closest_index_for_x(pos.x - self.left(i));
                if !is_last && ix == line.text.len() {
                    // For soft wrap line, we can't put the cursor at the end of the line.
                    let c_len = line.text.chars().last().map(|c| c.len_utf8()).unwrap_or(0);
                    ix = ix.saturating_sub(c_len);
                }
                return Some(offset + ix);
            }

            offset += line.text.len();
            line_top = line_bottom;
        }

        None
    }

    pub(super) fn index_for_position(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
    ) -> Option<usize> {
        let mut offset = 0;
        let mut line_top = px(0.);
        for (i, line) in self.wrapped_lines.iter().enumerate() {
            let line_bottom = line_top + line_height;
            if pos.y >= line_top && pos.y < line_bottom {
                let ix = line.index_for_x(pos.x - self.left(i))?;
                return Some(offset + ix);
            }

            offset += line.text.len();
            line_top = line_bottom;
        }

        None
    }

    pub(super) fn size(&self, line_height: Pixels) -> Size<Pixels> {
        size(self.longest_width, self.preview.unwrap_or_else(|| self.wrapped_lines.len() * line_height) + self.review_rows * line_height)
    }

    pub(super) fn paint(
        &self,
        pos: Point<Pixels>,
        line_height: Pixels,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (ix, line) in self.wrapped_lines.iter().enumerate() {
            // (its runs' backgrounds first: a styled input's shaded code)
            _ = line.paint_background(
                pos + point(self.left(ix), ix * line_height),
                line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
            _ = line.paint(
                pos + point(self.left(ix), ix * line_height),
                line_height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Boundary, FontFeatures, FontStyle, FontWeight, px};

    #[test]
    fn inline_controls_follow_the_tail_and_clear_the_scrolling_viewport() {
        let mut wrapper = TextWrapper::new(gpui::font("Arial"), px(12.), Some(px(100.)));
        wrapper.corner = Some((px(40.), 2, 5));
        let mut wrap = |text: &str, width: Pixels| {
            let count = (f32::from(width) / 10.) as usize;
            text.char_indices().enumerate()
                .filter(|(i, _)| *i > 0 && *i % count == 0)
                .map(|(_, (ix, _))| Boundary { ix, next_indent: 0 })
                .collect::<Vec<_>>()
        };
        let mut text = Rope::from("first line\nabcdeféghi\nend");
        wrapper._update(&text, &(0..0), &text, &mut wrap);
        assert_eq!(wrapper.lines[0].wrapped_lines, vec![0..10]);
        assert_eq!(wrapper.lines[1].wrapped_lines, vec![0..6, 6..11]);
        assert_eq!(wrapper.len(), 4);
        assert!(!wrapper.footer);

        for extra in ["\nnew", "\nmore\nrows"] {
            let at = text.len();
            text = Rope::from(format!("{text}{extra}"));
            wrapper._update(&text, &(at..at), &Rope::from(extra), &mut wrap);
            assert_eq!(wrapper.lines[1].wrapped_lines, vec![0..11]);
        }
        assert!(wrapper.footer);
        assert_eq!(wrapper.len(), 6);
    }

    #[test]
    fn proposal_rows_respect_table_height_and_do_not_add_source_bytes() {
        let mut wrapper = TextWrapper::new(gpui::font("Arial"), px(12.), None);
        let text = Rope::from("first\nold\nlast");
        wrapper._update(&text, &(0..0), &text, &mut |_, _| vec![]);
        wrapper.lines[0].preview = Some(px(45.));
        let height = px(20.);
        assert_eq!(wrapper.review_space(&[(1, 2), (1, 1)], height), vec![px(65.), px(105.)]);
        assert_eq!(wrapper.page_height(height), px(145.));
        assert_eq!(wrapper.offset_to_display_point(9).row, 1);
        assert_eq!(wrapper.offset_to_display_point(10).row, 5);
        for virtual_row in 2..5 {
            assert_eq!(wrapper.source_row(virtual_row,true),5);
            assert_eq!(wrapper.source_row(virtual_row,false),1);
        }
        assert_eq!(wrapper.display_point_to_offset(DisplayPoint::new(5, 0, 0)), 10);
        assert_eq!(wrapper.text, text);
        wrapper.review_space(&[], height);
        assert_eq!(wrapper.page_height(height), px(85.));
        assert_eq!(wrapper.len(), 3);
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
                review_rows: 0,
                preview: None,
                line: Rope::from("Hello, 世界!\r"),
                wrapped_lines: vec![0..15],
            },
            // range: 16..36
            LineItem {
                review_rows: 0,
                preview: None,
                line: Rope::from("This is second line."),
                wrapped_lines: vec![0..10, 10..20],
            },
            // range: 37..56
            LineItem {
                review_rows: 0,
                preview: None,
                line: Rope::from("This is third line."),
                wrapped_lines: vec![0..9, 9..15, 15..20],
            },
            // range: 57..79
            LineItem {
                review_rows: 0,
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
