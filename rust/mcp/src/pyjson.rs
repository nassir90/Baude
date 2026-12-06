//! JSON written as Python's `json.dumps` writes it: `", "` and `": "` between items (compact: `","`, `":"`), `indent`
//! as Python indents, `ensure_ascii` escapes, floats as Python's `repr` gives them, a number read as an int kept as
//! its digits.

use serde_json::{Number, Value};

/// How a value's written: Python's `json.dumps(v, indent=, ensure_ascii=, separators=, sort_keys=)`.
#[derive(Clone, Copy, Default)]
pub struct Style {
    pub indent: Option<usize>,
    pub ascii: bool,
    pub compact: bool,
    pub sort_keys: bool,
}

/// `json.dumps(value)`: ASCII, `", "` and `": "`.
pub fn dumps(value: &Value) -> String {
    write(value, Style { ascii: true, ..Style::default() })
}

/// `json.dumps(value, indent=1, ensure_ascii=False)`: a tool's answer as the model reads it.
pub fn dumps_indented(value: &Value) -> String {
    write(value, Style { indent: Some(1), ..Style::default() })
}

/// `json.dumps(value, ensure_ascii=False)`.
pub fn dumps_unicode(value: &Value) -> String {
    write(value, Style::default())
}

/// The wire's encoding (`wire.encode`): compact, not ASCII.
pub fn encode(value: &Value) -> String {
    write(value, Style { compact: true, ..Style::default() })
}

pub fn write(value: &Value, style: Style) -> String {
    let mut out = String::new();
    put(&mut out, value, style, 0);
    out
}

fn put(out: &mut String, value: &Value, style: Style, level: usize) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => string(out, s, style.ascii),
        Value::Array(items) => {
            if items.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                separate(out, style, level + 1, i == 0);
                put(out, item, style, level + 1);
            }
            close(out, style, level);
            out.push(']');
        }
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            let mut entries: Vec<_> = map.iter().collect();
            if style.sort_keys {
                entries.sort_by(|a, b| a.0.encode_utf16().cmp(b.0.encode_utf16()));
            }
            for (i, (k, v)) in entries.into_iter().enumerate() {
                separate(out, style, level + 1, i == 0);
                string(out, k, style.ascii);
                out.push_str(if style.compact { ":" } else { ": " });
                put(out, v, style, level + 1);
            }
            close(out, style, level);
            out.push('}');
        }
    }
}

fn separate(out: &mut String, style: Style, level: usize, first: bool) {
    match style.indent {
        Some(n) => {
            if !first {
                out.push(',');
            }
            out.push('\n');
            out.extend(std::iter::repeat_n(' ', n * level));
        }
        None if !first => out.push_str(if style.compact { "," } else { ", " }),
        None => {}
    }
}

fn close(out: &mut String, style: Style, level: usize) {
    if let Some(n) = style.indent {
        out.push('\n');
        out.extend(std::iter::repeat_n(' ', n * level));
    }
}

fn string(out: &mut String, s: &str, ascii: bool) {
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
            c if (c as u32) < 0x20 || ascii && !(' '..='~').contains(&c) => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Is it a number Python reads as a float (a fraction or an exponent in it)?
pub fn is_float(n: &Number) -> bool {
    n.as_str().bytes().any(|b| matches!(b, b'.' | b'e' | b'E'))
}

/// A number as Python writes it again once it's read it: an int's digits, a float's `repr`.
pub fn number(n: &Number) -> String {
    let text = n.as_str();
    if !is_float(n) {
        let digits = text.trim_start_matches('-').trim_start_matches('0');
        return match (digits.is_empty(), text.starts_with('-')) {
            (true, _) => "0".into(),
            (false, true) => format!("-{digits}"),
            (false, false) => digits.into(),
        };
    }
    float_repr(text.parse::<f64>().unwrap_or(f64::NAN))
}

/// Python's `repr` of a float (as `json.dumps` writes one): the shortest digits that read back the same, in fixed
/// notation for exponents from -4 to 15, else as `1e-05`, `1.5e+16`.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Infinity" } else { "-Infinity" }.into();
    }
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp) = sci.split_once('e').expect("{:e} has an exponent");
    let exp: i32 = exp.parse().expect("an exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let sign = if f.is_sign_negative() { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() { String::new() } else { format!(".{rest}") };
        let esign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{first}{rest}e{esign}{:02}", exp.abs());
    }
    if exp < 0 {
        let zeros = "0".repeat((-exp - 1) as usize);
        return format!("{sign}0.{zeros}{digits}");
    }
    let point = exp as usize + 1;
    if digits.len() <= point {
        format!("{sign}{digits}{}.0", "0".repeat(point - digits.len()))
    } else {
        format!("{sign}{}.{}", &digits[..point], &digits[point..])
    }
}

/// Python's `str` of a value it read from JSON (an f-string's `{x}`): a string itself, anything else its `repr`.
pub fn py_str(value: &Value) -> String {
    match value {
        Value::String(s) => s.clone(),
        other => repr(other),
    }
}

/// Python's `repr` of a value it read from JSON.
pub fn repr(value: &Value) -> String {
    match value {
        Value::Number(n) => number(n),
        Value::Array(items) => format!("[{}]", items.iter().map(repr).collect::<Vec<_>>().join(", ")),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", repr(&Value::String(k.clone())), repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => baude_wire::request::repr(other),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_are_written_as_python_writes_them() {
        for (f, want) in [
            (1.0, "1.0"),
            (0.25, "0.25"),
            (1e16, "1e+16"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (123456789.5, "123456789.5"),
            (-0.0, "-0.0"),
            (1.5e300, "1.5e+300"),
            (1234567890123456.0, "1234567890123456.0"),
        ] {
            assert_eq!(float_repr(f), want);
        }
    }

    #[test]
    fn values_are_written_as_python_writes_them() {
        let v: Value = serde_json::from_str(r#"{"a": [1, 2.50, {}], "b": "é\u0001\u007f😀", "c": []}"#).unwrap();
        assert_eq!(dumps(&v), r#"{"a": [1, 2.5, {}], "b": "é\u0001\u007f😀", "c": []}"#);
        assert_eq!(dumps_indented(&v), "{\n \"a\": [\n  1,\n  2.5,\n  {}\n ],\n \"b\": \"é\\u0001\u{7f}😀\",\n \"c\": []\n}");
        assert_eq!(encode(&json!({"x": [1, "y"]})), r#"{"x":[1,"y"]}"#);
    }
}
