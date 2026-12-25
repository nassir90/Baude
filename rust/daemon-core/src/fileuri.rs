//! File links as chats and notes write them, read one way everywhere (BaudeInternal#556), and the
//! files a transcript links or names (extract_transcript_paths): what
//! read_file lets a head download from outside the chats' folders.

use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

use fancy_regex::{Regex, RegexBuilder};
use serde::{Deserialize, Deserializer};
use serde_json::Value;

use crate::given::{self, Object};

static SCHEME: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^[a-z][a-z0-9+.-]*:"));
static NAME_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^[a-z][a-z0-9+.-]*:\d+(?::\d+)?$"));
static PREFIX: LazyLock<Regex> = LazyLock::new(|| re(r"(?i)^file://(?:localhost)?(?=/)"));
static TARGET: LazyLock<Regex> =
    LazyLock::new(|| re(r"^(.+?)(?:#L?(\d+)(?:-L?\d+)?|:(\d+)(?::\d+)?)?$"));
static MD_LINK: LazyLock<Regex> = LazyLock::new(|| re(r"\[[^\]]+\]\((?:<([^>\n]+)>|([^)\s]+))\)"));
static FILE_URI: LazyLock<Regex> =
    LazyLock::new(|| re(r#"file://(?:localhost)?([^\s<>()\[\]`'"*,;]+)"#));
static BARE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    re(
        r"(?<![\w/.:~@-])((?:~|\.{1,2})?/(?:[\w.@+-]+/)*[\w.@+-]+|(?:[\w.@+-]+/)*[\w@+-][\w.@+-]*\.[A-Za-z0-9]{1,8})(?::\d+(?::\d+)?)?(?![\w/])",
    )
});

/// How far a match may backtrack before it's given up (fancy-regex's own limit is a million steps;
/// this is set far past any line a transcript holds).
const BACKTRACK_LIMIT: usize = 100_000_000;

fn re(pattern: &str) -> Regex {
    RegexBuilder::new(pattern)
        .backtrack_limit(BACKTRACK_LIMIT)
        .build()
        .unwrap()
}

/// A match given up (its backtrack limit reached), said on stderr rather than taken as no match unsaid.
fn given_up<T>(result: Result<T, fancy_regex::Error>) -> Option<T> {
    result
        .inspect_err(|e| eprintln!("baude-server: a file link look gave up: {e}"))
        .ok()
}

fn matches(re: &Regex, s: &str) -> bool {
    given_up(re.is_match(s)).unwrap_or(false)
}

/// Whether uri's a URL of another scheme (https:, mailto:…), not a file's: name:12 is a path and its line.
pub(crate) fn is_web(uri: &str) -> bool {
    let uri = uri.trim();
    matches(&SCHEME, uri) && !uri.to_lowercase().starts_with("file:") && !matches(&NAME_LINE, uri)
}

/// uri without its file:// (or file://localhost) prefix: the path it names, as written.
pub(crate) fn strip(uri: &str) -> String {
    PREFIX.replace(uri.trim(), "").into_owned()
}

/// (path as written, line) for a file link or path, None for a web URL; its percent-escapes left (spellings).
pub(crate) fn split(uri: &str) -> Option<(String, Option<u64>)> {
    if is_web(uri) {
        return None;
    }
    let stripped = strip(uri);
    let m = given_up(TARGET.captures(&stripped))??;
    let line = m.get(2).or(m.get(3)).and_then(|l| l.as_str().parse().ok());
    Some((m.get(1)?.as_str().to_owned(), line))
}

/// A path as written, then unescaped (%20 → space) if that differs.
pub(crate) fn spellings(raw: &str) -> Vec<String> {
    let unquoted = percent_encoding::percent_decode_str(raw)
        .decode_utf8_lossy()
        .into_owned();
    if unquoted == raw {
        vec![raw.to_owned()]
    } else {
        vec![raw.to_owned(), unquoted]
    }
}

/// os.path.normpath of an absolute path: . and .. folded, no trailing slash.
pub(crate) fn normpath(p: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in p.components() {
        match c {
            Component::ParentDir => {
                out.pop();
            }
            Component::Normal(n) => out.push(n),
            _ => {}
        }
    }
    out
}

/// Normalized absolute path(s) from a link target or path string raw (relative to cwd, ~ expanded).
fn candidates(raw: &str, cwd: Option<&str>) -> Vec<PathBuf> {
    let raw = raw.trim();
    if raw.is_empty() {
        return vec![];
    }
    let Some((path, _)) = split(raw) else {
        return vec![];
    };
    let mut out = vec![];
    for part in spellings(&path) {
        let p = crate::state::expand(&part);
        let p = if p.is_absolute() {
            p
        } else if let Some(cwd) = cwd.filter(|c| !c.is_empty()) {
            Path::new(cwd).join(p)
        } else {
            continue;
        };
        out.push(normpath(&p));
    }
    out
}

/// Normalized absolute file paths linked or named in markdown text.
pub(crate) fn linked_paths(text: &str, cwd: Option<&str>) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    for m in MD_LINK.captures_iter(text).map_while(given_up) {
        if let Some(t) = m.get(1).or(m.get(2)) {
            found.extend(candidates(t.as_str(), cwd));
        }
    }
    for m in FILE_URI.captures_iter(text).map_while(given_up) {
        found.extend(candidates(&m[1], cwd));
    }
    for m in BARE_PATH.captures_iter(text).map_while(given_up) {
        let p = &m[1];
        if p.chars().count() >= 3 {
            found.extend(candidates(p, cwd));
        }
    }
    found
}

/// A line of a transcript, as far as it's read here.
#[derive(Default, Deserialize)]
#[serde(default)]
struct Line {
    #[serde(rename = "type", deserialize_with = "given::string")]
    kind: Option<String>,
    #[serde(deserialize_with = "given::object")]
    message: Message,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Message {
    content: Content,
}

/// What a message, or a tool's result in it, says: a text, or blocks.
#[derive(Default)]
enum Content {
    Text(String),
    Blocks(Vec<Block>),
    #[default]
    Nothing,
}

impl<'de> Deserialize<'de> for Content {
    /// (by its kind, not as an untagged enum: one of those fails whole on a number past 64 bits anywhere in it)
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Ok(match Value::deserialize(d)? {
            Value::String(text) => Self::Text(text),
            Value::Array(blocks) => {
                Self::Blocks(blocks.into_iter().filter_map(|b| Object::deserialize(b).ok()).map(|Object(b)| b).collect())
            }
            _ => Self::Nothing,
        })
    }
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Block {
    #[serde(deserialize_with = "given::string")]
    text: Option<String>,
    content: Content,
}

/// Normalized absolute file paths linked or named in one JSONL transcript line (its user's and assistant's texts,
/// and its tool results').
pub(crate) fn transcript_paths(line: &[u8], cwd: Option<&str>) -> BTreeSet<PathBuf> {
    let Some(Object(line)) = given::parse::<Object<Line>>(line) else {
        return BTreeSet::new();
    };
    if !matches!(line.kind.as_deref(), Some("assistant" | "user")) {
        return BTreeSet::new();
    }
    let mut texts: Vec<&str> = vec![];
    match &line.message.content {
        Content::Text(t) => texts.push(t),
        Content::Blocks(blocks) => {
            for block in blocks {
                match (&block.text, &block.content) {
                    (Some(t), _) | (None, Content::Text(t)) => texts.push(t),
                    (None, Content::Blocks(parts)) => texts.extend(parts.iter().filter_map(|p| p.text.as_deref())),
                    (None, Content::Nothing) => {}
                }
            }
        }
        Content::Nothing => {}
    }
    let mut out = BTreeSet::new();
    for t in texts {
        out.extend(linked_paths(t, cwd));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_transcripts_files_are_those_its_texts_and_results_name() {
        let named = |line: &str| -> Vec<String> {
            transcript_paths(line.as_bytes(), None).iter().map(|p| p.display().to_string()).collect()
        };
        assert_eq!(named(r#"{"type":"user","message":{"content":"see /w/a.txt"}}"#), ["/w/a.txt"]);
        assert_eq!(
            named(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"/w/a.txt"},"/w/no.txt",
                {"type":"tool_result","content":"/w/b.txt"},
                {"type":"tool_result","content":[{"type":"text","text":"/w/c.txt"},{"type":"image","n":1.5},7]},
                {"type":"tool_use","input":{"path":"/w/no.txt"}}]}}"#
            ),
            ["/w/a.txt", "/w/b.txt", "/w/c.txt"]
        );
        // (a number past 64 bits beside them)
        assert_eq!(
            named(
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"/w/a.txt"},
                {"type":"tool_use","input":{"n":100000000000000000000}}]}}"#
            ),
            ["/w/a.txt"]
        );
        for nothing in [
            r#"{"type":"system","message":{"content":"/w/a.txt"}}"#,
            r#"{"type":"user","message":"/w/a.txt"}"#,
            r#"{"type":"user","message":{"content":{"text":"/w/a.txt"}}}"#,
            r#"["user",{"content":"/w/a.txt"}]"#,
            r#"{"type":"user","message":["/w/a.txt"]}"#,
            r#"{"type":"user","message":{"content":[["/w/a.txt"],[7,"/w/a.txt"]]}}"#,
            r#"{"type":"user","message":{"content":[{"content":[["/w/a.txt"]]}]}}"#,
            "/w/a.txt",
        ] {
            assert!(named(nothing).is_empty(), "{nothing}");
        }
    }
}
