//! Notebooks changed from more than one place (Record's notebooks, edited here and on another host's Record): a
//! page changed two ways from what both had (merge3), and a set of changes checked and applied to the notebooks as
//! records.json keeps them (changes_ok, apply). Shared by the daemon (no Record running: it writes records.json)
//! and Record itself (it takes the changes over record.sock).

use serde_json::{Map, Value, json};

fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().is_some_and(|f| f != 0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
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
    merge(base, mine, theirs, true).unwrap_or_default()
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

fn merge(base: &str, mine: &str, theirs: &str, lines: bool) -> Option<String> {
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
            } else if !lines {
                out += &both(&mine_c, &theirs_c, false)?;
            } else if c.start == c.end {
                out += &both(&mine_c, &theirs_c, true).unwrap_or_default();
            } else {
                let by_char = merge(&b[c.start..c.end].concat(), &mine_c, &theirs_c, false);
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

/// Are changes what apply takes: [{id, name?, pages?: {name: text or null}, was?: {name: text}, new?, drop?}]?
pub fn changes_ok(changes: &Value) -> bool {
    changes.as_array().is_some_and(|all| {
        all.iter().all(|c| {
            c.is_object()
                && c["id"].as_str().is_some_and(|i| !i.is_empty())
                && (c["name"].is_null() || c["name"].is_string())
                && (c["pages"].is_null()
                    || c["pages"]
                        .as_object()
                        .is_some_and(|p| p.values().all(|v| v.is_null() || v.is_string())))
                && (!truthy(&c["pages"]) || c["pages"].is_object())
                && (!truthy(&c["was"])
                    || c["was"]
                        .as_object()
                        .is_some_and(|w| w.values().all(Value::is_string)))
        })
    })
}

/// changes made to notebooks (in place): the ids changed.
pub fn apply(notebooks: &mut Vec<Value>, changes: &[Value]) -> Vec<Value> {
    let mut done = Vec::new();
    for c in changes {
        let at = notebooks.iter().position(|t| t["id"] == c["id"]);
        if truthy(&c["drop"]) {
            if let Some(at) = at {
                notebooks.remove(at);
                done.push(c["id"].clone());
            }
            continue;
        }
        let at = match at {
            Some(at) => at,
            None => {
                if !truthy(&c["new"]) {
                    continue;
                }
                let name = if truthy(&c["name"]) {
                    c["name"].clone()
                } else {
                    json!("")
                };
                notebooks.insert(
                    0,
                    json!({"id": c["id"], "name": name, "created": serde_json::Value::from(now()),
                                           "pages": {}, "folders": [], "messages": []}),
                );
                0
            }
        };
        let t = &mut notebooks[at];
        if !c["name"].is_null() {
            t["name"] = c["name"].clone();
        }
        if !t["pages"].is_object() && t.get("pages").is_none() {
            t["pages"] = json!({});
        }
        let empty = Map::new();
        let was = c["was"].as_object().unwrap_or(&empty);
        for (name, text) in c["pages"].as_object().into_iter().flatten() {
            let pages = t["pages"].as_object_mut().unwrap();
            let here = pages.get(name).filter(|h| !h.is_null()).cloned();
            match text.as_str() {
                None => {
                    if !(was.contains_key(name) && here.is_some() && here.as_ref() != was.get(name))
                    {
                        pages.shift_remove(name);
                    }
                }
                Some(text) => {
                    let base = was.get(name).map(|w| s(w).to_owned()).unwrap_or_default();
                    if let Some(here) = here.as_ref().filter(|h| s(h) != base) {
                        let merged = merge3(&base, s(here), text);
                        pages.insert(name.clone(), json!(merged));
                    } else {
                        pages.insert(name.clone(), json!(text));
                    }
                }
            }
        }
        done.push(c["id"].clone());
    }
    done
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let changes = json!([{"id": "a", "pages": {"Home": "new home", "Old": null}, "was": {"Home": "home"}},
                             {"id": "b", "new": true, "name": "Fresh"}, {"id": "c", "drop": true}]);
        assert!(changes_ok(&changes));
        assert!(!changes_ok(&json!([{"id": ""}])));
        let mut books = vec![
            json!({"id": "a", "name": "A", "pages": {"Home": "home", "Old": "x"}}),
            json!({"id": "c", "name": "C", "pages": {}}),
        ];
        let done = apply(&mut books, changes.as_array().unwrap());
        assert_eq!(done, vec![json!("a"), json!("b"), json!("c")]);
        assert_eq!(books[0]["name"], "Fresh");
        let a = books.iter().find(|b| b["id"] == "a").unwrap();
        assert_eq!(a["pages"], json!({"Home": "new home"}));
        assert!(books.iter().all(|b| b["id"] != "c"));
    }
}
