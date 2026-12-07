//! A message without the fields given as null that its schema doesn't let be null (Python's `wire.unnulled`, which
//! every send goes through): its own fields, and those of the closed entities in it (in lists and maps too), left out
//! as not given.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Map, Value};

struct Defs {
    /// Each type's document by its name (Session, Hello.request's Hello…), parsed when it's first reached.
    sources: HashMap<String, &'static str>,
    parsed: std::sync::Mutex<HashMap<String, &'static Value>>,
    /// Each op's messages (a request's and its answer's).
    ops: HashMap<String, Vec<String>>,
    /// The ops a host takes (a request's).
    requests: std::collections::HashSet<String>,
}

impl Defs {
    /// A type's schema (kept once parsed: a tool server reaches a few of them, not the whole schema).
    fn get(&self, name: &str) -> Option<&'static Value> {
        let source = self.sources.get(name)?;
        let mut parsed = self.parsed.lock().unwrap();
        Some(*parsed.entry(name.to_owned()).or_insert_with(|| {
            Box::leak(Box::new(
                serde_json::from_str(source).expect("checked at build time"),
            ))
        }))
    }
}

/// The op a message's document is of: its properties.op's const, read without keeping the document.
fn op_of(source: &str) -> Option<String> {
    #[derive(serde::Deserialize)]
    struct Doc {
        properties: Option<Props>,
    }
    #[derive(serde::Deserialize)]
    struct Props {
        op: Option<Op>,
    }
    #[derive(serde::Deserialize)]
    struct Op {
        #[serde(rename = "const")]
        value: Option<String>,
    }
    serde_json::from_str::<Doc>(source)
        .ok()?
        .properties?
        .op?
        .value
}

static DEFS: LazyLock<Defs> = LazyLock::new(|| {
    let (mut sources, mut ops) = (HashMap::new(), HashMap::<String, Vec<String>>::new());
    let mut requests = std::collections::HashSet::new();
    for &(file, source) in crate::TYPE_DOCUMENTS {
        let stem = file.trim_end_matches(".json");
        let (name, kind) = stem
            .split_once('.')
            .map_or((stem, None), |(n, k)| (n, Some(k)));
        if kind.is_some()
            && let Some(op) = op_of(source)
        {
            ops.entry(op.clone()).or_default().push(name.to_owned());
            if kind == Some("request") {
                requests.insert(op);
            }
        }
        sources.insert(name.to_owned(), source);
    }
    Defs {
        sources,
        parsed: Default::default(),
        ops,
        requests,
    }
});

fn nullable(p: &Value) -> bool {
    let has = |k: &str| p.get(k).is_some();
    (!has("type") && !has("anyOf") && !has("$ref") && !has("const") && !has("enum"))
        || p["type"]
            .as_array()
            .is_some_and(|t| t.iter().any(|x| x == "null"))
        || p["anyOf"]
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x["type"] == "null"))
}

/// The type a field's schema is, if it's one (or one or null).
fn type_of(schema: &Value) -> Option<&'static Value> {
    let name = schema["$ref"].as_str().or_else(|| {
        schema["anyOf"]
            .as_array()?
            .iter()
            .find_map(|s| s["$ref"].as_str())
    })?;
    DEFS.get(name.trim_end_matches(".json"))
}

/// value, with what schema's closed entities (in lists and maps too) hold as null where they can't be, left out.
fn inner(schema: &Value, value: Value) -> Value {
    if value.is_null() {
        return value;
    }
    if let Some(d) = type_of(schema) {
        return if d["additionalProperties"] == false {
            entity(d, value)
        } else {
            value
        };
    }
    match value {
        Value::Array(items) if schema["items"].is_object() => Value::Array(
            items
                .into_iter()
                .map(|v| inner(&schema["items"], v))
                .collect(),
        ),
        Value::Object(map) if schema["additionalProperties"].is_object() => Value::Object(
            map.into_iter()
                .map(|(k, v)| (k, inner(&schema["additionalProperties"], v)))
                .collect(),
        ),
        other => other,
    }
}

fn entity(d: &Value, value: Value) -> Value {
    let Value::Object(map) = value else {
        return value;
    };
    let props = &d["properties"];
    let strict_null = map
        .iter()
        .any(|(k, v)| v.is_null() && props.get(k).is_some_and(|p| !nullable(p)));
    let out: Map<String, Value> = map
        .into_iter()
        .filter(|(k, v)| !(strict_null && v.is_null() && !props.get(k).is_some_and(nullable)))
        .map(|(k, v)| {
            let v = match props.get(&k) {
                Some(p) => inner(p, v),
                None => v,
            };
            (k, v)
        })
        .collect();
    Value::Object(out)
}

/// msg without the fields given as null that can't be null (its own, and its closed entities').
pub fn unnulled(msg: Value) -> Value {
    let Some(names) = msg["op"].as_str().and_then(|op| DEFS.ops.get(op)) else {
        return msg;
    };
    let Value::Object(map) = msg else { return msg };
    let defs: Vec<&Value> = names
        .iter()
        .filter_map(|n| DEFS.get(n))
        .map(|d| &d["properties"])
        .collect();
    let keep = |k: &str| defs.iter().any(|props| props.get(k).is_some_and(nullable));
    let out = map
        .into_iter()
        .filter(|(k, v)| !v.is_null() || keep(k))
        .map(|(k, v)| {
            let said: Vec<&Value> = defs.iter().filter_map(|props| props.get(&k)).collect();
            let v = if !said.is_empty() && said.iter().all(|s| *s == said[0]) {
                inner(said[0], v)
            } else {
                v
            };
            (k, v)
        })
        .collect();
    Value::Object(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn leaves_out_nulls_that_cannot_be() {
        let got = unnulled(
            json!({"op": "git", "req": 1, "what": "page", "branch": null, "parent": null}),
        );
        assert!(got.get("branch").is_none());
        assert!(got.get("parent").is_some());
    }
}

/// What of a value isn't schema's: a field a closed entity in it doesn't have (in lists and maps too), or None.
fn names(schema: &Value, value: &Value) -> Option<String> {
    if let Some(d) = type_of(schema) {
        if d["additionalProperties"] != false {
            return None;
        }
        let name = schema["$ref"]
            .as_str()
            .or_else(|| {
                schema["anyOf"]
                    .as_array()?
                    .iter()
                    .find_map(|s| s["$ref"].as_str())
            })
            .unwrap_or_default()
            .trim_end_matches(".json");
        let map = value.as_object()?;
        let props = d["properties"].as_object()?;
        let mut extra: Vec<&String> = map.keys().filter(|k| !props.contains_key(*k)).collect();
        extra.sort();
        if let Some(k) = extra.first() {
            return Some(format!(".{k}: {name} has no such field"));
        }
        for (f, p) in props {
            if let Some(v) = map.get(f).filter(|v| !v.is_null())
                && let Some(bad) = names(p, v)
            {
                return Some(format!(".{f}{bad}"));
            }
        }
        return None;
    }
    let is_array = schema["type"] == "array"
        || schema["type"]
            .as_array()
            .is_some_and(|t| t.iter().any(|x| x == "array"));
    if is_array && schema.get("items").is_some() {
        for (i, v) in value.as_array()?.iter().enumerate() {
            if let Some(bad) = names(&schema["items"], v) {
                return Some(format!("[{i}]{bad}"));
            }
        }
        return None;
    }
    if schema["additionalProperties"].is_object() {
        for (k, v) in value.as_object()? {
            if let Some(bad) = names(&schema["additionalProperties"], v) {
                return Some(format!(
                    "[{}]{bad}",
                    crate::request::repr(&Value::String(k.clone()))
                ));
            }
        }
    }
    None
}

/// What of a message isn't the schema's (its op, a field), or None: what Python's Channel.send refuses to send.
pub fn check(msg: &Value) -> Option<String> {
    let Some(map) = msg.as_object() else {
        return Some("not an object".into());
    };
    let op = msg["op"].as_str();
    let Some(names_of) = op.and_then(|op| DEFS.ops.get(op)) else {
        return Some(format!(
            "no op {} in the schema",
            crate::request::repr(&msg["op"])
        ));
    };
    let op = op.unwrap();
    let defs: Vec<&Value> = names_of
        .iter()
        .filter_map(|n| DEFS.get(n))
        .map(|d| &d["properties"])
        .collect();
    let mut extra: Vec<&String> = map
        .keys()
        .filter(|k| !defs.iter().any(|p| p.get(k.as_str()).is_some()))
        .collect();
    extra.sort();
    if let Some(k) = extra.first() {
        return Some(format!("{op}.{k}: {op} has no such field"));
    }
    for (f, v) in map {
        if v.is_null() {
            continue;
        }
        let said: Vec<&Value> = defs.iter().filter_map(|p| p.get(f)).collect();
        if !said.is_empty()
            && said.iter().all(|s| *s == said[0])
            && let Some(bad) = names(said[0], v)
        {
            return Some(format!("{op}.{f}{bad}"));
        }
    }
    None
}

/// Is op one a host takes (a request's)?
pub fn is_request(op: &str) -> bool {
    DEFS.requests.contains(op)
}
