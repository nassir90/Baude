//! How a message box's Markdown reads as it's typed (composerview.ComposerMarkdown), for every head's boxes (a chat's,
//! an Inbox ask's reply, Meta's, a side question's): each line's look (a code block's, a quote's, a heading's, a list
//! item's) and its marks (`code`, **bold**, *italic*, [links](…), addresses, @names, a list's marker, and the markup
//! itself, shown on the line being typed on and hidden elsewhere). A list's "- " is a real bullet while it's written
//! ("•", "◦" a level in) and "-" again when it's sent (to_markdown). Offsets are bytes within a line.
//!
//! What changed between two readings is a run of lines (changed_lines): a head puts its looks on those lines only,
//! the rest of the text keeping what it has.

use std::{ops::Range, sync::LazyLock};

use regex_lite::Regex;

/// A whole line's look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineLook {
    /// A line inside a ``` block.
    Code,
    /// A ``` line.
    Fence,
    /// A "> " line.
    Quote,
    /// A heading: 1, 2, or 3 for any deeper (bold, the body's size).
    Heading(u8),
    /// A list item, its level (0 to 5): its wrapped lines hang under its text.
    Item(u8),
}

/// What a stretch of a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// `code`.
    Inline,
    Bold,
    Italic,
    /// A link's text, or an address.
    Link,
    /// An @name.
    Mention,
    /// A list's bullet or number.
    Marker,
    /// Markup (#, **, `, *, a link's brackets and address): shown dim on the line being typed on, hidden elsewhere.
    Markup,
    /// A quote's "> ": never shown (its look says it's a quote).
    QuoteMarker,
}

/// One line's look and marks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LineMarks {
    pub look: Option<LineLook>,
    /// (bytes within the line, mark), in the order they're put on.
    pub marks: Vec<(Range<usize>, Mark)>,
}

/// What the compose scenes type into a box: a bit of every look.
pub const SAMPLE: &str = "# Release plan for **Friday**\nAsk @juniper about the [release notes](https://example.com/notes) and run `cargo test` first.\n- check the *login* fix\n  - and the settings page\n> the build is green on staging\n```\nlet ok = deploy(\"prod\");\n```\n";

/// The bullet at a level: • at the top, ◦ one in, alternating further down (markdownview.bullet_for).
pub fn bullet_for(depth: usize) -> char {
    if depth % 2 == 0 { '•' } else { '◦' }
}

static FENCE_LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\s*```\s*(\S*)").expect("a regex"));
static HEADING: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})\s+").expect("a regex"));
static ITEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]|\d+[.)])\s+(.*)$").expect("a regex"));
static BULLET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(\s*)([-*+•◦]) ").expect("a regex"));
static INLINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`[^`\n]+`").expect("a regex"));
static BOLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\*\*[^*\n]+\*\*").expect("a regex"));
static LINK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\(([^)\s]+)\)").expect("a regex"));
static ADDRESS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://[^\s<>()\[\]]+").expect("a regex"));
static MENTION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"@[\w][\w.\-]*[\w]|@[\w]").expect("a regex"));

/// Where the code blocks are in text being written, of its lines: (first line, last line, closed), in order
/// (markdownview.fence_spans, ``` only). A fence a later bare one closes goes to it. One nothing closes has only the
/// lines right after it, up to a blank one, never the rest of the text. With an odd number, one's left over: the one
/// on the line being typed on (typing), as it's the new one; else the one that leaves the fewest lines in code, so a
/// fence typed above blocks that were there doesn't turn them inside out.
pub fn fence_spans(lines: &[&str], typing: Option<usize>) -> Vec<(usize, usize, bool)> {
    let fences: Vec<(usize, bool)> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("```"))
        .filter_map(|(n, line)| FENCE_LINE.captures(line).map(|c| (n, c[1].is_empty())))
        .collect();
    let paired = |some: &[(usize, bool)]| {
        let (mut closed, mut loose, mut i) = (Vec::new(), Vec::new(), 0);
        while i < some.len() {
            if i + 1 < some.len() && some[i + 1].1 {
                closed.push((some[i].0, some[i + 1].0));
                i += 2;
            } else {
                loose.push(some[i].0);
                i += 1;
            }
        }
        (closed, loose)
    };
    let (mut closed, mut loose) = paired(&fences);
    if fences.len() % 2 == 1 && fences.len() <= 64 {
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
fn kinds(lines: &[&str], typing: Option<usize>) -> Vec<(bool, bool)> {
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

/// *italic* spans in a line (Python's (?<![\w*])\*(?!\s)[^*\n]+(?<!\s)\*(?![\w*]), its look-around by hand).
fn italics(line: &str) -> Vec<Range<usize>> {
    let b = line.as_bytes();
    let word = |i: usize| line[i..].chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_');
    let word_before = |i: usize| line[..i].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        let opens = b[i] == b'*'
            && !(i > 0 && (b[i - 1] == b'*' || word_before(i)))
            && b.get(i + 1).is_some_and(|c| !c.is_ascii_whitespace() && *c != b'*');
        if !opens {
            i += 1;
            continue;
        }
        let close = (i + 2..b.len()).find(|&j| b[j] == b'*');
        match close {
            Some(j)
                if !b[j - 1].is_ascii_whitespace()
                    && !b.get(j + 1).is_some_and(|c| *c == b'*')
                    && !(j + 1 < b.len() && word(j + 1)) =>
            {
                out.push(i..j + 1);
                i = j + 1;
            }
            _ => i += 1,
        }
    }
    out
}

/// One line that isn't code: its look and marks.
fn line_marks(line: &str) -> LineMarks {
    let mut out = LineMarks::default();
    if let Some(h) = HEADING.captures(line) {
        let level = h[1].len().min(3) as u8;
        out.look = Some(LineLook::Heading(level));
        out.marks.push((0..h.get(0).map_or(0, |m| m.end()), Mark::Markup));
    } else if line.starts_with('>') {
        out.look = Some(LineLook::Quote);
        out.marks.push((0..if line.starts_with("> ") { 2 } else { 1 }, Mark::QuoteMarker));
    } else if let Some(m) = ITEM.captures(line) {
        out.look = Some(LineLook::Item(depth(&m[1]).min(5) as u8));
        if let Some(marker) = m.get(2) {
            out.marks.push((marker.range(), Mark::Marker));
        }
    }
    let code: Vec<Range<usize>> = INLINE.find_iter(line).map(|m| m.range()).collect();
    let in_code = |r: &Range<usize>| code.iter().any(|c| c.start <= r.start && r.end <= c.end);
    for r in &code {
        out.marks.push((r.clone(), Mark::Inline));
        out.marks.push((r.start..r.start + 1, Mark::Markup));
        out.marks.push((r.end - 1..r.end, Mark::Markup));
    }
    for m in BOLD.find_iter(line) {
        let r = m.range();
        out.marks.push((r.clone(), Mark::Bold));
        out.marks.push((r.start..r.start + 2, Mark::Markup));
        out.marks.push((r.end - 2..r.end, Mark::Markup));
    }
    for r in italics(line) {
        out.marks.push((r.clone(), Mark::Italic));
        out.marks.push((r.start..r.start + 1, Mark::Markup));
        out.marks.push((r.end - 1..r.end, Mark::Markup));
    }
    let mut linked: Vec<Range<usize>> = Vec::new();
    for c in LINK.captures_iter(line) {
        let (whole, text) = (c.get(0).map(|m| m.range()).unwrap_or_default(), c.get(1).map(|m| m.range()).unwrap_or_default());
        if in_code(&whole) {
            continue;
        }
        out.marks.push((text.clone(), Mark::Link));
        out.marks.push((whole.start..text.start, Mark::Markup));
        out.marks.push((text.end..whole.end, Mark::Markup));
        linked.push(whole);
    }
    for m in ADDRESS.find_iter(line) {
        // (a full stop or comma after an address ends the sentence, not the address)
        let r = m.start()..m.start() + m.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?', '\'', '"']).len();
        if !in_code(&r) && !linked.iter().any(|l| l.start <= r.start && r.end <= l.end) {
            out.marks.push((r, Mark::Link));
        }
    }
    for m in MENTION.find_iter(line) {
        let r = m.range();
        let after_word = line[..r.start].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '@');
        if !after_word && !in_code(&r) && !linked.iter().any(|l| l.start <= r.start && r.end <= l.end) {
            out.marks.push((r, Mark::Mention));
        }
    }
    out
}

/// Layout needs the block kind without running inline markup on every line.
pub fn block_looks(text: &str) -> Vec<Option<LineLook>> {
    let lines: Vec<_> = text.split('\n').collect();
    lines.iter().zip(kinds(&lines, None)).map(|(line, (code, fence))| {
        if code || fence { None }
        else if let Some(tail) = line.strip_prefix('>') {
            (!tail.trim_start().starts_with('>')).then_some(LineLook::Quote)
        }
        else { HEADING.captures(line).map(|h| LineLook::Heading(h[1].len().min(3) as u8)) }
    }).collect()
}

#[test]
fn page_layout_keeps_quotes_and_headings_out_of_code() {
    assert_eq!(block_looks(">> nested\n> > nested"), [None,None]);
    let text = "# Rain\n> Wind\n```\n> example\n# literal\n```\n## Next";
    let looks = block_looks(text);
    assert_eq!(looks, [Some(LineLook::Heading(1)), Some(LineLook::Quote), None, None, None, None, Some(LineLook::Heading(2))]);
}

/// Each line of text's look and marks; typing, the line the caret's on (for which fence is the new one).
pub fn marks(text: &str, typing: Option<usize>) -> Vec<LineMarks> {
    let lines: Vec<&str> = text.split('\n').collect();
    let kinds = kinds(&lines, typing);
    lines
        .iter()
        .zip(kinds)
        .map(|(line, (code, fence))| match (code, fence) {
            (_, true) => LineMarks { look: Some(LineLook::Fence), marks: vec![] },
            (true, false) => LineMarks { look: Some(LineLook::Code), marks: vec![] },
            _ => line_marks(line),
        })
        .collect()
}

/// The lines of new that differ from old, text or marks, as a run (new's line numbers), lines kept at its start and
/// its end left out: an edit's lines, or a fence's whole block. Empty where nothing changed. old and new are each a
/// text and its marks.
pub fn changed_lines(old: (&str, &[LineMarks]), new: (&str, &[LineMarks])) -> Range<usize> {
    fn pair<'a>((text, marks): (&'a str, &'a [LineMarks])) -> Vec<(&'a str, &'a LineMarks)> {
        text.split('\n').zip(marks).collect()
    }
    let (old, new) = (pair(old), pair(new));
    let start = old.iter().zip(&new).take_while(|(a, b)| a == b).count();
    let room = old.len().min(new.len()) - start;
    let end = old.iter().rev().zip(new.iter().rev()).take(room).take_while(|(a, b)| a == b).count();
    start..new.len() - end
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

    fn of(line: &str) -> Vec<(&str, Mark)> {
        let lm = &marks(line, None)[0];
        lm.marks.iter().map(|(r, m)| (&line[r.clone()], *m)).collect()
    }

    #[test]
    fn inline_marks_and_their_markup() {
        assert_eq!(
            of("a **b** and *c* `d`"),
            [
                ("`d`", Mark::Inline),
                ("`", Mark::Markup),
                ("`", Mark::Markup),
                ("**b**", Mark::Bold),
                ("**", Mark::Markup),
                ("**", Mark::Markup),
                ("*c*", Mark::Italic),
                ("*", Mark::Markup),
                ("*", Mark::Markup),
            ]
        );
        // (no italic inside a word, or across a space, or out of **)
        assert!(of("a*b*c and * x*").is_empty());
        assert_eq!(of("**b**").iter().filter(|(_, m)| *m == Mark::Italic).count(), 0);
    }

    #[test]
    fn links_addresses_and_names() {
        assert_eq!(
            of("see [the docs](https://x.y/z) or https://a.b, ask @naza.u"),
            [
                ("the docs", Mark::Link),
                ("[", Mark::Markup),
                ("](https://x.y/z)", Mark::Markup),
                ("https://a.b", Mark::Link),
                ("@naza.u", Mark::Mention),
            ]
        );
        // (an address in a word is no @name; nor is one in `code`)
        assert!(of("me@host.com").is_empty());
        assert_eq!(of("`@x`").len(), 3);
    }

    #[test]
    fn line_looks() {
        let text = "# Title\n### Deep\n> said\n- one\n    • four in\nplain";
        let looks: Vec<_> = marks(text, None).into_iter().map(|l| l.look).collect();
        assert_eq!(
            looks,
            [
                Some(LineLook::Heading(1)),
                Some(LineLook::Heading(3)),
                Some(LineLook::Quote),
                Some(LineLook::Item(0)),
                Some(LineLook::Item(2)),
                None
            ]
        );
        assert_eq!(marks("# Title", None)[0].marks, [(0..2, Mark::Markup)]);
        assert_eq!(marks("> said", None)[0].marks, [(0..2, Mark::QuoteMarker)]);
    }

    #[test]
    fn code_blocks_as_they_are_typed() {
        let text = "```rust\nlet **x** = 1;\n```\nafter";
        let looks: Vec<_> = marks(text, None).into_iter().map(|l| l.look).collect();
        assert_eq!(looks, [Some(LineLook::Fence), Some(LineLook::Code), Some(LineLook::Fence), None]);
        // (one being typed holds only the lines up to a blank one)
        let open = "```\ncode\nmore\n\nprose";
        let looks: Vec<_> = marks(open, Some(0)).into_iter().map(|l| l.look).collect();
        assert_eq!(looks, [Some(LineLook::Fence), Some(LineLook::Code), Some(LineLook::Code), None, None]);
        // (a fence typed above a closed block is the new one, not the block turned inside out)
        let lines = ["```", "new", "", "```", "old", "```"];
        assert_eq!(fence_spans(&lines, Some(0)), [(0, 1, false), (3, 5, true)]);
        assert_eq!(fence_spans(&lines, None), [(0, 1, false), (3, 5, true)]);
    }

    #[test]
    fn only_the_lines_changed_are_put_on_again() {
        let at = |text: &'static str, typing| (text, marks(text, typing));
        fn changed(a: &(&str, Vec<LineMarks>), b: &(&str, Vec<LineMarks>)) -> Range<usize> {
            changed_lines((a.0, &a.1), (b.0, &b.1))
        }
        let old = at("a\n**b**\nc\nd", None);
        assert_eq!(changed(&old, &at("a\n**b** more\nc\nd", None)), 1..2);
        assert_eq!(changed(&old, &at("a\n**bx**\nc\nd", None)), 1..2);
        assert_eq!(changed(&old, &at("a\n**b**\n\nc\nd", None)), 2..3);
        assert_eq!(changed(&old, &at("```\na\n**b**\nc\nd", Some(0))), 0..5);
        assert_eq!(changed(&old, &old), 4..4);
    }

    #[test]
    fn bullets_while_written_dashes_when_sent() {
        let text = "- one\n  - two\n    * three\n```\n- code\n```\n-not";
        assert_eq!(bullets_to_make(text, None), [(0, 0, '•'), (1, 2, '◦'), (2, 4, '•')]);
        assert_eq!(bullets_to_make("• one\n  ◦ two", None), []);
        assert_eq!(to_markdown("• one\n  ◦ two\n```\n• code\n```"), "- one\n  - two\n```\n• code\n```");
    }
}
