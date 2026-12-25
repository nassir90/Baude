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

/// What a message says of a file sent with it: a link to where it is on its chat's host, for its agent to open and for
/// the apps to show, and its size. copied_from: where the one it's a copy of is, if that's on the same machine.
pub fn attached_file(path: &str, size: &str, copied_from: Option<&str>) -> String {
    let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
    let from = copied_from.map(|from| format!(", copied from `{from}`")).unwrap_or_default();
    format!("Attached file: [{name}](<{path}>) ({size}{from})")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_attached_file_is_said_with_where_it_is() {
        assert_eq!(attached_file("/a b/room.mp4", "12 MB", None), "Attached file: [room.mp4](</a b/room.mp4>) (12 MB)");
        assert_eq!(attached_file("C:\\x\\a.txt", "1 kB", Some("D:\\a.txt")), "Attached file: [a.txt](<C:\\x\\a.txt>) (1 kB, copied from `D:\\a.txt`)");
    }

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
