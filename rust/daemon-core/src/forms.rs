//! A form an ask carries (Python's tasks.clean_field, coerce, answered and _field_said): its fields checked as an ask
//! takes them, the values given for them coerced to their types, and how they're said to a model. The Inbox's asks
//! and a task's asks share these.

use std::collections::BTreeMap;

use baude_wire::types as wire;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::given::{self, Scalar};

/// A form field's value: what its type takes (true or false, a number, a text).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum FieldValue {
    Flag(bool),
    Number(serde_json::Number),
    Text(String),
}

impl FieldValue {
    /// As the wire has a form's values: any JSON, in the schema.
    pub fn to_value(&self) -> Value {
        match self {
            FieldValue::Flag(b) => Value::Bool(*b),
            FieldValue::Number(n) => Value::Number(n.clone()),
            FieldValue::Text(t) => Value::String(t.clone()),
        }
    }
}

/// A form's values, by field.
pub(crate) type Values = BTreeMap<String, FieldValue>;

/// Values as the wire has them (each any JSON, in the schema).
pub(crate) fn wire_values(values: &Values) -> BTreeMap<String, Value> {
    values.iter().map(|(k, v)| (k.clone(), v.to_value())).collect()
}

/// A form field as a head or a Bot gives it (any JSON: each of its fields read as the host always took it).
#[derive(Default, Deserialize)]
#[serde(default)]
pub(crate) struct GivenField {
    #[serde(deserialize_with = "given::string")]
    name: Option<String>,
    #[serde(rename = "type", deserialize_with = "given::string")]
    kind: Option<String>,
    #[serde(deserialize_with = "given::string")]
    label: Option<String>,
    #[serde(deserialize_with = "given::each")]
    choices: Vec<Scalar>,
    /// Its default: any JSON, as the value given for it is (coerce says if it isn't its type's).
    default: Option<Value>,
    #[serde(deserialize_with = "given::truthy")]
    required: bool,
}

/// The fields a form has, at most.
pub(crate) const FIELDS_MAX: usize = 30;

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
    crate::text::words(text).join(" ").chars().take(n).collect()
}

/// A form field as an ask takes it, or what's wrong.
pub(crate) fn clean_field(f: &GivenField) -> Result<wire::TaskField, String> {
    let Some(name) = f.name.as_deref().filter(|n| field_name(n)) else {
        return Err("a form field needs a name (letters, digits, _)".into());
    };
    let kind = match f.kind.as_deref() {
        Some("number") => wire::TaskFieldType::Number,
        Some("bool") => wire::TaskFieldType::Bool,
        Some("choice") => wire::TaskFieldType::Choice,
        _ => wire::TaskFieldType::Text,
    };
    let label = f
        .label
        .as_deref()
        .filter(|l| !str::trim(l).is_empty())
        .map(|l| Some(tidy(l, 80)));
    let choices = if kind == wire::TaskFieldType::Choice {
        let choices: Vec<String> = f
            .choices
            .iter()
            // (Python's isinstance(c, (str, int, float)): a bool's an int there, said True or False)
            .filter(|c| !matches!(c, Scalar::Other(_)))
            .map(|c| c.py_str().chars().take(80).collect())
            .take(50)
            .collect();
        if choices.is_empty() {
            return Err(format!("{name}: a choice needs its choices"));
        }
        Some(Some(choices))
    } else {
        None
    };
    let mut out = wire::TaskField {
        name: name.to_owned(),
        label,
        r#type: kind,
        choices,
        default: None,
        required: f.required.then_some(Some(true)),
    };
    if let Some(default) = f.default.as_ref().filter(|d| !d.is_null()) {
        out.default = Some(coerce(&out, default)?.to_value());
    }
    Ok(out)
}

/// A typed TaskField cleaned as an ask takes it, or what's wrong.
pub(crate) fn clean_typed_field(f: &wire::TaskField) -> Result<wire::TaskField, String> {
    if !field_name(&f.name) {
        return Err("a form field needs a name (letters, digits, _)".into());
    }
    let label = f
        .label
        .as_ref()
        .and_then(|o| o.as_deref())
        .filter(|l| !str::trim(l).is_empty())
        .map(|l| Some(tidy(l, 80)));
    let choices = if f.r#type == wire::TaskFieldType::Choice {
        let choices: Vec<String> = f
            .choices
            .as_ref()
            .and_then(|o| o.as_ref())
            .into_iter()
            .flatten()
            .map(|c| c.chars().take(80).collect())
            .take(50)
            .collect();
        if choices.is_empty() {
            return Err(format!("{}: a choice needs its choices", f.name));
        }
        Some(Some(choices))
    } else {
        None
    };
    let mut out = wire::TaskField {
        name: f.name.clone(),
        label,
        r#type: f.r#type,
        choices,
        default: None,
        required: (f.required == Some(Some(true))).then_some(Some(true)),
    };
    if let Some(def) = f.default.as_ref().filter(|v| !v.is_null()) {
        out.default = Some(coerce(&out, def)?.to_value());
    }
    Ok(out)
}

/// text as a number (an int when it's whole), None when it's empty, Err when it isn't plain finite digits.
fn number_of(text: &str) -> Result<Option<serde_json::Number>, ()> {
    let text = str::trim(text);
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
            (n as i64).into()
        } else {
            crate::state::number(n)
        },
    ))
}

/// value (as it's given: any JSON a head or an agent typed for it) as field takes it, or what's wrong.
pub(crate) fn coerce(field: &wire::TaskField, value: &Value) -> Result<FieldValue, String> {
    let name = field.name.as_str();
    match field.r#type {
        wire::TaskFieldType::Number => {
            if value.is_boolean() {
                return Err(format!("{name} is a number"));
            }
            let text = match value {
                Value::String(s) => s.clone(),
                other => crate::text::json_str(other),
            };
            match number_of(&text) {
                Ok(Some(n)) => Ok(FieldValue::Number(n)),
                _ => Err(format!("{name} is a number")),
            }
        }
        wire::TaskFieldType::Bool => {
            if let Value::Bool(b) = value {
                return Ok(FieldValue::Flag(*b));
            }
            let said = crate::text::str_of(value).to_lowercase();
            match said.as_str() {
                "true" | "yes" | "1" | "on" => Ok(FieldValue::Flag(true)),
                "false" | "no" | "0" | "off" | "" => Ok(FieldValue::Flag(false)),
                _ => Err(format!("{name} is true or false")),
            }
        }
        kind => {
            let text = match value {
                Value::Null => String::new(),
                Value::String(s) => s.clone(),
                Value::Object(_) | Value::Array(_) => crate::text::json_str(value),
                other => crate::text::str_of(other),
            };
            if kind == wire::TaskFieldType::Choice {
                let choices = field
                    .choices
                    .as_ref()
                    .and_then(|o| o.as_deref())
                    .unwrap_or(&[]);
                if !choices.iter().any(|c| c == &text) {
                    return Err(format!("{name} is one of {}", choices.join(", ")));
                }
            }
            Ok(FieldValue::Text(text.chars().take(20000).collect()))
        }
    }
}

/// The values of an answer to an ask with a form (an object of its fields, or that as JSON: any JSON its answerer
/// gave), or what's wrong.
pub(crate) fn answered(got: &Value, form: &[wire::TaskField]) -> Result<Values, String> {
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
    let mut values = BTreeMap::new();
    let mut wrong = Vec::new();
    for f in form {
        let name = f.name.as_str();
        let req = f.required == Some(Some(true));
        let Some(value) = given.get(name) else {
            if req {
                wrong.push(format!("{name} is missing"));
            }
            continue;
        };
        match coerce(f, value) {
            Ok(v) => {
                if req && v == FieldValue::Text(String::new()) {
                    wrong.push(format!("{name} is required: it can't be empty"));
                }
                values.insert(name.to_owned(), v);
            }
            Err(e) => wrong.push(e),
        }
    }
    for k in given.keys() {
        if !form.iter().any(|f| f.name == *k) {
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
pub(crate) fn field_said(f: &wire::TaskField) -> String {
    let kind = match f.r#type {
        wire::TaskFieldType::Choice => {
            let choices: Vec<String> = f
                .choices
                .as_ref()
                .and_then(|o| o.as_deref())
                .unwrap_or(&[])
                .iter()
                .map(|c| serde_json::to_string(c).unwrap_or_default())
                .collect();
            format!("one of {}", choices.join(", "))
        }
        wire::TaskFieldType::Number => "a number".into(),
        wire::TaskFieldType::Bool => "true or false".into(),
        wire::TaskFieldType::Text => "text".into(),
    };
    let mut out = format!("- {}: {kind}", f.name);
    if let Some(label) = f
        .label
        .as_ref()
        .and_then(|o| o.as_deref())
        .filter(|l| !l.is_empty())
    {
        out += &format!(" ({label})");
    }
    if f.required == Some(Some(true)) {
        out += " (required)";
    }
    out
}
