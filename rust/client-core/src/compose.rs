//! A message box's Markdown keys, shared by every box that's written in (the chat's composer, an ask's reply box, the
//! chat's Reply): Enter on a list item starts the next item (an empty one ends the list), Tab and Shift+Tab put list
//! items in or out a level, and a code block's lines in or out four spaces (composerview.ComposerMarkdown's newline,
//! continue_list and indent). Each takes the text and the caret (or selection) as byte offsets and gives the text and
//! caret after, or None where the key isn't this (the box's own then).

use std::sync::LazyLock;

use regex::Regex;

static LIST_ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s").unwrap());
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s+(.*)$").unwrap());

/// The lines of text, each with whether it's inside a code fence and whether it's a fence line.
fn lines_of(text: &str) -> Vec<(&str, bool, bool)> {
    let mut inside = false;
    text.split('\n')
        .map(|line| {
            let fence = line.trim_start().starts_with("```");
            let was = inside;
            if fence {
                inside = !inside;
            }
            (line, was && !fence, fence)
        })
        .collect()
}

/// The line the byte offset at is on, and that line's start.
fn line_at(text: &str, at: usize) -> (usize, usize) {
    let at = at.min(text.len());
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    (text[..start].matches('\n').count(), start)
}

/// Enter (not sending) at the caret: in a code block, a plain new line (None); on a list item, the next item, or an
/// empty item's marker taken away; else None.
pub fn newline(text: &str, caret: usize) -> Option<(String, usize)> {
    let caret = caret.min(text.len());
    let (n, start) = line_at(text, caret);
    if lines_of(text).get(n).is_some_and(|(_, code, fence)| *code || *fence) {
        return None;
    }
    let m = ITEM.captures(&text[start..caret])?;
    if m[3].trim().is_empty() {
        let mut out = text.to_owned();
        out.replace_range(start..caret, "");
        return Some((out, start));
    }
    let mut marker = m[2].to_owned();
    if marker.starts_with(|c: char| c.is_ascii_digit()) {
        let (digits, end) = marker.split_at(marker.len() - 1);
        marker = format!("{}{end}", digits.parse::<u64>().unwrap_or(0) + 1);
    }
    let insert = format!("\n{}{marker} ", &m[1]);
    let mut out = text.to_owned();
    out.insert_str(caret, &insert);
    Some((out, caret + insert.len()))
}

/// Tab (step 1) or Shift+Tab (-1) over the lines from..to (a caret: the same): list items in or out a level (a
/// bullet two spaces, a number its marker's width), a code block's lines four spaces. None if there's no such line.
pub fn indent(text: &str, from: usize, to: usize, step: i32) -> Option<(String, usize, usize)> {
    let (first, _) = line_at(text, from.min(to));
    let (mut last, last_start) = line_at(text, from.max(to));
    if last > first && from.max(to) == last_start {
        last -= 1;
    }
    let lines = lines_of(text);
    let mut out = Vec::with_capacity(lines.len());
    let (mut changed, mut shift_from, mut shift_to) = (false, 0isize, 0isize);
    let mut offset = 0usize;
    for (n, (line, code, fence)) in lines.iter().enumerate() {
        let mut new = (*line).to_owned();
        if (first..=last).contains(&n) && !fence {
            let m = if *code { None } else { LIST_ITEM.captures(line) };
            if *code || m.is_some() {
                let lead = line.len() - line.trim_start_matches([' ', '\t']).len();
                let unit = match &m {
                    None => 4,
                    Some(m) if "-*+•◦".contains(&m[2]) => 2,
                    Some(m) => m[2].len() + 1,
                };
                let width = line[..lead].replace('\t', "    ").len();
                let wanted = if step > 0 {
                    width + unit
                } else {
                    width.saturating_sub(unit)
                };
                if wanted != width {
                    new = format!("{}{}", " ".repeat(wanted), &line[lead..]);
                    let by = new.len() as isize - line.len() as isize;
                    if offset <= from.min(to) {
                        shift_from += by;
                    }
                    if offset <= from.max(to) {
                        shift_to += by;
                    }
                    changed = true;
                }
            }
        }
        offset += line.len() + 1;
        out.push(new);
    }
    changed.then(|| {
        let (a, b) = (from.min(to) as isize, from.max(to) as isize);
        let text = out.join("\n");
        let clamp = |x: isize| (x.max(0) as usize).min(text.len());
        let (a, b) = (clamp(a + shift_from), clamp(b + shift_to));
        (text, a, b)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_go_on() {
        assert_eq!(newline("- one", 5), Some(("- one\n- ".into(), 8)));
        assert_eq!(newline("1. one", 6), Some(("1. one\n2. ".into(), 10)));
        assert_eq!(newline("a\n- ", 4), Some(("a\n".into(), 2)));
        assert_eq!(newline("plain", 5), None);
        assert_eq!(newline("```\n- x", 7), None);
    }

    #[test]
    fn tabs_indent_items() {
        assert_eq!(indent("- one", 3, 3, 1), Some(("  - one".into(), 5, 5)));
        assert_eq!(indent("  - one", 5, 5, -1), Some(("- one".into(), 3, 3)));
        assert_eq!(indent("prose", 0, 0, 1), None);
        assert_eq!(
            indent("```\nx\n```", 5, 5, 1),
            Some(("```\n    x\n```".into(), 9, 9))
        );
    }
}
