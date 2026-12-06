//! The box's text as it's written (composerview.ComposerMarkdown, chatinput's `in_code`): its markdown shown as typed
//! (`style`: what each line is and the spans drawn over it, the symbols hidden off the caret's line), and the edits
//! its keys make: Enter's (a list's next item, an unclosed code block's fence), Tab's (a list item in or out a level,
//! a code line four spaces), Alt+Up/Down's (a list item past its neighbour), a selection wrapped in marks, a quote's
//! Backspace, bullets made as they're typed (- * + become • and ◦) and turned back into - as it's sent.
//!
//! Everything is in characters (a GTK text iter's offsets), never bytes: `chars` and `byte_at` convert.

use std::sync::OnceLock;

use regex::Regex;

pub const BULLET: char = '•';
pub const SUB_BULLET: char = '◦';
/// px a list level is set in, in the chat and in the box (markdownview.INDENT_STEP).
pub const INDENT_STEP: i32 = 18;
/// The heading sizes, as Pango's x-large and large; h3 and past are bold at the body's size.
pub const HEADING_SCALE: [f64; 3] = [1.44, 1.2, 1.0];

/// One edit: the characters `start..end` of the text as it is then replaced by `insert`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub start: usize,
    pub end: usize,
    pub insert: String,
}

impl Edit {
    pub fn new(start: usize, end: usize, insert: impl Into<String>) -> Self {
        Self {
            start,
            end,
            insert: insert.into(),
        }
    }
}

/// What a key did: its edits, made in order (each on the text the ones before it left), as one undo step, then the
/// selection (anchor, caret) it leaves, if it sets one.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Change {
    pub edits: Vec<Edit>,
    pub select: Option<(usize, usize)>,
}

impl Change {
    /// Where offset `at` is once the edits are made: before an edit, where it was; after it, moved by it; in what it
    /// replaced, after what it put in (as GTK's insert mark goes).
    pub fn map(&self, mut at: usize) -> usize {
        for edit in &self.edits {
            if at > edit.end {
                at = at + chars(&edit.insert) - (edit.end - edit.start);
            } else if at >= edit.start {
                at = edit.start + chars(&edit.insert);
            }
        }
        at
    }

    /// The change made to text.
    pub fn apply(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for edit in &self.edits {
            let (a, b) = (byte_at(&out, edit.start), byte_at(&out, edit.end));
            out.replace_range(a..b, &edit.insert);
        }
        out
    }
}

/// The byte where character `at` starts (the end past the last).
pub fn byte_at(text: &str, at: usize) -> usize {
    text.char_indices().nth(at).map_or(text.len(), |(i, _)| i)
}

/// The character the byte `at` is in.
pub fn char_at(text: &str, at: usize) -> usize {
    text[..at.min(text.len())].chars().count()
}

pub fn chars(text: &str) -> usize {
    text.chars().count()
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("a valid pattern"))
}

/// A list item's line: (indent, marker, rest), as markdownview._ITEM.
fn item(line: &str) -> Option<regex::Captures<'_>> {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^(\s*)([-*+•◦]|\d+[.)])\s+(.*)$").captures(line)
}

/// A line starting a list item (composerview._LIST_ITEM: marker and one space).
fn list_item(line: &str) -> Option<regex::Captures<'_>> {
    static RE: OnceLock<Regex> = OnceLock::new();
    re(&RE, r"^(\s*)([-*+•◦]|\d+[.)])\s").captures(line)
}

fn expand_tabs(s: &str) -> usize {
    let mut col = 0;
    for ch in s.chars() {
        if ch == '\t' {
            col += 4 - col % 4;
        } else {
            col += 1;
        }
    }
    col
}

/// The bullet for a level: • at the top, ◦ one in, alternating further down (markdownview.bullet_for).
pub fn bullet_for(depth: usize) -> char {
    if depth % 2 == 0 { BULLET } else { SUB_BULLET }
}

/// Where the code blocks are in text being written, of its lines: (first line, last line, closed), in order
/// (markdownview.fence_spans). A fence a later bare one closes goes to it; one nothing closes has the lines right after
/// it up to a blank one. With an odd number, one's left over: the one on a line being typed on (`typing`) if there is
/// one, else the one that leaves the fewest lines in code.
pub fn fence_spans(
    lines: &[&str],
    tildes: bool,
    typing: Option<usize>,
) -> Vec<(usize, usize, bool)> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let fence = re(&RE, r"^\s*(```|~~~)\s*(\S*)");
    let mut fences = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        if line.contains("```") || tildes && line.contains("~~~") {
            if let Some(m) = fence.captures(line)
                && (tildes || &m[1] == "```")
            {
                fences.push((n, m[2].is_empty()));
            }
        }
    }
    fn paired(some: &[(usize, bool)]) -> (Vec<(usize, usize)>, Vec<usize>) {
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
    }
    let (mut closed, mut loose) = paired(&fences);
    if fences.len() % 2 == 1 && fences.len() <= 64 {
        let without = |j: usize| {
            let rest: Vec<_> = fences
                .iter()
                .enumerate()
                .filter(|(k, _)| *k != j)
                .map(|(_, f)| *f)
                .collect();
            let (kept, mut left) = paired(&rest);
            left.push(fences[j].0);
            (kept, left)
        };
        let here: Vec<usize> = (0..fences.len())
            .filter(|j| Some(fences[*j].0) == typing)
            .collect();
        (closed, loose) = if let Some(j) = here.last() {
            without(*j)
        } else {
            (0..fences.len())
                .rev()
                .map(without)
                .min_by_key(|(kept, left)| {
                    (left.len(), kept.iter().map(|(a, b)| b - a).sum::<usize>())
                })
                .expect("an odd number is one at least")
        };
    }
    let at_fence: std::collections::BTreeSet<usize> = fences.iter().map(|f| f.0).collect();
    let mut spans: Vec<(usize, usize, bool)> =
        closed.into_iter().map(|(a, b)| (a, b, true)).collect();
    for first in loose {
        let mut last = first;
        while last + 1 < lines.len()
            && !lines[last + 1].trim().is_empty()
            && !at_fence.contains(&(last + 1))
        {
            last += 1;
        }
        spans.push((first, last, false));
    }
    spans.sort();
    spans
}

/// Whether a place (in characters) in text is in a fenced code block or an inline `code` span (markdownview.in_code,
/// without ~~~ as the box has it).
pub fn in_code(text: &str, offset: usize) -> bool {
    let before = &text[..byte_at(text, offset)];
    let at = before.matches('\n').count();
    let lines: Vec<&str> = text.split('\n').collect();
    fence_spans(&lines, false, Some(at))
        .iter()
        .any(|(first, last, _)| *first <= at && at <= *last)
        || before
            .rsplit('\n')
            .next()
            .unwrap_or("")
            .matches('`')
            .count()
            % 2
            == 1
}

/// What a line of the box is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Plain,
    /// A heading, its level 1, 2 or 3 (h3 and past).
    Heading(u8),
    Quote,
    /// A list item, how deep (0 to 5).
    Item(u8),
    /// Inside a code block.
    Code,
    /// A code block's fence.
    Fence,
}

/// What's drawn over a run of the text.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tag {
    Bold,
    Italic,
    /// `inline code`: monospace, shaded.
    Inline,
    /// A markdown symbol on the caret's line: dim.
    Syntax,
    /// A markdown symbol off the caret's line, or a quote's marker anywhere: not drawn.
    Hidden,
    /// A list item's bullet or number: bold, a little dim.
    Marker,
    /// An @name the catalogue knows, or the @search being typed: coloured.
    Ref,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub tag: Tag,
}

/// The box's text as it's drawn (ComposerMarkdown._restyle_tags).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Styled {
    /// Each line's kind, by line.
    pub lines: Vec<LineKind>,
    /// Character runs, in the whole text's offsets.
    pub spans: Vec<Span>,
    /// The code blocks (first line, last line): one rounded shade behind each.
    pub code_blocks: Vec<(usize, usize)>,
    /// The quote runs (first line, last line): a rule at the left of each.
    pub quotes: Vec<(usize, usize)>,
}

/// Each line's (inside a code block, a fence) (ComposerMarkdown._lines).
fn line_code(lines: &[&str], typing: Option<usize>) -> Vec<(bool, bool)> {
    let mut kinds = vec![(false, false); lines.len()];
    for (first, last, closed) in fence_spans(lines, false, typing) {
        for kind in kinds.iter_mut().take(last + 1).skip(first + 1) {
            *kind = (true, false);
        }
        kinds[first] = (false, true);
        if closed {
            kinds[last] = (true, true);
        }
    }
    kinds
}

/// The length of the "> " a quote line starts with (0: not a quote).
pub fn quote_marker(line: &str) -> usize {
    if !line.starts_with('>') {
        0
    } else if line.starts_with("> ") {
        2
    } else {
        1
    }
}

/// The line (0-based) character `at` is on, and where that line starts.
pub fn line_of(text: &str, at: usize) -> (usize, usize) {
    let mut line = 0;
    let mut start = 0;
    for (i, ch) in text.chars().enumerate() {
        if i >= at {
            break;
        }
        if ch == '\n' {
            line += 1;
            start = i + 1;
        }
    }
    (line, start)
}

/// The character offset each line starts at.
fn line_starts(lines: &[&str]) -> Vec<usize> {
    let mut starts = Vec::with_capacity(lines.len());
    let mut at = 0;
    for line in lines {
        starts.push(at);
        at += chars(line) + 1;
    }
    starts
}

/// The box's markdown as drawn, the caret at `caret` (its line shows its symbols dim; every other hides them).
pub fn style(text: &str, caret: usize) -> Styled {
    static HEAD: OnceLock<Regex> = OnceLock::new();
    static INLINE: OnceLock<Regex> = OnceLock::new();
    static BOLD: OnceLock<Regex> = OnceLock::new();
    let head = re(&HEAD, r"^(#{1,6})\s+");
    let lines: Vec<&str> = text.split('\n').collect();
    let (caret_line, _) = line_of(text, caret);
    let kinds = line_code(&lines, Some(caret_line));
    let starts = line_starts(&lines);
    let mut styled = Styled {
        code_blocks: fence_spans(&lines, false, Some(caret_line))
            .into_iter()
            .map(|(a, b, _)| (a, b))
            .collect(),
        ..Styled::default()
    };
    for (n, line) in lines.iter().enumerate() {
        let (code, fence) = kinds[n];
        let at = starts[n];
        let span = |styled: &mut Styled, a: usize, b: usize, tag: Tag| {
            if b > a {
                styled.spans.push(Span {
                    start: at + a,
                    end: at + b,
                    tag,
                })
            }
        };
        let hide = if n == caret_line {
            Tag::Syntax
        } else {
            Tag::Hidden
        };
        if fence || code {
            styled.lines.push(if fence {
                LineKind::Fence
            } else {
                LineKind::Code
            });
            continue;
        }
        if let Some(h) = head.captures(line) {
            styled
                .lines
                .push(LineKind::Heading(h[1].len().min(3) as u8));
            span(&mut styled, 0, chars(&h[0]), hide);
        } else if line.starts_with('>') {
            styled.lines.push(LineKind::Quote);
            match styled.quotes.last_mut() {
                Some((_, last)) if *last + 1 == n => *last = n,
                _ => styled.quotes.push((n, n)),
            }
            span(&mut styled, 0, quote_marker(line), Tag::Hidden);
        } else if let Some(m) = item(line) {
            let depth = (expand_tabs(&m[1]) / 2).min(5);
            styled.lines.push(LineKind::Item(depth as u8));
            let (a, b) = (m.get(2).unwrap().start(), m.get(2).unwrap().end());
            span(&mut styled, char_at(line, a), char_at(line, b), Tag::Marker);
        } else {
            styled.lines.push(LineKind::Plain);
        }
        for (rx, tag, mark) in [
            (re(&INLINE, r"`[^`\n]+`"), Tag::Inline, 1),
            (re(&BOLD, r"\*\*[^*\n]+\*\*"), Tag::Bold, 2),
        ] {
            for m in rx.find_iter(line) {
                let (a, b) = (char_at(line, m.start()), char_at(line, m.end()));
                span(&mut styled, a, b, tag);
                span(&mut styled, a, a + mark, hide);
                span(&mut styled, b - mark, b, hide);
            }
        }
        // (?<![\w*])\*(?!\s)[^*\n]+(?<!\s)\*(?![\w*]), tried at each *, the look-arounds by hand
        let cs: Vec<char> = line.chars().collect();
        let word =
            |c: Option<&char>| c.is_some_and(|c| c.is_alphanumeric() || *c == '_' || *c == '*');
        let mut i = 0;
        while i < cs.len() {
            if cs[i] != '*' || i > 0 && word(cs.get(i - 1)) {
                i += 1;
                continue;
            }
            let close = (i + 1..cs.len()).find(|j| cs[*j] == '*');
            match close {
                Some(j)
                    if j > i + 1
                        && !cs[i + 1].is_whitespace()
                        && !cs[j - 1].is_whitespace()
                        && !word(cs.get(j + 1)) =>
                {
                    span(&mut styled, i, j + 1, Tag::Italic);
                    span(&mut styled, i, i + 1, hide);
                    span(&mut styled, j, j + 1, hide);
                    i = j + 1;
                }
                _ => i += 1,
            }
        }
    }
    styled
}

/// The edits that make each list item's bullet its level's: '- ', '* ' or '+ ' starting a line becomes • at the top
/// level, ◦ one in (ComposerMarkdown.make_bullets). Each swaps one character for one: nothing else moves.
pub fn make_bullets(text: &str) -> Vec<Edit> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let bullet = re(&RE, r"^(\s*)([-*+•◦]) ");
    let lines: Vec<&str> = text.split('\n').collect();
    let kinds = line_code(&lines, None);
    let starts = line_starts(&lines);
    let mut edits = Vec::new();
    for (n, line) in lines.iter().enumerate() {
        let (code, fence) = kinds[n];
        if code || fence {
            continue;
        }
        if let Some(m) = bullet.captures(line) {
            let want = bullet_for(expand_tabs(&m[1]) / 2);
            if m[2].chars().next() != Some(want) {
                let at = starts[n] + chars(&m[1]);
                edits.push(Edit::new(at, at + 1, want.to_string()));
            }
        }
    }
    edits
}

/// The box's text as markdown to send: bullets back to '-', code blocks untouched (ComposerMarkdown.to_markdown).
pub fn to_markdown(text: &str) -> String {
    let lines: Vec<&str> = text.split('\n').collect();
    let mut code = std::collections::BTreeSet::new();
    for (first, last, _) in fence_spans(&lines, false, None) {
        code.extend(first..=last);
    }
    lines
        .iter()
        .enumerate()
        .map(|(n, line)| {
            if code.contains(&n) {
                return (*line).to_owned();
            }
            let lead = line.len() - line.trim_start().len();
            let rest = &line[lead..];
            let mut it = rest.chars();
            match (it.next(), it.next()) {
                (Some(BULLET | SUB_BULLET), Some(' ')) => {
                    format!(
                        "{}-{}",
                        &line[..lead],
                        &rest[rest.chars().next().unwrap().len_utf8()..]
                    )
                }
                _ => (*line).to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The code block the caret's line is in (on its opening fence, or inside): (first line, last line, closed).
fn block_here(text: &str, caret: usize) -> Option<(usize, usize, bool)> {
    let lines: Vec<&str> = text.split('\n').collect();
    let (line, _) = line_of(text, caret);
    fence_spans(&lines, false, Some(line))
        .into_iter()
        .find(|(first, last, closed)| {
            *first <= line && if *closed { line < *last } else { line <= *last }
        })
}

/// Enter not sending (ComposerMarkdown.newline). In a code block: a plain new line, and an unclosed block's closing
/// fence after its last line. On a list item: the next item (an empty one leaves the list). None: GTK's own new line.
/// Shift+Enter is always a plain break (the caller doesn't ask).
pub fn newline(text: &str, caret: usize) -> Option<Change> {
    if let Some((_, last, closed)) = block_here(text, caret) {
        let mut change = Change {
            edits: vec![Edit::new(caret, caret, "\n")],
            select: Some((caret + 1, caret + 1)),
        };
        if !closed {
            let after = change.apply(text);
            let lines: Vec<&str> = after.split('\n').collect();
            let starts = line_starts(&lines);
            let line = (last + 1).min(lines.len() - 1);
            let end = starts[line] + chars(lines[line]);
            change.edits.push(Edit::new(end, end, "\n```"));
        }
        return Some(change);
    }
    continue_list(text, caret)
}

/// Enter on a list item: the next item, its number one more; on an empty item, its marker taken off
/// (ComposerMarkdown.continue_list). None when the caret isn't on one.
pub fn continue_list(text: &str, caret: usize) -> Option<Change> {
    let (_, start) = line_of(text, caret);
    let before: String = text.chars().skip(start).take(caret - start).collect();
    let m = item(&before)?;
    if m[3].trim().is_empty() {
        return Some(Change {
            edits: vec![Edit::new(start, caret, "")],
            select: Some((start, start)),
        });
    }
    let mut marker = m[2].to_owned();
    if marker.starts_with(|c: char| c.is_ascii_digit()) {
        let (n, end) = marker.split_at(marker.len() - 1);
        marker = format!("{}{end}", n.parse::<u64>().unwrap_or(0) + 1);
    }
    let insert = format!("\n{}{marker} ", &m[1]);
    let to = caret + chars(&insert);
    Some(Change {
        edits: vec![Edit::new(caret, caret, insert)],
        select: Some((to, to)),
    })
}

/// Tab (step 1) or Shift+Tab (-1) on the lines the selection's on: a list item in or out a level (a bullet two spaces,
/// a number its marker's width), a line inside a code block four spaces; fences and prose left as they are
/// (ComposerMarkdown.indent). None: no such line (Tab moves the focus).
pub fn indent(text: &str, from: usize, to: usize, step: i32) -> Option<Change> {
    let (from, to) = (from.min(to), from.max(to));
    let lines: Vec<&str> = text.split('\n').collect();
    let (first, _) = line_of(text, from);
    let (mut last, last_start) = line_of(text, to);
    if last > first && to == last_start {
        last -= 1; // (a selection ending at a line's start doesn't take that line)
    }
    let (caret_line, _) = line_of(text, to);
    let kinds = line_code(&lines, Some(caret_line));
    let starts = line_starts(&lines);
    let mut edits = Vec::new();
    let mut found = false;
    let mut shift = 0i64;
    for n in first..=last {
        let (code, fence) = kinds[n];
        if fence {
            continue;
        }
        let m = if code { None } else { list_item(lines[n]) };
        if !code && m.is_none() {
            continue;
        }
        found = true;
        let lead_bytes = lines[n].len() - lines[n].trim_start_matches([' ', '\t']).len();
        let lead = chars(&lines[n][..lead_bytes]);
        let unit = match &m {
            None => 4,
            Some(m) if "-*+•◦".contains(&m[2]) => 2,
            Some(m) => chars(&m[2]) + 1,
        };
        let width = expand_tabs(&lines[n][..lead_bytes]);
        let new = if step > 0 {
            width + unit
        } else {
            width.saturating_sub(unit)
        };
        if new == width {
            continue;
        }
        let at = (starts[n] as i64 + shift) as usize;
        edits.push(Edit::new(at, at + lead, " ".repeat(new)));
        shift += new as i64 - lead as i64;
    }
    if !found {
        return None;
    }
    let moved = Change {
        edits: edits.clone(),
        select: None,
    };
    let (anchor, caret) = (moved.map(from), moved.map(to));
    // (each bullet the new level's, in the same step)
    let mut change = Change {
        edits,
        select: Some((anchor, caret)),
    };
    let after = change.apply(text);
    change.edits.extend(make_bullets(&after));
    Some(change)
}

/// The list item the line `at` is in, with all under it, swapped with its sibling above (by -1) or below (1)
/// (composerview.swap_list_item): (the new lines, the first and past the last line replaced, where line `at` is now).
pub fn swap_list_item(
    lines: &[&str],
    at: usize,
    by: i32,
) -> Option<(Vec<String>, usize, usize, usize)> {
    static FENCE: OnceLock<Regex> = OnceLock::new();
    let fence = re(&FENCE, r"^\s*(```|~~~)");
    let fenced = lines[..=at].iter().filter(|l| fence.is_match(l)).count() % 2 == 1;
    let indent = |i: usize| expand_tabs(&list_item(lines[i]).unwrap()[1]);
    let goes_on = |i: usize| {
        lines[i].starts_with([' ', '\t'])
            && !lines[i].trim().is_empty()
            && list_item(lines[i]).is_none()
    };
    let past = |i: usize| {
        let mut end = i + 1;
        while end < lines.len()
            && (goes_on(end) || list_item(lines[end]).is_some() && indent(end) > indent(i))
        {
            end += 1;
        }
        end
    };
    let mut start = at as i64;
    while start >= 0 && goes_on(start as usize) {
        start -= 1;
    }
    if fenced || start < 0 || list_item(lines[start as usize]).is_none() {
        return None;
    }
    let start = start as usize;
    let end = past(start);
    let (one, two, three) = if by > 0 {
        if end >= lines.len() || list_item(lines[end]).is_none() || indent(end) != indent(start) {
            return None;
        }
        (start, end, past(end))
    } else {
        let mut above = start as i64 - 1;
        while above >= 0
            && (goes_on(above as usize)
                || list_item(lines[above as usize]).is_some()
                    && indent(above as usize) > indent(start))
        {
            above -= 1;
        }
        if above < 0
            || list_item(lines[above as usize]).is_none()
            || indent(above as usize) != indent(start)
        {
            return None;
        }
        (above as usize, start, end)
    };
    let mut first: Vec<String> = lines[one..two].iter().map(|s| (*s).to_owned()).collect();
    let mut second: Vec<String> = lines[two..three].iter().map(|s| (*s).to_owned()).collect();
    let (m1, m2) = (
        list_item(lines[one]).unwrap(),
        list_item(lines[two]).unwrap(),
    );
    let (n1, n2) = (m1[2].to_owned(), m2[2].to_owned());
    if n1.starts_with(|c: char| c.is_ascii_digit()) && n2.starts_with(|c: char| c.is_ascii_digit())
    {
        let (i1, i2) = (m1[1].len(), m2[1].len());
        first[0] = format!("{}{}{}", &first[0][..i1], n2, &first[0][i1 + n1.len()..]);
        second[0] = format!("{}{}{}", &second[0][..i2], n1, &second[0][i2 + n2.len()..]);
    }
    let moved = at - start + if by < 0 { one } else { one + second.len() };
    second.extend(first);
    Some((second, one, three, moved))
}

/// Alt and Up or Down: the list item the caret's in moved past its sibling that way (ComposerMarkdown.move_item).
/// None: not in an item (the key's GTK's); Some(None): in one with no sibling that way (the key's still this).
pub fn move_item(text: &str, caret: usize, by: i32) -> Option<Option<Change>> {
    let lines: Vec<&str> = text.split('\n').collect();
    let (line, line_start) = line_of(text, caret);
    let column = caret - line_start;
    let mut at = line as i64;
    while at >= 0
        && lines[at as usize].starts_with([' ', '\t'])
        && !lines[at as usize].trim().is_empty()
        && list_item(lines[at as usize]).is_none()
    {
        at -= 1;
    }
    if at < 0 || list_item(lines[at as usize]).is_none() {
        return None;
    }
    let Some((new, one, three, moved)) = swap_list_item(&lines, line, by) else {
        return Some(None);
    };
    let starts = line_starts(&lines);
    let start = starts[one];
    let end = if three < lines.len() {
        starts[three]
    } else {
        chars(text)
    };
    let mut insert = new.join("\n");
    if three < lines.len() {
        insert.push('\n');
    }
    let change = Change {
        edits: vec![Edit::new(start, end, insert)],
        select: None,
    };
    let after = change.apply(text);
    let after_lines: Vec<&str> = after.split('\n').collect();
    let caret = line_starts(&after_lines)[moved] + column.min(chars(after_lines[moved]));
    Some(Some(Change {
        select: Some((caret, caret)),
        ..change
    }))
}

/// A selection (a..b), and *, ` or / typed: what's selected made bold (**…**), code (`…`) or italic (*…*), each of
/// its lines on its own (a list's marker, a heading's #s, a quote's > left out), still selected; marked so already
/// (the marks just outside it): they're taken off (composerview.wrap_selection). None: another key, or nothing but
/// space selected.
pub fn wrap_selection(text: &str, a: usize, b: usize, ch: char) -> Option<Change> {
    static LEAD: OnceLock<Regex> = OnceLock::new();
    let lead = re(
        &LEAD,
        r"^[ \t]*(?:(?:[-*+•◦]|\d+[.)])[ \t]+(?:\[[ xX]\][ \t]+)?|#{1,6}[ \t]+|>[ \t]?)?",
    );
    let mark = match ch {
        '*' => "**",
        '`' => "`",
        '/' => "*",
        _ => return None,
    };
    let (a, b) = (a.min(b), a.max(b));
    if a == b {
        return None;
    }
    let full: Vec<char> = text.chars().collect();
    let n = mark.len();
    let first = mark.chars().next().unwrap();
    if !full[a..b].contains(&'\n') {
        let run = |i: i64, step: i64| {
            (0..8)
                .find(|k| {
                    let at = i + step * k;
                    at < 0 || at as usize >= full.len() || full[at as usize] != first
                })
                .unwrap_or(8)
        };
        let (left, right) = (run(a as i64 - 1, -1), run(b as i64, 1));
        let marked = match mark {
            "`" => left >= 1 && right >= 1,
            "**" => left >= 2 && right >= 2,
            _ => matches!(left, 1 | 3) && matches!(right, 1 | 3),
        };
        if marked {
            return Some(Change {
                edits: vec![Edit::new(b, b + n, ""), Edit::new(a - n, a, "")],
                select: Some((a - n, b - n)),
            });
        }
    }
    let mut pieces = Vec::new();
    let mut at = a;
    let selected: String = full[a..b].iter().collect();
    for line in selected.split('\n') {
        let (mut s, mut e) = (at, at + chars(line));
        at = e + 1;
        let line_start = full[..s]
            .iter()
            .rposition(|c| *c == '\n')
            .map_or(0, |i| i + 1);
        if s == line_start {
            let rest: String = full[s..].iter().collect();
            let lead_len = lead.find(&rest).map_or(0, |m| chars(&rest[..m.end()]));
            s = s.max(e.min(s + lead_len));
        }
        while s < e && full[s].is_whitespace() {
            s += 1;
        }
        while e > s && full[e - 1].is_whitespace() {
            e -= 1;
        }
        if s < e {
            pieces.push((s, e));
        }
    }
    if pieces.is_empty() {
        return None;
    }
    let mut edits = Vec::new();
    for (s, e) in pieces.iter().rev() {
        edits.push(Edit::new(*e, *e, mark));
        edits.push(Edit::new(*s, *s, mark));
    }
    let start = pieces[0].0 + n;
    let end = pieces.last().unwrap().1 + n * (2 * pieces.len() - 1);
    Some(Change {
        edits,
        select: Some((start, end)),
    })
}

/// Left or Right on what wrap_selection just formatted (a..b, still selected): the caret outside all the marks round
/// it, before the first or after the last (composerview.leave_wrapped).
pub fn leave_wrapped(text: &str, a: usize, b: usize, right: bool) -> usize {
    let full: Vec<char> = text.chars().collect();
    let (mut a, mut b) = (a.min(b), a.max(b));
    loop {
        let found = ["**", "`", "*"].into_iter().find(|m| {
            let n = m.len();
            a >= n
                && b + n <= full.len()
                && full[a - n..a].iter().collect::<String>() == *m
                && full[b..b + n].iter().collect::<String>() == *m
        });
        match found {
            Some(m) => {
                a -= m.len();
                b += m.len();
            }
            None => break,
        }
    }
    if right { b } else { a }
}

/// Backspace with the caret just after a quote's hidden "> ": the whole marker off, the line its text
/// (composerview.quote_keys).
pub fn quote_backspace(text: &str, caret: usize) -> Option<Change> {
    let (line, start) = line_of(text, caret);
    let n = quote_marker(text.split('\n').nth(line)?);
    if n == 0 || caret - start != n || in_code(text, start) {
        return None;
    }
    Some(Change {
        edits: vec![Edit::new(start, start + n, "")],
        select: Some((start, start)),
    })
}

/// Where the caret goes when it's moved into a quote's hidden marker (was: where it was before): after the marker, or
/// the line before's end if it stepped left from just after it. None: it isn't in one.
pub fn quote_caret(text: &str, caret: usize, was: Option<usize>) -> Option<usize> {
    let (line, start) = line_of(text, caret);
    let n = quote_marker(text.split('\n').nth(line)?);
    if n == 0 || caret - start >= n || in_code(text, start) {
        return None;
    }
    Some(if was == Some(start + n) && line > 0 {
        start - 1
    } else {
        start + n
    })
}

/// Where offset `at` in `old` is in `new`, the change between them the part neither's start nor end shares
/// (boxdraft.moved_offset).
pub fn moved_offset(old: &str, new: &str, at: usize) -> usize {
    let (old, new): (Vec<char>, Vec<char>) = (old.chars().collect(), new.chars().collect());
    let most = old.len().min(new.len());
    let mut start = 0;
    while start < most && old[start] == new[start] {
        start += 1;
    }
    let mut end = 0;
    while end < most - start && old[old.len() - 1 - end] == new[new.len() - 1 - end] {
        end += 1;
    }
    if at <= start {
        at
    } else if at >= old.len() - end {
        (at + new.len()).saturating_sub(old.len())
    } else {
        new.len() - end
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(text: &str, change: &Change) -> String {
        change.apply(text)
    }

    #[test]
    fn styles_symbols_hidden_off_the_caret_line() {
        let text = "# Title\n**bold** and *it*\n> quoted\n- item\n```\ncode\n```";
        let styled = style(text, 0);
        assert_eq!(
            styled.lines,
            [
                LineKind::Heading(1),
                LineKind::Plain,
                LineKind::Quote,
                LineKind::Item(0),
                LineKind::Fence,
                LineKind::Code,
                LineKind::Fence
            ]
        );
        assert!(styled.spans.contains(&Span {
            start: 0,
            end: 2,
            tag: Tag::Syntax
        }));
        assert!(styled.spans.contains(&Span {
            start: 8,
            end: 10,
            tag: Tag::Hidden
        }));
        assert!(
            styled
                .spans
                .iter()
                .any(|s| s.tag == Tag::Bold && s.start == 8 && s.end == 16)
        );
        assert!(styled.spans.iter().any(|s| s.tag == Tag::Italic));
        // (a quote's marker hidden on the caret's line too)
        let quote = style(text, 28);
        assert!(quote.spans.contains(&Span {
            start: 26,
            end: 28,
            tag: Tag::Hidden
        }));
        assert_eq!(styled.code_blocks, [(4, 6)]);
        assert_eq!(styled.quotes, [(2, 2)]);
    }

    #[test]
    fn bullets_made_and_sent_back() {
        let text = "- one\n  - two\n```\n- code\n```";
        let edits = make_bullets(text);
        let change = Change {
            edits,
            select: None,
        };
        let made = run(text, &change);
        assert_eq!(made, "• one\n  ◦ two\n```\n- code\n```");
        assert_eq!(to_markdown(&made), text);
    }

    #[test]
    fn enter_continues_lists_and_closes_fences() {
        let text = "• one";
        let c = newline(text, 5).unwrap();
        assert_eq!(run(text, &c), "• one\n• ");
        assert_eq!(c.select, Some((8, 8)));
        let text = "1. a";
        assert_eq!(run(text, &newline(text, 4).unwrap()), "1. a\n2. ");
        let text = "• ";
        assert_eq!(run(text, &newline(text, 2).unwrap()), "");
        let text = "```\nx";
        let c = newline(text, 5).unwrap();
        assert_eq!(run(text, &c), "```\nx\n\n```");
        assert!(newline("plain", 5).is_none());
    }

    #[test]
    fn tab_indents_items_and_code() {
        let text = "• one";
        let c = indent(text, 3, 3, 1).unwrap();
        assert_eq!(run(text, &c), "  ◦ one");
        assert_eq!(c.select, Some((5, 5)));
        let back = indent("  ◦ one", 5, 5, -1).unwrap();
        assert_eq!(run("  ◦ one", &back), "• one");
        let code = "```\nx\n```";
        assert_eq!(
            run(code, &indent(code, 4, 4, 1).unwrap()),
            "```\n    x\n```"
        );
        assert!(indent("prose", 2, 2, 1).is_none());
    }

    #[test]
    fn alt_arrows_swap_items() {
        let text = "1. a\n2. b";
        let c = move_item(text, 6, -1).unwrap().unwrap();
        assert_eq!(run(text, &c), "1. b\n2. a");
        assert_eq!(c.select, Some((1, 1)));
        assert_eq!(move_item(text, 1, -1), Some(None));
        assert_eq!(move_item("prose", 1, 1), None);
    }

    #[test]
    fn wraps_and_unwraps_selections() {
        let text = "say hi";
        let c = wrap_selection(text, 4, 6, '*').unwrap();
        let bold = run(text, &c);
        assert_eq!(bold, "say **hi**");
        assert_eq!(c.select, Some((6, 8)));
        let undo = wrap_selection(&bold, 6, 8, '*').unwrap();
        assert_eq!(run(&bold, &undo), text);
        let lines = "- a\n- b";
        assert_eq!(
            run(lines, &wrap_selection(lines, 0, 7, '`').unwrap()),
            "- `a`\n- `b`"
        );
        assert_eq!(leave_wrapped("say **hi**", 6, 8, true), 10);
        assert!(wrap_selection(text, 4, 6, 'x').is_none());
    }

    #[test]
    fn quote_keys() {
        let text = "a\n> q";
        assert_eq!(run(text, &quote_backspace(text, 4).unwrap()), "a\nq");
        assert_eq!(quote_caret(text, 2, None), Some(4));
        assert_eq!(quote_caret(text, 3, Some(4)), Some(1));
    }

    #[test]
    fn code_is_found() {
        assert!(in_code("```\nsrc/app", 9));
        assert!(in_code("run `ls /", 9));
        assert!(!in_code("say /", 5));
    }

    #[test]
    fn offsets_move_with_the_text() {
        assert_eq!(moved_offset("abc", "aXbc", 3), 4);
        assert_eq!(moved_offset("abc", "abc!", 1), 1);
    }
}
