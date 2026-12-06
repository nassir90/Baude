//! /'s list over the box (chatinput.SlashCompleter): Baude's own commands, then claude's commands and skills, as
//! they're typed. It opens for the /word the caret's at the end of: the prompt's first word, or a / just typed at a
//! word's start (after a space or a new line), never one pasted, mid-word, in a path or a link, or in code.

use serde_json::Value;

use super::text::{Change, Edit, chars, in_code};
use crate::copy::say;

/// One command the list offers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Command {
    pub name: String,
    pub description: String,
    pub argument_hint: String,
    pub aliases: Vec<String>,
    /// Claude Code's own (its logo on the row), else a command line's.
    pub builtin: bool,
}

/// Baude's own commands, handled by it and never sent (chatinput.LOCAL_COMMANDS).
pub fn local_commands() -> Vec<Command> {
    let command = |name: &str, hint: &str, aliases: &[&str]| Command {
        name: name.into(),
        description: say(&format!("slash_commands.{name}"), &[]),
        argument_hint: hint.into(),
        aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
        builtin: false,
    };
    vec![
        command("new", "", &["clear"]),
        command("cd", "<path>", &[]),
        command("btw", "<question>", &[]),
        command("login", "[--console | --sso | --email <address>]", &[]),
        command("logout", "", &[]),
    ]
}

/// The list's commands: Baude's own, then claude's (initialize's commands) by name, none of Baude's again
/// (SlashCompleter.set_commands).
pub fn commands(claude: &[Value]) -> Vec<Command> {
    let mut all = local_commands();
    let seen: Vec<String> = all
        .iter()
        .flat_map(|c| std::iter::once(c.name.clone()).chain(c.aliases.clone()))
        .collect();
    let mut theirs: Vec<Command> = claude
        .iter()
        .filter_map(|c| {
            let name = c["name"].as_str().filter(|n| !n.is_empty())?;
            (!seen.iter().any(|s| s == name)).then(|| Command {
                name: name.to_owned(),
                description: c["description"].as_str().unwrap_or("").to_owned(),
                argument_hint: c["argumentHint"].as_str().unwrap_or("").to_owned(),
                aliases: c["aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                builtin: c["builtin"] == true,
            })
        })
        .collect();
    theirs.sort_by(|a, b| a.name.cmp(&b.name));
    all.extend(theirs);
    all
}

/// Where a / was just typed: the character offset of a one- or two-character insert's last /, as it went in
/// (SlashCompleter._inserting). The frontend keeps it as a mark that moves with the text.
pub fn typed_slash(inserted: &str, at: usize) -> Option<usize> {
    (inserted.contains('/') && chars(inserted) <= 2).then(|| {
        at + inserted
            .chars()
            .rev()
            .position(|c| c == '/')
            .map_or(0, |p| chars(inserted) - 1 - p)
    })
}

/// (where its / is, what's typed after it, lowercased) of the /word being typed, or None (SlashCompleter.word): the
/// caret at its end, and it's the prompt's first word or its / was just typed (`typed`), not in code, not a path.
pub fn word(text: &str, caret: usize, typed: Option<usize>) -> Option<(usize, String)> {
    let before: Vec<char> = text.chars().take(caret).collect();
    let next = text.chars().nth(caret);
    if next.is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    // (?:^|(?<=\s))/(\S*)$ on what's before the caret
    let start = before
        .iter()
        .rposition(|c| c.is_whitespace())
        .map_or(0, |i| i + 1);
    if before.get(start) != Some(&'/') {
        return None;
    }
    if start != 0 && Some(start) != typed {
        return None;
    }
    if in_code(text, start) {
        return None;
    }
    let q: String = before[start + 1..]
        .iter()
        .collect::<String>()
        .to_lowercase();
    if q.contains('/') {
        return None; // (a path's, not a command)
    }
    Some((start, q))
}

/// The commands matching q, best first: names starting with it, aliases starting with it, either containing it,
/// descriptions containing it (SlashCompleter.refresh).
pub fn matches<'a>(commands: &'a [Command], q: &str) -> Vec<&'a Command> {
    let rank = |c: &Command| {
        let name = c.name.to_lowercase();
        let aliases: Vec<String> = c.aliases.iter().map(|a| a.to_lowercase()).collect();
        if name.starts_with(q) {
            Some(0)
        } else if aliases.iter().any(|a| a.starts_with(q)) {
            Some(1)
        } else if std::iter::once(&name)
            .chain(&aliases)
            .any(|n| n.contains(q))
        {
            Some(2)
        } else if !q.is_empty() && c.description.to_lowercase().contains(q) {
            Some(3)
        } else {
            None
        }
    };
    let mut scored: Vec<(u8, &Command)> = commands
        .iter()
        .filter_map(|c| rank(c).map(|r| (r, c)))
        .collect();
    scored.sort_by_key(|(r, _)| *r);
    scored.into_iter().map(|(_, c)| c).collect()
}

/// A row's dim line: "also /alias · <argument hint> · <its description's first line>" (SlashCompleter._bind).
pub fn about(command: &Command) -> String {
    let also = command
        .aliases
        .iter()
        .map(|a| format!("/{a}"))
        .collect::<Vec<_>>()
        .join(", ");
    let also = if also.is_empty() {
        String::new()
    } else {
        say("slash_commands.also", &[("names", also.into())])
    };
    let first = command
        .description
        .trim()
        .lines()
        .next()
        .unwrap_or("")
        .to_owned();
    [also, command.argument_hint.clone(), first]
        .into_iter()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// The list's foot: "{n} found", or "Nothing found".
pub fn found(n: usize) -> String {
    if n > 0 {
        say("meta.found", &[("n", n.into())])
    } else {
        say("meta.nothing_found", &[])
    }
}

/// `insert` in place of what's from `start` to the caret, a space just after it taken too, the caret after it
/// (widgets.PickList.replace): a picked command ("/name "), or @name.
pub fn replace(text: &str, start: usize, caret: usize, insert: &str) -> Change {
    let end = if text.chars().nth(caret) == Some(' ') {
        caret + 1
    } else {
        caret
    };
    let to = start + chars(insert);
    Change {
        edits: vec![Edit::new(start, end, insert)],
        select: Some((to, to)),
    }
}

/// What's written is one of Baude's own commands, which go even while sending's gated (the context exhausted, a host
/// gone): /clear /new /cd /login /logout (WindowProc.send_box).
pub fn always_goes(typed: &str) -> bool {
    matches!(typed, "/clear" | "/new" | "/cd" | "/login" | "/logout")
        || typed.starts_with("/cd ")
        || typed.starts_with("/login ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn opens_at_the_first_word_or_a_slash_just_typed() {
        assert_eq!(word("/co", 3, None), Some((0, "co".into())));
        assert_eq!(word("hi /co", 6, None), None); // (pasted, not typed)
        assert_eq!(word("hi /co", 6, Some(3)), Some((3, "co".into())));
        assert_eq!(word("src/app", 7, Some(3)), None);
        assert_eq!(word("/a/b", 4, None), None);
        assert_eq!(word("/co x", 3, None), Some((0, "co".into())));
        assert_eq!(word("/cox", 3, None), None); // (mid-word)
        assert_eq!(word("`ls /", 5, Some(4)), None);
        assert_eq!(typed_slash("/", 4), Some(4));
        assert_eq!(typed_slash(" /", 4), Some(5));
    }

    #[test]
    fn ranks_names_then_aliases_then_descriptions() {
        let all = commands(&[
            json!({"name": "compact", "description": "Compact the conversation", "builtin": true}),
            json!({"name": "new", "description": "dup"}),
        ]);
        assert_eq!(all.len(), 6);
        let names = |q: &str| {
            matches(&all, q)
                .iter()
                .map(|c| c.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("c")[..2], ["cd".to_owned(), "compact".to_owned()]);
        assert_eq!(names("cle"), ["new"]);
        assert_eq!(names("conversation"), ["cd", "btw", "compact"]);
        assert_eq!(about(&all[0]), "also /clear · Start a fresh session");
    }

    #[test]
    fn picking_puts_the_command_in() {
        let c = replace("/co", 0, 3, "/compact ");
        assert_eq!(c.apply("/co"), "/compact ");
        assert_eq!(c.select, Some((9, 9)));
        assert!(always_goes("/cd ~/x") && !always_goes("/compact"));
    }
}
