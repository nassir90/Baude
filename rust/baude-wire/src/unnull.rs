//! A message without the fields given as null that its schema doesn't let be null (Python's `wire.unnulled`, which
//! every send goes through): its own fields, and those of the closed entities in it (in lists and maps too), left out
//! as not given.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Map, Value};

struct Defs {
    /// Each type by its name (Session, Hello.request's Hello…).
    types: HashMap<String, Value>,
    /// Each op's messages (a request's and its answer's).
    ops: HashMap<String, Vec<String>>,
}

static DEFS: LazyLock<Defs> = LazyLock::new(|| {
    let (mut types, mut ops) = (HashMap::new(), HashMap::<String, Vec<String>>::new());
    for &(file, source) in crate::TYPE_DOCUMENTS {
        let value: Value = serde_json::from_str(source).expect("checked at build time");
        let stem = file.trim_end_matches(".json");
        let (name, kind) = stem
            .split_once('.')
            .map_or((stem, None), |(n, k)| (n, Some(k)));
        if kind.is_some()
            && let Some(op) = value["properties"]["op"]["const"].as_str()
        {
            ops.entry(op.to_owned()).or_default().push(name.to_owned());
        }
        types.insert(name.to_owned(), value);
    }
    Defs { types, ops }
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
    DEFS.types.get(name.trim_end_matches(".json"))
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
    let defs: Vec<&Value> = names.iter().map(|n| &DEFS.types[n]["properties"]).collect();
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
