//! What the kube port needs of Python's own behaviour: str() and repr() of a JSON value, json.dumps (ensure_ascii,
//! compact or indented), str.splitlines, an incremental UTF-8 decoder (errors="replace"), numbers kept int or float
//! as Python's arithmetic keeps them, comparisons as Python's, and lookup.full_time.

use serde_json::{Number, Value, json};

use crate::wording;

pub(crate) use crate::state::truthy;

/// Python's repr of a float: the shortest digits that read back the same, in exponent form below 1e-4 and from 1e16.
pub(crate) fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    if f == 0.0 {
        return if f.is_sign_negative() { "-0.0" } else { "0.0" }.into();
    }
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let decpt = exp + 1;
    let sign = if f < 0.0 { "-" } else { "" };
    if decpt <= -4 || decpt > 16 {
        let rest = &digits[1..];
        let m = if rest.is_empty() {
            digits[..1].to_string()
        } else {
            format!("{}.{rest}", &digits[..1])
        };
        let e = decpt - 1;
        return format!(
            "{sign}{m}e{}{:02}",
            if e < 0 { '-' } else { '+' },
            e.unsigned_abs()
        );
    }
    let n = digits.len() as i32;
    let body = if decpt <= 0 {
        format!("0.{}{digits}", "0".repeat((-decpt) as usize))
    } else if decpt >= n {
        format!("{digits}{}.0", "0".repeat((decpt - n) as usize))
    } else {
        format!(
            "{}.{}",
            &digits[..decpt as usize],
            &digits[decpt as usize..]
        )
    };
    format!("{sign}{body}")
}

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

pub(crate) fn float(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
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

/// Python's str() of a JSON value.
pub(crate) fn str_of(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        _ => repr(v),
    }
}

/// Python's repr() of a JSON value (as json.loads made it).
pub(crate) fn repr(v: &Value) -> String {
    match v {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) if n.is_i64() || n.is_u64() => n.to_string(),
        Value::Number(n) => float_repr(n.as_f64().unwrap_or(0.0)),
        Value::String(s) => crate::procs::py_repr(s),
        Value::Array(a) => format!("[{}]", a.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(o) => format!(
            "{{{}}}",
            o.iter()
                .map(|(k, v)| format!("{}: {}", crate::procs::py_repr(k), repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
    }
}

fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 || (c as u32) > 0x7e => {
                let mut buf = [0u16; 2];
                for u in c.encode_utf16(&mut buf) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// json.dumps(v) (ensure_ascii): compact (separators "," ":") or indented by indent (", " ": " → "," at line ends).
pub(crate) fn dumps(v: &Value, indent: Option<usize>, compact: bool) -> String {
    fn go(v: &Value, indent: Option<usize>, compact: bool, depth: usize, out: &mut String) {
        let (item, key) = match (compact, indent) {
            (true, _) => (",", ":"),
            (false, Some(_)) => (",", ": "),
            (false, None) => (", ", ": "),
        };
        let nl = |out: &mut String, d: usize| {
            if let Some(i) = indent {
                out.push('\n');
                out.push_str(&" ".repeat(i * d));
            }
        };
        match v {
            Value::Null => out.push_str("null"),
            Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            Value::Number(n) if n.is_i64() || n.is_u64() => out.push_str(&n.to_string()),
            Value::Number(n) => {
                let x = n.as_f64().unwrap_or(0.0);
                out.push_str(&if x.is_nan() {
                    "NaN".into()
                } else if x.is_infinite() {
                    if x > 0.0 { "Infinity" } else { "-Infinity" }.into()
                } else {
                    float_repr(x)
                })
            }
            Value::String(s) => dump_str(s, out),
            Value::Array(a) if a.is_empty() => out.push_str("[]"),
            Value::Object(o) if o.is_empty() => out.push_str("{}"),
            Value::Array(a) => {
                out.push('[');
                for (i, x) in a.iter().enumerate() {
                    if i > 0 {
                        out.push_str(item);
                    }
                    nl(out, depth + 1);
                    go(x, indent, compact, depth + 1, out);
                }
                nl(out, depth);
                out.push(']');
            }
            Value::Object(o) => {
                out.push('{');
                for (i, (k, x)) in o.iter().enumerate() {
                    if i > 0 {
                        out.push_str(item);
                    }
                    nl(out, depth + 1);
                    dump_str(k, out);
                    out.push_str(key);
                    go(x, indent, compact, depth + 1, out);
                }
                nl(out, depth);
                out.push('}');
            }
        }
    }
    let mut out = String::new();
    go(v, indent, compact, 0, &mut out);
    out
}

/// Python's str.splitlines().
pub(crate) fn splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let breaks = matches!(
            c,
            '\n' | '\r'
                | '\u{b}'
                | '\u{c}'
                | '\u{1c}'
                | '\u{1d}'
                | '\u{1e}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        );
        if breaks {
            out.push(&text[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r'
                && let Some((j, '\n')) = chars.peek().copied()
            {
                chars.next();
                end = j + 1;
            }
            start = end;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// Python's str.isspace() for a char (str.strip's whitespace).
pub(crate) fn space(c: char) -> bool {
    c.is_whitespace() || matches!(c, '\u{1c}'..='\u{1f}')
}

pub(crate) fn strip(s: &str) -> &str {
    s.trim_matches(space)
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

/// codecs' incremental UTF-8 decoder, errors="replace": a character split between two reads kept whole.
#[derive(Default)]
pub(crate) struct Utf8Stream {
    held: Vec<u8>,
}

impl Utf8Stream {
    pub(crate) fn decode(&mut self, chunk: &[u8]) -> String {
        self.held.extend_from_slice(chunk);
        let mut out = String::new();
        let mut at = 0;
        loop {
            match std::str::from_utf8(&self.held[at..]) {
                Ok(s) => {
                    out.push_str(s);
                    at = self.held.len();
                    break;
                }
                Err(e) => {
                    let good = at + e.valid_up_to();
                    out.push_str(std::str::from_utf8(&self.held[at..good]).unwrap_or_default());
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            at = good + n;
                        }
                        None => {
                            at = good;
                            break;
                        }
                    }
                }
            }
        }
        self.held.drain(..at);
        out
    }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn python_reprs() {
        assert_eq!(float_repr(0.25), "0.25");
        assert_eq!(float_repr(1.0), "1.0");
        assert_eq!(float_repr(1e-5), "1e-05");
        assert_eq!(float_repr(1e16), "1e+16");
        assert_eq!(float_repr(123456.5), "123456.5");
        assert_eq!(float_repr(0.0001), "0.0001");
        assert_eq!(
            dumps(&json!({"a": [1, "é"]}), None, true),
            "{\"a\":[1,\"\\u00e9\"]}"
        );
        assert_eq!(
            dumps(&json!({"a": [1, 2], "b": {}}), Some(2), false),
            "{\n  \"a\": [\n    1,\n    2\n  ],\n  \"b\": {}\n}"
        );
        assert_eq!(splitlines("a\r\nb\n\nc"), vec!["a", "b", "", "c"]);
        let mut d = Utf8Stream::default();
        assert_eq!(d.decode(&[b'a', 0xc3]), "a");
        assert_eq!(d.decode(&[0xa9, 0xff]), "é\u{fffd}");
        assert_eq!(
            repr(&json!({"a": [true, null, 1.5]})),
            "{'a': [True, None, 1.5]}"
        );
    }
}
