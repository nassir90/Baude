//! The journal of Meta's actions (metatools.act, metalook.bundle): each a change it made, with what takes it back
//! (undo) and does it again (redo), and the marks it left on the left bar's rows ([kind, key, how, note, the key it
//! had]). All a turn changes of what the left bar lists is one action (a bundle of parts), kept, undone and done again
//! as one; a setting's change is one of its own, kept at once.

use std::collections::BTreeMap;

use serde_json::{Value, json};

/// How strong a mark is, where a change marks a row twice: the stronger stays.
fn strength(how: &str) -> i32 {
    match how {
        "archived" => 4,
        "added" => 3,
        "moved" => 2,
        "edited" => 1,
        _ => 0,
    }
}

/// What a later part does to a row an earlier part marked: unmarked (None), or marked as given.
fn after(old: &str, new: &str) -> Option<Option<&'static str>> {
    match (old, new) {
        ("added", "removed") | ("added", "archived") | ("archived", "added") => Some(None),
        ("removed", "added") => Some(Some("edited")),
        ("moved", "removed") | ("edited", "removed") => Some(Some("removed")),
        _ => None,
    }
}

/// An action's parts, each {label, kind, undo, redo}: a bundle's, or the action itself.
pub fn parts(a: &Value) -> Vec<Value> {
    match a["parts"].as_array() {
        Some(parts) if !parts.is_empty() => parts.clone(),
        _ => vec![a.clone()],
    }
}

/// Action a with another part, in place: its label the parts', its marks gathered (a row marked twice as `after`
/// says, else the stronger, with both notes; a row whose key changed carries its mark to the new key).
pub fn bundle(a: &mut Value, label: &str, kind: &str, undo: Value, redo: Value, marks: &[Value]) {
    let mut all: Vec<Value> = parts(a)
        .into_iter()
        .map(|p| json!({"label": p["label"], "kind": p["kind"], "undo": p["undo"], "redo": p["redo"]}))
        .collect();
    all.push(json!({"label": label, "kind": kind, "undo": undo, "redo": redo}));
    let key = |m: &Value| (m[0].as_str().unwrap_or("").to_owned(), m[1].as_str().unwrap_or("").to_owned());
    let mut order: Vec<(String, String)> = Vec::new();
    let mut gathered: BTreeMap<(String, String), Value> = BTreeMap::new();
    for m in a["marks"].as_array().cloned().unwrap_or_default() {
        let k = key(&m);
        order.push(k.clone());
        gathered.insert(k, m);
    }
    for m in marks {
        let mut m = m.clone();
        let k = key(&m);
        let was = m.get(4).and_then(Value::as_str).filter(|s| !s.is_empty()).and_then(|had| {
            let wk = (k.0.clone(), had.to_owned());
            order.retain(|o| *o != wk);
            gathered.remove(&wk)
        });
        let old = gathered.get(&k).cloned().or(was);
        if let Some(old) = old {
            let (o, n) = (old[2].as_str().unwrap_or(""), m[2].as_str().unwrap_or(""));
            let how = match after(o, n) {
                Some(how) => how.map(str::to_owned),
                None => Some(if strength(o) > strength(n) { o } else { n }.to_owned()),
            };
            let Some(how) = how else {
                order.retain(|x| *x != k);
                gathered.remove(&k);
                continue;
            };
            let mut notes: Vec<String> = Vec::new();
            for note in [old.get(3), m.get(3)].into_iter().flatten().filter_map(Value::as_str) {
                if !note.is_empty() && !notes.iter().any(|n| n == note) {
                    notes.push(note.to_owned());
                }
            }
            let mut out = vec![m[0].clone(), m[1].clone(), json!(how), json!(notes.join(", "))];
            if let Some(rest) = m.as_array().map(|x| x.iter().skip(4).cloned().collect::<Vec<_>>()) {
                out.extend(rest);
            }
            m = Value::Array(out);
        }
        if !order.contains(&k) {
            order.push(k.clone());
        }
        gathered.insert(k, m);
    }
    let marks: Vec<Value> = order.iter().filter_map(|k| gathered.get(k).cloned()).collect();
    let mut labels: Vec<String> = Vec::new();
    for p in &all {
        let l = p["label"].as_str().unwrap_or("").to_owned();
        if !labels.contains(&l) {
            labels.push(l);
        }
    }
    a["kind"] = json!("bundle");
    a["undo"] = Value::Null;
    a["redo"] = Value::Null;
    a["parts"] = Value::Array(all);
    a["kept"] = json!(false);
    a["marks"] = Value::Array(marks);
    a["label"] = json!(labels.join("; "));
}

pub fn done(a: &Value) -> bool {
    a["state"] == "done"
}

pub fn kept(a: &Value) -> bool {
    a["kept"] == true
}

pub fn marks(a: &Value) -> Vec<Value> {
    a["marks"].as_array().cloned().unwrap_or_default()
}

/// A mark on a row of the left bar's: how it's marked, its note, the action that did it (None: highlighted).
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub how: String,
    pub note: String,
    pub action: Option<String>,
    pub label: String,
}

/// {key: mark} of a kind of row (chat, page) that Meta's changed and that aren't kept yet, and those it highlighted.
pub fn row_marks<'a>(
    actions: impl IntoIterator<Item = &'a Value>,
    kind: &str,
    lit: &[String],
) -> BTreeMap<String, Mark> {
    let mut out = BTreeMap::new();
    for a in actions.into_iter().filter(|a| done(a) && !kept(a)) {
        for m in marks(a) {
            if m[0] == kind
                && let Some(key) = m[1].as_str()
            {
                out.insert(
                    key.to_owned(),
                    Mark {
                        how: m[2].as_str().unwrap_or("").to_owned(),
                        note: m.get(3).and_then(Value::as_str).unwrap_or("").to_owned(),
                        action: a["id"].as_str().map(str::to_owned),
                        label: a["label"].as_str().unwrap_or("").to_owned(),
                    },
                );
            }
        }
    }
    for key in lit {
        out.entry(key.clone()).or_insert_with(|| Mark {
            how: "highlight".into(),
            note: String::new(),
            action: None,
            label: String::new(),
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bundles_marks() {
        let mut a = json!({"id": "a1", "label": "Moved “x” to group Work", "kind": "move_chats",
            "undo": {"u": 1}, "redo": {"r": 1}, "state": "done", "kept": false,
            "marks": [["chat", "x", "moved", "→ Work"]]});
        bundle(&mut a, "Archived “x”", "archive", json!({}), json!({}), &[json!(["chat", "x", "archived", "archived"])]);
        assert_eq!(a["kind"], "bundle");
        assert_eq!(a["parts"].as_array().unwrap().len(), 2);
        assert_eq!(a["marks"][0][2], "archived");
        assert_eq!(a["marks"][0][3], "→ Work, archived");
        assert_eq!(a["label"], "Moved “x” to group Work; Archived “x”");
        bundle(&mut a, "Unarchived", "archive", json!({}), json!({}), &[json!(["chat", "x", "added", ""])]);
        assert!(a["marks"].as_array().unwrap().is_empty());
    }
}
