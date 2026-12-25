//! Find in a chat (⌘F): what a chat's blocks say, the matches of what's looked for in them, and
//! the bar's count. A match is an occurrence of the words, any case, in a block's text: (block, nth in it), in the
//! chat's order; the apps shade them where they're drawn, the current one stronger.

use std::sync::Arc;

use crate::{copy::say, history::ChatBlock};

/// A block's text as find looks in it: what's said and drawn as text (yours, the replies, thinking); a tool call's
/// card shows its name, its input and output only opened, so it isn't looked in.
pub fn block_text(block: &ChatBlock) -> &str {
    match block {
        ChatBlock::User(t) | ChatBlock::StartPrompt { text: t, .. } | ChatBlock::Reply(t) | ChatBlock::Thinking(t) => t,
        ChatBlock::Tool(_) => "",
        ChatBlock::Compaction(c) => c.summary.as_deref().unwrap_or(""),
        ChatBlock::TaskNote(n) => &n.desc,
        ChatBlock::Fold { text, .. } => text,
        ChatBlock::Tools(_) | ChatBlock::Interrupted | ChatBlock::Pictures(_) => "",
        ChatBlock::Note(n) => &n.text,
        ChatBlock::ApiError(t) => t,
        ChatBlock::InboxReply(r) => r.wrote.as_deref().unwrap_or(&r.title),
    }
}

/// Where query is in text, any case: each occurrence's byte range in text.
pub fn occurrences(text: &str, query: &str) -> Vec<(usize, usize)> {
    let query = query.trim();
    if query.is_empty() {
        return Vec::new();
    }
    let lower = text.to_lowercase();
    let needle = query.to_lowercase();
    // (lower-casing can change a text's length: matched on it only where it doesn't, else on the text as it is)
    let (hay, needle) = if lower.len() == text.len() {
        (lower.as_str(), needle)
    } else {
        (text, query.to_owned())
    };
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(at) = hay[from..].find(&needle) {
        let start = from + at;
        out.push((start, start + needle.len()));
        from = start + needle.len().max(1);
    }
    out
}

/// Every match in the chat: (block index, nth match in that block), in order.
pub fn matches(blocks: &[Arc<ChatBlock>], query: &str) -> Vec<(usize, usize)> {
    blocks
        .iter()
        .enumerate()
        .flat_map(|(i, b)| (0..occurrences(block_text(b), query).len()).map(move |n| (i, n)))
        .collect()
}

/// The bar's count: "3 of 12", or "No matches" (nothing looked for: nothing). more: an earlier part of the chat
/// isn't held, so there may be more in it ("3 of 12+"; none in what's held, Enter looks there).
pub fn count(at: Option<usize>, total: usize, query: &str, more: bool) -> String {
    if query.trim().is_empty() {
        return String::new();
    }
    if total == 0 {
        return say(if more { "find.earlier" } else { "find.no_matches" }, &[]);
    }
    let at = at.map_or(0, |at| at + 1);
    let key = if more { "find.match_of_more" } else { "find.match_of" };
    say(key, &[("at", at.to_string().into()), ("total", total.to_string().into())])
}

/// The next match from at (forward, or back), wrapping round.
pub fn step(at: Option<usize>, total: usize, forward: bool) -> Option<usize> {
    if total == 0 {
        return None;
    }
    Some(match (at, forward) {
        (None, true) => 0,
        (None, false) => total - 1,
        (Some(a), true) => (a + 1) % total,
        (Some(a), false) => (a + total - 1) % total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_any_case_and_steps_round() {
        let blocks = vec![
            Arc::new(ChatBlock::User("Fix the Login bug".into())),
            Arc::new(ChatBlock::Reply("The login form's bug: login twice.".into())),
        ];
        let m = matches(&blocks, "login");
        assert_eq!(m, [(0, 0), (1, 0), (1, 1)]);
        assert_eq!(occurrences("Fix the Login bug", "LOGIN"), [(8, 13)]);
        assert_eq!(step(Some(2), 3, true), Some(0));
        assert_eq!(step(Some(0), 3, false), Some(2));
        assert_eq!(count(Some(0), 3, "login", false), "1 of 3");
        assert_eq!(count(Some(0), 3, "login", true), "1 of 3+");
        assert_eq!(count(None, 0, "zz", false), say("find.no_matches", &[]));
        assert_eq!(count(None, 0, "zz", true), say("find.earlier", &[]));
        assert!(matches(&blocks, "  ").is_empty());
    }
}
