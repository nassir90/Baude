//! Python's own behaviour where the daemon and its tool servers must match it word for word: `json.dumps` (its
//! separators, `indent`, `ensure_ascii`, floats as `repr` writes them), `str()` and `repr()` of a value read from JSON,
//! `str.strip`/`split`/`splitlines`/`capitalize`/`casefold`, `int()` of a string, and a program's output decoded as
//! `text=True` (strict UTF-8, universal newlines) or chunk by chunk with `errors="replace"`.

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
    write(
        value,
        Style {
            ascii: true,
            ..Style::default()
        },
    )
}

/// `json.dumps(value, indent=1, ensure_ascii=False)`: a tool's answer as the model reads it.
pub fn dumps_indented(value: &Value) -> String {
    write(
        value,
        Style {
            indent: Some(1),
            ..Style::default()
        },
    )
}

/// `json.dumps(value, ensure_ascii=False)`.
pub fn dumps_unicode(value: &Value) -> String {
    write(value, Style::default())
}

/// `json.dumps(value, ensure_ascii=ascii, indent=indent)`.
pub fn dumps_with(value: &Value, ascii: bool, indent: Option<usize>) -> String {
    write(
        value,
        Style {
            indent,
            ascii,
            ..Style::default()
        },
    )
}

/// The wire's encoding (`wire.encode`): compact, not ASCII.
pub fn encode(value: &Value) -> String {
    write(
        value,
        Style {
            compact: true,
            ..Style::default()
        },
    )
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
    match text.parse::<f64>().unwrap_or(f64::NAN) {
        f if f.is_nan() => "NaN".into(),
        f if f.is_infinite() && f > 0.0 => "Infinity".into(),
        f if f.is_infinite() => "-Infinity".into(),
        f => float_repr(f),
    }
}

/// Python's `repr` of a float (as `json.dumps` writes one): the shortest digits that read back the same, in fixed
/// notation for exponents from -4 to 15, else as `1e-05`, `1.5e+16`.
pub fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    let sci = format!("{:e}", f.abs());
    let (mantissa, exp) = sci.split_once('e').expect("{:e} has an exponent");
    let exp: i32 = exp.parse().expect("an exponent");
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let sign = if f.is_sign_negative() { "-" } else { "" };
    if !(-4..16).contains(&exp) {
        let (first, rest) = digits.split_at(1);
        let rest = if rest.is_empty() {
            String::new()
        } else {
            format!(".{rest}")
        };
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
        Value::Number(n) => match number(n).as_str() {
            "NaN" => "nan".into(),
            "Infinity" => "inf".into(),
            "-Infinity" => "-inf".into(),
            s => s.into(),
        },
        Value::Array(items) => format!(
            "[{}]",
            items.iter().map(repr).collect::<Vec<_>>().join(", ")
        ),
        Value::Object(map) => format!(
            "{{{}}}",
            map.iter()
                .map(|(k, v)| format!("{}: {}", repr(&Value::String(k.clone())), repr(v)))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        other => crate::request::repr(other),
    }
}

/// A float as a JSON number, written as Python writes it (None for one JSON can't hold).
pub fn float(f: f64) -> Value {
    if !f.is_finite() {
        return Value::Null;
    }
    serde_json::from_str(&float_repr(f)).unwrap_or(Value::Null)
}

/// Python's str.isspace (Unicode's White_Space and the separators \x1c-\x1f).
pub fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// str.strip().
pub fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// str.split(): runs of whitespace between words.
pub fn split(text: &str) -> Vec<&str> {
    text.split(is_space).filter(|w| !w.is_empty()).collect()
}

/// str.splitlines(): lines split at \n, \r, \r\n, \v, \f, \x1c-\x1e, \x85,  ,  .
pub fn splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let (mut start, mut chars) = (0, text.char_indices().peekable());
    while let Some((i, c)) = chars.next() {
        if matches!(
            c,
            '\n' | '\r'
                | '\x0b'
                | '\x0c'
                | '\x1c'
                | '\x1d'
                | '\x1e'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        ) {
            out.push(&text[start..i]);
            let mut end = i + c.len_utf8();
            if c == '\r' && chars.peek().is_some_and(|(_, n)| *n == '\n') {
                chars.next();
                end += 1;
            }
            start = end;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// str.capitalize(): its first character upper case, the rest lower.
pub fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first
            .to_uppercase()
            .chain(chars.flat_map(char::to_lowercase))
            .collect(),
        None => String::new(),
    }
}

/// What a ValueError says of bytes that aren't UTF-8 (UnicodeDecodeError's str).
fn decode_error(bytes: &[u8], error: std::str::Utf8Error) -> String {
    let at = error.valid_up_to();
    let byte = bytes[at];
    match error.error_len() {
        None if bytes.len() - at > 1 => format!(
            "'utf-8' codec can't decode bytes in position {at}-{}: unexpected end of data",
            bytes.len() - 1
        ),
        None => format!(
            "'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: unexpected end of data"
        ),
        Some(_) if (0x80..0xc2).contains(&byte) || byte > 0xf4 => {
            format!(
                "'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: invalid start byte"
            )
        }
        Some(_) => format!(
            "'utf-8' codec can't decode byte 0x{:02x} in position {}: invalid continuation byte",
            bytes.get(at + 1).copied().unwrap_or(byte),
            at + 1
        ),
    }
}

/// A program's output as text=True reads it: UTF-8 (strict: a ValueError's text if not), \r\n and \r as \n.
pub fn text(bytes: &[u8]) -> Result<String, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| decode_error(bytes, e))?;
    Ok(if text.contains('\r') {
        text.replace("\r\n", "\n").replace('\r', "\n")
    } else {
        text.to_owned()
    })
}

/// UTF-8 decoded a chunk at a time, as codecs' incremental decoder with errors="replace": a character split between
/// two chunks kept whole (what's left unended at the end is dropped, as read_text drops it).
#[derive(Default)]
pub struct Decoder {
    held: Vec<u8>,
}

impl Decoder {
    pub fn decode(&mut self, chunk: &[u8]) -> String {
        self.held.extend_from_slice(chunk);
        let mut out = String::new();
        let mut rest: &[u8] = &self.held;
        loop {
            match std::str::from_utf8(rest) {
                Ok(text) => {
                    out.push_str(text);
                    rest = &[];
                    break;
                }
                Err(e) => {
                    let (good, after) = rest.split_at(e.valid_up_to());
                    out.push_str(std::str::from_utf8(good).unwrap_or_default());
                    match e.error_len() {
                        Some(n) => {
                            out.push('\u{fffd}');
                            rest = &after[n..];
                        }
                        None => {
                            rest = after;
                            break;
                        }
                    }
                }
            }
        }
        self.held = rest.to_vec();
        out
    }
}

/// int(text) of a decimal string (spaces around it, a sign, _ between digits), or None where Python raises.
pub fn int(text: &str) -> Option<i64> {
    let t = strip(text);
    let (negative, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty()
        || digits.starts_with('_')
        || digits.ends_with('_')
        || digits.contains("__")
    {
        return None;
    }
    let mut n: i64 = 0;
    for c in digits.chars().filter(|c| *c != '_') {
        n = n.checked_mul(10)?.checked_add(c.to_digit(10)? as i64)?;
    }
    Some(if negative { -n } else { n })
}

/// str.casefold(), as near as sorting folder names needs it.
pub fn casefold(text: &str) -> String {
    text.chars()
        .flat_map(|c| match c {
            'ß' => "ss".chars().collect::<Vec<_>>(),
            c => c.to_lowercase().collect(),
        })
        .collect()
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
        let v: Value =
            serde_json::from_str(r#"{"a": [1, 2.50, {}], "b": "é\u0001\u007f😀", "c": []}"#)
                .unwrap();
        assert_eq!(
            dumps(&v),
            r#"{"a": [1, 2.5, {}], "b": "\u00e9\u0001\u007f\ud83d\ude00", "c": []}"#
        );
        assert_eq!(
            dumps_unicode(&v),
            "{\"a\": [1, 2.5, {}], \"b\": \"é\\u0001\u{7f}😀\", \"c\": []}"
        );
        assert_eq!(
            dumps_indented(&v),
            "{\n \"a\": [\n  1,\n  2.5,\n  {}\n ],\n \"b\": \"é\\u0001\u{7f}😀\",\n \"c\": []\n}"
        );
        assert_eq!(encode(&json!({"x": [1, "y"]})), r#"{"x":[1,"y"]}"#);
    }

    #[test]
    fn lines_and_words() {
        assert_eq!(splitlines("a\r\nb\rc\n\nd"), vec!["a", "b", "c", "", "d"]);
        assert_eq!(split(" a \x1c b\n"), vec!["a", "b"]);
        assert_eq!(text(b"a\r\nb\rc").unwrap(), "a\nb\nc");
        assert_eq!(capitalize("rUNNING"), "Running");
    }

    #[test]
    fn decoder_keeps_split_characters() {
        let mut d = Decoder::default();
        let bytes = "é!".as_bytes();
        assert_eq!(d.decode(&bytes[..1]), "");
        assert_eq!(d.decode(&bytes[1..]), "é!");
        assert_eq!(d.decode(b"\xffa"), "\u{fffd}a");
    }

    #[test]
    fn as_python() {
        assert_eq!(
            splitlines("a\nb\r\nc\rd\x1ee\n"),
            vec!["a", "b", "c", "d", "e"]
        );
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("a\n\nb"), vec!["a", "", "b"]);
        assert_eq!(split(" a\x1fb  c\n"), vec!["a", "b", "c"]);
        assert_eq!(strip("\x1c x \n"), "x");
        assert_eq!(int(" 12\n"), Some(12));
        assert_eq!(int("1_0"), Some(10));
        assert_eq!(int("x"), None);
        assert_eq!(int(""), None);
    }
}
