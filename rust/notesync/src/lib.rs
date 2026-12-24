//! Notebooks changed from more than one place (Record's notebooks, edited here and on another host's Record): a
//! page changed two ways from what both had (merge3), and a set of changes checked and applied to the notebooks as
//! records.json keeps them (changes_ok, apply). Shared by the daemon (no Record running: it writes records.json)
//! and Record itself (it takes the changes over record.sock).

pub mod bookmarks;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

/// A page's own name, past its parents': Ideas, of Home:Ideas.
pub fn short_page(name: &str) -> &str {
    name.rsplit(':').next().filter(|s| !s.is_empty()).unwrap_or(name)
}

fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

// ---- merge3: a page changed two ways from base

fn splitlines_keep(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut line = String::new();
    let mut it = text.chars().peekable();
    while let Some(c) = it.next() {
        line.push(c);
        let ends = matches!(
            c,
            '\n' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) || c == '\r';
        if c == '\r' && it.peek() == Some(&'\n') {
            line.push(it.next().unwrap());
        }
        if ends {
            out.push(std::mem::take(&mut line));
        }
    }
    if !line.is_empty() {
        out.push(line);
    }
    out
}

pub fn merge3(base: &str, mine: &str, theirs: &str) -> String {
    if mine == theirs || theirs == base {
        return mine.to_owned();
    }
    if mine == base {
        return theirs.to_owned();
    }
    merge(base, mine, theirs, true, false).unwrap_or_default()
}

/// As merge3, but never combine competing replacements into a live document.
pub fn clean_merge(base: &str, mine: &str, theirs: &str) -> Option<String> {
    if mine == theirs || theirs == base { return Some(mine.into()); }
    if mine == base { return Some(theirs.into()); }
    merge(base, mine, theirs, true, true)
}

type Hunk = (usize, usize, Vec<String>, u8);

fn hunks(a: &[String], b: &[String], side: u8) -> Vec<Hunk> {
    similar::capture_diff_slices(similar::Algorithm::Myers, a, b)
        .into_iter()
        .filter_map(|op| match op {
            similar::DiffOp::Equal { .. } => None,
            similar::DiffOp::Delete {
                old_index, old_len, ..
            } => Some((old_index, old_index + old_len, Vec::new(), side)),
            similar::DiffOp::Insert {
                old_index,
                new_index,
                new_len,
            } => Some((
                old_index,
                old_index,
                b[new_index..new_index + new_len].to_vec(),
                side,
            )),
            similar::DiffOp::Replace {
                old_index,
                old_len,
                new_index,
                new_len,
            } => Some((
                old_index,
                old_index + old_len,
                b[new_index..new_index + new_len].to_vec(),
                side,
            )),
        })
        .collect()
}

fn both(mine: &str, theirs: &str, lines: bool) -> Option<String> {
    if theirs.starts_with(mine) || theirs.ends_with(mine) {
        return Some(theirs.to_owned());
    }
    if mine.starts_with(theirs) || mine.ends_with(theirs) {
        return Some(mine.to_owned());
    }
    if !lines {
        return None;
    }
    let gap = if mine.is_empty() || mine.ends_with('\n') {
        ""
    } else {
        "\n"
    };
    Some(format!("{mine}{gap}{theirs}"))
}

fn merge(base: &str, mine: &str, theirs: &str, lines: bool, strict: bool) -> Option<String> {
    let split = |t: &str| -> Vec<String> {
        if lines {
            splitlines_keep(t)
        } else {
            t.chars().map(String::from).collect()
        }
    };
    let (b, m, t) = (split(base), split(mine), split(theirs));
    let mut all = hunks(&b, &m, 0);
    all.extend(hunks(&b, &t, 1));
    if strict {
        // A replay can include two adjacent replacements as one hunk on
        // one side and just the already applied second line on the other.
        all = all.into_iter().flat_map(|(start, end, rows, side)| {
            if rows.len() == end - start && rows.len() > 1 {
                rows.into_iter().enumerate().map(|(i, row)| (start+i, start+i+1, vec![row], side)).collect()
            } else {
                vec![(start, end, rows, side)]
            }
        }).collect();
    }
    all.sort_by_key(|h| (h.0, h.1));
    struct Cluster {
        start: usize,
        end: usize,
        hunks: Vec<Hunk>,
    }
    let mut clusters: Vec<Cluster> = Vec::new();
    for h in all {
        if let Some(c) = clusters.last_mut()
            && (h.0 < c.end || h.0 == c.end && (h.0 == h.1 || c.start == c.end))
        {
            c.end = c.end.max(h.1);
            c.hunks.push(h);
            continue;
        }
        clusters.push(Cluster {
            start: h.0,
            end: h.1,
            hunks: vec![h],
        });
    }
    let side = |c: &Cluster, which: u8| -> String {
        let mut out: Vec<String> = Vec::new();
        let mut at = c.start;
        for (st, e, rep, w) in &c.hunks {
            if *w == which {
                out.extend_from_slice(&b[at.min(*st)..*st]);
                out.extend(rep.iter().cloned());
                at = *e;
            }
        }
        out.extend_from_slice(&b[at.min(c.end)..c.end]);
        out.concat()
    };
    let mut out = String::new();
    let mut at = 0;
    for c in &clusters {
        out += &b[at.min(c.start)..c.start].concat();
        let sides: std::collections::BTreeSet<u8> = c.hunks.iter().map(|h| h.3).collect();
        if sides.len() == 1 {
            out += &side(c, *sides.iter().next().unwrap());
        } else {
            let (mine_c, theirs_c) = (side(c, 0), side(c, 1));
            if mine_c == theirs_c {
                out += &mine_c;
            } else if strict {
                return None;
            } else if !lines {
                out += &both(&mine_c, &theirs_c, false)?;
            } else if c.start == c.end {
                out += &both(&mine_c, &theirs_c, true).unwrap_or_default();
            } else {
                let by_char = merge(&b[c.start..c.end].concat(), &mine_c, &theirs_c, false, strict);
                out += &by_char
                    .or_else(|| both(&mine_c, &theirs_c, true))
                    .unwrap_or_default();
            }
        }
        at = c.end;
    }
    out += &b[at.min(b.len())..].concat();
    Some(out)
}

/// A change to one of the notebooks: the wire's.
pub use baude_wire::types::NotebookChange as Change;

/// One of Record's notebooks as records.json keeps it: its id, name and pages, and what else Record keeps of it (its
/// conversation, when it was made…), kept as it is.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Book {
    #[serde(default, deserialize_with = "text_of")]
    pub id: String,
    #[serde(default, deserialize_with = "text_of")]
    pub name: String,
    /// Its pages, {name: Markdown} (one that isn't text read as empty, as Record reads it); none for one from before
    /// pages (Record shows its glossary, kept in rest, as its Home).
    #[serde(default, deserialize_with = "pages_of", skip_serializing_if = "Option::is_none")]
    pub pages: Option<BTreeMap<String, String>>,
    #[serde(flatten)]
    pub rest: Map<String, Value>,
}

/// Text, or empty if it isn't (null, a number), as Record reads it.
fn text_of<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Value::deserialize(d)?.as_str().unwrap_or_default().to_owned())
}

fn pages_of<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<BTreeMap<String, String>>, D::Error> {
    let Value::Object(pages) = Value::deserialize(d)? else {
        return Ok(None);
    };
    Ok(Some(pages.into_iter().map(|(k, v)| (k, v.as_str().unwrap_or_default().to_owned())).collect()))
}

static NO_PAGES: BTreeMap<String, String> = BTreeMap::new();

impl Book {
    /// Its pages (none if it has none).
    pub fn pages(&self) -> &BTreeMap<String, String> {
        self.pages.as_ref().unwrap_or(&NO_PAGES)
    }
}

/// Each change is one apply takes (it names its notebook).
pub fn ok(changes: &[Change]) -> bool {
    changes.iter().all(|c| !c.id.is_empty())
}

/// changes made to notebooks (in place): the ids changed. A page changed both here and in the change (from what
/// the change says it was) keeps both changes (merge3); one deleted there that's changed here stays.
pub fn apply_changes(notebooks: &mut Vec<Book>, changes: &[Change]) -> Vec<String> {
    let mut done = Vec::new();
    for c in changes {
        let at = notebooks.iter().position(|t| t.id == c.id);
        if c.drop.flatten() == Some(true) {
            if let Some(at) = at {
                notebooks.remove(at);
            }
            done.push(c.id.clone());
            continue;
        }
        let at = match at {
            Some(at) => at,
            None if c.new.flatten() == Some(true) => {
                let mut rest = Map::new();
                rest.insert("created".into(), json!(now()));
                rest.insert("folders".into(), json!([]));
                rest.insert("messages".into(), json!([]));
                notebooks.insert(
                    0,
                    Book { id: c.id.clone(), name: c.name.clone().flatten().unwrap_or_default(), pages: Some(BTreeMap::new()), rest },
                );
                0
            }
            None => continue,
        };
        let t = &mut notebooks[at];
        if let Some(name) = c.name.clone().flatten() {
            t.name = name;
        }
        let was = c.was.clone().flatten().unwrap_or_default();
        let pages = t.pages.get_or_insert_default();
        for (name, text) in c.pages.clone().flatten().unwrap_or_default() {
            let here = pages.get(&name).cloned();
            match text {
                None => {
                    // (deleted there: kept if it's changed here since)
                    if !(was.contains_key(&name) && here.is_some() && here.as_ref() != was.get(&name)) {
                        pages.remove(&name);
                    }
                }
                Some(text) => {
                    let base = was.get(&name).cloned().unwrap_or_default();
                    let merged = match here.filter(|h| *h != base) {
                        Some(here) => merge3(&base, &here, &text),
                        None => text,
                    };
                    pages.insert(name, merged);
                }
            }
        }
        done.push(c.id.clone());
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_replay_preserves_independent_lines_and_rejects_competing_changes() {
        let base = "L1\nL2";
        assert_eq!(clean_merge(base,"A","A").as_deref(), Some("A"));
        assert_eq!(clean_merge(base,"H1\nL2","L1\nE2").as_deref(), Some("H1\nE2"));
        assert_eq!(clean_merge(base,"H1\nE2","L1\nE2").as_deref(), Some("H1\nE2"));
        assert_eq!(clean_merge(base,"L1\n","L1\nE2"), None);
        assert_eq!(clean_merge(base,"X\nL1\nL2","Y\nL1\nL2"), None);
    }

    #[test]
    fn never_invent_a_time_or_number_from_competing_edits() {
        assert_eq!(clean_merge("10", "20", "11"), None);
        assert_eq!(clean_merge("meet at 10:00", "meet at 11:00", "meet at 10:30"), None);
    }

    #[test]
    fn a_repeated_drop_is_done_but_an_edit_to_a_missing_notebook_is_not() {
        let mut change = Change { id: "gone".into(), name: None, new: None, pages: None, was: None, drop: None };
        assert!(apply_changes(&mut vec![], &[change.clone()]).is_empty());
        change.drop = Some(Some(true));
        assert_eq!(apply_changes(&mut vec![], &[change]), ["gone"]);
    }

    #[test]
    fn a_page_changed_in_two_places_keeps_both_changes() {
        let base = "one\ntwo\nthree\n";
        assert_eq!(
            merge3(base, "ONE\ntwo\nthree\n", "one\ntwo\nTHREE\n"),
            "ONE\ntwo\nTHREE\n"
        );
        assert_eq!(merge3(base, base, "one\n2\nthree\n"), "one\n2\nthree\n");
    }

    #[test]
    fn changes_are_checked_and_applied() {
        let changes = vec![
            Change {
                id: "a".into(),
                pages: Some(Some(BTreeMap::from([
                    ("Home".into(), Some("new home".into())),
                    ("Old".into(), None),
                ]))),
                was: Some(Some(BTreeMap::from([("Home".into(), "home".into())]))),
                ..Default::default()
            },
            Change {
                id: "b".into(),
                new: Some(Some(true)),
                name: Some(Some("Fresh".into())),
                ..Default::default()
            },
            Change {
                id: "c".into(),
                drop: Some(Some(true)),
                ..Default::default()
            },
        ];
        assert!(ok(&changes));
        assert!(!ok(&[Change {
            id: String::new(),
            ..Default::default()
        }]));
        let mut books = vec![
            Book {
                id: "a".into(),
                name: "A".into(),
                pages: Some(BTreeMap::from([
                    ("Home".into(), "home".into()),
                    ("Old".into(), "x".into()),
                ])),
                rest: Map::new(),
            },
            Book {
                id: "c".into(),
                name: "C".into(),
                pages: Some(BTreeMap::new()),
                rest: Map::new(),
            },
        ];
        let done = apply_changes(&mut books, &changes);
        assert_eq!(done, vec!["a", "b", "c"]);
        assert_eq!(books[0].name, "Fresh");
        let a = books.iter().find(|b| b.id == "a").unwrap();
        assert_eq!(
            a.pages(),
            &BTreeMap::from([("Home".into(), "new home".into())])
        );
        assert!(books.iter().all(|b| b.id != "c"));
    }
}
