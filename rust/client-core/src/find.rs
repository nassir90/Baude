//! Find in the chat (FindBar.region, chatfind.ChatFind): every match of what's typed in the chat's text, case ignored
//! (2000 at most), one the current one, stepped through with Enter / Shift+Enter (wrapping); the count "3 of 12",
//! "3 of 12+" while parts are undrawn, "No matches", "⏎ earlier" where the saved transcript may have it. The same
//! find serves the main chat, Meta, a side question, a subagent and Record's Read: each over its own texts.

use crate::copy::say;

/// The most matches found (ChatFind.MATCH_LIMIT).
pub const MATCH_LIMIT: usize = 2000;

/// One match: in which of the texts searched, and where (byte offsets into it).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Match {
    pub part: usize,
    pub start: usize,
    pub end: usize,
}

/// Every match of query in texts, case ignored, in order, at most MATCH_LIMIT.
pub fn find_all<'a>(texts: impl IntoIterator<Item = &'a str>, query: &str) -> Vec<Match> {
    find_upto(texts, query, MATCH_LIMIT)
}

/// Every match of query in texts, case ignored, in order, at most limit (a code tab's: 5000).
pub fn find_upto<'a>(texts: impl IntoIterator<Item = &'a str>, query: &str, limit: usize) -> Vec<Match> {
    let needle = fold(query).0;
    let mut out = Vec::new();
    if needle.is_empty() {
        return out;
    }
    for (part, text) in texts.into_iter().enumerate() {
        let (folded, map) = fold(text);
        let mut from = 0;
        while let Some(at) = folded[from..].find(&needle) {
            let start = from + at;
            let end = start + needle.len();
            out.push(Match {
                part,
                start: map[start],
                end: map[end],
            });
            if out.len() >= limit {
                return out;
            }
            from = end.max(start + 1);
            while !folded.is_char_boundary(from) {
                from += 1;
            }
        }
    }
    out
}

/// text lowercased, with each byte of it mapped back to where it came from in text (and one past the end).
fn fold(text: &str) -> (String, Vec<usize>) {
    let mut folded = String::with_capacity(text.len());
    let mut map = Vec::with_capacity(text.len() + 1);
    for (at, c) in text.char_indices() {
        for low in c.to_lowercase() {
            let before = folded.len();
            folded.push(low);
            map.extend(std::iter::repeat_n(at, folded.len() - before));
        }
    }
    map.push(text.len());
    (folded, map)
}

/// The one line selected in the chat, to start the find with (ChatFind._picked): none if it spans lines.
pub fn prefill(selected: Option<&str>) -> Option<String> {
    selected
        .filter(|text| !text.is_empty() && !text.contains('\n'))
        .map(str::to_owned)
}

/// What a find's count says.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Count {
    /// Nothing typed.
    Empty,
    NoMatches,
    /// Nothing in what's drawn, but earlier parts not drawn may have it: Enter looks through the saved transcript.
    Earlier,
    Searching,
    /// The current one (from 1) of how many; more: parts not drawn yet, or the limit reached.
    At {
        at: usize,
        total: usize,
        more: bool,
    },
}

impl Count {
    pub fn text(&self) -> String {
        match self {
            Self::Empty => String::new(),
            Self::NoMatches => say("find.no_matches", &[]),
            Self::Earlier => say("find.earlier", &[]),
            Self::Searching => say("find.searching", &[]),
            Self::At { at, total, more } => say(
                if *more {
                    "find.match_of_more"
                } else {
                    "find.match_of"
                },
                &[("at", (*at).into()), ("total", (*total).into())],
            ),
        }
    }
}

/// A find bar's state over one chat pane's texts.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Find {
    pub open: bool,
    pub query: String,
    pub matches: Vec<Match>,
    /// The current match, if any.
    pub current: Option<usize>,
    /// Parts of a long chat not drawn yet (their texts aren't searched till they are).
    pub undrawn: bool,
    /// A look through the saved transcript going on.
    pub searching: bool,
    /// What the matches were found in, to see whether it changed under them before a step.
    texts_seen: Vec<u64>,
}

fn hash(text: &str) -> u64 {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Find {
    /// Ctrl+F: shown, the one line selected put in.
    pub fn open(&mut self, selected: Option<&str>) {
        self.open = true;
        if let Some(text) = prefill(selected) {
            self.query = text;
        }
    }

    /// Esc or ×: shut, the shading gone.
    pub fn close(&mut self) {
        *self = Self::default();
    }

    /// Found again as typed (or as what's drawn changed); first: the first match at or after this one (the first in
    /// view), else the first.
    pub fn search(&mut self, texts: &[&str], query: &str, first: Option<usize>) {
        self.query = query.to_owned();
        self.matches = find_all(texts.iter().copied(), query);
        self.texts_seen = texts.iter().map(|t| hash(t)).collect();
        self.searching = false;
        self.current = (!self.matches.is_empty()).then(|| {
            first
                .and_then(|part| self.matches.iter().position(|m| m.part >= part))
                .unwrap_or(0)
        });
    }

    /// Enter (by 1) or Shift+Enter (by -1): the next match, wrapping; found again first, from the current one, if the
    /// texts changed under it (a reply still arriving).
    pub fn step(&mut self, texts: &[&str], by: isize) {
        if self.searching {
            return;
        }
        let stale = self.texts_seen.len() != texts.len()
            || texts
                .iter()
                .zip(&self.texts_seen)
                .any(|(t, h)| hash(t) != *h);
        if stale {
            let was = self.current.map(|i| self.matches[i]);
            let query = self.query.clone();
            self.search(texts, &query, None);
            if let Some(at) = was.and_then(|was| {
                self.matches
                    .iter()
                    .position(|m| m.part == was.part && m.start == was.start)
            }) {
                self.current = Some(at);
            }
        }
        if self.matches.is_empty() {
            return;
        }
        let n = self.matches.len() as isize;
        self.current = Some(match self.current {
            Some(i) => (i as isize + by).rem_euclid(n) as usize,
            None if by < 0 => (n - 1) as usize,
            None => 0,
        });
    }

    pub fn count(&self) -> Count {
        if self.query.is_empty() {
            return Count::Empty;
        }
        if self.searching {
            return Count::Searching;
        }
        match self.current {
            Some(i) => Count::At {
                at: i + 1,
                total: self.matches.len(),
                more: self.undrawn || self.matches.len() >= MATCH_LIMIT,
            },
            None if self.undrawn => Count::Earlier,
            None => Count::NoMatches,
        }
    }

    /// The matches in one part, and whether each is the current one: what's shaded there.
    pub fn in_part(&self, part: usize) -> impl Iterator<Item = (Match, bool)> + '_ {
        self.matches
            .iter()
            .enumerate()
            .filter(move |(_, m)| m.part == part)
            .map(|(i, m)| (*m, Some(i) == self.current))
    }

    pub fn current_match(&self) -> Option<Match> {
        self.current.map(|i| self.matches[i])
    }
}

/// "⏎ earlier": of the saved transcript's parts not drawn (oldest first, the last the nearest the drawn ones), the
/// nearest one before (by -1) or, stepping on (by 1), the oldest that has query; None if none has it.
pub fn nearest_undrawn<'a>(
    undrawn: impl IntoIterator<Item = &'a str>,
    query: &str,
    by: isize,
) -> Option<usize> {
    let needle = fold(query).0;
    if needle.is_empty() {
        return None;
    }
    let found: Vec<usize> = undrawn
        .into_iter()
        .enumerate()
        .filter(|(_, text)| fold(text).0.contains(&needle))
        .map(|(i, _)| i)
        .collect();
    if by < 0 {
        found.last().copied()
    } else {
        found.first().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_case_ignored_across_parts() {
        let texts = ["Hello there", "say HELLO", "nothing"];
        let found = find_all(texts, "hello");
        assert_eq!(found.len(), 2);
        assert_eq!(
            found[1],
            Match {
                part: 1,
                start: 4,
                end: 9
            }
        );
        assert_eq!(find_all(["ÉCOLE école"], "école").len(), 2);
    }

    #[test]
    fn steps_wrap_and_count() {
        let texts = ["a b a", "a"];
        let mut find = Find::default();
        find.open(Some("a"));
        find.search(&texts, "a", None);
        assert_eq!(find.count().text(), "1 of 3");
        find.step(&texts, -1);
        assert_eq!(find.count().text(), "3 of 3");
        find.step(&texts, 1);
        assert_eq!(find.current, Some(0));
        find.undrawn = true;
        assert_eq!(find.count().text(), "1 of 3+");
        find.search(&texts, "zzz", None);
        assert_eq!(find.count().text(), "⏎ earlier");
        find.undrawn = false;
        assert_eq!(find.count().text(), "No matches");
    }

    #[test]
    fn a_reply_arriving_is_searched_again_on_step() {
        let mut find = Find::default();
        find.search(&["x"], "x", None);
        find.step(&["x", "x and x"], 1);
        assert_eq!(find.matches.len(), 3);
        assert_eq!(find.current, Some(1));
    }

    #[test]
    fn only_one_line_prefills() {
        assert_eq!(prefill(Some("word")), Some("word".into()));
        assert_eq!(prefill(Some("two\nlines")), None);
        assert_eq!(
            nearest_undrawn(["has x", "no", "x again"], "X", -1),
            Some(2)
        );
    }
}
