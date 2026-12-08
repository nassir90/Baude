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
            "code": "unsupported_operation", "detail": format!("no op {} here", repr(op))
        }));
    };
    problem(&SCHEMA.entities[schema], message, op.as_str().unwrap()).map(|detail| {
        json!({
            "op": "error", "req": message["req"], "error": "invalid data type",
            "code": "invalid_data_type", "detail": detail
        })
    })
}

pub fn repr(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(v) => if *v { "True" } else { "False" }.into(),
        Value::String(s) => {
            let quote = if s.contains('\'') && !s.contains('"') {
                '"'
            } else {
                '\''
            };
            let mut out = String::from(quote);
            for c in s.chars() {
                match c {
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if c == quote || c == '\\' => {
                        out.push('\\');
                        out.push(c);
                    }
                    c if c.is_control() && (c as u32) < 256 => {
                        out.push_str(&format!("\\x{:02x}", c as u32))
                    }
                    _ => out.push(c),
                }
            }
            out.push(quote);
            out
        }
        Value::Object(object) => format!(
            "{{{}}}",
            object
                .iter()
                .map(|(k, v)| { format!("{}: {}", repr(&json!(k)), repr(v)) })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(values) => format!(
            "[{}]",
            values.iter().map(repr).collect::<Vec<_>>().join(", ")
        ),
        _ => value.to_string(),
    }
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
        Value::Null => "NoneType",
        Value::Bool(_) => "bool",
        Value::String(_) => "str",
        Value::Array(_) => "list",
        Value::Object(_) => "dict",
        Value::Number(_) if is_integer(value) => "int",
        Value::Number(_) => "float",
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
                let text: String = python_json(value).chars().take(60).collect();
                format!("{at}: {text} is none of what it may be")
            });
    }
    if let Some(expected) = schema.get("const").filter(|expected| *expected != value) {
        return Some(format!("{at}: not {}", repr(expected)));
    }
    if let Some(choices) = schema.get("enum").filter(|choices| {
        choices
            .as_array()
            .is_some_and(|choices| !choices.contains(value))
    }) {
        return Some(format!(
            "{at}: {} isn't one of {}",
            repr(value),
            repr(choices)
        ));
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
                    &format!("{at}[{}]", repr(&json!(field))),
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

fn python_json(value: &Value) -> String {
    match value {
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| { format!("{}: {}", python_json(&json!(k)), python_json(v)) })
                .collect::<Vec<_>>()
                .join(", ")
        ),
        Value::Array(values) => format!(
            "[{}]",
            values
                .iter()
                .map(python_json)
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => value
            .to_string()
            .chars()
            .flat_map(|c| {
                if c.is_ascii() {
                    c.to_string()
                } else {
                    c.encode_utf16(&mut [0; 2])
                        .iter()
                        .map(|unit| format!("\\u{unit:04x}"))
                        .collect()
                }
                .chars()
                .collect::<Vec<_>>()
            })
            .collect(),
    }
}
