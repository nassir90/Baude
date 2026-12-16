//! A page of notes written in one box, its Markdown formatted as it's typed, as every message box of Baude's is
//! (markdown_style's styler): Record's notes and the side panel's Memory and docs pages. Nothing is swapped as it's
//! clicked, so nothing jumps; its keys are a text box's own (Backspace joining lines, selection across them); Enter on
//! a list item starts the next (client_core::composer::continue_list, as the chat's box); ⌘-click (Ctrl elsewhere)
//! on a link follows it.

use client_core::markdown_page::{self as page, LinkTo};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent,
    ParentElement, Styled, Window, div, px,
};
use gpui_kit::input::{Enter, Input, InputState};

/// A page's box: multi-line, wrapping, growing with what's written (the page scrolls, not the box), formatted, its
/// lists' bullets real ones (as a message box's; text_of gives Markdown back).
/// scroll: what scrolls the page it's in (its caret and find's matches brought into sight there).
pub fn new_input<T>(text: &str, scroll: &gpui::ScrollHandle, window: &mut Window, cx: &mut Context<T>) -> Entity<InputState> {
    let shown = client_core::markdown_box::with_bullets(text);
    cx.new(|cx| {
        InputState::new(window, cx)
            .auto_grow(1, 1_000_000)
            // (⌘F / Ctrl+F in it: its find, matches lit, ↑ ↓ through them (diaryfind's bar on Record's pages))
            .searchable(true)
            .outer_scroll(scroll)
            .styled(crate::markdown_style::page_styler())
            .default_value(shown)
    })
}

/// The passages a page's box marks as a change waits on them (an edit proposed to the page: what it'd replace, struck
/// through in red), set by its page as its edits come and go.
pub type Marks = std::rc::Rc<std::cell::RefCell<Vec<String>>>;

/// A page's box (new_input's) that marks marks' passages, each where it's first found.
pub fn new_input_marked<T>(
    text: &str,
    scroll: &gpui::ScrollHandle,
    marks: Marks,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    let shown = client_core::markdown_box::with_bullets(text);
    let base = crate::markdown_style::page_styler();
    let styler: gpui_kit::input::Styler = std::rc::Rc::new(move |text, cx| {
        let mut out = base(text, cx);
        let danger = gpui_kit::ActiveTheme::theme(cx).danger;
        for passage in marks.borrow().iter() {
            let shown = client_core::markdown_box::with_bullets(passage);
            if let Some(at) = text.find(shown.as_str()).filter(|_| !shown.is_empty()) {
                let style = gpui::HighlightStyle {
                    background_color: Some(danger.opacity(0.18)),
                    strikethrough: Some(gpui::StrikethroughStyle { thickness: px(1.), color: Some(danger) }),
                    ..Default::default()
                };
                out.push((at..at + shown.len(), style));
            }
        }
        out
    });
    cx.new(|cx| {
        InputState::new(window, cx)
            .auto_grow(1, 1_000_000)
            .searchable(true)
            .outer_scroll(scroll)
            .styled(styler)
            .default_value(shown)
    })
}

/// A page's box's text as Markdown (its bullets "-" again).
pub fn text_of(input: &Entity<InputState>, cx: &App) -> String {
    client_core::markdown_box::to_markdown(&input.read(cx).value())
}

thread_local! {
    /// What each page's box was last given from outside (set_text), by its entity: the change that makes isn't one
    /// typed, so watch doesn't hand it on (a page's "* " items would otherwise be saved back as "- " untouched).
    static SET: std::cell::RefCell<std::collections::HashMap<gpui::EntityId, String>> = Default::default();
}

/// A page's box given its Markdown again (changed elsewhere), unless it shows that already.
pub fn set_text(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    let shown = client_core::markdown_box::with_bullets(text);
    if input.read(cx).value().as_ref() != shown {
        SET.with(|s| s.borrow_mut().insert(input.entity_id(), shown.clone()));
        input.update(cx, |t, cx| t.set_value(shown, window, cx));
    }
}

/// A page's box watched: each change, its "- " made a real bullet as it's written (as a message box's: a character
/// for a character, the caret kept), and its Markdown handed to changed.
pub fn watch<T: 'static>(
    input: &Entity<InputState>,
    window: &mut Window,
    cx: &mut Context<T>,
    changed: impl Fn(&mut T, &Entity<InputState>, String, &mut Context<T>) + 'static,
) -> gpui::Subscription {
    cx.subscribe_in(input, window, move |this, input, event: &gpui_kit::input::InputEvent, window, cx| {
        if let gpui_kit::input::InputEvent::Change = event {
            // (what set_text gave it, not typed: not handed on)
            let value = input.read(cx).value().to_string();
            let given = SET.with(|s| s.borrow_mut().remove(&input.entity_id()));
            if given.as_deref() == Some(value.as_str()) {
                return;
            }
            let text = text_of(input, cx);
            changed(this, input, text, cx);
            let input = input.clone();
            window.defer(cx, move |window, cx| make_bullets(&input, window, cx));
        }
    })
}

/// "- " made a real bullet where it's been written (client_core::markdown_box::bullets_to_make on the caret's line and
/// the rest), the caret where it was. Not while an input method composes or text's selected.
pub fn make_bullets(input: &Entity<InputState>, window: &mut Window, cx: &mut App) {
    let (value, caret, busy) = {
        let i = input.read(cx);
        (i.value().to_string(), i.cursor(), i.is_composing() || i.has_selection())
    };
    if busy {
        return;
    }
    let line = value[..caret.min(value.len())].matches('\n').count();
    let starts: Vec<usize> = std::iter::once(0).chain(value.match_indices('\n').map(|(i, _)| i + 1)).collect();
    // (on the line being typed only: the rest of the page stays as it's written)
    let mut changes: Vec<(usize, usize, String)> = client_core::markdown_box::bullets_to_make(&value, Some(line))
        .into_iter()
        .filter(|(n, ..)| *n == line)
        .filter_map(|(line, byte, glyph)| {
            let at = starts.get(line)? + byte;
            let len = value.get(at..)?.chars().next()?.len_utf8();
            Some((at, len, glyph.to_string()))
        })
        .collect();
    if changes.is_empty() {
        return;
    }
    // (from the end, so each edit's place is as it was found)
    changes.sort_by_key(|c| std::cmp::Reverse(c.0));
    let moved: isize =
        changes.iter().filter(|(at, ..)| *at < caret).map(|(_, len, g)| g.len() as isize - *len as isize).sum();
    input.update(cx, |i, cx| {
        for (at, len, glyph) in &changes {
            i.replace_range(*at..at + len, glyph.clone(), window, cx);
        }
        i.set_cursor((caret as isize + moved).max(0) as usize, window, cx);
    });
}

/// Enter on a list item in a box: the next item, its number the next, a task's box empty; on an empty item, its
/// marker taken away (client_core::composer::continue_list), put in as an edit so undo has it. Whether it did so (if
/// not, Enter's the box's own new line). Not while an input method composes, nor over a selection.
pub fn enter_continues_list(input: &Entity<InputState>, window: &mut Window, cx: &mut App) -> bool {
    let busy = input.read(cx).is_composing() || input.read(cx).has_selection();
    if busy {
        return false;
    }
    let (value, cursor) = {
        let c = input.read(cx);
        (c.value().to_string(), c.cursor())
    };
    let caret = value[..cursor.min(value.len())].chars().count();
    let Some((text, at)) = client_core::composer::continue_list(&value, caret) else {
        return false;
    };
    // (only what differs between the two (the next item's marker, or the empty one taken away))
    let head = value.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
    let head = (0..=head).rev().find(|&h| value.is_char_boundary(h) && text.is_char_boundary(h)).unwrap_or(0);
    let tail = value[head..].bytes().rev().zip(text[head..].bytes().rev()).take_while(|(a, b)| a == b).count();
    let tail = (0..=tail)
        .rev()
        .find(|&t| value.is_char_boundary(value.len() - t) && text.is_char_boundary(text.len() - t))
        .unwrap_or(0);
    let put = text[head..text.len() - tail].to_owned();
    let byte = text.char_indices().nth(at).map_or(text.len(), |(b, _)| b);
    input.update(cx, |c, cx| {
        c.replace_range(head..value.len() - tail, put, window, cx);
        c.set_cursor(byte, window, cx);
    });
    true
}

/// Alt and an arrow on a heading or a list item, as Org mode's (diaryfind._heading_key): Up or Down, the heading (all
/// under it going along) or the item (and what's nested in it) past its sibling that way; Alt Left or Right, the
/// heading's level (every heading's in the selection) one up or down; Shift too, its children's with it. True if the key
/// was one of these where it applies (with nothing to do, as no sibling or a level past 1 to 6, nothing's done):
/// elsewhere it's the box's as always.
pub fn heading_key(input: &Entity<InputState>, key: &str, shift: bool, window: &mut Window, cx: &mut App) -> bool {
    use client_core::record::pages::{heading_levels, list_item_start, shift_headings, subtree_end, swap_list_item, swap_with_sibling};
    if !matches!(key, "up" | "down" | "left" | "right") || input.read(cx).is_composing() {
        return false;
    }
    let (value, cursor, picked) = {
        let s = input.read(cx);
        (s.value().to_string(), s.cursor(), s.has_selection().then(|| s.selection_range()))
    };
    let lines: Vec<&str> = value.split('\n').collect();
    let line_of = |byte: usize| value[..byte.min(value.len())].matches('\n').count();
    let at = line_of(cursor);
    let column = cursor - value[..cursor.min(value.len())].rfind('\n').map_or(0, |n| n + 1);
    let levels = heading_levels(&lines);
    // (the new lines, the caret's line and column)
    let moved: Option<(Vec<String>, usize, usize)> = match key {
        "up" | "down" if !shift => {
            let by = if key == "up" { -1 } else { 1 };
            let swapped = if levels[at] > 0 {
                swap_with_sibling(&lines, at, by)
            } else if list_item_start(&lines, at).is_some() {
                swap_list_item(&lines, at, by)
            } else {
                return false;
            };
            swapped.map(|(new, from, to, now)| {
                let whole: Vec<String> =
                    lines[..from].iter().map(|l| l.to_string()).chain(new).chain(lines[to..].iter().map(|l| l.to_string())).collect();
                (whole, now, column)
            })
        }
        "left" | "right" => {
            let rows: Vec<usize> = if shift {
                if levels[at] == 0 { vec![] } else { (at..subtree_end(&levels, at)).filter(|&i| levels[i] > 0).collect() }
            } else if let Some(range) = picked {
                let (first, last) = (line_of(range.start), line_of(range.end));
                // (a selection ending at a line's start doesn't take that line)
                let last = if last > first && value[..range.end].ends_with('\n') { last - 1 } else { last };
                (first..=last).filter(|&i| levels[i] > 0).collect()
            } else if levels[at] > 0 {
                vec![at]
            } else {
                vec![]
            };
            if rows.is_empty() {
                return false;
            }
            let by = if key == "right" { 1 } else { -1 };
            let column = if rows.contains(&at) { (column as i32 + by).max(0) as usize } else { column };
            shift_headings(&lines, &rows, by).map(|new| (new, at, column))
        }
        _ => return false,
    };
    let Some((new, line, column)) = moved else { return true };
    let text = new.join("\n");
    // (only what differs replaced, so it undoes as one step and the rest stays where it is)
    let head = value.bytes().zip(text.bytes()).take_while(|(a, b)| a == b).count();
    let head = (0..=head).rev().find(|&h| value.is_char_boundary(h) && text.is_char_boundary(h)).unwrap_or(0);
    let tail = value[head..].bytes().rev().zip(text[head..].bytes().rev()).take_while(|(a, b)| a == b).count();
    let tail = (0..=tail)
        .rev()
        .find(|&t| value.is_char_boundary(value.len() - t) && text.is_char_boundary(text.len() - t))
        .unwrap_or(0);
    let put = text[head..text.len() - tail].to_owned();
    let start: usize = new[..line].iter().map(|l| l.len() + 1).sum();
    let mut caret = start + column.min(new[line].len());
    while !text.is_char_boundary(caret) {
        caret -= 1;
    }
    input.update(cx, |c, cx| {
        c.replace_range(head..value.len() - tail, put, window, cx);
        c.set_cursor(caret, window, cx);
    });
    true
}

/// A word move come as Alt and an arrow: heading_key's if it's on a heading, its propagation stopped.
fn word_key(input: &Entity<InputState>, key: &str, shift: bool, window: &mut Window, cx: &mut App) {
    let m = window.modifiers();
    if m.alt && !m.control && !m.platform && heading_key(input, key, shift, window, cx) {
        cx.stop_propagation();
    }
}

/// The link, if any, at byte `at` of a page's text.
pub fn link_at(text: &str, at: usize) -> Option<LinkTo> {
    let start = text[..at.min(text.len())].rfind('\n').map_or(0, |i| i + 1);
    let line = text[start..].split('\n').next().unwrap_or("");
    page::links(line).into_iter().find(|(r, _)| r.contains(&(at - start))).map(|(_, to)| to)
}

/// A page's box drawn: its text at `size` in the window's font, no frame or padding of its own (the page is its
/// frame), Enter continuing lists, ⌘-click following a link (to `follow`).
pub fn view(
    id: impl Into<gpui::ElementId>,
    input: &Entity<InputState>,
    size: f32,
    follow: impl Fn(LinkTo, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (enter_input, click_input, key_input) = (input.clone(), input.clone(), input.clone());
    div()
        .id(id)
        .w_full()
        // (Alt and an arrow on a heading or a list item, as Org mode's: B-45; elsewhere the key's as it always is)
        .capture_key_down(move |e: &KeyDownEvent, window, cx| {
            let m = e.keystroke.modifiers;
            if m.alt && !m.control && !m.platform && heading_key(&key_input, &e.keystroke.key, m.shift, window, cx) {
                cx.stop_propagation();
            }
        })
        // (Alt Left and Right are the box's word moves on a Mac, bound, so they come as those actions before any key
        // listener: taken here where Alt is down on a heading; Ctrl, the same moves elsewhere, left alone)
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::MoveToPreviousWord, window, cx| word_key(&input, "left", false, window, cx)
        })
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::MoveToNextWord, window, cx| word_key(&input, "right", false, window, cx)
        })
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::SelectToPreviousWordStart, window, cx| word_key(&input, "left", true, window, cx)
        })
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::SelectToNextWordEnd, window, cx| word_key(&input, "right", true, window, cx)
        })
        .capture_action(move |e: &Enter, window, cx| {
            if !e.secondary && enter_continues_list(&enter_input, window, cx) {
                cx.stop_propagation();
            }
        })
        .capture_any_mouse_down(move |e: &MouseDownEvent, window, cx| {
            let follows = if cfg!(target_os = "macos") { e.modifiers.platform } else { e.modifiers.control };
            if e.button != MouseButton::Left || !follows {
                return;
            }
            let (text, at) = {
                let s = click_input.read(cx);
                (s.value().to_string(), s.index_for_mouse_position(e.position))
            };
            if let Some(to) = link_at(&text, at) {
                cx.stop_propagation();
                follow(to, window, cx);
            }
        })
        .child(Input::new(input).appearance(false).px_0().py_0().text_size(px(size)))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_link_found_where_it_is() {
        let text = "one\nsee [[Checkout]] now";
        let at = text.find("Checkout").unwrap();
        assert!(matches!(link_at(text, at), Some(LinkTo::Page(p)) if p == "Checkout"));
        assert!(link_at(text, 1).is_none());
    }
}
