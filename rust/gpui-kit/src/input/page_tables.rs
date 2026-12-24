//! Render a GFM table over its own Markdown rows until the user edits them.
//! Source bytes, undo, search and keyboard navigation stay in the one input.
use super::{InputState, RopeExt as _};
use crate::text::TextView;
use gpui::{
    AnyElement, Context, Focusable, InteractiveElement, IntoElement, ParentElement, SharedString,
    Styled, Window, div, px,
};
use std::ops::Range;

pub(super) struct Preview {
    cells: crate::text::TableCells,
    bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    wrapped: std::rc::Rc<std::cell::Cell<bool>>,
    pub rows: Range<usize>,
    bytes: Range<usize>,
    raw: SharedString,
    pub height: gpui::Pixels,
    pub shown: bool,
}

pub(super) fn parse(text: &str) -> Vec<Preview> {
    use markdown::{ParseOptions, mdast::Node, to_mdast};
    if !text
        .lines()
        .any(|line| line.contains('|') && line.contains('-'))
    {
        return Vec::new();
    }
    let Ok(Node::Root(root)) = to_mdast(text, &ParseOptions::gfm()) else {
        return Vec::new();
    };
    root.children
        .into_iter()
        .filter_map(|node| {
            let Node::Table(t) = node else { return None };
            let pos = t.position?;
            let bytes = pos.start.offset..pos.end.offset;
            Some(Preview {
                cells: Default::default(),
                bounds: Default::default(),
                wrapped: Default::default(),
                raw: text.get(bytes.clone())?.to_owned().into(),
                rows: pos.start.line - 1..pos.end.line,
                bytes,
                height: px(0.),
                shown: false,
            })
        })
        .collect()
}

pub(super) fn reparse(text: &str, previous: &[Preview]) -> Vec<Preview> {
    let measured: std::collections::HashMap<_, _> = previous
        .iter()
        .map(|t| (t.raw.as_ref(), (t.height, t.shown)))
        .collect();
    let mut tables = parse(text);
    for table in &mut tables {
        if let Some(&(height, shown)) = measured.get(table.raw.as_ref()) {
            table.height = height;
            table.shown = shown;
        }
    }
    tables
}

impl InputState {
    /// The rendered cell may be far from its underlying (wrapped) Markdown.
    /// Use the painted text to resolve page and @ links in the correct column.
    pub(super) fn cell_offset(&self, point: gpui::Point<gpui::Pixels>) -> Option<usize> {
        self.text_wrapper
            .tables
            .iter()
            .filter(|t| t.shown)
            .find_map(|table| {
                table
                    .cells
                    .borrow()
                    .iter()
                    .find_map(|(range, text, layout)| {
                        if !layout.bounds().contains(&point) {
                            return None;
                        }
                        let index = layout.index_for_position(point).ok()?;
                        let raw = table.raw.get(range.clone())?;
                        let offset = raw.find(text.as_ref())?;
                        Some(table.bytes.start + range.start + offset + index)
                    })
            })
    }

    /// Last painted preview bounds and wrap mode.
    pub fn table_layout_at(&self, byte: usize) -> Option<(gpui::Bounds<gpui::Pixels>, bool)> {
        let t = self
            .text_wrapper
            .tables
            .iter()
            .find(|t| t.shown && t.bytes.contains(&byte))?;
        Some((t.bounds.get()?, t.wrapped.get()))
    }

    /// Whether this byte is displayed inside a formatted table instead of editable text.
    pub fn table_preview_at(&self, byte: usize) -> bool {
        self.text_wrapper
            .tables
            .iter()
            .any(|table| table.shown && table.bytes.contains(&byte))
    }

    pub(super) fn page_tables(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        if self.text_wrapper.tables.is_empty() {
            return Vec::new();
        }
        let focused = self.focus_handle(cx).is_focused(window);
        let selection = self.selection_range();
        let line = window.line_height();
        let editor = cx.weak_entity();
        let changes = self
            .page_changes
            .as_ref()
            .map(|get| get(self))
            .unwrap_or_default();
        let matches = self
            .search_panel
            .as_ref()
            .and_then(|panel| panel.read(cx).matcher().map(|m| m.matched_ranges.clone()));
        let wrapper = &mut self.text_wrapper;
        for table in &mut wrapper.tables {
            let overlaps = |range: &Range<usize>| {
                range.start < table.bytes.end && range.end > table.bytes.start
            };
            table.shown = if changes.iter().any(overlaps)
                || matches
                    .as_ref()
                    .is_some_and(|ranges| ranges.iter().any(overlaps))
            {
                false
            } else if selection.is_empty() {
                !focused
                    || selection.start < table.bytes.start
                    || selection.start >= table.bytes.end
            } else {
                selection.end <= table.bytes.start || selection.start >= table.bytes.end
            };
        }
        wrapper.table_space();
        self.mode.update_auto_grow(wrapper);
        let mut elements = Vec::new();
        let mut from = 0;
        let mut top = px(0.);
        for table in &wrapper.tables {
            if !table.shown || table.rows.end > wrapper.lines.len() {
                continue;
            }
            let first = table.rows.start;
            for row in &wrapper.lines[from..first] {
                top += row.height(line);
            }
            from = first;
            let measured = table.bounds.clone();
            let edit = editor.clone();
            let measure = editor.clone();
            let key = format!("page-table-{}-{first}", cx.entity_id());
            let formatted = TextView::markdown(key, table.raw.clone(), window, cx)
                .selectable(true)
                .edit_table(crate::text::TableClick {
                    cells: table.cells.clone(),
                    wrapped: table.wrapped.clone(),
                    edit: std::rc::Rc::new(move |row, window, cx| {
                        let _ = edit.update(cx, |state, cx| {
                            // The alignment line sits between the header and first data row.
                            let index = first + row + usize::from(row > 0);
                            if index >= state.text.lines_len() {
                                return;
                            }
                            let at = state.text.line_start_offset(index);
                            state.set_cursor(at, window, cx);
                            state.focus(window, cx);
                        });
                    }),
                });
            elements.push(
                div()
                    .absolute()
                    .top(top)
                    .left_0()
                    .right_0()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(formatted)
                    .on_children_prepainted(move |bounds, _, cx| {
                        let Some(b) = bounds.first() else { return };
                        measured.set(Some(*b));
                        let height = b.size.height;
                        if measure.upgrade().is_some_and(|input| {
                            input
                                .read(cx)
                                .text_wrapper
                                .tables
                                .iter()
                                .any(|t| t.rows.start == first && t.height != height)
                        }) {
                            let measure = measure.clone();
                            cx.defer(move |cx| {
                                let _ = measure.update(cx, |state, cx| {
                                    if let Some(t) = state
                                        .text_wrapper
                                        .tables
                                        .iter_mut()
                                        .find(|t| t.rows.start == first)
                                    {
                                        t.height = height;
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    })
                    .into_any_element(),
            );
        }
        elements
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn unchanged_table_keeps_measured_height_when_text_moves() {
        let raw = "| Label |\n| --- |\n| [map](https://example.org/long) |";
        let mut old = super::parse(raw);
        old[0].height = gpui::px(81.25);
        old[0].shown = true;
        let new = super::reparse(&format!("Above\n\n{raw}\n\nBelow"), &old);
        assert!(new[0].shown);
        assert_eq!(new[0].height, gpui::px(81.25));
        assert_eq!(new[0].rows.start, 2);
    }

    #[test]
    fn only_real_pipe_tables_get_page_previews() {
        let text = "Rain 🌧\n\n| Station | Count |\n| --- | --- |\n| North | 3 |\n\n```\n| a | b |\n|---|---|\n```";
        let tables = super::parse(text);
        assert_eq!(tables.len(), 1);
        assert_eq!(tables[0].rows, 2..5);
        assert_eq!(
            &text[tables[0].bytes.clone()],
            "| Station | Count |\n| --- | --- |\n| North | 3 |"
        );
    }
}
