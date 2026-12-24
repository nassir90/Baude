use gpui::{Context, Point, Window};

use crate::input::{
    InputState, MoveDown, MoveEnd, MoveHome, MoveLeft, MovePageDown, MovePageUp, MoveRight,
    MoveToEnd, MoveToNextWord, MoveToPreviousWord, MoveToStart, MoveUp, RopeExt as _,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum MoveDirection {
    Up,
    Down,
}

impl InputState {
    /// Called after moving the cursor. Updates preferred_column if we know where the cursor now is.
    pub(super) fn update_preferred_column(&mut self) {
        let Some(last_layout) = &self.last_layout else {
            self.preferred_column = None;
            return;
        };

        let point = self.text.offset_to_point(self.cursor());
        let row = point.row.saturating_sub(last_layout.visible_range.start);
        let Some(line) = last_layout.lines.get(row) else {
            self.preferred_column = None;
            return;
        };

        let Some(pos) = line.position_for_index(point.column, last_layout.line_height) else {
            self.preferred_column = None;
            return;
        };

        self.preferred_column = Some((pos.x, point.column));
    }

    /// Move the cursor to the given offset.
    ///
    /// The offset is the UTF-8 offset.
    ///
    /// Ensure the offset use self.next_boundary or self.previous_boundary to get the correct offset.
    pub(crate) fn move_to(
        &mut self,
        offset: usize,
        direction: Option<MoveDirection>,
        cx: &mut Context<Self>,
    ) {
        let offset = self.past_lead(offset.clamp(0, self.text.len()), true);
        self.selected_range = (offset..offset).into();
        self.went_vertically = false;
        self.scroll_to(offset, direction, cx);
        self.pause_blink_cursor(cx);
        self.update_preferred_column();
        self.hide_context_menu(cx);
        self.clear_inline_completion(cx);
        cx.notify()
    }

    /// Move the cursor vertically by one line (up or down) while preserving the column if possible.
    ///
    /// move_lines: Number of lines to move vertically (positive for down, negative for up).
    pub(super) fn move_vertical(
        &mut self,
        move_lines: isize,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode.is_single_line() {
            return;
        }
        // (a page's caret line showed its markup after the caret was put there, which may have moved it)
        if self.text_wrapper.page_layout.is_some() && !self.went_vertically {
            self.update_preferred_column();
        }
        let Some(last_layout) = &self.last_layout else {
            return;
        };

        let offset = self.cursor();
        let was_preferred_column = self.preferred_column;

        let mut display_point = self.text_wrapper.offset_to_display_point(offset);
        display_point.row = display_point.row.saturating_add_signed(move_lines);
        display_point.column = 0;
        // (a row that's all words put in has no place for the caret: on past it, or stay if there's no more)
        if self.text_wrapper.page_layout.is_some() {
            match self.text_wrapper.caret_row(display_point.row, move_lines.signum()) {
                Some(row) => display_point.row = row,
                None => return,
            }
        }
        let mut new_offset = self.text_wrapper.display_point_to_offset(display_point);

        if let Some((preferred_x, column)) = was_preferred_column {
            // Get display point again to update local_row.
            // (a page's by its row: the offset at a row's start may be drawn on the row above, before words put in)
            let (next_row, local_row) = match self.text_wrapper.page_layout {
                Some(_) => self.text_wrapper.line_at_row(display_point.row),
                None => (
                    self.text.offset_to_point(new_offset).row,
                    self.text_wrapper.offset_to_display_point(new_offset).local_row,
                ),
            };
            let line_start_offset = self.text.line_start_offset(next_row);

            // If in visible range, prefer to use position to get column.
            if let Some(line) = last_layout.line(next_row) {
                if let Some(x) = line.closest_index_for_position(
                    Point {
                        x: preferred_x,
                        y: line.row_top(local_row, last_layout.line_height),
                    },
                    last_layout.line_height,
                ) {
                    new_offset = line_start_offset + x;
                }
            } else {
                // Not in visible range, use column directly.
                let max_line_len = self.text.slice_line(next_row).len();
                new_offset = line_start_offset + column.min(max_line_len);
            }
        }

        // (a place in words put in is where they were put, which may be drawn on the row above: the first of this
        // row's own words instead)
        if self.text_wrapper.page_layout.is_some()
            && self.text_wrapper.offset_to_display_point(new_offset).row < display_point.row
        {
            let next = self.next_boundary(new_offset);
            if self.text_wrapper.offset_to_display_point(next).row == display_point.row {
                new_offset = next;
            }
        }

        self.pause_blink_cursor(cx);
        let direction = if move_lines < 0 {
            MoveDirection::Up
        } else {
            MoveDirection::Down
        };
        self.move_to(new_offset, Some(direction), cx);
        // Set back the preferred_column
        self.preferred_column = was_preferred_column;
        self.went_vertically = true;
        cx.notify();
    }

    /// An offset inside a hidden stretch of the page moved to its end that way: a step of the caret is one that's seen.
    pub(super) fn past_hidden(&self, offset: usize, forward: bool) -> usize {
        self.text_wrapper.hidden_around(offset).map_or(offset, |r| if forward { r.end } else { r.start })
    }

    /// An offset in or before the mark its line starts with (LineSpans::lead) moved past it, or back to the end of
    /// the line above if there's one.
    pub(super) fn past_lead(&self, offset: usize, forward: bool) -> usize {
        let (start, lead) = self.text_wrapper.lead(offset);
        if offset >= start + lead {
            offset
        } else if forward || start == 0 {
            start + lead
        } else {
            start - 1
        }
    }

    /// The caret right after the mark its line starts with: what Backspace takes of it (all, or its last part).
    pub(super) fn lead_behind(&self) -> Option<std::ops::Range<usize>> {
        let at = self.cursor();
        let (start, lead) = self.text_wrapper.lead(at);
        (lead > 0 && at == start + lead).then(|| start + self.text_wrapper.lead_step(at)..at)
    }

    /// The caret, if text changed around it, out of the mark its line starts with.
    pub(super) fn settle_caret(&mut self) {
        if self.selected_range.is_empty() {
            let at = self.past_lead(self.cursor().min(self.text.len()), true);
            self.selected_range = (at..at).into();
        }
    }

    /// Where a delete forward to a line's start ends: past the mark it starts with, as its words join the line above.
    /// An empty line above is taken alone, and the mark stays.
    pub(super) fn joined(&self, to: usize) -> usize {
        let from = self.cursor().min(self.selected_range.start);
        let row = self.text.offset_to_point(from).row;
        if self.text.line_start_offset(row) == self.text.line_end_offset(row) {
            let (start, lead) = self.text_wrapper.lead(to);
            if lead > 0 && to <= start + lead { start } else { to }
        } else {
            self.past_lead(to, true)
        }
    }

    pub(super) fn left(&mut self, _: &MoveLeft, _: &mut Window, cx: &mut Context<Self>) {
        self.pause_blink_cursor(cx);
        if self.selected_range.is_empty() {
            let to = self.past_hidden(self.previous_boundary(self.cursor()), false);
            self.move_to(self.past_lead(to, false), None, cx);
        } else {
            self.move_to(self.selected_range.start, None, cx)
        }
    }

    pub(super) fn right(&mut self, _: &MoveRight, _: &mut Window, cx: &mut Context<Self>) {
        self.pause_blink_cursor(cx);
        if self.selected_range.is_empty() {
            self.move_to(self.past_hidden(self.next_boundary(self.selected_range.end), true), None, cx);
        } else {
            self.move_to(self.selected_range.end, None, cx)
        }
    }

    pub(super) fn up(&mut self, action: &MoveUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_action_for_context_menu(Box::new(action.clone()), window, cx) {
            return;
        }

        if self.mode.is_single_line() {
            return;
        }

        if !self.selected_range.is_empty() {
            self.move_to(
                self.previous_boundary(self.selected_range.start.saturating_sub(1)),
                Some(MoveDirection::Up),
                cx,
            );
        }
        self.pause_blink_cursor(cx);
        self.move_vertical(-1, window, cx);
    }

    pub(super) fn down(&mut self, action: &MoveDown, window: &mut Window, cx: &mut Context<Self>) {
        if self.handle_action_for_context_menu(Box::new(action.clone()), window, cx) {
            return;
        }

        if self.mode.is_single_line() {
            return;
        }

        if !self.selected_range.is_empty() {
            self.move_to(
                self.next_boundary(self.selected_range.end.saturating_sub(1)),
                Some(MoveDirection::Down),
                cx,
            );
        }

        self.pause_blink_cursor(cx);
        self.move_vertical(1, window, cx);
    }

    pub(super) fn page_up(&mut self, _: &MovePageUp, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode.is_single_line() {
            return;
        }

        let Some(last_layout) = &self.last_layout else {
            return;
        };

        let display_lines = (self.input_bounds.size.height / last_layout.line_height) as isize;
        self.move_vertical(-display_lines, window, cx);
    }

    pub(super) fn page_down(
        &mut self,
        _: &MovePageDown,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.mode.is_single_line() {
            return;
        }

        let Some(last_layout) = &self.last_layout else {
            return;
        };

        let display_lines = (self.input_bounds.size.height / last_layout.line_height) as isize;
        self.move_vertical(display_lines, window, cx);
    }

    pub(super) fn home(&mut self, _: &MoveHome, _: &mut Window, cx: &mut Context<Self>) {
        self.pause_blink_cursor(cx);
        let offset = self.start_of_line();
        self.move_to(offset, Some(MoveDirection::Up), cx);
    }

    pub(super) fn end(&mut self, _: &MoveEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.pause_blink_cursor(cx);
        let offset = self.end_of_line();
        self.move_to(offset, Some(MoveDirection::Down), cx);
    }

    pub(super) fn move_to_start(
        &mut self,
        _: &MoveToStart,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.move_to(0, None, cx);
    }

    pub(super) fn move_to_end(&mut self, _: &MoveToEnd, _: &mut Window, cx: &mut Context<Self>) {
        self.move_to(self.text.len(), None, cx);
    }

    pub(super) fn move_to_previous_word(
        &mut self,
        _: &MoveToPreviousWord,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.previous_start_of_word();
        self.move_to(self.past_lead(offset, false), None, cx);
    }

    pub(super) fn move_to_next_word(
        &mut self,
        _: &MoveToNextWord,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let offset = self.next_end_of_word();
        self.move_to(offset, None, cx);
    }
}
