//! A notebook's pages: their names (a sub-page is its parent's name, a colon, and its own), the
//! [[links]] between them, their headings (Org mode's moves), and where each one's file goes.

use crate::copy::say;
use std::{
    collections::{BTreeMap, HashSet},
    sync::LazyLock,
};

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use super::{HOME, base_name};

/// [[Page]] and [[Page|label]]: in a table [[Page\|label]], a bar there being a column's end without its \.
pub const LINK: &str = r"\[\[([^\]|\n]+?)(?:\\?\|([^\]\n]*))?\]\]";
pub static LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(LINK).unwrap());
/// A heading line: its #s and its words.
pub static HEADING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(#{1,6})\s+(.+?)\s*$").unwrap());
/// [label](address), not an image.
pub static MD_LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[([^\]\n]+)\]\(([^)\s]+)\)").unwrap());
/// An address as it's written in a line: not the full stop, or the * of what's bold, after it.
pub static URL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bhttps?://[^\s<>"]+[^\s<>".,;:!?)*_~]"#).unwrap());
/// + and what's typed after it, at the caret: +'s list of pages.
pub static LINKING_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|\s)\+([\w.\-:]*)$").unwrap());
/// An item of a list: its indent, its marker, the space after, its box.
pub static LIST_ITEM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\s*)([-*+]|\d+[.)])(\s+)(?:\[([ xX])\]\s+)?").unwrap());

fn fold(text: &str) -> String {
    text.nfc().collect::<String>().to_lowercase()
}

/// A page name as its notebook has it (any case; / as :), or the name made even if none matches (Home when blank).
pub fn resolve_page<'a>(name: &str, pages: impl IntoIterator<Item = &'a String> + Clone) -> String {
    let raw = name.trim();
    if !raw.is_empty() && pages.clone().into_iter().any(|p| p == raw) {
        return raw.into();
    }
    let norm = raw.replace('/', ":");
    let norm = norm.trim_matches(':');
    if norm.is_empty() || fold(norm) == fold(HOME) {
        return HOME.into();
    }
    let want = fold(norm);
    pages
        .clone()
        .into_iter()
        .find(|p| *p == norm)
        .or_else(|| pages.into_iter().find(|p| fold(p) == want))
        .cloned()
        .unwrap_or_else(|| norm.into())
}

/// The page a link in page goes to, as Zim has it: [[+Ideas]] its own sub-page (page:Ideas), [[Name]] and [[:Name]]
/// the page Name.
pub fn page_target<'a>(
    page: &str,
    target: &str,
    pages: impl IntoIterator<Item = &'a String> + Clone,
) -> String {
    let target = target.trim();
    if let Some(rest) = target.strip_prefix('+') {
        let rest = rest.trim().replace('/', ":");
        let rest = rest.trim_matches(':');
        let base = if page.is_empty() {
            HOME.to_string()
        } else {
            resolve_page(page, pages.clone())
        };
        let candidate = if rest.is_empty() {
            base
        } else {
            format!("{base}:{rest}")
        };
        return resolve_page(&candidate, pages);
    }
    resolve_page(target, pages)
}

/// How a link in page to target is written: +Ideas for one of its own sub-pages, else target's name.
pub fn page_link(page: &str, target: &str) -> String {
    match target.strip_prefix(page).and_then(|r| r.strip_prefix(':')) {
        Some(own) => format!("+{own}"),
        None => target.into(),
    }
}

/// pages with moved's renamed ({old: new}) and every [[link]] to any of them following.
pub fn relinked_pages(
    pages: &BTreeMap<String, String>,
    moved: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let names: Vec<String> = pages.keys().cloned().collect();
    pages
        .iter()
        .map(|(here, text)| {
            let there = moved.get(here).unwrap_or(here);
            let text = LINK_RE.replace_all(text, |m: &regex::Captures| {
                let to = page_target(here, &m[1], &names);
                let Some(new) = moved.get(&to) else {
                    return m[0].to_string();
                };
                let written = if m[1].trim().starts_with('+') {
                    page_link(there, new)
                } else {
                    new.clone()
                };
                match m.get(2) {
                    // (its bar as it was written: a table's keeps its \)
                    Some(_) => format!("[[{written}{}", &m[0][m.get(1).unwrap().end() - m.get(0).unwrap().start()..]),
                    None => format!("[[{written}]]"),
                }
            });
            (there.clone(), text.into_owned())
        })
        .collect()
}

pub use baude_notesync::short_page;

/// The lines in ``` fences (their fences too).
fn fenced(lines: &[&str]) -> HashSet<usize> {
    let mut out = HashSet::new();
    let mut open: Option<(usize, String)> = None;
    for (n, line) in lines.iter().enumerate() {
        let t = line.trim_start();
        let fence: String = t.chars().take_while(|c| *c == '`' || *c == '~').collect();
        match &open {
            Some((_, mark)) => {
                out.insert(n);
                if fence.len() >= mark.len()
                    && fence.starts_with(&mark[..1])
                    && t[fence.len()..].trim().is_empty()
                {
                    open = None;
                }
            }
            None if fence.len() >= 3
                && fence.chars().all(|c| c == fence.chars().next().unwrap()) =>
            {
                out.insert(n);
                open = Some((n, fence));
            }
            None => {}
        }
    }
    out
}

/// Each line's heading level, as the notes draw headings: 0 if it isn't one (nor is a # in a code fence).
pub fn heading_levels(lines: &[&str]) -> Vec<usize> {
    let code = fenced(lines);
    lines
        .iter()
        .enumerate()
        .map(|(n, line)| {
            if code.contains(&n) {
                return 0;
            }
            let hashes = line.chars().take_while(|c| *c == '#').count();
            if (1..=6).contains(&hashes) && line[hashes..].starts_with(char::is_whitespace) {
                hashes
            } else {
                0
            }
        })
        .collect()
}

/// The line after the heading at's subtree: the next heading no deeper than it, or the end.
pub fn subtree_end(levels: &[usize], at: usize) -> usize {
    (at + 1..levels.len())
        .find(|&i| levels[i] > 0 && levels[i] <= levels[at])
        .unwrap_or(levels.len())
}

/// The heading on line at and all under it swapped with its sibling above (by < 0) or below, as Org's M-up and M-down:
/// (the new lines, from, to: the lines replaced; the heading's new line), or None if there's no sibling that way.
pub fn swap_with_sibling(
    lines: &[&str],
    at: usize,
    by: i32,
) -> Option<(Vec<String>, usize, usize, usize)> {
    let levels = heading_levels(lines);
    let (level, end) = (levels[at], subtree_end(&levels, at));
    let (one, two, three) = if by > 0 {
        if end >= lines.len() || levels[end] != level {
            return None;
        }
        (at, end, subtree_end(&levels, end))
    } else {
        let mut above = at as isize - 1;
        while above >= 0 && (levels[above as usize] == 0 || levels[above as usize] > level) {
            above -= 1;
        }
        if above < 0 || levels[above as usize] != level {
            return None;
        }
        (above as usize, at, end)
    };
    let text_end = |start: usize, mut stop: usize| {
        while stop > start + 1 && lines[stop - 1].trim().is_empty() {
            stop -= 1;
        }
        stop
    };
    let (first, second) = (text_end(one, two), text_end(two, three));
    let new: Vec<String> = [
        &lines[two..second],
        &lines[first..two],
        &lines[one..first],
        &lines[second..three],
    ]
    .concat()
    .into_iter()
    .map(String::from)
    .collect();
    let moved = if by > 0 {
        one + (second - two) + (two - first)
    } else {
        one
    };
    Some((new, one, three, moved))
}

/// A list item's line, as the notes write one (its marker after any indent: - * + • ◦, or 1. 1)): its indent; None if
/// it isn't one.
fn item_indent(line: &str) -> Option<usize> {
    let text = line.trim_start();
    let indent = line.len() - text.len();
    let bullet = ["- ", "* ", "+ ", "• ", "◦ "].iter().any(|m| text.starts_with(m));
    let digits = text.chars().take_while(char::is_ascii_digit).count();
    let numbered = digits > 0 && (text[digits..].starts_with(". ") || text[digits..].starts_with(") "));
    (bullet || numbered).then_some(indent)
}

/// The first line of the list item line at is in (its own, or one it's continued on), if it's in one.
pub fn list_item_start(lines: &[&str], at: usize) -> Option<usize> {
    let mut start = at;
    loop {
        if item_indent(lines[start]).is_some() {
            return Some(start);
        }
        if start == 0 || lines[start].trim().is_empty() || !lines[start].starts_with([' ', '\t']) {
            return None;
        }
        start -= 1;
    }
}

/// The list item line at is in, and all under it (its continuations, the items nested in it), swapped with its sibling
/// above (by < 0) or below, as Org's M-up and M-down on an item: (the new lines, from,
/// to: the lines replaced; line at's new line), or None if it isn't in an item or there's no sibling that way.
pub fn swap_list_item(lines: &[&str], at: usize, by: i32) -> Option<(Vec<String>, usize, usize, usize)> {
    let start = list_item_start(lines, at)?;
    let indent = item_indent(lines[start])?;
    let deeper = |line: &str| match item_indent(line) {
        Some(i) => i > indent,
        None => !line.trim().is_empty() && line.len() - line.trim_start().len() > indent,
    };
    let end_of = |first: usize| (first + 1..lines.len()).find(|&i| !deeper(lines[i])).unwrap_or(lines.len());
    let end = end_of(start);
    let own = |a: usize, b: usize| lines[a..b].iter().map(|l| l.to_string());
    if by > 0 {
        if end >= lines.len() || item_indent(lines[end]) != Some(indent) {
            return None;
        }
        let next_end = end_of(end);
        let new = own(end, next_end).chain(own(start, end)).collect();
        Some((new, start, next_end, at + (next_end - end)))
    } else {
        let above = (0..start).rev().find(|&i| !deeper(lines[i]))?;
        if item_indent(lines[above]) != Some(indent) {
            return None;
        }
        let new = own(start, end).chain(own(above, start)).collect();
        Some((new, above, end, at - (start - above)))
    }
}

/// The headings on rows one level deeper (by > 0: a # more) or shallower, as Org's M-left and M-right: the new lines,
/// or None if one would go past 1 to 6 (nothing's done then).
pub fn shift_headings(lines: &[&str], rows: &[usize], by: i32) -> Option<Vec<String>> {
    let levels = heading_levels(lines);
    if rows.iter().any(|&r| levels[r] == 0 || !(1..=6).contains(&(levels[r] as i32 + by))) {
        return None;
    }
    Some(
        lines
            .iter()
            .enumerate()
            .map(|(i, line)| match (rows.contains(&i), by > 0) {
                (true, true) => format!("#{line}"),
                (true, false) => line[1..].to_owned(),
                _ => line.to_string(),
            })
            .collect(),
    )
}

/// What a # at byte at of a line asks GitHub's list for, the line typed as far as the caret (before); None if it asks
/// for nothing: it isn't at the line's start (past its quote and list marks) or after a space or
/// an opening bracket (C#, an address's, &#39;); a space or another # follows it (a heading's); it's in a heading; or
/// it's a number and a space after it (#1 priority: said, and on to what's next).
pub fn issue_query(before: &str, at: usize) -> Option<String> {
    let rest = before.get(at + 1..)?;
    let opened = before[..at].chars().next_back().is_none_or(|c| c.is_whitespace() || "([{<".contains(c));
    if !opened || rest.starts_with(char::is_whitespace) || rest.starts_with('#') {
        return None;
    }
    let lead = issue_lead(before);
    let heading = {
        let from = &before[lead..];
        let hashes = from.chars().take_while(|c| *c == '#').count();
        (1..=6).contains(&hashes) && from[hashes..].starts_with(char::is_whitespace)
    };
    let digits = rest.chars().take_while(char::is_ascii_digit).count();
    if (at > lead && heading) || (digits > 0 && rest[digits..].starts_with(char::is_whitespace)) {
        return None;
    }
    Some(rest.to_owned())
}

/// Where a line's text starts past its quote marks, its list marker and a task's box: a #
/// there is first on its line.
fn issue_lead(line: &str) -> usize {
    let mut at = line.len() - line.trim_start().len();
    while line[at..].starts_with('>') {
        at += 1;
        at += line[at..].len() - line[at..].trim_start().len();
    }
    let rest = &line[at..];
    let marker = if rest.starts_with(['-', '*', '+']) {
        1
    } else {
        let digits = rest.chars().take_while(char::is_ascii_digit).count();
        if digits > 0 && rest[digits..].starts_with(['.', ')']) { digits + 1 } else { 0 }
    };
    if marker > 0 && rest[marker..].starts_with(char::is_whitespace) {
        at += marker;
        at += line[at..].len() - line[at..].trim_start().len();
        let boxed = &line[at..];
        if boxed.len() >= 3 && boxed.starts_with('[') && matches!(&boxed[1..3], " ]" | "x]" | "X]") && boxed[3..].starts_with(char::is_whitespace) {
            at += 3;
            at += line[at..].len() - line[at..].trim_start().len();
        }
    }
    at
}

/// One page +'s list offers: its name, how a link from the page being written goes to it (page_link: +Ideas for a
/// sub-page), what it is (Sub-page, Page, New sub-page), and its first words.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PageItem {
    pub name: String,
    pub link: String,
    pub what: String,
    pub summary: String,
}

/// What +'s list lists for what's typed after the + on page: its own sub-pages first, then
/// the notebook's other pages (those with something on them, and Home), each word typed found in the name in any
/// order; last, a new sub-page of that name while no page is named it, in any case.
pub fn link_items(pages: &BTreeMap<String, String>, page: &str, query: &str) -> Vec<PageItem> {
    let words: Vec<String> = query.to_lowercase().replace(':', " ").split_whitespace().map(str::to_owned).collect();
    let names: Vec<&String> =
        pages.iter().filter(|(n, text)| (!text.trim().is_empty() || n.as_str() == HOME) && n.as_str() != page).map(|(n, _)| n).collect();
    let mine = format!("{page}:");
    let mut found: Vec<&String> = names.iter().copied().filter(|n| words.iter().all(|w| n.to_lowercase().contains(w.as_str()))).collect();
    found.sort_by_key(|n| (!n.starts_with(&mine), n.matches(':').count(), n.to_lowercase()));
    let summary = |n: &str| {
        pages
            .get(n)
            .and_then(|text| {
                text.lines()
                    .map(|l| l.trim().trim_start_matches(['#', '>', '-', '*', '+', ' ']).trim())
                    .find(|l| !l.is_empty())
                    .map(|l| l.chars().take(60).collect())
            })
            .unwrap_or_else(|| say("record.page_empty", &[]))
    };
    let mut items: Vec<PageItem> = found
        .iter()
        .map(|n| PageItem {
            name: n.to_string(),
            link: page_link(page, n),
            what: if n.starts_with(&mine) { say("record.sub_page", &[]) } else { say("record.page", &[]) },
            summary: summary(n),
        })
        .collect();
    let named = !query.is_empty()
        && query.split(':').all(|part| {
            part.chars().next().is_some_and(|c| c.is_alphanumeric() || c == '_')
                && part.chars().all(|c| c.is_alphanumeric() || "_.-".contains(c))
        });
    if named {
        let new = page_target(page, &format!("+{query}"), pages.keys());
        if !pages.keys().any(|n| n.eq_ignore_ascii_case(&new)) {
            items.push(PageItem {
                name: new,
                link: format!("+{query}"),
                what: say("record.new_sub_page", &[]),
                summary: say("record.sub_page_of", &[("page", short_page(page).to_string().into())]),
            });
        }
    }
    items
}

/// An Org mode key on a page (Alt and an arrow; Shift too): which.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OrgKey {
    Up,
    Down,
    Left,
    Right,
}

/// What an Org key does to a page's text: the bytes from head to tail (counted from the end) put, the caret then at
/// caret (a byte of the new text). Only what differs, so it undoes as one step and the rest stays where it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OrgEdit {
    pub head: usize,
    pub tail: usize,
    pub put: String,
    pub caret: usize,
}

/// Alt and an arrow on a heading or a list item, as Org mode's, both heads': Up or Down, the
/// heading (all under it going along) or the item (and what's nested in it) past its sibling that way; Left or Right,
/// the heading's level (every heading's in the selection) one up or down; Shift too, its children's with it. value the
/// page's text, cursor and picked (a selection) bytes of it. None: not one of these where it applies (the box's own,
/// as ever); Some(None): one, with nothing to do (no sibling that way, a level past 1 to 6).
pub fn org_key(value: &str, cursor: usize, picked: Option<std::ops::Range<usize>>, key: OrgKey, shift: bool) -> Option<Option<OrgEdit>> {
    let lines: Vec<&str> = value.split('\n').collect();
    let line_of = |byte: usize| value[..byte.min(value.len())].matches('\n').count();
    let at = line_of(cursor);
    let column = cursor - value[..cursor.min(value.len())].rfind('\n').map_or(0, |n| n + 1);
    let levels = heading_levels(&lines);
    // (the new lines, the caret's line and column)
    let moved: Option<(Vec<String>, usize, usize)> = match key {
        OrgKey::Up | OrgKey::Down if !shift => {
            let by = if key == OrgKey::Up { -1 } else { 1 };
            let swapped = if levels[at] > 0 {
                swap_with_sibling(&lines, at, by)
            } else if list_item_start(&lines, at).is_some() {
                swap_list_item(&lines, at, by)
            } else {
                return None;
            };
            swapped.map(|(new, from, to, now)| {
                let whole: Vec<String> =
                    lines[..from].iter().map(|l| l.to_string()).chain(new).chain(lines[to..].iter().map(|l| l.to_string())).collect();
                (whole, now, column)
            })
        }
        OrgKey::Left | OrgKey::Right => {
            let rows: Vec<usize> = if shift {
                if levels[at] == 0 { vec![] } else { (at..subtree_end(&levels, at)).filter(|&i| levels[i] > 0).collect() }
            } else if let Some(range) = picked.filter(|r| r.start < r.end) {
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
                return None;
            }
            let by = if key == OrgKey::Right { 1 } else { -1 };
            let column = if rows.contains(&at) { (column as i32 + by).max(0) as usize } else { column };
            shift_headings(&lines, &rows, by).map(|new| (new, at, column))
        }
        _ => return None,
    };
    let Some((new, line, column)) = moved else { return Some(None) };
    let text = new.join("\n");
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
    Some(Some(OrgEdit { head, tail, put, caret }))
}

/// A name as one part of a path: what a file's name can't hold goes from it.
pub fn file_part(name: &str) -> String {
    let clean: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || (c as u32) < 0x20 {
                '-'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim_matches(|c| c == ' ' || c == '.');
    let mut out = String::new();
    for c in clean.chars() {
        if out.len() + c.len_utf8() > 200 {
            break;
        }
        out.push(c);
    }
    if out.is_empty() {
        say("record.untitled", &[])
    } else {
        out
    }
}

/// path, or with a number if taken has it already (on a Mac's disk, Plans and plans are one file).
pub fn fresh_path(path: &str, taken: &mut HashSet<String>) -> String {
    let (mut out, mut n) = (path.to_string(), 1);
    while taken.contains(&fold(&out)) {
        n += 1;
        out = format!("{path} ({n})");
    }
    taken.insert(fold(&out));
    out
}

/// Something with pages that has a folder of its own (a notebook).
pub trait Paged {
    fn id(&self) -> &str;
    fn name(&self) -> &str;
    fn host(&self) -> Option<&str>;
    fn page_names(&self) -> Vec<&String>;
}

/// A folder's name for each notebook, {its id: the name}, no two the same.
pub fn book_folders<P: Paged>(notebooks: &[P]) -> BTreeMap<String, String> {
    let key = |n: &P| {
        (
            n.host().unwrap_or("").to_string(),
            fold(&file_part(&base_name(n.name()))),
        )
    };
    let keys: Vec<_> = notebooks.iter().map(key).collect();
    let mut taken = HashSet::new();
    notebooks
        .iter()
        .map(|n| {
            let twins = keys.iter().filter(|k| **k == key(n)).count() > 1;
            let base = file_part(&base_name(n.name()));
            let name = if twins {
                format!("{base} ({})", n.id())
            } else {
                base
            };
            (n.id().to_string(), fresh_path(&name, &mut taken))
        })
        .collect()
}

/// Where each page's file goes (the mirrored pages, the export): {(its notebook's id, its name): a relative path}, a
/// sub-page in a folder named for its parent, another host's in hosts/<its name>/.
pub fn page_paths<P: Paged>(notebooks: &[P]) -> BTreeMap<(String, String), String> {
    let (mut taken, mut out, books) = (HashSet::new(), BTreeMap::new(), book_folders(notebooks));
    for n in notebooks {
        let mut names = n.page_names();
        names.sort();
        for name in names {
            let mut folder = books[n.id()].clone();
            if let Some(host) = n.host() {
                let host = if host.is_empty() {
                    "host".into()
                } else {
                    file_part(host)
                };
                folder = format!("hosts/{host}/{folder}");
            }
            let parts: Vec<String> = name.split(':').map(file_part).collect();
            let path = fresh_path(&format!("{folder}/{}", parts.join("/")), &mut taken);
            out.insert((n.id().to_string(), name.clone()), format!("{path}.md"));
        }
    }
    out
}

/// The headings of a page, (level, words), in order: its outline.
pub fn headings(text: &str) -> Vec<(usize, String)> {
    let lines: Vec<&str> = text.lines().collect();
    heading_levels(&lines)
        .into_iter()
        .zip(&lines)
        .filter(|(level, _)| *level > 0)
        .map(|(level, line)| (level, line[level..].trim().to_string()))
        .collect()
}

/// The pages a page's text links to, as the notebook names them.
pub fn links_of(page: &str, text: &str, pages: &[String]) -> Vec<String> {
    LINK_RE
        .captures_iter(text)
        .filter(|m| !m[1].trim_start().starts_with('@'))
        .map(|m| page_target(page, &m[1], pages))
        .collect()
}

static TO_LEARN_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?mi)^#{{1,6}}\s+{}\s*$",
        regex::escape(super::TO_LEARN)
    ))
    .unwrap()
});

/// A page with term listed under its To learn heading (made at the end if there's none).
pub fn add_to_learn(text: &str, term: &str) -> String {
    let Some(m) = TO_LEARN_RE.find(text) else {
        let sep = if text.trim().is_empty() { "" } else { "\n\n" };
        return format!("{}{sep}## {}\n- {term}\n", text.trim_end(), super::TO_LEARN);
    };
    let next = HEADING_RE
        .find_at(text, m.end())
        .filter(|n| n.start() > m.end());
    let at = next.map_or(text.len(), |n| n.start());
    let before = text[..at].trim_end_matches('\n');
    format!(
        "{before}\n- {term}\n{}",
        if next.is_some() {
            format!("\n{}", &text[at..])
        } else {
            String::new()
        }
    )
}

/// A page without its To learn list: what's on it isn't known yet.
pub fn without_to_learn(text: &str) -> String {
    let Some(m) = TO_LEARN_RE.find(text) else {
        return text.into();
    };
    let next = HEADING_RE
        .find_at(text, m.end())
        .filter(|n| n.start() > m.end());
    format!(
        "{}{}",
        &text[..m.start()],
        next.map_or("", |n| &text[n.start()..])
    )
}

/// What ⌘K and @ find in the notes: every notebook, the open one first, and each one's pages
/// (Home first, then by name), a page's or a notebook's logo before it. The open notebook's pages go by their names
/// (Spec), another's by its notebook's and its own (Garden/Spec); a notebook says how many pages it has.
pub fn notes_items(books: &[&super::store::Notebook], current: Option<&str>) -> Vec<crate::ref_search::RefItem> {
    use crate::ref_search::{RefItem, RefTarget};
    let item = |surface: String, kind: &str, what: &str, summary: String, place: String| RefItem {
        surface,
        canonical: String::new(),
        icon: Some(kind.to_owned()),
        what: what.to_owned(),
        summary,
        place,
        tip: None,
        at: None,
        faint: false,
        label: None,
        host: String::new(),
        target: RefTarget::Name { kind: kind.to_owned(), found: None },
    };
    let mine = |b: &&&super::store::Notebook| current.is_some_and(|c| b.id == c);
    let mut out = Vec::new();
    for book in books.iter().filter(mine).chain(books.iter().filter(|b| !mine(b))) {
        let name = book.full_name();
        let own = current.is_some_and(|c| book.id == c);
        let mut pages: Vec<&String> = book.pages.keys().collect();
        pages.sort_by_key(|p| (p.as_str() != HOME, p.to_lowercase()));
        for page in &pages {
            let surface = if own { (*page).clone() } else { format!("{name}/{page}") };
            out.push(item(surface, "page", &say("record.page", &[]), name.clone(), name.clone()));
        }
        let n = pages.len();
        out.push(item(name.clone(), "notebook", &say("record.book", &[]), say("record.page_count", &[("n", n.into())]), String::new()));
    }
    out
}

/// A note ⌘K or @ found (notes_items): a notebook, or a page of one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NoteRef {
    Notebook(String),
    Page { notebook: String, page: String },
}

/// Which notebook or page a notes_items item is (its notebook's id), or None if it's not one (or not there now).
pub fn note_of(item: &crate::ref_search::RefItem, books: &[&super::store::Notebook], current: Option<&str>) -> Option<NoteRef> {
    let crate::ref_search::RefTarget::Name { kind, .. } = &item.target else { return None };
    match kind.as_str() {
        "notebook" => books.iter().find(|b| b.full_name() == item.surface).map(|b| NoteRef::Notebook(b.id.clone())),
        "page" => {
            if let Some(own) = current.and_then(|c| books.iter().find(|b| b.id == c))
                && own.pages.contains_key(&item.surface)
            {
                return Some(NoteRef::Page { notebook: own.id.clone(), page: item.surface.clone() });
            }
            // (another's: its notebook's name, then the page's; the notebook's name the longest that fits)
            books
                .iter()
                .filter_map(|b| {
                    let page = item.surface.strip_prefix(&b.full_name())?.strip_prefix('/')?;
                    b.pages.contains_key(page).then(|| (b.full_name().len(), NoteRef::Page { notebook: b.id.clone(), page: page.to_owned() }))
                })
                .max_by_key(|(n, _)| *n)
                .map(|(_, r)| r)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn notes_items_and_back() {
        use super::super::store::Notebook;
        let book = |id: &str, name: &str, pages: &[&str]| {
            let mut b: Notebook = serde_json::from_str("{}").unwrap();
            b.id = id.into();
            b.name = name.into();
            b.pages = pages.iter().map(|p| (p.to_string(), String::new())).collect();
            b
        };
        let (physics, garden) = (book("p", "Physics", &["Home", "Waves", "Waves:Interference"]), book("g", "Garden", &["Home", "Spec"]));
        let books = [&garden, &physics];
        let items = notes_items(&books, Some("p"));
        let surfaces: Vec<&str> = items.iter().map(|i| i.surface.as_str()).collect();
        assert_eq!(surfaces, ["Home", "Waves", "Waves:Interference", "Physics", "Garden/Home", "Garden/Spec", "Garden"]);
        assert_eq!(items[3].summary, "3 pages");
        assert_eq!(note_of(&items[1], &books, Some("p")), Some(NoteRef::Page { notebook: "p".into(), page: "Waves".into() }));
        assert_eq!(note_of(&items[5], &books, Some("p")), Some(NoteRef::Page { notebook: "g".into(), page: "Spec".into() }));
        assert_eq!(note_of(&items[6], &books, Some("p")), Some(NoteRef::Notebook("g".into())));
    }
    #[test]
    fn a_hash_asks_for_github_only_where_it_starts_a_word() {
        assert_eq!(issue_query("see #12", 4).as_deref(), Some("12"));
        assert_eq!(issue_query("#fix", 0).as_deref(), Some("fix"));
        assert_eq!(issue_query("- [ ] #3", 6).as_deref(), Some("3"));
        assert_eq!(issue_query("C#", 1), None);
        assert_eq!(issue_query("# Title", 0), None);
        assert_eq!(issue_query("## Title #x", 9), None);
        assert_eq!(issue_query("#1 priority", 0), None);
    }

    #[test]
    fn a_plus_lists_the_pages_its_own_first_then_a_new_one() {
        let pages: BTreeMap<String, String> = [
            ("Home", "home"),
            ("Waves", "Waves carry energy."),
            ("Waves:Interference", "Two waves add up."),
            ("Light", "## Photons"),
            ("Empty", ""),
        ]
        .into_iter()
        .map(|(a, b)| (a.to_owned(), b.to_owned()))
        .collect();
        let items = link_items(&pages, "Waves", "");
        let names: Vec<&str> = items.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["Waves:Interference", "Home", "Light"]);
        assert_eq!(items[0].link, "+Interference");
        assert_eq!(items[2].summary, "Photons");
        let new = link_items(&pages, "Waves", "Beats");
        assert_eq!(new.last().map(|i| (i.name.as_str(), i.what.as_str())), Some(("Waves:Beats", "New sub-page")));
    }

    #[test]
    fn a_list_item_moves_past_its_sibling_with_what_is_under_it() {
        let lines = ["- one", "  - one.a", "- two", "- three"];
        let (new, from, to, at) = swap_list_item(&lines, 0, 1).unwrap();
        assert_eq!((new, from, to, at), (vec!["- two".into(), "- one".into(), "  - one.a".into()], 0, 3, 1));
        let (new, from, to, at) = swap_list_item(&lines, 3, -1).unwrap();
        assert_eq!((new, from, to, at), (vec!["- three".into(), "- two".into()], 2, 4, 2));
        assert!(swap_list_item(&lines, 0, -1).is_none());
        assert!(swap_list_item(&["text", "- one"], 0, 1).is_none());
        assert_eq!(list_item_start(&["• one", "  more"], 1), Some(0));
    }

    #[test]
    fn org_keys_move_a_heading_past_its_sibling_and_change_its_level() {
        let text = "# One\nbody\n# Two\nmore";
        let edit = org_key(text, 2, None, OrgKey::Down, false).unwrap().unwrap();
        let new = format!("{}{}{}", &text[..edit.head], edit.put, &text[text.len() - edit.tail..]);
        assert_eq!(new, "# Two\nmore\n# One\nbody");
        assert_eq!(&new[edit.caret..edit.caret + 3], "One");
        let edit = org_key(text, 0, None, OrgKey::Right, false).unwrap().unwrap();
        assert_eq!(format!("{}{}{}", &text[..edit.head], edit.put, &text[text.len() - edit.tail..]), "## One\nbody\n# Two\nmore");
        assert_eq!(org_key(text, 0, None, OrgKey::Up, false), Some(None));
        assert_eq!(org_key("plain", 0, None, OrgKey::Up, false), None);
    }

    #[test]
    fn headings_go_a_level_deeper_or_shallower_within_one_to_six() {
        let lines = ["# Top", "text", "## Sub"];
        assert_eq!(shift_headings(&lines, &[0, 2], 1).unwrap(), vec!["## Top", "text", "### Sub"]);
        assert_eq!(shift_headings(&lines, &[2], -1).unwrap(), vec!["# Top", "text", "# Sub"]);
        assert!(shift_headings(&lines, &[0], -1).is_none());
        assert!(shift_headings(&lines, &[1], 1).is_none());
    }

    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn links_resolve_as_zim_has_them() {
        let pages = names(&["Home", "Ideas", "Ideas:Later"]);
        assert_eq!(page_target("Ideas", "+Later", &pages), "Ideas:Later");
        assert_eq!(page_target("Home", "ideas", &pages), "Ideas");
        assert_eq!(page_target("Home", "Ideas/later", &pages), "Ideas:Later");
        assert_eq!(page_target("Home", " home ", &pages), "Home");
        assert_eq!(page_target("Home", "New one", &pages), "New one");
        assert_eq!(page_link("Ideas", "Ideas:Later"), "+Later");
        assert_eq!(short_page("Ideas:Later"), "Later");
    }

    #[test]
    fn renames_relink() {
        let pages: BTreeMap<String, String> = [
            (
                "Home".to_string(),
                "see [[Ideas]] and [[Ideas:Later|soon]]\n| [[Ideas\\|a plan]] |".to_string(),
            ),
            ("Ideas".to_string(), "[[+Later]]".to_string()),
            ("Ideas:Later".to_string(), String::new()),
        ]
        .into();
        let moved: BTreeMap<String, String> = [
            ("Ideas".into(), "Plans".into()),
            ("Ideas:Later".into(), "Plans:Later".into()),
        ]
        .into();
        let out = relinked_pages(&pages, &moved);
        assert_eq!(out["Home"], "see [[Plans]] and [[Plans:Later|soon]]\n| [[Plans\\|a plan]] |");
        assert_eq!(out["Plans"], "[[+Later]]");
        assert!(out.contains_key("Plans:Later"));
    }

    #[test]
    fn headings_swap_as_org() {
        let lines = ["# A", "a", "", "# B", "b", "## B1", "# C"];
        let (new, from, to, at) = swap_with_sibling(&lines, 3, -1).unwrap();
        assert_eq!((from, to, at), (0, 6, 0));
        assert_eq!(new, ["# B", "b", "## B1", "", "# A", "a"]);
        assert!(swap_with_sibling(&lines, 5, 1).is_none());
        assert_eq!(
            heading_levels(&["```", "# no", "```", "# yes"]),
            [0, 0, 0, 1]
        );
    }

    struct N(&'static str, &'static str, Vec<String>);
    impl Paged for N {
        fn id(&self) -> &str {
            self.0
        }
        fn name(&self) -> &str {
            self.1
        }
        fn host(&self) -> Option<&str> {
            None
        }
        fn page_names(&self) -> Vec<&String> {
            self.2.iter().collect()
        }
    }

    #[test]
    fn files_never_clash() {
        let books = [
            N("a", "Plans", names(&["Home", "Ideas:Later"])),
            N("b", "plans", names(&["Home"])),
        ];
        let paths = page_paths(&books);
        assert_eq!(
            paths[&("a".into(), "Ideas:Later".into())],
            "Plans (a)/Ideas/Later.md"
        );
        assert_eq!(paths[&("b".into(), "Home".into())], "plans (b)/Home.md");
        assert_eq!(file_part("a/b: c."), "a-b- c");
    }

    #[test]
    fn to_learn_gathers() {
        let once = add_to_learn("Notes\n", "the platform");
        assert_eq!(once, "Notes\n\n## To learn\n- the platform\n");
        assert_eq!(
            add_to_learn(&once, "SLOs"),
            "Notes\n\n## To learn\n- the platform\n- SLOs\n"
        );
        assert_eq!(
            add_to_learn("## To learn\n- a\n\n# B\nb", "c"),
            "## To learn\n- a\n- c\n\n# B\nb"
        );
        assert_eq!(without_to_learn("x\n## To learn\n- a\n# B\n"), "x\n# B\n");
    }
}
