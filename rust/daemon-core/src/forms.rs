//! A form an ask carries (Python's tasks.clean_field, coerce, answered and _field_said): its fields checked as an ask
//! takes them, the values given for them coerced to their types, and how they're said to a model. The Inbox's asks
//! and a task's asks share these.

use serde_json::{Map, Value, json};

/// The fields a form has, at most.
pub(crate) const FIELDS_MAX: usize = 30;
/// TaskField's types.
const TYPES: &[&str] = &["text", "number", "bool", "choice"];

fn field_name(name: &str) -> bool {
    let mut chars = name.chars();
    chars
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name.len() <= 40
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

/// Python's `" ".join(s.split())[:n]`.
fn tidy(text: &str, n: usize) -> String {
    baude_wire::py::split(text)
        .join(" ")
        .chars()
        .take(n)
        .collect()
}

/// A form field as an ask takes it, or what's wrong.
pub(crate) fn clean_field(f: &Value) -> Result<Value, String> {
    let Some(name) = f["name"].as_str().filter(|n| field_name(n)) else {
        return Err("a form field needs a name (letters, digits, _)".into());
    };
    let kind = f["type"]
        .as_str()
        .filter(|t| TYPES.contains(t))
        .unwrap_or("text");
    let mut out = json!({"name": name, "type": kind});
    if let Some(label) = f["label"]
        .as_str()
        .filter(|l| !baude_wire::py::strip(l).is_empty())
    {
        out["label"] = json!(tidy(label, 80));
    }
    if kind == "choice" {
        let choices: Vec<String> = f["choices"]
            .as_array()
            .into_iter()
            .flatten()
            // (Python's isinstance(c, (str, int, float)): a bool's an int there, said True or False)
            .filter(|c| c.is_string() || c.is_number() || c.is_boolean())
            .map(|c| match c {
                Value::Bool(b) => if *b { "True" } else { "False" }.chars().take(80).collect(),
                other => baude_wire::py::py_str(other).chars().take(80).collect(),
            })
            .take(50)
            .collect();
        if choices.is_empty() {
            return Err(format!("{name}: a choice needs its choices"));
        }
        out["choices"] = json!(choices);
    }
    if !f["default"].is_null() {
        out["default"] = coerce(&out, &f["default"])?;
    }
    if crate::state::truthy(&f["required"]) {
        out["required"] = json!(true);
    }
    Ok(out)
}

/// text as a number (an int when it's whole), None when it's empty, Err when it isn't plain finite digits.
fn number_of(text: &str) -> Result<Option<Value>, ()> {
    let text = baude_wire::py::strip(text);
    if text.is_empty() {
        return Ok(None);
    }
    let bytes = text.as_bytes();
    let mut i = 0;
    if matches!(bytes.first(), Some(b'+' | b'-')) {
        i += 1;
    }
    let digits = |i: &mut usize| {
        let start = *i;
        while *i < bytes.len() && bytes[*i].is_ascii_digit() {
            *i += 1;
        }
        *i - start
    };
    let whole = digits(&mut i);
    let mut fraction = 0;
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        fraction = digits(&mut i);
    }
    if whole == 0 && fraction == 0 {
        return Err(());
    }
    if i < bytes.len() && matches!(bytes[i], b'e' | b'E') {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if digits(&mut i) == 0 {
            return Err(());
        }
    }
    if i != bytes.len() {
        return Err(());
    }
    let n: f64 = text.parse().map_err(|_| ())?;
    if !n.is_finite() {
        return Err(());
    }
    Ok(Some(
        if n.fract() == 0.0 && n.abs() < 9.007_199_254_740_992e15 {
            json!(n as i64)
        } else {
            baude_wire::py::float(n)
        },
    ))
}

/// value as field takes it, or what's wrong.
pub(crate) fn coerce(field: &Value, value: &Value) -> Result<Value, String> {
    let name = field["name"].as_str().unwrap_or_default();
    match field["type"].as_str().unwrap_or_default() {
        "number" => {
            if value.is_boolean() {
                return Err(format!("{name} is a number"));
            }
            let text = match value {
                Value::String(s) => s.clone(),
                other => baude_wire::py::repr(other),
            };
            match number_of(&text) {
                Ok(Some(n)) => Ok(n),
                _ => Err(format!("{name} is a number")),
            }
        }
        "bool" => {
            if let Value::Bool(b) = value {
                return Ok(json!(b));
            }
            let said = baude_wire::py::py_str(value).to_lowercase();
            match said.as_str() {
                "true" | "yes" | "1" | "on" => Ok(json!(true)),
                "false" | "no" | "0" | "off" | "" => Ok(json!(false)),
                _ => Err(format!("{name} is true or false")),
            }
        }
        kind => {
            let text = match value {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Object(_) | Value::Array(_) => baude_wire::py::dumps(value),
                other => baude_wire::py::py_str(other),
            };
            if kind == "choice"
                && !field["choices"]
                    .as_array()
                    .is_some_and(|c| c.iter().any(|c| c.as_str() == Some(&text)))
            {
                let choices: Vec<&str> = field["choices"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .collect();
                return Err(format!("{name} is one of {}", choices.join(", ")));
            }
            Ok(json!(text.chars().take(20000).collect::<String>()))
        }
    }
}

/// The values of an answer to an ask with a form (an object of its fields, or that as JSON), or what's wrong.
pub(crate) fn answered(got: &Value, form: &[Value]) -> Result<Map<String, Value>, String> {
    let parsed;
    let got = match got {
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(v) => {
                parsed = v;
                &parsed
            }
            Err(_) => got,
        },
        other => other,
    };
    let Some(given) = got.as_object() else {
        return Err("the answer isn't an object of the form's fields".into());
    };
    let mut values = Map::new();
    let mut wrong = Vec::new();
    for f in form {
        let name = f["name"].as_str().unwrap_or_default();
        let Some(value) = given.get(name) else {
            if f["required"] == true {
                wrong.push(format!("{name} is missing"));
            }
            continue;
        };
        match coerce(f, value) {
            Ok(v) => {
                if f["required"] == true && v == json!("") {
                    wrong.push(format!("{name} is required: it can't be empty"));
                }
                values.insert(name.to_owned(), v);
            }
            Err(e) => wrong.push(e),
        }
    }
    for k in given.keys() {
        if !form.iter().any(|f| f["name"].as_str() == Some(k)) {
            wrong.push(format!("{k} isn't one of the form's fields"));
        }
    }
    if wrong.is_empty() {
        Ok(values)
    } else {
        Err(wrong.join("; "))
    }
}

/// A field as a model's told it.
pub(crate) fn field_said(f: &Value) -> String {
    let kind = match f["type"].as_str().unwrap_or_default() {
        "choice" => {
            let choices: Vec<String> = f["choices"]
                .as_array()
                .into_iter()
                .flatten()
                .map(baude_wire::py::dumps)
                .collect();
            format!("one of {}", choices.join(", "))
        }
        "number" => "a number".into(),
        "bool" => "true or false".into(),
        _ => "text".into(),
    };
    let mut out = format!("- {}: {kind}", f["name"].as_str().unwrap_or_default());
    if let Some(label) = f["label"].as_str().filter(|l| !l.is_empty()) {
        out += &format!(" ({label})");
    }
    if f["required"] == true {
        out += " (required)";
    }
    out
}
