//! The / list over the chat's box (chatinput.SlashCompleter): Baude's own commands, handled by the app and never sent
//! to the agent (/new, /cd, /btw), then Claude Code's (its host's init: commands), as they're typed. When a /word is
//! one (the prompt's first word, or a / just typed at a word's start, not in code nor a path), how they rank, and what
//! a message that's one of Baude's own asks for (local).

use serde::Deserialize;

use crate::copy::say;

/// One command: its name (without /), what it does, its arguments, its other names, and whether it's Claude Code's own.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
pub struct Command {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default, rename = "argumentHint")]
    pub argument_hint: String,
    #[serde(default)]
    pub aliases: Vec<String>,
    /// Claude Code's own (its logo beside it), not Baude's.
    #[serde(skip)]
    pub claude: bool,
}

/// Baude's own: handled here, never sent to the agent.
pub fn local_commands() -> Vec<Command> {
    let one = |name: &str, hint: &str, aliases: &[&str]| Command {
        name: name.to_owned(),
        description: say(&format!("slash_commands.{name}"), &[]),
        argument_hint: hint.to_owned(),
        aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
        claude: false,
    };
    vec![one("new", "", &["clear"]), one("cd", "<path>", &[]), one("btw", "<question>", &[])]
}

/// Every command: Baude's own, then the agent's (as its host's init lists them), by name, none of Baude's names again.
pub fn commands(agents: &[Command]) -> Vec<Command> {
    let mut all = local_commands();
    let taken: Vec<String> = all.iter().flat_map(|c| std::iter::once(c.name.clone()).chain(c.aliases.clone())).collect();
    let mut theirs: Vec<Command> = agents
        .iter()
        .filter(|c| !c.name.is_empty() && !taken.contains(&c.name))
        .cloned()
        .map(|mut c| {
            c.claude = true;
            c
        })
        .collect();
    theirs.sort_by(|a, b| a.name.cmp(&b.name));
    all.extend(theirs);
    all
}

/// The agent's commands as a host's init gives them (Info's init: {commands: [...]}).
pub fn from_init(init: Option<&std::collections::BTreeMap<String, serde_json::Value>>) -> Vec<Command> {
    init.and_then(|i| i.get("commands"))
        .and_then(|c| serde_json::from_value::<Vec<Command>>(c.clone()).ok())
        .unwrap_or_default()
}

/// Start completion only on a directly typed slash. Once open, edits to the
/// same word keep filtering it. A pasted first word never starts completion.
pub fn completion(
    text: &str,
    caret: usize,
    open: Option<usize>,
    edit: Option<(usize, Option<char>)>,
) -> Option<(usize, String)> {
    let slash = match edit {
        Some((at, Some('/'))) if at.checked_add(1) == Some(caret) => at,
        Some((start, _)) => open.filter(|at| *at < start)?,
        _ => open?,
    };
    word(text, caret, Some(slash)).filter(|(at, _)| *at == slash)
}

/// The /word the caret's at the end of (its byte start, what's typed after the /, lowercase), if it's one to complete:
/// the caret's at its end (a space, a new line or the end next), it's the prompt's first word or its / was just typed
/// (typed: that /'s byte, if one was), and it's not in code.
pub fn word(text: &str, caret: usize, typed: Option<usize>) -> Option<(usize, String)> {
    let before = text.get(..caret)?;
    let start = before.rfind(|c: char| c.is_whitespace()).map_or(0, |at| at + before[at..].chars().next().map_or(1, char::len_utf8));
    let word = &before[start..];
    let q = word.strip_prefix('/')?;
    if text[caret..].chars().next().is_some_and(|c| !c.is_whitespace()) {
        return None;
    }
    if start != 0 && Some(start) != typed {
        return None;
    }
    if crate::ref_search::in_code(text, text[..start].chars().count()) {
        return None;
    }
    // (a path's, not a command)
    if q.contains('/') {
        return None;
    }
    Some((start, q.to_lowercase()))
}

/// The commands that fit what's typed, best first: names starting with it, then other names, then containing it, then
/// what they do mentioning it.
pub fn matches(all: &[Command], q: &str) -> Vec<Command> {
    let rank = |c: &Command| -> Option<u8> {
        let name = c.name.to_lowercase();
        let aliases: Vec<String> = c.aliases.iter().map(|a| a.to_lowercase()).collect();
        if name.starts_with(q) {
            Some(0)
        } else if aliases.iter().any(|a| a.starts_with(q)) {
            Some(1)
        } else if name.contains(q) || aliases.iter().any(|a| a.contains(q)) {
            Some(2)
        } else if !q.is_empty() && c.description.to_lowercase().contains(q) {
            Some(3)
        } else {
            None
        }
    };
    let mut scored: Vec<(u8, &Command)> = all.iter().filter_map(|c| Some((rank(c)?, c))).collect();
    scored.sort_by_key(|(r, _)| *r);
    scored.into_iter().map(|(_, c)| c.clone()).collect()
}

/// What a command's row says beside its name: its other names, its arguments, the first line of what it does.
pub fn about(c: &Command) -> String {
    let also = c.aliases.iter().map(|a| format!("/{a}")).collect::<Vec<_>>().join(", ");
    let also = (!also.is_empty()).then(|| say("slash_commands.also", &[("names", also.as_str().into())]));
    [also, (!c.argument_hint.is_empty()).then(|| c.argument_hint.clone()), c.description.lines().next().map(str::to_owned)]
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" · ")
}

/// What a message that's one of Baude's own asks for (it's never sent).
#[derive(Clone, Debug, PartialEq)]
pub enum Local {
    /// /new, /clear: a fresh session.
    New,
    /// /cd <path>: the conversation moved to another folder (relative to the chat's).
    Cd(String),
    /// /login [args]: Claude signed in to again on the chat's machine, in the chat (its login card); args claude
    /// auth login's (--console, --sso, --email <address>).
    Login(Vec<String>),
    /// /logout: Claude signed out of on this machine (another's signs out there).
    Logout,
}

/// The message as one of Baude's own commands (/btw is side_questions::btw's), or None.
pub fn local(text: &str) -> Option<Local> {
    let text = text.trim();
    let (name, rest) = text.strip_prefix('/')?.split_once(char::is_whitespace).map_or((&text[1..], ""), |(n, r)| (n, r.trim()));
    match name {
        "new" | "clear" if rest.is_empty() => Some(Local::New),
        // (alone: home, as cd alone is)
        "cd" => Some(Local::Cd(if rest.is_empty() { "~".to_owned() } else { rest.to_owned() })),
        "login" => Some(Local::Login(rest.split_whitespace().map(str::to_owned).collect())),
        "logout" if rest.is_empty() => Some(Local::Logout),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chat_sign_in_and_sign_out_are_local_commands() {
        assert_eq!(local("/login"), Some(Local::Login(Vec::new())));
        assert_eq!(
            local(" /login --sso  --email person@example.com "),
            Some(Local::Login(vec!["--sso".into(), "--email".into(), "person@example.com".into()]))
        );
        assert_eq!(local("/logout  "), Some(Local::Logout));
        assert_eq!(local("/logout later"), None);
        assert_eq!(local("explain /login"), None);
    }

    #[test]
    fn completion_requires_a_typed_slash_and_tracks_the_same_word() {
        for prefix in ["", "hi ", "文\n", "🙂 "] {
            let at = prefix.len();
            let start = format!("{prefix}/");
            assert_eq!(completion(&start, start.len(), None, None), None);
            assert_eq!(completion(&start, start.len(), None, Some((at, Some('/')))), Some((at, String::new())));
            let word = format!("{prefix}/ne");
            assert_eq!(completion(&word, word.len(), None, None), None);
            assert_eq!(completion(&word, word.len(), Some(at), Some((at + 2, Some('e')))), Some((at, "ne".into())));
        }
        assert_eq!(completion("x/", 2, None, Some((1, Some('/')))), None);
        assert_eq!(completion("/n", 2, None, Some((1, Some('n')))), None);
        assert_eq!(completion("a /", 3, None, Some((0, Some('/')))), None);
    }

    #[test]
    fn replacing_an_open_slash_closes_it_and_ime_commit_can_open_it() {
        assert_eq!(completion("/", 1, None, Some((0, None))), None);
        let (at, _) = completion("/", 1, None, Some((0, Some('/')))).unwrap();
        assert_eq!(completion("/n", 2, Some(at), Some((1, Some('n')))), Some((0, "n".into())));
        assert_eq!(completion("/", 1, Some(at), Some((1, None))), Some((0, String::new())));
        assert_eq!(completion("/cd", 3, Some(at), Some((0, None))), None);
    }

    #[test]
    fn a_slash_word_is_one_at_the_start_or_just_typed_not_in_code_or_a_path() {
        assert_eq!(word("/ne", 3, None), Some((0, "ne".into())));
        assert_eq!(word("hello /co", 9, None), None, "not the first word, not just typed");
        assert_eq!(word("hello /co", 9, Some(6)), Some((6, "co".into())));
        assert_eq!(word("/src/app", 8, None), None, "a path");
        assert_eq!(word("`/ne", 4, None), None, "in code");
        assert_eq!(word("/new now", 4, None), Some((0, "new".into())));
        assert_eq!(word("/newx", 3, None), None, "the caret's not at its end");
    }

    #[test]
    fn baudes_own_first_then_claudes_ranked_as_typed() {
        let claude: Vec<Command> = serde_json::from_str(r#"[{"name":"compact","description":"Clear history but keep a summary","argumentHint":"<instructions>"},{"name":"new","description":"theirs"}]"#).unwrap();
        let all = commands(&claude);
        assert_eq!(all.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["new", "cd", "btw", "compact"]);
        assert!(all[3].claude);
        assert_eq!(matches(&all, "c")[0].name, "cd");
        assert_eq!(matches(&all, "cle")[0].name, "new", "its alias /clear");
        assert_eq!(matches(&all, "summary")[0].name, "compact", "what it does");
        assert_eq!(local("/clear"), Some(Local::New));
        assert_eq!(local("/cd ../other"), Some(Local::Cd("../other".into())));
        assert_eq!(local("/cd"), Some(Local::Cd("~".into())));
        assert_eq!(local("/compact"), None);
    }
}
