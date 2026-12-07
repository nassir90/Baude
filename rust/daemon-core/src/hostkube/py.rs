//! Value/number helpers used by the kube data module.

pub(crate) use crate::text::{Decoder as Utf8Stream, splitlines, str_of};
use serde_json::{Value, json};

pub(crate) use crate::state::truthy;

pub(crate) fn float(f: f64) -> Value {
    Value::from(f)
}

pub(crate) fn strip(s: &str) -> &str {
    s.trim()
}

pub(crate) fn repr(value: &Value) -> String {
    value.to_string()
}

/// Is it a JSON number stored as an int?
pub(crate) fn is_int(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

/// Is it a number (or bool coerced to 0/1)?
pub(crate) fn is_num(v: &Value) -> bool {
    matches!(v, Value::Number(_) | Value::Bool(_))
}

pub(crate) fn f(v: &Value) -> f64 {
    match v {
        Value::Bool(b) => *b as i64 as f64,
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        _ => 0.0,
    }
}

/// a + b, keeping integer precision when both operands are ints.
pub(crate) fn add(a: &Value, b: &Value) -> Value {
    if (is_int(a) || a.is_boolean()) && (is_int(b) || b.is_boolean()) {
        let i = |v: &Value| v.as_i64().unwrap_or_else(|| f(v) as i64);
        json!(i(a) + i(b))
    } else {
        float(f(a) + f(b))
    }
}

pub(crate) fn sum<'a>(values: impl IntoIterator<Item = &'a Value>) -> Value {
    values.into_iter().fold(json!(0), |acc, v| add(&acc, v))
}

pub(crate) fn max(a: Value, b: Value) -> Value {
    if f(&b) > f(&a) { b } else { a }
}

pub(crate) fn or0(x: Option<f64>) -> Value {
    match x {
        Some(x) if x != 0.0 => float(x),
        _ => json!(0),
    }
}

pub(crate) fn or0v(v: &Value) -> Value {
    if truthy(v) { v.clone() } else { json!(0) }
}

pub(crate) fn lstrip(s: &str) -> &str {
    s.trim_start()
}

pub(crate) fn rstrip(s: &str) -> &str {
    s.trim_end()
}

pub(crate) fn lower(s: &str) -> String {
    s.to_lowercase()
}

pub(crate) fn eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (x, y) if is_num(x) && is_num(y) => f(x) == f(y),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(a, b)| eq(a, b))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| eq(v, w)))
        }
        _ => a == b,
    }
}

pub(crate) fn order(a: &Value, b: &Value) -> Option<std::cmp::Ordering> {
    match (a, b) {
        (x, y) if is_num(x) && is_num(y) => f(x).partial_cmp(&f(y)),
        (Value::String(x), Value::String(y)) => Some(x.cmp(y)),
        (Value::Array(x), Value::Array(y)) => {
            for (a, b) in x.iter().zip(y) {
                if !eq(a, b) {
                    return order(a, b);
                }
            }
            Some(x.len().cmp(&y.len()))
        }
        _ => None,
    }
}

pub(crate) fn round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

pub(crate) fn full_time(at: f64) -> String {
    crate::lookup::full_time(at.floor())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_helpers() {
        assert_eq!(add(&json!(1), &json!(2)), json!(3));
        assert!(add(&json!(1), &float(0.5)).is_f64());
        assert_eq!(or0(Some(0.0)), json!(0));
        assert_eq!(round(2.5), 2);
    }
}
