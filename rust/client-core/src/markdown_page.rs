//! A page of Markdown as Record's page editor shows it (diaryeditor.DiaryEditor), for every page editor of the Rust
//! apps (a Bot's Memory and docs now, Record's pages later): what's accepted of the page and the changes an agent
//! made since, each a tracked change to accept or reject (botmemory.changes, merge; recordmeta), and how each line
//! reads as it's drawn (_highlight: headings, lists, quotes, code, **bold**, links, the markup shown only on the
//! caret's line).

use std::ops::Range;

use fancy_regex::Regex;
use similar::{Algorithm, DiffOp, capture_diff_slices};

/// The page Record calls its first, a Bot's memory (recordstore.HOME).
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

/// The agent's changes to a page, seen -> now, as Record's proposals (botmemory.changes): lines put in go with the line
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
/// lines; or None if they change the same lines, or put lines in at one place, differently (botmemory.merge).
pub fn merge(base: &str, ours: &str, theirs: &str) -> Option<String> {
    let a = lines(base);
    let of = |other: &str| -> Vec<(usize, usize, Vec<String>)> {
        let b = lines(other);
        hunks(&a, &b)
            .into_iter()
            .map(|(old, new)| {
                (
                    old.start,
                    old.end,
                    b[new].iter().map(|l| l.to_string()).collect(),
                )
            })
            .collect()
    };
    let mut both = of(ours);
    for hunk in of(theirs) {
        if !both.contains(&hunk) {
            both.push(hunk);
        }
    }
    both.sort();
    for pair in both.windows(2) {
        let (x, y) = (&pair[0], &pair[1]);
        if y.0 < x.1 || (x.0 == x.1 && x.1 == y.0 && y.0 == y.1) {
            return None;
        }
    }
    let mut out = String::new();
    let mut at = 0;
    for (i1, i2, put) in both {
        out.extend(a[at..i1].iter().copied());
        out.extend(put.iter().map(String::as_str));
        at = i2;
    }
    out.extend(a[at..].iter().copied());
    Some(out)
}

/// Where a change goes in a page's text (notebooktools.place_change): its old there once, or the one nearest near;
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
            text.replace_range(at..at + p.old.len(), &p.new);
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
            self.kept.replace_range(at..at + p.old.len(), &p.new);
            // (those after it move with it; one before it at the same place doesn't)
            let grown = p.new.len() as isize - p.old.len() as isize;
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

    /// range of kept written over with text (a person's edit, or a change accepted). No change waiting is lost to it: one
    /// after it moves with it; one whose passage it's in goes on waiting on that passage as it is now, what it puts
    /// round the passage still put round it, what it'd make of the passage still that.
    pub fn replace(&mut self, range: Range<usize>, text: &str) {
        let grown = text.len() as isize - range.len() as isize;
        let moved = |at: usize| (at as isize + grown).max(0) as usize;
        let touched = |p: &Proposal| {
            let (from, to) = (p.start, p.start + p.old.len());
            if p.old.is_empty() {
                return range.start < from && from < range.end;
            }
            if self.kept.get(from..to) != Some(p.old.as_str()) {
                return false;
            }
            // (written on at the end of a last line that lines are put in after: still that line)
            let end = range.start == to && !p.old.ends_with('\n') && p.adds();
            range.start < to && range.end > from || range.is_empty() && from < range.start && (range.start < to || end)
        };
        let (mut inside, mut others): (Vec<Proposal>, Vec<Proposal>) =
            std::mem::take(&mut self.proposals).into_iter().partition(touched);
        inside.sort_by_key(|p| p.start);
        let span = inside.first().zip(inside.last()).map(|(first, last)| {
            (first.start.min(range.start), moved((last.start + last.old.len()).max(range.end)))
        });
        self.kept.replace_range(range.clone(), text);
        for p in &mut others {
            if p.start >= range.end {
                p.start = moved(p.start);
            } else if p.start > range.start {
                // (one with no passage left, in what's written over: after what's there now)
                p.start = range.start + text.len();
            }
        }
        if let Some((start, mut end)) = span {
            // (its line joined with the next: that line's its passage too, as whatever waits there makes it)
            let mut joined = String::new();
            let passage = self.kept[start..end].to_owned();
            if inside.iter().all(|p| p.old.ends_with('\n')) && !passage.is_empty() && !passage.ends_with('\n') {
                let from = end;
                end += self.kept[end..].find('\n').map_or(self.kept.len() - end, |n| n + 1);
                let mut there: Vec<Proposal> = Vec::new();
                while let Some(n) = others.iter().position(|p| from <= p.start && p.start < end) {
                    let p = others.remove(n);
                    end = end.max(p.start + p.old.len());
                    there.push(p);
                }
                there.sort_by_key(|p| std::cmp::Reverse((p.start, p.id)));
                joined = self.kept[from..end].to_owned();
                for p in there {
                    joined.replace_range(p.start - from..p.start - from + p.old.len(), &p.new);
                }
            }
            let old = self.kept[start..end].to_owned();
            let around: Option<Vec<(&str, &str)>> = inside.iter().map(Proposal::around).collect();
            let mut new = String::new();
            let mut put = |part: &str| {
                if !new.is_empty() && !new.ends_with('\n') && !part.is_empty() && !part.starts_with('\n') {
                    new.push('\n');
                }
                new.push_str(part);
            };
            match around {
                Some(around) => {
                    around.iter().for_each(|(before, _)| put(before));
                    put(&format!("{passage}{joined}"));
                    around.iter().for_each(|(_, after)| put(if old.is_empty() { after.trim_start_matches('\n') } else { after }));
                }
                None => {
                    for p in &inside {
                        match p.around() {
                            Some((before, after)) => [before, after].iter().for_each(|part| put(part)),
                            None => put(&p.new),
                        }
                    }
                    put(&joined);
                }
            }
            // (as it'd have it already: nothing to decide)
            let id = inside[0].id;
            if new != old {
                others.push(Proposal { id, old, new, start });
            }
            others.sort_by_key(|p| (p.start, p.id));
        }
        self.proposals = others;
    }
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
    /// bullet, its hang), never shown as typed (diaryeditor kept a bullet's - unseen on the caret's line too).
    pub marker: usize,
}

struct Patterns {
    inline: Vec<(Regex, Look, usize)>,
    link: Regex,
    md_link: Regex,
    url: Regex,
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
                (r(r"\*\*(?=\S)(.+?)(?<=\S)\*\*"), Look::Bold, 2),
                (
                    r(r"(?<![\w_])__(?=\S)(.+?)(?<=\S)__(?![\w_])"),
                    Look::Bold,
                    2,
                ),
                (
                    r(r"(?<![\w*])\*(?=[^\s*])(.+?)(?<=[^\s*])\*(?![\w*])"),
                    Look::Italic,
                    1,
                ),
                (
                    r(r"(?<![\w_])_(?=[^\s_])(.+?)(?<=[^\s_])_(?![\w_])"),
                    Look::Italic,
                    1,
                ),
                (r(r"~~(?=\S)(.+?)(?<=\S)~~"), Look::Strike, 2),
                (r(r"==(?=\S)(.+?)(?<=\S)=="), Look::Highlight, 2),
            ],
            link: r(r"\[\[([^\]|\n]+)(?:\|([^\]\n]*))?\]\]"),
            md_link: r(r"(?<!!)\[([^\]\n]+)\]\(([^)\s]+)\)"),
            url: r(r#"\bhttps?://[^\s<>"]+[^\s<>".,;:!?)]"#),
            reference: r(r"(?<![\w@])@(?:\{([^}\n]+)\}|([\w][\w.\-/]*[\w]|[\w]))"),
            item: r(r"^(\s*)([-*+•◦]|\d+[.)])(\s+)(?:\[([ xX])\]\s+)?"),
            heading: r(r"^(#{1,6})(\s+)"),
            rule: r(r"^\s*(-{3,}|\*{3,}|_{3,})\s*$"),
        }
    })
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

/// Each line of text as it reads (DiaryEditor._highlight), its code blocks found across lines. written(page) says
/// whether a [[link]]'s page has anything in it (else it's drawn as a new one).
pub fn line_looks(text: &str, written: &dyn Fn(&str) -> bool) -> Vec<LineLook> {
    let p = patterns();
    let mut out = Vec::new();
    let mut in_code = false;
    let mut in_item = false;
    for line in text.split('\n') {
        let mut spans: Vec<(Range<usize>, Look)> = Vec::new();
        let mut taken: Vec<Range<usize>> = Vec::new();
        let free = |taken: &[Range<usize>], r: &Range<usize>| {
            taken.iter().all(|t| r.end <= t.start || r.start >= t.end)
        };
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") {
            in_code = !in_code;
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
        for m in p.link.captures_iter(line).flatten() {
            let whole = m.get(0).unwrap().range();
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
            taken.push(whole);
        }
        for m in p.reference.find_iter(line).flatten() {
            let r = m.range();
            if r.start >= body && free(&taken, &r) {
                spans.push((r.clone(), Look::Ref));
                taken.push(r);
            }
        }
        for m in p.md_link.captures_iter(line).flatten() {
            let whole = m.get(0).unwrap().range();
            if whole.start < body || !free(&taken, &whole) {
                continue;
            }
            let label = m.get(1).unwrap().range();
            spans.push((whole.start..label.start, Look::Markup));
            spans.push((label.clone(), Look::Link));
            spans.push((label.end..whole.end, Look::Markup));
            taken.push(whole);
        }
        for m in p.url.find_iter(line).flatten() {
            let r = m.range();
            if r.start >= body && free(&taken, &r) {
                spans.push((r.clone(), Look::Link));
                taken.push(r);
            }
        }
        for (rx, look, side) in &p.inline {
            for m in rx.find_iter(line).flatten() {
                let r = m.range();
                if r.start < body || !free(&taken, &r) {
                    continue;
                }
                spans.push((r.start..r.start + side, Look::Markup));
                spans.push((r.start + side..r.end - side, *look));
                spans.push((r.end - side..r.end, Look::Markup));
                taken.push(r);
            }
        }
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
    for m in p.url.find_iter(line).flatten() {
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
/// (botmemory.doc_pages).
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

/// A page name as its notebook has it (recordstore.resolve_page): any case; / as :; aliases (Memory -> Home); else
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

/// The page a [[link]] in page goes to (recordstore.page_target): [[+Ideas]] its own sub-page, [[Name]] the page Name.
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

/// The page a [name](Other.md) link names, relative to here (recordstore.md_link_page): None for a web URL, one
/// leaving docs/, or one that isn't a .md file. (An absolute path is taken from its docs/ folder on, as the Python
/// does for a path that isn't on this machine.)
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
        assert_eq!(edit("one\n", "top\none\n", 0..0, "X"), both("Xone\n", "Xtop\none\n"));
        // The line they hang from deleted, or joined to the next.
        assert_eq!(edit("a\nb\nc\n", "a\nb\nnew\nc\n", 2..4, ""), both("a\nc\n", "a\nnew\nc\n"));
        assert_eq!(edit("a\nb\nc\n", "a\nb\nnew\nc\n", 3..4, ""), both("a\nbc\n", "a\nbc\nnew\n"));
        // A changed line joined to the next: the next stays, whichever's picked.
        assert_eq!(edit("a\nb\nc\n", "a\nB\nc\n", 3..4, ""), both("a\nbc\n", "a\nB\nc\n"));
        // Everything written over: every change waits together.
        assert_eq!(edit("a\nb\nc\n", "a\nB\nc\nd\n", 0..6, "new\n"), both("new\n", "B\nd\n"));
        // What an agent takes away written in: still to be taken away, or kept.
        assert_eq!(edit("a\nb\nc\n", "a\nc\n", 3..3, "!"), both("a\nb!\nc\n", "a\nc\n"));
        // Both take it away, or make it the same: nothing left to decide.
        let mut page = Tracked::new("a\nb\nc\n", "a\nc\n");
        page.replace(2..4, "");
        assert!(page.proposals.is_empty() && page.written() == "a\nc\n");
        let mut page = Tracked::new("a\nb\n", "a\nbig\n");
        page.replace(3..3, "ig");
        assert!(page.proposals.is_empty() && page.written() == "a\nbig\n");
    }

    /// Any edit at all to any page with any changes: nothing of the person's or the agent's goes, but what the person
    /// deleted, and what's saved reads back the same.
    #[test]
    fn no_edit_loses_a_change() {
        let mut seed = 7u64;
        let mut roll = |n: usize| {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            (seed >> 33) as usize % n
        };
        for _ in 0..20_000 {
            let lines = roll(5);
            let mut seen: String = (0..lines).map(|n| format!("{}\n", ["one", "two", "", "é", "one"][(n + roll(2)) % 5])).collect();
            if roll(3) == 0 {
                seen.pop();
            }
            let mut now: Vec<String> = seen.split('\n').map(str::to_owned).collect();
            for n in 0..roll(3) + 1 {
                let at = roll(now.len());
                match roll(3) {
                    0 => now.insert(at, format!("AGENT{n}")),
                    1 => now[at] = format!("AGENT{n}"),
                    _ if now.len() > 1 => drop(now.remove(at)),
                    _ => {}
                }
            }
            let now = now.join("\n");
            let mut page = Tracked::new(&seen, &now);
            assert_eq!(page.written(), now);
            for _ in 0..roll(4) + 1 {
                let bounds: Vec<usize> = (0..=page.kept.len()).filter(|i| page.kept.is_char_boundary(*i)).collect();
                let (a, b) = (bounds[roll(bounds.len())], bounds[roll(bounds.len())]);
                let range = if roll(2) == 0 { a..a } else { a.min(b)..a.max(b) };
                let mut kept = page.kept.clone();
                let text = ["x", "", "\n", "y\nz", "ü"][roll(5)];
                kept.replace_range(range.clone(), text);
                let before = page.written();
                page.replace(range.clone(), text);
                assert_eq!(page.kept, kept, "the person's text is what they made it");
                for word in ["AGENT0", "AGENT1", "AGENT2"] {
                    assert_eq!(page.written().contains(word), before.contains(word), "{seen:?} {now:?} {range:?} {text:?}\n{before:?}\n{page:?}");
                }
                let mut rejected = page.clone();
                rejected.decide_all(false);
                assert_eq!(rejected.kept, kept);
                let mut accepted = page.clone();
                accepted.decide_all(true);
                assert_eq!(accepted.kept, page.written(), "{page:?}");
                // (saved, and read again)
                let again = Tracked::new(&page.kept, &page.written());
                assert_eq!((&again.kept, again.written()), (&page.kept, page.written()));
                if roll(4) == 0 {
                    page = again;
                }
            }
        }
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
        assert_eq!(
            merge(base, "A\nb\nc\n", "A\nb\nc\n").as_deref(),
            Some("A\nb\nc\n")
        );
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
}
