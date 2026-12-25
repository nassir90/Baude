//! A page of Markdown as Record's page editor shows it, for every page editor of the Rust
//! apps (a Bot's Memory and docs now, Record's pages later): what's accepted of the page and the changes an agent
//! made since, each a tracked change to accept or reject (merge), and how each line
//! reads as it's drawn (_highlight: headings, lists, quotes, code, **bold**, links, the markup shown only on the
//! caret's line).

use std::ops::Range;

use fancy_regex::Regex;
use similar::{Algorithm, DiffOp, capture_diff_slices};

use crate::record::pages::URL_RE;

/// The page Record calls its first, a Bot's memory.
pub const HOME: &str = "Home";

/// A change an agent made to a page since what's accepted of it (seen), as Record's proposals are: old, whole lines
/// of seen starting at start (bytes), made new.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Proposal {
    pub id: u64,
    pub old: String,
    pub new: String,
    pub start: usize,
}

impl Proposal {
    /// Lines put in after its passage (its new its old, whole lines, with more after): only what it puts in is green,
    /// and its passage isn't struck through: it stays (DiaryEditor.adds).
    pub fn adds(&self) -> bool {
        !self.old.is_empty()
            && self.new.len() > self.old.len()
            && self.new.starts_with(&self.old)
            // (a page's last line has no break of its own to put them after)
            && (self.old.ends_with('\n') || self.new[self.old.len()..].starts_with('\n'))
    }

    /// What it puts in before its passage and after it, where the passage stays, whole lines each; None: it changes it.
    fn around(&self) -> Option<(&str, &str)> {
        // (its passage gone: all it is is put in there)
        if self.old.is_empty() || self.new == self.old || self.adds() {
            return Some(("", &self.new[self.old.len()..]));
        }
        let before = self.new.strip_suffix(self.old.as_str())?;
        before.ends_with('\n').then_some((before, ""))
    }

    /// What's shown green: only what's put in, for one that adds; else all of its new.
    pub fn green(&self) -> &str {
        if self.adds() {
            let put = &self.new[self.old.len()..];
            if self.old.ends_with('\n') { put } else { &put[1..] }
        } else {
            &self.new
        }
    }
}

/// text's lines, each with its newline.
pub fn lines(text: &str) -> Vec<&str> {
    text.split_inclusive('\n').collect()
}

/// A diff's runs that aren't equal, as difflib's opcodes: (old lines, new lines), a delete and an insert side by side
/// as one replace.
fn hunks(a: &[&str], b: &[&str]) -> Vec<(Range<usize>, Range<usize>)> {
    let mut out: Vec<(Range<usize>, Range<usize>)> = Vec::new();
    for op in capture_diff_slices(Algorithm::Myers, a, b) {
        let (old, new) = match op {
            DiffOp::Equal { .. } => continue,
            DiffOp::Delete {
                old_index,
                old_len,
                new_index,
            } => (old_index..old_index + old_len, new_index..new_index),
            DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => (old_index..old_index, new_index..new_index + new_len),
            DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => (
                old_index..old_index + old_len,
                new_index..new_index + new_len,
            ),
        };
        match out.last_mut() {
            Some(last) if last.0.end == old.start && last.1.end == new.start => {
                last.0.end = old.end;
                last.1.end = new.end;
            }
            _ => out.push((old, new)),
        }
    }
    out
}

/// What makes now next: ranges of now and what's put there, in order, each no more of a line than differs, so a caret,
/// or what's typed, elsewhere in the page isn't in one.
pub fn edits(now: &str, next: &str) -> Vec<(Range<usize>, String)> {
    let (a, b) = (lines(now), lines(next));
    let bytes = |lines: &[&str]| lines.iter().map(|l| l.len()).sum::<usize>();
    let mut out = Vec::new();
    let mut add = |old: Range<usize>, new: Range<usize>| {
        let (was, put) = (a[old.clone()].concat(), b[new].concat());
        if was != put {
            let from = bytes(&a[..old.start]);
            let (range, put) = difference(&was, &put);
            out.push((from + range.start..from + range.end, put.to_owned()));
        }
    };
    for (old, new) in hunks(&a, &b) {
        if old.len() == new.len() {
            old.zip(new).for_each(|(o, n)| add(o..o + 1, n..n + 1));
        } else {
            add(old, new);
        }
    }
    out
}

/// The stretch of now that isn't in next, and what next has there.
fn difference<'a>(now: &str, next: &'a str) -> (Range<usize>, &'a str) {
    let head = now.chars().zip(next.chars()).take_while(|(a, b)| a == b).map(|(c, _)| c.len_utf8()).sum::<usize>();
    let tail = now[head..].chars().rev().zip(next[head..].chars().rev()).take_while(|(a, b)| a == b);
    let tail = tail.map(|(c, _)| c.len_utf8()).sum::<usize>();
    (head..now.len() - tail, &next[head..next.len() - tail])
}

/// The agent's changes to a page, seen -> now, as Record's proposals: lines put in go with the line
/// before them, as it is (the line after, at the top), so they're shown where they go; lines changed one for one are a
/// change each, each with its own Accept and Reject.
pub fn changes(seen: &str, now: &str) -> Vec<Proposal> {
    let (a, b) = (lines(seen), lines(now));
    let mut starts = vec![0];
    for line in &a {
        starts.push(starts.last().unwrap() + line.len());
    }
    let mut out: Vec<Proposal> = Vec::new();
    let mut add = |at: usize, old: String, new: String| {
        let id = out.len() as u64 + 1;
        out.push(Proposal {
            id,
            old,
            new,
            start: starts[at],
        });
    };
    let ops = hunks(&a, &b);
    let mut lead = String::new();
    for (n, (old, new)) in ops.iter().enumerate() {
        let put: String = b[new.clone()].concat();
        let (i1, i2) = (old.start, old.end);
        if old.is_empty() && i1 > 0 {
            let before = a[i1 - 1];
            let new = if i1 == 1 {
                format!("{lead}{before}{put}")
            } else {
                format!("{before}{put}")
            };
            add(i1 - 1, before.to_owned(), new);
            lead.clear();
        } else if old.is_empty() && a.is_empty() {
            add(0, String::new(), put);
        } else if old.is_empty() {
            // (at the top: with the first line, or the next's lines put in after it, if there are)
            if ops
                .get(n + 1)
                .is_some_and(|next| next.0.is_empty() && next.0.start == 1)
            {
                lead = put;
            } else {
                add(0, a[0].to_owned(), format!("{put}{}", a[0]));
            }
        } else if new.len() == i2 - i1 {
            for k in 0..i2 - i1 {
                if a[i1 + k] != b[new.start + k] {
                    add(i1 + k, a[i1 + k].to_owned(), b[new.start + k].to_owned());
                }
            }
        } else {
            add(i1, a[i1..i2].concat(), put);
        }
    }
    out
}

/// ours and theirs, each base with changes of its own, in one: both's changes made (one both made, once), by base's
/// lines; or None if they change the same lines, or put lines in at one place, differently.
pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    both(base, ours, theirs, false)
}

/// first and second, each base with changes of its own, in one; where they're about the same lines, first's.
pub fn merge_over(base: &str, first: &str, second: &str) -> String {
    both(base, first, second, true).unwrap_or_else(|| first.to_owned())
}

fn both(base: &str, first: &str, second: &str, over: bool) -> Option<String> {
    // (a last line with no break is the same line with one, once there are others after it)
    if !base.is_empty() && !base.ends_with('\n') {
        let whole = |t: &str| if t.is_empty() || t.ends_with('\n') { t.to_owned() } else { format!("{t}\n") };
        let mut out = both(&whole(base), &whole(first), &whole(second), over)?;
        if !first.ends_with('\n') && !second.ends_with('\n') && out.ends_with('\n') {
            out.pop();
        }
        return Some(out);
    }
    type Hunk = (usize, usize, Vec<String>);
    let a = lines(base);
    let of = |other: &str| -> Vec<Hunk> {
        let b = lines(other);
        let put = |new: Range<usize>| b[new].iter().map(|l| l.to_string()).collect();
        hunks(&a, &b).into_iter().map(|(old, new)| (old.start, old.end, put(new))).collect()
    };
    // (the same lines, or lines put in at one place)
    let clash = |x: &Hunk, y: &Hunk| {
        let (x, y) = if (x.0, x.1) <= (y.0, y.1) { (x, y) } else { (y, x) };
        y.0 < x.1 || (x.0 == x.1 && x.1 == y.0 && y.0 == y.1)
    };
    let mut made = of(first);
    for hunk in of(second) {
        if made.contains(&hunk) {
            continue;
        }
        if made.iter().any(|m| clash(m, &hunk)) {
            if over {
                continue;
            }
            return None;
        }
        made.push(hunk);
    }
    made.sort();
    let mut all: Vec<&str> = Vec::new();
    let mut at = 0;
    for (i1, i2, put) in &made {
        all.extend(&a[at..*i1]);
        all.extend(put.iter().map(String::as_str));
        at = *i2;
    }
    all.extend(&a[at..]);
    // (a last line with no break of its own, and lines put after it by the other: still lines of their own)
    let mut out = String::new();
    for line in all {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(line);
    }
    Some(out)
}

/// Where a change goes in a page's text: its old there once, or the one nearest near;
/// with its spaces either side left out, if it's there so and not as given. An empty old: the page's end. (offset, the
/// text it replaces there).
pub fn place_change(text: &str, old: &str, near: Option<usize>) -> Option<(usize, String)> {
    if old.is_empty() {
        return Some((text.len(), String::new()));
    }
    let mut wants = vec![old];
    if old.trim() != old {
        wants.push(old.trim());
    }
    for want in wants {
        if want.is_empty() {
            continue;
        }
        let at: Vec<usize> = text.match_indices(want).map(|(i, _)| i).collect();
        if at.len() == 1 || (!at.is_empty() && near.is_some()) {
            let pick = match near {
                Some(near) => *at.iter().min_by_key(|i| i.abs_diff(near)).unwrap(),
                None => at[0],
            };
            return Some((pick, want.to_owned()));
        }
        if at.len() > 1 {
            return None;
        }
    }
    None
}

/// A page under review: what's accepted of it (kept) and the agent's changes to it still waiting, each where it is in
/// kept (its start kept up as kept's written in). What it's to be on its host is written().
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Tracked {
    pub kept: String,
    pub proposals: Vec<Proposal>,
}

impl Tracked {
    /// seen accepted, now what the agent's made it: its changes since, waiting.
    pub fn new(seen: &str, now: &str) -> Self {
        Self {
            kept: seen.to_owned(),
            proposals: changes(seen, now),
        }
    }

    /// Where each change's passage is in kept now (None: not there as it was any more), by index.
    pub fn placed(&self, index: usize) -> Option<usize> {
        let p = self.proposals.get(index)?;
        // (its passage taken out by a person's edit, or a page with nothing in it: where it was)
        if p.old.is_empty() {
            return Some(p.start.min(self.kept.len())).filter(|at| self.kept.is_char_boundary(*at));
        }
        if self.kept.get(p.start..p.start + p.old.len()) == Some(p.old.as_str()) {
            return Some(p.start);
        }
        place_change(&self.kept, &p.old, Some(p.start))
            .filter(|(_, found)| *found == p.old)
            .map(|(at, _)| at)
    }

    /// The page as it's to be on its host (BotMemory.written): what's accepted, with what's still waiting put in, so a
    /// change not decided yet isn't lost.
    pub fn written(&self) -> String {
        let mut placed: Vec<(usize, usize)> =
            (0..self.proposals.len()).filter_map(|i| Some((self.placed(i)?, i))).collect();
        // (from the end; of two at one place, the later first, so the earlier goes before it)
        placed.sort_by_key(|p| std::cmp::Reverse(*p));
        let mut text = self.kept.clone();
        for (at, i) in placed {
            let p = &self.proposals[i];
            text = put_in(&text, at, p);
        }
        text
    }

    /// The change at index accepted (made part of what's kept) or rejected (dropped).
    pub fn decide(&mut self, index: usize, accept: bool) {
        if index >= self.proposals.len() {
            return;
        }
        let at = self.placed(index);
        let p = self.proposals.remove(index);
        if accept && let Some(at) = at {
            let next = put_in(&self.kept, at, &p);
            // (those after it move with it; one before it at the same place doesn't)
            let grown = next.len() as isize - self.kept.len() as isize;
            self.kept = next;
            for later in self.proposals[index..].iter_mut().filter(|later| later.start >= at) {
                later.start = (later.start as isize + grown).max(0) as usize;
            }
        }
    }

    /// Every change accepted or rejected.
    pub fn decide_all(&mut self, accept: bool) {
        while !self.proposals.is_empty() {
            self.decide(self.proposals.len() - 1, accept);
        }
    }

    /// range of kept written over with text, by a person: rewrite's.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let mut new = self.kept.clone();
        new.replace_range(range, text);
        self.rewrite(&new);
    }

    /// kept made new by a person, told by its lines: each stretch of them that differs, an edit of its own. No change
    /// waiting is lost to one, and no line of the person's to a change that wasn't about it.
    pub fn rewrite(&mut self, new: &str) {
        let old = std::mem::take(&mut self.kept);
        let (a, b) = (lines(&old), lines(new));
        let mut starts = vec![0];
        for line in &a {
            starts.push(starts.last().unwrap() + line.len());
        }
        self.kept = old.clone();
        // (from the end, so each one's place is as it was found)
        for (was, now) in hunks(&a, &b).into_iter().rev() {
            if was.len() == now.len() {
                for (w, n) in was.zip(now).rev().filter(|(w, n)| a[*w] != b[*n]) {
                    self.edit(starts[w]..starts[w + 1], b[n]);
                }
            } else {
                self.edit(starts[was.start]..starts[was.end], &b[now].concat());
            }
        }
        debug_assert_eq!(self.kept, new);
    }

    /// Whole lines of kept made others. A change after them moves with them. One about a line in them is about what's
    /// left of its own: written in there, it waits on that line as it is now (what it puts round it still put round it,
    /// what it'd make of it still that); its lines gone, what it puts in still is, there.
    fn edit(&mut self, range: Range<usize>, text: &str) {
        let grown = text.len() as isize - range.len() as isize;
        let moved = |at: usize| (at as isize + grown).max(0) as usize;
        let after = range.start + text.len();
        let kept = &self.kept;
        self.proposals.retain_mut(|p| {
            let (from, to) = (p.start, p.start + p.old.len());
            if range.end <= from {
                p.start = moved(from);
                return true;
            }
            if range.start >= to {
                return true;
            }
            if p.old.is_empty() || kept.get(from..to) != Some(p.old.as_str()) {
                p.start = after;
                return true;
            }
            let around = p.around().map(|(before, after)| (before.to_owned(), after.to_owned()));
            let left = if from <= range.start && range.end <= to {
                format!("{}{text}{}", &kept[from..range.start], &kept[range.end..to])
            } else if range.start <= from {
                p.start = after;
                kept[range.end.min(to)..to].to_owned()
            } else {
                kept[from..range.start].to_owned()
            };
            if let Some((before, after)) = around {
                p.new = joined([&before, &left, &after]);
            }
            p.old = left;
            // (as it'd have it already: nothing to decide)
            p.new != p.old
        });
        self.kept.replace_range(range, text);
        self.proposals.sort_by_key(|p| p.start);
    }
}

/// Lines put together, each part's on lines of its own.
fn joined(parts: [&str; 3]) -> String {
    let mut out = String::new();
    for part in parts {
        let part = if out.is_empty() || out.ends_with('\n') { part.strip_prefix('\n').unwrap_or(part) } else { part };
        if !out.is_empty() && !out.ends_with('\n') && !part.is_empty() && !part.starts_with('\n') {
            out.push('\n');
        }
        out.push_str(part);
    }
    out
}

/// text with p's change made at `at`: whole lines apart from those either side.
fn put_in(text: &str, at: usize, p: &Proposal) -> String {
    let (head, tail) = (&text[..at], &text[at + p.old.len()..]);
    // (after a last line with no break of its own, what's put there before starts with one: it's that line's)
    let open = p.old.is_empty() && !head.is_empty() && !head.ends_with('\n') && tail.starts_with('\n');
    let new = if open { p.new.strip_suffix('\n').unwrap_or(&p.new) } else { &p.new };
    let apart = |a: &str, b: &str| !a.is_empty() && !b.is_empty() && !a.ends_with('\n') && !b.starts_with('\n');
    // (a passage in a line, as Record's are, is written over where it is)
    let before = if p.old.is_empty() && apart(head, new) { "\n" } else { "" };
    let after = if (p.old.is_empty() || p.old.ends_with('\n')) && apart(new, tail) { "\n" } else { "" };
    format!("{head}{before}{new}{after}{tail}")
}

// ---- how each line reads -------------------------------------------------------------------------------------------

/// A look a part of a line is drawn with (DiaryEditor.TAGS).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Look {
    Bold,
    Italic,
    Strike,
    Highlight,
    Code,
    /// A link: [[a page]] with something in it, [text](url), a URL.
    Link,
    /// A [[link]] to a page with nothing written in it yet: grey and italic.
    NewLink,
    /// An @name.
    Ref,
    /// Markup: drawn grey on the caret's line, else not at all.
    Markup,
    /// Never drawn: a [[link]]'s brackets, a list item's spaces, a quote's >.
    Hidden,
    /// A numbered item's number, in the bullets' colour.
    Number,
}

/// What a line is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LineKind {
    Plain,
    /// # to ######.
    Heading(u8),
    /// A list item: its level, and whether its marker is a bullet (drawn: • or ◦) or a number.
    Item {
        level: u8,
        bullet: bool,
    },
    /// A list item's text going on, on a line of its own.
    ItemMore,
    Quote,
    /// A code block's line; a fence its top or bottom.
    Code {
        fence: bool,
    },
    /// ---, ***, ___: a rule (drawn as one off the caret's line).
    Rule,
}

/// One line as it reads: what it is, and the looks of its parts (byte ranges within the line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineLook {
    pub kind: LineKind,
    pub spans: Vec<(Range<usize>, Look)>,
    /// How much of the line is its own mark (a heading's #s, a bullet item's indent and -, a numbered one's indent,
    /// an item's text going on's indent, a quote's >): drawn as it reads while the line's written in (its size, its
    /// bullet, its hang), never shown as typed (a bullet's - unseen on the caret's line too).
    pub marker: usize,
}

struct Patterns {
    inline: Vec<(Regex, Look, usize)>,
    link: Regex,
    md_link: Regex,
    reference: Regex,
    item: Regex,
    heading: Regex,
    rule: Regex,
}

fn patterns() -> &'static Patterns {
    static P: std::sync::OnceLock<Patterns> = std::sync::OnceLock::new();
    P.get_or_init(|| {
        let r = |p: &str| Regex::new(p).unwrap();
        Patterns {
            inline: vec![
                (r(r"`([^`\n]+)`"), Look::Code, 1),
                (r(r"~~(?=[^\s~])(.+?)(?<=\S)~~"), Look::Strike, 2),
                (r(r"==(?=[^\s=])(.+?)(?<=\S)=="), Look::Highlight, 2),
            ],
            link: r(r"\[\[([^\]|\n]+)(?:\|([^\]\n]*))?\]\]"),
            md_link: r(r"(?<!!)\[([^\]\n]+)\]\(([^)\s]+)\)"),
            reference: r(r"(?<![\w@])@(?:\{([^}\n]+)\}|([\w][\w.\-/]*[\w]|[\w]))"),
            item: r(r"^(\s*)([-*+•◦]|\d+[.)])(\s+)(?:\[([ xX])\]\s+)?"),
            heading: r(r"^(#{1,6})(\s+)"),
            rule: r(r"^\s*(-{3,}|\*{3,}|_{3,})\s*$"),
        }
    })
}

/// A line's `code`, with its backticks.
fn code_spans(line: &str) -> Vec<Range<usize>> {
    let (code, ..) = &patterns().inline[0];
    code.find_iter(line).flatten().map(|m| m.range()).collect()
}

/// Whether what's at r is only what some code says (code in a link's label starts after the link does).
fn starts_in(code: &[Range<usize>], r: &Range<usize>) -> bool {
    code.iter().any(|c| c.start < r.start && r.start < c.end)
}

/// A [[link]]'s name, within its match: the label of [[target|label]], else the target past a sub-page's +.
fn link_name(m: &fancy_regex::Captures<'_, str>) -> Range<usize> {
    if let Some(label) = m.get(2) {
        return label.range();
    }
    let target = m.get(1).unwrap();
    let text = target.as_str();
    let trimmed = text.trim_start();
    let plus = text.len() - trimmed.len() + usize::from(trimmed.starts_with('+'));
    target.start() + plus..target.end()
}

/// A stretch of a line already drawn some way, and the part of it that can have looks of its own (a link's label, what's
/// bold), if any can (not code, not an address).
struct Taken {
    whole: Range<usize>,
    inside: Option<Range<usize>>,
}

/// A run of * or _ that may start or end something bold or italic: how much of it is still unused, from start on.
struct Run {
    mark: u8,
    start: usize,
    left: usize,
    len: usize,
    opens: bool,
    closes: bool,
    /// A letter right before it, or right after: one * there is a sum's (2*3*4), not italic's.
    after_word: bool,
    before_word: bool,
}

/// What's bold and italic within a stretch of line, one inside another too, as Markdown pairs its * and _ (the nearest
/// opener first, two at a time while both have two); skip: what's in it already that has no * of its own.
/// Each: its whole, and its words.
fn emphasis(line: &str, within: Range<usize>, skip: &dyn Fn(usize) -> Option<usize>) -> Vec<(Range<usize>, Range<usize>, Look)> {
    let word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
    let text = |c: Option<char>| c.is_some_and(|c| !c.is_whitespace());
    let mut out = Vec::new();
    let mut open: Vec<Run> = Vec::new();
    let mut at = within.start;
    while at < within.end {
        if let Some(end) = skip(at) {
            at = end;
            continue;
        }
        let mark = line.as_bytes()[at];
        if mark != b'*' && mark != b'_' {
            at += 1;
            continue;
        }
        let len = line.as_bytes()[at..within.end].iter().take_while(|b| **b == mark).count();
        let (before, after) = (line[within.start..at].chars().next_back(), line[at + len..within.end].chars().next());
        let (after_word, before_word) = (word(before), word(after));
        let mut run = Run {
            mark,
            start: at,
            left: len,
            len,
            opens: text(after) && !(mark == b'_' && after_word),
            closes: text(before) && !(mark == b'_' && before_word),
            after_word,
            before_word,
        };
        at += len;
        while run.closes && run.left > 0 {
            let pairs = |o: &Run| {
                let single = o.left < 2 || run.left < 2;
                o.mark == mark
                    && !(single && (o.after_word || run.before_word))
                    // (Markdown's own rule for a run that could do either: a**b*c isn't half a pair)
                    && !((o.closes || run.opens) && (o.len + run.len) % 3 == 0 && (o.len % 3 != 0 || run.len % 3 != 0))
            };
            let Some(found) = open.iter().rposition(pairs) else { break };
            open.truncate(found + 1);
            let opener = &mut open[found];
            let side = if opener.left >= 2 && run.left >= 2 { 2 } else { 1 };
            opener.left -= side;
            let words = opener.start + opener.left + side..run.start;
            out.push((words.start - side..words.end + side, words, if side == 2 { Look::Bold } else { Look::Italic }));
            run.start += side;
            run.left -= side;
            if opener.left == 0 {
                open.pop();
            }
        }
        if run.opens && run.left > 0 {
            open.push(run);
        }
    }
    out
}

/// The looks within a line from body on, beside and inside each other: ***both***, **bold with `code` in it**.
fn styled(p: &Patterns, line: &str, body: usize, highlights: bool, taken: &mut Vec<Taken>, spans: &mut Vec<(Range<usize>, Look)>) {
    let mut put = |taken: &mut Vec<Taken>, whole: Range<usize>, words: Range<usize>, look: Look| {
        let holds = |inside: &Option<Range<usize>>, r: &Range<usize>| {
            inside.as_ref().is_some_and(|i| i.start <= r.start && r.end <= i.end)
        };
        let inside = (look != Look::Code).then(|| words.clone());
        // (beside each one there is, in the part of it that can be styled, or round it)
        let fits = |t: &Taken| {
            whole.end <= t.whole.start || whole.start >= t.whole.end || holds(&t.inside, &whole) || holds(&inside, &t.whole)
        };
        if taken.iter().all(fits) {
            spans.push((whole.start..words.start, Look::Markup));
            spans.push((words.clone(), look));
            spans.push((words.end..whole.end, Look::Markup));
            taken.push(Taken { whole, inside });
        }
    };
    let mut find = |taken: &mut Vec<Taken>, code: bool| {
        for (rx, look, side) in p.inline.iter().filter(|(_, look, _)| (*look == Look::Code) == code && (highlights || *look != Look::Highlight)) {
            for m in rx.find_iter(&line[body..]).flatten() {
                let whole = body + m.start()..body + m.end();
                put(taken, whole.clone(), whole.start + side..whole.end - side, *look);
            }
        }
    };
    find(taken, true);
    // (a link's label on its own, then the line past each link and all code)
    let labels = taken.iter().filter_map(|t| t.inside.clone());
    let whole = std::iter::once(body..line.len());
    let found: Vec<_> = labels
        .chain(whole)
        .flat_map(|within| {
            let skip = |at: usize| {
                let past = |t: &&Taken| t.whole.contains(&at) && t.inside.as_ref() != Some(&within);
                taken.iter().find(past).map(|t| t.whole.end)
            };
            emphasis(line, within.clone(), &skip)
        })
        .collect();
    find(taken, false);
    for (whole, words, look) in found {
        put(taken, whole, words, look);
    }
}

/// Each line of text as it reads (DiaryEditor._highlight), its code blocks found across lines. written(page) says
/// whether a [[link]]'s page has anything in it (else it's drawn as a new one).
pub fn line_looks(text: &str, written: &dyn Fn(&str) -> bool) -> Vec<LineLook> {
    looks(text, Some(written))
}

/// Each line of a message being written as it reads: a page's, but for what the chat shows as it's typed ([[links]],
/// ==highlights==).
pub fn message_looks(text: &str) -> Vec<LineLook> {
    looks(text, None)
}

fn looks(text: &str, written: Option<&dyn Fn(&str) -> bool>) -> Vec<LineLook> {
    let p = patterns();
    let mut out = Vec::new();
    let mut in_item = false;
    let rows: Vec<&str> = text.split('\n').collect();
    for (line, (in_code, fence)) in rows.iter().copied().zip(crate::markdown_box::kinds(&rows, None)) {
        let mut spans: Vec<(Range<usize>, Look)> = Vec::new();
        let mut taken: Vec<Taken> = Vec::new();
        let free = |taken: &[Taken], r: &Range<usize>| {
            taken.iter().all(|t| r.end <= t.whole.start || r.start >= t.whole.end)
        };
        if fence {
            spans.push((0..line.len(), Look::Markup));
            out.push(LineLook {
                kind: LineKind::Code { fence: true },
                spans,
                marker: 0,
            });
            in_item = false;
            continue;
        }
        if in_code {
            out.push(LineLook {
                kind: LineKind::Code { fence: false },
                spans,
                marker: 0,
            });
            continue;
        }
        let mut kind = LineKind::Plain;
        let mut body = 0;
        let mut own = 0;
        let is_item = p.item.is_match(line).unwrap_or(false);
        if !is_item && !line.starts_with(' ') {
            in_item = false;
        }
        if let Ok(Some(m)) = p.heading.captures(line) {
            kind = LineKind::Heading(m.get(1).unwrap().as_str().len() as u8);
            body = m.get(0).unwrap().end();
            own = body;
            spans.push((0..body, Look::Markup));
        } else if let Ok(Some(m)) = p.item.captures(line) {
            let indent = m.get(1).unwrap();
            let level = indent.as_str().replace('\t', "    ").len() / 2;
            let marker = m.get(2).unwrap();
            let bullet = matches!(marker.as_str(), "-" | "*" | "+" | "•" | "◦");
            kind = LineKind::Item {
                level: level.min(8) as u8,
                bullet,
            };
            spans.push((indent.range(), Look::Hidden));
            spans.push((
                marker.range(),
                if bullet { Look::Hidden } else { Look::Number },
            ));
            body = m.get(0).unwrap().end();
            // (a bullet's - and the space after it drawn; a number, and a box, written as they read)
            own = if bullet { m.get(3).unwrap().end() } else { indent.end() };
            // (the space after a bullet with it: the bullet's drawn in a column of its own)
            if bullet {
                spans.push((marker.end()..own, Look::Hidden));
            }
            in_item = true;
        } else if in_item && line.starts_with(' ') {
            kind = LineKind::ItemMore;
            body = line.len() - line.trim_start_matches(' ').len();
            own = body;
            spans.push((0..body, Look::Hidden));
        } else if line.starts_with('>') {
            kind = LineKind::Quote;
            // (a quote in a quote's > too: each a bar)
            body = 0;
            while line[body..].starts_with('>') {
                body += if line[body..].starts_with("> ") { 2 } else { 1 };
            }
            own = body;
            spans.push((0..body, Look::Hidden));
        } else if p.rule.is_match(line).unwrap_or(false) {
            spans.push((0..line.len(), Look::Markup));
            out.push(LineLook {
                kind: LineKind::Rule,
                spans,
                marker: 0,
            });
            continue;
        }
        let code = code_spans(line);
        for (m, written) in p.link.captures_iter(line).flatten().filter_map(|m| Some((m, written?))) {
            let whole = m.get(0).unwrap().range();
            if starts_in(&code, &whole) {
                continue;
            }
            let name = link_name(&m);
            spans.push((whole.start..name.start, Look::Hidden));
            spans.push((name.end..whole.end, Look::Hidden));
            let target = m.get(1).unwrap().as_str().trim();
            let look = if target.starts_with('@') {
                Look::Ref
            } else if written(target) {
                Look::Link
            } else {
                Look::NewLink
            };
            spans.push((name, look));
            taken.push(Taken { whole, inside: None });
        }
        for m in p.reference.find_iter(line).flatten() {
            let r = m.range();
            if r.start >= body && free(&taken, &r) && !starts_in(&code, &r) {
                spans.push((r.clone(), Look::Ref));
                taken.push(Taken { whole: r, inside: None });
            }
        }
        for m in p.md_link.captures_iter(line).flatten() {
            let whole = m.get(0).unwrap().range();
            if whole.start < body || !free(&taken, &whole) || starts_in(&code, &whole) {
                continue;
            }
            let label = m.get(1).unwrap().range();
            spans.push((whole.start..label.start, Look::Markup));
            spans.push((label.clone(), Look::Link));
            spans.push((label.end..whole.end, Look::Markup));
            taken.push(Taken { whole, inside: Some(label) });
        }
        for m in URL_RE.find_iter(line) {
            let r = m.range();
            if r.start >= body && free(&taken, &r) && !starts_in(&code, &r) {
                spans.push((r.clone(), Look::Link));
                taken.push(Taken { whole: r, inside: None });
            }
        }
        styled(p, line, body, written.is_some(), &mut taken, &mut spans);
        spans.retain(|(r, _)| !r.is_empty());
        spans.sort_by_key(|(r, _)| (r.start, r.end));
        out.push(LineLook { kind, spans, marker: own });
    }
    out
}

/// The links a line has, each where it is in it and what it goes to: a [[page]], a [text](target), a URL, an @name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTo {
    Page(String),
    Uri(String),
    Ref(String),
}

pub fn links(line: &str) -> Vec<(Range<usize>, LinkTo)> {
    let p = patterns();
    let mut out: Vec<(Range<usize>, LinkTo)> = Vec::new();
    for m in p.link.captures_iter(line).flatten() {
        let target = m.get(1).unwrap().as_str().trim();
        let to = match target.strip_prefix('@') {
            Some(name) => LinkTo::Ref(name.trim().to_owned()),
            None => LinkTo::Page(target.to_owned()),
        };
        out.push((m.get(0).unwrap().range(), to));
    }
    let free = |out: &[(Range<usize>, LinkTo)], r: &Range<usize>| {
        out.iter()
            .all(|(t, _)| r.end <= t.start || r.start >= t.end)
    };
    for m in p.md_link.captures_iter(line).flatten() {
        let r = m.get(0).unwrap().range();
        if free(&out, &r) {
            out.push((r, LinkTo::Uri(m.get(2).unwrap().as_str().to_owned())));
        }
    }
    for m in URL_RE.find_iter(line) {
        let r = m.range();
        if free(&out, &r) {
            out.push((r, LinkTo::Uri(m.as_str().to_owned())));
        }
    }
    for m in p.reference.captures_iter(line).flatten() {
        let r = m.get(0).unwrap().range();
        if free(&out, &r) {
            let name = m.get(1).or_else(|| m.get(2)).unwrap().as_str().to_owned();
            out.push((r, LinkTo::Ref(name)));
        }
    }
    let code = code_spans(line);
    out.retain(|(r, _)| !starts_in(&code, r));
    out.sort_by_key(|(r, _)| r.start);
    out
}

// ---- pages: names, files, links ------------------------------------------------------------------------------------

/// A page's file in docs/ (Work:Plans: Work/Plans.md).
pub fn page_path(page: &str) -> String {
    format!("{}.md", page.replace(':', "/"))
}

pub use baude_notesync::short_page;

/// The parent of a page ("" for one at the top).
pub fn parent(page: &str) -> &str {
    page.rsplit_once(':').map_or("", |(parent, _)| parent)
}

/// The pages a docs listing has (bot_docs' entries: (path, directory)): each .md file's, and each folder's (a parent
/// with nothing written yet, when it has no file of its own), sorted as Record's are; and those with a file
pub fn doc_pages(entries: &[(String, bool)]) -> (Vec<String>, std::collections::BTreeSet<String>) {
    use std::collections::BTreeSet;
    let files: BTreeSet<String> = entries
        .iter()
        .filter(|(path, dir)| !dir && path.ends_with(".md"))
        .map(|(path, _)| path[..path.len() - 3].replace('/', ":"))
        .collect();
    let mut names: BTreeSet<String> = files.clone();
    names.extend(
        entries
            .iter()
            .filter(|(_, dir)| *dir)
            .map(|(path, _)| path.replace('/', ":")),
    );
    for name in names.clone() {
        let mut n = name.as_str();
        while let Some((up, _)) = n.rsplit_once(':') {
            names.insert(up.to_owned());
            n = up;
        }
    }
    let mut pages: Vec<String> = names.into_iter().collect();
    pages.sort_by_key(|n| n.split(':').map(str::to_lowercase).collect::<Vec<_>>());
    (pages, files)
}

/// The pages right under one ("" for the top).
pub fn under<'a>(pages: &'a [String], page: &str) -> Vec<&'a String> {
    pages
        .iter()
        .filter(|n| parent(n) == page && n.as_str() != page)
        .collect()
}

/// A page name as its notebook has it: any case; / as :; aliases (Memory -> Home); else
/// the name made plain (Home when blank).
pub fn resolve_page(name: &str, pages: &[String], aliases: &[(&str, &str)]) -> String {
    let raw = name.trim();
    if !raw.is_empty() && pages.iter().any(|p| p == raw) {
        return raw.to_owned();
    }
    let norm = raw.replace('/', ":");
    let norm = norm.trim_matches(':');
    if norm.is_empty() || norm.eq_ignore_ascii_case(HOME) {
        return HOME.to_owned();
    }
    let fold = norm.to_lowercase();
    if let Some((_, target)) = aliases.iter().find(|(a, _)| a.to_lowercase() == fold) {
        return (*target).to_owned();
    }
    pages
        .iter()
        .find(|p| p.as_str() == norm)
        .or_else(|| pages.iter().find(|p| p.to_lowercase() == fold))
        .cloned()
        .unwrap_or_else(|| norm.to_owned())
}

/// The page a [[link]] in page goes to: [[+Ideas]] its own sub-page, [[Name]] the page Name.
pub fn page_target(page: &str, target: &str, pages: &[String], aliases: &[(&str, &str)]) -> String {
    let target = target.trim();
    if let Some(rest) = target.strip_prefix('+') {
        let rest = rest.trim().replace('/', ":");
        let rest = rest.trim_matches(':');
        let base = if page.is_empty() {
            HOME.to_owned()
        } else {
            resolve_page(page, pages, aliases)
        };
        let candidate = if rest.is_empty() {
            base
        } else {
            format!("{base}:{rest}")
        };
        return resolve_page(&candidate, pages, aliases);
    }
    resolve_page(target, pages, aliases)
}

/// The page a [name](Other.md) link names, relative to here: None for a web URL, one
/// leaving docs/, or one that isn't a .md file. (An absolute path is taken from its docs/ folder
/// on.)
pub fn md_link_page(
    here: &str,
    uri: &str,
    pages: &[String],
    aliases: &[(&str, &str)],
) -> Option<String> {
    let lower = uri.to_lowercase();
    let is_file = lower.starts_with("file:");
    let scheme = uri.split_once(':').is_some_and(|(s, _)| {
        !s.is_empty()
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
    });
    if scheme && !is_file {
        return None;
    }
    let raw = uri.trim_start_matches("file://").split('#').next()?;
    if !raw.to_lowercase().ends_with(".md") {
        return None;
    }
    let path = raw.replace("%20", " ");
    let joined: Vec<String> = if path.starts_with('/') {
        let rest = path
            .rsplit_once("/docs/")
            .map_or(path.trim_start_matches('/'), |(_, r)| r);
        normalize(rest)?
    } else {
        let folder = parent(if here.is_empty() { HOME } else { here }).replace(':', "/");
        normalize(&format!("{folder}/{path}"))?
    };
    let stem = joined.join(":");
    let stem = stem
        .strip_suffix(".md")
        .or_else(|| stem.strip_suffix(".MD"))?;
    (!stem.is_empty()).then(|| resolve_page(stem, pages, aliases))
}

fn normalize(path: &str) -> Option<Vec<String>> {
    let mut parts: Vec<String> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            p => parts.push(p.to_owned()),
        }
    }
    (!parts.is_empty()).then_some(parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Lines an agent puts in after a line stay after it as that line's written in, and are saved there.
    #[test]
    fn a_change_put_in_after_a_line_goes_with_it() {
        let mut page = Tracked::new("one\ntwo\n", "one\nnew\ntwo\n");
        assert!(page.proposals[0].adds());
        page.replace(3..3, " more");
        assert_eq!(page.written(), "one more\nnew\ntwo\n");
        // (a line broken in two: after both)
        page.replace(3..4, "\n");
        assert_eq!(page.written(), "one\nmore\nnew\ntwo\n");
        page.decide(0, true);
        assert_eq!(page.kept, "one\nmore\nnew\ntwo\n");
        // (letter by letter, from the start of an empty line or any other)
        for (was, now) in [("a\n\nend\n", "a\n\nnew\nend\n"), ("a\nb\nend\n", "a\nb\nnew\nend\n")] {
            let mut page = Tracked::new(was, now);
            for (n, c) in ["h", "e", "y"].iter().enumerate() {
                page.replace(2 + n..2 + n, c);
            }
            assert_eq!(page.written(), now.replacen("a\n", "a\nhey", 1));
        }
        // (its own line joined to the next: nowhere to go, as a passage that's gone)
        let mut page = Tracked::new("one\ntwo\n", "one\nnew\ntwo\n");
        page.replace(3..4, "");
        assert_eq!(page.kept, "onetwo\n");
    }

    #[test]
    fn a_lines_own_mark_is_drawn_not_written() {
        let text = "## Head\n- item\n  - [ ] box\n3. third\n   more\n> quoted\nplain\n---";
        let marks: Vec<usize> = line_looks(text, &|_| true).iter().map(|l| l.marker).collect();
        assert_eq!(marks, vec![3, 2, 4, 0, 3, 2, 0, 0]);
        // (a page's box holds real bullets in their place: the same line)
        assert_eq!(line_looks("  ◦ in", &|_| true)[0].kind, line_looks("  - in", &|_| true)[0].kind);
        assert_eq!(line_looks("• at", &|_| true)[0].marker, "• ".len());
        assert_eq!([">", "> a", ">> a", "> > a"].map(|l| line_looks(l, &|_| true)[0].marker), [1, 2, 3, 4]);
    }

    #[test]
    fn changes_line_for_line_and_inserts() {
        let seen = "# A\n\none\ntwo\n";
        let now = "# A\n\nONE\ntwo\nthree\n";
        let got = changes(seen, now);
        assert_eq!(got.len(), 2);
        assert_eq!(got[0].old, "one\n");
        assert_eq!(got[0].new, "ONE\n");
        assert_eq!(got[1].old, "two\n");
        assert_eq!(got[1].new, "two\nthree\n");
        assert!(got[1].adds());
        let t = Tracked::new(seen, now);
        assert_eq!(t.written(), now);
    }

    #[test]
    fn changes_from_nothing_and_at_top() {
        assert_eq!(changes("", "x\n")[0].new, "x\n");
        let got = changes("b\n", "a\nb\n");
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].new, "a\nb\n");
        assert_eq!(Tracked::new("b\n", "a\nb\n").written(), "a\nb\n");
    }

    /// Whatever a person writes where an agent's change waits, the change goes on waiting, and what they wrote is kept.
    #[test]
    fn a_change_outlasts_what_a_person_writes_in_its_passage() {
        let edit = |seen: &str, now: &str, range: Range<usize>, text: &str| {
            let mut page = Tracked::new(seen, now);
            page.replace(range, text);
            // (what's saved, and read again, is the same page)
            let again = Tracked::new(&page.kept, &page.written());
            assert_eq!((again.kept.as_str(), again.written()), (page.kept.as_str(), page.written()));
            for accept in [true, false] {
                let mut decided = page.clone();
                decided.decide_all(accept);
                assert_eq!(decided.kept, if accept { page.written() } else { page.kept.clone() }, "{accept}");
            }
            (page.kept.clone(), page.written())
        };
        let both = |kept: &str, written: &str| (kept.to_owned(), written.to_owned());
        // A line the agent changes, written in: theirs kept, the agent's still to accept.
        assert_eq!(edit("a\nplain\nb\n", "a\nplain two\nb\n", 7..7, " typed"), both("a\nplain typed\nb\n", "a\nplain two\nb\n"));
        // Lines put in after the last, which has no break; before the first; between.
        assert_eq!(edit("one", "one\ntwo", 3..3, " more"), both("one more", "one more\ntwo"));
        assert_eq!(edit("one", "one\ntwo", 1..1, "X"), both("oXne", "oXne\ntwo"));
        assert_eq!(edit("one\n", "top\none\n", 3..3, " more"), both("one more\n", "top\none more\n"));
        assert_eq!(edit("one\n", "top\none\n", 0..0, "# "), both("# one\n", "top\n# one\n"));
        // The line they hang from deleted, or joined to the next.
        assert_eq!(edit("a\nb\nc\n", "a\nb\nnew\nc\n", 2..4, ""), both("a\nc\n", "a\nnew\nc\n"));
        assert_eq!(edit("a\nb\nc\n", "a\nb\nnew\nc\n", 3..4, ""), both("a\nbc\n", "a\nbc\nnew\n"));
        // A changed line joined to the next: theirs, and the agent's line after it.
        assert_eq!(edit("a\nb\nc\n", "a\nB\nc\n", 3..4, ""), both("a\nbc\n", "a\nbc\nB\n"));
        // Everything written over: what they wrote, and what the agent puts in.
        assert_eq!(edit("a\nb\nc\n", "a\nB\nc\nd\n", 0..6, "new\n"), both("new\n", "new\nB\nd\n"));
        // What an agent takes away written in: still to be taken away, or kept.
        assert_eq!(edit("a\nb\nc\n", "a\nc\n", 3..3, "!"), both("a\nb!\nc\n", "a\nc\n"));
        // A word typed before one: that line's, not the next's.
        assert_eq!(edit("a\nb\nc\n", "a\nc\n", 2..2, "Hello "), both("a\nHello b\nc\n", "a\nc\n"));
        // Both take a line away that starts as the next does (told by the letters alone, that's half of each).
        let mut page = Tracked::new("- buy milk\n- buy eggs\n", "- buy eggs\n");
        page.rewrite("- buy eggs\n");
        assert!(page.proposals.is_empty() && page.written() == "- buy eggs\n");
        // Two edits at once either side of a change (Replace All): the lines between them stay.
        let mut page = Tracked::new("foo\nm1\nm2\nm3\nfoo\nz", "foo\nm1\nM2\nm3\nfoo\nz");
        page.rewrite("bar\nm1\nm2\nm3\nbar\nz");
        assert_eq!(page.written(), "bar\nm1\nM2\nm3\nbar\nz");
        // Both take it away, or make it the same: nothing left to decide.
        let mut page = Tracked::new("a\nb\nc\n", "a\nc\n");
        page.replace(2..4, "");
        assert!(page.proposals.is_empty() && page.written() == "a\nc\n");
        let mut page = Tracked::new("a\nb\n", "a\nbig\n");
        page.replace(3..3, "ig");
        assert!(page.proposals.is_empty() && page.written() == "a\nbig\n");
    }

    /// Any edit at all to any page with any changes: nothing of the person's or the agent's goes, but what the person
    /// deleted; no line goes that nobody changed; and what's saved reads back the same.
    #[test]
    fn no_edit_loses_a_change() {
        let mut seed = 7u64;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..20_000 {
            // (lines that begin alike, some the same as others, some each its own)
            let mut seen: String = (0..roll(6))
                .map(|n| match roll(4) {
                    0 => ["one\n", "\n", "- buy é\n"][roll(3)].to_owned(),
                    _ => format!("- buy {n}\n"),
                })
                .collect();
            if roll(3) == 0 {
                seen.pop();
            }
            let mut now: Vec<String> = seen.split('\n').map(str::to_owned).collect();
            for n in 0..roll(3) + 1 {
                let at = roll(now.len());
                match roll(3) {
                    0 => now.insert(at, format!("- buy AGENT{n}")),
                    1 => now[at] = format!("AGENT{n}"),
                    _ if now.len() > 1 => drop(now.remove(at)),
                    _ => {}
                }
            }
            let now = now.join("\n");
            let mut page = Tracked::new(&seen, &now);
            assert_eq!(page.written(), now);
            // (the lines the agent's changes are about: theirs to take away)
            let its = |line: &str| !now.lines().any(|l| l == line);
            for _ in 0..roll(4) + 1 {
                let mut kept = page.kept.clone();
                for _ in 0..roll(2) + 1 {
                    let bounds: Vec<usize> = (0..=kept.len()).filter(|i| kept.is_char_boundary(*i)).collect();
                    let (a, b) = (bounds[roll(bounds.len())], bounds[roll(bounds.len())]);
                    let range = if roll(2) == 0 { a..a } else { a.min(b)..a.max(b) };
                    kept.replace_range(range, ["x", "", "\n", "y\nz", "ü", "- buy "][roll(6)]);
                }
                let before = page.clone();
                page.rewrite(&kept);
                let written = page.written();
                assert_eq!(page.kept, kept, "the person's text is what they made it");
                for word in ["AGENT0", "AGENT1", "AGENT2"] {
                    assert_eq!(written.matches(word).count(), before.written().matches(word).count(), "{before:?}\n{page:?}");
                }
                for n in 0..6 {
                    let line = format!("- buy {n}");
                    if !its(&line) && kept.lines().any(|l| l == line) {
                        assert!(written.lines().any(|l| l == line), "{line} went\n{before:?}\n{page:?}\n{written:?}");
                    }
                }
                for accept in [true, false] {
                    let mut decided = page.clone();
                    decided.decide_all(accept);
                    assert_eq!(&decided.kept, if accept { &written } else { &kept }, "{page:?}");
                }
                // (one at a time, in any order)
                let mut decided = page.clone();
                while !decided.proposals.is_empty() {
                    let n = roll(decided.proposals.len());
                    decided.decide(n, true);
                }
                assert_eq!(decided.kept, written, "{page:?}");
                // (saved, and read again)
                let again = Tracked::new(&page.kept, &written);
                assert_eq!((&again.kept, again.written()), (&page.kept, written));
                if roll(4) == 0 {
                    page = again;
                }
            }
        }
    }

    #[test]
    fn edits_are_no_more_than_differs() {
        let put = |now: &str, next: &str| {
            let edits = edits(now, next);
            let mut out = now.to_owned();
            for (range, put) in edits.iter().rev() {
                out.replace_range(range.clone(), put);
            }
            assert_eq!(out, next);
            assert!(edits.windows(2).all(|w| w[0].0.end <= w[1].0.start), "{edits:?}");
            edits.into_iter().map(|(range, put)| (range.start, range.end, put)).collect::<Vec<_>>()
        };
        assert_eq!(put("a map\n\nTuesday\n\neight", "a map, a torch\n\nTuesday\n\nnine"),
            [(5, 5, ", a torch".to_owned()), (16, 21, "nine".to_owned())]);
        assert_eq!(put("one\ntwo", "one\n1½\ntwo"), [(4, 4, "1½\n".to_owned())]);
        assert_eq!(put("abc", "abc\nnew"), [(3, 3, "\nnew".to_owned())]);
        assert_eq!(put("é\nè", "è"), [(0, 3, String::new())]);
        assert_eq!(put("gone", ""), [(0, 4, String::new())]);
        assert!(put("same", "same").is_empty());
        put("a\nb\nc\n", "c\nB\na\nd");
    }

    #[test]
    fn decide_and_edit() {
        let mut t = Tracked::new("a\nb\nc\n", "a\nB\nc\nd\n");
        t.replace(0..1, "AA");
        assert_eq!(t.written(), "AA\nB\nc\nd\n");
        t.decide(0, false);
        assert_eq!(t.written(), "AA\nb\nc\nd\n");
        t.decide(0, true);
        assert_eq!(t.kept, "AA\nb\nc\nd\n");
        assert!(t.proposals.is_empty());
    }

    #[test]
    fn merges() {
        let base = "a\nb\nc\n";
        assert_eq!(
            merge(base, "A\nb\nc\n", "a\nb\nC\n").as_deref(),
            Some("A\nb\nC\n")
        );
        assert_eq!(merge(base, "A\nb\nc\n", "X\nb\nc\n"), None);
        // (its last line left with no break, and one put after it by the other)
        assert_eq!(merge(base, "a\nb\nc more", "a\nb\nc\nd\n").as_deref(), Some("a\nb\nc more\nd\n"));
        assert_eq!(merge_over(base, "A\nb\nc\n", "X\nb\nC\n"), "A\nb\nC\n");
        // (its last line has no break: still the same line under others)
        assert_eq!(merge_over("a\n\nb\n\nc", "A\n\nB\n\nc", "a\n\nX\n\nc\n\nd"), "A\n\nB\n\nc\n\nd");
        assert_eq!(merge("a\nb", "a\nb\n", "a\nb").as_deref(), Some("a\nb\n"));
        assert_eq!(merge("a\nb", "a\nB", "a\nb").as_deref(), Some("a\nB"));
        assert_eq!(merge("a\nb", "a\nb", "").as_deref(), Some(""));
        assert_eq!(
            merge(base, "A\nb\nc\n", "A\nb\nc\n").as_deref(),
            Some("A\nb\nc\n")
        );
    }

    /// What a message being written reads as: marks nested as they're meant, code only code, what the chat shows as it's
    /// typed left so.
    #[test]
    fn a_message_being_written_reads_as_the_chat_will_show_it() {
        let of = |line: &str| -> Vec<(String, Look)> {
            let line = line.to_owned();
            let look = message_looks(&line).remove(0);
            look.spans.into_iter().filter(|(_, l)| *l != Look::Markup).map(|(r, l)| (line[r].to_owned(), l)).collect()
        };
        let shown = |line: &str| {
            let mut out = line.to_owned();
            let look = message_looks(line).remove(0);
            for (r, _) in look.spans.iter().rev().filter(|(_, l)| matches!(l, Look::Markup | Look::Hidden)) {
                out.replace_range(r.clone(), "");
            }
            out
        };
        assert_eq!(of("run `npm i @a/b` as @juniper"), [("npm i @a/b".into(), Look::Code), ("@juniper".into(), Look::Ref)]);
        assert_eq!(of("**go `x`, *now* then** ok").len(), 3);
        assert_eq!(shown("**go `x` [there](https://a.b)** ok"), "go x there ok");
        assert_eq!(shown("**a *b* c** and *d **e** f*"), "a b c and d e f");
        assert_eq!(shown("[[Work]] and ==this== `**x**`"), "[[Work]] and ==this== **x**");
        assert!(of("me@host.com, 2 * 3 * 4, a_b_c").is_empty());
        assert_eq!(of("see https://a.b."), [("https://a.b".into(), Look::Link)]);
        // (a ``` just typed takes the lines right after it, not all the rest)
        let kinds: Vec<LineKind> = message_looks("```\ncode\n\nprose").iter().map(|l| l.kind).collect();
        assert_eq!(kinds, [LineKind::Code { fence: true }, LineKind::Code { fence: false }, LineKind::Plain, LineKind::Plain]);
        // (code in a link's label, or beside one, is a link still)
        assert_eq!(shown("[`foo`](https://x.y) and `[a](b)`"), "foo and [a](b)");
        assert_eq!(links("[`foo`](https://x.y) `https://a.b`").len(), 1);
        // (four backticks hold three)
        let kinds: Vec<bool> = message_looks("````\n```\nin\n\n```\n````\nafter").iter().map(|l| matches!(l.kind, LineKind::Code { .. })).collect();
        assert_eq!(kinds, [true, true, true, true, true, true, false]);
        assert_eq!(links("`@x [[Work]]` [[Work]]").len(), 1);
    }

    #[test]
    fn pages_listed() {
        let entries = vec![
            ("Home.md".to_owned(), false),
            ("Work.md".to_owned(), false),
            ("Work/Plans.md".to_owned(), false),
            ("Ideas/Later/Soon.md".to_owned(), false),
        ];
        let (pages, files) = doc_pages(&entries);
        assert_eq!(
            pages,
            [
                "Home",
                "Ideas",
                "Ideas:Later",
                "Ideas:Later:Soon",
                "Work",
                "Work:Plans"
            ]
        );
        assert!(!files.contains("Ideas"));
        assert_eq!(under(&pages, "Work"), [&"Work:Plans".to_owned()]);
    }

    #[test]
    fn links_resolve() {
        let pages: Vec<String> = ["Home", "Work", "Work:Plans"].map(String::from).to_vec();
        let alias = [("Memory", HOME)];
        assert_eq!(page_target("Work", "+plans", &pages, &alias), "Work:Plans");
        assert_eq!(page_target("Work", "memory", &pages, &alias), "Home");
        assert_eq!(
            page_target("Home", "work/plans", &pages, &alias),
            "Work:Plans"
        );
        assert_eq!(
            md_link_page("Work:Plans", "../Home.md", &pages, &alias).as_deref(),
            Some("Home")
        );
        assert_eq!(
            md_link_page("Home", "https://x.org/a.md", &pages, &alias),
            None
        );
    }

    #[test]
    fn looks() {
        let got = line_looks("# Title\n- **b** and [[Work]]\n```\ncode\n```", &|p| {
            p == "Work"
        });
        assert_eq!(got[0].kind, LineKind::Heading(1));
        assert!(matches!(got[1].kind, LineKind::Item { bullet: true, .. }));
        assert!(got[1].spans.iter().any(|(_, l)| *l == Look::Bold));
        assert!(got[1].spans.iter().any(|(_, l)| *l == Look::Link));
        assert_eq!(got[3].kind, LineKind::Code { fence: false });
        assert_eq!(got[4].kind, LineKind::Code { fence: true });
    }

    #[test]
    fn a_look_inside_a_look() {
        // (what's drawn, its markup gone, and what's bold, italic, a link or code of it)
        let read = |line: &str| {
            let look = line_looks(line, &|_| true).remove(0);
            let of = |want: Look| -> Vec<String> { look.spans.iter().filter(|(_, l)| *l == want).map(|(r, _)| line[r.clone()].to_owned()).collect() };
            let mut drawn = String::new();
            for (at, c) in line.char_indices() {
                if !look.spans.iter().any(|(r, l)| r.contains(&at) && matches!(l, Look::Markup | Look::Hidden)) {
                    drawn.push(c);
                }
            }
            (drawn, of(Look::Bold).len(), of(Look::Italic).len(), of(Look::Link).len(), of(Look::Code).len())
        };
        for (line, drawn, bold, italic, link, code) in [
            ("a ***both*** b", "a both b", 1, 1, 0, 0),
            ("## A ***both*** b", "A both b", 1, 1, 0, 0),
            ("___both___", "both", 1, 1, 0, 0),
            ("**bold with *italic* in it**", "bold with italic in it", 1, 1, 0, 0),
            ("**bold then *italic***", "bold then italic", 1, 1, 0, 0),
            ("*italic with **bold** in it*", "italic with bold in it", 1, 1, 0, 0),
            ("**[a link](https://x.org) and `code`**", "a link and code", 1, 0, 1, 1),
            ("**see [[Work]]**", "see Work", 1, 0, 1, 0),
            ("[a **bold** link](https://x.org)", "a bold link", 1, 0, 1, 0),
            ("**one** and *two*, **three**", "one and two, three", 2, 1, 0, 0),
            ("*italic then **bold***", "italic then bold", 1, 1, 0, 0),
            ("***bold** then italic*", "bold then italic", 1, 1, 0, 0),
            ("***italic* then bold**", "italic then bold", 1, 1, 0, 0),
            ("**bold ~~struck~~** and ~~*it*~~", "bold struck and it", 1, 1, 0, 0),
            ("**see https://x.org/a**, *https://x.org/b_c*", "see https://x.org/a, https://x.org/b_c", 1, 1, 2, 0),
            // (a blank to fill in, a row of any of them, is no markup)
            ("Name: ______________________", "Name: ______________________", 0, 0, 0, 0),
            ("Name: ____ Date: ____.", "Name: ____ Date: ____.", 0, 0, 0, 0),
            ("a ******** b ~~~~~~~~ c ========", "a ******** b ~~~~~~~~ c ========", 0, 0, 0, 0),
            ("a_b_c __init__ 2*3*4", "a_b_c init 2*3*4", 1, 0, 0, 0),
            ("un**friend**ly", "unfriendly", 1, 0, 0, 0),
            ("**left open and *closed*", "**left open and closed", 0, 1, 0, 0),
            ("**not over [a** link](https://x.org)", "**not over a** link", 0, 0, 1, 0),
            ("**ünï *cödé* é**", "ünï cödé é", 1, 1, 0, 0),
            // (code's as it's written)
            ("`**a**`", "**a**", 0, 0, 0, 1),
            ("**a `**` b**", "a ** b", 1, 0, 0, 1),
            ("2 * 3 * 4 and a**b", "2 * 3 * 4 and a**b", 0, 0, 0, 0),
        ] {
            assert_eq!(read(line), (drawn.to_owned(), bold, italic, link, code), "{line}");
        }
    }
}
