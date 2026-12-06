//! Python's str methods where Rust's differ, for answers that must match the Python daemon's to the byte:
//! str.splitlines (it ends a line at \r, \x0b, \x0c, \x1c-\x1e, \x85,   and   too), str.split() and
//! str.strip() (Python's whitespace has \x1c-\x1f in it), int() of a string, and str.casefold for sorting.

/// Is c whitespace as Python's str.isspace says?
pub(crate) fn is_space(c: char) -> bool {
    matches!(c, '\t'..='\r' | '\x1c'..='\x1f' | ' ' | '\u{85}' | '\u{a0}' | '\u{1680}')
        || ('\u{2000}'..='\u{200a}').contains(&c)
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}')
}

/// str.strip()
pub(crate) fn strip(text: &str) -> &str {
    text.trim_matches(is_space)
}

/// str.split()
pub(crate) fn split(text: &str) -> Vec<&str> {
    text.split(is_space).filter(|s| !s.is_empty()).collect()
}

/// str.splitlines()
pub(crate) fn splitlines(text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = text.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        let ends = matches!(
            c,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if !ends {
            continue;
        }
        out.push(&text[start..i]);
        start = i + c.len_utf8();
        if c == '\r' && chars.peek().is_some_and(|(_, n)| *n == '\n') {
            chars.next();
            start += 1;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// int(text) of a decimal string (spaces around it, a sign, _ between digits), or None where Python raises.
pub(crate) fn int(text: &str) -> Option<i64> {
    let t = strip(text);
    let (negative, digits) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    if digits.is_empty() || digits.starts_with('_') || digits.ends_with('_') || digits.contains("__") {
        return None;
    }
    let mut n: i64 = 0;
    for c in digits.chars().filter(|c| *c != '_') {
        n = n.checked_mul(10)?.checked_add(c.to_digit(10)? as i64)?;
    }
    Some(if negative { -n } else { n })
}

/// str.casefold(), as near as sorting folder names needs it.
pub(crate) fn casefold(text: &str) -> String {
    text.chars()
        .flat_map(|c| match c {
            'ß' => "ss".chars().collect::<Vec<_>>(),
            c => c.to_lowercase().collect(),
        })
        .collect()
}

/// Python's sort of strings: by code point (Rust's &str order is by UTF-8 bytes, which is the same).
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_python() {
        assert_eq!(splitlines("a\nb\r\nc\rd\x1ee\n"), vec!["a", "b", "c", "d", "e"]);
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
