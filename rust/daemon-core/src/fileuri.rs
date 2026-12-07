//! File links as chats and notes write them, read one way everywhere (Python's fileuri, BaudeInternal#556), and the
//! files a transcript links or names (serverstate.py's extract_linked_paths, extract_transcript_paths): what
//! read_file lets a head download from outside the chats' folders.

use std::{
    collections::BTreeSet,
    path::{Component, Path, PathBuf},
    sync::LazyLock,
};

use fancy_regex::Regex;
use serde_json::Value;

static SCHEME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:").unwrap());
static NAME_LINE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*:\d+(?::\d+)?$").unwrap());
static PREFIX: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^file://(?:localhost)?(?=/)").unwrap());
static TARGET: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?)(?:#L?(\d+)(?:-L?\d+)?|:(\d+)(?::\d+)?)?$").unwrap());
static MD_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]+\]\((?:<([^>\n]+)>|([^)\s]+))\)").unwrap());
static FILE_URI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"file://(?:localhost)?([^\s<>()\[\]`'"*,;]+)"#).unwrap());
static BARE_PATH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?<![\w/.:~@-])((?:~|\.{1,2})?/(?:[\w.@+-]+/)*[\w.@+-]+|(?:[\w.@+-]+/)*[\w@+-][\w.@+-]*\.[A-Za-z0-9]{1,8})(?::\d+(?::\d+)?)?(?![\w/])",
    )
    .unwrap()
});

fn matches(re: &Regex, s: &str) -> bool {
    re.is_match(s).unwrap_or(false)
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
    let m = TARGET.captures(&stripped).ok()??;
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

fn expanduser(p: &str) -> String {
    if p == "~" || p.starts_with("~/") {
        if let Some(home) = std::env::var_os("HOME") {
            return format!("{}{}", home.to_string_lossy(), &p[1..]);
        }
    }
    p.to_owned()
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
        let p = PathBuf::from(expanduser(&part));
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
    for m in MD_LINK.captures_iter(text).flatten() {
        if let Some(t) = m.get(1).or(m.get(2)) {
            found.extend(candidates(t.as_str(), cwd));
        }
    }
    for m in FILE_URI.captures_iter(text).flatten() {
        found.extend(candidates(&m[1], cwd));
    }
    for m in BARE_PATH.captures_iter(text).flatten() {
        let p = &m[1];
        if p.chars().count() >= 3 {
            found.extend(candidates(p, cwd));
        }
    }
    found
}

/// Normalized absolute file paths linked or named in one JSONL transcript line (its user's and assistant's texts,
/// and its tool results').
pub(crate) fn transcript_paths(line: &[u8], cwd: Option<&str>) -> BTreeSet<PathBuf> {
    let Ok(obj) = serde_json::from_slice::<Value>(line) else {
        return BTreeSet::new();
    };
    if !matches!(obj["type"].as_str(), Some("assistant" | "user")) {
        return BTreeSet::new();
    }
    let content = &obj["message"]["content"];
    let mut texts: Vec<&str> = vec![];
    if let Some(t) = content.as_str() {
        texts.push(t);
    } else if let Some(blocks) = content.as_array() {
        for blk in blocks.iter().filter(|b| b.is_object()) {
            if let Some(t) = blk["text"].as_str() {
                texts.push(t);
            } else if let Some(t) = blk["content"].as_str() {
                texts.push(t);
            } else if let Some(subs) = blk["content"].as_array() {
                texts.extend(subs.iter().filter_map(|s| s["text"].as_str()));
            }
        }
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
    fn links_read_as_python_reads_them() {
        let cwd = Some("/w");
        let got = |t: &str| -> Vec<String> {
            linked_paths(t, cwd)
                .into_iter()
                .map(|p| p.display().to_string())
                .collect()
        };
        assert_eq!(
            got("see [it](file:///a/b%20c.txt#L3)"),
            ["/a/b c.txt", "/a/b%20c.txt", "/w/20c.txt"]
        );
        assert_eq!(
            got("wrote `out/report.pdf` and ./x/../y.md:12"),
            ["/w/out/report.pdf", "/w/y.md"]
        );
        assert_eq!(
            got("https://example.com/a.html and mailto:x@y.z"),
            Vec::<String>::new()
        );
        assert_eq!(
            got("file://localhost/tmp/z.log, then /etc/hosts"),
            ["/etc/hosts", "/tmp/z.log"]
        );
        assert_eq!(split("notes.md:12"), Some(("notes.md".into(), Some(12))));
        assert!(is_web("https://x"));
        assert!(!is_web("name:12"));
    }
}
