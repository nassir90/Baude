//! A page of notes written in one box, its Markdown formatted as it's typed, as every message box of Baude's is
//! (its looks page_looks': markup shown on the caret's line, hidden elsewhere), changes waiting on it over it or not:
//! Record's notes and the side panel's Memory and docs pages. Nothing is swapped as it's
//! clicked, so nothing jumps; its keys are a text box's own (Backspace joining lines, selection across them); Enter on
//! a list item starts the next (client_core::composer::continue_list, as the chat's box); ⌘-click (Ctrl elsewhere)
//! on a link follows it.

use std::ops::Range;

use client_core::markdown_page::{self as page, LinkTo};
use gpui::{
    AnyElement, App, AppContext as _, Context, Entity, HighlightStyle, InteractiveElement, IntoElement, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement, Styled, Window, div, px,
};
use gpui_kit::{ActiveTheme as _, input::{Enter, Input, InputState}};

use crate::page_looks::{self, EmptyLinks};

/// A page's box: multi-line, wrapping, growing with what's written (the page scrolls, not the box), formatted as
/// page_looks says, its lists' bullets real ones (as a message box's; text_of gives Markdown back).
/// scroll: what scrolls the page it's in (its caret and find's matches brought into sight there). empty: the links to
/// pages with nothing on them, grey.
pub fn new_input<T>(
    text: &str,
    scroll: &gpui::ScrollHandle,
    empty: EmptyLinks,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    new_input_marked(text, scroll, Marks::default(), empty, window, cx)
}

/// The passages a page's box marks as a change waits on them (an edit proposed to the page: what it'd replace, struck
/// through in red), set by its page as its edits come and go.
pub type Marks = std::rc::Rc<std::cell::RefCell<Vec<(String, Option<usize>)>>>;

fn changed_passages(text: &str, marks: &Marks) -> Vec<std::ops::Range<usize>> {
    marks.borrow().iter().filter_map(|(passage, near)| {
        client_core::record::meta::shown_range(text, passage, *near)
    }).collect()
}

/// A page's box (new_input's) that marks each passage near its proposed position, and draws empty's links (to
/// pages with nothing on them) grey.
pub fn new_input_marked<T>(
    text: &str,
    scroll: &gpui::ScrollHandle,
    marks: Marks,
    empty: EmptyLinks,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    new_input_changed(text, scroll, std::rc::Rc::new(move |text| changed_passages(text, &marks)), struck, empty, window, cx)
}

/// Where in a page's box's text a change's stretches are, looked for each time it's drawn.
pub type Changed = std::rc::Rc<dyn Fn(&str) -> Vec<Range<usize>>>;

/// What a change waiting on a page takes away.
pub fn struck(cx: &App) -> HighlightStyle {
    let danger = cx.theme().danger;
    HighlightStyle {
        background_color: Some(danger.opacity(0.18)),
        strikethrough: Some(gpui::StrikethroughStyle { thickness: px(1.), color: Some(danger) }),
        ..Default::default()
    }
}

/// What it puts in.
pub fn added(cx: &App) -> HighlightStyle {
    HighlightStyle { background_color: Some(cx.theme().success.opacity(0.24)), ..Default::default() }
}

/// The bytes of rows of a page's box's text, a line at a time, each from its words on: a list's bullet isn't struck.
pub fn row_bytes(text: &str, rows: &[Range<usize>]) -> Vec<Range<usize>> {
    let mut at = 0;
    let mut out = Vec::new();
    for (row, line) in text.split('\n').enumerate() {
        if !line.is_empty() && rows.iter().any(|r| r.contains(&row)) {
            let words = line.trim_start();
            let words = words.strip_prefix(['•', '◦', '-', '*', '+']).and_then(|l| l.strip_prefix(' ')).unwrap_or(words);
            out.push(at + line.len() - words.len()..at + line.len());
        }
        at += line.len() + 1;
    }
    out
}

/// A page's box (new_input's) with changed's stretches in style over how the page looks: every box with changes over
/// it, and those that show what changes put in.
pub fn new_input_changed<T>(
    text: &str,
    scroll: &gpui::ScrollHandle,
    changed: Changed,
    style: fn(&App) -> HighlightStyle,
    empty: EmptyLinks,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Entity<InputState> {
    let shown = shown(text);
    let base = page_looks::styler(empty.clone());
    let ranges = changed.clone();
    let styler: gpui_kit::input::Styler = std::rc::Rc::new(move |text, cx| {
        let mut out = base(text, cx);
        out.extend(changed(text).into_iter().map(|range| (range, style(cx))));
        out
    });
    cx.new(|cx| {
        InputState::new(window, cx)
            .auto_grow(1, 1_000_000)
            .searchable(true)
            .outer_scroll(scroll)
            .page_layout(page_looks::layout)
            .page_cells(page_looks::cell_words(empty))
            // (a table with a change in it is shown as it's written)
            .page_changes(move |input| ranges(&input.value()))
            .styled(styler)
            .default_value(shown)
    })
}

/// A page's box given its Markdown as it's become with the page open: only what differs is put in, so the caret and
/// the page keep their place. Nothing before it can be undone: that'd save the page without what's been decided, or
/// without what somebody else wrote.
pub fn change_text(input: &Entity<InputState>, text: &str, window: &mut Window, cx: &mut App) {
    let next = shown(text);
    let now = input.read(cx).value().to_string();
    if now == next {
        return;
    }
    let (range, put) = difference(&now, &next);
    SET.with(|s| s.borrow_mut().insert(input.entity_id(), next.clone()));
    input.update(cx, |i, cx| {
        let caret = i.cursor();
        let caret = if caret >= range.end { caret + put.len() - range.len() } else { caret.min(range.start) };
        i.apply_review(range, put.to_owned(), window, cx);
        i.set_cursor(caret, window, cx);
        i.forget_history();
    });
}

/// The stretch of now that isn't in next, and what next has there.
fn difference<'a>(now: &str, next: &'a str) -> (Range<usize>, &'a str) {
    let head = now.chars().zip(next.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
    let tail = now[head..].chars().rev().zip(next[head..].chars().rev()).take_while(|(a, b)| a == b);
    let tail = tail.map(|(c, _)| c.len_utf8()).sum::<usize>();
    (head..now.len() - tail, &next[head..next.len() - tail])
}

/// A page's Markdown as its box holds it: real bullets, and a line's end one character, as the box makes it.
fn shown(text: &str) -> String {
    client_core::markdown_box::with_bullets(&text.replace("\r\n", "\n").replace(['\r', '\u{2028}', '\u{2029}'], "\n"))
}

/// A page's Markdown now its box holds value, kept being what it was: a line that wasn't touched as it was written, to
/// the byte (a bullet that's a • in the file, its line's end), so a change waiting on it still finds it.
pub fn written_over(kept: &str, value: &str) -> String {
    let markdown = client_core::markdown_box::to_markdown(value);
    let (was, now): (Vec<&str>, Vec<&str>) = (kept.split('\n').collect(), value.split('\n').collect());
    // (a line's the same whatever its bullet's drawn as: whether it's one goes by the fences over it, and those by
    // what's typed)
    let same = |was: &str, now: &str| {
        let parts = |line: &str| {
            let words = line.trim_start_matches(' ');
            let item = words.strip_prefix(['-', '•', '◦']).filter(|rest| rest.starts_with(' '));
            (line.len() - words.len(), item.is_some(), item.unwrap_or(words).to_owned())
        };
        parts(was.strip_suffix('\r').unwrap_or(was)) == parts(now)
    };
    let head = was.iter().zip(&now).take_while(|(a, b)| same(a, b)).count();
    let tail = was[head..].iter().rev().zip(now[head..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
    let ends = if kept.contains("\r\n") { "\r" } else { "" };
    let mut lines: Vec<String> = markdown.split('\n').map(str::to_owned).collect();
    let last = lines.len() - 1;
    for (n, line) in lines.iter_mut().enumerate() {
        let from = if n < head { Some(n) } else { (now.len() - n <= tail).then(|| was.len() - (now.len() - n)) };
        if let Some(from) = from {
            *line = was[from].to_owned();
        }
        // (a line written in ended as the page's are, and the last, if it's another than it was, as the last was)
        let was_last = from == Some(was.len() - 1);
        if n < last && (from.is_none() || was_last) && !line.ends_with(ends) {
            line.push_str(ends);
        } else if n == last && !was_last && !was[was.len() - 1].ends_with('\r') && line.ends_with('\r') {
            line.pop();
        }
    }
    lines.join("\n")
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
    let shown = shown(text);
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

/// Alt and an arrow on a heading or a list item, as Org mode's: Up or Down, the heading (all
/// under it going along) or the item (and what's nested in it) past its sibling that way; Alt Left or Right, the
/// heading's level (every heading's in the selection) one up or down; Shift too, its children's with it. True if the key
/// was one of these where it applies (with nothing to do, as no sibling or a level past 1 to 6, nothing's done):
/// elsewhere it's the box's as always.
pub fn heading_key(input: &Entity<InputState>, key: &str, shift: bool, window: &mut Window, cx: &mut App) -> bool {
    use client_core::record::pages::{OrgKey, org_key};
    let key = match key {
        "up" => OrgKey::Up,
        "down" => OrgKey::Down,
        "left" => OrgKey::Left,
        "right" => OrgKey::Right,
        _ => return false,
    };
    if input.read(cx).is_composing() {
        return false;
    }
    let (value, cursor, picked) = {
        let s = input.read(cx);
        (s.value().to_string(), s.cursor(), s.has_selection().then(|| s.selection_range()))
    };
    match org_key(&value, cursor, picked, key, shift) {
        None => false,
        Some(None) => true,
        Some(Some(edit)) => {
            input.update(cx, |c, cx| {
                c.replace_range(edit.head..value.len() - edit.tail, edit.put, window, cx);
                c.set_cursor(edit.caret, window, cx);
            });
            true
        }
    }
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
/// frame), Enter continuing lists, ⌘-click following a link (to `follow`). Not writing: only read.
pub fn view(
    id: impl Into<gpui::ElementId>,
    input: &Entity<InputState>,
    size: f32,
    writing: bool,
    follow: impl Fn(LinkTo, &mut Window, &mut App) + 'static,
) -> AnyElement {
    let (enter_input, click_input, key_input) = (input.clone(), input.clone(), input.clone());
    div()
        .id(id)
        .w_full()
        // (Alt and an arrow on a heading or a list item, as Org mode's: B-45; elsewhere the key's as it always is)
        .capture_key_down(move |e: &KeyDownEvent, window, cx| {
            let m = e.keystroke.modifiers;
            if writing && m.alt && !m.control && !m.platform && heading_key(&key_input, &e.keystroke.key, m.shift, window, cx) {
                cx.stop_propagation();
            }
        })
        // (Alt Left and Right are the box's word moves on a Mac, bound, so they come as those actions before any key
        // listener: taken here where Alt is down on a heading; Ctrl, the same moves elsewhere, left alone)
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::MoveToPreviousWord, window, cx| if writing { word_key(&input, "left", false, window, cx) }
        })
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::MoveToNextWord, window, cx| if writing { word_key(&input, "right", false, window, cx) }
        })
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::SelectToPreviousWordStart, window, cx| if writing { word_key(&input, "left", true, window, cx) }
        })
        .capture_action({
            let input = input.clone();
            move |_: &gpui_kit::input::SelectToNextWordEnd, window, cx| if writing { word_key(&input, "right", true, window, cx) }
        })
        .capture_action(move |e: &Enter, window, cx| {
            if writing && !e.secondary && enter_continues_list(&enter_input, window, cx) {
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
                let Some(at) = s.page_hit(e.position) else { return };
                // The cell's own link hit test decides whether it handles mouse-up.
                if s.cell_follows_link(e.position) {
                    return;
                }
                (s.value().to_string(), at)
            };
            if let Some(to) = link_at(&text, at) {
                cx.stop_propagation();
                follow(to, window, cx);
            }
        })
        .child(Input::new(input).disabled(!writing).appearance(false).px_0().py_0().text_size(px(size)).line_height(gpui::phi()))
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_not_written_in_are_kept_to_the_byte() {
        let kept = "* star\n• dot\n- dash\r\nend";
        assert_eq!(written_over(kept, &shown(kept)), kept, "as it was");
        let typed = shown(kept).replace("end", "end now");
        assert_eq!(written_over(kept, &typed), "* star\n• dot\n- dash\r\nend now");
        assert_eq!(written_over("a\r\nb\r\nc", "a\nb and\nnew\nc"), "a\r\nb and\r\nnew\r\nc");
        assert_eq!(written_over("- a\n- b", "• a\n• c\n• b"), "- a\n- c\n- b");
        assert_eq!(written_over("a\nb\nc", "a\nc"), "a\nc");
        assert_eq!(written_over("a\r\nb", "a"), "a");
        // (a fence opened over a list, typed on in: the list's as it was)
        assert_eq!(written_over("x\n- a\n- b", "```\n• a\n• b"), "```\n- a\n- b");
        assert_eq!(written_over("```\n- a\n- b", "```rust\n• a\n• b"), "```rust\n- a\n- b");
        assert_eq!(written_over("", "new"), "new");
        assert_eq!(written_over("gone", ""), "");
    }

    #[test]
    fn a_change_is_put_in_where_it_differs() {
        let put = |now: &str, next: &str| {
            let (range, put) = difference(now, next);
            assert_eq!(format!("{}{put}{}", &now[..range.start], &now[range.end..]), next);
            (range, put.to_owned())
        };
        assert_eq!(put("• one\n• two", "• one\n• 1½\n• two"), (12..12, "1½\n• ".to_owned()));
        assert_eq!(put("aa", "aaa"), (2..2, "a".to_owned()));
        assert_eq!(put("é\nè", "è"), (0..3, String::new()));
        assert_eq!(put("", "new").0, 0..0);
        assert_eq!(put("gone", "").0, 0..4);
    }

    #[test]
    fn rows_of_a_page_are_its_lines_bytes() {
        assert_eq!(row_bytes("one\n\n• two\nsix", &[1..3]), [5 + "• ".len()..5 + "• two".len()]);
        assert!(row_bytes("one", &[1..2]).is_empty());
    }

    #[test]
    fn a_link_found_where_it_is() {
        let text = "one\nsee [[Checkout]] now";
        let at = text.find("Checkout").unwrap();
        assert!(matches!(link_at(text, at), Some(LinkTo::Page(p)) if p == "Checkout"));
        assert!(link_at(text, 1).is_none());
    }
}
