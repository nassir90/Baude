//! The words every app shows, from schema/copy: `say("group.key", &[])`, or with
//! what's put in, `say("hosts.looking", &[("host", name.into())])`. A message is the subset of Unicode MessageFormat 2
//! the copy uses: text with `{$name}` (`{$n :number}` for a number, its thousands grouped), `\{`, `\}` and `\\` for
//! the characters themselves, or `.input` declarations, then `.match` on them and its variants, each keyed by an exact
//! value, English's plural category (`one`, `other`), or `*`.

use std::{collections::HashMap, sync::OnceLock};

include!(concat!(env!("OUT_DIR"), "/copy.rs"));

/// What's put in a message.
#[derive(Clone, Debug)]
pub enum Arg {
    Text(String),
    Number(f64),
}

impl From<&str> for Arg {
    fn from(text: &str) -> Self {
        Self::Text(text.to_owned())
    }
}

impl From<String> for Arg {
    fn from(text: String) -> Self {
        Self::Text(text)
    }
}

macro_rules! number_arg {
    ($($t:ty),*) => {$(
        impl From<$t> for Arg {
            fn from(n: $t) -> Self {
                Self::Number(n as f64)
            }
        }
    )*};
}
number_arg!(i32, i64, u32, u64, usize, f64);

#[derive(Debug, PartialEq)]
enum Part {
    Text(String),
    Var(String, Option<String>),
}

#[derive(Debug)]
struct Message {
    /// Each name an .input declares, and its function.
    declared: Vec<(String, String)>,
    selectors: Vec<String>,
    variants: Vec<(Vec<String>, Vec<Part>)>,
}

#[derive(serde::Deserialize)]
struct CopyDoc {
    #[serde(default)]
    messages: HashMap<String, String>,
}

fn messages() -> &'static HashMap<String, Message> {
    static MESSAGES: OnceLock<HashMap<String, Message>> = OnceLock::new();
    MESSAGES.get_or_init(|| {
        let mut all = HashMap::new();
        for (group, text) in GROUPS {
            let doc: CopyDoc = serde_json::from_str(text).expect("schema/copy is JSON");
            for (key, message) in doc.messages {
                if let Ok(message) = parse(&message) {
                    all.insert(format!("{group}.{key}"), message);
                }
            }
        }
        all
    })
}

/// Whether schema/copy has the message key ("group.key").
pub fn has(key: &str) -> bool {
    messages().contains_key(key)
}

/// The message key ("group.key") says, args put in it. A key that isn't there says itself.
pub fn say(key: &str, args: &[(&str, Arg)]) -> String {
    let Some(message) = messages().get(key) else {
        debug_assert!(false, "no message {key}");
        return key.to_owned();
    };
    let arg = |name: &str| args.iter().find(|(n, _)| *n == name).map(|(_, a)| a);
    let function = |name: &str| {
        message
            .declared
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, f)| f.as_str())
    };
    let variant = message
        .variants
        .iter()
        .filter_map(|variant| {
            let mut rank = 0;
            for (selector, key) in message.selectors.iter().zip(&variant.0) {
                rank = rank * 3 + fit(function(selector), key, arg(selector))?;
            }
            Some((rank, variant))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, variant)| variant);
    let mut out = String::new();
    for part in variant
        .map(|(_, pattern)| pattern.as_slice())
        .unwrap_or_default()
    {
        match part {
            Part::Text(text) => out.push_str(text),
            Part::Var(name, own) => match arg(name) {
                Some(Arg::Number(n)) => out.push_str(&number(*n)),
                Some(Arg::Text(text)) if own.as_deref().or(function(name)) == Some("number") => {
                    out.push_str(&text.parse::<f64>().map_or_else(|_| text.clone(), number))
                }
                Some(Arg::Text(text)) => out.push_str(text),
                None => {
                    debug_assert!(false, "{key} is given no {name}");
                }
            },
        }
    }
    out
}

/// How well key fits value: 0 an exact value, 1 a plural category, 2 the rest; None if it doesn't.
fn fit(function: Option<&str>, key: &str, value: Option<&Arg>) -> Option<usize> {
    if key == "*" {
        return Some(2);
    }
    let parsed;
    let value = match (function, value?) {
        // A number given as its text ("3") still picks `one`/`other`.
        (Some("number"), Arg::Text(text)) if text.parse::<f64>().is_ok() => {
            parsed = Arg::Number(text.parse().unwrap());
            &parsed
        }
        (_, value) => value,
    };
    match (function, value) {
        (Some("number"), Arg::Number(n)) => {
            if key.parse::<f64>().is_ok_and(|k| k == *n) {
                Some(0)
            } else {
                (key == if *n == 1.0 { "one" } else { "other" }).then_some(1)
            }
        }
        (_, Arg::Number(n)) => (key == number(*n).replace(',', "")).then_some(0),
        (_, Arg::Text(text)) => (key == text).then_some(0),
    }
}

/// A number as the copy says it: thousands grouped, at most three decimals.
fn number(n: f64) -> String {
    let text = if n.fract() == 0.0 {
        format!("{n:.0}")
    } else {
        let text = format!("{n:.3}");
        text.trim_end_matches('0').trim_end_matches('.').to_owned()
    };
    let (sign, rest) = text
        .strip_prefix('-')
        .map_or(("", text.as_str()), |r| ("-", r));
    let (whole, fraction) = rest
        .split_once('.')
        .map_or((rest, None), |(w, f)| (w, Some(f)));
    let mut grouped = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if index > 0 && (whole.len() - index) % 3 == 0 {
            grouped.push(',');
        }
        grouped.push(digit);
    }
    match fraction {
        Some(fraction) => format!("{sign}{grouped}.{fraction}"),
        None => format!("{sign}{grouped}"),
    }
}

struct Parser<'a> {
    text: &'a str,
    at: usize,
}

fn parse(text: &str) -> Result<Message, String> {
    let mut parser = Parser { text, at: 0 };
    parser.message()
}

impl Parser<'_> {
    fn rest(&self) -> &str {
        &self.text[self.at..]
    }

    fn space(&mut self) {
        let trimmed = self.rest().trim_start();
        self.at = self.text.len() - trimmed.len();
    }

    fn take(&mut self, word: &str) -> bool {
        if self.rest().starts_with(word) {
            self.at += word.len();
            true
        } else {
            false
        }
    }

    fn word(&mut self) -> String {
        // (a quoted literal, |…|: what's between the bars, || the empty string)
        if let Some(rest) = self.rest().strip_prefix('|')
            && let Some(close) = rest.find('|')
        {
            let word = rest[..close].to_owned();
            self.at += close + 2;
            return word;
        }
        let end = self
            .rest()
            .find(|c: char| c.is_whitespace() || c == '{' || c == '}')
            .unwrap_or(self.rest().len());
        let word = self.rest()[..end].to_owned();
        self.at += end;
        word
    }

    fn message(&mut self) -> Result<Message, String> {
        let mut message = Message {
            declared: Vec::new(),
            selectors: Vec::new(),
            variants: Vec::new(),
        };
        if !self.text.trim_start().starts_with('.') {
            message.variants.push((Vec::new(), self.pattern(false)?));
            return Ok(message);
        }
        loop {
            self.space();
            if self.take(".input") {
                self.space();
                if !self.take("{") {
                    return Err("an .input without its expression".into());
                }
                let (name, function) = self.expression()?;
                message.declared.push((name, function.unwrap_or_default()));
            } else if self.take(".match") {
                loop {
                    self.space();
                    if !self.take("$") {
                        break;
                    }
                    message.selectors.push(self.word());
                }
                loop {
                    self.space();
                    if self.rest().is_empty() {
                        return Ok(message);
                    }
                    let mut keys = Vec::new();
                    while !self.rest().starts_with("{{") {
                        if self.rest().is_empty() {
                            return Err("a variant without its pattern".into());
                        }
                        keys.push(self.word());
                        self.space();
                    }
                    self.at += 2;
                    message.variants.push((keys, self.pattern(true)?));
                }
            } else {
                return Err(format!("unexpected {:?}", self.rest()));
            }
        }
    }

    /// A pattern, to the end of the text, or (quoted) to the `}}` that closes it.
    fn pattern(&mut self, quoted: bool) -> Result<Vec<Part>, String> {
        let mut parts = Vec::new();
        let mut text = String::new();
        loop {
            let Some(c) = self.rest().chars().next() else {
                if quoted {
                    return Err("a pattern not closed".into());
                }
                break;
            };
            self.at += c.len_utf8();
            match c {
                '\\' => {
                    let escaped = self.rest().chars().next().ok_or("a lone \\")?;
                    self.at += escaped.len_utf8();
                    text.push(escaped);
                }
                '}' if quoted && self.take("}") => break,
                '}' => return Err("a lone }".into()),
                '{' => {
                    if !text.is_empty() {
                        parts.push(Part::Text(std::mem::take(&mut text)));
                    }
                    let (name, function) = self.expression()?;
                    parts.push(Part::Var(name, function));
                }
                c => text.push(c),
            }
        }
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(parts)
    }

    /// After `{`: `$name}` or `$name :function}`.
    fn expression(&mut self) -> Result<(String, Option<String>), String> {
        self.space();
        if !self.take("$") {
            return Err("an expression without its $name".into());
        }
        let name = self.word();
        self.space();
        let function = if self.take(":") {
            let function = self.word();
            self.space();
            Some(function)
        } else {
            None
        };
        if !self.take("}") {
            return Err("an expression not closed".into());
        }
        Ok((name, function))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_message_parses() {
        let mut count = 0;
        for (group, text) in GROUPS {
            let doc: CopyDoc = serde_json::from_str(text).unwrap();
            for (key, message) in doc.messages {
                parse(&message).unwrap_or_else(|e| panic!("{group}.{key}: {e}"));
                count += 1;
            }
        }
        assert!(count > 100);
    }

    #[test]
    fn no_two_keys_say_the_same() {
        // (the Android build refuses it: one text, one key, said from wherever it's needed)
        let mut seen = std::collections::HashMap::new();
        for (group, text) in GROUPS {
            let doc: CopyDoc = serde_json::from_str(text).unwrap();
            for (key, message) in doc.messages {
                if let Some(first) = seen.insert(message.clone(), format!("{group}.{key}")) {
                    panic!("{group}.{key} says what {first} says: {message:?}");
                }
            }
        }
    }

    #[test]
    fn says_plain_placed_and_plural_messages() {
        assert_eq!(say("sidebar.new_session", &[]), "New session");
        let one =
            parse(".input {$n :number} .match $n one {{1 change}} * {{{$n} changes}}").unwrap();
        assert_eq!(one.variants.len(), 2);
        assert_eq!(number(12345.0), "12,345");
        assert_eq!(number(0.5), "0.5");
    }

    /// Words typed straight into a part a person reads: in Rust `.label("Words")` and the like, in Kotlin
    /// `Text("Words")`. A name (Baude, Codex) is the same everywhere and stays typed.
    #[test]
    fn no_words_are_typed_into_what_is_drawn() {
        const NAMES: [&str; 16] = [
            "API Error", "Baude", "Chrome", "Codex", "Claude", "Docker", "Emission", "GitHub", "Kubernetes", "LSP", "Meta", "Multiplex", "Record",
            "Sonnet", "baude", "tmux",
        ];
        let rust = r#"(?:\.(?:label|tooltip|placeholder|aria_label|title|child|ok_text|cancel_text)|PopupMenuItem::new|Tooltip::new|toast)\((?:format!\()?\s*"((?:[^"\\]|\\.)*)""#;
        let kotlin = r#"\b(?:Text|Button|toast|GreyBanner|IconButton|FormRow|SearchField|AskBox)\((?:[\w.]+, )?"((?:[^"\\]|\\.)*)""#;
        let repo = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let places = [
            ("rust/frontend-gpui/src", rust),
            ("rust/record/src", rust),
            ("rust/emission/src", rust),
            ("rust/multiplex/src", rust),
            ("rust/web/src", rust),
            ("android/app/src/main/java", kotlin),
        ];
        let word = regex::Regex::new(r"\p{Alphabetic}{2,}").unwrap();
        // (what's put in a text, not typed in it: {name}, ${name}, $name, escapes, and a shortcut's keys)
        let put = regex::Regex::new(r"\$?\{[^}]*(?:\}|$)|\$\w+|\\u\{\w+\}|\\.|(?:Ctrl|Alt|Shift)\+[\w+]+").unwrap();
        let test_modules = regex::Regex::new(r"(?ms)^#\[cfg\(test\)\]\nmod \w+ \{\n.*?^\}\n").unwrap();
        let mut typed = vec![];
        for (folder, pattern) in places {
            let pattern = regex::Regex::new(pattern).unwrap();
            // (a checkout without one of them, as a sparse one is, has nothing there to look at)
            let mut folders: Vec<_> = Some(repo.join(folder)).filter(|f| f.is_dir()).into_iter().collect();
            while let Some(at) = folders.pop() {
                for entry in std::fs::read_dir(&at).unwrap() {
                    let path = entry.unwrap().path();
                    let name = path.file_name().unwrap().to_string_lossy().into_owned();
                    if path.is_dir() {
                        folders.push(path);
                        continue;
                    }
                    if !(name.ends_with(".rs") || name.ends_with(".kt")) || ["scene", "Scene", "test", "sample"].iter().any(|s| name.contains(s)) {
                        continue;
                    }
                    // (each test module blanked, its lines kept so that a place is still named by its line)
                    let text = std::fs::read_to_string(&path).unwrap().replace("\r\n", "\n");
                    let text = test_modules.replace_all(&text, |m: &regex::Captures| "\n".repeat(m[0].matches('\n').count()));
                    for found in pattern.captures_iter(&text) {
                        let said = &found[1];
                        if word.is_match(&put.replace_all(said, " ")) && !NAMES.contains(&said) {
                            let line = text[..found.get(0).unwrap().start()].matches('\n').count() + 1;
                            typed.push(format!("{}:{line}: {said}", path.strip_prefix(&repo).unwrap().display()));
                        }
                    }
                }
            }
        }
        typed.sort();
        assert!(typed.is_empty(), "these words belong in schema/copy:\n{}", typed.join("\n"));
    }
}
