//! A key as a keyboard sends it to the program in a terminal (multiplexterm.key_bytes): what a Bot's `key` tool and
//! the phone's key row type.

const KEYS: &[(&str, &str)] = &[
    ("enter", "\r"),
    ("return", "\r"),
    ("tab", "\t"),
    ("escape", "\x1b"),
    ("esc", "\x1b"),
    ("backspace", "\x7f"),
    ("delete", "\x1b[3~"),
    ("up", "\x1b[A"),
    ("down", "\x1b[B"),
    ("right", "\x1b[C"),
    ("left", "\x1b[D"),
    ("home", "\x1b[H"),
    ("end", "\x1b[F"),
    ("pageup", "\x1b[5~"),
    ("pagedown", "\x1b[6~"),
    ("insert", "\x1b[2~"),
    ("space", " "),
    ("f1", "\x1bOP"),
    ("f2", "\x1bOQ"),
    ("f3", "\x1bOR"),
    ("f4", "\x1bOS"),
    ("f5", "\x1b[15~"),
    ("f6", "\x1b[17~"),
    ("f7", "\x1b[18~"),
    ("f8", "\x1b[19~"),
    ("f9", "\x1b[20~"),
    ("f10", "\x1b[21~"),
    ("f11", "\x1b[23~"),
    ("f12", "\x1b[24~"),
];

/// "Enter", "Up", "ctrl+c", "alt+b", "shift+tab", a character: the bytes the program gets.
pub fn key_bytes(name: &str) -> Result<String, String> {
    let parts: Vec<&str> = name.split('+').collect();
    let base = *parts.last().unwrap_or(&"");
    let mods: Vec<String> = parts[..parts.len() - 1]
        .iter()
        .map(|m| m.to_lowercase())
        .collect();
    let has = |names: &[&str]| mods.iter().any(|m| names.contains(&m.as_str()));
    if base.is_empty() {
        return Err(format!("no key in {name:?}"));
    }
    let low = base.to_lowercase();
    // (a key a terminal says by an escape (an arrow, Home, Page Up, an F key) with Shift, Alt or Ctrl held: xterm's
    // parameter for them in it, as VTE and iTerm send (Ctrl+← \e[1;5D, a shell's word back))
    let held = u8::from(has(&["shift"])) + 2 * u8::from(has(&["alt", "meta", "option"])) + 4 * u8::from(has(&["ctrl", "control"]));
    if held > 0
        && low != "tab"
        && let Some((_, bytes)) = KEYS.iter().find(|(k, _)| *k == low)
        && let Some(with) = modified(bytes, 1 + held)
    {
        return Ok(with);
    }
    let mut out = if let Some((_, bytes)) = KEYS.iter().find(|(k, _)| *k == low) {
        if has(&["shift"]) && low == "tab" {
            "\x1b[Z".to_string()
        } else {
            bytes.to_string()
        }
    } else if base.chars().count() == 1 {
        if has(&["shift"]) {
            base.to_uppercase()
        } else {
            base.to_string()
        }
    } else {
        return Err(format!(
            "no key {base:?} (Enter, Tab, Escape, Backspace, Delete, Up, Down, Left, Right, Home, End, PageUp, \
             PageDown, F1–F12, a character)"
        ));
    };
    if has(&["ctrl", "control"]) {
        let mut chars = out.chars();
        let (Some(c), None) = (chars.next(), chars.next()) else {
            return Err(format!("ctrl+{base} isn't a key a terminal is sent"));
        };
        let c = c.to_ascii_uppercase();
        out = if ('@'..='_').contains(&c) {
            char::from(c as u8 & 0x1f).to_string()
        } else {
            match c {
                '?' => "\x7f".into(),
                ' ' | '2' => "\0".into(),
                _ => out,
            }
        };
    }
    if has(&["alt", "meta", "option"]) {
        out.insert(0, '\x1b');
    }
    Ok(out)
}

/// An escape-sent key's bytes with xterm's modifier parameter m (1 + Shift 1, Alt 2, Ctrl 4): \e[A → \e[1;mA,
/// \e[5~ → \e[5;m~, \eOP → \e[1;mP. None: not such a key (Enter, Backspace, a character).
fn modified(bytes: &str, m: u8) -> Option<String> {
    if let Some(last) = bytes.strip_prefix("\x1bO") {
        return Some(format!("\x1b[1;{m}{last}"));
    }
    let rest = bytes.strip_prefix("\x1b[")?;
    match rest.strip_suffix('~') {
        Some(n) if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => Some(format!("\x1b[{n};{m}~")),
        _ if rest.len() == 1 && rest.chars().all(|c| c.is_ascii_uppercase()) => Some(format!("\x1b[1;{m}{rest}")),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::key_bytes;

    #[test]
    fn keys_as_a_keyboard_sends_them() {
        assert_eq!(key_bytes("Enter").unwrap(), "\r");
        assert_eq!(key_bytes("ctrl+c").unwrap(), "\x03");
        assert_eq!(key_bytes("ctrl+l").unwrap(), "\x0c");
        assert_eq!(key_bytes("alt+b").unwrap(), "\x1bb");
        assert_eq!(key_bytes("shift+tab").unwrap(), "\x1b[Z");
        assert_eq!(key_bytes("shift+a").unwrap(), "A");
        assert_eq!(key_bytes("ctrl+space").unwrap(), "\0");
        assert_eq!(key_bytes("F5").unwrap(), "\x1b[15~");
        // (with Shift, Alt or Ctrl: xterm's parameter, as a keyboard sends them)
        assert_eq!(key_bytes("ctrl+Left").unwrap(), "\x1b[1;5D");
        assert_eq!(key_bytes("shift+Up").unwrap(), "\x1b[1;2A");
        assert_eq!(key_bytes("alt+Right").unwrap(), "\x1b[1;3C");
        assert_eq!(key_bytes("ctrl+shift+End").unwrap(), "\x1b[1;6F");
        assert_eq!(key_bytes("ctrl+PageUp").unwrap(), "\x1b[5;5~");
        assert_eq!(key_bytes("shift+Delete").unwrap(), "\x1b[3;2~");
        assert_eq!(key_bytes("ctrl+F1").unwrap(), "\x1b[1;5P");
        assert_eq!(key_bytes("ctrl+F5").unwrap(), "\x1b[15;5~");
        assert_eq!(key_bytes("alt+Enter").unwrap(), "\x1b\r");
        assert!(key_bytes("Banana").is_err());
        assert!(key_bytes("ctrl+").is_err());
    }
}
