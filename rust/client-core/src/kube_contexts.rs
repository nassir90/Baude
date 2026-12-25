//! A kubeconfig's contexts as a picker lists them: their order, and the groups many of them fall into.

use std::{cmp::Ordering, collections::HashMap};

/// More contexts than this have a search over them, and their groups' names.
pub const SEARCHED: usize = 15;

/// A context by its place in the list.
pub struct Listed {
    pub name: String,
    /// The start of its name it shares with others; None: it's on its own, or there are few.
    pub group: Option<String>,
}

/// A name's next run of digits, or of anything else, and what's after it.
fn run(s: &str) -> Option<(&str, &str)> {
    let digit = s.chars().next()?.is_ascii_digit();
    Some(s.split_at(s.find(|c: char| c.is_ascii_digit() != digit).unwrap_or(s.len())))
}

/// By name, in any case, its numbers by their value (slice-2 before slice-10).
fn order(a: &str, b: &str) -> Ordering {
    let (mut x, mut y) = (a, b);
    loop {
        match (run(x), run(y)) {
            (None, None) => return a.cmp(b),
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some((p, rest_x)), Some((q, rest_y))) => {
                let number = |s: &str| s.starts_with(|c: char| c.is_ascii_digit());
                let by = match (number(p), number(q)) {
                    (true, true) => {
                        let (p, q) = (p.trim_start_matches('0'), q.trim_start_matches('0'));
                        p.len().cmp(&q.len()).then_with(|| p.cmp(q))
                    }
                    (true, false) => Ordering::Less,
                    (false, true) => Ordering::Greater,
                    (false, false) => p.to_lowercase().cmp(&q.to_lowercase()),
                };
                if by != Ordering::Equal {
                    return by;
                }
                (x, y) = (rest_x, rest_y);
            }
        }
    }
}

/// A group's name as it's compared: as order has it, so one group's contexts are always beside each other.
fn folded(mut s: &str) -> String {
    let mut out = String::new();
    while let Some((part, rest)) = run(s) {
        if part.starts_with(|c: char| c.is_ascii_digit()) {
            out.push('#');
            out.push_str(part.trim_start_matches('0'));
        } else {
            out.push_str(&part.to_lowercase());
        }
        s = rest;
    }
    out
}

/// names once each, in the list's order; many of them by the start of their names (up to the first - _ . : / or @),
/// where two or more share it.
pub fn listed<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<Listed> {
    let mut names: Vec<&str> = names.into_iter().collect();
    names.sort_by(|a, b| order(a, b));
    names.dedup();
    let start = |name: &'a str| {
        name.split_once(['-', '_', '.', ':', '/', '@']).map(|(start, _)| start).filter(|s| !s.is_empty())
    };
    // (how many share it, and how the first of them spells it)
    let mut groups: HashMap<String, (usize, &str)> = HashMap::new();
    if names.len() > SEARCHED {
        for s in names.iter().filter_map(|n| start(n)) {
            groups.entry(folded(s)).or_insert((0, s)).0 += 1;
        }
    }
    names
        .into_iter()
        .map(|n| Listed {
            name: n.to_owned(),
            group: start(n).and_then(|s| groups.get(&folded(s))).filter(|(c, _)| *c > 1).map(|(_, s)| (*s).to_owned()),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[Listed]) -> Vec<&str> {
        list.iter().map(|c| c.name.as_str()).collect()
    }

    #[test]
    fn numbers_go_by_their_value_and_case_doesnt_count() {
        let list = listed(["slice-10", "Beta", "slice-2", "alpha", "slice-02", "2nd", "slice-2"]);
        assert_eq!(names(&list), ["2nd", "alpha", "Beta", "slice-02", "slice-2", "slice-10"]);
        assert!(list.iter().all(|c| c.group.is_none()), "few enough to need no groups");
    }

    #[test]
    fn many_are_grouped_by_the_start_two_or_more_share() {
        let mut all: Vec<String> = (1..=15).map(|n| format!("slice-{n}")).collect();
        all.extend(["prod.eu".into(), "prod/us".into(), "sandbox-1".into(), "local".into()]);
        let list = listed(all.iter().map(String::as_str));
        let group = |name: &str| list.iter().find(|c| c.name == name).unwrap().group.as_deref();
        assert_eq!(group("slice-3"), Some("slice"));
        assert_eq!((group("prod.eu"), group("prod/us")), (Some("prod"), Some("prod")));
        assert_eq!((group("sandbox-1"), group("local")), (None, None));
        // (spelled another way, still one group, its contexts together)
        all.extend(["Prod-b".into(), "eu1-a".into(), "eu01-b".into(), "eu1-c".into()]);
        let mut seen: Vec<Option<String>> = listed(all.iter().map(String::as_str)).into_iter().map(|c| c.group).collect();
        seen.dedup();
        let named: Vec<_> = seen.into_iter().flatten().collect();
        assert_eq!(named.len(), named.iter().collect::<std::collections::BTreeSet<_>>().len());
        assert_eq!(named.len(), 3);
    }
}
