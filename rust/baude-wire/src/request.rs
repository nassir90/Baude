//! Request validation follows the Python host's schema walker. In particular,
//! range and pattern annotations are enforced by the handler where applicable.

use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Value, json};

struct Schema {
    entities: HashMap<&'static str, Value>,
    requests: HashMap<String, &'static str>,
}

static SCHEMA: LazyLock<Schema> = LazyLock::new(|| {
    let entities: HashMap<_, Value> = crate::TYPE_DOCUMENTS
        .iter()
        .map(|&(file, source)| {
            (
                file,
                serde_json::from_str(source).expect("checked at build time"),
            )
        })
        .collect();
    let requests = entities
        .iter()
        .filter_map(|(&file, value)| {
            file.ends_with(".request.json").then(|| {
                (
                    value["properties"]["op"]["const"]
                        .as_str()
                        .expect("request operation")
                        .to_owned(),
                    file,
                )
            })
        })
        .collect();
    Schema { entities, requests }
});

pub fn refusal(message: &Value) -> Option<Value> {
    let op = &message["op"];
    let Some(schema) = op.as_str().and_then(|op| SCHEMA.requests.get(op)) else {
        return Some(json!({
            "op": "error", "req": message["req"], "error": "unsupported operation",
            "code": "unsupported_operation", "detail": format!("no op {op} here")
        }));
    };
    problem(&SCHEMA.entities[schema], message, op.as_str().unwrap()).map(|detail| {
        json!({
            "op": "error", "req": message["req"], "error": "invalid data type",
            "code": "invalid_data_type", "detail": detail
        })
    })
}

pub fn is_integer(value: &Value) -> bool {
    value.as_number().is_some_and(|number| {
        number
            .as_str()
            .bytes()
            .all(|b| b.is_ascii_digit() || b == b'-')
    })
}

fn matches(kind: &str, value: &Value) -> bool {
    match kind {
        "string" => value.is_string(),
        "integer" => is_integer(value),
        "number" => value.is_number(),
        "boolean" => value.is_boolean(),
        "object" => value.is_object(),
        "array" => value.is_array(),
        "null" => value.is_null(),
        _ => false,
    }
}

fn type_name(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
        Value::Number(_) if is_integer(value) => "integer",
        Value::Number(_) => "number",
    }
}

fn problem(schema: &Value, value: &Value, at: &str) -> Option<String> {
    if let Some(reference) = schema["$ref"].as_str() {
        return problem(&SCHEMA.entities[reference], value, at);
    }
    if let Some(branches) = schema["anyOf"].as_array() {
        return branches
            .iter()
            .all(|branch| problem(branch, value, at).is_some())
            .then(|| {
                let text: String = value.to_string().chars().take(60).collect();
                format!("{at}: {text} is none of what it may be")
            });
    }
    if let Some(expected) = schema.get("const").filter(|expected| *expected != value) {
        return Some(format!("{at}: not {expected}"));
    }
    if let Some(choices) = schema.get("enum").filter(|choices| {
        choices
            .as_array()
            .is_some_and(|choices| !choices.contains(value))
    }) {
        return Some(format!("{at}: {value} isn't one of {choices}"));
    }
    let kinds: Vec<_> = match &schema["type"] {
        Value::String(kind) => vec![kind.as_str()],
        Value::Array(kinds) => kinds.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    if !kinds.is_empty() && !kinds.iter().any(|kind| matches(kind, value)) {
        return Some(format!(
            "{at}: {} where it's {}",
            type_name(value),
            kinds.join("/")
        ));
    }
    if let Some(fields) = value.as_object() {
        if let Some(properties) = schema["properties"].as_object() {
            if let Some(field) = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .find(|field| !fields.contains_key(*field))
            {
                return Some(format!("{at}.{field}: missing"));
            }
            for (field, value) in fields {
                if let Some(schema) = properties.get(field) {
                    if let Some(error) = problem(schema, value, &format!("{at}.{field}")) {
                        return Some(error);
                    }
                } else if schema["additionalProperties"] == false {
                    return Some(format!("{at}.{field}: no such field"));
                }
            }
        } else if schema["additionalProperties"].is_object() {
            for (field, value) in fields {
                if let Some(error) = problem(
                    &schema["additionalProperties"],
                    value,
                    &format!("{at}[{field:?}]"),
                ) {
                    return Some(error);
                }
            }
        }
    }
    if let (Some(items), Some(values)) = (schema.get("items"), value.as_array()) {
        for (index, value) in values.iter().enumerate() {
            if let Some(error) = problem(items, value, &format!("{at}[{index}]")) {
                return Some(error);
            }
        }
    }
    None
}
