//! The lists over a box as it's written in, by its caret: a mark's (@ names; in a notebook + pages and # issues) and
//! the / commands'. When one comes up, what it's asked for as the word goes on, its pick, and what a pick writes; how
//! it's drawn is each frontend's.

use std::{ops::Range, sync::Arc};

use crate::{
    ref_search::{self, RefItem},
    slash::{self, Command},
};

/// What a mark's list has: the names found, best first, how many matched, and out of how many.
pub struct Found {
    pub items: Vec<RefItem>,
    pub matched: usize,
    pub total: usize,
}

impl Found {
    /// All there are, each one shown.
    pub fn all(items: Vec<RefItem>) -> Self {
        let n = items.len();
        Self { items, matched: n, total: n }
    }
}

/// A mark's list, up while its word's being typed.
#[derive(Clone, Default, PartialEq)]
pub struct MarkList {
    pub mark: char,
    /// Its mark's byte in the box.
    pub at: usize,
    /// What's typed after it, once it's been searched for.
    pub typed: Option<String>,
    /// Searched again at the next look, though nothing more is typed: there are other names now.
    pub refresh: bool,
    pub items: Arc<Vec<RefItem>>,
    pub matched: usize,
    pub total: usize,
    pub pick: usize,
    /// The arrows have moved the pick: Enter takes it, even past a space.
    pub moved: bool,
}

/// What following a list came to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Followed {
    /// As it was.
    Same,
    /// Searched: a list just come up, more or less typed in one, or the same again over other names.
    Begun,
    Typed,
    Refreshed,
}

impl MarkList {
    /// The list followed as its box changes (value and caret now; before: its text before this change, if known): a
    /// mark typed where it starts one (ref_search::mark_starts) brings it up; what's typed after it is its search
    /// (@'s spaces and all); a new line, the caret back before the mark, or the mark gone ends it.
    pub fn follow(
        list: Option<Self>,
        value: &str,
        caret: usize,
        before: Option<&str>,
        marks: &str,
        search: impl FnOnce(char, &str) -> Found,
    ) -> Option<(Self, Followed)> {
        // (an edit at or before the mark moves it: followed, or the list gone if its mark went)
        let list = list.and_then(|mut l| {
            let Some(b) = before else { return Some(l) };
            let same = b.bytes().zip(value.bytes()).take_while(|(x, y)| x == y).count();
            if same <= l.at {
                let moved = l.at as isize + value.len() as isize - b.len() as isize;
                l.at = usize::try_from(moved).ok().filter(|&m| value.get(m..).is_some_and(|t| t.starts_with(l.mark)))?;
            }
            Some(l)
        });
        // (just typed: one mark more, before the caret)
        let typed_at = caret.checked_sub(1).and_then(|at| {
            let mark = value.get(at..caret)?.chars().next().filter(|c| marks.contains(*c))?;
            let just_typed = before.is_some_and(|b| b.len() + 1 == value.len() && b == format!("{}{}", &value[..at], &value[caret..]));
            (just_typed && ref_search::mark_starts(value, at, mark)).then_some((at, mark))
        });
        let (mut list, begun) = match typed_at {
            Some((at, mark)) => (Self { mark, at, ..Self::default() }, true),
            None => (list?, false),
        };
        let typed = ref_search::mark_word(value, list.at, caret, list.mark)?;
        let same = list.typed.as_deref() == Some(typed.as_str());
        if same && !list.refresh {
            return Some((list, Followed::Same));
        }
        // (a line's first # with nothing after it yet waits to see: a heading's, as like as not)
        let found = if list.mark == '#' && ref_search::issue_waits(value, list.at, &typed) {
            Found::all(Vec::new())
        } else {
            search(list.mark, &typed)
        };
        let pick = if same && list.moved { ref_search::refreshed_pick(list.items.get(list.pick), list.pick, &found.items) } else { 0 };
        list = Self {
            typed: Some(typed),
            refresh: false,
            items: Arc::new(found.items),
            matched: found.matched,
            total: found.total,
            pick,
            ..list
        };
        Some((list, if begun { Followed::Begun } else if same { Followed::Refreshed } else { Followed::Typed }))
    }

    /// The pick moved by that many rows, to the ends at most. False with no rows.
    pub fn step(&mut self, by: isize) -> bool {
        self.moved |= !self.items.is_empty();
        stepped(&mut self.pick, self.items.len(), by)
    }

    /// Whether Enter takes the pick: not while what's typed is more than a word, a sentence as like as not, till the
    /// arrows move to one.
    pub fn enter_takes(&self) -> bool {
        self.moved || !self.sentence()
    }

    fn sentence(&self) -> bool {
        self.typed.as_deref().is_some_and(|q| q.trim().contains(' '))
    }

    /// Whether it shows, names still coming (loading) or not: it has rows, or may have some yet for the word typed.
    pub fn shows(&self, loading: bool) -> bool {
        !self.items.is_empty() || (self.mark == '@' && loading && self.typed.is_some() && !self.sentence())
    }

    /// The n-th's name written in place of the word, the caret at the word's end: what goes, and what goes in.
    pub fn put(&self, n: usize, caret: usize) -> Option<(Range<usize>, String)> {
        Some((self.at..caret.max(self.at), ref_search::written(self.mark, self.items.get(n)?)))
    }
}

/// The / list: Baude's commands and the agent's, up while a /word is being typed.
#[derive(Clone, Default, PartialEq)]
pub struct SlashList {
    /// Its /'s byte in the box.
    pub at: usize,
    pub typed: String,
    pub shown: Arc<Vec<Command>>,
    pub total: usize,
    pub pick: usize,
}

impl SlashList {
    /// The list followed as its box changes (edit: where the change began and what was typed there: slash::completion).
    /// agents: the agent's own commands, as its host lists them. True: searched, its rows others.
    pub fn follow(
        list: Option<Self>,
        value: &str,
        caret: usize,
        edit: Option<(usize, Option<char>)>,
        agents: impl FnOnce() -> Vec<Command>,
    ) -> Option<(Self, bool)> {
        let (at, typed) = slash::completion(value, caret, list.as_ref().map(|l| l.at), edit)?;
        if let Some(list) = list.filter(|l| l.at == at && l.typed == typed) {
            return Some((list, false));
        }
        let all = slash::commands(&agents());
        Some((Self { at, shown: Arc::new(slash::matches(&all, &typed)), typed, total: all.len(), pick: 0 }, true))
    }

    pub fn step(&mut self, by: isize) -> bool {
        stepped(&mut self.pick, self.shown.len(), by)
    }

    /// The n-th's name written in place of the /word, a space after it (one already there kept as the one).
    pub fn put(&self, n: usize, value: &str, caret: usize) -> Option<(Range<usize>, String)> {
        let name = &self.shown.get(n)?.name;
        let end = caret.max(self.at);
        let end = if value.get(end..).is_some_and(|rest| rest.starts_with(' ')) { end + 1 } else { end };
        Some((self.at..end, format!("/{name} ")))
    }
}

fn stepped(pick: &mut usize, rows: usize, by: isize) -> bool {
    if rows == 0 {
        return false;
    }
    *pick = (*pick as isize + by).clamp(0, rows as isize - 1) as usize;
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ref_search::RefTarget;

    fn name(surface: &str) -> RefItem {
        RefItem {
            surface: surface.into(), label: None, canonical: surface.into(), icon: None, what: String::new(),
            summary: String::new(), place: String::new(), tip: None, at: None, faint: false, host: "h".into(),
            target: RefTarget::Name { kind: "symbol".into(), found: None },
        }
    }

    fn garden(_: char, q: &str) -> Found {
        let items: Vec<_> = ["rose", "rose bed", "fern"].iter().filter(|n| n.starts_with(q)).map(|n| name(n)).collect();
        Found { matched: items.len(), items, total: 3 }
    }

    /// Types each letter in turn at the end.
    fn typed(text: &str) -> Option<MarkList> {
        let mut list = None;
        for (at, c) in text.char_indices() {
            let end = at + c.len_utf8();
            list = MarkList::follow(list, &text[..end], end, Some(&text[..at]), "@", garden).map(|l| l.0);
        }
        list
    }

    #[test]
    fn an_at_typed_at_a_words_start_lists_names_and_a_pick_takes_its_place() {
        let mut list = typed("see @ro").unwrap();
        assert_eq!((list.at, list.items.len(), list.matched, list.total), (4, 2, 2, 3));
        assert!(list.step(5));
        assert_eq!(list.pick, 1);
        assert_eq!(list.put(1, 7), Some((4..7, "@{rose bed} ".to_owned())));
        assert!(typed("me@ro").is_none(), "an address's");
        assert!(typed("see @ro\nmore").is_none(), "a new line");
    }

    #[test]
    fn enter_takes_a_word_but_a_sentence_only_once_the_arrows_moved() {
        assert!(typed("@rose").unwrap().enter_takes());
        let mut list = typed("@rose b").unwrap();
        assert!(!list.enter_takes());
        list.step(1);
        assert!(list.enter_takes());
    }

    #[test]
    fn an_edit_before_the_mark_moves_it_and_the_mark_gone_ends_it() {
        let list = typed("a @ro");
        let (moved, _) = MarkList::follow(list.clone(), "an a @ro", 8, Some("a @ro"), "@", garden).unwrap();
        assert_eq!(moved.at, 5);
        assert!(MarkList::follow(list, "a ro", 4, Some("a @ro"), "@", garden).is_none());
    }

    #[test]
    fn names_that_come_keep_the_pick_the_arrows_moved_to() {
        let mut list = typed("@").unwrap();
        list.step(1);
        list.refresh = true;
        let (list, followed) = MarkList::follow(Some(list), "@", 1, Some("@"), "@", |_, _| Found::all(vec![name("ivy"), name("fern"), name("rose bed")])).unwrap();
        assert_eq!((followed, list.pick), (Followed::Refreshed, 2));
    }

    #[test]
    fn a_slash_lists_commands_and_a_pick_keeps_one_space_after_it() {
        let (list, _) = SlashList::follow(None, "/", 1, Some((0, Some('/'))), Vec::new).unwrap();
        assert_eq!(list.shown.len(), list.total);
        let (list, searched) = SlashList::follow(Some(list), "/ne", 3, Some((2, Some('e'))), Vec::new).unwrap();
        assert!(searched);
        assert_eq!(list.put(0, "/ne now", 3), Some((0..4, "/new ".to_owned())));
        assert!(SlashList::follow(Some(list), "/new ", 5, Some((4, Some(' '))), Vec::new).is_none());
    }
}
