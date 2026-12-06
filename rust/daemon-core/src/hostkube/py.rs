//! What the kube port needs of Python's own behaviour beyond baude_wire::py (re-exported here): numbers kept int or
//! float as Python's arithmetic keeps them, comparisons as Python's, json.dumps as hostkube calls it, and
//! lookup.full_time.

pub(crate) use baude_wire::py::{
    Decoder as Utf8Stream, float, float_repr, is_space as space, py_str as str_of, repr,
    splitlines, strip,
};
use baude_wire::py::{Style, write};
use serde_json::{Value, json};

use crate::wording;

pub(crate) use crate::state::truthy;

/// Is it a JSON number Python reads as an int?
pub(crate) fn is_int(v: &Value) -> bool {
    match v {
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

/// Is it a number to Python (bools too: they're ints)?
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

/// a + b as Python adds them: an int while both are.
pub(crate) fn add(a: &Value, b: &Value) -> Value {
    if (is_int(a) || a.is_boolean()) && (is_int(b) || b.is_boolean()) {
        let i = |v: &Value| v.as_i64().unwrap_or_else(|| f(v) as i64);
        json!(i(a) + i(b))
    } else {
        float(f(a) + f(b))
    }
}

/// sum(values) as Python's (from int 0).
pub(crate) fn sum<'a>(values: impl IntoIterator<Item = &'a Value>) -> Value {
    values.into_iter().fold(json!(0), |acc, v| add(&acc, v))
}

/// max(a, b) as Python's: a unless b is greater.
pub(crate) fn max(a: Value, b: Value) -> Value {
    if f(&b) > f(&a) { b } else { a }
}

/// x or 0, for a float that may be None or 0.0 (then int 0, as Python's `or` gives).
pub(crate) fn or0(x: Option<f64>) -> Value {
    match x {
        Some(x) if x != 0.0 => float(x),
        _ => json!(0),
    }
}

/// v or 0, for a number that may be None.
pub(crate) fn or0v(v: &Value) -> Value {
    if truthy(v) { v.clone() } else { json!(0) }
}

pub(crate) fn lstrip(s: &str) -> &str {
    s.trim_start_matches(space)
}

pub(crate) fn rstrip(s: &str) -> &str {
    s.trim_end_matches(space)
}

/// Python's str.lower() (near enough: Unicode's lowercase).
pub(crate) fn lower(s: &str) -> String {
    s.to_lowercase()
}

/// Python's a == b for JSON values (1 == 1.0 == True).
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

/// Python's a < b etc. for JSON values: None when they can't be ordered (TypeError).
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

/// Python's round(x) (half to even), as an int.
pub(crate) fn round(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// lookup.full_time: a time in full, local: 00:00 Mon 4th May 2020.
pub(crate) fn full_time(at: f64) -> String {
    let secs = at.floor() as i64;
    let Ok(ts) = jiff::Timestamp::from_second(secs) else {
        return String::new();
    };
    let z = ts.to_zoned(jiff::tz::TimeZone::system());
    format!(
        "{}{} {}",
        z.strftime("%H:%M %a "),
        wording::say("time.day_of_month", &[("day", json!(z.day()))]),
        z.strftime("%B %Y")
    )
}

/// json.dumps(v) (ensure_ascii): compact (separators "," ":"), or indented by indent.
pub(crate) fn dumps(v: &Value, indent: Option<usize>, compact: bool) -> String {
    write(
        v,
        Style {
            indent,
            ascii: true,
            compact,
            sort_keys: false,
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_numbers() {
        assert_eq!(add(&json!(1), &json!(2)), json!(3));
        assert!(add(&json!(1), &float(0.5)).is_f64());
        assert_eq!(or0(Some(0.0)), json!(0));
        assert_eq!(round(2.5), 2);
        assert_eq!(
            dumps(&json!({"a": [1, "\u{e9}"]}), None, true),
            "{\"a\":[1,\"\\u00e9\"]}"
        );
    }
}
