//! Baude's words (schema/copy), as every app says them: `say("sidebar.new_session", &[])`. Placeholders are
//! MessageFormat 2's `{$name}`; a `.input {$n :number} .match $n one {{…}} * {{…}}` message picks its variant by the
//! argument (`one` for 1, a literal key for an exact match, `*` otherwise), as the Python app's wording.say does.

use std::sync::LazyLock;

use serde_json::Value;

static COPY: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!(concat!(env!("OUT_DIR"), "/copy.json"))).unwrap()
});

/// The message `file.key` with its arguments filled in. An unknown key is said as itself.
pub fn say(key: &str, args: &[(&str, &str)]) -> String {
    let Some((file, name)) = key.split_once('.') else {
        return key.into();
    };
    let Some(message) = COPY[file][name].as_str() else {
        return key.into();
    };
    fill(pick(message, args), args)
}

fn pick<'a>(message: &'a str, args: &[(&str, &str)]) -> &'a str {
    let Some(rest) = message.split_once(".match ").map(|(_, rest)| rest) else {
        return message;
    };
    let (selector, mut variants) = rest.split_once(' ').unwrap_or((rest, ""));
    let value = args
        .iter()
        .find(|(name, _)| Some(*name) == selector.strip_prefix('$'))
        .map(|(_, value)| *value);
    let mut fallback = "";
    while let Some((key, after)) = variants.trim_start().split_once(" {{") {
        let Some(end) = closing(after) else { break };
        let body = &after[..end];
        let matched = match key {
            "*" => {
                fallback = body;
                false
            }
            "one" => value == Some("1"),
            literal => value == Some(literal),
        };
        if matched {
            return body;
        }
        variants = &after[end + 2..];
    }
    fallback
}

/// Where a `{{…}}` body ends: the `}}` that closes it, past any `{$name}` inside.
fn closing(body: &str) -> Option<usize> {
    let bytes = body.as_bytes();
    let mut depth = 0usize;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' if depth > 0 => depth -= 1,
            b'}' if bytes.get(i + 1) == Some(&b'}') => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn fill(text: &str, args: &[(&str, &str)]) -> String {
    let mut out = text.to_owned();
    for (name, value) in args {
        out = out.replace(&format!("{{${name}}}"), value);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::say;

    #[test]
    fn says_plain_placeholder_and_plural_messages() {
        assert_eq!(say("sidebar.new_session", &[]), "New session");
        assert_eq!(
            say(
                "sidebar.folder_on_host",
                &[("folder", "~/app"), ("host", "Mac")]
            ),
            "~/app on Mac"
        );
        assert_eq!(say("sidebar.archive_n", &[("n", "3")]), "Archive 3 Chats");
        assert_eq!(
            say("bot_memory.changes_position", &[("n", "1"), ("index", "1")]),
            "1 change"
        );
        assert_eq!(
            say("bot_memory.changes_position", &[("n", "2"), ("index", "1")]),
            "2 changes · 1 of 2"
        );
        assert_eq!(say("nope.missing", &[]), "nope.missing");
    }
}
