//! A page of notes drawn as it reads (diaryeditor._highlight): what each stretch of its text looks like, in
//! characters from the start, for either frontend to draw. Headings, lists (a bullet or a box drawn where its - or
//! [ ] is), quotes, rules, code, **bold**, *italic*, ~~struck~~, ==marked==, `code`, [links](url), [[pages]] and
//! @names. The markup shows only on the lines the caret (or the selection) is on (Settings → Markup visibility: or
//! never, or always but a link's); a bullet is drawn on every line, so an item never shifts.

use std::sync::LazyLock;

use regex::Regex;

use super::pages::{LINK_RE, LIST_ITEM_RE, MD_LINK_RE, URL_RE};

/// How a stretch of text looks.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Look {
    /// A heading, 1 to 6.
    Heading(u8),
    /// The line after a heading: that heading's space below, as space above it.
    AfterHeading(u8),
    /// Markup shown, grey (the caret's line).
    Mark,
    /// Markup away from the caret's line; a link's [[ ]] always.
    Hidden,
    Bold,
    Italic,
    Strike,
    Highlight,
    /// `code`.
    Verbatim,
    /// A ``` block's line.
    Pre,
    /// A quote's line.
    Quote,
    /// A link: [[a page]] with something on it, [text](url), an address.
    Link,
    /// A link to a page with nothing on it yet.
    NewLink,
    /// Kept, its place too, but drawn over (a bullet's -, a box's [ ], a rule).
    Drawn,
    /// A numbered item's number.
    Number,
    /// An @name.
    Ref,
    /// A list item's paragraph: its first line from (its marker's left, in px), wrapped lines from (its text's).
    Hung(u32, u32),
    /// An item's text going on, on a line of its own: this far in.
    Hang(u32),
    /// The space after a marker, spaced out by this many px so the text starts at its column.
    Spaced(u32),
}

/// What's drawn over the text: a bullet (solid, or hollow a level in), a box, ticked or not, or a rule.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Drawn {
    Bullet,
    Hollow,
    Box,
    Done,
    Rule,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Drawing {
    /// (from, to, look) in characters, in order applied.
    pub looks: Vec<(usize, usize, Look)>,
    /// (offset, what's drawn there).
    pub marks: Vec<(usize, Drawn)>,
    /// Each code block's (first line, last line).
    pub blocks: Vec<(usize, usize)>,
    /// Each run of quoted lines' (first, last).
    pub quotes: Vec<(usize, usize)>,
}

/// Settings → Markup visibility.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Markup {
    /// On the caret's lines.
    Line,
    None,
    /// All but a link's.
    All,
}

impl Markup {
    pub fn from_key(key: &str) -> Self {
        match key {
            "none" => Self::None,
            "all" => Self::All,
            _ => Self::Line,
        }
    }
}

/// How the text's laid out, in px: what a list item's margins come from.
#[derive(Clone, Copy)]
pub struct Metrics<'a> {
    /// The page's text this far in.
    pub margin: u32,
    /// A list marker's column: two characters wide ("00" in the text's font).
    pub marker_col: u32,
    /// What a marker ("- ", "1. ", "[ ] ") is wide, as written.
    pub width_of: &'a dyn Fn(&str) -> u32,
}

pub const MARGIN: u32 = 22;
pub const LIST_PAD: u32 = 6;
pub const INDENT: u32 = 18;
pub const MARKER_GAP: u32 = 6;
/// A heading's space (above, below) at an 11px text: scaled with the text.
pub const HEADING_SPACE: [(u32, u32); 6] = [(20, 6), (18, 6), (16, 4), (14, 4), (12, 4), (12, 4)];
/// A heading's (weight, scale).
pub const HEADING_LOOK: [(u16, f64); 6] = [
    (800, 1.4),
    (700, 1.22),
    (600, 1.1),
    (500, 1.0),
    (500, 0.9),
    (500, 0.85),
];
/// The deeper headings grey: this much of the text's colour.
pub fn heading_ink(level: u8) -> f64 {
    match level {
        3 => 0.82,
        4 | 5 => 0.7,
        6 => 0.6,
        _ => 1.0,
    }
}
/// A list's bullets and numbers: the text's colour this faded.
pub const MARKER_ALPHA: f64 = 0.7;

static INLINE: LazyLock<Vec<(Regex, Look, usize)>> = LazyLock::new(|| {
    // (Rust's regex has no look-around: the edges are checked by hand, inline_ok)
    vec![
        (Regex::new(r"`([^`\n]+)`").unwrap(), Look::Verbatim, 1),
        (
            Regex::new(r"\*\*(\S(?:.*?\S)?)\*\*").unwrap(),
            Look::Bold,
            2,
        ),
        (Regex::new(r"__(\S(?:.*?\S)?)__").unwrap(), Look::Bold, 2),
        (
            Regex::new(r"\*([^\s*](?:.*?[^\s*])?)\*").unwrap(),
            Look::Italic,
            1,
        ),
        (
            Regex::new(r"_([^\s_](?:.*?[^\s_])?)_").unwrap(),
            Look::Italic,
            1,
        ),
        (Regex::new(r"~~(\S(?:.*?\S)?)~~").unwrap(), Look::Strike, 2),
        (
            Regex::new(r"==(\S(?:.*?\S)?)==").unwrap(),
            Look::Highlight,
            2,
        ),
    ]
});
static REF_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"@(?:\{([^}\n]+)\}|([\w][\w.\-/]*[\w]|[\w]))").unwrap());
/// The @name at byte at of text, if one's there (@name, @{a name}): its name, without the @ or the braces (what a
/// name's card is found by: recordhosts.hover_ref).
pub fn ref_at(text: &str, at: usize) -> Option<String> {
    REF_RE.captures_iter(text).find_map(|c| {
        let whole = c.get(0)?;
        (whole.start() <= at && at < whole.end()).then(|| c.get(1).or_else(|| c.get(2)).map(|m| m.as_str().to_owned()))?
    })
}

static QUOTE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(?:>\s?)+").unwrap());
static RULE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(-{3,}|\*{3,}|_{3,})\s*$").unwrap());
static HEAD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^(#{1,6})(\s+)").unwrap());

/// The edges Python's look-arounds ask of an inline span: _x_ and __x__ not inside a word, *x* not next to a word
/// or another *.
fn inline_ok(line: &str, look: Look, side: usize, from: usize, to: usize) -> bool {
    let before = line[..from].chars().next_back();
    let after = line[to..].chars().next();
    let wordy = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let marker = line[from..].chars().next().unwrap_or(' ');
    match (look, side, marker) {
        (Look::Bold, 2, '_') => !wordy(before) && !wordy(after),
        (Look::Italic, 1, '*') => {
            !wordy(before) && before != Some('*') && !wordy(after) && after != Some('*')
        }
        (Look::Italic, 1, '_') => !wordy(before) && !wordy(after),
        _ => true,
    }
}

/// Each code fence's (first line, last line, closed); one being typed runs to the end.
pub fn fence_spans(lines: &[&str]) -> Vec<(usize, usize, bool)> {
    let mut out = Vec::new();
    let mut open: Option<(usize, char, usize)> = None;
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let c = t.chars().next().unwrap_or(' ');
        let len = t.chars().take_while(|x| *x == c).count();
        let is_fence = (c == '`' || c == '~') && len >= 3;
        match open {
            Some((first, mark, need))
                if is_fence && c == mark && len >= need && t[len..].trim().is_empty() =>
            {
                out.push((first, n, true));
                open = None;
            }
            None if is_fence => open = Some((n, c, len)),
            _ => {}
        }
    }
    if let Some((first, _, _)) = open {
        out.push((first, lines.len().saturating_sub(1), false));
    }
    out
}

/// A page drawn: caret_lines, the lines the caret and selection are on (first, last); has_words(page name), whether
/// the page a [[link]] goes to has anything on it; target(link), the page it goes to.
pub fn draw(
    text: &str,
    caret_lines: (usize, usize),
    markup: Markup,
    metrics: &Metrics<'_>,
    has_words: &dyn Fn(&str) -> bool,
) -> Drawing {
    let mut d = Drawing::default();
    // (byte offsets → characters, as both frontends' texts count them)
    let chars: Vec<usize> = {
        let mut v = vec![0; text.len() + 1];
        let mut n = 0;
        for (i, c) in text.char_indices() {
            for b in 0..c.len_utf8() {
                v[i + b] = n;
            }
            n += 1;
        }
        v[text.len()] = n;
        v
    };
    let c = |b: usize| chars[b];
    let mut taken: Vec<(usize, usize)> = Vec::new();
    let free = |taken: &Vec<(usize, usize)>, a: usize, b: usize| {
        taken.iter().all(|(x, y)| b <= *x || a >= *y)
    };
    macro_rules! look {
        ($a:expr, $b:expr, $l:expr) => {{
            let (a, b) = ($a, $b);
            if b > a {
                d.looks.push((c(a), c(b), $l));
            }
        }};
    }
    for m in LINK_RE.captures_iter(text) {
        let whole = m.get(0).unwrap();
        let name = m
            .get(2)
            .filter(|l| !l.as_str().trim().is_empty())
            .unwrap_or(m.get(1).unwrap());
        look!(whole.start(), name.start(), Look::Hidden);
        look!(name.end(), whole.end(), Look::Hidden);
        taken.push((whole.start(), whole.end()));
        let target = m[1].trim();
        if let Some(_name) = target.strip_prefix('@') {
            look!(name.start(), name.end(), Look::Ref);
            continue;
        }
        look!(
            name.start(),
            name.end(),
            if has_words(target) {
                Look::Link
            } else {
                Look::NewLink
            }
        );
    }
    for m in REF_RE.find_iter(text) {
        let before = text[..m.start()].chars().next_back();
        if before.is_some_and(|b| b.is_alphanumeric() || b == '@')
            || !free(&taken, m.start(), m.end())
        {
            continue;
        }
        look!(m.start(), m.end(), Look::Ref);
        taken.push((m.start(), m.end()));
    }
    let lines: Vec<&str> = text.split('\n').collect();
    let spans = fence_spans(&lines);
    d.blocks = spans.iter().map(|(a, b, _)| (*a, *b)).collect();
    let in_block = |n: usize| spans.iter().any(|(a, b, _)| (*a..=*b).contains(&n));
    let is_fence = |n: usize| {
        spans
            .iter()
            .any(|(a, b, closed)| *a == n || (*closed && *b == n))
    };
    let (mut pos, mut item, mut below): (usize, Option<u32>, Option<u8>) = (0, None, None);
    for (n, line) in lines.iter().enumerate() {
        let (a, b) = (pos, pos + line.len());
        pos = b + 1;
        let after = below.take();
        if let Some(level) = after
            && !HEAD_RE.is_match(line)
        {
            look!(a, (b + 1).min(text.len()), Look::AfterHeading(level));
        }
        let here = match markup {
            Markup::Line => (caret_lines.0..=caret_lines.1).contains(&n),
            Markup::All => true,
            Markup::None => false,
        };
        let hide = if here { Look::Mark } else { Look::Hidden };
        let hide_link = if markup == Markup::All {
            Look::Hidden
        } else {
            hide
        };
        if in_block(n) {
            look!(a, (b + 1).min(text.len()), Look::Pre);
            if is_fence(n) {
                look!(a, b, hide);
            }
            continue;
        }
        let mut body = 0;
        if !LIST_ITEM_RE.is_match(line) && !line.starts_with(' ') {
            item = None;
        }
        if let Some(m) = HEAD_RE.captures(line) {
            let level = m[1].len() as u8;
            look!(a, b, Look::Heading(level));
            below = Some(level);
            let end = m.get(0).unwrap().end();
            look!(a, a + end, hide);
            body = end;
        } else if let Some(m) = LIST_ITEM_RE.captures(line) {
            let indent = m.get(1).unwrap();
            let level = indent.as_str().replace('\t', "    ").len() as u32 / 2;
            let base = metrics.margin + LIST_PAD + INDENT * level.min(8);
            look!(a, a + indent.end(), Look::Hidden);
            let (mk, sp) = (m.get(2).unwrap(), m.get(3).unwrap());
            let col = metrics.marker_col + MARKER_GAP;
            let width = (metrics.width_of)(&line[mk.start()..sp.end()]);
            if col > width {
                let last = sp.start() + 1 == line.len();
                look!(
                    a + sp.start(),
                    a + sp.start() + 1,
                    Look::Spaced((col - width) * if last { 2 } else { 1 })
                );
            }
            let boxed = m.get(4);
            let text_at = base
                + col.max(width)
                + boxed.map_or(0, |_| {
                    (metrics.width_of)(&line[sp.end()..m.get(0).unwrap().end()])
                });
            item = Some(text_at);
            look!(a, (b + 1).min(text.len()), Look::Hung(base, text_at));
            if "-*+".contains(mk.as_str()) {
                look!(a + mk.start(), a + mk.end(), Look::Drawn);
                d.marks.push((
                    c(a + mk.start()),
                    if level % 2 == 1 {
                        Drawn::Hollow
                    } else {
                        Drawn::Bullet
                    },
                ));
            } else {
                look!(a + mk.start(), a + mk.end(), Look::Number);
            }
            if let Some(bx) = boxed {
                look!(a + bx.start() - 1, a + bx.end() + 1, Look::Drawn);
                d.marks.push((
                    c(a + bx.start() - 1),
                    if bx.as_str() == " " {
                        Drawn::Box
                    } else {
                        Drawn::Done
                    },
                ));
            }
            body = m.get(0).unwrap().end();
        } else if let (Some(at), Some(m)) = (item, Regex::new(r"^ +").unwrap().find(line)) {
            look!(a, (b + 1).min(text.len()), Look::Hang(at));
            look!(a, a + m.end(), Look::Hidden);
            body = m.end();
        } else if let Some(m) = QUOTE_RE.find(line) {
            look!(a, (b + 1).min(text.len()), Look::Quote);
            look!(a, a + m.end(), Look::Hidden);
            match d.quotes.last_mut() {
                Some((_, last)) if *last + 1 == n => *last = n,
                _ => d.quotes.push((n, n)),
            }
            body = m.end();
        } else if RULE_RE.is_match(line) {
            if here {
                look!(a, b, Look::Mark);
            } else {
                look!(a, b, Look::Drawn);
                d.marks.push((c(a), Drawn::Rule));
            }
            continue;
        }
        for m in MD_LINK_RE.captures_iter(&line[body..]) {
            let whole = m.get(0).unwrap();
            let (x, y) = (a + body + whole.start(), a + body + whole.end());
            if line[..body + whole.start()].ends_with('!') || !free(&taken, x, y) {
                continue;
            }
            taken.push((x, y));
            let label = m.get(1).unwrap().as_str().len();
            look!(x, x + 1, hide_link);
            look!(x + 1, x + 1 + label, Look::Link);
            look!(x + 1 + label, y, hide_link);
        }
        for m in URL_RE.find_iter(&line[body..]) {
            let (x, y) = (a + body + m.start(), a + body + m.end());
            if free(&taken, x, y) {
                taken.push((x, y));
                look!(x, y, Look::Link);
            }
        }
        for (rx, l, side) in INLINE.iter() {
            let mut from = body;
            while let Some(m) = rx.find_at(line, from) {
                let (x, y) = (a + m.start(), a + m.end());
                if inline_ok(line, *l, *side, m.start(), m.end()) && free(&taken, x, y) {
                    taken.push((x, y));
                    look!(x + side, y - side, *l);
                    look!(x, x + side, hide);
                    look!(y - side, y, hide);
                    from = m.end();
                } else {
                    from = m.start() + line[m.start()..].chars().next().map_or(1, char::len_utf8);
                }
                if from >= line.len() {
                    break;
                }
            }
        }
    }
    d
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_name_under_the_pointer_is_found() {
        let text = "see @Waves and @{a long name} here";
        assert_eq!(ref_at(text, 6).as_deref(), Some("Waves"));
        assert_eq!(ref_at(text, 18).as_deref(), Some("a long name"));
        assert_eq!(ref_at(text, 1), None);
    }

    use super::*;

    fn metrics() -> Metrics<'static> {
        Metrics {
            margin: MARGIN,
            marker_col: 16,
            width_of: &|s: &str| s.chars().count() as u32 * 8,
        }
    }

    fn looks(d: &Drawing, look: Look) -> Vec<(usize, usize)> {
        d.looks
            .iter()
            .filter(|(_, _, l)| *l == look)
            .map(|(a, b, _)| (*a, *b))
            .collect()
    }

    #[test]
    fn markup_only_on_the_caret_line() {
        let text = "# Title\n- **function**: a recipe\nsee [[Ideas]]";
        let d = draw(text, (1, 1), Markup::Line, &metrics(), &|_| false);
        assert_eq!(looks(&d, Look::Heading(1)), [(0, 7)]);
        assert!(looks(&d, Look::Hidden).contains(&(0, 2))); // (the #, off the caret's line)
        assert_eq!(looks(&d, Look::Bold), [(12, 20)]);
        assert!(looks(&d, Look::Mark).contains(&(10, 12))); // (**, on it)
        assert_eq!(d.marks, [(8, Drawn::Bullet)]);
        assert_eq!(looks(&d, Look::NewLink), [(39, 44)]);
        assert_eq!(looks(&d, Look::AfterHeading(1)), [(8, 33)]);
    }

    #[test]
    fn blocks_quotes_rules() {
        let text = "```\n# not\n```\n> said\n> more\n---\n  - in\n";
        let d = draw(text, (99, 99), Markup::Line, &metrics(), &|_| true);
        assert_eq!(d.blocks, [(0, 2)]);
        assert!(looks(&d, Look::Heading(1)).is_empty());
        assert_eq!(d.quotes, [(3, 4)]);
        assert!(d.marks.contains(&(28, Drawn::Rule)));
        assert!(d.marks.contains(&(34, Drawn::Hollow)));
    }

    #[test]
    fn italics_keep_to_words() {
        let d = draw(
            "snake_case_name and *it*",
            (9, 9),
            Markup::None,
            &metrics(),
            &|_| true,
        );
        assert_eq!(looks(&d, Look::Italic), [(21, 23)]);
    }
}
