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
    spans: std::collections::BTreeMap<usize, Vec<(Range<usize>, usize)>>,
    measured: Option<(usize, gpui::Pixels, gpui::Pixels, bool)>,
    cells: crate::text::TableCells,
    bounds: std::rc::Rc<std::cell::Cell<Option<gpui::Bounds<gpui::Pixels>>>>,
    wrapped: std::rc::Rc<std::cell::Cell<bool>>,
    pub rows: Range<usize>,
    bytes: Range<usize>,
    raw: SharedString,
    pub height: gpui::Pixels,
    pub shown: bool,
}

// Markdown gives byte positions for each leaf. Delimiters, link targets and
// cell padding are not visible bytes and must never count towards a hit.
fn spans(
    node: &markdown::mdast::Node,
    text: &str,
    base: usize,
    at: &mut usize,
    out: &mut Vec<(Range<usize>, usize)>,
) {
    use markdown::mdast::Node;
    if let Some(children) = node.children() {
        for child in children {
            spans(child, text, base, at, out);
        }
        return;
    }
    let Some(pos) = node.position() else { return };
    let Some(raw) = text.get(pos.start.offset..pos.end.offset) else { return };
    let start = pos.start.offset - base;
    match node {
        Node::Text(t) => written(&t.value, raw, start, true, at, out),
        Node::InlineCode(t) => {
            let ticks = raw.len() - raw.trim_start_matches('`').len();
            // (the space a name starting with a backtick is set off by)
            let inside = &raw[ticks..];
            let space = usize::from(inside.starts_with(' ') && !t.value.starts_with(' '));
            written(&t.value, &inside[space..], start + ticks + space, false, at, out);
        }
        // (a line's end in a cell, drawn as one)
        Node::Html(t) if t.value.to_ascii_lowercase().starts_with("<br") => {
            out.push((*at..*at + 1, start));
            *at += 1;
        }
        _ => {}
    }
}

/// Where a leaf's words (value) are in what was written for them (raw, from start): a run for each stretch written as
/// it's read, a new one after an escape's backslash (in code: a bar's alone) and for a character reference.
fn written(
    value: &str,
    raw: &str,
    start: usize,
    prose: bool,
    at: &mut usize,
    out: &mut Vec<(Range<usize>, usize)>,
) {
    let (mut read, mut from) = (0, 0);
    // (the run being read: where it starts in the words and in what's written)
    let mut run = (0, 0);
    let mut end = |run: (usize, usize), read: usize| {
        if read > run.0 {
            out.push((*at + run.0..*at + read, start + run.1));
        }
    };
    while let Some(said) = value[read..].chars().next() {
        let rest = &raw[from..];
        let after = rest.strip_prefix('\\').and_then(|r| r.chars().next());
        let escaped = match prose {
            true => after == Some(said) && said.is_ascii_punctuation(),
            false => after == Some('|') && said == '|',
        };
        let reference = rest
            .strip_prefix('&')
            .and_then(|r| r.find(';'))
            .map(|n| n + 2)
            .filter(|n| prose && !value[read..].starts_with(&rest[..*n]));
        if escaped {
            end(run, read);
            from += 1;
            run = (read, from);
        } else if let Some(n) = reference {
            end(run, read);
            let one = read + said.len_utf8();
            end((read, from), one);
            (read, from) = (one, from + n);
            run = (read, from);
            continue;
        } else if !rest.starts_with(said) {
            // (written some other way: the rest as near as it can be told)
            break;
        }
        read += said.len_utf8();
        from += said.len_utf8();
    }
    end(run, value.len());
    *at += value.len();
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
            let mut offsets = std::collections::BTreeMap::new();
            for cell in t
                .children
                .iter()
                .flat_map(|row| row.children().into_iter().flatten())
            {
                let Some(pos) = cell.position() else { continue };
                spans(
                    cell,
                    text,
                    bytes.start,
                    &mut 0,
                    offsets.entry(pos.start.offset - bytes.start).or_default(),
                );
            }
            Some(Preview {
                spans: offsets,
                measured: None,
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
    let mut tables = parse(text);
    let by_position: std::collections::HashMap<_, _> =
        previous.iter().map(|t| (t.rows.start, t)).collect();
    for (i, table) in tables.iter_mut().enumerate() {
        // Keep the previous geometry as a seed, never as a measurement for
        // new contents or a different position. Every layout measures again.
        if let Some(old) = by_position
            .get(&table.rows.start)
            .copied()
            .or_else(|| previous.get(i).filter(|old| old.raw == table.raw))
        {
            table.height = old.height;
            table.shown = old.shown;
            if old.rows.start == table.rows.start && old.raw == table.raw {
                table.measured = old.measured;
            }
        }
    }
    tables
}

impl InputState {
    /// None inside a preview means blank space, not the Markdown behind it.
    pub fn page_hit(&self, point: gpui::Point<gpui::Pixels>) -> Option<usize> {
        self.cell_offset(point, false)
            .unwrap_or_else(|| Some(self.index_for_mouse_position(point)))
    }

    pub(super) fn cell_offset(
        &self,
        point: gpui::Point<gpui::Pixels>,
        nearest: bool,
    ) -> Option<Option<usize>> {
        let table = self
            .text_wrapper
            .tables
            .iter()
            .find(|t| t.shown && t.bounds.get().is_some_and(|b| b.contains(&point)))?;
        Some(
            table
                .cells
                .borrow()
                .iter()
                .find_map(|cell| {
                    let (range, text, layout) = (&cell.range, &cell.text, &cell.layout);
                    if !layout.bounds().contains(&point) {
                        return None;
                    }
                    let index = layout.index_for_position(point).ok()?;
                    if index >= text.len() {
                        return None;
                    }
                    let index = cell.written(index);
                    let (run, start) = table
                        .spans
                        .get(&range.start)?
                        .iter()
                        .find(|(r, _)| r.contains(&index))?;
                    let byte = start + (index - run.start);
                    table
                        .raw
                        .is_char_boundary(byte)
                        .then_some(table.bytes.start + byte)
                })
                .or_else(|| {
                    if !nearest {
                        return None;
                    }
                    // A drag needs an insertion point even when the pointer is
                    // in padding. Link lookup must still require an actual glyph.
                    table
                        .cells
                        .borrow()
                        .iter()
                        .flat_map(|cell| {
                            let range = &cell.range;
                            let b = cell.layout.bounds();
                            let y = point.y.clamp(b.top(), b.bottom());
                            [(b.left(), range.start), (b.right(), range.end)].map(|(x, byte)| {
                                let delta = gpui::point(x, y) - point;
                                (delta.magnitude(), table.bytes.start + byte)
                            })
                        })
                        .min_by(|a, b| a.0.total_cmp(&b.0))
                        .map(|(_, byte)| byte)
                }),
        )
    }

    /// The rendered cell gets first refusal on its own Markdown links.
    pub fn cell_follows_link(&self, point: gpui::Point<gpui::Pixels>) -> bool {
        self.text_wrapper.tables.iter().any(|table| {
            table.shown && table.bounds.get().is_some_and(|b| b.contains(&point))
                && table.cells.borrow().iter().any(|cell| cell.follows(point))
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
        let words = self.page_cells.clone();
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
                    || (selection.start > table.bytes.end
                        && !(selection.start == self.text.len()
                            && selection.start == table.bytes.end + 1
                            && self.text.char_at(table.bytes.end) == Some('\n')))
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
            let formatted = TextView::markdown(key.clone(), table.raw.clone(), window, cx)
                .selectable(true)
                .edit_table(crate::text::TableClick {
                    hovered: table.bounds.get().is_some_and(|b| b.contains(&window.mouse_position())),
                    cells: table.cells.clone(),
                    wrapped: table.wrapped.clone(),
                    words: words.clone(),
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
            let wrapped = table.wrapped.clone();
            use crate::menu::ContextMenuExt as _;
            let formatted = div()
                .child(formatted)
                .context_menu(move |menu, window, cx| {
                    let text =
                        crate::text::selected_text_view(window.window_handle().window_id(), cx)
                            .filter(|(id, _)| id == &key)
                            .map(|(_, text)| text);
                    menu.item(
                        crate::menu::PopupMenuItem::new(rust_i18n::t!("Input.Copy"))
                            .disabled(text.is_none())
                            .on_click(move |_, _, cx| {
                                if let Some(text) = &text {
                                    cx.write_to_clipboard(gpui::ClipboardItem::new_string(
                                        text.clone(),
                                    ));
                                }
                            }),
                    )
                });
            elements.push(
                div()
                    .absolute()
                    .top(top)
                    .left_0()
                    .right_0()
                    .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_mouse_down(gpui::MouseButton::Right, |_, _, cx| cx.stop_propagation())
                    .child(formatted)
                    .on_children_prepainted(move |bounds, _, cx| {
                        let Some(b) = bounds.first() else { return };
                        measured.set(Some(*b));
                        let height = b.size.height;
                        let key = (first, b.size.width, line, wrapped.get());
                        if measure.upgrade().is_some_and(|input| {
                            input.read(cx).text_wrapper.tables.iter().any(|t| {
                                t.rows.start == first
                                    && (t.height != height || t.measured != Some(key))
                            })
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
                                        t.measured = Some(key);
                                        cx.notify();
                                    }
                                });
                            });
                        }
                    })
                    .id(gpui::ElementId::Name(format!("table-host-{first}").into()))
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
    fn changed_table_seeds_its_own_height_even_with_identical_neighbours() {
        let raw = "| Label |\n| --- |\n| **Trail:** [[Maps]] |";
        let mut old = super::parse(&format!("{raw}\n\n{raw}"));
        old[0].height = gpui::px(80.);
        old[1].height = gpui::px(120.);
        let next = super::reparse(&format!("{}\n\n{raw}", raw.replace("Trail", "Way")), &old);
        assert_eq!(next[0].height, gpui::px(80.));
        assert_eq!(next[1].height, gpui::px(120.));
        let runs = next[1].spans.values().last().unwrap();
        assert_eq!(runs[1].1 + 1, raw.find("[[Maps]]").unwrap());
    }

    #[test]
    fn a_cells_words_are_found_where_they_were_written() {
        // (each the cell, the words it's read as, and a stretch of them: where that's written)
        for (cell, words, find) in [
            ("[[Maps\\|日本]] @Rain", "[[Maps|日本]] @Rain", "本"),
            ("[[A\\|x]] [[B\\|y]] @Rain", "[[A|x]] [[B|y]] @Rain", "@Rain"),
            ("**Trail:** \\*[[Maps]]", "Trail: *[[Maps]]", "Maps"),
            ("Fish &amp; [[Maps]]", "Fish & [[Maps]]", "Maps"),
            ("AT&T; [[Maps]]", "AT&T; [[Maps]]", "Maps"),
            ("C:\\\\ [[Maps]]", "C:\\ [[Maps]]", "Maps"),
            ("`` a\\|b` `` [[Maps]]", "a|b` [[Maps]]", "Maps"),
            ("[[One]]<br>[[Maps]]", "[[One]]\n[[Maps]]", "Maps"),
        ] {
            let raw = format!("| Label |\n| --- |\n| {cell} |");
            let table = super::parse(&raw).remove(0);
            let runs = table.spans.values().last().unwrap();
            assert_eq!(runs.last().unwrap().0.end, words.len(), "{cell}: {runs:?}");
            let at = words.find(find).unwrap();
            let (run, start) = runs.iter().find(|(r, _)| r.contains(&at)).unwrap();
            assert_eq!(start + at - run.start, raw.find(find).unwrap(), "{cell}: {runs:?}");
        }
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
