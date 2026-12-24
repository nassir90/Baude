//! The edits a message box makes as it's typed in (composerview.py's ComposerMarkdown), as plain text, for every
//! head's box (a chat's, an Inbox ask's, a reply's): Tab and Shift+Tab move list items in or out a level (a bullet
//! two spaces, a number its marker's width) and a code block's lines four spaces; Enter on a list item starts the
//! next one, or ends the list on an empty one. Positions are in characters.

use std::sync::LazyLock;

use regex_lite::Regex;

/// A list item's start: its indent, its marker (a bullet, or a number with . or )), then a space.
static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s").expect("a regex"));
/// A list item, its indent, marker and text (markdownview._ITEM).
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s+(.*)$").expect("a regex"));
static FENCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*```").expect("a regex"));

/// Each line, whether it's inside a code block, and whether it's a fence.
fn lines(text: &str) -> Vec<(&str, bool, bool)> {
    let mut open = false;
    text.split('\n')
        .map(|line| {
            if FENCE.is_match(line) {
                open = !open;
                (line, false, true)
            } else {
                (line, open, false)
            }
        })
        .collect()
}

/// The line a character position is on.
pub fn line_of(text: &str, at: usize) -> usize {
    text.chars().take(at).filter(|c| *c == '\n').count()
}

/// Tab (step 1) or Shift+Tab (-1) on the lines first..=last: each list item in or out a level, each line inside a
/// code block four spaces; fences and prose left as they are. The new text, or None where no such line was there
/// (Tab is then left to move the focus).
pub fn indent(text: &str, first: usize, last: usize, step: i32) -> Option<String> {
    let mut changed = false;
    let mut out = Vec::new();
    for (n, (line, code, fence)) in lines(text).into_iter().enumerate() {
        let item = (!code).then(|| LIST_ITEM.captures(line)).flatten();
        if !(first..=last).contains(&n) || fence || !(code || item.is_some()) {
            out.push(line.to_owned());
            continue;
        }
        let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
        let unit = match &item {
            None => 4,
            Some(c) if "-*+•◦".contains(&c[2]) => 2,
            Some(c) => c[2].chars().count() + 1,
        };
        let width: usize = line[..lead]
            .chars()
            .map(|c| if c == '\t' { 4 } else { 1 })
            .sum();
        let new = if step > 0 {
            width + unit
        } else {
            width.saturating_sub(unit)
        };
        changed |= new != width;
        let body = &line[lead..];
        let mut edited = " ".repeat(new);
        // Keep displayed bullets in the same edit, even while a selection
        // prevents the editor from normalising them after the frame.
        if item.is_some() && let Some(rest) = body.strip_prefix(['•', '◦']) {
            edited.push(crate::markdown_box::bullet_for(new / 2));
            edited.push_str(rest);
        } else {
            edited.push_str(body);
        }
        out.push(edited);
    }
    changed.then(|| out.join("\n"))
}

/// Indent the selected lines, mapping the editor's UTF-8 byte offsets to
/// the same content afterwards. A selection ending at column zero excludes
/// that last line.
pub fn indent_selection(text: &str, range: std::ops::Range<usize>, step: i32) -> Option<(String, std::ops::Range<usize>)> {
    let before = text.get(..range.start)?;
    let selection = text.get(range.clone())?;
    let first = before.matches('\n').count();
    let last = first + selection.strip_suffix('\n').unwrap_or(selection).matches('\n').count();
    let edited = indent(text, first, last, step)?;
    let mapped = |offset: usize| {
        let start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
        let line = text[..start].matches('\n').count();
        let new_start = edited.split_inclusive('\n').take(line).map(str::len).sum::<usize>();
        let leading = |s: &str| s.len() - s.trim_start_matches([' ', '\t']).len();
        let old_indent = leading(&text[start..]);
        let new_indent = leading(&edited[new_start..]);
        new_start + (offset - start + new_indent).saturating_sub(old_indent)
    };
    let kept = mapped(range.start)..mapped(range.end);
    Some((edited, kept))
}

/// Enter at the caret: on a list item, the next item (its number the next), or, on an empty item, its marker taken
/// away. The new text and caret, or None where the caret isn't on a list item (a plain new line then).
pub fn continue_list(text: &str, caret: usize) -> Option<(String, usize)> {
    let byte = text
        .char_indices()
        .nth(caret)
        .map_or(text.len(), |(b, _)| b);
    let line_start = text[..byte].rfind('\n').map_or(0, |i| i + 1);
    let before = &text[line_start..byte];
    if lines(&text[..byte])
        .last()
        .is_some_and(|(_, code, _)| *code)
    {
        return None;
    }
    let item = ITEM.captures(before)?;
    // (a task item's box: the next item an empty one, and an item with only its box empty too)
    let boxed = ["[ ] ", "[x] ", "[X] "].iter().any(|b| item[3].starts_with(b)) || ["[ ]", "[x]", "[X]"].contains(&&item[3]);
    let words = if boxed { item[3].get(4..).unwrap_or("") } else { &item[3] };
    // (the item's words after the caret too: Enter just after its box, with words after it, isn't an empty item)
    let line_end = text[byte..].find('\n').map_or(text.len(), |i| byte + i);
    if words.trim().is_empty() && text[byte..line_end].trim().is_empty() {
        let kept = format!("{}{}", &text[..line_start], &text[byte..]);
        return Some((kept, text[..line_start].chars().count()));
    }
    let marker = &item[2];
    let next = match marker.chars().next() {
        Some(c) if c.is_ascii_digit() => {
            let (number, end) = marker.split_at(marker.len() - 1);
            format!("{}{end}", number.parse::<u64>().ok()?.checked_add(1)?)
        }
        _ => marker.to_owned(),
    };
    let put = format!("\n{}{next} {}", &item[1], if boxed { "[ ] " } else { "" });
    let caret = caret + put.chars().count();
    Some((format!("{}{put}{}", &text[..byte], &text[byte..]), caret))
}

#[cfg(test)]
mod continue_list_tests {
    use super::{continue_list, indent_selection};

    #[test]
    fn indent_retains_multibyte_selection_and_excludes_the_next_line() {
        let text = "• café\n- 二\n- next";
        let end = text.find("- next").unwrap();
        let (next, kept) = indent_selection(text, 0..end, 1).unwrap();
        assert_eq!(next, "  ◦ café\n  - 二\n- next");
        assert_eq!(&next[kept.clone()], "◦ café\n  - 二\n");
        assert_eq!(indent_selection(&next, kept, -1), Some((text.into(), 0..end)));
        assert!(indent_selection("plain", 2..2, 1).is_none());
    }

    #[test]
    fn indent_mixed_selection_updates_bullets_but_preserves_code() {
        let text = "• one\n  ◦ two\n```\n• literal\n```\nplain";
        let (next, kept) = indent_selection(text, 0..text.len(), 1).unwrap();
        assert_eq!(next, "  ◦ one\n    • two\n```\n    • literal\n```\nplain");
        assert_eq!(indent_selection(&next, kept, -1), Some((text.into(), 0..text.len())));
    }

    #[test]
    fn enter_on_an_item_starts_the_next_and_on_an_empty_one_ends_the_list() {
        // (a bullet, as the box draws one while it's written, and as typed)
        assert_eq!(continue_list("• milk", 6), Some(("• milk\n• ".into(), 9)));
        assert_eq!(continue_list("- milk", 6), Some(("- milk\n- ".into(), 9)));
        // (a number: the next; indented: the same indent)
        assert_eq!(continue_list("  9. nine", 9), Some(("  9. nine\n  10. ".into(), 16)));
        // (an empty item: its marker taken away, the caret where it was)
        assert_eq!(continue_list("• milk\n• ", 9), Some(("• milk\n".into(), 7)));
        // (not a list item, or inside code: a plain new line)
        assert_eq!(continue_list("milk", 4), None);
        // (a task item: the next an empty box; an item with only its box, the list ended)
        assert_eq!(continue_list("- [x] milk", 10), Some(("- [x] milk\n- [ ] ".into(), 17)));
        assert_eq!(continue_list("- [x] milk\n- [ ] ", 17), Some(("- [x] milk\n".into(), 11)));
        // (Enter just after a box with words after it: the item split there, not ended)
        assert_eq!(continue_list("- [ ] milk", 6), Some(("- [ ] \n- [ ] milk".into(), 13)));
        assert_eq!(continue_list("```\n- not a list", 16), None);
    }
}
