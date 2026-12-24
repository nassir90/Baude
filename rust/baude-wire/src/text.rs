//! What a host and its heads both read out of text the same way.

/// Whether s is an id a host takes: 1 to 64 letters, digits, _ and -, starting with a letter or digit.
pub fn is_id(s: &str) -> bool {
    s.len() <= 64
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
}

/// Whether this can be given to ssh as where to go: a name, user@host or an address, not an option.
pub fn is_ssh_dest(dest: &str) -> bool {
    !dest.is_empty()
        && !dest.starts_with('-')
        && dest.bytes().all(|c| c.is_ascii_alphanumeric() || b"_.@%:[]+-".contains(&c))
}

/// text without the <system-reminder> blocks a client put before it.
pub fn strip_reminders(text: &str) -> &str {
    let mut rest = text;
    while let Some(after) = rest.trim_start().strip_prefix("<system-reminder>") {
        let Some(end) = after.find("</system-reminder>") else { break };
        rest = &after[end + "</system-reminder>".len()..];
    }
    if std::ptr::eq(rest, text) { text } else { rest.trim_start() }
}

/// The HTML escapes of text undone (an apostrophe's both ways: &#39; and &#x27;).
pub fn unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#x27;", "'")
        .replace("&amp;", "&")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_and_ssh_destinations_are_known() {
        assert!(is_id("a") && is_id("0b_-") && is_id(&"x".repeat(64)));
        assert!(!is_id("") && !is_id("-a") && !is_id("a b") && !is_id(&"x".repeat(65)));
        assert!(is_ssh_dest("me@host.local") && is_ssh_dest("[::1]"));
        assert!(!is_ssh_dest("") && !is_ssh_dest("-oProxyCommand=x") && !is_ssh_dest("a b"));
    }

    #[test]
    fn reminders_before_a_message_are_left_out() {
        assert_eq!(strip_reminders("<system-reminder>a</system-reminder>\n <system-reminder>b</system-reminder>\n\nhi "), "hi ");
        assert_eq!(strip_reminders(" hi <system-reminder>a</system-reminder>"), " hi <system-reminder>a</system-reminder>");
        assert_eq!(strip_reminders("<system-reminder>never shut"), "<system-reminder>never shut");
    }

    #[test]
    fn escapes_are_undone_once() {
        assert_eq!(unescape("&lt;b&gt; &quot;it&#39;s&quot; it&#x27;s &amp;lt;"), "<b> \"it's\" it's &lt;");
    }
}
