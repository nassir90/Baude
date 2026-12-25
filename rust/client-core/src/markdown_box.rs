//! A message box's Markdown as it's typed, for every head's boxes and a page's: where its code blocks are, and its lists'
//! "- " a real bullet while it's written ("•", "◦" a level in) and "-" again when it's sent (to_markdown). How its
//! lines look is markdown_page's (message_looks).

use std::{ops::Range, sync::LazyLock};

use regex_lite::Regex;

/// What the compose scenes type into a box: a bit of every look.
pub const SAMPLE: &str = "# Release plan for **Friday**\nAsk @juniper about the [release notes](https://example.com/notes) and run `cargo test` first.\n- check the *login* fix\n  - and the settings page\n> the build is green on staging\n```\nlet ok = deploy(\"prod\");\n```\n";

/// The bullet at a level: • at the top, ◦ one in, alternating further down.
pub fn bullet_for(depth: usize) -> char {
    if depth % 2 == 0 { '•' } else { '◦' }
}

static FENCE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*(`{3,})\s*(\S*)").expect("a regex"));
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]) ").expect("a regex"));

/// Where the code blocks are in text being written, of its lines: (first line, last line, closed), in order
/// (``` only). A fence a later bare one closes goes to it. One nothing closes has only the
/// lines right after it, up to a blank one, never the rest of the text. With an odd number, one's left over: the one
/// on the line being typed on (typing), as it's the new one; else the one that leaves the fewest lines in code, so a
/// fence typed above blocks that were there doesn't turn them inside out.
pub fn fence_spans(lines: &[&str], typing: Option<usize>) -> Vec<(usize, usize, bool)> {
    // (each its line, whether it's bare, its backticks: a block's closed by a bare one of as many, those of fewer in it)
    let fences: Vec<(usize, bool, usize)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("```"))
        .filter_map(|(n, line)| FENCE_LINE.captures(line).map(|c| (n, c[2].is_empty(), c[1].len())))
        .collect();
    let paired = |some: &[(usize, bool, usize)]| {
        let (mut closed, mut loose, mut i) = (Vec::new(), Vec::new(), 0);
        while i < some.len() {
            match some[i + 1..].iter().position(|f| f.2 >= some[i].2).map(|n| i + 1 + n) {
                Some(end) if some[end].1 => {
                    closed.push((some[i].0, some[end].0));
                    i = end + 1;
                }
                _ => {
                    loose.push(some[i].0);
                    i += 1;
                }
            }
        }
        (closed, loose)
    };
    let (mut closed, mut loose) = paired(&fences);
    if !loose.is_empty() && fences.len() % 2 == 1 && fences.len() <= 64 {
        let without = |j: usize| {
            let rest: Vec<_> = fences.iter().enumerate().filter(|(i, _)| *i != j).map(|(_, f)| *f).collect();
            let (kept, mut left) = paired(&rest);
            left.push(fences[j].0);
            (kept, left)
        };
        let here = fences.iter().rposition(|f| Some(f.0) == typing);
        (closed, loose) = match here {
            Some(j) => without(j),
            None => (0..fences.len())
                .rev()
                .map(without)
                .min_by_key(|(kept, left)| (left.len(), kept.iter().map(|(a, b)| b - a).sum::<usize>()))
                .unwrap_or_default(),
        };
    }
    let at_fence: Vec<usize> = fences.iter().map(|f| f.0).collect();
    let mut spans: Vec<_> = closed.into_iter().map(|(a, b)| (a, b, true)).collect();
    for first in loose {
        let mut last = first;
        while last + 1 < lines.len() && !lines[last + 1].trim().is_empty() && !at_fence.contains(&(last + 1)) {
            last += 1;
        }
        spans.push((first, last, false));
    }
    spans.sort();
    spans
}

/// Each line's (inside a code block, a fence line).
pub(crate) fn kinds(lines: &[&str], typing: Option<usize>) -> Vec<(bool, bool)> {
    let mut kinds = vec![(false, false); lines.len()];
    for (first, last, closed) in fence_spans(lines, typing) {
        for kind in &mut kinds[first + 1..=last] {
            *kind = (true, false);
        }
        kinds[first] = (false, true);
        if closed {
            kinds[last] = (true, true);
        }
    }
    kinds
}

/// The level of a list item indented by lead: two spaces a level, a tab four.
fn depth(lead: &str) -> usize {
    lead.chars().map(|c| if c == '\t' { 4 } else { 1 }).sum::<usize>() / 2
}

/// A list's "- ", "* " or "+ " made a real bullet as it's written: • at the top level, ◦ one in (picked again as a
/// line's indented or outdented); code left as it is. Each (line, byte in it, the bullet it's to be).
pub fn bullets_to_make(text: &str, typing: Option<usize>) -> Vec<(usize, usize, char)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let kinds = kinds(&lines, typing);
    lines
        .iter()
        .zip(kinds)
        .enumerate()
        .filter(|(_, (_, (code, fence)))| !code && !fence)
        .filter_map(|(n, (line, _))| {
            let m = BULLET.captures(line)?;
            let want = bullet_for(depth(&m[1]));
            (!m[2].starts_with(want)).then(|| (n, m[1].len(), want))
        })
        .collect()
}

/// Format only characters being pasted, using the surrounding draft to
/// distinguish list markers from code and ordinary mid-line punctuation.
pub fn pasted_list(draft: &str, selection: Range<usize>, text: &str) -> String {
    if !text.contains(['-', '*', '+', '•', '◦']) {
        return text.to_owned();
    }
    let mut next = draft.to_owned();
    next.replace_range(selection.clone(), text);
    let end = selection.start + text.len();
    let typing = next[..end].matches('\n').count();
    let starts: Vec<_> = std::iter::once(0).chain(next.match_indices('\n').map(|(i, _)| i + 1)).collect();
    let mut out = String::with_capacity(text.len());
    let mut copied = selection.start;
    for (line, byte, glyph) in bullets_to_make(&next, Some(typing)) {
        let at = starts[line] + byte;
        if (selection.start..end).contains(&at) {
            out.push_str(&next[copied..at]);
            out.push(glyph);
            copied = at + next[at..].chars().next().unwrap().len_utf8();
        }
    }
    out.push_str(&next[copied..end]);
    out
}

/// Markdown as a page's box shows it: its lists' "- " real bullets, • and ◦ by depth (code left as it is); to_markdown
/// gives it back. "* " and "+ " items are left as they're written, so a page round-trips as it was.
pub fn with_bullets(text: &str) -> String {
    let mut lines: Vec<String> = text.split('\n').map(str::to_owned).collect();
    for (n, byte, glyph) in bullets_to_make(text, None) {
        if let Some(line) = lines.get_mut(n)
            && let Some(c) = line[byte..].chars().next().filter(|c| *c == '-')
        {
            line.replace_range(byte..byte + c.len_utf8(), &glyph.to_string());
        }
    }
    lines.join("\n")
}

/// A box's text as Markdown to send: its bullets "-" again (code left as it is).
pub fn to_markdown(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let kinds = kinds(&lines, None);
    lines
        .iter()
        .zip(kinds)
        .map(|(line, (code, fence))| {
            let lead = line.len() - line.trim_start().len();
            let rest = &line[lead..];
            match rest.strip_prefix(['•', '◦']) {
                Some(after) if !code && !fence && after.starts_with(' ') => format!("{}-{after}", &line[..lead]),
                _ => (*line).to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paste_formats_only_inserted_markers_in_their_final_context() {
        assert_eq!(pasted_list("π: ", 4..4, "- literal\n  - item"), "- literal\n  ◦ item");
        assert_eq!(pasted_list("  old\n", 2..5, "- new"), "◦ new");
        assert_eq!(pasted_list("```\n\n```", 4..4, "- code"), "- code");
        let list = "- item\n".repeat(1200);
        let pasted = pasted_list("", 0..0, &list);
        assert_eq!(pasted, "• item\n".repeat(1200));
        assert_eq!(to_markdown(&pasted), list);
    }

    #[test]
    fn bullets_shown_and_given_back() {
        let md = "- one\n  - two\n```\n- code\n```\n* star\n+ plus";
        let shown = with_bullets(md);
        assert_eq!(shown, "• one\n  ◦ two\n```\n- code\n```\n* star\n+ plus");
        assert_eq!(to_markdown(&shown), md);
    }

    #[test]
    fn code_blocks_as_they_are_typed() {
        let of = |text: &str| kinds(&text.split('\n').collect::<Vec<_>>(), None);
        let (code, fence, prose) = ((true, false), (false, true), (false, false));
        assert_eq!(of("```rust\nlet **x** = 1;\n```\nafter"), [fence, code, (true, true), prose]);
        // (one being typed holds only the lines up to a blank one)
        assert_eq!(of("```\ncode\nmore\n\nprose"), [fence, code, code, prose, prose]);
        // (a fence typed above a closed block is the new one, not the block turned inside out)
        let lines = ["```", "new", "", "```", "old", "```"];
        assert_eq!(fence_spans(&lines, Some(0)), [(0, 1, false), (3, 5, true)]);
        assert_eq!(fence_spans(&lines, None), [(0, 1, false), (3, 5, true)]);
    }

    #[test]
    fn bullets_while_written_dashes_when_sent() {
        let text = "- one\n  - two\n    * three\n```\n- code\n```\n-not";
        assert_eq!(bullets_to_make(text, None), [(0, 0, '•'), (1, 2, '◦'), (2, 4, '•')]);
        assert_eq!(bullets_to_make("• one\n  ◦ two", None), []);
        assert_eq!(to_markdown("• one\n  ◦ two\n```\n• code\n```"), "- one\n  - two\n```\n• code\n```");
    }
}
