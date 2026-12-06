//! Files written whole, byte for byte as Python's baudelib.atomicfile writes them: a temporary file beside the path
//! put in its place, so a reader never sees half of one. JSON as Python's json.dumps writes it (separators, indent,
//! ASCII escapes, float exponents), so a host can be swapped either way on the same state folder. A full disk doesn't
//! fail a write that isn't strict: the one before is kept, said once, and the host carries on in memory.

use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{self, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::Mutex,
};

use serde::Serialize;
use serde_json::{Value, ser::Formatter};

/// Paths a full disk kept from being written, said once each till they're written again.
static SAID: Mutex<BTreeSet<PathBuf>> = Mutex::new(BTreeSet::new());

/// How a file's written: Python's mode (None: 0o666 less the umask), and whether a full disk is an error.
#[derive(Clone, Copy, Default)]
pub(crate) struct Options {
    pub mode: Option<u32>,
    pub strict: bool,
}

/// bytes written to path whole. Ok(false) if the disk's full and it isn't strict (the file as it was).
pub(crate) fn write(path: &Path, bytes: &[u8], options: Options) -> io::Result<bool> {
    let folder = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy())
        .unwrap_or_default();
    let thread = format!("{:?}", std::thread::current().id());
    let thread: String = thread.chars().filter(char::is_ascii_digit).collect();
    let tmp = folder.join(format!(".{name}.{}.{thread}.tmp", std::process::id()));
    let result = (|| {
        fs::create_dir_all(folder)?;
        let mut file = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(options.mode.unwrap_or(0o666))
            .open(&tmp)?;
        file.write_all(bytes)?;
        drop(file);
        fs::rename(&tmp, path)
    })();
    match result {
        Ok(()) => {
            SAID.lock().unwrap().remove(path);
            Ok(true)
        }
        Err(error) => {
            let _ = fs::remove_file(&tmp);
            let full = matches!(error.raw_os_error(), Some(libc::ENOSPC | libc::EDQUOT));
            if !full || options.strict {
                return Err(error);
            }
            if SAID.lock().unwrap().insert(path.to_owned()) {
                eprintln!(
                    "baude-server: disk full: {} not saved (kept in memory; the one before stays)",
                    path.display()
                );
            }
            Ok(false)
        }
    }
}

/// value as Python's json.dumps(value, indent=indent) writes it.
pub(crate) fn dumps(value: &Value, indent: Option<usize>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut ser = serde_json::Serializer::with_formatter(&mut out, Python::new(indent));
    value
        .serialize(&mut ser)
        .expect("a JSON value always serializes");
    out
}

/// value as Python's json.dumps(value, ensure_ascii=False) writes it (a task run's log lines).
pub(crate) fn dumps_unicode(value: &Value) -> Vec<u8> {
    let mut out = Vec::new();
    let mut formatter = Python::new(None);
    formatter.ascii = false;
    let mut ser = serde_json::Serializer::with_formatter(&mut out, formatter);
    value
        .serialize(&mut ser)
        .expect("a JSON value always serializes");
    out
}

/// value written to path as JSON, as Python's atomicfile.write_json does.
pub(crate) fn write_json(
    path: &Path,
    value: &Value,
    indent: Option<usize>,
    options: Options,
) -> io::Result<bool> {
    write(path, &dumps(value, indent), options)
}

/// json.dumps' formatting: ", " and ": " between items flat, "," and newlines indented; ensure_ascii's escapes.
struct Python {
    indent: Option<usize>,
    ascii: bool,
    depth: usize,
    has_value: bool,
}

impl Python {
    fn new(indent: Option<usize>) -> Self {
        Self {
            indent,
            ascii: true,
            depth: 0,
            has_value: false,
        }
    }

    fn newline<W: ?Sized + Write>(&self, out: &mut W) -> io::Result<()> {
        if let Some(n) = self.indent {
            out.write_all(b"\n")?;
            for _ in 0..n * self.depth {
                out.write_all(b" ")?;
            }
        }
        Ok(())
    }

    fn begin<W: ?Sized + Write>(&mut self, out: &mut W, open: &[u8]) -> io::Result<()> {
        self.depth += 1;
        self.has_value = false;
        out.write_all(open)
    }

    fn end<W: ?Sized + Write>(&mut self, out: &mut W, close: &[u8]) -> io::Result<()> {
        self.depth -= 1;
        if self.has_value {
            self.newline(out)?;
        }
        out.write_all(close)
    }

    fn item<W: ?Sized + Write>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        if !first {
            out.write_all(if self.indent.is_some() { b"," } else { b", " })?;
        }
        self.newline(out)
    }
}

impl Formatter for Python {
    fn begin_array<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.begin(out, b"[")
    }

    fn end_array<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.end(out, b"]")
    }

    fn begin_array_value<W: ?Sized + Write>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        self.item(out, first)
    }

    fn end_array_value<W: ?Sized + Write>(&mut self, _out: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn begin_object<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.begin(out, b"{")
    }

    fn end_object<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
        self.end(out, b"}")
    }

    fn begin_object_key<W: ?Sized + Write>(&mut self, out: &mut W, first: bool) -> io::Result<()> {
        self.item(out, first)
    }

    fn begin_object_value<W: ?Sized + Write>(&mut self, out: &mut W) -> io::Result<()> {
        out.write_all(b": ")
    }

    fn end_object_value<W: ?Sized + Write>(&mut self, _out: &mut W) -> io::Result<()> {
        self.has_value = true;
        Ok(())
    }

    fn write_string_fragment<W: ?Sized + Write>(
        &mut self,
        out: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        if !self.ascii {
            return out.write_all(fragment.as_bytes());
        }
        // ensure_ascii: everything past ~ (DEL too) as \uXXXX, astral characters as surrogate pairs.
        let mut start = 0;
        for (at, c) in fragment.char_indices() {
            if c.is_ascii() && c != '\x7f' {
                continue;
            }
            out.write_all(&fragment.as_bytes()[start..at])?;
            let mut units = [0u16; 2];
            for unit in c.encode_utf16(&mut units) {
                write!(out, "\\u{unit:04x}")?;
            }
            start = at + c.len_utf8();
        }
        out.write_all(&fragment.as_bytes()[start..])
    }

    fn write_number_str<W: ?Sized + Write>(&mut self, out: &mut W, number: &str) -> io::Result<()> {
        out.write_all(python_float(number).as_bytes())
    }

    fn write_f64<W: ?Sized + Write>(&mut self, out: &mut W, value: f64) -> io::Result<()> {
        let text =
            serde_json::Number::from_f64(value).map_or_else(|| "NaN".to_owned(), |n| n.to_string());
        out.write_all(python_float(&text).as_bytes())
    }
}

/// A number as Python's repr says it: exponents signed and two digits at least (1e+16, 1.5e-07).
fn python_float(number: &str) -> String {
    let Some((mantissa, exponent)) = number.split_once(['e', 'E']) else {
        return number.to_owned();
    };
    let (sign, digits) = match exponent.as_bytes().first() {
        Some(b'-') => ("-", &exponent[1..]),
        Some(b'+') => ("+", &exponent[1..]),
        _ => ("+", exponent),
    };
    format!("{mantissa}e{sign}{digits:0>2}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn flat_json_is_written_as_python_dumps_it() {
        let value = json!({"a": [1, 2.5, "é😀\x7f"], "b": {}, "c": [], "d": null});
        assert_eq!(
            String::from_utf8(dumps(&value, None)).unwrap(),
            "{\"a\": [1, 2.5, \"\\u00e9\\ud83d\\ude00\\u007f\"], \"b\": {}, \"c\": [], \"d\": null}"
        );
    }

    #[test]
    fn indented_json_is_written_as_python_dumps_it() {
        let value = json!({"a": [1, {"b": 2}], "e": {}});
        assert_eq!(
            String::from_utf8(dumps(&value, Some(1))).unwrap(),
            "{\n \"a\": [\n  1,\n  {\n   \"b\": 2\n  }\n ],\n \"e\": {}\n}"
        );
    }

    #[test]
    fn exponents_are_written_as_python_repr_has_them() {
        assert_eq!(python_float("1e16"), "1e+16");
        assert_eq!(python_float("1.5e-7"), "1.5e-07");
        assert_eq!(python_float("12.5"), "12.5");
    }
}
