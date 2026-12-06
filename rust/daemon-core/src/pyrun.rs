//! What Docker's and the databases' ports need of Python's own behaviour to answer word for word: text=True's
//! decoding (UTF-8, strict, universal newlines), str.strip / split / splitlines, a float's repr, json.dumps (its
//! separators, ensure_ascii, indent), a JSON number as json.loads then str() gives it, and a program run with its
//! stdout and stderr together (stderr=STDOUT) till a timeout.

use std::{
    io::{self, Read},
    process::{Child, Command, ExitStatus, Stdio},
    sync::mpsc,
    time::Duration,
};

use serde_json::Value;

/// Python's str.isspace (Unicode's White_Space and the separators \x1c-\x1f).
pub(crate) fn is_space(c: char) -> bool {
    c.is_whitespace() || ('\x1c'..='\x1f').contains(&c)
}

/// str.strip().
pub(crate) fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// str.split(): runs of whitespace between words.
pub(crate) fn split(text: &str) -> Vec<&str> {
    text.split(is_space).filter(|w| !w.is_empty()).collect()
}

/// str.splitlines(): lines split at \n, \r, \r\n, \v, \f, \x1c-\x1e, \x85,  ,  .
pub(crate) fn splitlines(text: &str) -> Vec<&str> {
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
pub(crate) fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars.flat_map(char::to_lowercase)).collect(),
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
        None => format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: unexpected end of data"),
        Some(_) if (0x80..0xc2).contains(&byte) || byte > 0xf4 => {
            format!("'utf-8' codec can't decode byte 0x{byte:02x} in position {at}: invalid start byte")
        }
        Some(_) => format!(
            "'utf-8' codec can't decode byte 0x{:02x} in position {}: invalid continuation byte",
            bytes.get(at + 1).copied().unwrap_or(byte),
            at + 1
        ),
    }
}

/// A program's output as text=True reads it: UTF-8 (strict: a ValueError's text if not), \r\n and \r as \n.
pub(crate) fn text(bytes: &[u8]) -> Result<String, String> {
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
pub(crate) struct Decoder {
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

/// A float as Python's repr writes it (1.0, 0.25, 1e+16, 1e-05, nan, inf).
pub(crate) fn float_repr(f: f64) -> String {
    if f.is_nan() {
        return "nan".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "inf" } else { "-inf" }.into();
    }
    let sci = format!("{f:e}");
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mantissa) = mantissa
        .strip_prefix('-')
        .map_or(("", mantissa), |m| ("-", m));
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    let point = exp + 1; // (the point's place after the digits' first)
    if !(-3..=16).contains(&point) {
        let (head, tail) = digits.split_at(1);
        let tail = if tail.is_empty() {
            String::new()
        } else {
            format!(".{tail}")
        };
        let esign = if exp < 0 { '-' } else { '+' };
        return format!("{sign}{head}{tail}e{esign}{:02}", exp.abs());
    }
    let n = digits.len() as i32;
    if point <= 0 {
        format!("{sign}0.{}{digits}", "0".repeat((-point) as usize))
    } else if point >= n {
        format!("{sign}{digits}{}.0", "0".repeat((point - n) as usize))
    } else {
        let (a, b) = digits.split_at(point as usize);
        format!("{sign}{a}.{b}")
    }
}

/// A float as a JSON number, written as Python writes it.
pub(crate) fn float(f: f64) -> Value {
    if !f.is_finite() {
        return Value::Null;
    }
    serde_json::from_str(&float_repr(f)).unwrap_or(Value::Null)
}

/// A JSON number as json.loads then str() (or json.dumps) gives it: an int's digits, a float's repr.
pub(crate) fn number(n: &serde_json::Number) -> String {
    let text = n.to_string();
    if text.contains(['.', 'e', 'E']) {
        let f: f64 = text.parse().unwrap_or(f64::NAN);
        return match f {
            f if f.is_infinite() && f > 0.0 => "Infinity".into(),
            f if f.is_infinite() => "-Infinity".into(),
            f => float_repr(f),
        };
    }
    match text.strip_prefix('-') {
        Some(digits) if digits.trim_start_matches('0').is_empty() => "0".into(),
        _ => text,
    }
}

/// Python's str() of a JSON value (None, True, 3, 0.5, the text itself; containers as json.dumps would not: repr).
pub(crate) fn str_of(value: &Value) -> String {
    match value {
        Value::Null => "None".into(),
        Value::Bool(b) => if *b { "True" } else { "False" }.into(),
        Value::Number(n) => {
            let s = number(n);
            match s.as_str() {
                "Infinity" => "inf".into(),
                "-Infinity" => "-inf".into(),
                _ => s,
            }
        }
        Value::String(s) => s.clone(),
        other => dumps(other, true, None),
    }
}

fn escape(out: &mut String, text: &str, ascii: bool) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\x08' => out.push_str("\\b"),
            '\x0c' => out.push_str("\\f"),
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

fn dump(out: &mut String, value: &Value, ascii: bool, indent: Option<usize>, level: usize) {
    let newline = |out: &mut String, level: usize| {
        if let Some(n) = indent {
            out.push('\n');
            out.push_str(&" ".repeat(n * level));
        }
    };
    let item_sep = if indent.is_some() { "," } else { ", " };
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => out.push_str(&number(n)),
        Value::String(s) => escape(out, s, ascii),
        Value::Array(items) if items.is_empty() => out.push_str("[]"),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                newline(out, level + 1);
                dump(out, item, ascii, indent, level + 1);
            }
            newline(out, level);
            out.push(']');
        }
        Value::Object(map) if map.is_empty() => out.push_str("{}"),
        Value::Object(map) => {
            out.push('{');
            for (i, (k, v)) in map.iter().enumerate() {
                if i > 0 {
                    out.push_str(item_sep);
                }
                newline(out, level + 1);
                escape(out, k, ascii);
                out.push_str(": ");
                dump(out, v, ascii, indent, level + 1);
            }
            newline(out, level);
            out.push('}');
        }
    }
}

/// json.dumps(value, ensure_ascii=ascii, indent=indent).
pub(crate) fn dumps(value: &Value, ascii: bool, indent: Option<usize>) -> String {
    let mut out = String::new();
    dump(&mut out, value, ascii, indent, 0);
    out
}

/// A run's end: its exit status, or killed at its timeout; its output (stdout and stderr together) all the same.
pub(crate) struct Merged {
    pub status: Option<ExitStatus>,
    pub output: Vec<u8>,
}

impl Merged {
    /// Python's returncode: the exit code, or minus the signal that ended it.
    pub fn returncode(&self) -> i32 {
        use std::os::unix::process::ExitStatusExt;
        self.status
            .map_or(-9, |s| s.code().unwrap_or_else(|| -s.signal().unwrap_or(0)))
    }
}

/// argv run with nothing on its stdin and its stdout and stderr in one pipe, read till it ends (status Some), or
/// killed once timeout's passed (status None) and read till then.
pub(crate) fn run_merged(argv: &[String], timeout: Duration) -> io::Result<Merged> {
    let (mut reader, writer) = io::pipe()?;
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .stdin(Stdio::null())
        .stdout(writer.try_clone()?)
        .stderr(writer);
    let spawned = command.spawn();
    drop(command); // (the pipe's writing ends ours no more: its end read once the program's gone)
    let mut child: Child = spawned?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = reader.read_to_end(&mut out);
        let _ = tx.send(out);
    });
    match rx.recv_timeout(timeout) {
        Ok(output) => Ok(Merged {
            status: Some(child.wait()?),
            output,
        }),
        Err(_) => {
            let _ = child.kill();
            let output = rx.recv().unwrap_or_default();
            let _ = child.wait();
            Ok(Merged {
                status: None,
                output,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn floats_as_python_writes_them() {
        for (f, s) in [
            (1.0, "1.0"),
            (0.25, "0.25"),
            (1e16, "1e+16"),
            (1234567890123456.0, "1234567890123456.0"),
            (1e-5, "1e-05"),
            (0.0001, "0.0001"),
            (187000000.0, "187000000.0"),
            (-0.0, "-0.0"),
            (1.5e-7, "1.5e-07"),
            (123.456, "123.456"),
        ] {
            assert_eq!(float_repr(f), s);
        }
    }

    #[test]
    fn dumps_as_python() {
        let v: Value = serde_json::from_str(r#"{"a": [1, 2.50, {}], "é": "x\u007f", "n": null}"#).unwrap();
        assert_eq!(
            dumps(&v, true, None),
            r#"{"a": [1, 2.5, {}], "é": "x\u007f", "n": null}"#
        );
        assert_eq!(
            dumps(&v, false, Some(2)),
            "{\n  \"a\": [\n    1,\n    2.5,\n    {}\n  ],\n  \"é\": \"x\u{7f}\",\n  \"n\": null\n}"
        );
        assert_eq!(dumps(&json!("😀"), true, None), "\"\\ud83d\\ude00\"");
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
}
